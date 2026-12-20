// The Linux driver: looks at and acts in one app over the accessibility bus, the same on X11 and on Wayland, so the user keeps
// the mouse, the keyboard and the app in front. It has no mouse and no picture yet, and it is not switched on. Every public call
// may take some seconds when the app is slow: never call it on the main thread. The lock guards only this driver's notes and is
// never held across a call to an app, so a hanging app delays nobody else.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::driver::{undisturbed, About, Act, AppId, Control, Driver, Fail, Outcome, Seen, Target};
use super::evidence::{at_rest, bare, evidence, outcome, renamed, Lines};
use super::system::System;
use read::{missed, own, Node, snap, stopped, tops, Bus, Clock, Installed, Miss, Obj, Proc, Said, Snap, MAX_NODES};
use rules::{is_shared, readable, set_outcome, state, Kit};
use switch::Switch;

#[cfg(target_os = "linux")]
mod atspi;
#[cfg(any(target_os = "linux", test))]
mod line;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod proc;
mod read;
mod rules;
mod switch;
#[cfg(test)]
mod tests;

/// None: the driver is not switched on.
#[cfg(target_os = "linux")]
pub(super) fn driver() -> Option<Arc<dyn Driver>> {
    None
}

/// The driver of this computer. To switch it on, `driver` gives this.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
fn here() -> LinuxDriver {
    LinuxDriver::new(System::here(), Arc::new(atspi::Atspi::default()), Some(crate::state_dir().join("accessibility-on")))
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
    /// The controls `target` gave since then that were in no look.
    other: Vec<(String, Obj)>,
    /// What every element said at the last look and the last `target` since the last act.
    lines: Vec<Lines<Obj>>,
    /// It was read once, so it shows its controls.
    read: bool,
    ended: Arc<AtomicBool>,
}

type Key = (String, i32, u64);

fn key_of(app: &AppId) -> Key {
    (app.id.to_lowercase(), app.pid, app.started)
}

pub struct LinuxDriver {
    sys: System,
    bus: Arc<dyn Bus>,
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
    driver: &'a LinuxDriver,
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
        undisturbed(self.driver, self.app, false, None, self.since)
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
}

impl Way {
    fn at(&self) -> usize {
        match self {
            Way::Press(i) | Way::SetText(i) | Way::Show(i) | Way::Select { item: i, .. } => *i,
        }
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

/// Refuses what cannot work in the background.
fn way(sys: System, act: &Act, at: Option<usize>, s: &Snap) -> Result<Way, Fail> {
    keys(act)?;
    let node = at.map(|i| (i, &s.nodes[i]));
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
    target: Target,
}

impl LinuxDriver {
    /// `mark`: the file that remembers a switch that is on.
    pub fn new(sys: System, bus: Arc<dyn Bus>, mark: Option<std::path::PathBuf>) -> Self {
        LinuxDriver { sys, switch: Switch::new(bus.clone(), mark), bus, apps: Mutex::default(), next: AtomicU64::new(1), max_nodes: MAX_NODES }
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
        self.notes().entry(key_of(app)).or_insert_with(|| Notes { app: app.clone(), controls: vec![], win: None, other: vec![], lines: vec![], read: false, ended: Arc::default() });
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
        Ok(Open { app, ended, since, driver: self })
    }

    /// What the process has on the bus. All that is read or touched must belong to these, see `own`.
    fn roots(&self, pid: i32, clock: &Clock) -> Result<Vec<Obj>, Miss> {
        Ok(self.bus.apps(clock)?.into_iter().filter(|a| a.1 == pid).map(|a| a.0).collect())
    }

    /// A reading of the app. The first one of a session waits until the app shows its controls. `first`: before an act, so it
    /// must know what can be pressed.
    fn read(&self, o: &Open, first: bool) -> Result<Snap, Fail> {
        let (noted, known) = self.note(o, |n| (n.win.clone(), n.read))?;
        let once = |clock: &Clock| {
            let roots = self.roots(o.app.pid, clock).map_err(|m| o.miss(m))?;
            if roots.is_empty() {
                return Ok(None);
            }
            snap(&*self.bus, &o.app.name, &roots, self.sys, noted.as_ref().map(|w| &w.0), first, self.max_nodes, clock).map(Some)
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
                let (win, then) = self.note(o, |n| n.win.clone())?.ok_or(Fail::LookAgain)?;
                // in a window of another size the point is something else
                let same = then.zip(s.size()).is_some_and(|(a, b)| (a[0] - b[0]).abs() <= 1.0 && (a[1] - b[1]).abs() <= 1.0);
                if win != s.win || !same {
                    return Err(Fail::LookAgain);
                }
                s.at(*x, *y)
            }
            Act::Type(_) | Act::Key(_) | Act::Scroll(None, ..) | Act::Open => (None, vec![]),
        };
        let pressed = at.filter(|_| matches!(act, Act::Press(_) | Act::Click(..)));
        let mut under: Vec<_> = way.iter().map(|i| &s.nodes[*i]).collect();
        under.extend(pressed.map(|i| s.inside(i)).unwrap_or_default().into_iter().filter(|n| !way.iter().any(|w| s.nodes[*w].obj == n.obj)));
        let unsaid = pressed.is_some_and(|i| s.is_unsaid(i)) || under.iter().any(|n| s.find(&n.obj).is_some_and(|i| s.is_unsaid(i)));
        // the id stands for one element, so `act` can tell another one that looks the same
        let target = self.note(o, |n| {
            let mut known = |x: &Node| {
                let seen = n.controls.iter().map(|(c, e)| (&c.id, e)).chain(n.other.iter().map(|(i, e)| (i, e)));
                let id = seen.filter(|(_, e)| **e == x.obj).map(|(i, _)| i.clone()).next().unwrap_or_else(|| {
                    let id = format!("{}-at", self.next.fetch_add(1, Relaxed));
                    n.other.push((id.clone(), x.obj.clone()));
                    id
                });
                x.control(id)
            };
            let t = Target { control: at.map(|i| known(&s.nodes[i])), under: under.into_iter().map(&mut known).collect(), default: None,
                             dialog: s.dialog(), partial: s.partial, unsaid };
            let old = n.other.len().saturating_sub(2 * MAX_NODES);
            n.other.drain(..old);
            t
        })?;
        Ok(Found { at, target })
    }

    fn do_act(&self, app: &AppId, act: &Act, target: &Target) -> Result<Outcome, Fail> {
        let o = self.enter(app, false)?;
        let before = self.read(&o, true)?;
        let found = self.find(&o, act, &before)?;
        if !target.holds(&found.target) {
            return Err(Fail::LookAgain);
        }
        let way = way(self.sys, act, found.at, &before)?;
        self.finish(&o, act, &way, &before)
    }

    /// The element as it is now, when it and what is in it are still what they were in the reading.
    fn still(&self, node: &Node, at: usize, s: &Snap, clock: &Clock) -> Result<Said, Miss> {
        let of: Vec<&Node> = std::iter::once(node).chain(s.inside(at).into_iter().take(MAX_PARTS)).collect();
        let objs: Vec<Obj> = of.iter().map(|n| n.obj.clone()).collect();
        let now = self.bus.ask(&objs, s.kit, clock)?;
        let same = now.len() == of.len() && of.iter().zip(&now).all(|(n, s)| s.as_ref().is_some_and(|s| n.still(s)));
        now.into_iter().next().flatten().filter(|_| same).ok_or(Miss::Gone)
    }

    /// Touch the app. An error says that nothing was done, if it does not say otherwise. Gives what the element said right before,
    /// and whether the app said yes.
    fn perform(&self, o: &Open, act: &Act, way: &Way, s: &Snap) -> Result<(Said, bool), Fail> {
        let clock = o.clock(READ);
        let (node, miss) = (&s.nodes[way.at()], |m| o.miss(m));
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
        let was = self.still(node, way.at(), s, &clock).map_err(miss)?;
        o.alive()?;   // each question above took time, and a Stop may have come
        let done = match (way, act) {
            (Way::Press(_), _) => self.bus.press(el, press, &clock),
            (Way::Select { list, .. }, _) => self.bus.select(list, el, &clock),
            (Way::SetText(_), Act::SetText(_, text)) => self.bus.set_text(el, text, &clock),
            (Way::Show(_), _) => self.bus.scroll_to(el, &clock),
            (Way::SetText(_), _) => return Err(Fail::LookAgain),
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

    /// Do the act on the target that was found, and read what it changed.
    fn finish(&self, o: &Open, act: &Act, way: &Way, before: &Snap) -> Result<Outcome, Fail> {
        let node = &before.nodes[way.at()];
        let (was, sure) = self.perform(o, act, way, before)?;
        let Ok(then) = self.note(o, |n| std::mem::take(&mut n.lines)) else { return Ok(Outcome::NotKnown) };
        if let (Way::SetText(_), Act::SetText(_, want)) = (way, act) {
            return Ok(self.text_set(o, node, before.kit, was, sure, want));
        }
        let then: Vec<_> = then.into_iter().map(|t| renamed(&before.lines, t)).collect();
        let (then_bare, before_bare) = (then.iter().map(bare).collect::<Vec<_>>(), bare(&before.lines));
        let t = Instant::now();
        // since when only numbers differ, and how they stood a moment later, when a scroll has come to its end
        let (mut ticked, mut stood): (Option<Instant>, Option<(Instant, Lines<Obj>)>) = (None, None);
        let mut other = |ticked: &mut Option<Instant>| {
            // what is missing from a reading would look like a change
            let s = self.read(o, false).ok().filter(|s| before.comparable(s))?;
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
            let own = if let Way::Select { .. } = way {
                self.one(o, node, before.kit).map(|s| s.states & state::SELECTED != 0 && was.states & state::SELECTED == 0)
            } else {
                None
            };
            let rest = if own.is_none() { other(&mut ticked) } else { None };
            let over = ticked.map_or(settled, |at| at.elapsed() >= CALM + TICK + Duration::from_millis(400));
            if own.or(rest) == Some(true) || over {
                // whether another window covers a browser, so that it reports old text, is not known here
                return Ok(match outcome(own.or(rest), before.kit.web()) {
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

    /// Whether a window of the app is the active one. None: not known.
    fn active(&self, pid: i32) -> Option<bool> {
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
        apps.into_iter().find(|a| self.active(a.pid) == Some(true))
    }

    fn see(&self, app: &AppId) -> Result<Seen, Fail> {
        let o = self.enter(app, true)?;
        let s = self.read(&o, true)?;
        let n = self.next.fetch_add(1, Relaxed);
        let of_window = s.nodes[s.first..].iter().filter(|x| x.is_control());
        let mut controls: Vec<(Control, Obj)> = of_window.enumerate().map(|(i, x)| (x.control(format!("{n}-{}", i + 1)), x.obj.clone())).collect();
        let left_out = s.partial || controls.len() > MAX_CONTROLS;
        controls.truncate(MAX_CONTROLS);
        o.alive()?;
        let seen = Seen { jpeg: vec![], controls: controls.iter().map(|c| c.0.clone()).collect(), covered: false, left_out, no_page: false,
                          no_picture: Some("taking one does not work on Linux yet".into()) };
        let win = Some((s.win.clone(), s.size()));
        let lines = if s.cut { vec![] } else { vec![s.lines] };
        self.note(&o, |x| (x.controls, x.win, x.other, x.lines) = (controls, win, vec![], lines))?;
        Ok(seen)
    }

    fn target(&self, app: &AppId, act: &Act) -> Result<Target, Fail> {
        if *act == Act::Open {
            self.begin(app);   // `release` takes it away, and `act` goes by it
            return Ok(Target::default());
        }
        keys(act)?;
        let o = self.enter(app, true)?;
        let s = self.read(&o, true)?;
        let found = self.find(&o, act, &s)?;
        // without a mouse nobody is asked about what cannot be done
        way(self.sys, act, found.at, &s)?;
        self.note(&o, |n| {
            n.lines.truncate(1);
            if !s.cut {
                n.lines.push(s.lines);
            }
        })?;
        Ok(found.target)
    }

    fn act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail> {
        if front_mode {
            return Err(Fail::Other("the mouse cannot be used here".into()));
        }
        if *act != Act::Open {
            return self.do_act(app, act, target);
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
        if last {
            self.switch.off();
            // another session may have begun beside this
            if !self.notes().is_empty() {
                self.switch.on();
            }
        }
    }

    fn quit(&self) {
        self.notes().drain().for_each(|(_, n)| n.ended.store(true, Relaxed));
        self.switch.off();
    }

    fn activate(&self, app: &AppId) -> Result<(), Fail> {
        Err(Fail::Other(format!("{} cannot be brought to the front here", app.name)))
    }

    fn idle_in(&self, app: &AppId) -> Option<Duration> {
        // not known who is in front: as if the user typed right now
        if self.active(app.pid) == Some(false) { None } else { Some(self.idle()) }
    }

    fn idle(&self) -> Duration {
        Duration::ZERO   // not known yet
    }

    fn clicked(&self, _: &AppId, _: Option<&AppId>) -> Option<Duration> {
        None
    }

    fn pointer(&self) -> Option<(f64, f64)> {
        None
    }

    fn locked(&self) -> bool {
        self.bus.locked()
    }

    fn about(&self) -> About {
        let there = self.bus.there();
        About { look: there, act: there, mouse: false, missing: if there { vec![] } else { vec![NO_BUS.into()] } }
    }

    fn is_web(&self, _: &AppId) -> bool {
        true   // not asked on Linux
    }
}
