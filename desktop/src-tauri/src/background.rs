// Loops and goals while the app is closed: an opt-in launch agent (Settings › Chats) runs this app's binary with
// `--tick-loops` every minute. That run skips the window, sends what is due once (loops::tick, the app's own ticker)
// and exits; while the app is open it does nothing, because the app holds `<state>/app.lock` and ticks by itself.
// On Linux the same run is a systemd user timer and service (`set_systemd`). On Windows loops and goals run only while
// the app is open (the engine's own automations too: the app keeps WSL running meanwhile, lib.rs keep_wsl_up).
#![cfg_attr(windows, allow(dead_code))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use crate::grants::NoGrants as _;

pub const LABEL: &str = "dev.practorum.desktop.loops";
pub const FLAG: &str = "--tick-loops";
const EVERY: u32 = 60;

fn agents_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") { return home.join("Library/LaunchAgents") }
    std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from).join("systemd/user")
}

/// Whether loops keep running while the app is closed (the launch agent, or the systemd timer, is installed).
#[tauri::command]
pub fn background_loops() -> bool {
    if cfg!(windows) { return false }
    agents_dir().join(format!("{LABEL}.{}", if cfg!(target_os = "macos") { "plist" } else { "timer" })).is_file()
}

/// Turn the launch agent on or off. `home`: the engine location set in Settings, so closed-app turns run the same engine.
#[tauri::command(async)]
pub fn set_background_loops(on: bool, home: Option<String>) -> Result<bool, String> {
    crate::engine_home_of(home.clone())?;   // the launch agent keeps it: only Settings' own engine location
    let home = home.filter(|_| !crate::managed::on());   // and none where a company sets the limits, as in engine_home_of
    if cfg!(windows) && on { return Err("on Windows, loops and goals run only while Practorum is open".into()) }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    return set_in(&agents_dir(), Path::new("/bin/launchctl"), &exe, unsafe { libc::getuid() }, on, home.as_deref().unwrap_or(""));
    #[cfg(windows)]
    return { let _ = exe; Ok(false) };
    #[cfg(target_os = "linux")]
    set_systemd(&agents_dir(), Path::new("systemctl"), &exe, on, home.as_deref().unwrap_or(""))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn plist(exe: &Path, home: &str, log: &Path) -> String {
    // launchd hands the job none of the app's environment: a state folder of its own goes along
    let state = std::env::var("PRACTORUM_STATE").unwrap_or_default();
    let vars: String = [("PRACTORUM_HOME", home), ("PRACTORUM_STATE", state.as_str())].iter().filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("<key>{k}</key><string>{}</string>", xml(v))).collect();
    let env = if vars.is_empty() { vars } else { format!("  <key>EnvironmentVariables</key>\n  <dict>{vars}</dict>\n") };
    format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>{FLAG}</string></array>
  <key>StartInterval</key><integer>{EVERY}</integer>
  <key>ProcessType</key><string>Background</string>
  <key>AbandonProcessGroup</key><true/>
{env}  <key>StandardErrorPath</key><string>{}</string>
</dict>
</plist>
"#, xml(&exe.to_string_lossy()), xml(&log.to_string_lossy()))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn set_in(dir: &Path, launchctl: &Path, exe: &Path, uid: u32, on: bool, home: &str) -> Result<bool, String> {
    let file = dir.join(format!("{LABEL}.plist"));
    let ctl = |args: &[&str]| Command::new(launchctl).args(args).output().map_err(|e| format!("launchctl: {e}"));
    // the old one goes first (a changed engine location replaces it); it is fine when none was there
    let _ = ctl(&["bootout", &format!("gui/{uid}/{LABEL}")]);
    if !on {
        if file.exists() {
            fs::remove_file(&file).map_err(|e| e.to_string())?;
        }
        return Ok(false);
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let log = super::state_dir().join("loops-helper.log");
    fs::write(&file, plist(exe, home, &log)).map_err(|e| e.to_string())?;
    let out = ctl(&["bootstrap", &format!("gui/{uid}"), &file.to_string_lossy()])?;
    if !out.status.success() {
        let _ = fs::remove_file(&file);
        return Err(format!("launchctl could not start it: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(true)
}

// the launchd half is unused on Linux and the systemd half on macOS; both stay built so their tests run everywhere
/// A value in a systemd unit, quoted: `%` specifiers off, and `$` variables off in an Exec line.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn unit_quote(s: &str, exec: bool) -> Result<String, String> {
    if s.contains(['\n', '\r']) { return Err("a line break cannot go in a systemd unit".into()) }
    let q = s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%");
    Ok(format!("\"{}\"", if exec { q.replace('$', "$$") } else { q }))
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
const TIMER: &str = "[Unit]\nDescription=Practorum loops and goals while the app is closed\n\n[Timer]\nOnActiveSec=60\nOnUnitActiveSec=60\nAccuracySec=5\n\n[Install]\nWantedBy=timers.target\n";

/// Linux: the tick as a systemd user service, started every minute by its timer (a tick still running is not started
/// twice, as with launchd). KillMode=process: the engines a tick starts outlive it, as AbandonProcessGroup does.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn set_systemd(dir: &Path, systemctl: &Path, exe: &Path, on: bool, home: &str) -> Result<bool, String> {
    let (timer, service) = (dir.join(format!("{LABEL}.timer")), dir.join(format!("{LABEL}.service")));
    let ctl = |args: &[&str]| Command::new(systemctl).arg("--user").args(args).no_grants().output().map_err(|e| format!("systemctl: {e}"));
    let remove = || -> Result<(), String> {
        for f in [&timer, &service] { if f.exists() { fs::remove_file(f).map_err(|e| e.to_string())? } }
        Ok(())
    };
    let _ = ctl(&["disable", "--now", &format!("{LABEL}.timer")]);
    if !on {
        remove()?;
        let _ = ctl(&["daemon-reload"]);
        return Ok(false);
    }
    // systemd hands the job none of the app's environment either (see `plist`)
    let state = std::env::var("PRACTORUM_STATE").unwrap_or_default();
    let mut env = String::new();
    for (k, v) in [("PRACTORUM_HOME", home), ("PRACTORUM_STATE", state.as_str())] {
        if !v.is_empty() { env += &format!("Environment={}\n", unit_quote(&format!("{k}={v}"), false)?) }
    }
    let log = super::state_dir().join("loops-helper.log");
    let unit = format!("[Unit]\nDescription=Practorum loops tick\n\n[Service]\nExecStart={} {FLAG}\n{env}KillMode=process\nStandardError=append:{}\n",
        unit_quote(&exe.to_string_lossy(), true)?, log.to_string_lossy().replace('%', "%%"));
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    fs::write(&service, unit).map_err(|e| e.to_string())?;
    fs::write(&timer, TIMER).map_err(|e| e.to_string())?;
    let mut out = ctl(&["daemon-reload"])?;
    if out.status.success() { out = ctl(&["enable", "--now", &format!("{LABEL}.timer")])? }
    if !out.status.success() {
        let _ = remove();
        return Err(format!("systemd could not start it: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(true)
}

/// The app's lock: held while the app runs, and by a closed-app tick while it ticks, so only one of them ticks.
/// `wait`: until the holder lets go (the app, for a tick under way). None: no lock (the app runs anyway).
pub(crate) fn hold_app_lock(state: &Path, wait: bool) -> Option<fs::File> {
    let _ = fs::create_dir_all(state);
    let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(state.join("app.lock")).ok()?;
    // std's lock is flock on macOS and Linux, as the engine takes it
    (if wait { f.lock().is_ok() } else { f.try_lock().is_ok() }).then_some(f)
}

/// Whether the app runs now (another process holds its lock).
#[cfg(test)]
fn app_running(state: &Path) -> bool {
    hold_app_lock(state, false).is_none()
}

/// One tick while the app is closed (the launch agent's run): `setup` (the login shell's environment), then what is due
/// is sent, then it exits. The lock is held throughout, so an app that starts meanwhile waits for it before it ticks;
/// while the app runs, nothing happens at all.
pub fn tick_closed(state: &Path, setup: impl FnOnce()) {
    let Some(_lock) = hold_app_lock(state, false) else { return };
    setup();
    super::loops::tick_once();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("practorum-bg-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    // a stand-in launchctl that writes what it was asked; `fail` makes bootstrap fail
    fn fake_launchctl(dir: &Path, fail: bool) -> (PathBuf, PathBuf) {
        let (exe, log) = (dir.join("launchctl"), dir.join("calls.txt"));
        let rc = if fail { "case \"$1\" in bootstrap) echo 'Bootstrap failed: 5' >&2; exit 5;; esac" } else { "" };
        fs::write(&exe, format!("#!/bin/sh\necho \"$@\" >> '{}'\n{rc}\nexit 0\n", log.display())).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        // a process another test forks may hold the new file open for a moment, and Linux does not run it until then
        assert!((0..100).any(|_| Command::new(&exe).output().is_ok() || { std::thread::sleep(std::time::Duration::from_millis(20)); false }));
        fs::remove_file(&log).unwrap();
        (exe, log)
    }

    #[test]
    fn turning_it_on_installs_the_agent_and_off_removes_it() {
        let d = tmp("onoff");
        let (ctl, calls) = fake_launchctl(&d, false);
        let agents = d.join("LaunchAgents");
        let file = agents.join(format!("{LABEL}.plist"));
        assert!(set_in(&agents, &ctl, Path::new("/Apps/practorum & co/practorum"), 501, true, "/eng").unwrap());
        let p = fs::read_to_string(&file).unwrap();
        assert!(p.contains("<string>/Apps/practorum &amp; co/practorum</string><string>--tick-loops</string>"), "{p}");
        assert!(p.contains("<key>StartInterval</key><integer>60</integer>") && p.contains("<key>AbandonProcessGroup</key><true/>"));
        assert!(p.contains("<key>PRACTORUM_HOME</key><string>/eng</string>"));
        let log = fs::read_to_string(&calls).unwrap();
        assert_eq!(log.lines().collect::<Vec<_>>(), [format!("bootout gui/501/{LABEL}"), format!("bootstrap gui/501 {}", file.display())]);
        assert!(!set_in(&agents, &ctl, Path::new("/x"), 501, false, "").unwrap());
        assert!(!file.exists());
        assert!(fs::read_to_string(&calls).unwrap().lines().last().unwrap().starts_with("bootout gui/501/"));
        set_in(&agents, &ctl, Path::new("/x"), 501, true, "").unwrap();
        assert!(!fs::read_to_string(&file).unwrap().contains("PRACTORUM_HOME"), "no engine location: no environment");
    }

    #[test]
    fn a_failed_start_leaves_nothing_installed() {
        let d = tmp("fail");
        let (ctl, _) = fake_launchctl(&d, true);
        let agents = d.join("LaunchAgents");
        let e = set_in(&agents, &ctl, Path::new("/x"), 501, true, "").unwrap_err();
        assert!(e.contains("Bootstrap failed"), "{e}");
        assert!(!agents.join(format!("{LABEL}.plist")).exists());
    }

    #[test]
    fn on_linux_a_systemd_timer_runs_the_tick_and_off_removes_it() {
        let d = tmp("systemd");
        let (ctl, calls) = fake_launchctl(&d, false);   // the stand-in answers to any name
        let units = d.join("user");
        assert!(set_systemd(&units, &ctl, Path::new("/opt/Prac $x/practorum"), true, "/eng 100%").unwrap());
        let svc = fs::read_to_string(units.join(format!("{LABEL}.service"))).unwrap();
        assert!(svc.contains("ExecStart=\"/opt/Prac $$x/practorum\" --tick-loops\n"), "{svc}");
        assert!(svc.contains("Environment=\"PRACTORUM_HOME=/eng 100%%\"\n") && svc.contains("KillMode=process"), "{svc}");
        assert!(fs::read_to_string(units.join(format!("{LABEL}.timer"))).unwrap().contains("OnUnitActiveSec=60"));
        let timer = format!("{LABEL}.timer");
        assert_eq!(fs::read_to_string(&calls).unwrap().lines().collect::<Vec<_>>(),
                   [format!("--user disable --now {timer}"), "--user daemon-reload".into(), format!("--user enable --now {timer}")]);
        assert!(!set_systemd(&units, &ctl, Path::new("/x"), false, "").unwrap());
        assert!(!units.join(format!("{LABEL}.service")).exists() && !units.join(&timer).exists());
        assert!(set_systemd(&units, &ctl, Path::new("/x\ny"), true, "").is_err(), "a line break would add a directive");
    }

    #[test]
    fn a_closed_app_tick_waits_while_the_app_holds_its_lock() {
        let state = tmp("lock");
        assert!(!app_running(&state), "nobody holds it");
        // a process another test forks may share an open lock file until it execs (it closes there): retry a moment
        let soon = |f: &dyn Fn() -> bool| (0..100).any(|_| { if f() { return true } std::thread::sleep(std::time::Duration::from_millis(20)); false });
        let held = std::cell::RefCell::new(None);
        assert!(soon(&|| { *held.borrow_mut() = hold_app_lock(&state, false); held.borrow().is_some() }));
        assert!(app_running(&state), "the app runs: it ticks by itself");
        held.borrow_mut().take();
        assert!(soon(&|| !app_running(&state)), "released when the app quits");
    }

    #[test]
    fn the_app_waits_for_a_closed_app_tick_under_way_before_it_ticks() {
        let state = tmp("wait");
        let tick = (0..100).find_map(|_| hold_app_lock(&state, false).or_else(|| { std::thread::sleep(std::time::Duration::from_millis(20)); None })).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let s = state.clone();
        std::thread::spawn(move || tx.send(hold_app_lock(&s, true).is_some()).unwrap());
        assert!(rx.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "the tick still holds it");
        drop(tick);
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(true), "then the app has it");
    }

    #[test]
    fn a_closed_app_tick_while_the_app_runs_does_nothing_not_even_its_setup() {
        let state = tmp("setup");
        let _app = (0..100).find_map(|_| hold_app_lock(&state, false).or_else(|| { std::thread::sleep(std::time::Duration::from_millis(20)); None })).unwrap();
        tick_closed(&state, || panic!("the login shell ran while the app is open"));
    }
}
