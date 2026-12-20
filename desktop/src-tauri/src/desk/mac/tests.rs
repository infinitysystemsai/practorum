use std::time::{Duration, Instant};

use super::super::driver::{Effect, NO_DIALOG_TEXT};
use super::super::risk::{risk, Risk};
use super::evidence::{differ, VALUE};
use super::read::{all_names, covered, name_of, words};
use super::*;

mod arrow;
use arrow::{ax_win, Host};

const NEVER: AtomicBool = AtomicBool::new(false);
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
fn a_field_with_no_value_is_empty_and_an_odd_answer_is_not() {
    let obj = |o: objc2::rc::Retained<NSString>| objc2::rc::Retained::into_super(objc2::rc::Retained::into_super(o));
    assert_eq!(ax::value_text(Err(-25212)), Some(String::new()));
    assert_eq!(ax::value_text(Ok(obj(NSString::from_str("a b")))), Some("a b".into()));
    for code in [-25200, -25201, -25202, -25204, -25205] {
        assert_eq!(ax::value_text(Err(code)), None, "{code}");
    }
}

#[test]
fn only_a_text_area_may_fail_to_say_its_description() {
    const FAILURE: i32 = -25200;
    assert!(ax::absent("AXDescription", "AXTextArea", FAILURE), "macOS says so of one that has none");
    for role in ["AXButton", "AXTextField", "AXStaticText", "AXGroup", ""] {
        assert!(!ax::absent("AXDescription", role, FAILURE), "{role}: it may be the only place that says Delete");
        assert!(ax::absent("AXDescription", role, -25212), "{role}");
    }
    for (name, code) in [("AXTitle", FAILURE), ("AXChildren", FAILURE), ("AXDescription", -25201), ("AXDescription", ax::INVALID)] {
        assert!(!ax::absent(name, "AXTextArea", code), "{name} {code}");
    }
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
fn a_text_area_that_did_not_say_its_description_is_named_by_all_else() {
    assert_eq!(all_names("Note ", "", " Write here", "_NS:9"), "Note Write here");
    assert_eq!(all_names("", "", "", ""), "");
    // a code name in any place is read as words, as in every other name
    for (t, l, p, i) in [("sendButton", "", "", ""), ("Note", "deleteAll", "", ""), ("Note", "Text", "sendButton", ""), ("iPhone", "", "", "delete_all")] {
        let name = all_names(t, l, p, i);
        let area = Control { id: "2".into(), role: "AXTextArea".into(), name: name.clone(), secure: false, can_press: false, frame: [0.0; 4] };
        let card = Control { id: "1".into(), role: "AXButton".into(), name: "Open".into(), can_press: true, ..area.clone() };
        let t = Target { control: Some(card), under: vec![area], unsaid: true, ..Default::default() };
        assert!(matches!(risk(&Act::Press("1".into()), &t, Effect::None, "x"), Risk::Risky(_)), "{name}");
    }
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
fn only_a_line_that_stood_still_before_the_act_is_evidence() {
    // "?": there, but it did not say what it shows
    let m = |v: &[(i32, &str)]| v.iter().map(|(k, t)| (*k, (*t != "?").then(|| t.to_string()))).collect::<HashMap<i32, Option<String>>>();
    let one = |then: &HashMap<i32, Option<String>>, before: &_, after: &_| evidence(std::slice::from_ref(then), before, after);
    let still = m(&[(1, "label"), (2, "10:01")]);
    assert_eq!(one(&still, &still, &still), Some(false));
    assert_eq!(one(&still, &still, &m(&[(1, "pressed"), (2, "10:01")])), Some(true));
    assert_eq!(one(&still, &still, &m(&[(1, "label"), (2, "10:01"), (3, "new")])), Some(true));
    assert_eq!(one(&still, &still, &m(&[(1, "label")])), Some(true), "gone");
    // a clock that ticks between the readings before the act says nothing after it
    let ticked = m(&[(1, "label"), (2, "10:02")]);
    assert_eq!(one(&still, &ticked, &m(&[(1, "label"), (2, "10:03")])), None);
    assert_eq!(one(&still, &ticked, &ticked), Some(false));
    assert_eq!(one(&still, &ticked, &m(&[(1, "pressed"), (2, "10:03")])), Some(true));
    assert_eq!(one(&m(&[(1, "label")]), &still, &m(&[(1, "label")])), None, "it came and went");
    // it stood still since the target was asked for, but not since the look
    assert_eq!(evidence(&[still.clone(), ticked.clone()], &ticked, &m(&[(1, "label"), (2, "10:03")])), None);
    assert_eq!(evidence(&[], &ticked, &m(&[(1, "pressed"), (2, "10:02")])), Some(true));
    // an odd answer is no change, whenever it comes
    let odd = m(&[(1, "label"), (2, "?")]);
    assert_eq!(one(&still, &still, &odd), Some(false));
    assert_eq!(one(&still, &odd, &still), Some(false));
    assert_eq!(one(&odd, &still, &ticked), None, "it may have ticked before");
    assert_eq!(one(&odd, &odd, &m(&[(1, "pressed"), (2, "?")])), Some(true), "the others still count");
}

#[test]
fn numbers_that_go_on_changing_are_no_evidence() {
    let m = |v: &[(i32, &str)]| v.iter().map(|(k, t)| (*k, Some(t.to_string()))).collect::<HashMap<_, _>>();
    let before = m(&[(1, "Pressed 1"), (2, "10:59:59")]);
    let clock = m(&[(1, "Pressed 1"), (2, "11:00:00")]);
    let both = m(&[(1, "Pressed 2"), (2, "11:00:00")]);
    let words = |after: &_| evidence(&[], &bare(&before), &bare(after));
    assert_eq!((words(&clock), words(&both)), (Some(false), Some(false)));
    assert_eq!(words(&m(&[(1, "Saved"), (2, "11:00:00")])), Some(true));
    assert_eq!(words(&m(&[(1, "Pressed 1"), (2, "11:00:00"), (3, "7")])), Some(true), "something new");
    let later = m(&[(1, "Pressed 2"), (2, "11:00:01")]);
    assert_eq!(evidence(&[], &before, &at_rest(&both, later.clone())), Some(true), "the first one stood still again");
    assert_ne!(evidence(&[], &before, &at_rest(&clock, m(&[(1, "Pressed 1"), (2, "11:00:01")]))), Some(true));
}

#[test]
fn an_element_made_anew_is_the_one_it_replaces() {
    let m = |v: &[(i32, &str)]| v.iter().map(|(k, t)| (*k, Some(t.to_string()))).collect::<HashMap<_, _>>();
    let before = m(&[(1, "Row"), (2, "10:01"), (3, "10:02")]);
    // a web page replaces the text of its clock, or all of a list
    assert_eq!(renamed(&before, m(&[(1, "Row"), (2, "10:01"), (9, "10:03")])), m(&[(1, "Row"), (2, "10:01"), (3, "10:03")]));
    assert_eq!(renamed(&before, m(&[(7, "10:02"), (8, "10:01"), (9, "Row")])), before, "the same line goes before a like one");
    let other = m(&[(1, "Row"), (2, "10:01"), (9, "Saved")]);
    assert_eq!(renamed(&before, other.clone()), other);
}

#[test]
fn a_click_is_a_point_of_the_window_that_was_seen() {
    let win = [700.0, 300.0, 400.0, 200.0];   // its place on the screen does not count
    for (x, y) in [(0.0, 0.0), (399.9, 199.9)] {
        assert!(in_picture(win, x, y), "{x} {y}");
    }
    for (x, y) in [(400.0, 5.0), (5.0, 200.0), (-1.0, 5.0), (5000.0, 5.0), (f64::NAN, 5.0)] {
        assert!(!in_picture(win, x, y), "{x} {y}");
    }
}

#[test]
fn a_press_with_the_pointer_lands_only_on_what_was_judged() {
    let c = |n: &str| Control { id: "1".into(), role: "AXStaticText".into(), name: n.into(), secure: false, can_press: false, frame: [0.0; 4] };
    let w = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let there = |n: &str, under: &[Control], way: &[&str]| lands(&c(n), under, Some(&c(n)), &w(way));
    assert_eq!(there("Open", &[], &[]), Ok(()));
    assert_eq!(there("Open", &[c("Report 12")], &["Open", "", "Report 12", "✕"]), Ok(()));
    let other = |r| matches!(r, Err(Fail::Other(_)));
    assert!(other(there("Open", &[c("Report 12")], &["Delete"])));
    assert!(other(there("", &[], &["Delete"])));
    assert!(other(lands(&c("Open"), &[], None, &[])), "another control is there");
    // its label changed while the page was asked what is at the point
    assert_eq!(lands(&c("Follow"), &[], Some(&c("Unfollow")), &[]), Err(Fail::LookAgain));
    assert_eq!(lands(&c("Follow"), &[], Some(&c("Unfollow")), &w(&["Unfollow"])), Err(Fail::LookAgain));
}

#[test]
fn set_text_is_done_only_with_the_text_that_was_asked_for() {
    assert_eq!(set_changed("old", "new", "new"), Some(true));
    assert_eq!(set_changed("old", "a\nb\nc", "a\r\nb\rc"), Some(true), "line ends differ between systems");
    assert_eq!(set_changed("old", "old", "new"), Some(false));
    assert_eq!(set_changed("new", "new", "new"), Some(false), "it was there before");
    assert_eq!(set_changed("old", "NEW", "new"), None, "the app made something else of it");
    assert_eq!(set_changed("old", "", "new"), None);
}

#[test]
fn typing_is_done_only_when_all_of_it_is_where_the_caret_was() {
    assert_eq!(typed_changed("ab", Some((1, 0)), "aXYb", "XY"), Some(true));
    assert_eq!(typed_changed("a👍b", Some((3, 1)), "a👍X", "X"), Some(true), "the selection is replaced, counted as the system counts");
    assert_eq!(typed_changed("ab", Some((2, 0)), "ab\nc", "\r\nc"), Some(true));
    assert_eq!(typed_changed("ab", Some((2, 0)), "ab", "XY"), Some(false));
    assert_eq!(typed_changed("ab", Some((2, 0)), "abY", "XY"), None, "a part was lost");
    assert_eq!(typed_changed("ab", Some((2, 0)), "XYab", "XY"), None, "somewhere else");
    assert_eq!(typed_changed("ab", None, "abXY", "XY"), None);
    assert_eq!(typed_changed("ab", Some((9, 9)), "abXY", "XY"), None);
    // a chat field is empty before and after sending: an agent told "no change" would send again
    assert_eq!(typed_changed("", Some((0, 0)), "", "hello\n"), None);
    assert_eq!(typed_changed("", Some((0, 0)), "", "hello\u{2028}"), None);
}

#[test]
fn only_two_answers_that_were_read_can_differ() {
    assert!(differ(&Some(1), &Some(2)));
    assert!(!differ(&Some(1), &Some(1)));
    assert!(!differ(&Some(1), &None) && !differ(&None, &Some(1)) && !differ::<i32>(&None, &None));
}

#[test]
fn typing_in_an_unknown_field_is_done_only_when_the_text_shows_up() {
    // (which, where and how it is called, what it holds)
    let m = |v: &[(i32, &str, &str)]| v.iter().map(|(k, l, t)| (*k, Some(format!("{l}{VALUE}{t}")))).collect::<HashMap<_, _>>();
    let before = m(&[(1, "area 45", "start"), (2, "clock", "10:01")]);
    let show = |after, text| shows(std::slice::from_ref(&before), &before, after, text);
    assert_eq!(show(m(&[(1, "area 45", "startab\r\ncd"), (2, "clock", "10:01")]), "ab\ncd"), Some(true));
    assert_eq!(show(m(&[(1, "area 45", "startabcd"), (2, "clock", "10:02")]), "ab\ncd"), None);
    assert_eq!(show(before.clone(), "start"), None, "it was there before");
    assert_eq!(show(m(&[(7, "area 45", "start"), (2, "clock", "10:01")]), "start"), None, "the same one made anew");
    // a clock, a place, a name and something new show it too
    assert_eq!(show(m(&[(1, "area 45", "start"), (2, "clock", "10:02")]), "2"), None);
    assert_eq!(show(m(&[(1, "area 45", "start"), (2, "clock", "12:34.5")]), "12:34.5"), None, "only digits and signs");
    assert_eq!(show(m(&[(1, "area 45", "startabc"), (2, "clock", "10:01")]), "abc"), None, "too short");
    assert_eq!(show(m(&[(1, "area hello", "start"), (2, "clock", "10:01")]), "hello"), None);
    assert_eq!(show(m(&[(1, "area 45", "start"), (2, "clock", "10:01"), (3, "label", "hello")]), "hello"), None);
    // one that moved by itself before, and one that did not say what it held
    let other = m(&[(1, "area 45", "stop"), (2, "clock", "10:01")]);
    let after = m(&[(1, "area 45", "starthello"), (2, "clock", "10:01")]);
    assert_eq!(shows(&[other], &before, after.clone(), "hello"), None);
    assert_eq!(shows(&[], &HashMap::from([(1, None)]), after, "hello"), None);
}

#[test]
fn half_a_character_from_an_app_does_not_end_the_program() {
    let units = [0x53u16, 0xd83d];
    let s = unsafe { NSString::initWithCharacters_length(<NSString as objc2::AnyThread>::alloc(), std::ptr::NonNull::new(units.as_ptr().cast_mut()).unwrap(), 2) };
    assert_eq!(ax::string(&s), "S\u{fffd}");
    assert_eq!(ax::text_of(s.into()), Some("S\u{fffd}".into()));
}

#[test]
fn stop_ends_a_program_that_runs() {
    let ended = AtomicBool::new(false);
    std::thread::scope(|x| {
        let t = Instant::now();
        x.spawn(|| { sleep(Duration::from_millis(100)); ended.store(true, Relaxed) });
        assert!(run("/bin/sleep", &["30"], PROGRAM, &ended).is_err());
        assert!(t.elapsed() < Duration::from_secs(1));
    });
}

#[test]
fn an_app_is_opened_by_its_id_only_when_that_can_reach_no_other_copy() {
    let a = |pid: i32| AppId { name: "Notes".into(), id: "x.notes".into(), pid, started: pid as u64 };
    let on = |app: i32, now: Option<u64>, runs: &[i32]| alone(&a(app), now, &runs.iter().map(|p| a(*p)).collect::<Vec<_>>());
    assert_eq!(on(5, Some(5), &[5]), Ok(true));
    for runs in [&[5, 6][..], &[6, 5], &[6], &[5, 6, 7]] {   // also when the list does not have it yet
        assert_eq!(on(5, Some(5), runs), Ok(false), "{runs:?}");
    }
    for (now, runs) in [(None, &[][..]), (None, &[6]), (Some(9), &[5]), (Some(9), &[5, 6])] {
        assert_eq!(on(5, now, runs), Err(Fail::LookAgain), "it ended, or its pid is another process now");
    }
    assert_eq!((on(0, None, &[]), on(0, None, &[6]), on(0, None, &[6, 7])), (Ok(true), Ok(true), Ok(false)), "it did not run");
}

#[test]
fn every_event_asks_first_whether_the_screen_is_locked_and_the_user_took_over() {
    use super::super::driver::fake::FakeDriver;
    let pid = std::process::id() as i32;
    let app = AppId { name: "This test".into(), id: "x.test".into(), pid, started: ax::started(pid).unwrap() };
    let user = FakeDriver::default().with_app(app.clone());
    let o = Open { app: &app, ax: Ax::app(pid).unwrap(), ended: Arc::default(), since: Instant::now(), pointer: Some((5.0, 5.0)), user: &user };
    let why = |r: Result<(), Fail>| if let Err(Fail::Other(why)) = r { why } else { String::new() };
    const MOVED: &str = "the user moved the mouse";
    let front = format!("{} is no longer in front", app.name);   // asked after the user: this process never is
    user.set_pointer(Some((5.0, 15.0)));
    assert_eq!((o.may_post(To::Pid(pid), false), why(o.may_post(To::System, false)), why(o.may_point(90.0, 90.0, o.pointer))), (Ok(()), front.clone(), front.clone()));
    user.set_pointer(Some((5.0, 15.1)));
    assert_eq!((o.may_post(To::Pid(pid), false), why(o.may_post(To::System, false)), why(o.may_point(90.0, 90.0, o.pointer))), (Ok(()), MOVED.into(), MOVED.into()));
    // when we brought it there ourselves, that is its place
    assert_eq!(why(o.may_point(90.0, 90.0, Some((90.0, 90.0)))), MOVED);
    user.set_pointer(Some((90.0, 90.0)));
    assert_eq!(why(o.may_point(90.0, 90.0, Some((90.0, 90.0)))), front);
    user.set_pointer(o.pointer);
    user.set_front(Some(app.clone()));
    user.set_idle(Some(Duration::ZERO));
    assert_eq!(why(o.may_post(To::Pid(pid), false)), "the user started to use the app");
    assert_eq!(why(o.may_post(To::System, false)), front, "our own events count as input there");
    user.set_idle(Some(Duration::from_secs(60)));
    assert_eq!(o.may_post(To::Pid(pid), false), Ok(()));
    user.set_locked(true);
    for r in [o.may_post(To::Pid(pid), false), o.may_post(To::System, false), o.may_point(90.0, 90.0, o.pointer)] {
        assert_eq!(why(r), "the screen was locked");
    }
}

#[test]
fn while_a_menu_is_open_no_key_is_sent_but_escape() {
    let win = |pid: i32, layer: i64| ax::CgWin { title: String::new(), wid: 1, pid, layer, alpha: 1.0, frame: [10.0, 10.0, 50.0, 50.0] };
    let may = |shown: &[ax::CgWin], to: To, esc: bool| no_menu(shown, 5, to, esc);
    let (ours, other, own) = (win(5, ax::MENU), win(6, ax::MENU), To::Pid(5));
    let refused = |r: Result<(), Fail>, says: &str| assert!(matches!(&r, Err(Fail::Other(w)) if w.contains(says)), "{r:?}");
    // the menu bar, an overlay and the list of a combo box are no menus
    for to in [own, To::System] {
        assert_eq!(may(&[win(6, 24), win(6, 1000), win(5, 0), win(5, 0)], to, false), Ok(()));
        refused(may(&[ours.clone(), win(5, 0)], to, false), "press its line");
        assert_eq!(may(&[ours.clone(), win(5, 0)], to, true), Ok(()));
        assert_eq!(may(&[], to, true), Err(Fail::LookAgain), "not known");
    }
    // a key to one process does not reach the menu of another one; a key of the system does, Escape too
    for esc in [false, true] {
        assert_eq!(may(&[other.clone(), win(5, 0)], own, esc), Ok(()));
        refused(may(&[other.clone(), win(5, 0)], To::System, esc), "of another app");
    }
    for (k, esc) in [("escape", true), ("esc", true), ("shift+escape", false), ("cmd+escape", false), ("enter", false), ("space", false), ("down", false)] {
        assert_eq!(parse_combo(k).is_some_and(|c| is_esc(&c)), esc, "{k}");
    }
}

#[test]
fn a_window_nobody_knows_is_not_skipped_at_a_point() {
    let win = |wid: u32, pid: i32| ax::CgWin { title: String::new(), wid, pid, layer: 0, alpha: 1.0, frame: [10.0, 10.0, 50.0, 50.0] };
    let shown = [win(30, 5), win(10, 5), win(20, 6)];
    let owners = |n: &[u32], shown: &[ax::CgWin]| owners(n, shown, (20.0, 20.0));
    assert_eq!(owners(&[20, 10, 30], &shown), [6, 5, 5], "the order of the click, not of the list");
    assert_eq!(owners(&[99, 10], &shown), [STRANGER, 5]);
    assert_eq!(owners(&[10, 99], &shown), [5, STRANGER]);
    assert!(owners(&[], &shown).is_empty());
    assert_eq!(super::owners(&[20, 10], &shown, (20.0, 60.0)), [STRANGER, STRANGER], "macOS looked at another point");
}

#[test]
fn an_app_is_not_opened_after_a_stop() {
    let d = MacDriver::new();
    let app = AppId { name: "None".into(), id: "x.practorum.no-such-app".into(), pid: 0, started: 0 };
    let t = d.target(&app, &Act::Open).unwrap();
    d.release(&app);
    assert_eq!(d.act(&app, &Act::Open, &t, false), Err(stopped()));
    assert!(d.notes().is_empty(), "and no note is left for the next one");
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

/// A layout from what its keys type plain, with Shift, with Command and with both; "~": nothing.
fn layout(states: [&str; 4]) -> Layout {
    Layout::of(|code, i| states[i].chars().nth(code.into()).filter(|c| *c != '~').map(String::from).unwrap_or_default())
}

#[test]
fn a_key_comes_out_as_the_one_that_was_named_or_not_at_all() {
    const US: &str = "asdfhgzxcv§bqweryt123465=97-80]ou[ip~lj'k;\\,/nm.~~`";
    const FRENCH: &str = "qsdfhgwxcv@bazeryt&é\"'§(-çè)!à$ou~ip~ljùkm~;=n,:~~<";
    const FRENCH_SHIFT: &str = "QSDFHGWXCV#BAZERYT123465_97°80*OU~IP~LJ%KM£.+N?/~~>";
    const BULGARIAN: &str = "ьяаогжюйъэ§ф,уеищш123465.97-80;дкцсз~втчнм(рбхпл~~~";
    let us = layout([US, "ASDFHGZXCV±BQWERYT!@#$^%+(&_*)}OU{IP~LJ\"K:|<?NM>~~~", US, US]);
    let french = layout([FRENCH, FRENCH_SHIFT, FRENCH, FRENCH_SHIFT]);
    let bulgarian = layout([BULGARIAN, BULGARIAN, US, &US.to_uppercase()]);
    let dvorak = layout(["aoeudi;qjk§x',.pfy123465]97[80=rg/cl~nh-ts\\wzbmv~~`", "", US, US]);
    let key = |l: &Layout, k: &str| stroke(&parse_combo(k).unwrap(), Some(l), Instant::now()).map(|s| s.code);
    for (l, k, code) in [(&us, "cmd+a", 0), (&french, "cmd+a", 12), (&french, "cmd+w", 6), (&french, "cmd+z", 13), (&french, "cmd+shift+z", 13),
                         (&bulgarian, "cmd+w", 13), (&bulgarian, "cmd+shift+z", 6), (&dvorak, "cmd+w", 13), (&dvorak, "cmd+s", 1)] {
        assert_eq!(key(l, k), Ok(code), "{k}");
    }
    // the plain "," of Bulgarian and "'" of this Dvorak are at the key that is ⌘Q there
    assert_eq!((key(&bulgarian, "cmd+,"), key(&dvorak, "cmd+'")), (Ok(43), Ok(39)));
    assert!(key(&french, "cmd+[").is_err() && key(&layout([US, US, "", ""]), "cmd+a").is_err(), "no place on a US keyboard in its stead");
    for k in ["ctrl+a", "alt+a", "cmd+alt+a", "cmd+ctrl+a"] {
        assert!(matches!(key(&us, k), Err(Fail::Other(_))), "{k}");
    }
    // changed after it was read, however long ago, or just now: not sent. `read`, `changed`: seconds ago
    let now = Instant::now();
    let ago = |s: u64| now - Duration::from_secs(s);
    let sent = |k: &str, read, changed: Option<u64>| stroke(&parse_combo(k).unwrap(), Some(&us), ago(read)).unwrap().still(changed.map(ago));
    assert_eq!(sent("cmd+a", 3, Some(2)), Err(Fail::LookAgain), "the checks before the key took long");
    assert_eq!(sent("cmd+a", 0, Some(0)), Err(Fail::LookAgain), "the old one may have been read");
    assert_eq!((sent("cmd+a", 0, Some(2)), sent("cmd+a", 3, None)), (Ok(()), Ok(())));
    for k in ["cmd+left", "enter", "x", "shift+x"] {
        assert_eq!((sent(k, 3, Some(2)), sent(k, 0, Some(0))), (Ok(()), Ok(())), "{k} goes by no layout");
    }
    // not known: refused, and said so; a key with a name and one that brings its text need no layout
    let blind = |k: &str| stroke(&parse_combo(k).unwrap(), None, now);
    assert!(matches!(blind("cmd+a"), Err(Fail::Other(w)) if w.contains("layout could not be read") && w.contains("nothing was done")));
    assert_eq!(blind("alt+left").unwrap().code, 123);
    assert_eq!(blind("shift+x").unwrap(), Stroke { code: 0, flags: ax::SHIFT, text: Some(vec![88]), read: None });
    assert_eq!((key(&us, "x"), key(&bulgarian, "x"), key(&french, "é")), (Ok(7), Ok(7), Ok(19)));
}

#[test]
fn a_layout_that_cannot_be_read_in_time_is_not_known() {
    // no app loop runs here, so nobody answers
    let t = Instant::now();
    assert_eq!(ax::layout(Duration::from_millis(50)), None);
    assert!(t.elapsed() < Duration::from_secs(1));
    let k = parse_combo("cmd+a").unwrap();
    assert!(matches!(stroke_now(&k), Err(Fail::Other(_))) && t.elapsed() < Duration::from_secs(3));
}

/// Every layout of this Mac, read without choosing it: ⌘ with each character gives that character, or nothing is pressed.
#[test]
fn on_every_layout_a_command_key_is_the_named_one_or_refused() {
    let Some(all) = ax::installed("desk::mac::tests::on_every_layout_a_command_key_is_the_named_one_or_refused") else { return };
    let allowed = |c: char, shift: bool| if shift { c == 'z' } else { "cvxasfwtnlrz".contains(c) };
    let (mut sum, mut other) = ([0; 3], [0; 3]);
    for (id, l, source) in &all {
        let mut n = [0; 3];   // right, refused, wrong
        for (c, shift) in ('!'..='~').filter(|c| !c.is_ascii_uppercase()).flat_map(|c| [(c, false), (c, true)]) {
            let combo = Combo { cmd: true, ctrl: false, alt: false, shift, key: c.into() };
            let i = match stroke(&combo, Some(l), Instant::now()) {
                // what macOS makes of exactly this key with exactly these flags
                Ok(s) => if ax::comes_out(source, s.code, s.flags).to_lowercase() == c.to_string() { 0 } else { 2 },
                Err(_) => 1,
            };
            (if allowed(c, shift) { &mut n } else { &mut other })[i] += 1;
        }
        println!("{id}: {} right, {} refused, {} wrong", n[0], n[1], n[2]);
        n.iter().zip(&mut sum).for_each(|(n, s)| *s += n);
    }
    println!("{} layouts; allowed keys {sum:?}, all other characters {other:?}", all.len());
    assert!(all.len() > 100 && sum[0] > sum[1] && sum[2] + other[2] == 0, "{sum:?} {other:?}");
}

#[test]
fn a_program_that_hangs_is_killed() {
    let t = Instant::now();
    assert!(run("/bin/sleep", &["30"], Duration::from_millis(200), &NEVER).is_err());
    assert!(t.elapsed() < Duration::from_secs(3));
    assert!(run("/usr/bin/true", &[], Duration::from_secs(5), &NEVER).is_ok());
    assert!(run("/usr/bin/false", &[], Duration::from_secs(5), &NEVER).is_err());
    assert!(run("/no/such/program", &[], Duration::from_secs(5), &NEVER).is_err());
}

// ---------- live: PRACTORUM_LIVE_MAC=1, or =mouse for the one that takes the real pointer and the front ----------
// Builds its own app from tests-live/desk-app.swift, uses nothing but that app, and leaves nothing running or on disk.

const SECRET: &str = "open-sesame-42";

struct TestApp {
    dir: PathBuf,
    id: String,
    /// One at a time: they have the same name and stand at the same place.
    _alone: MutexGuard<'static, ()>,
}

impl TestApp {
    fn build() -> TestApp {
        static ONE: Mutex<()> = Mutex::new(());
        let _alone = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let id = format!("test.desk.p{}", std::process::id());
        // not in the temp folder: macOS does not list an app there as installed, so Act::Open could not start it
        let app = TestApp { dir: PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).join(&id), id, _alone };
        let bin = app.bundle().join("Contents/MacOS");
        std::fs::create_dir_all(&bin).unwrap();
        guard(&app.dir);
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
    fn launch(&self, args: &[&str]) -> AppId {
        let old: Vec<i32> = copies(&self.id).iter().map(|a| a.pid).collect();
        let bundle = self.bundle();
        run("/usr/bin/open", &[&["-g", "-n", bundle.to_str().unwrap(), "--args"], args].concat(), PROGRAM, &NEVER).unwrap();
        let mut app = None;
        wait(PROGRAM, || { app = copies(&self.id).into_iter().find(|a| !old.contains(&a.pid)); app.is_some() });
        let app = app.expect("it runs");
        shown(&app);
        app
    }
    fn quit(&self) {
        // by the folder: the system's list of running apps comes late now and then
        let _ = Command::new("/usr/bin/pkill").args(["-KILL", "-f"]).arg(self.bundle()).status();
        wait(PROGRAM, || copies(&self.id).is_empty());
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        self.quit();
        let lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
        let _ = run(lsregister, &["-u", self.bundle().to_str().unwrap()], PROGRAM, &NEVER);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Nothing stays behind when the test itself is killed: a process of its own waits for that, ends everything that was
/// started from the folder or on it (the compiler, the app, also one that was stopped) and removes the folder.
fn guard(dir: &std::path::Path) {
    use std::os::unix::process::CommandExt;
    let wait = "while [ -d \"$2\" ]; do kill -0 $1 || { pkill -CONT -f \"$2\"; pkill -KILL -f \"$2\"; sleep 1; rm -rf \"$2\"; }; sleep 0.3; done";
    Command::new("/bin/sh").args(["-c", wait, "sh", &std::process::id().to_string()]).arg(dir)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn().unwrap();
}

fn shown(app: &AppId) {
    assert!(wait(PROGRAM, || ax::windows().iter().any(|w| w.pid == app.pid && (0..20).contains(&w.layer))), "its window shows");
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
    w.els("AXChildren").iter().find(|e| e.text("AXIdentifier").as_deref() == Some("what happened")).and_then(|e| e.text("AXValue")).unwrap()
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
    let app = t.launch(&[]);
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

    // a text area that does not say its description, as in TextEdit; only a press of it is not known to be safe
    let plain = s.controls.iter().find(|c| c.role == "AXTextArea" && c.name.is_empty() && c.frame[0] < 400.0).unwrap();
    let judged = |act: &Act| { let t = d.target(&app, act).unwrap(); let r = risk(act, &t, Effect::None, &app.id); println!("{act:?}: {r:?}, {t:?}"); r };
    assert!(!plain.can_press && matches!(judged(&middle(plain)), Risk::Unsure(_)), "{plain:?}");
    done(Act::SetText(plain.id.clone(), "one".into()), "");
    done(Act::Type(" twož".into()), "");
    done(Act::Key("backspace".into()), "");
    done(Act::Key("shift+x".into()), "");
    assert_eq!(text(), "one twoX");
    let typed = d.target(&app, &Act::Type("x".into())).unwrap();
    assert_eq!(typed.control.as_ref().unwrap().id, plain.id);
    assert_eq!(risk(&Act::Type("x".into()), &typed, Effect::None, &app.id), Risk::Plain);

    // the same area inside something that is pressed
    for (name, risky) in [("Quiet", false), ("Labelled", true), ("Hinted", true), ("Numbered", true)] {
        let c = pick(&s, name);
        let point = Act::Click(c.frame[0] + 20.0, c.frame[1] + 10.0);   // beside the area
        for act in [press_of(&s, name), point] {
            let r = judged(&act);
            assert!(if risky { matches!(r, Risk::Risky(_)) } else { matches!(r, Risk::Unsure(_)) }, "{name} {act:?}: {r:?}");
        }
    }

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
    let tiny = MacDriver { max_nodes: 3, ..MacDriver::new() };
    tiny.see(&app).unwrap();
    assert!(matches!(tiny.target(&app, &Act::Key("enter".into())), Err(Fail::Other(_))), "a dialog that is not read whole");
    assert_eq!(d.target(&app, &press_of(&s, "Count")).unwrap().dialog, target.dialog, "open in the window");
    assert_eq!(d.target(&app, &middle(sheet)).unwrap(), target, "the same control by its place");
    let enter = d.target(&app, &Act::Key("enter".into())).unwrap();
    assert_eq!(enter.dialog, target.dialog, "the button is no part of what the dialog says");
    assert_eq!(enter.default.as_ref().unwrap().name, "Delete", "what Return would press");
    assert!(matches!(risk(&Act::Key("enter".into()), &enter, Effect::None, "com.apple.TextEdit"), Risk::Risky(_)), "{enter:?}");
    done(Act::Press(pick(&s, "Cancel").id.clone()), "Kept");

    // with no dialog open Return has a button too
    let s = d.see(&app).unwrap();
    let enter = d.target(&app, &Act::Key("enter".into())).unwrap();
    assert_eq!((enter.dialog.as_str(), enter.default.as_ref().unwrap().name.as_str()), ("", "Count"));
    assert_eq!(d.target(&app, &press_of(&s, "Count")).unwrap().default, None, "a press does not press Return");

    // a sheet with no text is still an open dialog
    done(press_of(&s, "Bare sheet"), "a sheet");
    let close = d.see(&app).unwrap();
    let t1 = d.target(&app, &press_of(&close, "Close")).unwrap();
    assert_eq!(t1.dialog, NO_DIALOG_TEXT);
    assert!(matches!(risk(&press_of(&close, "Close"), &t1, Effect::None, &app.id), Risk::Unsure(_)));
    done(press_of(&close, "Close"), "Closed");

    // a point on a label inside something pressable: both are judged
    let s = d.see(&app).unwrap();
    let card = middle(pick(&s, "Open"));
    let t1 = d.target(&app, &card).unwrap();
    println!("{t1:?}");
    assert_eq!(t1.control.as_ref().unwrap().name, "Open");
    assert_eq!(t1.under.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Delete everything"]);
    assert!(matches!(risk(&card, &t1, Effect::None, &app.id), Risk::Risky(_)));
    done(card, "Card opened");
    let by_id = d.target(&app, &press_of(&s, "Open")).unwrap();
    assert_eq!(by_id.under.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Delete everything"], "also without a point");
    assert!(matches!(risk(&press_of(&s, "Open"), &by_id, Effect::None, &app.id), Risk::Risky(_)));
    // Space and Return press what has the focus; a letter does not
    let held = Ax::app(app.pid).unwrap().el("AXFocusedUIElement").unwrap();
    d.notes().values().flat_map(|n| &n.controls).find(|(c, _)| c.name == "Open").unwrap().1.set_flag("AXFocused", true);
    for (act, count) in [(Act::Key("space".into()), 1), (Act::Key("enter".into()), 1), (Act::Type("a b".into()), 1), (Act::Type("ab".into()), 0)] {
        let t1 = d.target(&app, &act).unwrap();
        assert_eq!((t1.control.as_ref().unwrap().name.as_str(), t1.under.len()), ("Open", count), "{act:?}");
        assert_eq!(matches!(risk(&act, &t1, Effect::None, &app.id), Risk::Risky(_)), count > 0, "{act:?}");
    }
    held.set_flag("AXFocused", true);
    let point = d.target(&app, &middle(s.controls.iter().find(|c| c.secure).unwrap())).unwrap();
    assert!(point.control.unwrap().secure && point.under.is_empty());

    let s = d.see(&app).unwrap();
    // a label that changes all the time is no proof, and a field that keeps something else is not done
    assert_eq!(go(&d, &app, &press_of(&s, "Nothing")), Ok(Outcome::NotKnown));
    assert_eq!(go(&d, &app, &Act::SetText(pick(&s, "Loud").id.clone(), "quiet".into())), Ok(Outcome::NotKnown));
    assert_eq!(Ax::app(app.pid).unwrap().el("AXFocusedUIElement").unwrap().text("AXValue").as_deref(), Some("QUIET"));

    // what was typed changes the button Return presses: the line break is not typed
    let notes = pick(&s, "Notes").id.clone();
    done(Act::SetText(notes.clone(), "".into()), "Notes has 0");
    let r = go(&d, &app, &Act::Type("switch\nmore".into()));
    assert_eq!(r, Err(Fail::Partly("another button would take Return".into(), Some((6, 11)))));
    assert_eq!(text(), "switch");
    done(Act::SetText(notes.clone(), "".into()), "Notes has 0");

    // a refused act changes nothing, the focus neither
    let focus = || Ax::app(app.pid).unwrap().el("AXFocusedUIElement");
    let (was, set) = (focus(), Act::SetText(pick(&s, "Report name").id.clone(), "x".into()));
    let mut other = d.target(&app, &set).unwrap();
    other.dialog = "a dialog that has closed".into();
    assert_eq!(d.act(&app, &set, &other, false), Err(Fail::LookAgain));
    assert!(mouse(Act::Press(pick(&s, "Notes").id.clone()), false));
    assert!(was.is_some() && focus() == was);

    // not all of the window was read: that is said, asked about, and only what can be read back is done
    let short = MacDriver { max_nodes: 8, ..MacDriver::new() };
    let part = short.see(&app).unwrap();
    assert!(part.left_out && !s.left_out);
    let press = press_of(&part, "Count");
    let t1 = short.target(&app, &press).unwrap();
    assert!(t1.partial && matches!(risk(&press, &t1, Effect::None, &app.id), Risk::Unsure(_)));
    assert_eq!(short.act(&app, &press, &t1, false), Ok(Outcome::NotKnown));
    assert!(label(&app).starts_with("Pressed"));
    done(Act::SetText(notes, "y".into()), "Notes has 1");
    assert_eq!(go(&short, &app, &Act::Type("x".into())), Ok(Outcome::Done), "the field itself shows it");

    // a second copy covers the first; the first hangs; the second still answers
    let other = t.launch(&[]);
    assert!(d.see(&app).unwrap().covered, "both open at the same place");
    // opening one of them reaches neither: macOS would pick one
    for one in [&app, &other] {
        assert_eq!(go(&d, one, &Act::Open), Ok(Outcome::AlreadyOpen));
    }
    assert_eq!(go(&d, &AppId { started: 1, ..app.clone() }, &Act::Open), Err(Fail::LookAgain));
    Ax::app(other.pid).unwrap().set_flag("AXHidden", true);
    let windows = || ax::windows().iter().map(|w| w.pid).filter(|p| [app.pid, other.pid].contains(p)).collect::<Vec<_>>();
    assert!(wait(Duration::from_secs(2), || windows() == [app.pid]), "it is hidden");
    assert!(matches!(go(&d, &other, &Act::Open), Err(Fail::Other(why)) if why.contains("more than one copy")));
    sleep(Duration::from_millis(500));
    assert_eq!(windows(), [app.pid], "nothing was opened");
    Ax::app(other.pid).unwrap().set_flag("AXHidden", false);
    shown(&other);
    assert_eq!(windows(), [other.pid, app.pid], "the second one still covers the first");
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
    assert_eq!(go(&d, &app, &Act::Open), Err(Fail::LookAgain));
    assert!(copies(&t.id).is_empty(), "and no new one was started");
    let off = d.resolve(&t.id).expect("installed");
    assert_eq!((off.pid, off.started), (0, 0));
    assert!(matches!(d.see(&off), Err(Fail::Other(_))));
    assert_eq!(go(&d, &off, &Act::Open), Ok(Outcome::Done));
    let app = d.resolve(&t.id).unwrap();
    shown(&app);
    assert!(app.pid > 0 && app.started > 0);
    assert_eq!(d.target(&app, &press_of(&s, "Count")), Err(Fail::LookAgain), "an id of the old process");
    assert!(d.see(&app).is_ok());

    // an act after Stop does not start a new session
    let press = Act::Key("left".into());
    let old = d.target(&app, &press).unwrap();
    d.release(&app);
    assert_eq!(d.act(&app, &press, &old, false), Err(Fail::Other("stopped".into())));
    assert!(d.notes().is_empty(), "nothing is remembered of a session that ended or a process that is gone");

    // Stop while it types
    d.see(&app).unwrap();
    std::thread::scope(|x| {
        let typing = x.spawn(|| go(&d, &app, &Act::Type("x".repeat(2000))));
        sleep(Duration::from_millis(1500));
        let t = Instant::now();
        d.release(&app);
        assert!(matches!(typing.join().unwrap(), Err(Fail::Partly(why, Some((1.., 2000)))) if why == "stopped"));
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    });

    assert_eq!(d.front().as_ref(), Some(&front), "the app in front is the same");
    println!("the pointer was still during {} of {} acts", still.get(), acts.get());
    assert_eq!(ax::POINTER_USED.load(Relaxed), 0, "nothing here may move the pointer");
    // the user or another program may move it meanwhile, with nothing to tell that apart by; an act would do it every time
    assert!(still.get() * 3 >= acts.get(), "the pointer moved during most acts; run it again when nobody uses the mouse");
}

// ---------- live in a web engine: PRACTORUM_LIVE_MAC=chrome, or =electron with PRACTORUM_ELECTRON=<path of Electron.app> ----------

const PAGE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests-live/page.html");
const HEADER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests-live/header.html");

/// A browser of our own with its own empty profile, known by its process and never by its name: the user's may run too.
struct Web {
    app: AppId,
    dir: PathBuf,
    /// The app that was in front before.
    front: AppId,
}

impl Web {
    fn start(bundle: &str, id: &str, args: &[&str]) -> Web {
        let front = MacDriver::new().front().expect("an app in front");
        let dir = std::env::temp_dir().join(format!("practorum-desk-web-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("profile")).unwrap();
        guard(&dir);
        // what the Electron copy runs
        std::fs::write(dir.join("package.json"), r#"{"name":"desk-test","main":"main.js"}"#).unwrap();
        std::fs::write(dir.join("main.js"), format!("const {{ app, BrowserWindow }} = require('electron')\n\
            app.whenReady().then(() => new BrowserWindow({{ x: 60, y: 60, width: 620, height: 640, show: false, alwaysOnTop: true }}))\n\
            app.on('browser-window-created', (_, w) => {{ w.loadFile({PAGE:?}); w.showInactive() }})\n")).unwrap();
        let profile = format!("--user-data-dir={}", dir.join("profile").display());
        // no question about the keychain
        let args = [&["-g", "-n", "-a", bundle, "--args", &profile, "--use-mock-keychain"], args].concat();
        let args: Vec<String> = args.iter().map(|a| a.replace("{dir}", &dir.to_string_lossy())).collect();
        run("/usr/bin/open", &args.iter().map(String::as_str).collect::<Vec<_>>(), PROGRAM, &NEVER).unwrap();
        let ours = || copies(id).into_iter().find(|a| {
            let out = Command::new("/bin/ps").args(["-ww", "-o", "command=", "-p", &a.pid.to_string()]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).contains(&profile)
        });
        assert!(wait(Duration::from_secs(20), || ours().is_some()), "the browser started");
        let web = Web { app: ours().unwrap(), dir, front };
        shown(&web.app);
        web
    }
    /// What the page itself says happened last.
    fn says(&self) -> String {
        Ax::app(self.app.pid).unwrap().els("AXWindows").first().and_then(|w| w.text("AXTitle")).unwrap_or_default()
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        unsafe { libc::kill(self.app.pid, libc::SIGKILL) };
        wait(PROGRAM, || ax::started(self.app.pid) != Some(self.app.started));
        // its helpers write for a moment longer
        wait(PROGRAM, || std::fs::remove_dir_all(&self.dir).is_err() && !self.dir.exists());
    }
}

/// Every act of the list, next to what the page says about it. A Done the page does not confirm is a failure.
fn acts_in_a_page(web: &Web, flag: &str) {
    let d = MacDriver::new();
    assert!(!d.locked(), "unlock the screen first");
    let app = &web.app;
    let t = Instant::now();
    let first = d.see(app).unwrap();
    println!("the first look took {:?}, {} controls", t.elapsed(), first.controls.len());
    first.controls.iter().for_each(|c| println!("{c:?}"));
    // Chrome brings itself forward when it starts, whatever `open` says
    if wait(Duration::from_secs(1), || d.front().is_some_and(|f| f.pid == app.pid)) {
        d.activate(&web.front).unwrap();
        println!("it came forward when it started and the old app is put back");
    }
    sleep(Duration::from_secs(1));
    let row = |what: &str, act: &Act, want: &str| {
        let (was, t) = (web.says(), Instant::now());
        let r = go(&d, app, act);
        let took = t.elapsed();
        let happened = wait(Duration::from_millis(1500), || web.says() != was && web.says().starts_with(want));
        println!("| {what} | {r:?} | {} | {took:.1?} |", web.says());
        if let Err(Fail::LookAgain) = r { println!("    target now: {:?}", d.target(app, act)) }
        assert!(r != Ok(Outcome::Done) || happened, "{what}: Done, and the page says {:?}", web.says());
        assert!(r.is_ok(), "{what}: refused, {r:?}");
        assert_ne!(d.front().map(|f| f.pid), Some(app.pid), "{what}: it came to the front");
    };
    let s = d.see(app).unwrap();
    println!("covered by the user's window: {}, left out: {}", s.covered, s.left_out);
    row("press", &press_of(&s, "Count"), "pressed 1");
    row("set text", &Act::SetText(pick(&s, "Report name").id.clone(), "Report 12 žćš".into()), "field: Report 12 žćš");
    row("set text, several lines", &Act::SetText(pick(&s, "Notes").id.clone(), "one\ntwo".into()), "notes: one|two");
    row("type", &Act::Type(" aé👩‍💻".into()), "notes: one|two aé👩‍💻");
    row("type a line break", &Act::Type("x\ny".into()), "notes: one|two aé👩‍💻x|y");
    row("key", &Act::Key("backspace".into()), "notes: one|two aé👩‍💻x|");
    row("set text in the password field", &Act::SetText(s.controls.iter().find(|c| c.secure).unwrap().id.clone(), "abc".into()), "password has 3");
    row("press a button that does nothing", &press_of(&s, "Nothing"), "nothing at all");
    // a row with no name of its own that says "Item Delete"
    let item = Act::Press(s.controls.iter().find(|c| c.role == "AXGroup" && c.can_press).unwrap().id.clone());
    let target = d.target(app, &item).unwrap();
    println!("the row says {:?}", target.under.iter().map(|c| &c.name).collect::<Vec<_>>());
    assert!(matches!(risk(&item, &target, Effect::None, &app.id), Risk::Risky(_)));
    row("press a row", &item, "item");
    d.notes().values().flat_map(|n| &n.controls).find(|(c, _)| Act::Press(c.id.clone()) == item).unwrap().1.set_flag("AXFocused", true);
    sleep(Duration::from_millis(300));
    let space = Act::Key("space".into());
    let target = d.target(app, &space).unwrap();
    println!("Space on the row: {:?}, under {:?}, {:?}", target.control, target.under.iter().map(|c| &c.name).collect::<Vec<_>>(),
             risk(&space, &target, Effect::None, &app.id));
    // a chat field: empty again once it was sent
    let chat = Act::SetText(pick(&s, "Message").id.clone(), "".into());
    println!("the chat field gets the focus: {:?}", go(&d, app, &chat));
    let r = go(&d, app, &Act::Type("hello there\n".into()));
    println!("| type and send | {r:?} | {} | |", web.says());
    assert!(wait(Duration::from_millis(1500), || web.says().starts_with("sent: hello there")), "{}", web.says());
    assert_eq!(r, Ok(Outcome::NotKnown), "sent, and the field is as empty as before");
    let area = s.controls.iter().find(|c| c.role == "AXWebArea").unwrap().id.clone();
    row("scroll the page", &Act::Scroll(Some(area), Dir::Down, 2), "scrolled");
    row("scroll", &Act::Scroll(None, Dir::Up, 3), "scrolled");
    let s = d.see(app).unwrap();
    row("open the dialog", &press_of(&s, "Remove report"), "asked");
    println!("| an id from an older look | {:?} | | |", d.target(app, &press_of(&first, "Count")));
    assert_eq!(d.target(app, &press_of(&first, "Count")), Err(Fail::LookAgain));
    let s = d.see(app).unwrap();
    let ok = press_of(&s, "OK");
    let target = d.target(app, &ok).unwrap();
    println!("the dialog: {target:?}");
    assert!(target.dialog.contains("Delete Report 12? This cannot be undone."));
    assert!(matches!(risk(&ok, &target, Effect::None, &app.id), Risk::Risky(_)));
    row("OK in the dialog", &ok, "deleted");

    // covered by a window of the test
    let t = TestApp::build();
    let w = Ax::app(app.pid).unwrap().els("AXWindows").remove(0).frame();
    let cover = [w[0] - 10.0, w[1] - 10.0, w[2] + 20.0, w[3] + 20.0].map(|n| n.to_string());
    let cover = ["cover", &cover[0], &cover[1], &cover[2], &cover[3]];
    t.launch(&cover);
    let s = d.see(app).unwrap();
    assert!(s.covered && !s.no_page);
    row("press, covered", &press_of(&s, "Count"), "pressed 2");
    row("set text, covered", &Act::SetText(pick(&s, "Report name").id.clone(), "covered".into()), "field: covered");
    row("press a button that does nothing, covered", &press_of(&s, "Nothing"), "nothing at all");
    drop(t);

    let s = d.see(app).unwrap();
    row("open 5000 rows", &press_of(&s, "Rows"), "rows");
    let t = Instant::now();
    let s = d.see(app).unwrap();
    println!("a look at 5000 rows took {:?}, left out: {}", t.elapsed(), s.left_out);
    let press = press_of(&s, "Count");
    println!("partial: {:?}", d.target(app, &press).map(|t| t.partial));
    row("press beside 5000 rows", &press, "pressed 3");
    row("set text beside 5000 rows", &Act::SetText(pick(&s, "Report name").id.clone(), "rows".into()), "field: rows");

    let ax = Ax::app(app.pid).unwrap();
    // Electron says "false" for its flag also while it is on, so see whether the page goes away
    fn page(el: &Ax) -> bool {
        el.text("AXRole").as_deref() == Some("AXWebArea") || el.els("AXChildren").iter().any(page)
    }
    let state = || (ax.flag(flag), page(&ax.els("AXWindows").remove(0)));
    let on = state();
    // loaded while it is covered
    let again = press_of(&d.see(app).unwrap(), "Load again");
    let t = TestApp::build();
    t.launch(&cover);
    println!("load again: {:?}", go(&d, app, &again));
    sleep(Duration::from_secs(1));
    let s = d.see(app).unwrap();
    println!("a page that loaded while covered: no page {}, {} controls, the page says {}", s.no_page, s.controls.len(), web.says());
    assert!(s.no_page && s.left_out && web.says().starts_with("ready"));
    drop(t);

    d.release(app);
    let off = wait(Duration::from_secs(3), || !state().1);
    println!("| release | {flag}, page readable: was {on:?}, is {:?} | | |", state());
    assert!(on.1 && state().0 != Some(true));
    println!("the page is no longer readable: {off}");

    // woken while it is covered
    let s = d.see(app).unwrap();
    let page = s.controls.iter().any(|c| c.role == "AXWebArea");
    println!("a new session: covered {}, the page is there {page}, left out {}", s.covered, s.left_out);
    assert!(page || (s.left_out && s.no_page == s.covered));
    d.release(app);
}

#[test]
fn live_chrome_with_its_own_profile() {
    if !live("chrome") {
        return;
    }
    let web = Web::start("/Applications/Google Chrome.app", "com.google.Chrome", &["--no-first-run", "--no-default-browser-check",
        "--disable-sync", "--disable-background-networking", "--window-position=60,60", "--window-size=620,640", &format!("file://{PAGE}")]);
    acts_in_a_page(&web, "AXEnhancedUserInterface");
}

#[test]
fn live_electron() {
    if !live("electron") {
        return;
    }
    let Some(bundle) = std::env::var("PRACTORUM_ELECTRON").ok().filter(|p| std::path::Path::new(p).exists()) else {
        println!("skipped: PRACTORUM_ELECTRON names no Electron.app");
        return;
    };
    let web = Web::start(&bundle, "com.github.Electron", &["{dir}"]);
    acts_in_a_page(&web, "AXManualAccessibility");
}

fn press_of(s: &Seen, name: &str) -> Act {
    Act::Press(pick(s, name).id.clone())
}

/// Keys of the user go to an open menu too, so one is opened only in a pause, and the test app closes it when they type or click.
#[test]
fn live_while_a_menu_is_open_only_its_lines_and_escape_work() {
    if !live("1") {
        return;
    }
    let d = MacDriver::new();
    assert!(!d.locked(), "unlock the screen first");
    let t = TestApp::build();
    let app = t.launch(&["menus"]);
    let menu = || ax::windows().iter().any(|w| w.pid == app.pid && w.layer == ax::MENU);
    let moment = Duration::from_secs(2);
    let element = |name: &str| d.notes().values().flat_map(|n| &n.controls).find(|(c, _)| c.name == name).unwrap().1.clone();   // a combo box comes before its button
    let pause = || {
        let quiet = || [1, 3, 10].into_iter().all(|e| ax::since(e).is_some_and(|t| t > Duration::from_secs(10)));   // the buttons, a key
        assert!(wait(Duration::from_secs(600), quiet), "run it again when nobody types");
    };
    // a button that opens one is pressed as an agent does it. The text area opens its own as after a right click: an agent has no
    // such act, and the focus stays in the text
    let open = |name: &str| {
        let s = d.see(&app).unwrap();
        let notes = element("Notes");
        notes.set_flag("AXFocused", true);
        if name == "Notes" {
            assert_eq!(notes.perform("AXShowMenu"), 0);
        } else {
            let t = Instant::now();
            assert_eq!(go(&d, &app, &press_of(&s, name)), Ok(Outcome::Done), "{name}");
            println!("{name}: the press came back after {:?}", t.elapsed());
        }
        assert!(wait(moment, menu), "{name}: its menu is open");
    };
    let key = |k: &str| Act::Key(k.into());
    for name in ["Pop-up", "Pull-down", "More", "Notes"] {
        pause();
        d.see(&app).unwrap();
        element(name).set_flag("AXFocused", true);   // as a press does
        let typed = d.target(&app, &Act::Type("d ".into())).unwrap();
        open(name);
        let before = label(&app);
        for act in [Act::Type("d".into()), Act::Type("d ".into()), key("space"), key("enter"), key("down"), key("shift+x"), key("shift+escape")] {
            let r = d.target(&app, &act);
            assert!(matches!(&r, Err(Fail::Other(w)) if w.contains("a menu is open")), "{name} {act:?}: {r:?}");
        }
        // it opened after the question
        let r = d.act(&app, &Act::Type("d ".into()), &typed, false);
        assert!(matches!(&r, Err(Fail::Other(w)) if w.contains("a menu is open")) && menu(), "{name}: {r:?}");
        assert_eq!(label(&app), before, "{name}: nothing was chosen");
        assert!(go(&d, &app, &key("escape")).is_ok());
        assert!(wait(moment, || !menu()), "{name}: closed");
        assert_eq!(label(&app), before, "{name}: nothing was chosen");
        // its line is seen, judged by its own name, and pressed
        for (line, risky) in [("Archive", false), ("Delete all", true)] {
            open(name);
            let s = d.see(&app).unwrap();
            let press = press_of(&s, line);
            let t = d.target(&app, &press).unwrap();
            assert_eq!(t.control.as_ref().unwrap().name, line);
            assert_eq!(matches!(risk(&press, &t, Effect::None, &app.id), Risk::Risky(_)), risky, "{name} {line}: {t:?}");
            assert!(d.act(&app, &press, &t, false).is_ok());
            assert!(wait(moment, || label(&app) == format!("Chose {line}") && !menu()), "{name} {line}: {}", label(&app));
        }
    }
    // the list of a combo box is no menu: what is typed goes to the field with the focus, as it is judged. Return goes to the list
    pause();
    let of_app = || ax::windows().iter().filter(|w| w.pid == app.pid).count();
    for (name, role) in [("Notes", "AXTextArea"), ("Combo", "AXComboBox")] {
        let s = d.see(&app).unwrap();
        let (text, combo) = (element(name), element("Combo"));
        text.set_flag("AXFocused", true);
        let button = s.controls.iter().find(|c| c.name == "Combo" && c.role == "AXButton").unwrap();
        go(&d, &app, &Act::Press(button.id.clone())).unwrap();
        assert!(wait(moment, || of_app() == 2) && !menu(), "its list is open");
        let was = combo.text("AXValue").unwrap_or_default();
        let t1 = d.target(&app, &Act::Type("d".into())).unwrap();
        assert_eq!(t1.control.as_ref().unwrap().role, role);
        assert_eq!(d.act(&app, &Act::Type("d".into()), &t1, false), Ok(Outcome::Done));
        for act in [key("down"), key("enter"), Act::Type("\n".into())] {
            let r = go(&d, &app, &act);
            println!("the list is open, the focus in {name}, {act:?}: {r:?}");
            if name == "Notes" && act != key("down") {
                assert!(matches!(&r, Err(Fail::Other(w)) if w.contains("list of another field")), "{act:?}: {r:?}");
                assert_eq!(combo.text("AXValue").unwrap_or_default(), was, "nothing was chosen");
            } else {
                assert!(r.is_ok(), "{name} {act:?}: {r:?}");
            }
        }
        if name == "Notes" {
            assert!(go(&d, &app, &key("escape")).is_ok() && wait(moment, || of_app() == 1), "closed");
        }
    }
    go(&d, &app, &key("escape")).unwrap();
    assert!(wait(moment, || of_app() == 1), "closed");
    // the list opens after the reading: a key, and a Return at the end of a text, look at it once more
    pause();
    d.see(&app).unwrap();
    let (notes, combo) = (element("Notes"), element("Combo"));
    let button = combo.els("AXChildren").into_iter().find(|e| e.actions().iter().any(|a| a == "AXPress")).unwrap();
    notes.set_flag("AXFocused", true);
    let was = combo.text("AXValue").unwrap_or_default();
    let o = d.enter(&app, false).unwrap();
    let mut lists = vec![];
    for act in [key("enter"), Act::Type("\n".into()), Act::Type(format!("{}\n", "x".repeat(150)))] {
        let found = d.find(&o, &act, &d.read(&o, &o.clock(READ)).unwrap(), &o.clock(READ)).unwrap();
        assert_eq!(found.lists.len(), 1, "{act:?}");
        let (way, stroke) = match &act {
            Act::Key(k) => { let c = parse_combo(k).unwrap(); let s = stroke_now(&c).unwrap(); (Way::Key(c), Some(s)) }
            _ => (Way::Type, None),
        };
        let text = notes.text("AXValue").unwrap_or_default();
        let long = matches!(&act, Act::Type(t) if t.len() > 1);
        let opens = || { button.perform("AXPress"); assert!(wait(moment, || combo.flag("AXExpanded") == Some(true)), "its list is open") };
        let r = std::thread::scope(|x| {
            if long {
                x.spawn(|| { assert!(wait(moment, || notes.text("AXValue").unwrap_or_default().len() > text.len() + 5)); opens() });
            } else {
                opens();
            }
            perform(&o, &act, &way, stroke.as_ref(), &found, false, To::Pid(app.pid))
        });
        println!("the list opened after the reading: {r:?}");
        let why = match &r {
            Err(Fail::Other(w)) if !long => w,
            Err(Fail::Partly(w, Some((n, _)))) => { assert_eq!(*n, if long { 150 } else { 0 }); w }
            _ => panic!("{act:?}: {r:?}"),
        };
        assert!(why.contains("list of another field"), "{why}");
        assert_eq!(combo.text("AXValue").unwrap_or_default(), was, "nothing was chosen");
        assert_eq!(notes.text("AXValue").unwrap_or_default().len(), text.len() + if long { 150 } else { 0 }, "and no line break came");
        go(&d, &app, &key("escape")).unwrap();
        assert!(wait(moment, || combo.flag("AXExpanded") != Some(true)), "closed");
        lists = found.lists;
    }
    assert_eq!(lists_closed(&lists, &o.clock(READ)), Ok(()));
    t.quit();
    assert!(lists_closed(&lists, &o.clock(READ)).is_err(), "one that cannot be read is not closed");
    assert_eq!(ax::POINTER_USED.load(Relaxed), 0, "nothing here may move the pointer");
}

#[test]
fn live_a_window_that_lets_clicks_through_is_not_over_a_point() {
    if !live("1") {
        return;
    }
    let d = MacDriver::new();
    assert!(!d.locked(), "unlock the screen first");
    let t = TestApp::build();
    let app = t.launch(&[]);
    let mut host = Host::start(&t.name());
    d.see(&app).unwrap();
    let [x, y, w, h] = ax_win(&d).frame;
    let spot = format!("{} {}", x + w / 2.0, y + h / 2.0);
    for kind in ["glass", "solid"] {
        let over = t.launch(&["cover", &x.to_string(), &y.to_string(), &w.to_string(), &h.to_string(), kind]);
        let listed = host.pids(&format!("listed {spot}"));
        let place = |app: &AppId| listed.iter().position(|p| *p == app.pid).expect("it is at that point");
        assert!(place(&over) < place(&app), "{kind}: it lies over the test window");
        let hit = host.pids(&format!("under {spot}"));
        let want = if kind == "glass" { vec![app.pid] } else { vec![over.pid, app.pid] };
        assert!(hit.starts_with(&want), "{kind}: {hit:?}, not {want:?}");
    }
}

#[test]
fn live_front_mode_uses_the_real_pointer_and_puts_it_back() {
    if !live("mouse") {
        return;
    }
    let d = MacDriver::new();
    assert!(!d.locked(), "unlock the screen first");
    let t = TestApp::build();
    let front = d.front().expect("an app in front");
    let app = t.launch(&[]);
    let mut host = Host::start(&t.name());
    d.see(&app).unwrap();
    let pad = ax_win(&d).frame[3] - 50.0;   // its middle is 50 points over the bottom of the window
    let mut act = |line: &str, said: &str| {
        let before = ax::pointer().unwrap();
        assert_eq!(host.say(&format!("front {line}")), "Ok(Done)");
        assert_eq!(label(&app), said, "{line}");
        let now = ax::pointer().unwrap();
        assert!((now.0 - before.0).hypot(now.1 - before.1) < 2.0, "{line}: the pointer is back: {before:?} {now:?}");
    };
    // each says something else than the one before it, so one that does not land is seen
    for _ in 0..10 {
        act(&format!("click 200 {pad}"), "Pad clicked");
        act("wheel Notes", "Wheel turned");
    }
    act("press Count", "Pressed 1");
    act("set first", "Notes has 5");
    act("key cmd+a", "Key a ⌘");   // the test app lets it do nothing
    act("type new", "Notes has 8");
    drop(host);
    drop(t);
    d.activate(&front).unwrap();
}

/// PRACTORUM_LIVE_MAC=chrome-mouse: takes the real pointer and the front for about a minute.
#[test]
fn live_the_real_pointer_presses_a_button_in_a_fixed_header_after_each_scroll() {
    if !live("chrome-mouse") {
        return;
    }
    let d = MacDriver::new();
    assert!(!d.locked(), "unlock the screen first");
    let web = Web::start("/Applications/Google Chrome.app", "com.google.Chrome", &["--no-first-run", "--no-default-browser-check",
        "--disable-sync", "--disable-background-networking", "--window-position=60,60", "--window-size=620,640", &format!("file://{HEADER}")]);
    let mut host = Host::start(&web.app.pid.to_string());
    for n in 1..=10 {
        assert_eq!(host.say("front page 1"), "Ok(Done)");
        assert_eq!(host.say("front press Count up"), "Ok(Done)");
        assert!(web.says().starts_with(&format!("pressed {n}")), "{}", web.says());
    }
    // another button lies over this one, which its box does not tell
    assert!(host.say("front press Under").contains("something else is at the middle"));
    assert!(web.says().starts_with("pressed 10"), "nothing was pressed: {}", web.says());
    drop(host);
    d.activate(&web.front).unwrap();
}
