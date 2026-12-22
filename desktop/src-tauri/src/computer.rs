// Computer use: a chat's switch and app list, and the stop. Off by default; never on in a folder that is not trusted.
// The switch and the list are kept twice: in the chat's file, and in the app's own copy of what the user confirmed here. The
// copy is what counts (desk), and it keeps the names when the switch goes off; the file, which an agent can write, can only
// take away from it.

use std::fs;
use std::io::ErrorKind::{NotADirectory, NotFound};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::chat_tools::update_meta;
use super::desk::{self, system::{never, System}};
use super::{chat_dir, chats_root, permissions, read_json, state_dir};

pub(crate) const MAX_APPS: usize = 20;

/// `app` is what the user typed: a name or an id.
pub(crate) fn denied(app: &str) -> bool {
    !app.is_empty() && never(System::here(), app, app)
}

/// An app's name as the user typed it, on one line.
pub(crate) fn app_name(a: &str) -> Result<String, String> {
    let a = a.split_whitespace().collect::<Vec<_>>().join(" ");
    if a.len() > 64 || a.contains('/') || a.chars().any(char::is_control) { Err(format!("{a:?} is not an app name")) } else { Ok(a) }
}

/// Turn computer use on or off for a chat and set the apps it may operate. Any change ends every yes the user gave.
/// `shared`: as `desk_confirmed` gave it, when the window showed a list that is not the chat's own; on counts only for that one.
#[tauri::command(async)]
pub fn set_chat_computer(id: String, on: bool, apps: Vec<String>, shared: Option<Value>) -> Result<Value, String> {
    let offs = desk::offs();
    // off counts first, whatever happens to the chat's file; on counts only once that file took it
    let off = if on { Ok(()) } else { desk::switched_off(&id, false) };
    let apps = desk::rules::own_list(&id, shared.as_ref()).unwrap_or(apps);
    let c = set_in(&chats_root(), &state_dir(), &id, on, apps)?;
    let names: Vec<String> = c["apps"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
    desk::saved(&id, on, &names, offs, shared.as_ref())?;
    off.map(|()| c)
}

pub(crate) fn set_in(root: &Path, state: &Path, id: &str, on: bool, apps: Vec<String>) -> Result<Value, String> {
    let dir = chat_dir(root, id)?;
    let meta = read_json(&dir.join("meta.json")).ok_or("no such chat")?;
    let mut list: Vec<String> = Vec::new();
    for a in apps {
        let a = app_name(&a)?;
        if a.is_empty() || list.iter().any(|x| x.eq_ignore_ascii_case(&a)) {
            continue;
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
        if desk::about().is_none() { return Err(format!("computer use does not work on {} yet", System::here().name())) }
        let was = meta["untrusted"].as_bool().unwrap_or(false);
        if permissions::chat_untrusted_in(state, meta["cwd"].as_str().unwrap_or(""), was)? {
            return Err(format!("this chat's folder is not trusted, so the agent may not use this {}", System::here().computer()));
        }
    }
    let c = json!({ "on": on, "apps": list });
    update_meta(&dir, |m| { m.insert("computer".into(), c.clone()); })?;
    Ok(c)
}

/// What computer use can do on this computer, for its dialog: `available` (there is a driver), `mouse` (an agent can get it),
/// `limited` (what does not work on this system) and `missing` (what the user must do first), each a sentence.
#[tauri::command(async)]
pub fn computer_here() -> Value {
    here(System::here(), desk::about())
}

fn here(sys: System, about: Option<desk::driver::About>) -> Value {
    let missing = about.as_ref().map_or_else(|| vec![format!("Computer use does not work on {} yet.", sys.name())], |a| a.missing.clone());
    json!({ "available": about.is_some(), "mouse": about.is_some_and(|a| a.mouse), "limited": sys.limits(), "missing": missing })
}

/// Wayland: the user chooses, in the picker of the desktop, the window of an app that its agent gets pictures of. Gives one of them.
#[tauri::command(async)]
pub fn pick_window(window: tauri::Window, chat: String, app: String) -> Result<String, String> {
    let most = window.available_monitors().unwrap_or_default().iter().map(|m| m.scale_factor()).fold(1.0, f64::max);
    desk::choose_window(&chat, &app, most).map(|jpeg| super::run_settings::base64(&jpeg))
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

/// Whether macOS lets the app record the screen and control the computer.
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
    if cfg!(not(target_os = "macos")) { return Err("these permissions are there on macOS only".into()) }
    Command::new("/usr/bin/open").arg(url).status().map_err(|e| e.to_string())?;
    Ok(())
}

/// The stop for one chat, or for every chat (None): its agent does nothing more in other apps, and the switch is off in
/// both places. Returns how many chats it stopped.
#[tauri::command(async)]
pub fn stop_computer(id: Option<String>) -> Result<usize, String> {
    // the app's own state first: it alone decides what an agent may do, and an agent may have moved its folder away
    let off = desk::stop(id.as_deref());
    both(off, stop_in(&chats_root(), id.as_deref()))
}

/// The stop in the app's own state and in the chats' files, as one answer.
fn both(app: Result<usize, String>, files: Result<usize, String>) -> Result<usize, String> {
    match (app, files) {
        (Ok(a), Ok(b)) => Ok(a.max(b)),
        (Err(a), Err(b)) => Err(format!("{a}\n{b}")),
        (Err(e), _) | (_, Err(e)) => Err(e),
    }
}

/// What of the stop may take time, all chats at once: a chat's file that something holds.
const STOP: Duration = Duration::from_millis(800);

pub(crate) fn stop_in(root: &Path, id: Option<&str>) -> Result<usize, String> {
    let until = Instant::now() + STOP;
    let dirs: Vec<PathBuf> = match id {
        Some(i) => vec![chat_dir(root, i)?],
        None => fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).collect(),
    };
    let (send, done) = channel();
    let mut started = 0;
    for dir in dirs {
        let meta = desk::read_meta(&dir);
        let on = match &meta {
            Some(m) => m["computer"]["on"] == true,
            // a file that is there and cannot be read counts as on
            None => !fs::symlink_metadata(dir.join("meta.json")).is_err_and(|e| matches!(e.kind(), NotFound | NotADirectory)),
        };
        if !on {
            continue;
        }
        started += 1;
        let send = send.clone();
        std::thread::spawn(move || {
            let off = update_meta(&dir, |m| {
                if let Some(c) = m.get_mut("computer").and_then(Value::as_object_mut) {
                    c.insert("on".into(), json!(false));
                }
            });
            let off = off.map_err(|e| if meta.is_some() { e } else {
                format!("Stopped, but the file of the chat {} could not be read, so its switch may still be on", dir.file_name().unwrap_or_default().display())
            });
            let _ = send.send(off);
        });
    }
    let (mut n, mut late, mut errors) = (0, 0, vec![]);
    for _ in 0..started {
        match done.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Ok(())) => n += 1,
            Ok(Err(e)) => errors.push(e),
            Err(_) => late += 1,
        }
    }
    if late > 0 {
        errors.push(format!("Stopped, but the switch of {late} chat(s) could not be turned off yet"));
    }
    if errors.is_empty() { Ok(n) } else { Err(errors.join("\n")) }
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

    #[test]
    fn here_says_what_works_on_this_system_and_what_the_user_must_do() {
        let about = desk::driver::About { look: true, act: true, mouse: false, missing: vec!["Turn on the bus.".into()] };
        assert_eq!(here(System::Windows, Some(about)), json!({ "available": true, "mouse": false, "limited": System::Windows.limits(), "missing": ["Turn on the bus."] }));
        assert_eq!(here(System::X11, None), json!({ "available": false, "mouse": false, "limited": System::X11.limits(), "missing": ["Computer use does not work on Linux yet."] }));
    }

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
    fn elsewhere_it_turns_on_only_where_there_is_a_driver_and_says_why_not() {
        let (root, state) = chat("off", json!({"id": "ab12", "cwd": ""}));
        let r = set_in(&root, &state, "ab12", true, vec!["Notes".into()]);
        match desk::about() {
            None => assert!(r.unwrap_err().contains(&format!("not work on {}", System::here().name()))),
            Some(_) => assert_eq!(r.unwrap(), json!({"on": true, "apps": ["Notes"]})),
        }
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
    fn the_stop_does_not_wait_for_a_chat_whose_file_is_held() {
        let (root, _) = chat("held", json!({"id": "ab12", "computer": {"on": true, "apps": []}}));
        let held = fs::File::open(root.join("ab12")).unwrap();
        held.lock().unwrap();
        let t = Instant::now();
        assert!(stop_in(&root, None).unwrap_err().contains("could not be turned off"));
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        held.unlock().unwrap();
    }

    #[test]
    fn the_stop_names_every_chat_that_did_not_stop_whole() {
        let on = json!({"id": "ab12", "computer": {"on": true, "apps": []}});
        let (root, _) = chat("two", on.clone());
        for id in ["cd34", "ef56"] {
            fs::create_dir_all(root.join(id)).unwrap();
            fs::write(root.join(id).join("meta.json"), "{").unwrap();
        }
        let held = fs::File::open(root.join("ab12")).unwrap();
        held.lock().unwrap();
        let t = stop_in(&root, None).unwrap_err();
        held.unlock().unwrap();
        for what in ["cd34", "ef56", "could not be turned off"] {
            assert_eq!(t.matches(what).count(), 1, "{what}: {t}");
        }
    }

    #[test]
    fn the_stop_reaches_a_chat_whose_file_cannot_be_read() {
        let (root, _) = chat("odd", json!({}));
        let file = root.join("ab12/meta.json");
        let on = json!({"id": "ab12", "computer": {"on": true, "apps": []}});
        let secret = root.join("secret.json");
        fs::write(&secret, on.to_string()).unwrap();
        let large = json!({"id": "ab12", "pad": "x".repeat(5 << 20), "computer": {"on": true, "apps": []}});
        for what in ["link", "broken", "large", "none"] {
            let _ = fs::remove_file(&file);
            match what {
                "link" => std::os::unix::fs::symlink(&secret, &file).unwrap(),
                "broken" => fs::write(&file, "{").unwrap(),
                "large" => fs::write(&file, large.to_string()).unwrap(),
                _ => {}
            }
            let r = stop_in(&root, Some("ab12"));
            match what {
                "link" | "broken" => assert!(r.unwrap_err().contains("could not be read"), "{what}"),
                "large" => {
                    // a busy computer may need more than STOP for this file: the stop says so and goes on
                    assert!(r.as_ref().map_or_else(|e| e.contains("could not be turned off yet"), |n| *n == 1), "{r:?}");
                    let off = || read_json(&file).filter(|m| m["computer"]["on"] == false);
                    let m = (0..200).find_map(|_| off().or_else(|| { std::thread::sleep(Duration::from_millis(50)); None })).unwrap();
                    assert!(m["computer"]["on"] == false && m["pad"] == large["pad"], "switched off, and nothing lost");
                }
                _ => assert_eq!(r, Ok(0)),
            }
        }
        assert!(fs::read_to_string(&secret).unwrap().contains("true"), "nothing is written through the link");
    }

    #[test]
    fn a_stop_counts_what_either_place_had_on_and_tells_both_errors() {
        let e = |s: &str| Err(s.to_string());
        for (app, files, want) in [(Ok(1), Ok(0), Ok(1)), (Ok(0), Ok(2), Ok(2)), (Ok(0), Ok(0), Ok(0)), (e("a"), Ok(1), e("a")),
                                   (Ok(1), e("b"), e("b")), (e("a"), e("b"), e("a\nb"))] {
            assert_eq!(both(app, files), want);
        }
    }

    #[test]
    fn the_stop_turns_the_switch_off_and_counts_the_chats_that_were_on() {
        let (root, _) = chat("stop", json!({"id": "ab12", "computer": {"on": true, "apps": ["Notes"]}}));
        assert_eq!(stop_in(&root, None).unwrap(), 1);
        assert_eq!(read_json(&root.join("ab12/meta.json")).unwrap()["computer"], json!({"on": false, "apps": ["Notes"]}));
        assert_eq!(stop_in(&root, Some("ab12")).unwrap(), 0);
    }
}
