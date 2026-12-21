// The Linux driver: looks at and acts in one app over the accessibility bus, the same on X11 and on Wayland, so the user keeps
// the mouse, the keyboard and the app in front. The X server gives the picture, and after a yes the mouse; on Wayland the user shares
// a window for the picture, and there is no mouse. Every public call may take some seconds when the app is slow: never call it on the main thread. The lock guards only this driver's notes and is
// never held across a call to an app, so a hanging app delays nobody else.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::driver::{parse_combo, undisturbed, went_to, About, Act, AppId, Combo, Control, Driver, Fail, Outcome, Seen, Target};
use super::evidence::{at_rest, bare, differ, evidence, one_break, outcome, renamed, shows, typed_changed, Lines};
use super::risk::{line_break, presses, returns};
use super::system::System;
use hands::clickable;
use read::{missed, own, Node, snap, stopped, tops, Bus, Clock, Installed, Miss, Obj, Proc, Said, Snap, MAX_NODES};
use rules::{is_shared, readable, set_outcome, state, Kit};
use screen::{covered, matched, shown, Screen};
use switch::Switch;
use wayland::{Top, Windows};

#[cfg(target_os = "linux")]
mod atspi;
#[cfg(any(target_os = "linux", test))]
mod line;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod proc;
mod hands;
#[cfg(target_os = "linux")]
pub mod portal;
mod read;
mod rules;
mod screen;
mod switch;
mod wayland;
#[cfg(test)]
mod tests;
#[cfg(target_os = "linux")]
pub mod x11;

/// The driver of this computer, on X11 and on Wayland.
#[cfg(target_os = "linux")]
pub(super) fn driver() -> Option<Arc<dyn Driver>> {
    Some(Arc::new(here()))
}

#[cfg(target_os = "linux")]
fn here() -> LinuxDriver {
    let sys = System::here();
    // an X server beside Wayland knows only some of the windows, and not who uses them
    let screen = (sys == System::X11).then(|| Arc::new(x11::X11::default()) as Arc<dyn Screen>);
    let mut d = LinuxDriver::new(sys, Arc::new(atspi::Atspi::default()), screen, Some(crate::state_dir().join("accessibility-on")));
    d.windows = (sys == System::Wayland).then(|| Windows::new(Arc::new(portal::Portal::default()), crate::state_dir().join("shared-windows.json")));
    d
}

/// For an app to show its controls after it was told to; all reading before an act; waiting for a change to show; a question
/// outside a session.
const WAKE: Duration = Duration::from_secs(4);
const READ: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_millis(1200);
const ASK: Duration = Duration::from_millis(1500);
/// A change of nothing but numbers must hold for this long: a clock ticks again by then.
const TICK: Duration = Duration::from_millis(1100);
const CALM: Duration = Duration::from_millis(400);
const MAX_CONTROLS: usize = 500;

/// So many parts of what is pressed are asked again right before.
const MAX_PARTS: usize = 63;

static NEVER: AtomicBool = AtomicBool::new(false);

const NO_PRESS: &str = "what is there takes no press in the background";
const NO_BUS: &str = "The accessibility service of this computer does not answer. Ask the user to install the package at-spi2-core and to log in again.";

/// What the driver remembers of one process between two calls.
struct Notes {
    app: AppId,
    /// The controls of the newest look, its window, and the size of that.
    controls: Vec<(Control, Obj)>,
    win: Option<(Obj, Option<[f64; 2]>)>,
    view: View,
    /// Why the act `target` was asked for last cannot be done in the background.
    refused: Option<Fail>,
    /// The controls `target` gave since then that were in no look.
    other: Vec<(String, Obj)>,
    /// What every element said at the last look and the last `target` since the last act.
    lines: Vec<Lines<Obj>>,
    /// It was read once, so it shows its controls.
    read: bool,
    ended: Arc<AtomicBool>,
}

/// How the picture of the last look lies on the window as the app counts it.
#[derive(Clone, Copy)]
struct View {
    /// Where the picture begins, and how large a part of the window it shows. None: there is none.
    corner: [f64; 2],
    size: Option<[f64; 2]>,
}

impl View {
    const NONE: View = View { corner: [0.0; 2], size: None };
    fn show(&self, mut c: Control) -> Control {
        // one without a known place stays so
        if c.frame != [0.0; 4] {
            c.frame[0] -= self.corner[0];
            c.frame[1] -= self.corner[1];
        }
        c
    }
    /// A point, counted from where the picture begins, in the window as the app counts it.
    fn point(&self, x: f64, y: f64) -> Result<(f64, f64), Fail> {
        if self.size.is_some_and(|s| !(0.0..s[0]).contains(&x) || !(0.0..s[1]).contains(&y)) {
            return Err(Fail::Other("that point is outside the picture".into()));
        }
        Ok((x + self.corner[0], y + self.corner[1]))
    }
}

type Key = (String, i32, u64);

fn key_of(app: &AppId) -> Key {
    (app.id.to_lowercase(), app.pid, app.started)
}

pub struct LinuxDriver {
    sys: System,
    bus: Arc<dyn Bus>,
    /// None: pictures and the mouse are not there.
    screen: Option<Arc<dyn Screen>>,
    /// Wayland: the windows the user shares, for pictures.
    windows: Option<Windows>,
    apps: Mutex<HashMap<Key, Notes>>,
    switch: Switch,
    next: AtomicU64,
    max_nodes: usize,
}

/// The app an act is in, checked.
struct Open<'a> {
    app: &'a AppId,
    ended: Arc<AtomicBool>,
    since: Instant,
    /// With the mouse: where it was when the act began.
    hands: Option<Option<(f64, f64)>>,
    driver: &'a LinuxDriver,
    /// The chat that looks (Wayland: it sees only a window the user chose for it); "" for an act, which goes by what its session read.
    chat: &'a str,
}

impl Open<'_> {
    fn clock(&self, limit: Duration) -> Clock<'_> {
        Clock::new(limit, &self.ended)
    }
    fn miss(&self, m: Miss) -> Fail {
        missed(m, &self.app.name)
    }
    fn alive(&self) -> Result<(), Fail> {
        if self.ended.load(Relaxed) {
            return Err(stopped());
        }
        if self.driver.runs(self.app) { Ok(()) } else { Err(Fail::LookAgain) }
    }
    /// Asked as late as possible before the app is touched.
    fn may_act(&self) -> Result<(), Fail> {
        self.alive()?;
        undisturbed(self.driver, self.app, self.hands.is_some(), self.pointer(), self.since)
    }
    fn pointer(&self) -> Option<(f64, f64)> {
        self.hands.flatten()
    }
}

fn needs_mouse(why: &str) -> Fail {
    Fail::NeedsMouse(why.into())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// How an act is done, settled before anything in the app is touched. The numbers are places in the reading.
#[derive(Debug)]
enum Way {
    Press(usize),
    Select { list: Obj, item: usize },
    SetText(usize),
    Show(usize),
    /// With the mouse or the keyboard: at this point of the window, and at what has the focus.
    Click(f64, f64),
    Wheel,
    Type,
    Key(Combo),
}

impl Way {
    fn at(&self) -> Option<usize> {
        match self {
            Way::Press(i) | Way::SetText(i) | Way::Show(i) | Way::Select { item: i, .. } => Some(*i),
            _ => None,
        }
    }
    fn by_hand(&self) -> bool {
        self.at().is_none()
    }
}

/// What goes to the window in front here, whatever is in it.
fn keys(act: &Act) -> Result<(), Fail> {
    match act {
        Act::Type(_) | Act::Key(_) => Err(needs_mouse("keys go to the window in front here")),
        Act::Scroll(None, ..) => Err(needs_mouse("only a control out of sight can be scrolled to")),
        _ => Ok(()),
    }
}

/// Refuses what cannot work in the background, and with the mouse (`hands`) what cannot work at all.
fn way(sys: System, act: &Act, f: &Found, s: &Snap, hands: bool) -> Result<Way, Fail> {
    let node = f.at.map(|i| (i, &s.nodes[i]));
    if hands {
        return match act {
            Act::Click(..) => f.point.map(|(x, y)| Way::Click(x, y)).ok_or(Fail::LookAgain),
            Act::Press(_) => {
                let (i, n) = node.ok_or(Fail::LookAgain)?;
                let real = clickable(i, n, s).map(|(x, y)| Way::Click(x, y));
                real.or_else(|| n.press.then(|| s.list_of(i).map_or(Way::Press(i), |l| Way::Select { list: l.obj.clone(), item: i })))
                    .ok_or_else(|| Fail::Other("something else is at the middle of this control: use click there".into()))
            }
            Act::SetText(..) => way(sys, act, f, s, false).map_err(|f| match f {
                Fail::NeedsMouse(why) => Fail::Other(format!("{why}: click it and type")),
                f => f,
            }),
            Act::Type(_) => Ok(Way::Type),
            Act::Key(k) => parse_combo(sys, k).map(Way::Key).ok_or_else(|| Fail::Other(format!("{k:?} is not a key"))),
            Act::Scroll(..) => Ok(Way::Wheel),
            Act::Open => Err(Fail::LookAgain),
        };
    }
    keys(act)?;
    match act {
        Act::Press(_) | Act::Click(..) => {
            let (i, _) = node.filter(|(_, n)| n.press).ok_or_else(|| needs_mouse(NO_PRESS))?;
            if sys == System::X11 && s.opens_menu(i) {
                return Err(needs_mouse("a menu that opens here takes the keys from the app the user types in"));
            }
            Ok(s.list_of(i).map_or(Way::Press(i), |l| Way::Select { list: l.obj.clone(), item: i }))
        }
        Act::SetText(..) => match node.ok_or(Fail::LookAgain)? {
            (_, n) if !n.is_text() => Err(Fail::Other("this is not a text field".into())),
            (_, n) if !n.writes => Err(needs_mouse("this field does not let its text be set")),
            (i, _) => Ok(Way::SetText(i)),
        },
        Act::Scroll(..) => {
            let (i, _) = node.filter(|(i, _)| s.out_of_sight(*i)).ok_or_else(|| needs_mouse("only a control out of sight can be scrolled to"))?;
            Ok(Way::Show(i))
        }
        Act::Type(_) | Act::Key(_) | Act::Open => Err(Fail::LookAgain),
    }
}

/// What an act would hit, found in one reading.
struct Found {
    at: Option<usize>,
    /// All that the act may press or change: each of them must still be what it was right before.
    touched: Vec<usize>,
    target: Target,
    /// A click: the point as the app counts it. Keys: what has the focus, and the button Return presses.
    point: Option<(f64, f64)>,
    focus: Option<usize>,
    default: Option<(Obj, String)>,
}

/// The text of a field, and the caret and how much is selected, in UTF-16 units.
type Field = (String, Option<(usize, usize)>);

impl LinuxDriver {
    /// `mark`: the file that remembers a switch that is on.
    pub fn new(sys: System, bus: Arc<dyn Bus>, screen: Option<Arc<dyn Screen>>, mark: Option<std::path::PathBuf>) -> Self {
        LinuxDriver { sys, screen, windows: None, switch: Switch::new(bus.clone(), mark), bus, apps: Mutex::default(), next: AtomicU64::new(1), max_nodes: MAX_NODES }
    }

    // only for a short read or write of the notes; never call an app while this is held
    fn notes(&self) -> MutexGuard<'_, HashMap<Key, Notes>> {
        lock(&self.apps)
    }
    /// The notes of the session `o` belongs to; after its `release` there are none, and nothing may bring them back.
    fn note<T>(&self, o: &Open, f: impl FnOnce(&mut Notes) -> T) -> Result<T, Fail> {
        self.notes().get_mut(&key_of(o.app)).filter(|n| Arc::ptr_eq(&n.ended, &o.ended)).map(f).ok_or_else(stopped)
    }
    fn begin(&self, app: &AppId) {
        self.notes().entry(key_of(app)).or_insert_with(|| Notes { app: app.clone(), controls: vec![], win: None, view: View::NONE, refused: None, other: vec![], lines: vec![], read: false, ended: Arc::default() });
    }

    fn runs(&self, app: &AppId) -> bool {
        self.bus.process(app.pid).is_some_and(|p| p.started == app.started && p.id.eq_ignore_ascii_case(&app.id))
    }

    /// The app, when it is still the same process. `new`: this may start a session; an act does not, it belongs to the session
    /// its target came from.
    fn enter<'a>(&'a self, app: &'a AppId, new: bool) -> Result<Open<'a>, Fail> {
        let since = Instant::now();
        if app.pid <= 0 {
            return Err(Fail::Other(format!("{} is not running", app.name)));
        }
        if !self.runs(app) {
            return Err(Fail::LookAgain);
        }
        if new {
            self.begin(app);
            self.switch.on();
        }
        let ended = self.notes().get(&key_of(app)).ok_or_else(stopped)?.ended.clone();
        Ok(Open { app, ended, since, hands: None, driver: self, chat: "" })
    }

    /// What the process has on the bus. All that is read or touched must belong to these, see `own`.
    fn roots(&self, pid: i32, clock: &Clock) -> Result<Vec<Obj>, Miss> {
        Ok(self.bus.apps(clock)?.into_iter().filter(|a| a.1 == pid).map(|a| a.0).collect())
    }

    /// A reading of the app. The first one of a session waits until the app shows its controls. `first`: before an act, so it
    /// must know what can be pressed.
    fn read(&self, o: &Open, first: bool) -> Result<Snap, Fail> {
        let (noted, known) = self.note(o, |n| (n.win.clone(), n.read))?;
        // the one the user shares is the one there are pictures of
        let shared = self.windows.as_ref().and_then(|w| w.of(o.chat, &key_of(o.app))).or(noted.map(|w| w.0));
        let once = |clock: &Clock| {
            let roots = self.roots(o.app.pid, clock).map_err(|m| o.miss(m))?;
            if roots.is_empty() {
                return Ok(None);
            }
            snap(&*self.bus, &o.app.name, &roots, self.sys, shared.as_ref(), first, self.max_nodes, clock).map(Some)
        };
        let t = Instant::now();
        loop {
            let s = once(&o.clock(READ));
            o.alive()?;
            let late = known || t.elapsed() >= WAKE;
            match s {
                // an element that went away while the window was read is not in the next reading
                Ok(Some(s)) if s.cut && s.nodes.len() < self.max_nodes && t.elapsed() < READ / 2 => {}
                Ok(Some(s)) if s.kit == Kit::Chromium && s.is_bare() && late => return Err(Fail::Other(Kit::Chromium.no_tree().into())),
                Ok(Some(s)) if late || if s.kit.web() { s.has_page() } else { !s.is_bare() } => {
                    self.note(o, |n| n.read = true)?;
                    return Ok(s);
                }
                Ok(None) if late => return Err(Fail::Other(self.bus.built_with(o.app.pid).no_tree().into())),
                Err(f) if late || f == Fail::Minimized || f == o.miss(Miss::NoAnswer) => return Err(f),
                _ => sleep(Duration::from_millis(150)),
            }
        }
    }

    /// What the act would hit, from a fresh reading of the app. An id counts only while its control is what it was when it was seen.
    fn find(&self, o: &Open, act: &Act, s: &Snap) -> Result<Found, Fail> {
        let (view, noted) = self.note(o, |n| (n.view, n.win.clone()))?;
        let (mut point, mut focus, mut may) = (None, None, vec![]);
        let (at, way) = match act {
            Act::Press(id) | Act::SetText(id, _) | Act::Scroll(Some(id), ..) => {
                let seen = self.note(o, |n| n.controls.iter().find(|(c, _)| c.id == *id).cloned())?;
                let (then, obj) = seen.ok_or(Fail::LookAgain)?;
                let at = s.find(&obj).ok_or(Fail::LookAgain)?;
                // a page's name is its title and changes all the time; scrolling it is the same act whatever it is called
                let scroll = matches!(act, Act::Scroll(..)) && s.nodes[at].role == "AXWebArea";
                if !scroll && !then.same(&s.nodes[at].control(id.clone())) {
                    return Err(Fail::LookAgain);
                }
                (Some(at), vec![])
            }
            Act::Click(x, y) => {
                let (win, then) = noted.ok_or(Fail::LookAgain)?;
                // in a window of another size the point is something else
                let same = then.zip(s.size()).is_some_and(|(a, b)| (a[0] - b[0]).abs() <= 1.0 && (a[1] - b[1]).abs() <= 1.0);
                if win != s.win || !same {
                    return Err(Fail::LookAgain);
                }
                let p = view.point(*x, *y)?;
                point = Some(p);
                let (at, mut way, hit) = s.hit(p.0, p.1);
                may = hit;
                if at.is_none() {
                    way.extend(&may);
                }
                (at, way)
            }
            Act::Type(_) | Act::Key(_) => {
                focus = s.focus();
                let holds = |i: &usize| matches!(s.nodes[*i].role, "AXGroup" | "AXScrollArea" | "AXWebArea" | "AXRow");
                match focus {
                    Some(i) if !holds(&i) => (Some(i), vec![]),
                    // a row of a web page: no known control, but Space presses it
                    Some(i) if presses(act) && s.nodes[i].press && s.nodes[i].role != "AXWebArea" => (None, vec![i]),
                    _ => (None, vec![]),
                }
            }
            Act::Scroll(None, ..) | Act::Open => (None, vec![]),
        };
        let keys = matches!(act, Act::Type(_) | Act::Key(_));
        let default = if keys { s.default()? } else { None };
        let mut pressed: Vec<usize> = match act {
            Act::Press(_) => at.into_iter().collect(),
            Act::Click(..) => may,
            _ if presses(act) => at.into_iter().chain(way.iter().copied()).filter(|i| !s.nodes[*i].is_text()).collect(),
            _ => vec![],
        };
        pressed.extend(default.filter(|_| returns(act)));
        let mut under: Vec<_> = way.iter().map(|i| &s.nodes[*i]).collect();
        for n in pressed.iter().flat_map(|i| s.inside(*i)) {
            if !under.iter().any(|u| u.obj == n.obj) {
                under.push(n);
            }
        }
        let unsaid = pressed.iter().any(|i| s.is_unsaid(*i)) || under.iter().any(|n| s.find(&n.obj).is_some_and(|i| s.is_unsaid(i)));
        // the id stands for one element, so `act` can tell another one that looks the same
        let target = self.note(o, |n| {
            let mut known = |x: &Node| {
                let seen = n.controls.iter().map(|(c, e)| (&c.id, e)).chain(n.other.iter().map(|(i, e)| (i, e)));
                let id = seen.filter(|(_, e)| **e == x.obj).map(|(i, _)| i.clone()).next().unwrap_or_else(|| {
                    let id = format!("{}-at", self.next.fetch_add(1, Relaxed));
                    n.other.push((id.clone(), x.obj.clone()));
                    id
                });
                view.show(x.control(id))
            };
            // GTK 4 tells nobody which button Return presses
            let partial = s.partial || (returns(act) && s.kit == Kit::Gtk4 && default.is_none());
            let t = Target { control: at.map(|i| known(&s.nodes[i])), under: under.into_iter().map(&mut known).collect(),
                             default: default.map(|i| known(&s.nodes[i])), dialog: s.dialog(), partial, unsaid };
            let old = n.other.len().saturating_sub(2 * MAX_NODES);
            n.other.drain(..old);
            t
        })?;
        pressed.extend(at.filter(|i| !pressed.contains(i)));
        Ok(Found { at, target, point, focus, touched: pressed, default: default.map(|i| (s.nodes[i].obj.clone(), s.nodes[i].name.clone())) })
    }

    fn do_act(&self, app: &AppId, act: &Act, target: &Target, hands: bool) -> Result<Outcome, Fail> {
        let mut o = self.enter(app, false)?;
        if hands {
            o.hands = Some(self.pointer());
        }
        let before = self.read(&o, true)?;
        let found = self.find(&o, act, &before)?;
        if !target.holds(&found.target) {
            return Err(Fail::LookAgain);
        }
        let way = way(self.sys, act, &found, &before, hands)?;
        if hands { self.in_front(&o, act, target, &way, &found, &before) } else { self.finish(&o, act, &way, &found, &before) }
    }

    /// The element as it is now, when it and what is in it are still what they were in the reading.
    fn still(&self, node: &Node, at: usize, s: &Snap, clock: &Clock) -> Result<Said, Miss> {
        let of: Vec<&Node> = std::iter::once(node).chain(s.inside(at).into_iter().take(MAX_PARTS)).collect();
        let objs: Vec<Obj> = of.iter().map(|n| &n.obj).chain(node.named_by.as_ref().map(|l| &l.0)).cloned().collect();
        let now = self.bus.ask(&objs, s.kit, clock)?;
        let named = node.named_by.as_ref().is_none_or(|l| now.last().and_then(|s| s.as_ref()).is_some_and(|s| s.name.trim() == l.1));
        let same = named && now.len() == objs.len() && of.iter().zip(&now).all(|(n, s)| s.as_ref().is_some_and(|s| n.still(s)));
        now.into_iter().next().flatten().filter(|_| same).ok_or(Miss::Gone)
    }

    /// Touch the app. An error says that nothing was done, if it does not say otherwise. Gives what the element said right before,
    /// and whether the app said yes.
    fn perform(&self, o: &Open, act: &Act, way: &Way, at: usize, s: &Snap) -> Result<(Said, bool), Fail> {
        let clock = o.clock(READ);
        let (node, miss) = (&s.nodes[at], |m| o.miss(m));
        let el = &node.obj;
        let press = if let Way::Press(_) = way {
            let names = self.bus.actions(std::slice::from_ref(el), &clock).map_err(miss)?.pop().unwrap_or_default();
            rules::press(node.role, node.web, &names).ok_or_else(|| needs_mouse(NO_PRESS))?
        } else {
            0
        };
        // what is touched belongs to the process that was judged
        let roots = self.roots(o.app.pid, &clock).map_err(miss)?;
        if !own(&roots, el) || matches!(way, Way::Select { list, .. } if !own(&roots, list)) {
            return Err(Fail::LookAgain);
        }
        // the gate looked at the user before the reading, which took time
        o.may_act()?;
        let was = self.still(node, at, s, &clock).map_err(miss)?;
        o.alive()?;   // each question above took time, and a Stop may have come
        let done = match (way, act) {
            (Way::Press(_), _) => self.bus.press(el, press, &clock),
            (Way::Select { list, .. }, _) => self.bus.select(list, el, &clock),
            (Way::SetText(_), Act::SetText(_, text)) => self.bus.set_text(el, text, &clock),
            (Way::Show(_), _) => self.bus.scroll_to(el, &clock),
            _ => return Err(Fail::LookAgain),
        };
        match (done, way) {
            (Ok(true), _) => Ok((was, true)),
            // a press that opens a dialog may answer only when the dialog is closed
            (Err(Miss::NoAnswer), _) => Ok((was, false)),
            // GTK says that it cannot scroll, also by an error
            (_, Way::Show(_)) => Err(needs_mouse("this app does not scroll in the background")),
            (Ok(false), _) => Err(Fail::Other("the app refused it".into())),
            // an error of the app: it may have done it first, or closed the window with the button
            (Err(Miss::Gone), _) => Ok((was, false)),
            (Err(Miss::Stopped), _) => Err(stopped().began(None)),
        }
    }

    /// What a text that was set came to. Only the field itself tells it.
    fn text_set(&self, o: &Open, node: &Node, kit: Kit, was: Said, sure: bool, want: &str) -> Outcome {
        if node.secure {
            return Outcome::NotKnown;   // what it changed is not readable
        }
        let (was, t) = (readable(was.text, was.count), Instant::now());
        loop {
            let settled = t.elapsed() >= SETTLE;
            let now = self.one(o, node, kit);
            let secret = now.as_ref().is_some_and(|s| rules::secret(&s.role, s.number, s.text.as_deref().unwrap_or("")));
            let now = now.and_then(|s| readable(s.text, s.count));
            match set_outcome(was.as_deref(), now.as_deref(), want) {
                Outcome::Done => return Outcome::Done,
                _ if o.ended.load(Relaxed) => return Outcome::NotKnown,
                _ if !settled => sleep(Duration::from_millis(80)),
                // it hides what it holds, so that is told to nobody
                _ if secret => return Outcome::NotKnown,
                Outcome::NoVisibleChange if !sure => return Outcome::NotKnown,
                r => return r,
            }
        }
    }

    fn one(&self, o: &Open, node: &Node, kit: Kit) -> Option<Said> {
        self.bus.ask(std::slice::from_ref(&node.obj), kit, &o.clock(ASK)).ok()?.pop().flatten()
    }

    /// None: it did not say it, or it hides it.
    fn field(&self, o: &Open, node: &Node, kit: Kit) -> Option<Field> {
        let now = self.one(o, node, kit)?;
        let text = readable(now.text, now.count).filter(|t| !rules::secret(&now.role, now.number, t))?;
        let units = |n: usize| text.chars().take(n).map(char::len_utf16).sum::<usize>();
        let caret = self.bus.caret(&node.obj, &o.clock(ASK)).ok().flatten().map(|(from, len)| (units(from), units(from + len) - units(from)));
        Some((text, caret))
    }

    /// Do the act on the target that was found, and read what it changed.
    fn finish(&self, o: &Open, act: &Act, way: &Way, f: &Found, before: &Snap) -> Result<Outcome, Fail> {
        let node = way.at().or(f.at).map(|i| &before.nodes[i]);
        let secure = node.is_some_and(|n| n.secure);
        // what is typed goes into this field
        let into = node.filter(|n| matches!(act, Act::Type(_) | Act::Key(_)) && n.is_text());
        let held = into.filter(|_| !secure).and_then(|n| Some((n, self.field(o, n, before.kit)?)));
        let (was, sure) = match way.at() {
            Some(at) => self.perform(o, act, way, at, before)?,
            None => self.by_hand(o, act, way, f, before).map(|()| (Said::default(), true))?,
        };
        if secure && matches!(act, Act::Type(_)) {
            return Ok(Outcome::NotKnown);   // what it changed is not readable
        }
        let Ok(then) = self.note(o, |n| std::mem::take(&mut n.lines)) else { return Ok(Outcome::NotKnown) };
        if let (Way::SetText(_), Act::SetText(_, want), Some(node)) = (way, act, node) {
            return Ok(self.text_set(o, node, before.kit, was, sure, want));
        }
        let focus_counts = matches!(way, Way::Click(..) | Way::Key(_));
        let focus = |s: &Snap| s.focus().map(|i| s.nodes[i].obj.clone());
        let then: Vec<_> = then.into_iter().map(|t| renamed(&before.lines, t)).collect();
        let (then_bare, before_bare) = (then.iter().map(bare).collect::<Vec<_>>(), bare(&before.lines));
        let t = Instant::now();
        // since when only numbers differ, and how they stood a moment later, when a scroll has come to its end
        let (mut ticked, mut stood): (Option<Instant>, Option<(Instant, Lines<Obj>)>) = (None, None);
        let mut other = |ticked: &mut Option<Instant>, sent: bool| {
            // what is missing from a reading would look like a change
            let s = self.read(o, false).ok().filter(|s| before.comparable(s))?;
            if let Act::Type(t) = act {
                // it shows without the Return that sent it; in a field that is not known it must all be there
                return shows(&then, &before.lines, s.lines, if sent { t.trim_matches(line_break) } else { t });
            }
            if focus_counts && differ(&focus(&s), &focus(before)) {
                return Some(true);
            }
            let lines = renamed(&before.lines, s.lines);
            let r = evidence(&then, &before.lines, &lines);
            if r != Some(true) || evidence(&then_bare, &before_bare, &bare(&lines)) == Some(true) {
                return r;
            }
            if let Some((at, then_stood)) = &stood {
                let still = at.elapsed() >= TICK && evidence(&then, &before.lines, &at_rest(then_stood, lines)) == Some(true);
                return still.then_some(true);
            }
            if ticked.get_or_insert_with(Instant::now).elapsed() >= CALM {
                stood = Some((Instant::now(), lines));
            }
            None
        };
        loop {
            // what changes while a reading is made may be missing in it, so one that began later has the last word
            let settled = t.elapsed() >= SETTLE;
            // what the line of a list itself says; None: nothing that counts
            let own = if let (Way::Select { .. }, Some(node)) = (way, node) {
                self.one(o, node, before.kit).map(|s| s.states & state::SELECTED != 0 && was.states & state::SELECTED == 0)
            } else {
                None
            };
            let field = held.as_ref().and_then(|(n, was)| Some((was, self.field(o, n, before.kit)?)));
            // the field holds what it held before: what was typed may have been sent
            let sent = matches!((act, &field), (Act::Type(t), Some((was, now))) if t.chars().any(line_break) && one_break(&was.0) == one_break(&now.0));
            let typed = field.as_ref().and_then(|(was, now)| match act {
                Act::Type(t) => typed_changed(&was.0, was.1, &now.0, t),
                _ => Some(now.0 != was.0 || differ(&now.1, &was.1)),
            });
            let only_field = matches!(act, Act::Type(_)) && held.is_some() && !sent;
            let own = own.or(typed.filter(|c| *c || only_field));
            let rest = if own.is_none() && !only_field { other(&mut ticked, sent) } else { None };
            let over = ticked.map_or(settled, |at| at.elapsed() >= CALM + TICK + Duration::from_millis(400));
            if own.or(rest) == Some(true) || over {
                // a field that does not say what it holds may hold something else now
                let known = own.or(rest).filter(|c| *c || into.is_none() || field.is_some());
                // whether another window covers a browser, so that it reports old text, is not known here
                return Ok(match outcome(known, before.kit.web() && o.hands.is_none()) {
                    Outcome::NoVisibleChange if !sure => Outcome::NotKnown,
                    r => r,
                });
            }
            if o.ended.load(Relaxed) {
                return Ok(Outcome::NotKnown);
            }
            sleep(Duration::from_millis(80));
        }
    }

    /// The process whose window is active, as the X server knows it. None: not known. Some(None): no window is.
    fn front_pid(&self) -> Option<Option<i32>> {
        let active = self.screen.as_ref()?.active(&Clock::new(ASK, &NEVER)).ok()?;
        active.map_or(Some(None), |a| a.1.map(Some))
    }

    /// Whether a window of the app is the active one. None: not known.
    fn active(&self, pid: i32) -> Option<bool> {
        let front = self.front_pid();
        if front == Some(Some(pid)) {
            return Some(true);
        }
        // the window of an app from Flatpak belongs to another process than the one on the bus, which has no id
        let other = front.is_some_and(|f| f.is_none_or(|p| self.bus.process(p).is_some_and(|p| !p.id.is_empty())));
        self.says_active(pid).or(other.then_some(false))
    }

    /// The same, as its own windows say it.
    fn says_active(&self, pid: i32) -> Option<bool> {
        let clock = Clock::new(ASK, &NEVER);
        let roots = self.roots(pid, &clock).ok()?;
        // not on the bus: nothing can be done in it, and when it comes it says so
        let Some(root) = roots.first() else { return Some(false) };
        let kit = self.bus.kit(root, &clock).ok()?;
        let tops = tops(&*self.bus, &roots, kit, &clock).ok()?;
        let active = tops.there.iter().any(|t| t.1.states & state::ACTIVE != 0);
        // some never say it, like Chrome and what is built like it, and of some nobody knows
        if !active && (!kit.says_active() || tops.more) { None } else { Some(active) }
    }

    /// The picture of the window that was read, how many of its pixels one point is, whether others cover the window, and how it
    /// lies on it.
    fn picture(&self, o: &Open, s: &Snap) -> Result<(Vec<u8>, f64, bool, View), String> {
        if let Some(w) = &self.windows {
            let (jpeg, scale, view) = w.picture(o.chat, &key_of(o.app), &s.win, s.kit, s.size(), &o.clock(READ))?;
            return Ok((jpeg, scale, false, view));   // nobody tells what covers it
        }
        let screen = self.screen.as_deref().ok_or("this desktop gives none")?;
        let (clock, no) = (o.clock(READ), |_| "the X server did not answer".to_string());
        let all = screen.windows(&clock).map_err(no)?;
        let active = screen.active(&clock).map_err(no)?.map(|a| a.0);
        let (win, fit) = matched(&all, o.app.pid, s.kit, s.title(), s.size(), active)?;
        // what another app draws into this window was not given to the agent
        let own = || screen.inside(win, &clock).map_err(no).and_then(|all| {
            if all.iter().all(|p| self.part_of(o.app, *p)) { Ok(()) } else { Err("another app draws in its window".into()) }
        });
        own()?;
        let (jpeg, scale) = screen.picture(win, fit.scale, &clock)?;
        own()?;
        let [x, y, w, h] = shown(win).map(f64::from);
        let corner = [(x - fit.corner[0]) / fit.scale, (y - fit.corner[1]) / fit.scale];
        Ok((jpeg, scale, covered(win, &all), View { corner, size: Some([w / fit.scale, h / fit.scale]) }))
    }

    /// The windows of every copy of an app.
    fn windows_of(&self, id: &str) -> Vec<Top> {
        let clock = Clock::new(READ, &NEVER);
        let of = |app: AppId| {
            let roots = self.roots(app.pid, &clock).ok()?;
            let kit = self.bus.kit(roots.first()?, &clock).ok()?;
            let size = |s: &Said| rules::place(kit, self.sys, s.place, s.place, [0, 0]).map(|p| [p[2], p[3]]);
            let all = tops(&*self.bus, &roots, kit, &clock).ok()?.there;
            Some(all.into_iter().filter_map(|(o, s)| Some((key_of(&app), o, (kit, size(&s)?)))).collect::<Vec<_>>())
        };
        self.copies(id).into_iter().filter_map(|c| of(c.0)).flatten().collect()
    }

    /// The process of the app, or one that it started of the same program, as a browser does.
    fn part_of(&self, app: &AppId, pid: i32) -> bool {
        let ups = std::iter::successors(self.bus.process(pid), |p| self.bus.process(p.parent));
        ups.take(10).take_while(|p| p.id.eq_ignore_ascii_case(&app.id)).any(|p| p.pid == app.pid)
    }

    /// Every app that runs: what is on the accessibility bus first. Of a program that starts itself again (a browser) only the
    /// one process that has the windows.
    fn running(&self) -> Vec<Proc> {
        let all = self.bus.processes();
        let on_bus: Vec<i32> = self.bus.apps(&Clock::new(ASK, &NEVER)).unwrap_or_default().into_iter().map(|a| a.1).collect();
        let by_pid: HashMap<i32, &Proc> = all.iter().map(|p| (p.pid, p)).collect();
        let top = |p: &Proc| {
            let mut at = p.pid;
            while let Some(up) = by_pid.get(&at).and_then(|p| by_pid.get(&p.parent)).filter(|up| up.id == p.id) {
                at = up.pid;
            }
            at
        };
        let shown: Vec<i32> = all.iter().filter(|p| on_bus.contains(&p.pid)).map(top).collect();
        let (mut first, rest): (Vec<&Proc>, Vec<&Proc>) = all.iter().filter(|p| !p.id.is_empty()).partition(|p| on_bus.contains(&p.pid));
        first.extend(rest.into_iter().filter(|p| top(p) == p.pid && !shown.contains(&p.pid)));
        first.into_iter().cloned().collect()
    }
}

/// Whether this entry of the desktop starts this process: by its id or file, or by its folder, as a browser is started by a script
/// beside it.
fn starts(e: &Installed, p: &Proc) -> bool {
    fits(e, p) || (e.entry.id.is_none() && !p.id.is_empty() && folder(&e.program) == folder(&p.exe) && !is_shared(folder(&p.exe)))
}

fn fits(e: &Installed, p: &Proc) -> bool {
    match &e.entry.id {
        Some(id) => *id == p.id,
        None => !p.id.is_empty() && e.program.rsplit('/').next() == Some(&p.id),
    }
}

fn folder(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |d| d.0)
}

/// With the name the user knows: that of the process itself, else the shortest one, where an app has an entry for each of its parts.
fn app_id(p: &Proc, installed: &[Installed]) -> AppId {
    let name = installed.iter().filter(|e| starts(e, p)).filter_map(|e| Some((!fits(e, p), e.entry.names.first()?))).min_by_key(|n| (n.0, n.1.chars().count())).map(|n| n.1);
    AppId { name: name.unwrap_or(&p.id).clone(), id: p.id.clone(), pid: p.pid, started: p.started }
}

impl Driver for LinuxDriver {
    fn resolve(&self, name: &str) -> Option<AppId> {
        let n = name.trim().to_lowercase();
        if n.is_empty() {
            return None;
        }
        let (running, installed) = (self.running(), self.bus.installed());
        if let Some(p) = running.iter().find(|p| p.id.to_lowercase() == n) {
            return Some(app_id(p, &installed));
        }
        let called: Vec<&Installed> = installed.iter().filter(|e| e.entry.names.iter().any(|x| x.to_lowercase() == n)).collect();
        if let Some(p) = running.iter().find(|p| called.iter().any(|e| starts(e, p))) {
            return Some(app_id(p, &installed));
        }
        // it does not run: only with an id that is sure
        let id = |e: &Installed| e.entry.id.clone().or_else(|| e.program.rsplit('/').next().filter(|_| e.binary).map(str::to_string));
        let by_id = installed.iter().filter(|e| id(e).is_some_and(|i| i.to_lowercase() == n));
        called.iter().copied().chain(by_id).find_map(|e| Some(AppId { name: e.entry.names.first()?.clone(), id: id(e)?, pid: 0, started: 0 }))
    }

    fn copies(&self, id: &str) -> Vec<(AppId, Option<String>)> {
        let (clock, installed) = (Clock::new(ASK, &NEVER), self.bus.installed());
        let title = |pid: i32| {
            let roots = self.roots(pid, &clock).ok().filter(|r| !r.is_empty())?;
            let t = tops(&*self.bus, &roots, Kit::Other, &clock).ok()?.there;
            t.iter().find(|t| t.1.states & state::ACTIVE != 0).or(t.first()).map(|t| t.1.name.clone())
        };
        self.running().iter().filter(|p| p.id.eq_ignore_ascii_case(id)).map(|p| (app_id(p, &installed), title(p.pid))).collect()
    }

    fn front(&self) -> Option<AppId> {
        let apps: Vec<AppId> = self.notes().values().map(|n| n.app.clone()).collect();
        let pid = self.front_pid().flatten();
        let held = apps.iter().find(|a| Some(a.pid) == pid).or_else(|| apps.iter().find(|a| self.says_active(a.pid) == Some(true)));
        held.cloned().or_else(|| self.bus.process(pid?).map(|p| app_id(&p, &[])))
    }

    fn see(&self, app: &AppId) -> Result<Seen, Fail> {
        self.see_in("", app)
    }

    fn see_in(&self, chat: &str, app: &AppId) -> Result<Seen, Fail> {
        let mut o = self.enter(app, true)?;
        o.chat = chat;
        let s = self.read(&o, true)?;
        let n = self.next.fetch_add(1, Relaxed);
        let of_window = s.nodes[s.first..].iter().filter(|x| x.is_control());
        let (jpeg, scale, covered, view, no_picture) = match self.picture(&o, &s) {
            Ok((jpeg, scale, covered, view)) => (jpeg, scale, covered, view, None),
            Err(why) => (vec![], 1.0, false, View::NONE, Some(why)),
        };
        let mut controls: Vec<(Control, Obj)> = of_window.enumerate().map(|(i, x)| (view.show(x.control(format!("{n}-{}", i + 1))), x.obj.clone())).collect();
        let left_out = s.partial || controls.len() > MAX_CONTROLS;
        controls.truncate(MAX_CONTROLS);
        o.alive()?;
        let seen = Seen { jpeg, scale, controls: controls.iter().map(|c| c.0.clone()).collect(), covered, left_out, no_page: false, no_picture };
        let win = Some((s.win.clone(), s.size()));
        let lines = if s.cut { vec![] } else { vec![s.lines] };
        self.note(&o, |x| (x.controls, x.win, x.view, x.other, x.lines) = (controls, win, view, vec![], lines))?;
        Ok(seen)
    }

    fn target(&self, app: &AppId, act: &Act) -> Result<Target, Fail> {
        if *act == Act::Open {
            self.begin(app);   // `release` takes it away, and `act` goes by it
            return Ok(Target::default());
        }
        let mouse = self.about().mouse;
        if !mouse {
            keys(act)?;
        }
        let o = self.enter(app, true)?;
        let s = self.read(&o, true)?;
        let found = self.find(&o, act, &s)?;
        // without a mouse nobody is asked about what cannot be done; with one `background` tells it
        let refused = match way(self.sys, act, &found, &s, false) {
            Err(f @ Fail::NeedsMouse(_)) if mouse => Some(f),
            r => r.map(|_| None)?,
        };
        self.note(&o, |n| {
            n.refused = refused;
            n.lines.truncate(1);
            if !s.cut {
                n.lines.push(s.lines);
            }
        })?;
        Ok(found.target)
    }

    fn background(&self, app: &AppId) -> Result<(), Fail> {
        self.notes().get_mut(&key_of(app)).and_then(|n| n.refused.take()).map_or(Ok(()), Err)
    }

    fn act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail> {
        if front_mode && !self.about().mouse {
            return Err(Fail::Other("the mouse cannot be used here".into()));
        }
        if *act != Act::Open {
            return self.do_act(app, act, target, front_mode);
        }
        self.notes().get(&key_of(app)).ok_or_else(stopped)?;
        if app.pid > 0 && self.copies(&app.id).iter().any(|c| c.0.pid == app.pid && c.1.is_some()) {
            return Ok(Outcome::AlreadyOpen);
        }
        self.notes().remove(&key_of(app));
        Err(Fail::Other("an app that is opened here comes to the front, so ask the user to open it".into()))
    }

    fn release(&self, app: &AppId) {
        let last = {
            let mut all = self.notes();
            if let Some(n) = all.remove(&key_of(app)) {
                n.ended.store(true, Relaxed);
            }
            all.retain(|_, n| n.app.pid <= 0 || self.runs(&n.app));   // reads /proc only
            all.is_empty()
        };
        if let Some(s) = &self.screen {
            s.forget(app.pid);
        }
        if last {
            self.switch.off();
            // another session may have begun beside this
            if !self.notes().is_empty() {
                self.switch.on();
            }
        }
    }

    fn shares(&self, chat: &str, id: &str) -> Option<bool> {
        self.windows.as_ref().map(|w| w.has(chat, id))
    }

    fn choose_window(&self, chat: &str, id: &str, most: f64) -> Result<Vec<u8>, String> {
        let windows = self.windows.as_ref().ok_or("On this desktop no window has to be chosen.")?;
        // before the picker, so that the app has time to show what it has
        self.switch.on();
        let r = if self.windows_of(id).is_empty() && { sleep(WAKE / 2); self.windows_of(id).is_empty() } {
            Err("This app has no window that Practorum can read. Open it, then choose its window.".into())
        } else {
            windows.choose(chat, id, most, || self.windows_of(id))
        };
        if self.notes().is_empty() {
            self.switch.off();
            if !self.notes().is_empty() {
                self.switch.on();   // a session began beside this
            }
        }
        r
    }

    fn stop_sharing(&self, chat: Option<&str>) {
        if let Some(w) = &self.windows {
            w.end(chat);
        }
    }

    fn quit(&self) {
        self.stop_sharing(None);
        self.notes().drain().for_each(|(_, n)| n.ended.store(true, Relaxed));
        // the app closes also when the bus hangs; the mark it leaves puts the switch back at the next start
        let (switch, (done, wait)) = (self.switch.clone(), channel());
        std::thread::spawn(move || { switch.off(); done.send(()) });
        let _ = wait.recv_timeout(Duration::from_secs(1));
    }

    fn activate(&self, app: &AppId) -> Result<(), Fail> {
        let screen = self.screen.as_deref().ok_or_else(|| Fail::Other(format!("{} cannot be brought to the front here", app.name)))?;
        if !self.runs(app) {
            return Err(Fail::LookAgain);
        }
        let all = screen.windows(&Clock::new(ASK, &NEVER)).map_err(|m| missed(m, "the X server"))?;
        let top = all.iter().rev().find(|w| w.pid == Some(app.pid) && !w.away).ok_or_else(|| Fail::Other(format!("{} has no window on this screen", app.name)))?;
        self.bring(app, top.id, screen, &NEVER)
    }

    fn idle_in(&self, app: &AppId) -> Option<Duration> {
        // not known who is in front: as if the user typed right now
        if self.active(app.pid) == Some(false) { None } else { Some(self.idle()) }
    }

    fn idle(&self) -> Duration {
        self.screen.as_ref().map_or_else(|| self.bus.idle(), |s| s.idle()).unwrap_or_default()
    }

    fn clicked(&self, app: &AppId, before: Option<&AppId>) -> Option<Duration> {
        let screen = self.screen.as_ref()?;
        let (ago, (x, y)) = (screen.clicked()?, screen.pointer()?);
        let over = screen.spot((x as i32, y as i32), &Clock::new(ASK, &NEVER)).ok()?.over;
        let there: Vec<i32> = over.iter().map(|w| w.pid).collect();
        Some(ago).filter(|_| went_to(self.sys, &there, app, before))
    }

    fn pointer(&self) -> Option<(f64, f64)> {
        self.screen.as_ref()?.pointer()
    }

    fn locked(&self) -> bool {
        self.bus.locked()
    }

    fn about(&self) -> About {
        let there = self.bus.there();
        About { look: there, act: there, mouse: there && self.screen.as_ref().is_some_and(|s| s.there()), missing: if there { vec![] } else { vec![NO_BUS.into()] } }
    }

    fn is_web(&self, _: &AppId) -> bool {
        true   // not asked on Linux
    }
}
