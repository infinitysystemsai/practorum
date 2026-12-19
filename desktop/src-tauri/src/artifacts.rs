//! The files a run's or a chat's tool records changed, newest first: the UI's `artifactsOf` (artifacts-panel.tsx) for
//! the track Files tab, so the window no longer reads every run and chat in full. The records come through the
//! log caches `read_run` and `read_chat` use (only new bytes, the same size caps), and each item's list is kept until
//! its files grow.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

use regex::Regex;
use serde_json::{json, Value};

/// A run's feature checkout: the same file in the repo.
static WORKTREE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/\.practorum/[^/]+/worktrees/[^/]+/(.+)$").unwrap());
static CODEX_PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z0-9_]+) (.+)$").unwrap());

/// Where `path` is inside `root` (artifacts-panel.tsx relTo): relative paths as they are, absolute ones under it, a run
/// worktree's by its repo path.
fn rel_to(path: &str, root: &str) -> Option<String> {
    if !path.starts_with('/') {
        let p = path.strip_prefix("./").unwrap_or(path);
        return (!p.is_empty()).then(|| p.to_string());
    }
    let r = root.trim_end_matches('/');
    if !r.is_empty() && path.starts_with(&format!("{r}/")) && !WORKTREE.is_match(&path[r.len()..]) {
        return Some(path[r.len() + 1..].to_string());
    }
    WORKTREE.captures(path).map(|c| c[1].to_string())
}

/// JavaScript's truthiness, for the record fields the UI tested that way.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(_) => true,
    }
}

/// The files the records changed: claude Write / Edit / MultiEdit / NotebookEdit, codex file changes ("add a.py,
/// update b.py, delete c.txt"). A call that failed changed nothing; a subagent's edits count too.
pub(crate) fn of(records: &[Value], root: &str) -> Vec<Value> {
    let root = &crate::wsl::to_wsl(root);   // as the agents name it
    let s = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let failed: HashSet<String> = records.iter()
        .filter(|r| r["event"] == "tool_result" && r["ok"] == false && truthy(r.get("id")))
        .map(|r| s(r, "id")).collect();
    let mut seen: Vec<(String, Value)> = Vec::new();   // the latest change last
    let mut put = |path: &str, kind: &str, ts: Option<&Value>| {
        if path.is_empty() {
            return;
        }
        let was = seen.iter().position(|(p, _)| p == path).map(|i| seen.remove(i).1);
        let action = if kind == "delete" { "deleted" } else if let Some(w) = &was {
            if w["action"] == "deleted" { "created" } else { w["action"].as_str().unwrap_or("edited") }
        } else if kind == "add" { "created" } else { "edited" };
        let times = was.as_ref().and_then(|w| w["times"].as_u64()).unwrap_or(0) + 1;
        let mut a = json!({"path": path, "rel": rel_to(path, root), "action": action, "times": times});
        if let Some(ts) = ts.filter(|t| !t.is_null()) {
            a["ts"] = ts.clone();
        }
        seen.push((path.to_string(), a));
    };
    for r in records {
        if r["event"] != "tool_call" || r["ok"] == false || (truthy(r.get("id")) && failed.contains(&s(r, "id"))) {
            continue;
        }
        let name = s(r, "name");
        let diff_path = r.get("diff").and_then(|d| d.get("path")).filter(|p| truthy(Some(p))).and_then(Value::as_str);
        if let Some(p) = diff_path.filter(|_| ["Write", "Edit", "MultiEdit", "NotebookEdit"].contains(&name.as_str())) {
            put(p, if name == "Write" { "add" } else { "update" }, r.get("ts"));
        } else if name == "Edit" && !truthy(r.get("diff")) && truthy(r.get("detail")) {
            for part in s(r, "detail").split(", ") {
                if let Some(c) = CODEX_PART.captures(part) {
                    put(&c[2], &c[1], r.get("ts"));
                }
            }
        }
    }
    seen.into_iter().rev().map(|(_, a)| a).collect()
}

/// Each item's list by its signature, with when it was last used (the least recently used goes first).
type Kept = HashMap<(PathBuf, String), ((u64, u64, u64), Vec<Value>, u64)>;
static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Default::default);
static USE: AtomicU64 = AtomicU64::new(0);
const KEPT_MAX: usize = 256;

/// `of` for one item, kept by `sig` (its files' size): an item that did not grow is not read again. `read` says whether
/// it read the whole item (a long log comes in parts): a part is not kept.
fn kept(at: &Path, root: &str, sig: (u64, u64, u64), read: impl FnOnce() -> (Vec<Value>, bool)) -> Vec<Value> {
    let key = (at.to_path_buf(), root.to_string());
    if let Some((s, files, used)) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&key) {
        if *s == sig {
            *used = USE.fetch_add(1, Ordering::Relaxed);
            return files.clone();
        }
    }
    let (files, whole) = read();
    if !whole {
        return files;
    }
    let mut all = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if !all.contains_key(&key) && all.len() >= KEPT_MAX {
        let oldest = all.iter().min_by_key(|(_, e)| e.2).map(|(k, _)| k.clone());
        oldest.map(|k| all.remove(&k));
    }
    all.insert(key, (sig, files.clone(), USE.fetch_add(1, Ordering::Relaxed)));
    files
}

/// The files a run changed (its merged session log).
pub(crate) fn of_run(space: &Path, root: &str) -> Vec<Value> {
    kept(space, root, (crate::log_size(space), 0, 0), || crate::with_log_cut(space, |_, log, cut| (of(log, root), !cut)))
}

/// The files a chat changed (its messages.jsonl; a rewind renames a new file over it).
pub(crate) fn of_chat(dir: &Path, root: &str) -> Vec<Value> {
    let sig = fs::metadata(dir.join("messages.jsonl")).map(|m| { let (dev, ino) = crate::file_id(&m); (dev, ino, m.len() + 1) }).unwrap_or((0, 0, 0));
    kept(dir, root, sig, || (crate::with_messages(dir, |_, recs| of(recs, root)), true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_match_the_ui_list() {
        let recs = vec![
            json!({"event": "tool_call", "name": "Write", "id": "a", "diff": {"path": "/r/new.md"}, "ts": "1"}),
            json!({"event": "tool_call", "name": "Edit", "id": "b", "diff": {"path": "/r/new.md"}, "ts": "2"}),
            json!({"event": "tool_call", "name": "Edit", "id": "c", "diff": {"path": "/r/bad.py"}}),
            json!({"event": "tool_result", "id": "c", "ok": false}),
            json!({"event": "tool_call", "name": "Edit", "detail": "add ./a.py, update b.py, delete /r/new.md"}),
            json!({"event": "tool_call", "name": "Write", "diff": {"path": "/r/.practorum/run-1/worktrees/f1/src/x.rs"}}),
            json!({"event": "tool_call", "name": "Write", "ok": false, "diff": {"path": "/r/never"}}),
            json!({"event": "tool_call", "name": "Write", "diff": {"path": "/elsewhere/y"}}),
            json!({"event": "tool_call", "name": "Bash", "diff": {"path": "/r/z"}}),
        ];
        let got = of(&recs, "/r/");
        let short: Vec<(String, Value, String, u64)> = got.iter().map(|a| (a["path"].as_str().unwrap().into(), a["rel"].clone(),
            a["action"].as_str().unwrap().into(), a["times"].as_u64().unwrap())).collect();
        assert_eq!(short, vec![
            ("/elsewhere/y".into(), Value::Null, "created".into(), 1),
            ("/r/.practorum/run-1/worktrees/f1/src/x.rs".into(), json!("src/x.rs"), "created".into(), 1),
            ("/r/new.md".into(), json!("new.md"), "deleted".into(), 3),
            ("b.py".into(), json!("b.py"), "edited".into(), 1),
            ("./a.py".into(), json!("a.py"), "created".into(), 1),
        ]);
        assert_eq!(got[2].get("ts"), None, "the codex record had no time");
        assert!(of(&[json!({"event": "tool_call", "name": "Write", "diff": {"path": "/r/a"}, "ts": "9"}), json!({"event": "tool_call", "name": "Edit", "diff": {"path": "/r/a"}})], "/r")[0]["action"] == "created");
    }

    #[test]
    fn a_full_cache_drops_the_item_used_least_recently() {
        let at = |i: usize| PathBuf::from(format!("/lru-test/{i}"));
        let put = |i: usize| kept(&at(i), "/r", (1, 0, 0), || (vec![json!(i)], true));
        for i in 0..KEPT_MAX { put(i); }
        let reread = std::cell::Cell::new(false);
        let again = kept(&at(0), "/r", (1, 0, 0), || { reread.set(true); (vec![], true) });
        assert!(!reread.get() && again == vec![json!(0)], "a kept item is not read again");
        put(KEPT_MAX);
        let all = KEPT.lock().unwrap();
        assert_eq!(all.len(), KEPT_MAX, "one item made room, not all of them");
        let has = |i| all.contains_key(&(at(i), "/r".to_string()));
        assert!(has(0) && !has(1) && has(KEPT_MAX), "the first one was used just now: the second made room");
    }
}
