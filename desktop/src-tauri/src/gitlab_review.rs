// A GitLab merge request reviewed like a GitHub pull request: its diff, commits and file lines (Files tab), its head
// and description (walkthrough, QA, Ask), approvals, line-comment threads (discussions), the merge status auto-fix
// reads, and its branch in a fix worktree. Each answer comes in the shape reviews.rs already gives for GitHub, so the
// page and the auto-fix loop stay the same. Every call goes through codehost's glab (`glab api` only, no prompts,
// the remote's own host, text on stdin).

use std::path::Path;

use serde_json::{json, Value};

use super::codehost::{bucket, get, get_pages, glab, send, user, PROJECT};
use super::reviews::{is_sha, pr_arg, LineComment};

/// Pages of `/diffs` read at most (100 files each): a bigger merge request shows its first files, said as truncated.
const DIFF_PAGES: u32 = 30;

/// The unified diff git would give, from GitLab's per-file diffs (`old_path`, `new_path`, `new_file`, `deleted_file`,
/// `renamed_file`, modes, `diff` = the hunks only).
pub(crate) fn diff_text(files: &[Value]) -> String {
    let mut out = String::new();
    for f in files {
        let (old, new) = (f["old_path"].as_str().unwrap_or(""), f["new_path"].as_str().unwrap_or(""));
        if old.is_empty() || new.is_empty() || old.contains('\n') || new.contains('\n') {
            continue;
        }
        let (born, gone) = (f["new_file"] == true, f["deleted_file"] == true);
        out.push_str(&format!("diff --git a/{old} b/{new}\n"));
        if born {
            out.push_str(&format!("new file mode {}\n", f["b_mode"].as_str().unwrap_or("100644")));
        } else if gone {
            out.push_str(&format!("deleted file mode {}\n", f["a_mode"].as_str().unwrap_or("100644")));
        }
        if f["renamed_file"] == true && old != new {
            out.push_str(&format!("rename from {old}\nrename to {new}\n"));
        }
        let body = f["diff"].as_str().unwrap_or("");
        if body.starts_with("@@") {
            out.push_str(&format!("--- {}\n+++ {}\n", if born { "/dev/null".into() } else { format!("a/{old}") },
                                  if gone { "/dev/null".into() } else { format!("b/{new}") }));
        }
        out.push_str(body);
        if !body.is_empty() && !body.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// The merge request's diff, page by page; true when there were more pages than read.
fn mr_diff_raw(dir: &Path, number: u64) -> Result<(String, bool), String> {
    let n = pr_arg(number)?;
    let mut files = vec![];
    for page in 1..=DIFF_PAGES {
        let got = get(dir, &format!("merge_requests/{n}/diffs"), &["per_page=100".into(), format!("page={page}")])?;
        let list = got.as_array().cloned().unwrap_or_default();
        let last = list.len() < 100;
        files.extend(list);
        if last {
            return Ok((diff_text(&files), false));
        }
    }
    Ok((diff_text(&files), true))
}

/// The diff text alone (walkthrough, QA and Ask read it whole, as `gh pr diff` gives it).
pub(crate) fn mr_diff(dir: &Path, number: u64) -> Result<String, String> {
    mr_diff_raw(dir, number).map(|(d, _)| d)
}

/// The Files tab's diff: {diff, truncated} as reviews.rs `cut` gives it.
pub(crate) fn mr_diff_cut(dir: &Path, number: u64) -> Result<Value, String> {
    let (text, more) = mr_diff_raw(dir, number)?;
    let mut v = super::reviews::cut(text);
    if more {
        v["truncated"] = json!(true);
    }
    Ok(v)
}

/// The changes from `from` (one of its commits) up to the merge request's head: the compare API.
pub(crate) fn mr_diff_since(dir: &Path, number: u64, from: &str) -> Result<Value, String> {
    if !is_sha(from) {
        return Err("bad commit id".into());
    }
    let (_, head) = mr_head(dir, number)?;
    let v = get(dir, "repository/compare", &[format!("from={from}"), format!("to={head}"), "straight=true".into()])?;
    Ok(super::reviews::cut(diff_text(v["diffs"].as_array().map(Vec::as_slice).unwrap_or(&[]))))
}

/// The merge request's commits, oldest first, for the Files tab's range picker. GitLab records no commit for an
/// approval, so there is no "since my last review" here.
pub(crate) fn mr_commits(dir: &Path, number: u64) -> Result<Value, String> {
    let n = pr_arg(number)?;
    let list = get(dir, &format!("merge_requests/{n}/commits"), &["per_page=100".into()])?;
    let mut commits: Vec<Value> = list.as_array().into_iter().flatten()
        .filter_map(|c| c["id"].as_str().filter(|o| is_sha(o)).map(|o| json!({ "sha": o, "subject": c["title"] }))).collect();
    commits.reverse();   // GitLab lists the newest first
    Ok(json!({ "commits": commits, "last_review": null }))
}

/// Lines of a file at a commit (the repository files API, raw).
pub(crate) fn file_lines(dir: &Path, sha: &str, path: &str, start: usize, end: usize) -> Result<Vec<String>, String> {
    if !is_sha(sha) {
        return Err("bad commit id".into());
    }
    // the whole path is one API path segment: `/` too is encoded, so no part of it can change the API path
    let enc: String = super::diffs::rel_path(path)?.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect();
    let text = glab(dir, &["api", "--method", "GET", &format!("{PROJECT}repository/files/{enc}/raw"), "-f", &format!("ref={sha}")], None)?;
    Ok(super::diffs::slice(&text, start, end))
}

/// The merge request's title, description and fork flag in the shape `gh pr view` gives them, and its head commit.
pub(crate) fn mr_head(dir: &Path, number: u64) -> Result<(Value, String), String> {
    let m = get(dir, &format!("merge_requests/{}", pr_arg(number)?), &[])?;
    let sha = m["sha"].as_str().filter(|s| is_sha(s)).ok_or("GitLab gave no head commit")?.to_string();
    // a fork: the source project is another one (or GitLab does not say)
    let cross = m["source_project_id"].is_null() || m["source_project_id"] != m["target_project_id"];
    Ok((json!({ "title": m["title"], "body": m["description"].as_str().unwrap_or(""), "headRefOid": sha, "isCrossRepository": cross }), sha))
}

/// The user glab is signed in as.
pub(crate) fn me(dir: &Path) -> Result<String, String> {
    let v: Value = serde_json::from_str(&glab(dir, &["api", "user"], None)?).map_err(|e| format!("glab gave an unexpected answer: {e}"))?;
    Some(user(&v)).filter(|u| !u.is_empty()).ok_or("glab did not say which GitLab user you are".into())
}

/// Who approved the merge request, and whether you did: {approved_by, approved, approvals_left}.
pub(crate) fn approvals(dir: &Path, number: u64) -> Result<Value, String> {
    let a = get(dir, &format!("merge_requests/{}/approvals", pr_arg(number)?), &[])?;
    let by: Vec<String> = a["approved_by"].as_array().into_iter().flatten().map(|x| user(&x["user"])).filter(|u| !u.is_empty()).collect();
    let mine = me(dir).map(|m| by.contains(&m)).unwrap_or(false);
    Ok(json!({ "approved_by": by, "approved": mine, "approvals_left": a["approvals_left"] }))
}

/// What the page shows beyond `codehost::mr_view`: your approval ({approved_by, approved, approvals_left}) and which
/// notes are yours (they can be edited or deleted). Left out when GitLab does not answer.
pub(crate) fn view_extras(dir: &Path, number: u64, v: &mut Value) {
    if let Ok(a) = approvals(dir, number) {
        v["approval"] = a;
    }
    if let Ok(me) = me(dir) {
        for c in v["thread"].as_array_mut().into_iter().flatten() {
            c["mine"] = json!(c["author"] == me.as_str());
        }
    }
}

/// A review: approve (at `sha`: GitLab refuses when the head moved), revoke your approval, or comment; a body is posted
/// as a note, line comments as diff discussions on the head the user reviewed. GitLab has no "request changes" review.
/// Null when all of it went. Line comments go one by one: {posted, error} when the first `posted` went and then
/// something was refused, so the page sends only the rest again.
pub(crate) fn review(dir: &Path, number: u64, event: &str, body: &str, comments: &[LineComment], sha: &str) -> Result<Value, String> {
    let mut posted = 0;
    match send_review(dir, number, event, body, comments, sha, &mut posted) {
        Err(e) if posted > 0 => Ok(json!({ "posted": posted, "error": e })),
        r => r.map(|()| Value::Null),
    }
}

fn send_review(dir: &Path, number: u64, event: &str, body: &str, comments: &[LineComment], sha: &str, posted: &mut usize) -> Result<(), String> {
    let n = pr_arg(number)?;
    if !matches!(event, "approve" | "unapprove" | "comment") {
        return Err(if event == "request_changes" { "GitLab has no request-changes review: comment instead".into() } else { "unknown review action".to_string() });
    }
    if event == "comment" && body.trim().is_empty() && comments.is_empty() {
        return Err("write what to change or say".into());
    }
    if !comments.is_empty() {
        if !is_sha(sha) {
            return Err("bad commit id".into());
        }
        if let Some(c) = comments.iter().find(|c| c.path.is_empty() || c.line == 0 || c.body.trim().is_empty() || !matches!(c.side.as_str(), "LEFT" | "RIGHT")) {
            return Err(format!("bad line comment on {:?}", c.path));
        }
        let m = get(dir, &format!("merge_requests/{n}"), &[])?;
        let refs = &m["diff_refs"];
        let (base, start, head) = (refs["base_sha"].as_str().unwrap_or(""), refs["start_sha"].as_str().unwrap_or(""), refs["head_sha"].as_str().unwrap_or(""));
        if !is_sha(base) || !is_sha(start) || !is_sha(head) {
            return Err("GitLab gave no diff refs for this merge request".into());
        }
        if head != sha {
            return Err(format!("head moved: the merge request has new commits ({}); your line comments were not posted", &head[..7.min(head.len())]));
        }
        let files = get_pages(dir, &format!("merge_requests/{n}/diffs"), &[], DIFF_PAGES)?;
        for c in comments {
            let old_path = files.iter().find(|f| f["new_path"] == c.path.as_str()).and_then(|f| f["old_path"].as_str()).unwrap_or(&c.path);
            let mut pos = json!({ "position_type": "text", "base_sha": base, "start_sha": start, "head_sha": head, "new_path": c.path, "old_path": old_path });
            pos[if c.side == "LEFT" { "old_line" } else { "new_line" }] = json!(c.line);
            if let (true, Some(old)) = (c.side == "RIGHT", c.old_line) {
                pos["old_line"] = json!(old);   // an unchanged line: GitLab refuses it without both lines
            }
            send(dir, "POST", &format!("merge_requests/{n}/discussions"), &json!({ "body": c.body, "position": pos }))
                .map_err(|e| format!("The comment on {}:{} was not posted: {e}", c.path, c.line))?;
            *posted += 1;
        }
    }
    match event {
        "approve" => {
            if !is_sha(sha) {
                return Err("bad commit id".into());
            }
            send(dir, "POST", &format!("merge_requests/{n}/approve"), &json!({ "sha": sha }))?;
        }
        "unapprove" => { send(dir, "POST", &format!("merge_requests/{n}/unapprove"), &json!({}))?; }
        _ => {}
    }
    if !body.trim().is_empty() {
        send(dir, "POST", &format!("merge_requests/{n}/notes"), &json!({ "body": body }))?;
    }
    Ok(())
}

fn is_discussion(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_note(id: &str) -> bool {
    (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

/// The line-comment threads (diff discussions) in the shape reviews.rs `threads` gives: {viewer, threads: [{id, resolved,
/// outdated, path, line, comments}], reactions: {}}. GitLab award emoji are not read.
pub(crate) fn threads(dir: &Path, number: u64) -> Result<Value, String> {
    let n = pr_arg(number)?;
    let me = me(dir).unwrap_or_default();
    let head = get(dir, &format!("merge_requests/{n}"), &[])?["sha"].as_str().unwrap_or("").to_string();
    // plain notes are discussions too: a busy merge request has many pages
    let list = get_pages(dir, &format!("merge_requests/{n}/discussions"), &[], DIFF_PAGES)?;
    let mut out = vec![];
    for d in &list {
        let notes: Vec<&Value> = d["notes"].as_array().into_iter().flatten().filter(|x| x["system"] != true).collect();
        let Some(first) = notes.first() else { continue };
        let pos = &first["position"];
        let Some(path) = pos["new_path"].as_str().or(pos["old_path"].as_str()) else { continue };   // a plain note: in the conversation
        let Some(id) = d["id"].as_str().filter(|i| is_discussion(i)) else { continue };
        let comments: Vec<Value> = notes.iter().map(|c| json!({ "id": c["id"].as_u64().map(|i| i.to_string()), "author": user(&c["author"]),
            "bot": c["author"]["bot"] == true, "body": c["body"], "time": c["created_at"], "mine": !me.is_empty() && user(&c["author"]) == me, "reactions": [] })).collect();
        out.push(json!({ "id": id, "resolved": notes.iter().any(|c| c["resolvable"] == true) && notes.iter().filter(|c| c["resolvable"] == true).all(|c| c["resolved"] == true),
                         "outdated": !head.is_empty() && pos["head_sha"].as_str().is_some_and(|h| h != head),
                         "path": path, "line": pos["new_line"].as_u64().or(pos["old_line"].as_u64()), "comments": comments }));
    }
    Ok(json!({ "viewer": me, "threads": out, "reactions": {} }))
}

/// Reply to a thread, resolve or reopen it, or edit or delete your own note. The ids are checked for their shape, and
/// every API path names this merge request, so a thread or note of another one is not found. Bodies go on stdin.
pub(crate) fn comment_act(dir: &Path, number: u64, action: &str, id: &str, body: &str) -> Result<(), String> {
    let n = pr_arg(number)?;
    if matches!(action, "reply" | "edit" | "comment") && body.trim().is_empty() {
        return Err("write something first".into());
    }
    match action {
        "comment" => super::codehost::mr_comment(dir, number, body),
        "reply" | "resolve" | "unresolve" if is_discussion(id) => match action {
            "reply" => send(dir, "POST", &format!("merge_requests/{n}/discussions/{id}/notes"), &json!({ "body": body })).map(|_| ()),
            _ => send(dir, "PUT", &format!("merge_requests/{n}/discussions/{id}"), &json!({ "resolved": action == "resolve" })).map(|_| ()),
        },
        "edit" | "delete" if is_note(id) => {
            let note = get(dir, &format!("merge_requests/{n}/notes/{id}"), &[])?;
            if user(&note["author"]) != me(dir)? {
                return Err("you can only edit or delete your own comments".into());
            }
            if action == "edit" {
                send(dir, "PUT", &format!("merge_requests/{n}/notes/{id}"), &json!({ "body": body })).map(|_| ())
            } else {
                glab(dir, &["api", "--method", "DELETE", &format!("{PROJECT}merge_requests/{n}/notes/{id}")], None).map(|_| ())
            }
        }
        "react" | "unreact" => Err("reactions on GitLab are not supported here".into()),
        _ => Err("bad comment id".into()),
    }
}

/// GitHub's merge state words, from GitLab's detailed merge status.
fn merge_state(m: &Value) -> &'static str {
    if m["has_conflicts"] == true {
        return "DIRTY";
    }
    match m["detailed_merge_status"].as_str().unwrap_or("") {
        "mergeable" => "CLEAN",
        "need_rebase" => "BEHIND",
        "conflict" => "DIRTY",
        "draft_status" => "DRAFT",
        "ci_still_running" | "ci_must_pass" | "not_approved" | "requested_changes" | "discussions_not_resolved" | "blocked_status"
        | "jira_association_missing" | "external_status_checks" | "not_open" => "BLOCKED",
        _ => "UNKNOWN",
    }
}

/// The merge request as `gh pr view --json <STATUS_FIELDS>` gives a PR (what `status_of` and auto-fix read), and its
/// required checks: the head pipeline's jobs that may not fail. Notes by others are the comments (reviews: none).
pub(crate) fn status_view(dir: &Path, number: u64) -> Result<(Value, Vec<String>), String> {
    let n = pr_arg(number)?;
    let m = get(dir, &format!("merge_requests/{n}"), &[])?;
    let me = me(dir).unwrap_or_default();
    let jobs = match m["head_pipeline"]["id"].as_u64().filter(|i| *i > 0) {
        Some(id) => get(dir, &format!("pipelines/{id}/jobs"), &["per_page=100".into()])?,
        None => json!([]),
    };
    let rollup: Vec<Value> = jobs.as_array().into_iter().flatten().map(|j| {
        let state = match bucket(j["status"].as_str().unwrap_or("")) { "fail" | "cancel" => "FAILURE", "pending" => "PENDING", _ => "SUCCESS" };
        json!({ "name": j["name"], "state": state, "targetUrl": j["web_url"] })
    }).collect();
    let required: Vec<String> = jobs.as_array().into_iter().flatten().filter(|j| j["allow_failure"] != true)
        .filter_map(|j| j["name"].as_str().map(String::from)).collect();
    let notes = get_pages(dir, &format!("merge_requests/{n}/notes"), &["sort=asc".into()], super::codehost::NOTE_PAGES)?;
    let comments: Vec<Value> = notes.iter().filter(|c| c["system"] != true && c["position"].is_null())
        .map(|c| json!({ "id": c["id"].as_u64().map(|i| format!("note-{i}")), "author": { "login": user(&c["author"]) }, "body": c["body"],
                         "viewerDidAuthor": !me.is_empty() && user(&c["author"]) == me })).collect();
    let state = match m["state"].as_str() { Some("opened") => "OPEN", Some("merged") => "MERGED", _ => "CLOSED" };
    let mergeable = if m["has_conflicts"] == true { "CONFLICTING" }
        else if matches!(m["detailed_merge_status"].as_str(), Some("checking" | "unchecked" | "preparing")) { "UNKNOWN" } else { "MERGEABLE" };
    let review = match m["detailed_merge_status"].as_str() { Some("requested_changes") => "CHANGES_REQUESTED", Some("not_approved") => "REVIEW_REQUIRED", _ => "" };
    Ok((json!({ "number": m["iid"], "title": m["title"], "state": state, "isDraft": m["draft"].as_bool().unwrap_or(false),
                "headRefName": m["source_branch"], "baseRefName": m["target_branch"], "headRefOid": m["sha"], "mergeable": mergeable,
                "mergeStateStatus": merge_state(&m), "reviewDecision": review, "statusCheckRollup": rollup, "reviews": [], "comments": comments,
                "host": "gitlab" }), required))
}

/// Put the fix worktree `wt` on the merge request's branch: its head fetched from the GitLab remote, as branch
/// `mr-<n>`. A branch of this project gets that branch as upstream, so a confirmed push goes to the merge request; a
/// fork's branch gets none (pushing to someone else's fork is left to the user).
pub(crate) fn fix_checkout(dir: &Path, wt: &Path, number: u64) -> Result<(), String> {
    let n = pr_arg(number)?;
    let m = get(dir, &format!("merge_requests/{n}"), &[])?;
    let (remote, _) = super::codehost::gitlab_remote(dir).ok_or("this project has no GitLab remote")?;
    let sha = m["sha"].as_str().filter(|s| is_sha(s)).ok_or("GitLab gave no head commit")?;
    super::git(wt, &["fetch", "--no-tags", &remote, &format!("refs/merge-requests/{n}/head")])?;
    let got = super::git(wt, &["rev-parse", "FETCH_HEAD"])?;
    if got.trim() != sha {
        return Err("the fetched branch is not the merge request's head: try again".into());
    }
    let branch = format!("mr-{n}");
    if let Ok(mine) = super::git(wt, &["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}")]) {
        // -B would reset it: a fix commit whose push failed would be lost
        if super::git(wt, &["merge-base", "--is-ancestor", mine.trim(), sha]).is_err() {
            return Err(format!("{branch} has commits that are not in the merge request yet: push them first"));
        }
    }
    super::git(wt, &["checkout", "-q", "-B", &branch, sha])?;
    let source = m["source_branch"].as_str().unwrap_or("");
    let same = !m["source_project_id"].is_null() && m["source_project_id"] == m["target_project_id"];
    if same && super::valid_ref(source) && !source.starts_with('-') {
        super::git(wt, &["config", &format!("branch.{branch}.remote"), &remote])?;
        super::git(wt, &["config", &format!("branch.{branch}.merge"), &format!("refs/heads/{source}")])?;
    } else {
        let _ = super::git(wt, &["config", "--unset", &format!("branch.{branch}.remote")]);
        let _ = super::git(wt, &["config", "--unset", &format!("branch.{branch}.merge")]);
    }
    Ok(())
}

/// Auto-merge on or off, draft or ready, close or reopen: one GitLab call each (a draft is a "Draft: " title, as
/// GitLab marks one); the page asks first.
pub(crate) fn set_state(dir: &Path, number: u64, action: &str, method: &str) -> Result<String, String> {
    let n = pr_arg(number)?;
    if !matches!(method, "merge" | "squash" | "rebase") {
        return Err("unknown merge method".into());
    }
    let path = format!("merge_requests/{n}");
    let draft_title = |on: bool| -> Result<Value, String> {
        let title = get(dir, &path, &[])?["title"].as_str().unwrap_or("").to_string();
        let bare = ["Draft:", "[Draft]", "(Draft)", "Draft -", "WIP:", "[WIP]"].iter()
            .find_map(|p| title.get(..p.len()).filter(|h| h.eq_ignore_ascii_case(p)).map(|_| title[p.len()..].trim_start().to_string()))
            .unwrap_or(title);
        Ok(json!({ "title": if on { format!("Draft: {bare}") } else { bare } }))
    };
    let done = match action {
        "auto_on" => {
            // `auto_merge` from GitLab 17.11, `merge_when_pipeline_succeeds` before: each ignores the other
            send(dir, "PUT", &format!("{path}/merge"), &json!({ "auto_merge": true, "merge_when_pipeline_succeeds": true, "squash": method == "squash" }))?;
            format!("!{n} merges when its pipeline and approvals allow it")
        }
        "auto_off" => { send(dir, "POST", &format!("{path}/cancel_merge_when_pipeline_succeeds"), &json!({}))?; format!("Auto-merge is off for !{n}") }
        "ready" => { send(dir, "PUT", &path, &draft_title(false)?)?; format!("!{n} is ready for review") }
        "draft" => { send(dir, "PUT", &path, &draft_title(true)?)?; format!("!{n} is a draft again") }
        "close" => { send(dir, "PUT", &path, &json!({ "state_event": "close" }))?; format!("Closed !{n}") }
        "reopen" => { send(dir, "PUT", &path, &json!({ "state_event": "reopen" }))?; format!("Reopened !{n}") }
        _ => return Err("unknown merge request action".into()),
    };
    Ok(done)
}

/// The number of a pasted merge request link (`https://<host>/<group>/<project>/-/merge_requests/<n>`), if it is on
/// this project's GitLab remote: same host, same project.
pub(crate) fn mr_from_url(dir: &Path, text: &str) -> Result<u64, String> {
    let (_, remote) = super::codehost::gitlab_remote(dir).ok_or("this project has no GitLab remote")?;
    let wrong = || "paste a link to a merge request of this project (https://<host>/<group>/<project>/-/merge_requests/12)".to_string();
    let u = url::Url::parse(text.trim()).map_err(|_| wrong())?;
    if u.scheme() != "https" || !u.username().is_empty() || u.port().is_some() {
        return Err(wrong());
    }
    let seg: Vec<&str> = u.path_segments().ok_or_else(wrong)?.collect();
    let dash = seg.iter().position(|s| *s == "-").ok_or_else(wrong)?;
    let n: u64 = match &seg[dash + 1..] {
        ["merge_requests", n, ..] => n.parse().map_err(|_| wrong())?,
        _ => return Err(wrong()),
    };
    pr_arg(n)?;
    let here = super::codehost::project_of_url(&remote).unwrap_or_default().replace("%2F", "/");
    let host = super::codehost::host_of_url(&remote).unwrap_or_default();
    let theirs = seg[..dash].join("/");
    if !u.host_str().is_some_and(|h| h.eq_ignore_ascii_case(&host)) || !theirs.eq_ignore_ascii_case(&here) {
        return Err(format!("that merge request is in {}/{theirs}, not in this project ({host}/{here})", u.host_str().unwrap_or("")));
    }
    Ok(n)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use super::super::codehost::tests::{calls, fake_glab, gl_repo};

    #[test]
    fn state_changes_and_pasted_links_go_to_this_projects_gitlab() {
        let r = gl_repo("mr-state");
        let log = fake_glab(&r, &[("merge_requests/12", r#"{"iid":12,"title":"Draft: Add x"}"#)], &[]);
        assert_eq!(set_state(&r, 12, "ready", "squash").unwrap(), "!12 is ready for review");
        set_state(&r, 12, "auto_on", "squash").unwrap();
        set_state(&r, 12, "close", "merge").unwrap();
        assert!(set_state(&r, 12, "explode", "merge").is_err() && set_state(&r, 12, "close", "x").is_err());
        let stdin = std::fs::read_to_string(r.join("stdin.log")).unwrap();
        assert!(stdin.contains(r#"{"title":"Add x"}"#) && stdin.contains(r#""auto_merge":true"#) && stdin.contains(r#""squash":true"#) && stdin.contains(r#"{"state_event":"close"}"#), "{stdin}");
        let puts: Vec<String> = calls(&log).iter().filter(|a| a.contains(&"PUT".to_string())).filter_map(|a| a.iter().find(|x| x.starts_with("projects/")).cloned()).collect();
        assert_eq!(puts, ["projects/g%2Fp/merge_requests/12", "projects/g%2Fp/merge_requests/12/merge", "projects/g%2Fp/merge_requests/12"]);
        assert_eq!(mr_from_url(&r, "https://gitlab.com/g/p/-/merge_requests/7").unwrap(), 7);
        assert_eq!(mr_from_url(&r, " https://GitLab.com/G/P/-/merge_requests/8/diffs ").unwrap(), 8);
        for bad in ["https://gitlab.com/g/other/-/merge_requests/7", "https://evil.example/g/p/-/merge_requests/7", "http://gitlab.com/g/p/-/merge_requests/7",
                    "https://gitlab.com/g/p/-/issues/7", "https://gitlab.com/g/p/-/merge_requests/x", "https://u@gitlab.com/g/p/-/merge_requests/7"] {
            assert!(mr_from_url(&r, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn gitlab_file_diffs_become_one_unified_diff_the_page_parses() {
        let files = [
            json!({"old_path": "a.txt", "new_path": "a.txt", "diff": "@@ -1 +1 @@\n-a\n+b\n"}),
            json!({"old_path": "n.txt", "new_path": "n.txt", "new_file": true, "b_mode": "100755", "diff": "@@ -0,0 +1 @@\n+x"}),
            json!({"old_path": "g.txt", "new_path": "g.txt", "deleted_file": true, "a_mode": "100644", "diff": "@@ -1 +0,0 @@\n-y\n"}),
            json!({"old_path": "old.md", "new_path": "new.md", "renamed_file": true, "diff": ""}),
            json!({"old_path": "bad\nname", "new_path": "x", "diff": ""}),
        ];
        assert_eq!(diff_text(&files), "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n\
            diff --git a/n.txt b/n.txt\nnew file mode 100755\n--- /dev/null\n+++ b/n.txt\n@@ -0,0 +1 @@\n+x\n\
            diff --git a/g.txt b/g.txt\ndeleted file mode 100644\n--- a/g.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-y\n\
            diff --git a/old.md b/new.md\nrename from old.md\nrename to new.md\n");
    }

    #[test]
    fn the_files_tab_walkthrough_and_qa_read_a_merge_requests_diff_head_commits_and_lines_through_glab() {
        let r = gl_repo("mr-files");
        let sha = "a".repeat(40);
        let log = fake_glab(&r, &[
            ("merge_requests/12/diffs", r#"[{"old_path":"a.txt","new_path":"a.txt","diff":"@@ -1 +1 @@\n-a\n+b\n"}]"#),
            ("merge_requests/12/commits", &format!(r#"[{{"id":"{}","title":"second"}},{{"id":"{}","title":"first"}}]"#, "b".repeat(40), "c".repeat(40))),
            ("merge_requests/12", &format!(r#"{{"iid":12,"title":"T","description":"D","sha":"{sha}","source_project_id":1,"target_project_id":1}}"#)),
            ("repository/compare", r#"{"diffs":[{"old_path":"z.txt","new_path":"z.txt","diff":"@@ -1 +1 @@\n-1\n+2\n"}]}"#),
            ("repository/files/src%2Fmain.rs/raw", "one\ntwo\nthree\n"),
        ], &[]);
        let d = mr_diff_cut(&r, 12).unwrap();
        assert_eq!((d["diff"].as_str().unwrap(), d["truncated"].as_bool()), ("diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n", Some(false)));
        let c = mr_commits(&r, 12).unwrap();
        assert_eq!(c["commits"][0]["subject"], "first", "oldest first");
        assert!(c["last_review"].is_null());
        let (pr, head) = mr_head(&r, 12).unwrap();
        assert_eq!((pr["title"].as_str(), pr["body"].as_str(), pr["isCrossRepository"].as_bool(), head.as_str()), (Some("T"), Some("D"), Some(false), sha.as_str()));
        assert!(mr_diff_since(&r, 12, &"c".repeat(40)).unwrap()["diff"].as_str().unwrap().contains("z.txt"));
        assert_eq!(file_lines(&r, &sha, "src/main.rs", 2, 3).unwrap(), ["two", "three"]);
        let all = calls(&log);
        assert!(all.iter().any(|a| a.iter().any(|x| x.ends_with("/repository/compare")) && a.contains(&format!("to={sha}"))), "compared up to the head");
        assert!(all.iter().any(|a| a.iter().any(|x| x == "projects/g%2Fp/repository/files/src%2Fmain.rs/raw") && a.contains(&format!("ref={sha}"))));
        assert!(file_lines(&r, "nope", "a", 1, 2).is_err() && file_lines(&r, &sha, "../x", 1, 2).is_err() && mr_diff_since(&r, 12, "HEAD").is_err());
    }

    #[test]
    fn approve_revoke_and_line_comments_go_to_gitlab_and_request_changes_is_refused() {
        let r = gl_repo("mr-review");
        let sha = "a".repeat(40);
        let refs = format!(r#"{{"iid":12,"sha":"{sha}","diff_refs":{{"base_sha":"{b}","start_sha":"{b}","head_sha":"{sha}"}}}}"#, b = "b".repeat(40));
        let log = fake_glab(&r, &[("merge_requests/12", &refs)], &[]);
        let line = |side: &str| LineComment { path: "src/a.rs".into(), line: 3, side: side.into(), body: "rename this".into(), old_line: None };
        review(&r, 12, "approve", "", &[], &sha).unwrap();
        review(&r, 12, "unapprove", "", &[], "").unwrap();
        review(&r, 12, "comment", "overall fine", &[line("RIGHT"), line("LEFT")], &sha).unwrap();
        assert!(review(&r, 12, "request_changes", "x", &[], &sha).unwrap_err().contains("no request-changes"));
        assert!(review(&r, 12, "comment", "", &[], &sha).is_err());
        assert!(review(&r, 12, "comment", "x", &[line("RIGHT")], &"c".repeat(40)).unwrap_err().starts_with("head moved"));
        let all = calls(&log);
        let posts: Vec<&String> = all.iter().filter(|a| a.contains(&"POST".to_string())).filter_map(|a| a.iter().find(|x| x.starts_with("projects/"))).collect();
        assert_eq!(posts, ["projects/g%2Fp/merge_requests/12/approve", "projects/g%2Fp/merge_requests/12/unapprove", "projects/g%2Fp/merge_requests/12/discussions",
                           "projects/g%2Fp/merge_requests/12/discussions", "projects/g%2Fp/merge_requests/12/notes"]);
        let stdin = std::fs::read_to_string(r.join("stdin.log")).unwrap();
        assert!(stdin.contains(&format!(r#"{{"sha":"{sha}"}}"#)), "approved at the head the user saw: {stdin}");
        assert!(stdin.contains(r#""new_line":3"#) && stdin.contains(r#""old_line":3"#) && stdin.contains(&format!(r#""head_sha":"{sha}""#)), "{stdin}");
        assert!(stdin.contains(r#"{"body":"overall fine"}"#));
        let unchanged = LineComment { path: "src/a.rs".into(), line: 9, side: "RIGHT".into(), body: "context".into(), old_line: Some(7) };
        review(&r, 12, "comment", "", &[unchanged], &sha).unwrap();
        let stdin = std::fs::read_to_string(r.join("stdin.log")).unwrap();
        assert!(stdin.contains(r#""new_line":9,"new_path":"src/a.rs","old_line":7"#), "an unchanged line names both lines: {stdin}");
    }

    #[test]
    fn a_comment_in_a_renamed_file_names_the_files_old_path() {
        let r = gl_repo("mr-renamed");
        let sha = "a".repeat(40);
        fake_glab(&r, &[("merge_requests/12/diffs", r#"[{"old_path":"src/old.rs","new_path":"src/new.rs","renamed_file":true,"diff":"@@ -3 +3 @@\n-a\n+b\n"}]"#),
            ("merge_requests/12", &format!(r#"{{"iid":12,"sha":"{sha}","diff_refs":{{"base_sha":"{b}","start_sha":"{b}","head_sha":"{sha}"}}}}"#, b = "b".repeat(40)))], &[]);
        let line = |path: &str| LineComment { path: path.into(), line: 3, side: "LEFT".into(), body: "x".into(), old_line: None };
        review(&r, 12, "comment", "", &[line("src/new.rs"), line("src/other.rs")], &sha).unwrap();
        let stdin = std::fs::read_to_string(r.join("stdin.log")).unwrap();
        assert!(stdin.contains(r#""new_path":"src/new.rs","old_line":3,"old_path":"src/old.rs""#), "{stdin}");
        assert!(stdin.contains(r#""new_path":"src/other.rs","old_line":3,"old_path":"src/other.rs""#), "a file that kept its name: {stdin}");
    }

    #[test]
    fn a_refused_line_comment_says_which_ones_were_posted_before_it() {
        let r = gl_repo("mr-partial");
        let sha = "a".repeat(40);
        let refs = format!(r#"{{"iid":12,"sha":"{sha}","diff_refs":{{"base_sha":"{b}","start_sha":"{b}","head_sha":"{sha}"}}}}"#, b = "b".repeat(40));
        let log = fake_glab(&r, &[("merge_requests/12", &refs)], &[]);
        // glab takes the first line comment and refuses the ones after it
        let bin = r.join("bin/glab");
        let script = std::fs::read_to_string(&bin).unwrap().replace("case \"$args\" in\n", &format!(
            "case \"$args\" in\n  *'/discussions '*) if [ -e '{0}' ]; then echo 'line_code is not valid' >&2; exit 1; fi; touch '{0}' ;;\n", r.join("one").display()));
        std::fs::write(&bin, script).unwrap();
        let line = |n: u64| LineComment { path: "src/a.rs".into(), line: n, side: "RIGHT".into(), body: "x".into(), old_line: None };
        let got = review(&r, 12, "approve", "all good", &[line(3), line(4), line(5)], &sha).unwrap();
        assert_eq!(got["posted"], 1, "{got}");
        let why = got["error"].as_str().unwrap();
        assert!(why.contains("src/a.rs:4") && why.contains("line_code is not valid"), "{why}");
        let all = calls(&log);
        assert!(!all.iter().flatten().any(|x| x.ends_with("/approve") || x.ends_with("/notes")), "no approval and no text after a refused comment");
        assert!(review(&r, 12, "comment", "", &[line(4)], &sha).unwrap_err().contains("src/a.rs:4"), "nothing was posted: an error");
    }

    #[test]
    fn diff_discussions_become_threads_and_replies_resolves_and_edits_are_checked() {
        let r = gl_repo("mr-threads");
        let sha = "a".repeat(40);
        let disc = format!(r#"[{{"id":"{d}","notes":[{{"id":5,"body":"why?","author":{{"username":"ann"}},"created_at":"t","resolvable":true,"resolved":false,
            "position":{{"new_path":"a.rs","new_line":4,"head_sha":"{sha}"}}}},{{"id":6,"body":"because","author":{{"username":"me"}},"resolvable":true,"resolved":false}}]}},
            {{"id":"{e}","individual_note":true,"notes":[{{"id":7,"body":"plain","author":{{"username":"ann"}}}}]}}]"#, d = "d".repeat(40), e = "e".repeat(40));
        let log = fake_glab(&r, &[("merge_requests/12/discussions", &disc), ("merge_requests/12/notes/6", r#"{"id":6,"author":{"username":"me"}}"#),
                                  ("merge_requests/12/notes/5", r#"{"id":5,"author":{"username":"ann"}}"#), ("merge_requests/12", &format!(r#"{{"iid":12,"sha":"{sha}"}}"#)),
                                  ("user", r#"{"username":"me"}"#)], &[]);
        let t = threads(&r, 12).unwrap();
        assert_eq!(t["viewer"], "me");
        {   // a full first page of plain notes: the line thread on page 2 is read too
            let plain: Vec<String> = (0..100).map(|i| format!(r#"{{"id":"{:040x}","individual_note":true,"notes":[{{"id":{i},"body":"p"}}]}}"#, i + 1)).collect();
            fake_glab(&r, &[("merge_requests/12/discussions -f per_page=100 -f page=1", &format!("[{}]", plain.join(","))),
                            ("merge_requests/12/discussions -f per_page=100 -f page=2", &disc), ("merge_requests/12", &format!(r#"{{"iid":12,"sha":"{sha}"}}"#)),
                            ("user", r#"{"username":"me"}"#)], &[]);
            assert_eq!(threads(&r, 12).unwrap()["threads"].as_array().unwrap().len(), 1, "the thread on the second page");
            fake_glab(&r, &[("merge_requests/12/discussions", &disc), ("merge_requests/12/notes/6", r#"{"id":6,"author":{"username":"me"}}"#),
                            ("merge_requests/12/notes/5", r#"{"id":5,"author":{"username":"ann"}}"#), ("merge_requests/12", &format!(r#"{{"iid":12,"sha":"{sha}"}}"#)),
                            ("user", r#"{"username":"me"}"#)], &[]);
        }
        assert_eq!(t["threads"].as_array().unwrap().len(), 1, "a plain note stays in the conversation");
        let th = &t["threads"][0];
        assert_eq!((th["path"].as_str(), th["line"].as_u64(), th["resolved"].as_bool(), th["outdated"].as_bool()), (Some("a.rs"), Some(4), Some(false), Some(false)));
        assert_eq!((th["comments"][0]["mine"].as_bool(), th["comments"][1]["mine"].as_bool(), th["comments"][1]["id"].as_str()), (Some(false), Some(true), Some("6")));
        let d = "d".repeat(40);
        comment_act(&r, 12, "reply", &d, "ok").unwrap();
        comment_act(&r, 12, "resolve", &d, "").unwrap();
        comment_act(&r, 12, "edit", "6", "better").unwrap();
        comment_act(&r, 12, "delete", "6", "").unwrap();
        assert!(comment_act(&r, 12, "edit", "5", "x").unwrap_err().contains("your own"));
        for (action, id) in [("reply", "../x"), ("resolve", "6"), ("edit", d.as_str()), ("delete", "6/../7"), ("react", "6")] {
            assert!(comment_act(&r, 12, action, id, "x").is_err(), "{action} {id}");
        }
        let all = calls(&log);
        let done: Vec<(String, String)> = all.iter().filter_map(|a| {
            let m = a.iter().position(|x| x == "--method").map(|i| a[i + 1].clone())?;
            (m != "GET").then(|| (m, a.iter().find(|x| x.starts_with("projects/")).cloned().unwrap_or_default()))
        }).collect();
        assert_eq!(done, [("POST".into(), format!("projects/g%2Fp/merge_requests/12/discussions/{d}/notes")), ("PUT".into(), format!("projects/g%2Fp/merge_requests/12/discussions/{d}")),
                          ("PUT".into(), "projects/g%2Fp/merge_requests/12/notes/6".into()), ("DELETE".into(), "projects/g%2Fp/merge_requests/12/notes/6".into())]);
        assert!(std::fs::read_to_string(r.join("stdin.log")).unwrap().contains(r#"{"resolved":true}"#));
    }

    #[test]
    fn a_merge_requests_status_reads_like_a_pull_requests_for_auto_fix() {
        let r = gl_repo("mr-status");
        let sha = "a".repeat(40);
        fake_glab(&r, &[
            ("merge_requests/12/notes", r#"[{"id":9,"body":"please fix the typo","author":{"username":"ann"}},{"id":10,"body":"pushed","system":true,"author":{"username":"me"}},
                {"id":11,"body":"line note","position":{"new_path":"a"},"author":{"username":"ann"}}]"#),
            ("merge_requests/12", &format!(r#"{{"iid":12,"title":"T","state":"opened","sha":"{sha}","source_branch":"fix","target_branch":"main","has_conflicts":false,
                "detailed_merge_status":"ci_must_pass","head_pipeline":{{"id":4,"status":"failed"}}}}"#)),
            ("pipelines/4/jobs", r#"[{"name":"test","status":"failed","allow_failure":false},{"name":"lint","status":"failed","allow_failure":true},{"name":"build","status":"success"}]"#),
            ("user", r#"{"username":"me"}"#),
        ], &[]);
        let (view, required) = status_view(&r, 12).unwrap();
        assert_eq!(required, ["test", "build"]);
        let s = super::super::reviews::status_of(&view, &required);
        let failing: Vec<(&str, bool)> = s["failing"].as_array().unwrap().iter().map(|f| (f["name"].as_str().unwrap(), f["required"] == true)).collect();
        assert_eq!(failing, [("test", true), ("lint", false)]);
        assert_eq!((s["open"].as_bool(), s["state"].as_str(), s["head"].as_str()), (Some(true), Some("BLOCKED"), Some("fix")));
        let comments = view["comments"].as_array().unwrap();
        assert_eq!(comments.len(), 1, "system notes and line notes left out: {comments:?}");
        assert_eq!((comments[0]["id"].as_str(), comments[0]["author"]["login"].as_str()), (Some("note-9"), Some("ann")));
        // a first page full of system notes: the comment on page 2 is read too
        let system: Vec<String> = (0..100).map(|i| format!(r#"{{"id":{},"body":"pushed","system":true,"author":{{"username":"me"}}}}"#, 100 + i)).collect();
        fake_glab(&r, &[
            ("merge_requests/12/notes -f sort=asc -f per_page=100 -f page=1", &format!("[{}]", system.join(","))),
            ("merge_requests/12/notes -f sort=asc -f per_page=100 -f page=2", r#"[{"id":300,"body":"newest","author":{"username":"ann"}}]"#),
            ("merge_requests/12", &format!(r#"{{"iid":12,"state":"opened","sha":"{sha}"}}"#)), ("user", r#"{"username":"me"}"#),
        ], &[]);
        let (view, _) = status_view(&r, 12).unwrap();
        assert_eq!(view["comments"][0]["id"], "note-300", "{view}");
    }

    #[test]
    fn the_fix_worktree_checks_out_the_merge_requests_head_and_tracks_its_branch_only_in_this_project() {
        crate::FILE_REMOTES.with(|f| f.set(true));   // a local bare repo stands in for the remote
        let d = super::super::codehost::tests::tmp("mr-fix");
        let git = |dir: &Path, args: &[&str]| {
            let o = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
            assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        // the "GitLab" side: a bare repo with the merge request's head ref
        let up = d.join("up.git");
        std::fs::create_dir_all(&up).unwrap();
        git(&up, &["init", "-q", "--bare"]);
        let src = d.join("src");
        std::fs::create_dir_all(&src).unwrap();
        git(&src, &["init", "-q", "-b", "main"]);
        for (k, v) in [("user.email", "a@b"), ("user.name", "a"), ("commit.gpgsign", "false")] { git(&src, &["config", k, v]); }
        std::fs::write(src.join("f"), "1").unwrap();
        git(&src, &["add", "."]);
        git(&src, &["commit", "-qm", "one"]);
        git(&src, &["push", "-q", up.to_str().unwrap(), "HEAD:refs/heads/main", "HEAD:refs/merge-requests/12/head"]);
        let sha = git(&src, &["rev-parse", "HEAD"]);
        // the user's clone: its origin is on gitlab.com (glab is asked about it)
        let r = d.join("repo");
        std::fs::create_dir_all(&r).unwrap();
        git(&r, &["init", "-q"]);
        git(&r, &["remote", "add", "origin", "git@gitlab.com:g/p.git"]);
        // the fix worktree: its origin (the same remote name) fetches from the bare repo
        let wt = d.join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        git(&wt, &["init", "-q"]);
        git(&wt, &["remote", "add", "origin", up.to_str().unwrap()]);
        let mr = |same: bool| format!(r#"{{"iid":12,"sha":"{sha}","source_branch":"fix","source_project_id":1,"target_project_id":{}}}"#, if same { 1 } else { 2 });
        fake_glab(&r, &[("merge_requests/12", &mr(true))], &[]);
        fix_checkout(&r, &wt, 12).unwrap();
        assert_eq!(git(&wt, &["rev-parse", "HEAD"]), sha);
        assert_eq!(git(&wt, &["symbolic-ref", "--short", "HEAD"]), "mr-12");
        assert_eq!((git(&wt, &["config", "branch.mr-12.remote"]), git(&wt, &["config", "branch.mr-12.merge"])), ("origin".into(), "refs/heads/fix".into()));
        fake_glab(&r, &[("merge_requests/12", &mr(false))], &[]);
        fix_checkout(&r, &wt, 12).unwrap();
        assert!(std::process::Command::new("git").arg("-C").arg(&wt).args(["config", "branch.mr-12.remote"]).output().unwrap().stdout.is_empty(),
                "a fork's branch gets no upstream");
        fake_glab(&r, &[("merge_requests/12", &format!(r#"{{"iid":12,"sha":"{}","source_project_id":1,"target_project_id":1}}"#, "f".repeat(40)))], &[]);
        assert!(fix_checkout(&r, &wt, 12).unwrap_err().contains("not the merge request's head"));
        // a fix commit that is not pushed yet is never reset away
        fake_glab(&r, &[("merge_requests/12", &mr(true))], &[]);
        git(&wt, &["-c", "user.email=a@b", "-c", "user.name=a", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "fix"]);
        let fix = git(&wt, &["rev-parse", "HEAD"]);
        assert!(fix_checkout(&r, &wt, 12).unwrap_err().contains("not in the merge request yet"));
        assert_eq!(git(&wt, &["rev-parse", "mr-12"]), fix);
    }
}
