// Issue links (Settings → Connectors → Issue links): the keys practorum/intake.py uses to fetch a pasted Linear,
// Jira or Slack link. They live in the Keychain, service "practorum.intake", one item per account below; the engine
// reads them itself with the `security` CLI. The window learns only whether a key is saved, plus the Jira site
// and email, which are not secret.

use serde_json::{json, Value};
use url::Url;

use crate::keychain::Keychain;

const SERVICE: &str = "practorum.intake";
pub(crate) const SECRETS: [&str; 3] = ["linear/api_key", "jira/api_token", "slack/token"];
const PLAIN: [&str; 2] = ["jira/site", "jira/email"];

pub(crate) fn kc() -> &'static dyn Keychain {
    #[cfg(not(test))]
    {
        static KC: std::sync::LazyLock<crate::keychain::SystemKeychain> =
            std::sync::LazyLock::new(|| crate::keychain::SystemKeychain { service: SERVICE.into() });
        &*KC
    }
    #[cfg(test)]
    {
        static KC: std::sync::LazyLock<crate::keychain::MemKeychain> = std::sync::LazyLock::new(Default::default);
        &*KC
    }
}

/// Windows: the saved keys go along with the engine that reads a link, in a file it deletes as it reads it (wsl.rs `hand`).
/// shortcut: a Slack automation on a schedule starts without the app and has none, as run_secrets.rs `hand_over` says.
#[cfg(windows)]
pub(crate) fn hand_over(cmd: &mut std::process::Command) {
    let all: serde_json::Map<String, Value> = SECRETS.iter().chain(&PLAIN)
        .filter_map(|a| Some((a.to_string(), json!(kc().get(a).ok()??)))).collect();
    if !all.is_empty() {
        crate::wsl::hand(cmd, "PRACTORUM_INTAKE_FILE", &Value::Object(all));
    }
}
#[cfg(not(windows))]
pub(crate) fn hand_over(_: &mut std::process::Command) {}

fn keys_in(kc: &dyn Keychain) -> Value {
    let mut out = serde_json::Map::new();
    for a in SECRETS {
        out.insert(a.into(), json!(kc.get(a).ok().flatten().is_some_and(|v| !v.is_empty())));
    }
    for a in PLAIN {
        out.insert(a.into(), json!(kc.get(a).ok().flatten().unwrap_or_default()));
    }
    Value::Object(out)
}

/// The Jira site as the engine compares it: scheme, host and port only; https, or http to this Mac.
fn jira_site(s: &str) -> Result<String, String> {
    let u = Url::parse(s.trim()).map_err(|_| format!("{:?} is not a web address", s.trim()))?;
    let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(u.scheme() == "https" || (u.scheme() == "http" && local)) || u.host_str().is_none() {
        return Err("the Jira site must start with https://".into());
    }
    Ok(u.origin().ascii_serialization())
}

pub(crate) fn set_in(kc: &dyn Keychain, account: &str, value: &str) -> Result<Value, String> {
    if !SECRETS.contains(&account) && !PLAIN.contains(&account) {
        return Err(format!("unknown issue link key {account:?}"));
    }
    let v = value.trim();
    if v.is_empty() {
        kc.delete(account)?;
    } else {
        let v = match account {
            "jira/site" => jira_site(v)?,
            "jira/email" if !v.contains('@') => return Err("give the email you sign in to Jira with".into()),
            _ => v.to_string(),
        };
        kc.set(account, &v)?;
    }
    Ok(keys_in(kc))
}

/// Which keys are saved: {"linear/api_key": bool, "jira/api_token": bool, "slack/token": bool, "jira/site": "...", "jira/email": "..."}.
#[tauri::command(async)]
pub fn intake_keys() -> Value {
    keys_in(kc())
}

/// Save one key (an empty value removes it). Returns what `intake_keys` returns.
#[tauri::command(async)]
pub fn set_intake_key(account: String, value: String) -> Result<Value, String> {
    set_in(kc(), &account, &value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::MemKeychain;

    #[test]
    fn keys_are_saved_shown_as_saved_and_removed() {
        assert_eq!(SERVICE, "practorum.intake", "practorum/intake.py reads this service");
        let kc = MemKeychain::default();
        let v = set_in(&kc, "linear/api_key", " lin_secret ").unwrap();
        assert_eq!(v["linear/api_key"], true);
        assert!(!v.to_string().contains("lin_secret"), "the window never gets a secret back");
        assert_eq!(kc.get("linear/api_key").unwrap().as_deref(), Some("lin_secret"));
        let v = set_in(&kc, "jira/site", "https://acme.atlassian.net/browse/X-1").unwrap();
        assert_eq!(v["jira/site"], "https://acme.atlassian.net");
        assert_eq!(set_in(&kc, "jira/site", "http://127.0.0.1:8080/").unwrap()["jira/site"], "http://127.0.0.1:8080");
        assert!(set_in(&kc, "jira/site", "http://acme.example").is_err());
        assert!(set_in(&kc, "jira/email", "nobody").is_err());
        assert!(set_in(&kc, "github/token", "x").is_err());
        assert_eq!(set_in(&kc, "linear/api_key", "").unwrap()["linear/api_key"], false);
        assert_eq!(kc.get("linear/api_key").unwrap(), None);
    }
}
