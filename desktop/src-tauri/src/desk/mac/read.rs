// Reading one app: its windows, the controls in them, what is at a point, and what its dialogs say. The risk of an act is
// judged on this, so what was not read is an error or a mark (`partial`) and never looks like "nothing there". Going up from what is
// at a point to what takes a press is ported from Executor.swift of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall
// contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::ax::{self, Ax, Frame};
use crate::desk::evidence::VALUE;
use super::REFRESH;
use crate::desk::driver::{AppId, Control, Driver, Fail, NO_DIALOG_TEXT};
use crate::desk::risk::is_text;

/// The app an act is in, checked.
pub struct Open<'a> {
    pub app: &'a AppId,
    pub ax: Ax,
    /// Set by `release`: the session ended, whatever runs stops.
    pub ended: Arc<AtomicBool>,
    pub since: Instant,
    /// Where the pointer was then.
    pub pointer: Option<(f64, f64)>,
    /// What tells of the user: the driver itself.
    pub user: &'a dyn Driver,
}

impl Open<'_> {
    pub fn stopped(&self) -> Result<(), Fail> {
        if self.ended.load(Relaxed) { Err(stopped()) } else { Ok(()) }
    }
    pub fn no_answer(&self) -> Fail {
        Fail::Other(format!("{} does not answer", self.app.name))
    }
    pub fn focus(&self) -> Option<Ax> {
        self.ax.el("AXFocusedUIElement")
    }
    /// The focus an act depends on: not readable is not "no focus".
    pub fn sure_focus(&self, clock: &Clock) -> Result<Option<Ax>, Fail> {
        let odd = ax::odd();
        let el = self.focus();
        clock.check()?;
        if odd == ax::odd() { Ok(el) } else { Err(Fail::LookAgain) }
    }
    pub fn clock(&self, limit: Duration) -> Clock<'_> {
        Clock { o: self, until: Instant::now() + limit, missed: ax::missed() }
    }
}

pub fn stopped() -> Fail {
    Fail::Other("stopped".into())
}

/// One reading: how long it may take, the Stop of its session, and whether every question in it was answered. It belongs
/// to the thread that made it.
pub struct Clock<'a> {
    o: &'a Open<'a>,
    until: Instant,
    missed: u32,
}

impl Clock<'_> {
    pub fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }
    fn answered(&self) -> bool {
        self.missed == ax::missed()
    }
    /// Everything up to now was read, in time.
    pub fn check(&self) -> Result<(), Fail> {
        self.o.stopped()?;
        if !self.answered() {
            Err(self.o.no_answer())
        } else if self.left().is_zero() {
            Err(Fail::Other(format!("{} answers too slowly", self.o.app.name)))
        } else {
            Ok(())
        }
    }
}

/// Whether no part of `win` that lies on a screen is left uncovered by the windows above it.
pub fn covered(win: Frame, screens: &[Frame], above: &[Frame]) -> bool {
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

/// An identifier as words, since the risk rules read words: "sendButton" → "send button". "" when it says nothing.
pub fn words(id: &str) -> String {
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

/// Never the text of a field: the value counts only where it is what the control shows as its own name. Not cut to a
/// length: the risk rules must see all of it, so whoever shows it cuts it.
pub fn name_of(title: &str, description: &str, label: &str, role: &str, value: &str, placeholder: &str, identifier: &str) -> String {
    let value = if matches!(role, "AXButton" | "AXLink" | "AXPopUpButton" | "AXMenuButton" | "AXStaticText") { value } else { "" };
    let id = words(identifier);
    let all = [title, description, label, value, placeholder, &id].map(str::trim);
    said(all.iter().find(|n| n.chars().any(char::is_alphanumeric)).or_else(|| all.iter().find(|n| !n.is_empty())).copied().unwrap_or(""))
}

/// For a control that did not say its description: everything else that names it, since a risky word may be in any of it.
pub fn all_names(title: &str, label: &str, placeholder: &str, identifier: &str) -> String {
    [said(title), said(label), said(placeholder), words(identifier)].join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

// A web page's code name as a label, as words: "sendButton", not "iPhone".
fn said(name: &str) -> String {
    let name = name.trim();
    let code = name.chars().all(char::is_alphanumeric)
        && name.chars().take(2).all(char::is_lowercase)
        && name.chars().any(char::is_uppercase);
    if code { words(name) } else { name.into() }
}

// Roles that only hold others: their value says nothing, and a point or the focus on one is on no known control.
const HOLDERS: &[&str] = &["AXApplication", "AXWindow", "AXSheet", "AXDrawer", "AXPopover", "AXGroup", "AXScrollArea", "AXWebArea",
    "AXSplitGroup", "AXLayoutArea", "AXToolbar", "AXTabGroup", "AXList", "AXTable", "AXOutline", "AXBrowser", "AXRow", "AXUnknown"];

pub fn is_holder(role: &str) -> bool {
    HOLDERS.contains(&role)
}

/// What one element says about itself. The text of a secure field is never read.
#[derive(Clone)]
pub struct Facts {
    pub role: String,
    sub: String,
    name: String,
    pub secure: bool,
    pub press: bool,
    pub frame: Frame,
    pub value: String,
    state: [Option<bool>; 2],
    kids: Vec<Ax>,
    /// It gave an odd answer for one of these, so that one is empty here.
    odd: bool,
    /// A text area that gave no description and did not say why: its name is all that else names it. Enough to write in it,
    /// not to press it or what it is in.
    pub unsaid: bool,
}

impl Facts {
    pub fn control(&self, id: String, origin: Frame) -> Control {
        let [x, y, w, h] = self.frame;
        Control { id, role: self.role.clone(), name: self.name.clone(), secure: self.secure, can_press: self.press,
                  frame: [x - origin[0], y - origin[1], w, h] }
    }
    pub fn is_text(&self) -> bool {
        is_text(&self.control(String::new(), [0.0; 4]))
    }
    /// A group without a name shows nothing itself; it comes and goes with the focus and the pointer. An area that says its
    /// description only sometimes would look changed.
    fn says(&self) -> bool {
        !self.odd && !self.unsaid && !(matches!(self.role.as_str(), "AXGroup" | "AXUnknown") && self.name.is_empty())
    }
    /// One line that changes when what the element shows changes.
    fn line(&self, origin: Frame) -> String {
        let [x, y, w, h] = self.frame;
        format!("{} {:?} {:?} {:.0} {:.0} {w:.0} {h:.0}{VALUE}{}", self.role, self.name, self.state, x - origin[0], y - origin[1], self.value)
    }
}

fn is_secure(role: &str, sub: &str) -> bool {
    role == "AXSecureTextField" || sub == "AXSecureTextField"
}

fn is_dialog(role: &str, sub: &str) -> bool {
    matches!(role, "AXSheet" | "AXPopover")
        || matches!(sub, "AXDialog" | "AXSystemDialog" | "AXApplicationDialog" | "AXApplicationAlertDialog")
}

pub fn facts(el: &Ax) -> Result<Facts, i32> {
    let odd = ax::odd();
    let a = el.many(&["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXPlaceholderValue", "AXIdentifier", "AXPosition",
                      "AXSize", "AXEnabled", "AXSelected", "AXTitleUIElement", "AXChildren"])?;
    let unsaid = ax::failed(&a[3]);
    let mut a = a.into_iter();
    let mut text = || a.next().and_then(ax::text_of).unwrap_or_default();
    let (role, sub, title, description, placeholder, identifier) = (text(), text(), text(), text(), text(), text());
    let frame = ax::frame_of(a.next(), a.next());
    let state = [a.next(), a.next()].map(|o| o.and_then(ax::num_of).map(|n| n != 0.0));
    let label = a.next().and_then(ax::el_of).filter(|_| unsaid || (title.is_empty() && description.is_empty()));
    let kids = a.next().map(ax::els_of).unwrap_or_default();
    let secure = is_secure(&role, &sub);
    let value = if secure || is_holder(&role) { String::new() } else { shown_value(el) };
    let label = label.map(|l| label_text(&l)).unwrap_or_default();
    let name = if unsaid { all_names(&title, &label, &placeholder, &identifier) } else {
        name_of(&title, &description, &label, &role, &value, &placeholder, &identifier)
    };
    let press = el.actions().iter().any(|a| a == "AXPress");
    Ok(Facts { role, sub, name, secure, press, frame, value, state, kids, odd: odd != ax::odd(), unsaid })
}

/// The facts of one element an act depends on: all of them or an error.
pub fn sure_facts(el: &Ax, clock: &Clock) -> Result<Facts, Fail> {
    let f = facts(el);
    clock.check()?;
    f.ok().filter(|f| !f.odd).ok_or(Fail::LookAgain)
}

// Only for an element known not to be secure.
fn shown_value(el: &Ax) -> String {
    let Ok(v) = el.get("AXValue") else { return String::new() };
    ax::text_of(v.clone()).or_else(|| ax::num_of(v).map(|n| n.to_string())).unwrap_or_default()
}

// The label a control names as its own. Only a static text's value is a label; any other value is content.
fn label_text(el: &Ax) -> String {
    if el.text("AXRole").as_deref() == Some("AXStaticText") { shown_value(el) } else { el.text("AXTitle").unwrap_or_default() }
}

#[derive(Clone)]
pub struct Node {
    pub el: Ax,
    pub facts: Facts,
    /// Its parent's place in the list.
    up: usize,
    /// Inside a web page.
    pub web: bool,
    /// Inside a text field: content, not a label.
    in_field: bool,
}

pub struct Tree {
    nodes: Vec<Node>,
    /// Elements that were gone, or said so, when they were asked.
    unread: Vec<Ax>,
    /// Too large, or too slow for the time there was.
    partial: bool,
}

/// The elements under `root`, level by level, until only `keep` of the time is left.
fn tree(root: &Ax, max: usize, keep: Duration, clock: &Clock) -> Result<Tree, Fail> {
    let mut queue = VecDeque::from([(root.clone(), 0, false, false)]);
    let mut t = Tree { nodes: vec![], unread: vec![], partial: false };
    while let Some((el, up, web, in_field)) = queue.pop_front() {
        clock.o.stopped()?;
        if t.nodes.len() >= max || clock.left() <= keep {
            t.partial = true;
            break;
        }
        let Ok(mut f) = facts(&el) else {
            t.unread.push(el);
            continue;
        };
        let mut kids = std::mem::take(&mut f.kids);
        if matches!(f.role.as_str(), "AXTable" | "AXOutline" | "AXList") {
            let rows = el.els("AXVisibleRows");   // a long list has thousands of rows nobody sees
            if !rows.is_empty() {
                kids = rows;
            }
        }
        let (web, inside, me) = (web || f.role == "AXWebArea", in_field || f.is_text(), t.nodes.len());
        if !f.secure {
            queue.extend(kids.into_iter().map(|k| (k, me, web, inside)));
        }
        t.nodes.push(Node { el, facts: f, up, web, in_field });
    }
    Ok(t)
}

/// An element and everything in it, itself first; a parent always comes before what is in it. Whole, or an error.
fn part(el: &Ax, s: &Snap, max: usize, clock: &Clock) -> Result<Vec<Node>, Fail> {
    let Some(root) = s.nodes.iter().position(|n| n.el == *el).filter(|_| !s.partial) else {
        let t = tree(el, max, Duration::ZERO, clock)?;
        clock.check()?;
        if t.partial {
            return Err(Fail::Other("there is too much in it to read".into()));
        }
        return if t.nodes.is_empty() || !t.unread.is_empty() { Err(Fail::LookAgain) } else { Ok(t.nodes) };
    };
    let mut place = vec![None; s.nodes.len()];
    place[root] = Some(0);
    let mut out = vec![Node { up: 0, ..s.nodes[root].clone() }];
    for (i, n) in s.nodes.iter().enumerate().skip(root + 1) {
        if let Some(up) = place[n.up] {
            place[i] = Some(out.len());
            out.push(Node { up, ..n.clone() });
        }
    }
    Ok(out)
}

/// What a control says besides its own name: the labels, pictures and named things in it, and what did not say its name.
pub fn inside(el: &Ax, f: &Facts, s: &Snap, max: usize, clock: &Clock) -> Result<Vec<(Ax, Facts)>, Fail> {
    if f.secure {
        return Ok(vec![]);
    }
    let all: Vec<Node> = part(el, s, max, clock)?.into_iter().skip(1).filter(|n| !n.in_field).collect();
    if all.iter().any(|n| n.facts.odd) {
        return Err(Fail::LookAgain);
    }
    let says = |n: &Node| n.facts.role == "AXImage" || n.facts.unsaid || !n.facts.name.is_empty();
    Ok(all.into_iter().filter(says).map(|n| (n.el, n.facts)).collect())
}

pub struct Up {
    pub el: Ax,
    pub role: String,
    sub: String,
}

/// The chain from the outermost password field on, if there is one: nothing in it may be asked what it shows.
pub fn out_of_secure(mut up: Vec<Up>) -> Vec<Up> {
    let field = up.iter().rposition(|u| is_secure(&u.role, &u.sub)).unwrap_or(0);
    up.drain(..field);
    up
}

/// The element and everything that holds it, from the inside out, up to its window. A chain that does not get there is an
/// error: a dialog may be in the part that is missing.
pub fn ups(el: &Ax, clock: &Clock) -> Result<Vec<Up>, Fail> {
    let (mut out, mut at) = (vec![], el.clone());
    while out.len() < 200 {
        clock.check()?;
        let a = at.many(&["AXRole", "AXSubrole", "AXParent"]);
        clock.check()?;
        let mut a = a.map_err(|_| Fail::LookAgain)?.into_iter();
        let (role, sub) = (a.next().and_then(ax::text_of).unwrap_or_default(), a.next().and_then(ax::text_of).unwrap_or_default());
        let parent = a.next().and_then(ax::el_of);
        let top = matches!(role.as_str(), "AXWindow" | "AXApplication");
        out.push(Up { el: at, role, sub });
        match parent {
            _ if top => return Ok(out),
            Some(p) => at = p,
            None => return Err(Fail::LookAgain),
        }
    }
    Err(Fail::Other("what is there is nested too deep to read".into()))
}

/// What is at a point: the control a click there reaches, if it is known, and everything else on the way up to it.
pub struct Hit {
    pub at: Ax,
    pub control: Option<(Ax, Facts)>,
    pub under: Vec<(Ax, Facts)>,
}

/// What an app says about a point. Chromium answers at once, with what it found for an earlier question or with a guess from the
/// boxes of the page, where the text under a fixed header counts as on top of it. Only then it looks, and the next answer is true.
/// shortcut: nothing tells when it has looked; if a busy page needs longer than REFRESH, ask until the answer stays the same.
fn settled<T>(web: bool, ask: impl Fn() -> T) -> T {
    if web {
        ask();
        sleep(REFRESH);
    }
    ask()
}

/// `web`: the app shows web pages.
pub fn hit(o: &Open, win: &Ax, (x, y): (f64, f64), web: bool, clock: &Clock) -> Result<Option<Hit>, Fail> {
    let at = settled(web, || o.ax.at(x, y));
    clock.check()?;
    let Some(at) = at else { return Ok(None) };
    let up = ups(&at, clock)?;
    if up.iter().find(|u| u.role == "AXWindow").is_none_or(|u| u.el != *win) {
        return Err(Fail::LookAgain);   // another window of this app is there now, not the one in the picture
    }
    let (mut control, mut under) = (None, vec![]);
    for u in out_of_secure(up).into_iter().take_while(|u| !matches!(u.role.as_str(), "AXWindow" | "AXSheet" | "AXWebArea")) {
        let f = sure_facts(&u.el, clock)?;
        if f.press || f.is_text() {
            if f.is_text() {
                under.clear();   // what is written in it, no label
            }
            control = Some((u.el, f));
            break;
        }
        under.push((u.el, f));
    }
    if control.is_none() {
        let first = under.iter().position(|(_, f)| !is_holder(&f.role));
        control = first.map(|i| under.remove(i));
    }
    Ok(Some(Hit { at, control, under }))
}

#[derive(Clone)]
pub struct Win {
    pub el: Ax,
    pub wid: u32,
    pub frame: Frame,
    pub covered: bool,
}

/// One reading of the app.
pub struct Snap {
    pub win: Result<Win, Fail>,
    modal: Vec<Ax>,
    pub nodes: Vec<Node>,
    /// What each element and each window title says, to tell whether an act changed something.
    /// None: it is there and shows nothing, or did not say.
    pub lines: HashMap<Ax, Option<String>>,
    /// The window has too much in it to read whole, or is too slow, or something in it was gone each time it was asked.
    pub partial: bool,
    /// Something did not answer: what is in it is not known at all.
    pub cut: bool,
    /// None: not readable, which is not "no focus".
    pub focus: Option<Option<Ax>>,
}

impl Snap {
    /// Something of a web page was read, and not only the frame it stands in.
    pub fn has_page(&self) -> bool {
        self.nodes.iter().any(|n| n.web && n.facts.role != "AXWebArea")
    }
    /// Whether what is missing from one of the two readings, or new in it, came or went between them.
    pub fn comparable(&self, now: &Snap) -> bool {
        !(self.cut || self.partial || now.cut || now.partial)
    }
}

/// The window an agent works in: the focused one, else the main one, else the first on the screen.
pub fn window(o: &Open, clock: &Clock) -> Result<Win, Fail> {
    let all = o.ax.els("AXWindows");
    clock.check()?;   // the first question to an app: whether it answers at all
    if o.ax.flag("AXHidden") == Some(true) {
        return Err(Fail::Minimized);
    }
    // while a sheet is open it is the focused window; the window is what holds it
    let focused = o.ax.el("AXFocusedWindow").map(|w| ups(&w, clock)).transpose()?.and_then(|mut u| u.pop()).map(|u| u.el);
    let shown = ax::windows();
    let mut minimized = false;
    for el in focused.into_iter().chain(o.ax.el("AXMainWindow")).chain(all) {
        clock.check()?;
        if el.flag("AXMinimized") == Some(true) {
            minimized = true;
            continue;
        }
        let f = el.frame();
        // no public call gives the window server's number of an element: the same place and size of the same process, and
        // the title when that fits more than one
        let mut same: Vec<usize> = (0..shown.len())
            .filter(|i| shown[*i].pid == o.app.pid && shown[*i].frame.iter().zip(f).all(|(a, b)| (a - b).abs() < 2.0)).collect();
        if same.len() > 1 {
            let title = el.text("AXTitle").unwrap_or_default();
            if let Some(i) = same.iter().position(|i| shown[*i].title == title) {
                same = vec![same[i]];
            }
        }
        if let Some(i) = same.first().copied().filter(|_| f[2] > 1.0 && f[3] > 1.0) {
            clock.check()?;
            // layers from 20 up are the Dock, the menu bar and see-through overlays
            let above: Vec<Frame> = shown[..i].iter()
                .filter(|w| (0..20).contains(&w.layer) && w.alpha > 0.95).map(|w| w.frame).collect();
            return Ok(Win { el, wid: shown[i].wid, frame: f, covered: covered(f, &ax::displays(), &above) });
        }
    }
    clock.check()?;
    Err(if minimized { Fail::Minimized } else { Fail::Other(format!("{} has no window on this screen", o.app.name)) })
}

pub fn snap(o: &Open, max: usize, clock: &Clock) -> Result<Snap, Fail> {
    let all = o.ax.els("AXWindows");
    let (mut modal, mut lines) = (vec![], HashMap::new());
    for w in all {
        clock.check()?;
        let odd = ax::odd();
        let title = w.text("AXTitle").unwrap_or_default();
        lines.insert(w.clone(), (odd == ax::odd()).then_some(title));
        if w.flag("AXModal") == Some(true) {
            modal.push(w);
        }
    }
    clock.check()?;
    let win = window(o, clock);
    clock.check()?;
    // a window too large to read still leaves time for what the act hits and for an open dialog
    let read = |w: &Win| tree(&w.el, max, clock.left() / 3, clock);
    let Tree { nodes, unread, partial } = match &win {
        Ok(w) => {
            let t = read(w)?;
            // an element that went away while the window was read is not in the next reading
            if t.unread.is_empty() || t.partial || !clock.answered() { t } else { read(w)? }
        }
        Err(_) => Tree { nodes: vec![], unread: vec![], partial: false },
    };
    let partial = partial || !unread.is_empty();
    if o.ax.is_hung() {
        return Err(o.no_answer());
    }
    let origin = win.as_ref().map_or([0.0; 4], |w| w.frame);
    lines.extend(nodes.iter().map(|n| (n.el.clone(), n.facts.says().then(|| n.facts.line(origin)))));
    lines.extend(unread.into_iter().map(|e| (e, None)));
    let odd = ax::odd();
    let focus = o.focus();
    let focus = (odd == ax::odd()).then_some(focus);
    Ok(Snap { win, modal, nodes, lines, partial, cut: !clock.answered(), focus })
}

/// The text of every dialog the control is in or that is open in the window: titles and labels, not buttons and not what
/// was typed. "" only when there is no dialog. `chain`: from the control up to its window.
pub fn dialog(o: &Open, chain: &[Up], snap: &Snap, max: usize, clock: &Clock) -> Result<String, Fail> {
    // read again, a sheet may have opened since the window was read
    let front = match o.ax.el("AXFocusedWindow") {
        Some(w) => ups(&w, clock)?.into_iter().next().filter(|u| is_dialog(&u.role, &u.sub)).map(|u| u.el),
        None => None,
    };
    let in_window = snap.nodes.iter().filter(|n| is_dialog(&n.facts.role, &n.facts.sub)).map(|n| &n.el);
    let around = chain.iter().rev().filter(|u| is_dialog(&u.role, &u.sub)).map(|u| &u.el);   // the outermost first
    let (mut done, mut said, mut out) = (HashSet::new(), HashSet::new(), vec![]);
    for d in around.chain(&front).chain(&snap.modal).chain(in_window) {
        if done.contains(d) {
            continue;   // inside one that was read
        }
        let nodes = part(d, snap, max, clock)?;
        let mut labels = vec![false; nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            done.insert(n.el.clone());
            let label = n.facts.role == "AXStaticText" && !n.in_field;
            // macOS names every sheet "alert" or "dialog"
            let title = i == 0 && n.facts.role != "AXSheet";
            if (label || title) && n.facts.odd {
                return Err(Fail::LookAgain);
            }
            let text = if label && !n.facts.value.trim().is_empty() { n.facts.value.trim() } else { n.facts.name.as_str() };
            if (label || title) && !text.is_empty() {
                labels[i] = label;
                if said.insert(text.to_string()) {
                    out.push(text.to_string());
                }
            }
        }
        for (i, n) in nodes.iter().enumerate().rev() {
            if labels[i] {
                labels[n.up] = true;
            } else if (i == 0 || is_dialog(&n.facts.role, &n.facts.sub)) && said.insert(NO_DIALOG_TEXT.into()) {
                out.push(NO_DIALOG_TEXT.into());
            }
        }
    }
    clock.check()?;
    Ok(out.join(" "))
}

/// The button Return presses: of the window in front, and of the one the focus is in.
pub fn default_button(o: &Open, chain: &[Up], clock: &Clock) -> Result<Option<(Ax, Facts)>, Fail> {
    let front = o.ax.el("AXFocusedWindow");
    let around = chain.iter().find(|u| matches!(u.role.as_str(), "AXWindow" | "AXSheet")).map(|u| u.el.clone());
    let mut found: Vec<Ax> = vec![];
    for w in front.into_iter().chain(around) {
        found.extend(w.el("AXDefaultButton").filter(|b| !found.contains(b)));
    }
    clock.check()?;
    if found.len() > 1 {
        return Err(Fail::Other("two windows have a button that Return presses".into()));
    }
    let Some(b) = found.pop() else { return Ok(None) };
    let f = sure_facts(&b, clock)?;
    Ok(Some((b, f)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_web_page_says_first_about_a_point_is_not_believed() {
        // as Chromium does it: the question starts the real search, and the answer is from before it
        let asked = std::cell::Cell::new(None::<Instant>);
        let page = || match asked.get() {
            Some(at) if at.elapsed() >= Duration::from_millis(20) => "the button in the header",
            _ => {
                asked.set(asked.get().or(Some(Instant::now())));
                "the text under the header"
            }
        };
        assert_eq!(settled(true, page), "the button in the header");
        let times = std::cell::Cell::new(0);
        settled(false, || times.set(times.get() + 1));
        assert_eq!(times.get(), 1, "a native app looks before it answers");
    }

    #[test]
    fn a_text_area_that_did_not_say_its_description_is_no_evidence() {
        let f = |unsaid| Facts { role: "AXTextArea".into(), sub: String::new(), name: "Note".into(), secure: false, press: false, frame: [0.0; 4],
                                 value: "a".into(), state: [None; 2], kids: vec![], odd: false, unsaid };
        assert!(f(false).says() && !f(true).says(), "its name may be another one only because of that");
    }
}
