// What the keys of the user's keyboards type, for the keys that stop the agents (hotkey.rs). Only the tables of the layouts are read:
// no key that the user presses comes here.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

use super::windows::{front_window, thread_and_pid};

#[derive(Debug, PartialEq)]
pub enum Out {
    None,
    Text(String),
    /// An accent that waits for its letter.
    Accent,
}

/// The number of the key that has this character on a US keyboard, as the registration of keys takes it.
pub fn key(us: char) -> Option<u16> {
    Some(match us {
        ' ' | '0'..='9' => us as u16,
        'a'..='z' => us.to_ascii_uppercase() as u16,
        ';' => VK_OEM_1.0,
        '=' => VK_OEM_PLUS.0,
        ',' => VK_OEM_COMMA.0,
        '-' => VK_OEM_MINUS.0,
        '.' => VK_OEM_PERIOD.0,
        '/' => VK_OEM_2.0,
        '`' => VK_OEM_3.0,
        '[' => VK_OEM_4.0,
        '\\' => VK_OEM_5.0,
        ']' => VK_OEM_6.0,
        '\'' => VK_OEM_7.0,
        _ => return None,
    })
}

/// The layout of the app in front, which is the one in use, and each that the user has.
pub fn all() -> (isize, Vec<isize>) {
    unsafe {
        let mut all = vec![HKL::default(); GetKeyboardLayoutList(None).max(0) as usize];
        let n = GetKeyboardLayoutList(Some(&mut all)).max(0) as usize;
        all.truncate(n);
        // 0 when that app gives none, and then it is ours
        let now = [thread_and_pid(front_window()).0, 0].map(|t| GetKeyboardLayout(t)).into_iter().find(|l| !l.0.is_null()).unwrap_or_default();
        (now.0 as isize, all.into_iter().map(|l| l.0 as isize).collect())
    }
}

/// What a key types on a layout, and changes nothing. With `altgr`: Control and Alt are held.
pub fn types(layout: isize, key: u16, shift: bool, altgr: bool) -> Out {
    const CHANGES_NOTHING: u32 = 4;
    let l = HKL(layout as _);
    let (mut held, mut out) = ([0u8; 256], [0u16; 8]);
    for (k, on) in [(VK_SHIFT, shift), (VK_CONTROL, altgr), (VK_MENU, altgr)] {
        held[usize::from(k.0)] = if on { 0x80 } else { 0 };
    }
    let n = unsafe { ToUnicodeEx(key.into(), MapVirtualKeyExW(key.into(), MAPVK_VK_TO_VSC, Some(l)), &held, &mut out, CHANGES_NOTHING, Some(l)) };
    let text = String::from_utf16_lossy(&out[..n.clamp(0, 8) as usize]).replace(char::is_control, "");
    if n < 0 { Out::Accent } else if text.is_empty() { Out::None } else { Out::Text(text) }
}
