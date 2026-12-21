// What the user does with the mouse and the keyboard, as far as an agent must know it: when they last used one of them, and where
// they last clicked. Windows says when there was any input, ours too, so the time of ours is kept. The mouse is also heard as raw
// input, in the background, and ours carries a mark. The keyboard is heard only while an agent types with the real keyboard, and then
// only that a key without our mark came, never which key: Practorum does not see what the user types.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use windows::core::w;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::rules::{Hands, Said};
use super::windows::{pointer, start};

/// In all input of ours. What another program sends has none, and counts as the user's: they may use this computer through it.
pub const MARK: usize = 0x5072_6163;

#[derive(Default)]
struct Heard {
    hands: Hands,
    /// The last click: when, and where the pointer was.
    click: Option<(u32, (f64, f64))>,
    /// Ours goes out now, so the newest input may be ours.
    sending: bool,
}

static HEARD: Mutex<Heard> = Mutex::new(Heard { hands: Hands::NONE, click: None, sending: false });
/// When the newest key without our mark came, while the keyboard was heard; 0: none.
pub(super) static KEY: AtomicU32 = AtomicU32::new(0);
static UNHEARD: AtomicBool = AtomicBool::new(false);
/// For the tests: how long the listener of the keyboard is slow to come, in ms.
#[cfg(test)]
pub(super) static SLOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn heard() -> MutexGuard<'static, Heard> {
    HEARD.lock().unwrap_or_else(|e| e.into_inner())
}

fn last() -> Option<u32> {
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { GetLastInputInfo(&mut i) }.as_bool().then_some(i.dwTime)
}

fn ago(at: u32) -> Duration {
    let ms = unsafe { GetTickCount() }.wrapping_sub(at);
    Duration::from_millis(if (ms as i32) < 0 { 0 } else { ms.into() })
}

/// Since the user did something. Not known: as if it was right now.
pub fn idle() -> Duration {
    let h = heard();   // before the question, so that nothing of ours comes between
    let user = if h.sending { h.hands.before() } else { last().map(|l| h.hands.user(l)) };
    let key = KEY.load(Relaxed);
    user.map_or(Duration::ZERO, |u| ago(if key != 0 && key.wrapping_sub(u) as i32 > 0 { key } else { u }))
}

/// Since the last click of the user, and where it was.
pub fn click() -> Option<(Duration, (f64, f64))> {
    heard().click.map(|(at, p)| (ago(at), p))
}

/// Whether the user holds a mouse button or a key that would change what ours mean. No other key is asked for.
pub fn holds() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0.into()) } < 0)
}

/// Real input, all of it at once, so nothing of the user comes between. No: Windows took none of it; Unsure: only a part, and what went
/// down was let go again.
pub fn send(inputs: &[INPUT]) -> Said {
    {
        let mut h = heard();
        let Some(before) = last() else { return Said::No };
        h.hands.sends(before);
        h.sending = true;   // and not held while it goes out: a slow hook of another program would hold up all who ask
    }
    let size = size_of::<INPUT>() as i32;
    let n = unsafe { SendInput(inputs, size) } as usize;
    if n > 0 && n < inputs.len() {
        let up = |i: &&INPUT| unsafe {
            (i.r#type == INPUT_KEYBOARD && i.Anonymous.ki.dwFlags.contains(KEYEVENTF_KEYUP))
                || (i.r#type == INPUT_MOUSE && i.Anonymous.mi.dwFlags.0 & (MOUSEEVENTF_LEFTUP.0 | MOUSEEVENTF_RIGHTUP.0 | MOUSEEVENTF_MIDDLEUP.0) != 0)
        };
        let ups: Vec<_> = inputs[n..].iter().filter(up).copied().collect();
        unsafe { SendInput(&ups, size) };
    }
    let mut h = heard();
    if let Some(after) = last() {
        h.hands.sent(after);
    }
    h.sending = false;
    match n {
        0 => Said::No,
        n if n == inputs.len() => Said::Yes,
        _ => Said::Unsure,
    }
}

/// Hears the keyboard while `f` runs. Windows tells only of the newest input, so a single key of the user right after one of ours
/// would be missed. Only when a key without our mark came is kept, and each key goes on as it came.
pub fn hearing_keys<T>(f: impl FnOnce() -> T) -> T {
    struct Off(Option<u32>);
    impl Drop for Off {
        fn drop(&mut self) {
            if let Some(t) = self.0 {
                let _ = unsafe { PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0)) };
            }
        }
    }
    let (tell, told) = std::sync::mpsc::channel();
    let _ = start(move || unsafe {
        #[cfg(test)]
        std::thread::sleep(Duration::from_millis(SLOW.load(Relaxed)));
        let mut m = MSG::default();
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);   // its line of messages, for the one that ends it
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_came), None, 0);
        let _ = tell.send(hook.as_ref().map(|_| GetCurrentThreadId()).map_err(|e| e.to_string()));
        if let Ok(hook) = hook {
            while GetMessageW(&mut m, None, 0, 0).0 > 0 {}
            let _ = UnhookWindowsHookEx(hook);
            KEY.store(0, Relaxed);   // the clock goes round in 50 days, and a time that old would look new
        }
    });
    // it answers before it waits, also when it is slow to come, so the hook never stays on without someone who takes it off
    let on = told.recv().unwrap_or_else(|_| Err("no thread for it".into())).map_err(|why| {
        static SAID: Once = Once::new();
        SAID.call_once(|| eprintln!("computer use: the keyboard is not heard while an agent types: {why}"));
        UNHEARD.store(true, Relaxed);
    });
    let _off = Off(on.ok());
    f()
}

/// Whether the keyboard could not be heard while an agent typed, since this was last asked.
pub fn unheard() -> bool {
    UNHEARD.swap(false, Relaxed)
}

/// Must be quick: Windows waits for it with every key.
unsafe extern "system" fn key_came(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        if k.dwExtraInfo != MARK {
            KEY.store(k.time.max(1), Relaxed);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// Listens to the mouse as long as the app runs. One listener for each program: a later one would take its place.
pub fn listen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| _ = start(|| unsafe {
        // a window nobody sees; a kind of Windows itself, since what it is told is taken out of its line below
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) else { return };
        let mouse = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_INPUTSINK, hwndTarget: h };
        if RegisterRawInputDevices(&[mouse], size_of::<RAWINPUTDEVICE>() as u32).is_err() {
            return;
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if m.message == WM_INPUT {
                hear(m.lParam, m.time);
            }
            DispatchMessageW(&m);
        }
    }));
}

fn hear(input: LPARAM, at: u32) {
    const DOWN: u16 = 0x1 | 0x4 | 0x10 | 0x40 | 0x100;   // each button
    let (mut r, mut n) = (RAWINPUT::default(), size_of::<RAWINPUT>() as u32);
    let got = unsafe { GetRawInputData(HRAWINPUT(input.0 as _), RID_INPUT, Some((&raw mut r).cast()), &mut n, size_of::<RAWINPUTHEADER>() as u32) };
    if got == u32::MAX || got == 0 || r.header.dwType != RIM_TYPEMOUSE.0 {
        return;
    }
    let m = unsafe { r.data.mouse };
    if m.ulExtraInformation as usize == MARK {
        return;
    }
    let click = (unsafe { m.Anonymous.Anonymous.usButtonFlags } & DOWN != 0).then(pointer).flatten();
    let mut h = heard();
    h.hands.mouse(at);
    if let Some(p) = click {
        h.click = Some((at, p));
    }
}
