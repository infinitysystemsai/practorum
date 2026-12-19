// A line the app itself writes into a chat's thread (a settings card's receipt): a notice for the user, never a
// message to the agent.

use std::path::Path;

use serde_json::json;

use super::{append_message, chat_dir, chats_root, engine_alive, event, read_messages, read_pid, state_lock};

const TEXT_MAX: usize = 2000;

#[tauri::command]
pub fn chat_note(id: String, text: String) -> Result<(), String> {
    note_in(&chats_root(), &id, &text)
}

pub(crate) fn note_in(root: &Path, id: &str, text: &str) -> Result<(), String> {
    let dir = chat_dir(root, id)?;
    let text = text.trim();
    if text.is_empty() || text.chars().count() > TEXT_MAX {
        return Err(format!("a note is 1 to {TEXT_MAX} characters"));
    }
    if !dir.join("meta.json").is_file() {
        return Err("no such chat".into());
    }
    let _guard = state_lock();   // a turn opens under it: the note never lands between its check and its start
    // an idle thread must still end with a closed turn, or it reads as one that died; a running turn closes itself,
    // and a turn that died stays one that died
    let idle = !read_pid(&dir.join("chat.pid")).is_some_and(engine_alive)
        && read_messages(&dir).last().is_none_or(|m| event(m) == Some("turn_done"));
    append_message(&dir, json!({"event": "notice", "kind": "settings", "text": text})).map_err(|e| e.to_string())?;
    if idle {
        append_message(&dir, json!({"event": "turn_done"})).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_note_is_one_notice_line_and_an_idle_chat_stays_idle() {
        let root = std::env::temp_dir().join(format!("practorum-note-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("ab")).unwrap();
        fs::write(root.join("ab/meta.json"), "{}").unwrap();
        fs::write(root.join("ab/messages.jsonl"), "{\"event\":\"turn_done\"}\n").unwrap();
        note_in(&root, "ab", "  Settings changed: Theme → Light  ").unwrap();
        let msgs = crate::read_messages(&root.join("ab"));
        assert_eq!(msgs.len(), 3);
        assert_eq!((msgs[1]["event"].as_str(), msgs[1]["kind"].as_str(), msgs[1]["text"].as_str()),
                   (Some("notice"), Some("settings"), Some("Settings changed: Theme → Light")));
        assert_eq!(msgs[2]["event"], "turn_done", "the thread still ends with a closed turn");
        assert!(note_in(&root, "ab", " ").is_err());
        assert!(note_in(&root, "ab", &"x".repeat(2001)).is_err());
        assert!(note_in(&root, "cd", "hi").is_err(), "no such chat");
        assert!(note_in(&root, "../x", "hi").is_err());
        assert_eq!(crate::read_messages(&root.join("ab")).len(), 3);
        // a turn that died (no engine, no turn_done) still reads as one that died
        fs::create_dir_all(root.join("cd")).unwrap();
        fs::write(root.join("cd/meta.json"), "{}").unwrap();
        fs::write(root.join("cd/messages.jsonl"), "{\"event\":\"turn_start\"}\n{\"event\":\"user\",\"text\":\"hi\"}\n").unwrap();
        note_in(&root, "cd", "Settings changed").unwrap();
        let msgs = crate::read_messages(&root.join("cd"));
        assert_eq!((msgs.len(), msgs[2]["event"].as_str()), (3, Some("notice")), "no turn_done hides the crash");
        // an empty thread stays idle
        fs::create_dir_all(root.join("ef")).unwrap();
        fs::write(root.join("ef/meta.json"), "{}").unwrap();
        fs::write(root.join("ef/messages.jsonl"), "").unwrap();
        note_in(&root, "ef", "Settings changed").unwrap();
        assert_eq!(crate::read_messages(&root.join("ef")).last().unwrap()["event"], "turn_done");
    }
}
