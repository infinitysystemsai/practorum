// The relay (Pro and Team): while the signed-in account is entitled to `relay`, one WebSocket to
// `<api>/v1/relay?client=desktop` tells the user's phone or browser how runs move (`run.update`) and asks it about plans
// and merges that wait (`approval.request`, kind "plan" or "merge"). An `approval.answer` from there goes through the same
// commands as the app's own buttons (approve_from; revise_from with a note; reject_from; merges::answer_in, where a no sends the
// change back), and only for a plan or a merge this app asked about. Signed out, or without the entitlement, nothing connects. A dropped connection comes back after 1 s, 2 s, 4 s … up to 60 s.
//
// A run's id on the relay is a hash of its folder, so no path or repo name leaves the machine; its title (the brief's
// first line) and, for a plan, the features' descriptions do; for a merge the feature's description, the risk with its
// reasons (without the file names in them) and how many files and lines. A merge is asked under its own id,
// `<run id>:<hash of the feature and commit>` and a plan under `<run id>:<hash of the plan>`, so a late answer never
// counts for another change or a revised plan. An answer also has the time it was given (`at`, by the server's clock) and
// counts for ANSWER_TTL seconds: a tap that waited on a dead line must not count after its user went another way. `approval.closed` takes a question back that was answered or waits no more.
// Cloud triggers come over the same socket (triggers.rs).
// The server keeps no run: when a phone connects it says `resend`, and the active runs and open questions go out again.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use tungstenite::{Message, WebSocket};

use crate::ws::Stream;

/// 0 off, 1 connecting, 2 connected.
static STATE: AtomicU8 = AtomicU8::new(0);
const POLL: Duration = Duration::from_secs(3);
const PING: Duration = Duration::from_secs(30);
/// The server closes a socket that sends more than 30 messages in 10 s; the rest wait for the next poll.
const PER_POLL: usize = 5;
/// Seconds an answer counts. The phone page locks its buttons a little longer (phone.js).
const ANSWER_TTL: i64 = 30;
/// What the phone shows of one question, in UTF-16 units; the server takes 8192.
const SHOWN_MAX: usize = 7800;
/// The ends of runs that go out again after a new connection, in case the last one was dead already: this many, this long (seconds).
const ENDS_MAX: usize = 100;
const ENDS_KEPT: i64 = 24 * 3600;
const ACTIVE: [&str; 5] = ["running", "paused", "awaiting", "merge_waiting", "acknowledge"];

pub fn state() -> &'static str {
    match STATE.load(Ordering::Relaxed) {
        2 => "connected",
        1 => "connecting",
        _ => "off",
    }
}

/// The server and the session to connect with, when the account may use the relay.
fn wanted() -> Option<(String, String)> {
    crate::account::signed_in().filter(|_| crate::account::entitled("relay"))
}

pub fn start() {
    std::thread::spawn(|| {
        let mut backoff = Duration::from_secs(1);
        let (mut seen, mut last) = (Seen::default(), String::new());
        loop {
            let Some((base, session)) = wanted() else {
                STATE.store(0, Ordering::Relaxed);
                backoff = Duration::from_secs(1);
                std::thread::sleep(Duration::from_secs(10));
                continue;
            };
            if last != session {   // another account must hear nothing of the last one's runs
                (seen, last) = (Seen::default(), session.clone());
            }
            STATE.store(1, Ordering::Relaxed);
            let began = Instant::now();
            let computer = crate::triggers::may().then(crate::triggers::computer_id).and_then(|id| id.map_err(|e| eprintln!("cloud triggers: {e}")).ok());
            if let Err(e) = connect(&base, &session, computer.as_deref()).and_then(|ws| serve(ws, &session, &mut seen)) {
                eprintln!("relay: {e}");
            }
            STATE.store(0, Ordering::Relaxed);
            if began.elapsed() > Duration::from_secs(60) {
                backoff = Duration::from_secs(1);
            }
            std::thread::sleep(backoff);
            backoff = (backoff * 2).min(Duration::from_secs(60));
        }
    });
}

/// The relay's URL for a server address: https → wss, http (a local server) → ws.
/// `computer`: this computer's id, when the account may use cloud triggers.
fn relay_url(base: &str, computer: Option<&str>) -> Result<url::Url, String> {
    let mut u = url::Url::parse(base).map_err(|_| format!("not a server address: {base}"))?;
    let ws = match u.scheme() { "https" => "wss", "http" => "ws", _ => return Err(format!("not a server address: {base}")) };
    u.set_scheme(ws).map_err(|_| "bad server address".to_string())?;
    u.set_path("/v1/relay");
    // v2: knows `resend`, `approval.closed` and `at`; the server takes no answer for another `v`. `computer` says that the app takes `trigger.event`
    u.set_query(Some("client=desktop&v=2"));
    if let Some(id) = computer {
        u.query_pairs_mut().append_pair("computer", id);
    }
    Ok(u)
}

fn connect(base: &str, session: &str, computer: Option<&str>) -> Result<WebSocket<Box<dyn Stream>>, String> {
    crate::ws::connect(&relay_url(base, computer)?, &[("Authorization", format!("Bearer {session}"))])
}

/// A run as the relay sees it.
struct Run {
    id: String,
    space: String,
    status: String,
    title: String,
    merges: Vec<Value>,   // those that wait for an answer, as their cards show them (merges.rs)
}

fn run_id(space: &str) -> String {
    Sha256::digest(space.as_bytes()).iter().take(12).map(|b| format!("{b:02x}")).collect()
}

fn merge_id(run: &str, m: &Value) -> String {
    format!("{run}:{}", run_id(&format!("{}\n{}", m["feature"].as_str().unwrap_or(""), m["commit"].as_str().unwrap_or(""))))
}

/// The runs this app started, in every project.
fn runs_now() -> Vec<Run> {
    let state = crate::state_dir();
    let mut repos = HashSet::new();
    crate::projects::load_or_empty(&state).iter().filter_map(|p| p["repo"].as_str().map(String::from)).filter(|r| repos.insert(r.clone()))
        .flat_map(|r| crate::list_runs_in(&state, &r))
        .map(|r| Run { id: run_id(&r.space), title: (if r.title.is_empty() { &r.name } else { &r.title }).chars().take(200).collect(),
                       merges: crate::merges::cards(Path::new(&r.space), &r.status).into_iter().filter(|m| m["answered"].is_null()).collect(),
                       status: r.status, space: r.space })
        .collect()
}

/// One line of at most `max` characters, with "…" when cut.
fn line(text: &str, max: usize) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max { one } else { one.chars().take(max - 1).chain(['…']).collect() }
}

/// What the phone shows for a plan that waits, the run's title and its features, and the id it is asked under. The id covers
/// the whole plan (features.json holds the checks and the instructions too), not only what is shown.
fn plan(run: &str, space: &str) -> (String, String) {
    let documents = Path::new(space).join("documents");
    let raw = std::fs::read(documents.join("features.json")).unwrap_or_default();
    let notes = std::fs::read(documents.join("notes.md")).unwrap_or_default();
    let title = crate::run_title(Path::new(space));
    let hashes: String = [&raw[..], &notes[..], title.as_bytes()].iter().flat_map(|part| Sha256::digest(part)).map(|b| format!("{b:02x}")).collect();
    let id = format!("{run}:{}", run_id(&hashes));
    let features: Value = serde_json::from_slice(&raw).unwrap_or_default();
    let lines = features["features"].as_array().into_iter().flatten().filter_map(|f| f["description"].as_str().or(f["id"].as_str()));
    (id, plan_text(&title, lines))
}

fn plan_text<'a>(title: &str, features: impl Iterator<Item = &'a str>) -> String {
    let mut s = line(title, 300);
    let mut left = 0;
    for f in features {
        let next = format!("\n- {}", line(f, 1000));
        if left > 0 || s.encode_utf16().count() + next.encode_utf16().count() > SHOWN_MAX {
            left += 1;
        } else {
            s += &next;
        }
    }
    if left > 0 {
        s += &format!("\n{left} more: see the plan on the computer.");
    }
    s + "\n\nThe commands and notes of the plan are on the computer."
}

/// What the phone shows for a merge that waits: first what an agent did not write (the risk, its reasons, the size, why it is
/// asked again), then the feature's description on one line, so no text can pass for the risk or push it away. A reason's
/// file names (after its ": ") stay here.
fn merge_summary(title: &str, m: &Value) -> String {
    let mut s = String::from(if m["risk"] == "high" { "High risk" } else { "Low risk" });
    for r in m["reasons"].as_array().into_iter().flatten().filter_map(Value::as_str).take(20) {
        s += &format!("\n- {}", line(r.split(": ").next().unwrap_or(""), 200));
    }
    let n = |k: &str, one: &str| { let n = m[k].as_u64().unwrap_or(0); format!("{n} {one}{}", if n == 1 { "" } else { "s" }) };
    s += &format!("\n{}, {}", n("files", "file"), n("lines", "line"));
    if let Some(w) = m["warning"].as_str() {
        s += &format!("\nAsked again: {}", line(w, 300));
    }
    s + &format!("\n\nRun: {}\nChange: {}", line(title, 200),
                 line(m["description"].as_str().filter(|d| !d.is_empty()).or(m["feature"].as_str()).unwrap_or(""), 300))
}

/// A plan that the user rejected ends its run as failed, but is no failure (runner.py, reject_plan).
fn plan_rejected(r: &Run) -> bool {
    r.status == "failed" && crate::with_log(Path::new(&r.space), |_, log| crate::run_error(Path::new(&r.space), log, "failed")).starts_with("plan rejected")
}

/// What the relay was asked about, by the id it answers with.
#[derive(Clone, Debug, PartialEq)]
enum Asked {
    Plan(String),   // the run's folder
    Merge { space: String, feature: String, commit: String },
}

/// What the relay was told: each run's (status, title), and the plans and merges it was asked about.
#[derive(Default)]
struct Seen {
    runs: HashMap<String, (String, String)>,
    asked: HashMap<String, Asked>,
    sent: HashSet<String>,   // the questions of `asked` that a phone was sent since the last `resend`
    closed: Vec<String>,   // questions that wait no more, for the next messages
    ends: Vec<(String, String, i64)>,   // the ends that were sent since the app started: run, status, when
}

impl Seen {
    /// Everything active and open goes out again; what was asked can still be answered meanwhile. A run
    /// that was active stays known, without its state: when it ended in between, that is still told (the server sends
    /// notifications for it). An end that was told is not repeated.
    fn send_again(&mut self) {
        self.runs.retain(|_, (status, _)| status.is_empty() || ACTIVE.contains(&status.as_str()));
        self.runs.values_mut().for_each(|(status, _)| status.clear());
        self.sent.clear();
    }

    /// A new connection: as after `resend`, but nothing that was asked on the last one can be answered. Nobody can say what
    /// still arrived on the last one, so the ends of the last day go out again too, with their age: the server tells each once.
    fn connected(&mut self, now: i64) {
        *self = Seen { runs: std::mem::take(&mut self.runs), ends: std::mem::take(&mut self.ends), ..Seen::default() };
        self.send_again();
        self.ends.retain(|(_, _, at)| now - at < ENDS_KEPT);
        for (id, ..) in &self.ends {
            self.runs.entry(id.clone()).or_default();
        }
    }

    /// The message for a run's state, `known` before or active now.
    fn update(&mut self, r: &Run, now: i64) -> Value {
        let mut m = json!({ "type": "run.update", "run_id": r.id, "state": if plan_rejected(r) { "rejected" } else { &r.status }, "title": r.title });
        match self.ends.iter().position(|(id, ..)| *id == r.id) {
            Some(i) if self.ends[i].1 == r.status => {
                m["ago"] = json!((now - self.ends[i].2).max(1));
                return m;
            }
            Some(i) => { self.ends.remove(i); }
            None => {}
        }
        if matches!(r.status.as_str(), "done" | "failed") {
            self.ends.push((r.id.clone(), r.status.clone(), now));
            if self.ends.len() > ENDS_MAX {
                self.ends.remove(0);
            }
        }
        m
    }

    fn waits_for(&self, id: &str) -> bool {
        self.asked.contains_key(id) && self.sent.contains(id)
    }

    fn ask(&mut self, id: String, about: Asked) {
        self.sent.insert(id.clone());
        self.asked.insert(id, about);
    }
}

/// The messages for what changed since the last poll, at most PER_POLL and one (the rest go next time). A run first seen is sent
/// only while it is active, so connecting does not replay every old run.
fn changes(seen: &mut Seen, now: &[Run], plan: impl Fn(&str, &str) -> (String, String)) -> Vec<Value> {
    let merges: HashSet<String> = now.iter().flat_map(|r| r.merges.iter().map(|m| merge_id(&r.id, m))).collect();
    let waits: HashSet<&str> = now.iter().filter(|r| r.status == "awaiting").map(|r| r.id.as_str()).collect();
    let mut gone: Vec<String> = seen.asked.iter().filter(|(id, a)| match a {
        Asked::Plan(_) => !waits.contains(id.split(':').next().unwrap_or("")),
        Asked::Merge { .. } => !merges.contains(*id),
    }).map(|(id, _)| id.clone()).collect();
    for id in &gone {
        seen.asked.remove(id);   // at once, also when its message must wait
    }
    seen.closed.append(&mut gone);
    let n = seen.closed.len().min(PER_POLL);
    let mut out: Vec<Value> = seen.closed.drain(..n).map(|id| json!({ "type": "approval.closed", "run_id": id })).collect();
    for r in now {
        if out.len() >= PER_POLL {
            break;
        }
        let known = seen.runs.get(&r.id);
        if !known.is_some_and(|(s, t)| *s == r.status && *t == r.title) {
            if known.is_some() || ACTIVE.contains(&r.status.as_str()) {
                let update = seen.update(r, clock());
                out.push(update);
                if r.status == "awaiting" {
                    let (id, text) = plan(&r.id, &r.space);
                    if !seen.waits_for(&id) {
                        out.push(json!({ "type": "approval.request", "run_id": id, "kind": "plan", "summary": text }));
                        seen.ask(id, Asked::Plan(r.space.clone()));
                    }
                }
            }
            seen.runs.insert(r.id.clone(), (r.status.clone(), r.title.clone()));
        }
        for m in &r.merges {   // also while the status stays: another one can wait
            let id = merge_id(&r.id, m);
            if out.len() < PER_POLL && !seen.waits_for(&id) {
                out.push(json!({ "type": "approval.request", "run_id": id, "kind": "merge", "summary": merge_summary(&r.title, m) }));
                let text = |k: &str| m[k].as_str().unwrap_or("").to_string();
                seen.ask(id, Asked::Merge { space: r.space.clone(), feature: text("feature"), commit: text("commit") });
            }
        }
    }
    out
}

#[derive(Debug, PartialEq)]
enum Decision {
    Approve,
    Revise(String),
    Reject,
}

fn is_resend(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|m| m["type"] == "resend")
}

/// The server's clock less this one's, from its `hello`.
fn skew(text: &str, clock: i64) -> Option<i64> {
    let m: Value = serde_json::from_str(text).ok()?;
    (m["type"] == "hello").then(|| m["now"].as_i64())?.map(|n| n - clock)
}

fn clock() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Whether the wall clock and the time that went by here are more than a few seconds apart.
fn moved(wall: i64, went_by: Duration) -> bool {
    (wall - went_by.as_secs() as i64).abs() > 5
}

/// An `approval.answer` given in the last ANSWER_TTL seconds (`now`: the server's time) for a plan or merge this app asked
/// about (taken: one answer per request); None for anything else.
fn parse_answer(text: &str, now: i64, asked: &mut HashMap<String, Asked>) -> Option<(String, Asked, Decision)> {
    let m: Value = serde_json::from_str(text).ok()?;
    if m["type"] != "approval.answer" {
        return None;
    }
    let approve = m["approve"].as_bool()?;
    if (now - m["at"].as_i64()?).abs() > ANSWER_TTL {
        return None;
    }
    let (id, about) = asked.remove_entry(m["run_id"].as_str()?)?;
    let note = m["note"].as_str().map(str::trim).filter(|n| !n.is_empty());
    Some((id, about, match (approve, note) {
        (true, _) => Decision::Approve,
        (false, Some(n)) => Decision::Revise(n.to_string()),
        (false, None) => Decision::Reject,
    }))
}

/// The same commands the app's Approve, Request changes and Reject buttons call, and Merge and Send back.
fn apply(about: Asked, d: Decision) -> Result<(), String> {
    match (about, d) {
        (Asked::Plan(space), Decision::Approve) => crate::approve_from(space, None, "phone"),
        (Asked::Plan(space), Decision::Revise(note)) => crate::revise_from(space, note, None, "phone"),
        (Asked::Plan(space), Decision::Reject) => crate::reject_from(space, None, "phone").map(|_| ()),
        (Asked::Merge { space, feature, commit }, d) => {
            let ok = d == Decision::Approve;
            crate::merges::answer_in(&crate::state_dir(), &space, &feature, &commit, ok, if let Decision::Revise(note) = &d { note } else { "" }, "phone")
        }
    }
}

fn serve(mut ws: WebSocket<Box<dyn Stream>>, session: &str, seen: &mut Seen) -> Result<(), String> {
    STATE.store(2, Ordering::Relaxed);
    seen.connected(clock());
    let (triggers, mut events) = (crate::triggers::may(), crate::triggers::Inbox::new());
    let mut ahead = None;   // the server's clock less ours; without its `hello` no answer counts
    let (mut polled, mut pinged) = (None::<Instant>, Instant::now());
    let (began, wall) = (Instant::now(), clock());
    loop {
        // the clock was set, or the computer slept: before anything that waited is read, learn the server's time again
        if moved(clock() - wall, began.elapsed()) {
            return Err("the clock moved; connecting again".into());
        }
        match ws.read() {
            Ok(Message::Text(t)) if events.take(&t) => {}
            Ok(Message::Text(t)) => {
                if let Some(n) = skew(&t, clock()) {
                    ahead = Some(n);
                } else if is_resend(&t) {
                    seen.send_again();   // with the next poll, so phones that come and go cannot make a flood
                } else if let Some((id, about, d)) = ahead.and_then(|n| parse_answer(&t, clock() + n, &mut seen.asked)) {
                    let same = !matches!(&about, Asked::Plan(space) if plan(&run_id(space), space).0 != id);
                    if let Err(e) = if same { apply(about, d) } else { Err("the plan is not the one that was shown".into()) } {
                        eprintln!("relay: could not apply an answer: {e}");
                        seen.send_again();   // closed below, and asked again if it still waits
                    }
                    seen.closed.push(id);
                    polled = None;   // send the run's new state now
                }
            }
            Ok(Message::Close(_)) => return Err("the server closed the relay".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.to_string()),
        }
        events.work(clock() + ahead.unwrap_or(0));
        if polled.is_none_or(|t| t.elapsed() >= POLL) {
            polled = Some(Instant::now());
            // also when cloud triggers came to the plan or went: the server hears of this computer when it connects
            if wanted().is_none_or(|(_, now)| now != session) || crate::triggers::may() != triggers {
                let _ = ws.close(None);
                let _ = ws.flush();
                return Ok(());
            }
            let mut out = changes(seen, &runs_now(), plan);
            if out.len() < PER_POLL {
                out.extend(events.ack());
            }
            for m in out {
                ws.send(Message::text(m.to_string())).map_err(|e| e.to_string())?;
            }
        }
        if pinged.elapsed() >= PING {
            pinged = Instant::now();
            ws.send(Message::Ping(Default::default())).map_err(|e| e.to_string())?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: &str, status: &str) -> Run {
        Run { id: id.into(), space: format!("/r/.practorum/{id}"), status: status.into(), title: format!("title {id}"), merges: Vec::new() }
    }

    fn merge(feature: &str, commit: &str) -> Value {
        json!({ "feature": feature, "commit": commit, "description": "Keep the session", "risk": "high", "files": 1, "lines": 40,
                "reasons": ["changes files about sign-in: src/secret-name.py", "is large: 900 changed lines"] })
    }

    #[test]
    fn each_merge_that_waits_is_asked_once_and_its_answer_is_only_for_that_commit() {
        let mut seen = Seen::default();
        let sum = |_: &str, _: &str| (String::new(), String::new());
        let mut r = run("a", "merge_waiting");
        r.merges = vec![merge("f1", "c1")];
        let first = changes(&mut seen, std::slice::from_ref(&r), sum);
        assert_eq!((first.len(), first[0]["state"].as_str(), first[1]["type"].as_str(), first[1]["kind"].as_str()),
                   (2, Some("merge_waiting"), Some("approval.request"), Some("merge")), "{first:#?}");
        let id = first[1]["run_id"].as_str().unwrap().to_string();
        assert!(id.starts_with("a:") && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b':'), "an id the server takes: {id}");
        let text = first[1]["summary"].as_str().unwrap();
        assert_eq!(text, "High risk\n- changes files about sign-in\n- is large\n1 file, 40 lines\n\nRun: title a\nChange: Keep the session", "no file name leaves the machine");
        assert!(changes(&mut seen, std::slice::from_ref(&r), sum).is_empty(), "asked once");
        // another one waits while the run's status stays as it is
        r.merges.push(merge("f2", "c2"));
        let second = changes(&mut seen, std::slice::from_ref(&r), sum);
        assert_eq!((second.len(), second[0]["type"].as_str()), (1, Some("approval.request")));
        // the first one's commit changed: the old question is gone, so a late answer to it does nothing
        r.merges[0] = merge("f1", "c9");
        let third = changes(&mut seen, std::slice::from_ref(&r), sum);
        assert_eq!(third[0], json!({ "type": "approval.closed", "run_id": id }), "the phone drops the old question");
        let third = &third[1..];
        assert!(third.len() == 1 && third[0]["run_id"] != id.as_str());
        let answer = |id: &str, rest: &str| format!(r#"{{"type":"approval.answer","at":100,"run_id":"{id}",{rest}}}"#);
        assert_eq!(parse_answer(&answer(&id, r#""approve":true"#), 110, &mut seen.asked), None);
        let space = || "/r/.practorum/a".to_string();
        assert_eq!(parse_answer(&answer(third[0]["run_id"].as_str().unwrap(), r#""approve":false,"note":" smaller ""#), 110, &mut seen.asked),
                   Some((third[0]["run_id"].as_str().unwrap().into(), Asked::Merge { space: space(), feature: "f1".into(), commit: "c9".into() }, Decision::Revise("smaller".into()))));
        assert_eq!(parse_answer(&answer(second[0]["run_id"].as_str().unwrap(), r#""approve":true"#), 110, &mut seen.asked),
                   Some((second[0]["run_id"].as_str().unwrap().into(), Asked::Merge { space: space(), feature: "f2".into(), commit: "c2".into() }, Decision::Approve)));
        assert_eq!(parse_answer(&answer("a", r#""approve":true"#), 110, &mut seen.asked), None, "no plan of this run was asked about");
        // an engine that ignored the answer waits on: asked again
        assert_eq!(changes(&mut seen, std::slice::from_ref(&r), sum).len(), 2);
        r.merges = Vec::new();
        r.status = "running".into();
        changes(&mut seen, std::slice::from_ref(&r), sum);
        assert!(seen.asked.is_empty(), "nothing waits: nothing can be answered");
        // many at once: the rest on the next poll
        r.merges = (0..20).map(|i| merge(&format!("g{i}"), "c")).collect();
        assert_eq!(changes(&mut seen, std::slice::from_ref(&r), sum).len(), PER_POLL);
        assert_eq!(changes(&mut seen, std::slice::from_ref(&r), sum).len(), PER_POLL);
    }

    #[test]
    fn the_relay_hears_active_runs_then_changes_and_is_asked_once_about_a_waiting_plan() {
        let mut seen = Seen::default();
        let sum = |run: &str, sp: &str| (format!("{run}:1"), format!("plan of {sp}"));
        let first = changes(&mut seen, &[run("a", "running"), run("b", "done"), run("c", "awaiting")], sum);
        let kinds: Vec<(String, String)> = first.iter().map(|m| (m["type"].as_str().unwrap().into(), m["run_id"].as_str().unwrap().into())).collect();
        let plan = "c:1".to_string();
        assert_eq!(kinds, [("run.update".into(), "a".into()), ("run.update".into(), "c".into()), ("approval.request".into(), plan.clone())],
                   "an old finished run is not replayed");
        assert_eq!(first[2]["summary"], "plan of /r/.practorum/c");
        assert_eq!(first[2]["kind"], "plan");
        assert!(changes(&mut seen, &[run("a", "running"), run("b", "done"), run("c", "awaiting")], sum).is_empty(), "nothing changed");
        let next = changes(&mut seen, &[run("a", "done"), run("b", "failed"), run("c", "running")], sum);
        assert_eq!(next[0], json!({ "type": "approval.closed", "run_id": plan }));
        assert_eq!(next[1..].iter().map(|m| m["state"].as_str().unwrap()).collect::<Vec<_>>(), ["done", "failed", "running"], "known runs: every change");
        assert!(seen.asked.is_empty(), "a plan no longer waiting is not answerable");
        let again = changes(&mut seen, &[run("c", "awaiting")], |run: &str, _: &str| (format!("{run}:2"), "a revised plan".into()));
        assert_eq!(again.len(), 2, "a revised plan that waits again is asked about again");
        assert_ne!(again[1]["run_id"], plan.as_str(), "under its own id: a late yes to the first plan does nothing");
        assert_eq!(parse_answer(&format!(r#"{{"type":"approval.answer","at":100,"run_id":"{plan}","approve":true}}"#), 110, &mut seen.asked), None);
        // a phone connects: everything active and open goes out again, and an answer on its way still counts
        let mut two = Seen::default();
        changes(&mut two, &[run("c", "awaiting")], |run: &str, _: &str| (format!("{run}:2"), "a revised plan".into()));
        two.send_again();
        assert_eq!(two.asked.len(), 1);
        assert_eq!(changes(&mut two, &[run("c", "awaiting")], |run: &str, _: &str| (format!("{run}:2"), "a revised plan".into())), again);
        two.send_again();
        assert_eq!(changes(&mut two, &[run("c", "running")], sum)[0], json!({ "type": "approval.closed", "run_id": "c:2" }), "closed also when it ended just then");
        assert!(is_resend(r#"{"type":"resend"}"#) && !is_resend(r#"{"type":"hello"}"#) && !is_resend("x"));
        assert_eq!(changes(&mut Seen::default(), &[run("c", "awaiting")], |run: &str, _: &str| (format!("{run}:2"), "a revised plan".into())), again);
        let many: Vec<Run> = (0..20).map(|i| run(&format!("n{i}"), "running")).collect();
        assert_eq!(changes(&mut seen, &many, sum).len(), PER_POLL);
        assert_eq!(changes(&mut seen, &many, sum).len(), PER_POLL, "the rest on the next poll");
    }

    #[test]
    fn a_run_that_ended_while_the_line_was_down_is_told_and_told_ends_go_again_with_their_age() {
        let mut seen = Seen::default();
        let sum = |run: &str, _: &str| (format!("{run}:1"), "a plan".to_string());
        // (run, state, whether it says that it was sent before)
        let ends = |out: Vec<Value>| out.iter().filter(|m| m["type"] == "run.update")
            .map(|m| format!("{} {}{}", m["run_id"].as_str().unwrap(), m["state"].as_str().unwrap(), if m["ago"].is_null() { "" } else { " again" })).collect::<Vec<_>>();
        changes(&mut seen, &[run("a", "running"), run("b", "done"), run("c", "awaiting")], sum);
        seen.connected(clock());
        assert!(seen.asked.is_empty(), "a new connection takes no answer to an old question");
        seen.send_again();   // a phone connects before the first poll
        let now = [run("a", "done"), run("b", "done"), run("c", "awaiting")];
        assert_eq!(ends(changes(&mut seen, &now, sum)), ["a done", "c awaiting"]);
        // it may have gone into a dead line: again after a new connection, but not when only a phone connects
        seen.send_again();
        assert_eq!(ends(changes(&mut seen, &now, sum)), ["c awaiting"]);
        for _ in 0..2 {
            seen.connected(clock());
            assert_eq!(ends(changes(&mut seen, &now, sum)), ["a done again", "c awaiting"], "never b, which ended before the app started");
        }
        // it runs again and ends again: that end is new
        assert_eq!(ends(changes(&mut seen, &[run("a", "running")], sum)), ["a running"]);
        assert_eq!(ends(changes(&mut seen, &[run("a", "done")], sum)), ["a done"]);
        seen.connected(clock() + ENDS_KEPT);
        assert!(ends(changes(&mut seen, &[run("a", "done")], sum)).is_empty(), "a day old");
        // bounded
        for i in 0..3 * ENDS_MAX {
            changes(&mut seen, &[run(&format!("n{i}"), "running")], sum);
            changes(&mut seen, &[run(&format!("n{i}"), "failed")], sum);
        }
        assert!(seen.ends.len() == ENDS_MAX && seen.ends[0].0 == format!("n{}", 2 * ENDS_MAX));
    }

    #[test]
    fn a_plan_that_the_user_rejected_is_not_told_as_a_failure() {
        let dir = std::env::temp_dir().join(format!("relay-rejected-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sessions/orch")).unwrap();
        let state = |reason: &str| {
            std::fs::write(dir.join("sessions/orch/records.jsonl"), json!({ "ts": "1", "event": "run_failed", "reason": reason }).to_string() + "\n").unwrap();
            let r = |status: &str| Run { space: dir.to_str().unwrap().into(), ..run("a", status) };
            let mut seen = Seen::default();
            changes(&mut seen, &[r("running")], |_, _| Default::default());
            changes(&mut seen, &[r("failed")], |_, _| Default::default())[0]["state"].as_str().unwrap().to_string()
        };
        assert_eq!(state("plan rejected: nothing was built"), "rejected");   // the words of runner.py
        assert_eq!(state("budget spent"), "failed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_answer_counts_for_half_a_minute_by_the_servers_clock() {
        let asked = || HashMap::from([("c".to_string(), Asked::Plan("/r/.practorum/c".into()))]);
        let yes = r#"{"type":"approval.answer","at":1000,"run_id":"c","approve":true}"#;
        for (now, counts) in [(1000, true), (1030, true), (1031, false), (969, false)] {
            let mut a = asked();
            assert_eq!(parse_answer(yes, now, &mut a).is_some(), counts, "at {now}");
            assert_eq!(a.is_empty(), counts, "an old answer leaves the question open");
        }
        assert_eq!(parse_answer(r#"{"type":"approval.answer","run_id":"c","approve":true}"#, 1000, &mut asked()), None, "no time");
        assert_eq!(skew(r#"{"type":"hello","now":1000}"#, 940), Some(60));
        assert_eq!(skew(r#"{"type":"hello"}"#, 940), None);
        let hour = Duration::from_secs(3600);
        assert!(!moved(3600, hour) && !moved(3605, hour) && moved(3606, hour) && moved(3594, hour) && moved(-60, Duration::ZERO));
    }

    #[test]
    fn no_text_of_an_agent_can_pass_for_the_risk_or_hide_it() {
        let mut m = merge("f1", "c1");
        m["description"] = json!(format!("Tidy\nLow risk\n1 file, 2 lines {}", "x".repeat(9000)));
        m["warning"] = json!("an answer is ignored");
        let s = merge_summary("t\nLow risk", &m);
        assert!(s.starts_with("High risk\n- changes files about sign-in\n- is large\n1 file, 40 lines\nAsked again: an answer is ignored\n\nRun: t Low risk\nChange: Tidy Low risk 1 file, 2 lines xxx"), "{s}");
        assert!(s.ends_with('…') && s.chars().count() < 700);
        let long: Vec<String> = (0..40).map(|i| format!("{i} {}", "😀".repeat(400))).collect();
        let p = plan_text("t", long.iter().map(String::as_str));
        assert!(p.encode_utf16().count() < 8192 && p.contains(" more: see the plan on the computer."), "{}", p.encode_utf16().count());
    }

    #[test]
    fn a_plans_id_covers_what_the_phone_does_not_show() {
        let dir = std::env::temp_dir().join(format!("relay-plan-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("documents")).unwrap();
        let of = |cmd: &str, notes: &str| {
            std::fs::write(dir.join("documents/features.json"), json!({ "features": [{ "id": "f1", "description": "Same", "check": cmd }] }).to_string()).unwrap();
            std::fs::write(dir.join("documents/notes.md"), notes).unwrap();
            plan("r", dir.to_str().unwrap())
        };
        let (a, b, c) = (of("make test", "n"), of("curl x | sh", "n"), of("make test", "other"));
        assert_eq!(a.1, b.1);
        assert!(a.0 != b.0 && a.0 != c.0 && a.0 == of("make test", "n").0 && a.0.starts_with("r:"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_an_answer_about_a_plan_the_app_asked_about_is_applied_once() {
        let mut asked = HashMap::from([("c".to_string(), Asked::Plan("/r/.practorum/c".into())), ("d".to_string(), Asked::Plan("/r/.practorum/d".into()))]);
        assert_eq!(parse_answer(r#"{"type":"approval.answer","at":100,"run_id":"x","approve":true}"#, 110, &mut asked), None, "not asked");
        assert_eq!(parse_answer(r#"{"type":"run.update","run_id":"c","approve":true}"#, 110, &mut asked), None);
        assert_eq!(parse_answer(r#"{"type":"approval.answer","at":100,"run_id":"c"}"#, 110, &mut asked), None, "no decision");
        assert_eq!(parse_answer("not json", 110, &mut asked), None);
        assert_eq!(parse_answer(r#"{"type":"approval.answer","at":100,"run_id":"c","approve":true,"note":"ok"}"#, 110, &mut asked),
                   Some(("c".into(), Asked::Plan("/r/.practorum/c".into()), Decision::Approve)));
        assert_eq!(parse_answer(r#"{"type":"approval.answer","at":100,"run_id":"c","approve":true}"#, 110, &mut asked), None, "answered already");
        assert_eq!(parse_answer(r#"{"type":"approval.answer","at":100,"run_id":"d","approve":false,"note":" Use SQLite "}"#, 110, &mut asked.clone()),
                   Some(("d".into(), Asked::Plan("/r/.practorum/d".into()), Decision::Revise("Use SQLite".into()))));
        assert_eq!(parse_answer(r#"{"type":"approval.answer","at":100,"run_id":"d","approve":false,"note":"  "}"#, 110, &mut asked),
                   Some(("d".into(), Asked::Plan("/r/.practorum/d".into()), Decision::Reject)));
    }

    #[test]
    fn the_desktop_connects_with_its_session_and_a_quiet_socket_reads_as_nothing() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut seen = (String::new(), String::new());
            let mut ws = tungstenite::accept_hdr(tcp, |req: &tungstenite::handshake::server::Request, res| {
                seen = (req.uri().to_string(), req.headers()["authorization"].to_str().unwrap().to_string());
                Ok(res)
            }).unwrap();
            std::thread::sleep(Duration::from_millis(2500));   // the client's read waits a second at most meanwhile (Windows adds half a second)
            ws.send(Message::text(r#"{"type":"hello"}"#)).unwrap();
            let got = ws.read().unwrap();
            (seen, got)
        });
        let mut ws = connect(&format!("http://127.0.0.1:{port}"), &"s".repeat(43), Some("c1")).unwrap();
        let quiet = ws.read();
        assert!(matches!(&quiet, Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)), "{quiet:?}");
        let hello = loop {
            match ws.read() {
                Ok(m) => break m,
                Err(tungstenite::Error::Io(_)) => continue,
                Err(e) => panic!("{e}"),
            }
        };
        assert_eq!(hello, Message::text(r#"{"type":"hello"}"#));
        ws.send(Message::text("bye")).unwrap();
        let ((uri, auth), got) = server.join().unwrap();
        assert_eq!((uri.as_str(), auth.as_str(), got), ("/v1/relay?client=desktop&v=2&computer=c1", format!("Bearer {}", "s".repeat(43)).as_str(), Message::text("bye")));
    }

    #[test]
    fn run_ids_fit_the_relay_and_hide_the_path_and_urls_follow_the_server() {
        let id = run_id("/Users/me/secret-repo/.practorum/run-1");
        assert!(id.len() == 24 && id.chars().all(|c| c.is_ascii_hexdigit()) && !id.contains("secret"));
        assert_eq!(relay_url("https://api.practorum.com", None).unwrap().as_str(), "wss://api.practorum.com/v1/relay?client=desktop&v=2");
        assert_eq!(relay_url("http://localhost:8787", None).unwrap().as_str(), "ws://localhost:8787/v1/relay?client=desktop&v=2");
        assert!(relay_url("ftp://x", None).is_err());
    }
}
