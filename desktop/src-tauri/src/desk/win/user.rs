// What the user does with the mouse and the keyboard, as far as an agent must know it: when they last used one of them, and where
// they last clicked. Windows says when there was any input, ours too, so the time of ours is kept. The mouse is also heard as raw
// input, in the background, and ours carries a mark. Nothing here ever asks for the keyboard, neither with a hook nor as raw input:
// Practorum does not see what the user types.

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use windows::core::w;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::rules::Hands;
use super::windows::{pointer, start};

/// In all input of ours. What another program sends has none, and counts as the user's: they may use this computer through it.
pub const MARK: usize = 0x5072_6163;

#[derive(Default)]
struct Heard {
    hands: Hands,
    /// The last click: when, and where the pointer was.
    click: Option<(u32, (f64, f64))>,
}

static HEARD: Mutex<Heard> = Mutex::new(Heard { hands: Hands::NONE, click: None });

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
    last().map_or(Duration::ZERO, |l| ago(h.hands.user(l)))
}

/// Since the last click of the user, and where it was.
pub fn click() -> Option<(Duration, (f64, f64))> {
    heard().click.map(|(at, p)| (ago(at), p))
}

/// Whether the user holds a mouse button or a key that would change what ours mean. No other key is asked for.
pub fn holds() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0.into()) } < 0)
}

/// Real input, all of it at once, so nothing of the user comes between. False: Windows took none or not all of it, and nothing
/// stays held.
pub fn send(inputs: &[INPUT]) -> bool {
    let mut h = heard();
    let Some(before) = last() else { return false };
    h.hands.sends(before);
    let size = size_of::<INPUT>() as i32;
    let n = unsafe { SendInput(inputs, size) } as usize;
    if n > 0 && n < inputs.len() {
        let ups: Vec<_> = inputs.iter().filter(|i| i.r#type == INPUT_KEYBOARD && unsafe { i.Anonymous.ki.dwFlags }.contains(KEYEVENTF_KEYUP)).copied().collect();
        unsafe { SendInput(&ups, size) };
    }
    if let Some(after) = last() {
        h.hands.sent(after);
    }
    n == inputs.len()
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
