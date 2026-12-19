// A page's alert(), confirm() and prompt() in the Browser panel and the HTML file preview.
//
// wry's web view delegate has no JavaScript dialog methods, so WebKit drops these calls: alert does nothing, confirm
// gives false, prompt gives null. page_dialogs adds the three WKUIDelegate methods to the delegate's class at runtime
// (and sets the delegate again, as WebKit looks up a delegate's methods only when it is set);
// each shows a modal NSAlert naming the page's origin (for a preview proxy: the dev server it shows), so confirm and
// prompt stay synchronous for the page. After 3 dialogs from web pages (all origins together, so a page cannot nest
// frames of many origins to get more) the alert offers to block the rest from that page's origin, which then answer at once
// as cancelled; once three origins are blocked, every web page is. The page's text is shown as plain text and capped.
//
// A page that asks for the camera or the microphone (getUserMedia) gets one question per kind, naming the page's
// origin (the dev server it shows), and the answer is kept while the app runs. wry answers these itself, granting
// everything, so its method is replaced (not added); the app's own page keeps wry's answer (dictation).

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

/// Dialogs shown per key (see key()), and the origins whose dialogs the user blocked.
static SEEN: LazyLock<Mutex<(HashMap<String, u32>, HashSet<String>)>> = LazyLock::new(Default::default);
const OFFER_BLOCK_AFTER: u32 = 3;
/// Blocked web page origins after which every web page is blocked (a page with frames of many origins).
const BLOCK_ALL_AFTER: usize = 3;

/// The count a dialog of `origin` goes under: every web page shares one, the app's own page has its own.
fn key(origin: &str) -> &str {
    if origin.starts_with("tauri://") { origin } else { "pages" }
}

/// Whether the next dialog of `origin` shows: None when blocked, else whether it offers to block the rest.
fn gate(origin: &str) -> Option<bool> {
    let mut m = SEEN.lock().ok()?;
    let pages = m.1.iter().filter(|o| key(o) != *o).count();
    if m.1.contains(origin) || (key(origin) != origin && pages >= BLOCK_ALL_AFTER) { return None }
    let n = m.0.entry(key(origin).to_string()).or_default();
    *n += 1;
    Some(*n > OFFER_BLOCK_AFTER)
}

/// A frame's origin as (the key its dialogs count under: the real origin, the name the alert shows). Only a preview
/// proxy's own origin (http on 127.0.0.1 or localhost, at a proxy's port) is shown as the dev server it shows.
fn named(scheme: &str, host: &str, port: Option<u16>) -> (String, String) {
    let real = format!("{scheme}://{host}{}", port.map(|p| format!(":{p}")).unwrap_or_default());
    let proxy = scheme == "http" && (host == "127.0.0.1" || host == "localhost");
    let shown = port.filter(|_| proxy).and_then(crate::preview::shown_at).unwrap_or_else(|| real.clone());
    (real, shown)
}

/// WKPermissionDecision: grant, deny; the app's own page gets what wry gave it before (grant).
const GRANT: isize = 1;
const AS_BEFORE: isize = GRANT;
const DENY: isize = 2;
/// The user's answer per (page origin, WKMediaCaptureType) while the app runs.
static MEDIA: LazyLock<Mutex<HashMap<(String, isize), bool>>> = LazyLock::new(Default::default);

/// The question for a WKMediaCaptureType (0 camera, 1 microphone, 2 both).
fn media_text(kind: isize) -> Option<&'static str> {
    match kind {
        0 => Some("{origin} wants to use your camera."),
        1 => Some("{origin} wants to use your microphone."),
        2 => Some("{origin} wants to use your camera and microphone."),
        _ => None,
    }
}

/// The decision for a page's camera or microphone request: the app's own page as before, a kept answer, or the user's
/// answer to `ask` (then kept).
fn media_decision(origin: &str, kind: isize, ask: impl FnOnce() -> bool) -> isize {
    if origin.starts_with("tauri://") || (cfg!(debug_assertions) && origin == "http://localhost:5173") { return AS_BEFORE }
    if media_text(kind).is_none() { return DENY }
    let k = (origin.to_string(), kind);
    if let Some(yes) = MEDIA.lock().ok().and_then(|m| m.get(&k).copied()) { return if yes { GRANT } else { DENY } }
    let yes = ask();
    if let Ok(mut m) = MEDIA.lock() { m.insert(k, yes); }
    if yes { GRANT } else { DENY }
}

fn block(origin: &str) {
    if let Ok(mut m) = SEEN.lock() { m.1.insert(origin.to_string()); }
}

/// Turn the dialogs on for this app's web views (one delegate class serves every window); once is enough.
#[tauri::command]
pub fn page_dialogs(webview: tauri::Webview) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    webview.with_webview(|pw| unsafe { mac::install(pw.inner().cast()) }).map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "macos"))]
    let _ = webview;
    Ok(())
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{block, gate, media_decision, media_text, named};
    use block2::Block;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::{msg_send, sel, MainThreadMarker};
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSControlStateValueOn, NSTextField};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    pub(super) const ALERT: &str = "webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:";
    pub(super) const CONFIRM: &str = "webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:";
    pub(super) const PROMPT: &str = "webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:";

    /// Add the three methods to the class of the web view's UI delegate (a method it already has stays), then set the
    /// delegate again: WebKit checks which methods a delegate has only when it is set, so added ones are otherwise unused.
    pub(super) unsafe fn install(view: *mut AnyObject) {
        let Some(view) = (unsafe { view.as_ref() }) else { return };
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![view, UIDelegate] };
        if let Some(d) = delegate {
            unsafe { add(d.class()) };
            let _: () = unsafe { msg_send![view, setUIDelegate: &*d] };
        }
    }

    /// The methods on `cls`, with their Objective-C types (v: void, @: object, :: selector, @?: block).
    pub(super) unsafe fn add(cls: &AnyClass) {
        type A = unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSString, &AnyObject, &Block<dyn Fn()>);
        type C = unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSString, &AnyObject, &Block<dyn Fn(Bool)>);
        type P = unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSString, *const NSString, &AnyObject, &Block<dyn Fn(*const NSString)>);
        type M = unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &AnyObject, &AnyObject, isize, &Block<dyn Fn(isize)>);
        // wry's own answer grants every page: ours replaces it
        let m: M = media;
        unsafe { objc2::ffi::class_replaceMethod((cls as *const AnyClass).cast_mut(), sel!(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:),
                                                 std::mem::transmute::<M, Imp>(m), c"v@:@@@q@?".as_ptr()) };
        let ms: [(Sel, Imp, &std::ffi::CStr); 3] = unsafe { [
            (sel!(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:), std::mem::transmute::<A, Imp>(alert), c"v@:@@@@?"),
            (sel!(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:), std::mem::transmute::<C, Imp>(confirm), c"v@:@@@@?"),
            (sel!(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:), std::mem::transmute::<P, Imp>(prompt), c"v@:@@@@@?"),
        ] };
        for (s, imp, types) in ms {
            if !cls.responds_to(s) {
                unsafe { objc2::ffi::class_addMethod((cls as *const AnyClass).cast_mut(), s, imp, types.as_ptr()) };
            }
        }
    }

    /// The origin of the frame that asked: (its real origin, the name the user knows it by; see named()).
    fn origin(frame: &AnyObject) -> (String, String) {
        let o: Option<Retained<AnyObject>> = unsafe { msg_send![frame, securityOrigin] };
        let Some(o) = o else { return ("?".into(), "this page".into()) };
        let (scheme, host): (Retained<NSString>, Retained<NSString>) = unsafe { (msg_send![&*o, protocol], msg_send![&*o, host]) };
        let port: isize = unsafe { msg_send![&*o, port] };
        named(&scheme.to_string(), &host.to_string(), u16::try_from(port).ok().filter(|p| *p != 0))
    }

    fn text(s: &str) -> Retained<NSString> {
        NSString::from_str(&s.chars().take(2000).collect::<String>())
    }

    /// A modal alert for the page's dialog; Some(the text field's value or "") on OK, None on Cancel or when blocked.
    fn show(frame: &AnyObject, message: &NSString, buttons: bool, field: Option<String>) -> Option<String> {
        let mtm = MainThreadMarker::new()?;
        let (key, from) = origin(frame);
        let offer = gate(&key)?;
        let a = NSAlert::new(mtm);
        a.setMessageText(&text(&"The page at {origin} says:".replace("{origin}", &from)));
        a.setInformativeText(&text(&message.to_string()));
        a.addButtonWithTitle(&NSString::from_str("OK"));
        if buttons { a.addButtonWithTitle(&NSString::from_str("Cancel")); }
        let input = field.map(|v| {
            let f = NSTextField::textFieldWithString(&text(&v), mtm);
            f.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 24.0)));
            a.setAccessoryView(Some(&f));
            f
        });
        if offer {
            a.setShowsSuppressionButton(true);
            if let Some(b) = a.suppressionButton() { b.setTitle(&NSString::from_str("Block more dialogs from this page")) }
        }
        if let Some(f) = &input { a.window().setInitialFirstResponder(Some(f)) }
        let ok = a.runModal() == NSAlertFirstButtonReturn;
        if offer && a.suppressionButton().is_some_and(|b| b.state() == NSControlStateValueOn) { block(&key) }
        ok.then(|| input.map(|f| f.stringValue().to_string()).unwrap_or_default())
    }

    /// A page asks for the camera or the microphone (macOS 12 and later): Allow or Don't Allow, naming the page.
    unsafe extern "C-unwind" fn media(_: &AnyObject, _: Sel, _: &AnyObject, _: &AnyObject, frame: &AnyObject, kind: isize, done: &Block<dyn Fn(isize)>) {
        let (key, from) = origin(frame);
        let d = media_decision(&key, kind, || {
            let (Some(mtm), Some(asks)) = (MainThreadMarker::new(), media_text(kind)) else { return false };
            let a = NSAlert::new(mtm);
            a.setMessageText(&text(&asks.replace("{origin}", &from)));
            a.setInformativeText(&text("Your answer holds for this page until the app quits."));
            a.addButtonWithTitle(&NSString::from_str("Allow"));
            a.addButtonWithTitle(&NSString::from_str("Don't Allow"));
            a.runModal() == NSAlertFirstButtonReturn
        });
        done.call((d,))
    }

    unsafe extern "C-unwind" fn alert(_: &AnyObject, _: Sel, _: &AnyObject, msg: &NSString, frame: &AnyObject, done: &Block<dyn Fn()>) {
        let _ = show(frame, msg, false, None);
        done.call(())
    }

    unsafe extern "C-unwind" fn confirm(_: &AnyObject, _: Sel, _: &AnyObject, msg: &NSString, frame: &AnyObject, done: &Block<dyn Fn(Bool)>) {
        done.call((Bool::new(show(frame, msg, true, None).is_some()),))
    }

    unsafe extern "C-unwind" fn prompt(_: &AnyObject, _: Sel, _: &AnyObject, msg: &NSString, default: *const NSString, frame: &AnyObject,
                                       done: &Block<dyn Fn(*const NSString)>) {
        let d = unsafe { default.as_ref() }.map(|s| s.to_string()).unwrap_or_default();
        match show(frame, msg, true, Some(d)) {
            Some(v) => { let s = NSString::from_str(&v); done.call((&*s as *const NSString,)) }
            None => done.call((std::ptr::null(),)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_asking_for_camera_or_microphone_gets_one_question_per_kind_and_the_apps_own_page_is_left_as_it_was() {
        assert_eq!(media_decision("tauri://localhost", 1, || panic!("the app's own page is not asked about")), AS_BEFORE);
        let mut asked = Vec::new();
        let page = "http://127.0.0.1:4100";
        assert_eq!(media_decision(page, 0, || { asked.push("camera"); true }), GRANT);
        assert_eq!(media_decision(page, 0, || panic!("asked twice")), GRANT, "the answer is kept while the app runs");
        assert_eq!(media_decision(page, 1, || { asked.push("mic"); false }), DENY, "the microphone is its own question");
        assert_eq!(media_decision(page, 1, || panic!("asked twice")), DENY);
        assert_eq!(media_decision("http://127.0.0.1:4200", 0, || { asked.push("other"); false }), DENY, "another page asks again");
        assert_eq!(media_decision(page, 7, || panic!("an unknown kind is never asked")), DENY);
        assert_eq!(asked, ["camera", "mic", "other"]);
        assert!(media_text(2).unwrap().contains("camera and microphone"));
    }

    #[test]
    fn after_three_dialogs_a_page_is_offered_a_block_that_stops_only_that_page() {
        let o = "http://localhost:4100";
        let other = "https://other.test";
        assert_eq!([gate(o), gate(other), gate(o), gate(other)], [Some(false), Some(false), Some(false), Some(true)]);
        block(o);
        assert_eq!(gate(o), None, "blocked: that page is answered as cancelled, nothing shown");
        assert_eq!(gate(other), Some(true), "another page still shows its dialogs (and is offered the block)");
        assert_eq!(gate("tauri://localhost"), Some(false), "the app's own page is not blocked");
        // a page that nests frames of many origins: once three are blocked, every web page is
        block("https://a.test");
        assert_eq!(gate(other), Some(true));
        block("https://b.test");
        assert_eq!([gate(other), gate("https://new.test")], [None, None], "three pages blocked: every page");
        block("tauri://localhost");
        assert_eq!(gate("tauri://localhost"), None, "the app's own page only by its own block");
    }

    #[test]
    fn every_page_origin_counts_under_one_key_so_nested_frames_cannot_each_get_their_own_three() {
        let pages = ["https://a.test", "https://b.test", "http://127.0.0.1:4100", "null"];
        assert!(pages.iter().all(|o| key(o) == key(pages[0])), "every page shares one count");
        assert_ne!(key("tauri://localhost"), key(pages[0]), "the app's own page counts on its own");
    }

    #[test]
    fn only_a_preview_proxys_own_origin_is_named_after_its_dev_server() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let url = crate::preview::preview_proxy(format!("http://localhost:{port}/")).unwrap();
        let me: u16 = url.trim_start_matches("http://127.0.0.1:").split(['/', '?']).next().unwrap().parse().unwrap();
        let dev = format!("http://localhost:{port}");
        assert_eq!(named("http", "127.0.0.1", Some(me)), (format!("http://127.0.0.1:{me}"), dev.clone()));
        assert_eq!(named("http", "localhost", Some(me)).1, dev);
        for (s, h) in [("https", "127.0.0.1"), ("http", "evil.test"), ("https", "evil.test")] {
            assert_eq!(named(s, h, Some(me)), (format!("{s}://{h}:{me}"), format!("{s}://{h}:{me}")), "{s}://{h} shows as itself");
        }
        assert_eq!(named("tauri", "localhost", None).1, "tauri://localhost");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_delegate_class_responds_to_the_three_dialog_selectors_after_setup() {
        use objc2::runtime::{AnyClass, ClassBuilder, NSObject, Sel};
        use objc2::ClassType;
        let name = std::ffi::CString::new(format!("PractorumTestUIDelegate{}", std::process::id())).unwrap();
        let cls: &AnyClass = ClassBuilder::new(&name, NSObject::class()).unwrap().register();
        let sels = [mac::ALERT, mac::CONFIRM, mac::PROMPT].map(|s| Sel::register(&std::ffi::CString::new(s).unwrap()));
        assert!(sels.iter().all(|s| !cls.responds_to(*s)));
        unsafe { mac::add(cls) };
        unsafe { mac::add(cls) };  // twice: the methods it has stay
        assert!(sels.iter().all(|s| cls.responds_to(*s)));
        let m = cls.instance_method(sels[2]).unwrap();
        assert_eq!(m.arguments_count(), 7, "self, _cmd, web view, prompt, default text, frame, handler");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn setup_sets_the_web_views_delegate_again_so_webkit_sees_the_added_methods() {
        use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObject, Sel};
        use objc2::{sel, ClassType};
        use std::sync::atomic::{AtomicPtr, Ordering};
        static DELEGATE: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());
        static SET_AGAIN: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());
        extern "C-unwind" fn get(_: &AnyObject, _: Sel) -> *mut AnyObject { DELEGATE.load(Ordering::SeqCst) }
        extern "C-unwind" fn set(_: &AnyObject, _: Sel, d: *mut AnyObject) { SET_AGAIN.store(d, Ordering::SeqCst) }
        let pid = std::process::id();
        let dname = std::ffi::CString::new(format!("PractorumTestDelegate{pid}")).unwrap();
        let dcls: &AnyClass = ClassBuilder::new(&dname, NSObject::class()).unwrap().register();
        let vname = std::ffi::CString::new(format!("PractorumTestWebView{pid}")).unwrap();
        let mut b = ClassBuilder::new(&vname, NSObject::class()).unwrap();
        unsafe {
            b.add_method(sel!(UIDelegate), get as extern "C-unwind" fn(_, _) -> _);
            b.add_method(sel!(setUIDelegate:), set as extern "C-unwind" fn(_, _, _));
        }
        let vcls = b.register();
        let d: *mut AnyObject = unsafe { objc2::msg_send![dcls, new] };
        let v: *mut AnyObject = unsafe { objc2::msg_send![vcls, new] };
        DELEGATE.store(d, Ordering::SeqCst);
        unsafe { mac::install(v) };
        assert!(dcls.responds_to(Sel::register(&std::ffi::CString::new(mac::ALERT).unwrap())));
        assert_eq!(SET_AGAIN.load(Ordering::SeqCst), d, "the same delegate is set again after the methods are added");
    }
}
