// Settings → Secrets → For runs: values the engine puts into a run's environment, scoped by run kind and repo
// (practorum/runsecrets.py reads them as a run starts). The names and scopes live in <state>/run-secrets.json, the
// values in the Keychain (service practorum.run-secrets, account = the name); a list never holds a value.
// A secret with `"hidden": {"hosts": [...], "header": "Authorization"}` is hidden from the agent: its value is in a store of
// its own (keychain.rs `hidden`), and the engine puts it into the requests to those hosts (practorum/gateway.py).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::keychain::{Keychain, SystemKeychain};

pub const SERVICE: &str = "practorum.run-secrets";
const KINDS: [&str; 3] = ["build", "qa", "automation"];

/// A plain environment variable name that changes nothing about how programs start. Keep in step with
/// `valid_name` in practorum/runsecrets.py.
fn valid_name(n: &str) -> bool {
    let reserved = ["PATH", "HOME", "SHELL", "USER", "LOGNAME", "TMPDIR", "PWD", "IFS", "ENV", "BASH_ENV", "PS4", "NODE_OPTIONS",
        "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "ANTHROPIC_BASE_URL", "OPENAI_BASE_URL", "ZDOTDIR", "EDITOR", "VISUAL",
        "PERL5OPT", "PERL5LIB", "RUBYOPT", "RUBYLIB", "JAVA_TOOL_OPTIONS", "GH_HOST", "GITLAB_HOST", "GH_REPO", "GH_CONFIG_DIR",
        "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_CUSTOM_HEADERS", "GOPROXY", "GOFLAGS", "GONOSUMDB", "GOSUMDB", "GOINSECURE",
        "NODE_EXTRA_CA_CERTS", "NODE_TLS_REJECT_UNAUTHORIZED", "SSL_CERT_FILE", "SSL_CERT_DIR", "REQUESTS_CA_BUNDLE",
        "CURL_CA_BUNDLE"];
    let prefixes = ["LD_", "DYLD", "PYTHON", "GIT_", "PRACTORUM", "SSH_", "GPG_", "CLAUDE_", "CODEX_", "XDG_", "NPM_CONFIG_",
        "PIP_", "UV_", "YARN_"];   // GIT_ but not GITHUB_TOKEN
    let b = n.as_bytes();
    !b.is_empty() && b.len() <= 64 && b[0].is_ascii_uppercase()
        && b.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
        && !reserved.contains(&n) && !prefixes.iter().any(|p| n.starts_with(p))
}

fn load(file: &Path) -> Vec<Value> {
    fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["secrets"].as_array().cloned()).unwrap_or_default()
}

/// Whether a job of one of these `kinds` in `repo` has a secret that is hidden from its agent, as the list says now. None: it cannot
/// be read. An entry that is not as this app writes it counts as one.
pub(crate) fn hides(file: &Path, kinds: &[&str], repo: &Path) -> Option<bool> {
    let text = match fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(false),
        t => t.ok()?,
    };
    let v = serde_json::from_str::<Value>(&text).ok()?;
    let real = |p: &str| fs::canonicalize(crate::wsl::from_wsl(p)).ok();
    let not_other = |list: &Value, is: &dyn Fn(&str) -> bool| list.as_array().is_none_or(|l| l.iter().any(|x| x.as_str().is_none_or(is)));
    Some(v["secrets"].as_array()?.iter().any(|e| {
        e.get("hidden").is_some() && not_other(&e["kinds"], &|k| kinds.contains(&k))
            && not_other(&e["repos"], &|r| r == "*" || real(r) == real(&repo.to_string_lossy()))
    }))
}

fn write(file: &Path, list: &[Value]) -> Result<(), String> {
    if let Some(d) = file.parent() {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&json!({ "secrets": list })).unwrap()).map_err(|e| e.to_string())?;
    fs::rename(&tmp, file).map_err(|e| e.to_string())
}

/// The `hidden` part of an entry, checked: exact host names (with a port when it is not 443) and one header.
/// Keep in step with `_places` in practorum/runsecrets.py.
fn places(hidden: &Value) -> Result<Value, String> {
    let host = |h: &str| -> Option<String> {
        let h = h.trim().to_ascii_lowercase();
        let h = h.strip_prefix("https://").unwrap_or(&h).trim_end_matches('/');
        let (name, port) = h.rsplit_once(':').unwrap_or((h, "443"));
        let label = |l: &str| !l.is_empty() && l.len() < 64 && !l.starts_with('-') && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let port: u16 = port.parse().ok().filter(|p| *p > 0)?;
        let here = name == "localhost" || name.starts_with("127.");   // no proxy is used on the way there
        (name.len() < 254 && name.split('.').all(label) && !here).then(|| if port == 443 { name.to_string() } else { format!("{name}:{port}") })
    };
    let given: Vec<&str> = hidden["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|h| !h.is_empty()).collect();
    if given.is_empty() {
        return Err("say which hosts the key is for (like api.stripe.com)".into());
    }
    let hosts = given.iter().map(|h| host(h).ok_or(format!("{h} is not a host name like api.stripe.com (no * and no host on this computer)")))
        .collect::<Result<Vec<_>, _>>()?;
    let header = hidden["header"].as_str().map(str::trim).filter(|h| !h.is_empty()).unwrap_or("Authorization");
    let taken = ["host", "connection", "keep-alive", "proxy-connection", "proxy-authorization", "upgrade", "http2-settings", "te",
        "accept-encoding", "content-length", "transfer-encoding", "range", "if-range", "expect"];   // the proxy's own
    if header.len() > 64 || !header.starts_with(|c: char| c.is_ascii_alphanumeric()) || taken.contains(&header.to_ascii_lowercase().as_str())
        || !header.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(format!("{header} is not a header for a key (like Authorization or X-Api-Key)"));
    }
    Ok(json!({ "hosts": hosts, "header": header }))
}

/// Whether a placeholder of the same length can stand for it: one plain word with 20 letters and digits or more, so that
/// nobody guesses it (gateway.py `shaped`).
fn can_hide(value: &str) -> bool {
    value.bytes().all(|b| (b'!'..=b'~').contains(&b)) && value.bytes().filter(u8::is_ascii_alphanumeric).count() >= 20
}

/// The two stores of values: the plain one and the one of the secrets hidden from the agent.
struct Stores<'a> { plain: &'a dyn Keychain, hidden: &'a dyn Keychain }

/// Save a secret: its scope, and its value when given (a new one needs a value). `hidden`: it is hidden from the agent,
/// so its value is, or moves, in that store. Returns the list.
fn save_in(file: &Path, kc: &Stores, name: &str, value: Option<&str>, kinds: &[String], repos: &[String], hidden: Option<&Value>) -> Result<Vec<Value>, String> {
    if !valid_name(name) {
        return Err("use a name of capital letters, digits and _ (like STRIPE_TEST_KEY) that is not PATH, HOME or another \
                    name that changes how programs run".into());
    }
    if kinds.is_empty() || !kinds.iter().all(|k| KINDS.contains(&k.as_str())) {
        return Err("pick the runs it is for: builds, QA or automations".into());
    }
    let mut folders = Vec::new();
    for r in repos {
        if r == "*" {
            folders = vec!["*".to_string()];
            break;
        }
        let real = fs::canonicalize(r).ok().filter(|p| p.is_dir() && p.parent().is_some()).ok_or(format!("{r} is not a folder"))?;
        folders.push(real.to_string_lossy().into_owned());
    }
    if folders.is_empty() {
        return Err("pick the projects it is for, or every project".into());
    }
    let mut list = load(file);
    let at = list.iter().position(|s| s["name"] == name);
    let value = value.map(str::trim).filter(|v| !v.is_empty());
    if value.is_none() && at.is_none() {
        return Err("give its value".into());
    }
    let hidden = hidden.map(places).transpose()?;
    let was_hidden = at.is_some_and(|i| list[i].get("hidden").is_some());
    let (to, from) = if hidden.is_some() { (kc.hidden, kc.plain) } else { (kc.plain, kc.hidden) };
    let (moves, clean) = (at.is_some() && was_hidden != hidden.is_some(), was_hidden || hidden.is_some());
    let value = match value {
        Some(v) => Some(v.to_string()),
        None if moves => Some(from.get(name)?.ok_or(format!("the value of {name} was not found: type it again"))?),
        None => None,
    };
    if let Some(v) = &value {
        if hidden.is_some() && !can_hide(v) {
            return Err("this value cannot be hidden: it needs 20 letters and digits or more, and no spaces".into());
        }
        to.set(name, v)?;
    }
    let mut entry = json!({ "name": name, "kinds": kinds, "repos": folders });
    if let Some(h) = hidden {
        entry["hidden"] = h;
    }
    match at {
        Some(i) => list[i] = entry,
        None => list.push(entry),
    }
    write(file, &list)?;
    // last, so that nothing is lost when a step fails; also a copy a failed step left, which the agent could still read
    if clean {
        from.delete(name).map_err(|e| format!("{name} is saved, but its old copy is still in the Keychain: {e}"))?;
    }
    Ok(list)
}

fn delete_in(file: &Path, kc: &Stores, name: &str) -> Result<Vec<Value>, String> {
    let mut list = load(file);
    let hidden = list.iter().any(|s| s["name"] == name && s.get("hidden").is_some());
    list.retain(|s| s["name"] != name);
    write(file, &list)?;   // the file first: a name left without a value is skipped, a value left unnamed is never read
    if hidden { kc.hidden.delete(name)?; }
    kc.plain.delete(name)?;
    Ok(list)
}

fn store() -> (PathBuf, SystemKeychain, Box<dyn Keychain>) {
    (crate::state_dir().join("run-secrets.json"), SystemKeychain { service: SERVICE.into() }, crate::keychain::hidden())
}

/// Windows: the values go along with an engine that may start a run, in a file it deletes as it reads it (wsl.rs
/// `hand`): they are in the Credential Manager, which nothing inside WSL reads. The engine gives a run only those scoped
/// to it (practorum/runsecrets.py), as it does on the other systems, where it reads them from the keychain itself.
/// shortcut: a schedule that fires without the app has none; keep them in the Secret Service of WSL if that is needed.
#[cfg(windows)]
pub(crate) fn hand_over(cmd: &mut std::process::Command) {
    let (file, plain, hidden) = store();
    let all: serde_json::Map<String, Value> = load(&file).iter().filter_map(|s| {
        let (n, kc) = (s["name"].as_str()?, if s.get("hidden").is_some() { &*hidden } else { &plain as &dyn Keychain });
        Some((n.to_string(), json!(kc.get(n).ok()??)))
    }).collect();
    if !all.is_empty() {
        crate::wsl::hand(cmd, "PRACTORUM_RUN_SECRETS_FILE", &Value::Object(all));
    }
}
#[cfg(not(windows))]
pub(crate) fn hand_over(_: &mut std::process::Command) {}

#[tauri::command]
pub fn list_run_secrets() -> Vec<Value> {
    load(&store().0)
}

#[tauri::command(async)]
pub fn save_run_secret(name: String, value: Option<String>, kinds: Vec<String>, repos: Vec<String>, hidden: Option<Value>) -> Result<Vec<Value>, String> {
    let (file, plain, kc) = store();
    save_in(&file, &Stores { plain: &plain, hidden: &*kc }, name.trim(), value.as_deref(), &kinds, &repos, hidden.as_ref())
}

#[tauri::command(async)]
pub fn delete_run_secret(name: String) -> Result<Vec<Value>, String> {
    let (file, plain, kc) = store();
    delete_in(&file, &Stores { plain: &plain, hidden: &*kc }, &name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::MemKeychain;

    #[test]
    fn whether_a_run_hides_a_secret_is_known_or_taken_as_so() {
        let dir = std::env::temp_dir().join(format!("practorum-run-secrets-hides-{}", std::process::id()));
        let (repo, other) = (dir.join("repo"), dir.join("other"));
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&other).unwrap();
        let file = dir.join("run-secrets.json");
        let says = |secrets: Value| { fs::write(&file, json!({ "secrets": secrets }).to_string()).unwrap(); hides(&file, &["build", "automation"], &repo) };
        let one = |kinds: &[&str], repo: &str| json!([{ "name": "K", "kinds": kinds, "repos": [repo], "hidden": { "hosts": ["a.example.com"] } }]);
        let at = |p: &Path| p.to_string_lossy().into_owned();
        assert_eq!(hides(&file, &["build"], &repo), Some(false), "no list");
        assert_eq!(says(json!([{ "name": "K", "kinds": ["build"], "repos": ["*"] }])), Some(false), "not hidden");
        assert_eq!(says(one(&["build"], "*")), Some(true));
        assert_eq!(says(one(&["automation"], &at(&repo))), Some(true));
        assert_eq!(says(one(&["build"], &at(&other))), Some(false));
        assert_eq!(says(one(&["qa"], "*")), Some(false));
        assert_eq!(says(json!([{ "name": "K", "hidden": 1 }])), Some(true), "nothing is known of it");
        assert_eq!(says(json!("x")), None);
        fs::write(&file, "{").unwrap();
        assert_eq!(hides(&file, &["build"], &repo), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_secret_names_refuse_what_changes_how_programs_start_but_not_lookalikes() {
        for bad in ["PATH", "LD_PRELOAD", "DYLD_INSERT_LIBRARIES", "DYLDX", "GIT_DIR", "SSH_AUTH_SOCK", "GPG_TTY", "PYTHONPATH", "PRACTORUM_X", "lower", "",
                    "HTTPS_PROXY", "ANTHROPIC_BASE_URL", "CODEX_HOME", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME", "NPM_CONFIG_REGISTRY", "GH_HOST",
                    "GH_REPO", "GH_CONFIG_DIR", "PIP_INDEX_URL", "UV_INDEX_URL", "GOPROXY", "GOFLAGS", "YARN_NPM_REGISTRY_SERVER", "NODE_EXTRA_CA_CERTS", "SSL_CERT_FILE", "NODE_TLS_REJECT_UNAUTHORIZED", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_CUSTOM_HEADERS"] {
            assert!(!valid_name(bad), "{bad}");
        }
        for ok in ["GITHUB_TOKEN", "GITLAB_TOKEN", "LDAP_PASSWORD", "SSHKEY_NAME", "GPGKEY", "ANTHROPIC_API_KEY", "GH_TOKEN", "GOOGLE_API_KEY", "UVICORN_PORT"] {
            assert!(valid_name(ok), "{ok}");
        }
    }

    #[test]
    fn run_secrets_keep_scopes_in_the_file_and_values_only_in_the_keychain() {
        let dir = std::env::temp_dir().join(format!("practorum-run-secrets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let (file, kc, hidden) = (dir.join("run-secrets.json"), MemKeychain::default(), MemKeychain::default());
        let save_in = |f: &Path, kc: &MemKeychain, n: &str, v: Option<&str>, k: &[String], r: &[String]| super::save_in(f, &Stores { plain: kc, hidden: &hidden }, n, v, k, r, None);
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let r = repo.to_string_lossy().into_owned();
        for bad in ["PATH", "DYLD_INSERT_LIBRARIES", "GIT_SSH_COMMAND", "lower", "A B", ""] {
            assert!(save_in(&file, &kc, bad, Some("x"), &v(&["qa"]), &v(&[&r])).is_err(), "{bad} is refused");
        }
        assert!(save_in(&file, &kc, "QA_TOKEN", Some("x"), &v(&["chat"]), &v(&[&r])).is_err(), "unknown kind");
        assert!(save_in(&file, &kc, "QA_TOKEN", Some("x"), &v(&["qa"]), &[]).is_err(), "no project");
        assert!(save_in(&file, &kc, "QA_TOKEN", Some("x"), &v(&["qa"]), &v(&["/"])).is_err(), "not the root");
        assert!(save_in(&file, &kc, "QA_TOKEN", None, &v(&["qa"]), &v(&[&r])).is_err(), "a new secret needs a value");
        let list = save_in(&file, &kc, "QA_TOKEN", Some("s3cr3t-value"), &v(&["qa"]), &v(&[&r])).unwrap();
        assert_eq!(list, vec![json!({ "name": "QA_TOKEN", "kinds": ["qa"], "repos": [fs::canonicalize(&repo).unwrap()] })]);
        assert!(!fs::read_to_string(&file).unwrap().contains("s3cr3t"), "the file holds no value");
        assert_eq!(kc.get("QA_TOKEN").unwrap().as_deref(), Some("s3cr3t-value"));
        save_in(&file, &kc, "QA_TOKEN", None, &v(&["qa", "build"]), &v(&["*"])).unwrap();
        assert_eq!(kc.get("QA_TOKEN").unwrap().as_deref(), Some("s3cr3t-value"), "a scope change keeps the value");
        assert_eq!(load(&file)[0]["repos"], json!(["*"]));
        assert!(delete_in(&file, &Stores { plain: &kc, hidden: &hidden }, "QA_TOKEN").unwrap().is_empty() && kc.get("QA_TOKEN").unwrap().is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_hidden_secret_moves_to_a_store_of_its_own_and_back() {
        let dir = std::env::temp_dir().join(format!("practorum-run-secrets-hidden-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (file, plain, hidden) = (dir.join("run-secrets.json"), MemKeychain::default(), MemKeychain::default());
        let kc = Stores { plain: &plain, hidden: &hidden };
        let save = |value: Option<&str>, h: Option<Value>| save_in(&file, &kc, "PAY_KEY", value, &["build".into()], &["*".into()], h.as_ref());
        let on = json!({ "hosts": [" https://API.stripe.com/ ", "pay.test:8443"], "header": "" });
        let key = "made-up-pay-key-for-this-test";
        save(Some(key), None).unwrap();
        // turned on with no new value: it moves, and the old place has none, so an app from before finds nothing to give
        let list = save(None, Some(on.clone())).unwrap();
        assert_eq!(list[0]["hidden"], json!({ "hosts": ["api.stripe.com", "pay.test:8443"], "header": "Authorization" }));
        assert_eq!((plain.get("PAY_KEY").unwrap(), hidden.get("PAY_KEY").unwrap().as_deref()), (None, Some(key)));
        assert!(!fs::read_to_string(&file).unwrap().contains(key));
        for (bad, why) in [(json!({}), "which hosts"), (json!({ "hosts": ["*.stripe.com"] }), "not a host name"), (json!({ "hosts": ["localhost:80"] }), "not a host name"),
                           (json!({ "hosts": ["http://a.test"] }), "not a host name"), (json!({ "hosts": ["a.test/v1"] }), "not a host name"), (json!({ "hosts": ["a.test"], "header": "Host" }), "not a header"),
                           (json!({ "hosts": ["a.test"], "header": "X: y" }), "not a header")] {
            assert!(save(None, Some(bad.clone())).unwrap_err().contains(why), "{bad}");
        }
        for short in ["short", "two words of a longer value 1234567890"] {
            assert!(save(Some(short), Some(on.clone())).unwrap_err().contains("cannot be hidden"), "{short}");
        }
        assert_eq!(hidden.get("PAY_KEY").unwrap().as_deref(), Some(key), "a refused save changes nothing");
        // turned off: back again
        assert!(save(None, None).unwrap()[0].get("hidden").is_none());
        assert_eq!((plain.get("PAY_KEY").unwrap().as_deref(), hidden.get("PAY_KEY").unwrap()), (Some(key), None));
        // a value typed anew while it is turned on, and one that is gone
        save(Some(&key.replace('4', "5")), Some(on.clone())).unwrap();
        assert!(plain.get("PAY_KEY").unwrap().is_none());
        hidden.delete("PAY_KEY").unwrap();
        assert!(save(None, None).unwrap_err().contains("type it again"));
        assert!(load(&file)[0].get("hidden").is_some(), "and it stays hidden");
        assert!(delete_in(&file, &kc, "PAY_KEY").unwrap().is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
