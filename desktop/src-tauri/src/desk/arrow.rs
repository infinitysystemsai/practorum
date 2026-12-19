// The small arrow on the app where an agent acts in the background, for about a second. One window, no bigger than the arrow,
// that lets every click through, never takes the focus and is in no picture. It is only a sign: nothing here may fail, delay
// or change an act, so it is asked for and forgotten, and what cannot be shown is left out. All work with the window is on the
// main thread, and nobody waits for that.

use std::cell::OnceCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{autoreleasepool, Retained};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSBackingStoreType, NSBezierPath, NSColor, NSImage, NSImageView, NSLineJoinStyle, NSWindow, NSWindowAnimationBehavior,
                    NSWindowCollectionBehavior, NSWindowOrderingMode, NSWindowSharingType, NSWindowStyleMask};
use objc2_foundation::{NSOperationQueue, NSPoint, NSRect, NSSize};

use super::mac::ax::{self, CgWin, Frame};

const SIDE: f64 = 24.0;
/// How far the tip is from the left and the top of the window.
const TIP: f64 = 4.0;
const SHOW: Duration = Duration::from_secs(1);
const LOOK: Duration = Duration::from_millis(100);

/// What an act hits, in points of the screen from the top left.
pub struct At {
    pub pid: i32,
    pub wid: u32,
    pub window: Frame,
    /// The sheet of the window the act is in.
    pub sheet: Option<Frame>,
    pub point: (f64, f64),
    /// The session is over.
    pub ended: Arc<AtomicBool>,
}

/// Goes up with each show and hide: only the newest counts.
static NEWEST: AtomicU64 = AtomicU64::new(0);
/// The window server's number of the arrow's window; 0: none yet.
static NUMBER: AtomicU32 = AtomicU32::new(0);

// ---------- pure rules ----------

/// The middle of the part of a control that is in the window, on the screen.
pub fn middle(control: Frame, window: Frame) -> (f64, f64) {
    let part = |i: usize| {
        let (from, to) = (control[i].max(0.0), (control[i] + control[i + 2]).min(window[i + 2]));
        window[i] + (from + to.max(from)) / 2.0
    };
    (part(0), part(1))
}

/// The bottom left corner of the arrow's window as AppKit counts: y goes up from the bottom of the first display.
fn corner((x, y): (f64, f64), displays: &[Frame]) -> Option<(f64, f64)> {
    let first = displays.iter().find(|d| (d[0], d[1]) == (0.0, 0.0))?;
    Some((x - TIP, first[3] - y - SIDE + TIP))
}

/// The window the arrow stands on: the target's, or its sheet, when nothing covers it at the point.
fn stand<'a>(at: &At, shown: &'a [CgWin], displays: &[Frame]) -> Option<&'a CgWin> {
    let holds = |f: &Frame| at.point.0 >= f[0] && at.point.1 >= f[1] && at.point.0 < f[0] + f[2] && at.point.1 < f[1] + f[3];
    let same = |a: Frame, b: Frame| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 2.0);
    let there = holds(&at.window) && displays.iter().any(holds) && shown.iter().any(|w| w.wid == at.wid && same(w.frame, at.window));
    // layers from 20 up are the Dock, the menu bar and see-through overlays
    let top = shown.iter().find(|w| (0..20).contains(&w.layer) && w.alpha > 0.0 && holds(&w.frame))?;
    Some(top).filter(|w| there && (w.wid == at.wid || (w.pid == at.pid && at.sheet.is_some_and(|s| same(w.frame, s)))))
}

/// The windows without the one with this number.
fn without(mut all: Vec<CgWin>, number: u32) -> Vec<CgWin> {
    all.retain(|w| number == 0 || w.wid != number);
    all
}

/// The windows without the arrow's: nothing the driver looks for may see it.
pub fn left_out(all: Vec<CgWin>) -> Vec<CgWin> {
    without(all, NUMBER.load(Relaxed))
}

// ---------- show and hide ----------

/// Shows the arrow for a moment, if the point can be seen. Returns at once.
pub fn show(at: At) {
    let n = NEWEST.fetch_add(1, Relaxed) + 1;
    if std::thread::Builder::new().name("arrow".into()).spawn(move || autoreleasepool(|_| follow(at, n))).is_err() {
        hide();
    }
}

/// Takes the arrow away. Returns at once.
pub fn hide() {
    NEWEST.fetch_add(1, Relaxed);
    on_main(|_| away());
}

fn follow(at: At, n: u64) {
    let (until, at) = (Instant::now() + SHOW, Arc::new(at));
    let counts = move |at: &At| NEWEST.load(Relaxed) == n && !at.ended.load(Relaxed) && Instant::now() < until;
    let mut asked = false;
    while counts(&at) && !ax::locked() {
        let (shown, displays) = (ax::windows(), ax::displays());
        let Some((on, corner)) = stand(&at, &shown, &displays).zip(corner(at.point, &displays)) else { break };
        if !asked {
            asked = true;
            let (at, wid, layer) = (at.clone(), on.wid, on.layer);
            // asked again there: the main thread may have been busy for long
            on_main(move |m| if counts(&at) { put(m, wid, layer, corner) });
        }
        std::thread::sleep(LOOK);
    }
    on_main(move |_| if NEWEST.load(Relaxed) == n { away() });
}

/// Does this on the main thread when it gets to it. Returns at once.
pub fn on_main(f: impl Fn(MainThreadMarker) + Send + 'static) {
    let block = RcBlock::new(move || if let Some(m) = MainThreadMarker::new() { f(m) });
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
}

// ---------- the window, on the main thread ----------

thread_local! {
    static WINDOW: OnceCell<Retained<NSWindow>> = const { OnceCell::new() };
}

fn put(m: MainThreadMarker, over: u32, layer: i64, (x, y): (f64, f64)) {
    WINDOW.with(|w| {
        let w = w.get_or_init(|| window(m));
        w.setLevel(layer as isize);
        w.setFrameOrigin(NSPoint::new(x, y));
        NUMBER.store(w.windowNumber().try_into().unwrap_or(0), Relaxed);
        w.orderWindow_relativeTo(NSWindowOrderingMode::Above, over as isize);
    });
}

fn away() {
    WINDOW.with(|w| if let Some(w) = w.get() { w.orderOut(None) });
}

fn window(m: MainThreadMarker) -> Retained<NSWindow> {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(SIDE, SIDE));
    let w = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(m), frame, NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false)
    };
    unsafe { w.setReleasedWhenClosed(false) };
    w.setOpaque(false);
    w.setBackgroundColor(Some(&NSColor::clearColor()));
    w.setHasShadow(false);
    w.setIgnoresMouseEvents(true);
    w.setSharingType(NSWindowSharingType::None);
    w.setAnimationBehavior(NSWindowAnimationBehavior::None);
    w.setCanHide(false);   // the user may hide Practorum while an agent works
    w.setExcludedFromWindowsMenu(true);
    w.setCollectionBehavior(NSWindowCollectionBehavior::Transient | NSWindowCollectionBehavior::IgnoresCycle);
    w.setContentView(Some(&NSImageView::imageViewWithImage(&image(), m)));
    w
}

/// The arrow of the picture in the chat (desk-view.tsx).
fn image() -> Retained<NSImage> {
    let draw = RcBlock::new(|_: NSRect| {
        let path = NSBezierPath::bezierPath();
        path.moveToPoint(NSPoint::new(TIP, TIP));
        for (x, y) in [(21.0, 10.8), (13.4, 13.4), (10.8, 21.0)] {
            path.lineToPoint(NSPoint::new(x, y));
        }
        path.closePath();
        path.setLineJoinStyle(NSLineJoinStyle::Round);
        path.setLineWidth(2.0);
        NSColor::whiteColor().setStroke();
        path.stroke();
        NSColor::colorWithSRGBRed_green_blue_alpha(0.094, 0.475, 0.306, 1.0).setFill();
        path.fill();
        true.into()
    });
    NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(SIDE, SIDE), true, &draw)
}

#[cfg(test)]
mod tests;
