// The macOS driver: looks at and acts in one app through Accessibility and events to that process, so the user keeps the
// mouse, the keyboard and the app in front. Every public call may take some seconds when the app is slow: never call it on
// the main thread. The lock guards only this driver's notes and is never held across a call to an app, so a hanging app
// delays nobody else. Pressing a parent of what is at a point and waiting for a change to show are ported from
// Executor.swift of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence text is in
// THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet, VecDeque};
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
use super::risk::is_text;
use crate::computer::granted;
use ax::{Ax, Frame, To};

mod ax;
#[cfg(test)]
mod tests;

/// Waiting for a web page's controls after the wake flag; reading one tree; waiting for a change to show; another program.
const WAKE: Duration = Duration::from_secs(4);
const READ: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_millis(1200);
const PROGRAM: Duration = Duration::from_secs(5);
const MAX_NODES: usize = 4000;
const MAX_CONTROLS: usize = 500;

// ---------- pure rules ----------

/// Whether no part of `win` that lies on a screen is left uncovered by the windows above it.
fn covered(win: Frame, screens: &[Frame], above: &[Frame]) -> bool {
    let corners = |r: &Frame| [r[0], r[1], r[0] + r[2], r[1] + r[3]];
    let cut = |a: [f64; 4], b: [f64; 4]| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    let some = |r: &[f64; 4]| r[2] - r[0] > 0.0 && r[3] - r[1] > 0.0;
    let mut left: Vec<[f64; 4]> = screens.iter().map(|s| cut(corners(&win), corners(s))).filter(some).collect();
    for b in above.iter().map(corners) {
        left = left.into_iter().flat_map(|r| {
            let c = cut(r, b);
            if !some(&c) {
                return vec![r];
            }
            // what is left over, under, beside the cut
            [[r[0], r[1], r[2], c[1]], [r[0], c[3], r[2], r[3]], [r[0], c[1], c[0], c[3]], [c[2], c[1], r[2], c[3]]]
                .into_iter().filter(some).collect()
        }).collect();
    }
    left.is_empty()
}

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

/// An identifier as words, since the risk rules read words: "sendButton" → "send button". "" when it says nothing.
fn words(id: &str) -> String {
    if id.starts_with("_NS:") {   // numbered by AppKit
        return String::new();
    }
    let c: Vec<char> = id.chars().collect();
    let mut out = String::new();
    for (i, x) in c.iter().enumerate() {
        let before = i.checked_sub(1).map(|j| c[j]);
        let camel = x.is_uppercase()
            && before.is_some_and(|b| b.is_lowercase() || (b.is_uppercase() && c.get(i + 1).is_some_and(|n| n.is_lowercase())));
        let number = before.is_some_and(|b| b.is_alphanumeric() && x.is_alphanumeric() && b.is_numeric() != x.is_numeric());
        if camel || number {
            out.push(' ');
        }
        if x.is_alphanumeric() { out.extend(x.to_lowercase()) } else { out.push(' ') }
    }
    let w: Vec<&str> = out.split_whitespace().collect();
    if w.iter().any(|w| w.chars().count() > 1 && !w.contains(char::is_numeric)) { w.join(" ") } else { String::new() }
}

/// Never the text of a field: the value counts only where it is what the control shows as its own name.
fn name_of(title: &str, description: &str, label: &str, role: &str, value: &str, placeholder: &str, identifier: &str) -> String {
    let value = if matches!(role, "AXButton" | "AXLink" | "AXPopUpButton" | "AXMenuButton" | "AXStaticText") { value } else { "" };
    let id = words(identifier);
    let all = [title, description, label, value, placeholder, &id].map(str::trim);
    let name = all.iter().find(|n| n.chars().any(char::is_alphanumeric)).or_else(|| all.iter().find(|n| !n.is_empty())).copied().unwrap_or("");
    // a web page's code name as a label: "sendButton", not "iPhone"
    let code = name.chars().all(char::is_alphanumeric)
        && name.chars().take(2).all(char::is_lowercase)
        && name.chars().any(char::is_uppercase);
    if code { words(name) } else { name.into() }
}

/// `changed`: None when nothing could be read back. A covered Chromium or Electron window reports old text.
fn outcome(changed: Option<bool>, covered_web: bool) -> Outcome {
    match changed {
        Some(true) => Outcome::Done,
        Some(false) if !covered_web => Outcome::NoVisibleChange,
        _ => Outcome::NotKnown,
    }
}

/// Two readings of one window, each with whether it was cut short. None: equal as far as both go, the rest is not known.
fn differs(a: (&[String], bool), b: (&[String], bool)) -> Option<bool> {
    if a.0.iter().zip(b.0).any(|(x, y)| x != y) {
        Some(true)
    } else if a.1 || b.1 {
        None
    } else {
        Some(a.0.len() != b.0.len())
    }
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

/// Run a program of the system to its end; kill it after `limit`.
fn run(program: &str, args: &[&str], limit: Duration) -> Result<(), String> {
    let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("{program}: {e}"))?;
    let t = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(format!("{program} failed: {s}")),
            Ok(None) if t.elapsed() < limit => sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} did not end"));
            }
        }
    }
}

// ---------- reading ----------

// Roles that only hold others: their value says nothing, and a point or the focus on one is on no known control.
const HOLDERS: &[&str] = &["AXApplication", "AXWindow", "AXSheet", "AXDrawer", "AXPopover", "AXGroup", "AXScrollArea", "AXWebArea",
    "AXSplitGroup", "AXLayoutArea", "AXToolbar", "AXTabGroup", "AXList", "AXTable", "AXOutline", "AXBrowser", "AXRow", "AXUnknown"];

/// What one element says about itself. The text of a secure field is never read.
struct Facts {
    role: String,
    sub: String,
    name: String,
    secure: bool,
    press: bool,
    frame: Frame,
    value: String,
    state: [Option<bool>; 2],
    kids: Vec<Ax>,
}

impl Facts {
    fn control(&self, id: String, origin: Frame) -> Control {
        let [x, y, w, h] = self.frame;
        Control { id, role: self.role.clone(), name: self.name.clone(), secure: self.secure, can_press: self.press,
                  frame: [x - origin[0], y - origin[1], w, h] }
    }
    /// One line that changes when what the element shows changes.
    fn mark(&self, origin: Frame) -> String {
        let [x, y, w, h] = self.frame;
        format!("{} {:?} {:?} {:?} {:.0} {:.0} {w:.0} {h:.0}", self.role, self.name, self.value, self.state, x - origin[0], y - origin[1])
    }
}

fn is_secure(role: &str, sub: &str) -> bool {
    role == "AXSecureTextField" || sub == "AXSecureTextField"
}

fn is_dialog(role: &str, sub: &str) -> bool {
    matches!(role, "AXSheet" | "AXPopover")
        || matches!(sub, "AXDialog" | "AXSystemDialog" | "AXApplicationDialog" | "AXApplicationAlertDialog")
}

fn facts(el: &Ax) -> Result<Facts, i32> {
    let mut a = el.many(&["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXPlaceholderValue", "AXIdentifier", "AXPosition",
                          "AXSize", "AXEnabled", "AXSelected", "AXTitleUIElement", "AXChildren"])?.into_iter();
    let mut text = || a.next().and_then(ax::text_of).unwrap_or_default();
    let (role, sub, title, description, placeholder, identifier) = (text(), text(), text(), text(), text(), text());
    let frame = ax::frame_of(a.next(), a.next());
    let state = [a.next(), a.next()].map(|o| o.and_then(ax::num_of).map(|n| n != 0.0));
    let label = a.next().and_then(ax::el_of).filter(|_| title.is_empty() && description.is_empty());
    let kids = a.next().map(ax::els_of).unwrap_or_default();
    let secure = is_secure(&role, &sub);
    let value = if secure || HOLDERS.contains(&role.as_str()) { String::new() } else { shown_value(el)? };
    let label = label.map(|l| label_text(&l)).transpose()?.unwrap_or_default();
    let name = name_of(&title, &description, &label, &role, &value, &placeholder, &identifier);
    let press = el.actions().iter().any(|a| a == "AXPress");
    Ok(Facts { role, sub, name, secure, press, frame, value, state, kids })
}

// Only for an element known not to be secure. An app that did not answer is an error, not an empty value.
fn shown_value(el: &Ax) -> Result<String, i32> {
    match el.get("AXValue") {
        Ok(v) => Ok(ax::text_of(v.clone()).or_else(|| ax::num_of(v).map(|n| n.to_string())).unwrap_or_default()),
        Err(ax::CANNOT_COMPLETE) => Err(ax::CANNOT_COMPLETE),
        Err(_) => Ok(String::new()),
    }
}

// The label a control names as its own. Only a static text's value is a label; any other value is content.
fn label_text(el: &Ax) -> Result<String, i32> {
    if el.text("AXRole").as_deref() == Some("AXStaticText") { shown_value(el) } else { Ok(el.text("AXTitle").unwrap_or_default()) }
}

struct Node {
    el: Ax,
    facts: Facts,
    /// Inside a web page.
    web: bool,
}

/// The elements under `root`, level by level. Some(n): after the first n something is missing, the limits cut it short
/// or an element did not answer.
fn tree(root: &Ax, max: usize, until: Instant) -> (Vec<Node>, Option<usize>) {
    let mut queue = VecDeque::from([(root.clone(), false)]);
    let (mut out, mut sure) = (vec![], None);
    while let Some((el, web)) = queue.pop_front() {
        if out.len() >= max || Instant::now() >= until {
            return (out, sure.or(Some(max)));
        }
        let mut f = match facts(&el) {
            Ok(f) => f,
            Err(ax::CANNOT_COMPLETE) => {
                sure = sure.or(Some(out.len()));
                continue;
            }
            Err(_) => continue,   // gone since its parent was read
        };
        let web = web || f.role == "AXWebArea";
        let mut kids = std::mem::take(&mut f.kids);
        if matches!(f.role.as_str(), "AXTable" | "AXOutline" | "AXList") {
            let rows = el.els("AXVisibleRows");   // a long list has thousands of rows nobody sees
            if !rows.is_empty() {
                kids = rows;
            }
        }
        if !f.secure {
            queue.extend(kids.into_iter().map(|k| (k, web)));
        }
        out.push(Node { el, facts: f, web });
    }
    (out, sure)
}

/// The element and what holds it, from the inside out, with role and subrole.
fn ups(el: &Ax) -> impl Iterator<Item = (Ax, String, String)> {
    let mut at = Some(el.clone());
    std::iter::from_fn(move || {
        let el = at.take()?;
        let mut a = el.many(&["AXRole", "AXSubrole", "AXParent"]).ok()?.into_iter();
        let (role, sub) = (a.next().and_then(ax::text_of).unwrap_or_default(), a.next().and_then(ax::text_of).unwrap_or_default());
        at = a.next().and_then(ax::el_of);
        Some((el, role, sub))
    }).take(100)
}

/// The control at a point: what is there, or a parent near it that takes a press.
fn hit(app: &Ax, win: &Ax, x: f64, y: f64) -> Result<Option<(Ax, Facts)>, Fail> {
    let Some(leaf) = app.at(x, y) else { return Ok(None) };
    let up: Vec<_> = ups(&leaf).collect();
    if up.iter().find(|(_, role, _)| role == "AXWindow").is_none_or(|(w, ..)| w != win) {
        return Err(Fail::LookAgain);   // another window of this app is there now, not the one in the picture
    }
    let mut first = None;
    for (el, role, _) in up.into_iter().take(5) {
        if matches!(role.as_str(), "AXWindow" | "AXSheet" | "AXWebArea") {
            break;
        }
        let Ok(f) = facts(&el) else { break };
        if f.press || is_text(&f.control(String::new(), [0.0; 4])) {
            return Ok(Some((el, f)));
        }
        if first.is_none() && !HOLDERS.contains(&role.as_str()) {
            first = Some((el, f));
        }
    }
    Ok(first)
}

// What a dialog says: its title and its labels, not its buttons and not what was typed in it.
fn dialog_text(dialog: &Ax) -> Vec<String> {
    let (nodes, _) = tree(dialog, 400, Instant::now() + Duration::from_millis(1500));
    nodes.iter().enumerate().filter_map(|(i, n)| match n.facts.role.as_str() {
        "AXStaticText" if !n.facts.value.trim().is_empty() => Some(n.facts.value.trim().to_string()),
        "AXStaticText" => Some(n.facts.name.clone()),
        "AXSheet" => None,   // macOS names every sheet "alert" or "dialog"
        _ if i == 0 => Some(n.facts.name.clone()),
        _ => None,
    }).filter(|t| !t.is_empty()).collect()
}

#[derive(Clone)]
struct Win {
    el: Ax,
    wid: u32,
    frame: Frame,
    covered: bool,
}

/// One reading of the app: enough to tell whether an act changed something.
struct Snap {
    win: Result<Win, Fail>,
    titles: Vec<String>,
    modal: Vec<Ax>,
    nodes: Vec<Node>,
    marks: Vec<String>,
    partial: bool,
    focus: Option<Ax>,
}

impl Snap {
    fn changed(&self, now: &Snap, focus: bool) -> Option<bool> {
        let other_window = match (&self.win, &now.win) {
            (Ok(a), Ok(b)) => a.el != b.el,
            (a, b) => a.is_ok() != b.is_ok(),
        };
        if self.titles != now.titles || other_window || (focus && self.focus != now.focus) {
            return Some(true);
        }
        differs((&self.marks, self.partial), (&now.marks, now.partial))
    }
}

fn no_answer(app: &AppId) -> Fail {
    Fail::Other(format!("{} does not answer", app.name))
}

/// The app's windows; also the first question to an app, which tells whether it answers at all.
fn all_windows(app: &AppId, ax: &Ax) -> Result<Vec<Ax>, Fail> {
    match ax.get("AXWindows") {
        Ok(w) => Ok(ax::els_of(w)),
        Err(ax::CANNOT_COMPLETE) => Err(no_answer(app)),
        Err(_) => Ok(vec![]),
    }
}

/// The window an agent works in: the focused one, else the main one, else the first on the screen.
fn window(app: &AppId, ax: &Ax, all: &[Ax]) -> Result<Win, Fail> {
    if ax.flag("AXHidden") == Some(true) {
        return Err(Fail::Minimized);
    }
    let focused = ax.el("AXFocusedWindow").map(|w| if w.text("AXRole").as_deref() == Some("AXSheet") { w.el("AXParent").unwrap_or(w) } else { w });
    let shown = ax::windows();
    let mut minimized = false;
    for el in focused.into_iter().chain(ax.el("AXMainWindow")).chain(all.iter().cloned()) {
        if el.flag("AXMinimized") == Some(true) {
            minimized = true;
            continue;
        }
        let f = el.frame();
        // no public call gives the window server's number of an element: the same place and size of the same process
        let same = |w: &ax::CgWin| w.pid == app.pid && w.frame.iter().zip(f).all(|(a, b)| (a - b).abs() < 2.0);
        if let Some(i) = shown.iter().position(same).filter(|_| f[2] > 1.0 && f[3] > 1.0) {
            let me = std::process::id() as i32;
            // layers from 20 up are the Dock, the menu bar and see-through overlays
            let above: Vec<Frame> = shown[..i].iter()
                .filter(|w| (0..20).contains(&w.layer) && w.alpha > 0.95 && (w.pid != me || w.layer == 0)).map(|w| w.frame).collect();
            return Ok(Win { el, wid: shown[i].wid, frame: f, covered: covered(f, &ax::displays(), &above) });
        }
    }
    if ax.is_hung() {
        return Err(no_answer(app));
    }
    Err(if minimized { Fail::Minimized } else { Fail::Other(format!("{} has no window on this screen", app.name)) })
}

fn snap(app: &AppId, ax: &Ax, budget: Duration) -> Result<Snap, Fail> {
    let until = Instant::now() + budget;
    let all = all_windows(app, ax)?;
    let mut titles = vec![];
    let mut modal = vec![];
    for w in all.iter().take(30).take_while(|_| Instant::now() < until) {
        titles.push(w.text("AXTitle").unwrap_or_default());
        if w.flag("AXModal") == Some(true) {
            modal.push(w.clone());
        }
    }
    if Instant::now() >= until {
        return Err(no_answer(app));   // fewer titles than there are would look like a change
    }
    let win = window(app, ax, &all);
    let (nodes, sure) = win.as_ref().map(|w| tree(&w.el, MAX_NODES, until)).unwrap_or_default();
    let origin = win.as_ref().map_or([0.0; 4], |w| w.frame);
    let marks = nodes.iter().take(sure.unwrap_or(usize::MAX)).map(|n| n.facts.mark(origin)).collect();
    let focus = ax.el("AXFocusedUIElement");
    if ax.is_hung() {
        return Err(no_answer(app));   // what is missing would look like a change
    }
    Ok(Snap { win, titles, modal, marks, nodes, partial: sure.is_some(), focus })
}

/// The text of every dialog the control is in or that is open in the window; for a key also the name of the button
/// Return would press.
fn dialog(ax: &Ax, el: Option<&Ax>, snap: &Snap, key: bool) -> String {
    let mut open: Vec<Ax> = el.into_iter().flat_map(ups).filter(|(_, role, sub)| is_dialog(role, sub)).map(|(e, ..)| e).collect();
    // read again, a sheet may have opened since the tree was read
    let front = ax.el("AXFocusedWindow").filter(|w| is_dialog(&w.text("AXRole").unwrap_or_default(), &w.text("AXSubrole").unwrap_or_default()));
    let in_window = snap.nodes.iter().filter(|n| is_dialog(&n.facts.role, &n.facts.sub)).map(|n| n.el.clone());
    open.extend(front.into_iter().chain(snap.modal.iter().cloned()).chain(in_window));
    let mut done: Vec<&Ax> = vec![];
    let mut said = HashSet::new();
    let mut out = vec![];
    for d in &open {
        if done.contains(&d) {
            continue;
        }
        done.push(d);
        let default = d.el("AXDefaultButton").filter(|_| key).and_then(|b| facts(&b).ok()).map(|f| f.name);
        out.extend(dialog_text(d).into_iter().chain(default).filter(|t| said.insert(t.clone())));
    }
    out.join(" ")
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
    let name = a.localizedName()?.to_string();
    Some(AppId { name, id: a.bundleIdentifier().map(|b| b.to_string()).unwrap_or_default(), pid, started: ax::started(pid)? })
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
    running(|a| a.bundleIdentifier().is_some_and(|b| b.to_string().eq_ignore_ascii_case(id)))
}

fn installed(name: &str) -> Option<AppId> {
    let (w, n) = (NSWorkspace::sharedWorkspace(), NSString::from_str(name));
    #[allow(deprecated)]   // no other call finds an app by the name the user knows
    let url = w.URLForApplicationWithBundleIdentifier(&n).or_else(|| w.fullPathForApplication(&n).map(|p| NSURL::fileURLWithPath(&p)))?;
    let id = NSBundle::bundleWithURL(&url)?.bundleIdentifier()?.to_string();
    let file = PathBuf::from(url.path()?.to_string());
    Some(AppId { name: file.file_stem()?.to_string_lossy().into_owned(), id, pid: 0, started: 0 })
}

fn is_electron(pid: i32) -> bool {
    ax::running(pid).and_then(|a| a.bundleURL()).and_then(|u| u.path())
        .is_some_and(|p| PathBuf::from(p.to_string()).join("Contents/Frameworks/Electron Framework.framework").exists())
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
fn picture(w: &Win, n: u64) -> Result<Vec<u8>, Fail> {
    let file = Temp(std::env::temp_dir().join(format!("practorum-desk-{}-{n}.jpg", std::process::id())));
    let path = file.0.to_string_lossy().into_owned();
    let (wid, width) = (w.wid.to_string(), (w.frame[2] as u32).to_string());
    run("/usr/sbin/screencapture", &["-x", "-o", "-l", &wid, "-t", "jpg", &path], PROGRAM)
        .and_then(|()| run("/usr/bin/sips", &["--resampleWidth", &width, "-s", "format", "jpeg", &path, "--out", &path], PROGRAM))
        .and_then(|()| std::fs::read(&file.0).map_err(|e| e.to_string()))
        .map_err(|e| Fail::Other(format!("no picture of the window: {e}")))
}

// ---------- the driver ----------

/// What the driver remembers of one process.
#[derive(Default)]
struct Notes {
    /// The controls of the newest look, and its window.
    controls: Vec<(Control, Ax)>,
    win: Option<Win>,
    /// The control `target` gave that was in no look.
    other: Option<(String, Ax)>,
    /// The web flag of this app, once known; the one we switched on.
    web: Option<Option<&'static str>>,
    woke: Option<&'static str>,
    ended: Arc<AtomicBool>,
}

pub struct MacDriver {
    apps: Mutex<HashMap<(i32, u64), Notes>>,
    next: AtomicU64,
}

/// The app an act is in, checked.
struct Open<'a> {
    app: &'a AppId,
    ax: Ax,
    ended: Arc<AtomicBool>,
}

impl Open<'_> {
    /// Asked as late as possible before each thing that is done.
    fn alive(&self) -> Result<(), Fail> {
        if self.ended.load(Relaxed) {
            return Err(Fail::Other("stopped".into()));
        }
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
    fn focus(&self) -> Option<Ax> {
        self.ax.el("AXFocusedUIElement")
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

fn set_text(el: &Ax, c: &Control, text: &str) -> Result<(), Fail> {
    if !is_text(c) {
        return Err(Fail::Other("this is not a text field".into()));
    }
    // a native text area: replace all of it as an edit, which the user can undo
    if c.role == "AXTextArea" && el.can_set("AXSelectedText") && !ups(el).any(|(_, role, _)| role == "AXWebArea") {
        let len = shown_value(el).map_err(|_| Fail::Other("the field does not answer".into()))?.encode_utf16().count();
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
        ax::key(to, 0, 0, Some(c));
    }
    Ok(())
}

fn scroll(o: &Open, el: Option<&Ax>, w: &Win, dir: Dir, pages: u8, to: To) -> Result<(), Fail> {
    let pages = pages.clamp(1, 20);
    let [left, top, width, height] = w.frame;
    let outside = |f: Frame| f[0] + f[2] <= left || f[1] + f[3] <= top || f[0] >= left + width || f[1] >= top + height;
    if to == To::System {
        let f = el.map(Ax::frame).filter(|f| !outside(*f)).unwrap_or(w.frame);
        let (x, y, lines) = (f[0] + f[2] / 2.0, f[1] + f[3] / 2.0, i32::from(pages) * 10);
        o.may_point(x, y)?;
        let (dy, dx) = match dir { Dir::Up => (lines, 0), Dir::Down => (-lines, 0), Dir::Left => (0, lines), Dir::Right => (0, -lines) };
        ax::wheel(x, y, dy, dx);
        return Ok(());
    }
    if let Some(el) = el {
        // a native scroll area turns its pages itself, also when the focus is elsewhere
        let by_page = match dir {
            Dir::Up => "AXScrollUpByPage",
            Dir::Down => "AXScrollDownByPage",
            Dir::Left => "AXScrollLeftByPage",
            Dir::Right => "AXScrollRightByPage",
        };
        if let Some((area, ..)) = ups(el).take(12).find(|(e, ..)| e.actions().iter().any(|a| a == by_page)) {
            for _ in 0..pages {
                o.alive()?;
                area.perform(by_page);
            }
            return Ok(());
        }
        if outside(el.frame()) && el.actions().iter().any(|a| a == "AXScrollToVisible") {
            el.perform("AXScrollToVisible");
            return Ok(());
        }
    }
    let key = match dir { Dir::Up => "pageup", Dir::Down => "pagedown", _ => return Err(needs_mouse("scrolling sideways needs the mouse here")) };
    let key = Combo { cmd: false, ctrl: false, alt: false, shift: false, key: key.into() };
    for _ in 0..pages {
        o.alive()?;
        post_key(to, &key)?;
    }
    Ok(())
}

/// What an act does, once its target was found again.
fn perform(o: &Open, act: &Act, el: Option<&Ax>, c: Option<&Control>, w: &Win, to: To) -> Result<(), Fail> {
    match act {
        Act::Press(_) | Act::Click(..) if to == To::System => {
            let (x, y) = match (act, c) {
                (Act::Click(x, y), _) => (*x, *y),
                (_, Some(c)) => (c.frame[0] + c.frame[2] / 2.0, c.frame[1] + c.frame[3] / 2.0),
                _ => return Err(Fail::LookAgain),
            };
            let (x, y) = (x + w.frame[0], y + w.frame[1]);
            o.may_point(x, y)?;
            if hit(&o.ax, &w.el, x, y)?.map(|h| h.0).as_ref() != el {
                return Err(Fail::LookAgain);
            }
            ax::click(x, y);
        }
        Act::Press(_) | Act::Click(..) => {
            let el = el.filter(|_| c.is_some_and(|c| c.can_press)).ok_or_else(|| needs_mouse(NO_PRESS))?;
            match el.perform("AXPress") {
                ax::INVALID => return Err(Fail::LookAgain),
                ax::ACTION_UNSUPPORTED => return Err(needs_mouse(NO_PRESS)),
                _ => {}   // any other code proves nothing: a press that opens a dialog times out
            }
        }
        Act::SetText(_, text) => {
            let (Some(el), Some(c)) = (el, c) else { return Err(Fail::LookAgain) };
            set_text(el, c, text)?;
        }
        Act::Type(text) => type_text(o, el, text, to)?,
        Act::Key(k) => {
            let k = parse_combo(k).ok_or_else(|| Fail::Other(format!("{k:?} is not a key")))?;
            o.may_post(to)?;
            if el.is_some() && o.focus().as_ref() != el {
                return Err(Fail::LookAgain);
            }
            post_key(to, &k)?;
        }
        Act::Scroll(_, dir, pages) => scroll(o, el, w, *dir, *pages, to)?,
        Act::Open => {}
    }
    Ok(())
}

// The text and the caret of a field; facts() never reads a secure one.
fn field(el: &Ax, caret: bool) -> Option<(String, Option<(usize, usize)>)> {
    let f = facts(el).ok().filter(|f| !f.secure)?;
    Some((f.value, el.range("AXSelectedTextRange").filter(|_| caret)))
}

impl Default for MacDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl MacDriver {
    pub fn new() -> Self {
        Ax::limit_calls();
        MacDriver { apps: Mutex::default(), next: AtomicU64::new(1) }
    }

    // only for a short read or write of the notes; never call an app while this is held
    fn notes(&self) -> MutexGuard<'_, HashMap<(i32, u64), Notes>> {
        self.apps.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn note<T>(&self, app: &AppId, f: impl FnOnce(&mut Notes) -> T) -> T {
        f(self.notes().entry((app.pid, app.started)).or_default())
    }

    /// The app, when we may read it and it is still the same process; a web app is woken once.
    fn enter<'a>(&self, app: &'a AppId) -> Result<Open<'a>, Fail> {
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
        let (known, ended) = self.note(app, |n| (n.web, n.ended.clone()));
        let o = Open { app, ax, ended };
        if known.is_none() {
            let flag = wake_flag(&app.id, is_electron(app.pid));
            if flag.is_none_or(|f| self.wake(&o, f)) {
                self.note(app, |n| n.web = Some(flag));
            }
        }
        Ok(o)
    }

    /// False: no window to read yet, so the page was not waited for.
    fn wake(&self, o: &Open, flag: &'static str) -> bool {
        if o.ax.flag(flag) == Some(true) && !self.note(o.app, |n| n.woke.is_some()) {
            return true;   // on already, for someone else: not ours to put back
        }
        if o.ended.load(Relaxed) {
            return true;
        }
        self.note(o.app, |n| n.woke = Some(flag));
        o.ax.set_flag(flag, true);   // answers an error and still works
        let until = Instant::now() + WAKE;
        let mut window = true;
        wait(WAKE, || {
            let Ok(s) = snap(o.app, &o.ax, until.saturating_duration_since(Instant::now())) else { return true };
            window = s.win.is_ok();
            !window || o.ended.load(Relaxed) || s.nodes.iter().any(|n| n.web && n.facts.press)
        });
        window
    }

    /// The control this act would hit now. An id counts only while its control is what it was when it was seen.
    fn control(&self, o: &Open, act: &Act, w: &Win) -> Result<(Option<Ax>, Option<Control>), Fail> {
        let (el, f) = match act {
            Act::Press(id) | Act::SetText(id, _) | Act::Scroll(Some(id), ..) => {
                let seen = self.note(o.app, |n| n.controls.iter().find(|(c, _)| c.id == *id).cloned());
                let (then, el) = seen.ok_or(Fail::LookAgain)?;
                let now = facts(&el).map_err(|c| if c == ax::CANNOT_COMPLETE { no_answer(o.app) } else { Fail::LookAgain })?
                    .control(id.clone(), w.frame);
                return if then.same(&now) { Ok((Some(el), Some(now))) } else { Err(Fail::LookAgain) };
            }
            Act::Click(x, y) => {
                let then = self.note(o.app, |n| n.win.clone()).ok_or(Fail::LookAgain)?;
                if then.el != w.el || (then.frame[2] - w.frame[2]).abs() > 1.0 || (then.frame[3] - w.frame[3]).abs() > 1.0 {
                    return Err(Fail::LookAgain);
                }
                if !(0.0..w.frame[2]).contains(x) || !(0.0..w.frame[3]).contains(y) {
                    return Err(Fail::Other("that point is outside the picture".into()));
                }
                match hit(&o.ax, &w.el, w.frame[0] + x, w.frame[1] + y)? {
                    Some(h) => h,
                    None => return Ok((None, None)),
                }
            }
            Act::Type(_) | Act::Key(_) => {
                let Some(el) = o.focus() else { return Ok((None, None)) };
                match facts(&el) {
                    Ok(f) if !HOLDERS.contains(&f.role.as_str()) => (el, f),
                    _ => return Ok((None, None)),
                }
            }
            Act::Scroll(None, ..) | Act::Open => return Ok((None, None)),
        };
        // the id stands for this element, so `act` can tell another one that looks the same
        let id = self.note(o.app, |n| {
            let known = n.controls.iter().map(|(c, e)| (&c.id, e)).chain(n.other.iter().map(|(i, e)| (i, e)));
            let known = known.filter(|(_, e)| **e == el).map(|(i, _)| i.clone()).next();
            known.unwrap_or_else(|| {
                let id = format!("{}-at", self.next.fetch_add(1, Relaxed));
                n.other = Some((id.clone(), el.clone()));
                id
            })
        });
        let c = f.control(id, w.frame);
        Ok((Some(el), Some(c)))
    }

    /// What the act would hit, from a fresh reading of the app.
    fn find(&self, o: &Open, act: &Act, s: &Snap) -> Result<(Option<Ax>, Target, Win), Fail> {
        let w = s.win.clone()?;
        let (el, control) = self.control(o, act, &w)?;
        let dialog = dialog(&o.ax, el.as_ref(), s, matches!(act, Act::Type(_) | Act::Key(_)));
        if o.ax.is_hung() {
            return Err(no_answer(o.app));   // a dialog that could not be read is not "no dialog"
        }
        Ok((el, Target { control, dialog }, w))
    }

    fn do_act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail> {
        if let (Act::Key(k), false) = (act, front_mode) {
            if parse_combo(k).is_some_and(|c| c.cmd || c.ctrl) {
                return Err(needs_mouse("shortcuts with cmd or ctrl do not arrive in the background"));
            }
        }
        let o = self.enter(app)?;
        let to = if front_mode { To::System } else { To::Pid(app.pid) };
        if front_mode {
            self.activate(app)?;
        }
        let mouse = front_mode && matches!(act, Act::Press(_) | Act::Click(..));
        // focus first, many controls need it; it is no change of the act, so it goes before the first reading
        if !mouse && matches!(act, Act::Press(_) | Act::Click(..) | Act::SetText(..) | Act::Scroll(Some(_), ..)) {
            let w = window(app, &o.ax, &all_windows(app, &o.ax)?)?;
            let (el, c) = self.control(&o, act, &w)?;
            if !(Target { control: c.clone(), dialog: target.dialog.clone() }).holds(target) {
                return Err(Fail::LookAgain);
            }
            if matches!(act, Act::Press(_) | Act::Click(..)) && !c.is_some_and(|c| c.can_press) {
                return Err(needs_mouse(NO_PRESS));
            }
            if let Some(el) = el {
                o.alive()?;
                el.set_flag("AXFocused", true);
                sleep(Duration::from_millis(50));
            }
        }
        let before = snap(app, &o.ax, READ)?;
        let (el, now, w) = self.find(&o, act, &before)?;
        if !target.holds(&now) {
            return Err(Fail::LookAgain);
        }
        let c = now.control.as_ref();
        let secure = c.is_some_and(|c| c.secure);
        let typing = matches!(act, Act::SetText(..) | Act::Type(_) | Act::Key(_));
        let caret = !matches!(act, Act::SetText(..));
        let text = el.as_ref().filter(|_| typing && c.is_some_and(is_text)).and_then(|e| Some((e, field(e, caret)?)));
        // the control once more: reading the dialog and the field took time
        let again = Target { control: self.control(&o, act, &w)?.1, dialog: now.dialog.clone() };
        if !target.holds(&again) {
            return Err(Fail::LookAgain);
        }
        o.alive()?;
        perform(&o, act, el.as_ref(), c, &w, to)?;

        let t = Instant::now();
        let mut changed;
        loop {
            changed = text.as_ref().and_then(|(e, was)| field(e, caret).map(|now| now != *was));
            // set text: only the field itself counts
            if changed != Some(true) && !matches!(act, Act::SetText(..)) {
                changed = snap(app, &o.ax, READ).ok().and_then(|s| before.changed(&s, mouse || matches!(act, Act::Key(_))));
            }
            if changed == Some(true) || t.elapsed() >= SETTLE {
                break;
            }
            if o.ended.load(Relaxed) {
                return Ok(Outcome::NotKnown);
            }
            sleep(Duration::from_millis(80));
        }
        if secure && typing {
            changed = changed.filter(|c| *c);   // what it would have changed is not readable
        }
        let web = self.note(app, |n| n.web.flatten().is_some());
        let hidden = || all_windows(app, &o.ax).and_then(|all| window(app, &o.ax, &all)).map_or(true, |w| w.covered);
        Ok(outcome(changed, web && changed == Some(false) && hidden()))
    }

    fn start(&self, app: &AppId) -> Result<Outcome, Fail> {
        if app.id.is_empty() {
            return Err(Fail::Other(format!("{} has no bundle id", app.name)));
        }
        let count = |pid: i32| ax::windows().iter().filter(|w| w.pid == pid && w.layer == 0).count();
        let was = copies(&app.id).first().map(|a| (a.pid, count(a.pid)));
        run("/usr/bin/open", &["-g", "-b", &app.id], PROGRAM).map_err(Fail::Other)?;
        match was {
            None if wait(PROGRAM, || !copies(&app.id).is_empty()) => Ok(Outcome::Done),
            None => Err(Fail::Other(format!("{} did not start", app.name))),
            Some((pid, n)) => Ok(outcome(Some(wait(SETTLE, || count(pid) != n)), false)),
        }
    }
}

impl Driver for MacDriver {
    fn resolve(&self, name: &str) -> Option<AppId> {
        autoreleasepool(|_| {
            let n = name.trim().to_lowercase();
            let is = |s: Option<objc2::rc::Retained<NSString>>| s.is_some_and(|s| s.to_string().to_lowercase() == n);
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
            let o = self.enter(app)?;
            if !granted().0 {
                return Err(Fail::Permission("Screen Recording"));
            }
            let s = snap(app, &o.ax, READ)?;
            let w = s.win?;
            let n = self.next.fetch_add(1, Relaxed);
            let mut controls: Vec<(Control, Ax)> = vec![];
            for node in s.nodes.into_iter().filter(|n| n.facts.frame[2] >= 1.0 && n.facts.frame[3] >= 1.0) {
                let c = node.facts.control(format!("{n}-{}", controls.len() + 1), w.frame);
                if (c.can_press || is_text(&c) || matches!(c.role.as_str(), "AXScrollArea" | "AXWebArea")) && controls.len() < MAX_CONTROLS {
                    controls.push((c, node.el));
                }
            }
            let jpeg = picture(&w, n)?;
            o.alive()?;
            let seen = Seen { jpeg, controls: controls.iter().map(|(c, _)| c.clone()).collect(), covered: w.covered };
            self.note(app, |x| (x.controls, x.win, x.other) = (controls, Some(w), None));
            Ok(seen)
        })
    }

    fn target(&self, app: &AppId, act: &Act) -> Result<Target, Fail> {
        autoreleasepool(|_| {
            if *act == Act::Open {
                return Ok(Target::default());
            }
            let o = self.enter(app)?;
            let s = snap(app, &o.ax, READ)?;
            Ok(self.find(&o, act, &s)?.1)
        })
    }

    fn act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail> {
        autoreleasepool(|_| if *act == Act::Open { self.start(app) } else { self.do_act(app, act, target, front_mode) })
    }

    fn release(&self, app: &AppId) {
        let Some(n) = self.notes().remove(&(app.pid, app.started)) else { return };
        n.ended.store(true, Relaxed);
        if let Some(flag) = n.woke.filter(|_| same_process(app.started, ax::started(app.pid))) {
            if let Some(a) = Ax::app(app.pid) {
                autoreleasepool(|_| a.set_flag(flag, false));
            }
        }
    }

    fn activate(&self, app: &AppId) -> Result<(), Fail> {
        autoreleasepool(|_| {
            if !same_process(app.started, ax::started(app.pid)) {
                return Err(Fail::LookAgain);
            }
            let front = || ax::front_pid() == Some(app.pid);
            if front() {
                return Ok(());
            }
            if granted().1 {
                if let Some(a) = Ax::app(app.pid) {
                    a.set_flag("AXFrontmost", true);
                }
            }
            if wait(Duration::from_secs(1), front) {
                return Ok(());
            }
            run("/usr/bin/open", &["-b", &app.id], PROGRAM).map_err(Fail::Other)?;
            if wait(Duration::from_secs(2), front) { Ok(()) } else { Err(Fail::Other(format!("{} did not come to the front", app.name))) }
        })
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
