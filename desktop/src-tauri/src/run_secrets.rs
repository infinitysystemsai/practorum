// Settings → Secrets → For runs: values the engine puts into a run's environment, scoped by run kind and repo
// (practorum/runsecrets.py reads them as a run starts). The names and scopes live in <state>/run-secrets.json, the
// values in the Keychain (service practorum.run-secrets, account = the name); a list never holds a value.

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

fn write(file: &Path, list: &[Value]) -> Result<(), String> {
    if let Some(d) = file.parent() {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&json!({ "secrets": list })).unwrap()).map_err(|e| e.to_string())?;
    fs::rename(&tmp, file).map_err(|e| e.to_string())
}

/// Save a secret: its scope, and its value when given (a new one needs a value). Returns the list.
fn save_in(file: &Path, kc: &dyn Keychain, name: &str, value: Option<&str>, kinds: &[String], repos: &[String]) -> Result<Vec<Value>, String> {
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
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => kc.set(name, v)?,
        None if at.is_none() => return Err("give its value".into()),
        None => {}
    }
    let entry = json!({ "name": name, "kinds": kinds, "repos": folders });
    match at {
        Some(i) => list[i] = entry,
        None => list.push(entry),
    }
    write(file, &list)?;
    Ok(list)
}

fn delete_in(file: &Path, kc: &dyn Keychain, name: &str) -> Result<Vec<Value>, String> {
    let mut list = load(file);
    list.retain(|s| s["name"] != name);
    write(file, &list)?;   // the file first: a name left without a value is skipped, a value left unnamed is never read
    kc.delete(name)?;
    Ok(list)
}

fn store() -> (PathBuf, SystemKeychain) {
    (crate::state_dir().join("run-secrets.json"), SystemKeychain { service: SERVICE.into() })
}

/// Windows: the values go along with an engine that may start a run, in a file it deletes as it reads it (wsl.rs
/// `hand`): they are in the Credential Manager, which nothing inside WSL reads. The engine gives a run only those scoped
/// to it (practorum/runsecrets.py), as it does on the other systems, where it reads them from the keychain itself.
/// shortcut: a schedule that fires without the app has none; keep them in the Secret Service of WSL if that is needed.
#[cfg(windows)]
pub(crate) fn hand_over(cmd: &mut std::process::Command) {
    let (file, kc) = store();
    let all: serde_json::Map<String, Value> = load(&file).iter().filter_map(|s| s["name"].as_str())
        .filter_map(|n| Some((n.to_string(), json!(kc.get(n).ok()??)))).collect();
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
pub fn save_run_secret(name: String, value: Option<String>, kinds: Vec<String>, repos: Vec<String>) -> Result<Vec<Value>, String> {
    let (file, kc) = store();
    save_in(&file, &kc, name.trim(), value.as_deref(), &kinds, &repos)
}

#[tauri::command(async)]
pub fn delete_run_secret(name: String) -> Result<Vec<Value>, String> {
    let (file, kc) = store();
    delete_in(&file, &kc, &name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::MemKeychain;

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
        let (file, kc) = (dir.join("run-secrets.json"), MemKeychain(Default::default()));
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
        assert!(delete_in(&file, &kc, "QA_TOKEN").unwrap().is_empty() && kc.get("QA_TOKEN").unwrap().is_none());
        let _ = fs::remove_dir_all(dir);
    }
}
