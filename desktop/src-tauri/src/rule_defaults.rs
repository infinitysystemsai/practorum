// The rules editor's built-in lists (practorum/permissions.py): shown greyed, each with a switch kept in the global
// rules file (<state>/permissions.json) as `"<key>": false` while it is off. Absent means on.

use std::path::Path;

use serde_json::{json, Map, Value};

/// Keep in step with DEFAULT_ASK in practorum/permissions.py (a test checks it).
pub const DEFAULT_ASK: [&str; 26] = ["rm -rf", "rm -fr", "rm -r", "rm -R", "rm --recursive", "Bash(rm * -r*)", "Bash(rm * -R*)",
    "Bash(rm * -fr*)", "Bash(*/rm *)", "git push --force", "git push -f", "git push --force-with-lease", "Bash(git push * --force*)",
    "Bash(git push * -f*)", "Bash(git push * +*)", "git reset --hard", "git clean -f", "sudo", "Bash(*/sudo *)",
    "chmod -R 777", "dd if=", "dd of=", "mkfs", "diskutil erase", "security", "Bash(*/security *)"];

/// Keep in step with DENY_READS in practorum/permissions.py (a test checks it).
pub const DENY_READS: [&str; 13] = ["Read(./.env)", "Read(./.env.*)", "Read(**/.env)", "Read(**/.env.*)", "Read(**/*.pem)", "Read(**/*.key)",
    "Read(**/id_rsa)", "Read(**/id_ed25519)", "Read(**/id_ecdsa)", "Read(**/id_dsa)", "Read(~/.ssh/**)", "Read(~/.aws/**)", "Read(~/.gnupg/**)"];

/// (key, patterns shown, on when the file does not say)
fn lists() -> Vec<(&'static str, Vec<&'static str>, bool)> {
    vec![("default_ask", DEFAULT_ASK.to_vec(), true), ("deny_secret_reads", DENY_READS.to_vec(), true), ("risk_based", vec![], false)]
}

fn read(state: &Path) -> Map<String, Value> {
    std::fs::read_to_string(state.join("permissions.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn defaults_in(state: &Path) -> Value {
    let file = read(state);
    Value::Object(lists().into_iter().map(|(k, p, default)| {
        let on = file.get(k).and_then(Value::as_bool).unwrap_or(default);
        (k.to_string(), json!({ "on": on, "patterns": p }))
    }).collect())
}

/// The question before a switch makes builds less strict:
/// title, `default_ask` off, `deny_secret_reads` off, `risk_based` on, and the button.
pub const OFF_QUESTION: [&str; 5] = ["Let builds ask you less?",
    "Builds then run risky commands such as rm -rf, git push --force and sudo without asking you first.",
    "Agents may then read secret files such as .env, private keys and ~/.ssh.",
    "Calls that surely only read then run without asking you; deletes and unclear shell lines still ask.", "Change It"];

/// `ask`: the user's yes before a switch goes the less strict way: `default_ask` or `deny_secret_reads` off, or
/// `risk_based` on (what builds may then do unasked).
fn set_in(state: &Path, key: &str, on: bool, ask: impl FnOnce(&str) -> bool) -> Result<Value, String> {
    let Some(&(_, _, default)) = lists().iter().find(|(k, _, _)| *k == key) else { return Err("no such list".into()) };
    let mut file = read(state);
    let was = file.get(key).and_then(Value::as_bool).unwrap_or(default);
    let looser = if key == "risk_based" { !was && on } else { was && !on };
    if looser && !ask(key) {
        return Err("the rule stays on: the user did not agree".into());
    }
    if on == default { file.remove(key); } else { file.insert(key.into(), json!(on)); }
    std::fs::create_dir_all(state).map_err(|e| e.to_string())?;
    let p = state.join("permissions.json");
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&Value::Object(file)).unwrap()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(defaults_in(state))
}

#[tauri::command]
pub fn permission_defaults() -> Value {
    defaults_in(&crate::state_dir())
}

#[tauri::command(async)]
pub fn set_permission_default(app: tauri::AppHandle, key: String, on: bool) -> Result<Value, String> {
    use crate::permissions::ask_native;
    set_in(&crate::state_dir(), &key, on, |k| {
        let what = match k { "default_ask" => OFF_QUESTION[1], "deny_secret_reads" => OFF_QUESTION[2], _ => OFF_QUESTION[3] };
        ask_native(&app, OFF_QUESTION[0], what, OFF_QUESTION[4], None) == Some(true)
    })
}

/// Which rule decides `command` in a build in `repo` (practorum/permissions.py `winner`): {result, rule, tokens, parts}.
fn test_rule_in(home: &Path, state: &Path, repo: &str, command: &str) -> Result<Value, String> {
    if command.trim().is_empty() || command.len() > 2000 {
        return Err("type a command of at most 2000 characters".into());
    }
    let mut cmd = std::process::Command::new(crate::python());
    cmd.current_dir(home).env("PYTHONPATH", home).env("PRACTORUM_STATE", state).args(["-B", "-m", "practorum.permissions"])
        .arg(format!("--repo={repo}"));
    let out = crate::run_with_stdin(cmd, command).map_err(|e| format!("could not run the engine: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "the engine gave no answer".into())
}

#[tauri::command(async)]
pub fn test_permission_rule(repo: Option<String>, command: String) -> Result<Value, String> {
    crate::permissions::known(repo.as_deref().unwrap_or(""))?;
    test_rule_in(&crate::practorum_home(), &crate::state_dir(), repo.as_deref().unwrap_or(""), &command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_match_the_engine_and_their_switches_survive_a_rules_save() {
        let py = include_str!("../../../practorum/permissions.py");
        for p in DEFAULT_ASK.iter().chain(&DENY_READS) {
            assert!(py.contains(&format!("\"{p}\"")), "{p} is in practorum/permissions.py");
        }
        let state = std::env::temp_dir().join(format!("practorum-rule-defaults-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        assert_eq!(defaults_in(&state)["default_ask"]["on"], json!(true), "on until switched off");
        let never = |_: &str| -> bool { panic!("no question here") };
        assert!(set_in(&state, "default_ask", false, |k| { assert_eq!(k, "default_ask"); false }).is_err(), "no: it stays on");
        assert_eq!(defaults_in(&state)["default_ask"]["on"], json!(true));
        assert_eq!(set_in(&state, "default_ask", false, |_| true).unwrap()["default_ask"]["on"], json!(false));
        assert_eq!(set_in(&state, "default_ask", false, never).unwrap()["default_ask"]["on"], json!(false), "off already: no question");
        crate::run_settings::write_permissions_in(&state, "", [&["npm test".to_string()], &[], &[]], |_| true).unwrap();
        assert_eq!(defaults_in(&state)["default_ask"]["on"], json!(false), "saving the rules keeps the switch");
        assert_eq!(crate::run_settings::read_permissions_in(&state, "")["allow"], json!(["npm test"]));
        assert_eq!(set_in(&state, "default_ask", true, never).unwrap()["default_ask"]["on"], json!(true));
        assert!(set_in(&state, "allow", false, never).is_err());
        assert_eq!(defaults_in(&state)["risk_based"]["on"], json!(false), "risk-based approvals are off until switched on");
        assert!(set_in(&state, "risk_based", true, |k| { assert_eq!(k, "risk_based"); false }).is_err(), "on is the less strict way");
        assert_eq!(set_in(&state, "risk_based", true, |_| true).unwrap()["risk_based"]["on"], json!(true));
        assert_eq!(read(&state).get("risk_based"), Some(&json!(true)));
        crate::run_settings::write_permissions_in(&state, "", [&[], &[], &["git push --force".to_string()]], |_| true).unwrap();
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let got = test_rule_in(&engine, &state, "", "git status; git push --force origin").unwrap();
        assert_eq!((got["result"].as_str(), got["rule"].as_str()), (Some("block"), Some("git push --force")));
        assert_eq!(test_rule_in(&engine, &state, "", "echo $(ls)").unwrap()["result"], "ask", "fails closed");
        let _ = std::fs::remove_dir_all(state);
    }
}
