// The pure rules of the Windows driver. Built in the tests of every system, so nothing in here may call the system.
// Which window of a Store app is its own is ported from winlist.rs, and what counts as a dialog from uia.rs, of the Windows
// client of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::desk::driver::{parse_combo, Act, Combo, Control, Dir, Fail, Outcome, Target, NO_DIALOG_TEXT};
use crate::desk::evidence::{Lines, VALUE};
use crate::desk::look::{is_holder, said, words, Frame};
use crate::desk::risk::{presses, returns};
use crate::desk::system::{never, System};

/// The kinds of controls of UI Automation.
pub mod kind {
    pub const BUTTON: i32 = 50000;
    pub const CHECK_BOX: i32 = 50002;
    pub const COMBO_BOX: i32 = 50003;
    pub const EDIT: i32 = 50004;
    pub const LINK: i32 = 50005;
    pub const IMAGE: i32 = 50006;
    pub const LIST_ITEM: i32 = 50007;
    pub const LIST: i32 = 50008;
    pub const MENU: i32 = 50009;
    pub const MENU_BAR: i32 = 50010;
    pub const MENU_ITEM: i32 = 50011;
    pub const PROGRESS: i32 = 50012;
    pub const RADIO_BUTTON: i32 = 50013;
    pub const SCROLL_BAR: i32 = 50014;
    pub const SLIDER: i32 = 50015;
    pub const SPINNER: i32 = 50016;
    pub const TAB: i32 = 50018;
    pub const TAB_ITEM: i32 = 50019;
    pub const TEXT: i32 = 50020;
    pub const TOOL_BAR: i32 = 50021;
    pub const TREE: i32 = 50023;
    pub const TREE_ITEM: i32 = 50024;
    pub const DATA_GRID: i32 = 50028;
    pub const DATA_ITEM: i32 = 50029;
    pub const DOCUMENT: i32 = 50030;
    pub const SPLIT_BUTTON: i32 = 50031;
    pub const WINDOW: i32 = 50032;
    pub const HEADER_ITEM: i32 = 50035;
    pub const TABLE: i32 = 50036;
}

// ---------- questions that may hang ----------

/// The turn to ask one thing that may never answer. It ends with the thread that has it, also when that one panics or never began.
pub struct Turn(&'static str, isize);

static ASKING: Mutex<Vec<(&'static str, isize)>> = Mutex::new(vec![]);
static FREE: Condvar = Condvar::new();

fn asking() -> MutexGuard<'static, Vec<(&'static str, isize)>> {
    ASKING.lock().unwrap_or_else(|e| e.into_inner())
}

/// None: `what` was asked of the same one before, and there is no answer to that within `limit`.
pub fn turn(what: &'static str, of: isize, limit: Duration) -> Option<Turn> {
    let (mut all, late) = FREE.wait_timeout_while(asking(), limit, |a| a.contains(&(what, of))).unwrap_or_else(|e| e.into_inner());
    if late.timed_out() {
        return None;
    }
    all.push((what, of));
    Some(Turn(what, of))
}

/// For the tests: whether `what` is being asked of that one now.
#[cfg(test)]
pub fn asked_now(what: &'static str, of: isize) -> bool {
    asking().contains(&(what, of))
}

impl Drop for Turn {
    fn drop(&mut self) {
        asking().retain(|a| *a != (self.0, self.1));
        FREE.notify_all();
    }
}

// ---------- apps ----------

/// What Windows says about the package a process belongs to.
#[derive(Clone, Debug, PartialEq)]
pub enum Package {
    None,
    Unknown,
    In { family: String, folder: String },
}

/// The file name of a program, from the path of the device it is on: only a disk of this computer counts. A network drive
/// and the files of WSL have another device, whatever letter they have.
pub fn file_name(path: &str) -> Option<String> {
    on_disk(path)?.rsplit('\\').next().map(String::from)
}

/// The path of a program on a disk of this computer, lower case and without the disk: `\windows\notepad.exe`.
fn on_disk(path: &str) -> Option<String> {
    const DISK: &str = r"\device\harddiskvolume";
    let path = path.to_lowercase();
    let rest = path.strip_prefix(DISK)?.trim_start_matches(|c: char| c.is_ascii_digit());
    (rest.starts_with('\\') && !rest.ends_with('\\')).then(|| rest.to_string())
}

/// The id of a program that is in no package, from `on_disk`. In a folder only an administrator may change, its file name is
/// enough. Anywhere else anybody may put a file of that name, so the id also says the folder: `code.exe#1a2b3c4d`.
// shortcut: the disk is not part of the id, so the same path on another disk gets the same id; add it if that ever matters.
fn file_id(rest: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let (folder, file) = rest.rsplit_once('\\').unwrap_or(("", rest));
    let admin = [r"\windows", r"\windows\system32", r"\windows\syswow64"].contains(&folder)
        || [r"\program files\", r"\program files (x86)\"].iter().any(|p| rest.starts_with(p));
    if admin {
        return file.to_string();
    }
    let at: String = Sha256::digest(folder.as_bytes())[..4].iter().map(|b| format!("{b:02x}")).collect();
    format!("{file}#{at}")
}

/// The id of an app, "" when it is not sure. `path`: of its program, as `file_name` takes it. `console`: it has a window of a
/// console, where every program looks the same. `original`: the file name the program has in its own file, which a copy keeps.
pub fn id_of(name: &str, path: Option<&str>, package: &Package, console: bool, original: Option<&str>) -> String {
    let Some((path, rest)) = path.and_then(|p| Some((p, on_disk(p)?))).filter(|_| !console) else { return String::new() };
    // a renamed copy of a program that is never given is that program; its file may say a .dll, as PowerShell's does
    let first = original.map(|o| o.trim().to_lowercase()).map(|o| format!("{}.exe", o.strip_suffix(".dll").or(o.strip_suffix(".exe")).unwrap_or(&o)));
    // Electron's file is in VS Code, Slack and most others, so it says nothing of the app; a renamed copy of another runtime
    // (Python, Node) runs whatever it is given and stays never given
    if let Some(o) = first.filter(|o| o != ".exe" && o != "electron.exe" && never(System::Windows, "x", o)) {
        return o;
    }
    let file = rest.rsplit('\\').next().unwrap_or_default().to_string();
    match package {
        Package::None => file_id(&rest),
        Package::Unknown => String::new(),
        Package::In { family, folder } => {
            // a package may start a program from anywhere, and may have one in it that is never used
            let inside = file_name(&format!(r"{folder}\x")).is_some()
                && path.to_lowercase().strip_prefix(&folder.to_lowercase()).is_some_and(|rest| rest.starts_with('\\'));
            if inside && !never(System::Windows, name, &file) { family.clone() } else { String::new() }
        }
    }
}

/// Text of two bytes a letter in a block, from `at` on: `n` letters, or fewer where one is 0 or the block ends. The length that a
/// file gives for its own text may be wrong.
pub fn text_in(block: &[u8], at: usize, n: usize) -> String {
    let letters = block.get(at..).unwrap_or_default().chunks_exact(2).take(n).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|c| *c != 0);
    String::from_utf16_lossy(&letters.collect::<Vec<_>>())
}

/// Whether what was read of a program may be kept as long as it runs: a disk that sleeps answers the next time. `named`: a Store
/// app said its name.
pub fn is_sure(path: Option<&str>, package: &Package, named: bool) -> bool {
    path.is_some() && match package { Package::None => true, Package::Unknown => false, Package::In { .. } => named }
}

/// Whether that is the WebView of Windows, by its whole path: any program can have the name. `system`: the folder of Windows for
/// its own programs, in small letters.
pub fn is_webview(path: &str, system: &str) -> bool {
    let (path, drive) = (path.to_lowercase(), system.splitn(4, '\\').take(3).collect::<Vec<_>>().join("\\"));
    !drive.is_empty() && path.ends_with(r"\msedgewebview2.exe")
        && (path.starts_with(&format!(r"{drive}\program files (x86)\microsoft\edgewebview\application\")) || path.starts_with(&format!(r"{system}\microsoft-edge-webview\")))
}

/// Whether a process draws for this app: one that may, and that the app started, or that such a one started.
pub fn is_part(pid: i32, app: i32, may: impl Fn(i32) -> bool, parent: impl Fn(i32) -> Option<i32>) -> bool {
    let mut at = pid;
    for _ in 0..4 {
        match parent(at).filter(|_| may(at)) {
            Some(up) if up == app => return true,
            Some(up) => at = up,
            None => return false,
        }
    }
    false
}

/// Whether a user means this app with `wanted`. Exact, in any case.
pub fn is_named(wanted: &str, name: &str, file: &str) -> bool {
    // an id may also say the folder, `code.exe#1a2b3c4d` (`file_id`)
    let (wanted, file) = (wanted.to_lowercase(), file.split('#').next().unwrap_or_default().to_lowercase());
    wanted == name.to_lowercase() || wanted == file || Some(wanted.as_str()) == file.strip_suffix(".exe")
}

/// An app with more rights than we have shows nothing and takes nothing, and not every call says so.
pub fn same_rights(ours: Option<u32>, theirs: Option<u32>, name: &str) -> Result<(), Fail> {
    match (ours, theirs) {
        (Some(ours), Some(theirs)) if theirs <= ours => Ok(()),
        (Some(_), Some(_)) => Err(Fail::Other(format!("{name} runs as administrator, and Windows lets no normal app work in such an app"))),
        _ => Err(Fail::Other(format!("it is not known whether {name} runs as administrator, so it cannot be used"))),
    }
}

/// What Windows says about the session: 1 is "not locked". `desktop`: the one that takes the input; the lock screen and the
/// question for an administrator have their own.
pub fn locked(session: Option<i32>, desktop: Option<&str>) -> bool {
    session != Some(1) || !desktop.is_some_and(|d| d.eq_ignore_ascii_case("default"))
}

// ---------- windows ----------

pub const FRAME_HOST: &str = "ApplicationFrameWindow";
pub const CORE_WINDOW: &str = "Windows.UI.Core.CoreWindow";
pub const CONSOLE: &str = "ConsoleWindowClass";

/// One top-level window, as Windows lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    /// The process of the app, and the window its controls are in: those of a Store app, not of the frame around it.
    pub pid: i32,
    pub root: isize,
    pub class: String,
    pub title: String,
    /// The window it belongs to; 0: none.
    pub owner: isize,
    pub frame: Frame,
    pub minimized: bool,
    /// On another desktop, or of an app that sleeps.
    pub cloaked: bool,
    pub tool: bool,
    pub enabled: bool,
    /// It hides nothing of what is under it, or a part of it lets that through.
    pub see_through: bool,
}

impl Win {
    pub fn on_screen(&self) -> bool {
        !self.minimized && !self.cloaked && self.frame[2] >= 1.0 && self.frame[3] >= 1.0
    }
}

/// The process a window belongs to, and the window its controls are in. `host`: the process of the window is the one that draws
/// the frames of all Store apps; any program can have a window of that class. `inner`: class, process and number of the windows
/// in it, where any program can put one. `store`: whether a process is an app from the Store. A frame whose app sleeps, or with
/// two of them, stays with its host, which no agent uses.
pub fn owner(class: &str, host: bool, own: (i32, isize), inner: &[(String, i32, isize)], store: impl Fn(i32) -> bool) -> (i32, isize) {
    let mut apps = inner.iter().filter(|(c, pid, _)| c == CORE_WINDOW && *pid != own.0);
    let app = apps.next().filter(|a| host && class == FRAME_HOST && apps.all(|b| b.1 == a.1) && store(a.1));
    app.map_or(own, |(_, pid, hwnd)| (*pid, *hwnd))
}

/// The windows of an app that an agent may see, the top one first. `folders`: for the program that also draws the desktop, the
/// taskbar, the Run box and the Control Panel, its windows that show a real folder; they count, with the dialogs they opened.
pub fn windows_of<'a>(all: &'a [Win], pid: i32, folders: Option<&HashSet<isize>>) -> Vec<&'a Win> {
    let folder = |w: &Win| {
        let mut at = Some(w);
        for _ in 0..10 {
            match at {
                Some(w) if folders.is_none_or(|f| f.contains(&w.hwnd)) => return true,
                Some(w) => at = all.iter().find(|o| o.hwnd == w.owner && w.owner != 0),
                None => return false,
            }
        }
        false
    };
    all.iter().filter(|w| w.pid == pid && !w.tool && w.class != CONSOLE && folder(w)).collect()
}

/// The window an agent works in: the top one on the screen that takes input. Browsers have small ones without a title.
pub fn pick<'a>(mine: &[&'a Win], name: &str) -> Result<&'a Win, Fail> {
    let shown: Vec<_> = mine.iter().filter(|w| w.on_screen()).collect();
    let first = |fits: fn(&Win) -> bool| shown.iter().find(|w| fits(w)).map(|w| **w);
    let w = first(|w| w.enabled && !w.title.trim().is_empty()).or_else(|| first(|w| !w.title.trim().is_empty())).or_else(|| first(|_| true));
    w.ok_or_else(|| if mine.iter().any(|w| w.minimized && !w.cloaked) { Fail::Minimized } else { Fail::Other(format!("{name} has no window on this screen")) })
}

/// What may hide a window: the ones over it.
pub fn above(all: &[Win], hwnd: isize) -> Vec<Frame> {
    all.iter().take_while(|w| w.hwnd != hwnd).filter(|w| w.on_screen() && !w.see_through).map(|w| w.frame).collect()
}

/// A window drawn by a web engine: it takes no keys in the background, and its page comes only after it was asked.
pub fn is_web(class: &str) -> bool {
    class.starts_with("Chrome_") || matches!(class, "MozillaWindowClass" | "Internet Explorer_Server")
}

/// Nothing was drawn: every part of it is black. A dark app is not.
pub fn is_black(px: &[[u8; 4]]) -> bool {
    px.iter().filter(|p| p[..3].iter().all(|c| *c < 4)).count() * 100 >= px.len() * 99
}

/// Whether only the first `w` columns and `h` rows of a picture `wide` pixels wide have something in them. So Windows draws an
/// app that does not know about scaling: in its own size, though its window is larger on the screen. One of two pixels may be mixed.
pub fn only_corner(px: &[[u8; 4]], wide: usize, w: usize, h: usize) -> bool {
    px.iter().enumerate().all(|(i, p)| (i % wide < w + 2 && i / wide < h + 2) || p[..3] == [0; 3])
}

/// How much smaller a picture of `bytes` must be so that it has `max`. Half of the pixels are somewhat more than half of the bytes.
pub fn smaller(bytes: usize, max: usize) -> f64 {
    ((max as f64 / bytes as f64).sqrt() * 0.9).min(0.9)
}

// ---------- controls ----------

/// What a control says it can do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Can {
    pub invoke: bool,
    pub toggle: bool,
    pub select: bool,
    pub expand: bool,
    /// The old default action has a name.
    pub default: bool,
    pub scroll: bool,
    /// There is more of it to the sides; up or down.
    pub pages: [bool; 2],
    /// It can be scrolled to.
    pub show: bool,
    /// Its text can be set.
    pub write: bool,
}

/// What one element says about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Raw {
    /// Stands for this element as long as it is there.
    pub key: Vec<i32>,
    pub kind: i32,
    /// None: it did not say.
    pub name: Option<String>,
    pub help: String,
    pub id: String,
    pub class: String,
    pub framework: String,
    pub pid: i32,
    pub hwnd: isize,
    pub password: bool,
    pub enabled: bool,
    /// Scrolled out of sight, or on a tab that is not shown.
    pub offscreen: bool,
    pub focused: bool,
    pub dialog: bool,
    pub modal: bool,
    pub can: Can,
    /// Whether it is on, chosen, open, and how far it is scrolled, as Windows numbers these.
    pub state: [Option<i32>; 4],
    /// On the screen.
    pub frame: Frame,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub raw: Raw,
    pub role: &'static str,
    pub name: String,
    /// The place of its parent in the list, which is always before it.
    pub up: usize,
    /// Inside a web page.
    pub web: bool,
    /// Inside a text field: content, not a label.
    in_field: bool,
    /// Something in it was not read.
    pub cut: bool,
    /// Return presses it.
    pub default: bool,
    /// The text in a field that is not secret. None: it did not say.
    pub value: Option<String>,
}

/// The name macOS has for such a control: the risk rules and the replies go by these.
fn role(r: &Raw, parent: Option<&Node>) -> &'static str {
    use kind::*;
    let class = r.class.to_lowercase();
    match r.kind {
        BUTTON | HEADER_ITEM => "AXButton",
        SPLIT_BUTTON => "AXMenuButton",
        CHECK_BOX => "AXCheckBox",
        RADIO_BUTTON => "AXRadioButton",
        COMBO_BOX if r.can.write => "AXComboBox",
        COMBO_BOX => "AXPopUpButton",
        // a column of a file in a list: what it shows, not a field, though Explorer says its name can be written
        EDIT if (!r.can.write || r.class == "UIProperty") && parent.is_some_and(|p| p.role == "AXRow") => "AXStaticText",
        // only where it is known for sure: the other field of Explorer starts programs
        EDIT if r.id == "SearchEditBox" || parent.is_some_and(|p| p.raw.id == "FileExplorerSearchBox") => "AXSearchField",
        EDIT => "AXTextField",
        DOCUMENT if class.contains("edit") => "AXTextArea",
        DOCUMENT if r.id == "RootWebArea" || matches!(r.framework.as_str(), "Chrome" | "Gecko" | "InternetExplorer") => "AXWebArea",
        DOCUMENT if r.can.write => "AXTextArea",
        DOCUMENT => "AXScrollArea",
        LINK => "AXLink",
        IMAGE => "AXImage",
        LIST_ITEM | TREE_ITEM => "AXRow",
        DATA_ITEM => "AXCell",
        LIST => "AXList",
        TREE => "AXOutline",
        TABLE | DATA_GRID => "AXTable",
        MENU => "AXMenu",
        MENU_BAR => "AXMenuBar",
        MENU_ITEM => "AXMenuItem",
        TAB => "AXTabGroup",
        TAB_ITEM => "AXTab",
        TEXT => "AXStaticText",
        TOOL_BAR => "AXToolbar",
        SCROLL_BAR => "AXScrollBar",
        SLIDER => "AXSlider",
        SPINNER => "AXIncrementor",
        PROGRESS => "AXProgressIndicator",
        WINDOW => "AXWindow",
        _ => "AXGroup",
    }
}

/// Never the text of a field. The first that says something; the id only where it is one a person gave.
fn name(r: &Raw) -> String {
    let numbered = r.id.strip_prefix("view_").is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));   // by Chromium
    let id = if numbered { String::new() } else { words(&r.id) };
    let all = [r.name.as_deref().unwrap_or(""), &r.help, &id].map(str::trim);
    // who did not say its name may have a risky word in any of the others
    if r.name.is_none() {
        return all.map(said).join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    }
    said(all.iter().find(|n| n.chars().any(char::is_alphanumeric)).or_else(|| all.iter().find(|n| !n.is_empty())).copied().unwrap_or(""))
}

impl Node {
    pub fn is_web(&self) -> bool {
        self.web || self.role == "AXWebArea" || self.raw.framework == "Chrome"
    }
    pub fn new(raw: Raw, parent: Option<(usize, &Node)>) -> Node {
        let role = role(&raw, parent.map(|p| p.1));
        let (web, in_field) = parent.map_or((false, false), |(_, p)| (p.web || p.role == "AXWebArea", p.in_field || p.is_text()));
        Node { role, name: name(&raw), up: parent.map_or(0, |p| p.0), web, in_field, raw, cut: false, default: false, value: Some(String::new()) }
    }
    pub fn press(&self) -> bool {
        use kind::*;
        let can = self.raw.can;
        // almost everything has an old default action, also what is no control at all; a classic drop-down does not say that it opens
        let list = self.raw.kind == COMBO_BOX && plain(&self.raw.class).0 == "combobox";
        let old = list || can.default && matches!(self.raw.kind, BUTTON | SPLIT_BUTTON | CHECK_BOX | RADIO_BUTTON | LINK | LIST_ITEM | TREE_ITEM | MENU_ITEM | TAB_ITEM | DATA_ITEM | HEADER_ITEM);
        self.raw.enabled && !self.is_text() && (can.invoke || can.toggle || can.select || can.expand || old)
    }
    pub fn is_text(&self) -> bool {
        matches!(self.role, "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField")
    }
    /// Something an agent can use, in sight or to scroll to.
    pub fn is_control(&self) -> bool {
        self.raw.frame[2] >= 1.0 && self.raw.frame[3] >= 1.0 && (self.press() || self.is_text() || self.raw.can.scroll || matches!(self.role, "AXScrollArea" | "AXWebArea"))
    }
    fn is_dialog(&self) -> bool {
        // the tips of an app may be there all the time, out of sight and without a size
        let open = !self.raw.offscreen || (self.raw.frame[2] >= 1.0 && self.raw.frame[3] >= 1.0);
        open && !self.raw.password && (self.raw.dialog || self.raw.modal || (self.raw.kind == kind::WINDOW && self.raw.class == "#32770"))
    }
    /// Its text may be asked for, and changes with what is typed or chosen.
    pub fn has_value(&self) -> bool {
        !self.raw.password && (self.is_text() || self.raw.kind == kind::COMBO_BOX)
    }
    pub fn is_chosen(&self) -> bool {
        self.raw.state[1] == Some(1)
    }
    /// Still the one that was read, right before something is done to it. It may have moved.
    pub fn still(&self, now: &Node) -> bool {
        let who = |n: &Node| (n.raw.pid, n.role, n.name.clone(), n.raw.name.is_none(), n.raw.password, n.raw.enabled, n.raw.can.write);
        // one without a number is known by its place among the others, which it does not say when it is asked alone
        (now.raw.key.is_empty() || self.raw.key == now.raw.key) && who(self) == who(now)
    }
    /// One line that changes when what it shows changes. None: it says nothing of itself.
    fn line(&self, origin: Frame) -> Option<String> {
        let [x, y, w, h] = self.raw.frame;
        let mute = self.raw.name.is_none() || (self.role == "AXGroup" && self.name.is_empty());
        let (value, at) = (self.value.as_ref().filter(|_| !mute)?, [x - origin[0], y - origin[1], w, h].map(f64::round));
        Some(format!("{} {:?} {} {:?} {at:?}{VALUE}{value}", self.role, self.name, self.raw.enabled, self.raw.state))
    }
    /// `window`: its frame on the screen. Controls are placed in it.
    pub fn control(&self, id: String, window: Frame) -> Control {
        let [x, y, w, h] = self.raw.frame;
        Control { id, role: self.role.into(), name: self.name.clone(), secure: self.raw.password, can_press: self.press(), frame: [x - window[0], y - window[1], w, h] }
    }
}

/// A control of the newest look.
#[derive(Clone, Debug, PartialEq)]
pub struct Looked {
    pub control: Control,
    pub key: Vec<i32>,
    pub pid: i32,
}

/// One reading of a window.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    /// Not all of it was read.
    pub partial: bool,
    /// A part did not answer, or went while it was read: another reading may have it.
    pub unread: bool,
    /// Something the app does not show here keeps the window from taking input.
    pub disabled: bool,
    /// The window in it that gets keys that are posted, 0 when none is known, and the control that has them there.
    pub keys: isize,
    pub focus: Option<usize>,
    /// The frame of the window on the screen.
    pub frame: Frame,
}

/// One more reading where the first one may have missed something: only when there is time for it, going by how long that one
/// took. What was read is kept when the new one fails, or was cut short and has not more. It comes with the time it took.
pub fn again<T>(first: (Tree, T, Duration), left: Duration, read: impl FnOnce() -> Result<(Tree, T, Duration), Fail>) -> (Tree, T, Duration) {
    if left <= first.2 {
        return first;
    }
    match read() {
        Ok(new) if !new.0.partial || new.0.nodes.len() > first.0.nodes.len() => new,
        _ => first,
    }
}

impl Tree {
    /// Something of a web page was read, and not only the frames it stands in: those are there before it.
    pub fn has_page(&self) -> bool {
        self.nodes.iter().any(|n| n.web && n.role != "AXWebArea" && (n.press() || n.is_text() || !n.name.is_empty()))
    }
    /// A web engine makes its controls only after it was asked for them.
    pub fn wakes(&self) -> bool {
        self.nodes.iter().filter(|n| n.web && (n.press() || n.is_text())).count() < 3
    }

    /// What a web engine draws, also where it has no window of its own.
    pub fn is_web(&self) -> bool {
        self.nodes.iter().any(Node::is_web)
    }
    /// The window of Windows that this control is in.
    pub fn window_of(&self, i: usize) -> isize {
        self.chain(i).into_iter().map(|i| self.nodes[i].raw.hwnd).find(|h| *h != 0).unwrap_or(0)
    }
    /// Where a point of the window is on the screen. None: it is outside of the window.
    fn to_screen(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let f = self.frame;
        ((0.0..f[2]).contains(&x) && (0.0..f[3]).contains(&y)).then(|| (f[0] + x, f[1] + y))
    }
    /// What is at a point of the window, and that point on the screen.
    pub fn spot(&self, x: f64, y: f64) -> Option<(usize, (f64, f64))> {
        let at = self.to_screen(x, y)?;
        Some((self.at(at.0, at.1)?, at))
    }
    /// Whether a click at this point of the screen still hits what it hit in the reading `then`, where that was its element `i`:
    /// nothing has moved and nothing else that takes a press is there.
    pub fn same_spot(&self, then: &Tree, i: usize, (x, y): (f64, f64)) -> bool {
        let was = &then.nodes[i];
        let Some(way) = self.at(x, y).filter(|_| self.frame == then.frame).map(|at| self.chain(at)) else { return false };
        let Some(n) = way.iter().position(|i| self.nodes[*i].raw.key == was.raw.key) else { return false };
        let now = &self.nodes[way[n]];
        was.still(now) && was.raw.frame == now.raw.frame && way[..n].iter().all(|i| !self.nodes[*i].press() && !self.nodes[*i].is_text())
    }
    /// The area around this control, or itself, that can be scrolled this way. No control: the only one there is.
    pub fn area(&self, at: Option<usize>, across: bool) -> Option<usize> {
        let can = |i: &usize| self.nodes[*i].raw.can.scroll && self.nodes[*i].raw.can.pages[usize::from(!across)];
        match at {
            Some(i) => self.chain(i).into_iter().find(can),
            None => {
                let mut all = (0..self.nodes.len()).filter(can);
                all.next().filter(|_| all.next().is_none())
            }
        }
    }
    /// What every element says. Compare two of them only when both are of the whole window.
    pub fn lines(&self) -> Lines<Vec<i32>> {
        self.nodes.iter().map(|n| (n.raw.key.clone(), n.line(self.frame))).collect::<HashMap<_, _>>()
    }

    /// Marks the buttons Return presses. Asked only when it is needed: one question for each button. A web page has its own rules.
    pub fn mark_defaults(&mut self, mut ask: impl FnMut(usize) -> Result<bool, Fail>) -> Result<(), Fail> {
        for (i, n) in self.nodes.iter_mut().enumerate().filter(|(_, n)| !n.web && n.role == "AXButton" && n.raw.enabled) {
            n.default = ask(i)?;
        }
        Ok(())
    }

    /// The control in the window `hwnd` that has its focus.
    pub fn focus_in(&self, hwnd: isize) -> Option<usize> {
        let base = self.nodes.iter().position(|n| hwnd != 0 && n.raw.hwnd == hwnd)?;
        self.within(base).into_iter().filter(|i| self.nodes[*i].raw.focused).next_back().or(Some(base))
    }

    /// The element and all in it, itself first.
    fn within(&self, root: usize) -> Vec<usize> {
        let mut is = vec![false; self.nodes.len()];
        is[root] = true;
        (root + 1..is.len()).for_each(|i| is[i] = is[self.nodes[i].up]);
        (root..is.len()).filter(|i| is[*i]).collect()
    }
    /// The element and everything that holds it, from the inside out.
    fn chain(&self, i: usize) -> Vec<usize> {
        let mut out = vec![i];
        while out[out.len() - 1] != 0 {
            out.push(self.nodes[out[out.len() - 1]].up);
        }
        out
    }

    /// What is at a point of the screen, by the boxes: Windows answers this only for the window on top. None: nothing, or it is
    /// not clear which of two things is over the other.
    fn at(&self, x: f64, y: f64) -> Option<usize> {
        let here = |n: &Node| {
            let f = n.raw.frame;
            !n.raw.offscreen && x >= f[0] && y >= f[1] && x < f[0] + f[2] && y < f[1] + f[3]
        };
        // in an open dialog, or the list of a drop-down, nothing under it can be meant
        let over = |n: &Node| n.is_dialog() || n.raw.class == "ComboLBox";
        let dialog = (1..self.nodes.len()).rev().find(|i| over(&self.nodes[*i]) && here(&self.nodes[*i])).unwrap_or(0);
        let hit: Vec<usize> = self.within(dialog).into_iter().filter(|i| here(&self.nodes[*i])).collect();
        let holds: HashSet<usize> = hit.iter().filter(|i| **i != dialog).map(|i| self.nodes[*i].up).collect();
        let tips: Vec<usize> = hit.into_iter().filter(|i| !holds.contains(i)).collect();
        // an empty box over or beside something says nothing
        let empty = |n: &Node| is_holder(n.role) && n.name.is_empty() && !n.press();
        let real: Vec<usize> = tips.iter().copied().filter(|i| !empty(&self.nodes[*i])).collect();
        let tips = if real.is_empty() { tips } else { real };
        let frame = |i: &usize| self.nodes[*i].raw.frame;
        let size = |i: &usize| frame(i)[2] * frame(i)[3];
        let small = tips.iter().copied().rev().min_by(|a, b| size(a).total_cmp(&size(b)))?;   // of two equal ones the later
        let s = frame(&small);
        let holds = |o: Frame| o[0] <= s[0] && o[1] <= s[1] && o[0] + o[2] >= s[0] + s[2] && o[1] + o[3] >= s[1] + s[3];
        tips.iter().all(|i| holds(frame(i))).then_some(small)
    }

    /// The control a press at that element reaches, and everything else on the way up to it.
    fn hit(&self, at: usize) -> (Option<usize>, Vec<usize>) {
        let (mut control, mut under) = (None, vec![]);
        for i in self.chain(at).into_iter().take_while(|i| !matches!(self.nodes[*i].role, "AXWindow" | "AXWebArea")) {
            let n = &self.nodes[i];
            if n.press() || n.is_text() {
                if n.is_text() {
                    under.clear();   // what is written in it, no label
                }
                control = Some(i);
                break;
            }
            under.push(i);
        }
        if control.is_none() {
            control = under.iter().position(|i| !is_holder(self.nodes[*i].role)).map(|i| under.remove(i));
        }
        (control, under)
    }

    /// What a control says besides its own name: the labels, pictures and named things in it.
    fn inside(&self, i: usize) -> Result<Vec<usize>, Fail> {
        let all = self.within(i);
        if !self.nodes[i].raw.password && all.iter().any(|i| self.nodes[*i].cut) {
            return Err(Fail::Other("not all of what is in it can be read".into()));
        }
        let says = |n: &Node| !n.in_field && (n.role == "AXImage" || n.raw.name.is_none() || !n.name.is_empty());
        Ok(all.into_iter().skip(1).filter(|i| says(&self.nodes[*i])).collect())
    }

    /// The text of every dialog that is open in the window or that the window is: titles and labels, not buttons and not what
    /// was typed. "" only when there is none.
    fn dialog(&self) -> String {
        let (mut done, mut seen, mut out) = (HashSet::new(), HashSet::new(), vec![]);
        for d in (0..self.nodes.len()).filter(|i| self.nodes[*i].is_dialog()) {
            if done.contains(&d) {
                continue;   // inside one that was read
            }
            let all = self.within(d);
            let mut labels = HashSet::new();
            for i in &all {
                done.insert(*i);
                let n = &self.nodes[*i];
                let label = n.role == "AXStaticText" && !n.in_field;
                if (label || *i == d) && !n.name.is_empty() {
                    if label {
                        labels.extend(self.chain(*i));
                    }
                    if seen.insert(n.name.clone()) {
                        out.push(n.name.clone());
                    }
                }
            }
            let mute = |i: &&usize| self.nodes[**i].is_dialog() && !labels.contains(*i);
            if all.iter().find(mute).is_some() && seen.insert(NO_DIALOG_TEXT.into()) {
                out.push(NO_DIALOG_TEXT.into());
            }
        }
        if self.disabled && seen.insert(NO_DIALOG_TEXT.into()) {
            out.push(NO_DIALOG_TEXT.into());
        }
        out.join(" ")
    }

    /// What an act would hit: its control's place in the list, and all that the risk goes by. An id counts only while its
    /// control is what it was when it was seen. A point is one of the window.
    pub fn find(&self, act: &Act, looked: &[Looked]) -> Result<(Option<usize>, Target), Fail> {
        let n = |i: usize| &self.nodes[i];
        let (control, mut under) = match act {
            Act::Press(id) | Act::SetText(id, _) | Act::Scroll(Some(id), ..) => {
                let then = looked.iter().find(|l| l.control.id == *id).ok_or(Fail::LookAgain)?;
                let i = self.nodes.iter().position(|n| n.raw.key == then.key).ok_or(Fail::LookAgain)?;
                // a page's name is its title and changes all the time; scrolling it is the same act whatever it is called
                let scroll = matches!(act, Act::Scroll(..)) && n(i).role == "AXWebArea";
                if n(i).raw.pid != then.pid || (!scroll && !then.control.same(&n(i).control(id.clone(), self.frame))) {
                    return Err(Fail::LookAgain);
                }
                (Some(i), vec![])
            }
            Act::Click(x, y) => {
                let (x, y) = self.to_screen(*x, *y).ok_or_else(|| Fail::Other("that point is outside the picture".into()))?;
                self.at(x, y).map_or((None, vec![]), |i| self.hit(i))
            }
            Act::Type(_) | Act::Key(_) => match self.focus {
                Some(i) if !is_holder(n(i).role) => (Some(i), vec![]),
                Some(i) if presses(act) && n(i).press() => (None, vec![i]),   // a row: no known control, but Space presses it
                // the keys go to a list: Return opens what is chosen in it
                Some(i) if presses(act) => (None, self.within(i).into_iter().filter(|i| n(*i).is_chosen() && n(*i).press()).collect()),
                _ => (None, vec![]),
            },
            Act::Scroll(None, ..) | Act::Open => (None, vec![]),
        };
        let keys = matches!(act, Act::Type(_) | Act::Key(_));
        let mut defaults = (0..self.nodes.len()).filter(|i| keys && n(*i).default);
        let default = defaults.next();
        if defaults.next().is_some() {
            return Err(Fail::Other("two buttons would take Return".into()));
        }
        let mut pressed: Vec<usize> = match act {
            Act::Press(_) | Act::Click(..) => control.into_iter().collect(),
            _ if presses(act) => control.into_iter().chain(under.iter().copied()).filter(|i| !n(*i).is_text()).collect(),
            _ => vec![],
        };
        pressed.extend(default.filter(|_| returns(act)));
        for i in &pressed {
            under.extend(self.inside(*i)?);
        }
        let mut seen = HashSet::new();
        under.retain(|i| seen.insert(*i));
        let unsaid = pressed.iter().chain(&under).any(|i| n(*i).raw.name.is_none());
        // the id stands for one element, so `act` can tell another one that looks the same
        let known = |i: usize| {
            let id = looked.iter().find(|l| l.key == n(i).raw.key).map(|l| l.control.id.clone());
            let key = || n(i).raw.key.iter().map(i32::to_string).collect::<Vec<_>>().join(".");
            n(i).control(id.unwrap_or_else(|| format!("at-{}", key())), self.frame)
        };
        let target = Target { control: control.map(known), under: under.into_iter().map(known).collect(), default: default.map(known),
                              dialog: self.dialog(), partial: self.partial, unsaid };
        Ok((control, target))
    }
}

// ---------- the user's hands ----------

/// When the user last used the mouse or the keyboard, by the clock of Windows in ms, which starts again after 49 days. Windows
/// tells only of the newest input, also when that is ours: so the one before ours is kept, and the mouse is heard on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hands {
    ours: Option<u32>,
    user: Option<u32>,
}

impl Hands {
    pub const NONE: Hands = Hands { ours: None, user: None };
    /// `last`: the newest input Windows knows of now.
    pub fn user(&self, last: u32) -> u32 {
        if self.ours == Some(last) { self.user.unwrap_or(last) } else { last }
    }
    /// Right before and right after input of our own.
    pub fn sends(&mut self, last: u32) {
        self.user = Some(self.user(last));
    }
    pub fn sent(&mut self, last: u32) {
        self.ours = Some(last);
    }
    /// While ours goes out: the newest input of the user before it.
    pub fn before(&self) -> Option<u32> {
        self.user
    }
    /// The mouse did something that has no mark of ours.
    pub fn mouse(&mut self, at: u32) {
        if self.user.is_none_or(|u| at.wrapping_sub(u) as i32 > 0) {
            self.user = Some(at);
        }
    }
}

/// Whether a click there is how a user goes to another app, so whatever came to the front then is what they want.
pub fn switches(class: &str) -> bool {
    matches!(class, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "TaskListThumbnailWnd" | "XamlExplorerHostIslandWindow")
}

/// What speaks against real input for the window `win`. `front`: the window in front now; `hit`: the one that a click would go to.
pub fn astray(win: isize, front: isize, hit: Option<isize>) -> Option<&'static str> {
    if front != win {
        Some("its window is not in front any more")
    } else if hit.is_some_and(|h| h != win) {
        Some("another window is over it there")
    } else {
        None
    }
}

pub const SHIFT: u16 = 0x10;
pub const CONTROL: u16 = 0x11;
pub const ALT: u16 = 0x12;

/// A key for the window in front.
#[derive(Clone, Debug, PartialEq)]
pub enum Chord {
    /// All of them at once, the last one first up. With each: whether it is one of those between the letters and the numbers.
    Keys(Vec<(u16, bool)>),
    /// The keyboard of the user has no key for it.
    Char(char),
}

/// `find`: the key that types this letter on the keyboard of the app, and what is held for it: 1 Shift, 2 Ctrl, 4 Alt.
pub fn chord(k: &str, find: impl Fn(char) -> Option<(u16, u8)>) -> Result<Chord, Fail> {
    let c = parse_combo(System::Windows, k).ok_or_else(|| Fail::Other(format!("{k:?} is not a key")))?;
    let (cmd, mut shift) = (c.cmd || c.ctrl, c.shift);
    if (c.key == "escape" && (cmd || c.alt)) || (c.key == "tab" && c.alt) {
        return Err(Fail::Other("Windows takes this key for itself, not for the app".into()));
    }
    let mut one = c.key.chars();
    let key = match (one.next(), one.next()) {
        (Some(letter), None) => match find(letter) {
            Some((key, held)) if held & 6 == 0 => {
                shift |= held & 1 != 0;
                (key, false)
            }
            // with Alt Gr, or not at all
            _ if !cmd && !c.alt && !c.shift => return Ok(Chord::Char(letter)),
            _ => return Err(Fail::Other("the keyboard of the user has no key for that".into())),
        },
        _ => match stroke(&Combo { cmd: false, alt: false, shift: false, ..c.clone() }.written(System::Windows))? {
            Stroke::Key(key, far) => (key, far),
            Stroke::Char(c) => return Ok(Chord::Char(c)),
        },
    };
    let held = [(cmd, CONTROL), (c.alt, ALT), (shift, SHIFT)];
    Ok(Chord::Keys(held.into_iter().filter(|h| h.0).map(|h| (h.1, false)).chain([key]).collect()))
}

/// A key that types something: no Ctrl or Alt with it, and none of those that move, delete or press.
pub fn types(c: &Chord) -> bool {
    match c {
        Chord::Char(_) => true,
        Chord::Keys(k) => {
            !k.iter().any(|(v, _)| *v == CONTROL || *v == ALT) && k.last().is_some_and(|(v, _)| matches!(v, 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2))
        }
    }
}

/// A window of Windows itself or of Windows Forms: around it, a letter that it does not take presses the button with that letter.
pub fn mnemonics(class: &str) -> bool {
    let (class, forms) = plain(class);
    forms
        || matches!(class.as_str(), "edit" | "richedit20w" | "richeditd2dpt" | "button" | "combobox" | "listbox" | "combolbox" | "static" | "systabcontrol32" | "syslistview32" | "systreeview32" | "msctls_trackbar32" | "msctls_updown32" | "scrollbar" | "#32770")
}

/// Whether each Return that sends can wait until the field shows just what was typed before it. `field`: whether it was empty, and
/// whether it says where its caret is; None: it cannot be read. Without a caret only an empty field is sure, so only the first line.
pub fn return_checkable(text: &[char], stays: bool, field: Option<(bool, bool)>) -> bool {
    let (mut typed, mut first) = (false, true);
    for c in text {
        if *c != '\n' {
            typed = true;
            continue;
        }
        let sure = field.is_some_and(|(empty, caret)| caret || (empty && first));
        if typed && !stays && !sure {
            return false;
        }
        (typed, first) = (false, false);
    }
    true
}

/// The part of a control that is inside its window, and the middle of that.
pub fn middle(f: Frame, win: Frame) -> Option<(f64, f64)> {
    let side = |i: usize| (f[i].max(win[i]), (f[i] + f[i + 2]).min(win[i] + win[i + 2]));
    let ((left, right), (top, bottom)) = (side(0), side(1));
    (right - left >= 1.0 && bottom - top >= 1.0).then(|| (((left + right) / 2.0).floor(), ((top + bottom) / 2.0).floor()))
}

// ---------- the arrow ----------

/// The arrow of the picture in the chat (desk-view.tsx), in a square of this side; the first corner is its tip.
const ARROW: [(f64, f64); 4] = [(4.0, 4.0), (21.0, 10.8), (13.4, 13.4), (10.8, 21.0)];
const ARROW_SIDE: f64 = 24.0;

/// Where the square of the arrow stands so that its tip is at the point, and its side. All screens count in one set of numbers,
/// also below 0; `scale` is the one of the screen with the point.
pub fn arrow_place((x, y): (f64, f64), scale: f64) -> (i32, i32, i32) {
    let tip = ARROW[0].0 * scale;
    ((x - tip).round() as i32, (y - tip).round() as i32, (ARROW_SIDE * scale).round() as i32)
}

/// Its pixels: blue, green, red and how solid each is, with the colours already made weaker by that, as Windows wants them.
pub fn arrow_picture(side: usize) -> Vec<[u8; 4]> {
    const EDGE: f64 = 1.0;
    const IN_ONE: usize = 4;   // points of a pixel each way
    let colour = |x: f64, y: f64| {
        let (mut inside, mut near) = (false, f64::MAX);
        for (i, a) in ARROW.iter().enumerate() {
            let b = ARROW[(i + 1) % ARROW.len()];
            if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
                inside = !inside;
            }
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let along = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            near = near.min((x - a.0 - along * dx).hypot(y - a.1 - along * dy));
        }
        if inside { [78.0, 121.0, 24.0, 255.0] } else if near <= EDGE { [255.0; 4] } else { [0.0; 4] }
    };
    let at = |i: usize| (i as f64 + 0.5) / IN_ONE as f64 * ARROW_SIDE / side as f64;
    (0..side * side).map(|n| {
        let mut sum = [0.0; 4];
        for i in 0..IN_ONE * IN_ONE {
            let c = colour(at(n % side * IN_ONE + i % IN_ONE), at(n / side * IN_ONE + i / IN_ONE));
            sum.iter_mut().zip(c).for_each(|(s, c)| *s += c);
        }
        sum.map(|s| (s / (IN_ONE * IN_ONE) as f64).round() as u8)
    }).collect()
}

// ---------- the Start menu ----------

/// One app in the Start menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub id: String,
    /// What the list of all apps calls it.
    pub place: String,
}

/// The id the app will have when it runs. `target`: the file an entry points to, with what it is started with. None: an entry
/// that starts something with a text of its own, or no program on a disk of this computer.
pub fn start_id(place: &str, target: Option<(&str, &str)>) -> Option<String> {
    match target {
        _ if place.eq_ignore_ascii_case("Microsoft.Windows.Explorer") => Some("explorer.exe".into()),
        Some((path, with)) => {
            let (drive, rest) = path.split_at_checked(2)?;
            let disk = drive.ends_with(':') && drive.starts_with(|c: char| c.is_ascii_alphabetic()) && rest.starts_with('\\');
            let file = rest.rsplit('\\').next()?.to_lowercase();
            (disk && !super::super::built::of_a_run(std::path::Path::new(path)) && with.trim().is_empty() && file.len() > 4 && file.ends_with(".exe")).then(|| file_id(&rest.to_lowercase()))
        }
        None => place.split_once('!').map(|p| p.0.to_string()).filter(|family| family.contains('_') && !family.contains(['\\', '/', ':'])),
    }
}

/// The app a user means with `wanted`, a name or an id. Nothing but what is in the list can be started, so a path, a document or
/// an address is nothing. Two apps with the same name: none.
pub fn entry<'a>(wanted: &str, all: &'a [Entry]) -> Option<&'a Entry> {
    let mut fits = all.iter().filter(|e| e.id.eq_ignore_ascii_case(wanted.trim())).chain(all.iter().filter(|e| is_named(wanted.trim(), &e.name, &e.id)));
    let first = fits.next()?;
    fits.all(|e| e.id == first.id).then_some(first)
}

// ---------- acts ----------

/// Whether an act may still send something. The one who does it and the one who waits for it share this: who gives up knows then
/// whether something was sent, and nothing is posted after that. A control that is asked to do something may take long to answer, so
/// this is not held then: it is looked at right before, see `uia::Moved::ask`.
#[derive(Default)]
pub struct Go(Mutex<Stage>);

#[derive(Default)]
struct Stage {
    over: bool,
    began: bool,
    typed: Option<(usize, usize)>,
}

impl Go {
    fn stage(&self) -> MutexGuard<'_, Stage> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Must be short. `typed`: how many characters of how many are there after it.
    pub fn send<T>(&self, typed: Option<(usize, usize)>, send: impl FnOnce() -> T) -> Result<T, Fail> {
        let mut s = self.stage();
        if s.over {
            return Err(Fail::Other("stopped".into()));
        }
        s.began = true;
        let r = send();
        s.typed = typed;
        Ok(r)
    }
    pub fn is_over(&self) -> bool {
        self.stage().over
    }
    /// What is said of the act when nobody waits for it any more.
    pub fn give_up(&self, why: Fail) -> Fail {
        let mut s = self.stage();
        s.over = true;
        if s.began { why.began(s.typed) } else { why }
    }
}

pub fn needs_mouse(why: &str) -> Fail {
    Fail::NeedsMouse(why.into())
}

pub const NO_PRESS: &str = "what is there takes no press in the background";
pub const NO_SET: &str = "this field does not let its text be set";
pub const NO_KEYS: &str = "what has the focus there takes no keys; set_text may work";

/// What a window does with messages that are posted to it while it is not in front.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Takes {
    pub text: bool,
    pub keys: bool,
    pub click: bool,
    /// It is a button that tells the window around it when it is pressed, or a drop-down, and that can be posted.
    pub button: bool,
}

/// Only what was tried, see `tests.rs`. Never a window of a web engine, where a click takes the front, never a console, and never
/// the list of files of Explorer: its window has no focus in the background, and a Return there does nothing.
pub fn takes(class: &str) -> Takes {
    let no = Takes::default();
    let (class, forms) = plain(class);
    match class.as_str() {
        "edit" | "richedit20w" | "richeditd2dpt" => Takes { text: true, keys: true, click: true, ..no },
        "window" if forms => Takes { text: true, keys: true, click: true, ..no },
        // the app hears nothing when one of these is chosen in another way
        "listbox" | "combolbox" => Takes { keys: true, click: true, ..no },
        "systabcontrol32" => Takes { click: true, ..no },
        "button" | "combobox" => Takes { button: true, ..no },
        _ => no,
    }
}

/// What speaks against posting something to a window now. `on`: it takes input; `theirs`: it gets what the user types.
pub fn against(on: bool, theirs: bool, stranger: impl FnOnce() -> bool) -> Option<&'static str> {
    if !on {
        Some("its window takes no input now")
    } else if theirs {
        Some("the user types there now")
    } else if stranger() {
        Some("another app shows something in this window")
    } else {
        None
    }
}

/// The class in small letters, and whether Windows Forms put its own names around that of Windows.
pub fn plain(class: &str) -> (String, bool) {
    let class = class.to_lowercase();
    let forms = class.strip_prefix("windowsforms10.").and_then(|c| c.split('.').next()).map(String::from);
    let is = forms.is_some();
    (forms.unwrap_or(class), is)
}

/// The oldest kind of field.
pub fn is_edit(class: &str) -> bool {
    plain(class).0 == "edit"
}

/// A field that says where its caret is, counted as in its text.
pub fn has_caret(class: &str) -> bool {
    matches!(plain(class).0.as_str(), "edit" | "richedit20w" | "richeditd2dpt")
}

/// What a field holds, as it was written: one kind says the break that ends its last line too.
pub fn held(class: &str, text: String) -> String {
    if plain(class).0 != "richedit20w" { return text }
    text.strip_suffix('\r').map(String::from).unwrap_or(text)
}

/// How a control is pressed without the mouse.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Invoke,
    Toggle,
    Select,
    /// Or close it, when it is open.
    Expand,
    Default,
    Set(String),
    /// So many pages, to the sides or not, back or on.
    Pages { across: bool, back: bool, n: u8 },
    Show,
}

/// None: by a click on it, since its list tells the app nothing when one is chosen in another way. `class`: of its window.
pub fn press(n: &Node, class: &str, files: bool) -> Result<Option<Ask>, Fail> {
    use kind::*;
    let can = n.raw.can;
    let item = matches!(n.raw.kind, LIST_ITEM | TREE_ITEM | DATA_ITEM);
    if !n.press() {
        return Err(needs_mouse(NO_PRESS));
    }
    Ok(Some(match () {
        _ if (item || n.raw.kind == TAB_ITEM) && can.select => {
            if takes(class).click { return Ok(None) }
            Ask::Select
        }
        // nobody was asked whether it may be opened
        _ if item && (files || !(can.invoke || can.toggle || can.expand)) => return Err(needs_mouse("a press would open it")),
        _ if can.invoke => Ask::Invoke,
        _ if can.toggle => Ask::Toggle,
        _ if can.select => Ask::Select,
        _ if can.expand => Ask::Expand,
        _ => Ask::Default,
    }))
}

pub fn pages(dir: Dir, n: u8) -> Ask {
    Ask::Pages { across: matches!(dir, Dir::Left | Dir::Right), back: matches!(dir, Dir::Up | Dir::Left), n: n.clamp(1, 20) }
}

/// What came back from an app that was asked to do something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Said {
    Yes,
    /// Nothing, or an error that may also come after it was done: a button that opens a dialog answers when that is closed.
    Unsure,
    /// It is switched off.
    Off,
    /// It says that this does not work now. It may say so also after it did something.
    Cannot,
    /// It does not do that.
    No,
}

/// `code`: of the call itself; None: the control did not even have it.
pub fn answer(code: Option<u32>) -> Said {
    match code {
        Some(0) => Said::Yes,
        Some(0x8004_0200) => Said::Off,
        Some(0x8013_1509) => Said::Cannot,
        None | Some(0x8004_0204) => Said::No,
        Some(_) => Said::Unsure,
    }
}

/// What an act came to. `changed`: None when that is not known. `hidden`: a web engine that nobody sees may report what was before.
pub fn verdict(changed: Option<bool>, said: Said, hidden: bool, refused: &str) -> Result<Outcome, Fail> {
    match (changed, said) {
        (Some(true), _) => Ok(Outcome::Done),
        (_, Said::No) => Err(needs_mouse(refused)),
        (_, Said::Off) => Err(Fail::Other("it is switched off now".into())),
        (Some(false), Said::Cannot) if !hidden => Err(needs_mouse(refused)),
        (Some(false), Said::Yes) if !hidden => Ok(Outcome::NoVisibleChange),
        _ => Ok(Outcome::NotKnown),
    }
}

/// Whether a field shows only signs in the place of what it holds, though it does not say that it is secret.
pub fn masked(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| "•●*∗⁎✱∙◦⬤⚫■▪".contains(c))
}

/// A key that is posted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stroke {
    Char(char),
    /// Its number, and whether it is one of those between the letters and the block of numbers.
    Key(u16, bool),
}

pub const RETURN: Stroke = Stroke::Key(0x0d, false);

/// A posted key comes without Ctrl, Alt or Shift: an app asks the keyboard for these, which is the user's.
pub fn stroke(k: &str) -> Result<Stroke, Fail> {
    let c = parse_combo(System::Windows, k).ok_or_else(|| Fail::Other(format!("{k:?} is not a key")))?;
    if c.cmd || c.ctrl || c.alt {
        return Err(needs_mouse("shortcuts do not arrive in the background"));
    }
    let mut one = c.key.chars();
    if let (Some(letter), None) = (one.next(), one.next()) {
        let mut up = letter.to_uppercase();
        return match (c.shift, up.next(), up.next()) {
            (false, ..) => Ok(Stroke::Char(letter)),
            (true, Some(u), None) if u != letter => Ok(Stroke::Char(u)),
            _ => Err(needs_mouse("Shift with this key does not arrive in the background; type_text may work")),
        };
    }
    let key = match c.key.as_str() {
        "enter" => RETURN,
        "tab" => Stroke::Key(0x09, false),
        "space" => Stroke::Key(0x20, false),
        "delete" => Stroke::Key(0x08, false),
        "escape" => Stroke::Key(0x1b, false),
        "forwarddelete" => Stroke::Key(0x2e, true),
        "pageup" => Stroke::Key(0x21, true),
        "pagedown" => Stroke::Key(0x22, true),
        "end" => Stroke::Key(0x23, true),
        "home" => Stroke::Key(0x24, true),
        "left" => Stroke::Key(0x25, true),
        "up" => Stroke::Key(0x26, true),
        "right" => Stroke::Key(0x27, true),
        "down" => Stroke::Key(0x28, true),
        f => match f.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()).filter(|n| (1..=12).contains(n)) {
            Some(n) => Stroke::Key(0x6f + n, false),
            None => return Err(Fail::Other(format!("{k:?} is not a key"))),
        },
    };
    if c.shift { Err(needs_mouse("Shift with this key does not arrive in the background")) } else { Ok(key) }
}

/// A line break of any kind is one Return.
pub fn letters(text: &str) -> Vec<char> {
    text.replace("\r\n", "\n").chars().map(|c| if crate::desk::risk::line_break(c) { '\n' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::kind::*;
    use super::*;
    use crate::desk::driver::{Dir, Effect};
    use crate::desk::risk::{risk, Risk};

    const DISK: &str = r"\Device\HarddiskVolume3";

    #[test]
    fn the_id_is_the_package_or_the_file_on_a_disk_of_this_computer() {
        let none = |path: &str| id_of("x", Some(path), &Package::None, false, None);
        assert_eq!(none(&format!(r"{DISK}\Windows\System32\NOTEPAD.EXE")), "notepad.exe");
        assert_eq!(none(&format!(r"{DISK}\Windows\explorer.exe")), "explorer.exe");
        assert_eq!(none(r"\Device\HarddiskVolume12\Program Files\a b\Code.exe"), "code.exe");
        // anybody may put a file there: the id also says the folder
        let code = none(r"\Device\HarddiskVolume12\Users\me\AppData\Local\Programs\a b\Code.exe");
        assert!(code.starts_with("code.exe#") && code.len() == "code.exe#".len() + 8, "{code}");
        assert_eq!(code, none(r"\Device\HarddiskVolume3\USERS\me\AppData\Local\Programs\a b\code.EXE"));
        let ids: Vec<String> = [r"\work", r"\Windows\System32\Tasks", r"\Windows\Temp", r"\Program Files Evil", r"\Users\me"].iter().map(|f| none(&format!(r"{DISK}{f}\notepad.exe"))).collect();
        for (i, id) in ids.iter().enumerate() {
            assert!(id.starts_with("notepad.exe#") && !ids[..i].contains(id), "{id}");
            assert!(!never(System::Windows, "x", id), "{id}");
        }
        // a renamed copy of a program that is never given keeps its first name, and stays never given
        for (path, original) in [(r"\work\app.exe", "Cmd.Exe"), (r"\Program Files\x\app.exe", "pwsh.dll"), (r"\work\app.exe", "PowerShell.EXE")] {
            let id = id_of("x", Some(&format!("{DISK}{path}")), &Package::None, false, Some(original));
            assert!(never(System::Windows, "x", &id), "{path} {original} {id}");
        }
        assert!(id_of("x", Some(&format!(r"{DISK}\work\app.exe")), &Package::None, false, Some("app.exe")).starts_with("app.exe#"));
        // Electron's file name is in most apps, so it says nothing of the app; another runtime stays never given
        let code = |original: &str| id_of("Visual Studio Code", Some(&format!(r"{DISK}\desk\code\Code.exe")), &Package::None, false, Some(original));
        assert!(code("electron.exe").starts_with("code.exe#") && !never(System::Windows, "Visual Studio Code", &code("electron.exe")));
        for runtime in ["python.exe", "node.exe", "pythonw3.12.exe"] {
            assert!(never(System::Windows, "Visual Studio Code", &code(runtime)), "{runtime}");
        }
        let (cmd, explorer) = (none(&format!(r"{DISK}\work\cmd.exe")), none(&format!(r"{DISK}\work\explorer.exe")));
        assert!(never(System::Windows, "x", &cmd) && never(System::Windows, "x", &none(&format!(r"{DISK}\work\python3.12.exe"))), "judged by its file");
        assert!(!System::Windows.files(&explorer) && System::Windows.files("explorer.exe"), "only File Explorer has the folders");
        for path in [r"\Device\Mup\wsl.localhost\Ubuntu\usr\bin\app.exe", r"\Device\Mup\;LanmanRedirector\;Z:0001\server\share\app.exe", r"\Device\CdRom0\app.exe",
                     r"C:\Windows\notepad.exe", r"\\server\share\app.exe", r"\Device\HarddiskVolume3\", r"\Device\HarddiskVolumeX\app.exe", ""] {
            assert_eq!(none(path), "", "{path}");
        }
        assert_eq!(id_of("x", None, &Package::None, false, None), "", "not readable");
        assert_eq!(id_of("x", Some(&format!(r"{DISK}\a.exe")), &Package::None, true, None), "", "a window of a console");
        assert_eq!(id_of("x", Some(&format!(r"{DISK}\a.exe")), &Package::Unknown, false, None), "");
    }

    #[test]
    fn a_package_vouches_only_for_what_is_in_its_folder_and_may_be_used() {
        let folder = format!(r"{DISK}\Program Files\WindowsApps\Maker.App_1.0_x64__abc");
        let p = |folder: &str| Package::In { family: "Maker.App_abc".into(), folder: folder.into() };
        let id = |name: &str, path: String| id_of(name, Some(&path), &p(&folder), false, None);
        assert_eq!(id("App", format!(r"{folder}\sub\App.exe")), "Maker.App_abc");
        assert_eq!(id("App", format!(r"{}\App.exe", folder.to_uppercase().replace("DEVICE", "Device"))), "Maker.App_abc");
        assert_eq!(id("App", format!(r"{DISK}\Windows\System32\App.exe")), "", "outside");
        assert_eq!(id("App", format!(r"{folder}2\App.exe")), "", "a folder that only begins like it");
        for file in ["cmd.exe", "pwsh.exe", "python.exe", "WindowsTerminal.exe", "ubuntu.exe"] {
            assert_eq!(id("App", format!(r"{folder}\{file}")), "", "{file}");
        }
        assert_eq!(id("PowerShell 7", format!(r"{folder}\App.exe")), "");
        assert_eq!(id_of("App", Some(&format!(r"{DISK}\App.exe")), &p(""), false, None), "", "the folder is not known");
    }

    #[test]
    fn an_app_is_found_by_its_name_or_its_file() {
        for wanted in ["Visual Studio Code", "visual studio code", "Code", "code.exe", "CODE.EXE"] {
            assert!(is_named(wanted, "Visual Studio Code", "Code.exe"), "{wanted}");
        }
        assert!(!is_named("Studio", "Visual Studio Code", "Code.exe") && !is_named("", "Visual Studio Code", "Code.exe"));
    }

    #[test]
    fn an_app_with_more_rights_or_unknown_ones_is_refused() {
        assert_eq!(same_rights(Some(0x2000), Some(0x2000), "App"), Ok(()));
        assert_eq!(same_rights(Some(0x3000), Some(0x2000), "App"), Ok(()));
        let why = |a, b| match same_rights(a, b, "App") { Err(Fail::Other(t)) => t, r => panic!("{r:?}") };
        assert!(why(Some(0x2000), Some(0x3000)).contains("App runs as administrator"));
        assert!(why(Some(0x2000), Some(0x2010)).contains("App runs as administrator"));
        for (a, b) in [(Some(0x2000), None), (None, Some(0x2000)), (None, None)] {
            assert!(why(a, b).contains("not known"));
        }
    }

    #[test]
    fn a_question_that_hangs_is_not_asked_again_until_it_ends() {
        let wait = Duration::from_millis(30);
        let first = turn("test", 1, wait).unwrap();
        assert!(turn("test", 1, wait).is_none());
        assert!(turn("test", 2, wait).is_some() && turn("other", 1, wait).is_some());
        let next = std::thread::spawn(move || turn("test", 1, Duration::from_secs(20)).is_some());
        std::thread::sleep(wait);
        drop(first);
        assert!(next.join().unwrap(), "it waits for its turn");
        let held = turn("test", 1, wait).unwrap();
        assert!(std::thread::spawn(move || { let _held = held; panic!("on purpose") }).join().is_err());
        assert!(turn("test", 1, wait).is_some(), "a panic ends it");
    }

    #[test]
    fn a_text_of_a_file_ends_where_the_block_does() {
        let block: Vec<u8> = "xNotepad\0more".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(text_in(&block, 2, 8), "Notepad");
        assert_eq!(text_in(&block, 2, 4), "Note");
        assert_eq!(text_in(&block, 18, 4000), "more", "the length may be a lie");
        assert_eq!(text_in(&block, 19, 4000).chars().count(), 3, "half a letter is none");
        assert_eq!((text_in(&block, 4000, 4), text_in(&[], 0, 4)), (String::new(), String::new()));
    }

    #[test]
    fn what_could_not_be_read_is_asked_again() {
        let store = Package::In { family: "a_b".into(), folder: "c".into() };
        assert!(is_sure(Some("a"), &Package::None, false) && is_sure(Some("a"), &store, true));
        assert!(!is_sure(None, &Package::None, true) && !is_sure(Some("a"), &Package::Unknown, true) && !is_sure(Some("a"), &store, false));
    }

    #[test]
    fn only_the_webview_that_the_app_started_is_a_part_of_it() {
        let system = r"\device\harddiskvolume3\windows\system32";
        let real = r"\Device\HarddiskVolume3\Program Files (x86)\Microsoft\EdgeWebView\Application\150.0.1.2\msedgewebview2.exe";
        assert!(is_webview(real, system) && is_webview(r"\Device\HarddiskVolume3\Windows\System32\Microsoft-Edge-WebView\msedgewebview2.exe", system));
        for path in [r"\Device\HarddiskVolume3\Temp\msedgewebview2.exe", &real.replace("Volume3", "Volume4"), &real.replace("msedgewebview2.exe", "x.exe"),
                     r"\Device\HarddiskVolume3\Temp\Program Files (x86)\Microsoft\EdgeWebView\Application\msedgewebview2.exe", ""] {
            assert!(!is_webview(path, system), "{path}");
        }
        assert!(!is_webview(real, ""));
        // 7 the app, 8 its web view, 9 what draws for that, 5 another app with 6
        let parent = |pid| [(8, 7), (9, 8), (6, 5), (7, 1), (3, 3)].iter().find(|p| p.0 == pid).map(|p| p.1);
        let part = |pid| is_part(pid, 7, |p| [8, 9, 6, 3].contains(&p), parent);
        assert!(part(8) && part(9));
        assert!(!part(6) && !part(5) && !part(3) && !part(4));
        assert!(!is_part(9, 7, |p| p == 9, parent), "a program between them");
    }

    #[test]
    fn a_point_of_the_window_is_a_place_on_the_screen() {
        let mut t = buttons();
        t.frame[0] = -100.0;
        assert_eq!((t.to_screen(5.0, 7.0), t.to_screen(t.frame[2], 5.0), t.to_screen(-1.0, 5.0)), (Some((-95.0, 7.0)), None, None));
        for bytes in [1_200_000, 5_000_000, 90_000_000] {
            assert!((0.01..=0.9).contains(&smaller(bytes, 1_000_000)), "{bytes}");
        }
    }

    #[test]
    fn an_app_that_is_drawn_in_its_own_size_leaves_the_rest_empty() {
        let draw = |w: usize, h: usize| (0..900).map(|i| if i % 30 < w && i / 30 < h { [9, 9, 9, 0] } else { [0, 0, 0, 255] }).collect::<Vec<_>>();
        assert!(only_corner(&draw(20, 20), 30, 20, 20) && only_corner(&draw(21, 20), 30, 20, 20));
        assert!(!only_corner(&draw(30, 30), 30, 20, 20) && !only_corner(&draw(20, 30), 30, 20, 20) && !only_corner(&draw(30, 20), 30, 20, 20));
    }

    #[test]
    fn a_button_that_does_not_say_whether_return_presses_it_is_an_error() {
        let mut t = buttons();
        let mut asked = vec![];
        t.mark_defaults(|i| { asked.push(i); Ok(true) }).unwrap();
        assert_eq!((asked, t.nodes[1].default, t.nodes[4].default), (vec![1], true, false));
        assert_eq!(t.mark_defaults(|_| Err(Fail::LookAgain)), Err(Fail::LookAgain));
    }

    #[test]
    fn not_known_is_locked() {
        assert!(!locked(Some(1), Some("Default")));
        for (s, d) in [(Some(0), Some("Default")), (Some(-1), Some("Default")), (None, Some("Default")), (Some(1), Some("Winlogon")), (Some(1), None)] {
            assert!(locked(s, d), "{s:?} {d:?}");
        }
    }

    fn win(hwnd: isize, pid: i32, title: &str) -> Win {
        Win { hwnd, pid, root: hwnd, title: title.into(), class: "X".into(), frame: [0.0, 0.0, 100.0, 100.0], enabled: true, ..Default::default() }
    }

    #[test]
    fn a_store_app_owns_its_frame_and_nobody_else_does() {
        let inner = [("ApplicationFrameTitleBarWindow".to_string(), 500, 11), (CORE_WINDOW.to_string(), 42, 12)];
        let of = |class: &str, host, inner: &[(String, i32, isize)]| owner(class, host, (500, 1), inner, |pid| pid != 66);
        assert_eq!(of(FRAME_HOST, true, &inner), (42, 12));
        assert_eq!(of(FRAME_HOST, false, &inner), (500, 1), "any program can have such a window");
        assert_eq!(of(FRAME_HOST, true, &inner[..1]), (500, 1), "its app sleeps");
        assert_eq!(of("X", true, &inner), (500, 1));
        let core = |pid, hwnd| (CORE_WINDOW.to_string(), pid, hwnd);
        assert_eq!(of(FRAME_HOST, true, &[core(42, 12), core(42, 13)]), (42, 12), "two of one app");
        for two in [[core(42, 12), core(43, 13)], [core(66, 13), core(42, 12)], [core(42, 12), core(66, 13)]] {
            assert_eq!(of(FRAME_HOST, true, &two), (500, 1), "another program put one in");
        }
        assert_eq!(of(FRAME_HOST, true, &[core(66, 13)]), (500, 1), "no app from the Store");
    }

    #[test]
    fn explorer_has_only_its_folders_and_their_dialogs() {
        let (folder, panel, mut question, mut run, bar) = (win(1, 7, "files"), win(2, 7, "Control Panel"), win(3, 7, "Delete File"), win(4, 7, "Run"), win(5, 7, ""));
        (question.owner, run.owner) = (1, 5);
        let all = [question, run, panel, folder, bar, win(6, 8, "other")];
        let of = |f: Option<&HashSet<isize>>| windows_of(&all, 7, f).iter().map(|w| w.hwnd).collect::<Vec<_>>();
        assert_eq!(of(Some(&HashSet::from([1]))), [3, 1]);
        assert_eq!(of(Some(&HashSet::new())), [0isize; 0]);
        assert_eq!(of(None), [3, 4, 2, 1, 5], "another app has all of its windows");
        let mut round = win(1, 7, "a");
        round.owner = 1;
        assert!(windows_of(&[round], 7, Some(&HashSet::new())).is_empty(), "it ends");
    }

    #[test]
    fn the_window_is_the_top_one_that_takes_input() {
        let (mut off, small, mut tool) = (win(1, 7, "Main"), win(2, 7, " "), win(3, 7, "Tip"));
        let hwnd = |all: &[Win]| pick(&windows_of(all, 7, None), "App").map(|w| w.hwnd);
        assert_eq!(hwnd(&[small.clone(), off.clone(), win(4, 7, "Second")]), Ok(1));
        assert_eq!(hwnd(&[small.clone()]), Ok(2));
        tool.tool = true;
        assert_eq!(hwnd(&[tool, off.clone()]), Ok(1));
        off.enabled = false;
        assert_eq!(hwnd(&[small.clone(), off.clone(), win(4, 7, "Second")]), Ok(4));
        assert_eq!(hwnd(&[small, off.clone()]), Ok(1), "better than one without a title");
        let mut console = win(5, 7, "cmd");
        console.class = CONSOLE.into();
        assert!(matches!(hwnd(&[console]), Err(Fail::Other(_))));
        let mut away = win(6, 7, "Other desktop");
        away.cloaked = true;
        assert!(matches!(hwnd(&[away.clone()]), Err(Fail::Other(_))));
        off.minimized = true;
        assert_eq!(hwnd(&[away, off]), Err(Fail::Minimized));
        assert!(matches!(hwnd(&[]), Err(Fail::Other(_))));
    }

    #[test]
    fn the_tip_of_the_arrow_is_at_the_point_on_every_screen() {
        assert_eq!(arrow_place((100.0, 50.0), 1.0), (96, 46, 24));
        assert_eq!(arrow_place((2000.0, 50.0), 1.5), (1994, 44, 36), "a second screen with another scale");
        assert_eq!(arrow_place((-1900.0, -300.0), 2.0), (-1908, -308, 48), "to the left and over the first one");
        assert_eq!(arrow_place((-1.0, 0.0), 1.25), (-6, -5, 30));
    }

    #[test]
    fn the_arrow_is_green_with_a_white_edge_on_nothing() {
        for side in [24, 30, 48] {
            let px = arrow_picture(side);
            let at = |x: f64, y: f64| px[(y * side as f64 / 24.0) as usize * side + (x * side as f64 / 24.0) as usize];
            assert_eq!((px.len(), at(10.0, 10.0)), (side * side, [78, 121, 24, 255]));
            assert_eq!((at(22.5, 3.0), at(3.0, 22.5), at(20.0, 20.0)), ([0; 4], [0; 4], [0; 4]), "nothing beside it");
            assert!(px.iter().any(|p| *p == [255; 4] || (p[3] > 200 && p[0] > 150)), "its edge");
            assert!(px.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])), "no colour is stronger than the pixel is solid");
        }
    }

    #[test]
    fn only_what_is_over_a_window_and_not_see_through_hides_it() {
        let (mut glass, mut gone, mut small) = (win(1, 7, ""), win(2, 7, ""), win(3, 7, ""));
        (glass.see_through, gone.minimized, small.frame) = (true, true, [5.0, 5.0, 0.0, 9.0]);
        assert_eq!(above(&[glass, gone, small, win(4, 8, "over"), win(5, 7, "it"), win(6, 8, "under")], 5), [[0.0, 0.0, 100.0, 100.0]]);
    }

    #[test]
    fn a_black_picture_is_none_and_a_dark_one_is() {
        let (black, dark) = ([0, 0, 0, 255], [30, 30, 30, 255]);
        assert!(is_black(&[black; 200]) && is_black(&[]));
        assert!(!is_black(&[dark; 200]));
        let mut some = [black; 200];
        some[..5].fill(dark);
        assert!(!is_black(&some));
        some[1..5].fill(black);
        assert!(is_black(&some), "the edge of it");
    }

    #[test]
    fn web_windows_are_known_by_their_class() {
        for c in ["Chrome_WidgetWin_1", "Chrome_WidgetWin_0", "Chrome_RenderWidgetHostHWND", "MozillaWindowClass"] {
            assert!(is_web(c), "{c}");
        }
        assert!(!is_web("Notepad") && !is_web("CabinetWClass") && !is_web(""));
    }

    // ---------- controls ----------

    fn raw(kind: i32, name: &str) -> Raw {
        Raw { kind, name: Some(name.into()), enabled: true, pid: 7, frame: [0.0, 0.0, 10.0, 10.0], ..Default::default() }
    }
    const INVOKE: Can = Can { invoke: true, toggle: false, select: false, expand: false, default: false, scroll: false, pages: [false; 2], show: false, write: false };
    const SELECT: Can = Can { invoke: true, select: true, ..INVOKE };
    const WRITE: Can = Can { invoke: false, write: true, ..INVOKE };

    /// Each with the place of its parent; the first is the window. The key is the place.
    fn tree(all: Vec<(usize, Raw)>) -> Tree {
        let mut nodes: Vec<Node> = vec![];
        for (i, (up, mut r)) in all.into_iter().enumerate() {
            r.key = vec![42, i as i32];
            let n = Node::new(r, nodes.get(up).map(|p| (up, p)));
            nodes.push(n);
        }
        Tree { nodes, frame: [0.0, 0.0, 500.0, 500.0], ..Default::default() }
    }
    fn at(r: Raw, frame: Frame, can: Can) -> Raw {
        Raw { frame, can, ..r }
    }
    fn window() -> Raw {
        at(raw(WINDOW, "Main"), [0.0, 0.0, 500.0, 500.0], Can::default())
    }

    #[test]
    fn controls_have_the_names_the_rules_know() {
        let role = |r: Raw| Node::new(r, None).role;
        for (kind, want) in [(BUTTON, "AXButton"), (CHECK_BOX, "AXCheckBox"), (COMBO_BOX, "AXPopUpButton"), (EDIT, "AXTextField"), (LINK, "AXLink"), (LIST_ITEM, "AXRow"), (TREE_ITEM, "AXRow"),
                             (DATA_ITEM, "AXCell"), (MENU_ITEM, "AXMenuItem"), (TEXT, "AXStaticText"), (WINDOW, "AXWindow"), (DOCUMENT, "AXScrollArea"), (50026, "AXGroup"), (0, "AXGroup")] {
            assert_eq!(role(raw(kind, "")), want, "{kind}");
        }
        assert_eq!(role(Raw { can: WRITE, ..raw(COMBO_BOX, "") }), "AXComboBox");
        assert_eq!(role(Raw { can: WRITE, ..raw(DOCUMENT, "") }), "AXTextArea");
        assert_eq!(role(Raw { class: "RichEditD2DPT".into(), ..raw(DOCUMENT, "") }), "AXTextArea");
        assert_eq!(role(Raw { can: WRITE, framework: "Chrome".into(), ..raw(DOCUMENT, "") }), "AXWebArea");
    }

    #[test]
    fn explorers_address_bar_is_never_its_search_field() {
        let field = |id: &str| tree(vec![(0, window()), (0, Raw { id: id.into(), ..raw(50026, "") }), (1, Raw { id: "TextBox".into(), can: WRITE, ..raw(EDIT, "Search files") })]).nodes[2].role;
        assert_eq!(field("FileExplorerSearchBox"), "AXSearchField");
        assert_eq!(field("PART_AutoSuggestBox"), "AXTextField", "the address bar, whatever its name is");
        // the columns of a file are what it shows
        let t = tree(vec![(0, window()), (0, Raw { can: SELECT, ..raw(LIST_ITEM, "beta.txt") }), (1, raw(EDIT, "Name")), (1, Raw { can: WRITE, ..raw(EDIT, "Rename") }),
                         (1, Raw { can: WRITE, class: "UIProperty".into(), ..raw(EDIT, "Name") })]);
        assert_eq!([2, 3, 4].map(|i| t.nodes[i].role), ["AXStaticText", "AXTextField", "AXStaticText"]);
    }

    #[test]
    fn the_name_is_the_first_thing_that_says_something() {
        let n = |r: Raw| Node::new(r, None).name;
        assert_eq!(n(Raw { help: "Sends it".into(), id: "x".into(), ..raw(BUTTON, "Send") }), "Send");
        assert_eq!(n(Raw { help: "Delete all".into(), ..raw(BUTTON, " ") }), "Delete all");
        assert_eq!(n(Raw { id: "sendButton".into(), ..raw(BUTTON, "\u{ebf3}") }), "send button");
        assert_eq!(n(Raw { id: "view_1007".into(), ..raw(BUTTON, "") }), "", "a number is no name");
        let mute = Raw { name: None, help: "Report".into(), id: "deleteButton".into(), ..raw(BUTTON, "") };
        assert_eq!(n(mute), "Report delete button");
    }

    #[test]
    fn what_can_be_pressed() {
        let p = |kind, can, enabled| Node::new(Raw { can, enabled, ..raw(kind, "x") }, None).press();
        assert!(p(BUTTON, INVOKE, true) && p(LIST_ITEM, SELECT, true) && p(50026, INVOKE, true));
        assert!(!p(BUTTON, INVOKE, false), "switched off");
        let old = Can { default: true, ..Can::default() };
        assert!(p(BUTTON, old, true) && !p(50033, old, true) && !p(TEXT, old, true), "almost everything has an old default action");
        assert!(!p(EDIT, Can { expand: true, ..WRITE }, true) && !p(BUTTON, Can::default(), true));
    }

    fn look(t: &Tree) -> Vec<Looked> {
        t.nodes.iter().enumerate().map(|(i, n)| Looked { control: n.control(format!("1-{i}"), t.frame), key: n.raw.key.clone(), pid: n.raw.pid }).collect()
    }

    fn buttons() -> Tree {
        tree(vec![(0, window()), (0, at(raw(BUTTON, "Delete"), [10.0, 10.0, 80.0, 20.0], INVOKE)), (1, at(raw(TEXT, "all reports"), [20.0, 12.0, 40.0, 10.0], Can::default())),
                  (0, at(Raw { password: true, ..raw(EDIT, "Password") }, [10.0, 40.0, 80.0, 20.0], WRITE)), (0, at(raw(LIST_ITEM, "run.exe"), [10.0, 70.0, 80.0, 20.0], SELECT))])
    }

    #[test]
    fn a_control_counts_only_while_it_is_the_one_that_was_seen() {
        let t = buttons();
        let seen = look(&t);
        let (i, target) = t.find(&Act::Press("1-1".into()), &seen).unwrap();
        assert_eq!((i, target.control.as_ref().map(|c| c.name.as_str())), (Some(1), Some("Delete")));
        assert_eq!(target.under.iter().map(|c| (c.id.as_str(), c.name.as_str())).collect::<Vec<_>>(), [("1-2", "all reports")]);
        assert!(matches!(risk(System::Windows, &Act::Press("1-1".into()), &target, Effect::None, "x.exe"), Risk::Risky(..)));
        let again = |f: fn(&mut Node)| {
            let mut t = t.clone();
            f(&mut t.nodes[1]);
            t.find(&Act::Press("1-1".into()), &seen).map(|_| ())
        };
        assert_eq!(again(|_| ()), Ok(()));
        assert_eq!(again(|n| n.raw.frame[0] += 50.0), Ok(()), "it may move");
        assert_eq!(again(|n| n.raw.pid = 8), Err(Fail::LookAgain));
        assert_eq!(again(|n| n.raw.key = vec![1]), Err(Fail::LookAgain));
        assert_eq!(again(|n| n.role = "AXLink"), Err(Fail::LookAgain));
        assert_eq!(again(|n| n.name = "Save".into()), Err(Fail::LookAgain));
        assert_eq!(again(|n| n.raw.password = true), Err(Fail::LookAgain));
        assert_eq!(t.find(&Act::Press("9-9".into()), &seen).map(|_| ()), Err(Fail::LookAgain));
    }

    #[test]
    fn a_press_whose_content_was_not_read_is_refused() {
        let mut t = buttons();
        t.nodes[1].cut = true;
        let seen = look(&t);
        assert!(matches!(t.find(&Act::Press("1-1".into()), &seen), Err(Fail::Other(_))));
        assert!(t.find(&Act::Press("1-4".into()), &seen).is_ok(), "another control");
        t.nodes[2].raw.name = None;
        t.nodes[1].cut = false;
        assert!(t.find(&Act::Press("1-1".into()), &seen).unwrap().1.unsaid);
    }

    #[test]
    fn a_point_hits_the_control_around_it() {
        let t = buttons();
        let hit = |x, y| t.find(&Act::Click(x, y), &[]).unwrap().1;
        let name = |x, y| hit(x, y).control.map(|c| c.name);
        assert_eq!(name(25.0, 15.0).as_deref(), Some("Delete"), "its label");
        assert_eq!(hit(25.0, 15.0).under.len(), 1);
        assert_eq!(hit(25.0, 15.0).control.unwrap().id, "at-42.1", "not from a look: the element itself");
        assert_eq!(name(15.0, 75.0).as_deref(), Some("run.exe"));
        assert_eq!(name(300.0, 300.0), None, "only the window");
        let mut hidden = t.clone();
        hidden.nodes[4].raw.offscreen = true;
        assert_eq!(hidden.find(&Act::Click(15.0, 75.0), &[]).unwrap().1.control, None);
    }

    #[test]
    fn of_two_things_at_a_point_the_one_inside_the_other_counts_or_none() {
        // as in Explorer: the parts of the path lie on the address bar, beside it in the tree
        let two = |b: Frame| tree(vec![(0, window()), (0, at(raw(EDIT, "Address Bar"), [0.0, 0.0, 200.0, 20.0], WRITE)), (0, at(raw(BUTTON, "files"), b, INVOKE)),
                                       (0, at(raw(50033, ""), [0.0, 0.0, 30.0, 18.0], Can::default()))]);
        let name = |t: &Tree, x| t.find(&Act::Click(x, 10.0), &[]).unwrap().1.control.map(|c| c.name);
        let t = two([10.0, 2.0, 40.0, 16.0]);
        assert_eq!((name(&t, 20.0).as_deref(), name(&t, 100.0).as_deref(), name(&t, 5.0).as_deref()), (Some("files"), Some("Address Bar"), Some("Address Bar")));
        assert_eq!(name(&two([10.0, -5.0, 40.0, 16.0]), 20.0), None, "which one is on top is not known");
    }

    #[test]
    fn in_an_open_dialog_nothing_under_it_is_hit() {
        let t = tree(vec![(0, window()), (0, at(raw(BUTTON, "Delete"), [50.0, 50.0, 20.0, 20.0], INVOKE)), (0, at(Raw { dialog: true, ..raw(50033, "Sure?") }, [40.0, 40.0, 200.0, 200.0], Can::default())),
                          (2, at(raw(BUTTON, "Cancel"), [100.0, 100.0, 50.0, 20.0], INVOKE))]);
        let hit = |x| t.find(&Act::Click(x, 110.0 - (110.0 - x).abs()), &[]).unwrap().1;
        assert_eq!(hit(110.0).control.map(|c| c.name).as_deref(), Some("Cancel"));
        assert_eq!(hit(55.0).control, None, "the button is behind the dialog");
        assert_eq!(hit(110.0).dialog, format!("Sure? {NO_DIALOG_TEXT}"), "a title alone is not all it says");
    }

    #[test]
    fn a_dialog_says_its_title_and_its_labels() {
        let box_ = |text: &str| tree(vec![(0, Raw { class: "#32770".into(), ..window() }), (0, raw(TEXT, text)), (0, Raw { can: INVOKE, ..raw(BUTTON, "OK") }), (0, Raw { can: WRITE, ..raw(EDIT, "Name") }), (3, raw(TEXT, "typed"))]);
        assert_eq!(box_("Delete Report 12?").dialog(), "Main Delete Report 12?");
        assert_eq!(box_("").dialog(), format!("Main {NO_DIALOG_TEXT}"));
        assert_eq!(buttons().dialog(), "");
        let mut waits = buttons();
        waits.disabled = true;
        let tip = |offscreen, frame| tree(vec![(0, window()), (0, Raw { dialog: true, offscreen, frame, ..raw(WINDOW, "Tip") }), (1, raw(TEXT, "New here"))]).dialog();
        assert_eq!(tip(true, [0.0; 4]), "", "made, but not open");
        assert_eq!((tip(true, [0.0, 0.0, 9.0, 9.0]), tip(false, [0.0; 4])), ("Tip New here".to_string(), "Tip New here".to_string()));
        assert_eq!(waits.dialog(), NO_DIALOG_TEXT, "something holds it that is not shown here");
        let t = box_("Delete Report 12?");
        let ok = Act::Press("1-2".into());
        assert!(matches!(risk(System::Windows, &ok, &t.find(&ok, &look(&t)).unwrap().1, Effect::None, "x.exe"), Risk::Risky(..)));
    }

    #[test]
    fn keys_go_to_the_control_in_the_window_with_the_focus() {
        let mut t = buttons();
        assert_eq!(t.focus_in(0), None);
        assert_eq!(t.focus_in(99), None);
        t.nodes[0].raw.hwnd = 5;
        t.nodes[3].raw.hwnd = 6;
        assert_eq!((t.focus_in(6), t.focus_in(5)), (Some(3), Some(0)));
        t.nodes[4].raw.focused = true;
        assert_eq!(t.focus_in(5), Some(4));
        t.focus = t.focus_in(6);
        let key = |t: &Tree, k: &str| t.find(&Act::Key(k.into()), &[]).unwrap().1;
        assert!(key(&t, "enter").control.unwrap().secure);
        t.focus = Some(4);
        let space = key(&t, "space");
        assert_eq!((space.control, space.under[0].name.as_str()), (None, "run.exe"), "a row is no known control, but it is pressed");
        t.nodes[1].default = true;
        let enter = key(&t, "enter");
        assert_eq!(enter.default.unwrap().name, "Delete");
        assert!(enter.under.iter().any(|c| c.name == "all reports"), "what Return presses, with what is in it");
        t.nodes[2].default = true;
        assert!(matches!(t.find(&Act::Key("enter".into()), &[]), Err(Fail::Other(_))));
        t.focus = None;
        assert_eq!(t.find(&Act::Scroll(None, Dir::Down, 1), &[]).unwrap().1.control, None);
    }

    #[test]
    fn who_gives_up_on_an_act_knows_whether_something_was_sent() {
        let why = || Fail::Other("stopped".into());
        let go = Go::default();
        assert_eq!(go.give_up(why()), why(), "nothing was done");
        assert_eq!(go.send(None, || panic!("after the Stop")), Err::<(), _>(why()));
        let go = Go::default();
        assert_eq!(go.send(None, || 7), Ok(7));
        assert_eq!(go.give_up(why()), Fail::Partly("stopped".into(), None));
        assert!(go.is_over() && go.send(None, || ()).is_err());
        let go = Go::default();
        go.send(Some((1, 9)), || ()).unwrap();
        go.send(Some((2, 9)), || ()).unwrap();
        assert_eq!(go.give_up(why()), Fail::Partly("stopped".into(), Some((2, 9))));
    }

    #[test]
    fn only_windows_that_were_tried_get_posted_input() {
        let t = |class: &str| { let t = takes(class); (t.text, t.keys, t.click) };
        for class in ["Edit", "RichEditD2DPT", "WindowsForms10.RichEdit20W.app.0.1", "WindowsForms10.EDIT.app.0.34f5582_r6_ad1", "WindowsForms10.Window.8.app.0.34f5582_r6_ad1"] {
            assert_eq!(t(class), (true, true, true), "{class}");
        }
        for class in ["ListBox", "WindowsForms10.LISTBOX.app.0.34f5582_r6_ad1"] {
            assert_eq!(t(class), (false, true, true), "{class}");
        }
        for class in ["Chrome_WidgetWin_1", "Chrome_RenderWidgetHostHWND", "MozillaWindowClass", "ConsoleWindowClass", "CASCADIA_HOSTING_WINDOW_CLASS", "SysListView32", "ToolbarWindow32",
                      "Window", "DirectUIHWND", "Windows.UI.Core.CoreWindow", "InputSiteWindowClass", "#32770", "edit.window", ""] {
            assert_eq!(t(class), (false, false, false), "{class}");
        }
        assert_eq!(t("WindowsForms10.SysTabControl32.app.0.1"), (false, false, true));
        assert!(takes("Button").button && takes("WindowsForms10.BUTTON.app.0.1").button && !takes("Edit").button);
        assert!(is_edit("Edit") && is_edit("WindowsForms10.EDIT.app.0.1") && !is_edit("WindowsForms10.RichEdit20W.app.0.1"));
    }

    #[test]
    fn nothing_is_posted_where_the_user_types_or_another_app_is() {
        assert_eq!(against(true, false, || false), None);
        assert_eq!(against(true, true, || false), Some("the user types there now"));
        assert!(against(true, false, || true).unwrap().contains("another app"));
        assert!(against(false, false, || false).unwrap().contains("no input"));
    }

    #[test]
    fn a_field_holds_what_was_written() {
        let h = |class: &str, text: &str| held(class, text.into());
        assert_eq!(h("WindowsForms10.RichEdit20W.app.0.1", "one\rtwo\r"), "one\rtwo");
        assert_eq!(h("WindowsForms10.RichEdit20W.app.0.1", "\r\r"), "\r");
        assert_eq!((h("Edit", "one\r\n"), h("RichEditD2DPT", "one\r")), ("one\r\n".into(), "one\r".into()));
    }

    #[test]
    fn the_list_of_a_drop_down_is_over_everything() {
        let row = Raw { frame: [10.0, 30.0, 100.0, 13.0], can: SELECT, ..raw(LIST_ITEM, "Large") };
        let all = |class: &str| tree(vec![(0, window()), (0, Raw { class: class.into(), frame: [10.0, 10.0, 100.0, 40.0], ..raw(LIST, "") }), (1, row.clone()),
                                          (0, Raw { frame: [10.0, 35.0, 40.0, 20.0], can: INVOKE, ..raw(BUTTON, "Left") })]);
        assert_eq!((all("ComboLBox").at(20.0, 38.0), all("ListBox").at(20.0, 38.0)), (Some(2), None));
    }

    #[test]
    fn a_press_on_an_item_chooses_it_and_never_opens_it() {
        let how = |kind, can, class: &str, files| press(&Node::new(Raw { can, ..raw(kind, "x") }, None), class, files);
        let old = Can { default: true, ..Can::default() };
        let all = Can { toggle: true, select: true, expand: true, ..INVOKE };
        for kind in [LIST_ITEM, TREE_ITEM, DATA_ITEM, TAB_ITEM] {
            assert_eq!(how(kind, all, "DirectUIHWND", true), Ok(Some(Ask::Select)), "{kind}");
            assert_eq!(how(kind, all, "WindowsForms10.LISTBOX.app.0.1", false), Ok(None), "a classic list hears only a click");
        }
        for kind in [LIST_ITEM, TREE_ITEM, DATA_ITEM] {
            assert!(matches!(how(kind, INVOKE, "DirectUIHWND", true), Err(Fail::NeedsMouse(_))), "{kind}: it would open");
            assert!(matches!(how(kind, old, "x", false), Err(Fail::NeedsMouse(_))), "{kind}: the old action opens it too");
        }
        assert_eq!(how(LIST_ITEM, INVOKE, "x", false), Ok(Some(Ask::Invoke)));
        // the others, in this order
        assert_eq!(how(BUTTON, all, "x", false), Ok(Some(Ask::Invoke)));
        assert_eq!(how(CHECK_BOX, Can { invoke: false, ..all }, "x", false), Ok(Some(Ask::Toggle)));
        assert_eq!(how(RADIO_BUTTON, Can { select: true, ..old }, "x", false), Ok(Some(Ask::Select)));
        assert_eq!(how(COMBO_BOX, Can { expand: true, ..old }, "x", false), Ok(Some(Ask::Expand)));
        assert_eq!(how(BUTTON, old, "x", false), Ok(Some(Ask::Default)));
        let drop = Node::new(Raw { class: "WindowsForms10.COMBOBOX.app.0.1".into(), ..raw(COMBO_BOX, "Size") }, None);
        assert!(drop.press() && !drop.is_text() && takes(&drop.raw.class).button, "it does not say that it opens");
        assert!(matches!(how(TEXT, old, "x", false), Err(Fail::NeedsMouse(_))));
        assert!(matches!(press(&Node::new(Raw { can: all, enabled: false, ..raw(BUTTON, "x") }, None), "x", false), Err(Fail::NeedsMouse(_))));
    }

    #[test]
    fn done_needs_a_change_and_no_change_needs_a_clear_yes() {
        let v = |changed, said, hidden| verdict(changed, said, hidden, "no");
        for said in [Said::Yes, Said::Unsure, Said::Cannot, Said::Off, Said::No] {
            assert_eq!(v(Some(true), said, true), Ok(Outcome::Done), "{said:?}: it was read");
        }
        assert_eq!(v(Some(false), Said::Yes, false), Ok(Outcome::NoVisibleChange));
        assert_eq!(v(Some(false), Said::Yes, true), Ok(Outcome::NotKnown), "a web page that nobody sees");
        assert_eq!(v(Some(false), Said::Unsure, false), Ok(Outcome::NotKnown), "no answer in time");
        assert_eq!(v(None, Said::Yes, false), Ok(Outcome::NotKnown));
        assert_eq!(v(Some(false), Said::Cannot, false), Err(Fail::NeedsMouse("no".into())), "it said that it cannot, and nothing changed");
        assert_eq!([v(Some(false), Said::Cannot, true), v(None, Said::Cannot, false)], [Ok(Outcome::NotKnown), Ok(Outcome::NotKnown)]);
        for changed in [Some(false), None] {
            assert_eq!(v(changed, Said::No, false), Err(Fail::NeedsMouse("no".into())));
            assert!(matches!(v(changed, Said::Off, false), Err(Fail::Other(_))));
        }
        assert_eq!([Some(0), Some(0x80131505), Some(0x80040201), Some(0x80131509), Some(0x80040204), Some(0x80040200), None].map(answer),
                   [Said::Yes, Said::Unsure, Said::Unsure, Said::Cannot, Said::No, Said::Off, Said::No]);
    }

    #[test]
    fn a_posted_key_has_no_shift_and_no_ctrl() {
        assert_eq!(["enter", "a", "shift+a", "backspace", "delete", "down", "f5", "%"].map(|k| stroke(k).unwrap()),
                   [RETURN, Stroke::Char('a'), Stroke::Char('A'), Stroke::Key(8, false), Stroke::Key(0x2e, true), Stroke::Key(0x28, true), Stroke::Key(0x74, false), Stroke::Char('%')]);
        for k in ["ctrl+s", "cmd+s", "alt+f4", "shift+tab", "shift+1", "shift+enter", "ctrl+enter"] {
            assert!(matches!(stroke(k), Err(Fail::NeedsMouse(_))), "{k}");
        }
        assert!(matches!(stroke("win+r"), Err(Fail::Other(_))) && matches!(stroke(""), Err(Fail::Other(_))));
        assert_eq!(letters("a\r\nb\rc\u{2028}👍").iter().collect::<String>(), "a\nb\nc\n👍");
    }

    #[test]
    fn a_control_is_asked_again_before_something_is_done_to_it() {
        let n = || Node::new(raw(BUTTON, "Send"), None);
        let now = |f: fn(&mut Raw)| { let mut r = raw(BUTTON, "Send"); f(&mut r); n().still(&Node::new(r, None)) };
        assert!(now(|_| ()) && now(|r| r.frame[0] += 9.0));
        for f in [|r: &mut Raw| r.name = Some("Delete".into()), |r: &mut Raw| r.kind = LINK, |r: &mut Raw| r.password = true, |r: &mut Raw| r.pid = 8,
                  |r: &mut Raw| r.key = vec![9], |r: &mut Raw| r.enabled = false, |r: &mut Raw| r.name = None, |r: &mut Raw| r.can.write = !r.can.write] {
            assert!(!now(f));
        }
    }

    #[test]
    fn one_without_a_number_is_known_by_its_place_and_its_name() {
        let then = Node::new(Raw { key: vec![42, 7, -3], ..raw(LIST_ITEM, "Green") }, None);
        let now = |name: &str| Node::new(Raw { key: vec![], ..raw(LIST_ITEM, name) }, None);
        assert!(then.still(&now("Green")) && !then.still(&now("Blue")), "another one is at its place");
    }

    #[test]
    fn a_click_hits_only_what_was_judged_there() {
        let all = |f: fn(&mut Vec<(usize, Raw)>)| {
            let mut all = vec![(0, window()), (0, Raw { frame: [10.0, 10.0, 100.0, 30.0], can: INVOKE, ..raw(BUTTON, "Save") }), (0, Raw { frame: [10.0, 50.0, 100.0, 30.0], can: INVOKE, ..raw(BUTTON, "Delete") })];
            f(&mut all);
            tree(all)
        };
        let then = all(|_| ());
        let same = |now: &Tree| now.same_spot(&then, 1, (60.0, 25.0));
        assert!(same(&all(|_| ())));
        assert!(same(&all(|a| a.push((1, Raw { frame: [20.0, 15.0, 80.0, 20.0], ..raw(TEXT, "Save") })))), "its own label");
        assert!(!same(&all(|a| a[1].1.frame[1] = 50.0)) && !same(&all(|a| a[1].1.frame[1] = 12.0)), "it moved");
        assert!(!same(&all(|a| { a[1].1.frame[1] = 50.0; a[2].1.frame[1] = 10.0; })), "they changed places");
        assert!(!same(&all(|a| a[1].1.name = Some("Delete".into()))), "it says something else");
        assert!(!same(&all(|a| a.push((0, Raw { frame: [50.0, 20.0, 20.0, 10.0], can: INVOKE, ..raw(BUTTON, "OK") })))), "something came over it");
        assert!(!same(&all(|a| a.push((1, Raw { frame: [50.0, 20.0, 20.0, 10.0], can: INVOKE, ..raw(BUTTON, "x") })))), "or into it");
        let mut moved = all(|_| ());
        moved.frame[0] = 3.0;
        assert!(!same(&moved), "the window");
    }

    #[test]
    fn a_field_for_a_secret_says_nothing_of_its_text() {
        let mut t = tree(vec![(0, window()), (0, Raw { password: true, ..raw(EDIT, "Password") }), (0, raw(EDIT, "Name")), (0, raw(COMBO_BOX, "Size")), (0, raw(BUTTON, "Save"))]);
        assert_eq!([1, 2, 3, 4].map(|i| t.nodes[i].has_value()), [false, true, true, false]);
        let before = t.lines();
        t.nodes[2].value = Some("Report".into());
        assert_ne!(t.lines()[&t.nodes[2].raw.key], before[&t.nodes[2].raw.key]);
        t.nodes[2].value = None;
        assert_eq!(t.lines()[&t.nodes[2].raw.key], None, "it did not say, which is no change");
        assert!(masked("••••") && masked("***") && !masked("") && !masked("a*"));
    }

    #[test]
    fn web_pages_count_also_without_a_window_of_their_own() {
        let of = |r: Raw| tree(vec![(0, window()), (0, r)]).is_web();
        assert!(of(Raw { framework: "Chrome".into(), ..raw(50033, "") }) && of(Raw { id: "RootWebArea".into(), ..raw(DOCUMENT, "Page") }));
        assert!(!of(Raw { framework: "XAML".into(), ..raw(BUTTON, "Save") }));
    }

    #[test]
    fn return_in_a_list_is_judged_by_what_is_chosen_there() {
        let row = |name: &str, on| Raw { can: SELECT, state: [None, Some(on), None, None], ..raw(LIST_ITEM, name) };
        let mut t = tree(vec![(0, window()), (0, Raw { hwnd: 7, ..raw(LIST, "Items") }), (1, row("alpha", 0)), (1, row("setup.exe", 1))]);
        t.focus = t.focus_in(7);
        let hit = |act: Act| t.find(&act, &[]).unwrap().1;
        assert_eq!(hit(Act::Key("enter".into())).under.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["setup.exe"]);
        assert!(hit(Act::Key("down".into())).under.is_empty());
        assert_eq!((t.window_of(3), t.window_of(0)), (7, 0));
    }

    #[test]
    fn a_control_is_scrolled_in_the_area_around_it() {
        let area = |pages| Raw { can: Can { scroll: true, pages, ..Can::default() }, ..raw(LIST, "") };
        let t = tree(vec![(0, window()), (0, area([false, true])), (1, area([true, false])), (2, raw(TEXT, "Line")), (0, raw(TEXT, "Beside"))]);
        assert_eq!((t.area(Some(3), false), t.area(Some(3), true), t.area(Some(4), false)), (Some(1), Some(2), None));
        assert_eq!((t.area(None, false), t.area(None, true)), (Some(1), Some(2)), "the only one");
        let t = tree(vec![(0, window()), (0, area([false, true])), (0, area([false, true]))]);
        assert_eq!(t.area(None, false), None, "which of the two");
    }

    #[test]
    fn another_reading_never_loses_what_the_first_one_had() {
        let s = Duration::from_secs;
        let of = |n: usize, partial: bool| Tree { partial, ..tree((0..n).map(|i| (0, raw(BUTTON, &i.to_string()))).collect()) };
        let first = || (of(3, true), 1, s(2));
        let pick = |left: u64, r: Result<(Tree, i32, Duration), Fail>| again(first(), s(left), || r).1;
        assert_eq!(pick(5, Ok((of(2, false), 2, s(1)))), 2, "read whole");
        assert_eq!(pick(5, Ok((of(9, true), 2, s(1)))), 2, "cut, with more");
        assert_eq!(pick(5, Ok((of(3, true), 2, s(1)))), 1, "cut, with no more");
        assert_eq!(pick(5, Err(Fail::Other("does not answer".into()))), 1);
        for left in [0, 2] {
            assert_eq!(again(first(), s(left), || panic!("no time for it")).1, 1);
        }
    }

    #[test]
    fn a_web_page_is_there_when_something_in_it_is() {
        let page = Raw { framework: "Chrome".into(), id: "RootWebArea".into(), ..raw(DOCUMENT, "ready") };
        let mut all = vec![(0, window()), (0, page)];
        assert!(!tree(all.clone()).has_page() && tree(all.clone()).wakes());
        let boxes = [&all[..], &[(1, raw(50026, "")), (2, Raw { framework: "Chrome".into(), ..raw(DOCUMENT, "a frame in it") })]].concat();
        assert!(tree(boxes.clone()).nodes[3].web && !tree(boxes).has_page(), "empty boxes, as long as the engine sleeps");
        all.extend((0..3).map(|_| (1, Raw { can: INVOKE, ..raw(BUTTON, "b") })));
        let t = tree(all);
        assert!(t.has_page() && !t.wakes() && t.nodes[2].web && !t.nodes[1].web);
    }

    #[test]
    fn our_own_input_is_not_the_users() {
        let mut h = Hands::default();
        assert_eq!(h.user(100), 100, "nothing of ours yet");
        h.sends(100);
        h.sent(500);
        assert_eq!(h.user(500), 100, "what came after is ours");
        assert_eq!(h.user(516), 516, "somebody else did something since");
        // a key of the user between two of ours
        h.sends(516);
        h.sent(530);
        assert_eq!(h.user(530), 516);
        // the mouse in the same moment as ours, and an older word of it that comes late
        h.mouse(530);
        h.mouse(400);
        assert_eq!(h.user(530), 530);
        // the clock begins again
        let mut h = Hands::default();
        h.sends(u32::MAX - 10);
        h.sent(5);
        h.mouse(3);
        assert_eq!(h.user(5), 3);
    }

    #[test]
    fn while_ours_goes_out_the_newest_input_of_the_user_is_the_one_before() {
        let mut h = Hands::default();
        h.mouse(90);
        h.sends(100);
        assert_eq!(h.before(), Some(100));
        h.sent(120);
        assert_eq!((h.before(), h.user(120)), (Some(100), 100));
    }

    #[test]
    fn a_return_that_sends_goes_only_where_what_was_typed_before_it_can_be_read_back() {
        let t = |s: &str| s.chars().collect::<Vec<_>>();
        let (caret, empty, full, none) = (Some((false, true)), Some((true, false)), Some((false, false)), None);
        for field in [caret, empty, full, none] {
            assert!(return_checkable(&t("no return"), false, field));
            assert!(return_checkable(&t("\nfirst a return"), false, field), "nothing typed before it");
            assert!(return_checkable(&t("a\nb\nc"), true, field), "it stays in the field");
        }
        assert!(return_checkable(&t("a\nb\n"), false, caret));
        assert!(return_checkable(&t("hello\n"), false, empty), "an empty field has its caret at the start");
        assert!(return_checkable(&t("hello\nthere"), false, empty));
        assert!(!return_checkable(&t("one\ntwo\n"), false, empty), "what the field holds after the first is not known");
        assert!(!return_checkable(&t("hello\n"), false, full));
        assert!(!return_checkable(&t("hello\n"), false, none));
    }

    #[test]
    fn a_letter_that_no_control_takes_may_press_a_button_in_classic_windows() {
        assert!(mnemonics("Button") && mnemonics("Edit") && mnemonics("WindowsForms10.Window.8.app.0.2bf8098_r6_ad1") && mnemonics("#32770"));
        assert!(!mnemonics("Chrome_RenderWidgetHostHWND") && !mnemonics("HwndWrapper[app;;1]") && !mnemonics("Windows.UI.Core.CoreWindow"));
        let k = |keys: &[u16]| Chord::Keys(keys.iter().map(|k| (*k, false)).collect());
        assert!(types(&k(&[0x44])) && types(&k(&[SHIFT, 0x44])) && types(&k(&[0x35])) && types(&k(&[0xBE])) && types(&Chord::Char('ж')));
        assert!(!types(&k(&[CONTROL, 0x44])) && !types(&k(&[ALT, 0x44])) && !types(&k(&[0x0D])) && !types(&k(&[0x28])) && !types(&k(&[0x20])));
    }

    #[test]
    fn real_input_goes_only_to_the_window_in_front_and_only_where_nothing_is_over_it() {
        assert_eq!(astray(7, 7, Some(7)), None);
        assert_eq!(astray(7, 7, None), None, "a key has no place");
        assert!(astray(7, 8, Some(7)).unwrap().contains("not in front"));
        for other in [8, 0] {   // another app, the taskbar, what covers it; nothing
            assert!(astray(7, 7, Some(other)).unwrap().contains("another window"));
        }
        assert!(switches("Shell_TrayWnd") && !switches("CabinetWClass"));
    }

    #[test]
    fn a_key_for_the_window_in_front_is_one_of_its_keyboard() {
        // a German keyboard, as far as it goes: "@" is Alt Gr and Q
        let find = |c: char| match c {
            'a'..='z' => Some((c.to_ascii_uppercase() as u16, 0)),
            '?' => Some((0xdb, 1)),
            '.' => Some((0xbe, 0)),
            '@' => Some((b'Q'.into(), 6)),
            _ => None,
        };
        let key = |k: &str| chord(k, find);
        let keys = |all: &[u16]| Ok(Chord::Keys(all.iter().map(|k| (*k, false)).collect()));
        assert_eq!(key("ctrl+a"), keys(&[CONTROL, 0x41]));
        assert_eq!(key("ctrl+shift+alt+T"), keys(&[CONTROL, ALT, SHIFT, 0x54]));
        assert_eq!((key("k"), key("?"), key("shift+k")), (keys(&[0x4b]), keys(&[SHIFT, 0xdb]), keys(&[SHIFT, 0x4b])));
        assert_eq!((key("@"), key("ж")), (Ok(Chord::Char('@')), Ok(Chord::Char('ж'))));
        assert!(matches!(key("ctrl+@"), Err(Fail::Other(_))) && matches!(key("ctrl+ж"), Err(Fail::Other(_))));
        assert_eq!((key("shift+enter"), key("backspace")), (keys(&[SHIFT, 0x0d]), keys(&[0x08])));
        assert_eq!((key("delete"), key("shift+End")), (Ok(Chord::Keys(vec![(0x2e, true)])), Ok(Chord::Keys(vec![(SHIFT, false), (0x23, true)]))));
        for k in ["alt+tab", "alt+esc", "ctrl+esc", "ctrl+shift+esc", "win+r", "a+b", ""] {
            assert!(matches!(key(k), Err(Fail::Other(_))), "{k:?}");
        }
        assert_eq!(key("alt+f4"), keys(&[ALT, 0x73]));
    }

    #[test]
    fn a_click_goes_to_the_middle_of_what_is_in_sight() {
        let win = [-500.0, 100.0, 400.0, 300.0];
        assert_eq!(middle([-480.0, 120.0, 41.0, 20.0], win), Some((-460.0, 130.0)));
        assert_eq!(middle([-600.0, 380.0, 140.0, 100.0], win), Some((-480.0, 390.0)), "half of it is outside");
        assert_eq!(middle([0.0, 120.0, 40.0, 20.0], win), None);
    }

    #[test]
    fn only_an_app_of_the_start_menu_is_opened() {
        let of = |path: &str, with: &str| start_id("x", Some((path, with)));
        assert_eq!(of(r"C:\Windows\System32\Notepad.exe", ""), Some("notepad.exe".into()));
        // the same id as the program gets once it runs
        let code = r"\Users\me\AppData\Local\Programs\VS Code\Code.exe";
        assert_eq!(of(&format!("C:{code}"), ""), Some(id_of("x", Some(&format!(r"{DISK}{code}")), &Package::None, false, None)));
        assert!(is_named("code", "Visual Studio Code", &of(&format!("C:{code}"), "").unwrap()));
        for (path, with) in [(r"C:\a\calc.exe", "/x"), (r"\\server\a.exe", ""), (r"C:\a\letter.docx", ""), ("ms-settings:", ""), ("https://a.example/a.exe", ""), (r"C:\.exe", ""), ("", "")] {
            assert_eq!(of(path, with), None, "{path} {with}");
        }
        // what a run built, and the copy that was started of it
        for path in [r"C:\Users\me\.practorum\desk-built\00000000000a\1\Code.exe", r"C:\p\repo\.Practorum\run-1\worktrees\t1\Code.exe", r"D:\state\desk-built\x\1\Code.exe"] {
            assert_eq!(of(path, ""), None, "{path}");
        }
        assert_eq!(start_id("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", None), Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe".into()));
        assert_eq!((start_id("Microsoft.Windows.Explorer", None), start_id("Microsoft.Windows.Explorer", Some(("::{x}", "")))), (Some("explorer.exe".into()), Some("explorer.exe".into())));
        assert_eq!(start_id("Microsoft.Windows.ControlPanel", None), None);

        let e = |name: &str, id: &str| Entry { name: name.into(), id: id.into(), place: "x".into() };
        let all = [e("Notepad", "notepad.exe"), e("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe"), e("Viewer", "a.exe"), e("Viewer", "b.exe"), e("Notes", "notes.exe"), e("Notes again", "notes.exe")];
        let id = |wanted: &str| entry(wanted, &all).map(|e| e.id.as_str());
        assert_eq!((id("Notepad"), id(" notepad "), id("NOTEPAD.EXE"), id("calculator")), (Some("notepad.exe"), Some("notepad.exe"), Some("notepad.exe"), Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe")));
        assert_eq!((id("Notes"), id("notes.exe")), (Some("notes.exe"), Some("notes.exe")));
        assert_eq!(id("Viewer"), None, "which one?");
        for wanted in [r"C:\Windows\notepad.exe", r"\\server\a.exe", "notepad.exe /x", "notepad.exe a.txt", "ms-settings:", "https://a.example", "", " "] {
            assert_eq!(id(wanted), None, "{wanted}");
        }
    }
}
