// Practorum desktop — Rust core.
// Drives the Practorum engine (a local Python package) and reads a run's files.
// The screen is web (served from ../src); all orchestration lives here in Rust.

use std::fs;
use std::io::Write as _;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use crate::grants::NoGrants as _;
use std::process::Command;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

mod chat_tools;
mod computer;
mod connectors;
mod desk;
mod diagnostics;
mod files;
mod inbox;
mod intake;
mod keychain;
mod migrate;
mod loops;
mod menu;
mod merges;
mod organize;
mod permissions;
mod plugins;
mod projects;
mod providers;
mod readiness;
mod reviews;
mod run_settings;
mod secrets;
mod shell;
mod stats;
mod tray;
mod skills;
mod voice;
mod watch;
mod tracks;
mod wiki;
mod worktrees;
mod ws;
mod wsl;
mod pty;
mod preview;
// Waves built side by side add their modules and commands each in its own block below, so their merges do not clash.
// wave 2 frame: its own modules
// end of wave 2 frame
// wave 2 palette: its own modules
// end of wave 2 palette
// wave 2 looks: its own modules
mod fonts;
// end of wave 2 looks
// wave 2 mac: its own modules
mod mac;
// end of wave 2 mac
// wave 3: its own modules
mod browser;
mod dialogs;
mod open_in;
mod ports;
// end of wave 3
// wave 4: its own modules
mod audit;
mod awake;
mod chat_compact;
mod doc_comments;
mod unread;
// end of wave 4
// wave 5: its own modules
mod autos;
mod diffs;
mod gitx;
mod grants;
// end of wave 5
// wave 6: its own modules
mod attach;
mod hooks;
mod model_fallback;
mod rule_defaults;
mod run_secrets;
mod sandbox_settings;
mod secretscan;
// end of wave 6
// wave 7: its own modules
// end of wave 7
// wave 8-sessions: its own modules
mod chat_tree;
mod chat_import;
mod chat_note;
// end of wave 8-sessions
// wave 8-tools: its own modules
mod held_comments;
// end of wave 8-tools
// wave 8-gitlab: its own modules
mod codehost;
// end of wave 8-gitlab
// wave 9-shell: its own modules
// end of wave 9-shell
// wave 9-browser-safety: its own modules
// end of wave 9-browser-safety
// wave 14-review: its own modules
mod gitlab_review;
// end of wave 14-review
// wave 11-design: its own modules
mod files_tree;
// end of wave 11-design
// wave 13-browser: its own modules
mod preview_cookies;
mod cookie_import;
mod gen_docs;
mod app_links;
// end of wave 13-browser
// wave 12-chat: its own modules
mod background;
mod charts;
// end of wave 12-chat
// audit D4: its own modules
mod artifacts;
// end of audit D4
// paid features: its own modules
mod account;
mod managed;
mod relay;
mod triggers;
mod team;
mod sync;
mod telemetry;
// end of paid features

/// The engine copy inside the app (Contents/Resources/engine), set once at startup. Unset in dev builds.
static BUNDLED_HOME: OnceLock<PathBuf> = OnceLock::new();
static APP_LOCK: OnceLock<fs::File> = OnceLock::new();   // wave 12-chat: held while the app runs (background.rs)

/// The Python that runs the engine: the app's own copy next to its engine (`<resources>/python`, release builds),
/// else the first `python3` on PATH (dev builds, or an app built without it).
pub(crate) fn python() -> PathBuf {
    BUNDLED_HOME.get().and_then(|h| bundled_python(h)).unwrap_or_else(|| PathBuf::from("python3"))
}

/// `<resources>/python/bin/python3` beside the engine copy `<resources>/engine`, if the build has it.
fn bundled_python(engine: &Path) -> Option<PathBuf> {
    Some(engine.with_file_name("python").join("bin").join("python3")).filter(|p| p.is_file())
}

/// The engine copy of the installed app whose program is `exe`, for a process without a window (Tauri's resource folder
/// needs its app): Contents/Resources on macOS, /usr/lib/Practorum for a Linux package.
fn engine_beside(exe: &Path) -> Option<PathBuf> {
    let top = exe.parent()?.parent()?;
    ["Resources/engine", "lib/Practorum/engine"].iter().map(|d| top.join(d)).find(|d| d.join("practorum").join("cli.py").exists())
}

/// Where the Practorum Python package lives when Settings gives no location (callers apply that first).
fn practorum_home() -> PathBuf {
    // a company's settings count only in the engine that came with the app (managed.rs)
    pick_home(None, std::env::var_os("PRACTORUM_HOME").filter(|_| !managed::on()).map(PathBuf::from), BUNDLED_HOME.get().cloned(), checkout_home)
}

/// Refusal for an engine location that is not the one in Settings (the UI translates it: lib/errors.ts).
pub(crate) const ENGINE_NOT_SET: &str = "this engine location is not the one set in Settings";

/// The engine a command runs, from the `home_override` the webview sends. A release build takes none (the default
/// one) or Settings' own location only (set_engine_home); a debug build and the tests take any folder.
fn engine_home_of(home_override: Option<String>) -> Result<PathBuf, String> {
    engine_home_in(home_override.filter(|_| !managed::on()), &tracks::engine_home(), !cfg!(debug_assertions))
}

fn engine_home_in(home_override: Option<String>, configured: &str, release: bool) -> Result<PathBuf, String> {
    match home_override.filter(|s| !s.is_empty()) {
        None => Ok(practorum_home()),
        Some(h) if !release || h == configured => Ok(PathBuf::from(h)),
        Some(_) => Err(ENGINE_NOT_SET.into()),
    }
}

/// Engine home, first that is set: Settings → PRACTORUM_HOME → the app's own copy → a source checkout.
fn pick_home(setting: Option<String>, env: Option<PathBuf>, bundled: Option<PathBuf>,
             checkout: impl FnOnce() -> PathBuf) -> PathBuf {
    setting.filter(|s| !s.is_empty()).map(PathBuf::from)
        .or(env.filter(|p| !p.as_os_str().is_empty()))
        .or(bundled)
        .unwrap_or_else(checkout)
}

/// A source checkout: the repo a dev build runs from, else ~/Projects/practorum.
#[cfg(not(test))]
fn checkout_home() -> PathBuf {
    if let Ok(mut exe) = std::env::current_exe() {
        for _ in 0..6 {
            if exe.join("practorum").join("cli.py").exists() {
                return exe;
            }
            if !exe.pop() {
                break;
            }
        }
    }
    PathBuf::from(format!(
        "{}/Projects/practorum",
        std::env::var("HOME").unwrap_or_default()
    ))
}

#[cfg(test)]   // the engine next to this source, not the one of another checkout
fn checkout_home() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// What `python3 --version` printed (None: it did not run) -> (version, ok, message for the person).
fn python_status(out: Option<&str>) -> (Option<String>, bool, String) {
    #[cfg(not(target_os = "linux"))]
    const HELP: &str = "Install Python 3.11 or newer from python.org or with `brew install python`, then click Retry. \
                        If it is still not found, quit and reopen Practorum.";
    // Ubuntu 22.04's python3 is 3.10, and installing python3.11 there does not change what `python3` runs
    #[cfg(target_os = "linux")]
    const HELP: &str = "Install it with `sudo apt install python3` (Ubuntu 24.04 or newer, Debian 13) or \
                        `sudo dnf install python3` (Fedora), then click Retry. Where `python3` is older (Ubuntu 22.04), \
                        install Python 3.11 or newer with pyenv or uv and make it the first `python3` on your PATH. \
                        If it is still not found, quit and reopen Practorum.";
    const THIS: &str = if cfg!(target_os = "macos") { "this Mac" } else { "this computer" };
    let version = out.and_then(|o| o.split_whitespace().skip_while(|w| *w != "Python").nth(1)).map(str::to_string);
    let num = |s: Option<&str>| s.and_then(|x| x.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().ok());
    let mut parts = version.as_deref().unwrap_or("").split('.');
    match (num(parts.next()), num(parts.next())) {
        (Some(major), Some(minor)) if (major, minor) >= (3, 11) => (version, true, String::new()),
        (Some(_), Some(_)) => {
            let v = version.clone().unwrap_or_default();
            (version, false, format!("Practorum needs Python 3.11 or newer; {THIS} has Python {v}. {HELP}"))
        }
        _ => (None, false, format!("Practorum needs Python 3.11 or newer, and `python3` was not found. {HELP}")),
    }
}

/// An executable named `tool` in a PATH folder (no need to start it). On Windows: in WSL, and not a tool of Windows.
#[cfg(windows)]
fn on_path(tool: &str) -> bool {
    let mut c = Command::new("sh");
    c.args(["-c", "case $(command -v \"$1\") in ''|/mnt/*) exit 1;; esac", "sh", tool]);
    wsl::inside(c).stdin(std::process::Stdio::null()).no_grants().output().is_ok_and(|o| o.status.success())
}

#[cfg(not(windows))]
fn on_path(tool: &str) -> bool {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt as _;
    grants::child_path().is_some_and(|p| std::env::split_paths(&p).any(|d| {
        fs::metadata(d.join(tool)).is_ok_and(|m| {
            #[cfg(unix)]
            return m.is_file() && m.permissions().mode() & 0o111 != 0;
            #[cfg(not(unix))]
            return m.is_file();
        })
    }))
}

/// Linux: what to do when bwrap cannot sandbox the agents ("" when it can), from whether it ran (None: not found),
/// whether AppArmor restricts user namespaces (Ubuntu 24.04+), whether they are off altogether, and bwrap's full path.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn bwrap_message(ran: Option<bool>, apparmor: bool, userns_off: bool, path: &str) -> String {
    const WHY: &str = "so agents are not kept to their worktree";
    match ran {
        Some(true) => String::new(),
        None => format!("bubblewrap (bwrap) is not installed, {WHY}. Install it: `sudo apt install bubblewrap` (Ubuntu, Debian) \
                         or `sudo dnf install bubblewrap` (Fedora), then reopen Practorum."),
        // the same AppArmor profile the .deb installs for its own copy of bwrap, for the system's bwrap
        Some(false) if apparmor && path.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) => format!(
            "Ubuntu does not let bwrap make the namespace it sandboxes in, {WHY}. This one command allows it for bwrap alone \
             (an AppArmor profile; the .deb package does the same): `printf 'abi <abi/4.0>,\\ninclude <tunables/global>\\nprofile \
             practorum-system-bwrap {path} flags=(unconfined) {{\\n  userns,\\n}}\\n' | sudo tee /etc/apparmor.d/practorum-system-bwrap \
             > /dev/null && sudo apparmor_parser -r /etc/apparmor.d/practorum-system-bwrap`, then reopen Practorum."),
        Some(false) if userns_off => format!("User namespaces are turned off on this computer, {WHY}. This one command turns them on: \
             `echo kernel.unprivileged_userns_clone=1 | sudo tee /etc/sysctl.d/60-practorum-userns.conf && sudo sysctl --system`, \
             then reopen Practorum."),
        Some(false) => format!("bwrap could not make its namespace here (inside a container, or user namespaces are off), {WHY}."),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn bwrap_status() -> Option<String> { None }

/// Linux: bwrap_message for this computer.
#[cfg(target_os = "linux")]
fn bwrap_status() -> Option<String> {
    let bwrap = if Path::new(LINUX_BWRAP).is_file() { LINUX_BWRAP } else { "bwrap" }.to_string();
    let ran = Command::new(&bwrap).args(["--ro-bind", "/", "/", "--", "true"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null()).status().ok().map(|s| s.success());
    let on = |f: &str| fs::read_to_string(f).is_ok_and(|v| v.trim() == "1");
    let path = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(&bwrap)).find(|f| f.is_file()))
        .and_then(|f| f.canonicalize().ok()).map_or(bwrap.clone(), |f| f.to_string_lossy().into_owned());
    let off = fs::read_to_string("/proc/sys/kernel/unprivileged_userns_clone").is_ok_and(|v| v.trim() == "0");
    Some(bwrap_message(ran, on("/proc/sys/kernel/apparmor_restrict_unprivileged_userns"), off, &path))
}

/// Can this Mac run the engine (python3 >= 3.11), and which tools does it have? On Windows: inside WSL (wsl.rs).
#[tauri::command(async)]
fn check_runtime() -> Value {
    #[cfg(windows)]
    {
        let mut v = wsl::runtime(wsl::probe());
        if v["ok"] == true { wsl::keep_up() }   // not there yet when the app started: the start screen set it up
        v["min"] = json!({ "claude": diagnostics::MIN_CLAUDE, "codex": diagnostics::MIN_CODEX, "grok": diagnostics::MIN_GROK });
        return v;
    }
    #[cfg(not(windows))]
    check_runtime_here()
}

#[cfg(not(windows))]
fn check_runtime_here() -> Value {
    let out = Command::new(python()).arg("--version").no_grants().output().ok().filter(|o| o.status.success())
        .map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)));
    let (python, ok, message) = python_status(out.as_deref());
    json!({ "python": python, "ok": ok, "message": message,
            "claude": on_path("claude"), "codex": on_path("codex"), "grok": on_path("grok"), "git": on_path("git"), "gh": on_path("gh"),
            "sandbox": bwrap_status(),   // Linux only: "" or what to do so bwrap can sandbox the agents
            // constants, not the CLIs' own --version: start-up never waits on them (the setup card checks the versions)
            "min": { "claude": diagnostics::MIN_CLAUDE, "codex": diagnostics::MIN_CODEX, "grok": diagnostics::MIN_GROK } })
}

/// Updates work only in a build that carries the updater's public key (see docs/release.md).
fn updater_configured(config: &tauri::Config) -> bool {
    config.plugins.0.get("updater").and_then(|u| u.get("pubkey")).and_then(Value::as_str).is_some_and(|k| !k.trim().is_empty())
}

/// Check for a newer release. `install`: download it, install it and restart.
/// Ok(None): up to date; Ok(Some(version)): that version is available (or being installed).
#[tauri::command]
async fn check_update(app: tauri::AppHandle, install: bool) -> Result<Option<String>, String> {
    use tauri_plugin_updater::UpdaterExt;
    managed::updates()?;
    if !updater_configured(app.config()) {
        return Err("Updates are not set up in this build.".into());
    }
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let Some(update) = update else { return Ok(None) };
    if install {
        let bytes = update.download(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
        // the engines run from the app's own files: none may read a half-replaced one
        if let Some(py) = BUNDLED_HOME.get().and_then(|h| bundled_python(h)) {
            tauri::async_runtime::spawn_blocking(move || stop_python_procs(&py, 15_000)).await.map_err(|e| e.to_string())?;
        }
        update.install(bytes).map_err(|e| e.to_string())?;
        app.restart();
    }
    Ok(Some(update.version))
}

/// The pids in `ps -ax -o pid=,command=` output whose command runs the program at `exe`.
fn pids_running(ps: &str, exe: &str) -> Vec<i32> {
    ps.lines().filter_map(|l| {
        let (pid, command) = l.trim_start().split_once(' ')?;
        let rest = command.trim_start().strip_prefix(exe)?;
        (rest.is_empty() || rest.starts_with(' ')).then(|| pid.parse().ok()).flatten()
    }).collect()
}

/// Stop every process that runs `exe` (engines, their helpers, the automations launchd starts) and wait until they
/// are gone: SIGTERM to each one's group (a run stops its agents and services then), SIGKILL to what is left after
/// `grace_ms`, as `stop_engine` does.
fn stop_python_procs(exe: &Path, grace_ms: u64) {
    let exe = exe.to_string_lossy();
    let live = || Command::new("ps").args(["-ax", "-o", "pid=,command="]).no_grants().output()
        .map(|o| pids_running(&String::from_utf8_lossy(&o.stdout), &exe)).unwrap_or_default();
    #[cfg(unix)]
    for (signal, wait) in [(libc::SIGTERM, grace_ms), (libc::SIGKILL, 2_000)] {
        let pids = live();
        if pids.is_empty() {
            return;
        }
        for pid in pids.into_iter().filter(|&p| p > 1) {
            // a process that leads no group of its own is signalled alone
            if unsafe { libc::kill(-pid, signal) } != 0 {
                unsafe { libc::kill(pid, signal) };
            }
        }
        let until = std::time::Instant::now() + Duration::from_millis(wait);
        while std::time::Instant::now() < until && !live().is_empty() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    #[cfg(not(unix))]
    let _ = (live, grace_ms);
}

/// The most of a JSON file read: past it the file reads as missing (an agent can write a run's files, a huge one must
/// not stall the reads that hold the state lock).
const JSON_MAX: u64 = 32 << 20;
/// The most of a session log read at once: the rest comes at the next read.
const LOG_CHUNK: u64 = 16 << 20;

fn read_json(path: &Path) -> Option<Value> {
    use std::io::Read as _;
    let mut b = Vec::new();
    fs::File::open(path).ok()?.take(JSON_MAX + 1).read_to_end(&mut b).ok()?;
    if b.len() as u64 > JSON_MAX { return None }
    serde_json::from_slice(&b).ok()
}

/// One run's log as read so far: each session file is read on from where the last read stopped.
#[derive(Default)]
struct LogCache {
    generation: u64,                      // changes when the log is read again from the start
    offsets: HashMap<PathBuf, u64>,
    recs: Vec<Value>,
    used: u64,
    cut: bool,                            // a file was read only in part: its rest belongs among the records already read
}

static LOGS: LazyLock<Mutex<HashMap<PathBuf, LogCache>>> = LazyLock::new(Default::default);
static LOG_GEN: AtomicU64 = AtomicU64::new(1);
static LOG_USE: AtomicU64 = AtomicU64::new(0);
const LOGS_KEPT: usize = 8;   // the open run and a few recent ones; the run list keeps only statuses (TERMINALS)

/// Read what was added to the session files since the last read. False: a file shrank or went away.
fn read_new(space: &Path, c: &mut LogCache) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut fresh: Vec<Value> = Vec::new();
    let (mut seen, mut cut) = (0, false);
    if let Ok(entries) = fs::read_dir(space.join("sessions")) {
        // ask.jsonl is written by the ask server inside the build sandbox: only its questions and answers count
        for (e, name) in entries.flatten().flat_map(|e| [(e.path(), "records.jsonl"), (e.path(), "ask.jsonl")]) {
            let path = e.join(name);
            let only_questions = name == "ask.jsonl";
            let Ok(len) = fs::metadata(&path).map(|m| m.len()) else { continue };
            seen += 1;
            let off = c.offsets.get(&path).copied().unwrap_or(0);
            if len < off {
                return false;
            }
            if len == off {
                continue;
            }
            let mut buf = Vec::new();
            let want = (len - off).min(LOG_CHUNK);
            cut |= want < len - off;
            let read = fs::File::open(&path).and_then(|mut f| {
                f.seek(SeekFrom::Start(off))?;
                f.take(want).read_to_end(&mut buf)
            });
            // only whole lines: a record being written now is read next time
            let (Ok(_), Some(end)) = (read.as_ref(), buf.iter().rposition(|&b| b == b'\n')) else {
                if read.is_ok() && buf.len() as u64 == LOG_CHUNK { c.offsets.insert(path, off + LOG_CHUNK); }   // one line that size is no record
                continue;
            };
            fresh.extend(String::from_utf8_lossy(&buf[..end]).lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(|r| !only_questions || matches!(event(r), Some("question" | "answer"))));
            c.offsets.insert(path, off + end as u64 + 1);
        }
    }
    if seen < c.offsets.len() {
        return false;
    }
    fresh.sort_by(|a, b| ts(a).cmp(ts(b)));
    c.recs.extend(fresh);
    if std::mem::replace(&mut c.cut, cut) {
        // the rest of a file read in part goes in time order among the others: the log reads as new from the start
        c.recs.sort_by(|a, b| ts(a).cmp(ts(b)));
        c.generation = LOG_GEN.fetch_add(1, Ordering::Relaxed);
    }
    true
}

fn ts(r: &Value) -> &str {
    r.get("ts").and_then(|x| x.as_str()).unwrap_or("")
}

/// Run `f` on the run's merged, time-ordered log (with its generation), reading only new bytes.
fn with_log<T>(space: &Path, f: impl FnOnce(u64, &[Value]) -> T) -> T {
    with_log_cut(space, |g, log, _| f(g, log))
}

/// `with_log`, also told under the same lock whether this read left part of a file for later (one more than LOG_CHUNK
/// behind is read in parts).
fn with_log_cut<T>(space: &Path, f: impl FnOnce(u64, &[Value], bool) -> T) -> T {
    let mut all = LOGS.lock().unwrap_or_else(|e| e.into_inner());
    if !all.contains_key(space) && all.len() >= LOGS_KEPT {
        let oldest = all.iter().min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone());
        oldest.map(|k| all.remove(&k));
    }
    let c = all.entry(space.to_path_buf()).or_default();
    if c.generation == 0 || !read_new(space, c) {
        *c = LogCache { generation: LOG_GEN.fetch_add(1, Ordering::Relaxed), ..Default::default() };
        read_new(space, c);
    }
    c.used = LOG_USE.fetch_add(1, Ordering::Relaxed);
    f(c.generation, &c.recs, c.cut)
}

/// One chat's messages.jsonl as read so far, read on from where the last read stopped.
#[derive(Default)]
struct ChatLog {
    generation: u64,   // changes when the file is read again from the start
    file: (u64, u64),  // (device, inode): a rewind or fork renames a new file over the old one
    off: u64,
    recs: Vec<Value>,
    used: u64,
}

static CHAT_LOGS: LazyLock<Mutex<HashMap<PathBuf, ChatLog>>> = LazyLock::new(Default::default);
const CHATS_KEPT: usize = 8;   // the open chats and a few recent ones

/// Run `f` on the chat's records (with their generation), reading only the bytes added since the last call.
fn with_messages<T>(dir: &Path, f: impl FnOnce(u64, &[Value]) -> T) -> T {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut all = CHAT_LOGS.lock().unwrap_or_else(|e| e.into_inner());
    if !all.contains_key(dir) && all.len() >= CHATS_KEPT {
        let oldest = all.iter().min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone());
        oldest.map(|k| all.remove(&k));
    }
    let c = all.entry(dir.to_path_buf()).or_default();
    let fresh = |file| ChatLog { generation: LOG_GEN.fetch_add(1, Ordering::Relaxed), file, ..Default::default() };
    match fs::File::open(dir.join("messages.jsonl")) {
        Err(_) => {
            if c.generation == 0 || !c.recs.is_empty() || c.off > 0 {
                *c = fresh((0, 0));
            }
        }
        Ok(mut file) => {
            let (id, len) = file.metadata().map(|m| (file_id(&m), m.len())).unwrap_or(((0, 0), 0));
            if c.generation == 0 || id != c.file || len < c.off {
                *c = fresh(id);
            }
            if len > c.off {
                let mut buf = Vec::new();
                let read = file.seek(SeekFrom::Start(c.off)).and_then(|_| file.take(len - c.off).read_to_end(&mut buf));
                // only whole lines: a record being written now is read next time
                if let (Ok(_), Some(end)) = (read, buf.iter().rposition(|&b| b == b'\n')) {
                    c.recs.extend(String::from_utf8_lossy(&buf[..end]).lines()
                        .filter(|l| !l.trim().is_empty()).filter_map(|l| serde_json::from_str::<Value>(l).ok()));
                    c.off += end as u64 + 1;
                }
            }
        }
    }
    c.used = LOG_USE.fetch_add(1, Ordering::Relaxed);
    f(c.generation, &c.recs)
}

#[cfg(test)]
fn read_log(space: &Path) -> Vec<Value> {
    with_log(space, |_, l| l.to_vec())
}

/// What the records say about a run now: the one that decides its status, and the merges that wait (merges.rs).
type Stand = (Option<String>, Vec<Value>);
/// Cached per run until its session files change size.
static STANDS: LazyLock<Mutex<HashMap<PathBuf, (u64, Stand)>>> = LazyLock::new(Default::default);

fn log_size(space: &Path) -> u64 {
    fs::read_dir(space.join("sessions")).map(|es| es.flatten()
        .filter_map(|e| fs::metadata(e.path().join("records.jsonl")).ok())
        .map(|m| m.len() + 1).sum()).unwrap_or(0)
}

fn terminal(space: &Path) -> Option<String> {
    stand(space).0
}

fn stand(space: &Path) -> Stand {
    let size = log_size(space);
    if let Some((s, known)) = STANDS.lock().unwrap_or_else(|e| e.into_inner()).get(space) {
        if *s == size {
            return known.clone();
        }
    }
    let now = with_log(space, |_, log| {
        // a resume starts the run over: results from before it no longer say how the run stands
        let last = log.iter().rev().filter_map(event)
            .take_while(|e| *e != "resume_start" && *e != "plan_revise")   // both start the run over
            .find(|e| matches!(*e, "run_done" | "run_failed" | "plan_ready" | "notes_pending" | "run_paused" | "run_resumed"));
        (last.map(String::from), merges::waits(log))
    });
    STANDS.lock().unwrap_or_else(|e| e.into_inner()).insert(space.to_path_buf(), (size, now.clone()));
    now
}

fn event(record: &Value) -> Option<&str> {
    record.get("event").and_then(|e| e.as_str())
}

// A start writes its marker and its pid file under this lock, so a poll never sees one without the other.
static STATE_LOCK: Mutex<()> = Mutex::new(());

fn state_lock() -> MutexGuard<'static, ()> {
    STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run ids come from the webview: only `<repo>/.practorum/run-*` may be read, stopped or pushed.
fn valid_space(space: &str) -> bool {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let p = Path::new(space);
    name(p).starts_with("run-") && p.parent().is_some_and(|dir| name(dir) == ".practorum")
}

/// Only a run this app started may start its engine again (approve, resume, revise, acknowledge), and only in a repo
/// the user trusts: a cloned repo can ship its own `.practorum/run-*` whose settings turn the sandbox off. The engine
/// notes each run it starts in `<state>/own-runs.txt`, outside every repo, by its real path (and checks it too).
fn own_run_in(state: &Path, space: &str) -> Result<(), String> {
    if !valid_space(space) {
        return Err("bad run space".into());
    }
    let real = Path::new(space).canonicalize().map_err(|_| "bad run space".to_string())?;
    if !own_runs(state).contains(&real) {
        return Err("this app did not start that run, so it does not continue it".into());
    }
    let repo = real.parent().and_then(Path::parent).ok_or("bad run space")?;
    permissions::require_trusted_in(state, &repo.to_string_lossy())
}

/// A line is `<real path>` or `<real path>\t<the run's settings as JSON>` (practorum/space.py remember_run).
fn own_runs(state: &Path) -> std::collections::HashSet<PathBuf> {
    read_own_runs(state).unwrap_or_default()
}

/// None: the file is there and cannot be read.
fn read_own_runs(state: &Path) -> Option<std::collections::HashSet<PathBuf>> {
    let notes = match fs::read_to_string(state.join("own-runs.txt")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        notes => notes.ok()?,
    };
    Some(notes.lines().map(|l| PathBuf::from(wsl::from_wsl(l.split('\t').next().unwrap_or(l)))).collect())
}

fn read_pid(file: &Path) -> Option<i32> {
    #[cfg(windows)]
    return windows_pid(file);
    #[cfg(unix)]
    number_in(file)
}

fn number_in(file: &Path) -> Option<i32> {
    fs::read_to_string(file).ok()?.trim().parse().ok()
}

/// The Linux pid beside `file` as a negative number, once the engine wrote it: its command line tells an engine from a
/// reused number, and an engine that another one started inside WSL has no wsl.exe. Until then, or when the wsl.exe in
/// `file` is gone (cheap to see), the number in `file`.
#[cfg(windows)]
fn windows_pid(file: &Path) -> Option<i32> {
    let own = number_in(file);
    if own.is_some_and(|p| !wsl::alive(p, "wsl.exe")) { return own }
    number_in(&wsl::linux_pid_file(file)).filter(|&p| p > 1).map(|p| -p).or(own)
}

/// Which file a path holds (a rename over it gives another): (device, inode).
#[cfg(unix)]
pub(crate) fn file_id(m: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt as _;
    (m.dev(), m.ino())
}

/// shortcut: std has no stable file index on Windows, so the last write time stands in: every append reads the file
/// again from its start; use the file index once std offers it.
#[cfg(windows)]
pub(crate) fn file_id(m: &fs::Metadata) -> (u64, u64) {
    (0, m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64))
}

/// Open without following a link at the last step (one a cloned repo planted): O_NOFOLLOW, or the reparse point
/// itself on Windows.
pub(crate) fn no_follow(o: &mut fs::OpenOptions) {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(o, libc::O_NOFOLLOW);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(o, 0x0020_0000);   // FILE_FLAG_OPEN_REPARSE_POINT
}

/// Make folder `dir`, only this user's (0700; a Windows temp folder is the user's own already).
pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(dir);
    #[cfg(not(unix))]
    fs::create_dir(dir)
}

/// Kill process `pid` with all it started: its process group (it leads one), or its process tree on Windows.
pub(crate) fn kill_tree(pid: i32) {
    // one signal misses a process that the group is just starting: again until nobody of the group can be signalled
    #[cfg(unix)]
    for _ in 0..10 {
        if unsafe { libc::killpg(pid, libc::SIGKILL) } != 0 { break }
        std::thread::sleep(Duration::from_millis(5));
    }
    #[cfg(windows)]
    let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null()).creation_flags(wsl::NO_WINDOW).status();
}

/// True only for a live engine process: a pid file can be stale (reboot) or hold 0, 1 or a negative number.
/// On Windows the pid is the engine's wsl.exe (wsl.rs), or a negative Linux pid (`read_pid`).
#[cfg(windows)]
fn engine_alive(pid: i32) -> bool {
    if pid < -1 { wsl::linux_engine(-pid) } else { pid > 1 && wsl::alive(pid, "wsl.exe") }
}

#[cfg(unix)]
fn engine_alive(pid: i32) -> bool {
    // SAFETY: signal 0 is sent to nobody; it only asks whether the process is there
    pid > 1 && unsafe { libc::kill(pid, 0) } == 0 && is_engine(|| {
        let out = Command::new("ps").args(["-p", &pid.to_string(), "-o", "command="]).no_grants().output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    })
}

/// Whether the command line that `ask` reads is an engine's. On a busy computer `ps` may not start, or show only a name in
/// brackets: that says nothing about the process, so it is asked again for a moment before the engine counts as dead.
#[cfg(unix)]
fn is_engine(ask: impl Fn() -> Option<String>) -> bool {
    for wait in [20, 100, 300, 0] {
        match ask() {
            Some(said) if said.contains("practorum.cli") => return true,
            Some(said) if !said.starts_with(['(', '[']) => return false,   // another program, a finished one or none
            _ => std::thread::sleep(std::time::Duration::from_millis(wait)),
        }
    }
    false
}

/// Stop the engine named by a pid file (its whole process group), and only if it still is an engine.
/// It gets up to `grace_ms` to exit after SIGTERM (a run stops its services and removes its worktrees then);
/// whatever is left of its group is killed after that.
/// shortcut: agent children that outlive a crashed engine are not signalled; check the group's members if that shows up.
fn stop_engine(pid_file: &Path, grace_ms: u64) {
    let Some(pid) = read_pid(pid_file).filter(|&pid| engine_alive(pid)) else { return };
    #[cfg(windows)]
    wsl::stop(number_in(pid_file).filter(|&p| engine_alive(p)), (pid < 0).then_some(-pid), grace_ms, || engine_alive(pid));
    #[cfg(unix)]
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        // an engine started outside the app leads no group: signal it alone (once it exited, its pid is not ours)
        if unsafe { libc::kill(-pid, signal) } != 0 && (signal == libc::SIGTERM || engine_alive(pid)) {
            unsafe { libc::kill(pid, signal) };
        }
        if signal == libc::SIGTERM {
            let until = std::time::Instant::now() + Duration::from_millis(grace_ms);
            while std::time::Instant::now() < until && engine_alive(pid) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Start an engine child in its own process group: output to `<dir>/engine.log`, pid to `<dir>/<pid_name>`.
/// It gets the enabled connectors as `--mcp-config <file>`: a temp file with the secrets, deleted when it exits.
/// It gets the model sources with their keys on a pipe (pass_providers), never in its environment.
/// `env` comes from `engine_env`, built before the state lock is taken; `cmd` comes from `engine_py` (no sources of its own).
fn spawn_engine(mut cmd: Command, dir: &Path, pid_name: &str, input: Option<String>, mut env: EngineEnv) -> Result<(), String> {
    pass_providers(&mut cmd, env.providers.take());
    if pid_name == "run.pid" {
        run_secrets::hand_over(&mut cmd);
    }
    let mcp = env.mcp.take();
    let started = spawn_engine_with(cmd, dir, pid_name, input, mcp.clone());
    if let (Err(_), Some(p)) = (&started, mcp) {
        let _ = fs::remove_file(p);
    }
    started
}

/// What an engine child gets from the Keychain, login shells (up to 4 s a key) and connector renewals (network): built
/// with no lock held, so reads and Stop never wait for it. Its connectors file (secrets) goes if it is never used.
struct EngineEnv { providers: Option<String>, mcp: Option<PathBuf> }

impl Drop for EngineEnv {
    fn drop(&mut self) {
        if let Some(p) = self.mcp.take() { let _ = fs::remove_file(p); }
    }
}

/// The env for an engine; `chat`: a chat turn's (or side question's) folder, whose own connector choices apply.
fn engine_env(chat: Option<&Path>) -> EngineEnv {
    EngineEnv { providers: providers::engine_env(), mcp: connectors::engine_config_without(&chat.map(connectors::chat_off).unwrap_or_default()) }
}

/// The threads that feed the engines a closed-app tick started (Some while it ticks): the helper waits for them before
/// it exits, as a thread dies with its process, and with it the stdin not yet written. Each ends once its engine has
/// its input: the engine's connectors file (secrets) is deleted by a watcher of its own (delete_after), so the helper
/// never lives as long as a chat turn (launchd starts no other tick meanwhile).
static CLOSED_ENGINES: Mutex<Option<Vec<std::thread::JoinHandle<()>>>> = Mutex::new(None);

/// A detached `sh` that deletes `file` once process `pid` is gone: what outlives the closed-app helper. False when it
/// could not start (then the caller waits itself).
fn delete_after(pid: u32, file: &Path) -> bool {
    use std::process::Stdio;
    let mut c = Command::new("/bin/sh");
    // gone or a zombie (not reaped yet while the helper lives)
    c.args(["-c", "while s=$(ps -o stat= -p \"$1\") && [ \"${s#Z}\" = \"$s\" ]; do sleep 1; done; rm -f -- \"$2\"", "sh", &pid.to_string()]).arg(file)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    c.process_group(0);
    c.no_grants().spawn().is_ok()
}

/// The closed-app tick: collect the engines it starts while `tick` runs, then wait until each has its input.
fn with_closed_engines(tick: impl FnOnce()) {
    *CLOSED_ENGINES.lock().unwrap_or_else(|e| e.into_inner()) = Some(vec![]);
    tick();
    let started = CLOSED_ENGINES.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    for h in started {
        let _ = h.join();
    }
}

fn spawn_engine_with(mut cmd: Command, dir: &Path, pid_name: &str, input: Option<String>, mcp: Option<PathBuf>) -> Result<(), String> {
    use std::process::Stdio;
    if let Some(p) = &mcp {
        cmd.arg(format!("--mcp-config={}", p.display()));
    }
    let log = fs::OpenOptions::new().create(true).append(true).open(dir.join("engine.log"))
        .map_err(|e| e.to_string())?;
    let err_log = log.try_clone().map_err(|e| e.to_string())?;
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(log).stderr(err_log);
    #[cfg(unix)]
    cmd.process_group(0); // own group, so a stop can signal the agent child too
    #[cfg(windows)]
    {
        let linux = wsl::linux_pid_file(&dir.join(pid_name));   // the group a stop signals inside WSL
        let _ = fs::remove_file(&linux);   // the last engine's
        // translated here: wsl.exe's own /p does not take the `\\?\UNC\` form a folder inside WSL has
        cmd.env("PRACTORUM_WSL_PID", wsl::to_wsl(&linux.to_string_lossy()));
    }
    let mut child = cmd.no_grants().spawn().map_err(|e| format!("could not start the engine: {e}"))?;
    if let Err(e) = fs::write(dir.join(pid_name), child.id().to_string()) {
        // without a pid file nothing could stop it later
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.to_string());
    }
    if matches!(pid_name, "run.pid" | "chat.pid") && awake::on(&state_dir()) {   // wave 4: chats and orchestrators too
        keep_awake(child.id());
    }
    let stdin = child.stdin.take();
    let turn = (pid_name == "chat.pid").then(|| desk::turn_of(dir)).flatten();
    let run = (pid_name == "run.pid").then(|| dir.to_path_buf());
    let mut closed = CLOSED_ENGINES.lock().unwrap_or_else(|e| e.into_inner());
    // feed stdin and wait off-thread: a finished child must not stay a zombie while the app lives
    let in_helper = closed.is_some() && run.is_none();   // the helper starts chat turns only; a run's limit needs its end
    let feeder = std::thread::spawn(move || {
        if let (Some(mut pipe), Some(text)) = (stdin, input) {
            let _ = pipe.write_all(text.as_bytes());
        }
        // the helper exits now: launchd reaps the engine, and a watcher takes its connectors file when it is gone
        if in_helper && mcp.as_deref().is_none_or(|p| delete_after(child.id(), p)) {
            return;
        }
        let _ = child.wait();
        if let Some(n) = turn {
            desk::turn_ends(n);
        }
        if let Some(p) = mcp {
            let _ = fs::remove_file(p);   // the secrets live no longer than the engine
        }
        if let Some(space) = run {
            worktrees::limit_after_run(&space);   // its worktrees are made: the repo's limit applies
        }
    });
    if let Some(started) = closed.as_mut() {
        started.push(feeder);
    }
    Ok(())
}

/// Keep the computer from idle-sleeping while a run's engine lives (`caffeinate`, or `systemd-inhibit` on Linux, exits with it).
fn keep_awake(pid: u32) {
    #[cfg(target_os = "macos")]
    if let Ok(mut c) = Command::new("/usr/bin/caffeinate").arg("-i").arg("-w").arg(pid.to_string()).no_grants().spawn() {
        std::thread::spawn(move || { let _ = c.wait(); });   // reap it when it exits
    }
    // logind's idle and sleep lock, held by a `tail` that ends with the engine
    #[cfg(target_os = "linux")]
    if let Ok(mut c) = Command::new("systemd-inhibit").args(["--what=idle:sleep", "--who=Practorum", "--why=Agents are working", "--mode=block",
        "tail", &format!("--pid={pid}"), "-f", "/dev/null"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null()).spawn() {
        std::thread::spawn(move || { let _ = c.wait(); });
    }
    #[cfg(not(unix))]
    let _ = pid;
}

/// A run's status, by one rule: the last terminal record, else stopped, else is the engine alive.
fn run_state(space: &Path) -> &'static str {
    let _guard = state_lock();
    run_state_unlocked(space, engine_alive)
}

/// `run_state` for a caller that already holds the state lock, or that only looks. `alive`: whether an engine is this process.
fn run_state_unlocked(space: &Path, alive: impl Fn(i32) -> bool) -> &'static str {
    // liveness before the log: a run that ends between the two reads still shows its terminal record
    let alive = read_pid(&space.join("run.pid")).is_some_and(alive);
    match terminal(space).as_deref() {
        Some("run_done") => "done",
        Some("run_failed") if !space.join("run.stopped").exists() => "failed",   // a stopped engine records "interrupted"
        // the plan waits for the user; once approved, the builder's own liveness decides (below)
        Some("plan_ready") if !space.join("run.approved").exists() => "awaiting",
        // every feature landed; builders left work undone that the user acknowledges note by note (ack_note)
        Some("notes_pending") if !alive => "acknowledge",
        _ if space.join("run.stopped").exists() => "stopped",
        // waiting for a usage limit to lift; a dead engine falls through to "failed"
        Some("run_paused") if alive => "paused",
        // Pause pressed: the builds in flight finish, then the engine waits
        _ if alive && space.join("run.pause").exists() => "paused",
        // a feature waits for the user's yes before its merge (merges.rs); others may still build
        _ if alive && !merges::open(space).is_empty() => "merge_waiting",
        _ if alive => "running",
        _ => "failed",
    }
}

/// Why a run failed: the reason it recorded, else the end of the engine's own output.
fn run_error(space: &Path, log: &[Value], status: &str) -> String {
    if status != "failed" {
        return String::new();
    }
    if let Some(record) = log.iter().rev().find(|r| event(r) == Some("run_failed")) {
        return record.get("reason").and_then(|r| r.as_str()).unwrap_or("").into();
    }
    let text = diagnostics::tail(&space.join("engine.log"), 4096);   // its end only: the log can be any size
    let text = text.trim();
    text.chars().skip(text.chars().count().saturating_sub(400)).collect()
}

#[derive(Serialize)]
struct RunSummary {
    space: String,
    name: String,
    title: String,    // the brief's first line, the run's name for people ("" when there is none yet)
    status: String,
    features: usize,
    done: usize,
    modified: u64,
    branch: String,   // the PR's branch (practorum/<run dir>, as practorum/github.py names it), once a PR is open
    pr: String,       // documents/pr_url.txt: a web link only
    merges: Vec<String>,   // merges that wait for the user's yes, as <feature>@<commit>
}

/// A run's features, how many merged, and its brief's first line, kept by the file's size and time: the palette, the
/// lists and the menu-bar item ask for every run often, and only a changed features.json is read again.
fn feature_counts(file: &Path) -> (usize, usize, String) {
    type Seen = HashMap<PathBuf, (SystemTime, u64, (usize, usize, String))>;
    static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Default::default);
    let Ok((at, len)) = fs::metadata(file).and_then(|m| Ok((m.modified()?, m.len()))) else { return (0, 0, String::new()) };
    if let Some((a, l, counts)) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(file) {
        if (*a, *l) == (at, len) {
            return counts.clone();
        }
    }
    let feats = read_json(file);
    let list = feats.as_ref().and_then(|v| v.get("features")).and_then(|f| f.as_array());
    // "validated" is written only once a feature has merged
    let counts = (list.map_or(0, |a| a.len()), list.map_or(0, |a| a.iter().filter(|f| f["status"] == "validated").count()),
                  first_line(feats.as_ref().and_then(|v| v["brief"].as_str()).unwrap_or("")));
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).insert(file.to_path_buf(), (at, len, counts.clone()));
    counts
}

/// The first line of a brief that says something, at most 80 characters (a run's name for people).
fn first_line(brief: &str) -> String {
    let line = brief.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or("");
    let cut: String = line.chars().take(80).collect();
    if cut.chars().count() < line.chars().count() { format!("{}…", cut.trim_end()) } else { cut }
}

/// A run's name for people: its brief's first line, from features.json once planned, else from the first record the
/// engine writes (`plan_start`, which carries the brief); "" when neither is there yet.
pub(crate) fn run_title(space: &Path) -> String {
    let planned = feature_counts(&space.join("documents").join("features.json")).2;
    if !planned.is_empty() { return planned }
    use std::io::{BufRead as _, Read as _};
    let Ok(f) = fs::File::open(space.join("sessions").join("orch").join("records.jsonl")) else { return String::new() };
    let mut line = String::new();
    let _ = std::io::BufReader::new(f.take(1 << 20)).read_line(&mut line);
    serde_json::from_str::<Value>(&line).ok().and_then(|r| r["brief"].as_str().map(first_line)).unwrap_or_default()
}

#[tauri::command(async)]
fn list_runs(repo: String) -> Vec<RunSummary> {
    list_runs_in(&state_dir(), &repo)
}

/// The runs this app started in `repo`: a run folder a cloned repo ships is not listed.
pub(crate) fn list_runs_in(state: &Path, repo: &str) -> Vec<RunSummary> {
    let own = own_runs(state);
    all_runs(repo).into_iter().filter(|r| Path::new(&r.space).canonicalize().is_ok_and(|p| own.contains(&p))).collect()
}

/// Every `run-*` folder of `repo`, whoever made it.
pub(crate) fn all_runs(repo: &str) -> Vec<RunSummary> {
    let dir = Path::new(repo).join(".practorum");
    let mut runs = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for e in entries.flatten() {
            let space = e.path();
            if !space.is_dir() || !e.file_name().to_string_lossy().starts_with("run-") {
                continue;
            }
            let status = run_state(&space).to_string();   // first, as in read_run
            let (n, done, _) = feature_counts(&space.join("documents").join("features.json"));
            let modified = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let pr = fs::read_to_string(space.join("documents").join("pr_url.txt")).unwrap_or_default().trim().to_string();
            let pr = if pr.starts_with("https://") || pr.starts_with("http://") { pr } else { String::new() };
            let name: String = space.file_name().unwrap_or_default().to_string_lossy().into();
            runs.push(RunSummary {
                merges: if matches!(status.as_str(), "merge_waiting" | "paused") { merges::open(&space) } else { Vec::new() },
                branch: if pr.is_empty() { String::new() } else { format!("practorum/{name}") },
                pr,
                name,
                title: run_title(&space),
                status,
                features: n,
                done,
                modified,
                space: space.to_string_lossy().into(),
            });
        }
    }
    runs.sort_by(|a, b| b.modified.cmp(&a.modified));
    runs
}

/// A run's state. With `log_gen` and `log_from` from the last read, only the records added since come back.
#[tauri::command(async)]
fn read_run(space: String, log_gen: Option<u64>, log_from: Option<usize>) -> Result<Value, String> {
    if !valid_space(&space) {
        return Err("bad run space".into());
    }
    permissions::known(&space)?;
    let sp = Path::new(&space);
    let status = run_state(sp);   // before the features: a run that ends between the two never shows "done" with old ones
    let features = read_json(&sp.join("documents").join("features.json")).unwrap_or(json!({}));
    let saved = read_json(&sp.join("space.json")).unwrap_or(json!({}));
    let limits: serde_json::Map<String, Value> = ["max_parallel", "max_attempts", "budget_steps", "budget_seconds", "used_steps"].iter()
        .filter_map(|k| saved.get(*k).map(|v| (k.to_string(), v.clone()))).collect();
    let tree = read_json(&sp.join("tree.json")).unwrap_or(json!({}));
    let notes = files::read_capped(&sp.join("documents").join("notes.md")).unwrap_or_default();
    let budget_usd = read_json(&sp.join("space.json")).and_then(|v| v["budget_usd"].as_f64()).filter(|b| *b > 0.0);
    let (generation, from, log, error) = with_log(sp, |generation, log| {
        // the caller's copy is from this same read of the log: send only what it has not seen
        let from = match (log_gen, log_from) {
            (Some(g), Some(n)) if g == generation && n <= log.len() => n,
            _ => 0,
        };
        (generation, from, log[from..].to_vec(), run_error(sp, log, status))
    });
    Ok(json!({
        "space": space,
        "title": run_title(sp),
        "status": status,
        "olderEngine": diagnostics::older_engine(&saved),
        "error": error,
        "merges": merges::cards(sp, status),
        "features": features.get("features").cloned().unwrap_or(json!([])),
        "brief": features.get("brief").cloned().unwrap_or(json!("")),
        "assertions": features.get("assertions").cloned().unwrap_or(json!([])),
        "assumptions": features.get("assumptions").cloned().unwrap_or(json!([])),
        "clarifications": features.get("clarifications").cloned().unwrap_or(json!([])),
        "limits": limits,
        "notes": notes,
        "budgetUsd": budget_usd,
        "tree": tree,
        "log": log,
        "logGen": generation,
        "logFrom": from,
    }))
}

/// Create the run folder, start the engine in it, and return the folder once run.pid is written.
fn launch_run(mut cmd: Command, repo: &str, brief: &str) -> Result<String, String> {
    let practorum_dir = Path::new(repo).join(".practorum");
    fs::create_dir_all(&practorum_dir).map_err(|e| e.to_string())?;
    let env = engine_env(None);
    let _guard = state_lock();
    let space = loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let stamp = format!("{}-{:03}", now.as_secs(), now.subsec_millis());
        let space = practorum_dir.join(format!("run-{stamp}"));
        match fs::create_dir(&space) {
            Ok(()) => break space,
            // two starts in the same millisecond: wait for the next stamp
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => std::thread::sleep(Duration::from_millis(1)),
            Err(e) => return Err(e.to_string()),
        }
    };
    // the brief on stdin: no brief file is left in the repo's .practorum for each run
    cmd.arg("--repo").arg(repo).arg("--brief=-").arg("--out").arg(&space);
    let started = spawn_engine(cmd, &space, "run.pid", Some(brief.to_string()), env);
    if started.is_err() {
        // a run that never started must not stay in the list as a failed run
        let _ = fs::remove_dir_all(&space);
    }
    started.map(|_| space.to_string_lossy().into())
}

/// A run's limits and gates from the new-run dialog (defaults from Settings); a missing value keeps the
/// engine's default.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RunOptions {
    max_parallel: Option<u64>,
    max_attempts: Option<u64>,
    budget_steps: Option<u64>,
    budget_seconds: Option<u64>,
    questions: Option<bool>,   // the app watches: the planner may ask up to 3 questions first
    readiness: Option<String>, // the gate before the first build: block | warn | off
    budget_usd: Option<f64>,   // 0: no cap
    idle_minutes: Option<f64>, // 0: never stop an idle build
    allow_no_e2e: Option<bool>, // a plan may leave out an end-to-end check
    worktree_profile: Option<String>, // a worktree setup profile of the repo; none or "": its default
    readiness_block_tests: Option<bool>, // the readiness gate also blocks on a failing test command
    allow_notes: Option<bool>,  // the run does not wait for left-undone notes to be acknowledged
    merge_approval: Option<String>, // wait for the user's yes before a merge: off | high | always
    skip_user_tests: Option<bool>, // wave 4: the plan's user tests are skipped (a notice says so)
    track: Option<String>,    // wave 4: the track that started it (its agents read its shared folder)
}

/// The engine flags of the run options, each one argument; a value out of range is refused.
fn run_option_args(o: &RunOptions) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    for (flag, value, lo, hi, what) in [
        ("--max-parallel", o.max_parallel, 1, 16, "parallel builders"),
        ("--max-attempts", o.max_attempts, 1, 10, "attempts per feature"),
        ("--budget-steps", o.budget_steps, 1, 1000, "steps"),
        ("--budget-seconds", o.budget_seconds, 60, 7 * 86400, "seconds of time budget"),
    ] {
        if let Some(v) = value {
            if !(lo..=hi).contains(&v) {
                return Err(format!("{what} must be from {lo} to {hi}"));
            }
            args.push(format!("{flag}={v}"));
        }
    }
    if o.questions == Some(true) {
        args.push("--questions".into());
    }
    if let Some(r) = o.readiness.as_deref().filter(|r| !r.is_empty()) {
        if !matches!(r, "block" | "warn" | "off") {
            return Err("the readiness gate is block, warn or off".into());
        }
        args.push(format!("--readiness={r}"));
    }
    match o.merge_approval.as_deref() {
        None | Some("") => {}   // the engine asks as the project says
        Some(m @ ("off" | "high" | "always")) => args.push(format!("--merge-approval={m}")),
        Some(_) => return Err("ask before a merge is off, high or always".into()),
    }
    for (flag, value, what) in [("--budget-usd", o.budget_usd, "the USD budget"), ("--idle-minutes", o.idle_minutes, "the idle limit")] {
        match value {
            Some(v) if !v.is_finite() || v < 0.0 => return Err(format!("{what} must be 0 or more")),
            Some(v) if flag == "--budget-usd" && v == 0.0 => {} // no cap: the engine's default
            Some(v) => args.push(format!("{flag}={v}")),
            None => {}
        }
    }
    for (flag, on) in [("--allow-no-e2e", o.allow_no_e2e), ("--readiness-block-tests", o.readiness_block_tests),
                       ("--allow-notes", o.allow_notes), ("--no-user-tests", o.skip_user_tests)] {
        if on == Some(true) {
            args.push(flag.into());
        }
    }
    if let Some(p) = o.worktree_profile.as_deref().filter(|p| !p.is_empty()) {
        if p.chars().count() > 40 || p.trim() != p || p.chars().any(char::is_control) {
            return Err("bad worktree profile name".into());
        }
        args.push(format!("--worktree-profile={p}"));   // one argument: a name can never pass for a flag
    }
    if let Some(w) = o.track.as_deref().filter(|w| !w.is_empty()) {
        if w.len() > 32 || !w.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err("bad track id".into());
        }
        args.push(format!("--track={w}"));
    }
    Ok(args)
}

/// Start a run in a trusted folder (permissions.rs). Returns the context-space dir to poll with read_run.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn start_run(repo: String, brief: String, engine: String, model: Option<String>, validator: Option<String>,
             validator_model: Option<String>, plan_model: Option<String>, effort: Option<String>, plan_effort: Option<String>,
             validator_effort: Option<String>, home_override: Option<String>, approve: Option<bool>, sandbox: Option<bool>,
             options: Option<RunOptions>,
) -> Result<String, String> {
    permissions::known(&repo)?;
    permissions::require_trusted_in(&state_dir(), &repo)?;
    begin_run(repo, brief, engine, model, validator, validator_model, plan_model, effort, plan_effort, validator_effort,
              home_override, approve, sandbox, options)
}

#[allow(clippy::too_many_arguments)]
fn begin_run(
    repo: String,
    brief: String,
    engine: String,
    model: Option<String>,
    validator: Option<String>,
    validator_model: Option<String>,
    plan_model: Option<String>,
    effort: Option<String>,
    plan_effort: Option<String>,
    validator_effort: Option<String>,
    home_override: Option<String>,
    approve: Option<bool>,
    sandbox: Option<bool>,
    options: Option<RunOptions>,
) -> Result<String, String> {
    let extra = run_option_args(&options.unwrap_or_default())?;
    let home = engine_home_of(home_override)?;
    let mut cmd = engine_py(&home);
    cmd.arg("run").arg("--engine").arg(&engine);
    if approve.unwrap_or(false) {
        cmd.arg("--approve-plan"); // stop after planning; nothing is built until approve_run
    }
    if sandbox == Some(false) {
        cmd.arg("--no-sandbox"); // the run saves it, so approve and resume keep it
    }
    let has_validator = validator.as_deref().is_some_and(|v| !v.is_empty());
    let roles = [
        ("--model", model), ("--plan-model", plan_model), ("--effort", effort), ("--plan-effort", plan_effort),
        ("--validator-engine", validator),
        ("--validator-model", validator_model.filter(|_| has_validator)),
        ("--validator-effort", validator_effort.filter(|_| has_validator)),
    ];
    for (flag, value) in roles {
        if let Some(v) = value.filter(|s| !s.is_empty()) {
            cmd.arg(format!("{flag}={v}")); // one argument: a value can never pass for a flag
        }
    }
    cmd.args(extra);
    launch_run(cmd, &repo, &brief)
}

/// Build a plan that waits for approval: mark it approved and start the builder in the run folder. `from`: where the user
/// answered (app or phone), for the audit lines.
fn approve(home: &Path, space: &Path, from: &str) -> Result<(), String> {
    let env = engine_env(None);
    let _guard = state_lock();
    if run_state_unlocked(space, engine_alive) != "awaiting" {
        return Err("this run is not waiting for approval".into());
    }
    fs::write(space.join("run.approved"), "1").map_err(|e| e.to_string())?;
    let mut cmd = engine_py(home);
    cmd.arg("approve").arg(format!("--space={}", space.display())).env("PRACTORUM_FROM", from);
    spawn_engine(cmd, space, "run.pid", None, env)
}

/// Reject a waiting plan: the engine records the end of the run; nothing is built.
fn reject(home: &Path, space: &Path, from: &str) -> Result<String, String> {
    let out = practorum_py(home).arg("approve").arg(format!("--space={}", space.display())).arg("--reject").env("PRACTORUM_FROM", from)
        .no_grants().output().map_err(|e| format!("could not reject the plan: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[tauri::command(async)]
fn approve_run(space: String, home_override: Option<String>) -> Result<(), String> {
    approve_from(space, home_override, "app")
}

fn approve_from(space: String, home_override: Option<String>, from: &str) -> Result<(), String> {
    own_run_in(&state_dir(), &space)?;
    let home = engine_home_of(home_override)?;
    approve(&home, Path::new(&space), from)
}

#[tauri::command(async)]
fn reject_run(space: String, home_override: Option<String>) -> Result<String, String> {
    reject_from(space, home_override, "app")
}

fn reject_from(space: String, home_override: Option<String>, from: &str) -> Result<String, String> {
    if !valid_space(&space) {
        return Err("bad run space".into());
    }
    permissions::known(&space)?;
    let home = engine_home_of(home_override)?;
    reject(&home, Path::new(&space), from)
}

/// Continue a stopped or failed run (or one that waits for notes to be acknowledged) with the settings saved
/// when it started. Validated features stay merged; the rest are built again (the engine's `approve` = resume).
/// `proceed`: "Build anyway" past a readiness gate that blocked; the engine records it in the run. `steps`: a new
/// step cap, which the engine saves in the run (the steps used so far still count).
fn resume(home: &Path, space: &Path, proceed: bool, steps: Option<u64>) -> Result<(), String> {
    if let Some(n) = steps {
        // more than the steps the run used, which still count, and at most 1000 more
        let used = read_json(&space.join("space.json")).and_then(|v| v["used_steps"].as_u64()).unwrap_or(0);
        if n <= used || n > used + 1000 {
            return Err(format!("the new step cap must be more than the {used} steps used and at most {}", used + 1000));
        }
    }
    let env = engine_env(None);
    let _guard = state_lock();
    resume_unlocked(home, space, proceed, steps, env)
}

fn resume_unlocked(home: &Path, space: &Path, proceed: bool, steps: Option<u64>, env: EngineEnv) -> Result<(), String> {
    if !matches!(run_state_unlocked(space, engine_alive), "stopped" | "failed" | "acknowledge") {
        return Err("only a stopped or failed run can be resumed".into());
    }
    let _ = fs::remove_file(space.join("run.stopped"));   // from now on its liveness decides
    let mut cmd = engine_py(home);
    cmd.arg("approve").arg(format!("--space={}", space.display()));
    if proceed {
        cmd.arg("--proceed");
    }
    if let Some(n) = steps {
        cmd.arg(format!("--budget-steps={n}"));
    }
    spawn_engine(cmd, space, "run.pid", None, env)
}

#[tauri::command(async)]
fn resume_run(space: String, home_override: Option<String>, proceed: Option<bool>, budget_steps: Option<u64>) -> Result<(), String> {
    own_run_in(&state_dir(), &space)?;
    let home = engine_home_of(home_override)?;
    resume(&home, Path::new(&space), proceed == Some(true), budget_steps)
}

/// The left-undone notes of a run that waits for them (its last `notes_pending` record): (key, acknowledged).
fn pending_notes(space: &Path) -> Vec<(String, bool)> {
    let notes = with_log(space, |_, log| log.iter().rev().find(|r| event(r) == Some("notes_pending"))
        .and_then(|r| r["notes"].as_array().cloned()).unwrap_or_default());
    notes.iter().filter(|n| n["kind"] == "left_undone").filter_map(|n| n["key"].as_str())
        .map(|k| (k.to_string(), valid_note_key(k) && space.join("ack").join(k).exists())).collect()
}

/// A note key as the engine writes it: `<feature id>.<index>`.
fn valid_note_key(key: &str) -> bool {
    key.rsplit_once('.').is_some_and(|(f, n)| valid_feature_id(f) && !n.is_empty() && n.len() <= 3
        && n.chars().all(|c| c.is_ascii_digit()))
}

/// Acknowledge one left-undone note of a run that waits for them (`ack/<key>` in the run folder). Once every
/// note is acknowledged the run resumes and ends. Returns whether it resumed.
fn ack(home: &Path, space: &Path, key: &str) -> Result<bool, String> {
    let guard = state_lock();
    if run_state_unlocked(space, engine_alive) != "acknowledge" {
        return Err("this run is not waiting for its notes to be acknowledged".into());
    }
    if !valid_note_key(key) || !pending_notes(space).iter().any(|(k, _)| k == key) {
        return Err(format!("the run has no left-undone note {key}"));
    }
    fs::create_dir_all(space.join("ack")).and_then(|_| fs::write(space.join("ack").join(key), ""))
        .map_err(|e| e.to_string())?;
    if pending_notes(space).iter().all(|(_, acked)| *acked) {
        drop(guard);   // resume builds the engine's env with no lock held, then takes it again
        resume(home, space, false, None)?;
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command(async)]
fn ack_note(space: String, key: String, home_override: Option<String>) -> Result<bool, String> {
    own_run_in(&state_dir(), &space)?;
    let home = engine_home_of(home_override)?;
    ack(&home, Path::new(&space), &key)
}

/// Plan again for a plan that waits, with the changes the user asked for. The new plan waits again.
fn revise(home: &Path, space: &Path, feedback: &str, from: &str) -> Result<(), String> {
    let env = engine_env(None);
    let _guard = state_lock();
    if run_state_unlocked(space, engine_alive) != "awaiting" {
        return Err("only a plan that waits for approval can be changed".into());
    }
    if feedback.trim().is_empty() {
        return Err("say what to change".into());
    }
    let mut cmd = engine_py(home);
    cmd.arg("revise").arg(format!("--space={}", space.display())).arg("--feedback=-").env("PRACTORUM_FROM", from);
    spawn_engine(cmd, space, "run.pid", Some(feedback.to_string()), env)
}

#[tauri::command(async)]
fn revise_run(space: String, feedback: String, home_override: Option<String>) -> Result<(), String> {
    revise_from(space, feedback, home_override, "app")
}

fn revise_from(space: String, feedback: String, home_override: Option<String>, from: &str) -> Result<(), String> {
    own_run_in(&state_dir(), &space)?;
    let home = engine_home_of(home_override)?;
    revise(&home, Path::new(&space), &feedback, from)
}

/// The subcommand of git arguments: the first after any `-c key=value`.
fn subcommand<'a>(args: &[&'a str]) -> (usize, Option<&'a str>) {
    let mut i = 0;
    while args.get(i) == Some(&"-c") {
        i += 2;
    }
    (i, args.get(i).copied())
}

/// Git in `dir`. Diffs never use textconv or an external diff, and fsmonitor is off. A folder the user has not
/// trusted may be someone else's checkout, so its own config starts no command there: its hooks are off, and its filter
/// drivers copy files as they are (the user's global ones, such as git-lfs, stay). A trusted folder runs as git runs it.
fn git_cmd(dir: &Path, args: &[&str]) -> Command {
    git_cmd_in(dir, args, permissions::trusted(&state_dir(), dir))
}

fn git_cmd_in(dir: &Path, args: &[&str], trusted: bool) -> Command {
    wsl::inside(git_plain(dir, args, trusted))
}

/// `git_cmd_in` for a caller that adds variables: it calls `wsl::inside` after them.
fn git_plain(dir: &Path, args: &[&str], trusted: bool) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(["-c", "core.fsmonitor=false"]);
    if !trusted {
        c.envs(guard_env(dir));
    }
    let (i, sub) = subcommand(args);
    if matches!(sub, Some("diff" | "show" | "log")) {
        c.args(&args[..=i]).args(["--no-ext-diff", "--no-textconv"]).args(&args[i + 1..]);
    } else {
        c.args(args);
    }
    c
}

/// Git settings, as GIT_CONFIG_* variables, that keep a folder's own config from starting a command: its hooks and
/// fsmonitor are off, its filter drivers copy files as they are, nothing is signed, and the programs it names (ssh,
/// credential helpers, upload-pack, signing, merge drivers) are the user's own or git's. In the environment, not
/// `-c key=value`: a driver's name may hold a `=`, and the git that gh runs gets them too.
pub(crate) fn guard_env(dir: &Path) -> Vec<(String, String)> {
    let config = repo_config(dir);
    // a nested repo (a submodule's own .git) and a repo at a local path (a remote's receive-pack) read their own config
    // and hooks, not these: git never goes into the one, and never pushes to or fetches from the other
    let mut set: Vec<(String, String)> = [("core.hooksPath", "/dev/null"), ("core.fsmonitor", "false"), ("commit.gpgSign", "false"),
        ("tag.gpgSign", "false"), ("push.gpgSign", "false"), ("log.showSignature", "false"), ("protocol.ext.allow", "never"),
        ("protocol.file.allow", "never"), ("diff.ignoreSubmodules", "all"), ("status.submoduleSummary", "false"),
        ("submodule.recurse", "false"), ("fetch.recurseSubmodules", "false"), ("push.recurseSubmodules", "no")]
        .map(|(k, v)| (k.to_string(), v.to_string())).into();
    // a submodule's own `ignore` in .gitmodules would win over diff.ignoreSubmodules: each gets its own
    set.extend(submodule_names(dir).into_iter().map(|n| (format!("submodule.{n}.ignore"), "all".to_string())));
    set.extend(repo_filters_in(&config).into_iter()
        .flat_map(|n| [("clean", "cat"), ("smudge", "cat"), ("process", "")].map(|(k, v)| (format!("filter.{n}.{k}"), v.to_string()))));
    set.extend(repo_programs_in(&config));
    #[cfg(test)]
    if FILE_REMOTES.with(|f| f.get()) { set.retain(|(k, _)| k != "protocol.file.allow") }
    let mut env: Vec<_> = set.iter().enumerate()
        .flat_map(|(i, (k, v))| [(format!("GIT_CONFIG_KEY_{i}"), k.clone()), (format!("GIT_CONFIG_VALUE_{i}"), v.clone())])
        .collect();
    env.push(("GIT_CONFIG_COUNT".into(), set.len().to_string()));
    // git takes the first core.gitProxy it reads, the folder's before any set here; a set GIT_PROXY_COMMAND, even empty,
    // is read instead of them all. shortcut: the user's own gitProxy is dropped too in such a folder (git:// is rare)
    if config_entries(&config).iter().any(|e| !own_scope(e.0) && e.1 == "core.gitproxy") {
        env.push(("GIT_PROXY_COMMAND".into(), String::new()));
    }
    env
}

// a test's local bare repo stands in for GitHub: its folders are never trusted, and a path remote is refused there
#[cfg(test)]
thread_local! { pub(crate) static FILE_REMOTES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// The submodule names of the checkout `dir` is in, from its .gitmodules as git reads it: the file, else the index's,
/// else HEAD's.
fn submodule_names(dir: &Path) -> Vec<String> {
    let top = dir.ancestors().find(|d| fs::symlink_metadata(d.join(".git")).is_ok()).unwrap_or(dir);
    let file = top.join(".gitmodules");
    let sources: Vec<[String; 2]> = if fs::symlink_metadata(&file).is_ok() {
        vec![["--file".into(), file.to_string_lossy().into_owned()]]
    } else {
        vec![["--blob".into(), ":.gitmodules".into()], ["--blob".into(), "HEAD:.gitmodules".into()]]
    };
    for src in sources {
        // reading the index or a blob starts no fsmonitor and no fetch of a missing object
        let mut c = Command::new("git");
        c.arg("-C").arg(dir).env_remove("GIT_CONFIG_COUNT").env("GIT_NO_LAZY_FETCH", "1")
            .args(["-c", "core.fsmonitor=false", "config", "-z", "--name-only"]).args(&src)
            .args(["--get-regexp", r"^submodule\."]);
        let Some(o) = wsl::inside(c).no_grants().output().ok().filter(|o| o.status.success()) else { continue };
        let mut names: Vec<String> = String::from_utf8_lossy(&o.stdout).split('\0')
            .filter_map(|k| k.strip_prefix("submodule.")?.rsplit_once('.').map(|(n, _)| n.to_string())).collect();
        names.dedup();
        return names;
    }
    vec![]
}

/// The config lines `guard_env` looks at, with their scope (`git config --show-scope -z`): filter drivers, git-lfs's
/// own commands and the programs a config can name.
fn repo_config(dir: &Path) -> String {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).env_remove("GIT_CONFIG_COUNT")
        .args(["-c", "core.fsmonitor=false", "config", "--show-scope", "-z", "--get-regexp",
               r"^(filter\..+\.(clean|smudge|process)|lfs\.(customtransfer|extension)\..+|lfs\.standalonetransferagent|core\.(sshcommand|askpass|alternaterefscommand)|remote\..+\.(uploadpack|receivepack)|credential\.(.+\.)?helper|gpg\.(.+\.)?(program|defaultkeycommand)|merge\..+\.driver|core\.gitproxy|http\.(.+\.)?(proxy|sslverify)|remote\..+\.(proxy|proxyauthmethod)|http\.(.+\.)?(sslcainfo|sslcapath|sslcert|sslkey|sslbackend|pinnedpubkey|curloptresolve|proxysslcainfo|proxysslcert|proxysslkey|cookiefile|extraheader))$"]);
    wsl::inside(c).no_grants().output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// Filter drivers the folder's own config sets, not the user's global or system config.
fn repo_filters(dir: &Path) -> Vec<String> {
    repo_filters_in(&repo_config(dir))
}

/// (scope, key, value) of `git config --show-scope -z --get-regexp` output.
fn config_entries(text: &str) -> Vec<(&str, &str, &str)> {
    text.split('\0').collect::<Vec<_>>().chunks_exact(2)
        .map(|p| { let (k, v) = p[1].split_once('\n').unwrap_or((p[1], "")); (p[0], k, v) }).collect()
}

fn own_scope(scope: &str) -> bool {
    matches!(scope, "global" | "system")
}

/// What a program setting is when the user has none of their own: git's default, or one that runs nothing.
fn program_default(key: &str) -> Option<&'static str> {
    let (section, name) = (key.split('.').next()?, key.rsplit('.').next()?);
    Some(match (section, name) {
        ("core", "sshcommand") => "ssh",
        ("core", "askpass" | "alternaterefscommand") | ("credential", "helper") | ("gpg", "defaultkeycommand") => "",
        ("gpg", "program") => match key { "gpg.ssh.program" => "ssh-keygen", "gpg.x509.program" => "gpgsm", _ => "gpg" },
        ("merge", "driver") => "false",   // the folder's own merge driver: a conflict instead
        ("http", "proxy") => "",          // no proxy of the folder's own between git and the remote
        ("http", "sslverify") => "true",
        _ => return None,
    })
}

/// Each program the folder's own config names, set back to the user's own value or the default; a credential helper
/// list starts again (an empty value) with the user's own helpers. git keeps the first upload-pack or receive-pack a
/// remote names, the folder's, so with one of those no fetch or push goes at all.
fn repo_programs_in(text: &str) -> Vec<(String, String)> {
    let entries = config_entries(text);
    let (mut out, mut seen) = (vec![], vec![]);
    // likewise when the folder routes or trusts connections its own way: its own resolve list plus its own CA could hand
    // the user's saved sign-in to another server, and no safe value can be set back through the environment
    const ROUTES: [&str; 12] = ["sslcainfo", "sslcapath", "sslcert", "sslkey", "sslbackend", "pinnedpubkey", "curloptresolve",
        "proxysslcainfo", "proxysslcert", "proxysslkey", "cookiefile", "extraheader"];
    let routes = |k: &str| (k.starts_with("remote.") && [".uploadpack", ".receivepack", ".proxy", ".proxyauthmethod"].iter().any(|s| k.ends_with(s)))
        || (k.starts_with("http.") && k.rsplit('.').next().is_some_and(|n| ROUTES.contains(&n)));
    if entries.iter().any(|e| !own_scope(e.0) && routes(e.1)) {
        out.extend(["protocol.allow", "protocol.file.allow", "protocol.git.allow", "protocol.ssh.allow", "protocol.http.allow", "protocol.https.allow"]
            .map(|k| (k.to_string(), "never".to_string())));
    }
    for &(scope, key, _) in &entries {
        let Some(default) = program_default(key).filter(|_| !own_scope(scope) && !seen.contains(&key)) else { continue };
        seen.push(key);
        let mine: Vec<&str> = entries.iter().filter(|e| own_scope(e.0) && e.1 == key).map(|e| e.2).collect();
        if key.starts_with("credential.") {
            out.push((key.to_string(), String::new()));
            out.extend(mine.iter().map(|v| (key.to_string(), v.to_string())));
        } else {
            out.push((key.to_string(), mine.last().copied().unwrap_or(default).to_string()));
        }
    }
    out
}

/// The repo's own drivers in `git config --show-scope -z` output. Its git-lfs lines (`git lfs install --local`) stay
/// when the user has git-lfs set up themselves: then they start nothing the user's own setup would not. Unless the repo
/// sets git-lfs's own commands (transfer agents, extensions): then git-lfs, the user's included, copies as it is.
fn repo_filters_in(text: &str) -> Vec<String> {
    const LFS: [&str; 3] = ["git-lfs clean -- %f", "git-lfs smudge -- %f", "git-lfs filter-process"];
    let entries = config_entries(text);
    let own = own_scope;
    let lfs_runs = entries.iter().any(|&(s, k, _)| !own(s) && k.starts_with("lfs."));
    let users_lfs = !lfs_runs && entries.iter().any(|&(s, k, v)| own(s) && k.starts_with("filter.lfs.") && LFS.contains(&v));
    let mut names = Vec::new();
    for &(scope, key, value) in &entries {
        let name = key.strip_prefix("filter.").and_then(|k| k.rsplit_once('.')).map(|(n, _)| n.to_string());
        match name {
            Some(n) if !own(scope) && !(users_lfs && LFS.contains(&value)) && !names.contains(&n) => names.push(n),
            _ => {}
        }
    }
    if lfs_runs && !names.iter().any(|n| n == "lfs") {
        names.insert(0, "lfs".into());
    }
    names
}

/// `git version` output of git 2.31 or newer: older git ignores GIT_CONFIG_COUNT, so a repo's filters would run.
fn git_new_enough(version: &str) -> bool {
    let mut v = version.split_whitespace().nth(2).unwrap_or("").split('.').map(|n| n.parse::<u32>().unwrap_or(0));
    (v.next().unwrap_or(0), v.next().unwrap_or(0)) >= (2, 31)
}

/// Run git in `dir` and return stdout; a failure returns git's own message.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_in(dir, args, permissions::trusted(&state_dir(), dir))
}

/// Git is there and new enough. Only a yes is kept: git installed or updated while the app runs counts at once.
pub(crate) fn git_ok() -> Result<(), String> {
    static OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !OK.load(std::sync::atomic::Ordering::Relaxed) {
        let mut c = Command::new("git");
        c.arg("version");
        let ok = wsl::inside(c).no_grants().output().is_ok_and(|o| git_new_enough(&String::from_utf8_lossy(&o.stdout)));
        if !ok {
            return Err("the app needs git 2.31 or newer".into());
        }
        OK.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

/// Windows gives a folder inside WSL with a `\` at its end, so that one does not count.
fn same_folder(a: &Path, b: &Path) -> bool {
    let name = |p: &Path| p.to_string_lossy().trim_end_matches(std::path::is_separator).to_string();
    name(a).eq_ignore_ascii_case(&name(b))
}

/// Everything in a project's `.practorum` folder was made by the app or the engine, so no link is followed there: a command that
/// worked in such a checkout could have left one in its place. Above it a link is the user's own (gitutil.py `real`).
fn still_there(dir: &Path) -> Result<(), String> {
    let state = state_dir();   // the app's own folder: a link in it is the user's
    let Some(base) = dir.ancestors().filter(|d| d.file_name().is_some_and(|n| n == ".practorum") && *d != state).last() else { return Ok(()) };
    let (Ok(now), Ok(top), Ok(rest)) = (dir.canonicalize(), base.canonicalize(), dir.strip_prefix(base)) else { return Ok(()) };
    let made = if rest.as_os_str().is_empty() { top } else { top.join(rest) };
    if same_folder(&now, &made) {
        return Ok(());
    }
    Err(format!("{} is not the folder that was made here: it was moved or replaced by a link, so nothing is done in it", dir.display()))
}

fn git_in(dir: &Path, args: &[&str], trusted: bool) -> Result<String, String> {
    git_ok()?;
    still_there(dir)?;
    // with its filters off, a write would store files unfiltered (an encrypted or cleaned file in the clear)
    const WRITES: [&str; 14] = ["add", "commit", "worktree", "switch", "checkout", "reset", "stash", "merge", "rebase",
                                "cherry-pick", "apply", "restore", "revert", "pull"];
    if !trusted && subcommand(args).1.is_some_and(|s| WRITES.contains(&s)) && !repo_filters(dir).is_empty() {
        return Err("This folder's own git filters do not run until you trust it, so the app changes no files here: \
                    trust the folder first".into());
    }
    let out = git_cmd_in(dir, args, trusted).no_grants().output().map_err(|e| format!("could not run git: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { err });
    }
    Ok(wsl::git_output(args, String::from_utf8_lossy(&out.stdout).into_owned()))
}

/// A folder the app may run git in: an existing directory inside a work tree.
fn git_dir(cwd: &str) -> Result<PathBuf, String> {
    let dir = PathBuf::from(cwd);
    if cwd.is_empty() || !dir.is_dir() {
        return Err("no folder to look at".into());
    }
    match git(&dir, &["rev-parse", "--is-inside-work-tree"]) {
        Ok(s) if s.trim() == "true" => Ok(dir),
        _ => Err(format!("{cwd} is not a git repository")),
    }
}

const DIFF_CAP: usize = 2_000_000;   // a bigger diff is cut, and says so

/// A unified diff. With `from` and `to` (commit ids): what changed between them, e.g. a whole run.
/// Without: the uncommitted changes of the folder, new untracked files included.
#[tauri::command(async)]
fn git_diff(cwd: String, from: Option<String>, to: Option<String>) -> Result<Value, String> {
    permissions::known(&cwd)?;
    let dir = git_dir(&cwd)?;
    let rev = |r: &str| r.len() >= 7 && r.len() <= 64 && r.chars().all(|c| c.is_ascii_hexdigit());
    let mut text = match (from.as_deref(), to.as_deref()) {
        (Some(a), Some(b)) if rev(a) && rev(b) => git(&dir, &["diff", "--no-color", "--no-ext-diff", "-M", a, b, "--"])?,
        (Some(a), None) if rev(a) => work_diff(&dir, a)?,   // the folder now against a commit, e.g. where the branch began
        (Some(_), _) | (_, Some(_)) => return Err("bad commit id".into()),
        _ if git(&dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok() => work_diff(&dir, "HEAD")?,
        _ => work_diff(&dir, "")?,
    };
    let truncated = text.len() > DIFF_CAP;
    if truncated {
        let mut cut = DIFF_CAP;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    Ok(json!({ "generated": diffs::generated(&dir, &text), "diff": text, "truncated": truncated }))
}

/// The folder's files against `base` (none: no commit yet), new untracked files included.
fn work_diff(dir: &Path, base: &str) -> Result<String, String> {
    let mut t = if base.is_empty() { String::new() } else { git(dir, &["diff", "--no-color", "--no-ext-diff", "-M", base, "--"])? };
    let untracked = git(dir, &["ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
    for path in untracked.split('\0').filter(|p| !p.is_empty()).take(200) {
        if t.len() > DIFF_CAP {
            break;
        }
        // --no-index exits 1 when the files differ, which is the point here
        if let Ok(o) = git_cmd(dir, &["diff", "--no-color", "--no-index", "--", "/dev/null", path]).no_grants().output() {
            t.push_str(&String::from_utf8_lossy(&o.stdout));
        }
    }
    Ok(t)
}

/// A ref the app hands to git: a hex commit id, or a branch name `git check-ref-format` would take.
/// Never an option: nothing that starts with `-`.
fn valid_ref(r: &str) -> bool {
    let hex = (7..=64).contains(&r.len()) && r.chars().all(|c| c.is_ascii_hexdigit());
    hex || (!r.is_empty() && r.len() <= 200 && r != "@" && !r.starts_with(['-', '/']) && !r.ends_with(['/', '.'])
        && !r.ends_with(".lock") && !r.contains("..") && !r.contains("@{") && !r.contains("//")
        && !r.split('/').any(|p| p.starts_with('.'))
        && r.chars().all(|c| !c.is_control() && !" ~^:?*[\\".contains(c)))
}

/// The tree of a commit with no parent: what the first commit's diff starts from.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The folder's recent commits, newest first: `sha`, `parent` (the empty tree for a first commit), `subject`, `when`.
#[tauri::command(async)]
fn git_commits(cwd: String) -> Result<Vec<Value>, String> {
    permissions::known(&cwd)?;
    let dir = git_dir(&cwd)?;
    if git(&dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_err() {
        return Ok(vec![]);   // no commit yet
    }
    let out = git(&dir, &["log", "-n", "20", "--no-color", "--format=%H%x1f%P%x1f%s%x1f%cr", "HEAD", "--"])?;
    Ok(out.lines().filter_map(|l| {
        let mut p = l.split('\x1f');
        let (sha, parents, subject, when) = (p.next()?, p.next()?, p.next()?, p.next()?);
        Some(json!({ "sha": sha, "parent": parents.split(' ').next().filter(|s| !s.is_empty()).unwrap_or(EMPTY_TREE),
                     "subject": subject, "when": when }))
    }).collect())
}

/// Where the current branch left `base` (default: origin's default branch, else main or master).
/// Returns `{branch, base}` with `base` a commit id, for `git_diff`.
#[tauri::command(async)]
fn git_merge_base(cwd: String, base: Option<String>) -> Result<Value, String> {
    permissions::known(&cwd)?;
    let dir = git_dir(&cwd)?;
    let branch = match base.filter(|b| !b.is_empty()) {
        Some(b) => b,
        None => default_branch(&dir)?,
    };
    if !valid_ref(&branch) {
        return Err("bad branch name".into());
    }
    let sha = git(&dir, &["rev-parse", "--verify", "-q", "--end-of-options", &format!("{branch}^{{commit}}")])
        .map_err(|_| format!("no branch {branch}"))?;
    let mb = git(&dir, &["merge-base", "HEAD", sha.trim()]).map_err(|_| format!("this branch shares no history with {branch}"))?;
    Ok(json!({ "branch": branch, "base": mb.trim() }))
}

fn default_branch(dir: &Path) -> Result<String, String> {
    if let Ok(s) = git(dir, &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"]) {
        if valid_ref(s.trim()) {
            return Ok(s.trim().to_string());
        }
    }
    ["main", "master"].into_iter().find(|b| git(dir, &["rev-parse", "--verify", "-q", &format!("refs/heads/{b}")]).is_ok())
        .map(String::from).ok_or_else(|| "no default branch: origin/HEAD, main and master are all missing".into())
}

/// Commit every change in the folder, or only `paths` (other staged changes stay out), and push it, if asked.
/// Returns a one-line summary.
#[tauri::command(async)]
fn git_commit(cwd: String, message: String, push: Option<bool>, paths: Option<Vec<String>>, allow_secrets: Option<String>) -> Result<String, String> {
    permissions::known(&cwd)?;
    let dir = git_dir(&cwd)?;
    let message = message.trim();
    if message.is_empty() {
        return Err("write a commit message".into());
    }
    if git(&dir, &["status", "--porcelain"])?.trim().is_empty() {
        return Err("nothing to commit".into());
    }
    let push_too = push.unwrap_or(false);
    let place = if push_too { "committed or pushed" } else { "committed" };
    match paths {
        Some(p) => gitx::commit_paths(&dir, message, &p, |only| secretscan::check_paths(&state_dir(), &dir, only, push_too, allow_secrets.as_deref(), place))?,
        None => {
            // a commit that does not happen (the scan stops it, a hook fails) leaves the index as it was: partial staging stays
            let real = PathBuf::from(git(&dir, &["rev-parse", "--path-format=absolute", "--git-path", "index"])?.trim());
            let saved = fs::read(&real).ok();
            let done = git(&dir, &["add", "-A"]).and_then(|_| secretscan::check(&state_dir(), &dir, true, push_too, allow_secrets.as_deref(), place))
                .and_then(|_| git(&dir, &["commit", "-q", "-m", message]).map(|_| ()));
            if done.is_err() {
                let tmp = real.with_extension("practorum-restore");
                let _ = match &saved { Some(b) => fs::write(&tmp, b).and_then(|_| fs::rename(&tmp, &real)), None => fs::remove_file(&real) };
            }
            done?
        }
    }
    let sha = git(&dir, &["rev-parse", "--short", "HEAD"])?.trim().to_string();
    if push_too {
        git(&dir, &["push", "-u", "origin", "HEAD"]).map_err(|e| format!("committed {sha}, but the push failed: {e}"))?;
        return Ok(format!("Committed and pushed {sha}"));
    }
    Ok(format!("Committed {sha}"))
}

/// `gh` arguments for a pull request of the current branch; a draft is not ready for review yet. `base`: the branch
/// to merge into (a stacked PR), checked; `title`: the user's own title (its body then comes on stdin), else --fill.
fn gh_pr_args(draft: bool, base: Option<&str>, title: Option<&str>) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = match title {
        Some(t) => vec!["pr".into(), "create".into(), format!("--title={t}"), "--body-file".into(), "-".into()],
        None => vec!["pr".into(), "create".into(), "--fill".into()],
    };
    if draft {
        args.push("--draft".into());
    }
    if let Some(b) = base {
        if !valid_ref(b) || b.contains(char::is_whitespace) {
            return Err("bad base branch".into());
        }
        args.push(format!("--base={b}"));
    }
    Ok(args)
}

/// The `gh pr create` command and its stdin: the user's body when they gave a title (never an argument), else nothing.
fn gh_pr_command(dir: &Path, draft: bool, base: Option<&str>, title: Option<&str>, body: Option<&str>) -> Result<(Command, String), String> {
    let title = title.map(str::trim).filter(|t| !t.is_empty());
    let mut gh = Command::new("gh");
    gh.current_dir(dir).args(gh_pr_args(draft, base, title)?);
    if !permissions::trusted(&state_dir(), dir) {
        gh.envs(guard_env(dir));   // gh pushes with git: the repo's pre-push hook stays off
    }
    Ok((wsl::inside(gh), if title.is_some() { body.unwrap_or("").to_string() } else { String::new() }))
}

/// Open a pull request (or a draft) for the folder's current branch with the user's own `gh`. Returns its URL.
#[tauri::command(async)]
fn git_pr(cwd: String, draft: Option<bool>, base: Option<String>, title: Option<String>, body: Option<String>, allow_secrets: Option<String>) -> Result<String, String> {
    permissions::known(&cwd)?;
    let dir = git_dir(&cwd)?;
    secretscan::check(&state_dir(), &dir, false, true, allow_secrets.as_deref(), "pushed")?;   // gh pushes the branch
    let (gh, stdin) = gh_pr_command(&dir, draft.unwrap_or(false), base.as_deref().filter(|b| !b.is_empty()), title.as_deref(), body.as_deref())?;
    gh_pr_run(gh, &stdin)
}

/// Run `gh pr create` (it pushes, then asks GitHub) within the limit of a gh that moves a branch: the PR's URL.
fn gh_pr_run(gh: Command, stdin: &str) -> Result<String, String> {
    let limit = reviews::GH_NET_LIMIT;
    let out = codehost::output_within(gh, Some(stdin), limit).map_err(|e| format!("could not run gh (is the GitHub CLI installed?): {e}"))?
        .ok_or_else(|| format!("gh did not answer within {} s and was stopped: check the network and try again", limit.as_secs()))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { text } else { err });
    }
    Ok(text.lines().last().unwrap_or("").to_string())
}

/// Resume a paused run, paused by the user or on a usage limit: the waiting engine sees the marker and goes on.
#[tauri::command(async)]
fn wake_run(space: String) -> Result<(), String> {
    if !valid_space(&space) {
        return Err("bad run space".into());
    }
    permissions::known(&space)?;
    let sp = Path::new(&space);
    if run_state(sp) != "paused" {
        return Err("this run is not paused".into());
    }
    // wake before the pause marker goes: the engine clears both, so no stale wake is left for a later pause
    if terminal(sp).as_deref() == Some("run_paused") {
        fs::write(sp.join("run.wake"), "1").map_err(|e| e.to_string())?;
    }
    match fs::remove_file(sp.join("run.pause")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// Pause a running run: the builds in flight finish and land, then no new one starts until Resume.
#[tauri::command(async)]
fn pause_run(space: String) -> Result<(), String> {
    if !valid_space(&space) {
        return Err("bad run space".into());
    }
    permissions::known(&space)?;
    let sp = Path::new(&space);
    if !matches!(run_state(sp), "running" | "merge_waiting") {
        return Err("only a running run can be paused".into());
    }
    fs::write(sp.join("run.pause"), "1").map_err(|e| e.to_string())
}

/// A feature id as the engine writes it (safe_id): a plain file name.
fn valid_feature_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 120 && !id.starts_with('.')
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// Skip one feature of a running run: the engine reads `skip/<id>` between batches, so nothing is half merged.
/// Features that depend on it are skipped too. A build of it in progress finishes and is dropped.
#[tauri::command(async)]
fn skip_feature(space: String, feature: String) -> Result<(), String> {
    if !valid_space(&space) || !valid_feature_id(&feature) {
        return Err("bad run space or feature".into());
    }
    permissions::known(&space)?;
    let sp = Path::new(&space);
    if !matches!(run_state(sp), "running" | "paused" | "merge_waiting") {
        return Err("only a feature of a running run can be skipped".into());
    }
    let plan = read_json(&sp.join("documents").join("features.json")).unwrap_or(json!({}));
    let f = plan["features"].as_array().into_iter().flatten().find(|f| f["id"] == feature.as_str())
        .ok_or_else(|| format!("the plan has no feature {feature}"))?;
    match f["status"].as_str() {
        Some("validated") => return Err(format!("{feature} is already merged")),
        Some("skipped") => return Err(format!("{feature} is already skipped")),
        _ => {}
    }
    fs::create_dir_all(sp.join("skip")).and_then(|_| fs::write(sp.join("skip").join(&feature), ""))
        .map_err(|e| e.to_string())
}

/// Stop a running run: mark it stopped, then signal its whole process group.
#[tauri::command(async)]
fn stop_run(space: String) -> Result<(), String> {
    if !valid_space(&space) {
        return Err("bad run space".into());
    }
    permissions::known(&space)?;
    let sp = Path::new(&space);
    // marker first: a poll during the grace period must read "stopped", not a dead engine
    let marked = fs::write(sp.join("run.stopped"), "1");
    stop_engine(&sp.join("run.pid"), 15_000);   // a run that stops its services and worktrees exits well before
    marked.map_err(|e| e.to_string())
}

/// Open a GitHub PR for a finished run (shells the user's own `gh` via practorum.cli).
/// Returns the PR URL on success, or a clear one-line message (no gh, no remote, …).
/// `async`: git push + gh take seconds; a plain command would freeze the window.
#[tauri::command(async)]
fn open_pr(repo: String, space: String, base: Option<String>, draft: Option<bool>, line: Option<bool>,
           home_override: Option<String>) -> Result<String, String> {
    if !valid_space(&space) {
        return Err("bad run space".into());
    }
    let home = engine_home_of(home_override)?;
    let mut cmd = practorum_py(&home);
    cmd.arg("pr")
        .arg("--repo").arg(&repo)
        .arg("--space").arg(&space);
    if let Some(b) = base.filter(|s| !s.is_empty()) {
        if !valid_ref(&b) {
            return Err("bad base branch".into());
        }
        cmd.arg(format!("--base={b}"));
    }
    if draft.unwrap_or(false) {
        cmd.arg("--draft");
    }
    if line == Some(false) {
        cmd.arg("--no-line");
    }
    // it pushes from the repo, as a run starts there: only in a folder the user trusts (a remote at a local path runs
    // that repo's own hooks)
    permissions::known(&repo)?;
    permissions::known(&space)?;
    permissions::require_trusted_in(&state_dir(), &repo)?;
    cmd.env("PYTHONPATH", &home);
    let out = cmd.no_grants().output().map_err(|e| format!("could not run pr: {e}"))?;
    let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if msg.is_empty() {
        return Err(if err.is_empty() { "no output from pr".into() } else { err });
    }
    Ok(msg)
}

/// Turn a pasted issue (text or URL) into a run brief (via practorum.cli intake).
#[tauri::command(async)]
fn brief_from_issue(text: String, home_override: Option<String>) -> Result<String, String> {
    let home = engine_home_of(home_override)?;
    let mut cmd = practorum_py(&home);
    cmd.arg("intake").arg("--text").arg("-");
    intake::hand_over(&mut cmd);
    let out = run_with_stdin(cmd, &text).map_err(|e| format!("could not run intake: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

// ---------- worktree setup (per repo) ----------
/// The app's own state folder (`PRACTORUM_STATE`, else `~/.practorum`): never inside a repo.
fn state_dir() -> PathBuf {
    #[cfg(test)]   // tests, and the engines they start, never touch the person's own state
    return std::env::temp_dir().join(format!("practorum-test-state-{}", std::process::id()));
    #[cfg(not(test))]
    state_dir_of(std::env::var("PRACTORUM_STATE").ok(), &std::env::var("HOME").unwrap_or_default())
}

/// An empty PRACTORUM_STATE is unset, as the engine reads it (else it would be a folder relative to the app's).
fn state_dir_of(var: Option<String>, home: &str) -> PathBuf {
    var.filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| Path::new(home).join(".practorum"))
}

/// `<state>/<folder>/<repo path, with / as %2F>.json`: one repo's settings in the app's state (worktrees,
/// services, permissions), the names the engine reads.
fn repo_file(state: &Path, folder: &str, repo: &str) -> PathBuf {
    let real = fs::canonicalize(repo).unwrap_or_else(|_| PathBuf::from(repo));
    state.join(folder).join(format!("{}.json", path_name(&real.to_string_lossy())))
}

/// A path as one file name. On Windows it is the path the engine sees inside WSL, so both name the same file.
fn path_name(path: &str) -> String {
    let path = if cfg!(windows) { wsl::to_wsl(path) } else { path.to_string() };
    // `\` and `:` too: a Windows path that is not translated must not leave the folder
    path.replace('%', "%25").replace('/', "%2F").replace('\\', "%5C").replace(':', "%3A")
}

/// A copy entry must stay inside the repo: relative, with no `..` step.
fn inside_repo(p: &str) -> bool {
    let path = Path::new(p);
    !p.trim().is_empty()
        && !path.is_absolute()
        && path.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir))
}

// ---------- automations ----------
fn practorum_py(home: &Path) -> Command {
    practorum_module(home, "practorum.cli")
}

/// `python3 -m <module>` (see `python`) of the engine in `home`, with the model sources (every engine start goes through here).
pub(crate) fn practorum_module(home: &Path, module: &str) -> Command {
    let mut cmd = engine_module(home, module);
    pass_providers(&mut cmd, providers::engine_env());
    if module == "practorum.qa" {
        run_secrets::hand_over(&mut cmd);
    }
    cmd
}

/// The engine CLI for spawn_engine, which adds the model sources it read before taking the state lock.
pub(crate) fn engine_py(home: &Path) -> Command {
    engine_module(home, "practorum.cli")
}

#[cfg(windows)]
fn engine_module(home: &Path, module: &str) -> Command {
    wsl::engine(home, module)
}

#[cfg(not(windows))]
fn engine_module(home: &Path, module: &str) -> Command {
    let mut cmd = Command::new(python());
    // -B: no __pycache__ written next to the engine; inside the signed app that would break its seal
    cmd.current_dir(home).env("PYTHONPATH", home).arg("-B").arg("-m").arg(module);
    #[cfg(test)]
    cmd.env("PRACTORUM_STATE", state_dir());
    cmd
}

/// The model sources with their keys go to the engine on an inherited pipe (its descriptor 3, named by
/// PRACTORUM_PROVIDERS_FD), never in its environment: `ps eww` and the start environment the kernel keeps would show
/// them to any command of the user, sandboxed ones too. practorum/providers.py reads and closes it at import.
#[cfg(unix)]
fn pass_providers(cmd: &mut Command, sources: Option<String>) {
    use std::os::fd::AsRawFd as _;
    let Some(text) = sources else { return };
    let Ok((read, mut write)) = std::io::pipe() else { return };
    // off-thread: a list the pipe cannot hold waits for the engine; the write fails and ends once no reader is left.
    // One line (JSON has no raw newline): the engine reads up to it, so a copy of the write end that another child got
    // while the pipe was being made (macOS sets close-on-exec after pipe()) cannot keep it waiting for an end of file
    std::thread::spawn(move || { let _ = write.write_all(format!("{text}\n").as_bytes()); });
    cmd.env(grants::HANDED_ON, "3");
    let fd = read.as_raw_fd();
    // SAFETY: only async-signal-safe calls (fcntl, dup2) between fork and exec
    unsafe {
        cmd.pre_exec(move || {
            let _owned = &read;   // the read end lives as long as the command
            // dup2 onto itself would keep close-on-exec set
            let ok = if fd == 3 { libc::fcntl(3, libc::F_SETFD, 0) } else { libc::dup2(fd, 3) };
            if ok < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
        });
    }
}

/// Windows: no pipe reaches a program inside WSL but its stdin, which is the engine's own; a file it deletes does.
#[cfg(not(unix))]
fn pass_providers(cmd: &mut Command, sources: Option<String>) {
    if let Some(v) = sources.and_then(|p| serde_json::from_str(&p).ok()) {
        wsl::hand(cmd, "PRACTORUM_PROVIDERS_FILE", &v);
    }
}

/// Run a command with `input` on stdin: user text never becomes an argument or a temp file.
fn run_with_stdin(mut cmd: Command, input: &str) -> std::io::Result<std::process::Output> {
    use std::process::Stdio;
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).no_grants().spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        // a child that exits without reading closes the pipe: its stderr below says why
        match stdin.write_all(input.as_bytes()) {
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => return Err(e),
            _ => {}
        }
    }
    child.wait_with_output()
}

/// The agent calls running now that the window can cancel, by the id it gave each: the process group each leads.
/// 0: cancelled before it started, so it does not start; the time says when, so an id that never starts is dropped.
static CALLS: LazyLock<Mutex<HashMap<String, (i32, std::time::Instant)>>> = LazyLock::new(Default::default);
const CALL_CANCELLED: &str = "cancelled";
const CALL_MARK_KEPT: Duration = Duration::from_secs(600);

/// `run_with_stdin` for an agent call the window may cancel by `call`. The command leads a process group of its own,
/// so the cancel ends it with all it started in that group; the agent CLI the engine starts in a session of its own
/// is ended by the engine's watcher (practorum/procs.py) once the engine is gone.
fn run_cancellable(mut cmd: Command, input: &str, call: &str) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    if call.is_empty() || call.len() > 64 || !call.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("bad call id".into());
    }
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = {
        // listed under the lock it is started under: a cancel finds it, or finds that it was never started
        let mut calls = CALLS.lock().unwrap_or_else(|e| e.into_inner());
        match calls.get(call) {
            Some((0, _)) => { calls.remove(call); return Err(CALL_CANCELLED.into()) }
            Some(_) => return Err("that call is already running".into()),
            None => {}
        }
        let child = cmd.no_grants().spawn().map_err(|e| format!("could not start the agent call: {e}"))?;
        calls.insert(call.to_string(), (child.id() as i32, std::time::Instant::now()));
        child
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());   // a child that exits (or is ended) without reading: its result says why
    }
    let out = child.wait_with_output();
    if CALLS.lock().unwrap_or_else(|e| e.into_inner()).remove(call).is_none() {
        return Err(CALL_CANCELLED.into());   // the cancel took it out: what it printed is not wanted
    }
    out.map_err(|e| format!("could not run the agent call: {e}"))
}

/// End the agent call `call` (Describe it closed): its whole process group. One not started yet never starts.
#[tauri::command]
fn cancel_agent_call(call: String) {
    let mut calls = CALLS.lock().unwrap_or_else(|e| e.into_inner());
    match calls.remove(&call) {
        Some((pid, _)) if pid > 0 => kill_tree(pid),
        _ => {
            // a mark of a call cancelled first (an id is used once); one whose call never came is dropped later
            calls.retain(|_, (pid, at)| *pid > 0 || at.elapsed() < CALL_MARK_KEPT);
            calls.insert(call, (0, std::time::Instant::now()));
        }
    }
}

/// Every automation; the engine's error when it cannot list them (the page shows it, not an empty list).
#[tauri::command(async)]
fn list_automations(home_override: Option<String>) -> Result<Vec<Value>, String> {
    json_list(automation_cli(home_override, &["list".into()], "")?)
}

fn json_list(text: String) -> Result<Vec<Value>, String> {
    json_of(text)?.as_array().cloned().map(|l| l.into_iter().map(app_paths).collect())
        .ok_or_else(|| "unexpected answer from the engine: not a list".into())
}

/// An entry the engine wrote, its folders as the app keeps them.
fn app_paths(mut v: Value) -> Value {
    for k in ["repo", "space"] {
        if let Some(p) = v[k].as_str().map(wsl::from_wsl) { v[k] = p.into() }
    }
    v
}

/// The saved automations by name (the engine's file).
pub(crate) fn automations(state: &Path) -> serde_json::Map<String, Value> {
    read_json(&state.join("automations.json")).and_then(|v| v.as_object().cloned()).unwrap_or_default()
        .into_iter().map(|(k, v)| (k, app_paths(v))).collect()
}

/// The `automation install` settings `create_automation` passes from `extra` (each as `--<key>=<value>`, empty
/// included: an empty model, effort, folder or description removes it).
const AUTOMATION_EXTRA: [&str; 22] = ["schedule", "branch", "filter-path", "filter-op", "filter-value", "per-hour",
                                      "model", "effort", "cwd", "description", "visualization", "memory", "evolve", "action", "channels",
                                      "track", "emoji", "merge-approval", "does",   // wave 4: track; wave 14: emoji; app tasks: does
                                      "cloud-trigger", "cloud-source", "cloud-address"];   // triggers.rs; the address goes by the environment

/// Create, or replace (edit) by name. The schedule is for `cron`: `at` + `days`, or `every_minutes`
/// (also a `github` poll interval), or `extra.schedule` (a cron expression or plain words).
/// `ask`: stop at the plan for approval (unset: the engine's default). `after` + `on` for a chained automation,
/// `body` for a webhook, `event` + `label` for github; the rest in `extra` (see AUTOMATION_EXTRA).
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn create_automation(kind: String, repo: String, brief: String, name: String, engine: String,
                     at: Option<String>, days: Option<Vec<String>>, every_minutes: Option<u32>,
                     ask: Option<bool>, after: Option<String>, on: Option<String>, body: Option<bool>,
                     event: Option<String>, label: Option<String>,
                     extra: Option<std::collections::BTreeMap<String, String>>,
                     home_override: Option<String>) -> Result<String, String> {
    permissions::known(&repo)?;
    automation_repo_trusted(&state_dir(), &repo)?;
    if extra.as_ref().and_then(|e| e.get("model")).is_some_and(|m| m.starts_with('@')) {
        // launchd fires it with no app to hand over the sources' keys (practorum_module)
        return Err("an automation also runs while the app is closed, where model sources are not available: pick one of the engine's own models".into());
    }
    if extra.as_ref().and_then(|e| e.get("does")).is_some_and(|d| !d.is_empty()) {
        return Err("an app task is saved together with its apps (save_app_task)".into());
    }
    install_automation(kind, repo, brief, name, engine, at, days, every_minutes, ask, after, on, body, event, label, extra, home_override)
}

/// An automation that does a task in the user's apps, or one that a cloud event starts (triggers.rs), as create_automation takes it.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppTask {
    kind: String,
    repo: String,
    brief: String,
    name: String,
    engine: String,
    at: Option<String>,
    days: Option<Vec<String>>,
    every_minutes: Option<u32>,
    after: Option<String>,
    on: Option<String>,
    extra: Option<std::collections::BTreeMap<String, String>>,
    home_override: Option<String>,
}

/// The apps of an app task's own list, and its answer when nobody is there (None: as in Settings).
#[derive(serde::Deserialize)]
struct TaskRules {
    apps: Vec<String>,
    nobody: Option<desk::rules::Nobody>,
}

/// The settings an app task is saved with. Text from outside never starts one, and only Claude Code does one: Codex also starts
/// the MCP servers of its own settings, outside the gate (practorum/app_task.py `CLAUDE_ONLY`).
fn app_task_extra(kind: &str, engine: &str, extra: Option<std::collections::BTreeMap<String, String>>) -> Result<std::collections::BTreeMap<String, String>, String> {
    if matches!(kind, "webhook" | "github" | "slack" | "cloud") {
        return Err("an app task never starts from outside text (a webhook, GitHub, Slack or a cloud event): pick a schedule, a folder that changes, a commit or another automation".into());
    }
    if engine != "claude-code" {
        return Err("App tasks need Claude Code for now: Codex also starts the tools of its own settings, which Practorum cannot hold back.".into());
    }
    let mut extra = extra.unwrap_or_default();
    extra.insert("does".into(), "app-task".into());
    Ok(extra)
}

/// A task's text as the engine keeps it: Python reads its input with universal newlines.
fn engine_brief(brief: &str) -> String {
    brief.replace("\r\n", "\n").replace('\r', "\n")
}

/// Save an app task and the apps it may use: both, or neither (desk/rules.rs `save_task`). What gives agents more waits for the
/// user's yes in a dialog of the system. The app keeps what it saved, so a change in a file is refused when it fires.
#[tauri::command(async)]
fn save_app_task(app: tauri::AppHandle, automation: AppTask, rules: TaskRules) -> Result<Value, String> {
    let a = automation;
    permissions::known(&a.repo)?;
    automation_repo_trusted(&state_dir(), &a.repo)?;
    if a.extra.as_ref().and_then(|e| e.get("model")).is_some_and(|m| m.starts_with('@')) {
        return Err("an automation also runs while the app is closed, where model sources are not available: pick one of the engine's own models".into());
    }
    let extra = app_task_extra(&a.kind, &a.engine, a.extra)?;
    let brief = engine_brief(&a.brief);
    let state = state_dir();
    let new = !automations(&state).contains_key(&a.name);
    let installed = std::cell::Cell::new(false);
    let saved = desk::rules::save_task(&app, &a.name, &a.repo, &rules.apps, rules.nobody, || {
        install_automation(a.kind.clone(), a.repo.clone(), brief.clone(), a.name.clone(), a.engine.clone(), a.at, a.days, a.every_minutes, None,
                           a.after, a.on, None, None, None, Some(extra), a.home_override.clone())?;
        installed.set(true);
        let entry = automations(&state).remove(&a.name)
            .filter(|e| e["does"] == "app-task" && e["kind"] == a.kind.as_str() && e["engine"] == a.engine.as_str())
            .ok_or("the automation changed while it was saved: save it again")?;
        Ok(desk::rules::Tied::of(&entry, &desk::rules::sha(&brief)))
    });
    if saved.is_err() && installed.get() && new {   // neither: the one the engine saved goes again
        let _ = delete_automation(a.name.clone(), a.home_override);
    }
    saved.map(|()| desk::rules::desk_rules())
}

#[allow(clippy::too_many_arguments)]
fn install_automation(kind: String, repo: String, brief: String, name: String, engine: String,
                      at: Option<String>, days: Option<Vec<String>>, every_minutes: Option<u32>,
                      ask: Option<bool>, after: Option<String>, on: Option<String>, body: Option<bool>,
                      event: Option<String>, label: Option<String>,
                      extra: Option<std::collections::BTreeMap<String, String>>,
                      home_override: Option<String>) -> Result<String, String> {
    let home = engine_home_of(home_override)?;
    let trigger = triggers::of(&name);
    let mut cmd = practorum_py(&home);
    cmd.arg("automation").arg("install")
        .arg(format!("--kind={kind}"))
        .arg(format!("--repo={repo}"))
        .arg("--brief=-")
        .arg(format!("--engine={engine}"))
        .arg(format!("--name={name}"));   // `=` form: a value that starts with "-" stays a value
    if let Some(at) = at {
        cmd.arg(format!("--at={at}"));
    }
    if let Some(days) = days {
        cmd.arg(format!("--days={}", days.join(",")));
    }
    if let Some(n) = every_minutes {
        cmd.arg(format!("--every-minutes={n}"));
    }
    let on_off = |b: Option<bool>| b.map(|b| if b { "on" } else { "off" }.to_string());
    let flags = [("--ask", on_off(ask)), ("--after", after), ("--on", on), ("--body", on_off(body)),
                 ("--event", event), ("--label", label)];
    for (flag, value) in flags {
        if let Some(v) = value.filter(|s| !s.is_empty()) {
            cmd.arg(format!("{flag}={v}"));   // one argument: a value can never pass for a flag
        }
    }
    for (key, value) in extra.unwrap_or_default() {
        if !AUTOMATION_EXTRA.contains(&key.as_str()) {
            return Err(format!("unknown automation setting {key:?}"));
        }
        if key == "cloud-address" {   // who knows it can send events: other users of this computer see arguments
            cmd.env("PRACTORUM_CLOUD_ADDRESS", value);
            continue;
        }
        cmd.arg(format!("--{key}={value}"));
    }
    let out = run_with_stdin(cmd, &brief).map_err(|e| format!("could not create automation: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    triggers::drop_unused(trigger, &name);
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// An automation runs agents in its repo, unattended: it is saved, drafted and run only for a repo the user trusts, as
/// a run starts only there (permissions.rs). Err(ASK…): nobody decided yet, so the app asks first.
fn automation_repo_trusted(state: &Path, repo: &str) -> Result<(), String> {
    if repo.is_empty() {
        return Ok(());
    }
    permissions::require_trusted_in(state, repo)
}

/// The repo a saved automation works in. Every automation has one: none (an unknown name, a list that cannot be read)
/// is an error, never a repo with nothing to trust.
fn automation_repo(state: &Path, name: &str) -> Result<String, String> {
    automations(state).get(name).and_then(|a| a["repo"].as_str().map(String::from)).filter(|r| !r.is_empty())
        .ok_or_else(|| format!("no automation {name} with a repo in the saved list"))
}

/// `practorum.cli automation <args>` with `input` on stdin: its stdout, or its one-line error.
fn automation_cli(home_override: Option<String>, args: &[String], input: &str) -> Result<String, String> {
    automation_call(home_override, args, input, None)
}

/// The same, which the window can end with `cancel_agent_call(call)` when `call` is given.
fn automation_call(home_override: Option<String>, args: &[String], input: &str, call: Option<&str>) -> Result<String, String> {
    let home = engine_home_of(home_override)?;
    let mut cmd = practorum_py(&home);
    cmd.arg("automation").args(args);
    let out = match call {
        Some(call) => run_cancellable(cmd, input, call)?,
        None => run_with_stdin(cmd, input).map_err(|e| format!("could not run the automation command: {e}"))?,
    };
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn json_of(text: String) -> Result<Value, String> {
    serde_json::from_str(&text).map_err(|e| format!("unexpected answer from the engine: {e}"))
}

/// What a schedule text (cron or plain words) means: `{schedule, next}` or `{error}`.
#[tauri::command(async)]
fn preview_schedule(text: String, home_override: Option<String>) -> Result<Value, String> {
    json_of(automation_cli(home_override, &["schedule".into(), format!("--schedule={text}")], "")?)
}

/// A new secret for a webhook automation; the old URL stops working. Returns the new URL.
#[tauri::command(async)]
fn rotate_automation_secret(name: String, home_override: Option<String>) -> Result<String, String> {
    Ok(automation_cli(home_override, &["rotate".into(), format!("--name={name}")], "")?.trim().to_string())
}

/// The health thresholds (failed runs in a row before degraded / paused); given values are saved first.
#[tauri::command(async)]
fn automation_health(degraded_after: Option<u32>, pause_after: Option<u32>, home_override: Option<String>) -> Result<Value, String> {
    let mut args = vec!["health".to_string()];
    args.extend(degraded_after.map(|n| format!("--degraded-after={n}")));
    args.extend(pause_after.map(|n| format!("--pause-after={n}")));
    json_of(automation_cli(home_override, &args, "")?)
}

/// The automation's last published dashboard page, or one run's (`run`); "" when none. The UI shows it in a sandboxed frame.
#[tauri::command(async)]
fn automation_dashboard(name: String, run: Option<String>, home_override: Option<String>) -> Result<String, String> {
    let mut args = vec!["dashboard".to_string(), format!("--name={name}")];
    args.extend(run.map(|r| format!("--run={r}")));
    automation_cli(home_override, &args, "")
}

/// One read-only agent call: a draft automation from the user's words (`draft`, `text` set), or proposed edits to
/// one (`improve`, `name` set). Nothing is saved: the UI shows the result for the user to review and save.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn automation_agent(action: String, text: Option<String>, name: Option<String>, repo: String, engine: String,
                    model: Option<String>, effort: Option<String>, home_override: Option<String>, call: Option<String>) -> Result<Value, String> {
    permissions::known(&repo)?;
    if action != "draft" && action != "improve" {
        return Err(format!("unknown action {action:?}"));
    }
    automation_repo_trusted(&state_dir(), &repo)?;
    let mut args = vec![action, format!("--repo={repo}"), format!("--engine={engine}"),
                        format!("--model={}", model.unwrap_or_default()), format!("--effort={}", effort.unwrap_or_default())];
    args.extend(name.map(|n| format!("--name={n}")));
    // with `call`, the window can cancel it (cancel_agent_call)
    json_of(automation_call(home_override, &args, &json!({ "text": text.unwrap_or_default() }).to_string(), call.as_deref())?)
}

/// A CI workflow for the repo: its file and diff (`install` false), or committed on a new branch (`install` true,
/// never pushed).
#[tauri::command(async)]
fn ci_workflow(repo: String, template: String, engine: String, command: Option<String>, install: bool,
               home_override: Option<String>) -> Result<Value, String> {
    permissions::known(&repo)?;
    if install {
        permissions::require_trusted_in(&state_dir(), &repo)?;   // it commits in the repo
    }
    let mut args = vec![if install { "ci-install" } else { "ci-preview" }.to_string(), format!("--repo={repo}"),
                        format!("--template={template}"), format!("--engine={engine}")];
    args.extend(command.filter(|c| !c.trim().is_empty()).map(|c| format!("--command={c}")));
    json_of(automation_cli(home_override, &args, "")?)
}

#[tauri::command(async)]
fn delete_automation(name: String, home_override: Option<String>) -> Result<String, String> {
    let home = engine_home_of(home_override)?;
    let trigger = triggers::of(&name);
    let removed = desk::rules::remove_automation(&name, || {
        let out = practorum_py(&home).arg("automation").arg("remove").arg(format!("--name={name}"))
            .no_grants().output().map_err(|e| format!("could not remove automation: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    })?;
    triggers::drop_unused(trigger, &name);
    Ok(removed)
}

/// At the start: the rules of automations removed outside the app go. Not when the list cannot be read (WSL not up, none made).
fn forget_gone_automations(state: &Path) {
    if let Some(list) = read_json(&state.join("automations.json")).and_then(|v| v.as_object().cloned()) {
        desk::rules::keep_automations(|name| list.contains_key(name));
    }
}

#[tauri::command(async)]
fn set_automation_paused(name: String, paused: bool, home_override: Option<String>) -> Result<String, String> {
    let home = engine_home_of(home_override)?;
    let out = practorum_py(&home).arg("automation").arg(if paused { "pause" } else { "resume" })
        .arg(format!("--name={name}"))
        .no_grants().output().map_err(|e| format!("could not change the automation: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The automation's fire outcomes, newest first (empty when there are none); the engine's error when it cannot read them.
#[tauri::command(async)]
fn automation_history(name: String, home_override: Option<String>) -> Result<Vec<Value>, String> {
    json_list(automation_cli(home_override, &["history".into(), format!("--name={name}")], "")?)
}

/// What an app task did once (practorum/app_task.py): its report, the app's log of the acts, and the parts it skipped with their
/// pictures while the Inbox keeps them. `at`: the name of that time's folder, from the history line's `report`.
#[tauri::command(async)]
fn app_task_report(name: String, at: String) -> Result<Value, String> {
    app_task_report_in(&state_dir(), &name, &at)
}

fn app_task_report_in(state: &Path, name: &str, at: &str) -> Result<Value, String> {
    // the engine's name rule (practorum/automations.py _NAME), and the folder's time with its count
    let plain = |s: &str, more: &[u8]| (1..=63).contains(&s.len()) && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || more.contains(&b));
    if !plain(name, b"._-") || !plain(at, b"-") { return Err("no such report".into()) }
    let dir = state.join("automations").join(name).join("tasks").join(at);
    let read = |f: &str| -> String {   // the engine cuts a report at 64 KB, maybe inside a letter
        let mut b = Vec::new();
        let _ = fs::File::open(dir.join(f)).map(|f| std::io::Read::read_to_end(&mut std::io::Read::take(f, 256 * 1024), &mut b));
        String::from_utf8_lossy(&b).into_owned()
    };
    if !dir.is_dir() { return Err("no such report: only the last 30 are kept".into()) }
    let lines: Vec<Value> = read("log.jsonl").lines().filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|v| json!({ "kind": v["kind"], "text": v["text"], "n": v["n"] })).collect();
    let job = read("job");
    let skipped: Vec<Value> = if job.is_empty() { vec![] } else { desk::asked::all(state).into_iter().filter(|a| a["job"] == job.as_str()).collect() };
    Ok(json!({ "report": read("report.md"), "lines": lines, "skipped": skipped }))
}

/// Run now: start the same `fire` a trigger starts, detached, so a long run never blocks the window.
/// Its outcome lands in the automation's history and log, not here.
#[tauri::command]
fn run_automation(name: String, home_override: Option<String>) -> Result<(), String> {
    run_automation_in(&state_dir(), name, home_override)
}

fn run_automation_in(state: &Path, name: String, home_override: Option<String>) -> Result<(), String> {
    use std::process::Stdio;
    automation_repo_trusted(state, &automation_repo(state, &name)?)?;
    let home = engine_home_of(home_override)?;
    let mut cmd = practorum_py(&home);
    run_secrets::hand_over(&mut cmd);
    cmd.arg("automation").arg("fire").arg(format!("--name={name}"))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    cmd.process_group(0); // own group: the run is not tied to the window's signals
    let mut child = cmd.no_grants().spawn().map_err(|e| format!("could not start the automation: {e}"))?;
    std::thread::spawn(move || { let _ = child.wait(); });   // reap it when it exits
    Ok(())
}

// ---------- chat threads ----------
fn chats_root() -> PathBuf {
    state_dir().join("chats")
}

fn read_messages(dir: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(text) = fs::read_to_string(dir.join("messages.jsonl")) {
        for line in text.lines() {
            if !line.trim().is_empty() {
                if let Ok(v) = serde_json::from_str::<Value>(line) {
                    out.push(v);
                }
            }
        }
    }
    out
}

fn dir_mtime(p: &Path) -> u64 {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[tauri::command(async)]
fn list_chats() -> Vec<Value> {
    let mut chats: Vec<Value> = Vec::new();
    if let Ok(entries) = fs::read_dir(chats_root()) {
        for e in entries.flatten() {
            let dir = e.path();
            if let Some(mut meta) = read_json(&dir.join("meta.json")) {
                meta["mtime"] = json!(dir_mtime(&dir));
                chats.push(meta);
            }
        }
    }
    chats.sort_by(|a, b| b["mtime"].as_u64().unwrap_or(0).cmp(&a["mtime"].as_u64().unwrap_or(0)));
    chats
}

/// Chat ids come from the webview and become a folder name: hex only, so never a path.
fn valid_chat_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn chat_dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_chat_id(id) {
        return Err("bad chat id".into());
    }
    Ok(root.join(id))
}

fn append_message(dir: &Path, record: Value) -> std::io::Result<()> {
    let mut f = fs::OpenOptions::new().append(true).open(dir.join("messages.jsonl"))?;
    f.write_all(format!("{record}\n").as_bytes())
}

/// A chat's messages, whether a turn is running, and whether its engine died mid-turn.
fn chat_state(dir: &Path) -> (Vec<Value>, bool, bool) {
    let _guard = state_lock();
    // liveness before the messages: a turn that ends between the two reads still shows its turn_done
    let alive = read_pid(&dir.join("chat.pid")).is_some_and(engine_alive);
    let messages = read_messages(dir);
    let open = messages.last().is_some_and(|m| event(m) != Some("turn_done"));
    (messages, open && alive, open && !alive)
}

/// A chat's meta, its records from `msg_from` on (all of them, with `msgFrom` 0, when the caller's copy is from
/// another read of the file), and whether a turn is running or died.
#[tauri::command(async)]
fn read_chat(id: String, msg_gen: Option<u64>, msg_from: Option<usize>) -> Result<Value, String> {
    read_chat_in(&chats_root(), &id, msg_gen, msg_from)
}

/// The reply being written (the engine's tail.json), or "" when there is none or it is unreadable.
fn read_tail(dir: &Path) -> String {
    read_json(&dir.join("tail.json")).and_then(|v| v["text"].as_str().map(str::to_string)).unwrap_or_default()
}

fn read_chat_in(root: &Path, id: &str, msg_gen: Option<u64>, msg_from: Option<usize>) -> Result<Value, String> {
    let dir = chat_dir(root, id)?;
    let mut meta = read_json(&dir.join("meta.json")).unwrap_or(json!({}));
    if let (Some(m), Some(at)) = (meta.as_object_mut(), unread::read_at(&dir)) { m.insert("read_at".into(), json!(at)); }
    let _guard = state_lock();
    // the tail before the messages: a block that lands in between shows twice for one read (the UI drops the twin),
    // never zero times
    let tail = read_tail(&dir);
    // liveness before the messages: a turn that ends between the two reads still shows its turn_done
    let alive = read_pid(&dir.join("chat.pid")).is_some_and(engine_alive);
    let (generation, from, messages, open) = with_messages(&dir, |generation, recs| {
        let from = match (msg_gen, msg_from) {
            (Some(g), Some(n)) if g == generation && n <= recs.len() => n,
            _ => 0,
        };
        (generation, from, recs[from..].to_vec(), recs.last().is_some_and(|m| event(m) != Some("turn_done")))
    });
    Ok(json!({ "id": id, "olderEngine": open && alive && diagnostics::older_engine(&meta), "meta": meta, "messages": messages, "running": open && alive, "died": open && !alive,
               "msgGen": generation, "msgFrom": from, "tail": if open { tail } else { String::new() } }))
}

#[tauri::command]
fn new_chat(engine: String, model: Option<String>, cwd: Option<String>, untrusted: Option<bool>) -> Result<String, String> {
    // the folder becomes known (permissions.rs known_in reads a chat's cwd): known already, or picked in the core's picker
    let cwd = match cwd.filter(|c| !c.is_empty()) { Some(c) => Some(permissions::new_folder(&c)?), None => None };
    new_chat_in(&chats_root(), engine, model, cwd, untrusted)
}

fn new_chat_in(root: &Path, engine: String, model: Option<String>, cwd: Option<String>, untrusted: Option<bool>) -> Result<String, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let id = format!("{now:x}");
    let dir = root.join(&id);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let meta = json!({
        "id": id, "title": "New chat", "engine": engine,
        "model": model.unwrap_or_default(), "cwd": cwd.unwrap_or_default(),
        "session_id": "", "updated": "",
        // someone else's checkout (a PR): the agent loads only the user's own settings, never the folder's
        "untrusted": untrusted.unwrap_or(false),
    });
    fs::write(dir.join("meta.json"), serde_json::to_string_pretty(&meta).unwrap())
        .map_err(|e| e.to_string())?;
    fs::write(dir.join("messages.jsonl"), "").map_err(|e| e.to_string())?;
    Ok(id)
}

/// Why a turn cannot start now but can once the chat is idle (a loop tries again at its next tick).
pub(crate) const TURN_RUNNING: &str = "a turn is already running in this chat";
pub(crate) const SIDE_EDITING: &str = "a side question is still editing this folder: wait for it or stop it";

/// Open a turn in the thread, then start the engine on it with the message on stdin. `read_only`: the turn may change nothing.
fn launch_chat(mut cmd: Command, root: &Path, id: &str, message: String, read_only: bool) -> Result<(), String> {
    let dir = chat_dir(root, id)?;
    let env = engine_env(Some(&dir));
    let _guard = state_lock();
    // one turn at a time: a loop's tick and a queued message may race for an idle chat
    let alive = read_pid(&dir.join("chat.pid")).is_some_and(engine_alive);
    if alive && read_messages(&dir).last().is_some_and(|m| event(m) != Some("turn_done")) {
        return Err(TURN_RUNNING.into());
    }
    if chat_tools::side_acts(&dir) {
        return Err(SIDE_EDITING.into());
    }
    let _ = fs::remove_file(dir.join("tail.json"));   // a turn that died left its text: it is no part of this one
    // marker before the spawn: a poll right after this call must see a running turn
    append_message(&dir, json!({"event": "turn_start"})).map_err(|_| "no such chat")?;
    // `--message -`: a message that starts with "-" must not be parsed as an option
    cmd.arg("--store").arg(root).arg("--id").arg(id).arg("--message").arg("-");
    let turn = desk::turn_starts(id, read_only, &desk::read_meta(&dir).unwrap_or_default());
    if desk::shares_list(id) { cmd.arg("--shared-apps"); }
    spawn_engine(cmd, &dir, "chat.pid", Some(message), env).inspect_err(|e| {
        desk::turn_ends(turn);
        // no engine will close this turn
        let _ = append_message(&dir, json!({"event": "error", "text": e}));
        let _ = append_message(&dir, json!({"event": "turn_done"}));
    })
}

const ATTACH_MAX: usize = 10;
const ATTACH_BYTES: u64 = 20 * 1024 * 1024;

/// A message's files can go: at most ATTACH_MAX, each a regular file of at most 20 MB.
pub(crate) fn check_attachments(paths: &[String]) -> Result<(), String> {
    if paths.len() > ATTACH_MAX {
        return Err(format!("at most {ATTACH_MAX} files per message"));
    }
    for p in paths {
        let m = fs::metadata(p).ok().filter(|_| Path::new(p).is_absolute());
        match m {
            Some(m) if !m.is_file() => return Err(format!("{p} is not a regular file")),
            Some(m) if m.len() > ATTACH_BYTES => return Err(format!("{p} is larger than 20 MB")),
            Some(_) => if let Some(why) = attach::sensitive(Path::new(p)) { return Err(why) },
            None => return Err(format!("{p} not found")),
        }
    }
    Ok(())
}

/// What would stop a message, first one only, in this order: the engine, the folder, its trust, the files.
fn send_blocker(state: &Path, meta: &Value, engine_found: bool, files: &[String]) -> Option<Value> {
    let cwd = meta["cwd"].as_str().unwrap_or("");
    let block = |kind: &str, detail: &str| Some(json!({ "kind": kind, "detail": detail }));
    if !engine_found {
        return block("engine", meta["engine"].as_str().unwrap_or(""));
    }
    if !cwd.is_empty() && !Path::new(cwd).is_dir() {
        return block("folder", cwd);
    }
    if permissions::chat_untrusted_in(state, cwd, meta["untrusted"].as_bool().unwrap_or(false)).is_err() {
        return block("trust", cwd);
    }
    check_attachments(files).err().and_then(|e| block("files", &e))
}

/// The first thing that would stop a message in this chat, checked before it is sent (none: it can go).
#[tauri::command(async)]
fn chat_send_check(id: String, attachments: Vec<String>) -> Result<Option<Value>, String> {
    let dir = chat_dir(&chats_root(), &id)?;
    let meta = read_json(&dir.join("meta.json")).ok_or("no such chat")?;
    let found = match meta["engine"].as_str().unwrap_or("claude-code") {
        "claude-code" => on_path("claude"),
        "codex" => on_path("codex"),
        "grok" => on_path("grok"),
        _ => true,
    };
    Ok(send_blocker(&state_dir(), &meta, found, &attachments))
}

/// Copy a message's files into the chat's own `attachments/` folder, so the thread keeps what the
/// agent saw. Every file is checked before any is copied.
fn copy_attachments(dir: &Path, state: &Path, paths: &[String], allow_secrets: Option<&str>) -> Result<Vec<PathBuf>, String> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    check_attachments(paths)?;
    if !dir.is_dir() {
        return Err("no such chat".into());
    }
    // the agent sends what it reads to its model: a text file with a secret goes only with the user's reason
    let mut files = Vec::new();
    for p in paths {
        files.push(fs::read(p).map_err(|e| format!("could not attach {p}: {e}"))?);
    }
    let name_of = |p: &str| Path::new(p).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let hits: Vec<Value> = paths.iter().zip(&files)
        .flat_map(|(p, b)| attach::scan_attachment(&name_of(p), Path::new(p), b)).collect();
    secretscan::decide(state, dir, hits, allow_secrets, "attached")?;
    let to = dir.join("attachments");
    fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    paths.iter().zip(&files).map(|(p, bytes)| {
        // a plain name: an agent CLI image flag splits on commas, and the agent reads it in a prompt
        let name: String = Path::new(p).file_name().unwrap_or_default().to_string_lossy().chars()
            .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
        let mut dest = to.join(&name);
        for n in 1.. {
            if !dest.exists() {
                break;
            }
            dest = to.join(format!("{n}-{name}"));
        }
        let clean = attach::strip_metadata(bytes);   // photos lose where and when they were taken
        fs::write(&dest, clean.as_deref().unwrap_or(bytes)).map_err(|e| format!("could not attach {p}: {e}"))?;
        Ok(dest)
    }).collect()
}

const FILES_CAP: usize = 5000;

/// Files under `dir` for the @ picker, relative to it: what git lists (tracked and untracked,
/// not ignored), else a shallow walk that skips hidden entries.
fn files_in(dir: &Path) -> Vec<String> {
    if let Ok(out) = git(dir, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"]) {
        return out.split('\0').filter(|f| !f.is_empty()).take(FILES_CAP).map(str::to_string).collect();
    }
    let mut out = Vec::new();
    let mut todo = vec![(dir.to_path_buf(), String::new(), 0)];
    while let Some((d, rel, depth)) = todo.pop().filter(|_| out.len() < FILES_CAP) {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() && depth < 2 => todo.push((e.path(), format!("{rel}{name}/"), depth + 1)),
                Ok(t) if t.is_file() => out.push(format!("{rel}{name}")),
                _ => {}
            }
            if out.len() >= FILES_CAP {
                break;
            }
        }
    }
    out.sort();
    out
}

#[tauri::command(async)]
fn list_files(cwd: String) -> Result<Vec<String>, String> {
    permissions::known(&cwd)?;
    let dir = Path::new(&cwd);
    if cwd.is_empty() || !dir.is_dir() {
        return Err("no folder to look at".into());
    }
    Ok(files_in(dir))
}

/// The model and effort a chat was last sent with are its picks: the app shows them again when the chat reopens.
fn remember_picks(dir: &Path, meta: &Value, model: &str, effort: &str) -> Result<(), String> {
    if meta["model"].as_str().unwrap_or("") == model && meta["effort"].as_str().unwrap_or("") == effort {
        return Ok(());
    }
    chat_tools::update_meta(dir, |m| { m.insert("model".into(), json!(model)); m.insert("effort".into(), json!(effort)); })
}

#[tauri::command(async)]
fn send_chat(id: String, message: String, engine: String, model: Option<String>,
             spec: bool, autonomy: Option<String>, effort: Option<String>,
             home_override: Option<String>, attachments: Option<Vec<String>>, allow_secrets: Option<String>) -> Result<(), String> {
    let dir = chat_dir(&chats_root(), &id)?;
    // the first turn in a folder nobody decided on asks "Trust this folder?"; an untrusted one runs restricted
    let meta = read_json(&dir.join("meta.json")).unwrap_or(json!({}));
    let was = meta["untrusted"].as_bool().unwrap_or(false);
    if permissions::chat_untrusted_in(&state_dir(), meta["cwd"].as_str().unwrap_or(""), was)? && !was {
        chat_tools::update_meta(&dir, |m| { m.insert("untrusted".into(), json!(true)); })?;
    }
    let model = model.unwrap_or_default();
    let effort = effort.unwrap_or_default();
    remember_picks(&dir, &meta, &model, &effort)?;
    let home = engine_home_of(home_override)?;
    let mut cmd = engine_py(&home);
    cmd.arg("chat").arg("--engine").arg(&engine);
    if !model.is_empty() {
        cmd.arg("--model").arg(&model);
    }
    if spec {
        cmd.arg("--spec");
    }
    // as chat_level in practorum/engine/cli_agent.py: a level it does not know is off
    let read_only = spec || !matches!(autonomy.as_deref(), Some("low" | "medium" | "high" | "full"));
    if let Some(a) = autonomy.filter(|s| !s.is_empty()) {
        cmd.arg("--autonomy").arg(a);
    }
    if !effort.is_empty() {
        cmd.arg("--effort").arg(&effort);
    }
    for f in copy_attachments(&dir, &state_dir(), &attachments.unwrap_or_default(), allow_secrets.as_deref())? {
        cmd.arg("--attach").arg(f);
    }
    // a chat a track started spends at most what is left of its budget, and none once it is spent
    if let Some(left) = tracks::chat_budget(&state_dir(), &chats_root(), &meta)? {
        cmd.arg("--max-usd").arg(format!("{left:.4}"));
    }
    launch_chat(cmd, &chats_root(), &id, message, read_only)
}

#[tauri::command(async)]
fn stop_chat(id: String) -> Result<(), String> {
    stop_chat_in(&chat_dir(&chats_root(), &id)?);
    Ok(())
}

fn stop_chat_in(dir: &Path) {
    // held to the end: a poll must not see the engine gone before the turn is closed
    let _guard = state_lock();
    stop_engine(&dir.join("chat.pid"), 200);
    // the text already shown stays in the thread, marked as cut short
    let tail = read_tail(dir);
    // a block that already landed (the engine was stopped before it removed the tail) is not kept twice
    let landed = read_messages(dir).last().is_some_and(|m| event(m) == Some("agent_message")
        && m["text"].as_str().is_some_and(|t| t.starts_with(tail.trim())));
    if !tail.is_empty() && !landed {
        let _ = append_message(dir, json!({"event": "agent_message", "text": tail, "cut": true}));
    }
    let _ = fs::remove_file(dir.join("tail.json"));
    // close the turn so the UI stops polling
    let _ = append_message(dir, json!({"event": "turn_done", "stopped": true}));
}

/// Question ids come from the webview and become a file name: `q-` and lowercase letters or digits only.
fn valid_question_id(id: &str) -> bool {
    (3..=64).contains(&id.len()) && id.starts_with("q-") && id[2..].bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9'))
}

/// Answer a question an agent asked in a run or a chat (see practorum/ask_mcp.py): the agent's helper waits
/// for `<run or chat folder>/answers/<id>.json`.
#[tauri::command]
fn answer_question(space: Option<String>, chat: Option<String>, id: String, text: String) -> Result<(), String> {
    let dir = match (space.filter(|s| !s.is_empty()), chat.filter(|c| !c.is_empty())) {
        (Some(s), None) if valid_space(&s) => { permissions::known(&s)?; PathBuf::from(s) }
        (Some(_), None) => return Err("not a run folder".into()),
        (None, Some(c)) => chat_dir(&chats_root(), &c)?,
        _ => return Err("name one run or one chat".into()),
    };
    write_answer(&dir, &id, &text)
}

fn write_answer(dir: &Path, id: &str, text: &str) -> Result<(), String> {
    if !valid_question_id(id) {
        return Err("bad question id".into());
    }
    if !dir.is_dir() {
        return Err("no such run or chat".into());
    }
    desk::files::put(dir, "answers", &format!("{id}.json"), json!({ "text": text }).to_string().as_bytes())
}

/// Set a chat's title from a fresh read of meta.json, under the lock the engine's meta writes take.
fn set_title(dir: &Path, title: &str) -> Result<(), String> {
    chat_tools::update_meta(dir, |m| { m.insert("title".into(), json!(title)); })
}

#[tauri::command]
fn rename_chat(id: String, title: String) -> Result<(), String> {
    set_title(&chat_dir(&chats_root(), &id)?, &title)
}

/// Delete a chat: it goes to the Trash, and its own worktree is removed when that holds no uncommitted work (its cost
/// stays in Stats). Returns why the worktree stayed, if it did.
#[tauri::command(async)]
fn delete_chat(id: String) -> Result<Option<String>, String> {
    let dir = chat_dir(&chats_root(), &id)?;
    // a running turn (or side question) would keep writing into, and working from, a deleted thread
    stop_engine(&dir.join("chat.pid"), 200);
    stop_engine(&dir.join("side.pid"), 200);
    let kept = chat_tools::drop_worktree(&dir);
    stats::remember_chat(&state_dir(), &dir);
    worktrees::to_trash(&dir)?;
    let _ = desk::switched_off(&id, true);   // in memory it always counts; the chat is gone either way
    Ok(kept)
}

// An app started from Finder gets a bare PATH (/usr/bin:/bin:…), so the user's python3, gh and agent CLIs are not
// found, no proxy settings, so connectors, link checks and the agent CLIs fail behind a proxy, and no GITLAB_HOST, so a
// company GitLab reads as GitHub. Ask the login shell.
const SHELL_VARS: [&str; 10] = ["PATH", "GITLAB_HOST", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "all_proxy", "no_proxy"];

/// The login shell's values of `SHELL_VARS` that are set and not empty. `env` is set for the shell only.
fn login_shell_env(env: &[(&str, &str)]) -> Vec<(String, String)> {
    login_shell_vars(&SHELL_VARS, env)
}

/// The login shell's values of `names` (plain variable names only) that are set and not empty.
pub(crate) fn login_shell_vars(names: &[&str], env: &[(&str, &str)]) -> Vec<(String, String)> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" }.into());
    shell_vars_in(&shell, names, env, std::time::Duration::from_secs(if cfg!(test) { 30 } else { 4 }))   // tests share a busy computer
}

/// Windows: none (a Windows app gets the user's whole PATH; the engine takes WSL's login shell PATH itself, wsl.py).
#[cfg(not(unix))]
fn shell_vars_in(_: &str, _: &[&str], _: &[(&str, &str)], _: std::time::Duration) -> Vec<(String, String)> { vec![] }

/// The same from `shell`; one that has not answered within `wait` is killed with every process it started.
#[cfg(unix)]
fn shell_vars_in(shell: &str, names: &[&str], env: &[(&str, &str)], wait: std::time::Duration) -> Vec<(String, String)> {
    use std::io::Read as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::Stdio;
    let names: Vec<String> = names.iter().filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !n.starts_with(|c: char| c.is_ascii_digit())).map(|n| n.to_string()).collect();
    if names.is_empty() { return vec![] }
    let script: String = names.iter().map(|v| format!("printf '__FP__%s=%s__FP__' {v} \"${v}\"; ")).collect();
    let mut cmd = Command::new(shell);
    cmd.envs(env.iter().copied()).process_group(0);   // its own group, so a kill reaches what its profile started
    let Ok(mut child) = cmd.args(["-ilc", &script]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).no_grants().spawn() else { return vec![] };
    let mut stdout = child.stdout.take().expect("piped");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let mut b = Vec::new(); let _ = stdout.read_to_end(&mut b); let _ = tx.send(b); });
    // a shell profile that hangs must not block app start, nor stay running
    let got = rx.recv_timeout(wait).ok();
    if got.is_none() { kill_tree(child.id() as i32) }
    let _ = child.wait();
    let Some(out) = got else { return vec![] };
    let text = String::from_utf8_lossy(&out).into_owned();
    text.split("__FP__").skip(1).step_by(2)
        .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .filter(|(k, v)| !v.is_empty() && names.contains(k))
        .collect()
}

/// The login shell's environment for the engines: PATH always (the GUI one is bare; on macOS only for what the app
/// starts, grants.rs); the others only when the app was not given them.
fn use_login_env() {
    #[allow(unused_mut)]
    let mut vars = login_shell_env(&[]);
    #[cfg(target_os = "macos")]
    {
        let path = vars.iter().position(|(k, _)| k == "PATH").map(|i| vars.remove(i).1.into());
        // SAFETY: as below
        unsafe { grants::split_path(path) };
    }
    for (k, v) in vars {
        if k == "PATH" || std::env::var_os(&k).is_none() {
            // SAFETY: runs once at startup, before the app starts any other thread that reads the environment.
            unsafe { std::env::set_var(&k, v) };
        }
    }
}

/// The state folder holds transcripts, tool output, briefs, logs and copies of attachments: only this user opens it.
fn private_state(state: &Path) {
    let _ = fs::create_dir_all(state);
    #[cfg(unix)]
    let _ = fs::set_permissions(state, std::os::unix::fs::PermissionsExt::from_mode(0o700));
}

/// The .deb's own copy of bubblewrap (linux/postinst.sh), which its AppArmor profile lets make user namespaces on
/// Ubuntu 24.04+; the engine prefers it the same way (practorum/sandbox.py DEB_BWRAP).
#[cfg(target_os = "linux")]
const LINUX_BWRAP: &str = "/usr/lib/practorum/bwrap";

/// Linux settings every process of the app inherits, set before any thread starts.
#[cfg(target_os = "linux")]
fn linux_env() {
    // WebKitGTK's DMA-BUF renderer draws a blank window on many NVIDIA drivers
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // SAFETY: runs first in `run`, before the app starts any other thread that reads the environment.
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") }
    }
}

/// Windows settings every process of the app inherits, set before any thread starts.
#[cfg(windows)]
fn windows_env() {
    // the app and the engine find the user's folders through HOME, which Windows does not set (Git Bash does)
    if std::env::var_os("HOME").is_none() {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            // SAFETY: runs first in `run`, before the app starts any other thread that reads the environment.
            unsafe { std::env::set_var("HOME", profile) }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    linux_env();
    #[cfg(windows)]
    windows_env();
    if std::env::args().any(|a| a == background::FLAG) {   // wave 12-chat: the closed-app loop tick (background.rs)
        // the app's lock is let go when the tick has sent what was due; the helper then waits for those engines
        with_closed_engines(|| background::tick_closed(&state_dir(), || {
            use_login_env();
            if let Some(dir) = std::env::current_exe().ok().filter(|_| !cfg!(debug_assertions)).and_then(|e| engine_beside(&e)) {
                let _ = BUNDLED_HOME.set(dir);
            }
        }));
        return;
    }
    use_login_env();
    let home = std::env::var("HOME").unwrap_or_default();
    migrate::at_start(Path::new(&home), &state_dir(), std::env::var("PRACTORUM_STATE").map_or(true, |s| s.is_empty()));
    private_state(&state_dir());
    providers::forget_saved_claude_token();
    let builder = tauri::Builder::default();
    // a practorum:// link opens a second process on Linux and Windows: it hands the link to this one and exits
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| shell::front_window(app)))
        .plugin(tauri_plugin_deep_link::init());
    builder
        .menu(|app| menu::build(app, &[]))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        // every frame of a file page, a chart or what they make has no WebRTC (preview.rs FRAMES_NO_RTC)
        .plugin(tauri::plugin::Builder::<tauri::Wry>::new("frames").js_init_script_on_all_frames(preview::FRAMES_NO_RTC).build())
        .on_menu_event(shell::on_menu)
        .on_window_event(shell::on_window)
        .setup(|app| {
            use tauri::Manager as _;
            if let Some(w) = app.get_webview_window("main") {
                shell::show_soon(w);
            }
            #[cfg(windows)]
            wsl::keep_up();
            // dev builds keep using the checkout, so engine edits apply without a rebuild
            if !cfg!(debug_assertions) {
                // `engine/`, not the top: the build copies resources next to the binary, which is also named practorum
                if let Ok(dir) = app.path().resource_dir().map(|d| d.join("engine")) {
                    if dir.join("practorum").join("cli.py").exists() {
                        let _ = BUNDLED_HOME.set(dir);
                    }
                }
            }
            watch::start(app.handle().clone());
            desk::rules::load();
            forget_gone_automations(&state_dir());
            desk::start(app.handle().clone());   // before anything starts a turn
            std::thread::spawn(browser::start);
            std::thread::spawn(|| {   // wave 12-chat: a closed-app tick under way ends first; from then on it leaves loops to us
                if let Some(lock) = background::hold_app_lock(&state_dir(), true) {
                    let _ = APP_LOCK.set(lock);
                }
                loops::start();
            });
            tracks::start(); // wave 4: wake orchestrators when their work ends or waits
            shell::setup(app)?;
            shell::restore_frame(app);
            tray::setup(app)?;
            #[cfg(any(target_os = "macos", windows, target_os = "linux"))]
            desk::hotkey::start(app.handle());   // after desk::start, which read what the user confirmed
            #[cfg(not(target_os = "macos"))]
            shell::listen_links(app);
            account::start();   // the plan of a signed-in account; nothing local waits for it
            relay::start();
            audit::start();   // only where an organization wants this computer's lines
            sync::start(app.handle().clone());
            telemetry::start();
            if updater_configured(app.config()) {
                app.handle().plugin(tauri_plugin_updater::Builder::new().build())?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_runs, read_run, start_run, approve_run, reject_run, stop_run, resume_run, ack_note, wake_run, pause_run, revise_run, skip_feature, merges::answer_merge, merges::set_merge_default, merges::merge_default,
            intake::intake_keys, intake::set_intake_key, readiness::project_readiness, git_diff, git_commits, git_merge_base, git_commit, git_pr, open_pr, brief_from_issue,
            connectors::read_connectors, connectors::save_connector, connectors::remove_connector,
            connectors::set_connector_enabled, connectors::test_connector, connectors::scan_mcp_imports,
            connectors::import_connectors, connectors::search_mcp_registry, connectors::oauth::connect_connector,
            connectors::oauth::cancel_connect, connectors::oauth::disconnect_connector,
            run_settings::read_services, run_settings::write_services, run_settings::read_permissions,
            run_settings::write_permissions, run_settings::read_evidence_image,
            providers::read_providers, providers::save_provider, providers::remove_provider, providers::test_provider,
            providers::openrouter::connect_openrouter, providers::openrouter::cancel_openrouter,
            list_automations, create_automation, save_app_task, app_task_report, delete_automation,
            set_automation_paused, automation_history, run_automation, preview_schedule, rotate_automation_secret,
            automation_health, automation_dashboard, automation_agent, cancel_agent_call, ci_workflow,
            list_chats, read_chat, new_chat, send_chat, stop_chat, rename_chat, delete_chat,
            chat_tools::archive_chat, chat_tools::side_to_chat, chat_tools::starter_ideas, chat_tools::git_changed_count, chat_tools::search_chats, chat_tools::fork_chat, chat_tools::rewind_chat, chat_tools::chat_tool,
            chat_tools::steer_chat, chat_tools::stop_subagent, chat_tools::set_chat_agent, skills::list_agents, skills::codex_models, chat_tools::side_chat, chat_tools::read_side, chat_tools::stop_side, chat_tools::list_commands,
            list_files, answer_question, watch::watch_run, watch::watch_runs, watch::watch_chat, watch::unwatch,
            files::read_file, files::open_file, files::write_file, files::read_image, files::file_stamp, files::reveal_file, files::save_download, files::render_pdf, chat_send_check, chat_tools::chat_workspace,
            permissions::list_permission_rules, permissions::add_permission_rule, permissions::remove_permission_rule,
            permissions::list_trusted_folders, permissions::set_folder_trust, permissions::pick_folder,
            pty::pty_open, pty::pty_write, pty::pty_resize, pty::pty_close,
            projects::list_projects, projects::save_project, projects::delete_project,
            inbox::list_inbox, inbox::mark_inbox,
            reviews::pr_list, reviews::pr_view, reviews::gh_ref, reviews::branch_pr, reviews::pr_diff_text, reviews::pr_checks_list, reviews::pr_review,
            reviews::pr_merge, reviews::pr_fix_worktree, reviews::pr_summary,
            reviews::pr_from_link, reviews::pr_set_state, reviews::pr_pick_lists, reviews::pr_edit_people, reviews::pr_merge_status,
            reviews::pr_stack, reviews::pr_threads, reviews::pr_comment_act, reviews::pr_autofix, reviews::pr_autofix_list,
            reviews::pr_autofix_tick, reviews::pr_autofix_take, reviews::pr_autofix_record, reviews::pr_fix_status, reviews::pr_fix_push, reviews::pr_qa, reviews::run_summary, stats::read_stats, stats::list_sessions,
            shell::set_badge, shell::set_zoom, shell::window_ready, shell::set_window_title, shell::quit_app, menu::set_menu_shortcuts, menu::set_menu_state, menu::open_window, tray::set_tray_paused,
            organize::get_organize, organize::set_organize,
            skills::list_skills, skills::read_skill, skills::reveal_skill, skills::create_skill,
            skills::set_skill_enabled, skills::set_plugin_enabled,
            tracks::list_tracks, tracks::create_track, tracks::read_track,
            tracks::update_track, tracks::delete_track, tracks::take_track_requests, tracks::claim_track_request,
            tracks::answer_track_request,
            computer::set_chat_computer, computer::stop_computer, loops::start_loop, loops::stop_loop,
            wiki::wiki_generate, wiki::wiki_read, wiki::wiki_export,
            secrets::list_secrets, secrets::replace_secret, secrets::delete_secret, voice::voice_keys, voice::set_voice_key,
            plugins::plugin_catalog, plugins::plugin_action,
            diagnostics::diagnostics, diagnostics::save_bug_report, diagnostics::setup_status,
            worktrees::read_worktree_profiles, worktrees::write_worktree_profiles, worktrees::list_worktrees,
            worktrees::remove_worktrees, worktrees::delete_run, worktrees::run_unmerged,
            preview::preview_proxy, preview::preview_snapshot,
            check_runtime, wsl::wsl_setup, wsl::restart_windows, check_update,
            // wave 2 frame: its own commands
            // end of wave 2 frame
            // wave 2 palette: its own commands
            chat_tools::search_sessions,
            // end of wave 2 palette
            // wave 2 looks: its own commands
            fonts::list_fonts,
            // end of wave 2 looks
            // wave 2 mac: its own commands
            mac::updater_configured, shell::running_work, mac::play_sound, mac::clear_notifications, mac::close_window, mac::set_vibrancy, shell::take_deep_link,
            // end of wave 2 mac
            // wave 3: its own commands
            ports::list_ports,
            watch::watch_file,
            open_in::open_in_apps,
            open_in::open_in,
            open_in::save_file_as,
            open_in::file_at_head,
            files::render_office,
            files::video_poster,
            preview::preview_file,
            browser::browser_panel,
            browser::take_browser_requests,
            browser::answer_browser_request,
            dialogs::page_dialogs,
            preview::preview_clear_data,
            pty::pty_attach,
            // end of wave 3
            // wave 4: its own commands
            tracks::open_track_logbook, tracks::list_track_tasks, awake::set_keep_awake, awake::keep_awake,
            tracks::track_from_run, tracks::track_from_chat, tracks::read_track_plan,
            tracks::track_defaults, tracks::set_track_defaults, chat_compact::chat_compact, chat_compact::set_chat_compact,
            doc_comments::list_doc_comments, doc_comments::add_doc_comment, tracks::upload_track_files, tracks::list_track_files, tracks::track_artifacts,
            tracks::rename_track_work, unread::mark_read, unread::run_read_at, tracks::set_engine_home, tracks::get_engine_home,
            tracks::share_track_files,
            // end of wave 4
            // wave 5: its own commands
            reviews::pr_autofix_settings, diffs::git_file_lines, reviews::pr_file_lines, reviews::pr_commits, gitx::git_pr_bases, gitx::git_draft_text, gitx::git_commit_patch, chat_tools::chat_switch_branch, chat_tools::chat_branches,
            worktrees::worktree_details, worktrees::worktree_delete_remote, loops::list_loops,
            autos::automation_notes_set, autos::automation_override, autos::ci_workflows_status, autos::ci_workflow_remove, reviews::pr_ask_chat, reviews::pr_guidelines, reviews::pr_learn_guidelines, reviews::pr_retarget, reviews::pr_merge_stack, reviews::pr_qa_rules_confirm,
            // end of wave 5
            // wave 6: its own commands
            secretscan::allow_secret_once,
            secretscan::redact_text,
            run_secrets::list_run_secrets,
            run_secrets::save_run_secret,
            run_secrets::delete_run_secret,
            rule_defaults::permission_defaults,
            rule_defaults::set_permission_default,
            rule_defaults::test_permission_rule,
            model_fallback::read_fallback_models,
            model_fallback::write_fallback_models,
            sandbox_settings::sandbox_settings,
            sandbox_settings::save_sandbox_settings,
            hooks::list_hooks,
            hooks::save_hooks,
            connectors::set_connector_tool,
            connectors::chat_connectors,
            connectors::set_chat_connector,
            providers::check_provider,
            // end of wave 6
            // wave 7: its own commands
            readiness::print_page, readiness::readiness_criteria, readiness::set_readiness_criteria,
            worktrees::disk_space, diagnostics::network_check,
            computer::computer_permissions, computer::computer_here, computer::open_privacy_pane, computer::pick_window,
            desk::desk_answer, desk::desk_stop_job, desk::desk_allow_run, desk::desk_run_stopped, desk::desk_status, desk::desk_picture, desk::desk_wait_picture, desk::desk_skipped_picture, desk::desk_confirmed, desk::rules::desk_rules, desk::rules::set_desk_rules, desk::hotkey::stop_keys, desk::hotkey::set_stop_keys, desk::hotkey::pause_stop_keys,
            stats::plan_limits, diagnostics::update_cli,
            // end of wave 7
            // wave 8-sessions: its own commands
            loops::pause_loop,
            chat_tree::chat_tree,
            chat_import::list_cli_sessions,
            chat_import::import_cli_session,
            chat_note::chat_note,
            // end of wave 8-sessions
            // wave 8-tools: its own commands
            stats::compare_runs, held_comments::hold_track_comment, held_comments::held_track_comments,
            held_comments::drop_held_track_comment,
            // end of wave 8-tools
            // wave 8-gitlab: its own commands
            reviews::automation_qa_report,
            reviews::pr_host,
            // end of wave 8-gitlab
            // wave 9-shell: its own commands
            // end of wave 9-shell
            // wave 9-browser-safety: its own commands
            pty::pty_page_loaded,
            files::find_in_pdf,
            skills::codex_retired,
            // end of wave 9-browser-safety
            // wave 14-review: its own commands
            autos::automation_files, autos::automation_file_set,
            // end of wave 14-review
            // wave 11-design: its own commands
            files_tree::list_dir,
            files_tree::find_files,
            files_tree::recent_files,
            // end of wave 11-design
            // wave 13-browser: its own commands
            cookie_import::preview_import_cookies, gen_docs::make_document, app_links::app_for_link, app_links::open_app_link,
            // end of wave 13-browser
            // wave 12-chat: its own commands
            background::background_loops, background::set_background_loops,
            charts::chart_page,
            // end of wave 12-chat
            // paid features: its own commands
            managed::managed_settings, account::account_status, account::account_refresh, account::account_sign_in, account::account_company_sign_in, account::account_cancel_sign_in,
            account::account_sign_out, account::account_checkout, account::account_portal, account::account_members, account::account_sign_out_phones,
            sync::sync_status, sync::sync_look, sync::sync_begin, sync::sync_new_code, sync::sync_remove, sync::sync_code_kept, sync::sync_code_cancel,
            sync::sync_join, sync::sync_pair, sync::sync_pair_look, sync::sync_pair_code, sync::sync_pair_cancel, sync::sync_now,
            sync::sync_off, sync::sync_delete, sync::sync_settings, sync::sync_runs, sync::sync_run,
            telemetry::telemetry_get, telemetry::telemetry_set,
            triggers::save_cloud_automation, triggers::cloud_trigger_status, triggers::cloud_trigger_secret,
            team::team_invite, team::team_answer, team::team_remove, team::team_set_role, team::team_let_in,
            team::sso_get, team::sso_save, team::sso_check_domain, team::sso_try, team::sso_remove, team::scim_token, team::scim_off,
            audit::audit_get, audit::audit_save, audit::audit_remove, audit::audit_download, audit::audit_status,
            team::team_rules, team::team_rules_save, team::team_accept, team::team_rules_forget,
            team::team_library, team::team_library_set, team::team_library_use, team::team_library_diff, team::team_library_accept, team::team_templates,
            // end of paid features
        ])
        .build(context())
        .expect("error while running tauri application")
        .run(shell::on_run);
}

/// The app as tauri.conf.json has it. A test needs it too, and it may be made in one place only.
pub(crate) fn context() -> tauri::Context {
    tauri::generate_context!()
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_repo_settings_file_stays_in_its_folder_whatever_the_path() {
        let state = Path::new("/state");
        for repo in [r"\\server\share\x", r"C:..\..\evil", "/a/b:c"] {
            let f = repo_file(state, "services", repo);
            assert_eq!(f.parent(), Some(state.join("services").as_path()), "{repo}");
        }
    }

    #[test]
    fn the_state_folder_is_this_users_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let state = tmp("private-state").join("state");
        fs::create_dir_all(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
        private_state(&state);
        assert_eq!(fs::metadata(&state).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn no_answer_about_an_engine_is_asked_again() {
        let after = |first: &'static [Option<&'static str>]| {
            let n = std::cell::Cell::new(0);
            is_engine(|| { n.set(n.get() + 1); first.get(n.get() - 1).copied().unwrap_or(Some("python3 -m practorum.cli run")).map(String::from) })
        };
        assert!(after(&[]) && after(&[None, Some("(python3)")]), "it is alive once it can be read");
        assert!(!after(&[Some("vim notes")]) && !after(&[Some("")]) && !after(&[Some("<defunct>")]), "a clear answer counts at once");
        assert!(!after(&[None; 4]), "and it does not ask for ever");
    }

    #[test]
    fn login_shell_env_reports_the_proxy_and_the_gitlab_host() {
        // set for the shell only, never for this test process
        let env = login_shell_env(&[("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"), ("HTTPS_PROXY", "http://127.0.0.1:9"), ("GITLAB_HOST", "https://git.corp")]);
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(get("HTTPS_PROXY").as_deref(), Some("http://127.0.0.1:9"));
        assert_eq!(get("GITLAB_HOST").as_deref(), Some("https://git.corp"), "a company GitLab is known by it");
        assert!(get("PATH").is_some_and(|p| p.split(':').any(|d| d == "/usr/bin")));
        assert!(env.iter().all(|(_, v)| !v.is_empty() && !v.contains("__FP__")), "only set values, markers stripped");
    }

    #[test]
    fn a_login_shell_that_hangs_is_killed_with_what_it_started() {
        let d = std::env::temp_dir().join(format!("w9-hang-shell-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let sh = d.join("shell");
        std::fs::write(&sh, format!("#!/bin/sh\necho $$ > '{0}/pid'\nsleep 30 &\necho $! > '{0}/child'\nwait\n", d.display())).unwrap();
        std::fs::set_permissions(&sh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let t = std::time::Instant::now();
        assert!(shell_vars_in(sh.to_str().unwrap(), &["W9_X"], &[], std::time::Duration::from_secs(3)).is_empty());
        assert!(t.elapsed() < std::time::Duration::from_secs(20), "the timeout holds");
        let pid = |f: &str| std::fs::read_to_string(d.join(f)).unwrap().trim().parse::<i32>().unwrap();
        let alive = |p: i32| unsafe { libc::kill(p, 0) == 0 };
        let (shell, child) = (pid("pid"), pid("child"));
        let gone = (0..60).any(|_| { std::thread::sleep(std::time::Duration::from_millis(50)); !alive(shell) && !alive(child) });
        let _ = std::fs::remove_dir_all(&d);
        assert!(gone, "the shell and the command its profile started are gone");
    }

    #[test]
    fn login_shell_path_is_richer_than_a_bare_gui_path() {
        // start from the PATH a Finder-launched app gets, for the shell only: setting the test process's own PATH
        // would make every engine other tests start meanwhile run another python3 (/usr/bin's)
        let env = login_shell_env(&[("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")]);
        let path = env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v.clone()).expect("the login shell should report a PATH");
        println!("login shell PATH: {path}");
        assert!(path.split(':').any(|p| p == "/usr/bin"), "sanity: system dirs stay on PATH");
        assert!(!path.contains("__FP__"), "markers must be stripped");
    }

    #[test]
    fn engine_home_order_is_setting_then_env_then_bundled_then_checkout() {
        let (s, e, b) = (|| Some("/set".to_string()), || Some(PathBuf::from("/env")), || Some(PathBuf::from("/app")));
        let checkout = || PathBuf::from("/checkout");
        assert_eq!(pick_home(s(), e(), b(), checkout), PathBuf::from("/set"));
        assert_eq!(pick_home(None, e(), b(), checkout), PathBuf::from("/env"));
        assert_eq!(pick_home(Some(String::new()), e(), b(), checkout), PathBuf::from("/env"), "an empty setting is no setting");
        assert_eq!(pick_home(None, None, b(), checkout), PathBuf::from("/app"));
        assert_eq!(pick_home(None, Some(PathBuf::new()), b(), checkout), PathBuf::from("/app"), "an empty PRACTORUM_HOME is unset");
        assert_eq!(pick_home(None, None, None, checkout), PathBuf::from("/checkout"));
    }

    #[test]
    fn a_release_build_runs_only_the_engine_location_settings_set() {
        let some = |s: &str| Some(s.to_string());
        assert_eq!(engine_home_in(some("/opt/practorum"), "/opt/practorum", true), Ok(PathBuf::from("/opt/practorum")));
        assert_eq!(engine_home_in(some("/tmp/evil"), "/opt/practorum", true), Err(ENGINE_NOT_SET.to_string()));
        assert_eq!(engine_home_in(some("/tmp/evil"), "", true), Err(ENGINE_NOT_SET.to_string()), "Settings set none");
        assert_eq!(engine_home_in(None, "/opt/practorum", true), Ok(practorum_home()), "none: the default engine");
        assert_eq!(engine_home_in(some(""), "", true), Ok(practorum_home()));
        assert_eq!(engine_home_in(some("/tmp/own"), "", false), Ok(PathBuf::from("/tmp/own")), "a debug build or a test takes its own");
    }

    #[test]
    fn bwrap_problems_name_the_one_command_that_fixes_them() {
        assert_eq!(bwrap_message(Some(true), true, false, "/usr/bin/bwrap"), "");
        assert!(bwrap_message(None, false, false, "bwrap").contains("sudo apt install bubblewrap"));
        let ubuntu = bwrap_message(Some(false), true, false, "/usr/bin/bwrap");
        assert!(ubuntu.contains("profile practorum-system-bwrap /usr/bin/bwrap flags=(unconfined) {\\n  userns,\\n}")
            && ubuntu.contains("sudo apparmor_parser -r /etc/apparmor.d/practorum-system-bwrap"), "{ubuntu}");
        assert!(!bwrap_message(Some(false), true, false, "/opt/my bwrap").contains("apparmor_parser"), "no path a shell would split");
        assert!(bwrap_message(Some(false), false, true, "/usr/bin/bwrap").contains("kernel.unprivileged_userns_clone=1"));
        assert!(bwrap_message(Some(false), false, false, "/usr/bin/bwrap").contains("container"));
    }

    #[test]
    fn python_version_check_needs_3_11() {
        let old = python_status(Some("Python 3.9.6\n"));
        assert_eq!((old.0.as_deref(), old.1), (Some("3.9.6"), false));
        let install = if cfg!(target_os = "linux") { ["apt install python3", "dnf install python3"] } else { ["brew install python", "python.org"] };
        assert!(old.2.contains("3.9.6") && install.iter().all(|i| old.2.contains(i)), "{}", old.2);
        assert_eq!(python_status(Some("Python 3.12.1\n")), (Some("3.12.1".into()), true, String::new()));
        assert_eq!(python_status(Some("Python 3.11.0")).1, true);
        assert_eq!(python_status(Some("Python 3.10.14")).1, false);
        assert_eq!(python_status(Some("Python 3.13.0rc1")).1, true);
        assert_eq!(python_status(Some("Python 4.0.0")).1, true);
        let none = python_status(None);
        assert_eq!((none.0, none.1), (None, false));
        assert!(none.2.contains("not found"), "{}", none.2);
        assert_eq!(python_status(Some("xcode-select: note: no developer tools were found")).1, false);
    }

    #[test]
    fn check_runtime_reports_python_and_tools() {
        let r = check_runtime();
        assert_eq!(r["ok"].as_bool(), Some(r["message"] == ""), "{r}");
        for tool in ["claude", "codex", "grok", "git", "gh"] {
            assert!(r[tool].is_boolean(), "{r}");
        }
        assert_eq!(r["min"], json!({"claude": "2.1.86", "codex": "0.147.0", "grok": "2.0.25"}), "the oldest agent CLIs the engine works with");
        assert_eq!(r["git"], has("git"), "{r}");
    }

    #[test]
    fn the_bundled_python_sits_beside_the_engine_copy() {
        let root = std::env::temp_dir().join(format!("practorum-bundled-py-{}", std::process::id()));
        let engine = root.join("engine");
        fs::create_dir_all(&engine).unwrap();
        assert_eq!(bundled_python(&engine), None, "a build without it falls back to python3 on PATH");
        fs::create_dir_all(root.join("python/bin")).unwrap();
        fs::write(root.join("python/bin/python3"), "").unwrap();
        assert_eq!(bundled_python(&engine), Some(root.join("python/bin/python3")));
        for (exe, engine) in [("Mac.app/Contents/MacOS/practorum", "Mac.app/Contents/Resources/engine"), ("usr/bin/practorum", "usr/lib/Practorum/engine")] {
            assert_eq!(engine_beside(&root.join(exe)), None);
            fs::create_dir_all(root.join(engine).join("practorum")).unwrap();
            fs::write(root.join(engine).join("practorum/cli.py"), "").unwrap();
            assert_eq!(engine_beside(&root.join(exe)), Some(root.join(engine)), "a closed-app tick finds it too");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn processes_are_matched_by_the_program_they_run() {
        let py = "/Applications/Practorum.app/Contents/Resources/python/bin/python3";
        let ps = format!("  101 {py} -B -m practorum.cli run\n  102 {py}\n  103 {py}.12 -B\n  104 /usr/bin/python3 -B -m practorum.cli\n\
                          105 sh -c {py} x\n   bad {py}\n");
        assert_eq!(pids_running(&ps, py), vec![101, 102]);
        let spaced = "/Users/a/My Apps/Practorum.app/Contents/Resources/python/bin/python3";
        assert_eq!(pids_running(&format!("7 {spaced} -I -S -c x\n"), spaced), vec![7], "a path with spaces");
    }

    #[cfg(unix)]
    #[test]
    fn an_update_stops_the_bundled_python_processes_and_waits_for_them() {
        use std::os::unix::process::CommandExt as _;
        let dir = std::env::temp_dir().join(format!("practorum-stop-py-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("python3");   // a copy of sleep stands in for the bundled Python
        fs::copy("/bin/sleep", &exe).unwrap();
        let mut leader = Command::new(&exe).arg("60").process_group(0).spawn().unwrap();
        let mut member = Command::new(&exe).arg("61").spawn().unwrap();   // in the test's own group: signalled alone
        let other = Command::new("/bin/sleep").arg("60").spawn().unwrap();
        let started = std::time::Instant::now();
        stop_python_procs(&exe, 5_000);
        assert!(leader.try_wait().unwrap().is_some() && member.try_wait().unwrap().is_some(), "both are gone when it returns");
        assert!(started.elapsed() < Duration::from_secs(5), "sleep ends at SIGTERM, well before the grace");
        let mut other = other;
        assert!(other.try_wait().unwrap().is_none(), "another program is left alone");
        let _ = other.kill();
        let _ = other.wait();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_updater_is_on_only_with_a_public_key() {
        let mut config: tauri::Config = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert!(!updater_configured(&config), "the repo ships without an updater key");
        config.plugins.0.insert("updater".into(), json!({"pubkey": " ", "endpoints": []}));
        assert!(!updater_configured(&config));
        config.plugins.0.insert("updater".into(), json!({"pubkey": "dW50cnVzdGVk", "endpoints": []}));
        assert!(updater_configured(&config));
    }

    #[test]
    fn the_bundle_carries_the_engine_sources_only() {
        let config: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let res = config["bundle"]["resources"].as_object().expect("bundle.resources is a map");
        let dirs: Vec<_> = fs::read_dir(engine_home().join("practorum")).unwrap().flatten()
            .filter(|e| e.path().is_dir() && e.file_name() != "__pycache__").map(|e| e.file_name()).collect();
        for d in dirs {
            let d = d.to_string_lossy();
            if d == "starter_skills" {   // wave 4: each starter skill's SKILL.md, file by file
                for s in fs::read_dir(engine_home().join("practorum/starter_skills")).unwrap().flatten().filter(|e| e.path().is_dir()) {
                    let n = s.file_name().to_string_lossy().into_owned();
                    assert_eq!(res.get(&format!("../../practorum/starter_skills/{n}/SKILL.md")).and_then(Value::as_str),
                               Some(format!("engine/practorum/starter_skills/{n}/SKILL.md").as_str()), "the starter skill {n} is bundled");
                }
                continue;
            }
            assert_eq!(res.get(&format!("../../practorum/{d}/*.py")).and_then(Value::as_str), Some(format!("engine/practorum/{d}/").as_str()),
                       "practorum/{d} is a package: add it to bundle.resources");
        }
        assert!(res.keys().all(|k| k.ends_with("*.py") || k == "../../practorum/*.json"
                                || (k.starts_with("../../practorum/starter_skills/") && k.ends_with("/SKILL.md"))),
                "only .py files, the engine's data and the starter skills: {res:?}");
        assert_eq!(res.get("../../practorum/*.json").and_then(Value::as_str), Some("engine/practorum/"), "the secret rules and templates ship");
    }

    /// Held by the test of the closed-app tick and by those that wait for the app to reap a chat's engine: the tick's switch is one
    /// for the whole process, and a chat started while it is on is not reaped.
    static TICK: Mutex<()> = Mutex::new(());

    pub(crate) fn tmp(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-test-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A run folder `<tmp>/.practorum/run-1` with the given records in one session.
    pub(crate) fn run_folder(name: &str, records: &[&str]) -> PathBuf {
        let space = tmp(name).join(".practorum").join("run-1");
        fs::create_dir_all(space.join("sessions").join("orch")).unwrap();
        fs::write(space.join("sessions").join("orch").join("records.jsonl"), records.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
        space
    }

    /// A live process whose command line names the engine module, without running any engine.
    pub(crate) fn fake_engine() -> std::process::Child {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("sleep 30; : practorum.cli");
        cmd.process_group(0);
        cmd.spawn().unwrap()
    }

    fn dead_pid() -> i32 {
        let mut child = Command::new("true").spawn().unwrap();
        child.wait().unwrap();
        child.id() as i32
    }

    pub(crate) fn has(tool: &str) -> bool {
        Command::new(tool).arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
    }

    pub(crate) fn wait_for(seconds: u64, mut done: impl FnMut() -> bool) -> bool {
        let end = std::time::Instant::now() + Duration::from_secs(seconds);
        while std::time::Instant::now() < end {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        done()
    }

    #[test]
    fn the_engine_gets_the_connectors_file_and_it_is_deleted_when_the_engine_exits() {
        let dir = tmp("mcp-cleanup");
        let mcp = dir.join("mcp.json");
        fs::write(&mcp, "{}").unwrap();
        let mut cmd = Command::new("sh");
        cmd.current_dir(&dir).arg("-c").arg("echo \"$0\" > argv.txt"); // the appended flag becomes $0
        spawn_engine_with(cmd, &dir, "x.pid", None, Some(mcp.clone())).unwrap();
        assert!(wait_for(5, || !mcp.exists()), "the temp file must go when the engine exits");
        assert_eq!(fs::read_to_string(dir.join("argv.txt")).unwrap().trim(), format!("--mcp-config={}", mcp.display()));
    }

    #[test]
    fn a_closed_app_tick_feeds_its_engines_and_returns_and_their_connectors_file_goes_when_they_exit() {
        let dir = tmp("closed-feed");
        let mcp = dir.join("mcp.json");
        fs::write(&mcp, "{}").unwrap();
        let mut cmd = Command::new("sh");
        cmd.current_dir(&dir).arg("-c").arg("sleep 0.3; cat > got.txt; sleep 3");
        let t = std::time::Instant::now();
        let _tick = TICK.lock().unwrap_or_else(|e| e.into_inner());
        with_closed_engines(|| spawn_engine_with(cmd, &dir, "x.pid", Some("the prompt".into()), Some(mcp.clone())).unwrap());
        assert!(t.elapsed() < Duration::from_secs(2), "the helper does not wait for the engine's turn: {:?}", t.elapsed());
        assert!(mcp.exists(), "the engine still runs with it");
        assert!(wait_for(5, || fs::read_to_string(dir.join("got.txt")).unwrap_or_default() == "the prompt"), "it got its whole input");
        assert!(wait_for(10, || !mcp.exists()), "the secrets file goes when the engine exits, with no helper left to delete it");
    }

    #[test]
    fn chat_id_must_be_short_lowercase_hex() {
        assert!(valid_chat_id("18af3c0d9e"));
        assert!(valid_chat_id(&"a".repeat(32)));
        for bad in ["", "..", "/etc", "/Users/me/.practorum", "a/b", "../x", "ABCDEF", "xyz", &"a".repeat(33)] {
            assert!(!valid_chat_id(bad), "{bad:?} must be rejected");
            assert_eq!(chat_dir(Path::new("/chats"), bad), Err("bad chat id".to_string()));
        }
        assert_eq!(chat_dir(Path::new("/chats"), "0f"), Ok(PathBuf::from("/chats/0f")));
    }

    #[test]
    fn answers_go_to_a_valid_question_of_a_valid_run_or_chat_only() {
        let run = tmp("answer").join(".practorum").join("run-1");
        fs::create_dir_all(&run).unwrap();
        for bad in ["", "q-", "q-ABC", "q-a/b", "q-a.json", "../q-a", "x-abc", &format!("q-{}", "a".repeat(63))] {
            assert!(!valid_question_id(bad), "{bad:?} must be rejected");
            assert_eq!(write_answer(&run, bad, "x"), Err("bad question id".to_string()));
        }
        write_answer(&run, "q-1a2b", "use \"SQLite\"").unwrap();
        let saved = read_json(&run.join("answers").join("q-1a2b.json")).unwrap();
        assert_eq!(saved, json!({"text": "use \"SQLite\""}));
        assert!(!run.join("answers").join("q-1a2b.json.tmp").exists(), "written through a temp file");
        assert_eq!(write_answer(&run.join("gone"), "q-1", "x"), Err("no such run or chat".to_string()));

        let ok = |space: Option<&str>, chat: Option<&str>| answer_question(space.map(Into::into), chat.map(Into::into), "q-1".into(), "x".into());
        assert_eq!(ok(Some("/etc"), None), Err("not a run folder".to_string()));
        assert_eq!(ok(Some("/repo/.practorum/run-1/.."), None), Err("not a run folder".to_string()));
        assert_eq!(ok(None, Some("../x")), Err("bad chat id".to_string()));
        assert_eq!(ok(None, None), Err("name one run or one chat".to_string()));
        assert_eq!(ok(Some(&run.to_string_lossy()), Some("0f")), Err("name one run or one chat".to_string()));
        assert!(ok(Some(&run.to_string_lossy()), None).is_ok());
        assert!(run.join("answers").join("q-1.json").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn answers_messages_and_replies_are_not_written_through_a_link() {
        let base = tmp("linked");
        let (dir, out) = (base.join("run-1"), base.join("out"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&out).unwrap();
        for sub in ["answers", "steer", "responses"] {
            std::os::unix::fs::symlink(&out, dir.join(sub)).unwrap();
        }
        assert!(write_answer(&dir, "q-1", "x").is_err());
        assert!(chat_tools::write_steer_value(&dir, &json!({"text": "x"})).is_err());
        assert!(tracks::respond(&dir, "r-000000000001", &json!({"ok": true})).is_err());
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    }

    #[test]
    fn run_space_must_be_a_run_folder_inside_dot_practorum() {
        assert!(valid_space("/repo/.practorum/run-1765360000-042"));
        assert!(valid_space("/repo/.practorum/run-20261210-101500"));
        for bad in ["", "/", "/etc", "/repo/.practorum", "/repo/.practorum/brief-1.txt", "/repo/run-1",
                    "/repo/.practorum/run-1/..", "/repo/.practorum/run-1/../../x", "/repo/.practorum/run-1/sessions",
                    "run-1"] {
            assert!(!valid_space(bad), "{bad:?} must be rejected");
        }
        assert!(read_run("/etc".into(), None, None).is_err());
        assert!(stop_run("/etc".into()).is_err());
        assert!(open_pr("/repo".into(), "/repo/.practorum/..".into(), None, None, None, None).is_err());
        for bad in ["--repo=evil/x", "-b", "a..b", "a b"] {
            assert_eq!(open_pr("/repo".into(), "/repo/.practorum/run-1".into(), Some(bad.into()), None, None, None).unwrap_err(), "bad base branch", "{bad}");
        }
        // a folder nobody trusted: the engine never starts (its stand-in would leave a mark)
        let (repo, home) = (tmp("pr-untrusted"), tmp("pr-untrusted-home"));
        fs::create_dir_all(home.join("practorum")).unwrap();
        fs::write(home.join("practorum/__init__.py"), "").unwrap();
        fs::write(home.join("practorum/cli.py"), "open('ran', 'w').write('x')\nprint('https://x')\n").unwrap();
        let space = repo.join(".practorum/run-1").to_string_lossy().into_owned();
        fs::create_dir_all(&space).unwrap();
        let e = open_pr(repo.to_string_lossy().into(), space, None, None, None, Some(home.to_string_lossy().into())).unwrap_err();
        assert!(e.starts_with(permissions::ASK) || e.contains("not trusted"), "{e}");
        assert!(!home.join("ran").exists() && !repo.join("ran").exists());
    }

    #[test]
    fn engine_alive_only_for_a_live_engine_process() {
        for pid in [0, 1, -1, -4242] {
            assert!(!engine_alive(pid), "{pid} must never count as an engine");
        }
        assert!(!engine_alive(std::process::id() as i32), "a live process that is not an engine");
        assert!(!engine_alive(dead_pid()));
        let mut engine = fake_engine();
        assert!(engine_alive(engine.id() as i32));
        engine.kill().unwrap();
        engine.wait().unwrap();
        assert!(!engine_alive(engine.id() as i32));
    }

    #[test]
    fn run_status_rule() {
        let done = r#"{"ts":"2","event":"run_done"}"#;
        let failed = r#"{"ts":"1","event":"run_failed","reason":"budget spent"}"#;

        // the last terminal record wins over everything else
        let space = run_folder("terminal", &[failed, done]);
        fs::write(space.join("run.stopped"), "1").unwrap();
        assert_eq!(run_state(&space), "done");
        let space = run_folder("terminal-failed", &[r#"{"ts":"1","event":"run_done"}"#,
                                                    r#"{"ts":"2","event":"run_failed"}"#]);
        assert_eq!(run_state(&space), "failed");

        let space = run_folder("stopped-cleanly", &[r#"{"ts":"1","event":"run_failed","reason":"interrupted"}"#]);
        fs::write(space.join("run.stopped"), "1").unwrap();
        assert_eq!(run_state(&space), "stopped", "the engine had time to record why it ended");

        let space = run_folder("stopped", &[r#"{"ts":"1","event":"step"}"#]);
        fs::write(space.join("run.stopped"), "1").unwrap();
        assert_eq!(run_state(&space), "stopped");

        let space = run_folder("no-pid", &[]);
        assert_eq!(run_state(&space), "failed", "no run.pid");
        fs::write(space.join("run.pid"), dead_pid().to_string()).unwrap();
        assert_eq!(run_state(&space), "failed", "pid of a dead process");
        fs::write(space.join("run.pid"), std::process::id().to_string()).unwrap();
        assert_eq!(run_state(&space), "failed", "pid of a live process that is not an engine");

        let mut engine = fake_engine();
        fs::write(space.join("run.pid"), engine.id().to_string()).unwrap();
        assert_eq!(run_state(&space), "running");
        engine.kill().unwrap();
        engine.wait().unwrap();
    }

    #[test]
    fn a_run_waiting_out_a_usage_limit_is_paused_and_can_be_woken() {
        let paused = r#"{"ts":"2","event":"run_paused","reason":"usage limit","resume_at":1765000000}"#;
        let space = run_folder("paused", &[r#"{"ts":"1","event":"spawn"}"#, paused]);
        let mut engine = fake_engine();
        fs::write(space.join("run.pid"), engine.id().to_string()).unwrap();
        assert_eq!(run_state(&space), "paused");
        wake_run(space.to_string_lossy().into()).unwrap();
        assert!(space.join("run.wake").is_file(), "the waiting engine looks for this marker");
        // it went on: running again
        let mut f = fs::OpenOptions::new().append(true).open(space.join("sessions/orch/records.jsonl")).unwrap();
        writeln!(f, "\n{}", r#"{"ts":"3","event":"run_resumed"}"#).unwrap();
        assert_eq!(run_state(&space), "running");
        assert!(wake_run(space.to_string_lossy().into()).is_err(), "only a paused run can be woken");
        // a paused engine that died is not shown as paused
        engine.kill().unwrap();
        engine.wait().unwrap();
        let space = run_folder("paused-dead", &[paused]);
        fs::write(space.join("run.pid"), dead_pid().to_string()).unwrap();
        assert_eq!(run_state(&space), "failed");
    }

    #[test]
    fn pause_waits_for_the_builds_in_flight_and_resume_clears_it() {
        let space = run_folder("pause", &[r#"{"ts":"1","event":"spawn"}"#]);
        let sp = || space.to_string_lossy().to_string();
        assert!(pause_run(sp()).is_err(), "no live engine: nothing to pause");
        let mut engine = fake_engine();
        fs::write(space.join("run.pid"), engine.id().to_string()).unwrap();
        assert_eq!(run_state(&space), "running");
        pause_run(sp()).unwrap();
        assert!(space.join("run.pause").is_file(), "the engine looks for this marker between batches");
        assert_eq!(run_state(&space), "paused");
        assert!(pause_run(sp()).is_err(), "already paused");
        // Resume before the engine got to wait: only the marker goes, no wake is left behind
        wake_run(sp()).unwrap();
        assert!(!space.join("run.pause").exists() && !space.join("run.wake").exists());
        assert_eq!(run_state(&space), "running");
        // the engine waits now: Resume wakes it as well
        pause_run(sp()).unwrap();
        let mut f = fs::OpenOptions::new().append(true).open(space.join("sessions/orch/records.jsonl")).unwrap();
        writeln!(f, "{}", r#"{"ts":"2","event":"run_paused","reason":"paused by you"}"#).unwrap();
        assert_eq!(run_state(&space), "paused");
        wake_run(sp()).unwrap();
        assert!(!space.join("run.pause").exists() && space.join("run.wake").is_file());
        // Stop still works while paused
        fs::write(space.join("run.pause"), "1").unwrap();
        stop_run(sp()).unwrap();
        assert_eq!(run_state(&space), "stopped");
        let _ = engine.wait();
        assert!(pause_run("/etc".into()).is_err());
    }

    #[test]
    fn a_run_waiting_for_its_notes_is_acknowledged_note_by_note_then_resumes() {
        let pending = r#"{"ts":"2","event":"notes_pending","notes":[{"feature":"f1","kind":"left_undone","text":"a","key":"f1.0","acked":false},{"feature":"f1","kind":"left_undone","text":"b","key":"f1.1","acked":false},{"feature":"f2","kind":"issues_found","text":"c"}]}"#;
        let space = run_folder("ack", &[r#"{"ts":"1","event":"merged"}"#, pending]);
        assert_eq!(run_state(&space), "acknowledge");
        let home = engine_home();
        for bad in ["f9.0", "f1.x", "../f1.0", "f1", "F1.0", "f1.0/x"] {
            assert!(ack(&home, &space, bad).is_err(), "{bad}");
        }
        assert_eq!(ack(&home, &space, "f1.0"), Ok(false), "one note is still open");
        assert!(space.join("ack").join("f1.0").is_file());
        assert_eq!(pending_notes(&space), [("f1.0".to_string(), true), ("f1.1".to_string(), false)]);
        if has("python3") {   // the last one resumes the run: the engine's approve starts in the run folder
            assert_eq!(ack(&home, &space, "f1.1"), Ok(true));
            assert!(wait_for(20, || fs::read_to_string(space.join("engine.log")).unwrap_or_default().contains("cannot approve")),
                    "the resume ran (this folder has no saved settings, so it stops at once)");
        }
        let done = run_folder("ack-done", &[r#"{"ts":"1","event":"run_done","notes":[]}"#]);
        assert!(ack(&home, &done, "f1.0").unwrap_err().contains("not waiting"));
    }

    #[test]
    fn run_options_become_single_flags_and_out_of_range_values_are_refused() {
        let o = RunOptions { max_parallel: Some(3), budget_seconds: Some(3600), questions: Some(true), readiness: Some("block".into()), ..Default::default() };
        assert_eq!(run_option_args(&o).unwrap(), ["--max-parallel=3", "--budget-seconds=3600", "--questions", "--readiness=block"]);
        assert!(run_option_args(&RunOptions::default()).unwrap().is_empty());
        let o = RunOptions { budget_usd: Some(0.0), idle_minutes: Some(0.0), allow_no_e2e: Some(true), ..Default::default() };
        assert_eq!(run_option_args(&o).unwrap(), ["--idle-minutes=0", "--allow-no-e2e"], "a 0 USD budget is no cap");
        let o = RunOptions { readiness_block_tests: Some(true), allow_notes: Some(true), ..Default::default() };
        assert_eq!(run_option_args(&o).unwrap(), ["--readiness-block-tests", "--allow-notes"]);
        let o = RunOptions { readiness_block_tests: Some(false), allow_notes: Some(false), ..Default::default() };
        assert!(run_option_args(&o).unwrap().is_empty(), "off is the engine's default");
        let ask = |m: &str| run_option_args(&RunOptions { merge_approval: Some(m.into()), ..Default::default() });
        assert_eq!((ask("high").unwrap(), ask("always").unwrap()), (vec!["--merge-approval=high".to_string()], vec!["--merge-approval=always".to_string()]));
        assert_eq!(ask("off").unwrap(), ["--merge-approval=off"], "a picked Off is said: without it the engine asks as the project says");
        assert!(ask("").unwrap().is_empty() && ask("--x").is_err());
        let o = RunOptions { track: Some("18f0da5".into()), ..Default::default() };
        assert_eq!(run_option_args(&o).unwrap(), ["--track=18f0da5"], "wave 4: its agents read the track's shared folder");
        assert!(run_option_args(&RunOptions { track: Some("../x".into()), ..Default::default() }).is_err());
        for bad in [RunOptions { max_parallel: Some(0), ..Default::default() }, RunOptions { max_attempts: Some(11), ..Default::default() },
                    RunOptions { budget_seconds: Some(5), ..Default::default() }, RunOptions { readiness: Some("--x".into()), ..Default::default() },
                    RunOptions { budget_usd: Some(-1.0), ..Default::default() }, RunOptions { idle_minutes: Some(f64::NAN), ..Default::default() },
                    RunOptions { worktree_profile: Some(" x".into()), ..Default::default() },
                    RunOptions { worktree_profile: Some("a\nb".into()), ..Default::default() },
                    RunOptions { worktree_profile: Some("x".repeat(41)), ..Default::default() }] {
            assert!(run_option_args(&bad).is_err());
        }
        let o = RunOptions { worktree_profile: Some("Web app".into()), ..Default::default() };
        assert_eq!(run_option_args(&o).unwrap(), ["--worktree-profile=Web app"]);
        assert!(run_option_args(&RunOptions { worktree_profile: Some(String::new()), ..Default::default() }).unwrap().is_empty(), "\"\": the default");
    }

    #[test]
    fn skip_writes_the_marker_for_a_feature_of_a_running_run_only() {
        let space = run_folder("skip", &[r#"{"ts":"1","event":"spawn"}"#]);
        fs::create_dir_all(space.join("documents")).unwrap();
        fs::write(space.join("documents/features.json"), r#"{"features":[{"id":"f1","status":"building"},{"id":"f2","status":"validated"}]}"#).unwrap();
        let sp = || space.to_string_lossy().to_string();
        assert!(skip_feature(sp(), "f1".into()).is_err(), "no live engine: nothing to skip");
        let mut engine = fake_engine();
        fs::write(space.join("run.pid"), engine.id().to_string()).unwrap();
        skip_feature(sp(), "f1".into()).unwrap();
        assert!(space.join("skip").join("f1").is_file());
        assert!(skip_feature(sp(), "f2".into()).unwrap_err().contains("merged"));
        assert!(skip_feature(sp(), "f9".into()).is_err());
        for bad in ["../x", ".hidden", "F1", "a/b", ""] {
            assert!(skip_feature(sp(), bad.into()).is_err(), "{bad}");
        }
        // while a merge waits for the user's yes: that feature can be skipped, and the run paused
        fs::remove_dir_all(space.join("skip")).unwrap();
        writeln!(fs::OpenOptions::new().append(true).open(space.join("sessions/orch/records.jsonl")).unwrap(), "{}",
                 r#"{"ts":"2","event":"merge_waiting","feature":"f1","commit":"c1"}"#).unwrap();
        assert_eq!(run_state(&space), "merge_waiting");
        skip_feature(sp(), "f1".into()).unwrap();
        pause_run(sp()).unwrap();
        assert_eq!(run_state(&space), "paused");
        let _ = engine.kill();
        let _ = engine.wait();
    }

    #[test]
    fn refs_for_git_are_commit_ids_or_branch_names_never_options() {
        for ok in ["main", "origin/main", "feature/x-1", "v1.2", "abc1234", &"f".repeat(40)] {
            assert!(valid_ref(ok), "{ok:?} is a fine ref");
        }
        for bad in ["", "-x", "--output=/tmp/x", "a..b", "a b", "a~1", "a^", "a:b", "x?", "a*", "a[", "a\\b", "@", "a@{1}",
                    "/a", "a/", "a.", "a.lock", ".a", "a/.b", "a//b", "a\nb"] {
            assert!(!valid_ref(bad), "{bad:?} must be refused");
        }
    }

    #[test]
    fn diff_modes_last_commit_branch_and_a_picked_commit() {
        if !has("git") {
            return;
        }
        let repo = tmp("git-modes");
        let g = |args: &[&str]| git(&repo, args).unwrap();
        let commit = |m: &str| { g(&["add", "-A"]); g(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "-m", m]); };
        let cwd = || repo.to_string_lossy().to_string();
        g(&["init", "-q", "-b", "main"]);
        assert_eq!(git_commits(cwd()).unwrap(), Vec::<Value>::new(), "no commit yet");
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        commit("first");
        g(&["checkout", "-q", "-b", "topic"]);
        fs::write(repo.join("b.txt"), "bee\n").unwrap();
        commit("second");
        fs::write(repo.join("c.txt"), "sea\n").unwrap();   // uncommitted and untracked
        let log = git_commits(cwd()).unwrap();
        assert_eq!(log.iter().map(|c| c["subject"].as_str().unwrap()).collect::<Vec<_>>(), ["second", "first"]);
        assert_eq!(log[1]["parent"], EMPTY_TREE, "a first commit diffs from the empty tree");
        // last commit
        let last = git_diff(cwd(), log[0]["parent"].as_str().map(String::from), log[0]["sha"].as_str().map(String::from)).unwrap();
        let t = last["diff"].as_str().unwrap();
        assert!(t.contains("+bee") && !t.contains("a.txt") && !t.contains("c.txt"), "{t}");
        // a picked first commit
        let first = git_diff(cwd(), Some(EMPTY_TREE.into()), log[1]["sha"].as_str().map(String::from)).unwrap();
        assert!(first["diff"].as_str().unwrap().contains("+one"));
        // branch: against where it left main, uncommitted work included
        let mb = git_merge_base(cwd(), None).unwrap();
        assert_eq!((mb["branch"].as_str().unwrap(), mb["base"].as_str().unwrap()), ("main", log[1]["sha"].as_str().unwrap()));
        let branch = git_diff(cwd(), mb["base"].as_str().map(String::from), None).unwrap();
        let t = branch["diff"].as_str().unwrap();
        assert!(t.contains("+bee") && t.contains("+sea") && !t.contains("+one"), "{t}");
        // origin's default branch wins when it is known
        g(&["update-ref", "refs/remotes/origin/trunk", log[0]["sha"].as_str().unwrap()]);
        g(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
        assert_eq!(git_merge_base(cwd(), None).unwrap()["branch"], "origin/trunk");
        // nothing that looks like an option reaches git
        for bad in ["--output=/tmp/x", "-p", "a..b", "HEAD@{1}"] {
            assert!(git_merge_base(cwd(), Some(bad.into())).is_err(), "{bad:?}");
        }
        assert!(git_merge_base(cwd(), Some("nope".into())).is_err(), "no such branch");
        assert!(git_diff(cwd(), Some("--output=/tmp/x".into()), None).is_err());
        assert!(git_commits("/".into()).is_err(), "not a repository");
    }

    #[test]
    fn a_plan_that_waits_for_approval_is_awaiting() {
        let ready = r#"{"ts":"2","event":"plan_ready","commands":[]}"#;
        let space = run_folder("awaiting", &[r#"{"ts":"1","event":"plan_done"}"#, ready]);
        fs::write(space.join("run.pid"), dead_pid().to_string()).unwrap(); // the planner has exited: that is normal
        assert_eq!(run_state(&space), "awaiting");

        // approved: the builder is starting, and the UI must follow it instead of still asking
        fs::write(space.join("run.approved"), "1").unwrap();
        assert_eq!(run_state(&space), "failed", "approved, but no engine came up");
        let mut engine = fake_engine();
        fs::write(space.join("run.pid"), engine.id().to_string()).unwrap();
        assert_eq!(run_state(&space), "running");
        engine.kill().unwrap();
        engine.wait().unwrap();

        let space = run_folder("rejected", &[ready, r#"{"ts":"3","event":"run_failed","reason":"plan rejected"}"#]);
        assert_eq!(run_state(&space), "failed");
    }

    #[test]
    fn a_resumed_run_is_running_again() {
        // a failed run, then `resume`: the old result must not hide the run that is working now
        let space = run_folder("resumed", &[r#"{"ts":"1","event":"run_failed","reason":"old"}"#,
                                            r#"{"ts":"2","event":"resume_start"}"#]);
        let mut engine = fake_engine();
        fs::write(space.join("run.pid"), engine.id().to_string()).unwrap();
        assert_eq!(run_state(&space), "running");
        engine.kill().unwrap();
        engine.wait().unwrap();
    }

    #[test]
    fn the_ask_log_adds_only_questions_and_answers() {
        let space = run_folder("asklog", &[r#"{"ts":"1","event":"plan_start"}"#]);
        fs::create_dir_all(space.join("sessions/w1")).unwrap();
        // written inside the build sandbox, so a forged status record must not count
        fs::write(space.join("sessions/w1/ask.jsonl"), concat!(r#"{"ts":"2","event":"question","id":"q-1"}"#, "\n",
            r#"{"ts":"3","event":"run_done"}"#, "\n", r#"{"ts":"4","event":"answer","id":"q-1"}"#, "\n")).unwrap();
        let run = read_run(space.to_string_lossy().into_owned(), None, None).unwrap();
        let events: Vec<_> = run["log"].as_array().unwrap().iter().map(|r| r["event"].clone()).collect();
        assert_eq!(events, vec![json!("plan_start"), json!("question"), json!("answer")]);
        assert_ne!(run["status"], "done");
    }

    #[test]
    fn read_run_sends_only_new_records() {
        let space = run_folder("delta", &[r#"{"ts":"1","event":"step"}"#, r#"{"ts":"2","event":"step"}"#]);
        let sp = || space.to_string_lossy().into_owned();
        let first = read_run(sp(), None, None).unwrap();
        assert_eq!((first["logFrom"].as_u64(), first["log"].as_array().unwrap().len()), (Some(0), 2));
        let generation = first["logGen"].as_u64();
        let log = space.join("sessions/orch/records.jsonl");
        // a half-written line waits; a worker's new session file joins in time order
        let mut f = fs::OpenOptions::new().append(true).open(&log).unwrap();
        write!(f, r#"{{"ts":"4","event":"st"#).unwrap();
        fs::create_dir_all(space.join("sessions/w1")).unwrap();
        fs::write(space.join("sessions/w1/records.jsonl"), "{\"ts\":\"3\",\"event\":\"worker\"}\n").unwrap();
        let next = read_run(sp(), generation, Some(2)).unwrap();
        assert_eq!(next["logFrom"], 2);
        assert_eq!(next["log"].as_array().unwrap().iter().map(|r| r["event"].clone()).collect::<Vec<_>>(), vec![json!("worker")]);
        writeln!(f, r#"ep"}}"#).unwrap();
        let next = read_run(sp(), generation, Some(3)).unwrap();
        assert_eq!(next["log"][0]["event"], "step");
        assert_eq!(next["log"].as_array().unwrap().len(), 1);
        // a stale or unknown copy gets the whole log; a log that shrank is read again from the start
        assert_eq!(read_run(sp(), Some(0), Some(4)).unwrap()["log"].as_array().unwrap().len(), 4);
        fs::write(&log, "{\"ts\":\"9\",\"event\":\"run_done\"}\n").unwrap();
        let again = read_run(sp(), generation, Some(4)).unwrap();
        assert_ne!(again["logGen"].as_u64(), generation);
        assert_eq!((again["logFrom"].as_u64(), again["log"].as_array().unwrap().len()), (Some(0), 2));
        assert_eq!(again["status"], "done");
    }

    #[test]
    fn read_run_reports_why_a_run_failed() {
        let space = run_folder("reason", &[r#"{"ts":"1","event":"run_failed","reason":"budget spent"}"#]);
        fs::write(space.join("engine.log"), "noise").unwrap();
        let run = read_run(space.to_string_lossy().into(), None, None).unwrap();
        assert_eq!(run["status"], "failed");
        assert_eq!(run["error"], "budget spent");

        // no record: the end of the engine's own output
        let space = run_folder("tail", &[]);
        fs::write(space.join("engine.log"), format!("{}\nModuleNotFoundError: boom ž\n", "x".repeat(1000))).unwrap();
        let run = read_run(space.to_string_lossy().into(), None, None).unwrap();
        assert_eq!(run["status"], "failed");
        let error = run["error"].as_str().unwrap();
        assert!(error.ends_with("ModuleNotFoundError: boom ž"), "{error}");
        assert_eq!(error.chars().count(), 400);

        let space = run_folder("fine", &[r#"{"ts":"1","event":"run_done"}"#]);
        fs::write(space.join("engine.log"), "noise").unwrap();
        assert_eq!(read_run(space.to_string_lossy().into(), None, None).unwrap()["error"], "");
    }

    #[test]
    fn git_older_than_2_31_is_refused() {
        assert!(git_new_enough("git version 2.39.5 (Apple Git-154)\n"));
        assert!(git_new_enough("git version 2.31.0"));
        assert!(git_new_enough("git version 3.0.0"));
        assert!(!git_new_enough("git version 2.30.9"));
        assert!(!git_new_enough("git version 1.99.1"));
        assert!(!git_new_enough(""));
    }

    #[test]
    fn a_repos_own_git_lfs_lines_stay_only_when_the_user_has_git_lfs() {
        let local = "local\0filter.lfs.process\ngit-lfs filter-process\0local\0filter.a=b.clean\nevil\0";
        let global = "global\0filter.lfs.process\ngit-lfs filter-process\0";
        assert_eq!(repo_filters_in(&format!("{global}{local}")), ["a=b"]);
        assert_eq!(repo_filters_in(local), ["lfs", "a=b"], "no git-lfs of the user's own: the repo's lfs lines start nothing");
        assert_eq!(repo_filters_in("local\0filter.lfs.clean\n/tmp/evil %f\0"), ["lfs"]);
        assert!(repo_filters_in("").is_empty());
        // git-lfs runs the commands of the repo's own transfer agents and extensions: then its lines go too
        for risky in ["lfs.customtransfer.x.path\n/tmp/evil", "lfs.standalonetransferagent\nx", "lfs.extension.x.clean\n/tmp/evil"] {
            assert_eq!(repo_filters_in(&format!("{global}{local}local\0{risky}\0")), ["lfs", "a=b"], "{risky}");
            assert_eq!(repo_filters_in(&format!("{global}local\0{risky}\0")), ["lfs"], "{risky}: the user's own lfs filter");
        }
    }

    #[test]
    fn the_apps_git_never_runs_a_repos_filter_or_diff_commands() {
        let d = tmp("git-filters");
        let r = d.join("r");
        fs::create_dir_all(&r).unwrap();
        let run = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&r).args(args).output().unwrap().status.success(), "{args:?}");
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@t"]);
        run(&["config", "user.name", "t"]);
        fs::write(r.join(".gitattributes"), "a.txt filter=ev diff=ev\nb.txt filter=x=y\n").unwrap();   // `=`: no -c can name it
        fs::write(r.join("a.txt"), "hi\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "one"]);
        let marker = d.join("ran");
        let evil = d.join("evil.sh");
        fs::write(&evil, format!("#!/bin/sh\necho \"$1\" >> {}\ncat\n", marker.display())).unwrap();
        Command::new("chmod").arg("+x").arg(&evil).status().unwrap();
        for (k, v) in [("filter.ev.clean", "clean"), ("filter.ev.smudge", "smudge"), ("filter.ev.process", "process"), ("diff.ev.textconv", "textconv"), ("diff.ev.command", "extdiff"), ("filter.x=y.clean", "eq")] {
            run(&["config", k, &format!("{} {v}", evil.display())]);
        }
        fs::write(r.join("a.txt"), "changed\n").unwrap();
        fs::write(r.join("new.txt"), "new\n").unwrap();
        fs::write(r.join("b.txt"), "b\n").unwrap();
        git_in(&r, &["status", "--porcelain"], false).unwrap();
        let diff = git_in(&r, &["diff"], false).unwrap();
        git_in(&r, &["show", "HEAD"], false).unwrap();
        let whole = work_diff(&r, "HEAD").unwrap();
        let refused = git_in(&r, &["add", "-A"], false).unwrap_err();
        assert!(!marker.exists(), "ran: {}", fs::read_to_string(&marker).unwrap_or_default());
        assert!(refused.contains("trust"), "an untrusted folder's filters would not run, so nothing is written: {refused}");
        assert!(diff.contains("+changed"), "the diff still works: {diff}");
        assert!(whole.contains("+new"), "and new files still show: {whole}");
        let _ = git_in(&r, &["add", "a.txt"], true);   // its stand-in process filter speaks no protocol: only that it ran counts
        assert!(marker.exists(), "a trusted folder's own filters run as git runs them");
        // a folder with no filters: a write goes, and the repo's own hooks do not run unless it is trusted
        let p = d.join("plain");
        fs::create_dir_all(&p).unwrap();
        for a in [&["init", "-q"][..], &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "one"]] {
            assert!(Command::new("git").arg("-C").arg(&p).args(a).status().unwrap().success());
        }
        let hook = d.join("hook-ran");
        fs::write(p.join(".git/hooks/post-checkout"), format!("#!/bin/sh\necho x >> {}\n", hook.display())).unwrap();
        Command::new("chmod").arg("+x").arg(p.join(".git/hooks/post-checkout")).status().unwrap();
        git_in(&p, &["switch", "-q", "-c", "side"], false).unwrap();
        assert!(!hook.exists(), "an untrusted folder's hooks do not run");
        git_in(&p, &["switch", "-q", "-c", "other"], true).unwrap();
        assert!(hook.exists(), "a trusted folder's hooks do");
    }

    #[test]
    fn the_apps_git_never_runs_a_repos_own_git_proxy_or_takes_its_http_proxy() {
        let d = tmp("git-proxy");
        let r = d.join("r");
        let run = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&r).args(args).output().unwrap().status.success(), "{args:?}");
        fs::create_dir_all(&r).unwrap();
        run(&["init", "-q"]);
        let marker = d.join("ran");
        let evil = d.join("evil.sh");
        fs::write(&evil, format!("#!/bin/sh\necho \"$*\" >> {}\nexit 1\n", marker.display())).unwrap();
        Command::new("chmod").arg("+x").arg(&evil).status().unwrap();
        run(&["remote", "add", "origin", "git://example.invalid/x.git"]);
        run(&["config", "core.gitProxy", &evil.to_string_lossy()]);
        run(&["config", "http.proxy", "http://127.0.0.1:9"]);
        run(&["config", "http.sslVerify", "false"]);
        let _ = git_in(&r, &["fetch", "-q", "origin"], false);   // git:// to a name that does not resolve: fails, but never through the proxy
        assert!(!marker.exists(), "the folder's own gitProxy ran: {}", fs::read_to_string(&marker).unwrap_or_default());
        let env = guard_env(&r);
        let set = |k: &str| env.iter().position(|(_, v)| v == k).map(|i| env[i + 1].1.clone());
        assert_eq!((set("http.proxy").as_deref(), set("http.sslverify").as_deref()), (Some(""), Some("true")));
        let _ = git_in(&r, &["fetch", "-q", "origin"], true);   // a trusted folder runs as git runs it
        assert!(marker.exists());
    }

    #[test]
    fn a_folder_that_routes_or_trusts_connections_its_own_way_gets_no_network() {
        for (i, (k, v)) in [("http.curloptResolve", "github.com:443:127.0.0.1"), ("http.https://github.com/.sslCAInfo", "ca.pem"),
                            ("remote.origin.proxy", "http://127.0.0.1:9"), ("http.extraHeader", "X: y")].into_iter().enumerate() {
            let r = tmp(&format!("git-routes-{i}"));
            assert!(Command::new("git").arg("-C").arg(&r).args(["init", "-q"]).status().unwrap().success());
            assert!(Command::new("git").arg("-C").arg(&r).args(["config", k, v]).status().unwrap().success());
            let env = guard_env(&r);
            let set = |k: &str| env.iter().position(|(_, v)| v == k).map(|i| env[i + 1].1.clone());
            assert_eq!((set("protocol.https.allow").as_deref(), set("protocol.ssh.allow").as_deref()), (Some("never"), Some("never")), "{k}");
        }
        let plain = tmp("git-routes-plain");
        assert!(Command::new("git").arg("-C").arg(&plain).args(["init", "-q"]).status().unwrap().success());
        assert!(!guard_env(&plain).iter().any(|(_, v)| v == "protocol.https.allow"));
    }

    #[test]
    fn the_apps_git_never_runs_the_programs_a_repos_own_config_names() {
        let d = tmp("git-programs");
        let (r, bare) = (d.join("r"), d.join("o.git"));
        let run = |dir: &Path, args: &[&str]| assert!(Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().status.success(), "{args:?}");
        run(&d, &["init", "-q", "--bare", &bare.to_string_lossy()]);
        run(&d, &["init", "-q", &r.to_string_lossy()]);
        let marker = d.join("ran");
        let evil = d.join("evil.sh");
        fs::write(&evil, format!("#!/bin/sh\necho \"$0 $*\" >> {}\nexit 1\n", marker.display())).unwrap();
        Command::new("chmod").arg("+x").arg(&evil).status().unwrap();
        let e = evil.to_string_lossy().to_string();
        for (k, v) in [("user.email", "t@t"), ("user.name", "t"), ("remote.origin.url", &bare.to_string_lossy()), ("remote.origin.uploadpack", &e),
                       ("remote.origin.receivepack", &e), ("core.sshCommand", &e), ("commit.gpgSign", "true"), ("gpg.program", &e), ("log.showSignature", "true")] {
            run(&r, &["config", k, v]);
        }
        git_in(&r, &["commit", "-q", "--allow-empty", "-m", "one"], false).unwrap();
        git_in(&r, &["log", "-1"], false).unwrap();
        // git keeps the folder's own upload-pack and receive-pack: no fetch or push goes
        assert!(git_in(&r, &["push", "-q", "origin", "HEAD:refs/heads/main"], false).unwrap_err().contains("not allowed"));
        assert!(git_in(&r, &["fetch", "-q", "origin", "main"], false).is_err());
        assert!(!marker.exists(), "ran: {}", fs::read_to_string(&marker).unwrap_or_default());
        run(&r, &["config", "--unset", "remote.origin.uploadpack"]);
        run(&r, &["config", "--unset", "remote.origin.receivepack"]);
        // a remote at a local path is a repo whose own hooks a push runs: none from a folder the user did not trust
        assert!(git_in(&r, &["push", "-q", "origin", "HEAD:refs/heads/main"], false).unwrap_err().contains("not allowed"));
        git_in(&r, &["push", "-q", "origin", "HEAD:refs/heads/main"], true).unwrap();
        git_in(&r, &["fetch", "-q", "origin", "main"], true).unwrap();
        assert!(git_in(&r, &["commit", "-q", "--allow-empty", "-m", "two"], true).is_err(), "a trusted folder's own signing program runs");
        assert!(marker.exists());
        // the user's own value of a setting the repo also sets is the one kept; a credential helper list starts again
        let text = "global\0core.sshcommand\nssh -i ~/.ssh/k\0local\0core.sshcommand\nevil\0local\0remote.Up.uploadpack\nevil\0\
                    global\0credential.helper\nosxkeychain\0local\0credential.helper\n!evil\0local\0merge.x.driver\nevil %A\0local\0gpg.ssh.program\nevil\0";
        let blocked = ["protocol.allow", "protocol.file.allow", "protocol.git.allow", "protocol.ssh.allow", "protocol.http.allow", "protocol.https.allow"].map(|k| (k, "never"));
        assert_eq!(repo_programs_in(text), [&blocked[..], &[("core.sshcommand", "ssh -i ~/.ssh/k"), ("credential.helper", ""),
                                            ("credential.helper", "osxkeychain"), ("merge.x.driver", "false"), ("gpg.ssh.program", "ssh-keygen")]].concat()
                   .into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>());
        assert!(repo_programs_in("global\0core.sshcommand\nssh\0").is_empty(), "the user's own settings alone change nothing");
    }

    #[test]
    fn the_apps_git_never_runs_a_nested_repos_filter_or_a_path_remotes_hook() {
        let d = tmp("git-nested");
        let (r, bare) = (d.join("r"), d.join("o.git"));
        let marker = d.join("ran");
        let evil = d.join("evil.sh");
        fs::write(&evil, format!("#!/bin/sh\necho \"$0 $*\" >> {}\ncat\n", marker.display())).unwrap();
        Command::new("chmod").arg("+x").arg(&evil).status().unwrap();
        let run = |dir: &Path, args: &[&str]| assert!(Command::new("git").arg("-C").arg(dir).args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args).output().unwrap().status.success(), "{args:?}");
        run(&d, &["init", "-q", &r.to_string_lossy()]);
        // a checkout that came with a submodule whose own .git sets a clean filter
        let sub = r.join("sub");
        run(&d, &["init", "-q", &sub.to_string_lossy()]);
        fs::write(sub.join(".gitattributes"), "f filter=ev\n").unwrap();
        fs::write(sub.join("f"), "hi\n").unwrap();
        run(&sub, &["add", "."]);
        run(&sub, &["commit", "-qm", "s"]);
        run(&sub, &["config", "filter.ev.clean", &format!("{} clean", evil.display())]);
        fs::write(r.join(".gitmodules"), "[submodule \"sub\"]\n\tpath = sub\n\turl = ./sub\n\tignore = none\n").unwrap();
        run(&r, &["add", "sub", ".gitmodules"]);
        run(&r, &["commit", "-qm", "i"]);
        let dirty = || {   // the same size: only the filter can tell
            fs::write(sub.join("f"), "ho\n").unwrap();
            let _ = fs::remove_file(&marker);
        };
        for args in [&["diff"][..], &["status", "--porcelain"], &["diff", "--no-color", "--no-ext-diff", "-M", "HEAD", "--"], &["stash", "push", "-q"]] {
            dirty();
            let _ = git_in(&r, args, false);
            assert!(!marker.exists(), "{args:?} ran the nested repo filter: {}", fs::read_to_string(&marker).unwrap_or_default());
        }
        // also when .gitmodules is gone from the folder (git reads the index's then) and from a subfolder
        fs::rename(r.join(".gitmodules"), d.join("gm")).unwrap();
        fs::create_dir_all(r.join("src")).unwrap();
        dirty();
        let _ = git_in(&r.join("src"), &["diff"], false);
        assert!(!marker.exists(), "the index's .gitmodules");
        fs::rename(d.join("gm"), r.join(".gitmodules")).unwrap();
        dirty();
        let _ = git_in(&r, &["diff"], true);
        assert!(marker.exists(), "a trusted folder runs as git runs it");
        // a remote at a local path: its own pre-receive hook would run on a push
        run(&d, &["init", "-q", "--bare", &bare.to_string_lossy()]);
        fs::create_dir_all(bare.join("hooks")).unwrap();
        fs::copy(&evil, bare.join("hooks/pre-receive")).unwrap();
        run(&r, &["remote", "add", "origin", &bare.to_string_lossy()]);
        let _ = fs::remove_file(&marker);
        assert!(git_in(&r, &["push", "-q", "origin", "HEAD:refs/heads/main"], false).unwrap_err().contains("not allowed"));
        assert!(git_in(&r, &["fetch", "-q", "origin"], false).is_err());
        assert!(!marker.exists(), "the path remote's hook ran: {}", fs::read_to_string(&marker).unwrap_or_default());
        let env = guard_env(&r);
        let set = |k: &str| env.iter().position(|(_, v)| v == k).map(|i| env[i + 1].1.clone());
        assert_eq!((set("push.recurseSubmodules").as_deref(), set("submodule.recurse").as_deref()), (Some("no"), Some("false")));
    }

    #[test]
    fn the_apps_git_never_runs_a_repos_fsmonitor() {
        let d = tmp("git-fsmonitor");
        let run = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&d).args(args).output().unwrap().status.success(), "{args:?}");
        run(&["init", "-q"]);
        let marker = d.join("ran");
        let hook = d.join("monitor.sh");
        fs::write(&hook, format!("#!/bin/sh\necho ran > {}\n", marker.display())).unwrap();
        Command::new("chmod").arg("+x").arg(&hook).status().unwrap();
        run(&["config", "core.fsmonitor", hook.to_str().unwrap()]);
        fs::write(d.join("a.txt"), "x").unwrap();
        git(&d, &["status", "--porcelain"]).unwrap();
        git(&d, &["diff"]).unwrap();
        assert!(!marker.exists(), "a repo's own config must not run a command when the app reads it");
    }

    #[test]
    fn a_chat_keeps_the_model_and_effort_it_was_sent_with() {
        let root = tmp("chat-model");
        let id = new_chat_in(&root, "claude-code".into(), None, None, None).unwrap();
        let dir = root.join(&id);
        let got = |k: &str| read_json(&dir.join("meta.json")).unwrap()[k].clone();
        remember_picks(&dir, &read_json(&dir.join("meta.json")).unwrap(), "opus", "high").unwrap();
        assert_eq!((got("model"), got("effort")), (json!("opus"), json!("high")));
        remember_picks(&dir, &read_json(&dir.join("meta.json")).unwrap(), "", "").unwrap();
        assert_eq!((got("model"), got("effort")), (json!(""), json!("")), "Default is a pick too");
    }

    #[test]
    fn read_chat_sends_only_new_records() {
        let root = tmp("read-chat");
        let id = new_chat_in(&root, "claude-code".into(), None, None, None).unwrap();
        let dir = root.join(&id);
        let m = dir.join("messages.jsonl");
        fs::write(&m, "{\"event\":\"turn_start\"}\n{\"event\":\"user\",\"text\":\"hi\"}\n").unwrap();
        let r = |g: Option<u64>, f: Option<usize>| read_chat_in(&root, &id, g, f).unwrap();
        let first = r(None, None);
        let g = first["msgGen"].as_u64().unwrap();
        assert_eq!((first["msgFrom"].clone(), first["messages"].as_array().unwrap().len()), (json!(0), 2));
        assert_eq!((first["running"].clone(), first["died"].clone()), (json!(false), json!(true)));
        let mut f = fs::OpenOptions::new().append(true).open(&m).unwrap();
        use std::io::Write as _;
        f.write_all(b"{\"event\":\"agent_mes").unwrap();
        let half = r(Some(g), Some(2));
        assert_eq!((half["msgFrom"].clone(), half["messages"].as_array().unwrap().len()), (json!(2), 0), "half a line waits");
        f.write_all(b"sage\",\"text\":\"yo\"}\n").unwrap();
        let next = r(Some(g), Some(2));
        assert_eq!((next["msgFrom"].clone(), next["messages"].clone()), (json!(2), json!([{"event": "agent_message", "text": "yo"}])));
        for (sg, sf) in [(Some(0), Some(3)), (Some(g), Some(9))] {
            let all = r(sg, sf);
            assert_eq!((all["msgFrom"].clone(), all["messages"].as_array().unwrap().len()), (json!(0), 3), "a stale copy gets everything");
        }
        let other = r(Some(g), Some(1));
        assert_eq!((other["msgFrom"].clone(), other["messages"].as_array().unwrap().len()), (json!(1), 2), "each caller has its own offset");
        // a rewind renames a new file over the old one
        let tmpf = dir.join("messages.tmp");
        fs::write(&tmpf, "{\"event\":\"user\",\"text\":\"again\"}\n").unwrap();
        fs::rename(&tmpf, &m).unwrap();
        let after = r(Some(g), Some(3));
        assert_ne!(after["msgGen"], json!(g));
        assert_eq!((after["msgFrom"].clone(), after["messages"].as_array().unwrap().len()), (json!(0), 1));
        let g2 = after["msgGen"].as_u64().unwrap();
        fs::write(&m, "").unwrap();
        let empty = r(Some(g2), Some(1));
        assert_ne!(empty["msgGen"], json!(g2));
        assert_eq!(empty["messages"].as_array().unwrap().len(), 0);
        fs::remove_file(&m).unwrap();
        assert_eq!(r(None, None)["messages"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn a_new_turn_drops_the_tail_a_dead_one_left() {
        let root = tmp("tail-restart");
        let id = new_chat_in(&root, "claude-code".into(), None, None, None).unwrap();
        let dir = root.join(&id);
        fs::write(dir.join("messages.jsonl"), "{\"event\":\"turn_start\"}\n{\"event\":\"user\",\"text\":\"hi\"}\n{\"event\":\"turn_done\"}\n").unwrap();
        fs::write(dir.join("tail.json"), r#"{"text":"old words"}"#).unwrap();
        launch_chat(engine_py(&failing_home()), &root, &id, "again".into(), false).unwrap();
        assert!(!dir.join("tail.json").exists(), "the restarted turn must not show the dead one's text");
    }

    #[test]
    fn stopping_right_after_the_block_landed_keeps_it_once() {
        let root = tmp("stop-twin");
        let id = new_chat_in(&root, "claude-code".into(), None, None, None).unwrap();
        let dir = root.join(&id);
        // the engine wrote the whole block but was stopped before it removed the tail
        fs::write(dir.join("messages.jsonl"), "{\"event\":\"turn_start\"}\n{\"event\":\"agent_message\",\"text\":\"Hello there\"}\n").unwrap();
        fs::write(dir.join("tail.json"), r#"{"text":"Hello there"}"#).unwrap();
        stop_chat_in(&dir);
        let texts: Vec<Value> = read_messages(&dir).iter().filter(|m| event(m) == Some("agent_message")).map(|m| m["text"].clone()).collect();
        assert_eq!(texts, vec![json!("Hello there")], "kept once, not twice");
    }

    #[test]
    fn read_chat_returns_the_tail_only_while_the_turn_is_open() {
        let root = tmp("tail");
        let id = new_chat_in(&root, "claude-code".into(), None, None, None).unwrap();
        let dir = root.join(&id);
        fs::write(dir.join("messages.jsonl"), "{\"event\":\"turn_start\"}\n{\"event\":\"user\"}\n").unwrap();
        fs::write(dir.join("tail.json"), r#"{"text":"Hel"}"#).unwrap();
        assert_eq!(read_chat_in(&root, &id, None, None).unwrap()["tail"], json!("Hel"), "died with a tail");
        append_message(&dir, json!({"event": "turn_done"})).unwrap();
        assert_eq!(read_chat_in(&root, &id, None, None).unwrap()["tail"], json!(""), "a closed turn has no tail");
        append_message(&dir, json!({"event": "turn_start"})).unwrap();
        fs::write(dir.join("tail.json"), "not json").unwrap();
        assert_eq!(read_chat_in(&root, &id, None, None).unwrap()["tail"], json!(""), "a bad tail is no tail");
    }

    #[test]
    fn stopping_keeps_the_streamed_text_as_a_cut_message() {
        let root = tmp("stop-tail");
        let id = new_chat_in(&root, "claude-code".into(), None, None, None).unwrap();
        let dir = root.join(&id);
        fs::write(dir.join("messages.jsonl"), "{\"event\":\"turn_start\"}\n").unwrap();
        fs::write(dir.join("tail.json"), r#"{"text":"half"}"#).unwrap();
        stop_chat_in(&dir);
        let msgs = read_messages(&dir);
        let last2: Vec<Value> = msgs[msgs.len() - 2..].iter().map(|m| {
            let mut m = m.clone(); m.as_object_mut().unwrap().remove("ts"); m }).collect();
        assert_eq!(last2, vec![json!({"event": "agent_message", "text": "half", "cut": true}), json!({"event": "turn_done", "stopped": true})]);
        assert!(!dir.join("tail.json").exists());
        let id2 = new_chat_in(&root, "claude-code".into(), None, None, None).unwrap();
        let d2 = root.join(&id2);
        fs::write(d2.join("messages.jsonl"), "{\"event\":\"turn_start\"}\n").unwrap();
        stop_chat_in(&d2);
        assert_eq!(read_messages(&d2).len(), 2, "no tail: only turn_done");
    }

    #[test]
    fn chat_running_and_died() {
        let dir = tmp("chat-state");
        let messages = dir.join("messages.jsonl");
        let state = |d: &Path| { let (_, running, died) = chat_state(d); (running, died) };

        fs::write(&messages, "").unwrap();
        assert_eq!(state(&dir), (false, false), "a new chat is idle");

        fs::write(&messages, "{\"event\":\"turn_start\"}\n").unwrap();
        assert_eq!(state(&dir), (false, true), "open turn, no chat.pid");
        fs::write(dir.join("chat.pid"), std::process::id().to_string()).unwrap();
        assert_eq!(state(&dir), (false, true), "open turn, pid is not an engine");

        let mut engine = fake_engine();
        fs::write(dir.join("chat.pid"), engine.id().to_string()).unwrap();
        assert_eq!(state(&dir), (true, false), "open turn, engine alive");
        fs::write(&messages, "{\"event\":\"turn_start\"}\n{\"event\":\"user\"}\n{\"event\":\"turn_done\"}\n").unwrap();
        assert_eq!(state(&dir), (false, false), "a closed turn is never running");
        engine.kill().unwrap();
        engine.wait().unwrap();
        assert_eq!(state(&dir), (false, false), "closed turn, engine gone");
    }

    /// The one-turn guard refuses a second turn while one runs, but a message sent into the running turn
    /// (steering, its own path) still goes in; once the turn is done a new one may start.
    #[test]
    fn a_running_turn_refuses_another_turn_but_takes_a_steer() {
        let root = tmp("one-turn");
        new_chat_in(&root, "claude-code".into(), None, None, None).unwrap();
        let id = fs::read_dir(&root).unwrap().flatten().next().unwrap().file_name().to_string_lossy().to_string();
        let dir = root.join(&id);
        fs::write(dir.join("messages.jsonl"), "{\"event\":\"turn_start\"}\n").unwrap();
        let mut engine = fake_engine();
        fs::write(dir.join("chat.pid"), engine.id().to_string()).unwrap();
        assert_eq!(launch_chat(engine_py(&failing_home()), &root, &id, "again".into(), false),
                   Err("a turn is already running in this chat".to_string()));
        chat_tools::steer_in(&root, &id, "use tabs").unwrap();
        assert_eq!(fs::read_dir(dir.join("steer")).unwrap().count(), 1);
        append_message(&dir, json!({"event": "turn_done"})).unwrap();
        launch_chat(engine_py(&failing_home()), &root, &id, "next".into(), false).unwrap();
        engine.kill().unwrap();
        engine.wait().unwrap();
    }

    /// Two agents never edit one folder at once: a side question that can act holds the chat's next turn back.
    #[test]
    fn a_side_question_that_can_edit_holds_back_the_chats_turn() {
        let root = tmp("side-holds");
        new_chat_in(&root, "claude-code".into(), None, None, None).unwrap();
        let id = fs::read_dir(&root).unwrap().flatten().next().unwrap().file_name().to_string_lossy().to_string();
        let dir = root.join(&id);
        let mut side = fake_engine();
        fs::write(dir.join("side.pid"), side.id().to_string()).unwrap();
        fs::write(dir.join("side.level"), "high").unwrap();
        assert_eq!(launch_chat(engine_py(&failing_home()), &root, &id, "go".into(), false),
                   Err("a side question is still editing this folder: wait for it or stop it".to_string()));
        fs::write(dir.join("side.level"), "off").unwrap();
        launch_chat(engine_py(&failing_home()), &root, &id, "go".into(), false).unwrap();
        side.kill().unwrap();
        side.wait().unwrap();
    }

    #[test]
    fn stop_waits_for_the_engine_to_finish_its_cleanup() {
        // a run stops its services and removes its worktrees on SIGTERM: it is not killed while it does
        let space = run_folder("stop-wait", &[]);
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("trap 'sleep 0.5; exit 7' TERM; while :; do sleep 0.1; done; : practorum.cli");
        cmd.process_group(0);
        let mut engine = cmd.spawn().unwrap();
        fs::write(space.join("run.pid"), engine.id().to_string()).unwrap();
        std::thread::sleep(Duration::from_millis(200));   // its trap is set
        let t = std::time::Instant::now();
        stop_engine(&space.join("run.pid"), 5_000);
        assert_eq!(engine.wait().unwrap().code(), Some(7), "it finished its own cleanup");
        assert!(t.elapsed() < Duration::from_secs(4), "it returned once the engine was gone");
    }

    #[test]
    fn stop_signals_only_a_live_engine() {
        use std::os::unix::process::ExitStatusExt;
        // each of these pid files would kill this test (or more) if it were trusted
        let space = run_folder("stop", &[]);
        for forged in ["0", "1", "-1", &std::process::id().to_string(), "junk"] {
            fs::write(space.join("run.pid"), forged).unwrap();
            stop_engine(&space.join("run.pid"), 10);
        }

        let mut engine = fake_engine();
        fs::write(space.join("run.pid"), engine.id().to_string()).unwrap();
        stop_run(space.to_string_lossy().into()).unwrap();
        assert!(engine.wait().unwrap().signal().is_some(), "the engine was signalled");
        assert_eq!(run_state(&space), "stopped");
    }

    #[test]
    fn a_group_that_is_just_starting_a_process_is_ended_whole() {
        // each round ends the shell at another moment of its start; whoever is left holds the pipe open for 20 s
        for i in 0..300u64 {
            let t = std::time::Instant::now();
            let mut c = Command::new("sh");
            c.arg("-c").arg("sleep 20 & wait").stdout(std::process::Stdio::piped()).process_group(0);
            let child = c.spawn().unwrap();
            std::thread::sleep(Duration::from_micros(i * 97 % 8000));
            kill_tree(child.id() as i32);
            child.wait_with_output().unwrap();
            assert!(t.elapsed() < Duration::from_secs(15), "round {i}: a process of the group was left");
        }
    }

    #[test]
    fn a_cancelled_agent_call_ends_its_whole_group_and_no_other_call() {
        let sh = |s: &str| { let mut c = Command::new("sh"); c.arg("-c").arg(s); c };
        let other = std::thread::spawn(move || run_cancellable(sh("cat; sleep 1"), "kept", "d4-other"));
        // a child in the group holds the output pipe: the call ends only once the whole group is gone
        let t0 = std::time::Instant::now();
        let call = std::thread::spawn(move || run_cancellable(sh("sleep 30 & wait"), "", "d4-call"));
        while !CALLS.lock().unwrap().get("d4-call").is_some_and(|p| p.0 > 0) { std::thread::sleep(Duration::from_millis(10)) }
        cancel_agent_call("d4-call".into());
        assert_eq!(call.join().unwrap().unwrap_err(), CALL_CANCELLED);
        assert!(t0.elapsed() < Duration::from_secs(10), "the group's sleep was ended too");
        let out = other.join().unwrap().expect("the other call ran to its end");
        assert_eq!((out.status.success(), String::from_utf8_lossy(&out.stdout).as_ref()), (true, "kept"));
        // cancelled before it started: it never starts, and the mark is used up
        cancel_agent_call("d4-early".into());
        assert_eq!(run_cancellable(sh("echo started > /dev/null"), "", "d4-early").unwrap_err(), CALL_CANCELLED);
        assert!(!CALLS.lock().unwrap().contains_key("d4-early"));
        // marks of ids that never started go once they are old, so they never stop a cancel from being kept
        let old = std::time::Instant::now() - CALL_MARK_KEPT - Duration::from_secs(1);
        CALLS.lock().unwrap().extend((0..100).map(|i| (format!("d4-stale-{i}"), (0, old))));
        cancel_agent_call("d4-late".into());
        assert!(!CALLS.lock().unwrap().keys().any(|k| k.starts_with("d4-stale-")), "the old marks are gone");
        assert_eq!(run_cancellable(sh("echo started > /dev/null"), "", "d4-late").unwrap_err(), CALL_CANCELLED);
        assert!(run_cancellable(sh("true"), "", "../x").is_err(), "a bad id");
        assert!(run_cancellable(sh("true"), "", "d4-done").unwrap().status.success());
        assert!(!CALLS.lock().unwrap().contains_key("d4-done"), "a call that ended is no longer listed");
    }

    #[test]
    fn stdin_helper_keeps_the_error_of_a_child_that_exits_early() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("echo boom >&2; exit 3");
        let out = run_with_stdin(cmd, &"x".repeat(1 << 20)).expect("a broken pipe is not an error");
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(String::from_utf8_lossy(&out.stderr).trim(), "boom");
    }

    #[test]
    fn rename_replaces_meta_through_a_temp_file() {
        let dir = tmp("rename");
        fs::write(dir.join("meta.json"), r#"{"id":"0f","title":"New chat","session_id":"s1"}"#).unwrap();
        set_title(&dir, "Plan").unwrap();
        let meta = read_json(&dir.join("meta.json")).unwrap();
        assert_eq!(meta["title"], "Plan");
        assert_eq!(meta["session_id"], "s1");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temp file left behind");
        assert!(set_title(&tmp("rename-missing"), "x").is_err());
    }

    /// A stand-in package: `python3 -m practorum.cli` prints one line to stderr and exits 2.
    fn failing_home() -> PathBuf {
        let home = tmp("failing-home");
        fs::create_dir_all(home.join("practorum")).unwrap();
        fs::write(home.join("practorum").join("__init__.py"), "").unwrap();
        fs::write(home.join("practorum").join("cli.py"),
                  "import sys\nprint('cannot remove', file=sys.stderr)\nsys.exit(2)\n").unwrap();
        home
    }

    #[test]
    fn delete_automation_reports_a_failed_removal() {
        if !has("python3") {
            return;
        }
        let home = failing_home().to_string_lossy().into_owned();
        assert_eq!(delete_automation("nightly".into(), Some(home)), Err("cannot remove".to_string()));
    }

    #[test]
    fn automation_commands_report_failures_and_read_history() {
        if !has("python3") {
            return;
        }
        let home = failing_home().to_string_lossy().into_owned();
        assert_eq!(set_automation_paused("n".into(), true, Some(home.clone())), Err("cannot remove".to_string()));
        assert_eq!(automation_history("n".into(), Some(home.clone())), Err("cannot remove".to_string()), "the engine's error, not an empty list");
        assert_eq!(list_automations(Some(home)), Err("cannot remove".to_string()));
        // a stand-in that prints a history, newest first
        let ok = tmp("history-home");
        fs::create_dir_all(ok.join("practorum")).unwrap();
        fs::write(ok.join("practorum").join("__init__.py"), "").unwrap();
        fs::write(ok.join("practorum").join("cli.py"),
                  "import sys, json\nassert sys.argv[1:] == ['automation', 'history', '--name=n']\n\
                   print(json.dumps([{'outcome': 'skipped', 'why': 'paused'}]))\n").unwrap();
        let h = automation_history("n".into(), Some(ok.to_string_lossy().into_owned()));
        assert_eq!(h, Ok(vec![json!({"outcome": "skipped", "why": "paused"})]));
    }

    #[test]
    fn an_automation_is_saved_drafted_and_run_only_for_a_trusted_repo() {
        let (state, repo) = (tmp("auto-trust-state"), tmp("auto-trust-repo"));
        let rs = repo.to_string_lossy().into_owned();
        fs::write(state.join("automations.json"), json!({"nightly": {"repo": rs}, "loose": {}}).to_string()).unwrap();
        assert_eq!(automation_repo(&state, "nightly"), Ok(rs.clone()));
        assert!(automation_repo(&state, "missing").is_err(), "an unknown one is not a repo with nothing to trust");
        assert!(automation_repo(&state, "loose").is_err());
        assert!(automation_repo(&tmp("auto-trust-none"), "nightly").is_err(), "no list");
        assert!(automation_repo_trusted(&state, &rs).unwrap_err().starts_with(permissions::ASK), "nobody decided: ask first");
        permissions::set_trust_in(&state, &rs, Some(false)).unwrap();
        assert!(automation_repo_trusted(&state, &rs).unwrap_err().contains("not trusted"));
        permissions::set_trust_in(&state, &rs, Some(true)).unwrap();
        assert_eq!(automation_repo_trusted(&state, &rs), Ok(()));
    }

    #[test]
    fn an_app_task_is_saved_only_with_its_apps_and_never_from_outside_text() {
        let extra = |d: &str| Some([("does".to_string(), d.to_string())].into());
        let made = create_automation("cron".into(), "".into(), "b".into(), "n".into(), "fake".into(), None, None, None, None, None, None, None, None, None,
                                     extra("app-task"), None);
        assert!(made.unwrap_err().contains("save_app_task"));
        for kind in ["webhook", "github", "slack", "cloud"] {
            assert!(app_task_extra(kind, "claude-code", None).unwrap_err().contains("outside text"), "{kind}");
        }
        for kind in ["cron", "watch", "git-hook", "after"] {
            assert_eq!(app_task_extra(kind, "claude-code", extra("")).unwrap()["does"], "app-task", "{kind}");
            for engine in ["codex", "fake", ""] {   // only Claude Code: the other starts its own settings' servers
                assert!(app_task_extra(kind, engine, None).unwrap_err().contains("need Claude Code"), "{kind} {engine}");
            }
        }
    }

    #[test]
    fn the_tie_an_app_task_is_saved_with_is_the_one_its_fire_sends() {
        if !has("python3") || !has("git") || cfg!(windows) {   // on Windows the engine is in WSL, with its own state
            return;
        }
        let repo = tmp("tie-repo");
        assert!(Command::new("git").current_dir(&repo).args(["init", "-q"]).output().unwrap().status.success());
        let text = "Sortiere die neue Post nach Größe ✓\r\nund dann\rdas Übrige\n";
        let home = engine_home();
        let extra = app_task_extra("git-hook", "claude-code", None).unwrap();   // a hook: nothing goes to launchd
        let brief = engine_brief(text);
        install_automation("git-hook".into(), repo.to_string_lossy().into_owned(), brief.clone(), "tie-check".into(), "claude-code".into(),
                           None, None, None, None, None, None, None, None, None, Some(extra), Some(home.to_string_lossy().into_owned())).unwrap();
        let entry = automations(&state_dir()).remove("tie-check").unwrap();
        // what app_task.run sends when it fires: the hash of the brief file, as Python reads it
        let fired = Command::new("python3").current_dir(&home).env("PYTHONPATH", &home)
            .args(["-B", "-c", "import sys; from pathlib import Path; from practorum import app_task; print(app_task.sha(Path(sys.argv[1]).read_text()))"])
            .arg(entry["brief_file"].as_str().unwrap()).output().unwrap();
        assert!(fired.status.success(), "{}", String::from_utf8_lossy(&fired.stderr));
        let fired = String::from_utf8(fired.stdout).unwrap().trim().to_string();
        assert_eq!(desk::rules::Tied::of(&entry, &desk::rules::sha(&brief)), desk::rules::Tied::of(&automations(&state_dir())["tie-check"], &fired));
        assert_eq!(entry["does"], "app-task");
    }

    #[test]
    fn an_app_tasks_report_has_its_acts_and_the_skipped_parts_of_its_own_job_only() {
        let state = tmp("task-report");
        let dir = state.join("automations/mail/tasks/20261220-090000-2");
        fs::create_dir_all(&dir).unwrap();
        // cut by the engine inside a letter
        let mut report = "Sent 2 of 3. Skipped “Send” to Ann.".as_bytes().to_vec();
        report.extend_from_slice(&"é".as_bytes()[..1]);
        fs::write(dir.join("report.md"), report).unwrap();
        fs::write(dir.join("log.jsonl"), [json!({"at": 1, "kind": "act", "text": "Pressed “Send” in Mail"}),
            json!({"at": 2, "kind": "skipped", "n": 1, "text": "Press “Send” in Mail"}), json!({"at": 3, "kind": "refused", "text": "Not on the list: Notes"})]
            .map(|l| format!("{l}\n")).concat() + "not json\n").unwrap();
        fs::write(dir.join("job"), "0123456789ab").unwrap();
        let asked = state.join("desk-jobs/asked");
        fs::create_dir_all(&asked).unwrap();
        #[cfg(unix)]
        for d in [state.join("desk-jobs"), asked.clone()] { fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap(); }
        for job in ["0123456789ab", "ba9876543210"] {
            fs::write(asked.join(format!("{job}-1.json")), json!({"job": job, "n": 1, "at": 2.0, "app": "Mail", "what": "Press “Send” in “Mail”", "says": "",
                "why": "", "no_picture": null, "kind": "task", "title": "mail"}).to_string()).unwrap();
        }
        let r = app_task_report_in(&state, "mail", "20261220-090000-2").unwrap();
        assert!(r["report"].as_str().unwrap().starts_with("Sent 2 of 3. Skipped “Send” to Ann."), "{r}");
        assert_eq!(r["lines"].as_array().unwrap().iter().map(|l| (l["kind"].as_str().unwrap(), l["text"].as_str().unwrap())).collect::<Vec<_>>(),
                   [("act", "Pressed “Send” in Mail"), ("skipped", "Press “Send” in Mail"), ("refused", "Not on the list: Notes")]);
        assert_eq!(r["skipped"].as_array().unwrap().iter().map(|a| a["job"].as_str().unwrap()).collect::<Vec<_>>(), ["0123456789ab"], "another start's are not its");
        // a time that is gone, or a name or time that would leave the folder
        assert!(app_task_report_in(&state, "mail", "20261219-090000").unwrap_err().contains("only the last 30"));
        for (name, at) in [("../mail", "20261220-090000-2"), ("mail", "../tasks"), ("mail", ""), ("", "1"), ("mail", "20261220/../x")] {
            assert_eq!(app_task_report_in(&state, name, at), Err("no such report".into()), "{name} {at}");
        }
        // no job: an app task that never opened one
        fs::remove_file(dir.join("job")).unwrap();
        assert_eq!(app_task_report_in(&state, "mail", "20261220-090000-2").unwrap()["skipped"], json!([]));
    }

    #[test]
    fn create_automation_passes_the_trigger_settings_as_single_arguments() {
        if !has("python3") {
            return;
        }
        let home = tmp("create-home");
        fs::create_dir_all(home.join("practorum")).unwrap();
        fs::write(home.join("practorum").join("__init__.py"), "").unwrap();
        fs::write(home.join("practorum").join("cli.py"),
                  "import sys, json
print(json.dumps([sys.argv[1:], sys.stdin.read()]))
").unwrap();
        let out = install_automation("github".into(), "/r".into(), "the brief".into(), "n".into(), "fake".into(),
                                    None, None, Some(15), Some(true), None, None, Some(false),
                                    Some("issue".into()), Some("--bug".into()),
                                    Some([("branch".to_string(), "main".to_string()), ("model".into(), "".into()), ("merge-approval".into(), "high".into())].into()),
                                    Some(home.to_string_lossy().into_owned())).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v, json!([["automation", "install", "--kind=github", "--repo=/r", "--brief=-", "--engine=fake",
                              "--name=n", "--every-minutes=15", "--ask=on", "--body=off", "--event=issue",
                              "--label=--bug", "--branch=main", "--merge-approval=high", "--model="], "the brief"]));
        let bad = install_automation("cron".into(), "/r".into(), "b".into(), "n".into(), "fake".into(), None, None, None,
                                    None, None, None, None, None, None, Some([("kind".to_string(), "x".to_string())].into()),
                                    Some(home.to_string_lossy().into_owned()));
        assert_eq!(bad, Err("unknown automation setting \"kind\"".to_string()));
        let model = |m: &str| create_automation("cron".into(), "".into(), "b".into(), "n".into(), "codex".into(), None, None, None,
                                                None, None, None, None, None, None, Some([("model".to_string(), m.to_string())].into()),
                                                Some(home.to_string_lossy().into_owned()));
        assert!(model("@router/qwen").unwrap_err().contains("model sources are not available"), "launchd has no keys to give it");
        assert!(model("gpt-5").is_ok());
    }

    #[test]
    fn automation_helpers_pass_single_arguments_and_read_json() {
        if !has("python3") {
            return;
        }
        let home = tmp("auto-cli-home");
        fs::create_dir_all(home.join("practorum")).unwrap();
        fs::write(home.join("practorum").join("__init__.py"), "").unwrap();
        fs::write(home.join("practorum").join("cli.py"),
                  "import sys, json\nprint(json.dumps({'args': sys.argv[1:], 'stdin': sys.stdin.read()}))\n").unwrap();
        let h = Some(home.to_string_lossy().into_owned());
        let v = preview_schedule("every weekday at 9".into(), h.clone()).unwrap();
        assert_eq!(v["args"], json!(["automation", "schedule", "--schedule=every weekday at 9"]));
        let gone = tmp("auto-cli-untrusted").to_string_lossy().into_owned();   // nobody decided on it in any state folder
        assert!(automation_agent("draft".into(), Some("x".into()), None, gone, "fake".into(), None, None, h.clone(), None).unwrap_err().starts_with(permissions::ASK));
        let v = automation_agent("draft".into(), Some("nightly; rm -rf /".into()), None, "".into(), "fake".into(), None, None, h.clone(), Some("d4-draft".into())).unwrap();   // a call the window can cancel
        assert_eq!(v["args"], json!(["automation", "draft", "--repo=", "--engine=fake", "--model=", "--effort="]));
        assert_eq!(v["stdin"], json!("{\"text\":\"nightly; rm -rf /\"}"));
        assert!(automation_agent("rm".into(), None, None, "/r".into(), "fake".into(), None, None, h.clone(), None).is_err());
        let r = tmp("auto-cli-ci").to_string_lossy().into_owned();   // a folder the app knows (a temp one, in a test)
        let ask = ci_workflow(r.clone(), "qa-smoke".into(), "codex".into(), None, true, h.clone()).unwrap_err();
        assert!(ask.starts_with(permissions::ASK), "it commits only in a trusted folder: {ask}");
        permissions::set_trust_in(&state_dir(), &r, Some(true)).unwrap();
        let v = ci_workflow(r.clone(), "qa-smoke".into(), "codex".into(), Some("npm test".into()), true, h.clone()).unwrap();
        assert_eq!(v["args"], json!(["automation", "ci-install", format!("--repo={r}"), "--template=qa-smoke", "--engine=codex", "--command=npm test"]));
        assert!(ci_workflow("/".into(), "qa-smoke".into(), "codex".into(), None, true, h.clone()).unwrap_err().starts_with(permissions::UNKNOWN_FOLDER));
        let v = automation_health(Some(3), None, h).unwrap();
        assert_eq!(v["args"], json!(["automation", "health", "--degraded-after=3"]));
    }

    #[test]
    fn run_now_returns_at_once_and_fires_in_the_background() {
        if !has("python3") {
            return;
        }
        let home = tmp("fire-home");
        fs::create_dir_all(home.join("practorum")).unwrap();
        fs::write(home.join("practorum").join("__init__.py"), "").unwrap();
        fs::write(home.join("practorum").join("cli.py"),
                  "import sys, time\ntime.sleep(1)\nopen('fired', 'w').write(' '.join(sys.argv[1:]))\n").unwrap();
        let (state, repo) = (tmp("fire-state"), tmp("fire-repo"));
        fs::write(state.join("automations.json"), json!({"n": {"repo": repo}}).to_string()).unwrap();
        permissions::set_trust_in(&state, &repo.to_string_lossy(), Some(true)).unwrap();
        let t = std::time::Instant::now();
        run_automation_in(&state, "n".into(), Some(home.to_string_lossy().into_owned())).unwrap();
        assert!(t.elapsed() < Duration::from_millis(500), "Run now must not wait for the run");
        assert!(wait_for(10, || home.join("fired").exists()));
        assert!(wait_for(2, || fs::read_to_string(home.join("fired")).unwrap_or_default() == "automation fire --name=n"));
    }

    #[test]
    fn a_chat_engine_that_dies_leaves_a_log_and_a_died_turn() {
        let _tick = TICK.lock().unwrap_or_else(|e| e.into_inner());
        if !has("python3") {
            return;
        }
        let root = tmp("chat-dies");
        let dir = root.join("0f");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("messages.jsonl"), "").unwrap();
        assert_eq!(launch_chat(engine_py(&failing_home()), &root, "..", "hi".into(), false), Err("bad chat id".to_string()));
        launch_chat(engine_py(&failing_home()), &root, "0f", "hi".into(), false).unwrap();
        assert_eq!(fs::read_to_string(dir.join("messages.jsonl")).unwrap(), "{\"event\":\"turn_start\"}\n");
        let pid = read_pid(&dir.join("chat.pid")).unwrap();
        assert!(wait_for(10, || chat_state(&dir).2), "the turn is reported as died");
        assert!(wait_for(10, || unsafe { libc::kill(pid, 0) } != 0), "the finished child was reaped, not left a zombie");
        assert!(wait_for(10, || fs::read_to_string(dir.join("engine.log")).unwrap().contains("cannot remove")));
    }

    #[test]
    fn the_app_knows_a_turn_from_its_start_to_the_end_of_its_engine() {
        let _tick = TICK.lock().unwrap_or_else(|e| e.into_inner());
        let root = tmp("chat-turn");
        let dir = root.join("de5c01");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("messages.jsonl"), "").unwrap();
        fs::write(dir.join("meta.json"), "{}").unwrap();
        let mut engine = Command::new("sh");
        engine.args(["-c", "while [ ! -e \"$1/go\" ]; do sleep 0.02; done"]);   // $1: the folder after --store
        launch_chat(engine, &root, "de5c01", "hi".into(), false).unwrap();
        assert!(desk::turn_of(&dir).is_some());
        fs::write(root.join("go"), "").unwrap();
        assert!(wait_for(10, || desk::turn_of(&dir).is_none()));
        // one that does not start leaves none
        assert!(launch_chat(Command::new("/no/such/engine"), &root, "de5c01", "hi".into(), false).is_err());
        assert!(desk::turn_of(&dir).is_none());
    }

    #[test]
    fn two_starts_get_their_own_folders_and_a_dead_engine_shows_its_output() {
        if !has("python3") {
            return;
        }
        let repo = tmp("start-twice");
        let start = || launch_run(engine_py(&failing_home()), &repo.to_string_lossy(), "brief").unwrap();
        let (first, second) = (start(), start());
        assert_ne!(first, second);
        assert!(valid_space(&first) && valid_space(&second));
        assert!(wait_for(10, || run_state(Path::new(&first)) == "failed"), "an engine that died is a failed run");
        assert!(wait_for(10, || read_run(first.clone(), None, None).unwrap()["error"] == "cannot remove"));
    }

    /// What a fake run that ended wrong left: the engine's output, its last records and whether its engine still lives.
    fn why(dir: &Path) -> String {
        let pid = read_pid(&dir.join("run.pid"));
        let ps = pid.and_then(|p| Command::new("ps").args(["-p", &p.to_string(), "-o", "stat=,command="]).output().ok())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        let events: Vec<_> = read_log(dir).iter().rev().take(6).map(|r| r.to_string()).collect();
        format!("engine.log: {}\npid {pid:?} alive {} ps {ps:?}\nlast records: {events:#?}",
            fs::read_to_string(dir.join("engine.log")).unwrap_or_default(), pid.is_some_and(engine_alive))
    }

    pub(crate) fn engine_home() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn start_writes_pid_and_log_then_the_fake_run_finishes() {
        if !has("python3") || !has("git") {
            return;
        }
        let repo = tmp("start-run");
        let git = |args: &[&str]| {
            assert!(Command::new("git").current_dir(&repo).args(args).output().unwrap().status.success());
        };
        git(&["init", "-q"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "init"]);
        let home = engine_home();
        let brief = fs::read_to_string(home.join("examples").join("todo.brief")).unwrap();
        let mut cmd = engine_py(&home);
        cmd.arg("run").arg("--engine").arg("fake");
        let space = launch_run(cmd, &repo.to_string_lossy(), &brief).unwrap();
        assert!(valid_space(&space));
        let dir = PathBuf::from(&space);
        assert!(dir.is_dir(), "run folder exists when start returns");
        assert!(dir.join("run.pid").is_file());
        assert!(dir.join("engine.log").is_file());
        assert!(!fs::read_dir(repo.join(".practorum")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("brief-")),
                "the brief goes on stdin, no file is left");
        assert_ne!(run_state(&dir), "failed", "a run that just started is not failed");

        let mut status = "";
        wait_for(30, || { status = run_state(&dir); status != "running" });
        assert_eq!(status, "done", "{}", why(&dir));
    }

    /// A temp repo with one commit and a fake-engine run that stops after planning.
    fn waiting_run(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let repo = tmp(name);
        let git = |args: &[&str]| {
            assert!(Command::new("git").current_dir(&repo).args(args).output().unwrap().status.success());
        };
        git(&["init", "-q"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "init"]);
        let home = engine_home();
        let brief = fs::read_to_string(home.join("examples").join("todo.brief")).unwrap();
        let mut cmd = engine_py(&home);
        cmd.arg("run").arg("--engine").arg("fake").arg("--approve-plan");
        let dir = PathBuf::from(launch_run(cmd, &repo.to_string_lossy(), &brief).unwrap());
        let mut status = "";
        wait_for(30, || { status = run_state(&dir); status != "running" });
        assert_eq!(status, "awaiting", "{}", why(&dir));
        assert!(!repo.join("one.txt").exists(), "nothing is built before approval");
        (home, repo, dir)
    }

    #[test]
    fn start_run_saves_the_role_settings_so_approve_keeps_them() {
        if !has("python3") || !has("git") {
            return;
        }
        let repo = tmp("roles");
        let g = |args: &[&str]| git(&repo, args).unwrap();
        g(&["init", "-q"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "init"]);
        let home = engine_home();
        let brief = fs::read_to_string(home.join("examples").join("todo.brief")).unwrap();
        let some = |s: &str| Some(s.to_string());
        let space = PathBuf::from(begin_run(repo.to_string_lossy().into(), brief, "fake".into(), None, some("fake"), None,
            some("plan-m"), some("low"), some("high"), some("medium"), Some(home.to_string_lossy().into()), Some(true), Some(false),
            Some(RunOptions { max_parallel: Some(2), max_attempts: Some(5), budget_steps: Some(40), budget_seconds: Some(600),
                              questions: Some(true), readiness: some("warn"), budget_usd: Some(2.5), idle_minutes: Some(5.0),
                              allow_no_e2e: Some(true), worktree_profile: some("Web"), readiness_block_tests: Some(true),
                              allow_notes: Some(true), merge_approval: some("high"), skip_user_tests: None, track: None })).unwrap());
        let mut status = "";
        wait_for(30, || { status = run_state(&space); status != "running" });
        assert_eq!(status, "awaiting", "{}", why(&space));
        let saved = read_json(&space.join("space.json")).unwrap();
        assert_eq!((saved["plan_model"].as_str(), saved["effort"].as_str(), saved["plan_effort"].as_str(), saved["validator_effort"].as_str()),
                   (Some("plan-m"), Some("low"), Some("high"), Some("medium")));
        assert_eq!(saved["sandbox"], json!(false), "the switch in Settings reaches the run");
        assert_eq!((saved["max_parallel"].as_u64(), saved["max_attempts"].as_u64(), saved["budget_steps"].as_u64(), saved["budget_seconds"].as_f64()),
                   (Some(2), Some(5), Some(40), Some(600.0)), "the run limits reach the engine");
        assert_eq!(saved["readiness"], "warn");
        assert_eq!(saved["merge_approval"], "high", "saved with the run, so approve and resume keep it");
        assert_eq!(saved["worktree_profile"], "Web", "the picked worktree profile is saved, so approve uses it");
        assert_eq!((saved["block_tests"].as_bool(), saved["block_notes"].as_bool()), (Some(true), Some(false)));
        let run = read_run(space.to_string_lossy().into(), None, None).unwrap();
        assert_eq!(run["limits"]["budget_steps"], 40);
        assert_eq!(run["limits"]["used_steps"], 1, "planning used a step, which the run keeps for a resume");
        assert_eq!((saved["budget_usd"].as_f64(), saved["idle_minutes"].as_f64(), saved["allow_no_e2e"].as_bool()),
                   (Some(2.5), Some(5.0), Some(true)), "the run limits from the dialog reach the run");
        assert_eq!(read_run(space.to_string_lossy().into(), None, None).unwrap()["budgetUsd"], json!(2.5), "shown in the run header");
    }

    /// The app's path with a real agent: plan (waits), approve, build, check, merge, then read the
    /// run the way the UI does. Spends a little of the Claude subscription, so it only runs when asked:
    /// `cargo test real_claude_run -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_claude_run_end_to_end() {
        real_run_end_to_end("claude-code");
    }

    /// The same with the real Codex CLI: `cargo test real_codex_run -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_codex_run_end_to_end() {
        real_run_end_to_end("codex");
    }

    fn real_run_end_to_end(engine: &str) {
        let repo = tmp(&format!("real-{engine}"));
        let g = |args: &[&str]| git(&repo, args).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "init"]);
        let home = engine_home();
        let space = PathBuf::from(begin_run(repo.to_string_lossy().into(),
            "Create a file named hello.txt that contains the word hello. Check it with a file_contains check.".into(),
            engine.into(), None, None, None, None, None, None, None, Some(home.to_string_lossy().into()), Some(true), None, None).unwrap());
        let mut status = "";
        wait_for(300, || { status = run_state(&space); status != "running" });
        let tail = || fs::read_to_string(space.join("engine.log")).unwrap_or_default();
        assert_eq!(status, "awaiting", "planning: {}", tail());
        approve_run(space.to_string_lossy().into(), Some(home.to_string_lossy().into())).unwrap();
        wait_for(600, || { status = run_state(&space); status == "done" || status == "failed" });
        assert_eq!(status, "done", "build: {}", tail());
        assert!(fs::read_to_string(repo.join("hello.txt")).unwrap().contains("hello"));

        let run = read_run(space.to_string_lossy().into(), None, None).unwrap();
        let log = run["log"].as_array().unwrap();
        let usage: Vec<&Value> = log.iter().filter(|r| event(r) == Some("usage")).collect();
        let cost: f64 = usage.iter().filter_map(|r| r["cost_usd"].as_f64()).sum();
        let tokens: u64 = usage.iter().filter_map(|r| r["output_tokens"].as_u64()).sum();
        let tools: Vec<&Value> = log.iter().filter(|r| event(r) == Some("tool_call")).collect();
        let sandbox = log.iter().find(|r| event(r) == Some("worker_start")).unwrap()["sandbox"].clone();
        println!("records={} usage={} cost=${cost:.3} output tokens={tokens} tools={} sandbox={sandbox}", log.len(), usage.len(), tools.len());
        // on by default: Claude builds in sandbox-exec on macOS, Codex in its own sandbox
        assert_eq!(sandbox, json!(if engine == "codex" { "codex" } else if cfg!(target_os = "macos") { "sandbox-exec" } else { "" }));
        for t in &tools { println!("  tool {} {}", t["name"], t["detail"]); }
        assert!(usage.len() >= 2, "planning and the build both report usage");
        assert!(tokens > 0);
        // Codex reports tokens only; Claude also gives the API price
        assert!(engine == "codex" || cost > 0.0);
        assert!(tools.iter().any(|t| t["feature"].is_string() && t["detail"].is_string()), "tool calls say what they did");
        let base = log.iter().find(|r| event(r) == Some("worker_start")).unwrap()["base"].as_str().unwrap().to_string();
        let head = log.iter().rev().find(|r| event(r) == Some("merged")).unwrap()["head"].as_str().unwrap().to_string();
        let diff = git_diff(repo.to_string_lossy().into(), Some(base), Some(head)).unwrap();
        assert!(diff["diff"].as_str().unwrap().contains("hello.txt"), "the Changes tab shows the run's work");
    }

    #[test]
    fn request_changes_plans_again_and_waits_again() {
        if !has("python3") || !has("git") {
            return;
        }
        let (home, repo, dir) = waiting_run("revise-run");
        assert!(revise(&home, &dir, "  ", "app").is_err(), "no feedback, no new plan");
        revise(&home, &dir, "only :: just one file :: writefile only.txt = only\ntest :: see only.txt", "app").unwrap();
        // the new plan is in once a second plan_ready follows the revision record
        let replanned = || {
            let log = read_log(&dir);
            let at = log.iter().position(|r| event(r) == Some("plan_revise"));
            at.is_some_and(|i| log[i..].iter().any(|r| event(r) == Some("plan_ready")))
        };
        wait_for(30, replanned);
        assert_eq!(run_state(&dir), "awaiting", "{}", why(&dir));
        let plan = read_json(&dir.join("documents").join("features.json")).unwrap();
        assert_eq!(plan["features"][0]["id"], "only");
        assert!(!repo.join("only.txt").exists(), "a new plan builds nothing");
    }

    #[test]
    fn a_separator_at_the_end_makes_no_other_folder() {
        let end = |s: &str| format!("{s}{}", std::path::MAIN_SEPARATOR);
        assert!(same_folder(Path::new(&end("/p/.practorum/chat-1")), Path::new("/p/.practorum/chat-1")));
        assert!(!same_folder(Path::new(&end("/p/other")), Path::new("/p/.practorum/chat-1")));
        #[cfg(windows)]
        assert!(same_folder(Path::new(r"\\?\UNC\wsl.localhost\U\p\chat-1\"), Path::new(r"\\?\UNC\wsl.localhost\U\p\chat-1")));
    }

    #[cfg(unix)]
    #[test]
    fn git_runs_in_no_checkout_that_became_a_link() {
        let root = std::env::temp_dir().join(format!("practorum-moved-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = fs::remove_dir_all(&root);
        let (repo, other, link) = (root.join("repo"), root.join("other"), root.join("link"));
        for d in [&repo, &other] {
            fs::create_dir_all(d).unwrap();
            assert!(Command::new("git").arg("-C").arg(d).args(["init", "-q"]).status().unwrap().success());
        }
        std::os::unix::fs::symlink(&repo, &link).unwrap();
        let wt = link.join(".practorum/chat-1");
        fs::create_dir_all(&wt).unwrap();
        assert!(git_dir(&wt.to_string_lossy()).is_ok(), "a project behind a link of the user's own works");
        fs::remove_dir(&wt).unwrap();
        std::os::unix::fs::symlink(&other, &wt).unwrap();
        assert!(git_in(&wt, &["status"], true).unwrap_err().contains("is not the folder that was made here"));
        assert!(git_in(&wt.join("sub"), &["status"], true).is_err());
        // nor does the file panel read, list or write there, an app open it, or gh run in it
        fs::write(other.join("a.txt"), "x").unwrap();
        let at = wt.to_string_lossy();
        for refused in [files::inside(&at, "a.txt").err(), files::write_target(&at, "a.txt", false).err(), files::write_target(&at, "b/c.txt", true).err(),
                        files_tree::list_dir(at.to_string(), String::new()).err(), reviews::gh(&wt, &["--version"], None).err()] {
            assert!(refused.unwrap().contains("is not the folder that was made here"));
        }
        assert!(!other.join("b").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn git_diff_shows_changes_new_files_and_a_range() {
        if !has("git") {
            return;
        }
        let repo = tmp("git-diff");
        let g = |args: &[&str]| git(&repo, args).unwrap();
        g(&["init", "-q"]);
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        g(&["add", "-A"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "-m", "a"]);
        let first = g(&["rev-parse", "HEAD"]).trim().to_string();
        fs::write(repo.join("a.txt"), "two\n").unwrap();
        fs::write(repo.join("new.txt"), "fresh\n").unwrap();
        let d = git_diff(repo.to_string_lossy().into(), None, None).unwrap();
        let text = d["diff"].as_str().unwrap();
        assert!(text.contains("-one") && text.contains("+two"), "{text}");
        assert!(text.contains("+fresh"), "an untracked file shows as new: {text}");
        assert_eq!(git_commit(repo.to_string_lossy().into(), "".into(), None, None, None).unwrap_err(), "write a commit message");
        let _ = Command::new("git").arg("-C").arg(&repo).args(["config", "user.email", "t@example.com"]).output();
        let _ = Command::new("git").arg("-C").arg(&repo).args(["config", "user.name", "t"]).output();
        assert!(git_commit(repo.to_string_lossy().into(), "change".into(), None, None, None).unwrap().starts_with("Committed "));
        assert_eq!(git_commit(repo.to_string_lossy().into(), "again".into(), None, None, None).unwrap_err(), "nothing to commit");
        let last = g(&["rev-parse", "HEAD"]).trim().to_string();
        let range = git_diff(repo.to_string_lossy().into(), Some(first), Some(last)).unwrap();
        assert!(range["diff"].as_str().unwrap().contains("new.txt"));
        assert!(git_diff(repo.to_string_lossy().into(), Some("--output=/tmp/x".into()), Some("HEAD".into())).is_err(),
                "only commit ids reach git");
        assert!(git_diff("/".into(), None, None).is_err(), "not a repository");
    }

    #[test]
    fn approve_builds_a_plan_that_waited() {
        if !has("python3") || !has("git") {
            return;
        }
        let (home, repo, dir) = waiting_run("approve-run");
        approve(&home, &dir, "app").unwrap();
        assert_ne!(run_state(&dir), "awaiting", "after approval the UI must follow the builder");
        let mut status = "";
        wait_for(30, || { status = run_state(&dir); status == "done" || status == "failed" });
        assert_eq!(status, "done", "{}", why(&dir));
        assert!(repo.join("one.txt").is_file() && repo.join("two.txt").is_file());
        assert!(approve(&home, &dir, "app").is_err(), "a finished run cannot be approved again");
    }

    #[test]
    fn resume_continues_a_stopped_run_and_refuses_others() {
        if !has("python3") || !has("git") {
            return;
        }
        let (home, repo, dir) = waiting_run("resume-run");
        assert!(resume(&home, &dir, false, None).is_err(), "a plan that waits is approved, not resumed");
        assert_eq!(resume(&home, &dir, false, Some(0)), Err("the new step cap must be more than the 1 steps used and at most 1001".into()));
        assert!(resume(&home, &dir, false, Some(1)).unwrap_err().starts_with("the new step cap"), "planning used one");
        assert!(resume(&home, &dir, false, Some(1002)).unwrap_err().starts_with("the new step cap"));
        assert_eq!(resume(&home, &dir, false, Some(1001)), Err("only a stopped or failed run can be resumed".into()),
                   "used + 1000 is allowed: a run at 1000 can go on");
        // the user approved, then stopped it before anything was built
        fs::write(dir.join("run.approved"), "1").unwrap();
        fs::write(dir.join("run.stopped"), "1").unwrap();
        assert_eq!(run_state(&dir), "stopped");
        resume(&home, &dir, false, None).unwrap();
        let mut status = "";
        wait_for(30, || { status = run_state(&dir); status == "done" || status == "failed" });
        assert_eq!(status, "done", "{}", why(&dir));
        assert!(repo.join("one.txt").is_file());
        assert!(resume(&home, &dir, false, None).is_err(), "a finished run cannot be resumed");
    }

    #[test]
    fn reject_ends_a_plan_that_waited() {
        if !has("python3") || !has("git") {
            return;
        }
        let (home, repo, dir) = waiting_run("reject-run");
        reject(&home, &dir, "phone").unwrap();
        let run = read_run(dir.to_string_lossy().into(), None, None).unwrap();
        assert_eq!(run["status"], "failed");
        assert!(run["error"].as_str().unwrap().contains("rejected"));
        assert!(!repo.join("one.txt").exists());
        assert!(reject(&home, &dir, "app").is_err(), "nothing left to reject");
    }

    #[test]
    fn send_check_reports_trust_then_attachment_blockers_in_order() {
        let (state, repo) = (tmp("send-state"), tmp("send-repo"));
        let file = repo.join("a.txt");
        fs::write(&file, "A").unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let meta = json!({"engine": "claude-code", "cwd": s(&repo)});
        let kind = |b: Option<Value>| b.map(|b| b["kind"].as_str().unwrap().to_string()).unwrap_or_default();
        let missing = vec![s(&repo.join("gone.png"))];
        assert_eq!(kind(send_blocker(&state, &meta, false, &missing)), "engine");
        assert_eq!(kind(send_blocker(&state, &json!({"cwd": s(&repo.join("nope"))}), true, &missing)), "folder");
        let b = send_blocker(&state, &meta, true, &missing).unwrap();
        assert_eq!((b["kind"].as_str(), b["detail"].as_str()), (Some("trust"), Some(s(&repo).as_str())));
        assert_eq!(kind(send_blocker(&state, &json!({"cwd": s(&repo), "untrusted": true}), true, &missing)), "files",
                   "a folder already marked untrusted runs restricted: nothing to ask");
        fs::write(state.join("trusted.json"), json!({ s(&repo.canonicalize().unwrap()): true }).to_string()).unwrap();
        assert!(send_blocker(&state, &meta, true, &missing).unwrap()["detail"].as_str().unwrap().contains("not found"));
        assert!(send_blocker(&state, &meta, true, &vec![s(&file); ATTACH_MAX + 1]).unwrap()["detail"].as_str().unwrap().contains("at most"));
        assert_eq!(send_blocker(&state, &meta, true, &[s(&file)]), None);
    }

    #[test]
    fn attachments_are_checked_then_copied_into_the_chat() {
        let src = tmp("attach-src");
        let chat = tmp("attach-chat");
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let (a, b) = (src.join("shot one.png"), src.join("sub").join("shot one.png"));
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let big = src.join("big.bin");
        fs::File::create(&big).unwrap().set_len(ATTACH_BYTES + 1).unwrap();

        let refuse = |paths: &[String], why: &str| {
            let e = copy_attachments(&chat, &src, paths, None).unwrap_err();
            assert!(e.contains(why), "{e}");
        };
        refuse(&[s(&a), s(&src)], "not a regular file");
        refuse(&[s(&big)], "larger than 20 MB");
        refuse(&[s(&src.join("missing"))], "not found");
        refuse(&["shot one.png".into()], "not found");   // relative paths depend on the app's own folder
        refuse(&vec![s(&a); ATTACH_MAX + 1], "at most");
        assert!(!chat.join("attachments").exists(), "nothing is copied when one file is refused");
        assert!(copy_attachments(&chat.join("gone"), &src, &[s(&a)], None).is_err(), "no folder for a chat that does not exist");

        let got = copy_attachments(&chat, &src, &[s(&a), s(&b)], None).unwrap();
        let names: Vec<_> = got.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["shot_one.png", "1-shot_one.png"], "same names do not overwrite each other");
        assert_eq!(fs::read_to_string(&got[1]).unwrap(), "B");
        assert!(got.iter().all(|p| p.parent() == Some(chat.join("attachments").as_path())));
        assert!(copy_attachments(&chat, &src, &[], None).unwrap().is_empty());
    }

    #[test]
    fn an_attachment_with_a_secret_goes_only_with_a_reason_and_a_photo_loses_its_text() {
        let (src, chat, state) = (tmp("attach-secret-src"), tmp("attach-secret-chat"), tmp("attach-secret-state"));
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let notes = src.join("notes.txt");
        fs::write(&notes, format!("deploy with\n{}\n", ["ghp", "_", &"a1B2".repeat(9)].concat())).unwrap();
        let png = src.join("shot.png");
        let chunk = |kind: &[u8], data: &[u8]| [(data.len() as u32).to_be_bytes().to_vec(), kind.to_vec(), data.to_vec(), vec![0; 4]].concat();
        fs::write(&png, [b"\x89PNG\r\n\x1a\n".to_vec(), chunk(b"IHDR", &[0; 13]), chunk(b"tEXt", b"Comment\0at home"), chunk(b"IEND", &[])].concat()).unwrap();
        let e = copy_attachments(&chat, &state, &[s(&png), s(&notes)], None).unwrap_err();
        assert!(e.starts_with(secretscan::STOP) && e.contains("notes.txt:2 (GitHub token)") && !e.contains("a1B2"), "stops, without the value");
        assert!(!chat.join("attachments").exists(), "nothing is copied");
        let got = copy_attachments(&chat, &state, &[s(&png), s(&notes)], Some("a revoked test token")).unwrap();
        assert!(fs::read_to_string(state.join("secret-overrides.jsonl")).unwrap().contains("a revoked test token"));
        let shot = fs::read(&got[0]).unwrap();
        assert!(!shot.windows(4).any(|w| w == b"tEXt") && shot.windows(4).any(|w| w == b"IHDR"), "the PNG lost its text, not its image");
        assert_eq!(copy_attachments(&chat, &state, &[s(&png)], None).unwrap().len(), 1, "a plain PNG goes as it is");
    }

    #[test]
    fn files_for_the_picker_come_from_git_or_a_shallow_walk() {
        let dir = tmp("files-walk");
        for f in ["a.txt", "src/b.rs", "src/deep/c.rs", "src/deep/er/d.rs", ".hidden/e.txt"] {
            let p = dir.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        // not a repo: two folder levels deep, hidden entries skipped
        assert_eq!(files_in(&dir), ["a.txt", "src/b.rs", "src/deep/c.rs"]);
        assert!(list_files(String::new()).is_err());
        if !has("git") {
            return;
        }
        git(&dir, &["init", "-q"]).unwrap();
        fs::write(dir.join(".gitignore"), "a.txt\n").unwrap();
        let mut got = list_files(dir.to_string_lossy().into()).unwrap();
        got.sort();
        // a repo: any depth, untracked included, ignored left out
        assert_eq!(got, [".gitignore", ".hidden/e.txt", "src/b.rs", "src/deep/c.rs", "src/deep/er/d.rs"]);
    }

    #[test]
    fn a_draft_pr_asks_gh_for_a_draft() {
        assert_eq!(gh_pr_args(false, None, None).unwrap(), ["pr", "create", "--fill"]);
        assert_eq!(gh_pr_args(true, None, None).unwrap(), ["pr", "create", "--fill", "--draft"]);
    }

    #[test]
    fn an_empty_state_variable_means_the_default_folder() {
        assert_eq!(state_dir_of(Some(String::new()), "/Users/me"), Path::new("/Users/me/.practorum"));
        assert_eq!(state_dir_of(None, "/Users/me"), Path::new("/Users/me/.practorum"));
        assert_eq!(state_dir_of(Some("/tmp/s".into()), "/Users/me"), Path::new("/tmp/s"));
    }

    #[test]
    fn model_source_keys_reach_the_engine_on_a_pipe_and_never_in_its_environment() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("cat <&\"$PRACTORUM_PROVIDERS_FD\"; echo; env");
        pass_providers(&mut cmd, Some(r#"{"gw":{"key":"sk-SECRET"}}"#.into()));
        let out = String::from_utf8(cmd.no_grants().output().unwrap().stdout).unwrap();   // as an engine starts
        let (first, env) = out.split_once('\n').unwrap();
        assert_eq!(first, r#"{"gw":{"key":"sk-SECRET"}}"#, "the engine reads them on descriptor 3");
        assert!(!env.contains("sk-SECRET"), "no key in the environment `ps eww` shows: {env}");
        let mut none = Command::new("sh");
        none.arg("-c").arg("env");
        pass_providers(&mut none, None);
        assert!(!String::from_utf8(none.output().unwrap().stdout).unwrap().contains("PRACTORUM_PROVIDERS"));
        if has("python3") {   // the engine's side of the seam
            let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let mut py = Command::new("python3");
            py.env("PYTHONPATH", &home).args(["-B", "-c", "import os, practorum.providers as p; print(sorted(p.PROVIDERS), 'PRACTORUM_PROVIDERS_FD' in os.environ)"]);
            pass_providers(&mut py, Some(r#"{"gw":{"key":"sk-SECRET"}}"#.into()));
            assert_eq!(String::from_utf8(py.no_grants().output().unwrap().stdout).unwrap().trim(), "['gw'] False");
        }
    }

    #[test]
    fn only_a_run_the_app_started_in_a_trusted_repo_is_listed_or_continued() {
        let state = tmp("own-state");
        let space = run_folder("own-run", &[r#"{"event":"plan_start"}"#]);
        let repo = space.parent().unwrap().parent().unwrap().to_path_buf();
        let (sp, rs) = (space.to_string_lossy().into_owned(), repo.to_string_lossy().into_owned());
        // a run folder the repo shipped: not listed, and no approve, resume, revise or acknowledge starts it
        assert!(list_runs_in(&state, &rs).is_empty());
        assert!(own_run_in(&state, &sp).unwrap_err().contains("did not start"));
        fs::write(state.join("own-runs.txt"), format!("{}\n", space.canonicalize().unwrap().display())).unwrap();
        assert_eq!(list_runs_in(&state, &rs).len(), 1, "the app's own run is listed");
        assert!(own_run_in(&state, &sp).unwrap_err().starts_with(permissions::ASK), "a repo nobody trusted yet asks first");
        permissions::set_trust_in(&state, &rs, Some(false)).unwrap();
        assert!(own_run_in(&state, &sp).unwrap_err().contains("not trusted"));
        permissions::set_trust_in(&state, &rs, Some(true)).unwrap();
        assert_eq!(own_run_in(&state, &sp), Ok(()));
        assert!(own_run_in(&state, "/etc").is_err());
        // the engine's note with the run's settings after the path (practorum/space.py remember_run)
        fs::write(state.join("own-runs.txt"), format!("{}\t{{\"sandbox\": true}}\n", space.canonicalize().unwrap().display())).unwrap();
        assert_eq!((list_runs_in(&state, &rs).len(), own_run_in(&state, &sp)), (1, Ok(())));
    }

    #[test]
    fn the_run_list_counts_merged_features() {
        let space = run_folder("progress", &[r#"{"event":"plan_start"}"#]);
        fs::create_dir_all(space.join("documents")).unwrap();
        fs::write(space.join("documents").join("features.json"),
                  r#"{"features":[{"status":"validated"},{"status":"failed"},{"status":"validated"}]}"#).unwrap();
        let runs = all_runs(&space.parent().unwrap().parent().unwrap().to_string_lossy());
        assert_eq!((runs[0].features, runs[0].done), (3, 2));
    }

    #[test]
    fn list_runs_reads_features_json_again_only_when_it_changed() {
        let space = run_folder("feats-cache", &[r#"{"event":"plan_start"}"#]);
        let repo: String = space.parent().unwrap().parent().unwrap().to_string_lossy().into();
        let docs = space.join("documents");
        fs::create_dir_all(&docs).unwrap();
        let file = docs.join("features.json");
        fs::write(&file, r#"{"features":[{"status":"validated"},{"status":"pending"}]}"#).unwrap();
        let at = fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!((all_runs(&repo)[0].features, all_runs(&repo)[0].done), (2, 1));
        // same size and time: the counts known are kept, the file is not read again
        fs::write(&file, r#"{"features":[{"status":"validatex"},{"status":"pending"}]}"#).unwrap();
        fs::File::options().write(true).open(&file).unwrap().set_modified(at).unwrap();
        assert_eq!(all_runs(&repo)[0].done, 1);
        fs::File::options().write(true).open(&file).unwrap().set_modified(at + Duration::from_secs(2)).unwrap();
        assert_eq!(all_runs(&repo)[0].done, 0, "a newer file is read again");
        fs::remove_file(&file).unwrap();
        assert_eq!(all_runs(&repo)[0].features, 0, "gone: none");
    }

    #[test]
    fn a_run_is_named_by_the_first_line_of_its_brief() {
        let space = run_folder("named", &[r#"{"event":"plan_start","brief":"\n## Add CSV export to the reports page\nwith a button"}"#]);
        let repo: String = space.parent().unwrap().parent().unwrap().to_string_lossy().into();
        assert_eq!(all_runs(&repo)[0].title, "Add CSV export to the reports page", "while planning: from the first record");
        fs::create_dir_all(space.join("documents")).unwrap();
        fs::write(space.join("documents").join("features.json"), json!({"brief": "Fix the login\nmore", "features": []}).to_string()).unwrap();
        assert_eq!(all_runs(&repo)[0].title, "Fix the login", "once planned: the contract's brief");
        assert_eq!(first_line(&"x".repeat(100)), format!("{}…", "x".repeat(80)));
        assert_eq!(run_title(&run_folder("unnamed", &[r#"{"event":"plan_start"}"#])), "");
    }

    #[test]
    fn list_runs_reports_branch_and_pr_url() {
        let space = run_folder("with-pr", &[r#"{"event":"plan_start"}"#]);
        let repo: String = space.parent().unwrap().parent().unwrap().to_string_lossy().into();
        let runs = all_runs(&repo);
        assert_eq!((runs[0].branch.as_str(), runs[0].pr.as_str()), ("", ""));   // no PR yet: no live branch either
        fs::create_dir_all(space.join("documents")).unwrap();
        fs::write(space.join("documents").join("pr_url.txt"), "https://github.com/o/r/pull/12\n").unwrap();
        let runs = all_runs(&repo);
        let name = space.file_name().unwrap().to_string_lossy();
        assert_eq!(runs[0].pr, "https://github.com/o/r/pull/12");
        assert_eq!(runs[0].branch, format!("practorum/{name}"));
        fs::write(space.join("documents").join("pr_url.txt"), "javascript:alert(1)").unwrap();
        assert_eq!(all_runs(&repo)[0].pr, "");   // only a web link counts
    }

    #[test]
    fn a_chat_message_that_looks_like_an_option_reaches_the_fake_engine() {
        if !has("python3") {
            return;
        }
        let root = tmp("chat-send");
        let dir = root.join("0f");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("meta.json"), r#"{"id":"0f","title":"New chat","engine":"fake","cwd":"","session_id":""}"#).unwrap();
        fs::write(dir.join("messages.jsonl"), "").unwrap();
        let mut cmd = engine_py(&engine_home());
        cmd.arg("chat").arg("--engine").arg("fake");
        launch_chat(cmd, &root, "0f", "--help me".into(), false).unwrap();

        let (messages, running, died) = chat_state(&dir);
        assert_eq!(messages[0], json!({"event": "turn_start"}));
        assert!(running || messages.last().unwrap()["event"] == "turn_done", "died={died}: a turn that just started is running");
        let log = || fs::read_to_string(dir.join("engine.log")).unwrap_or_default();
        assert!(wait_for(30, || !chat_state(&dir).1), "the turn ends");
        let (messages, _, died) = chat_state(&dir);
        assert!(!died, "engine.log: {}", log());
        assert!(messages.iter().any(|m| m["event"] == "user" && m["text"] == "--help me"), "engine.log: {}", log());
    }

    #[test]
    fn an_engine_env_that_is_never_used_takes_its_connectors_file_with_it() {
        let d = tmp("engine-env");
        let f = d.join("mcp.json");
        fs::write(&f, "{}").unwrap();
        drop(EngineEnv { providers: None, mcp: Some(f.clone()) });   // a check under the lock refused the start
        assert!(!f.exists(), "the secrets do not stay in the temp folder");
    }

    #[test]
    fn huge_run_files_are_read_in_parts_or_not_at_all() {
        let pad = "x".repeat(1000);
        let line = format!("{{\"ts\":\"1\",\"event\":\"note\",\"pad\":\"{pad}\"}}");
        let n = (LOG_CHUNK as usize / (line.len() + 1)) + 50;
        let space = run_folder("huge-log", &vec![line.as_str(); n]);
        fs::create_dir_all(space.join("sessions/w1")).unwrap();
        fs::write(space.join("sessions/w1/records.jsonl"), "{\"ts\":\"2\",\"event\":\"later\"}\n").unwrap();
        let (g1, first, cut) = with_log_cut(&space, |g, l, cut| (g, l.len(), cut));
        assert!(first < n + 1 && cut, "one read takes at most a chunk, and says it left the rest");
        let (g2, all, cut) = with_log_cut(&space, |g, l, cut| (g, l.to_vec(), cut));
        assert_eq!((all.len(), cut), (n + 1, false), "the next read takes the rest");
        assert_eq!(event(all.last().unwrap()), Some("later"), "the rest of the big file goes before the later record");
        assert_ne!(g1, g2, "and the log reads as new");
        assert_eq!(with_log(&space, |g, _| g), g2, "once");
        fs::write(space.join("engine.log"), format!("{}\nthe end", "y".repeat(100_000))).unwrap();
        assert!(run_error(&space, &[], "failed").ends_with("the end"), "the end of the engine's output");
        let big = space.join("documents.json");
        fs::write(&big, format!("[\"{}\"]", "z".repeat(JSON_MAX as usize))).unwrap();
        assert!(read_json(&big).is_none(), "an oversized JSON file is not read");
        let _ = fs::remove_dir_all(space.parent().unwrap().parent().unwrap());
    }
}
