// Reading one app over the accessibility bus: its windows, the controls in them, and what its dialogs say. The risk of an act
// is judged on this, so what was not read is an error or a mark (`partial`) and never looks like "nothing there". The walk over
// the tree follows atspi.rs of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence text is in
// THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use super::rules::{cut, is_dialog, place, press, readable, role, secret, shown, state, Entry, Kit, Rect};
use crate::desk::driver::{Control, Fail, NO_DIALOG_TEXT};
use crate::desk::evidence::{Lines, VALUE};
use crate::desk::risk::is_text;
use crate::desk::system::System;

pub const MAX_NODES: usize = 3000;
/// So many elements are asked at once: an app that is not hung answers for them well within one call's time.
const AT_ONCE: usize = 64;
/// An app may say it has any number of things. So many windows of it, and parts of it on the bus, are read; so many apps may be
/// there at all; and so many characters of a name are read.
const MAX_TOPS: usize = 64;
const MAX_ROOTS: usize = 16;
pub const MAX_APPS: usize = 1000;
pub const MAX_NAME: usize = 1000;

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

/// Whether an element an app names is its own. It may name any address on the bus, also a window of another app that nobody gave
/// the agent: every reference an app gave goes through here. `roots`: what the process itself has on the bus.
pub fn own(roots: &[Obj], o: &Obj) -> bool {
    // only an address that begins so stays with one process
    o.bus.starts_with(':') && roots.iter().any(|r| r.bus == o.bus)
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
    /// False: it did not work.
    fn switch(&self, on: bool) -> bool;
    /// Every app on the bus, and its process.
    fn apps(&self, clock: &Clock) -> Result<Vec<(Obj, i32)>, Miss>;
    fn kit(&self, root: &Obj, clock: &Clock) -> Result<Kit, Miss>;
    /// None: gone. `kit`: what the app is built with, where that is known.
    fn ask(&self, of: &[Obj], kit: Kit, clock: &Clock) -> Result<Vec<Option<Said>>, Miss>;
    /// The untranslated names of their actions.
    fn actions(&self, of: &[Obj], clock: &Clock) -> Result<Vec<Vec<String>>, Miss>;
    /// What else names them: the element that is their label, and what an empty field shows.
    fn labels(&self, of: &[Obj], clock: &Clock) -> Result<Vec<(Option<Obj>, String)>, Miss>;
    /// GTK 4: whether these elements are drawn at all. `1`: where they are in their window.
    fn drawn(&self, of: &[(Obj, Rect)], clock: &Clock) -> Result<Vec<bool>, Miss>;
    /// What these tabs open.
    fn pages(&self, of: &[Obj], clock: &Clock) -> Result<Vec<Option<Obj>>, Miss>;
    fn press(&self, el: &Obj, action: usize, clock: &Clock) -> Result<bool, Miss>;
    fn set_text(&self, el: &Obj, text: &str, clock: &Clock) -> Result<bool, Miss>;
    fn select(&self, list: &Obj, item: &Obj, clock: &Clock) -> Result<bool, Miss>;
    fn scroll_to(&self, el: &Obj, clock: &Clock) -> Result<bool, Miss>;
    /// Where the caret is in a text, and how many characters after it are selected.
    fn caret(&self, el: &Obj, clock: &Clock) -> Result<Option<(usize, usize)>, Miss>;
    /// Not known: true.
    fn locked(&self) -> bool;
    /// Wayland: how long the user has used neither mouse nor keyboard. None: not known.
    fn idle(&self) -> Option<Duration>;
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
    /// What it says as its name, which is not always what names it.
    said: String,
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
    /// The other element that names it, and the name it gave.
    pub named_by: Option<(Obj, String)>,
    /// Inside a text field: content, not a label.
    in_field: bool,
    /// It did not say its description.
    unsaid: bool,
    /// Its name is longer than what was read.
    long: bool,
    /// GTK 4: it is in a tab that is not open, or scrolled away.
    hidden: bool,
    /// It has a menu or the lines of one in it, open or not.
    menu: bool,
}

impl Node {
    /// An element without a known place has an empty one.
    pub fn control(&self, id: String) -> Control {
        Control { id, role: self.role.into(), name: self.name.clone(), secure: self.secure, can_press: self.press, frame: self.place.unwrap_or_default() }
    }
    pub fn is_text(&self) -> bool {
        is_text(&self.control(String::new()))
    }
    /// Whether the element still is what it was when it was read.
    pub fn still(&self, now: &Said) -> bool {
        // a page is called what its title says, which changes all the time
        role(&now.role, now.states) == self.role && (self.role == "AXWebArea" || cut(&now.name, MAX_NAME) == self.said)
            && secret(&now.role, now.number, now.text.as_deref().unwrap_or("")) == self.secure
    }
    /// What an agent can use or may want to know the state of.
    pub fn is_control(&self) -> bool {
        !self.hidden && self.may_be_control()
    }
    fn may_be_control(&self) -> bool {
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
    menu: bool,
}

/// The window to work in: the active one, one that asks something, the one of the last look, the first one.
fn choose(tops: &[(Obj, Said)], noted: Option<&Obj>) -> Option<usize> {
    let find = |is: &dyn Fn(&(Obj, Said)) -> bool| tops.iter().position(is);
    find(&|t| t.1.states & state::ACTIVE != 0).or_else(|| find(&|t| asks(&t.1))).or_else(|| find(&|t| noted == Some(&t.0))).or(if tops.is_empty() { None } else { Some(0) })
}

fn asks(top: &Said) -> bool {
    is_dialog(&top.role) || top.states & state::MODAL != 0
}

/// The windows of an app.
pub struct Tops {
    /// Those on the screen.
    pub there: Vec<(Obj, Said)>,
    /// It has some, but none of them is on the screen.
    pub minimized: bool,
    /// It named windows that are not its own; it has more than are read.
    pub foreign: bool,
    pub more: bool,
}

fn ask(bus: &dyn Bus, of: &[Obj], kit: Kit, clock: &Clock) -> Result<Vec<Option<Said>>, Miss> {
    let mut out = vec![];
    for some in of.chunks(AT_ONCE) {
        if let Some(m) = is_over(clock) {
            return Err(m);
        }
        out.extend(bus.ask(some, kit, clock)?);
    }
    Ok(out)
}

pub fn tops(bus: &dyn Bus, roots: &[Obj], kit: Kit, clock: &Clock) -> Result<Tops, Miss> {
    let some = &roots[..roots.len().min(MAX_ROOTS)];
    let mut kids: Vec<Obj> = ask(bus, some, kit, clock)?.into_iter().flatten().flat_map(|r| r.kids).collect();
    let all = kids.len();
    kids.retain(|k| own(roots, k));
    let foreign = kids.len() < all;
    let more = kids.len() > MAX_TOPS || roots.len() > MAX_ROOTS;
    kids.truncate(MAX_TOPS);
    let all: Vec<(Obj, Said)> = ask(bus, &kids, kit, clock)?.into_iter().zip(kids).filter_map(|(s, o)| Some((o, s?))).collect();
    let some = !all.is_empty();
    let there: Vec<_> = all.into_iter().filter(|t| t.1.states & state::SHOWING != 0 && t.1.states & state::ICONIFIED == 0).collect();
    Ok(Tops { minimized: some && there.is_empty(), there, foreign, more })
}

/// `roots`: what the process has on the bus. `noted`: the window of the last look. `wait`: ask Firefox again for the presses it
/// does not name the first time.
pub fn snap(bus: &dyn Bus, name: &str, roots: &[Obj], sys: System, noted: Option<&Obj>, wait: bool, max: usize, clock: &Clock) -> Result<Snap, Fail> {
    let miss = |m: Miss| missed(m, name);
    let kit = bus.kit(roots.first().ok_or(Fail::LookAgain)?, clock).map_err(miss)?;
    let Tops { there: tops, minimized, foreign, more } = tops(bus, roots, kit, clock).map_err(miss)?;
    if tops.is_empty() {
        return Err(if minimized { Fail::Minimized } else { Fail::Other(format!("{name} has no window on this screen")) });
    }
    let main = choose(&tops, noted).ok_or(Fail::LookAgain)?;
    let win = tops[main].clone();
    let mut lines: Lines<Obj> = tops.iter().map(|(o, s)| (o.clone(), Some(s.name.clone()))).collect();

    // what asks something first: it must be known also when there is no time for the rest
    let mut order: Vec<&(Obj, Said)> = tops.iter().enumerate().filter(|(i, t)| *i != main && asks(&t.1)).map(|t| t.1).collect();
    order.push(&tops[main]);
    let (mut raw, mut queue, mut seen): (Vec<Raw>, VecDeque<(Obj, usize, bool, bool, bool)>, HashSet<Obj>) = (vec![], VecDeque::new(), HashSet::new());
    let (mut partial, mut cut) = (foreign || more, false);
    // what is not in sight is asked too, but is no node
    let mut room = 4 * max;
    let mut add = |raw: &mut Vec<Raw>, queue: &mut VecDeque<_>, obj: Obj, up: Option<usize>, said: Said, (web, page, in_field): (bool, bool, bool)| {
        let kind = role(&said.role, said.states);
        let secure = secret(&said.role, said.number, said.text.as_deref().unwrap_or(""));
        let (web, page) = (web || kind == "AXWebArea", page || (kind == "AXWebArea" && said.states & state::SHOWING != 0));
        let inside = in_field || matches!(kind, "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox");
        if !secure {
            partial |= said.kids.len() > MAX_NODES;
            for k in said.kids.iter().take(MAX_NODES) {
                if !own(roots, k) {
                    partial = true;   // another process draws it, which nobody gave the agent
                } else if room == 0 {
                    partial = true;
                    break;
                } else if seen.insert(k.clone()) {
                    room -= 1;
                    queue.push_back((k.clone(), raw.len(), web, page, inside));
                }
            }
        }
        raw.push(Raw { obj, up, said, web, page, in_field, menu: false });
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
            raw[up].menu |= said.as_ref().is_some_and(|s| matches!(s.role.as_str(), "menu" | "popup menu") || s.role.ends_with("menu item"));
            match said {
                None => cut = true,
                Some(s) if shown(kit, s.states, page) => add(&mut raw, &mut queue, o, Some(up), s, (web, page, in_field)),
                Some(_) => {}
            }
        }
    }
    partial |= cut;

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
    let mut labels = vec![];
    for some in objs.chunks(AT_ONCE) {
        labels.extend(bus.labels(some, clock).map_err(miss)?);
    }
    let all = labels.len();
    let by: Vec<Obj> = labels.iter().filter_map(|l| l.0.clone()).filter(|l| own(roots, l)).collect();
    partial |= by.len() < labels.iter().filter(|l| l.0.is_some()).count() || all < bare.len();
    let by: HashMap<Obj, Said> = ask(bus, &by, kit, clock).map_err(miss)?.into_iter().zip(by).filter_map(|(s, o)| Some((o, s?))).collect();
    for ((label, hint), i) in labels.into_iter().zip(&bare) {
        // the label of a field may be a field: what is in that is no name
        let label = label.and_then(|l| Some((by.get(&l)?.name.trim().to_string(), l))).filter(|l| !l.0.is_empty());
        let name = label.as_ref().map_or(hint.trim(), |l| &l.0);
        (nodes[*i].name, nodes[*i].long) = (super::rules::cut(name, MAX_NAME).into(), name.chars().count() > MAX_NAME);
        nodes[*i].named_by = label.map(|(name, l)| (l, name));
    }
    for i in bare {
        if nodes[i].name.is_empty() && !nodes[i].is_text() {
            let (mut name, mut long) = (String::new(), false);
            for n in within(&nodes, i).filter(|n| !n.name.is_empty()) {
                long = name.len() > MAX_NAME;
                if long {
                    break;
                }
                name = if name.is_empty() { n.name.clone() } else { name + " " + &n.name };
            }
            (nodes[i].name, nodes[i].long) = (name, long);
        }
    }
    if kit == Kit::Gtk4 {
        hide(bus, &mut nodes, clock).map_err(miss)?;
    }
    let first = nodes.iter().position(|n| n.obj == win.0).ok_or(Fail::LookAgain)?;
    lines.extend(nodes.iter().filter(|n| n.up.is_some()).map(|n| (n.obj.clone(), n.line())));
    Ok(Snap { kit, win: win.0, nodes, first, lines, partial, cut })
}

/// GTK 4 says of everything that it is in sight, also of what is in a tab that is not open or scrolled away.
/// shortcut: a page without a tab that was open once still counts from 4.8 on, as GTK tells nobody; ask it when it does.
fn hide(bus: &dyn Bus, nodes: &mut [Node], clock: &Clock) -> Result<(), Miss> {
    let tabs: Vec<Obj> = nodes.iter().filter(|n| n.role == "AXTab" && n.states & state::SELECTED == 0).map(|n| n.obj.clone()).collect();
    for some in tabs.chunks(AT_ONCE) {
        for page in bus.pages(some, clock)?.into_iter().flatten() {
            if let Some(i) = nodes.iter().position(|n| n.obj == page) {
                let end = nodes[i].end;
                nodes[i..end].iter_mut().for_each(|n| n.hidden = true);
            }
        }
    }
    let middle = |p: [f64; 4]| (p[0] + p[2] / 2.0, p[1] + p[3] / 2.0);
    let on = |p: [f64; 4], (x, y): (f64, f64)| x >= p[0] && y >= p[1] && x < p[0] + p[2] && y < p[1] + p[3];
    // what is around it cuts it off where the content lies over all of that; what opens over a window lies beside its button
    let cut_off = |i: usize| {
        let (Some(me), mut at) = (nodes[i].place, i) else { return true };
        while let Some(up) = nodes[at].up {
            if let (Some(p), Some(c)) = (nodes[up].place, nodes[at].place) {
                if !on(p, middle(me)) && (on(c, middle(p)) || matches!(nodes[at].role, "AXRow" | "AXCell")) {
                    return true;
                }
            }
            at = up;
        }
        false
    };
    let off: Vec<bool> = (0..nodes.len()).map(cut_off).collect();
    for (n, off) in nodes.iter_mut().zip(off).filter(|(n, _)| n.up.is_some()) {
        n.hidden |= off;
    }
    let left: Vec<usize> = (0..nodes.len()).filter(|i| nodes[*i].up.is_some() && !nodes[*i].hidden).collect();
    for some in left.chunks(AT_ONCE) {
        let of: Vec<(Obj, Rect)> = some.iter().map(|i| (nodes[*i].obj.clone(), nodes[*i].place.unwrap_or_default().map(|v| v as i32))).collect();
        for (i, drawn) in some.iter().zip(bus.drawn(&of, clock)?) {
            nodes[*i].hidden = !drawn;
        }
    }
    for n in nodes.iter_mut().filter(|n| n.hidden) {
        (n.press, n.writes) = (false, false);
    }
    Ok(())
}

/// Firefox finds the actions of an element only after the first question, this much later.
const LATE: Duration = Duration::from_millis(350);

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
    let own = cut(&s.name, MAX_NAME).to_string();
    let says = [s.name.trim(), s.description.as_deref().unwrap_or("").trim(), if text || secure { "" } else { plain.as_str() }];
    let long = says.iter().any(|t| t.chars().nth(MAX_NAME).is_some());
    let said = says.map(|t| cut(t, MAX_NAME));
    // a sign is not a name while something else has letters
    let name = said.iter().find(|n| n.chars().any(char::is_alphanumeric)).or_else(|| said.iter().find(|n| !n.is_empty())).copied().unwrap_or("").to_string();
    // a group holds what is written in it: that is content
    let name = if kind == "AXGroup" { said[0].to_string() } else { name };
    let item = matches!(kind, "AXRow" | "AXCell") && up.is_some_and(|u| before[u].lists);
    // what is switched off cannot be pressed
    let on = s.states & (state::ENABLED | state::SENSITIVE) != 0;
    Node {
        obj: r.obj, up, end: 0, role: kind, name, said: own, value, secure, place, states: s.states,
        press: up.is_some() && on && (item || press(kind, r.web, &s.actions).is_some()),
        writes: has("EditableText") && s.states & state::EDITABLE != 0,
        lists: has("Selection"),
        dialog: is_dialog(&s.role) || (up.is_none() && s.states & state::MODAL != 0),
        web: r.web, named_by: None, in_field: r.in_field, unsaid: s.description.is_none(), long, hidden: false, menu: r.menu,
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
    /// The window holds nothing at all. Not known when it was not read to its end: no.
    pub fn is_bare(&self) -> bool {
        !self.cut && self.nodes[self.first].end == self.first + 1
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
        within(&self.nodes, i).filter(|n| n.role == "AXImage" || n.unsaid || n.long || !n.name.is_empty()).collect()
    }
    /// It can be scrolled into sight. Firefox says that what is below the edge of its window is in sight.
    pub fn out_of_sight(&self, i: usize) -> bool {
        let below = self.nodes[i].place.zip(self.nodes[self.first].place).is_some_and(|(p, w)| {
            let (x, y) = (p[0] + p[2] / 2.0 - w[0], p[1] + p[3] / 2.0 - w[1]);
            x < 0.0 || y < 0.0 || x >= w[2] || y >= w[3]
        });
        below || self.nodes[i].states & state::SHOWING == 0
    }
    /// The middle of an element, when its place is known and that point is in the window.
    pub fn middle(&self, i: usize) -> Option<(f64, f64)> {
        let (p, size) = (self.nodes[i].place?, self.size()?);
        let (x, y) = (p[0] + p[2] / 2.0, p[1] + p[3] / 2.0);
        (p[2] > 0.0 && p[3] > 0.0 && x >= 0.0 && y >= 0.0 && x < size[0] && y < size[1]).then_some((x, y))
    }
    /// What has the focus in the window: of those that say so the innermost one.
    pub fn focus(&self) -> Option<usize> {
        let has = |i: usize| self.nodes[i].states & state::FOCUSED != 0;
        // Qt says it also of the current tab or row of a widget that has not the keyboard
        let current = |i: usize| matches!(self.nodes[i].role, "AXTab" | "AXRow" | "AXCell")
            && !std::iter::successors(self.nodes[i].up, |u| self.nodes[*u].up).any(|u| u > self.first && has(u));
        let all = || (self.first + 1..self.nodes.len()).rev().filter(|i| has(*i));
        all().find(|i| !current(*i)).or_else(|| all().next())
    }
    /// The button Return presses in the window.
    pub fn default(&self) -> Result<Option<usize>, Fail> {
        let mut all = (self.first..self.nodes.len()).filter(|i| self.nodes[*i].states & state::IS_DEFAULT != 0 && self.nodes[*i].role == "AXButton");
        match (all.next(), all.next()) {
            (_, Some(_)) => Err(Fail::Other("two buttons say that Return presses them".into())),
            (one, _) => Ok(one),
        }
    }
    pub fn title(&self) -> &str {
        &self.nodes[self.first].said
    }
    /// The size of the window. None: not known.
    pub fn size(&self) -> Option<[f64; 2]> {
        self.nodes[self.first].place.map(|p| [p[2], p[3]])
    }
    /// A press on it opens a menu or a list over the window. On X11 that takes all keys of the user until it is closed.
    pub fn opens_menu(&self, i: usize) -> bool {
        let n = &self.nodes[i];
        if n.web || n.role == "AXPopUpButton" {
            return n.role == "AXPopUpButton";   // what else a web page opens is in the page
        }
        // GTK 4: the button that is pressed is in the drop-down or in the menu button, which up to 4.6 does not say what it is
        let in_button = n.role == "AXButton" && n.up.is_some_and(|u| self.nodes[u].role == "AXButton");
        let ups = std::iter::successors(n.up, |u| self.nodes[*u].up).map(|u| &self.nodes[u]);
        n.role == "AXMenuBarItem" || n.menu || in_button || n.states & state::HAS_POPUP != 0
            || ups.into_iter().any(|u| matches!(u.role, "AXPopUpButton" | "AXComboBox") || u.states & state::HAS_POPUP != 0)
    }
    pub fn is_unsaid(&self, i: usize) -> bool {
        self.nodes[i].unsaid || self.nodes[i].long
    }
    /// The control a point of the window is on, and what lies between, from the inside out. Where two are over each other the
    /// later one is on top.
    pub fn at(&self, x: f64, y: f64) -> (Option<usize>, Vec<usize>) {
        let on = |p: [f64; 4]| x >= p[0] && y >= p[1] && x < p[0] + p[2] && y < p[1] + p[3];
        let mut at = (self.first + 1..self.nodes[self.first].end).rev().find(|i| !self.nodes[*i].hidden && self.nodes[*i].place.is_some_and(on));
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
    /// The same for a click. GTK 4 says where a control is without its padding, up to 4.6 also how large, so near an edge it may be
    /// the next one that is hit: then none is known. Also gives each control that may be hit, and each of them must be judged.
    pub fn hit(&self, x: f64, y: f64) -> (Option<usize>, Vec<usize>, Vec<usize>) {
        let (at, way) = self.at(x, y);
        let mut may: Vec<usize> = at.into_iter().collect();
        if self.kit == Kit::Gtk4 {
            // the widest padding its own styles have: 32 at the side, 10 above
            for (r, d) in (0..=32).step_by(4).flat_map(|r| [0, 3, 6, 10].map(|d| (r, d))) {
                may.extend(self.at(x + f64::from(r), y + f64::from(d)).0.filter(|n| !may.contains(n)));
            }
        }
        (at.filter(|_| may.len() == 1), way, may)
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
