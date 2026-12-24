// Settings → Account: sign-in with GitHub or with a company against the Practorum server, the plan and its billing, and the signed
// entitlement token that shows or hides paid UI. Nothing local depends on it: with no account and no network every run,
// chat and automation works the same.
//
// Sign-in (PKCE, server contract v1): a 43-character verifier lives in memory only; the browser opens
// `<api>/v1/auth/github/start?redirect=practorum://auth&challenge=<base64url(SHA-256(verifier))>`, the server sends it
// back to `practorum://auth?code=<one-time>`, and `POST /v1/auth/exchange {code, verifier}` gives the session. A
// `practorum://auth` link for a sign-in this app did not start, or one older than 10 minutes, is ignored. A company sign-in is
// the same with another first step: `POST /v1/auth/sso/start {email, challenge}` gives the address of the company's page.
//
// The session goes to the system keychain (service "practorum.account", account "session"). `<state>/account.json` keeps
// the last `/v1/me` answer and the entitlement token, so the plan shows offline. The token (EdDSA JWS, payload
// {sub, plan, ent, exp}) is checked here against `ENTITLEMENT_KEY` and its `exp`; the server enforces what it sells.

use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use tauri::{AppHandle, Emitter as _};

use crate::connectors::oauth::b64url;
use crate::keychain::Keychain;

pub const API: &str = "https://api.practorum.com";
/// The server's entitlement public key: 32 raw bytes, base64url, from practorum-cloud's `npm run keygen`. A new key
/// pair means a new app release, since tokens signed with the old key stop verifying.
const ENTITLEMENT_KEY: &str = "V5z4g_otoO-Gs6ZRWIEPinQn0yoyZ5w_aV-v5VA6HrQ";
const SERVICE: &str = "practorum.account";
const SESSION: &str = "session";
/// The server keeps a sign-in's state this long.
const SIGN_IN_TTL: Duration = Duration::from_secs(600);
pub(crate) const TIMEOUT: Duration = Duration::from_secs(20);

/// The server: `PRACTORUM_API` (local testing, e.g. http://localhost:8787), else `API`.
pub fn api_base() -> String {
    let v = std::env::var("PRACTORUM_API").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| API.into());
    v.trim().trim_end_matches('/').to_string()
}

pub(crate) fn public_key() -> Vec<u8> {
    // a debug build may test against a local server, which signs with its own key
    let dev = if cfg!(debug_assertions) { std::env::var("PRACTORUM_ENTITLEMENT_KEY").unwrap_or_default() } else { String::new() };
    b64url_decode(if dev.is_empty() { ENTITLEMENT_KEY } else { dev.trim() }).unwrap_or_default()
}

fn kc() -> &'static dyn Keychain {
    #[cfg(not(test))]
    {
        static KC: LazyLock<crate::keychain::SystemKeychain> = LazyLock::new(|| crate::keychain::SystemKeychain { service: SERVICE.into() });
        &*KC
    }
    #[cfg(test)]
    {
        static KC: LazyLock<crate::keychain::MemKeychain> = LazyLock::new(Default::default);
        &*KC
    }
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub(crate) fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    };
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0);
    for c in s.bytes() {
        acc = acc << 6 | u32::from(val(c)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Random bytes from the system's own source, on every system.
pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b).map_err(|_| "no random bytes".to_string())?;
    Ok(b)
}

/// 32 random bytes, base64url (43 characters): a PKCE verifier or an install id.
pub(crate) fn random_token() -> Result<String, String> {
    Ok(b64url(&random_bytes::<32>()?))
}

/// PKCE S256: base64url(SHA-256(verifier)).
fn challenge(verifier: &str) -> String {
    b64url(&Sha256::digest(verifier.as_bytes()))
}

/// A session token or one-time code as the server makes them (43 base64url characters).
pub(crate) fn token_like(s: &str) -> bool {
    s.len() == 43 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn start_url(base: &str, challenge: &str) -> Result<String, String> {
    let mut u = url::Url::parse(&format!("{base}/v1/auth/github/start")).map_err(|_| format!("not a server address: {base}"))?;
    u.query_pairs_mut().append_pair("redirect", "practorum://auth").append_pair("challenge", challenge);
    Ok(u.into())
}

/// The payload of an entitlement token signed with `key`, while it has not expired; None for any other token. One of
/// another type names it in `typ` (team.rs), and never passes here.
fn verify(token: &str, key: &[u8], now: u64) -> Option<Value> {
    signed_payload(token, key).filter(|p| p["exp"].as_u64().is_some_and(|e| e > now) && p["ent"].is_array() && p["typ"].is_null())
}

/// What the server signed in this token, whatever its type and age.
pub(crate) fn signed_payload(token: &str, key: &[u8]) -> Option<Value> {
    let (input, sig) = token.rsplit_once('.')?;
    let (head, body) = input.split_once('.')?;
    let header: Value = serde_json::from_slice(&b64url_decode(head)?).ok()?;
    if header["alg"] != "EdDSA" {
        return None;
    }
    let key = ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key);
    key.verify(input.as_bytes(), &b64url_decode(sig)?).ok()?;
    serde_json::from_slice(&b64url_decode(body)?).ok()
}

// ---------- the session and the cache ----------

/// The session, read from the keychain once (None: not read yet). A failed read counts as signed out until the next
/// sign-in or launch, so a locked keyring is not asked again and again.
static SESSION_MEM: Mutex<Option<Option<String>>> = Mutex::new(None);

pub(crate) fn session() -> Option<String> {
    let mut mem = SESSION_MEM.lock().unwrap_or_else(|e| e.into_inner());
    if mem.is_none() {
        *mem = Some(kc().get(SESSION).ok().flatten().filter(|s| token_like(s)));
    }
    mem.clone().flatten()
}

fn set_session(v: Option<&str>) -> Result<(), String> {
    match v {
        Some(s) => kc().set(SESSION, s)?,
        None => kc().delete(SESSION)?,
    }
    *SESSION_MEM.lock().unwrap_or_else(|e| e.into_inner()) = Some(v.map(String::from));
    Ok(())
}

fn cache_file() -> PathBuf {
    crate::state_dir().join("account.json")
}

fn cache() -> Value {
    crate::read_json(&cache_file()).unwrap_or_else(|| json!({}))
}

/// Signed out here (the server's session is ended separately).
fn forget() {
    let _ = set_session(None);
    let _ = std::fs::remove_file(cache_file());
}

/// The team has no rules for this account (any more).
pub(crate) fn no_team_rules() -> Result<(), String> {
    let mut c = cache();
    c["teamRules"] = json!(false);
    crate::permissions::write_json(&cache_file(), &c)
}

/// The verified token payload of the signed-in account.
pub(crate) fn entitlement() -> Option<Value> {
    session()?;
    verify(cache()["token"].as_str()?, &public_key(), now())
}

/// Whether the signed-in account holds this feature (`relay`, `sync`, …), by its verified token. Only for showing or
/// hiding paid UI and for starting the relay, which the server checks again.
pub(crate) fn entitled(feature: &str) -> bool {
    entitlement().is_some_and(|p| p["ent"].as_array().is_some_and(|a| a.iter().any(|f| f == feature)))
}

fn status() -> Value {
    let signed_in = session().is_some();
    let me = if signed_in { cache()["me"].take() } else { Value::Null };
    let ent = entitlement();
    json!({
        "signedIn": signed_in,
        "signingIn": pending_active(),
        "login": me["account"]["login"],
        "company": me["account"]["company"] == true,
        "companyWanted": me["company_sign_in"],
        "org": me["org"],
        "invites": me["invites"],
        "plan": ent.as_ref().and_then(|p| p["plan"].as_str()).unwrap_or("free"),
        "entitlements": ent.as_ref().map_or(json!([]), |p| p["ent"].clone()),
        "relay": crate::relay::state(),
        "paidOpen": me["paid_plans"] == true,
    })
}

// ---------- the server ----------

/// One call to the server: its JSON answer (null for none), else (HTTP status, the server's message); status 0 when
/// it could not be reached.
pub(crate) fn call(method: &str, path: &str, session: Option<&str>, body: Option<&Value>) -> Result<Value, (u16, String)> {
    send(method, path, session, body, TIMEOUT).map_err(|(status, _, message)| (status, message))
}

/// As `call`, with the server's code for the error between the two.
pub(crate) fn send(method: &str, path: &str, session: Option<&str>, body: Option<&Value>, timeout: Duration) -> Result<Value, (u16, String, String)> {
    let auth = session.map(|s| format!("Bearer {s}"));
    let text = body.map(Value::to_string);
    let mut headers = vec![("Accept", "application/json")];
    if let Some(a) = &auth {
        headers.push(("Authorization", a));
    }
    if text.is_some() {
        headers.push(("Content-Type", "application/json"));
    }
    let url = format!("{}{path}", api_base());
    let (status, _, reply) = crate::connectors::curl(method, &url, &headers, text.as_deref(), Instant::now() + timeout)
        .map_err(|e| (0, String::new(), format!("Could not reach Practorum: {e}")))?;
    if (200..300).contains(&status) {
        return Ok(serde_json::from_str(&reply).unwrap_or(Value::Null));
    }
    let v: Value = serde_json::from_str(&reply).unwrap_or_default();
    Err((status, v["error"]["code"].as_str().unwrap_or("").into(),
         v["error"]["message"].as_str().map_or_else(|| format!("Practorum answered HTTP {status}."), String::from)))
}

/// The account that is signed in.
pub(crate) fn id() -> Option<String> {
    session()?;
    cache()["me"]["account"]["id"].as_str().map(String::from)
}

/// A call of sync (sync/mod.rs), which says how long it may take.
pub(crate) fn sync_call(method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, (u16, String, String)> {
    let s = session().ok_or((401, String::new(), "Sign in first.".to_string()))?;
    send(method, path, Some(&s), body, timeout).inspect_err(|(status, ..)| if *status == 401 { forget() })
}

/// A call with the session; a session the server no longer knows signs this app out.
pub(crate) fn authed(method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let s = session().ok_or("Sign in first.")?;
    call(method, path, Some(&s), body).map_err(|(code, msg)| {
        if code == 401 {
            forget();
        }
        msg
    })
}

/// The account, its org and a fresh entitlement token, kept for offline use.
fn refresh() -> Result<Value, String> {
    let began = session();
    let me = authed("GET", "/v1/me", None)?;
    let token = authed("POST", "/v1/entitlements/token", None)?;
    if session() != began {
        return Err("The account changed meanwhile.".into());   // signed out: nothing of it may come back
    }
    let mut c = cache();
    c["me"] = me;
    c["token"] = token["token"].clone();
    // before the rules are asked for: rules that could not be fetched are missing, not "none" (practorum/team.py)
    c["teamRules"] = json!(verify(c["token"].as_str().unwrap_or(""), &public_key(), now())
        .is_some_and(|p| p["ent"].as_array().is_some_and(|a| a.iter().any(|f| f == "team_policies"))));
    crate::permissions::write_json(&cache_file(), &c)?;
    let _ = crate::team::refresh();   // not reached: the ones that are here count until they are too old
    Ok(status())
}

/// Refresh the plan at launch and every 6 hours while signed in (quietly offline).
pub fn start() {
    std::thread::spawn(|| loop {
        if session().is_some() {
            let _ = refresh();
            crate::team::fetch_library();
        }
        std::thread::sleep(Duration::from_secs(6 * 3600));
    });
}

// ---------- sign-in ----------

/// The verifier of the sign-in this app started, and when.
static PENDING: Mutex<Option<(String, Instant)>> = Mutex::new(None);

fn pending_active() -> bool {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|(_, at)| at.elapsed() < SIGN_IN_TTL)
}

/// A sign-in answer (`practorum://auth?...`): shell.rs hands it here instead of to the UI.
pub fn is_auth_link(link: &str) -> bool {
    url::Url::parse(link).is_ok_and(|u| u.scheme() == "practorum" && u.host_str() == Some("auth"))
}

/// Why the server ended a sign-in (practorum-cloud's sso.ts), from its code and never from a text in the link.
fn refusal(code: &str) -> &'static str {
    match code {
        "seat_limit" => "Your company's team has no free seat. Ask its owner to add one.",
        "sso_removed" => "You were removed from your company's team. Ask its owner or an admin to let you in again.",
        "sso_email" => "Your company's sign-in page gave no email address of the company for you. Ask the owner of its Practorum team.",
        "sso_ended" => "Your company's plan does not have company sign-in any more. Ask the owner of its Practorum team.",
        "sso_failed" => "Your company's sign-in did not work. The owner of its Practorum team can see why with Try it, in Settings → Account.",
        _ => "Sign-in was cancelled in the browser.",
    }
}

/// The code and verifier of a sign-in answer for the sign-in this app started, taken (an answer is used once); an
/// error when the browser says it was cancelled. None for a link of no sign-in this app started, an expired one, or a
/// code that is not one.
fn take_answer(pending: &mut Option<(String, Instant)>, link: &str, now: Instant) -> Option<Result<(String, String), String>> {
    let u = url::Url::parse(link).ok().filter(|u| u.scheme() == "practorum" && u.host_str() == Some("auth"))?;
    let (_, at) = pending.as_ref()?;
    if now.duration_since(*at) > SIGN_IN_TTL {
        *pending = None;
        return None;
    }
    let arg = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    if let Some(why) = arg("error") {
        *pending = None;
        return Some(Err(refusal(&why).into()));
    }
    let code = arg("code").filter(|c| token_like(c))?;
    let (verifier, _) = pending.take()?;
    Some(Ok((code, verifier)))
}

fn finish_sign_in(code: &str, verifier: &str) -> Result<(), String> {
    let r = call("POST", "/v1/auth/exchange", None, Some(&json!({ "code": code, "verifier": verifier }))).map_err(|(_, m)| m)?;
    let session = r["session"].as_str().filter(|s| token_like(s)).ok_or("The server sent no session.")?;
    set_session(Some(session))?;
    crate::permissions::write_json(&cache_file(), &json!({ "me": { "account": r["account"] } }))?;
    let _ = refresh();   // offline now: the plan shows after the next refresh
    Ok(())
}

/// A `practorum://auth` link: finishes the sign-in this app started and tells the windows (`account` event); any other
/// is ignored.
pub fn on_auth_link(app: &AppHandle, link: &str) {
    let Some(answer) = take_answer(&mut PENDING.lock().unwrap_or_else(|e| e.into_inner()), link, Instant::now()) else { return };
    let app = app.clone();
    std::thread::spawn(move || {
        let done = answer.and_then(|(code, verifier)| finish_sign_in(&code, &verifier));
        let _ = app.emit("account", match done { Ok(()) => json!({ "ok": true }), Err(e) => json!({ "error": e }) });
    });
}

pub(crate) fn open_https(url: &Value) -> Result<(), String> {
    let u = url.as_str().filter(|u| u.starts_with("https://")).ok_or("The server sent no page to open.")?;
    tauri_plugin_opener::open_url(u, None::<&str>).map_err(|e| format!("Could not open the browser: {e}"))
}

// ---------- commands ----------

#[tauri::command(async)]
pub fn account_status() -> Value {
    status()
}

/// The plan from the server; an error (offline, say) leaves the last known one.
#[tauri::command(async)]
pub fn account_refresh() -> Result<Value, String> {
    if session().is_none() {
        return Ok(status());
    }
    refresh()
}

/// Open the browser at GitHub's sign-in; the answer comes back as a `practorum://auth` link.
#[tauri::command(async)]
pub fn account_sign_in() -> Result<(), String> {
    let verifier = random_token()?;
    let url = start_url(&api_base(), &challenge(&verifier))?;
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((verifier, Instant::now()));
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| {
        account_cancel_sign_in();
        format!("Could not open the browser: {e}")
    })
}

/// Starts a company sign-in for a work email, or for a company's domain alone, and opens the company's page in the browser. The
/// answer comes back as a `practorum://auth` link. The one way in: whoever sets the domain for a computer calls this with it.
pub(crate) fn start_company_sign_in(email_or_domain: &str) -> Result<(), String> {
    let verifier = random_token()?;
    let url = company_page(email_or_domain, &verifier, |body| call("POST", "/v1/auth/sso/start", None, Some(body)).map_err(|(_, m)| m))?;
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((verifier, Instant::now()));
    open_https(&url).inspect_err(|_| account_cancel_sign_in())
}

/// The address of the company's page. The server gets the challenge; the verifier stays here.
fn company_page(who: &str, verifier: &str, ask: impl FnOnce(&Value) -> Result<Value, String>) -> Result<Value, String> {
    let who = who.trim();
    if who.is_empty() || who.len() > 254 {
        return Err("Write your work email, such as you@example.com.".into());
    }
    Ok(ask(&json!({ "email": who, "challenge": challenge(verifier) }))?["url"].take())
}

#[tauri::command(async)]
pub fn account_company_sign_in(email: String) -> Result<(), String> {
    start_company_sign_in(&email)
}

#[tauri::command]
pub fn account_cancel_sign_in() {
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Signed out at once; the server's session is ended in the background when it can be reached.
#[tauri::command(async)]
pub fn account_sign_out() -> Value {
    if let Some(s) = session() {
        std::thread::spawn(move || { let _ = call("POST", "/v1/auth/logout", Some(&s), None); });
    }
    forget();
    crate::team::forget();   // a session that only ended keeps the rules: the user did not leave the team
    status()
}

/// Stripe Checkout for Pro or Team, in the browser.
#[tauri::command(async)]
pub fn account_checkout(plan: String, interval: String) -> Result<(), String> {
    if !matches!(plan.as_str(), "pro" | "team") || !matches!(interval.as_str(), "month" | "year") {
        return Err("unknown plan".into());
    }
    open_https(&authed("POST", "/v1/checkout", Some(&json!({ "plan": plan, "interval": interval })))?["url"])
}

/// The billing portal (plan, seats, invoices, cancel), in the browser.
#[tauri::command(async)]
pub fn account_portal() -> Result<(), String> {
    open_https(&authed("POST", "/v1/portal", None)?["url"])
}

/// Signs out every phone and browser that can answer for this account (a lost phone); this app stays signed in.
#[tauri::command(async)]
pub fn account_sign_out_phones() -> Result<(), String> {
    authed("POST", "/v1/auth/logout-phones", None).map(|_| ())
}

/// The team's seats: {org, seats, members: [{login, role, joined}]}.
#[tauri::command(async)]
pub fn account_members() -> Result<Value, String> {
    authed("GET", "/v1/org/members", None)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair as _};

    pub(crate) fn is_plan(token: &str, key: &[u8]) -> bool {
        verify(token, key, now()).is_some()
    }

    pub(crate) fn token(kp: &Ed25519KeyPair, payload: &Value) -> String {
        signed(kp, &json!({ "alg": "EdDSA", "typ": "JWT" }), payload)
    }

    fn enc(v: &Value) -> String {
        b64url(v.to_string().as_bytes())
    }

    fn signed(kp: &Ed25519KeyPair, header: &Value, payload: &Value) -> String {
        let input = format!("{}.{}", enc(header), enc(payload));
        format!("{input}.{}", b64url(kp.sign(input.as_bytes()).as_ref()))
    }

    pub(crate) fn keypair() -> Ed25519KeyPair {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
    }

    #[test]
    fn pkce_verifiers_are_random_43_characters_and_challenges_are_s256() {
        let (a, b) = (random_token().unwrap(), random_token().unwrap());
        assert!(token_like(&a) && token_like(&b) && a != b);
        // RFC 7636 appendix B
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let u = url::Url::parse(&start_url("https://api.practorum.com", "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM").unwrap()).unwrap();
        assert_eq!(u.path(), "/v1/auth/github/start");
        let q: Vec<(String, String)> = u.query_pairs().map(|(k, v)| (k.into(), v.into())).collect();
        assert_eq!(q, [("redirect".into(), "practorum://auth".into()), ("challenge".into(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".into())]);
    }

    #[test]
    fn a_company_sign_in_sends_the_email_and_the_challenge_and_keeps_the_verifier() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let mut sent = Value::Null;
        let url = company_page(" bob@acme.com ", verifier, |b| { sent = b.clone(); Ok(json!({ "url": "https://idp.acme.com/a" })) }).unwrap();
        assert_eq!(url, "https://idp.acme.com/a");
        assert_eq!(sent, json!({ "email": "bob@acme.com", "challenge": "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM" }));
        assert!(company_page("  ", verifier, |_| panic!("asked the server")).is_err());
        assert_eq!(company_page("x.com", verifier, |_| Err("There is no company sign-in for x.com.".into())), Err("There is no company sign-in for x.com.".into()));
        // only an https page is opened, whatever the server says
        assert!(open_https(&json!("file:///etc/passwd")).is_err() && open_https(&Value::Null).is_err());
    }

    #[test]
    fn base64url_decodes_what_it_encodes() {
        for b in [&b""[..], b"f", b"fo", b"foo", b"\xff\xfe\xfd\x00", &[7u8; 64]] {
            assert_eq!(b64url_decode(&b64url(b)).unwrap(), b);
        }
        assert_eq!(b64url_decode("a+b"), None, "standard base64 is not base64url");
    }

    #[test]
    fn a_token_verifies_only_with_its_key_signature_and_time() {
        let kp = keypair();
        let key = kp.public_key().as_ref().to_vec();
        let header = json!({ "alg": "EdDSA", "typ": "JWT" });
        let payload = json!({ "sub": "acc_1", "plan": "pro", "ent": ["relay"], "exp": 2000 });
        let token = signed(&kp, &header, &payload);
        assert_eq!(verify(&token, &key, 1999), Some(payload.clone()));
        assert_eq!(verify(&token, &key, 2000), None, "expired");
        assert_eq!(verify(&token, &keypair().public_key().as_ref().to_vec(), 1999), None, "another key");
        assert_eq!(verify(&token, &[], 1999), None, "no key (the placeholder)");
        // a changed payload under the old signature, a changed signature, a token cut short
        let (input, sig) = token.rsplit_once('.').unwrap();
        let richer = format!("{}.{}.{sig}", enc(&header), enc(&json!({ "sub": "acc_1", "plan": "team", "ent": ["relay", "team_policies"], "exp": 2000 })));
        assert_eq!(verify(&richer, &key, 1999), None);
        let flipped = format!("{input}.{}{}", if sig.starts_with('A') { "B" } else { "A" }, &sig[1..]);
        assert_eq!(verify(&flipped, &key, 1999), None);
        assert_eq!(verify(input, &key, 1999), None);
        assert_eq!(verify(&signed(&kp, &json!({ "alg": "none" }), &payload), &key, 1999), None, "only EdDSA");
        assert_eq!(verify(&signed(&kp, &header, &json!({ "plan": "pro", "ent": ["relay"] })), &key, 1999), None, "no exp");
    }

    #[test]
    fn a_token_made_the_way_the_server_makes_it_verifies() {
        // signed with WebCrypto Ed25519 as practorum-cloud's signEntitlementToken does; x is the JWK's public key
        let x = "vRrm63VVd-zGKORHAUX7KmVJYV4BKHwwAYYxQyC779M";
        let token = "eyJhbGciOiJFZERTQSIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJhY2NfMSIsInBsYW4iOiJwcm8iLCJlbnQiOlsibm90aWZpY2F0aW9ucyIsInJlbGF5Iiwic3luYyJdLCJleHAiOjQxMDI0NDQ4MDB9.d9GY3NwpsZ-XV5ypwvTEfcNHjOrvLocjDYna-64HQiiJ7nJ2ybTt7_kN3xOObiH_-WAzvNnibhfB0icrfR7PAw";
        let p = verify(token, &b64url_decode(x).unwrap(), now()).unwrap();
        assert_eq!((p["plan"].as_str(), p["ent"].as_array().map(Vec::len)), (Some("pro"), Some(3)));
    }

    #[test]
    fn only_the_answer_to_a_sign_in_this_app_started_is_taken_once() {
        let t0 = Instant::now();
        let code = "c".repeat(43);
        let link = format!("practorum://auth?code={code}");
        let mut none = None;
        assert_eq!(take_answer(&mut none, &link, t0), None, "no sign-in started: ignored");

        let mut p = Some(("v".repeat(43), t0));
        assert_eq!(take_answer(&mut p, "practorum://open?target=chat:ab12", t0), None, "not a sign-in answer");
        assert_eq!(take_answer(&mut p, "practorum://auth?code=short", t0), None, "not a code");
        assert_eq!(take_answer(&mut p, "practorum://auth", t0), None, "no code");
        assert!(p.is_some(), "those leave the sign-in waiting");
        assert_eq!(take_answer(&mut p, &link, t0 + Duration::from_secs(5)), Some(Ok((code.clone(), "v".repeat(43)))));
        assert_eq!(take_answer(&mut p, &link, t0), None, "used once");

        let mut old = Some(("v".repeat(43), t0));
        assert_eq!(take_answer(&mut old, &link, t0 + SIGN_IN_TTL + Duration::from_secs(1)), None, "expired");
        assert!(old.is_none());

        let mut denied = Some(("v".repeat(43), t0));
        assert!(matches!(take_answer(&mut denied, "practorum://auth?error=access_denied", t0), Some(Err(_))));
        assert!(denied.is_none());
        // the server's code picks the text; a text in the link is never shown
        for (code, says) in [("seat_limit", "no free seat"), ("sso_removed", "removed"), ("sso_email", "no email"), ("sso_ended", "any more"), ("sso_failed", "Try it"), ("%3Cb%3E", "cancelled")] {
            let mut p = Some(("v".repeat(43), t0));
            let Some(Err(e)) = take_answer(&mut p, &format!("practorum://auth?error={code}"), t0) else { panic!("{code}") };
            assert!(e.contains(says) && !e.contains('<'), "{code}: {e}");
        }
        assert!(is_auth_link(&link) && !is_auth_link("practorum://new?draft=x") && !is_auth_link("https://auth/?code=x"));
    }
}
