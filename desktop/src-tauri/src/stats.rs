// Local stats across all projects: runs, chats, active time, tokens and cost by engine and model,
// the longest run, the top projects and the activity of the last 365 days (the page's heatmap, streaks and badges).
//
// Read from the saved projects' run folders and from the chat folders. Each run's numbers are cached
// until its session files change size (the size key of the status cache), each chat's until its
// messages.jsonl does, so a refresh reads only what changed.
//
// Usage records carry no model, so they are given one by where they sit in a run: records without a
// feature are planning (builder engine, plan model), a feature's records after its handoff are the
// reviewer's until its next attempt starts, the rest are the builder's. A chat's are its own engine's.
//
// The results (what a merged change costs, what passed first time, what needed a redo, what finished without the user)
// count the runs that ended, each once and whole, in the period its last record is in.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{all_runs, chats_root, event, log_size, projects, read_json, read_messages, state_dir, ts, with_log};
use crate::grants::NoGrants as _;

#[derive(Clone, Copy, Default)]
struct Use {
    tokens: u64,
    cost: f64,
    priced: bool,
}

/// What one run or one chat adds up to.
#[derive(Clone, Default)]
struct Item {
    active_ms: i64,
    days: Vec<i64>,                           // a run: the day it started; a chat: one per turn
    usage: BTreeMap<(String, String), Use>,   // (engine, model) -> use
    cost_days: BTreeMap<i64, f64>,            // day -> priced cost of the usage records of that day
    tools: BTreeMap<String, u64>,             // "tool:<name>", "connector:<server>", "skill:<name>", "slash:<word>" -> calls
    outcome: Outcome,
}

/// What a run's work came to (a chat has none).
#[derive(Clone, Default, Serialize, Deserialize)]
struct Outcome {
    last: Option<i64>,   // the day of its last record
    estimated: bool,     // some of its cost is an estimate
    merged: u64,
    first_time: u64,     // merged, and never failed or planned again
    started: u64,        // features of the plan that a builder began (what a new plan made of one is not new work)
    redone: u64,
    helped: bool,        // it asked the user, or the user passed a gate for it
}

/// One tool call: an MCP tool counts for its connector, a Skill call also for its skill.
fn count_tool(item: &mut Item, r: &Value) {
    let name = r["name"].as_str().unwrap_or("");
    let key = match name.strip_prefix("mcp__") {
        Some(rest) => format!("connector:{}", rest.split("__").next().unwrap_or("")),
        None => format!("tool:{name}"),
    };
    *item.tools.entry(key).or_default() += 1;
    if let (true, Some(skill)) = (name == "Skill", r["detail"].as_str()) {
        *item.tools.entry(format!("skill:{skill}")).or_default() += 1;
    }
}

/// A message that starts with a slash command (`/name`, then a space or the end): a skill when one of that name is
/// installed (tool_report checks), else a path or a built-in command.
fn count_slash(item: &mut Item, text: &str) {
    let rest = text.strip_prefix('/').unwrap_or("");
    let word: String = rest.chars().take_while(|c| c.is_alphanumeric() || "-_:".contains(*c)).collect();
    if !word.is_empty() && rest[word.len()..].chars().next().is_none_or(char::is_whitespace) {
        *item.tools.entry(format!("slash:{word}")).or_default() += 1;
    }
}

/// Tools, connectors and skills by how often they were called, most first; the configured connectors and installed
/// skills never called are there with 0.
fn tool_report(counts: &BTreeMap<String, u64>, connectors: &[String], skills: &[String]) -> Value {
    let pick = |prefix: &str, known: &[String]| {
        let mut m: BTreeMap<String, u64> = known.iter().map(|k| (k.clone(), 0)).collect();
        for (k, n) in counts {
            if let Some(name) = k.strip_prefix(prefix) {
                *m.entry(name.to_string()).or_default() += n;
            } else if let Some(name) = k.strip_prefix("slash:").filter(|w| prefix == "skill:" && known.iter().any(|s| s == w)) {
                *m.entry(name.to_string()).or_default() += n;
            }
        }
        let mut v: Vec<(String, u64)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.into_iter().map(|(name, count)| json!({ "name": name, "count": count })).collect::<Vec<_>>()
    };
    json!({ "tools": pick("tool:", &[]), "connectors": pick("connector:", connectors), "skills": pick("skill:", skills) })
}

static RUNS: LazyLock<Mutex<HashMap<PathBuf, (u64, Item)>>> = LazyLock::new(Default::default);
static CHATS: LazyLock<Mutex<HashMap<PathBuf, (u64, Item)>>> = LazyLock::new(Default::default);

fn cached(cache: &Mutex<HashMap<PathBuf, (u64, Item)>>, key: &Path, size: u64, make: impl FnOnce() -> Item) -> Item {
    if let Some((s, item)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(key) && *s == size {
        return item.clone();
    }
    let item = make();
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_path_buf(), (size, item.clone()));
    item
}

/// Days since 1970-01-01 for a civil date (proleptic Gregorian).
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// A record time (`2026-12-10T14:05:09.123Z`, milliseconds optional) as epoch milliseconds.
pub(crate) fn ts_ms(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok());
    if s.get(4..5) != Some("-") || s.get(10..11) != Some("T") {
        return None;
    }
    let ms = if s.get(19..20) == Some(".") { n(20, 23).unwrap_or(0) } else { 0 };
    Some(days_from_civil(n(0, 4)?, n(5, 7)?, n(8, 10)?) * 86_400_000 + n(11, 13)? * 3_600_000 + n(14, 16)? * 60_000 + n(17, 19)? * 1000 + ms)
}

fn add_use(item: &mut Item, who: (String, String), r: &Value) {
    let tokens = ["input_tokens", "cached_tokens", "output_tokens"].iter().map(|k| r[k].as_u64().unwrap_or(0)).sum::<u64>();
    let u = item.usage.entry(who).or_default();
    u.tokens += tokens;
    if let Some(c) = r["cost_usd"].as_f64() {
        u.cost += c;
        u.priced = true;
        if let Some(t) = ts_ms(ts(r)) {
            *item.cost_days.entry(t.div_euclid(86_400_000)).or_default() += c;
        }
    }
}

fn outcome(log: &[Value], last: Option<i64>) -> Outcome {
    let mut o = Outcome { last, ..Default::default() };
    let (mut started, mut merged, mut failed, mut redone, mut remade) = (HashSet::new(), HashSet::new(), HashSet::new(), HashSet::new(), HashSet::new());
    for r in log {
        match (event(r), r["feature"].as_str()) {
            // attempt numbers start again on a resume, and a build that a usage limit cut off is the same attempt again
            (Some("spawn"), Some(f)) => {
                started.insert(f);
                if failed.contains(f) || r["attempt"].as_u64() > Some(1) { redone.insert(f); }
            }
            (Some("merged"), Some(f)) => { started.insert(f); merged.insert(f); }
            (Some("feature_failed"), Some(f)) => { failed.insert(f); }
            (Some("merge_conflict"), Some(f)) => { redone.insert(f); }
            (Some("replan"), Some(f)) => {
                redone.insert(f);
                remade.extend(r["into"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|n| *n != f));
            }
            (Some("question" | "readiness_override" | "secret_override"), _) => o.helped = true,
            (Some("usage"), _) => o.estimated |= r["cost_usd"].is_number() && r["cost_estimated"] == true,
            _ => {}
        }
    }
    o.merged = merged.len() as u64;
    o.first_time = merged.iter().filter(|f| !redone.contains(*f) && !remade.contains(*f)).count() as u64;
    o.started = started.difference(&remade).count() as u64;
    o.redone = started.difference(&remade).filter(|f| redone.contains(*f)).count() as u64;
    o
}

/// The results of one period's runs.
#[derive(Default)]
struct Period {
    cost: f64,
    cost_merged: u64,   // what merged in the runs with a cost
    unpriced: u64,
    ended: u64,
    alone: u64,
    sum: Outcome,
}

impl Period {
    fn add(&mut self, item: &Item, done: bool) {
        let o = &item.outcome;
        if item.usage.values().any(|u| u.priced) {
            self.cost += item.usage.values().map(|u| u.cost).sum::<f64>();
            self.cost_merged += o.merged;
        } else {
            self.unpriced += 1;
        }
        self.ended += 1;
        self.alone += u64::from(done && !o.helped);
        self.sum.estimated |= o.estimated;
        self.sum.merged += o.merged;
        self.sum.first_time += o.first_time;
        self.sum.started += o.started;
        self.sum.redone += o.redone;
    }

    fn json(&self) -> Value {
        let o = &self.sum;
        json!({ "perMerged": per(self.cost_merged, self.cost), "estimated": o.estimated, "unpriced": self.unpriced,
                "merged": o.merged, "firstTime": o.first_time, "started": o.started, "redone": o.redone,
                "ended": self.ended, "alone": self.alone })
    }
}

fn run_item(log: &[Value], cfg: &Value) -> Item {
    let s = |k: &str| cfg[k].as_str().unwrap_or("").to_string();
    let builder = (s("engine"), s("model"));
    let planner = (s("engine"), if s("plan_model").is_empty() { s("model") } else { s("plan_model") });
    let reviewer = if s("validator_engine").is_empty() { builder.clone() } else { (s("validator_engine"), s("validator_model")) };
    let times: Vec<i64> = log.iter().filter_map(|r| ts_ms(ts(r))).collect();
    let mut item = Item { outcome: outcome(log, times.iter().max().map(|t| t.div_euclid(86_400_000))), ..Default::default() };
    if let (Some(lo), Some(hi)) = (times.iter().min(), times.iter().max()) {
        item.active_ms = hi - lo;
        item.days.push(lo.div_euclid(86_400_000));
    }
    let mut reviewing: HashSet<&str> = HashSet::new();
    for r in log {
        let feature = r["feature"].as_str();
        match (event(r), feature) {
            (Some("usage"), None) => add_use(&mut item, planner.clone(), r),
            (Some("usage"), Some(f)) => add_use(&mut item, if reviewing.contains(f) { reviewer.clone() } else { builder.clone() }, r),
            (Some("handoff"), Some(f)) => { reviewing.insert(f); }
            (Some("spawn" | "worker_start"), Some(f)) => { reviewing.remove(f); }
            (Some("tool_call"), _) => count_tool(&mut item, r),
            _ => {}
        }
    }
    item
}

/// How many records a chat starts with that are its parent's: a fork or a "before rewind" copy holds `parent_at` of
/// them, which the parent counts: while it is there, and in `deleted` (deleted_in) after its delete.
fn inherited(dir: &Path, meta: &Value, deleted: &[Value]) -> usize {
    let parent = meta["parent"].as_str().filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric()));
    match (parent, dir.parent()) {
        (Some(p), Some(root)) if root.join(p).join("meta.json").is_file()
            || deleted.iter().any(|d| d["kind"] == "chat" && d["id"] == p) => meta["parent_at"].as_u64().unwrap_or(0) as usize,
        _ => 0,
    }
}

fn chat_item(messages: &[Value], meta: &Value) -> Item {
    let who = (meta["engine"].as_str().unwrap_or("").to_string(), meta["model"].as_str().unwrap_or("").to_string());
    let mut item = Item::default();
    let mut started: Option<i64> = None;
    for m in messages {
        match event(m) {
            Some("user") => {
                started = ts_ms(ts(m));
                count_slash(&mut item, m["text"].as_str().unwrap_or(""));
            }
            Some("tool_call") => count_tool(&mut item, m),
            Some("turn_done") => {
                if let (Some(a), Some(b)) = (started.take(), ts_ms(ts(m))) {
                    item.active_ms += (b - a).max(0);
                    item.days.push(a.div_euclid(86_400_000));
                }
            }
            Some("usage") => add_use(&mut item, who.clone(), m),
            _ => {}
        }
    }
    item
}

// ---------- deleted runs and chats: what they added up to stays in the totals ----------

/// `<state>/deleted-stats.jsonl`: one line per deleted run or chat, with its item.
fn deleted_file(state: &Path) -> PathBuf {
    state.join("deleted-stats.jsonl")
}

fn item_json(i: &Item) -> Value {
    json!({
        "activeMs": i.active_ms, "days": i.days,
        "usage": i.usage.iter().map(|((e, m), u)| json!([e, m, u.tokens, u.cost, u.priced])).collect::<Vec<_>>(),
        "costDays": i.cost_days.iter().map(|(d, c)| json!([d, c])).collect::<Vec<_>>(),
        "tools": i.tools, "outcome": i.outcome,
    })
}

fn item_from(v: &Value) -> Item {
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    Item {
        active_ms: v["activeMs"].as_i64().unwrap_or(0),
        days: list("days").iter().filter_map(Value::as_i64).collect(),
        usage: list("usage").iter().filter_map(|u| Some(((u[0].as_str()?.to_string(), u[1].as_str()?.to_string()),
            Use { tokens: u[2].as_u64()?, cost: u[3].as_f64()?, priced: u[4].as_bool()? }))).collect(),
        cost_days: list("costDays").iter().filter_map(|x| Some((x[0].as_i64()?, x[1].as_f64()?))).collect(),
        tools: v["tools"].as_object().map(|o| o.iter().filter_map(|(k, n)| Some((k.clone(), n.as_u64()?))).collect()).unwrap_or_default(),
        outcome: Outcome::deserialize(&v["outcome"]).unwrap_or_default(),
    }
}

fn remember(state: &Path, line: Value) {
    use std::io::Write;
    let _ = fs::OpenOptions::new().create(true).append(true).open(deleted_file(state))
        .and_then(|mut f| writeln!(f, "{line}"));
}

/// Before a run is deleted: keep what it added up to (its project `repo`, status, pull request, validated features and item).
pub(crate) fn remember_run(state: &Path, repo: &str, space: &Path) {
    let cfg = read_json(&space.join("space.json")).unwrap_or(json!({}));
    let item = with_log(space, |_, log| run_item(log, &cfg));
    let (status, pr, done) = all_runs(repo).into_iter().find(|r| Path::new(&r.space) == space).map(|r| (r.status, r.pr, r.done)).unwrap_or_default();
    remember(state, json!({ "kind": "run", "repo": repo, "status": status, "pr": pr, "done": done, "item": item_json(&item) }));
}

/// Before a chat is deleted: keep what it added up to (its own records, not a parent's).
pub(crate) fn remember_chat(state: &Path, dir: &Path) {
    let Some(meta) = read_json(&dir.join("meta.json")) else { return };
    let item = chat_item(read_messages(dir).get(inherited(dir, &meta, &deleted_in(state))..).unwrap_or(&[]), &meta);
    remember(state, json!({ "kind": "chat", "id": dir.file_name().unwrap_or_default().to_string_lossy(), "item": item_json(&item) }));
}

fn deleted_in(state: &Path) -> Vec<Value> {
    fs::read_to_string(deleted_file(state)).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// How many, and the average cost of one (null when none).
fn per(count: u64, cost: f64) -> Value {
    json!({ "count": count, "costUsd": if count > 0 { json!((cost / count as f64 * 1e6).round() / 1e6) } else { Value::Null } })
}

fn money(u: &Use) -> Value {
    if u.priced { json!((u.cost * 1e6).round() / 1e6) } else { Value::Null }
}

/// A pull request's web link and nothing else (`https://<host>/<owner>/<repo>/pull/<n>`): only such a link reaches gh.
fn pr_link(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let parts: Vec<&str> = rest.split('/').collect();
    let word = |p: &str| !p.is_empty() && !p.starts_with('-') && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    parts.len() == 5 && parts[..3].iter().all(|p| word(p)) && parts[3] == "pull"
        && !parts[4].is_empty() && parts[4].len() <= 10 && parts[4].bytes().all(|b| b.is_ascii_digit())
}

/// Whether a pull request merged, from `ask` (gh's JSON with its state); None when that is not known. A merged or closed
/// one's answer is kept while the app runs and gh is not asked again (on disk only merged ones: `keep_final`).
fn pr_merged_with(url: &str, cache: &Mutex<HashMap<String, bool>>, ask: impl FnOnce() -> Option<String>) -> Option<bool> {
    if !pr_link(url) {
        return None;
    }
    if let Some(&m) = cache.lock().unwrap().get(url) {
        return Some(m);
    }
    let state = serde_json::from_str::<Value>(&ask()?).ok()?["state"].as_str()?.to_string();
    let merged = state == "MERGED";
    if state != "OPEN" {
        cache.lock().unwrap().insert(url.to_string(), merged);
    }
    Some(merged)
}

/// `host/owner/repo` of a git remote URL (https, ssh or scp-like `git@host:owner/repo`), lowercase and without `.git`.
fn remote_slug(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or_else(|| url.split_once('@').map_or(url, |(_, r)| r).replacen(':', "/", 1), |(_, r)| r.to_string());
    let rest = rest.rsplit_once('@').map_or(rest.as_str(), |(_, r)| r).trim_end_matches('/');
    let parts: Vec<&str> = rest.split('/').collect();
    let [host, owner, name] = parts[..] else { return None };
    let host = host.split(':').next().unwrap_or(host);   // ssh://host:22/…
    Some(format!("{host}/{owner}/{}", name.trim_end_matches(".git")).to_lowercase())
}

/// Whether a pull request link is of one of the repo's own remotes: a link the run folder holds could name any host,
/// and gh is sent only to the repo's own.
fn own_pr(url: &str, remotes: &[String]) -> bool {
    let Some(slug) = url.strip_prefix("https://").and_then(|r| r.rsplit_once("/pull/")).map(|(s, _)| s.to_lowercase()) else { return false };
    remotes.iter().filter_map(|r| remote_slug(r)).any(|r| r == slug)
}

/// The merged answers of earlier loads, in `<state>/pr-final.json`, so a new start of the app does not ask gh about
/// them again. Only merged: a closed one can be reopened and merged, so it is asked again after a restart. Only pull
/// request links with true are taken from the file.
fn load_final(file: &Path) -> HashMap<String, bool> {
    read_json(file).and_then(|v| v.as_object().cloned()).into_iter().flatten()
        .filter(|(url, m)| m.as_bool() == Some(true) && pr_link(url)).map(|(url, _)| (url, true)).collect()
}

fn keep_final(cache: &Mutex<HashMap<String, bool>>, file: &Path) {
    let all = json!(cache.lock().unwrap().iter().filter(|(_, m)| **m).collect::<HashMap<_, _>>());
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = super::unread::write_replace(&file.with_extension("json.tmp"), file, all.to_string().as_bytes());
}

fn final_file() -> PathBuf {
    state_dir().join("pr-final.json")
}

static PR_FINAL: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(|| Mutex::new(load_final(&final_file())));

/// `f`'s answer if it comes before `end`, else None. A hung call is left to finish on its own thread.
fn within<T: Send + 'static>(end: Instant, f: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    let left = end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let _ = tx.send(f()); });
    rx.recv_timeout(left).ok().flatten()
}

/// Asks gh, in the run's repo, whether its pull request merged: only for a pull request of the repo's own remotes, and
/// only until `end` (one Stats load's time for gh): later ones are unknown.
// shortcut: one gh call per open PR on each Stats load; batch them into one gh search if that gets slow
fn pr_merged(repo: &str, url: &str, end: Instant) -> Option<bool> {
    if let Some(&m) = PR_FINAL.lock().unwrap().get(url) {
        return Some(m);
    }
    let mut git = std::process::Command::new("git");
    git.args(["-C", repo, "config", "--get-regexp", r"^remote\..*\.url$"]);
    let out = crate::wsl::inside(git).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).no_grants().output().ok()?;
    let remotes: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.split_once(' ').map(|(_, u)| u.to_string())).collect();
    if !own_pr(url, &remotes) {
        return None;
    }
    let (dir, link) = (PathBuf::from(repo), url.to_string());
    let known = PR_FINAL.lock().unwrap().len();
    let merged = pr_merged_with(url, &PR_FINAL, || within(end, move || super::reviews::gh(&dir, &["pr", "view", &link, "--json", "state"], None).ok()));
    if PR_FINAL.lock().unwrap().len() > known {
        keep_final(&PR_FINAL, &final_file());
    }
    merged
}

/// Every number of the page, with `today` as days since 1970 (UTC).
/// shortcut: days are UTC days, so late-evening work west of UTC counts for the next day; use the local offset if that matters.
#[cfg(test)]
fn stats_in(state: &Path, chats: &Path, today: i64) -> Value {
    stats_in_with(state, chats, today, &[], &[], &|_, _| None)
}

/// `connectors` and `skills`: the configured and installed ones, so the never used are listed too. `merged`: whether a
/// run's pull request (repo, link) merged, None when not known.
fn stats_in_with(state: &Path, chats: &Path, today: i64, connectors: &[String], skills: &[String],
                 merged: &dyn Fn(&str, &str) -> Option<bool>) -> Value {
    let mut total = Item::default();
    let (mut runs, mut done, mut failed) = (0u64, 0u64, 0u64);
    let mut longest: Option<Value> = None;
    let mut longest_ms = -1;
    let mut per_project: Vec<Value> = Vec::new();
    let mut run_days: Vec<i64> = Vec::new();
    let mut repos = HashSet::new();
    // what a merged pull request and a validated feature cost, from the priced runs that made them
    let (mut prs, mut pr_cost, mut feats, mut feat_cost) = (0u64, 0f64, 0u64, 0f64);
    let (mut opened, mut unknown) = (0u64, 0u64);
    let (mut now, mut before) = (Period::default(), Period::default());
    let mut ended = |item: &Item, status: &str| {
        let ago = item.outcome.last.map(|d| today - d).filter(|_| matches!(status, "done" | "failed" | "stopped"));
        match ago {
            Some(0..30) => now.add(item, status == "done"),
            Some(30..60) => before.add(item, status == "done"),
            _ => {}
        }
    };
    let mut made = |repo: &str, pr: &str, validated: u64, item: &Item| {
        if item.usage.values().any(|u| u.priced) {
            let cost: f64 = item.usage.values().map(|u| u.cost).sum();
            if !pr.is_empty() {
                opened += 1;
                match merged(repo, pr) {
                    Some(true) => { prs += 1; pr_cost += cost; }
                    Some(false) => {}
                    None => unknown += 1,
                }
            }
            if validated > 0 { feats += validated; feat_cost += cost; }
        }
    };
    let merge = |into: &mut Item, item: &Item| {
        into.active_ms += item.active_ms;
        for (d, c) in &item.cost_days {
            *into.cost_days.entry(*d).or_default() += c;
        }
        for (k, n) in &item.tools {
            *into.tools.entry(k.clone()).or_default() += n;
        }
        for (k, u) in &item.usage {
            let t = into.usage.entry(k.clone()).or_default();
            t.tokens += u.tokens;
            t.cost += u.cost;
            t.priced |= u.priced;
        }
    };
    let deleted = deleted_in(state);
    for p in projects::load_or_empty(state) {
        let (Some(name), Some(repo)) = (p["name"].as_str(), p["repo"].as_str()) else { continue };
        if !repos.insert(repo.to_string()) {
            continue;
        }
        let mut proj = Item::default();
        let mut count = 0u64;
        for run in all_runs(repo) {
            let space = PathBuf::from(&run.space);
            let item = cached(&RUNS, &space, log_size(&space), || {
                let cfg = read_json(&space.join("space.json")).unwrap_or(json!({}));
                with_log(&space, |_, log| run_item(log, &cfg))
            });
            count += 1;
            done += u64::from(run.status == "done");
            failed += u64::from(run.status == "failed");
            if item.active_ms > longest_ms {
                longest_ms = item.active_ms;
                longest = Some(json!({ "name": run.name, "project": name, "space": run.space, "ms": item.active_ms }));
            }
            run_days.extend(&item.days);
            ended(&item, &run.status);
            made(repo, &run.pr, run.done as u64, &item);
            merge(&mut proj, &item);
        }
        for d in deleted.iter().filter(|d| d["kind"] == "run" && d["repo"] == repo) {
            let item = item_from(&d["item"]);
            count += 1;
            done += u64::from(d["status"] == "done");
            failed += u64::from(d["status"] == "failed");
            run_days.extend(&item.days);
            ended(&item, d["status"].as_str().unwrap_or(""));
            made(repo, d["pr"].as_str().unwrap_or(""), d["done"].as_u64().unwrap_or(0), &item);
            merge(&mut proj, &item);
        }
        runs += count;
        let cost = proj.usage.values().fold(Use::default(), |a, u| Use { tokens: a.tokens + u.tokens, cost: a.cost + u.cost, priced: a.priced || u.priced });
        per_project.push(json!({ "name": name, "runs": count, "activeMs": proj.active_ms, "tokens": cost.tokens, "costUsd": money(&cost) }));
        merge(&mut total, &proj);
    }
    // deleted runs of a project no longer in the list still count in the totals
    for d in deleted.iter().filter(|d| d["kind"] == "run" && !d["repo"].as_str().is_some_and(|r| repos.contains(r))) {
        let item = item_from(&d["item"]);
        runs += 1;
        done += u64::from(d["status"] == "done");
        failed += u64::from(d["status"] == "failed");
        run_days.extend(&item.days);
        ended(&item, d["status"].as_str().unwrap_or(""));
        made(d["repo"].as_str().unwrap_or(""), d["pr"].as_str().unwrap_or(""), d["done"].as_u64().unwrap_or(0), &item);
        merge(&mut total, &item);
    }
    let (mut chat_count, mut turns) = (0u64, 0u64);
    let mut turn_days: Vec<i64> = Vec::new();
    for d in deleted.iter().filter(|d| d["kind"] == "chat") {
        let item = item_from(&d["item"]);
        chat_count += 1;
        turns += item.days.len() as u64;
        turn_days.extend(&item.days);
        merge(&mut total, &item);
    }
    for e in fs::read_dir(chats).into_iter().flatten().flatten() {
        let dir = e.path();
        let Some(meta) = read_json(&dir.join("meta.json")) else { continue };
        let file = dir.join("messages.jsonl");
        let size = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        let from = inherited(&dir, &meta, &deleted);   // in the key too: it changes when the parent goes uncounted
        let item = cached(&CHATS, &file, size | (from as u64) << 48, || chat_item(read_messages(&dir).get(from..).unwrap_or(&[]), &meta));
        chat_count += 1;
        turns += item.days.len() as u64;
        turn_days.extend(&item.days);
        merge(&mut total, &item);
    }
    per_project.sort_by(|a, b| b["runs"].as_u64().cmp(&a["runs"].as_u64()).then(b["activeMs"].as_i64().cmp(&a["activeMs"].as_i64())));
    per_project.truncate(5);
    let mut models: Vec<Value> = total.usage.iter()
        .map(|((engine, model), u)| json!({ "engine": engine, "model": model, "tokens": u.tokens, "costUsd": money(u) }))
        .collect();
    models.sort_by(|a, b| b["tokens"].as_u64().cmp(&a["tokens"].as_u64()));
    let all = total.usage.values().fold(Use::default(), |a, u| Use { tokens: a.tokens + u.tokens, cost: a.cost + u.cost, priced: a.priced || u.priced });
    let days: Vec<Value> = (today - 364..=today).map(|d| {
        let (y, m, dd) = civil_from_days(d);
        json!({ "day": format!("{y:04}-{m:02}-{dd:02}"),
                "runs": run_days.iter().filter(|x| **x == d).count(), "turns": turn_days.iter().filter(|x| **x == d).count() })
    }).collect();
    let mut per_pr = per(prs, pr_cost);
    per_pr["opened"] = json!(opened);
    per_pr["unknown"] = json!(unknown);
    json!({
        "runs": runs, "done": done, "failed": failed, "chats": chat_count, "turns": turns,
        "activeMs": total.active_ms, "tokens": all.tokens, "costUsd": money(&all),
        "models": models, "longest": longest, "projects": per_project, "days": days,
        "perPr": per_pr, "perFeature": per(feats, feat_cost), "tools": tool_report(&total.tools, connectors, skills),
        "results": { "now": now.json(), "before": before.json() },
        "costDays": (today - 29..=today).map(|d| {
            let (y, m, dd) = civil_from_days(d);
            json!({ "day": format!("{y:04}-{m:02}-{dd:02}"), "costUsd": (total.cost_days.get(&d).copied().unwrap_or(0.0) * 1e6).round() / 1e6 })
        }).collect::<Vec<_>>(),
    })
}

/// The compares (`practorum compare`), newest first: per cohort, each side's engine and model, status, validated
/// features of all (pass rate), cost (when priced) and wall time.
fn compares_in(state: &Path) -> Vec<Value> {
    let mut by: BTreeMap<String, (String, Vec<Value>)> = BTreeMap::new();
    let mut repos = HashSet::new();
    for p in projects::load_or_empty(state) {
        let (Some(name), Some(repo)) = (p["name"].as_str(), p["repo"].as_str()) else { continue };
        if !repos.insert(repo.to_string()) {
            continue;
        }
        for run in all_runs(repo) {
            let space = PathBuf::from(&run.space);
            let cfg = read_json(&space.join("space.json")).unwrap_or(json!({}));
            let (Some(id), Some(side)) = (cfg["cohort"]["id"].as_str(), cfg["cohort"]["side"].as_str()) else { continue };
            if id.is_empty() || id.len() > 40 || !matches!(side, "a" | "b") {
                continue;
            }
            let item = cached(&RUNS, &space, log_size(&space), || with_log(&space, |_, log| run_item(log, &cfg)));
            let feats = read_json(&space.join("documents/features.json")).and_then(|d| d["features"].as_array().cloned()).unwrap_or_default();
            let validated = feats.iter().filter(|f| f["status"] == "validated").count();
            let priced = item.usage.values().any(|u| u.priced);
            let cost: f64 = item.usage.values().map(|u| u.cost).sum();
            let s = |k: &str| cfg[k].as_str().unwrap_or("").to_string();
            by.entry(id.to_string()).or_insert_with(|| (name.to_string(), vec![])).1.push(json!({
                "side": side, "engine": s("engine"), "model": s("model"), "space": run.space, "name": run.name, "status": run.status,
                "validated": validated, "features": feats.len(),
                "passRate": if feats.is_empty() { Value::Null } else { json!(validated as f64 / feats.len() as f64) },
                "costUsd": if priced { json!(cost) } else { Value::Null }, "ms": item.active_ms,
            }));
        }
    }
    by.into_iter().rev().map(|(id, (project, mut sides))| {
        sides.sort_by(|a, b| a["side"].as_str().cmp(&b["side"].as_str()));
        json!({"id": id, "project": project, "sides": sides})
    }).collect()
}

#[tauri::command(async)]
pub fn compare_runs() -> Vec<Value> {
    compares_in(&state_dir())
}

#[tauri::command(async)]
pub fn read_stats() -> Value {
    let end = Instant::now() + Duration::from_secs(10);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    // read as files: the connectors' secrets stay where they are
    let connectors: Vec<String> = read_json(&super::connectors::store().0).and_then(|c| c["mcpServers"].as_object().map(|m| m.keys().cloned().collect())).unwrap_or_default();
    let skills: Vec<String> = super::skills::list_skills(None)["skills"].as_array().into_iter().flatten()
        .filter_map(|s| s["name"].as_str().map(str::to_string)).collect();
    stats_in_with(&state_dir(), &chats_root(), now.div_euclid(86_400), &connectors, &skills,
                  &|repo, url| pr_merged(repo, url, end))
}

// ---------- plan limits ----------
//
// Codex writes its plan's rate limits (used percent per window, and when each resets) into the session files it keeps
// in ~/.codex/sessions/<year>/<month>/<day>/rollout-*.jsonl. The newest one has the latest numbers.
// Claude prints a `rate_limit_event` in its stream-json output; the engine keeps the newest one's windows in the state.

/// The newest rollout file: the newest folder at each level, then the newest file there.
fn newest_rollout(codex: &Path) -> Option<PathBuf> {
    let mut dir = codex.join("sessions");
    for _ in 0..3 {
        let mut subs: Vec<PathBuf> = fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        subs.sort();
        dir = subs.pop()?;
    }
    fs::read_dir(&dir).ok()?.flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl")))
        .max_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key).or_else(|| m.values().find_map(|x| find_key(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

/// Each window of the Codex plan: {engine, window ("5h", "weekly", …), used percent, resets_at (unix seconds)}.
fn codex_limits(codex: &Path, now: i64) -> Vec<Value> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Some(file) = newest_rollout(codex) else { return vec![] };
    let mut text = String::new();
    if let Ok(mut f) = fs::File::open(&file) {
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(1 << 20)));   // the end is enough: the last record counts
        let mut bytes = Vec::new();
        let _ = f.read_to_end(&mut bytes);
        text = String::from_utf8_lossy(&bytes).into_owned();
    }
    for line in text.lines().rev().filter(|l| l.contains("\"rate_limits\"")) {
        let Some(rec) = serde_json::from_str::<Value>(line).ok() else { continue };
        let Some(limits) = find_key(&rec, "rate_limits").filter(|l| l.is_object()) else { continue };
        // a relative reset counts from when the record was written, not from now
        let at = rec["timestamp"].as_str().and_then(ts_ms).map_or(now, |ms| ms / 1000);
        return ["primary", "secondary"].iter().filter_map(|k| {
            let w = &limits[*k];
            let used = w["used_percent"].as_f64()?;
            let mins = w["window_minutes"].as_i64().unwrap_or(0);
            let window = match mins { 300 => "5h".to_string(), 10080 => "weekly".to_string(), m if m > 0 && m % 60 == 0 => format!("{}h", m / 60), m => format!("{m}m") };
            let resets = w["resets_at"].as_i64().or_else(|| w["resets_in_seconds"].as_i64().map(|s| at + s));
            if resets.is_some_and(|r| r <= now) {
                return None;   // reset since: its number is from before the reset
            }
            Some(json!({ "engine": "codex", "window": window, "used": used, "resets_at": resets }))
        }).collect();
    }
    vec![]
}

/// Each window of the Claude plan, from `<state>/plan-limits/claude.json` (the engine saves the newest `rate_limit_event`
/// of claude's stream there). A window whose reset has passed is left out: its number is from before the reset.
fn claude_limits(state: &Path, now: i64) -> Vec<Value> {
    let Some(saved) = read_json(&state.join("plan-limits").join("claude.json")) else { return vec![] };
    saved["windows"].as_array().into_iter().flatten().filter_map(|w| {
        let window = w["window"].as_str().filter(|n| n.len() <= 40 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '_'))?;
        let used = w["used"].as_f64().filter(|u| (0.0..=150.0).contains(u))?;
        let resets = w["resets_at"].as_i64();
        if resets.is_some_and(|r| r <= now) {
            return None;
        }
        Some(json!({ "engine": "claude-code", "window": window, "used": used, "resets_at": resets }))
    }).collect()
}

/// How much of each plan window the engines have used (Stats → Plan limits).
#[tauri::command(async)]
pub fn plan_limits() -> Vec<Value> {
    let codex = std::env::var("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|_| crate::wsl::home().join(".codex"));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut all = claude_limits(&state_dir(), now);
    all.extend(codex_limits(&codex, now));
    all
}

/// One row per run (of every project) and per chat, for the All sessions page: its status, project,
/// engine, last change (unix ms) and cost (null when nothing was priced). Uses the same caches as the stats.
fn sessions_in(state: &Path, chats: &Path) -> Vec<Value> {
    let total = |item: &Item| item.usage.values().fold(Use::default(), |a, u| Use { tokens: a.tokens + u.tokens, cost: a.cost + u.cost, priced: a.priced || u.priced });
    let projects = projects::load_or_empty(state);
    let deleted = deleted_in(state);
    let mut rows = Vec::new();
    let mut repos = HashSet::new();
    for p in &projects {
        let (Some(name), Some(repo)) = (p["name"].as_str(), p["repo"].as_str()) else { continue };
        if !repos.insert(repo.to_string()) {
            continue;
        }
        for run in all_runs(repo) {
            let space = PathBuf::from(&run.space);
            let cfg = read_json(&space.join("space.json")).unwrap_or(json!({}));
            let item = cached(&RUNS, &space, log_size(&space), || with_log(&space, |_, log| run_item(log, &cfg)));
            rows.push(json!({ "kind": "run", "id": run.space, "title": run.name, "status": run.status, "project": name,
                              "engine": cfg["engine"].as_str().unwrap_or(""), "updated": run.modified * 1000,
                              "costUsd": money(&total(&item)), "features": run.features, "done": run.done }));
        }
    }
    for e in fs::read_dir(chats).into_iter().flatten().flatten() {
        let dir = e.path();
        let Some(meta) = read_json(&dir.join("meta.json")) else { continue };
        let file = dir.join("messages.jsonl");
        let size = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        let from = inherited(&dir, &meta, &deleted);   // in the key too: it changes when the parent goes uncounted
        let item = cached(&CHATS, &file, size | (from as u64) << 48, || chat_item(read_messages(&dir).get(from..).unwrap_or(&[]), &meta));
        let cwd = meta["cwd"].as_str().unwrap_or("");
        let project = projects.iter().find(|p| !cwd.is_empty() && p["repo"].as_str() == Some(cwd)).and_then(|p| p["name"].as_str()).unwrap_or("");
        let running = super::read_pid(&dir.join("chat.pid")).is_some_and(super::engine_alive) && super::chat_state(&dir).1;
        let status = if running { "running" } else if meta["archived"] == true { "archived" } else { "idle" };
        rows.push(json!({ "kind": "chat", "id": e.file_name().to_string_lossy(), "title": meta["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("chat"),
                          "status": status, "project": project, "engine": meta["engine"].as_str().unwrap_or(""),
                          "updated": super::dir_mtime(&file) * 1000, "costUsd": money(&total(&item)) }));
    }
    rows.sort_by(|a, b| b["updated"].as_u64().cmp(&a["updated"].as_u64()));
    rows
}

#[tauri::command(async)]
pub fn list_sessions() -> Vec<Value> {
    let mut rows = sessions_in(&state_dir(), &chats_root());
    rows.extend(crate::sync::sessions());   // the runs of the user's other computers, to look at only
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("practorum-stats-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn lines(records: &[Value]) -> String {
        records.iter().map(|r| format!("{r}\n")).collect()
    }

    /// `<repo>/.practorum/<run>` with space.json and its records in two sessions (orchestrator, worker).
    fn run(repo: &Path, name: &str, cfg: Value, orch: &[Value], worker: &[Value]) -> PathBuf {
        let space = repo.join(".practorum").join(name);
        for (sid, recs) in [("orch", orch), ("w1", worker)] {
            fs::create_dir_all(space.join("sessions").join(sid)).unwrap();
            fs::write(space.join("sessions").join(sid).join("records.jsonl"), lines(recs)).unwrap();
        }
        fs::write(space.join("space.json"), cfg.to_string()).unwrap();
        space
    }

    fn usage(t: &str, feature: Option<&str>, tokens: u64, cost: Option<f64>) -> Value {
        let mut r = json!({"ts": t, "event": "usage", "input_tokens": tokens, "cached_tokens": 0, "output_tokens": 0});
        if let Some(f) = feature { r["feature"] = json!(f); }
        if let Some(c) = cost { r["cost_usd"] = json!(c); }
        r
    }

    #[test]
    fn dates_round_trip_and_record_times_parse() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 11)), (2026, 12, 11));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(ts_ms("1970-01-02T00:00:01.500Z"), Some(86_401_500));
        assert_eq!(ts_ms("1970-01-01T00:01:00Z"), Some(60_000));
        assert_eq!(ts_ms(""), None);
        assert_eq!(ts_ms("yesterday"), None);
    }

    #[test]
    fn a_deleted_run_and_chat_still_count_in_the_totals() {
        let root = tmp("deleted");
        let (state, chats, a) = (root.join("state"), root.join("chats"), root.join("a"));
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "alpha", "repo": a.to_string_lossy(), "defaults": {}}]}).to_string()).unwrap();
        let space = run(&a, "run-1", json!({"engine": "claude-code", "model": "m1"}), &[
            json!({"ts": "2026-12-10T10:00:00Z", "event": "plan_start"}),
            usage("2026-12-10T10:00:10Z", None, 1000, Some(0.5)),
            json!({"ts": "2026-12-10T10:01:00Z", "event": "tool_call", "tool": "Read"}),
            json!({"ts": "2026-12-10T10:01:30Z", "event": "run_done"})], &[]);
        let c = chats.join("c1");
        fs::create_dir_all(&c).unwrap();
        fs::write(c.join("meta.json"), json!({"id": "c1", "engine": "codex", "model": "gpt"}).to_string()).unwrap();
        fs::write(c.join("messages.jsonl"), lines(&[
            json!({"ts": "2026-12-11T09:00:00Z", "event": "user", "text": "hi"}),
            usage("2026-12-11T09:00:30Z", None, 50, Some(0.1)),
            json!({"ts": "2026-12-11T09:01:00Z", "event": "turn_done"})])).unwrap();
        let today = days_from_civil(2026, 12, 11);
        let before = stats_in(&state, &chats, today);
        remember_run(&state, &a.to_string_lossy(), &space);
        remember_chat(&state, &c);
        fs::remove_dir_all(&space).unwrap();
        fs::remove_dir_all(&c).unwrap();
        let after = stats_in(&state, &chats, today);
        for k in ["runs", "done", "chats", "turns", "activeMs", "tokens", "costUsd", "models", "projects", "days", "costDays", "tools"] {
            assert_eq!(before[k], after[k], "{k}");
        }
        assert_eq!((after["runs"].as_u64(), after["chats"].as_u64(), after["costUsd"].as_f64()), (Some(1), Some(1), Some(0.6)));
    }

    #[test]
    fn stats_add_up_runs_and_chats_across_projects() {
        let root = tmp("all");
        let (state, chats) = (root.join("state"), root.join("chats"));
        let (a, b) = (root.join("a"), root.join("b"));
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("projects.json"), json!({"projects": [
            {"name": "alpha", "repo": a.to_string_lossy(), "defaults": {}},
            {"name": "beta", "repo": b.to_string_lossy(), "defaults": {}},
            {"name": "alpha again", "repo": a.to_string_lossy(), "defaults": {}}]}).to_string()).unwrap();
        let cfg = json!({"engine": "claude-code", "model": "m1", "plan_model": "big", "validator_engine": "codex", "validator_model": ""});
        // alpha: a done run of 90 s with plan, build and review usage, and a failed run of 10 s
        run(&a, "run-1", cfg.clone(), &[
            json!({"ts": "2026-12-10T10:00:00.000Z", "event": "plan_start"}),
            usage("2026-12-10T10:00:10.000Z", None, 1000, Some(0.5)),
            json!({"ts": "2026-12-10T10:01:30.000Z", "event": "run_done"})], &[
            json!({"ts": "2026-12-10T10:00:20.000Z", "event": "worker_start", "feature": "f1"}),
            usage("2026-12-10T10:00:30.000Z", Some("f1"), 200, Some(0.25)),
            json!({"ts": "2026-12-10T10:00:40.000Z", "event": "handoff", "feature": "f1"}),
            usage("2026-12-10T10:00:50.000Z", Some("f1"), 30, None),
            json!({"ts": "2026-12-10T10:01:00.000Z", "event": "worker_start", "feature": "f1"}),
            usage("2026-12-10T10:01:10.000Z", Some("f1"), 5, Some(0.25))]);
        fs::create_dir_all(a.join(".practorum/run-1/documents")).unwrap();
        fs::write(a.join(".practorum/run-1/documents/features.json"), r#"{"features":[{"status":"validated"},{"status":"building"},{"status":"validated"}]}"#).unwrap();
        run(&a, "run-2", cfg.clone(), &[
            json!({"ts": "2026-12-09T08:00:00Z", "event": "plan_start"}),
            json!({"ts": "2026-12-09T08:00:10Z", "event": "run_failed", "reason": "x"})], &[]);
        // beta: one done run of 5 s on another day, fake engine, no usage
        run(&b, "run-9", json!({"engine": "fake"}), &[
            json!({"ts": "2026-11-01T00:00:00Z", "event": "plan_start"}),
            json!({"ts": "2026-11-01T00:00:05Z", "event": "run_done"})], &[]);
        // a chat with two turns (60 s + 30 s) and one priced usage
        let c = chats.join("c1");
        fs::create_dir_all(&c).unwrap();
        fs::write(c.join("meta.json"), json!({"id": "c1", "engine": "codex", "model": "gpt"}).to_string()).unwrap();
        fs::write(c.join("messages.jsonl"), lines(&[
            json!({"event": "turn_start"}),
            json!({"ts": "2026-12-11T09:00:00Z", "event": "user", "text": "hi"}),
            usage("2026-12-11T09:00:30Z", None, 50, Some(0.1)),
            json!({"ts": "2026-12-11T09:01:00Z", "event": "turn_done"}),
            json!({"ts": "2026-12-10T09:00:00Z", "event": "user", "text": "again"}),
            json!({"ts": "2026-12-10T09:00:30Z", "event": "turn_done"})])).unwrap();
        fs::create_dir_all(chats.join("not-a-chat")).unwrap();

        let today = days_from_civil(2026, 12, 11);
        let s = stats_in(&state, &chats, today);
        assert_eq!((s["runs"].as_u64(), s["done"].as_u64(), s["failed"].as_u64()), (Some(3), Some(2), Some(1)), "{s}");
        assert_eq!((s["chats"].as_u64(), s["turns"].as_u64()), (Some(1), Some(2)));
        assert_eq!(s["activeMs"], 90_000 + 10_000 + 5_000 + 60_000 + 30_000);
        assert_eq!(s["tokens"], 1000 + 200 + 30 + 5 + 50);
        assert_eq!(s["costUsd"], 1.1);
        let models: Vec<String> = s["models"].as_array().unwrap().iter()
            .map(|m| format!("{}/{}={}:{}", m["engine"].as_str().unwrap(), m["model"].as_str().unwrap(), m["tokens"], m["costUsd"])).collect();
        assert_eq!(models, ["claude-code/big=1000:0.5", "claude-code/m1=205:0.5", "codex/gpt=50:0.1", "codex/=30:null"]);
        assert_eq!(s["longest"]["name"], "run-1");
        assert_eq!(s["longest"]["project"], "alpha");
        assert_eq!(s["longest"]["ms"], 90_000);
        let projects: Vec<String> = s["projects"].as_array().unwrap().iter().map(|p| format!("{}:{}", p["name"].as_str().unwrap(), p["runs"])).collect();
        assert_eq!(projects, ["alpha:2", "beta:1"], "a repo saved twice counts once");
        let days = s["days"].as_array().unwrap();
        assert_eq!(days.len(), 365);
        assert_eq!(days[364], json!({"day": "2026-12-11", "runs": 0, "turns": 1}));
        assert_eq!(days[363], json!({"day": "2026-12-10", "runs": 1, "turns": 1}));
        assert_eq!(days[362], json!({"day": "2026-12-09", "runs": 1, "turns": 0}));
        assert_eq!(days[0]["day"], "2025-12-12");
        assert_eq!(days[364 - 40], json!({"day": "2026-11-01", "runs": 1, "turns": 0}), "the beta run of Nov 1 is within the year");

        // the All sessions rows: every run once, with its project, engine and cost; the chat with its own
        let rows = sessions_in(&state, &chats);
        let row = |id: &str| rows.iter().find(|r| r["id"].as_str().unwrap().ends_with(id)).unwrap().clone();
        assert_eq!(rows.len(), 4, "{rows:#?}");
        assert_eq!((row("run-1")["project"].as_str(), row("run-1")["engine"].as_str(), row("run-1")["costUsd"].as_f64()), (Some("alpha"), Some("claude-code"), Some(1.0)));
        assert_eq!((row("run-2")["status"].as_str(), row("run-2")["costUsd"].is_null()), (Some("failed"), true));
        assert_eq!((row("run-1")["features"].as_u64(), row("run-1")["done"].as_u64()), (Some(3), Some(2)), "a run's progress: features merged of all");
        assert_eq!((row("run-2")["features"].as_u64(), row("c1")["features"].as_u64()), (Some(0), None), "no plan yet: 0; a chat has none");
        assert_eq!((row("run-9")["project"].as_str(), row("run-9")["kind"].as_str()), (Some("beta"), Some("run")));
        assert_eq!((row("c1")["kind"].as_str(), row("c1")["status"].as_str(), row("c1")["engine"].as_str(), row("c1")["costUsd"].as_f64()),
                   (Some("chat"), Some("idle"), Some("codex"), Some(0.1)));

        // cached by size: a same-size rewrite is not read again, an appended record is
        let w = a.join(".practorum/run-1/sessions/w1/records.jsonl");
        let text = fs::read_to_string(&w).unwrap();
        fs::write(&w, text.replace("\"input_tokens\":200", "\"input_tokens\":900")).unwrap();
        assert_eq!(stats_in(&state, &chats, today)["tokens"], s["tokens"], "same size: the cached numbers");
        fs::write(&w, text + &lines(&[usage("2026-12-10T10:01:20.000Z", Some("f1"), 10, None)])).unwrap();
        assert_eq!(stats_in(&state, &chats, today)["tokens"].as_u64(), Some(1285 + 10));
    }

    #[test]
    fn compare_reports_pass_rate_cost_and_time_per_side() {
        let root = tmp("compare");
        let (state, a) = (root.join("state"), root.join("a"));
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "alpha", "repo": a.to_string_lossy()}]}).to_string()).unwrap();
        let docs = |space: &Path, validated: usize, all: usize| {
            fs::create_dir_all(space.join("documents")).unwrap();
            let feats: Vec<Value> = (0..all).map(|i| json!({"id": format!("f{i}"), "status": if i < validated { "validated" } else { "failed" }})).collect();
            fs::write(space.join("documents/features.json"), json!({"features": feats}).to_string()).unwrap();
        };
        let side = |s: &str, eng: &str, model: &str| json!({"engine": eng, "model": model, "cohort": {"id": "20261213-100000-abc123", "side": s}});
        let ra = run(&a, "run-20261213-100000-abc123-a", side("a", "claude-code", "opus"),
                     &[usage("2026-12-13T10:00:00Z", None, 10, Some(1.0))], &[usage("2026-12-13T10:05:00Z", Some("f0"), 10, Some(0.5))]);
        docs(&ra, 2, 2);
        let rb = run(&a, "run-20261213-100000-abc123-b", side("b", "codex", "gpt"),
                     &[usage("2026-12-13T10:00:00Z", None, 10, None)], &[usage("2026-12-13T10:02:00Z", Some("f0"), 10, None)]);
        docs(&rb, 1, 4);
        run(&a, "run-plain", json!({"engine": "claude-code"}), &[usage("2026-12-13T09:00:00Z", None, 10, Some(9.0))], &[]);
        let got = compares_in(&state);
        assert_eq!(got.len(), 1, "only runs of a compare: {got:#?}");
        let c = &got[0];
        assert_eq!((c["id"].as_str(), c["project"].as_str()), (Some("20261213-100000-abc123"), Some("alpha")));
        let sides = c["sides"].as_array().unwrap();
        assert_eq!(sides.iter().map(|x| x["side"].as_str().unwrap()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!((sides[0]["engine"].as_str(), sides[0]["model"].as_str(), sides[0]["passRate"].as_f64(), sides[0]["costUsd"].as_f64(), sides[0]["ms"].as_i64()),
                   (Some("claude-code"), Some("opus"), Some(1.0), Some(1.5), Some(300_000)));
        assert_eq!((sides[1]["validated"].as_u64(), sides[1]["features"].as_u64(), sides[1]["passRate"].as_f64(), sides[1]["costUsd"].is_null(), sides[1]["ms"].as_i64()),
                   (Some(1), Some(4), Some(0.25), true, Some(120_000)), "no priced record: no cost");
    }

    #[test]
    fn cost_per_pr_uses_the_runs_pr_url() {
        let root = tmp("pr");
        let (state, chats, a) = (root.join("state"), root.join("chats"), root.join("a"));
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "alpha", "repo": a.to_string_lossy()}]}).to_string()).unwrap();
        let cfg = json!({"engine": "claude-code", "model": "m"});
        let docs = |space: &Path, pr: Option<&str>, validated: usize| {
            fs::create_dir_all(space.join("documents")).unwrap();
            let feats: Vec<Value> = (0..3).map(|i| json!({"id": format!("f{i}"), "status": if i < validated { "validated" } else { "failed" }})).collect();
            fs::write(space.join("documents/features.json"), json!({"features": feats}).to_string()).unwrap();
            if let Some(u) = pr { fs::write(space.join("documents/pr_url.txt"), u).unwrap(); }
        };
        let r1 = run(&a, "run-1", cfg.clone(), &[usage("2026-12-10T10:00:00Z", None, 10, Some(1.0))], &[]);
        docs(&r1, Some("https://github.com/o/r/pull/1\n"), 2);
        let r2 = run(&a, "run-2", cfg.clone(), &[usage("2026-12-10T11:00:00Z", None, 10, Some(0.5))], &[]);
        docs(&r2, None, 1);
        let r3 = run(&a, "run-3", cfg.clone(), &[usage("2026-12-10T12:00:00Z", None, 10, Some(3.0))], &[]);
        docs(&r3, Some("javascript:alert(1)"), 0);   // not a web link: no PR
        let r4 = run(&a, "run-4", cfg.clone(), &[usage("2026-12-10T13:00:00Z", None, 10, Some(2.0))], &[]);
        docs(&r4, Some("https://github.com/o/r/pull/4"), 0);   // still open
        let r5 = run(&a, "run-5", cfg.clone(), &[usage("2026-12-10T14:00:00Z", None, 10, Some(4.0))], &[]);
        docs(&r5, Some("https://github.com/o/r/pull/5"), 0);   // gh could not tell
        let asked = std::cell::RefCell::new(vec![]);
        let merged = |repo: &str, url: &str| {
            asked.borrow_mut().push(format!("{repo} {url}"));
            if url.ends_with("/1") { Some(true) } else if url.ends_with("/4") { Some(false) } else { None }
        };
        let s = stats_in_with(&state, &chats, days_from_civil(2026, 12, 11), &[], &[], &merged);
        assert_eq!(s["perPr"], json!({"count": 1, "costUsd": 1.0, "opened": 3, "unknown": 1}), "only the merged one is counted: {s}");
        assert_eq!(s["perFeature"], json!({"count": 3, "costUsd": 0.5}), "(1.0 + 0.5) / 3 validated features");
        assert!(asked.borrow().iter().all(|x| x.starts_with(&*a.to_string_lossy())), "gh is asked in the run's repo");
        assert_eq!(asked.borrow().len(), 3, "never for a link that is not a pull request");
        for space in [&r1, &r2, &r4] {
            remember_run(&state, &a.to_string_lossy(), space);
            fs::remove_dir_all(space).unwrap();
        }
        let after = stats_in_with(&state, &chats, days_from_civil(2026, 12, 11), &[], &[], &merged);
        assert_eq!((&after["perPr"], &after["perFeature"]), (&s["perPr"], &s["perFeature"]), "a deleted run stays in both averages");
    }

    #[test]
    fn a_pull_requests_merged_state_comes_from_gh_and_final_states_are_kept() {
        assert!(pr_link("https://github.com/o/r/pull/12"));
        assert!(pr_link("https://github.example.com/team/repo.name/pull/3"), "GitHub Enterprise");
        for bad in ["https://github.com/o/r/pull/12/files", "--repo=x", "https://github.com/o/r/pull/abc", "http://github.com/o/r/pull/1",
                    "https://github.com/o/r/issues/1", "https://github.com/o/r/pull/", "https://github.com/o/r/pull/1?x=--web"] {
            assert!(!pr_link(bad), "{bad}");
        }
        let cache = Mutex::new(HashMap::new());
        let calls = std::cell::Cell::new(0);
        let ask = |answer: &'static str| { calls.set(calls.get() + 1); Some(answer.to_string()) };
        let url = "https://github.com/o/r/pull/1";
        assert_eq!(pr_merged_with(url, &cache, || ask(r#"{"state":"OPEN"}"#)), Some(false));
        assert_eq!(pr_merged_with(url, &cache, || ask(r#"{"state":"MERGED"}"#)), Some(true), "an open one is asked again");
        assert_eq!(pr_merged_with(url, &cache, || ask(r#"{"state":"OPEN"}"#)), Some(true), "merged stays merged: not asked again");
        assert_eq!(calls.get(), 2);
        assert_eq!(pr_merged_with("https://github.com/o/r/pull/2", &cache, || ask(r#"{"state":"CLOSED"}"#)), Some(false));
        assert_eq!(pr_merged_with("https://github.com/o/r/pull/3", &cache, || None), None, "gh missing or signed out: unknown");
        assert_eq!(pr_merged_with("https://github.com/o/r/pull/4", &cache, || ask("not json")), None);
        assert_eq!(pr_merged_with("--web", &cache, || ask(r#"{"state":"MERGED"}"#)), None, "never asked about a bad link");
    }

    #[test]
    fn final_pr_answers_are_kept_on_disk() {
        let file = tmp("pr-final").join("pr-final.json");
        let cache = Mutex::new(load_final(&file));
        assert!(cache.lock().unwrap().is_empty(), "no file yet: nothing known");
        pr_merged_with("https://github.com/o/r/pull/1", &cache, || Some(r#"{"state":"MERGED"}"#.into()));
        pr_merged_with("https://github.com/o/r/pull/2", &cache, || Some(r#"{"state":"OPEN"}"#.into()));
        pr_merged_with("https://github.com/o/r/pull/5", &cache, || Some(r#"{"state":"CLOSED"}"#.into()));
        keep_final(&cache, &file);
        // the next start of the app: read from the file, gh is not asked
        let again = Mutex::new(load_final(&file));
        assert_eq!(pr_merged_with("https://github.com/o/r/pull/1", &again, || panic!("asked gh")), Some(true));
        assert_eq!(again.lock().unwrap().len(), 1, "an open or closed one is not kept: a closed one can be reopened");
        fs::write(&file, r#"{"--web": true, "https://github.com/o/r/pull/3": "yes", "https://github.com/o/r/pull/4": false, "https://github.com/o/r/pull/6": true}"#).unwrap();
        assert_eq!(load_final(&file), HashMap::from([("https://github.com/o/r/pull/6".to_string(), true)]), "only links that merged");
        fs::write(&file, "not json").unwrap();
        assert!(load_final(&file).is_empty());
    }

    #[test]
    fn a_gh_answer_that_comes_after_the_deadline_is_unknown() {
        let start = std::time::Instant::now();
        let end = start + std::time::Duration::from_millis(100);
        assert_eq!(within(end, || { std::thread::sleep(std::time::Duration::from_secs(3)); Some(1) }), None);
        assert!(start.elapsed() < std::time::Duration::from_secs(1), "Stats does not wait for a hung gh");
        assert_eq!(within(start + std::time::Duration::from_secs(2), || Some(2)), Some(2));
        assert_eq!(within(start, || Some(3)), None, "past the deadline gh is not asked");
    }

    #[test]
    fn gh_is_asked_only_about_a_pull_request_of_the_repos_own_remotes() {
        let remotes = ["git@github.com:Org/App.git", "https://gh.example.com/team/tool", "ssh://git@github.com/o/r.git"].map(String::from);
        assert!(own_pr("https://github.com/org/app/pull/7", &remotes), "case and .git do not matter");
        assert!(own_pr("https://gh.example.com/team/tool/pull/1", &remotes));
        assert!(own_pr("https://github.com/o/r/pull/2", &remotes));
        assert!(!own_pr("https://evil.example/org/app/pull/7", &remotes), "another host: gh is not sent there");
        assert!(!own_pr("https://github.com/someone/else/pull/7", &remotes), "another repo");
        assert!(!own_pr("https://github.com/org/app/pull/7", &[]), "no remotes: nothing is asked");
    }

    #[test]
    fn cost_by_day_sums_priced_usage() {
        let root = tmp("days");
        let (state, chats, a) = (root.join("state"), root.join("chats"), root.join("a"));
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("projects.json"), json!({"projects": [{"name": "alpha", "repo": a.to_string_lossy()}]}).to_string()).unwrap();
        run(&a, "run-1", json!({"engine": "claude-code"}), &[usage("2026-12-10T10:00:00Z", None, 10, Some(0.5)),
            usage("2026-12-10T23:59:00Z", None, 10, None)], &[usage("2026-12-10T11:00:00Z", Some("f1"), 10, Some(0.25))]);
        let c = chats.join("c1");
        fs::create_dir_all(&c).unwrap();
        fs::write(c.join("meta.json"), json!({"id": "c1", "engine": "codex"}).to_string()).unwrap();
        fs::write(c.join("messages.jsonl"), lines(&[usage("2026-12-11T09:00:00Z", None, 5, Some(0.1))])).unwrap();
        let s = stats_in(&state, &chats, days_from_civil(2026, 12, 11));
        let days = s["costDays"].as_array().unwrap();
        assert_eq!(days.len(), 30);
        assert_eq!(days[29], json!({"day": "2026-12-11", "costUsd": 0.1}), "{s}");
        assert_eq!(days[28], json!({"day": "2026-12-10", "costUsd": 0.75}));
        assert_eq!(days[27], json!({"day": "2026-12-09", "costUsd": 0.0}));
        // a fork of c1 holds c1's record and one of its own: only its own is added
        let f = chats.join("f1");
        fs::create_dir_all(&f).unwrap();
        fs::write(f.join("meta.json"), json!({"id": "f1", "engine": "codex", "parent": "c1", "parent_at": 1}).to_string()).unwrap();
        fs::write(f.join("messages.jsonl"), lines(&[usage("2026-12-11T09:00:00Z", None, 5, Some(0.1)), usage("2026-12-11T10:00:00Z", None, 5, Some(0.2))])).unwrap();
        let s = stats_in(&state, &chats, days_from_civil(2026, 12, 11));
        assert_eq!(s["costDays"][29], json!({"day": "2026-12-11", "costUsd": 0.3}), "{s}");
        // once the parent is deleted, what it added up to stays, so the fork still adds only its own
        let deleted = tmp("days-deleted");
        fs::copy(state.join("projects.json"), deleted.join("projects.json")).unwrap();
        remember_chat(&deleted, &c);
        fs::remove_dir_all(&c).unwrap();
        let s = stats_in(&deleted, &chats, days_from_civil(2026, 12, 11));
        assert_eq!(s["costDays"][29], json!({"day": "2026-12-11", "costUsd": 0.3}), "{s}");
        // a parent that is gone with no trace: the fork's copy of its records is the only one left
        let s = stats_in(&state, &chats, days_from_civil(2026, 12, 11));
        assert_eq!(s["costDays"][29], json!({"day": "2026-12-11", "costUsd": 0.3}));
    }

    #[test]
    fn tool_use_counts_names_and_lists_unused_connectors() {
        let root = tmp("tools");
        let (state, chats) = (root.join("state"), root.join("chats"));
        let c = chats.join("c1");
        fs::create_dir_all(&c).unwrap();
        fs::write(c.join("meta.json"), json!({"id": "c1", "engine": "claude-code"}).to_string()).unwrap();
        fs::write(c.join("messages.jsonl"), lines(&[
            json!({"event": "user", "text": "/review the diff"}),
            json!({"event": "tool_call", "name": "mcp__github__get_issue"}),
            json!({"event": "tool_call", "name": "mcp__github__list_prs"}),
            json!({"event": "tool_call", "name": "Edit"}),
            json!({"event": "tool_call", "name": "Skill", "detail": "pdf"}),
            json!({"event": "user", "text": "not /a command"}),
            json!({"event": "user", "text": "/Users/me/x is broken"}),
            json!({"event": "user", "text": "/clear"}),
            json!({"event": "user", "text": "/pdf/report.pdf"})])).unwrap();
        let known = (vec!["github".to_string(), "linear".to_string()], vec!["pdf".to_string(), "review".to_string(), "unused".to_string()]);
        let s = stats_in_with(&state, &chats, days_from_civil(2026, 12, 11), &known.0, &known.1, &|_, _| None);
        let list = |k: &str| s["tools"][k].as_array().unwrap().iter().map(|x| format!("{}={}", x["name"].as_str().unwrap(), x["count"])).collect::<Vec<_>>();
        assert_eq!(list("connectors"), ["github=2", "linear=0"], "{s}");
        assert_eq!(list("skills"), ["pdf=1", "review=1", "unused=0"], "a path and a built-in command are no skill");
        assert_eq!(list("tools"), ["Edit=1", "Skill=1"], "connector calls count under their connector");
    }

    #[test]
    fn codex_plan_limits_come_from_its_newest_rollout_file() {
        let home = tmp("codex");
        let day = |d: &str| { let p = home.join("sessions/2026/12").join(d); fs::create_dir_all(&p).unwrap(); p };
        let limits = |used: f64| json!({"timestamp": "x", "type": "event_msg", "payload": {"type": "token_count", "rate_limits": {
            "primary": {"used_percent": used, "window_minutes": 300, "resets_at": 1_800_000_000},
            "secondary": {"used_percent": 12.5, "window_minutes": 10080, "resets_in_seconds": 3600}}}});
        fs::write(day("10").join("rollout-a.jsonl"), lines(&[limits(90.0)])).unwrap();
        fs::write(day("11").join("rollout-b.jsonl"), lines(&[limits(10.0), limits(40.0), json!({"type": "event_msg", "payload": {"type": "agent_message"}})])).unwrap();
        let l = codex_limits(&home, 1_000);
        assert_eq!(l, vec![json!({"engine": "codex", "window": "5h", "used": 40.0, "resets_at": 1_800_000_000}),
                           json!({"engine": "codex", "window": "weekly", "used": 12.5, "resets_at": 4_600})], "the last record of the newest file");
        assert!(codex_limits(&home.join("none"), 0).is_empty());
    }

    #[test]
    fn codex_resets_count_from_the_records_time_a_passed_reset_drops_its_window_and_a_null_record_is_skipped() {
        let home = tmp("codex-times");
        let dir = home.join("sessions/2026/12/11");
        fs::create_dir_all(&dir).unwrap();
        let at = ts_ms("2026-12-11T10:00:00Z").unwrap() / 1000;
        let rec = json!({"timestamp": "2026-12-11T10:00:00Z", "payload": {"rate_limits": {
            "primary": {"used_percent": 30.0, "window_minutes": 300, "resets_at": at + 60},
            "secondary": {"used_percent": 12.5, "window_minutes": 10080, "resets_in_seconds": 3600}}}});
        fs::write(dir.join("rollout-a.jsonl"), lines(&[rec, json!({"timestamp": "2026-12-11T10:05:00Z", "payload": {"rate_limits": null}})])).unwrap();
        assert_eq!(codex_limits(&home, at + 120), vec![json!({"engine": "codex", "window": "weekly", "used": 12.5, "resets_at": at + 3600})]);
        assert!(codex_limits(&home, at + 4000).is_empty(), "both windows reset since");
    }

    #[test]
    fn claude_plan_limits_come_from_what_the_engine_saved_and_a_passed_reset_drops_its_window() {
        let state = tmp("claude-limits");
        assert!(claude_limits(&state, 0).is_empty(), "nothing saved yet");
        fs::create_dir_all(state.join("plan-limits")).unwrap();
        fs::write(state.join("plan-limits/claude.json"), json!({"at": 100, "windows": [
            {"window": "5h", "used": 90.0, "resets_at": 500, "status": "allowed_warning"},
            {"window": "weekly", "used": 22.0, "resets_at": 5000, "status": "allowed"},
            {"window": "<b>x</b>", "used": 1.0, "resets_at": 5000},
            {"window": "weekly Opus", "used": "lots", "resets_at": 5000}]}).to_string()).unwrap();
        assert_eq!(claude_limits(&state, 1_000), vec![json!({"engine": "claude-code", "window": "weekly", "used": 22.0, "resets_at": 5000})],
                   "the 5-hour window reset since: its number is old");
        assert_eq!(claude_limits(&state, 200).len(), 2);
        fs::write(state.join("plan-limits/claude.json"), "not json").unwrap();
        assert!(claude_limits(&state, 0).is_empty());
    }

    // ---------- results: the four numbers, now (2026-11-12 to 2026-12-11) and the 30 days before ----------

    /// One project and its folders, with the results of its runs on 2026-12-11.
    struct Results { state: PathBuf, chats: PathBuf, repo: PathBuf }

    impl Results {
        fn new(name: &str) -> Self {
            let root = tmp(name);
            let r = Results { state: root.join("state"), chats: root.join("chats"), repo: root.join("a") };
            fs::create_dir_all(&r.state).unwrap();
            fs::write(r.state.join("projects.json"), json!({"projects": [{"name": "alpha", "repo": r.repo.to_string_lossy()}]}).to_string()).unwrap();
            r
        }

        /// A run whose orchestrator wrote `events` one second apart from `start` (`2026-12-10T10:00`).
        fn run(&self, name: &str, start: &str, events: &[Value]) -> PathBuf {
            let recs: Vec<Value> = events.iter().enumerate().map(|(i, e)| {
                let mut e = e.clone();
                e["ts"] = json!(format!("{start}:{i:02}.000Z"));
                e
            }).collect();
            run(&self.repo, name, json!({"engine": "fake"}), &recs, &[])
        }

        fn read(&self) -> Value {
            stats_in(&self.state, &self.chats, days_from_civil(2026, 12, 11))["results"].clone()
        }
    }

    fn ev(event: &str) -> Value { json!({"event": event}) }
    fn of(event: &str, feature: &str) -> Value { json!({"event": event, "feature": feature}) }
    fn spawn(feature: &str, attempt: u64) -> Value { json!({"event": "spawn", "feature": feature, "attempt": attempt}) }
    fn cost(usd: f64) -> Value { json!({"event": "usage", "input_tokens": 1, "cost_usd": usd}) }

    #[test]
    fn cost_per_merged_change_is_the_cost_of_all_ended_runs_by_what_merged() {
        let r = Results::new("res-cost");
        r.run("run-1", "2026-12-10T10:00", &[cost(1.0), spawn("f1", 1), cost(0.5), of("merged", "f1"), spawn("f2", 1), of("merged", "f2"), ev("run_done")]);
        r.run("run-2", "2026-12-09T10:00", &[cost(1.5), spawn("f1", 1), of("feature_failed", "f1"), ev("run_failed")]);
        r.run("run-3", "2026-12-08T10:00", &[spawn("f1", 1), of("merged", "f1"), ev("run_done")]);
        r.run("run-4", "2026-11-11T10:00", &[cost(4.0), spawn("f1", 1), of("merged", "f1"), ev("run_done")]);
        r.run("run-5", "2026-10-12T10:00", &[cost(99.0), spawn("f1", 1), of("merged", "f1"), ev("run_done")]);
        let s = r.read();
        assert_eq!(s["now"]["perMerged"], json!({"count": 2, "costUsd": 1.5}), "a failed run's cost counts, a run without a cost is left out: {s}");
        assert_eq!((s["now"]["unpriced"].as_u64(), s["now"]["estimated"].as_bool()), (Some(1), Some(false)));
        assert_eq!(s["before"]["perMerged"], json!({"count": 1, "costUsd": 4.0}), "the 30 days before, and nothing older");
    }

    #[test]
    fn an_estimated_cost_is_marked_for_its_own_period() {
        let r = Results::new("res-estimated");
        r.run("run-1", "2026-12-10T10:00", &[cost(1.0), json!({"event": "usage", "cost_usd": 0.5, "cost_estimated": true}), spawn("f1", 1), of("merged", "f1"), ev("run_done")]);
        r.run("run-2", "2026-11-01T10:00", &[cost(1.0), spawn("f1", 1), of("merged", "f1"), ev("run_done")]);
        let s = r.read();
        assert_eq!((s["now"]["estimated"].as_bool(), s["before"]["estimated"].as_bool()), (Some(true), Some(false)), "{s}");
    }

    #[test]
    fn passed_first_time_counts_merged_features_that_never_failed() {
        let r = Results::new("res-first");
        r.run("run-1", "2026-12-10T10:00", &[
            spawn("good", 1), of("merged", "good"),
            spawn("again", 1), of("feature_failed", "again"), spawn("again", 2), of("merged", "again"),
            spawn("limit", 1), ev("run_paused"), ev("run_resumed"), spawn("limit", 1), of("merged", "limit"),
            spawn("lost", 1), of("feature_failed", "lost"), ev("run_failed")]);
        let s = r.read();
        assert_eq!((s["now"]["firstTime"].as_u64(), s["now"]["merged"].as_u64()), (Some(2), Some(3)),
                   "a build that a usage limit cut off is not a second attempt, an unmerged feature is not in it: {s}");
    }

    #[test]
    fn a_redo_is_a_new_attempt_a_replan_or_a_merge_conflict() {
        let r = Results::new("res-redo");
        r.run("run-1", "2026-12-10T10:00", &[
            spawn("good", 1), of("merged", "good"),
            spawn("again", 1), of("feature_failed", "again"), spawn("again", 2), of("merged", "again"),
            spawn("clash", 1), of("merge_conflict", "clash"), of("feature_failed", "clash"),
            spawn("big", 1), of("feature_failed", "big"), json!({"event": "replan", "feature": "big", "into": ["big-1", "big-2"]}),
            spawn("big-1", 1), of("merged", "big-1"), spawn("big-2", 1), of("merged", "big-2"),
            ev("run_failed")]);
        let s = r.read();
        assert_eq!((s["now"]["redone"].as_u64(), s["now"]["started"].as_u64()), (Some(3), Some(4)), "what a new plan made of `big` is its redo, not new work: {s}");
        assert_eq!((s["now"]["firstTime"].as_u64(), s["now"]["merged"].as_u64()), (Some(1), Some(4)), "and did not pass first time: {s}");
    }

    #[test]
    fn finished_without_you_is_a_done_run_that_asked_nothing_and_had_no_override() {
        let r = Results::new("res-alone");
        r.run("run-1", "2026-12-10T10:00", &[ev("plan_ready"), ev("resume_start"), ev("run_done")]);
        let asked = r.run("run-2", "2026-12-10T10:00", &[ev("run_done")]);
        fs::write(asked.join("sessions/w1/ask.jsonl"), lines(&[json!({"ts": "2026-12-10T10:00:00.000Z", "event": "question", "id": "q-1"})])).unwrap();
        r.run("run-3", "2026-12-10T10:00", &[ev("readiness_override"), ev("run_done")]);
        r.run("run-4", "2026-12-10T10:00", &[of("secret_override", "f1"), ev("run_done")]);
        r.run("run-5", "2026-12-10T10:00", &[ev("run_failed")]);
        let stopped = r.run("run-6", "2026-12-10T10:00", &[ev("run_failed")]);
        fs::write(stopped.join("run.stopped"), "1").unwrap();
        let s = r.read();
        assert_eq!((s["now"]["alone"].as_u64(), s["now"]["ended"].as_u64()), (Some(1), Some(6)), "approving the plan is no help: {s}");
    }

    #[test]
    fn results_without_runs_are_empty_and_never_a_division_by_zero() {
        let s = Results::new("res-none").read();
        for k in ["now", "before"] {
            assert_eq!(s[k], json!({"perMerged": {"count": 0, "costUsd": null}, "estimated": false, "unpriced": 0, "merged": 0, "firstTime": 0,
                                    "started": 0, "redone": 0, "ended": 0, "alone": 0}), "{k}");
        }
        let r = Results::new("res-nothing-merged");
        r.run("run-1", "2026-12-10T10:00", &[cost(2.0), ev("run_failed")]);
        assert_eq!(r.read()["now"]["perMerged"], json!({"count": 0, "costUsd": null}), "a cost, but nothing merged");
    }

    #[test]
    fn a_damaged_record_is_skipped_in_the_results() {
        let r = Results::new("res-damaged");
        let space = r.run("run-1", "2026-12-10T10:00", &[cost(1.0), spawn("f1", 1), of("merged", "f1"), ev("run_done")]);
        let file = space.join("sessions/orch/records.jsonl");
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, format!("{{\"event\":\"merged\",\"feat\n[]\n7\n{}\n{text}", json!({"event": "merged", "feature": 7, "cost_usd": "x"}))).unwrap();
        let s = r.read();
        assert_eq!((s["now"]["perMerged"].clone(), s["now"]["merged"].as_u64(), s["now"]["ended"].as_u64()), (json!({"count": 1, "costUsd": 1.0}), Some(1), Some(1)), "{s}");
    }

    #[test]
    fn a_run_still_going_is_not_in_the_results() {
        let r = Results::new("res-going");
        let half = [cost(5.0), spawn("f1", 1), of("merged", "f1"), spawn("f2", 1)];
        r.run("run-1", "2026-12-10T10:00", &[&half[..], &[ev("plan_ready")]].concat());   // waits for the plan's yes
        #[cfg(unix)]
        let mut engine = {
            let space = r.run("run-2", "2026-12-10T10:00", &half);
            let child = std::process::Command::new("sh").args(["-c", "sleep 30; : practorum.cli"]).spawn().unwrap();
            fs::write(space.join("run.pid"), child.id().to_string()).unwrap();
            child
        };
        let s = r.read();
        #[cfg(unix)]
        { engine.kill().unwrap(); engine.wait().unwrap(); }
        assert_eq!((s["now"]["ended"].as_u64(), s["now"]["merged"].as_u64(), s["now"]["perMerged"]["count"].as_u64()), (Some(0), Some(0), Some(0)), "{s}");
    }

    #[test]
    fn a_resumed_run_counts_once_in_the_period_it_ended_in() {
        let r = Results::new("res-resumed");
        let space = r.run("run-1", "2026-11-01T10:00", &[cost(1.0), spawn("f1", 1), of("merged", "f1"), spawn("f2", 1), of("feature_failed", "f2"), ev("run_failed")]);
        let more: Vec<Value> = [ev("resume_start"), spawn("f2", 1), cost(1.0), of("merged", "f2"), ev("run_done")].into_iter().enumerate()
            .map(|(i, mut e)| { e["ts"] = json!(format!("2026-12-10T10:00:{i:02}.000Z")); e }).collect();
        fs::create_dir_all(space.join("sessions/orch2")).unwrap();
        fs::write(space.join("sessions/orch2/records.jsonl"), lines(&more)).unwrap();
        let s = r.read();
        assert_eq!(s["now"], json!({"perMerged": {"count": 2, "costUsd": 1.0}, "estimated": false, "unpriced": 0, "merged": 2, "firstTime": 1,
                                    "started": 2, "redone": 1, "ended": 1, "alone": 1}), "the attempt numbers start again on a resume, the redo stays a redo");
        assert_eq!(s["before"]["ended"], 0, "{s}");
    }

    #[test]
    fn a_deleted_run_stays_in_the_results() {
        let r = Results::new("res-deleted");
        let space = r.run("run-1", "2026-12-10T10:00", &[json!({"event": "usage", "cost_usd": 2.0, "cost_estimated": true}), spawn("f1", 1), of("merged", "f1"), ev("readiness_override"), ev("run_done")]);
        let before = r.read();
        remember_run(&r.state, &r.repo.to_string_lossy(), &space);
        fs::remove_dir_all(&space).unwrap();
        assert_eq!(r.read(), before);
        assert_eq!(before["now"]["ended"], 1);
        // a line from before the results were kept has none: it is not counted
        fs::write(deleted_file(&r.state), json!({"kind": "run", "repo": r.repo.to_string_lossy(), "status": "done", "item": {"activeMs": 5, "days": [20_000]}}).to_string()).unwrap();
        assert_eq!(r.read()["now"]["ended"], 0);
    }

    #[test]
    fn no_projects_and_no_chats_is_all_zero() {
        let root = tmp("empty");
        let s = stats_in(&root.join("state"), &root.join("chats"), days_from_civil(2026, 1, 1));
        assert_eq!((s["runs"].as_u64(), s["chats"].as_u64(), s["tokens"].as_u64()), (Some(0), Some(0), Some(0)));
        assert!(s["costUsd"].is_null() && s["longest"].is_null());
        assert_eq!(s["days"][0]["day"], "2025-01-02");
    }
}
