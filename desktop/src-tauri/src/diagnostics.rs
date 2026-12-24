// Settings → Diagnostics and the finish-setup checklist.
//
// `diagnostics` reports versions (app, python, the agent CLIs, gh, git), the app's folders, the runtime check
// and the last error lines of the logs. `save_bug_report` writes the same report plus the ends of the logs into
// ~/Downloads/practorum-report-<unix time>.zip, every text passed through `redact` first. `setup_status` says
// whether gh and the agent CLIs are installed and signed in (booleans only: no account names leave here).
//
// Logs read: ~/.practorum/automations/*.log, the engine.log of the 10 newest chats and of the 10 newest runs of
// the saved projects.

use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;
#[cfg(windows)]
use std::os::windows::process::CommandExt as _;

use serde_json::{json, Value};

use crate::{chats_root, check_runtime, practorum_home, projects, state_dir};
use crate::grants::NoGrants as _;

const TAIL: u64 = 256 * 1024;
const NEWEST: usize = 10;

// ---------- redaction ----------

/// Prefixes of well-known token formats (GitHub, OpenAI-style, Slack, Linear, GitLab, npm, AWS, Google, JWT).
const PREFIXES: [&str; 22] = ["sk-", "sk_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "xoxb-", "xoxp-", "xoxa-", "xoxs-",
    "xapp-", "lin_api_", "glpat-", "npm_", "AKIA", "ASIA", "AIza", "ya29.", "eyJ", "pk_live_"];
/// Words that make a name's value a secret when the name ends with one (`GITHUB_TOKEN`, `MY_API_KEY`, `DB_PASSWORD`,
/// `x-api-key`, `Authorization`) or has one as a part (`AUTH_HEADER`, `accessToken`), in `name=value`, `name: value`,
/// `"name": "value"` or `--name value`.
const KEYS: [&str; 15] = ["token", "secret", "password", "passwd", "pass", "pwd", "key", "auth", "authorization", "bearer",
    "cookie", "credential", "credentials", "secrets", "cookies"];
const R: &str = "[redacted]";

fn token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-_.+".contains(&b)   // a slash or "=" ends a word: paths are cut at each folder
}

fn name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-_.".contains(&b)
}

/// Whether a name holds a secret: it ends with a key word, or one of its parts (split at `_ - .` and lower-to-upper
/// case changes) is one. `tokens: 12` and `input_tokens` are counts, not secrets.
fn secret_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    if KEYS.iter().any(|k| low.ends_with(k)) {
        return true;
    }
    let mut parts: Vec<String> = vec![String::new()];
    let b = name.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if b"-_.".contains(&c) {
            parts.push(String::new());
            continue;
        }
        if c.is_ascii_uppercase() && i > 0 && b[i - 1].is_ascii_lowercase() {
            parts.push(String::new());
        }
        parts.last_mut().unwrap().push(c.to_ascii_lowercase() as char);
    }
    parts.iter().any(|p| KEYS.contains(&p.as_str()))
}

/// A base64 or base64url run (24+ characters, upper and lower case and digits, mixed the way random bytes are) at
/// `start`: its end. Base64 keeps `/` and `+`, which cut the words of the random-string pass.
fn base64_end(b: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b"+/_-".contains(&b[i])) { i += 1 }
    let body = i;
    while i < b.len() && i < body + 2 && b[i] == b'=' { i += 1 }
    let run = &b[start..body];
    let alnum: Vec<u8> = run.iter().copied().filter(u8::is_ascii_alphanumeric).collect();
    let class = |c: u8| if c.is_ascii_uppercase() { 0 } else if c.is_ascii_lowercase() { 1 } else { 2 };
    let has = |k| alnum.iter().any(|&c| class(c) == k);
    // random bytes change class at about 6 in 10 characters; words, paths and URLs far less often
    let changes = alnum.windows(2).filter(|w| class(w[0]) != class(w[1])).count();
    (run.len() >= 24 && has(0) && has(1) && has(2) && changes * 10 >= alnum.len().saturating_sub(1) * 4).then_some(i)
}

/// The text with secrets replaced by "[redacted]", e-mail addresses by "[email]" and the home folder by "~".
/// shortcut: pattern based, so a secret of an unknown format written as a short bare word is kept; add its prefix above.
pub fn redact(text: &str, home: &str) -> String {
    let text = if home.len() > 1 { text.replace(home, "~") } else { text.to_string() };
    let b = text.as_bytes();
    let lb = text.to_ascii_lowercase().into_bytes();
    let mut cut: Vec<(usize, usize, &str)> = Vec::new();
    // private key blocks, whole (to the end of the text when the end line was cut off)
    let mut from = 0;
    while let Some(at) = text[from..].find("-----BEGIN ").map(|i| i + from) {
        let head_end = text[at + 11..].find("-----").map(|i| i + at + 16);
        let Some(head_end) = head_end.filter(|&e| text[at..e].contains("PRIVATE KEY")) else { from = at + 11; continue };
        let end = text[head_end..].find("-----END ").and_then(|e| {
            let e = e + head_end + 9;
            text[e..].find("-----").map(|t| t + e + 5)
        }).unwrap_or(text.len());
        cut.push((at, end, R));
        from = end;
    }
    // name = value
    let mut i = 0;
    while i < b.len() {
        if !name_byte(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && name_byte(b[i]) { i += 1 }
        let name = &text[start..i];
        if !secret_name(name.trim_start_matches('-')) {
            continue;
        }
        let flag = name.starts_with("--");
        let mut j = i;
        // `"name": "value"`, `name=value`, `name: Bearer value`, `--name value`, `Bearer value`
        while j < b.len() && (b[j] == b'"' || b[j] == b'\'') { j += 1 }
        while j < b.len() && b[j] == b' ' { j += 1 }
        let low_name = name.to_ascii_lowercase();
        if j < b.len() && (b[j] == b':' || b[j] == b'=') {
            j += 1;
        } else if !(flag || low_name == "bearer") || j == i || j >= b.len() {
            continue;
        }
        while j < b.len() && (b[j] == b' ' || b[j] == b'"' || b[j] == b'\'') { j += 1 }
        for scheme in ["bearer ", "basic ", "token "] {
            if lb[j..].starts_with(scheme.as_bytes()) { j += scheme.len() }
        }
        let vstart = j;
        // a cookie header is secret to the end of its line
        let stop: &[u8] = if low_name.ends_with("cookie") || low_name.ends_with("cookies") { b"\r\n" } else { b" \t\r\n\"',;&})]" };
        while j < b.len() && !stop.contains(&b[j]) { j += 1 }
        if j > vstart && &text[vstart..j] != R {
            cut.push((vstart, j, R));
        }
    }
    // base64 runs
    let mut i = 0;
    while i < b.len() {
        let starts = (b[i].is_ascii_alphanumeric() || b"+/".contains(&b[i])) && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b"+/_-".contains(&b[i - 1])));
        if let Some(end) = starts.then(|| base64_end(b, i)).flatten() {
            cut.push((i, end, R));
            i = end;
        } else {
            i += 1;
        }
    }
    // bare words: known token formats, long random-looking strings, e-mail addresses
    let mut i = 0;
    while i < b.len() {
        if !token_byte(b[i]) && b[i] != b'@' {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && (token_byte(b[i]) || b[i] == b'@') { i += 1 }
        let w = &text[start..i];
        let email = w.split_once('@').is_some_and(|(u, d)| !u.is_empty() && d.contains('.') && !d.starts_with('.'));
        let known = PREFIXES.iter().any(|p| w.starts_with(p) && w.len() >= p.len() + 8);
        // commit ids and uuids (hex and dashes) are kept
        let random = w.len() >= 32 && w.bytes().any(|c| c.is_ascii_digit())
            && w.bytes().any(|c| c.is_ascii_alphabetic()) && !w.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-');
        if email {
            cut.push((start, i, "[email]"));
        } else if known || random {
            cut.push((start, i, R));
        }
    }
    // the shared secret rules (practorum/secret_patterns.json): the value, or the whole match when a rule names none
    for rule in crate::secretscan::rules() {
        for c in rule.rx.captures_iter(&text) {
            let m = c.get(1).or_else(|| c.get(0)).unwrap();
            cut.push((m.start(), m.end(), R));
        }
    }
    // overlapping cuts become one, so a value inside a block or a run is never shown in part
    cut.sort();
    let mut merged: Vec<(usize, usize, &str)> = Vec::new();
    for (s, e, with) in cut {
        match merged.last_mut() {
            // overlapping: one cut to the furthest end; a secret wins over an e-mail address
            Some(last) if s < last.1 => {
                last.1 = last.1.max(e);
                if with == R { last.2 = R }
            }
            _ => merged.push((s, e, with)),
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (s, e, with) in merged {
        out.push_str(&text[at..s]);
        out.push_str(with);
        at = e;
    }
    out.push_str(&text[at..]);
    out
}

// ---------- versions, logs, errors ----------

/// `bin` where the agents run (wsl.rs).
fn inside(bin: &str, args: &[&str]) -> Command {
    let mut c = Command::new(bin);
    c.args(args);
    crate::wsl::inside(c)
}

fn first_line(bin: &str, args: &[&str]) -> Option<String> {
    let out = inside(bin, args).stdin(Stdio::null()).no_grants().output().ok()?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    out.status.success().then(|| text.lines().next().unwrap_or("").trim().to_string()).filter(|l| !l.is_empty())
}

/// The system's name and version, as it calls itself.
fn system() -> Option<String> {
    #[cfg(target_os = "macos")]
    return first_line("sw_vers", &["-productVersion"]).map(|v| format!("macOS {v}"));
    #[cfg(windows)]
    return crate::wsl::quiet({ let mut c = Command::new("cmd"); c.args(["/C", "ver"]); c }).output().ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::trim).find(|l| !l.is_empty()).map(String::from));
    #[cfg(not(any(target_os = "macos", windows)))]
    fs::read_to_string("/etc/os-release").ok()?.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_string())
}

fn mtime(p: &Path) -> u64 {
    fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

fn newest(mut files: Vec<PathBuf>, n: usize) -> Vec<PathBuf> {
    files.retain(|f| f.is_file());
    files.sort_by_key(|f| std::cmp::Reverse(mtime(f)));
    files.truncate(n);
    files
}

fn children(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

/// The logs a report reads, as (name in the report, file), newest first within each kind.
fn log_files(state: &Path, chats: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for f in newest(children(&state.join("automations")).into_iter().filter(|p| p.extension().is_some_and(|e| e == "log")).collect(), NEWEST) {
        out.push((format!("automations-{}", f.file_name().unwrap_or_default().to_string_lossy()), f));
    }
    for f in newest(children(chats).into_iter().map(|d| d.join("engine.log")).collect(), NEWEST) {
        let id = f.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned();
        out.push((format!("chat-{id}.log"), f));
    }
    let runs: Vec<PathBuf> = projects::load_or_empty(state).iter().filter_map(|p| p["repo"].as_str())
        .flat_map(|r| children(&Path::new(r).join(".practorum")))
        .filter(|d| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("run-")))
        .map(|d| d.join("engine.log")).collect();
    for f in newest(runs, NEWEST) {
        let run = f.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned();
        out.push((format!("{run}.log"), f));
    }
    out
}

pub(crate) fn tail(p: &Path, max: u64) -> String {
    let Ok(mut f) = fs::File::open(p) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(max)));
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

fn is_error(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    ["error", "traceback", "exception", "panicked", "fatal"].iter().any(|w| l.contains(w))
}

/// The last error lines of the logs (newest log first), redacted: [{source, line}].
fn recent_errors(logs: &[(String, PathBuf)], home: &str, max: usize) -> Vec<Value> {
    let mut out = Vec::new();
    for (name, f) in logs {
        let text = tail(f, 64 * 1024);
        for l in text.lines().rev().filter(|l| is_error(l)).take(5) {
            out.push(json!({ "source": name, "line": redact(l, home).chars().take(300).collect::<String>() }));
        }
        if out.len() >= max {
            break;
        }
    }
    out.truncate(max);
    out
}

pub(crate) fn home() -> String {
    std::env::var("HOME").unwrap_or_default()
}

/// `logs`: the logs whose paths and error lines go in; none when the person did not pick them for a bug report.
fn report(home_override: Option<String>, logs: &[(String, PathBuf)]) -> Value {
    let (state, chats, h) = (state_dir(), chats_root(), home());
    let engine = crate::engine_home_of(home_override).unwrap_or_else(|_| practorum_home());   // only its version file is read
    let shown = |p: &Path| redact(&p.to_string_lossy(), &h);
    json!({
        "versions": {
            "app": env!("CARGO_PKG_VERSION"),
            "system": system(),
            "python": first_line(&if cfg!(windows) { "python3".into() } else { crate::python().to_string_lossy().into_owned() }, &["--version"]),
            "claude": first_line("claude", &["--version"]),
            "codex": first_line("codex", &["--version"]),
            "grok": first_line("grok", &["--version"]),
            "gh": first_line("gh", &["--version"]),
            "git": first_line("git", &["--version"]),
        },
        "paths": { "state": shown(&state), "chats": shown(&chats), "engine": shown(&engine) },
        "runtime": check_runtime(),
        "managed": crate::managed::names(),
        "logs": logs.iter().map(|(n, f)| json!({ "name": n, "path": shown(f) })).collect::<Vec<_>>(),
        "errors": recent_errors(logs, &h, 30),
    })
}

/// Versions, folders, the runtime check, the logs it reads and their recent error lines. Home shown as ~.
#[tauri::command(async)]
pub fn diagnostics(home_override: Option<String>) -> Value {
    report(home_override, &log_files(&state_dir(), &chats_root()))
}

/// Write the report and the logs' ends, redacted, into `dir/<name>/`, then zip it. Returns the zip.
fn bundle(dir: &Path, name: &str, report: &Value, logs: &[(String, PathBuf)], home: &str) -> Result<PathBuf, String> {
    let folder = dir.join(name);
    fs::create_dir_all(folder.join("logs")).map_err(|e| e.to_string())?;
    let body = redact(&serde_json::to_string_pretty(report).unwrap_or_default(), home);
    fs::write(folder.join("report.json"), body).map_err(|e| e.to_string())?;
    let logs_line = if logs.is_empty() { "No engine logs: you did not pick them.".to_string() }
        else { format!("logs/: the last part of {} engine logs you picked to include. They may hold parts of chats.", logs.len()) };
    fs::write(folder.join("README.txt"), format!("Practorum bug report\n\nIn it:\n- report.json: the app, system and tool versions, \
        the app's folders, the runtime check, which settings your organization set (not their values) and the last error lines of the logs.\n- {logs_line}\n\nSecrets, tokens, \
        e-mail addresses and your home folder are taken out of everything.\n\nNot in it: chat messages, files from your \
        projects, settings values, keys.\n")).map_err(|e| e.to_string())?;
    for (n, f) in logs {
        let safe: String = n.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
        fs::write(folder.join("logs").join(safe), redact(&tail(f, TAIL), home)).map_err(|e| e.to_string())?;
    }
    let zip = dir.join(format!("{name}.zip"));
    #[cfg(target_os = "macos")]
    let st = Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&folder).arg(&zip).status();
    // Linux has no ditto and often no zip; the engine's Python is there and keeps the folder's name the same way
    #[cfg(target_os = "linux")]
    let st = Command::new(crate::python()).args(["-m", "zipfile", "-c"]).arg(&zip).arg(&folder).no_grants().status();
    // Windows' own tar (10 and later) writes a zip for a .zip name (-a); python3 lives inside WSL there
    #[cfg(windows)]
    let st = Command::new("tar").args(["-a", "-c", "-f"]).arg(&zip).arg("-C").arg(dir).arg(name)
        .creation_flags(crate::wsl::NO_WINDOW).status();
    let st = st.map_err(|e| format!("could not zip the report: {e}"))?;
    let _ = fs::remove_dir_all(&folder);
    if st.success() { Ok(zip) } else { Err("could not zip the report".into()) }
}

/// A zip in ~/Downloads with the report and the ends of the logs, secrets taken out. Returns its path.
#[tauri::command(async)]
pub fn save_bug_report(home_override: Option<String>, with_logs: Option<bool>) -> Result<String, String> {
    let h = home();
    // engine logs may hold parts of chats: their lines and paths only when the person picked them
    let logs = if with_logs == Some(true) { log_files(&state_dir(), &chats_root()) } else { Vec::new() };
    let r = report(home_override, &logs);
    let secs = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let zip = bundle(&Path::new(&h).join("Downloads"), &format!("practorum-report-{secs}"), &r, &logs, &h)?;
    let _ = crate::files::reveal(&zip);
    Ok(zip.to_string_lossy().into_owned())
}

// ---------- finish-setup checklist ----------

/// How long a CLI may take to say whether it is signed in: it may wait on a network that never answers.
const SIGN_IN_LIMIT: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 5 } else { 20 });

/// A CLI's answer about its sign-in; None when it could not run or gave none in time.
fn sign_in_answer(bin: &str, args: &[&str]) -> Option<std::process::Output> {
    crate::codehost::output_within(inside(bin, args), None, SIGN_IN_LIMIT).ok().flatten()
}

fn exit_ok(bin: &str, args: &[&str]) -> bool {
    sign_in_answer(bin, args).is_some_and(|o| o.status.success())
}

/// The engine's version, from its package (`__version__ = "…"` in practorum/__init__.py).
fn engine_version(home: &Path) -> Option<String> {
    let text = fs::read_to_string(home.join("practorum").join("__init__.py")).ok()?;
    let line = text.lines().find(|l| l.trim_start().starts_with("__version__"))?;
    Some(line.split(['"', '\'']).nth(1)?.to_string()).filter(|v| !v.is_empty())
}

/// A stamp older than the app's engine; no stamp at all is an engine from before stamping (the app's own always stamps).
fn older_than(stamp: Option<&str>, app: &str) -> bool {
    match (stamp, version_of(app)) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(s), Some(b)) => version_of(s).is_some_and(|a| a < b),
    }
}

fn older_engine_than(saved: &Value, app: &str) -> bool {
    saved.as_object().is_some_and(|o| !o.is_empty()) && older_than(saved["engine_version"].as_str(), app)
}

/// Whether a run's space.json or a chat's meta.json was written by an engine older than the one the app runs now.
pub(crate) fn older_engine(saved: &Value) -> bool {
    static APP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    older_engine_than(saved, APP.get_or_init(|| engine_version(&practorum_home()).unwrap_or_default()))
}

// The oldest CLI versions the engine's flags need. claude: its changelog (~/.claude/cache/changelog.md) first names the
// `auto` permission mode (the Medium chat level) in 2.1.86; every other flag the engine passes is older, and
// --resume-session-at, which the changelog never names, is in the CLI. Raise it when the engine takes up a newer flag.
// codex: its public release notes first name --approve-for-me (the Medium and High chat levels, and builds) in 0.147.0;
// the other flags the engine passes (--json, --skip-git-repo-check, -s, -c, -m, -i, exec resume/fork) are in its help.
pub(crate) const MIN_CLAUDE: &str = "2.1.86";
pub(crate) const MIN_CODEX: &str = "0.147.0";
// grok: the version practorum/engine/grok.py was tested with; its stream and tool names changed before it
pub(crate) const MIN_GROK: &str = "2.0.25";

/// The first run of digits and dots in a `--version` line, as numbers.
fn version_of(line: &str) -> Option<Vec<u64>> {
    let word = line.split(|c: char| !(c.is_ascii_digit() || c == '.')).find(|w| w.contains('.') && w.starts_with(|c: char| c.is_ascii_digit()))?;
    word.split('.').filter(|p| !p.is_empty()).map(|p| p.parse().ok()).collect()
}

/// Whether a `--version` line names a version older than `min` (an unreadable one is not called old).
fn below(line: &str, min: &str) -> bool {
    matches!((version_of(line), version_of(min)), (Some(v), Some(m)) if v < m)
}

/// A CLI's version against the minimum the engine needs: {version, min, old}.
fn cli_version_status(cli: &str, line: Option<String>) -> Value {
    let min = match cli { "claude" => MIN_CLAUDE, "grok" => MIN_GROK, _ => MIN_CODEX };
    let version = line.as_deref().and_then(version_of).map(|v| v.iter().map(u64::to_string).collect::<Vec<_>>().join("."));
    json!({ "version": version, "min": min, "old": line.as_deref().is_some_and(|l| below(l, min)) })
}

/// How to update an agent CLI, from where its program really is: a Homebrew install with brew, an npm install of codex
/// with npm, claude and grok with their own updater. None: installed some other way (the person updates it as they installed it).
fn update_argv(cli: &str, resolved: &Path) -> Option<Vec<String>> {
    let p = resolved.to_string_lossy();
    let after = |marker: &str| p.split_once(marker).and_then(|(_, rest)| rest.split('/').next()).filter(|s| !s.is_empty()).map(str::to_string);
    let brew = after("/Cellar/").or_else(|| after("/Caskroom/"));
    let v = |a: &[&str]| Some(a.iter().map(|s| s.to_string()).collect());
    match (cli, brew) {
        ("claude" | "codex" | "grok", Some(formula)) => v(&["brew", "upgrade", &formula]),
        ("claude" | "grok", None) => v(&[cli, "update"]),
        ("codex", None) if p.contains("/node_modules/@openai/codex/") => v(&["npm", "install", "-g", "@openai/codex@latest"]),
        _ => None,
    }
}

/// Runs a program and hands each line of its stdout and stderr to `on_line` as it comes; (exit ok, the whole text).
fn run_lines(argv: &[String], mut on_line: impl FnMut(&str)) -> Result<(bool, String), String> {
    use std::io::BufRead as _;
    let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    let mut child = inside(&argv[0], &args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .no_grants().spawn().map_err(|e| format!("could not run {}: {e}", argv[0]))?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let pipes: [Box<dyn std::io::Read + Send>; 2] = [Box::new(child.stdout.take().unwrap()), Box::new(child.stderr.take().unwrap())];
    for pipe in pipes {
        let tx = tx.clone();
        std::thread::spawn(move || { for line in std::io::BufReader::new(pipe).lines().map_while(Result::ok) { let _ = tx.send(line); } });
    }
    drop(tx);
    let mut text = String::new();
    for line in rx {
        on_line(&line);
        text.push_str(&line);
        text.push('\n');
    }
    Ok((child.wait().map_err(|e| e.to_string())?.success(), text))
}

static UPDATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The right to run a CLI update, held until dropped: two installers at once could break each other.
fn one_update() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    match UPDATE.try_lock() {
        Ok(g) => Ok(g),
        Err(std::sync::TryLockError::Poisoned(p)) => Ok(p.into_inner()),   // an update that panicked holds nothing
        Err(std::sync::TryLockError::WouldBlock) => Err("an update is already running: wait for it to finish".into()),
    }
}

/// Diagnostics → Update: the CLI's own updater or its installer, never while a run or a chat turn works. Each line it
/// prints goes to the window as a `cli-update-line` event, redacted.
#[tauri::command(async)]
pub fn update_cli(app: tauri::AppHandle, cli: String) -> Result<String, String> {
    use tauri::Emitter as _;
    let _one = one_update()?;
    let (runs, chats) = crate::shell::work_in_flight(&state_dir(), &chats_root());
    if runs + chats > 0 {
        return Err(format!("{runs} runs and {chats} chat turns are working: update when they are done"));
    }
    if crate::desk::tasks_open() > 0 {
        return Err("an automation works in your apps: update when it is done".into());
    }
    // where its program really is, behind any links
    let real = inside("sh", &["-c", "p=$(command -v \"$1\") && { readlink -f \"$p\" || echo \"$p\"; }", "sh", &cli]).stdin(Stdio::null()).no_grants().output().ok()
        .filter(|o| o.status.success()).map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim())).ok_or(format!("{cli} is not installed"))?;
    let argv = update_argv(&cli, &real).ok_or(format!("{cli} was installed in a way the app does not know: update it the way you installed it"))?;
    let h = home();
    let _ = app.emit("cli-update-line", json!({ "cli": cli, "line": format!("$ {}", argv.join(" ")) }));
    let (ok, text) = run_lines(&argv, |line| { let _ = app.emit("cli-update-line", json!({ "cli": cli, "line": redact(line, &h) })); })?;
    let tail: String = text.trim().chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
    let said = format!("$ {}\n{}", argv.join(" "), redact(&tail, &h));
    if ok { Ok(said) } else { Err(said) }
}

fn with_version(mut state: Value, cli: &str) -> Value {
    if state["installed"] == true {
        let v = cli_version_status(cli, first_line(cli, &["--version"]));
        state["version"] = v["version"].clone();
        state["min"] = v["min"].clone();
        state["old"] = v["old"].clone();
    }
    state
}

/// {gh, claude, codex, grok: {installed, signedIn}}, and each agent CLI's version against its minimum. No account names reach
/// the window.
#[tauri::command(async)]
pub fn setup_status() -> Value {
    let claude_in = claude_signed_in("claude");
    let state = |bin: &str, signed: bool| json!({ "installed": crate::on_path(bin), "signedIn": signed });
    json!({
        "gh": state("gh", exit_ok("gh", &["auth", "status"])),
        "glab": glab_status(&crate::state_dir()),
        "claude": with_version(state("claude", claude_in), "claude"),
        "codex": with_version(state("codex", exit_ok("codex", &["login", "status"])), "codex"),
        "grok": with_version(state("grok", exit_ok("sh", &["-c", GROK_IN])), "grok"),
    })
}

/// grok has no command that says whether it is signed in: its sign-in file has something in it, or a key is set.
const GROK_IN: &str = r#"[ -n "$XAI_API_KEY$CURSOR_API_KEY" ] || grep -q '"' "${GROK_AUTH_PATH:-${GROK_HOME:-$HOME/.grok}/auth.json}""#;

/// Whether `claude auth status` says signed in (Claude Code's own sign-in; the app keeps none).
fn claude_signed_in(bin: &str) -> bool {
    sign_in_answer(bin, &["auth", "status", "--json"]).and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok()).and_then(|v| v["loggedIn"].as_bool()).unwrap_or(false)
}

/// glab's row: asked about only when a saved project's remote is on GitLab (`needed`), so a GitHub user sees no row.
/// Signed in: to the host of each saved GitLab project (one ask per host, each with a deadline).
fn glab_status(state: &Path) -> Value {
    let mut hosts: Vec<(String, std::path::PathBuf)> = vec![];
    for r in crate::projects::load_or_empty(state).iter().filter_map(|p| p["repo"].as_str()) {
        match crate::codehost::gitlab_host(Path::new(r)) {
            Some(h) if !hosts.iter().any(|(k, _)| *k == h) => hosts.push((h, r.into())),
            _ => {}
        }
    }
    let needed = !hosts.is_empty();
    let installed = needed && crate::on_path("glab");
    json!({ "installed": installed, "signedIn": installed && hosts.iter().all(|(_, r)| crate::codehost::signed_in(r)), "needed": needed })
}

// ---------- network check ----------
//
// Each host the agents and the app talk to, reached with the system curl (which reads the proxy variables the app
// took from the login shell). Any HTTP answer means the host is reachable; a 5xx is a warning.

const NET_HOSTS: [(&str, &str, &str); 6] = [
    ("Models", "api.anthropic.com", "https://api.anthropic.com/"), ("Models", "api.openai.com", "https://api.openai.com/"),
    ("Models", "chatgpt.com", "https://chatgpt.com/"), ("GitHub", "github.com", "https://github.com/"),
    ("GitHub", "api.github.com", "https://api.github.com/"), ("Connectors", "MCP Registry", "https://registry.modelcontextprotocol.io/"),
];

/// ("ok" | "warn" | "fail", what happened) from curl's exit code, its `%{http_code} %{time_total}` and its error.
fn classify(exit: Option<i32>, out: &str, err: &str) -> (&'static str, String) {
    let mut it = out.split_whitespace();
    let (code, secs) = (it.next().and_then(|c| c.parse::<u16>().ok()).unwrap_or(0), it.next().and_then(|t| t.parse::<f64>().ok()).unwrap_or(0.0));
    let why = err.lines().next().unwrap_or("").trim();
    let why = why.split_once(") ").filter(|_| why.starts_with("curl: (")).map_or(why, |(_, w)| w);
    let what = match exit {
        Some(0) => return (if code >= 500 { "warn" } else { "ok" }, format!("HTTP {code} in {} ms", (secs * 1000.0).round())),
        None => "curl could not run".to_string(),
        Some(5 | 6) => "DNS: could not resolve the host".to_string(),
        Some(7) => "refused: could not connect".to_string(),
        Some(28) => "timeout: no answer within 8 s".to_string(),
        Some(35 | 51 | 53 | 54 | 58 | 59 | 60 | 77 | 80 | 83 | 90 | 91) => "TLS: the secure connection failed".to_string(),
        Some(n) => format!("curl error {n}"),
    };
    ("fail", if why.is_empty() { what } else { format!("{what} ({why})") })
}

fn probe_all(hosts: &[(&str, &str, &str)]) -> Vec<Value> {
    let home = &home();
    std::thread::scope(|s| {
        let jobs: Vec<_> = hosts.iter().map(|&(group, host, url)| s.spawn(move || {
            let out = inside("/usr/bin/curl", &["-sS", "-o", "/dev/null", "-w", "%{http_code} %{time_total}", "--max-time", "8", url])
                .stdin(Stdio::null()).no_grants().output();
            let (status, detail) = match &out {
                Ok(o) => classify(o.status.code(), &String::from_utf8_lossy(&o.stdout), &String::from_utf8_lossy(&o.stderr)),
                Err(e) => ("fail", format!("curl could not run ({e})")),
            };
            json!({ "group": group, "host": host, "status": status, "detail": redact(&detail, home) })
        })).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or(Value::Null)).collect()
    })
}

/// Help → Check network: whether each service the agents use answers from this Mac, grouped.
#[tauri::command(async)]
pub fn network_check() -> Vec<Value> {
    probe_all(&NET_HOSTS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glab_row_is_needed_only_when_a_saved_project_is_on_gitlab() {
        let d = std::env::temp_dir().join(format!("practorum-diag-glab-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let repo = |name: &str, url: &str| {
            let r = d.join(name);
            std::fs::create_dir_all(&r).unwrap();
            assert!(Command::new("git").arg("-C").arg(&r).args(["init", "-q"]).status().unwrap().success());
            assert!(Command::new("git").arg("-C").arg(&r).args(["remote", "add", "origin", url]).status().unwrap().success());
            r.to_string_lossy().into_owned()
        };
        let (gh, gl) = (repo("gh", "git@github.com:o/r.git"), repo("gl", "git@gitlab.com:g/p.git"));
        let save = |repos: &[&str]| std::fs::write(d.join("projects.json"), json!({ "projects": repos.iter().map(|r| json!({ "name": "p", "repo": r, "defaults": {} })).collect::<Vec<_>>() }).to_string()).unwrap();
        save(&[&gh]);
        assert_eq!(glab_status(&d), json!({ "installed": false, "signedIn": false, "needed": false }), "a GitHub user is asked nothing");
        save(&[&gh, &gl]);
        assert_eq!(glab_status(&d)["needed"], true);
    }

    #[test]
    #[cfg(unix)]
    fn claude_auth_status_is_read_from_claude_codes_own_sign_in() {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt as _;
        let d = std::env::temp_dir().join(format!("practorum-diag-auth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let bin = d.join("claude");
        std::fs::write(&bin, format!("#!/bin/sh\necho \"$@\" >> '{}'\n[ -e '{}' ] && echo '{{\"loggedIn\": true}}' || echo '{{\"loggedIn\": false}}'\n",
            d.join("argv").display(), d.join("signed").display())).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bin = bin.to_str().unwrap();
        assert!(!claude_signed_in(bin));
        std::fs::write(d.join("signed"), "").unwrap();   // Claude Code's own sign-in, which the app only asks about
        assert!(claude_signed_in(bin));
        assert_eq!(std::fs::read_to_string(d.join("argv")).unwrap(), "auth status --json\nauth status --json\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    #[cfg(unix)]
    fn a_sign_in_check_that_never_answers_is_stopped() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = std::env::temp_dir().join(format!("practorum-diag-hang-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let bin = d.join("cli");
        std::fs::write(&bin, "#!/bin/sh\nsleep 40\necho '{\"loggedIn\": true}'\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (bin, start) = (bin.to_str().unwrap(), std::time::Instant::now());
        assert!(!exit_ok(bin, &["auth", "status"]) && !claude_signed_in(bin));
        assert!(start.elapsed() < std::time::Duration::from_secs(30), "{:?}", start.elapsed());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_old_cli_version_is_reported_below_minimum() {
        assert_eq!(version_of("2.1.346 (Claude Code)"), Some(vec![2, 1, 346]));
        assert_eq!(version_of("codex-cli 0.177.3"), Some(vec![0, 177, 3]));
        assert_eq!(version_of("no digits here"), None);
        assert!(below("1.0.99 (Claude Code)", "2.0.0"));
        assert!(!below("2.0.0 (Claude Code)", "2.0.0"));
        assert!(!below("2.1.346 (Claude Code)", "2.0.0"));
        assert!(below("codex-cli 0.9.1", "0.46.0"), "numbers, not text: 9 < 46");
        assert!(!below("something odd", "2.0.0"), "an unreadable version is not called old");
        assert!(below("codex-cli 0.146.2", MIN_CODEX), "--approve-for-me came in codex 0.147.0");
        let old = cli_version_status("claude", Some("1.0.5 (Claude Code)".into()));
        assert_eq!((old["version"].as_str(), old["min"].as_str(), old["old"].as_bool()), (Some("1.0.5"), Some(MIN_CLAUDE), Some(true)));
        assert_eq!(cli_version_status("codex", None)["old"], false, "not installed: nothing to update");
    }

    #[test]
    fn an_update_streams_each_line_of_stdout_and_stderr_as_it_comes() {
        let mut seen = vec![];
        let argv: Vec<String> = ["/bin/sh", "-c", "echo one; echo two >&2; echo three; exit 3"].iter().map(|s| s.to_string()).collect();
        let (ok, text) = run_lines(&argv, |l| seen.push(l.to_string())).unwrap();
        seen.sort();
        assert_eq!(seen, ["one", "three", "two"], "every line, each on its own");
        assert!(!ok, "the exit code is kept");
        assert!(text.contains("one") && text.contains("two") && text.contains("three"));
        assert!(!run_lines(&["/no/such/program".to_string()], |_| {}).is_ok_and(|(ok, _)| ok));
    }

    #[test]
    fn only_one_cli_update_runs_at_a_time() {
        let first = one_update().unwrap();
        assert!(one_update().unwrap_err().contains("already"), "a second update waits for the first");
        drop(first);
        assert!(one_update().is_ok());
    }

    #[test]
    fn the_update_command_follows_the_install_source() {
        let v = |cli: &str, path: &str| update_argv(cli, Path::new(path)).map(|a| a.join(" "));
        assert_eq!(v("codex", "/opt/homebrew/Cellar/codex/0.177.3/bin/codex").as_deref(), Some("brew upgrade codex"));
        assert_eq!(v("claude", "/opt/homebrew/Caskroom/claude-code/2.1.0/claude").as_deref(), Some("brew upgrade claude-code"));
        assert_eq!(v("codex", "/Users/me/.npm-global/lib/node_modules/@openai/codex/bin/codex.js").as_deref(), Some("npm install -g @openai/codex@latest"));
        assert_eq!(v("claude", "/usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js").as_deref(), Some("claude update"), "claude updates itself");
        assert_eq!(v("claude", "/Users/me/.local/share/claude/versions/2.1.3").as_deref(), Some("claude update"));
        assert_eq!(v("grok", "/Users/me/.grok/downloads/grok-macos-aarch64").as_deref(), Some("grok update"));
        assert_eq!(v("codex", "/Users/me/bin/codex"), None, "installed some other way: no guess");
        assert_eq!(v("git", "/usr/bin/git"), None, "only the agent CLIs");
    }

    #[test]
    fn read_run_flags_an_engine_older_than_the_app() {
        assert!(older_than(Some("0.1.0"), "0.2.0"));
        assert!(!older_than(Some("0.2.0"), "0.2.0"));
        assert!(!older_than(Some("0.3.0"), "0.2.0"));
        assert!(older_than(None, "0.2.0"), "no stamp: an engine from before stamping, so older than the app's");
        assert!(!older_than(None, "not a version"), "the app's own version unreadable: nothing is called older");
        assert!(older_engine_than(&json!({"createdAt": "2026-01-01", "engine": "claude-code"}), "0.1.0"), "a run from before stamping");
        assert!(!older_engine_than(&json!({"engine_version": "0.1.0"}), "0.1.0"));
        assert!(!older_engine_than(&json!({}), "0.1.0"), "no saved file at all: nothing to say");
        let home = std::env::temp_dir().join(format!("practorum-ver-{}", std::process::id()));
        fs::create_dir_all(home.join("practorum")).unwrap();
        fs::write(home.join("practorum/__init__.py"), "\"\"\"doc\"\"\"\n\n__version__ = \"1.2.3\"\n").unwrap();
        assert_eq!(engine_version(&home).as_deref(), Some("1.2.3"));
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(engine_version(&checkout).is_some(), "this checkout's engine has a version");
    }

    #[test]
    #[cfg_attr(windows, ignore = "runs /usr/bin/unzip")]
    fn a_bug_report_says_what_is_in_it_and_has_logs_only_when_picked() {
        let root = std::env::temp_dir().join(format!("practorum-diag-readme-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let zip = bundle(&root, "report", &json!({ "errors": [] }), &[], "/nohome").unwrap();
        let list = Command::new("/usr/bin/unzip").arg("-l").arg(&zip).output().unwrap();
        let list = String::from_utf8_lossy(&list.stdout);
        assert!(list.contains("report/README.txt") && list.contains("report/report.json") && !list.contains(".log"), "{list}");
        let readme = Command::new("/usr/bin/unzip").arg("-p").arg(&zip).arg("report/README.txt").output().unwrap();
        let readme = String::from_utf8_lossy(&readme.stdout);
        assert!(readme.contains("report.json") && readme.contains("Not in it") && readme.contains("chat messages") && readme.contains("No engine logs"), "{readme}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_report_without_picked_logs_has_no_log_lines_or_paths() {
        let root = std::env::temp_dir().join(format!("practorum-diag-nologs-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("engine.log"), "Error: the chat said hello\n").unwrap();
        let picked = report(None, &[("chat-c1.log".into(), root.join("engine.log"))]);
        assert_eq!(picked["errors"].as_array().map(Vec::len), Some(1), "{picked}");
        let r = report(None, &[]);
        assert_eq!(r["errors"], json!([]), "{r}");
        assert_eq!(r["logs"], json!([]), "{r}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn network_results_classify_curl_failures() {
        assert_eq!(classify(Some(6), "000 0.01", "Could not resolve host"), ("fail", "DNS: could not resolve the host (Could not resolve host)".to_string()));
        assert_eq!(classify(Some(7), "000 0.01", "").0, "fail");
        assert!(classify(Some(7), "000 0.01", "").1.starts_with("refused"));
        assert!(classify(Some(28), "000 8.0", "").1.starts_with("timeout"));
        assert!(classify(Some(35), "000 0.2", "").1.starts_with("TLS"));
        assert!(classify(Some(60), "000 0.2", "").1.starts_with("TLS"));
        assert_eq!(classify(Some(0), "401 0.25", "").0, "ok", "any answer means the host is reachable");
        assert_eq!(classify(Some(0), "503 0.25", "").0, "warn");
        assert!(classify(Some(0), "200 0.25", "").1.contains("250 ms"));
    }

    #[test]
    fn a_host_on_a_closed_port_fails_with_the_curl_error() {
        let r = probe_all(&[("Models", "closed", "http://127.0.0.1:9/")]);
        assert_eq!(r[0]["group"], "Models");
        assert_eq!(r[0]["status"], "fail", "{r:?}");
        assert!(r[0]["detail"].as_str().unwrap().starts_with("refused"), "{r:?}");
    }

    #[test]
    fn redaction_takes_out_tokens_keys_emails_and_the_home_folder() {
        let home = "/Users/ann";
        let cases = [
            ("GITHUB_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123456789", "GITHUB_TOKEN=[redacted]"),
            ("Authorization: Bearer abc.def-ghi", "Authorization: Bearer [redacted]"),
            (r#"{"api_key": "plainvalue", "tokens": 12}"#, r#"{"api_key": "[redacted]", "tokens": 12}"#),
            ("using sk-proj-AAAAAAAAAAAAAAAAAAAA now", "using [redacted] now"),
            ("slack xoxb-1234-5678-abcdefgh", "slack [redacted]"),
            ("password = hunter2;", "password = [redacted];"),
            ("mail ann@example.com", "mail [email]"),
            ("/Users/ann/.practorum/chats/c1/engine.log", "~/.practorum/chats/c1/engine.log"),
            ("x eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig y", "x [redacted] y"),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input, home), want, "{input}");
        }
        // what a report needs stays readable
        let keep = "commit 3f2a9c1d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39 failed: exit 1 in run-20261212 (input_tokens: 1200) kit@mk";
        assert_eq!(redact(keep, home), keep);
        assert_eq!(redact("Error: QWxhZGRpbjpvcGVuIHNlc2FtZQ9876543210abcdef", home), "Error: [redacted]", "a long random word");
    }

    #[test]
    fn overlapping_cuts_never_show_part_of_a_secret() {
        let out = redact("API_TOKEN=me@mail.example.com/ZXlKaGJHY2lPaUpJVXpJMU5pSjkxMjM0NTY3OA== done", "/Users/x");
        assert!(!out.contains("ZXlK") && !out.contains("mail.example") && out.ends_with(" done"), "{out}");
    }

    #[test]
    fn redaction_finds_secret_names_as_part_of_a_longer_name() {
        let cases = [
            ("GITHUB_TOKEN=plainvalue123", "GITHUB_TOKEN=[redacted]"),
            ("export MY_API_KEY: abc123", "export MY_API_KEY: [redacted]"),
            ("DB_PASSWORD=hunter2 next", "DB_PASSWORD=[redacted] next"),
            ("PGPASS=x1 SMTP_PASS = y2", "PGPASS=[redacted] SMTP_PASS = [redacted]"),
            (r#"{"stripeSecret": "s3cr3t", "accessToken":"t0k"}"#, r#"{"stripeSecret": "[redacted]", "accessToken":"[redacted]"}"#),
            ("AUTH_HEADER=Basic dXNlcjpwYXNz", "AUTH_HEADER=Basic [redacted]"),
            ("x-api-key: k-1", "x-api-key: [redacted]"),
            ("AWS_SECRET_ACCESS_KEY='wJalrXUt'", "AWS_SECRET_ACCESS_KEY='[redacted]'"),
            ("SESSION_COOKIE: a=1; b=2", "SESSION_COOKIE: [redacted]"),
            ("Cookie: sid=abc; theme=dark\nnext line", "Cookie: [redacted]\nnext line"),
            ("gh auth --token abc123 --with x", "gh auth --token [redacted] --with x"),
            ("curl -H 'Bearer zzz111'", "curl -H 'Bearer [redacted]'"),
            ("my_credential=c; credentials: d", "my_credential=[redacted]; credentials: [redacted]"),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input, "/nohome"), want, "{input}");
        }
        // counts and other words stay
        let keep = r#"{"tokens": 12, "input_tokens": 3, "max_tokens":1024} keyboard layout, monkey patch"#;
        assert_eq!(redact(keep, "/nohome"), keep);
    }

    #[test]
    fn redaction_takes_out_base64_runs_private_keys_and_known_prefixes() {
        let h = "/nohome";
        // base64 with "/" "+" "=" (the word pass cuts at those, so each piece looked short)
        let b64 = "secret is q8Zf/3kP+Wm2xR9d/Tn4Lb7Y+eQ1sVh0==";
        assert_eq!(redact(b64, h), "secret is [redacted]");
        assert_eq!(redact("url-safe: Xq3_Rt9-Lp2Ma7Zk4Wn8Bv1Cy6Hd", h), "url-safe: [redacted]");
        let pem = "before\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\nAAAA\n-----END OPENSSH PRIVATE KEY-----\nafter";
        assert_eq!(redact(pem, h), "before\n[redacted]\nafter");
        let cut_off = "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA\nshort";
        assert_eq!(redact(cut_off, h), "[redacted]", "a block whose end was cut off goes to the end");
        let cert = "-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----";
        assert_eq!(redact(cert, h), cert, "a certificate is public");
        for (secret, word) in [("ghp_", "ghp_aaaaaaaaaaaaaaaaaaaa"), ("gho_", "gho_bbbbbbbbbbbbbbbb"),
            ("github_pat_", "github_pat_11ABCDEFG0123456789"), ("sk-", "sk-abcdefghijklmnop"), ("xoxa-", "xoxa-1234567890"),
            ("xoxp-", "xoxp-1234567890"), ("AKIA", "AKIAIOSFODNN7EXAMPLE"), ("eyJ", "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.abc")] {
            assert_eq!(redact(&format!("x {word} y"), h), "x [redacted] y", "{secret}");
        }
        // paths, URLs and code names with upper case and digits stay readable
        let keep = "~/Projects/app2/src/Main.rs https://github.com/foo/Bar2Baz/pull/123 MyComponent2TestCaseHandler";
        assert_eq!(redact(keep, h), keep);
    }

    /// One made-up sample per shared rule, built from pieces so this file holds no token a scanner would stop on.
    fn samples() -> Vec<(&'static str, String)> {
        let r = |s: &str, n: usize| s.repeat(n);
        vec![
            ("private-key", ["-----BEGIN EC ", "PRIVATE KEY-----"].concat()),
            ("putty-key", ["PuTTY-User-Key-", "File-3: ssh-ed25519"].concat()),
            ("age-key", ["AGE-SECRET-", "KEY-1", &r("Q", 58)].concat()),
            ("aws-access-key", ["AKIA", "Z7QX4MLD2PRT8WNA"].concat()),
            ("aws-secret-key", ["aws_secret_access_key = ", "wJalrXUtnFEMI", "/K7MDENG/bPxRfiCY", "zEXAMPLEK1"].concat()),
            ("github-token", ["ghp", "_", &r("a1B2", 9)].concat()),
            ("github-fine-grained", ["github", "_pat_", &r("A1b2", 16)].concat()),
            ("gitlab-token", ["glpat", "-", &r("x1Y2", 5)].concat()),
            ("slack-token", ["xoxb", "-1234567890-abc"].concat()),
            ("slack-app-token", ["xapp", "-1-A0B1C2D3-1234567890-", &r("ab12", 8)].concat()),
            ("slack-webhook", ["https://hooks.slack.com/services/", "T0ABC1234/B0ABC1234/", &r("xYz9", 6)].concat()),
            ("discord-webhook", ["https://discord.com/api/webhooks/123456789/", &r("aB3_", 16)].concat()),
            ("telegram-bot", ["123456789:AA", &r("bC4d", 8), "e"].concat()),
            ("stripe-key", ["sk_", "live_", &r("a1B2", 6)].concat()),
            ("stripe-webhook", ["whsec", "_", &r("a1B2", 8)].concat()),
            ("square-token", ["sq0atp", "-", &r("a1B2", 6)].concat()),
            ("shopify-token", ["shpat", "_", &r("a1b2", 8)].concat()),
            ("google-api-key", ["AIza", "Sy", &r("a1B2", 8), "c"].concat()),
            ("google-oauth-token", ["ya29", ".", &r("a1B2", 6)].concat()),
            ("google-client-secret", ["GOCSPX", "-", &r("a1B2", 7)].concat()),
            ("gcp-service-account", ["\"private_key_id\": \"", &r("a1b2", 10), "\""].concat()),
            ("azure-storage-key", ["AccountKey=", &r("a1B2", 21), "xy=="].concat()),
            ("twilio-key", ["SK", &r("a1b2", 8)].concat()),
            ("sendgrid-key", ["SG.", &r("a1B2", 5), "c3.", &r("a1B2", 10), "c3d"].concat()),
            ("mailgun-key", ["key", "-", &r("a1b2", 8)].concat()),
            ("mailchimp-key", [&r("a1b2", 8), "-us12"].concat()),
            ("npm-token", ["npm", "_", &r("a1B2", 9)].concat()),
            ("pypi-token", ["pypi-AgEIcHlw", "aS5vcmc", &r("a1B2", 13)].concat()),
            ("rubygems-key", ["rubygems", "_", &r("a1b2", 12)].concat()),
            ("nuget-key", ["oy2", &r("a1b2", 10), "c3d"].concat()),
            ("docker-hub-token", ["dckr", "_pat_", &r("a1B2", 7)].concat()),
            ("digitalocean-token", ["dop", "_v1_", &r("a1b2", 16)].concat()),
            ("linear-key", ["lin", "_api_", &r("a1B2", 10)].concat()),
            ("atlassian-token", ["ATATT3", &r("xF1b", 13)].concat()),
            ("notion-token", ["ntn", "_", &r("a1B2", 10), "c"].concat()),
            ("airtable-token", ["pat", "a1B2a1B2a1B2a1", ".", &r("a1b2", 16)].concat()),
            ("vault-token", ["hvs", ".", &r("a1B2", 7)].concat()),
            ("doppler-token", ["dp.pt", ".", &r("a1B2", 11)].concat()),
            ("databricks-token", ["dapi", &r("a1b2", 8)].concat()),
            ("grafana-token", ["glsa", "_", &r("a1B2", 8), "_a1b2c3d4"].concat()),
            ("newrelic-key", ["NRAK", "-", &r("A1B2", 6), "C3D"].concat()),
            ("sentry-token", ["sntrys", "_", &r("a1B2", 13)].concat()),
            ("postman-key", ["PMAK", "-", &r("a1b2", 6), "-", &r("a1b2", 8), "c3"].concat()),
            ("terraform-token", ["a1B2a1B2a1B2a1", ".atlasv1.", &r("a1B2", 16)].concat()),
            ("pulumi-token", ["pul", "-", &r("a1b2", 10)].concat()),
            ("planetscale-token", ["pscale", "_tkn_", &r("a1B2", 8)].concat()),
            ("flyio-token", ["fo1", "_", &r("a1B2", 10), "c3d"].concat()),
            ("facebook-token", ["EAA", &r("a1B2", 26)].concat()),
            ("sk-key", ["sk", "-proj-", &r("a1B2", 9)].concat()),
            ("jwt", ["eyJ", "hbGciOiJIUzI1NiJ9", ".eyJ", "zdWIiOiIxMjM0In0", ".", &r("a1B2", 4)].concat()),
            ("url-password", ["postgres://app:", "s3cretPw", "@db.example.com/app"].concat()),
            ("basic-auth", ["Authorization: Basic ", "dXNlcjpwYXNzd29yZDEy"].concat()),
            ("bearer-auth", ["Authorization: Bearer ", &r("a1B2", 6)].concat()),
        ]
    }

    #[test]
    fn redaction_covers_every_shared_rule() {
        let rules = crate::secretscan::rules();
        let file: Value = serde_json::from_str(crate::secretscan::RULES_JSON).unwrap();
        assert_eq!(rules.len(), file["rules"].as_array().unwrap().len(), "every rule in the shared file loads");
        assert!(rules.len() >= 50, "about fifty rules");
        let samples = samples();
        for rule in rules {
            let Some((_, line)) = samples.iter().find(|(id, _)| *id == rule.id) else { panic!("give the rule {} a sample", rule.id) };
            let hit = crate::secretscan::scan_line(line).iter().any(|h| h["rule"] == rule.id.as_str());
            assert!(hit, "the rule {} finds its sample", rule.id);
            let c = rule.rx.captures(line).unwrap();
            let secret = c.get(1).or_else(|| c.get(0)).unwrap().as_str();
            let out = redact(&format!("x {line} y"), "/nohome");
            assert!(!out.contains(secret) && out.contains(R), "redact takes out the {} value", rule.id);
        }
    }

    #[test]
    #[cfg_attr(windows, ignore = "runs /usr/bin/unzip")]
    fn a_bug_report_holds_the_logs_without_their_secrets() {
        let root = std::env::temp_dir().join(format!("practorum-diag-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (state, chats) = (root.join("state"), root.join("chats"));
        fs::create_dir_all(chats.join("c1")).unwrap();
        fs::create_dir_all(state.join("automations")).unwrap();
        fs::write(chats.join("c1").join("engine.log"), "start\nError: bad key sk-ant-REALLYSECRET123456789 for ann@example.com\n").unwrap();
        fs::write(state.join("automations").join("webhooks.log"), "ok\nTraceback: token=abcSECRET\n").unwrap();
        let logs = log_files(&state, &chats);
        let names: Vec<&str> = logs.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["automations-webhooks.log", "chat-c1.log"]);
        let errs = recent_errors(&logs, "/nohome", 30);
        let text = serde_json::to_string(&errs).unwrap();
        assert!(errs.len() == 2 && !text.contains("SECRET") && !text.contains("ann@"), "{text}");
        let zip = bundle(&root, "report", &json!({ "errors": errs, "path": "/x/sk-ant-REALLYSECRET123456789" }), &logs, "/nohome").unwrap();
        assert!(zip.is_file() && !root.join("report").exists(), "only the zip is left");
        let out = Command::new("/usr/bin/unzip").arg("-p").arg(&zip).output().unwrap();
        let all = String::from_utf8_lossy(&out.stdout);
        assert!(all.contains("Error: bad key [redacted]") && all.contains("Traceback: token=[redacted]"), "{all}");
        assert!(!all.contains("SECRET") && !all.contains("ann@example.com"), "{all}");
        let _ = fs::remove_dir_all(root);
    }
}
