// Settings → Secrets: every secret the app keeps in the Keychain, by name and where it is used.
//
// The list is built from the files that point at Keychain items (connectors.json, providers.json) and from the
// fixed issue-link accounts; it never holds a value. An id names one secret:
//   "connector:<server>:<KEY>"   an env or header value of a connector (service practorum.connectors)
//   "signin:<server>"            a connector's sign-in (its three items; delete only, connect again to replace)
//   "provider:<id>"              a model source's API key (service practorum.providers)
//   "intake:<account>"           an issue-link key (service practorum.intake)
//   "voice:<service>"            the key of a live voice service (service practorum.voice)
// Replace writes a new value; delete removes the item and the file's pointer to it, through the same code the
// Connectors, Model sources and Issue links pages use.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::connectors::{self, oauth};
use crate::keychain::{account, provider_account, Keychain};
use crate::{intake, providers, voice};

struct Stores<'a> {
    connectors: (PathBuf, &'a dyn Keychain),
    providers: (PathBuf, &'a dyn Keychain),
    intake: &'a dyn Keychain,
    voice: &'a dyn Keychain,
}

fn stores() -> Stores<'static> {
    Stores { connectors: connectors::store(), providers: providers::store(), intake: intake::kc(), voice: voice::kc() }
}

const SECRET_FIELDS: [&str; 2] = ["env", "headers"];

fn is_marker(v: &Value) -> bool {
    v.get("keychain") == Some(&json!(true))
}

fn row(id: String, name: &str, kind: &str, used: String, replace: bool) -> Value {
    json!({ "id": id, "name": name, "kind": kind, "used": used, "replace": replace })
}

fn list_in(st: &Stores) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let (cpath, ckc) = (&st.connectors.0, st.connectors.1);
    let cfg = connectors::load(cpath, ckc)?;
    for (server, s) in cfg["mcpServers"].as_object().into_iter().flatten() {
        for field in SECRET_FIELDS {
            for (k, v) in s.get(field).and_then(Value::as_object).into_iter().flatten() {
                if is_marker(v) {
                    let what = if field == "env" { "variable" } else { "header" };
                    out.push(row(format!("connector:{server}:{k}"), k, "connector", format!("Connector {server} ({what})"), true));
                }
            }
        }
        if oauth::status(ckc, server, s) != "none" {
            out.push(row(format!("signin:{server}"), "Sign-in", "sign-in", format!("Connector {server}"), false));
        }
    }
    for p in providers::load(&st.providers.0) {
        if p.get("key").is_some_and(is_marker) {
            let id = p["id"].as_str().unwrap_or("");
            let name = p["name"].as_str().unwrap_or(id);
            out.push(row(format!("provider:{id}"), "API key", "model source", format!("Model source {name}"), true));
        }
    }
    for a in intake::SECRETS {
        if st.intake.get(a).ok().flatten().is_some_and(|v| !v.is_empty()) {
            let used = match a.split('/').next() { Some("linear") => "Linear", Some("jira") => "Jira", _ => "Slack" };
            out.push(row(format!("intake:{a}"), a.split('/').nth(1).unwrap_or(a), "issue link", format!("Issue links ({used})"), true));
        }
    }
    for s in voice::Service::ALL {
        let unread = match voice::saved_key(st.voice, s) { Ok(None) => continue, Ok(Some(_)) => "", Err(_) => ": cannot be read now" };
        out.push(row(format!("voice:{}", s.id()), "API key", "voice", format!("Voice ({}){unread}", s.name()), true));
    }
    Ok(out)
}

/// The voice service of a secret id; its key must be saved.
fn voice_of(st: &Stores, id: &str) -> Result<voice::Service, String> {
    let s = voice::Service::ALL.into_iter().find(|s| s.id() == id).ok_or("no such secret")?;
    voice::saved_key(st.voice, s)?.map(|_| s).ok_or_else(|| "no such secret".into())
}

/// The server and key of a connector secret id, checked against the file (the key must point at the Keychain).
fn connector_key(st: &Stores, rest: &str) -> Result<(String, String, Value), String> {
    let (server, key) = rest.rsplit_once(':').ok_or("bad secret id")?;
    let cfg = connectors::load(&st.connectors.0, st.connectors.1)?;
    let s = cfg["mcpServers"].get(server).cloned().ok_or("no such connector")?;
    let found = SECRET_FIELDS.iter().any(|f| s.get(*f).and_then(|m| m.get(key)).is_some_and(is_marker));
    if !found {
        return Err("no such secret".into());
    }
    Ok((server.to_string(), key.to_string(), s))
}

fn provider_of(st: &Stores, id: &str) -> Result<Value, String> {
    providers::load(&st.providers.0).into_iter().find(|p| p["id"] == id && p.get("key").is_some_and(is_marker)).ok_or_else(|| "no such secret".into())
}

fn replace_in(st: &Stores, id: &str, value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("give the new value, or delete the secret".into());
    }
    match id.split_once(':').ok_or("bad secret id")? {
        ("connector", rest) => {
            let (server, key, _) = connector_key(st, rest)?;
            st.connectors.1.set(&account(&server, &key), value)
        }
        ("provider", pid) => {
            provider_of(st, pid)?;
            st.providers.1.set(&provider_account(pid), value)
        }
        ("intake", a) if intake::SECRETS.contains(&a) => intake::set_in(st.intake, a, value).map(|_| ()),
        ("voice", s) => voice::save_key(st.voice, voice_of(st, s)?, value),
        ("signin", _) => Err("a sign-in cannot be typed in: use Connect on the Connectors page".into()),
        _ => Err("bad secret id".into()),
    }
}

fn delete_in(st: &Stores, id: &str) -> Result<(), String> {
    let (cpath, ckc) = (&st.connectors.0, st.connectors.1);
    match id.split_once(':').ok_or("bad secret id")? {
        ("connector", rest) => {
            let (server, key, mut s) = connector_key(st, rest)?;
            for f in SECRET_FIELDS {
                if let Some(m) = s.get_mut(f).and_then(Value::as_object_mut) {
                    m.remove(&key);
                }
            }
            // save_server deletes the Keychain item of a key that is gone, after the file is written
            connectors::save_server(cpath, ckc, &server, &s, Some(&server))
        }
        ("signin", server) => oauth::disconnect(cpath, ckc, server),
        ("provider", pid) => {
            let p = provider_of(st, pid)?;
            providers::save(&st.providers.0, st.providers.1, &p, Some(""), Some(pid), |_| false).map(|_| ())   // the same source: no new helper
        }
        ("intake", a) if intake::SECRETS.contains(&a) => intake::set_in(st.intake, a, "").map(|_| ()),
        ("voice", s) => voice::delete_key(st.voice, voice_of(st, s)?),
        _ => Err("bad secret id".into()),
    }
}

/// Every saved secret: [{id, name, kind, used, replace}]. Never a value.
#[tauri::command(async)]
pub fn list_secrets() -> Result<Vec<Value>, String> {
    list_in(&stores())
}

#[tauri::command(async)]
pub fn replace_secret(id: String, value: String) -> Result<Vec<Value>, String> {
    let st = stores();
    replace_in(&st, &id, &value)?;
    list_in(&st)
}

#[tauri::command(async)]
pub fn delete_secret(id: String) -> Result<Vec<Value>, String> {
    let st = stores();
    delete_in(&st, &id)?;
    list_in(&st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::{oauth_accounts, MemKeychain};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("practorum-secrets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_list_names_every_secret_and_never_holds_a_value() {
        let d = tmp("list");
        let (ck, pk, ik, vk) = (MemKeychain::default(), MemKeychain::default(), MemKeychain::default(), MemKeychain::default());
        let st = Stores { connectors: (d.join("connectors.json"), &ck), providers: (d.join("providers.json"), &pk), intake: &ik, voice: &vk };
        connectors::save_server(&st.connectors.0, &ck, "github", &json!({ "command": "npx", "env": { "GITHUB_TOKEN": "ghp_SECRETVALUE1", "PLAIN": "pv-SECRET2" } }), None).unwrap();
        connectors::save_server(&st.connectors.0, &ck, "linear", &json!({ "type": "http", "url": "https://mcp.example/mcp", "oauth": true }), None).unwrap();
        ck.set(&oauth_accounts("linear")[0], r#"{"expires_at": null}"#).unwrap();
        ck.set(&oauth_accounts("linear")[1], "access-SECRET3").unwrap();
        providers::save(&st.providers.0, &pk, &json!({ "id": "router", "name": "Router", "kind": "openrouter", "base_url": "https://r.example/v1", "models": ["m"] }),
                        Some("sk-SECRET4"), None, |_| true).unwrap();
        intake::set_in(&ik, "slack/token", "xoxb-SECRET5").unwrap();
        voice::save_key(&vk, voice::Service::OpenAi, "voice-SECRET6").unwrap();

        let list = list_in(&st).unwrap();
        let text = serde_json::to_string(&list).unwrap();
        for v in ["SECRETVALUE1", "SECRET2", "SECRET3", "SECRET4", "SECRET5", "SECRET6"] {
            assert!(!text.contains(v), "a value reached the list: {text}");
        }
        let ids: Vec<&str> = list.iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["connector:github:GITHUB_TOKEN", "connector:github:PLAIN", "signin:linear", "provider:router", "intake:slack/token", "voice:openai"]);
        assert_eq!(list[2]["replace"], false, "a sign-in is replaced by connecting again");
        assert_eq!(list[3]["used"], "Model source Router");
        assert_eq!(list[5]["used"], "Voice (OpenAI)");

        // replace writes the new value where the engine reads it; the list still shows no value
        let after = { replace_in(&st, "connector:github:GITHUB_TOKEN", " ghp_NEW ").unwrap(); serde_json::to_string(&list_in(&st).unwrap()).unwrap() };
        assert_eq!(ck.get(&account("github", "GITHUB_TOKEN")).unwrap().as_deref(), Some("ghp_NEW"));
        assert!(!after.contains("ghp_NEW"));
        replace_in(&st, "provider:router", "sk-NEW").unwrap();
        assert_eq!(pk.get(&provider_account("router")).unwrap().as_deref(), Some("sk-NEW"));
        replace_in(&st, "voice:openai", " voice-NEW ").unwrap();
        assert_eq!(voice::saved_key(&vk, voice::Service::OpenAi).unwrap().as_deref(), Some("voice-NEW"));
        assert!(replace_in(&st, "voice:openai", "two\nlines").is_err() && replace_in(&st, "voice:other", "x").is_err() && delete_in(&st, "voice:other").is_err());
        assert!(replace_in(&st, "voice:gemini", "x").is_err(), "not saved: nothing to replace");
        assert!(replace_in(&st, "connector:github:NOPE", "x").is_err(), "only a key the file points at");
        assert!(replace_in(&st, "signin:linear", "x").is_err());
        assert!(replace_in(&st, "provider:router", "  ").is_err(), "an empty value is not a replacement");
        assert!(replace_in(&st, "intake:github/token", "x").is_err());

        // delete removes the item and the pointer, and keeps the rest of the connector
        delete_in(&st, "connector:github:PLAIN").unwrap();
        assert_eq!(ck.get(&account("github", "PLAIN")).unwrap(), None);
        assert_eq!(ck.get(&account("github", "GITHUB_TOKEN")).unwrap().as_deref(), Some("ghp_NEW"));
        delete_in(&st, "signin:linear").unwrap();
        assert_eq!(ck.get(&oauth_accounts("linear")[1]).unwrap(), None);
        delete_in(&st, "provider:router").unwrap();
        assert_eq!(pk.get(&provider_account("router")).unwrap(), None);
        delete_in(&st, "intake:slack/token").unwrap();
        delete_in(&st, "voice:openai").unwrap();
        assert_eq!(voice::saved_key(&vk, voice::Service::OpenAi).unwrap(), None);
        let ids: Vec<String> = list_in(&st).unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids, ["connector:github:GITHUB_TOKEN"]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_voice_key_that_cannot_be_read_is_listed_and_says_why() {
        struct Locked;
        impl Keychain for Locked {
            fn set(&self, _: &str, _: &str) -> Result<(), String> { Err("the store is locked".into()) }
            fn get(&self, _: &str) -> Result<Option<String>, String> { Err("the store is locked".into()) }
            fn delete(&self, _: &str) -> Result<(), String> { Err("the store is locked".into()) }
        }
        let d = tmp("locked");
        let k = MemKeychain::default();
        let st = Stores { connectors: (d.join("connectors.json"), &k), providers: (d.join("providers.json"), &k), intake: &k, voice: &Locked };
        let list = list_in(&st).unwrap();
        assert_eq!(list.iter().map(|r| r["used"].as_str().unwrap()).collect::<Vec<_>>(), ["Voice (Gemini): cannot be read now", "Voice (OpenAI): cannot be read now"]);
        assert_eq!(delete_in(&st, "voice:openai").unwrap_err(), "the store is locked");
        assert_eq!(replace_in(&st, "voice:openai", "x").unwrap_err(), "the store is locked");
        assert_eq!(delete_in(&st, "voice:other").unwrap_err(), "no such secret");
        let _ = std::fs::remove_dir_all(d);
    }
}
