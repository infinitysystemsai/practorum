//! Comment threads on a rendered document (04-010): the spec pane's spec, a task's plan, a logbook's or a repo's .md
//! file. Each thread is one event file, `<state>/doc-comments/<hash of the document>/<thread>.jsonl`; events are
//! created (with the quote it is anchored to), reply, resolved, reopened and sent (to the agent).
//!
//! A document is an absolute path to a plain file (canonical, never a link), `chat:<id>` for a chat's spec or
//! `ws:<track>:t<n>` for a task's plan. Thread
//! ids come from the webview and become file names: `d-` and 12 lowercase hex digits. Files are never opened through
//! a link.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest as _, Sha256};

const QUOTE_MAX: usize = 500;
const TEXT_MAX: usize = 4000;
const THREADS_MAX: usize = 500;

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn valid_thread(id: &str) -> bool {
    id.len() == 14 && id.starts_with("d-") && id[2..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The folder of a document's threads.
fn folder(state: &Path, doc: &str) -> Result<PathBuf, String> {
    let key = if let Some(chat) = doc.strip_prefix("chat:") {
        if chat.is_empty() || chat.len() > 64 || !chat.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err("bad chat id".into());
        }
        doc.to_string()
    } else if let Some(rest) = doc.strip_prefix("ws:") {
        // a task's plan in a track: ws:<track id>:t<n>
        let (ws, task) = rest.split_once(':').ok_or("bad plan id")?;
        let hex = !ws.is_empty() && ws.len() <= 32 && ws.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let task_ok = task.len() <= 8 && task.strip_prefix('t').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if !hex || !task_ok {
            return Err("bad plan id".into());
        }
        doc.to_string()
    } else {
        let p = Path::new(doc);
        if !p.is_absolute() || !fs::symlink_metadata(p).is_ok_and(|m| m.is_file()) {
            return Err("comments go on a plain file, never through a link".into());
        }
        fs::canonicalize(p).map_err(|e| e.to_string())?.to_string_lossy().into_owned()
    };
    let hash: String = Sha256::digest(key.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect();
    Ok(state.join("doc-comments").join(hash))
}

fn open_plain(p: &Path, append: bool) -> std::io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    if append { o.create(true).append(true) } else { o.read(true) };
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW);
    o.open(p)
}

fn text(e: &Map<String, Value>, k: &str, max: usize) -> Result<Option<String>, String> {
    match e.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) if s.chars().count() <= max => Ok(Some(s.trim().to_string())),
        _ => Err(format!("{k}: text of at most {max} characters")),
    }
}

/// The event as stored: known fields only, checked.
fn checked(e: &Value, first: bool) -> Result<Value, String> {
    let e = e.as_object().ok_or("an event is an object")?;
    let kind = e.get("kind").and_then(Value::as_str).unwrap_or("");
    if first != (kind == "created") {
        return Err(if first { "a thread starts with created" } else { "this thread exists already" }.into());
    }
    let mut out = json!({"kind": kind, "at": now()});
    match kind {
        "created" => {
            out["text"] = json!(text(e, "text", TEXT_MAX)?.ok_or("a comment needs a text")?);
            out["quote"] = json!(text(e, "quote", QUOTE_MAX)?.unwrap_or_default());
            for k in ["offset", "line"] {
                if let Some(n) = e.get(k).filter(|v| !v.is_null()) {
                    out[k] = json!(n.as_u64().filter(|n| *n < 10_000_000).ok_or(format!("{k}: a whole number"))?);
                }
            }
        }
        "reply" => out["text"] = json!(text(e, "text", TEXT_MAX)?.ok_or("a reply needs a text")?),
        "resolved" | "reopened" | "sent" => {}
        _ => return Err("kind: created, reply, resolved, reopened or sent".into()),
    }
    Ok(out)
}

fn list(state: &Path, doc: &str) -> Result<Vec<Value>, String> {
    let dir = folder(state, doc)?;
    if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Ok(vec![]);
    }
    let mut out: Vec<Value> = fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten().filter_map(|f| {
        let name = f.file_name().to_string_lossy().into_owned();
        let id = name.strip_suffix(".jsonl").filter(|id| valid_thread(id))?.to_string();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut open_plain(&f.path(), false).ok()?, &mut s).ok()?;
        let events: Vec<Value> = s.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(Value::is_object).collect();
        (events.first()?["kind"] == "created").then(|| json!({"id": id, "events": events}))
    }).collect();
    let at = |v: &Value| v["events"][0]["at"].as_f64().unwrap_or(0.0);
    out.sort_by(|a, b| at(a).total_cmp(&at(b)).then_with(|| a["id"].as_str().cmp(&b["id"].as_str())));
    Ok(out)
}

fn add(state: &Path, doc: &str, thread: &str, event: &Value) -> Result<Value, String> {
    if !valid_thread(thread) {
        return Err("bad thread id".into());
    }
    let dir = folder(state, doc)?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Err("the comments folder is a link".into());
    }
    let file = dir.join(format!("{thread}.jsonl"));
    let first = fs::symlink_metadata(&file).is_err();
    if first && fs::read_dir(&dir).map_or(0, |d| d.count()) >= THREADS_MAX {
        return Err(format!("a document keeps at most {THREADS_MAX} threads"));
    }
    let e = checked(event, first)?;
    open_plain(&file, true).and_then(|mut f| f.write_all(format!("{e}\n").as_bytes())).map_err(|_| "this thread cannot be written (a link?)".to_string())?;
    Ok(e)
}

#[tauri::command]
pub fn list_doc_comments(doc: String) -> Result<Vec<Value>, String> {
    list(&crate::state_dir(), &doc)
}

#[tauri::command]
pub fn add_doc_comment(doc: String, thread: String, event: Value) -> Result<Value, String> {
    add(&crate::state_dir(), &doc, &thread, &event)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn doc_comments_survive_a_reload_as_one_file_per_thread() {
        let t = std::env::temp_dir().join(format!("doc-comments-{}-{:?}", std::process::id(), std::thread::current().id()));
        let (state, repo) = (t.join("state"), t.join("repo"));
        fs::create_dir_all(&repo).unwrap();
        let doc = repo.join("plan.md");
        fs::write(&doc, "# Plan\n").unwrap();
        let d = doc.to_str().unwrap();
        add(&state, d, "d-00000000000a", &json!({"kind": "created", "quote": "Plan", "offset": 2, "text": "Name it"})).unwrap();
        add(&state, d, "d-00000000000b", &json!({"kind": "created", "quote": "", "text": "Second"})).unwrap();
        add(&state, d, "d-00000000000a", &json!({"kind": "reply", "text": "Done"})).unwrap();
        let got = list(&state, d).unwrap();
        assert_eq!(got.iter().map(|x| x["id"].as_str().unwrap()).collect::<Vec<_>>(), ["d-00000000000a", "d-00000000000b"]);
        assert_eq!(got[0]["events"].as_array().unwrap().len(), 2);
        assert_eq!((got[0]["events"][0]["quote"].as_str(), got[0]["events"][0]["offset"].as_u64()), (Some("Plan"), Some(2)));
        assert_eq!(fs::read_dir(folder(&state, d).unwrap()).unwrap().count(), 2, "one file per thread");
        // the same document by another spelling of its path is the same threads
        assert_eq!(list(&state, repo.join("./plan.md").to_str().unwrap()).unwrap().len(), 2);
        for bad in ["../x", "d-0000", "d-00000000000G", ""] {
            assert!(add(&state, d, bad, &json!({"kind": "created", "text": "x"})).is_err(), "{bad}");
        }
        assert!(add(&state, d, "d-00000000000a", &json!({"kind": "created", "text": "again"})).is_err(), "created once");
        assert!(add(&state, d, "d-00000000000c", &json!({"kind": "reply", "text": "x"})).is_err(), "a thread starts with created");
        assert!(add(&state, d, "d-00000000000c", &json!({"kind": "created", "text": "x", "html": "<b>", "quote": 5})).is_err());
        // a thread file that is a link is never written or read through
        let dir = folder(&state, d).unwrap();
        std::os::unix::fs::symlink(&doc, dir.join("d-00000000000e.jsonl")).unwrap();
        assert!(add(&state, d, "d-00000000000e", &json!({"kind": "reply", "text": "x"})).is_err());
        assert_eq!(fs::read_to_string(&doc).unwrap(), "# Plan\n");
        assert_eq!(list(&state, d).unwrap().len(), 2);
        // a document that is a link is refused
        std::os::unix::fs::symlink(&doc, repo.join("link.md")).unwrap();
        assert!(add(&state, repo.join("link.md").to_str().unwrap(), "d-00000000000f", &json!({"kind": "created", "text": "x"})).is_err());
        assert!(list(&state, "chat:../x").is_err());
        assert!(list(&state, "ws:abc:t3").is_ok() && list(&state, "ws:../x:t3").is_err() && list(&state, "ws:abc:../t").is_err());
        assert_eq!(add(&state, "chat:c1", "d-000000000001", &json!({"kind": "created", "text": "on the spec"})).unwrap()["kind"], "created");
    }
}
