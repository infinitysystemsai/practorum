// The driver in real apps, on a machine made for it: PRACTORUM_LIVE_DESK=1, which only CI sets (desk.yml). It starts its own
// apps; another one has the focus all the time and must keep it.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use crate::desk::linux::atspi::{Atspi, Wire};
use crate::desk::linux::screen::Screen;
use crate::desk::linux::x11::{StopKeys, Took, X11};
use crate::desk::linux::*;
use crate::desk::system::never;

mod gnome;

const SECRET: &str = "open-sesame-42";

/// One at a time: they share the screen.
static ONE: Mutex<()> = Mutex::new(());

fn live() -> Option<MutexGuard<'static, ()>> {
    std::env::var("PRACTORUM_LIVE_DESK").is_ok_and(|v| v == "1").then(|| lock(&ONE))
}

fn file(name: &str) -> String {
    format!("{}/tests-live/{name}", env!("CARGO_MANIFEST_DIR"))
}

struct App {
    child: Child,
    said: Arc<Mutex<Vec<String>>>,
}

impl App {
    fn start(cmd: &[&str]) -> App {
        let mut child = Command::new(cmd[0]).args(&cmd[1..]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let said: Arc<Mutex<Vec<String>>> = Arc::default();
        let (out, to) = (child.stdout.take().unwrap(), said.clone());
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).for_each(|l| lock(&to).push(l)));
        App { child, said }
    }
    fn pid(&self) -> i32 {
        self.child.id() as i32
    }
    fn has(&self, line: &str) -> bool {
        lock(&self.said).iter().any(|l| l == line)
    }
    fn says(&self, line: &str) {
        wait(line, || self.has(line).then_some(()));
    }
    fn signal(&self, n: i32) {
        unsafe { libc::kill(self.pid(), n) };
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.signal(libc::SIGCONT);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The user types in the app in front the whole time. Every letter must arrive there.
struct Typist<'a> {
    front: &'a App,
    before: String,
    stop: Arc<AtomicBool>,
    types: Option<std::thread::JoinHandle<String>>,
}

impl Drop for Typist<'_> {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);   // a test that failed types no more
        let _ = self.types.take().map(std::thread::JoinHandle::join);
    }
}

impl<'a> Typist<'a> {
    fn start(front: &'a App) -> Typist<'a> {
        const LETTERS: &str = "abcdefghij";
        let stop = Arc::<AtomicBool>::default();
        let over = stop.clone();
        let types = std::thread::spawn(move || {
            let mut sent = String::new();
            while !over.load(Relaxed) {
                Command::new("xdotool").args(["type", "--delay", "40", LETTERS]).status().unwrap();
                sent += LETTERS;
            }
            sent
        });
        Typist { front, before: Self::text(front), stop, types: Some(types) }
    }
    fn text(front: &App) -> String {
        lock(&front.said).iter().rev().find_map(|l| l.strip_prefix("text Typing=").map(str::to_string)).unwrap_or_default()
    }
    /// How many were sent, and how many of them did not arrive.
    fn end(mut self) -> (usize, usize) {
        self.stop.store(true, Relaxed);
        let all = std::mem::take(&mut self.before) + &self.types.take().unwrap().join().unwrap();
        let at = Instant::now();
        while Self::text(self.front) != all && at.elapsed() < Duration::from_secs(3) {
            sleep(Duration::from_millis(50));
        }
        (all.len(), all.len() - Self::text(self.front).len().min(all.len()))
    }
    fn all_arrived(self) {
        let (sent, lost) = self.end();
        println!("  typed all the time: {sent} letters, {lost} lost");
        assert!(sent > 0 && lost == 0);
    }
}

/// What the app in front said that is not from the typing.
fn front_noticed(front: &App, before: usize) -> Vec<String> {
    lock(&front.said)[before..].iter().filter(|l| !l.starts_with("text Typing=") && !l.starts_with("key ")).cloned().collect()
}

fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let at = Instant::now();
    loop {
        if let Some(t) = f() {
            return t;
        }
        assert!(at.elapsed() < Duration::from_secs(30), "waited for: {what}");
        sleep(Duration::from_millis(100));
    }
}

fn system() -> System {
    System::here()
}

fn driver() -> LinuxDriver {
    let mut bus = Atspi::default();
    bus.open = true;   // nobody is logged in here
    LinuxDriver::new(system(), Arc::new(bus), (system() == System::X11).then(|| Arc::new(X11::default()) as Arc<dyn Screen>), None)
}

fn of(d: &LinuxDriver, pid: i32) -> AppId {
    let p = d.bus.process(pid).unwrap();
    app_id(&p, &d.bus.installed())
}

/// Look, find the control, and do it, as a session does.
fn run(d: &LinuxDriver, app: &AppId, name: &str, act: impl Fn(String) -> Act) -> Result<Outcome, Fail> {
    run_in(d, app, name, false, act)
}

fn run_in(d: &LinuxDriver, app: &AppId, name: &str, front_mode: bool, act: impl Fn(String) -> Act) -> Result<Outcome, Fail> {
    let seen = d.see(app)?;
    let c = seen.controls.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no {name}: {:?}", seen.controls));
    let act = act(c.id.clone());
    let at = Instant::now();
    let r = d.target(app, &act).and_then(|t| {
        assert!(!format!("{t:?}").contains(SECRET));
        d.act(app, &act, &t, front_mode)
    });
    println!("  {name}: {r:?} in {} ms", at.elapsed().as_millis());
    r
}

/// All the bus says about an app: for the log of a test that fails.
fn dump(d: &LinuxDriver, pid: i32) {
    let clock = Clock::new(Duration::from_secs(5), &NEVER);
    let mut open: Vec<(usize, Obj)> = d.bus.apps(&clock).unwrap_or_default().into_iter().filter(|a| a.1 == pid).map(|a| (0, a.0)).collect();
    while let Some((deep, o)) = open.pop() {
        let Some(s) = d.bus.ask(&[o], Kit::Firefox, &clock).ok().and_then(|mut s| s.pop().flatten()) else { continue };
        println!("{:1$}{2:?} {3:?} {4:x} {5:?} {6:?}", "", 2 + 2 * deep, s.role, s.name, s.states, s.actions, s.place.0);
        open.extend(s.kids.into_iter().rev().filter(|_| deep < 12).map(|k| (deep + 1, k)));
    }
}

fn set(text: &str) -> impl Fn(String) -> Act {
    move |id| Act::SetText(id, text.into())
}

fn works_in(kit: &str, cmd: &[&str]) {
    println!("{kit}");
    let d = driver();
    let was = d.bus.switched();
    let front = App::start(&["python3", &file("desk-app-gtk.py"), "3", "front"]);
    front.says("focus Typing");
    let fid = of(&d, front.pid());
    d.see(&fid).unwrap();   // it switches the controls on, which Qt must know at its start
    assert_eq!(d.bus.switched(), Some(true));
    let test = App::start(cmd);
    let app = of(&d, test.pid());
    let title = wait("its window", || d.copies(&app.id).into_iter().find(|c| c.0.pid == app.pid).and_then(|c| c.1));
    assert!(title.starts_with("Desk test"), "{title}");
    if system() == System::X11 {
        wait("the other app in front", || {
            Command::new("wmctrl").args(["-a", "Desk front gtk3"]).status().unwrap();
            sleep(Duration::from_millis(300));
            (d.idle_in(&app).is_none() && d.idle_in(&fid).is_some()).then_some(())
        });
    }
    let (before, mine) = (lock(&front.said).len(), lock(&test.said).len());
    let reads = |when: &str| {
        let o = d.enter(&app, true).unwrap();
        let ms = [0; 4].map(|_| { let t = Instant::now(); d.read(&o, true).unwrap(); t.elapsed().as_millis() });
        println!("  a reading {when}: {ms:?} ms");
    };
    reads("alone");
    let typist = Typist::start(&front);
    reads("while letters are typed");

    let seen = d.see(&app).unwrap();
    reads("after a picture");
    println!("  id {:?}, {} controls, left out: {}", app.id, seen.controls.len(), seen.left_out);
    for c in &seen.controls[..seen.controls.len().min(12)] {
        println!("  {c:?}");
    }
    assert!(!format!("{seen:?}").contains(SECRET));
    assert!(seen.controls.iter().any(|c| c.name == "Password" && c.secure), "{:?}", seen.controls);
    let whole = d.read(&d.enter(&app, false).unwrap(), true).unwrap();
    assert!(!format!("{whole:?}").contains(SECRET));
    let frame = |name: &str| seen.controls.iter().find(|c| c.name == name).unwrap().frame;
    assert!(frame("Count")[2] > 0.0 && frame("Count")[1] < frame("Ready")[1] && frame("Ready")[1] < frame("Report name")[1]);

    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::Done));
    test.says("pressed name=Count 1");
    match run(&d, &app, "Ready", Act::Press) {
        Err(Fail::NeedsMouse(_)) if kit == "gtk4" => assert!(!test.has("checked True")),
        r => {
            assert_eq!(r, Ok(Outcome::Done));
            test.says("checked True");
        }
    }
    let r = run(&d, &app, "Report name", set("hello there")).unwrap();
    assert_eq!(r, Outcome::Done);
    test.says("text Report name=hello there");
    assert_eq!(run(&d, &app, "Password", set("other")), Ok(Outcome::NotKnown));
    test.says("password has 5");
    let list = seen.controls.iter().find(|c| c.role == "AXRow").map(|c| c.name.clone());
    if let Some(name) = list {
        match run(&d, &app, &name, Act::Press) {
            Err(Fail::NeedsMouse(_)) if kit.starts_with("qt") => {}
            r => {
                assert_eq!(r, Ok(Outcome::Done), "{name}");
                test.says(&format!("selected {name}"));
            }
        }
    }

    // the user noticed nothing
    assert!(d.idle_in(&app).is_none() && d.idle_in(&fid).is_some());
    assert_eq!(front_noticed(&front, before), [] as [String; 0]);
    assert!(!lock(&test.said)[mine..].iter().any(|l| l.starts_with("focus") || l.starts_with("key") || l == "active True"), "{:?}", lock(&test.said));

    // it hangs
    let press = Act::Press(d.see(&app).unwrap().controls[0].id.clone());
    let t = d.target(&app, &press).unwrap();
    test.signal(libc::SIGSTOP);
    for what in ["see", "act"] {
        let at = Instant::now();
        let r = if what == "see" { d.see(&app).map(drop) } else { d.act(&app, &press, &t, false).map(drop) };
        println!("  asleep, {what}: {r:?} in {} ms", at.elapsed().as_millis());
        assert!(matches!(r, Err(Fail::Other(_))) && at.elapsed() < Duration::from_secs(2));
    }
    test.signal(libc::SIGCONT);
    typist.all_arrived();

    d.release(&app);
    assert_eq!(d.bus.switched(), Some(true));
    d.release(&fid);
    assert_eq!(d.bus.switched(), was);
}

#[test]
fn it_works_in_gtk_3() {
    let Some(_one) = live() else { return };
    works_in("gtk3", &["python3", &file("desk-app-gtk.py"), "3"]);
}

#[test]
fn it_works_in_gtk_4() {
    let Some(_one) = live() else { return };
    works_in("gtk4", &["python3", &file("desk-app-gtk.py"), "4"]);
}

#[test]
fn it_works_in_qt() {
    let Some(_one) = live() else { return };
    let has = |v: &str| Command::new("python3").args(["-c", &format!("import PyQt{v}.QtWidgets")]).status().unwrap().success();
    let all: Vec<&str> = ["5", "6"].into_iter().filter(|v| has(v)).collect();
    assert!(!all.is_empty());
    for v in all {
        works_in(&format!("qt{v}"), &["python3", &file("desk-app-qt.py"), v]);
    }
}

/// What opens over a window may take the keys of the user. Each thing that takes a press is pressed without the rules, while letters
/// are typed elsewhere: what makes one of them go away must be one the driver leaves alone.
fn opens_menus(kit: &str, cmd: &[&str]) {
    println!("{kit}, menus");
    let d = driver();
    let front = App::start(&["python3", &file("desk-app-gtk.py"), "3", "front"]);
    front.says("focus Typing");
    let fid = of(&d, front.pid());
    d.see(&fid).unwrap();
    let test = App::start(cmd);
    let app = of(&d, test.pid());
    wait("its window", || d.copies(&app.id).into_iter().find(|c| c.0.pid == app.pid).and_then(|c| c.1));
    let to_front = || wait("the other app in front", || {
        Command::new("wmctrl").args(["-a", "Desk front gtk3"]).status().unwrap();
        sleep(Duration::from_millis(300));
        (d.idle_in(&app).is_none() && d.idle_in(&fid).is_some()).then_some(())
    });
    to_front();
    let has = |d: &LinuxDriver, name: &str| d.see(&app).unwrap().controls.iter().any(|c| c.name == name);
    assert!(has(&d, "Count") && has(&d, "In this tab") && !has(&d, "In the other tab"));

    let typist = Typist::start(&front);
    let pressable: Vec<Control> = d.see(&app).unwrap().controls.into_iter().filter(|c| c.can_press).collect();
    let alone: Vec<String> = pressable.into_iter().filter(|c| d.target(&app, &Act::Press(c.id.clone())).is_ok() && matches!(d.background(&app), Err(Fail::NeedsMouse(_)))).map(|c| format!("{} {:?}", c.role, c.name)).collect();
    println!("  left alone: {alone:?}");
    assert!(!alone.is_empty());
    assert!(run(&d, &app, "Count", Act::Press).is_ok());
    typist.all_arrived();

    let read = || d.read(&d.enter(&app, true).unwrap(), true).unwrap();
    let all: Vec<Obj> = read().nodes.iter().filter(|n| n.press).map(|n| n.obj.clone()).collect();
    assert!(!all.is_empty());
    // a tab that was open once and is not now
    if kit.starts_with("gtk") {
        for (there, not) in [("In the other tab", "In this tab"), ("In this tab", "In the other tab")] {
            test.signal(libc::SIGUSR1);
            wait(there, || (has(&d, there) && !has(&d, not)).then_some(()));
        }
    }
    let mut bad = vec![];
    for el in all {
        to_front();
        let s = read();
        let Some((i, n)) = s.nodes.iter().enumerate().find(|(_, n)| n.obj == el && n.press) else { continue };
        let clock = Clock::new(READ, &NEVER);
        let names = d.bus.actions(std::slice::from_ref(&el), &clock).unwrap().remove(0);
        let Some(press) = rules::press(n.role, n.web, &names) else { continue };
        let typist = Typist::start(&front);
        let said = d.bus.press(&el, press, &clock);
        sleep(Duration::from_millis(900));
        let (_, lost) = typist.end();
        println!("  {} {:?} popup {}: pressed {said:?}, {lost} letters lost, left alone: {}", n.role, n.name, n.states & state::HAS_POPUP != 0, s.opens_menu(i));
        if lost > 0 && !s.opens_menu(i) {
            bad.push(n.name.clone());
        }
        for _ in 0..2 {
            Command::new("xdotool").args(["key", "Escape"]).status().unwrap();
            sleep(Duration::from_millis(200));
        }
    }
    if !bad.is_empty() {
        dump(&d, app.pid);
    }
    assert!(bad.is_empty(), "{bad:?}");
    d.release(&app);
    d.release(&fid);
}

#[test]
fn what_takes_the_keys_of_the_user_is_left_alone() {
    let Some(_one) = live() else { return };
    if system() != System::X11 {
        return;
    }
    opens_menus("gtk3", &["python3", &file("desk-app-gtk.py"), "3", "menus"]);
    opens_menus("gtk4", &["python3", &file("desk-app-gtk.py"), "4", "menus"]);
    opens_menus("qt5", &["python3", &file("desk-app-qt.py"), "5", "menus"]);
}

/// A bus that hangs takes nothing in: sending would wait for ever.
#[test]
fn a_bus_that_hangs_holds_nobody() {
    let Some(_one) = live() else { return };
    let bus = App::start(&["dbus-daemon", "--session", "--nofork", "--print-address"]);
    let at = wait("its address", || lock(&bus.said).first().cloned());
    let wire = Wire::new(zbus::blocking::connection::Builder::address(at.as_str()).unwrap().build().unwrap());
    let ask = |n: usize| {
        let one = || zbus::Message::method_call("/x", "Ping").unwrap().destination("org.freedesktop.DBus").unwrap().build(&"a".repeat(8000)).unwrap();
        (0..n).map(|_| Some(one())).collect::<Vec<_>>()
    };
    let ended = AtomicBool::new(false);
    assert_eq!(wire.all(ask(1), &Clock::new(READ, &ended)).unwrap().len(), 1);
    bus.signal(libc::SIGSTOP);
    let (many, few) = (ask(1500), ask(1));
    let t = Instant::now();
    assert_eq!(wire.all(many, &Clock::new(READ, &ended)).unwrap_err(), Miss::NoAnswer);
    println!("a bus that hangs: {} ms", t.elapsed().as_millis());
    assert!(t.elapsed() < Duration::from_secs(2));
    let t = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| { sleep(Duration::from_millis(200)); ended.store(true, Relaxed) });
        assert_eq!(wire.all(few, &Clock::new(READ, &ended)).unwrap_err(), Miss::Stopped);
    });
    assert!(t.elapsed() < Duration::from_millis(500));
}

#[test]
fn it_works_in_firefox() {
    let Some(_one) = live() else { return };
    let (d, temp) = (driver(), std::env::temp_dir().join("desk-live-fox"));
    std::fs::create_dir_all(&temp).unwrap();
    let _fox = App::start(&["firefox", "--no-remote", "--width", "800", "--height", "400", "--profile", temp.to_str().unwrap(), &format!("file://{}", file("page.html"))]);
    let app = wait("Firefox", || d.resolve("firefox").filter(|a| a.pid > 0));
    println!("firefox\n  {app:?}");
    assert!(system().browser(&app.id) && !never(system(), &app.name, &app.id));
    wait("its page", || d.see(&app).ok().filter(|s| s.controls.iter().any(|c| c.name == "Count")));
    let front = App::start(&["python3", &file("desk-app-gtk.py"), "3", "front"]);
    front.says("focus Typing");
    wait("the other app in front", || d.idle_in(&app).is_none().then_some(()));
    let before = lock(&front.said).len();
    let typist = Typist::start(&front);
    let seen = d.see(&app).unwrap();
    assert!(!format!("{seen:?}").contains(SECRET) && seen.controls.iter().any(|c| c.secure));
    assert!(system() != System::X11 || seen.no_picture.is_none(), "{:?}", seen.no_picture);
    let title = || d.copies(&app.id)[0].1.clone().unwrap_or_default();
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::Done));
    wait("the title", || title().starts_with("pressed 1").then_some(()));
    let r = run(&d, &app, "Report name", set("hello there")).unwrap();
    println!("  its title after that: {}", title());
    assert_eq!(r == Outcome::Done, title().starts_with("field: hello there"), "{r:?}");
    let below = run(&d, &app, "Load again", |id| Act::Scroll(Some(id), crate::desk::driver::Dir::Down, 1));
    assert_eq!(below, Ok(Outcome::Done));
    wait("the title", || title().starts_with("scrolled to").then_some(()));
    typist.all_arrived();
    assert_eq!(front_noticed(&front, before), [] as [String; 0]);
    d.release(&app);
}

#[test]
fn chrome_says_what_it_needs_and_works_with_it() {
    let Some(_one) = live() else { return };
    let d = driver();
    let start = |temp: &str, flag: &[&str]| {
        let temp = std::env::temp_dir().join(temp);
        let (dir, page) = (format!("--user-data-dir={}", temp.display()), format!("file://{}", file("page.html")));
        let cmd = [&["google-chrome", "--no-first-run", "--no-default-browser-check", "--password-store=basic", &dir], flag, &[&page]].concat();
        let chrome = App::start(&cmd);
        let app = wait("Chrome", || d.resolve("chrome").filter(|a| a.pid == chrome.pid()));   // the process that has the windows
        println!("chrome {flag:?}\n  {app:?}");
        assert!(system().browser(&app.id) && !never(system(), &app.name, &app.id));
        sleep(Duration::from_secs(4));
        (chrome, app)
    };
    let (chrome, app) = start("desk-live-chrome", &[]);
    match d.see(&app) {
        Err(Fail::Other(why)) => assert!(why.contains("--force-renderer-accessibility"), "{why}"),
        r => panic!("{r:?}"),
    }
    drop(chrome);
    // it asks only at its start whether the controls are wanted
    assert_eq!(d.bus.switched(), Some(true));
    let (_chrome, app) = start("desk-live-chrome-flag", &["--force-renderer-accessibility"]);
    let front = App::start(&["python3", &file("desk-app-gtk.py"), "3", "front"]);
    front.says("focus Typing");
    sleep(Duration::from_secs(1));
    // a window manager may give the front to a new window only after a while: what is checked below needs it there
    if system() == System::X11 {
        wait("the test app in front of Chrome", || (d.front_pid() == Some(Some(front.pid()))).then_some(()));
    }
    let before = lock(&front.said).len();
    let typist = Typist::start(&front);
    let seen = d.see(&app);
    if seen.is_err() {
        dump(&d, app.pid);
    }
    let seen = seen.unwrap();
    println!("  {} controls, left out: {}", seen.controls.len(), seen.left_out);
    assert!(system() != System::X11 || seen.no_picture.is_none(), "{:?}", seen.no_picture);
    assert!(!format!("{seen:?}").contains(SECRET), "the password's text is in the look");
    assert!(seen.controls.iter().any(|c| c.name == "Password" && c.secure), "no secure Password field: {:?}",
            seen.controls.iter().map(|c| (&c.role, &c.name, c.secure)).collect::<Vec<_>>());
    // the controls never say that its window is not in front; the X server does
    // which window the X server called active, and its process, when this fails: Chrome, the test app or nothing known
    assert_eq!(d.idle_in(&app), None, "in front: {:?}, Chrome {}, the test app {}", d.front_pid(), app.pid, front.pid());
    assert!(matches!(run(&d, &app, "Count", Act::Press), Ok(Outcome::Done)));
    typist.all_arrived();
    assert_eq!(front_noticed(&front, before), [] as [String; 0]);
    d.release(&app);
}

#[test]
fn the_ids_of_real_apps_are_those_of_the_lists() {
    let Some(_one) = live() else { return };
    let d = driver();
    for (program, name) in [("gedit", "Text Editor"), ("gnome-text-editor", "Text Editor")] {
        if !["/usr/bin", "/usr/local/bin"].iter().any(|p| std::path::Path::new(p).join(program).exists()) {
            println!("{program}: not here");
            continue;
        }
        assert_eq!(d.resolve(program).map(|a| a.pid), Some(0), "not started yet");
        let _app = App::start(&[program]);
        let app = wait(program, || d.resolve(program).filter(|a| a.pid > 0));
        println!("{program}\n  {app:?}");
        assert!(d.resolve(&app.name).is_some_and(|a| a.id == app.id));
        assert_eq!((app.id.as_str(), app.name.as_str()), (program, name));
        assert!(system().editor(&app.id) && !never(system(), &app.name, &app.id));
        let seen = wait("its window", || d.see(&app).ok());
        println!("  {} controls; {:?}", seen.controls.len(), d.copies(&app.id));
        d.release(&app);
    }
    let shell = App::start(&["python3", &file("desk-app-gtk.py"), "3"]);
    let id = of(&d, shell.pid()).id;
    println!("a script of python3: {id:?}");
    assert!(never(system(), "x", &id));
    println!("every id of a running process: {:?}", d.running().into_iter().map(|p| p.id).collect::<std::collections::BTreeSet<_>>());
}

#[test]
fn a_machine_without_a_login_session_counts_as_locked() {
    let Some(_one) = live() else { return };
    let at = Instant::now();
    assert!(Atspi::default().locked());
    println!("locked in {} ms", at.elapsed().as_millis());
    let d = driver();
    assert!(d.about().look);
    let at = Instant::now();
    assert!(d.about().look && at.elapsed() < Duration::from_millis(20), "each request asks it");
}

// ---------- X11: the picture, the mouse and the Stop keys ----------

fn sh(cmd: &str, args: &[&str]) {
    assert!(Command::new(cmd).args(args).status().unwrap().success(), "{cmd} {args:?}");
}

/// Puts a window at a place, and in front if told so.
fn put(title: &str, area: [i32; 4], front: bool) {
    let [x, y, w, h] = area;
    sh("wmctrl", &["-r", title, "-e", &format!("0,{x},{y},{w},{h}")]);
    if front {
        sh("wmctrl", &["-a", title]);
    }
    sleep(Duration::from_millis(500));
}

/// Red, green and blue of each pixel, and the width.
fn pixels(jpeg: &[u8]) -> (Vec<[u8; 3]>, usize) {
    use gdk_pixbuf::prelude::PixbufLoaderExt as _;
    let loader = gdk_pixbuf::PixbufLoader::new();
    loader.write(jpeg).unwrap();
    loader.close().unwrap();
    let p = loader.pixbuf().unwrap();
    let (wide, high, line, n) = (p.width() as usize, p.height() as usize, p.rowstride() as usize, p.n_channels() as usize);
    let all = p.read_pixel_bytes();
    let at = |x: usize, y: usize| { let i = y * line + x * n; [all[i], all[i + 1], all[i + 2]] };
    ((0..high).flat_map(|y| (0..wide).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect(), wide)
}

/// Left, top, right and bottom of all that has this colour.
fn place_of((all, wide): &(Vec<[u8; 3]>, usize), is: impl Fn([u8; 3]) -> bool) -> Option<[f64; 4]> {
    let at: Vec<(usize, usize)> = all.iter().enumerate().filter(|(_, c)| is(**c)).map(|(i, _)| (i % wide, i / wide)).collect();
    let (x, y) = (at.iter().map(|p| p.0), at.iter().map(|p| p.1));
    Some([x.clone().min()? as f64, y.clone().min()? as f64, x.max()? as f64 + 1.0, y.max()? as f64 + 1.0])
}

fn magenta(c: [u8; 3]) -> bool {
    c[0] > 200 && c[1] < 60 && c[2] > 200
}
fn green(c: [u8; 3]) -> bool {
    c[0] < 60 && c[1] > 200 && c[2] < 60
}

/// The control with this name as the picture shows it: left, top, right, bottom.
fn in_picture(seen: &Seen, name: &str) -> [f64; 4] {
    let [x, y, w, h] = seen.controls.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no {name}: {:?}", seen.controls)).frame;
    [x, y, x + w, y + h].map(|v| v * seen.scale)
}

/// The picture is of this window alone, and the controls are where it shows them. `near`: how far off the app itself is, in points.
fn fits(seen: &Seen, near: f64) {
    assert_eq!(seen.no_picture, None);
    let all = pixels(&seen.jpeg);
    let (is, says) = (place_of(&all, magenta).expect("its colour"), in_picture(seen, "Pad"));
    println!("  picture {}x{}, {} pixels for a point, covered: {}; its colour is at {is:?}, the control says {says:?}", all.1, all.0.len() / all.1, seen.scale, seen.covered);
    assert!(is.iter().zip(says).all(|(a, b)| (a - b).abs() <= near * seen.scale), "{is:?} {says:?}");
    assert_eq!(place_of(&all, green), None, "the window above it");
}

struct Pair {
    d: LinuxDriver,
    front: App,
    fid: AppId,
    test: App,
    app: AppId,
    title: String,
}

/// The app of the user and the one to work in, which lies at 40,40.
fn pair(cmd: &[&str]) -> Pair {
    pair_with(cmd, "Pad")
}

/// `has`: a control that is there when it is ready.
fn pair_with(cmd: &[&str], has: &str) -> Pair {
    let d = driver();
    let front = App::start(&["python3", &file("desk-app-gtk.py"), "3", "front"]);
    front.says("focus Typing");
    let fid = of(&d, front.pid());
    d.see(&fid).unwrap();
    let test = App::start(cmd);
    // "env" is the app at first
    let (app, title) = wait("its window", || {
        let app = of(&d, test.pid());
        let title = d.copies(&app.id).into_iter().find(|c| c.0.pid == app.pid).and_then(|c| c.1)?;
        Some((app, title))
    });
    wait("its controls", || d.see(&app).ok().filter(|s| s.controls.iter().any(|c| c.name == has)));
    sh("xdotool", &["mousemove", "5", "5"]);
    Pair { d, front, fid, test, app, title }
}

fn kits() -> Vec<(&'static str, Vec<String>)> {
    let app = |env: &str, kit: &str, v: &str| ["env", env, "python3", &file(&format!("desk-app-{kit}.py")), v].map(str::to_string).to_vec();
    let mut all = vec![("gtk3", app("A=1", "gtk", "3")), ("gtk4", app("A=1", "gtk", "4")), ("qt5", app("A=1", "qt", "5")),
        ("gtk3, two pixels for a point", app("GDK_SCALE=2", "gtk", "3")), ("gtk4, two pixels for a point", app("GDK_SCALE=2", "gtk", "4")),
        ("qt5, two pixels for a point", app("QT_SCALE_FACTOR=2", "qt", "5"))];
    all.retain(|_| system() == System::X11);
    all
}

#[test]
fn a_picture_is_of_the_window_alone_also_under_others() {
    let Some(_one) = live() else { return };
    for (kit, cmd) in kits() {
        println!("{kit}, picture");
        // JPEG blurs an edge; GTK 4 leaves out the padding of a button
        let near = if kit.starts_with("gtk4") { 12.0 } else { 4.0 };
        let p = pair(&cmd.iter().map(String::as_str).collect::<Vec<_>>());
        put(&p.title, [40, 40, -1, -1], false);
        put("Desk front gtk3", [0, 0, 1400, 1350], true);
        let before = lock(&p.front.said).len();
        let typist = Typist::start(&p.front);
        let pointer = p.d.pointer();
        // seen for the first time while it is covered: what is above it is on the screen then
        p.d.release(&p.app);
        let at = Instant::now();
        let one = p.d.see(&p.app).unwrap();
        println!("  first look: {} ms", at.elapsed().as_millis());
        fits(&one, near);
        assert!(one.covered);
        assert_eq!(run(&p.d, &p.app, "Count", Act::Press), Ok(Outcome::Done));
        let at = Instant::now();
        let two = p.d.see(&p.app).unwrap();
        println!("  next look: {} ms", at.elapsed().as_millis());
        fits(&two, near);
        assert!(one.jpeg != two.jpeg, "it shows what changed");
        assert_eq!(p.d.pointer(), pointer, "in the background the pointer stays");
        assert_eq!(p.d.idle_in(&p.app), None);
        typist.all_arrived();
        assert_eq!(front_noticed(&p.front, before), [] as [String; 0]);
        p.d.release(&p.app);
        p.d.release(&p.fid);
    }
}

#[test]
fn a_point_near_the_right_edge_of_a_wide_window_is_hit() {
    let Some(_one) = live() else { return };
    if system() != System::X11 {
        return;
    }
    let p = pair(&["python3", &file("desk-app-gtk.py"), "3"]);
    put(&p.title, [40, 40, 2500, 900], false);
    let seen = p.d.see(&p.app).unwrap();
    fits(&seen, 4.0);
    let wide = pixels(&seen.jpeg).1 as f64;
    assert!(seen.scale < 0.7 && (wide / seen.scale - 2500.0).abs() < 3.0, "{} {wide}", seen.scale);
    let [l, t, r, b] = in_picture(&seen, "Edge");
    assert!(r > wide - 40.0, "{l} {r} {wide}");
    // what an agent names is a point of the picture; the session makes one of the window of it
    let (x, y) = ((r - 6.0).round(), ((t + b) / 2.0).round());
    let act = Act::Click(x / seen.scale, y / seen.scale);
    let target = p.d.target(&p.app, &act).unwrap();
    assert_eq!(target.control.as_ref().map(|c| c.name.as_str()), Some("Edge"));
    println!("  {x},{y} of the picture: {:?}", p.d.act(&p.app, &act, &target, true));
    p.test.says("pressed Edge");
    sh("wmctrl", &["-r", &p.title, "-t", "1"]);
    let gone = wait("it went to the other desktop", || p.d.see(&p.app).unwrap().no_picture);
    assert!(gone.contains("another desktop"), "{gone}");
    p.d.release(&p.app);
    p.d.release(&p.fid);
}

#[test]
fn it_works_by_hand_after_a_yes() {
    let Some(_one) = live() else { return };
    for (kit, cmd) in kits() {
        println!("{kit}, by hand");
        let p = pair(&cmd.iter().map(String::as_str).collect::<Vec<_>>());
        put(&p.title, [40, 40, -1, -1], false);
        put("Desk front gtk3", [1500, 40, 560, 560], true);
        let (d, app, test) = (&p.d, &p.app, &p.test);
        let click = |name: &str| {
            let [l, t, r, b] = in_picture(&d.see(app).unwrap(), name);
            let scale = d.see(app).unwrap().scale;
            let act = Act::Click((l + r) / 2.0 / scale, (t + b) / 2.0 / scale);
            let r = d.target(app, &act).and_then(|t| {
                assert_eq!(t.control.as_ref().map(|c| c.name.as_str()), Some(name));
                d.act(app, &act, &t, true)
            });
            println!("  click on {name}: {r:?}");
            r
        };
        let keys = |act: Act| {
            d.see(app).unwrap();
            let t = Instant::now();
            let r = d.target(app, &act).and_then(|t| d.act(app, &act, &t, true));
            println!("  {act:?}: {r:?} in {} ms", t.elapsed().as_millis());
            r
        };
        // long enough for the last input of the user to be told from ours
        sleep(Duration::from_millis(1500));
        assert_eq!(click("Count"), Ok(Outcome::Done));
        test.says("pressed name=Count 1");
        assert_eq!(d.pointer(), Some((5.0, 5.0)), "it goes back");
        let idle = d.idle_in(app);
        assert!(idle.is_some_and(|t| t > Duration::from_millis(1500)), "in front now, and what we did is not the user's: {idle:?}");
        assert!(d.clicked(app, Some(&p.fid)).is_none_or(|t| t > Duration::from_millis(1500)), "nor is our click");

        click("Report name").unwrap();
        assert_eq!(keys(Act::Type("Hello, World 42!".into())), Ok(Outcome::Done));
        test.says("text Report name=Hello, World 42!");
        keys(Act::Key("ctrl+a".into())).unwrap();
        assert_eq!(keys(Act::Type("new".into())), Ok(Outcome::Done));
        test.says("text Report name=new");
        // the list itself says nothing in GTK 4, and Qt has the lines as rows
        let page = if kit.starts_with("gtk3") { "Long page" } else { "Line 1" };
        let r = run_in(d, app, page, true, |id| Act::Scroll(Some(id), crate::desk::driver::Dir::Down, 1)).unwrap();
        // on a slow machine a reading of GTK 4 takes a second, and it may not see the list come to rest; the app itself says it below
        assert!(r == Outcome::Done || (kit.starts_with("gtk4") && r == Outcome::NotKnown), "{r:?}");
        wait("the wheel", || lock(&test.said).iter().any(|l| l.starts_with("scrolled Long page to")).then_some(()));
        assert_eq!(d.pointer(), Some((5.0, 5.0)));

        // another window lies over the point: the user would hit that one
        sh("wmctrl", &["-r", "Desk front gtk3", "-b", "add,above"]);
        put("Desk front gtk3", [40, 40, 1300, 560], false);   // also over one with two pixels for a point
        let before = lock(&p.front.said).len();
        assert!(matches!(click("Count"), Err(Fail::Other(_))));
        assert!(!test.has("pressed name=Count 2") && !lock(&p.front.said)[before..].iter().any(|l| l.starts_with("key")));
        assert_eq!(d.pointer(), Some((5.0, 5.0)));
        put("Desk front gtk3", [1500, 40, 560, 560], false);
        sh("wmctrl", &["-r", "Desk front gtk3", "-b", "remove,above"]);

        // Stop, in the middle of a long text
        click("Report name").unwrap();
        d.see(app).unwrap();
        let act = Act::Type("a".repeat(1500));
        let t = d.target(app, &act).unwrap();
        let told = || lock(&test.said).len();
        let before = told();
        let (r, after) = std::thread::scope(|s| {
            let typing = s.spawn(|| d.act(app, &act, &t, true));
            wait("the first letters", || (told() > before + 5).then_some(()));
            let at = Instant::now();
            d.release(app);
            (typing.join().unwrap(), at.elapsed())
        });
        println!("  stopped: {r:?} after {} ms", after.as_millis());
        assert!(matches!(r, Err(Fail::Partly(_, Some((n, 1500)))) if n > 0) && after < Duration::from_secs(1));
        sleep(Duration::from_millis(300));
        let then = told();
        sleep(Duration::from_millis(500));
        assert_eq!(told(), then, "nothing after Stop");

        // the user types while the agent does
        d.see(app).unwrap();
        let t = d.target(app, &act).unwrap();
        let before = told();
        let r = std::thread::scope(|s| {
            let typing = s.spawn(|| d.act(app, &act, &t, true));
            wait("the first letters", || (told() > before + 5).then_some(()));
            for _ in 0..10 {
                sh("xdotool", &["key", "Shift_L"]);
                sleep(Duration::from_millis(30));
            }
            typing.join().unwrap()
        });
        println!("  the user typed: {r:?}");
        assert!(matches!(&r, Err(Fail::Partly(why, Some((n, 1500)))) if *n > 0 && (why.contains("used the keyboard") || why.contains("held down"))));
        d.release(&p.fid);
    }
}

/// Presses a thing that opens a menu, which the driver itself leaves alone.
fn open_menu(d: &LinuxDriver, app: &AppId, name: &str) {
    let clock = Clock::new(READ, &NEVER);
    let s = d.read(&d.enter(app, true).unwrap(), true).unwrap();
    let el = s.nodes.iter().find(|n| n.press && n.name == name).unwrap_or_else(|| panic!("no {name}")).obj.clone();
    d.bus.press(&el, 0, &clock).ok();
    wait("the menu", || menu_open(d).then_some(()));
    sleep(Duration::from_millis(300));
}

fn menu_open(d: &LinuxDriver) -> bool {
    let s = d.screen.as_ref().unwrap().spot((0, 0), &Clock::new(ASK, &NEVER)).unwrap();
    s.grabbed || !s.menus.is_empty()
}

#[test]
fn no_key_goes_into_an_open_menu() {
    let Some(_one) = live() else { return };
    if system() != System::X11 {
        return;
    }
    let close = |d: &LinuxDriver| wait("no menu", || {
        if menu_open(d) { sh("xdotool", &["key", "Escape"]); sleep(Duration::from_millis(200)); }
        (!menu_open(d)).then_some(())
    });
    let no = |r: Result<Outcome, Fail>, says: &str| assert!(matches!(&r, Err(Fail::Other(why) | Fail::Partly(why, Some((0, 1)))) if why.contains(says)), "{r:?}");
    // what it chooses with the letter when the user types it: only then the test means something
    for (kit, cmd, menu, chooses) in [("gtk3", ["desk-app-gtk.py", "3"], "List", true), ("gtk4", ["desk-app-gtk.py", "4"], "More", false), ("qt5", ["desk-app-qt.py", "5"], "More", true)] {
        println!("{kit}, a menu is open");
        let p = pair_with(&["python3", &file(cmd[0]), cmd[1], "menus"], "Report name");
        put(&p.title, [40, 40, -1, -1], false);
        put("Desk front gtk3", [1500, 40, 560, 560], true);
        let (d, app) = (&p.d, &p.app);
        sleep(Duration::from_millis(1500));
        let act = |act: Act| {
            d.see(app).unwrap();
            let r = d.target(app, &act).and_then(|t| d.act(app, &act, &t, true));
            let now = d.read(&d.enter(app, true).unwrap(), true).unwrap();
            let focused: Vec<String> = now.nodes.iter().filter(|n| n.states & state::FOCUSED != 0).map(|n| format!("{} {:?}", n.role, n.name)).collect();
            println!("  {act:?}: {r:?}; the focus after it: {focused:?}");
            r
        };
        let [l, t, r, b] = in_picture(&d.see(app).unwrap(), "Report name");
        act(Act::Click((l + r) / 2.0, (t + b) / 2.0)).unwrap();
        assert_eq!(act(Act::Type("x".into())), Ok(Outcome::Done));
        p.test.says("text Report name=x");
        assert!(!menu_open(d), "nothing that is always there counts as one");

        // a press over the bus opens none in Qt: there the user clicks
        let open = || if kit == "qt5" {
            let s = d.read(&d.enter(app, true).unwrap(), true).unwrap();
            let (x, y) = s.middle(s.nodes.iter().position(|n| n.name == menu).unwrap()).unwrap();
            sh("xdotool", &["search", "--onlyvisible", "--name", &p.title, "mousemove", "--window", "%1", &(x as i32).to_string(), &(y as i32).to_string(), "click", "1"]);
            wait("the menu", || menu_open(d).then_some(()));
        } else {
            open_menu(d, app, menu);
        };
        open();
        sleep(Duration::from_millis(1500));
        no(act(Act::Type("d".into())), "a menu is open");
        no(act(Act::Key("enter".into())), "a menu is open");
        assert!(!lock(&p.test.said).iter().any(|l| l.starts_with("chosen") || l.contains("=xd")), "{:?}", lock(&p.test.said));
        // Escape closes it, and that is all it does
        act(Act::Key("escape".into())).unwrap();
        wait("it is closed", || (!menu_open(d)).then_some(()));
        assert!(!lock(&p.test.said).iter().any(|l| l.starts_with("chosen")));
        if chooses {
            open();
            sh("xdotool", &["key", "d"]);
            p.test.says("chosen Delete");
        }
        close(d);

        // a menu of another app, which is not in front
        let other = App::start(&["python3", &file("desk-app-gtk.py"), "3", "menus"]);
        let oid = of(d, other.pid());
        wait("its controls", || d.see(&oid).ok().filter(|s| s.controls.iter().any(|c| c.name == "List")));
        put(&p.title, [40, 40, -1, -1], true);
        open_menu(d, &oid, "List");
        sleep(Duration::from_millis(1500));
        no(act(Act::Type("d".into())), "another program has the keyboard");
        no(act(Act::Key("escape".into())), "another program has the keyboard");
        assert!(menu_open(d) && !lock(&other.said).iter().any(|l| l.starts_with("chosen")));
        sh("xdotool", &["key", "d"]);
        other.says("chosen Delete");
        close(d);
        d.release(&oid);
        d.release(app);
        d.release(&p.fid);
    }
}

#[test]
fn the_stop_keys_work_on_every_layout() {
    let Some(_one) = live() else { return };
    if system() != System::X11 {
        return;
    }
    sh("setxkbmap", &["us,fr,de"]);
    sleep(Duration::from_millis(300));
    let hits = Arc::<std::sync::atomic::AtomicUsize>::default();
    let heard = hits.clone();
    let keys = StopKeys::new(move || _ = heard.fetch_add(1, Relaxed), || {}).unwrap();
    let place = keys.place("ctrl+alt+/");
    println!("the keys of / on us, fr, de: {place:?}");
    const SHIFT: u16 = 1;
    let with = |m: u16| 1 << 2 | 1 << 3 | m;
    assert_eq!(place, [(16, with(SHIFT)), (60, with(SHIFT)), (61, with(0))]);
    assert_eq!(keys.take(&place), Took::Yes);
    let screen = X11::default();
    for (n, (key, mods)) in place.iter().enumerate() {
        use crate::desk::linux::screen::Put;
        let held: &[u8] = if mods & SHIFT != 0 { &[37, 64, 50] } else { &[37, 64] };
        let all = held.iter().map(|k| Put::Key(*k, true)).chain([Put::Key(*key, true), Put::Key(*key, false)]).chain(held.iter().map(|k| Put::Key(*k, false)));
        screen.send(all.collect(), &Clock::new(ASK, &NEVER)).unwrap();
        sleep(Duration::from_millis(800));
        assert_eq!(hits.load(Relaxed), n + 1, "key {key}");
    }
    keys.let_go(&place);
    sh("setxkbmap", &["us"]);
}

#[test]
fn the_stop_keys_come_from_every_app() {
    let Some(_one) = live() else { return };
    if system() != System::X11 {
        return;
    }
    let front = App::start(&["python3", &file("desk-app-gtk.py"), "3", "front"]);
    front.says("focus Typing");
    let hits = Arc::<std::sync::atomic::AtomicUsize>::default();
    let heard = hits.clone();
    let keys = StopKeys::new(move || _ = heard.fetch_add(1, Relaxed), || {}).unwrap();
    let other = StopKeys::new(|| {}, || {}).unwrap();
    let place = keys.place("ctrl+alt+.");
    assert_eq!(place.len(), 1);
    let press = || { sh("xdotool", &["key", "ctrl+alt+period"]); sleep(Duration::from_millis(800)) };
    press();
    assert_eq!(hits.load(Relaxed), 0);
    assert_eq!((keys.take(&place), other.take(&place)), (Took::Yes, Took::Theirs));
    for n in 1..=3 {
        press();
        assert_eq!(hits.load(Relaxed), n);
        if n == 2 {
            sh("xdotool", &["key", "Num_Lock"]);   // the last one with it
        }
    }
    sh("xdotool", &["key", "Num_Lock"]);
    keys.let_go(&place);
    press();
    assert_eq!(hits.load(Relaxed), 3);
    assert_eq!(other.take(&place), Took::Yes);
    println!("stop keys: {place:?}");
}
