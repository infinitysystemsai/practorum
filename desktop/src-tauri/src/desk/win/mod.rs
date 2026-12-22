// The Windows driver: looks at and acts in one app through UI Automation, window pictures and messages to its windows, so the user
// keeps the mouse, the keyboard and the app in front; with the mouse only after the user said yes.
// Each slow call runs on a thread of its own and is left behind when an app does not answer, so a hanging app delays nobody else;
// the lock guards only this driver's notes and is never held across a call to an app.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::driver::{went_to, About, Act, AppId, Driver, Fail, Outcome, Seen, Target};
use super::evidence::Lines;
use super::look::{covered, Frame};
use super::risk::{line_break, returns};
use super::session::PICTURE_MAX;
use super::system::System;
use rules::{above, again, entry, is_named, locked, pick, same_rights, switches, windows_of, Go, Looked, Tree, Win};
use windows::{answers, app_of, bounds, draws_for, folders_of, has_stranger, owner_of, rights, screens, started, thread_and_pid};

pub mod built;
mod act;
mod arrow;
mod input;
pub(super) mod keyboard;
mod picture;
mod rules;
mod start_menu;
#[cfg(test)]
mod tests;
mod uia;
mod user;
mod windows;

/// All reading of controls in one call; how long a web engine gets for its first ones, and for what changed while nobody saw it; a
/// look or a target in all.
const READ: Duration = Duration::from_secs(5);
const WAKE: Duration = Duration::from_secs(3);
const SHOWN: Duration = Duration::from_millis(200);
const WHOLE: Duration = Duration::from_secs(12);
/// An act with what it reads before and after, and more for each character that is typed; before a Return all is read again.
const ACT: Duration = Duration::from_secs(18);
const CHARACTER: Duration = Duration::from_millis(50);
const LINE: Duration = Duration::from_millis(500);
const ACT_MAX: Duration = Duration::from_secs(120);
/// For an app to start, and for the window of one that runs.
const START: Duration = Duration::from_secs(10);
const MAX_NODES: usize = 4000;
const MAX_CONTROLS: usize = 500;

/// Made once, by `desk::start` from the app's setup: it listens to the mouse as raw input, which must come after the event loop
/// has its own listener (the later one wins).
pub(super) fn driver() -> Option<Arc<dyn Driver>> {
    Some(Arc::new(WinDriver::new()))
}

/// One reading: how long it may take, and the Stop of its session.
struct Clock<'a> {
    app: &'a AppId,
    ended: &'a AtomicBool,
    until: Instant,
}

fn stopped() -> Fail {
    Fail::Other("stopped".into())
}

impl Clock<'_> {
    fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }
    fn stopped(&self) -> Result<(), Fail> {
        if self.ended.load(Relaxed) { Err(stopped()) } else { Ok(()) }
    }
    fn no_answer(&self) -> Fail {
        no_answer(self.app)
    }
    fn check(&self) -> Result<(), Fail> {
        self.stopped()?;
        if self.left().is_zero() { Err(Fail::Other(format!("{} answers too slowly", self.app.name))) } else { Ok(()) }
    }
}

fn no_answer(app: &AppId) -> Fail {
    Fail::Other(format!("{} does not answer", app.name))
}

/// What the driver remembers of one process between two calls.
#[derive(Default)]
struct Notes {
    /// The controls of the newest look, and its window.
    looked: Vec<Looked>,
    win: Option<(isize, Frame)>,
    /// Its web engine was seen to make its controls.
    woke: bool,
    /// The window the last act gave the keys to, and which one the app said had them then.
    keys: Option<(isize, isize)>,
    /// What every element said at the last look and the last `target` since the last act.
    lines: Vec<Lines<Vec<i32>>>,
    ended: Arc<AtomicBool>,
}

/// An app that does not run yet has no process, and is told apart by its id.
type Key = (i32, u64, String);

fn key_of(app: &AppId) -> Key {
    (app.pid, app.started, if app.pid > 0 { String::new() } else { app.id.to_lowercase() })
}

#[derive(Default)]
struct Inner {
    apps: Mutex<HashMap<Key, Notes>>,
    next: AtomicU64,
    /// For each process, its window that was in front when somebody asked last: an app may have several.
    // shortcut: never emptied, a few bytes for each app that was in front; prune ended processes if that ever matters
    front: Mutex<HashMap<i32, isize>>,
}

#[derive(Default)]
pub struct WinDriver(Arc<Inner>);

/// A window that was read.
struct Read {
    all: Vec<Win>,
    win: Win,
    web: bool,
    tree: Tree,
    els: Vec<uia::El>,
}

impl Read {
    fn bounds(&self) -> (isize, Frame) {
        (self.win.hwnd, self.win.frame)
    }
}

impl Inner {
    // only for a short read or write of the notes; never call an app while this is held
    fn notes(&self) -> MutexGuard<'_, HashMap<Key, Notes>> {
        self.apps.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The notes of the session `ended` belongs to; after its `release` there are none, and nothing may bring them back.
    fn note<T>(&self, app: &AppId, ended: &Arc<AtomicBool>, f: impl FnOnce(&mut Notes) -> T) -> Result<T, Fail> {
        self.notes().get_mut(&key_of(app)).filter(|n| Arc::ptr_eq(&n.ended, ended)).map(f).ok_or_else(stopped)
    }

    /// The app, when we may read it and it is still the same process. Gives the Stop of its session. `new`: this may start one; an act
    /// does not, it belongs to the session its target came from.
    fn enter(&self, app: &AppId, new: bool) -> Result<Arc<AtomicBool>, Fail> {
        if app.pid <= 0 {
            return Err(Fail::Other(format!("{} is not running", app.name)));
        }
        if started(app.pid) != Some(app.started) {
            return Err(Fail::LookAgain);
        }
        same_rights(rights(std::process::id() as i32), rights(app.pid), &app.name)?;
        let mut all = self.notes();
        all.retain(|(pid, began, _), _| *pid <= 0 || started(*pid) == Some(*began));   // one that is opened stays until `release`
        if new {
            all.entry(key_of(app)).or_default();
        }
        all.get(&key_of(app)).map(|n| n.ended.clone()).ok_or_else(stopped)
    }

    /// All windows, and the one of the app an agent works in now. Asks the app nothing.
    fn window(&self, app: &AppId) -> Result<(Vec<Win>, Win), Fail> {
        let (all, folders) = (windows::list(), folders_of(&app.id));
        let mine = windows_of(&all, app.pid, folders.as_ref());
        let win = pick(&mine, &app.name).map_err(|f| match f {
            Fail::Other(_) if folders.is_some() => Fail::Other(format!("{} shows no folder of files now, and nothing else of it can be used", app.name)),
            f => f,
        })?.clone();
        Ok((all, win))
    }

    /// `acts`: it is for an act, which may ask a page that nobody sees to show itself.
    fn read(&self, app: &AppId, ended: &Arc<AtomicBool>, acts: bool) -> Result<Read, Fail> {
        let (all, win) = self.window(app)?;
        if !answers(win.root) {
            return Err(no_answer(app));
        }
        let window = windows::web(&[&win]) == Some(true);
        let clock = Clock { app, ended, until: Instant::now() + READ };
        // nobody else's controls count
        let known = RefCell::new(HashMap::from([(app.pid, true)]));
        let ours = |pid: i32| *known.borrow_mut().entry(pid).or_insert_with(|| draws_for(app, pid));
        let read = || {
            let t = Instant::now();
            uia::read(win.root, MAX_NODES, &clock, ours).map(|(tree, els)| (tree, els, t.elapsed()))
        };
        let mut r = read()?;
        // a window may change between two questions about it
        if r.0.unread {
            r = again(r, clock.left(), read);
        }
        // a page may be drawn into a window of the app itself
        let web = window || r.0.is_web();
        if web && !self.note(app, ended, |n| n.woke)? {
            let until = Instant::now() + WAKE;
            while r.0.wakes() && Instant::now() < until && clock.left() > r.2 {
                sleep(Duration::from_millis(300));
                clock.stopped()?;
                r = again(r, clock.left(), read);
            }
            self.note(app, ended, |n| n.woke = r.0.has_page())?;
        }
        // a page that nobody sees says what changed only once it is asked for something; to show itself changes nothing in it
        if acts && web && covered(win.frame, &screens(), &above(&all, win.hwnd)) {
            if let Some(i) = r.0.nodes.iter().position(|n| n.role == "AXWebArea" && n.raw.can.show) {
                uia::Moved::new(&r.1[i]).ask(&rules::Ask::Show, || !ended.load(Relaxed));
                sleep(SHOWN);
                r = again(r, clock.left(), read);
            }
        }
        clock.stopped()?;
        let (mut tree, els, _) = r;
        // Windows may have given the number of the window to another one meanwhile
        if owner_of(win.hwnd, &windows::class(win.hwnd)) != (app.pid, win.root) || tree.nodes.first().is_none_or(|n| n.raw.pid != app.pid) {
            return Err(Fail::LookAgain);
        }
        // a page that shows nothing of itself was not read
        tree.partial |= web && !tree.has_page();
        (tree.frame, tree.disabled) = (win.frame, !win.enabled);
        uia::values(&mut tree, &els, &clock);
        let focus = windows::focus(win.root);
        // as long as the app did not give them to something else
        tree.keys = self.note(app, ended, |n| n.keys)?.filter(|k| k.1 == focus && windows::is_in(win.root, k.0)).map_or(focus, |k| k.0);
        tree.focus = tree.focus_in(tree.keys);
        Ok(Read { win, web, tree, els, all })
    }

    fn look(&self, app: &AppId, ended: &Arc<AtomicBool>) -> Result<Seen, Fail> {
        let Read { all, win, web, tree, .. } = self.read(app, ended, false)?;
        // as base64 it is a third larger
        let shot = picture::shot(win.hwnd, win.frame).and_then(|s| picture::jpeg(&s, PICTURE_MAX / 4 * 3).map_err(|_| "Windows made no JPEG of it"));
        let shot = shot.and_then(|s| if stranger(app, win.hwnd) { Err("another app shows something in this window") } else { Ok(s) });
        // else the places of the controls are not those of the picture, or it is another app
        if bounds(win.hwnd) != win.frame || started(app.pid) != Some(app.started) {
            return Err(Fail::LookAgain);
        }
        let no_picture = shot.as_ref().err().map(|why| why.to_string());
        let (jpeg, scale) = shot.unwrap_or((vec![], 1.0));
        let n = self.next.fetch_add(1, Relaxed) + 1;
        let mut found = tree.nodes.iter().filter(|n| n.is_control());
        let looked: Vec<Looked> = found.by_ref().take(MAX_CONTROLS).enumerate()
            .map(|(i, c)| Looked { control: c.control(format!("{n}-{}", i + 1), win.frame), key: c.raw.key.clone(), pid: c.raw.pid }).collect();
        let covered = covered(win.frame, &screens(), &above(&all, win.hwnd));
        let seen = Seen { jpeg, scale, controls: looked.iter().map(|l| l.control.clone()).collect(), covered, left_out: tree.partial || found.next().is_some(),
                          no_page: web && covered && !tree.has_page(), no_picture };
        let lines = if tree.partial { vec![] } else { vec![tree.lines()] };
        self.note(app, ended, |n| (n.looked, n.win, n.lines) = (looked, Some((win.hwnd, win.frame)), lines))?;
        Ok(seen)
    }

    fn aim(&self, app: &AppId, act: &Act, ended: &Arc<AtomicBool>) -> Result<Target, Fail> {
        let mut r = self.read(app, ended, false)?;
        let target = self.find(app, ended, act, &mut r)?.1;
        self.note(app, ended, |n| {
            n.lines.truncate(1);
            if !r.tree.partial {
                n.lines.push(r.tree.lines());
            }
        })?;
        Ok(target)
    }

    /// What an act would hit in this reading: the place of its control, and all that is judged.
    fn find(&self, app: &AppId, ended: &Arc<AtomicBool>, act: &Act, r: &mut Read) -> Result<(Option<usize>, Target), Fail> {
        if returns(act) {
            let clock = Clock { app, ended, until: Instant::now() + READ };
            r.tree.mark_defaults(|i| uia::is_default(&r.els[i], &clock))?;
        }
        let (looked, then) = self.note(app, ended, |n| (n.looked.clone(), n.win))?;
        let then = then.filter(|(hwnd, f)| *hwnd == r.win.hwnd && f[2..] == r.win.frame[2..]);
        if matches!(act, Act::Click(..)) && then.is_none() {
            return Err(Fail::LookAgain);
        }
        r.tree.find(act, &looked)
    }
}

/// Whether another app has put something into this window. The frame around a Store app has another process.
fn stranger(app: &AppId, h: isize) -> bool {
    let host = thread_and_pid(h).1;
    has_stranger(h, |pid| pid == app.pid || pid == host || draws_for(app, pid))
}

fn not_in_front(app: &AppId) -> Fail {
    Fail::Other(format!("Windows did not bring {} to the front. Ask the user to click its window", app.name))
}

impl WinDriver {
    pub fn new() -> Self {
        user::listen();
        Self::default()
    }

    /// On a thread of its own, which is left behind when the app does not answer or the session ends. `new`: see `enter`.
    fn run<T: Send + 'static>(&self, app: &AppId, new: bool, limit: Duration, f: impl FnOnce(&WinDriver, &AppId, &Arc<AtomicBool>, &Arc<Go>) -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
        self.run_in(app, self.0.enter(app, new)?, limit, f)
    }

    fn run_in<T: Send + 'static>(&self, app: &AppId, ended: Arc<AtomicBool>, limit: Duration, f: impl FnOnce(&WinDriver, &AppId, &Arc<AtomicBool>, &Arc<Go>) -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
        let go = Arc::new(Go::default());
        let (me, a, e, g) = (WinDriver(self.0.clone()), app.clone(), ended.clone(), go.clone());
        let until = Instant::now() + limit;
        let answer = windows::start(move || f(&me, &a, &e, &g)).ok_or_else(|| no_answer(app))?;
        loop {
            let why = match answer.recv_timeout(Duration::from_millis(20)) {
                Ok(r) => return r,
                Err(RecvTimeoutError::Timeout) if ended.load(Relaxed) => stopped(),
                Err(RecvTimeoutError::Timeout) if Instant::now() < until => continue,
                Err(_) => no_answer(app),
            };
            return Err(go.give_up(why));
        }
    }
}

/// Starts an app, or opens a window of one that runs without any.
fn open(app: &AppId, ended: &Arc<AtomicBool>, go: &Arc<Go>) -> Result<Outcome, Fail> {
    let windows = || {
        let all = windows::list();
        // also a window of Explorer that shows no folder: it is open, and a look says the rest
        let folders = System::Windows.files(&app.id).then(|| all.iter().filter(|w| w.class == "CabinetWClass").map(|w| w.hwnd).collect());
        let pids: Vec<i32> = running(&all).into_iter().filter(|(a, _)| !a.id.is_empty() && a.id.eq_ignore_ascii_case(&app.id)).map(|(a, _)| a.pid).collect();
        (pids.iter().map(|p| windows_of(&all, *p, folders.as_ref()).len()).sum::<usize>(), !pids.is_empty())
    };
    let (n, runs) = windows();
    if n > 0 {
        return Ok(Outcome::AlreadyOpen);
    }
    let all = start_menu::all();
    // the same file may be there in several versions
    let e = all.iter().find(|e| e.id == app.id && e.name == app.name).or_else(|| entry(&app.id, &all)).ok_or_else(|| Fail::Other(format!("{} is not in the Start menu. Ask the user to open it", app.name)))?;
    if ended.load(Relaxed) {
        return Err(stopped());   // the list may have taken long
    }
    let tried = Arc::new(AtomicBool::new(false));
    let (t, g, e2) = (tried.clone(), go.clone(), ended.clone());
    if !start_menu::open(e, move || { let on = !e2.load(Relaxed) && g.send(None, || ()).is_ok(); t.store(on, Relaxed); on }) {
        let f = if ended.load(Relaxed) || go.is_over() { stopped() } else { Fail::Other(format!("Windows did not start {}", app.name)) };
        return Err(if tried.load(Relaxed) { f.began(None) } else { f });
    }
    // an app that already runs (File Explorer always does) may take as long as a new one to show its next window
    let until = Instant::now() + START;
    while Instant::now() < until {
        if ended.load(Relaxed) {
            return Err(stopped().began(None));
        }
        if windows().0 > 0 {
            return Ok(Outcome::Done);
        }
        sleep(Duration::from_millis(100));
    }
    if runs { Ok(Outcome::NoVisibleChange) } else { Err(Fail::Other(format!("{} shows no window", app.name)).began(None)) }
}

/// The apps that have a window, the top one first, each with its file. Explorer also runs while it only draws the desktop.
fn running(all: &[Win]) -> Vec<(AppId, String)> {
    let mut pids: Vec<i32> = vec![];
    for w in all.iter().filter(|w| !w.tool || w.class == "Progman") {
        if !pids.contains(&w.pid) {
            pids.push(w.pid);
        }
    }
    // each may have its file on a disk that sleeps; the next time they are known
    let until = Instant::now() + READ;
    pids.into_iter().take_while(|_| Instant::now() < until).filter_map(|pid| app_of(pid, all)).map(|(a, p)| (a, p.file)).collect()
}

impl Driver for WinDriver {
    /// Apps that run, and those in the Start menu.
    fn resolve(&self, name: &str) -> Option<AppId> {
        let n = name.trim();
        let windows = windows::list();
        let mut all = running(&windows);
        // Explorer runs several times, and the one with the desktop may show no folder
        if all.iter().filter(|(a, _)| System::Windows.files(&a.id)).count() > 1 {
            let folders = windows::folders();
            all.sort_by_key(|(a, _)| System::Windows.files(&a.id) && windows_of(&windows, a.pid, Some(&folders)).is_empty());
        }
        let by_id = all.iter().find(|(a, _)| !a.id.is_empty() && a.id.eq_ignore_ascii_case(n));
        by_id.or_else(|| all.iter().find(|(a, file)| is_named(n, &a.name, file))).map(|f| f.0.clone()).or_else(|| {
            let all = start_menu::all();
            let e = entry(n, &all)?;
            // it may run under another name than the one it has there
            self.copies(&e.id).into_iter().next().map(|c| c.0).or_else(|| Some(AppId { name: e.name.clone(), id: e.id.clone(), pid: 0, started: 0 }))
        })
    }

    fn copies(&self, id: &str) -> Vec<(AppId, Option<String>)> {
        let all = windows::list();
        let folders = folders_of(id);
        running(&all).into_iter().filter(|(a, _)| !a.id.is_empty() && a.id.eq_ignore_ascii_case(id)).map(|(a, _)| {
            let mine = windows_of(&all, a.pid, folders.as_ref());
            let title = pick(&mine, &a.name).ok().map(|w| w.title.trim().to_string());
            (a, title)
        }).collect()
    }

    fn windows_of(&self, mine: &dyn Fn(i32) -> bool) -> Vec<AppId> {
        running(&windows::list()).into_iter().map(|f| f.0).filter(|a| mine(a.pid)).collect()
    }

    fn front(&self) -> Option<AppId> {
        let h = windows::front_window();
        let pid = Some(owner_of(h, &windows::class(h)).0).filter(|_| h != 0)?;
        // for each app, so that a look after an act does not take the place of the one before it
        self.0.front.lock().unwrap_or_else(|e| e.into_inner()).insert(pid, h);
        app_of(pid, &windows::list()).map(|a| a.0)
    }

    fn see(&self, app: &AppId) -> Result<Seen, Fail> {
        self.run(app, true, WHOLE, |me, app, ended, _| me.0.look(app, ended))
    }

    fn target(&self, app: &AppId, act: &Act) -> Result<Target, Fail> {
        if *act == Act::Open {
            self.0.notes().entry(key_of(app)).or_default();   // `release` takes it away, and `act` goes by it
            return Ok(Target::default());
        }
        let act = act.clone();
        self.run(app, true, WHOLE, move |me, app, ended, _| me.0.aim(app, &act, ended))
    }

    fn act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail> {
        if *act == Act::Open {
            let ended = self.0.notes().get(&key_of(app)).ok_or_else(stopped)?.ended.clone();
            let r = self.run_in(app, ended, START * 2, |_, app, ended, go| open(app, ended, go));
            if app.pid <= 0 {
                self.0.notes().remove(&key_of(app));   // what runs now has another key
            }
            return r;
        }
        let typed = if let Act::Type(t) = act { t.as_str() } else { "" };
        let limit = ACT + typed.chars().map(|c| if line_break(c) { LINE } else { CHARACTER }).sum::<Duration>().min(ACT_MAX);
        let (act, target, since, left) = (act.clone(), target.clone(), Instant::now(), windows::pointer().filter(|_| front_mode));
        self.run(app, false, limit, move |user, app, ended, go| act::Acting { user, app, ended, go, since, front: front_mode, left }.act(&act, &target))
    }

    fn asks(&self) {
        arrow::hide();
    }

    fn release(&self, app: &AppId) {
        arrow::hide();
        if let Some(n) = self.0.notes().remove(&key_of(app)) {
            n.ended.store(true, Relaxed);
        }
    }

    fn activate(&self, app: &AppId) -> Result<(), Fail> {
        if started(app.pid) != Some(app.started) {
            return Err(Fail::LookAgain);
        }
        // the one the user had, when it is this app that they had
        let last = self.0.front.lock().unwrap_or_else(|e| e.into_inner()).get(&app.pid).copied();
        let last = last.filter(|h| owner_of(*h, &windows::class(*h)).0 == app.pid);
        let h = last.map_or_else(|| self.0.window(app).map(|w| w.1.hwnd), Ok)?;
        if windows::bring(h) { Ok(()) } else { Err(not_in_front(app)) }
    }

    fn idle_in(&self, app: &AppId) -> Option<Duration> {
        // not known who is in front: as if the user typed right now
        windows::front().is_none_or(|pid| pid == app.pid).then(|| self.idle())
    }

    /// Without what we sent ourselves.
    fn idle(&self) -> Duration {
        user::idle()
    }

    fn clicked(&self, app: &AppId, before: Option<&AppId>) -> Option<Duration> {
        let (ago, at) = user::click()?;
        let there = windows::at(at);
        let pids: Vec<i32> = there.iter().map(|w| w.pid).collect();
        (there.first().is_some_and(|w| switches(&w.class)) || went_to(System::Windows, &pids, app, before)).then_some(ago)
    }

    fn pointer(&self) -> Option<(f64, f64)> {
        windows::pointer()
    }

    fn locked(&self) -> bool {
        let (session, desktop) = windows::session();
        locked(session, desktop.as_deref())
    }

    fn about(&self) -> About {
        About { look: true, act: true, mouse: true, missing: vec![] }
    }

    fn keys_unheard(&self) -> bool {
        user::unheard()
    }

    fn is_web(&self, app: &AppId) -> bool {
        let all = windows::list();
        // Explorer may have one for a part of itself, and its files are none
        windows::web(&windows_of(&all, app.pid, None)).unwrap_or(true) || (!System::Windows.files(&app.id) && windows::has_webview(app.pid))
    }
}
