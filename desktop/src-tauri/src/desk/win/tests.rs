// Live tests, only where PRACTORUM_LIVE_DESK=1: they start apps and take the front, so never on a person's computer. The test
// machine runs everything as administrator. A user's Practorum has the rights of a normal app, so the first test starts this
// program again with those, once for each of the others. These write what they saw to the folder OUT, since nobody reads their output.

use std::io::Write as _;
use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use ::windows::core::{HSTRING, PWSTR};
use ::windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, WAIT_OBJECT_0, WPARAM};
use ::windows::Win32::Graphics::Gdi::{ChangeDisplaySettingsW, MonitorFromPoint, CDS_TYPE, DEVMODEW, DM_PELSHEIGHT, DM_PELSWIDTH, MONITOR_DEFAULTTOPRIMARY};
use ::windows::Win32::Security::*;
use ::windows::Win32::Storage::FileSystem::GetShortPathNameW;
use ::windows::Win32::System::Threading::*;
use ::windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use ::windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, VK_ESCAPE};
use ::windows::Win32::UI::WindowsAndMessaging::*;

use super::windows::{apart, drawn_scale, hwnd, program_of, thread_and_pid};
use super::*;
use crate::desk::driver::{Control, Effect};
use crate::desk::risk::{risk, Risk};
use crate::desk::system::{never, System};

mod acts;
mod front;
mod sign;

const PLACE: [i32; 4] = [60, 60, 640, 560];
const OVER: [i32; 4] = [40, 40, 690, 620];
const SECRET: &str = "open-sesame-42";

fn mode(m: &str) -> bool {
    std::env::var("PRACTORUM_LIVE_DESK").is_ok_and(|v| v == m)
}
fn out() -> PathBuf {
    PathBuf::from(std::env::var("OUT").expect("OUT: a folder for what the tests saw"))
}
fn say(t: &str) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(out().join("look.md")).unwrap();
    let _ = writeln!(f, "{t}");
}

/// This program again as a normal app, with one of the tests. Gives its exit code.
fn as_normal_app(test: &str, seconds: u32) -> u32 {
    unsafe {
        let (mut mine, mut less) = (HANDLE::default(), HANDLE::default());
        OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut mine).unwrap();
        // still the administrator's account; a program with the filtered token of user account control does not start there
        DuplicateTokenEx(mine, TOKEN_ALL_ACCESS, None, SecurityImpersonation, TokenPrimary, &mut less).unwrap();
        let (mut sid, mut n) = ([0u64; 16], 128);
        let sid = PSID(sid.as_mut_ptr().cast());
        CreateWellKnownSid(WinMediumLabelSid, None, Some(sid), &mut n).unwrap();
        let label = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid, Attributes: 0x20 } };
        SetTokenInformation(less, TokenIntegrityLevel, (&raw const label).cast(), size_of_val(&label) as u32 + GetLengthSid(sid)).unwrap();
        let mut cmd: Vec<u16> = format!("\"{}\" --exact desk::win::tests::{test}\0", std::env::current_exe().unwrap().display()).encode_utf16().collect();
        let vars = std::env::vars().filter(|v| v.0 != "PRACTORUM_LIVE_DESK").chain([("PRACTORUM_LIVE_DESK".into(), "normal".into())]);
        let env: Vec<u16> = vars.flat_map(|(k, v)| format!("{k}={v}\0").encode_utf16().collect::<Vec<_>>()).chain([0]).collect();
        let (start, mut p) = (STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() }, PROCESS_INFORMATION::default());
        CreateProcessWithTokenW(less, CREATE_PROCESS_LOGON_FLAGS(0), None, Some(PWSTR(cmd.as_mut_ptr())), CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            Some(env.as_ptr().cast()), None, &start, &mut p).unwrap();
        let mut code = 99;
        if WaitForSingleObject(p.hProcess, seconds * 1000) == WAIT_OBJECT_0 {
            GetExitCodeProcess(p.hProcess, &mut code).unwrap();
        } else {
            let _ = TerminateProcess(p.hProcess, 99);
        }
        for h in [mine, less, p.hProcess, p.hThread] {
            let _ = CloseHandle(h);
        }
        code
    }
}

#[test]
fn live() {
    if !mode("1") {
        return;
    }
    say(&format!("### The driver for Windows looks\n\nThis process has the rights {:#x?}.\n", rights(std::process::id() as i32)));
    std::thread::spawn(|| loop {
        sleep(Duration::from_millis(100));
        if let Some(h) = std::fs::read_to_string(out().join("front")).ok().and_then(|h| h.parse().ok()) {
            click_to_front(h);
            let _ = std::fs::remove_file(out().join("front"));
        }
        if let Ok(what) = std::fs::read_to_string(out().join("hands")) {
            hands(&what);
            let _ = std::fs::remove_file(out().join("hands"));
        }
    });
    let high = TestApp::start("high", &[]);
    let mut bad = vec![];
    let mut go = |test: &str, seconds| match as_normal_app(test, seconds) {
        0 => say(&format!("- `{test}`: ok")),
        code => {
            say(&format!("- `{test}`: **failed** ({code})"));
            bad.push(test.to_string());
        }
    };
    go("it_refuses_an_app_of_the_administrator", 60);
    drop(high);
    go("it_sees_a_covered_app_and_moves_nothing", 120);
    go("it_gives_up_on_an_app_that_hangs", 60);
    go("it_leaves_out_what_another_app_puts_into_a_window", 60);
    go("it_stops_between_two_questions", 60);
    go("acts::it_acts_in_a_covered_app_while_the_user_types", 180);
    go("acts::it_acts_on_more_kinds_of_controls", 180);
    go("acts::a_stop_ends_an_act", 90);
    go("acts::it_posts_nothing_once_another_app_is_in_the_window", 60);
    go("acts::a_point_or_a_return_that_changed_gets_nothing", 90);
    go("front::it_works_with_the_mouse_and_the_keyboard", 120);
    go("front::real_input_goes_nowhere_else", 120);
    go("front::the_user_takes_over", 120);
    go("front::what_comes_to_the_front_is_put_back", 120);
    go("front::it_opens_an_app_from_the_start_menu", 120);
    go("front::what_comes_up_meanwhile_gets_nothing", 120);
    go("front::a_letter_presses_no_button", 60);
    go("front::return_in_a_browser_is_checked_or_refused_first", 120);
    go("front::the_keyboard_is_heard_only_while_it_types", 60);
    go("sign::the_arrow_is_only_a_sign", 60);
    go("sign::the_keys_stop_an_agent_from_any_app", 120);
    go("it_knows_the_real_apps", 400);
    go("acts::the_user_keeps_everything_while_it_acts_in_real_apps", 400);
    set_scale(2);
    go("acts::a_posted_click_lands_in_an_app_that_windows_stretches", 60);
    go("it_fits_the_picture_to_an_app_that_windows_stretches", 60);
    set_scale(0);
    it_sees_an_app_in_a_frame_of_windows();
    assert!(bad.is_empty(), "failed: {bad:?}, see {}", out().join("look.md").display());
}

/// The scaling of the first screen, so many steps over the one Windows would choose. Such a screen must be large enough.
fn set_scale(steps: u32) {
    unsafe {
        let size = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, dmPelsWidth: 1920, dmPelsHeight: 1080, dmFields: DM_PELSWIDTH | DM_PELSHEIGHT, ..Default::default() };
        let large = ChangeDisplaySettingsW(Some(&size), CDS_TYPE(0));
        const SCALE: SYSTEM_PARAMETERS_INFO_ACTION = SYSTEM_PARAMETERS_INFO_ACTION(0x9f);   // has no name in the headers
        let set = SystemParametersInfoW(SCALE, steps, None, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(1));
        sleep(Duration::from_secs(2));
        say(&format!("    the screen: 1920 x 1080 {large:?}, scaling {steps} {set:?}, now {} dots per inch", dots()));
    }
}

fn dots() -> u32 {
    apart(WHOLE, || unsafe {
        let (mut x, mut y) = (0, 0);
        GetDpiForMonitor(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), MDT_EFFECTIVE_DPI, &mut x, &mut y).unwrap();
        x
    }).unwrap()
}

/// For a test that runs as a normal app: false where it does not.
fn normal() -> bool {
    if !mode("normal") {
        return false;
    }
    std::panic::set_hook(Box::new(|why| say(&format!("    {}", why.to_string().replace('\n', "\n    ")))));
    true
}

struct TestApp {
    child: Child,
    log: PathBuf,
}

impl TestApp {
    fn start(name: &str, args: &[String]) -> TestApp {
        Self::of(&std::env::var("DESK_APP").expect("DESK_APP: the test app"), name, args)
    }
    fn of(exe: &str, name: &str, args: &[String]) -> TestApp {
        let log = out().join(format!("live-{name}.log"));
        let child = Command::new(exe).args(args).stdin(Stdio::null()).stdout(std::fs::File::create(&log).unwrap()).spawn().unwrap();
        TestApp { child, log }
    }
    fn app(&self) -> AppId {
        let pid = self.child.id() as i32;
        wait(60, || app_at(pid)).expect("its window")
    }
    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn app_at(pid: i32) -> Option<AppId> {
    let all = windows::list();
    all.iter().any(|w| w.pid == pid && w.on_screen()).then(|| app_of(pid, &all)).flatten().map(|a| a.0)
}

fn wait<T>(seconds: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let t = Instant::now();
    loop {
        let r = f();
        if r.is_some() || t.elapsed() > Duration::from_secs(seconds) {
            return r;
        }
        sleep(Duration::from_millis(50));
    }
}

fn window_of(app: &AppId) -> isize {
    let all = windows::list();
    pick(&windows_of(&all, app.pid, None), &app.name).unwrap().hwnd
}

/// Everything in a window, also what is no control and what another process draws.
fn tree(h: isize) -> Tree {
    apart(WHOLE, move || {
        let (a, off) = (AppId { name: String::new(), id: String::new(), pid: 0, started: 0 }, AtomicBool::new(false));
        uia::read(h, MAX_NODES, &Clock { app: &a, ended: &off, until: Instant::now() + READ }, |_| true).unwrap().0
    }).unwrap()
}

fn place(h: isize, [x, y, w, h_]: [i32; 4]) {
    unsafe { let _ = SetWindowPos(hwnd(h), None, x, y, w, h_, SWP_NOACTIVATE | SWP_NOZORDER); }
    sleep(Duration::from_millis(400));
}

/// Brings a window forward as a user does: Escape closes what Windows 11 has over all windows, then a click on the title, which is
/// over everything else for that moment. Only with the rights of the administrator: while one of their apps is in front, Windows
/// takes no click from a normal one.
fn click_to_front(h: isize) {
    unsafe {
        keybd_event(VK_ESCAPE.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
        keybd_event(VK_ESCAPE.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        sleep(Duration::from_millis(300));
        let [x, y, w, _] = bounds(h).map(|n| n as i32);
        let _ = SetWindowPos(hwnd(h), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = SetCursorPos(x + 200.min(w / 4), y + 12);   // a small one has its buttons at 200
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
        sleep(Duration::from_millis(600));   // two fast ones would make it large
        let _ = SetWindowPos(hwnd(h), Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// What the user does, as another program than the one with the driver: "move 40 0", "click 100 50", "key 65", "key 17 18 190" (all
/// at once), "down 16", "up 16"; "close 1234" for the window with that number.
fn hands(what: &str) {
    let mut words = what.split(' ');
    let (what, n) = (words.next().unwrap(), words.map(|n| n.parse::<i32>().unwrap()).collect::<Vec<_>>());
    unsafe {
        match what {
            "move" => mouse_event(MOUSEEVENTF_MOVE, n[0], n[1], 0, 0),
            "click" => {
                let _ = SetCursorPos(n[0], n[1]);
                mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
                mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
            }
            "close" => _ = PostMessageW(Some(hwnd(n[0] as isize)), WM_CLOSE, WPARAM(0), LPARAM(0)),
            "down" => keybd_event(n[0] as u8, 0, KEYBD_EVENT_FLAGS(0), 0),
            "up" => keybd_event(n[0] as u8, 0, KEYEVENTF_KEYUP, 0),
            _ => {
                n.iter().for_each(|k| keybd_event(*k as u8, 0, KEYBD_EVENT_FLAGS(0), 0));
                n.iter().rev().for_each(|k| keybd_event(*k as u8, 0, KEYEVENTF_KEYUP, 0));
            }
        }
    }
}

/// Asks `live` for that, by a file with the number of the window.
fn force_front(h: isize) {
    for _ in 0..5 {
        std::fs::write(out().join("front"), h.to_string()).unwrap();
        wait(10, || (!out().join("front").exists()).then_some(()));
        if unsafe { GetForegroundWindow() } == hwnd(h) {
            return;
        }
    }
    let f = unsafe { GetForegroundWindow() }.0 as isize;
    let (_, pid) = thread_and_pid(f);
    panic!("the app for the user does not come to the front: there is {f:#x} {:?} of {:?}, rights {:?}, session {:?}", windows::class(f), started(pid).and_then(|t| program_of(pid, t)), rights(pid), windows::session());
}

/// The window in front, the one with the focus there, and the pointer.
fn user() -> (isize, isize, Option<(f64, f64)>) {
    let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetGUIThreadInfo(0, &mut g) };
    (unsafe { GetForegroundWindow() }.0 as isize, g.hwndFocus.0 as isize, windows::pointer())
}

fn control<'a>(s: &'a Seen, name: &str) -> &'a Control {
    s.controls.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no {name:?} in {:#?}", s.controls))
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, u128) {
    let t = Instant::now();
    (f(), t.elapsed().as_millis())
}

#[test]
fn it_refuses_an_app_of_the_administrator() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    assert_eq!(rights(std::process::id() as i32), Some(0x2000));
    let ((app, each), ms) = timed(|| {
        let mut each = vec![];
        (wait(60, || { let (r, ms) = timed(|| d.resolve("desk-app")); each.push(ms); r }), each)
    });
    say(&format!("    the app of the administrator is found after {ms} ms and {} questions, the longest took {:?} ms", each.len(), each.iter().max()));
    let app = app.unwrap_or_else(|| panic!("its window: {:#?}", windows::list()));
    // it is in no folder of the system, so its id also says its folder
    assert!(app.id.starts_with("desk-app.exe#") && rights(app.pid) == Some(0x3000), "its id and its rights can be read: {} {:?}", app.id, rights(app.pid));
    for r in [d.see(&app).map(|_| ()), d.target(&app, &Act::Key("enter".into())).map(|_| ())] {
        assert!(matches!(&r, Err(Fail::Other(t)) if t.contains("runs as administrator")), "{r:?}");
    }
}

#[test]
fn it_sees_a_covered_app_and_moves_nothing() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("test", &[]);
    let app = test.app();
    place(window_of(&app), PLACE);
    let front = TestApp::start("front", &["front".to_string()].into_iter().chain(OVER.map(|n| n.to_string())).collect::<Vec<_>>());
    let over = window_of(&front.app());
    force_front(over);
    let (before, log) = (user(), test.log());
    assert_eq!((before.0, d.front().map(|a| a.pid)), (over, Some(front.child.id() as i32)));

    let (seen, ms) = timed(|| d.see(&app).unwrap());
    std::fs::write(out().join("live-covered.jpg"), &seen.jpeg).unwrap();
    say(&format!("    test app, covered: {} controls, {ms} ms, picture of {} bytes", seen.controls.len(), seen.jpeg.len()));
    say(&format!("    {}", seen.controls.iter().take(40).map(|c| format!("{} {:?} {:?}", c.role, c.name, c.frame)).collect::<Vec<_>>().join("; ")));
    assert!(seen.covered && !seen.left_out && !seen.no_page && seen.no_picture.is_none(), "{:?}", (seen.covered, seen.left_out, seen.no_page, &seen.no_picture, tree(window_of(&app)).nodes.iter().filter(|n| n.cut).map(|n| &n.raw).collect::<Vec<_>>()));
    assert!(seen.jpeg.starts_with(&[0xff, 0xd8]) && seen.jpeg.ends_with(&[0xff, 0xd9]));
    for (name, role, press) in [("Count", "AXButton", true), ("Ready", "AXCheckBox", true), ("Report name", "AXTextField", false), ("Notes", "AXTextField", false), ("Green", "AXRow", true),
                                ("Line 1", "AXRow", true), ("Long page", "AXList", false)] {
        let c = control(&seen, name);
        assert_eq!((c.role.as_str(), c.can_press, c.secure), (role, press, false), "{name}");
    }
    assert!(control(&seen, "Password").secure);
    assert!(seen.controls.iter().all(|c| c.name != "Line 150"), "out of sight");

    // its own colour is nowhere else, and it is where the controls say
    let w = window_of(&app);
    let (shot, frame) = apart(WHOLE, move || (picture::shot(w, bounds(w)).map(|s| (s.w, s.h, s.px)), bounds(w))).unwrap();
    let (sw, sh, px) = shot.unwrap();
    assert_eq!([sw as f64, sh as f64], [frame[2], frame[3]]);
    let pink = |p: &[u8; 4]| p[0] > 250 && p[1] < 5 && p[2] > 250;
    let n = px.iter().filter(|p| pink(p)).count();
    assert!(n > 520 * 100 * 9 / 10, "{n} of its pixels");
    let [x, y, cw, ch] = control(&seen, "Count").frame;
    // the drawn area begins 310 under the button and is as wide as the window
    assert_eq!(seen.scale, 1.0);
    assert!(pink(&px[(y + 310.0 + 50.0) as usize * sw + (x + 200.0) as usize]) && !pink(&px[y as usize * sw + x as usize]));

    let aim = |act: &Act| d.target(&app, act).unwrap();
    let press = Act::Press(control(&seen, "Count").id.clone());
    assert_eq!(aim(&press).control.as_ref(), Some(control(&seen, "Count")));
    assert_eq!(aim(&press).dialog, "");
    assert_eq!(aim(&Act::Click(x + cw / 2.0, y + ch / 2.0)).control.as_ref(), Some(control(&seen, "Count")), "by the point: the same one");
    let green = control(&seen, "Green");
    assert_eq!(aim(&Act::Click(green.frame[0] + 20.0, green.frame[1] + 5.0)).control.as_ref(), Some(green));
    let everything = format!("{:?} {:?}", seen.controls, aim(&Act::SetText(control(&seen, "Password").id.clone(), "x".into())));
    assert!(!everything.contains(SECRET), "the password");
    assert_eq!(d.target(&app, &Act::Click(5000.0, 5.0)), Err(Fail::Other("that point is outside the picture".into())));
    say(&format!("    the keys go to {:?}", aim(&Act::Key("enter".into())).control));

    assert_eq!(user(), before, "the front, the focus and the pointer");
    assert_eq!(test.log(), log, "the app heard something");

    // a dialog is a window of its own over it
    let button = tree(w).nodes.iter().find(|n| n.name == "Message").unwrap().raw.hwnd;
    unsafe { PostMessageW(Some(hwnd(button)), BM_CLICK, WPARAM(0), LPARAM(0)) }.unwrap();
    let ok = wait(5, || d.see(&app).ok().and_then(|s| s.controls.into_iter().find(|c| c.name == "OK"))).expect("the message box");
    let (press, enter) = (Act::Press(ok.id.clone()), Act::Key("enter".into()));
    say(&format!("    the box: {:?}; Return: {:?}", aim(&press).dialog, aim(&enter).default));
    assert!(aim(&press).dialog.contains("Delete Report 12?"));
    assert!(matches!(risk(System::Windows, &press, &aim(&press), Effect::None, &app.id), Risk::Risky(..)));
    assert!(matches!(risk(System::Windows, &enter, &aim(&enter), Effect::None, &app.id), Risk::Risky(..)));
    assert_eq!(aim(&enter).default.map(|c| c.name).as_deref(), Some("OK"));
    unsafe { PostMessageW(Some(hwnd(window_of(&app))), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    wait(5, || (window_of(&app) == w).then_some(())).expect("the box closes");

    place(over, [720, 40, 280, 620]);
    wait(10, || (!d.see(&app).unwrap().covered).then_some(())).unwrap_or_else(|| panic!("over it: {:#?}", windows::list().iter().take_while(|o| o.hwnd != w).collect::<Vec<_>>()));
    let gone = d.see(&app).unwrap();
    d.release(&app);
    assert_eq!(d.target(&app, &Act::Press(gone.controls[0].id.clone())), Err(Fail::LookAgain), "what a session saw ends with it");
    unsafe { let _ = ShowWindow(hwnd(w), SW_SHOWMINNOACTIVE); }
    sleep(Duration::from_millis(500));
    assert_eq!(d.see(&app), Err(Fail::Minimized));
    assert_eq!(d.copies(&app.id.to_uppercase()).iter().filter(|c| c.0 == app).map(|c| c.1.clone()).collect::<Vec<_>>(), [None]);
    drop(test);
    assert_eq!(d.see(&app), Err(Fail::LookAgain), "it ended");
    let (session, desktop) = windows::session();
    say(&format!("    session {session:?}, desktop {desktop:?}"));
    assert!(!d.locked());
}

#[test]
fn it_gives_up_on_an_app_that_hangs() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("hang", &["hang".into()]);
    let app = test.app();
    let seen = d.see(&app).unwrap();
    wait(10, || test.log().contains("hangs").then_some(())).expect("it hangs");
    for what in ["see", "target"] {
        let (r, ms) = timed(|| match what {
            "see" => d.see(&app).map(|_| ()),
            _ => d.target(&app, &Act::Press(control(&seen, "Count").id.clone())).map(|_| ()),
        });
        say(&format!("    {what}: {r:?} after {ms} ms"));
        assert!(matches!(&r, Err(Fail::Other(t)) if t.contains("does not answer")) && ms < 2000, "{what} {r:?} {ms}");
    }
}

/// Puts the window of another app into this one, as any program can. Gives the other app, and what Windows said.
fn put_into(h: isize) -> (TestApp, ::windows::core::Result<HWND>) {
    let guest = TestApp::start("guest", &["front", "0", "0", "300", "200"].map(String::from));
    let g = window_of(&guest.app());
    let put = unsafe { SetParent(hwnd(g), Some(hwnd(h))) };
    unsafe { let _ = SetWindowPos(hwnd(g), None, 10, 10, 200, 150, SWP_NOACTIVATE); }
    sleep(Duration::from_millis(500));
    (guest, put)
}

#[test]
fn it_leaves_out_what_another_app_puts_into_a_window() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let test = TestApp::start("host", &[]);
    let app = test.app();
    assert!(d.see(&app).unwrap().no_picture.is_none());
    let (guest, put) = put_into(window_of(&app));
    put.unwrap();
    let seen = d.see(&app).unwrap();
    say(&format!("    with a window of another app in it: {} controls, left out {}, no picture: {:?}", seen.controls.len(), seen.left_out, seen.no_picture));
    assert!(tree(window_of(&app)).nodes.iter().any(|n| n.name == "Typing"), "it is there");
    assert!(seen.controls.iter().all(|c| c.name != "Typing") && seen.left_out && seen.jpeg.is_empty());
    assert!(seen.no_picture.is_some_and(|w| w.contains("another app")));
    drop(guest);
    sleep(Duration::from_millis(500));
    assert!(d.see(&app).unwrap().no_picture.is_none(), "it went");
}

#[test]
fn it_stops_between_two_questions() {
    if !normal() {
        return;
    }
    let test = TestApp::start("stop", &[]);
    let app = test.app();
    let w = window_of(&app);
    let (r, n) = apart(WHOLE, move || {
        let (off, n) = (AtomicBool::new(false), AtomicU64::new(0));
        let r = uia::read(w, MAX_NODES, &Clock { app: &app, ended: &off, until: Instant::now() + READ }, |_| { off.store(n.fetch_add(1, Relaxed) == 5, Relaxed); true });
        (r.map(|_| ()), n.load(Relaxed))
    }).unwrap();
    assert_eq!((r, n), (Err(stopped()), 6));
}

#[test]
fn a_reading_whose_time_is_over_with_the_first_answer_says_so() {
    let r = apart(WHOLE, || {
        let (app, off) = (AppId { name: "Slow".into(), id: String::new(), pid: 0, started: 0 }, AtomicBool::new(false));
        uia::read(unsafe { GetDesktopWindow() }.0 as isize, MAX_NODES, &Clock { app: &app, ended: &off, until: Instant::now() }, |_| true).map(|_| ())
    });
    assert_eq!(r, Some(Err(Fail::Other("Slow does not answer".into()))));
}

#[test]
fn it_fits_the_picture_to_an_app_that_windows_stretches() {
    if !normal() {
        return;
    }
    let dots = dots();
    if dots == 96 {
        return say("    **the scaling of this screen cannot be set**");
    }
    let d = WinDriver::new();
    for (name, args) in [("unaware", &["unaware".to_string()][..]), ("aware", &[])] {
        let test = TestApp::start(name, args);
        let app = test.app();
        let w = window_of(&app);
        // the other one knows the scaling there was when the user signed in, which may be another one
        let scale = apart(WHOLE, move || drawn_scale(w)).unwrap();
        assert!(name == "aware" || (scale - 96.0 / f64::from(dots)).abs() < 1e-9, "{scale}");
        let seen = d.see(&app).unwrap();
        let (shot, frame) = apart(WHOLE, move || (picture::shot(w, bounds(w)).map(|s| (s.w, s.h, s.px, s.scale)), bounds(w))).unwrap();
        std::fs::write(out().join(format!("live-{name}.jpg")), &seen.jpeg).unwrap();
        // controls are in points of the window, the picture in those of the app
        assert!((seen.scale - scale).abs() < 1e-9, "{}", seen.scale);
        let [cx, cy, cw, ch] = control(&seen, "Count").frame;
        let count = [cx, cy, cw, ch].map(|n| n * scale);
        let shot = shot.map(|(sw, sh, px, s)| (sw, sh, s, px));
        say(&format!("    {name} at {dots} dots per inch: window {frame:?}, drawn {scale}, picture {:?}, no picture {:?}, Count {count:?}", shot.as_ref().map(|s| (s.0, s.1, s.2)).ok(), seen.no_picture));
        let (sw, sh, s, px) = shot.unwrap();
        assert!((s - scale).abs() < 1e-9 && (sw as f64 - frame[2] * s).abs() <= 1.0 && (sh as f64 - frame[3] * s).abs() <= 1.0);
        let [x, y, w, h] = count;
        assert!((w - 120.0).abs() <= 2.0 && (h - 30.0).abs() <= 2.0, "its own size");
        let pink = |x: f64, y: f64| { let p = px[y as usize * sw + x as usize]; p[0] > 250 && p[1] < 5 && p[2] > 250 };
        // its coloured part begins 310 under the button, at the same left edge, and is 520 wide
        assert!(pink(x + 5.0, y + 315.0) && pink(x + 510.0, y + 405.0) && !pink(x + 5.0, y + 305.0) && !pink(x - 5.0, y + 315.0) && !pink(x + 526.0, y + 405.0));
        let hit = d.target(&app, &Act::Click(cx + cw - 4.0, cy + ch - 4.0)).unwrap().control;
        assert_eq!(hit.as_ref().map(|c| c.name.as_str()), Some("Count"), "{name}: the same place on the way back");
    }
}

#[test]
fn a_large_picture_is_made_smaller_until_it_can_be_sent() {
    let mut x = 1u32;
    let mut noise = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x.to_le_bytes() };
    let s = picture::Shot { w: 3840, h: 2160, px: (0..3840 * 2160).map(|_| noise()).collect(), scale: 1.0 };
    let max = 200_000;
    let ((whole, one), (j, scale)) = apart(Duration::from_secs(120), move || (picture::jpeg(&s, usize::MAX).unwrap(), picture::jpeg(&s, max).unwrap())).unwrap();
    let wide = f64::from(crate::desk::driver::picture_width(3840.0, 2160.0));
    assert!(one == wide / 3840.0 && whole.len() > max, "{}", whole.len());
    assert!(j.len() <= max && scale < one);
    let size = |j: &[u8]| { let at = j.windows(2).position(|w| w == [0xff, 0xc0]).unwrap(); (u16::from_be_bytes([j[at + 7], j[at + 8]]) as f64, u16::from_be_bytes([j[at + 5], j[at + 6]]) as f64) };
    assert_eq!(size(&whole), (wide, (2160.0 * one).round()));
    assert!((size(&j).0 - 3840.0 * scale).abs() <= 1.0 && (size(&j).1 - 2160.0 * scale).abs() <= 1.0, "{:?} {scale}", size(&j));
}

/// The app of the first new window that fits.
fn new_app(old: &[Win], seconds: u64, fits: impl Fn(&Win) -> bool) -> Option<(Win, AppId)> {
    wait(seconds, || {
        let all = windows::list();
        let w = all.iter().find(|w| w.on_screen() && !w.tool && !old.iter().any(|o| o.hwnd == w.hwnd) && fits(w))?.clone();
        Some((w.clone(), app_of(w.pid, &all)?.0))
    })
}

/// Called by `live`, with the rights of the administrator: here the frames of all Store apps belong to it, and such a window gives
/// a normal app no picture. On the computer of a user both are normal.
fn it_sees_an_app_in_a_frame_of_windows() {
    let (d, old) = (WinDriver::new(), windows::list());
    let _ = Command::new("explorer.exe").arg(r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").status();
    let Some((w, app)) = new_app(&old, 20, |w| w.class == "ApplicationFrameWindow" && w.root != w.hwnd) else {
        return say("    **the calculator is not on this system**");
    };
    sleep(Duration::from_secs(2));
    let seen = d.see(&app).unwrap();
    std::fs::write(out().join("live-calculator.jpg"), &seen.jpeg).unwrap();
    say(&format!("    calculator: {app:?}, its frame {:#x?}, itself {:#x?}; {} controls, picture {:?}", rights(thread_and_pid(w.hwnd).1), rights(app.pid), seen.controls.len(), seen.no_picture));
    assert_eq!((app.name.as_str(), app.id.as_str(), never(System::Windows, &app.name, &app.id)), ("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe", false));
    assert_eq!(d.resolve("calculator").as_ref(), Some(&app));
    assert!(seen.no_picture.is_none() && control(&seen, "Seven").can_press);
    let (guest, put) = put_into(w.hwnd);
    let seen = d.see(&app).unwrap();
    say(&format!("    a window of another app put into its frame ({put:?}): {} controls, no picture: {:?}", seen.controls.len(), seen.no_picture));
    assert!(seen.no_picture.is_some() == put.is_ok() && seen.controls.iter().all(|c| c.name != "Typing"));
    assert_eq!(owner_of(w.hwnd, &w.class), (app.pid, w.root));
    drop(guest);
    unsafe { let _ = PostMessageW(Some(hwnd(w.hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0)); }
}

#[test]
fn it_knows_the_real_apps() {
    if !normal() {
        return;
    }
    let d = WinDriver::new();
    let files = out().join("files");
    std::fs::create_dir_all(files.join("alpha")).unwrap();
    std::fs::write(files.join("beta.txt"), "beta\r\n").unwrap();
    let close = |w: &Win| {
        unsafe { let _ = PostMessageW(Some(hwnd(w.hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0)); }
        wait(5, || (!windows::list().iter().any(|o| o.hwnd == w.hwnd)).then_some(()));
    };
    // what it is, how it looks, and whether it may be used
    let tell = |what: &str, app: &AppId, w: &Win| {
        let (seen, ms) = timed(|| d.see(app));
        let p = program_of(app.pid, app.started).unwrap();
        let no = never(System::Windows, &app.name, &app.id);
        if let Ok(s) = &seen {
            std::fs::write(out().join(format!("live-{what}.jpg")), &s.jpeg).unwrap();
            std::fs::write(out().join(format!("live-{what}.txt")), s.controls.iter().map(|c| format!("{} {:?} {} {:?}\n", c.role, c.name, c.can_press, c.frame)).collect::<String>()).unwrap();
            let (target, ms) = timed(|| d.target(app, &Act::Key("enter".into())));
            let dialog = target.unwrap_or_else(|f| panic!("{what}: the target of Return: {f:?} after {ms} ms; it answers now: {}", windows::answers(w.root))).dialog;
            assert_eq!(dialog, "", "{what}: there is none");
            let all = tree(w.root).nodes.into_iter().map(|n| format!("{} in {}: {} {} {:?} id={:?} class={:?} {} pid={} hwnd={:#x} dialog={} {:?} {:?}\n", n.raw.key.iter().map(|k| k.to_string()).collect::<Vec<_>>().join("."),
                n.up, n.raw.kind, n.role, n.name, n.raw.id, n.raw.class, n.raw.framework, n.raw.pid, n.raw.hwnd, n.raw.dialog || n.raw.modal, n.raw.can, n.raw.frame));
            std::fs::write(out().join(format!("live-{what}.tree")), all.collect::<String>()).unwrap();
        }
        say(&format!("    {what}: name {:?}, id {:?}, class {}, title {:?}, web {}, never {no}; look: {} in {ms} ms\n        {p:?}", app.name, app.id, w.class, w.title, d.is_web(app),
            match &seen { Ok(s) => format!("{} controls, covered {}, left out {}, no page {}, picture {:?}", s.controls.len(), s.covered, s.left_out, s.no_page, s.no_picture.as_deref().unwrap_or("yes")), Err(f) => format!("{f:?}") }));
        (seen, no)
    };
    let start = |exe: &str, args: &[&str]| Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let mut children = vec![];

    let old = windows::list();
    children.extend(start("notepad.exe", &[&files.join("beta.txt").display().to_string()]).ok());
    let (w, app) = new_app(&old, 20, |w| w.class == "Notepad").expect("Notepad");
    let has_text = |s: &Seen| s.controls.iter().any(|c| c.role == "AXTextArea");
    // the one from the Store has its window first, then does not answer for a while, then shows its text
    let (ready, ms) = timed(|| wait(30, || d.see(&app).ok().filter(has_text)));
    say(&format!("    notepad: its text is there {}, {ms} ms after its window", ready.is_some()));
    let (seen, no) = tell("notepad", &app, &w);
    assert!(!no && System::Windows.editor(&app.id) && !d.is_web(&app));
    assert!(has_text(&seen.unwrap()));
    assert_eq!(d.resolve("notepad").as_ref(), Some(&app));
    close(&w);

    let old = windows::list();
    children.extend(start("explorer.exe", &[&files.display().to_string()]).ok());
    let (w, app) = new_app(&old, 20, |w| w.class == "CabinetWClass").expect("Explorer");
    sleep(Duration::from_secs(2));
    let (seen, no) = tell("explorer", &app, &w);
    assert!(!no && System::Windows.files(&app.id) && !d.is_web(&app));
    let seen = seen.unwrap();
    assert_eq!((control(&seen, "alpha").role.as_str(), control(&seen, "Address Bar").role.as_str()), ("AXRow", "AXTextField"));
    assert!(seen.controls.iter().any(|c| c.role == "AXSearchField" && c.name.contains("Search")));
    assert!(seen.controls.iter().all(|c| c.name != "Date modified" || c.role != "AXTextField"));
    let c = control(&seen, "alpha").frame;
    let hit = d.target(&app, &Act::Click(c[0] + 60.0, c[1] + c[3] / 2.0)).unwrap();
    say(&format!("    a point on a folder: {:?}, under it {:?}", hit.control, hit.under.iter().map(|c| &c.name).collect::<Vec<_>>()));
    assert_eq!(hit.control.as_ref(), Some(control(&seen, "alpha")));
    assert_eq!(d.resolve("File Explorer").map(|a| a.pid), Some(app.pid));
    close(&w);

    for (what, place) in [("control panel", "shell:ControlPanelFolder"), ("this pc", "shell:MyComputerFolder")] {
        let old = windows::list();
        children.extend(start("explorer.exe", &[place]).ok());
        let Some((w, app)) = new_app(&old, 20, |w| w.class == "CabinetWClass") else { panic!("{what} did not open") };
        sleep(Duration::from_secs(1));
        let (seen, _) = tell(what, &app, &w);
        assert!(matches!(&seen, Err(Fail::Other(t)) if t.contains("shows no folder")), "{what}");
        close(&w);
    }

    let old = windows::list();
    let page = concat!(env!("CARGO_MANIFEST_DIR"), "/tests-live/page.html").replace('\\', "/");
    let profile = format!("--user-data-dir={}", std::env::temp_dir().join("desk-live-edge").display());
    children.extend(start(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", &["--no-first-run", "--no-default-browser-check", &profile, &format!("file:///{page}")]).ok());
    let (w, app) = new_app(&old, 40, |w| w.class == "Chrome_WidgetWin_1" && w.title.contains("ready")).expect("Edge");
    // while it starts it may not answer for more than the second the driver waits, as VS Code below
    wait(30, || d.target(&app, &Act::Key("enter".into())).ok());
    let (seen, no) = tell("edge", &app, &w);
    assert!(!no && System::Windows.browser(&app.id) && d.is_web(&app));
    let seen = seen.unwrap();
    assert!(!seen.no_page && !seen.left_out && control(&seen, "Password").secure && control(&seen, "Count").role == "AXButton");
    let c = control(&seen, "Count").frame;
    assert_eq!(d.target(&app, &Act::Click(c[0] + c[2] / 2.0, c[1] + c[3] / 2.0)).unwrap().control.as_ref(), Some(control(&seen, "Count")), "a point of the page");
    close(&w);

    let old = windows::list();
    let home = std::env::temp_dir().join("desk-live-code");
    let dirs = [format!("--user-data-dir={}", home.display()), format!("--extensions-dir={}", home.join("ext").display())];
    children.extend(start(&std::env::var("DESK_CODE").unwrap(), &[&dirs[0], &dirs[1], "--disable-workspace-trust", "--skip-welcome", "--skip-release-notes", "--disable-gpu-sandbox"]).ok());
    let (w, app) = new_app(&old, 60, |w| w.class == "Chrome_WidgetWin_1" && w.title.contains("Visual Studio Code")).expect("VS Code");
    let first = wait(30, || d.see(&app).ok()).expect("a look");   // while it starts it may not answer
    assert!(first.left_out || first.controls.len() > 10, "a page that is not there yet is something left out");
    let (ready, ms) = timed(|| wait(60, || d.see(&app).ok().filter(|s| s.controls.len() > 10)));
    say(&format!("    code: {} controls at first, left out {}; its page is there {}, {ms} ms later", first.controls.len(), first.left_out, ready.is_some()));
    let (seen, no) = tell("code", &app, &w);
    assert!(!no && d.is_web(&app) && !System::Windows.browser(&app.id) && !System::Windows.editor(&app.id));
    // it goes on to load, and then a look says that something is left out
    let whole = |s: &Seen| !s.no_page && !s.left_out && s.controls.len() > 10;
    assert!(seen.is_ok_and(|s| whole(&s)) || wait(30, || d.see(&app).ok().filter(whole)).is_some());
    assert_eq!(d.resolve("Visual Studio Code").map(|a| a.id), Some(app.id.clone()));
    close(&w);

    // nobody may use these, whatever they are called; in a console also a program that is on no list
    for (what, exe, args, class) in [("console", "conhost.exe", &["ping.exe", "-n", "60", "127.0.0.1"][..], "ConsoleWindowClass"),
                                     ("terminal", "explorer.exe", &[r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"], "CASCADIA_HOSTING_WINDOW_CLASS"),
                                     ("settings", "explorer.exe", &["ms-settings:about"], "ApplicationFrameWindow")] {
        let old = windows::list();
        // with its own input and output: a console is not shown for a program that writes elsewhere
        children.extend(if what == "console" { Command::new(exe).args(args).creation_flags(CREATE_NEW_CONSOLE.0).spawn() } else { start(exe, args) }.ok());
        // the frame is there before the app is in it
        match new_app(&old, 20, |w| w.class == class && (class != "ApplicationFrameWindow" || w.root != w.hwnd)) {
            Some((w, app)) => {
                sleep(Duration::from_secs(2));
                assert!(tell(what, &app, &w).1, "{what}");
                close(&w);
            }
            None => say(&format!("    {what}: **did not open here**, only {:?}", windows::list().iter().filter(|w| !old.iter().any(|o| o.hwnd == w.hwnd)).map(|w| (&w.class, w.pid, w.on_screen())).collect::<Vec<_>>())),
        }
    }

    // the same program by its short name, and from a share of the network
    let long = out().join("a long name for an app.exe");
    std::fs::copy(std::env::var("DESK_APP").unwrap(), &long).unwrap();
    let mut b = [0u16; 512];
    let n = unsafe { GetShortPathNameW(&HSTRING::from(long.as_os_str()), Some(&mut b)) } as usize;
    let short = String::from_utf16_lossy(&b[..n]);
    if short.contains('~') {
        let t = TestApp::of(&short, "short", &[]);
        say(&format!("    started as {short}: {:?}", t.app()));
        // outside the system's folders a program is known by its file and its folder (rules.rs `file_id`): the long name of each
        let id = t.app().id;
        let at = id.strip_prefix("a long name for an app.exe#").unwrap_or_else(|| panic!("{id}"));
        assert!(at.len() == 8 && at.bytes().all(|b| b.is_ascii_hexdigit()), "{id}");
        assert_eq!(id, TestApp::of(&long.display().to_string(), "long", &[]).app().id, "the same as by its long name");
    } else {
        say(&format!("    **no short names on this disk** ({short:?})"));
    }
    let share = format!(r"\\localhost\{}", long.display().to_string().replacen(':', "$", 1));
    if std::fs::metadata(&share).is_ok() {
        let t = TestApp::of(&share, "share", &[]);
        say(&format!("    started as {share}: {:?}", t.app()));
        assert_eq!(t.app().id, "");
    } else {
        say("    **the share of the disk is not open to a normal app here**");
    }
    for mut c in children {
        let _ = c.kill();
    }
}
