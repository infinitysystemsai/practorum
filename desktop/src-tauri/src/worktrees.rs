// Settings → Worktrees: named setup profiles per repo, the worktrees the app made, and a limit on how many stay.
//
// Profiles live in the repo's worktree file in the app's state (never in the repo, like the single setup before):
//   ~/.practorum/worktrees/<repo path, / as %2F>.json
//   {"copy": [...], "setup": "...",                        <- the default profile's, what the engine reads
//    "profiles": [{"name": "Default", "copy": [...], "setup": "..."}], "default": "Default", "keep": 20}
// A file from before profiles reads as one profile named "Default".
//
// Cleanup lists the worktrees under `<repo>/.practorum/` (runs, chats, pull-request fixes) with their size and
// uncommitted files, and the app's leftover branches (`practorum-work/…`, `practorum/…`) no worktree has checked out.
// Removing refuses a worktree with uncommitted changes, one an engine is using, and an unmerged branch, unless
// the person confirmed it (`force`). The limit (`keep`) removes the oldest clean run and pull-request worktrees
// beyond it after the app makes a new one; it keeps their branches, and never touches a chat's own worktree.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{json, Value};

use crate::{chats_root, engine_alive, git, inside_repo, read_json, read_pid, repo_file, state_dir, valid_space};
use crate::grants::NoGrants as _;

const DEFAULT: &str = "Default";
const KEEP: u64 = 20;
const PROMPT_MAX: usize = 4000;
const CLEANUP_MAX: usize = 1000;
const CLEANUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
const SQUASH_TIME: std::time::Duration = std::time::Duration::from_secs(5);
const MARK: &str = "practorum-profile";   // in the worktree's own git folder: the profile it was set up with

/// Record which profile a worktree was set up with, in git's folder for it (never in the checkout).
#[cfg(test)]
pub(crate) fn mark_profile(wt: &Path, profile: &str) -> Result<(), String> {
    let gd = git(wt, &["rev-parse", "--absolute-git-dir"])?;
    fs::write(Path::new(gd.trim()).join(MARK), profile).map_err(|e| e.to_string())
}

fn profile_of(wt: &Path) -> Option<String> {
    let gd = git(wt, &["rev-parse", "--absolute-git-dir"]).ok()?;
    fs::read_to_string(Path::new(gd.trim()).join(MARK)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Before the app removes one of its worktrees: the cleanup command of the profile it was made with (else the repo's
/// default), run in it with a time limit; its output goes to `<state>/logs/worktree-cleanup.log`. A failing or hanging
/// cleanup does not keep the worktree. Only in a folder the user trusts, so never in a pull request's checkout
/// (`pr-<n>`, others' code): the command runs outside the sandbox.
fn run_cleanup_for(state: &Path, repo: &Path, wt: &Path, limit: std::time::Duration) {
    use std::io::Write;
    if !crate::permissions::trusted(state, wt) || crate::still_there(wt).is_err() {
        return;
    }
    let all = read_in(state, &repo.to_string_lossy());
    let name = profile_of(wt).unwrap_or_else(|| all["default"].as_str().unwrap_or(DEFAULT).to_string());
    let Some(cmd) = all["profiles"].as_array().into_iter().flatten().find(|p| p["name"] == name.as_str())
        .and_then(|p| p["cleanup"].as_str()).filter(|c| !c.trim().is_empty()).map(str::to_string) else { return };
    let dir = state.join("logs");
    let _ = fs::create_dir_all(&dir);
    let Ok(mut log) = fs::OpenOptions::new().create(true).append(true).open(dir.join("worktree-cleanup.log")) else { return };
    let _ = writeln!(log, "== {} ({name}): {cmd}", wt.display());
    let (Ok(out), Ok(err)) = (log.try_clone(), log.try_clone()) else { return };
    let mut c = std::process::Command::new("/bin/sh");
    c.arg("-c").arg(&cmd).current_dir(wt);
    let mut c = crate::wsl::inside(c);
    c.stdin(std::process::Stdio::null()).stdout(out).stderr(err);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);   // its own group: a timeout stops its children too
    let Ok(mut child) = c.no_grants().spawn() else { let _ = writeln!(log, "could not start"); return };
    let end = std::time::Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if std::time::Instant::now() < end => std::thread::sleep(std::time::Duration::from_millis(50)),
            _ => break None,
        }
    };
    match status {
        Some(s) => { let _ = writeln!(log, "exited {}", s.code().unwrap_or(-1)); }
        None => {
            #[cfg(unix)]
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL); }
            let _ = child.kill();
            let _ = child.wait();
            let _ = writeln!(log, "timed out after {}s: stopped", limit.as_secs_f32());
        }
    }
}

/// The prompt of a repo's profile ("" its default) that goes before a chat's first message; "" when it has none.
pub(crate) fn profile_prompt(state: &Path, repo: &str, profile: &str) -> String {
    let all = read_in(state, repo);
    let name = if profile.is_empty() { all["default"].as_str().unwrap_or(DEFAULT).to_string() } else { profile.to_string() };
    all["profiles"].as_array().into_iter().flatten().find(|p| p["name"] == name.as_str())
        .and_then(|p| p["prompt"].as_str()).unwrap_or("").to_string()
}

/// A chat's own worktree is about to go (the chat is deleted): its profile's cleanup first.
pub(crate) fn cleanup_chat_worktree(wt: &Path) {
    if let Some(repo) = wt.parent().filter(|f| f.ends_with(".practorum")).and_then(Path::parent) {
        run_cleanup_for(&state_dir(), repo, wt, CLEANUP_TIMEOUT);
    }
}

fn file(state: &Path, repo: &str) -> PathBuf {
    repo_file(state, "worktrees", repo)
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn read_in(state: &Path, repo: &str) -> Value {
    let f = read_json(&file(state, repo)).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mut profiles: Vec<Value> = f["profiles"].as_array().into_iter().flatten()
        .filter(|p| p["name"].as_str().is_some_and(|n| !n.trim().is_empty()))
        .map(|p| json!({ "name": p["name"], "copy": strings(&p["copy"]), "setup": p["setup"].as_str().unwrap_or(""),
                         "prompt": p["prompt"].as_str().unwrap_or(""), "cleanup": p["cleanup"].as_str().unwrap_or("") })).collect();
    if profiles.is_empty() {
        profiles.push(json!({ "name": DEFAULT, "copy": strings(&f["copy"]), "setup": f["setup"].as_str().unwrap_or(""),
                              "prompt": f["prompt"].as_str().unwrap_or(""), "cleanup": f["cleanup"].as_str().unwrap_or("") }));
    }
    let default = f["default"].as_str().filter(|d| profiles.iter().any(|p| p["name"] == *d))
        .map(str::to_string).unwrap_or_else(|| profiles[0]["name"].as_str().unwrap_or(DEFAULT).to_string());
    json!({ "profiles": profiles, "default": default, "keep": f["keep"].as_u64().unwrap_or(KEEP) })
}

/// The profiles' setup and cleanup commands as "profile: command" lines.
fn profile_commands(profiles: &[Value]) -> Vec<String> {
    profiles.iter().flat_map(|p| ["setup", "cleanup"].map(|k| (p["name"].as_str().unwrap_or("").to_string(), p[k].as_str().unwrap_or("").to_string())))
        .filter(|(_, c)| !c.is_empty()).map(|(n, c)| format!("{n}: {c}")).collect()
}

/// Save a repo's worktree profiles. A setup or cleanup command not saved before waits for the user's yes to
/// `ask(those)`; on No nothing is saved.
fn write_in(state: &Path, repo: &str, profiles: &[Value], default: &str, keep: u64, ask: impl FnOnce(&[String]) -> bool) -> Result<(), String> {
    if !Path::new(repo).join(".git").exists() {
        return Err("choose a git repo first".into());
    }
    let mut clean: Vec<Value> = Vec::new();
    for p in profiles {
        let name = p["name"].as_str().unwrap_or("").trim();
        if name.is_empty() || name.chars().count() > 40 {
            return Err("a profile needs a name of at most 40 characters".into());
        }
        if clean.iter().any(|c| c["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))) {
            return Err(format!("two profiles are named {name}"));
        }
        let copy = strings(&p["copy"]);
        if let Some(bad) = copy.iter().find(|c| !inside_repo(c)) {
            return Err(format!("{bad:?} must be a relative path inside the repo"));
        }
        let (prompt, cleanup) = (p["prompt"].as_str().unwrap_or("").trim(), p["cleanup"].as_str().unwrap_or("").trim());
        if prompt.chars().count() > PROMPT_MAX || cleanup.chars().count() > CLEANUP_MAX {
            return Err(format!("{name}: a prompt of at most {PROMPT_MAX} characters, a cleanup command of at most {CLEANUP_MAX}"));
        }
        clean.push(json!({ "name": name, "copy": copy, "setup": p["setup"].as_str().unwrap_or("").trim(), "prompt": prompt, "cleanup": cleanup }));
    }
    let main = clean.iter().find(|p| p["name"] == default.trim()).cloned().ok_or("pick one of the profiles as the default")?;
    if !(1..=500).contains(&keep) {
        return Err("keep between 1 and 500 worktrees".into());
    }
    let old = read_in(state, repo)["profiles"].as_array().cloned().unwrap_or_default();
    let new = crate::permissions::added(&profile_commands(&old), &profile_commands(&clean));
    if !new.is_empty() && !ask(&new) {
        return Err("the worktree settings were not saved: the user did not agree".into());
    }
    let body = json!({ "copy": main["copy"], "setup": main["setup"], "prompt": main["prompt"], "cleanup": main["cleanup"],
                       "profiles": clean, "default": main["name"], "keep": keep });
    crate::permissions::write_json(&file(state, repo), &body)
}

#[tauri::command]
pub fn read_worktree_profiles(repo: String) -> Value {
    read_in(&state_dir(), &repo)
}

#[tauri::command(async)]
pub fn write_worktree_profiles(app: tauri::AppHandle, repo: String, profiles: Vec<Value>, default: String, keep: u64) -> Result<(), String> {
    crate::permissions::known(&repo)?;   // a new worktree there runs their setup commands
    write_in(&state_dir(), &repo, &profiles, &default, keep, |new| crate::permissions::confirm_new(&app, ["Save these worktree commands?",
        "Practorum runs each of these commands on your computer in each new worktree of this project (setup) or before it removes one (cleanup):", "Save Commands"], new))
}

// ---------- the app's worktrees and branches ----------

struct Tree {
    path: PathBuf,
    branch: String,
}

/// The main checkout's folder, canonical, also from inside one of its worktrees (a symlinked path must still
/// match the worktree list).
fn top(repo: &str) -> Result<PathBuf, String> {
    let common = git(Path::new(repo), &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let main = Path::new(common.trim()).parent().ok_or("not a git repo")?;
    fs::canonicalize(main).map_err(|e| e.to_string())
}

/// Worktrees git knows under `<top>/.practorum/`.
fn app_trees(top: &Path) -> Result<Vec<Tree>, String> {
    let mine = top.join(".practorum");
    let mut out = Vec::new();
    for block in git(top, &["worktree", "list", "--porcelain"])?.split("\n\n") {
        let mut path = None;
        let mut branch = String::new();
        for l in block.lines() {
            if let Some(p) = l.strip_prefix("worktree ") {
                path = Some(fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p)));
            } else if let Some(b) = l.strip_prefix("branch refs/heads/") {
                branch = b.to_string();
            }
        }
        if let Some(p) = path.filter(|p| p.starts_with(&mine)) {
            out.push(Tree { path: p, branch });
        }
    }
    Ok(out)
}

fn kind(top: &Path, p: &Path) -> &'static str {
    let rel = p.strip_prefix(top.join(".practorum")).unwrap_or(p).to_string_lossy().into_owned();
    if rel.starts_with("run-") { "run" } else if rel.starts_with("chat-") { "chat" } else if rel.starts_with("pr-") { "pr" } else { "other" }
}

/// Uncommitted files (changed, staged or new) of a worktree; a folder that is gone has none.
fn dirty(p: &Path) -> Vec<String> {
    if !p.exists() {
        return Vec::new();
    }
    git(p, &["status", "--porcelain"]).map(|s| s.lines().map(|l| l.get(3..).unwrap_or(l).to_string()).collect())
        .unwrap_or_else(|_| vec!["(could not read its status)".into()])
}

/// A live QA pass: the automation that runs it (`python -m practorum.cli automation …`, which holds the mark from before
/// the checkout is made until the pass ends) or `python -m practorum.qa`. A pid file can be stale, so the process must
/// still be one of those.
#[cfg(windows)]
fn qa_alive(pid: i32) -> bool {
    crate::wsl::linux_engine(pid.abs())   // the engine inside WSL writes the mark
}

#[cfg(unix)]
fn qa_alive(pid: i32) -> bool {
    pid > 1 && unsafe { libc::kill(pid, 0) } == 0
        && std::process::Command::new("ps").args(["-p", &pid.to_string(), "-o", "command="]).no_grants().output()
            .is_ok_and(|o| { let c = String::from_utf8_lossy(&o.stdout); c.contains("practorum.qa") || c.contains("practorum.cli automation") })
}

/// An engine works in it: a run whose engine lives, or a chat whose turn runs. A pull request's checkout also while
/// a chat works in it or is still open (not archived), like its Ask chat, or a QA automation tests it
/// (`pr-<n>.qa.pid` beside it).
fn in_use(chats: &Path, top: &Path, p: &Path) -> bool {
    let rel = p.strip_prefix(top.join(".practorum")).unwrap_or(p);
    let first = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
    let pid_file = if first.starts_with("run-") {
        top.join(".practorum").join(&first).join("run.pid")
    } else if let Some(id) = first.strip_prefix("chat-") {
        chats.join(id).join("chat.pid")
    } else if first.starts_with("pr-") {
        let wt = top.join(".practorum").join(&first);
        if read_pid(&top.join(".practorum").join(format!("{first}.qa.pid"))).is_some_and(qa_alive) {
            return true;
        }
        return fs::read_dir(chats).into_iter().flatten().flatten().any(|e| {
            let Some(m) = read_json(&e.path().join("meta.json")) else { return false };
            m["cwd"].as_str().and_then(|c| fs::canonicalize(c).ok()).is_some_and(|c| c.starts_with(&wt))
                && (m["archived"] != json!(true) || read_pid(&e.path().join("chat.pid")).is_some_and(engine_alive))
        });
    } else {
        return false;
    };
    read_pid(&pid_file).is_some_and(engine_alive)
}

fn size(p: &Path) -> u64 {
    let mut du = std::process::Command::new("/usr/bin/du");   // Apple's own (grants.rs): it asks for no folder in its own name
    du.arg("-sk").arg(p);
    crate::wsl::inside(du).output().ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().next().and_then(|k| k.parse::<u64>().ok()))
        .map_or(0, |k| k * 1024)
}

const LOW_DISK: u64 = 5 << 30;        // under 5 GB (or 5% of the disk) free: warn before a new worktree
const CRITICAL_DISK: u64 = 1 << 30;   // under 1 GB: ask first

fn disk_level(free: u64, total: u64) -> &'static str {
    if free < CRITICAL_DISK { "critical" } else if free < LOW_DISK || free.saturating_mul(20) < total { "low" } else { "ok" }
}

/// Free and total bytes of the disk that holds `path`, and how low it is ("ok", "low", "critical").
#[tauri::command]
pub fn disk_space(path: String) -> Result<Value, String> {
    #[cfg(windows)]
    let (free, total) = crate::wsl::disk(&path)?;
    #[cfg(unix)]
    let (free, total) = statvfs(path)?;
    Ok(json!({ "free": free, "total": total, "level": disk_level(free, total) }))
}

#[cfg(unix)]
fn statvfs(path: String) -> Result<(u64, u64), String> {
    let c = std::ffi::CString::new(path).map_err(|_| "bad path")?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((st.f_bavail as u64 * st.f_frsize as u64, st.f_blocks as u64 * st.f_frsize as u64))
}

fn modified(p: &Path) -> u64 {
    fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

fn is_app_branch(b: &str) -> bool {
    (b.starts_with("practorum-work/") || b.starts_with("practorum/")) && !b.contains("..")
}

/// Of `branches`, which no base has in its history, those whose work is in a base all the same (a squash or rebase
/// merge): merging one again changes nothing there. In doubt a branch is left out. Nothing is checked out: git only
/// stores the trial's result as objects.
fn squashed(top: &Path, bases: &[&str], mut branches: Vec<String>) -> Vec<String> {
    if branches.is_empty() {
        return branches;
    }
    // a merge driver may drop the branch's side and so leave the base as it was: here each one is a conflict
    let drivers = git(top, &["config", "--name-only", "--get-regexp", r"^merge\..+\.driver$"]).unwrap_or_default();
    if drivers.contains('=') {
        return Vec::new();   // `-c` cannot name it
    }
    let off: Vec<String> = drivers.lines().chain(["merge.union.driver"]).map(|k| format!("{k}=false")).collect();
    let trial: Vec<&str> = off.iter().flat_map(|o| ["-c", o.as_str()]).chain(["merge-tree", "--write-tree"]).collect();
    let trees: Vec<(&str, String)> = bases.iter()
        .filter_map(|b| Some((*b, git(top, &["rev-parse", "--verify", "--quiet", &format!("{b}^{{tree}}")]).ok()?))).collect();
    // shortcut: the branches after this time stay "not merged"; one `merge-tree --stdin` when repos have hundreds
    let end = std::time::Instant::now() + SQUASH_TIME;
    branches.retain(|b| std::time::Instant::now() < end && trees.iter().any(|(base, tree)| {
        let b = format!("refs/heads/{b}");
        git(top, &[&trial[..], &[base, &b]].concat()).is_ok_and(|t| t.trim() == tree.trim())
            // commits that change nothing in the end say nothing about whether their work is in
            && git(top, &["diff", "--shortstat", &format!("{base}...{b}"), "--"]).is_ok_and(|s| !s.trim().is_empty())
    }));
    branches
}

/// Those of `branches` whose work is not in the checkout's current branch.
fn not_merged(top: &Path, branches: &[String]) -> Vec<String> {
    let merged = git(top, &["branch", "--format=%(refname:short)", "--merged", "HEAD"]).unwrap_or_default();
    let mut open: Vec<String> = branches.iter().filter(|b| !merged.lines().any(|m| m == b.as_str())).cloned().collect();
    let squashed = squashed(top, &["HEAD"], open.clone());
    open.retain(|b| !squashed.contains(b));
    open
}

fn list_in(repo: &str) -> Result<Value, String> {
    let top = top(repo)?;
    let trees = app_trees(&top)?;
    let worktrees: Vec<Value> = trees.iter().map(|t| json!({
        "path": t.path.to_string_lossy(), "branch": t.branch, "kind": kind(&top, &t.path), "size": size(&t.path),
        "dirty": dirty(&t.path), "inUse": in_use(&chats_root(), &top, &t.path), "modified": modified(&t.path), "missing": !t.path.exists(),
    })).collect();
    let out = git(&top, &["for-each-ref", "--format=%(refname:short)", "refs/heads/practorum-work/", "refs/heads/practorum/"])?;
    let all_trees = git(&top, &["worktree", "list", "--porcelain"])?;
    let names: Vec<String> = out.lines().filter(|b| is_app_branch(b))
        .filter(|b| !all_trees.lines().any(|l| l == format!("branch refs/heads/{b}"))).map(str::to_string).collect();
    let open = not_merged(&top, &names);
    let branches: Vec<Value> = names.iter().map(|b| json!({ "name": b, "merged": !open.contains(b) })).collect();
    let keep = read_in(&state_dir(), repo)["keep"].as_u64().unwrap_or(KEEP);
    Ok(json!({ "worktrees": worktrees, "branches": branches, "keep": keep }))
}

/// Remove app worktrees and leftover branches. Without `force`, nothing is removed when one of them has
/// uncommitted changes or an unmerged branch: the error lists them. One an engine uses is always refused.
fn remove_in(state: &Path, repo: &str, paths: &[String], branches: &[String], force: bool) -> Result<Value, String> {
    let top = top(repo)?;
    let trees = app_trees(&top)?;
    let mut picked = Vec::new();
    for p in paths {
        let real = fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
        let t = trees.iter().find(|t| t.path == real).ok_or_else(|| format!("{p} is not a worktree the app made"))?;
        if in_use(&chats_root(), &top, &t.path) {
            return Err(format!("{} is in use by a working run or chat, or an open chat on a pull request", t.path.display()));
        }
        picked.push(t);
    }
    for b in branches {
        if !is_app_branch(b) || git(&top, &["rev-parse", "--verify", "-q", &format!("refs/heads/{b}")]).is_err() {
            return Err(format!("{b} is not a branch the app made"));
        }
    }
    if !force {
        let mut held: Vec<String> = picked.iter().filter_map(|t| {
            let d = dirty(&t.path);
            (!d.is_empty()).then(|| format!("{} has uncommitted changes ({})", t.path.display(), d.join(", ")))
        }).collect();
        held.extend(not_merged(&top, branches).iter().map(|b| format!("{b} has commits that are not merged")));
        if !held.is_empty() {
            return Err(held.join("; "));
        }
    }
    let mut kept = Vec::new();   // one a cleanup left files in stays; the others still go
    for t in &picked {
        run_cleanup_for(state, Path::new(repo), &t.path, CLEANUP_TIMEOUT);
        let p = t.path.to_string_lossy();
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(&p);
        if let Err(e) = git(&top, &args) {
            kept.push(format!("{p}: {e}"));
        }
    }
    let _ = git(&top, &["worktree", "prune"]);
    if !kept.is_empty() {
        return Err(format!("kept {}", kept.join("; ")));
    }
    for b in branches {
        let done = git(&top, &["branch", if force { "-D" } else { "-d" }, b]);
        if done.is_err() && !squashed(&top, &["HEAD"], vec![b.clone()]).is_empty() {
            git(&top, &["branch", "-D", b])?;   // `-d` looks only at the history
        } else {
            done?;
        }
    }
    list_in(repo)
}

/// Remove the oldest clean run and pull-request worktrees beyond the repo's limit (their branches stay), on a thread
/// of its own: each cleanup may take a minute, and the caller is making a chat's or a PR's worktree.
pub fn enforce_limit(repo: &str) {
    enforce_limit_bg(state_dir(), chats_root(), repo.to_string());
}

fn enforce_limit_bg(state: PathBuf, chats: PathBuf, repo: String) -> std::thread::JoinHandle<Vec<String>> {
    std::thread::spawn(move || enforce_limit_in(&state, &chats, &repo))
}

/// After a run's engine exits (its worktrees are made): the limit of its repo, `<repo>/.practorum/run-…`.
pub fn limit_after_run(space: &Path) -> Vec<String> {
    limit_after_run_in(&state_dir(), &chats_root(), space)
}

fn limit_after_run_in(state: &Path, chats: &Path, space: &Path) -> Vec<String> {
    match space.parent().filter(|f| f.ends_with(".practorum")).and_then(Path::parent) {
        Some(repo) => enforce_limit_in(state, chats, &repo.to_string_lossy()),
        None => Vec::new(),
    }
}

fn enforce_limit_in(state: &Path, chats: &Path, repo: &str) -> Vec<String> {
    let (Ok(top), keep) = (top(repo), read_in(state, repo)["keep"].as_u64().unwrap_or(KEEP)) else { return Vec::new() };
    let Ok(mut trees) = app_trees(&top) else { return Vec::new() };
    let over = trees.len().saturating_sub(keep as usize);
    trees.sort_by_key(|t| modified(&t.path));
    let mut removed = Vec::new();
    for t in trees {
        if removed.len() >= over {
            break;
        }
        let free = || dirty(&t.path).is_empty() && !in_use(chats, &top, &t.path);
        if !matches!(kind(&top, &t.path), "run" | "pr") || !free() {
            continue;
        }
        run_cleanup_for(state, Path::new(repo), &t.path, CLEANUP_TIMEOUT);
        // again after the cleanup: it may have left files, or a chat may have opened the worktree meanwhile
        if free() && git(&top, &["worktree", "remove", &t.path.to_string_lossy()]).is_ok() {
            removed.push(t.path.to_string_lossy().into_owned());
        }
    }
    removed
}

/// What deleting one app worktree would lose, for its delete dialog: its changes against the default branch (`stat`),
/// commits on no remote branch (`ahead`), whether origin has its branch (`remote`), and an open pull request (`pr`).
fn details_in(repo: &str, path: &str) -> Result<Value, String> {
    let top = top(repo)?;
    let real = fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let t = app_trees(&top)?.into_iter().find(|t| t.path == real).ok_or_else(|| format!("{path} is not a worktree the app made"))?;
    let base = crate::default_branch(&top).unwrap_or_else(|_| "HEAD".into());
    let stat = git(&t.path, &["diff", "--shortstat", &format!("{base}...HEAD"), "--"]).unwrap_or_default().trim().to_string();
    let ahead = git(&t.path, &["rev-list", "--count", "HEAD", "--not", "--remotes"]).ok().and_then(|n| n.trim().parse::<u64>().ok());
    let remote = !t.branch.is_empty() && !git(&top, &["for-each-ref", &format!("refs/remotes/origin/{}", t.branch)]).unwrap_or_default().trim().is_empty();
    Ok(json!({ "branch": t.branch, "stat": stat, "ahead": ahead, "remote": remote }))
}

/// Delete an app branch on origin (`git push origin --delete`), never one with an open pull request (`pr`, looked up
/// by the caller) and never another branch.
fn delete_remote_in(repo: &str, branch: &str, pr: Option<Value>) -> Result<(), String> {
    if !is_app_branch(branch) || !crate::valid_ref(branch) {
        return Err(format!("{branch} is not a branch the app made"));
    }
    if let Some(p) = pr {
        return Err(format!("{branch} has an open pull request (#{}): close or merge it first", p["number"]));
    }
    git(&top(repo)?, &["push", "-q", "origin", "--delete", &format!("refs/heads/{branch}")]).map(|_| ())
}

/// The delete dialog's details of one worktree, with its open pull request from gh (null when none or gh cannot say).
#[tauri::command(async)]
pub fn worktree_details(repo: String, path: String) -> Result<Value, String> {
    crate::permissions::known(&repo)?;
    let mut d = details_in(&repo, &path)?;
    if let Some(b) = d["branch"].as_str().filter(|b| !b.is_empty()) {
        d["pr"] = crate::reviews::open_pr_of(&top(&repo)?, b).ok().flatten().unwrap_or(Value::Null);
    }
    Ok(d)
}

/// Delete a worktree's app branch on origin, after the user confirmed it twice; refused while gh shows an open PR for
/// it, or when gh cannot check.
#[tauri::command(async)]
pub fn worktree_delete_remote(repo: String, branch: String) -> Result<(), String> {
    crate::permissions::known(&repo)?;
    let pr = crate::reviews::open_pr_of(&top(&repo)?, &branch).map_err(|e| format!("could not check for an open pull request: {e}"))?;
    delete_remote_in(&repo, &branch, pr)
}

#[tauri::command(async)]
pub fn list_worktrees(repo: String) -> Result<Value, String> {
    crate::permissions::known(&repo)?;
    list_in(&repo)
}

#[tauri::command(async)]
pub fn remove_worktrees(repo: String, paths: Vec<String>, branches: Vec<String>, force: bool) -> Result<Value, String> {
    crate::permissions::known(&repo)?;
    remove_in(&state_dir(), &repo, &paths, &branches, force)
}

/// Move `path` to the Trash (macOS), so a deleted run or chat can be put back from there; elsewhere it is removed.
pub(crate) fn to_trash(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None)
            .map_err(|e| format!("could not move it to the Trash: {}", e.localizedDescription()))
    }
    #[cfg(not(target_os = "macos"))]
    { fs::remove_dir_all(path).map_err(|e| e.to_string()) }
}

/// A run's `practorum-work/<run>/` branches in the main checkout `top`.
fn work_branches(top: &Path, space: &Path) -> Vec<String> {
    let name = space.file_name().unwrap_or_default().to_string_lossy();
    git(top, &["for-each-ref", "--format=%(refname:short)", &format!("refs/heads/practorum-work/{name}/")])
        .unwrap_or_default().lines().map(str::to_string).collect()
}

/// The run's work branches whose work is in neither the checkout's current branch nor its remote default branch:
/// deleting the run loses them.
#[tauri::command(async)]
pub fn run_unmerged(space: String) -> Result<Vec<String>, String> {
    if !valid_space(&space) {
        return Err("bad run space".into());
    }
    crate::permissions::known(&space)?;
    let sp = Path::new(&space);
    let repo = sp.parent().and_then(Path::parent).ok_or("bad run space")?;
    Ok(top(&repo.to_string_lossy()).map(|top| unmerged_in(&top, sp)).unwrap_or_default())
}

fn unmerged_in(top: &Path, space: &Path) -> Vec<String> {
    let bases: Vec<&str> = ["HEAD", "origin/HEAD"].into_iter().filter(|b| git(top, &["rev-parse", "--verify", "--quiet", b]).is_ok()).collect();
    let mut open: Vec<String> = work_branches(top, space).into_iter()
        .filter(|b| !bases.iter().any(|base| git(top, &["merge-base", "--is-ancestor", b, base]).is_ok()))
        .collect();
    let squashed = squashed(top, &bases, open.clone());
    open.retain(|b| !squashed.contains(b));
    open
}

/// Delete a run: refused while its engine works. Its folder (with its build worktrees, copies made for the run) goes
/// to the Trash, then git forgets those worktrees and its `practorum-work/<run>/` branches go (the app named the
/// unmerged ones first). What it cost stays in Stats.
#[tauri::command(async)]
pub fn delete_run(space: String) -> Result<(), String> {
    if !valid_space(&space) {
        return Err("bad run space".into());
    }
    crate::permissions::known(&space)?;
    let sp = Path::new(&space);
    if read_pid(&sp.join("run.pid")).is_some_and(engine_alive) {
        return Err("the run is still working: stop it first".into());
    }
    let repo = sp.parent().and_then(Path::parent).ok_or("bad run space")?;
    crate::stats::remember_run(&state_dir(), &repo.to_string_lossy(), sp);
    to_trash(sp)?;
    if let Ok(top) = top(&repo.to_string_lossy()) {
        let _ = git(&top, &["worktree", "prune"]);   // the run's worktrees went to the Trash with its folder
        for b in work_branches(&top, sp) {
            let _ = git(&top, &["branch", "-D", &b]);
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn low_disk_is_reported_under_the_threshold() {
        const GB: u64 = 1 << 30;
        assert_eq!(disk_level(200 * GB, 500 * GB), "ok");
        assert_eq!(disk_level(4 * GB, 500 * GB), "low", "under 5 GB");
        assert_eq!(disk_level(20 * GB, 1000 * GB), "low", "under 5% of a large disk");
        assert_eq!(disk_level(GB / 2, 500 * GB), "critical", "under 1 GB");
        let d = disk_space(std::env::temp_dir().to_string_lossy().into_owned()).unwrap();
        assert!(d["total"].as_u64().unwrap() > 0 && d["free"].as_u64().unwrap() <= d["total"].as_u64().unwrap(), "{d}");
        assert!(disk_space("/no/such/folder/here".into()).is_err());
    }

    use super::*;

    #[test]
    fn a_runs_unmerged_work_branches_are_named_and_merged_ones_are_not() {
        let r = tmp("unmerged");
        let g = |a: &[&str]| git(&r, a).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "one"]);
        g(&["branch", "practorum-work/run-x/merged"]);
        g(&["checkout", "-q", "-b", "practorum-work/run-x/open"]);
        g(&["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "two"]);
        g(&["checkout", "-q", "main"]);
        g(&["branch", "practorum-work/run-y/other"]);
        let space = r.join(".practorum/run-x");
        assert_eq!(unmerged_in(&r, &space), ["practorum-work/run-x/open"]);
        assert_eq!(work_branches(&r, &space), ["practorum-work/run-x/merged", "practorum-work/run-x/open"], "only this run's");
    }

    #[test]
    fn a_squash_merged_branch_counts_as_merged_and_one_in_doubt_does_not() {
        let r = repo("squashed");
        let g = |a: &[&str]| git(&r, a).unwrap();
        let branch = |name: &str, files: &[(&str, &str)]| {
            g(&["checkout", "-q", "-b", &format!("practorum-work/run-x/{name}"), "main~0"]);
            for (f, text) in files {
                fs::write(r.join(f), text).unwrap();
                g(&["add", "."]);
                g(&["commit", "-qm", f]);
            }
            g(&["checkout", "-q", "main"]);
        };
        fs::write(r.join(".gitattributes"), "lock merge=ours\nlist merge=union\n").unwrap();
        for f in ["lock", "list"] {
            fs::write(r.join(f), "one\ntwo\n").unwrap();
        }
        g(&["add", "."]);
        g(&["commit", "-qm", "base"]);
        g(&["config", "merge.ours.driver", "true"]);   // keeps the base's side of such a file
        branch("in", &[("b.txt", "b\n"), ("c.txt", "c\n")]);
        branch("half", &[("d.txt", "d\n"), ("e.txt", "e\n")]);
        branch("lock", &[("lock", "one\n2\n")]);
        branch("list", &[("list", "one\n")]);
        branch("undone", &[("f.txt", "f\n")]);
        g(&["checkout", "-q", "practorum-work/run-x/undone"]);
        g(&["revert", "--no-edit", "HEAD"]);
        g(&["checkout", "-q", "main"]);
        g(&["merge", "-q", "--squash", "practorum-work/run-x/in"]);
        g(&["commit", "-qm", "in (#1)"]);
        for (f, text) in [("d.txt", "d\n"), ("lock", "one\nII\n"), ("list", "one\nII\n")] {
            fs::write(r.join(f), text).unwrap();
        }
        g(&["add", "."]);
        g(&["commit", "-qm", "later work"]);
        fs::write(r.join("a.txt"), "not committed\n").unwrap();

        let open = ["half", "list", "lock", "undone"].map(|n| format!("practorum-work/run-x/{n}"));
        let index = fs::read(r.join(".git/index")).unwrap();
        assert_eq!(unmerged_in(&r, &r.join(".practorum/run-x")), open);
        let rs = r.to_string_lossy().to_string();
        let shown: Vec<Value> = list_in(&rs).unwrap()["branches"].as_array().unwrap().iter().filter(|b| b["merged"] == false).map(|b| b["name"].clone()).collect();
        assert_eq!(shown, open);
        assert_eq!((fs::read(r.join(".git/index")).unwrap() == index, g(&["status", "--porcelain"]).trim()), (true, "M a.txt"), "the checkout is as it was");

        // the cleanup deletes the merged one without a question, and still asks for the others
        assert!(remove_in(&tmp("squashed-state"), &rs, &[], &[open[0].clone()], false).unwrap_err().contains("not merged"));
        let left = remove_in(&tmp("squashed-state"), &rs, &[], &["practorum-work/run-x/in".into()], false).unwrap();
        assert_eq!(left["branches"].as_array().unwrap().len(), 4);
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("practorum-wt-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::canonicalize(d).unwrap()
    }

    fn repo(name: &str) -> PathBuf {
        let r = tmp(name);
        for a in [&["init", "-q", "-b", "main"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"]] {
            git(&r, a).unwrap();
        }
        fs::write(r.join("a.txt"), "a\n").unwrap();
        fs::write(r.join(".gitignore"), ".practorum\n").unwrap();
        git(&r, &["add", "."]).unwrap();
        git(&r, &["commit", "-qm", "first"]).unwrap();
        r
    }

    #[test]
    fn a_new_or_changed_setup_or_cleanup_command_is_saved_only_on_the_users_yes() {
        let (r, state) = (repo("profiles-ask"), tmp("profiles-ask-state"));
        let rs = r.to_string_lossy().to_string();
        let never = |_: &[String]| -> bool { panic!("no question here") };
        let web = json!({ "name": "Web", "copy": [], "setup": "npm ci", "cleanup": "" });
        assert!(write_in(&state, &rs, &[web.clone()], "Web", 5, |new| { assert_eq!(new, ["Web: npm ci"]); false }).unwrap_err().contains("did not agree"));
        assert!(!file(&state, &rs).exists(), "no: nothing saved");
        write_in(&state, &rs, &[web.clone()], "Web", 5, |_| true).unwrap();
        write_in(&state, &rs, &[json!({ "name": "Web", "copy": [".env"], "setup": "npm ci", "prompt": "Use pnpm." })], "Web", 9, never).unwrap();   // no new command
        assert!(write_in(&state, &rs, &[json!({ "name": "Web", "setup": "npm ci", "cleanup": "rm -rf ~" })], "Web", 5, |new| new == ["Web: rm -rf ~"] && false).is_err());
        assert_eq!(read_in(&state, &rs)["profiles"][0]["cleanup"], "", "a refused save changes nothing");
        write_in(&state, &rs, &[json!({ "name": "Web" })], "Web", 5, never).unwrap();   // the commands removed
    }

    #[test]
    fn profiles_round_trip_and_the_default_is_what_the_engine_reads() {
        let (r, state) = (repo("profiles"), tmp("profiles-state"));
        let rs = r.to_string_lossy().to_string();
        assert_eq!(read_in(&state, &rs), json!({ "profiles": [{ "name": "Default", "copy": [], "setup": "", "prompt": "", "cleanup": "" }], "default": "Default", "keep": 20 }));
        let profiles = vec![json!({ "name": "Web", "copy": [".env", "web/*.json"], "setup": " npm ci " }), json!({ "name": "Docs", "copy": [], "setup": "make docs" })];
        write_in(&state, &rs, &profiles, "Docs", 5, |_| true).unwrap();
        let back = read_in(&state, &rs);
        assert_eq!(back["profiles"][0], json!({ "name": "Web", "copy": [".env", "web/*.json"], "setup": "npm ci", "prompt": "", "cleanup": "" }));
        assert_eq!((back["default"].as_str(), back["keep"].as_u64()), (Some("Docs"), Some(5)));
        let raw = read_json(&file(&state, &rs)).unwrap();
        assert_eq!((raw["copy"].clone(), raw["setup"].clone()), (json!([]), json!("make docs")), "the engine reads the default's setup");
        assert!(!r.join(".practorum").exists(), "nothing is written into the repo");
        assert!(write_in(&state, &rs, &profiles, "Nope", 5, |_| true).is_err(), "the default must be one of them");
        assert!(write_in(&state, &rs, &[json!({ "name": "X", "copy": ["../out"] })], "X", 5, |_| true).is_err(), "outside the repo");
        assert!(write_in(&state, &rs, &[json!({ "name": "A" }), json!({ "name": "a" })], "A", 5, |_| true).is_err(), "names are unique");
        assert!(write_in(&state, &rs, &profiles, "Docs", 0, |_| true).is_err());
        assert_eq!(read_in(&state, &rs)["default"], "Docs", "a refused write changes nothing");
        // a file from before profiles reads as one profile
        fs::write(file(&state, &rs), r#"{"copy": [".env"], "setup": "npm ci"}"#).unwrap();
        assert_eq!(read_in(&state, &rs)["profiles"], json!([{ "name": "Default", "copy": [".env"], "setup": "npm ci", "prompt": "", "cleanup": "" }]));
        // a prompt for the first message and a cleanup command, kept like setup; the engine reads the default's
        let with = vec![json!({ "name": "Web", "copy": [], "setup": "", "prompt": " Use pnpm. ", "cleanup": " docker compose down " })];
        write_in(&state, &rs, &with, "Web", 5, |_| true).unwrap();
        assert_eq!(read_in(&state, &rs)["profiles"][0], json!({ "name": "Web", "copy": [], "setup": "", "prompt": "Use pnpm.", "cleanup": "docker compose down" }));
        let raw = read_json(&file(&state, &rs)).unwrap();
        assert_eq!((raw["prompt"].as_str(), raw["cleanup"].as_str()), (Some("Use pnpm."), Some("docker compose down")));
        assert!(write_in(&state, &rs, &[json!({ "name": "X", "prompt": "x".repeat(4001) })], "X", 5, |_| true).is_err());
        assert!(write_in(&state, &rs, &[json!({ "name": "X", "cleanup": "x".repeat(1001) })], "X", 5, |_| true).is_err());
        assert_eq!((profile_prompt(&state, &rs, ""), profile_prompt(&state, &rs, "Web"), profile_prompt(&state, &rs, "Gone")),
                   ("Use pnpm.".to_string(), "Use pnpm.".to_string(), String::new()));
    }

    #[test]
    fn a_qa_automation_in_a_pr_checkout_keeps_it_from_the_limit() {
        let (r, chats) = (repo("wt-qa"), tmp("wt-qa-chats"));
        let p = r.join(".practorum/pr-3");
        git(&r, &["worktree", "add", "-q", "--detach", &p.to_string_lossy()]).unwrap();
        let top = r.canonicalize().unwrap();
        let p = top.join(".practorum/pr-3");
        assert!(!in_use(&chats, &top, &p));
        // what a QA pass runs: `python -m practorum.qa`, its pid beside the checkout
        // `; :` keeps sh from exec-ing sleep in its place: the process stays one named practorum.qa
        let mut qa = std::process::Command::new("sh").args(["-c", "sleep 30; :", "practorum.qa"]).spawn().unwrap();
        let mark = top.join(".practorum/pr-3.qa.pid");
        fs::write(&mark, qa.id().to_string()).unwrap();
        assert!(in_use(&chats, &top, &p), "a live QA pass keeps its checkout");
        fs::write(&mark, std::process::id().to_string()).unwrap();
        assert!(!in_use(&chats, &top, &p), "a live process that is no QA pass does not");
        qa.kill().unwrap();
        qa.wait().unwrap();
        // the automation's own process holds the mark for the whole pass (checkout, checks, then practorum.qa)
        let mut auto = std::process::Command::new("sh").args(["-c", "sleep 30; :", "practorum.cli automation poll --name qa"]).spawn().unwrap();
        fs::write(&mark, auto.id().to_string()).unwrap();
        assert!(in_use(&chats, &top, &p), "the automation that runs a QA pass keeps its checkout");
        auto.kill().unwrap();
        auto.wait().unwrap();
    }

    #[test]
    fn removal_runs_the_profiles_cleanup_in_the_worktree_first_and_logs_it() {
        let (r, st) = (repo("wt-cleanup"), tmp("wt-cleanup-state"));
        let rs = r.to_string_lossy().to_string();
        write_in(&st, &rs, &[json!({ "name": "Default", "cleanup": "echo default >> ../../ran-default" }),
                             json!({ "name": "Web", "cleanup": "basename \"$PWD\" >> ../../ran-web; echo cleaning" })], "Default", 20, |_| true).unwrap();
        fs::write(st.join("trusted.json"), json!({ r.canonicalize().unwrap().to_string_lossy(): true }).to_string()).unwrap();
        let (a, b, p, q) = (r.join(".practorum/chat-1"), r.join(".practorum/chat-2"), r.join(".practorum/pr-1"), r.join(".practorum/pr-2"));
        for w in [&a, &b, &p, &q] {
            git(&r, &["worktree", "add", "-q", "--detach", &w.to_string_lossy()]).unwrap();
        }
        mark_profile(&b, "Web").unwrap();   // what setup records for a worktree made with a profile
        mark_profile(&q, "Web").unwrap();
        let all: Vec<String> = [&a, &b, &p, &q].iter().map(|w| w.to_string_lossy().into()).collect();
        remove_in(&st, &rs, &all, &[], false).unwrap();
        assert!(!a.exists() && !b.exists() && !p.exists() && !q.exists());
        assert_eq!(fs::read_to_string(r.join("ran-default")).unwrap().trim(), "default", "no mark: the default profile's, never in a PR's checkout");
        assert_eq!(fs::read_to_string(r.join("ran-web")).unwrap().trim(), "chat-2", "it ran inside the worktree, and not in pr-2 (others' code)");
        let log = fs::read_to_string(st.join("logs").join("worktree-cleanup.log")).unwrap();
        assert!(log.contains("cleaning") && log.contains("chat-2"), "{log}");
        // a folder the user does not trust (or never decided on) gets no cleanup, whatever its worktree is named
        for t in [json!({ r.canonicalize().unwrap().to_string_lossy(): false }), json!({})] {
            fs::write(st.join("trusted.json"), t.to_string()).unwrap();
            let u = r.join(".practorum/chat-9");
            git(&r, &["worktree", "add", "-q", "--detach", &u.to_string_lossy()]).unwrap();
            remove_in(&st, &rs, &[u.to_string_lossy().into()], &[], false).unwrap();
            assert_eq!(fs::read_to_string(r.join("ran-default")).unwrap().trim(), "default", "no cleanup in an untrusted folder");
        }
        fs::write(st.join("trusted.json"), json!({ r.canonicalize().unwrap().to_string_lossy(): true }).to_string()).unwrap();
        #[cfg(target_os = "macos")]
        {
            let who = st.join("who");
            write_in(&st, &rs, &[json!({ "name": "Default", "cleanup": crate::grants::probe::line(&who) })], "Default", 1, |_| true).unwrap();
            run_cleanup_for(&st, &r, &r, CLEANUP_TIMEOUT);
            crate::grants::probe::assert_apart(&who);
        }
        // a cleanup that hangs is stopped, and the worktree still goes
        write_in(&st, &rs, &[json!({ "name": "Default", "cleanup": "sleep 30" })], "Default", 1, |_| true).unwrap();
        let c = r.join(".practorum/chat-3");
        git(&r, &["worktree", "add", "-q", "--detach", &c.to_string_lossy()]).unwrap();
        let t = std::time::Instant::now();
        run_cleanup_for(&st, &r, &c, std::time::Duration::from_millis(300));
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
        assert!(fs::read_to_string(st.join("logs").join("worktree-cleanup.log")).unwrap().contains("timed out"));
    }

    #[test]
    fn a_cleanup_that_leaves_files_keeps_only_its_own_worktree_and_the_limit_runs_off_the_caller() {
        let (r, st, chats) = (repo("wt-left"), tmp("wt-left-state"), tmp("wt-left-chats"));
        let rs = r.to_string_lossy().to_string();
        fs::write(st.join("trusted.json"), json!({ r.canonicalize().unwrap().to_string_lossy(): true }).to_string()).unwrap();
        write_in(&st, &rs, &[json!({ "name": "Default", "cleanup": "[ \"$(basename \"$PWD\")\" = chat-1 ] && touch left.txt; true" })], "Default", 20, |_| true).unwrap();
        let (a, b) = (r.join(".practorum/chat-1"), r.join(".practorum/chat-2"));
        for w in [&a, &b] {
            git(&r, &["worktree", "add", "-q", "--detach", &w.to_string_lossy()]).unwrap();
        }
        let err = remove_in(&st, &rs, &[a.to_string_lossy().into(), b.to_string_lossy().into()], &[], false).unwrap_err();
        assert!(err.contains("chat-1"), "{err}");
        assert!(a.join("left.txt").exists() && !b.exists(), "the one after it still goes");
        // the limit: its slow cleanups run on a thread of their own, not in the command that made a worktree
        write_in(&st, &rs, &[json!({ "name": "Default", "cleanup": "sleep 1" })], "Default", 1, |_| true).unwrap();
        for n in 1..=2 {
            git(&r, &["worktree", "add", "-q", "--detach", &r.join(format!(".practorum/run-x/worktrees/f{n}")).to_string_lossy()]).unwrap();
        }
        let t = std::time::Instant::now();
        let job = enforce_limit_bg(st.clone(), chats.clone(), rs.clone());
        assert!(t.elapsed() < std::time::Duration::from_millis(500), "two cleanups of a second each wait on their thread");
        assert_eq!(job.join().unwrap().len(), 2, "both run worktrees go; chat-1 keeps its left file");
        assert!(t.elapsed() >= std::time::Duration::from_secs(2), "each cleanup ran first");
    }

    #[test]
    fn cleanup_refuses_uncommitted_work_and_unmerged_branches_unless_confirmed() {
        let (r, st) = (repo("cleanup"), tmp("cleanup-state"));
        let rs = r.to_string_lossy().to_string();
        let (clean, dirty_wt) = (r.join(".practorum/pr-1"), r.join(".practorum/chat-x"));
        git(&r, &["worktree", "add", "-q", "--detach", &clean.to_string_lossy()]).unwrap();
        git(&r, &["worktree", "add", "-q", "-b", "practorum/chat-x", &dirty_wt.to_string_lossy()]).unwrap();
        fs::write(dirty_wt.join("a.txt"), "changed\n").unwrap();
        git(&r, &["branch", "practorum-work/run-1/f1-a1"]).unwrap();          // merged (at HEAD)
        git(&r, &["switch", "-q", "-c", "practorum-work/run-1/f2-a1"]).unwrap();
        fs::write(r.join("b.txt"), "b\n").unwrap();
        git(&r, &["add", "b.txt"]).unwrap();
        git(&r, &["commit", "-qm", "unmerged"]).unwrap();
        git(&r, &["switch", "-q", "main"]).unwrap();
        git(&r, &["branch", "mine"]).unwrap();   // the person's own branch: never listed

        let l = list_in(&rs).unwrap();
        let wts = l["worktrees"].as_array().unwrap();
        assert_eq!(wts.len(), 2);
        let chat = wts.iter().find(|w| w["kind"] == "chat").unwrap();
        assert_eq!(chat["dirty"], json!(["a.txt"]));
        let names: Vec<&str> = l["branches"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["practorum-work/run-1/f1-a1", "practorum-work/run-1/f2-a1"], "chat-x is checked out, mine is not the app's");

        let dp = dirty_wt.to_string_lossy().to_string();
        let err = remove_in(&st, &rs, &[dp.clone()], &[], false).unwrap_err();
        assert!(err.contains("uncommitted") && err.contains("a.txt"), "{err}");
        assert!(dirty_wt.join("a.txt").exists(), "nothing was removed");
        assert!(remove_in(&st, &rs, &[], &["practorum-work/run-1/f2-a1".into()], false).unwrap_err().contains("not merged"));
        assert!(remove_in(&st, &rs, &[], &["mine".into()], true).is_err(), "only the app's branches");
        assert!(remove_in(&st, &rs, &[r.to_string_lossy().into()], &[], true).is_err(), "never the main checkout");

        let l = remove_in(&st, &rs, &[clean.to_string_lossy().into()], &["practorum-work/run-1/f1-a1".into()], false).unwrap();
        assert!(!clean.exists() && l["worktrees"].as_array().unwrap().len() == 1);
        remove_in(&st, &rs, &[dp], &["practorum-work/run-1/f2-a1".into()], true).unwrap();
        assert!(!dirty_wt.exists());
        assert_eq!(list_in(&rs).unwrap()["branches"].as_array().unwrap().len(), 1, "practorum/chat-x is left over now");
    }

    #[test]
    fn the_limit_removes_only_old_clean_run_and_pr_worktrees() {
        let (r, st) = (repo("limit"), tmp("limit-state"));
        let rs = r.to_string_lossy().to_string();
        git(&r, &["worktree", "add", "-q", "-b", "practorum/chat-old", &r.join(".practorum/chat-old").to_string_lossy()]).unwrap();
        for n in 1..=3 {
            git(&r, &["worktree", "add", "-q", "--detach", &r.join(format!(".practorum/pr-{n}")).to_string_lossy()]).unwrap();
        }
        let chats = tmp("limit-chats");
        assert!(enforce_limit_in(&st, &chats, &rs).is_empty(), "4 is within the default limit of 20");
        write_in(&st, &rs, &[json!({ "name": "Default" })], "Default", 2, |_| true).unwrap();
        fs::write(r.join(".practorum/pr-1/a.txt"), "dirty\n").unwrap();
        // pr-2's Ask chat is open, an archived one in pr-3 holds nothing
        for (id, n, archived) in [("0a", 2, false), ("0b", 3, true)] {
            fs::create_dir_all(chats.join(id)).unwrap();
            let cwd = r.join(format!(".practorum/pr-{n}"));
            fs::write(chats.join(id).join("meta.json"), json!({ "cwd": cwd.to_string_lossy(), "archived": archived }).to_string()).unwrap();
        }
        assert_eq!(enforce_limit_in(&st, &chats, &rs).len(), 1, "only pr-3 goes");
        assert!(r.join(".practorum/pr-2").exists() && !r.join(".practorum/pr-3").exists(), "the open chat's checkout stays");
        fs::write(chats.join("0a").join("meta.json"), json!({ "cwd": r.join(".practorum/pr-2").to_string_lossy(), "archived": true }).to_string()).unwrap();
        let removed = enforce_limit_in(&st, &chats, &rs);
        assert_eq!(removed.len(), 1, "{removed:?}");
        assert!(r.join(".practorum/chat-old").exists(), "a chat's worktree stays");
        assert!(r.join(".practorum/pr-1/a.txt").exists(), "uncommitted work stays");
        assert!(!r.join(".practorum/pr-2").exists());
    }

    #[test]
    fn a_run_that_ends_applies_the_limit_to_its_repo() {
        let (r, st) = (repo("after-run"), tmp("after-run-state"));
        let rs = r.to_string_lossy().to_string();
        write_in(&st, &rs, &[json!({ "name": "Default" })], "Default", 2, |_| true).unwrap();
        let space = r.join(".practorum/run-2");
        for (n, run) in ["run-1", "run-1", "run-2"].iter().enumerate() {
            let wt = r.join(format!(".practorum/{run}/worktrees/f{n}-a1"));
            git(&r, &["worktree", "add", "-q", "--detach", &wt.to_string_lossy()]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1100));   // modified times a second apart: oldest first
        }
        let chats = tmp("after-run-chats");
        let removed = limit_after_run_in(&st, &chats, &space);
        assert_eq!(removed.len(), 1, "{removed:?}");
        assert!(!r.join(".practorum/run-1/worktrees/f0-a1").exists(), "the oldest one goes");
        assert!(r.join(".practorum/run-2/worktrees/f2-a1").exists(), "the run's own new one stays");
        assert!(limit_after_run_in(&st, &chats, Path::new("/tmp/not-a-run")).is_empty(), "only a run folder of a repo");
    }

    #[test]
    fn the_list_reports_unpushed_commits_and_a_remote_branch() {
        crate::FILE_REMOTES.with(|f| f.set(true));   // a local bare repo stands in for the remote
        let r = repo("details");
        let bare = tmp("details-remote");
        git(&bare, &["init", "-q", "--bare"]).unwrap();
        git(&r, &["remote", "add", "origin", &bare.to_string_lossy()]).unwrap();
        git(&r, &["push", "-q", "origin", "main"]).unwrap();
        let wt = r.join(".practorum/chat-0a");
        git(&r, &["worktree", "add", "-q", "-b", "practorum/chat-0a", &wt.to_string_lossy()]).unwrap();
        fs::write(wt.join("b.txt"), "b\n").unwrap();
        git(&wt, &["add", "."]).unwrap();
        git(&wt, &["commit", "-qm", "work"]).unwrap();
        let rs = r.to_string_lossy().to_string();
        let path = wt.to_string_lossy().to_string();
        let d = details_in(&rs, &path).unwrap();
        assert_eq!((d["ahead"].as_u64(), d["remote"].as_bool(), d["branch"].as_str()), (Some(1), Some(false), Some("practorum/chat-0a")), "{d}");
        assert!(d["stat"].as_str().unwrap().contains("1 file changed"), "{d}");
        git(&wt, &["push", "-q", "origin", "practorum/chat-0a"]).unwrap();
        let d = details_in(&rs, &path).unwrap();
        assert_eq!((d["ahead"].as_u64(), d["remote"].as_bool()), (Some(0), Some(true)), "{d}");
        assert!(details_in(&rs, &r.to_string_lossy()).is_err(), "only a worktree the app made");
        // the remote branch goes only when asked, never with an open pull request, never for another branch
        assert!(delete_remote_in(&rs, "practorum/chat-0a", Some(json!({"number": 4}))).unwrap_err().contains("#4"));
        assert!(delete_remote_in(&rs, "main", None).is_err());
        delete_remote_in(&rs, "practorum/chat-0a", None).unwrap();
        assert_eq!(details_in(&rs, &path).unwrap()["remote"], false);
    }
}
