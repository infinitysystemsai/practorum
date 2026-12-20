//! Git actions of the changes sheet: the bases a pull request can stack on, a commit of chosen files, drafted texts.
use std::path::Path;

use serde_json::{json, Value};

use super::{git, git_dir, valid_ref};
use crate::grants::NoGrants as _;

/// Local branches, most recently committed first (at most 50).
fn local_branches(dir: &Path) -> Vec<String> {
    git(dir, &["for-each-ref", "--sort=-committerdate", "--count=50", "--format=%(refname:short)", "refs/heads/"])
        .unwrap_or_default().lines().map(str::trim).filter(|b| valid_ref(b)).map(String::from).collect()
}

/// What a new pull request can be based on: open PR heads of this repo (to stack on) and local branches, with the
/// branch this one was cut from first when it is known.
#[tauri::command(async)]
pub fn git_pr_bases(cwd: String) -> Result<Value, String> {
    crate::permissions::known(&cwd)?;
    let dir = git_dir(&cwd)?;
    let prs = super::reviews::open_pr_heads(&dir).unwrap_or_default();
    Ok(json!({ "prs": prs, "branches": local_branches(&dir), "default": super::default_branch(&dir).ok() }))
}

/// Commit only `paths` (new and deleted files included); what else was staged stays staged, out of this commit.
/// `scan` runs after the files are staged, before the commit (the secret scan), with the pathspecs of what it commits;
/// the commit takes exactly what it scanned, never the files as they are a moment later.
pub(crate) fn commit_paths(dir: &Path, message: &str, paths: &[String], scan: impl FnOnce(&[String]) -> Result<(), String>) -> Result<(), String> {
    if paths.is_empty() {
        return Err("pick at least one file".into());
    }
    // literal pathspecs: a file named `*.txt` or `:(glob)x` names that one file, never a pattern
    let lit: Vec<String> = paths.iter().map(|p| super::diffs::rel_path(p).map(|p| format!(":(literal){p}"))).collect::<Result<_, _>>()?;
    // a renamed file is listed by its new path: its old path's deletion belongs in the same commit
    let renames = git(dir, &["diff", "--cached", "--name-status", "-M", "-z", "HEAD"]).unwrap_or_default();
    let (mut f, mut old_paths) = (renames.split('\0'), vec![]);
    while let Some(status) = f.next() {
        let (a, b) = if status.starts_with(['R', 'C']) { (f.next(), f.next()) } else { (f.next(), None) };
        if let (true, Some(old), Some(new)) = (status.starts_with('R'), a, b) {
            if paths.iter().any(|p| p == new) {
                old_paths.push(format!(":(literal){old}"));
            }
        }
    }
    let owned: Vec<String> = lit.iter().chain(&old_paths).cloned().collect();
    let specs: Vec<&str> = owned.iter().map(String::as_str).collect();
    let before = git(dir, &[&["ls-files", "-s", "-z", "--"][..], &specs].concat())?;
    // a commit that does not happen (the scan stops it, a hook fails) leaves the index as it found it: the scanned files
    // (a secret among them) are not left staged, and a partly staged file keeps its staging
    let restore = || -> Result<(), String> {
        let real = std::path::PathBuf::from(git(dir, &["rev-parse", "--path-format=absolute", "--git-path", "index"])?.trim());
        git_with_index(dir, &real, &[&["rm", "--cached", "-q", "--ignore-unmatch", "--"][..], &specs].concat(), None)?;
        git_with_index(dir, &real, &["update-index", "-z", "--index-info"], Some(&before)).map(|_| ())
    };
    git(dir, &[&["add", "-A", "--"][..], &specs[..lit.len()]].concat()).inspect_err(|_| { let _ = restore(); })?;
    if let Err(e) = scan(&owned) {
        restore()?;
        return Err(e);
    }
    // `commit -- paths` would read the files again: these paths' staged entries, on HEAD, in an index of their own
    let index = temp_index(dir, "commit")?;
    let with = |args: &[&str], stdin: Option<&str>| git_with_index(dir, &index, args, stdin);
    let done = (|| {
        let staged = git(dir, &[&["ls-files", "-s", "-z", "--"][..], &specs].concat())?;
        if git(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok() { with(&["read-tree", "HEAD"], None) } else { with(&["read-tree", "--empty"], None) }?;
        with(&[&["rm", "--cached", "-q", "--ignore-unmatch", "--"][..], &specs].concat(), None)?;
        with(&["update-index", "-z", "--index-info"], Some(&staged))?;
        with(&["commit", "-q", "-m", message], None)
    })();
    let _ = std::fs::remove_file(&index);
    if let Err(e) = done {
        let _ = restore();
        return Err(e);
    }
    Ok(())
}

/// A temporary index of its own (two commits at once never share one), in the repo's git folder.
fn temp_index(dir: &Path, what: &str) -> Result<std::path::PathBuf, String> {
    let name = format!("practorum-{what}-{}-{}.index", std::process::id(),
                       std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    Ok(std::path::PathBuf::from(git(dir, &["rev-parse", "--path-format=absolute", "--git-path", &name])?.trim()))
}

/// git in `dir` with `index` in place of the real index; `stdin` goes to it.
fn git_with_index(dir: &Path, index: &Path, args: &[&str], stdin: Option<&str>) -> Result<String, String> {
    let mut c = super::git_plain(dir, args, super::permissions::trusted(&super::state_dir(), dir));
    c.env("GIT_INDEX_FILE", index);
    let mut c = super::wsl::inside(c);
    let o = match stdin { Some(s) => super::run_with_stdin(c, s), None => c.no_grants_if_held().output() }.map_err(|e| e.to_string())?;
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into_owned()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
}

const PATCH_MAX: usize = 4 * 1024 * 1024;

/// Commit only the lines of `patch` (a diff of the folder against HEAD, cut down to the chosen lines): it is applied to
/// a temporary index made from HEAD and committed from there, so the folder, other staged changes and the lines left
/// out stay as they were. The committed files' entries in the real index then follow the new HEAD.
#[tauri::command(async)]
pub fn git_commit_patch(cwd: String, message: String, patch: String, allow_secrets: Option<String>) -> Result<String, String> {
    crate::permissions::known(&cwd)?;
    let dir = git_dir(&cwd)?;
    let message = message.trim();
    if message.is_empty() {
        return Err("write a commit message".into());
    }
    if !patch.starts_with("diff --git ") || patch.len() > PATCH_MAX {
        return Err("no lines picked to commit".into());
    }
    // the picked lines are what is committed: scan them before anything is applied
    super::secretscan::decide(&super::state_dir(), &dir, super::secretscan::scan_diff(&patch), allow_secrets.as_deref(), "committed")?;
    let index = temp_index(&dir, "partial")?;
    let with = |args: &[&str], stdin: Option<&str>| git_with_index(&dir, &index, args, stdin);
    let done = (|| -> Result<Vec<(String, Entry)>, String> {
        with(&["read-tree", "HEAD"], None)?;
        // git apply refuses paths outside the repo and a patch that does not fit HEAD
        with(&["apply", "--cached", "--whitespace=nowarn", "-"], Some(&patch)).map_err(|e| format!("the picked lines do not apply: {e}"))?;
        // each committed path's real index entry, worked out before the commit: a staged version stays staged on top
        let entries = staged_on_top(&dir, &|a| with(a, None))?;
        with(&["commit", "-q", "-m", message], None)?;
        Ok(entries)
    })();
    let _ = std::fs::remove_file(&index);
    // the real index's entries for those paths, in one update (never half of them when one fails or git runs meanwhile)
    let head = git(&dir, &["rev-parse", "HEAD"])?;
    let none = "0".repeat(head.trim().len());   // mode 0 removes the path; the id's length follows the repo's hash
    let info: String = done?.iter().map(|(path, entry)| match entry {
        Some((mode, sha)) => format!("{mode} {sha}\t{path}\0"),
        None => format!("0 {none}\t{path}\0"),
    }).collect();
    if !info.is_empty() {
        let real = std::path::PathBuf::from(git(&dir, &["rev-parse", "--path-format=absolute", "--git-path", "index"])?.trim());
        git_with_index(&dir, &real, &["update-index", "-z", "--index-info"], Some(&info))?;
    }
    Ok(format!("Committed {}", git(&dir, &["rev-parse", "--short", "HEAD"])?.trim()))
}

/// One index entry: (mode, blob id), or none when the path is not there.
type Entry = Option<(String, String)>;

fn entry_of(ls: &str) -> Entry {
    // `ls-files -s`: mode sha stage\tpath; `ls-tree`: mode type sha\tpath
    let meta = ls.split('\t').next()?.split_whitespace().collect::<Vec<_>>();
    match meta.as_slice() {
        [mode, sha, _stage] if !sha.contains("blob") => Some((mode.to_string(), sha.to_string())),
        [mode, "blob", sha] => Some((mode.to_string(), sha.to_string())),
        _ => None,
    }
}

/// The real index entry each path the partial commit changes gets afterwards. Nothing staged there (the entry is old
/// HEAD's, or already the commit's): the commit's. Staged content: a three-way merge of old HEAD, the commit and the
/// staged version, so both the staged change and the picked lines are kept; one that does not merge is refused, before
/// anything is committed. `temp` runs git with the temporary index (the commit's tree). A rename's base is its old path.
fn staged_on_top(dir: &Path, temp: &dyn Fn(&[&str]) -> Result<String, String>) -> Result<Vec<(String, Entry)>, String> {
    let names = temp(&["diff", "--cached", "-M", "--name-status", "-z", "HEAD"])?;
    let mut f = names.split('\0').filter(|x| !x.is_empty());
    let mut paths: Vec<(String, String)> = vec![];   // (path, its path in old HEAD)
    while let Some(status) = f.next() {
        let a = f.next().ok_or("git gave a short list")?.to_string();
        if status.starts_with(['R', 'C']) {
            let b = f.next().ok_or("git gave a short list")?.to_string();
            if status.starts_with('R') {
                paths.push((a.clone(), a.clone()));
            }
            paths.push((b, a));
        } else {
            paths.push((a.clone(), a));
        }
    }
    let one = |out: String| entry_of(out.lines().next().unwrap_or(""));
    let lit = |p: &str| format!(":(literal){p}");
    let mut out = vec![];
    for (path, from) in paths {
        let base = one(git(dir, &["ls-tree", "HEAD", "--", &lit(&from)])?);
        let mine = one(temp(&["ls-files", "-s", "--", &lit(&path)])?);
        let staged = one(git(dir, &["ls-files", "-s", "--", &lit(&path)])?);
        let base_here = if from == path { base.clone() } else { one(git(dir, &["ls-tree", "HEAD", "--", &lit(&path)])?) };
        let entry = if staged == mine || staged == base_here || (from != path && staged == base) {
            mine
        } else {
            match (&base, &mine, &staged) {
                (Some(b), Some(m), Some(s)) if m.0 == s.0 => Some((m.0.clone(), merge_blobs(dir, &b.1, &m.1, &s.1)
                    .ok_or_else(|| format!("{path} also has staged changes that overlap the picked lines: commit or unstage them first"))?)),
                _ => return Err(format!("{path} also has staged changes: commit or unstage them first")),
            }
        };
        out.push((path, entry));
    }
    Ok(out)
}

/// The blob of a clean three-way merge of `ours` and `theirs` from `base`; none on a conflict.
fn merge_blobs(dir: &Path, base: &str, ours: &str, theirs: &str) -> Option<String> {
    let tmp = std::env::temp_dir().join(format!("practorum-merge-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
    std::fs::create_dir_all(&tmp).ok()?;
    let files: Vec<std::path::PathBuf> = [("o", ours), ("b", base), ("t", theirs)].iter().map(|(n, sha)| {
        let p = tmp.join(n);
        let blob = super::git_cmd(dir, &["cat-file", "blob", sha]).no_grants_if_held().output().ok().filter(|o| o.status.success()).map(|o| o.stdout);
        blob.and_then(|b| std::fs::write(&p, b).ok()).map(|_| p)
    }).collect::<Option<_>>()?;
    // in place into `ours`; exit code: the number of conflicts. Blobs in and out as they are: no line-end or filter
    // conversion (the temporary file's name is not the path's)
    let f: Vec<&str> = files.iter().filter_map(|p| p.to_str()).collect();
    let clean = super::git_cmd(dir, &[&["merge-file", "-q", "--"], &f[..]].concat()).no_grants_if_held().status().is_ok_and(|st| st.code() == Some(0));
    let sha = clean.then(|| super::git_cmd(dir, &["hash-object", "-w", "--no-filters", "--", f[0]]).no_grants_if_held().output().ok()).flatten()
        .filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let _ = std::fs::remove_dir_all(&tmp);
    sha
}

/// A drafted commit message (`kind` commit: {text}, for the uncommitted changes) or pull request text (`kind` pr:
/// {title, body}, for the branch since it left the default branch), from one read-only agent call. The user edits it.
#[tauri::command(async)]
pub fn git_draft_text(cwd: String, kind: String, engine: String, model: Option<String>, home_override: Option<String>) -> Result<Value, String> {
    crate::permissions::known(&cwd)?;
    draft_text_in(&super::state_dir(), cwd, kind, engine, model, home_override)
}

fn draft_text_in(state: &Path, cwd: String, kind: String, engine: String, model: Option<String>, home_override: Option<String>) -> Result<Value, String> {
    let dir = git_dir(&cwd)?;
    let diff = match kind.as_str() {
        "commit" => super::git_diff(cwd.clone(), None, None)?,
        "pr" => {
            let mb = super::git_merge_base(cwd.clone(), None)?;
            super::git_diff(cwd.clone(), mb["base"].as_str().map(String::from), None)?
        }
        _ => return Err("draft: commit or pr".into()),
    };
    if diff["diff"].as_str().unwrap_or("").trim().is_empty() {
        return Err("no changes to describe".into());
    }
    let home = crate::engine_home_of(home_override)?;
    super::reviews::agent_call(state, &home, "practorum.review", &engine, &model.unwrap_or_default(), "", &dir,
                               &json!({ "draft": kind, "diff": diff["diff"] }))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn gh_pr_args_pass_a_checked_base_and_refuse_an_option_like_base() {
        assert_eq!(crate::gh_pr_args(false, None, None).unwrap(), ["pr", "create", "--fill"]);
        assert_eq!(crate::gh_pr_args(true, Some("feature/a"), None).unwrap(), ["pr", "create", "--fill", "--draft", "--base=feature/a"]);
        for bad in ["--repo=evil/x", "-b", "a..b", "a b", ""] {
            assert!(crate::gh_pr_args(false, Some(bad), None).is_err(), "{bad}");
        }
    }

    #[test]
    fn git_commit_with_paths_stages_only_those() {
        let d = crate::diffs::tests::repo("paths");
        let cfg = |d: &Path| { for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(d, &["config", k, v]).unwrap(); } };
        cfg(&d);
        std::fs::write(d.join("a.txt"), "a\n").unwrap();
        std::fs::write(d.join("b.txt"), "b\n").unwrap();
        git(&d, &["add", "."]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        std::fs::write(d.join("a.txt"), "a2\n").unwrap();
        std::fs::write(d.join("b.txt"), "b2\n").unwrap();
        std::fs::write(d.join("new.txt"), "n\n").unwrap();
        git(&d, &["add", "b.txt"]).unwrap();   // staged before: still left out of this commit
        let cwd = d.to_string_lossy().to_string();
        crate::git_commit(cwd.clone(), "Only a".into(), None, Some(vec!["a.txt".into(), "new.txt".into()]), None).unwrap();
        assert_eq!(git(&d, &["show", "--name-only", "--format=", "HEAD"]).unwrap().split_whitespace().collect::<Vec<_>>(), ["a.txt", "new.txt"]);
        assert!(git(&d, &["status", "--porcelain"]).unwrap().contains("b.txt"), "b.txt stays uncommitted");
        std::fs::write(d.join("*.txt"), "star\n").unwrap();
        std::fs::write(d.join("c.txt"), "c\n").unwrap();
        crate::git_commit(cwd.clone(), "Only the star".into(), None, Some(vec!["*.txt".into()]), None).unwrap();
        assert_eq!(git(&d, &["show", "--name-only", "--format=", "HEAD"]).unwrap().trim(), "*.txt", "a name, not a pattern");
        for bad in ["../x", "-A", "/etc/passwd"] {
            assert!(crate::git_commit(cwd.clone(), "x".into(), None, Some(vec![bad.into()]), None).is_err(), "{bad}");
        }
        assert!(crate::git_commit(cwd, "x".into(), None, Some(vec![]), None).is_err(), "no file picked");
    }

    #[test]
    fn the_secret_scan_checks_only_the_ticked_files() {
        let d = crate::diffs::tests::repo("scan-ticked");
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&d, &["config", k, v]).unwrap(); }
        std::fs::write(d.join("a.txt"), "a\n").unwrap();
        git(&d, &["add", "."]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        std::fs::write(d.join("a.txt"), "a2\n").unwrap();
        std::fs::write(d.join("s.txt"), format!("token {}\n", ["ghp", "_", &"a1B2".repeat(9)].concat())).unwrap();
        git(&d, &["add", "s.txt"]).unwrap();   // staged, but left unticked
        let cwd = d.to_string_lossy().to_string();
        crate::git_commit(cwd.clone(), "Only a".into(), None, Some(vec!["a.txt".into()]), None).unwrap();
        assert_eq!(git(&d, &["ls-tree", "--name-only", "HEAD"]).unwrap().trim(), "a.txt", "s.txt stays out, staged");
        let e = crate::git_commit(cwd, "With s".into(), None, Some(vec!["s.txt".into()]), None).unwrap_err();
        assert!(e.starts_with(crate::secretscan::STOP) && e.contains("s.txt"), "a ticked file is still scanned: {e}");
    }

    #[test]
    fn a_commit_the_secret_scan_stops_leaves_the_index_as_it_was() {
        let d = crate::diffs::tests::repo("scan-stop-index");
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&d, &["config", k, v]).unwrap(); }
        std::fs::write(d.join("a.txt"), "a\n").unwrap();
        git(&d, &["add", "."]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        std::fs::write(d.join("a.txt"), "a2\n").unwrap();
        git(&d, &["add", "a.txt"]).unwrap();   // the user's own staged change stays staged
        std::fs::write(d.join("a.txt"), "a3\n").unwrap();
        std::fs::write(d.join("s.txt"), format!("token {}\n", ["ghp", "_", &"a1B2".repeat(9)].concat())).unwrap();
        let before = git(&d, &["ls-files", "-s"]).unwrap();
        let e = crate::git_commit(d.to_string_lossy().to_string(), "Both".into(), None,
                                  Some(vec!["a.txt".into(), "s.txt".into()]), None).unwrap_err();
        assert!(e.starts_with(crate::secretscan::STOP), "{e}");
        assert_eq!(git(&d, &["ls-files", "-s"]).unwrap(), before, "nothing new is left staged, the earlier staging is kept");
        assert_eq!(git(&d, &["diff", "--cached", "--name-only"]).unwrap().trim(), "a.txt", "s.txt is not staged");
    }

    #[test]
    fn a_commit_that_fails_keeps_the_partial_staging() {
        let d = crate::diffs::tests::repo("hook-stop-index");
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&d, &["config", k, v]).unwrap(); }
        std::fs::write(d.join("a.txt"), "a\n").unwrap();
        git(&d, &["add", "."]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        // the commit itself fails (as a refusing hook makes it in a trusted folder): the branch cannot move
        let branch = git(&d, &["symbolic-ref", "--short", "HEAD"]).unwrap();
        std::fs::write(d.join(".git/refs/heads").join(format!("{}.lock", branch.trim())), "").unwrap();
        std::fs::write(d.join("a.txt"), "a2\n").unwrap();
        git(&d, &["add", "a.txt"]).unwrap();   // staged a2, the folder has a3: a partly staged file
        std::fs::write(d.join("a.txt"), "a3\n").unwrap();
        let before = git(&d, &["ls-files", "-s"]).unwrap();
        for paths in [Some(vec!["a.txt".to_string()]), None] {
            assert!(crate::git_commit(d.to_string_lossy().to_string(), "x".into(), None, paths.clone(), None).is_err(), "{paths:?}");
            assert_eq!(git(&d, &["ls-files", "-s"]).unwrap(), before, "{paths:?}: the staging is as it was");
            assert_eq!(git(&d, &["show", ":a.txt"]).unwrap(), "a2\n");
        }
    }

    #[test]
    fn a_commit_of_chosen_files_commits_what_was_scanned_even_when_the_file_changes_meanwhile() {
        let d = crate::diffs::tests::repo("scan-race");
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&d, &["config", k, v]).unwrap(); }
        std::fs::write(d.join("a.txt"), "a\n").unwrap();
        git(&d, &["add", "."]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        std::fs::write(d.join("a.txt"), "clean\n").unwrap();
        // the file is written again after the scan, before the commit: the commit takes the scanned content
        commit_paths(&d, "a", &["a.txt".into()], |_| { std::fs::write(d.join("a.txt"), "secret after the scan\n").unwrap(); Ok(()) }).unwrap();
        assert_eq!(git(&d, &["show", "HEAD:a.txt"]).unwrap(), "clean\n");
        assert_eq!(git(&d, &["show", ":a.txt"]).unwrap(), "clean\n", "the index holds what was committed");
        assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "secret after the scan\n", "the later write stays a change in the folder");
        // a first commit, on a branch with no commit yet
        let n = crate::diffs::tests::repo("scan-race-first");
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&n, &["config", k, v]).unwrap(); }
        std::fs::write(n.join("b.txt"), "b\n").unwrap();
        std::fs::write(n.join("c.txt"), "c\n").unwrap();
        commit_paths(&n, "first", &["b.txt".into()], |_| Ok(())).unwrap();
        assert_eq!(git(&n, &["ls-tree", "--name-only", "HEAD"]).unwrap().trim(), "b.txt");
    }

    #[test]
    fn committing_a_renamed_file_by_its_new_path_commits_the_old_paths_deletion_too() {
        let d = crate::diffs::tests::repo("rename");
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&d, &["config", k, v]).unwrap(); }
        std::fs::write(d.join("old.txt"), "same text\nfor a rename\n").unwrap();
        git(&d, &["add", "."]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        git(&d, &["mv", "old.txt", "new.txt"]).unwrap();
        crate::git_commit(d.to_string_lossy().into(), "Rename".into(), None, Some(vec!["new.txt".into()]), None).unwrap();
        assert_eq!(git(&d, &["status", "--porcelain"]).unwrap().trim(), "", "nothing left behind");
        assert_eq!(git(&d, &["ls-tree", "--name-only", "HEAD"]).unwrap().trim(), "new.txt");
    }

    #[test]
    fn git_commit_with_a_patch_commits_only_the_selected_lines_and_leaves_the_rest_unstaged() {
        let d = crate::diffs::tests::repo("patch");
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&d, &["config", k, v]).unwrap(); }
        std::fs::write(d.join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        std::fs::write(d.join("b.txt"), "b\n").unwrap();
        git(&d, &["add", "."]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        std::fs::write(d.join("a.txt"), "one\nTWO\nthree\nFOUR\n").unwrap();
        std::fs::write(d.join("b.txt"), "b2\n").unwrap();
        git(&d, &["add", "b.txt"]).unwrap();   // staged before: stays staged, out of this commit
        // only the first change of a.txt: two -> TWO; four -> FOUR stays a change in the folder
        let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,4 +1,4 @@\n one\n-two\n+TWO\n three\n four\n";
        let cwd = d.to_string_lossy().to_string();
        git_commit_patch(cwd.clone(), "Only TWO".into(), patch.into(), None).unwrap();
        assert_eq!(git(&d, &["show", "HEAD:a.txt"]).unwrap(), "one\nTWO\nthree\nfour\n");
        assert_eq!(git(&d, &["show", "--name-only", "--format=", "HEAD"]).unwrap().trim(), "a.txt");
        assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "one\nTWO\nthree\nFOUR\n", "the folder is untouched");
        let status = git(&d, &["status", "--porcelain"]).unwrap();
        assert!(status.contains(" M a.txt") && status.contains("M  b.txt"), "FOUR unstaged, b.txt still staged: {status}");
        assert_eq!(git(&d, &["diff", "--cached", "--name-only"]).unwrap().trim(), "b.txt");
        // a patch that is no diff, names a file outside, or does not apply commits nothing
        let head = git(&d, &["rev-parse", "HEAD"]).unwrap();
        for bad in ["", "not a diff", "diff --git a/../x b/../x\n--- a/../x\n+++ b/../x\n@@ -1 +1 @@\n-a\n+b\n",
                    "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-nope\n+x\n"] {
            assert!(git_commit_patch(cwd.clone(), "x".into(), bad.into(), None).is_err(), "{bad:?}");
        }
        assert_eq!(git(&d, &["rev-parse", "HEAD"]).unwrap(), head);
        assert_eq!(git(&d, &["diff", "--cached", "--name-only"]).unwrap().trim(), "b.txt", "the real index is as it was");
        // a picked file with a staged version that differs from the folder: refused, the staged version stays
        std::fs::write(d.join("b.txt"), "b3\n").unwrap();
        let patch_b = "diff --git a/b.txt b/b.txt\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1 @@\n-b\n+b3\n";
        let err = git_commit_patch(cwd.clone(), "b".into(), patch_b.into(), None).unwrap_err();
        assert!(err.contains("b.txt") && err.contains("staged"), "{err}");
        assert_eq!(git(&d, &["rev-parse", "HEAD"]).unwrap(), head);
        assert_eq!(git(&d, &["show", ":b.txt"]).unwrap(), "b2\n", "the staged version is kept");
    }

    #[test]
    fn picked_lines_of_a_renamed_file_commit_the_rename_and_staged_changes_stay_staged_on_top() {
        let d = crate::diffs::tests::repo("patch-rename");
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&d, &["config", k, v]).unwrap(); }
        std::fs::write(d.join("old.txt"), "one\ntwo\nthree\nfour\nfive\nsix\n").unwrap();
        std::fs::write(d.join("c.txt"), "1\n2\n3\n4\n5\n6\n7\n8\n").unwrap();
        git(&d, &["add", "."]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        let cwd = d.to_string_lossy().to_string();
        // a rename with an edit, as the changes sheet sends a picked line of it
        git(&d, &["mv", "old.txt", "new.txt"]).unwrap();
        std::fs::write(d.join("new.txt"), "one\nTWO\nthree\nfour\nfive\nsix\n").unwrap();
        let patch = "diff --git a/old.txt b/new.txt\nrename from old.txt\nrename to new.txt\n--- a/old.txt\n+++ b/new.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n";
        git_commit_patch(cwd.clone(), "Rename".into(), patch.into(), None).unwrap();
        assert_eq!(git(&d, &["ls-tree", "--name-only", "HEAD"]).unwrap().split_whitespace().collect::<Vec<_>>(), ["c.txt", "new.txt"]);
        assert_eq!(git(&d, &["status", "--porcelain"]).unwrap().trim(), "", "the rename is done, nothing left behind");
        // c.txt: line 2 staged; line 7 picked from the folder: the commit takes 7, the staged 2 stays staged on top
        std::fs::write(d.join("c.txt"), "1\nTWO\n3\n4\n5\n6\n7\n8\n").unwrap();
        git(&d, &["add", "c.txt"]).unwrap();
        std::fs::write(d.join("c.txt"), "1\nTWO\n3\n4\n5\n6\nSEVEN\n8\n").unwrap();
        let patch_c = "diff --git a/c.txt b/c.txt\n--- a/c.txt\n+++ b/c.txt\n@@ -6,3 +6,3 @@\n 6\n-7\n+SEVEN\n 8\n";
        git_commit_patch(cwd.clone(), "Seven".into(), patch_c.into(), None).unwrap();
        assert_eq!(git(&d, &["show", "HEAD:c.txt"]).unwrap(), "1\n2\n3\n4\n5\n6\nSEVEN\n8\n");
        assert_eq!(git(&d, &["show", ":c.txt"]).unwrap(), "1\nTWO\n3\n4\n5\n6\nSEVEN\n8\n", "the staged line is still staged");
        assert_eq!(std::fs::read_to_string(d.join("c.txt")).unwrap(), "1\nTWO\n3\n4\n5\n6\nSEVEN\n8\n");
    }

    #[test]
    fn a_picked_pure_rename_commits_the_rename_alone() {
        let d = crate::diffs::tests::repo("patch-pure-rename");
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&d, &["config", k, v]).unwrap(); }
        std::fs::write(d.join("old.txt"), "same\n").unwrap();
        std::fs::write(d.join("a.txt"), "a\n").unwrap();
        git(&d, &["add", "."]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        std::fs::rename(d.join("old.txt"), d.join("new.txt")).unwrap();   // not staged: the sheet shows it from the folder
        std::fs::write(d.join("a.txt"), "A\n").unwrap();
        let patch = "diff --git a/old.txt b/new.txt\nrename from old.txt\nrename to new.txt\n";
        git_commit_patch(d.to_string_lossy().into(), "Move".into(), patch.into(), None).unwrap();
        assert_eq!(git(&d, &["ls-tree", "--name-only", "HEAD"]).unwrap().split_whitespace().collect::<Vec<_>>(), ["a.txt", "new.txt"]);
        assert_eq!(git(&d, &["show", "HEAD:new.txt"]).unwrap(), "same\n");
        assert_eq!(git(&d, &["status", "--porcelain"]).unwrap().trim(), "M a.txt", "a.txt stays a change in the folder");
    }

    #[test]
    fn a_merged_staged_version_keeps_its_bytes_under_core_autocrlf() {
        let d = crate::diffs::tests::repo("merge-crlf");
        git(&d, &["config", "core.autocrlf", "true"]).unwrap();
        let blob = |text: &str| {
            let mut c = std::process::Command::new("git");
            c.arg("-C").arg(&d).args(["hash-object", "-w", "--stdin"]);
            String::from_utf8_lossy(&crate::run_with_stdin(c, text).unwrap().stdout).trim().to_string()
        };
        let (base, ours, theirs) = (blob("1\r\n2\r\n3\r\n4\r\n5\r\n"), blob("1\r\nTWO\r\n3\r\n4\r\n5\r\n"), blob("1\r\n2\r\n3\r\n4\r\nFIVE\r\n"));
        let merged = merge_blobs(&d, &base, &ours, &theirs).unwrap();
        assert_eq!(git(&d, &["cat-file", "blob", &merged]).unwrap(), "1\r\nTWO\r\n3\r\n4\r\nFIVE\r\n", "stored as merged, line ends kept");
    }

    #[test]
    fn a_drafted_commit_message_comes_from_the_engine_for_the_uncommitted_changes() {
        let d = crate::diffs::tests::repo("draft");
        std::fs::write(d.join("notes.md"), "x\n").unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").to_string_lossy().to_string();
        let state = d.join(".git").join("test-state");
        let draft = |kind: &str| draft_text_in(&state, d.to_string_lossy().into(), kind.into(), "fake".into(), None, Some(root.clone()));
        assert!(draft("commit").unwrap_err().starts_with(crate::permissions::ASK), "a folder nobody decided on asks first");
        crate::permissions::set_trust_in(&state, &d.to_string_lossy(), Some(true)).unwrap();
        let v = draft("commit").unwrap();
        assert!(v["text"].as_str().unwrap().contains("notes.md"), "{v}");
        assert!(draft("poem").is_err());
    }

    #[test]
    fn git_pr_with_text_sends_the_body_on_stdin_and_drops_fill() {
        let (cmd, stdin) = crate::gh_pr_command(Path::new("/tmp"), false, Some("main"), Some("  -Add export "), Some("It writes **CSV**.\n--fill")).unwrap();
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["pr", "create", "--title=-Add export", "--body-file", "-", "--base=main"]);
        assert_eq!(stdin, "It writes **CSV**.\n--fill");
        let (cmd, stdin) = crate::gh_pr_command(Path::new("/tmp"), true, None, Some("  "), Some("ignored")).unwrap();
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["pr", "create", "--fill", "--draft"], "a blank title: gh fills it");
        assert_eq!(stdin, "");
    }

    #[test]
    fn git_pr_stops_a_gh_that_never_answers() {
        let mut gh = std::process::Command::new("sh");
        gh.args(["-c", "sleep 60"]);
        let t = std::time::Instant::now();
        assert!(crate::gh_pr_run(gh, "body").unwrap_err().contains("did not answer"));
        assert!(t.elapsed() < crate::reviews::GH_NET_LIMIT + std::time::Duration::from_secs(30), "stopped at the limit");
        let mut gh = std::process::Command::new("sh");
        gh.args(["-c", "cat >/dev/null; echo pushing; echo https://github.com/o/r/pull/7"]);
        assert_eq!(crate::gh_pr_run(gh, "body").unwrap(), "https://github.com/o/r/pull/7");
    }

    #[test]
    fn local_branches_come_newest_first() {
        let d = crate::diffs::tests::repo("bases");
        let commit = |m: &str| git(&d, &["-c", "user.email=a@b", "-c", "user.name=a", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", m]).unwrap();
        commit("one");
        git(&d, &["branch", "-q", "older"]).unwrap();
        git(&d, &["checkout", "-q", "-b", "newer"]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        commit("two");
        let b = local_branches(&d);
        assert_eq!(b[0], "newer", "{b:?}");
        assert!(b.contains(&"older".to_string()));
    }
}
