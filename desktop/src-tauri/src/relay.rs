// The relay (Pro and Team): while the signed-in account is entitled to `relay`, one WebSocket to
// `<api>/v1/relay?client=desktop` tells the user's phone or browser how runs move (`run.update`) and asks it about plans
// and merges that wait (`approval.request`, kind "plan" or "merge"). An `approval.answer` from there goes through the same
// commands as the app's own buttons (approve_run; revise_run with a note; reject_run; answer_merge, where a no sends the
// change back), and only for a plan or a merge this app asked about. Signed out, or without the entitlement, nothing connects. A dropped connection comes back after 1 s, 2 s, 4 s … up to 60 s.
//
// A run's id on the relay is a hash of its folder, so no path or repo name leaves the machine; its title (the brief's
// first line) and, for a plan, the features' descriptions do; for a merge the feature's description, the risk with its
// reasons (without the file names in them) and how many files and lines. A merge is asked under its own id,
// `<run id>:<hash of the feature and commit>`, so a late answer never counts for another change.

use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use tungstenite::client::IntoClientRequest as _;
use tungstenite::{Message, WebSocket};

/// 0 off, 1 connecting, 2 connected.
static STATE: AtomicU8 = AtomicU8::new(0);
const POLL: Duration = Duration::from_secs(3);
const PING: Duration = Duration::from_secs(30);
/// The server closes a socket that sends more than 30 messages in 10 s; the rest wait for the next poll.
const PER_POLL: usize = 8;
const ACTIVE: [&str; 5] = ["running", "paused", "awaiting", "merge_waiting", "acknowledge"];

pub fn state() -> &'static str {
    match STATE.load(Ordering::Relaxed) {
        2 => "connected",
        1 => "connecting",
        _ => "off",
    }
}

trait Stream: Read + Write + Send {
    /// The socket it reads from: on Windows a read timeout set on a clone of it does not count.
    fn tcp(&self) -> &TcpStream;
}
impl Stream for TcpStream {
    fn tcp(&self) -> &TcpStream { self }
}
impl Stream for rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
    fn tcp(&self) -> &TcpStream { &self.sock }
}

/// The session to connect with, when the account may use the relay.
fn wanted() -> Option<String> {
    crate::account::session().filter(|_| crate::account::entitled("relay"))
}

pub fn start() {
    std::thread::spawn(|| {
        let mut backoff = Duration::from_secs(1);
        loop {
            let Some(session) = wanted() else {
                STATE.store(0, Ordering::Relaxed);
                backoff = Duration::from_secs(1);
                std::thread::sleep(Duration::from_secs(10));
                continue;
            };
            STATE.store(1, Ordering::Relaxed);
            let began = Instant::now();
            if let Err(e) = connect(&crate::account::api_base(), &session).and_then(|ws| serve(ws, &session)) {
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

#[allow(deprecated)]   // ring, as preview.rs: already in the app through the updater
fn tls() -> Result<Arc<rustls::ClientConfig>, String> {
    use rustls_platform_verifier::BuilderVerifierExt as _;
    static CFG: LazyLock<Result<Arc<rustls::ClientConfig>, String>> = LazyLock::new(|| {
        let p = Arc::new(rustls::crypto::ring::default_provider());
        let c = rustls::ClientConfig::builder_with_provider(p).with_safe_default_protocol_versions().map_err(|e| e.to_string())?
            .with_platform_verifier().map_err(|e| e.to_string())?.with_no_client_auth();
        Ok(Arc::new(c))
    });
    CFG.clone()
}

/// The relay's URL for a server address: https → wss, http (a local server) → ws.
fn relay_url(base: &str) -> Result<url::Url, String> {
    let mut u = url::Url::parse(base).map_err(|_| format!("not a server address: {base}"))?;
    let ws = match u.scheme() { "https" => "wss", "http" => "ws", _ => return Err(format!("not a server address: {base}")) };
    u.set_scheme(ws).map_err(|_| "bad server address".to_string())?;
    u.set_path("/v1/relay");
    u.set_query(Some("client=desktop"));
    Ok(u)
}

fn connect(base: &str, session: &str) -> Result<WebSocket<Box<dyn Stream>>, String> {
    let url = relay_url(base)?;
    let host = url.host_str().ok_or("bad server address")?.to_string();
    let addr = (host.as_str(), url.port_or_known_default().unwrap_or(443)).to_socket_addrs().map_err(|e| e.to_string())?
        .next().ok_or("the server has no address")?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|e| e.to_string())?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(20)));   // the handshake
    let stream: Box<dyn Stream> = if url.scheme() == "wss" {
        let name = rustls::pki_types::ServerName::try_from(host).map_err(|e| e.to_string())?;
        Box::new(rustls::StreamOwned::new(rustls::ClientConnection::new(tls()?, name).map_err(|e| e.to_string())?, tcp))
    } else {
        Box::new(tcp)
    };
    let mut req = url.as_str().into_client_request().map_err(|e| e.to_string())?;
    req.headers_mut().insert("Authorization", format!("Bearer {session}").parse().map_err(|_| "bad session")?);
    let (ws, _) = tungstenite::client(req, stream).map_err(|e| format!("could not connect: {e}"))?;
    let _ = ws.get_ref().tcp().set_read_timeout(Some(Duration::from_secs(1)));   // from now on a read waits a second at most
    Ok(ws)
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

/// What the phone shows for a plan that waits: the run's title and its features.
fn summary(space: &str) -> String {
    let sp = Path::new(space);
    let features = crate::read_json(&sp.join("documents").join("features.json")).unwrap_or_default();
    let mut s = crate::run_title(sp);
    for f in features["features"].as_array().into_iter().flatten() {
        if let Some(d) = f["description"].as_str().or(f["id"].as_str()) {
            s.push_str("\n- ");
            s.push_str(d);
        }
    }
    let s: String = s.trim().chars().take(8000).collect();
    if s.is_empty() { "A plan waits for approval.".into() } else { s }
}

/// What the phone shows for a merge that waits. A reason's file names (after its ": ") stay here.
fn merge_summary(title: &str, m: &Value) -> String {
    let mut s = format!("{title}\nMerge: {}\n{}", m["description"].as_str().filter(|d| !d.is_empty()).or(m["feature"].as_str()).unwrap_or(""),
                        if m["risk"] == "high" { "High risk" } else { "Low risk" });
    for r in m["reasons"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        s += &format!("\n- {}", r.split(": ").next().unwrap_or(""));
    }
    let n = |k: &str, one: &str| { let n = m[k].as_u64().unwrap_or(0); format!("{n} {one}{}", if n == 1 { "" } else { "s" }) };
    s += &format!("\n{}, {}", n("files", "file"), n("lines", "line"));
    s.chars().take(8000).collect()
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
}

/// The messages for what changed since the last poll, at most PER_POLL (the rest go next time). A run first seen is sent
/// only while it is active, so connecting does not replay every old run.
fn changes(seen: &mut Seen, now: &[Run], summary: impl Fn(&str) -> String) -> Vec<Value> {
    let mut out = Vec::new();
    for r in now {
        if out.len() >= PER_POLL {
            break;
        }
        let known = seen.runs.get(&r.id);
        if !known.is_some_and(|(s, t)| *s == r.status && *t == r.title) {
            if known.is_some() || ACTIVE.contains(&r.status.as_str()) {
                out.push(json!({ "type": "run.update", "run_id": r.id, "state": r.status, "title": r.title }));
                if r.status == "awaiting" && !seen.asked.contains_key(&r.id) {
                    out.push(json!({ "type": "approval.request", "run_id": r.id, "kind": "plan", "summary": summary(&r.space) }));
                    seen.asked.insert(r.id.clone(), Asked::Plan(r.space.clone()));
                }
            }
            seen.runs.insert(r.id.clone(), (r.status.clone(), r.title.clone()));
        }
        for m in &r.merges {   // also while the status stays: another one can wait
            let id = merge_id(&r.id, m);
            if out.len() < PER_POLL && !seen.asked.contains_key(&id) {
                out.push(json!({ "type": "approval.request", "run_id": id, "kind": "merge", "summary": merge_summary(&r.title, m) }));
                let text = |k: &str| m[k].as_str().unwrap_or("").to_string();
                seen.asked.insert(id, Asked::Merge { space: r.space.clone(), feature: text("feature"), commit: text("commit") });
            }
        }
    }
    let runs = &seen.runs;
    let merges: HashSet<String> = now.iter().flat_map(|r| r.merges.iter().map(|m| merge_id(&r.id, m))).collect();
    seen.asked.retain(|id, a| match a {
        Asked::Plan(_) => runs.get(id).is_some_and(|(s, _)| s == "awaiting"),
        Asked::Merge { .. } => merges.contains(id),
    });
    out
}

#[derive(Debug, PartialEq)]
enum Decision {
    Approve,
    Revise(String),
    Reject,
}

/// An `approval.answer` for a plan or merge this app asked about (taken: one answer per request); None for anything else.
fn parse_answer(text: &str, asked: &mut HashMap<String, Asked>) -> Option<(Asked, Decision)> {
    let m: Value = serde_json::from_str(text).ok()?;
    if m["type"] != "approval.answer" {
        return None;
    }
    let approve = m["approve"].as_bool()?;
    let about = asked.remove(m["run_id"].as_str()?)?;
    let note = m["note"].as_str().map(str::trim).filter(|n| !n.is_empty());
    Some((about, match (approve, note) {
        (true, _) => Decision::Approve,
        (false, Some(n)) => Decision::Revise(n.to_string()),
        (false, None) => Decision::Reject,
    }))
}

/// The same commands the app's Approve, Request changes and Reject buttons call, and Merge and Send back.
fn apply(about: Asked, d: Decision) {
    let done = match (about, d) {
        (Asked::Plan(space), Decision::Approve) => crate::approve_run(space, None),
        (Asked::Plan(space), Decision::Revise(note)) => crate::revise_run(space, note, None),
        (Asked::Plan(space), Decision::Reject) => crate::reject_run(space, None).map(|_| ()),
        (Asked::Merge { space, feature, commit }, d) => {
            let ok = d == Decision::Approve;
            crate::merges::answer_merge(space, feature, commit, ok, if let Decision::Revise(note) = d { Some(note) } else { None })
        }
    };
    if let Err(e) = done {
        eprintln!("relay: could not apply an answer: {e}");
    }
}

fn serve(mut ws: WebSocket<Box<dyn Stream>>, session: &str) -> Result<(), String> {
    STATE.store(2, Ordering::Relaxed);
    let mut seen = Seen::default();
    let (mut polled, mut pinged) = (None::<Instant>, Instant::now());
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                if let Some((about, d)) = parse_answer(&t, &mut seen.asked) {
                    apply(about, d);
                    polled = None;   // send the run's new state now
                }
            }
            Ok(Message::Close(_)) => return Err("the server closed the relay".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.to_string()),
        }
        if polled.is_none_or(|t| t.elapsed() >= POLL) {
            polled = Some(Instant::now());
            if wanted().as_deref() != Some(session) {
                let _ = ws.close(None);
                let _ = ws.flush();
                return Ok(());
            }
            for m in changes(&mut seen, &runs_now(), summary) {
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
        let sum = |_: &str| String::new();
        let mut r = run("a", "merge_waiting");
        r.merges = vec![merge("f1", "c1")];
        let first = changes(&mut seen, std::slice::from_ref(&r), sum);
        assert_eq!((first.len(), first[0]["state"].as_str(), first[1]["type"].as_str(), first[1]["kind"].as_str()),
                   (2, Some("merge_waiting"), Some("approval.request"), Some("merge")), "{first:#?}");
        let id = first[1]["run_id"].as_str().unwrap().to_string();
        assert!(id.starts_with("a:") && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b':'), "an id the server takes: {id}");
        let text = first[1]["summary"].as_str().unwrap();
        assert_eq!(text, "title a\nMerge: Keep the session\nHigh risk\n- changes files about sign-in\n- is large\n1 file, 40 lines", "no file name leaves the machine");
        assert!(changes(&mut seen, std::slice::from_ref(&r), sum).is_empty(), "asked once");
        // another one waits while the run's status stays as it is
        r.merges.push(merge("f2", "c2"));
        let second = changes(&mut seen, std::slice::from_ref(&r), sum);
        assert_eq!((second.len(), second[0]["type"].as_str()), (1, Some("approval.request")));
        // the first one's commit changed: the old question is gone, so a late answer to it does nothing
        r.merges[0] = merge("f1", "c9");
        let third = changes(&mut seen, std::slice::from_ref(&r), sum);
        assert!(third.len() == 1 && third[0]["run_id"] != id.as_str());
        let answer = |id: &str, rest: &str| format!(r#"{{"type":"approval.answer","run_id":"{id}",{rest}}}"#);
        assert_eq!(parse_answer(&answer(&id, r#""approve":true"#), &mut seen.asked), None);
        let space = || "/r/.practorum/a".to_string();
        assert_eq!(parse_answer(&answer(third[0]["run_id"].as_str().unwrap(), r#""approve":false,"note":" smaller ""#), &mut seen.asked),
                   Some((Asked::Merge { space: space(), feature: "f1".into(), commit: "c9".into() }, Decision::Revise("smaller".into()))));
        assert_eq!(parse_answer(&answer(second[0]["run_id"].as_str().unwrap(), r#""approve":true"#), &mut seen.asked),
                   Some((Asked::Merge { space: space(), feature: "f2".into(), commit: "c2".into() }, Decision::Approve)));
        assert_eq!(parse_answer(&answer("a", r#""approve":true"#), &mut seen.asked), None, "no plan of this run was asked about");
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
        let sum = |sp: &str| format!("plan of {sp}");
        let first = changes(&mut seen, &[run("a", "running"), run("b", "done"), run("c", "awaiting")], sum);
        let kinds: Vec<(String, String)> = first.iter().map(|m| (m["type"].as_str().unwrap().into(), m["run_id"].as_str().unwrap().into())).collect();
        assert_eq!(kinds, [("run.update".into(), "a".into()), ("run.update".into(), "c".into()), ("approval.request".into(), "c".into())],
                   "an old finished run is not replayed");
        assert_eq!(first[2]["summary"], "plan of /r/.practorum/c");
        assert_eq!(first[2]["kind"], "plan");
        assert!(changes(&mut seen, &[run("a", "running"), run("b", "done"), run("c", "awaiting")], sum).is_empty(), "nothing changed");
        let next = changes(&mut seen, &[run("a", "done"), run("b", "failed"), run("c", "running")], sum);
        assert_eq!(next.iter().map(|m| m["state"].as_str().unwrap()).collect::<Vec<_>>(), ["done", "failed", "running"], "known runs: every change");
        assert!(seen.asked.is_empty(), "a plan no longer waiting is not answerable");
        let again = changes(&mut seen, &[run("c", "awaiting")], sum);
        assert_eq!(again.len(), 2, "a revised plan that waits again is asked about again");
        let many: Vec<Run> = (0..20).map(|i| run(&format!("n{i}"), "running")).collect();
        assert_eq!(changes(&mut seen, &many, sum).len(), PER_POLL);
        assert_eq!(changes(&mut seen, &many, sum).len(), PER_POLL, "the rest on the next poll");
    }

    #[test]
    fn only_an_answer_about_a_plan_the_app_asked_about_is_applied_once() {
        let mut asked = HashMap::from([("c".to_string(), Asked::Plan("/r/.practorum/c".into())), ("d".to_string(), Asked::Plan("/r/.practorum/d".into()))]);
        assert_eq!(parse_answer(r#"{"type":"approval.answer","run_id":"x","approve":true}"#, &mut asked), None, "not asked");
        assert_eq!(parse_answer(r#"{"type":"run.update","run_id":"c","approve":true}"#, &mut asked), None);
        assert_eq!(parse_answer(r#"{"type":"approval.answer","run_id":"c"}"#, &mut asked), None, "no decision");
        assert_eq!(parse_answer("not json", &mut asked), None);
        assert_eq!(parse_answer(r#"{"type":"approval.answer","run_id":"c","approve":true,"note":"ok"}"#, &mut asked),
                   Some((Asked::Plan("/r/.practorum/c".into()), Decision::Approve)));
        assert_eq!(parse_answer(r#"{"type":"approval.answer","run_id":"c","approve":true}"#, &mut asked), None, "answered already");
        assert_eq!(parse_answer(r#"{"type":"approval.answer","run_id":"d","approve":false,"note":" Use SQLite "}"#, &mut asked.clone()),
                   Some((Asked::Plan("/r/.practorum/d".into()), Decision::Revise("Use SQLite".into()))));
        assert_eq!(parse_answer(r#"{"type":"approval.answer","run_id":"d","approve":false,"note":"  "}"#, &mut asked),
                   Some((Asked::Plan("/r/.practorum/d".into()), Decision::Reject)));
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
        let mut ws = connect(&format!("http://127.0.0.1:{port}"), &"s".repeat(43)).unwrap();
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
        assert_eq!((uri.as_str(), auth.as_str(), got), ("/v1/relay?client=desktop", format!("Bearer {}", "s".repeat(43)).as_str(), Message::text("bye")));
    }

    #[test]
    fn run_ids_fit_the_relay_and_hide_the_path_and_urls_follow_the_server() {
        let id = run_id("/Users/me/secret-repo/.practorum/run-1");
        assert!(id.len() == 24 && id.chars().all(|c| c.is_ascii_hexdigit()) && !id.contains("secret"));
        assert_eq!(relay_url("https://api.practorum.com").unwrap().as_str(), "wss://api.practorum.com/v1/relay?client=desktop");
        assert_eq!(relay_url("http://localhost:8787").unwrap().as_str(), "ws://localhost:8787/v1/relay?client=desktop");
        assert!(relay_url("ftp://x").is_err());
    }
}
