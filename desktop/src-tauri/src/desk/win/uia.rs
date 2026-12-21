// The controls of one window and what is done with them, through UI Automation. One client for the app, which never moves the
// focus, and no call of it waits longer than `CALL`. What a field holds is asked of that field alone, and never of a secret one. The
// cached reading of a window is ported from win/ax.rs, and the acts from win/uia.rs, of the Windows client of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence
// text is in THIRD-PARTY-NOTICES.

use std::collections::VecDeque;
use std::sync::OnceLock;

use windows::core::{Interface, Result, BSTR};
use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Ole::SafeArrayDestroy;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::STATE_SYSTEM_DEFAULT;

use super::input;
use super::rules::{answer, held, Ask, Can, Node, Raw, Said, Tree};
use super::windows::{frame, hwnd, CALL};
use super::Clock;
use crate::desk::driver::Fail;

pub type El = IUIAutomationElement;

struct Uia {
    uia: IUIAutomation2,
    /// What is asked with an element and all in it, and with one alone.
    whole: IUIAutomationCacheRequest,
    one: IUIAutomationCacheRequest,
    view: IUIAutomationCondition,
}

// The objects of a client made in the many-threaded part of COM may be used from each thread in it; `apart` gives no other.
unsafe impl Send for Uia {}
unsafe impl Sync for Uia {}

const ASKED: [UIA_PROPERTY_ID; 32] = [
    UIA_RuntimeIdPropertyId, UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_HelpTextPropertyId, UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId,
    UIA_FrameworkIdPropertyId, UIA_ProcessIdPropertyId, UIA_NativeWindowHandlePropertyId, UIA_IsPasswordPropertyId, UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId, UIA_HasKeyboardFocusPropertyId, UIA_BoundingRectanglePropertyId, UIA_WindowIsModalPropertyId, UIA_IsDialogPropertyId,
    UIA_IsInvokePatternAvailablePropertyId, UIA_IsTogglePatternAvailablePropertyId, UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId, UIA_IsScrollPatternAvailablePropertyId, UIA_IsValuePatternAvailablePropertyId, UIA_ValueIsReadOnlyPropertyId,
    UIA_IsLegacyIAccessiblePatternAvailablePropertyId, UIA_LegacyIAccessibleDefaultActionPropertyId,
    UIA_IsScrollItemPatternAvailablePropertyId, UIA_ScrollHorizontallyScrollablePropertyId, UIA_ScrollVerticallyScrollablePropertyId,
    UIA_ToggleToggleStatePropertyId, UIA_SelectionItemIsSelectedPropertyId, UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_ScrollVerticalScrollPercentPropertyId,
];

impl Uia {
    fn new() -> Result<Uia> {
        unsafe {
            let uia: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            uia.SetAutoSetFocus(false)?;   // else each act takes the front and the user's letters
            uia.SetConnectionTimeout(CALL.as_millis() as u32)?;
            uia.SetTransactionTimeout(CALL.as_millis() as u32)?;
            let view = uia.ControlViewCondition()?;
            let ask = |scope| -> Result<IUIAutomationCacheRequest> {
                let c = uia.CreateCacheRequest()?;
                for p in ASKED {
                    c.AddProperty(p)?;
                }
                c.SetTreeScope(scope)?;
                c.SetTreeFilter(&view)?;
                Ok(c)
            };
            Ok(Uia { whole: ask(TreeScope_Subtree)?, one: ask(TreeScope_Element)?, view: view.clone(), uia })
        }
    }

    /// Stands for an element of one process while it is there.
    fn key(&self, el: &El) -> Vec<i32> {
        unsafe {
            let Ok(a) = el.GetRuntimeId() else { return vec![] };
            let mut at = std::ptr::null_mut();
            let n = self.uia.IntSafeArrayToNativeArray(a, &mut at).unwrap_or(0);
            let key = if at.is_null() { vec![] } else { std::slice::from_raw_parts(at, n.max(0) as usize).to_vec() };
            CoTaskMemFree(Some(at.cast()));
            let _ = SafeArrayDestroy(a);
            key
        }
    }

    fn raw(&self, el: &El) -> Raw {
        unsafe {
            let say = |t: Result<BSTR>| t.map(|t| t.to_string()).unwrap_or_default();
            let is = |p| el.GetCachedPropertyValue(p).ok().and_then(|v| bool::try_from(&v).ok());
            let r = el.CachedBoundingRectangle().unwrap_or_default();
            let get = |p| el.GetCachedPropertyValue(p).ok();
            // Windows gives a number also for what a control does not have
            let number = |has, p| get(has).and_then(|v| bool::try_from(&v).ok()).filter(|h| *h).and_then(|_| i32::try_from(&get(p)?).ok());
            let chosen = (is(UIA_IsSelectionItemPatternAvailablePropertyId) == Some(true)).then(|| is(UIA_SelectionItemIsSelectedPropertyId).map(i32::from)).flatten();
            let down = (is(UIA_IsScrollPatternAvailablePropertyId) == Some(true)).then(|| get(UIA_ScrollVerticalScrollPercentPropertyId).and_then(|v| f64::try_from(&v).ok())).flatten();
            let default = is(UIA_IsLegacyIAccessiblePatternAvailablePropertyId) == Some(true)
                && el.GetCachedPropertyValue(UIA_LegacyIAccessibleDefaultActionPropertyId).ok().and_then(|v| BSTR::try_from(&v).ok()).is_some_and(|a| !a.is_empty());
            let window = el.CachedNativeWindowHandle().map_or(0, |h| h.0 as isize);
            Raw {
                key: self.key(el),
                kind: el.CachedControlType().map_or(0, |k| k.0),
                name: el.CachedName().ok().map(|n| n.to_string()),
                help: say(el.CachedHelpText()), id: say(el.CachedAutomationId()), class: say(el.CachedClassName()), framework: say(el.CachedFrameworkId()),
                pid: el.CachedProcessId().unwrap_or(0),
                hwnd: window,
                password: el.CachedIsPassword().map_or(true, |p| p.as_bool()),   // not known: a secret
                enabled: el.CachedIsEnabled().is_ok_and(|e| e.as_bool()),
                offscreen: el.CachedIsOffscreen().is_ok_and(|o| o.as_bool()),
                focused: el.CachedHasKeyboardFocus().is_ok_and(|f| f.as_bool()),
                dialog: is(UIA_IsDialogPropertyId) == Some(true),
                modal: is(UIA_WindowIsModalPropertyId) == Some(true),
                can: Can {
                    invoke: is(UIA_IsInvokePatternAvailablePropertyId) == Some(true),
                    toggle: is(UIA_IsTogglePatternAvailablePropertyId) == Some(true),
                    select: is(UIA_IsSelectionItemPatternAvailablePropertyId) == Some(true),
                    expand: is(UIA_IsExpandCollapsePatternAvailablePropertyId) == Some(true),
                    scroll: is(UIA_IsScrollPatternAvailablePropertyId) == Some(true),
                    pages: [UIA_ScrollHorizontallyScrollablePropertyId, UIA_ScrollVerticallyScrollablePropertyId].map(|p| is(p) == Some(true)),
                    show: is(UIA_IsScrollItemPatternAvailablePropertyId) == Some(true),
                    write: is(UIA_IsValuePatternAvailablePropertyId) == Some(true) && is(UIA_ValueIsReadOnlyPropertyId) == Some(false) && !input::is_only_list(window),
                    default,
                },
                state: [number(UIA_IsTogglePatternAvailablePropertyId, UIA_ToggleToggleStatePropertyId), chosen,
                        number(UIA_IsExpandCollapsePatternAvailablePropertyId, UIA_ExpandCollapseExpandCollapseStatePropertyId), down.map(|d| (d * 100.0) as i32)],
                frame: frame(r),
            }
        }
    }
}

fn uia() -> std::result::Result<&'static Uia, Fail> {
    static UIA: OnceLock<std::result::Result<Uia, String>> = OnceLock::new();
    UIA.get_or_init(|| Uia::new().map_err(|e| e.to_string())).as_ref().map_err(|e| Fail::Other(format!("Windows gives no controls of other apps: {e}")))
}

fn all(a: Result<IUIAutomationElementArray>) -> Result<Vec<El>> {
    match a {
        Ok(a) => unsafe { (0..a.Length()?).map(|i| a.GetElement(i)).collect() },
        Err(e) if e.code().is_ok() => Ok(vec![]),   // "nothing" and no error
        Err(e) => Err(e),
    }
}

/// How many elements are asked one by one, the outer ones first, before all that is in one more is asked in one question: no
/// question is for the whole window, so the limits and a Stop are looked at between them.
const SINGLE: usize = 24;

/// The controls in a window, level by level, so a parent is always before what is in it, and their elements in the same order.
/// `mine`: the processes whose controls count; another one may draw a part of the window.
pub fn read(root: isize, max: usize, clock: &Clock, mine: impl Fn(i32) -> bool) -> std::result::Result<(Tree, Vec<El>), Fail> {
    let u = uia()?;
    let first = unsafe { u.uia.ElementFromHandleBuildCache(hwnd(root), &u.one) }.map_err(|e| failed(&e, clock))?;
    let ask = |el: &El, what| all(unsafe { el.FindAllBuildCache(TreeScope_Children, &u.view, what) });
    // with each element: its parent, and whether what is in it came with it
    let (mut queue, mut t, mut els) = (VecDeque::from([(first, 0, false)]), Tree::default(), vec![]);
    while let Some((el, up, known)) = queue.pop_front() {
        clock.stopped()?;
        if t.nodes.len() >= max || clock.left().is_zero() {
            t.partial = true;
            for up in queue.iter().map(|q| q.1).chain([up]) {
                // there is none when the time is over with the first answer
                if let Some(n) = t.nodes.get_mut(up) { n.cut = true }
            }
            break;
        }
        let mut raw = u.raw(&el);
        if !t.nodes.is_empty() && !mine(raw.pid) {
            (t.partial, t.nodes[up].cut) = (true, true);
            continue;
        }
        if raw.key.is_empty() {
            raw.key = t.nodes.get(up).map_or(vec![], |p| [&p.raw.key[..], &[-1 - els.len() as i32]].concat());   // it has none: its place
        }
        let mut n = Node::new(raw, t.nodes.get(up).map(|p| (up, p)));
        if !n.raw.password {
            let whole = known || els.len() >= SINGLE;
            let kids = if known { all(unsafe { el.GetCachedChildren() }) } else { ask(&el, if whole { &u.whole } else { &u.one }) };
            // too much in one question: the children alone
            let (kids, whole) = if whole && kids.is_err() && !clock.left().is_zero() { (ask(&el, &u.one), false) } else { (kids, whole) };
            match kids {
                Ok(kids) => queue.extend(kids.into_iter().map(|k| (k, els.len(), whole))),
                Err(_) => (t.partial, t.unread, n.cut) = (true, true, true),
            }
        }
        t.nodes.push(n);
        els.push(el);
    }
    if t.nodes.is_empty() { Err(clock.no_answer()) } else { Ok((t, els)) }
}

fn failed(e: &windows::core::Error, clock: &Clock) -> Fail {
    if e.code().0 as u32 == UIA_E_ELEMENTNOTAVAILABLE { Fail::LookAgain } else { clock.no_answer() }
}

/// Whether Return presses this button.
pub fn is_default(el: &El, clock: &Clock) -> std::result::Result<bool, Fail> {
    clock.check()?;
    let state = unsafe { el.GetCurrentPropertyValue(UIA_LegacyIAccessibleStatePropertyId) }.and_then(|v| i32::try_from(&v));
    Ok(state.map_err(|e| failed(&e, clock))? as u32 & STATE_SYSTEM_DEFAULT != 0)
}

/// What a field holds. None: it is secret, or did not say.
pub fn value(el: &El) -> Option<String> {
    unsafe {
        if el.CurrentIsPassword().map_or(true, |p| p.as_bool()) {
            return None;
        }
        el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?.CurrentValue().ok().map(|v| held(&el.CachedClassName().unwrap_or_default().to_string(), v.to_string()))
    }
}

/// The text of each field that is not secret, for as long as there is time.
pub fn values(t: &mut Tree, els: &[El], clock: &Clock) {
    for (n, el) in t.nodes.iter_mut().zip(els).filter(|(n, _)| n.has_value()) {
        n.value = if clock.check().is_ok() { value(el) } else { None };
    }
}

/// The element as it is now.
pub fn again(el: &El, clock: &Clock) -> std::result::Result<Raw, Fail> {
    clock.check()?;
    let u = uia()?;
    unsafe { el.BuildUpdatedCache(&u.one) }.map(|el| u.raw(&el)).map_err(|e| failed(&e, clock))
}

/// An element for another thread, see `Uia`.
pub struct Moved(El);

unsafe impl Send for Moved {}

impl Moved {
    pub fn new(el: &El) -> Moved {
        Moved(el.clone())
    }
    /// Asks the control to do something. `go_on`: looked at right before it is asked, and before each page.
    pub fn ask(self, what: &Ask, go_on: impl Fn() -> bool) -> Said {
        fn with<P: Interface>(el: &El, id: UIA_PATTERN_ID, f: impl FnOnce(P) -> Result<()>) -> Said {
            // the error of a control without it is no error of the act
            let Ok(p) = (unsafe { el.GetCurrentPatternAs::<P>(id) }) else { return answer(None) };
            answer(Some(f(p).map_or_else(|e| e.code().0 as u32, |()| 0)))
        }
        let el = &self.0;
        // the app may take long for each answer before it
        let go = || -> Result<()> { if go_on() { Ok(()) } else { Err(E_ABORT.into()) } };
        unsafe {
            match what {
                Ask::Invoke => with(el, UIA_InvokePatternId, |p: IUIAutomationInvokePattern| { go()?; p.Invoke() }),
                Ask::Toggle => with(el, UIA_TogglePatternId, |p: IUIAutomationTogglePattern| { go()?; p.Toggle() }),
                Ask::Select => with(el, UIA_SelectionItemPatternId, |p: IUIAutomationSelectionItemPattern| { go()?; p.Select() }),
                Ask::Expand => with(el, UIA_ExpandCollapsePatternId, |p: IUIAutomationExpandCollapsePattern| {
                    let open = p.CurrentExpandCollapseState()? == ExpandCollapseState_Expanded;
                    go()?;
                    if open { p.Collapse() } else { p.Expand() }
                }),
                Ask::Default => with(el, UIA_LegacyIAccessiblePatternId, |p: IUIAutomationLegacyIAccessiblePattern| { go()?; p.DoDefaultAction() }),
                Ask::Set(t) => with(el, UIA_ValuePatternId, |p: IUIAutomationValuePattern| { go()?; p.SetValue(&BSTR::from(t)) }),
                Ask::Show => with(el, UIA_ScrollItemPatternId, |p: IUIAutomationScrollItemPattern| { go()?; p.ScrollIntoView() }),
                Ask::Pages { across, back, n } => with(el, UIA_ScrollPatternId, |p: IUIAutomationScrollPattern| {
                    let step = if *back { ScrollAmount_LargeDecrement } else { ScrollAmount_LargeIncrement };
                    let (x, y) = if *across { (step, ScrollAmount_NoAmount) } else { (ScrollAmount_NoAmount, step) };
                    (0..*n).take_while(|_| go_on()).try_for_each(|_| p.Scroll(x, y))
                }),
            }
        }
    }
}

/// How far an area is scrolled, to the side and down.
pub fn scrolled(el: &El) -> Option<[f64; 2]> {
    unsafe {
        let p: IUIAutomationScrollPattern = el.GetCurrentPatternAs(UIA_ScrollPatternId).ok()?;
        Some([p.CurrentHorizontalScrollPercent().ok()?, p.CurrentVerticalScrollPercent().ok()?])
    }
}

pub fn is_chosen(el: &El) -> Option<bool> {
    unsafe { el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).ok()?.CurrentIsSelected().ok().map(|s| s.as_bool()) }
}
