// The accessibility bus itself (AT-SPI over D-Bus), and the two other buses for what the desktop says. Which calls are made and
// how the answers are read follows atspi_dbus.rs of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence
// text is in THIRD-PARTY-NOTICES. The questions about many elements are sent at once and the answers sorted by one thread, so
// a window is read in some round trips and not in thousands.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use zbus::blocking::{connection::Builder, Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Value};
use zbus::Message;

use super::read::{is_over, Bus, Clock, Installed, Miss, Obj, Proc, Said};
use super::rules::{self, state, Kit, Rect};
use super::{lock, proc, NEVER};

const CONNECT: Duration = Duration::from_secs(2);
/// Nothing may wait longer for an app.
const ONE: Duration = Duration::from_millis(1500);
/// A bus that was not there is asked again after this long.
const AGAIN: Duration = Duration::from_secs(5);
/// So many characters of a text are read with its window. Of one field alone, all.
const MAX_TEXT: i32 = 20_000;
const MAX_ACTIONS: i32 = 10;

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

struct Wire {
    conn: Connection,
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
    fn new(conn: Connection) -> Wire {
        let (waiting, dead) = (Waiting::default(), Arc::<AtomicBool>::default());
        let (all, w, d) = (MessageIterator::from(&conn), waiting.clone(), dead.clone());
        std::thread::spawn(move || {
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
        Wire { conn, waiting, dead }
    }

    /// Asks all at once. An answer is None when the other side said no. Who asks for one thing waits 1.5 s at most.
    fn all(&self, calls: Vec<Option<Message>>, clock: &Clock) -> Result<Vec<Option<Message>>, Miss> {
        let (to, from) = channel();
        let (mut out, mut open) = (vec![None; calls.len()], vec![]);
        let until = clock.until.min(Instant::now() + ONE);
        let mut ask = || {
            for (i, m) in calls.iter().enumerate().filter_map(|(i, m)| Some((i, m.as_ref()?))) {
                let n = m.primary_header().serial_num().get();
                open.push(n);
                lock(&self.waiting).insert(n, (i, to.clone()));
                self.conn.send(m).map_err(|_| Miss::NoAnswer)?;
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
                    Err(RecvTimeoutError::Timeout) if !wait.is_zero() && !self.dead.load(Relaxed) => {}
                    Err(_) => return Err(Miss::NoAnswer),
                }
            }
            Ok(())
        };
        let r = ask();
        if r.is_err() {
            let mut w = lock(&self.waiting);
            open.iter().for_each(|n| { w.remove(n); });
        }
        r.map(|_| out)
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

/// One of the three buses, connected when it is needed.
#[derive(Default)]
struct Line(Mutex<(Option<Arc<Wire>>, Option<Instant>)>);

impl Line {
    fn get(&self, to: impl FnOnce() -> Option<Builder<'static>>) -> Option<Arc<Wire>> {
        let mut at = lock(&self.0);
        if at.0.as_ref().is_some_and(|w| w.dead.load(Relaxed)) {
            at.0 = None;
        }
        if at.0.is_none() && at.1.is_none_or(|t| t.elapsed() > AGAIN) {
            let (done, from) = channel();
            // connecting has no time limit of its own
            if let Some(b) = to() {
                std::thread::spawn(move || done.send(b.build().ok()));
                at.0 = from.recv_timeout(CONNECT).ok().flatten().map(|c| Arc::new(Wire::new(c)));
            }
            at.1 = at.0.is_none().then(Instant::now);
        }
        at.0.clone()
    }
}

// ---------- what the driver asks ----------

#[derive(Default)]
pub struct Atspi {
    session: Line,
    system: Line,
    a11y: Line,
    /// The machines of the live tests have no login session, so nobody says there that the screen is not locked.
    #[cfg(test)]
    pub open: bool,
}

fn short() -> Clock<'static> {
    Clock::new(ONE, &NEVER)
}

fn objs(all: Vec<(String, OwnedObjectPath)>) -> Vec<Obj> {
    all.into_iter().map(|(bus, path)| Obj { bus, path: path.as_str().into() }).filter(|o| !o.bus.is_empty() && !o.path.ends_with("/null")).collect()
}

impl Atspi {
    fn session(&self) -> Option<Arc<Wire>> {
        self.session.get(|| Builder::session().ok())
    }
    fn wire(&self) -> Result<Arc<Wire>, Miss> {
        self.a11y.get(|| {
            let at: String = self.session()?.one(call(A11Y.0, A11Y.1, "org.a11y.Bus", "GetAddress", &()), &short()).ok()??;
            Builder::address(at.as_str()).ok()
        }).ok_or(Miss::NoAnswer)
    }
    fn status(&self, name: &str) -> Option<bool> {
        value(&self.session()?.all(vec![get(A11Y.0, A11Y.1, "org.a11y.Status", name)], &short()).ok()?.pop()?)
    }
}

impl Bus for Atspi {
    fn there(&self) -> bool {
        self.wire().is_ok()
    }

    fn switched(&self) -> Option<bool> {
        self.status("IsEnabled")
    }

    fn switch(&self, to: bool) {
        // a screen reader that came meanwhile needs it
        if !to && self.status("ScreenReaderEnabled") == Some(true) {
            return;
        }
        if let Some(w) = self.session() {
            let _ = w.all(vec![call(A11Y.0, A11Y.1, "org.freedesktop.DBus.Properties", "Set", &("org.a11y.Status", "IsEnabled", Value::from(to)))], &short());
        }
    }

    fn apps(&self, clock: &Clock) -> Result<Vec<(Obj, i32)>, Miss> {
        let w = self.wire()?;
        let all = objs(w.one(call("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root", ELEMENT, "GetChildren", &()), clock)?.ok_or(Miss::NoAnswer)?);
        let pids = w.all(all.iter().map(|a| call(DAEMON.0, DAEMON.1, DAEMON.2, "GetConnectionUnixProcessID", &a.bus.as_str())).collect(), clock)?;
        Ok(all.into_iter().zip(pids).filter_map(|(a, p)| Some((a, read::<u32>(&p?)? as i32))).collect())
    }

    fn kit(&self, root: &Obj, clock: &Clock) -> Result<Kit, Miss> {
        let name: Option<String> = value(&self.wire()?.all(vec![get(&root.bus, &root.path, "org.a11y.atspi.Application", "ToolkitName")], clock)?.pop().flatten());
        Ok(Kit::of(&name.unwrap_or_default()))
    }

    fn ask(&self, of: &[Obj], kit: Kit, clock: &Clock) -> Result<Vec<Option<Said>>, Miss> {
        const EACH: usize = 9;
        let w = self.wire()?;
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
            let kinds: Vec<String> = read(a[5].as_ref()?)?;
            Some(Said {
                number: read(a[0].as_ref()?)?, role: read(a[1].as_ref()?)?, name: value(&a[2])?, description: value(&a[3]),
                states: states.iter().take(2).rev().fold(0, |all, s| all << 32 | u64::from(*s)),
                kinds: kinds.iter().filter_map(|k| k.strip_prefix("org.a11y.atspi.")).map(str::to_string).collect(),
                kids: objs(read(a[6].as_ref()?)?), place: (place(&a[7]), place(&a[8])), ..Said::default()
            })
        }).collect();

        // How much of the rest there is. Up to 4.18, GTK 4 tells the plain text of a field that shows only dots, and does not say
        // that it is for a password: it is asked first what the field shows.
        const ALL: u32 = 4;   // the whole paragraph
        let has = |s: &Option<Said>, k: &str| s.as_ref().is_some_and(|s| s.kinds.iter().any(|x| x == k));
        let guarded = |s: &Option<Said>| kit == Kit::Gtk4 && s.as_ref().is_some_and(|s| s.role != "label" && s.states & state::MULTI_LINE == 0);
        let more = of.iter().zip(&out).flat_map(|(o, s)| {
            let count = |k: &str, kind, name| if has(s, k) { get(&o.bus, &o.path, kind, name) } else { None };
            // the text of a password is not asked for
            let secret = s.as_ref().is_some_and(|s| rules::secret(&s.role, s.number, ""));
            [count("Action", ACTION, "NActions"), if secret { None } else { count("Text", TEXT, "CharacterCount") }, count("Value", "org.a11y.atspi.Value", "CurrentValue"),
             if !secret && has(s, "Text") && guarded(s) { on(o, TEXT, "GetStringAtOffset", &(0, ALL)) } else { None }]
        }).collect();
        let (mut calls, mut whose) = (vec![], vec![]);
        for ((i, s), a) in out.iter_mut().enumerate().zip(w.all(more, clock)?.chunks(4)) {
            let guarded = guarded(s);
            let Some(s) = s else { continue };
            for n in 0..value::<i32>(&a[0]).unwrap_or(0).min(MAX_ACTIONS) {
                calls.push(on(&of[i], ACTION, "GetName", &n));
                whose.push((i, true));
            }
            s.count = value(&a[1]);
            let shows = a[3].as_ref().and_then(read::<(String, i32, i32)>).map(|t| t.0);
            if guarded && s.count != Some(0) && shows.as_deref().is_none_or(|t| t.is_empty() || rules::hides(t)) {
                s.text = shows.filter(|t| !t.is_empty()).map(|_| "•".into());
            } else if let Some(n) = s.count {
                calls.push(on(&of[i], TEXT, "GetText", &(0, if of.len() == 1 { n } else { n.min(MAX_TEXT) })));
                whose.push((i, false));
            }
            s.number_shown = value(&a[2]);
        }
        for ((i, action), m) in whose.into_iter().zip(w.all(calls, clock)?) {
            let Some(s) = &mut out[i] else { continue };
            let said: Option<String> = m.as_ref().and_then(read);
            // an action without a name keeps its place: they are pressed by number
            if action { s.actions.push(said.unwrap_or_default()) } else { s.text = said }
        }
        Ok(out)
    }

    fn actions(&self, of: &[Obj], clock: &Clock) -> Result<Vec<Vec<String>>, Miss> {
        let w = self.wire()?;
        let counts = w.all(of.iter().map(|o| get(&o.bus, &o.path, ACTION, "NActions")).collect(), clock)?;
        let whose: Vec<(usize, i32)> = counts.iter().enumerate().flat_map(|(i, n)| (0..value::<i32>(n).unwrap_or(0).min(MAX_ACTIONS)).map(move |n| (i, n))).collect();
        let names = w.all(whose.iter().map(|(i, n)| on(&of[*i], ACTION, "GetName", n)).collect(), clock)?;
        let mut out = vec![vec![]; of.len()];
        whose.iter().zip(names).for_each(|((i, _), m)| out[*i].push(m.as_ref().and_then(read).unwrap_or_default()));
        Ok(out)
    }

    fn labels(&self, of: &[Obj], clock: &Clock) -> Result<Vec<String>, Miss> {
        const LABELLED_BY: u32 = 2;
        let w = self.wire()?;
        let all = w.all(of.iter().flat_map(|o| ["GetRelationSet", "GetAttributes"].map(|name| on(o, ELEMENT, name, &()))).collect(), clock)?;
        let label = |m: &Option<Message>| {
            let sets: Vec<(u32, Vec<(String, OwnedObjectPath)>)> = read(m.as_ref()?)?;
            objs(sets.into_iter().find(|s| s.0 == LABELLED_BY)?.1).into_iter().next()
        };
        let names = w.all(all.chunks(2).map(|a| label(&a[0]).and_then(|l| get(&l.bus, &l.path, ELEMENT, "Name"))).collect(), clock)?;
        Ok(all.chunks(2).zip(names).map(|(a, name)| {
            let hint = || a[1].as_ref().and_then(read::<HashMap<String, String>>).and_then(|mut h| h.remove("placeholder-text"));
            value(&name).filter(|n: &String| !n.is_empty()).or_else(hint).unwrap_or_default()
        }).collect())
    }

    fn press(&self, el: &Obj, action: usize, clock: &Clock) -> Result<bool, Miss> {
        self.wire()?.one(on(el, ACTION, "DoAction", &(action as i32)), clock)?.ok_or(Miss::Gone)
    }

    fn set_text(&self, el: &Obj, text: &str, clock: &Clock) -> Result<bool, Miss> {
        self.wire()?.one(on(el, "org.a11y.atspi.EditableText", "SetTextContents", &text), clock)?.ok_or(Miss::Gone)
    }

    fn select(&self, list: &Obj, item: &Obj, clock: &Clock) -> Result<bool, Miss> {
        let w = self.wire()?;
        let at: i32 = w.one(on(item, ELEMENT, "GetIndexInParent", &()), clock)?.filter(|i| *i >= 0).ok_or(Miss::Gone)?;
        w.one(on(list, "org.a11y.atspi.Selection", "SelectChild", &at), clock)?.ok_or(Miss::Gone)
    }

    fn scroll_to(&self, el: &Obj, clock: &Clock) -> Result<bool, Miss> {
        const ANYWHERE: u32 = 6;
        self.wire()?.one(on(el, COMPONENT, "ScrollTo", &ANYWHERE), clock)?.ok_or(Miss::Gone)
    }

    fn locked(&self) -> bool {
        #[cfg(test)]
        if self.open {
            return false;
        }
        let system = self.system.get(|| Builder::system().ok());
        let hint = system.and_then(|w| value(&w.all(vec![get("org.freedesktop.login1", "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session", "LockedHint")], &short()).ok()?.pop()?));
        let savers = || {
            let w = self.session().ok_or(Miss::NoAnswer)?;
            let names: Vec<String> = w.one(call(DAEMON.0, DAEMON.1, DAEMON.2, "ListNames", &()), &short())?.ok_or(Miss::NoAnswer)?;
            let there = LOCKERS.iter().filter(|l| names.iter().any(|n| n == *l));
            let said = w.all(there.map(|l| call(l, &format!("/{}", l.replace('.', "/")), l, "GetActive", &())).collect(), &short())?;
            // one that does not know the question says nothing (GNOME has one); one that does not answer may be showing the lock
            Ok::<_, Miss>(said.iter().filter_map(|m| Some(Some(read::<bool>(m.as_ref()?)?))).collect())
        };
        rules::locked(hint, &savers().unwrap_or_else(|_| vec![None]))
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
