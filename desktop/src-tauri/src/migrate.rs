// The app's earlier name was "foreman". On the first start under Practorum this moves what it kept under that name:
// the state folder, each repo's run folder, Keychain items, the web view's storage and the closed-app launch agent.
// It also renames the words of the earlier track feature in what it kept (workstream → track, ledger → logbook,
// promise → goal). It runs once (a marker in the state folder) and only moves what is there and has no new copy yet.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::keychain::{Keychain as _, SystemKeychain};
use crate::grants::NoGrants as _;

const OLD: &str = "foreman";
const NEW: &str = "practorum";
// "-3": the first version skipped a state folder that tests or the command line had already made, and marked itself done;
// the second left the old chats behind when both folders had a `chats` folder
const MARK: &str = "renamed-from-foreman-3";

/// Before the window exists: the web view's storage must be in place when it opens.
pub fn at_start(home: &Path, state: &Path, default_state: bool) {
    if state.join(MARK).exists() {
        return;
    }
    if default_state {
        move_folder(&home.join(format!(".{OLD}")), state);
    }
    track_files(state);
    web_storage(home);
    for repo in repos(state) {
        repo_folder(&repo);
    }
    for service in ["providers", "connectors", "intake", "run-secrets"] {
        keychain(&format!("{OLD}.{service}"), &format!("{NEW}.{service}"));
    }
    #[cfg(unix)]   // a launchd agent: the app was macOS-only under its old name
    launch_agent(home);
    if fs::create_dir_all(state).is_ok() {
        let _ = fs::write(state.join(MARK), "");
    }
}

/// `old` becomes `new`. When `new` is already there, what it lacks moves in, its own-runs list takes the old lines,
/// and what both have stays in `old` (never overwritten). Paths written inside follow the move.
fn move_folder(old: &Path, new: &Path) -> bool {
    if !old.is_dir() {
        return false;
    }
    if !new.exists() {
        if fs::rename(old, new).is_err() {
            return false;
        }
    } else {
        merge(old, new);
    }
    rewrite_paths(new);
    true
}

/// What `new` lacks moves in from `old`, folders both have merge the same way, and `own-runs.txt` takes the old lines.
/// A link is never followed (a repo's run folder is the repo's content): only real folders and files on both sides.
fn merge(old: &Path, new: &Path) {
    let kind = |p: &Path| fs::symlink_metadata(p).ok().map(|m| m.file_type());
    for e in fs::read_dir(old).into_iter().flatten().flatten() {
        let target = new.join(e.file_name());
        let (Ok(from), to) = (e.file_type(), kind(&target)) else { continue };
        let Some(to) = to else {
            let _ = fs::rename(e.path(), &target);
            continue;
        };
        if from.is_dir() && to.is_dir() {
            merge(&e.path(), &target);
        } else if e.file_name() == "own-runs.txt" && from.is_file() && to.is_file() {
            let have = fs::read_to_string(&target).unwrap_or_default();
            let more: String = fs::read_to_string(e.path()).unwrap_or_default().lines()
                .filter(|l| !have.lines().any(|h| h == *l)).map(|l| format!("{l}\n")).collect();
            if fs::write(&target, format!("{have}{more}")).is_ok() {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    let _ = fs::remove_dir(old);   // only when nothing was left behind
}

/// The track feature's earlier file names: `workstreams/<id>/ledgers/` and `ledger.jsonl`, `workstream-defaults.json`.
fn track_files(state: &Path) {
    let mv = |a: PathBuf, b: PathBuf| if a.exists() && !b.exists() { let _ = fs::rename(a, b); };
    mv(state.join("workstream-defaults.json"), state.join("track-defaults.json"));
    mv(state.join("workstreams"), state.join("tracks"));
    for e in fs::read_dir(state.join("tracks")).into_iter().flatten().flatten() {
        mv(e.path().join("ledgers"), e.path().join("logbooks"));
        mv(e.path().join("ledger.jsonl"), e.path().join("logbook.jsonl"));
    }
}

/// A JSON file's keys and values with the track feature's current words (a chat's `"workstream"`, a logbook's kind).
fn new_terms(text: &str) -> String {
    text.replace("workstream", "track").replace("Workstream", "Track").replace("ledger", "logbook").replace("Ledger", "Logbook")
        .replace("\"promise\"", "\"goal\"")
}

/// `/.foreman` becomes `/.practorum` in the text files of a moved folder, and JSON files take the track feature's
/// current words (a chat's messages stay as written); git checkouts inside are left alone.
fn rewrite_paths(dir: &Path) {
    let (from, to) = (format!("/.{OLD}"), format!("/.{NEW}"));
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if !p.join(".git").exists() && e.file_name() != "worktrees" {
                rewrite_paths(&p);
            }
        } else if kind.is_file() && e.metadata().is_ok_and(|m| m.len() < 32 << 20) {
            if let Ok(text) = fs::read_to_string(&p) {
                let name = e.file_name().to_string_lossy().into_owned();
                let json = (name.ends_with(".json") || name.ends_with(".jsonl")) && name != "messages.jsonl";
                let new = if json { new_terms(&text) } else { text.clone() }.replace(&from, &to);
                if new != text {
                    let _ = fs::write(&p, new);
                }
            }
        }
    }
}

/// The repos the app knows: its projects and the repos of the runs it started.
fn repos(state: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Ok(v) = fs::read_to_string(state.join("projects.json")).map(|t| serde_json::from_str::<serde_json::Value>(&t).unwrap_or_default()) {
        for p in v["projects"].as_array().into_iter().flatten() {
            if let Some(r) = p["repo"].as_str() {
                out.push(PathBuf::from(r));
            }
        }
    }
    let sep = format!("/.{NEW}/");
    for line in fs::read_to_string(state.join("own-runs.txt")).unwrap_or_default().lines() {
        if let Some((repo, _)) = line.split_once(&sep) {
            out.push(PathBuf::from(repo));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// `<repo>/.foreman` becomes `<repo>/.practorum`, and git learns where its worktrees went.
fn repo_folder(repo: &Path) {
    let (old, new) = (repo.join(format!(".{OLD}")), repo.join(format!(".{NEW}")));
    // the repo's content may be a link: what it leads to is not a run folder, and `rewrite_paths` would change files there
    if old.is_symlink() || new.is_symlink() || !move_folder(&old, &new) {
        return;
    }
    let mut worktrees = Vec::new();
    find_worktrees(&new, 3, &mut worktrees);
    if !worktrees.is_empty() {
        let _ = Command::new("git").arg("-C").arg(repo).args(["worktree", "repair"]).args(&worktrees).no_grants().output();
    }
}

/// Folders with a `.git` file (a worktree's link to its repo), at most `depth` levels down.
fn find_worktrees(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if p.join(".git").is_file() {
            out.push(p);
        } else {
            find_worktrees(&p, depth - 1, out);
        }
    }
}

/// The web view keeps its storage per app id (bundled) or binary name (dev build): the old one is copied over. A new
/// one already there (an earlier start, before this ran) is kept aside as `<name>.before-rename`, not merged: its
/// storage is a database.
fn web_storage(home: &Path) {
    let webkit = home.join("Library/WebKit");
    for (old, new) in [(format!("dev.{OLD}.desktop"), format!("dev.{NEW}.desktop")), (OLD.to_string(), NEW.to_string())] {
        let (old, new) = (webkit.join(old), webkit.join(new));
        let aside = PathBuf::from(format!("{}.before-rename", new.display()));
        if !old.is_dir() || aside.exists() {   // an aside copy: an earlier start already brought the old storage over
            continue;
        }
        if new.exists() && fs::rename(&new, &aside).is_err() {
            continue;
        }
        let _ = fs::rename(&old, &new);
    }
}

/// The accounts of one Keychain service, read from the login keychain's item list (no secrets in it).
fn accounts(service: &str) -> Vec<String> {
    let Ok(out) = Command::new("/usr/bin/security").arg("dump-keychain").output() else { return Vec::new() };
    accounts_in(&String::from_utf8_lossy(&out.stdout), service)
}

fn accounts_in(dump: &str, service: &str) -> Vec<String> {
    let value = |line: &str, key: &str| {
        line.trim().strip_prefix(&format!("\"{key}\"<blob>=\"")).and_then(|v| v.strip_suffix('"')).map(str::to_string)
    };
    let mut out = Vec::new();
    for item in dump.split("keychain: ") {
        let lines: Vec<&str> = item.lines().collect();
        if lines.iter().any(|l| value(l, "svce").as_deref() == Some(service)) {
            if let Some(acct) = lines.iter().find_map(|l| value(l, "acct")) {
                out.push(acct);
            }
        }
    }
    out
}

/// Each item of `old` is written under `new` and then deleted from `old`.
fn keychain(old: &str, new: &str) {
    let (from, to) = (SystemKeychain { service: old.into() }, SystemKeychain { service: new.into() });
    for acct in accounts(old) {
        if let Ok(Some(secret)) = from.get(&acct) {
            if to.get(&acct).is_ok_and(|v| v.is_none()) && to.set(&acct, &secret).is_ok() {
                let _ = from.delete(&acct);
            }
        }
    }
}

/// The old closed-app launch agent goes; when it was on, the new one takes its place with the same engine location.
#[cfg(unix)]
fn launch_agent(home: &Path) {
    let file = home.join(format!("Library/LaunchAgents/dev.{OLD}.desktop.loops.plist"));
    let Ok(text) = fs::read_to_string(&file) else { return };
    let uid = unsafe { libc::getuid() };
    let _ = Command::new("/bin/launchctl").args(["bootout", &format!("gui/{uid}/dev.{OLD}.desktop.loops")]).output();
    let _ = fs::remove_file(&file);
    let engine = text.split_once(&format!("<key>{}_HOME</key><string>", OLD.to_uppercase()))
        .and_then(|(_, rest)| rest.split_once("</string>")).map(|(v, _)| v.replace("&amp;", "&")).unwrap_or_default();
    let _ = crate::background::set_background_loops(true, Some(engine).filter(|e| !e.is_empty()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_repos_run_folder_that_is_a_link_is_left_alone() {
        let root = crate::tests::tmp("migrate-link");
        let (repo, away) = (root.join("repo"), root.join("away"));
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&away).unwrap();
        fs::write(away.join("notes.txt"), "/x/.foreman/y").unwrap();
        std::os::unix::fs::symlink(&away, repo.join(".foreman")).unwrap();
        repo_folder(&repo);
        assert!(repo.join(".foreman").is_symlink() && !repo.join(".practorum").exists());
        fs::remove_file(repo.join(".foreman")).unwrap();
        fs::create_dir_all(repo.join(".foreman")).unwrap();
        fs::write(repo.join(".foreman/planted"), "x").unwrap();
        std::os::unix::fs::symlink(&away, repo.join(".practorum")).unwrap();
        repo_folder(&repo);
        assert!(!away.join("planted").exists());
        assert_eq!(fs::read_to_string(away.join("notes.txt")).unwrap(), "/x/.foreman/y");
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("practorum-migrate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_state_folder_and_its_paths_move_once() {
        let home = tmp("home");
        let old = home.join(".foreman");
        fs::create_dir_all(old.join("chats/a")).unwrap();
        fs::write(old.join("own-runs.txt"), "/r/.foreman/run-1\n").unwrap();
        fs::write(old.join("chats/a/meta.json"), r#"{"cwd":"/r/.foreman/chat-a"}"#).unwrap();
        let state = home.join(".practorum");
        assert!(move_folder(&old, &state));
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(state.join("own-runs.txt")).unwrap(), "/r/.practorum/run-1\n");
        assert!(fs::read_to_string(state.join("chats/a/meta.json")).unwrap().contains("/r/.practorum/chat-a"));
    }

    #[test]
    #[cfg(unix)]
    fn an_old_folder_merges_into_a_new_one_already_there_without_overwriting() {
        let home = tmp("merge");
        let (old, new) = (home.join(".foreman"), home.join(".practorum"));
        fs::create_dir_all(old.join("chats/a")).unwrap();
        fs::write(old.join("connectors.json"), "{}").unwrap();
        fs::write(old.join("inbox.json"), "old").unwrap();
        fs::write(old.join("own-runs.txt"), "/r/.foreman/run-1\n/r/.practorum/run-2\n").unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("inbox.json"), "new").unwrap();
        fs::write(new.join("own-runs.txt"), "/r/.practorum/run-2\n").unwrap();
        assert!(move_folder(&old, &new));
        assert!(new.join("chats/a").is_dir() && new.join("connectors.json").is_file());
        assert_eq!(fs::read_to_string(new.join("inbox.json")).unwrap(), "new", "what the new folder has is kept");
        assert_eq!(fs::read_to_string(old.join("inbox.json")).unwrap(), "old", "and the old copy stays where it was");
        assert_eq!(fs::read_to_string(new.join("own-runs.txt")).unwrap(), "/r/.practorum/run-2\n/r/.practorum/run-1\n");

        fs::create_dir_all(old.join("chats/b")).unwrap();   // a folder both have merges inside
        fs::write(old.join("chats/b/meta.json"), "{}").unwrap();
        assert!(move_folder(&old, &new));
        assert!(new.join("chats/a").is_dir() && new.join("chats/b/meta.json").is_file());

        let outside = home.join("outside");   // a link in either folder is never followed
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, new.join("x")).unwrap();
        fs::create_dir_all(old.join("x")).unwrap();
        fs::write(old.join("x/planted"), "").unwrap();
        fs::write(outside.join("own-runs.txt"), "mine\n").unwrap();
        fs::remove_file(new.join("own-runs.txt")).unwrap();
        std::os::unix::fs::symlink(outside.join("own-runs.txt"), new.join("own-runs.txt")).unwrap();
        fs::write(old.join("own-runs.txt"), "/r/.foreman/run-3\n").unwrap();
        move_folder(&old, &new);
        assert!(!outside.join("planted").exists());
        assert_eq!(fs::read_to_string(outside.join("own-runs.txt")).unwrap(), "mine\n");
    }

    #[test]
    fn the_old_web_storage_replaces_a_new_one_which_is_kept_aside() {
        let home = tmp("webkit");
        let w = home.join("Library/WebKit");
        fs::create_dir_all(w.join("dev.foreman.desktop/WebsiteData")).unwrap();
        fs::write(w.join("dev.foreman.desktop/WebsiteData/ls"), "old settings").unwrap();
        fs::create_dir_all(w.join("dev.practorum.desktop")).unwrap();
        fs::write(w.join("dev.practorum.desktop/x"), "earlier start").unwrap();
        web_storage(&home);
        assert_eq!(fs::read_to_string(w.join("dev.practorum.desktop/WebsiteData/ls")).unwrap(), "old settings");
        assert_eq!(fs::read_to_string(w.join("dev.practorum.desktop.before-rename/x")).unwrap(), "earlier start");
        fs::write(w.join("dev.practorum.desktop/WebsiteData/ls"), "used since").unwrap();
        fs::create_dir_all(w.join("dev.foreman.desktop")).unwrap();
        web_storage(&home);
        assert_eq!(fs::read_to_string(w.join("dev.practorum.desktop/WebsiteData/ls")).unwrap(), "used since", "once only");
        assert_eq!(fs::read_to_string(w.join("dev.practorum.desktop.before-rename/x")).unwrap(), "earlier start");
    }

    #[test]
    fn a_repos_run_folder_moves_and_its_worktrees_still_work() {
        let repo = tmp("repo");
        let git = |dir: &Path, args: &[&str]| Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "x"]);
        git(&repo, &["worktree", "add", "-q", ".foreman/run-1/wt", "-b", "w"]);
        fs::write(repo.join(".foreman/run-1/state.json"), format!(r#"{{"wt":"{}/.foreman/run-1/wt"}}"#, repo.display())).unwrap();
        repo_folder(&repo);
        let wt = repo.join(".practorum/run-1/wt");
        assert!(wt.join(".git").is_file());
        assert!(String::from_utf8_lossy(&git(&wt, &["status", "--short", "--branch"]).stdout).contains("## w"), "git still sees the worktree");
        assert!(fs::read_to_string(repo.join(".practorum/run-1/state.json")).unwrap().contains("/.practorum/run-1/wt"));
    }

    #[test]
    fn the_track_features_earlier_files_and_words_move() {
        let home = tmp("terms");
        let old = home.join(".foreman");
        fs::create_dir_all(old.join("workstreams/w1/ledgers")).unwrap();
        fs::write(old.join("workstreams/w1/ledgers/L1.json"), r#"{"kind": "promise", "title": "Ship"}"#).unwrap();
        fs::write(old.join("workstreams/w1/ledger.jsonl"), "{}\n").unwrap();
        fs::write(old.join("workstream-defaults.json"), "{}").unwrap();
        fs::create_dir_all(old.join("chats/c1")).unwrap();
        fs::write(old.join("chats/c1/meta.json"), r#"{"workstream": "w1"}"#).unwrap();
        fs::write(old.join("chats/c1/messages.jsonl"), r#"{"text": "the workstream ledger"}"#).unwrap();
        let state = home.join(".practorum");
        move_folder(&old, &state);
        track_files(&state);
        assert_eq!(fs::read_to_string(state.join("tracks/w1/logbooks/L1.json")).unwrap(), r#"{"kind": "goal", "title": "Ship"}"#);
        assert!(state.join("tracks/w1/logbook.jsonl").is_file() && state.join("track-defaults.json").is_file());
        assert_eq!(fs::read_to_string(state.join("chats/c1/meta.json")).unwrap(), r#"{"track": "w1"}"#);
        assert!(fs::read_to_string(state.join("chats/c1/messages.jsonl")).unwrap().contains("workstream ledger"), "what was said stays");
    }

    #[test]
    fn accounts_come_from_the_items_of_one_service() {
        let dump = "keychain: \"/k\"\nattributes:\n    \"acct\"<blob>=\"gh/TOKEN\"\n    \"svce\"<blob>=\"foreman.connectors\"\n\
                    keychain: \"/k\"\nattributes:\n    \"acct\"<blob>=\"x\"\n    \"svce\"<blob>=\"other\"\n";
        assert_eq!(accounts_in(dump, "foreman.connectors"), vec!["gh/TOKEN".to_string()]);
        assert!(accounts_in(dump, "foreman.providers").is_empty());
    }
}
