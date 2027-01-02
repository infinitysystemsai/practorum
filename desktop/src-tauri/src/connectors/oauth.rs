// Connect: sign in to a remote MCP server with OAuth, as the MCP authorization spec describes.
//
// 1. Discovery: POST `initialize`; a 401 names the protected-resource metadata in `WWW-Authenticate`
//    (else the well-known URIs, path-aware first). Its first authorization server's metadata comes
//    from the RFC 8414 / OpenID well-known URIs; its `issuer` must match and it must offer PKCE S256.
// 2. Client: dynamic client registration (RFC 7591) for the exact loopback redirect URI.
// 3. Authorization code with PKCE S256, `state`, `resource` (RFC 8707) and the `iss` check (RFC 9207),
//    answered on 127.0.0.1:<random port>/callback within 5 minutes.
// 4. Tokens go to the Keychain (keychain.rs, `oauth_accounts`); `access_token` renews them when they
//    expire within 2 minutes. practorum/connectors.py renews them the same way for automations.
//
// Secrets never go on a command line or into a log: curl gets them in a config on stdin.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use url::Url;

use super::{curl, initialize, is_http, load, save_server, store, Reply, TEST_TIMEOUT};
use crate::keychain::{oauth_accounts, Keychain};

const WAIT: Duration = Duration::from_secs(300);
/// Renew a token that expires within this many seconds.
const EARLY: u64 = 120;
/// Seconds a token whose reply names no lifetime is used before it is renewed.
const DEFAULT_LIFE: u64 = 3600;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Sign-in traffic is https only; tests run their fake server on plain http at 127.0.0.1.
fn secure(u: &Url) -> bool {
    u.scheme() == "https" || cfg!(test) && u.scheme() == "http" && u.host_str() == Some("127.0.0.1")
}

fn https_url(s: &str, what: &str) -> Result<Url, String> {
    Url::parse(s).ok().filter(secure).ok_or_else(|| format!("the {what} is not an https URL: {s}"))
}

fn deadline() -> Instant {
    Instant::now() + TEST_TIMEOUT
}

pub(crate) fn http_error((status, _, body): &Reply) -> String {
    let body: String = body.trim().chars().take(200).collect();
    format!("HTTP {status}{}", if body.is_empty() { String::new() } else { format!(": {body}") })
}

pub(crate) fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    bytes.chunks(3).flat_map(|c| {
        let n = c.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        (0..=c.len()).map(move |i| A[(n >> (18 - 6 * i) & 63) as usize] as char)
    }).collect()
}

pub(crate) fn random<const N: usize>() -> Result<String, String> {
    Ok(b64url(&crate::account::random_bytes::<N>()?))
}

pub(crate) fn challenge(verifier: &str) -> String {
    b64url(&Sha256::digest(verifier.as_bytes()))
}

/// A parameter of a `WWW-Authenticate` challenge, quoted or not.
fn auth_param(header: &str, key: &str) -> Option<String> {
    let mut rest = header;
    while let Some(i) = rest.find(key) {
        let before = rest[..i].chars().next_back();
        rest = &rest[i + key.len()..];
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let Some(v) = rest.trim_start().strip_prefix('=') else { continue };
        let v = v.trim_start();
        return Some(match v.strip_prefix('"') {
            Some(q) => q.split('"').next().unwrap_or("").to_string(),
            None => v.split([',', ' ']).next().unwrap_or("").to_string(),
        });
    }
    None
}

fn get_json(u: &Url) -> Result<Option<Value>, String> {
    if !secure(u) {
        return Err(format!("the metadata URL is not https: {u}"));
    }
    let (status, _, body) = curl("GET", u.as_str(), &[("Accept", "application/json")], None, deadline())?;
    Ok(if status == 200 { serde_json::from_str::<Value>(&body).ok().filter(Value::is_object) } else { None })
}

/// What the flow needs to know about a server and its authorization server.
#[derive(Debug)]
pub(crate) struct Found {
    resource: String,
    scope: Option<String>,
    issuer: String,
    meta: Value,
}

impl Found {
    fn endpoint(&self, key: &str) -> Result<Option<Url>, String> {
        self.meta.get(key).and_then(Value::as_str).map(|s| https_url(s, key)).transpose()
    }
}

/// The `WWW-Authenticate` challenge of an unauthenticated `initialize`, or "" when there is none.
fn challenge_of(server: &Url) -> Result<String, String> {
    let headers = [("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
    let (status, h, _) = curl("POST", server.as_str(), &headers, Some(&initialize().to_string()), deadline())?;
    Ok(if status == 401 { h.into_iter().find(|(k, _)| k == "www-authenticate").map(|(_, v)| v).unwrap_or_default() } else { String::new() })
}

/// Protected-resource and authorization-server metadata, from the challenge or the well-known URIs.
fn discover(server: &Url, challenge: &str) -> Result<Found, String> {
    let join = |p: &str| server.join(p).map_err(|e| e.to_string());
    let path = server.path().trim_end_matches('/');
    let prm_urls = match auth_param(challenge, "resource_metadata") {
        Some(u) => vec![https_url(&u, "resource metadata URL")?],
        None if path.is_empty() => vec![join("/.well-known/oauth-protected-resource")?],
        None => vec![join(&format!("/.well-known/oauth-protected-resource{path}"))?, join("/.well-known/oauth-protected-resource")?],
    };
    let mut prm = None;
    for u in prm_urls {
        prm = get_json(&u)?.filter(|m| m.pointer("/authorization_servers/0").is_some_and(Value::is_string));
        if prm.is_some() {
            break;
        }
    }
    let prm = prm.ok_or("this server does not offer a sign-in (no OAuth metadata found)")?;
    let resource = match prm.get("resource").and_then(Value::as_str) {
        Some(r) => {
            let ru = Url::parse(r).map_err(|_| "the sign-in metadata names a bad resource")?;
            if ru.origin() != server.origin() || !server.path().starts_with(ru.path().trim_end_matches('/')) {
                return Err("the sign-in metadata is for another server".into());
            }
            r.to_string()
        }
        None => {
            let mut u = server.clone();
            u.set_fragment(None);
            u.as_str().trim_end_matches('/').to_string()
        }
    };
    let scope = auth_param(challenge, "scope").filter(|s| !s.is_empty()).or_else(|| {
        let all: Vec<&str> = prm.get("scopes_supported").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        (!all.is_empty()).then(|| all.join(" "))
    });
    let issuer = prm["authorization_servers"][0].as_str().unwrap_or("").to_string();
    let as_url = https_url(&issuer, "authorization server")?;
    let as_path = as_url.path().trim_end_matches('/');
    let wk = |p: String| as_url.join(&p).map_err(|e| e.to_string());
    let meta_urls = if as_path.is_empty() {
        vec![wk("/.well-known/oauth-authorization-server".into())?, wk("/.well-known/openid-configuration".into())?]
    } else {
        vec![wk(format!("/.well-known/oauth-authorization-server{as_path}"))?, wk(format!("/.well-known/openid-configuration{as_path}"))?,
             wk(format!("{as_path}/.well-known/openid-configuration"))?]
    };
    let mut meta = None;
    for u in meta_urls {
        meta = get_json(&u)?;
        if meta.is_some() {
            break;
        }
    }
    let meta = meta.ok_or("the sign-in server publishes no metadata")?;
    if meta.get("issuer").and_then(Value::as_str) != Some(issuer.as_str()) {
        return Err("the sign-in server's metadata names another issuer".into());
    }
    if !meta.get("code_challenge_methods_supported").and_then(Value::as_array).is_some_and(|m| m.contains(&json!("S256"))) {
        return Err("the sign-in server does not support PKCE (S256)".into());
    }
    let found = Found { resource, scope, issuer, meta };
    for key in ["authorization_endpoint", "token_endpoint"] {
        found.endpoint(key)?.ok_or(format!("the sign-in server's metadata has no {key}"))?;
    }
    Ok(found)
}

/// A client id from dynamic client registration, for exactly this redirect URI.
fn register(found: &Found, redirect: &str) -> Result<String, String> {
    let ep = found.endpoint("registration_endpoint")?
        .ok_or("this server needs a client id: it does not let apps register themselves")?;
    let body = json!({ "client_name": "practorum", "redirect_uris": [redirect], "grant_types": ["authorization_code", "refresh_token"],
                       "response_types": ["code"], "token_endpoint_auth_method": "none", "application_type": "native" });
    let reply = curl("POST", ep.as_str(), &[("Content-Type", "application/json"), ("Accept", "application/json")], Some(&body.to_string()), deadline())?;
    if !(200..300).contains(&reply.0) {
        return Err(format!("could not register with the sign-in server: {}", http_error(&reply)));
    }
    serde_json::from_str::<Value>(&reply.2).ok().and_then(|v| v["client_id"].as_str().map(str::to_string))
        .filter(|c| !c.is_empty()).ok_or("the sign-in server gave no client id".into())
}

fn answer(stream: &mut TcpStream, status: &str, text: &str) {
    let body = format!("<!doctype html><meta charset=utf-8><title>practorum</title>\
        <p style=\"font:15px -apple-system,system-ui,sans-serif;margin:5em auto;text-align:center\">{text}</p>");
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

/// The target of a `GET <target> HTTP/1.1` request line (the head is capped at 8 KiB).
fn request_target(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 1024]);
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 8192 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let mut parts = head.lines().next()?.split(' ');
    (parts.next() == Some("GET")).then(|| parts.next().map(str::to_string)).flatten()
}

/// Wait for the one callback that carries our `state`; answer every request, ignore the others.
/// `found` is None for OpenRouter (providers/openrouter.rs): it sends no `iss`, and its "no" comes without the `state`.
pub(crate) fn wait_for_code(listener: &TcpListener, state: &str, found: Option<&Found>, cancelled: &dyn Fn() -> bool, wait: Duration) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let end = Instant::now() + wait;
    let iss_required = found.is_some_and(|f| f.meta.get("authorization_response_iss_parameter_supported") == Some(&json!(true)));
    loop {
        if cancelled() {
            return Err("sign-in cancelled".into());
        }
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() > end {
                    return Err(format!("no answer from the browser within {} minutes", wait.as_secs() / 60));
                }
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = stream.set_nonblocking(false);
        let target = request_target(&mut stream).and_then(|t| Url::parse(&format!("http://127.0.0.1{t}")).ok());
        let Some(u) = target.filter(|u| u.path() == "/callback") else {
            answer(&mut stream, "404 Not Found", "Not found.");
            continue;
        };
        let get = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
        let refused_unnamed = found.is_none() && get("state").is_none() && get("code").is_none();
        if get("state").as_deref() != Some(state) && !refused_unnamed {
            answer(&mut stream, "400 Bad Request", "This sign-in link is not the one Practorum is waiting for.");
            continue;
        }
        // RFC 9207: a present `iss` must match exactly; it must be present when the server says it sends one
        if found.is_some_and(|f| get("iss").map_or(iss_required, |i| i != f.issuer)) {
            answer(&mut stream, "400 Bad Request", "Sign-in failed. You can close this tab.");
            return Err("the sign-in answer came from another server".into());
        }
        if let Some(e) = get("error").or_else(|| refused_unnamed.then(|| "no permission given".into())) {
            answer(&mut stream, "200 OK", "Sign-in failed. You can close this tab.");
            return Err(format!("the sign-in was refused: {}", e.chars().take(100).collect::<String>()));
        }
        let Some(code) = get("code") else {
            answer(&mut stream, "400 Bad Request", "The sign-in answer has no code.");
            continue;
        };
        answer(&mut stream, "200 OK", "Signed in. You can close this tab and go back to Practorum.");
        return Ok(code);
    }
}

/// POST a form to the token endpoint. Ok(Err) is a refusal (HTTP 400/401, e.g. `invalid_grant`).
fn token_request(endpoint: &str, form: &[(&str, &str)]) -> Result<Result<Value, String>, String> {
    let ep = https_url(endpoint, "token endpoint")?;
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
    let reply = curl("POST", ep.as_str(), &[("Content-Type", "application/x-www-form-urlencoded"), ("Accept", "application/json")], Some(&body), deadline())?;
    match reply.0 {
        200 => serde_json::from_str::<Value>(&reply.2).map(Ok).map_err(|_| "the token reply is not JSON".to_string()),
        400 | 401 => Ok(Err(http_error(&reply))),
        _ => Err(format!("the token request failed: {}", http_error(&reply))),
    }
}

/// Keep a token reply in the Keychain; returns the access token. A reply without a refresh token keeps the old one.
fn store_tokens(kc: &dyn Keychain, name: &str, reply: &Value, mut details: Value) -> Result<String, String> {
    let access = reply.get("access_token").and_then(Value::as_str).filter(|a| !a.is_empty()).ok_or("the token reply has no access token")?;
    if reply.get("token_type").and_then(Value::as_str).is_some_and(|t| !t.eq_ignore_ascii_case("bearer")) {
        return Err("the sign-in server gave a token that is not a bearer token".into());
    }
    let life = reply.get("expires_in").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()));
    // no lifetime given: with a refresh token, renew after an hour rather than never (a token that died would stay "connected")
    let renewable = reply.get("refresh_token").and_then(Value::as_str).is_some_and(|r| !r.is_empty())
        || kc.get(&oauth_accounts(name)[2])?.is_some();
    details["expires_at"] = json!(life.or(renewable.then_some(DEFAULT_LIFE)).map(|l| now() + l));
    let [details_acct, access_acct, refresh_acct] = oauth_accounts(name);
    kc.set(&access_acct, access)?;
    if let Some(r) = reply.get("refresh_token").and_then(Value::as_str).filter(|r| !r.is_empty()) {
        kc.set(&refresh_acct, r)?;
    }
    kc.set(&details_acct, &details.to_string())?;
    Ok(access.to_string())
}

/// Run the whole flow for one connector; `open` shows the authorize URL in the browser. A failure is kept on the
/// connector as `oauth_error` {step, status, message (redacted), at} until the next save of it (a sign-in, an edit).
pub fn connect(path: &Path, kc: &dyn Keychain, name: &str, open: &dyn Fn(&str) -> Result<(), String>,
               cancelled: &dyn Fn() -> bool, wait: Duration) -> Result<(), String> {
    let mut step = "discovery";
    let r = sign_in(path, kc, name, open, cancelled, wait, &mut step);
    if let Err(e) = &r && e != "sign-in cancelled" {
        let _ = keep_error(path, kc, name, step, e);
    }
    r
}

/// The HTTP status a message names ("HTTP 400: …"), if any.
fn status_in(e: &str) -> Option<u16> {
    e.match_indices("HTTP ").find_map(|(i, _)| e.get(i + 5..i + 8)?.parse().ok())
}

/// An error as the user may read it: no secrets, no home folder, not too long.
pub(crate) fn readable(e: &str) -> String {
    crate::diagnostics::redact(e, &std::env::var("HOME").unwrap_or_default()).chars().take(400).collect()
}

pub(super) fn keep_error(path: &Path, kc: &dyn Keychain, name: &str, step: &str, e: &str) -> Result<(), String> {
    let _one = super::file_lock();
    let mut cfg = load(path, kc)?;
    let Some(server) = cfg["mcpServers"].get_mut(name).and_then(Value::as_object_mut) else { return Ok(()) };
    server.insert("oauth_error".into(), json!({ "step": step, "status": status_in(e), "message": readable(e), "at": now() }));
    super::write(path, &cfg)
}

/// A renewal error kept earlier goes once the sign-in works again.
pub(super) fn clear_refresh_error(path: &Path, kc: &dyn Keychain, name: &str) -> Result<(), String> {
    let _one = super::file_lock();
    let mut cfg = load(path, kc)?;
    let Some(server) = cfg["mcpServers"].get_mut(name).and_then(Value::as_object_mut) else { return Ok(()) };
    if server.get("oauth_error").is_none_or(|e| e["step"] != "refresh") { return Ok(()) }
    server.remove("oauth_error");
    super::write(path, &cfg)
}

fn sign_in(path: &Path, kc: &dyn Keychain, name: &str, open: &dyn Fn(&str) -> Result<(), String>,
           cancelled: &dyn Fn() -> bool, wait: Duration, step: &mut &'static str) -> Result<(), String> {
    let server = load(path, kc)?["mcpServers"].get(name).filter(|s| is_http(s)).ok_or("no such remote connector")?.clone();
    let url = https_url(server["url"].as_str().unwrap_or(""), "server URL")?;
    // bound before registration, so the registered redirect URI is exactly the one we listen on
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("could not listen for the browser: {e}"))?;
    let redirect = format!("http://127.0.0.1:{}/callback", listener.local_addr().map_err(|e| e.to_string())?.port());
    let found = discover(&url, &challenge_of(&url)?)?;
    *step = "register";
    let client_id = register(&found, &redirect)?;
    *step = "browser";
    let (verifier, state) = (random::<32>()?, random::<16>()?);
    let mut auth = found.endpoint("authorization_endpoint")?.ok_or("no authorization endpoint")?;
    {
        let mut q = auth.query_pairs_mut();
        q.append_pair("response_type", "code").append_pair("client_id", &client_id).append_pair("redirect_uri", &redirect)
            .append_pair("code_challenge", &challenge(&verifier)).append_pair("code_challenge_method", "S256")
            .append_pair("state", &state).append_pair("resource", &found.resource);
        if let Some(s) = &found.scope {
            q.append_pair("scope", s);
        }
    }
    open(auth.as_str())?;
    let code = wait_for_code(&listener, &state, Some(&found), cancelled, wait)?;
    drop(listener);
    *step = "token";
    let token_endpoint = found.endpoint("token_endpoint")?.ok_or("no token endpoint")?.to_string();
    let reply = token_request(&token_endpoint, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &redirect),
        ("client_id", &client_id), ("code_verifier", &verifier), ("resource", &found.resource)])?
        .map_err(|e| format!("the sign-in server refused the code: {e}"))?;
    let details = json!({ "token_endpoint": token_endpoint, "client_id": client_id, "resource": found.resource, "issuer": found.issuer });
    // the user may have edited or removed the connector while the browser was open: the token is only for the address it was made for
    let _one = super::file_lock();
    let mut cfg = load(path, kc)?;
    let current = cfg["mcpServers"].get_mut(name).filter(|s| is_http(s)).ok_or("the connector was removed during the sign-in")?;
    if current["url"] != server["url"] {
        return Err("the connector's address changed during the sign-in; sign in again".into());
    }
    let [_, _, refresh_acct] = oauth_accounts(name);
    kc.delete(&refresh_acct)?; // a new sign-in must not keep an old refresh token
    store_tokens(kc, name, &reply, details)?;
    current["oauth"] = json!(true);
    current.as_object_mut().map(|s| s.remove("oauth_error"));
    super::write(path, &cfg)
}

/// Forget the sign-in: delete its Keychain items and clear `oauth`.
pub fn disconnect(path: &Path, kc: &dyn Keychain, name: &str) -> Result<(), String> {
    let cfg = load(path, kc)?;
    let mut server = cfg["mcpServers"].get(name).ok_or("no such connector")?.clone();
    oauth_accounts(name).iter().try_for_each(|a| kc.delete(a))?;
    if let Some(s) = server.as_object_mut() {
        s.remove("oauth");
    }
    save_server(path, kc, name, &server, Some(name))
}

fn details(kc: &dyn Keychain, name: &str) -> Result<Option<Value>, String> {
    Ok(kc.get(&oauth_accounts(name)[0])?.and_then(|s| serde_json::from_str::<Value>(&s).ok()).filter(Value::is_object))
}

fn expiring(details: &Value) -> bool {
    details["expires_at"].as_u64().is_some_and(|t| t <= now() + EARLY)
}

/// The end of the error for a sign-in that must be made again (its renewal was refused, or it has no refresh token).
const EXPIRED: &str = "the sign-in has expired; sign in again";

/// Whether `access_token`'s error says the sign-in itself is gone, rather than that renewing it could not be tried.
pub(super) fn renewal_refused(e: &str) -> bool { e.ends_with(EXPIRED) }

/// One refresh at a time in this app: a refresh token can be single-use.
static REFRESH: LazyLock<Mutex<()>> = LazyLock::new(Default::default);

/// The access token for `url`, only while that is the server the sign-in was for (its stored resource: the same
/// origin, under its path). A connector whose address was edited since gets none: its token would go to the new host.
pub fn access_token_for(kc: &dyn Keychain, name: &str, url: &str) -> Result<String, String> {
    let d = details(kc, name)?.ok_or_else(|| format!("{name}: not signed in; click Connect"))?;
    if !for_url(&d, url) {
        return Err(format!("{name}: its address changed since the sign-in; sign in again"));
    }
    access_token(kc, name)
}

/// Whether a sign-in's stored resource is the server at `url`: the same origin, and `url` under its path.
fn for_url(details: &Value, url: &str) -> bool {
    match (Url::parse(url), Url::parse(details["resource"].as_str().unwrap_or(""))) {
        (Ok(u), Ok(r)) => u.origin() == r.origin() && u.path().starts_with(r.path().trim_end_matches('/')),
        _ => false,
    }
}

/// One refresh at a time across processes too (the engine takes the same file lock, practorum/connectors.py): two
/// automations, or the app and a closed-app run, may renew one sign-in at once. None: no lock could be taken.
fn renewal_lock() -> Option<std::fs::File> {
    let p = store().0.with_file_name("oauth.lock");
    let _ = std::fs::create_dir_all(p.parent()?);
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(p).ok()?;
    f.lock().is_ok().then_some(f)   // flock on macOS and Linux, as the engine takes it
}

/// The access token of a signed-in server, renewed first when it expires within 2 minutes.
/// A refused renewal deletes the refresh token, so the connector shows "sign in again", unless another process
/// renewed it meanwhile.
pub fn access_token(kc: &dyn Keychain, name: &str) -> Result<String, String> {
    let _one = REFRESH.lock().unwrap_or_else(|e| e.into_inner());
    let _all = renewal_lock();
    let [_, access_acct, refresh_acct] = oauth_accounts(name);
    let again = || format!("{name}: {EXPIRED}");
    let d = details(kc, name)?.ok_or_else(|| format!("{name}: not signed in; click Connect"))?;
    if !expiring(&d) && let Some(a) = kc.get(&access_acct)? {
        return Ok(a);
    }
    let refresh = kc.get(&refresh_acct)?.ok_or_else(again)?;
    let field = |k: &str| d[k].as_str().unwrap_or("").to_string();
    let (endpoint, client_id, resource) = (field("token_endpoint"), field("client_id"), field("resource"));
    let reply = token_request(&endpoint, &[("grant_type", "refresh_token"), ("refresh_token", &refresh),
        ("client_id", &client_id), ("resource", &resource)]).map_err(|e| format!("{name}: could not renew the sign-in: {}", e.replace(&refresh, "••••")))?;
    match reply {
        Ok(reply) => store_tokens(kc, name, &reply, d),
        Err(_) => {
            if kc.get(&refresh_acct)?.as_deref() != Some(refresh.as_str()) {   // renewed meanwhile by a process without the lock
                return kc.get(&access_acct)?.ok_or_else(again);
            }
            kc.delete(&refresh_acct)?;
            Err(again())
        }
    }
}

/// "connected", "expired" (sign in again) or "none". No network: an expiring token with a refresh token counts as connected.
pub fn status(kc: &dyn Keychain, name: &str, server: &Value) -> &'static str {
    if server.get("oauth") != Some(&json!(true)) {
        return "none";
    }
    let [_, access_acct, refresh_acct] = oauth_accounts(name);
    let has = |a: &str| kc.get(a).ok().flatten().is_some();
    let url = server["url"].as_str().unwrap_or("");
    match details(kc, name) {
        Ok(Some(d)) if for_url(&d, url) && (!expiring(&d) && has(&access_acct) || has(&refresh_acct)) => "connected",
        _ => "expired",
    }
}

// ---------- commands ----------

static CANCELLED: LazyLock<Mutex<std::collections::HashSet<String>>> = LazyLock::new(Default::default);

fn is_cancelled(name: &str) -> bool {
    CANCELLED.lock().unwrap_or_else(|e| e.into_inner()).contains(name)
}

#[tauri::command(async)]
pub fn connect_connector(name: String) -> Result<(), String> {
    crate::managed::connectors()?;
    CANCELLED.lock().unwrap_or_else(|e| e.into_inner()).remove(&name);
    let (path, kc) = store();
    let open = |u: &str| tauri_plugin_opener::open_url(u, None::<&str>).map_err(|e| format!("could not open the browser: {e}"));
    let r = connect(&path, kc, &name, &open, &|| is_cancelled(&name), WAIT);
    CANCELLED.lock().unwrap_or_else(|e| e.into_inner()).remove(&name);
    r
}

#[tauri::command]
pub fn cancel_connect(name: String) {
    CANCELLED.lock().unwrap_or_else(|e| e.into_inner()).insert(name);
}

#[tauri::command]
pub fn disconnect_connector(name: String) -> Result<(), String> {
    let (path, kc) = store();
    disconnect(&path, kc, &name)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::connectors::resolve_server;
    use crate::keychain::MemKeychain;
    use std::io::BufRead as _;
    use std::process::{Child, Command, Stdio};

    #[test]
    fn pkce_and_challenges_parse() {
        // RFC 7636, appendix B
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!((b64url(b"f"), b64url(b"fo"), b64url(b"foo"), b64url(&[0xfb, 0xff])), ("Zg".into(), "Zm8".into(), "Zm9v".into(), "-_8".into()));
        assert_eq!(random::<32>().unwrap().len(), 43);
        let h = r#"Bearer error="invalid_token", resource_metadata="https://x.test/.well-known/oauth-protected-resource/mcp", scope=read"#;
        assert_eq!(auth_param(h, "resource_metadata").as_deref(), Some("https://x.test/.well-known/oauth-protected-resource/mcp"));
        assert_eq!(auth_param(h, "scope").as_deref(), Some("read"));
        assert_eq!(auth_param(h, "error").as_deref(), Some("invalid_token"));
        assert_eq!(auth_param("Bearer realm=\"x\"", "scope"), None);
        assert!(https_url("http://example.com/t", "x").is_err() && https_url("https://example.com/t", "x").is_ok());
    }

    const FAKE: &str = include_str!("oauth_fake_server.py");

    struct Fake {
        child: Child,
        base: String,
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn fake() -> Fake {
        let mut child = Command::new("python3").args(["-c", FAKE]).stdout(Stdio::piped()).spawn().unwrap();
        let mut port = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut port).unwrap();
        Fake { child, base: format!("http://127.0.0.1:{}", port.trim()) }
    }

    fn setup(name: &str, url: &str) -> (std::path::PathBuf, MemKeychain) {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-oauth-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, kc) = (dir.join("connectors.json"), MemKeychain::default());
        save_server(&path, &kc, name, &json!({"type": "http", "url": url}), None).unwrap();
        (path, kc)
    }

    /// GET with curl; returns (status, Location header, body).
    fn browse(url: &str) -> (u16, String, String) {
        let out = Command::new("curl").args(["-s", "-i", "--max-time", "10", url]).output().unwrap();
        let (status, h, body) = super::super::split_http(&String::from_utf8_lossy(&out.stdout));
        (status, h.into_iter().find(|(k, _)| k == "location").map(|(_, v)| v).unwrap_or_default(), body)
    }

    /// Plays the browser: signs in at the authorize URL, then calls each `tweak` of the callback URL in turn.
    fn browser(tweaks: Vec<fn(&str) -> String>, seen: std::sync::Arc<Mutex<Vec<(u16, String)>>>) -> impl Fn(&str) -> Result<(), String> {
        move |auth: &str| {
            let (auth, tweaks, seen) = (auth.to_string(), tweaks.clone(), seen.clone());
            std::thread::spawn(move || {
                let (status, callback, _) = browse(&auth);
                assert_eq!(status, 302, "the authorize step must redirect");
                for t in tweaks {
                    let (status, _, body) = browse(&t(&callback));
                    seen.lock().unwrap().push((status, body));
                }
            });
            Ok(())
        }
    }

    /// What the engine's file says it goes without; that file holds no server here.
    fn left_out(file: &Option<std::path::PathBuf>) -> Value {
        let cfg = crate::read_json(file.as_ref().expect("a file that says why")).unwrap();
        assert_eq!(cfg["mcpServers"], json!({}));
        cfg["left_out"].clone()
    }

    fn status_of(path: &Path, kc: &MemKeychain, name: &str) -> &'static str {
        status(kc, name, &load(path, kc).unwrap()["mcpServers"][name])
    }

    #[test]
    fn connect_signs_in_renews_and_disconnects() {
        let f = fake();
        let (path, kc) = setup("fake", &format!("{}/mcp", f.base));
        assert_eq!(status_of(&path, &kc, "fake"), "none");
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let not_ours: fn(&str) -> String = |c| c.replace("/callback", "/favicon.ico");
        let same: fn(&str) -> String = |c| c.to_string();
        connect(&path, &kc, "fake", &browser(vec![not_ours, same], seen.clone()), &|| false, Duration::from_secs(20)).unwrap();
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen[0].0, 404);
        assert_eq!(seen[1].0, 200);
        assert!(seen[1].1.contains("You can close this tab"), "{}", seen[1].1);

        // tokens in the Keychain, never in the file; the server is marked and answers with the token
        let [details_acct, access_acct, refresh_acct] = oauth_accounts("fake");
        assert_eq!((kc.get(&access_acct).unwrap().as_deref(), kc.get(&refresh_acct).unwrap().as_deref()), (Some("acc-1"), Some("ref-1")));
        let d: Value = serde_json::from_str(&kc.get(&details_acct).unwrap().unwrap()).unwrap();
        assert_eq!((d["client_id"].as_str(), d["resource"].as_str(), d["issuer"].clone()),
                   (Some("cid-1"), Some(format!("{}/mcp", f.base).as_str()), json!(format!("{}/auth", f.base))));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("acc-1") && !text.contains("ref-1") && text.contains("\"oauth\": true"), "{text}");
        assert_eq!(status_of(&path, &kc, "fake"), "connected");
        let server = load(&path, &kc).unwrap()["mcpServers"]["fake"].clone();
        let resolved = resolve_server(&kc, "fake", &server).unwrap();
        assert_eq!(resolved["headers"]["Authorization"], "Bearer acc-1");
        let t = super::super::test_server(&resolved, Duration::from_secs(20));
        assert_eq!(t["tools"], json!(["whoami_acc-1"]), "{t}");

        // a token that expires within 2 minutes is renewed first; the refresh token rotates
        let mut d2 = d.clone();
        d2["expires_at"] = json!(now() + 60);
        kc.set(&details_acct, &d2.to_string()).unwrap();
        assert_eq!(resolve_server(&kc, "fake", &server).unwrap()["headers"]["Authorization"], "Bearer acc-2");
        assert_eq!(kc.get(&refresh_acct).unwrap().as_deref(), Some("ref-2"));
        assert_eq!(resolve_server(&kc, "fake", &server).unwrap()["headers"]["Authorization"], "Bearer acc-2", "no renewal when still valid");

        // a refused renewal: left unresolved with "sign in again", not a crash
        d2["expires_at"] = json!(now() - 1);
        kc.set(&details_acct, &d2.to_string()).unwrap();
        kc.set(&refresh_acct, "revoked").unwrap();
        let e = resolve_server(&kc, "fake", &server).unwrap_err();
        assert!(e.contains("sign in again"), "{e}");
        assert_eq!(kc.get(&refresh_acct).unwrap(), None);
        assert_eq!(status_of(&path, &kc, "fake"), "expired");
        assert!(crate::connectors::resolve(&load(&path, &kc).unwrap(), &kc)["mcpServers"].get("fake").is_none());
        // when a run's engine gets its connectors, the failed renewal is kept for the sign-in error panel
        let dir = path.parent().unwrap().join("engine");
        let left_out = left_out(&super::super::config_for_engine(&path, &kc, &dir, &[]));
        assert_eq!(left_out, json!([format!("The connector fake was left out: {EXPIRED}.")]));
        let kept = load(&path, &kc).unwrap()["mcpServers"]["fake"]["oauth_error"].clone();
        assert_eq!(kept["step"].as_str(), Some("refresh"), "{kept}");
        assert!(kept["message"].as_str().unwrap().contains("sign in again") && !kept["message"].as_str().unwrap().contains("revoked"), "{kept}");

        // disconnect deletes every item and clears the flag
        disconnect(&path, &kc, "fake").unwrap();
        assert!(oauth_accounts("fake").iter().all(|a| kc.get(a).unwrap().is_none()));
        assert_eq!(load(&path, &kc).unwrap()["mcpServers"]["fake"].get("oauth"), None);
        assert_eq!(status_of(&path, &kc, "fake"), "none");
    }

    #[test]
    fn a_token_without_a_lifetime_is_renewed_after_an_hour_when_it_can_be() {
        let kc = MemKeychain::default();
        let at = |kc: &MemKeychain| serde_json::from_str::<Value>(&kc.get(&oauth_accounts("x")[0]).unwrap().unwrap()).unwrap()["expires_at"].as_u64();
        store_tokens(&kc, "x", &json!({"access_token": "a", "refresh_token": "r"}), json!({})).unwrap();
        assert!(at(&kc).is_some_and(|t| t > now() + DEFAULT_LIFE - 60 && t <= now() + DEFAULT_LIFE), "renewed after the default lifetime");
        store_tokens(&kc, "x", &json!({"access_token": "a2"}), json!({})).unwrap();
        assert!(at(&kc).is_some(), "the refresh token kept from before still renews it");
        let lone = MemKeychain::default();
        store_tokens(&lone, "x", &json!({"access_token": "a"}), json!({})).unwrap();
        assert_eq!(at(&lone), None, "nothing to renew with: used until the server refuses it");
        store_tokens(&lone, "x", &json!({"access_token": "a", "expires_in": "60"}), json!({})).unwrap();
        assert!(at(&lone).is_some_and(|t| t <= now() + 60));
    }

    #[test]
    #[cfg(unix)]   // takes the lock with flock, as the engine does
    fn a_renewal_waits_for_the_engines_and_keeps_a_sign_in_another_process_renewed() {
        use std::os::fd::AsRawFd as _;
        let (_path, kc) = setup("shared", "https://127.0.0.1:1/mcp");
        let [details_acct, access_acct, refresh_acct] = oauth_accounts("shared");
        let d = json!({"token_endpoint": "https://127.0.0.1:1/token", "client_id": "c", "resource": "r", "expires_at": now() - 1});
        kc.set(&details_acct, &d.to_string()).unwrap();
        kc.set(&refresh_acct, "ref").unwrap();
        // the engine renews the same sign-in: it holds the renewal lock
        let held = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(store().0.with_file_name("oauth.lock")).unwrap();
        assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) }, 0);
        std::thread::scope(|t| {
            let w = t.spawn(|| access_token(&kc, "shared"));
            std::thread::sleep(Duration::from_millis(300));
            assert!(!w.is_finished(), "it waits for the lock");
            let mut renewed = d.clone();
            renewed["expires_at"] = json!(now() + 3600);
            kc.set(&details_acct, &renewed.to_string()).unwrap();
            kc.set(&access_acct, "acc-9").unwrap();
            drop(held);
            assert_eq!(w.join().unwrap(), Ok("acc-9".to_string()), "it takes the token the engine renewed");
        });

        // a refusal of a refresh token another process (without the lock) rotated meanwhile deletes nothing
        struct Rotated(MemKeychain, Mutex<Option<String>>);
        impl Keychain for Rotated {
            fn set(&self, a: &str, s: &str) -> Result<(), String> { self.0.set(a, s) }
            fn get(&self, a: &str) -> Result<Option<String>, String> {
                let old = if a.ends_with("refresh_token") { self.1.lock().unwrap().take() } else { None };   // the first read only
                old.map_or_else(|| self.0.get(a), |o| Ok(Some(o)))
            }
            fn delete(&self, a: &str) -> Result<(), String> { self.0.delete(a) }
        }
        let f = fake();
        let kc = Rotated(MemKeychain::default(), Mutex::new(Some("used".into())));
        kc.set(&details_acct, &json!({"token_endpoint": format!("{}/auth/token", f.base), "client_id": "c", "resource": "r", "expires_at": now() - 1}).to_string()).unwrap();
        kc.set(&refresh_acct, "new").unwrap();
        kc.set(&access_acct, "acc-new").unwrap();
        assert_eq!(access_token(&kc, "shared"), Ok("acc-new".to_string()));
        assert_eq!(kc.get(&refresh_acct).unwrap().as_deref(), Some("new"), "kept");
    }

    #[test]
    fn only_a_refused_renewal_is_kept_and_a_renewed_sign_in_clears_it() {
        let (path, kc) = setup("offline", "https://127.0.0.1:1/mcp");
        save_server(&path, &kc, "offline", &json!({"type": "http", "url": "https://127.0.0.1:1/mcp", "oauth": true}), Some("offline")).unwrap();
        let [details_acct, access_acct, refresh_acct] = oauth_accounts("offline");
        let d = json!({"token_endpoint": "https://127.0.0.1:1/token", "client_id": "c", "resource": "https://127.0.0.1:1/mcp", "expires_at": now() - 1});
        kc.set(&details_acct, &d.to_string()).unwrap();
        kc.set(&access_acct, "acc").unwrap();
        kc.set(&refresh_acct, "ref").unwrap();
        let dir = path.parent().unwrap().join("engine");
        let kept = || load(&path, &kc).unwrap()["mcpServers"]["offline"].get("oauth_error").cloned();
        // no network (the token endpoint cannot be reached): left out of this run, but nothing lasting to show
        let said = left_out(&super::super::config_for_engine(&path, &kc, &dir, &[]));
        assert!(said[0].as_str().unwrap().starts_with("The connector offline was left out: could not renew the sign-in: "), "{said}");
        assert_eq!(kept(), None, "a renewal that could not be tried is not kept");
        assert_eq!(kc.get(&refresh_acct).unwrap().as_deref(), Some("ref"));
        // a renewal refused earlier, then a sign-in that works again: the error goes
        keep_error(&path, &kc, "offline", "refresh", &format!("offline: {EXPIRED}")).unwrap();
        let mut ok = d.clone();
        ok["expires_at"] = json!(now() + 3600);
        kc.set(&details_acct, &ok.to_string()).unwrap();
        assert!(super::super::config_for_engine(&path, &kc, &dir, &[]).is_some());
        assert_eq!(kept(), None, "a sign-in that works clears the kept renewal error");
        // the error is written under the connectors file's lock, so it cannot overwrite a save made meanwhile
        let held = super::super::file_lock();
        std::thread::scope(|t| {
            let w = t.spawn(|| keep_error(&path, &kc, "offline", "refresh", &format!("offline: {EXPIRED}")));
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(kept(), None, "it waits for the lock");
            drop(held);
            w.join().unwrap().unwrap();
        });
        assert_eq!(kept().unwrap()["step"].as_str(), Some("refresh"));
    }

    #[test]
    fn a_failed_token_exchange_is_kept_on_the_connector_with_its_step_and_status() {
        let f = fake();
        let (path, kc) = setup("badcode", &format!("{}/mcp", f.base));
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let bad_code: fn(&str) -> String = |c| c.replace("code=code-1", "code=nope");
        let e = connect(&path, &kc, "badcode", &browser(vec![bad_code], seen), &|| false, Duration::from_secs(20)).unwrap_err();
        let kept = load(&path, &kc).unwrap()["mcpServers"]["badcode"]["oauth_error"].clone();
        assert_eq!((kept["step"].as_str(), kept["status"].as_u64()), (Some("token"), Some(400)), "{e} {kept}");
        assert!(kept["message"].as_str().unwrap().contains("invalid_grant"), "{kept}");
        let server = load(&path, &kc).unwrap()["mcpServers"]["badcode"].clone();
        crate::connectors::save_server(&path, &kc, "badcode", &server, Some("badcode")).unwrap();
        assert!(load(&path, &kc).unwrap()["mcpServers"]["badcode"].get("oauth_error").is_none(), "the next save clears it");
    }

    #[test]
    fn an_edit_during_the_sign_in_stays_and_a_moved_or_removed_connector_gets_no_token() {
        let f = fake();
        let url = format!("{}/mcp", f.base);
        let sign_in_while = |name: &str, change: &dyn Fn(&Path, &MemKeychain)| {
            let (path, kc) = setup(name, &url);
            let page = browser(vec![|c| c.to_string()], Default::default());
            let r = connect(&path, &kc, name, &|u| { change(&path, &kc); page(u) }, &|| false, Duration::from_secs(20));
            let server = load(&path, &kc).unwrap()["mcpServers"].get(name).cloned();
            (r, server, oauth_accounts(name).iter().filter(|a| kc.get(a).unwrap().is_some()).count())
        };
        let (r, server, tokens) = sign_in_while("edited", &|path, kc| {
            let edit = json!({"type": "http", "url": url, "headers": {"X-Mode": "new"}, "disabled": true});
            save_server(path, kc, "edited", &edit, Some("edited")).unwrap();
        });
        assert_eq!((r, tokens), (Ok(()), 3));
        assert_eq!(server, Some(json!({"type": "http", "url": url, "headers": {"X-Mode": {"keychain": true}}, "disabled": true, "oauth": true})));

        let moved = "https://other.test/mcp";
        let (r, server, tokens) = sign_in_while("moved", &|path, kc|
            save_server(path, kc, "moved", &json!({"type": "http", "url": moved}), Some("moved")).unwrap());
        assert!(r.unwrap_err().contains("address changed"));
        let server = server.unwrap();
        assert_eq!((server["url"].as_str(), server.get("oauth"), tokens), (Some(moved), None, 0));

        let (r, server, tokens) = sign_in_while("removed", &|path, kc| super::super::remove_server(path, kc, "removed").unwrap());
        assert!(r.unwrap_err().contains("removed"));
        assert_eq!((server, tokens), (None, 0));
    }

    #[test]
    fn a_callback_with_the_wrong_state_is_refused() {
        let f = fake();
        // no resource_metadata in the challenge: found through the root well-known URI
        let (path, kc) = setup("plain", &format!("{}/plain/mcp", f.base));
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let wrong: fn(&str) -> String = |c| {
            let mut u = Url::parse(c).unwrap();
            let pairs: Vec<(String, String)> = u.query_pairs().map(|(k, v)| (k.to_string(), if k == "state" { "forged".into() } else { v.into() })).collect();
            u.query_pairs_mut().clear().extend_pairs(pairs);
            u.to_string()
        };
        let seen2 = seen.clone();
        let cancelled = move || seen2.lock().unwrap().len() == 1;
        let e = connect(&path, &kc, "plain", &browser(vec![wrong], seen.clone()), &cancelled, Duration::from_secs(20)).unwrap_err();
        assert_eq!(e, "sign-in cancelled");
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen[0].0, 400);
        assert!(seen[0].1.contains("not the one Practorum is waiting for"));
        assert!(oauth_accounts("plain").iter().all(|a| kc.get(a).unwrap().is_none()));
        assert_eq!(status_of(&path, &kc, "plain"), "none");
    }

    #[test]
    fn a_server_without_metadata_or_on_http_is_refused() {
        let f = fake();
        let (path, kc) = setup("open", &format!("{}/open/mcp", f.base));
        let e = connect(&path, &kc, "open", &|_| Ok(()), &|| false, Duration::from_secs(5)).unwrap_err();
        assert!(e.contains("does not offer a sign-in"), "{e}");
        let (path, kc) = setup("web", "http://example.com/mcp");
        let e = connect(&path, &kc, "web", &|_| Ok(()), &|| false, Duration::from_secs(5)).unwrap_err();
        assert!(e.contains("not an https URL"), "{e}");
    }

    #[test]
    #[ignore = "reads a real server's public metadata over the network (no registration, no sign-in)"]
    fn discovery_works_against_a_real_server() {
        let url = Url::parse("https://mcp.linear.app/mcp").unwrap();
        let found = discover(&url, "").unwrap();
        assert!(found.meta["registration_endpoint"].is_string(), "{found:?}");
        assert!(found.resource.starts_with("https://mcp.linear.app"), "{found:?}");
    }
}

#[cfg(test)]
mod every_system {
    #[test]
    fn random_codes_need_no_unix_file() {
        let (a, b) = (super::random::<32>().unwrap(), super::random::<32>().unwrap());
        assert_eq!(a.len(), 43);
        assert_ne!(a, b);
        let code = include_str!("oauth.rs").split("mod every_system").next().unwrap();
        assert!(!code.contains("/dev/"), "Windows has no such file");
    }
}
