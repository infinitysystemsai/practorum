// Safe wrappers over the Accessibility, window list, process and event calls of macOS. Every object another app sent is
// type-checked before use and released when dropped. How events are built follows EventPoster.swift of Freefall 0.3.0,
// MIT, Copyright (c) 2026 Freefall contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::ffi::c_void;
use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::ptr::NonNull;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, ClassType, DowncastTarget};
use objc2_app_kit::{NSRunningApplication, NSWindow};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSPoint, NSRange, NSString};

use crate::desk::driver::{Fail, MOUSE_MOVED};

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
    fn CFHash(o: Obj) -> usize;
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
    fn CGEventKeyboardSetUnicodeString(e: Obj, len: usize, text: *const u16);
    fn CGEventCreateMouseEvent(src: Obj, kind: u32, at: Pair, button: u32) -> *mut AnyObject;
    fn CGEventCreateScrollWheelEvent2(src: Obj, units: u32, wheels: u32, a: i32, b: i32, c: i32) -> *mut AnyObject;
    fn CGEventSetFlags(e: Obj, flags: u64);
    fn CGEventSetIntegerValueField(e: Obj, field: u32, value: i64);
    fn CGEventPost(tap: u32, e: Obj);
    fn CGEventPostToPid(pid: i32, e: Obj);
    fn CGWarpMouseCursorPosition(at: Pair) -> i32;
}

/// # Safety
/// `p` is null or the result of a Create or Copy call, which we own from here on.
unsafe fn own(p: *mut AnyObject) -> Option<Retained<AnyObject>> {
    unsafe { Retained::from_raw(p) }
}

fn cast<T: DowncastTarget>(o: Retained<AnyObject>) -> Option<Retained<T>> {
    o.downcast::<T>().ok()
}

/// Not `to_string`, which ends the program on half a surrogate pair; another app may send one.
pub fn string(s: &NSString) -> String {
    let mut units = vec![0u16; s.length()];
    if let Some(p) = NonNull::new(units.as_mut_ptr()).filter(|_| !units.is_empty()) {
        // SAFETY: the buffer has room for the whole range
        unsafe { s.getCharacters_range(p, NSRange::new(0, units.len())) };
    }
    String::from_utf16_lossy(&units)
}

/// A string another app sent.
pub fn text_of(o: Retained<AnyObject>) -> Option<String> {
    cast::<NSString>(o).map(|s| string(&s))
}

/// What a field holds: an empty one answers "no value". None: an odd answer.
pub fn value_text(answer: Result<Retained<AnyObject>, i32>) -> Option<String> {
    const NO_VALUE: i32 = -25212;
    match answer {
        Err(NO_VALUE) => Some(String::new()),
        r => r.ok().and_then(text_of),
    }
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

impl Eq for Ax {}

impl Hash for Ax {
    fn hash<H: Hasher>(&self, h: &mut H) {
        unsafe { CFHash(&*self.0) }.hash(h);
    }
}

const FAILURE: i32 = -25200;
// Answers that mean "there is no such attribute".
const ABSENT: [i32; 3] = [-25205, -25208, -25212];
// Failure, illegal argument, no such element: real apps answer these here and there for an element that is fine.
const ODD_CODES: [i32; 3] = [FAILURE, -25201, INVALID];
// Where an odd answer may hide a dialog or a whole part of the window.
const STRICT: [&str; 8] = ["AXRole", "AXSubrole", "AXParent", "AXChildren", "AXModal", "AXWindows", "AXFocusedWindow", "AXDefaultButton"];

/// A native text area answers "failure" for an identifier it does not have. These two only name a control that nothing
/// else names, and a control without a name is never judged safe. A text area answers so for its description too; for every
/// other role that may be the only place that says "Delete". `role`: "" when it is not known.
pub fn absent(name: &str, role: &str, code: i32) -> bool {
    ABSENT.contains(&code)
        || (code == FAILURE && (matches!(name, "AXIdentifier" | "AXPlaceholderValue") || (name, role) == ("AXDescription", "AXTextArea")))
}

thread_local! {
    static MISSED: Cell<u32> = const { Cell::new(0) };
    static ODD: Cell<u32> = const { Cell::new(0) };
}

/// How many questions of this thread got no proper answer so far, of any process. The same number before and after a
/// reading means that all of it was read; so no caller has to look at each single answer.
pub fn missed() -> u32 {
    MISSED.get()
}

/// The same for odd answers about one thing only. The caller decides what that thing is worth.
pub fn odd() -> u32 {
    ODD.get()
}

fn count(name: &str, role: &str, code: i32) {
    if code == 0 || absent(name, role, code) {
        return;
    }
    let kind = if ODD_CODES.contains(&code) && !STRICT.contains(&name) { &ODD } else { &MISSED };
    kind.set(kind.get() + 1);
}

fn miss_unless(fine: bool) {
    if !fine {
        MISSED.set(MISSED.get() + 1);
    }
}

// In the answer to many questions, an error stands in the place of the value.
fn error_of(o: &AnyObject) -> Option<i32> {
    const ERROR: u32 = 5;
    let mut code = 0i32;
    let ok = unsafe { CFGetTypeID(o) == AXValueGetTypeID() && AXValueGetValue(o, ERROR, (&raw mut code).cast()) != 0 };
    ok.then_some(code)
}

/// In the answer to many questions: this one was answered with "failure".
pub fn failed(o: &AnyObject) -> bool {
    error_of(o) == Some(FAILURE)
}

impl Ax {
    /// The timeout set on the system-wide element holds for every element this process talks to.
    pub fn limit_calls() {
        if let Some(all) = unsafe { own(AXUIElementCreateSystemWide()) } {
            unsafe { AXUIElementSetMessagingTimeout(&*all, CALL) };
        }
    }
    pub fn app(pid: i32) -> Option<Ax> {
        unsafe { own(AXUIElementCreateApplication(pid)) }.map(Ax)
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
        count(name, "", code);
        unsafe { own(out) }.filter(|_| code == 0).ok_or(code)
    }
    /// Many attributes in one call, in the order of `names`; a missing one has another type and fails its cast.
    /// Err(INVALID): the element is gone, which the caller must judge.
    pub fn many(&self, names: &[&str]) -> Result<Vec<Retained<AnyObject>>, i32> {
        let keys = NSArray::from_retained_slice(&names.iter().map(|n| NSString::from_str(n)).collect::<Vec<_>>());
        let mut out = std::ptr::null_mut();
        let code = self.ask(|| unsafe { AXUIElementCopyMultipleAttributeValues(&*self.0, &*keys, 0, &mut out) });
        miss_unless(code == 0 || code == INVALID);
        let all = unsafe { own(out) }.filter(|_| code == 0).and_then(cast::<NSArray>).ok_or(code)?;
        let all: Vec<_> = all.iter().collect();
        let role = names.iter().position(|n| *n == "AXRole").and_then(|i| text_of(all.get(i)?.clone())).unwrap_or_default();
        all.iter().zip(names).for_each(|(o, n)| count(n, &role, error_of(o).unwrap_or(0)));
        miss_unless(all.len() == names.len());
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
        unsafe { own(AXValueCreate(RANGE, (&raw const r).cast())) }.map_or(INVALID, |v| self.set(name, &v))
    }
    pub fn actions(&self) -> Vec<String> {
        let mut out = std::ptr::null_mut();
        let code = self.ask(|| unsafe { AXUIElementCopyActionNames(&*self.0, &mut out) });
        miss_unless(code != CANNOT_COMPLETE);
        unsafe { own(out) }.and_then(cast::<NSArray>).map(|a| a.iter().filter_map(text_of).collect()).unwrap_or_default()
    }
    /// Not through `ask`: a press that opens a dialog runs into the timeout though the app is well.
    pub fn perform(&self, action: &str) -> i32 {
        unsafe { AXUIElementPerformAction(&*self.0, &*NSString::from_str(action)) }
    }
    /// The app's own element at a point of the screen, whatever other app covers it.
    pub fn at(&self, x: f64, y: f64) -> Option<Ax> {
        let (code, el) = self.at_point(x, y);
        miss_unless(code == 0 || ABSENT.contains(&code));
        el
    }
    fn at_point(&self, x: f64, y: f64) -> (i32, Option<Ax>) {
        let mut out = std::ptr::null_mut();
        let code = self.ask(|| unsafe { AXUIElementCopyElementAtPosition(&*self.0, x as f32, y as f32, &mut out) });
        (code, unsafe { own(out) }.filter(|_| code == 0).and_then(el_of))
    }
    /// A web page in a covered window tells Accessibility nothing new until it is asked what is at one of its points.
    pub fn nudge(&self, f: Frame) {
        self.at_point(f[0] + f[2] / 2.0, f[1] + f[3] / 2.0);
    }
}

/// A window as the window server knows it.
#[derive(Clone)]
pub struct CgWin {
    /// "" without the Screen Recording permission.
    pub title: String,
    pub wid: u32,
    pub pid: i32,
    pub layer: i64,
    pub alpha: f64,
    pub frame: Frame,
}

/// The layer of every menu that is open: of a button, of a right click, of the menu bar. The list of a combo box and of word
/// completion is on another one: there the letters still go to the field.
pub const MENU: i64 = 101;

/// The windows on the screen, front to back, without our own arrow.
pub fn windows() -> Vec<CgWin> {
    crate::desk::arrow::left_out(all_windows())
}

pub fn all_windows() -> Vec<CgWin> {
    const ON_SCREEN_NO_DESKTOP: u32 = 1 | 16;
    let Some(all) = unsafe { own(CGWindowListCopyWindowInfo(ON_SCREEN_NO_DESKTOP, 0)) }.and_then(cast::<NSArray>) else { return vec![] };
    all.iter().filter_map(|w| {
        let w = cast::<NSDictionary>(w)?;
        let at = |d: &NSDictionary, k: &str| d.objectForKey(&NSString::from_str(k));
        let num = |k: &str| at(&w, k).and_then(num_of);
        let b = at(&w, "kCGWindowBounds").and_then(cast::<NSDictionary>)?;
        let side = |k: &str| at(&b, k).and_then(num_of);
        Some(CgWin {
            title: at(&w, "kCGWindowName").and_then(text_of).unwrap_or_default(),
            wid: num("kCGWindowNumber")? as u32,
            pid: num("kCGWindowOwnerPID")? as i32,
            layer: num("kCGWindowLayer")? as i64,
            alpha: num("kCGWindowAlpha").unwrap_or(1.0),
            frame: [side("X")?, side("Y")?, side("Width")?, side("Height")?],
        })
    }).collect()
}

/// The numbers of the windows that can take a click at this point of the screen, the top one first. macOS's own test, so without
/// windows that let clicks through and without clear parts. A process without NSApplication gets none.
pub fn windows_at(x: f64, y: f64) -> Vec<u32> {
    const MOST: usize = 64;   // the order may change between two questions, so this may go in a circle
    let Some(first) = displays().into_iter().find(|d| (d[0], d[1]) == (0.0, 0.0)) else { return vec![] };
    let at = NSPoint::new(x, first[3] - y);   // AppKit counts up from the bottom of the first display
    let mut all = vec![];
    while all.len() < MOST {
        let below = all.last().map_or(0, |n: &u32| *n as isize);
        // not the declared function: it wants the main thread, which may be busy for long, and this answers on any
        let n: isize = unsafe { msg_send![NSWindow::class(), windowNumberAtPoint: at, belowWindowWithWindowNumber: below] };
        match u32::try_from(n) {
            Ok(n) if n > 0 => all.push(n),
            _ => break,
        }
    }
    all
}

pub fn displays() -> Vec<Frame> {
    let (mut ids, mut n) = ([0u32; 16], 0);
    unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut n) };
    ids.iter().take(n as usize).map(|id| { let r = unsafe { CGDisplayBounds(*id) }; [r.at.x, r.at.y, r.size.x, r.size.y] }).collect()
}

/// Locked, or another user's session is in front. Not readable counts as locked.
pub fn locked() -> bool {
    let Some(d) = unsafe { own(CGSessionCopyCurrentDictionary()) }.and_then(cast::<NSDictionary>) else { return true };
    let is = |k: &str| d.objectForKey(&NSString::from_str(k)).and_then(num_of).map(|n| n != 0.0);
    is("CGSSessionScreenIsLocked") == Some(true) || is("kCGSSessionOnConsoleKey") == Some(false)
}

pub fn front_pid() -> Option<i32> {
    let (mut psn, mut pid) = ([0u32; 2], 0);
    let ok = unsafe { GetFrontProcess(&mut psn) == 0 && GetProcessPID(&psn, &mut pid) == 0 };
    (ok && pid > 0).then_some(pid)
}

pub fn since(event: u32) -> Option<Duration> {
    const HID: i32 = 1;
    Duration::try_from_secs_f64(unsafe { CGEventSourceSecondsSinceLastEventType(HID, event) }).ok()
}

/// Time since the last input of any kind on the keyboard or pointer.
pub fn idle() -> Option<Duration> {
    const ANY: u32 = u32::MAX;
    since(ANY)
}

/// Time since the last click with the left button.
pub fn clicked() -> Option<Duration> {
    const LEFT_DOWN: u32 = 1;
    since(LEFT_DOWN)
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
    let src = unsafe { own(CGEventSourceCreate(PRIVATE)) }?;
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
pub fn key(to: To, code: u16, flags: u64, text: Option<&[u16]>) {
    let Some(src) = source() else { return };
    for down in [true, false] {
        let Some(e) = (unsafe { own(CGEventCreateKeyboardEvent(&*src, code, down)) }) else { return };
        if let Some(u) = text {
            unsafe { CGEventKeyboardSetUnicodeString(&*e, u.len(), u.as_ptr()) };
        }
        unsafe { CGEventSetFlags(&*e, flags) };
        send(&e, to);
        std::thread::sleep(Duration::from_millis(8));
    }
}

// ---------- the keyboard layout ----------

/// What the keys of a layout type: plain, with Shift, with Command, with both; "" for nothing. With Command some layouts are
/// another one: the key of a Bulgarian "," is ⌘Q.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout(Vec<[String; 4]>);

impl Layout {
    pub(super) fn of(types: impl Fn(u16, usize) -> String) -> Layout {
        Layout((0..51).map(|code| std::array::from_fn(|i| types(code, i))).collect())
    }
    pub fn types(&self, code: u16, shift: bool, cmd: bool) -> &str {
        self.0.get(usize::from(code)).map_or("", |k| &k[usize::from(shift) + 2 * usize::from(cmd)])
    }
    /// The key that types this character in this state, small or capital with Shift.
    pub fn key(&self, c: &str, shift: bool, cmd: bool) -> Option<u16> {
        (0..51).find(|code| {
            let t = self.types(*code, shift, cmd);
            t == c || (shift && t.to_lowercase() == c)
        })
    }
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const AnyObject;
    static kTISNotifySelectedKeyboardInputSourceChanged: *const AnyObject;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut AnyObject;
    fn TISGetInputSourceProperty(source: *const AnyObject, key: *const AnyObject) -> *const c_void;
    fn CFDataGetBytePtr(data: *const c_void) -> *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(layout: *const c_void, code: u16, action: u16, mods: u32, keyboard: u32, options: u32, dead: *mut u32, max: usize, n: *mut usize, out: *mut u16) -> i32;
}

/// What a key types on this layout with these modifiers (1: Command, 2: Shift). Only on the main thread, as all of TIS.
fn translate(source: &AnyObject, code: u16, mods: u32) -> Option<String> {
    let data = unsafe { TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) };
    if data.is_null() {
        return None;
    }
    let (mut out, mut n, mut dead) = ([0u16; 4], 0, 0);
    let r = unsafe { UCKeyTranslate(CFDataGetBytePtr(data), code, 0, mods, LMGetKbdType().into(), 0, &mut dead, 4, &mut n, out.as_mut_ptr()) };
    // an accent that waits for its letter is no character yet
    Some(if r != 0 || dead != 0 { String::new() } else { String::from_utf16_lossy(&out[..n.min(4)]).replace(char::is_control, "") })
}

fn read(source: &AnyObject) -> Option<Layout> {
    translate(source, 0, 0)?;
    Some(Layout::of(|code, i| translate(source, code, [0, 2, 1, 3][i]).unwrap_or_default()))
}

/// The user's keyboard layout, read now; None: macOS gives none, or the main thread, where it must be read, did not come to it.
/// Never kept: it may be another one a moment later, also because another app came to the front.
pub fn layout(limit: Duration) -> Option<Layout> {
    let now = || unsafe { own(TISCopyCurrentKeyboardLayoutInputSource()) }.and_then(|s| read(&s));
    let (send, got) = std::sync::mpsc::channel();
    crate::desk::arrow::on_main(move |_| _ = send.send(now()));
    got.recv_timeout(limit).ok().flatten()
}

/// When macOS last said that the layout changed.
static CHANGED: Mutex<Option<Instant>> = Mutex::new(None);

pub fn layout_changed_at() -> Option<Instant> {
    *CHANGED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Within the last second: what was read of the layout since then may still be the old one.
pub fn lately(changed: Instant) -> bool {
    changed.elapsed() < Duration::from_secs(1)
}

pub fn layout_changed() -> bool {
    layout_changed_at().is_some_and(lately)
}

type Told = extern "C" fn(*const c_void, *const c_void, *const AnyObject, *const c_void, *const c_void);

extern "C" fn told(_: *const c_void, _: *const c_void, _: *const AnyObject, _: *const c_void, _: *const c_void) {
    *CHANGED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    crate::desk::hotkey::wake();
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFNotificationCenterGetDistributedCenter() -> *const c_void;
    fn CFNotificationCenterAddObserver(center: *const c_void, observer: *const c_void, told: Told, name: *const AnyObject, object: *const c_void, behavior: isize);
}

/// Called once, on the main thread. Not through NSNotificationCenter: it holds these back while another app is in front,
/// which is when they count.
pub fn watch_layout() {
    const AT_ONCE: isize = 4;
    unsafe {
        CFNotificationCenterAddObserver(CFNotificationCenterGetDistributedCenter(), std::ptr::null(), told,
            kTISNotifySelectedKeyboardInputSourceChanged, std::ptr::null(), AT_ONCE);
    }
}

/// For a test that needs the main thread: runs it (`test`, its whole name) once more in a process of its own, and gives None
/// here. There: every layout of this Mac, none of them chosen.
#[cfg(test)]
pub fn installed(test: &str) -> Option<Vec<(String, Layout, Retained<AnyObject>)>> {
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        static kTISPropertyInputSourceID: *const AnyObject;
        fn TISCreateInputSourceList(which: *const c_void, all: bool) -> *mut AnyObject;
    }
    const OWN: &str = "PRACTORUM_TEST_LAYOUTS";
    if std::env::var_os(OWN).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args([test, "--exact", "--test-threads=1", "--nocapture"]).env(OWN, "1").output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        println!("{said}");
        assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
        return None;
    }
    let all = unsafe { own(TISCreateInputSourceList(std::ptr::null(), true)) }.and_then(cast::<NSArray>).unwrap();
    Some(all.iter().filter_map(|s| {
        let id = unsafe { &*TISGetInputSourceProperty(&*s, kTISPropertyInputSourceID).cast::<NSString>() };
        Some((string(id), read(&s)?, s))
    }).collect())
}

/// What macOS makes of an event with this key and these flags on this layout.
#[cfg(test)]
pub fn comes_out(source: &AnyObject, code: u16, flags: u64) -> String {
    let mods = [(CMD, 1), (SHIFT, 2), (ALT, 8), (CTRL, 16)].iter().filter(|m| flags & m.0 != 0).map(|m| m.1).sum();
    translate(source, code, mods).unwrap()
}

/// Where the user's pointer is.
pub fn pointer() -> Option<(f64, f64)> {
    unsafe { own(CGEventCreate(std::ptr::null())) }.map(|e| unsafe { CGEventGetLocation(&*e) }).map(|p| (p.x, p.y))
}

/// How often the one function that moves the pointer ran.
#[cfg(test)]
pub static POINTER_USED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Do `act` with the real pointer at a point, then put the pointer back, if the user did not take it. `may` is asked when the
/// pointer is there; an error: nothing was done.
fn with_pointer(x: f64, y: f64, may: impl Fn() -> Result<(), Fail>, act: impl FnOnce(&AnyObject, Pair)) -> Result<(), Fail> {
    #[cfg(test)]
    POINTER_USED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (Some(src), Some(old)) = (source(), pointer()) else { return Err(Fail::LookAgain) };
    const MOVED: u32 = 5;
    let at = Pair { x, y };
    if let Some(e) = unsafe { own(CGEventCreateMouseEvent(&*src, MOVED, at, 0)) } {
        send(&e, To::System);
    }
    std::thread::sleep(Duration::from_millis(30));
    let still = may();
    if still.is_ok() {
        act(&src, at);
        // the app must have taken the events before the pointer leaves
        std::thread::sleep(Duration::from_millis(80));
    }
    // moved from there by the user: it stays where they have it, and the caller sees that
    if pointer().is_none_or(|p| (p.0 - x).hypot(p.1 - y) <= MOUSE_MOVED) {
        unsafe { CGWarpMouseCursorPosition(Pair { x: old.0, y: old.1 }) };
    }
    still
}

/// A real click with the left button.
pub fn click(x: f64, y: f64, may: impl Fn() -> Result<(), Fail>) -> Result<(), Fail> {
    const CLICK_STATE: u32 = 1;
    with_pointer(x, y, may, |src, at| {
        for kind in [1, 2] {   // left button down, up
            let Some(e) = (unsafe { own(CGEventCreateMouseEvent(src, kind, at, 0)) }) else { return };
            unsafe {
                CGEventSetIntegerValueField(&*e, CLICK_STATE, 1);
                CGEventSetFlags(&*e, 0);
            }
            send(&e, To::System);
            std::thread::sleep(Duration::from_millis(30));
        }
    })
}

/// The real wheel at a point, in lines; up and left are positive.
pub fn wheel(x: f64, y: f64, dy: i32, dx: i32, may: impl Fn() -> Result<(), Fail>) -> Result<(), Fail> {
    with_pointer(x, y, may, |src, _| {
        const LINES: u32 = 1;
        if let Some(e) = unsafe { own(CGEventCreateScrollWheelEvent2(src, LINES, 2, dy, dx, 0)) } {
            send(&e, To::System);
        }
    })
}
