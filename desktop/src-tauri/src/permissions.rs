//! What the user allowed for good, in the app's state folder (`~/.practorum`):
//! - chat-permissions.json  {"rules": [{"tool", "pattern"}]}: tool calls a chat's agent may make without asking
//!   (practorum/ask_mcp.py reads it, with a chat's own `<chat>/permissions.json`, and matches the patterns).
//!   Not `permissions.json`: that one holds the allow/ask/block lists for builds (run_settings.rs).
//! - trusted.json      {"<folder>": true | false}: folders whose own agent settings (hooks, MCP servers) may load.
//!   An undecided folder is asked about first; an untrusted one gets chats that load only the user's settings,
//!   and no runs.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::{chat_dir, chats_root, read_json, state_dir};

/// The error a chat or run start returns for a folder nobody decided on yet; the app asks, then tries again.
pub(crate) const ASK: &str = "trust-needed:";
const PATTERN_CAP: usize = 2000;
const CHAT_RULES: &str = "chat-permissions.json";
/// Programs that run code the project defines, or other commands: a wildcard rule for them is refused (and
/// practorum/ask_mcp.py never lets one match). Keep in step with RUNNERS there (a Python test compares them).
const RUNNERS: &[&str] = &[
    ".", "ant", "awk", "bash", "builtin", "bun", "bundle", "bunx", "cargo", "command", "composer", "csh", "dash",
    "deno", "doas", "docker", "docker-compose", "dotnet", "emacs", "env", "eval", "exec", "fish", "gawk", "gem",
    "gmake", "go", "gradle", "gradlew", "java", "just", "ksh", "kubectl", "make", "mvn", "mvnw", "nice", "node",
    "nohup", "nox", "npm", "npx", "osascript", "parallel", "perl", "php", "pip", "pip3", "pipenv", "pipx", "pnpm",
    "pnpx", "podman", "poetry", "pytest", "python", "python2", "python3", "rake", "ruby", "rustc", "sbt", "sed",
    "sh", "source", "sudo", "swift", "tcsh", "time", "timeout", "tox", "ts-node", "tsx", "uv", "uvx", "vi", "vim",
    "watch", "xargs", "xcodebuild", "yarn", "zsh",
];

/// Write `v` to `p` in one rename (a cut file would read as `{}`: rules, hooks and switches gone), through a temp name
/// of its own, so two writers never mix their bytes.
pub(crate) fn write_json(p: &Path, v: &Value) -> Result<(), String> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = p.with_extension(format!("json.{}-{n}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_string_pretty(v).unwrap())
        .and_then(|_| fs::rename(&tmp, p))
        .map_err(|e| e.to_string())
}

// ---------- rules ----------
fn rules_in(file: &Path) -> Vec<Value> {
    read_json(file).and_then(|v| v.get("rules").and_then(Value::as_array).cloned()).unwrap_or_default()
        .into_iter().filter(|r| r.get("tool").and_then(Value::as_str).is_some()).collect()
}

/// A tool name as the agent CLI gives it: `Bash`, `Edit`, `mcp__server__tool`.
fn valid_tool(t: &str) -> bool {
    (1..=128).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

/// Why a pattern is too broad to save, if it is: `*` alone, a `..`, or for Bash a wildcard in place of the program or
/// for a program that runs any code (`bash *`, `npx *`). The same test as `too_broad` in practorum/ask_mcp.py.
fn too_broad(tool: &str, pattern: &str) -> Option<String> {
    let p = pattern.trim();
    if p == "*" {
        return Some("a rule for anything at all".into());
    }
    if p.contains("..") {
        return Some("a pattern with ..".into());
    }
    if tool == "Bash" && p.contains('*') {
        let prog = p.split_whitespace().next().unwrap_or("");
        if prog.contains('*') {
            return Some("a wildcard in place of the program".into());
        }
        if RUNNERS.contains(&prog) || prog.contains('/') || prog.contains('=') {
            return Some(format!("a wildcard for {prog}, which runs any code"));
        }
    }
    None
}

/// `bind`: for an MCP tool, the hash of its server config the approval was given for (practorum/ask_mcp.py
/// `server_hash`); kept only when it looks like one, so a rule cannot claim a config by accident.
fn add_in(file: &Path, tool: &str, pattern: &str, bind: Option<&str>) -> Result<(), String> {
    if !valid_tool(tool) {
        return Err("not a tool name".into());
    }
    if pattern.chars().count() > PATTERN_CAP || pattern.contains('\0') {
        return Err("the pattern is too long".into());
    }
    if let Some(why) = too_broad(tool, pattern) {
        return Err(format!("too broad to save ({why}): name the exact command or file"));
    }
    let mut rule = json!({ "tool": tool, "pattern": pattern });
    if let Some(b) = bind.filter(|b| b.len() == 64 && b.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))) {
        rule["bind"] = json!(b);
    }
    // one rule per tool and pattern: a new approval replaces the old one (and its bind)
    let mut rules: Vec<Value> = rules_in(file).into_iter().filter(|r| !same_rule(r, tool, pattern)).collect();
    rules.push(rule);
    write_json(file, &json!({ "rules": rules }))
}

fn same_rule(r: &Value, tool: &str, pattern: &str) -> bool {
    r["tool"] == tool && r["pattern"] == pattern
}

fn remove_in(file: &Path, tool: &str, pattern: &str) -> Result<Vec<Value>, String> {
    let rules: Vec<Value> = rules_in(file).into_iter().filter(|r| !same_rule(r, tool, pattern)).collect();
    write_json(file, &json!({ "rules": rules }))?;
    Ok(rules)
}

#[tauri::command]
pub fn list_permission_rules() -> Vec<Value> {
    rules_in(&state_dir().join(CHAT_RULES))
}

/// Save a rule: for good (no `chat`), or for one chat only (in that chat's folder).
#[tauri::command]
pub fn add_permission_rule(tool: String, pattern: String, chat: Option<String>, bind: Option<String>) -> Result<(), String> {
    let file = match chat.filter(|c| !c.is_empty()) {
        Some(c) => chat_dir(&chats_root(), &c).and_then(|d| if d.is_dir() { Ok(d) } else { Err("no such chat".into()) })?
            .join("permissions.json"),
        None => state_dir().join(CHAT_RULES),
    };
    add_in(&file, &tool, &pattern, bind.as_deref())
}

#[tauri::command]
pub fn remove_permission_rule(tool: String, pattern: String) -> Result<Vec<Value>, String> {
    remove_in(&state_dir().join(CHAT_RULES), &tool, &pattern)
}

// ---------- trusted folders ----------
fn folders_in(state: &Path) -> Map<String, Value> {
    read_json(&state.join("trusted.json")).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// The decision for `folder`: the one recorded for it or for the nearest folder above it (a worktree under
/// `<repo>/.practorum` follows its repo). None: nobody decided yet, or the folder is gone.
/// Whether the user trusts `dir` (or a folder it is inside). A pull request's checkout (`.practorum/pr-<n>`) never is:
/// it holds someone else's files, which the repo's own config (a tracked hooks folder) could run.
pub(crate) fn trusted(state: &Path, dir: &Path) -> bool {
    !pr_checkout(dir) && trust_in(state, &dir.to_string_lossy()) == Some(true)
}

/// A pull request's checkout (`.practorum/pr-<n>`, or a folder inside one).
fn pr_checkout(dir: &Path) -> bool {
    let parts: Vec<String> = dir.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    parts.windows(2).any(|w| w[0] == ".practorum" && w[1].strip_prefix("pr-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

/// For one agent call in `dir` (a walkthrough, PR text, guidelines, QA): whether it must run as untrusted, as a chat
/// turn there would. Err(ASK…): nobody decided on the folder yet, so ask first. A pull request's checkout always is.
pub(crate) fn agent_untrusted_in(state: &Path, dir: &Path) -> Result<bool, String> {
    chat_untrusted_in(state, &dir.to_string_lossy(), pr_checkout(dir))
}

fn trust_in(state: &Path, folder: &str) -> Option<bool> {
    let real = Path::new(folder).canonicalize().ok()?;
    if pr_checkout(&real) {
        return Some(false);   // someone else's files, whatever its repo's decision (chats, runs and agent calls alike)
    }
    folders_in(state).iter()
        .filter(|(k, v)| v.is_boolean() && real.starts_with(k))
        .max_by_key(|(k, _)| k.len())
        .and_then(|(_, v)| v.as_bool())
}

pub(crate) fn set_trust_in(state: &Path, folder: &str, trusted: Option<bool>) -> Result<(), String> {
    let real: PathBuf = Path::new(folder).canonicalize().ok().filter(|p| p.is_dir()).ok_or("no such folder")?;
    let key = real.to_string_lossy().into_owned();
    let mut all = folders_in(state);
    match trusted {
        Some(t) => all.insert(key, json!(t)),
        None => all.remove(&key),
    };
    write_json(&state.join("trusted.json"), &Value::Object(all))
}

/// For a chat about to start a turn in `folder`: whether it must run as untrusted. Err(ASK…): ask first.
pub(crate) fn chat_untrusted_in(state: &Path, folder: &str, already: bool) -> Result<bool, String> {
    if folder.is_empty() || already {
        return Ok(already);
    }
    match trust_in(state, folder) {
        Some(t) => Ok(!t),
        None => Err(format!("{ASK}{folder}")),
    }
}

/// A run starts only in a trusted folder. Err(ASK…): ask first.
pub(crate) fn require_trusted_in(state: &Path, folder: &str) -> Result<(), String> {
    match trust_in(state, folder) {
        Some(true) => Ok(()),
        Some(false) => Err("this folder is not trusted, so no run starts in it (Settings > Permissions)".into()),
        None => Err(format!("{ASK}{folder}")),
    }
}

/// Refusal for a folder the app does not know (the UI translates it: lib/errors.ts).
pub(crate) const UNKNOWN_FOLDER: &str = "Practorum does not work in a folder it does not know";

/// Folders come from the webview, so a command reads, writes or runs only in one the app already knows, or inside one:
/// a saved project (its `.practorum` worktrees and runs too), a folder trust was decided for, a run the app started, a
/// chat's folder or worktree, and the app's own copies (a chat's attachments and pictures, a track's shared files).
/// An empty folder passes: each command already turns that down, or reads it as "none".
#[cfg(not(test))]
pub(crate) fn known(dir: &str) -> Result<(), String> {
    known_in(&state_dir(), &chats_root(), dir)
}

/// Tests: their temp folders stand for the known ones (known_in is tested on its own), and the user's state is never read.
#[cfg(test)]
pub(crate) fn known(dir: &str) -> Result<(), String> {
    let tmp = std::env::temp_dir().canonicalize().map_err(|e| e.to_string())?;
    if dir.is_empty() || Path::new(dir).canonicalize().is_ok_and(|p| p.starts_with(&tmp)) { Ok(()) } else { Err(format!("{UNKNOWN_FOLDER}: {dir}")) }
}

pub(crate) fn known_in(state: &Path, chats: &Path, dir: &str) -> Result<(), String> {
    if dir.is_empty() {
        return Ok(());
    }
    let real = Path::new(dir).canonicalize().map_err(|_| format!("folder not found: {dir}"))?;
    let under = |root: &Path| root.is_absolute() && root.canonicalize().is_ok_and(|r| real.starts_with(r));
    // `<base>/<id>/<sub>…`: only those folders of the app's own, never a chat's meta or permissions beside them
    let own = |base: &Path, subs: &[&str]| base.canonicalize().ok()
        .and_then(|b| real.strip_prefix(b).ok().and_then(|r| r.components().nth(1)).map(|c| subs.iter().any(|s| c.as_os_str() == *s)))
        .unwrap_or(false);
    let chat_folder = || fs::read_dir(chats).into_iter().flatten().flatten().any(|e| {
        let m = read_json(&e.path().join("meta.json")).unwrap_or_default();
        ["cwd", "worktree"].iter().any(|k| m[k].as_str().is_some_and(|c| under(Path::new(c))))
    });
    let found = crate::projects::load_or_empty(state).iter().any(|p| p["repo"].as_str().is_some_and(|r| under(Path::new(r))))
        || folders_in(state).keys().any(|k| under(Path::new(k)))
        || crate::own_runs(state).iter().any(|r| under(r))
        || own(chats, &["attachments", "images"]) || own(&crate::tracks::root(state), &["files"])
        || chat_folder();
    if found { Ok(()) } else { Err(format!("{UNKNOWN_FOLDER}: {dir}")) }
}

#[tauri::command]
pub fn list_trusted_folders() -> Value {
    Value::Object(folders_in(&state_dir()))
}

/// Refusal for a folder that would become known (a new project or chat folder) without the core's own folder picker.
pub(crate) const NOT_PICKED: &str = "Practorum takes a new folder only from its own folder picker";
/// Refusal for the whole disk as a project or chat folder.
pub(crate) const ROOT_FOLDER: &str = "Practorum does not work in the whole disk";

/// The folders the user picked in the core's own folder picker since the app started (real paths).
static PICKED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// The native folder picker, for a new project or chat folder: the folder picked becomes one the app may take
/// (new_folder) until it quits. None when the user cancels.
#[tauri::command(async)]
pub fn pick_folder(app: tauri::AppHandle, title: Option<String>) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let mut d = app.dialog().file();
    if let Some(t) = title.filter(|t| !t.trim().is_empty() && t.len() <= 200) { d = d.set_title(t) }
    let Some(dir) = d.blocking_pick_folder() else { return Ok(None) };
    let real = dir.into_path().map_err(|e| e.to_string())?.canonicalize().map_err(|e| e.to_string())?;
    PICKED.lock().unwrap_or_else(|e| e.into_inner()).push(real.clone());
    Ok(Some(real.to_string_lossy().into_owned()))
}

/// A folder about to become a project's or a chat's (and so known): one the app knows already, or one the user picked
/// in the core's folder picker. Never the whole disk, and the home folder only when picked. Empty: no folder.
pub(crate) fn new_folder(dir: &str) -> Result<String, String> {
    let picked = PICKED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let real = new_folder_with(dir, &picked, Path::new(&std::env::var("HOME").unwrap_or_default()), known)?;
    crate::wsl::in_default_distro(&real)?;
    Ok(real)
}

/// Returns the folder as resolved when it was checked, the one to keep (a link changed later changes nothing).
fn new_folder_with(dir: &str, picked: &[PathBuf], home: &Path, known: impl Fn(&str) -> Result<(), String>) -> Result<String, String> {
    if dir.is_empty() {
        return Ok(String::new());
    }
    let real = Path::new(dir).canonicalize().map_err(|_| format!("folder not found: {dir}"))?;
    if real.parent().is_none() {
        return Err(format!("{ROOT_FOLDER}: {dir}"));
    }
    if picked.contains(&real) {
        return Ok(real.to_string_lossy().into_owned());
    }
    if home.canonicalize().is_ok_and(|h| h == real) || known(&real.to_string_lossy()).is_err() {
        return Err(format!("{NOT_PICKED}: {dir}"));
    }
    Ok(real.to_string_lossy().into_owned())
}

/// What `new` has that `old` has not, once each, in order: the commands or rules a save would add.
pub(crate) fn added(old: &[String], new: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in new {
        if !old.contains(n) && !out.contains(n) {
            out.push(n.clone());
        }
    }
    out
}

/// The native question before commands the user has not seen yet are saved (hooks, services, worktree setup, allow
/// rules, a key helper): title, text and button, then the new ones.
pub(crate) fn confirm_new(app: &tauri::AppHandle, en: [&str; 3], new: &[String]) -> bool {
    let text = format!("{}\n\n{}", en[1], new.join("\n"));
    ask_native(app, en[0], &text, en[2], None) == Some(true)
}

/// The user's answer to a question the core asks in a native dialog, which no page can answer for them: Some(true) the
/// `yes` button, Some(false) the `no` one (when given), None Cancel. The commands take it as a closure (`ask`), so a
/// test answers instead.
pub(crate) fn ask_native(app: &tauri::AppHandle, title: &str, text: &str, yes: &str, no: Option<&str>) -> Option<bool> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult};
    let cancel = "Cancel".to_string();
    let buttons = match no {
        Some(no) => MessageDialogButtons::YesNoCancelCustom(yes.into(), no.into(), cancel),
        None => MessageDialogButtons::OkCancelCustom(yes.into(), cancel),
    };
    seen(|| match app.dialog().message(text).title(title).kind(MessageDialogKind::Warning).buttons(buttons.clone()).blocking_show_with_result() {
        MessageDialogResult::Yes | MessageDialogResult::Ok => Some(true),
        MessageDialogResult::No => Some(false),
        MessageDialogResult::Custom(b) if b == yes => Some(true),
        MessageDialogResult::Custom(b) if no == Some(b.as_str()) => Some(false),
        _ => None,
    })
}

/// A yes in the first half second was an Enter or a click meant for something else: the dialog shows once more. Enter presses its
/// first button, the yes, and the library cannot make Cancel that one.
fn seen(mut show: impl FnMut() -> Option<bool>) -> Option<bool> {
    loop {
        let since = std::time::Instant::now();
        let said = show();
        if said != Some(true) || since.elapsed() >= std::time::Duration::from_millis(500) { return said }
    }
}

/// The trust question (the texts the page's own dialog had): title, text, Trust, Don't trust.
fn trust_question(folder: &str, run: bool) -> [String; 4] {
    let note = if run { "Runs start only in a trusted folder." } else {
        "If you keep it restricted, Claude Code chats here load only your own settings, and Codex chats do not start."
    };
    let name = Path::new(folder).file_name().map_or(folder.into(), |n| n.to_string_lossy());
    [format!("Let agents work in “{name}”?"),
     format!("{folder}\n\nAgents will read its files and run its code. The folder's own agent settings load too, and those can run commands. Say yes only if you know where the folder comes from.\n\n{note} Change it later in Settings › Permissions."),
     "Trust folder".into(), "Keep restricted".into()]
}

/// The folder's own decision as saved (not one it inherits from a folder above it).
fn own_decision(state: &Path, folder: &str) -> Option<bool> {
    let real = Path::new(folder).canonicalize().ok()?;
    folders_in(state).get(&*real.to_string_lossy()).and_then(Value::as_bool)
}

/// Trust a folder, mark it untrusted, or (None) forget the decision. Trusting a folder not trusted yet is the user's
/// answer to `ask`: Trust, Don't trust (saved as untrusted) or Cancel (nothing changes). Returns the folder's own
/// decision as saved now.
fn decide_trust_in(state: &Path, folder: &str, trusted: Option<bool>, ask: impl FnOnce() -> Option<bool>) -> Result<Option<bool>, String> {
    // forgetting the folder's own decision leaves it the one of the folder above: asked for too when that trusts it
    let after = match trusted {
        None => Path::new(folder).canonicalize().ok().and_then(|r| r.parent().and_then(|p| trust_in(state, &p.to_string_lossy()))),
        t => t,
    };
    let decision = if after == Some(true) && trust_in(state, folder) != Some(true) {
        match ask() {
            None => return Ok(own_decision(state, folder)),
            Some(true) => trusted,   // trust it, or forget its own decision as asked
            Some(false) => Some(false),
        }
    } else {
        trusted
    };
    set_trust_in(state, folder, decision)?;
    Ok(own_decision(state, folder))
}

/// The page's trust question is this native one, so a page cannot trust a folder without the user (`run`: the question
/// is about runs). Only a folder the app knows.
#[tauri::command(async)]
pub fn set_folder_trust(app: tauri::AppHandle, folder: String, trusted: Option<bool>, run: Option<bool>) -> Result<Option<bool>, String> {
    known(&folder)?;
    decide_trust_in(&state_dir(), &folder, trusted, || {
        let [title, text, yes, no] = trust_question(&folder, run == Some(true));
        ask_native(&app, &title, &text, &yes, Some(&no))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("practorum-perm-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    #[test]
    fn a_pull_request_checkout_inside_a_trusted_repo_is_not_trusted() {
        let (state, repo) = (tmp("trust-state"), tmp("trust-repo"));
        fs::create_dir_all(repo.join(".practorum/pr-12/src")).unwrap();
        fs::create_dir_all(repo.join(".practorum/chat-x")).unwrap();
        set_trust_in(&state, &repo.to_string_lossy(), Some(true)).unwrap();
        assert!(trusted(&state, &repo));
        assert!(trusted(&state, &repo.join(".practorum/chat-x")), "the app's own worktree of a trusted repo");
        assert!(!trusted(&state, &repo.join(".practorum/pr-12")), "someone else's pull request");
        assert!(!trusted(&state, &repo.join(".practorum/pr-12/src")));
    }

    #[test]
    fn an_agent_call_asks_first_and_runs_untrusted_where_a_chat_would() {
        let (state, repo) = (tmp("agent-state"), tmp("agent-repo"));
        fs::create_dir_all(repo.join(".practorum/pr-3")).unwrap();
        assert!(agent_untrusted_in(&state, &repo).unwrap_err().starts_with(ASK), "undecided: ask first");
        assert_eq!(agent_untrusted_in(&state, &repo.join(".practorum/pr-3")), Ok(true), "someone else's checkout: no question");
        set_trust_in(&state, &repo.to_string_lossy(), Some(false)).unwrap();
        assert_eq!(agent_untrusted_in(&state, &repo), Ok(true));
        set_trust_in(&state, &repo.to_string_lossy(), Some(true)).unwrap();
        assert_eq!(agent_untrusted_in(&state, &repo), Ok(false));
        assert_eq!(agent_untrusted_in(&state, &repo.join(".practorum/pr-3")), Ok(true), "a trusted repo's PR checkout stays untrusted");
    }

    #[test]
    fn a_yes_that_comes_at_once_is_asked_again() {
        let ask = |says: &[(u64, Option<bool>)]| {
            let mut left = says.iter();
            let said = seen(|| { let (ms, said) = *left.next().unwrap(); std::thread::sleep(std::time::Duration::from_millis(ms)); said });
            (said, says.len() - left.len())
        };
        assert_eq!(ask(&[(0, Some(true)), (20, Some(true)), (510, Some(true)), (0, None)]), (Some(true), 3));
        assert_eq!((ask(&[(0, Some(true)), (0, None)]), ask(&[(0, Some(false))]), ask(&[(0, None)])), ((None, 2), (Some(false), 1), (None, 1)), "a no counts at once");
    }

    #[test]
    fn trusting_a_folder_is_the_users_answer_to_the_native_question() {
        let (state, repo) = (tmp("decide-state"), tmp("decide-repo"));
        let f = repo.to_string_lossy().into_owned();
        let never = || -> Option<bool> { panic!("no question here") };
        assert_eq!(decide_trust_in(&state, &f, Some(true), || None), Ok(None), "Cancel: nothing saved");
        assert_eq!(decide_trust_in(&state, &f, Some(true), || Some(false)), Ok(Some(false)), "Don't trust");
        assert_eq!(decide_trust_in(&state, &f, Some(true), || None), Ok(Some(false)), "Cancel keeps the decision there was");
        assert_eq!(decide_trust_in(&state, &f, Some(true), || Some(true)), Ok(Some(true)), "Trust");
        assert!(trusted(&state, &repo));
        assert_eq!(decide_trust_in(&state, &f, Some(true), never), Ok(Some(true)), "trusted already: no question");
        assert_eq!(decide_trust_in(&state, &f, Some(false), never), Ok(Some(false)), "no longer trusted: no question");
        assert_eq!(decide_trust_in(&state, &f, None, never), Ok(None), "forgotten: no question");
        fs::create_dir_all(repo.join("sub")).unwrap();
        decide_trust_in(&state, &f, Some(true), || Some(true)).unwrap();
        assert_eq!(decide_trust_in(&state, &repo.join("sub").to_string_lossy(), Some(true), never), Ok(Some(true)), "inside a trusted folder");
        // forgetting a folder's own "not trusted" under a trusted folder trusts it: asked too
        let sub = repo.join("sub").to_string_lossy().into_owned();
        assert_eq!(decide_trust_in(&state, &sub, Some(false), never), Ok(Some(false)));
        assert_eq!(decide_trust_in(&state, &sub, None, || None), Ok(Some(false)), "Cancel: it stays untrusted");
        assert_eq!(decide_trust_in(&state, &sub, None, || Some(false)), Ok(Some(false)), "Don't trust");
        assert!(!trusted(&state, &repo.join("sub")));
        assert_eq!(decide_trust_in(&state, &sub, None, || Some(true)), Ok(None), "Trust: forgotten, it follows the folder above");
        assert!(trusted(&state, &repo.join("sub")));
    }

    #[test]
    #[cfg(unix)]
    fn a_new_folder_comes_from_the_core_picker_or_is_known_already() {
        let (known_dir, picked_dir, stranger, home) = (tmp("new-known"), tmp("new-picked"), tmp("new-stranger"), tmp("new-home"));
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let is_known = |d: &str| if Path::new(d).canonicalize().ok() == Some(known_dir.clone()) || Path::new(d).canonicalize().ok() == Some(home.clone()) { Ok(()) } else { Err(UNKNOWN_FOLDER.to_string()) };
        let check = |d: &str, picked: &[PathBuf]| new_folder_with(d, picked, &home, is_known);
        let ok = |r: Result<String, String>| r.map(|_| ());
        assert_eq!(check("", &[]), Ok(String::new()), "no folder");
        assert_eq!(ok(check(&s(&known_dir), &[])), Ok(()), "a folder the app knows");
        assert!(check(&s(&stranger), &[]).unwrap_err().starts_with(NOT_PICKED), "a pick that was never shown");
        assert_eq!(ok(check(&s(&picked_dir), std::slice::from_ref(&picked_dir))), Ok(()), "picked in the core's picker");
        let link = tmp("new-link").join("to-picked");
        std::os::unix::fs::symlink(&picked_dir, &link).unwrap();
        assert_eq!(check(&s(&link), std::slice::from_ref(&picked_dir)), Ok(s(&picked_dir.canonicalize().unwrap())),
                   "the folder as it was resolved is the one kept, not a link that could point elsewhere later");
        assert!(check(&s(&picked_dir.join("..")), std::slice::from_ref(&picked_dir)).is_err(), "only the folder picked");
        assert!(check(&s(&home), &[]).unwrap_err().starts_with(NOT_PICKED), "home: only when picked, even if known");
        assert_eq!(ok(check(&s(&home), std::slice::from_ref(&home))), Ok(()));
        let root = PathBuf::from("/");
        assert!(check("/", std::slice::from_ref(&root)).unwrap_err().starts_with(ROOT_FOLDER), "never the whole disk, picked or not");
        let up = if cfg!(target_os = "macos") { "/private/.." } else { "/tmp/.." };   // /tmp is /private/tmp on macOS
        assert!(check(up, &[]).unwrap_err().starts_with(ROOT_FOLDER));
        assert_eq!(added(&["a".into(), "b".into()], &["b".into(), "c".into(), "c".into(), "a".into()]), vec!["c".to_string()]);
    }

    #[test]
    #[cfg(unix)]
    fn a_command_works_only_in_a_folder_the_app_knows() {
        let (state, chats) = (tmp("known-state"), tmp("known-chats"));
        let [project, trusted, run_repo, chat_cwd, wt_repo, stranger] =
            ["project", "trusted", "run-repo", "chat-cwd", "wt-repo", "stranger"].map(|n| tmp(&format!("known-{n}")));
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let known = |p: &Path| known_in(&state, &chats, &s(p));
        let refused = |p: &Path| known(p).is_err_and(|e| e.starts_with(UNKNOWN_FOLDER));
        assert!(refused(&project) && refused(&stranger), "nothing is known yet");
        assert_eq!(known_in(&state, &chats, ""), Ok(()), "no folder: the command's own check turns it down");
        assert!(known(&stranger.join("gone")).unwrap_err().starts_with("folder not found"));

        fs::create_dir_all(project.join(".practorum/run-1/evidence")).unwrap();
        write_json(&state.join("projects.json"), &json!({"projects": [{"name": "p", "repo": s(&project)}]})).unwrap();
        assert_eq!(known(&project), Ok(()), "a saved project");
        assert_eq!(known(&project.join(".practorum/run-1/evidence")), Ok(()), "and its run folders");
        set_trust_in(&state, &s(&trusted), Some(false)).unwrap();
        assert_eq!(known(&trusted), Ok(()), "a folder trust was decided for, either way");
        fs::create_dir_all(run_repo.join(".practorum/run-2")).unwrap();
        fs::write(state.join("own-runs.txt"), format!("{}\t{{}}\n", s(&run_repo.join(".practorum/run-2")))).unwrap();
        assert_eq!(known(&run_repo.join(".practorum/run-2")), Ok(()), "a run the app started");
        assert!(refused(&run_repo), "but not the rest of its repo");

        fs::create_dir_all(chats.join("0a/attachments")).unwrap();
        fs::create_dir_all(wt_repo.join(".practorum/chat-0b/src")).unwrap();
        write_json(&chats.join("0a/meta.json"), &json!({"cwd": s(&chat_cwd)})).unwrap();
        write_json(&chats.join("0b/meta.json"), &json!({"cwd": s(&wt_repo.join(".practorum/chat-0b/src")), "worktree": s(&wt_repo.join(".practorum/chat-0b"))})).unwrap();
        assert_eq!(known(&chat_cwd), Ok(()), "a chat's folder");
        assert_eq!(known(&wt_repo.join(".practorum/chat-0b")), Ok(()), "a chat's worktree");
        assert!(refused(&wt_repo), "not the repo the worktree is in");
        assert_eq!(known(&chats.join("0a/attachments")), Ok(()), "the copies of a chat's attachments");
        assert!(refused(&chats.join("0a")) && refused(&chats), "never a chat's own meta and permissions");
        fs::create_dir_all(state.join("tracks/0c/files")).unwrap();
        assert_eq!(known(&state.join("tracks/0c/files")), Ok(()), "a track's shared files");
        assert!(refused(&state.join("tracks/0c")) && refused(&state), "not the rest of the state");

        symlink(&stranger, project.join("out")).unwrap();
        assert!(refused(&project.join("out")), "a link inside a project that leads out of it");
        assert!(refused(&stranger));
    }

    #[test]
    fn rules_are_added_once_and_removed() {
        let d = tmp("rules");
        let f = d.join("permissions.json");
        assert!(rules_in(&f).is_empty());
        add_in(&f, "Bash", "git status *", None).unwrap();
        add_in(&f, "Bash", "git status *", None).unwrap();
        add_in(&f, "mcp__gh__list", "", None).unwrap();
        assert_eq!(rules_in(&f), vec![json!({"tool": "Bash", "pattern": "git status *"}), json!({"tool": "mcp__gh__list", "pattern": ""})]);
        assert_eq!(remove_in(&f, "Bash", "git status *").unwrap(), vec![json!({"tool": "mcp__gh__list", "pattern": ""})]);
        for bad in ["", "a b", "../x", "x;y"] {
            assert!(add_in(&f, bad, "*", None).is_err(), "{bad}");
        }
        assert!(add_in(&f, "Bash", &"x".repeat(PATTERN_CAP + 1), None).is_err());
        for (tool, broad) in [("Bash", "*"), ("Read", " * "), ("Bash", "bash *"), ("Bash", "python3 -c *"), ("Bash", "npx *"),
                              ("Bash", "npm run *"), ("Bash", "* --help"), ("Bash", "./*"), ("Edit", "/repo/../*"), ("Bash", "cat ../x")] {
            assert!(add_in(&f, tool, broad, None).unwrap_err().contains("too broad"), "{tool} {broad}");
        }
        add_in(&f, "Bash", "npm test", None).unwrap(); // an exact runner command is fine
        add_in(&f, "Edit", "/repo/src/*", None).unwrap();
        remove_in(&f, "Bash", "npm test").unwrap();
        remove_in(&f, "Edit", "/repo/src/*").unwrap();
        fs::write(&f, r#"{"rules": [1, {"pattern": "x"}, {"tool": "Read", "pattern": "*"}]}"#).unwrap();
        assert_eq!(rules_in(&f), vec![json!({"tool": "Read", "pattern": "*"})]);
    }

    #[test]
    fn add_keeps_a_valid_bind_and_drops_a_bad_one() {
        let d = tmp("bind");
        let f = d.join("permissions.json");
        let h = "a".repeat(64);
        add_in(&f, "mcp__gh__list", "", Some(&h)).unwrap();
        assert_eq!(rules_in(&f), vec![json!({"tool": "mcp__gh__list", "pattern": "", "bind": h})]);
        let h2 = "b".repeat(64);
        add_in(&f, "mcp__gh__list", "", Some(&h2)).unwrap();
        assert_eq!(rules_in(&f), vec![json!({"tool": "mcp__gh__list", "pattern": "", "bind": h2})], "a new approval replaces the old one");
        add_in(&f, "mcp__gh__get", "", Some("nope")).unwrap();
        assert_eq!(rules_in(&f)[1], json!({"tool": "mcp__gh__get", "pattern": ""}), "a bad bind is not stored");
        assert_eq!(remove_in(&f, "mcp__gh__list", "").unwrap(), vec![json!({"tool": "mcp__gh__get", "pattern": ""})], "removal ignores the bind");
    }

    #[test]
    fn the_nearest_decision_wins_and_undecided_folders_are_asked_about() {
        let d = tmp("trust");
        let state = d.join("state");
        for p in ["repo/.practorum/chat-1", "repo/vendor", "other"] {
            fs::create_dir_all(d.join(p)).unwrap();
        }
        let s = |p: &str| d.join(p).to_string_lossy().into_owned();
        assert_eq!(trust_in(&state, &s("repo")), None);
        assert!(chat_untrusted_in(&state, &s("repo"), false).unwrap_err().starts_with(ASK));
        assert!(require_trusted_in(&state, &s("repo")).unwrap_err().starts_with(ASK));
        set_trust_in(&state, &s("repo"), Some(true)).unwrap();
        set_trust_in(&state, &s("repo/vendor"), Some(false)).unwrap();
        assert_eq!(trust_in(&state, &s("repo/.practorum/chat-1")), Some(true));
        assert_eq!(trust_in(&state, &s("repo/vendor")), Some(false));
        assert_eq!(trust_in(&state, &s("other")), None);
        assert_eq!(chat_untrusted_in(&state, &s("repo"), false), Ok(false));
        assert_eq!(chat_untrusted_in(&state, &s("repo/vendor"), false), Ok(true));
        assert_eq!(chat_untrusted_in(&state, &s("other"), true), Ok(true), "a PR checkout stays untrusted");
        fs::create_dir_all(d.join("repo/.practorum/pr-7/src")).unwrap();
        for p in ["repo/.practorum/pr-7", "repo/.practorum/pr-7/src"] {
            assert_eq!(chat_untrusted_in(&state, &s(p), false), Ok(true), "{p}: a chat there is untrusted though its repo is trusted");
            assert!(require_trusted_in(&state, &s(p)).unwrap_err().contains("not trusted"), "{p}: no run starts there");
        }
        assert_eq!(chat_untrusted_in(&state, "", false), Ok(false), "no folder, nothing to trust");
        assert!(require_trusted_in(&state, &s("repo")).is_ok());
        assert!(require_trusted_in(&state, &s("repo/vendor")).unwrap_err().contains("not trusted"));
        // a sibling whose name starts the same is not inside
        fs::create_dir_all(d.join("repo2")).unwrap();
        assert_eq!(trust_in(&state, &s("repo2")), None);
        set_trust_in(&state, &s("repo/vendor"), None).unwrap();
        assert_eq!(trust_in(&state, &s("repo/vendor")), Some(true));
        assert!(set_trust_in(&state, &s("missing"), Some(true)).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn a_symlink_or_dot_dot_path_is_judged_by_where_it_leads() {
        let d = tmp("trust-link");
        let state = d.join("state");
        fs::create_dir_all(d.join("trusted/sub")).unwrap();
        fs::create_dir_all(d.join("elsewhere")).unwrap();
        set_trust_in(&state, &d.join("trusted").to_string_lossy(), Some(true)).unwrap();
        symlink(d.join("elsewhere"), d.join("trusted/link")).unwrap();
        assert_eq!(trust_in(&state, &d.join("trusted/link").to_string_lossy()), None);
        assert_eq!(trust_in(&state, &d.join("trusted/sub/../../elsewhere").to_string_lossy()), None);
        assert_eq!(trust_in(&state, &d.join("trusted/sub/..").to_string_lossy()), Some(true));
    }

    #[test]
    fn json_is_replaced_in_one_rename_and_leaves_no_temp_file() {
        let d = std::env::temp_dir().join(format!("perm-write-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let p = d.join("sub").join("permissions.json");
        let threads: Vec<_> = (0..8).map(|i| { let p = p.clone(); std::thread::spawn(move || {
            for _ in 0..20 { write_json(&p, &json!({ "rules": vec![i; 500] })).unwrap() }
        }) }).collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        let got = read_json(&p).unwrap();
        assert_eq!(got["rules"].as_array().unwrap().len(), 500, "one writer's whole file, never a mix");
        assert_eq!(fs::read_dir(p.parent().unwrap()).unwrap().count(), 1, "no temp file left behind");
        fs::remove_dir_all(&d).unwrap();
    }
}
