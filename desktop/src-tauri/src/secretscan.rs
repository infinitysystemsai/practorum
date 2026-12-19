// Secret scan before the app commits, pushes or opens a pull request: the lines that would leave this Mac are checked
// against the rules in practorum/secret_patterns.json (shared with the engine's scan, practorum/secretscan.py).
//
// A hit says where and what kind, never the value or any part of it. A stop is an error that starts with STOP; the
// UI then shows what was found and asks for a reason to go on. A reason given is logged in
// <state>/secret-overrides.jsonl with the hits (no values).

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Value};

/// Errors that start with this are a scan's stop: the UI offers to go on with a reason.
pub const STOP: &str = "secret-scan: ";
pub const RULES_JSON: &str = include_str!("../../../practorum/secret_patterns.json");

pub struct Rule {
    pub id: String,
    pub name: String,
    pub rx: Regex,
}

pub fn rules() -> &'static [Rule] {
    static R: OnceLock<Vec<Rule>> = OnceLock::new();
    R.get_or_init(|| {
        let v: Value = serde_json::from_str(RULES_JSON).expect("secret_patterns.json is JSON");
        v["rules"].as_array().expect("rules").iter().map(|r| Rule {
            id: r["id"].as_str().unwrap_or_default().to_string(),
            name: r["name"].as_str().unwrap_or_default().to_string(),
            rx: Regex::new(r["regex"].as_str().unwrap_or_default()).expect("a secret rule compiles"),
        }).collect()
    })
}

/// The rules that match one line: {rule, name, length}.
pub fn scan_line(text: &str) -> Vec<Value> {
    rules().iter().filter_map(|r| r.rx.captures(text).map(|c| {
        let len = c.get(1).or_else(|| c.get(0)).map_or(0, |m| m.as_str().chars().count());
        json!({ "rule": r.id, "name": r.name, "length": len })
    })).collect()
}

/// The new path of a `+++ ` header: `b/x`, `"b/x y"`, or /dev/null.
fn path_of(header: &str) -> String {
    let p = header[4..].trim_end_matches('\r');
    let p = p.strip_prefix('"').and_then(|q| q.strip_suffix('"')).unwrap_or(p);
    p.strip_prefix("b/").unwrap_or(p).to_string()
}

/// Hits in the added lines of a unified diff (`git diff`, `git log -p`).
pub fn scan_diff(diff: &str) -> Vec<Value> {
    let (mut hits, mut file, mut line, mut in_hunk) = (Vec::new(), String::new(), 0u64, false);
    let hunk = Regex::new(r"^@@ -\d+(?:,\d+)? \+(\d+)").unwrap();
    for row in diff.split('\n') {
        if row.starts_with("diff --git ") {
            in_hunk = false;
        } else if !in_hunk && row.starts_with("+++ ") {
            file = path_of(row);
        } else if row.starts_with("@@") {
            let n = hunk.captures(row).and_then(|c| c[1].parse().ok());
            in_hunk = n.is_some();
            line = n.unwrap_or(0);
        } else if in_hunk && row.starts_with('+') {
            for mut h in scan_line(&row[1..]) {
                h["file"] = json!(file);
                h["line"] = json!(line);
                hits.push(h);
            }
            line += 1;
        } else if in_hunk && row.starts_with(' ') {
            line += 1;
        }
    }
    hits
}

/// One line naming where the hits are and what kind, never their values.
pub fn describe(hits: &[Value]) -> String {
    let shown: Vec<String> = hits.iter().take(5)
        .map(|h| format!("{}:{} ({})", h["file"].as_str().unwrap_or(""), h["line"], h["name"].as_str().unwrap_or(""))).collect();
    let more = if hits.len() > 5 { format!(" and {} more", hits.len() - 5) } else { String::new() };
    format!("possible secret{} in {}{more}", if hits.len() > 1 { "s" } else { "" }, shown.join(", "))
}

const DIFF: [&str; 8] = ["--no-ext-diff", "--no-textconv", "--no-color", "--text", "--no-renames", "-U0", "--src-prefix=a/", "--dst-prefix=b/"];

/// Most commits a push scans; more (a first push of a long history) is a stop the user can go past with a reason.
const MOST: u64 = 1000;

/// What would leave: the staged changes, and (for a push) every commit on no remote yet, a merge as its change against
/// its first parent. None when more than `most` commits would leave. A diff git cannot give is an error, so the caller
/// stops (fail closed).
fn outgoing(dir: &Path, staged: bool, only: &[String], unpushed: bool, most: u64) -> Result<Option<String>, String> {
    let mut out = String::new();
    if staged {
        let mut a = vec!["-c", "core.quotePath=false", "diff", "--cached"];
        a.extend(DIFF);
        if !only.is_empty() {
            a.push("--");
            a.extend(only.iter().map(String::as_str));
        }
        out += &crate::git(dir, &a)?;
    }
    if unpushed && crate::git(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_err() {
        crate::git(dir, &["rev-parse", "--git-dir"])?;   // no commit yet, or git does not answer: then nothing leaves
    } else if unpushed {
        let n: u64 = crate::git(dir, &["rev-list", "--count", "HEAD", "--not", "--remotes"])?.trim().parse().map_err(|_| "git gave no commit count")?;
        if n > most {
            return Ok(None);
        }
        let mut a = vec!["-c", "core.quotePath=false", "log", "-p", "--format=", "--diff-merges=first-parent"];
        a.extend(DIFF);
        a.extend(["HEAD", "--not", "--remotes"]);
        out += "\n";
        out += &crate::git(dir, &a)?;
    }
    Ok(Some(out))
}

/// Stop (an error starting with STOP) when what would leave `dir` holds a likely secret, unless the user gave a
/// `reason`, which is then logged under `state` with where it was given (`place`).
pub fn check(state: &Path, dir: &Path, staged: bool, unpushed: bool, reason: Option<&str>, place: &str) -> Result<(), String> {
    check_in(state, dir, staged, &[], unpushed, reason, place, MOST)
}

/// `check` of the staged changes of `only` (git pathspecs): the files a commit of chosen files takes.
pub fn check_paths(state: &Path, dir: &Path, only: &[String], unpushed: bool, reason: Option<&str>, place: &str) -> Result<(), String> {
    check_in(state, dir, true, only, unpushed, reason, place, MOST)
}

#[allow(clippy::too_many_arguments)]
fn check_in(state: &Path, dir: &Path, staged: bool, only: &[String], unpushed: bool, reason: Option<&str>, place: &str, most: u64) -> Result<(), String> {
    match outgoing(dir, staged, only, unpushed, most)? {
        Some(out) => decide(state, dir, scan_diff(&out), reason, place),
        None => stop_or_log(state, dir, &[], &format!("more than {most} commits on no remote, too many to scan"), reason, place),
    }
}

/// Stop on `hits` (an error starting with STOP) unless the user gave a `reason`, which is then logged under `state`.
pub fn decide(state: &Path, folder: &Path, hits: Vec<Value>, reason: Option<&str>, place: &str) -> Result<(), String> {
    if hits.is_empty() {
        return Ok(());
    }
    stop_or_log(state, folder, &hits, &describe(&hits), reason, place)
}

fn stop_or_log(state: &Path, folder: &Path, hits: &[Value], what: &str, reason: Option<&str>, place: &str) -> Result<(), String> {
    let reason = reason.map(|r| r.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|r| !r.is_empty());
    let Some(reason) = reason else {
        return Err(format!("{STOP}{what}. Nothing was {place}. Remove it, or go on with a reason."));
    };
    if reason.chars().count() > 500 {
        return Err("give a reason of at most 500 characters".into());
    }
    let rec = json!({ "time": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()), "place": place,
                      "folder": folder, "reason": reason, "hits": hits, "what": what });
    let _ = std::fs::create_dir_all(state);
    use std::io::Write;
    std::fs::OpenOptions::new().create(true).append(true).open(state.join("secret-overrides.jsonl"))
        .and_then(|mut f| writeln!(f, "{rec}"))
        .map_err(|e| format!("could not log the reason: {e}"))
}

/// Reason (one line, at most 500 characters) for the next commit of `feature` the scan would stop with only these `hits`
/// (file and rule, as the user saw them): the engine takes it once and logs it in the run (practorum/secretscan.py).
fn allow_once_in(space: &Path, reason: &str, feature: &str, hits: &[Value]) -> Result<(), String> {
    let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err("give a reason of at most 500 characters".into());
    }
    // reduced to (file, rule) pairs first, then capped: 100+ hit lines in one file must not drop another file's pair
    let pairs: std::collections::BTreeSet<(&str, &str)> = hits.iter().filter_map(|h| Some((h["file"].as_str()?, h["rule"].as_str()?))).collect();
    let hits: Vec<Value> = pairs.into_iter().take(1000).map(|(f, r)| json!({ "file": f, "rule": r })).collect();
    if feature.is_empty() || hits.is_empty() {
        return Err("an override names the feature and the hits it allows".into());
    }
    let tmp = space.join("secret-override.tmp");
    std::fs::write(&tmp, json!({ "reason": reason, "feature": feature, "hits": hits }).to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, space.join("secret-override.json")).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn allow_secret_once(space: String, reason: String, feature: String, hits: Vec<Value>) -> Result<(), String> {
    if !crate::valid_space(&space) {
        return Err("bad run space".into());
    }
    crate::permissions::known(&space)?;
    allow_once_in(Path::new(&space), &reason, &feature, &hits)
}

/// `text` with its secrets, e-mail addresses and home folder taken out, for what the user copies or exports.
#[tauri::command]
pub fn redact_text(text: String) -> String {
    crate::diagnostics::redact(&text, &std::env::var("HOME").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn aws() -> String { ["AKIA", "Z7QX4MLD2PRT8WNA"].concat() }

    #[test]
    fn a_diff_hit_names_file_line_and_rule_but_not_the_value() {
        let diff = format!("diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -3,0 +4,2 @@\n+x = 1\n+key = '{}'\n\
                            diff --git a/o b/o\n--- a/o\n+++ b/o\n@@ -1 +1 @@\n-k = '{}'\n+k = ''\n", aws(), aws());
        let hits = scan_diff(&diff);
        let got: Vec<(String, u64, String)> = hits.iter().map(|h| (h["file"].as_str().unwrap().into(), h["line"].as_u64().unwrap(), h["rule"].as_str().unwrap().into())).collect();
        assert_eq!(got, [("app.py".to_string(), 5, "aws-access-key".to_string())]);
        assert!(!serde_json::to_string(&hits).unwrap().contains(&aws()), "a hit must not hold the secret");
        assert!(!describe(&hits).contains(&aws()[4..]), "the message must not show the secret");
    }

    fn sh(dir: &Path, args: &[&str]) {
        assert!(Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().status.success(), "git {args:?}");
    }

    #[test]
    fn a_commit_or_push_with_a_secret_stops_until_a_reason_is_given() {
        let root = std::env::temp_dir().join(format!("practorum-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (repo, state) = (root.join("repo"), root.join("state"));
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("conf.py"), format!("K = '{}'\n", aws())).unwrap();
        sh(&repo, &["add", "-A"]);
        let e = check(&state, &repo, true, false, None, "committed").unwrap_err();
        assert!(e.starts_with(STOP) && e.contains("conf.py:1 (AWS access key)") && !e.contains(&aws()[4..]), "stops without the value");
        assert!(check(&state, &repo, true, false, Some("  "), "committed").is_err(), "a blank reason is no reason");
        sh(&repo, &["-c", "user.name=a", "-c", "user.email=a@b", "commit", "-q", "-m", "c"]);
        assert!(check(&state, &repo, false, false, None, "pushed").is_ok(), "nothing staged, no push");
        assert!(check(&state, &repo, false, true, None, "pushed").unwrap_err().starts_with(STOP), "the commit is not on a remote");
        check(&state, &repo, false, true, Some("test key"), "pushed").unwrap();
        let log = std::fs::read_to_string(state.join("secret-overrides.jsonl")).unwrap();
        assert!(log.contains("\"reason\":\"test key\"") && log.contains("aws-access-key") && !log.contains(&aws()[4..]), "logged without the value");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_run_override_is_one_line_with_a_reason() {
        let dir = std::env::temp_dir().join(format!("practorum-allow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hits = [json!({ "file": "conf.py", "line": 1, "rule": "aws-access-key", "name": "AWS access key" })];
        assert!(allow_once_in(&dir, " \n ", "f1", &hits).is_err() && allow_once_in(&dir, &"x".repeat(501), "f1", &hits).is_err());
        assert!(allow_once_in(&dir, "ok", "", &hits).is_err() && allow_once_in(&dir, "ok", "f1", &[json!({})]).is_err(), "names a feature and hits");
        allow_once_in(&dir, "a test\nfixture", "f1", &hits).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("secret-override.json")).unwrap(),
                   r#"{"feature":"f1","hits":[{"file":"conf.py","rule":"aws-access-key"}],"reason":"a test fixture"}"#);
        // 150 hit lines in one file and one in another: both pairs are kept
        let mut many: Vec<Value> = (0..150).map(|i| json!({ "file": "a.py", "line": i, "rule": "aws-access-key" })).collect();
        many.push(json!({ "file": "b.py", "line": 1, "rule": "aws-access-key" }));
        allow_once_in(&dir, "fixtures", "f1", &many).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("secret-override.json")).unwrap(),
                   r#"{"feature":"f1","hits":[{"file":"a.py","rule":"aws-access-key"},{"file":"b.py","rule":"aws-access-key"}],"reason":"fixtures"}"#);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_push_scans_merge_commits_and_stops_when_there_are_too_many_commits() {
        let root = std::env::temp_dir().join(format!("practorum-scan-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (repo, state) = (root.join("repo"), root.join("state"));
        std::fs::create_dir_all(&repo).unwrap();
        let commit = |m: &str| sh(&repo, &["-c", "user.name=a", "-c", "user.email=a@b", "commit", "-q", "-m", m]);
        assert!(check_in(&state, &root.join("gone"), false, &[], true, None, "pushed", 1000).is_err(), "git that does not answer stops it");
        sh(&repo, &["init", "-q", "-b", "main"]);
        check_in(&state, &repo, false, &[], true, None, "pushed", 1000).expect("a repo without a commit has nothing to push");
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        sh(&repo, &["add", "-A"]); commit("a");
        sh(&repo, &["checkout", "-q", "-b", "side"]);
        std::fs::write(repo.join("b.txt"), "b\n").unwrap();
        sh(&repo, &["add", "-A"]); commit("b");
        sh(&repo, &["checkout", "-q", "main"]);
        sh(&repo, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
        std::fs::write(repo.join("m.txt"), format!("{}\n", aws())).unwrap();   // only the merge commit adds it
        sh(&repo, &["add", "-A"]); commit("merge");
        assert!(check_in(&state, &repo, false, &[], true, None, "pushed", 1000).unwrap_err().contains("m.txt:1"), "the merge's own change is scanned");
        std::fs::write(repo.join("m.txt"), "clean\n").unwrap();
        sh(&repo, &["add", "-A"]); commit("clean");
        let e = check_in(&state, &repo, false, &[], true, None, "pushed", 2).unwrap_err();
        assert!(e.starts_with(STOP) && e.contains("more than 2 commits"), "too many commits stop: {e}");
        check_in(&state, &repo, false, &[], true, Some("first push"), "pushed", 2).unwrap();
        let _ = std::fs::remove_dir_all(root);
    }
}
