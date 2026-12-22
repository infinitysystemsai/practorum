//! Automation commands of the Automations page that edit what runs left: the notes, skills and state, and a run's outcome.
use super::automation_cli;

/// Save the user's edit of an automation's notes; refused when a run wrote to them since `expect` (their sha256).
#[tauri::command(async)]
pub fn automation_notes_set(name: String, text: String, expect: String, home_override: Option<String>) -> Result<(), String> {
    automation_cli(home_override, &["notes".into(), format!("--name={name}"), format!("--expect={expect}")], &text).map(|_| ())
}

/// An automation's state.json and skill files, each with its sha256 (what an edit starts from).
#[tauri::command(async)]
pub fn automation_files(name: String, home_override: Option<String>) -> Result<serde_json::Value, String> {
    serde_json::from_str(&automation_cli(home_override, &["files".into(), format!("--name={name}")], "")?)
        .map_err(|e| format!("unexpected answer from the engine: {e}"))
}

/// Save the user's edit of state.json or of one skill (`skills/<name>.md`), or remove the skill; refused when a run
/// wrote to it since `expect` (its sha256). The engine checks the path: nothing else in the folder, never a link.
#[tauri::command(async)]
pub fn automation_file_set(name: String, path: String, text: String, expect: String, delete: Option<bool>, home_override: Option<String>) -> Result<(), String> {
    let mut args = vec!["file".into(), format!("--name={name}"), format!("--path={path}"), format!("--expect={expect}")];
    if delete == Some(true) {
        args.push("--delete".into());
    }
    automation_cli(home_override, &args, &text).map(|_| ())
}

/// Mark a finished run's outcome by hand (did_work, no_op, failed): the counts and the health check go by it.
#[tauri::command(async)]
pub fn automation_override(name: String, ts: String, result: String, home_override: Option<String>) -> Result<(), String> {
    automation_cli(home_override, &["override".into(), format!("--name={name}"), format!("--ts={ts}"), format!("--result={result}")], "").map(|_| ())
}

/// The app's CI workflows the repo has, each with its last runs (from gh).
#[tauri::command(async)]
pub fn ci_workflows_status(repo: String, home_override: Option<String>) -> Result<serde_json::Value, String> {
    crate::permissions::known(&repo)?;
    serde_json::from_str(&automation_cli(home_override, &["ci-status".into(), format!("--repo={repo}")], "")?)
        .map_err(|e| format!("unexpected answer from the engine: {e}"))
}

/// Remove one of them: the deletion is committed on a new branch, never pushed.
#[tauri::command(async)]
pub fn ci_workflow_remove(repo: String, template: String, home_override: Option<String>) -> Result<serde_json::Value, String> {
    crate::permissions::known(&repo)?;
    crate::permissions::require_trusted_in(&crate::state_dir(), &repo)?;   // it commits in the repo
    serde_json::from_str(&automation_cli(home_override, &["ci-remove".into(), format!("--repo={repo}"), format!("--template={template}")], "")?)
        .map_err(|e| format!("unexpected answer from the engine: {e}"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn notes_and_overrides_go_to_the_engine_as_single_arguments_with_the_text_on_stdin() {
        let home = std::env::temp_dir().join(format!("practorum-autos-{}", std::process::id()));
        std::fs::create_dir_all(home.join("practorum")).unwrap();
        std::fs::write(home.join("practorum/__init__.py"), "").unwrap();
        std::fs::write(home.join("practorum/cli.py"), "import sys, json\nprint(json.dumps({'args': sys.argv[1:], 'stdin': sys.stdin.read()}))\n").unwrap();
        let h = Some(home.to_string_lossy().into_owned());
        let out = automation_cli(h.clone(), &["notes".into(), "--name=n".into(), "--expect=ab".into()], "- my note").unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["args"], serde_json::json!(["automation", "notes", "--name=n", "--expect=ab"]));
        assert_eq!(v["stdin"], "- my note");
        automation_notes_set("n".into(), "x".into(), "ab".into(), h.clone()).unwrap();
        automation_override("n".into(), "2026-12-12T09:00:00Z".into(), "no_op".into(), h.clone()).unwrap();
        let out = automation_cli(h.clone(), &["file".into(), "--name=n".into(), "--path=skills/a.md".into(), "--expect=ab".into()], "# A").unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap()["stdin"], "# A");
        automation_file_set("n".into(), "skills/a.md".into(), "x".into(), "ab".into(), Some(true), h.clone()).unwrap();
        assert!(automation_files("n".into(), h).unwrap()["args"][1] == "files");
    }
}
