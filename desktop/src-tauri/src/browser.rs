// The agent's requests to the Browser panel (practorum/browser_mcp.py) and the panel's answers.
//
// While a chat's Browser panel is open the app keeps `browser.on` in the chat folder; only then does a chat turn get
// the browser tools. Each tool call files `browser/requests/<r>.json`; the panel takes it here (renamed `.taken`,
// read and removed), runs it in its own tab through the page's preview script and answers through answer_browser_request. A request is
// checked here first: a known tool, its arguments of the right shape and size (the page's script checks the rest).
// The answer is text from a local page: capped, and only ever written to this chat's responses folder.

use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, Once};

use crate::desk::{files::Folder, seconds, OLD};

const TOOLS: &[&str] = &["navigate", "snapshot", "click", "type", "console", "requests", "list_tabs", "reopen"];
const MAX_ANSWER: usize = 16 * 1024;
const REQUEST_MAX: u64 = 64 * 1024;

/// The requests taken and not answered yet: the chat's folder and the id. Not kept on disk, where the agent could write one.
fn open() -> MutexGuard<'static, HashSet<(PathBuf, String)>> {
    static OPEN: LazyLock<Mutex<HashSet<(PathBuf, String)>>> = LazyLock::new(Mutex::default);
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}

fn valid_rid(rid: &str) -> bool {
    rid.len() == 14 && rid.starts_with("b-") && rid[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_ref(r: &str) -> bool {
    (2..=7).contains(&r.len()) && r.starts_with('e') && r[1..].bytes().all(|b| b.is_ascii_digit())
}

/// The request's tool and arguments when they are ones the panel runs, else why not.
fn check(r: &Value) -> Result<(String, Value), String> {
    let tool = r["tool"].as_str().unwrap_or("");
    if !TOOLS.contains(&tool) { return Err("unknown tool".into()) }
    let a = &r["args"];
    let args = match tool {
        "navigate" => {
            let url = a["url"].as_str().unwrap_or("");
            let u = url::Url::parse(url).map_err(|_| "not a web address")?;
            // http or https, as practorum/browser_mcp.py local_url offers them (the proxy speaks TLS to a local server)
            if url.len() > 2000 || !matches!(u.scheme(), "http" | "https") || !matches!(u.host_str(), Some("localhost" | "127.0.0.1"))
                || !u.username().is_empty() || u.password().is_some() {
                return Err("only local dev-server pages open in the panel".into());
            }
            json!({"url": url})
        }
        "click" | "type" => {
            let r = a["ref"].as_str().unwrap_or("");
            if !valid_ref(r) { return Err("a bad element ref".into()) }
            if tool == "click" { json!({"ref": r}) } else {
                let text: String = a["text"].as_str().unwrap_or("").chars().take(2000).collect();
                json!({"ref": r, "text": text})
            }
        }
        "reopen" => match a["index"].as_u64() {
            Some(i @ 1..=10) => json!({"index": i}),
            _ => return Err("a bad tab number".into()),
        },
        _ => json!({}),
    };
    Ok((tool.to_string(), args))
}

/// A chat's folder. The agent can write in it, so no link is followed there.
fn folder(root: &Path, chat: &str) -> Result<Folder, String> {
    Folder::open(&crate::chat_dir(root, chat)?).ok_or("no such chat".into())
}

fn respond(browser: &Folder, rid: &str, v: &Value) -> Result<(), String> {
    browser.put("responses", &format!("{rid}.json"), v.to_string().as_bytes()).map_err(|e| e.to_string())
}

/// The chat's Browser panel opened or closed: the agent may use the browser tools only while it is open.
fn panel(root: &Path, chat: &str, open: bool) -> Result<(), String> {
    let d = folder(root, chat)?;
    if open { d.write("browser.on", b"").map_err(|e| e.to_string()) } else { d.remove("browser.on"); Ok(()) }
}

/// New requests for this chat's panel, oldest first; each one is taken (renamed `.taken`) so it runs once.
fn take(root: &Path, chat: &str) -> Vec<Value> {
    let Some(browser) = folder(root, chat).ok().and_then(|d| d.sub("browser")) else { return vec![] };
    let Some(req) = browser.sub("requests") else { return vec![] };
    let mut found: Vec<(f64, Value)> = Vec::new();
    for name in req.names() {
        let Some(rid) = name.strip_suffix(".json") else { continue };
        let (key, taken) = ((root.join(chat), rid.to_string()), format!("{rid}.taken"));
        if !valid_rid(rid) || open().contains(&key) || req.rename(&name, &taken).is_err() {
            req.remove(&name);
            continue;
        }
        let r = req.read(&taken, REQUEST_MAX);
        req.remove(&taken);  // a link goes, never what it points to; a password that was typed must not wait for the answer
        let Some(r) = r else { continue };
        let r: Value = serde_json::from_slice(&r).unwrap_or_default();
        // nobody waits for one so old: the tool gives up 30 seconds after it filed it (practorum/browser_mcp.py)
        let fresh = r["at"].as_f64().is_some_and(|at| (seconds() - at).abs() <= OLD);
        match if fresh { check(&r) } else { Err("it is too old, ask again".into()) } {
            Ok((tool, args)) => {
                open().insert(key);
                found.push((r["at"].as_f64().unwrap_or(0.0),
                    json!({"id": rid, "tool": tool, "args": args, "turn": r["turn"].as_f64().unwrap_or(0.0)})));
            }
            Err(why) => {
                let _ = respond(&browser, rid, &json!({"ok": false, "text": format!("The panel refused the request: {why}.")}));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|x| x.1).collect()
}

/// The panel's answer to a request it took: capped text, ok or not; `stop` ends the tools for the agent's turn.
fn answer(root: &Path, chat: &str, id: &str, ok: bool, text: &str, stop: bool) -> Result<(), String> {
    let d = folder(root, chat)?;
    if !open().remove(&(root.join(chat), id.to_string())) { return Err("no such request".into()) }
    let mut text = text.to_string();
    if text.len() > MAX_ANSWER {
        let mut end = MAX_ANSWER;
        while !text.is_char_boundary(end) { end -= 1 }
        text.truncate(end);
    }
    respond(&d.sub("browser").ok_or("a bad browser folder")?, id, &json!({"ok": ok, "text": text, "stop": stop}))
}

/// What a quit or a crash left in any chat: requests, which may hold a password, and answers that came too late, with the
/// text of a page. An agent that still runs may wait for a new one, so only a taken request goes at any age.
fn clear_left(root: &Path) {
    for chat in fs::read_dir(root).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()) {
        let Some(browser) = folder(root, &chat).ok().and_then(|d| d.sub("browser")) else { continue };
        for dir in ["requests", "responses"].iter().filter_map(|n| browser.sub(n)) {
            for name in dir.names() {
                let old = || dir.modified(&name).and_then(|t| t.elapsed().ok()).is_none_or(|t| t.as_secs_f64() > OLD);
                if name.split_once('.').is_some_and(|(rid, end)| valid_rid(rid) && (end == "taken" || matches!(end, "json" | "tmp" | "json.tmp") && old())) {
                    dir.remove(&name);
                }
            }
        }
    }
}

/// Clears what the last run left, once: the first take waits for it, so it never meets a request of this run.
pub fn start() {
    static CLEARED: Once = Once::new();
    CLEARED.call_once(|| clear_left(&crate::chats_root()));
}

#[tauri::command(async)]
pub fn browser_panel(chat: String, open: bool) -> Result<(), String> {
    panel(&crate::chats_root(), &chat, open)
}

#[tauri::command(async)]
pub fn take_browser_requests(chat: String) -> Vec<Value> {
    start();
    take(&crate::chats_root(), &chat)
}

#[tauri::command(async)]
pub fn answer_browser_request(chat: String, id: String, ok: bool, text: String, stop: bool) -> Result<(), String> {
    answer(&crate::chats_root(), &chat, &id, ok, &text, stop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (PathBuf, PathBuf) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("browser-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let d = root.join("abc123");
        fs::create_dir_all(d.join("browser").join("requests")).unwrap();
        (root, d)
    }

    /// `at` in the body: seconds from now.
    fn file(d: &Path, rid: &str, mut body: Value) {
        body["at"] = json!(seconds() + body["at"].as_f64().unwrap_or(0.0));
        fs::write(d.join("browser").join("requests").join(format!("{rid}.json")), body.to_string()).unwrap();
    }

    fn response(d: &Path, rid: &str) -> Value {
        serde_json::from_str(&fs::read_to_string(d.join("browser").join("responses").join(format!("{rid}.json"))).unwrap()).unwrap()
    }

    fn names(d: &Path, sub: &str) -> Vec<String> {
        let mut n: Vec<_> = fs::read_dir(d.join("browser").join(sub)).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        n.sort();
        n
    }

    #[test]
    fn the_panel_file_follows_the_panel() {
        let (root, d) = setup();
        panel(&root, "abc123", true).unwrap();
        assert!(d.join("browser.on").is_file());
        panel(&root, "abc123", false).unwrap();
        assert!(!d.join("browser.on").exists());
        assert!(panel(&root, "../x", true).is_err() && panel(&root, "fff", true).is_err(), "a bad or missing chat");
    }

    #[test]
    fn navigate_takes_a_local_http_or_https_page_only() {
        let nav = |url: &str| check(&json!({"tool": "navigate", "args": {"url": url}})).is_ok();
        for ok in ["http://localhost:5173/a", "https://localhost:8443/", "https://127.0.0.1:3000/x"] { assert!(nav(ok), "{ok}") }
        for bad in ["https://evil.test/", "ftp://localhost/", "http://user:pw@localhost:3000/", "https://localhost.evil.test/", "file:///etc/passwd"] {
            assert!(!nav(bad), "{bad}")
        }
    }

    #[test]
    fn requests_are_taken_once_checked_and_answered_capped() {
        let (root, d) = setup();
        file(&d, "b-000000000001", json!({"id": "b-000000000001", "tool": "snapshot", "args": {}, "at": 2.0}));
        file(&d, "b-000000000002", json!({"tool": "navigate", "args": {"url": "http://localhost:5173/a"}, "at": 1.0, "turn": 0.5}));
        file(&d, "b-000000000003", json!({"tool": "navigate", "args": {"url": "https://evil.test/"}, "at": 3.0}));
        file(&d, "b-000000000004", json!({"tool": "click", "args": {"ref": "#save"}, "at": 4.0}));
        file(&d, "b-000000000005", json!({"tool": "eval", "args": {"js": "x"}, "at": 5.0}));
        file(&d, "b-000000000006", json!({"tool": "reopen", "args": {"index": 99}, "at": 6.0}));
        file(&d, "bad", json!({"tool": "snapshot"}));
        let got = take(&root, "abc123");
        assert!(names(&d, "requests").is_empty(), "read once, the files go: one may hold a password that was typed");
        assert_eq!(got.iter().map(|r| r["tool"].as_str().unwrap()).collect::<Vec<_>>(), ["navigate", "snapshot"], "oldest first");
        assert_eq!(got[0]["turn"], 0.5, "which turn of the agent filed it");
        assert!(take(&root, "abc123").is_empty(), "each runs once");
        file(&d, "b-000000000001", json!({"tool": "console", "args": {}}));
        assert!(take(&root, "abc123").is_empty() && names(&d, "requests").is_empty(), "the same id again while it is open");
        for rid in ["b-000000000003", "b-000000000004", "b-000000000005", "b-000000000006"] {
            let r = response(&d, rid);
            assert!(r["ok"] == false && r["text"].as_str().unwrap().contains("refused"), "{rid}: {r}");
        }
        assert!(!d.join("browser/requests/bad.json").exists());
        answer(&root, "abc123", "b-000000000001", true, &"é".repeat(20000), false).unwrap();
        let r = response(&d, "b-000000000001");
        assert!(r["ok"] == true && r["text"].as_str().unwrap().len() <= MAX_ANSWER && r["stop"] == false);
        assert!(answer(&root, "abc123", "b-000000000001", true, "again", false).is_err(), "answered once");
        assert!(answer(&root, "abc123", "b-000000000009", true, "never asked", false).is_err());
        fs::write(d.join("browser/requests/b-00000000000b.taken"), "{}").unwrap();
        assert!(answer(&root, "abc123", "b-00000000000b", true, "planted", false).is_err(), "only what the app took counts, not a file");
        answer(&root, "abc123", "b-000000000002", false, "stopped", true).unwrap();
        assert_eq!(response(&d, "b-000000000002")["stop"], true);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_request_is_dropped_without_reading_it() {
        let (root, d) = setup();
        let secret = root.join("secret.json");
        fs::write(&secret, json!({"tool": "snapshot", "args": {}, "at": seconds()}).to_string()).unwrap();   // new enough to run, were it read
        std::os::unix::fs::symlink(&secret, d.join("browser/requests/b-00000000000a.json")).unwrap();
        assert!(take(&root, "abc123").is_empty());
        assert!(secret.is_file(), "what a link points to stays");
    }

    #[test]
    fn what_a_crash_left_goes_at_the_next_start() {
        let (root, d) = setup();
        let typed = json!({"tool": "type", "args": {"ref": "e1", "text": "hunter2"}}).to_string();
        let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::create_dir_all(d.join("browser/responses")).unwrap();
        for (name, old) in [("b-000000000001.taken", false), ("b-000000000002.json", true), ("b-000000000003.tmp", true),
                            ("b-000000000004.json", false), ("notes.taken", true)] {
            let p = d.join("browser/requests").join(name);
            fs::write(&p, &typed).unwrap();
            if old { fs::File::options().write(true).open(p).unwrap().set_modified(hour_ago).unwrap() }
        }
        for (name, old) in [("b-000000000005.json", true), ("b-000000000006.json.tmp", true), ("b-000000000007.json", false), ("notes.json", true)] {
            let p = d.join("browser/responses").join(name);
            fs::write(&p, "{}").unwrap();
            if old { fs::File::options().write(true).open(p).unwrap().set_modified(hour_ago).unwrap() }
        }
        clear_left(&root);
        assert_eq!(names(&d, "requests"), ["b-000000000004.json", "notes.taken"], "a new request still waits, and what is none is not touched");
        assert_eq!(names(&d, "responses"), ["b-000000000007.json", "notes.json"], "an agent may still read a new answer");
    }

    #[test]
    fn a_request_nobody_waits_for_any_more_is_refused() {
        let (root, d) = setup();
        let typed = |at: f64| json!({"tool": "type", "args": {"ref": "e1", "text": "x"}, "at": at});
        file(&d, "b-000000000001", typed(-61.0));
        file(&d, "b-000000000002", typed(100.0));
        file(&d, "b-000000000003", typed(-31.0));   // the panel was busy for all of the 30 seconds the tool waits
        fs::write(d.join("browser/requests/b-000000000004.json"), json!({"tool": "snapshot", "at": "now"}).to_string()).unwrap();
        let got = take(&root, "abc123");
        assert_eq!(got.iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), ["b-000000000003"]);
        for rid in ["b-000000000001", "b-000000000002", "b-000000000004"] {
            let r = response(&d, rid);
            assert!(r["ok"] == false && r["text"].as_str().unwrap().contains("too old"), "{rid}: {r}");
        }
        assert!(names(&d, "requests").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_or_file_swapped_for_a_link_is_not_followed() {
        use std::os::unix::fs::symlink;
        let (root, d) = setup();
        let out = root.join("out");
        fs::create_dir_all(out.join("requests")).unwrap();
        fs::write(out.join("mine"), "mine").unwrap();
        // the panel's file
        symlink(out.join("mine"), d.join("browser.on")).unwrap();
        panel(&root, "abc123", true).unwrap();
        assert!(fs::symlink_metadata(d.join("browser.on")).unwrap().is_file());
        // the answers' folder
        file(&d, "b-000000000001", json!({"tool": "snapshot", "args": {}}));
        assert_eq!(take(&root, "abc123").len(), 1);
        symlink(&out, d.join("browser/responses")).unwrap();
        assert!(answer(&root, "abc123", "b-000000000001", true, "x", false).is_err());
        // the whole folder: nothing is taken, answered or cleared through it
        file(&d, "b-000000000002", json!({"tool": "snapshot", "args": {}}));
        assert_eq!(take(&root, "abc123").len(), 1);
        fs::rename(d.join("browser"), d.join("old")).unwrap();
        symlink(&out, d.join("browser")).unwrap();
        file(&d, "b-000000000003", json!({"tool": "snapshot", "args": {}}));
        fs::write(out.join("requests/b-000000000004.taken"), "{}").unwrap();
        assert!(take(&root, "abc123").is_empty());
        assert!(answer(&root, "abc123", "b-000000000002", true, "x", false).is_err());
        clear_left(&root);
        assert_eq!(names(&d, "requests"), ["b-000000000003.json", "b-000000000004.taken"]);
        // the chat's own folder
        symlink(&d, root.join("def456")).unwrap();
        assert!(panel(&root, "def456", true).is_err());
        let mut there: Vec<_> = fs::read_dir(&out).unwrap().flatten().map(|e| e.file_name()).collect();
        there.sort();
        assert_eq!((there, fs::read_to_string(out.join("mine")).unwrap()), (vec!["mine".into(), "requests".into()], "mine".into()), "nothing new");
    }
}
