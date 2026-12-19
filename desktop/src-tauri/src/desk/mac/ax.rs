// Safe wrappers over the Accessibility, window list, process and event calls of macOS. Every object another app sent is
// type-checked before use and released when dropped. How events are built follows EventPoster.swift of Freefall 0.3.0,
// MIT, Copyright (c) 2026 Freefall contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::DowncastTarget;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSRange, NSString};

pub type Frame = [f64; 4];

pub const INVALID: i32 = -25202;
pub const CANNOT_COMPLETE: i32 = -25204;
pub const ACTION_UNSUPPORTED: i32 = -25206;
/// One call to a hanging app gives up after this.
const CALL: f32 = 2.0;

const POINT: u32 = 1;
const SIZE: u32 = 2;
const RANGE: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Pair {
    x: f64,
    y: f64,
}

#[repr(C)]
struct Rect {
    at: Pair,
    size: Pair,
}

type Obj = *const AnyObject;
type Out = *mut *mut AnyObject;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> *mut AnyObject;
    fn AXUIElementCreateSystemWide() -> *mut AnyObject;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementGetPid(e: Obj, pid: *mut i32) -> i32;
    fn AXUIElementSetMessagingTimeout(e: Obj, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(e: Obj, name: *const NSString, out: Out) -> i32;
    fn AXUIElementCopyMultipleAttributeValues(e: Obj, names: *const NSArray<NSString>, options: u32, out: Out) -> i32;
    fn AXUIElementSetAttributeValue(e: Obj, name: *const NSString, value: Obj) -> i32;
    fn AXUIElementIsAttributeSettable(e: Obj, name: *const NSString, out: *mut u8) -> i32;
    fn AXUIElementCopyActionNames(e: Obj, out: Out) -> i32;
    fn AXUIElementPerformAction(e: Obj, name: *const NSString) -> i32;
    fn AXUIElementCopyElementAtPosition(app: Obj, x: f32, y: f32, out: Out) -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetValue(v: Obj, kind: u32, out: *mut c_void) -> u8;
    fn AXValueCreate(kind: u32, from: *const c_void) -> *mut AnyObject;
    // deprecated, and still the only public way to read the app in front that is fresh without a running main loop
    fn GetFrontProcess(psn: *mut [u32; 2]) -> i16;
    fn GetProcessPID(psn: *const [u32; 2], pid: *mut i32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFGetTypeID(o: Obj) -> usize;
    fn CFEqual(a: Obj, b: Obj) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(options: u32, relative: u32) -> *mut AnyObject;
    fn CGSessionCopyCurrentDictionary() -> *mut AnyObject;
    fn CGGetActiveDisplayList(max: u32, ids: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(id: u32) -> Rect;
    fn CGEventSourceCreate(state: i32) -> *mut AnyObject;
    fn CGEventSourceSetLocalEventsSuppressionInterval(src: Obj, seconds: f64);
    fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
    fn CGEventCreate(src: Obj) -> *mut AnyObject;
    fn CGEventGetLocation(e: Obj) -> Pair;
    fn CGEventCreateKeyboardEvent(src: Obj, code: u16, down: bool) -> *mut AnyObject;
    fn CGEventKeyboardGetUnicodeString(e: Obj, max: usize, len: *mut usize, out: *mut u16);
    fn CGEventKeyboardSetUnicodeString(e: Obj, len: usize, text: *const u16);
    fn CGEventCreateMouseEvent(src: Obj, kind: u32, at: Pair, button: u32) -> *mut AnyObject;
    fn CGEventCreateScrollWheelEvent2(src: Obj, units: u32, wheels: u32, a: i32, b: i32, c: i32) -> *mut AnyObject;
    fn CGEventSetFlags(e: Obj, flags: u64);
    fn CGEventSetIntegerValueField(e: Obj, field: u32, value: i64);
    fn CGEventPost(tap: u32, e: Obj);
    fn CGEventPostToPid(pid: i32, e: Obj);
    fn CGWarpMouseCursorPosition(at: Pair) -> i32;
}

/// An object from a Create or Copy call: we own it.
fn own(p: *mut AnyObject) -> Option<Retained<AnyObject>> {
    // SAFETY: the callers pass only results of Create and Copy calls (+1), or null
    unsafe { Retained::from_raw(p) }
}

fn cast<T: DowncastTarget>(o: Retained<AnyObject>) -> Option<Retained<T>> {
    o.downcast::<T>().ok()
}

/// A string another app sent.
pub fn text_of(o: Retained<AnyObject>) -> Option<String> {
    cast::<NSString>(o).map(|s| s.to_string())
}

pub fn num_of(o: Retained<AnyObject>) -> Option<f64> {
    cast::<NSNumber>(o).map(|n| n.doubleValue())
}

pub fn el_of(o: Retained<AnyObject>) -> Option<Ax> {
    let ok = unsafe { CFGetTypeID(&*o) == AXUIElementGetTypeID() };
    ok.then_some(Ax(o))
}

pub fn els_of(o: Retained<AnyObject>) -> Vec<Ax> {
    cast::<NSArray>(o).map(|a| a.iter().filter_map(el_of).collect()).unwrap_or_default()
}

// AXValueGetValue answers false when the value is of another kind
fn pair_of(o: &AnyObject, kind: u32) -> Option<Pair> {
    let mut p = Pair::default();
    let ok = unsafe { CFGetTypeID(o) == AXValueGetTypeID() && AXValueGetValue(o, kind, (&raw mut p).cast()) != 0 };
    ok.then_some(p)
}

pub fn frame_of(pos: Option<Retained<AnyObject>>, size: Option<Retained<AnyObject>>) -> Frame {
    let (p, s) = (pos.and_then(|o| pair_of(&o, POINT)), size.and_then(|o| pair_of(&o, SIZE)));
    let (p, s) = (p.unwrap_or_default(), s.unwrap_or_default());
    [p.x, p.y, s.x, s.y]
}

// Processes that let a call run into the timeout. One look at an app makes hundreds of calls, so after the first timeout
// the others fail at once; a little later the app is asked again.
static HUNG: Mutex<Vec<(i32, Instant)>> = Mutex::new(Vec::new());
const HUNG_FOR: Duration = Duration::from_secs(2);

fn hung(pid: i32) -> bool {
    let mut h = HUNG.lock().unwrap_or_else(|e| e.into_inner());
    h.retain(|(_, at)| at.elapsed() < HUNG_FOR);
    h.iter().any(|(p, _)| *p == pid)
}

/// One element of an app's accessibility tree. Two handles to the same element are equal.
#[derive(Clone, Debug)]
pub struct Ax(Retained<AnyObject>);

// SAFETY: an AXUIElement is an immutable CF object (a process id and a token); its calls work from any thread
unsafe impl Send for Ax {}
unsafe impl Sync for Ax {}

impl PartialEq for Ax {
    fn eq(&self, other: &Ax) -> bool {
        unsafe { CFEqual(&*self.0, &*other.0) != 0 }
    }
}

impl Ax {
    /// The timeout set on the system-wide element holds for every element this process talks to.
    pub fn limit_calls() {
        if let Some(all) = own(unsafe { AXUIElementCreateSystemWide() }) {
            unsafe { AXUIElementSetMessagingTimeout(&*all, CALL) };
        }
    }
    pub fn app(pid: i32) -> Option<Ax> {
        own(unsafe { AXUIElementCreateApplication(pid) }).map(Ax)
    }
    pub fn pid(&self) -> i32 {
        let mut pid = 0;
        unsafe { AXUIElementGetPid(&*self.0, &mut pid) };
        pid
    }
    /// The app ran into a timeout a moment ago: what was read since then is not complete.
    pub fn is_hung(&self) -> bool {
        hung(self.pid())
    }
    /// Every call but `perform` goes through here.
    fn ask(&self, call: impl FnOnce() -> i32) -> i32 {
        let pid = self.pid();
        if hung(pid) {
            return CANNOT_COMPLETE;
        }
        let t = Instant::now();
        let code = call();
        if code == CANNOT_COMPLETE && t.elapsed().as_secs_f32() > CALL * 0.75 {
            HUNG.lock().unwrap_or_else(|e| e.into_inner()).push((pid, Instant::now()));
        }
        code
    }
    pub fn get(&self, name: &str) -> Result<Retained<AnyObject>, i32> {
        let mut out = std::ptr::null_mut();
        let code = self.ask(|| unsafe { AXUIElementCopyAttributeValue(&*self.0, &*NSString::from_str(name), &mut out) });
        own(out).filter(|_| code == 0).ok_or(code)
    }
    /// Many attributes in one call, in the order of `names`; a missing one has another type and fails its cast.
    pub fn many(&self, names: &[&str]) -> Result<Vec<Retained<AnyObject>>, i32> {
        let names = NSArray::from_retained_slice(&names.iter().map(|n| NSString::from_str(n)).collect::<Vec<_>>());
        let mut out = std::ptr::null_mut();
        let code = self.ask(|| unsafe { AXUIElementCopyMultipleAttributeValues(&*self.0, &*names, 0, &mut out) });
        let all = own(out).filter(|_| code == 0).and_then(cast::<NSArray>).ok_or(code)?;
        let all: Vec<_> = all.iter().collect();
        if all.len() == names.len() { Ok(all) } else { Err(INVALID) }
    }
    pub fn text(&self, name: &str) -> Option<String> {
        self.get(name).ok().and_then(text_of)
    }
    /// A boolean attribute; None when the element does not have it.
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.get(name).ok().and_then(num_of).map(|n| n != 0.0)
    }
    pub fn el(&self, name: &str) -> Option<Ax> {
        self.get(name).ok().and_then(el_of)
    }
    pub fn els(&self, name: &str) -> Vec<Ax> {
        self.get(name).map(els_of).unwrap_or_default()
    }
    pub fn frame(&self) -> Frame {
        frame_of(self.get("AXPosition").ok(), self.get("AXSize").ok())
    }
    /// The caret or selection: (start, length).
    pub fn range(&self, name: &str) -> Option<(usize, usize)> {
        let o = self.get(name).ok()?;
        let mut r = NSRange::new(0, 0);
        let ok = unsafe { CFGetTypeID(&*o) == AXValueGetTypeID() && AXValueGetValue(&*o, RANGE, (&raw mut r).cast()) != 0 };
        ok.then_some((r.location, r.length))
    }
    pub fn can_set(&self, name: &str) -> bool {
        let mut yes = 0;
        self.ask(|| unsafe { AXUIElementIsAttributeSettable(&*self.0, &*NSString::from_str(name), &mut yes) }) == 0 && yes != 0
    }
    fn set(&self, name: &str, value: &AnyObject) -> i32 {
        self.ask(|| unsafe { AXUIElementSetAttributeValue(&*self.0, &*NSString::from_str(name), value) })
    }
    pub fn set_flag(&self, name: &str, on: bool) -> i32 {
        self.set(name, &NSNumber::new_bool(on))
    }
    pub fn set_text(&self, name: &str, text: &str) -> i32 {
        self.set(name, &NSString::from_str(text))
    }
    pub fn set_range(&self, name: &str, start: usize, len: usize) -> i32 {
        let r = NSRange::new(start, len);
        own(unsafe { AXValueCreate(RANGE, (&raw const r).cast()) }).map_or(INVALID, |v| self.set(name, &v))
    }
    pub fn actions(&self) -> Vec<String> {
        let mut out = std::ptr::null_mut();
        self.ask(|| unsafe { AXUIElementCopyActionNames(&*self.0, &mut out) });
        own(out).and_then(cast::<NSArray>).map(|a| a.iter().filter_map(text_of).collect()).unwrap_or_default()
    }
    /// Not through `ask`: a press that opens a dialog runs into the timeout though the app is well.
    pub fn perform(&self, action: &str) -> i32 {
        unsafe { AXUIElementPerformAction(&*self.0, &*NSString::from_str(action)) }
    }
    /// The app's own element at a point of the screen, whatever other app covers it.
    pub fn at(&self, x: f64, y: f64) -> Option<Ax> {
        let mut out = std::ptr::null_mut();
        let code = self.ask(|| unsafe { AXUIElementCopyElementAtPosition(&*self.0, x as f32, y as f32, &mut out) });
        own(out).filter(|_| code == 0).and_then(el_of)
    }
}

/// A window as the window server knows it.
pub struct CgWin {
    pub wid: u32,
    pub pid: i32,
    pub layer: i64,
    pub alpha: f64,
    pub frame: Frame,
}

/// The windows on the screen, front to back.
pub fn windows() -> Vec<CgWin> {
    const ON_SCREEN_NO_DESKTOP: u32 = 1 | 16;
    let Some(all) = own(unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_NO_DESKTOP, 0) }).and_then(cast::<NSArray>) else { return vec![] };
    all.iter().filter_map(|w| {
        let w = cast::<NSDictionary>(w)?;
        let at = |d: &NSDictionary, k: &str| d.objectForKey(&NSString::from_str(k));
        let num = |k: &str| at(&w, k).and_then(num_of);
        let b = at(&w, "kCGWindowBounds").and_then(cast::<NSDictionary>)?;
        let side = |k: &str| at(&b, k).and_then(num_of);
        Some(CgWin {
            wid: num("kCGWindowNumber")? as u32,
            pid: num("kCGWindowOwnerPID")? as i32,
            layer: num("kCGWindowLayer")? as i64,
            alpha: num("kCGWindowAlpha").unwrap_or(1.0),
            frame: [side("X")?, side("Y")?, side("Width")?, side("Height")?],
        })
    }).collect()
}

pub fn displays() -> Vec<Frame> {
    let (mut ids, mut n) = ([0u32; 16], 0);
    unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut n) };
    ids.iter().take(n as usize).map(|id| { let r = unsafe { CGDisplayBounds(*id) }; [r.at.x, r.at.y, r.size.x, r.size.y] }).collect()
}

/// Locked, or another user's session is in front. Not readable counts as locked.
pub fn locked() -> bool {
    let Some(d) = own(unsafe { CGSessionCopyCurrentDictionary() }).and_then(cast::<NSDictionary>) else { return true };
    let is = |k: &str| d.objectForKey(&NSString::from_str(k)).and_then(num_of).map(|n| n != 0.0);
    is("CGSSessionScreenIsLocked") == Some(true) || is("kCGSSessionOnConsoleKey") == Some(false)
}

pub fn front_pid() -> Option<i32> {
    let (mut psn, mut pid) = ([0u32; 2], 0);
    let ok = unsafe { GetFrontProcess(&mut psn) == 0 && GetProcessPID(&psn, &mut pid) == 0 };
    (ok && pid > 0).then_some(pid)
}

/// Time since the last input of any kind on the keyboard or pointer.
pub fn idle() -> Option<Duration> {
    const HID: i32 = 1;
    const ANY: u32 = u32::MAX;
    Duration::try_from_secs_f64(unsafe { CGEventSourceSecondsSinceLastEventType(HID, ANY) }).ok()
}

/// When a process started, in microseconds since 1970, from the system.
pub fn started(pid: i32) -> Option<u64> {
    let mut i: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut i).cast(), size) };
    (pid > 0 && n == size).then(|| i.pbi_start_tvsec * 1_000_000 + i.pbi_start_tvusec)
}

pub fn pids() -> Vec<i32> {
    let mut v = vec![0i32; 8192];
    let n = unsafe { libc::proc_listallpids(v.as_mut_ptr().cast(), (v.len() * size_of::<i32>()) as i32) };
    v.truncate(n.max(0) as usize);
    v
}

/// The app of a process; None for a process that is not an app.
pub fn running(pid: i32) -> Option<Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
}

pub const SHIFT: u64 = 1 << 17;
pub const CTRL: u64 = 1 << 18;
pub const ALT: u64 = 1 << 19;
pub const CMD: u64 = 1 << 20;

/// Where an event goes: to one process, the pointer and the app in front stay; or to the system, as the user's own.
#[derive(Clone, Copy, PartialEq)]
pub enum To {
    Pid(i32),
    System,
}

fn source() -> Option<Retained<AnyObject>> {
    const PRIVATE: i32 = -1;
    let src = own(unsafe { CGEventSourceCreate(PRIVATE) })?;
    // else the user's own input is held back for a moment after each event
    unsafe { CGEventSourceSetLocalEventsSuppressionInterval(&*src, 0.0) };
    Some(src)
}

fn send(e: &AnyObject, to: To) {
    match to {
        To::Pid(pid) => unsafe { CGEventPostToPid(pid, e) },
        To::System => unsafe { CGEventPost(0, e) },
    }
}

/// One key down and up. `text`: the characters it stands for; None leaves them to the keyboard layout.
pub fn key(to: To, code: u16, flags: u64, text: Option<&str>) {
    let Some(src) = source() else { return };
    let units: Option<Vec<u16>> = text.map(|t| t.encode_utf16().collect());
    for down in [true, false] {
        let Some(e) = own(unsafe { CGEventCreateKeyboardEvent(&*src, code, down) }) else { return };
        if let Some(u) = &units {
            unsafe { CGEventKeyboardSetUnicodeString(&*e, u.len(), u.as_ptr()) };
        }
        unsafe { CGEventSetFlags(&*e, flags) };
        send(&e, to);
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// The key that types this character without modifiers on the user's keyboard layout (on AZERTY, "a" is not key 0).
pub fn key_code(c: &str) -> Option<u16> {
    let src = source()?;
    (0..51).find(|code| {
        let (mut out, mut n) = ([0u16; 4], 0);
        if let Some(e) = own(unsafe { CGEventCreateKeyboardEvent(&*src, *code, true) }) {
            unsafe { CGEventKeyboardGetUnicodeString(&*e, 4, &mut n, out.as_mut_ptr()) };
        }
        String::from_utf16_lossy(&out[..n.min(4)]) == c
    })
}

/// Where the user's pointer is.
pub fn pointer() -> Option<(f64, f64)> {
    own(unsafe { CGEventCreate(std::ptr::null()) }).map(|e| unsafe { CGEventGetLocation(&*e) }).map(|p| (p.x, p.y))
}

/// How often the one function that moves the pointer ran.
#[cfg(test)]
pub static POINTER_USED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Do `act` with the real pointer at a point, then put the pointer back.
fn with_pointer(x: f64, y: f64, act: impl FnOnce(&AnyObject, Pair)) {
    #[cfg(test)]
    POINTER_USED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (Some(src), Some(old)) = (source(), pointer()) else { return };
    const MOUSE_MOVED: u32 = 5;
    let at = Pair { x, y };
    if let Some(e) = own(unsafe { CGEventCreateMouseEvent(&*src, MOUSE_MOVED, at, 0) }) {
        send(&e, To::System);
    }
    std::thread::sleep(Duration::from_millis(30));
    act(&src, at);
    // the app must have taken the events before the pointer leaves
    std::thread::sleep(Duration::from_millis(80));
    unsafe { CGWarpMouseCursorPosition(Pair { x: old.0, y: old.1 }) };
}

/// A real click with the left button.
pub fn click(x: f64, y: f64) {
    const CLICK_STATE: u32 = 1;
    with_pointer(x, y, |src, at| {
        for kind in [1, 2] {   // left button down, up
            let Some(e) = own(unsafe { CGEventCreateMouseEvent(src, kind, at, 0) }) else { return };
            unsafe {
                CGEventSetIntegerValueField(&*e, CLICK_STATE, 1);
                CGEventSetFlags(&*e, 0);
            }
            send(&e, To::System);
            std::thread::sleep(Duration::from_millis(30));
        }
    });
}

/// The real wheel at a point, in lines; up and left are positive.
pub fn wheel(x: f64, y: f64, dy: i32, dx: i32) {
    with_pointer(x, y, |src, _| {
        const LINES: u32 = 1;
        if let Some(e) = own(unsafe { CGEventCreateScrollWheelEvent2(src, LINES, 2, dy, dx, 0) }) {
            send(&e, To::System);
        }
    });
}
