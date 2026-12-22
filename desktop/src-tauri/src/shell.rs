// The app's windows and Dock: the unread count on the Dock icon, the page zoom, a click on a
// notification, the menu's actions, and the quit guard.
//
// Quit guard: ⌘Q (the app menu's Quit is ours, see menu.rs, since the built-in one ends the process
// without asking) and closing the last window ask first while a run or a chat turn works, or while a loop or goal
// waits for its next turn (it stops with the app unless loops run while the app is closed, see background.rs).
// The UI gets `quit-requested` with `{runs, chats, loops, tasks}` and answers with `quit_app`. Engines are separate
// processes in their own process group; the app never signals them on exit, so runs and chat turns
// go on without the app and the next start shows where they are.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter as _, Manager as _, Runtime, WebviewWindow};

use super::tray::Click;
use super::{all_runs, chat_state, chats_root, projects, read_pid, engine_alive, state_dir, valid_chat_id, valid_space};

/// The badge for an unread count: none at 0.
fn badge(count: u32) -> Option<i64> {
    (count > 0).then_some(i64::from(count))
}

#[tauri::command]
pub fn set_badge(window: tauri::Window, count: u32) -> Result<(), String> {
    super::tray::UNREAD.store(count, Ordering::Relaxed);   // the menu-bar item shows it too
    window.set_badge_count(badge(count)).map_err(|e| e.to_string())
}

/// A zoom factor kept between 50% and 200%.
fn zoom_level(scale: f64) -> f64 {
    if scale.is_finite() { scale.clamp(0.5, 2.0) } else { 1.0 }
}

/// The window's title, for the Window menu and Mission Control: what it shows (project and run, a chat, a page).
fn window_title(title: &str) -> String {
    let t: String = title.chars().filter(|c| !c.is_control()).take(120).collect();
    if t.trim().is_empty() { "practorum".into() } else { format!("{} — practorum", t.trim()) }
}

/// The page has drawn: a window starts hidden (tauri.conf.json, `open_window`), so its empty frame never shows first.
#[tauri::command]
pub fn window_ready(window: tauri::Window) -> Result<(), String> {
    window.show().map_err(|e| e.to_string())
}

/// Shows `w` after a few seconds if its page never said it was ready (a page that failed to load still gets a window).
pub fn show_soon<R: Runtime>(w: WebviewWindow<R>) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(4));
        if !w.is_visible().unwrap_or(true) {
            let _ = w.show();
        }
    });
}

#[tauri::command]
pub fn set_window_title(window: tauri::Window, title: String) -> Result<(), String> {
    window.set_title(&window_title(&title)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_zoom(webview: tauri::Webview, scale: f64) -> Result<(), String> {
    webview.set_zoom(zoom_level(scale)).map_err(|e| e.to_string())
}

/// What a notification opens, from the `extra` the UI gave it, checked: the Inbox, a run folder, a chat id, a pull
/// request (its repo folder and number: the Reviews page) or an automation (its dashboard).
pub(crate) fn notification_target(extra: &HashMap<String, Value>) -> Option<Value> {
    let get = |k: &str| extra.get(k).and_then(Value::as_str);
    if get("inbox") == Some("1") {   // a summary of a burst of notifications
        return Some(json!({ "inbox": true }));
    }
    if let Some(sp) = get("space").filter(|s| valid_space(s)) {
        return Some(json!({ "space": sp }));
    }
    if let Some(c) = get("chat").filter(|c| valid_chat_id(c)) {
        return Some(json!({ "chat": c }));
    }
    if let (Some(repo), Some(n)) = (get("repo"), extra.get("pr").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())).filter(|n| (1..=99_999_999).contains(n))) {
        return (Path::new(repo).is_absolute() && Path::new(repo).join(".git").exists()).then(|| json!({ "repo": repo, "pr": n }));
    }
    let name = get("automation")?;   // the engine's name rule (practorum/automations.py _NAME)
    let ok = (1..=63).contains(&name.len()) && name.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    ok.then(|| json!({ "automation": name }))
}

pub(crate) const DRAFT_CAP: usize = 1000;

/// Text a page can not hide in a draft: control characters but a new line and a tab, and the invisible format ones
/// (zero-width, bidi overrides, tag characters, the soft hyphen, the byte order mark).
fn shown_in_draft(c: char) -> bool {
    !(c.is_control() && c != '\n' && c != '\t')
        && !matches!(c, '\u{AD}' | '\u{61C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}')
}

/// A `practorum://` link, which any web page can open. `open?target=run:<space>` or `open?target=chat:<id>` opens that
/// run or chat: checked like a notification's target, and only if it is there (a run of a known project, a chat on
/// this Mac). `new?draft=<text>` puts the text in a new chat's box. A link never sends or starts anything.
fn deep_link(link: &str, state: &Path, chats: &Path) -> Option<Value> {
    let u = url::Url::parse(link).ok().filter(|u| u.scheme() == "practorum")?;
    let arg = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    match u.host_str()? {
        "open" => {
            let target = arg("target")?;
            let (kind, v) = target.split_once(':')?;
            let key = match kind { "run" => "space", "chat" => "chat", _ => return None };
            let t = notification_target(&HashMap::from([(key.to_string(), json!(v))]))?;
            let there = match t["chat"].as_str() {
                Some(c) => chats.join(c).join("meta.json").is_file(),
                None => {
                    let sp = Path::new(v);
                    sp.components().all(|c| matches!(c, std::path::Component::RootDir | std::path::Component::Normal(_))) && sp.is_dir()
                        && projects::load_or_empty(state).iter().any(|p| p["repo"].as_str().map(Path::new) == sp.parent().and_then(Path::parent))
                }
            };
            there.then(|| json!({ "open": t }))
        }
        "new" => {
            let draft: String = arg("draft")?.chars().filter(|&c| shown_in_draft(c)).take(DRAFT_CAP).collect();
            (!draft.trim().is_empty()).then(|| json!({ "draft": draft }))
        }
        _ => None,
    }
}

/// At most one link every 2 s: any web page can open them, and each draft link makes a chat.
fn link_allowed(last: &mut Option<std::time::Instant>, now: std::time::Instant) -> bool {
    let ok = last.is_none_or(|t| now.duration_since(t) >= std::time::Duration::from_secs(2));
    if ok { *last = Some(now) }
    ok
}

static LAST_LINK: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// The last link opened, until the UI takes it: at a cold start it comes before the page listens.
static LINK: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);

#[tauri::command]
pub fn take_deep_link() -> Option<Value> {
    LINK.lock().ok()?.take()
}

/// The window an action from a menu, the menu-bar item or a notification is for: the focused one, else the first.
fn primary<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    let ws = app.webview_windows();
    ws.values().find(|w| w.is_focused().unwrap_or(false)).or_else(|| ws.get("main")).or_else(|| ws.values().next()).cloned()
}

/// Brings that window up and returns its label (events go to it alone, not to every window).
fn front<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
    let w = primary(app)?;
    let _ = (w.unminimize(), w.show(), w.set_focus());
    Some(w.label().to_string())
}

/// A click on a notification brings the window up and tells the UI what to open (`notification-open`).
/// The handler must exist before the first notification: only then does the plugin report clicks.
pub fn setup<R: Runtime>(app: &tauri::App<R>) -> tauri::Result<()> {
    use tauri_plugin_notification::NotificationExt as _;
    let handle = app.handle().clone();
    let _ = app.notification().on_action(move |p| {
        if p.action_id() != "tap" {
            return;
        }
        if let Some(target) = p.notification().and_then(|n| notification_target(n.extra()))
            && let Some(label) = front(&handle)
        {
            let _ = handle.emit_to(label.as_str(), "notification-open", target);
        }
    });
    Ok(())
}

static QUIT_OK: AtomicBool = AtomicBool::new(false);

/// Runs whose engine works (running, or paused and waiting) and chats with a turn in flight.
pub(crate) fn work_in_flight(state: &Path, chats: &Path) -> (usize, usize) {
    let mut repos = HashSet::new();
    let runs = projects::load_or_empty(state).iter()
        .filter_map(|p| p["repo"].as_str().map(String::from))
        .filter(|r| repos.insert(r.clone()))
        .flat_map(|r| all_runs(&r))   // every live engine counts, whoever made its run folder
        .filter(|r| matches!(r.status.as_str(), "running" | "paused" | "merge_waiting"))
        .count();
    let chats = fs::read_dir(chats).into_iter().flatten().flatten()
        .filter(|e| read_pid(&e.path().join("chat.pid")).is_some_and(engine_alive) && chat_state(&e.path()).1)
        .count();
    (runs, chats)
}

/// Chats whose loop or goal is not paused: their next turn is sent only while the app (or its launch agent) runs.
pub(crate) fn loops_waiting(chats: &Path) -> usize {
    super::loops::list_in(chats).iter().filter(|l| l["paused"].as_bool() != Some(true)).count()
}

/// What the user should know before the app quits: runs and chat turns at work, the loops that would not fire again until the app
/// opens, and the tasks in the user's apps, which end with it.
fn quit_work() -> (usize, usize, usize, usize) {
    let (runs, chats) = work_in_flight(&state_dir(), &chats_root());
    (runs, chats, if super::background::background_loops() { 0 } else { loops_waiting(&chats_root()) }, super::desk::tasks_open())
}

/// The runs, chat turns and tasks in apps at work now: what installing an update stops.
#[tauri::command(async)]
pub fn running_work() -> Value {
    let (runs, chats) = work_in_flight(&state_dir(), &chats_root());
    json!({ "runs": runs, "chats": chats, "tasks": super::desk::tasks_open() })
}

/// What the quit guard asks the UI, or None to quit at once.
fn quit_prompt(work: (usize, usize, usize, usize), confirmed: bool) -> Option<Value> {
    (!confirmed && work != (0, 0, 0, 0)).then(|| json!({ "runs": work.0, "chats": work.1, "loops": work.2, "tasks": work.3 }))
}

/// What an exit request (`app.exit`, see `on_run`) asks the UI, or None to let it go. An update's restart passes,
/// and so does the close of the last window (code None): it was asked already and there is no window left to ask in.
fn exit_prompt(code: Option<i32>, work: (usize, usize, usize, usize), confirmed: bool) -> Option<Value> {
    code.filter(|&c| c != tauri::RESTART_EXIT_CODE).and_then(|_| quit_prompt(work, confirmed))
}

/// True to go on; otherwise the UI was asked.
fn ask<R: Runtime>(app: &AppHandle<R>, prompt: Option<Value>) -> bool {
    let Some(ask) = prompt else { return true };
    if let Some(label) = front(app) {
        let _ = app.emit_to(label.as_str(), "quit-requested", ask);
    }
    false
}

/// True to quit now; otherwise the UI was asked.
fn may_quit<R: Runtime>(app: &AppHandle<R>) -> bool {
    ask(app, quit_prompt(quit_work(), QUIT_OK.load(Ordering::SeqCst)))
}

const TERMINATE_CANCEL: usize = 0;   // NSTerminateCancel
const TERMINATE_NOW: usize = 1;      // NSTerminateNow

/// macOS asks before it quits the app from outside (the Dock's Quit, logout). At logout, restart or shutdown the
/// session never waits on the app: it quits at once and runs go on. Otherwise `quit` asks the quit guard (and
/// quits through `app.exit` when nothing works), and macOS is told not to quit by itself.
fn terminate_reply(session_ends: bool, quit: impl FnOnce()) -> usize {
    if session_ends { return TERMINATE_NOW }
    quit();
    TERMINATE_CANCEL
}

/// The Dock's Quit and logout reach the app as `applicationShouldTerminate:`, which tao's app delegate does not
/// answer (so the app would end without asking): the method is added to that delegate's class.
#[cfg(target_os = "macos")]
mod dock_quit {
    use std::sync::OnceLock;

    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};
    use tauri::{AppHandle, Wry};

    static APP: OnceLock<AppHandle<Wry>> = OnceLock::new();

    /// The current Apple event carries a quit reason (kAEQuitReason, 'why?') only at logout, restart or shutdown.
    unsafe fn session_ends() -> bool {
        let Some(cls) = AnyClass::get(c"NSAppleEventManager") else { return false };
        let mgr: *mut AnyObject = msg_send![cls, sharedAppleEventManager];
        if mgr.is_null() { return false }
        let ev: *mut AnyObject = msg_send![mgr, currentAppleEvent];
        if ev.is_null() { return false }
        let why: *mut AnyObject = msg_send![ev, attributeDescriptorForKeyword: 0x7768_793f_u32];
        !why.is_null()
    }

    extern "C-unwind" fn should_terminate(_this: *mut AnyObject, _cmd: Sel, _sender: *mut AnyObject) -> usize {
        let Some(app) = APP.get() else { return super::TERMINATE_NOW };
        super::terminate_reply(unsafe { session_ends() }, || if super::may_quit(app) { app.exit(0) })
    }

    pub fn install(app: &AppHandle<Wry>) {
        if APP.set(app.clone()).is_err() { return }
        unsafe {
            let Some(ns_app) = AnyClass::get(c"NSApplication") else { return };
            let ns_app: *mut AnyObject = msg_send![ns_app, sharedApplication];
            let delegate: *mut AnyObject = msg_send![ns_app, delegate];
            if delegate.is_null() { return }
            let cls = (*delegate).class() as *const AnyClass as *mut AnyClass;
            let imp: Imp = std::mem::transmute(should_terminate as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize);
            // NSApplicationTerminateReply applicationShouldTerminate:(NSApplication *)sender; a method tao adds later wins
            objc2::ffi::class_addMethod(cls, sel!(applicationShouldTerminate:), imp, c"Q@:@".as_ptr());
        }
    }
}

/// The app's run loop events: an exit request while work runs is held (the UI asks), the Dock's Quit is hooked
/// once the app is up, terminals close on the way out, and a `practorum://` link is checked and handed to the UI.
pub fn on_run(app: &AppHandle, e: tauri::RunEvent) {
    match e {
        tauri::RunEvent::Ready => {
            #[cfg(target_os = "macos")]
            dock_quit::install(app);
        }
        tauri::RunEvent::ExitRequested { code, api, .. } => {
            let prompt = exit_prompt(code, quit_work(), QUIT_OK.load(Ordering::SeqCst));
            if !ask(app, prompt) { api.prevent_exit() } else { save_frame(app) }
        }
        tauri::RunEvent::Exit => {
            super::desk::quit();
            super::pty::close_all();
        }
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Opened { urls } => open_links(app, &urls),
        _ => {}
    }
}

/// `practorum://` links from the system: a sign-in answer goes to account.rs, the others are checked and handed to the UI.
fn open_links(app: &AppHandle, urls: &[url::Url]) {
    for u in urls {
        if super::account::is_auth_link(u.as_str()) {
            super::account::on_auth_link(app, u.as_str());
            front(app);
            continue;
        }
        let Some(link) = deep_link(u.as_str(), &state_dir(), &chats_root()) else { continue };
        if LAST_LINK.lock().is_ok_and(|mut t| link_allowed(&mut t, std::time::Instant::now())) {
            if let Ok(mut l) = LINK.lock() { *l = Some(link) }
            if let Some(label) = front(app) {
                let _ = app.emit_to(label.as_str(), "deep-link", ());
            }
        }
    }
}

/// Linux and Windows: links come through the deep-link plugin (a second launch hands its link over, single-instance),
/// and one that started the app is in its arguments. The installer registers the scheme.
#[cfg(not(target_os = "macos"))]
pub fn listen_links(app: &tauri::App) {
    use tauri_plugin_deep_link::DeepLinkExt as _;
    let handle = app.handle().clone();
    app.deep_link().on_open_url(move |e| open_links(&handle, &e.urls()));
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        open_links(app.handle(), &urls);
    }
}

/// A second launch on Linux or Windows brings this app's window up instead.
#[cfg(not(target_os = "macos"))]
pub fn front_window(app: &AppHandle) {
    front(app);
}

#[tauri::command]
pub fn quit_app<R: Runtime>(app: AppHandle<R>) {
    QUIT_OK.store(true, Ordering::SeqCst);
    app.exit(0);
}

/// The notification about a stop: title and text. `say`: also when it went well.
fn stop_note(r: &Result<usize, String>, say: bool) -> Option<(&'static str, &str)> {
    match r {
        Ok(_) => say.then_some(("Stopped: no agent works in your apps", "")),
        Err(e) => Some(("Stopped, but something went wrong", e)),
    }
}

/// The user's Stop from outside the windows, for one chat's agent or all (None). On its own thread: it waits for the chats'
/// files. `say`: tell also when it went well.
pub(crate) fn stop_agents<R: Runtime>(app: &AppHandle<R>, chat: Option<String>, say: bool) {
    use tauri_plugin_notification::NotificationExt as _;
    let app = app.clone();
    std::thread::spawn(move || {
        let tasks = if chat.is_none() { super::tray::stopped_tasks(&super::desk::desk_status(), None) } else { vec![] };
        let r = super::computer::stop_computer(chat);
        if r.is_ok() { tell_stopped(&app, tasks) }
        if let Some((title, body)) = stop_note(&r, say) {
            let _ = app.notification().builder().title(title).body(body).show();
        }
        if let Err(e) = r {
            let _ = app.emit("stop-failed", e);   // notifications may be off
        }
    });
}

/// The windows offer to pause the automations whose app tasks a Stop ended: the Stop ends a task, not its automation.
fn tell_stopped<R: Runtime>(app: &AppHandle<R>, tasks: Vec<String>) {
    if !tasks.is_empty() { let _ = app.emit("tasks-stopped", tasks); }
}

/// The app menu's and the menu-bar item's actions. The UI carries out most (`menu` with the id, sent to the
/// front window, which comes up first); a toggle of the menu-bar item does not bring a window up.
pub fn on_menu<R: Runtime>(app: &AppHandle<R>, e: tauri::menu::MenuEvent) {
    match e.id().as_ref() {
        "quit" => if may_quit(app) { app.exit(0) },
        "new-window" => { let _ = super::menu::open_window(app.clone(), None); }
        "tray-open" => { front(app); }
        "pause-automations" => if let Some(w) = primary(app) { let _ = app.emit_to(w.label(), "menu", "pause-automations"); },
        id if id.starts_with("recent:") => if let Some(t) = super::tray::recent_target(id) && let Some(label) = front(app) {
            let _ = app.emit_to(label.as_str(), "notification-open", t);
        },
        id if id.starts_with("agent-") => match super::tray::agent_click(id) {
            Some(Click::Open(t)) => if let Some(label) = front(app) { let _ = app.emit_to(label.as_str(), "notification-open", t); },
            Some(Click::OpenJob(job)) => if let Some(t) = super::tray::job_target(&super::desk::desk_status(), &job) && let Some(label) = front(app) {
                let _ = app.emit_to(label.as_str(), "notification-open", t);
            },
            Some(Click::Stop(chat)) => stop_agents(app, chat, false),
            Some(Click::StopJob(job)) => {
                let tasks = super::tray::stopped_tasks(&super::desk::desk_status(), Some(&job));
                if super::desk::stop_job(&job) { tell_stopped(app, tasks) }
            }
            _ => {}
        },
        id => if let Some(label) = front(app) { let _ = app.emit_to(label.as_str(), "menu", id); },
    }
}

/// The main window's place and size (logical x, y, width, height), kept when it closes or the app quits.
/// window-2: frames saved before the window opened fitted to the screen are not read, so every install starts fitted once.
fn frame_file() -> std::path::PathBuf {
    state_dir().join("window-2.json")
}

/// The first start's size: most of the screen, so every page shows without scrolling, but not wider than a page needs.
fn fitted(screen: (f64, f64)) -> (f64, f64) {
    ((screen.0 * 0.9).min(1600.0).max(720.0), (screen.1 * 0.9).min(1000.0).max(520.0))
}

fn save_frame<R: Runtime>(app: &AppHandle<R>) {
    let Some(w) = app.get_webview_window("main") else { return };
    if w.is_minimized().unwrap_or(true) || w.is_fullscreen().unwrap_or(true) { return }   // the last normal frame stays
    let (Ok(p), Ok(s), Ok(k)) = (w.outer_position(), w.inner_size(), w.scale_factor()) else { return };
    let (p, s) = (p.to_logical::<f64>(k), s.to_logical::<f64>(k));
    let _ = fs::write(frame_file(), json!([p.x, p.y, s.width, s.height]).to_string());
}

/// Whether a window whose top left is at (x, y) has its title bar on one of the screens (each x, y, width, height).
fn on_screen(x: f64, y: f64, screens: &[[f64; 4]]) -> bool {
    let (tx, ty) = (x + 40.0, y + 10.0);
    screens.iter().any(|s| tx >= s[0] && tx < s[0] + s[2] && ty >= s[1] && ty < s[1] + s[3])
}

/// At start: the main window comes back at its last size, and at its last place while that is still on a screen.
pub fn restore_frame<R: Runtime>(app: &tauri::App<R>) {
    let Some(w) = app.get_webview_window("main") else { return };
    let Some(f) = fs::read_to_string(frame_file()).ok().and_then(|t| serde_json::from_str::<[f64; 4]>(&t).ok()) else {
        if let Ok(Some(m)) = w.current_monitor() {
            let s = m.work_area().size.to_logical::<f64>(m.scale_factor());
            let (width, height) = fitted((s.width, s.height));
            let _ = w.set_size(tauri::LogicalSize::new(width, height));
            let _ = w.center();
        }
        return
    };
    if f[2] >= 100.0 && f[3] >= 100.0 {
        let _ = w.set_size(tauri::LogicalSize::new(f[2], f[3]));
    }
    let screens: Vec<[f64; 4]> = w.available_monitors().unwrap_or_default().iter().map(|m| {
        let (p, s) = (m.position().to_logical::<f64>(m.scale_factor()), m.size().to_logical::<f64>(m.scale_factor()));
        [p.x, p.y, s.width, s.height]
    }).collect();
    if on_screen(f[0], f[1], &screens) {
        let _ = w.set_position(tauri::LogicalPosition::new(f[0], f[1]));
    }
}

/// Closing a window while another stays open just closes it; closing the last one is quitting.
pub fn on_window<R: Runtime>(w: &tauri::Window<R>, e: &tauri::WindowEvent) {
    if matches!(e, tauri::WindowEvent::CloseRequested { .. }) && w.label() == "main" {
        save_frame(w.app_handle());
    }
    match e {
        tauri::WindowEvent::CloseRequested { api, .. } if w.app_handle().webview_windows().len() <= 1 && !may_quit(w.app_handle()) => api.prevent_close(),
        tauri::WindowEvent::Destroyed => { super::watch::forget(w.label()); super::pty::window_closed(w.label()) }
        _ => {}
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt as _;
    use std::path::PathBuf;
    use std::process::Command;

    #[test]
    fn a_stop_says_what_it_did() {
        let note = |r: Result<usize, &str>, say| stop_note(&r.map_err(String::from), say).map(|(t, b)| (t, b.to_string()));
        assert_eq!(note(Ok(1), true), Some(("Stopped: no agent works in your apps", String::new())), "by the keys");
        assert_eq!(note(Ok(0), true), note(Ok(1), true));
        assert_eq!(note(Ok(1), false), None, "the menu shows it itself");
        for say in [true, false] {
            assert_eq!(note(Err("no space left"), say), Some(("Stopped, but something went wrong", "no space left".into())));
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-shell-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_window_comes_back_only_where_a_screen_still_is() {
        let screens = [[0.0, 0.0, 1440.0, 900.0], [1440.0, -200.0, 1920.0, 1080.0]];
        assert!(on_screen(100.0, 50.0, &screens));
        assert!(on_screen(2000.0, -150.0, &screens), "on the second screen");
        assert!(!on_screen(4000.0, 100.0, &screens), "a screen that is gone");
        assert!(!on_screen(-500.0, 100.0, &screens), "its title bar off every screen");
        assert!(!on_screen(100.0, 50.0, &[]));
    }

    #[test]
    fn the_first_window_fills_most_of_the_screen_within_bounds() {
        assert_eq!(fitted((1512.0, 944.0)), (1360.8, 849.6));
        assert_eq!(fitted((2560.0, 1415.0)), (1600.0, 1000.0));
        assert_eq!(fitted((640.0, 400.0)), (720.0, 520.0));
    }

    #[test]
    fn the_badge_shows_a_count_and_clears_at_zero_and_zoom_stays_in_range() {
        assert_eq!(badge(0), None);
        assert_eq!(badge(7), Some(7));
        assert_eq!(badge(u32::MAX), Some(i64::from(u32::MAX)));
        assert_eq!((zoom_level(0.1), zoom_level(1.2), zoom_level(9.0), zoom_level(f64::NAN)), (0.5, 1.2, 2.0, 1.0));
    }

    #[test]
    fn a_notification_opens_only_a_valid_run_or_chat() {
        let extra = |k: &str, v: &str| HashMap::from([(k.to_string(), json!(v))]);
        assert_eq!(notification_target(&extra("space", "/r/.practorum/run-1")), Some(json!({"space": "/r/.practorum/run-1"})));
        assert_eq!(notification_target(&extra("chat", "ab12")), Some(json!({"chat": "ab12"})));
        assert_eq!(notification_target(&extra("space", "/etc/passwd")), None);
        assert_eq!(notification_target(&extra("chat", "../x")), None);
        assert_eq!(notification_target(&HashMap::new()), None);
        let repo = std::env::temp_dir().join(format!("practorum-note-repo-{}", std::process::id()));
        fs::create_dir_all(repo.join(".git")).unwrap();
        let r = repo.to_string_lossy().to_string();
        let pr = |repo: &str, n: &str| HashMap::from([("repo".to_string(), json!(repo)), ("pr".to_string(), json!(n))]);
        assert_eq!(notification_target(&pr(&r, "12")), Some(json!({"repo": r, "pr": 12})));
        assert_eq!(notification_target(&pr(&r, "0")), None);
        let window = HashMap::from([("repo".to_string(), json!(r)), ("pr".to_string(), json!(12))]);   // open_window's target
        assert_eq!(notification_target(&window), Some(json!({"repo": r, "pr": 12})));
        assert_eq!(notification_target(&pr(&r, "12; rm")), None);
        assert_eq!(notification_target(&pr("relative/repo", "12")), None);
        assert_eq!(notification_target(&pr("/", "12")), None, "a folder that is no git repo");
        assert_eq!(notification_target(&extra("automation", "nightly-ci")), Some(json!({"automation": "nightly-ci"})));
        for bad in ["../x", "-x", "", "a b"] {
            assert_eq!(notification_target(&extra("automation", bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn deep_link_target_is_checked_like_a_notification() {
        let (state, chats, repo) = (tmp("link-state"), tmp("link-chats"), tmp("link-repo"));
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": repo}]}).to_string()).unwrap();
        let space = repo.join(".practorum").join("run-1");
        fs::create_dir_all(&space).unwrap();
        fs::create_dir_all(chats.join("ab12")).unwrap();
        fs::write(chats.join("ab12").join("meta.json"), r#"{"id":"ab12"}"#).unwrap();
        let link = |u: &str| deep_link(u, &state, &chats);
        let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
        let sp = space.to_string_lossy().into_owned();
        assert_eq!(link(&format!("practorum://open?target={}", enc(&format!("run:{sp}")))), Some(json!({"open": {"space": sp}})));
        assert_eq!(link("practorum://open?target=chat:ab12"), Some(json!({"open": {"chat": "ab12"}})));
        assert_eq!(link("practorum://open?target=chat:cd34"), None, "an unknown chat");
        assert_eq!(link("practorum://open?target=chat:../ab12"), None);
        let sneaky = format!("{}/../{}/.practorum/run-1", repo.display(), repo.file_name().unwrap().to_string_lossy());
        assert_eq!(link(&format!("practorum://open?target={}", enc(&format!("run:{sneaky}")))), None, "a ../ path");
        let elsewhere = tmp("link-other").join(".practorum").join("run-1");
        fs::create_dir_all(&elsewhere).unwrap();
        assert_eq!(link(&format!("practorum://open?target=run:{}", elsewhere.display())), None, "a run of no project");
        assert_eq!(link(&format!("practorum://open?target=run:{}", repo.join(".practorum").join("run-2").display())), None, "a run that is not there");
        for bad in ["practorum://open?target=automation:nightly", "practorum://open", "practorum://run?target=chat:ab12", "https://open?target=chat:ab12", "not a url"] {
            assert_eq!(link(bad), None, "{bad}");
        }
        // a draft goes into a new chat's box, never sent; capped
        assert_eq!(link("practorum://new?draft=Fix%20the%20login%20bug"), Some(json!({"draft": "Fix the login bug"})));
        assert_eq!(link("practorum://new?draft="), None);
        let long = link(&format!("practorum://new?draft={}", "é".repeat(9000))).unwrap();
        assert_eq!(long["draft"].as_str().unwrap().chars().count(), DRAFT_CAP);
        assert_eq!(DRAFT_CAP, 1000);
    }

    #[test]
    fn one_deep_link_is_taken_every_two_seconds() {
        let (mut last, t0) = (None, std::time::Instant::now());
        let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
        let taken: Vec<bool> = [0, 500, 1999, 2000, 2100, 4100].iter().map(|&ms| link_allowed(&mut last, at(ms))).collect();
        assert_eq!(taken, [true, false, false, true, false, true], "a refused link does not push the next one back");
    }

    #[test]
    fn a_draft_link_drops_hidden_characters() {
        let (state, chats) = (tmp("hidden-state"), tmp("hidden-chats"));
        let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
        let draft = |s: &str| deep_link(&format!("practorum://new?draft={}", enc(s)), &state, &chats).map(|v| v["draft"].as_str().unwrap().to_string());
        let hidden = "a\u{200B}b\u{200C}\u{200D}\u{200E}\u{200F}c\u{202A}\u{202E}d\u{2060}\u{2066}\u{2069}\u{206F}e\u{FEFF}f\u{AD}g\u{E0001}\u{E0041}\u{E007F}h\u{0}\u{7}\u{1B}[2J\u{7F}\u{85}\ri";
        assert_eq!(draft(hidden).as_deref(), Some("abcdefgh[2Ji"));
        assert_eq!(draft("line one\n\tline two").as_deref(), Some("line one\n\tline two"), "a new line and a tab stay");
        assert_eq!(draft("\u{200B}\u{FEFF}"), None, "nothing left to show");
        assert_eq!(draft("Привет, 世界 😀").as_deref(), Some("Привет, 世界 😀"));
    }

    #[test]
    fn a_summary_notification_opens_the_inbox() {
        assert_eq!(notification_target(&HashMap::from([("inbox".to_string(), json!("1"))])), Some(json!({"inbox": true})));
        assert_eq!(notification_target(&HashMap::from([("inbox".to_string(), json!("../x"))])), None);
    }

    #[test]
    fn an_exit_request_with_work_in_flight_is_held() {
        assert_eq!(exit_prompt(Some(0), (1, 0, 0, 0), false), Some(json!({"runs": 1, "chats": 0, "loops": 0, "tasks": 0})));
        assert_eq!(exit_prompt(Some(0), (0, 2, 0, 0), false), Some(json!({"runs": 0, "chats": 2, "loops": 0, "tasks": 0})));
        assert_eq!(exit_prompt(Some(0), (0, 0, 1, 0), false), Some(json!({"runs": 0, "chats": 0, "loops": 1, "tasks": 0})), "a loop waiting for its turn asks too");
        assert_eq!(exit_prompt(Some(0), (0, 0, 0, 0), false), None, "nothing works: it quits");
        assert_eq!(exit_prompt(Some(0), (1, 0, 0, 0), true), None, "the user said quit");
        assert_eq!(exit_prompt(Some(tauri::RESTART_EXIT_CODE), (1, 0, 0, 0), false), None, "an update restarts the app");
        assert_eq!(exit_prompt(None, (1, 0, 0, 0), false), None, "the last window is gone: nothing to ask in");
        // Dock Quit asks (and quits only when nothing works); logout, restart or shutdown never waits on the app
        let mut asked = false;
        assert_eq!(terminate_reply(true, || asked = true), TERMINATE_NOW);
        assert!(!asked);
        assert_eq!(terminate_reply(false, || asked = true), TERMINATE_CANCEL);
        assert!(asked);
    }

    #[test]
    fn quitting_asks_only_while_work_runs_and_not_once_confirmed() {
        assert_eq!(quit_prompt((0, 0, 0, 0), false), None);
        assert_eq!(quit_prompt((2, 1, 3, 0), false), Some(json!({"runs": 2, "chats": 1, "loops": 3, "tasks": 0})));
        assert_eq!(quit_prompt((0, 0, 0, 1), false), Some(json!({"runs": 0, "chats": 0, "loops": 0, "tasks": 1})), "a task in the user's apps alone asks too");
        assert_eq!(quit_prompt((0, 1, 1, 0), true), None);

        // a live engine for a run and for a chat turn; a finished run and an idle chat do not count
        let (state, chats, repo) = (tmp("state"), tmp("chats"), tmp("repo"));
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": repo}]}).to_string()).unwrap();
        assert_eq!(work_in_flight(&state, &chats), (0, 0));
        let live = || { let mut c = Command::new("sh"); c.arg("-c").arg("sleep 30; : practorum.cli").process_group(0); c.spawn().unwrap() };
        let (mut run_engine, mut chat_engine) = (live(), live());
        for (name, rec, pid) in [("run-live", r#"{"ts":"1","event":"plan_start"}"#, Some(run_engine.id())),
                                 ("run-old", r#"{"ts":"1","event":"run_done"}"#, None)] {
            let sp = repo.join(".practorum").join(name);
            fs::create_dir_all(sp.join("sessions").join("orch")).unwrap();
            fs::write(sp.join("sessions").join("orch").join("records.jsonl"), format!("{rec}\n")).unwrap();
            if let Some(pid) = pid { fs::write(sp.join("run.pid"), pid.to_string()).unwrap(); }
        }
        for (id, last, pid) in [("c1", r#"{"event":"user","text":"hi"}"#, Some(chat_engine.id())),
                                ("c2", r#"{"event":"turn_done"}"#, None)] {
            let dir = chats.join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("meta.json"), json!({"id": id}).to_string()).unwrap();
            fs::write(dir.join("messages.jsonl"), format!("{last}\n")).unwrap();
            if let Some(pid) = pid { fs::write(dir.join("chat.pid"), pid.to_string()).unwrap(); }
        }
        assert_eq!(work_in_flight(&state, &chats), (1, 1));
        let log = repo.join(".practorum/run-live/sessions/orch/records.jsonl");
        fs::write(&log, "{\"event\":\"merge_waiting\",\"feature\":\"a\",\"commit\":\"c1\"}\n").unwrap();
        assert_eq!(work_in_flight(&state, &chats), (1, 1), "a run that waits for a yes to merge still has an engine");
        let _ = (run_engine.kill(), chat_engine.kill());
        let _ = (run_engine.wait(), chat_engine.wait());
        assert_eq!(work_in_flight(&state, &chats), (0, 0));
    }

    #[test]
    fn a_window_is_titled_by_what_it_shows() {
        assert_eq!(window_title("web › Add CSV export"), "web › Add CSV export — practorum");
        assert_eq!(window_title("  \n "), "practorum");
        assert_eq!(window_title(&"x".repeat(300)).chars().count(), 120 + " — practorum".chars().count());
    }

    #[test]
    fn quitting_counts_the_loops_and_goals_waiting_for_their_next_turn() {
        let chats = tmp("loop-chats");
        for (id, lp) in [("l1", json!({"prompt": "check", "every": 600, "next": 1})), ("g1", json!({"prompt": "go", "every": 0, "until": "DONE"})),
                         ("p1", json!({"prompt": "held", "every": 600, "paused": true})), ("n1", Value::Null)] {
            fs::create_dir_all(chats.join(id)).unwrap();
            let mut meta = json!({"id": id, "title": id});
            if !lp.is_null() { meta["loop"] = lp }
            fs::write(chats.join(id).join("meta.json"), meta.to_string()).unwrap();
        }
        assert_eq!(loops_waiting(&chats), 2, "a loop and a goal; a paused loop and a chat without one do not count");
    }
}
