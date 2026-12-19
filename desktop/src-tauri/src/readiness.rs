// The readiness report of a project: the checks a run's gate makes before its first build (practorum/readiness.py),
// on demand. The last result is kept in `<state>/readiness/<repo path, / as %2F>.json` and shown until the next check.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{practorum_py, permissions, projects, read_json, state_dir};

fn file(state: &Path, repo: &str) -> PathBuf {
    state.join("readiness").join(format!("{}.json", repo.replace('%', "%25").replace('/', "%2F").replace('\\', "%5C").replace(':', "%3A")))
}

fn criteria_file(state: &Path, repo: &str) -> PathBuf {
    file(state, repo).with_extension("criteria.json")
}

fn is_project(state: &Path, repo: &str) -> bool {
    projects::load_or_empty(state).iter().any(|p| p["repo"] == repo)
}

fn criteria_in(state: &Path, repo: &str) -> Value {
    read_json(&criteria_file(state, repo)).filter(Value::is_array).unwrap_or_else(|| Value::Array(vec![]))
}

/// Each criterion: a name and category, a level 1-5, and a file that must be in the repo or a command that must pass.
fn valid_criterion(c: &Value) -> Result<(), String> {
    let text = |k: &str, max: usize| c[k].as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= max)
        .ok_or_else(|| format!("each criterion needs a {k} of at most {max} characters"));
    let (_, _, value) = (text("name", 80)?, text("category", 40)?, text("value", 300)?);
    if !matches!(c["level"].as_u64(), Some(1..=5)) {
        return Err("the level is 1 to 5".into());
    }
    match c["kind"].as_str() {
        Some("command") => Ok(()),
        Some("file") if !value.starts_with('/') && !value.split('/').any(|p| p == "..") => Ok(()),
        Some("file") => Err("a file criterion names a path inside the repo".into()),
        _ => Err("a criterion checks a file or a command".into()),
    }
}

fn save_criteria_in(state: &Path, repo: &str, criteria: Value) -> Result<Value, String> {
    if !is_project(state, repo) {
        return Err("add the repo as a project first".into());
    }
    let list = criteria.as_array().ok_or("the criteria are a list")?;
    if list.len() > 50 {
        return Err("at most 50 criteria".into());
    }
    list.iter().try_for_each(valid_criterion)?;
    let path = criteria_file(state, repo);
    permissions::write_json(&path, &criteria)?;
    Ok(criteria)
}

/// The project's own readiness criteria, kept in the app's state (never in the repo, which anyone could have written).
#[tauri::command]
pub fn readiness_criteria(repo: String) -> Value {
    criteria_in(&state_dir(), &repo)
}

#[tauri::command]
pub fn set_readiness_criteria(repo: String, criteria: Value) -> Result<Value, String> {
    save_criteria_in(&state_dir(), &repo, criteria)
}

/// The last report (null when there is none), or with `refresh` a new one. The repo must be a saved project:
/// the check runs its worktree setup command.
#[tauri::command(async)]
pub fn project_readiness(repo: String, refresh: bool, engine: Option<String>, validator: Option<String>,
                         sandbox: Option<bool>, home_override: Option<String>) -> Result<Value, String> {
    let home = crate::engine_home_of(home_override)?;
    report_in(&state_dir(), &home, &repo, refresh, engine, validator, sandbox != Some(false))
}

fn report_in(state: &Path, home: &Path, repo: &str, refresh: bool, engine: Option<String>, validator: Option<String>,
             sandbox: bool) -> Result<Value, String> {
    if !is_project(state, repo) {
        return Err("add the repo as a project first".into());
    }
    let path = file(state, repo);
    if !refresh {
        return Ok(read_json(&path).map(with_defaults).unwrap_or(Value::Null));
    }
    let mut cmd = practorum_py(home);
    cmd.arg("readiness").arg(format!("--repo={repo}"));
    for (flag, v) in [("--engine", engine), ("--validator-engine", validator)] {
        if let Some(v) = v.filter(|s| !s.is_empty()) {
            cmd.arg(format!("{flag}={v}"));
        }
    }
    if !sandbox {
        cmd.arg("--no-sandbox");
    }
    let own = criteria_file(state, repo);
    if own.is_file() {
        cmd.arg(format!("--criteria={}", own.display()));
        // a command criterion may run the repo's code: only in a folder the user trusts, as a run would
        if permissions::trusted(state, Path::new(repo)) {
            cmd.arg("--run-criteria");
        }
    }
    let out = cmd.output().map_err(|e| format!("could not run the checks: {e}"))?;
    let report: Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        err.chars().skip(err.chars().count().saturating_sub(400)).collect::<String>()
    })?;
    permissions::write_json(&path, &report)?;
    Ok(report)
}

/// The macOS print panel for the window (its PDF button saves the page); the page's print style shows only the report.
#[tauri::command]
pub fn print_page(window: tauri::WebviewWindow) -> Result<(), String> {
    window.print().map_err(|e| e.to_string())
}

/// A report from before the scored criteria: its gate checks become level-1 criteria, commit and branch are empty.
fn with_defaults(mut r: Value) -> Value {
    if r.get("criteria").is_some() || !r.is_object() {
        return r;
    }
    let crit: Vec<Value> = r["checks"].as_array().into_iter().flatten().map(|c| {
        let ok = c["ok"].as_bool().unwrap_or(false);
        serde_json::json!({"name": c["name"], "category": "Gate", "level": 1, "ok": ok, "score": ok as u8, "rationale": c["detail"]})
    }).collect();
    let passed = crit.iter().filter(|c| c["ok"] == true).count();
    r["level"] = (crit.iter().all(|c| c["ok"] == true) as u8).into();
    r["score"] = (passed * 100 / crit.len().max(1)).into();
    r["criteria"] = crit.into();
    r["commit"] = "".into();
    r["branch"] = "".into();
    r
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    #[test]
    fn custom_criteria_are_saved_per_project() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let state = std::env::temp_dir().join(format!("practorum-crit-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("projects.json"), serde_json::json!({"projects": [{"name": "a", "repo": "/a"}, {"name": "b", "repo": "/b"}]}).to_string()).unwrap();
        let one = serde_json::json!([{"name": "has CODEOWNERS", "category": "Ownership", "level": 3, "kind": "file", "value": "CODEOWNERS"}]);
        assert_eq!(save_criteria_in(&state, "/a", one.clone()).unwrap(), one);
        assert_eq!(criteria_in(&state, "/a"), one);
        assert_eq!(criteria_in(&state, "/b"), serde_json::json!([]), "another project has its own");
        assert!(save_criteria_in(&state, "/c", one.clone()).is_err(), "not a project");
        for bad in [serde_json::json!([{"name": "", "category": "c", "level": 1, "kind": "file", "value": "x"}]),
                    serde_json::json!([{"name": "n", "category": "c", "level": 6, "kind": "file", "value": "x"}]),
                    serde_json::json!([{"name": "n", "category": "c", "level": 1, "kind": "shell", "value": "x"}]),
                    serde_json::json!([{"name": "n", "category": "c", "level": 1, "kind": "file", "value": "../x"}]),
                    serde_json::json!([{"name": "n", "category": "c", "level": 1, "kind": "command", "value": ""}])] {
            assert!(save_criteria_in(&state, "/a", bad.clone()).is_err(), "{bad}");
        }
        assert_eq!(save_criteria_in(&state, "/a", serde_json::json!([])).unwrap(), serde_json::json!([]));
        assert_eq!(criteria_in(&state, "/a"), serde_json::json!([]), "deleted");
    }

    #[test]
    fn an_old_report_without_criteria_still_reads() {
        let old = serde_json::json!({"ok": false, "at": 1, "commands_from": "", "checks": [
            {"name": "tool: git", "ok": true, "detail": "found"}, {"name": "clean checkout", "ok": false, "detail": "dirty"}]});
        let r = with_defaults(old);
        assert_eq!(r["criteria"].as_array().unwrap().len(), 2, "{r}");
        assert_eq!(r["criteria"][1]["category"], "Gate");
        assert_eq!(r["criteria"][1]["level"], 1);
        assert_eq!(r["criteria"][1]["rationale"], "dirty");
        assert_eq!(r["level"], 0, "a failed gate check: no level");
        assert_eq!(r["score"], 50);
        assert_eq!((r["commit"].as_str(), r["branch"].as_str()), (Some(""), Some("")));
        let new = serde_json::json!({"ok": true, "at": 1, "checks": [], "criteria": [], "level": 3, "score": 70, "commit": "abc", "branch": "main"});
        assert_eq!(with_defaults(new.clone()), new, "a new report is left as it is");
    }

    #[test]
    fn a_report_is_made_for_a_project_only_and_kept() {
        if Command::new("python3").arg("--version").output().is_err() {
            return;
        }
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("practorum-ready-{}-{nanos}", std::process::id()));
        let (state, repo) = (root.join("state"), root.join("repo"));
        fs::create_dir_all(&repo).unwrap();
        let g = |a: &[&str]| assert!(Command::new("git").current_dir(&repo).args(a).output().unwrap().status.success());
        g(&["init", "-q"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "init"]);
        let top = crate::git(&repo, &["rev-parse", "--show-toplevel"]).unwrap().trim().to_string();
        let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(report_in(&state, &home, &top, true, None, None, false).is_err(), "not a project yet");
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("projects.json"), serde_json::json!({"projects": [{"name": "p", "repo": top}]}).to_string()).unwrap();
        assert_eq!(report_in(&state, &home, &top, false, None, None, false).unwrap(), Value::Null, "nothing checked yet");
        let r = report_in(&state, &home, &top, true, Some("fake".into()), None, false).unwrap();
        assert_eq!(r["ok"], true, "{r}");
        assert!(r["checks"].as_array().unwrap().iter().any(|c| c["name"] == "clean checkout"));
        assert_eq!(report_in(&state, &home, &top, false, None, None, false).unwrap(), r, "the last report is kept");
        assert!(report_in(&state, &home, &top, true, Some("nope".into()), None, false).is_err(), "an engine error is said");
    }
}
