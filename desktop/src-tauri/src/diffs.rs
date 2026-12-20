//! Diff helpers: which changed files are generated (collapsed by default in the diff view).
use std::path::Path;

use super::git_cmd;
use crate::grants::NoGrants as _;

/// The most paths sent to `git check-attr`.
const PATHS_MAX: usize = 5000;

/// The new-side paths of a unified diff, read only from file headers (an added line `++ b/x` is content, not a header).
pub(crate) fn paths(diff: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut header = false;
    for l in diff.lines() {
        if let Some(rest) = l.strip_prefix("diff --git ") {
            header = true;
            if let Some((_, b)) = rest.split_once(" b/") {
                out.push(b.to_string());
            }
        } else if l.starts_with("@@ ") {
            header = false;
        } else if let Some(p) = l.strip_prefix("+++ b/").filter(|_| header) {
            if let Some(last) = out.last_mut() {
                *last = p.to_string();   // exact, where `diff --git a/x b/y` is ambiguous with spaces
            }
        }
    }
    out.dedup();
    out.truncate(PATHS_MAX);
    out
}

/// The files of `diff` the repo's .gitattributes marks `linguist-generated` (`git check-attr`, which runs nothing from
/// the repo). Lockfiles and `@generated` files are found by the diff view itself.
pub(crate) fn generated(dir: &Path, diff: &str) -> Vec<String> {
    use std::io::Write as _;
    use std::process::Stdio;
    let input: String = paths(diff).iter().map(|p| format!("{p}\0")).collect();
    let mut cmd = git_cmd(dir, &["check-attr", "-z", "--stdin", "linguist-generated"]);
    let Ok(mut child) = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).no_grants_if_held().spawn() else { return vec![] };
    // written from a thread while the answer is read: git answers as it reads, so a long list would fill both pipes
    let writer = child.stdin.take().map(|mut w| std::thread::spawn(move || { let _ = w.write_all(input.as_bytes()); }));
    let out = child.wait_with_output();
    if let Some(w) = writer {
        let _ = w.join();
    }
    let Ok(o) = out else { return vec![] };
    let text = String::from_utf8_lossy(&o.stdout);
    let f: Vec<&str> = text.split('\0').collect();
    let mut found: Vec<String> = f.chunks_exact(3).filter(|c| matches!(c[2], "set" | "true")).map(|c| c[0].to_string()).collect();
    found.dedup();
    found
}

/// The most lines one context read returns.
const LINES_MAX: usize = 2000;

/// A repo-relative file path the app may read: no absolute path, no `..`, no control characters.
pub(crate) fn rel_path(path: &str) -> Result<&str, String> {
    let ok = !path.is_empty() && path.len() <= 1000 && !path.starts_with('/') && !path.starts_with('-')
        && !path.split('/').any(|p| p.is_empty() || p == "." || p == "..") && !path.chars().any(char::is_control);
    if ok { Ok(path) } else { Err("bad file path".into()) }
}

/// Lines `start..=end` (from 1) of `text`; fewer at its end.
pub(crate) fn slice(text: &str, start: usize, end: usize) -> Vec<String> {
    let start = start.max(1);
    let end = end.min(start + LINES_MAX - 1);
    text.lines().skip(start - 1).take(end.saturating_sub(start) + 1).map(String::from).collect()
}

/// Lines of a file for more diff context: at a commit (`rev`), or the working file now (no `rev`). The working file
/// must stay inside the repo after links are followed.
pub(crate) fn file_lines(dir: &Path, rev: Option<&str>, path: &str, start: usize, end: usize) -> Result<Vec<String>, String> {
    let path = rel_path(path)?;
    let text = match rev {
        Some(r) if (7..=64).contains(&r.len()) && r.chars().all(|c| c.is_ascii_hexdigit()) => super::git(dir, &["show", &format!("{r}:{path}")])?,
        Some(_) => return Err("bad commit id".into()),
        None => {
            let root = super::git(dir, &["rev-parse", "--show-toplevel"])?;
            let root = std::fs::canonicalize(root.trim()).map_err(|e| e.to_string())?;
            let file = std::fs::canonicalize(root.join(path)).map_err(|_| format!("no file {path}"))?;
            if !file.starts_with(&root) || !file.is_file() {
                return Err("bad file path".into());
            }
            let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
            String::from_utf8_lossy(&bytes[..bytes.len().min(super::DIFF_CAP)]).into_owned()
        }
    };
    Ok(slice(&text, start, end))
}

#[tauri::command(async)]
pub fn git_file_lines(cwd: String, rev: Option<String>, path: String, start: usize, end: usize) -> Result<Vec<String>, String> {
    crate::permissions::known(&cwd)?;
    file_lines(&super::git_dir(&cwd)?, rev.as_deref().filter(|r| !r.is_empty()), &path, start, end)
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    pub(crate) fn repo(name: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("practorum-diffs-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        crate::git(&d, &["init", "-q"]).unwrap();
        d
    }

    #[test]
    fn git_file_lines_reads_a_range_at_a_commit_and_refuses_paths_outside_the_repo() {
        let d = repo("lines");
        let text: String = (1..=50).map(|i| format!("line {i}\n")).collect();
        fs::write(d.join("a.txt"), &text).unwrap();
        crate::git(&d, &["add", "a.txt"]).unwrap();
        crate::git(&d, &["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-qm", "x"]).unwrap();
        let sha = crate::git(&d, &["rev-parse", "HEAD"]).unwrap().trim().to_string();
        fs::write(d.join("a.txt"), text.replace("line 12\n", "changed 12\n")).unwrap();
        let cwd = d.to_string_lossy().to_string();
        assert_eq!(git_file_lines(cwd.clone(), Some(sha.clone()), "a.txt".into(), 11, 13).unwrap(), ["line 11", "line 12", "line 13"]);
        assert_eq!(git_file_lines(cwd.clone(), None, "a.txt".into(), 12, 12).unwrap(), ["changed 12"], "no rev: the file now");
        assert_eq!(git_file_lines(cwd.clone(), None, "a.txt".into(), 49, 60).unwrap(), ["line 49", "line 50"], "fewer at the end");
        let outside = d.parent().unwrap().join(format!("secret-{}", std::process::id()));
        fs::write(&outside, "secret\n").unwrap();
        std::os::unix::fs::symlink(&outside, d.join("link")).unwrap();
        for bad in ["../x", "/etc/passwd", "link", "a/../../x", "-p"] {
            assert!(git_file_lines(cwd.clone(), None, bad.into(), 1, 5).is_err(), "{bad}");
        }
        assert!(git_file_lines(cwd.clone(), Some("--output=x".into()), "a.txt".into(), 1, 2).is_err());
        assert!(git_file_lines(cwd, Some(sha), "../a.txt".into(), 1, 2).is_err());
    }

    #[test]
    fn paths_come_from_file_headers_only() {
        let d = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n a\n+++ b/evil\ndiff --git a/my file b/my file\nnew file mode 100644\n--- /dev/null\n+++ b/my file\n@@ -0,0 +1 @@\n+z\n";
        assert_eq!(paths(d), ["x", "my file"]);
    }

    #[test]
    fn git_diff_lists_generated_files_from_gitattributes() {
        let d = repo("gen");
        fs::create_dir_all(d.join("gen")).unwrap();
        fs::create_dir_all(d.join("src")).unwrap();
        fs::write(d.join(".gitattributes"), "gen/** linguist-generated\nsrc/keep.rs -linguist-generated\n").unwrap();
        for f in ["gen/api.js", "Cargo.lock", "src/x.rs", "src/keep.rs", "web/package-lock.json"] {
            fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            fs::write(d.join(f), "x\n").unwrap();
        }
        let v = crate::git_diff(d.to_string_lossy().into(), None, None).unwrap();
        let mut got: Vec<&str> = v["generated"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
        got.sort();
        assert_eq!(got, ["gen/api.js"], "{v}");
    }
}
