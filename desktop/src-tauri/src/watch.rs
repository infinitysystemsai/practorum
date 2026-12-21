// Push updates to the windows: a background thread looks at each window's open run, run list and open
// chats four times a second and sends that window `run-changed`, `runs-changed` or `chat-changed`.
// It only stats files (size, time, a pid check): no reads, so an idle app costs next to nothing.
// shortcut: polling stats, not FSEvents (`notify`): three targets need no extra dependency and see
// files that appear later (a new worker's session); switch if many folders are ever watched at once.

use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Window};

/// One watched target: what the window calls it, where it is, and how it looked last time.
struct Slot {
    target: String,
    path: PathBuf,
    last: u64,
    stamp: fn(&Path) -> u64,
}

impl Slot {
    fn new(target: String, path: PathBuf, stamp: fn(&Path) -> u64) -> Option<Slot> {
        let last = stamp(&path);
        Some(Slot { target, path, last, stamp })
    }

    fn changed(&mut self) -> bool {
        let now = (self.stamp)(&self.path);
        std::mem::replace(&mut self.last, now) != now
    }
}

#[derive(Default)]
struct Watcher {
    run: Option<Slot>,
    runs: Option<Slot>,
    chats: Vec<(Slot, u32)>,   // the chats on screen, in tiles or kept in the background, with how many views watch each
    files: Vec<(Slot, u32)>,   // the files open in Files panels and file tabs, with how many panels watch each
    ticks: u64,
}

impl Watcher {
    /// The events to send now. The run list is looked at every fourth tick: it is the costlier stamp.
    fn tick(&mut self) -> Vec<(&'static str, String)> {
        let list_due = self.ticks % 4 == 0;
        self.ticks += 1;
        let mut out = Vec::new();
        for (slot, name, due) in [(&mut self.run, "run-changed", true), (&mut self.runs, "runs-changed", list_due)] {
            if let Some(s) = slot.as_mut().filter(|_| due) {
                if s.changed() {
                    out.push((name, s.target.clone()));
                }
            }
        }
        for (list, name) in [(&mut self.chats, "chat-changed"), (&mut self.files, "file-changed")] {
            for (s, _) in list {
                if s.changed() {
                    out.push((name, s.target.clone()));
                }
            }
        }
        out
    }
}

/// One watcher per window, by its label.
static WATCH: Mutex<BTreeMap<String, Watcher>> = Mutex::new(BTreeMap::new());

fn lock() -> MutexGuard<'static, BTreeMap<String, Watcher>> {
    WATCH.lock().unwrap_or_else(|e| e.into_inner())
}

fn with(label: &str, f: impl FnOnce(&mut Watcher)) {
    f(lock().entry(label.to_string()).or_default())
}

/// A closed window watches nothing.
pub fn forget(label: &str) {
    lock().remove(label);
}

fn file(h: &mut DefaultHasher, p: &Path) {
    fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok())).hash(h);
}

/// Whether the process in a pid file exists (a cheap signal-0 check; `engine_alive` also runs `ps`).
fn alive(pid_file: &Path) -> bool {
    #[cfg(unix)]
    return super::read_pid(pid_file).is_some_and(|p| p > 1 && unsafe { libc::kill(p, 0) } == 0);
    #[cfg(not(unix))]
    super::read_pid(pid_file).is_some_and(super::engine_alive)
}

fn sorted_dir(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).map(|es| es.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// Everything `read_run` shows: the session logs, the contract, the tree, the markers and the engine.
fn run_stamp(space: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    for s in sorted_dir(&space.join("sessions")) {
        s.hash(&mut h);
        file(&mut h, &s.join("records.jsonl"));
        file(&mut h, &s.join("ask.jsonl"));
    }
    for f in ["documents/features.json", "tree.json"] {
        file(&mut h, &space.join(f));
    }
    for answer in super::merges::answer_file(space, "x").and_then(|f| Some(sorted_dir(f.parent()?))).unwrap_or_default() {   // the user's answers to merges
        file(&mut h, &answer);
    }
    for m in ["run.approved", "run.stopped"] {
        space.join(m).exists().hash(&mut h);
    }
    alive(&space.join("run.pid")).hash(&mut h);
    h.finish()
}

/// What the run list shows: which runs there are, their contracts and their status, not every log line.
fn runs_stamp(dir: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    for space in sorted_dir(dir) {
        if !space.file_name().is_some_and(|n| n.to_string_lossy().starts_with("run-")) || !space.is_dir() {
            continue;
        }
        space.hash(&mut h);
        file(&mut h, &space.join("documents/features.json"));
        for m in ["run.approved", "run.stopped"] {
            space.join(m).exists().hash(&mut h);
        }
        alive(&space.join("run.pid")).hash(&mut h);
        super::terminal(&space).hash(&mut h);   // cached until the run's logs change size
        super::merges::open(&space).hash(&mut h);
    }
    h.finish()
}

fn chat_stamp(dir: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    for f in ["messages.jsonl", "meta.json", "tail.json"] {   // tail.json: the reply as it is written
        file(&mut h, &dir.join(f));
    }
    alive(&dir.join("chat.pid")).hash(&mut h);
    h.finish()
}

/// A file's size and time; a missing file stamps as 0.
fn file_stamp(p: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    file(&mut h, p);
    h.finish()
}

/// The most files, and chats, one window watches; past it the oldest watch goes.
const MAX_FILES: usize = 32;
const MAX_CHATS: usize = 16;

/// One more view's watch of `target`: counted when it is watched already, else a new slot (the oldest goes past `max`).
fn add_counted(list: &mut Vec<(Slot, u32)>, max: usize, target: String, path: PathBuf, stamp: fn(&Path) -> u64) {
    match list.iter_mut().find(|(s, _)| s.target == target) {
        Some((_, n)) => *n += 1,
        None => {
            if list.len() >= max { list.remove(0); }
            list.extend(Slot::new(target, path, stamp).map(|s| (s, 1)));
        }
    }
}

/// Watch a file open in a Files panel (inside its folder); `file-changed` names it as root/path. Each call is one
/// panel's watch, which its `unwatch` ends.
#[tauri::command(async)]
pub fn watch_file(window: Window, root: String, path: String) -> Result<bool, String> {
    crate::permissions::known(&root)?;
    watch_file_in(window.label(), &root, &path)
}

fn watch_file_in(label: &str, root: &str, path: &str) -> Result<bool, String> {
    let full = crate::files::inside(root, path)?;
    let target = format!("{}/{path}", root.trim_end_matches('/'));
    with(label, |w| add_counted(&mut w.files, MAX_FILES, target, full, file_stamp));
    Ok(true)
}

/// Watch this run (the one on screen) instead of the last one. True: the window can rely on events.
#[tauri::command(async)]
pub fn watch_run(window: Window, space: String) -> Result<bool, String> {
    crate::permissions::known(&space)?;
    watch_run_in(window.label(), space)
}

fn watch_run_in(label: &str, space: String) -> Result<bool, String> {
    if !super::valid_space(&space) {
        return Err("bad run space".into());
    }
    let path = PathBuf::from(&space);
    with(label, |w| w.run = Slot::new(space, path, run_stamp));
    Ok(true)
}

/// Watch the run list of this repo instead of the last one.
#[tauri::command(async)]
pub fn watch_runs(window: Window, repo: String) -> bool {
    if crate::permissions::known(&repo).is_err() {
        return false;
    }
    let path = Path::new(&repo).join(".practorum");
    with(window.label(), |w| w.runs = Slot::new(repo, path, runs_stamp));
    true
}

/// Watch a chat one view shows; every chat view in the window (tiles, a track's, those kept in the background
/// while a turn ends) has its own watch, which its `unwatch` ends.
#[tauri::command(async)]
pub fn watch_chat(window: Window, id: String) -> Result<bool, String> {
    watch_chat_in(window.label(), id)
}

fn watch_chat_in(label: &str, id: String) -> Result<bool, String> {
    let dir = super::chat_dir(&super::chats_root(), &id)?;
    with(label, |w| add_counted(&mut w.chats, MAX_CHATS, id, dir, chat_stamp));
    Ok(true)
}

/// Stop watching a run or repo, if it still is the watched one (a newer watch may have replaced it), or end one
/// view's watch of a chat or a file.
#[tauri::command]
pub fn unwatch(window: Window, target: String) {
    unwatch_in(window.label(), &target)
}

fn unwatch_in(label: &str, target: &str) {
    with(label, |w| {
        for slot in [&mut w.run, &mut w.runs] {
            if slot.as_ref().is_some_and(|s| s.target == target) {
                *slot = None;
            }
        }
        for list in [&mut w.chats, &mut w.files] {
            if let Some(i) = list.iter().position(|(s, _)| s.target == target) {
                list[i].1 -= 1;
                if list[i].1 == 0 { list.remove(i); }
            }
        }
    })
}

pub fn start(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(250));
        let events: Vec<_> = lock().iter_mut().flat_map(|(label, w)| w.tick().into_iter().map(move |e| (label.clone(), e))).collect();
        for (label, (name, target)) in events {
            let _ = app.emit_to(label.as_str(), name, target);
        }
    });
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-watch-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn append(p: &Path, line: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut f = fs::OpenOptions::new().create(true).append(true).open(p).unwrap();
        writeln!(f, "{line}").unwrap();
    }

    fn watcher() -> Watcher {
        Watcher::default()
    }

    #[test]
    fn a_run_change_is_reported_once_and_nothing_when_idle() {
        let space = tmp("run").join(".practorum").join("run-1");
        append(&space.join("sessions/orch/records.jsonl"), r#"{"event":"plan_start"}"#);
        let target = space.to_string_lossy().into_owned();
        let mut w = watcher();
        w.run = Slot::new(target.clone(), space.clone(), run_stamp);
        assert!(w.tick().is_empty(), "the state when watching starts is the baseline");

        append(&space.join("sessions/orch/records.jsonl"), r#"{"event":"plan_done"}"#);
        assert_eq!(w.tick(), vec![("run-changed", target.clone())]);
        assert!(w.tick().is_empty(), "reported once");

        // a new worker session, the contract, a marker: each is a change
        append(&space.join("sessions/w1/records.jsonl"), r#"{"event":"spawn"}"#);
        assert_eq!(w.tick().len(), 1);
        append(&space.join("documents/features.json"), "{}");
        assert_eq!(w.tick().len(), 1);
        fs::write(space.join("run.stopped"), "").unwrap();
        assert_eq!(w.tick().len(), 1);
        assert!(w.tick().is_empty());
    }

    #[test]
    fn the_run_list_changes_on_a_new_run_or_a_status_not_on_every_log_line() {
        let repo = tmp("runs");
        let dir = repo.join(".practorum");
        let log = dir.join("run-1/sessions/orch/records.jsonl");
        append(&log, r#"{"ts":"1","event":"plan_start"}"#);
        let target = repo.to_string_lossy().into_owned();
        let mut w = watcher();
        w.runs = Slot::new(target.clone(), dir.clone(), runs_stamp);
        let four = |w: &mut Watcher| (0..4).flat_map(|_| w.tick()).collect::<Vec<_>>();
        assert!(four(&mut w).is_empty());

        append(&log, r#"{"ts":"2","event":"agent_message"}"#);
        assert!(four(&mut w).is_empty(), "a log line that does not change the status");
        append(&log, r#"{"ts":"3","event":"merge_waiting","feature":"a","commit":"c1"}"#);
        assert_eq!(four(&mut w), vec![("runs-changed", target.clone())], "a merge waits");
        append(&crate::merges::answer_file(&dir.join("run-1"), "a").unwrap(), r#"{"ok":true,"note":"","commit":"c1"}"#);
        assert_eq!(four(&mut w), vec![("runs-changed", target.clone())], "it has an answer");
        append(&log, r#"{"ts":"4","event":"run_done"}"#);
        assert_eq!(four(&mut w), vec![("runs-changed", target.clone())]);
        append(&dir.join("run-2/sessions/orch/records.jsonl"), r#"{"ts":"1","event":"plan_start"}"#);
        assert_eq!(four(&mut w), vec![("runs-changed", target.clone())]);
    }

    #[test]
    fn a_watched_file_reports_a_change_once() {
        let dir = tmp("file");
        fs::write(dir.join("a.txt"), "one").unwrap();
        let mut w = watcher();
        w.files.extend(Slot::new("/x/a.txt".into(), dir.join("a.txt"), file_stamp).map(|s| (s, 1)));
        assert!(w.tick().is_empty(), "nothing when idle");
        fs::write(dir.join("a.txt"), "one two").unwrap();
        assert_eq!(w.tick(), vec![("file-changed", "/x/a.txt".to_string())]);
        assert!(w.tick().is_empty(), "once");
        fs::remove_file(dir.join("a.txt")).unwrap();
        assert_eq!(w.tick(), vec![("file-changed", "/x/a.txt".to_string())], "gone is a change too");
        let root = dir.to_string_lossy().into_owned();
        fs::write(dir.join("b.txt"), "b").unwrap();
        assert!(watch_file_in("t-f", &root, "b.txt").is_ok() && watch_file_in("t-f", &root, "../etc/hosts").is_err());
        forget("t-f");
    }

    #[test]
    fn every_open_file_panel_is_watched_and_unwatch_drops_only_its_own_watch() {
        let dir = tmp("files");
        let root = dir.to_string_lossy().into_owned();
        for f in ["a.txt", "b.txt"] { fs::write(dir.join(f), "one").unwrap() }
        let (a, b) = (format!("{root}/a.txt"), format!("{root}/b.txt"));
        let tick = || { let mut v = lock().get_mut("t-m").unwrap().tick(); v.sort(); v };
        watch_file_in("t-m", &root, "a.txt").unwrap();
        watch_file_in("t-m", &root, "b.txt").unwrap();
        watch_file_in("t-m", &root, "b.txt").unwrap();   // a second panel on the same file
        for f in ["a.txt", "b.txt"] { fs::write(dir.join(f), "one two").unwrap() }
        assert_eq!(tick(), vec![("file-changed", a.clone()), ("file-changed", b.clone())], "both files, each once");
        unwatch_in("t-m", &b);
        unwatch_in("t-m", &a);
        for f in ["a.txt", "b.txt"] { fs::write(dir.join(f), "three").unwrap() }
        assert_eq!(tick(), vec![("file-changed", b.clone())], "the other panel on b still watches it");
        unwatch_in("t-m", &b);
        fs::write(dir.join("b.txt"), "four").unwrap();
        assert!(tick().is_empty());
        forget("t-m");
    }

    #[test]
    fn every_chat_view_keeps_its_own_watch() {
        // the chat on screen and one kept in the background (or two tiles) are pushed both; a view's unwatch ends only its own
        let (a, b) = (tmp("chat-a"), tmp("chat-b"));
        with("t-c", |w| {
            add_counted(&mut w.chats, MAX_CHATS, "a1".into(), a.clone(), chat_stamp);
            add_counted(&mut w.chats, MAX_CHATS, "b2".into(), b.clone(), chat_stamp);
            add_counted(&mut w.chats, MAX_CHATS, "b2".into(), b.clone(), chat_stamp);   // a second view of b2
        });
        let tick = || { let mut v = lock().get_mut("t-c").unwrap().tick(); v.sort(); v };
        let both = || { append(&a.join("messages.jsonl"), "{}"); append(&b.join("messages.jsonl"), "{}"); };
        both();
        assert_eq!(tick(), vec![("chat-changed", "a1".to_string()), ("chat-changed", "b2".to_string())], "a later watch takes no other chat's");
        unwatch_in("t-c", "b2");
        both();
        assert_eq!(tick().len(), 2, "the other view of b2 still watches it");
        unwatch_in("t-c", "b2");
        both();
        assert_eq!(tick(), vec![("chat-changed", "a1".to_string())]);
        forget("t-c");
    }

    #[test]
    fn a_chat_change_is_reported_and_unwatch_only_drops_the_named_target() {
        let dir = tmp("chat");
        append(&dir.join("messages.jsonl"), r#"{"event":"user"}"#);
        let mut w = watcher();
        w.chats.extend(Slot::new("c1".into(), dir.clone(), chat_stamp).map(|s| (s, 1)));
        append(&dir.join("messages.jsonl"), r#"{"event":"turn_done"}"#);
        assert_eq!(w.tick(), vec![("chat-changed", "c1".to_string())]);
        fs::write(dir.join("tail.json"), r#"{"text":"Hel"}"#).unwrap();   // a reply being written is a change too
        assert_eq!(w.tick(), vec![("chat-changed", "c1".to_string())]);

        // unwatch works on the window's watcher: a stale unwatch must not drop a newer watch
        let space = tmp("uw").join(".practorum").join("run-9");
        fs::create_dir_all(&space).unwrap();
        let sp = space.to_string_lossy().into_owned();
        let run_of = |label: &str| lock().get(label).and_then(|w| w.run.as_ref().map(|s| s.target.clone()));
        assert_eq!(watch_run_in("t-a", sp.clone()), Ok(true));
        unwatch_in("t-a", "/some/older/run-1");
        assert_eq!(run_of("t-a"), Some(sp.clone()));
        // a second window watches its own run; unwatching there leaves the first one's
        assert_eq!(watch_run_in("t-b", sp.clone()), Ok(true));
        unwatch_in("t-b", &sp);
        assert_eq!((run_of("t-a"), run_of("t-b")), (Some(sp.clone()), None));
        unwatch_in("t-a", &sp);
        assert_eq!(run_of("t-a"), None);
        forget("t-a");
        forget("t-b");
        assert!(lock().get("t-a").is_none());
        assert!(watch_run_in("t-a", "/etc".into()).is_err(), "only run folders can be watched");
    }
}
