// Chat history and session tools: archive, search, fork and rewind (file work, done here),
// compact and hand-off (agent work, done by the engine as one turn of the thread).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::{chat_dir, chats_root, default_branch, dir_mtime, engine_alive, event, practorum_py, git, git_dir, launch_chat,
            read_json, read_messages, read_pid, spawn_engine, state_dir, state_lock, stop_engine, valid_chat_id};
use crate::grants::NoGrants as _;

const SEARCH_CAP: usize = 50;
const SEARCH_TIME: Duration = Duration::from_secs(2);   // one page of the palette's search; "Search older" goes on
const SEARCH_FILE: u64 = 4 << 20;   // the bytes of one run file looked at
const LOGS_MAX: usize = 20;   // the session logs of one run looked at
const PATTERN_MAX: usize = 256;
const SEED_CHARS: usize = 12_000;
const COMMAND_BYTES: u64 = 64 * 1024;

/// Change a chat's meta.json from a fresh read (temp file + rename: the engine never reads half of it). The read and
/// the write hold a lock on the chat's folder, the one the engine's `set_meta` takes, so no writer loses another's change.
pub(crate) fn update_meta(dir: &Path, change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Result<(), String> {
    let p = dir.join("meta.json");
    #[cfg(unix)]
    let lock = fs::File::open(dir).map_err(|_| "no such chat")?;
    #[cfg(unix)]
    lock.lock().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let _lock = LockFile::take(dir, LOCK_WAIT)?;
    // not through a link: it would copy a file the agent may not read into the chat
    let mut meta = super::desk::read_plain(&p, super::JSON_MAX).filter(Value::is_object).ok_or("no such chat")?;
    change(meta.as_object_mut().unwrap());
    let tmp = dir.join(format!("meta.json.{}.tmp", std::process::id()));
    super::unread::write_replace(&tmp, &p, serde_json::to_string_pretty(&meta).unwrap().as_bytes()).map_err(|e| e.to_string())
}

/// The same lock where the app and the engine share no file lock (Windows and WSL): the one who makes `meta.lock` holds
/// it. A change takes milliseconds, so a file still there after `LOCK_WAIT` is from a crash and is taken over.
#[cfg(any(windows, test))]
struct LockFile(PathBuf);
#[cfg(any(windows, test))]
const LOCK_WAIT: Duration = Duration::from_secs(10);

#[cfg(any(windows, test))]
impl LockFile {
    fn take(dir: &Path, wait: Duration) -> Result<LockFile, String> {
        if !dir.is_dir() { return Err("no such chat".into()) }
        let p = dir.join("meta.lock");
        let mut until = Instant::now() + wait;
        let mut taken_over = false;
        loop {
            match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
                Ok(_) => return Ok(LockFile(p)),
                Err(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),   // Windows also says "access denied" while it deletes one
                Err(e) if taken_over => return Err(e.to_string()),
                Err(_) => {
                    let _ = fs::remove_file(&p);
                    (taken_over, until) = (true, Instant::now() + wait);
                }
            }
        }
    }
}

#[cfg(any(windows, test))]
impl Drop for LockFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn write_messages(dir: &Path, msgs: &[Value]) -> Result<(), String> {
    let text: String = msgs.iter().map(|m| format!("{m}\n")).collect();
    super::unread::write_replace(&dir.join("messages.jsonl.tmp"), &dir.join("messages.jsonl"), text.as_bytes()).map_err(|e| e.to_string())
}

fn busy(dir: &Path) -> bool {
    read_pid(&dir.join("chat.pid")).is_some_and(engine_alive)
}

/// A turn, or a side question that can edit, works in the chat's folder now.
pub(crate) fn works(dir: &Path) -> bool {
    busy(dir) || side_acts(dir)
}

/// The chats under `root` (their folders) but `except` whose folder is `folder` or inside it.
pub(crate) fn chats_in(root: &Path, folder: &Path, except: &str) -> Vec<PathBuf> {
    let Ok(here) = folder.canonicalize() else { return vec![] };
    fs::read_dir(root).into_iter().flatten().flatten()
        .filter(|e| e.file_name() != except)
        .filter(|e| read_json(&e.path().join("meta.json")).and_then(|m| m["cwd"].as_str().map(PathBuf::from))
            .and_then(|c| c.canonicalize().ok()).is_some_and(|c| c.starts_with(&here)))
        .map(|e| e.path()).collect()
}

/// The work tree `dir` is in: the nearest folder with a `.git` (a worktree's own `.git` file counts).
fn tree_of(dir: &Path) -> Option<PathBuf> {
    dir.canonicalize().ok()?.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

/// `<top>/.practorum`, made when missing, never through a link a repo ships there (a worktree and the files the app
/// writes would land where it points).
pub(crate) fn practorum_folder(top: &Path) -> Result<PathBuf, String> {
    let f = top.join(".practorum");
    if fs::symlink_metadata(&f).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{} is a link: the app makes no folder through it", f.display()));
    }
    fs::create_dir_all(&f).map_err(|e| e.to_string())?;
    Ok(f)
}

#[tauri::command]
pub fn archive_chat(id: String, archived: bool) -> Result<(), String> {
    update_meta(&chat_dir(&chats_root(), &id)?, |m| { m.insert("archived".into(), json!(archived)); })
}

/// Chats whose title or message text holds `query` (case ignored), newest first, at most 50.
#[tauri::command(async)]
pub fn search_chats(query: String) -> Vec<Value> {
    search_in(&chats_root(), &query, SEARCH_CAP)
}

pub(crate) fn search_in(root: &Path, query: &str, cap: usize) -> Vec<Value> {
    search_page(root, &[], query, cap, None, Duration::MAX).ok()
        .and_then(|v| v["hits"].as_array().cloned()).unwrap_or_default()
}

/// The palette's search: chats and the run folders of saved projects (brief, plan, notes, logs), newest first,
/// at most 50 hits and 2 s a page. `more` says it stopped before the end; `before` goes on with what is older.
#[tauri::command(async)]
pub fn search_sessions(query: String, before: Option<String>) -> Result<Value, String> {
    let mut runs: Vec<(String, PathBuf)> = crate::projects::load_or_empty(&state_dir()).iter()
        .filter_map(|p| Some((p["name"].as_str()?.to_string(), PathBuf::from(p["repo"].as_str()?))))
        .flat_map(|(name, repo)| fs::read_dir(repo.join(".practorum")).into_iter().flatten().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("run-") && e.path().is_dir())
            .map(move |e| (name.clone(), e.path())))
        .collect();
    runs.sort_by(|a, b| a.1.cmp(&b.1));
    runs.dedup_by(|a, b| a.1 == b.1);   // two projects on one repo
    search_page(&chats_root(), &runs, &query, SEARCH_CAP, before.as_deref(), SEARCH_TIME)
}

/// Plain text (case ignored), or a `/pattern/`. The pattern is the user's: the regex crate matches in time
/// linear in the text, and the size limits refuse a pattern that would take much memory to build.
enum Matcher {
    Text(String),
    Re(regex::Regex),
}

impl Matcher {
    fn new(query: &str) -> Result<Option<Self>, String> {
        let q = query.trim();
        let Some(p) = q.strip_prefix('/').and_then(|r| r.strip_suffix('/')).filter(|p| !p.is_empty()) else {
            return Ok((!q.is_empty()).then(|| Matcher::Text(q.to_lowercase())));
        };
        if p.len() > PATTERN_MAX {
            return Err(format!("the pattern is too long (at most {PATTERN_MAX} characters)"));
        }
        regex::RegexBuilder::new(p).case_insensitive(true).size_limit(1 << 20).dfa_size_limit(1 << 20).build()
            .map(|r| Some(Matcher::Re(r))).map_err(|e| format!("not a valid pattern: {e}"))
    }

    /// The words around the first match, on one line.
    fn snippet(&self, text: &str) -> Option<String> {
        let (at, len) = match self {
            Matcher::Text(q) => {
                let lower = text.to_lowercase();
                (lower[..lower.find(q.as_str())?].chars().count(), q.chars().count())
            }
            Matcher::Re(r) => {
                let m = r.find(text)?;
                (text[..m.start()].chars().count(), m.as_str().chars().count().min(200))
            }
        };
        let skip = at.saturating_sub(30);
        let s: String = text.chars().skip(skip).take(len + 60).collect();
        Some(s.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

/// One page of hits in `chats` and the run folders in `runs` (with their project's name), newest first.
/// A place is `(mtime, key)`, ties by key; the cursor `"mtime:key"` is the first place not looked at yet.
pub(crate) fn search_page(chats: &Path, runs: &[(String, PathBuf)], query: &str, cap: usize, before: Option<&str>, time: Duration)
    -> Result<Value, String> {
    let Some(m) = Matcher::new(query)? else { return Ok(json!({ "hits": [], "more": false })) };
    let from = before.and_then(|c| c.split_once(':')).and_then(|(t, k)| Some((t.parse::<u64>().ok()?, k.to_string())));
    // a chat's key is its id, a run's its folder: they never meet
    let mut places: Vec<(u64, String, Option<&str>)> = fs::read_dir(chats).into_iter().flatten().flatten()
        .map(|e| (dir_mtime(&e.path()), e.file_name().to_string_lossy().into_owned(), None))
        .chain(runs.iter().map(|(name, sp)| (dir_mtime(sp), sp.to_string_lossy().into_owned(), Some(name.as_str()))))
        .collect();
    places.sort_by(|a, b| b.cmp(a));
    let start = Instant::now();
    let (mut hits, mut next) = (Vec::new(), None);
    for (t, key, project) in places.into_iter().filter(|p| from.as_ref().is_none_or(|(ft, fk)| (p.0, &p.1) <= (*ft, fk))) {
        if hits.len() >= cap || start.elapsed() >= time {
            next = Some(format!("{t}:{key}"));
            break;
        }
        hits.extend(match project {
            Some(name) => run_hit(Path::new(&key), name, &m, &|| start.elapsed() >= time),
            None => chat_hit(&chats.join(&key), &key, &m),
        });
    }
    Ok(json!({ "hits": hits, "more": next.is_some(), "before": next }))
}

fn chat_hit(dir: &Path, id: &str, m: &Matcher) -> Option<Value> {
    let meta = read_json(&dir.join("meta.json")).filter(|_| valid_chat_id(id))?;
    let title = meta["title"].as_str().unwrap_or("");
    let snippet = if m.snippet(title).is_some() {
        String::new()
    } else {
        read_messages(dir).iter().filter(|r| matches!(event(r), Some("user" | "agent_message")))
            .find_map(|r| m.snippet(r["text"].as_str()?))?
    };
    Some(json!({ "kind": "chat", "id": id, "title": title, "snippet": snippet, "archived": meta["archived"] }))
}

/// A regular file under a run folder, reached through no symlink (the folder is in a repo anyone may have written):
/// a FIFO would hold the search for good, a link would show text from elsewhere.
fn run_file(space: &Path, rel: &str) -> Option<fs::File> {
    let mut at = space.to_path_buf();
    for c in Path::new(rel).components() {
        at.push(c);
        fs::symlink_metadata(&at).ok().filter(|m| !m.file_type().is_symlink())?;
    }
    fs::symlink_metadata(&at).ok().filter(|m| m.file_type().is_file())?;
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW | libc::O_NONBLOCK);   // swapped in since the check
    o.open(&at).ok().filter(|f| f.metadata().is_ok_and(|m| m.is_file()))
}

/// The first match in a run's brief, plan, notes or log (the first 4 MB of each file, the first 20 logs), until `late`.
fn run_hit(space: &Path, project: &str, m: &Matcher, late: &dyn Fn() -> bool) -> Option<Value> {
    use std::io::Read as _;
    let read = |rel: &str| {
        let mut b = Vec::new();
        (!late()).then_some(())?;
        run_file(space, rel)?.take(SEARCH_FILE).read_to_end(&mut b).ok().map(|_| String::from_utf8_lossy(&b).into_owned())
    };
    let docs = read("documents/features.json").and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(json!({}));
    let plan = docs["features"].as_array().into_iter().flatten().filter_map(|f| f["description"].as_str()).collect::<Vec<_>>().join("\n");
    let mut logs: Vec<String> = fs::read_dir(space.join("sessions")).into_iter().flatten().flatten()
        .map(|e| format!("sessions/{}/records.jsonl", e.file_name().to_string_lossy())).collect();
    logs.sort();
    logs.truncate(LOGS_MAX);
    let (place, snippet) = [("brief", docs["brief"].as_str().map(str::to_string)), ("plan", Some(plan)), ("notes", read("documents/notes.md"))]
        .into_iter().find_map(|(w, text)| Some((w, m.snippet(&text?)?)))
        .or_else(|| logs.iter().filter_map(|p| read(p)).find_map(|log| log.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find_map(|r| m.snippet(r["text"].as_str().or(r["detail"].as_str())?)).map(|s| ("log", s))))?;
    let name = space.file_name().unwrap_or_default().to_string_lossy();
    Some(json!({ "kind": "run", "id": space.to_string_lossy(), "title": name, "project": project, "where": place, "snippet": snippet }))
}

/// A new chat with this chat's thread. Its next turn continues the agent session in a new one
/// (`fork` in meta.json), so the two chats go on separately. Returns the new id.
#[tauri::command(async)]
pub fn fork_chat(id: String) -> Result<String, String> {
    fork_in(&chats_root(), &id)
}

pub(crate) fn fork_in(root: &Path, id: &str) -> Result<String, String> {
    let dir = chat_dir(root, id)?;
    let _guard = state_lock();
    if busy(&dir) {
        return Err("wait for the turn to end, then fork".into());
    }
    copy_chat(root, &dir, " (fork)", false, true, None)
}

/// A copy of the chat in `dir` under a new id: its meta (title + `title_suffix`, its session forked on the next turn)
/// and its messages, with its pictures and attached files when `files`. The copy names the chat as its `parent` and
/// where it branches off (`parent_at`: `at`, else after the last message). The caller holds `state_lock()`.
fn copy_chat(root: &Path, dir: &Path, title_suffix: &str, archived: bool, files: bool, at: Option<usize>) -> Result<String, String> {
    let mut meta = read_json(&dir.join("meta.json")).filter(Value::is_object).ok_or("no such chat")?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let (mut n, mut to) = (now, PathBuf::new());
    while to.as_os_str().is_empty() || to.exists() {
        to = root.join(format!("{n:x}"));
        n += 1;
    }
    let new = to.file_name().unwrap().to_string_lossy().into_owned();
    let m = meta.as_object_mut().unwrap();
    let title = m.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()).unwrap_or("chat").to_string();
    let forks = m.get("session_id").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
    m.insert("parent".into(), json!(dir.file_name().unwrap_or_default().to_string_lossy()));
    m.insert("id".into(), json!(new));
    m.insert("title".into(), json!(format!("{title}{title_suffix}")));
    m.insert("fork".into(), json!(forks));
    m.insert("updated".into(), json!(""));
    if archived {
        m.insert("archived".into(), json!(true));
    } else {
        m.remove("archived");
    }
    m.remove("worktree"); // the copy works in the same folder; the worktree stays the first chat's to clean up
    m.remove("loop"); // a copy never runs the chat's loop or uses the computer by itself
    m.remove("computer");
    m.remove("imported_session"); // a second import of the session opens the chat it made, not a copy of it
    m.remove("imported_from");
    fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    // the copy has its own pictures and files, and its thread names them: deleting the first chat loses nothing
    let named = |d: &Path| format!("{}/", crate::wsl::to_wsl(&d.to_string_lossy()));   // as the engine writes them
    let (from, into) = (named(dir), named(&to));
    let mut msgs = read_messages(dir);
    meta["parent_at"] = json!(at.unwrap_or(msgs.len()).min(msgs.len()));
    for m in &mut msgs {
        for k in ["images", "attachments"] {
            for p in m.get_mut(k).and_then(Value::as_array_mut).into_iter().flatten() {
                if let Some(rest) = p.as_str().and_then(|s| s.strip_prefix(&from)) {
                    *p = json!(format!("{into}{rest}"));
                }
            }
        }
    }
    let copied = fs::write(to.join("meta.json"), serde_json::to_string_pretty(&meta).unwrap())
        .and_then(|_| ["images", "attachments"].into_iter().filter(|_| files).try_for_each(|sub| copy_files(&dir.join(sub), &to.join(sub))))
        .map_err(|e| e.to_string())
        .and_then(|_| write_messages(&to, &msgs));
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(&to);
        return Err(format!("could not copy the chat: {e}"));
    }
    crate::tracks::note_fork(&state_dir(), &meta, &new);
    Ok(new)
}

/// The plain files of `from` (no folder: nothing to copy) into `to`: linked, so a chat with many pictures copies at
/// once under the lock, and deleting one chat keeps the other's. Copied where the disk cannot link.
fn copy_files(from: &Path, to: &Path) -> std::io::Result<()> {
    let Ok(entries) = fs::read_dir(from) else { return Ok(()) };
    fs::create_dir_all(to)?;
    for e in entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
        let to = to.join(e.file_name());
        fs::hard_link(e.path(), &to).or_else(|_| fs::copy(e.path(), &to).map(|_| ()))?;
    }
    Ok(())
}

/// Go back to just before one of your messages: it and everything after it leave the thread, and the
/// agent's next turn continues from the same point. claude continues its session from the message
/// before (in a new session); an engine that cannot gets the kept messages as text in a fresh session.
/// Changed files stay as they are. What the rewind drops beyond the message itself stays in an archived copy of the
/// chat. Returns the message's text, to edit and send again.
#[tauri::command(async)]
pub fn rewind_chat(id: String, index: usize) -> Result<String, String> {
    rewind_in(&chats_root(), &id, index)
}

pub(crate) fn rewind_in(root: &Path, id: &str, index: usize) -> Result<String, String> {
    let dir = chat_dir(root, id)?;
    let _guard = state_lock();
    if busy(&dir) {
        return Err("wait for the turn to end, then rewind".into());
    }
    let msgs = read_messages(&dir);
    let text = match msgs.get(index) {
        Some(m) if event(m) == Some("user") => m["text"].as_str().unwrap_or("").to_string(),
        _ => return Err("pick one of your messages".into()),
    };
    let mut cut = index;
    while cut > 0 && event(&msgs[cut - 1]) == Some("turn_start") {
        cut -= 1;
    }
    let kept = &msgs[..cut];
    let meta = read_json(&dir.join("meta.json")).ok_or("no such chat")?;
    // the message itself comes back to the composer; anything more (replies, tool calls, later turns) is kept
    if msgs[cut..].iter().any(|m| !matches!(event(m), Some("user") | Some("turn_start"))) {
        copy_chat(root, &dir, " (before rewind)", true, true, Some(cut))?;
    }
    let claude = meta["engine"] == "claude-code";
    let at = kept.iter().rev().filter(|m| event(m) == Some("turn_done")).find_map(|m| m["at"].as_str());
    let earlier = kept.iter().any(|m| event(m) == Some("user"));
    update_meta(&dir, |m| {
        for k in ["fork", "resume_at", "seed"] {
            m.remove(k);
        }
        let resumable = claude && earlier && m.get("session_id").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
        match at.filter(|_| resumable) {
            Some(at) => { m.insert("resume_at".into(), json!(at)); }
            None => {
                m.insert("session_id".into(), json!(""));
                if earlier {
                    m.insert("seed".into(), json!(format!(
                        "The earlier messages of this conversation (it continues in a new session):\n\n{}", transcript(kept))));
                }
            }
        }
    })?;
    write_messages(&dir, kept)?;
    Ok(text)
}

/// Your messages and the agent's replies as plain text, the last part only.
fn transcript(msgs: &[Value]) -> String {
    let mut s = String::new();
    for m in msgs {
        let who = match event(m) { Some("user") => "User", Some("agent_message") => "Agent", _ => continue };
        s += &format!("{who}: {}\n\n", m["text"].as_str().unwrap_or(""));
    }
    let n = s.chars().count();
    if n > SEED_CHARS { s.chars().skip(n - SEED_CHARS).collect() } else { s }
}

/// Compact the conversation, hand it off to a new chat (with `to_engine` and `to_model`), or draft a skill
/// from it (a read-only call; the draft comes back as a notice to review), as one turn of the thread run by the engine.
#[tauri::command(async)]
pub fn chat_tool(id: String, tool: String, engine: String, model: Option<String>, to_engine: Option<String>,
                 to_model: Option<String>, to_cwd: Option<String>, home_override: Option<String>) -> Result<(), String> {
    if !matches!(tool.as_str(), "compact" | "handoff" | "skill" | "recap" | "context") {
        return Err(format!("unknown chat tool {tool}"));
    }
    // /cwd: the hand-off's new chat works in another folder, resolved against this chat's own
    let to_cwd = match to_cwd.filter(|s| !s.is_empty() && tool == "handoff") {
        Some(typed) => {
            let meta = read_json(&chat_dir(&chats_root(), &id)?.join("meta.json")).unwrap_or_default();
            let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
            let folder = handoff_folder(meta["cwd"].as_str().unwrap_or(""), &typed, &home)?;
            // the new chat's folder becomes known: known already, or picked; kept as it was resolved
            Some(crate::permissions::new_folder(&folder)?)
        }
        None => None,
    };
    let home = crate::engine_home_of(home_override)?;
    let mut cmd = crate::engine_py(&home);
    // `--x=value`: a value that starts with "-" is never read as an option
    cmd.arg("chat").arg(format!("--tool={tool}")).arg(format!("--engine={engine}"));
    // its cost counts toward a track's budget like a turn's, so it is capped like one
    let meta = read_json(&chat_dir(&chats_root(), &id)?.join("meta.json")).unwrap_or_default();
    if let Some(left) = crate::tracks::chat_budget(&crate::state_dir(), &chats_root(), &meta)? {
        cmd.arg(format!("--max-usd={left:.4}"));
    }
    for (flag, v) in [("--model", model), ("--to-engine", to_engine), ("--to-model", to_model), ("--to-cwd", to_cwd)] {
        if let Some(v) = v.filter(|s| !s.is_empty()) {
            cmd.arg(format!("{flag}={v}"));
        }
    }
    launch_chat(cmd, &chats_root(), &id, String::new(), true)
}

/// The folder `/cwd <typed>` names: `~/x` under `home`, a relative path under `base`; it must be a folder.
pub(crate) fn handoff_folder(base: &str, typed: &str, home: &Path) -> Result<String, String> {
    let p = match typed.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if typed == "~" => home.to_path_buf(),
        None => Path::new(base).join(typed),   // an absolute `typed` replaces `base`
    };
    p.canonicalize().ok().filter(|p| p.is_dir()).map(|p| p.to_string_lossy().into_owned())
        .ok_or_else(|| format!("no such folder: {typed}"))
}

/// Send a message into the running turn. The engine feeds `<chat>/steer/` to a CLI that can take a message
/// mid-turn (claude); one that arrives too late is dropped there, and the app sends it as the next turn.
#[tauri::command(async)]
pub fn steer_chat(id: String, text: String) -> Result<(), String> {
    steer_in(&chats_root(), &id, &text)
}

pub(crate) fn steer_in(root: &Path, id: &str, text: &str) -> Result<(), String> {
    let dir = chat_dir(root, id)?;
    let _guard = state_lock();
    if !busy(&dir) {
        return Err("the turn has ended".into());
    }
    write_steer(&dir, text)
}

/// The claude agent profile a chat runs as (empty: none). The name follows the CLI's rule, so it never reads as an option.
#[tauri::command]
pub fn set_chat_agent(id: String, agent: String) -> Result<(), String> {
    set_agent_in(&chats_root(), &id, &agent)
}

pub(crate) fn set_agent_in(root: &Path, id: &str, agent: &str) -> Result<(), String> {
    if !agent.is_empty() && !crate::skills::valid_name(agent) {
        return Err("not an agent name".into());
    }
    let dir = chat_dir(root, id)?;
    update_meta(&dir, |m| { if agent.is_empty() { m.remove("agent"); } else { m.insert("agent".into(), json!(agent)); } })
}

/// Stop one subagent (or background task) of the running turn by its task id; the engine passes it on to the CLI.
#[tauri::command(async)]
pub fn stop_subagent(id: String, task: String) -> Result<(), String> {
    stop_task_in(&chats_root(), &id, &task)
}

pub(crate) fn stop_task_in(root: &Path, id: &str, task: &str) -> Result<(), String> {
    if task.is_empty() || task.len() > 64 || !task.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("bad task id".into());
    }
    let dir = chat_dir(root, id)?;
    let _guard = state_lock();
    if !busy(&dir) {
        return Err("the turn has ended".into());
    }
    write_steer_value(&dir, &json!({ "stop_task": task }))
}

fn write_steer(dir: &Path, text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("nothing to send".into());
    }
    write_steer_value(dir, &json!({ "text": text }))
}

pub(crate) fn write_steer_value(dir: &Path, v: &Value) -> Result<(), String> {
    let n = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    crate::desk::files::put(dir, "steer", &format!("{n}.json"), v.to_string().as_bytes())
}

fn side_busy(dir: &Path) -> bool {
    read_pid(&dir.join("side.pid")).is_some_and(engine_alive)
}

/// A side question is running at a level that can edit (`side.level`, written as it starts; none known: it may).
pub(crate) fn side_acts(dir: &Path) -> bool {
    side_busy(dir) && !fs::read_to_string(dir.join("side.level")).is_ok_and(|l| l.trim() == "off")
}

fn side_records(dir: &Path) -> Vec<Value> {
    fs::read_to_string(dir.join("side.jsonl")).unwrap_or_default().lines()
        .filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Ask a question beside the thread: read only, from a fork of the chat's session, recorded in
/// `<chat>/side.jsonl` and never in the thread (practorum/chat.py `side_question`). One at a time per chat.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn side_chat(id: String, question: String, engine: String, model: Option<String>, home_override: Option<String>,
                 attachments: Option<Vec<String>>, allow_secrets: Option<String>, autonomy: Option<String>) -> Result<(), String> {
    let dir = chat_dir(&chats_root(), &id)?;
    if question.trim().is_empty() {
        return Err("ask a question".into());
    }
    if !dir.join("meta.json").is_file() {
        return Err("no such chat".into());
    }
    let env = crate::engine_env(Some(&dir));
    // a question in a track's chat is capped like a turn; read before the lock, which it takes itself
    let meta = read_json(&dir.join("meta.json")).unwrap_or_default();
    let left = crate::tracks::chat_budget(&state_dir(), &chats_root(), &meta)?;
    let _guard = state_lock();
    if side_busy(&dir) {
        return Err("wait for the answer, or stop it".into());
    }
    let home = crate::engine_home_of(home_override)?;
    let level = side_level(&state_dir(), &dir, &autonomy.unwrap_or_default(), busy(&dir))?;
    let mut cmd = side_command(&dir, &state_dir(), &home, &engine, model, &level, &attachments.unwrap_or_default(), allow_secrets.as_deref(), left)?;
    fs::write(dir.join("side.level"), &level).map_err(|e| e.to_string())?;
    cmd.arg("--store").arg(chats_root()).arg("--id").arg(&id).arg("--message").arg("-");
    spawn_engine(cmd, &dir, "side.pid", Some(question), env)
}

/// The level a side question acts at: the chat's `autonomy`, but read only while the chat's own turn works in the folder
/// (two agents never edit at once). A folder nobody decided on yet asks "Trust this folder?" as the chat's first turn
/// does (Err(ASK…)); an untrusted one is marked in the chat, as its first turn does, so the engine runs it restricted.
fn side_level(state: &Path, dir: &Path, autonomy: &str, busy: bool) -> Result<String, String> {
    let meta = read_json(&dir.join("meta.json")).unwrap_or(json!({}));
    let was = meta["untrusted"].as_bool().unwrap_or(false);
    if crate::permissions::chat_untrusted_in(state, meta["cwd"].as_str().unwrap_or(""), was)? && !was {
        update_meta(dir, |m| { m.insert("untrusted".into(), json!(true)); })?;
    }
    Ok(if busy { "off".into() } else { autonomy.to_string() })
}

/// The side question's engine command, at the chat's `autonomy` (always sent: an unknown one is read only). Its
/// attachments pass the same guard as the chat's (kinds, sizes, the secret scan) and are copied into the chat first.
#[allow(clippy::too_many_arguments)]
fn side_command(dir: &Path, state: &Path, home: &Path, engine: &str, model: Option<String>, autonomy: &str, attachments: &[String],
                allow_secrets: Option<&str>, max_usd: Option<f64>) -> Result<std::process::Command, String> {
    let files = crate::copy_attachments(dir, state, attachments, allow_secrets)?;
    let level = if ["off", "low", "medium", "high", "full"].contains(&autonomy) { autonomy } else { "off" };
    let mut cmd = crate::engine_py(home);
    cmd.arg("chat").arg("--side").arg(format!("--engine={engine}")).arg(format!("--autonomy={level}"));
    if let Some(m) = model.filter(|s| !s.is_empty()) {
        cmd.arg(format!("--model={m}"));
    }
    for f in files {
        cmd.arg("--attach").arg(f);
    }
    if let Some(left) = max_usd {
        cmd.arg(format!("--max-usd={left:.4}"));
    }
    Ok(cmd)
}

/// The side chat's records, and whether an answer is on its way.
#[tauri::command(async)]
pub fn read_side(id: String) -> Result<Value, String> {
    let dir = chat_dir(&chats_root(), &id)?;
    let _guard = state_lock();
    let running = side_busy(&dir);
    Ok(json!({ "records": side_records(&dir), "running": running }))
}

/// Continue a chat's side conversation as a chat of its own: a copy of the chat whose thread is the side conversation
/// and whose next turn forks the side session (the side chat in the first chat goes on unchanged). Returns the new id.
#[tauri::command(async)]
pub fn side_to_chat(id: String) -> Result<String, String> {
    side_to_chat_in(&chats_root(), &id)
}

pub(crate) fn side_to_chat_in(root: &Path, id: &str) -> Result<String, String> {
    let dir = chat_dir(root, id)?;
    let _guard = state_lock();
    if side_busy(&dir) {
        return Err("wait for the answer, or stop it".into());
    }
    let recs = side_records(&dir);
    let session = recs.iter().rev().filter(|r| event(r) == Some("turn_done"))
        .find_map(|r| r["session"].as_str().filter(|s| !s.is_empty()).map(str::to_string))
        .ok_or("ask a side question first")?;
    let new = copy_chat(root, &dir, " (side chat)", false, false, None)?;   // its thread is the side one: no pictures of the first
    let nd = root.join(&new);
    let done = write_messages(&nd, &recs).and_then(|_| update_meta(&nd, |m| {
        m.insert("session_id".into(), json!(session));
        m.insert("fork".into(), json!(true));
        m.insert("resume_at".into(), json!(""));
    }));
    if let Err(e) = done {
        let _ = fs::remove_dir_all(&nd);
        return Err(e);
    }
    Ok(new)
}

/// Stop the side answer on its way; with `clear`, also start the side chat over.
#[tauri::command(async)]
pub fn stop_side(id: String, clear: bool) -> Result<(), String> {
    stop_side_in(&chat_dir(&chats_root(), &id)?, clear)
}

fn stop_side_in(dir: &Path, clear: bool) -> Result<(), String> {
    let _guard = state_lock();
    stop_engine(&dir.join("side.pid"), 200);
    let p = dir.join("side.jsonl");
    if clear {
        return match fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    if side_records(dir).last().is_some_and(|m| event(m) != Some("turn_done")) {
        use std::io::Write;
        let mut f = fs::OpenOptions::new().append(true).open(&p).map_err(|e| e.to_string())?;
        f.write_all(format!("{}\n", json!({"event": "turn_done", "stopped": true})).as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// How many files a folder's git status lists (0 when it is not a git repo).
pub(crate) fn changed_count(dir: &Path) -> usize {
    // git() never runs a repo's fsmonitor, so this is safe in someone else's checkout
    git(dir, &["status", "--porcelain", "-z"]).map(|s| s.split('\0').filter(|x| !x.is_empty()).count()).unwrap_or(0)
}

/// How many files the chat's folder has changed (its Changes button shows the number).
#[tauri::command(async)]
pub fn git_changed_count(cwd: String) -> Result<usize, String> {
    crate::permissions::known(&cwd)?;
    git_dir(&cwd).map(|d| changed_count(&d))
}

/// Up to three starter ideas for a new chat in `dir`, the most useful first: review uncommitted work, write the PR text
/// for a branch ahead of the default one, run the tests (a toolchain file is there), explain the repo, automate work.
pub(crate) fn ideas_in(dir: &Path) -> Vec<&'static str> {
    let mut out = Vec::new();
    if git(dir, &["rev-parse", "--is-inside-work-tree"]).is_ok() {
        if changed_count(dir) > 0 {
            out.push("review");
        }
        let ahead = default_branch(dir).ok()
            .and_then(|b| git(dir, &["rev-list", "--count", &format!("{b}..HEAD")]).ok())
            .and_then(|n| n.trim().parse::<u32>().ok()).unwrap_or(0);
        if ahead > 0 {
            out.push("pr");
        }
    }
    if ["package.json", "Cargo.toml", "pyproject.toml", "setup.py"].iter().any(|f| dir.join(f).is_file()) {
        out.push("tests");
    }
    out.extend(["explain", "automate"]);
    out.truncate(3);
    out
}

/// Starter ideas for an empty chat working in `cwd` (ids the app turns into text).
#[tauri::command(async)]
pub fn starter_ideas(cwd: String) -> Result<Vec<String>, String> {
    crate::permissions::known(&cwd)?;
    let dir = Path::new(&cwd);
    if !dir.is_dir() {
        return Err("no such folder".into());
    }
    Ok(ideas_in(dir).into_iter().map(String::from).collect())
}

/// Your own slash commands: `~/.practorum/commands/<name>.md`. The file's text is the prompt; `$ARGUMENTS`
/// in it stands for what you type after the command.
#[tauri::command(async)]
pub fn list_commands() -> Vec<Value> {
    commands_in(&PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".practorum").join("commands"))
}

pub(crate) fn commands_in(dir: &Path) -> Vec<Value> {
    let mut out: Vec<Value> = fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let p = e.path();
        if p.extension()? != "md" {
            return None;
        }
        let name = p.file_stem()?.to_str()?.to_string();
        let ok = (1..=40).contains(&name.len()) && name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'));
        let meta = fs::metadata(&p).ok()?;   // follows a link: what the file holds is what counts
        if !ok || !meta.is_file() || meta.len() > COMMAND_BYTES {
            return None;
        }
        let body = fs::read_to_string(&p).ok()?.trim().to_string();
        let about: String = body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(80).collect();
        Some(json!({ "name": name, "body": body, "description": about }))
    }).collect();
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    out
}

/// Where a chat works, chosen before its first message: on a new branch of its folder (`branch`), or in its own
/// worktree on a new branch under `<repo>/.practorum/chat-<id>` (`worktree`), set up with a worktree profile of the
/// repo (`profile`; none: its default) like a run's. Returns the chat's folder and branch.
#[tauri::command(async)]
pub fn chat_workspace(id: String, mode: String, profile: Option<String>, home_override: Option<String>) -> Result<Value, String> {
    let mut out = workspace_in(&chats_root(), &id, &mode)?;
    if (mode == "worktree" || mode.starts_with("existing:")) && let (Some(cwd), Some(wt)) = (out["cwd"].as_str(), out["worktree"].as_str()) {
        crate::worktrees::enforce_limit(cwd);   // a new worktree may put the repo over its limit
        let home = crate::engine_home_of(home_override)?;
        setup_worktree(&home, &state_dir(), Path::new(wt), profile.as_deref().unwrap_or(""))
            .map_err(|e| format!("the worktree is ready on {}, but {e}", out["branch"].as_str().unwrap_or("its branch")))?;
        // the profile's prompt goes before the chat's first message (the app adds it when that is sent)
        let repo = Path::new(wt).parent().and_then(Path::parent).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
        let prompt = crate::worktrees::profile_prompt(&state_dir(), &repo, profile.as_deref().unwrap_or(""));
        if !prompt.is_empty() {
            update_meta(&chat_dir(&chats_root(), &id)?, |m| { m.insert("profile_prompt".into(), json!(prompt)); })?;
            out["prompt"] = json!(prompt);
        }
    }
    Ok(out)
}

/// Copy files and run a worktree setup profile ("" the repo's default) in a chat's new worktree, through the engine
/// (practorum/worker.py setup_worktree, sandboxed to the worktree).
fn setup_worktree(home: &Path, state: &Path, wt: &Path, profile: &str) -> Result<(), String> {
    let repo = wt.parent().filter(|f| f.ends_with(".practorum")).and_then(Path::parent).ok_or("not a chat worktree")?;
    let mut cmd = practorum_py(home);
    cmd.env("PRACTORUM_STATE", state).arg("worktree-setup")
        .arg(format!("--repo={}", repo.display())).arg(format!("--worktree={}", wt.display()));
    if !profile.is_empty() {
        cmd.arg(format!("--profile={profile}"));   // one argument: a name can never pass for a flag
    }
    let out = cmd.no_grants().output().map_err(|e| format!("its setup could not start: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    Err(format!("its setup failed: {}", err.trim().lines().last().unwrap_or("")))
}

pub(crate) fn workspace_in(root: &Path, id: &str, mode: &str) -> Result<Value, String> {
    let dir = chat_dir(root, id)?;
    let _guard = state_lock();
    let meta = read_json(&dir.join("meta.json")).filter(Value::is_object).ok_or("no such chat")?;
    if read_messages(&dir).iter().any(|m| event(m) == Some("user")) || meta.get("branch").is_some() {
        return Err("this chat has started: it keeps its folder".into());
    }
    let cwd = git_dir(meta.get("cwd").and_then(Value::as_str).unwrap_or(""))?.canonicalize().map_err(|e| e.to_string())?;
    let top = PathBuf::from(git(&cwd, &["rev-parse", "--show-toplevel"])?.trim()).canonicalize().map_err(|e| e.to_string())?;
    // `existing:<branch>`: its own worktree on a local branch that already exists (git refuses one checked out elsewhere)
    let existing = mode.strip_prefix("existing:");
    if let Some(b) = existing {
        if !crate::valid_ref(b) || git(&cwd, &["rev-parse", "--verify", "-q", &format!("refs/heads/{b}")]).is_err() {
            return Err(format!("no branch {b} here"));
        }
    }
    let branch = existing.map(String::from).unwrap_or_else(|| format!("practorum/chat-{id}"));
    let mode = if existing.is_some() { "worktree" } else { mode };
    let (folder, worktree) = match mode {
        "branch" => {
            git(&cwd, &["switch", "-c", &branch])?; // uncommitted changes come along
            (cwd.clone(), None)
        }
        "worktree" => {
            let wt = practorum_folder(&top)?.join(format!("chat-{id}"));
            // like a run's folder (practorum/space.py ignore_folder): `.practorum` keeps itself out of git
            // create_new: never through a link a repo ships there (a dangling one would have the write land elsewhere)
            match fs::OpenOptions::new().write(true).create_new(true).open(top.join(".practorum/.gitignore")) {
                Ok(mut f) => std::io::Write::write_all(&mut f, b"*\n").map_err(|e| e.to_string())?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.to_string()),
            }
            if existing.is_some() {
                git(&top, &["worktree", "add", &wt.to_string_lossy(), &branch])?;
            } else {
                git(&top, &["worktree", "add", "-b", &branch, &wt.to_string_lossy()])?;
            }
            // a chat in a subfolder of the repo works in the same subfolder of the worktree
            (wt.join(cwd.strip_prefix(&top).unwrap_or(Path::new(""))), Some(wt))
        }
        _ => return Err("work in place, on a new branch or in an own worktree".into()),
    };
    let folder = folder.to_string_lossy().into_owned();
    update_meta(&dir, |m| {
        m.insert("cwd".into(), json!(folder));
        m.insert("branch".into(), json!(branch));
        if let Some(wt) = &worktree {
            m.insert("worktree".into(), json!(wt.to_string_lossy()));
        }
    })?;
    let mut out = json!({ "cwd": folder, "branch": branch });
    if let Some(wt) = worktree {
        out["worktree"] = json!(wt.to_string_lossy());
    }
    Ok(out)
}

/// Before a chat is deleted: remove its own worktree, but only when it holds no uncommitted work (its branch,
/// with any commits, stays). Returns why it was kept, if it was.
pub(crate) fn drop_worktree(dir: &Path) -> Option<String> {
    let wt = read_json(&dir.join("meta.json"))?.get("worktree")?.as_str()?.to_string();
    let path = Path::new(&wt);
    if !path.is_dir() {
        return None;
    }
    // a fork (or a "before rewind" copy) works in the same folder: it stays theirs
    let id = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if let Some(other) = dir.parent().and_then(|root| chats_in(root, path, &id).into_iter().next()) {
        return Some(format!("Kept the worktree {wt}: chat {} works in it", other.file_name().unwrap_or_default().to_string_lossy()));
    }
    let ours = path.parent().and_then(Path::file_name).is_some_and(|n| n == ".practorum")
        && path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("chat-"));
    if !ours {
        return Some(format!("Kept the folder {wt}: it is not a chat worktree"));
    }
    match git(path, &["status", "--porcelain", "--untracked-files=all"]) {
        Ok(s) if s.trim().is_empty() => { crate::worktrees::cleanup_chat_worktree(path); git(path, &["worktree", "remove", &wt]).err() }
            .map(|e| format!("Kept the worktree {wt}: {e}")),
        Ok(_) => Some(format!("Kept the worktree {wt}: it has uncommitted changes")),
        Err(e) => Some(format!("Kept the worktree {wt}: {e}")),
    }
}

/// Switch a started chat's folder to another local branch. Uncommitted work is kept first: in a stash (`stash`) or in
/// a "WIP" commit on the branch it leaves (`wip`). Refused while the chat, or another chat in the same folder, runs
/// (a stash would sweep that chat's edits away). Returns {branch, kept}.
#[tauri::command(async)]
pub fn chat_switch_branch(id: String, branch: String, keep: String) -> Result<Value, String> {
    switch_branch_in(&chats_root(), &id, &branch, &keep)
}

pub(crate) fn switch_branch_in(root: &Path, id: &str, branch: &str, keep: &str) -> Result<Value, String> {
    let dir = chat_dir(root, id)?;
    if !matches!(keep, "stash" | "wip") {
        return Err("keep uncommitted work in a stash or a WIP commit".into());
    }
    let _guard = state_lock();   // no chat's turn starts while the folder switches (launch_chat takes it too)
    if works(&dir) {
        return Err("the chat is working: stop it or wait, then switch".into());
    }
    let meta = read_json(&dir.join("meta.json")).filter(Value::is_object).ok_or("no such chat")?;
    let cwd = git_dir(meta.get("cwd").and_then(Value::as_str).unwrap_or(""))?;
    if !crate::valid_ref(branch) || git(&cwd, &["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}")]).is_err() {
        return Err(format!("no branch {branch} here"));
    }
    // the switch moves the whole work tree, and only it: a chat in another worktree under it (`.practorum/chat-*`) is not here
    let top = tree_of(&cwd);
    let others: Vec<String> = top.iter().flat_map(|t| chats_in(root, t, id)).filter(|d| works(d))
        .filter(|d| read_json(&d.join("meta.json")).and_then(|m| tree_of(Path::new(m["cwd"].as_str()?))) == top)
        .map(|d| d.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect();
    if !others.is_empty() {
        return Err(format!("other chats work in this folder ({}): wait for them or stop them, then switch", others.join(", ")));
    }
    if checked_out_elsewhere(&cwd)?.iter().any(|b| b == branch) {
        return Err(format!("{branch} is checked out in another worktree: git cannot switch this folder to it"));
    }
    let dirty = !git(&cwd, &["status", "--porcelain"])?.trim().is_empty();
    let kept = if !dirty {
        None
    } else if keep == "stash" {
        git(&cwd, &["stash", "push", "-u", "-q", "-m", &format!("practorum: chat {id} before switching to {branch}")])?;
        Some("stash")
    } else {
        git(&cwd, &["add", "-A"])?;
        git(&cwd, &["commit", "-q", "--no-verify", "-m", "WIP"])?;   // a hook must not stop, or change, the work being kept
        Some("wip")
    };
    if let Err(e) = git(&cwd, &["switch", "-q", branch]) {
        // the work comes back into the folder as it was, not left hidden in a stash or a WIP commit
        let back = match kept {
            Some("stash") => git(&cwd, &["stash", "pop", "-q", "--index"]),
            Some(_) => git(&cwd, &["reset", "-q", "HEAD~1"]),
            None => Ok(String::new()),
        };
        return Err(match (back, kept) {
            (Err(b), Some("stash")) => format!("{e}. Your uncommitted work could not be put back ({b}): it is in the stash (git stash list)"),
            (Err(b), _) => format!("{e}. Your uncommitted work is in the WIP commit on this branch ({b})"),
            _ => e,
        });
    }
    update_meta(&dir, |m| { m.insert("branch".into(), json!(branch)); })?;
    Ok(json!({ "branch": branch, "kept": kept }))
}

/// The local branches of a chat's folder, for its branch menu.
#[tauri::command(async)]
pub fn chat_branches(id: String) -> Result<Value, String> {
    let dir = chat_dir(&chats_root(), &id)?;
    let meta = read_json(&dir.join("meta.json")).filter(Value::is_object).ok_or("no such chat")?;
    let cwd = git_dir(meta.get("cwd").and_then(Value::as_str).unwrap_or(""))?;
    let current = git(&cwd, &["branch", "--show-current"]).unwrap_or_default().trim().to_string();
    Ok(json!({ "current": current, "branches": branches_in(&cwd)? }))
}

/// The local branches of `cwd`, newest first, without those another worktree has checked out (git switches to none
/// of them, and the app's chat worktrees hold every `practorum/chat-*` one).
fn branches_in(cwd: &Path) -> Result<Vec<String>, String> {
    let elsewhere = checked_out_elsewhere(cwd)?;
    Ok(git(cwd, &["for-each-ref", "--sort=-committerdate", "--count=50", "--format=%(refname:short)", "refs/heads/"])?
        .lines().map(str::trim).filter(|b| crate::valid_ref(b) && !elsewhere.iter().any(|e| e == b)).map(String::from).collect())
}

/// Branches checked out in a worktree other than the one `cwd` is in.
fn checked_out_elsewhere(cwd: &Path) -> Result<Vec<String>, String> {
    let real = |p: &str| Path::new(p).canonicalize().unwrap_or_else(|_| PathBuf::from(p));
    let top = real(git(cwd, &["rev-parse", "--show-toplevel"])?.trim());
    Ok(git(cwd, &["worktree", "list", "--porcelain"])?.split("\n\n")
        .filter(|block| block.lines().find_map(|l| l.strip_prefix("worktree ")).is_some_and(|p| real(p) != top))
        .filter_map(|block| block.lines().find_map(|l| l.strip_prefix("branch refs/heads/")).map(String::from)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-chat-tools-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_side_question_acts_only_in_a_folder_the_user_decided_on() {
        let (root, state, repo) = (tmp("side-trust"), tmp("side-trust-state"), tmp("side-trust-repo"));
        let cwd = repo.to_string_lossy().into_owned();
        let dir = chat(&root, "ab12", json!({"id": "ab12", "cwd": cwd}), &[]);
        let e = side_level(&state, &dir, "high", false).unwrap_err();
        assert_eq!(e, format!("{}{cwd}", crate::permissions::ASK), "nobody decided on the folder: ask, as the chat's first turn does");
        let level = |busy: bool| side_level(&state, &dir, "high", busy).unwrap();
        crate::permissions::set_trust_in(&state, &cwd, Some(true)).unwrap();
        assert_eq!(level(false), "high");
        assert_eq!(level(true), "off", "the chat's own turn works there");
        crate::permissions::set_trust_in(&state, &cwd, Some(false)).unwrap();
        assert_eq!(level(false), "high", "the engine keeps an untrusted folder restricted");
        assert_eq!(crate::read_json(&dir.join("meta.json")).unwrap()["untrusted"], json!(true), "as the chat's first turn marks it");
        let none = chat(&root, "cd34", json!({"id": "cd34", "cwd": ""}), &[]);
        assert_eq!(side_level(&state, &none, "low", false).unwrap(), "low", "no folder: nothing to trust");
    }

    #[test]
    fn a_side_question_takes_files_through_the_attachment_guard() {
        let (root, state, src) = (tmp("side-attach"), tmp("side-attach-state"), tmp("side-attach-src"));
        let dir = chat(&root, "ab12", json!({"id": "ab12", "engine": "claude-code"}), &[]);
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let (notes, pic) = (src.join("notes.txt"), src.join("a b.png"));
        fs::write(&notes, format!("key {}\n", ["ghp", "_", &"a1B2".repeat(9)].concat())).unwrap();
        fs::write(&pic, b"\x89PNG\r\n\x1a\n").unwrap();
        let args = |c: &std::process::Command| c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let e = side_command(&dir, &state, Path::new("/h"), "claude-code", None, "high", &[s(&pic), s(&notes)], None, None).unwrap_err();
        assert!(e.starts_with(crate::secretscan::STOP) && e.contains("notes.txt:1"), "{e}");
        assert!(!dir.join("attachments").exists(), "nothing is copied");
        let c = side_command(&dir, &state, Path::new("/h"), "claude-code", Some("m1".into()), "low", &[s(&pic)], None, Some(0.25)).unwrap();
        let a = args(&c);
        let at = a.iter().position(|x| x == "--attach").unwrap();
        assert_eq!(a[at + 1], s(&dir.join("attachments").join("a_b.png")), "a copy in the chat, with a plain name: {a:?}");
        assert!(a.contains(&"--side".to_string()) && a.contains(&"--model=m1".to_string()) && a.contains(&"--autonomy=low".to_string()));
        assert!(a.contains(&"--max-usd=0.2500".to_string()), "a track's chat asks within its budget: {a:?}");
        assert!(side_command(&dir, &state, Path::new("/h"), "claude-code", None, "off", &["/no/such.png".into()], None, None).is_err());
        for bad in ["", "max", "high; rm"] {   // the engine's own default is High: never left to it
            let c = side_command(&dir, &state, Path::new("/h"), "claude-code", None, bad, &[], None, None).unwrap();
            assert!(args(&c).contains(&"--autonomy=off".to_string()), "{bad}");
        }
    }

    fn chat(root: &Path, id: &str, meta: Value, records: &[Value]) -> PathBuf {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("meta.json"), meta.to_string()).unwrap();
        write_messages(&dir, records).unwrap();
        dir
    }

    fn turn(user: &str, reply: &str, at: Option<&str>) -> Vec<Value> {
        let done = match at { Some(a) => json!({"event": "turn_done", "at": a}), None => json!({"event": "turn_done"}) };
        vec![json!({"event": "turn_start"}), json!({"event": "user", "text": user}),
             json!({"event": "agent_message", "text": reply}), done]
    }

    #[test]
    fn archive_sets_and_clears_a_flag_in_meta() {
        let root = tmp("archive");
        let dir = chat(&root, "0a", json!({"id": "0a", "title": "t", "session_id": "s1"}), &[]);
        update_meta(&dir, |m| { m.insert("archived".into(), json!(true)); }).unwrap();
        let meta = read_json(&dir.join("meta.json")).unwrap();
        assert_eq!((meta["archived"].clone(), meta["session_id"].clone()), (json!(true), json!("s1")));
        update_meta(&dir, |m| { m.insert("archived".into(), json!(false)); }).unwrap();
        assert_eq!(read_json(&dir.join("meta.json")).unwrap()["archived"], json!(false));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "kept on disk, no temp file left");
        assert!(update_meta(&root.join("gone"), |_| {}).is_err());
        assert_eq!(archive_chat("../x".into(), true), Err("bad chat id".to_string()));
    }

    #[test]
    #[cfg(unix)]
    fn a_change_of_meta_is_never_written_through_a_link() {
        let root = tmp("meta-link");
        let dir = chat(&root, "0a", json!({"id": "0a"}), &[]);
        let mine = root.join("mine.txt");
        fs::write(&mine, "mine").unwrap();
        std::os::unix::fs::symlink(&mine, dir.join(format!("meta.json.{}.tmp", std::process::id()))).unwrap();
        update_meta(&dir, |m| { m.insert("archived".into(), json!(true)); }).unwrap();
        assert_eq!(fs::read_to_string(&mine).unwrap(), "mine");
        assert!(fs::symlink_metadata(dir.join("meta.json")).unwrap().is_file());
        assert_eq!(read_json(&dir.join("meta.json")).unwrap(), json!({"id": "0a", "archived": true}));
    }

    #[test]
    #[cfg(unix)]
    fn messages_are_never_written_through_a_link() {
        let root = tmp("messages-link");
        let dir = chat(&root, "0a", json!({"id": "0a"}), &[]);
        let mine = root.join("mine.txt");
        fs::write(&mine, "mine").unwrap();
        std::os::unix::fs::symlink(&mine, dir.join("messages.jsonl.tmp")).unwrap();
        write_messages(&dir, &[json!({"event": "x"})]).unwrap();
        assert_eq!(fs::read_to_string(&mine).unwrap(), "mine");
        assert!(fs::symlink_metadata(dir.join("messages.jsonl")).unwrap().is_file());
        assert_eq!(fs::read_to_string(dir.join("messages.jsonl")).unwrap(), "{\"event\":\"x\"}\n");
    }

    #[test]
    fn meta_changes_from_many_writers_are_all_kept_and_wait_for_the_engines_lock() {
        let root = tmp("meta-lock");
        let dir = chat(&root, "0a", json!({"id": "0a"}), &[]);
        let writers: Vec<_> = (0..8).map(|i| {
            let dir = dir.clone();
            std::thread::spawn(move || for j in 0..25 { update_meta(&dir, |m| { m.insert(format!("k{i}-{j}"), json!(j)); }).unwrap(); })
        }).collect();
        writers.into_iter().for_each(|w| w.join().unwrap());
        assert_eq!(read_json(&dir.join("meta.json")).unwrap().as_object().unwrap().len(), 1 + 8 * 25, "no change is lost");
        if cfg!(windows) { return }   // there the lock is a file: the next test
        // the engine (practorum/chat.py set_meta) holds the same lock on the chat's folder while it changes meta.json
        let held = fs::File::open(&dir).unwrap();
        held.lock().unwrap();
        let (d, done) = (dir.clone(), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let flag = done.clone();
        let w = std::thread::spawn(move || { update_meta(&d, |m| { m.insert("late".into(), json!(1)); }).unwrap(); flag.store(true, std::sync::atomic::Ordering::SeqCst); });
        std::thread::sleep(Duration::from_millis(200));
        assert!(!done.load(std::sync::atomic::Ordering::SeqCst), "it waits while the engine changes meta.json");
        drop(held);
        w.join().unwrap();
        assert_eq!(read_json(&dir.join("meta.json")).unwrap()["late"], 1);
    }

    #[test]
    fn the_windows_lock_file_lets_one_in_and_outlives_no_crash() {
        let root = tmp("meta-lock-file");
        let dir = chat(&root, "0a", json!({"id": "0a"}), &[]);
        let n = dir.join("n");
        fs::write(&n, "0").unwrap();
        let add = |dir: &Path, n: &Path| {
            let _l = LockFile::take(dir, LOCK_WAIT).unwrap();
            let v: u32 = fs::read_to_string(n).unwrap().parse().unwrap();
            fs::write(n, (v + 1).to_string()).unwrap();
        };
        std::thread::scope(|s| for _ in 0..6 { s.spawn(|| for _ in 0..20 { add(&dir, &n) }); });
        assert_eq!(fs::read_to_string(&n).unwrap(), "120");
        assert!(!dir.join("meta.lock").exists());
        fs::write(dir.join("meta.lock"), "").unwrap();   // its holder crashed
        assert!(LockFile::take(&dir, Duration::from_millis(50)).is_ok());
        assert!(LockFile::take(&root.join("none"), Duration::from_millis(50)).is_err());
    }

    #[test]
    fn search_finds_title_and_text_ignoring_case_and_stops_at_the_cap() {
        let root = tmp("search");
        chat(&root, "0a", json!({"title": "Fix the LOGIN page"}), &turn("hello", "ok", None));
        chat(&root, "0b", json!({"title": "other", "archived": true}),
             &turn("please look at the Login form and the long text around it", "done", None));
        chat(&root, "0c", json!({"title": "nothing"}), &[json!({"event": "tool_call", "detail": "login"})]);
        fs::create_dir_all(root.join("not-a-chat")).unwrap();
        fs::write(root.join("not-a-chat").join("meta.json"), r#"{"title":"login"}"#).unwrap();
        let hits = search_in(&root, "  login ", 50);
        let mut ids: Vec<_> = hits.iter().map(|h| h["id"].as_str().unwrap().to_string()).collect();
        ids.sort();
        assert_eq!(ids, ["0a", "0b"], "title and message text, not tool records or bad folders");
        let b = hits.iter().find(|h| h["id"] == "0b").unwrap();
        assert!(b["snippet"].as_str().unwrap().contains("Login form"), "{b}");
        assert_eq!(b["archived"], json!(true));
        assert_eq!(hits.iter().find(|h| h["id"] == "0a").unwrap()["snippet"], "");
        assert_eq!(search_in(&root, "LOGIN", 1).len(), 1, "capped");
        assert!(search_in(&root, "   ", 50).is_empty());
        assert!(search_in(&root, "absent", 50).is_empty());
    }

    #[test]
    fn search_reports_more_past_the_cap_and_continues_before_a_cursor() {
        let root = tmp("search-more");
        for id in ["0a", "0b", "0c"] {
            chat(&root, id, json!({"title": format!("login {id}")}), &[]);
        }
        let ids = |v: &Value| v["hits"].as_array().unwrap().iter().map(|h| h["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let first = search_page(&root, &[], "login", 2, None, Duration::MAX).unwrap();
        assert_eq!((ids(&first).len(), first["more"].clone()), (2, json!(true)), "{first}");
        let cursor = first["before"].as_str().unwrap();
        let rest = search_page(&root, &[], "login", 2, Some(cursor), Duration::MAX).unwrap();
        assert_eq!(rest["more"], json!(false), "{rest}");
        let mut all = [ids(&first), ids(&rest)].concat();
        all.sort();
        assert_eq!(all, ["0a", "0b", "0c"], "each chat once, ties in time included");
        let whole = search_page(&root, &[], "login", 3, None, Duration::MAX).unwrap();
        assert_eq!((ids(&whole).len(), whole["more"].clone()), (3, json!(false)), "the cap reached on the last one is not more");
        let timed = search_page(&root, &[], "login", 50, None, Duration::ZERO).unwrap();
        assert_eq!((ids(&timed).len(), timed["more"].clone()), (0, json!(true)), "out of time says so too");
        let resumed = search_page(&root, &[], "login", 50, timed["before"].as_str(), Duration::MAX).unwrap();
        assert_eq!(ids(&resumed).len(), 3, "and goes on from where it stopped: {resumed}");
    }

    #[test]
    fn search_finds_text_in_a_run_brief_and_accepts_regex() {
        let root = tmp("search-runs");
        let chats = root.join("chats");
        chat(&chats, "0a", json!({"title": "other"}), &turn("deploy the login page", "ok", None));
        let space = root.join("repo/.practorum/run-1");
        fs::create_dir_all(space.join("documents")).unwrap();
        fs::create_dir_all(space.join("sessions/orch")).unwrap();
        fs::write(space.join("documents/features.json"), json!({"brief": "Add a CSV export to the reports page",
            "features": [{"id": "f1", "description": "an export button"}]}).to_string()).unwrap();
        fs::write(space.join("sessions/orch/records.jsonl"),
                  format!("{}\nnot json\n", json!({"event": "agent_message", "text": "Ran the migration 0042 twice"}))).unwrap();
        let runs = vec![("web".to_string(), space.clone())];
        let find = |q: &str| search_page(&chats, &runs, q, 50, None, Duration::MAX).map(|v| v["hits"].as_array().unwrap().clone());
        let brief = find("csv EXPORT").unwrap();
        assert_eq!(brief.len(), 1, "{brief:?}");
        assert_eq!((&brief[0]["kind"], &brief[0]["id"], &brief[0]["project"], &brief[0]["title"], &brief[0]["where"]),
                   (&json!("run"), &json!(space.to_string_lossy()), &json!("web"), &json!("run-1"), &json!("brief")));
        assert!(brief[0]["snippet"].as_str().unwrap().contains("CSV export"), "{brief:?}");
        assert_eq!(find("export button").unwrap()[0]["where"], "plan");
        assert_eq!(find("/migration \\d{4}/").unwrap()[0]["where"], "log");
        let both = find("/LOGIN|reports/").unwrap();
        let mut kinds: Vec<_> = both.iter().map(|h| h["kind"].as_str().unwrap()).collect();
        kinds.sort();
        assert_eq!(kinds, ["chat", "run"], "chat and run hits in one list: {both:?}");
        assert!(find("/migration 9/").unwrap().is_empty());
        assert!(find("/(/").is_err(), "a broken pattern says so");
        assert!(find("/a{100000}{100000}/").is_err(), "a pattern too big to build is refused");
        assert!(find(&format!("/{}/", "a".repeat(300))).is_err(), "and a very long one");
        assert_eq!(find("/").unwrap().len(), 0, "a lone slash is text");
    }

    #[test]
    #[cfg(unix)]
    fn run_search_skips_fifos_and_symlinks_and_reads_a_capped_number_of_logs() {
        let root = tmp("search-traps");
        let space = root.join("repo/.practorum/run-1");
        fs::create_dir_all(space.join("documents")).unwrap();
        let secret = root.join("secret.txt");
        fs::write(&secret, json!({"brief": "the hidden password", "features": []}).to_string()).unwrap();
        std::os::unix::fs::symlink(&secret, space.join("documents/features.json")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(space.join("documents/notes.md")).status().unwrap().success());
        fs::create_dir_all(space.join("sessions/a")).unwrap();
        std::os::unix::fs::symlink(&secret, space.join("sessions/a/records.jsonl")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), space.join("sessions/b")).unwrap();
        fs::create_dir_all(root.join("elsewhere")).unwrap();
        fs::write(root.join("elsewhere/records.jsonl"), format!("{}\n", json!({"text": "the hidden password"}))).unwrap();
        // the last of many logs is past the cap
        for i in 0..LOGS_MAX + 5 {
            fs::create_dir_all(space.join(format!("sessions/s{i:03}"))).unwrap();
            let text = if i == LOGS_MAX + 4 { "far away word" } else { "nothing" };
            fs::write(space.join(format!("sessions/s{i:03}/records.jsonl")), format!("{}\n", json!({"text": text}))).unwrap();
        }
        let runs = vec![("web".to_string(), space.clone())];
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let find = |q: &str| search_page(&root.join("chats"), &runs, q, 50, None, SEARCH_TIME).unwrap()["hits"].as_array().unwrap().len();
            let _ = tx.send((find("hidden password"), find("far away word")));
        });
        let got = rx.recv_timeout(Duration::from_secs(5)).expect("the search returns, a FIFO never holds it");
        assert_eq!(got, (0, 0), "no text through a symlink, no log past the cap");
    }

    #[test]
    #[cfg(unix)]
    fn a_copy_of_a_chat_has_its_own_pictures_and_files() {
        let root = tmp("fork-images");
        let src = root.join("0a");
        let (img, att) = (src.join("images").join("t1-0.png"), src.join("attachments").join("notes.txt"));
        let msgs = [json!({"role": "user", "text": "see", "attachments": [att.to_string_lossy(), "/elsewhere/x.txt"]}),
                    json!({"event": "tool_result", "images": [img.to_string_lossy()]})];
        chat(&root, "0a", json!({"id": "0a", "title": "Pics"}), &msgs);
        fs::create_dir_all(img.parent().unwrap()).unwrap();
        fs::create_dir_all(att.parent().unwrap()).unwrap();
        fs::write(&img, "png").unwrap();
        fs::write(&att, "text").unwrap();
        let new = root.join(fork_in(&root, "0a").unwrap());
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;   // linked, not copied: a big chat forks at once
        assert_eq!(fs::metadata(&img).unwrap().ino(), fs::metadata(new.join("images/t1-0.png")).unwrap().ino());
        fs::remove_dir_all(&src).unwrap();   // the source chat deleted later
        let got = read_messages(&new);
        let (a, i) = (got[0]["attachments"][0].as_str().unwrap(), got[1]["images"][0].as_str().unwrap());
        assert_eq!((a, i), (&*new.join("attachments/notes.txt").to_string_lossy(), &*new.join("images/t1-0.png").to_string_lossy()));
        assert_eq!((fs::read_to_string(a).unwrap(), fs::read_to_string(i).unwrap()), ("text".into(), "png".into()));
        assert_eq!(got[0]["attachments"][1], "/elsewhere/x.txt", "a path outside the chat stays");
        assert_eq!(got[0]["text"], "see");
    }

    #[test]
    fn a_cwd_handoff_resolves_the_folder_and_refuses_a_missing_one() {
        let base = tmp("cwd");
        fs::create_dir_all(base.join("web")).unwrap();
        fs::write(base.join("f.txt"), "x").unwrap();
        let b = base.to_string_lossy().into_owned();
        let web = base.join("web").canonicalize().unwrap().to_string_lossy().into_owned();
        assert_eq!(handoff_folder(&b, "web", &base).unwrap(), web);
        assert_eq!(handoff_folder("/elsewhere", &base.join("web").to_string_lossy(), &base).unwrap(), web);
        assert_eq!(handoff_folder("/elsewhere", "~/web", &base).unwrap(), web);
        assert!(handoff_folder(&b, "missing", &base).unwrap_err().contains("no such folder"));
        assert!(handoff_folder(&b, "f.txt", &base).is_err());
    }

    #[test]
    fn fork_copies_the_thread_and_forks_the_session_on_the_next_turn() {
        let root = tmp("fork");
        let src = chat(&root, "0a", json!({"id": "0a", "title": "Plan", "engine": "codex", "session_id": "s1", "archived": true,
                                            "imported_session": "s1", "imported_from": "/x.jsonl"}), &turn("hi", "hello", None));
        let new = fork_in(&root, "0a").unwrap();
        assert!(valid_chat_id(&new) && new != "0a");
        let meta = read_json(&root.join(&new).join("meta.json")).unwrap();
        assert_eq!(meta["id"], json!(new));
        assert_eq!(meta["title"], "Plan (fork)");
        assert_eq!((meta["session_id"].clone(), meta["fork"].clone()), (json!("s1"), json!(true)));
        assert!(meta.get("archived").is_none());
        assert!(meta.get("imported_session").is_none() && meta.get("imported_from").is_none(),
                "only the imported chat opens when its session is imported again");
        assert_eq!(read_messages(&root.join(&new)), read_messages(&src));
        assert_eq!(read_json(&src.join("meta.json")).unwrap()["session_id"], "s1", "the parent is untouched");
        chat(&root, "0b", json!({"title": "new", "session_id": ""}), &[]);
        let fresh = fork_in(&root, "0b").unwrap();
        assert_eq!(read_json(&root.join(fresh).join("meta.json")).unwrap()["fork"], json!(false), "no session yet");
        assert!(fork_in(&root, "0c").is_err());
        assert_eq!(fork_in(&root, "../0a"), Err("bad chat id".to_string()));
    }

    #[test]
    fn rewind_drops_the_message_and_what_follows_and_resumes_before_it() {
        let root = tmp("rewind");
        let mut recs = turn("one", "first", Some("u1"));
        recs.extend(turn("two", "second", Some("u2")));
        recs.extend(turn("three", "third", Some("u3")));
        let dir = chat(&root, "0a", json!({"engine": "claude-code", "session_id": "s1", "seed": "old"}), &recs);
        assert_eq!(rewind_in(&root, "0a", 2), Err("pick one of your messages".to_string()));
        assert_eq!(rewind_in(&root, "0a", 99), Err("pick one of your messages".to_string()));
        assert_eq!(rewind_in(&root, "0a", 5).unwrap(), "two");
        let kept = read_messages(&dir);
        assert_eq!(kept, recs[..4].to_vec(), "its turn_start goes too: the thread ends idle");
        let meta = read_json(&dir.join("meta.json")).unwrap();
        assert_eq!((meta["session_id"].clone(), meta["resume_at"].clone()), (json!("s1"), json!("u1")));
        assert!(meta.get("seed").is_none());
        assert_eq!(rewind_in(&root, "0a", 1).unwrap(), "one");
        assert!(read_messages(&dir).is_empty());
        let meta = read_json(&dir.join("meta.json")).unwrap();
        assert_eq!(meta["session_id"], "", "back to the start: a fresh session");
        assert!(meta.get("resume_at").is_none() && meta.get("seed").is_none());
    }

    #[test]
    fn a_side_chat_continues_as_a_new_chat_on_its_own_session() {
        let root = tmp("side-to-chat");
        let dir = chat(&root, "0a", json!({"id": "0a", "title": "t", "engine": "claude-code", "session_id": "main"}), &turn("q", "a", None));
        let side = vec![json!({"event": "user", "text": "why?"}), json!({"event": "agent_message", "text": "because"}),
                        json!({"event": "turn_done", "session": "side-1"})];
        fs::write(dir.join("side.jsonl"), side.iter().map(|r| r.to_string() + "\n").collect::<String>()).unwrap();
        fs::create_dir_all(dir.join("images")).unwrap();
        fs::write(dir.join("images/t1-0.png"), "png").unwrap();
        let before = read_messages(&dir);
        let new = side_to_chat_in(&root, "0a").unwrap();
        let nd = root.join(&new);
        assert_eq!(read_messages(&nd), side, "the new chat holds the side conversation");
        assert!(!nd.join("images").exists(), "not the first chat's pictures: its thread names none of them");
        let meta = read_json(&nd.join("meta.json")).unwrap();
        assert_eq!((meta["session_id"].clone(), meta["fork"].clone(), meta["title"].clone()), (json!("side-1"), json!(true), json!("t (side chat)")));
        assert_eq!(read_messages(&dir), before, "the chat itself is unchanged");
        assert_eq!(side_records(&dir), side, "and so is its side chat");
        // a side chat with no finished answer cannot continue
        let d2 = chat(&root, "0b", json!({"id": "0b", "title": "u"}), &[]);
        fs::write(d2.join("side.jsonl"), "{\"event\":\"turn_done\"}\n").unwrap();
        let n = fs::read_dir(&root).unwrap().count();
        assert!(side_to_chat_in(&root, "0b").is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), n, "no new folder");
    }

    #[test]
    fn rewind_keeps_what_it_drops_in_an_archived_copy() {
        let root = tmp("rewind-copy");
        let mut recs = turn("one", "first", Some("u1"));
        recs.extend(turn("two", "second", Some("u2")));
        recs.extend(turn("three", "third", Some("u3")));
        chat(&root, "0a", json!({"id": "0a", "title": "Plan", "engine": "claude-code", "session_id": "s1",
                                  "loop": {"prompt": "check CI", "every": 600}, "computer": {"on": true}}), &recs);
        let others = |root: &Path| -> Vec<PathBuf> {
            let mut v: Vec<PathBuf> = fs::read_dir(root).unwrap().map(|e| e.unwrap().path()).filter(|p| !p.ends_with("0a")).collect();
            v.sort();
            v
        };
        assert_eq!(rewind_in(&root, "0a", 5).unwrap(), "two");
        let copies = others(&root);
        assert_eq!(copies.len(), 1, "one archived copy");
        assert_eq!(read_messages(&copies[0]), recs, "the copy holds the whole thread as it was");
        let meta = read_json(&copies[0].join("meta.json")).unwrap();
        assert_eq!(meta["archived"], json!(true));
        assert_eq!(meta["title"], "Plan (before rewind)");
        assert_eq!(meta["session_id"], "s1");
        assert!(meta.get("loop").is_none() && meta.get("computer").is_none(), "a hidden copy never runs a loop or uses the computer");
        assert!(read_json(&root.join("0a").join("meta.json")).unwrap().get("loop").is_some(), "the chat keeps its loop");
        assert_eq!(rewind_in(&root, "0a", 1).unwrap(), "one");
        let copies = others(&root);
        assert_eq!(copies.len(), 2);
        assert!(copies.iter().any(|c| read_messages(c) == recs[..4].to_vec()), "the second copy holds what was left");
        // a rewind that drops nothing makes no copy
        chat(&root, "0b", json!({"id": "0b", "title": "t", "engine": "codex"}), &[json!({"event": "turn_start"}), json!({"event": "user", "text": "hi"})]);
        let before = fs::read_dir(&root).unwrap().count();
        assert_eq!(rewind_in(&root, "0b", 1).unwrap(), "hi");
        assert_eq!(fs::read_dir(&root).unwrap().count(), before);
    }

    #[test]
    fn rewind_without_a_resume_point_seeds_a_fresh_session_with_the_kept_messages() {
        let root = tmp("rewind-codex");
        let mut recs = turn("one", "first", None);
        recs.extend(turn("two", "second", None));
        let dir = chat(&root, "0a", json!({"engine": "codex", "session_id": "t1"}), &recs);
        assert_eq!(rewind_in(&root, "0a", 5).unwrap(), "two");
        let meta = read_json(&dir.join("meta.json")).unwrap();
        assert_eq!(meta["session_id"], "");
        let seed = meta["seed"].as_str().unwrap();
        assert!(seed.contains("User: one") && seed.contains("Agent: first") && !seed.contains("two"), "{seed}");
        assert!(transcript(&[json!({"event": "user", "text": "x".repeat(20_000)})]).chars().count() == SEED_CHARS);
    }

    #[test]
    fn an_agent_name_is_checked_before_it_is_saved() {
        let root = tmp("agent");
        let dir = chat(&root, "0a", json!({"engine": "claude-code"}), &[]);
        for bad in ["../x", "--model", "A b"] {
            assert!(set_agent_in(&root, "0a", bad).is_err(), "{bad}");
        }
        assert!(read_json(&dir.join("meta.json")).unwrap().get("agent").is_none());
        set_agent_in(&root, "0a", "reviewer").unwrap();
        assert_eq!(read_json(&dir.join("meta.json")).unwrap()["agent"], "reviewer");
        set_agent_in(&root, "0a", "").unwrap();
        assert!(read_json(&dir.join("meta.json")).unwrap().get("agent").is_none());
    }

    #[test]
    fn a_stop_for_one_subagent_is_written_only_into_a_running_turn() {
        let root = tmp("stop-task");
        let dir = chat(&root, "0a", json!({"engine": "claude-code"}), &[]);
        assert_eq!(stop_task_in(&root, "0a", "t2"), Err("the turn has ended".to_string()));
        assert_eq!(stop_task_in(&root, "0a", "t 2"), Err("bad task id".to_string()));
        assert_eq!(stop_task_in(&root, "0a", "../x"), Err("bad task id".to_string()));
        write_steer_value(&dir, &json!({"stop_task": "t2"})).unwrap();
        let files: Vec<_> = fs::read_dir(dir.join("steer")).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(files.len(), 1);
        assert_eq!(read_json(&files[0]).unwrap()["stop_task"], "t2");
    }

    #[test]
    fn a_steer_message_is_written_whole_and_only_into_a_running_turn() {
        let root = tmp("steer");
        let dir = chat(&root, "0a", json!({"engine": "claude-code"}), &[]);
        assert_eq!(steer_in(&root, "0a", "go"), Err("the turn has ended".to_string()));
        assert_eq!(steer_in(&root, "../0a", "go"), Err("bad chat id".to_string()));
        assert_eq!(write_steer(&dir, "  "), Err("nothing to send".to_string()));
        write_steer(&dir, "use tabs").unwrap();
        write_steer(&dir, "and tests").unwrap();
        let mut files: Vec<_> = fs::read_dir(dir.join("steer")).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        assert_eq!(files.len(), 2, "no temp file left");
        assert!(files.iter().all(|f| f.extension().unwrap() == "json"));
        let texts: Vec<_> = files.iter().map(|f| read_json(f).unwrap()["text"].clone()).collect();
        assert_eq!(texts, [json!("use tabs"), json!("and tests")], "in the order sent");
    }

    #[test]
    fn stopping_the_side_chat_closes_its_answer_and_clear_starts_it_over() {
        let root = tmp("side");
        let dir = chat(&root, "0a", json!({}), &[]);
        stop_side_in(&dir, false).unwrap();
        assert!(!dir.join("side.jsonl").exists(), "nothing to close");
        fs::write(dir.join("side.jsonl"), "{\"event\":\"user\",\"text\":\"q\"}\n").unwrap();
        stop_side_in(&dir, false).unwrap();
        stop_side_in(&dir, false).unwrap();
        let recs = side_records(&dir);
        assert_eq!(recs.len(), 2, "closed once: {recs:?}");
        assert_eq!(recs[1], json!({"event": "turn_done", "stopped": true}));
        assert_eq!(read_messages(&dir), Vec::<Value>::new(), "the thread is untouched");
        stop_side_in(&dir, true).unwrap();
        assert!(!dir.join("side.jsonl").exists());
        stop_side_in(&dir, true).unwrap();
    }

    #[test]
    fn custom_commands_are_md_files_with_plain_names() {
        let dir = tmp("commands");
        fs::write(dir.join("review.md"), "\n  Review $ARGUMENTS for bugs.\nBe brief.\n").unwrap();
        fs::write(dir.join("a-b_2.md"), "x").unwrap();
        fs::write(dir.join("Bad Name.md"), "x").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        fs::write(dir.join("big.md"), "x".repeat(COMMAND_BYTES as usize + 1)).unwrap();
        fs::create_dir_all(dir.join("folder.md")).unwrap();
        let got = commands_in(&dir);
        let names: Vec<_> = got.iter().map(|c| c["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["a-b_2", "review"]);
        assert_eq!(got[1]["body"], "Review $ARGUMENTS for bugs.\nBe brief.");
        assert_eq!(got[1]["description"], "Review $ARGUMENTS for bugs.");
        assert!(commands_in(&dir.join("absent")).is_empty());
    }

    fn repo(d: &Path) -> PathBuf {
        let r = d.join("repo");
        fs::create_dir_all(r.join("sub")).unwrap();
        let g = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&r).args(args).output().unwrap().status.success(), "{args:?}");
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.email", "t@t"]);
        g(&["config", "user.name", "t"]);
        fs::write(r.join("sub/a.txt"), "a").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "one"]);
        r.canonicalize().unwrap()
    }

    #[test]
    fn changed_count_counts_each_changed_and_new_file() {
        let d = tmp("changed");
        let r = repo(&d);
        fs::write(r.join("sub/a.txt"), "changed").unwrap();
        fs::write(r.join("b.txt"), "new").unwrap();
        assert_eq!(git_changed_count(r.to_string_lossy().into_owned()), Ok(2));
        let plain = d.join("plain");
        fs::create_dir_all(&plain).unwrap();
        assert!(git_changed_count(plain.to_string_lossy().into_owned()).is_err());
    }

    #[test]
    fn counting_changes_never_runs_the_repos_fsmonitor() {
        let d = tmp("fsmonitor");
        let r = repo(&d);
        let marker = d.join("ran");
        let hook = d.join("monitor.sh");
        fs::write(&hook, format!("#!/bin/sh\necho ran > {}\n", marker.display())).unwrap();
        std::process::Command::new("chmod").arg("+x").arg(&hook).status().unwrap();
        assert!(std::process::Command::new("git").arg("-C").arg(&r).args(["config", "core.fsmonitor"]).arg(&hook).status().unwrap().success());
        fs::write(r.join("b.txt"), "new").unwrap();
        assert_eq!(changed_count(&r), 1);
        let _ = ideas_in(&r);
        assert!(!marker.exists(), "a repo's own git config must not run a command when the app looks at it");
    }

    #[test]
    fn starter_ideas_follow_the_repo_state() {
        let d = tmp("ideas");
        let r = repo(&d);
        let g = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&r).args(args).output().unwrap().status.success(), "{args:?}");
        assert_eq!(ideas_in(&r), vec!["explain", "automate"]);
        fs::write(r.join("package.json"), "{}").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "pkg"]);
        assert_eq!(ideas_in(&r), vec!["tests", "explain", "automate"]);
        fs::write(r.join("new.txt"), "x").unwrap();
        assert_eq!(ideas_in(&r), vec!["review", "tests", "explain"], "uncommitted work first, three at most");
        g(&["checkout", "-q", "-b", "f"]);
        g(&["add", "."]);
        g(&["commit", "-qm", "work"]);
        assert_eq!(ideas_in(&r), vec!["pr", "tests", "explain"], "a branch ahead of main");
        let plain = d.join("plain");
        fs::create_dir_all(&plain).unwrap();
        fs::write(plain.join("Cargo.toml"), "").unwrap();
        assert_eq!(ideas_in(&plain), vec!["tests", "explain", "automate"]);
        assert!(starter_ideas(d.join("missing").to_string_lossy().into_owned()).is_err());
    }

    #[test]
    fn a_new_chat_can_work_on_a_new_branch_in_place() {
        let d = tmp("ws-branch");
        let (root, r) = (d.join("chats"), repo(&d));
        chat(&root, "0a", json!({"id": "0a", "cwd": r.to_string_lossy()}), &[]);
        let got = workspace_in(&root, "0a", "branch").unwrap();
        assert_eq!(got["branch"], "practorum/chat-0a");
        assert_eq!(git(&r, &["branch", "--show-current"]).unwrap().trim(), "practorum/chat-0a");
        assert!(workspace_in(&root, "0a", "worktree").unwrap_err().contains("has started"), "chosen once");
        chat(&root, "0b", json!({"id": "0b", "cwd": r.to_string_lossy()}), &turn("hi", "ok", None));
        assert!(workspace_in(&root, "0b", "branch").unwrap_err().contains("has started"));
        chat(&root, "0c", json!({"id": "0c", "cwd": d.to_string_lossy()}), &[]);
        assert!(workspace_in(&root, "0c", "branch").unwrap_err().contains("not a git repository"));
        assert!(workspace_in(&root, "0a", "elsewhere").is_err());
    }

    #[test]
    #[cfg(unix)]
    fn the_ignore_file_is_never_written_through_a_link_a_repo_ships() {
        let d = tmp("ws-link");
        let (root, r) = (d.join("chats"), repo(&d));
        fs::create_dir_all(r.join(".practorum")).unwrap();
        let target = d.join("outside.txt");
        std::os::unix::fs::symlink(&target, r.join(".practorum/.gitignore")).unwrap();   // dangling
        chat(&root, "0e", json!({"id": "0e", "cwd": r.to_string_lossy()}), &[]);
        let _ = workspace_in(&root, "0e", "worktree");
        assert!(!target.exists(), "nothing was written where the link points");
        // a `.practorum` that is itself a link: no worktree is made where it points
        let (r2, away) = (repo(&d.join("two")), d.join("away"));
        fs::create_dir_all(&away).unwrap();
        std::os::unix::fs::symlink(&away, r2.join(".practorum")).unwrap();
        chat(&root, "0f", json!({"id": "0f", "cwd": r2.to_string_lossy()}), &[]);
        assert!(workspace_in(&root, "0f", "worktree").unwrap_err().contains("is a link"));
        assert_eq!(fs::read_dir(&away).unwrap().count(), 0, "nothing landed where the link points");
    }

    #[test]
    fn an_own_worktree_is_made_and_removed_only_without_uncommitted_work() {
        let d = tmp("ws-tree");
        let (root, r) = (d.join("chats"), repo(&d));
        let cwd = r.join("sub").to_string_lossy().into_owned();
        let dir = chat(&root, "0d", json!({"id": "0d", "cwd": cwd}), &[]);
        let got = workspace_in(&root, "0d", "worktree").unwrap();
        let wt = r.join(".practorum/chat-0d");
        assert_eq!(got["cwd"], json!(wt.join("sub").to_string_lossy()));
        let meta = read_json(&dir.join("meta.json")).unwrap();
        assert_eq!((meta["cwd"].clone(), meta["worktree"].clone()), (got["cwd"].clone(), json!(wt.to_string_lossy())));
        assert_eq!(git(&wt, &["branch", "--show-current"]).unwrap().trim(), "practorum/chat-0d");
        assert_eq!(git(&r, &["status", "--porcelain"]).unwrap(), "", ".practorum stays out of git");
        // a fork shares the folder but never owns the worktree
        let f = fork_in(&root, "0d").unwrap();
        assert!(drop_worktree(&root.join(&f)).is_none() && wt.is_dir());
        assert!(drop_worktree(&dir).unwrap().contains(&format!("chat {f} works in it")) && wt.is_dir(), "deleting the first chat leaves the fork's folder");
        fs::remove_dir_all(root.join(&f)).unwrap();
        fs::write(wt.join("sub/new.txt"), "work").unwrap();
        assert!(drop_worktree(&dir).unwrap().contains("uncommitted"));
        assert_eq!(fs::read_to_string(wt.join("sub/new.txt")).unwrap(), "work");
        fs::remove_file(wt.join("sub/new.txt")).unwrap();
        assert_eq!(drop_worktree(&dir), None);
        assert!(!wt.exists());
        assert!(git(&r, &["rev-parse", "--verify", "practorum/chat-0d"]).is_ok(), "the branch stays");
        // meta naming some other folder is never removed
        let other = chat(&root, "0e", json!({"id": "0e", "worktree": r.to_string_lossy()}), &[]);
        assert!(drop_worktree(&other).unwrap().contains("not a chat worktree"));
        assert!(r.join("sub/a.txt").exists());
    }

    #[test]
    fn a_chat_worktree_is_set_up_with_the_profile_it_picked() {
        let d = tmp("ws-profile");
        let (root, r, state) = (d.join("chats"), repo(&d), d.join("state"));
        let file = crate::repo_file(&state, "worktrees", &r.to_string_lossy());
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, json!({"copy": [], "setup": "touch default.txt", "default": "Default", "profiles": [
            {"name": "Default", "copy": [], "setup": "touch default.txt"}, {"name": "Web", "copy": [], "setup": "touch web.txt"}]}).to_string()).unwrap();
        chat(&root, "0f", json!({"id": "0f", "cwd": r.to_string_lossy()}), &[]);
        let wt = PathBuf::from(workspace_in(&root, "0f", "worktree").unwrap()["worktree"].as_str().unwrap());
        let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        setup_worktree(&home, &state, &wt, "Web").unwrap();
        assert!(wt.join("web.txt").exists() && !wt.join("default.txt").exists());
        setup_worktree(&home, &state, &wt, "").unwrap();
        assert!(wt.join("default.txt").exists(), "none picked: the default");
        assert!(setup_worktree(&home, &state, &wt, "Gone").unwrap_err().contains("Gone"));
        assert!(setup_worktree(&home, &state, &r, "").is_err(), "only a chat worktree");
    }

    #[test]
    #[cfg_attr(windows, ignore = "a Unix shell stands in for the engine")]
    fn switching_branch_stashes_or_commits_wip_and_refuses_while_another_chat_works_here() {
        let d = tmp("switch");
        let (root, r) = (d.join("chats"), repo(&d));
        git(&r, &["branch", "other"]).unwrap();
        let dir = chat(&root, "0a", json!({"id": "0a", "cwd": r.to_string_lossy()}), &turn("hi", "ok", None));
        // another chat working in the same folder right now: a stash -u would sweep its edits away
        let other = chat(&root, "0b", json!({"id": "0b", "cwd": r.to_string_lossy()}), &turn("hi", "ok", None));
        let mut engine = std::process::Command::new("sh").arg("-c").arg("sleep 30; : practorum.cli").spawn().unwrap();
        fs::write(other.join("chat.pid"), engine.id().to_string()).unwrap();
        fs::write(r.join("sub/a.txt"), "dirty").unwrap();
        let err = switch_branch_in(&root, "0a", "other", "stash").unwrap_err();
        assert!(err.contains("0b"), "{err}");
        assert_eq!(git(&r, &["branch", "--show-current"]).unwrap().trim(), "main");
        assert_eq!(fs::read_to_string(r.join("sub/a.txt")).unwrap(), "dirty", "nothing was put away");
        // the switch moves the whole work tree: a chat in a subfolder of it is refused while 0b works at its top
        chat(&root, "0c", json!({"id": "0c", "cwd": r.join("sub").to_string_lossy()}), &turn("hi", "ok", None));
        assert!(switch_branch_in(&root, "0c", "other", "stash").unwrap_err().contains("0b"));
        fs::remove_file(other.join("chat.pid")).unwrap();
        // a chat working in its own worktree under .practorum is in another work tree: no refusal
        fs::create_dir_all(r.join(".practorum")).unwrap();
        fs::write(r.join(".practorum/.gitignore"), "*\n").unwrap();
        git(&r, &["worktree", "add", "-q", "-b", "w", &r.join(".practorum/chat-0d").to_string_lossy()]).unwrap();
        let own = chat(&root, "0d", json!({"id": "0d", "cwd": r.join(".practorum/chat-0d").to_string_lossy()}), &turn("hi", "ok", None));
        fs::write(own.join("chat.pid"), engine.id().to_string()).unwrap();
        let got = switch_branch_in(&root, "0a", "other", "stash").unwrap();
        assert_eq!(git(&r, &["branch", "--show-current"]).unwrap().trim(), "other");
        assert_eq!(fs::read_to_string(r.join("sub/a.txt")).unwrap(), "a", "the change went to the stash");
        assert!(git(&r, &["stash", "list"]).unwrap().contains("practorum: chat 0a"));
        assert_eq!(got["kept"].as_str(), Some("stash"));
        assert_eq!(read_json(&dir.join("meta.json")).unwrap()["branch"], "other");
        // a side question that can edit works here too
        fs::write(r.join("sub/new.txt"), "wip").unwrap();
        fs::write(dir.join("side.pid"), engine.id().to_string()).unwrap();
        fs::write(dir.join("side.level"), "high").unwrap();
        assert!(switch_branch_in(&root, "0a", "main", "wip").unwrap_err().contains("working"));
        fs::write(dir.join("side.level"), "off").unwrap();
        // WIP: a commit on the branch it leaves
        switch_branch_in(&root, "0a", "main", "wip").unwrap();
        assert_eq!(git(&r, &["log", "-1", "--format=%s", "other"]).unwrap().trim(), "WIP");
        assert!(!r.join("sub/new.txt").exists());
        // a clean folder just switches; refusals
        assert!(switch_branch_in(&root, "0a", "other", "stash").unwrap()["kept"].is_null());
        assert!(switch_branch_in(&root, "0a", "missing", "stash").unwrap_err().contains("no branch"));
        assert!(switch_branch_in(&root, "0a", "--orphan=x", "stash").is_err());
        assert!(switch_branch_in(&root, "0a", "main", "drop").is_err());
        fs::write(dir.join("chat.pid"), engine.id().to_string()).unwrap();
        assert!(switch_branch_in(&root, "0a", "main", "stash").unwrap_err().contains("working"));
        engine.kill().ok();
    }

    #[test]
    fn a_branch_checked_out_elsewhere_is_refused_before_anything_is_put_away_and_a_failed_switch_is_undone() {
        let d = tmp("switch-elsewhere");
        let (root, r) = (d.join("chats"), repo(&d));
        git(&r, &["worktree", "add", "-q", "-b", "practorum/chat-0z", &d.join("wt").to_string_lossy()]).unwrap();
        chat(&root, "0a", json!({"id": "0a", "cwd": r.to_string_lossy()}), &turn("hi", "ok", None));
        assert_eq!(branches_in(&r).unwrap(), ["main"], "a branch another worktree has is not offered");
        fs::write(r.join("sub/a.txt"), "dirty").unwrap();
        let err = switch_branch_in(&root, "0a", "practorum/chat-0z", "stash").unwrap_err();
        assert!(err.contains("another worktree"), "{err}");
        assert!(git(&r, &["stash", "list"]).unwrap().trim().is_empty(), "nothing hidden in a stash");
        // a switch git refuses after the work was put away (here: a rebase under way) brings the work back
        git(&r, &["branch", "files"]).unwrap();
        fs::create_dir_all(r.join(".git/rebase-merge")).unwrap();
        for keep in ["stash", "wip"] {
            fs::write(r.join("sub/a.txt"), "dirty").unwrap();
            fs::write(r.join("sub/new.txt"), "new").unwrap();
            assert!(switch_branch_in(&root, "0a", "files", keep).is_err(), "{keep}");
            assert_eq!(git(&r, &["branch", "--show-current"]).unwrap().trim(), "main");
            assert_eq!((fs::read_to_string(r.join("sub/a.txt")).unwrap(), fs::read_to_string(r.join("sub/new.txt")).unwrap()),
                       ("dirty".to_string(), "new".to_string()), "{keep}: the work is back in the folder");
            assert!(git(&r, &["stash", "list"]).unwrap().trim().is_empty(), "{keep}");
            assert_eq!(git(&r, &["log", "-1", "--format=%s"]).unwrap().trim(), "one", "{keep}: no WIP commit left");
        }
    }

    #[test]
    fn a_chat_worktree_can_check_out_an_existing_branch() {
        let d = tmp("ws-existing");
        let (root, r) = (d.join("chats"), repo(&d));
        git(&r, &["branch", "feature"]).unwrap();
        chat(&root, "1a", json!({"id": "1a", "cwd": r.to_string_lossy()}), &[]);
        let got = workspace_in(&root, "1a", "existing:feature").unwrap();
        let wt = r.join(".practorum/chat-1a");
        assert_eq!((got["branch"].as_str(), got["worktree"].clone()), (Some("feature"), json!(wt.to_string_lossy())));
        assert_eq!(git(&wt, &["branch", "--show-current"]).unwrap().trim(), "feature");
        // a branch checked out elsewhere (here: main, in the repo itself) is refused by git, and that is what it says
        chat(&root, "1b", json!({"id": "1b", "cwd": r.to_string_lossy()}), &[]);
        let err = workspace_in(&root, "1b", "existing:main").unwrap_err();
        assert!(err.contains("main"), "{err}");
        assert!(workspace_in(&root, "1b", "existing:--orphan").is_err());
        assert!(workspace_in(&root, "1b", "existing:missing").unwrap_err().contains("no branch"));
    }
}
