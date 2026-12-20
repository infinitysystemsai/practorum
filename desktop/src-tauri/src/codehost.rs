// Which code host a project's pull requests live on, read from its remote URL, and the GitLab backend over the user's
// own `glab`: merge requests listed, read, checked, commented on and merged. GitHub (`gh`, in reviews.rs) stays the
// default; a repo whose remote is on a GitLab host goes here.
//
// glab gets the same care as gh: an argv (never a shell), no prompts, the folder's own git config defused in untrusted
// folders, numbers and commits checked first, text on stdin. Only `glab api` is used: REST paths stay the same
// across glab versions, its subcommands' flags do not.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::reviews::{is_sha, pr_arg, QUERY_MAX};
use crate::grants::NoGrants as _;

#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum Host {
    GitHub,
    GitLab,
}

#[cfg(not(target_os = "linux"))]
pub(crate) const NO_GLAB: &str = "The GitLab CLI (glab) is not installed. Install it with `brew install glab`, then sign in with `glab auth login`.";
#[cfg(target_os = "linux")]
pub(crate) const NO_GLAB: &str = "The GitLab CLI (glab) is not installed. Install it from gitlab.com/gitlab-org/cli (`sudo dnf install glab` on Fedora), then sign in with `glab auth login`.";
const NO_GLAB_LOGIN: &str = "glab is not signed in to GitLab. Run `glab auth login` in a terminal, then try again.";

/// The host name of a remote URL: `https://host/…`, `ssh://user@host:port/…` or scp-like `user@host:path`.
pub(crate) fn host_of_url(url: &str) -> Option<String> {
    let url = url.trim();
    let host = if let Ok(u) = url::Url::parse(url).map_err(|_| ()).and_then(|u| if u.has_host() { Ok(u) } else { Err(()) }) {
        u.host_str()?.to_string()
    } else {
        let (left, _) = url.split_once(':')?;
        left.rsplit('@').next()?.to_string()
    };
    (!host.is_empty() && !host.contains('/')).then(|| host.to_ascii_lowercase())
}

/// A GitLab host: one of its labels is `gitlab` (gitlab.com, gitlab.example.com), or the user's own GITLAB_HOST names it.
fn is_gitlab(host: &str, users_host: Option<&str>) -> bool {
    host.trim_end_matches('.').split('.').any(|l| l == "gitlab") || own_host(users_host).as_deref() == Some(host)
}

fn is_github(host: &str) -> bool {
    host == "github.com" || host.ends_with(".github.com")
}

/// The host a GITLAB_HOST value names (a URL or a bare host name); none when it is unset or blank.
fn own_host(users_host: Option<&str>) -> Option<String> {
    let h = users_host.map(str::trim).filter(|h| !h.is_empty())?;
    Some(host_of_url(h).unwrap_or_else(|| h.to_ascii_lowercase()))
}

fn users_gitlab_host() -> Option<String> {
    std::env::var("GITLAB_HOST").ok()
}

/// (name, fetch URL) of each remote of the repo, origin first.
fn remotes(dir: &Path) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = vec![];
    for line in super::git(dir, &["remote", "-v"]).unwrap_or_default().lines() {
        let Some((name, url)) = line.split_once('\t').and_then(|(n, rest)| Some((n, rest.strip_suffix(" (fetch)")?))) else { continue };
        if !name.starts_with('-') && !list.iter().any(|(n, _)| n == name) {
            list.push((name.to_string(), url.trim().to_string()));
        }
    }
    list.sort_by_key(|(n, _)| n != "origin");
    list
}

/// The remote a project's merge requests live on: the first on a GitLab host (origin first). None when any remote is on
/// GitHub: then the pull requests are there, wherever origin points (a GitLab mirror as origin, the PRs upstream).
fn pick_gitlab<'a>(remotes: &'a [(String, String)], users_host: Option<&str>) -> Option<&'a (String, String)> {
    if remotes.iter().any(|(_, u)| host_of_url(u).is_some_and(|h| is_github(&h))) {
        return None;
    }
    remotes.iter().find(|(_, u)| host_of_url(u).is_some_and(|h| is_gitlab(&h, users_host)))
}

/// The repo's GitLab remote, as (name, URL).
pub(crate) fn gitlab_remote(dir: &Path) -> Option<(String, String)> {
    pick_gitlab(&remotes(dir), users_gitlab_host().as_deref()).cloned()
}

/// The host of the repo at `dir`. No remote (or no repo): GitHub, as before.
pub(crate) fn host(dir: &Path) -> Host {
    if gitlab_remote(dir).is_some() { Host::GitLab } else { Host::GitHub }
}

/// The project path of a remote URL, URL-encoded as GitLab's API takes it (`group%2Fsub%2Fproject`); each part as
/// GitLab allows it, so nothing in it can change the API path.
pub(crate) fn project_of_url(url: &str) -> Option<String> {
    let url = url.trim();
    let path = match url::Url::parse(url) {
        Ok(u) if u.has_host() => u.path().to_string(),
        _ => url.split_once(':')?.1.to_string(),
    };
    let path = path.trim_matches('/');
    let parts: Vec<&str> = path.strip_suffix(".git").unwrap_or(path).split('/').collect();
    let ok = |p: &&str| !p.is_empty() && !p.starts_with(['-', '.']) && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    (parts.len() >= 2 && parts.iter().all(ok)).then(|| parts.join("%2F"))
}

/// The GitLab host glab is pointed at and the project it is asked about: both from the GitLab remote's URL, checked.
fn gitlab_target(dir: &Path) -> Result<(String, String), String> {
    let (_, url) = gitlab_remote(dir).ok_or("this project has no GitLab remote")?;
    let host = host_of_url(&url)
        .filter(|h| h.len() <= 253 && h.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) && !h.starts_with(['-', '.']))
        .ok_or("this project has no GitLab remote")?;
    Ok((host, project_of_url(&url).ok_or("the GitLab remote's URL names no project glab can be asked about")?))
}

/// A project API path's placeholder: `glab_raw` puts the GitLab remote's own project in its place, so glab never
/// picks one itself (from another remote, or one it resolved before).
pub(crate) const PROJECT: &str = "projects/:fullpath/";

/// glab's variables that name a host or carry a token. The token is for the host the user's own GITLAB_HOST names, or
/// gitlab.com when it names none: a repo's remote must never send it anywhere else.
const GLAB_HOST_VARS: [&str; 4] = ["GITLAB_HOST", "GITLAB_URI", "GITLAB_URL", "GL_HOST"];
const GLAB_TOKEN_VARS: [&str; 3] = ["GITLAB_TOKEN", "GITLAB_ACCESS_TOKEN", "OAUTH_TOKEN"];

fn token_meant_for(host: &str, users_host: Option<&str>) -> bool {
    match own_host(users_host) {
        Some(h) => h == host,
        None => host == "gitlab.com",
    }
}

fn glab_error(stderr: &str, stdout: &str) -> String {
    let err = stderr.trim();
    let low = err.to_lowercase();
    // a 401 answer, never any 401 in the text (`!401`, a pipeline id)
    if low.contains("glab auth login") || low.contains("http 401") || low.contains("401 unauthorized") || low.contains("not logged in") {
        return NO_GLAB_LOGIN.into();
    }
    if err.is_empty() { stdout.trim().to_string() } else { err.to_string() }
}

/// How long glab may take before it is stopped (it may wait on a network that never answers).
const GLAB_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 15 } else { 60 });

/// Run `cmd` in its own process group with `input` on stdin: its output, or none when it was still running after
/// `limit` (then it is stopped, its children too).
pub(crate) fn output_within(mut cmd: Command, input: Option<&str>, limit: Duration) -> std::io::Result<Option<Output>> {
    use std::io::{Read, Write};
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).no_grants_if_held().spawn()?;
    if let (Some(text), Some(mut stdin)) = (input.map(str::to_string), child.stdin.take()) {
        std::thread::spawn(move || { let _ = stdin.write_all(text.as_bytes()); });   // a child that never reads must not hold us
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let drain = |r: Option<Box<dyn Read + Send>>, which: usize| {
        let tx = tx.clone();
        std::thread::spawn(move || { let mut b = Vec::new(); if let Some(mut r) = r { let _ = r.read_to_end(&mut b); } let _ = tx.send((which, b)); });
    };
    drain(child.stdout.take().map(|r| Box::new(r) as Box<dyn Read + Send>), 0);
    drain(child.stderr.take().map(|r| Box::new(r) as Box<dyn Read + Send>), 1);
    let end = Instant::now() + limit;
    // its whole group, the leader gone or not (a pgid is not reused while a member of the group lives)
    let kill_group = |pid: u32| crate::kill_tree(pid as i32);
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if Instant::now() >= end {
            kill_group(child.id());
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // a child it left behind (a credential helper, an ssh master) may hold the pipes open: within the same limit, then
    // its group is stopped and what did not come is empty
    let mut got = [Vec::new(), Vec::new()];
    for _ in 0..2 {
        let wait = end.saturating_duration_since(Instant::now());
        let part = rx.recv_timeout(wait).or_else(|_| { kill_group(child.id()); rx.recv_timeout(Duration::from_secs(1)) });
        let Ok((which, b)) = part else { break };
        got[which] = b;
    }
    let [stdout, stderr] = got;
    #[cfg(windows)]
    if status.code() == Some(127) { return Err(std::io::ErrorKind::NotFound.into()) }   // not inside WSL (wsl.rs inside)
    Ok(Some(Output { status, stdout, stderr }))
}

/// Run glab in `dir`: (succeeded, stdout, stderr). `input` goes to its stdin.
fn glab_raw(dir: &Path, args: &[&str], input: Option<&str>) -> Result<(bool, String, String), String> {
    let (host, project) = gitlab_target(dir)?;
    let mut cmd = Command::new("glab");
    // `--hostname` right after the command (`api`, `auth status`): the host is the remote's, never one a repo's own glab
    // config picks
    let (words, rest) = args.split_at(if args.starts_with(&["auth", "status"]) { 2 } else { 1.min(args.len()) });
    if words.is_empty() {
        return Err("nothing to ask glab".into());
    }
    let rest = rest.iter().map(|a| a.strip_prefix(PROJECT).map_or(a.to_string(), |p| format!("projects/{project}/{p}")));
    cmd.current_dir(dir).args(words).args(["--hostname", &host]).args(rest)
        .env("NO_PROMPT", "1").env("NO_COLOR", "1").env("GLAB_CHECK_UPDATE", "false");
    let users_host = users_gitlab_host();
    for v in GLAB_HOST_VARS {
        cmd.env_remove(v);
    }
    if !token_meant_for(&host, users_host.as_deref()) {
        for v in GLAB_TOKEN_VARS {
            cmd.env_remove(v);
        }
    }
    if !super::permissions::trusted(&super::state_dir(), dir) {
        // a repo's own glab settings (`.git/glab-cli`) could point glab elsewhere: only in a folder the user trusts
        let git_dir = super::git(dir, &["rev-parse", "--absolute-git-dir"]).map(|d| std::path::PathBuf::from(d.trim())).ok();
        // a link counts even when it leads nowhere, as the engine's lexists does
        let there = |p: std::path::PathBuf| std::fs::symlink_metadata(p).is_ok();
        if git_dir.is_some_and(|g| there(g.join("glab-cli"))) || there(dir.join(".glab-cli")) {
            return Err("this folder has its own glab settings: trust the folder first".into());
        }
        super::git_ok()?;
        cmd.envs(super::guard_env(dir));   // glab reads the repo's remotes with git: the folder's own config starts nothing
    }
    #[cfg(test)]
    super::reviews::TEST_PATH.with(|p| if let Some(p) = &*p.borrow() { cmd.env("PATH", p); });
    let out = output_within(super::wsl::inside(cmd), input, GLAB_LIMIT)
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { NO_GLAB.to_string() } else { format!("could not run glab: {e}") })?
        .ok_or_else(|| format!("glab did not answer within {} s and was stopped: check the network and try again", GLAB_LIMIT.as_secs()))?;
    Ok((out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned()))
}

/// glab is signed in to the host of the repo's GitLab remote.
pub(crate) fn signed_in(dir: &Path) -> bool {
    glab_raw(dir, &["auth", "status"], None).is_ok_and(|(ok, ..)| ok)
}

/// The host of the repo's GitLab remote, as glab is pointed at it.
pub(crate) fn gitlab_host(dir: &Path) -> Option<String> {
    gitlab_target(dir).ok().map(|(h, _)| h)
}

pub(crate) fn glab(dir: &Path, args: &[&str], input: Option<&str>) -> Result<String, String> {
    let (ok, out, err) = glab_raw(dir, args, input)?;
    if ok { Ok(out) } else { Err(glab_error(&err, &out)) }
}

/// `glab api` GET of a path of this project, with query fields (each `key=value` one argument).
pub(crate) fn get(dir: &Path, path: &str, fields: &[String]) -> Result<Value, String> {
    let mut args = vec!["api".to_string(), "--method".into(), "GET".into(), format!("{PROJECT}{path}")];
    for f in fields {
        args.extend(["-f".into(), f.clone()]);
    }
    let out = glab(dir, &args.iter().map(String::as_str).collect::<Vec<_>>(), None)?;
    serde_json::from_str(&out).map_err(|e| format!("glab gave an unexpected answer: {e}"))
}

/// Every page (100 a page, at most `pages`) of a list GET: a busy merge request has more than 100 notes.
pub(crate) fn get_pages(dir: &Path, path: &str, fields: &[String], pages: u32) -> Result<Vec<Value>, String> {
    let mut all = vec![];
    for page in 1..=pages {
        let mut f = fields.to_vec();
        f.extend(["per_page=100".to_string(), format!("page={page}")]);
        let got = get(dir, path, &f)?.as_array().cloned().unwrap_or_default();
        let last = got.len() < 100;
        all.extend(got);
        if last { break }
    }
    Ok(all)
}

pub(crate) fn user(v: &Value) -> String {
    v["username"].as_str().unwrap_or("").to_string()
}

/// One word for a pipeline, as `checks_state` says it for GitHub: fail, pending, pass or none.
fn pipeline_state(status: &str) -> &'static str {
    match status {
        "" => "none",
        "success" | "skipped" => "pass",
        "failed" | "canceled" => "fail",
        _ => "pending",
    }
}

/// A merge request's checks: its head pipeline when GitLab sends one (a single merge request), else what its merge
/// status says (lists carry no pipeline).
fn mr_checks_state(m: &Value) -> &'static str {
    match m["head_pipeline"]["status"].as_str() {
        Some(s) => pipeline_state(s),
        None => match m["detailed_merge_status"].as_str() {
            Some("ci_must_pass") => "fail",
            Some("ci_still_running") => "pending",
            _ => "none",
        },
    }
}

/// GitHub's review decision words, from GitLab's merge status.
fn mr_review(m: &Value) -> &'static str {
    match m["detailed_merge_status"].as_str() {
        Some("requested_changes") => "CHANGES_REQUESTED",
        Some("not_approved") => "REVIEW_REQUIRED",
        _ => "",
    }
}

/// The rows `reviews::parse_list` gives, from GitLab merge requests.
fn mr_rows(list: &Value) -> Vec<Value> {
    list.as_array().into_iter().flatten().map(|m| json!({
        "number": m["iid"], "title": m["title"], "author": user(&m["author"]), "updated": m["updated_at"],
        "head": m["source_branch"], "base": m["target_branch"],
        "draft": m["draft"].as_bool().or(m["work_in_progress"].as_bool()).unwrap_or(false),
        "review": mr_review(m), "checks": mr_checks_state(m),
        "sha": m["sha"], "url": m["web_url"], "conflicts": m["has_conflicts"].as_bool().unwrap_or(false),
    })).collect()
}

/// A GitLab user name as GitLab allows it.
fn is_username(s: &str) -> bool {
    (1..=255).contains(&s.len()) && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// The open merge requests of one of the page's lists, narrowed by the user's search (plain words: GitLab's search has
/// no qualifiers). Same lists as on GitHub, but a team review request: GitLab has none.
pub(crate) fn mr_list(dir: &Path, filter: &str, query: &str) -> Result<Vec<Value>, String> {
    let query = query.trim();
    if query.len() > QUERY_MAX || query.chars().any(char::is_control) {
        return Err(format!("a search is one line of at most {QUERY_MAX} characters"));
    }
    let mut fields: Vec<String> = ["state=opened", "per_page=50", "order_by=updated_at"].map(String::from).into();
    match filter {
        "review" => {
            let me = glab(dir, &["api", "user"], None).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|v| user(&v));
            let me = me.filter(|m| is_username(m)).ok_or("glab did not say which GitLab user you are")?;
            fields.push(format!("reviewer_username={me}"));
        }
        "mine" => fields.push("scope=created_by_me".into()),
        "all" => {}
        "team" => return Err("GitLab has no team review requests: pick another list".into()),
        _ => return Err("unknown list".into()),
    }
    if !query.is_empty() {
        fields.push(format!("search={query}"));
    }
    Ok(mr_rows(&get(dir, "merge_requests", &fields)?))
}

/// `glab api` call with a JSON body on stdin (`--input -`: glab sends it as application/json).
pub(crate) fn send(dir: &Path, method: &str, path: &str, body: &Value) -> Result<Value, String> {
    let out = glab(dir, &["api", "--method", method, &format!("{PROJECT}{path}"), "--input", "-"], Some(&body.to_string()))?;
    Ok(serde_json::from_str(&out).unwrap_or(Value::Null))
}

fn names(list: &Value) -> Vec<String> {
    list.as_array().into_iter().flatten().map(user).filter(|u| !u.is_empty()).collect()
}

/// How many pages of notes are read (100 a page; system notes count too).
pub(crate) const NOTE_PAGES: u32 = 30;

/// A merge request with its comments, in the shape `reviews::parse_view` gives (`host: gitlab`). GitLab gives no line
/// counts; system notes (pushes, label changes) are left out of the conversation.
pub(crate) fn mr_view(dir: &Path, number: u64) -> Result<Value, String> {
    let n = pr_arg(number)?;
    let m = get(dir, &format!("merge_requests/{n}"), &[])?;
    let notes = get_pages(dir, &format!("merge_requests/{n}/notes"), &["sort=asc", "order_by=created_at"].map(String::from), NOTE_PAGES)?;
    let thread: Vec<Value> = notes.iter().filter(|c| c["system"] != true)
        .map(|c| json!({ "author": user(&c["author"]), "body": c["body"], "time": c["created_at"], "kind": "comment",
                         "id": c["id"].as_u64().map(|i| i.to_string()), "mine": false, "reactions": [] }))
        .collect();
    let state = match m["state"].as_str() { Some("opened") => "OPEN", Some("merged") => "MERGED", _ => "CLOSED" };
    let mergeable = if m["has_conflicts"] == true { "CONFLICTING" }
        else if matches!(m["detailed_merge_status"].as_str(), Some("checking" | "unchecked" | "preparing")) { "UNKNOWN" } else { "MERGEABLE" };
    Ok(json!({
        "number": m["iid"], "title": m["title"], "body": m["description"].as_str().unwrap_or(""), "author": user(&m["author"]),
        "url": m["web_url"], "state": state, "draft": m["draft"].as_bool().unwrap_or(false),
        "head": m["source_branch"], "base": m["target_branch"], "sha": m["sha"], "review": mr_review(&m), "mergeable": mergeable,
        "additions": null, "deletions": null, "files": m["changes_count"].as_str().and_then(|c| c.parse::<u64>().ok()),
        "checks": mr_checks_state(&m), "created": m["created_at"], "thread": thread,
        "auto": m["merge_when_pipeline_succeeds"].as_bool().unwrap_or(false),
        "labels": m["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>(),
        "assignees": names(&m["assignees"]), "requested": names(&m["reviewers"]), "teams": [], "host": "gitlab",
    }))
}

/// GitHub's check buckets, from a GitLab job status.
pub(crate) fn bucket(status: &str) -> &'static str {
    match status {
        "success" => "pass",
        "failed" => "fail",
        "canceled" => "cancel",
        "skipped" | "manual" => "skipping",
        _ => "pending",
    }
}

/// The jobs of the merge request's head pipeline, in the shape `gh pr checks --json` gives. No pipeline: no checks.
pub(crate) fn mr_checks(dir: &Path, number: u64) -> Result<Value, String> {
    let n = pr_arg(number)?;
    let m = get(dir, &format!("merge_requests/{n}"), &[])?;
    let Some(pipe) = m["head_pipeline"].as_object().map(|p| &p["id"]) else { return Ok(json!([])) };
    let id = pipe.as_u64().filter(|i| *i > 0).ok_or("glab gave an unexpected pipeline")?;
    let jobs = get(dir, &format!("pipelines/{id}/jobs"), &["per_page=100".into()])?;
    Ok(json!(jobs.as_array().into_iter().flatten().map(|j| {
        let status = j["status"].as_str().unwrap_or("");
        json!({ "name": j["name"], "state": status.to_ascii_uppercase(), "bucket": bucket(status), "link": j["web_url"],
                "workflow": j["stage"], "startedAt": j["started_at"], "completedAt": j["finished_at"] })
    }).collect::<Vec<_>>()))
}

/// A comment on the merge request; the body goes on stdin.
pub(crate) fn mr_comment(dir: &Path, number: u64, body: &str) -> Result<(), String> {
    let n = pr_arg(number)?;
    if body.trim().is_empty() {
        return Err("write something first".into());
    }
    send(dir, "POST", &format!("merge_requests/{n}/notes"), &json!({ "body": body })).map(|_| ())
}

/// Merge with a merge commit or squashed, at `sha` when given (GitLab refuses when the head moved). GitLab merges the
/// way the project is set up to (merge commit, semi-linear or fast-forward): a rebase merge is not asked for here.
pub(crate) fn mr_merge_at(dir: &Path, number: u64, method: &str, sha: Option<&str>) -> Result<String, String> {
    let n = pr_arg(number)?;
    let squash = match method {
        "merge" => false,
        "squash" => true,
        _ => return Err("GitLab merges the way the project is set up: pick merge or squash".into()),
    };
    let mut body = json!({ "squash": squash });
    if let Some(sha) = sha {
        if !is_sha(sha) {
            return Err("bad commit id".into());
        }
        body["sha"] = json!(sha);
    }
    send(dir, "PUT", &format!("merge_requests/{n}/merge"), &body)?;
    Ok(format!("Merged !{n}"))
}

#[cfg(test)]
pub(crate) fn mr_merge(dir: &Path, number: u64, method: &str) -> Result<String, String> {
    mr_merge_at(dir, number, method, None)
}

/// What a GitHub-only action says on a GitLab project, instead of gh's own error.
pub(crate) const GITHUB_ONLY: &str = "This project's remote is on GitLab: this works on GitHub only.";

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::PathBuf;

    #[test]
    fn the_gitlab_backend_maps_mr_list_json_to_the_same_rows_as_gh() {
        let gh = r#"[{"number":7,"title":"Add x","author":{"login":"ann"},"updatedAt":"2026-12-10T10:00:00Z","headRefName":"x",
            "baseRefName":"main","isDraft":true,"reviewDecision":"CHANGES_REQUESTED","headRefOid":"abc1234","url":"https://github.com/o/r/pull/7",
            "statusCheckRollup":[{"status":"COMPLETED","conclusion":"FAILURE"}],"mergeable":"CONFLICTING"}]"#;
        let gl = json!([{"iid":7,"id":9001,"title":"Add x","author":{"username":"ann"},"updated_at":"2026-12-10T10:00:00Z","source_branch":"x",
            "target_branch":"main","draft":true,"detailed_merge_status":"requested_changes","sha":"abc1234","web_url":"https://github.com/o/r/pull/7",
            "head_pipeline":{"id":3,"status":"failed"},"has_conflicts":true}]);
        assert_eq!(mr_rows(&gl), super::super::reviews::parse_list(gh).unwrap());
        // a list has no pipeline: its merge status says what it can
        let running = mr_rows(&json!([{"iid": 1, "detailed_merge_status": "ci_still_running"}, {"iid": 2, "detailed_merge_status": "not_approved"}]));
        assert_eq!((running[0]["checks"].as_str(), running[1]["review"].as_str(), running[1]["checks"].as_str()), (Some("pending"), Some("REVIEW_REQUIRED"), Some("none")));
    }

    pub(crate) fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("practorum-codehost-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A fake `glab` first on the child's PATH: it logs its argv (one per line, then `--`) and stdin, and prints the
    /// answer for its API path (`answers`, by path without `projects/<project>/`), else `{}`; `fail` paths exit 1.
    pub(crate) fn fake_glab(dir: &Path, answers: &[(&str, &str)], fail: &[(&str, &str)]) -> PathBuf {
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let mut cases = String::new();
        for (path, out) in answers {
            fs::write(bin.join(format!("a{}.txt", cases.len())), out).unwrap();
            cases.push_str(&format!("  *' {path} '*) cat '{}/a{}.txt' ;;\n", bin.display(), cases.len()));
        }
        for (path, err) in fail {
            cases.push_str(&format!("  *' {path} '*) echo '{err}' >&2; exit 1 ;;\n"));
        }
        let script = format!("#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done >> '{log}/argv.log'\necho -- >> '{log}/argv.log'\n\
                              cat >> '{log}/stdin.log'\nargs=\" $(echo \"$*\" | sed 's#projects/[^/ ]*/##') \"\ncase \"$args\" in\n{cases}  *) echo '{{}}' ;;\nesac\n",
                             log = dir.display());
        fs::write(bin.join("glab"), script).unwrap();
        fs::set_permissions(bin.join("glab"), fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:/usr/bin:/bin", bin.display());
        super::super::reviews::TEST_PATH.with(|p| *p.borrow_mut() = Some(path.into()));
        dir.join("argv.log")
    }

    pub(crate) fn calls(log: &Path) -> Vec<Vec<String>> {
        let text = fs::read_to_string(log).unwrap_or_default();
        text.split("--\n").filter(|c| !c.is_empty()).map(|c| c.lines().map(String::from).collect()).collect()
    }

    pub(crate) fn git_repo(d: &Path, url: &str) -> PathBuf {
        let r = d.join("repo");
        fs::create_dir_all(&r).unwrap();
        assert!(Command::new("git").arg("-C").arg(&r).args(["init", "-q"]).status().unwrap().success());
        if !url.is_empty() {
            assert!(Command::new("git").arg("-C").arg(&r).args(["remote", "add", "origin", url]).status().unwrap().success());
        }
        r
    }

    /// A git repo whose origin is on gitlab.com (the fake glab logs into it).
    pub(crate) fn gl_repo(name: &str) -> PathBuf {
        git_repo(&tmp(name), "git@gitlab.com:g/p.git")
    }

    #[test]
    fn glab_is_pointed_at_the_remotes_host_and_gets_a_token_only_for_that_host() {
        assert!(token_meant_for("gitlab.com", None) && token_meant_for("git.corp", Some("https://git.corp")) && token_meant_for("git.corp", Some("git.corp")));
        assert!(!token_meant_for("gitlab.evil.example", None) && !token_meant_for("gitlab.evil.example", Some("gitlab.com")));
        // a GITLAB_HOST of the user's own names the one host their token is for: gitlab.com gets it only when named or unset
        assert!(!token_meant_for("gitlab.com", Some("git.corp")) && token_meant_for("gitlab.com", Some("https://gitlab.com")) && token_meant_for("gitlab.com", Some(" ")));
        let d = tmp("glab-host");
        let r = git_repo(&d, "https://gitlab.evil.example/g/p.git");
        fake_glab(&r, &[], &[]);
        let bin = r.join("bin");
        fs::write(bin.join("glab"), "#!/bin/sh\necho \"$*\"; env | grep -E '^(GITLAB_|OAUTH_|GL_HOST)' || true\n").unwrap();
        fs::set_permissions(bin.join("glab"), fs::Permissions::from_mode(0o755)).unwrap();
        let out = glab(&r, &["api", "user"], None).unwrap();
        assert!(out.starts_with("api --hostname gitlab.evil.example user"), "{out}");
        assert!(!out.contains("GITLAB_HOST") && !out.contains("GITLAB_TOKEN"), "no host or token variables for this host: {out}");
        // a folder not trusted with its own glab settings is refused before glab runs
        std::os::unix::fs::symlink(d.join("nowhere"), r.join(".glab-cli")).unwrap();   // a dangling link counts too
        assert!(glab(&r, &["api", "user"], None).unwrap_err().contains("own glab settings"));
        fs::remove_file(r.join(".glab-cli")).unwrap();
        fs::create_dir_all(r.join(".git").join("glab-cli")).unwrap();
        assert!(glab(&r, &["api", "user"], None).unwrap_err().contains("own glab settings"));
        assert!(glab(&tmp("glab-none"), &["api", "user"], None).unwrap_err().contains("no GitLab remote"));
    }

    #[test]
    fn the_host_comes_from_the_remote_url() {
        for (url, h) in [("https://gitlab.com/g/p.git", Host::GitLab), ("git@gitlab.com:g/sub/p.git", Host::GitLab),
                         ("ssh://git@gitlab.example.com:2222/g/p.git", Host::GitLab), ("https://code.gitlab.corp/p", Host::GitLab),
                         ("https://github.com/o/r.git", Host::GitHub), ("git@github.com:o/r.git", Host::GitHub),
                         ("https://mygitlab.com/o/r", Host::GitHub), ("https://github.com/gitlab/r", Host::GitHub), ("", Host::GitHub), ("/srv/r.git", Host::GitHub)] {
            assert_eq!(pick_gitlab(&[("origin".into(), url.into())], None).map_or(Host::GitHub, |_| Host::GitLab), h, "{url}");
        }
        let d = tmp("host");
        assert_eq!(host(&git_repo(&d, "git@gitlab.com:g/p.git")), Host::GitLab);
        assert_eq!(host(&git_repo(&tmp("host2"), "")), Host::GitHub, "no remote: GitHub, as before");
        assert_eq!(host(&d.join("not-a-repo")), Host::GitHub);
    }

    #[test]
    fn a_project_with_a_remote_on_github_stays_on_github_and_the_users_own_gitlab_host_counts() {
        let r = |list: &[(&str, &str)]| list.iter().map(|(n, u)| (n.to_string(), u.to_string())).collect::<Vec<_>>();
        let name = |list: &[(&str, &str)], users: Option<&str>| pick_gitlab(&r(list), users).map(|(n, _)| n.clone());
        // a GitLab mirror as origin, the pull requests on GitHub: gh's
        assert_eq!(name(&[("origin", "git@gitlab.com:g/p.git"), ("upstream", "https://github.com/o/r.git")], None), None);
        assert_eq!(name(&[("origin", "https://github.com/me/r"), ("gl", "https://gitlab.com/g/p")], None), None);
        assert_eq!(name(&[("origin", "ssh://git@ssh.github.com:443/o/r"), ("gl", "https://gitlab.com/g/p")], None), None);
        assert_eq!(name(&[("origin", "/srv/mirror.git"), ("gl", "https://gitlab.com/g/p")], None).as_deref(), Some("gl"));
        assert_eq!(name(&[("origin", "https://gitlab.example.com/g/p"), ("zz", "https://gitlab.com/a/b")], None).as_deref(), Some("origin"));
        // a self-managed GitLab without "gitlab" in its name: the host the user's own GITLAB_HOST names
        assert_eq!(name(&[("origin", "https://git.corp/g/p")], None), None);
        assert_eq!(name(&[("origin", "https://git.corp/g/p")], Some("https://git.corp")).as_deref(), Some("origin"));
        let d = tmp("two-remotes");
        let repo = git_repo(&d, "git@gitlab.com:g/p.git");
        assert!(Command::new("git").arg("-C").arg(&repo).args(["remote", "add", "upstream", "https://github.com/o/r.git"]).status().unwrap().success());
        assert_eq!(host(&repo), Host::GitHub);
        assert!(!super::super::reviews::gh(&repo, &["--version"], None).is_err_and(|e| e.contains("works on GitHub only")), "gh runs");
    }

    #[test]
    fn glab_is_sent_the_project_of_the_gitlab_remote_and_never_picks_one_itself() {
        for (url, want) in [("git@gitlab.com:g/p.git", Some("g%2Fp")), ("https://gitlab.com/g/sub/p.git/", Some("g%2Fsub%2Fp")),
                            ("ssh://git@gitlab.example.com:2222/g/p.git", Some("g%2Fp")), ("git@gitlab.com:/g/p", Some("g%2Fp")),
                            ("https://gitlab.com/p", None), ("https://gitlab.com/g/../p", None), ("https://gitlab.com/g/p%3Fx", None),
                            ("https://gitlab.com/g/-p", None), ("git@gitlab.com:g//p", None)] {
            assert_eq!(project_of_url(url).as_deref(), want, "{url}");
        }
        // origin elsewhere, the merge requests on the `gl` remote's project
        let d = tmp("glab-project");
        let repo = git_repo(&d, "/srv/mirror.git");
        assert!(Command::new("git").arg("-C").arg(&repo).args(["remote", "add", "gl", "https://gitlab.example.com/team/app.git"]).status().unwrap().success());
        let log = fake_glab(&repo, &[], &[]);
        mr_comment(&repo, 4, "hi").unwrap();
        assert_eq!(calls(&log)[0], ["api", "--hostname", "gitlab.example.com", "--method", "POST", "projects/team%2Fapp/merge_requests/4/notes", "--input", "-"]);
        let odd = git_repo(&tmp("glab-odd"), "https://gitlab.com/only-one-part");
        let log = fake_glab(&odd, &[], &[]);
        assert!(mr_view(&odd, 4).unwrap_err().contains("project"));
        assert!(calls(&log).is_empty(), "glab never ran");
    }

    #[test]
    fn only_a_real_401_reads_as_signed_out() {
        for e in ["glab: 401 Unauthorized", "HTTP 401: Unauthorized (https://gitlab.com/api/v4/user)", "none found. Run `glab auth login`"] {
            assert_eq!(glab_error(e, ""), NO_GLAB_LOGIN, "{e}");
        }
        for e in ["404 Not Found: no merge request !401", "pipeline 4012 failed", "the job is unauthorized to deploy"] {
            assert_eq!(glab_error(e, ""), e, "{e}");
        }
    }

    #[test]
    fn a_glab_that_does_not_answer_is_stopped_and_the_sign_in_is_asked_for_the_remotes_host() {
        let d = gl_repo("glab-slow");
        let log = fake_glab(&d, &[], &[]);
        assert!(signed_in(&d), "glab says it is signed in");
        assert_eq!(calls(&log)[0], ["auth", "status", "--hostname", "gitlab.com"]);
        fake_glab(&d, &[], &[("status", "not logged in")]);
        assert!(!signed_in(&d));
        fs::write(d.join("bin").join("glab"), "#!/bin/sh\nsleep 60\n").unwrap();
        let started = std::time::Instant::now();
        assert!(glab(&d, &["api", "user"], None).unwrap_err().contains("did not answer"));
        assert!(started.elapsed() < std::time::Duration::from_secs(45), "stopped at its deadline, its children too");
    }

    #[test]
    fn the_merge_request_lists_ask_glab_with_one_field_per_argument() {
        let d = gl_repo("mr-list");
        let one = r#"[{"iid":3,"title":"T","author":{"username":"bo"},"sha":"abc1234","web_url":"https://gitlab.com/g/p/-/merge_requests/3"}]"#;
        let log = fake_glab(&d, &[("merge_requests", one), ("user", r#"{"username":"me.1"}"#)], &[]);
        assert_eq!(mr_list(&d, "all", "").unwrap()[0]["number"], 3);
        mr_list(&d, "mine", "").unwrap();
        mr_list(&d, "review", "  -x; rm -rf / ").unwrap();
        let c = calls(&log);
        assert_eq!(c[0], ["api", "--hostname", "gitlab.com", "--method", "GET", "projects/g%2Fp/merge_requests", "-f", "state=opened", "-f", "per_page=50", "-f", "order_by=updated_at"]);
        assert_eq!(c[1].last().unwrap(), "scope=created_by_me");
        assert_eq!(c[2], ["api", "--hostname", "gitlab.com", "user"]);
        assert_eq!(&c[3][c[3].len() - 4..], ["-f", "reviewer_username=me.1", "-f", "search=-x; rm -rf /"], "the search is one value");
        assert!(mr_list(&d, "team", "").is_err() && mr_list(&d, "x", "").is_err() && mr_list(&d, "all", "a\nb").is_err());
        fake_glab(&d, &[("user", r#"{"username":"--evil"}"#)], &[]);
        assert!(mr_list(&d, "review", "").is_err(), "a user name glab gives is checked too");
    }

    const MR: &str = r#"{"iid":4,"title":"Fix","description":"Body","author":{"username":"ann"},"web_url":"https://gitlab.com/g/p/-/merge_requests/4",
        "state":"opened","draft":false,"source_branch":"fix","target_branch":"main","sha":"abc1234","detailed_merge_status":"mergeable",
        "has_conflicts":false,"changes_count":"3","head_pipeline":{"id":77,"status":"running"},"created_at":"2026-12-01T09:00:00Z",
        "merge_when_pipeline_succeeds":false,"labels":["bug"],"assignees":[{"username":"bo"}],"reviewers":[{"username":"cy"}]}"#;

    #[test]
    fn gitlab_view_checks_comment_and_merge_go_through_glab_with_checked_args() {
        let d = gl_repo("mr-acts");
        let notes = r#"[{"id":11,"body":"merged in","system":true,"author":{"username":"bot"},"created_at":"2026-12-01T09:30:00Z"},
                        {"id":12,"body":"Looks good","system":false,"author":{"username":"cy"},"created_at":"2026-12-01T10:00:00Z"}]"#;
        let jobs = r#"[{"name":"test","status":"failed","stage":"test","web_url":"https://gitlab.com/j/1","started_at":"a","finished_at":"b"},
                       {"name":"lint","status":"running","stage":"test","web_url":"https://gitlab.com/j/2","started_at":"a","finished_at":null},
                       {"name":"deploy","status":"manual","stage":"deploy","web_url":"https://gitlab.com/j/3"}]"#;
        let log = fake_glab(&d, &[("merge_requests/4/notes", notes), ("merge_requests/4", MR), ("pipelines/77/jobs", jobs),
                                  ("merge_requests/4/merge", r#"{"state":"merged"}"#)], &[]);
        let v = mr_view(&d, 4).unwrap();
        assert_eq!((v["number"].as_u64(), v["state"].as_str(), v["checks"].as_str(), v["mergeable"].as_str(), v["host"].as_str()),
                   (Some(4), Some("OPEN"), Some("pending"), Some("MERGEABLE"), Some("gitlab")));
        assert_eq!((v["body"].as_str(), v["files"].as_u64(), v["labels"].clone(), v["requested"].clone()), (Some("Body"), Some(3), json!(["bug"]), json!(["cy"])));
        assert_eq!(v["thread"], json!([{"author": "cy", "body": "Looks good", "time": "2026-12-01T10:00:00Z", "kind": "comment", "id": "12", "mine": false, "reactions": []}]),
                   "system notes are left out");
        let checks = mr_checks(&d, 4).unwrap();
        assert_eq!(checks.as_array().unwrap().iter().map(|c| c["bucket"].as_str().unwrap()).collect::<Vec<_>>(), ["fail", "pending", "skipping"]);
        assert_eq!((checks[0]["name"].as_str(), checks[0]["link"].as_str(), checks[0]["workflow"].as_str()), (Some("test"), Some("https://gitlab.com/j/1"), Some("test")));
        mr_comment(&d, 4, "a body; $(rm -rf /)").unwrap();
        assert_eq!(mr_merge(&d, 4, "squash").unwrap(), "Merged !4");
        let c = calls(&log);
        assert_eq!(c[0], ["api", "--hostname", "gitlab.com", "--method", "GET", "projects/g%2Fp/merge_requests/4"]);
        assert_eq!(c[1], ["api", "--hostname", "gitlab.com", "--method", "GET", "projects/g%2Fp/merge_requests/4/notes", "-f", "sort=asc", "-f", "order_by=created_at", "-f", "per_page=100", "-f", "page=1"]);
        assert_eq!(c[3], ["api", "--hostname", "gitlab.com", "--method", "GET", "projects/g%2Fp/pipelines/77/jobs", "-f", "per_page=100"]);
        assert_eq!(c[4], ["api", "--hostname", "gitlab.com", "--method", "POST", "projects/g%2Fp/merge_requests/4/notes", "--input", "-"]);
        assert_eq!(c[5], ["api", "--hostname", "gitlab.com", "--method", "PUT", "projects/g%2Fp/merge_requests/4/merge", "--input", "-"]);
        let stdin = fs::read_to_string(d.join("stdin.log")).unwrap();
        assert!(stdin.contains(r#"{"body":"a body; $(rm -rf /)"}"#) && stdin.contains(r#"{"squash":true}"#), "text and options on stdin: {stdin}");
        for bad in [mr_view(&d, 0).err(), mr_checks(&d, 0).err(), mr_comment(&d, 4, "  ").err(), mr_merge(&d, 4, "rebase").err(), mr_merge(&d, 0, "merge").err()] {
            assert!(bad.is_some());
        }
        assert_eq!(calls(&log).len(), 6, "nothing refused reached glab");
    }

    #[test]
    fn a_merge_request_without_a_pipeline_has_no_checks_and_a_bad_pipeline_id_is_refused() {
        let d = gl_repo("mr-nopipe");
        fake_glab(&d, &[("merge_requests/4", r#"{"iid":4,"head_pipeline":null}"#)], &[]);
        assert_eq!(mr_checks(&d, 4).unwrap(), json!([]));
        fake_glab(&d, &[("merge_requests/4", r#"{"iid":4,"head_pipeline":{"id":"77/../x"}}"#)], &[]);
        assert!(mr_checks(&d, 4).is_err());
    }

    #[test]
    fn a_github_only_action_on_a_gitlab_project_says_so() {
        let d = tmp("gh-only");
        let repo = git_repo(&d, "https://gitlab.com/g/p.git");
        let log = d.join("argv.log");
        fake_glab(&d, &[], &[]);
        let e = super::super::reviews::gh(&repo, &["pr", "view", "1"], None).unwrap_err();
        assert!(e.contains("GitLab") && e.contains("GitHub"), "{e}");
        assert!(!log.exists(), "neither gh nor glab ran");
    }
}
