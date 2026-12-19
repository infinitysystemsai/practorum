// Reading one app: its windows, the controls in them, what is at a point, and what its dialogs say. The risk of an act is
// judged on this, so what was not read whole is an error here and never looks like "nothing there". Going up from what is
// at a point to what takes a press is ported from Executor.swift of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall
// contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::ax::{self, Ax, Frame};
use crate::desk::driver::{AppId, Control, Fail, NO_DIALOG_TEXT};
use crate::desk::risk::is_text;

/// The app an act is in, checked.
pub struct Open<'a> {
    pub app: &'a AppId,
    pub ax: Ax,
    /// Set by `release`: the session ended, whatever runs stops.
    pub ended: Arc<AtomicBool>,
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
    fn whole(&self) -> bool {
        !self.left().is_zero() && self.missed == ax::missed()
    }
    /// Everything up to now was read, in time.
    pub fn check(&self) -> Result<(), Fail> {
        self.o.stopped()?;
        if self.whole() {
            Ok(())
        } else if self.left().is_zero() {
            Err(Fail::Other(format!("{} answers too slowly", self.o.app.name)))
        } else {
            Err(self.o.no_answer())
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
    let name = all.iter().find(|n| n.chars().any(char::is_alphanumeric)).or_else(|| all.iter().find(|n| !n.is_empty())).copied().unwrap_or("");
    // a web page's code name as a label: "sendButton", not "iPhone"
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
}

impl Facts {
    pub fn control(&self, id: String, origin: Frame) -> Control {
        let [x, y, w, h] = self.frame;
        Control { id, role: self.role.clone(), name: self.name.clone(), secure: self.secure, can_press: self.press,
                  frame: [x - origin[0], y - origin[1], w, h] }
    }
    fn is_text(&self) -> bool {
        is_text(&self.control(String::new(), [0.0; 4]))
    }
    /// One line that changes when what the element shows changes.
    fn line(&self, origin: Frame) -> String {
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

pub fn facts(el: &Ax) -> Result<Facts, i32> {
    let mut a = el.many(&["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXPlaceholderValue", "AXIdentifier", "AXPosition",
                          "AXSize", "AXEnabled", "AXSelected", "AXTitleUIElement", "AXChildren"])?.into_iter();
    let mut text = || a.next().and_then(ax::text_of).unwrap_or_default();
    let (role, sub, title, description, placeholder, identifier) = (text(), text(), text(), text(), text(), text());
    let frame = ax::frame_of(a.next(), a.next());
    let state = [a.next(), a.next()].map(|o| o.and_then(ax::num_of).map(|n| n != 0.0));
    let label = a.next().and_then(ax::el_of).filter(|_| title.is_empty() && description.is_empty());
    let kids = a.next().map(ax::els_of).unwrap_or_default();
    let secure = is_secure(&role, &sub);
    let value = if secure || is_holder(&role) { String::new() } else { shown_value(el) };
    let label = label.map(|l| label_text(&l)).unwrap_or_default();
    let name = name_of(&title, &description, &label, &role, &value, &placeholder, &identifier);
    let press = el.actions().iter().any(|a| a == "AXPress");
    Ok(Facts { role, sub, name, secure, press, frame, value, state, kids })
}

/// The facts of one element an act depends on.
pub fn sure_facts(el: &Ax, clock: &Clock) -> Result<Facts, Fail> {
    let f = facts(el);
    clock.check()?;
    f.map_err(|_| Fail::LookAgain)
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

/// The elements under `root`, level by level; true when some are missing.
pub fn tree(root: &Ax, max: usize, clock: &Clock) -> Result<(Vec<Node>, bool), Fail> {
    let mut queue = VecDeque::from([(root.clone(), 0, false, false)]);
    let mut out: Vec<Node> = vec![];
    while let Some((el, up, web, in_field)) = queue.pop_front() {
        clock.o.stopped()?;
        if out.len() >= max || clock.left().is_zero() {
            return Ok((out, true));
        }
        // gone since its parent was read; no answer at all is counted by the clock
        let Ok(mut f) = facts(&el) else { continue };
        let mut kids = std::mem::take(&mut f.kids);
        if matches!(f.role.as_str(), "AXTable" | "AXOutline" | "AXList") {
            let rows = el.els("AXVisibleRows");   // a long list has thousands of rows nobody sees
            if !rows.is_empty() {
                kids = rows;
            }
        }
        let (web, inside, me) = (web || f.role == "AXWebArea", in_field || f.is_text(), out.len());
        if !f.secure {
            queue.extend(kids.into_iter().map(|k| (k, me, web, inside)));
        }
        out.push(Node { el, facts: f, up, web, in_field });
    }
    Ok((out, !clock.whole()))
}

pub struct Up {
    pub el: Ax,
    pub role: String,
    sub: String,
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

pub fn hit(o: &Open, win: &Ax, x: f64, y: f64, clock: &Clock) -> Result<Option<Hit>, Fail> {
    let at = o.ax.at(x, y);
    clock.check()?;
    let Some(at) = at else { return Ok(None) };
    let up = ups(&at, clock)?;
    if up.iter().find(|u| u.role == "AXWindow").is_none_or(|u| u.el != *win) {
        return Err(Fail::LookAgain);   // another window of this app is there now, not the one in the picture
    }
    let (mut control, mut under) = (None, vec![]);
    for u in up.into_iter().take_while(|u| !matches!(u.role.as_str(), "AXWindow" | "AXSheet" | "AXWebArea")) {
        let f = sure_facts(&u.el, clock)?;
        if f.press || f.is_text() {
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
    pub lines: HashMap<Ax, String>,
    /// Something in the window is missing from this reading.
    pub cut: bool,
    pub focus: Option<Ax>,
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
            let me = std::process::id() as i32;
            // layers from 20 up are the Dock, the menu bar and see-through overlays
            let above: Vec<Frame> = shown[..i].iter()
                .filter(|w| (0..20).contains(&w.layer) && w.alpha > 0.95 && (w.pid != me || w.layer == 0)).map(|w| w.frame).collect();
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
        lines.insert(w.clone(), w.text("AXTitle").unwrap_or_default());
        if w.flag("AXModal") == Some(true) {
            modal.push(w);
        }
    }
    clock.check()?;
    let win = window(o, clock);
    clock.check()?;
    let (nodes, cut) = match &win {
        Ok(w) => tree(&w.el, max, clock)?,
        Err(_) => (vec![], false),
    };
    if o.ax.is_hung() {
        return Err(o.no_answer());
    }
    let origin = win.as_ref().map_or([0.0; 4], |w| w.frame);
    lines.extend(nodes.iter().map(|n| (n.el.clone(), n.facts.line(origin))));
    let focus = o.focus();
    Ok(Snap { win, modal, nodes, lines, cut: cut || !clock.whole(), focus })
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
    let place: HashMap<&Ax, usize> = snap.nodes.iter().enumerate().map(|(i, n)| (&n.el, i)).collect();
    let (mut done, mut said, mut out) = (HashSet::new(), HashSet::new(), vec![]);
    for d in around.chain(&front).chain(&snap.modal).chain(in_window) {
        if done.contains(d) {
            continue;   // inside one that was read
        }
        let read;
        let (nodes, root) = match place.get(d) {
            Some(i) => (&snap.nodes, *i),
            None => {
                let (nodes, cut) = tree(d, max, clock)?;
                if cut {
                    clock.check()?;
                    return Err(Fail::Other("a dialog is open that has too much in it to read".into()));
                }
                if nodes.is_empty() {
                    return Err(Fail::LookAgain);
                }
                read = nodes;
                (&read, 0)
            }
        };
        // a parent always comes before what is in it
        let (mut inside, mut labels) = (vec![false; nodes.len()], vec![false; nodes.len()]);
        for (i, n) in nodes.iter().enumerate().skip(root) {
            inside[i] = i == root || inside[n.up];
            if !inside[i] {
                continue;
            }
            done.insert(n.el.clone());
            let label = n.facts.role == "AXStaticText" && !n.in_field;
            // macOS names every sheet "alert" or "dialog"
            let title = i == root && n.facts.role != "AXSheet";
            let text = if label && !n.facts.value.trim().is_empty() { n.facts.value.trim() } else { n.facts.name.as_str() };
            if (label || title) && !text.is_empty() {
                labels[i] = label;
                if said.insert(text.to_string()) {
                    out.push(text.to_string());
                }
            }
        }
        for (i, n) in nodes.iter().enumerate().skip(root).rev().filter(|(i, _)| inside[*i]) {
            if labels[i] {
                labels[n.up] = true;
            } else if (i == root || is_dialog(&n.facts.role, &n.facts.sub)) && said.insert(NO_DIALOG_TEXT.into()) {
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
