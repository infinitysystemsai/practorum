// The agent's requests to the Browser panel (practorum/browser_mcp.py) and the panel's answers.
//
// While a chat's Browser panel is open the app keeps `browser.on` in the chat folder; only then does a chat turn get
// the browser tools. Each tool call files `browser/requests/<r>.json`; the panel takes it here (renamed `.taken`),
// runs it in its own tab through the page's preview script and answers through answer_browser_request. A request is
// checked here first: a known tool, its arguments of the right shape and size (the page's script checks the rest).
// The answer is text from a local page: capped, and only ever written to this chat's responses folder.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const TOOLS: &[&str] = &["navigate", "snapshot", "click", "type", "console", "requests", "list_tabs", "reopen"];
const MAX_ANSWER: usize = 16 * 1024;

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

fn dir_of(root: &Path, chat: &str) -> Result<PathBuf, String> {
    let d = crate::chat_dir(root, chat)?;
    if !fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir()) { return Err("no such chat".into()) }
    Ok(d)
}

fn respond(d: &Path, rid: &str, v: &Value) -> Result<(), String> {
    let res = d.join("browser").join("responses");
    if fs::symlink_metadata(&res).is_ok_and(|m| !m.is_dir()) { return Err("a bad responses folder".into()) }
    fs::create_dir_all(&res).map_err(|e| e.to_string())?;
    let tmp = res.join(format!("{rid}.json.tmp"));
    fs::write(&tmp, v.to_string()).and_then(|_| fs::rename(&tmp, res.join(format!("{rid}.json")))).map_err(|e| e.to_string())
}

/// The chat's Browser panel opened or closed: the agent may use the browser tools only while it is open.
fn panel(root: &Path, chat: &str, open: bool) -> Result<(), String> {
    let f = dir_of(root, chat)?.join("browser.on");
    if open { fs::write(f, "").map_err(|e| e.to_string()) } else { let _ = fs::remove_file(f); Ok(()) }
}

/// New requests for this chat's panel, oldest first; each one is taken (renamed `.taken`) so it runs once.
fn take(root: &Path, chat: &str) -> Vec<Value> {
    let Ok(d) = dir_of(root, chat) else { return vec![] };
    let req = d.join("browser").join("requests");
    if !fs::symlink_metadata(&req).is_ok_and(|m| m.is_dir()) { return vec![] }  // none yet, or a link: never read through it
    let mut found: Vec<(f64, Value)> = Vec::new();
    for f in fs::read_dir(&req).into_iter().flatten().flatten() {
        let p = f.path();
        if p.extension().is_none_or(|x| x != "json") { continue }
        let rid = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let plain = fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() && m.len() < 64 * 1024);
        let taken = p.with_extension("taken");
        if !plain || !valid_rid(&rid) || fs::rename(&p, &taken).is_err() {
            let _ = fs::remove_file(&p);  // a link goes, never what it points to
            continue;
        }
        let r: Value = fs::read_to_string(&taken).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
        match check(&r) {
            Ok((tool, args)) => found.push((r["at"].as_f64().unwrap_or(0.0),
                json!({"id": rid, "tool": tool, "args": args, "turn": r["turn"].as_f64().unwrap_or(0.0)}))),
            Err(why) => {
                let _ = respond(&d, &rid, &json!({"ok": false, "text": format!("The panel refused the request: {why}.")}));
                let _ = fs::remove_file(&taken);
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|x| x.1).collect()
}

/// The panel's answer to a request it took: capped text, ok or not; `stop` ends the tools for the agent's turn.
fn answer(root: &Path, chat: &str, id: &str, ok: bool, text: &str, stop: bool) -> Result<(), String> {
    let d = dir_of(root, chat)?;
    let taken = d.join("browser").join("requests").join(format!("{id}.taken"));
    if !valid_rid(id) || !fs::symlink_metadata(&taken).is_ok_and(|m| m.is_file()) { return Err("no such request".into()) }
    let mut text = text.to_string();
    if text.len() > MAX_ANSWER {
        let mut end = MAX_ANSWER;
        while !text.is_char_boundary(end) { end -= 1 }
        text.truncate(end);
    }
    respond(&d, id, &json!({"ok": ok, "text": text, "stop": stop}))?;
    let _ = fs::remove_file(taken);
    Ok(())
}

#[tauri::command(async)]
pub fn browser_panel(chat: String, open: bool) -> Result<(), String> {
    panel(&crate::chats_root(), &chat, open)
}

#[tauri::command(async)]
pub fn take_browser_requests(chat: String) -> Vec<Value> {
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

    fn file(d: &Path, rid: &str, body: Value) {
        fs::write(d.join("browser").join("requests").join(format!("{rid}.json")), body.to_string()).unwrap();
    }

    fn response(d: &Path, rid: &str) -> Value {
        serde_json::from_str(&fs::read_to_string(d.join("browser").join("responses").join(format!("{rid}.json"))).unwrap()).unwrap()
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
        assert_eq!(got.iter().map(|r| r["tool"].as_str().unwrap()).collect::<Vec<_>>(), ["navigate", "snapshot"], "oldest first");
        assert_eq!(got[0]["turn"], 0.5, "which turn of the agent filed it");
        assert!(take(&root, "abc123").is_empty(), "each runs once");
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
        answer(&root, "abc123", "b-000000000002", false, "stopped", true).unwrap();
        assert_eq!(response(&d, "b-000000000002")["stop"], true);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_request_is_dropped_without_reading_it() {
        let (root, d) = setup();
        let secret = root.join("secret.json");
        fs::write(&secret, json!({"tool": "snapshot", "args": {}}).to_string()).unwrap();
        std::os::unix::fs::symlink(&secret, d.join("browser/requests/b-00000000000a.json")).unwrap();
        assert!(take(&root, "abc123").is_empty());
        assert!(secret.is_file(), "what a link points to stays");
    }
}
