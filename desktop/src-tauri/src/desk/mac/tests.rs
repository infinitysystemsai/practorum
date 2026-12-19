use std::time::{Duration, Instant};

use super::*;

const SCREEN: [Frame; 1] = [[0.0, 0.0, 1000.0, 800.0]];

#[test]
fn a_window_is_covered_only_when_no_part_on_a_screen_is_left() {
    let win = [100.0, 100.0, 400.0, 300.0];
    let c = |above: &[Frame]| covered(win, &SCREEN, above);
    assert!(!c(&[]));
    assert!(c(&[win]));
    assert!(c(&[[0.0, 0.0, 1000.0, 800.0]]));
    assert!(!c(&[[100.0, 100.0, 399.0, 300.0]]), "one point of it shows");
    assert!(c(&[[100.0, 100.0, 200.0, 300.0], [300.0, 50.0, 300.0, 400.0]]), "two windows together");
    assert!(!c(&[[100.0, 100.0, 200.0, 300.0], [301.0, 50.0, 300.0, 400.0]]), "a gap between two windows");
    assert!(!c(&[[200.0, 150.0, 100.0, 100.0]]), "a hole in the middle leaves a frame");
    assert!(!c(&[[600.0, 100.0, 200.0, 300.0]]), "beside it");
    // the part off every screen does not show
    let half = [900.0, 100.0, 400.0, 300.0];
    assert!(covered(half, &SCREEN, &[[900.0, 0.0, 100.0, 800.0]]));
    assert!(!covered(half, &[SCREEN[0], [1000.0, 0.0, 1000.0, 800.0]], &[[900.0, 0.0, 100.0, 800.0]]));
}

#[test]
fn which_flag_wakes_which_app() {
    assert_eq!(wake_flag("com.tinyspeck.slackmacgap", true), Some("AXManualAccessibility"));
    for id in ["com.google.Chrome", "com.google.Chrome.canary", "com.brave.Browser", "com.microsoft.edgemac", "com.vivaldi.Vivaldi",
               "com.operasoftware.Opera", "company.thebrowser.Browser", "org.chromium.Chromium"] {
        assert_eq!(wake_flag(id, false), Some("AXEnhancedUserInterface"), "{id}");
    }
    for id in ["com.apple.Safari", "com.apple.TextEdit", "org.mozilla.firefox", "com.google.drivefs", ""] {
        assert_eq!(wake_flag(id, false), None, "{id}");
    }
}

#[test]
fn an_identifier_is_read_as_words() {
    for (id, want) in [("sendButton", "send button"), ("send_button", "send button"), ("btn-delete-all", "btn delete all"),
                       ("SendButton", "send button"), ("URLField", "url field"), ("payNOW", "pay now"), ("toolbar.share", "toolbar share"),
                       ("send2Button", "send 2 button"), ("обришиСве", "обриши све")] {
        assert_eq!(words(id), want, "{id}");
    }
    // made by the system or a number: says nothing, so the control stays without a name
    for id in ["_NS:87", "42", "", "--", "a1", ":r1:"] {
        assert_eq!(words(id), "", "{id}");
    }
}

#[test]
fn the_name_is_the_first_thing_that_says_something() {
    let n = |t, d, l, r, v, p, i| name_of(t, d, l, r, v, p, i);
    assert_eq!(n("Send", "d", "l", "AXButton", "v", "p", "i"), "Send");
    assert_eq!(n(" ", "Send mail", "l", "AXButton", "v", "p", "i"), "Send mail");
    assert_eq!(n("", "", "Name:", "AXTextField", "secret text", "p", "i"), "Name:");
    assert_eq!(n("", "", "", "AXButton", "Large", "p", "i"), "Large");
    assert_eq!(n("", "", "", "AXLink", "Docs", "p", "i"), "Docs");
    assert_eq!(n("", "", "", "AXStaticText", "Hello", "", ""), "Hello");
    assert_eq!(n("", "", "", "AXTextField", "what the user typed", "Search", "i"), "Search");
    assert_eq!(n("", "", "", "AXTextArea", "what the user typed", "", ""), "", "never the text of a field");
    assert_eq!(n("", "", "", "AXButton", "", "", "sendButton"), "send button");
    assert_eq!(n("", "", "", "AXButton", "", "", "_NS:9"), "");
    // a sign is not a name while something else has letters
    assert_eq!(n("✕", "Delete", "", "AXButton", "", "", ""), "Delete");
    assert_eq!(n("✕", "", "", "AXButton", "", "", ""), "✕");
    // a web page's code name in a title or label
    assert_eq!(n("", "sendButton", "", "AXButton", "", "", ""), "send button");
    assert_eq!(n("iPhone", "", "", "AXButton", "", "", ""), "iPhone");
    assert_eq!(n("GitHub", "", "", "AXButton", "", "", ""), "GitHub");
}

#[test]
fn done_needs_a_change_that_was_read() {
    assert_eq!(outcome(Some(true), false), Outcome::Done);
    assert_eq!(outcome(Some(true), true), Outcome::Done);
    assert_eq!(outcome(Some(false), false), Outcome::NoVisibleChange);
    assert_eq!(outcome(Some(false), true), Outcome::NotKnown, "a covered web window reports old text");
    assert_eq!(outcome(None, false), Outcome::NotKnown);
    assert_eq!(outcome(None, true), Outcome::NotKnown);
}

#[test]
fn a_tree_cut_short_is_compared_only_as_far_as_both_go() {
    let v = |t: &str| t.chars().map(String::from).collect::<Vec<_>>();
    let d = |a: &str, ap, b: &str, bp| differs((&v(a), ap), (&v(b), bp));
    assert_eq!(d("abc", false, "abc", false), Some(false));
    assert_eq!(d("abc", false, "abd", false), Some(true));
    assert_eq!(d("abc", false, "abcd", false), Some(true));
    assert_eq!(d("abc", true, "abcd", false), None, "the rest was not read");
    assert_eq!(d("abc", false, "ab", true), None);
    assert_eq!(d("abc", true, "axc", true), Some(true));
    assert_eq!(d("", true, "", true), None);
}

#[test]
fn a_restarted_or_ended_process_is_not_the_same() {
    assert!(same_process(5, Some(5)));
    assert!(!same_process(5, Some(6)), "the pid belongs to another start");
    assert!(!same_process(5, None));
    assert!(!same_process(0, None), "an app that does not run");
}

#[test]
fn typed_text_is_split_where_a_reader_sees_one_character() {
    assert_eq!(clusters("aé👩‍💻🇷🇸\n"), ["a", "é", "👩‍💻", "🇷🇸", "\n"]);
    assert_eq!(clusters("e\u{301}x"), ["e\u{301}", "x"]);
    assert!(clusters("").is_empty());
}

#[test]
fn a_shortcut_letter_has_its_place_on_a_us_keyboard() {
    let codes = [0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6];
    for (c, code) in ('a'..='z').zip(codes) {
        assert_eq!(us_key(&c.to_string()), Some(code), "{c}");
    }
    for k in ["1", "enter", "с", "", "as"] {
        assert_eq!(us_key(k), None, "{k}");
    }
}

#[test]
fn a_program_that_hangs_is_killed() {
    let t = Instant::now();
    assert!(run("/bin/sleep", &["30"], Duration::from_millis(200)).is_err());
    assert!(t.elapsed() < Duration::from_secs(3));
    assert!(run("/usr/bin/true", &[], Duration::from_secs(5)).is_ok());
    assert!(run("/usr/bin/false", &[], Duration::from_secs(5)).is_err());
    assert!(run("/no/such/program", &[], Duration::from_secs(5)).is_err());
}

// ---------- live: PRACTORUM_LIVE_MAC=1, or =front for the real pointer too ----------
// Builds its own app from tests-live/desk-app.swift, uses nothing but that app, and leaves nothing running or on disk.

const SECRET: &str = "open-sesame-42";

struct TestApp {
    dir: PathBuf,
    id: String,
}

impl TestApp {
    fn build() -> TestApp {
        let id = format!("test.desk.p{}", std::process::id());
        // not in the temp folder: macOS does not list an app there as installed, so Act::Open could not start it
        let app = TestApp { dir: PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).join(&id), id };
        let bin = app.bundle().join("Contents/MacOS");
        std::fs::create_dir_all(&bin).unwrap();
        let plist = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
            <key>CFBundleIdentifier</key><string>{}</string><key>CFBundleName</key><string>{}</string>\
            <key>CFBundleExecutable</key><string>desk-app</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>",
            app.id, app.name());
        std::fs::write(app.bundle().join("Contents/Info.plist"), plist).unwrap();
        let src = concat!(env!("CARGO_MANIFEST_DIR"), "/tests-live/desk-app.swift");
        let out = Command::new("/usr/bin/swiftc").arg("-module-cache-path").arg(app.dir.join("cache"))
            .arg(src).arg("-o").arg(bin.join("desk-app")).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        app
    }
    fn name(&self) -> String {
        format!("Desk Test {}", std::process::id())
    }
    fn bundle(&self) -> PathBuf {
        self.dir.join(format!("{}.app", self.name()))
    }
    /// One more copy, behind the app in front.
    fn launch(&self) -> AppId {
        let old: Vec<i32> = copies(&self.id).iter().map(|a| a.pid).collect();
        run("/usr/bin/open", &["-g", "-n", self.bundle().to_str().unwrap()], PROGRAM).unwrap();
        let fresh = || copies(&self.id).into_iter().find(|a| !old.contains(&a.pid));
        assert!(wait(PROGRAM, || fresh().is_some()));
        let app = fresh().unwrap();
        shown(&app);
        app
    }
    fn quit(&self) {
        for a in copies(&self.id) {
            unsafe { libc::kill(a.pid, libc::SIGKILL) };
        }
        wait(PROGRAM, || copies(&self.id).is_empty());
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        self.quit();
        let lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
        let _ = run(lsregister, &["-u", self.bundle().to_str().unwrap()], PROGRAM);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn shown(app: &AppId) {
    assert!(wait(PROGRAM, || ax::windows().iter().any(|w| w.pid == app.pid && w.layer == 0)), "its window shows");
    sleep(Duration::from_millis(300));
}

fn live(value: &str) -> bool {
    std::env::var("PRACTORUM_LIVE_MAC").is_ok_and(|v| v == value)
}

fn pick<'a>(s: &'a Seen, name: &str) -> &'a Control {
    s.controls.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no {name:?} in {:#?}", s.controls))
}

/// Ask for the target, then act on it, as the caller does.
fn go(d: &MacDriver, app: &AppId, act: &Act) -> Result<Outcome, Fail> {
    let t = d.target(app, act)?;
    d.act(app, act, &t, false)
}

/// The label, read the plain way: it shows what happened.
fn label(app: &AppId) -> String {
    let w = Ax::app(app.pid).unwrap().els("AXWindows").remove(0);
    w.els("AXChildren").iter().find(|e| e.text("AXRole").as_deref() == Some("AXStaticText")).and_then(|e| e.text("AXValue")).unwrap()
}

#[test]
fn live_acts_in_an_app_that_is_not_in_front() {
    if !live("1") {
        return;
    }
    let d = MacDriver::new();
    assert!(!d.locked(), "unlock the screen first");
    let t = TestApp::build();
    let front = d.front().expect("an app in front");
    let app = t.launch();
    let clock = Instant::now();
    assert_eq!(d.resolve(&t.name()), Some(app.clone()));
    println!("the app was found by its name in {:?}", clock.elapsed());
    assert_eq!(d.resolve(&t.id.to_uppercase()), Some(app.clone()));
    assert_eq!(d.idle_in(&app), None);

    // look
    let s = d.see(&app).unwrap();
    assert!(s.jpeg.starts_with(&[0xff, 0xd8]) && s.jpeg.len() > 2000);
    s.controls.iter().for_each(|c| println!("{c:?}"));
    let secure: Vec<_> = s.controls.iter().filter(|c| c.secure).collect();
    assert_eq!(secure.len(), 1);
    assert_eq!(secure[0].name, "Password");
    let (count, icon, field, area, password) = (pick(&s, "Count"), pick(&s, "send button"), pick(&s, "Report name"), pick(&s, "Notes"), secure[0]);
    assert!(count.can_press && icon.can_press && !area.can_press);

    // act: each is read back, with another app in front and the pointer where it was
    let (acts, still) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let done = |act: Act, want: &str| {
        let pointer = ax::pointer();
        let r = go(&d, &app, &act);
        acts.set(acts.get() + 1);
        still.set(still.get() + i32::from(ax::pointer() == pointer));
        println!("{:.80} -> {r:?}, label {:?}", format!("{act:?}"), label(&app));
        assert_eq!(r, Ok(Outcome::Done), "{act:?}");
        if want == "a sheet" {
            // Now and then AppKit brings an app forward when its own button opens a sheet. No driver can stop that; the
            // caller puts the old app back, so try that here.
            if d.front().as_ref() != Some(&front) {
                println!("the app came forward by itself and is put back");
                d.activate(&front).unwrap();
            }
            return;
        }
        assert_eq!(d.front().as_ref(), Some(&front), "{act:?}: the app in front is the same");
        assert!(label(&app).contains(want), "{act:?}: {}", label(&app));
    };
    done(Act::Press(count.id.clone()), "Pressed 1");
    let middle = |c: &Control| Act::Click(c.frame[0] + c.frame[2] / 2.0, c.frame[1] + c.frame[3] / 2.0);
    done(middle(count), "Pressed 2");
    done(Act::Press(pick(&s, "Ready").id.clone()), "Ready true");
    done(Act::SetText(field.id.clone(), "Report 12 žćš".into()), "");
    done(Act::SetText(area.id.clone(), "first".into()), "Notes has 5");
    done(Act::SetText(area.id.clone(), "second".into()), "Notes has 6");
    done(Act::Type(" aé👩‍💻\nb".into()), "Notes has");
    let typed = d.target(&app, &Act::Type("x".into())).unwrap().control.unwrap();
    assert_eq!((typed.id.as_str(), typed.name.as_str()), (area.id.as_str(), "Notes"), "typing goes to the text area");
    let text = || Ax::app(app.pid).unwrap().el("AXFocusedUIElement").unwrap().text("AXValue").unwrap();
    assert!(text().ends_with(" aé👩‍💻\nb"), "{:?}", text());
    done(Act::Key("left".into()), "");
    done(Act::Key("backspace".into()), "");
    done(Act::Key("shift+x".into()), "");
    assert!(text().ends_with("👩‍💻Xb"), "{:?}", text());
    done(Act::SetText(area.id.clone(), "line\n".repeat(60)), "Notes has 300");
    done(Act::Scroll(Some(area.id.clone()), Dir::Up, 2), "");
    done(Act::Scroll(None, Dir::Down, 1), "");

    // refused, and nothing happened
    let before = label(&app);
    let mouse = |act: Act, front| matches!(d.target(&app, &act).and_then(|t| d.act(&app, &act, &t, front)), Err(Fail::NeedsMouse(_)));
    assert!(mouse(Act::Key("cmd+a".into()), false));
    assert!(mouse(Act::Key("ctrl+a".into()), false));
    assert!(mouse(Act::Click(200.0, s.controls[0].frame[1].max(390.0)), false), "the pad has no press action");
    assert!(mouse(Act::Press(area.id.clone()), false));
    assert!(matches!(go(&d, &app, &Act::SetText(count.id.clone(), "x".into())), Err(Fail::Other(_))));
    assert_eq!(label(&app), before);

    // the password field: known as secure, what is in it never shows, and nothing claims to have read it
    let t1 = d.target(&app, &Act::SetText(password.id.clone(), "x".into())).unwrap();
    assert!(t1.control.as_ref().unwrap().secure);
    let r = d.act(&app, &Act::SetText(password.id.clone(), format!("{SECRET}-2")), &t1, false);
    assert_eq!(r, Ok(Outcome::NotKnown));
    let typing = d.target(&app, &Act::Type("x".into())).unwrap();
    assert!(typing.control.as_ref().unwrap().secure, "the focus is in it now");
    assert_eq!(d.act(&app, &Act::Type("q".into()), &typing, false), Ok(Outcome::NotKnown));
    let again = d.see(&app).unwrap();
    for c in again.controls.iter().chain(&s.controls).chain(t1.control.iter()).chain(typing.control.iter()) {
        assert!(!c.name.contains("sesame") && !c.name.contains('•'), "{c:?}");
    }

    // an id from an older look
    assert_eq!(d.target(&app, &Act::Press(count.id.clone())), Err(Fail::LookAgain));
    assert_eq!(d.target(&app, &Act::Press("nonsense".into())), Err(Fail::LookAgain));

    // a dialog opens between the question and the act: nothing is done
    let count = pick(&again, "Count").id.clone();
    let press = Act::Press(count);
    let old = d.target(&app, &press).unwrap();
    assert_eq!(old.dialog, "");
    done(Act::Press(pick(&again, "Delete").id.clone()), "a sheet");
    assert_eq!(d.act(&app, &press, &old, false), Err(Fail::LookAgain));
    let s = d.see(&app).unwrap();
    let delete: Vec<_> = s.controls.iter().filter(|c| c.name == "Delete").collect();
    assert_eq!(delete.len(), 2, "the window's and the sheet's");
    let sheet = delete.iter().max_by(|a, b| a.frame[1].total_cmp(&b.frame[1])).unwrap();
    let target = d.target(&app, &Act::Press(sheet.id.clone())).unwrap();
    println!("{target:?}");
    assert_eq!(target.control.as_ref().unwrap().name, "Delete");
    assert_eq!(target.dialog, "Delete Report 12? This cannot be undone.");
    assert_eq!(d.target(&app, &press_of(&s, "Count")).unwrap().dialog, target.dialog, "open in the window");
    assert_eq!(d.target(&app, &middle(sheet)).unwrap(), target, "the same control by its place");
    let enter = d.target(&app, &Act::Key("enter".into())).unwrap();
    assert!(enter.dialog.ends_with("undone. Delete"), "what Return would press: {enter:?}");
    done(Act::Press(pick(&s, "Cancel").id.clone()), "Kept");

    // a second copy covers the first; the first hangs; the second still answers
    let other = t.launch();
    assert!(d.see(&app).unwrap().covered, "both open at the same place");
    let s = d.see(&app).unwrap();
    let press = press_of(&s, "Count");
    let old = d.target(&app, &press).unwrap();
    unsafe { libc::kill(app.pid, libc::SIGSTOP) };
    std::thread::scope(|x| {
        let hung = x.spawn(|| { let t = Instant::now(); (d.see(&app), t.elapsed()) });
        sleep(Duration::from_millis(100));
        let t = Instant::now();
        let seen = d.see(&other).unwrap();
        println!("the other copy answered in {:?}", t.elapsed());
        assert!(!hung.is_finished(), "answered while the first still hangs");
        assert!(!seen.covered);
        let (r, took) = hung.join().unwrap();
        println!("the hanging copy: {:?} after {took:?}", r.as_ref().err());
        assert!(matches!(r, Err(Fail::Other(_))) && took < Duration::from_secs(3));
    });
    let t2 = Instant::now();
    let r = d.act(&app, &press, &old, false);
    println!("a press in the hanging copy: {r:?} after {:?}", t2.elapsed());
    assert!(r.is_err() && t2.elapsed() < Duration::from_secs(3));
    unsafe { libc::kill(app.pid, libc::SIGCONT) };

    // a restarted app is another process
    t.quit();
    assert_eq!(d.see(&app), Err(Fail::LookAgain));
    assert_eq!(d.target(&app, &press_of(&s, "Count")), Err(Fail::LookAgain));
    let off = d.resolve(&t.id).expect("installed");
    assert_eq!((off.pid, off.started), (0, 0));
    assert!(matches!(d.see(&off), Err(Fail::Other(_))));
    assert_eq!(go(&d, &off, &Act::Open), Ok(Outcome::Done));
    let app = d.resolve(&t.id).unwrap();
    shown(&app);
    assert!(app.pid > 0 && app.started > 0);
    assert_eq!(d.target(&app, &press_of(&s, "Count")), Err(Fail::LookAgain), "an id of the old process");
    assert!(d.see(&app).is_ok());

    // Stop while it types
    d.see(&app).unwrap();
    std::thread::scope(|x| {
        let typing = x.spawn(|| go(&d, &app, &Act::Type("x".repeat(2000))));
        sleep(Duration::from_millis(1500));
        let t = Instant::now();
        d.release(&app);
        assert_eq!(typing.join().unwrap(), Err(Fail::Other("stopped".into())));
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    });

    assert_eq!(d.front().as_ref(), Some(&front), "the app in front is the same");
    println!("the pointer was still during {} of {} acts", still.get(), acts.get());
    assert_eq!(ax::POINTER_USED.load(Relaxed), 0, "nothing here may move the pointer");
    // the user or another program may move it meanwhile, with nothing to tell that apart by; an act would do it every time
    assert!(still.get() * 3 >= acts.get(), "the pointer moved during most acts; run it again when nobody uses the mouse");
}

fn press_of(s: &Seen, name: &str) -> Act {
    Act::Press(pick(s, name).id.clone())
}

#[test]
fn live_front_mode_uses_the_real_pointer_and_puts_it_back() {
    if !live("front") {
        return;
    }
    let d = MacDriver::new();
    assert!(!d.locked(), "unlock the screen first");
    let t = TestApp::build();
    let (front, pointer) = (d.front().expect("an app in front"), ax::pointer());
    let app = t.launch();
    let s = d.see(&app).unwrap();
    let act = |a: Act| { let t = d.target(&app, &a).unwrap(); let r = d.act(&app, &a, &t, true); println!("{a:?} -> {r:?}, {}", label(&app)); r };
    assert_eq!(act(Act::Click(200.0, 390.0)), Ok(Outcome::Done));
    assert_eq!(label(&app), "Pad clicked");
    assert_eq!(act(press_of(&s, "Count")), Ok(Outcome::Done));
    assert_eq!(label(&app), "Pressed 1");
    let area = pick(&s, "Notes").id.clone();
    assert_eq!(act(Act::SetText(area.clone(), "line\n".repeat(60))), Ok(Outcome::Done));
    assert_eq!(act(Act::Scroll(Some(area), Dir::Up, 3)), Ok(Outcome::Done));
    assert_eq!(act(Act::Key("cmd+a".into())), Ok(Outcome::Done));
    assert_eq!(act(Act::Type("new".into())), Ok(Outcome::Done));
    assert_eq!(label(&app), "Notes has 3");
    assert_eq!(ax::pointer(), pointer, "the pointer is back");
    drop(t);
    d.activate(&front).unwrap();
}
