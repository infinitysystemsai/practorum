// Connectors: MCP servers the agents can use in runs and chats.
//
// The file `~/.practorum/connectors.json` (written 0600) never holds a secret value:
//
//   {"mcpServers": {
//     "github": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github"],
//                "env": {"GITHUB_PERSONAL_ACCESS_TOKEN": {"keychain": true}}},
//     "linear": {"type": "http", "url": "https://mcp.linear.app/mcp",
//                "headers": {"X-Api-Key": {"keychain": true}}, "oauth": true, "disabled": true}
//   }}
//
// - A server is stdio (`command`, `args`, `env`) or remote (`"type": "http"` or `"sse"`, `url`, `headers`).
// - `"disabled_tools": [...]` names tools the agents never get (Claude Code: --disallowedTools, Codex: its own
//   disabled_tools); the engine reads them from this file, so the resolved file an engine gets leaves them out.
// - Every env and header value is a secret: the file keeps `{"keychain": true}` and the value lives
//   in the Keychain, account "<name>/<KEY>" (keychain.rs). An old file with plain values is
//   moved there on first read (`load`).
// - `"disabled": true` keeps a server out of runs and chats. `"oauth": true` means the user signed in
//   with Connect (oauth.rs): `resolve_server` adds `Authorization: Bearer <access token>` from the
//   Keychain and renews the token first when it is about to expire.
// - Names: letters, digits, `.`, `_`, `-` (`valid_name`). Env keys are shell names, header names HTTP tokens.
//
// Helpers: `load`, `save_server`, `remove_server`, `set_enabled`, `resolve`, `resolve_server`,
// `engine_config` (the resolved temp file an engine gets), `scan_imports` / `import`, `test_server`,
// `search_registry` (the official MCP Registry, trimmed and checked).

pub mod oauth;

use std::fs;
use crate::grants::NoGrants as _;
use std::io::{BufRead as _, Read as _, Write as _};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::keychain::{account, oauth_accounts, Keychain};
use crate::read_json;

const SECRET_FIELDS: [&str; 2] = ["env", "headers"];
const TEST_TIMEOUT: Duration = Duration::from_secs(20);
const PROTOCOL: &str = "2025-06-18";

fn marker() -> Value {
    json!({ "keychain": true })
}

fn is_marker(v: &Value) -> bool {
    v.get("keychain") == Some(&json!(true))
}

/// The file and Keychain the commands use. Tests get a file that does not exist and an in-memory Keychain.
pub(crate) fn store() -> (PathBuf, &'static dyn Keychain) {
    #[cfg(not(test))]
    {
        static KC: std::sync::LazyLock<crate::keychain::SystemKeychain> = std::sync::LazyLock::new(Default::default);
        (crate::state_dir().join("connectors.json"), &*KC)
    }
    #[cfg(test)]
    {
        static KC: std::sync::LazyLock<crate::keychain::MemKeychain> = std::sync::LazyLock::new(Default::default);
        (std::env::temp_dir().join("practorum-test-no-connectors.json"), &*KC)
    }
}

pub fn valid_name(n: &str) -> bool {
    (1..=64).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Whether its tools would carry the name of one of Practorum's own servers: the engine leaves such a connector out
/// (`_keep_own_names` in practorum/engine/cli_agent.py, the same rule and names).
fn own_name(n: &str) -> bool {
    let word = n.replace('.', "_") + "__";
    ["practorum__", "track__", "practorum_computer__", "practorum_mac__", "practorum_browser__"].iter().any(|own| word.starts_with(own))
}

fn valid_key(field: &str, k: &str) -> bool {
    let first_ok = k.bytes().next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_' || field == "headers");
    first_ok && k.len() <= 128 && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || (field == "headers" && b == b'-'))
}

/// A remote server: streamable HTTP or the older SSE transport.
fn is_http(server: &Value) -> bool {
    matches!(server.get("type").and_then(Value::as_str), Some("http" | "sse"))
}

/// An MCP tool name: 1 to 128 of letters, digits, `_`, `-` and `.`.
pub(crate) fn valid_tool(t: &str) -> bool {
    (1..=128).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// The tool lists a server keeps: what the user turned off, and (connector review) what was approved or awaits review.
const TOOL_LISTS: [&str; 3] = ["disabled_tools", "approved_tools", "pending_tools"];

fn servers_mut(cfg: &mut Value) -> &mut Map<String, Value> {
    if !cfg.get("mcpServers").is_some_and(Value::is_object) {
        cfg["mcpServers"] = json!({});
    }
    cfg["mcpServers"].as_object_mut().unwrap()
}

/// One change of the connectors file at a time (load, change, write): the UI's saves and a kept sign-in error.
static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn file_lock() -> std::sync::MutexGuard<'static, ()> {
    FILE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Write the file 0600, through a temp file. Refuses a config that still holds a secret value.
fn write(path: &Path, cfg: &Value) -> Result<(), String> {
    let plain = cfg.get("mcpServers").and_then(Value::as_object).into_iter().flatten().any(|(_, s)| {
        SECRET_FIELDS.iter().any(|f| s.get(*f).and_then(Value::as_object).is_some_and(|m| m.values().any(|v| !is_marker(v))))
    });
    if plain {
        return Err("refusing to write a secret value into the connectors file".into());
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
    f.write_all(serde_json::to_string_pretty(cfg).unwrap().as_bytes()).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// The connectors file. Plain values from an older file move to the Keychain, and the file is rewritten without them.
pub fn load(path: &Path, kc: &dyn Keychain) -> Result<Value, String> {
    let mut cfg = read_json(path).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mut moved = false;
    for (name, server) in servers_mut(&mut cfg).iter_mut() {
        for field in SECRET_FIELDS {
            let Some(map) = server.get_mut(field).and_then(Value::as_object_mut) else { continue };
            for (k, v) in map.iter_mut() {
                if is_marker(v) {
                    continue;
                }
                let text = match &*v { Value::String(s) => s.clone(), other => other.to_string() };
                kc.set(&account(name, k), &text)?;
                *v = marker();
                moved = true;
            }
        }
    }
    if moved {
        write(path, &cfg)?;
    }
    Ok(cfg)
}

/// Keep only the fields of the model, so nothing unknown (or secret) rides along into the file.
fn clean(server: &Value) -> Result<Value, String> {
    let mut out = Map::new();
    if is_http(server) {
        let url = server.get("url").and_then(Value::as_str).unwrap_or("").trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("a remote connector needs an http(s) URL".into());
        }
        out.insert("type".into(), json!(if server["type"] == "sse" { "sse" } else { "http" }));
        out.insert("url".into(), json!(url));
    } else {
        let command = server.get("command").and_then(Value::as_str).unwrap_or("").trim();
        if command.is_empty() {
            return Err("a connector needs a command".into());
        }
        let args: Vec<String> = server.get("args").and_then(Value::as_array).into_iter().flatten()
            .map(|a| a.as_str().map(str::to_string).unwrap_or_else(|| a.to_string())).collect();
        out.insert("command".into(), json!(command));
        out.insert("args".into(), json!(args));
    }
    let field = if is_http(server) { "headers" } else { "env" };
    if let Some(map) = server.get(field).and_then(Value::as_object) {
        if let Some(bad) = map.keys().find(|k| !valid_key(field, k)) {
            return Err(format!("{bad:?} is not a valid {} name", if field == "env" { "variable" } else { "header" }));
        }
        if !map.is_empty() {
            out.insert(field.into(), Value::Object(map.clone()));
        }
    }
    for flag in ["disabled", "oauth"] {
        if server.get(flag) == Some(&json!(true)) {
            out.insert(flag.into(), json!(true));
        }
    }
    for list in TOOL_LISTS {
        let Some(v) = server.get(list) else { continue };
        let names: Vec<&str> = v.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if names.len() > 1000 || v.as_array().is_none_or(|a| a.len() != names.len()) || names.iter().any(|t| !valid_tool(t)) {
            return Err(format!("{list}: a list of tool names (letters, digits, '_', '-', '.')"));
        }
        let mut seen: Vec<&str> = Vec::new();
        names.into_iter().for_each(|t| if !seen.contains(&t) { seen.push(t) });
        if !seen.is_empty() {
            out.insert(list.into(), json!(seen));
        }
    }
    Ok(Value::Object(out))
}

fn secret_keys(server: &Value) -> Vec<String> {
    SECRET_FIELDS.iter().filter_map(|f| server.get(*f).and_then(Value::as_object)).flat_map(|m| m.keys().cloned()).collect()
}

/// Add or change one server. A string value is a new secret; `{"keychain": true}` keeps the saved one
/// (from `original` when the server is renamed). Secrets of keys that are gone are deleted.
pub fn save_server(path: &Path, kc: &dyn Keychain, name: &str, server: &Value, original: Option<&str>) -> Result<(), String> {
    if !valid_name(name) {
        return Err("a name may use letters, digits, '.', '_' and '-' only".into());
    }
    if own_name(name) && original != Some(name) {
        return Err(format!("Practorum uses the name {name} itself: give the connector another one"));
    }
    let mut server = clean(server)?;
    let _one = file_lock();
    let mut cfg = load(path, kc)?;
    let servers = servers_mut(&mut cfg);
    let from = original.unwrap_or(name);
    if from != name && servers.contains_key(name) || original.is_none() && servers.contains_key(name) {
        return Err(format!("a connector named {name} already exists"));
    }
    let old = servers.get(from).cloned();
    // an edit from the form does not send the tool lists: they stay
    for list in TOOL_LISTS {
        if let (None, Some(v)) = (server.get(list), old.as_ref().and_then(|o| o.get(list))) {
            server[list] = v.clone();
        }
    }
    for field in SECRET_FIELDS {
        let Some(map) = server.get_mut(field).and_then(Value::as_object_mut) else { continue };
        for (k, v) in map.iter_mut() {
            match &*v {
                Value::String(s) => kc.set(&account(name, k), s)?,
                v if is_marker(v) && from != name => {
                    if let Some(s) = kc.get(&account(from, k))? {
                        kc.set(&account(name, k), &s)?;
                    }
                }
                v if is_marker(v) => {}
                _ => return Err(format!("{k}: a value must be text")),
            }
            *v = marker();
        }
    }
    if from != name {
        for (old, new) in oauth_accounts(from).iter().zip(oauth_accounts(name)) {
            if let Some(v) = kc.get(old)? {
                kc.set(&new, &v)?;
            }
        }
    }
    let keep = secret_keys(&server);
    servers.remove(from);
    servers.insert(name.into(), server);
    write(path, &cfg)?;
    // only after the file is saved: a failed save must not lose a secret
    for k in old.as_ref().map(secret_keys).unwrap_or_default() {
        if from != name || !keep.contains(&k) {
            kc.delete(&account(from, &k))?;
        }
    }
    if from != name {
        oauth_accounts(from).iter().try_for_each(|a| kc.delete(a))?;
    }
    Ok(())
}

pub fn remove_server(path: &Path, kc: &dyn Keychain, name: &str) -> Result<(), String> {
    let _one = file_lock();
    let mut cfg = load(path, kc)?;
    let Some(old) = servers_mut(&mut cfg).remove(name) else { return Ok(()) };
    write(path, &cfg)?;
    for k in secret_keys(&old) {
        kc.delete(&account(name, &k))?;
    }
    oauth_accounts(name).iter().try_for_each(|a| kc.delete(a))
}

pub fn set_enabled(path: &Path, kc: &dyn Keychain, name: &str, enabled: bool) -> Result<(), String> {
    let _one = file_lock();
    let mut cfg = load(path, kc)?;
    let server = servers_mut(&mut cfg).get_mut(name).and_then(Value::as_object_mut).ok_or("no such connector")?;
    if enabled {
        server.remove("disabled");
    } else {
        server.insert("disabled".into(), json!(true));
    }
    write(path, &cfg)
}

/// Turn one tool of a server on or off for the agents; turning a tool on also ends its review (connector review).
pub fn set_tool_enabled(path: &Path, kc: &dyn Keychain, name: &str, tool: &str, enabled: bool) -> Result<Value, String> {
    if !valid_tool(tool) {
        return Err(format!("{tool:?} is not a tool name"));
    }
    let _one = file_lock();
    let mut cfg = load(path, kc)?;
    let server = servers_mut(&mut cfg).get_mut(name).and_then(Value::as_object_mut).ok_or("no such connector")?;
    let was_pending = server.get("pending_tools").and_then(Value::as_array).is_some_and(|p| p.contains(&json!(tool)));
    let mut edit = |list: &str, add: bool| {
        let mut v: Vec<Value> = server.get(list).and_then(Value::as_array).cloned().unwrap_or_default();
        v.retain(|x| x != tool);
        if add {
            v.push(json!(tool));
        }
        if v.is_empty() { server.remove(list); } else { server.insert(list.into(), json!(v)); }
    };
    edit("disabled_tools", !enabled);
    // either way the user decided on it: a tool under review is reviewed now
    if was_pending {
        edit("pending_tools", false);
        edit("approved_tools", true);
    }
    let out = Value::Object(server.clone());
    write(path, &cfg)?;
    Ok(out)
}

/// Compare a server's tools/list with the tools the user approved: the first list is the approved one; a tool that
/// shows up later arrives turned off and under review (`pending_tools`) until the user decides on it.
pub fn review_tools(path: &Path, kc: &dyn Keychain, name: &str, tools: &[String]) -> Result<Value, String> {
    let _one = file_lock();
    let mut cfg = load(path, kc)?;
    let server = servers_mut(&mut cfg).get_mut(name).and_then(Value::as_object_mut).ok_or("no such connector")?;
    if tools.iter().any(|t| !valid_tool(t)) || tools.len() > 1000 {   // a tool it cannot hold off: none of its tools reach an agent
        server.insert("disabled".into(), json!(true));
        write(path, &cfg)?;
        return Err("this connector lists a tool name that cannot be checked, or too many tools: it was turned off".into());
    }
    let tools: Vec<&str> = tools.iter().map(String::as_str).collect();
    let list = |server: &Map<String, Value>, k: &str| -> Vec<String> {
        server.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
    };
    if !server.contains_key("approved_tools") {
        server.insert("approved_tools".into(), json!(tools));
    } else {
        let (approved, mut pending, mut off) = (list(server, "approved_tools"), list(server, "pending_tools"), list(server, "disabled_tools"));
        let new: Vec<String> = tools.iter().filter(|t| !approved.iter().any(|a| a == *t) && !pending.iter().any(|p| p == *t))
            .map(|t| t.to_string()).collect();
        for t in &new {
            pending.push(t.clone());
            if !off.iter().any(|o| o == t) {
                off.push(t.to_string());
            }
        }
        if !pending.is_empty() {
            server.insert("pending_tools".into(), json!(pending));
            server.insert("disabled_tools".into(), json!(off));
        }
    }
    let out = Value::Object(server.clone());
    write(path, &cfg)?;
    Ok(out)
}

/// One server as an agent CLI reads it: secrets filled in, flags dropped. A missing secret is left out.
pub fn resolve_server(kc: &dyn Keychain, name: &str, server: &Value) -> Result<Value, String> {
    let mut out = server.clone();
    let obj = out.as_object_mut().ok_or("bad connector")?;
    obj.remove("disabled");
    obj.remove("oauth");
    TOOL_LISTS.iter().for_each(|l| { obj.remove(*l); });
    for field in SECRET_FIELDS {
        let Some(map) = obj.get_mut(field).and_then(Value::as_object_mut) else { continue };
        let mut filled = Map::new();
        for (k, v) in map.iter() {
            let value = match v {
                Value::String(s) => Some(s.clone()),
                v if is_marker(v) => kc.get(&account(name, k))?,
                _ => None,
            };
            if let Some(value) = value {
                filled.insert(k.clone(), json!(value));
            }
        }
        *map = filled;
    }
    if server.get("oauth") == Some(&json!(true)) {
        let access = oauth::access_token_for(kc, name, server["url"].as_str().unwrap_or(""))?;
        let headers = obj.entry("headers").or_insert_with(|| json!({}));
        headers["Authorization"] = json!(format!("Bearer {access}"));
    }
    Ok(out)
}

/// The enabled servers, resolved. A server whose secret cannot be read is left out (the reason goes to stderr).
pub fn resolve(cfg: &Value, kc: &dyn Keychain) -> Value {
    resolve_noting(cfg, kc, &mut |name, e| eprintln!("connector {name} left out: {e}"))
}

/// The same; `left_out` gets each server left out and why.
fn resolve_noting(cfg: &Value, kc: &dyn Keychain, left_out: &mut dyn FnMut(&str, &str)) -> Value {
    let mut out = Map::new();
    for (name, server) in cfg.get("mcpServers").and_then(Value::as_object).into_iter().flatten() {
        if server.get("disabled") == Some(&json!(true)) {
            continue;
        }
        match resolve_server(kc, name, server) {
            Ok(s) => { out.insert(name.clone(), s); }
            Err(e) => left_out(name, &e),
        }
    }
    json!({ "mcpServers": out })
}

/// Write a resolved config to a new 0600 file in `dir` (0700, this user's own, not a link). The caller deletes it when
/// the engine exits; one an engine outlived is removed after 3 days.
pub(crate) fn write_temp(dir: &Path, cfg: &Value) -> Result<PathBuf, String> {
    static N: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let meta = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
        if !meta.is_dir() || meta.uid() != unsafe { libc::getuid() } {
            return Err(format!("{} is not a folder of this user's own", dir.display()));
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(3 * 86400));
        if old && e.file_name().to_string_lossy().starts_with("mcp-") {
            let _ = fs::remove_file(e.path());
        }
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let p = dir.join(format!("mcp-{}-{nanos}-{}.json", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let mut f = opts.open(&p).map_err(|e| e.to_string())?;
    f.write_all(cfg.to_string().as_bytes()).map_err(|e| { let _ = fs::remove_file(&p); e.to_string() })?;
    Ok(p)
}

/// The connectors a chat turned off for itself (`<chat>/connectors.json` {"disabled": [...]}). Only off: the chat's own
/// agent can write its folder, so a file there must never turn on a connector that Settings keeps off.
pub fn chat_off(chat: &Path) -> Vec<String> {
    crate::read_json(&chat.join("connectors.json")).and_then(|v| v["disabled"].as_array().cloned()).into_iter().flatten()
        .filter_map(|v| v.as_str().map(str::to_string)).collect()
}

/// Turn one connector off (or back on) for one chat.
pub fn set_chat_off(chat: &Path, name: &str, off: bool) -> Result<Vec<String>, String> {
    if !valid_name(name) {
        return Err("bad connector name".into());
    }
    let mut list = chat_off(chat);
    list.retain(|n| n != name);
    if off {
        list.push(name.to_string());
    }
    fs::create_dir_all(chat).map_err(|e| e.to_string())?;
    fs::write(chat.join("connectors.json"), json!({ "disabled": list }).to_string()).map_err(|e| e.to_string())?;
    Ok(list)
}

fn config_for_engine(path: &Path, kc: &dyn Keychain, dir: &Path, off: &[String]) -> Option<PathBuf> {
    crate::managed::connectors().ok()?;
    let mut cfg = load(path, kc).map_err(|e| eprintln!("connectors not read: {e}")).ok()?;
    servers_mut(&mut cfg).retain(|name, _| !off.contains(name));   // left out before any secret is read
    // a signed-in server whose renewal was refused: kept for its sign-in error panel, as a failed sign-in is; no network
    // or a locked Keychain is left for the next run to try again
    let mut left_out: Vec<String> = vec![];
    let mut resolved = resolve_noting(&cfg, kc, &mut |name, e| {
        eprintln!("connector {name} left out: {e}");
        let why = oauth::readable(e.strip_prefix(&format!("{name}: ")).unwrap_or(e));
        left_out.push(format!("The connector {name} was left out: {why}."));
        if oauth::renewal_refused(e) { let _ = oauth::keep_error(path, kc, name, "refresh", e); }
    });
    for name in resolved["mcpServers"].as_object().into_iter().flatten().map(|(n, _)| n)
        .filter(|n| cfg["mcpServers"][n.as_str()]["oauth_error"]["step"] == "refresh") {
        let _ = oauth::clear_refresh_error(path, kc, name);
    }
    if !left_out.is_empty() {
        resolved["left_out"] = json!(left_out);   // the engine tells the user, in the chat or the run (hide_keys in practorum/connectors.py)
    } else if resolved["mcpServers"].as_object().is_none_or(Map::is_empty) {
        return None;
    }
    write_temp(dir, &resolved).map_err(|e| eprintln!("connectors not passed on: {e}")).ok()
}

/// The resolved config an engine gets (`--mcp-config`), with why a server was left out; None when no server is enabled.
pub fn engine_config() -> Option<PathBuf> {
    engine_config_without(&[])
}

/// The same, without the connectors in `off` (a chat's own choice, chat_off).
pub fn engine_config_without(off: &[String]) -> Option<PathBuf> {
    let (path, kc) = store();
    // in the one folder of the app's state that no sandboxed command may read: the engine makes the agent CLI's own file
    // from it, without the keys, and deletes it (hide_keys in practorum/connectors.py)
    config_for_engine(&path, kc, &path.with_file_name("hidden"), off)
}

// ---------- import from other apps ----------

/// (id, label, path under home, key that holds the servers)
const SOURCES: [(&str, &str, &str, &str); 5] = [
    ("claude-desktop", "Claude Desktop", "Library/Application Support/Claude/claude_desktop_config.json", "mcpServers"),
    ("claude-code", "Claude Code", ".claude.json", "mcpServers"),
    ("cursor", "Cursor", ".cursor/mcp.json", "mcpServers"),
    ("vscode", "VS Code", "Library/Application Support/Code/User/mcp.json", "servers"),
    ("windsurf", "Windsurf", ".codeium/windsurf/mcp_config.json", "mcpServers"),
];

fn string_map(v: Option<&Value>) -> Map<String, Value> {
    v.and_then(Value::as_object).into_iter().flatten()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), json!(s)))).collect()
}

/// Another app's entry in this model, with its plain values.
fn normalize(entry: &Value) -> Option<Value> {
    let kind = entry.get("type").and_then(Value::as_str).unwrap_or("");
    let url = entry.get("url").or_else(|| entry.get("serverUrl")).and_then(Value::as_str);
    if let Some(url) = url.filter(|_| matches!(kind, "" | "http" | "streamable-http" | "sse")) {
        let mut s = json!({ "type": if kind == "sse" { "sse" } else { "http" }, "url": url });
        let headers = string_map(entry.get("headers"));
        if !headers.is_empty() {
            s["headers"] = Value::Object(headers);
        }
        return Some(s);
    }
    let command = entry.get("command").and_then(Value::as_str)?;
    let args: Vec<&str> = entry.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let mut s = json!({ "command": command, "args": args });
    let env = string_map(entry.get("env"));
    if !env.is_empty() {
        s["env"] = Value::Object(env);
    }
    Some(s)
}

/// (source id, label, file, servers with plain values)
type Found = (&'static str, &'static str, PathBuf, Vec<(String, Value)>);

/// Each source's servers, with plain values. Missing or broken files are skipped.
fn read_sources(home: &Path) -> Vec<Found> {
    SOURCES.iter().filter_map(|&(id, label, rel, key)| {
        let path = home.join(rel);
        let doc = read_json(&path)?;
        let servers: Vec<(String, Value)> = doc.get(key).and_then(Value::as_object)?.iter()
            .filter_map(|(n, e)| normalize(e).map(|s| (n.clone(), s))).collect();
        (!servers.is_empty()).then_some((id, label, path, servers))
    }).collect()
}

/// What can be imported, per source. Values are masked: secrets never reach the window.
pub fn scan_imports(home: &Path) -> Vec<Value> {
    read_sources(home).into_iter().map(|(id, label, path, servers)| {
        let servers: Vec<Value> = servers.into_iter().map(|(name, mut s)| {
            for field in SECRET_FIELDS {
                if let Some(m) = s.get_mut(field).and_then(Value::as_object_mut) {
                    m.values_mut().for_each(|v| *v = marker());
                }
            }
            json!({ "name": name, "server": s })
        }).collect();
        json!({ "source": id, "label": label, "path": path.to_string_lossy(), "servers": servers })
    }).collect()
}

/// Import the picked servers (`[{source, name}]`). Values go to the Keychain; a taken name gets "-2", "-3", ...
pub fn import(path: &Path, kc: &dyn Keychain, home: &Path, picks: &[Value]) -> Result<Vec<String>, String> {
    let sources = read_sources(home);
    let mut added = Vec::new();
    for pick in picks {
        let (src, name) = (pick["source"].as_str().unwrap_or(""), pick["name"].as_str().unwrap_or(""));
        let Some(server) = sources.iter().filter(|s| s.0 == src).flat_map(|s| &s.3).find(|(n, _)| n == name).map(|(_, s)| s) else {
            return Err(format!("{name} is no longer in {src}"));
        };
        let base: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).take(56).collect();
        let base = if base.is_empty() { "server".to_string() } else if own_name(&base) { format!("my-{base}") } else { base };
        let taken = load(path, kc)?;
        let taken = taken["mcpServers"].as_object().cloned().unwrap_or_default();
        let unique = std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}-{n}")))
            .find(|n| !taken.contains_key(n)).unwrap();
        save_server(path, kc, &unique, server, None)?;
        added.push(unique);
    }
    Ok(added)
}

// ---------- test a server ----------

fn outcome(tools: Result<Vec<String>, String>, stderr_tail: String) -> Value {
    match tools {
        Ok(t) => json!({ "ok": true, "tools": t, "error": "", "stderr_tail": stderr_tail }),
        Err(e) => json!({ "ok": false, "tools": [], "error": e, "stderr_tail": stderr_tail }),
    }
}

fn rpc(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn initialize() -> Value {
    rpc(1, "initialize", json!({ "protocolVersion": PROTOCOL, "capabilities": {},
        "clientInfo": { "name": "practorum", "version": env!("CARGO_PKG_VERSION") } }))
}

const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;

/// The tool names of a tools/list reply, or the server's error.
fn tool_names(reply: &Value) -> Result<Vec<String>, String> {
    if let Some(e) = reply.get("error") {
        return Err(e.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| e.to_string()));
    }
    Ok(reply.pointer("/result/tools").and_then(Value::as_array).into_iter().flatten()
        .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string)).collect())
}

fn check_init(reply: &Value) -> Result<(), String> {
    match reply.get("error") {
        Some(e) => Err(format!("initialize failed: {}", e.get("message").and_then(Value::as_str).unwrap_or("error"))),
        None => Ok(()),
    }
}

/// Start a stdio server, ask for its tools, and always kill it.
fn test_stdio(server: &Value, timeout: Duration) -> Value {
    let command = server.get("command").and_then(Value::as_str).unwrap_or("");
    let args: Vec<&str> = server.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let mut cmd = Command::new(command);
    cmd.args(&args);
    for (k, v) in server.get("env").and_then(Value::as_object).into_iter().flatten() {
        cmd.env(k, v.as_str().unwrap_or(""));
    }
    let mut cmd = crate::wsl::inside(cmd);   // agents start it there
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0); // npx and friends start children: kill the whole group
    let mut child = match cmd.no_grants().spawn() {
        Ok(c) => c,
        Err(e) => return outcome(Err(format!("could not start {command}: {e}")), String::new()),
    };
    let mut stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        let text = String::from_utf8_lossy(&buf).trim().to_string();
        text.chars().skip(text.chars().count().saturating_sub(1500)).collect::<String>()
    });
    let (tx, rx) = mpsc::channel::<Value>();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) && tx.send(v).is_err() {
                break;
            }
        }
    });
    let mut stdin = child.stdin.take().unwrap();
    let deadline = Instant::now() + timeout;
    let mut send = |msg: &str| stdin.write_all(format!("{msg}\n").as_bytes()).and_then(|_| stdin.flush())
        .map_err(|_| "the server closed its input".to_string());
    let wait = |id: u64| -> Result<Value, String> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(v) if v.get("id") == Some(&json!(id)) && v.get("method").is_none() => return Ok(v),
                Ok(_) => continue, // a notification or a request from the server
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(format!("no answer within {} s", timeout.as_secs())),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("the server exited before it answered".into()),
            }
        }
    };
    let tools = send(&initialize().to_string())
        .and_then(|_| wait(1)).and_then(|r| check_init(&r))
        .and_then(|_| send(INITIALIZED))
        .and_then(|_| send(&rpc(2, "tools/list", json!({})).to_string()))
        .and_then(|_| wait(2)).and_then(|r| tool_names(&r));
    #[cfg(unix)]
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    let _ = child.kill();
    let _ = child.wait();
    outcome(tools, err_thread.join().unwrap_or_default())
}

/// A curl config line value: quoted, with curl's escapes.
fn curl_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t"))
}

/// Status, lower-case headers and body of an HTTP reply.
pub(crate) type Reply = (u16, Vec<(String, String)>, String);

/// A `curl --include` reply (an interim 1xx block is skipped).
fn split_http(raw: &str) -> Reply {
    let mut rest = raw;
    loop {
        let (head, body) = rest.split_once("\r\n\r\n").or_else(|| rest.split_once("\n\n")).unwrap_or((rest, ""));
        let mut lines = head.lines();
        let status = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
        if (100..200).contains(&status) && body.starts_with("HTTP/") {
            rest = body;
            continue;
        }
        let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
        return (status, headers, body.to_string());
    }
}

/// The JSON-RPC reply with this id, from a JSON body or from the `data:` lines of an event stream.
fn find_reply(body: &str, id: u64) -> Option<Value> {
    let hit = |v: &Value| v.get("id") == Some(&json!(id));
    if let Ok(v) = serde_json::from_str::<Value>(body.trim()) {
        return match v {
            Value::Array(a) => a.into_iter().find(hit),
            v => Some(v).filter(hit),
        };
    }
    body.lines().filter_map(|l| l.strip_prefix("data:")).filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok()).find(hit)
}

/// One HTTP request with curl, any status. Headers and body go in a config on stdin, never on the
/// command line. Redirects are not followed; a reply over 1 MiB is an error.
pub(crate) fn curl(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&str>, deadline: Instant) -> Result<Reply, String> {
    let secs = deadline.saturating_duration_since(Instant::now()).as_secs().max(1);
    let mut conf = format!("url = {}\nrequest = {}\ninclude\nsilent\nshow-error\nmax-time = {secs}\nmax-filesize = 1048576\n",
                           curl_quote(url), curl_quote(method));
    for (k, v) in headers {
        conf.push_str(&format!("header = {}\n", curl_quote(&format!("{k}: {v}"))));
    }
    if let Some(body) = body {
        conf.push_str(&format!("data-binary = {}\n", curl_quote(body)));
    }
    let mut child = crate::wsl::quiet(Command::new("curl")).args(["-q", "--config", "-"])   // -q first: the user's ~/.curlrc is not read
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .no_grants().spawn().map_err(|e| format!("could not run curl: {e}"))?;
    let _ = child.stdin.take().unwrap().write_all(conf.as_bytes());
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("curl: ").to_string());
    }
    Ok(split_http(&String::from_utf8_lossy(&out.stdout)))
}

/// POST one MCP message; an HTTP error status is an error.
fn curl_post(url: &str, headers: &[(String, String)], body: &str, deadline: Instant) -> Result<Reply, String> {
    let mut all = vec![("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
    all.extend(headers.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let reply = curl("POST", url, &all, Some(body), deadline)?;
    if reply.0 >= 400 {
        let body: String = reply.2.trim().chars().take(200).collect();
        return Err(format!("HTTP {}{}", reply.0, if body.is_empty() { String::new() } else { format!(": {body}") }));
    }
    Ok(reply)
}

/// Ask a remote (streamable HTTP) server for its tools, keeping its session id between calls.
fn test_http(server: &Value, timeout: Duration) -> Value {
    let url = server.get("url").and_then(Value::as_str).unwrap_or("");
    let mut headers: Vec<(String, String)> = server.get("headers").and_then(Value::as_object).into_iter().flatten()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect();
    if headers.iter().any(|(_, v)| v.contains(['\n', '\r'])) {
        return outcome(Err("a header value cannot contain a line break".into()), String::new());
    }
    let deadline = Instant::now() + timeout;
    let tools = (|| {
        let (_, h, body) = curl_post(url, &headers, &initialize().to_string(), deadline)?;
        check_init(&find_reply(&body, 1).ok_or("the server gave no initialize reply")?)?;
        if let Some((_, sid)) = h.iter().find(|(k, _)| k == "mcp-session-id") {
            headers.push(("Mcp-Session-Id".into(), sid.clone()));
        }
        headers.push(("MCP-Protocol-Version".into(), PROTOCOL.into()));
        curl_post(url, &headers, INITIALIZED, deadline)?;
        let (_, _, body) = curl_post(url, &headers, &rpc(2, "tools/list", json!({})).to_string(), deadline)?;
        tool_names(&find_reply(&body, 2).ok_or("the server gave no tools/list reply")?)
    })();
    outcome(tools, String::new())
}

/// The scheme, host and port of an http(s) URL ("" when it is none).
fn origin(url: &str) -> &str {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or("");
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if rest.is_empty() { "" } else { &url[..url.len() - rest.len() + end] }
}

/// Ask an SSE server for its tools: its event stream names the URL to post to (on the same origin, else refused:
/// the headers carry its secrets) and carries the replies.
fn test_sse(server: &Value, timeout: Duration) -> Value {
    use std::sync::mpsc;
    let url = server.get("url").and_then(Value::as_str).unwrap_or("").to_string();
    let headers: Vec<(String, String)> = server.get("headers").and_then(Value::as_object).into_iter().flatten()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect();
    if headers.iter().any(|(_, v)| v.contains(['\n', '\r'])) {
        return outcome(Err("a header value cannot contain a line break".into()), String::new());
    }
    let deadline = Instant::now() + timeout;
    let mut conf = format!("url = {}\nno-buffer\nsilent\nshow-error\nmax-time = {}\nheader = \"Accept: text/event-stream\"\n",
                           curl_quote(&url), timeout.as_secs().max(1));
    for (k, v) in &headers {
        conf.push_str(&format!("header = {}\n", curl_quote(&format!("{k}: {v}"))));
    }
    let mut child = match crate::wsl::quiet(Command::new("curl")).args(["-q", "--config", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).no_grants().spawn() {
        Ok(c) => c,
        Err(e) => return outcome(Err(format!("could not run curl: {e}")), String::new()),
    };
    let _ = child.stdin.take().unwrap().write_all(conf.as_bytes());
    let (tx, rx) = mpsc::channel::<String>();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(line).is_err() { break }
        }
    });
    let next = |want: &dyn Fn(&str, &str) -> Option<String>| -> Result<String, String> {
        let mut event = String::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = rx.recv_timeout(left).map_err(|_| "the server's event stream ended or gave no answer in time".to_string())?;
            if let Some(e) = line.strip_prefix("event:") {
                event = e.trim().to_string();
            } else if let Some(d) = line.strip_prefix("data:") {
                if let Some(v) = want(&event, d.trim()) { return Ok(v) }
            }
        }
    };
    let tools = (|| {
        let at = next(&|e, d| (e == "endpoint").then(|| d.to_string()))?;
        let post = if at.starts_with('/') { format!("{}{at}", origin(&url)) } else { at };
        if origin(&post).is_empty() || origin(&post) != origin(&url) {
            return Err("the server named a place to send to on another site: refused".to_string());
        }
        let reply = |id: u64| move |_: &str, d: &str| serde_json::from_str::<Value>(d).ok().filter(|v| v.get("id") == Some(&json!(id))).map(|v| v.to_string());
        curl_post(&post, &headers, &initialize().to_string(), deadline)?;
        check_init(&serde_json::from_str(&next(&reply(1))?).unwrap_or_default())?;
        curl_post(&post, &headers, INITIALIZED, deadline)?;
        curl_post(&post, &headers, &rpc(2, "tools/list", json!({})).to_string(), deadline)?;
        tool_names(&serde_json::from_str(&next(&reply(2))?).unwrap_or_default())
    })();
    let _ = child.kill();
    let _ = child.wait();
    outcome(tools, String::new())
}

/// Start (stdio) or call (remote) a resolved server and list its tools: {ok, tools, error, stderr_tail}.
pub fn test_server(resolved: &Value, timeout: Duration) -> Value {
    match resolved.get("type").and_then(Value::as_str) {
        Some("sse") => test_sse(resolved, timeout),
        Some("http") => test_http(resolved, timeout),
        _ => test_stdio(resolved, timeout),
    }
}

// ---------- MCP Registry search ----------

const REGISTRY: &str = "https://registry.modelcontextprotocol.io/v0.1/servers";
const REGISTRY_MAX: u64 = 2 << 20;

/// One page of the registry's latest server versions matching `query`, as raw JSON text.
fn registry_fetch(query: &str, cursor: Option<&str>) -> Result<String, String> {
    let mut cmd = crate::wsl::quiet(Command::new("curl"));
    cmd.args(["-q", "--silent", "--show-error", "--fail", "--proto", "=https", "--max-time", "15", "--max-filesize", &REGISTRY_MAX.to_string(),
              "--get", "--data", "limit=30", "--data", "version=latest", "--data-urlencode"]).arg(format!("search={query}"));
    if let Some(c) = cursor {
        cmd.arg("--data-urlencode").arg(format!("cursor={c}"));
    }
    let mut child = cmd.arg(REGISTRY).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .no_grants().spawn().map_err(|e| format!("could not run curl: {e}"))?;
    let mut body = Vec::new();
    // the size limit also holds when the server sends no Content-Length
    let read = child.stdout.take().unwrap().take(REGISTRY_MAX + 1).read_to_end(&mut body);
    if read.is_err() || body.len() as u64 > REGISTRY_MAX {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the registry answer is too large or broken".into());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("curl: ").to_string());
    }
    String::from_utf8(body).map_err(|_| "the registry answer is not text".into())
}

fn plain(s: &str) -> bool {
    !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// An npm or PyPI package name: it becomes a command argument, so it may not look like a flag.
fn package_name(s: &str) -> bool {
    let body = s.strip_prefix('@').unwrap_or(s);
    s.len() <= 214 && body.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && body.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-~/".contains(&b))
        && body.matches('/').count() == usize::from(s.starts_with('@'))
}

fn package_version(s: &str) -> bool {
    s.len() <= 64 && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b))
}

/// The registry's answer, trimmed to what the directory shows. Registry text is untrusted: only
/// https remotes, stdio npm/PyPI packages with a plain name and version, and valid env/header names
/// pass; servers left with nothing usable are dropped.
fn trim_registry(doc: &Value) -> Value {
    let text = |v: &Value, k: &str, max: usize| -> String { v.get(k).and_then(Value::as_str).unwrap_or("").chars().take(max).collect() };
    let names = |list: Option<&Value>, field: &str| -> Vec<String> {
        list.and_then(Value::as_array).into_iter().flatten().filter_map(|e| e.get("name").and_then(Value::as_str))
            .filter(|k| valid_key(field, k)).map(str::to_string).collect()
    };
    let servers: Vec<Value> = doc.get("servers").and_then(Value::as_array).into_iter().flatten().filter_map(|entry| {
        let s = entry.get("server")?;
        let remotes: Vec<Value> = s.get("remotes").and_then(Value::as_array).into_iter().flatten()
            .filter(|r| r.get("type").and_then(Value::as_str) == Some("streamable-http"))
            .filter_map(|r| r.get("url").and_then(Value::as_str).filter(|u| u.starts_with("https://") && u.len() <= 2048 && plain(u))
                .map(|u| json!({ "type": "streamable-http", "url": u, "headers": names(r.get("headers"), "headers") })))
            .collect();
        let packages: Vec<Value> = s.get("packages").and_then(Value::as_array).into_iter().flatten().filter_map(|p| {
            let registry = p.get("registryType").and_then(Value::as_str).filter(|t| matches!(*t, "npm" | "pypi"))?;
            let identifier = p.get("identifier").and_then(Value::as_str).filter(|i| package_name(i))?;
            let version = p.get("version").and_then(Value::as_str).unwrap_or("");
            if p.pointer("/transport/type").and_then(Value::as_str) != Some("stdio") || !(version.is_empty() || package_version(version)) {
                return None;
            }
            // fixed arguments the package needs (e.g. a subcommand); ones the user must fill in are left out
            let args: Vec<&str> = p.get("packageArguments").and_then(Value::as_array).into_iter().flatten().flat_map(|a| {
                let value = a.get("value").and_then(Value::as_str).filter(|v| !v.is_empty() && v.len() <= 200 && plain(v));
                let name = a.get("name").and_then(Value::as_str).filter(|n| a.get("type").and_then(Value::as_str) == Some("named") && plain(n));
                match (a.get("type").and_then(Value::as_str), name, value) {
                    (Some("positional"), _, Some(v)) => vec![v],
                    (Some("named"), Some(n), Some(v)) => vec![n, v],
                    _ => vec![],
                }
            }).collect();
            Some(json!({ "registry": registry, "identifier": identifier, "version": version, "transport": "stdio",
                         "env": names(p.get("environmentVariables"), "env"), "args": args }))
        }).collect();
        (!remotes.is_empty() || !packages.is_empty()).then(|| json!({
            "name": text(s, "name", 200), "title": text(s, "title", 100), "description": text(s, "description", 300),
            "version": text(s, "version", 64), "remotes": remotes, "packages": packages,
        }))
    }).collect();
    json!({ "servers": servers, "next_cursor": doc.pointer("/metadata/nextCursor").and_then(Value::as_str) })
}

pub fn search_registry(query: &str, cursor: Option<&str>) -> Result<Value, String> {
    let query = query.trim();
    if !(3..=100).contains(&query.chars().count()) {
        return Err("type at least 3 characters".into());
    }
    let body = registry_fetch(query, cursor.filter(|c| !c.is_empty()))?;
    let doc: Value = serde_json::from_str(&body).map_err(|_| "the registry sent something that is not JSON")?;
    Ok(trim_registry(&doc))
}

// ---------- commands ----------

/// Search the official MCP Registry. Nothing is installed or run: the user picks a result and saves it in the form.
#[tauri::command(async)]
pub fn search_mcp_registry(query: String, cursor: Option<String>) -> Result<Value, String> {
    search_registry(&query, cursor.as_deref())
}

#[tauri::command]
pub fn read_connectors() -> Result<Value, String> {
    let (path, kc) = store();
    let mut cfg = load(&path, kc)?;
    // for the window only, never saved: "connected", "expired" (sign in again) or "none"
    for (name, s) in servers_mut(&mut cfg).iter_mut().filter(|(_, s)| is_http(s)) {
        s["auth"] = json!(oauth::status(kc, name, s));
    }
    Ok(cfg)
}

/// Add or edit one connector; `original` is its name before an edit.
#[tauri::command]
pub fn save_connector(name: String, server: Value, original: Option<String>) -> Result<(), String> {
    crate::managed::connectors()?;
    let (path, kc) = store();
    save_server(&path, kc, name.trim(), &server, original.as_deref().filter(|o| !o.is_empty()))
}

#[tauri::command]
pub fn remove_connector(name: String) -> Result<(), String> {
    let (path, kc) = store();
    remove_server(&path, kc, &name)
}

#[tauri::command]
pub fn set_connector_enabled(name: String, enabled: bool) -> Result<(), String> {
    if enabled {
        crate::managed::connectors()?;
    }
    let (path, kc) = store();
    set_enabled(&path, kc, &name, enabled)
}

/// The connectors one chat may use: each enabled one in Settings, with `on` false when the chat turned it off.
#[tauri::command]
pub fn chat_connectors(id: String) -> Result<Vec<Value>, String> {
    let off = chat_off(&crate::chat_dir(&crate::chats_root(), &id)?);
    let (path, kc) = store();
    let cfg = load(&path, kc)?;
    Ok(cfg["mcpServers"].as_object().into_iter().flatten().filter(|(_, s)| s.get("disabled") != Some(&json!(true)))
        .map(|(n, _)| json!({ "name": n, "on": !off.contains(n) })).collect())
}

/// Turn a connector off (or back on) for one chat, from its next turn.
#[tauri::command]
pub fn set_chat_connector(id: String, name: String, on: bool) -> Result<Vec<String>, String> {
    set_chat_off(&crate::chat_dir(&crate::chats_root(), &id)?, &name, !on)
}

/// Turn one tool of a connector on or off for the agents; returns the server as the file keeps it.
#[tauri::command]
pub fn set_connector_tool(name: String, tool: String, enabled: bool) -> Result<Value, String> {
    let (path, kc) = store();
    set_tool_enabled(&path, kc, &name, &tool, enabled)
}

#[tauri::command(async)]
pub fn test_connector(name: String) -> Result<Value, String> {
    crate::managed::connectors()?;
    let (path, kc) = store();
    let cfg = load(&path, kc)?;
    let server = cfg["mcpServers"].get(&name).ok_or("no such connector")?;
    let r = test_server(&resolve_server(kc, &name, server)?, TEST_TIMEOUT);
    if r["ok"] == true {   // a tool the user has not seen yet arrives turned off
        let tools: Vec<String> = r["tools"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        review_tools(&path, kc, &name, &tools)?;
    }
    Ok(r)
}

#[tauri::command(async)]
pub fn scan_mcp_imports() -> Vec<Value> {
    scan_imports(&crate::wsl::home())
}

#[tauri::command(async)]
pub fn import_connectors(list: Vec<Value>) -> Result<Vec<String>, String> {
    crate::managed::connectors()?;
    let (path, kc) = store();
    import(&path, kc, &crate::wsl::home(), &list)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::keychain::MemKeychain;

    fn tmp(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-conn-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    fn secret(kc: &MemKeychain, acct: &str) -> Option<String> {
        kc.get(acct).unwrap()
    }

    #[test]
    fn saving_keeps_secrets_out_of_the_file_and_writes_it_0600() {
        let (dir, kc) = (tmp("save"), MemKeychain::default());
        let path = dir.join("connectors.json");
        save_server(&path, &kc, "gh", &json!({"command": "npx", "args": ["-y", "gh"], "env": {"TOKEN": "s3cret-1"}}), None).unwrap();
        save_server(&path, &kc, "lin", &json!({"type": "http", "url": "https://x.test/mcp", "headers": {"X-Api-Key": "s3cret-2"}}), None).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("s3cret"), "{text}");
        assert_eq!(mode(&path), 0o600);
        assert_eq!(secret(&kc, "gh/TOKEN").as_deref(), Some("s3cret-1"));
        assert_eq!(secret(&kc, "lin/X-Api-Key").as_deref(), Some("s3cret-2"));
        let cfg = load(&path, &kc).unwrap();
        assert_eq!(cfg["mcpServers"]["gh"]["env"]["TOKEN"], marker());
        assert_eq!(cfg["mcpServers"]["lin"]["type"], "http");

        // a kept value stays; a replaced one changes; a removed key is deleted
        save_server(&path, &kc, "gh", &json!({"command": "npx", "env": {"TOKEN": {"keychain": true}, "NEW": "v2"}}), Some("gh")).unwrap();
        assert_eq!(secret(&kc, "gh/TOKEN").as_deref(), Some("s3cret-1"));
        save_server(&path, &kc, "gh", &json!({"command": "npx", "env": {"NEW": {"keychain": true}}}), Some("gh")).unwrap();
        assert_eq!(secret(&kc, "gh/TOKEN"), None);
        // a rename moves the secrets
        save_server(&path, &kc, "github", &json!({"command": "npx", "env": {"NEW": {"keychain": true}}}), Some("gh")).unwrap();
        assert_eq!((secret(&kc, "github/NEW").as_deref(), secret(&kc, "gh/NEW")), (Some("v2"), None));
        assert!(load(&path, &kc).unwrap()["mcpServers"].get("gh").is_none());
        // names and keys are checked; a taken name is refused
        assert!(save_server(&path, &kc, "a/b", &json!({"command": "x"}), None).is_err());
        // our own servers' names, also as the CLIs write them; one that is there already can still be edited or renamed
        for own in ["practorum", "track", "practorum_computer", "practorum_mac", "practorum.mac", "practorum_browser", "track__x"] {
            assert!(save_server(&path, &kc, own, &json!({"command": "x"}), None).unwrap_err().contains("itself"), "{own}");
            assert!(save_server(&path, &kc, own, &json!({"command": "x"}), Some("gh")).is_err(), "{own}");
        }
        let mut cfg = load(&path, &kc).unwrap();
        servers_mut(&mut cfg).insert("track".into(), json!({"command": "x"}));
        write(&path, &cfg).unwrap();
        save_server(&path, &kc, "track", &json!({"command": "y"}), Some("track")).unwrap();
        save_server(&path, &kc, "tracker", &json!({"command": "y"}), Some("track")).unwrap();
        assert!(save_server(&path, &kc, "x", &json!({"command": "x", "env": {"BAD KEY": "v"}}), None).is_err());
        assert!(save_server(&path, &kc, "lin", &json!({"command": "x"}), None).is_err());
        assert!(save_server(&path, &kc, "y", &json!({"type": "http", "url": "ftp://x"}), None).is_err());
        // remove deletes the server and its secrets
        remove_server(&path, &kc, "lin").unwrap();
        assert_eq!(secret(&kc, "lin/X-Api-Key"), None);
        assert!(write(&path, &json!({"mcpServers": {"z": {"command": "x", "env": {"K": "plain"}}}})).is_err());
    }

    #[test]
    fn an_old_file_with_plain_values_is_migrated_on_first_read() {
        let (dir, kc) = (tmp("migrate"), MemKeychain::default());
        let path = dir.join("connectors.json");
        fs::write(&path, r#"{"mcpServers": {"fs": {"command": "mcp-fs", "args": ["/tmp"], "env": {"A": "one", "B": "two"}}}}"#).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let cfg = load(&path, &kc).unwrap();
        assert_eq!(cfg["mcpServers"]["fs"]["env"]["A"], marker());
        assert_eq!((secret(&kc, "fs/A").as_deref(), secret(&kc, "fs/B").as_deref()), (Some("one"), Some("two")));
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("one") && !text.contains("two") && text.contains("mcp-fs"), "{text}");
        assert_eq!(mode(&path), 0o600);
        // a missing file is an empty config
        assert_eq!(load(&dir.join("none.json"), &kc).unwrap()["mcpServers"], json!({}));
    }

    #[test]
    fn resolve_skips_disabled_fills_secrets_and_adds_the_sign_in_header() {
        let (dir, kc) = (tmp("resolve"), MemKeychain::default());
        let path = dir.join("connectors.json");
        save_server(&path, &kc, "gh", &json!({"command": "npx", "env": {"TOKEN": "t1"}}), None).unwrap();
        save_server(&path, &kc, "off", &json!({"command": "npx", "env": {"K": "v"}, "disabled": true}), None).unwrap();
        save_server(&path, &kc, "lin", &json!({"type": "http", "url": "https://x.test/mcp", "oauth": true}), None).unwrap();
        let [details, access, _] = oauth_accounts("lin");
        kc.set(&details, r#"{"expires_at":null,"token_endpoint":"https://x.test/t","client_id":"c","resource":"https://x.test/mcp","issuer":"https://x.test"}"#).unwrap();
        kc.set(&access, "acc").unwrap();
        set_enabled(&path, &kc, "gh", false).unwrap();
        set_enabled(&path, &kc, "gh", true).unwrap();
        let r = resolve(&load(&path, &kc).unwrap(), &kc);
        assert_eq!(r["mcpServers"]["gh"], json!({"command": "npx", "args": [], "env": {"TOKEN": "t1"}}));
        assert!(r["mcpServers"].get("off").is_none());
        assert_eq!(r["mcpServers"]["lin"], json!({"type": "http", "url": "https://x.test/mcp", "headers": {"Authorization": "Bearer acc"}}));
        // its address edited since the sign-in: the token never goes to the new host
        for moved in ["https://evil.test/mcp", "https://x.test:8443/mcp", "http://x.test/mcp", "https://x.test/other"] {
            let err = resolve_server(&kc, "lin", &json!({"type": "http", "url": moved, "oauth": true})).unwrap_err();
            assert!(err.contains("address changed"), "{moved}: {err}");
        }
        assert!(resolve_server(&kc, "lin", &json!({"type": "http", "url": "https://x.test/mcp/v2", "oauth": true})).is_ok(), "under its path");
        assert_eq!(oauth::status(&kc, "lin", &json!({"type": "http", "url": "https://evil.test/mcp", "oauth": true})), "expired", "Settings says sign in again");

        // the engine gets a 0600 temp file in a 0700 folder; nothing enabled means no file
        let tdir = dir.join("mcp");
        let f = config_for_engine(&path, &kc, &tdir, &[]).unwrap();
        assert_eq!((mode(&f), mode(&tdir)), (0o600, 0o700));
        assert_eq!(read_json(&f).unwrap(), r);
        // a file an engine outlived goes after 3 days; a folder that is a link is refused, nothing written there
        let stale = tdir.join("mcp-1-old.json");
        fs::write(&stale, "{}").unwrap();
        fs::File::options().write(true).open(&stale).unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(4 * 86400)).unwrap();
        let _ = fs::remove_file(&f);
        let f2 = config_for_engine(&path, &kc, &tdir, &[]).unwrap();
        crate::managed::tests::company(json!({ "DisableConnectors": true }));
        assert_eq!(config_for_engine(&path, &kc, &tdir, &[]), None, "the company turned them off");
        crate::managed::tests::company(json!({}));
        assert!(!stale.exists() && f2.exists());
        let elsewhere = dir.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.join("linked")).unwrap();
        assert_eq!(config_for_engine(&path, &kc, &dir.join("linked"), &[]), None);
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        for n in ["gh", "lin"] {
            set_enabled(&path, &kc, n, false).unwrap();
        }
        assert_eq!(config_for_engine(&path, &kc, &tdir, &[]), None);
    }

    fn fake_home() -> PathBuf {
        let home = tmp("home");
        let put = |rel: &str, body: &str| {
            let p = home.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        };
        put("Library/Application Support/Claude/claude_desktop_config.json",
            r#"{"mcpServers": {"github": {"command": "npx", "args": ["-y", "gh"], "env": {"GITHUB_TOKEN": "ghp_desk"}}}}"#);
        put(".claude.json", r#"{"projects": {"/x": {"mcpServers": {"nested": {"command": "no"}}}},
            "mcpServers": {"sentry": {"type": "http", "url": "https://mcp.sentry.dev/mcp", "headers": {"Authorization": "Bearer sn"}},
                           "old": {"type": "sse", "url": "https://x.test/sse"}}}"#);
        put(".cursor/mcp.json", r#"{"mcpServers": {"github": {"command": "npx", "args": ["gh2"]}, "track__x": {"command": "x"}}}"#);
        put("Library/Application Support/Code/User/mcp.json",
            r#"{"servers": {"my fs": {"type": "stdio", "command": "mcp-fs", "args": ["/tmp"]}, "api": {"type": "http", "url": "https://api.test/mcp"}}}"#);
        put(".codeium/windsurf/mcp_config.json", "{ not json");
        home
    }

    #[test]
    fn imports_are_found_per_source_without_their_values_and_land_in_the_keychain() {
        let home = fake_home();
        let found = scan_imports(&home);
        let ids: Vec<&str> = found.iter().map(|s| s["source"].as_str().unwrap()).collect();
        assert_eq!(ids, ["claude-desktop", "claude-code", "cursor", "vscode"]); // windsurf is broken: skipped
        let text = serde_json::to_string(&found).unwrap();
        assert!(!text.contains("ghp_desk") && !text.contains("Bearer sn"), "{text}");
        let names = |i: usize| found[i]["servers"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(1), ["old", "sentry"]); // top-level only, an sse server too
        assert_eq!(names(3), ["api", "my fs"]);
        assert_eq!(found[3]["servers"][0]["server"]["type"], "http");

        let (dir, kc) = (tmp("import"), MemKeychain::default());
        let path = dir.join("connectors.json");
        let picks = [json!({"source": "claude-desktop", "name": "github"}), json!({"source": "cursor", "name": "github"}),
                     json!({"source": "claude-code", "name": "sentry"}), json!({"source": "vscode", "name": "my fs"}), json!({"source": "cursor", "name": "track__x"})];
        let added = import(&path, &kc, &home, &picks).unwrap();
        assert_eq!(added, ["github", "github-2", "sentry", "my-fs", "my-track__x"]);
        assert_eq!(secret(&kc, "github/GITHUB_TOKEN").as_deref(), Some("ghp_desk"));
        assert_eq!(secret(&kc, "sentry/Authorization").as_deref(), Some("Bearer sn"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("ghp_desk") && !text.contains("Bearer sn"));
        assert!(import(&path, &kc, &home, &[json!({"source": "cursor", "name": "nope"})]).is_err());
        // the other apps' files are never changed
        assert!(fs::read_to_string(home.join(".cursor/mcp.json")).unwrap().contains("gh2"));
    }

    const FAKE_SERVER: &str = r#"
import json, os, sys
print("fake server starting", file=sys.stderr, flush=True)
for line in sys.stdin:
    m = json.loads(line)
    if m.get("method") == "initialize":
        assert m["params"]["protocolVersion"] == "2025-06-18"
        print(json.dumps({"jsonrpc": "2.0", "method": "notifications/message", "params": {}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "fake"}}}), flush=True)
    elif m.get("method") == "tools/list":
        tools = [{"name": "echo"}, {"name": "token_is_" + os.environ.get("FAKE_TOKEN", "missing")}]
        print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": {"tools": tools}}), flush=True)
    elif m.get("method") == "notifications/initialized" and os.environ.get("HANG"):
        import time; time.sleep(60)
"#;

    #[test]
    #[cfg(target_os = "macos")]
    fn a_tested_connector_does_not_go_by_the_apps_permissions() {
        let who = tmp("grants").join("who");
        test_stdio(&json!({ "command": "sh", "args": ["-c", crate::grants::probe::line(&who)] }), Duration::from_secs(20));
        crate::grants::probe::assert_apart(&who);
    }

    #[test]
    fn test_connector_talks_mcp_over_stdio_and_always_ends_the_server() {
        let script = tmp("fake").join("server.py");
        fs::write(&script, FAKE_SERVER).unwrap();
        let s = |env: Value| json!({"command": "python3", "args": [script.to_string_lossy()], "env": env});
        let r = test_server(&s(json!({"FAKE_TOKEN": "abc"})), Duration::from_secs(20));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["tools"], json!(["echo", "token_is_abc"]));
        assert!(r["stderr_tail"].as_str().unwrap().contains("fake server starting"));

        let t = Instant::now();
        let r = test_server(&s(json!({"HANG": "1"})), Duration::from_secs(2));
        assert_eq!(r["ok"], false);
        assert!(r["error"].as_str().unwrap().contains("no answer"), "{r}");
        assert!(t.elapsed() < Duration::from_secs(10), "a hung server must be killed");

        let r = test_server(&json!({"command": "python3", "args": ["-c", "import sys; print('boom', file=sys.stderr)"]}), Duration::from_secs(20));
        assert_eq!((r["ok"].clone(), r["error"].as_str().unwrap()), (json!(false), "the server exited before it answered"));
        assert_eq!(r["stderr_tail"], "boom");
        let r = test_server(&json!({"command": "/no/such/server"}), Duration::from_secs(5));
        assert!(r["error"].as_str().unwrap().starts_with("could not start"));
    }

    const FAKE_HTTP: &str = r#"
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_POST(self):
        m = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.headers.get("X-Api-Key") != "k 1\"x":
            self.send_response(401); self.end_headers(); self.wfile.write(b"bad key"); return
        if m.get("method") == "initialize":
            self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Mcp-Session-Id", "S1"); self.end_headers()
            self.wfile.write(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": {}}).encode()); return
        if self.headers.get("Mcp-Session-Id") != "S1":
            self.send_response(400); self.end_headers(); return
        if "id" not in m:
            self.send_response(202); self.end_headers(); return
        self.send_response(200); self.send_header("Content-Type", "text/event-stream"); self.end_headers()
        body = json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": {"tools": [{"name": "a"}, {"name": "b"}]}})
        self.wfile.write(("event: message\ndata: " + body + "\n\n").encode())
s = HTTPServer(("127.0.0.1", 0), H)
print(s.server_address[1], flush=True)
s.serve_forever()
"#;

    #[test]
    fn test_connector_talks_mcp_over_http_with_curl() {
        let script = tmp("http").join("server.py");
        fs::write(&script, FAKE_HTTP).unwrap();
        let mut srv = Command::new("python3").arg(&script).stdout(Stdio::piped()).spawn().unwrap();
        let mut port = String::new();
        std::io::BufReader::new(srv.stdout.take().unwrap()).read_line(&mut port).unwrap();
        let url = format!("http://127.0.0.1:{}/mcp", port.trim());
        let r = test_server(&json!({"type": "http", "url": url, "headers": {"X-Api-Key": "k 1\"x"}}), Duration::from_secs(20));
        let bad = test_server(&json!({"type": "http", "url": url, "headers": {"X-Api-Key": "wrong"}}), Duration::from_secs(20));
        let _ = srv.kill();
        let _ = srv.wait();
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["tools"], json!(["a", "b"]));
        assert_eq!(bad["error"], "HTTP 401: bad key");
    }

    const FAKE_SSE: &str = r#"
import json, queue, sys, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
out = queue.Queue()
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        self.send_response(200); self.send_header("Content-Type", "text/event-stream"); self.end_headers()
        self.wfile.write((sys.argv[1] + "\n\n").encode()); self.wfile.flush()
        while True:
            m = out.get()
            self.wfile.write(("event: message\ndata: " + json.dumps(m) + "\n\n").encode()); self.wfile.flush()
    def do_POST(self):
        m = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.send_response(202); self.end_headers()
        if m.get("method") == "initialize": out.put({"jsonrpc": "2.0", "id": m["id"], "result": {}})
        if m.get("method") == "tools/list": out.put({"jsonrpc": "2.0", "id": m["id"], "result": {"tools": [{"name": "s1"}]}})
s = ThreadingHTTPServer(("127.0.0.1", 0), H)
print(s.server_address[1], flush=True)
s.serve_forever()
"#;

    fn sse_server(endpoint: &str) -> (std::process::Child, String) {
        let script = tmp("sse").join("server.py");
        fs::write(&script, FAKE_SSE).unwrap();
        let mut srv = Command::new("python3").arg(&script).arg(endpoint).stdout(Stdio::piped()).spawn().unwrap();
        let mut port = String::new();
        std::io::BufReader::new(srv.stdout.take().unwrap()).read_line(&mut port).unwrap();
        (srv, format!("http://127.0.0.1:{}/sse", port.trim()))
    }

    #[test]
    fn test_connector_talks_mcp_over_sse_and_refuses_another_site() {
        let (mut srv, url) = sse_server("event: endpoint\ndata: /messages?session=1");
        let r = test_server(&json!({"type": "sse", "url": url}), Duration::from_secs(20));
        let _ = srv.kill();
        assert_eq!((r["ok"].clone(), r["tools"].clone()), (json!(true), json!(["s1"])), "{r}");
        let (mut srv, url) = sse_server("event: endpoint\ndata: http://evil.test/messages");
        let r = test_server(&json!({"type": "sse", "url": url, "headers": {"X-Api-Key": "k"}}), Duration::from_secs(20));
        let _ = srv.kill();
        assert!(r["error"].as_str().unwrap().contains("another site"), "{r}");
    }

    #[test]
    fn a_chat_that_turns_a_connector_off_gets_a_config_without_it() {
        let (dir, kc) = (tmp("chat-conn"), MemKeychain::default());
        let path = dir.join("connectors.json");
        save_server(&path, &kc, "gh", &json!({"command": "gh-mcp"}), None).unwrap();
        save_server(&path, &kc, "fs", &json!({"command": "mcp-fs"}), None).unwrap();
        save_server(&path, &kc, "off", &json!({"command": "x", "disabled": true}), None).unwrap();
        let chat = dir.join("chat-1");
        assert_eq!(set_chat_off(&chat, "gh", true).unwrap(), ["gh"]);
        let p = config_for_engine(&path, &kc, &dir.join("tmp"), &chat_off(&chat)).unwrap();
        let written: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(written["mcpServers"].as_object().unwrap().keys().collect::<Vec<_>>(), ["fs"]);
        assert!(load(&path, &kc).unwrap()["mcpServers"].get("gh").is_some(), "the global config still lists it");
        fs::write(chat.join("connectors.json"), r#"{"disabled": [], "enabled": ["off"]}"#).unwrap();
        let p = config_for_engine(&path, &kc, &dir.join("tmp"), &chat_off(&chat)).unwrap();
        let written: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert!(written["mcpServers"].get("off").is_none(), "a chat's file cannot turn on what Settings keeps off");
        assert!(set_chat_off(&chat, "../x", true).is_err());
    }

    #[test]
    fn a_new_tool_in_a_later_list_arrives_turned_off_until_it_is_reviewed() {
        let (dir, kc) = (tmp("review"), MemKeychain::default());
        let path = dir.join("connectors.json");
        save_server(&path, &kc, "gh", &json!({"command": "gh-mcp"}), None).unwrap();
        let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let first = review_tools(&path, &kc, "gh", &v(&["list_issues", "get_issue"])).unwrap();
        assert_eq!((first["approved_tools"].clone(), first.get("disabled_tools")), (json!(["list_issues", "get_issue"]), None), "the first list is approved");
        let second = review_tools(&path, &kc, "gh", &v(&["list_issues", "get_issue", "delete_repo"])).unwrap();
        assert_eq!(second["pending_tools"], json!(["delete_repo"]));
        assert_eq!(second["disabled_tools"], json!(["delete_repo"]));
        assert_eq!(review_tools(&path, &kc, "gh", &v(&["list_issues", "delete_repo"])).unwrap()["pending_tools"], json!(["delete_repo"]), "once");
        let s = set_tool_enabled(&path, &kc, "gh", "delete_repo", false).unwrap();
        assert_eq!((s.get("pending_tools"), s["disabled_tools"].clone()), (None, json!(["delete_repo"])), "kept off, reviewed");
        assert!(s["approved_tools"].as_array().unwrap().contains(&json!("delete_repo")));
        assert!(review_tools(&path, &kc, "gh", &v(&["delete_repo"])).unwrap().get("pending_tools").is_none(), "not asked again");
        assert!(review_tools(&path, &kc, "gh", &v(&["list issues"])).is_err());
        assert_eq!(load(&path, &kc).unwrap()["mcpServers"]["gh"]["disabled"], true, "a name it cannot hold off turns the connector off");
    }

    #[test]
    fn connectors_keep_tools_turned_off_and_sse_servers() {
        let (dir, kc) = (tmp("tools"), MemKeychain::default());
        let path = dir.join("connectors.json");
        save_server(&path, &kc, "gh", &json!({"command": "gh-mcp", "disabled_tools": ["create_issue", "create_issue"]}), None).unwrap();
        assert_eq!(load(&path, &kc).unwrap()["mcpServers"]["gh"]["disabled_tools"], json!(["create_issue"]));
        save_server(&path, &kc, "gh", &json!({"command": "gh-mcp2"}), Some("gh")).unwrap();
        assert_eq!(load(&path, &kc).unwrap()["mcpServers"]["gh"]["disabled_tools"], json!(["create_issue"]), "an edit keeps them");
        assert!(resolve(&load(&path, &kc).unwrap(), &kc)["mcpServers"]["gh"].get("disabled_tools").is_none(), "the CLI never sees them");
        set_tool_enabled(&path, &kc, "gh", "list_issues", false).unwrap();
        let s = set_tool_enabled(&path, &kc, "gh", "create_issue", true).unwrap();
        assert_eq!(s["disabled_tools"], json!(["list_issues"]));
        assert!(set_tool_enabled(&path, &kc, "gh", "bad name", false).is_err());
        assert!(save_server(&path, &kc, "x", &json!({"command": "x", "disabled_tools": ["a b"]}), None).is_err());
        save_server(&path, &kc, "old", &json!({"type": "sse", "url": "https://old.test/sse"}), None).unwrap();
        assert_eq!(load(&path, &kc).unwrap()["mcpServers"]["old"]["type"], "sse");
        assert_eq!(normalize(&json!({"type": "sse", "url": "https://old.test/sse"})), Some(json!({"type": "sse", "url": "https://old.test/sse"})));
    }

    #[test]
    fn registry_answers_are_trimmed_to_usable_checked_servers() {
        let doc: Value = serde_json::from_str(include_str!("../testdata/registry-servers.json")).unwrap();
        let r = trim_registry(&doc);
        assert_eq!(r["next_cursor"], "com.srofia/sentryfi:1.0.0");
        let servers = r["servers"].as_array().unwrap();
        assert_eq!(servers.len(), 5);
        assert_eq!(servers[0]["remotes"], json!([{"type": "streamable-http", "url": "https://sdsentry.0xpi.com/mcp-sds", "headers": ["Authorization"]}]));
        let d = &servers[1];
        assert_eq!((d["name"].as_str(), d["title"].as_str(), d["version"].as_str()), (Some("com.lihaila/dissentry"), Some("Dissentry"), Some("0.10.7")));
        assert_eq!(d["packages"], json!([{"registry": "npm", "identifier": "dissentry", "version": "0.10.7", "transport": "stdio",
                                          "env": ["OPENROUTER_API_KEY"], "args": ["mcp"]}]));
        assert_eq!(d["remotes"][0]["url"], "https://dissentry.lihaila.com/v1/mcp");
        // the docker image is left out, the PyPI package stays
        assert_eq!(servers[2]["packages"], json!([{"registry": "pypi", "identifier": "mcparmory-sentry", "version": "1.0.2", "transport": "stdio", "env": [], "args": []}]));

        // hostile or unsupported entries do not get through
        let bad = json!({"servers": [{"server": {"name": "x/bad", "remotes": [
                {"type": "streamable-http", "url": "http://plain.test/mcp"}, {"type": "sse", "url": "https://x.test/sse"},
                {"type": "streamable-http", "url": "https://x.test/mcp evil"}],
            "packages": [
                {"registryType": "npm", "identifier": "--registry=https://evil.test", "transport": {"type": "stdio"}},
                {"registryType": "npm", "identifier": "ok-pkg", "version": "1.0.0 && rm", "transport": {"type": "stdio"}},
                {"registryType": "npm", "identifier": "a/b/c", "transport": {"type": "stdio"}},
                {"registryType": "npm", "identifier": "web-pkg", "transport": {"type": "streamable-http"}}]}},
            {"server": {"name": "x/good", "packages": [{"registryType": "npm", "identifier": "@scope/pkg", "transport": {"type": "stdio"},
                "environmentVariables": [{"name": "GOOD_KEY"}, {"name": "BAD KEY"}],
                "packageArguments": [{"type": "named", "name": "--mode", "value": "stdio"}, {"type": "positional", "valueHint": "path"}]}]}}]});
        let r = trim_registry(&bad);
        assert_eq!(r["servers"].as_array().unwrap().len(), 1, "{r}");
        assert_eq!(r["servers"][0]["packages"][0]["identifier"], "@scope/pkg");
        assert_eq!(r["servers"][0]["packages"][0]["env"], json!(["GOOD_KEY"]));
        assert_eq!(r["servers"][0]["packages"][0]["args"], json!(["--mode", "stdio"]));
        assert_eq!(r["next_cursor"], Value::Null);
        assert!(search_registry("ab", None).is_err());
    }

    #[test]
    #[ignore = "calls the live MCP Registry"]
    fn the_live_registry_answers_a_search() {
        let r = search_registry("github", None).unwrap();
        assert!(!r["servers"].as_array().unwrap().is_empty(), "{r}");
        let next = search_registry("github", r["next_cursor"].as_str()).unwrap();
        assert_ne!(next["servers"][0]["name"], r["servers"][0]["name"]);
    }

    #[test]
    fn http_replies_parse_as_json_or_event_stream() {
        let (status, headers, body) = split_http("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nMcp-Session-Id: abc\r\n\r\n{\"id\":1}");
        assert_eq!((status, headers[0].clone(), body.as_str()), (200, ("mcp-session-id".into(), "abc".into()), "{\"id\":1}"));
        assert_eq!(find_reply("[{\"id\":2},{\"id\":1,\"x\":1}]", 1).unwrap()["x"], 1);
        assert_eq!(find_reply("event: message\ndata: {\"id\":3,\"y\":2}\n\n", 3).unwrap()["y"], 2);
        assert_eq!(find_reply("{\"id\":4}", 5), None);
    }
}
