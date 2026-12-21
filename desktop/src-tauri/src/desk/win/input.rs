// Input for one window. For one that is not in front: messages that are posted to it. Windows gives them to any window of an app with no
// more rights than ours, so who calls these asks first whose window it is and whether its class takes them. Typing and keys by messages
// are ported from win/background.rs of the Windows client of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence
// text is in THIRD-PARTY-NOTICES.

use std::thread::sleep;
use std::time::Duration;

use windows::core::HSTRING;
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::rules::{plain, Chord, Said, Stroke};
use super::windows::{class, hwnd, pointer, thread_and_pid};
use super::{user, Fail};
use crate::desk::driver::stayed;

/// Between the two halves of a key or a click, and before a click where the pointer has just come.
const HELD: Duration = Duration::from_millis(30);

fn post(h: isize, message: u32, w: usize, l: isize) -> bool {
    unsafe { PostMessageW(Some(hwnd(h)), message, WPARAM(w), LPARAM(l)) }.is_ok()
}

/// No: Windows did not take it, and nothing arrived. Unsure: only the first half of a letter did, one that is sent in two.
pub fn key(h: isize, s: Stroke) -> Said {
    match s {
        Stroke::Char(c) => match c.encode_utf16(&mut [0; 2]).iter().position(|u| !post(h, WM_CHAR, usize::from(*u), 1)) {
            None => Said::Yes,
            Some(0) => Said::No,
            Some(_) => Said::Unsure,
        },
        Stroke::Key(code, far) => {
            let scan = unsafe { MapVirtualKeyW(code.into(), MAPVK_VK_TO_VSC) } & 0xff;
            let l = 1 | scan << 16 | u32::from(far) << 24;
            let down = post(h, WM_KEYDOWN, code.into(), l as isize);
            if down {
                sleep(HELD);
                post(h, WM_KEYUP, code.into(), (l | 3 << 30) as i32 as isize);
            }
            if down { Said::Yes } else { Said::No }
        }
    }
}

/// A click at a point of the screen. Windows itself counts for an app that it scales.
pub fn click(h: isize, (x, y): (f64, f64)) -> bool {
    let mut p = POINT { x: x as i32, y: y as i32 };
    if !unsafe { ScreenToClient(hwnd(h), &mut p) }.as_bool() {
        return false;
    }
    let [x, y] = [p.x, p.y].map(|n| n as u16 as u32);
    let at = (y << 16 | x) as i32 as isize;
    let down = post(h, WM_MOUSEMOVE, 0, at) && post(h, WM_LBUTTONDOWN, 1, at);
    if down {
        sleep(HELD);
        post(h, WM_LBUTTONUP, 0, at);
    }
    down
}

/// Whether the list of a drop-down is open. None: it is a button.
pub fn is_open(h: isize) -> Option<bool> {
    is_only_list(h).then(|| ask(h, CB_GETDROPPEDSTATE, 0, 0) != Some(0))
}

/// What a button tells the window around it when it is pressed. So the app is free while it shows a dialog for it: one that is asked
/// to press its button answers nobody else as long as that is open.
/// A drop-down opens or closes; `open`: what `is_open` said.
pub fn button(h: isize, open: Option<bool>) -> bool {
    if let Some(open) = open {
        return post(h, CB_SHOWDROPDOWN, usize::from(!open), 0);
    }
    let up = unsafe { GetParent(hwnd(h)) }.map_or(0, |p| p.0 as isize);
    up != 0 && post(up, WM_COMMAND, unsafe { GetDlgCtrlID(hwnd(h)) } as u16 as usize, h)
}

fn ask(h: isize, message: u32, w: usize, l: isize) -> Option<usize> {
    let mut r = 0;
    let LRESULT(there) = unsafe { SendMessageTimeoutW(hwnd(h), message, WPARAM(w), LPARAM(l), SMTO_ABORTIFHUNG, 800, Some(&mut r)) };
    (there != 0).then_some(r)
}

/// Writes over all of a classic field and leaves the caret at its end. Its app hears this also when the field has several lines, as
/// it does not when the text is set. `go_on`: looked at right before the text goes out.
pub fn replace(h: isize, text: &str, go_on: impl Fn() -> bool) -> Said {
    let text = HSTRING::from(text.replace("\r\n", "\n").replace(['\r', '\n'], "\r\n"));
    let done = ask(h, EM_SETSEL, 0, -1).filter(|_| go_on()).and_then(|_| ask(h, EM_REPLACESEL, 1, text.as_ptr() as isize));
    if done.is_some() { Said::Yes } else { Said::Unsure }
}

/// Where the caret is in a classic field, and how much is selected, in UTF-16 units.
pub fn caret(h: isize) -> Option<(usize, usize)> {
    let (mut from, mut to) = (0u32, 0u32);
    ask(h, EM_GETSEL, &raw mut from as usize, &raw mut to as isize)?;
    Some((from as usize, to.checked_sub(from)? as usize))
}

fn style(h: isize) -> i32 {
    unsafe { GetWindowLongPtrW(hwnd(h), GWL_STYLE) as i32 }
}

/// Whether a letter is for the window itself. Else it presses the button of the window around it that has this letter in its name.
pub fn takes_letters(h: isize) -> bool {
    ask(h, WM_GETDLGCODE, 0, 0).is_some_and(|c| c as u32 & (DLGC_WANTCHARS | DLGC_WANTALLKEYS) != 0)
}

pub fn has_lines(h: isize) -> bool {
    style(h) & ES_MULTILINE != 0
}

/// A drop-down whose text cannot be typed, though it says so. Its app hears nothing when that is set.
pub fn is_only_list(h: isize) -> bool {
    h != 0 && plain(&class(h)).0 == "combobox" && style(h) & 3 == CBS_DROPDOWNLIST
}

/// Return stays in this field, and presses no button.
pub fn keeps_return(h: isize) -> bool {
    has_lines(h) && style(h) & ES_WANTRETURN != 0
}

// ---------- the window in front: the user's own mouse and keyboard ----------

/// The app must have taken it before the pointer leaves.
const TAKEN: Duration = Duration::from_millis(80);

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, mouseData: data as u32, dwExtraInfo: user::MARK, ..Default::default() } } }
}

fn keyboard(key: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(key), wScan: scan, dwFlags: flags, dwExtraInfo: user::MARK, ..Default::default() } } }
}

/// What the mouse does at a point.
#[derive(Clone, Copy, Debug)]
pub enum Hand {
    Click,
    /// So many steps of the wheel; up and left are positive.
    Wheel { across: bool, by: i32 },
}

/// Moves the pointer there, does it, and puts the pointer back. `send`: sends it, when the pointer is there, after a last look.
pub fn at((x, y): (f64, f64), what: Hand, send: impl FnOnce(&[INPUT]) -> Result<Said, Fail>) -> Result<Said, Fail> {
    let place = |(x, y): (f64, f64)| unsafe { SetCursorPos(x as i32, y as i32) }.is_ok();
    let old = pointer().filter(|_| place((x, y))).ok_or(Fail::LookAgain)?;
    sleep(HELD);
    let r = send(&match what {
        Hand::Click => {
            // the user may have changed the buttons, and Windows counts them as they are on the mouse
            let left = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } == 0;
            let (down, up) = if left { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) } else { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) };
            vec![mouse(down, 0), mouse(up, 0)]
        }
        // Windows counts to the right
        Hand::Wheel { across, by } => vec![if across { mouse(MOUSEEVENTF_HWHEEL, -by * WHEEL_DELTA as i32) } else { mouse(MOUSEEVENTF_WHEEL, by * WHEEL_DELTA as i32) }],
    });
    if r.as_ref().is_ok_and(|s| *s != Said::No) {
        sleep(TAKEN);
    }
    // moved from there by the user: it stays where they have it, and the caller sees that
    if stayed(Some((x, y)), pointer()) {
        place(old);
    }
    r
}

/// The key that types this letter on the keyboard of that window, and what is held for it.
pub fn find(h: isize, c: char) -> Option<(u16, u8)> {
    let unit = u16::try_from(u32::from(c)).ok()?;
    let found = unsafe { VkKeyScanExW(unit, GetKeyboardLayout(thread_and_pid(h).0)) };
    (found != -1).then_some((found as u16 & 0xff, (found >> 8) as u8))
}

pub fn chord(c: &Chord) -> Said {
    let all: Vec<INPUT> = match c {
        Chord::Keys(keys) => {
            let one = |(key, far): &(u16, bool), up: bool| {
                let flags = [(*far, KEYEVENTF_EXTENDEDKEY), (up, KEYEVENTF_KEYUP)].into_iter().filter(|f| f.0).fold(KEYBD_EVENT_FLAGS(0), |a, f| a | f.1);
                keyboard(*key, unsafe { MapVirtualKeyW((*key).into(), MAPVK_VK_TO_VSC) } as u16, flags)
            };
            keys.iter().map(|k| one(k, false)).chain(keys.iter().rev().map(|k| one(k, true))).collect()
        }
        Chord::Char(c) => c.encode_utf16(&mut [0; 2]).iter().flat_map(|u| [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP].map(|f| keyboard(0, *u, f))).collect(),
    };
    user::send(&all)
}
