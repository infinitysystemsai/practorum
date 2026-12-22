//! The context size at which a plain chat is compacted before its next turn, per engine (Settings › Chats), kept in
//! `<state>/chat-compact.json` for practorum/chat.py. No entry: only the CLI's own compaction.

use std::path::Path;

use serde_json::{json, Value};

const MAX: u64 = 2_000_000;

fn set(state: &Path, engine: &str, tokens: u64) -> Result<Value, String> {
    if !matches!(engine, "claude-code" | "codex" | "grok") {
        return Err("chats compact on claude-code, codex or grok".into());
    }
    if tokens > MAX || (1..10_000).contains(&tokens) {
        return Err(format!("give 0 (never) or a size from 10000 to {MAX} tokens"));
    }
    let file = state.join("chat-compact.json");
    let mut all = crate::read_json(&file).filter(Value::is_object).unwrap_or(json!({}));
    let map = all.as_object_mut().unwrap();
    if tokens == 0 {
        map.remove(engine);
    } else {
        map.insert(engine.into(), json!(tokens));
    }
    std::fs::create_dir_all(state).map_err(|e| e.to_string())?;
    crate::unread::write_replace(&file.with_extension("json.tmp"), &file, all.to_string().as_bytes()).map_err(|e| e.to_string())?;
    Ok(all)
}

#[tauri::command]
pub fn chat_compact() -> Value {
    crate::read_json(&crate::state_dir().join("chat-compact.json")).filter(Value::is_object).unwrap_or(json!({}))
}

#[tauri::command]
pub fn set_chat_compact(engine: String, tokens: u64) -> Result<Value, String> {
    set(&crate::state_dir(), &engine, tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_kept_per_engine_and_checked() {
        let d = std::env::temp_dir().join(format!("chat-compact-{}", std::process::id()));
        assert_eq!(set(&d, "claude-code", 150_000).unwrap(), json!({"claude-code": 150_000}));
        assert_eq!(set(&d, "codex", 90_000).unwrap()["codex"], 90_000);
        assert_eq!(set(&d, "claude-code", 0).unwrap(), json!({"codex": 90_000}), "0 removes it");
        assert!(set(&d, "sh", 100_000).is_err());
        assert!(set(&d, "codex", 5).is_err(), "too small to be meant");
        assert!(set(&d, "codex", MAX + 1).is_err());
        assert_eq!(crate::read_json(&d.join("chat-compact.json")).unwrap(), json!({"codex": 90_000}));
    }
}
