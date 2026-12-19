// Computer use (practorum/mac_mcp.py): a chat's switch and app list, and the stop that kills its server.
// Off by default; never on in a folder that is not trusted. The server reads the switch before every action.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

use super::chat_tools::update_meta;
use super::desk::gate::never;
use super::{chat_dir, chats_root, permissions, read_json, read_pid, state_dir};

const MAX_APPS: usize = 20;

/// `app` is what the user typed: a name or a bundle id.
pub(crate) fn denied(app: &str) -> bool {
    !app.is_empty() && never(app, app)
}

/// Turn computer use on or off for a chat and set the apps it may operate. Any change ends "allow for this
/// session"; turning it off also stops a running server.
#[tauri::command]
pub fn set_chat_computer(id: String, on: bool, apps: Vec<String>) -> Result<Value, String> {
    set_in(&chats_root(), &state_dir(), &id, on, apps)
}

pub(crate) fn set_in(root: &Path, state: &Path, id: &str, on: bool, apps: Vec<String>) -> Result<Value, String> {
    let dir = chat_dir(root, id)?;
    let meta = read_json(&dir.join("meta.json")).ok_or("no such chat")?;
    let mut list: Vec<String> = Vec::new();
    for a in apps {
        let a = a.split_whitespace().collect::<Vec<_>>().join(" ");
        if a.is_empty() || list.iter().any(|x| x.eq_ignore_ascii_case(&a)) {
            continue;
        }
        if a.len() > 64 || a.contains('/') || a.chars().any(char::is_control) {
            return Err(format!("{a:?} is not an app name"));
        }
        if denied(&a) {
            // switching off always works, also with an app saved before it came on the never list
            if !on {
                continue;
            }
            return Err(format!("{a} is on the deny list: the agent never operates it"));
        }
        list.push(a);
    }
    if list.len() > MAX_APPS {
        return Err(format!("at most {MAX_APPS} apps"));
    }
    if on {
        // shortcut: the server drives apps through macOS's accessibility and screenshot APIs; Linux has no single
        // equivalent across X11 and Wayland, so it stays off there until one is built
        if cfg!(not(target_os = "macos")) { return Err("computer use works on macOS only for now".into()) }
        let was = meta["untrusted"].as_bool().unwrap_or(false);
        if permissions::chat_untrusted_in(state, meta["cwd"].as_str().unwrap_or(""), was)? {
            return Err("this chat's folder is not trusted, so the agent may not use this Mac".into());
        }
    } else {
        stop_server(&dir);
    }
    let _ = fs::remove_file(dir.join("computer-ok"));
    let c = json!({ "on": on, "apps": list });
    update_meta(&dir, |m| { m.insert("computer".into(), c.clone()); })?;
    Ok(c)
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;   // reads the grant; never asks
}
#[cfg(target_os = "macos")]
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;   // reads the grant; never asks
}

/// The two grants the driver needs, (Screen Recording, Accessibility), read without asking.
#[cfg(target_os = "macos")]
pub(crate) fn granted() -> (bool, bool) {
    unsafe { (CGPreflightScreenCaptureAccess(), AXIsProcessTrusted()) }
}

/// Whether macOS lets the app record the screen and control the computer. Automation (System Events) cannot be read
/// without asking, so it is not here.
#[tauri::command]
pub fn computer_permissions() -> Value {
    #[cfg(target_os = "macos")]
    let (screen, accessibility) = granted();
    #[cfg(not(target_os = "macos"))]
    let (screen, accessibility) = (false, false);
    json!({ "screen": screen, "accessibility": accessibility })
}

fn pane_url(pane: &str) -> Option<&'static str> {
    match pane {
        "screen" => Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"),
        "accessibility" => Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"),
        _ => None,
    }
}

/// System Settings at one privacy pane, where the person grants or takes back the permission.
#[tauri::command]
pub fn open_privacy_pane(pane: String) -> Result<(), String> {
    let url = pane_url(&pane).ok_or("no such pane")?;
    if cfg!(not(target_os = "macos")) { return Err("computer use works on macOS only for now".into()) }
    Command::new("/usr/bin/open").arg(url).status().map_err(|e| e.to_string())?;
    Ok(())
}

/// The stop: kill the computer-use server of one chat, or of every chat (None), and turn the switch off.
/// Returns how many chats it stopped.
#[tauri::command]
pub fn stop_computer(id: Option<String>) -> Result<usize, String> {
    stop_in(&chats_root(), id.as_deref())
}

pub(crate) fn stop_in(root: &Path, id: Option<&str>) -> Result<usize, String> {
    let dirs: Vec<PathBuf> = match id {
        Some(i) => vec![chat_dir(root, i)?],
        None => fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).collect(),
    };
    let mut n = 0;
    for dir in dirs {
        let Some(meta) = read_json(&dir.join("meta.json")) else { continue };
        let on = meta["computer"]["on"].as_bool().unwrap_or(false);
        let killed = stop_server(&dir);
        let _ = fs::remove_file(dir.join("computer-ok"));
        if on {
            update_meta(&dir, |m| {
                if let Some(c) = m.get_mut("computer").and_then(Value::as_object_mut) {
                    c.insert("on".into(), json!(false));
                }
            })?;
        }
        n += usize::from(on || killed);
    }
    Ok(n)
}

/// Kill a chat's computer-use server, only while its pid is still that server. True when one was running.
fn stop_server(dir: &Path) -> bool {
    let file = dir.join("computer.pid");
    let Some(pid) = read_pid(&file).filter(|&p| server_alive(p)) else { return false };
    #[cfg(not(unix))]
    let _ = pid;   // computer use is macOS-only: no server runs here
    #[cfg(unix)]
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        unsafe { libc::kill(pid, signal) };
        std::thread::sleep(std::time::Duration::from_millis(200));
        if !server_alive(pid) {
            break;
        }
    }
    let _ = fs::remove_file(file);
    true
}

fn server_alive(pid: i32) -> bool {
    #[cfg(unix)]
    if pid <= 1 || unsafe { libc::kill(pid, 0) } != 0 {
        return false;
    }
    Command::new("ps").args(["-p", &pid.to_string(), "-o", "command="]).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("mac_mcp.py"))
        .unwrap_or(false)
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn only_the_two_privacy_panes_open() {
        assert!(pane_url("screen").unwrap().ends_with("Privacy_ScreenCapture"));
        assert!(pane_url("accessibility").unwrap().ends_with("Privacy_Accessibility"));
        assert!(pane_url("x-apple.systempreferences:other").is_none());
        let p = computer_permissions();
        assert!(p["screen"].is_boolean() && p["accessibility"].is_boolean(), "{p}");
    }

    use super::*;

    fn chat(name: &str, meta: Value) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("practorum-computer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("ab12")).unwrap();
        fs::write(root.join("ab12/meta.json"), meta.to_string()).unwrap();
        let state = root.join("state");
        fs::create_dir_all(&state).unwrap();
        (root, state)
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn elsewhere_it_never_turns_on_and_says_why() {
        let (root, state) = chat("off", json!({"id": "ab12", "cwd": ""}));
        assert!(set_in(&root, &state, "ab12", true, vec!["Notes".into()]).unwrap_err().contains("macOS only"));
        assert_eq!(set_in(&root, &state, "ab12", false, vec![]).unwrap(), json!({"on": false, "apps": []}));
        assert!(open_privacy_pane("screen".into()).unwrap_err().contains("macOS only"));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn it_is_off_until_turned_on_and_never_for_a_denied_app_or_an_untrusted_folder() {
        let (root, state) = chat("set", json!({"id": "ab12", "cwd": ""}));
        let c = set_in(&root, &state, "ab12", true, vec![" Safari ".into(), "safari".into(), "Notes".into()]).unwrap();
        assert_eq!(c, json!({"on": true, "apps": ["Safari", "Notes"]}));
        assert_eq!(read_json(&root.join("ab12/meta.json")).unwrap()["computer"], c);
        for bad in ["Terminal", "1Password 7", "practorum.app", "System Settings", "/Applications/X.app"] {
            assert!(set_in(&root, &state, "ab12", true, vec![bad.into()]).is_err(), "{bad}");
        }
        // a list saved before the app came on the never list: switching off drops it, switching on still says why
        let old = || vec!["Shortcuts".into(), "com.apple.shortcuts".into(), "Notes".into()];
        assert_eq!(set_in(&root, &state, "ab12", false, old()).unwrap(), json!({"on": false, "apps": ["Shortcuts", "Notes"]}));
        assert!(set_in(&root, &state, "ab12", true, old()).unwrap_err().contains("deny list"));
        fs::write(root.join("ab12/computer-ok"), "").unwrap();
        set_in(&root, &state, "ab12", true, vec!["Notes".into()]).unwrap();
        assert!(!root.join("ab12/computer-ok").exists(), "a change ends allow-for-this-session");
        // an untrusted chat or folder: never on; a folder nobody decided on asks first
        fs::write(root.join("ab12/meta.json"), json!({"id": "ab12", "cwd": "", "untrusted": true}).to_string()).unwrap();
        assert!(set_in(&root, &state, "ab12", true, vec![]).unwrap_err().contains("not trusted"));
        assert!(set_in(&root, &state, "ab12", false, vec![]).is_ok(), "turning it off always works");
        let folder = root.join("repo");
        fs::create_dir_all(&folder).unwrap();
        fs::write(root.join("ab12/meta.json"), json!({"id": "ab12", "cwd": folder}).to_string()).unwrap();
        assert!(set_in(&root, &state, "ab12", true, vec![]).unwrap_err().starts_with(permissions::ASK));
        let mut trusted = serde_json::Map::new();
        trusted.insert(folder.canonicalize().unwrap().to_string_lossy().into_owned(), json!(false));
        fs::write(state.join("trusted.json"), Value::Object(trusted).to_string()).unwrap();
        assert!(set_in(&root, &state, "ab12", true, vec![]).unwrap_err().contains("not trusted"));
        assert!(set_in(&root, &state, "../x", true, vec![]).is_err());
    }

    #[test]
    fn the_stop_kills_only_a_computer_use_server_and_turns_the_switch_off() {
        let (root, _) = chat("stop", json!({"id": "ab12", "computer": {"on": true, "apps": ["Notes"]}}));
        // a stand-in for the server: a process whose command line names mac_mcp.py
        let mut child = Command::new("python3").args(["-c", "import time; time.sleep(30)", "mac_mcp.py"]).spawn().unwrap();
        fs::write(root.join("ab12/computer.pid"), child.id().to_string()).unwrap();
        fs::write(root.join("ab12/computer-ok"), "").unwrap();
        let alive = (0..50).any(|_| { std::thread::sleep(std::time::Duration::from_millis(20)); server_alive(child.id() as i32) });
        assert!(alive);
        assert_eq!(stop_in(&root, None).unwrap(), 1);
        assert!(child.wait().is_ok());
        assert!(!root.join("ab12/computer.pid").exists() && !root.join("ab12/computer-ok").exists());
        assert_eq!(read_json(&root.join("ab12/meta.json")).unwrap()["computer"], json!({"on": false, "apps": ["Notes"]}));
        // a pid that is not such a server is never signalled
        let mut other = Command::new("sleep").arg("30").spawn().unwrap();
        fs::write(root.join("ab12/computer.pid"), other.id().to_string()).unwrap();
        assert_eq!(stop_in(&root, Some("ab12")).unwrap(), 0);
        assert!(other.try_wait().unwrap().is_none());
        let _ = other.kill();
        let _ = other.wait();
    }
}
