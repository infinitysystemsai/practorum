// The app menu (File, Edit, View, Window, Help) and more windows of the app.
//
// Items the UI carries out go to the front window as `menu` with the item's id; the UI runs the same
// action as the shortcut (the ids are those of ui/src/lib/shortcuts.ts). The page sees a key before the
// menu does and keeps the ones it handles, so nothing runs twice. A shortcut turned off in Settings →
// Shortcuts loses its key here too (`set_menu_shortcuts`). Quit is ours, for the quit guard (shell.rs).
// The items follow the window's state (`set_menu_state`):
// Back and Forward are off with nowhere to go, and the sidebar item says what it will do.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde_json::Value;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Runtime, WebviewUrl, WebviewWindowBuilder};

/// id (empty: a separator), label, key
type Entry = (&'static str, &'static str, Option<&'static str>);
const SEP: Entry = ("", "", None);
const APP: &[Entry] = &[("settings", "Settings…", Some("CmdOrCtrl+,"))];
const UPDATES: Entry = ("check-updates", "Check for Updates…", None);   // only in a build with an updater
const FILE: &[Entry] = &[
    ("new", "New", Some("CmdOrCtrl+N")), ("new-run", "New Run…", None), ("new-chat", "New Chat", None), SEP,
    ("new-window", "New Window", Some("CmdOrCtrl+Shift+N")), SEP,
    ("close", "Close", Some("CmdOrCtrl+W")),   // the focused tile first, then the window (the UI decides)
];
const FIND: Entry = ("find", "Find…", Some("CmdOrCtrl+F"));   // in Edit, after the built-in items
const VIEW: &[Entry] = &[
    ("palette", "Search…", Some("CmdOrCtrl+K")), SEP,
    ("inbox", "Inbox", Some("CmdOrCtrl+I")), ("runs", "Runs", Some("CmdOrCtrl+1")), ("chat", "Chat", Some("CmdOrCtrl+2")),
    ("automations", "Automations", Some("CmdOrCtrl+3")), ("reviews", "Reviews", None), ("tracks", "Tracks", None), ("stats", "Stats", None), SEP,
    ("files", "Files Panel", Some("CmdOrCtrl+Shift+E")), ("terminal", "Terminal Panel", Some("CmdOrCtrl+J")), ("browser", "Browser Panel", Some("CmdOrCtrl+Shift+B")), SEP,
    ("list", "Hide Sidebar", Some("CmdOrCtrl+B")), ("nav-mode", "Keyboard Navigation", Some("CmdOrCtrl+;")), SEP,
    ("back", "Back", Some("CmdOrCtrl+[")), ("forward", "Forward", Some("CmdOrCtrl+]")), SEP,
    ("zoom-in", "Zoom In", Some("CmdOrCtrl+=")), ("zoom-out", "Zoom Out", Some("CmdOrCtrl+-")), ("zoom-reset", "Actual Size", Some("CmdOrCtrl+0")),
];
const HELP: &[Entry] = &[("shortcuts", "Keyboard Shortcuts", Some("CmdOrCtrl+/")), SEP, ("diagnostics", "Diagnostics", None),
    ("report-bug", "Save a Bug Report", None)];   // it saves the report and shows it in Finder: no dialog, so no ellipsis

/// The entry's key, unless its shortcut is turned off; a key rebound in Settings → Shortcuts (`keys`, the UI's test
/// form) in its place.
fn key(e: &Entry, off: &[String], keys: &HashMap<String, String>) -> Option<String> {
    if off.iter().any(|o| o == e.0) {
        return None;
    }
    match keys.get(e.0) {
        Some(k) => accelerator(k),
        None => e.2.map(String::from),
    }
}

/// "meta+shift+k" as the menu's "CmdOrCtrl+Shift+K". Only keys the menu can name: anything else gives none, so a
/// strange value from the UI can never keep the menu from being built.
pub(crate) fn accelerator(test: &str) -> Option<String> {
    let parts: Vec<&str> = test.split('+').collect();
    let (key, mods) = parts.split_last()?;
    let mut out = Vec::new();
    for m in mods {
        out.push(match *m { "meta" => "CmdOrCtrl", "ctrl" => "Ctrl", "alt" => "Alt", "shift" => "Shift", _ => return None });
    }
    let named = match *key {
        "ArrowUp" => "Up", "ArrowDown" => "Down", "ArrowLeft" => "Left", "ArrowRight" => "Right",
        "Enter" | "Escape" | "Space" | "Tab" | "Backspace" | "Delete" | "Home" | "End" | "PageUp" | "PageDown" => key,
        _ => "",
    };
    let f = key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=24).contains(n));
    if f.is_none() && !mods.iter().any(|m| matches!(*m, "meta" | "ctrl" | "alt")) {
        return None;   // a bare key in the menu would take it from every text field and button of the app
    }
    let key = if !named.is_empty() { named.to_string() }
        else if f.is_some() { key.to_string() }
        else if key.len() == 1 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b",-=[];/\\.'`".contains(&b)) { key.to_uppercase() }
        else { return None };
    out.push(&key);
    Some(out.join("+"))
}

static OFF: Mutex<Vec<String>> = Mutex::new(Vec::new());
static KEYS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
/// The front window's state the items follow: the ids that cannot act now, and whether its sidebar is hidden.
static STATE: Mutex<(Vec<String>, bool)> = Mutex::new((Vec::new(), false));

/// An item's label and whether it is on, in the window's state: the sidebar item names what it will do.
fn shown(e: &Entry, (disabled, sidebar_hidden): &(Vec<String>, bool)) -> (&'static str, bool) {
    let text = if e.0 == "list" && *sidebar_hidden { "Show Sidebar" } else { e.1 };
    (text, !disabled.iter().any(|d| d == e.0))
}

fn add<R: Runtime>(app: &AppHandle<R>, sub: &Submenu<R>, entries: &[Entry], off: &[String]) -> tauri::Result<()> {
    let keys = KEYS.lock().ok().and_then(|k| k.clone()).unwrap_or_default();
    let state = STATE.lock().map(|s| s.clone()).unwrap_or_default();
    for e in entries {
        if e.0.is_empty() {
            sub.append(&PredefinedMenuItem::separator(app)?)?;
        } else {
            let (text, on) = shown(e, &state);
            // off the Mac the page answers the keys (shortcuts.ts): in the menu they would be taken from the terminal (Ctrl+W)
            let key = if cfg!(target_os = "macos") { key(e, off, &keys) } else { None };
            sub.append(&MenuItem::with_id(app, e.0, text, on, key.as_deref())?)?;
        }
    }
    Ok(())
}

pub fn build<R: Runtime>(app: &AppHandle<R>, off: &[String]) -> tauri::Result<Menu<R>> {
    let name = app.package_info().name.clone();
    let sep = || PredefinedMenuItem::separator(app);
    let main = Submenu::new(app, &name, true)?;
    main.append(&PredefinedMenuItem::about(app, None, None)?)?;
    if super::updater_configured(app.config()) {
        add(app, &main, &[UPDATES], off)?;
    }
    main.append(&sep()?)?;
    add(app, &main, APP, off)?;
    // Services, Hide, Undo and Redo are the Mac's: elsewhere they do nothing here, and their keys (Ctrl+Z, Ctrl+M) and
    // Quit's would be taken from the terminal and the text fields
    let mac = cfg!(target_os = "macos");
    if mac {
        main.append_items(&[&sep()?, &PredefinedMenuItem::services(app, None)?, &sep()?,
            &PredefinedMenuItem::hide(app, None)?, &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?])?;
    }
    main.append_items(&[&sep()?, &MenuItem::with_id(app, "quit", format!("Quit {name}"), true, mac.then_some("CmdOrCtrl+Q"))?])?;

    let file = Submenu::new(app, "File", true)?;
    add(app, &file, FILE, off)?;

    let edit = Submenu::new(app, "Edit", true)?;
    if mac {
        edit.append_items(&[&PredefinedMenuItem::undo(app, None)?, &PredefinedMenuItem::redo(app, None)?, &sep()?])?;
    }
    edit.append_items(&[&PredefinedMenuItem::cut(app, None)?, &PredefinedMenuItem::copy(app, None)?, &PredefinedMenuItem::paste(app, None)?,
        &PredefinedMenuItem::select_all(app, None)?, &sep()?])?;
    add(app, &edit, &[FIND], off)?;

    let view = Submenu::new(app, "View", true)?;
    add(app, &view, VIEW, off)?;
    view.append_items(&[&sep()?, &PredefinedMenuItem::fullscreen(app, None)?])?;

    let window = Submenu::new(app, "Window", true)?;
    if mac {
        window.append_items(&[&PredefinedMenuItem::minimize(app, None)?, &PredefinedMenuItem::maximize(app, None)?, &sep()?,
            &PredefinedMenuItem::bring_all_to_front(app, None)?])?;
    }
    let help = Submenu::new(app, "Help", true)?;
    add(app, &help, HELP, off)?;
    #[cfg(target_os = "macos")]
    {
        window.set_as_windows_menu_for_nsapp()?;   // macOS lists the open windows there
        help.set_as_help_menu_for_nsapp()?;
    }
    let menu = Menu::with_items(app, &[&main, &file, &edit, &view])?;
    if mac {
        menu.append(&window)?;
    }
    menu.append(&help)?;
    Ok(menu)
}

fn rebuild<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let off = OFF.lock().map_err(|e| e.to_string())?.clone();
    app.set_menu(build(app, &off).map_err(|e| e.to_string())?).map(|_| ()).map_err(|e| e.to_string())
}

/// Settings → Shortcuts changed: the menu again, without the keys of the shortcuts turned off and with the keys
/// rebound there (id → the UI's key test).
#[tauri::command]
pub fn set_menu_shortcuts<R: Runtime>(app: AppHandle<R>, off: Vec<String>, keys: Option<HashMap<String, String>>) -> Result<(), String> {
    *OFF.lock().map_err(|e| e.to_string())? = off;
    *KEYS.lock().map_err(|e| e.to_string())? = keys;
    rebuild(&app)
}

/// The front window's state changed (where Back and Forward can go, the sidebar shown or hidden): the menu follows it.
#[tauri::command]
pub fn set_menu_state<R: Runtime>(app: AppHandle<R>, disabled: Vec<String>, sidebar_hidden: bool) -> Result<(), String> {
    let next = (disabled, sidebar_hidden);
    let mut s = STATE.lock().map_err(|e| e.to_string())?;
    if *s == next { return Ok(()) }
    *s = next;
    drop(s);
    rebuild(&app)
}

static NEXT: AtomicU32 = AtomicU32::new(2);

/// Another window of the app, optionally starting on a run or chat (checked like a notification's target).
/// Labels are win-2, win-3, …: the capability names them, and each window keeps its own watches.
#[tauri::command(async)]
pub fn open_window<R: Runtime>(app: AppHandle<R>, target: Option<Value>) -> Result<String, String> {
    let open = target.and_then(|t| t.as_object().map(|m| m.clone().into_iter().collect::<HashMap<_, _>>()))
        .and_then(|m| super::shell::notification_target(&m));
    let label = format!("win-{}", NEXT.fetch_add(1, Ordering::SeqCst));
    let mut b = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("index.html".into()))
        .title(app.package_info().name.clone()).inner_size(1120.0, 760.0).min_inner_size(720.0, 520.0)
        .transparent(true).visible(false);   // like the first window: the page stays solid unless the translucent sidebar is on; shown when it has drawn
    #[cfg(target_os = "macos")]
    {   // like the first window (tauri.conf.json): the title bar is part of the page, the traffic lights over the sidebar
        b = b.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true)
            .traffic_light_position(tauri::LogicalPosition::new(16.0, 26.0));
    }
    if let Some(t) = open {
        b = b.initialization_script(format!("window.__practorumOpen = {t};"));
    }
    super::shell::show_soon(b.build().map_err(|e| e.to_string())?);
    Ok(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_entries_are_unique_and_named_like_the_ui_shortcuts() {
        let all: Vec<&Entry> = [APP, &[UPDATES], FILE, &[FIND], VIEW, HELP].iter().flat_map(|l| l.iter()).filter(|e| !e.0.is_empty()).collect();
        let ids: std::collections::HashSet<_> = all.iter().map(|e| e.0).collect();
        assert_eq!(ids.len(), all.len(), "ids are unique");
        let keys: Vec<_> = all.iter().filter_map(|e| e.2).collect();
        assert_eq!(keys.iter().collect::<std::collections::HashSet<_>>().len(), keys.len(), "keys are unique");
        assert!(!keys.contains(&"CmdOrCtrl+Q") && !ids.contains("quit"), "Quit is not a shortcut that can be turned off");
        // a key here is a shortcut of the UI's table, so Settings → Shortcuts can turn it off
        let table = include_str!("../../ui/src/lib/shortcuts.ts");
        for e in all.iter().filter(|e| e.2.is_some()) {
            assert!(table.contains(&format!("id: \"{}\"", e.0)), "{} is in ui/src/lib/shortcuts.ts", e.0);
        }
    }

    /// A ⌘⇧N window is see-through like the first one (tauri.conf.json), so set_vibrancy can blur behind its sidebar too.
    #[test]
    fn a_new_window_is_transparent_like_the_first() {
        let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["app"]["windows"][0]["transparent"], true);
        let src = include_str!("menu.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub fn open_window").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert!(body.contains(".transparent(true)"), "open_window builds its window transparent");
    }

    /// No two shortcuts of the UI's table claim the same key where both apply (the same `in` / `on` scope).
    #[test]
    fn no_two_shortcuts_share_a_key() {
        let table = include_str!("../../ui/src/lib/shortcuts.ts");
        let field = |line: &str, name: &str| [", ", "{ "].iter().find_map(|p| line.split(&format!("{p}{name}: ")).nth(1))
            .map(|r| r.split([',', ' ', '}']).next().unwrap_or("").trim_matches('"').to_string()).unwrap_or_default();
        let mut seen = std::collections::HashMap::new();
        for line in table.lines().filter(|l| l.contains("match: \"")) {
            let (id, scope) = (field(line, "id"), (field(line, "in"), field(line, "on")));
            for k in line.split("match: \"").nth(1).unwrap().split('"').next().unwrap().split('|') {
                if let Some(other) = seen.insert((k.to_lowercase(), scope.clone()), id.clone()) {
                    panic!("{other} and {id} both use {k}");
                }
            }
        }
        assert!(seen.len() > 30);
        assert!(!seen.keys().any(|(k, _)| k == "meta+."), "⌘. stops computer use and is always on");
    }

    #[test]
    fn items_follow_the_window_state() {
        let (list, back) = (VIEW.iter().find(|e| e.0 == "list").unwrap(), VIEW.iter().find(|e| e.0 == "back").unwrap());
        assert_eq!(shown(list, &(vec![], false)), ("Hide Sidebar", true));
        assert_eq!(shown(list, &(vec![], true)), ("Show Sidebar", true));
        assert_eq!(shown(back, &(vec!["back".into()], false)), ("Back", false), "nowhere to go back to: off");
        assert!(HELP.iter().all(|e| !e.1.ends_with('…') || e.0 != "report-bug"), "the bug report opens no dialog");
    }

    #[test]
    fn a_shortcut_turned_off_loses_only_its_key() {
        let (off, none) = (vec!["inbox".to_string()], HashMap::new());
        let inbox = VIEW.iter().find(|e| e.0 == "inbox").unwrap();
        let runs = VIEW.iter().find(|e| e.0 == "runs").unwrap();
        assert_eq!((key(inbox, &off, &none), key(runs, &off, &none).as_deref()), (None, Some("CmdOrCtrl+1")));
        assert_eq!(key(inbox, &[], &none).as_deref(), Some("CmdOrCtrl+I"));
        assert_eq!(key(&FILE[1], &[], &none), None, "New Run has no key of its own");
    }

    #[test]
    fn the_menu_shows_a_rebound_key() {
        let inbox = VIEW.iter().find(|e| e.0 == "inbox").unwrap();
        let moved = |k: &str| key(inbox, &[], &HashMap::from([("inbox".to_string(), k.to_string())]));
        assert_eq!(moved("meta+shift+i").as_deref(), Some("CmdOrCtrl+Shift+I"));
        assert_eq!(moved("ctrl+alt+ArrowUp").as_deref(), Some("Ctrl+Alt+Up"));
        assert_eq!(moved("meta+=").as_deref(), Some("CmdOrCtrl+="));
        assert_eq!(moved("meta+F5").as_deref(), Some("CmdOrCtrl+F5"));
        // a key the menu cannot name: no key there (the page still runs it), never a menu that fails to build
        for bad in ["meta+shift+Dead", "meta+", "meta+ctrl+ü", "hyper+k", "meta+k+j", "meta+F99"] {
            assert_eq!(moved(bad), None, "{bad}");
        }
        assert_eq!(key(inbox, &["inbox".to_string()], &HashMap::from([("inbox".to_string(), "meta+shift+i".to_string())])), None, "off wins");
        // without ⌘, ⌃ or ⌥ only an F key: a bare Space or arrow in the menu would take that key from the whole app
        assert_eq!(moved("F5").as_deref(), Some("F5"));
        for bare in ["Space", "ArrowUp", "Backspace", "Delete", "Home", "PageDown", "Tab", "Enter", "Escape", "shift+End", "k"] {
            assert_eq!(moved(bare), None, "{bare}");
        }
    }
}
