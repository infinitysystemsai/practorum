//! Where unread records start (04-016): the window records how far the user has read a chat or a run (`read.json` in
//! its folder) while its transcript is shown and the window has focus; the transcript draws a New
//! divider before the first record past it when it opens.

use std::path::Path;

use serde_json::{json, Value};

const MAX: u64 = 10_000_000;

fn mark_chat(dir: &Path, at: u64) -> Result<(), String> {
    if !dir.join("meta.json").is_file() {
        return Err("no such chat".into());
    }
    // its own file: the engine rewrites meta.json mid-turn, and a write here must never race it
    write_replace(&dir.join("read.json.tmp"), &dir.join("read.json"), json!({"read_at": at.min(MAX)}).to_string().as_bytes())
        .map_err(|e| e.to_string())
}

fn mark_run(space: &str, at: u64) -> Result<(), String> {
    let p = Path::new(space);
    if !crate::valid_space(space) || !p.is_absolute() || !std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) {
        return Err("bad run folder".into());
    }
    write_replace(&p.join("read.json.tmp"), &p.join("read.json"), json!({"read_at": at.min(MAX)}).to_string().as_bytes())
        .map_err(|e| e.to_string())
}

/// Write `to` through a fresh `tmp` and a rename: whatever was at `tmp` (a link a cloned repo planted) is removed,
/// never written through.
pub(crate) fn write_replace(tmp: &Path, to: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(tmp);
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    crate::no_follow(&mut open);
    let done = open.open(tmp).and_then(|mut f| f.write_all(bytes)).and_then(|_| std::fs::rename(tmp, to));
    if done.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    done
}

fn run_read(space: &str) -> Option<u64> {
    crate::valid_space(space).then(|| read_at(Path::new(space))).flatten()
}

/// How far a chat or run folder was read (its `read.json`, never through a link).
pub(crate) fn read_at(dir: &Path) -> Option<u64> {
    if !std::fs::symlink_metadata(dir.join("read.json")).is_ok_and(|m| m.is_file()) {
        return None;
    }
    crate::read_json(&dir.join("read.json")).and_then(|v| v["read_at"].as_u64())
}

#[tauri::command]
pub fn mark_read(chat: Option<String>, space: Option<String>, at: u64) -> Result<(), String> {
    crate::permissions::known(space.as_deref().unwrap_or(""))?;
    match (chat, space) {
        (Some(c), None) => mark_chat(&crate::chat_dir(&crate::chats_root(), &c)?, at),
        (None, Some(s)) => mark_run(&s, at),
        _ => Err("name one chat or one run".into()),
    }
}

#[tauri::command]
pub fn run_read_at(space: String) -> Value {
    json!(run_read(&space))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_far_a_chat_and_a_run_were_read_is_kept() {
        let t = std::env::temp_dir().join(format!("unread-{}", std::process::id()));
        let chats = t.join("chats");
        let id = crate::new_chat_in(&chats, "claude-code".into(), None, None, None).unwrap();
        let before = std::fs::read(chats.join(&id).join("meta.json")).unwrap();
        mark_chat(&chats.join(&id), 3).unwrap();
        assert_eq!(std::fs::read(chats.join(&id).join("meta.json")).unwrap(), before, "the engine's meta.json is left alone");
        assert_eq!(crate::read_chat_in(&chats, &id, None, None).unwrap()["meta"]["read_at"], 3);
        assert!(mark_chat(&chats.join("nope"), 3).is_err());
        let space = t.join("repo/.practorum/run-1");
        std::fs::create_dir_all(&space).unwrap();
        let s = space.to_str().unwrap();
        assert_eq!(run_read(s), None);
        mark_run(s, 7).unwrap();
        assert_eq!(run_read(s), Some(7));
        assert!(mark_run(t.join("repo").to_str().unwrap(), 1).is_err(), "only a run folder");
        assert!(mark_read(None, None, 1).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn a_planted_link_at_the_temp_file_is_never_written_through() {
        let t = std::env::temp_dir().join(format!("unread-link-{}", std::process::id()));
        let space = t.join("repo/.practorum/run-2");
        std::fs::create_dir_all(&space).unwrap();
        let target = t.join("zshrc");
        std::fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, space.join("read.json.tmp")).unwrap();
        mark_run(space.to_str().unwrap(), 5).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(run_read(space.to_str().unwrap()), Some(5));
    }
}
