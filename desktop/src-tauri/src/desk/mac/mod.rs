// The macOS driver: looks at and acts in one app through Accessibility and events to that process, so the user keeps the
// mouse, the keyboard and the app in front. Every public call may take some seconds when the app is slow: never call it on
// the main thread. The lock guards only this driver's notes and is never held across a call to an app, so a hanging app
// delays nobody else. Waiting for a change to show is ported from Executor.swift of Freefall 0.3.0, MIT, Copyright (c) 2026
// Freefall contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSBundle, NSString, NSURL};

use super::arrow;
use super::driver::{parse_combo, picture_width, undisturbed, went_to, About, Act, AppId, Combo, Control, Dir, Driver, Fail, Outcome, Seen, Target};
use super::evidence::{at_rest, bare, differ, evidence, one_break, outcome, renamed, set_changed, shows, typed_changed, Lines};
use super::look::is_holder;
use super::risk::{is_text, line_break, presses, returns};
use super::system::System;
use crate::computer::granted;
use ax::{Ax, Frame, Layout, To};
use read::{default_button, dialog, facts, hit, inside, out_of_secure, snap, stopped, sure_facts, ups, window, Clock, Facts, Node, Open, Snap, Win};

pub(super) mod ax;
pub mod built;
mod read;
#[cfg(test)]
mod tests;

/// Waiting for a web page's controls after the wake flag; all reading before an act; waiting for a change to show; another
/// program, and all of opening an app.
const WAKE: Duration = Duration::from_secs(4);
const READ: Duration = Duration::from_secs(5);
/// shortcut: nothing tells when a covered page has sent what is new; a small one takes 10 ms, a huge one may take longer.
const REFRESH: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(1200);
const PROGRAM: Duration = Duration::from_secs(5);
/// A change of nothing but numbers must hold for this long: a clock ticks again by then.
const TICK: Duration = Duration::from_millis(1100);
const CALM: Duration = Duration::from_millis(400);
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

/// A press done with the real pointer. `now`: the control as it is at the point; None: another one is there. Nothing on the way
/// to it (`way`) may say something that was not judged, so neither the control's own name nor one of the names `under` it.
fn lands(c: &Control, under: &[Control], now: Option<&Control>, way: &[String]) -> Result<(), Fail> {
    let judged = |n: &String| !n.chars().any(char::is_alphanumeric) || *n == c.name || under.iter().any(|u| u.name == *n);
    match now {
        Some(now) if !c.same(now) => Err(Fail::LookAgain),   // it changed while the point was read
        Some(_) if way.iter().all(judged) => Ok(()),
        _ => Err(Fail::Other("something else is at the middle of this control: use click there".into())),
    }
}

/// A click is a point of the window, never one beside it.
fn in_picture(window: Frame, x: f64, y: f64) -> bool {
    (0.0..window[2]).contains(&x) && (0.0..window[3]).contains(&y)
}

fn same_process(started: u64, now: Option<u64>) -> bool {
    now == Some(started)
}

const SEVERAL: &str = "more than one copy of it runs, so it is not known which one would open";

/// Whether `open` can only reach this app: it names no process, and macOS picks one of several copies. `now`: when the process
/// with its pid started. `runs`: the copies that run.
fn alone(app: &AppId, now: Option<u64>, runs: &[AppId]) -> Result<bool, Fail> {
    if app.pid > 0 && !same_process(app.started, now) {
        return Err(Fail::LookAgain);
    }
    let others = runs.iter().filter(|a| a.pid != app.pid).count();
    Ok(others == 0 || (app.pid == 0 && others == 1))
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

/// With the two permissions of macOS. Without them nothing is refused at once: the look or the act itself says what is missing.
fn about(screen: bool, accessibility: bool) -> About {
    let missing = [(screen, "Screen Recording"), (accessibility, "Accessibility")].into_iter().filter(|p| !p.0)
        .map(|p| format!("macOS does not allow Practorum {}. Ask the user to allow it in System Settings.", p.1)).collect();
    About { look: true, act: true, mouse: true, missing }
}

// ---------- keys ----------

const RETURN: u16 = 36;

pub(super) fn named_key(k: &str) -> Option<u16> {
    Some(match k {
        "enter" => RETURN, "tab" => 48, "space" => 49, "delete" => 51, "escape" => 53, "forwarddelete" => 117,
        "left" => 123, "right" => 124, "down" => 125, "up" => 126, "home" => 115, "end" => 119, "pageup" => 116, "pagedown" => 121,
        "f1" => 122, "f2" => 120, "f3" => 99, "f4" => 118, "f5" => 96, "f6" => 97, "f7" => 98, "f8" => 100, "f9" => 101,
        "f10" => 109, "f11" => 103, "f12" => 111,
        _ => return None,
    })
}

/// What is sent for a key.
#[derive(Debug, PartialEq)]
struct Stroke {
    code: u16,
    flags: u64,
    /// The characters it stands for; None leaves them to the keyboard layout.
    text: Option<Vec<u16>>,
    /// From just before the layout was read that the key was chosen by; None: it goes by none.
    read: Option<Instant>,
}

impl Stroke {
    /// Directly before it is sent. `changed`: when the layout last did; the app that came to the front may have brought
    /// another one.
    fn still(&self, changed: Option<Instant>) -> Result<(), Fail> {
        let old = self.read.zip(changed).is_some_and(|(read, changed)| changed >= read || ax::lately(changed));
        if old { Err(Fail::LookAgain) } else { Ok(()) }
    }
}

/// `layout`: the one of now; None: not known. `read`: from just before it was read. With Command the app goes by what the key gives in that state, so the key is the
/// one that gives the named character there, or none.
fn stroke(c: &Combo, layout: Option<&Layout>, read: Instant) -> Result<Stroke, Fail> {
    let mods = [(c.shift, ax::SHIFT), (c.ctrl, ax::CTRL), (c.alt, ax::ALT), (c.cmd, ax::CMD)];
    let flags = mods.iter().filter(|m| m.0).fold(0, |f, m| f | m.1);
    if let Some(code) = named_key(&c.key) {
        return Ok(Stroke { code, flags, text: None, read: None });
    }
    if c.ctrl || c.alt {
        // an app may take ⌥A as "a" or as the "å" it types, and ⌃A as "a" or as a control character
        return Err(Fail::Other("Control or Option with a character is not the same key in every app".into()));
    }
    if c.cmd {
        let l = layout.ok_or_else(|| Fail::Other("the keyboard layout could not be read, so nothing was done".into()))?;
        let code = l.key(&c.key, c.shift, true).ok_or_else(|| Fail::Other(format!("this keyboard has no key for {:?} with Command", c.key)))?;
        return Ok(Stroke { code, flags, text: None, read: Some(read) });
    }
    // the text says what it is; the code is for an app that looks at the key too
    let code = layout.and_then(|l| l.key(&c.key, false, false).or_else(|| l.key(&c.key, false, true))).unwrap_or(0);
    let text = if c.shift { c.key.to_uppercase() } else { c.key.clone() };
    Ok(Stroke { code, flags, text: Some(text.encode_utf16().collect()), read: None })
}

/// Waits for the main thread, so before the last checks of an act.
fn stroke_now(c: &Combo) -> Result<Stroke, Fail> {
    const LAYOUT: Duration = Duration::from_secs(1);
    let read = Instant::now();
    stroke(c, named_key(&c.key).is_none().then(|| ax::layout(LAYOUT)).flatten().as_ref(), read)
}

fn post(to: To, s: &Stroke) {
    ax::key(to, s.code, s.flags, s.text.as_deref());
}

// ---------- apps ----------

fn app_id(a: &NSRunningApplication, pid: i32) -> Option<AppId> {
    let name = ax::string(&*a.localizedName()?);
    Some(AppId { name, id: a.bundleIdentifier().map(|b| ax::string(&b)).unwrap_or_default(), pid, started: ax::started(pid)? })
}

/// Also of a program that the system lists as no app: that one has the name of its file.
fn app_of(pid: i32) -> Option<AppId> {
    let bare = || Some(AppId { name: built::program_of(pid)?.file_name()?.to_string_lossy().into_owned(), id: String::new(), pid, started: ax::started(pid)? });
    ax::running(pid).and_then(|a| app_id(&a, pid)).or_else(bare)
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

/// The folder of the app that is to open: of one that runs its own. By its id the system would pick the copy with the highest
/// version, and a run can build one with any id.
fn folder_of(app: &AppId) -> Result<PathBuf, Fail> {
    // a program without a folder of its own has the address of its file
    let path = |u: &NSURL| {
        let id = ax::string(&*NSBundle::bundleWithURL(u)?.bundleIdentifier()?);
        id.eq_ignore_ascii_case(&app.id).then(|| u.path().map(|p| PathBuf::from(ax::string(&p)))).flatten()
    };
    let roots = shared_and_own(Path::new(&std::env::var_os("HOME").unwrap_or_default()));
    let known = |p: &Path| crate::permissions::known(&p.to_string_lossy()).is_ok();
    if app.pid > 0 {
        return openable(&app.name, &roots, known, ax::running(app.pid).and_then(|a| a.bundleURL()).and_then(|u| path(&u)).into_iter());
    }
    let all = NSWorkspace::sharedWorkspace().URLsForApplicationsWithBundleIdentifier(&NSString::from_str(&app.id));
    openable(&app.name, &roots, known, all.iter().filter_map(|u| path(&u)))
}

/// Where macOS keeps its own programs, which nobody can change; the last one is Safari's.
const SYSTEM: [&str; 3] = ["/System/Applications", "/System/Library/CoreServices", "/System/Volumes/Preboot/Cryptexes/App/System/Applications"];

/// Where programs are installed, for all and for this user. No sandboxed command can write there (practorum/sandbox.py `profile`,
/// `_KEEP`) but one of a project that lies in it.
fn shared_and_own(home: &Path) -> Vec<PathBuf> {
    [Some("/Applications".into()), home.canonicalize().ok().map(|h| h.join("Applications"))].into_iter().flatten().collect()
}

/// The first of these copies whose real path is in an applications folder. macOS knows apps in temp folders and worktrees too, and
/// what a run built would run outside its sandbox. `known`: a project or the folder of a chat, or in one.
fn openable(name: &str, roots: &[PathBuf], known: impl Fn(&Path) -> bool, all: impl Iterator<Item = PathBuf>) -> Result<PathBuf, Fail> {
    // a project may lie in such a folder, and its chats and runs write there. What cannot be looked at may be one
    let project = |d: &Path| !d.join(".git").symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let is = |p: &PathBuf| !super::built::of_a_run(p) && (SYSTEM.iter().any(|d| p.starts_with(d))
        || roots.iter().any(|r| p.starts_with(r) && !p.ancestors().take_while(|d| d.starts_with(r)).any(project) && !known(p)));
    all.filter(|p| p.is_absolute()).filter_map(|p| p.canonicalize().ok()).find(is)
        .ok_or_else(|| Fail::Other(format!("{name} was not opened: only an app in an Applications folder is. Ask the user to open it")))
}

/// What to open. None: the app runs from a folder that is not opened, but it shows a window, so an agent can look at it.
fn to_open(folder: Result<PathBuf, Fail>, shows: bool) -> Result<Option<PathBuf>, Fail> {
    if shows { Ok(folder.ok()) } else { folder.map(Some) }
}

fn installed(name: &str) -> Option<AppId> {
    let (w, n) = (NSWorkspace::sharedWorkspace(), NSString::from_str(name));
    #[allow(deprecated)]   // no other call finds an app by the name the user knows
    let url = w.URLForApplicationWithBundleIdentifier(&n).or_else(|| w.fullPathForApplication(&n).map(|p| NSURL::fileURLWithPath(&p)))?;
    let id = ax::string(&*NSBundle::bundleWithURL(&url)?.bundleIdentifier()?);
    let file = PathBuf::from(ax::string(&*url.path()?));
    Some(AppId { name: file.file_stem()?.to_string_lossy().into_owned(), id, pid: 0, started: 0 })
}

/// An installed app comes first: a running program can call itself anything. The name on disk may differ from the one an app
/// shows when it runs, so that one counts too.
fn of_name(installed: impl FnOnce() -> Option<AppId>, running: impl FnOnce() -> Option<AppId>) -> Option<AppId> {
    installed().or_else(running)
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

/// A picture of one window (with its sheets), and how many of its pixels one point of the window is.
fn picture(w: &Win, n: u64, ended: &AtomicBool) -> Result<(Vec<u8>, f64), Fail> {
    let file = Temp(std::env::temp_dir().join(format!("practorum-desk-{}-{n}.jpg", std::process::id())));
    let path = file.0.to_string_lossy().into_owned();
    let wide = picture_width(w.frame[2], w.frame[3]);
    let (wid, width) = (w.wid.to_string(), wide.to_string());
    run("/usr/sbin/screencapture", &["-x", "-o", "-l", &wid, "-t", "jpg", &path], PROGRAM, ended)
        .and_then(|()| run("/usr/bin/sips", &["--resampleWidth", &width, "-s", "format", "jpeg", &path, "--out", &path], PROGRAM, ended))
        .and_then(|()| std::fs::read(&file.0).map_err(|e| e.to_string()))
        .map(|jpeg| (jpeg, f64::from(wide) / w.frame[2]))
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
    lines: Vec<Lines<Ax>>,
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

/// No process has it.
const STRANGER: i32 = -1;

/// The processes of these windows, in the same order. One that is not among the `shown`, or that does not reach the point (a
/// display that changes now), is never skipped: what lies under it would count as the top.
fn owners(windows: &[u32], shown: &[ax::CgWin], (x, y): (f64, f64)) -> Vec<i32> {
    let here = |w: &&ax::CgWin| x >= w.frame[0] && y >= w.frame[1] && x < w.frame[0] + w.frame[2] && y < w.frame[1] + w.frame[3];
    windows.iter().map(|n| shown.iter().find(|w| w.wid == *n).filter(here).map_or(STRANGER, |w| w.pid)).collect()
}

/// The processes whose windows can take a click at this point of the screen, the top one first.
fn pids_at(x: f64, y: f64) -> Vec<i32> {
    let shown = ax::windows();
    owners(&ax::windows_at(x, y), &shown, (x, y))
}

/// An open menu takes every key, whatever control says that it has the focus: a letter goes to a line and Space or Return chooses
/// it. Only Escape (`esc`) may go to a menu of this app: it closes it. `shown`: the windows on the screen.
fn no_menu(shown: &[ax::CgWin], pid: i32, to: To, esc: bool) -> Result<(), Fail> {
    if shown.is_empty() {
        return Err(Fail::LookAgain);   // the list was not given: the window of this app is on the screen
    }
    let open = |own: bool| shown.iter().any(|w| w.layer == ax::MENU && (w.pid == pid) == own);
    if to == To::System && open(false) {
        return Err(Fail::Other("a menu of another app is open, and the keys would go to it".into()));
    }
    if !esc && open(true) {
        return Err(Fail::Other("a menu is open: press its line, or close it with the key escape".into()));
    }
    Ok(())
}

fn is_esc(c: &Combo) -> bool {
    c.key == "escape" && !(c.cmd || c.ctrl || c.alt || c.shift)
}

impl Open<'_> {
    /// Asked as late as possible before each thing that is done.
    fn alive(&self) -> Result<(), Fail> {
        self.stopped()?;
        if same_process(self.app.started, ax::started(self.app.pid)) { Ok(()) } else { Err(Fail::LookAgain) }
    }
    /// The same, and the user did not take over since the act began. `pointer`: where the pointer must be in front mode.
    fn still_ours(&self, to: To, pointer: Option<(f64, f64)>) -> Result<(), Fail> {
        self.alive()?;
        undisturbed(self.user, self.app, to == To::System, pointer, self.since)
    }
    /// Before the app is touched.
    fn may_act(&self, to: To) -> Result<(), Fail> {
        self.still_ours(to, self.pointer)
    }
    fn in_front(&self) -> Result<(), Fail> {
        if ax::front_pid() == Some(self.app.pid) { Ok(()) } else { Err(Fail::Other(format!("{} is no longer in front", self.app.name))) }
    }
    /// Before a key: in front mode it goes to whatever app is in front.
    fn may_post(&self, to: To, esc: bool) -> Result<(), Fail> {
        self.may_act(to)?;
        if to == To::System {
            self.in_front()?;
        }
        no_menu(&ax::windows(), self.app.pid, to, esc)
    }
    /// Before the real pointer goes to a point, and when it is there (`pointer`): this app is what the user would hit there.
    fn may_point(&self, x: f64, y: f64, pointer: Option<(f64, f64)>) -> Result<(), Fail> {
        self.still_ours(To::System, pointer)?;
        self.in_front()?;
        if pids_at(x, y).first() == Some(&self.app.pid) { Ok(()) } else { Err(Fail::Other("something else is over that point".into())) }
    }
}

fn needs_mouse(why: &str) -> Fail {
    Fail::NeedsMouse(why.into())
}

const NO_PRESS: &str = "what is there takes no press in the background";

fn set_text(o: &Open, el: &Ax, c: &Control, text: &str, clock: &Clock, to: To) -> Result<(), Fail> {
    // a native text area: replace all of it as an edit, which the user can undo
    if c.role == "AXTextArea" && el.can_set("AXSelectedText") && !ups(el, clock)?.iter().any(|u| u.role == "AXWebArea") {
        let old = el.text("AXValue");
        clock.check()?;
        let len = old.unwrap_or_default().encode_utf16().count();
        o.may_act(to)?;
        el.set_range("AXSelectedTextRange", 0, len);
        // else the text would land at the caret, beside the old text
        if el.range("AXSelectedTextRange") == Some((0, len)) && el.set_text("AXSelectedText", text) == 0 {
            return Ok(());
        }
    }
    if !el.can_set("AXValue") {
        return Err(Fail::Other("this field does not let its text be set".into()));
    }
    o.may_act(to)?;
    el.set_text("AXValue", text);   // the code is not proof either way; the field is read back
    Ok(())
}

/// `web`: a web engine in the background drops a character of more than one UTF-16 unit, and joins the units that come one
/// by one.
fn type_text(o: &Open, f: &Found, text: &str, web: bool, to: To) -> Result<(), Fail> {
    let el = f.el.as_ref();
    let first = o.focus();
    if el.is_some() && first.as_ref() != el {
        return Err(Fail::LookAgain);
    }
    let all = clusters(text);
    let one = |i: usize, c: &String| {
        if i > 0 && o.focus() != first {
            return Err(Fail::Other("the focus moved".into()));
        }
        if o.ax.is_hung() {
            return Err(o.no_answer());
        }
        // what was typed so far may have opened something or switched a button on
        if c.chars().any(line_break) {
            let clock = o.clock(READ);
            let chain = first.as_ref().map(|e| ups(e, &clock)).transpose()?.unwrap_or_default();
            let now = default_button(o, &chain, &clock)?;
            let same = match (&f.default, &now) {
                (Some((e, b)), Some((el, f))) => e == el && b.same(&f.control(b.id.clone(), [0.0; 4])),
                (None, None) => true,
                _ => false,
            };
            if !same {
                return Err(Fail::Other("another button would take Return".into()));
            }
            lists_closed(&f.lists, &clock)?;
        }
        o.may_post(to, false)?;
        let units: Vec<u16> = c.encode_utf16().collect();
        if matches!(c.as_str(), "\n" | "\r" | "\r\n") {
            ax::key(to, RETURN, 0, None);   // a web page takes no line break as a character
        } else {
            units.chunks(if web { 1 } else { units.len() }).for_each(|u| ax::key(to, 0, 0, Some(u)));
        }
        Ok(())
    };
    // a Stop puts the app back as it was, and the user's click goes elsewhere, which may move the focus: they are the reason then
    let why = |f: Fail| o.may_act(to).err().unwrap_or(f);
    all.iter().enumerate().try_for_each(|(i, c)| one(i, c).map_err(|f| why(f).began(Some((i, all.len())))))
}

/// Before each Return: none of these combo boxes, which the focus is not in, has its list open. Letters go to the focus, but Return
/// to that list.
fn lists_closed(lists: &[Ax], clock: &Clock) -> Result<(), Fail> {
    let odd = ax::odd();
    let open = lists.iter().any(|e| e.flag("AXExpanded") == Some(true));
    clock.check()?;
    if odd != ax::odd() {
        return Err(Fail::LookAgain);
    }
    if open { Err(Fail::Other("the list of another field is open, and Return would choose from it: close it with the key escape".into())) } else { Ok(()) }
}

/// What an act would hit, found in one reading.
struct Found {
    el: Option<Ax>,
    target: Target,
    /// The element of `target.default`.
    default: Option<(Ax, Control)>,
    /// For an act with Return: see `lists_closed`.
    lists: Vec<Ax>,
    win: Win,
    /// The sheet or popover of that window what it hits is in.
    sheet: Option<Frame>,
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
        Act::Key(k) => Way::Key(parse_combo(System::Mac, k).ok_or_else(|| Fail::Other(format!("{k:?} is not a key")))?),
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
            let mut area = None;
            for u in up.into_iter().take(12) {
                clock.check()?;
                if can(&u.el, by_page) {
                    area = Some(u);
                    break;
                }
            }
            let hidden = el.filter(|e| outside(e.frame(), w.frame) && can(e, "AXScrollToVisible"));
            match (area, hidden, key) {
                (Some(u), ..) => Way::Pages(u.el, by_page),
                (_, Some(e), _) => Way::Show(e.clone()),
                (.., Some(_)) if el.is_some_and(|e| !e.can_set("AXFocused")) => {
                    return Err(needs_mouse("this cannot take the focus, so Page keys would scroll something else"));
                }
                (.., Some(k)) => Way::PageKeys(Combo { cmd: false, ctrl: false, alt: false, shift: false, key: k.into() }),
                _ => return Err(needs_mouse("scrolling sideways needs the mouse here")),
            }
        }
        Act::Open => return Err(Fail::LookAgain),
    };
    clock.check()?;
    Ok(way)
}

/// Where on the screen the arrow shows this act; None: it has no place.
fn point(act: &Act, f: &Found) -> Option<(f64, f64)> {
    let w = f.win.frame;
    let control = || f.target.control.as_ref().map(|c| arrow::middle(c.frame, w));
    match act {
        Act::Click(x, y) => Some((w[0] + x, w[1] + y)),
        Act::Press(_) | Act::SetText(..) | Act::Scroll(Some(_), ..) => control(),
        Act::Scroll(None, ..) => Some((w[0] + w[2] / 2.0, w[1] + w[3] / 2.0)),
        Act::Type(_) | Act::Key(_) | Act::Open => None,
    }
}

/// `keys`: for `Way::Key` and `Way::PageKeys`.
fn perform(o: &Open, act: &Act, way: &Way, keys: Option<&Stroke>, f: &Found, web: bool, to: To) -> Result<(), Fail> {
    let (el, c, w) = (f.el.as_ref(), f.target.control.as_ref(), &f.win);
    let clock = o.clock(READ);
    let pages = if let Act::Scroll(_, _, n) = act { (*n).clamp(1, 20) } else { 1 };
    o.may_act(to)?;
    match way {
        Way::Press(el) => match el.perform("AXPress") {
            ax::INVALID => return Err(Fail::LookAgain),
            ax::ACTION_UNSUPPORTED => return Err(needs_mouse(NO_PRESS)),
            _ => {}   // any other code proves nothing: a press that opens a dialog times out
        },
        Way::Click(x, y) => {
            let (x, y) = (x + w.frame[0], y + w.frame[1]);
            o.may_point(x, y, o.pointer)?;
            ax::click(x, y, || o.may_point(x, y, Some((x, y))))?;
        }
        Way::SetText(el) => {
            let (Act::SetText(_, text), Some(c)) = (act, c) else { return Err(Fail::LookAgain) };
            set_text(o, el, c, text, &clock, to)?;
        }
        Way::Type => {
            let Act::Type(text) = act else { return Err(Fail::LookAgain) };
            type_text(o, f, text, web, to)?;
        }
        Way::Key(combo) => {
            let k = keys.ok_or(Fail::LookAgain)?;
            if el.is_some() && o.focus().as_ref() != el {
                return Err(Fail::LookAgain);
            }
            lists_closed(&f.lists, &clock)?;
            o.may_post(to, is_esc(combo))?;
            k.still(ax::layout_changed_at())?;
            post(to, k);
        }
        Way::Pages(area, by_page) => for _ in 0..pages {
            clock.check()?;
            o.may_act(to)?;
            if area.perform(by_page) == ax::CANNOT_COMPLETE {
                return Err(o.no_answer());
            }
        },
        Way::Show(el) => _ = el.perform("AXScrollToVisible"),
        Way::PageKeys(_) => for _ in 0..pages {
            clock.check()?;
            o.may_post(to, false)?;
            post(to, keys.ok_or(Fail::LookAgain)?);
        },
        Way::Wheel => {
            let Act::Scroll(_, dir, _) = act else { return Err(Fail::LookAgain) };
            let f = el.map(Ax::frame).filter(|f| !outside(*f, w.frame)).unwrap_or(w.frame);
            let (x, y, lines) = (f[0] + f[2] / 2.0, f[1] + f[3] / 2.0, i32::from(pages) * 10);
            let (dy, dx) = match dir { Dir::Up => (lines, 0), Dir::Down => (-lines, 0), Dir::Left => (0, lines), Dir::Right => (0, -lines) };
            o.may_point(x, y, o.pointer)?;
            ax::wheel(x, y, dy, dx, || o.may_point(x, y, Some((x, y))))?;
        }
    }
    Ok(())
}

// The text and the caret of a field that is not secure. None: one answer was odd or missing, and an empty text would look
// like a change.
fn field(el: &Ax) -> Option<(String, Option<(usize, usize)>)> {
    let answers = || (ax::odd(), ax::missed());
    let before = answers();
    facts(el).ok().filter(|f| !f.secure)?;
    let now = (ax::value_text(el.get("AXValue"))?, el.range("AXSelectedTextRange"));
    (before == answers()).then_some(now)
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

    /// Whether the app shows web pages.
    fn web(&self, o: &Open) -> Result<bool, Fail> {
        self.note(o, |n| n.web.flatten().is_some())
    }

    /// The app, when we may read it and it is still the same process; a web app is woken once. `new`: this may start a
    /// session; an act does not, it belongs to the session its target came from.
    fn enter<'a>(&'a self, app: &'a AppId, new: bool) -> Result<Open<'a>, Fail> {
        let (since, pointer) = (Instant::now(), ax::pointer());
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
        let o = Open { app, ax, ended, since, pointer, user: self };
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

    /// A reading of the app. A browser whose window was covered before it was woken shows no page, or an empty one: then the
    /// page is what is missing.
    fn read(&self, o: &Open, clock: &Clock) -> Result<Snap, Fail> {
        if !self.web(o)? {
            return snap(o, self.max_nodes, clock);
        }
        let covered = match window(o, clock) {
            Ok(w) => {
                o.ax.nudge(w.frame);
                w.covered
            }
            Err(_) => false,
        };
        let fresh = || if covered { sleep(REFRESH) };
        fresh();
        let mut s = snap(o, self.max_nodes, clock)?;
        // each frame of a page may be a page of its own
        let frames: Vec<Frame> = s.nodes.iter().filter(|n| n.facts.role == "AXWebArea").map(|n| n.facts.frame).collect();
        if covered && frames.len() > 1 {
            for f in frames {
                clock.check()?;
                o.ax.nudge(f);
            }
            fresh();
            s = snap(o, self.max_nodes, clock)?;
        }
        s.partial |= s.win.is_ok() && !s.has_page();
        Ok(s)
    }

    /// What the act would hit, from a fresh reading of the app. An id counts only while its control is what it was when
    /// it was seen.
    fn find(&self, o: &Open, act: &Act, s: &Snap, clock: &Clock) -> Result<Found, Fail> {
        let w = s.win.clone()?;
        if s.cut {
            return Err(o.no_answer());
        }
        type One = (Ax, Facts);
        let (at, control, mut under): (Option<Ax>, Option<One>, Vec<One>) = match act {
            Act::Press(id) | Act::SetText(id, _) | Act::Scroll(Some(id), ..) => {
                let seen = self.note(o, |n| n.controls.iter().find(|(c, _)| c.id == *id).cloned())?;
                let (then, el) = seen.ok_or(Fail::LookAgain)?;
                let now = sure_facts(&el, clock)?;
                // a page's name is its title and changes all the time; scrolling it is the same act whatever it is called
                let scroll = matches!(act, Act::Scroll(..)) && now.role == "AXWebArea";
                if !scroll && !then.same(&now.control(id.clone(), w.frame)) {
                    return Err(Fail::LookAgain);
                }
                (Some(el.clone()), Some((el, now)), vec![])
            }
            Act::Click(x, y) => {
                let then = self.note(o, |n| n.win.clone())?.ok_or(Fail::LookAgain)?;
                if then.el != w.el || (then.frame[2] - w.frame[2]).abs() > 1.0 || (then.frame[3] - w.frame[3]).abs() > 1.0 {
                    return Err(Fail::LookAgain);
                }
                if !in_picture(w.frame, *x, *y) {
                    return Err(Fail::Other("that point is outside the picture".into()));
                }
                match hit(o, &w.el, (w.frame[0] + x, w.frame[1] + y), self.web(o)?, clock)? {
                    Some(h) => (Some(h.at), h.control, h.under),
                    None => (None, None, vec![]),
                }
            }
            Act::Type(_) | Act::Key(_) => {
                // here too, so the user is not asked about a key that will not be sent
                let esc = matches!(act, Act::Key(k) if parse_combo(System::Mac, k).is_some_and(|c| is_esc(&c)));
                no_menu(&ax::windows(), o.app.pid, To::Pid(o.app.pid), esc)?;
                match o.sure_focus(clock)?.map(|el| ups(&el, clock)).transpose()?.and_then(|up| out_of_secure(up).into_iter().next()) {
                    Some(u) => {
                        let f = sure_facts(&u.el, clock)?;
                        let at = Some(u.el.clone());
                        if !is_holder(&f.role) {
                            (at, Some((u.el, f)), vec![])
                        } else if presses(act) && f.press && f.role != "AXWebArea" {
                            (at, None, vec![(u.el, f)])   // a row of a web page: no known control, but Space presses it
                        } else {
                            (at, None, vec![])
                        }
                    }
                    None => (None, None, vec![]),
                }
            }
            Act::Scroll(None, ..) | Act::Open => (None, None, vec![]),
        };
        let chain = at.map(|e| ups(&e, clock)).transpose()?.unwrap_or_default();
        // in a web page Return goes to the focus
        let other = |n: &&Node| returns(act) && n.facts.role == "AXComboBox" && !n.web && !chain.iter().any(|u| u.el == n.el);
        let lists: Vec<Ax> = s.nodes.iter().filter(other).map(|n| n.el.clone()).collect();
        lists_closed(&lists, clock)?;
        let keys = matches!(act, Act::Type(_) | Act::Key(_));
        let default = if keys { default_button(o, &chain, clock)? } else { None };
        let mut pressed: Vec<One> = match act {
            Act::Press(_) | Act::Click(..) => control.iter().cloned().collect(),
            _ if presses(act) => control.iter().chain(&under).filter(|(_, f)| !f.is_text()).cloned().collect(),
            _ => vec![],
        };
        pressed.extend(default.clone().filter(|_| returns(act)));
        let mut unsaid = under.iter().any(|(_, f)| f.unsaid);
        for (el, f) in pressed {
            let more = inside(&el, &f, s, self.max_nodes, clock)?;
            unsaid |= f.unsaid || more.iter().any(|(_, f)| f.unsaid);
            under.extend(more.into_iter().filter(|(e, _)| !under.iter().any(|(u, _)| u == e)).collect::<Vec<_>>());
        }
        let sheet = chain.iter().find(|u| matches!(u.role.as_str(), "AXSheet" | "AXPopover"))
            .and_then(|u| s.nodes.iter().find(|n| n.el == u.el)).map(|n| n.facts.frame);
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
                             default: default.as_ref().map(&mut known), dialog, partial: s.partial, unsaid };
            let old = n.other.len().saturating_sub(2 * MAX_NODES);
            n.other.drain(..old);
            t
        })?;
        let default = default.map(|d| d.0).zip(target.default.clone());
        Ok(Found { el: control.map(|c| c.0), target, default, lists, win: w, sheet })
    }

    /// Directly before the real click: the point still hits what was judged.
    fn same_spot(&self, o: &Open, act: &Act, (x, y): (f64, f64), f: &Found, s: &Snap) -> Result<(), Fail> {
        let clock = o.clock(READ);
        if matches!(act, Act::Click(..)) {
            return if f.target.holds(&self.find(o, act, s, &clock)?.target) { Ok(()) } else { Err(Fail::LookAgain) };
        }
        let h = hit(o, &f.win.el, (x + f.win.frame[0], y + f.win.frame[1]), self.web(o)?, &clock)?;
        let (Some(h), Some(c)) = (h, &f.target.control) else { return Err(Fail::LookAgain) };
        let way: Vec<String> = h.under.iter().map(|(_, f)| f.control(String::new(), [0.0; 4]).name).collect();
        let now = h.control.filter(|(el, _)| Some(el) == f.el.as_ref()).map(|(_, now)| now.control(c.id.clone(), f.win.frame));
        lands(c, &f.target.under, now.as_ref(), &way)
    }

    fn do_act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail> {
        if let (Act::Key(k), false) = (act, front_mode) {
            if parse_combo(System::Mac, k).is_some_and(|c| c.cmd || c.ctrl) {
                return Err(needs_mouse("shortcuts with cmd or ctrl do not arrive in the background"));
            }
        }
        let o = self.enter(app, false)?;
        let to = if front_mode { To::System } else { To::Pid(app.pid) };
        let clock = o.clock(READ);
        let before = self.read(&o, &clock)?;
        let found = self.find(&o, act, &before, &clock)?;
        if !target.holds(&found.target) {
            return Err(Fail::LookAgain);
        }
        let el = found.el.as_ref();
        let way = way(act, el, found.target.control.as_ref(), &found.win, to, &clock)?;

        // from here on the app is touched; a refusal puts it back
        let (focus, front) = (before.focus.clone().flatten(), ax::front_pid().filter(|p| front_mode && *p != app.pid));
        // a web page presses without it, and may name a row anew when it gets the focus
        let web = self.web(&o)?;
        let needs_focus = matches!(way, Way::SetText(_) | Way::PageKeys(_)) || (matches!(way, Way::Press(_)) && !web);
        let moves = el.filter(|e| needs_focus && focus.as_ref() != Some(*e) && e.can_set("AXFocused"));
        let r = (|| {
            if front.is_none() && moves.is_none() {
                return self.finish(&o, act, &way, &found, &before, to, &clock);
            }
            if front.is_some() {
                bring(app, &o.ended)?;
            }
            if let Some(el) = moves {
                o.may_act(to)?;
                el.set_flag("AXFocused", true);   // many controls need it
            }
            sleep(Duration::from_millis(50));
            let clock = o.clock(READ);
            let before = self.read(&o, &clock)?;
            let found = self.find(&o, act, &before, &clock)?;
            if !target.holds(&found.target) {
                return Err(Fail::LookAgain);
            }
            self.finish(&o, act, &way, &found, &before, to, &clock)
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
    fn finish(&self, o: &Open, act: &Act, way: &Way, f: &Found, before: &Snap, to: To, clock: &Clock) -> Result<Outcome, Fail> {
        let (el, c) = (f.el.as_ref(), f.target.control.as_ref());
        let secure = c.is_some_and(|c| c.secure);
        let writes = matches!(act, Act::SetText(..) | Act::Type(_));
        let in_field = (writes || matches!(act, Act::Key(_))) && c.is_some_and(is_text);
        let text = el.filter(|_| in_field).and_then(|e| Some((e, field(e)?)));
        let keys = if let Way::Key(k) | Way::PageKeys(k) = way { Some(stroke_now(k)?) } else { None };
        // the control once more: reading the dialog and the field took time
        if let (Some(el), Some(c)) = (el, c) {
            if !c.same(&sure_facts(el, clock)?.control(c.id.clone(), f.win.frame)) {
                return Err(Fail::LookAgain);
            }
        }
        clock.check()?;
        if let Way::Click(x, y) = way {
            self.same_spot(o, act, (*x, *y), f, before)?;
        }
        let web = self.web(o)?;
        // the gate looked at the user before the reading, which took time
        o.may_act(to)?;
        if let Some(point) = point(act, f).filter(|_| to != To::System) {
            arrow::show(arrow::At { pid: o.app.pid, wid: f.win.wid, window: f.win.frame, sheet: f.sheet, point, ended: o.ended.clone() });
        }
        perform(o, act, way, keys.as_ref(), f, web, to).map_err(|f| {
            arrow::hide();
            // an error of the others says that nothing was pressed or sent
            if matches!(way, Way::SetText(_) | Way::Pages(..) | Way::PageKeys(_)) { f.began(None) } else { f }
        })?;

        if secure && writes {
            return Ok(Outcome::NotKnown);   // what it changed is not readable
        }
        let Ok(then) = self.note(o, |n| std::mem::take(&mut n.lines)) else { return Ok(Outcome::NotKnown) };
        let focus_counts = matches!(way, Way::Click(..) | Way::Key(_));
        let t = Instant::now();
        let then: Vec<_> = then.into_iter().map(|t| renamed(&before.lines, t)).collect();
        let (then_bare, before_bare) = (then.iter().map(bare).collect::<Vec<_>>(), bare(&before.lines));
        // since when only numbers differ, and how they stood a moment later, when a scroll has come to its end
        let (mut ticked, mut stood): (Option<Instant>, Option<(Instant, Lines<Ax>)>) = (None, None);
        let (mut changed, mut unread);
        loop {
            if web {
                o.ax.nudge(f.win.frame);
            }
            let field = text.as_ref().and_then(|(e, was)| field(e).map(|now| (was, now)));
            // the field holds what it held before: what was typed may have been sent
            let sent = matches!((act, &field), (Act::Type(t), Some((was, now))) if t.chars().any(line_break) && one_break(&was.0) == one_break(&now.0));
            let only_field = match act {
                Act::SetText(..) => true,
                Act::Type(_) => text.is_some() && !sent,
                _ => false,
            };
            unread = in_field && field.is_none();
            changed = match (act, field) {
                (Act::SetText(_, want), Some((was, now))) => set_changed(&was.0, &now.0, want),
                (Act::Type(t), Some((was, now))) => typed_changed(&was.0, was.1, &now.0, t),
                (_, Some((was, now))) => Some(now.0 != was.0 || differ(&now.1, &was.1)),
                _ => None,
            };
            if changed != Some(true) && !only_field {
                // what is missing from a reading would look like a change
                changed = self.read(o, &o.clock(READ)).ok().filter(|s| before.comparable(s)).and_then(|s| {
                    if let Act::Type(t) = act {
                        // it shows without the Return that sent it; in a field that is not known it must all be there
                        return shows(&then, &before.lines, s.lines, if sent { t.trim_matches(line_break) } else { t });
                    }
                    if focus_counts && differ(&s.focus, &before.focus) {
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
                });
            }
            let over = ticked.map_or(t.elapsed() >= SETTLE, |at| at.elapsed() >= CALM + TICK + Duration::from_millis(400));
            if changed == Some(true) || over {
                break;
            }
            if o.stopped().is_err() {
                return Ok(Outcome::NotKnown);
            }
            sleep(Duration::from_millis(80));
        }
        if secure || unread {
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
        let shows = |pid: i32| ax::windows().iter().any(|w| w.pid == pid && w.layer == 0 && w.alpha > 0.0 && w.frame[2] > 1.0 && w.frame[3] > 1.0);
        if !alone(app, ax::started(app.pid), &copies(&app.id))? {
            return if shows(app.pid) { Ok(Outcome::AlreadyOpen) } else { Err(Fail::Other(SEVERAL.into())) };
        }
        let one = Some(app.clone()).filter(|a| a.pid > 0).or_else(|| copies(&app.id).into_iter().next()).unwrap_or(app.clone());
        let was = Some(one.pid).filter(|pid| *pid > 0).map(|pid| (pid, count(pid)));
        if off() {
            return Err(stopped());
        }
        let Some(folder) = to_open(folder_of(&one), one.pid > 0 && shows(one.pid))? else { return Ok(Outcome::AlreadyOpen) };
        run("/usr/bin/open", &["-g", "-a", &folder.to_string_lossy()], left(PROGRAM), ended).map_err(|e| Fail::Other(e).began(None))?;
        let done = match was {
            None => wait(left(PROGRAM), || off() || !copies(&app.id).is_empty()),
            Some((pid, n)) => wait(left(SETTLE), || off() || count(pid) != n),
        };
        match was {
            _ if off() => Err(stopped().began(None)),
            None if !done => Err(Fail::Other(format!("{} did not start", app.name)).began(None)),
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
    if !alone(app, ax::started(app.pid), &copies(&app.id))? {
        return Err(Fail::Other(format!("{} did not come to the front: {SEVERAL}", app.name)));
    }
    run("/usr/bin/open", &["-a", &folder_of(app)?.to_string_lossy()], PROGRAM, ended).map_err(Fail::Other)?;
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
            by_id.or_else(|| of_name(
                || installed(name.trim()).map(|app| copies(&app.id).into_iter().next().unwrap_or(app)),
                || running(|a| is(a.localizedName())).into_iter().next(),
            ))
        })
    }

    fn copies(&self, id: &str) -> Vec<(AppId, Option<String>)> {
        autoreleasepool(|_| {
            let shown: Vec<_> = ax::windows().into_iter().filter(|w| w.layer == 0).collect();
            let title = |pid: i32| {
                // Chrome has small windows without a title over its own
                let mut own = shown.iter().filter(|w| w.pid == pid).map(|w| w.title.trim()).peekable();
                own.peek().copied().map(|top| own.find(|t| !t.is_empty()).unwrap_or(top).to_string())
            };
            copies(id).into_iter().map(|a| (a.clone(), title(a.pid))).collect()
        })
    }

    fn front(&self) -> Option<AppId> {
        autoreleasepool(|_| app_of(ax::front_pid()?))
    }

    fn windows_of(&self, mine: &dyn Fn(i32) -> bool) -> Vec<AppId> {
        autoreleasepool(|_| {
            let pids: HashSet<i32> = ax::windows().iter().filter(|w| w.layer == 0).map(|w| w.pid).collect();
            pids.into_iter().filter(|p| mine(*p)).filter_map(app_of).collect()
        })
    }

    fn see(&self, app: &AppId) -> Result<Seen, Fail> {
        autoreleasepool(|_| {
            let o = self.enter(app, true)?;
            if !granted().0 {
                return Err(Fail::Permission("Screen Recording"));
            }
            let s = self.read(&o, &o.clock(READ))?;
            let no_page = !s.cut && self.web(&o)? && !s.has_page();
            let w = s.win?;
            let n = self.next.fetch_add(1, Relaxed);
            let (mut controls, mut left_out): (Vec<(Control, Ax)>, bool) = (vec![], s.cut || s.partial);
            let lines = if s.cut || s.partial { vec![] } else { vec![s.lines] };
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
            let shot = picture(&w, n, &o.ended);
            o.alive()?;
            let (jpeg, scale) = shot?;
            let seen = Seen { jpeg, scale, controls: controls.iter().map(|(c, _)| c.clone()).collect(), covered: w.covered, left_out, no_page: no_page && w.covered, no_picture: None };
            self.note(&o, |x| (x.controls, x.win, x.other, x.lines) = (controls, Some(w), vec![], lines))?;
            Ok(seen)
        })
    }

    fn target(&self, app: &AppId, act: &Act) -> Result<Target, Fail> {
        autoreleasepool(|_| {
            if *act == Act::Open {
                self.notes().entry(key_of(app)).or_default();   // `release` takes it away, and `act` goes by it
                return Ok(Target::default());
            }
            let o = self.enter(app, true)?;
            let clock = o.clock(READ);
            let s = self.read(&o, &clock)?;
            let t = self.find(&o, act, &s, &clock)?.target;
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
            let ended = self.notes().get(&key_of(app)).ok_or_else(stopped)?.ended.clone();
            let r = self.start(app, &ended);
            if app.pid <= 0 {
                self.notes().remove(&key_of(app));   // what runs now has another key
            }
            r
        })
    }

    fn asks(&self) {
        arrow::hide();
    }

    fn release(&self, app: &AppId) {
        arrow::hide();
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

    fn idle(&self) -> Duration {
        ax::idle().unwrap_or_default()
    }

    fn clicked(&self, app: &AppId, before: Option<&AppId>) -> Option<Duration> {
        autoreleasepool(|_| {
            let (x, y) = ax::pointer()?;
            ax::clicked().filter(|_| went_to(System::Mac, &pids_at(x, y), app, before))
        })
    }

    fn pointer(&self) -> Option<(f64, f64)> {
        ax::pointer()
    }

    fn locked(&self) -> bool {
        ax::locked()
    }

    fn about(&self) -> About {
        let (screen, accessibility) = granted();
        about(screen, accessibility)
    }

    fn is_web(&self, _: &AppId) -> bool {
        true   // not asked on a Mac
    }
}
