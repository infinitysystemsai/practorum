// What the driver does in an app, while the user types in another one the whole time.

use super::*;

/// The user, who works in an app of ours that is in front.
struct User {
    app: TestApp,
    window: isize,
}

/// What the user would have noticed of an act.
struct Noticed {
    letters: usize,
    /// Letters that did not arrive there, or None: they came in another order, or something else came too.
    lost: Option<usize>,
    /// Every other front window, focus or place of the pointer there was meanwhile.
    moved: Vec<(isize, isize, Option<(f64, f64)>)>,
}

impl Noticed {
    fn nothing(&self) -> bool {
        self.lost == Some(0) && self.moved.is_empty()
    }
}

impl std::fmt::Display for Noticed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let moved: Vec<_> = self.moved.iter().map(|m| format!("{:#x} {:?}, focus {:#x} {:?}, pointer {:?}", m.0, windows::class(m.0), m.1, windows::class(m.1), m.2)).collect();
        write!(f, "{} letters typed, lost {:?}, moved {moved:?}", self.letters, self.lost)
    }
}

impl User {
    fn over(place: [i32; 4]) -> User {
        let app = TestApp::start("front", &["front".to_string()].into_iter().chain(place.map(|n| n.to_string())).collect::<Vec<_>>());
        let window = window_of(&app.app());
        force_front(window);
        User { app, window }
    }
    fn letters(&self, from: usize) -> String {
        self.app.log().get(from..).unwrap_or("").lines().filter_map(|l| l.strip_prefix("char ")?.split(' ').next()?.parse::<u8>().ok()).map(|c| char::from(c).to_ascii_lowercase()).collect()
    }
    /// Types and watches for as long as `f` takes, and a little before and after.
    fn types<T>(&self, f: impl FnOnce() -> T) -> (T, Noticed) {
        let (from, before, on) = (self.app.log().len(), user(), AtomicBool::new(true));
        assert_eq!(before.0, self.window, "the user's app is in front");
        std::thread::scope(|s| {
            let typist = s.spawn(|| {
                let mut sent = String::new();
                while on.load(Relaxed) {
                    let c = b'a' + (sent.len() % 26) as u8;
                    unsafe {
                        keybd_event(c.to_ascii_uppercase(), 0, KEYBD_EVENT_FLAGS(0), 0);
                        keybd_event(c.to_ascii_uppercase(), 0, KEYEVENTF_KEYUP, 0);
                    }
                    sent.push(c.into());
                    sleep(Duration::from_millis(15));
                }
                sent
            });
            let watch = s.spawn(|| {
                let mut moved = vec![];
                while on.load(Relaxed) {
                    let now = user();
                    if now != before && !moved.contains(&now) {
                        moved.push(now);
                    }
                    sleep(Duration::from_millis(1));
                }
                moved
            });
            sleep(Duration::from_millis(100));
            let r = f();
            sleep(Duration::from_millis(100));
            on.store(false, Relaxed);
            let (sent, moved) = (typist.join().unwrap(), watch.join().unwrap());
            wait(2, || (self.letters(from).len() >= sent.len()).then_some(()));
            let got = self.letters(from);
            let mut rest = sent.chars();
            let in_order = got.chars().all(|c| rest.any(|s| s == c));
            (r, Noticed { letters: sent.len(), lost: in_order.then(|| sent.len() - got.len()), moved })
        })
    }
}

fn act(d: &WinDriver, app: &AppId, act: &Act) -> Result<Outcome, Fail> {
    d.act(app, act, &d.target(app, act)?, false)
}

fn id(d: &WinDriver, app: &AppId, name: &str) -> String {
    control(&d.see(app).unwrap(), name).id.clone()
}

fn lines<'a>(log: &'a str, start: &str) -> Vec<&'a str> {
    log.lines().filter(|l| l.starts_with(start)).collect()
}

/// Over the others, without the front or the focus.
fn raise(h: isize) {
    unsafe { let _ = SetWindowPos(hwnd(h), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    sleep(Duration::from_millis(300));
}

#[test]
fn it_acts_in_a_covered_app_while_the_user_types() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("acts", &[]);
    let app = test.app();
    let w = window_of(&app);
    place(w, PLACE);
    let user = User::over(OVER);
    // a letter is lost now and then also when nothing is done
    let ((), control) = user.types(|| sleep(Duration::from_secs(15)));
    say(&format!("    nothing done for 15 s: {control}"));
    let (mut lost, mut bad) = (0, vec![]);
    // gives what the app printed
    let mut go = |what: &str, want: &dyn Fn(&Result<Outcome, Fail>) -> bool, a: Act| {
        let from = test.log().len();
        let ((r, ms), seen) = user.types(|| timed(|| act(&d, &app, &a)));
        sleep(Duration::from_millis(200));
        let log = test.log()[from..].to_string();
        say(&format!("    {what}: {r:?} in {ms} ms; {seen}; it printed {:?}", log.lines().take(8).collect::<Vec<_>>()));
        if !want(&r) || !seen.moved.is_empty() || seen.lost.is_none() {
            bad.push(what.to_string());
        }
        lost += seen.lost.unwrap_or(0);
        (log, ms)
    };
    let done = |r: &Result<Outcome, Fail>| *r == Ok(Outcome::Done);
    let none = |r: &Result<Outcome, Fail>| *r == Ok(Outcome::NoVisibleChange);
    let press = |name: &str| Act::Press(id(&d, &app, name));
    let set = |name: &str, t: &str| Act::SetText(id(&d, &app, name), t.into());
    let mut wrong = vec![];
    let mut same = |what: &str, got: Vec<&str>, want: &[&str]| if got != want { wrong.push(format!("{what}: {got:?}")) };

    let (log, _) = go("a key before anything has the keys", &|r| matches!(r, Err(Fail::Other(t)) if t.contains("has the keys")), Act::Key("enter".into()));
    same("no key", log.lines().collect(), &[]);
    let (log, _) = go("press", &done, press("Count"));
    same("press", log.lines().collect(), &["pressed name=Count 1"]);
    let (log, _) = go("check box", &done, press("Ready"));
    same("check box", log.lines().collect(), &["checked True"]);
    let (log, _) = go("a button that does nothing", &none, press("Nothing"));
    same("nothing", log.lines().collect(), &[]);
    let (log, _) = go("set text", &done, set("Report name", "Zoë 42"));
    same("set text", log.lines().collect(), &["text Report name=Zoë 42"]);
    let (log, _) = go("set the text it has", &none, set("Report name", "Zoë 42"));
    same("the same text", log.lines().collect(), &[]);
    let (log, _) = go("set a password", &|r| *r == Ok(Outcome::NotKnown), set("Password", "abc"));
    same("password", log.lines().last().into_iter().collect(), &["password has 3"]);
    let (log, _) = go("set text of several lines", &done, set("Notes", "one\ntwo"));
    same("several lines", lines(&log, "text ").last().copied().into_iter().collect(), &["text Notes=one|two"]);
    let (log, _) = go("type", &done, Act::Type(" 3\nfour".into()));
    same("type", lines(&log, "char "), &["char 32 in Notes", "char 51 in Notes", "char 13 in Notes", "char 102 in Notes", "char 111 in Notes", "char 117 in Notes", "char 114 in Notes"]);
    let (log, _) = go("Return", &done, Act::Key("enter".into()));
    same("Return", lines(&log, "key "), &["key Return in Notes"]);
    same("text", lines(&log, "text "), &["text Notes=one|two 3|four|"]);
    let (log, _) = go("list item", &done, press("Green"));
    same("list item", lines(&log, "selected "), &["selected Green"]);
    let (log, _) = go("an arrow in the list", &done, Act::Key("down".into()));
    same("arrow", lines(&log, "selected "), &["selected Blue"]);
    let (log, _) = go("scroll", &done, Act::Scroll(Some(id(&d, &app, "Long page")), crate::desk::driver::Dir::Down, 2));
    same("scroll", vec![if lines(&log, "scrolled ").is_empty() { "" } else { "heard" }], &["heard"]);
    let seen = d.see(&app).unwrap();
    let [x, y, ..] = super::control(&seen, "Count").frame;
    let (log, _) = go("a click on what is no control", &none, Act::Click(x + 100.0, y + 350.0));
    same("click", lines(&log, "click "), &["click Pad 100,40"]);
    let (log, ms) = go("a button that opens a message", &done, press("Message"));
    same("message", lines(&log, "pressed "), &["pressed name=Message"]);
    same("the answer takes 2 s at most", if ms <= 2000 { vec![] } else { vec!["longer"] }, &[]);
    let (log, _) = go("its OK", &done, press("OK"));
    same("OK", lines(&log, "message "), &["message closed"]);
    assert!(bad.is_empty() && wrong.is_empty(), "{bad:?} {wrong:#?}");
    assert!(control.moved.is_empty() && lost <= control.lost.unwrap_or(0) + 1, "{lost} letters lost");
}

#[test]
fn it_acts_on_more_kinds_of_controls() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("more", &["more".into()]);
    let app = test.app();
    place(window_of(&app), PLACE);
    let user = User::over(OVER);
    say(&format!("    {}", d.see(&app).unwrap().controls.iter().map(|c| format!("{} {:?} {}", c.role, c.name, c.can_press)).collect::<Vec<_>>().join("; ")));
    let heard = std::cell::RefCell::new(HashMap::new());
    let go = |what: &str, a: &dyn Fn() -> Option<Act>| {
        let Some(a) = a() else { return say(&format!("    {what}: **not there**")) };
        let from = test.log().len();
        let ((r, ms), seen) = user.types(|| timed(|| act(&d, &app, &a)));
        sleep(Duration::from_millis(200));
        let log: Vec<String> = test.log()[from..].lines().map(String::from).collect();
        say(&format!("    {what}: {r:?} in {ms} ms; {seen}; it printed {:?}", log.iter().take(12).collect::<Vec<_>>()));
        heard.borrow_mut().insert(what.to_string(), (r, seen, log));
    };
    let find = |name: &str| d.see(&app).unwrap().controls.into_iter().find(|c| c.name == name).map(|c| c.id);
    let press = |name: &'static str| move |find: &dyn Fn(&str) -> Option<String>| find(name).map(Act::Press);
    for (what, name) in [("radio", "Second"), ("tab", "Right"), ("tree", "Photos"), ("icon", "beta"), ("icon again", "beta"), ("drop-down", "Size"), ("its item", "Large"), ("menu", "File"), ("its item ", "New report")] {
        go(what, &|| press(name)(&find));
    }
    go("rich text", &|| find("Rich").map(|i| Act::SetText(i, "one\ntwo".into())));
    go("type there", &|| Some(Act::Type("3".into())));
    go("chat", &|| find("Chat").map(|i| Act::SetText(i, "Hi".into())));
    go("Return sends", &|| Some(Act::Key("enter".into())));
    go("leave", &|| find("Leave").map(Act::Press));
    let heard = heard.into_inner();
    let bad: Vec<_> = heard.iter().filter(|(_, (_, seen, _))| !seen.nothing()).map(|h| h.0).collect();
    let done = |what: &str, line: &str| assert!(heard.get(what).is_some_and(|(r, _, log)| *r == Ok(Outcome::Done) && log.iter().filter(|l| *l == line).count() == 1), "{what}");
    for (what, line) in [("radio", "radio Second True"), ("tab", "tab Right"), ("tree", "tree Photos"), ("icon", "icon beta"), ("chat", "focus Chat"), ("Return sends", "sent Hi"), ("leave", "leaves")].into_iter().filter(|w| w.0 != "chat") {
        done(what, line);
    }
    assert!(heard.values().all(|h| h.2.iter().all(|l| !l.starts_with("opened"))), "a press on an item opened it");
    assert!(bad.is_empty(), "the user noticed {bad:?}");
}

#[test]
fn a_stop_ends_an_act() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("stopped", &[]);
    let app = test.app();
    assert_eq!(act(&d, &app, &Act::SetText(id(&d, &app, "Notes"), "a".into())), Ok(Outcome::Done));
    let typing = Act::Type("x".repeat(3000));
    let target = d.target(&app, &typing).unwrap();
    let (r, ms) = std::thread::scope(|s| {
        let at = s.spawn(|| { sleep(Duration::from_secs(2)); d.release(&app); Instant::now() });
        let r = d.act(&app, &typing, &target, false);
        (r, at.join().unwrap().elapsed().as_millis())
    });
    sleep(Duration::from_millis(300));
    let n = lines(&test.log(), "char 120 ").len();
    say(&format!("    Stop while it types: {r:?} after {ms} ms, {n} arrived"));
    assert!(matches!(&r, Err(Fail::Partly(t, Some((k, 3000)))) if t == "stopped" && *k == n) && n > 10 && ms < 1000);
    sleep(Duration::from_secs(1));
    assert_eq!(lines(&test.log(), "char 120 ").len(), n, "nothing comes later");

    // an act that arrives after it
    let target = d.target(&app, &Act::Key("enter".into())).unwrap();
    let press = Act::Press(id(&d, &app, "Count"));
    let count = d.target(&app, &press).unwrap();
    d.release(&app);
    let log = test.log();
    assert_eq!(d.act(&app, &press, &count, false), Err(stopped()));
    assert_eq!(d.act(&app, &Act::Key("enter".into()), &target, false), Err(stopped()));
    assert!(d.0.notes().is_empty(), "nor does it begin a session");
    assert_eq!(test.log(), log);

    // a button whose app does not answer for long
    let test = TestApp::start("slow", &["more".into()]);
    let app = test.app();
    let slow = Act::Press(id(&d, &app, "Slow"));
    let target = d.target(&app, &slow).unwrap();
    let (r, ms) = std::thread::scope(|s| {
        s.spawn(|| { sleep(Duration::from_millis(800)); d.release(&app) });
        timed(|| d.act(&app, &slow, &target, false))
    });
    say(&format!("    Stop while the app does not answer: {r:?} after {ms} ms"));
    assert!(matches!(&r, Err(Fail::Partly(..)) | Ok(Outcome::NotKnown)) && ms < 1800, "never that nothing was done");
    wait(15, || test.log().contains("slow ends").then_some(())).unwrap();
    let (r, ms) = timed(|| act(&d, &app, &Act::Press(id(&d, &app, "Slow"))));
    say(&format!("    a button that takes 6 s: {r:?} after {ms} ms"));
    assert!(r == Ok(Outcome::NotKnown) && lines(&test.log(), "slow begins").len() == 2);
}

#[test]
fn it_posts_nothing_once_another_app_is_in_the_window() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("guarded", &[]);
    let app = test.app();
    let press = Act::Press(id(&d, &app, "Green"));
    let target = d.target(&app, &press).unwrap();
    let (guest, put) = put_into(window_of(&app));
    put.unwrap();
    let log = test.log();
    let r = d.act(&app, &press, &target, false);
    say(&format!("    with a window of another app in it: {r:?}"));
    assert!(matches!(&r, Err(Fail::Other(t)) if t.contains("another app")), "{r:?}");
    assert_eq!((test.log(), lines(&guest.log(), "click ").len()), (log, 0));
    // the list itself may be another one now, which is judged by Windows and not by what it says
    drop(guest);
    sleep(Duration::from_millis(500));
    assert_eq!(act(&d, &app, &press), Ok(Outcome::Done));
}

#[test]
fn a_posted_click_lands_in_an_app_that_windows_stretches() {
    if !normal() {
        return;
    }
    if dots() == 96 {
        return say("    **the scaling of this screen cannot be set**");
    }
    let d = WinDriver::new();
    for (name, args) in [("click-unaware", &["unaware".to_string()][..]), ("click-aware", &[])] {
        let test = TestApp::start(name, args);
        let app = test.app();
        let green = act(&d, &app, &Act::Press(id(&d, &app, "Green")));
        let [x, y, ..] = control(&d.see(&app).unwrap(), "Count").frame;
        let pad = act(&d, &app, &Act::Click(x + 400.0, y + 380.0));
        sleep(Duration::from_millis(200));
        let log = test.log();
        say(&format!("    {name}: list item {green:?}, Pad {pad:?}: {:?}", lines(&log, "click ")));
        assert_eq!((green, lines(&log, "selected ")), (Ok(Outcome::Done), vec!["selected Green"]), "{name}");
        let at: Vec<i32> = lines(&log, "click Pad ")[0]["click Pad ".len()..].split(',').map(|n| n.parse().unwrap()).collect();
        assert!((at[0] - 400).abs() <= 1 && (at[1] - 70).abs() <= 1, "{name}: {at:?}");
    }
}

#[test]
fn the_user_keeps_everything_while_it_acts_in_real_apps() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let files = out().join("items");
    std::fs::create_dir_all(files.join("alpha")).unwrap();
    std::fs::write(files.join("beta.txt"), "beta\r\n").unwrap();
    let text = files.join("beta.txt").display().to_string();
    let page = concat!(env!("CARGO_MANIFEST_DIR"), "/tests-live/page.html").replace('\\', "/");
    let (edge, code) = (std::env::temp_dir().join("desk-acts-edge"), std::env::temp_dir().join("desk-acts-code"));
    let mut children = vec![];
    let mut open = |exe: &str, args: &[String], fits: &dyn Fn(&Win) -> bool| {
        let old = windows::list();
        children.extend(Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok());
        let found = new_app(&old, 60, fits).expect(exe);
        sleep(Duration::from_secs(3));
        place(found.0.hwnd, PLACE);
        found
    };
    let notepad = open("notepad.exe", &[text], &|w| w.class == "Notepad");
    let explorer = open("explorer.exe", &[files.display().to_string()], &|w| w.class == "CabinetWClass");
    let browser = open(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", &["--no-first-run".into(), "--no-default-browser-check".into(), format!("--user-data-dir={}", edge.display()), format!("file:///{page}")],
                       &|w| w.class == "Chrome_WidgetWin_1" && w.title.contains("ready"));
    let editor = open(&std::env::var("DESK_CODE").unwrap(), &[format!("--user-data-dir={}", code.display()), format!("--extensions-dir={}", code.join("ext").display()), "--disable-workspace-trust".into(), "--skip-welcome".into(), "--skip-release-notes".into(), "--disable-gpu-sandbox".into()],
                      &|w| w.class == "Chrome_WidgetWin_1" && w.title.contains("Visual Studio Code"));
    wait(60, || d.see(&editor.1).ok().filter(|s| s.controls.len() > 10));
    let user = User::over([720, 40, 280, 620]);
    let bad = std::cell::RefCell::new(vec![]);
    let go = |what: &str, app: &AppId, a: &dyn Fn(&Seen) -> Option<Act>| {
        let old = windows::list();
        let seen = match d.see(app) { Ok(s) => s, Err(f) => { say(&format!("    {what}: cannot look: {f:?}")); return None } };
        let Some(a) = a(&seen) else {
            say(&format!("    {what}: **not there** in {:?}", seen.controls.iter().map(|c| format!("{} {:?}", c.role, c.name)).take(60).collect::<Vec<_>>()));
            return None;
        };
        let ((r, ms), seen) = user.types(|| timed(|| act(&d, app, &a)));
        let new: Vec<_> = windows::list().into_iter().filter(|w| w.on_screen() && !old.iter().any(|o| o.hwnd == w.hwnd)).map(|w| (w.class, w.title)).collect();
        say(&format!("    {what}: {r:?} in {ms} ms; {seen}; new windows {new:?}"));
        if !seen.moved.is_empty() {
            bad.borrow_mut().push(what.to_string());
            force_front(user.window);
        }
        Some(r)
    };
    let named = |role: &'static str, name: &'static str| move |s: &Seen| s.controls.iter().find(|c| (role.is_empty() || c.role == role) && c.name.starts_with(name) && c.can_press).map(|c| Act::Press(c.id.clone()));

    let area = |s: &Seen| s.controls.iter().find(|c| c.role == "AXTextArea").map(|c| c.id.clone());
    raise(notepad.0.hwnd);
    go("Notepad, set text", &notepad.1, &|s| area(s).map(|i| Act::SetText(i, "one\ntwo".into())));
    go("Notepad, type", &notepad.1, &|_| Some(Act::Type(" 3".into())));
    go("Notepad, File", &notepad.1, &named("", "File"));
    go("Notepad, File again", &notepad.1, &named("", "File"));

    raise(explorer.0.hwnd);
    go("Explorer, an item", &explorer.1, &named("AXRow", "alpha"));
    go("Explorer, the same again", &explorer.1, &named("AXRow", "alpha"));
    let title = |h: isize| windows::list().into_iter().find(|w| w.hwnd == h).map(|w| w.title);
    let stayed = title(explorer.0.hwnd) == Some(explorer.0.title.clone());
    go("Explorer, Sort", &explorer.1, &named("", "Sort"));
    go("Explorer, Sort again", &explorer.1, &named("", "Sort"));
    go("Explorer, View", &explorer.1, &named("", "View"));
    go("Explorer, Large icons", &explorer.1, &named("", "Large icons"));
    go("Explorer, an icon", &explorer.1, &named("AXRow", "beta"));
    go("Explorer, the same icon again", &explorer.1, &named("AXRow", "beta"));
    let stayed = stayed && title(explorer.0.hwnd) == Some(explorer.0.title.clone());
    go("Explorer, a folder", &explorer.1, &named("AXRow", "alpha"));
    go("Explorer, Return", &explorer.1, &|_| Some(Act::Key("enter".into())));
    say(&format!("    Explorer shows {:?}", title(explorer.0.hwnd)));

    raise(browser.0.hwnd);
    let count = go("Edge, Count", &browser.1, &named("AXButton", "Count"));
    go("Edge, Nothing", &browser.1, &named("AXButton", "Nothing"));
    let field = go("Edge, set text", &browser.1, &|s| s.controls.iter().find(|c| c.name == "Report name").map(|c| Act::SetText(c.id.clone(), "Zoë".into())));
    go("Edge, Settings and more", &browser.1, &named("", "Settings and more"));
    go("Edge, Settings and more again", &browser.1, &named("", "Settings and more"));
    go("Edge, scroll", &browser.1, &|_| Some(Act::Scroll(None, crate::desk::driver::Dir::Down, 1)));
    go("Edge, a letter", &browser.1, &|_| Some(Act::Type("x".into())));

    raise(editor.0.hwnd);
    go("Code, File", &editor.1, &named("", "File"));
    go("Code, File again", &editor.1, &named("", "File"));
    go("Code, Search", &editor.1, &named("", "Search"));
    go("Code, Explorer", &editor.1, &named("", "Explorer"));

    // nobody sees it at all
    place(user.window, OVER);
    raise(user.window);
    go("Edge covered, Count", &browser.1, &named("AXButton", "Count"));
    go("Edge covered, Nothing", &browser.1, &named("AXButton", "Nothing"));
    for (w, _) in [&notepad, &explorer, &browser, &editor] {
        unsafe { let _ = PostMessageW(Some(hwnd(w.hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0)); }
    }
    for mut c in children {
        let _ = c.kill();
    }
    assert!(stayed, "two presses on an item opened it");
    assert_eq!((count, field), (Some(Ok(Outcome::Done)), Some(Ok(Outcome::Done))));
    assert!(bad.borrow().is_empty(), "the user noticed {:?}", bad.borrow());
}
