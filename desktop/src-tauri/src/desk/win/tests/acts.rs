// What the driver does in an app, while the user types in another one the whole time.

use super::*;

/// The user, who works in an app of ours that is in front.
pub(super) struct User {
    pub(super) app: TestApp,
    pub(super) window: isize,
}

/// What the user would have noticed of an act.
pub(super) struct Noticed {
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
    pub(super) fn over(place: [i32; 4]) -> User {
        let app = TestApp::start("front", &["front".to_string()].into_iter().chain(place.map(|n| n.to_string())).collect::<Vec<_>>());
        let window = window_of(&app.app());
        force_front(window);
        User { app, window }
    }
    /// What an app printed from there on, once it prints no more.
    pub(super) fn heard(test: &TestApp, from: usize) -> String {
        let mut was = test.log().len();
        wait(3, || { sleep(Duration::from_millis(400)); let now = test.log().len(); (std::mem::replace(&mut was, now) == now).then_some(()) });
        test.log()[from..].to_string()
    }
    fn letters(&self, from: usize) -> String {
        self.app.log().get(from..).unwrap_or("").lines().filter_map(|l| l.strip_prefix("char ")?.split(' ').next()?.parse::<u8>().ok()).map(|c| char::from(c).to_ascii_lowercase()).collect()
    }
    pub(super) fn in_front(&self) {
        if unsafe { GetForegroundWindow() } != hwnd(self.window) {
            let f = unsafe { GetForegroundWindow() }.0 as isize;
            say(&format!("    before that {:?} {:?} was in front", windows::class(f), windows::list().into_iter().find(|w| w.hwnd == f).map(|w| w.title)));
            force_front(self.window);
        }
    }
    /// Types and watches for as long as `f` takes, and a little before and after.
    pub(super) fn types<T>(&self, f: impl FnOnce() -> T) -> (T, Noticed) {
        self.in_front();
        let (from, before, on) = (self.app.log().len(), user(), AtomicBool::new(true));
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

pub(super) fn act(d: &WinDriver, app: &AppId, act: &Act) -> Result<Outcome, Fail> {
    d.act(app, act, &d.target(app, act)?, false)
}

/// The same, and how long the act alone took.
fn act_timed(d: &WinDriver, app: &AppId, act: &Act) -> (Result<Outcome, Fail>, u128) {
    match d.target(app, act) {
        Ok(t) => timed(|| d.act(app, act, &t, false)),
        Err(f) => (Err(f), 0),
    }
}

pub(super) fn id(d: &WinDriver, app: &AppId, name: &str) -> String {
    control(&d.see(app).unwrap(), name).id.clone()
}

pub(super) fn lines<'a>(log: &'a str, start: &str) -> Vec<&'a str> {
    log.lines().filter(|l| l.starts_with(start)).collect()
}

/// Over the others, without the front or the focus.
pub(super) fn raise(h: isize) {
    unsafe { let _ = SetWindowPos(hwnd(h), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    sleep(Duration::from_millis(300));
}

/// Does it with the first control of that name, or of that class.
fn with<T: Send + 'static>(h: isize, name: &'static str, f: impl FnOnce(&rules::Node, &uia::El) -> T + Send + 'static) -> Option<T> {
    apart(WHOLE, move || {
        let (a, off) = (AppId { name: String::new(), id: String::new(), pid: 0, started: 0 }, AtomicBool::new(false));
        let (t, els) = uia::read(h, MAX_NODES, &Clock { app: &a, ended: &off, until: Instant::now() + READ }, |_| true).ok()?;
        let i = t.nodes.iter().position(|n| n.name == name || n.raw.class == name)?;
        Some(f(&t.nodes[i], &els[i]))
    })?
}

fn value_of(h: isize, name: &'static str) -> Option<String> {
    with(h, name, |_, el| uia::value(el))?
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
        let ((r, ms), seen) = user.types(|| act_timed(&d, &app, &a));
        let log = User::heard(&test, from);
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
    go("set the text it has", &none, set("Report name", "Zoë 42"));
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
    let (log, _) = go("an arrow in the list", &|r| matches!(r, Ok(Outcome::Done | Outcome::NotKnown)), Act::Key("down".into()));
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
    let (log, ms) = go("its OK", &done, press("OK"));
    same("OK", lines(&log, "message "), &["message closed"]);
    same("that too", if ms <= 4000 { vec![] } else { vec!["longer"] }, &[]);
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
        let ((r, ms), seen) = user.types(|| act_timed(&d, &app, &a));
        let log: Vec<String> = User::heard(&test, from).lines().map(String::from).collect();
        say(&format!("    {what}: {r:?} in {ms} ms; {seen}; it printed {:?}", log.iter().take(12).collect::<Vec<_>>()));
        heard.borrow_mut().insert(what.to_string(), (r, seen, log));
    };
    let find = |name: &str| d.see(&app).unwrap().controls.into_iter().find(|c| c.name == name).map(|c| c.id);
    let press = |name: &'static str| move |find: &dyn Fn(&str) -> Option<String>| find(name).map(Act::Press);
    for (what, name) in [("radio", "Second"), ("tab", "Right"), ("tree", "Photos"), ("icon", "beta"), ("icon again", "beta"), ("drop-down", "Size"), ("its item", "Large"), ("menu", "File"), ("its item ", "New report")] {
        go(what, &|| press(name)(&find));
    }
    go("rich text", &|| find("Rich").map(|i| Act::SetText(i, "one\ntwo".into())));
    let w = window_of(&app);
    say(&format!("    it holds {:?}, the drop-down {:?}", value_of(w, "Rich"), value_of(w, "Size")));
    go("a click into it", &|| d.see(&app).ok().and_then(|s| s.controls.into_iter().find(|c| c.name == "Rich")).map(|c| Act::Click(c.frame[0] + 50.0, c.frame[1] + 60.0)));
    go("type there", &|| Some(Act::Type("3".into())));
    let t = tree(window_of(&app));
    let rich = t.nodes.iter().find(|n| n.name == "Rich").unwrap().raw.clone();
    let from = test.log().len();
    let ((), seen) = user.types(|| "4\n5".chars().for_each(|c| { input::key(rich.hwnd, if c == '\n' { rules::RETURN } else { rules::Stroke::Char(c) }); }));
    say(&format!("    posted to {:?} (kind {}): {seen}; it printed {:?}", rich.class, rich.kind, &test.log()[from..]));
    let into = |name: &'static str| with(w, name, |n, _| n.raw.frame).map(|f| Act::Click(f[0] - bounds(w)[0] + 20.0, f[1] - bounds(w)[1] + 20.0));
    go("a click into an own area", &|| into("Board"));
    go("letters there", &|| Some(Act::Type("a d".into())));
    go("a click into one that wants no letters", &|| into("Plain"));
    go("letters for nobody", &|| Some(Act::Type("d".into())));
    go("a key for nobody", &|| Some(Act::Key("d".into())));
    let deleted = || { sleep(Duration::from_millis(300)); test.log().contains("deleted") };
    let refused = !deleted();
    input::key(with(w, "Plain", |n, _| n.raw.hwnd).unwrap(), rules::Stroke::Char('d'));
    say(&format!("    the button beside it was pressed: {}, and by a letter that nobody judged: {}", !refused, deleted()));
    let trap = deleted();
    go("chat", &|| find("Chat").map(|i| Act::SetText(i, "Hi".into())));
    go("Return sends", &|| Some(Act::Key("enter".into())));
    go("leave", &|| find("Leave").map(Act::Press));
    let heard = heard.into_inner();
    let bad: Vec<_> = heard.iter().filter(|(_, (_, seen, _))| !seen.nothing()).map(|h| h.0).collect();
    let mut not_done = vec![];
    let mut done = |what: &str, line: &str| if !heard.get(what).is_some_and(|(r, _, log)| *r == Ok(Outcome::Done) && log.iter().filter(|l| *l == line).count() == 1) { not_done.push(what.to_string()) };
    for (what, line) in [("radio", "radio Second True"), ("tab", "tab Right"), ("tree", "tree Photos"), ("icon", "icon beta"), ("its item", "size Large"), ("menu", "menu opened"), ("its item ", "menu New report"), ("type there", "char 51 in Rich"), ("Return sends", "sent Hi"), ("leave", "leaves")] {
        done(what, line);
    }
    assert!(not_done.is_empty(), "{not_done:?}");
    let of = |what: &str| heard.get(what).map(|h| (h.0.clone(), h.2.iter().map(String::as_str).filter(|l| l.starts_with("char ")).collect::<Vec<_>>())).unwrap();
    assert_eq!(of("letters there").1, ["char 97 in Board", "char 32 in Board", "char 100 in Board"]);
    for what in ["letters for nobody", "a key for nobody"] {
        assert!(matches!(of(what), (Err(Fail::NeedsMouse(_)), log) if log.is_empty()), "{what}");
    }
    assert!(refused && trap, "a letter presses the button beside it, and none was sent");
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

    // right before the app is asked, however long it took to get there
    let (w, log) = (window_of(&app), test.log());
    let said = (with(w, "Count", |_, el| uia::Moved::new(el).ask(&rules::Ask::Invoke, || false)), with(w, "Notes", |n, _| input::replace(n.raw.hwnd, "b", || false)));
    sleep(Duration::from_millis(300));
    assert_eq!((said, test.log()), ((Some(rules::Said::Unsure), Some(rules::Said::Unsure)), log));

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
    let user = User::over([700, 40, 300, 300]);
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

    // the same for what is asked of a control: that answers only when the app is through with it
    wait(15, || (lines(&test.log(), "slow ends").len() == 2).then_some(())).unwrap();
    let menu = |item: &str| {
        assert_eq!(act(&d, &app, &Act::Press(id(&d, &app, "File"))), Ok(Outcome::Done));
        Act::Press(id(&d, &app, item))
    };
    let question = menu("Question");
    let (r, ms) = act_timed(&d, &app, &question);
    say(&format!("    a menu item that opens a message: {r:?} after {ms} ms"));
    assert!(r == Ok(Outcome::Done) && ms < 2000);
    // the app answers nobody as long as it is asked to press it, and nobody waits for that longer than some seconds
    let (ok, ms) = timed(|| wait(20, || d.see(&app).ok()?.controls.into_iter().find(|c| c.name == "OK")));
    say(&format!("    the message can be read after {ms} ms"));
    assert!(ok.is_some() && ms < 10_000);
    user.in_front();   // with Escape, which closes it
    wait(5, || test.log().contains("question closed").then_some(())).unwrap();
    let job = menu("Long job");
    let target = d.target(&app, &job).unwrap();
    let (r, ms) = std::thread::scope(|s| {
        s.spawn(|| { wait(10, || test.log().contains("job begins").then_some(())); sleep(Duration::from_millis(200)); d.release(&app) });
        timed(|| d.act(&app, &job, &target, false))
    });
    say(&format!("    Stop while a menu item is at work: {r:?} after {ms} ms, it printed {:?}", lines(&test.log(), "job ")));
    assert!(matches!(&r, Err(Fail::Partly(..)) | Ok(Outcome::NotKnown)) && ms < 5000 && lines(&test.log(), "job ") == ["job begins"], "never that nothing was done");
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
    assert_eq!(r, Err(Fail::LookAgain), "there is more in it than was judged");
    let r = act(&d, &app, &press);
    say(&format!("    and judged with it: {r:?}"));
    assert!(matches!(&r, Err(Fail::Other(t)) if t.contains("another app")), "{r:?}");
    assert_eq!((test.log(), lines(&guest.log(), "click ").len()), (log, 0));
    drop(guest);
    sleep(Duration::from_millis(500));
    assert_eq!(act(&d, &app, &press), Ok(Outcome::Done));
}

#[test]
fn a_point_or_a_return_that_changed_gets_nothing() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("restless", &["restless".into()]);
    let app = test.app();
    let [x, y, ..] = control(&d.see(&app).unwrap(), "Count").frame;
    let r: Vec<_> = (0..3).map(|_| act(&d, &app, &Act::Click(x + 100.0, y + 350.0))).collect();
    say(&format!("    a click on something that moves: {r:?}, it printed {:?}", lines(&test.log(), "click ")));
    assert!(r.iter().any(|r| *r == Err(Fail::LookAgain)), "it stood still each time");
    assert_eq!(lines(&test.log(), "click ").len(), r.iter().filter(|r| r.is_ok()).count());

    let test = TestApp::start("return", &["more".into()]);
    let app = test.app();
    assert_eq!(act(&d, &app, &Act::SetText(id(&d, &app, "Chat"), "Hi".into())), Ok(Outcome::Done));
    say(&format!("    Return there is judged by {:?}", d.target(&app, &Act::Key("enter".into()))));
    let r = act(&d, &app, &Act::Type("+\n".into()));
    sleep(Duration::from_millis(300));
    say(&format!("    what has the keys is another one once the first letter is there: {r:?}, it printed {:?}", lines(&test.log(), "sent ")));
    assert!(matches!(r, Err(Fail::Partly(_, Some((1, 2))))) && lines(&test.log(), "sent ").is_empty());
    let r = act(&d, &app, &Act::Key("enter".into()));
    sleep(Duration::from_millis(300));
    assert!(r.is_ok() && lines(&test.log(), "sent ") == ["sent Hi+"], "and not more: {r:?}");
    assert_eq!(act(&d, &app, &Act::SetText(id(&d, &app, "Chat"), "Hi".into())), Ok(Outcome::Done));
    let r = act(&d, &app, &Act::Type("*\n".into()));
    sleep(Duration::from_millis(300));
    say(&format!("    the field makes something else of what is typed: {r:?}, it holds {:?}", value_of(window_of(&app), "Chat")));
    assert!(matches!(&r, Err(Fail::Partly(t, Some((1, 2)))) if t.contains("just what was typed")) && lines(&test.log(), "sent ").len() == 1);
    assert_eq!(act(&d, &app, &Act::SetText(id(&d, &app, "Chat"), "".into())), Ok(Outcome::Done));
    let r = act(&d, &app, &Act::Type("one two\nthree\n".into()));
    sleep(Duration::from_millis(300));
    say(&format!("    two lines that are sent: {r:?}, it printed {:?}", lines(&test.log(), "sent ")));
    assert!(r.is_ok() && lines(&test.log(), "sent ")[1..] == ["sent one two", "sent three"]);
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
        let _user = User::over(OVER);   // else there is nobody in front, and the app comes there by itself
        let green = act(&d, &app, &Act::Press(id(&d, &app, "Green")));
        let seen = d.see(&app).unwrap();
        let [x, y, ..] = control(&seen, "Count").frame;
        // 400 to the right and 380 down, as the app counts
        let pad = act(&d, &app, &Act::Click(x + 400.5 / seen.scale, y + 380.5 / seen.scale));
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
    // else it starts the one for Linux, which opens a window of its own over everything
    std::fs::create_dir_all(code.join("User")).unwrap();
    std::fs::write(code.join("User/settings.json"), r#"{"terminal.integrated.useWslProfiles": false}"#).unwrap();
    let user = User::over([560, 40, 440, 620]);
    let mut children = vec![];
    let mut open = |exe: &str, args: &[String], fits: &dyn Fn(&Win) -> bool| {
        let old = windows::list();
        children.extend(Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok());
        let found = new_app(&old, 60, fits).expect(exe);
        sleep(Duration::from_secs(3));
        place(found.0.hwnd, [0, 0, 1000, 700]);
        raise(found.0.hwnd);
        found
    };
    let close = |w: &Win| unsafe { let _ = PostMessageW(Some(hwnd(w.hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0)); };
    let bad = std::cell::RefCell::new(vec![]);
    let go = |what: &str, app: &AppId, a: &dyn Fn(&Seen) -> Option<Act>| {
        let old = windows::list();
        let seen = match d.see(app) { Ok(s) => s, Err(f) => { say(&format!("    {what}: cannot look: {f:?}")); return None } };
        let Some(a) = a(&seen) else {
            say(&format!("    {what}: **not there** in {:?}", seen.controls.iter().map(|c| format!("{} {:?}", c.role, c.name)).take(60).collect::<Vec<_>>()));
            return None;
        };
        let (covered, left_out, no_page) = (seen.covered, seen.left_out, seen.no_page);
        let shown = || d.0.window(app).map(|w| tree(w.1.root).lines().into_values().flatten().collect::<std::collections::HashSet<_>>()).unwrap_or_default();
        let before = if what.contains("Nothing") { shown() } else { Default::default() };
        let ((r, ms), seen) = user.types(|| act_timed(&d, app, &a));
        let new: Vec<_> = windows::list().into_iter().filter(|w| w.on_screen() && !old.iter().any(|o| o.hwnd == w.hwnd)).map(|w| (w.class, w.title)).collect();
        // what the page itself says it did last
        let titled = d.0.window(app).map(|w| format!("{:#x} {:?}", w.1.hwnd, w.1.title)).unwrap_or_default();
        say(&format!("    {what}: {r:?} in {ms} ms; {seen}; new windows {new:?}; titled {titled}{}", if covered || left_out || no_page { format!("; covered {covered}, left out {left_out}, no page {no_page}") } else { String::new() }));
        if what.contains("Nothing") {
            let after = shown();
            say(&format!("        gone {:?}, new {:?}", before.difference(&after).take(5).collect::<Vec<_>>(), after.difference(&before).take(5).collect::<Vec<_>>()));
        }
        if !seen.moved.is_empty() {
            bad.borrow_mut().push(what.to_string());
            force_front(user.window);
        }
        Some(r)
    };
    let named = |role: &'static str, name: &'static str| move |s: &Seen| s.controls.iter().find(|c| (role.is_empty() || c.role == role) && c.name.starts_with(name) && c.can_press).map(|c| Act::Press(c.id.clone()));

    let area = |s: &Seen| s.controls.iter().find(|c| c.role == "AXTextArea").map(|c| c.id.clone());
    let notepad = open("notepad.exe", &[text], &|w| w.class == "Notepad");
    go("Notepad, set text", &notepad.1, &|s| area(s).map(|i| Act::SetText(i, "one\ntwo".into())));
    go("Notepad, a click into it", &notepad.1, &|s| s.controls.iter().find(|c| c.role == "AXTextArea").map(|c| Act::Click(c.frame[0] + c.frame[2] / 2.0, c.frame[1] + c.frame[3] / 2.0)));
    go("Notepad, type", &notepad.1, &|_| Some(Act::Type(" 3".into())));
    let keeps = tree(notepad.0.hwnd).nodes.iter().find(|n| rules::has_caret(&n.raw.class)).map(|n| (input::keeps_return(n.raw.hwnd), input::caret(n.raw.hwnd)));
    say(&format!("    it keeps Return, its caret: {keeps:?}; it holds {:?}", value_of(notepad.0.hwnd, "RichEditD2DPT").or_else(|| value_of(notepad.0.hwnd, "Edit"))));
    go("Notepad, File", &notepad.1, &named("", "File"));
    go("Notepad, File again", &notepad.1, &named("", "File"));

    close(&notepad.0);
    let explorer = open("explorer.exe", &[files.display().to_string()], &|w| w.class == "CabinetWClass");
    let title = |h: isize| windows::list().into_iter().find(|w| w.hwnd == h).map(|w| w.title);
    let here = title(explorer.0.hwnd);
    go("Explorer, an item", &explorer.1, &named("AXRow", "alpha"));
    go("Explorer, the same again", &explorer.1, &named("AXRow", "alpha"));
    let stayed = title(explorer.0.hwnd) == here;
    let of = |h: isize| format!("{h:#x} {:?}", windows::class(h));
    let opens = |what: &str| {
        let keys = d.0.notes().get(&key_of(&explorer.1)).and_then(|n| n.keys);
        say(&format!("    the keys there are for {:?}, its own focus is {}", keys.map(|k| of(k.0)), of(windows::focus(explorer.0.hwnd))));
        let there = title(explorer.0.hwnd);
        let r = go(what, &explorer.1, &|_| Some(Act::Key("enter".into())));
        let now = title(explorer.0.hwnd);
        say(&format!("    Explorer shows {now:?}"));
        (r, now != there)
    };
    let opened = opens("Explorer, Return");
    go("Explorer, Sort", &explorer.1, &named("", "Sort"));
    go("Explorer, by name", &explorer.1, &named("AXMenuItem", "Name"));
    go("Explorer, View", &explorer.1, &named("", "View"));
    go("Explorer, Large icons", &explorer.1, &named("", "Large icons"));
    go("Explorer, an icon", &explorer.1, &named("AXRow", "beta"));
    go("Explorer, the same icon again", &explorer.1, &named("AXRow", "beta"));
    let stayed = stayed && title(explorer.0.hwnd) == here;
    go("Explorer, a folder", &explorer.1, &named("AXRow", "alpha"));
    say(&format!("    Return there is judged by {:?}", d.target(&explorer.1, &Act::Key("enter".into())).map(|t| (t.control, t.under.len()))));
    let opened = [opened, opens("Explorer, Return again")];

    close(&explorer.0);
    const EDGE: &str = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
    let edge_with = |profile: &std::path::Path| ["--no-first-run".into(), "--no-default-browser-check".into(), format!("--user-data-dir={}", profile.display()), format!("file:///{page}")];
    let page_of = |w: &Win| w.class == "Chrome_WidgetWin_1" && w.title.contains("ready");
    // the script of the page must run, or nothing that a press should show can change: Edge has been seen to leave it unstarted
    let clock = |h: isize| wait(30, || tree(h).lines().into_values().flatten().any(|l| l.starts_with("AXStaticText") && l.contains(':')).then_some(()));
    let mut browser = open(EDGE, &edge_with(&edge), &page_of);
    if clock(browser.0.hwnd).is_none() {
        say("    the script of the page did not run in Edge within 30 s, so Edge is started again");
        close(&browser.0);
        browser = open(EDGE, &edge_with(&edge.with_extension("again")), &page_of);
        assert!(clock(browser.0.hwnd).is_some(), "the script of the page does not run in Edge");
    }
    let edges: Vec<_> = windows::list().into_iter().filter(|w| w.pid == browser.1.pid && !w.tool).map(|w| (w.on_screen(), format!("{:#x}", w.hwnd), w.class, w.title)).collect();
    say(&format!("    Edge is {:#x}, its windows {edges:?}", browser.0.hwnd));
    let count = go("Edge, Count", &browser.1, &named("AXButton", "Count"));
    go("Edge, Nothing", &browser.1, &named("AXButton", "Nothing"));
    let field = go("Edge, set text", &browser.1, &|s| s.controls.iter().find(|c| c.name == "Report name").map(|c| Act::SetText(c.id.clone(), "Zoë".into())));
    // nobody sees it at all
    place(browser.0.hwnd, PLACE);
    place(user.window, OVER);
    raise(user.window);
    let covered = go("Edge covered, Count", &browser.1, &named("AXButton", "Count"));
    let nothing = go("Edge covered, Nothing", &browser.1, &named("AXButton", "Nothing"));
    let hidden = go("Edge covered, set text", &browser.1, &|s| s.controls.iter().find(|c| c.name == "Report name").map(|c| Act::SetText(c.id.clone(), "Zoë 2".into())));
    place(browser.0.hwnd, [0, 0, 1000, 700]);
    raise(browser.0.hwnd);
    go("Edge, Settings and more", &browser.1, &named("", "Settings and more"));
    go("Edge, Settings and more again", &browser.1, &named("", "Settings and more"));
    go("Edge, scroll", &browser.1, &|_| Some(Act::Scroll(None, crate::desk::driver::Dir::Down, 1)));
    place(browser.0.hwnd, PLACE);
    raise(user.window);
    let (me, app, was) = (WinDriver(d.0.clone()), browser.1.clone(), title(browser.0.hwnd));
    let read = apart(WHOLE, move || me.0.enter(&app, true).and_then(|e| me.0.read(&app, &e, true)).map(|r| crate::desk::look::covered(r.win.frame, &screens(), &above(&r.all, r.win.hwnd)))).unwrap();
    sleep(Duration::from_millis(500));
    say(&format!("    a covered page that is asked to show itself ({read:?}): {was:?}, then {:?}", title(browser.0.hwnd)));
    place(browser.0.hwnd, [0, 0, 1000, 700]);
    raise(browser.0.hwnd);
    go("Edge, a letter", &browser.1, &|_| Some(Act::Type("x".into())));

    close(&browser.0);
    let editor = open(&std::env::var("DESK_CODE").unwrap(), &[format!("--user-data-dir={}", code.display()), format!("--extensions-dir={}", code.join("ext").display()), "--disable-workspace-trust".into(), "--skip-welcome".into(), "--skip-release-notes".into(), "--disable-gpu-sandbox".into()],
                      &|w| w.class == "Chrome_WidgetWin_1" && w.title.contains("Visual Studio Code"));
    wait(60, || d.see(&editor.1).ok().filter(|s| s.controls.len() > 10));
    go("Code, File", &editor.1, &named("", "File"));
    go("Code, File again", &editor.1, &named("", "File"));
    go("Code, More", &editor.1, &named("", "More"));
    go("Code, More again", &editor.1, &named("", "More"));
    go("Code, Search", &editor.1, &named("", "Search"));
    go("Code, Explorer", &editor.1, &named("", "Explorer"));

    for mut c in children {
        let _ = c.kill();
    }
    assert!(stayed, "two presses on an item opened it");
    assert!(opened.iter().all(|o| matches!(o, (Some(Err(Fail::NeedsMouse(_))), false))), "Return in Explorer: {opened:?}");
    assert_eq!((count, field), (Some(Ok(Outcome::Done)), Some(Ok(Outcome::Done))));
    assert_eq!((covered, hidden), (Some(Ok(Outcome::Done)), Some(Ok(Outcome::Done))));
    assert_ne!(nothing, Some(Ok(Outcome::Done)), "what the press before it did");
    assert!(bad.borrow().is_empty(), "the user noticed {:?}", bad.borrow());
}
