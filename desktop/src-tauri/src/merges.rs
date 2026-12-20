// Merges that wait for the user's yes (the engine's `--merge-approval`: off, high or always).
//
// The engine records `{"event":"merge_waiting","feature","risk","reasons","files","lines","base","commit"}` and goes on
// with the other features; the app shows a card for it and writes the answer to `<run>/merge/<feature>.json` as
// `{"ok","note","commit"}`. `commit` is the one the card showed: the engine ignores an answer to any other, one behind a
// link and one that git tracks, says so in a `warning` record, deletes the file and waits on. An answer that counts is
// recorded as `merge_answer`; it is taken once the builds in progress have ended, and after a pause.

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use crate::{event, permissions, read_json, run_state_unlocked, stand, state_dir, state_lock, valid_feature_id};

/// The merges that wait in `log` (a run's records in order), each its newest `merge_waiting` record, with the last
/// `warning` about it: why an answer did not count, or why it asks again. The same rule as `waiting` in practorum/risk.py.
pub(crate) fn waits(log: &[Value]) -> Vec<Value> {
    let mut asked: Vec<(&str, Option<&Value>, &Value)> = Vec::new();
    for r in log {
        let Some(feature) = r["feature"].as_str() else { continue };
        let at = asked.iter().position(|(f, ..)| *f == feature);
        match (event(r), at) {
            (Some("merge_waiting"), None) => asked.push((feature, Some(r), &Value::Null)),
            (Some("merge_waiting"), Some(i)) => asked[i].1 = Some(r),
            // kept for now: a branch that moved meanwhile makes the engine warn and ask once more
            (Some("merge_answer"), Some(i)) => (asked[i].1, asked[i].2) = (None, &Value::Null),
            (Some("warning"), Some(i)) => asked[i].2 = &r["text"],
            (Some("merged" | "feature_failed" | "feature_skipped" | "spawn"), Some(i)) => { asked.remove(i); }
            _ => {}
        }
    }
    asked.into_iter().filter_map(|(_, rec, warning)| {
        let mut rec = rec?.clone();
        rec["warning"] = warning.clone();
        Some(rec)
    }).collect()
}

/// The answer to `wait` that the engine has not taken yet.
fn answered(space: &Path, wait: &Value) -> Option<bool> {
    let feature = wait["feature"].as_str().filter(|f| valid_feature_id(f))?;
    let got = read_json(&space.join("merge").join(format!("{feature}.json")))?;
    got["ok"].as_bool().filter(|_| got["commit"] == wait["commit"])
}

/// The merges of a run that wait for an answer now, as `<feature>@<commit>`.
pub(crate) fn open(space: &Path) -> Vec<String> {
    stand(space).1.iter().filter(|w| answered(space, w).is_none())
        .map(|w| format!("{}@{}", w["feature"].as_str().unwrap_or(""), w["commit"].as_str().unwrap_or(""))).collect()
}

/// What the cards of a live run show; `answered` is the user's answer until the engine takes it, else null.
pub(crate) fn cards(space: &Path, status: &str) -> Vec<Value> {
    if !matches!(status, "merge_waiting" | "paused" | "running") {
        return Vec::new();   // no engine waits for it
    }
    let waits = stand(space).1;
    if waits.is_empty() {
        return Vec::new();
    }
    let plan = read_json(&space.join("documents").join("features.json")).unwrap_or_default();
    waits.iter().map(|w| {
        let f = plan["features"].as_array().into_iter().flatten().find(|f| f["id"] == w["feature"]).unwrap_or(&Value::Null);
        let checks: Vec<Value> = f["checks"].as_array().into_iter().flatten()
            .map(|c| json!({ "id": c["id"], "kind": c["kind"], "status": c["status"] })).collect();
        json!({ "feature": w["feature"], "description": f["description"].as_str().unwrap_or(""), "risk": w["risk"],
                "reasons": w["reasons"], "files": w["files"], "lines": w["lines"], "base": w["base"], "commit": w["commit"],
                "warning": w["warning"], "checks": checks, "answered": answered(space, w) })
    }).collect()
}

/// Write the user's answer to a merge, only for a run this app started in a trusted repo, and only for the commit that
/// was shown while it still waits. One answer each.
pub(crate) fn answer_in(state: &Path, space: &str, feature: &str, commit: &str, ok: bool, note: &str) -> Result<(), String> {
    crate::own_run_in(state, space)?;
    if !valid_feature_id(feature) {
        return Err("bad feature".into());
    }
    let sp = Path::new(space);
    // the engine ignores an answer behind a link, so it is not written there either
    let repo = sp.parent().and_then(Path::parent).ok_or("bad run space")?.canonicalize().map_err(|e| e.to_string())?;
    let here = repo.join(".practorum").join(sp.file_name().unwrap_or_default());
    if sp.canonicalize().ok() != Some(here) || fs::symlink_metadata(sp.join("merge")).is_ok_and(|m| !m.is_dir()) {
        return Err("the run's folder is behind a link, so the answer cannot count: make .practorum a real folder in the project".into());
    }
    let _guard = state_lock();   // two windows, or the phone: the first answer stands
    if !matches!(run_state_unlocked(sp, crate::engine_alive), "merge_waiting" | "paused" | "running") {
        return Err(format!("{feature} does not wait for an answer: the run is not working"));
    }
    let wait = stand(sp).1.into_iter().find(|w| w["feature"] == feature).ok_or_else(|| format!("{feature} does not wait for an answer"))?;
    if wait["commit"] != commit {
        return Err(format!("{feature} changed since you looked at it: look at the new version, then answer"));
    }
    if answered(sp, &wait).is_some() {
        return Err(format!("{feature} already has an answer"));
    }
    permissions::write_json(&sp.join("merge").join(format!("{feature}.json")), &json!({ "ok": ok, "note": note.trim(), "commit": commit }))
}

fn set_default_in(state: &Path, value: &str) -> Result<(), String> {
    if !matches!(value, "off" | "high" | "always") {
        return Err("ask before a merge is off, high or always".into());
    }
    permissions::write_json(&state.join("merge-approval.json"), &json!({ "default": value }))
}

/// Keep the choice in Settings where the engine reads it (practorum/risk.py `default_approval`): an automation that a
/// schedule starts asks as Settings say, also while the app is closed.
#[tauri::command(async)]
pub fn set_merge_default(value: String) -> Result<(), String> {
    set_default_in(&state_dir(), &value)
}

/// The choice kept for the engine; none when it was never set, "always" when it cannot be read, as the engine takes it.
#[tauri::command(async)]
pub fn merge_default() -> Option<String> {
    default_in(&state_dir())
}

fn default_in(state: &Path) -> Option<String> {
    let file = state.join("merge-approval.json");
    if fs::metadata(&file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return None;
    }
    let kept = read_json(&file).and_then(|v| v["default"].as_str().map(String::from));
    Some(kept.filter(|v| matches!(v.as_str(), "off" | "high" | "always")).unwrap_or_else(|| "always".into()))
}

/// Merge (`ok`) or Send back, with the note the builder gets.
#[tauri::command(async)]
pub fn answer_merge(space: String, feature: String, commit: String, ok: bool, note: Option<String>) -> Result<(), String> {
    answer_in(&state_dir(), &space, &feature, &commit, ok, note.as_deref().unwrap_or(""))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::run_state;
    use crate::tests::{engine_home, fake_engine, has, run_folder, tmp, wait_for};
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::process::Command;

    fn ask(feature: &str, commit: &str) -> String {
        json!({ "event": "merge_waiting", "feature": feature, "risk": "high", "reasons": ["touches sign-in: a.py"],
                "files": 2, "lines": 40, "base": "b0", "commit": commit }).to_string()
    }

    fn add(space: &Path, record: &str) {
        let file = space.join("sessions").join("orch").join("records.jsonl");
        writeln!(fs::File::options().append(true).open(file).unwrap(), "{record}").unwrap();
    }

    /// A live run the app started in a trusted repo: (state folder, its space, the engine).
    fn own_run(name: &str, records: &[&str]) -> (PathBuf, PathBuf, std::process::Child) {
        let (state, space, engine) = (tmp(&format!("{name}-state")), run_folder(name, records), fake_engine());
        fs::write(space.join("run.pid"), engine.id().to_string()).unwrap();
        fs::write(state.join("own-runs.txt"), format!("{}\n", space.canonicalize().unwrap().display())).unwrap();
        let repo = space.parent().unwrap().parent().unwrap().to_string_lossy().into_owned();
        permissions::set_trust_in(&state, &repo, Some(true)).unwrap();
        (state, space, engine)
    }

    #[test]
    fn what_waits_comes_from_the_records_in_order() {
        let of = |rs: &[&str]| waits(&rs.iter().map(|r| serde_json::from_str(r).unwrap()).collect::<Vec<Value>>()).iter()
            .map(|w| format!("{}@{} {}", w["feature"].as_str().unwrap(), w["commit"].as_str().unwrap(), w["warning"].as_str().unwrap_or("-")))
            .collect::<Vec<_>>();
        let (a, a2, b) = (ask("a", "c1"), ask("a", "c2"), ask("b", "c3"));
        assert_eq!(of(&[&a, &b]), ["a@c1 -", "b@c3 -"]);
        assert_eq!(of(&[&a, r#"{"event":"resume_start"}"#, &a]), ["a@c1 -"], "asked again after a resume: one card");
        for over in ["merged", "feature_failed", "feature_skipped", "spawn", "merge_answer"] {
            assert_eq!(of(&[&a, &b, &format!(r#"{{"event":"{over}","feature":"a"}}"#)]), ["b@c3 -"], "{over}");
        }
        let ignored = r#"{"event":"warning","feature":"a","text":"an answer is ignored"}"#;
        assert_eq!(of(&[&a, ignored]), ["a@c1 an answer is ignored"], "an answer that did not count: it waits on");
        let yes = r#"{"event":"merge_answer","feature":"a","ok":true,"note":""}"#;
        let moved = r#"{"event":"warning","feature":"a","text":"it asks again"}"#;
        assert_eq!(of(&[&a, ignored, yes]), [""; 0]);
        assert_eq!(of(&[&a, ignored, yes, moved, &a2]), ["a@c2 it asks again"], "the branch moved: the new commit, and why");
        assert_eq!(of(&[r#"{"event":"warning","feature":"a","text":"old"}"#, &a]), ["a@c1 -"], "a warning from before is not about the merge");
    }

    #[test]
    fn the_engine_reads_the_choice_in_settings_from_the_state_folder() {
        if !has("python3") {
            return;
        }
        let (state, repo) = (tmp("merge-default"), tmp("merge-default-repo"));
        let of_project = || {
            let code = "import pathlib, sys; from practorum import risk; print(risk.default_approval(sys.argv[1], pathlib.Path(sys.argv[2])))";
            let out = Command::new("python3").args(["-B", "-c", code]).arg(&repo).arg(&state).current_dir(engine_home()).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        permissions::write_json(&state.join("projects.json"), &json!({ "projects": [{ "name": "p", "repo": repo, "defaults": {} }] })).unwrap();
        assert_eq!((of_project().as_str(), default_in(&state)), ("off", None), "nothing was chosen");
        set_default_in(&state, "high").unwrap();
        assert_eq!(of_project(), "high");
        assert!(set_default_in(&state, "sometimes").is_err());
        assert_eq!((of_project().as_str(), default_in(&state).as_deref()), ("high", Some("high")), "a refused one changes nothing");
        for damaged in ["{", "[]", r#"{"default": "sometimes"}"#] {
            fs::write(state.join("merge-approval.json"), damaged).unwrap();
            assert_eq!((of_project().as_str(), default_in(&state).as_deref()), ("always", Some("always")), "{damaged}");
        }
        set_default_in(&state, "off").unwrap();
        assert_eq!(of_project(), "off");
    }

    #[test]
    fn a_run_waits_for_a_merge_until_each_has_an_answer() {
        let (state, space, mut engine) = own_run("merge-state", &[&ask("a", "c1"), &ask("b", "c2")]);
        let sp = space.to_string_lossy().into_owned();
        fs::create_dir_all(space.join("documents")).unwrap();
        fs::write(space.join("documents").join("features.json"), json!({ "features": [{ "id": "a", "description": "Sign in",
            "checks": [{ "id": "a1", "kind": "tests_pass", "status": "pass", "detail": "x" }] }] }).to_string()).unwrap();
        assert_eq!(run_state(&space), "merge_waiting");
        assert_eq!(open(&space), ["a@c1", "b@c2"]);
        let shown = cards(&space, "merge_waiting");
        assert_eq!(shown[0], json!({ "feature": "a", "description": "Sign in", "risk": "high", "reasons": ["touches sign-in: a.py"], "files": 2,
                                     "lines": 40, "base": "b0", "commit": "c1", "warning": null, "answered": null,
                                     "checks": [{ "id": "a1", "kind": "tests_pass", "status": "pass" }] }));
        answer_in(&state, &sp, "a", "c1", true, "").unwrap();
        assert_eq!((run_state(&space), open(&space)), ("merge_waiting", vec!["b@c2".into()]), "the other one waits");
        answer_in(&state, &sp, "b", "c2", false, "use the other table").unwrap();
        assert_eq!(run_state(&space), "running", "nothing waits for the user");
        assert_eq!(cards(&space, "running").iter().map(|c| c["answered"].clone()).collect::<Vec<_>>(), [json!(true), json!(false)], "until the engine takes them");
        fs::write(space.join("run.pause"), "1").unwrap();
        assert_eq!((run_state(&space), cards(&space, "paused").len()), ("paused", 2));
        fs::remove_file(space.join("run.pause")).unwrap();
        // the engine ignored one: it deletes the file and waits on
        add(&space, r#"{"event":"warning","feature":"b","text":"an answer to the merge of b is ignored: it is behind a link"}"#);
        fs::remove_file(space.join("merge").join("b.json")).unwrap();
        assert_eq!((run_state(&space), open(&space)), ("merge_waiting", vec!["b@c2".into()]));
        assert!(cards(&space, "merge_waiting")[1]["warning"].as_str().unwrap().contains("behind a link"));
        let _ = engine.kill();
        let _ = engine.wait();
        assert_eq!(run_state(&space), "failed", "no engine waits");
        assert!(cards(&space, "failed").is_empty());
    }

    #[test]
    fn an_answer_holds_the_commit_that_was_shown_and_counts_once() {
        let (state, space, mut engine) = own_run("merge-answer", &[&ask("a", "c1"), &ask("b", "c2")]);
        let sp = space.to_string_lossy().into_owned();
        let file = space.join("merge").join("a.json");
        let no = |feature: &str, commit: &str| answer_in(&state, &sp, feature, commit, true, "").unwrap_err();
        assert!(no("a", "c0").contains("changed since"), "the card showed an older commit");
        assert!(no("gone", "c1").contains("does not wait"));
        assert!(no("../a", "c1").contains("bad"));
        assert!(!file.exists());
        answer_in(&state, &sp, "a", "c1", false, "  keep the old name \n").unwrap();
        assert_eq!(read_json(&file).unwrap(), json!({ "ok": false, "note": "keep the old name", "commit": "c1" }));
        assert_eq!(fs::read_dir(space.join("merge")).unwrap().count(), 1, "written beside it and renamed: nothing is left");
        assert!(no("a", "c1").contains("already"), "a second answer");
        assert_eq!(read_json(&file).unwrap()["ok"], false, "the first one stands");
        // the file of an older commit is not an answer to this one
        add(&space, &ask("a", "c3"));
        answer_in(&state, &sp, "a", "c3", true, "").unwrap();
        assert_eq!(read_json(&file).unwrap(), json!({ "ok": true, "note": "", "commit": "c3" }));
        // an engine that ended takes no answer
        let _ = engine.kill();
        let _ = engine.wait();
        assert!(no("b", "c2").contains("does not wait"));
    }

    #[test]
    fn an_answer_is_only_for_a_run_of_this_app_and_never_goes_through_a_link() {
        let (state, space, mut engine) = own_run("merge-own", &[&ask("a", "c1")]);
        let sp = space.to_string_lossy().into_owned();
        let other = tmp("merge-other-state");
        assert!(answer_in(&other, &sp, "a", "c1", true, "").unwrap_err().contains("did not start"));
        assert!(answer_in(&state, "/etc", "a", "c1", true, "").is_err());
        #[cfg(unix)]
        {
            let away = tmp("merge-away");
            std::os::unix::fs::symlink(&away, space.join("merge")).unwrap();
            assert!(answer_in(&state, &sp, "a", "c1", true, "").unwrap_err().contains("link"));
            assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
            fs::remove_file(space.join("merge")).unwrap();
            // `.practorum` itself a link in the repo: the engine would ignore it, so the app says so at once
            let runs = space.parent().unwrap();
            let moved = tmp("merge-moved").join(".practorum");
            fs::rename(runs, &moved).unwrap();
            std::os::unix::fs::symlink(&moved, runs).unwrap();
            let real = space.canonicalize().unwrap();
            fs::write(state.join("own-runs.txt"), format!("{}\n", real.display())).unwrap();
            permissions::set_trust_in(&state, &real.parent().unwrap().parent().unwrap().to_string_lossy(), Some(true)).unwrap();
            assert!(answer_in(&state, &sp, "a", "c1", true, "").unwrap_err().contains("link"));
            assert!(!real.join("merge").exists());
        }
        let _ = engine.kill();
        let _ = engine.wait();
    }

    /// The engine itself, no agent: it waits, takes the app's answers, merges after a yes and builds again after a no.
    #[test]
    fn the_engine_merges_after_a_yes_and_builds_again_after_a_no() {
        if !has("python3") || !has("git") {
            return;
        }
        let (repo, state) = (tmp("merge-real"), tmp("merge-real-state"));
        let git = |args: &[&str]| {
            let out = Command::new("git").current_dir(&repo).args(args).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        git(&["init", "-q"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "init"]);
        let mut cmd = crate::engine_py(&engine_home());
        cmd.arg("run").arg("--engine").arg("fake").args(crate::run_option_args(&crate::RunOptions {
            merge_approval: Some("always".into()), max_attempts: Some(2), allow_no_e2e: Some(true), ..Default::default() }).unwrap());
        let brief = "one :: create one.txt :: writefile one.txt = one";
        let sp = crate::launch_run(cmd, &repo.to_string_lossy(), brief).unwrap();
        let space = PathBuf::from(&sp);
        fs::write(state.join("own-runs.txt"), format!("{}\n", space.canonicalize().unwrap().display())).unwrap();
        permissions::set_trust_in(&state, &repo.to_string_lossy(), Some(true)).unwrap();
        let why = || fs::read_to_string(space.join("engine.log")).unwrap_or_default();
        let records = |name: &str| crate::read_log(&space).into_iter().filter(|r| event(r) == Some(name)).collect::<Vec<_>>();

        assert!(wait_for(60, || run_state(&space) == "merge_waiting"), "{}", why());
        let card = cards(&space, "merge_waiting").remove(0);
        assert_eq!((card["feature"].as_str(), card["files"].as_u64(), card["checks"][0]["status"].as_str()), (Some("one"), Some(1), Some("pass")), "{card}");
        assert_eq!(git(&["show", &format!("{}:one.txt", card["commit"].as_str().unwrap())]), "one", "the commit shown is there to read");
        assert!(!repo.join("one.txt").exists(), "not merged before the yes");
        answer_in(&state, &sp, "one", card["commit"].as_str().unwrap(), false, "call it two").unwrap();

        assert!(wait_for(60, || records("merge_waiting").len() == 2 && run_state(&space) == "merge_waiting"), "{}", why());
        assert!(!repo.join("one.txt").exists(), "a no merges nothing");
        assert_eq!((records("merge_answer")[0]["ok"].as_bool(), records("merge_answer")[0]["note"].as_str()), (Some(false), Some("call it two")));
        assert!(records("feature_failed").iter().any(|r| r.to_string().contains("sent it back: call it two")), "the builder gets the note");
        let card = cards(&space, "merge_waiting").remove(0);
        assert_eq!((&card["answered"], &card["warning"]), (&Value::Null, &Value::Null), "a new question");
        answer_in(&state, &sp, "one", card["commit"].as_str().unwrap(), true, "").unwrap();

        assert!(wait_for(60, || !matches!(run_state(&space), "running" | "merge_waiting")), "{}", why());
        assert_eq!(run_state(&space), "done", "{}", why());
        assert_eq!(fs::read_to_string(repo.join("one.txt")).unwrap().trim(), "one");
        assert!(cards(&space, "done").is_empty() && stand(&space).1.is_empty());
    }
}
