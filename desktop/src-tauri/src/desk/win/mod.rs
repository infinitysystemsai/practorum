// The Windows driver: looks at one app through UI Automation and window pictures, so the user keeps the mouse, the keyboard and the
// app in front. It cannot act yet, so `driver` gives none and computer use stays off here. Each slow call runs on a thread of its
// own and is left behind when an app does not answer, so a hanging app delays nobody else; the lock guards only this driver's notes
// and is never held across a call to an app.
#![cfg_attr(not(test), allow(dead_code))]   // until `driver` gives it

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::driver::{About, Act, AppId, Driver, Fail, Outcome, Seen, Target};
use super::look::{covered, Frame};
use super::risk::returns;
use rules::{above, is_named, locked, pick, same_rights, windows_of, Looked, Tree, Win};
use windows::{answers, app_of, apart, bounds, folders_of, program_of, rights, screens, started};

mod picture;
mod rules;
#[cfg(test)]
mod tests;
mod uia;
mod windows;

/// All reading of controls in one call; how long a web engine gets for its first ones; a look or a target in all.
const READ: Duration = Duration::from_secs(5);
const WAKE: Duration = Duration::from_secs(3);
const WHOLE: Duration = Duration::from_secs(12);
const MAX_NODES: usize = 4000;
const MAX_CONTROLS: usize = 500;

pub(super) fn driver() -> Option<Arc<dyn Driver>> {
    None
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
    /// Its web engine was given the time to make its controls.
    woke: bool,
    ended: Arc<AtomicBool>,
}

type Key = (i32, u64);

fn key_of(app: &AppId) -> Key {
    (app.pid, app.started)
}

#[derive(Default)]
struct Inner {
    apps: Mutex<HashMap<Key, Notes>>,
    next: AtomicU64,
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

impl Inner {
    // only for a short read or write of the notes; never call an app while this is held
    fn notes(&self) -> MutexGuard<'_, HashMap<Key, Notes>> {
        self.apps.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The notes of the session `ended` belongs to; after its `release` there are none, and nothing may bring them back.
    fn note<T>(&self, app: &AppId, ended: &Arc<AtomicBool>, f: impl FnOnce(&mut Notes) -> T) -> Result<T, Fail> {
        self.notes().get_mut(&key_of(app)).filter(|n| Arc::ptr_eq(&n.ended, ended)).map(f).ok_or_else(stopped)
    }

    /// The app, when we may read it and it is still the same process. Gives the Stop of its session, which this may start.
    fn enter(&self, app: &AppId) -> Result<Arc<AtomicBool>, Fail> {
        if app.pid <= 0 {
            return Err(Fail::Other(format!("{} is not running", app.name)));
        }
        if started(app.pid) != Some(app.started) {
            return Err(Fail::LookAgain);
        }
        same_rights(rights(std::process::id() as i32), rights(app.pid), &app.name)?;
        let mut all = self.notes();
        all.retain(|(pid, began), _| started(*pid) == Some(*began));
        Ok(all.entry(key_of(app)).or_default().ended.clone())
    }

    fn read(&self, app: &AppId, ended: &Arc<AtomicBool>) -> Result<Read, Fail> {
        let (all, folders) = (windows::list(), folders_of(&app.id));
        let mine = windows_of(&all, app.pid, folders.as_ref());
        let win = pick(&mine, &app.name).map_err(|f| match f {
            Fail::Other(_) if folders.is_some() => Fail::Other(format!("{} shows no folder of files now, and nothing else of it can be used", app.name)),
            f => f,
        })?.clone();
        if !answers(win.root) {
            return Err(no_answer(app));
        }
        let web = windows::web(&[&win]) == Some(true);
        let clock = Clock { app, ended, until: Instant::now() + READ };
        // a web engine draws its part of a window in a process of its own; nobody else's controls count
        let program = |pid: i32| started(pid).and_then(|t| program_of(pid, t));
        let own = program(app.pid);
        let ours = |pid: i32| pid == app.pid || program(pid).is_some_and(|p| p.file.eq_ignore_ascii_case("msedgewebview2.exe") || own.as_ref().is_some_and(|o| p.is(o)));
        let (mut tree, mut els) = uia::read(win.root, MAX_NODES, &clock, ours)?;
        if web && !self.note(app, ended, |n| n.woke)? {
            let until = Instant::now() + WAKE;
            while tree.wakes() && Instant::now() < until && clock.left() > Duration::from_secs(1) {
                sleep(Duration::from_millis(300));
                clock.stopped()?;
                (tree, els) = uia::read(win.root, MAX_NODES, &clock, ours)?;
            }
            self.note(app, ended, |n| n.woke = true)?;
        }
        (tree.frame, tree.disabled) = (win.frame, !win.enabled);
        tree.focus = tree.focus_in(windows::focus(win.root));
        Ok(Read { win, web, tree, els, all })
    }

    fn look(&self, app: &AppId) -> Result<Seen, Fail> {
        let ended = self.enter(app)?;
        let Read { all, win, web, tree, .. } = self.read(app, &ended)?;
        let shot = picture::shot(win.hwnd, win.frame).and_then(|s| picture::jpeg(&s).map_err(|_| "Windows made no JPEG of it"));
        // else the places of the controls are not those of the picture, or it is another app
        if bounds(win.hwnd) != win.frame || started(app.pid) != Some(app.started) {
            return Err(Fail::LookAgain);
        }
        let n = self.next.fetch_add(1, Relaxed) + 1;
        let mut found = tree.nodes.iter().filter(|n| n.is_control());
        let looked: Vec<Looked> = found.by_ref().take(MAX_CONTROLS).enumerate()
            .map(|(i, c)| Looked { control: c.control(format!("{n}-{}", i + 1), win.frame), key: c.raw.key.clone(), pid: c.raw.pid }).collect();
        let covered = covered(win.frame, &screens(), &above(&all, win.hwnd));
        let no_picture = shot.as_ref().err().map(|why| why.to_string());
        let seen = Seen { jpeg: shot.unwrap_or_default(), controls: looked.iter().map(|l| l.control.clone()).collect(), covered, left_out: tree.partial || found.next().is_some(),
                          no_page: web && covered && !tree.has_page(), no_picture };
        self.note(app, &ended, |n| (n.looked, n.win) = (looked, Some((win.hwnd, win.frame))))?;
        Ok(seen)
    }

    fn aim(&self, app: &AppId, act: &Act) -> Result<Target, Fail> {
        let ended = self.enter(app)?;
        if *act == Act::Open {
            return Ok(Target::default());
        }
        let mut r = self.read(app, &ended)?;
        if returns(act) {
            uia::mark_defaults(&mut r.tree, &r.els, &Clock { app, ended: &ended, until: Instant::now() + READ })?;
        }
        let (looked, then) = self.note(app, &ended, |n| (n.looked.clone(), n.win))?;
        if let Act::Click(x, y) = act {
            let [_, _, w, h] = r.win.frame;
            if then.is_none_or(|(hwnd, f)| hwnd != r.win.hwnd || (f[2], f[3]) != (w, h)) {
                return Err(Fail::LookAgain);
            }
            if !((0.0..w).contains(x) && (0.0..h).contains(y)) {
                return Err(Fail::Other("that point is outside the picture".into()));
            }
        }
        Ok(r.tree.find(act, &looked)?.1)
    }
}

impl WinDriver {
    pub fn new() -> Self {
        Self::default()
    }

    /// On a thread of its own, which is left behind when the app does not answer.
    fn run<T: Send + 'static>(&self, app: &AppId, f: impl FnOnce(&Inner, &AppId) -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
        let (me, a) = (self.0.clone(), app.clone());
        apart(WHOLE, move || f(&me, &a)).unwrap_or_else(|| Err(no_answer(app)))
    }
}

/// The apps that have a window, the top one first, each with its file. Explorer also runs while it only draws the desktop.
fn running(all: &[Win]) -> Vec<(AppId, String)> {
    let mut pids: Vec<i32> = vec![];
    for w in all.iter().filter(|w| !w.tool || w.class == "Progman") {
        if !pids.contains(&w.pid) {
            pids.push(w.pid);
        }
    }
    pids.into_iter().filter_map(|pid| app_of(pid, all)).map(|(a, p)| (a, p.file)).collect()
}

impl Driver for WinDriver {
    /// Only apps that run.
    fn resolve(&self, name: &str) -> Option<AppId> {
        let n = name.trim();
        let all = running(&windows::list());
        let by_id = all.iter().find(|(a, _)| !a.id.is_empty() && a.id.eq_ignore_ascii_case(n));
        by_id.or_else(|| all.iter().find(|(a, file)| is_named(n, &a.name, file))).map(|f| f.0.clone())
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

    fn front(&self) -> Option<AppId> {
        app_of(windows::front()?, &windows::list()).map(|a| a.0)
    }

    fn see(&self, app: &AppId) -> Result<Seen, Fail> {
        self.run(app, |me, app| me.look(app))
    }

    fn target(&self, app: &AppId, act: &Act) -> Result<Target, Fail> {
        let act = act.clone();
        self.run(app, move |me, app| me.aim(app, &act))
    }

    fn act(&self, _: &AppId, _: &Act, _: &Target, _: bool) -> Result<Outcome, Fail> {
        Err(Fail::Other("Practorum cannot act in apps on Windows yet".into()))
    }

    fn release(&self, app: &AppId) {
        if let Some(n) = self.0.notes().remove(&key_of(app)) {
            n.ended.store(true, Relaxed);
        }
    }

    fn activate(&self, _: &AppId) -> Result<(), Fail> {
        Err(Fail::Other("Practorum cannot bring an app to the front on Windows yet".into()))
    }

    fn idle_in(&self, app: &AppId) -> Option<Duration> {
        // not known who is in front: as if the user typed right now
        windows::front().is_none_or(|pid| pid == app.pid).then(|| self.idle())
    }

    /// Not known yet.
    fn idle(&self) -> Duration {
        Duration::ZERO
    }

    fn clicked(&self, _: &AppId, _: Option<&AppId>) -> Option<Duration> {
        None
    }

    fn pointer(&self) -> Option<(f64, f64)> {
        windows::pointer()
    }

    fn locked(&self) -> bool {
        let (session, desktop) = windows::session();
        locked(session, desktop.as_deref())
    }

    fn about(&self) -> About {
        About { look: true, act: false, mouse: false, missing: vec![] }
    }

    fn is_web(&self, app: &AppId) -> bool {
        let all = windows::list();
        windows::web(&windows_of(&all, app.pid, None)).unwrap_or(true)
    }
}
