// Projects: a name, a repo and the defaults a new run starts from.
//
// Saved in `<state>/projects.json` as `{"projects": [{"name", "repo", "defaults": {...}}]}`.
// `defaults` holds only what the user saved for the project (engine, validator, models, efforts,
// approvePlan); a key that is missing falls back to the app's own settings. `"archived": true` keeps a project
// (and its runs) but leaves it out of the lists the user picks from.
// A missing file is no projects. An unreadable one is read as no projects and is kept as
// `projects.json.bad` before the next save, so a bad file never costs data.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{git, git_dir, read_json, state_dir};

fn file(state: &Path) -> PathBuf {
    state.join("projects.json")
}

/// The saved projects; `None` when the file exists but cannot be read as a list of projects.
fn load(state: &Path) -> Option<Vec<Value>> {
    let p = file(state);
    if !p.exists() {
        return Some(Vec::new());
    }
    read_json(&p)?.get("projects")?.as_array().cloned()
}

pub(crate) fn load_or_empty(state: &Path) -> Vec<Value> {
    load(state).unwrap_or_default()
}

fn store(state: &Path, list: &[Value]) -> Result<(), String> {
    let p = file(state);
    fs::create_dir_all(state).map_err(|e| e.to_string())?;
    if load(state).is_none() {
        fs::rename(&p, state.join("projects.json.bad")).map_err(|e| e.to_string())?;
    }
    // temp file + rename: a crash mid-write never leaves half a file
    let tmp = state.join("projects.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&json!({ "projects": list })).unwrap())
        .and_then(|_| fs::rename(&tmp, &p))
        .map_err(|e| e.to_string())
}

fn name_of(p: &Value) -> &str {
    p.get("name").and_then(Value::as_str).unwrap_or("")
}

#[tauri::command]
pub fn list_projects() -> Vec<Value> {
    load_or_empty(&state_dir())
}

/// Add a project, or replace the one named `previous` (an edit or a rename). Returns the new list.
#[tauri::command(async)]
pub fn save_project(mut project: Value, previous: Option<String>) -> Result<Vec<Value>, String> {
    // the repo becomes known: one the app knows already, or one the user picked in the core's folder picker; kept as
    // it was resolved
    let repo = crate::permissions::new_folder(project.get("repo").and_then(Value::as_str).unwrap_or(""))?;
    if !repo.is_empty() {
        project["repo"] = Value::String(repo);
    }
    save_in(&state_dir(), project, previous)
}

fn save_in(state: &Path, project: Value, previous: Option<String>) -> Result<Vec<Value>, String> {
    let name = name_of(&project).trim().to_string();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("give the project a name (at most 80 characters)".into());
    }
    let repo = project.get("repo").and_then(Value::as_str).unwrap_or("");
    let dir = git_dir(repo)?;
    // runs live in `<top>/.practorum`, so a project is always the top of its repo
    let top = git(&dir, &["rev-parse", "--show-toplevel"])?.trim().to_string();
    let defaults = project.get("defaults").cloned().unwrap_or(json!({}));
    if !defaults.is_object() {
        return Err("project defaults must be an object".into());
    }
    let archived = match project.get("archived") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("archived is true or false".into()),
    };
    let mut list = load_or_empty(state);
    let prev = previous.unwrap_or_default();
    list.retain(|p| name_of(p) != prev);
    if list.iter().any(|p| name_of(p).eq_ignore_ascii_case(&name)) {
        return Err(format!("a project named {name:?} already exists"));
    }
    let mut entry = json!({ "name": name, "repo": top, "defaults": defaults });
    if archived {
        entry["archived"] = json!(true);
    }
    match list.iter().position(|p| name_of(p) > name.as_str()) {
        Some(i) => list.insert(i, entry),
        None => list.push(entry),
    }
    store(state, &list)?;
    Ok(list)
}

/// Forget a project. Its repo and runs are left alone.
#[tauri::command]
pub fn delete_project(name: String) -> Result<Vec<Value>, String> {
    delete_in(&state_dir(), &name)
}

fn delete_in(state: &Path, name: &str) -> Result<Vec<Value>, String> {
    let mut list = load_or_empty(state);
    let before = list.len();
    list.retain(|p| name_of(p) != name);
    if list.len() == before {
        return Err(format!("no project named {name:?}"));
    }
    store(state, &list)?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-proj-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn repo(name: &str) -> String {
        let d = tmp(name);
        assert!(Command::new("git").arg("init").arg("-q").arg(&d).status().unwrap().success());
        git(&d, &["rev-parse", "--show-toplevel"]).unwrap().trim().to_string()
    }

    #[test]
    fn a_missing_file_is_no_projects() {
        assert!(load_or_empty(&tmp("missing")).is_empty());
    }

    #[test]
    fn a_corrupt_file_reads_as_empty_and_is_kept_aside_on_save() {
        let state = tmp("corrupt");
        fs::write(file(&state), "{not json").unwrap();
        assert!(load_or_empty(&state).is_empty());
        let r = repo("corrupt-repo");
        let list = save_in(&state, json!({"name": "a", "repo": r}), None).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(fs::read_to_string(state.join("projects.json.bad")).unwrap(), "{not json");
        assert_eq!(load_or_empty(&state).len(), 1);
    }

    #[test]
    fn rename_keeps_repo_and_archive_hides_it() {
        let state = tmp("rename-archive");
        let r = repo("rename-archive-repo");
        save_in(&state, json!({"name": "web", "repo": r, "defaults": {"engine": "codex"}}), None).unwrap();
        // a rename is a display name: the repo and the defaults stay
        let list = save_in(&state, json!({"name": "Web app", "repo": r, "defaults": {"engine": "codex"}}), Some("web".into())).unwrap();
        assert_eq!((&list[0]["name"], &list[0]["repo"], &list[0]["defaults"]["engine"]), (&json!("Web app"), &json!(r), &json!("codex")));
        assert!(list[0].get("archived").is_none());
        // archived: kept in the file (its runs too), left out of the projects shown
        let list = save_in(&state, json!({"name": "Web app", "repo": r, "defaults": {}, "archived": true}), Some("Web app".into())).unwrap();
        assert_eq!(list[0]["archived"], true);
        let shown = |l: &[Value]| l.iter().filter(|p| p["archived"] != true).count();   // what the UI offers
        assert_eq!(shown(&list), 0);
        let list = save_in(&state, json!({"name": "Web app", "repo": r, "defaults": {}, "archived": false}), Some("Web app".into())).unwrap();
        assert_eq!(shown(&list), 1);
        assert!(save_in(&state, json!({"name": "x", "repo": r, "archived": "yes"}), None).is_err());
    }

    #[test]
    fn save_checks_name_repo_and_uniqueness() {
        let state = tmp("validate");
        let r = repo("validate-repo");
        let sub = Path::new(&r).join("src");
        fs::create_dir_all(&sub).unwrap();
        assert!(save_in(&state, json!({"name": " ", "repo": r}), None).is_err());
        assert!(save_in(&state, json!({"name": "x", "repo": "/no/such/folder"}), None).is_err());
        assert!(save_in(&state, json!({"name": "x", "repo": tmp("not-git").to_string_lossy()}), None).is_err());
        assert!(save_in(&state, json!({"name": "x", "repo": r, "defaults": "fast"}), None).is_err());
        // a subfolder is saved as the top of its repo
        let list = save_in(&state, json!({"name": "web", "repo": sub.to_string_lossy(), "defaults": {"engine": "codex"}}), None).unwrap();
        assert_eq!(list[0]["repo"], json!(r));
        assert_eq!(list[0]["defaults"]["engine"], "codex");
        let dup = save_in(&state, json!({"name": "WEB", "repo": r}), None).unwrap_err();
        assert!(dup.contains("already exists"), "{dup}");
        // an edit replaces the entry it names, also under a new name
        let list = save_in(&state, json!({"name": "site", "repo": r, "defaults": {"approvePlan": false}}), Some("web".into())).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["name"], "site");
        assert!(delete_in(&state, "web").is_err());
        assert!(delete_in(&state, "site").unwrap().is_empty());
        assert!(load_or_empty(&state).is_empty());
    }
}
