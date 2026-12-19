// Wiki: docs for a repo, written by one read-only agent call (practorum/wiki.py) into the app's state,
// `~/.practorum/wiki/<repo path, / as %2F>/`, never into the repo. Export copies them into `<repo>/docs/wiki/` on request.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{engine_alive, practorum_py, permissions, read_json, read_pid, repo_file,
            spawn_engine_with, state_dir};

const READ_CAP: usize = 4 * 1024 * 1024;

fn wiki_dir(state: &Path, repo: &str) -> PathBuf {
    repo_file(state, "wiki", repo).with_extension("")
}

/// A page's file name: the slug rule of practorum/wiki.py, so never a path.
fn valid_slug(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-')) && !s.starts_with('-')
}

/// Start writing the wiki in the background (a trusted repo only: the agent reads its files).
#[tauri::command(async)]
pub fn wiki_generate(repo: String, engine: String, model: Option<String>, home_override: Option<String>) -> Result<(), String> {
    crate::permissions::known(&repo)?;
    let home = crate::engine_home_of(home_override)?;
    generate_in(&state_dir(), &home, &repo, &engine, model)
}

pub(crate) fn generate_in(state: &Path, home: &Path, repo: &str, engine: &str, model: Option<String>) -> Result<(), String> {
    if !Path::new(repo).join(".git").exists() {
        return Err("choose a git repo first".into());
    }
    permissions::require_trusted_in(state, repo)?;
    let dir = wiki_dir(state, repo);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if read_pid(&dir.join("wiki.pid")).is_some_and(engine_alive) {
        return Err("the wiki is already being written".into());
    }
    // shown at once, before the engine writes its own
    fs::write(dir.join("status.json"), json!({"state": "running", "error": ""}).to_string()).map_err(|e| e.to_string())?;
    let mut cmd = practorum_py(home);
    cmd.arg("wiki").arg("--repo").arg(repo).arg("--out").arg(&dir).arg("--engine").arg(engine);
    if let Some(m) = model.filter(|s| !s.is_empty()) {
        cmd.arg("--model").arg(m);
    }
    // no connectors: the wiki only reads the repo
    spawn_engine_with(cmd, &dir, "wiki.pid", None, None)
}

/// The wiki of a repo: its pages (with their Markdown), when it was written, and whether it is being written now.
#[tauri::command(async)]
pub fn wiki_read(repo: String) -> Value {
    read_in(&state_dir(), &repo)
}

pub(crate) fn read_in(state: &Path, repo: &str) -> Value {
    let dir = wiki_dir(state, repo);
    let index = read_json(&dir.join("pages/index.json")).unwrap_or(json!({}));
    let mut pages = Vec::new();
    let mut size = 0;
    for p in index["pages"].as_array().into_iter().flatten() {
        let slug = p["slug"].as_str().unwrap_or("");
        if !valid_slug(slug) {
            continue;
        }
        let Ok(md) = fs::read_to_string(dir.join("pages").join(format!("{slug}.md"))) else { continue };
        size += md.len();
        if size > READ_CAP {
            break;
        }
        pages.push(json!({ "slug": slug, "title": p["title"].as_str().unwrap_or(slug), "markdown": md }));
    }
    let running = read_pid(&dir.join("wiki.pid")).is_some_and(engine_alive);
    let status = read_json(&dir.join("status.json")).unwrap_or(json!({}));
    let mut state_ = status["state"].as_str().unwrap_or("").to_string();
    let mut error = status["error"].as_str().unwrap_or("").to_string();
    if state_ == "running" && !running && dir.join("wiki.pid").exists() {
        (state_, error) = ("failed".into(), "the writer stopped unexpectedly (its log is engine.log in the wiki folder)".into());
    }
    json!({ "pages": pages, "generated": index["generated"], "engine": index["engine"], "running": running,
            "state": state_, "error": error, "folder": dir })
}

/// Copy the pages into the repo (`docs/wiki/<slug>.md`, replacing pages of the same name). Returns the folder.
/// A trusted repo only, and never through a symbolic link: `docs`, `docs/wiki` and each page file must be a real
/// folder or file inside the repo, so an export cannot write anywhere else.
#[tauri::command(async)]
pub fn wiki_export(repo: String) -> Result<String, String> {
    crate::permissions::known(&repo)?;
    export_in(&state_dir(), &repo)
}

pub(crate) fn export_in(state: &Path, repo: &str) -> Result<String, String> {
    if !Path::new(repo).join(".git").exists() {
        return Err("choose a git repo first".into());
    }
    permissions::require_trusted_in(state, repo)?;
    let wiki = read_in(state, repo);
    let pages = wiki["pages"].as_array().filter(|p| !p.is_empty()).ok_or("there is no wiki to export yet")?;
    let root = Path::new(repo).canonicalize().map_err(|e| e.to_string())?;
    let link = |p: &Path| format!("{} is a symbolic link, so the wiki is not written through it", p.display());
    let mut to = root.clone();
    for part in ["docs", "wiki"] {
        to.push(part);
        match fs::symlink_metadata(&to) {
            Ok(m) if m.file_type().is_symlink() => return Err(link(&to)),
            Ok(m) if !m.is_dir() => return Err(format!("{} is not a folder", to.display())),
            Ok(_) => {}
            Err(_) => fs::create_dir(&to).map_err(|e| e.to_string())?,   // never follows a link (a dangling one fails)
        }
    }
    if to.canonicalize().map_err(|e| e.to_string())? != to || !to.starts_with(&root) {
        return Err("the wiki folder is not inside the repo".into());
    }
    let files: Vec<(PathBuf, &str)> = pages.iter().map(|p| (to.join(format!("{}.md", p["slug"].as_str().unwrap_or_default())),
        p["markdown"].as_str().unwrap_or_default())).collect();
    for (f, _) in &files {   // all checked before any is written
        match fs::symlink_metadata(f) {
            Ok(m) if m.file_type().is_symlink() => return Err(link(f)),
            Ok(m) if !m.is_file() => return Err(format!("{} is not a file", f.display())),
            _ => {}
        }
    }
    for (f, md) in files {
        let mut open = fs::OpenOptions::new();
        open.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut open, libc::O_NOFOLLOW);   // a link made since the check
        std::io::Write::write_all(&mut open.open(&f).map_err(|e| e.to_string())?, md.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(to.to_string_lossy().into_owned())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn setup(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("practorum-wiki-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        (base.join("state"), repo)
    }

    fn pages(state: &Path, repo: &Path, list: &[(&str, &str)]) {
        let dir = wiki_dir(state, repo.to_str().unwrap()).join("pages");
        fs::create_dir_all(&dir).unwrap();
        let index: Vec<Value> = list.iter().map(|(s, t)| json!({"slug": s, "title": t})).collect();
        fs::write(dir.join("index.json"), json!({"pages": index, "generated": "2026-12-12T10:00:00Z"}).to_string()).unwrap();
        for (s, _) in list {
            let _ = fs::write(dir.join(format!("{s}.md")), format!("# {s}\n"));
        }
    }

    #[test]
    fn it_reads_pages_from_the_app_state_and_skips_names_that_are_not_slugs() {
        let (state, repo) = setup("read");
        let r = repo.to_str().unwrap();
        assert!(wiki_dir(&state, r).starts_with(state.join("wiki")), "outside the repo");
        assert_eq!(read_in(&state, r)["pages"], json!([]));
        pages(&state, &repo, &[("overview", "Overview"), ("../../etc/passwd", "Bad"), ("architecture", "Architecture")]);
        let w = read_in(&state, r);
        let slugs: Vec<&str> = w["pages"].as_array().unwrap().iter().map(|p| p["slug"].as_str().unwrap()).collect();
        assert_eq!(slugs, ["overview", "architecture"]);
        assert_eq!(w["pages"][0]["markdown"], "# overview\n");
        assert_eq!((w["generated"].as_str(), w["running"].as_bool()), (Some("2026-12-12T10:00:00Z"), Some(false)));
    }

    fn trust(state: &Path, repo: &Path, yes: bool) {
        fs::create_dir_all(state).unwrap();
        let mut t = serde_json::Map::new();
        t.insert(repo.canonicalize().unwrap().to_string_lossy().into_owned(), json!(yes));
        fs::write(state.join("trusted.json"), Value::Object(t).to_string()).unwrap();
    }

    #[test]
    fn export_writes_into_the_repo_only_when_asked_and_only_slug_names() {
        let (state, repo) = setup("export");
        let r = repo.to_str().unwrap();
        pages(&state, &repo, &[("overview", "Overview"), ("a/b", "Bad")]);
        assert!(export_in(&state, r).unwrap_err().starts_with(permissions::ASK), "a repo not yet trusted");
        trust(&state, &repo, false);
        assert!(export_in(&state, r).unwrap_err().contains("not trusted"));
        assert!(!repo.join("docs").exists(), "reading never writes into the repo");
        trust(&state, &repo, true);
        let to = export_in(&state, r).unwrap();
        assert_eq!(to, repo.canonicalize().unwrap().join("docs/wiki").to_string_lossy());
        let names: Vec<String> = fs::read_dir(repo.join("docs/wiki")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["overview.md"]);
        fs::remove_dir_all(repo.join("docs")).unwrap();
        let (state2, repo2) = setup("export-empty");
        trust(&state2, &repo2, true);
        assert!(export_in(&state2, repo2.to_str().unwrap()).unwrap_err().contains("no wiki"));
    }

    #[test]
    fn export_never_writes_through_a_symbolic_link() {
        use std::os::unix::fs::symlink;
        let (state, repo) = setup("links");
        let r = repo.to_str().unwrap();
        let outside = repo.parent().unwrap().join("outside");
        fs::create_dir_all(outside.join("wiki")).unwrap();
        pages(&state, &repo, &[("overview", "Overview")]);
        trust(&state, &repo, true);
        // a symlinked docs folder, then a symlinked docs/wiki
        symlink(&outside, repo.join("docs")).unwrap();
        assert!(export_in(&state, r).unwrap_err().contains("symbolic link"));
        fs::remove_file(repo.join("docs")).unwrap();
        fs::create_dir(repo.join("docs")).unwrap();
        symlink(outside.join("wiki"), repo.join("docs/wiki")).unwrap();
        assert!(export_in(&state, r).unwrap_err().contains("symbolic link"));
        fs::remove_file(repo.join("docs/wiki")).unwrap();
        // a page file that is a link (dangling or not) to a file outside
        fs::create_dir(repo.join("docs/wiki")).unwrap();
        fs::write(outside.join("target.md"), "keep").unwrap();
        symlink(outside.join("target.md"), repo.join("docs/wiki/overview.md")).unwrap();
        assert!(export_in(&state, r).unwrap_err().contains("symbolic link"));
        fs::remove_file(repo.join("docs/wiki/overview.md")).unwrap();
        symlink(outside.join("missing.md"), repo.join("docs/wiki/overview.md")).unwrap();
        assert!(export_in(&state, r).unwrap_err().contains("symbolic link"));
        assert_eq!(fs::read_to_string(outside.join("target.md")).unwrap(), "keep");
        assert!(!outside.join("missing.md").exists() && !outside.join("wiki/overview.md").exists() && !outside.join("overview.md").exists());
        // with the links gone it writes
        fs::remove_file(repo.join("docs/wiki/overview.md")).unwrap();
        export_in(&state, r).unwrap();
        assert_eq!(fs::read_to_string(repo.join("docs/wiki/overview.md")).unwrap(), "# overview\n");
    }

    #[test]
    fn writing_needs_a_trusted_git_repo() {
        let (state, repo) = setup("trust");
        let r = repo.to_str().unwrap();
        let home = std::env::temp_dir();
        assert!(generate_in(&state, &home, "/nonexistent", "fake", None).unwrap_err().contains("git repo"));
        assert!(generate_in(&state, &home, r, "fake", None).unwrap_err().starts_with(permissions::ASK));
        fs::create_dir_all(&state).unwrap();
        let mut t = serde_json::Map::new();
        t.insert(repo.canonicalize().unwrap().to_string_lossy().into_owned(), json!(false));
        fs::write(state.join("trusted.json"), Value::Object(t).to_string()).unwrap();
        assert!(generate_in(&state, &home, r, "fake", None).unwrap_err().contains("not trusted"));
    }
}
