// The windows the user shares on Wayland, over a scripted desktop.

use super::*;
use crate::desk::linux::wayland::{Desktop, No, Shared, Shot, Windows};

type Answer = Result<(Shot, Option<String>), No>;

#[derive(Default)]
struct Picker {
    /// What each question is answered with, the first one first.
    says: Vec<Answer>,
    /// The token of each question.
    asked: Vec<Option<String>>,
    /// Happens while the picker is open.
    meanwhile: Option<Box<dyn FnOnce() + Send>>,
    /// Happens while the first picture is fetched.
    looking: Option<Box<dyn FnOnce() + Send>>,
    /// How large each picture was that was made, how many pixels a point of it is, and its first pixel.
    made: Vec<([i32; 2], f64, [u8; 3])>,
    shared: Vec<Arc<One>>,
}

struct One {
    shot: Mutex<Shot>,
    over: AtomicBool,
    looks: AtomicU64,
    looking: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// What is shared stops when this is dropped.
struct Held(Arc<One>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.over.store(true, Relaxed);
    }
}

impl Shared for Held {
    fn there(&self) -> bool {
        !self.0.over.load(Relaxed)
    }
    fn shot(&self, clock: &Clock) -> Result<Shot, String> {
        self.0.looks.fetch_add(1, Relaxed);
        assert!(clock.left() > Duration::ZERO);
        let f = lock(&self.0.looking).take();
        if let Some(f) = f { f() }
        let s = lock(&self.0.shot);
        Ok(Shot { size: s.size, rgba: s.rgba.clone() })
    }
}

struct FakeDesktop(Mutex<Picker>);

impl Desktop for FakeDesktop {
    fn choose(&self, token: Option<&str>, over: &AtomicBool) -> Result<(Arc<dyn Shared>, Option<String>), No> {
        let (answer, f) = {
            let mut p = lock(&self.0);
            p.asked.push(token.map(String::from));
            (p.says.remove(0), p.meanwhile.take())
        };
        if let Some(f) = f { f() }
        assert!(answer.is_ok() || !over.load(Relaxed));
        let (shot, next) = answer?;
        let looking = Mutex::new(lock(&self.0).looking.take());
        let one = Arc::new(One { looking, shot: Mutex::new(shot), over: AtomicBool::new(false), looks: AtomicU64::new(0) });
        lock(&self.0).shared.push(one.clone());
        Ok((Arc::new(Held(one)), next))
    }
    fn jpeg(&self, rgb: Vec<u8>, size: [i32; 2], scale: f64) -> Option<(Vec<u8>, f64)> {
        assert_eq!(rgb.len() as i32, size[0] * size[1] * 3);
        lock(&self.0).made.push((size, scale, [rgb[0], rgb[1], rgb[2]]));
        Some((vec![7], scale))
    }
}

/// A picture as large as a screen, with a window of this size at 14,12 and its shadow around it.
fn shot(w: usize, h: usize) -> Shot {
    let size = [900, 900];
    let mut rgba = [1, 1, 1, 90].repeat(size[0] * size[1]);
    for y in 12..12 + h {
        for x in 14..14 + w {
            rgba[(y * size[0] + x) * 4..][..4].copy_from_slice(&[200, 30, 10, 255]);
        }
    }
    Shot { size, rgba }
}

fn yes(w: usize, h: usize, token: &str) -> Answer {
    Ok((shot(w, h), Some(token.into())))
}

struct Place {
    bus: Arc<Fake>,
    d: LinuxDriver,
    app: AppId,
    desktop: Arc<FakeDesktop>,
    file: std::path::PathBuf,
}

fn place(name: &str, says: Vec<Answer>) -> Place {
    let (bus, _, app) = desk();
    bus.st().kit = Some(Kit::Gtk4);   // the one that says the size of what is seen
    let file = std::env::temp_dir().join(format!("practorum-shared-{name}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let desktop = Arc::new(FakeDesktop(Mutex::new(Picker { says, ..Picker::default() })));
    let mut d = LinuxDriver::new(System::Wayland, bus.clone(), None, None);
    d.windows = Some(Windows::new(desktop.clone(), file.clone()));
    Place { bus, d, app, desktop, file }
}

impl Place {
    fn choose(&self) -> Result<Vec<u8>, String> {
        self.d.choose_window("c1", "Notes", 1.0)
    }
    fn why(&self) -> String {
        self.d.see_in("c1", &self.app).unwrap().no_picture.unwrap_or_default()
    }
    fn tokens(&self) -> String {
        std::fs::read_to_string(&self.file).unwrap_or_default().split_whitespace().collect()
    }
    fn asked(&self) -> Vec<Option<String>> {
        lock(&self.desktop.0).asked.clone()
    }
}

fn ended(one: &One) -> bool {
    let t = Instant::now();
    while !one.over.load(Relaxed) && t.elapsed() < Duration::from_secs(5) {
        sleep(Duration::from_millis(5));
    }
    one.over.load(Relaxed)
}

#[test]
fn an_app_has_a_picture_only_once_the_user_shares_its_window() {
    let p = place("picture", vec![yes(400, 400, "t1")]);
    assert_eq!(p.d.shares("c1", "notes"), Some(false));
    let seen = p.d.see_in("c1", &p.app).unwrap();
    assert!(seen.jpeg.is_empty() && seen.controls.len() == 6, "the controls are there without it");
    assert!(seen.no_picture.unwrap().contains("“Choose its window”"));
    assert!(p.asked().is_empty(), "an agent never opens the picker");

    assert_eq!(p.choose(), Ok(vec![7]));
    assert_eq!((p.asked(), p.d.shares("c1", "notes")), (vec![None], Some(true)));
    let seen = p.d.see_in("c1", &p.app).unwrap();
    assert_eq!((seen.no_picture, seen.jpeg, seen.covered), (None, vec![7], false));
    // the window without its shadow, and a control where the app says it is
    assert_eq!(lock(&p.desktop.0).made, vec![([400, 400], 1.0, [200, 30, 10]); 2]);
    assert_eq!(seen.controls[0].frame, [10.0, 10.0, 80.0, 20.0]);
    assert_eq!(lock(&p.desktop.0).shared[0].looks.load(Relaxed), 2, "looked at only for a look");
    let t = p.d.target(&p.app, &Act::Click(20.0, 20.0)).unwrap();
    assert_eq!(t.control.unwrap().name, "Count");

    // made larger since then
    p.bus.st().el("/win").place = (Some([0, 0, 500, 400]), Some([0, 0, 500, 400]));
    assert!(p.why().contains("not as large"), "{}", p.why());
    *lock(&lock(&p.desktop.0).shared[0].shot) = shot(500, 400);
    assert_eq!(p.why(), "");
    // another window of the app is in front of it
    p.bus.st().add("/app", "/ask", said("dialog", "Sure?", ON | state::MODAL, [0, 0, 500, 400], &[], &[]));
    assert!(p.why().contains("another window of the app"), "{}", p.why());
    p.bus.st().el("/app").kids.pop();
    // the user ends it in the desktop
    lock(&p.desktop.0).shared[0].over.store(true, Relaxed);
    assert_eq!(p.d.shares("c1", "notes"), Some(false));
    assert!(p.why().contains("chooses the window first"), "{}", p.why());
}

#[test]
fn a_window_counts_only_when_it_is_as_large_as_one_of_the_app() {
    for (w, h, most, fits) in [(400, 400, 1.0, true), (402, 398, 1.0, true), (404, 400, 1.0, false), (300, 400, 1.0, false), (800, 800, 1.0, false),
                               (800, 800, 2.0, true), (600, 600, 2.0, true), (800, 600, 2.0, false), (800, 800, 1.5, false), (200, 200, 2.0, false)] {
        let p = place("size", vec![yes(w, h, "t1")]);
        let r = p.d.choose_window("c1", "notes", most);
        if fits {
            assert_eq!(r, Ok(vec![7]), "{w}x{h}");
        } else {
            assert!(r.unwrap_err().contains("not as large"), "{w}x{h}");
            assert!(ended(&lock(&p.desktop.0).shared[0]), "and it is not shared any more");
            assert_eq!(p.d.shares("c1", "notes"), Some(false));
        }
    }
    // nothing but shadow
    let p = place("empty", vec![Ok((shot(0, 0), None))]);
    assert!(p.choose().unwrap_err().contains("shows nothing"));
}

#[test]
fn on_a_sharp_monitor_a_control_is_where_the_app_says() {
    let p = place("sharp", vec![yes(800, 800, "t1")]);
    p.d.choose_window("c1", "notes", 2.0).unwrap();
    let seen = p.d.see_in("c1", &p.app).unwrap();
    assert_eq!((seen.scale, seen.controls[0].frame), (2.0, [10.0, 10.0, 80.0, 20.0]));
}

#[test]
fn of_two_windows_the_one_the_user_chose_is_the_one_that_is_read() {
    let two = |p: &Place, size: [i32; 2]| {
        let mut w = p.bus.st();
        w.add("/app", "/second", said("frame", "More notes", ON, [0, 0, size[0], size[1]], &[], &[]));
        w.add("/second", "/more", button("More", [10, 10, 80, 20]));
    };
    let p = place("two", vec![yes(300, 200, "t1")]);
    two(&p, [300, 200]);
    assert_eq!(p.d.see_in("c1", &p.app).unwrap().controls[0].name, "Count");
    p.choose().unwrap();
    let seen = p.d.see_in("c1", &p.app).unwrap();
    assert_eq!((seen.controls[0].name.as_str(), seen.no_picture), ("More", None));
    // two that look the same: nobody knows which one it is
    let p = place("same", vec![yes(400, 400, "t1")]);
    two(&p, [400, 400]);
    assert!(p.choose().unwrap_err().contains("several windows of this size"));
    assert_eq!(p.d.shares("c1", "notes"), Some(false));
}

#[test]
fn a_token_opens_no_picker_and_is_replaced_each_time() {
    let p = place("token", vec![yes(400, 400, "t1"), yes(400, 400, "t2"), yes(400, 400, "t3"), yes(300, 300, "t4"), yes(400, 400, "t5"), Ok((shot(400, 400), None)), Err(No::Closed)]);
    let t = |s: &str| Some(s.to_string());
    p.choose().unwrap();
    assert_eq!(p.tokens(), r#"{"c1":{"notes":"t1"}}"#);
    p.d.stop_sharing(Some("c1"));
    p.choose().unwrap();
    assert_eq!((p.asked(), p.tokens().as_str()), (vec![None, t("t1")], r#"{"c1":{"notes":"t2"}}"#));
    // who chooses again wants another one
    p.choose().unwrap();
    assert_eq!(p.asked()[2], None);
    assert!(ended(&lock(&p.desktop.0).shared[1]), "the one of before is not shared any more");
    // it gives a window that does not fit any more: the picker opens
    p.d.stop_sharing(None);
    p.choose().unwrap();
    assert_eq!((p.asked()[3..].to_vec(), p.tokens().as_str()), (vec![t("t3"), None], r#"{"c1":{"notes":"t5"}}"#));
    // a desktop that gives none
    p.d.stop_sharing(None);
    p.choose().unwrap();
    assert_eq!((p.asked()[5].clone(), p.tokens().as_str()), (t("t5"), "{}"));
    // closed by the user: nothing opens again
    p.d.stop_sharing(None);
    assert_eq!(p.choose(), Err("No window was chosen.".into()));
    assert_eq!(p.asked().len(), 7);
}

#[test]
fn only_a_window_that_was_accepted_leaves_a_token() {
    // a first choice that does not fit, and one that was stopped while it was looked at
    let p = place("small", vec![yes(300, 300, "t1")]);
    assert!(p.choose().is_err());
    assert!(!p.tokens().contains("notes"), "{}", p.tokens());
    let p = Arc::new(place("stopped", vec![yes(400, 400, "t1")]));
    let q = Arc::downgrade(&p);
    lock(&p.desktop.0).looking = Some(Box::new(move || q.upgrade().unwrap().d.stop_sharing(Some("c1"))));
    assert!(p.choose().unwrap_err().contains("stopped"));
    assert!(!p.tokens().contains("notes"), "{}", p.tokens());
    // the window of before does not fit any more, and the user closes the picker that opens then
    let p = place("closed", vec![yes(400, 400, "t1"), yes(300, 300, "t2"), Err(No::Closed), yes(400, 400, "t3")]);
    p.choose().unwrap();
    p.d.stop_sharing(None);
    assert!(p.choose().is_err());
    assert_eq!((p.asked(), p.tokens().as_str()), (vec![None, Some("t1".into()), None], "{}"));
    p.choose().unwrap();
    assert_eq!((p.asked()[3].clone(), p.tokens().as_str()), (None, r#"{"c1":{"notes":"t3"}}"#));
    // another window was wanted, and none was chosen
    lock(&p.desktop.0).says = vec![Err(No::Closed)];
    assert!(p.choose().is_err());
    assert_eq!((p.asked()[4].clone(), p.tokens().as_str()), (None, "{}"));
}

#[test]
fn the_tokens_are_for_this_user_only_and_a_broken_file_has_none() {
    let p = place("broken", vec![yes(400, 400, "t1")]);
    std::fs::write(&p.file, r#"{"notes": "t0"#).unwrap();
    p.choose().unwrap();
    assert_eq!((p.asked(), p.tokens().as_str()), (vec![None], r#"{"c1":{"notes":"t1"}}"#));
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&p.file).unwrap().permissions()) & 0o777, 0o600);
}

#[test]
fn what_is_shared_ends_with_its_chat() {
    let p = place("chats", vec![yes(400, 400, "t1"), Err("The picker of the desktop was not answered.".into())]);
    p.choose().unwrap();
    p.d.stop_sharing(Some("another"));
    assert_eq!(p.d.shares("c1", "notes"), Some(true));
    p.d.stop_sharing(Some("c1"));
    assert!(ended(&lock(&p.desktop.0).shared[0]));
    assert_eq!(p.d.shares("c1", "notes"), Some(false));
    assert!(p.why().contains("chooses the window first"));
    // and with the app
    let p = place("quit", vec![yes(400, 400, "t1")]);
    p.choose().unwrap();
    p.d.quit();
    assert!(ended(&lock(&p.desktop.0).shared[0]));
    // the process is another one
    let p = place("process", vec![yes(400, 400, "t1")]);
    p.choose().unwrap();
    p.bus.st().procs[1].started = 8;
    assert!(p.d.see_in("c1", &AppId { started: 8, ..p.app.clone() }).unwrap().no_picture.unwrap().contains("chooses the window first"));
}

#[test]
fn the_window_the_user_chose_belongs_to_one_chat() {
    let p = place("perchat", vec![yes(400, 400, "t1"), yes(400, 400, "t2"), yes(400, 400, "t3"), yes(400, 400, "t4")]);
    let w = || p.d.windows.as_ref().unwrap();
    let key = key_of(&p.app);
    p.d.choose_window("A", "notes", 1.0).unwrap();
    // another chat has no picture of what was shared for A, and its reading is not of that window
    assert_eq!((p.d.shares("A", "notes"), p.d.shares("B", "notes")), (Some(true), Some(false)));
    assert!(w().of("A", &key).is_some() && w().of("B", &key).is_none());
    let seen = p.d.see_in("B", &p.app).unwrap();
    assert!(seen.jpeg.is_empty() && seen.no_picture.unwrap().contains("“Choose its window”"));
    assert_eq!(p.d.see_in("A", &p.app).unwrap().jpeg, vec![7]);
    // B chooses its own: A keeps its window, and the tokens are kept apart
    p.d.choose_window("B", "notes", 1.0).unwrap();
    assert_eq!((p.d.shares("A", "notes"), p.d.shares("B", "notes")), (Some(true), Some(true)));
    assert!(!lock(&p.desktop.0).shared[0].over.load(Relaxed), "the one of A is still shared");
    assert_eq!(p.asked(), vec![None, None]);
    assert_eq!(p.tokens(), r#"{"A":{"notes":"t1"},"B":{"notes":"t2"}}"#);
    for chat in ["A", "B"] {
        assert_eq!(p.d.see_in(chat, &p.app).unwrap().jpeg, vec![7], "{chat}");
    }
    // a job has no chat in which to choose one
    assert!(p.d.see(&p.app).unwrap().no_picture.unwrap().contains("nobody chooses one for a run"));
    // the end of A ends A's only
    p.d.stop_sharing(Some("A"));
    assert!(ended(&lock(&p.desktop.0).shared[0]));
    assert!(!lock(&p.desktop.0).shared[1].over.load(Relaxed));
    assert_eq!((p.d.shares("A", "notes"), p.d.shares("B", "notes")), (Some(false), Some(true)));
    assert!(p.d.see_in("A", &p.app).unwrap().no_picture.unwrap().contains("chooses the window first"));
    assert_eq!(p.d.see_in("B", &p.app).unwrap().jpeg, vec![7]);
    // A again gets the token of A, and a chat that never chose gets none
    p.d.choose_window("A", "notes", 1.0).unwrap();
    p.d.choose_window("C", "notes", 1.0).unwrap();
    assert_eq!(p.asked()[2..].to_vec(), vec![Some("t1".to_string()), None]);
    assert_eq!(p.tokens(), r#"{"A":{"notes":"t3"},"B":{"notes":"t2"},"C":{"notes":"t4"}}"#);
}

#[test]
fn a_stop_while_the_picker_is_open_wins() {
    for (chat, stops) in [(Some("c1"), true), (None, true), (Some("another"), false)] {
        let p = Arc::new(place("stop", vec![yes(400, 400, "t1")]));
        let q = Arc::downgrade(&p);
        let r = Arc::new(Mutex::new(None));
        let second = r.clone();
        lock(&p.desktop.0).meanwhile = Some(Box::new(move || {
            let p = q.upgrade().unwrap();
            *lock(&second) = Some(p.choose());
            p.d.stop_sharing(chat);
        }));
        let got = p.choose();
        assert!(lock(&r).take().unwrap().unwrap_err().contains("open already"), "one at a time");
        assert_eq!((got.is_err(), p.d.shares("c1", "notes")), (stops, Some(!stops)), "{chat:?}");
        assert_eq!(ended(&lock(&p.desktop.0).shared[0]), stops);
    }
}

#[test]
fn an_app_without_a_window_opens_no_picker_and_the_switch_goes_back() {
    let p = place("none", vec![yes(400, 400, "t1")]);
    p.bus.st().el("/win").states = 0;
    assert!(p.choose().unwrap_err().contains("has no window"));
    assert!(p.asked().is_empty());
    assert_eq!(p.bus.st().switches, [true, false]);
    // an agent works in it meanwhile: it needs the switch
    p.bus.st().el("/win").states = ON;
    p.d.see_in("c1", &p.app).unwrap();
    p.choose().unwrap();
    assert_eq!(p.bus.st().on, Some(true));
    p.d.release(&p.app);
    assert_eq!(p.bus.st().on, Some(false));
}

#[test]
fn on_wayland_there_is_no_mouse_and_the_desktop_says_when_the_user_is_away() {
    let p = place("idle", vec![]);
    let a = p.d.about();
    assert!(a.look && a.act && !a.mouse);
    for act in [Act::Key("enter".into()), Act::Type("x".into())] {
        is_mouse(p.d.target(&p.app, &act));
        assert!(matches!(p.d.act(&p.app, &act, &Target::default(), true), Err(Fail::Other(why)) if why.contains("mouse")));
    }
    assert_eq!(p.d.idle_in(&p.app), None, "it says that it is not active");
    p.bus.st().el("/win").states |= state::ACTIVE;
    assert_eq!(p.d.idle_in(&p.app), Some(Duration::ZERO), "not known: as if the user typed right now");
    p.bus.st().idle = Some(Duration::from_secs(9));
    assert_eq!(p.d.idle_in(&p.app), Some(Duration::from_secs(9)));
    // one that never says it
    p.bus.st().el("/win").states &= !state::ACTIVE;
    p.bus.st().kit = Some(Kit::Chromium);
    assert_eq!(p.d.idle_in(&p.app), Some(Duration::from_secs(9)));
}
