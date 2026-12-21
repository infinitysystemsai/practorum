// The apps in the Start menu, and starting one of them. Nothing else is ever started: no path, no document, no address, and nothing
// that a text of its own is given to.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{Interface as _, GUID, PWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, SHCreateItemFromParsingName, SHGetIDListFromObject, ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_IDLIST,
    SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE;

use super::rules::{start_id, Entry};
use super::windows::{apart, apart_once, CALL};

const TARGET: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25), pid: 2 };
const WITH: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x436f2667_14e2_4feb_b30a_146c53b5b674), pid: 100 };
/// For the tests: when Windows was last going to be asked to start an app, taken before the last look that it may; as the times
/// processes begin go.
#[cfg(test)]
pub static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// For the tests: when Windows last said it took one.
#[cfg(test)]
pub static TOOK: Mutex<Option<Instant>> = Mutex::new(None);
/// For the tests: of the last start, how long the look for the app took, and when Windows was asked, how long it took to answer and what.
#[cfg(test)]
pub static SHELL: Mutex<Option<(Duration, Option<(Duration, bool)>)>> = Mutex::new(None);

/// For the tests: the time now, as the times processes begin go.
#[cfg(test)]
pub fn now() -> u64 {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() / 100) as u64 + 116_444_736_000_000_000
}

/// A new app is found after that; the list takes long to read.
const FRESH: Duration = Duration::from_secs(20);

fn text(p: windows::core::Result<PWSTR>) -> Option<String> {
    let p = p.ok().filter(|p| !p.is_null())?;
    let t = unsafe { p.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(p.0.cast())) };
    t.filter(|t| !t.trim().is_empty())
}

/// `one`: the first that `f` gives is enough.
fn each<T>(one: bool, mut f: impl FnMut(&IShellItem) -> Option<T>) -> windows::core::Result<Vec<T>> {
    unsafe {
        let all: IShellItem = SHCreateItemFromParsingName(windows::core::w!("shell:AppsFolder"), None)?;
        let all: IEnumShellItems = all.BindToHandler(None, &BHID_EnumItems)?;
        let (mut found, mut next) = (vec![], [None]);
        while !(one && !found.is_empty()) && all.Next(&mut next, None).is_ok() {
            let Some(item) = next[0].take() else { break };
            found.extend(f(&item));
        }
        Ok(found)
    }
}

fn name(i: &IShellItem, kind: SIGDN) -> Option<String> {
    text(unsafe { i.GetDisplayName(kind) })
}

/// Every app of the Start menu whose id is sure.
pub fn all() -> Vec<Entry> {
    static KNOWN: Mutex<Option<(Instant, Vec<Entry>)>> = Mutex::new(None);
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, all)) = known().as_ref().filter(|k| k.0.elapsed() < FRESH) {
        return all.clone();
    }
    let read = || each(false, |i| {
        let (name, place) = (name(i, SIGDN_NORMALDISPLAY)?, name(i, SIGDN_PARENTRELATIVEPARSING)?);
        let more: IShellItem2 = i.cast().ok()?;
        let (target, with) = (text(unsafe { more.GetString(&TARGET) }), text(unsafe { more.GetString(&WITH) }));
        let id = start_id(&place, target.as_deref().map(|t| (t, with.as_deref().unwrap_or(""))))?;
        Some(Entry { name, id, place })
    });
    let Some(Ok(all)) = apart_once("start menu", 0, CALL * 2, read) else { return vec![] };
    *known() = Some((Instant::now(), all.clone()));
    all
}

/// Starts it as the Start menu does, but asks it not to take the front. Windows says no more than that it took it. `go_on`: asked
/// right before; after the time of the caller it is not asked any more, and nothing starts.
pub fn open(e: &Entry, go_on: impl FnOnce() -> bool + Send + 'static) -> bool {
    let (place, until) = (e.place.clone(), Instant::now() + CALL);
    let go = move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);   // what the shell starts may need it
        let list = each(true, |i| (name(i, SIGDN_PARENTRELATIVEPARSING)? == place).then(|| SHGetIDListFromObject(i).ok()).flatten());
        let Some(list) = list.ok().and_then(|l| l.into_iter().next()) else { return false };
        let mut s = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_IDLIST | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC, lpIDList: list.cast(), nShow: SW_SHOWNOACTIVATE.0, ..Default::default() };
        let asked = Instant::now() < until && {
            #[cfg(test)]
            ASKED.store(now(), std::sync::atomic::Ordering::Relaxed);
            go_on()
        };
        #[cfg(test)]
        let at = Instant::now();
        let ok = asked && ShellExecuteExW(&mut s).is_ok();
        #[cfg(test)]
        {
            *SHELL.lock().unwrap() = Some((at - (until - CALL), asked.then(|| (at.elapsed(), ok))));
            if ok {
                *TOOK.lock().unwrap() = Some(Instant::now());
            }
        }
        CoTaskMemFree(Some(list.cast()));
        ok
    };
    apart(CALL, go).unwrap_or(false)
}
