// The macOS driver: looks at and acts in one app through Accessibility and events to that process, so the user keeps the
// mouse, the keyboard and the app in front. Every public call may take some seconds when the app is slow: never call it on
// the main thread. The lock guards only this driver's notes and is never held across a call to an app, so a hanging app
// delays nobody else. Waiting for a change to show is ported from Executor.swift of Freefall 0.3.0, MIT, Copyright (c) 2026
// Freefall contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSBundle, NSString, NSURL};

use super::driver::{parse_combo, Act, AppId, Combo, Control, Dir, Driver, Fail, Outcome, Seen, Target};
use super::risk::{is_text, line_break};
use crate::computer::granted;
use ax::{Ax, Frame, To};
use read::{default_button, dialog, facts, hit, is_holder, snap, stopped, sure_facts, ups, window, Clock, Facts, Open, Snap, Win};

mod ax;
mod read;
#[cfg(test)]
mod tests;

/// Waiting for a web page's controls after the wake flag; all reading before an act; waiting for a change to show; another
/// program, and all of opening an app.
const WAKE: Duration = Duration::from_secs(4);
const READ: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_millis(1200);
const PROGRAM: Duration = Duration::from_secs(5);
const MAX_NODES: usize = 4000;
const MAX_CONTROLS: usize = 500;

// ---------- pure rules ----------

/// The attribute that makes a web app show its page to Accessibility; None: a native app, nothing to switch on.
fn wake_flag(id: &str, electron: bool) -> Option<&'static str> {
    const CHROMIUM: [&str; 7] = ["com.google.chrome", "com.brave.browser", "com.microsoft.edgemac", "com.vivaldi.",
        "com.operasoftware.", "company.thebrowser.", "org.chromium."];
    let id = id.to_lowercase();
    if electron {
        Some("AXManualAccessibility")
    } else {
        CHROMIUM.iter().any(|c| id.starts_with(c)).then_some("AXEnhancedUserInterface")
    }
}

/// `changed`: None when nothing could be read back. A covered Chromium or Electron window reports old text.
fn outcome(changed: Option<bool>, covered_web: bool) -> Outcome {
    match changed {
        Some(true) => Outcome::Done,
        Some(false) if !covered_web => Outcome::NoVisibleChange,
        _ => Outcome::NotKnown,
    }
}

/// What an act changed. `then`: readings from before the one just before the act. A line that changed between those changes
/// by itself and proves nothing; None when only such lines changed. The limit: something that moves by itself but stood
/// still since the last look (a clock that ticks once a minute, a list that grows) can tick now and look like the act's work.
fn evidence<K: Hash + Eq>(then: &[HashMap<K, String>], before: &HashMap<K, String>, after: &HashMap<K, String>) -> Option<bool> {
    let new = after.keys().filter(|k| !before.contains_key(k));
    let mut changed = before.iter().filter(|(k, v)| after.get(k) != Some(v)).map(|(k, _)| k).chain(new).peekable();
    if changed.peek().is_none() {
        return Some(false);
    }
    changed.any(|k| then.iter().all(|t| t.get(k) == before.get(k))).then_some(true)
}

/// None: the field holds something else than was asked for, the app changed it.
fn set_changed(was: &str, now: &str, want: &str) -> Option<bool> {
    let [was, now, want] = [was, now, want].map(|t| t.replace("\r\n", "\n").replace('\r', "\n"));
    if now == want || now == was { Some(now != was) } else { None }
}

fn same_process(started: u64, now: Option<u64>) -> bool {
    now == Some(started)
}

/// The characters as a reader sees them, so an emoji or an accented letter arrives in one event.
fn clusters(t: &str) -> Vec<String> {
    let s = NSString::from_str(t);
    let (mut out, mut i) = (vec![], 0);
    while i < s.length() {
        let r = s.rangeOfComposedCharacterSequenceAtIndex(i);
        out.push(s.substringWithRange(r).to_string());
        i = r.location + r.length.max(1);
    }
    out
}

/// Run a program of the system to its end; kill it after `limit` or on Stop.
fn run(program: &str, args: &[&str], limit: Duration, ended: &AtomicBool) -> Result<(), String> {
    let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("{program}: {e}"))?;
    let t = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(format!("{program} failed: {s}")),
            Ok(None) if t.elapsed() < limit && !ended.load(Relaxed) => sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if ended.load(Relaxed) { "stopped".into() } else { format!("{program} did not end") });
            }
        }
    }
}

// ---------- keys ----------

fn named_key(k: &str) -> Option<u16> {
    Some(match k {
        "enter" => 36, "tab" => 48, "space" => 49, "delete" => 51, "escape" => 53, "forwarddelete" => 117,
        "left" => 123, "right" => 124, "down" => 125, "up" => 126, "home" => 115, "end" => 119, "pageup" => 116, "pagedown" => 121,
        "f1" => 122, "f2" => 120, "f3" => 99, "f4" => 118, "f5" => 96, "f6" => 97, "f7" => 98, "f8" => 100, "f9" => 101,
        "f10" => 109, "f11" => 103, "f12" => 111,
        _ => return None,
    })
}

// A layout without Latin letters (Cyrillic, Greek): macOS reads a shortcut by the key's place on a US keyboard.
fn us_key(k: &str) -> Option<u16> {
    const PLACES: &str = "asdfhgzxcv-bqweryt-------------ou-ip-lj-k----nm";   // the key's code is its index
    PLACES.find(k).filter(|_| k.len() == 1 && k != "-").map(|i| i as u16)
}

fn post_key(to: To, c: &Combo) -> Result<(), Fail> {
    let mods = [(c.shift, ax::SHIFT), (c.ctrl, ax::CTRL), (c.alt, ax::ALT), (c.cmd, ax::CMD)];
    let flags = mods.iter().filter(|m| m.0).fold(0, |f, m| f | m.1);
    if let Some(code) = named_key(&c.key) {
        ax::key(to, code, flags, None);
        return Ok(());
    }
    let code = ax::key_code(&c.key);
    if c.cmd || c.ctrl || c.alt {
        let code = code.or_else(|| us_key(&c.key)).ok_or_else(|| Fail::Other(format!("this keyboard has no key for {:?}", c.key)))?;
        ax::key(to, code, flags, None);
    } else {
        let text = if c.shift { c.key.to_uppercase() } else { c.key.clone() };
        ax::key(to, code.unwrap_or(0), flags, Some(&text));
    }
    Ok(())
}

// ---------- apps ----------

fn app_id(a: &NSRunningApplication, pid: i32) -> Option<AppId> {
    let name = ax::string(&*a.localizedName()?);
    Some(AppId { name, id: a.bundleIdentifier().map(|b| ax::string(&b)).unwrap_or_default(), pid, started: ax::started(pid)? })
}

/// Every running app `is` accepts; the ones with a window first. Read from the process list: NSWorkspace's own list is
/// old while the main loop is busy.
fn running(is: impl Fn(&NSRunningApplication) -> bool) -> Vec<AppId> {
    let mut found: Vec<AppId> = ax::pids().into_iter().filter_map(|pid| {
        let a = ax::running(pid)?;
        (a.activationPolicy() != NSApplicationActivationPolicy::Prohibited && is(&a)).then(|| app_id(&a, pid)).flatten()
    }).collect();
    let shown: HashSet<i32> = ax::windows().iter().filter(|w| w.layer == 0).map(|w| w.pid).collect();
    found.sort_by_key(|a| !shown.contains(&a.pid));
    found
}

fn copies(id: &str) -> Vec<AppId> {
    running(|a| a.bundleIdentifier().is_some_and(|b| ax::string(&b).eq_ignore_ascii_case(id)))
}

fn installed(name: &str) -> Option<AppId> {
    let (w, n) = (NSWorkspace::sharedWorkspace(), NSString::from_str(name));
    #[allow(deprecated)]   // no other call finds an app by the name the user knows
    let url = w.URLForApplicationWithBundleIdentifier(&n).or_else(|| w.fullPathForApplication(&n).map(|p| NSURL::fileURLWithPath(&p)))?;
    let id = ax::string(&*NSBundle::bundleWithURL(&url)?.bundleIdentifier()?);
    let file = PathBuf::from(ax::string(&*url.path()?));
    Some(AppId { name: file.file_stem()?.to_string_lossy().into_owned(), id, pid: 0, started: 0 })
}

fn is_electron(pid: i32) -> bool {
    ax::running(pid).and_then(|a| a.bundleURL()).and_then(|u| u.path())
        .is_some_and(|p| PathBuf::from(ax::string(&p)).join("Contents/Frameworks/Electron Framework.framework").exists())
}

fn wait(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    loop {
        if done() {
            return true;
        }
        if t.elapsed() >= limit {
            return false;
        }
        sleep(Duration::from_millis(50));
    }
}

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A picture of one window (with its sheets), in points, so a point in it plus the window's corner is a point on the screen.
fn picture(w: &Win, n: u64, ended: &AtomicBool) -> Result<Vec<u8>, Fail> {
    let file = Temp(std::env::temp_dir().join(format!("practorum-desk-{}-{n}.jpg", std::process::id())));
    let path = file.0.to_string_lossy().into_owned();
    let (wid, width) = (w.wid.to_string(), (w.frame[2] as u32).to_string());
    run("/usr/sbin/screencapture", &["-x", "-o", "-l", &wid, "-t", "jpg", &path], PROGRAM, ended)
        .and_then(|()| run("/usr/bin/sips", &["--resampleWidth", &width, "-s", "format", "jpeg", &path, "--out", &path], PROGRAM, ended))
        .and_then(|()| std::fs::read(&file.0).map_err(|e| e.to_string()))
        .map_err(|e| Fail::Other(format!("no picture of the window: {e}")))
}

// ---------- the driver ----------

/// What the driver remembers of one process between two calls.
#[derive(Default)]
struct Notes {
    /// The controls of the newest look, and its window.
    controls: Vec<(Control, Ax)>,
    win: Option<Win>,
    /// The controls `target` gave since then that were in no look.
    other: Vec<(String, Ax)>,
    /// What every element said at the last look and the last `target` since the last act.
    lines: Vec<HashMap<Ax, String>>,
    /// The web flag of this app, once its page was read with it; the one we switched on.
    web: Option<Option<&'static str>>,
    woke: Option<&'static str>,
    ended: Arc<AtomicBool>,
}

// the id too: apps that do not run all have pid 0
type Key = (String, i32, u64);

fn key_of(app: &AppId) -> Key {
    (app.id.to_lowercase(), app.pid, app.started)
}

pub struct MacDriver {
    apps: Mutex<HashMap<Key, Notes>>,
    next: AtomicU64,
    max_nodes: usize,
}

impl Open<'_> {
    /// Asked as late as possible before each thing that is done.
    fn alive(&self) -> Result<(), Fail> {
        self.stopped()?;
        if same_process(self.app.started, ax::started(self.app.pid)) { Ok(()) } else { Err(Fail::LookAgain) }
    }
    fn in_front(&self) -> Result<(), Fail> {
        self.alive()?;
        if ax::front_pid() == Some(self.app.pid) { Ok(()) } else { Err(Fail::Other(format!("{} is no longer in front", self.app.name))) }
    }
    /// Before an event: in front mode it goes to whatever app is in front.
    fn may_post(&self, to: To) -> Result<(), Fail> {
        if to == To::System { self.in_front() } else { self.alive() }
    }
    /// Before the real pointer does something at a point: this app is what the user would hit there.
    fn may_point(&self, x: f64, y: f64) -> Result<(), Fail> {
        self.in_front()?;
        let me = std::process::id() as i32;
        let top = ax::windows().into_iter().find(|w| {
            let f = w.frame;
            // our own arrow lets clicks through
            !(w.pid == me && w.layer > 0) && w.alpha > 0.0 && x >= f[0] && y >= f[1] && x < f[0] + f[2] && y < f[1] + f[3]
        });
        if top.is_some_and(|w| w.pid == self.app.pid) { Ok(()) } else { Err(Fail::Other("something else is over that point".into())) }
    }
}

fn needs_mouse(why: &str) -> Fail {
    Fail::NeedsMouse(why.into())
}

const NO_PRESS: &str = "what is there takes no press in the background";

fn set_text(el: &Ax, c: &Control, text: &str, clock: &Clock) -> Result<(), Fail> {
    // a native text area: replace all of it as an edit, which the user can undo
    if c.role == "AXTextArea" && el.can_set("AXSelectedText") && !ups(el, clock)?.iter().any(|u| u.role == "AXWebArea") {
        let old = el.text("AXValue");
        clock.check()?;
        let len = old.unwrap_or_default().encode_utf16().count();
        el.set_range("AXSelectedTextRange", 0, len);
        // else the text would land at the caret, beside the old text
        if el.range("AXSelectedTextRange") == Some((0, len)) && el.set_text("AXSelectedText", text) == 0 {
            return Ok(());
        }
    }
    if !el.can_set("AXValue") {
        return Err(Fail::Other("this field does not let its text be set".into()));
    }
    el.set_text("AXValue", text);   // the code is not proof either way; the field is read back
    Ok(())
}

fn type_text(o: &Open, el: Option<&Ax>, text: &str, to: To) -> Result<(), Fail> {
    let first = o.focus();
    if el.is_some() && first.as_ref() != el {
        return Err(Fail::LookAgain);
    }
    let all = clusters(text);
    for (i, c) in all.iter().enumerate() {
        o.may_post(to)?;
        if i > 0 && o.focus() != first {
            return Err(Fail::Other(format!("the focus moved after {i} of {} characters", all.len())));
        }
        if o.ax.is_hung() {
            return Err(o.no_answer());
        }
        ax::key(to, 0, 0, Some(c));
    }
    Ok(())
}

/// How an act is done, settled before anything in the app is touched.
enum Way {
    Press(Ax),
    /// The real pointer at this point of the window.
    Click(f64, f64),
    SetText(Ax),
    Type,
    Key(Combo),
    /// The area turns its pages itself, also when the focus is elsewhere.
    Pages(Ax, &'static str),
    Show(Ax),
    PageKeys(Combo),
    Wheel,
}

fn outside(f: Frame, [left, top, width, height]: Frame) -> bool {
    f[0] + f[2] <= left || f[1] + f[3] <= top || f[0] >= left + width || f[1] >= top + height
}

/// Refuses what cannot work here.
fn way(act: &Act, el: Option<&Ax>, c: Option<&Control>, w: &Win, to: To, clock: &Clock) -> Result<Way, Fail> {
    let way = match act {
        Act::Click(x, y) if to == To::System => Way::Click(*x, *y),
        Act::Press(_) if to == To::System => {
            let [x, y, w, h] = c.ok_or(Fail::LookAgain)?.frame;
            Way::Click(x + w / 2.0, y + h / 2.0)
        }
        Act::Press(_) | Act::Click(..) => {
            Way::Press(el.filter(|_| c.is_some_and(|c| c.can_press)).ok_or_else(|| needs_mouse(NO_PRESS))?.clone())
        }
        Act::SetText(..) => {
            let el = el.ok_or(Fail::LookAgain)?;
            if !c.is_some_and(is_text) {
                return Err(Fail::Other("this is not a text field".into()));
            }
            if !el.can_set("AXValue") && !el.can_set("AXSelectedText") {
                return Err(Fail::Other("this field does not let its text be set".into()));
            }
            Way::SetText(el.clone())
        }
        Act::Type(_) => Way::Type,
        Act::Key(k) => Way::Key(parse_combo(k).ok_or_else(|| Fail::Other(format!("{k:?} is not a key")))?),
        Act::Scroll(..) if to == To::System => Way::Wheel,
        Act::Scroll(_, dir, _) => {
            let (by_page, key) = match dir {
                Dir::Up => ("AXScrollUpByPage", Some("pageup")),
                Dir::Down => ("AXScrollDownByPage", Some("pagedown")),
                Dir::Left => ("AXScrollLeftByPage", None),
                Dir::Right => ("AXScrollRightByPage", None),
            };
            let can = |e: &Ax, a: &str| e.actions().iter().any(|x| x == a);
            let up = el.map(|e| ups(e, clock)).transpose()?.unwrap_or_default();
            let area = up.into_iter().take(12).find(|u| can(&u.el, by_page));
            let hidden = el.filter(|e| outside(e.frame(), w.frame) && can(e, "AXScrollToVisible"));
            match (area, hidden, key) {
                (Some(u), ..) => Way::Pages(u.el, by_page),
                (_, Some(e), _) => Way::Show(e.clone()),
                (.., Some(k)) => Way::PageKeys(Combo { cmd: false, ctrl: false, alt: false, shift: false, key: k.into() }),
                _ => return Err(needs_mouse("scrolling sideways needs the mouse here")),
            }
        }
        Act::Open => return Err(Fail::LookAgain),
    };
    clock.check()?;
    Ok(way)
}

fn perform(o: &Open, act: &Act, way: &Way, el: Option<&Ax>, c: Option<&Control>, w: &Win, to: To) -> Result<(), Fail> {
    let clock = o.clock(READ);
    let pages = if let Act::Scroll(_, _, n) = act { (*n).clamp(1, 20) } else { 1 };
    o.alive()?;
    match way {
        Way::Press(el) => match el.perform("AXPress") {
            ax::INVALID => return Err(Fail::LookAgain),
            ax::ACTION_UNSUPPORTED => return Err(needs_mouse(NO_PRESS)),
            _ => {}   // any other code proves nothing: a press that opens a dialog times out
        },
        Way::Click(x, y) => {
            let (x, y) = (x + w.frame[0], y + w.frame[1]);
            o.may_point(x, y)?;
            if hit(o, &w.el, x, y, &clock)?.and_then(|h| h.control).map(|c| c.0).as_ref() != el {
                return Err(Fail::LookAgain);
            }
            if !ax::click(x, y, || o.may_point(x, y).is_ok()) {
                return Err(o.may_point(x, y).err().unwrap_or(Fail::LookAgain));
            }
        }
        Way::SetText(el) => {
            let (Act::SetText(_, text), Some(c)) = (act, c) else { return Err(Fail::LookAgain) };
            set_text(el, c, text, &clock)?;
        }
        Way::Type => {
            let Act::Type(text) = act else { return Err(Fail::LookAgain) };
            type_text(o, el, text, to)?;
        }
        Way::Key(k) => {
            if el.is_some() && o.focus().as_ref() != el {
                return Err(Fail::LookAgain);
            }
            o.may_post(to)?;
            post_key(to, k)?;
        }
        Way::Pages(area, by_page) => for _ in 0..pages {
            clock.check()?;
            o.alive()?;
            if area.perform(by_page) == ax::CANNOT_COMPLETE {
                return Err(o.no_answer());
            }
        },
        Way::Show(el) => _ = el.perform("AXScrollToVisible"),
        Way::PageKeys(k) => for _ in 0..pages {
            clock.check()?;
            o.alive()?;
            post_key(to, k)?;
        },
        Way::Wheel => {
            let Act::Scroll(_, dir, _) = act else { return Err(Fail::LookAgain) };
            let f = el.map(Ax::frame).filter(|f| !outside(*f, w.frame)).unwrap_or(w.frame);
            let (x, y, lines) = (f[0] + f[2] / 2.0, f[1] + f[3] / 2.0, i32::from(pages) * 10);
            let (dy, dx) = match dir { Dir::Up => (lines, 0), Dir::Down => (-lines, 0), Dir::Left => (0, lines), Dir::Right => (0, -lines) };
            if !ax::wheel(x, y, dy, dx, || o.may_point(x, y).is_ok()) {
                return Err(o.may_point(x, y).err().unwrap_or(Fail::LookAgain));
            }
        }
    }
    Ok(())
}

// The text and the caret of a field; facts() never reads a secure one.
fn field(el: &Ax) -> Option<(String, Option<(usize, usize)>)> {
    let f = facts(el).ok().filter(|f| !f.secure)?;
    Some((f.value, el.range("AXSelectedTextRange")))
}

impl Default for MacDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl MacDriver {
    pub fn new() -> Self {
        Ax::limit_calls();
        MacDriver { apps: Mutex::default(), next: AtomicU64::new(1), max_nodes: MAX_NODES }
    }

    // only for a short read or write of the notes; never call an app while this is held
    fn notes(&self) -> MutexGuard<'_, HashMap<Key, Notes>> {
        self.apps.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The notes of the session `o` belongs to; after its `release` there are none, and nothing may bring them back.
    fn note<T>(&self, o: &Open, f: impl FnOnce(&mut Notes) -> T) -> Result<T, Fail> {
        self.notes().get_mut(&key_of(o.app)).filter(|n| Arc::ptr_eq(&n.ended, &o.ended)).map(f).ok_or_else(stopped)
    }

    /// The app, when we may read it and it is still the same process; a web app is woken once. `new`: this may start a
    /// session; an act does not, it belongs to the session its target came from.
    fn enter<'a>(&self, app: &'a AppId, new: bool) -> Result<Open<'a>, Fail> {
        if !granted().1 {
            return Err(Fail::Permission("Accessibility"));
        }
        if app.pid <= 0 {
            return Err(Fail::Other(format!("{} is not running", app.name)));
        }
        if !same_process(app.started, ax::started(app.pid)) {
            return Err(Fail::LookAgain);
        }
        let ax = Ax::app(app.pid).ok_or(Fail::LookAgain)?;
        let ended = {
            let mut all = self.notes();
            all.retain(|(_, pid, started), _| *pid <= 0 || same_process(*started, ax::started(*pid)));
            if new {
                all.entry(key_of(app)).or_default();
            }
            all.get(&key_of(app)).ok_or_else(stopped)?.ended.clone()
        };
        let o = Open { app, ax, ended };
        if self.note(&o, |n| n.web)?.is_none() {
            let flag = wake_flag(&app.id, is_electron(app.pid));
            if flag.map_or(Ok(true), |f| self.wake(&o, f))? {
                self.note(&o, |n| n.web = Some(flag))?;
            }
        }
        Ok(o)
    }

    /// Whether the app was read with the flag on; false when it has no window to read yet.
    fn wake(&self, o: &Open, flag: &'static str) -> Result<bool, Fail> {
        if o.ax.flag(flag) == Some(true) && !self.note(o, |n| n.woke.is_some())? {
            return Ok(true);   // on already, for someone else: not ours to put back
        }
        // noted first: from here on `release` switches it off
        self.note(o, |n| n.woke = Some(flag))?;
        let code = o.ax.set_flag(flag, true);   // most errors mean nothing, it still works
        if o.stopped().is_err() {
            o.ax.set_flag(flag, false);   // `release` may have been faster than we were
            return Err(stopped());
        }
        if code == ax::CANNOT_COMPLETE {
            return Err(o.no_answer());
        }
        let (all, mut read) = (o.clock(WAKE), false);
        wait(WAKE, || {
            match snap(o, self.max_nodes, &o.clock(all.left())) {
                Ok(s) => {
                    read = s.win.is_ok();
                    !read || s.nodes.iter().any(|n| n.web && n.facts.press)
                }
                Err(_) => o.ax.is_hung() || o.stopped().is_err(),
            }
        });
        o.stopped()?;
        Ok(read)
    }

    /// What the act would hit, from a fresh reading of the app. An id counts only while its control is what it was when
    /// it was seen.
    fn find(&self, o: &Open, act: &Act, s: &Snap, clock: &Clock) -> Result<(Option<Ax>, Target, Win), Fail> {
        let w = s.win.clone()?;
        if s.cut {
            clock.check()?;
            return Err(Fail::Other(format!("the window of {} has too much in it to read", o.app.name)));
        }
        type Found = Option<(Ax, Facts)>;
        let (at, control, under): (Option<Ax>, Found, Vec<(Ax, Facts)>) = match act {
            Act::Press(id) | Act::SetText(id, _) | Act::Scroll(Some(id), ..) => {
                let seen = self.note(o, |n| n.controls.iter().find(|(c, _)| c.id == *id).cloned())?;
                let (then, el) = seen.ok_or(Fail::LookAgain)?;
                let now = sure_facts(&el, clock)?;
                if !then.same(&now.control(id.clone(), w.frame)) {
                    return Err(Fail::LookAgain);
                }
                (Some(el.clone()), Some((el, now)), vec![])
            }
            Act::Click(x, y) => {
                let then = self.note(o, |n| n.win.clone())?.ok_or(Fail::LookAgain)?;
                if then.el != w.el || (then.frame[2] - w.frame[2]).abs() > 1.0 || (then.frame[3] - w.frame[3]).abs() > 1.0 {
                    return Err(Fail::LookAgain);
                }
                if !(0.0..w.frame[2]).contains(x) || !(0.0..w.frame[3]).contains(y) {
                    return Err(Fail::Other("that point is outside the picture".into()));
                }
                match hit(o, &w.el, w.frame[0] + x, w.frame[1] + y, clock)? {
                    Some(h) => (Some(h.at), h.control, h.under),
                    None => (None, None, vec![]),
                }
            }
            Act::Type(_) | Act::Key(_) => {
                let el = o.focus();
                clock.check()?;
                match el {
                    Some(el) => {
                        let f = sure_facts(&el, clock)?;
                        (Some(el.clone()), (!is_holder(&f.role)).then_some((el, f)), vec![])
                    }
                    None => (None, None, vec![]),
                }
            }
            Act::Scroll(None, ..) | Act::Open => (None, None, vec![]),
        };
        let chain = at.map(|e| ups(&e, clock)).transpose()?.unwrap_or_default();
        let returns = matches!(act, Act::Type(_) | Act::Key(_));
        let default = if returns { default_button(o, &chain, clock)? } else { None };
        let dialog = dialog(o, &chain, s, self.max_nodes, clock)?;
        // the id stands for one element, so `act` can tell another one that looks the same
        let target = self.note(o, |n| {
            let mut known = |(el, f): &(Ax, Facts)| {
                let seen = n.controls.iter().map(|(c, e)| (&c.id, e)).chain(n.other.iter().map(|(i, e)| (i, e)));
                let id = seen.filter(|(_, e)| *e == el).map(|(i, _)| i.clone()).next().unwrap_or_else(|| {
                    let id = format!("{}-at", self.next.fetch_add(1, Relaxed));
                    n.other.push((id.clone(), el.clone()));
                    id
                });
                f.control(id, w.frame)
            };
            let t = Target { control: control.as_ref().map(&mut known), under: under.iter().map(&mut known).collect(),
                             default: default.as_ref().map(&mut known), dialog };
            let old = n.other.len().saturating_sub(400);
            n.other.drain(..old);
            t
        })?;
        Ok((control.map(|c| c.0), target, w))
    }

    fn do_act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail> {
        if let (Act::Key(k), false) = (act, front_mode) {
            if parse_combo(k).is_some_and(|c| c.cmd || c.ctrl) {
                return Err(needs_mouse("shortcuts with cmd or ctrl do not arrive in the background"));
            }
        }
        let o = self.enter(app, false)?;
        let to = if front_mode { To::System } else { To::Pid(app.pid) };
        let clock = o.clock(READ);
        let before = snap(&o, self.max_nodes, &clock)?;
        let (el, now, w) = self.find(&o, act, &before, &clock)?;
        if !target.holds(&now) {
            return Err(Fail::LookAgain);
        }
        let way = way(act, el.as_ref(), now.control.as_ref(), &w, to, &clock)?;

        // from here on the app is touched; a refusal puts it back
        let (focus, front) = (before.focus.clone(), ax::front_pid().filter(|p| front_mode && *p != app.pid));
        let needs_focus = matches!(way, Way::Press(_) | Way::SetText(_) | Way::PageKeys(_));
        let moves = el.as_ref().filter(|e| needs_focus && focus.as_ref() != Some(*e));
        let r = (|| {
            if front.is_none() && moves.is_none() {
                return self.finish(&o, act, &way, (el.as_ref(), &now, &w), &before, to, &clock);
            }
            if front.is_some() {
                bring(app, &o.ended)?;
            }
            if let Some(el) = moves {
                o.alive()?;
                el.set_flag("AXFocused", true);   // many controls need it
            }
            sleep(Duration::from_millis(50));
            let before = snap(&o, self.max_nodes, &clock)?;
            let (el, now, w) = self.find(&o, act, &before, &clock)?;
            if !target.holds(&now) {
                return Err(Fail::LookAgain);
            }
            self.finish(&o, act, &way, (el.as_ref(), &now, &w), &before, to, &clock)
        })();
        if r.is_err() {
            if let Some(el) = moves.filter(|_| o.focus() != focus) {
                match &focus {
                    Some(f) => f.set_flag("AXFocused", true),
                    None => el.set_flag("AXFocused", false),
                };
            }
            // not when the user went on to a third app
            if let Some(old) = front.filter(|_| ax::front_pid() == Some(app.pid)).and_then(Ax::app) {
                old.set_flag("AXFrontmost", true);
            }
        }
        r
    }

    /// Do the act on the target that was found, and read what it changed.
    fn finish(&self, o: &Open, act: &Act, way: &Way, (el, now, w): (Option<&Ax>, &Target, &Win), before: &Snap, to: To, clock: &Clock) -> Result<Outcome, Fail> {
        let c = now.control.as_ref();
        let secure = c.is_some_and(|c| c.secure);
        let writes = matches!(act, Act::SetText(..) | Act::Type(_));
        let text = el.filter(|_| (writes || matches!(act, Act::Key(_))) && c.is_some_and(is_text)).and_then(|e| Some((e, field(e)?)));
        // the control once more: reading the dialog and the field took time
        if let (Some(el), Some(c)) = (el, c) {
            if !c.same(&sure_facts(el, clock)?.control(c.id.clone(), w.frame)) {
                return Err(Fail::LookAgain);
            }
        }
        clock.check()?;
        perform(o, act, way, el, c, w, to)?;

        if secure && writes {
            return Ok(Outcome::NotKnown);   // what it changed is not readable
        }
        let Ok((then, web)) = self.note(o, |n| (std::mem::take(&mut n.lines), n.web.flatten().is_some())) else { return Ok(Outcome::NotKnown) };
        let focus_counts = matches!(way, Way::Click(..) | Way::Key(_));
        let only_field = match act {
            Act::SetText(..) => true,
            Act::Type(t) => text.is_some() && !t.chars().any(line_break),
            _ => false,
        };
        let t = Instant::now();
        let mut changed;
        loop {
            let field = text.as_ref().and_then(|(e, was)| field(e).map(|now| (was, now)));
            changed = match (act, field) {
                (Act::SetText(_, want), Some((was, now))) => set_changed(&was.0, &now.0, want),
                (_, Some((was, now))) => Some(now != *was),
                _ => None,
            };
            if changed != Some(true) && !only_field {
                // what is missing from a reading would look like a change
                changed = snap(o, self.max_nodes, &o.clock(READ)).ok().filter(|s| !s.cut).and_then(|s| {
                    if focus_counts && s.focus != before.focus { Some(true) } else { evidence(&then, &before.lines, &s.lines) }
                });
            }
            if changed == Some(true) || t.elapsed() >= SETTLE {
                break;
            }
            if o.stopped().is_err() {
                return Ok(Outcome::NotKnown);
            }
            sleep(Duration::from_millis(80));
        }
        if secure {
            changed = changed.filter(|c| *c);
        }
        let hidden = || window(o, &o.clock(READ)).map_or(true, |w| w.covered);
        Ok(outcome(changed, web && changed == Some(false) && hidden()))
    }

    fn start(&self, app: &AppId, ended: &AtomicBool) -> Result<Outcome, Fail> {
        if app.id.is_empty() {
            return Err(Fail::Other(format!("{} has no bundle id", app.name)));
        }
        let t = Instant::now();
        let left = |max: Duration| PROGRAM.saturating_sub(t.elapsed()).min(max);
        let off = || ended.load(Relaxed);
        let count = |pid: i32| ax::windows().iter().filter(|w| w.pid == pid && w.layer == 0).count();
        let was = copies(&app.id).first().map(|a| (a.pid, count(a.pid)));
        run("/usr/bin/open", &["-g", "-b", &app.id], left(PROGRAM), ended).map_err(Fail::Other)?;
        let done = match was {
            None => wait(left(PROGRAM), || off() || !copies(&app.id).is_empty()),
            Some((pid, n)) => wait(left(SETTLE), || off() || count(pid) != n),
        };
        match was {
            _ if off() => Err(stopped()),
            None if !done => Err(Fail::Other(format!("{} did not start", app.name))),
            _ => Ok(outcome(Some(done), false)),
        }
    }
}

/// Bring an app to the front.
fn bring(app: &AppId, ended: &AtomicBool) -> Result<(), Fail> {
    if !same_process(app.started, ax::started(app.pid)) {
        return Err(Fail::LookAgain);
    }
    let front = || ax::front_pid() == Some(app.pid);
    let in_time = |limit: u64| {
        wait(Duration::from_secs(limit), || front() || ended.load(Relaxed));
        if ended.load(Relaxed) { Err(stopped()) } else { Ok(front()) }
    };
    if front() {
        return Ok(());
    }
    if let Some(a) = Ax::app(app.pid).filter(|_| granted().1) {
        a.set_flag("AXFrontmost", true);
    }
    if in_time(1)? {
        return Ok(());
    }
    run("/usr/bin/open", &["-b", &app.id], PROGRAM, ended).map_err(Fail::Other)?;
    if in_time(2)? { Ok(()) } else { Err(Fail::Other(format!("{} did not come to the front", app.name))) }
}

impl Driver for MacDriver {
    fn resolve(&self, name: &str) -> Option<AppId> {
        autoreleasepool(|_| {
            let n = name.trim().to_lowercase();
            let is = |s: Option<objc2::rc::Retained<NSString>>| s.is_some_and(|s| ax::string(&s).to_lowercase() == n);
            if n.is_empty() {
                return None;
            }
            let by_id = running(|a| is(a.bundleIdentifier())).into_iter().next();
            by_id.or_else(|| running(|a| is(a.localizedName())).into_iter().next()).or_else(|| {
                // the name on disk may differ from the one it shows when it runs
                let app = installed(name.trim())?;
                copies(&app.id).into_iter().next().or(Some(app))
            })
        })
    }

    fn front(&self) -> Option<AppId> {
        autoreleasepool(|_| { let pid = ax::front_pid()?; app_id(&*ax::running(pid)?, pid) })
    }

    fn see(&self, app: &AppId) -> Result<Seen, Fail> {
        autoreleasepool(|_| {
            let o = self.enter(app, true)?;
            if !granted().0 {
                return Err(Fail::Permission("Screen Recording"));
            }
            let s = snap(&o, self.max_nodes, &o.clock(READ))?;
            let w = s.win?;
            let n = self.next.fetch_add(1, Relaxed);
            let (mut controls, mut left_out): (Vec<(Control, Ax)>, bool) = (vec![], s.cut);
            let lines = if s.cut { vec![] } else { vec![s.lines] };
            for node in s.nodes.into_iter().filter(|n| n.facts.frame[2] >= 1.0 && n.facts.frame[3] >= 1.0) {
                let c = node.facts.control(format!("{n}-{}", controls.len() + 1), w.frame);
                if c.can_press || is_text(&c) || matches!(c.role.as_str(), "AXScrollArea" | "AXWebArea") {
                    if controls.len() >= MAX_CONTROLS {
                        left_out = true;
                        break;
                    }
                    controls.push((c, node.el));
                }
            }
            let jpeg = picture(&w, n, &o.ended);
            o.alive()?;
            let seen = Seen { jpeg: jpeg?, controls: controls.iter().map(|(c, _)| c.clone()).collect(), covered: w.covered, left_out };
            self.note(&o, |x| (x.controls, x.win, x.other, x.lines) = (controls, Some(w), vec![], lines))?;
            Ok(seen)
        })
    }

    fn target(&self, app: &AppId, act: &Act) -> Result<Target, Fail> {
        autoreleasepool(|_| {
            if *act == Act::Open {
                return Ok(Target::default());
            }
            let o = self.enter(app, true)?;
            let clock = o.clock(READ);
            let s = snap(&o, self.max_nodes, &clock)?;
            let t = self.find(&o, act, &s, &clock)?.1;
            self.note(&o, |n| {
                n.lines.truncate(1);
                n.lines.push(s.lines);
            })?;
            Ok(t)
        })
    }

    fn act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail> {
        autoreleasepool(|_| {
            if *act != Act::Open {
                return self.do_act(app, act, target, front_mode);
            }
            let ended = self.notes().entry(key_of(app)).or_default().ended.clone();
            let r = self.start(app, &ended);
            if app.pid <= 0 {
                self.notes().remove(&key_of(app));   // what runs now has another key
            }
            r
        })
    }

    fn release(&self, app: &AppId) {
        let Some(n) = self.notes().remove(&key_of(app)) else { return };
        n.ended.store(true, Relaxed);
        if let Some(flag) = n.woke.filter(|_| same_process(app.started, ax::started(app.pid))) {
            if let Some(a) = Ax::app(app.pid) {
                autoreleasepool(|_| a.set_flag(flag, false));
            }
        }
    }

    fn activate(&self, app: &AppId) -> Result<(), Fail> {
        autoreleasepool(|_| bring(app, &AtomicBool::new(false)))
    }

    fn idle_in(&self, app: &AppId) -> Option<Duration> {
        match ax::front_pid() {
            Some(pid) if pid != app.pid => None,
            Some(_) => Some(ax::idle().unwrap_or_default()),
            None => Some(Duration::ZERO),   // not known who is in front: as if the user typed right now
        }
    }

    fn locked(&self) -> bool {
        ax::locked()
    }
}
