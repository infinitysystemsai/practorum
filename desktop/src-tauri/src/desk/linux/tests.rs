// The driver over a scripted bus, on every system: no app and no accessibility bus is touched.

#[cfg(target_os = "linux")]
mod live;
mod hands;
#[cfg(target_os = "linux")]
mod portal;
mod shared;

use std::collections::HashSet;

use super::read::{Node, Said};
use super::rules::{entry, Rect};
use super::*;
use crate::desk::driver::{Dir, NO_DIALOG_TEXT};

type Hook = Box<dyn FnMut(&mut World) -> Result<bool, Miss> + Send>;

/// What the bus of the tests answers.
#[derive(Default)]
pub struct World {
    els: HashMap<Obj, Said>,
    apps: Vec<(Obj, i32)>,
    kit: Option<Kit>,
    built: Option<Kit>,
    /// What an empty field shows, and the element that is the label of one.
    labels: HashMap<String, String>,
    label_of: HashMap<String, Obj>,
    /// GTK 4: what was never drawn, and what the tabs open.
    never_drawn: HashSet<String>,
    pages: HashMap<String, Obj>,
    procs: Vec<Proc>,
    installed: Vec<Installed>,
    no_bus: bool,
    silent: bool,
    open: bool,
    pub on: Option<bool>,
    pub idle: Option<Duration>,
    pub switches: Vec<bool>,
    /// What each touch of an element does: its path → the change. Without one the app says yes and nothing happens.
    does: HashMap<String, Hook>,
    touched: Vec<String>,
    carets: HashMap<String, (usize, usize)>,
    /// The switch does not move.
    pub stuck: bool,
    /// A reading takes this much longer, after it has read the elements.
    slow: Duration,
    /// How many elements were asked.
    asked: usize,
    /// Happens once, while it is asked whether the screen is locked.
    on_lock: Option<Box<dyn FnOnce() + Send>>,
    /// Firefox names the actions of these only when it is asked again.
    late: HashSet<String>,
    /// Happens once, between the reading before an act and the act.
    meanwhile: Option<Box<dyn FnOnce() + Send>>,
}

impl World {
    fn el(&mut self, path: &str) -> &mut Said {
        self.els.get_mut(&obj(path)).unwrap()
    }
    fn add(&mut self, up: &str, path: &str, said: Said) {
        self.els.insert(obj(path), said);
        self.el(up).kids.push(obj(path));
    }
    fn touch(&mut self, what: &str, path: &str) -> Result<bool, Miss> {
        self.touched.push(format!("{what} {path}"));
        let Some(mut f) = self.does.remove(path) else { return Ok(true) };
        let r = f(self);
        self.does.insert(path.into(), f);
        r
    }
}

pub struct Fake(Mutex<World>);

impl Fake {
    pub fn st(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }
    fn awake(&self) -> Result<MutexGuard<'_, World>, Miss> {
        let w = self.st();
        if w.silent { Err(Miss::NoAnswer) } else { Ok(w) }
    }
}

impl Bus for Fake {
    fn there(&self) -> bool {
        !self.st().no_bus
    }
    fn switched(&self) -> Option<bool> {
        self.st().on
    }
    fn switch(&self, on: bool) -> bool {
        let slow = self.st().slow;
        sleep(slow);
        let mut w = self.st();
        if !w.stuck {
            w.on = Some(on);
            w.switches.push(on);
        }
        !w.stuck
    }
    fn apps(&self, _: &Clock) -> Result<Vec<(Obj, i32)>, Miss> {
        Ok(self.st().apps.clone())
    }
    fn kit(&self, _: &Obj, _: &Clock) -> Result<Kit, Miss> {
        Ok(self.awake()?.kit.unwrap_or(Kit::Gtk3))
    }
    fn ask(&self, of: &[Obj], _: Kit, _: &Clock) -> Result<Vec<Option<Said>>, Miss> {
        let mut w = self.awake()?;
        w.asked += of.len();
        Ok(of.iter().map(|o| {
            let mut s = w.els.get(o).cloned()?;
            if w.late.contains(&o.path) { s.actions.clear() }
            Some(s)
        }).collect())
    }
    fn actions(&self, of: &[Obj], _: &Clock) -> Result<Vec<Vec<String>>, Miss> {
        let f = self.st().meanwhile.take();
        if let Some(f) = f { f() }
        let w = self.awake()?;
        Ok(of.iter().map(|o| w.els.get(o).map(|s| s.actions.clone()).unwrap_or_default()).collect())
    }
    fn labels(&self, of: &[Obj], _: &Clock) -> Result<Vec<(Option<Obj>, String)>, Miss> {
        let slow = self.st().slow;
        sleep(slow);
        let w = self.awake()?;
        Ok(of.iter().map(|o| (w.label_of.get(&o.path).cloned(), w.labels.get(&o.path).cloned().unwrap_or_default())).collect())
    }
    fn drawn(&self, of: &[(Obj, Rect)], _: &Clock) -> Result<Vec<bool>, Miss> {
        let w = self.awake()?;
        Ok(of.iter().map(|(o, _)| !w.never_drawn.contains(&o.path)).collect())
    }
    fn pages(&self, of: &[Obj], _: &Clock) -> Result<Vec<Option<Obj>>, Miss> {
        let w = self.awake()?;
        Ok(of.iter().map(|o| w.pages.get(&o.path).cloned()).collect())
    }
    fn press(&self, el: &Obj, action: usize, _: &Clock) -> Result<bool, Miss> {
        self.awake()?.touch(&format!("press {action}"), &el.path)
    }
    fn set_text(&self, el: &Obj, text: &str, _: &Clock) -> Result<bool, Miss> {
        let mut w = self.awake()?;
        if !w.does.contains_key(&el.path) {
            (w.el(&el.path).text, w.el(&el.path).count) = (Some(text.into()), Some(text.chars().count() as i32));
        }
        w.touch("set", &el.path)
    }
    fn select(&self, _: &Obj, item: &Obj, _: &Clock) -> Result<bool, Miss> {
        self.awake()?.touch("select", &item.path)
    }
    fn scroll_to(&self, el: &Obj, _: &Clock) -> Result<bool, Miss> {
        self.awake()?.touch("scroll", &el.path)
    }
    fn caret(&self, el: &Obj, _: &Clock) -> Result<Option<(usize, usize)>, Miss> {
        Ok(self.awake()?.carets.get(&el.path).copied())
    }
    fn locked(&self) -> bool {
        let f = self.st().on_lock.take();
        if let Some(f) = f { f() }
        !self.st().open
    }
    fn idle(&self) -> Option<Duration> {
        self.st().idle
    }
    fn process(&self, pid: i32) -> Option<Proc> {
        self.st().procs.iter().find(|p| p.pid == pid).cloned()
    }
    fn processes(&self) -> Vec<Proc> {
        self.st().procs.clone()
    }
    fn built_with(&self, _: i32) -> Kit {
        self.st().built.unwrap_or(Kit::Other)
    }
    fn installed(&self) -> Vec<Installed> {
        self.st().installed.clone()
    }
}

fn obj(path: &str) -> Obj {
    Obj { bus: ":1.7".into(), path: path.into() }
}

const ON: u64 = state::SHOWING | state::VISIBLE | state::ENABLED | state::SENSITIVE;

fn said(role: &str, name: &str, states: u64, at: Rect, actions: &[&str], kinds: &[&str]) -> Said {
    Said {
        role: role.into(), name: name.into(), description: Some(String::new()), states, place: (Some(at), Some(at)),
        actions: actions.iter().map(|a| a.to_string()).collect(), kinds: kinds.iter().map(|k| k.to_string()).collect(), ..Said::default()
    }
}

fn button(name: &str, at: Rect) -> Said {
    said("push button", name, ON, at, &["click"], &["Action"])
}

fn label(name: &str, at: Rect) -> Said {
    said("label", name, ON, at, &[], &[])
}

fn field(name: &str, text: &str, at: Rect) -> Said {
    Said { text: Some(text.into()), count: Some(text.chars().count() as i32), ..said("text", name, ON | state::EDITABLE, at, &["activate"], &["Action", "Text", "EditableText"]) }
}

fn proc(pid: i32, parent: i32, id: &str, exe: &str) -> Proc {
    Proc { pid, parent, started: 7, id: id.into(), exe: exe.into() }
}

const SECRET: &str = "open-sesame-42";

/// An app with one window: a button that counts, a check box, two fields, a password, a list, a line out of sight.
pub fn desk() -> (Arc<Fake>, Arc<LinuxDriver>, AppId) {
    let mut w = World { open: true, on: Some(false), apps: vec![(obj("/app"), 42)], procs: vec![proc(1, 0, "systemd", "/usr/lib/systemd/systemd"), proc(42, 1, "notes", "/usr/bin/notes")], ..World::default() };
    w.els.insert(obj("/app"), said("application", "notes", 0, [0; 4], &[], &[]));
    w.add("/app", "/win", said("frame", "My notes", ON, [0, 0, 400, 400], &[], &[]));
    w.add("/win", "/box", said("panel", "", ON, [0, 0, 400, 400], &[], &[]));
    w.add("/box", "/count", button("Count", [10, 10, 80, 20]));
    w.add("/box", "/said", label("pressed none", [100, 10, 80, 20]));
    w.add("/box", "/tick", said("check box", "Tick", ON, [10, 40, 80, 20], &["click"], &["Action"]));
    w.add("/box", "/name", field("", "old", [10, 70, 200, 20]));
    w.labels.insert("/name".into(), "Name:".into());
    w.add("/box", "/secret", Said { role: "password text".into(), ..field("Password", SECRET, [10, 100, 200, 20]) });
    w.add("/box", "/list", said("list box", "", ON, [10, 130, 200, 60], &[], &["Selection"]));
    for (i, n) in ["one", "two"].into_iter().enumerate() {
        w.add("/list", &format!("/{n}"), said("list item", n, ON, [10, 130 + 20 * i as i32, 200, 20], &["activate"], &["Action"]));
    }
    w.add("/list", "/far", said("list item", "far", ON & !state::SHOWING, [10, 900, 200, 20], &["activate"], &["Action"]));
    let bus = Arc::new(Fake(Mutex::new(w)));
    (bus.clone(), Arc::new(LinuxDriver::new(System::X11, bus, None, None)), AppId { name: "notes".into(), id: "notes".into(), pid: 42, started: 7 })
}

impl Fake {
    /// A touch of this element does `f`, and the app says yes.
    fn when(&self, path: &str, mut f: impl FnMut(&mut World) + Send + 'static) {
        self.answers(path, move |w| { f(w); Ok(true) });
    }
    fn answers(&self, path: &str, f: impl FnMut(&mut World) -> Result<bool, Miss> + Send + 'static) {
        self.st().does.insert(path.into(), Box::new(f));
    }
    fn touched(&self) -> Vec<String> {
        self.st().touched.clone()
    }
}

/// Look, find the control with this name, and do it, as a session does.
fn run(d: &LinuxDriver, app: &AppId, name: &str, act: impl Fn(String) -> Act) -> Result<Outcome, Fail> {
    let seen = d.see(app)?;
    let c = seen.controls.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no {name}: {:?}", seen.controls));
    let act = act(c.id.clone());
    let t = d.target(app, &act)?;
    d.act(app, &act, &t, false)
}

fn set(text: &str) -> impl Fn(String) -> Act {
    move |id| Act::SetText(id, text.into())
}

fn is_mouse(r: Result<impl std::fmt::Debug, Fail>) {
    assert!(matches!(r, Err(Fail::NeedsMouse(_))), "{r:?}");
}

#[test]
fn a_look_lists_the_controls_and_tells_no_password() {
    let (bus, d, app) = desk();
    bus.st().add("/secret", "/in it", label(SECRET, [12, 102, 80, 10]));
    let seen = d.see(&app).unwrap();
    let names: Vec<(&str, &str, bool, bool)> = seen.controls.iter().map(|c| (c.role.as_str(), c.name.as_str(), c.can_press, c.secure)).collect();
    assert_eq!(names, [("AXButton", "Count", true, false), ("AXCheckBox", "Tick", true, false), ("AXTextField", "Name:", false, false),
                       ("AXTextField", "Password", false, true), ("AXRow", "one", true, false), ("AXRow", "two", true, false)]);
    assert_eq!(seen.controls[0].frame, [10.0, 10.0, 80.0, 20.0]);
    assert!(seen.jpeg.is_empty() && seen.no_picture.is_some() && !seen.left_out);
    // a plain field that shows only dots is one too, and what it holds is in nothing that is kept
    (bus.st().el("/name").text, bus.st().el("/name").count) = (Some("●●●●".into()), Some(4));
    let seen = d.see(&app).unwrap();
    assert!(seen.controls[2].secure);
    let o = d.enter(&app, false).unwrap();
    let s = d.read(&o, true).unwrap();
    assert!(!format!("{s:?}{seen:?}").contains(SECRET) && !format!("{s:?}").contains('●'));
}

#[test]
fn an_act_is_done_only_when_something_changed() {
    let (bus, d, app) = desk();
    bus.when("/count", |w| w.el("/said").name = "pressed Count".into());
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::Done));
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::NoVisibleChange), "the second one changes nothing");
    bus.when("/tick", |w| w.el("/tick").states ^= state::CHECKED);
    assert_eq!(run(&d, &app, "Tick", Act::Press), Ok(Outcome::Done));
    assert_eq!(bus.touched(), ["press 0 /count", "press 0 /count", "press 0 /tick"]);
    // a page that is not read afresh shows old things
    bus.st().kit = Some(Kit::Firefox);
    bus.st().add("/box", "/page", said("document web", "Page", ON, [0, 0, 9, 9], &[], &[]));
    bus.st().add("/page", "/words", said("paragraph", "words", ON, [0, 0, 9, 9], &[], &[]));
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::NotKnown));
}

#[test]
fn a_slow_reading_does_not_hide_a_change() {
    let (bus, d, app) = desk();
    let b = bus.clone();
    // the app needs a moment, and by then the first reading has passed it
    bus.when("/count", move |w| {
        w.slow = Duration::from_millis(1300);
        let b = b.clone();
        std::thread::spawn(move || { sleep(Duration::from_millis(300)); b.st().el("/said").name = "pressed Count".into() });
    });
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::Done));
}

#[test]
fn a_press_the_app_refuses_is_no_press() {
    let (bus, d, app) = desk();
    bus.answers("/count", |_| Ok(false));
    assert!(matches!(run(&d, &app, "Count", Act::Press), Err(Fail::Other(_))));
    bus.answers("/count", |_| Err(Miss::Gone));
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::NotKnown), "an error is no proof that nothing was done");
    // the button went away with its window, so the answer is an error; the app shows what it did
    bus.answers("/count", |w| { w.el("/said").name = "pressed Count".into(); Err(Miss::Gone) });
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::Done));
    bus.answers("/count", |_| Err(Miss::NoAnswer));
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::NotKnown));
    // it opens a dialog and answers when that is closed
    bus.answers("/count", |w| {
        w.add("/app", "/ask", said("dialog", "Delete all?", ON | state::MODAL, [0, 0, 200, 100], &[], &[]));
        Err(Miss::NoAnswer)
    });
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::Done));
}

#[test]
fn firefox_names_its_presses_when_asked_again() {
    let (bus, d, app) = desk();
    {
        let mut w = bus.st();
        w.kit = Some(Kit::Firefox);
        w.late.insert("/count".into());
        w.add("/box", "/page", said("document web", "Page", ON, [0, 0, 9, 9], &[], &[]));
        w.add("/page", "/words", said("paragraph", "words", ON, [0, 0, 9, 9], &[], &[]));
    }
    bus.when("/count", |w| w.el("/said").name = "pressed Count".into());
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::Done));
}

#[test]
fn a_text_is_read_back() {
    let (bus, d, app) = desk();
    assert_eq!(run(&d, &app, "Name:", set("new")), Ok(Outcome::Done));
    assert_eq!(run(&d, &app, "Name:", set("new")), Ok(Outcome::NoVisibleChange), "it was there");
    // Firefox on 22.04 says yes and stays as it was
    bus.when("/name", |_| {});
    assert_eq!(run(&d, &app, "Name:", set("other")), Ok(Outcome::NoVisibleChange));
    let why = |r| match r { Ok(Outcome::NotKnownBecause(why)) => why.to_string(), x => panic!("{x:?}") };
    // it takes only a part, or makes something else of it; what else the window says is no proof
    bus.when("/name", |w| {
        (w.el("/name").text, w.el("/name").count) = (Some("hel".into()), Some(3));
        w.el("/said").name = "name is hel".into();
    });
    assert!(why(run(&d, &app, "Name:", set("hello world"))).ends_with("\"hel\""));
    // a plain field of GTK 4 reads back as empty, whatever is in it
    (bus.st().el("/name").text, bus.st().el("/name").count) = (Some(String::new()), Some(3));
    bus.when("/name", |w| (w.el("/name").count, w.el("/said").name) = (Some(5), "name is again".into()));
    assert!(why(run(&d, &app, "Name:", set("again"))).contains("does not say"));
    // it turned into one that hides what it holds
    bus.when("/name", |w| (w.el("/name").text, w.el("/name").count) = (Some("●●●".into()), Some(3)));
    assert_eq!(run(&d, &app, "Name:", set("abc")), Ok(Outcome::NotKnown));
    (bus.st().el("/name").text, bus.st().el("/name").count) = (Some("old".into()), Some(3));
    bus.answers("/name", |_| Err(Miss::Gone));
    assert_eq!(run(&d, &app, "Name:", set("new")), Ok(Outcome::NotKnown));
    assert_eq!(run(&d, &app, "Password", set("x")), Ok(Outcome::NotKnown));
    // without a way to set it
    bus.st().el("/name").kinds.retain(|k| k != "EditableText");
    is_mouse(run(&d, &app, "Name:", set("x")));
    assert!(matches!(run(&d, &app, "Count", set("x")), Err(Fail::Other(_))));
    assert!(!bus.touched().contains(&"set /count".into()));
}

#[test]
fn a_line_of_a_list_is_selected_and_not_opened() {
    let (bus, d, app) = desk();
    bus.when("/two", |w| w.el("/two").states |= state::SELECTED);
    assert_eq!(run(&d, &app, "two", Act::Press), Ok(Outcome::Done));
    assert_eq!(run(&d, &app, "one", Act::Press), Ok(Outcome::NoVisibleChange));
    assert_eq!(bus.touched(), ["select /two", "select /one"]);
    // Qt: the list lets nothing be selected, and "Toggle" does nothing
    bus.st().el("/list").kinds.clear();
    bus.st().el("/one").actions = vec!["Toggle".into()];
    is_mouse(run(&d, &app, "one", Act::Press));
    assert_eq!(bus.touched().len(), 2);
}

#[test]
fn what_takes_no_press_needs_the_mouse_and_nothing_is_touched() {
    let (bus, d, app) = desk();
    bus.st().el("/tick").actions.clear();   // GTK 4 on 24.04
    d.see(&app).unwrap();
    for act in [Act::Type("x".into()), Act::Key("cmd+c".into()), Act::Scroll(None, Dir::Down, 3), Act::Click(20.0, 50.0), Act::Click(110.0, 15.0)] {
        is_mouse(d.target(&app, &act));
        is_mouse(d.act(&app, &act, &Target::default(), false).or_else(|f| if f == Fail::LookAgain { Err(needs_mouse("")) } else { Err(f) }));
    }
    is_mouse(run(&d, &app, "Tick", Act::Press));
    is_mouse(run(&d, &app, "Count", |id| Act::Scroll(Some(id), Dir::Down, 3)));
    assert!(bus.touched().is_empty());
    assert!(matches!(d.act(&app, &Act::Press("1-1".into()), &Target::default(), true), Err(Fail::Other(_))), "it has no mouse");
    let t = d.target(&app, &Act::Click(20.0, 15.0)).unwrap();
    assert_eq!(t.control.unwrap().name, "Count", "a point on a button is a press");
}

#[test]
fn only_a_page_can_be_scrolled_to_something() {
    let (bus, d, app) = desk();
    {
        let mut w = bus.st();
        w.kit = Some(Kit::Firefox);
        w.add("/box", "/page", said("document web", "Page", ON, [0, 0, 400, 400], &[], &[]));
        w.add("/page", "/below", said("link", "Below", ON & !state::SHOWING, [0, 2000, 50, 20], &["jump"], &["Action"]));
    }
    let scroll = |id| Act::Scroll(Some(id), Dir::Down, 1);
    bus.when("/below", |w| (w.el("/below").states, w.el("/below").place) = (ON, (Some([0, 100, 50, 20]), Some([0, 100, 50, 20]))));
    assert_eq!(run(&d, &app, "Below", scroll), Ok(Outcome::Done));
    // Firefox says "in sight" of what is below the edge
    (bus.st().el("/below").states, bus.st().el("/below").place) = (ON, (Some([0, 420, 50, 20]), Some([0, 420, 50, 20])));
    assert_eq!(run(&d, &app, "Below", scroll), Ok(Outcome::Done));
    assert_eq!(bus.touched().len(), 2);
    is_mouse(run(&d, &app, "Below", scroll));   // now it is there
    assert_eq!(bus.touched().len(), 2);
    // GTK says no, or ends the call with an error
    for no in [Ok(false), Err(Miss::Gone)] {
        bus.st().el("/below").states &= !state::SHOWING;
        bus.answers("/below", move |_| no);
        is_mouse(run(&d, &app, "Below", scroll));
    }
}

#[test]
fn another_process_or_another_control_means_look_again() {
    let (bus, d, app) = desk();
    let seen = d.see(&app).unwrap();
    let press = Act::Press(seen.controls[0].id.clone());
    let t = d.target(&app, &press).unwrap();
    assert!(d.act(&app, &press, &t, false).is_ok());
    bus.st().el("/count").name = "Delete all".into();
    assert_eq!(d.act(&app, &press, &t, false), Err(Fail::LookAgain));
    assert_eq!(d.target(&app, &press), Err(Fail::LookAgain));
    bus.st().el("/count").name = "Count".into();
    // the same name, but something else is in it now
    bus.st().add("/count", "/inner", label("Delete all", [12, 12, 20, 10]));
    assert_eq!(d.act(&app, &press, &t, false), Err(Fail::LookAgain));
    bus.st().el("/count").kids.pop();
    // something asks meanwhile
    bus.st().add("/app", "/ask", said("dialog", "Sure?", ON, [0, 0, 200, 100], &[], &[]));
    assert_eq!(d.act(&app, &press, &t, false), Err(Fail::LookAgain));
    bus.st().el("/app").kids.pop();
    assert!(d.act(&app, &press, &t, false).is_ok());
    bus.st().procs[1].started = 8;
    for r in [d.see(&app).err(), d.target(&app, &press).err(), d.act(&app, &press, &t, false).err()] {
        assert_eq!(r, Some(Fail::LookAgain), "another process has the number");
    }
    bus.st().procs.pop();
    assert_eq!(d.act(&app, &press, &t, false), Err(Fail::LookAgain), "it ended");
    assert_eq!(bus.touched().len(), 2);
}

#[test]
fn a_target_says_what_is_in_it_and_what_the_dialog_asks() {
    let (bus, d, app) = desk();
    {
        let mut w = bus.st();
        w.el("/count").name = String::new();
        w.add("/count", "/inner", label("Pay now", [12, 12, 20, 10]));
        w.add("/app", "/ask", said("dialog", "Send 100?", ON, [0, 0, 200, 100], &[], &[]));
        w.add("/ask", "/why", label("This cannot be undone.", [0, 0, 100, 10]));
        w.add("/ask", "/note", field("Note", "my words", [0, 20, 100, 10]));
        w.add("/ask", "/yes", button("Yes", [0, 40, 50, 10]));
    }
    let of = |d: &LinuxDriver| {
        let c = d.see(&app).unwrap().controls.into_iter().find(|c| c.role == "AXButton").unwrap();
        d.target(&app, &Act::Press(c.id)).unwrap()
    };
    assert_eq!(d.see(&app).unwrap().controls.iter().map(|c| c.name.clone()).collect::<Vec<_>>(), ["Note", "Yes"], "what asks comes first");
    bus.st().el("/win").states |= state::ACTIVE;
    let t = of(&d);
    assert_eq!(t.control.as_ref().unwrap().name, "Pay now");
    assert_eq!(t.under.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Pay now"]);
    assert_eq!(t.dialog, "Send 100? This cannot be undone.");
    assert!(!t.unsaid && !t.partial);
    bus.st().el("/inner").description = None;
    assert!(of(&d).unsaid);
    // a dialog that says nothing is still one, and a part that another process draws was not read
    bus.st().el("/ask").name = String::new();
    bus.st().el("/ask").kids.clear();
    bus.st().el("/box").kids.push(Obj { bus: ":1.99".into(), path: "/web".into() });
    let t = of(&d);
    assert_eq!((t.dialog.as_str(), t.partial), (NO_DIALOG_TEXT, true));
}

#[test]
fn the_user_comes_first() {
    let (bus, d, app) = desk();
    assert_eq!((d.idle_in(&app), d.front()), (None, None));
    let seen = d.see(&app).unwrap();
    let press = Act::Press(seen.controls[0].id.clone());
    let t = d.target(&app, &press).unwrap();
    bus.st().el("/win").states |= state::ACTIVE;
    assert_eq!((d.idle_in(&app), d.front()), (Some(Duration::ZERO), Some(app.clone())));
    assert!(matches!(d.act(&app, &press, &t, false), Err(Fail::Other(_))));
    bus.st().el("/win").states &= !state::ACTIVE;
    bus.st().open = false;
    assert!(matches!(d.act(&app, &press, &t, false), Err(Fail::Other(_))), "the screen is locked");
    bus.st().open = true;
    // Chrome never says it, and who does not answer does not say it either
    bus.st().kit = Some(Kit::Chromium);
    assert_eq!((d.idle_in(&app), d.front()), (Some(Duration::ZERO), None));
    bus.st().kit = None;
    bus.st().silent = true;
    assert_eq!(d.idle_in(&app), Some(Duration::ZERO));
    assert!(bus.touched().is_empty());
}

#[test]
fn what_was_switched_on_is_switched_off_after_the_last_session() {
    let (bus, d, app) = desk();
    bus.st().procs.push(proc(43, 1, "other", "/usr/bin/other"));
    bus.st().apps.push((obj("/app"), 43));
    let other = AppId { name: "other".into(), id: "other".into(), pid: 43, started: 7 };
    d.see(&app).unwrap();
    d.see(&other).unwrap();
    d.release(&app);
    assert_eq!(bus.st().switches, [true]);
    d.release(&other);
    d.release(&other);
    assert_eq!(bus.st().switches, [true, false]);
    // it was on already, or nobody knows
    for on in [Some(true), None] {
        let (bus, d, app) = desk();
        bus.st().on = on;
        d.see(&app).unwrap();
        d.release(&app);
        assert!(bus.st().switches.is_empty());
    }
}

#[test]
fn nothing_is_done_after_the_session_ended() {
    let (bus, d, app) = desk();
    let seen = d.see(&app).unwrap();
    let press = Act::Press(seen.controls[0].id.clone());
    let t = d.target(&app, &press).unwrap();
    d.release(&app);
    assert_eq!(d.act(&app, &press, &t, false), Err(stopped()));
    assert!(bus.touched().is_empty());
    // it ends just before the app is touched
    let press = Act::Press(d.see(&app).unwrap().controls[0].id.clone());
    let t = d.target(&app, &press).unwrap();
    let (d2, a2) = (d.clone(), app.clone());
    bus.st().meanwhile = Some(Box::new(move || d2.release(&a2)));
    assert_eq!(d.act(&app, &press, &t, false), Err(stopped()));
    assert!(bus.touched().is_empty());
    // it ends while the act waits for a change
    let press = Act::Press(d.see(&app).unwrap().controls[0].id.clone());
    let t = d.target(&app, &press).unwrap();
    let (d2, a2) = (d.clone(), app.clone());
    bus.when("/count", move |_| {
        let (d, a) = (d2.clone(), a2.clone());
        std::thread::spawn(move || d.release(&a));
    });
    let at = Instant::now();
    assert_eq!(d.act(&app, &press, &t, false), Ok(Outcome::NotKnown));
    assert!(at.elapsed() < Duration::from_secs(1));
}

#[test]
fn an_app_that_shows_nothing_says_what_to_do() {
    let of = |change: fn(&mut World)| std::thread::spawn(move || {
        let (bus, d, app) = desk();
        change(&mut bus.st());
        match d.see(&app) {
            Err(Fail::Other(why)) => why,
            x => panic!("{x:?}"),
        }
    });
    let chrome = of(|w| (w.kit, w.el("/win").kids) = (Some(Kit::Chromium), vec![]));
    let qt = of(|w| (w.built, w.apps) = (Some(Kit::Qt), vec![]));
    let other = of(|w| w.apps = vec![]);
    let silent = of(|w| w.silent = true);
    let gone = of(|w| w.el("/app").kids = vec![]);
    for (why, has) in [(chrome, "--force-renderer-accessibility"), (qt, "open it again"), (other, "shows no controls"), (silent, "does not answer"), (gone, "no window")] {
        let why = why.join().unwrap();
        assert!(why.contains(has), "{why}");
    }
    let (bus, d, app) = desk();
    bus.st().el("/win").states |= state::ICONIFIED;
    assert_eq!(d.see(&app), Err(Fail::Minimized));
    // it needs a moment after it was told to
    let (bus, d, app) = desk();
    let apps = std::mem::take(&mut bus.st().apps);
    std::thread::spawn(move || { sleep(Duration::from_millis(400)); bus.st().apps = apps; });
    assert!(d.see(&app).is_ok());
}

#[test]
fn too_much_is_marked() {
    let (bus, _, app) = desk();
    let mut d = LinuxDriver::new(System::X11, bus.clone(), None, None);
    d.max_nodes = 5;
    let seen = d.see(&app).unwrap();
    assert!(seen.left_out && !seen.controls.is_empty());
}

#[test]
fn an_app_is_found_by_its_id_and_by_the_name_the_user_knows() {
    let (bus, d, app) = desk();
    let installed = |text: &str, program: &str, binary: bool| Installed { entry: entry(&format!("[Desktop Entry]\n{text}\nExec={program}"), "C").unwrap(), program: program.into(), binary };
    {
        let mut w = bus.st();
        w.installed = vec![installed("Name=My Notes", "/usr/bin/notes", true), installed("Name=Big Browser", "/opt/big/start", false),
                           installed("Name=Packed\nX-Flatpak=org.x.Packed", "/usr/bin/flatpak", true), installed("Name=Script", "/usr/bin/script", false), installed("Name=Maps", "/usr/bin/maps", true)];
        w.procs.extend([proc(50, 1, "big", "/opt/big/big"), proc(51, 50, "big", "/opt/big/big"), proc(52, 51, "big", "/opt/big/big"), proc(60, 1, "org.x.Packed", "/usr/bin/xdg-dbus-proxy"), proc(70, 1, "", "/usr/bin/x (deleted)")]);
    }
    let known = AppId { name: "My Notes".into(), ..app.clone() };
    for name in ["notes", "NOTES", " My Notes ", "my notes"] {
        assert_eq!(d.resolve(name), Some(known.clone()), "{name}");
    }
    let id = |name: &str| d.resolve(name).map(|a| (a.name, a.id, a.pid));
    assert_eq!(id("big browser"), Some(("Big Browser".into(), "big".into(), 50)), "started by a script beside it; the process that started the others");
    assert_eq!(id("Packed"), Some(("Packed".into(), "org.x.Packed".into(), 60)));
    for name in ["Maps", "maps"] {
        assert_eq!(id(name), Some(("Maps".into(), "maps".into(), 0)), "it does not run");
    }
    for name in ["", "Script", "nobody", "x (deleted)"] {
        assert_eq!(id(name), None, "{name}");
    }
    assert_eq!(d.copies("NOTES"), [(known, Some("My notes".into()))]);
    assert_eq!(d.copies("big").into_iter().map(|c| (c.0.pid, c.1)).collect::<Vec<_>>(), [(50, None)]);
}

#[test]
fn an_app_is_not_opened_here() {
    let (bus, d, app) = desk();
    let open = |app: &AppId| {
        let t = d.target(app, &Act::Open).unwrap();
        d.act(app, &Act::Open, &t, false)
    };
    assert_eq!(open(&app), Ok(Outcome::AlreadyOpen));
    assert!(matches!(open(&AppId { pid: 0, ..app.clone() }), Err(Fail::Other(_))));
    assert!(bus.touched().is_empty() && d.activate(&app).is_err());
}

#[test]
fn without_the_bus_nothing_is_tried() {
    let (bus, d, _) = desk();
    assert!(d.about().look && d.about().act && !d.about().mouse && d.about().missing.is_empty());
    bus.st().no_bus = true;
    assert!(!d.about().look && !d.about().act && d.about().missing.len() == 1);
}

#[test]
fn a_line_of_a_control_changes_with_what_it_shows() {
    let (bus, d, app) = desk();
    d.see(&app).unwrap();
    let o = d.enter(&app, false).unwrap();
    let line = |path: &str| d.read(&o, false).unwrap().lines[&obj(path)].clone();
    let before = line("/tick");
    bus.st().el("/tick").states |= 1 << 12;   // the focus, which the user moves
    assert_eq!(line("/tick"), before);
    bus.st().el("/tick").states |= state::CHECKED;
    assert_ne!(line("/tick"), before);
    bus.st().el("/tick").description = None;
    assert_eq!(line("/tick"), None, "it did not say all");
    assert!(d.read(&o, false).unwrap().nodes.iter().any(Node::is_text));
}

/// The same path in another process.
fn foreign(path: &str) -> Obj {
    Obj { bus: ":1.99".into(), path: path.into() }
}

#[test]
fn nothing_of_another_process_is_read_or_touched() {
    let (bus, d, app) = desk();
    {
        let mut w = bus.st();
        w.apps.push((foreign("/other"), 77));
        let mut win = said("frame", "Terminal", ON, [0, 0, 400, 400], &[], &[]);
        win.kids = vec![foreign("/run")];
        w.els.insert(foreign("/victim"), win);
        w.els.insert(foreign("/run"), button("Run it", [0, 0, 10, 10]));
        w.els.insert(foreign("/words"), label("Words of another", [0, 0, 10, 10]));
    }
    let names = |d: &LinuxDriver| { let s = d.see(&app).unwrap(); (s.controls.into_iter().map(|c| c.name).collect::<Vec<_>>(), s.left_out) };
    let (all, false) = names(&d) else { panic!() };
    // as its window, also the active one
    for states in [ON, ON | state::ACTIVE] {
        bus.st().els.get_mut(&foreign("/victim")).unwrap().states = states;
        bus.st().el("/app").kids.insert(0, foreign("/victim"));
        assert_eq!(names(&d), (all.clone(), true));
        assert_eq!((d.idle_in(&app), d.copies("notes")[0].1.as_deref()), (None, Some("My notes")));
        bus.st().el("/app").kids.remove(0);
    }
    // as a part of its window
    bus.st().el("/box").kids.push(foreign("/run"));
    assert_eq!(names(&d), (all.clone(), true));
    bus.st().el("/box").kids.pop();
    // as the label of a field
    bus.st().label_of.insert("/name".into(), foreign("/words"));
    assert_eq!(names(&d), (all.clone(), true));
    bus.st().label_of.insert("/name".into(), obj("/said"));
    assert!(names(&d).0.contains(&"pressed none".to_string()));
    // an address that can change hands is nobody's
    let given = Obj { bus: "org.notes".into(), path: "/app".into() };
    {
        let mut w = bus.st();
        let (mut top, mut win) = (w.els[&obj("/app")].clone(), w.els[&obj("/win")].clone());
        win.kids = vec![];
        top.kids = vec![Obj { path: "/win".into(), ..given.clone() }];
        w.els.insert(top.kids[0].clone(), win);
        w.els.insert(given.clone(), top);
        w.apps[0].0 = given;
    }
    assert!(matches!(d.see(&app), Err(Fail::Other(_))));
    assert!(d.copies("notes")[0].1.is_none());
    assert!(bus.touched().is_empty());
}

#[test]
fn what_is_touched_belongs_to_the_process_that_was_judged() {
    let (bus, d, app) = desk();
    let seen = d.see(&app).unwrap();
    let press = Act::Press(seen.controls[0].id.clone());
    let t = d.target(&app, &press).unwrap();
    // between the reading and the act the app gives up its address, and another one has it
    let b = bus.clone();
    bus.st().meanwhile = Some(Box::new(move || b.st().apps[0].1 = 77));
    assert_eq!(d.act(&app, &press, &t, false), Err(Fail::LookAgain));
    assert!(bus.touched().is_empty());
}

#[test]
fn an_element_that_changed_since_the_reading_is_not_touched() {
    type Change = fn(&mut World);
    let changes: [Change; 5] = [|w| w.el("/count").name = "Delete all".into(), |w| w.el("/count").role = "link".into(), |w| w.el("/inner").name = "Delete all".into(),
                                |w| { w.els.remove(&obj("/count")); }, |w| w.procs[1].id = "other".into()];
    for (i, change) in changes.into_iter().enumerate() {
        let (bus, d, app) = desk();
        bus.st().add("/count", "/inner", label("all", [12, 12, 20, 10]));
        let press = Act::Press(d.see(&app).unwrap().controls[0].id.clone());
        let t = d.target(&app, &press).unwrap();
        let b = bus.clone();
        bus.st().meanwhile = Some(Box::new(move || {
            let gone = b.st().els[&obj("/count")].clone();
            change(&mut b.st());
            // its actions are still told
            if i == 3 { b.st().late.insert(gone.name); }
        }));
        let r = d.act(&app, &press, &t, false);
        assert!(r == Err(Fail::LookAgain) || (i == 3 && r.is_err()), "{i}: {r:?}");
        assert!(bus.touched().is_empty(), "{i}");
    }
    // a field that now hides what is typed
    let (bus, d, app) = desk();
    let set = Act::SetText(d.see(&app).unwrap().controls[2].id.clone(), "x".into());
    let t = d.target(&app, &set).unwrap();
    let b = bus.clone();
    bus.st().on_lock = Some(Box::new(move || b.st().el("/name").role = "password text".into()));
    assert_eq!(d.act(&app, &set, &t, false), Err(Fail::LookAgain));
    assert!(bus.touched().is_empty());
}

#[test]
fn a_stop_while_the_screen_is_looked_at_still_counts() {
    let (bus, d, app) = desk();
    let press = Act::Press(d.see(&app).unwrap().controls[0].id.clone());
    let t = d.target(&app, &press).unwrap();
    let (d2, a2) = (d.clone(), app.clone());
    bus.st().on_lock = Some(Box::new(move || d2.release(&a2)));
    assert_eq!(d.act(&app, &press, &t, false), Err(stopped()));
    assert!(bus.touched().is_empty());
}

#[test]
fn a_click_counts_only_in_a_window_of_the_same_size() {
    let (bus, d, app) = desk();
    let click = Act::Click(20.0, 15.0);
    let size = |w, h| { let at = Some([0, 0, w, h]); bus.st().el("/win").place = (at, at) };
    d.see(&app).unwrap();
    size(401, 400);
    assert_eq!(d.target(&app, &click).unwrap().control.unwrap().name, "Count");
    for (w, h) in [(420, 400), (400, 380), (0, 0)] {
        size(w, h);
        assert_eq!(d.target(&app, &click), Err(Fail::LookAgain), "{w} {h}");
    }
    d.see(&app).unwrap();
    assert_eq!(d.target(&app, &click), Err(Fail::LookAgain), "a size nobody knows");
}

#[test]
fn a_menu_is_not_opened_on_x11_where_it_takes_the_keys() {
    let (bus, d, app) = desk();
    // GTK 3: a button does not say that it opens a menu, but has its lines in it
    bus.st().add("/box", "/list button", said("toggle button", "List", ON, [300, 10, 20, 20], &["click"], &["Action"]));
    bus.st().add("/list button", "/its line", said("menu item", "Open", 0, [0; 4], &[], &[]));
    is_mouse(run(&d, &app, "List", Act::Press));
    for (i, (role, states)) in [("combo box", ON), ("menu", ON), ("toggle button", ON | state::HAS_POPUP)].into_iter().enumerate() {
        bus.st().add("/box", &format!("/m{i}"), said(role, &format!("M{i}"), states, [300, 10, 20, 20], &["press"], &["Action"]));
        is_mouse(run(&d, &app, &format!("M{i}"), Act::Press));
    }
    // GTK 4: the button is somewhere in it
    for (i, (role, states)) in [("combo box", ON), ("button", ON | state::HAS_POPUP), ("button", ON)].into_iter().enumerate() {
        bus.st().add("/box", &format!("/o{i}"), said(role, "", states, [300, 10, 20, 20], &[], &[]));
        bus.st().add(&format!("/o{i}"), &format!("/g{i}"), said("generic", "", ON, [300, 10, 20, 20], &[], &[]));
        let up = if i == 2 { "/o2".into() } else { format!("/g{i}") };
        bus.st().add(&up, &format!("/b{i}"), button(&format!("B{i}"), [300, 10, 20, 20]));
        is_mouse(run(&d, &app, &format!("B{i}"), Act::Press));
    }
    assert!(bus.touched().is_empty());
    // in a web page it is a part of the page, and on Wayland it takes nothing
    bus.st().kit = Some(Kit::Firefox);
    bus.st().add("/box", "/page", said("document web", "Page", ON, [0, 0, 9, 9], &[], &[]));
    bus.st().add("/page", "/more", said("push button", "More", ON | state::HAS_POPUP, [0, 0, 9, 9], &["press"], &["Action"]));
    assert!(run(&d, &app, "More", Act::Press).is_ok());
    bus.st().kit = None;
    let d = LinuxDriver::new(System::Wayland, bus.clone(), None, None);
    assert!(run(&d, &app, "M0", Act::Press).is_ok());
}

#[test]
fn an_app_cannot_make_a_reading_endless() {
    let (bus, _, app) = desk();
    let mut d = LinuxDriver::new(System::X11, bus.clone(), None, None);
    d.max_nodes = 50;
    {
        let mut w = bus.st();
        for i in 0..5000 {
            w.add("/app", &format!("/d{i}"), said("dialog", "x", ON, [0, 0, 9, 9], &[], &[]));
            w.add("/box", &format!("/h{i}"), said("label", "x", 0, [0, 0, 9, 9], &[], &[]));   // not in sight
        }
        w.el("/win").states |= state::ACTIVE;
    }
    assert!(d.see(&app).unwrap().left_out);
    assert!(bus.st().asked < 1000, "{}", bus.st().asked);
    assert_eq!(d.idle_in(&app), Some(Duration::ZERO));
    bus.st().el("/win").states &= !state::ACTIVE;
    assert_eq!(d.idle_in(&app), Some(Duration::ZERO), "one that was not read may be the active one");
    // what is not in sight is no node, but is asked too
    let (bus, _, app) = desk();
    let mut d = LinuxDriver::new(System::X11, bus.clone(), None, None);
    d.max_nodes = 50;
    for i in 0..2500 {
        bus.st().add("/box", &format!("/h{i}"), said("label", "x", 0, [0, 0, 9, 9], &[], &[]));
    }
    assert!(d.see(&app).unwrap().left_out);
    assert!(bus.st().asked < 1000, "{}", bus.st().asked);
    // a name is read to a limit, and what is cut is not all that was said
    let (bus, d, app) = desk();
    {
        let mut w = bus.st();
        let mut up = "/win".to_string();
        for i in 0..20 {
            let path = format!("/n{i}");
            w.add(&up, &path, button("", [300, 300, 9, 9]));
            up = path;
        }
        for i in 0..5 {
            w.add(&up, &format!("/big{i}"), label(&"a".repeat(1_000_000), [300, 300, 9, 9]));
        }
    }
    let o = { d.see(&app).unwrap(); d.enter(&app, true).unwrap() };
    let s = d.read(&o, false).unwrap();
    assert!(s.nodes.iter().map(|n| n.name.len()).sum::<usize>() < 100_000);
    let top = d.see(&app).unwrap().controls.into_iter().find(|c| c.name.starts_with("aaa")).unwrap();
    assert!(d.target(&app, &Act::Press(top.id)).unwrap().unsaid);
}

#[test]
fn an_app_nobody_knows_is_in_front_until_it_says_it_is_not() {
    let (bus, d, app) = desk();
    for (kit, idle) in [(Kit::Other, Some(Duration::ZERO)), (Kit::Chromium, Some(Duration::ZERO)), (Kit::Gtk3, None), (Kit::Gtk4, None), (Kit::Qt, None), (Kit::Firefox, None)] {
        bus.st().kit = Some(kit);
        assert_eq!(d.idle_in(&app), idle, "{kit:?}");
    }
}

#[test]
fn programs_of_one_folder_are_not_one_app() {
    let (bus, d, _) = desk();
    let e = |name: &str, p: &str| Installed { entry: entry(&format!("[Desktop Entry]\nName={name}\nExec={p}"), "C").unwrap(), program: p.into(), binary: true };
    bus.st().installed = vec![e("Mines", "/usr/games/gnome-mines"), e("AisleRiot Solitaire", "/usr/games/sol"), e("Set up Big", "/opt/big/setup"), e("Big", "/opt/big/start"), e("Big Browser", "/opt/big/big")];
    bus.st().procs.extend([proc(90, 1, "sol", "/usr/games/sol"), proc(91, 1, "big", "/opt/big/big")]);
    let of = |name: &str| d.resolve(name).map(|a| (a.name, a.id, a.pid));
    assert_eq!(of("Mines"), Some(("Mines".into(), "gnome-mines".into(), 0)));
    assert_eq!(of("sol"), Some(("AisleRiot Solitaire".into(), "sol".into(), 90)));
    // the user is asked about the process that is used
    assert_eq!(of("Set up Big"), Some(("Big Browser".into(), "big".into(), 91)));
}

#[test]
fn gtk_4_lists_only_what_is_really_there() {
    let (bus, d, app) = desk();
    {
        let mut w = bus.st();
        w.kit = Some(Kit::Gtk4);
        w.el("/box").kids.clear();
        for (i, tab) in ["first", "second", "third"].into_iter().enumerate() {
            let states = if i == 0 { ON | state::SELECTED } else { ON };
            w.add("/box", &format!("/{tab} tab"), said("page tab", tab, states, [100 * i as i32, 0, 90, 20], &["click"], &["Action"]));
            w.add("/box", &format!("/{tab}"), said("panel", "", ON, [0, 200, 400, 200], &[], &[]));
            w.pages.insert(format!("/{tab} tab"), obj(&format!("/{tab}")));
            w.add(&format!("/{tab}"), &format!("/in {tab}"), button(&format!("In {tab}"), [10, 210, 80, 20]));
        }
        // a page without a tab, and one that says no place
        w.add("/box", "/wizard", button("Later", [10, 210, 80, 20]));
        w.never_drawn.insert("/wizard".into());
        w.add("/box", "/nowhere", Said { place: (None, None), ..button("Nowhere", [0; 4]) });
        // a long page that is scrolled, with a button below it, and a list
        w.add("/first", "/scroller", said("generic", "", ON, [0, 240, 400, 60], &[], &[]));
        w.add("/scroller", "/long", said("generic", "", ON, [0, 140, 400, 2000], &[], &[]));
        for (name, y) in [("Above", 200), ("Line", 250), ("Below", 340)] {
            w.add("/long", &format!("/{name}"), button(name, [0, y, 80, 20]));
        }
        w.add("/first", "/ok", button("OK", [10, 340, 80, 20]));
        w.add("/first", "/rows", said("list", "", ON, [200, 340, 100, 40], &[], &["Selection"]));
        w.add("/rows", "/row 1", said("list item", "row 1", ON, [200, 340, 100, 20], &[], &[]));
        w.add("/rows", "/row 9", said("list item", "row 9", ON, [200, 385, 100, 20], &[], &[]));
        // what is open over the window lies beside its button
        w.add("/ok", "/pop", said("generic", "", ON, [0, 365, 200, 30], &[], &[]));
        w.add("/pop", "/sure", button("Sure", [10, 370, 80, 20]));
    }
    let names: Vec<_> = d.see(&app).unwrap().controls.into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["first", "In first", "Line", "OK", "Sure", "row 1", "second", "third"]);
    // the last one in a place is on top only when it is there
    assert_eq!(d.target(&app, &Act::Click(15.0, 215.0)).unwrap().control.unwrap().name, "In first");
    assert_eq!(d.target(&app, &Act::Click(15.0, 345.0)).unwrap().control.unwrap().name, "OK");
}

#[test]
fn a_button_is_not_pressed_when_the_label_that_names_it_changed() {
    let (bus, d, app) = desk();
    bus.st().add("/box", "/go", button("", [200, 10, 40, 20]));
    bus.st().add("/box", "/says", label("Save", [250, 10, 40, 20]));
    bus.st().label_of.insert("/go".into(), obj("/says"));
    assert!(run(&d, &app, "Save", Act::Press).is_ok());
    let b = bus.clone();
    bus.st().meanwhile = Some(Box::new(move || b.st().el("/says").name = "Delete".into()));
    assert_eq!(run(&d, &app, "Save", Act::Press), Err(Fail::LookAgain));
    assert_eq!(bus.touched(), ["press 0 /go"]);
}

#[test]
fn a_bus_that_hangs_does_not_hold_the_app_when_it_quits() {
    let (bus, d, app) = desk();
    d.see(&app).unwrap();
    bus.st().slow = Duration::from_secs(5);
    let t = Instant::now();
    d.quit();
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn when_the_app_quits_all_is_over_and_the_switch_goes_back() {
    let (bus, d, app) = desk();
    let press = Act::Press(d.see(&app).unwrap().controls[0].id.clone());
    let t = d.target(&app, &press).unwrap();
    d.quit();
    assert_eq!(bus.st().switches, [true, false]);
    assert_eq!(d.act(&app, &press, &t, false), Err(stopped()));
    assert!(bus.touched().is_empty());
}
