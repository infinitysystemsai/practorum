//! The questions for Windows. The picture by Windows.Graphics.Capture and the posted messages follow Freefall 0.3.0
//! (clients/windows/src/win/capture.rs, background.rs): MIT License, Copyright (c) 2026 Freefall contributors.
use std::ffi::c_void;
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows::Win32::Security::*;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, BSTR, HSTRING, Interface, PCWSTR, PWSTR, w};

use crate::report::{ask, ask_for, heading, line, out, yes_no};

/// Where every app stands, and the app the user works in, over it. The runner's screen has 1024x768.
const PLACE: [i32; 4] = [60, 60, 640, 560];
const OVER: [i32; 4] = [40, 40, 690, 620];
const TAG: usize = 0x0DE5_0001;

fn e<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}
fn nap(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms))
}
fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

pub fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    match std::env::args().nth(1).as_deref() {
        None => whole(),
        Some("rights") => rights(),
        Some("apps") => apps(),
        Some("nudge") => {
            // the part of "somebody else's input": another process, without our mark
            mouse(&[(MOUSEEVENTF_MOVE, 3, 3, 0)], 0);
        }
        Some("type") => (b'A'..=b'E').for_each(|k| keys(&[(k as u16, false), (k as u16, true)])),
        Some("click") => {
            let at: Vec<i32> = std::env::args().skip(2).filter_map(|n| n.parse().ok()).collect();
            click_at(at[0], at[1]);
        }
        Some("bring") => bring(&std::env::args().skip(2).collect::<Vec<_>>()),
        Some("card") => card(&std::env::args().skip(2).collect::<Vec<_>>()),
        Some(x) => panic!("what is {x}?"),
    }
}

/// The runner's own process has the rights of an administrator. Everything but the rights themselves is asked by a copy of
/// this program with the rights of a normal app, as Practorum has on a person's computer.
fn whole() {
    heading("Windows: rights");
    ask("Windows version", || {
        let v = Command::new("cmd").args(["/c", "ver"]).output().map_err(e)?;
        Ok(String::from_utf8_lossy(&v.stdout).trim().to_string())
    });
    ask("Is user account control on here", || {
        let v = Command::new("reg").args(["query", r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System", "/v", "EnableLUA"]).output().map_err(e)?;
        let t = String::from_utf8_lossy(&v.stdout).to_string();
        Ok(format!("{} ({})", yes_no(t.contains("0x1")), t.split_whitespace().last().unwrap_or("?")))
    });
    ask("Integrity level of this process", || Ok(format!("{:#x}", integrity(std::process::id())?)));
    let mut high = test_app("high", &[]).expect("the test app");
    let pid = high.id();
    ask("Integrity level of an app that it starts", move || Ok(format!("{:#x}", integrity(pid)?)));
    let code = as_normal_app("rights", 120);
    ask("A copy with fewer rights can be started", move || code.map(|c| format!("yes (it ended with {c})")));
    let _ = high.kill();
    let _ = high.wait();
    line(&match as_normal_app("apps", 900) {
        Ok(0) => "\nThe questions about apps ran to the end.".to_string(),
        other => format!("\nerror: the questions about apps ended with {other:?}"),
    });
}

fn integrity(pid: u32) -> Result<u32, String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(|x| format!("the process does not open: {x}"))?;
        let mut t = HANDLE::default();
        let r = OpenProcessToken(p, TOKEN_QUERY, &mut t).map_err(|x| format!("its token does not open: {x}"));
        let _ = CloseHandle(p);
        r?;
        let mut buf = [0u64; 16];
        let mut n = 0;
        let r = GetTokenInformation(t, TokenIntegrityLevel, Some(buf.as_mut_ptr().cast()), 128, &mut n).map_err(e);
        let _ = CloseHandle(t);
        r?;
        let sid = (*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        Ok(*GetSidSubAuthority(sid, *GetSidSubAuthorityCount(sid) as u32 - 1))
    }
}

/// This program again, with medium integrity, as any app that a person starts. Gives its exit code.
fn as_normal_app(what: &str, seconds: u32) -> Result<u32, String> {
    unsafe {
        let (mut mine, mut less) = (HANDLE::default(), HANDLE::default());
        OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut mine).map_err(e)?;
        // still the administrator's account, so an app may write that in its title; a program with the filtered token of user
        // account control does not start on this machine
        DuplicateTokenEx(mine, TOKEN_ALL_ACCESS, None, SecurityImpersonation, TokenPrimary, &mut less).map_err(e)?;
        let mut sid = PSID::default();
        ConvertStringSidToSidW(w!("S-1-16-8192"), &mut sid).map_err(e)?;
        let label = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid, Attributes: 0x20 } };
        SetTokenInformation(less, TokenIntegrityLevel, (&raw const label).cast(), size_of_val(&label) as u32 + GetLengthSid(sid)).map_err(e)?;
        let exe = std::env::current_exe().map_err(e)?;
        let mut cmd: Vec<u16> = format!("\"{}\" {what}\0", exe.display()).encode_utf16().collect();
        let env: Vec<u16> = std::env::vars().flat_map(|(k, v)| format!("{k}={v}\0").encode_utf16().collect::<Vec<_>>()).chain([0]).collect();
        let start = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut p = PROCESS_INFORMATION::default();
        CreateProcessWithTokenW(less, CREATE_PROCESS_LOGON_FLAGS(0), None, Some(PWSTR(cmd.as_mut_ptr())), CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            Some(env.as_ptr().cast()), None, &start, &mut p).map_err(e)?;
        if WaitForSingleObject(p.hProcess, seconds * 1000) != WAIT_OBJECT_0 {
            let _ = TerminateProcess(p.hProcess, 99);
            return Err(format!("it did not end within {seconds} s"));
        }
        let mut code = 0;
        GetExitCodeProcess(p.hProcess, &mut code).map_err(e)?;
        Ok(code)
    }
}

// ---- apps and windows

fn log_of(name: &str) -> PathBuf {
    out().join(format!("app-{name}.log"))
}

fn test_app(name: &str, args: &[String]) -> Result<Child, String> {
    let log = std::fs::File::create(log_of(name)).map_err(e)?;
    Command::new(std::env::var("DESK_APP").map_err(e)?).args(args).stdin(Stdio::null()).stdout(log).spawn().map_err(e)
}

fn top_windows() -> Vec<isize> {
    unsafe extern "system" fn add(h: HWND, p: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                (*(p.0 as *mut Vec<isize>)).push(h.0 as isize);
            }
        }
        TRUE
    }
    let mut all: Vec<isize> = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut all as isize)) };
    all
}

fn title(h: isize) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd(h), &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn class(h: isize) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd(h), &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn pid_of(h: isize) -> (u32, u32) {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
    (thread, pid)
}

fn name(h: isize) -> String {
    if h == 0 { "nothing".into() } else { format!("{:?} of class {}", title(h), class(h)) }
}

fn wait_for(seconds: u64, mut f: impl FnMut() -> bool) -> Option<Duration> {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(seconds) {
        if f() {
            return Some(t.elapsed());
        }
        nap(50);
    }
    None
}

fn window(seconds: u64, fits: impl Fn(isize) -> bool) -> Result<isize, String> {
    let mut found = 0;
    wait_for(seconds, || {
        found = top_windows().into_iter().find(|h| fits(*h)).unwrap_or(0);
        found != 0
    });
    if found == 0 { Err(format!("its window did not come; there are: {:?}", top_windows().into_iter().map(title).filter(|t| !t.is_empty()).collect::<Vec<_>>())) } else { Ok(found) }
}

fn place(h: isize, r: [i32; 4]) {
    unsafe {
        let _ = SetWindowPos(hwnd(h), None, r[0], r[1], r[2], r[3], SWP_NOACTIVATE | SWP_NOZORDER);
    }
}

fn rect(h: isize) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd(h), &mut r);
    }
    r
}

// ---- who has the front, the focus and the pointer

static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Every window that was really in front since the last look, as GetForegroundWindow said it about once a millisecond.
static FRONTS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

fn watch_events() {
    unsafe extern "system" fn seen(_: HWINEVENTHOOK, event: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
        if event == EVENT_SYSTEM_FOREGROUND {
            EVENTS.lock().unwrap().push(name(h.0 as isize));
        }
    }
    std::thread::spawn(|| loop {
        let h = unsafe { GetForegroundWindow() }.0 as isize;
        let mut all = FRONTS.lock().unwrap();
        if all.last() != Some(&h) {
            all.push(h);
        }
        drop(all);
        nap(1);
    });
    std::thread::spawn(|| unsafe {
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(seen), 0, 0, WINEVENT_OUTOFCONTEXT);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
struct Now {
    front: isize,
    focus: isize,
    pointer: (i32, i32),
}

fn gui(thread: u32) -> GUITHREADINFO {
    let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetGUIThreadInfo(thread, &mut g);
    }
    g
}

fn now() -> Now {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        Now { front: GetForegroundWindow().0 as isize, focus: gui(0).hwndFocus.0 as isize, pointer: (p.x, p.y) }
    }
}

fn moved(before: Now, after: Now) -> String {
    let mut all = Vec::new();
    if before.front != after.front {
        all.push(format!("**THE FRONT WINDOW CHANGED** to {}", name(after.front)));
    }
    if before.focus != after.focus {
        all.push(format!("**THE FOCUS CHANGED** to {}", name(after.focus)));
    }
    if before.pointer != after.pointer {
        all.push(format!("**THE POINTER MOVED** from {:?} to {:?}", before.pointer, after.pointer));
    }
    let seen: Vec<String> = std::mem::take(&mut *FRONTS.lock().unwrap()).into_iter().filter(|h| *h != before.front && *h != after.front).map(name).collect();
    if !seen.is_empty() {
        all.push(format!("**IN FRONT FOR A MOMENT:** {}", seen.join(", ")));
    }
    if all.is_empty() {
        all.push("front, focus and pointer the same".into());
    }
    let events = std::mem::take(&mut *EVENTS.lock().unwrap());
    if !events.is_empty() && before.front == after.front {
        all.push(format!("Windows told of a change of the front window to {}, GetForegroundWindow {}", events.join(", "), if seen.is_empty() { "never said so" } else { "said so too" }));
    }
    all.join("; ")
}

/// For the test only, never for the product: an Alt key lets a process in the background bring a window forward.
fn force_front(h: isize) {
    for _ in 0..5 {
        if now().front == h {
            break;
        }
        keys(&[(VK_MENU.0, false), (VK_MENU.0, true)]);
        unsafe {
            let _ = SetForegroundWindow(hwnd(h));
        }
        nap(200);
    }
    nap(100);
    EVENTS.lock().unwrap().clear();
    FRONTS.lock().unwrap().clear();
}

// ---- input

fn keys(all: &[(u16, bool)]) {
    let i: Vec<INPUT> = all.iter().map(|(vk, up)| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT {
        wVk: VIRTUAL_KEY(*vk), wScan: unsafe { MapVirtualKeyW(*vk as u32, MAPVK_VK_TO_VSC) } as u16,
        dwFlags: if *up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: TAG } } }).collect();
    unsafe { SendInput(&i, size_of::<INPUT>() as i32) };
}

fn mouse(all: &[(MOUSE_EVENT_FLAGS, i32, i32, i32)], tag: usize) -> u32 {
    let i: Vec<INPUT> = all.iter().map(|(f, dx, dy, data)| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT {
        dx: *dx, dy: *dy, mouseData: *data as u32, dwFlags: *f, time: 0, dwExtraInfo: tag } } }).collect();
    unsafe { SendInput(&i, size_of::<INPUT>() as i32) }
}

fn click_at(x: i32, y: i32) -> u32 {
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let n = mouse(&[(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, (x * 65536 + w / 2) / w, (y * 65536 + h / 2) / h, 0), (MOUSEEVENTF_LEFTDOWN, 0, 0, 0), (MOUSEEVENTF_LEFTUP, 0, 0, 0)], TAG);
    nap(200);
    n
}

/// The user, who types in the app in front for as long as this lives. Gives how many keys went out.
struct Typist(Arc<AtomicBool>, std::thread::JoinHandle<u32>);

impl Typist {
    fn start() -> Self {
        let go = Arc::new(AtomicBool::new(true));
        let on = go.clone();
        Typist(go, std::thread::spawn(move || {
            let mut n = 0;
            let t = Instant::now();
            while on.load(SeqCst) && t.elapsed() < Duration::from_secs(12) {
                let k = b'A' as u16 + (n % 26) as u16;
                keys(&[(k, false), (k, true)]);
                n += 1;
                nap(15);
            }
            n
        }))
    }
    fn stop(self) -> u32 {
        self.0.store(false, SeqCst);
        self.1.join().unwrap_or(0)
    }
}

/// The letters that reached the app in front, as it printed them, from this place of its log on.
fn letters(from: usize) -> String {
    let t = std::fs::read_to_string(log_of("front")).unwrap_or_default();
    t.get(from..).unwrap_or("").lines().filter_map(|l| l.strip_prefix("char ")?.split(' ').next()?.parse::<u8>().ok()).map(char::from).collect()
}

fn typed(sent: u32, from: usize) -> String {
    let want: String = (0..sent).map(|n| (b'a' + (n % 26) as u8) as char).collect();
    wait_for(1, || letters(from).len() >= want.len());
    let got = letters(from).to_lowercase();
    if got == want { format!("all {sent} letters typed meanwhile reached the front app") } else {
        let same = want.bytes().zip(got.bytes()).take_while(|(a, b)| a == b).count();
        format!("**LETTERS LOST**: {sent} typed, {} reached the front app, the same up to number {same}, then {:?} for {:?}", got.len(), got[same..].chars().take(6).collect::<String>(), want[same..].chars().take(6).collect::<String>())
    }
}

// ---- UI Automation

struct Uia {
    uia: IUIAutomation2,
    cache: IUIAutomationCacheRequest,
}

struct Node {
    el: IUIAutomationElement,
    kind: i32,
    name: String,
    id: String,
    class: String,
    rect: RECT,
    can: Vec<&'static str>,
}

const PATTERNS: [(UIA_PROPERTY_ID, &str); 9] = [
    (UIA_IsInvokePatternAvailablePropertyId, "Invoke"), (UIA_IsValuePatternAvailablePropertyId, "Value"), (UIA_IsTogglePatternAvailablePropertyId, "Toggle"),
    (UIA_IsSelectionItemPatternAvailablePropertyId, "SelectionItem"), (UIA_IsExpandCollapsePatternAvailablePropertyId, "ExpandCollapse"),
    (UIA_IsScrollItemPatternAvailablePropertyId, "ScrollItem"), (UIA_IsScrollPatternAvailablePropertyId, "Scroll"),
    (UIA_IsLegacyIAccessiblePatternAvailablePropertyId, "Legacy"), (UIA_IsTextPatternAvailablePropertyId, "Text"),
];

impl Uia {
    fn new(auto_focus: bool) -> Result<Uia, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).map_err(e)?;
            uia.SetAutoSetFocus(auto_focus).map_err(e)?;
            uia.SetConnectionTimeout(2000).map_err(e)?;
            uia.SetTransactionTimeout(2000).map_err(e)?;
            let cache = uia.CreateCacheRequest().map_err(e)?;
            for p in [UIA_NamePropertyId, UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId].into_iter().chain(PATTERNS.map(|p| p.0)) {
                cache.AddProperty(p).map_err(e)?;
            }
            Ok(Uia { uia, cache })
        }
    }

    fn nodes(&self, h: isize) -> Result<Vec<Node>, String> {
        unsafe {
            let root = self.uia.ElementFromHandle(hwnd(h)).map_err(e)?;
            let all = root.FindAllBuildCache(TreeScope_Subtree, &self.uia.ControlViewCondition().map_err(e)?, &self.cache).map_err(e)?;
            let mut out = Vec::new();
            for i in 0..all.Length().map_err(e)? {
                let el = all.GetElement(i).map_err(e)?;
                let can = PATTERNS.iter().filter(|(p, _)| el.GetCachedPropertyValue(*p).ok().and_then(|v: VARIANT| bool::try_from(&v).ok()) == Some(true)).map(|p| p.1).collect();
                out.push(Node {
                    kind: el.CachedControlType().map(|c| c.0).unwrap_or(0),
                    name: el.CachedName().map(|s| s.to_string()).unwrap_or_default(),
                    id: el.CachedAutomationId().map(|s| s.to_string()).unwrap_or_default(),
                    class: el.CachedClassName().map(|s| s.to_string()).unwrap_or_default(),
                    rect: el.CachedBoundingRectangle().unwrap_or_default(),
                    can,
                    el,
                });
            }
            Ok(out)
        }
    }

    fn find(&self, h: isize, pick: Pick) -> Result<Node, String> {
        self.nodes(h)?.into_iter().find(pick).ok_or_else(|| "the control is not in the tree".into())
    }
}

type Pick = fn(&Node) -> bool;

#[derive(Clone, Copy, Debug)]
enum Do {
    Invoke,
    Set(&'static str),
    Toggle,
    Select,
    Expand,
    ScrollTo,
    ScrollDown,
    Legacy,
}

fn act(el: &IUIAutomationElement, what: Do) -> windows::core::Result<()> {
    unsafe {
        match what {
            Do::Invoke => el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke(),
            Do::Set(t) => el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)?.SetValue(&BSTR::from(t)),
            Do::Toggle => el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)?.Toggle(),
            Do::Select => el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)?.Select(),
            Do::Expand => el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)?.Expand(),
            Do::ScrollTo => el.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)?.ScrollIntoView(),
            Do::ScrollDown => el.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)?.Scroll(ScrollAmount_NoAmount, ScrollAmount_LargeIncrement),
            Do::Legacy => el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)?.DoDefaultAction(),
        }
    }
}

fn value(el: &IUIAutomationElement) -> String {
    unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|p| p.CurrentValue()) }.map(|v| v.to_string()).unwrap_or_default()
}

/// What shows that an act worked.
#[derive(Clone)]
enum Proof {
    Log(&'static str),
    Title(&'static str),
    Value(&'static str),
    Selected,
    Expanded,
    Has(&'static str),
    File(PathBuf, &'static str),
}

#[derive(Clone)]
struct App {
    name: &'static str,
    h: isize,
    front: isize,
}

impl App {
    fn log(&self) -> String {
        std::fs::read_to_string(log_of(self.name)).unwrap_or_default()
    }
}

fn proven(app: &App, u: &Uia, el: Option<&IUIAutomationElement>, p: &Proof, from: usize) -> bool {
    match p {
        Proof::Log(t) => app.log().get(from..).unwrap_or("").contains(t),
        Proof::Title(t) => title(app.h).contains(t),
        Proof::Value(t) => el.is_some_and(|el| value(el).contains(t)),
        Proof::Selected => el.is_some_and(|el| unsafe { el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|p| p.CurrentIsSelected()) }.is_ok_and(|b| b.as_bool())),
        Proof::Expanded => el.is_some_and(|el| unsafe { el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId).and_then(|p| p.CurrentExpandCollapseState()) }.is_ok_and(|s| s == ExpandCollapseState_Expanded)),
        Proof::Has(t) => u.nodes(app.h).is_ok_and(|all| all.iter().any(|n| n.name.contains(t))),
        Proof::File(p, t) => std::fs::read_to_string(p).unwrap_or_default().contains(t),
    }
}

/// One act by UI Automation on the covered app while the user types in the app in front.
fn by_uia(app: &App, auto_focus: bool, label: &str, pick: Pick, what: Do, proof: Proof) {
    force_front(app.front);
    let a = app.clone();
    let kind = match what { Do::Set(_) => "SetValue".to_string(), w => format!("{w:?}") };
    ask_for(15, &format!("{}: {kind} on {label}, AutoSetFocus {}", app.name, if auto_focus { "on" } else { "off" }), move || {
        let u = Uia::new(auto_focus)?;
        let n = u.find(a.h, pick)?;
        let (from, typed_from) = (a.log().len(), std::fs::read_to_string(log_of("front")).unwrap_or_default().len());
        let (before, typist) = (now(), Typist::start());
        nap(150);
        let t = Instant::now();
        let r = act(&n.el, what);
        let ms = t.elapsed().as_millis();
        let ok = wait_for(2, || proven(&a, &u, Some(&n.el), &proof, from)).is_some();
        let sent = typist.stop();
        nap(150);
        let letters = typed(sent, typed_from);
        let own: Vec<String> = a.log().get(from..).unwrap_or("").lines().take(8).map(str::to_string).collect();
        let letters = format!("{letters}; title {:?}{}", title(a.h), if a.name == "test" && own.is_empty() { "; **the app heard nothing**" } else { "" });
        Ok(format!("{}: call {} in {ms} ms; {}; {letters}{}", yes_no(ok), match r { Ok(()) => "ok".to_string(), Err(x) => format!("failed ({x})") },
            moved(before, now()), if own.is_empty() { String::new() } else { format!("; the app said: {}", own.join(", ")) }))
    });
}

fn dump(app: &App) {
    let a = app.clone();
    ask_for(20, &format!("{}: is there a tree", app.name), move || {
        let u = Uia::new(false)?;
        let t = Instant::now();
        let all = u.nodes(a.h)?;
        let ms = t.elapsed().as_millis();
        let text: String = all.iter().map(|n| format!("{} {:?} id={:?} class={:?} {:?} [{},{} {}x{}]\n", n.kind, n.name, n.id, n.class, n.can, n.rect.left, n.rect.top, n.rect.right - n.rect.left, n.rect.bottom - n.rect.top)).collect();
        std::fs::write(out().join(format!("tree-{}.txt", a.name)), text).map_err(e)?;
        Ok(format!("{}: {} controls in {ms} ms", yes_no(all.len() > 5), all.len()))
    });
}

// ---- posted messages

fn post(h: isize, msg: u32, w: usize, l: isize) -> Result<(), String> {
    unsafe { PostMessageW(Some(hwnd(h)), msg, WPARAM(w), LPARAM(l)) }.map_err(e)
}
fn point(x: i32, y: i32) -> isize {
    (((y as u16 as u32) << 16) | x as u16 as u32) as i32 as isize
}
fn post_key(h: isize, vk: u16) -> Result<(), String> {
    let scan = (unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } & 0xff) << 16;
    post(h, WM_KEYDOWN, vk as usize, (1 | scan) as isize)?;
    nap(30);
    post(h, WM_KEYUP, vk as usize, (1 | scan | 3 << 30) as i32 as isize)
}
fn post_click(h: isize, x: i32, y: i32) -> Result<(), String> {
    let mut p = POINT { x, y };
    unsafe {
        let _ = ScreenToClient(hwnd(h), &mut p);
    }
    post(h, WM_MOUSEMOVE, 0, point(p.x, p.y))?;
    post(h, WM_LBUTTONDOWN, 1, point(p.x, p.y))?;
    nap(30);
    post(h, WM_LBUTTONUP, 0, point(p.x, p.y))
}

/// The window of the app (it or one in it) that takes input at this point.
fn inner_at(top: isize, x: i32, y: i32) -> isize {
    let mut at = top;
    loop {
        let mut p = POINT { x, y };
        let child = unsafe {
            let _ = ScreenToClient(hwnd(at), &mut p);
            ChildWindowFromPointEx(hwnd(at), p, CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT)
        };
        if child.0.is_null() || child.0 as isize == at {
            return at;
        }
        at = child.0 as isize;
    }
}

#[derive(Clone, Copy)]
enum Post {
    Click,
    Text(&'static str),
    /// to the window that a browser keeps for old screen readers
    Inner(&'static str),
    Key(VIRTUAL_KEY),
    Wheel,
}

/// One posted message to the covered app: to its own focus window for text and keys, else to the window at the control.
fn by_post(app: &App, label: &str, pick: Pick, what: Post, proof: Proof) {
    force_front(app.front);
    let a = app.clone();
    ask_for(15, &format!("{}: posted {label}", app.name), move || {
        let u = Uia::new(false)?;
        let n = u.find(a.h, pick)?;
        let (x, y) = ((n.rect.left + n.rect.right) / 2, (n.rect.top + n.rect.bottom) / 2);
        let at = inner_at(a.h, x, y);
        let focus = gui(pid_of(at).0).hwndFocus.0 as isize;
        let to = match what {
            Post::Inner(_) => match unsafe { FindWindowExW(Some(hwnd(a.h)), None, w!("Chrome_RenderWidgetHostHWND"), None) } {
                Ok(h) => h.0 as isize,
                Err(_) => return Ok("no: it has no such window".into()),
            },
            Post::Text(_) | Post::Key(_) if focus != 0 => focus,
            _ => at,
        };
        let from = a.log().len();
        let before = now();
        match what {
            Post::Click => post_click(to, x, y)?,
            Post::Text(t) | Post::Inner(t) => {
                for c in t.encode_utf16() {
                    post(to, WM_CHAR, c as usize, 1)?;
                }
            }
            Post::Key(k) => post_key(to, k.0)?,
            Post::Wheel => {
                for _ in 0..3 {
                    post(to, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, point(x, y))?;
                }
            }
        }
        let ok = wait_for(2, || proven(&a, &u, Some(&n.el), &proof, from)).is_some();
        let own: Vec<String> = a.log().get(from..).unwrap_or("").lines().take(6).map(str::to_string).collect();
        Ok(format!("{}: sent to class {}{}; {}{}", yes_no(ok), class(to), if focus == 0 { " (the app has no focus window)" } else { "" }, moved(before, now()),
            if own.is_empty() { String::new() } else { format!("; the app said: {}", own.join(", ")) }))
    });
}

// ---- pictures

struct Picture {
    w: usize,
    h: usize,
    /// blue, green, red, unused
    px: Vec<[u8; 4]>,
}

impl Picture {
    fn black(&self) -> usize {
        self.px.iter().filter(|p| p[0] < 4 && p[1] < 4 && p[2] < 4).count() * 100 / self.px.len().max(1)
    }
    fn one_colour(&self) -> bool {
        self.px.iter().all(|p| p[..3] == self.px[0][..3])
    }
    fn differs(&self, o: &Picture) -> usize {
        if (self.w, self.h) != (o.w, o.h) {
            return self.px.len();
        }
        self.px.iter().zip(&o.px).filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 24)).count()
    }
    fn count(&self, fits: impl Fn(&[u8; 4]) -> bool) -> usize {
        self.px.iter().filter(|p| fits(p)).count()
    }
    fn save(&self, name: &str) {
        let mut f = Vec::with_capacity(54 + self.px.len() * 4);
        f.extend(b"BM");
        for v in [54 + self.px.len() as u32 * 4, 0, 54, 40, self.w as u32, (-(self.h as i32)) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            f.extend(v.to_le_bytes());
        }
        f.extend(self.px.iter().flatten());
        let _ = std::fs::write(out().join(format!("{name}.bmp")), f);
    }
}

fn gdi(w: i32, h: i32, draw: impl FnOnce(HDC) -> Result<(), String>) -> Result<Picture, String> {
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, bmp.into());
        let r = draw(dc);
        SelectObject(dc, old);
        let mut px = vec![[0u8; 4]; (w * h) as usize];
        let mut info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        r.map(|_| Picture { w: w as usize, h: h as usize, px })
    }
}

fn print_window(h: isize) -> Result<Picture, String> {
    let r = rect(h);
    gdi(r.right - r.left, r.bottom - r.top, |dc| {
        // PW_RENDERFULLCONTENT
        if unsafe { PrintWindow(hwnd(h), dc, PRINT_WINDOW_FLAGS(2)) }.as_bool() { Ok(()) } else { Err(format!("PrintWindow failed: {}", windows::core::Error::from_thread())) }
    })
}

fn screen(r: [i32; 4]) -> Result<Picture, String> {
    gdi(r[2], r[3], |dc| unsafe {
        let s = GetDC(None);
        let x = BitBlt(dc, 0, 0, r[2], r[3], Some(s), r[0], r[1], SRCCOPY).map_err(e);
        ReleaseDC(None, s);
        x
    })
}

/// A picture by Windows.Graphics.Capture; `also` runs while the capture is open (the border is there then).
fn capture(h: isize, no_border: bool, also: impl FnOnce()) -> Result<(Picture, String), String> {
    unsafe {
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))
            .map_err(|x| format!("D3D11: {x}"))?;
        let (device, context): (ID3D11Device, ID3D11DeviceContext) = (device.ok_or("no device")?, context.ok_or("no context")?);
        let guard: ID3D11Multithread = context.cast().map_err(e)?;
        let _ = guard.SetMultithreadProtected(true);
        let winrt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>().map_err(e)?).and_then(|i| i.cast()).map_err(e)?;
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(e)?;
        let item: GraphicsCaptureItem = interop.CreateForWindow(hwnd(h)).map_err(|x| format!("no capture of this window: {x}"))?;
        let size = item.Size().map_err(e)?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size).map_err(e)?;
        let session: GraphicsCaptureSession = pool.CreateCaptureSession(&item).map_err(e)?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        let border = if no_border {
            match session.SetIsBorderRequired(false) { Ok(()) => "taking the border away was accepted".to_string(), Err(x) => format!("taking the border away was refused: {x}") }
        } else {
            String::new()
        };
        session.StartCapture().map_err(e)?;
        let mut got = None;
        wait_for(2, || {
            got = pool.TryGetNextFrame().ok();
            got.is_some()
        });
        let frame = got.ok_or("no frame within 2 s")?;
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface().map_err(e)?.cast().map_err(e)?;
        let texture: ID3D11Texture2D = access.GetInterface().map_err(e)?;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut d);
        (d.Usage, d.BindFlags, d.CPUAccessFlags, d.MiscFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0);
        let mut staging = None;
        device.CreateTexture2D(&d, None, Some(&mut staging)).map_err(e)?;
        let staging: ID3D11Texture2D = staging.ok_or("no staging texture")?;
        context.CopyResource(&staging, &texture);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).map_err(e)?;
        let mut px = Vec::with_capacity((d.Width * d.Height) as usize);
        for y in 0..d.Height as usize {
            px.extend_from_slice(std::slice::from_raw_parts(m.pData.cast::<u8>().add(y * m.RowPitch as usize).cast::<[u8; 4]>(), d.Width as usize));
        }
        context.Unmap(&staging, 0);
        also();
        let _ = session.Close();
        let _ = pool.Close();
        Ok((Picture { w: d.Width as usize, h: d.Height as usize, px }, border))
    }
}

fn pictures(app: &App) {
    for covered in [false, true] {
        place(app.front, if covered { OVER } else { [720, 40, 280, 620] });
        nap(1500);
        let how = if covered { "covered" } else { "free" };
        for way in ["PrintWindow", "Graphics.Capture"] {
            let a = app.clone();
            ask(&format!("{}: {way}, {how}", app.name), move || {
                let (before, t) = (now(), Instant::now());
                let p = if way == "PrintWindow" { print_window(a.h)? } else { capture(a.h, false, || {})?.0 };
                let ms = t.elapsed().as_millis();
                p.save(&format!("{}-{way}-{how}", a.name));
                let pad = if a.name == "test" { format!("; its own colour fills {} pixels", p.count(|p| p[0] > 250 && p[1] < 5 && p[2] > 250)) } else { String::new() };
                Ok(format!("{}: {}x{}, {} % black, {ms} ms{pad}; {}", yes_no(!p.one_colour() && p.black() < 90), p.w, p.h, p.black(), moved(before, now())))
            });
        }
    }
}

/// Does the picture of the covered app show what changed in it.
fn follows(app: &App, pick: Pick, text: &'static str) {
    place(app.front, OVER);
    nap(1500);
    for way in ["PrintWindow", "Graphics.Capture"] {
        let a = app.clone();
        let text = if way == "PrintWindow" { text } else { "and other words" };
        ask_for(15, &format!("{}: covered, {way} shows the text that was just set", app.name), move || {
            let shot = |h| if way == "PrintWindow" { print_window(h) } else { capture(h, false, || {}).map(|p| p.0) };
            let u = Uia::new(false)?;
            let n = u.find(a.h, pick)?;
            let first = shot(a.h)?;
            let still = shot(a.h)?.differs(&first);
            act(&n.el, Do::Set(text)).map_err(e)?;
            let mut said = Vec::new();
            for ms in [300, 1200] {
                nap(ms);
                said.push(shot(a.h)?.differs(&first));
            }
            Ok(format!("{}: {} pixels differ after 0.3 s, {} after 1.5 s ({still} with no change)", yes_no(said[1] > still + 30), said[0], said[1]))
        });
    }
}

// ---- the rights of a normal app against an app of an administrator

fn rights() {
    ask("Normal app: its own integrity level", || Ok(format!("{:#x}", integrity(std::process::id())?)));
    let Ok(h) = window(10, |h| title(h) == "Desk test") else { return line("| the test app of the administrator | error: not found |") };
    let pid = pid_of(h).1;
    let app = App { name: "high", h, front: 0 };
    ask("Normal app: can it read the integrity level of an app of the administrator", move || Ok(format!("yes: {:#x}", integrity(pid)?)));
    ask("Normal app: can it read the path of that app", move || {
        let mut b = [0u16; 512];
        let mut n = 512;
        unsafe {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(e)?;
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).map_err(e)?;
        }
        Ok(format!("yes: {}", Path::new(&String::from_utf16_lossy(&b[..n as usize])).file_name().unwrap_or_default().display()))
    });
    ask("Normal app: does it see the controls of that app", move || {
        let all = Uia::new(false)?.nodes(h)?;
        Ok(format!("{}: {} controls: {:?}", yes_no(all.iter().any(|n| n.name == "Count")), all.len(), all.iter().take(6).map(|n| &n.name).collect::<Vec<_>>()))
    });
    let a = app.clone();
    ask("Normal app: can it press and set text there by UI Automation", move || {
        let u = Uia::new(false)?;
        let from = a.log().len();
        let press = u.find(h, |n| n.name == "Count").and_then(|n| act(&n.el, Do::Invoke).map_err(e));
        let set = u.find(h, |n| n.name == "Report name").and_then(|n| act(&n.el, Do::Set("from below")).map_err(e));
        nap(500);
        let log = a.log()[from..].to_string();
        Ok(format!("{}: press {press:?}, set text {set:?}; the app said: {}", yes_no(log.contains("pressed") || log.contains("text Report")), log.replace('\n', ", ")))
    });
    let a = app.clone();
    ask("Normal app: do posted messages arrive there", move || {
        let from = a.log().len();
        let inner = inner_at(h, rect(h).left + 80, rect(h).top + 65);
        let r = post_click(inner, rect(h).left + 80, rect(h).top + 65);
        nap(500);
        let log = a.log()[from..].to_string();
        Ok(format!("{}: the call said {r:?}; the app said: {}", yes_no(!log.is_empty()), log.replace('\n', ", ")))
    });
    ask("Normal app: PrintWindow of that app", move || {
        let p = print_window(h)?;
        Ok(format!("{}: {} % black", yes_no(!p.one_colour()), p.black()))
    });
    ask("Normal app: does its SendInput reach that app, and does the call say so", move || {
        unsafe {
            let _ = SetWindowPos(hwnd(h), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
        }
        let from = app.log().len();
        let before = now();
        let n = click_at(rect(h).left + 80, rect(h).top + 65);
        nap(400);
        let log = app.log()[from..].to_string();
        Ok(format!("{}: the call says {n} of 3 sent; pointer {:?} to {:?}; the app said: {}", yes_no(log.contains("click")), before.pointer, now().pointer, log.replace('\n', ", ")))
    });
}

// ---- the questions about apps

fn started(name: &'static str, front: isize, from: Instant, fits: impl Fn(isize) -> bool) -> Option<App> {
    match window(40, fits) {
        Ok(h) => {
            let exe = pid_of(h).1;
            ask(&format!("{name}: started"), move || Ok(format!("yes: after {} ms, window {}, integrity level {}", from.elapsed().as_millis(), name_of(h), integrity(exe).map(|i| format!("{i:#x}")).unwrap_or_else(|x| x))));
            unsafe {
                let _ = ShowWindow(hwnd(h), SW_SHOWNOACTIVATE);
            }
            place(h, PLACE);
            nap(500);
            Some(App { name, h, front })
        }
        Err(x) => {
            line(&format!("| {name}: started | error: {x} |"));
            None
        }
    }
}
fn name_of(h: isize) -> String {
    name(h)
}

fn apps() {
    watch_events();
    heading("Windows: the app in front and who may change it");
    let (tx, rx) = std::sync::mpsc::channel();
    ask("How long Windows protects the app in front after the user's input (ForegroundLockTimeout)", move || {
        let mut ms = 0u32;
        unsafe { SystemParametersInfoW(SPI_GETFOREGROUNDLOCKTIMEOUT, 0, Some((&raw mut ms).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.map_err(e)?;
        let _ = tx.send(ms);
        Ok(format!("{ms} ms (200000 on a person's computer)"))
    });
    if rx.recv_timeout(Duration::from_secs(1)) != Ok(200_000) {
        ask("It can be set to the value of a person's computer for the rest of this run", || {
            unsafe { SystemParametersInfoW(SPI_SETFOREGROUNDLOCKTIMEOUT, 0, Some(200_000usize as *mut c_void), SPIF_SENDCHANGE) }.map_err(e)?;
            let mut ms = 0u32;
            unsafe { SystemParametersInfoW(SPI_GETFOREGROUNDLOCKTIMEOUT, 0, Some((&raw mut ms).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.map_err(e)?;
            Ok(format!("{}: now {ms}", yes_no(ms == 200_000)))
        });
    }
    let _test = test_app("test", &[]).expect("the test app");
    let mut args = vec!["front".to_string()];
    args.extend(OVER.map(|n| n.to_string()));
    let _front = test_app("front", &args).expect("the front app");
    let front = window(20, |h| title(h) == "Desk front").expect("the front app's window");
    let Some(test) = started("test", front, Instant::now(), |h| title(h) == "Desk test") else { return };
    force_front(front);
    ask("The front app is in front, has the focus and takes keys", move || {
        let typist = Typist::start();
        nap(500);
        let sent = typist.stop();
        Ok(format!("{}: {}; {}", yes_no(now().front == front), name_of(now().focus), typed(sent, 0)))
    });
    who_is_in_front(&test);
    own_input(front);
    hotkeys(front);

    heading("Windows: the test app (WinForms)");
    dump(&test);
    pictures(&test);
    border(&test);
    place(front, OVER);
    ask_for(40, "How many letters get lost with no act at all, 10 times 1 s", move || {
        Ok(format!("yes: {}", (0..10).map(|_| {
            let (from, t) = (std::fs::read_to_string(log_of("front")).unwrap_or_default().len(), Typist::start());
            nap(1000);
            typed(t.stop(), from)
        }).filter(|t| t.contains("LOST")).chain(["that is all".into()]).collect::<Vec<_>>().join("; ")))
    });
    for auto in [false, true] {
        by_uia(&test, auto, "a button", |n| n.name == "Count", Do::Invoke, Proof::Log("pressed name=Count"));
        by_uia(&test, auto, "a field", |n| n.name == "Report name", Do::Set(if auto { "two" } else { "one" }), Proof::Log(if auto { "text Report name=two" } else { "text Report name=one" }));
        by_uia(&test, auto, "a text area", |n| n.name == "Notes", Do::Set(if auto { "notes two" } else { "notes one" }), Proof::Value(if auto { "notes two" } else { "notes one" }));
        by_uia(&test, auto, "a check box", |n| n.name == "Ready", Do::Toggle, Proof::Log("checked"));
        by_uia(&test, auto, "a list item", if auto { |n| n.name == "Blue" } else { |n| n.name == "Green" }, Do::Select, Proof::Selected);
        by_uia(&test, auto, "a list item", if auto { |n| n.name == "Blue" } else { |n| n.name == "Green" }, Do::Invoke, Proof::Log("selected"));
        by_uia(&test, auto, "a long list", |n| n.name == "Long page" && n.can.contains(&"Scroll"), Do::ScrollDown, Proof::Log("scrolled"));
        by_uia(&test, auto, "a button, the old default action", |n| n.name == "Count", Do::Legacy, Proof::Log("pressed name=Count"));
        by_uia(&test, auto, "a button that opens a message box", |n| n.name == "Message", Do::Invoke, Proof::Log("pressed name=Message"));
        let t = test.clone();
        ask(&format!("test: the message box closes by Invoke on its button, AutoSetFocus {}", if auto { "on" } else { "off" }), move || {
            let h = window(3, |h| title(h) == "Sure")?;
            let (from, before) = (t.log().len(), now());
            let r = act(&Uia::new(auto)?.find(h, |n| n.kind == UIA_ButtonControlTypeId.0 && n.can.contains(&"Invoke") && n.name == "OK")?.el, Do::Invoke);
            let ok = wait_for(2, || t.log()[from..].contains("message closed")).is_some();
            Ok(format!("{}: {r:?}; {}", yes_no(ok), moved(before, now())))
        });
    }
    follows(&test, |n| n.name == "Report name", "other words");
    by_post(&test, "click on a button", |n| n.name == "Count", Post::Click, Proof::Log("pressed name=Count"));
    by_post(&test, "click on a list item", |n| n.name == "Red", Post::Click, Proof::Log("selected Red"));
    by_post(&test, "click on a drawn area", |n| n.name == "Pad", Post::Click, Proof::Log("click Pad"));
    by_post(&test, "click on a text area", |n| n.name == "Notes", Post::Click, Proof::Log("click Notes"));
    by_post(&test, "text", |n| n.name == "Notes", Post::Text("zq"), Proof::Log("zq"));
    by_post(&test, "Return", |n| n.name == "Notes", Post::Key(VK_RETURN), Proof::Log("key Return"));
    by_post(&test, "left arrow", |n| n.name == "Notes", Post::Key(VK_LEFT), Proof::Log("key Left"));
    by_post(&test, "wheel", |n| n.name == "Long page", Post::Wheel, Proof::Log("scrolled"));
    real_apps(front);
}

/// The user's input comes from a process of its own here, and so does the app that brings a window forward: who sent the
/// last input counts for Windows.
fn me() -> Result<Command, String> {
    let mut c = Command::new(std::env::current_exe().map_err(e)?);
    c.creation_flags(CREATE_NO_WINDOW.0);   // else each gets a console window, in front
    Ok(c)
}

fn other(args: &[String]) -> Result<String, String> {
    let o = me()?.args(args).output().map_err(e)?;
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// "bring <window> [own input first] [then this window after a second]", in a process of its own that was never in front.
fn bring(a: &[String]) {
    let h = |i: usize| a.get(i).and_then(|t| t.parse::<isize>().ok()).unwrap_or(0);
    nap(300);
    match a.get(1).map(String::as_str) {
        Some("move") => drop(mouse(&[(MOUSEEVENTF_MOVE, 2, 2, 0)], TAG)),
        Some("click") => drop(click_at(OVER[0] + 300, OVER[1] + 300)),
        _ => {}
    }
    let mut said = Vec::new();
    for to in [h(0), h(2)].into_iter().filter(|h| *h != 0) {
        let r = unsafe { SetForegroundWindow(hwnd(to)) }.as_bool();
        nap(700);
        said.push(format!("{}: the call said {r}", yes_no(now().front == to)));
    }
    println!("{}", said.join("; then back: "));
}

/// Bring the test app, our own window and the user's app forward, as the mouse mode would have to.
fn who_is_in_front(test: &App) {
    let (t, f) = (test.h, test.front);
    let s = |h: isize| h.to_string();
    let user_types = || other(&["type".into()]).map(|_| nap(300));
    // by a click, as a person does it: the Alt key of force_front would open the lock for everybody
    let user_clicks = |h: isize, x: i32| -> Result<(), String> {
        for _ in 0..3 {
            other(&["click".into(), x.to_string(), "300".into()])?;
            nap(200);
            if now().front == h {
                return Ok(());
            }
        }
        Err(format!("a click did not bring the app in front, but {}", name_of(now().front)))
    };
    let run = move |front: isize, args: Vec<String>, rest: u64| {
        user_clicks(front, 53)?;
        user_types()?;
        nap(rest);
        let was = now().front == front;
        other(&[vec!["bring".to_string()], args].concat()).map(|a| format!("{a} (the other window was in front before: {was})"))
    };
    ask("A process in the background brings another app forward, the user typed a moment ago", move || run(f, vec![s(t)], 0));
    ask_for(20, "The same, the user did nothing for 5 s", move || run(f, vec![s(t)], 5000));
    ask("The same, with the machine's own lock of 2147483647 ms", move || {
        let set = |ms: usize| unsafe { SystemParametersInfoW(SPI_SETFOREGROUNDLOCKTIMEOUT, 0, Some(ms as *mut c_void), SPIF_SENDCHANGE) }.map_err(e);
        user_clicks(f, 53)?;
        set(2_147_483_647)?;
        let a = run(f, vec![s(t)], 0);
        set(200_000)?;
        a
    });
    ask("The same, after that process moved the pointer by SendInput", move || run(f, vec![s(t), "move".into()], 0));
    ask("The same, after that process clicked by SendInput; then it puts the user's app back", move || run(f, vec![s(t), "click".into(), s(f)], 0));
    ask_for(20, "Our own window was clicked by the user (as our card is): it brings the app forward, then puts the user's app back", move || {
        user_clicks(f, 53)?;
        user_types()?;
        let mut card = me()?.args(["card", &s(t), &s(f)]).stdout(Stdio::piped()).spawn().map_err(e)?;
        nap(1200);
        other(&["click".into(), "200".into(), "140".into()])?;
        let mut said = String::new();
        std::io::Read::read_to_string(card.stdout.as_mut().ok_or("no answer")?, &mut said).map_err(e)?;
        let _ = card.wait();
        Ok(said.trim().to_string())
    });
    force_front(f);
}

/// Our own window: waits for a click, then brings the first window forward, and later the second.
fn card(a: &[String]) {
    let h = |i: usize| a.get(i).and_then(|t| t.parse::<isize>().ok()).unwrap_or(0);
    unsafe {
        let mine = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE, w!("BUTTON"), w!("card"), WS_POPUP, 100, 100, 200, 80, None, None, None, None).expect("a window");
        // it comes up without taking the front, as a note of ours would; a click then activates it
        let _ = ShowWindow(mine, SW_SHOWNOACTIVATE);
        SetWindowLongPtrW(mine, GWL_EXSTYLE, WS_EX_TOPMOST.0 as isize);
        let pump = |ms: u64, until: &dyn Fn() -> bool| {
            let t = Instant::now();
            let mut m = MSG::default();
            while t.elapsed() < Duration::from_millis(ms) && !until() {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                nap(5);
            }
        };
        let before = now().front == mine.0 as isize;
        pump(4000, &|| now().front == mine.0 as isize);
        let ours = now().front == mine.0 as isize;
        pump(200, &|| false);
        let r = SetForegroundWindow(hwnd(h(0))).as_bool();
        pump(700, &|| false);
        let there = now().front == h(0);
        let back = SetForegroundWindow(hwnd(h(1))).as_bool();
        pump(700, &|| false);
        println!("{}: our window in front before the click: {before}, after it: {ours}; the app came forward: {there} (call {r}); the user's app back 0.7 s later: {} (call {back})", yes_no(there), now().front == h(1));
    }
}

static RAW: Mutex<Vec<(isize, u32, i32, u16)>> = Mutex::new(Vec::new());

fn own_input(front: isize) {
    force_front(front);
    ask("Does our own SendInput reset the time without input (GetLastInputInfo)", || {
        let tick = || {
            let mut i = LASTINPUTINFO { cbSize: 8, dwTime: 0 };
            unsafe {
                let _ = GetLastInputInfo(&mut i);
            }
            i.dwTime
        };
        let a = tick();
        nap(400);
        let b = tick();
        mouse(&[(MOUSEEVENTF_MOVE, 2, 2, 0)], TAG);
        nap(100);
        let c = tick();
        Ok(format!("{}: {} ms later after our input, {} ms without any", yes_no(c != b), c.wrapping_sub(b), b.wrapping_sub(a)))
    });
    ask("Can raw input in the background tell our SendInput from that of another process", || unsafe {
        let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).map_err(e)?;
        RegisterRawInputDevices(&[RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_INPUTSINK, hwndTarget: h }], size_of::<RAWINPUTDEVICE>() as u32).map_err(e)?;
        let mut other = None;
        let t = Instant::now();
        let mut m = MSG::default();
        let mut ours = false;
        while t.elapsed() < Duration::from_secs(4) {
            if !ours && t.elapsed() > Duration::from_millis(200) {
                mouse(&[(MOUSEEVENTF_MOVE, 5, 5, 0), (MOUSEEVENTF_WHEEL, 0, 0, 120)], TAG);
                ours = true;
            }
            if other.is_none() && t.elapsed() > Duration::from_secs(1) {
                other = Some(me()?.arg("nudge").spawn().map_err(e)?);
            }
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                if m.message == WM_INPUT {
                    let mut r = RAWINPUT::default();
                    let mut n = size_of::<RAWINPUT>() as u32;
                    GetRawInputData(HRAWINPUT(m.lParam.0 as _), RID_INPUT, Some((&raw mut r).cast()), &mut n, size_of::<RAWINPUTHEADER>() as u32);
                    RAW.lock().unwrap().push((r.header.hDevice.0 as isize, r.data.mouse.ulExtraInformation, r.data.mouse.lLastX, r.data.mouse.Anonymous.Anonymous.usButtonFlags));
                }
                DispatchMessageW(&m);
            }
            nap(5);
        }
        if let Some(mut c) = other {
            let _ = c.wait();
        }
        let all = RAW.lock().unwrap().clone();
        let marked = all.iter().filter(|r| r.1 as usize == TAG).count();
        Ok(format!("{}: {marked} of {} events carry our mark; each as (device, mark, x, buttons): {all:?}. A real mouse (it has a device) was not tried: there is none here", yes_no(marked > 0 && marked < all.len()), all.len()))
    });
}

fn hotkeys(front: isize) {
    heading("Windows: the Stop key");
    for (label, id) in [("US", "00000409"), ("Serbian Latin", "0000081A"), ("Croatian", "0000041A"), ("Slovenian", "00000424"), ("German", "00000407"), ("Polish", "00000415")] {
        force_front(front);
        ask_for(15, &format!("{label} keyboard: what Ctrl+Alt+. types, and does the key still stop from another app"), move || unsafe {
            let layout = LoadKeyboardLayoutW(&HSTRING::from(id), ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0)).map_err(e)?;
            let dot = (VkKeyScanExW(b'.' as u16, layout) & 0xff) as u16;
            let types = |shift: bool| {
                let mut state = [0u8; 256];
                for k in [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU] {
                    state[k.0 as usize] = 0x80;
                }
                if shift {
                    state[VK_SHIFT.0 as usize] = 0x80;
                }
                let mut b = [0u16; 8];
                let n = ToUnicodeEx(dot as u32, MapVirtualKeyW(dot as u32, MAPVK_VK_TO_VSC), &state, &mut b, 4, Some(layout));
                if n > 0 { format!("{:?}", String::from_utf16_lossy(&b[..n as usize])) } else { "nothing".into() }
            };
            let greater = VkKeyScanExW(b'>' as u16, layout);
            post(front, WM_INPUTLANGCHANGEREQUEST, 0, layout.0 as isize)?;
            nap(500);
            let set = GetKeyboardLayout(pid_of(front).0) == layout;
            let (mut said, mut all_came) = (Vec::new(), true);
            for (what, mods, held) in [("Ctrl+Alt+.", MOD_CONTROL | MOD_ALT, vec![VK_LCONTROL, VK_LMENU]), ("the same by AltGr", MOD_CONTROL | MOD_ALT, vec![VK_LCONTROL, VK_RMENU]), ("Ctrl+Alt+Shift+.", MOD_CONTROL | MOD_ALT | MOD_SHIFT, vec![VK_LCONTROL, VK_LMENU, VK_LSHIFT])] {
                let from = std::fs::read_to_string(log_of("front")).unwrap_or_default().len();
                RegisterHotKey(None, 7, mods | MOD_NOREPEAT, dot as u32).map_err(|x| format!("{what} is taken: {x}"))?;
                let mut all: Vec<(u16, bool)> = held.iter().map(|k| (k.0, false)).collect();
                all.extend([(dot, false), (dot, true)]);
                all.extend(held.iter().rev().map(|k| (k.0, true)));
                keys(&all);
                let t = Instant::now();
                let mut m = MSG::default();
                let mut came = None;
                while came.is_none() && t.elapsed() < Duration::from_secs(1) {
                    if PeekMessageW(&mut m, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE).as_bool() {
                        came = Some(t.elapsed().as_millis());
                    }
                    nap(2);
                }
                all_came &= came.is_some();
                let _ = UnregisterHotKey(None, 7);
                nap(100);
                said.push(format!("{what}: {}, typed {:?}", came.map(|ms| format!("came in {ms} ms")).unwrap_or("did not come".into()), letters(from)));
            }
            // with the Shift key set, the character can still be typed
            let from = std::fs::read_to_string(log_of("front")).unwrap_or_default().len();
            RegisterHotKey(None, 8, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, dot as u32).map_err(e)?;
            keys(&[(VK_LCONTROL.0, false), (VK_RMENU.0, false), (dot, false), (dot, true), (VK_RMENU.0, true), (VK_LCONTROL.0, true)]);
            nap(300);
            let _ = UnregisterHotKey(None, 8);
            said.push(format!("AltGr+. while only Ctrl+Alt+Shift+. is taken typed {:?}", letters(from)));
            Ok(format!("{}: Ctrl+Alt+. types {}, with Shift {}; VkKeyScanEx for '>' gives {greater:#06x}; layout set in the front app: {set}; {}",
                yes_no(all_came), types(false), types(true), said.join("; ")))
        });
    }
    ask("The front app has the US keyboard again", move || unsafe {
        let us = LoadKeyboardLayoutW(w!("00000409"), ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0)).map_err(e)?;
        post(front, WM_INPUTLANGCHANGEREQUEST, 0, us.0 as isize)?;
        nap(500);
        Ok(yes_no(GetKeyboardLayout(pid_of(front).0) == us).into())
    });
}

fn border(app: &App) {
    place(app.front, [720, 40, 280, 620]);
    nap(500);
    for no_border in [false, true] {
        let a = app.clone();
        ask(if no_border { "Can we take the yellow border of Graphics.Capture away (we are not packaged)" } else { "Does Graphics.Capture draw a border on the user's screen" }, move || {
            let around = [PLACE[0] - 10, PLACE[1] - 10, PLACE[2] + 20, PLACE[3] + 20];
            let yellow = |p: &[u8; 4]| p[2] > 200 && p[1] > 140 && p[0] < 100;
            let before = screen(around)?.count(yellow);
            let mut during = 0;
            let (_, said) = capture(a.h, no_border, || {
                nap(700);
                if let Ok(p) = screen(around) {
                    during = p.count(yellow);
                }
            })?;
            let there = during > before + 300;
            Ok(format!("{}: {before} yellow pixels on the screen before, {during} during. {said}", yes_no(there != no_border)))
        });
    }
    let h = app.h;
    ask("How much of GetWindowRect is an invisible edge", move || {
        let mut v = RECT::default();
        unsafe { DwmGetWindowAttribute(hwnd(h), DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut v).cast(), size_of::<RECT>() as u32) }.map_err(e)?;
        let r = rect(h);
        Ok(format!("left {}, top {}, right {}, bottom {}", v.left - r.left, v.top - r.top, r.right - v.right, r.bottom - v.bottom))
    });
}

fn real_apps(front: isize) {
    let work = out().join("work");
    let _ = std::fs::create_dir_all(work.join("files").join("alpha"));
    let _ = std::fs::write(work.join("files").join("beta.txt"), "beta\r\n");
    let _ = std::fs::write(work.join("note.txt"), "a note\r\n");
    let old = top_windows();
    let new = move |h: isize, wanted: &str| !old.contains(&h) && class(h) == wanted;

    heading("Windows: Explorer");
    force_front(front);
    let t = Instant::now();
    let _ = Command::new("explorer.exe").arg(work.join("files")).spawn();
    if let Some(app) = started("explorer", front, t, |h| new(h, "CabinetWClass")) {
        nap(2000);
        dump(&app);
        pictures(&app);
        place(front, OVER);
        by_uia(&app, false, "the button Up", |n| n.id == "upButton", Do::Invoke, Proof::Title("work"));
        by_uia(&app, false, "the folder it came from (opens it)", |n| n.name == "files" && n.kind == UIA_ListItemControlTypeId.0, Do::Invoke, Proof::Title("files"));
        let (alpha, beta): (Pick, Pick) = (|n| n.name == "alpha" && n.can.contains(&"SelectionItem"), |n| n.name.starts_with("beta") && n.can.contains(&"SelectionItem"));
        by_post(&app, "click on a file", alpha, Post::Click, Proof::Selected);
        by_post(&app, "down arrow, from that file to the next", beta, Post::Key(VK_DOWN), Proof::Selected);
        by_post(&app, "up arrow, back", alpha, Post::Key(VK_UP), Proof::Selected);
        by_post(&app, "Return on the folder", alpha, Post::Key(VK_RETURN), Proof::Title("alpha"));
        if title(app.h).contains("alpha") {
            by_uia(&app, false, "the button Up", |n| n.id == "upButton", Do::Invoke, Proof::Title("files"));
        }
        for auto in [false, true] {
            by_uia(&app, auto, "a file", if auto { |n| n.name == "alpha" && n.can.contains(&"SelectionItem") } else { |n| n.name.starts_with("beta") && n.can.contains(&"SelectionItem") }, Do::Select, Proof::Selected);
            by_uia(&app, auto, "the search field", |n| n.name.trim().starts_with("Search") && n.class == "TextBox", Do::Set(if auto { "two" } else { "one" }), Proof::Value(if auto { "two" } else { "one" }));
            by_uia(&app, auto, "the address bar", |n| n.name == "Address Bar", Do::Set(r"C:\"), Proof::Value(r"C:\"));
        }
        let _ = post(app.h, WM_CLOSE, 0, 0);
    }

    heading("Windows: Notepad");
    force_front(front);
    let t = Instant::now();
    let pad = Command::new("notepad.exe").arg(work.join("note.txt")).spawn();
    if let Some(app) = started("notepad", front, t, |h| new(h, "Notepad")) {
        nap(1000);
        dump(&app);
        pictures(&app);
        place(front, OVER);
        let text: Pick = |n| n.kind == UIA_DocumentControlTypeId.0 || n.kind == UIA_EditControlTypeId.0;
        for auto in [false, true] {
            by_uia(&app, auto, "the text", text, Do::Set(if auto { "words two" } else { "words one" }), Proof::Value(if auto { "words two" } else { "words one" }));
        }
        follows(&app, text, "other words");
        by_post(&app, "text", text, Post::Text("zq"), Proof::Value("zq"));
        by_post(&app, "Return", text, Post::Key(VK_RETURN), Proof::Value("\r"));
        by_uia(&app, false, "the File menu, the old default action", |n| n.name == "File", Do::Legacy, Proof::Expanded);
        let _ = post(app.h, WM_CANCELMODE, 0, 0);
        by_uia(&app, false, "the File menu", |n| n.name == "File", Do::Invoke, Proof::Expanded);
        let _ = post(app.h, WM_CANCELMODE, 0, 0);
        for auto in [false, true] {
            by_uia(&app, auto, "the File menu", |n| n.name == "File" && n.can.contains(&"ExpandCollapse"), Do::Expand, Proof::Expanded);
            let h = app.h;
            ask("notepad: the menu closes by a posted Escape", move || {
                post(h, WM_CANCELMODE, 0, 0)?;
                nap(300);
                Ok(format!("yes: menu open: {}", gui(pid_of(h).0).flags.0 & GUI_INMENUMODE.0 != 0))
            });
        }
    }
    if let Ok(mut p) = pad {
        let _ = p.kill();
    }

    // the page also says in its text whether the browser thinks that somebody sees it
    let page = work.join("page.html");
    let html = std::fs::read_to_string(std::env::var("DESK_PAGE").unwrap_or_default()).unwrap_or_default();
    let _ = std::fs::write(&page, html.replace(r#"<p id="clock">clock</p>"#, r#"<p id="clock">clock</p><p id="seen">seen</p>"#)
        .replace("</script>", "let frames = 0; const turn = () => { frames++; requestAnimationFrame(turn) }; turn(); setInterval(() => { $('#seen').textContent = `page is ${document.visibilityState}, frames ${frames}`; frames = 0 }, 1000)</script>"));
    heading("Windows: Edge");
    force_front(front);
    let t = Instant::now();
    let edge = Command::new(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe")
        .args(["--no-first-run", "--no-default-browser-check", "--window-position=60,60", "--window-size=640,560"])
        .arg(format!("--user-data-dir={}", std::env::temp_dir().join("desk-edge").display()))
        .arg(format!("file:///{}", page.display().to_string().replace('\\', "/"))).spawn();
    if let Some(app) = started("edge", front, t, |h| new(h, "Chrome_WidgetWin_1") && title(h).contains("ready")) {
        tree_after(&app, t, |n| n.name == "Count");
        dump(&app);
        pictures(&app);
        for (how, to) in [("free", [720, 40, 280, 620]), ("covered", OVER), ("under a window as large as the screen", [-8, -8, 1040, 784])] {
            place(front, to);
            nap(5000);
            let h = app.h;
            ask(&format!("edge: {how}, does the page think it is seen, and how often does it draw in a second"), move || {
                let n = Uia::new(false)?.find(h, |n| n.name.starts_with("page is"))?.name;
                Ok(format!("{}: {n}", yes_no(n.contains("visible"))))
            });
        }
        place(front, OVER);
        for (what, label) in [(None, "nothing done"), (Some(Do::Invoke), "Invoke on a button"), (Some(Do::Set("again")), "SetValue on a field")] {
            force_front(front);
            let a = app.clone();
            ask_for(90, &format!("edge: {label}, 30 times while the user types, AutoSetFocus off"), move || {
                let u = Uia::new(false)?;
                let n = u.find(a.h, if !matches!(what, Some(Do::Set(_))) { |n| n.name == "Nothing" } else { |n| n.name == "Report name" })?;
                let (before, mut lost) = (now(), Vec::new());
                for _ in 0..30 {
                    let (from, t) = (std::fs::read_to_string(log_of("front")).unwrap_or_default().len(), Typist::start());
                    nap(200);
                    if let Some(what) = what {
                        act(&n.el, what).map_err(e)?;
                    }
                    nap(400);
                    let sent = t.stop();
                    nap(100);
                    let said = typed(sent, from);
                    if said.contains("LOST") {
                        lost.push(said);
                    }
                }
                Ok(format!("{}: {} of 30 without a lost letter; {}; {}", yes_no(lost.is_empty()), 30 - lost.len(), moved(before, now()), lost.join("; ")))
            });
        }
        place(front, OVER);
        nap(1500);
        let h = app.h;
        ask_for(60, "edge: ScrollIntoView to the end of the page and back, 10 times", move || {
            let u = Uia::new(false)?;
            let (end, top) = (u.find(h, |n| n.name == "The end")?, u.find(h, |n| n.name == "Count")?);
            let (before, mut moves) = (now(), 0);
            for i in 0..10 {
                let was = title(h);
                act(if i % 2 == 0 { &end.el } else { &top.el }, Do::ScrollTo).map_err(e)?;
                moves += wait_for(2, || title(h) != was).is_some() as usize;
            }
            Ok(format!("{}: {moves} of 10 moved the page; {}", yes_no(moves == 10), moved(before, now())))
        });
        by_uia(&app, false, "the page", |n| n.id == "RootWebArea", Do::ScrollDown, Proof::Title("scrolled"));
        for auto in [false, true] {
            by_uia(&app, auto, "a button of the page", |n| n.name == "Count", Do::Invoke, Proof::Title(if auto { "pressed 2" } else { "pressed 1" }));
            by_uia(&app, auto, "a field of the page", |n| n.name == "Report name", Do::Set(if auto { "two" } else { "one" }), Proof::Title(if auto { "field: two" } else { "field: one" }));
            by_uia(&app, auto, "a text area of the page", |n| n.name == "Notes", Do::Set(if auto { "area two" } else { "area one" }), Proof::Title(if auto { "notes: area two" } else { "notes: area one" }));
            by_uia(&app, auto, "the end of the page", if auto { |n| n.name == "Count" } else { |n| n.name == "The end" }, Do::ScrollTo, Proof::Title("scrolled"));
            by_uia(&app, auto, "the address bar", |n| n.name.starts_with("Address and search") && n.can.contains(&"Value"), Do::Set(if auto { "practorum.com/two" } else { "practorum.com/one" }), Proof::Value(if auto { "two" } else { "one" }));
        }
        follows(&app, |n| n.name == "Report name", "other words");
        by_post(&app, "click on a button of the page", |n| n.name == "Count", Post::Click, Proof::Title("pressed 3"));
        by_post(&app, "click on a field of the page", |n| n.name == "Notes", Post::Click, Proof::Title("never"));
        by_post(&app, "text", |n| n.name == "Notes", Post::Text("zq"), Proof::Title("zq"));
        by_post(&app, "text to its inner window", |n| n.name == "Notes", Post::Inner("xw"), Proof::Title("xw"));
        by_post(&app, "Return", |n| n.name == "Notes", Post::Key(VK_RETURN), Proof::Title("|"));
        by_post(&app, "wheel", |n| n.name == "Notes", Post::Wheel, Proof::Title("scrolled"));
    }
    if let Ok(mut p) = edge {
        let _ = p.kill();
    }

    heading("Windows: VS Code (Electron)");
    force_front(front);
    let home = std::env::temp_dir().join("desk-code");
    let _ = std::fs::create_dir_all(home.join("User"));
    let _ = std::fs::write(home.join("User").join("settings.json"), r#"{"files.autoSave":"afterDelay","files.autoSaveDelay":100,"workbench.startupEditor":"none","security.workspace.trust.enabled":false,"workbench.secondarySideBar.defaultVisibility":"hidden","telemetry.telemetryLevel":"off","update.mode":"none","window.restoreWindows":"none"}"#);
    let (note, t) = (work.join("code.txt"), Instant::now());
    let _ = std::fs::write(&note, "first line\n");
    let code = Command::new(std::env::var("DESK_CODE").unwrap_or_default()).arg(format!("--user-data-dir={}", home.display())).arg(format!("--extensions-dir={}", home.join("ext").display()))
        .args(["--disable-workspace-trust", "--skip-welcome", "--skip-release-notes", "--disable-gpu-sandbox"]).arg(&note).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Some(app) = started("code", front, t, |h| new(h, "Chrome_WidgetWin_1") && title(h).contains("Visual Studio Code")) {
        tree_after(&app, t, |n| n.name.starts_with("Search (") || n.name == "Explorer");
        dump(&app);
        pictures(&app);
        place(front, OVER);
        nap(1500);
        by_uia(&app, false, "a button of the status bar (opens a list of VS Code)", |n| n.id == "status.editor.eol", Do::Invoke, Proof::Has("Select End of Line"));
        for auto in [false, true] {
            by_uia(&app, auto, "the Search tab at the side", |n| n.name.starts_with("Search (") && n.can.contains(&"SelectionItem"), Do::Select, Proof::Has("Search: Type"));
            by_uia(&app, auto, "the search field", |n| n.name.starts_with("Search: Type"), Do::Set(if auto { "two" } else { "one" }), Proof::Value(if auto { "two" } else { "one" }));
            by_uia(&app, auto, "the text in the editor", |n| n.class == "native-edit-context" && n.rect.left < 450, Do::Set(if auto { "editor two" } else { "editor one" }), Proof::File(note.clone(), if auto { "editor two" } else { "editor one" }));
        }
        follows(&app, |n| n.name.starts_with("Search: Type"), "other words");
        let editor: Pick = |n| n.class == "native-edit-context" && n.rect.left < 450;
        by_post(&app, "click in the editor", editor, Post::Click, Proof::Has("never"));
        by_post(&app, "text to its inner window", editor, Post::Inner("xw"), Proof::File(note.clone(), "xw"));
        by_post(&app, "text", editor, Post::Text("zq"), Proof::File(note.clone(), "zq"));
        by_post(&app, "Return", editor, Post::Key(VK_RETURN), Proof::File(note.clone(), "\n\n"));
        dump(&App { name: "code-later", ..app });
    }
    if let Ok(mut p) = code {
        let _ = p.kill();
    }
}

/// When the tree of an app that nobody helped has this control.
fn tree_after(app: &App, from: Instant, pick: Pick) {
    let a = app.clone();
    ask_for(40, &format!("{}: is its tree there without help, and when", app.name), move || {
        let u = Uia::new(false)?;
        let first = u.nodes(a.h).map(|n| n.len()).unwrap_or(0);
        let mut last = first;
        let there = wait_for(30, || {
            let all = u.nodes(a.h).unwrap_or_default();
            last = all.len();
            all.iter().any(pick)
        });
        Ok(format!("{}: {first} controls at the first look, {last} at the last, {} ms after the first look, {} ms after the start", yes_no(there.is_some()), there.map(|d| d.as_millis()).unwrap_or(30_000), from.elapsed().as_millis()))
    });
}
