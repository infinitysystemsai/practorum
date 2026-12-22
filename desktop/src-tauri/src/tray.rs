// The menu-bar item: whether something waits for you, works, or nothing runs; the unread count next to
// it; what the chats' agents do in the user's apps, each with its Stop; and quick actions (open, new run, new chat, Inbox, the
// recent runs and chats, pause all automations, quit).
// Its menu ids go through shell::on_menu like the app menu's. A template icon, so macOS draws it for a dark or
// light bar.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Listener as _, Manager as _, Wry};

use super::{desk, chats_root, dir_mtime, projects, read_json, shell, state_dir};

/// The Inbox's unread count, as the UI last set it for the Dock badge.
pub static UNREAD: AtomicU32 = AtomicU32::new(0);
const ID: &str = "status";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State { Idle, Running, NeedsYou }

/// `n` with "{n} one" for 1, else "{n} other".
fn plural(one: &str, other: &str, n: usize) -> String {
    (if n == 1 { one } else { other }).replace("{n}", &n.to_string())
}

/// Unread Inbox items and the questions of agents win over running work: they wait for you.
fn status(work: (usize, usize), unread: u32, asks: usize) -> (State, String) {
    let mut parts = Vec::new();
    if asks > 0 { parts.push(plural("{n} question", "{n} questions", asks)); }
    if unread > 0 { parts.push(format!("{unread} unread")); }
    if work.0 > 0 { parts.push(plural("{n} run", "{n} runs", work.0)); }
    if work.1 > 0 { parts.push(plural("{n} chat", "{n} chats", work.1)); }
    let state = if unread > 0 || asks > 0 { State::NeedsYou } else if work != (0, 0) { State::Running } else { State::Idle };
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

// ---------- the agents in the user's apps ----------

const CHATS_MAX: usize = 5;
const STOP_ALL: &str = "agent-stop-all";

/// One item of the agents' part. The id holds the chat or the job, never a place in the list.
#[derive(Clone, Debug, PartialEq)]
struct Line { id: String, text: String, on: bool }

/// The agents' part of the menu, from `desk_status`: what each chat's agent and each job (of a run or an automation) does, which
/// opens it, and its Stop. A job is named by its run's or automation's title (`of`).
fn agent_lines(rows: &[Value], title: impl Fn(&str) -> String) -> Vec<Line> {
    let line = |id: String, text: String, on| Line { id, text: text.replace('&', "&&"), on };
    let name = |r: &Value| format!("“{}”", r["app"].as_str().unwrap_or(""));
    // (part of the id, chat or job, its rows)
    let mut owners: Vec<(&str, &str, Vec<&Value>)> = Vec::new();
    for r in rows {
        let Some((kind, id)) = r["chat"].as_str().map(|c| ("", c)).or_else(|| r["job"].as_str().map(|j| ("-job", j))) else { continue };
        match owners.iter_mut().find(|x| x.0 == kind && x.1 == id) {
            Some(x) => x.2.push(r),
            None => owners.push((kind, id, vec![r])),
        }
    }
    let mut out = Vec::new();
    for (kind, id, rows) in owners.iter().take(CHATS_MAX) {
        let names = rows.iter().take(2).map(|r| name(r)).collect::<Vec<_>>().join(", ");
        let names = if rows.len() > 2 { format!("{names} and {} more", rows.len() - 2) } else { names };
        let find = |f: &dyn Fn(&Value) -> bool| rows.iter().copied().find(|r| f(r));
        let what = if let Some(r) = find(&|r| r["question"].is_object()) {
            format!("{}: asks for your OK", name(r))
        } else if let Some(r) = find(&|r| r["mode"] == "front") {
            format!("{}: {}", name(r), if r["waiting"] == true { "waits to use your mouse" } else { "uses your mouse" })
        } else if let Some(r) = find(&|r| r["waiting"] == true) {
            format!("Waits: you are using {}", name(r))
        } else {
            format!("{names}: working in the background")
        };
        let whose = if kind.is_empty() { title(id) } else { rows[0]["of"]["title"].as_str().unwrap_or("").to_string() };
        out.push(line(format!("agent-open{kind}:{id}"), format!("{what} · {whose}"), true));
        out.push(line(format!("agent-stop{kind}:{id}"), format!("Stop the agent in {names}"), true));
    }
    if owners.len() > CHATS_MAX { out.push(line("agent-more".into(), format!("and {} more", owners.len() - CHATS_MAX), false)); }
    if owners.len() > 1 { out.push(line(STOP_ALL.into(), "Stop all agents in apps".into(), true)); }
    out
}

/// What the menu shows next. While it is open each item keeps its place, so a click aimed at one Stop never lands on
/// another, and a new chat comes in when the menu is closed. Of what is gone only a Stop can still be clicked: a turn may
/// just have ended, and the chat's switch goes off.
fn keep_place(shown: &[Line], now: Vec<Line>, open: bool) -> Vec<Line> {
    if !open { return now }
    shown.iter().map(|old| now.iter().find(|l| l.id == old.id).cloned()
        .unwrap_or_else(|| Line { on: old.id.starts_with("agent-stop"), ..old.clone() })).collect()
}

#[derive(Debug, PartialEq)]
pub(crate) enum Click { Open(Value), OpenJob(String), Stop(Option<String>), StopJob(String), Nothing }

/// What a click on an item of the agents' part does; None: it is not of that part. A Stop stops the chat or job it names, also
/// when its turn just ended or its folder is gone.
pub(crate) fn agent_click(id: &str) -> Option<Click> {
    let what = id.strip_prefix("agent-")?;
    if id == STOP_ALL { return Some(Click::Stop(None)) }
    Some(match what.split_once(':') {
        Some(("open", c)) => shell::notification_target(&HashMap::from([("chat".to_string(), json!(c))])).map_or(Click::Nothing, Click::Open),
        Some(("stop", c)) if crate::valid_chat_id(c) => Click::Stop(Some(c.into())),
        Some(("open-job", j)) if desk::valid_job(j) => Click::OpenJob(j.into()),
        Some(("stop-job", j)) if desk::valid_job(j) => Click::StopJob(j.into()),
        _ => Click::Nothing,
    })
}

/// Where a job's line leads, from its row in `desk_status`: a question waits in the Inbox, else its run or its automation.
pub(crate) fn job_target(rows: &[Value], job: &str) -> Option<Value> {
    let mine: Vec<&Value> = rows.iter().filter(|r| r["job"] == job).collect();
    let of = &mine.first()?["of"];
    let (key, v) = if mine.iter().any(|r| r["question"].is_object()) { ("inbox", "1") }
        else if of["kind"] == "run" { ("space", of["space"].as_str()?) }
        else { ("automation", of["title"].as_str()?) };
    shell::notification_target(&HashMap::from([(key.to_string(), json!(v))]))
}

/// The automations whose app tasks a Stop ends: the window offers to pause them, since the Stop does not.
pub(crate) fn stopped_tasks(rows: &[Value], job: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = rows.iter().filter(|r| r["job"].is_string() && job.is_none_or(|j| r["job"] == j) && r["of"]["kind"] == "task")
        .filter_map(|r| r["of"]["title"].as_str().map(String::from)).collect();
    names.dedup();
    names
}

/// Whether a menu of the app is open now.
static OPEN: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The agents' part as it is in the menu, with the line under it. Used on the main thread only.
    static SHOWN: RefCell<(Vec<(Line, MenuItem<Wry>)>, Option<PredefinedMenuItem<Wry>>)> = const { RefCell::new((Vec::new(), None)) };
}

/// On the main thread, so no menu opens in the middle of it.
fn show_agents(app: &AppHandle, now: Vec<Line>) -> tauri::Result<()> {
    const AT: usize = 2;   // under the status line and its separator
    let Some(menu) = app.try_state::<Items>().map(|i| i.menu.clone()) else { return Ok(()) };
    let (mut old, sep) = SHOWN.take();
    let shown: Vec<Line> = old.iter().map(|x| x.0.clone()).collect();
    let next = keep_place(&shown, now, OPEN.load(Ordering::Relaxed));
    if shown.iter().map(|l| &l.id).eq(next.iter().map(|l| &l.id)) {
        for ((line, item), new) in old.iter_mut().zip(next) {
            if line.text != new.text { let _ = item.set_text(&new.text); }
            if line.on != new.on { let _ = item.set_enabled(new.on); }
            *line = new;
        }
        SHOWN.set((old, sep));
        return Ok(());
    }
    for (_, item) in &old { let _ = menu.remove(item); }
    if let Some(s) = &sep { let _ = menu.remove(s); }
    let mut items = Vec::new();
    for (i, l) in next.into_iter().enumerate() {
        let item = MenuItem::with_id(app, &l.id, &l.text, l.on, None::<&str>)?;
        menu.insert(&item, AT + i)?;
        items.push((l, item));
        SHOWN.set((items.clone(), None));   // what is in the menu, should the next one fail
    }
    let sep = if items.is_empty() { None } else { Some(PredefinedMenuItem::separator(app)?) };
    if let Some(s) = &sep { menu.insert(s, AT + items.len())?; }
    SHOWN.set((items, sep));
    Ok(())
}

/// Tells when a menu of the app opens and closes.
#[cfg(target_os = "macos")]
fn watch_menus(wake: std::sync::mpsc::Sender<()>) {
    use objc2_app_kit::{NSMenuDidBeginTrackingNotification, NSMenuDidEndTrackingNotification};
    use objc2_foundation::{NSNotification, NSNotificationCenter};
    // SAFETY: the names are constants of AppKit, and the block can be called from any thread
    for (name, open) in unsafe { [(NSMenuDidBeginTrackingNotification, true), (NSMenuDidEndTrackingNotification, false)] } {
        let wake = wake.clone();
        let block = block2::RcBlock::new(move |_: std::ptr::NonNull<NSNotification>| {
            OPEN.store(open, Ordering::Relaxed);
            let _ = wake.send(());
        });
        let watch = unsafe { NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) };
        std::mem::forget(watch);   // for as long as the app runs
    }
}

struct Items { menu: Menu<Wry>, status: MenuItem<Wry>, pause: CheckMenuItem<Wry>, recent: Submenu<Wry> }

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
    app.manage(Items { menu, status: line, pause, recent });
    let handle = h.clone();
    // a change in what the agents do, or a menu that opens or closes, is looked at now and not at the next second
    let (wake, woken) = channel();
    #[cfg(target_os = "macos")]
    watch_menus(wake.clone());
    h.listen_any("desk-changed", move |_| _ = wake.send(()));
    std::thread::spawn(move || {
        let (mut last, mut work, mut shown, mut looked, mut agents) = (None, (0, 0), None, None::<Instant>, None);
        loop {
            let rows = desk::desk_status();
            let now = (agent_lines(&rows, desk::chat_title), OPEN.load(Ordering::Relaxed));
            if agents.as_ref() != Some(&now) {
                let (app, lines) = (handle.clone(), now.0.clone());
                let _ = handle.run_on_main_thread(move || _ = show_agents(&app, lines));
                agents = Some(now);
            }
            if looked.is_none_or(|t| t.elapsed() >= Duration::from_secs(4)) {
                looked = Some(Instant::now());
                work = shell::work_in_flight(&state_dir(), &chats_root());   // the costlier looks: every 4 s
                let recent = recent_work(&state_dir(), &chats_root());
                if shown.as_ref() != Some(&recent) {
                    show_recent(&handle, &recent);
                    shown = Some(recent);
                }
            }
            let unread = UNREAD.load(Ordering::Relaxed);
            let asks = rows.iter().filter(|r| r["question"].is_object()).count();
            let now = (status(work, unread, asks), unread);
            if last.as_ref() != Some(&now) {
                show(&handle, &now.0, unread);
                last = Some(now);
            }
            let _ = woken.recv_timeout(Duration::from_secs(1));
            woken.try_iter().for_each(drop);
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
        assert_eq!(status((0, 0), 0, 0), (State::Idle, "Idle".into()));
        assert_eq!(status((1, 0), 0, 0), (State::Running, "Running: 1 run".into()));
        assert_eq!(status((2, 3), 0, 0), (State::Running, "Running: 2 runs, 3 chats".into()));
        assert_eq!(status((0, 1), 4, 0), (State::NeedsYou, "Needs you: 4 unread, 1 chat".into()));
        assert_eq!(status((0, 0), 1, 0), (State::NeedsYou, "Needs you: 1 unread".into()));
        assert_eq!(status((0, 1), 0, 1), (State::NeedsYou, "Needs you: 1 question, 1 chat".into()), "also when no window counted it");
        assert_eq!(status((0, 2), 1, 2), (State::NeedsYou, "Needs you: 2 questions, 1 unread, 2 chats".into()));
    }

    fn row(chat: &str, app: &str, mode: &str, waiting: bool, asks: bool) -> Value {
        json!({ "chat": chat, "app": app, "mode": mode, "waiting": waiting, "question": asks.then(|| json!({ "id": "q" })) })
    }

    fn lines(rows: &[Value]) -> Vec<(String, String, bool)> {
        agent_lines(rows, |c| format!("Title {c}")).into_iter().map(|l| (l.id, l.text, l.on)).collect()
    }

    #[test]
    fn the_agents_part_names_each_chat_at_work_and_its_stop() {
        assert!(lines(&[]).is_empty(), "nobody works: nothing of it");
        let l = |id: &str, text: &str| (id.to_string(), text.to_string(), true);
        let one = |r: Value| lines(&[r])[0].1.clone();
        assert_eq!(lines(&[row("a1", "Notes", "background", false, false)]),
            [l("agent-open:a1", "“Notes”: working in the background · Title a1"), l("agent-stop:a1", "Stop the agent in “Notes”")]);
        assert_eq!(one(row("a1", "Notes", "front", false, false)), "“Notes”: uses your mouse · Title a1");
        assert_eq!(one(row("a1", "Notes", "front", true, false)), "“Notes”: waits to use your mouse · Title a1");
        assert_eq!(one(row("a1", "Notes", "background", true, true)), "“Notes”: asks for your OK · Title a1");
        assert_eq!(one(row("a1", "Notes", "front", true, true)), "“Notes”: asks for your OK · Title a1");
        assert_eq!(one(row("a1", "Notes", "background", true, false)), "Waits: you are using “Notes” · Title a1");
        // a chat with more than one app has one line; what needs the user goes first
        let two = lines(&[row("a1", "Notes", "background", false, false), row("a1", "Mail", "background", false, false)]);
        assert_eq!(two, [l("agent-open:a1", "“Notes”, “Mail”: working in the background · Title a1"), l("agent-stop:a1", "Stop the agent in “Notes”, “Mail”")]);
        let asks = lines(&[row("a1", "Notes", "background", false, false), row("a1", "Mail", "background", true, true)]);
        assert_eq!(asks[0].1, "“Mail”: asks for your OK · Title a1");
        let many: Vec<Value> = ["A", "B", "C", "D"].iter().map(|a| row("a1", a, "background", false, false)).collect();
        assert_eq!(lines(&many)[1].1, "Stop the agent in “A”, “B” and 2 more");
        // an & is a menu's sign for a key
        assert_eq!(one(row("a1", "Q&A", "background", false, false)), "“Q&&A”: working in the background · Title a1");
    }

    #[test]
    fn more_than_one_chat_has_a_stop_for_all_and_more_than_five_are_counted() {
        let rows = |n: usize| (0..n).map(|i| row(&format!("c{i}"), &format!("App {i}"), "background", false, false)).collect::<Vec<_>>();
        let ids = |n: usize| lines(&rows(n)).into_iter().map(|l| l.0).collect::<Vec<_>>();
        assert_eq!(ids(2), ["agent-open:c0", "agent-stop:c0", "agent-open:c1", "agent-stop:c1", "agent-stop-all"]);
        let seven = lines(&rows(7));
        assert_eq!(seven.len(), 12);
        assert_eq!(seven[10], ("agent-more".into(), "and 2 more".into(), false));
        assert_eq!(seven[11], ("agent-stop-all".into(), "Stop all agents in apps".into(), true));
        assert!(!ids(5).contains(&"agent-more".to_string()));
    }

    #[test]
    fn under_an_open_menu_no_item_takes_the_place_of_another() {
        let of = |rows: &[Value]| agent_lines(rows, |_| String::new());
        let (a, b) = (row("a1", "Notes", "background", false, false), row("b2", "Mail", "background", false, false));
        let both = of(&[a.clone(), b.clone()]);
        // the first chat is done: closed, its lines go; open, they stay in their place and can do nothing
        assert_eq!(keep_place(&both, of(std::slice::from_ref(&b)), false), of(std::slice::from_ref(&b)));
        let open = keep_place(&both, of(std::slice::from_ref(&b)), true);
        assert_eq!(open.iter().map(|l| (l.id.as_str(), l.on)).collect::<Vec<_>>(),
            [("agent-open:a1", false), ("agent-stop:a1", true), ("agent-open:b2", true), ("agent-stop:b2", true), ("agent-stop-all", true)]);
        // a Stop can be clicked also when the turn just ended: the chat's switch goes off
        assert!(keep_place(&both, vec![], true).iter().all(|l| l.on == l.id.starts_with("agent-stop")));
        // what a line says goes on changing, and a chat that starts now waits until the menu is closed
        let asks = of(&[row("a1", "Notes", "background", true, true), b.clone(), row("c3", "Maps", "background", false, false)]);
        let open = keep_place(&both, asks.clone(), true);
        assert_eq!(open.iter().map(|l| &l.id).collect::<Vec<_>>(), both.iter().map(|l| &l.id).collect::<Vec<_>>());
        assert!(open[0].text.contains("asks for your OK"));
        assert_eq!(keep_place(&both, asks.clone(), false), asks);
        assert!(keep_place(&[], of(&[a]), true).is_empty());
    }

    #[test]
    fn a_click_stops_the_chat_its_item_was_made_for_and_no_other() {
        let click = agent_click;
        assert_eq!(click("agent-open:a1"), Some(Click::Open(json!({ "chat": "a1" }))));
        assert_eq!(click("agent-open:c0de"), Some(Click::Open(json!({ "chat": "c0de" }))), "to read what it did");
        // no folder is asked: the agent may have moved its own away
        assert_eq!(click("agent-stop:a1"), Some(Click::Stop(Some("a1".into()))));
        assert_eq!(click("agent-stop-all"), Some(Click::Stop(None)));
        // never a Stop for all by mistake
        for none in ["agent-stop:", "agent-stop:../a1", "agent-more"] {
            assert_eq!(click(none), Some(Click::Nothing), "{none}");
        }
        for other in ["inbox", "recent:chat:a1", "stop"] {
            assert_eq!(click(other), None, "{other}");
        }
    }

    fn job(id: &str, kind: &str, title: &str, app: &str, asks: bool) -> Value {
        json!({ "job": id, "app": app, "mode": "background", "waiting": asks, "question": asks.then(|| json!({ "id": "q" })),
                "of": { "kind": kind, "space": "/w/.practorum/run-1", "repo": "/w", "title": title } })
    }
    const J1: &str = "0123456789ab";
    const J2: &str = "ba9876543210";

    #[test]
    fn a_jobs_line_names_its_run_or_automation_and_has_its_own_stop() {
        let l = |id: &str, text: &str| (id.to_string(), text.to_string(), true);
        assert_eq!(lines(&[job(J1, "task", "weekly-report", "Mail", false)]),
            [l("agent-open-job:0123456789ab", "“Mail”: working in the background · weekly-report"), l("agent-stop-job:0123456789ab", "Stop the agent in “Mail”")]);
        // a chat and a job: each its own lines, and a Stop for all, which stops chats and jobs (shell.rs stop_agents)
        let both = lines(&[row("a1", "Notes", "background", false, false), job(J1, "run", "Add sign in", "Mail", true)]);
        assert_eq!(both.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            ["agent-open:a1", "agent-stop:a1", "agent-open-job:0123456789ab", "agent-stop-job:0123456789ab", "agent-stop-all"]);
        assert_eq!(both[2].1, "“Mail”: asks for your OK · Add sign in");
        assert_eq!(status((1, 0), 0, 1).0, State::NeedsYou, "its question counts like a chat's");
        assert_eq!(agent_click("agent-stop-all"), Some(Click::Stop(None)));
        assert_eq!(agent_click("agent-open-job:0123456789ab"), Some(Click::OpenJob(J1.into())));
        assert_eq!(agent_click("agent-stop-job:0123456789ab"), Some(Click::StopJob(J1.into())));
        for none in ["agent-stop-job:../x", "agent-stop-job:0123456789AB", "agent-open-job:", "agent-stop-job:0123456789abc"] {
            assert_eq!(agent_click(none), Some(Click::Nothing), "{none}");
        }
    }

    #[test]
    fn a_jobs_line_opens_the_inbox_while_it_asks_else_its_run_or_automation() {
        let space = std::env::temp_dir().join(format!("practorum-tray-job-{}", std::process::id())).join(".practorum").join("run-1");
        std::fs::create_dir_all(&space).unwrap();
        let mut run = job(J1, "run", "Add sign in", "Mail", false);
        run["of"]["space"] = json!(space);
        // a run that also waits for a merge keeps its line: the line is the job's, whatever the run waits for
        assert_eq!(job_target(std::slice::from_ref(&run), J1), Some(json!({ "space": space })));
        let mut asks = run.clone();
        asks["question"] = json!({ "id": "q" });
        assert_eq!(job_target(&[run.clone(), asks], J1), Some(json!({ "inbox": true })), "a question waits in the Inbox");
        assert_eq!(job_target(&[job(J2, "task", "weekly-report", "Mail", false)], J2), Some(json!({ "automation": "weekly-report" })));
        assert_eq!(job_target(&[run], J2), None, "it ended");
        assert_eq!(job_target(&[job(J2, "task", "../x", "Mail", false)], J2), None);
        let _ = std::fs::remove_dir_all(space.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_stop_names_the_automations_it_ended_so_the_window_can_offer_to_pause_them() {
        let rows = [row("a1", "Notes", "background", false, false), job(J1, "task", "weekly-report", "Mail", false),
                    job(J1, "task", "weekly-report", "Notes", false), job(J2, "run", "Add sign in", "Mail", false)];
        assert_eq!(stopped_tasks(&rows, None), ["weekly-report"], "a run is not paused, a chat has nothing to pause");
        assert_eq!(stopped_tasks(&rows, Some(J1)), ["weekly-report"]);
        assert!(stopped_tasks(&rows, Some(J2)).is_empty());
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
