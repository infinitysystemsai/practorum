// Repeating loops inside a chat: a prompt sent again on an interval while the app runs.
// The loop lives in the chat's meta.json (`loop`); a ticker sends its prompt through the normal chat turn
// (`send_chat`, with the engine, model, autonomy and effort the chat had when it started) whenever the chat is idle
// and the time has come. It ends after `max` runs, when a reply contains `until`, when a turn fails or is stopped,
// or when the user stops it.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::chat_tools::update_meta;
use super::{append_message, chat_dir, chat_state, chats_root, event, permissions, read_json, state_dir};

const TICK: Duration = Duration::from_secs(5);
const MIN_EVERY: u64 = 60;
const MAX_EVERY: u64 = 7 * 24 * 3600;
const MAX_RUNS: u64 = 100;
const GOAL_RUNS: u64 = 50;   // a goal (no wait between turns) stops after this many, marker or not
const GOAL_USD: f64 = 20.0;   // a goal's spend limit when the app sends none (Settings › Chats sets it)
const GOAL_USD_MAX: f64 = 1000.0;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// When a loop's first run is due: `at` when it is later today or within a week, else now.
fn first_run(at: Option<u64>, now: u64) -> u64 {
    at.filter(|a| *a > now && *a <= now + MAX_EVERY).unwrap_or(now)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn start_loop(id: String, prompt: String, every: u64, max: u64, until: Option<String>, engine: String,
                  model: Option<String>, autonomy: Option<String>, effort: Option<String>, at: Option<u64>,
                  max_usd: Option<f64>) -> Result<Value, String> {
    let mut settings = json!({ "engine": engine, "model": model.unwrap_or_default(), "autonomy": autonomy.unwrap_or_default(),
                               "effort": effort.unwrap_or_default() });
    if let Some(u) = max_usd {
        settings["max_usd"] = json!(u);
    }
    start_in(&chats_root(), &state_dir(), &id, &prompt, every, max, until.as_deref().unwrap_or(""), settings, first_run(at, now()))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn start_in(root: &Path, state: &Path, id: &str, prompt: &str, every: u64, max: u64, until: &str,
                       settings: Value, at: u64) -> Result<Value, String> {
    let dir = chat_dir(root, id)?;
    let meta = read_json(&dir.join("meta.json")).ok_or("no such chat")?;
    let prompt = prompt.trim();
    if prompt.is_empty() || prompt.len() > 20_000 {
        return Err("a loop needs a prompt (at most 20,000 characters)".into());
    }
    let goal = every == 0;
    if goal && until.trim().is_empty() {
        return Err("a goal needs the text that ends it: /goal <prompt> until <TEXT>".into());
    }
    if !goal && !(MIN_EVERY..=MAX_EVERY).contains(&every) {
        return Err("a loop runs every 1 minute to 7 days".into());
    }
    if !(1..=MAX_RUNS).contains(&max) {
        return Err(format!("a loop runs 1 to {MAX_RUNS} times"));
    }
    if until.len() > 200 {
        return Err("the stop text is at most 200 characters".into());
    }
    if let Some(u) = settings.get("max_usd") {
        if !u.as_f64().is_some_and(|u| (0.5..=GOAL_USD_MAX).contains(&u)) {
            return Err(format!("a goal's spend limit is 0.5 to {GOAL_USD_MAX:.0} USD"));
        }
    }
    // the same question a first message asks: a folder nobody decided on is asked about now, not at the first run
    permissions::chat_untrusted_in(state, meta["cwd"].as_str().unwrap_or(""), meta["untrusted"].as_bool().unwrap_or(false))?;
    let max = if goal { max.min(GOAL_RUNS) } else { max };
    let mut lp = json!({ "prompt": prompt, "every": every, "max": max, "until": until.trim(), "runs": 0, "pending": false,
                         "next": at, "started": at, "settings": settings });
    if goal {   // the spend of a goal counts from the thread's end now
        lp["from"] = json!(super::read_messages(&dir).len());
    }
    update_meta(&dir, |m| { m.insert("loop".into(), lp.clone()); })?;
    Ok(lp)
}

/// The chats with a loop, for the Automations page: {id, title, prompt, every, max, runs, next, paused}.
#[tauri::command(async)]
pub fn list_loops() -> Vec<Value> {
    list_in(&chats_root())
}

pub(crate) fn list_in(root: &Path) -> Vec<Value> {
    let mut out: Vec<Value> = fs::read_dir(root).into_iter().flatten().flatten().filter_map(|e| {
        let meta = read_json(&e.path().join("meta.json"))?;
        let lp = meta.get("loop").filter(|l| l.is_object())?;
        Some(json!({ "id": e.file_name().to_string_lossy(), "title": meta["title"], "prompt": lp["prompt"], "every": lp["every"],
                     "max": lp["max"], "runs": lp["runs"], "next": lp["next"], "paused": lp["paused"].as_bool() == Some(true) }))
    }).collect();
    out.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    out
}

#[tauri::command]
pub fn stop_loop(id: String) -> Result<(), String> {
    stop_loop_in(&chats_root(), &id)
}

pub(crate) fn stop_loop_in(root: &Path, id: &str) -> Result<(), String> {
    update_meta(&chat_dir(root, id)?, |m| { m.remove("loop"); })
}

/// Pause or resume a chat's loop. A pause keeps the wait that was left (`left`); a resume counts it again from now.
/// A turn running at pause time still ends and is judged (marker, max); no new one is sent while paused.
#[tauri::command]
pub fn pause_loop(id: String, paused: bool) -> Result<Value, String> {
    pause_in(&chats_root(), &id, paused, now())
}

pub(crate) fn pause_in(root: &Path, id: &str, paused: bool, now: u64) -> Result<Value, String> {
    let dir = chat_dir(root, id)?;
    let mut out = Value::Null;
    update_meta(&dir, |m| {
        let Some(l) = m.get_mut("loop").filter(|l| l.is_object()) else { return };
        let was = l["paused"].as_bool() == Some(true);
        if paused && !was {
            l["left"] = json!(l["next"].as_u64().unwrap_or(now).saturating_sub(now));
            l["paused"] = json!(true);
        } else if !paused && was {
            l["next"] = json!(now + l["left"].as_u64().unwrap_or(0));
            let o = l.as_object_mut().unwrap();
            o.remove("paused");
            o.remove("left");
        }
        out = l.clone();
    })?;
    if out.is_null() { Err("this chat has no loop".into()) } else { Ok(out) }
}

/// What a loop's turn sends: a goal's prompt also tells the agent the marker that ends it.
pub(crate) fn turn_prompt(lp: &Value) -> String {
    let prompt = lp["prompt"].as_str().unwrap_or("");
    match lp["until"].as_str().filter(|u| lp["every"].as_u64() == Some(0) && !u.is_empty()) {
        Some(until) => format!("{prompt}\n\n(When the goal is met, end your reply with {until}. Until then, never write {until}.)"),
        None => prompt.to_string(),
    }
}

/// What the last turn of a thread said, and why it counts as failed (None: it ended normally).
pub(crate) fn last_turn(msgs: &[Value], died: bool) -> (String, Option<&'static str>) {
    let from = msgs.iter().rposition(|m| event(m) == Some("turn_start")).map_or(0, |i| i + 1);
    let turn = &msgs[from..];
    let reply = turn.iter().rev().find(|m| event(m) == Some("agent_message"))
        .and_then(|m| m["text"].as_str()).unwrap_or("").to_string();
    let failed = if died || turn.last().is_some_and(|m| event(m) != Some("turn_done")) {
        Some("its turn stopped unexpectedly")
    } else if turn.iter().any(|m| event(m) == Some("error")) {
        Some("its turn failed")
    } else if turn.last().is_some_and(|m| m["stopped"].as_bool() == Some(true)) {
        Some("its turn was stopped")
    } else {
        None
    };
    (reply, failed)
}

#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Wait,
    /// send the prompt now
    Send,
    /// the run it sent ended well: schedule the next one
    Next,
    Stop(String),
}

/// The loop's next step at `now`: a pure rule, so it is tested with a fake clock.
pub(crate) fn step(lp: &Value, now: u64, busy: bool, reply: &str, failed: Option<&str>) -> Step {
    if busy {
        return Step::Wait;
    }
    let (runs, max) = (lp["runs"].as_u64().unwrap_or(0), lp["max"].as_u64().unwrap_or(1));
    if lp["pending"].as_bool() == Some(true) {
        let until = lp["until"].as_str().unwrap_or("");
        return if let Some(why) = failed {
            Step::Stop(why.to_string())
        } else if !until.is_empty() && reply.contains(until) {
            Step::Stop(format!("a reply contained \u{201c}{until}\u{201d}"))
        } else if runs >= max {
            Step::Stop(format!("{max} run{} done", if max == 1 { "" } else { "s" }))
        } else {
            Step::Next
        };
    }
    if lp["paused"].as_bool() != Some(true) && now >= lp["next"].as_u64().unwrap_or(0) { Step::Send } else { Step::Wait }
}

/// One pass over the chats with a loop. `send` starts a turn (the app's `send_chat`; a fake in tests).
pub(crate) fn tick(root: &Path, now: u64, send: &mut dyn FnMut(&str, &Value) -> Result<(), String>) {
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let dir = e.path();
        let Some(lp) = read_json(&dir.join("meta.json")).map(|m| m["loop"].clone()).filter(Value::is_object) else { continue };
        let id = e.file_name().to_string_lossy().into_owned();
        let (msgs, busy, died) = chat_state(&dir);
        let (reply, failed) = last_turn(&msgs, died);
        let mut lp = lp;
        // a second pass only after Next: a run already due (a goal, a run longer than its interval) is sent in this tick
        for _ in 0..2 {
            match step(&lp, now, busy, &reply, failed) {
                Step::Wait => break,
                Step::Next => {   // every N from the start of the last run; a run longer than that sends the next at once
                    if lp["every"].as_u64() == Some(0) {
                        let from = lp["from"].as_u64().unwrap_or(0) as usize;
                        let spent = super::tracks::cost(msgs.get(from..).unwrap_or(&[]));
                        let cap = lp["settings"]["max_usd"].as_f64().unwrap_or(GOAL_USD);
                        if spent >= cap {
                            end(&dir, &format!("the goal spent {spent:.2} USD, its limit is {cap:.2} USD"));
                            break;
                        }
                    }
                    let next = lp["sent"].as_u64().unwrap_or(now) + lp["every"].as_u64().unwrap_or(MIN_EVERY);
                    let _ = set_loop(&dir, |l| {
                        l["pending"] = json!(false);
                        l["next"] = json!(next);
                        if l["paused"].as_bool() == Some(true) {   // paused during that run: the resume waits what is left
                            l["left"] = json!(next.saturating_sub(now));
                        }
                    });
                    lp["pending"] = json!(false);
                    lp["next"] = json!(next);
                }
                Step::Send => {
                    let runs = lp["runs"].as_u64().unwrap_or(0);
                    if count_run(&dir, runs + 1, now) {
                        match send(&id, &lp) {
                            // the chat is busy for now (a side question, a turn sent by hand): the next tick tries again
                            Err(why) if why == super::TURN_RUNNING || why == super::SIDE_EDITING => {
                                let _ = set_loop(&dir, |l| { l["runs"] = json!(runs); l["pending"] = json!(false); });
                            }
                            Err(why) => end(&dir, &format!("its turn could not start: {why}")),
                            Ok(()) => {}
                        }
                    }
                    break;
                }
                Step::Stop(why) => {
                    end(&dir, &why);
                    break;
                }
            }
        }
    }
}

/// Count a run before its turn starts (a turn that ends at once still finds its run pending), unless the loop was
/// paused, stopped or already sent (another ticker) since the tick read it: decided from a fresh read under
/// meta.json's lock. True: send it.
fn count_run(dir: &Path, runs: u64, now: u64) -> bool {
    let mut counted = false;
    let saved = set_loop(dir, |l| {
        if l["paused"].as_bool() != Some(true) && l["pending"].as_bool() != Some(true) {
            l["runs"] = json!(runs);
            l["pending"] = json!(true);
            l["sent"] = json!(now);
            counted = true;
        }
    });
    saved.is_ok() && counted
}

fn set_loop(dir: &Path, change: impl FnOnce(&mut Value)) -> Result<(), String> {
    update_meta(dir, |m| { if let Some(l) = m.get_mut("loop") { change(l) } })
}

/// End a loop and say why in the thread (followed by `turn_done`: the chat stays idle).
fn end(dir: &Path, why: &str) {
    let _ = update_meta(dir, |m| { m.remove("loop"); });
    let _ = append_message(dir, json!({"event": "notice", "kind": "loop", "text": format!("Loop ended: {why}")}));
    let _ = append_message(dir, json!({"event": "turn_done"}));
}

/// Where a loop's turn runs the engine from: Settings' engine location, as a message sent by hand would.
fn turn_home() -> Option<String> {
    Some(super::tracks::engine_home())
}

/// A loop's next turn, through the normal chat turn with the loop's settings.
fn send(id: &str, lp: &Value) -> Result<(), String> {
    let s = &lp["settings"];
    let opt = |k: &str| s[k].as_str().filter(|v| !v.is_empty()).map(str::to_string);
    super::send_chat(id.to_string(), turn_prompt(lp), s["engine"].as_str().unwrap_or("claude-code").to_string(), opt("model"),
                     false, opt("autonomy"), opt("effort"), turn_home(), None, None)
}

/// The ticker: while the app runs, loops send their prompts through the normal chat turn.
pub fn start() {
    std::thread::spawn(|| loop {
        std::thread::sleep(TICK);
        tick(&chats_root(), now(), &mut send);
    });
}

/// One tick, for the closed-app launch agent (background.rs).
pub fn tick_once() {
    tick(&chats_root(), now(), &mut send);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn chat(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("practorum-loops-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("ab12")).unwrap();
        fs::write(root.join("ab12/meta.json"), json!({"id": "ab12", "cwd": ""}).to_string()).unwrap();
        fs::write(root.join("ab12/messages.jsonl"), "").unwrap();
        (root.clone(), root.join("state"))
    }

    fn lp(root: &Path) -> Value {
        read_json(&root.join("ab12/meta.json")).unwrap()["loop"].clone()
    }

    /// A finished turn, as the engine writes it.
    fn turn(root: &Path, reply: &str) {
        for r in [json!({"event": "turn_start"}), json!({"event": "user", "text": "check"}),
                  json!({"event": "agent_message", "text": reply}), json!({"event": "turn_done"})] {
            append_message(&root.join("ab12"), r).unwrap();
        }
    }

    #[test]
    fn a_loop_turn_runs_with_settings_engine_location() {
        crate::tracks::set_engine_home_for_test("/Users/me/practorum-engine");
        assert_eq!(turn_home(), Some("/Users/me/practorum-engine".to_string()));
        crate::managed::tests::company(serde_json::json!({ "DisableUpdates": true }));
        assert_eq!(crate::tracks::engine_home(), "", "where a company set anything, the engine is the app's own");
    }

    #[test]
    fn a_loop_can_start_at_a_later_time_within_a_week() {
        assert_eq!(first_run(Some(1500), 1000), 1500);
        assert_eq!(first_run(Some(900), 1000), 1000, "a time in the past starts now");
        assert_eq!(first_run(Some(1000 + 8 * 86400), 1000), 1000, "more than a week ahead starts now");
        assert_eq!(first_run(None, 1000), 1000);
    }

    #[test]
    fn a_loop_needs_a_prompt_a_sane_interval_and_a_max() {
        let (root, state) = chat("start");
        let s = json!({"engine": "claude-code", "autonomy": "low"});
        assert!(start_in(&root, &state, "ab12", " ", 600, 5, "", s.clone(), 0).is_err());
        assert!(start_in(&root, &state, "ab12", "go", 30, 5, "", s.clone(), 0).is_err());
        assert!(start_in(&root, &state, "ab12", "go", 600, 0, "", s.clone(), 0).is_err());
        assert!(start_in(&root, &state, "ab12", "go", 600, 101, "", s.clone(), 0).is_err());
        let l = start_in(&root, &state, "ab12", " check CI ", 600, 3, " DONE ", s, 1000).unwrap();
        assert_eq!((l["prompt"].as_str(), l["until"].as_str(), l["next"].as_u64()), (Some("check CI"), Some("DONE"), Some(1000)));
        assert_eq!(lp(&root)["settings"]["autonomy"], "low");
    }

    #[test]
    fn the_rule_waits_while_busy_and_stops_on_a_failure_the_marker_or_the_max() {
        let l = json!({"runs": 1, "max": 3, "until": "DONE", "pending": true, "next": 100});
        assert_eq!(step(&l, 0, true, "", None), Step::Wait);
        assert_eq!(step(&l, 0, false, "not yet", None), Step::Next);
        assert_eq!(step(&l, 0, false, "all DONE", None), Step::Stop("a reply contained \u{201c}DONE\u{201d}".into()));
        assert_eq!(step(&l, 0, false, "x", Some("its turn failed")), Step::Stop("its turn failed".into()));
        assert_eq!(step(&json!({"runs": 3, "max": 3, "pending": true}), 0, false, "", None), Step::Stop("3 runs done".into()));
        let idle = json!({"runs": 1, "max": 3, "pending": false, "next": 100});
        assert_eq!((step(&idle, 99, false, "", None), step(&idle, 100, false, "", None)), (Step::Wait, Step::Send));
        let (_, failed) = last_turn(&[json!({"event": "turn_start"}), json!({"event": "turn_done", "stopped": true})], false);
        assert_eq!(failed, Some("its turn was stopped"));
        assert_eq!(last_turn(&[json!({"event": "turn_start"})], true).1, Some("its turn stopped unexpectedly"));
    }

    #[test]
    fn with_a_fake_clock_it_sends_every_interval_and_ends_on_the_marker() {
        let (root, state) = chat("tick");
        start_in(&root, &state, "ab12", "check", 600, 5, "DONE", json!({"engine": "fake"}), 1000).unwrap();
        let mut sent: Vec<u64> = Vec::new();
        let mut clock = 1000;
        let send = |_: &str, l: &Value| -> Result<(), String> { assert_eq!(l["prompt"], "check"); Ok(()) };
        // run 1 at once, then every 10 minutes; each "turn" ends before the next tick
        for reply in ["no", "no", "DONE at last"] {
            tick(&root, clock, &mut |id, l| { sent.push(clock); send(id, l) });
            turn(&root, reply);
            tick(&root, clock + 5, &mut |_, _| panic!("a run is still pending or not due"));
            clock += 600;
            tick(&root, clock - 1, &mut |_, _| panic!("not due yet"));
        }
        assert_eq!(sent, vec![1000, 1600, 2200]);
        assert!(lp(&root).is_null(), "the marker ended it");
        let msgs = super::super::read_messages(&root.join("ab12"));
        let n = msgs.len();
        assert_eq!(msgs[n - 2]["text"], "Loop ended: a reply contained \u{201c}DONE\u{201d}");
        assert_eq!(event(&msgs[n - 1]), Some("turn_done"));
    }

    #[test]
    fn it_ends_after_max_runs_and_when_a_turn_cannot_start() {
        let (root, state) = chat("max");
        start_in(&root, &state, "ab12", "check", 60, 2, "", json!({}), 0).unwrap();
        let mut n = 0;
        for t in [0, 10, 30, 60, 70] {
            tick(&root, t, &mut |_, _| { n += 1; Ok(()) });
            turn(&root, "fine");
        }
        assert_eq!(n, 2);
        assert!(lp(&root).is_null());
        start_in(&root, &state, "ab12", "check", 60, 2, "", json!({}), 0).unwrap();
        tick(&root, 0, &mut |_, _| Err("no engine".into()));
        assert!(lp(&root).is_null());
        assert!(super::super::read_messages(&root.join("ab12")).iter()
            .any(|m| m["text"] == "Loop ended: its turn could not start: no engine"));
    }

    #[test]
    fn a_busy_chat_keeps_its_loop_and_the_run_is_sent_at_the_next_tick() {
        let (root, state) = chat("busy");
        start_in(&root, &state, "ab12", "check", 60, 2, "", json!({}), 0).unwrap();
        tick(&root, 0, &mut |_, _| Err(super::super::SIDE_EDITING.into()));
        let l = lp(&root);
        assert!(l.is_object(), "the loop stays");
        assert_eq!((l["runs"].as_u64(), l["pending"].as_bool()), (Some(0), Some(false)), "the run is not counted: {l}");
        let mut n = 0;
        tick(&root, 10, &mut |_, _| { n += 1; Ok(()) });
        assert_eq!((n, lp(&root)["runs"].as_u64()), (1, Some(1)), "sent once the chat is free");
    }

    #[test]
    fn a_paused_loop_waits_and_resumes_from_now() {
        let (root, state) = chat("pause");
        start_in(&root, &state, "ab12", "check", 600, 5, "", json!({}), 1000).unwrap();
        let mut sent = 0;
        tick(&root, 1000, &mut |_, _| { sent += 1; Ok(()) });
        turn(&root, "fine");
        tick(&root, 1005, &mut |_, _| panic!("not due"));   // run 1 ended: the next one is due at 1600
        let l = pause_in(&root, "ab12", true, 1100).unwrap();
        assert_eq!((l["paused"].as_bool(), l["left"].as_u64()), (Some(true), Some(500)));
        for t in [1600, 5000, 90_000] {
            tick(&root, t, &mut |_, _| panic!("a paused loop never sends"));
        }
        let l = pause_in(&root, "ab12", false, 100_000).unwrap();
        assert_eq!((l["paused"].as_bool(), l["next"].as_u64()), (None, Some(100_500)), "the wait left at pause time, from now");
        tick(&root, 100_499, &mut |_, _| panic!("not due yet"));
        tick(&root, 100_500, &mut |_, _| { sent += 1; Ok(()) });
        assert_eq!(sent, 2);
        // a turn running when it is paused still ends and is judged; the wait after it is kept for the resume
        turn(&root, "fine");
        pause_in(&root, "ab12", true, 100_510).unwrap();
        tick(&root, 100_520, &mut |_, _| panic!("paused"));
        assert_eq!(lp(&root)["left"].as_u64(), Some(580));
        assert!(pause_in(&root, "zz99", true, 0).is_err());
        stop_loop_in(&root, "ab12").unwrap();
        assert!(pause_in(&root, "ab12", true, 0).is_err(), "no loop to pause");
    }

    #[test]
    fn a_goal_sends_the_next_turn_at_once_and_stops_on_its_marker_or_at_50() {
        let (root, state) = chat("goal");
        assert!(start_in(&root, &state, "ab12", "go", 0, 50, "", json!({}), 0).is_err(), "no wait between turns needs a marker");
        let l = start_in(&root, &state, "ab12", "make the tests pass", 0, 100, "GOAL MET", json!({}), 1000).unwrap();
        assert_eq!(l["max"].as_u64(), Some(50));
        let mut sent = vec![];
        for (i, clock) in [1000u64, 1005, 1010].into_iter().enumerate() {
            tick(&root, clock, &mut |_, _| { sent.push(clock); Ok(()) });
            assert_eq!(sent.len(), i + 1, "the turn after one ends is sent on the next tick");
            turn(&root, if i == 2 { "all green: GOAL MET" } else { "not yet" });
        }
        tick(&root, 1015, &mut |_, _| panic!("the marker ends it"));
        assert!(lp(&root).is_null());
        start_in(&root, &state, "ab12", "again", 0, 50, "GOAL MET", json!({}), 0).unwrap();
        let mut n = 0;
        for t in 0..60u64 {
            tick(&root, t * 5, &mut |_, _| { n += 1; Ok(()) });
            turn(&root, "not yet");
        }
        assert_eq!(n, 50);
        assert!(lp(&root).is_null());
        assert!(super::super::read_messages(&root.join("ab12")).iter().any(|m| m["text"] == "Loop ended: 50 runs done"));
    }

    #[test]
    fn a_goal_tells_the_agent_its_marker_and_stops_at_its_spend_limit() {
        let (root, state) = chat("goal-told");
        let l = start_in(&root, &state, "ab12", "make the tests pass", 0, 50, "GOAL MET", json!({}), 0).unwrap();
        let p = turn_prompt(&l);
        assert!(p.starts_with("make the tests pass") && p.contains("end your reply with GOAL MET"), "{p}");
        assert_eq!(lp(&root)["prompt"], "make the tests pass", "the bar keeps the prompt the user wrote");
        let plain = start_in(&root, &state, "ab12", "check CI", 600, 5, "DONE", json!({}), 0).unwrap();
        assert_eq!(turn_prompt(&plain), "check CI", "a timed loop sends its prompt as it is");
        append_message(&root.join("ab12"), json!({"event": "usage", "cost_usd": 100.0})).unwrap();   // before the goal: not counted
        start_in(&root, &state, "ab12", "go", 0, 50, "GOAL MET", json!({}), 0).unwrap();
        let mut n = 0;
        for t in 0..10u64 {
            tick(&root, t * 5, &mut |_, _| { n += 1; Ok(()) });
            append_message(&root.join("ab12"), json!({"event": "turn_start"})).unwrap();
            append_message(&root.join("ab12"), json!({"event": "usage", "cost_usd": GOAL_USD / 3.0 + 0.01})).unwrap();
            append_message(&root.join("ab12"), json!({"event": "turn_done"})).unwrap();
        }
        assert_eq!(n, 3, "the third turn passes the limit: no fourth");
        assert!(lp(&root).is_null());
        assert!(super::super::read_messages(&root.join("ab12")).iter()
            .any(|m| m["text"].as_str().is_some_and(|t| t.starts_with("Loop ended: the goal spent"))));
    }

    #[test]
    fn a_goal_stops_at_the_spend_limit_the_user_set_and_refuses_a_bad_one() {
        let (root, state) = chat("goal-usd");
        for bad in [json!(0), json!(0.2), json!(-1), json!(5000), json!("x")] {
            assert!(start_in(&root, &state, "ab12", "go", 0, 50, "GOAL MET", json!({"max_usd": bad}), 0).is_err(), "{bad}");
        }
        start_in(&root, &state, "ab12", "go", 0, 50, "GOAL MET", json!({"max_usd": 2.5}), 0).unwrap();
        let mut n = 0;
        for t in 0..10u64 {
            tick(&root, t * 5, &mut |_, _| { n += 1; Ok(()) });
            append_message(&root.join("ab12"), json!({"event": "turn_start"})).unwrap();
            append_message(&root.join("ab12"), json!({"event": "usage", "cost_usd": 1.0})).unwrap();
            append_message(&root.join("ab12"), json!({"event": "turn_done"})).unwrap();
        }
        assert_eq!(n, 3, "the third turn passes 2.5 USD: no fourth");
        assert!(super::super::read_messages(&root.join("ab12")).iter()
            .any(|m| m["text"].as_str().is_some_and(|t| t.contains("its limit is 2.50 USD"))));
    }

    #[test]
    fn a_run_is_not_counted_or_sent_when_the_loop_was_paused_or_stopped_after_the_tick_read_it() {
        let (root, state) = chat("late-pause");
        let dir = root.join("ab12");
        start_in(&root, &state, "ab12", "check", 600, 5, "", json!({}), 0).unwrap();
        pause_in(&root, "ab12", true, 0).unwrap();
        assert!(!count_run(&dir, 1, 10), "paused since the tick read it");
        assert_eq!((lp(&root)["runs"].as_u64(), lp(&root)["pending"].as_bool()), (Some(0), Some(false)));
        pause_in(&root, "ab12", false, 0).unwrap();
        assert!(count_run(&dir, 1, 10));
        assert_eq!((lp(&root)["runs"].as_u64(), lp(&root)["sent"].as_u64()), (Some(1), Some(10)));
        stop_loop_in(&root, "ab12").unwrap();
        assert!(!count_run(&dir, 2, 20), "stopped since the tick read it");
        assert!(read_json(&dir.join("meta.json")).unwrap().get("loop").is_none());
    }

    #[test]
    fn a_run_already_pending_is_not_counted_or_sent_again() {
        let (root, state) = chat("twice");
        let dir = root.join("ab12");
        start_in(&root, &state, "ab12", "check", 600, 5, "", json!({}), 0).unwrap();
        assert!(count_run(&dir, 1, 10));
        assert!(!count_run(&dir, 1, 11), "another ticker read the loop before this run was counted: its turn is sent once");
        assert_eq!((lp(&root)["runs"].as_u64(), lp(&root)["sent"].as_u64()), (Some(1), Some(10)));
    }

    #[test]
    fn the_loops_list_has_the_chats_whose_meta_holds_a_loop() {
        let (root, state) = chat("list");
        fs::create_dir_all(root.join("cd34")).unwrap();
        fs::write(root.join("cd34/meta.json"), json!({"id": "cd34", "title": "plain"}).to_string()).unwrap();
        assert!(list_in(&root).is_empty());
        start_in(&root, &state, "ab12", "check the build", 600, 5, "", json!({}), 100).unwrap();
        let l = list_in(&root);
        assert_eq!((l.len(), l[0]["id"].as_str(), l[0]["prompt"].as_str(), l[0]["every"].as_u64()), (1, Some("ab12"), Some("check the build"), Some(600)));
    }
}
