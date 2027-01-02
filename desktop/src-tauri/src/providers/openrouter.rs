// Connect OpenRouter: the user signs in to their own OpenRouter account in the browser, and the key OpenRouter makes for
// this app becomes a model source. No key to copy; they pay OpenRouter.
// The flow: https://openrouter.ai/docs/guides/overview/auth/oauth.md

use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use url::Url;

use super::{id_of, load, save, store, TEST_TIMEOUT};
use crate::connectors::{curl, oauth};
use crate::keychain::Keychain;

const SITE: &str = "https://openrouter.ai";
const BASE_URL: &str = "https://openrouter.ai/api/v1";
const WAIT: Duration = Duration::from_secs(300);
/// The first models of a new source: OpenRouter's "latest" names, which do not go old.
const MODELS: [&str; 3] = ["~openai/gpt-terra-latest", "~deepseek/deepseek-pro-latest", "~z-ai/glm-latest"];

/// Save the key as the OpenRouter source: the one the user has (only its key changes), else a new one. A source at
/// another address is not it: the key would go to that address. Returns the sources and its id.
pub fn keep(path: &Path, kc: &dyn Keychain, key: &str) -> Result<(Vec<Value>, String), String> {
    let list = load(path);
    let taken = |id: &str| list.iter().any(|p| id_of(p) == id);
    let (source, original) = match list.iter().find(|p| p["kind"] == "openrouter" && p["base_url"] == BASE_URL) {
        Some(p) => {
            let mut p = p.clone();
            p.as_object_mut().map(|p| p.remove("key_source"));
            let id = id_of(&p).to_string();
            (p, Some(id))
        }
        None => {
            let id = std::iter::once("openrouter".to_string()).chain((2..).map(|n| format!("openrouter-{n}"))).find(|id| !taken(id));
            (json!({ "id": id, "name": "OpenRouter", "kind": "openrouter", "base_url": BASE_URL, "models": MODELS }), None)
        }
    };
    let list = save(path, kc, &source, Some(key), original.as_deref(), |_| false)?;
    Ok((list, id_of(&source).to_string()))
}

/// Run the whole sign-in; `open` shows the page in the browser.
pub fn connect(path: &Path, kc: &dyn Keychain, site: &str, open: &dyn Fn(&str) -> Result<(), String>,
               cancelled: &dyn Fn() -> bool, wait: Duration) -> Result<(Vec<Value>, String), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("could not listen for the browser: {e}"))?;
    // OpenRouter takes any port of "localhost", and names no other address of this computer
    let back = format!("http://localhost:{}/callback", listener.local_addr().map_err(|e| e.to_string())?.port());
    let (verifier, state) = (oauth::random::<32>()?, oauth::random::<16>()?);
    let auth = Url::parse_with_params(&format!("{site}/auth"), [("callback_url", back.as_str()), ("code_challenge", &oauth::challenge(&verifier)),
        ("code_challenge_method", "S256"), ("state", &state), ("key_label", "Practorum")]).map_err(|e| e.to_string())?;
    open(auth.as_str())?;
    let code = oauth::wait_for_code(&listener, &state, None, cancelled, wait)?;
    drop(listener);
    let body = json!({ "code": code, "code_verifier": verifier, "code_challenge_method": "S256" }).to_string();
    let reply = curl("POST", &format!("{site}/api/v1/auth/keys"), &[("Content-Type", "application/json"), ("Accept", "application/json")],
                     Some(&body), Instant::now() + TEST_TIMEOUT)?;
    if !(200..300).contains(&reply.0) {
        return Err(oauth::readable(&format!("OpenRouter refused the code: {}", oauth::http_error(&reply)).replace(&code, "••••")));
    }
    let answer: Value = serde_json::from_str(&reply.2).unwrap_or_default();
    let key = answer["key"].as_str().map(str::trim).filter(|k| !k.is_empty()).ok_or("OpenRouter's answer has no key")?;
    if cancelled() {
        return Err("sign-in cancelled".into());
    }
    keep(path, kc, key)
}

// ---------- commands ----------

static TURN: AtomicU64 = AtomicU64::new(0);

/// One sign-in at a time: a cancel or a newer sign-in ends the one before.
struct Turn(u64);

impl Turn {
    fn new() -> Turn {
        Turn(TURN.fetch_add(1, Ordering::SeqCst) + 1)
    }
    fn over(&self) -> bool {
        TURN.load(Ordering::SeqCst) != self.0
    }
}

#[tauri::command(async)]
pub fn connect_openrouter() -> Result<Value, String> {
    crate::managed::sources()?;
    let turn = Turn::new();
    let (path, kc) = store();
    let open = |u: &str| tauri_plugin_opener::open_url(u, None::<&str>).map_err(|e| format!("could not open the browser: {e}"));
    let (list, id) = connect(&path, kc, SITE, &open, &|| turn.over(), WAIT)?;
    Ok(json!({ "providers": list, "id": id }))
}

#[tauri::command]
pub fn cancel_openrouter() {
    TURN.fetch_add(1, Ordering::SeqCst);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::connectors::oauth::challenge;
    use crate::keychain::{provider_account, MemKeychain};
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(20);

    fn setup(name: &str) -> (PathBuf, MemKeychain) {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-or-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        (dir.join("providers.json"), MemKeychain::default())
    }

    /// OpenRouter: answers one request, and hands over its first line and body.
    fn site(status: u16, reply: &'static str) -> (String, JoinHandle<(String, String)>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        (url, std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut first, mut len) = (String::new(), 0usize);
            r.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() { break; }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length: ") { len = v.trim().parse().unwrap(); }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            write!(&s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
            (first, String::from_utf8(body).unwrap())
        }))
    }

    type Seen = Arc<Mutex<Vec<String>>>;

    /// The browser: notes the sign-in address, then calls the app back with each query ("STATE" is the real one) and notes the answers.
    fn browser(queries: &'static [&'static str], seen: Seen) -> impl Fn(&str) -> Result<(), String> {
        move |auth: &str| {
            let (auth, seen) = (url::Url::parse(auth).unwrap(), seen.clone());
            seen.lock().unwrap().push(auth.to_string());
            std::thread::spawn(move || {
                let get = |k: &str| auth.query_pairs().find(|(n, _)| n == k).unwrap().1.into_owned();
                let back = url::Url::parse(&get("callback_url")).unwrap();
                assert_eq!((back.host_str(), back.path()), (Some("localhost"), "/callback"));
                for q in queries {
                    let mut s = TcpStream::connect(("127.0.0.1", back.port().unwrap())).unwrap();
                    write!(s, "GET /callback?{} HTTP/1.1\r\nHost: localhost\r\n\r\n", q.replace("STATE", &get("state"))).unwrap();
                    let mut answer = String::new();
                    s.read_to_string(&mut answer).unwrap();
                    seen.lock().unwrap().push(answer);
                }
            });
            Ok(())
        }
    }

    #[test]
    fn a_sign_in_adds_the_source_and_keeps_the_key_in_the_keychain() {
        let (path, kc) = setup("new");
        let (url, site) = site(200, r#"{"key":"sk-or-1","user_id":"u"}"#);
        let seen = Seen::default();
        let (list, id) = connect(&path, &kc, &url, &browser(&["code=c-1&state=STATE"], seen.clone()), &|| false, LONG).unwrap();
        assert_eq!((id.as_str(), list.len()), ("openrouter", 1));
        assert_eq!(list[0], json!({ "id": "openrouter", "name": "OpenRouter", "kind": "openrouter", "base_url": "https://openrouter.ai/api/v1",
                                    "models": MODELS, "key": { "keychain": true } }));
        assert_eq!(kc.get(&provider_account("openrouter")).unwrap().as_deref(), Some("sk-or-1"));
        assert!(!std::fs::read_to_string(&path).unwrap().contains("sk-or-1"));

        let (first, body) = site.join().unwrap();
        let sent: Value = serde_json::from_str(&body).unwrap();
        assert!(first.starts_with("POST /api/v1/auth/keys "), "{first}");
        assert_eq!((&sent["code"], &sent["code_challenge_method"]), (&json!("c-1"), &json!("S256")));
        let auth = url::Url::parse(&seen.lock().unwrap()[0]).unwrap();
        let get = |k: &str| auth.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
        assert_eq!(auth.path(), "/auth");
        assert_eq!(get("code_challenge"), Some(challenge(sent["code_verifier"].as_str().unwrap())));
        assert_eq!((get("code_challenge_method").as_deref(), get("key_label").as_deref()), (Some("S256"), Some("Practorum")));
    }

    #[test]
    fn a_second_sign_in_changes_only_the_key() {
        let (path, kc) = setup("again");
        let mine = json!({ "id": "router", "name": "Mine", "kind": "openrouter", "base_url": BASE_URL, "models": ["a/b"], "key_source": "env:X" });
        save(&path, &kc, &mine, None, None, |_| false).unwrap();
        let (list, id) = keep(&path, &kc, "sk-or-2").unwrap();
        assert_eq!(id, "router");
        assert_eq!(list, [json!({ "id": "router", "name": "Mine", "kind": "openrouter", "base_url": BASE_URL, "models": ["a/b"], "key": { "keychain": true } })]);
        assert_eq!(kc.get(&provider_account("router")).unwrap().as_deref(), Some("sk-or-2"));
    }

    #[test]
    fn a_source_at_another_address_never_gets_the_key() {
        let (path, kc) = setup("other");
        let other = json!({ "id": "openrouter", "name": "Gateway", "kind": "openrouter", "base_url": "https://gw.example.test/v1", "models": ["m"] });
        save(&path, &kc, &other, None, None, |_| false).unwrap();
        let (list, id) = keep(&path, &kc, "sk-or-3").unwrap();
        assert_eq!((id.as_str(), &list[0]), ("openrouter-2", &other));
        assert_eq!(kc.get(&provider_account("openrouter")).unwrap(), None);
        assert_eq!(kc.get(&provider_account("openrouter-2")).unwrap().as_deref(), Some("sk-or-3"));
    }

    #[test]
    fn a_no_in_the_browser_ends_the_wait() {
        let (path, kc) = setup("no");
        let start = Instant::now();
        let e = connect(&path, &kc, "http://127.0.0.1:1", &browser(&["error=access_denied"], Seen::default()), &|| false, LONG).unwrap_err();
        assert!(e.contains("refused") && start.elapsed() < Duration::from_secs(5), "{e}");
        assert!(!path.exists());
        // OpenRouter's rules do not name what a "no" carries, only that it has no state: a bare call back is one too
        let start = Instant::now();
        let e = connect(&path, &kc, "http://127.0.0.1:1", &browser(&[""], Seen::default()), &|| false, Duration::from_secs(8)).unwrap_err();
        assert!(e.contains("refused") && start.elapsed() < Duration::from_secs(5), "{e}");
    }

    #[test]
    fn a_code_with_a_wrong_state_is_not_taken() {
        let (path, kc) = setup("state");
        let (url, site) = site(200, r#"{"key":"sk-or-4"}"#);
        let seen = Seen::default();
        connect(&path, &kc, &url, &browser(&["code=bad&state=wrong", "code=bad", "code=good&state=STATE"], seen.clone()), &|| false, LONG).unwrap();
        assert!(seen.lock().unwrap()[1..3].iter().all(|a| a.starts_with("HTTP/1.1 400")));
        assert!(site.join().unwrap().1.contains(r#""code":"good""#));
    }

    #[test]
    fn a_refused_code_says_so_and_saves_nothing() {
        let (path, kc) = setup("refused");
        let (url, _site) = site(403, "bad code c-secret");
        let e = connect(&path, &kc, &url, &browser(&["code=c-secret&state=STATE"], Seen::default()), &|| false, LONG).unwrap_err();
        assert!(e.contains("HTTP 403") && !e.contains("c-secret"), "{e}");
        assert!(!path.exists());
    }

    #[test]
    fn an_answer_without_a_key_saves_nothing() {
        let (path, kc) = setup("nokey");
        let (url, _site) = site(200, r#"{"key":""}"#);
        let e = connect(&path, &kc, &url, &browser(&["code=c&state=STATE"], Seen::default()), &|| false, LONG).unwrap_err();
        assert!(e.contains("no key") && !path.exists(), "{e}");
    }

    #[test]
    fn a_cancel_ends_the_wait() {
        let (path, kc) = setup("cancel");
        let e = connect(&path, &kc, "http://127.0.0.1:1", &|_| Ok(()), &|| true, LONG).unwrap_err();
        assert_eq!(e, "sign-in cancelled");
    }

    #[test]
    fn a_cancel_or_a_newer_sign_in_ends_the_one_before() {
        let first = Turn::new();
        assert!(!first.over());
        let second = Turn::new();
        assert!(first.over() && !second.over());
        cancel_openrouter();
        assert!(second.over());
    }
}
