// What Windows says about processes and windows: who runs, with which rights, from which file, and what is on the screen.
// No call in here waits for another app, but for the few that run `apart`. Reading the window list and the time a process
// started are ported from win/probe.rs of the Windows client of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors;
// the licence text is in THIRD-PARTY-NOTICES.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use windows::core::{BOOL, HSTRING, Interface as _, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL, TOKEN_QUERY};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::Storage::Packaging::Appx::{GetApplicationUserModelId, GetPackageFamilyName, GetPackageFullName, GetPackagePathByFullName};
use windows::Win32::System::Com::{CoCreateInstance, CoIncrementMTAUsage, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::RemoteDesktop::{WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW, WTS_CURRENT_SESSION};
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, UOI_NAME};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{IShellItem, IShellWindows, IWebBrowser2, SHCreateItemFromParsingName, ShellWindows, SIGDN_NORMALDISPLAY};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::rules::{id_of, is_part, is_sure, is_web, is_webview, owner, text_in, turn, Package, Win, CONSOLE, FRAME_HOST};
use crate::desk::driver::AppId;
use crate::desk::look::Frame;
use crate::desk::system::System;

/// The most that a call which has no limit of its own may take.
pub const CALL: Duration = Duration::from_secs(2);

/// Do it on a thread of its own, which counts in real pixels and may use COM. Gives where its answer comes. None: there is no such
/// thread, and nothing is done.
pub fn start<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<Receiver<T>> {
    // while this is held, each thread that did not choose belongs to the many-threaded part of COM
    static COM: LazyLock<bool> = LazyLock::new(|| unsafe { CoIncrementMTAUsage() }.is_ok());
    let (done, answer) = channel();
    if !*COM {
        return None;
    }
    std::thread::Builder::new().name("desk".into()).spawn(move || {
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let _ = done.send(f());
    }).ok()?;
    Some(answer)
}

/// The same, and wait for it. None: no answer within `limit`; the thread is left behind.
pub fn apart<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    start(f)?.recv_timeout(limit).ok()
}

/// The same for a question that may never be answered: while a thread left behind by it is there, no second one is made.
pub fn apart_once<T: Send + 'static>(what: &'static str, of: isize, limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let until = Instant::now() + limit;
    let turn = turn(what, of, limit)?;
    apart(until.saturating_duration_since(Instant::now()), move || {
        let _turn = turn;
        f()
    })
}

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

/// Another app says its own numbers, also ones whose difference is too large for an i32.
pub fn frame(r: RECT) -> Frame {
    let [left, top, right, bottom] = [r.left, r.top, r.right, r.bottom].map(f64::from);
    [left, top, right - left, bottom - top]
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

/// The path a process was started by, with its device. No file is opened for it.
fn image(p: &Held) -> Option<String> {
    let (mut b, mut n) = (vec![0u16; 32768], 32768);
    unsafe { QueryFullProcessImageNameW(p.0, PROCESS_NAME_NATIVE, PWSTR(b.as_mut_ptr()), &mut n) }.ok()?;
    b.get(..n as usize).map(utf16)
}

/// The folder of Windows for its own programs, by its device and in small letters. No file is opened for it.
fn system() -> Option<String> {
    let (mut b, mut disk) = ([0u16; 260], [0u16; 260]);
    let n = unsafe { GetSystemDirectoryW(Some(&mut b)) } as usize;
    let path = utf16(b.get(..n)?);
    let (drive, rest) = path.split_at_checked(2)?;
    (unsafe { QueryDosDeviceW(&HSTRING::from(drive), Some(&mut disk)) } != 0).then(|| format!("{}{rest}", utf16(&disk)).to_lowercase())
}

/// The process that started this one. A number may be used again: then it began later, and is another one.
pub(super) fn parent(pid: i32) -> Option<i32> {
    let all = Held(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?);
    let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = unsafe { Process32FirstW(all.0, &mut p) };
    while more.is_ok() && p.th32ProcessID as i32 != pid {
        more = unsafe { Process32NextW(all.0, &mut p) };
    }
    more.ok()?;
    let up = p.th32ParentProcessID as i32;
    (started(up)? <= started(pid)?).then_some(up)
}

/// The program of a process, by the path of its device.
fn program(p: &Held) -> Option<String> {
    let path = image(p)?;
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
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&place, None).ok()?;
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let text = name.to_string().unwrap_or_default();
        CoTaskMemFree(Some(name.0.cast()));
        Some(text).filter(|t| !t.trim().is_empty())
    }
}

/// A text of a program's file: `FileDescription`, the name the task manager shows, or `OriginalFilename`.
fn version_text(path: &str, key: &str) -> Option<String> {
    unsafe {
        let path = HSTRING::from(path);
        // a file says itself how much that is; what cannot be had ends the program
        let size = Some(GetFileVersionInfoSizeW(&path, None)).filter(|n| *n < 1 << 20)?;
        let mut b = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, b.as_mut_ptr().cast()).ok()?;
        // where it begins in the block, and the length the file says it has
        let ask = |key: &HSTRING| {
            let (mut at, mut n) = (std::ptr::null_mut(), 0);
            let found = VerQueryValueW(b.as_ptr().cast(), key, &mut at, &mut n).as_bool() && n > 0;
            found.then(|| ((at as usize).wrapping_sub(b.as_ptr() as usize), n as usize))
        };
        let pair = ask(&HSTRING::from(r"\VarFileInfo\Translation")).filter(|t| t.1 >= 4).and_then(|t| b.get(t.0..)?.get(..4));
        let [lang, page] = pair.map_or([0x409, 0x4b0], |p| [u16::from_le_bytes([p[0], p[1]]), u16::from_le_bytes([p[2], p[3]])]);
        let (at, n) = ask(&HSTRING::from(format!(r"\StringFileInfo\{lang:04x}{page:04x}\{key}")))?;
        Some(text_in(&b, at, n).trim().to_string()).filter(|t| !t.is_empty())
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
    /// The file name it has in its own file, which a renamed copy keeps.
    original: Option<String>,
}

pub fn program_of(pid: i32, started: u64) -> Option<Program> {
    static KNOWN: Mutex<Option<HashMap<(i32, u64), Program>>> = Mutex::new(None);
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = known().as_ref().and_then(|k| k.get(&(pid, started))) {
        return Some(p.clone());
    }
    // its files may be on a disk that sleeps
    let (found, sure) = apart_once("program", pid as isize, CALL, move || read_program(pid))??;
    if sure {
        let mut k = known();
        let k = k.get_or_insert_default();
        if k.len() >= 500 {
            k.clear();
        }
        k.insert((pid, started), found.clone());
    }
    Some(found)
}

/// Waits for files. With it: whether all of it could be read.
fn read_program(pid: i32) -> Option<(Program, bool)> {
    let p = open(pid)?;
    let path = program(&p);
    let file = path.as_deref().and_then(|p| p.rsplit('\\').next()).unwrap_or("").to_string();
    let stem = file.rsplit_once('.').map_or(file.as_str(), |f| f.0).to_string();
    let package = package(&p);
    let store = matches!(package, Package::In { .. }).then(|| store_name(&p)).flatten();
    let sure = is_sure(path.as_deref(), &package, store.is_some());
    let at = path.as_deref().and_then(|p| true_path(&format!(r"\\?\GLOBALROOT{p}"), true));
    let name = match &at {
        _ if file.eq_ignore_ascii_case("explorer.exe") => "File Explorer".into(),   // its file says "Windows Explorer"
        Some(at) => store.or_else(|| version_text(at, "FileDescription")).unwrap_or(stem),
        None => stem,
    };
    let original = at.and_then(|at| version_text(&at, "OriginalFilename"));
    Some((Program { name, file, path, package, original }, sure))
}

/// Whether that process draws a part of a window of the app: the app started it, and it runs the same file, as the graphics process
/// of a browser does, or WebView. Another copy of the app that somebody else started is another app.
pub fn draws_for(app: &AppId, pid: i32) -> bool {
    let program = |pid: i32| started(pid).and_then(|t| program_of(pid, t)).and_then(|p| p.path);
    let (Some(own), Some(system)) = (program(app.pid), system()) else { return false };
    is_part(pid, app.pid, |p| program(p).is_some_and(|p| p == own || is_webview(&p, &system)), parent)
}

/// The app of a process, and its program. `all`: the windows there are now.
pub fn app_of(pid: i32, all: &[Win]) -> Option<(AppId, Program)> {
    let started = started(pid)?;
    let p = program_of(pid, started)?;
    let console = all.iter().any(|w| w.pid == pid && w.class == CONSOLE);
    Some((AppId { id: id_of(&p.name, p.path.as_deref(), &p.package, console, p.original.as_deref()), name: p.name.clone(), pid, started }, p))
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
pub fn owner_of(h: isize, class: &str) -> (i32, isize) {
    let own = (thread_and_pid(h).1, h);
    if class != FRAME_HOST {
        return own;
    }
    let host = open(own.0).and_then(|p| image(&p)).zip(system()).is_some_and(|(path, s)| path.to_lowercase() == format!(r"{s}\applicationframehost.exe"));
    let store = |pid| open(pid).is_some_and(|p| unsafe { GetPackageFamilyName(p.0, &mut 0, None) } == ERROR_INSUFFICIENT_BUFFER);
    let inner: Vec<_> = inner(h).into_iter().map(|c| (self::class(c), thread_and_pid(c).1, c)).collect();
    owner(class, host, own, &inner, store)
}

/// Whether a window of a process that is not `ours` can be seen in this one: any program can put one into it.
pub fn has_stranger(h: isize, ours: impl Fn(i32) -> bool) -> bool {
    let seen = |c: &isize| unsafe { IsWindowVisible(hwnd(*c)) }.as_bool() && { let f = bounds(*c); f[2] >= 1.0 && f[3] >= 1.0 };
    inner(h).into_iter().filter(seen).any(|c| !ours(thread_and_pid(c).1))
}

/// How much smaller the app draws its window than it is on the screen: 1 when it knows the scaling of the screen.
pub fn drawn_scale(h: isize) -> f64 {
    let (mut x, mut y) = (0, 0);
    unsafe {
        let app = GetDpiForWindow(hwnd(h));
        match GetDpiForMonitor(MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut x, &mut y) {
            Ok(()) if app != 0 && x != 0 => f64::from(app) / f64::from(x),
            _ => 0.0,   // not known
        }
    }
}

pub(super) fn win(h: isize) -> Win {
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

/// Every top-level window, also the hidden ones, the top one first.
pub fn tops() -> Vec<isize> {
    let mut all: Vec<isize> = vec![];
    unsafe { let _ = EnumWindows(Some(add), LPARAM(&raw mut all as isize)); }
    all
}

/// Every top-level window that is not hidden, the top one first.
pub fn list() -> Vec<Win> {
    tops().into_iter().filter(|h| is_visible(*h)).map(win).collect()
}

pub fn is_visible(h: isize) -> bool {
    unsafe { IsWindowVisible(hwnd(h)) }.as_bool()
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
    apart_once("folders", 0, CALL, ask).and_then(Result::ok).unwrap_or_default()
}

/// The folders, when the app is the one that also draws the desktop.
pub fn folders_of(id: &str) -> Option<HashSet<isize>> {
    System::Windows.files(id).then(folders)
}

/// Whether one of these windows, or one in it, is drawn by a web engine. No window: not known.
pub fn web(wins: &[&Win]) -> Option<bool> {
    (!wins.is_empty()).then(|| wins.iter().any(|w| is_web(&w.class) || inner(w.root).into_iter().any(|c| is_web(&class(c)))))
}

/// Whether the app started a program that shows web pages for it. It may draw into a window of the app, so no window tells of it.
pub fn has_webview(pid: i32) -> bool {
    let Some(all) = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok().map(Held) else { return true };
    let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = unsafe { Process32FirstW(all.0, &mut p) };
    while more.is_ok() {
        if p.th32ParentProcessID as i32 == pid && utf16(&p.szExeFile).eq_ignore_ascii_case("msedgewebview2.exe") {
            return true;
        }
        more = unsafe { Process32NextW(all.0, &mut p) };
    }
    false
}

/// The window that takes the keys of the thread of `h`, while that is not in front too. 0: none.
pub fn focus(h: isize) -> isize {
    let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(thread_and_pid(h).0, &mut g) }.map_or(0, |()| g.hwndFocus.0 as isize)
}

/// Whether a menu is open in the thread of `h`, as a classic one is.
pub fn in_menu(h: isize) -> bool {
    let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(thread_and_pid(h).0, &mut g) }.is_ok_and(|()| g.flags.0 & (GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0 | GUI_SYSTEMMENUMODE.0) != 0)
}

/// The window that gets what the user types now.
pub fn user_focus() -> isize {
    let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(0, &mut g) }.map_or(0, |()| g.hwndFocus.0 as isize)
}

/// Whether `h` is this window or one in it. The list of an open drop-down has a window of its own.
pub fn is_in(root: isize, h: isize) -> bool {
    h == root || unsafe { IsChild(hwnd(root), hwnd(h)) }.as_bool() || (class(h) == "ComboLBox" && thread_and_pid(h) == thread_and_pid(root))
}

pub fn is_on(h: isize) -> bool {
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(hwnd(h)) }.as_bool()
}

/// Whether the window takes messages at all. Windows itself calls an app hung only after 5 s.
pub fn answers(h: isize) -> bool {
    const PING: u32 = 1000;
    unsafe {
        !IsHungAppWindow(hwnd(h)).as_bool() && SendMessageTimeoutW(hwnd(h), WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, PING, None).0 != 0
    }
}

/// The window in front; 0: none, or one that is just on its way.
pub fn front_window() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

pub fn front() -> Option<i32> {
    let h = front_window();
    (h != 0).then(|| owner_of(h, &class(h)).0)
}

/// Asks Windows to put this window in front, and looks whether it did. Windows may refuse, and nothing here gets around that.
pub fn bring(h: isize) -> bool {
    let until = Instant::now() + Duration::from_secs(1);
    let _ = apart_once("front", h, CALL, move || unsafe { SetForegroundWindow(hwnd(h)) }.as_bool());
    while front_window() != h && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    front_window() == h
}

/// The top window that a click at this point of the screen would go to. 0: none.
pub fn hit((x, y): (f64, f64)) -> isize {
    unsafe { GetAncestor(WindowFromPoint(POINT { x: x as i32, y: y as i32 }), GA_ROOT) }.0 as isize
}

/// The windows at this point that can take a click, the top one first.
pub fn at((x, y): (f64, f64)) -> Vec<Win> {
    list().into_iter().filter(|w| w.on_screen() && !w.see_through && (0.0..w.frame[2]).contains(&(x - w.frame[0])) && (0.0..w.frame[3]).contains(&(y - w.frame[1]))).collect()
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
