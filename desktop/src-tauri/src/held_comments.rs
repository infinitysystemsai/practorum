//! Comments for an orchestrator whose turn still runs wait on disk in its track's folder
//! (`held-comments/<n>.json`) until they are delivered, so a quit loses none. Each track's wait on its own.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::{read_json, state_dir, tracks};

const MAX: usize = 200_000; // bytes of one held message

fn valid_id(id: &str) -> bool {
    (1..=24).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

fn hold(state: &Path, ws: &str, message: &str) -> Result<(), String> {
    if message.trim().is_empty() || message.len() > MAX {
        return Err("a comment to hold must be some text, at most 200 KB".into());
    }
    let d = tracks::ws_dir(state, ws)?.join("held-comments");
    if fs::symlink_metadata(&d).is_ok_and(|m| !m.is_dir()) {
        return Err("the held comments folder is not a folder".into());
    }
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    // named by time, so the oldest goes first, and by a count, so two held at once never share a name
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SystemTime::now().duration_since(UNIX_EPOCH).map(|t| t.as_nanos()).unwrap_or(0);
    let to = d.join(format!("{n:020}{:04}.json", SEQ.fetch_add(1, Ordering::Relaxed) % 10_000));
    crate::unread::write_replace(&tracks::unique_tmp(&to), &to, json!({"message": message}).to_string().as_bytes())
        .map_err(|e| e.to_string())
}

/// The oldest held comment of each track, with the orchestrator chat and engine it goes to.
fn held(state: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    for e in fs::read_dir(tracks::root(state)).into_iter().flatten().flatten() {
        let ws = e.file_name().to_string_lossy().into_owned();
        let Ok(d) = tracks::ws_dir(state, &ws) else { continue };
        let folder = d.join("held-comments");
        if !fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
            continue; // none, or a link: never read through it
        }
        let mut ids: Vec<String> = fs::read_dir(&folder).into_iter().flatten().flatten()
            .filter_map(|f| f.file_name().to_str()?.strip_suffix(".json").map(str::to_string)).filter(|id| valid_id(id)).collect();
        ids.sort();
        let meta = read_json(&d.join("meta.json")).unwrap_or(json!({}));
        if let Some((id, message)) = ids.into_iter().find_map(|id| {
            let p = folder.join(format!("{id}.json"));
            let file = fs::symlink_metadata(&p).is_ok_and(|m| m.is_file());
            Some((id, file.then(|| read_json(&p)).flatten()?["message"].as_str()?.to_string()))
        }) {
            out.push(json!({"ws": ws, "id": id, "message": message, "chat": meta["chat"], "engine": meta["engine"]}));
        }
    }
    out
}

fn drop_held(state: &Path, ws: &str, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("bad held comment id".into());
    }
    let p = tracks::ws_dir(state, ws)?.join("held-comments").join(format!("{id}.json"));
    match fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[tauri::command(async)]
pub fn hold_track_comment(ws: String, message: String) -> Result<(), String> {
    hold(&state_dir(), &ws, &message)
}

#[tauri::command(async)]
pub fn held_track_comments() -> Vec<Value> {
    held(&state_dir())
}

#[tauri::command(async)]
pub fn drop_held_track_comment(ws: String, id: String) -> Result<(), String> {
    drop_held(&state_dir(), &ws, &id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(state: &Path, id: &str, chat: &str) {
        let d = tracks::root(state).join(id);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("meta.json"), json!({"chat": chat, "engine": "claude-code"}).to_string()).unwrap();
    }

    #[test]
    fn held_comments_wait_on_disk_oldest_first_and_each_track_on_its_own() {
        let t = std::env::temp_dir().join(format!("held-comments-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = fs::remove_dir_all(&t);
        let state = t.join("state");
        ws(&state, "aa", "c1");
        ws(&state, "bb", "c2");
        hold(&state, "aa", "first").unwrap();
        hold(&state, "aa", "second").unwrap();
        hold(&state, "bb", "other").unwrap();
        let got = held(&state);
        let by = |w: &str| got.iter().find(|x| x["ws"] == w).cloned().unwrap();
        assert_eq!(got.len(), 2, "one at a time per track: {got:?}");
        assert_eq!((by("aa")["message"].as_str(), by("aa")["chat"].as_str()), (Some("first"), Some("c1")));
        assert_eq!(by("bb")["message"], "other", "a busy track holds up no other");
        drop_held(&state, "aa", by("aa")["id"].as_str().unwrap()).unwrap();
        assert_eq!(held(&state).iter().find(|x| x["ws"] == "aa").unwrap()["message"], "second", "kept until delivered");
        assert!(hold(&state, "zz", "x").is_err(), "no such track");
        assert!(hold(&state, "../x", "x").is_err());
        assert!(hold(&state, "aa", "  ").is_err());
        assert!(drop_held(&state, "aa", "../meta").is_err());
        let _ = fs::remove_dir_all(&t);
    }
}
