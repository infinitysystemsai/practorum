// The picture, the mouse and the keyboard over a scripted X server.

use super::*;
use crate::desk::driver::parse_combo;
use crate::desk::linux::screen::{Keyboard, Over, Put, Spot, Win, CHAR};

const NOTES: u32 = 1;
const OTHER: u32 = 2;

type Hit = Box<dyn FnMut(&mut Desk, &Put) + Send>;

struct Desk {
    wins: Vec<Win>,
    active: Option<u32>,
    spot: Spot,
    pointer: Option<(f64, f64)>,
    sent: Vec<Put>,
    /// Happens with each thing that is put in.
    on: Option<Hit>,
    inside: Vec<i32>,
    zoom: f64,
    no_picture: Option<String>,
    /// The window manager does not bring windows to the front.
    stays: bool,
    silent: bool,
    none: bool,
    idle: Option<Duration>,
    clicked: Option<Duration>,
    forgotten: Vec<i32>,
    activated: Vec<u32>,
    sizes: Vec<f64>,
    /// Happens once, after the last reading before an act by hand.
    meanwhile: Option<Box<dyn FnOnce() + Send>>,
}

pub struct FakeScreen(Mutex<Desk>);

impl FakeScreen {
    fn st(&self) -> MutexGuard<'_, Desk> {
        self.0.lock().unwrap()
    }
    fn up(&self) -> Result<MutexGuard<'_, Desk>, Miss> {
        let d = self.st();
        if d.silent { Err(Miss::NoAnswer) } else { Ok(d) }
    }
    fn sent(&self) -> Vec<Put> {
        self.st().sent.clone()
    }
    /// What was brought to the front, and what is there now.
    fn front(&self) -> (Vec<u32>, Option<u32>) {
        let d = self.st();
        (d.activated.clone(), d.active)
    }
    /// Without the moves of the pointer.
    fn pressed(&self) -> Vec<Put> {
        self.sent().into_iter().filter(|p| !matches!(p, Put::Move(..))).collect()
    }
    fn when(&self, f: impl FnMut(&mut Desk, &Put) + Send + 'static) {
        self.st().on = Some(Box::new(f));
    }
}

fn over(frame: u32, pid: i32) -> Over {
    Over { frame, pid, managed: true }
}

impl Screen for FakeScreen {
    fn there(&self) -> bool {
        !self.st().none
    }
    fn windows(&self, _: &Clock) -> Result<Vec<Win>, Miss> {
        let f = self.st().meanwhile.take();
        if let Some(f) = f { f() }
        Ok(self.up()?.wins.clone())
    }
    fn active(&self, _: &Clock) -> Result<Option<(u32, Option<i32>)>, Miss> {
        let d = self.up()?;
        Ok(d.active.map(|a| (a, d.wins.iter().find(|w| w.id == a).and_then(|w| w.pid))))
    }
    fn inside(&self, _: &Win, _: &Clock) -> Result<Vec<i32>, Miss> {
        Ok(self.up()?.inside.clone())
    }
    fn picture(&self, _: &Win, scale: f64, _: &Clock) -> Result<(Vec<u8>, f64), String> {
        let mut d = self.st();
        d.sizes.push(scale);
        d.no_picture.clone().map_or(Ok((vec![1, 2, 3], d.zoom)), Err)
    }
    fn forget(&self, pid: i32) {
        self.st().forgotten.push(pid);
    }
    fn activate(&self, win: u32, _: &Clock) -> Result<(), Miss> {
        let mut d = self.up()?;
        d.activated.push(win);
        if !d.stays {
            let w = d.wins.iter().find(|w| w.id == win).unwrap().clone();
            d.active = Some(win);
            (d.spot.active, d.spot.keys, d.spot.area, d.spot.over) = (Some(win), Some(w.frame), Some(w.area), vec![over(w.frame, w.pid.unwrap())]);
        }
        Ok(())
    }
    fn spot(&self, _: (i32, i32), _: &Clock) -> Result<Spot, Miss> {
        Ok(self.up()?.spot.clone())
    }
    fn keyboard(&self, _: &Clock) -> Result<Keyboard, Miss> {
        let mut makes = vec![0; 8 * 200];
        let mut key = |k: usize, r: &[u32]| makes[8 * k..][..r.len()].copy_from_slice(r);
        for (i, c) in ('a'..='z').enumerate() {
            key(10 + i, &[CHAR + c as u32, CHAR + c.to_ascii_uppercase() as u32]);
        }
        for (k, n) in [(50, 0xffe1), (51, 0xffe3), (52, 0xff0d), (53, CHAR + 0x20), (54, 0xff1b)] {
            key(k, &[n]);
        }
        Ok(Keyboard { first: 0, per: 8, makes, layout: 0 })
    }
    fn send(&self, what: Vec<Put>, clock: &Clock) -> Result<(), Miss> {
        if clock.ended.load(Relaxed) {
            return Err(Miss::Stopped);
        }
        let mut d = self.up()?;
        for p in what {
            if let Put::Move(x, y) = p {
                d.pointer = Some((x.into(), y.into()));
            }
            d.sent.push(p);
            if let Some(mut f) = d.on.take() {
                f(&mut d, &p);
                d.on.get_or_insert(f);
            }
        }
        Ok(())
    }
    fn pointer(&self) -> Option<(f64, f64)> {
        self.st().pointer
    }
    fn idle(&self) -> Option<Duration> {
        self.st().idle
    }
    fn clicked(&self) -> Option<Duration> {
        self.st().clicked
    }
}

/// The app of the other tests at 100, 50 on the screen, with a window of the user in front of it.
fn hands() -> (Arc<Fake>, Arc<FakeScreen>, LinuxDriver, AppId) {
    let (bus, _, app) = desk();
    bus.st().procs.push(proc(77, 1, "editor", "/usr/bin/editor"));
    let win = |id: u32, pid: i32, title: &str, area| Win { id, frame: id + 10, pid: Some(pid), says: Some(pid), title: title.into(), area, around: [0; 4], shadow: [0; 4], away: false };
    let wins = vec![win(NOTES, 42, "My notes", [100, 50, 400, 400]), win(OTHER, 77, "Letter", [0, 0, 300, 300])];
    let spot = Spot { active: Some(OTHER), keys: Some(12), area: Some([0, 0, 300, 300]), over: vec![over(12, 77), over(11, 42)], held: false, caps: false, ..Spot::default() };
    let screen = Arc::new(FakeScreen(Mutex::new(Desk {
        wins, spot, active: Some(OTHER), pointer: Some((5.0, 6.0)), sent: vec![], on: None, inside: vec![42], zoom: 1.0, no_picture: None, stays: false, silent: false, none: false,
        idle: Some(Duration::from_secs(60)), clicked: None, forgotten: vec![], activated: vec![], sizes: vec![], meanwhile: None,
    })));
    let d = LinuxDriver::new(System::X11, bus.clone(), Some(screen.clone()), None);
    (bus, screen, d, app)
}

fn id_of(d: &LinuxDriver, app: &AppId, name: &str) -> String {
    d.see(app).unwrap().controls.into_iter().find(|c| c.name == name).unwrap().id
}

fn with_mouse(d: &LinuxDriver, app: &AppId, act: &Act) -> Result<Outcome, Fail> {
    let t = d.target(app, act)?;
    d.act(app, act, &t, true)
}

fn why(r: Result<Outcome, Fail>) -> String {
    match r {
        Err(Fail::Other(why) | Fail::Partly(why, _)) => why,
        r => panic!("{r:?}"),
    }
}

/// The focus is in the field, which takes what is typed.
fn types(bus: &Arc<Fake>, screen: &FakeScreen) {
    bus.st().el("/name").states |= state::FOCUSED;
    bus.st().carets.insert("/name".into(), (3, 0));
    let b = bus.clone();
    screen.when(move |_, p| if let Put::Key(k @ 10..=35, true) = p {
        let mut w = b.st();
        let e = w.el("/name");
        e.text.as_mut().unwrap().push((b'a' + k - 10) as char);
        e.count = e.count.map(|n| n + 1);
    });
}

#[test]
fn a_look_has_the_picture_of_the_window_also_under_others() {
    let (_, screen, d, app) = hands();
    let seen = d.see(&app).unwrap();
    assert_eq!((seen.jpeg.as_slice(), seen.no_picture, seen.covered), (&[1, 2, 3][..], None, false));
    assert_eq!(seen.controls[0].frame, [10.0, 10.0, 80.0, 20.0]);
    screen.st().wins[1].area = [0, 0, 1000, 1000];
    assert!(d.see(&app).unwrap().covered);
    assert!(screen.sent().is_empty() && screen.st().activated.is_empty());
    d.release(&app);
    assert_eq!(screen.st().forgotten, [42]);
}

#[test]
fn a_window_that_is_not_surely_its_own_has_no_picture_and_no_mouse() {
    for what in 0..6 {
        let (_, screen, d, app) = hands();
        {
            let mut s = screen.st();
            match what {
                0 => s.wins[0].pid = Some(77),   // the server knows better than the app
                1 => s.wins[0].pid = None,
                2 => s.wins[0].says = Some(77),
                3 => s.wins[0].area[2] = 900,
                4 => s.silent = true,
                _ => { let w = s.wins[0].clone(); s.wins.push(Win { id: 9, ..w }) }
            }
        }
        let seen = d.see(&app).unwrap();
        assert!(seen.jpeg.is_empty() && seen.no_picture.is_some() && !seen.controls.is_empty(), "{what}");
        if what != 4 {
            assert!(with_mouse(&d, &app, &Act::Type("a".into())).is_err(), "{what}");
        }
        assert!(screen.sent().is_empty() && screen.st().activated.is_empty(), "{what}");
    }
}

#[test]
fn what_another_app_draws_into_the_window_is_not_shown() {
    let (bus, screen, d, app) = hands();
    bus.st().procs.extend([proc(43, 42, "notes", "/usr/bin/notes"), proc(44, 42, "player", "/usr/bin/player"), proc(45, 44, "notes", "/usr/bin/notes")]);
    for (inside, fine) in [(vec![42, 43], true), (vec![42, 77], false), (vec![42, 44], false), (vec![42, 45], false), (vec![42, 0], false)] {
        screen.st().inside = inside.clone();
        assert_eq!(d.see(&app).unwrap().no_picture.is_none(), fine, "{inside:?}");
    }
    (screen.st().inside, screen.st().no_picture) = (vec![42], Some("its window is too large".into()));
    let seen = d.see(&app).unwrap();
    assert!(seen.jpeg.is_empty() && seen.no_picture == Some("its window is too large".into()));
}

#[test]
fn a_click_lands_where_the_picture_shows_it() {
    // two pixels for a point, and a shadow around it; that the picture was made smaller is for the session to know
    let (_, screen, d, app) = hands();
    {
        let mut s = screen.st();
        (s.wins[0].area, s.wins[0].shadow, s.zoom) = ([100, 50, 840, 860], [20, 20, 20, 40], 0.5);
    }
    let seen = d.see(&app).unwrap();
    assert_eq!(screen.st().sizes, [2.0]);
    assert_eq!((seen.controls[0].frame, seen.scale), ([10.0, 10.0, 80.0, 20.0], 0.5));
    let click = Act::Click(50.0, 20.0);   // the middle of Count
    let t = d.target(&app, &click).unwrap();
    assert_eq!((t.control.as_ref().unwrap().name.as_str(), t.control.as_ref().unwrap().frame), ("Count", [10.0, 10.0, 80.0, 20.0]));
    d.act(&app, &click, &t, true).unwrap();
    let there = Put::Move(100 + 20 + 2 * 50, 50 + 20 + 2 * 20);
    assert_eq!(screen.sent(), [there, Put::Button(1, true), Put::Button(1, false), Put::Move(5, 6)]);
    for (x, y) in [(-1.0, 5.0), (400.0, 5.0), (5.0, 400.0)] {
        assert!(matches!(d.target(&app, &Act::Click(x, y)), Err(Fail::Other(_))), "outside the picture");
    }
}

#[test]
fn a_press_with_the_mouse_is_a_click_in_the_middle_and_the_pointer_goes_back() {
    let (bus, screen, d, app) = hands();
    let b = bus.clone();
    screen.when(move |_, p| if *p == Put::Button(1, false) { b.st().el("/said").name = "pressed".into() });
    let act = Act::Press(id_of(&d, &app, "Count"));
    assert_eq!(with_mouse(&d, &app, &act), Ok(Outcome::Done));
    assert_eq!(screen.sent(), [Put::Move(150, 70), Put::Button(1, true), Put::Button(1, false), Put::Move(5, 6)]);
    assert!(bus.touched().is_empty() && screen.st().activated == [NOTES]);
    // a control without a place, or with another one over it, is not clicked: the app presses it itself
    screen.st().sent.clear();
    bus.st().el("/count").place = (None, None);
    let act = Act::Press(id_of(&d, &app, "Count"));
    with_mouse(&d, &app, &act).unwrap();
    assert!(screen.sent().is_empty() && bus.touched() == ["press 0 /count"]);
    bus.st().el("/count").actions.clear();
    let (x, y) = { bus.st().el("/count").role = "check box".into(); (bus.touched().len(), id_of(&d, &app, "Count")) };
    assert!(with_mouse(&d, &app, &Act::Press(y)).is_err() && bus.touched().len() == x && screen.sent().is_empty());
}

#[test]
fn nothing_is_sent_when_it_would_go_elsewhere() {
    type Change = fn(&mut Desk);
    let cases: [(&str, Change); 8] = [
        ("over that point", |s| s.spot.over.insert(0, over(12, 77))), ("over that point", |s| s.spot.over.clear()), ("over that point", |s| s.spot.over[0].frame = 99),
        ("no longer in front", |s| s.spot.active = Some(OTHER)), ("held down", |s| s.spot.held = true), ("did not answer", |s| s.silent = true),
        ("did not come to the front", |s| (s.stays, s.active) = (true, Some(OTHER))), ("cannot be used", |s| s.none = true),
    ];
    for (n, (says, change)) in cases.into_iter().enumerate() {
        let (_, screen, d, app) = hands();
        let act = Act::Click(50.0, 20.0);
        d.see(&app).unwrap();
        let t = d.target(&app, &act).unwrap();
        screen.activate(NOTES, &Clock::new(ASK, &NEVER)).unwrap();
        change(&mut screen.st());
        let r = why(d.act(&app, &act, &t, true));
        assert!(r.contains(says) || (n == 5 && r.contains("does not answer")), "{n}: {r}");
        assert!(screen.sent().is_empty(), "{n}");
    }
    // the same once more when the pointer is there: it goes back without a click
    for (says, change) in [cases[0], cases[3], cases[4]] {
        let (_, screen, d, app) = hands();
        d.see(&app).unwrap();
        screen.when(move |s, p| if matches!(p, Put::Move(150, _)) { change(s) });
        assert!(why(with_mouse(&d, &app, &Act::Click(50.0, 20.0))).contains(says));
        assert_eq!(screen.sent(), [Put::Move(150, 70), Put::Move(5, 6)]);
    }
}

#[test]
fn the_window_must_not_have_moved() {
    let (_, screen, d, app) = hands();
    d.see(&app).unwrap();
    screen.when(|s, p| if matches!(p, Put::Move(150, _)) { s.spot.area = Some([101, 50, 400, 400]) });
    assert_eq!(with_mouse(&d, &app, &Act::Click(50.0, 20.0)), Err(Fail::LookAgain));
    assert!(screen.pressed().is_empty());
}

#[test]
fn near_an_edge_in_gtk_4_the_control_is_not_known() {
    let (bus, _, d, app) = hands();
    bus.st().kit = Some(Kit::Gtk4);
    // it says where a button is without the padding: they really are at 100 to 144 and 150 to 194
    bus.st().add("/box", "/cancel", button("Cancel", [117, 305, 44, 34]));
    bus.st().add("/box", "/send", button("Send", [167, 305, 44, 34]));
    d.see(&app).unwrap();
    let hit = |x: f64| {
        let t = d.target(&app, &Act::Click(x, 317.0)).unwrap();
        (t.control.map(|c| c.name), t.under.into_iter().map(|c| c.name).collect::<Vec<_>>())
    };
    assert_eq!(hit(122.0), (Some("Cancel".into()), vec![]));
    assert_eq!(hit(172.0), (Some("Send".into()), vec![]));
    // on Send, and the tree says Cancel: nothing is known, and both are judged
    assert_eq!(hit(153.0), (None, vec!["Cancel".into(), "Send".into()]));
    bus.st().kit = None;
    assert_eq!(hit(153.0), (Some("Cancel".into()), vec![]));
}

/// Two buttons of GTK 4 side by side, and a point that may be on each of them.
fn side_by_side() -> (Arc<Fake>, Arc<FakeScreen>, LinuxDriver, AppId, Act) {
    let (bus, screen, d, app) = hands();
    bus.st().kit = Some(Kit::Gtk4);
    bus.st().add("/box", "/next", button("Next", [117, 305, 44, 34]));
    bus.st().add("/box", "/more", button("More", [167, 305, 44, 34]));
    bus.st().add("/more", "/inner", label("Delete everything", [170, 308, 20, 10]));
    let spot = Spot { active: Some(NOTES), keys: Some(NOTES + 10), area: Some([100, 50, 400, 400]), over: vec![over(NOTES + 10, 42)], held: false, caps: false, ..Spot::default() };
    (screen.st().active, screen.st().spot) = (Some(NOTES), spot);
    d.see(&app).unwrap();
    (bus, screen, d, app, Act::Click(153.0, 317.0))
}

#[test]
fn what_is_in_each_control_a_click_may_hit_is_judged() {
    let (_, _, d, app, click) = side_by_side();
    let t = d.target(&app, &click).unwrap();
    assert!(t.control.is_none() && t.under.iter().any(|c| c.name == "Delete everything"), "{t:?}");
    let risk = crate::desk::risk::risk(System::X11, &click, &t, crate::desk::driver::Effect::None, &app.id);
    assert!(matches!(risk, crate::desk::risk::Risk::Risky(..)), "{risk:?}");
}

#[test]
fn each_control_a_click_may_hit_is_looked_at_again() {
    let changes: [fn(&mut World); 4] = [|w| w.el("/more").name = "Send".into(), |w| w.el("/next").name = "Send".into(),
        |w| w.el("/inner").name = "Pay now".into(), |w| _ = w.els.remove(&obj("/more"))];
    for (i, change) in changes.into_iter().enumerate() {
        let (bus, screen, d, app, click) = side_by_side();
        let t = d.target(&app, &click).unwrap();
        screen.st().meanwhile = Some(Box::new(move || change(&mut bus.st())));
        assert_eq!(d.act(&app, &click, &t, true), Err(Fail::LookAgain), "{i}");
        assert!(screen.sent().is_empty(), "{i}");
    }
    let (_, screen, d, app, click) = side_by_side();
    let t = d.target(&app, &click).unwrap();
    d.act(&app, &click, &t, true).unwrap();
    assert!(!screen.pressed().is_empty(), "nothing changed");
}

/// The middle of a control may be under another one, whose place is told too far to the right.
#[test]
fn a_press_is_no_click_where_another_control_may_be() {
    let (bus, screen, d, app, _) = side_by_side();
    bus.st().add("/box", "/over", button("Send", [150, 310, 60, 20]));
    let press = Act::Press(id_of(&d, &app, "Next"));
    let t = d.target(&app, &press).unwrap();
    let _ = d.act(&app, &press, &t, true);
    assert!(screen.sent().is_empty());
}

#[test]
fn the_button_return_presses_is_looked_at_again() {
    let (bus, screen, d, app) = hands();
    types(&bus, &screen);
    bus.st().add("/box", "/ok", Said { states: ON | state::IS_DEFAULT, ..button("Next", [10, 300, 80, 20]) });
    let spot = Spot { active: Some(NOTES), keys: Some(NOTES + 10), area: Some([100, 50, 400, 400]), over: vec![over(NOTES + 10, 42)], held: false, caps: false, ..Spot::default() };
    (screen.st().active, screen.st().spot) = (Some(NOTES), spot);
    d.see(&app).unwrap();
    let key = Act::Key("enter".into());
    let t = d.target(&app, &key).unwrap();
    assert!(t.default.is_some());
    screen.st().meanwhile = Some(Box::new(move || bus.st().el("/ok").name = "Send".into()));
    assert_eq!(d.act(&app, &key, &t, true), Err(Fail::LookAgain));
    assert!(screen.sent().is_empty());
}

#[test]
fn a_mouse_the_user_moved_stays_where_it_is() {
    let (_, screen, d, app) = hands();
    d.see(&app).unwrap();
    screen.when(|s, p| if matches!(p, Put::Move(150, _)) { s.pointer = Some((700.0, 700.0)) });
    assert!(with_mouse(&d, &app, &Act::Click(50.0, 20.0)).is_err());
    assert_eq!((screen.sent(), screen.pointer()), (vec![Put::Move(150, 70)], Some((700.0, 700.0))));
    // before it began
    let (_, screen, d, app) = hands();
    d.see(&app).unwrap();
    screen.st().pointer = None;
    assert!(with_mouse(&d, &app, &Act::Click(50.0, 20.0)).is_err() && screen.sent().is_empty());
}

#[test]
fn the_app_of_the_user_comes_back_when_nothing_was_done() {
    let (_, screen, d, app) = hands();
    d.see(&app).unwrap();
    screen.when(|s, p| if matches!(p, Put::Move(150, _)) { s.spot.held = true });
    assert!(with_mouse(&d, &app, &Act::Click(50.0, 20.0)).is_err());
    assert_eq!(screen.front(), (vec![NOTES, OTHER], Some(OTHER)));
    // not when the user went on to a third one
    let (_, screen, d, app) = hands();
    let third = Win { id: 3, ..screen.st().wins[1].clone() };
    screen.st().wins.push(third);
    d.see(&app).unwrap();
    screen.when(|s, p| if matches!(p, Put::Move(150, _)) { (s.active, s.spot.active) = (Some(3), Some(3)) });
    assert!(with_mouse(&d, &app, &Act::Click(50.0, 20.0)).is_err());
    assert_eq!(screen.front(), (vec![NOTES], Some(3)));
}

#[test]
fn text_is_typed_key_by_key_and_read_back() {
    let (bus, screen, d, app) = hands();
    types(&bus, &screen);
    d.see(&app).unwrap();
    let act = Act::Type("hEy".into());
    let t = d.target(&app, &act).unwrap();
    assert_eq!(t.control.as_ref().unwrap().name, "Name:");
    is_mouse(d.background(&app).map(|()| Outcome::Done));   // told before anybody is asked
    is_mouse(d.act(&app, &act, &t, false));
    assert!(screen.sent().is_empty());
    let r = d.act(&app, &act, &t, true);
    // the keys of the test make small letters only, so the field holds something else than was typed
    assert_eq!((r, bus.st().el("/name").text.clone()), (Ok(Outcome::NotKnown), Some("oldhey".into())));
    assert_eq!(screen.sent(), [Put::Key(17, true), Put::Key(17, false), Put::Key(50, true), Put::Key(14, true), Put::Key(14, false), Put::Key(50, false), Put::Key(34, true), Put::Key(34, false)]);
    bus.st().carets.insert("/name".into(), (6, 0));
    assert_eq!(with_mouse(&d, &app, &Act::Type("you".into())), Ok(Outcome::Done));
    // one character that this keyboard does not have: nothing of it is typed
    screen.st().sent.clear();
    assert!(why(with_mouse(&d, &app, &Act::Type("ab€".into()))).contains("no key for '€'"));
    assert!(screen.sent().is_empty());
}

#[test]
fn typing_ends_when_the_user_the_focus_or_a_stop_comes() {
    for (n, says) in [(0, "stopped"), (1, "moved the mouse"), (2, "the focus moved"), (3, "another window has the keyboard"), (4, "over the window"), (5, "Caps Lock"), (6, "held down"), (7, "locked"), (8, "the user used the keyboard"), (9, "a menu is open"), (10, "another program has the keyboard")] {
        let (bus, screen, d, app) = hands();
        types(&bus, &screen);
        d.see(&app).unwrap();
        let (b, ended) = (bus.clone(), d.notes()[&key_of(&app)].ended.clone());
        screen.when(move |s, p| if *p == Put::Key(11, false) {
            match n {
                0 => ended.store(true, Relaxed),
                1 => s.pointer = Some((50.0, 50.0)),
                2 => b.st().el("/name").states &= !state::FOCUSED,
                3 => s.spot.keys = Some(12),
                4 => s.spot.over.insert(0, Over { frame: 99, pid: 5, managed: false }),
                5 => s.spot.caps = true,
                6 => s.spot.held = true,
                7 => b.st().open = false,
                8 => s.idle = Some(Duration::ZERO),
                9 => s.spot.menus.push((42, true)),
                _ => s.spot.grabbed = true,
            }
        });
        match with_mouse(&d, &app, &Act::Type("abc".into())) {
            Err(Fail::Partly(why, Some((2, 3)))) => assert!(why.contains(says), "{n}: {why}"),
            r => panic!("{n}: {r:?}"),
        }
        assert_eq!(screen.sent(), [Put::Key(10, true), Put::Key(10, false), Put::Key(11, true), Put::Key(11, false)], "{n}");
    }
}

#[test]
fn no_key_goes_out_while_a_menu_is_open() {
    // whose window it is, whether it gets the keys, whether a program has the keyboard for itself; then what is said about a letter,
    // and whether Escape goes
    let cases: [(Option<(i32, bool)>, bool, Option<&str>, bool); 7] = [
        (Some((42, true)), true, Some("a menu is open"), true), (Some((42, true)), false, Some("a menu is open"), true),
        (Some((42, false)), true, Some("a menu is open"), true), (None, true, Some("another program"), false),
        (Some((77, true)), true, Some("another program"), false),
        // a list that helps to type, and what another app has on the screen without taking the keys
        (Some((42, false)), false, None, true), (Some((77, true)), false, None, true),
    ];
    for (n, (menu, grabbed, says, escape)) in cases.into_iter().enumerate() {
        for key in ["d", "enter", "escape", "shift+escape"] {
            let (bus, screen, d, app) = hands();
            types(&bus, &screen);
            d.see(&app).unwrap();
            screen.activate(NOTES, &Clock::new(ASK, &NEVER)).unwrap();
            (screen.st().spot.menus, screen.st().spot.grabbed) = (menu.into_iter().collect(), grabbed);
            let r = with_mouse(&d, &app, &Act::Key(key.into()));
            match says.filter(|_| key != "escape" || !escape) {
                Some(says) => assert!(why(r).contains(says) && screen.sent().is_empty(), "{n} {key}"),
                None => assert!(!screen.sent().is_empty(), "{n} {key}: {r:?}"),
            }
        }
    }
    // a line of it is pressed over the bus, as before
    let (bus, screen, d, app) = hands();
    bus.st().add("/win", "/menu", said("menu", "", ON, [0, 0, 100, 100], &[], &[]));
    bus.st().add("/menu", "/line", said("menu item", "Copy", ON, [0, 0, 100, 20], &["click"], &["Action"]));
    let press = Act::Press(id_of(&d, &app, "Copy"));
    (screen.st().spot.menus, screen.st().spot.grabbed) = (vec![(42, true)], true);
    assert!(with_mouse(&d, &app, &press).is_ok());
    assert!(bus.touched() == ["press 0 /line"] && screen.sent().is_empty());
}

#[test]
fn what_is_under_the_pointer_is_read_again_before_the_button_goes_down() {
    let swap = |w: &mut World| {
        let (a, b) = (w.el("/count").place, w.el("/tick").place);
        (w.el("/count").place, w.el("/tick").place) = (b, a);
    };
    let changes: [(&str, fn(&mut World)); 5] = [
        ("two change places", swap),
        ("a new one lies over it", |w| w.add("/box", "/new", button("Delete all", [0, 0, 200, 60]))),
        ("it moved, and is still under the point", |w| w.el("/count").place = (Some([12, 10, 80, 20]), Some([12, 10, 80, 20]))),
        ("it has another name", |w| w.el("/count").name = "Send".into()),
        ("it went away", |w| _ = w.els.remove(&obj("/count"))),
    ];
    for press in [false, true] {
        for (what, change) in changes {
            let (bus, screen, d, app) = hands();
            let act = if press { Act::Press(id_of(&d, &app, "Count")) } else { d.see(&app).unwrap(); Act::Click(50.0, 20.0) };
            screen.when(move |_, p| if matches!(p, Put::Move(150, _)) { change(&mut bus.st()) });
            assert_eq!(with_mouse(&d, &app, &act), Err(Fail::LookAgain), "{what}, {press}");
            assert_eq!(screen.sent(), [Put::Move(150, 70), Put::Move(5, 6)], "{what}, {press}");
        }
    }
}

#[test]
fn return_goes_only_where_it_was_judged_to_go() {
    let (bus, screen, d, app) = hands();
    types(&bus, &screen);
    bus.st().add("/box", "/ok", Said { states: ON | state::IS_DEFAULT, ..button("Send", [10, 300, 80, 20]) });
    d.see(&app).unwrap();
    let enter = Act::Key("enter".into());
    let t = d.target(&app, &enter).unwrap();
    assert_eq!((t.default.unwrap().name.as_str(), t.partial), ("Send", false));
    // what is typed switches another one on
    let b = bus.clone();
    screen.when(move |_, p| if *p == Put::Key(10, false) {
        b.st().el("/ok").states = ON;
        b.st().el("/count").states |= state::IS_DEFAULT;
    });
    assert_eq!(with_mouse(&d, &app, &Act::Type("a\n".into())), Err(Fail::Partly("another button would take Return".into(), Some((1, 2)))));
    assert!(!screen.sent().contains(&Put::Key(52, true)));
    // two of them, and GTK 4, which tells nobody
    bus.st().el("/ok").states |= state::IS_DEFAULT;
    assert!(matches!(d.target(&app, &enter), Err(Fail::Other(_))));
    (bus.st().el("/ok").states, bus.st().el("/count").states, bus.st().kit) = (ON, ON, Some(Kit::Gtk4));
    assert!(d.target(&app, &enter).unwrap().partial && !d.target(&app, &Act::Key("tab".into())).unwrap().partial);
}

#[test]
fn space_presses_what_has_the_focus() {
    let (bus, _, d, app) = hands();
    bus.st().el("/count").states |= state::FOCUSED;
    bus.st().add("/count", "/inner", label("Delete all", [12, 12, 20, 10]));
    d.see(&app).unwrap();
    let under = |act: Act| d.target(&app, &act).unwrap().under.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    assert_eq!(under(Act::Key("space".into())), ["Delete all"]);
    assert!(under(Act::Key("tab".into())).is_empty());
}

#[test]
fn a_current_tab_or_row_does_not_hide_the_field_that_has_the_keyboard() {
    let (bus, _, d, app) = hands();
    bus.st().add("/box", "/first", said("page tab", "First", ON | state::FOCUSED, [10, 300, 80, 20], &["click"], &["Action"]));
    bus.st().el("/one").states |= state::FOCUSED;
    bus.st().el("/secret").states |= state::FOCUSED;
    d.see(&app).unwrap();
    let goes_to = |act: Act| d.target(&app, &act).unwrap().control;
    assert!(goes_to(Act::Type("a".into())).is_some_and(|c| c.secure));
    // the tabs have the keyboard themselves, or nothing else says so
    bus.st().el("/secret").states &= !state::FOCUSED;
    assert_eq!(goes_to(Act::Key("tab".into())).map(|c| c.name), Some("First".into()));
    bus.st().add("/box", "/tabs", said("page tab list", "", ON | state::FOCUSED, [10, 300, 200, 20], &[], &[]));
    bus.st().add("/tabs", "/second", said("page tab", "Second", ON | state::FOCUSED, [100, 300, 80, 20], &["click"], &["Action"]));
    assert_eq!(goes_to(Act::Key("tab".into())).map(|c| c.name), Some("Second".into()));
}

#[test]
fn a_shortcut_is_done_when_the_field_shows_it() {
    let (bus, screen, d, app) = hands();
    types(&bus, &screen);
    let b = bus.clone();
    d.see(&app).unwrap();
    screen.when(move |_, p| if *p == Put::Key(10, true) { b.st().carets.insert("/name".into(), (0, 3)); });
    assert_eq!(with_mouse(&d, &app, &Act::Key("ctrl+a".into())), Ok(Outcome::Done));
    assert_eq!(screen.sent(), [Put::Key(51, true), Put::Key(10, true), Put::Key(10, false), Put::Key(51, false)]);
    assert_eq!(with_mouse(&d, &app, &Act::Key("ctrl+b".into())), Ok(Outcome::NoVisibleChange));
    // a password tells nothing
    bus.st().el("/name").states &= !state::FOCUSED;
    bus.st().el("/secret").states |= state::FOCUSED;
    let t = d.target(&app, &Act::Type("a".into())).unwrap();
    assert!(t.control.unwrap().secure);
    assert_eq!(with_mouse(&d, &app, &Act::Type("a".into())), Ok(Outcome::NotKnown));
    assert!(parse_combo(System::X11, "ctrl+a").is_some());
}

#[test]
fn an_app_that_tells_its_focus_only_in_front_stays_there_for_the_next_look() {
    let (bus, screen, d, app) = hands();
    d.see(&app).unwrap();
    let act = Act::Type("a".into());
    let t = d.target(&app, &act).unwrap();
    assert_eq!(t.control, None);
    let b = bus.clone();
    // it says it once it is in front
    screen.st().on = None;
    bus.st().on_lock = Some(Box::new(move || b.st().el("/name").states |= state::FOCUSED));
    assert_eq!(d.act(&app, &act, &t, true), Err(Fail::LookAgain));
    assert_eq!((screen.front().1, screen.sent()), (Some(NOTES), vec![]));
    types(&bus, &screen);
    assert_eq!(with_mouse(&d, &app, &act), Ok(Outcome::Done));
}

#[test]
fn the_wheel_turns_over_what_is_scrolled() {
    let (bus, screen, d, app) = hands();
    let act = Act::Scroll(Some(id_of(&d, &app, "one")), Dir::Down, 1);
    with_mouse(&d, &app, &act).unwrap();
    let step = [Put::Button(5, true), Put::Button(5, false)];
    assert_eq!(screen.sent(), [vec![Put::Move(210, 190)], step.repeat(3), vec![Put::Move(5, 6)]].concat());
    screen.st().sent.clear();
    with_mouse(&d, &app, &Act::Scroll(None, Dir::Left, 2)).unwrap();
    assert_eq!((screen.sent()[0], screen.pressed().len(), screen.pressed()[0]), (Put::Move(300, 250), 12, Put::Button(6, true)));
    assert!(bus.touched().is_empty());
}

#[test]
fn the_x_server_says_who_is_in_front() {
    let (bus, screen, d, app) = hands();
    let now = Duration::from_secs(60);
    assert_eq!((d.idle_in(&app), d.idle()), (None, now));
    let front = d.front().unwrap();
    assert_eq!((front.id.as_str(), front.pid), ("editor", 77));
    // Chrome never says it itself
    bus.st().kit = Some(Kit::Chromium);
    assert_eq!(d.idle_in(&app), None);
    screen.st().active = Some(NOTES);
    assert_eq!((d.idle_in(&app), d.front().map(|a| a.pid)), (Some(now), Some(42)));
    screen.st().active = None;
    assert_eq!(d.idle_in(&app), None);
    // the window of a program that nobody knows may be the one of this app, as with Flatpak
    screen.st().active = Some(OTHER);
    bus.st().procs.iter_mut().find(|p| p.pid == 77).unwrap().id.clear();
    assert_eq!(d.idle_in(&app), Some(now));
    bus.st().kit = None;
    assert_eq!(d.idle_in(&app), None, "this one says itself that it is not");
    screen.st().silent = true;
    bus.st().kit = Some(Kit::Chromium);
    screen.st().idle = None;
    assert_eq!(d.idle_in(&app), Some(Duration::ZERO));
}

#[test]
fn a_click_of_the_user_is_told_from_an_app_that_came_by_itself() {
    let (bus, screen, d, app) = hands();
    let ago = Duration::from_millis(50);
    let editor = AppId { name: "editor".into(), id: "editor".into(), pid: 77, started: 7 };
    assert_eq!(d.clicked(&app, Some(&editor)), None, "nobody clicked");
    (screen.st().clicked, screen.st().spot.over) = (Some(ago), vec![over(11, 42)]);
    assert_eq!(d.clicked(&app, Some(&editor)), Some(ago));
    screen.st().spot.over = vec![over(11, 42), over(12, 77)];
    assert_eq!(d.clicked(&app, Some(&editor)), None);
    // put back: the top window of that app
    assert_eq!(d.activate(&editor), Ok(()));
    assert_eq!(screen.st().activated, [OTHER]);
    screen.st().stays = true;
    assert!(d.activate(&app).is_err());
    bus.st().procs.retain(|p| p.pid != 77);
    assert_eq!(d.activate(&editor), Err(Fail::LookAgain));
    assert!(d.about().mouse);
    screen.st().none = true;
    assert!(!d.about().mouse);
}
