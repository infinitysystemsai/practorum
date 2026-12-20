// The pure rules of the Windows driver. Built in the tests of every system, so nothing in here may call the system.
// Which window of a Store app is its own is ported from winlist.rs, and what counts as a dialog from uia.rs, of the Windows
// client of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::collections::HashSet;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::desk::driver::{Act, Control, Fail, Target, NO_DIALOG_TEXT};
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
    const DISK: &str = r"\device\harddiskvolume";
    let path = path.to_lowercase();
    let name = path.strip_prefix(DISK)?.trim_start_matches(|c: char| c.is_ascii_digit()).strip_prefix('\\')?.rsplit('\\').next()?;
    (!name.is_empty()).then(|| name.to_string())
}

/// The id of an app, "" when it is not sure. `path`: of its program, as `file_name` takes it. `console`: it has a window of a
/// console, where every program looks the same.
pub fn id_of(name: &str, path: Option<&str>, package: &Package, console: bool) -> String {
    let Some((path, file)) = path.and_then(|p| Some((p, file_name(p)?))).filter(|_| !console) else { return String::new() };
    match package {
        Package::None => file,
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
    let (wanted, file) = (wanted.to_lowercase(), file.to_lowercase());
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

/// How a picture lies on the screen: the place of the window, and how many pixels of the picture one of the screen is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub frame: Frame,
    pub scale: f64,
}

impl Default for View {
    fn default() -> View {
        View { frame: Frame::default(), scale: 1.0 }
    }
}

impl View {
    pub fn to_picture(&self, [x, y, w, h]: Frame) -> Frame {
        [x - self.frame[0], y - self.frame[1], w, h].map(|n| n * self.scale)
    }
    /// None: the point is outside of the picture.
    pub fn to_screen(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let (x, y) = (x / self.scale, y / self.scale);
        ((0.0..self.frame[2]).contains(&x) && (0.0..self.frame[3]).contains(&y)).then(|| (self.frame[0] + x, self.frame[1] + y))
    }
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
    pub fn new(raw: Raw, parent: Option<(usize, &Node)>) -> Node {
        let role = role(&raw, parent.map(|p| p.1));
        let (web, in_field) = parent.map_or((false, false), |(_, p)| (p.web || p.role == "AXWebArea", p.in_field || p.is_text()));
        Node { role, name: name(&raw), up: parent.map_or(0, |p| p.0), web, in_field, raw, cut: false, default: false }
    }
    pub fn press(&self) -> bool {
        use kind::*;
        let can = self.raw.can;
        // almost everything has an old default action, also what is no control at all
        let old = can.default && matches!(self.raw.kind, BUTTON | SPLIT_BUTTON | CHECK_BOX | RADIO_BUTTON | LINK | LIST_ITEM | TREE_ITEM | MENU_ITEM | TAB_ITEM | DATA_ITEM | HEADER_ITEM);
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
    pub fn control(&self, id: String, view: &View) -> Control {
        Control { id, role: self.role.into(), name: self.name.clone(), secure: self.raw.password, can_press: self.press(), frame: view.to_picture(self.raw.frame) }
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
    /// The control that takes the keys of this window.
    pub focus: Option<usize>,
    pub view: View,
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
        // in an open dialog nothing under it can be meant
        let dialog = (1..self.nodes.len()).rev().find(|i| self.nodes[*i].is_dialog() && here(&self.nodes[*i])).unwrap_or(0);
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
    /// control is what it was when it was seen. A point is one of the picture.
    pub fn find(&self, act: &Act, looked: &[Looked]) -> Result<(Option<usize>, Target), Fail> {
        let n = |i: usize| &self.nodes[i];
        let (control, mut under) = match act {
            Act::Press(id) | Act::SetText(id, _) | Act::Scroll(Some(id), ..) => {
                let then = looked.iter().find(|l| l.control.id == *id).ok_or(Fail::LookAgain)?;
                let i = self.nodes.iter().position(|n| n.raw.key == then.key).ok_or(Fail::LookAgain)?;
                // a page's name is its title and changes all the time; scrolling it is the same act whatever it is called
                let scroll = matches!(act, Act::Scroll(..)) && n(i).role == "AXWebArea";
                if n(i).raw.pid != then.pid || (!scroll && !then.control.same(&n(i).control(id.clone(), &self.view))) {
                    return Err(Fail::LookAgain);
                }
                (Some(i), vec![])
            }
            Act::Click(x, y) => {
                let (x, y) = self.view.to_screen(*x, *y).ok_or_else(|| Fail::Other("that point is outside the picture".into()))?;
                self.at(x, y).map_or((None, vec![]), |i| self.hit(i))
            }
            Act::Type(_) | Act::Key(_) => match self.focus {
                Some(i) if !is_holder(n(i).role) => (Some(i), vec![]),
                Some(i) if presses(act) && n(i).press() => (None, vec![i]),   // a row: no known control, but Space presses it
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
            n(i).control(id.unwrap_or_else(|| format!("at-{}", key())), &self.view)
        };
        let target = Target { control: control.map(known), under: under.into_iter().map(known).collect(), default: default.map(known),
                              dialog: self.dialog(), partial: self.partial, unsaid };
        Ok((control, target))
    }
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
        let none = |path: &str| id_of("x", Some(path), &Package::None, false);
        assert_eq!(none(&format!(r"{DISK}\Windows\System32\NOTEPAD.EXE")), "notepad.exe");
        assert_eq!(none(r"\Device\HarddiskVolume12\a b\Code.exe"), "code.exe");
        for path in [r"\Device\Mup\wsl.localhost\Ubuntu\usr\bin\app.exe", r"\Device\Mup\;LanmanRedirector\;Z:0001\server\share\app.exe", r"\Device\CdRom0\app.exe",
                     r"C:\Windows\notepad.exe", r"\\server\share\app.exe", r"\Device\HarddiskVolume3\", r"\Device\HarddiskVolumeX\app.exe", ""] {
            assert_eq!(none(path), "", "{path}");
        }
        assert_eq!(id_of("x", None, &Package::None, false), "", "not readable");
        assert_eq!(id_of("x", Some(&format!(r"{DISK}\a.exe")), &Package::None, true), "", "a window of a console");
        assert_eq!(id_of("x", Some(&format!(r"{DISK}\a.exe")), &Package::Unknown, false), "");
    }

    #[test]
    fn a_package_vouches_only_for_what_is_in_its_folder_and_may_be_used() {
        let folder = format!(r"{DISK}\Program Files\WindowsApps\Maker.App_1.0_x64__abc");
        let p = |folder: &str| Package::In { family: "Maker.App_abc".into(), folder: folder.into() };
        let id = |name: &str, path: String| id_of(name, Some(&path), &p(&folder), false);
        assert_eq!(id("App", format!(r"{folder}\sub\App.exe")), "Maker.App_abc");
        assert_eq!(id("App", format!(r"{}\App.exe", folder.to_uppercase().replace("DEVICE", "Device"))), "Maker.App_abc");
        assert_eq!(id("App", format!(r"{DISK}\Windows\System32\App.exe")), "", "outside");
        assert_eq!(id("App", format!(r"{folder}2\App.exe")), "", "a folder that only begins like it");
        for file in ["cmd.exe", "pwsh.exe", "python.exe", "WindowsTerminal.exe", "ubuntu.exe"] {
            assert_eq!(id("App", format!(r"{folder}\{file}")), "", "{file}");
        }
        assert_eq!(id("PowerShell 7", format!(r"{folder}\App.exe")), "");
        assert_eq!(id_of("App", Some(&format!(r"{DISK}\App.exe")), &p(""), false), "", "the folder is not known");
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
    fn a_point_of_a_smaller_picture_is_the_same_place_on_the_screen() {
        for scale in [1.0, 0.5, 1.0 / 1.5, 0.37] {
            let view = View { frame: [-100.0, 40.0, 3840.0, 2160.0], scale };
            let there = [1500.0, 900.0, 120.0, 30.0];
            let [x, y, w, h] = view.to_picture(there);
            assert!((w - 120.0 * scale).abs() < 1e-9 && (x - 1600.0 * scale).abs() < 1e-9, "{scale}");
            let (sx, sy) = view.to_screen(x + w / 2.0, y + h / 2.0).unwrap();
            assert!((sx - 1560.0).abs() < 1e-6 && (sy - 915.0).abs() < 1e-6, "{scale}");
            assert_eq!(view.to_screen(3840.0 * scale + 1.0, 5.0), None);
            assert_eq!(view.to_screen(-1.0, 5.0), None);
        }
        let mut t = buttons();
        t.view.scale = 0.5;
        let hit = t.find(&Act::Click(15.0, 10.0), &look(&t)).unwrap().1.control.unwrap();
        assert_eq!((hit.name.as_str(), hit.frame), ("Delete", [5.0, 5.0, 40.0, 10.0]));
        assert!(matches!(t.find(&Act::Click(260.0, 5.0), &[]), Err(Fail::Other(_))));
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
    const INVOKE: Can = Can { invoke: true, toggle: false, select: false, expand: false, default: false, scroll: false, write: false };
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
        Tree { nodes, view: View { frame: [0.0, 0.0, 500.0, 500.0], scale: 1.0 }, ..Default::default() }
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
        t.nodes.iter().enumerate().map(|(i, n)| Looked { control: n.control(format!("1-{i}"), &t.view), key: n.raw.key.clone(), pid: n.raw.pid }).collect()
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
        assert!(matches!(risk(System::Windows, &Act::Press("1-1".into()), &target, Effect::None, "x.exe"), Risk::Risky(_)));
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
        assert!(matches!(risk(System::Windows, &ok, &t.find(&ok, &look(&t)).unwrap().1, Effect::None, "x.exe"), Risk::Risky(_)));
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
}
