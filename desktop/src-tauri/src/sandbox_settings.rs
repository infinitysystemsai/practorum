// Settings › Safety › Sandbox: <state>/sandbox.json, read by practorum/sandbox.py at each sandboxed start. The engine
// refuses a file it cannot read, so this side checks every value before it saves.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// "host:port" (443 unless given) for a host name, a host:port or an http(s) URL; the rule of practorum/sandbox.py host_port.
fn host_port(h: &str) -> Result<String, String> {
    let bad = || format!("{h:?} is not a host name (like api.example.com or api.example.com:8443)");
    let mut s = h.trim().to_ascii_lowercase();
    if s == "localhost:*" || s == "127.0.0.1:*" {   // opt-in: any local port (a test's own server; a local relay too)
        return Ok("localhost:*".into());
    }
    for scheme in ["https://", "http://"] {
        if let Some(rest) = s.strip_prefix(scheme) {
            s = rest.split(['/', '?', '#']).next().unwrap_or("").to_string();
        }
    }
    let (host, port) = match s.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => (host.to_string(), port.to_string()),
        _ => (s.clone(), "443".to_string()),
    };
    let label_ok = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-')
        && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    let port: u32 = port.parse().map_err(|_| bad())?;
    if host.len() > 253 || !host.split('.').all(label_ok) || port == 0 || port > 65535 {
        return Err(bad());
    }
    Ok(format!("{host}:{port}"))
}

/// Keep in step with _KEEP in practorum/sandbox.py: besides the home folder's hidden folders, never writable from a sandbox.
const KEEP: [&str; 3] = ["Library", "bin", "Applications"];

/// A folder from the form, resolved; Err for one that would weaken the sandbox (the rule of practorum/sandbox.py _user_folder).
fn user_folder(p: &str, writable: bool, home: &Path, state: &Path) -> Result<String, String> {
    let p = &crate::wsl::to_wsl(p.trim());   // the engine reads the list inside WSL on Windows
    if !p.starts_with('/') || p.chars().any(char::is_control) || p.split('/').any(|c| c == "..") {
        return Err(format!("{p:?}: write a full path, like /Users/me/cache"));
    }
    if p.contains(['"', '\\']) {
        return Err(format!("{p}: a folder name with a quote or backslash is not taken"));
    }
    let here = crate::wsl::from_wsl(p);
    let real = std::fs::canonicalize(&here).unwrap_or_else(|_| PathBuf::from(&here));
    let saved = crate::wsl::to_wsl(&real.to_string_lossy());
    // the resolved path is the one saved: a link to a folder whose name has a quote would make the engine refuse the file
    if saved.contains(['"', '\\']) || saved.chars().any(char::is_control) {
        return Err(format!("{p}: it leads to a folder whose name has a quote or backslash, which is not taken"));
    }
    let home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    if real == Path::new("/") || home.starts_with(&real) {
        return Err(format!("{p}: not the whole disk or the home folder"));
    }
    if writable {
        let top = real.strip_prefix(&home).ok().and_then(|r| r.components().next()).map(|c| c.as_os_str().to_string_lossy().into_owned());
        let in_volume = real.strip_prefix("/Volumes").is_ok_and(|r| r.components().count() >= 2);
        let Some(top) = top.or(in_volume.then(String::new)) else {
            return Err(format!("{p}: an extra writable folder must be inside the home folder or a volume"));
        };
        let state = std::fs::canonicalize(state).unwrap_or_else(|_| state.to_path_buf());
        if top.starts_with('.') || KEEP.contains(&top.as_str()) || real.starts_with(&state) {
            return Err(format!("{p}: a hidden folder of the home folder, ~/Library, ~/bin, ~/Applications or the app's state holds settings or programs that run outside the sandbox"));
        }
        if !real.is_dir() {
            return Err(format!("{p}: not a folder on this computer"));
        }
    }
    Ok(saved)
}

/// The read-protected folders saved in Settings (resolved), for the attachment check.
pub fn hidden() -> Vec<PathBuf> {
    read_in(&crate::state_dir())["hidden"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .map(|p| crate::wsl::from_wsl(p).into()).collect()
}

fn read_in(state: &Path) -> Value {
    let file = std::fs::read_to_string(state.join("sandbox.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let f = file.as_ref().and_then(Value::as_object);
    let get = |k: &str| f.and_then(|o| o.get(k)).cloned();
    json!({ "network": get("network").unwrap_or(json!("open")), "hosts": get("hosts").unwrap_or(json!([])),
            "writable": get("writable").unwrap_or(json!([])), "hidden": get("hidden").unwrap_or(json!([])),
            "docker": get("docker").unwrap_or(json!(false)) })
}

fn folders(list: &[String], writable: bool, home: &Path, state: &Path) -> Result<Vec<String>, String> {
    if list.len() > 50 {
        return Err("at most 50 folders".into());
    }
    let mut out: Vec<String> = Vec::new();
    for f in list.iter().filter(|f| !f.trim().is_empty()) {
        let f = user_folder(f, writable, home, state)?;
        if !out.contains(&f) {
            out.push(f);
        }
    }
    Ok(out)
}

fn save_in(state: &Path, home: &Path, network: &str, hosts: &[String], writable: &[String], hidden: &[String], docker: bool) -> Result<Value, String> {
    if network != "open" && network != "limited" {
        return Err(format!("network must be open or limited, not {network:?}"));
    }
    if hosts.len() > 50 {
        return Err("at most 50 hosts".into());
    }
    let mut seen = Vec::new();
    for h in hosts.iter().filter(|h| !h.trim().is_empty()) {
        let hp = host_port(h)?;
        if !seen.contains(&hp) {
            seen.push(hp);
        }
    }
    let (writable, hidden) = (folders(writable, true, home, state)?, folders(hidden, false, home, state)?);
    std::fs::create_dir_all(state).map_err(|e| e.to_string())?;
    let p = state.join("sandbox.json");
    let tmp = p.with_extension("tmp");
    let out = json!({ "network": network, "hosts": seen, "writable": writable, "hidden": hidden, "docker": docker });
    std::fs::write(&tmp, serde_json::to_string_pretty(&out).unwrap()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(read_in(state))
}

#[tauri::command]
pub fn sandbox_settings() -> Value {
    read_in(&crate::state_dir())
}

#[tauri::command]
pub fn save_sandbox_settings(network: String, hosts: Vec<String>, writable: Vec<String>, hidden: Vec<String>, docker: bool) -> Result<Value, String> {
    let home = crate::wsl::home();
    save_in(&crate::state_dir(), &home, &network, &hosts, &writable, &hidden, docker)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-test-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sandbox_network_is_open_until_set_and_saves_checked_hosts() {
        let state = tmp("sbx-open");
        assert_eq!(read_in(&state)["network"], json!("open"));
        assert_eq!(read_in(&state)["docker"], json!(false));
        let saved = save_in(&state, &state, "limited", &["Registry.npmjs.org".into(), "https://gw.example.com:8443/v1".into(), "".into(),
            "registry.npmjs.org:443".into()], &[], &[], true).unwrap();
        assert_eq!(saved, json!({ "network": "limited", "hosts": ["registry.npmjs.org:443", "gw.example.com:8443"], "writable": [], "hidden": [], "docker": true }));
    }

    #[test]
    fn localhost_star_opens_every_local_port_only_when_written_so() {
        let state = tmp("sbx-star");
        let saved = save_in(&state, &state, "limited", &["127.0.0.1:*".into(), "LOCALHOST:*".into()], &[], &[], false).unwrap();
        assert_eq!(saved["hosts"], json!(["localhost:*"]));
    }

    #[test]
    fn sandbox_settings_refuse_a_bad_mode_or_host() {
        let state = tmp("sbx-bad");
        assert!(save_in(&state, &state, "off", &[], &[], &[], false).is_err());
        for bad in ["a b", "*.example.com", "example.com:0", "example.com:70000", "-a.com", "a/../b", "exa_mple.com", "example.com:*", "*"] {
            assert!(save_in(&state, &state, "limited", &[bad.into()], &[], &[], false).is_err(), "{bad}");
        }
        assert!(!&state.join("sandbox.json").exists(), "nothing is saved when a value is refused");
    }

    #[test]
    #[cfg(unix)]
    fn a_link_to_a_folder_with_a_quote_in_its_name_is_refused() {
        let root = std::fs::canonicalize(tmp("sbx-quote")).unwrap();
        let (home, state) = (root.join("home"), root.join("home/.practorum"));
        std::fs::create_dir_all(home.join("work/a\"b")).unwrap();
        std::os::unix::fs::symlink(home.join("work/a\"b"), home.join("work/plain")).unwrap();
        let err = user_folder(&home.join("work/plain").to_string_lossy(), true, &home, &state).unwrap_err();
        assert!(err.contains("quote"), "{err}");
        std::fs::create_dir_all(home.join("work/real")).unwrap();
        std::os::unix::fs::symlink(home.join("work/real"), home.join("work/link")).unwrap();
        assert_eq!(user_folder(&home.join("work/link").to_string_lossy(), true, &home, &state).unwrap(), home.join("work/real").to_string_lossy(),
            "saved is where it leads: practorum/sandbox.py _as_saved refuses one that leads elsewhere later");
    }

    #[test]
    #[cfg_attr(windows, ignore = "its paths are Unix ones")]
    fn sandbox_folders_are_checked_before_they_are_saved() {
        let root = std::fs::canonicalize(tmp("sbx-folders")).unwrap();
        let (home, state) = (root.join("home"), root.join("home/.practorum"));
        std::fs::create_dir_all(home.join("work/cache")).unwrap();
        let cache = home.join("work/cache").to_string_lossy().into_owned();
        let saved = save_in(&state, &home, "open", &[], &[cache.clone()], &[home.join("private").to_string_lossy().into_owned()], false).unwrap();
        assert_eq!(saved["writable"], json!([cache]));
        assert_eq!(saved["hidden"], json!([home.join("private").to_string_lossy()]));
        let s = |p: &Path| p.to_string_lossy().into_owned();
        for d in [".gradle", "bin", "Applications", "Library/Preferences"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join("work/file"), "x").unwrap();
        for bad in ["/".into(), s(&home), s(&root), "/usr/local".into(), "relative".into(), s(&home.join(".claude")), s(&home.join("Library")),
                    s(&home.join("Library/LaunchAgents/x")), s(&state), "/a\nb".into(), format!("{}/work/../.claude", s(&home)),
                    s(&home.join(".gradle")), s(&home.join("bin")), s(&home.join("Applications")), s(&home.join("Library/Preferences")),
                    s(&home.join("work/file")), s(&home.join("work/missing")), "/Volumes/Data".into(), format!("{}/work/a\"b", s(&home))] {
            assert!(save_in(&state, &home, "open", &[], &[bad.clone()], &[], false).is_err(), "writable {bad}");
        }
        for bad in ["/".into(), s(&home), s(&root), "relative".into()] {
            assert!(save_in(&state, &home, "open", &[], &[], &[bad.clone()], false).is_err(), "hidden {bad}");
        }
    }
}
