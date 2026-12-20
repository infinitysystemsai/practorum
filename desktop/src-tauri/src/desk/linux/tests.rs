// The driver over a scripted bus, on every system: no app and no accessibility bus is touched.

#[cfg(target_os = "linux")]
mod live;

use std::collections::HashSet;

use super::read::{Node, Said};
use super::rules::{entry, Rect};
use super::*;
use crate::desk::driver::{Dir, NO_DIALOG_TEXT};

type Hook = Box<dyn FnMut(&mut World) -> Result<bool, Miss> + Send>;

/// What the bus of the tests answers.
#[derive(Default)]
struct World {
    els: HashMap<Obj, Said>,
    apps: Vec<(Obj, i32)>,
    kit: Option<Kit>,
    built: Option<Kit>,
    labels: HashMap<String, String>,
    procs: Vec<Proc>,
    installed: Vec<Installed>,
    no_bus: bool,
    silent: bool,
    open: bool,
    on: Option<bool>,
    switches: Vec<bool>,
    /// What each touch of an element does: its path → the change. Without one the app says yes and nothing happens.
    does: HashMap<String, Hook>,
    touched: Vec<String>,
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

struct Fake(Mutex<World>);

impl Fake {
    fn st(&self) -> MutexGuard<'_, World> {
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
    fn switch(&self, on: bool) {
        let mut w = self.st();
        w.on = Some(on);
        w.switches.push(on);
    }
    fn apps(&self, _: &Clock) -> Result<Vec<(Obj, i32)>, Miss> {
        Ok(self.st().apps.clone())
    }
    fn kit(&self, _: &Obj, _: &Clock) -> Result<Kit, Miss> {
        Ok(self.awake()?.kit.unwrap_or(Kit::Gtk3))
    }
    fn ask(&self, of: &[Obj], _: Kit, _: &Clock) -> Result<Vec<Option<Said>>, Miss> {
        let w = self.awake()?;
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
    fn labels(&self, of: &[Obj], _: &Clock) -> Result<Vec<String>, Miss> {
        let w = self.awake()?;
        Ok(of.iter().map(|o| w.labels.get(&o.path).cloned().unwrap_or_default()).collect())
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
    fn locked(&self) -> bool {
        !self.st().open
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
fn desk() -> (Arc<Fake>, Arc<LinuxDriver>, AppId) {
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
    (bus.clone(), Arc::new(LinuxDriver::new(System::X11, bus)), AppId { name: "notes".into(), id: "notes".into(), pid: 42, started: 7 })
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
fn a_press_the_app_refuses_is_no_press() {
    let (bus, d, app) = desk();
    bus.answers("/count", |_| Ok(false));
    assert!(matches!(run(&d, &app, "Count", Act::Press), Err(Fail::Other(_))));
    bus.answers("/count", |_| Err(Miss::Gone));
    assert_eq!(run(&d, &app, "Count", Act::Press), Err(Fail::LookAgain));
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
    // a plain field of GTK 4 reads back as empty, whatever is in it
    (bus.st().el("/name").text, bus.st().el("/name").count) = (Some(String::new()), Some(3));
    bus.when("/name", |w| w.el("/name").count = Some(5));
    assert!(matches!(run(&d, &app, "Name:", set("again")), Ok(Outcome::NotKnownBecause(_))));
    bus.when("/name", |w| w.el("/said").name = "name is again".into());
    assert_eq!(run(&d, &app, "Name:", set("again")), Ok(Outcome::Done), "something else shows it");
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
    let mut d = LinuxDriver::new(System::X11, bus.clone());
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
