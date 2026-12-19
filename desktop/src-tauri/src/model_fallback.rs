// Settings › Model sources › Fallback models: the models Claude Code switches to when the chosen one is overloaded,
// per role (build, plan, chat), kept in <state>/fallback-models.json for the engine (practorum/engine/cli_agent.py
// fallback_for, which passes them as --fallback-model). Codex has no such option.

use std::path::Path;

use serde_json::{json, Map, Value};

const ROLES: [&str; 3] = ["build", "plan", "chat"];

/// Up to five model ids, comma-separated, as the engine's _MODEL_IDS takes them.
fn valid(v: &str) -> bool {
    let ok = |m: &str| !m.is_empty() && m.len() <= 120 && m.as_bytes()[0].is_ascii_alphanumeric()
        && m.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:@/-".contains(&b));
    let parts: Vec<&str> = v.split(',').collect();
    parts.len() <= 5 && parts.iter().all(|m| ok(m))
}

fn read_in(state: &Path) -> Value {
    let v: Value = std::fs::read_to_string(state.join("fallback-models.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    Value::Object(ROLES.iter().map(|r| (r.to_string(), json!(v[*r].as_str().unwrap_or("")))).collect())
}

fn write_in(state: &Path, models: &Map<String, Value>) -> Result<Value, String> {
    let mut out = Map::new();
    for r in ROLES {
        let v = models.get(r).and_then(Value::as_str).unwrap_or("").replace(' ', "");
        if !v.is_empty() && !valid(&v) {
            return Err(format!("{v}: give model ids, separated by commas"));
        }
        out.insert(r.into(), json!(v));
    }
    std::fs::create_dir_all(state).map_err(|e| e.to_string())?;
    let p = state.join("fallback-models.json");
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, Value::Object(out).to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(read_in(state))
}

#[tauri::command]
pub fn read_fallback_models() -> Value {
    read_in(&crate::state_dir())
}

#[tauri::command]
pub fn write_fallback_models(models: Map<String, Value>) -> Result<Value, String> {
    write_in(&crate::state_dir(), &models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_models_are_model_ids_per_role() {
        let state = std::env::temp_dir().join(format!("practorum-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let m = |v: Value| v.as_object().unwrap().clone();
        assert_eq!(read_in(&state), json!({ "build": "", "plan": "", "chat": "" }));
        let got = write_in(&state, &m(json!({ "chat": "claude-sonnet-5-5, claude-haiku-5-5", "other": "x" }))).unwrap();
        assert_eq!(got, json!({ "build": "", "plan": "", "chat": "claude-sonnet-5-5,claude-haiku-5-5" }));
        assert!(write_in(&state, &m(json!({ "build": "--dangerously-skip-permissions" }))).is_err());
        assert!(write_in(&state, &m(json!({ "build": "a b;c" }))).is_err());
        let _ = std::fs::remove_dir_all(state);
    }
}
