// The accessibility bus itself (AT-SPI over D-Bus), and the two other buses for what the desktop says. Which calls are made and
// how the answers are read follows atspi_dbus.rs of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence
// text is in THIRD-PARTY-NOTICES. The questions about many elements are sent at once and the answers sorted by one thread, so
// a window is read in some round trips and not in thousands. Another thread sends, as that too can hang.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::spawn;
use std::time::{Duration, Instant};

use serde::Serialize;
use zbus::blocking::{connection::Builder, Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::{DynamicType, ObjectPath, OwnedValue, Value};
use zbus::Message;

use super::line::Line;
use super::read::{is_over, Bus, Clock, Installed, Miss, Obj, Proc, Said, MAX_APPS, MAX_NAME, MAX_NODES};
use super::rules::{self, cut, state, Kit, Rect};
use super::{lock, proc, NEVER};

/// All of a connection, and all that tells whether the screen is locked.
const CONNECT: Duration = Duration::from_secs(2);
/// Nothing may wait longer for an app.
const ONE: Duration = Duration::from_millis(1500);
/// So many characters of a text are read with its window, and so many of one field alone.
const MAX_TEXT: i32 = 20_000;
const MAX_FIELD: i32 = 100_000;
const MAX_ACTIONS: i32 = 10;
/// For the name of a role or of an action.
const SHORT: usize = 100;
/// So many questions are on their way at once.
const GROUP: usize = 512;

const ELEMENT: &str = "org.a11y.atspi.Accessible";
const ACTION: &str = "org.a11y.atspi.Action";
const COMPONENT: &str = "org.a11y.atspi.Component";
const TEXT: &str = "org.a11y.atspi.Text";
const DAEMON: (&str, &str, &str) = ("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus");
const A11Y: (&str, &str) = ("org.a11y.Bus", "/org/a11y/bus");
/// Who may lock the screen. Asked only while they run: the question would start some of them, and then hang.
const LOCKERS: [&str; 5] = ["org.freedesktop.ScreenSaver", "org.gnome.ScreenSaver", "org.cinnamon.ScreenSaver", "org.mate.ScreenSaver", "org.xfce.ScreenSaver"];

// ---------- a connection ----------

type Waiting = Arc<Mutex<HashMap<u32, (usize, Sender<(usize, Message)>)>>>;

pub struct Wire {
    /// What is to be sent, and whether nobody waits for it any more.
    send: Sender<(Message, Arc<AtomicBool>)>,
    waiting: Waiting,
    dead: Arc<AtomicBool>,
}

// None: a name in it is not allowed. An app chose some of them.
fn call<B: Serialize + DynamicType>(to: &str, path: &str, kind: &str, name: &str, body: &B) -> Option<Message> {
    Message::method_call(path, name).ok()?.destination(to).ok()?.interface(kind).ok()?.build(body).ok()
}

fn on<B: Serialize + DynamicType>(o: &Obj, kind: &str, name: &str, body: &B) -> Option<Message> {
    call(&o.bus, &o.path, kind, name, body)
}

fn get(to: &str, path: &str, kind: &str, name: &str) -> Option<Message> {
    call(to, path, "org.freedesktop.DBus.Properties", "Get", &(kind, name))
}

impl Wire {
    pub fn new(conn: Connection) -> Wire {
        let (waiting, dead) = (Waiting::default(), Arc::<AtomicBool>::default());
        let (all, w, d) = (MessageIterator::from(&conn), waiting.clone(), dead.clone());
        spawn(move || {
            for m in all {
                let Ok(m) = m else { break };
                if !matches!(m.message_type(), Type::MethodReturn | Type::Error) {
                    continue;
                }
                let of = m.header().reply_serial();
                if let Some((i, to)) = of.and_then(|n| lock(&w).remove(&n.get())) {
                    let _ = to.send((i, m));
                }
            }
            d.store(true, Relaxed);
            lock(&w).clear();   // who waits hears that nobody answers
        });
        let (send, to_send) = channel::<(Message, Arc<AtomicBool>)>();
        spawn(move || to_send.iter().filter(|(_, over)| !over.load(Relaxed)).all(|(m, _)| conn.send(&m).is_ok()));
        Wire { send, waiting, dead }
    }
    fn make(to: Builder<'static>) -> Option<Wire> {
        to.build().ok().map(Wire::new)
    }
    fn alive(&self) -> bool {
        !self.dead.load(Relaxed)
    }

    /// Asks all, many at once. An answer is None when the other side said no. Who asks for one thing waits 1.5 s at most.
    pub fn all(&self, calls: Vec<Option<Message>>, clock: &Clock) -> Result<Vec<Option<Message>>, Miss> {
        let mut out = Vec::with_capacity(calls.len());
        for some in calls.chunks(GROUP) {
            let (mut open, over) = (vec![], Arc::<AtomicBool>::default());
            let r = self.group(some, clock, &mut open, &over);
            if r.is_err() {
                // what is not sent yet stays so
                over.store(true, Relaxed);
                let mut w = lock(&self.waiting);
                open.iter().for_each(|n| { w.remove(n); });
            }
            out.extend(r?);
        }
        Ok(out)
    }

    fn group(&self, calls: &[Option<Message>], clock: &Clock, open: &mut Vec<u32>, over: &Arc<AtomicBool>) -> Result<Vec<Option<Message>>, Miss> {
        let (to, from) = channel();
        let mut out = vec![None; calls.len()];
        let until = clock.until.min(Instant::now() + ONE);
        for (i, m) in calls.iter().enumerate().filter_map(|(i, m)| Some((i, m.as_ref()?))) {
            if let Some(m) = is_over(clock) {
                return Err(m);
            }
            let n = m.primary_header().serial_num().get();
            open.push(n);
            lock(&self.waiting).insert(n, (i, to.clone()));
            self.send.send((m.clone(), over.clone())).map_err(|_| Miss::NoAnswer)?;
        }
        let mut left = open.len();
        while left > 0 {
            if let Some(m) = is_over(clock) {
                return Err(m);
            }
            let wait = until.saturating_duration_since(Instant::now());
            match from.recv_timeout(wait.min(Duration::from_millis(50))) {
                Ok((i, m)) => {
                    left -= 1;
                    out[i] = (m.message_type() == Type::MethodReturn).then_some(m);
                }
                Err(RecvTimeoutError::Timeout) if !wait.is_zero() && self.alive() => {}
                Err(_) => return Err(Miss::NoAnswer),
            }
        }
        Ok(out)
    }

    fn one<T: for<'a> serde::Deserialize<'a> + zbus::zvariant::Type>(&self, m: Option<Message>, clock: &Clock) -> Result<Option<T>, Miss> {
        Ok(self.all(vec![m], clock)?.pop().flatten().as_ref().and_then(read))
    }
}

fn read<T: for<'a> serde::Deserialize<'a> + zbus::zvariant::Type>(m: &Message) -> Option<T> {
    m.body().deserialize().ok()
}

// The value of a property.
fn value<T: TryFrom<OwnedValue>>(m: &Option<Message>) -> Option<T> {
    T::try_from(read::<OwnedValue>(m.as_ref()?)?).ok()
}

// A text property, and a text that is an answer. An app may give one of any length: only so much of it is copied.
fn text_value(m: &Option<Message>, max: usize) -> Option<String> {
    let body = m.as_ref()?.body();
    let v: Value = body.deserialize().ok()?;
    if let Value::Str(s) = v { Some(cut(s.as_str(), max).into()) } else { None }
}
fn text(m: &Option<Message>, max: usize) -> Option<String> {
    let body = m.as_ref()?.body();
    body.deserialize::<&str>().ok().map(|s| cut(s, max).into())
}

// ---------- what the driver asks ----------

#[derive(Default)]
pub struct Atspi {
    session: Line<Wire>,
    system: Line<Wire>,
    a11y: Line<Wire>,
    /// The machines of the live tests have no login session, so nobody says there that the screen is not locked.
    #[cfg(test)]
    pub open: bool,
}

fn short() -> Clock<'static> {
    Clock::new(ONE, &NEVER)
}

fn obj(bus: &str, path: &str) -> Option<Obj> {
    (!bus.is_empty() && !path.ends_with("/null")).then(|| Obj { bus: bus.into(), path: path.into() })
}

// One more than counts, so that too many are seen as that.
fn objs(m: &Message, max: usize) -> Option<Vec<Obj>> {
    let body = m.body();
    let all: Vec<(&str, ObjectPath)> = body.deserialize().ok()?;
    Some(all.iter().take(max + 1).filter_map(|(bus, path)| obj(bus, path.as_str())).collect())
}

const LABELLED_BY: u32 = 2;
const CONTROLLER_FOR: u32 = 3;

// The first element an element has this relation to.
fn related(m: &Option<Message>, how: u32) -> Option<Obj> {
    let body = m.as_ref()?.body();
    let sets: Vec<(u32, Vec<(&str, ObjectPath)>)> = body.deserialize().ok()?;
    sets.iter().find(|s| s.0 == how)?.1.first().and_then(|(bus, path)| obj(bus, path.as_str()))
}

// On the thread that connects.
fn session_wire() -> Option<Wire> {
    Wire::make(Builder::session().ok()?)
}

impl Atspi {
    fn session(&self, clock: &Clock) -> Result<Arc<Wire>, Miss> {
        self.session.get(clock, Wire::alive, session_wire)
    }
    fn a11y_wire(&self) -> impl FnOnce() -> Option<Wire> + Send + 'static {
        let session = self.session.clone();
        move || {
            let clock = Clock::new(CONNECT, &NEVER);
            let w = session.get(&clock, Wire::alive, session_wire).ok()?;
            let at: String = w.one(call(A11Y.0, A11Y.1, "org.a11y.Bus", "GetAddress", &()), &clock).ok()??;
            Wire::make(Builder::address(at.as_str()).ok()?)
        }
    }
    fn wire(&self, clock: &Clock) -> Result<Arc<Wire>, Miss> {
        let clock = Clock { until: clock.until.min(Instant::now() + CONNECT), ended: clock.ended };
        self.a11y.get(&clock, Wire::alive, self.a11y_wire())
    }
    fn status(&self, name: &str) -> Option<bool> {
        let clock = short();
        value(&self.session(&clock).ok()?.all(vec![get(A11Y.0, A11Y.1, "org.a11y.Status", name)], &clock).ok()?.pop()?)
    }
}

impl Bus for Atspi {
    fn there(&self) -> bool {
        self.a11y.there(&Clock::new(CONNECT, &NEVER), Wire::alive, self.a11y_wire())
    }

    fn switched(&self) -> Option<bool> {
        self.status("IsEnabled")
    }

    fn switch(&self, to: bool) -> bool {
        // a screen reader that came meanwhile needs it
        if !to && self.status("ScreenReaderEnabled") == Some(true) {
            return true;
        }
        let clock = short();
        let set = call(A11Y.0, A11Y.1, "org.freedesktop.DBus.Properties", "Set", &("org.a11y.Status", "IsEnabled", Value::from(to)));
        self.session(&clock).and_then(|w| w.all(vec![set], &clock)).is_ok_and(|a| a[0].is_some())
    }

    fn apps(&self, clock: &Clock) -> Result<Vec<(Obj, i32)>, Miss> {
        let w = self.wire(clock)?;
        let all = w.all(vec![call("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root", ELEMENT, "GetChildren", &())], clock)?;
        let all = all[0].as_ref().and_then(|m| objs(m, MAX_APPS)).filter(|a| a.len() <= MAX_APPS).ok_or(Miss::NoAnswer)?;
        let pids = w.all(all.iter().map(|a| call(DAEMON.0, DAEMON.1, DAEMON.2, "GetConnectionUnixProcessID", &a.bus.as_str())).collect(), clock)?;
        Ok(all.into_iter().zip(pids).filter_map(|(a, p)| Some((a, read::<u32>(&p?)? as i32))).collect())
    }

    fn kit(&self, root: &Obj, clock: &Clock) -> Result<Kit, Miss> {
        let name = self.wire(clock)?.all(vec![get(&root.bus, &root.path, "org.a11y.atspi.Application", "ToolkitName")], clock)?;
        Ok(Kit::of(&text_value(&name[0], SHORT).unwrap_or_default()))
    }

    fn ask(&self, of: &[Obj], kit: Kit, clock: &Clock) -> Result<Vec<Option<Said>>, Miss> {
        const EACH: usize = 9;
        let w = self.wire(clock)?;
        let calls = of.iter().flat_map(|o| {
            let of = |name| on(o, ELEMENT, name, &());
            let place = |from: u32| on(o, COMPONENT, "GetExtents", &from);
            let each: [_; EACH] = [of("GetRole"), of("GetRoleName"), get(&o.bus, &o.path, ELEMENT, "Name"), get(&o.bus, &o.path, ELEMENT, "Description"),
                                   of("GetState"), of("GetInterfaces"), of("GetChildren"), place(1), if kit == Kit::Firefox { place(0) } else { None }];
            each
        }).collect();
        let mut out: Vec<Option<Said>> = w.all(calls, clock)?.chunks(EACH).map(|a| {
            let place = |m: &Option<Message>| read::<((i32, i32, i32, i32),)>(m.as_ref()?).map(|(r,)| -> Rect { [r.0, r.1, r.2, r.3] });
            let states: Vec<u32> = read(a[4].as_ref()?)?;
            let kinds = a[5].as_ref()?.body();
            let kinds: Vec<&str> = kinds.deserialize().ok()?;
            // one sign more than counts, so that a longer one is seen as that
            let long = |m| text_value(m, MAX_NAME + 1);
            Some(Said {
                number: read(a[0].as_ref()?)?, role: text(&a[1], SHORT)?, name: long(&a[2])?, description: long(&a[3]),
                states: states.iter().take(2).rev().fold(0, |all, s| all << 32 | u64::from(*s)),
                kinds: kinds.iter().take(SHORT).filter_map(|k| k.strip_prefix("org.a11y.atspi.")).map(|k| cut(k, SHORT).to_string()).collect(),
                kids: objs(a[6].as_ref()?, MAX_NODES)?, place: (place(&a[7]), place(&a[8])), ..Said::default()
            })
        }).collect();

        // How much of the rest there is. Up to 4.18, GTK 4 tells the plain text of a field that shows only dots, and does not say
        // that it is for a password. There, and where nobody knows the kit, only what the field shows is asked for.
        const ALL: u32 = 4;   // the whole paragraph
        let has = |s: &Option<Said>, k: &str| s.as_ref().is_some_and(|s| s.kinds.iter().any(|x| x == k));
        let guarded = |s: &Option<Said>| matches!(kit, Kit::Gtk4 | Kit::Other) && s.as_ref().is_some_and(|s| s.role != "label" && s.states & state::MULTI_LINE == 0);
        let more = of.iter().zip(&out).flat_map(|(o, s)| {
            let count = |k: &str, kind, name| if has(s, k) { get(&o.bus, &o.path, kind, name) } else { None };
            // the text of a password is not asked for
            let secret = s.as_ref().is_some_and(|s| rules::secret(&s.role, s.number, ""));
            [count("Action", ACTION, "NActions"), if secret { None } else { count("Text", TEXT, "CharacterCount") }, count("Value", "org.a11y.atspi.Value", "CurrentValue"),
             if !secret && has(s, "Text") && guarded(s) { on(o, TEXT, "GetStringAtOffset", &(0, ALL)) } else { None }]
        }).collect();
        let (mut calls, mut whose) = (vec![], vec![]);
        let most = if of.len() == 1 { MAX_FIELD } else { MAX_TEXT };
        for ((i, s), a) in out.iter_mut().enumerate().zip(w.all(more, clock)?.chunks(4)) {
            let guarded = guarded(s);
            let Some(s) = s else { continue };
            for n in 0..value::<i32>(&a[0]).unwrap_or(0).min(MAX_ACTIONS) {
                calls.push(on(&of[i], ACTION, "GetName", &n));
                whose.push((i, true));
            }
            s.count = value(&a[1]);
            if guarded {
                let body = a[3].as_ref().map(|m| m.body());
                let shows = body.as_ref().and_then(|b| b.deserialize::<(&str, i32, i32)>().ok()).map(|t| cut(t.0, most as usize).to_string());
                s.text = shows.or(if s.count == Some(0) { Some(String::new()) } else { None });
            } else if let Some(n) = s.count {
                calls.push(on(&of[i], TEXT, "GetText", &(0, n.min(most))));
                whose.push((i, false));
            }
            s.number_shown = value(&a[2]);
        }
        for ((i, action), m) in whose.into_iter().zip(w.all(calls, clock)?) {
            let Some(s) = &mut out[i] else { continue };
            // an action without a name keeps its place: they are pressed by number
            if action { s.actions.push(text(&m, SHORT).unwrap_or_default()) } else { s.text = text(&m, most as usize) }
        }
        Ok(out)
    }

    fn actions(&self, of: &[Obj], clock: &Clock) -> Result<Vec<Vec<String>>, Miss> {
        let w = self.wire(clock)?;
        let counts = w.all(of.iter().map(|o| get(&o.bus, &o.path, ACTION, "NActions")).collect(), clock)?;
        let whose: Vec<(usize, i32)> = counts.iter().enumerate().flat_map(|(i, n)| (0..value::<i32>(n).unwrap_or(0).min(MAX_ACTIONS)).map(move |n| (i, n))).collect();
        let names = w.all(whose.iter().map(|(i, n)| on(&of[*i], ACTION, "GetName", n)).collect(), clock)?;
        let mut out = vec![vec![]; of.len()];
        whose.iter().zip(names).for_each(|((i, _), m)| out[*i].push(text(&m, SHORT).unwrap_or_default()));
        Ok(out)
    }

    fn labels(&self, of: &[Obj], clock: &Clock) -> Result<Vec<(Option<Obj>, String)>, Miss> {
        let all = self.wire(clock)?.all(of.iter().flat_map(|o| ["GetRelationSet", "GetAttributes"].map(|name| on(o, ELEMENT, name, &()))).collect(), clock)?;
        let hint = |m: &Option<Message>| {
            let body = m.as_ref()?.body();
            let all: HashMap<&str, &str> = body.deserialize().ok()?;
            all.get("placeholder-text").map(|t| cut(t, MAX_NAME + 1).to_string())
        };
        Ok(all.chunks(2).map(|a| (related(&a[0], LABELLED_BY), hint(&a[1]).unwrap_or_default())).collect())
    }

    fn drawn(&self, of: &[(Obj, Rect)], clock: &Clock) -> Result<Vec<bool>, Miss> {
        const FROM_WINDOW: u32 = 1;
        // up to 4.6 it is about the point, and a button has round corners; later it compares the point with the wrong numbers, but says
        // yes to the corner of all that was ever drawn
        let calls = of.iter().flat_map(|(o, r)| [[r[0] + r[2] / 2, r[1] + r[3] / 2], [r[0], r[1]]].map(|p| on(o, COMPONENT, "Contains", &(p[0], p[1], FROM_WINDOW))));
        Ok(self.wire(clock)?.all(calls.collect(), clock)?.chunks(2).map(|a| a.iter().flatten().any(|m| read::<bool>(m) == Some(true))).collect())
    }

    fn pages(&self, of: &[Obj], clock: &Clock) -> Result<Vec<Option<Obj>>, Miss> {
        Ok(self.wire(clock)?.all(of.iter().map(|o| on(o, ELEMENT, "GetRelationSet", &())).collect(), clock)?.iter().map(|m| related(m, CONTROLLER_FOR)).collect())
    }

    fn press(&self, el: &Obj, action: usize, clock: &Clock) -> Result<bool, Miss> {
        self.wire(clock)?.one(on(el, ACTION, "DoAction", &(action as i32)), clock)?.ok_or(Miss::Gone)
    }

    fn set_text(&self, el: &Obj, text: &str, clock: &Clock) -> Result<bool, Miss> {
        self.wire(clock)?.one(on(el, "org.a11y.atspi.EditableText", "SetTextContents", &text), clock)?.ok_or(Miss::Gone)
    }

    fn select(&self, list: &Obj, item: &Obj, clock: &Clock) -> Result<bool, Miss> {
        let w = self.wire(clock)?;
        let at: i32 = w.one(on(item, ELEMENT, "GetIndexInParent", &()), clock)?.filter(|i| *i >= 0).ok_or(Miss::Gone)?;
        w.one(on(list, "org.a11y.atspi.Selection", "SelectChild", &at), clock)?.ok_or(Miss::Gone)
    }

    fn scroll_to(&self, el: &Obj, clock: &Clock) -> Result<bool, Miss> {
        const ANYWHERE: u32 = 6;
        self.wire(clock)?.one(on(el, COMPONENT, "ScrollTo", &ANYWHERE), clock)?.ok_or(Miss::Gone)
    }

    fn caret(&self, el: &Obj, clock: &Clock) -> Result<Option<(usize, usize)>, Miss> {
        let some = self.wire(clock)?.all(vec![get(&el.bus, &el.path, TEXT, "CaretOffset"), on(el, TEXT, "GetNSelections", &()), on(el, TEXT, "GetSelection", &0i32)], clock)?;
        let selected = some[1].as_ref().and_then(read::<i32>).filter(|n| *n > 0).and_then(|_| read::<(i32, i32)>(some[2].as_ref()?));
        let caret = value::<i32>(&some[0]);
        let (from, to) = match selected.or(caret.map(|c| (c, c))) {
            Some(p) => (p.0.min(p.1), p.0.max(p.1)),
            None => return Ok(None),
        };
        Ok(usize::try_from(from).ok().zip(usize::try_from(to - from).ok()))
    }

    fn locked(&self) -> bool {
        #[cfg(test)]
        if self.open {
            return false;
        }
        let clock = &Clock::new(CONNECT, &NEVER);
        let system = self.system.get(clock, Wire::alive, || Wire::make(Builder::system().ok()?));
        let hint = system.ok().and_then(|w| value(&w.all(vec![get("org.freedesktop.login1", "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session", "LockedHint")], clock).ok()?.pop()?));
        let savers = || {
            let w = self.session(clock)?;
            let names: Vec<String> = w.one(call(DAEMON.0, DAEMON.1, DAEMON.2, "ListNames", &()), clock)?.ok_or(Miss::NoAnswer)?;
            let there = LOCKERS.iter().filter(|l| names.iter().any(|n| n == *l));
            let said = w.all(there.map(|l| call(l, &format!("/{}", l.replace('.', "/")), l, "GetActive", &())).collect(), clock)?;
            // one that does not know the question says nothing (GNOME has one); one that does not answer may be showing the lock
            Ok::<_, Miss>(said.iter().filter_map(|m| Some(Some(read::<bool>(m.as_ref()?)?))).collect())
        };
        rules::locked(hint, &savers().unwrap_or_else(|_| vec![None]))
    }

    // only GNOME tells it
    fn idle(&self) -> Option<Duration> {
        const IDLE: &str = "org.gnome.Mutter.IdleMonitor";
        let clock = short();
        let ms = self.session(&clock).ok()?.one(call(IDLE, "/org/gnome/Mutter/IdleMonitor/Core", IDLE, "GetIdletime", &()), &clock).ok()??;
        Some(Duration::from_millis(ms))
    }

    fn process(&self, pid: i32) -> Option<Proc> {
        proc::process(pid)
    }
    fn processes(&self) -> Vec<Proc> {
        proc::processes()
    }
    fn built_with(&self, pid: i32) -> Kit {
        proc::built_with(pid)
    }
    fn installed(&self) -> Vec<Installed> {
        proc::installed()
    }
}
