// Reading one app over the accessibility bus: its windows, the controls in them, and what its dialogs say. The risk of an act
// is judged on this, so what was not read is an error or a mark (`partial`) and never looks like "nothing there". The walk over
// the tree follows atspi.rs of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence text is in
// THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use super::rules::{is_dialog, place, press, readable, role, secret, shown, state, Entry, Kit, Rect};
use crate::desk::driver::{Control, Fail, NO_DIALOG_TEXT};
use crate::desk::evidence::{Lines, VALUE};
use crate::desk::risk::is_text;
use crate::desk::system::System;

pub const MAX_NODES: usize = 3000;
/// So many elements are asked at once: an app that is not hung answers for them well within one call's time.
const AT_ONCE: usize = 64;

/// One element: the address of its app on the bus and its path there. An address is never given twice.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Obj {
    pub bus: String,
    pub path: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Miss {
    /// It is not there any more, or does not know the question.
    Gone,
    /// The app did not answer in time.
    NoAnswer,
    Stopped,
}

/// How long a question may take, and the Stop of its session.
pub struct Clock<'a> {
    pub until: Instant,
    pub ended: &'a AtomicBool,
}

impl<'a> Clock<'a> {
    pub fn new(limit: Duration, ended: &'a AtomicBool) -> Self {
        Clock { until: Instant::now() + limit, ended }
    }
    pub fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }
}

/// What an element says about itself. The text of a password field is not asked for where the field says that it is one.
#[derive(Clone, Debug, Default)]
pub struct Said {
    pub role: String,
    pub number: u32,
    pub name: String,
    /// None: it did not answer.
    pub description: Option<String>,
    pub states: u64,
    /// What it offers: "Action", "Text", "EditableText", "Selection" …
    pub kinds: Vec<String>,
    pub kids: Vec<Obj>,
    /// Its place counted from the window and from the screen.
    pub place: (Option<Rect>, Option<Rect>),
    pub actions: Vec<String>,
    pub text: Option<String>,
    /// How many characters the text has.
    pub count: Option<i32>,
    pub number_shown: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proc {
    pub pid: i32,
    pub parent: i32,
    pub started: u64,
    pub id: String,
    pub exe: String,
}

/// An app that is installed, and the program that starts it, without links.
#[derive(Clone, Debug)]
pub struct Installed {
    pub entry: Entry,
    pub program: String,
    /// It is a program and no script, so the process has its name.
    pub binary: bool,
}

/// The accessibility bus, the processes and the desktop: all this driver asks of the system. The tests have a scripted one.
/// Every call ends in 2 s.
pub trait Bus: Send + Sync {
    fn there(&self) -> bool;
    /// Whether apps are told to show their controls. None: not known.
    fn switched(&self) -> Option<bool>;
    fn switch(&self, on: bool);
    /// Every app on the bus, and its process.
    fn apps(&self, clock: &Clock) -> Result<Vec<(Obj, i32)>, Miss>;
    fn kit(&self, root: &Obj, clock: &Clock) -> Result<Kit, Miss>;
    /// None: gone. `kit`: what the app is built with, where that is known.
    fn ask(&self, of: &[Obj], kit: Kit, clock: &Clock) -> Result<Vec<Option<Said>>, Miss>;
    /// The untranslated names of their actions.
    fn actions(&self, of: &[Obj], clock: &Clock) -> Result<Vec<Vec<String>>, Miss>;
    /// What else names them: their label, or what an empty field shows.
    fn labels(&self, of: &[Obj], clock: &Clock) -> Result<Vec<String>, Miss>;
    fn press(&self, el: &Obj, action: usize, clock: &Clock) -> Result<bool, Miss>;
    fn set_text(&self, el: &Obj, text: &str, clock: &Clock) -> Result<bool, Miss>;
    fn select(&self, list: &Obj, item: &Obj, clock: &Clock) -> Result<bool, Miss>;
    fn scroll_to(&self, el: &Obj, clock: &Clock) -> Result<bool, Miss>;
    /// Not known: true.
    fn locked(&self) -> bool;
    fn process(&self, pid: i32) -> Option<Proc>;
    fn processes(&self) -> Vec<Proc>;
    /// What a process that is not on the bus is built with.
    fn built_with(&self, pid: i32) -> Kit;
    fn installed(&self) -> Vec<Installed>;
}

pub fn stopped() -> Fail {
    Fail::Other("stopped".into())
}

#[derive(Clone, Debug)]
pub struct Node {
    pub obj: Obj,
    /// The place of its parent in the list, and of the first element after it that is not in it.
    up: Option<usize>,
    end: usize,
    pub role: &'static str,
    pub name: String,
    pub value: String,
    pub secure: bool,
    pub press: bool,
    /// None: the app does not say where it is.
    place: Option<[f64; 4]>,
    pub states: u64,
    /// Its text can be set.
    pub writes: bool,
    /// Its items can be selected.
    lists: bool,
    dialog: bool,
    pub web: bool,
    /// Inside a text field: content, not a label.
    in_field: bool,
    /// It did not say its description.
    unsaid: bool,
}

impl Node {
    /// An element without a known place has an empty one.
    pub fn control(&self, id: String) -> Control {
        Control { id, role: self.role.into(), name: self.name.clone(), secure: self.secure, can_press: self.press, frame: self.place.unwrap_or_default() }
    }
    pub fn is_text(&self) -> bool {
        is_text(&self.control(String::new()))
    }
    /// What an agent can use or may want to know the state of.
    pub fn is_control(&self) -> bool {
        self.press || self.is_text() || matches!(self.role, "AXRow" | "AXCell" | "AXCheckBox" | "AXRadioButton" | "AXScrollArea" | "AXWebArea")
    }
    /// One line that changes when what the element shows changes.
    fn line(&self) -> Option<String> {
        let place = self.place.map(|p| format!(" {:.0} {:.0} {:.0} {:.0}", p[0], p[1], p[2], p[3])).unwrap_or_default();
        let nothing = self.role == "AXGroup" && self.name.is_empty() && self.value.is_empty();
        (!nothing && !self.unsaid).then(|| format!("{} {:?} {}{place}{VALUE}{}", self.role, self.name, state::said(self.states), self.value))
    }
}

/// One reading of an app.
#[derive(Debug)]
pub struct Snap {
    pub kit: Kit,
    pub win: Obj,
    /// The windows that ask something and then, from `first` on, the window an agent works in; each element before what is in it.
    pub nodes: Vec<Node>,
    pub first: usize,
    pub lines: Lines<Obj>,
    /// Not all of it is known: too much, too slow, or a part that belongs to another process.
    pub partial: bool,
    /// Something was not read that another reading may have: the two cannot be compared.
    pub cut: bool,
}

// What was read of one element, and where it was found.
struct Raw {
    obj: Obj,
    up: Option<usize>,
    said: Said,
    /// Inside a web page; inside one that is in sight.
    web: bool,
    page: bool,
    in_field: bool,
}

/// The window to work in: the active one, one that asks something, the one of the last look, the first one.
fn choose(tops: &[(Obj, Said)], noted: Option<&Obj>) -> Option<usize> {
    let find = |is: &dyn Fn(&(Obj, Said)) -> bool| tops.iter().position(is);
    find(&|t| t.1.states & state::ACTIVE != 0).or_else(|| find(&|t| asks(&t.1))).or_else(|| find(&|t| noted == Some(&t.0))).or(if tops.is_empty() { None } else { Some(0) })
}

fn asks(top: &Said) -> bool {
    is_dialog(&top.role) || top.states & state::MODAL != 0
}

/// The windows of an app that are on the screen.
pub enum Tops {
    There(Vec<(Obj, Said)>),
    Minimized,
    None,
}

pub fn tops(bus: &dyn Bus, roots: &[Obj], kit: Kit, clock: &Clock) -> Result<Tops, Miss> {
    let kids: Vec<Obj> = bus.ask(roots, kit, clock)?.into_iter().flatten().flat_map(|r| r.kids).collect();
    let all: Vec<(Obj, Said)> = bus.ask(&kids, kit, clock)?.into_iter().zip(kids).filter_map(|(s, o)| Some((o, s?))).collect();
    let some = !all.is_empty();
    let there: Vec<_> = all.into_iter().filter(|t| t.1.states & state::SHOWING != 0 && t.1.states & state::ICONIFIED == 0).collect();
    Ok(if !there.is_empty() { Tops::There(there) } else if some { Tops::Minimized } else { Tops::None })
}

/// `roots`: what the process has on the bus. `noted`: the window of the last look. `wait`: ask Firefox again for the presses it
/// does not name the first time.
pub fn snap(bus: &dyn Bus, name: &str, roots: &[Obj], sys: System, noted: Option<&Obj>, wait: bool, max: usize, clock: &Clock) -> Result<Snap, Fail> {
    let miss = |m: Miss| missed(m, name);
    let kit = bus.kit(roots.first().ok_or(Fail::LookAgain)?, clock).map_err(miss)?;
    let tops = match tops(bus, roots, kit, clock).map_err(miss)? {
        Tops::There(t) => t,
        Tops::Minimized => return Err(Fail::Minimized),
        Tops::None => return Err(Fail::Other(format!("{name} has no window on this screen"))),
    };
    let main = choose(&tops, noted).ok_or(Fail::LookAgain)?;
    let win = tops[main].clone();
    let mut lines: Lines<Obj> = tops.iter().map(|(o, s)| (o.clone(), Some(s.name.clone()))).collect();

    // what asks something first: it must be known also when there is no time for the rest
    let mut order: Vec<&(Obj, Said)> = tops.iter().enumerate().filter(|(i, t)| *i != main && asks(&t.1)).map(|t| t.1).collect();
    order.push(&tops[main]);
    let (mut raw, mut queue, mut seen): (Vec<Raw>, VecDeque<(Obj, usize, bool, bool, bool)>, HashSet<Obj>) = (vec![], VecDeque::new(), HashSet::new());
    let (mut partial, mut cut) = (false, false);
    let mut add = |raw: &mut Vec<Raw>, queue: &mut VecDeque<_>, obj: Obj, up: Option<usize>, said: Said, (web, page, in_field): (bool, bool, bool)| {
        let kind = role(&said.role, said.states);
        let secure = secret(&said.role, said.number, said.text.as_deref().unwrap_or(""));
        let (web, page) = (web || kind == "AXWebArea", page || (kind == "AXWebArea" && said.states & state::SHOWING != 0));
        let inside = in_field || matches!(kind, "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox");
        if !secure {
            for k in &said.kids {
                if k.bus != obj.bus {
                    partial = true;   // another process draws it, which nobody gave the agent
                } else if seen.insert(k.clone()) {
                    queue.push_back((k.clone(), raw.len(), web, page, inside));
                }
            }
        }
        raw.push(Raw { obj, up, said, web, page, in_field });
    };
    for (o, s) in order {
        add(&mut raw, &mut queue, o.clone(), None, s.clone(), (false, false, false));
    }
    let keep = clock.left() / 4;
    while !queue.is_empty() {
        if raw.len() >= max || clock.left() <= keep {
            cut = true;
            break;
        }
        let some: Vec<_> = queue.drain(..queue.len().min(AT_ONCE)).collect();
        let objs: Vec<Obj> = some.iter().map(|s| s.0.clone()).collect();
        for (said, (o, up, web, page, in_field)) in bus.ask(&objs, kit, clock).map_err(miss)?.into_iter().zip(some) {
            match said {
                None => cut = true,
                Some(s) if shown(kit, s.states, page) => add(&mut raw, &mut queue, o, Some(up), s, (web, page, in_field)),
                Some(_) => {}
            }
        }
    }
    let partial = partial || cut;

    if wait && kit == Kit::Firefox {
        let late: Vec<usize> = (0..raw.len()).filter(|i| {
            let s = &raw[*i].said;
            s.actions.is_empty() && s.states & state::ENABLED != 0 && s.kinds.iter().any(|k| k == "Action")
                && matches!(role(&s.role, s.states), "AXButton" | "AXLink" | "AXCheckBox" | "AXRadioButton" | "AXTab" | "AXPopUpButton" | "AXMenuBarItem" | "AXMenuItem")
        }).collect();
        if !late.is_empty() {
            std::thread::sleep(LATE.min(clock.left()));
            let objs: Vec<Obj> = late.iter().map(|i| raw[*i].obj.clone()).collect();
            for (i, a) in late.into_iter().zip(bus.actions(&objs, clock).map_err(miss)?) {
                raw[i].said.actions = a;
            }
        }
    }

    let first_raw = raw.iter().position(|r| r.obj == win.0).ok_or(Fail::LookAgain)?;
    let corner = raw.iter().filter(|r| r.up == Some(first_raw)).filter_map(|r| r.said.place.0)
        .fold(None, |c: Option<[i32; 2]>, r| Some(c.map_or([r[0], r[1]], |c| [c[0].min(r[0]), c[1].min(r[1])]))).unwrap_or_default();
    let mut nodes = nodes(raw, |s| place(kit, sys, s.place, win.1.place, corner));
    let bare: Vec<usize> = (0..nodes.len()).filter(|i| nodes[*i].name.is_empty() && (nodes[*i].press || nodes[*i].is_text())).collect();
    let objs: Vec<Obj> = bare.iter().map(|i| nodes[*i].obj.clone()).collect();
    for some in objs.chunks(AT_ONCE).zip(bare.chunks(AT_ONCE)) {
        for (label, i) in bus.labels(some.0, clock).map_err(miss)?.into_iter().zip(some.1) {
            nodes[*i].name = label.trim().into();
        }
    }
    for i in bare {
        if nodes[i].name.is_empty() && !nodes[i].is_text() {
            nodes[i].name = within(&nodes, i).map(|n| n.name.as_str()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(" ");
        }
    }
    let first = nodes.iter().position(|n| n.obj == win.0).ok_or(Fail::LookAgain)?;
    lines.extend(nodes.iter().filter(|n| n.up.is_some()).map(|n| (n.obj.clone(), n.line())));
    Ok(Snap { kit, win: win.0, nodes, first, lines, partial, cut })
}

/// Firefox finds the actions of an element only after the first question, this much later.
pub const LATE: Duration = Duration::from_millis(350);

pub fn missed(m: Miss, name: &str) -> Fail {
    match m {
        Miss::Gone => Fail::LookAgain,
        Miss::NoAnswer => Fail::Other(format!("{name} does not answer")),
        Miss::Stopped => stopped(),
    }
}

// What was read level by level, in the order a reader sees it: each element, then what is in it.
fn nodes(raw: Vec<Raw>, place: impl Fn(&Said) -> Option<[f64; 4]>) -> Vec<Node> {
    let mut kids: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (i, r) in raw.iter().enumerate() {
        kids.entry(r.up).or_default().push(i);
    }
    let mut raw: Vec<Option<Raw>> = raw.into_iter().map(Some).collect();
    let mut at: HashMap<usize, usize> = HashMap::new();   // the old place → the new one
    let mut out: Vec<Node> = vec![];
    let mut todo: Vec<usize> = kids.remove(&None).unwrap_or_default().into_iter().rev().collect();
    while let Some(i) = todo.pop() {
        let Some(r) = raw[i].take() else { continue };
        let up = r.up.and_then(|u| at.get(&u).copied());
        at.insert(i, out.len());
        todo.extend(kids.remove(&Some(i)).unwrap_or_default().into_iter().rev());
        out.push(node(r, up, &out, &place));
    }
    for i in (0..out.len()).rev() {
        out[i].end = out[i].end.max(i + 1);
        if let Some(up) = out[i].up {
            out[up].end = out[up].end.max(out[i].end);
        }
    }
    out
}

fn node(r: Raw, up: Option<usize>, before: &[Node], place: impl Fn(&Said) -> Option<[f64; 4]>) -> Node {
    let s = r.said;
    let kind = if up.is_none() { "AXWindow" } else { role(&s.role, s.states) };
    let has = |k: &str| s.kinds.iter().any(|x| x == k);
    let place = place(&s);
    let shown = readable(s.text, s.count).unwrap_or_default();
    let secure = secret(&s.role, s.number, &shown);
    // a picture or a control in a text stands there as one odd character
    let plain = shown.replace('\u{fffc}', " ").trim().to_string();
    let text = matches!(kind, "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox");
    let value = match s.number_shown {
        _ if secure => String::new(),
        _ if text => shown,
        Some(n) => n.to_string(),
        None => plain.clone(),
    };
    let said = [s.name.trim(), s.description.as_deref().unwrap_or("").trim(), if text || secure { "" } else { plain.as_str() }];
    // a sign is not a name while something else has letters
    let name = said.iter().find(|n| n.chars().any(char::is_alphanumeric)).or_else(|| said.iter().find(|n| !n.is_empty())).copied().unwrap_or("").to_string();
    // a group holds what is written in it: that is content
    let name = if kind == "AXGroup" { s.name.trim().to_string() } else { name };
    let item = matches!(kind, "AXRow" | "AXCell") && up.is_some_and(|u| before[u].lists);
    // what is switched off cannot be pressed
    let on = s.states & (state::ENABLED | state::SENSITIVE) != 0;
    Node {
        obj: r.obj, up, end: 0, role: kind, name, value, secure, place, states: s.states,
        press: up.is_some() && on && (item || press(kind, r.web, &s.actions).is_some()),
        writes: has("EditableText") && s.states & state::EDITABLE != 0,
        lists: has("Selection"),
        dialog: is_dialog(&s.role) || (up.is_none() && s.states & state::MODAL != 0),
        web: r.web, in_field: r.in_field, unsaid: s.description.is_none(),
    }
}

// What an element says besides its own name, but not what is written in a field.
fn within(nodes: &[Node], i: usize) -> impl Iterator<Item = &Node> {
    nodes[i + 1..nodes[i].end].iter().filter(|n| !n.in_field)
}

impl Snap {
    /// Something of a web page was read, and not only the frame it stands in.
    pub fn has_page(&self) -> bool {
        self.nodes.iter().any(|n| n.web && n.role != "AXWebArea")
    }
    /// The window holds nothing at all.
    pub fn is_bare(&self) -> bool {
        self.nodes[self.first].end == self.first + 1
    }
    pub fn comparable(&self, now: &Snap) -> bool {
        !self.cut && !now.cut
    }
    pub fn find(&self, obj: &Obj) -> Option<usize> {
        self.nodes.iter().position(|n| n.obj == *obj)
    }
    /// The list whose item this is.
    pub fn list_of(&self, i: usize) -> Option<&Node> {
        self.nodes[i].up.map(|u| &self.nodes[u]).filter(|u| u.lists && matches!(self.nodes[i].role, "AXRow" | "AXCell"))
    }
    /// What is pressed with an element: the labels, the pictures and the named things in it.
    pub fn inside(&self, i: usize) -> Vec<&Node> {
        if self.nodes[i].secure || self.nodes[i].is_text() {
            return vec![];
        }
        within(&self.nodes, i).filter(|n| n.role == "AXImage" || n.unsaid || !n.name.is_empty()).collect()
    }
    /// It can be scrolled into sight. Firefox says that what is below the edge of its window is in sight.
    pub fn out_of_sight(&self, i: usize) -> bool {
        let below = self.nodes[i].place.zip(self.nodes[self.first].place).is_some_and(|(p, w)| {
            let (x, y) = (p[0] + p[2] / 2.0 - w[0], p[1] + p[3] / 2.0 - w[1]);
            x < 0.0 || y < 0.0 || x >= w[2] || y >= w[3]
        });
        below || self.nodes[i].states & state::SHOWING == 0
    }
    pub fn is_unsaid(&self, i: usize) -> bool {
        self.nodes[i].unsaid
    }
    /// The control a point of the window is on, and what lies between, from the inside out. Where two are over each other the
    /// later one is on top.
    pub fn at(&self, x: f64, y: f64) -> (Option<usize>, Vec<usize>) {
        let on = |p: [f64; 4]| x >= p[0] && y >= p[1] && x < p[0] + p[2] && y < p[1] + p[3];
        let mut at = (self.first + 1..self.nodes[self.first].end).rev().find(|i| self.nodes[*i].place.is_some_and(on));
        let mut way = vec![];
        while let Some(i) = at.filter(|i| *i != self.first) {
            if self.nodes[i].press || self.nodes[i].is_text() {
                return (Some(i), if self.nodes[i].is_text() { vec![] } else { way });
            }
            way.push(i);
            at = self.nodes[i].up;
        }
        let holds = |i: &usize| matches!(self.nodes[*i].role, "AXGroup" | "AXScrollArea" | "AXWebArea");
        let first = way.iter().position(|i| !holds(i));
        (first.map(|i| way.remove(i)), way)
    }
    /// The text of every open dialog of the app: titles and labels, not buttons and not what was typed. "" only when there is none.
    pub fn dialog(&self) -> String {
        let (mut out, mut next): (Vec<&str>, usize) = (vec![], 0);
        for (i, d) in self.nodes.iter().enumerate().filter(|(_, n)| n.dialog) {
            // a web page writes its words into groups
            let words: Vec<&str> = within(&self.nodes, i).filter(|n| n.role == "AXStaticText" || (n.role == "AXGroup" && n.web))
                .map(|n| if n.name.is_empty() { n.value.as_str() } else { n.name.as_str() }).filter(|t| !t.trim().is_empty()).collect();
            let silent = if words.is_empty() { NO_DIALOG_TEXT } else { "" };
            // inside one that was read: only whether it says nothing
            let new = if i < next { vec![silent] } else { [vec![d.name.as_str()], words, vec![silent]].concat() };
            next = next.max(d.end);
            for t in new {
                if !t.trim().is_empty() && !out.contains(&t) {
                    out.push(t);
                }
            }
        }
        out.join(" ")
    }
}

pub fn is_over(clock: &Clock) -> Option<Miss> {
    if clock.ended.load(Relaxed) { Some(Miss::Stopped) } else if clock.left().is_zero() { Some(Miss::NoAnswer) } else { None }
}
