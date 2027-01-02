// Model sources ("bring your own key"): other model endpoints the agent CLIs can use.
//
// The file `~/.practorum/providers.json` (written 0600) never holds a key:
//
//   {"providers": [{"id": "router", "name": "OpenRouter", "kind": "openrouter",
//                   "base_url": "https://openrouter.ai/api/v1", "models": ["qwen/qwen3-coder"],
//                   "key": {"keychain": true}}]}
//
// - kind: "openai" (an OpenAI-compatible URL that speaks the Responses API), "openrouter" or "ollama"
//   (local) are for the codex engine; "anthropic" (an Anthropic-compatible URL) is for the claude engine.
// - "azure" (Codex) takes "api_version"; "bedrock" (Claude Code) "region" and an optional "profile"; "vertex" (Claude
//   Code) "region" and "project". Bedrock and Vertex have no base URL or key: the cloud's own sign-in is used.
// - base_url: https, or plain http to this Mac only (localhost, 127.0.0.1, [::1]); no user or password in it.
// - The key lives in the Keychain: service "practorum.providers", account "<id>/api_key" (keychain.rs), unless
//   "key_source" says "env:NAME" (read by the engine from its environment), "helper:<command>" (run by the engine at
//   each call, no shell; its output is the key) or "none". An anthropic source takes "auth" ("bearer" or "x-api-key") and "slots" (which of the
//   CLI's fable / opus / sonnet / haiku aliases its model fills; all when absent).
// - The app names a provider's model "@<id>/<model>"; that is what an engine gets as its model.
// - `engine_env` is the providers with their keys, for an engine: lib.rs `practorum_module` hands it over on an
//   inherited pipe, never in the environment (practorum/providers.py reads it at start), so only the agent CLI of the
//   model's own source gets a key.
// - The app never keeps a Claude account sign-in: Claude Code signs in through its own flow (`claude`), and its
//   builds use that. An older version kept a `claude setup-token` token here; `forget_claude_token` removes it.

pub mod openrouter;

use std::fs;
use std::io::Write as _;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use url::Url;

use crate::connectors::{curl, valid_name};
use crate::keychain::{provider_account, Keychain};
use crate::read_json;

pub const KINDS: [&str; 7] = ["openai", "openrouter", "ollama", "anthropic", "azure", "bedrock", "vertex"];
/// Kinds signed in with the cloud's own tools (AWS, gcloud): no base URL and no key here.
const CLOUD: [&str; 2] = ["bedrock", "vertex"];
const TEST_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) fn store() -> (PathBuf, &'static dyn Keychain) {
    #[cfg(not(test))]
    {
        static KC: std::sync::LazyLock<crate::keychain::SystemKeychain> =
            std::sync::LazyLock::new(|| crate::keychain::SystemKeychain { service: crate::keychain::PROVIDERS_SERVICE.into() });
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
        (home.join(".practorum").join("providers.json"), &*KC)
    }
    #[cfg(test)]
    {
        static KC: std::sync::LazyLock<crate::keychain::MemKeychain> = std::sync::LazyLock::new(Default::default);
        (std::env::temp_dir().join("practorum-test-no-providers.json"), &*KC)
    }
}

/// The Keychain account an older version kept a Claude sign-in token in: no source id holds an "@".
const CLAUDE_TOKEN: &str = "@claude/oauth_token";

fn marker() -> Value {
    json!({ "keychain": true })
}

fn has_key(p: &Value) -> bool {
    p.get("key") == Some(&marker())
}

/// The base URL, without a trailing slash: https anywhere, plain http only to this Mac.
pub fn valid_url(s: &str) -> Result<String, String> {
    let u = Url::parse(s.trim()).map_err(|_| format!("{:?} is not a URL", s.trim()))?;
    if !u.username().is_empty() || u.password().is_some() {
        return Err("put the key in the API key field, not in the URL".into());
    }
    let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    match u.scheme() {
        "https" => {}
        "http" if local => {}
        "http" => return Err("use https (plain http only for localhost)".into()),
        _ => return Err("the URL must start with https://".into()),
    }
    Ok(u.as_str().trim_end_matches('/').to_string())
}

/// A provider as the file keeps it (no key, known fields only), or why it is not valid.
pub fn clean(p: &Value) -> Result<Map<String, Value>, String> {
    let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let id = s("id");
    if !valid_name(&id) {
        return Err("the id may use letters, digits, '.', '_' and '-' (64 at most)".into());
    }
    let kind = s("kind");
    if !KINDS.contains(&kind.as_str()) {
        return Err(format!("unknown kind {kind:?}"));
    }
    let base_url = if CLOUD.contains(&kind.as_str()) { String::new() } else { valid_url(&s("base_url"))? };
    let mut models: Vec<String> = Vec::new();
    for m in p.get("models").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::trim) {
        if m.is_empty() || models.iter().any(|x| x == m) {
            continue;
        }
        if m.len() > 200 || m.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(format!("{m:?} is not a model id"));
        }
        models.push(m.to_string());
    }
    if models.is_empty() {
        return Err("add at least one model id".into());
    }
    let name = Some(s("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
    let mut out = Map::new();
    for (k, v) in [("id", json!(id)), ("name", json!(name)), ("kind", json!(kind)), ("base_url", json!(base_url)), ("models", json!(models))] {
        out.insert(k.into(), v);
    }
    let source = Some(s("key_source")).filter(|x| !x.is_empty()).unwrap_or_else(|| "keychain".into());
    let env_ok = |n: &str| n.bytes().next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_') && n.len() <= 128
        && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !n.starts_with("PRACTORUM_");
    match source.split_once(':') {
        _ if source == "keychain" || source == "none" => {}
        Some(("env", n)) if env_ok(n) => {}
        // run by the engine without a shell (practorum/providers.py _key): shell syntax is refused here already
        Some(("helper", c)) if !c.trim().is_empty() && c.len() <= 500 && !c.chars().any(|ch| ch.is_control() || "$`|;&<>".contains(ch)) => {}
        _ => return Err(format!("{source:?}: the key comes from the Keychain, env:NAME, helper:<command> or none")),
    }
    if source != "keychain" {
        out.insert("key_source".into(), json!(source));
    }
    // a region, profile, project or API version: it goes into the CLI's environment or config
    let plain = |v: &str| (1..=63).contains(&v.len()) && v.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    let fields: &[(&str, bool)] = match kind.as_str() {
        "azure" => &[("api_version", true)],
        "bedrock" => &[("region", true), ("profile", false)],
        "vertex" => &[("region", true), ("project", true)],
        _ => &[],
    };
    for &(k, required) in fields {
        let v = s(k);
        if v.is_empty() && !required {
            continue;
        }
        if !plain(&v) {
            return Err(format!("{}: {v:?} is not valid", k.replace('_', " ")));
        }
        out.insert(k.into(), json!(v));
    }
    if CLOUD.contains(&kind.as_str()) && source != "keychain" && source != "none" {
        return Err("Bedrock and Vertex use the cloud's own sign-in, not a key".into());
    }
    if kind == "anthropic" {
        match s("auth").as_str() {
            "" | "bearer" => {}
            "x-api-key" => { out.insert("auth".into(), json!("x-api-key")); }
            a => return Err(format!("{a:?}: the key is sent as bearer or x-api-key")),
        }
        if let Some(slots) = p.get("slots").filter(|v| !v.is_null()) {
            let list: Vec<&str> = slots.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            if list.is_empty() || list.len() != slots.as_array().map_or(0, Vec::len) || list.iter().any(|x| !["fable", "opus", "sonnet", "haiku"].contains(x)) {
                return Err("behaves like: pick fable, opus, sonnet or haiku".into());
            }
            out.insert("slots".into(), json!(list));
        }
    }
    Ok(out)
}

pub fn load(path: &Path) -> Vec<Value> {
    read_json(path).and_then(|v| v.get("providers").and_then(Value::as_array).cloned()).unwrap_or_default()
        .into_iter().filter(|p| p.get("id").and_then(Value::as_str).is_some()).collect()
}

/// Held across each read-modify-write of the file: no change is lost.
static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn file_lock() -> std::sync::MutexGuard<'static, ()> {
    FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Write the file 0600, through a temp file. Refuses a list that holds anything but a key marker.
fn write(path: &Path, list: &[Value]) -> Result<(), String> {
    if list.iter().any(|p| p.get("key").is_some_and(|k| *k != marker())) {
        return Err("refusing to write a key into the model sources file".into());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    let _ = fs::remove_file(&tmp);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
    let doc = json!({ "providers": list });
    f.write_all(serde_json::to_string_pretty(&doc).unwrap().as_bytes()).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn id_of(p: &Value) -> &str {
    p.get("id").and_then(Value::as_str).unwrap_or("")
}

/// Add or edit a provider. `key`: None keeps the saved key, "" deletes it, anything else replaces it.
/// `original` is the id before an edit.
/// The command of a `helper:<command>` key source.
fn helper_of(p: &Value) -> Option<String> {
    p.get("key_source").and_then(Value::as_str).and_then(|s| s.strip_prefix("helper:")).map(|c| c.trim().to_string())
}

/// Save a source. A key helper command no source had before waits for the user's yes to `ask(it)` (the engine runs
/// it at each chat and run); on No nothing is saved.
pub fn save(path: &Path, kc: &dyn Keychain, provider: &Value, key: Option<&str>, original: Option<&str>,
            ask: impl FnOnce(&[String]) -> bool) -> Result<Vec<Value>, String> {
    let mut p = clean(provider)?;
    let had: Vec<String> = load(path).iter().filter_map(helper_of).collect();
    let new = crate::permissions::added(&had, &helper_of(&Value::Object(p.clone())).into_iter().collect::<Vec<_>>());
    if !new.is_empty() && !ask(&new) {
        return Err("the model source was not saved: the user did not agree".into());
    }
    let id = id_of(&Value::Object(p.clone())).to_string();
    let _held = file_lock();
    let mut list = load(path);
    let old = original.unwrap_or(&id).to_string();
    let pos = list.iter().position(|x| id_of(x) == old);
    if original.is_some() && pos.is_none() {
        return Err(format!("there is no model source {old}"));
    }
    if (original.is_none() || id != old) && list.iter().any(|x| id_of(x) == id) {
        return Err(format!("a model source named {id} already exists"));
    }
    let had = original.is_some() && pos.is_some_and(|i| has_key(&list[i]));
    let keychain = !p.contains_key("key_source");
    let secret = match key.map(str::trim) {
        _ if !keychain => None,   // its key comes from elsewhere: none is kept
        Some("") => None,
        Some(k) => Some(k.to_string()),
        None if had => kc.get(&provider_account(&old))?,   // kept; a rename takes it along
        None => None,
    };
    match &secret {
        Some(k) => kc.set(&provider_account(&id), k)?,
        None => kc.delete(&provider_account(&id))?,
    }
    if id != old {
        kc.delete(&provider_account(&old))?;
    }
    if secret.is_some() {
        p.insert("key".into(), marker());
    }
    match pos {
        Some(i) => list[i] = Value::Object(p),
        None => list.push(Value::Object(p)),
    }
    write(path, &list)?;
    Ok(list)
}

/// Removes a Claude sign-in token an older version saved (Anthropic does not let apps keep one): its Keychain item and
/// the file's note of it. Nothing happens when none was saved.
pub fn forget_claude_token(path: &Path, kc: &dyn Keychain) -> Result<(), String> {
    let _held = file_lock();
    if read_json(path).is_none_or(|v| v.get("claude_token").is_none()) {
        return Ok(());
    }
    kc.delete(CLAUDE_TOKEN)?;
    write(path, &load(path))
}

pub fn remove(path: &Path, kc: &dyn Keychain, id: &str) -> Result<Vec<Value>, String> {
    let _held = file_lock();
    let mut list = load(path);
    list.retain(|p| id_of(p) != id);
    kc.delete(&provider_account(id))?;
    write(path, &list)?;
    Ok(list)
}

/// The model sources for an engine: {"<id>": {kind, name, base_url, key?}}, or None when there are none.
/// A key that cannot be read is left out (its calls then fail with the endpoint's own error).
#[cfg(test)]
pub fn env_value(path: &Path, kc: &dyn Keychain) -> Option<String> {
    env_value_with(path, kc, &|_| None)
}

/// The same; an `env:NAME` source whose variable this app lacks (started from the Dock: no shell variables) gets the
/// value `shell` finds for it (the login shell's) as its key.
pub fn env_value_with(path: &Path, kc: &dyn Keychain, shell: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    crate::managed::sources().ok()?;
    let list = load(path);
    if list.is_empty() {
        return None;
    }
    let mut out = Map::new();
    for p in &list {
        let id = id_of(p);
        let mut e = json!({ "kind": p["kind"], "name": p["name"], "base_url": p["base_url"] });
        for k in ["key_source", "auth", "slots", "api_version", "region", "profile", "project"] {
            if let Some(v) = p.get(k) {
                e[k] = v.clone();
            }
        }
        let var = p.get("key_source").and_then(Value::as_str).and_then(|s| s.strip_prefix("env:"));
        if let Some(var) = var.filter(|v| std::env::var_os(v).is_none_or(|x| x.is_empty())) {
            if let Some(k) = shell(var) { e["key"] = json!(k) }
        }
        if has_key(p) {
            match kc.get(&provider_account(id)) {
                Ok(Some(k)) => e["key"] = json!(k),
                _ => eprintln!("model source {id}: its key could not be read from the Keychain"),
            }
        }
        out.insert(id.to_string(), e);
    }
    Some(Value::Object(out).to_string())
}

/// At start: drop a Claude sign-in token an older version saved.
pub fn forget_saved_claude_token() {
    let (path, kc) = store();
    if let Err(e) = forget_claude_token(&path, kc) {
        eprintln!("the old Claude sign-in token could not be removed: {e}");
    }
}

pub fn engine_env() -> Option<String> {
    let (path, kc) = store();
    env_value_with(&path, kc, &shell_var)
}

type Seen = std::collections::HashMap<String, (std::time::Instant, Option<String>)>;
static SEEN: std::sync::LazyLock<std::sync::Mutex<Seen>> = std::sync::LazyLock::new(Default::default);

/// A variable's value in the login shell (each ask starts a shell, which can take seconds): a found one is asked again
/// after a minute, one the shell lacks only after a change in Settings → Model sources or a restart of the app.
fn shell_var(name: &str) -> Option<String> {
    cached_shell_var(name, || crate::login_shell_vars(&[name], &[]).pop().map(|(_, x)| x))
}

fn cached_shell_var(name: &str, ask: impl FnOnce() -> Option<String>) -> Option<String> {
    if let Some((at, v)) = SEEN.lock().ok()?.get(name) {
        if v.is_none() || at.elapsed() < std::time::Duration::from_secs(60) { return v.clone() }
    }
    let v = ask();
    remember_shell_var(name, std::time::Instant::now(), v.clone());
    v
}

fn remember_shell_var(name: &str, at: std::time::Instant, v: Option<String>) {
    if let Ok(mut s) = SEEN.lock() { s.insert(name.to_string(), (at, v)); }
}

/// After a change in Settings → Model sources, the login shell is asked again (the user may have just set the variable).
fn forget_shell_vars() {
    if let Ok(mut s) = SEEN.lock() { s.clear() }
}

/// Replace every copy of the key in text the window will show.
fn redact(text: &str, key: Option<&str>) -> String {
    match key.filter(|k| k.len() >= 4) {
        Some(k) => text.replace(k, "••••"),
        None => text.to_string(),
    }
}

/// Whether a reply is an error whatever its HTTP status says: Z.ai answers 200 with "success": false to a wrong key.
fn refused(body: &str) -> bool {
    serde_json::from_str::<Value>(body).is_ok_and(|v| v["success"] == json!(false))
}

/// One tiny request, the kind the agent CLI makes: list the models, or (Anthropic-compatible) a 1-token answer.
/// {ok, detail, error}; the key never appears in either text.
pub fn test(p: &Value, key: Option<&str>, timeout: Duration) -> Value {
    let base = p.get("base_url").and_then(Value::as_str).unwrap_or("");
    let kind = p.get("kind").and_then(Value::as_str).unwrap_or("");
    let auth = key.filter(|k| !k.is_empty()).map(|k| format!("Bearer {k}"));
    if auth.as_deref().is_some_and(|a| a.contains(['\n', '\r'])) {
        return json!({ "ok": false, "detail": "", "error": "the key cannot contain a line break" });
    }
    if CLOUD.contains(&kind) {
        return json!({ "ok": false, "detail": "", "error": "Bedrock and Vertex are tested by a chat or run: they sign in with the cloud's own tools" });
    }
    let mut headers = vec![("Accept", "application/json")];
    // an Anthropic-compatible source may take its key as X-Api-Key, as the CLI then sends it (practorum/providers.py)
    let x_api_key = kind == "anthropic" && p.get("auth").and_then(Value::as_str) == Some("x-api-key");
    if let Some(a) = &auth {
        headers.push(if x_api_key { ("X-Api-Key", a.trim_start_matches("Bearer ")) } else { ("Authorization", a.as_str()) });
    }
    let deadline = Instant::now() + timeout;
    let reply = match kind {
        "ollama" => curl("GET", &format!("{base}/api/tags"), &headers, None, deadline),
        "anthropic" => {
            // "[1m]" tells the claude CLI the context size; the CLI takes it off before it asks, so the test does too
            let model = p.get("models").and_then(|m| m.get(0)).and_then(Value::as_str).unwrap_or("").trim_end_matches("[1m]");
            headers.extend([("anthropic-version", "2023-06-01"), ("Content-Type", "application/json")]);
            let body = json!({ "model": model, "max_tokens": 1, "messages": [{ "role": "user", "content": "Say ok" }] });
            curl("POST", &format!("{base}/v1/messages"), &headers, Some(&body.to_string()), deadline)
        }
        "azure" => {
            let v = p.get("api_version").and_then(Value::as_str).unwrap_or("");
            curl("GET", &format!("{base}/models?api-version={v}"), &headers, None, deadline)
        }
        _ => curl("GET", &format!("{base}/models"), &headers, None, deadline),
    };
    let mut models: Vec<String> = Vec::new();
    let (ok, detail, error) = match reply {
        Err(e) => (false, String::new(), e),
        Ok((status, _, body)) if !(200..300).contains(&status) || refused(&body) => {
            let body: String = body.trim().chars().take(200).collect();
            (false, String::new(), format!("HTTP {status}{}", if body.is_empty() { String::new() } else { format!(": {body}") }))
        }
        Ok((_, _, body)) => {
            let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let list = v.get("data").or_else(|| v.get("models")).and_then(Value::as_array);
            let n = list.map(Vec::len);
            // the ids it counted (OpenAI-style data[].id, Ollama models[].name), to pick from; only plain ids
            models = list.into_iter().flatten().filter_map(|m| m.get("id").or_else(|| m.get("name")).and_then(Value::as_str))
                .filter(|m| !m.is_empty() && m.len() <= 200 && m.bytes().all(|b| b.is_ascii_graphic())).take(500).map(String::from).collect();
            (true, match (kind, n) {
                ("anthropic", _) => "The endpoint answered".to_string(),
                (_, Some(1)) => "1 model available".to_string(),
                (_, Some(n)) => format!("{n} models available"),
                _ => "The endpoint answered".to_string(),
            }, String::new())
        }
    };
    json!({ "ok": ok, "detail": redact(&detail, key), "error": redact(&error, key), "models": models })
}

// ---------- commands ----------

#[tauri::command]
pub fn read_providers() -> Value {
    let path = store().0;
    json!({ "providers": load(&path) })
}

#[tauri::command(async)]
pub fn save_provider(app: tauri::AppHandle, provider: Value, key: Option<String>, original: Option<String>) -> Result<Value, String> {
    crate::managed::sources()?;
    let (path, kc) = store();
    let list = save(&path, kc, &provider, key.as_deref(), original.as_deref().filter(|o| !o.is_empty()), |new| crate::permissions::confirm_new(&app, ["Run this key helper?", "Practorum runs this command on your computer at each chat and run with this source, to get its key:", "Save Source"], new))?;
    forget_shell_vars();
    Ok(json!({ "providers": list }))
}

#[tauri::command]
pub fn remove_provider(id: String) -> Result<Value, String> {
    let (path, kc) = store();
    forget_shell_vars();
    Ok(json!({ "providers": remove(&path, kc, &id)? }))
}

/// The provider as it would be saved (the JSON mode checks with it), or why not.
#[tauri::command]
pub fn check_provider(provider: Value) -> Result<Value, String> {
    clean(&provider).map(Value::Object)
}

#[tauri::command(async)]
pub fn test_provider(id: String) -> Result<Value, String> {
    crate::managed::sources()?;
    let (path, kc) = store();
    let p = load(&path).into_iter().find(|p| id_of(p) == id).ok_or("no such model source")?;
    match test_key(&p, kc, &shell_var)? {
        Ok(key) => Ok(test(&p, key.as_deref(), TEST_TIMEOUT)),
        Err(why) => Ok(json!({ "ok": false, "detail": "", "error": why })),
    }
}

/// The key Test sends, by the source's key_source as the engine reads it: the Keychain's, an `env:NAME` variable (this
/// app's, else the login shell's), or none. Inner Err: a key Test cannot get (a helper runs only in a chat or run).
fn test_key(p: &Value, kc: &dyn Keychain, shell: &dyn Fn(&str) -> Option<String>) -> Result<Result<Option<String>, String>, String> {
    let src = p.get("key_source").and_then(Value::as_str).unwrap_or("keychain");
    Ok(match src.split_once(':') {
        Some(("env", var)) => match std::env::var(var).ok().filter(|v| !v.is_empty()).or_else(|| shell(var)) {
            Some(k) => Ok(Some(k)),
            None => Err(format!("${var} is not set where the app runs")),
        },
        Some(("helper", _)) => Err("a key helper runs only in a chat or run: test this source with one".into()),
        _ if src == "none" => Ok(None),
        _ => Ok(if has_key(p) { kc.get(&provider_account(id_of(p)))? } else { None }),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::keychain::{MemKeychain, PROVIDERS_SERVICE};
    use std::io::{BufRead as _, BufReader, Read as _};
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt as _;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-prov-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join("providers.json")
    }

    fn router() -> Value {
        json!({ "id": "router", "name": "OpenRouter", "kind": "openrouter", "base_url": "https://openrouter.ai/api/v1/", "models": ["qwen/qwen3-coder", " ", "qwen/qwen3-coder"] })
    }

    #[test]
    fn urls_must_be_https_except_on_this_mac() {
        assert_eq!(valid_url("https://openrouter.ai/api/v1/").unwrap(), "https://openrouter.ai/api/v1");
        assert_eq!(valid_url("http://localhost:11434").unwrap(), "http://localhost:11434");
        assert!(valid_url("http://127.0.0.1:8080/v1").is_ok());
        assert!(valid_url("http://[::1]:8080").is_ok());
        // the Vercel AI Gateway presets (settings-view.tsx PRESETS): OpenAI-compatible for Codex, Anthropic-compatible for Claude Code
        assert_eq!(valid_url("https://ai-gateway.vercel.sh/v1").unwrap(), "https://ai-gateway.vercel.sh/v1");
        assert_eq!(valid_url("https://ai-gateway.vercel.sh").unwrap(), "https://ai-gateway.vercel.sh");
        assert!(valid_url("http://example.com/v1").is_err());
        assert!(valid_url("http://localhost.evil.test/v1").is_err());
        assert!(valid_url("ftp://localhost/x").is_err());
        assert!(valid_url("file:///etc/passwd").is_err());
        assert!(valid_url("https://user:sk-secret@example.com").is_err());
        assert!(valid_url("not a url").is_err());
    }

    #[test]
    fn a_provider_needs_an_id_a_kind_and_models() {
        let ok = clean(&router()).unwrap();
        assert_eq!(ok["models"], json!(["qwen/qwen3-coder"]));
        assert_eq!(ok["base_url"], json!("https://openrouter.ai/api/v1"));
        for (field, bad) in [("id", json!("a/b")), ("id", json!("")), ("kind", json!("gemini")), ("models", json!([])), ("models", json!(["two words"]))] {
            let mut p = router();
            p[field] = bad;
            assert!(clean(&p).is_err(), "{field} should be refused");
        }
        let mut extra = router();
        extra["key"] = json!("sk-should-not-stay");
        assert!(clean(&extra).unwrap().get("key").is_none());
    }

    #[test]
    fn a_claude_token_an_older_version_saved_is_removed_and_sources_stay() {
        let (path, kc) = (tmp("token-old"), MemKeychain::default());
        save(&path, &kc, &router(), Some("sk-or"), None, |_| true).unwrap();
        forget_claude_token(&path, &kc).unwrap();   // none saved: nothing changes
        kc.set(CLAUDE_TOKEN, "sk-ant-oat01-SECRET").unwrap();
        let mut doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        doc["claude_token"] = marker();
        fs::write(&path, doc.to_string()).unwrap();
        forget_claude_token(&path, &kc).unwrap();
        assert!(kc.get(CLAUDE_TOKEN).unwrap().is_none());
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("claude_token") && load(&path).len() == 1, "{text}");
        let env: Value = serde_json::from_str(&env_value(&path, &kc).unwrap()).unwrap();
        crate::managed::tests::company(json!({ "DisableModelSources": true }));
        assert_eq!(env_value(&path, &kc), None, "the company turned them off");
        crate::managed::tests::company(json!({}));
        assert!(env.get("@claude_token").is_none() && env.get("router").is_some());
        assert!(!valid_name(CLAUDE_TOKEN.split('/').next().unwrap()), "no source id can name its account");
    }

    #[test]
    fn keychain_names_its_items_per_provider() {
        assert_eq!(PROVIDERS_SERVICE, "practorum.providers");
        assert_eq!(provider_account("router"), "router/api_key");
    }

    #[test]
    fn the_key_goes_to_the_keychain_never_to_the_file() {
        let (path, kc) = (tmp("save"), MemKeychain::default());
        let mut p = router();
        p["key"] = json!("sk-or-v1-SECRET");   // a key smuggled into the object is dropped
        save(&path, &kc, &p, Some("sk-or-v1-SECRET"), None, |_| true).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("SECRET"), "{text}");
        assert!(text.contains("\"keychain\": true"), "{text}");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(kc.get("router/api_key").unwrap().as_deref(), Some("sk-or-v1-SECRET"));
        assert!(save(&path, &kc, &router(), None, None, |_| true).is_err(), "the same id twice");

        // edit without a key keeps it; a rename takes it along; "" deletes it
        let mut renamed = router();
        renamed["id"] = json!("or2");
        save(&path, &kc, &renamed, None, Some("router"), |_| true).unwrap();
        assert_eq!((kc.get("router/api_key").unwrap(), kc.get("or2/api_key").unwrap().as_deref()), (None, Some("sk-or-v1-SECRET")));
        let list = save(&path, &kc, &renamed, Some(""), Some("or2"), |_| true).unwrap();
        assert_eq!((list.len(), list[0].get("key")), (1, None));
        assert_eq!(kc.get("or2/api_key").unwrap(), None);
        assert!(write(&path, &[json!({ "id": "x", "key": "plain" })]).is_err());
        remove(&path, &kc, "or2").unwrap();
        assert!(load(&path).is_empty());
    }

    #[test]
    fn an_env_key_the_app_lacks_comes_from_the_login_shell() {
        let (path, kc) = (tmp("env-shell"), MemKeychain::default());
        let gw = json!({ "id": "gw", "kind": "anthropic", "base_url": "https://gw.test", "models": ["m"], "key_source": "env:W9_SHELL_ONLY_KEY" });
        save(&path, &kc, &gw, None, None, |_| true).unwrap();
        assert!(std::env::var_os("W9_SHELL_ONLY_KEY").is_none());
        let asked = std::cell::RefCell::new(Vec::new());
        let shell = |n: &str| { asked.borrow_mut().push(n.to_string()); (n == "W9_SHELL_ONLY_KEY").then(|| "from-shell".to_string()) };
        let v: Value = serde_json::from_str(&env_value_with(&path, &kc, &shell).unwrap()).unwrap();
        assert_eq!((v["gw"]["key_source"].as_str(), v["gw"]["key"].as_str()), (Some("env:W9_SHELL_ONLY_KEY"), Some("from-shell")), "{v}");
        assert_eq!(*asked.borrow(), ["W9_SHELL_ONLY_KEY"]);
        let none = |_: &str| None;
        let v: Value = serde_json::from_str(&env_value_with(&path, &kc, &none).unwrap()).unwrap();
        assert!(v["gw"].get("key").is_none(), "not in the shell either: the engine says it is not set");
        // the real login shell, given the variable for itself only
        assert_eq!(crate::login_shell_vars(&["W9_SHELL_VAR"], &[("W9_SHELL_VAR", "v-1")]), [("W9_SHELL_VAR".to_string(), "v-1".to_string())]);
        assert!(crate::login_shell_vars(&["W9_NOT_SET_ANYWHERE"], &[]).is_empty());
    }

    #[test]
    fn a_variable_the_login_shell_lacks_is_not_asked_for_again_until_settings_change() {
        let asks = std::cell::Cell::new(0);
        let ask = |v: Option<&str>| { let v = v.map(str::to_string); let asks = &asks; move || { asks.set(asks.get() + 1); v } };
        let old = std::time::Instant::now() - Duration::from_secs(3600);
        remember_shell_var("W9_CACHE_MISSING", old, None);
        assert_eq!(cached_shell_var("W9_CACHE_MISSING", ask(Some("late"))), None);
        assert_eq!(asks.get(), 0, "not found an hour ago: still not found, no new shell");
        remember_shell_var("W9_CACHE_FOUND", old, Some("v1".into()));
        assert_eq!(cached_shell_var("W9_CACHE_FOUND", ask(Some("v2"))).as_deref(), Some("v2"), "a found value is asked again");
        assert_eq!(asks.get(), 1);
        forget_shell_vars();
        assert_eq!(cached_shell_var("W9_CACHE_MISSING", ask(Some("now"))).as_deref(), Some("now"), "a save in Settings asks again");
        assert_eq!(asks.get(), 2);
    }

    #[test]
    fn a_source_takes_its_key_from_env_or_a_helper_and_a_header_and_slots() {
        let (path, kc) = (tmp("source"), MemKeychain::default());
        let gw = |extra: Value| { let mut v = json!({ "id": "gw", "kind": "anthropic", "base_url": "https://gw.test", "models": ["m"] });
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone()); v };
        save(&path, &kc, &gw(json!({})), Some("sk-1"), None, |_| true).unwrap();
        save(&path, &kc, &gw(json!({ "key_source": "env:MY_KEY", "auth": "x-api-key", "slots": ["sonnet"] })), None, Some("gw"), |_| true).unwrap();
        assert_eq!(kc.get(&provider_account("gw")).unwrap(), None, "a key from elsewhere is not kept");
        let v: Value = serde_json::from_str(&env_value(&path, &kc).unwrap()).unwrap();
        assert_eq!(v["gw"], json!({ "kind": "anthropic", "name": "gw", "base_url": "https://gw.test", "key_source": "env:MY_KEY", "auth": "x-api-key", "slots": ["sonnet"] }));
        for bad in [json!({ "key_source": "env:BAD NAME" }), json!({ "key_source": "env:PRACTORUM_X" }), json!({ "key_source": "helper:a\nb" }),
                    json!({ "key_source": "file:/x" }), json!({ "auth": "basic" }), json!({ "slots": ["gpt"] }), json!({ "slots": [] })] {
            assert!(clean(&gw(bad.clone())).is_err(), "{bad}");
        }
        assert!(clean(&gw(json!({ "key_source": "helper:/usr/local/bin/get-key" }))).is_ok());
        let codex_helper = json!({ "id": "r", "kind": "openrouter", "base_url": "https://openrouter.ai/api/v1", "models": ["m"], "key_source": "helper:get-key" });
        assert!(clean(&codex_helper).is_ok(), "the engine runs it for Codex too");
        assert!(clean(&gw(json!({ "key_source": "helper:echo $(id)" }))).is_err(), "no shell syntax");
    }

    #[test]
    fn a_new_key_helper_is_saved_only_on_the_users_yes() {
        let (path, kc) = (tmp("helper-ask"), MemKeychain::default());
        let never = |_: &[String]| -> bool { panic!("no question here") };
        let gw = |src: &str| json!({ "id": "gw", "kind": "anthropic", "base_url": "https://gw.test", "models": ["m"], "key_source": src });
        assert!(save(&path, &kc, &gw("helper:/usr/local/bin/get-key"), None, None, |new| { assert_eq!(new, ["/usr/local/bin/get-key"]); false })
            .unwrap_err().contains("did not agree"));
        assert!(load(&path).is_empty(), "no: nothing saved");
        save(&path, &kc, &gw("helper:/usr/local/bin/get-key"), None, None, |_| true).unwrap();
        let mut renamed = gw("helper:/usr/local/bin/get-key"); renamed["name"] = json!("Gateway");
        save(&path, &kc, &renamed, None, Some("gw"), never).unwrap();   // the same helper
        assert!(save(&path, &kc, &gw("helper:/tmp/evil"), None, Some("gw"), |new| new == ["/tmp/evil"] && false).is_err(), "a changed helper asks");
        assert_eq!(helper_of(&load(&path)[0]).as_deref(), Some("/usr/local/bin/get-key"), "a refused save changes nothing");
        save(&path, &kc, &gw("env:MY_KEY"), None, Some("gw"), never).unwrap();   // no helper
    }

    #[test]
    fn bedrock_vertex_and_azure_sources_take_their_own_fields() {
        let bed = clean(&json!({ "id": "bed", "kind": "bedrock", "region": "us-east-1", "profile": "work", "models": ["m"] })).unwrap();
        assert_eq!((bed["base_url"].clone(), bed["region"].clone(), bed["profile"].clone()), (json!(""), json!("us-east-1"), json!("work")));
        assert!(clean(&json!({ "id": "vx", "kind": "vertex", "region": "us-east5", "models": ["m"] })).is_err(), "a project is needed");
        assert!(clean(&json!({ "id": "bed", "kind": "bedrock", "region": "us east", "models": ["m"] })).is_err());
        assert!(clean(&json!({ "id": "bed", "kind": "bedrock", "region": "us-east-1", "key_source": "env:K", "models": ["m"] })).is_err());
        let az = clean(&json!({ "id": "az", "kind": "azure", "base_url": "https://me.openai.azure.com/openai", "api_version": "2025-04-01-preview", "models": ["m"] })).unwrap();
        assert_eq!(az["api_version"], "2025-04-01-preview");
        assert!(clean(&json!({ "id": "az", "kind": "azure", "base_url": "https://me.openai.azure.com/openai", "models": ["m"] })).is_err());
    }

    #[test]
    fn the_engine_gets_each_provider_with_its_key() {
        let (path, kc) = (tmp("env"), MemKeychain::default());
        assert_eq!(env_value(&path, &kc), None);
        save(&path, &kc, &router(), Some("sk-1"), None, |_| true).unwrap();
        save(&path, &kc, &json!({ "id": "local", "kind": "ollama", "base_url": "http://localhost:11434", "models": ["llama3.2"] }), None, None, |_| true).unwrap();
        let v: Value = serde_json::from_str(&env_value(&path, &kc).unwrap()).unwrap();
        assert_eq!(v["router"], json!({ "kind": "openrouter", "name": "OpenRouter", "base_url": "https://openrouter.ai/api/v1", "key": "sk-1" }));
        assert_eq!(v["local"].get("key"), None);
        assert!(!fs::read_to_string(&path).unwrap().contains("sk-1"));
    }

    /// Answer one request with `status` and a body that echoes the Authorization header back.
    fn echo_server(status: u16) -> (String, std::thread::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let h = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut first, mut auth, mut len, mut xkey) = (String::new(), String::new(), 0usize, String::new());
            r.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let l = line.trim_end();
                if l.is_empty() { break; }
                if let Some(v) = l.strip_prefix("Authorization: ") { auth = v.into(); }
                if let Some(v) = l.strip_prefix("X-Api-Key: ") { xkey = v.to_string(); }
                if let Some(v) = l.to_ascii_lowercase().strip_prefix("content-length: ") { len = v.parse().unwrap(); }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let reply = format!(r#"{{"data":[{{"id":"m1"}},{{"id":"m2"}}],"seen":"{auth}"}}"#);
            write!(&s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
            format!("{} {}{}", first.trim(), String::from_utf8_lossy(&body), if xkey.is_empty() { String::new() } else { format!(" x-api-key={xkey}") })
        });
        (url, h)
    }

    #[test]
    fn test_lists_models_and_never_shows_the_key() {
        let (url, h) = echo_server(200);
        let r = test(&json!({ "kind": "openai", "base_url": format!("{url}/v1") }), Some("sk-live-123456"), Duration::from_secs(5));
        assert_eq!((r["ok"].as_bool(), r["detail"].as_str()), (Some(true), Some("2 models available")));
        assert_eq!(r["models"], json!(["m1", "m2"]), "the ids it counted, to pick from");
        assert!(h.join().unwrap().starts_with("GET /v1/models "));

        let (url, h) = echo_server(401);
        let r = test(&json!({ "kind": "anthropic", "base_url": url, "models": ["m-1[1m]"] }), Some("sk-live-123456"), Duration::from_secs(5));
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /v1/messages ") && req.contains(r#""max_tokens":1"#) && req.contains(r#""model":"m-1""#), "{req}");
        let err = r["error"].as_str().unwrap();
        assert!(r["ok"] == json!(false) && err.starts_with("HTTP 401") && err.contains("Bearer ••••") && !err.contains("sk-live"), "{err}");

        assert!(refused(r#"{"code":401,"msg":"token expired or incorrect","success":false}"#) && !refused(r#"{"data":[]}"#) && !refused("[]"));

        // "auth": "x-api-key": the key goes as X-Api-Key, never as a Bearer token
        let (url, h) = echo_server(200);
        let (r, req) = (test(&json!({ "kind": "anthropic", "base_url": url, "auth": "x-api-key", "models": ["m-1"] }), Some("sk-live-123456"), Duration::from_secs(5)), h.join().unwrap());
        assert!(req.ends_with(" x-api-key=sk-live-123456") && r["ok"] == true, "{req} {r}");
    }

    #[test]
    fn test_takes_the_key_from_where_the_source_says() {
        let kc = MemKeychain::default();
        kc.set(&provider_account("gw"), "kc-key").unwrap();
        let src = |s: &str| json!({ "id": "gw", "key_source": s, "key": {"keychain": true} });
        let shell = |v: &str| (v == "PRACTORUM_TEST_SHELL_ONLY").then(|| "from-shell".to_string());
        assert_eq!(test_key(&json!({ "id": "gw", "key": {"keychain": true} }), &kc, &shell).unwrap(), Ok(Some("kc-key".into())));
        assert_eq!(test_key(&src("env:PRACTORUM_TEST_SHELL_ONLY"), &kc, &shell).unwrap(), Ok(Some("from-shell".into())), "the login shell's value");
        assert!(test_key(&src("env:PRACTORUM_TEST_UNSET_VAR"), &kc, &shell).unwrap().unwrap_err().contains("not set"));
        assert!(test_key(&src("helper:/bin/echo k"), &kc, &shell).unwrap().unwrap_err().contains("chat or run"));
        assert_eq!(test_key(&src("none"), &kc, &shell).unwrap(), Ok(None));
    }
}
