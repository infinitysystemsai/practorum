// The arrow on the app where an agent acts, and the keys that stop it from any app.

use std::panic::catch_unwind;
use std::sync::atomic::AtomicUsize;
use std::sync::OnceLock;

use ::windows::Win32::UI::Input::KeyboardAndMouse::{LoadKeyboardLayoutW, RegisterHotKey, UnloadKeyboardLayout, UnregisterHotKey, KLF_NOTELLSHELL, MOD_ALT, MOD_CONTROL, VK_F9};
use serde_json::json;

use super::windows::CALL;
use super::acts::{act, id, lines, User};
use super::front::{user_does, work, Chat, ASIDE};
use super::*;
use crate::desk::hotkey;
use crate::desk::session::Desk;

/// The arrow, when it is on the screen.
fn arrow_now() -> Option<Win> {
    let me = std::process::id() as i32;
    windows::list().into_iter().find(|w| w.pid == me && w.see_through && w.class == "Static")
}

#[test]
fn the_arrow_is_only_a_sign() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("arrow", &[]);
    let app = test.app();
    let user_ = User::over(ASIDE);
    let w = window_of(&app);
    let (before, press) = (user(), Act::Press(id(&d, &app, "Count")));
    let b = bounds(w);
    let here = (b[0] + 20.0, b[1] + 40.0);
    let made = apart(CALL, move || match arrow::Arrow::new(here) {
        Err(e) => format!("{e:?}"),
        Ok(a) => format!("{:?}", windows::list().into_iter().find(|w| w.hwnd == a.0.0 as isize)),
    });
    say(&format!("    an arrow: {made:?}; at that point is {:?} of {w:#x}", windows::at(here).first()));
    for style in [WS_EX_LAYERED, WS_EX_LAYERED | WS_EX_TRANSPARENT, WS_EX_TRANSPARENT, WINDOW_EX_STYLE(0)] {
        for late in [false, true] {
            let r = apart(CALL, move || unsafe {
                let h = CreateWindowExW(style | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, ::windows::core::w!("STATIC"), None, WS_POPUP, 0, 0, 24, 24, None, None, None, None).unwrap();
                if late {
                    let _ = SetLayeredWindowAttributes(h, Default::default(), 200, LWA_ALPHA);
                    let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                }
                let r = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
                let _ = DestroyWindow(h);
                r.err()
            });
            say(&format!("    out of pictures with {:#x}, after it is shown {late}: {r:?}", style.0));
        }
    }
    let seen = std::thread::scope(|s| {
        let look = s.spawn(|| {
            let a = wait(10, arrow_now)?;
            let mut affinity = 0;
            unsafe { GetWindowDisplayAffinity(hwnd(a.hwnd), &mut affinity) }.unwrap();
            Some((a, affinity, user(), d.see(&app).unwrap()))
        });
        assert_eq!(act(&d, &app, &press), Ok(Outcome::Done));
        look.join().unwrap()
    });
    let (a, affinity, meanwhile, picture) = seen.expect("the arrow");
    let count = control(&picture, "Count").frame;
    let (from, scale) = (bounds(w), f64::from(dots()) / 96.0);
    let middle = (from[0] + count[0] + count[2] / 2.0, from[1] + count[1] + count[3] / 2.0);
    say(&format!("    the arrow is at {:?}, the middle of the button at {middle:?}, scale {scale}, affinity {affinity:#x}", a.frame));
    assert!((a.frame[0] + 4.0 * scale - middle.0).abs() <= 2.0 && (a.frame[1] + 4.0 * scale - middle.1).abs() <= 2.0 && a.frame[2] == 24.0 * scale);
    assert_eq!((affinity, a.tool, a.enabled), (0x11, true, true));
    assert_eq!((meanwhile, user()), (before, before), "the front, the focus and the pointer");
    assert!(!picture.covered);
    wait(3, || arrow_now().is_none().then_some(())).expect("it goes away by itself");

    // a click of the user goes through it. `live` may be slow, and then the arrow is gone
    let on = || Arc::new(AtomicBool::new(false));
    let through = wait(20, || {
        arrow::show(w, middle, on());
        wait(1, arrow_now)?;
        let n = lines(&test.log(), "pressed ").len();
        user_does(&format!("click {} {}", middle.0 + 2.0, middle.1 + 2.0));
        arrow_now()?;
        wait(2, || (lines(&test.log(), "pressed ").len() > n).then_some(()))
    });
    assert!(through.is_some(), "{}", test.log());

    // the end of a session takes it away, and over another window there is none
    wait(3, || arrow_now().is_none().then_some(())).unwrap();
    let ended = on();
    arrow::show(w, middle, ended.clone());
    wait(1, arrow_now).unwrap();
    ended.store(true, Relaxed);
    let (gone, ms) = timed(|| wait(1, || arrow_now().is_none().then_some(())));
    say(&format!("    it is gone {ms} ms after the end of the session"));
    assert!(gone.is_some() && ms < 500);
    place(user_.window, OVER);
    user_.in_front();
    arrow::show(w, middle, on());
    assert!(wait(1, arrow_now).is_none(), "on the app of the user");
}

static CHAT: OnceLock<Arc<Desk>> = OnceLock::new();
static PRESSED: AtomicUsize = AtomicUsize::new(0);

/// The keys belong to the main thread of an app, so this test is one.
#[test]
fn the_keys_stop_an_agent_from_any_app() {
    if !normal() {
        return;
    }
    let state = out().join("state");
    std::fs::create_dir_all(&state).unwrap();
    unsafe { std::env::set_var("PRACTORUM_STATE", &state) };
    let mut context = crate::context();
    context.config_mut().app.windows.clear();
    let app = tauri::Builder::default().any_thread().build(context).unwrap();
    hotkey::begin(app.handle(), || true, |_| {
        PRESSED.fetch_add(1, Relaxed);
        if let Some(d) = CHAT.get() {
            d.stop(None);
        }
    });
    std::thread::spawn(|| std::process::exit(if catch_unwind(stops_and_tells).is_ok() { 0 } else { 101 }));
    app.run(|_, _| ());
}

fn stops_and_tells() {
    let now = |want: &str, keys: &str| {
        let ok = wait(12, || { let s = hotkey::stop_keys(); (s["now"] == want && s["keys"] == keys).then_some(()) });
        say(&format!("    wanted {want} with {keys}: {}", hotkey::stop_keys()));
        assert!(ok.is_some(), "{want} {keys}");
    };
    now("works", "ctrl+alt+.");
    let test = work("keys", &[]);
    let app = test.app();
    let user = User::over(ASIDE);
    let chat = Chat::with(&app);
    let _ = CHAT.set(chat.0.clone());
    assert!(chat.asks("set_text", json!({ "id": chat.id("Notes"), "text": "" })).0.ok);
    let typed = || lines(&test.log(), "char 121").len();
    let (r, after) = std::thread::scope(|s| {
        let key = s.spawn(|| {
            wait(10, || (typed() > 20).then_some(())).expect("it types");
            assert_eq!(windows::front_window(), user.window);
            user_does("key 17 18 190");
            Instant::now()
        });
        let r = chat.asks("type", json!({ "app": app.id, "text": "y".repeat(2000) })).0;
        (r, key.join().unwrap().elapsed())
    });
    let n = typed();
    say(&format!("    the keys while another app is in front: the agent ends {after:?} later after {n} letters of 2000, with {:?}", r.text));
    assert!(r.stop && n < 2000 && after < Duration::from_secs(1) && PRESSED.load(Relaxed) == 1, "{}", PRESSED.load(Relaxed));
    sleep(Duration::from_secs(1));
    assert_eq!(typed(), n, "nothing comes later");

    // keys another program has
    unsafe { RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT, VK_F9.0.into()) }.unwrap();
    hotkey::set_stop_keys(true, Some("ctrl+alt+F9".into()), 1).unwrap();
    now("taken", "ctrl+alt+F9");
    unsafe { UnregisterHotKey(None, 1) }.unwrap();
    now("works", "ctrl+alt+F9");
    hotkey::set_stop_keys(true, None, 2).unwrap();
    now("works", "ctrl+alt+.");

    // the keyboards of Windows itself; a new one of the user changes the keys
    let load = |id: &str| unsafe { LoadKeyboardLayoutW(&HSTRING::from(id), KLF_NOTELLSHELL) }.unwrap();
    for (name, id, types) in [("US", "00000409", false), ("German", "00000407", false), ("Polish", "00000415", false), ("Serbian Latin", "0000081a", true), ("Croatian", "0000041a", true),
                              ("Slovenian", "00000424", true)] {
        let had = keyboard::all().1;
        let l = load(id);
        let found = hotkey::default_on(l.0 as isize);
        say(&format!("    {name}: {found:?}, AltGr and the key of the point type {:?}", keyboard::types(l.0 as isize, 190, false, true)));
        assert_eq!(found, Some((if types { "ctrl+alt+shift+." } else { "ctrl+alt+." }.into(), types)), "{name}");
        if types && name == "Croatian" {
            now("works", "ctrl+alt+shift+.");
            assert_eq!(hotkey::stop_keys()["shift"], true);
        }
        if !had.contains(&(l.0 as isize)) {
            unsafe { UnloadKeyboardLayout(l) }.unwrap();
        }
    }
    now("works", "ctrl+alt+.");
}
