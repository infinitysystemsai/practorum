// What the driver does with the mouse and the keyboard, in the app in front.

use serde_json::{json, Value};

use super::acts::{act, id, lines, raise, User};
use super::*;
use crate::desk::jobs::Owner;
use crate::desk::session::{parse, Before, Desk, Job, Known, Reply, Skipped, Step, World, DEADLINE};

pub(super) const ASIDE: [i32; 4] = [710, 40, 290, 300];

fn real(d: &WinDriver, app: &AppId, act: &Act) -> Result<Outcome, Fail> {
    d.act(app, act, &d.target(app, act)?, true)
}

/// The test app under a name of its own: a chat finds an app by its file, and the user works in the other one.
pub(super) fn work(name: &str, args: &[String]) -> TestApp {
    let app = PathBuf::from(std::env::var("DESK_APP").unwrap());
    let exe = app.with_file_name(format!("desk-{name}.exe"));
    std::fs::copy(app, &exe).unwrap();
    TestApp::of(&exe.display().to_string(), name, args)
}

/// A window of this process, as Practorum has one: Windows lets only the program where the user was last bring another to the front.
struct Ours(isize);

impl Ours {
    fn new() -> Ours {
        let (send, got) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), ::windows::core::w!("STATIC"), ::windows::core::w!("Ours"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 710, 380, 290, 200, None, None, None, None).unwrap();
            send.send(h.0 as isize).unwrap();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).0 > 0 {
                DispatchMessageW(&m);
            }
        });
        Ours(got.recv().unwrap())
    }
    /// The user says yes there.
    fn click(&self) {
        force_front(self.0);
        sleep(Duration::from_millis(100));
    }
}

/// The user does it, through `live`.
pub(super) fn user_does(what: &str) {
    std::fs::write(out().join("hands.new"), what).unwrap();
    std::fs::rename(out().join("hands.new"), out().join("hands")).unwrap();
    wait(5, || (!out().join("hands").exists()).then_some(()));
}

#[test]
fn it_works_with_the_mouse_and_the_keyboard() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("mouse", &[]);
    let app = test.app();
    let w = window_of(&app);
    let user = User::over(ASIDE);
    assert_eq!(d.front().unwrap(), user.app.app());
    let ours = Ours::new();
    ours.click();
    let (t, old, clicked) = (Instant::now(), windows::pointer(), user::click());
    say(&format!("    the user: idle {:?}, the last click {clicked:?}, pointer {old:?}", d.idle()));
    let mut bad = vec![];
    let mut go = |what: &str, a: Act, start: &str, want: &[&str]| {
        let from = test.log().len();
        let (r, ms) = timed(|| real(&d, &app, &a));
        let log = User::heard(&test, from);
        say(&format!("    {what}: {r:?} in {ms} ms; it printed {:?}", log.lines().take(8).collect::<Vec<_>>()));
        // a slow machine may not have read it in time: the app heard it, and the agent is told to look
        let ok = r == Ok(Outcome::Done) || (what == "an arrow in the list" && r == Ok(Outcome::NotKnown));
        if !ok || lines(&log, start) != want {
            bad.push(what.to_string());
        }
    };
    let there = |name: &str| { let f = control(&d.see(&app).unwrap(), name).frame; Act::Click(f[0] + 10.0, f[1] + 10.0) };
    go("press", Act::Press(id(&d, &app, "Count")), "pressed ", &["pressed name=Count 1"]);
    go("click into a field", there("Report name"), "focus ", &["focus Report name"]);
    go("type", Act::Type("Zoë ж 1".into()), "char ", &[90, 111, 235, 32, 1078, 32, 49].map(|n| format!("char {n} in Report name")).iter().map(String::as_str).collect::<Vec<_>>());
    go("ctrl+a", Act::Key("ctrl+a".into()), "char ", &["char 1 in Report name"]);
    go("type over it", Act::Type("x".into()), "text ", &["text Report name=x"]);
    go("set text", Act::SetText(id(&d, &app, "Notes"), "one\ntwo".into()), "text ", &["text Notes=one|two"]);
    go("list item", Act::Press(id(&d, &app, "Green")), "selected ", &["selected Green"]);
    go("an arrow in the list", Act::Key("down".into()), "selected ", &["selected Blue"]);
    go("wheel", Act::Scroll(Some(id(&d, &app, "Long page")), crate::desk::driver::Dir::Down, 1), "wheel ", &["wheel -360 in Long page"]);
    let (idle, took) = (d.idle(), t.elapsed());
    say(&format!("    after {took:?}: the user is idle for {idle:?}, clicked {:?}, pointer {:?}, in front {:?}", user::click(), windows::pointer(), d.front().map(|a| a.pid == app.pid)));
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!((windows::front_window(), windows::pointer()), (w, old), "the app stays in front, and the pointer is where it was");
    assert!(idle >= took, "what we sent is not the user's");
    assert_eq!(user::click().map(|c| c.1), clicked.map(|c| c.1));
    assert_eq!(d.clicked(&app, Some(&user.app.app())), None, "no click of ours is one of the user");

    // another program sends input: that is the user
    user_does("key 65");
    assert!(d.idle() < Duration::from_secs(2), "{:?}", d.idle());
    sleep(Duration::from_secs(1));
    user_does("move 3 0");
    assert!(d.idle() < Duration::from_millis(900), "{:?}", d.idle());
    assert!(clicked.is_some(), "the click that brought the app of the user to the front");
    let before = d.front().unwrap();
    force_front(user.window);
    let ago = d.clicked(&user.app.app(), Some(&before));
    say(&format!("    a click on the app of the user: {ago:?}"));
    assert!(ago.is_some_and(|t| t < Duration::from_secs(8)));
}

#[test]
fn real_input_goes_nowhere_else() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("astray", &[]);
    let app = test.app();
    let ours = Ours::new();
    let guest = TestApp::start("over", &[]);
    let over = window_of(&guest.app());
    let set = |after, [x, y, w, h]: [i32; 4]| unsafe { SetWindowPos(hwnd(over), Some(after), x, y, w, h, SWP_NOACTIVATE) }.unwrap();
    let press = Act::Press(id(&d, &app, "Count"));
    set(HWND_TOPMOST, [100, 80, 300, 200]);
    // without a click in our window Windows may refuse
    let r = real(&d, &app, &press);
    say(&format!("    a click while the user is elsewhere: {r:?}"));
    assert!(matches!(&r, Err(Fail::Other(_))), "{r:?}");
    ours.click();
    let r = real(&d, &app, &press);
    say(&format!("    a click where another window is: {r:?}"));
    assert!(matches!(&r, Err(Fail::Other(t)) if t.contains("another window")), "{r:?}");
    assert_eq!((lines(&test.log(), "click ").len(), lines(&guest.log(), "click ").len()), (0, 0));
    assert_eq!(windows::front_window(), ours.0, "nothing was done, so the user has their app back");
    set(HWND_NOTOPMOST, [100, 500, 300, 200]);

    // a key the user holds would change what ours means
    ours.click();
    user_does("down 16");
    let r = real(&d, &app, &press);
    user_does("up 16");
    say(&format!("    while the user holds Shift: {r:?}"));
    assert!(matches!(&r, Err(Fail::Other(t)) if t.contains("holds")), "{r:?}");
    assert_eq!(lines(&test.log(), "click ").len(), 0);
    ours.click();
    assert_eq!(real(&d, &app, &press), Ok(Outcome::Done));

    // an app that does not come to the front gets nothing
    raise(over);
    let target = d.target(&app, &press).unwrap();
    drop(test);
    assert_eq!(d.act(&app, &press, &target, true), Err(Fail::LookAgain));
    assert!(d.activate(&app).is_err());
}

/// The rest of Practorum: one chat that may use one app.
struct Room {
    began: Instant,
    app: AppId,
    notes: Mutex<Vec<String>>,
}

impl World for Room {
    fn now(&self) -> Duration { Duration::from_secs(1000) + self.began.elapsed() }
    fn wall(&self) -> Duration { Duration::from_secs(1_800_000_000) + self.now() }
    fn sleep(&self, t: Duration) { sleep(t) }
    fn turns(&self) -> Vec<(Owner, u64)> { vec![("a".into(), 1)] }
    fn known(&self, _: &Owner) -> Known {
        Known { trusted: true, on: true, apps: vec![(self.app.name.clone(), self.app.id.clone())], ..Default::default() }
    }
    fn note(&self, _: &Owner, text: &str) { self.notes.lock().unwrap().push(text.into()) }
    fn changed(&self) {}
    fn over(&self, _: &Owner) {}
    fn skips_before(&self, _: &Owner) -> Before { Before::default() }
    fn skipped(&self, _: &Owner, _: &Skipped) {}
    fn waiting(&self, _: &Owner, _: Option<&crate::desk::session::Asked>) {}
    fn asker(&self, _: &Owner) -> Option<(i32, u64)> { None }
}

pub(super) struct Chat(pub(super) Arc<Desk>, Arc<Room>);

impl Chat {
    pub(super) fn with(app: &AppId) -> Chat {
        let room = Arc::new(Room { began: Instant::now(), app: app.clone(), notes: Mutex::default() });
        Chat(Arc::new(Desk::new(System::Windows, Arc::new(WinDriver::new()), room.clone())), room)
    }
    /// The user says yes to everything. Gives how often the agent had to wait for them.
    pub(super) fn asks(&self, tool: &str, args: Value) -> (Reply, usize) {
        let mut job = Job::new("a".into(), 1, parse(System::Windows, tool, &args).unwrap(), self.1.now() + DEADLINE);
        let mut waits = 0;
        loop {
            match self.0.step(&mut job) {
                Step::Answer(r) => return (r, waits),
                Step::Ask => {
                    let q = self.0.status().into_iter().map(|s| s["question"].clone()).find(|q| !q.is_null()).unwrap();
                    self.0.answer(q["id"].as_str().unwrap(), q["answers"][0].as_str().unwrap()).unwrap();
                }
                Step::Wait => {
                    waits += 1;
                    sleep(Duration::from_millis(200));
                }
            }
        }
    }
    pub(super) fn id(&self, name: &str) -> String {
        let (r, _) = self.asks("see", json!({ "app": self.1.app.id }));
        assert!(r.ok, "{}", r.text);
        r.text.lines().find(|l| l.contains(name)).unwrap_or_else(|| panic!("no {name} in {}", r.text)).split([',', ' ']).next().unwrap().to_string()
    }
}

#[test]
fn the_user_takes_over() {
    if !normal() {
        return;
    }
    let test = work("takes-over", &[]);
    let app = test.app();
    let ours = Ours::new();
    let chat = Chat::with(&app);
    let count = json!({ "id": chat.id("Count") });
    let (r, _) = chat.asks("ask_for_mouse", json!({ "reason": "to click" }));
    assert!(r.ok, "{}", r.text);
    ours.click();
    let (r, waits) = chat.asks("press", count);
    say(&format!("    with the mouse, after {waits} waits: {}", r.text));
    assert!(r.ok && waits > 0 && lines(&test.log(), "pressed ") == ["pressed name=Count 1"], "{}", r.text);

    // a key of the user: the agent waits until they are through
    user_does("key 65");
    let (r, waits) = chat.asks("press", json!({ "id": chat.id("Count") }));
    say(&format!("    after a key of the user, {waits} waits: {}", r.text));
    assert!(r.ok && waits > 0, "{waits}");

    // one that comes while it types ends that
    assert!(chat.asks("set_text", json!({ "id": chat.id("Notes"), "text": "" })).0.ok);
    assert!(chat.asks("press", json!({ "id": chat.id("Count") })).0.ok);
    let d = WinDriver::new();
    let f = control(&d.see(&app).unwrap(), "Notes").frame;
    assert_eq!(real(&d, &app, &Act::Click(f[0] + 20.0, f[1] + 20.0)), Ok(Outcome::Done));
    let long = "y".repeat(200);
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            wait(10, || test.log().contains("char 121").then_some(()));
            // Windows tells only of the newest input, so one key of the user in the same 16 ms as one of ours is not seen
            (0..5).for_each(|_| user_does("key 66"));
        });
        real(&d, &app, &Act::Type(long.clone()))
    });
    say(&format!("    a key of the user while it types: {r:?}"));
    assert!(matches!(&r, Err(Fail::Partly(t, Some((n, 200)))) if t.contains("the user used") && *n < 190), "{r:?}");
    // one single key each time: Windows tells only of the newest input, so the keyboard is heard while the agent types
    let missed = (0..12).filter(|_| {
        let r = std::thread::scope(|s| {
            s.spawn(|| {
                let n = lines(&test.log(), "char 121").len();
                wait(10, || (lines(&test.log(), "char 121").len() > n + 3).then_some(()));
                user_does("key 66");
            });
            real(&d, &app, &Act::Type("y".repeat(80)))
        });
        !matches!(&r, Err(Fail::Partly(t, _)) if t.contains("the user used"))
    }).count();
    say(&format!("    single keys of the user while it types: {missed} of 12 not seen"));
    assert_eq!(missed, 0);

    // the mouse ends the turn
    sleep(Duration::from_secs(4));
    let (r, ms) = std::thread::scope(|s| {
        s.spawn(|| {
            let n = lines(&test.log(), "char 121").len();
            wait(20, || (lines(&test.log(), "char 121").len() > n + 5).then_some(()));
            user_does("move 60 40");
        });
        timed(|| chat.asks("type", json!({ "app": app.id, "text": long })).0)
    });
    let n = lines(&test.log(), "char 121").len();
    say(&format!("    the mouse moved while it types, {ms} ms: {}", r.text));
    assert!(r.stop && r.text.contains("moved the mouse"), "{}", r.text);
    sleep(Duration::from_secs(1));
    assert_eq!(lines(&test.log(), "char 121").len(), n, "nothing comes later");
    assert!(chat.asks("see", json!({ "app": app.id })).0.stop);
    say(&format!("    the chat says {:?}", chat.1.notes.lock().unwrap()));
}

#[test]
fn what_comes_to_the_front_is_put_back() {
    if !normal() {
        return;
    }
    let test = work("comes", &["more".into()]);
    let app = test.app();
    let user = User::over(ASIDE);
    let chat = Chat::with(&app);
    let back = || wait(3, || (windows::front_window() == user.window).then_some(())).is_some();
    // the app itself: a message that is opened from its menu
    assert!(chat.asks("press", json!({ "id": chat.id("File") })).0.ok);
    let (r, _) = chat.asks("press", json!({ "id": chat.id("Question") }));
    say(&format!("    a menu item that opens a message: {}", r.text));
    assert!(test.log().contains("menu Question") && back());
    wait(20, || chat.asks("see", json!({ "app": app.id })).0.text.contains("OK").then_some(())).unwrap();
    assert!(chat.asks("press", json!({ "id": chat.id("OK") })).0.ok);
    wait(10, || test.log().contains("question closed").then_some(())).unwrap();
    // a third app
    let old = windows::list();
    let start = || chat.asks("press", json!({ "id": chat.id("Start") })).0;
    let r = start();
    let new = new_app(&old, 5, |w| w.title == "Desk front").unwrap();
    let there = windows::front_window() == user.window;
    say(&format!("    a button that starts another app: {}; in front is {}", r.text, if there { "the app of the user" } else { "the new one" }));
    if !there {
        say(&format!("    {}; brought back now: {}", front_rules(), windows::bring(user.window)));
    }
    let _ = Command::new("taskkill").args(["/f", "/pid", &new.1.pid.to_string()]).status();
    // Windows may refuse to put the old one back, and then the agent hears that
    assert!(r.ok && r.text.contains(if there { "was put back" } else { "could not be put back" }), "{}", r.text);
}

#[test]
fn it_opens_an_app_from_the_start_menu() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let menu = PathBuf::from(std::env::var("APPDATA").unwrap()).join(r"Microsoft\Windows\Start Menu\Programs");
    let exe = PathBuf::from(std::env::var("DESK_APP").unwrap()).with_file_name("desk-menu.exe");
    std::fs::copy(std::env::var("DESK_APP").unwrap(), &exe).unwrap();
    let link = |name: &str, with: &str| {
        let make = format!("$l = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $l.TargetPath = '{}'; $l.Arguments = '{with}'; $l.Save()", menu.join(format!("{name}.lnk")).display(), exe.display());
        assert!(Command::new("powershell.exe").args(["-NoProfile", "-Command", &make]).status().unwrap().success());
    };
    link("Desk menu", "");
    link("Desk letter", "more");
    let found = wait(60, || d.resolve("desk menu"));
    let all = start_menu::all();
    say(&format!("    the Start menu: {}", all.iter().map(|e| format!("{:?} {} ({})", e.name, e.id, e.place)).collect::<Vec<_>>().join("; ")));
    let app = found.expect("the new app");
    assert!(app.name == "Desk menu" && app.id.starts_with("desk-menu.exe#") && (app.pid, app.started) == (0, 0), "{app:?}");
    for no in ["Desk letter", &exe.display().to_string(), r"\\localhost\c$\desk\desk-menu.exe", "desk-menu.exe /x", "ms-settings:", "https://a.example"] {
        assert_eq!(d.resolve(no), None, "{no}");
    }
    let user = User::over(ASIDE);
    let target = d.target(&app, &Act::Open).unwrap();
    let ((r, ms), seen) = user.types(|| timed(|| d.act(&app, &Act::Open, &target, false)));
    let runs = d.resolve("desk menu").unwrap();
    say(&format!("    open: {r:?} in {ms} ms, {runs:?}; {seen}"));
    assert!(r == Ok(Outcome::Done) && runs.pid > 0 && runs.id == app.id);
    assert_eq!(act(&d, &runs, &Act::Open), Ok(Outcome::AlreadyOpen));
    assert!(d.see(&runs).is_ok());
    let _ = Command::new("taskkill").args(["/f", "/im", "desk-menu.exe"]).status();
    wait(10, || d.resolve("desk menu").filter(|a| a.pid == 0)).unwrap();
    // a Stop while it is on its way: what starts, Windows was asked for before the Stop came
    let mut late = vec![];
    for ms in [0, 30, 60, 100, 150, 200, 300, 400] {
        let target = d.target(&app, &Act::Open).unwrap();
        start_menu::ASKED.store(0, Relaxed);
        let (r, stop) = std::thread::scope(|s| {
            // the time after the Stop, and the one of Windows being asked before the look whether it came
            let t = s.spawn(|| { sleep(Duration::from_millis(ms)); d.release(&app); start_menu::now() });
            let r = d.act(&app, &Act::Open, &target, false);
            (r, t.join().unwrap())
        });
        let started = wait(3, || d.resolve("desk menu").filter(|a| a.pid > 0)).map(|a| a.started);
        let asked = Some(start_menu::ASKED.load(Relaxed)).filter(|t| *t > 0);
        let after = |t: u64| (t as i64 - stop as i64) / 10_000;
        say(&format!("    stopped after {ms} ms: {r:?}; Windows was asked {:?} ms and it started {:?} ms after the stop", asked.map(after), started.map(after)));
        // an act that says it did not begin started nothing
        if started.is_some() && (asked.is_none_or(|t| t > stop) || matches!(r, Err(Fail::Other(_)))) {
            late.push(ms);
        }
        let _ = Command::new("taskkill").args(["/f", "/im", "desk-menu.exe"]).status();
        wait(10, || d.resolve("desk menu").filter(|a| a.pid == 0)).unwrap();
    }
    assert!(late.is_empty(), "started after a Stop: {late:?}");
    // after `release` it opens nothing
    let target = d.target(&app, &Act::Open).unwrap();
    d.release(&app);
    assert_eq!(d.act(&app, &Act::Open, &target, false), Err(stopped()));
    for name in ["Desk menu", "Desk letter"] {
        let _ = std::fs::remove_file(menu.join(format!("{name}.lnk")));
    }
    // how apps of others come up, through the guard of a chat
    for (name, file) in [("Notepad", "notepad.exe"), ("Paint", "mspaint.exe"), ("Calculator", "CalculatorApp.exe"), ("File Explorer", "explorer.exe")] {
        let Some(app) = d.resolve(name) else { say(&format!("    {name}: not found")); continue };
        user.in_front();
        let old = windows::list();
        *start_menu::SHELL.lock().unwrap() = None;
        let ((r, _), ms) = timed(|| Chat::with(&app).asks("open_app", json!({ "name": name })));
        let shell = || start_menu::SHELL.lock().unwrap().clone();
        say(&format!("    open {name} ({}) in {ms} ms: {}; the user has the front: {}; {:?}", app.id, r.text, windows::front_window() == user.window, shell()));
        if !r.text.starts_with("Done.") {
            sleep(Duration::from_secs(5));
            say(&format!("        5 s later: {:?}", shell()));
        }
        let mut none = false;
        if r.text.contains("shows no window") || r.text.contains("Nothing visible changed") {
            // a slow start, or a window that was not known as the app's
            let (facts, so) = no_window(file, &app.id);
            none = so && r.text.contains("shows no window");
            say(&facts);
            sleep(Duration::from_secs(20));
            say(&no_window(file, &app.id).0);
        }
        // Paint has been seen to run for half a minute without a window of its own: then that is what the agent must hear
        if none {
            let _ = Command::new("taskkill").args(["/f", "/im", file]).status();
            continue;
        }
        assert!(r.text.starts_with("Done."), "{name}");
        let refused = r.text.contains("could not be put back");   // Windows may, and then the agent hears that
        if refused {
            say(&format!("    {}; brought back now: {}", front_rules(), windows::bring(user.window)));
        }
        for w in windows::list().iter().filter(|w| !old.iter().any(|o| o.hwnd == w.hwnd) && w.pid != std::process::id() as i32) {
            user_does(&format!("close {}", w.hwnd));   // the Explorer of the test machine may have more rights than this process
        }
        // asked for by Practorum itself, Notepad gave the front back in every run on both machines; the others keep the loose rule
        assert!(!(refused && name == "Notepad"), "{}", r.text);
        assert!(refused || wait(3, || (windows::front_window() == user.window).then_some(())).is_some(), "{name}");
    }
}

/// Why an app that was started is not seen with a window: its processes, their windows, and what the driver knows of them. And
/// whether it is so: the file runs, and no window of it is one that an app shows.
fn no_window(file: &str, id: &str) -> (String, bool) {
    use ::windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let took = start_menu::TOOK.lock().unwrap().map(|t| t.elapsed());
    let mut lines = vec![format!("    {file}: Windows said it took the start {took:?} ago")];
    let mut procs = vec![];
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).unwrap();
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut p);
        while more.is_ok() {
            let exe = String::from_utf16_lossy(&p.szExeFile[..p.szExeFile.iter().position(|c| *c == 0).unwrap_or(0)]);
            if exe.eq_ignore_ascii_case(file) {
                procs.push((p.th32ProcessID as i32, p.th32ParentProcessID as i32));
            }
            more = Process32NextW(snap, &mut p);
        }
        let _ = CloseHandle(snap);
    }
    let all = windows::list();
    let none = !procs.is_empty() && !all.iter().any(|w| procs.iter().any(|p| p.0 == w.pid) && w.on_screen() && !w.tool);
    for (pid, parent) in procs {
        let busy = rules::asked_now("program", pid as isize);
        let t = Instant::now();
        let run = running(&all);
        let reached = run.iter().any(|(a, _)| a.pid == pid);
        let read = (t.elapsed(), run.len());
        let app = app_of(pid, &all).map(|a| (a.0.id, a.0.name));
        lines.push(format!("    pid {pid}, parent {parent}, began {:?} (now {}); the program read now: {busy}; running() had it: {reached} ({} apps in {:?}, budget {READ:?}); app_of: {app:?}, the id looked for {id:?}",
            started(pid), start_menu::now(), read.1, read.0));
        for h in windows::tops().into_iter().filter(|h| thread_and_pid(*h).1 == pid || all.iter().any(|w| w.hwnd == *h && w.pid == pid)) {
            let w = windows::win(h);
            lines.push(format!("      window {h:#x} {:?} {:?}: visible {}, cloaked {}, tool {}, frame {:?}, on screen {}, in the list {}, of {}",
                w.class, w.title, windows::is_visible(h), w.cloaked, w.tool, w.frame, w.on_screen(), all.iter().any(|a| a.hwnd == h), w.pid));
        }
    }
    (lines.join("\n"), none)
}

/// The keyboard is heard only while an agent types, also when the listener is slow to come: after that it is off, and what it
/// heard is gone.
#[test]
fn the_keyboard_is_heard_only_while_it_types() {
    if !normal() {
        return;
    }
    // where the keys go: an app of normal rights, as Windows tells no listener of keys that go to an app of the administrator
    let _user = User::over(ASIDE);
    // a key that no app takes, from another program, as the user's keys come
    let key = || {
        user_does("key 135");
        sleep(Duration::from_millis(100));
    };
    let bad: Vec<u64> = [0, 800].into_iter().filter(|&slow| {
        user::SLOW.store(slow, Relaxed);
        let t = Instant::now();
        let heard = user::hearing_keys(|| { key(); user::KEY.load(Relaxed) != 0 });
        let took = t.elapsed();
        sleep(Duration::from_millis(300));   // the listener gets its end
        let cleared = user::KEY.load(Relaxed) == 0;
        key();
        let off = user::KEY.load(Relaxed) == 0;
        say(&format!("    the listener {slow} ms slow: heard {heard}, in {took:?}, Windows refused it {}; after: what it heard is gone {cleared}, it hears nothing more {off}", user::unheard()));
        !(heard && cleared && off)
    }).collect();
    user::SLOW.store(0, Relaxed);
    assert!(bad.is_empty(), "slow by {bad:?} ms");
}

/// What Windows goes by when it lets a program bring a window to the front, for the report.
fn front_rules() -> String {
    use ::windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut lock = 0u32;
    let _ = unsafe { SystemParametersInfoW(SPI_GETFOREGROUNDLOCKTIMEOUT, 0, Some((&raw mut lock).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let idle = unsafe { GetLastInputInfo(&mut i) }.as_bool().then(|| unsafe { ::windows::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(i.dwTime));
    let h = windows::front_window();
    let pid = thread_and_pid(h).1;
    format!("the lock of the front {lock} ms, input {idle:?} ms ago, in front {:?} of {pid}, started by {:?}; this is {}", windows::class(h), windows::parent(pid), std::process::id())
}

/// A window that the app opens while it is asked the last questions before a click or a letter gets neither, and an app that is
/// slow to answer them holds up no Stop.
#[test]
fn what_comes_up_meanwhile_gets_nothing() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let ours = Ours::new();
    let away = || unsafe { _ = SetCursorPos(900, 720) };
    let shows = |log: &str| log.lines().filter(|l| l.contains("hief") || l.starts_with("pressed") || l.trim() == "asked").map(String::from).collect::<Vec<_>>();
    let mut bad = vec![];

    let test = work("thief", &["thief".into()]);
    let app = test.app();
    away();
    ours.click();
    let r = real(&d, &app, &Act::Press(id(&d, &app, "Count")));
    let log = test.log();
    say(&format!("    a window that comes up right before a click: {r:?}; {:?}", shows(&log)));
    if log.contains("click Thief") || (!log.contains("thief shows") && r != Ok(Outcome::Done)) {
        bad.push("a click");
    }
    drop(test);

    let test = work("thief-keys", &["thief".into()]);
    let app = test.app();
    ours.click();
    let f = control(&d.see(&app).unwrap(), "Report name").frame;
    let into = real(&d, &app, &Act::Click(f[0] + 10.0, f[1] + 10.0));
    let r = real(&d, &app, &Act::Type("abcdefgh".into()));
    let log = test.log();
    say(&format!("    a window that comes up right before a letter: {into:?}, then {r:?}; {:?}", shows(&log)));
    if log.contains("in Thief") || !matches!(&r, Err(Fail::Partly(_, Some((3, 8))))) {
        bad.push("a letter");
    }
    drop(test);

    let test = work("sleepy", &["sleepy".into()]);
    let app = test.app();
    away();
    ours.click();
    let press = Act::Press(id(&d, &app, "Count"));
    let target = d.target(&app, &press).unwrap();
    let (r, stop) = std::thread::scope(|s| {
        let t = s.spawn(|| wait(4, || test.log().contains("asked").then(Instant::now)).map(|at| { d.release(&app); at }));
        let r = d.act(&app, &press, &target, true);
        (r, t.join().unwrap().map(|at| at.elapsed()))
    });
    sleep(Duration::from_secs(1));
    let log = test.log();
    say(&format!("    stopped while the app is slow to answer before a click: {r:?}, after {stop:?}; {:?}", shows(&log)));
    if stop.is_none_or(|t| t > Duration::from_millis(300) || log.contains("pressed")) {
        bad.push("slow");
    }
    drop(test);

    // a user who takes over meanwhile keeps the front as it is, and the agent hears which app is there
    let test = work("sleepy-back", &["sleepy".into()]);
    let app = test.app();
    ours.click();
    let r = std::thread::scope(|s| {
        s.spawn(|| if wait(5, || test.log().contains("asked").then_some(())).is_some() { user_does("move 3 0") });
        real(&d, &app, &Act::Press(id(&d, &app, "Count")))
    });
    let mine = windows::front_window() == window_of(&app);
    say(&format!("    the user moved the mouse while it was on its way: {r:?}; the app stayed in front: {mine}"));
    if !mine || !matches!(&r, Err(Fail::Other(t)) if t.contains("was left in front")) {
        bad.push("the front");
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// In a window of classic controls a letter that the control does not take presses the button with that letter.
#[test]
fn a_letter_presses_no_button() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let ours = Ours::new();
    let test = work("letters", &["more".into()]);
    let app = test.app();
    ours.click();
    // a choice that takes no letters gets the focus; an app that was not in front tells where its keys go only after that
    let twice = |a: Act| match real(&d, &app, &a) { Err(Fail::LookAgain) => real(&d, &app, &a), r => r };
    let into = twice(Act::Press(id(&d, &app, "First")));
    let tried: Vec<_> = [Act::Key("d".into()), Act::Key("shift+d".into()), Act::Type("d".into())].into_iter().map(twice).collect();
    let log = test.log();
    say(&format!("    a press on First: {into:?}; the letter d: {tried:?}; it printed {:?}", log.lines().collect::<Vec<_>>()));
    assert!(log.contains("focus First") && !log.contains("deleted"), "{log}");
    assert!(tried.iter().all(Result::is_err), "{tried:?}");
}

/// Text with a Return in a browser: the field shows just that text before Return is pressed, or nothing is typed.
#[test]
fn return_in_a_browser_is_checked_or_refused_first() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let ours = Ours::new();
    let page = concat!(env!("CARGO_MANIFEST_DIR"), "/tests-live/page.html").replace('\\', "/");
    let profile = format!("--user-data-dir={}", std::env::temp_dir().join("desk-front-edge").display());
    ours.click();   // what this process starts then comes to the front
    let old = windows::list();
    let mut edge = Command::new(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe").args(["--no-first-run", "--no-default-browser-check", &profile, &format!("file:///{page}")]).spawn().unwrap();
    let (w, app) = new_app(&old, 60, |w| w.class == "Chrome_WidgetWin_1" && w.title.contains("ready")).unwrap();
    sleep(Duration::from_secs(3));
    place(w.hwnd, [0, 0, 1000, 700]);
    let title = || windows::list().into_iter().find(|x| x.hwnd == w.hwnd).map(|x| x.title).unwrap_or_default();
    let into = |name: &str| { let f = control(&wait(30, || d.see(&app).ok()).unwrap(), name).frame; real(&d, &app, &Act::Click(f[0] + 10.0, f[1] + f[3] / 2.0)) };
    let mut bad = vec![];
    let mut go = |what: &str, a: Act, want: &str| {
        let before = title();
        let r = real(&d, &app, &a);
        let now = title();
        say(&format!("    {what}: {r:?}; the page says {before:?}, then {now:?}"));
        // a page cannot prove what it got, and refused before anything is typed is right too
        if !(matches!(r, Ok(Outcome::Done | Outcome::NotKnown)) && now.contains(want) || matches!(r, Err(Fail::Other(_))) && now == before) {
            bad.push(what.to_string());
        }
    };
    let clicked = into("Message");
    go("a line that is sent", Act::Type("hello\n".into()), "sent: hello");
    go("two lines that are sent", Act::Type("one\ntwo\n".into()), "never");
    let notes = into("Notes");
    go("two lines in a field of lines", Act::Type("a\nb".into()), "notes: a|b");
    say(&format!("    the clicks: {clicked:?}, {notes:?}"));
    unsafe { _ = PostMessageW(Some(hwnd(w.hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    let _ = edge.kill();
    wait(10, || (!windows::list().iter().any(|x| x.hwnd == w.hwnd)).then_some(()));   // the next test opens Edge too
    assert!(bad.is_empty(), "{bad:?}");
}
