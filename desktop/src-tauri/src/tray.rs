// The menu-bar item: whether something waits for you, works, or nothing runs; the unread count next to
// it; and quick actions (open, new run, new chat, Inbox, the recent runs and chats, pause all automations, quit).
// Its menu ids go through shell::on_menu like the app menu's. A template icon, so macOS draws it for a dark or
// light bar.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager as _, Wry};

use super::{chats_root, dir_mtime, projects, read_json, shell, state_dir};

/// The Inbox's unread count, as the UI last set it for the Dock badge.
pub static UNREAD: AtomicU32 = AtomicU32::new(0);
const ID: &str = "status";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State { Idle, Running, NeedsYou }

/// `n` with "{n} one" for 1, else "{n} other".
fn plural(one: &str, other: &str, n: usize) -> String {
    (if n == 1 { one } else { other }).replace("{n}", &n.to_string())
}

/// Unread Inbox items win over running work: they wait for you.
fn status(work: (usize, usize), unread: u32) -> (State, String) {
    let mut parts = Vec::new();
    if unread > 0 { parts.push(format!("{unread} unread")); }
    if work.0 > 0 { parts.push(plural("{n} run", "{n} runs", work.0)); }
    if work.1 > 0 { parts.push(plural("{n} chat", "{n} chats", work.1)); }
    let state = if unread > 0 { State::NeedsYou } else if work != (0, 0) { State::Running } else { State::Idle };
    let head = match state { State::NeedsYou => "Needs you", State::Running => "Running", State::Idle => "Idle" };
    (state, if parts.is_empty() { head.to_string() } else { format!("{head}: {}", parts.join(", ")) })
}

const SIZE: u32 = 36;   // 18 pt on a 2x menu bar

/// Black on transparent: a ring when idle, a ring with a dot while work runs, a full disc when you are needed.
fn icon_rgba(state: State) -> Vec<u8> {
    let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];
    let c = SIZE as f32 / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
            let disc = |r: f32| (r - d + 0.5).clamp(0.0, 1.0);   // how much of the pixel a disc of radius r covers
            let a = match state {
                State::NeedsYou => disc(15.0),
                State::Running => disc(15.0) - disc(11.5) + disc(6.0),
                State::Idle => disc(15.0) - disc(11.5),
            };
            px[((y * SIZE + x) * 4 + 3) as usize] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    px
}

fn icon(state: State) -> Image<'static> {
    Image::new_owned(icon_rgba(state), SIZE, SIZE)
}

/// A row of the Recent submenu: modified (unix s), label, menu id (`recent:run:<space>` or `recent:chat:<id>`).
type Recent = (u64, String, String);

fn recent_items(mut items: Vec<Recent>) -> Vec<Recent> {
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.truncate(5);
    items
}

/// A project's runs as (last change, folder name, folder), from the folder list alone: the menu asks every 4 s, and
/// a run's state and features are not part of it.
fn recent_runs(repo: &str) -> Vec<(u64, String, String)> {
    fs::read_dir(Path::new(repo).join(".practorum")).into_iter().flatten().flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("run-") && e.path().is_dir())
        .map(|e| (dir_mtime(&e.path()), e.file_name().to_string_lossy().into_owned(), e.path().to_string_lossy().into_owned()))
        .collect()
}

/// The runs of every project and the chats not archived, newest first, at most 5.
fn recent_work(state: &Path, chats: &Path) -> Vec<Recent> {
    let mut repos = HashSet::new();
    let mut items: Vec<Recent> = projects::load_or_empty(state).iter()
        .filter_map(|p| Some((p["name"].as_str().unwrap_or_default().to_string(), p["repo"].as_str()?.to_string())))
        .filter(|(_, repo)| repos.insert(repo.clone()))
        .flat_map(|(name, repo)| recent_runs(&repo).into_iter()
            .map(move |(at, run, space)| (at, format!("{name}: {run}"), format!("recent:run:{space}"))))   // named by its brief below
        .collect();
    items.extend(fs::read_dir(chats).into_iter().flatten().flatten().filter_map(|e| {
        let meta = read_json(&e.path().join("meta.json"))?;
        if meta["archived"].as_bool() == Some(true) { return None }
        let title = meta["title"].as_str().filter(|t| !t.trim().is_empty()).map(String::from)
            .unwrap_or_else(|| "Chat".to_string());
        Some((dir_mtime(&e.path()), title, format!("recent:chat:{}", e.file_name().to_string_lossy())))
    }));
    // a run shows its brief's first line, read for the five shown only
    recent_items(items).into_iter().map(|(at, label, id)| {
        let title = id.strip_prefix("recent:run:").map(|s| super::run_title(Path::new(s))).unwrap_or_default();
        let label = if title.is_empty() { label } else { format!("{}: {title}", label.rsplit_once(": ").map_or("", |p| p.0)) };
        (at, label, id)
    }).collect()
}

/// What a Recent row opens, checked like a notification's target.
pub(crate) fn recent_target(id: &str) -> Option<Value> {
    let (kind, v) = id.strip_prefix("recent:")?.split_once(':')?;
    let key = match kind { "run" => "space", "chat" => "chat", _ => return None };
    shell::notification_target(&HashMap::from([(key.to_string(), json!(v))]))
}

fn show_recent(app: &AppHandle, items: &[Recent]) {
    let Some(it) = app.try_state::<Items>() else { return };
    for old in it.recent.items().unwrap_or_default() {
        let _ = it.recent.remove(&old);
    }
    for (_, label, id) in items {
        let short = if label.chars().count() > 48 { format!("{}…", label.chars().take(47).collect::<String>()) } else { label.clone() };
        if let Ok(row) = MenuItem::with_id(app, id, short, true, None::<&str>) {
            let _ = it.recent.append(&row);
        }
    }
    let _ = it.recent.set_enabled(!items.is_empty());
}

struct Items { status: MenuItem<Wry>, pause: CheckMenuItem<Wry>, recent: Submenu<Wry> }

/// The menu's items: id, label.
const ITEMS: &[(&str, &str)] = &[("tray-open", "Open practorum"), ("new-run", "New Run…"), ("new-chat", "New Chat"),
    ("inbox", "Open Inbox"), ("pause-automations", "Pause All Automations"), ("quit", "Quit practorum")];

pub fn setup(app: &tauri::App) -> tauri::Result<()> {
    let h = app.handle();
    let item = |id: &str| MenuItem::with_id(h, id, ITEMS.iter().find(|x| x.0 == id).map_or(id, |x| x.1), true, None::<&str>);
    let sep = || PredefinedMenuItem::separator(h);
    let line = MenuItem::with_id(h, "tray-status", "Idle", false, None::<&str>)?;
    let pause = CheckMenuItem::with_id(h, "pause-automations", "Pause All Automations", true, false, None::<&str>)?;
    let recent = Submenu::with_id(h, "tray-recent", "Recent", false)?;
    let menu = Menu::with_items(h, &[&line, &sep()?, &item("tray-open")?, &item("new-run")?,
        &item("new-chat")?, &item("inbox")?, &recent, &sep()?, &pause, &sep()?, &item("quit")?])?;
    TrayIconBuilder::with_id(ID).icon_templated(icon(State::Idle)).menu(&menu).show_menu_on_left_click(true)
        .tooltip("practorum: Idle").build(app)?;
    app.manage(Items { status: line, pause, recent });
    let handle = h.clone();
    std::thread::spawn(move || {
        let (mut last, mut work, mut shown) = (None, (0, 0), None);
        for tick in 0u64.. {
            if tick % 4 == 0 {
                work = shell::work_in_flight(&state_dir(), &chats_root());   // the costlier looks: every 4 s
                let recent = recent_work(&state_dir(), &chats_root());
                if shown.as_ref() != Some(&recent) {
                    show_recent(&handle, &recent);
                    shown = Some(recent);
                }
            }
            let unread = UNREAD.load(Ordering::Relaxed);
            let now = (status(work, unread), unread);
            if last.as_ref() != Some(&now) {
                show(&handle, &now.0, unread);
                last = Some(now);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    Ok(())
}

fn show(app: &AppHandle, (state, line): &(State, String), unread: u32) {
    if let Some(tray) = app.tray_by_id(ID) {
        let _ = tray.set_icon_templated(Some(icon(*state)));
        let _ = tray.set_title((unread > 0).then(|| unread.to_string()));
        let _ = tray.set_tooltip(Some(format!("practorum: {line}")));
    }
    if let Some(items) = app.try_state::<Items>() {
        let _ = items.status.set_text(line);
    }
}

/// The UI's answer to "Pause all automations" (and its minute tick): whether they all are paused now.
#[tauri::command]
pub fn set_tray_paused(app: AppHandle, paused: bool) {
    if let Some(items) = app.try_state::<Items>() {
        let _ = items.pause.set_checked(paused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_says_what_waits_and_what_works() {
        assert_eq!(status((0, 0), 0), (State::Idle, "Idle".into()));
        assert_eq!(status((1, 0), 0), (State::Running, "Running: 1 run".into()));
        assert_eq!(status((2, 3), 0), (State::Running, "Running: 2 runs, 3 chats".into()));
        assert_eq!(status((0, 1), 4), (State::NeedsYou, "Needs you: 4 unread, 1 chat".into()));
        assert_eq!(status((0, 0), 1), (State::NeedsYou, "Needs you: 1 unread".into()));
    }

    #[test]
    fn recent_items_are_newest_first_and_capped_at_5() {
        let item = |t: u64| (t, format!("item {t}"), format!("recent:chat:{t:x}"));
        let got = recent_items((1..=7).map(item).collect());
        assert_eq!(got.iter().map(|x| x.0).collect::<Vec<_>>(), vec![7, 6, 5, 4, 3]);

        // runs of every project and chats, an archived chat left out; a click opens only a checked target
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("practorum-recent-{}-{nanos}", std::process::id()));
        let (state, chats, repo) = (root.join("state"), root.join("chats"), root.join("web"));
        std::fs::create_dir_all(repo.join(".practorum").join("run-1")).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("projects.json"), serde_json::json!({"projects": [{"name": "web", "repo": repo}]}).to_string()).unwrap();
        for (id, meta) in [("ab", r#"{"id":"ab","title":"Fix login"}"#), ("cd", r#"{"id":"cd","title":"Old","archived":true}"#)] {
            std::fs::create_dir_all(chats.join(id)).unwrap();
            std::fs::write(chats.join(id).join("meta.json"), meta).unwrap();
        }
        let mut labels: Vec<_> = recent_work(&state, &chats).into_iter().map(|x| (x.1, x.2)).collect();
        labels.sort();
        let space = repo.join(".practorum").join("run-1").to_string_lossy().into_owned();
        assert_eq!(labels, vec![("Fix login".to_string(), "recent:chat:ab".to_string()), ("web: run-1".to_string(), format!("recent:run:{space}"))]);
        assert_eq!(recent_target(&format!("recent:run:{space}")), Some(serde_json::json!({"space": space})));
        assert_eq!(recent_target("recent:chat:ab"), Some(serde_json::json!({"chat": "ab"})));
        for bad in ["recent:chat:../x", "recent:run:/etc/passwd", "recent:pr:1", "inbox"] {
            assert_eq!(recent_target(bad), None, "{bad}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recent_runs_come_from_folder_names_and_times_only() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let repo = std::env::temp_dir().join(format!("practorum-recent-runs-{}-{nanos}", std::process::id()));
        let runs = repo.join(".practorum");
        std::fs::create_dir_all(runs.join("run-1").join("documents")).unwrap();
        std::fs::create_dir_all(runs.join("other")).unwrap();
        std::fs::write(runs.join("run-file"), "").unwrap();
        let got = recent_runs(&repo.to_string_lossy());
        let space = runs.join("run-1").to_string_lossy().into_owned();
        assert_eq!(got.iter().map(|r| (r.1.as_str(), r.2.as_str())).collect::<Vec<_>>(), [("run-1", space.as_str())], "run folders only");
        assert_eq!(got[0].0, dir_mtime(&runs.join("run-1")));
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn the_icon_is_a_template_shape_per_state() {
        let alpha = |s: State, x: u32, y: u32| icon_rgba(s)[((y * SIZE + x) * 4 + 3) as usize];
        for s in [State::Idle, State::Running, State::NeedsYou] {
            let px = icon_rgba(s);
            assert_eq!(px.len(), (SIZE * SIZE * 4) as usize);
            assert!(px.chunks(4).all(|p| p[..3] == [0, 0, 0]), "black only: macOS tints a template");
            assert_eq!(alpha(s, 0, 0), 0, "corners stay clear");
            assert_eq!(alpha(s, 18, 4), 255, "the ring");
        }
        assert_eq!((alpha(State::Idle, 18, 18), alpha(State::Running, 18, 18), alpha(State::NeedsYou, 18, 18)), (0, 255, 255));
        assert_eq!((alpha(State::Running, 18, 10), alpha(State::NeedsYou, 18, 10)), (0, 255), "a dot, not a disc, while running");
    }
}
