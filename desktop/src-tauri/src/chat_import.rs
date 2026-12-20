// Sessions the claude and codex CLIs keep on disk, listed and imported as chats. The engine reads the files
// (practorum/sessions.py, next to the normalizers of a live turn) and checks the file is in the CLI's own folder.

use std::path::{Component, Path};

use serde_json::Value;

use super::{chats_root, practorum_py};
use crate::grants::NoGrants as _;

const KINDS: [&str; 2] = ["claude-code", "codex"];

/// What the webview sends, checked before it reaches the engine: a known CLI, and a plain absolute `.jsonl` path (as the
/// engine lists it: a Linux one on Windows too).
pub(crate) fn check(kind: &str, path: Option<&str>) -> Result<(), String> {
    if !KINDS.contains(&kind) {
        return Err("pick Claude Code or Codex".into());
    }
    if let Some(p) = path {
        let pp = Path::new(p);
        let plain = pp.has_root() && p.len() <= 4096 && !p.contains('\0')
            && pp.extension().is_some_and(|e| e == "jsonl")
            && pp.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
        if !plain {
            return Err("not a session file".into());
        }
    }
    Ok(())
}

fn run(kind: &str, file: Option<&str>, home_override: Option<String>) -> Result<Value, String> {
    check(kind, file)?;
    let home = crate::engine_home_of(home_override)?;
    let mut cmd = practorum_py(&home);
    cmd.arg("import-session").arg("--store").arg(chats_root()).arg(format!("--kind={kind}"));
    if let Some(f) = file {
        cmd.arg(format!("--file={f}"));
    }
    let out = cmd.no_grants_if_held().output().map_err(|e| format!("could not run the engine: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.trim().lines().last().filter(|l| !l.is_empty()).unwrap_or("the import failed").to_string());
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "the engine's answer could not be read".into())
}

/// The CLI's stored sessions, newest first: [{path, session_id, cwd, prompt, date, chat?}].
#[tauri::command(async)]
pub fn list_cli_sessions(kind: String, home_override: Option<String>) -> Result<Value, String> {
    run(&kind, None, home_override)
}

/// A chat made from one stored session (the one made before, for a session imported already). Returns its id.
#[tauri::command(async)]
pub fn import_cli_session(kind: String, path: String, home_override: Option<String>) -> Result<String, String> {
    let v = run(&kind, Some(&path), home_override)?;
    v["id"].as_str().filter(|id| super::valid_chat_id(id)).map(str::to_string).ok_or_else(|| "the engine made no chat".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_cli_and_a_plain_jsonl_path_go_to_the_engine() {
        assert!(check("claude-code", None).is_ok() && check("codex", Some("/Users/me/.codex/sessions/2026/12/01/rollout-x.jsonl")).is_ok());
        for (kind, path) in [("bash", None), ("claude-code", Some("relative/a.jsonl")), ("claude-code", Some("/a/../../etc/passwd.jsonl")),
                             ("codex", Some("/Users/me/.codex/sessions/a.json")), ("codex", Some("/a/b\0.jsonl"))] {
            assert!(check(kind, path).is_err(), "{kind} {path:?}");
        }
        let long = format!("/{}.jsonl", "a".repeat(5000));
        assert!(check("codex", Some(&long)).is_err());
    }
}
