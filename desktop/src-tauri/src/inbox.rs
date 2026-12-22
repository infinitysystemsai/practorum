// Inbox: what waits for the user, across the projects' runs and all chats.
//
// Items: a plan waiting for approval, a merge waiting for the user's yes (merges.rs), a run paused on a usage limit, a failed run, a finished run,
// a finished chat turn, an automation that keeps failing (degraded, or paused by its health check; see
// practorum/automations.py), an agent question with no answer yet, and new review comments on a pull request with
// auto-fix on (they start a fix chat only when the user clicks Fix; see reviews.rs autofix_tick), and what a track's
// orchestrator told the user (`<state>/tracks/<id>/messages.jsonl`, its tell_user tool). A question is a log or chat record
// `{"event":"question","id":"q-…","text":…,"options":[…]}` (optional `"kind":"permission"`) with no
// `{"event":"answer","id":<same>}` record. A run's questions count only while the run is live.
//
// Seen and done state lives in `<state>/inbox.json` as `{"seen": [ids], "done": [ids]}`; ids of items
// that are gone are dropped on each write. The first look (no file yet) marks the finished runs and
// chat turns that already exist as done, so an upgrade does not fill the inbox with old history.
// Items snoozed in `organize.json` stay out of the list until their time comes.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde_json::{json, Value};

use super::{chats_root, dir_mtime, event, list_runs_in, log_size, projects, read_json, read_messages, state_dir, with_log};

/// What a run log or chat said about questions and turns, cached until the file changes size.
static SCANS: LazyLock<Mutex<HashMap<PathBuf, (u64, Value)>>> = LazyLock::new(Default::default);

fn cached(key: &Path, size: u64, scan: impl FnOnce() -> Value) -> Value {
    if let Some((s, v)) = SCANS.lock().unwrap_or_else(|e| e.into_inner()).get(key) {
        if *s == size {
            return v.clone();
        }
    }
    let v = scan();
    SCANS.lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_path_buf(), (size, v.clone()));
    v
}

fn unanswered(records: &[Value]) -> Vec<Value> {
    let id = |r: &Value| r.get("id").and_then(Value::as_str).map(String::from);
    let answered: HashSet<String> = records.iter().filter(|r| event(r) == Some("answer")).filter_map(id).collect();
    records.iter()
        .filter(|r| event(r) == Some("question") && id(r).is_some_and(|i| !answered.contains(&i)))
        .cloned().collect()
}

fn question_item(q: &Value, project: &str, title: &str, time: u64, target: (&str, &str)) -> Value {
    let qid = q.get("id").and_then(Value::as_str).unwrap_or("");
    json!({
        "id": format!("question:{}:{qid}", target.1), "kind": "question", "project": project,
        "title": title, "time": time, target.0: target.1,
        "question": {
            "id": qid, "text": q.get("text").cloned().unwrap_or(json!("")),
            "options": q.get("options").cloned().unwrap_or(json!([])),
            "permission": q.get("kind").and_then(Value::as_str) == Some("permission"),
        },
    })
}

/// A question about another app (desk): answered only in its chat, where the user sees all of it. The id gives an answer its
/// right, so only a part of it goes into inbox.json.
fn desk_item(s: &Value, project: &str, title: &str, time: u64) -> Option<Value> {
    let qid: String = s["question"]["id"].as_str()?.chars().take(8).collect();
    let mut i = question_item(&json!({ "id": qid, "text": format!("Asks for your OK in “{}”", s["app"].as_str().unwrap_or("")), "kind": "permission" }),
                              project, title, time, ("chat", s["chat"].as_str()?));
    i["question"]["id"] = json!("");
    i["question"]["in_chat"] = json!(true);
    Some(i)
}

/// A job whose agent waits for the user ("wait for me", desk/session.rs): the Inbox shows its live card (`desk_status`), the one
/// a chat shows, answered there because the job has no chat.
fn desk_wait_item(s: &Value, projects: &[Value]) -> Option<Value> {
    let job = s["job"].as_str()?;
    let q = s.get("question").filter(|q| !q.is_null())?;
    let qid = q["id"].as_str()?;
    // who asks: the run or automation and its project, as on a skipped item. The app is on the card
    let of = &s["of"];
    let project = projects.iter().find(|p| p["repo"].is_string() && p["repo"] == of["repo"]).and_then(|p| p["name"].as_str()).unwrap_or("");
    let title = of["title"].as_str().filter(|t| !t.is_empty()).map_or_else(|| s["app"].clone(), |t| json!(format!("{t}, in {}", s["app"].as_str().unwrap_or(""))));
    Some(json!({
        "id": format!("desk-wait:{job}:{}", qid.chars().take(8).collect::<String>()), "kind": "desk-wait", "project": project,
        "title": title, "time": q["since"].as_u64().unwrap_or(0), "job": job,
        "question": { "id": qid, "text": q["text"], "options": [], "permission": false },
    }))
}

/// What jobs wanted to do in other apps while nobody was there: one item for each run or automation. Another act in it makes it a
/// new item.
fn skipped_items(state: &Path, projects: &[Value]) -> Vec<Value> {
    use super::desk::asked::{all, time, whose};
    let acts = all(state);
    acts.chunk_by(|a, b| whose(a) == whose(b)).map(|acts| {
        let last = &acts[0];
        let project = projects.iter().find(|p| p["repo"].is_string() && p["repo"] == last["repo"]).and_then(|p| p["name"].as_str()).unwrap_or("");
        let mut i = json!({ "id": format!("desk:{}:{}", whose(last), time(last)), "kind": "desk", "project": project, "title": last["title"],
                            "time": time(last) / 1000, "acts": acts });
        // what Open shows; a QA pass is in neither
        match last["kind"].as_str() {
            Some("run") => i["space"] = last["space"].clone(),
            Some("task") => i["automation"] = last["title"].clone(),
            _ => {}
        }
        i
    }).collect()
}

/// Every item, done or not.
fn all_items(state: &Path, chats: &Path) -> Vec<Value> {
    let projects = projects::load_or_empty(state);
    let mut items = Vec::new();
    let mut repos = HashSet::new();
    for p in &projects {
        let (Some(name), Some(repo)) = (p["name"].as_str(), p["repo"].as_str()) else { continue };
        if !repos.insert(repo) {
            continue;
        }
        for run in list_runs_in(state, repo) {
            let kind = match run.status.as_str() {
                "awaiting" => "plan",
                "paused" => "paused",
                "failed" => "failed",
                "done" => "done",
                _ => "",
            };
            if !kind.is_empty() {
                items.push(json!({ "id": format!("{kind}:{}", run.space), "kind": kind, "project": name,
                                   "title": if run.title.is_empty() { &run.name } else { &run.title }, "time": run.modified, "space": run.space }));
            }
            if matches!(run.status.as_str(), "running" | "paused" | "awaiting" | "merge_waiting") {
                let sp = Path::new(&run.space);
                let qs = cached(sp, log_size(sp), || json!(with_log(sp, |_, log| unanswered(log))));
                for q in qs.as_array().into_iter().flatten() {
                    items.push(question_item(q, name, if run.title.is_empty() { &run.name } else { &run.title }, run.modified, ("space", &run.space)));
                }
                for m in super::merges::cards(sp, &run.status).into_iter().filter(|m| m["answered"].is_null()) {
                    let part = |k: &str, n: usize| m[k].as_str().unwrap_or("").chars().take(n).collect::<String>();
                    items.push(json!({ "id": format!("merge:{}:{}:{}", run.space, part("feature", 120), part("commit", 12)), "kind": "merge", "project": name,
                                       "title": if run.title.is_empty() { &run.name } else { &run.title }, "time": run.modified, "space": run.space, "merge": m }));
                }
            }
        }
    }
    for e in super::reviews::autofix_load(state).as_object().into_iter().flatten().map(|(_, e)| e) {
        let pending = e["pending"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let (Some(repo), Some(n), Some(last)) = (e["repo"].as_str(), e["number"].as_u64(), pending.last()) else { continue };
        let Some(name) = projects.iter().find(|p| p["repo"].as_str() == Some(repo)).and_then(|p| p["name"].as_str()) else { continue };
        if e["on"] == true {
            items.push(json!({ "id": format!("review:{repo}#{n}:{}", last["id"].as_str().unwrap_or("")), "kind": "review",
                               "project": name, "title": format!("New review comments on PR #{n} — Fix?"),
                               "time": e["pending_at"].as_u64().unwrap_or(0), "repo": repo, "number": n, "count": pending.len() }));
        }
    }
    for (name, a) in crate::automations(state) {
        let h = &a["health"];
        let (Some(st), Some(since)) = (h["state"].as_str(), h["since"].as_str()) else { continue };
        let fails = h["fails"].as_u64().unwrap_or(0);
        let repo = a["repo"].as_str().unwrap_or("");
        let project = projects.iter().find(|p| p["repo"].as_str() == Some(repo)).and_then(|p| p["name"].as_str()).unwrap_or("");
        let title = if st == "paused" { format!("{name} paused itself after {fails} failed runs") }
                    else { format!("{name} is failing: {fails} failed runs in a row") };
        items.push(json!({ "id": format!("automation:{name}:{since}:{st}"), "kind": "automation", "project": project,
                           "title": title, "automation": name,
                           "time": dir_mtime(&state.join("automations").join(format!("{name}.history.jsonl"))) }));
    }
    // an app task that did not run at all, for a reason the user can fix (practorum/automations.py `_fire_task`): its newest line.
    // One item for each skip in a row; one that runs again takes it away
    for (name, a) in crate::automations(state).into_iter().filter(|(_, a)| a["does"] == "app-task") {
        let file = state.join("automations").join(format!("{name}.history.jsonl"));
        let last = fs::read_to_string(&file).ok().and_then(|t| t.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()));
        let Some(e) = last.filter(|e| e["outcome"] == "skipped" && e["does"] == "app-task") else { continue };
        let repo = a["repo"].as_str().unwrap_or("");
        let project = projects.iter().find(|p| p["repo"].as_str() == Some(repo)).and_then(|p| p["name"].as_str()).unwrap_or("");
        // a kind of its own: a skip is no failure
        items.push(json!({ "id": format!("app-task:{name}:{}", e["ts"].as_str().unwrap_or("")), "kind": "app-task", "project": project,
                           "title": format!("{name} was skipped: {}", e["why"].as_str().unwrap_or("")), "automation": name, "time": dir_mtime(&file) }));
    }
    // changes an agent proposed after an automation's last runs (practorum/automations.py `_evolve`), until a Save takes them
    for (name, a) in crate::automations(state) {
        let Some(p) = read_json(&state.join("automations").join(&name).join("proposal.json")) else { continue };
        let repo = a["repo"].as_str().unwrap_or("");
        let project = projects.iter().find(|p| p["repo"].as_str() == Some(repo)).and_then(|p| p["name"].as_str()).unwrap_or("");
        items.push(json!({ "id": format!("proposal:{name}:{}", p["ts"].as_str().unwrap_or("")), "kind": "proposal", "project": project,
                           "title": format!("Proposed changes to {name}: review them"), "automation": name,
                           "time": dir_mtime(&state.join("automations").join(&name).join("proposal.json")) }));
    }
    // what track orchestrators told the user (tell_user), the newest 50 of each
    for e in fs::read_dir(state.join("tracks")).into_iter().flatten().flatten() {
        let ws = e.file_name().to_string_lossy().into_owned();
        let Some(meta) = read_json(&e.path().join("meta.json")) else { continue };
        let file = e.path().join("messages.jsonl");
        let lines: Vec<Value> = fs::read_to_string(&file).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let repo = meta["repo"].as_str().unwrap_or("");
        let project = projects.iter().find(|p| p["repo"].as_str() == Some(repo)).and_then(|p| p["name"].as_str()).unwrap_or("");
        for m in lines.iter().rev().take(50) {
            let (Some(at), Some(text)) = (m["at"].as_f64(), m["text"].as_str()) else { continue };
            let first: String = text.lines().next().unwrap_or("").chars().take(120).collect();
            items.push(json!({ "id": format!("wsmsg:{ws}:{}", (at * 1000.0) as u64), "kind": "track_message", "project": project,
                               "title": format!("{}: {first}", meta["name"].as_str().unwrap_or("")), "text": text.chars().take(4000).collect::<String>(),
                               "time": at as u64, "track": ws }));
        }
    }
    items.extend(skipped_items(state, &projects));
    let desk = super::desk::desk_status();
    items.extend(desk.iter().filter_map(|s| desk_wait_item(s, &projects)));
    for e in fs::read_dir(chats).into_iter().flatten().flatten() {
        let dir = e.path();
        let Some(meta) = read_json(&dir.join("meta.json")) else { continue };
        let id = e.file_name().to_string_lossy().into_owned();
        let file = dir.join("messages.jsonl");
        let scan = cached(&file, fs::metadata(&file).map(|m| m.len()).unwrap_or(0), || {
            let msgs = read_messages(&dir);
            json!({
                "turns": msgs.iter().filter(|m| event(m) == Some("turn_done")).count(),
                "idle": msgs.last().is_some_and(|m| event(m) == Some("turn_done")),
                "questions": unanswered(&msgs),
            })
        });
        let cwd = meta["cwd"].as_str().unwrap_or("");
        let project = projects.iter().find(|p| !cwd.is_empty() && p["repo"].as_str() == Some(cwd))
            .and_then(|p| p["name"].as_str()).unwrap_or("");
        let title = meta["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("chat");
        let time = dir_mtime(&file);
        let turns = scan["turns"].as_u64().unwrap_or(0);
        if turns > 0 && scan["idle"] == true {
            items.push(json!({ "id": format!("chat:{id}:{turns}"), "kind": "chat", "project": project,
                               "title": title, "time": time, "chat": id }));
        }
        for q in scan["questions"].as_array().into_iter().flatten() {
            items.push(question_item(q, project, title, time, ("chat", &id)));
        }
        items.extend(desk.iter().filter(|s| s["chat"] == id.as_str()).filter_map(|s| desk_item(s, project, title, time)));
    }
    items
}

fn ids(v: &Value, key: &str) -> HashSet<String> {
    v[key].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

/// inbox.json is read, changed and written under this lock: two windows (or Done right after opening) keep both marks.
static MARKS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write_state(path: &Path, seen: &HashSet<String>, done: &HashSet<String>) -> Result<(), String> {
    let sorted = |s: &HashSet<String>| { let mut v: Vec<_> = s.iter().cloned().collect(); v.sort(); v };
    crate::permissions::write_json(path, &json!({ "seen": sorted(seen), "done": sorted(done) }))
}

/// `kinds`: only items of these kinds (Settings → Inbox); none given means every kind.
/// `all`: done items too (the All view), each with `done`.
#[tauri::command(async)]
pub fn list_inbox(kinds: Option<Vec<String>>, all: Option<bool>) -> Vec<Value> {
    list_in(&state_dir(), &chats_root(), kinds.as_deref(), all.unwrap_or(false))
}

/// The items not marked done (with `all`, done ones too), newest first, each with `seen` and `done`.
fn list_in(state: &Path, chats: &Path, kinds: Option<&[String]>, all: bool) -> Vec<Value> {
    let items: Vec<Value> = all_items(state, chats).into_iter()
        .filter(|i| kinds.is_none_or(|k| k.iter().any(|k| i["kind"] == k.as_str())))
        .collect();
    let path = state.join("inbox.json");
    let _g = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    let st = if path.exists() {
        read_json(&path).unwrap_or(json!({}))
    } else {
        let done: HashSet<String> = items.iter().filter(|i| i["kind"] == "done" || i["kind"] == "chat")
            .filter_map(|i| i["id"].as_str().map(String::from)).collect();
        let _ = write_state(&path, &HashSet::new(), &done);
        json!({ "done": done.into_iter().collect::<Vec<_>>() })
    };
    let (seen, done) = (ids(&st, "seen"), ids(&st, "done"));
    drop(_g);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let snoozed = super::organize::snoozed(state, now);
    let mut out: Vec<Value> = items.into_iter()
        .filter(|i| { let id = i["id"].as_str().unwrap_or(""); (all || !done.contains(id)) && !snoozed.contains_key(id) })
        .map(|mut i| {
            let id = i["id"].as_str().unwrap_or("").to_string();
            i["seen"] = json!(seen.contains(&id));
            i["done"] = json!(done.contains(&id));
            i
        })
        .collect();
    out.sort_by(|a, b| b["time"].as_u64().cmp(&a["time"].as_u64()));
    out
}

/// Mark items seen, or done (which hides them), or unread again (`unread`), or not done again (`restore`).
#[tauri::command(async)]
pub fn mark_inbox(ids: Vec<String>, done: bool, unread: Option<bool>, restore: Option<bool>) -> Result<(), String> {
    mark_in(&state_dir(), &chats_root(), &ids, done, unread.unwrap_or(false), restore.unwrap_or(false))
}

fn mark_in(state: &Path, chats: &Path, marked: &[String], done: bool, unread: bool, restore: bool) -> Result<(), String> {
    let path = state.join("inbox.json");
    // these are kept for the Inbox only
    for (of, until) in marked.iter().filter(|_| done).filter_map(|i| i.strip_prefix("desk:")?.rsplit_once(':')) {
        until.parse().into_iter().for_each(|t| super::desk::asked::done(state, of, t));
    }
    // the slow scan first, then the read and the write with nothing in between but this change
    let current: HashSet<String> = all_items(state, chats).iter()
        .filter_map(|i| i["id"].as_str().map(String::from)).collect();
    let _g = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    let st = read_json(&path).unwrap_or(json!({}));
    let (mut seen_ids, mut done_ids) = (ids(&st, "seen"), ids(&st, "done"));
    if unread {
        seen_ids.retain(|i| !marked.contains(i));
    } else {
        seen_ids.extend(marked.iter().cloned());
    }
    if done {
        done_ids.extend(marked.iter().cloned());
    }
    if restore {
        done_ids.retain(|i| !marked.contains(i));
    }
    // an item that went away (a plan approved, a run resumed) comes back as new if it returns
    seen_ids.retain(|i| current.contains(i));
    done_ids.retain(|i| current.contains(i));
    write_state(&path, &seen_ids, &done_ids)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt as _;
    use std::process::Command;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-inbox-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A run folder the app made (noted in the state's own-runs.txt, as the engine does).
    fn run(state: &Path, repo: &Path, name: &str, records: &[&str], pid: Option<u32>) -> String {
        let space = repo.join(".practorum").join(name);
        fs::create_dir_all(space.join("sessions").join("orch")).unwrap();
        let mut own = fs::read_to_string(state.join("own-runs.txt")).unwrap_or_default();
        own += &format!("{}\n", space.canonicalize().unwrap().display());
        fs::write(state.join("own-runs.txt"), own).unwrap();
        fs::write(space.join("sessions").join("orch").join("records.jsonl"),
                  records.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
        if let Some(pid) = pid {
            fs::write(space.join("run.pid"), pid.to_string()).unwrap();
        }
        space.to_string_lossy().into()
    }

    fn chat(root: &Path, id: &str, cwd: &str, lines: &[&str]) {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("meta.json"), json!({"id": id, "title": "talk", "cwd": cwd}).to_string()).unwrap();
        fs::write(dir.join("messages.jsonl"), lines.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
    }

    /// A live process whose command line names the engine module.
    fn engine() -> std::process::Child {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("sleep 30; : practorum.cli").process_group(0);
        cmd.spawn().unwrap()
    }

    fn kinds(items: &[Value]) -> Vec<String> {
        let mut v: Vec<String> = items.iter().map(|i| i["id"].as_str().unwrap().to_string()).collect();
        v.sort();
        v
    }

    #[test]
    fn review_comments_waiting_for_a_fix_are_an_item_while_auto_fix_is_on() {
        let (state, chats) = (tmp("state-review"), tmp("chats-review"));
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": "/w"}]}).to_string()).unwrap();
        let entry = |on: bool, pending: Value| json!({"/w#7": {"repo": "/w", "number": 7, "on": on, "pending_at": 1700000000u64, "pending": pending},
                                                     "/gone#8": {"repo": "/gone", "number": 8, "on": true, "pending": [{"id": "comment:X"}]}});
        fs::write(state.join("inbox.json"), "{}").unwrap();
        fs::write(state.join("autofix.json"), entry(true, json!([{"id": "comment:C1"}, {"id": "line:L2"}])).to_string()).unwrap();
        let items = list_in(&state, &chats, None, false);
        assert_eq!(items.len(), 1, "{items:#?}");
        let i = &items[0];
        assert_eq!((i["id"].as_str(), i["kind"].as_str(), i["project"].as_str()), (Some("review:/w#7:line:L2"), Some("review"), Some("web")));
        assert_eq!((i["title"].as_str(), i["repo"].as_str(), i["number"].as_u64(), i["count"].as_u64()),
                   (Some("New review comments on PR #7 — Fix?"), Some("/w"), Some(7), Some(2)));
        for (on, pending) in [(false, json!([{"id": "comment:C1"}])), (true, json!([]))] {
            fs::write(state.join("autofix.json"), entry(on, pending).to_string()).unwrap();
            assert!(list_in(&state, &chats, None, false).is_empty());
        }
    }

    #[test]
    fn an_app_task_that_was_skipped_is_one_item_until_it_runs_again() {
        let (state, chats) = (tmp("task-state"), tmp("task-chats"));
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": "/w"}]}).to_string()).unwrap();
        fs::write(state.join("automations.json"), json!({"mail": {"kind": "cron", "repo": "/w", "does": "app-task"}, "build": {"kind": "cron", "repo": "/w"}}).to_string()).unwrap();
        fs::create_dir_all(state.join("automations")).unwrap();
        let history = |name: &str, lines: &[Value]| fs::write(state.join("automations").join(format!("{name}.history.jsonl")),
                                                               lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let changed = json!({"ts": "2026-12-20T09:00:00Z", "outcome": "skipped", "does": "app-task", "why": "This automation changed. Open it and save it again."});
        let closed = json!({"ts": "2026-12-20T10:00:00Z", "outcome": "skipped", "does": "app-task", "why": "Practorum was not open."});
        history("mail", &[changed.clone(), closed.clone()]);
        history("build", &[json!({"ts": "2026-12-20T10:00:00Z", "outcome": "skipped", "why": "paused"})]);
        let items = list_in(&state, &chats, None, false);
        assert_eq!(items.len(), 1, "{items:#?}");
        assert_eq!((items[0]["id"].as_str(), items[0]["kind"].as_str(), items[0]["project"].as_str(), items[0]["automation"].as_str()),
                   (Some("app-task:mail:2026-12-20T10:00:00Z"), Some("app-task"), Some("web"), Some("mail")), "not listed with the failing ones");
        assert_eq!(items[0]["title"], "mail was skipped: Practorum was not open.");
        // a skip that is no reason to tell (a run of it works now), or one that ran since
        history("mail", &[closed.clone(), json!({"ts": "2026-12-20T11:00:00Z", "outcome": "skipped", "why": "a run for this automation is in progress"})]);
        assert!(list_in(&state, &chats, None, false).is_empty());
        history("mail", &[closed, json!({"ts": "2026-12-20T11:00:00Z", "outcome": "ran", "does": "app-task", "status": "done"})]);
        assert!(list_in(&state, &chats, None, false).is_empty());
    }

    #[test]
    fn a_failing_automation_is_an_item_until_its_health_clears() {
        let (state, chats) = (tmp("auto-state"), tmp("auto-chats"));
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": "/w"}]}).to_string()).unwrap();
        fs::write(state.join("inbox.json"), "{}").unwrap();
        let reg = |health: Value| json!({"nightly": {"kind": "cron", "repo": "/w", "health": health},
                                          "fine": {"kind": "cron", "repo": "/w"}}).to_string();
        fs::write(state.join("automations.json"), reg(json!({"state": "paused", "fails": 5, "since": "2026-12-12T09:00:00Z"}))).unwrap();
        let items = list_in(&state, &chats, None, false);
        assert_eq!(items.len(), 1, "{items:#?}");
        assert_eq!((items[0]["id"].as_str(), items[0]["kind"].as_str(), items[0]["project"].as_str(), items[0]["automation"].as_str()),
                   (Some("automation:nightly:2026-12-12T09:00:00Z:paused"), Some("automation"), Some("web"), Some("nightly")));
        assert_eq!(items[0]["title"], "nightly paused itself after 5 failed runs");
        assert!(list_in(&state, &chats, Some(&["failed".to_string()]), false).is_empty());
        fs::write(state.join("automations.json"), reg(Value::Null)).unwrap();
        assert!(list_in(&state, &chats, None, false).is_empty());
    }

    #[test]
    fn a_question_about_another_app_is_an_item_without_its_text_or_its_id() {
        let mut s = json!({"chat": "c1", "app": "Notes", "question": {"id": "0123456789abcdef0123", "text": "type “my secret plan”", "answers": ["allow_once", "deny"]}});
        let i = desk_item(&s, "web", "talk", 7).unwrap();
        assert_eq!((&i["id"], &i["kind"], &i["chat"], &i["title"], &i["project"], &i["time"]),
                   (&json!("question:c1:01234567"), &json!("question"), &json!("c1"), &json!("talk"), &json!("web"), &json!(7)));
        assert_eq!(i["question"], json!({"id": "", "text": "Asks for your OK in “Notes”", "options": [], "permission": true, "in_chat": true}));
        s["question"] = Value::Null;
        assert!(desk_item(&s, "web", "talk", 7).is_none());
    }

    #[test]
    fn marks_from_many_windows_at_once_are_all_kept() {
        let (state, chats) = (tmp("marks-state"), tmp("marks-chats"));
        fs::write(state.join("inbox.json"), json!({}).to_string()).unwrap();
        for i in 0..12 { chat(&chats, &format!("m{i}"), "", &[r#"{"event":"turn_done"}"#]); }
        let threads: Vec<_> = (0..12).map(|i| { let (s, c) = (state.clone(), chats.clone());
            std::thread::spawn(move || mark_in(&s, &c, &[format!("chat:m{i}:1")], false, false, false).unwrap()) }).collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        let items = list_in(&state, &chats, None, false);
        assert_eq!(items.iter().filter(|i| i["seen"] == true).count(), 12, "no mark is lost: {items:?}");
    }

    #[test]
    fn each_merge_that_waits_is_an_item_until_it_has_an_answer() {
        let (state, chats, repo) = (tmp("merge-state"), tmp("merge-chats"), tmp("merge-repo"));
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": repo}]}).to_string()).unwrap();
        fs::write(state.join("inbox.json"), "{}").unwrap();
        let mut live = engine();
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let ask = |f: &str| json!({"event": "merge_waiting", "feature": f, "risk": "high", "reasons": ["is large: 900 changed lines"], "files": 3,
                                   "lines": 900, "base": "b0", "commit": commit}).to_string();
        let space = run(&state, &repo, "run-1", &[r#"{"event":"plan_start","brief":"Add sign in"}"#, &ask("a"), &ask("b"),
                                                  r#"{"event":"question","id":"q-1","text":"Which db?"}"#], Some(live.id()));
        let items = list_in(&state, &chats, None, false);
        assert_eq!(kinds(&items), [format!("merge:{space}:a:0123456789ab"), format!("merge:{space}:b:0123456789ab"), format!("question:{space}:q-1")]);
        let a = items.iter().find(|i| i["merge"]["feature"] == "a").unwrap();
        assert_eq!((a["kind"].as_str(), a["title"].as_str(), a["project"].as_str(), a["space"].as_str(), a["merge"]["commit"].as_str(), a["merge"]["lines"].as_u64()),
                   (Some("merge"), Some("Add sign in"), Some("web"), Some(space.as_str()), Some(commit), Some(900)));
        let answer = crate::merges::answer_file(Path::new(&space), "a").unwrap();
        fs::create_dir_all(answer.parent().unwrap()).unwrap();
        fs::write(answer, json!({"ok": true, "note": "", "commit": commit}).to_string()).unwrap();
        assert_eq!(list_in(&state, &chats, Some(&["merge".into()]), false).len(), 1, "answered: only the other one");
        let _ = live.kill();
        let _ = live.wait();
        assert!(list_in(&state, &chats, Some(&["merge".into()]), false).is_empty(), "no engine waits");
    }

    #[test]
    fn the_skipped_acts_of_a_run_or_an_automation_are_one_item_beside_the_merge_of_its_run() {
        let (state, chats, repo) = (tmp("skip-state"), tmp("skip-chats"), tmp("skip-repo"));
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": repo}]}).to_string()).unwrap();
        fs::write(state.join("inbox.json"), "{}").unwrap();
        let mut live = engine();
        let ask = json!({"event": "merge_waiting", "feature": "a", "commit": "0123456789abcdef"}).to_string();
        let space = run(&state, &repo, "run-1", &[r#"{"event":"plan_start","brief":"Add sign in"}"#, &ask], Some(live.id()));
        let asked = state.join("desk-jobs/asked");
        fs::create_dir_all(&asked).unwrap();
        let (a, a2, b, b2) = ("0123456789ab", "0123456789ac", "ba9876543210", "ba9876543211");
        let act = |job: &str, n: u8, v: Value| {
            let mut all = json!({"job": job, "n": n, "at": 1000.5 + n as f64, "app": "Mail", "what": "Press “Send” in “Mail”", "says": "", "why": "", "no_picture": null});
            all.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
            fs::write(asked.join(format!("{job}-{n}.json")), all.to_string()).unwrap();
            fs::write(asked.join(format!("{job}-{n}.jpg")), "x").unwrap();
        };
        // each of them has two jobs: two testers of a run, two starts of an automation
        for (job, n) in [(a, 1), (a2, 2)] {
            act(job, n, json!({"kind": "run", "space": space, "repo": repo, "title": "Add sign in"}));
        }
        for (job, at) in [(b, 900.0), (b2, 901.0)] {
            act(job, 1, json!({"kind": "task", "space": format!("/s/{job}"), "repo": "/elsewhere", "title": "Morning: mail", "at": at}));
        }
        let items = list_in(&state, &chats, None, false);
        assert_eq!(kinds(&items), [format!("desk:run:{space}:1002500"), "desk:task:Morning: mail:901000".to_string(), format!("merge:{space}:a:0123456789ab")]);
        let of = |job: &str| items.iter().find(|i| i["acts"].as_array().is_some_and(|acts| acts.iter().any(|x| x["job"] == job))).unwrap();
        assert_eq!((of(b)["acts"][0]["job"].as_str(), of(b)["acts"].as_array().unwrap().len()), (Some(b2), 2), "the newest first");
        assert_eq!((&of(a)["kind"], &of(a)["title"], &of(a)["project"], &of(a)["space"], of(a)["acts"].as_array().unwrap().len(), &of(a)["time"]),
                   (&json!("desk"), &json!("Add sign in"), &json!("web"), &json!(space), 2, &json!(1002)));
        assert_eq!((&of(b)["title"], &of(b)["automation"], of(b).get("space"), &of(b)["project"]), (&json!("Morning: mail"), &json!("Morning: mail"), None, &json!("")));
        assert_eq!(list_in(&state, &chats, Some(&["desk".into()]), false).len(), 2);
        // seen takes nothing away; done takes the files, but not those of an act that came after
        let id = format!("desk:run:{space}:1002500");
        mark_in(&state, &chats, &[id.clone()], false, false, false).unwrap();
        assert_eq!(list_in(&state, &chats, Some(&["desk".into()]), false).len(), 2);
        act(a, 3, json!({"kind": "run", "space": space, "repo": repo, "title": "Add sign in"}));
        mark_in(&state, &chats, &[id], true, false, false).unwrap();
        let mut left: Vec<String> = fs::read_dir(&asked).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [format!("{a}-3.jpg"), format!("{a}-3.json"), format!("{b}-1.jpg"), format!("{b}-1.json"), format!("{b2}-1.jpg"), format!("{b2}-1.json")]);
        assert!(list_in(&state, &chats, None, false).iter().any(|i| i["id"] == format!("desk:run:{space}:1003500")));
        mark_in(&state, &chats, &["desk:task:Morning: mail:901000".into()], true, false, false).unwrap();
        assert_eq!(fs::read_dir(&asked).unwrap().count(), 2);
        let _ = live.kill();
        let _ = live.wait();
    }

    #[test]
    fn an_automation_proposal_is_an_item_until_a_save_takes_it() {
        let (state, chats) = (tmp("prop-state"), tmp("prop-chats"));
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": "/w"}]}).to_string()).unwrap();
        fs::write(state.join("automations.json"), json!({"nightly": {"kind": "cron", "repo": "/w"}}).to_string()).unwrap();
        assert!(list_in(&state, &chats, None, false).is_empty());
        fs::create_dir_all(state.join("automations/nightly")).unwrap();
        fs::write(state.join("automations/nightly/proposal.json"), json!({"proposal": {"brief": "b"}, "ts": "2026-12-13T10:00:00Z"}).to_string()).unwrap();
        let items = list_in(&state, &chats, None, false);
        assert_eq!((items[0]["id"].as_str(), items[0]["kind"].as_str(), items[0]["project"].as_str(), items[0]["automation"].as_str()),
                   (Some("proposal:nightly:2026-12-13T10:00:00Z"), Some("proposal"), Some("web"), Some("nightly")));
    }

    #[test]
    fn the_inbox_lists_what_waits_and_remembers_seen_and_done() {
        let (state, chats, repo) = (tmp("state"), tmp("chats"), tmp("repo"));
        let repo_s = repo.to_string_lossy().to_string();
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": repo_s}]}).to_string()).unwrap();
        // the first look takes what already finished as history
        let old = run(&state, &repo, "run-old", &[r#"{"ts":"1","event":"run_done"}"#], None);
        chat(&chats, "c0", "", &[r#"{"event":"turn_done"}"#]);
        assert!(list_in(&state, &chats, None, false).is_empty());

        let (mut paused_engine, mut live_engine) = (engine(), engine());
        let plan = run(&state, &repo, "run-plan", &[r#"{"ts":"1","event":"plan_ready"}"#], None);
        let paused = run(&state, &repo, "run-paused", &[r#"{"ts":"1","event":"run_paused"}"#], Some(paused_engine.id()));
        let failed = run(&state, &repo, "run-failed", &[r#"{"ts":"1","event":"run_failed","reason":"x"}"#], None);
        let done = run(&state, &repo, "run-done", &[r#"{"ts":"1","event":"run_done"}"#], None);
        let live = run(&state, &repo, "run-live", &[
            r#"{"ts":"1","event":"question","id":"q-1","text":"Which db?","options":["sqlite","pg"]}"#,
            r#"{"ts":"2","event":"question","id":"q-2","text":"Delete it?","kind":"permission"}"#,
            r#"{"ts":"3","event":"answer","id":"q-2","text":"yes"}"#,
        ], Some(live_engine.id()));
        chat(&chats, "c1", &repo_s, &[r#"{"event":"user","text":"hi"}"#, r#"{"event":"turn_done"}"#,
                                      r#"{"event":"question","id":"q-9","text":"Go on?","kind":"permission"}"#]);

        let items = list_in(&state, &chats, None, false);
        assert_eq!(kinds(&items), {
            let mut want = vec![format!("plan:{plan}"), format!("paused:{paused}"), format!("failed:{failed}"),
                                format!("done:{done}"), format!("question:{live}:q-1"), "question:c1:q-9".to_string()];
            want.sort();
            want
        }, "{items:#?}");
        let q = items.iter().find(|i| i["id"] == format!("question:{live}:q-1")).unwrap();
        assert_eq!(q["question"]["options"], json!(["sqlite", "pg"]));
        assert_eq!(q["project"], "web");
        assert_eq!(q["space"], json!(live));
        let cq = items.iter().find(|i| i["id"] == "question:c1:q-9").unwrap();
        assert_eq!(cq["chat"], "c1");
        assert_eq!(cq["question"]["permission"], true);
        assert!(items.iter().all(|i| i["seen"] == false));
        assert!(!items.iter().any(|i| i["id"] == format!("done:{old}")));

        // a chat turn that ends shows up; a later answer clears the question
        fs::write(chats.join("c1").join("messages.jsonl"),
                  "{\"event\":\"turn_done\"}\n{\"event\":\"question\",\"id\":\"q-9\"}\n{\"event\":\"answer\",\"id\":\"q-9\"}\n{\"event\":\"turn_done\"}\n").unwrap();
        let items = list_in(&state, &chats, None, false);
        assert!(items.iter().any(|i| i["id"] == "chat:c1:2" && i["project"] == "web"));
        assert!(!items.iter().any(|i| i["id"] == "question:c1:q-9"));

        mark_in(&state, &chats, &[format!("failed:{failed}")], false, false, false).unwrap();
        mark_in(&state, &chats, &[format!("done:{done}")], true, false, false).unwrap();
        let items = list_in(&state, &chats, None, false);
        assert_eq!(items.iter().find(|i| i["id"] == format!("failed:{failed}")).unwrap()["seen"], true);
        assert!(!items.iter().any(|i| i["id"] == format!("done:{done}")));
        // unread again
        mark_in(&state, &chats, &[format!("failed:{failed}")], false, true, false).unwrap();
        assert_eq!(list_in(&state, &chats, None, false).iter().find(|i| i["id"] == format!("failed:{failed}")).unwrap()["seen"], false);

        // a snoozed item stays out until its time; a past snooze lets it back
        fs::write(state.join("organize.json"), json!({"snoozed": {format!("plan:{plan}"): 4_000_000_000_000u64,
                                                                  format!("failed:{failed}"): 1}}).to_string()).unwrap();
        let items = list_in(&state, &chats, None, false);
        assert!(!items.iter().any(|i| i["id"] == format!("plan:{plan}")));
        assert!(items.iter().any(|i| i["id"] == format!("failed:{failed}")));

        // Settings → Inbox: only the kinds asked for
        let only = list_in(&state, &chats, Some(&["failed".to_string(), "question".to_string()]), false);
        assert!(!only.is_empty() && only.iter().all(|i| i["kind"] == "failed" || i["kind"] == "question"), "{only:#?}");
        assert!(list_in(&state, &chats, Some(&[]), false).is_empty());
        // the All view shows done items, marked; restore brings one back
        let all = list_in(&state, &chats, None, true);
        assert_eq!(all.iter().find(|i| i["id"] == format!("done:{done}")).unwrap()["done"], true);
        assert_eq!(all.iter().find(|i| i["id"] == format!("done:{old}")).unwrap()["done"], true, "history from the first look");
        assert_eq!(all.iter().find(|i| i["id"] == format!("failed:{failed}")).unwrap()["done"], false);
        mark_in(&state, &chats, &[format!("done:{done}")], false, false, true).unwrap();
        let back = list_in(&state, &chats, None, false);
        assert_eq!(back.iter().find(|i| i["id"] == format!("done:{done}")).unwrap()["done"], false);

        let _ = (paused_engine.kill(), live_engine.kill());
        let _ = (paused_engine.wait(), live_engine.wait());
    }

    #[test]
    fn a_track_message_is_an_item_until_done() {
        let (state, chats) = (tmp("ws-state"), tmp("ws-chats"));
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "web", "repo": "/w"}]}).to_string()).unwrap();
        assert!(list_in(&state, &chats, None, false).is_empty(), "the first look");
        let ws = state.join("tracks/abc1");
        fs::create_dir_all(&ws).unwrap();
        fs::write(ws.join("meta.json"), json!({"id": "abc1", "name": "Ship export", "repo": "/w"}).to_string()).unwrap();
        fs::write(ws.join("messages.jsonl"), format!("{}\n", json!({"at": 1797000000.5, "text": "The run failed.\nI started a fix."}))).unwrap();
        let items = list_in(&state, &chats, None, false);
        assert_eq!(items.len(), 1, "{items:#?}");
        let i = &items[0];
        assert_eq!((i["id"].as_str(), i["kind"].as_str(), i["project"].as_str(), i["track"].as_str()),
                   (Some("wsmsg:abc1:1797000000500"), Some("track_message"), Some("web"), Some("abc1")));
        assert_eq!((i["title"].as_str(), i["text"].as_str(), i["time"].as_u64()), (Some("Ship export: The run failed."), Some("The run failed.\nI started a fix."), Some(1797000000)));
        mark_in(&state, &chats, &["wsmsg:abc1:1797000000500".into()], true, false, false).unwrap();
        assert!(list_in(&state, &chats, None, false).is_empty());
        assert!(list_in(&state, &chats, Some(&["chat".to_string()]), false).is_empty());
    }

    #[test]
    fn a_question_that_waits_names_who_asks_and_when() {
        let row = json!({ "job": "0123456789ab", "app": "Mail", "of": { "kind": "run", "repo": "/r", "title": "Weekly report" },
                          "question": { "id": "abcdef0123", "text": "Let the agent press “Send”?", "since": 1797000000 } });
        let projects = [json!({ "repo": "/r", "name": "acme" })];
        let i = desk_wait_item(&row, &projects).unwrap();
        assert_eq!((i["title"].as_str(), i["project"].as_str(), i["time"].as_u64()), (Some("Weekly report, in Mail"), Some("acme"), Some(1797000000)));
        // no question, no item
        assert!(desk_wait_item(&json!({ "job": "0123456789ab", "app": "Mail", "question": null }), &projects).is_none());
    }
}
