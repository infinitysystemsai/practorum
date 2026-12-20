// What Windows says about processes and windows: who runs, with which rights, from which file, and what is on the screen.
// No call in here waits for another app, but for the few that run `apart`. Reading the window list and the time a process
// started are ported from win/probe.rs of the Windows client of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors;
// the licence text is in THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::mpsc::channel;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use windows::core::{BOOL, HSTRING, Interface as _, PWSTR, w};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL, TOKEN_QUERY};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::Storage::Packaging::Appx::{GetApplicationUserModelId, GetPackageFamilyName, GetPackageFullName, GetPackagePathByFullName};
use windows::Win32::System::Com::{CoCreateInstance, CoIncrementMTAUsage, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::RemoteDesktop::{WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW, WTS_CURRENT_SESSION};
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, UOI_NAME};
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Shell::{IShellItem, IShellWindows, IWebBrowser2, SHCreateItemFromParsingName, ShellWindows, SIGDN_NORMALDISPLAY};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::rules::{id_of, is_web, owner, Package, Win, CONSOLE, FRAME_HOST};
use crate::desk::driver::AppId;
use crate::desk::look::Frame;
use crate::desk::system::System;

/// The most that a call which has no limit of its own may take.
pub const CALL: Duration = Duration::from_secs(2);

/// Do it on a thread of its own, which counts in real pixels and may use COM. None: no answer within `limit`; the thread is left
/// behind.
pub fn apart<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    // while this is held, each thread that did not choose belongs to the many-threaded part of COM
    static COM: LazyLock<bool> = LazyLock::new(|| unsafe { CoIncrementMTAUsage() }.is_ok());
    let (done, answer) = channel();
    let com = *COM;
    std::thread::Builder::new().name("desk".into()).spawn(move || {
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let _ = done.send(f());
    }).ok().filter(|_| com)?;
    answer.recv_timeout(limit).ok()
}

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

fn frame(r: RECT) -> Frame {
    [r.left, r.top, r.right - r.left, r.bottom - r.top].map(f64::from)
}

fn utf16(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())])
}

// ---------- processes ----------

struct Held(HANDLE);

impl Drop for Held {
    fn drop(&mut self) {
        unsafe { let _ = CloseHandle(self.0); }
    }
}

fn open(pid: i32) -> Option<Held> {
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, u32::try_from(pid).ok().filter(|p| *p > 0)?) }.ok().map(Held)
}

/// When a process that runs now began. None: it ended, or that is not readable.
pub fn started(pid: i32) -> Option<u64> {
    let p = open(pid)?;
    let (mut code, mut t) = (0, [FILETIME::default(); 4]);
    unsafe { GetExitCodeProcess(p.0, &mut code) }.ok()?;   // the number of a process stays while somebody holds it
    if code != STILL_ACTIVE.0 as u32 {
        return None;
    }
    let [began, ended, kernel, user] = &mut t;
    unsafe { GetProcessTimes(p.0, began, ended, kernel, user) }.ok()?;
    Some(u64::from(began.dwHighDateTime) << 32 | u64::from(began.dwLowDateTime)).filter(|t| *t != 0)
}

/// The integrity level: 0x2000 for a normal app, 0x3000 for one that runs as administrator.
pub fn rights(pid: i32) -> Option<u32> {
    let p = open(pid)?;
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(p.0, TOKEN_QUERY, &mut t).ok()?;
        let t = Held(t);
        let (mut buf, mut n) = ([0u64; 16], 0);
        GetTokenInformation(t.0, TokenIntegrityLevel, Some(buf.as_mut_ptr().cast()), size_of_val(&buf) as u32, &mut n).ok()?;
        let sid = (*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let last = u32::from(*GetSidSubAuthorityCount(sid)).checked_sub(1)?;
        Some(*GetSidSubAuthority(sid, last))
    }
}

/// The path of a file as it is on its disk: long names, and what a link points to. `dos`: with a drive letter.
fn true_path(path: &str, dos: bool) -> Option<String> {
    unsafe {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let f = Held(CreateFileW(&HSTRING::from(path), 0, share, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None).ok()?);
        let mut b = vec![0u16; 32768];
        let n = GetFinalPathNameByHandleW(f.0, &mut b, if dos { VOLUME_NAME_DOS } else { VOLUME_NAME_NT });
        b.get(..n as usize).filter(|b| !b.is_empty()).map(utf16)
    }
}

/// The program of a process, by the path of its device.
fn program(p: &Held) -> Option<String> {
    let (mut b, mut n) = (vec![0u16; 32768], 32768);
    unsafe { QueryFullProcessImageNameW(p.0, PROCESS_NAME_NATIVE, PWSTR(b.as_mut_ptr()), &mut n) }.ok()?;
    let path = utf16(b.get(..n as usize)?);
    // a file on a network is not opened: that may hang
    super::rules::file_name(&path)?;
    true_path(&format!(r"\\?\GLOBALROOT{path}"), false)
}

fn package(p: &Held) -> Package {
    unsafe {
        let (mut b, mut n) = ([0u16; 256], 256);
        match GetPackageFamilyName(p.0, &mut n, Some(PWSTR(b.as_mut_ptr()))) {
            APPMODEL_ERROR_NO_PACKAGE => return Package::None,
            ERROR_SUCCESS => {}
            _ => return Package::Unknown,
        }
        let family = utf16(&b);
        let (mut full, mut n) = ([0u16; 256], 256);
        if GetPackageFullName(p.0, &mut n, Some(PWSTR(full.as_mut_ptr()))) != ERROR_SUCCESS {
            return Package::Unknown;
        }
        let (mut at, mut n) = (vec![0u16; 32768], 32768);
        if GetPackagePathByFullName(&HSTRING::from(utf16(&full)), &mut n, Some(PWSTR(at.as_mut_ptr()))) != ERROR_SUCCESS {
            return Package::Unknown;
        }
        true_path(&utf16(&at), false).map_or(Package::Unknown, |folder| Package::In { family, folder })
    }
}

/// The name of an app from the Store, as the Start menu shows it.
fn store_name(p: &Held) -> Option<String> {
    let (mut b, mut n) = ([0u16; 256], 256);
    if unsafe { GetApplicationUserModelId(p.0, &mut n, Some(PWSTR(b.as_mut_ptr()))) } != ERROR_SUCCESS {
        return None;
    }
    let place = HSTRING::from(format!(r"shell:AppsFolder\{}", utf16(&b)));
    let ask = move || unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&place, None)?;
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY)?;
        let text = name.to_string().unwrap_or_default();
        CoTaskMemFree(Some(name.0.cast()));
        windows::core::Result::Ok(text)
    };
    apart(CALL, ask)?.ok().filter(|t| !t.trim().is_empty())
}

/// The name a program has for itself, as the task manager shows it.
fn description(path: &str) -> Option<String> {
    unsafe {
        let path = HSTRING::from(path);
        let size = GetFileVersionInfoSizeW(&path, None);
        let mut b = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, b.as_mut_ptr().cast()).ok()?;
        let (mut at, mut n) = (std::ptr::null_mut(), 0);
        let found = VerQueryValueW(b.as_ptr().cast(), w!("\\VarFileInfo\\Translation"), &mut at, &mut n).as_bool() && n >= 4;
        let [lang, page] = if found { *at.cast::<[u16; 2]>() } else { [0x409, 0x4b0] };
        let key = HSTRING::from(format!("\\StringFileInfo\\{lang:04x}{page:04x}\\FileDescription"));
        if !VerQueryValueW(b.as_ptr().cast(), &key, &mut at, &mut n).as_bool() || n == 0 {
            return None;
        }
        Some(utf16(std::slice::from_raw_parts(at.cast::<u16>(), n as usize)).trim().to_string()).filter(|t| !t.is_empty())
    }
}

/// What does not change while a process runs.
#[derive(Clone, Debug)]
pub struct Program {
    pub name: String,
    /// "" when it is not known.
    pub file: String,
    path: Option<String>,
    package: Package,
}

impl Program {
    /// From the same file.
    pub fn is(&self, other: &Program) -> bool {
        self.path.is_some() && self.path == other.path
    }
}

pub fn program_of(pid: i32, started: u64) -> Option<Program> {
    static KNOWN: Mutex<Option<HashMap<(i32, u64), Program>>> = Mutex::new(None);
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = known().as_ref().and_then(|k| k.get(&(pid, started))) {
        return Some(p.clone());
    }
    let p = open(pid)?;
    let path = program(&p);
    let file = path.as_deref().and_then(|p| p.rsplit('\\').next()).unwrap_or("").to_string();
    let stem = file.rsplit_once('.').map_or(file.as_str(), |f| f.0).to_string();
    let package = package(&p);
    let name = match path.as_deref().and_then(|p| true_path(&format!(r"\\?\GLOBALROOT{p}"), true)) {
        _ if file.eq_ignore_ascii_case("explorer.exe") => "File Explorer".into(),   // its file says "Windows Explorer"
        Some(at) => Some(&package).filter(|i| matches!(i, Package::In { .. })).and_then(|_| store_name(&p)).or_else(|| description(&at)).unwrap_or(stem),
        None => stem,
    };
    let found = Program { name, file, path, package };
    let mut k = known();
    let k = k.get_or_insert_default();
    if k.len() >= 500 {
        k.clear();
    }
    k.insert((pid, started), found.clone());
    Some(found)
}

/// The app of a process, and its program. `all`: the windows there are now.
pub fn app_of(pid: i32, all: &[Win]) -> Option<(AppId, Program)> {
    let started = started(pid)?;
    let p = program_of(pid, started)?;
    let console = all.iter().any(|w| w.pid == pid && w.class == CONSOLE);
    Some((AppId { id: id_of(&p.name, p.path.as_deref(), &p.package, console), name: p.name.clone(), pid, started }, p))
}

// ---------- windows ----------

unsafe extern "system" fn add(h: HWND, all: LPARAM) -> BOOL {
    unsafe { (*(all.0 as *mut Vec<isize>)).push(h.0 as isize) };
    TRUE
}

fn inner(h: isize) -> Vec<isize> {
    let mut all: Vec<isize> = vec![];
    unsafe { let _ = EnumChildWindows(Some(hwnd(h)), Some(add), LPARAM(&raw mut all as isize)); }
    all
}

pub fn class(h: isize) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd(h), &mut b) };
    utf16(&b[..n.max(0) as usize])
}

pub fn thread_and_pid(h: isize) -> (u32, i32) {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
    (thread, pid as i32)
}

/// As it is drawn, without the edge nobody sees.
pub fn bounds(h: isize) -> Frame {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(hwnd(h), DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(hwnd(h), &mut r);
        }
    }
    frame(r)
}

/// The process of the app a window belongs to, and the window its controls are in.
fn owner_of(h: isize, class: &str) -> (i32, isize) {
    let own = (thread_and_pid(h).1, h);
    if class != FRAME_HOST {
        return own;
    }
    let host = started(own.0).and_then(|t| program_of(own.0, t)).is_some_and(|p| p.file.eq_ignore_ascii_case("ApplicationFrameHost.exe"));
    let inner: Vec<_> = inner(h).into_iter().map(|c| (self::class(c), thread_and_pid(c).1, c)).collect();
    owner(class, host, own, &inner)
}

fn win(h: isize) -> Win {
    unsafe {
        let class = class(h);
        let (pid, root) = owner_of(h, &class);
        let (mut cloaked, mut title) = (0u32, [0u16; 512]);
        let _ = DwmGetWindowAttribute(hwnd(h), DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        // the one that never sends a message, also not to a window of our own
        let n = InternalGetWindowText(hwnd(h), &mut title);
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) as u32);
        let has = |s: WINDOW_EX_STYLE| (style & s).0 != 0;
        let (mut alpha, mut flags) = (0u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
        let mut solid = || GetLayeredWindowAttributes(hwnd(h), None, Some(&mut alpha), Some(&mut flags)).is_ok() && flags == LWA_ALPHA && alpha > 242;
        let see_through = has(WS_EX_TRANSPARENT) || (has(WS_EX_LAYERED) && !solid());
        Win { hwnd: h, pid, root, title: utf16(&title[..n.max(0) as usize]), class, owner: GetWindow(hwnd(h), GW_OWNER).map_or(0, |o| o.0 as isize),
              frame: bounds(h), minimized: IsIconic(hwnd(h)).as_bool(), cloaked: cloaked != 0, tool: has(WS_EX_TOOLWINDOW) && !has(WS_EX_APPWINDOW),
              enabled: windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(hwnd(h)).as_bool(), see_through }
    }
}

/// Every top-level window that is not hidden, the top one first.
pub fn list() -> Vec<Win> {
    let mut all: Vec<isize> = vec![];
    unsafe { let _ = EnumWindows(Some(add), LPARAM(&raw mut all as isize)); }
    all.into_iter().filter(|h| unsafe { IsWindowVisible(hwnd(*h)) }.as_bool()).map(win).collect()
}

pub fn screens() -> Vec<Frame> {
    unsafe extern "system" fn one(m: HMONITOR, _: HDC, _: *mut RECT, all: LPARAM) -> BOOL {
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            if GetMonitorInfoW(m, &mut i).as_bool() {
                (*(all.0 as *mut Vec<Frame>)).push(frame(i.rcMonitor));
            }
        }
        TRUE
    }
    let mut all: Vec<Frame> = vec![];
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(one), LPARAM(&raw mut all as isize)); }
    all
}

/// The windows of Explorer where each tab shows a folder of files. The Control Panel and "This PC" have the same class and the
/// same program, but no address of a file. Not known: none.
pub fn folders() -> HashSet<isize> {
    let ask = || unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let mut found: HashMap<isize, bool> = HashMap::new();
        for i in 0..all.Count()? {
            let tab: IWebBrowser2 = all.Item(&VARIANT::from(i))?.cast()?;
            *found.entry(tab.HWND()?.0).or_insert(true) &= tab.LocationURL().is_ok_and(|u| u.to_string().starts_with("file:"));
        }
        windows::core::Result::Ok(found.into_iter().filter(|f| f.1).map(|f| f.0).collect())
    };
    apart(CALL, ask).and_then(Result::ok).unwrap_or_default()
}

/// The folders, when the app is the one that also draws the desktop.
pub fn folders_of(id: &str) -> Option<HashSet<isize>> {
    System::Windows.files(id).then(folders)
}

/// Whether one of these windows, or one in it, is drawn by a web engine. No window: not known.
pub fn web(wins: &[&Win]) -> Option<bool> {
    (!wins.is_empty()).then(|| wins.iter().any(|w| is_web(&w.class) || inner(w.root).into_iter().any(|c| is_web(&class(c)))))
}

/// The window that takes the keys of the thread of `h`, while that is not in front too. 0: none.
pub fn focus(h: isize) -> isize {
    let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(thread_and_pid(h).0, &mut g) }.map_or(0, |()| g.hwndFocus.0 as isize)
}

/// Whether the window takes messages at all. Windows itself calls an app hung only after 5 s.
pub fn answers(h: isize) -> bool {
    const PING: u32 = 1000;
    unsafe {
        !IsHungAppWindow(hwnd(h)).as_bool() && SendMessageTimeoutW(hwnd(h), WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, PING, None).0 != 0
    }
}

pub fn front() -> Option<i32> {
    let h = unsafe { GetForegroundWindow() }.0 as isize;
    (h != 0).then(|| owner_of(h, &class(h)).0)
}

pub fn pointer() -> Option<(f64, f64)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok().map(|()| (f64::from(p.x), f64::from(p.y)))
}

/// The lock state Windows gives for this session, and the desktop that takes the input.
pub fn session() -> (Option<i32>, Option<String>) {
    unsafe {
        let (mut b, mut n) = (PWSTR::null(), 0);
        let state = WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut b, &mut n).ok().and_then(|()| {
            let i = b.0.cast::<WTSINFOEXW>();
            let flags = (n as usize >= size_of::<WTSINFOEXW>() && (*i).Level == 1).then(|| (*i).Data.WTSInfoExLevel1.SessionFlags);
            WTSFreeMemory(b.0.cast());
            flags
        });
        let desktop = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS).ok().and_then(|d| {
            let mut b = [0u16; 64];
            let r = GetUserObjectInformationW(HANDLE(d.0), UOI_NAME, Some(b.as_mut_ptr().cast()), size_of_val(&b) as u32, None);
            let _ = CloseDesktop(d);
            r.ok().map(|()| utf16(&b))
        });
        (state, desktop)
    }
}
