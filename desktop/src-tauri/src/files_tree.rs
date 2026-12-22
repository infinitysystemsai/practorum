//! The Files panel's tree, one folder at a time, so a repository of any size lists (no cap) and what git ignores is
//! left out; a search over every file that returns at most 200 hits; and the files changed lately, for the panel's
//! empty state. The webview names the folder and the path, so both are checked here.

use serde::Serialize;
use std::path::{Component, Path, PathBuf};
use crate::grants::NoGrants as _;

/// The most files a search returns.
pub const HITS: usize = 200;
/// The most entries one folder lists: a hostile or huge folder must not hang the panel (the filter still finds the rest).
pub const DIR_MAX: usize = 5000;
/// The most files the empty state lists.
const RECENT: usize = 8;

#[derive(Serialize, Debug, PartialEq)]
pub struct Entry {
    name: String,
    dir: bool,
}

/// The folder `rel` inside `cwd` (empty: `cwd` itself), both resolved: relative, no `..`, no symlink out of `cwd`.
fn folder(cwd: &str, rel: &str) -> Result<(PathBuf, PathBuf), String> {
    if cwd.is_empty() {
        return Err("no folder to look at".into());
    }
    super::still_there(Path::new(cwd))?;
    let root = Path::new(cwd).canonicalize().map_err(|_| "folder not found".to_string())?;
    if rel.is_empty() {
        return Ok((root.clone(), root));
    }
    let p = Path::new(rel);
    if p.is_absolute() || p.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err("path must be relative and stay inside the folder".into());
    }
    let full = root.join(p).canonicalize().map_err(|_| "folder not found".to_string())?;
    if !full.starts_with(&root) || !full.is_dir() {
        return Err("not a folder inside this one".into());
    }
    Ok((root, full))
}

fn in_git(root: &Path) -> bool {
    super::git(root, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s.trim() == "true")
}

/// Which of `paths` (relative to `root`, a folder with a trailing `/`) git ignores. Run as every git call of the app
/// is: the folder's own config starts no command unless the user trusted it.
fn ignored(root: &Path, paths: &[String]) -> std::collections::HashSet<String> {
    use std::io::Write;
    use std::process::Stdio;
    let trusted = super::permissions::trusted(&super::state_dir(), root);
    let Ok(mut child) = super::git_cmd_in(root, &["check-ignore", "-z", "--stdin"], trusted)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).no_grants().spawn() else { return Default::default() };
    let input: Vec<u8> = paths.iter().flat_map(|p| p.bytes().chain([0])).collect();
    let mut stdin = child.stdin.take();
    // written on its own thread: git answers while it reads, and a full pipe would stall both sides
    let writer = std::thread::spawn(move || { if let Some(w) = stdin.as_mut() { let _ = w.write_all(&input); } });
    let out = child.wait_with_output();
    let _ = writer.join();
    match out {
        // 0: some are ignored, 1: none; anything else (not a repo, an error) hides nothing
        Ok(o) if o.status.code() == Some(0) => String::from_utf8_lossy(&o.stdout).split('\0').filter(|x| !x.is_empty()).map(str::to_string).collect(),
        _ => Default::default(),
    }
}

/// One folder's entries, folders first: `.git` never, what git ignores not, hidden ones only in a git repo. A
/// symlink shows as a file, so a folder is never listed through one.
#[tauri::command(async)]
pub fn list_dir(cwd: String, path: String) -> Result<Vec<Entry>, String> {
    crate::permissions::known(&cwd)?;
    let (root, dir) = folder(&cwd, &path)?;
    let git = in_git(&root);
    let mut out: Vec<Entry> = std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        (name != ".git" && (git || !name.starts_with('.'))).then(|| Entry { dir: e.file_type().is_ok_and(|t| t.is_dir()), name })
    }).collect();
    if git && !out.is_empty() {
        let prefix = if path.is_empty() { String::new() } else { format!("{}/", path.trim_end_matches('/')) };
        let key = |e: &Entry| format!("{prefix}{}{}", e.name, if e.dir { "/" } else { "" });
        let skip = ignored(&root, &out.iter().map(key).collect::<Vec<_>>());
        out.retain(|e| !skip.contains(&key(e)));
    }
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out.truncate(DIR_MAX);   // shortcut: the rest of a huge folder is not said to be cut; add a "more" row if one is ever met
    Ok(out)
}

/// Every file whose path holds `q` (any case), at most `HITS`: what git lists (tracked and untracked, not ignored),
/// else a walk that skips hidden entries and follows no symlink.
#[tauri::command(async)]
pub fn find_files(cwd: String, q: String) -> Result<Vec<String>, String> {
    crate::permissions::known(&cwd)?;
    let q = q.trim().to_lowercase();
    let (root, _) = folder(&cwd, "")?;
    if q.is_empty() {
        return Ok(vec![]);
    }
    let hit = |p: &str| p.to_lowercase().contains(&q);
    if in_git(&root) {
        let all = super::git(&root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
        let mut out: Vec<String> = all.split('\0').filter(|p| !p.is_empty() && hit(p)).map(str::to_string).collect();
        out.dedup();   // a file in a merge shows once per stage, side by side
        out.truncate(HITS);
        return Ok(out);
    }
    // shortcut: a walk stops after 200,000 entries; a folder that big belongs in git
    let (mut out, mut seen, mut todo) = (Vec::new(), 0usize, vec![(root, String::new())]);
    while let Some((dir, rel)) = todo.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            seen += 1;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => todo.push((e.path(), format!("{rel}{name}/"))),
                Ok(_) if hit(&format!("{rel}{name}")) => out.push(format!("{rel}{name}")),
                _ => {}
            }
            if out.len() >= HITS || seen >= 200_000 {
                todo.clear();
                break;
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The files changed lately, newest first: uncommitted changes by modification time, then the files of the last
/// commits; files that are gone are left out. Outside git: none.
#[tauri::command(async)]
pub fn recent_files(cwd: String) -> Result<Vec<String>, String> {
    crate::permissions::known(&cwd)?;
    let (root, _) = folder(&cwd, "")?;
    if !in_git(&root) {
        return Ok(vec![]);
    }
    let split = |s: String| s.split(['\0', '\n']).filter(|p| !p.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let mtime = |p: &str| std::fs::metadata(root.join(p)).and_then(|m| m.modified()).ok();
    let mut changed = split(super::git(&root, &["ls-files", "-z", "--modified", "--others", "--exclude-standard"]).unwrap_or_default());
    changed.sort_by_key(|p| std::cmp::Reverse(mtime(p)));
    let committed = split(super::git(&root, &["log", "-n", "20", "--name-only", "--format=", "-z", "--relative", "--diff-filter=AMR"]).unwrap_or_default());
    let mut out: Vec<String> = Vec::new();
    for p in changed.into_iter().chain(committed) {
        if out.len() < RECENT && !out.contains(&p) && root.join(&p).is_file() {
            out.push(p);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("practorum-tree-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }
    fn g(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgSign=false"])
            .args(args).status().unwrap().success();
        assert!(ok, "git {args:?}");
    }
    fn put(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn names(v: Vec<Entry>) -> Vec<String> {
        v.into_iter().map(|e| if e.dir { format!("{}/", e.name) } else { e.name }).collect()
    }
    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn a_folder_lists_one_level_folders_first_without_what_git_ignores() {
        let r = tmp("level");
        g(&r, &["init", "-q"]);
        put(&r, ".gitignore", "build/\n*.log\n");
        put(&r, "src/deep/a.rs", "");
        put(&r, "README.md", "");
        put(&r, "z.log", "");
        put(&r, "build/out.js", "");
        put(&r, ".github/ci.yml", "");
        put(&r, "src/b.rs", "");
        put(&r, "src/debug.log", "");
        assert_eq!(names(list_dir(s(&r), String::new()).unwrap()), [".github/", "src/", ".gitignore", "README.md"]);
        assert_eq!(names(list_dir(s(&r), "src".into()).unwrap()), ["deep/", "b.rs"], "one level; the ignored log left out");
        assert_eq!(names(list_dir(s(&r), "src/deep".into()).unwrap()), ["a.rs"]);
    }

    #[test]
    #[cfg(unix)]
    fn a_folder_outside_the_root_is_refused() {
        let r = tmp("refuse");
        let out = tmp("refuse-out");
        put(&out, "secret.txt", "x");
        put(&r, "in/a.txt", "");
        std::os::unix::fs::symlink(&out, r.join("link")).unwrap();
        for bad in ["../", "..", "/etc", "in/../..", "link", "nope"] {
            assert!(list_dir(s(&r), bad.into()).is_err(), "{bad} must be refused");
        }
        assert!(list_dir(String::new(), String::new()).is_err(), "no folder");
        // a symlink shows as a file, so it is never listed through
        assert_eq!(names(list_dir(s(&r), String::new()).unwrap()), ["in/", "link"]);
    }

    #[test]
    fn a_huge_folder_lists_at_most_dir_max_entries() {
        let d = tmp("tree-huge");
        for i in 0..DIR_MAX + 3 {
            std::fs::write(d.join(format!("f{i}")), "").unwrap();
        }
        assert_eq!(list_dir(d.to_string_lossy().into(), String::new()).unwrap().len(), DIR_MAX);
    }

    #[test]
    fn outside_git_hidden_entries_are_left_out() {
        let r = tmp("plain");
        put(&r, ".env", "");
        put(&r, ".cache/x", "");
        put(&r, "a.txt", "");
        assert_eq!(names(list_dir(s(&r), String::new()).unwrap()), ["a.txt"]);
    }

    #[test]
    fn search_finds_a_file_past_five_thousand_and_returns_at_most_two_hundred() {
        let r = tmp("search");
        g(&r, &["init", "-q"]);
        for i in 0..5100 {
            put(&r, &format!("f{i:04}.txt"), "");
        }
        put(&r, "zz/Needle.txt", "");
        put(&r, ".gitignore", "ignored/\n");
        put(&r, "ignored/needle.txt", "");
        assert_eq!(find_files(s(&r), "needle".into()).unwrap(), ["zz/Needle.txt"], "any case; the ignored one left out");
        assert_eq!(find_files(s(&r), "f".into()).unwrap().len(), HITS);
        assert!(find_files(s(&r), " ".into()).unwrap().is_empty(), "a blank query finds nothing");
        let plain = tmp("search-plain");
        put(&plain, "a/b/c/d/needle.md", "");
        assert_eq!(find_files(s(&plain), "NEEDLE".into()).unwrap(), ["a/b/c/d/needle.md"], "outside git: a walk, deeper than two levels");
    }

    #[test]
    fn recent_files_are_the_changes_newest_first_then_the_last_commits() {
        let r = tmp("recent");
        g(&r, &["init", "-q"]);
        put(&r, "old.txt", "1");
        put(&r, "kept.txt", "1");
        g(&r, &["add", "-A"]);
        g(&r, &["commit", "-qm", "one"]);
        put(&r, "kept.txt", "2");
        std::thread::sleep(std::time::Duration::from_millis(20));
        put(&r, "new/fresh.txt", "x");
        assert_eq!(recent_files(s(&r)).unwrap(), ["new/fresh.txt", "kept.txt", "old.txt"]);
        assert!(recent_files(s(&tmp("recent-plain"))).unwrap().is_empty(), "outside git: none");
    }
}
