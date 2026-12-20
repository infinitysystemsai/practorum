// The small arrow on the app where an agent acts in the background, for about a second, as on the Mac (desk/arrow.rs). A window no
// bigger than the arrow that lets every click through, never takes the focus and is in no picture. It is only a sign: nothing here
// may fail, delay or change an act, so it is asked for and forgotten, and what cannot be shown is left out.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{w, Result};
use windows::Win32::Foundation::{COLORREF, E_NOTIMPL, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::rules::{arrow_picture, arrow_place};
use super::windows::{at, bounds, start};

const SHOW: Duration = Duration::from_secs(1);
const LOOK: Duration = Duration::from_millis(50);

/// Goes up with each show and hide: only the newest counts.
static NEWEST: AtomicU64 = AtomicU64::new(0);

/// Shows the arrow for a moment at this point of the screen, if the window can be seen there. Returns at once.
pub fn show(win: isize, point: (f64, f64), ended: Arc<AtomicBool>) {
    let n = NEWEST.fetch_add(1, Relaxed) + 1;
    start(move || follow(win, point, &ended, n));
}

/// Takes the arrow away. Returns at once.
pub fn hide() {
    NEWEST.fetch_add(1, Relaxed);
}

fn follow(win: isize, point: (f64, f64), ended: &AtomicBool, n: u64) {
    let (until, frame) = (Instant::now() + SHOW, bounds(win));
    let counts = || NEWEST.load(Relaxed) == n && !ended.load(Relaxed) && Instant::now() < until && bounds(win) == frame && at(point).first().is_some_and(|w| w.hwnd == win);
    if !counts() {
        return;
    }
    let Ok(_arrow) = Arrow::new(point) else { return };
    while counts() {
        let mut m = MSG::default();
        while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&m) };
        }
        std::thread::sleep(LOOK);
    }
}

/// Goes with the thread that made it.
pub struct Arrow(pub HWND);

impl Drop for Arrow {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

impl Arrow {
    pub fn new(point: (f64, f64)) -> Result<Arrow> {
        unsafe {
            let (mut dots, mut same) = (0, 0);
            GetDpiForMonitor(MonitorFromPoint(POINT { x: point.0 as i32, y: point.1 as i32 }, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut dots, &mut same)?;
            let (x, y, side) = arrow_place(point, f64::from(dots) / 96.0);
            let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
            let arrow = Arrow(CreateWindowExW(style, w!("STATIC"), None, WS_POPUP, x, y, side, side, None, None, None, None)?);
            // before Windows 10 version 2004 it would be black in a picture: then it is only in the picture of the chat
            let mut affinity = 0;
            SetWindowDisplayAffinity(arrow.0, WDA_EXCLUDEFROMCAPTURE)?;
            GetWindowDisplayAffinity(arrow.0, &mut affinity)?;
            if affinity != WDA_EXCLUDEFROMCAPTURE.0 {
                return Err(E_NOTIMPL.into());
            }
            paint(arrow.0, (x, y), side)?;
            SetWindowPos(arrow.0, None, 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER)?;
            Ok(arrow)
        }
    }
}

unsafe fn paint(h: HWND, (x, y): (i32, i32), side: i32) -> Result<()> {
    let header = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: side, biHeight: -side, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    let px = arrow_picture(side as usize);
    let mut bits = std::ptr::null_mut();
    unsafe {
        let bmp = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast(), px.len());
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, bmp.into());
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        let size = SIZE { cx: side, cy: side };
        let done = UpdateLayeredWindow(h, None, Some(&POINT { x, y }), Some(&size), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bmp.into());
        done
    }
}
