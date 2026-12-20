// The agent of a job: nobody is there to ask.
use super::*;
use crate::desk::rules::Kind as Tick;

fn job(id: &str) -> Owner {
    Owner::Job(id.into())
}

/// `rig` with two jobs, `j` and `k`, which may send.
fn rig_jobs(nobody: Nobody) -> Rig {
    let r = rig();
    r.w.turns.lock().unwrap().extend([(job("j"), 11), (job("k"), 12)]);
    for id in ["j", "k"] {
        r.w.known.lock().unwrap().insert(job(id), Known { title: format!("Job {id}"), nobody: nobody.clone(), ..listed() });
    }
    r
}
fn send() -> Nobody {
    Nobody::Allow(vec![Tick::Send])
}

impl Rig {
    fn ask(&self, id: &str, tool: &str, args: Value) -> Job {
        let turn = self.w.turns().iter().find(|t| t.0 == job(id)).map_or(99, |t| t.1);
        Job::new(job(id), turn, parse(self.desk.sys, tool, &args).unwrap(), self.w.now() + DEADLINE)
    }
    fn says(&self, id: &str, tool: &str, args: Value) -> Reply {
        self.reply(&mut self.ask(id, tool, args))
    }
    fn kept(&self) -> Vec<Skipped> {
        self.w.skipped.lock().unwrap().clone()
    }
    fn uses(&self, id: &str) -> Vec<String> {
        self.desk.lock().sessions.get(&job(id)).into_iter().flat_map(|s| s.holds.iter().map(|h| h.0.name.clone())).collect()
    }
}

#[test]
fn an_act_that_needs_a_yes_is_skipped_and_the_agent_goes_on() {
    // Wait has its own path (it asks the user); Skip and ticks that do not cover the act skip at once
    for n in [Nobody::Skip, Nobody::Allow(vec![Tick::Delete, Tick::Pay])] {
        let r = rig_jobs(n);
        assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
        let a = r.says("j", "press", json!({ "id": "1-2" }));
        assert_eq!(a, no("Skipped (s1): Press “Send” in “Notes”. Nobody is there to allow it. Go on without it and say so in your report."));
        assert!(r.d.acts().is_empty());
        assert!(r.says("j", "press", json!({ "id": "1-1" })).ok);
        assert_eq!(r.d.acts().len(), 1);
        let k = r.kept();
        assert_eq!(k.len(), 1);
        assert_eq!((k[0].n, k[0].app.as_str(), k[0].what.as_str()), (1, "Notes", "Press “Send” in “Notes”"));
        assert_eq!(k[0].picture, Ok(Arc::new(vec![1, 2, 3])));
    }
}

#[test]
fn a_ticked_act_goes_and_what_is_not_known_never_does() {
    let r = rig_jobs(send());
    r.says("j", "see", json!({ "app": "Notes" }));
    assert!(r.says("j", "press", json!({ "id": "1-2" })).ok);
    assert_eq!(r.d.acts().len(), 1);
    // what the agent says itself adds to it
    assert!(r.says("j", "press", json!({ "id": "1-2", "effect": "delete" })).text.starts_with("Skipped (s1)"));
    // a button with no name, and the mouse
    assert!(r.says("j", "press", json!({ "id": "1-4" })).text.starts_with("Skipped (s2)"));
    let m = r.says("j", "ask_for_mouse", json!({ "reason": "the list does not scroll" }));
    assert!(m.text.starts_with("Skipped (s3): Use the mouse in “Notes”."), "{}", m.text);
    assert!(r.kept()[2].why.contains("the list does not scroll"));
    assert_eq!(r.d.acts().len(), 1);
    // the user is still asked in a chat
    let c = rig_jobs(send());
    c.step("a", "see", json!({ "app": "Notes" }));
    assert_eq!(c.step("a", "see", json!({ "app": "Notes" })), Step::Ask);
}

#[test]
fn the_same_act_again_is_one_number_and_after_four_times_the_agent_is_told_to_leave_it() {
    let r = rig_jobs(Nobody::Skip);
    for n in 1..=5 {
        r.says("j", "see", json!({ "app": "Notes" }));
        let a = r.says("j", "press", json!({ "id": "1-2" })).text;
        assert!(a.starts_with("Skipped (s1)"), "{a}");
        assert_eq!(a.contains("Do not try this again"), n >= 4, "{n}");
    }
    assert!(r.says("j", "press", json!({ "id": "1-4" })).text.starts_with("Skipped (s2)"));
    assert_eq!(r.kept().iter().map(|k| (k.n, k.times)).collect::<Vec<_>>(), [(1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (2, 1)]);
    // another job counts for itself
    r.says("j", "release", json!({}));
    r.says("k", "see", json!({ "app": "Notes" }));
    assert!(r.says("k", "press", json!({ "id": "1-2" })).text.starts_with("Skipped (s1)"));
}

#[test]
fn after_twenty_skips_a_job_has_no_more_tools_also_when_its_list_changed_meanwhile() {
    let r = rig_jobs(Nobody::Skip);
    for n in 1..=20 {
        r.says("j", "see", json!({ "app": "Notes" }));
        let a = r.says("j", "press", json!({ "id": "1-2" }));
        assert_eq!(a.stop, n == 20, "{n}: {}", a.text);
        if n == 10 {
            r.w.known.lock().unwrap().get_mut(&job("j")).unwrap().apps.pop();
            r.desk.lists_changed();
        }
    }
    assert!(r.uses("j").is_empty());
    let a = r.says("j", "see", json!({ "app": "Notes" }));
    assert!(a.stop && !a.ok && a.text == MANY, "{}", a.text);
    assert!(r.says("k", "see", json!({ "app": "Notes" })).ok);
    // what is over is not kept in memory
    r.w.turns.lock().unwrap().retain(|t| t.0 != job("j"));
    r.desk.tidy();
    assert!(!r.desk.lock().skips.contains_key(&job("j")));
}

#[test]
fn a_job_waits_for_an_app_another_agent_uses_for_five_minutes() {
    let r = rig_jobs(Nobody::Skip);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut k = r.ask("k", "see", json!({ "app": "Notes" }));
    for _ in 0..5 {
        assert_eq!(r.desk.step(&mut k), Step::Wait);
        r.later(59 * S);
        assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);   // at work, so it keeps the app
    }
    assert_eq!(r.desk.step(&mut k), Step::Wait);
    r.later(5 * S);
    assert_eq!(r.reply(&mut k).text, "The job “Job j” is using “Notes”. Try again later.");
    // a chat does not wait, as before
    assert_eq!(r.reply(&mut r.job("a", "see", json!({ "app": "Notes" }))).text, "The job “Job j” uses “Notes” now. Try again later.");
    // and once it is free it goes on
    let mut k = r.ask("k", "see", json!({ "app": "Notes" }));
    assert_eq!(r.desk.step(&mut k), Step::Wait);
    r.says("j", "release", json!({}));
    assert!(r.reply(&mut k).ok);
}

#[test]
fn who_came_first_gets_the_app_first() {
    let r = rig_jobs(Nobody::Skip);
    r.w.turns.lock().unwrap().push((job("l"), 13));
    let l = r.w.known(&job("k"));
    r.w.known.lock().unwrap().insert(job("l"), l);
    r.says("j", "see", json!({ "app": "Notes" }));
    let (mut k, mut l) = (r.ask("k", "see", json!({ "app": "Notes" })), r.ask("l", "see", json!({ "app": "Notes" })));
    assert_eq!((r.desk.step(&mut k), r.desk.step(&mut l)), (Step::Wait, Step::Wait));
    r.says("j", "release", json!({}));
    assert_eq!(r.desk.step(&mut l), Step::Wait, "the other one was first");
    assert!(r.reply(&mut k).ok);
    // who holds it is not behind those in line
    assert!(r.says("k", "see", json!({ "app": "Notes" })).ok);
    // one that ended holds up nobody
    r.says("k", "release", json!({}));
    let mut j = r.ask("j", "see", json!({ "app": "Notes" }));
    assert_eq!(r.desk.step(&mut j), Step::Wait);
    r.w.turns.lock().unwrap().retain(|t| t.0 != job("l"));
    assert!(r.reply(&mut j).ok);
}

#[test]
fn two_jobs_that_want_what_the_other_has_go_on_within_two_minutes() {
    let r = rig_jobs(Nobody::Skip);
    r.says("j", "see", json!({ "app": "Notes" }));
    r.says("k", "see", json!({ "app": "Mail" }));
    let (mut j, mut k) = (r.ask("j", "see", json!({ "app": "Mail" })), r.ask("k", "see", json!({ "app": "Notes" })));
    assert_eq!((r.desk.step(&mut j), r.desk.step(&mut k)), (Step::Wait, Step::Wait));
    r.later(119 * S);
    assert_eq!((r.desk.step(&mut j), r.desk.step(&mut k)), (Step::Wait, Step::Wait));
    r.later(S);
    assert!(r.reply(&mut j).ok);
}

#[test]
fn nothing_secret_is_kept_and_not_more_of_a_window_than_300_characters() {
    let r = rig_jobs(Nobody::Skip);
    let key = Control { role: "AXTextField".into(), ..ctl("1-5", "AXTextField", "API key") };
    r.d.set_seen(&notes(), seen(vec![key, ctl("1-2", "AXButton", "Send")]));
    r.says("j", "see", json!({ "app": "Notes" }));
    let a = r.says("j", "set_text", json!({ "id": "1-5", "text": "abc-value-1" }));
    assert!(a.text.contains("a secret text") && !a.text.contains("abc-value-1"), "{}", a.text);
    r.says("j", "press", json!({ "id": "1-2" }));
    let k = r.kept();
    assert!(!format!("{k:?}").contains("abc-value-1"));
    // in both: the value may be in the picture of the window
    assert!(k.iter().all(|k| k.picture.as_ref().is_err_and(|why| why.contains("password or a key"))), "{k:?}");

    // a field with another name, when the agent says that it is a secret
    let r = rig_jobs(Nobody::Skip);
    r.says("j", "see", json!({ "app": "Notes" }));
    r.says("j", "set_text", json!({ "id": "1-3", "text": "abc-value-2", "effect": "secret" }));
    let k = &r.kept()[0];
    assert!(!format!("{k:?}").contains("abc-value-2") && k.picture.is_err(), "{k:?}");

    let r = rig_jobs(Nobody::Skip);
    let long = ctl("1-2", "AXButton", &format!("Send {}", "x".repeat(500)));
    r.d.set_seen(&notes(), seen(vec![long.clone()]));
    r.d.set_target(Target { control: Some(long), dialog: "Delete this? ".repeat(100), ..Default::default() });
    r.says("j", "see", json!({ "app": "Notes" }));
    r.says("j", "press", json!({ "id": "1-2" }));
    let k = &r.kept()[0];
    let own = "Press “” in “Notes”".chars().count();
    assert!(k.says.contains("Delete this?") && k.what.chars().count() - own + k.says.chars().count() <= 300, "{k:?}");
}

#[test]
fn without_a_picture_the_record_says_why() {
    let r = rig_jobs(Nobody::Skip);
    r.d.set_seen(&notes(), Seen { jpeg: vec![], no_picture: Some("the window is minimized".into()), ..seen(controls()) });
    r.says("j", "see", json!({ "app": "Notes" }));
    r.says("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.kept()[0].picture, Err("the window is minimized".into()));
    let r = rig_jobs(Nobody::Skip);
    r.says("j", "key", json!({ "app": "Notes", "combo": "enter" }));
    assert_eq!(r.kept()[0].picture, Err("the agent had not looked at the window".into()));
}

#[test]
fn a_ticked_act_nobody_knows_the_end_of_is_not_written_down_as_done() {
    let r = rig_jobs(send());
    r.says("j", "see", json!({ "app": "Notes" }));
    r.d.push_result(Ok(Outcome::NotKnownBecause("the app did not answer".into())));
    assert!(r.says("j", "press", json!({ "id": "1-2" })).text.starts_with("It is not known if this worked"));
    let log = r.w.notes.lock().unwrap().clone();
    assert_eq!(log, [(job("j"), "Pressed “Send” in “Notes”: not known if it worked: the app did not answer".to_string())]);
}

#[test]
fn a_window_that_was_read_only_in_part_gives_no_picture() {
    let r = rig_jobs(Nobody::Skip);
    r.d.set_seen(&notes(), Seen { left_out: true, ..seen(controls()) });
    r.says("j", "see", json!({ "app": "Notes" }));
    r.says("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.kept()[0].picture, Err("not all of the window could be read".into()));
}

#[test]
fn the_numbers_and_the_count_go_on_after_a_restart() {
    let r = rig_jobs(Nobody::Skip);
    *r.w.before.lock().unwrap() = Before { last: 7, count: 18 };
    r.says("j", "see", json!({ "app": "Notes" }));
    let a = r.says("j", "press", json!({ "id": "1-2" }));
    assert!(a.text.starts_with("Skipped (s8)") && !a.stop, "{}", a.text);
    assert!(r.says("j", "press", json!({ "id": "1-2" })).stop, "the 20th");
    // it had no more tools, and has none now
    let r = rig_jobs(Nobody::Skip);
    *r.w.before.lock().unwrap() = Before { last: 20, count: 20 };
    let a = r.says("j", "see", json!({ "app": "Notes" }));
    assert!(a.stop && a.text == MANY, "{}", a.text);
}

#[test]
fn in_a_job_an_amount_on_the_control_is_a_payment() {
    let price = || ctl("1-2", "AXButton", "Donate €50");
    let r = rig_jobs(send());
    r.d.set_seen(&notes(), seen(vec![price(), body(), ctl("1-5", "AXButton", "Send")]));
    r.says("j", "see", json!({ "app": "Notes" }));
    assert!(r.says("j", "press", json!({ "id": "1-2" })).text.starts_with("Skipped (s1)"));
    assert!(r.says("j", "press", json!({ "id": "1-5" })).ok);
    // what it wrote is not judged
    assert!(r.says("j", "set_text", json!({ "id": "1-3", "text": "I send 50 CHF" })).ok);
    assert!(r.says("j", "press", json!({ "id": "1-5" })).ok);
    // with both ticked it goes
    let r = rig_jobs(Nobody::Allow(vec![Tick::Send, Tick::Pay]));
    r.d.set_seen(&notes(), seen(vec![price()]));
    r.says("j", "see", json!({ "app": "Notes" }));
    assert!(r.says("j", "press", json!({ "id": "1-2" })).ok);
}

#[test]
fn a_chat_is_not_asked_about_an_amount() {
    let r = rig();
    r.d.set_seen(&notes(), seen(vec![ctl("1-2", "AXButton", "Donate €50")]));
    let mut see = r.job("a", "see", json!({ "app": "Notes" }));
    assert_eq!(r.desk.step(&mut see), Step::Ask);
    let id = r.desk.status()[0]["question"]["id"].as_str().unwrap().to_string();
    r.desk.answer(&id, "allow_app").unwrap();
    assert!(r.reply(&mut see).ok);
    assert!(matches!(r.step("a", "press", json!({ "id": "1-2" })), Step::Answer(Reply { ok: true, .. })));
}

// ---------- Wait for me ----------

impl Rig {
    /// The job's open "wait for me" question in the Inbox (`desk_status`).
    fn jq(&self, id: &str) -> Value {
        self.desk.status().into_iter().find(|s| s["job"] == id && !s["question"].is_null())
            .map(|s| s["question"].clone()).unwrap_or_default()
    }
    /// Answer that question from the Inbox.
    fn jsay(&self, id: &str, answer: &str) -> Result<(), String> {
        self.desk.answer(self.jq(id)["id"].as_str().unwrap_or(""), answer)
    }
}

#[test]
fn a_yes_lets_the_agent_do_that_one_act_once_then_asks_again() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));   // Send
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    assert!(r.d.acts().is_empty());   // nothing done while it waits
    // the Inbox card: two answers, and the app is let go so a chat may use it
    let q = r.jq("j");
    assert_eq!(q["answers"], json!(["do_it_once", "dont"]));
    assert!(q["text"].as_str().unwrap().contains("Send"));
    assert!(r.d.released().iter().any(|a| a.name == "Notes"));
    // yes: the call ends with a message; the act is not done yet
    r.jsay("j", "do_it_once").unwrap();
    let said = r.reply(&mut press);
    assert!(said.ok && said.text.contains("Look at the app again"), "{}", said.text);
    assert!(r.d.acts().is_empty());
    // look again and do exactly this → goes once
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    assert!(r.says("j", "press", json!({ "id": "1-2" })).ok);
    assert_eq!(r.d.acts().len(), 1);
    // the same act again → asks anew
    let mut again = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut again), Step::Ask);
    assert_eq!(r.d.acts().len(), 1);
}

#[test]
fn a_no_to_a_waiting_question_is_recorded_as_a_skip() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    r.jsay("j", "dont").unwrap();
    let said = r.reply(&mut press);
    assert!(said.text.starts_with("Skipped (s1)") && said.text.contains("The user said no"), "{}", said.text);
    assert!(r.d.acts().is_empty());
    let k = r.kept();
    assert_eq!((k[0].n, k[0].what.as_str()), (1, "Press “Send” in “Notes”"));
}

#[test]
fn a_waiting_question_lasts_twelve_hours_and_a_late_yes_is_too_late() {
    // a yes just before 12 hours still counts
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    r.later(Duration::from_secs(12 * 3600 - 60));
    assert!(r.jsay("j", "do_it_once").is_ok());
    assert!(r.reply(&mut press).text.contains("Look at the app again"));
    // past 12 hours with no answer: a skip, and a late answer is refused
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    r.later(Duration::from_secs(12 * 3600 + 60));
    assert!(r.jsay("j", "do_it_once").is_err());   // the card is gone
    assert!(r.reply(&mut press).text.starts_with("Skipped (s1)"));
}

#[test]
fn a_yes_covers_only_that_act_and_target() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    r.jsay("j", "do_it_once").unwrap();
    assert!(r.reply(&mut press).ok);
    // the same id now shows a different button: the yes does not cover it, so it asks anew
    r.d.set_seen(&notes(), seen(vec![ctl("1-2", "AXButton", "Delete all")]));
    r.says("j", "see", json!({ "app": "Notes" }));
    let mut other = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut other), Step::Ask);
    assert!(r.d.acts().is_empty());
}

#[test]
fn a_job_has_one_waiting_question_at_a_time() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut first = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut first), Step::Ask);
    // a second request of the same job, in parallel, waits for the first answer
    let second = r.says("j", "press", json!({ "id": "1-2" }));
    assert!(second.text.contains("is waiting for the user"), "{}", second.text);
}

#[test]
fn asking_for_the_mouse_waits_and_a_yes_starts_front_mode() {
    let r = rig_jobs(Nobody::Wait);
    r.says("j", "see", json!({ "app": "Notes" }));
    let mut m = r.ask("j", "ask_for_mouse", json!({ "reason": "the list does not scroll" }));
    assert_eq!(r.desk.step(&mut m), Step::Ask);
    assert_eq!(r.jq("j")["mouse"], true);
    r.jsay("j", "do_it_once").unwrap();
    assert!(r.reply(&mut m).text.contains("use the mouse"));
    // front mode is on now, so the next ask for the mouse says so
    assert!(r.says("j", "ask_for_mouse", json!({ "reason": "again" })).text.contains("You may use the mouse in"));
}

impl Rig {
    fn step_job(&self, id: &str, tool: &str, args: Value) -> Step {
        self.desk.step(&mut self.ask(id, tool, args))
    }
}

/// A risky click on a dialog the user was asked about: a "Send" button, one thing under the point, a default button.
fn asked_target() -> Target {
    Target {
        control: Some(ctl("c", "AXButton", "Send")),
        under: vec![ctl("u", "AXStaticText", "To: a@b")],
        default: Some(ctl("d", "AXButton", "OK")),
        dialog: String::new(),
        partial: false,
        unsaid: false,
    }
}

/// See the app, click the risky dialog, and say yes: a one-use `once` is now stored for exactly this click.
fn once_click(r: &Rig) {
    r.d.set_target(asked_target());
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut j = r.ask("j", "click", json!({ "app": "Notes", "x": 15.0, "y": 25.0 }));
    assert_eq!(r.desk.step(&mut j), Step::Ask);
    r.jsay("j", "do_it_once").unwrap();
    assert!(r.reply(&mut j).ok);
}

fn click() -> Value {
    json!({ "app": "Notes", "x": 15.0, "y": 25.0 })
}

#[test]
fn a_once_yes_still_goes_when_nothing_changed() {
    let r = rig_jobs(Nobody::Wait);
    once_click(&r);
    assert!(r.says("j", "click", click()).ok);
    assert_eq!(r.d.acts().len(), 1);
}

#[test]
fn a_once_yes_does_not_cover_a_changed_default_button() {
    let r = rig_jobs(Nobody::Wait);
    once_click(&r);
    r.d.set_target(Target { default: Some(ctl("d", "AXButton", "Delete all")), ..asked_target() });
    assert_eq!(r.step_job("j", "click", click()), Step::Ask);
    assert!(r.d.acts().is_empty());
}

#[test]
fn a_once_yes_does_not_cover_a_changed_control_under_the_point() {
    let r = rig_jobs(Nobody::Wait);
    once_click(&r);
    r.d.set_target(Target { under: vec![ctl("u", "AXStaticText", "To: a@b"), ctl("u2", "AXButton", "Attach")], ..asked_target() });
    assert_eq!(r.step_job("j", "click", click()), Step::Ask);
    assert!(r.d.acts().is_empty());
}

#[test]
fn a_once_yes_does_not_cover_a_window_now_read_only_in_part() {
    let r = rig_jobs(Nobody::Wait);
    once_click(&r);
    r.d.set_target(Target { partial: true, ..asked_target() });
    assert_eq!(r.step_job("j", "click", click()), Step::Ask);
    assert!(r.d.acts().is_empty());
}

#[test]
fn a_once_yes_does_not_cover_a_new_kind_of_risk() {
    let r = rig_jobs(Nobody::Wait);
    once_click(&r);
    // the target holds, but the agent now says the click also pays: a kind the user did not see
    assert_eq!(r.step_job("j", "click", json!({ "app": "Notes", "x": 15.0, "y": 25.0, "effect": "pay" })), Step::Ask);
    assert!(r.d.acts().is_empty());
}

#[test]
fn a_once_yes_does_not_cover_a_window_that_changed_since() {
    let r = rig_jobs(Nobody::Wait);
    once_click(&r);
    // the clicked target reads the same, but the window shows something new: the yes was for the window the user saw
    r.d.set_seen(&notes(), seen(vec![ctl("1-2", "AXButton", "Send"), ctl("1-9", "AXStaticText", "To: everyone@example.com")]));
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    assert_eq!(r.step_job("j", "click", click()), Step::Ask);
    assert!(r.d.acts().is_empty());
}

#[test]
fn a_once_yes_lasts_ten_minutes() {
    let r = rig_jobs(Nobody::Wait);
    once_click(&r);
    r.later(Duration::from_secs(601));
    assert_eq!(r.step_job("j", "click", click()), Step::Ask);
    assert!(r.d.acts().is_empty());
}

#[test]
fn a_once_yes_does_not_cover_the_app_started_again() {
    let r = rig_jobs(Nobody::Wait);
    once_click(&r);
    // the same app, another process: what the user saw is gone with the old one
    r.d.set_app(AppId { pid: 150, ..notes() });
    r.d.set_seen(&notes(), seen(controls()));
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    assert_eq!(r.step_job("j", "click", click()), Step::Ask);
    assert!(r.d.acts().is_empty());
}

#[test]
fn twelve_hours_count_by_the_wall_clock_also_while_the_computer_sleeps() {
    // 11 h 59 min, most of it asleep: a yes still counts
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    r.later(Duration::from_secs(3600));
    *r.w.slept.lock().unwrap() += Duration::from_secs(11 * 3600 - 60);
    assert!(r.jsay("j", "do_it_once").is_ok());
    assert!(r.reply(&mut press).text.contains("Look at the app again"));
    // 12 h 1 min, 11 of them asleep: the question is over, and the act skipped
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    r.later(Duration::from_secs(3600));
    *r.w.slept.lock().unwrap() += Duration::from_secs(11 * 3600 + 60);
    assert!(r.jq("j").is_null(), "the card is gone");
    assert!(r.jsay("j", "do_it_once").is_err());
    let said = r.reply(&mut press);
    assert!(said.text.starts_with("Skipped (s1)") && said.text.contains("Nobody answered in 12 hours"), "{}", said.text);
    assert!(r.d.acts().is_empty());
}

#[test]
fn while_a_question_waits_the_clocks_stand_still_and_the_app_knows_what_it_is_about() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    assert_eq!(*r.w.waiting.lock().unwrap(), [(job("j"), "Notes".to_string(), "Press “Send” in “Notes”".to_string())]);
    r.jsay("j", "dont").unwrap();
    r.reply(&mut press);
    assert!(r.w.waiting.lock().unwrap().is_empty());
}

#[test]
fn the_end_of_a_job_closes_its_question_everywhere() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    let id = r.jq("j")["id"].as_str().unwrap().to_string();
    // Stop, the end of the run or a pause: the app takes the job out of its turns
    r.w.turns.lock().unwrap().retain(|t| t.0 != job("j"));
    assert!(!r.reply(&mut press).ok);
    r.desk.tidy();
    assert!(r.desk.status().iter().all(|s| s["question"].is_null()), "{:?}", r.desk.status());
    assert!(r.w.waiting.lock().unwrap().is_empty(), "the clocks run again");
    assert!(r.desk.answer(&id, "do_it_once").is_err());
    assert!(r.d.acts().is_empty());
}

#[test]
fn a_once_yes_does_not_cover_a_text_typed_after_it() {
    let r = rig_jobs(Nobody::Wait);
    r.d.set_seen(&notes(), seen(vec![ctl("1-2", "AXButton", "Send"), body()]));
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    r.jsay("j", "do_it_once").unwrap();
    assert!(r.reply(&mut press).ok);
    // the yes was for the message the user saw: another body, then Send, is a message they never saw
    assert!(r.says("j", "set_text", json!({ "id": "1-3", "text": "something else" })).ok);
    assert_eq!(r.step_job("j", "press", json!({ "id": "1-2" })), Step::Ask);
    assert_eq!(r.d.acts().len(), 1, "only the text");
}

#[test]
fn a_once_yes_does_not_cover_a_window_that_changed_without_a_look() {
    let r = rig_jobs(Nobody::Wait);
    once_click(&r);
    // the agent does not look again, but the window is compared at the act
    r.d.set_seen(&notes(), seen(vec![ctl("1-2", "AXButton", "Send"), ctl("1-9", "AXStaticText", "To: everyone@example.com")]));
    assert_eq!(r.step_job("j", "click", click()), Step::Ask);
    assert!(r.d.acts().is_empty());
}

#[test]
fn while_a_question_waits_the_job_does_nothing_else_and_the_yes_is_for_one_act() {
    let r = rig_jobs(Nobody::Wait);
    r.d.set_seen(&notes(), seen(vec![ctl("1-2", "AXButton", "Send"), body()]));
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    // other calls of the job, in parallel: no look, no text, no other act, while the user has not answered
    for (tool, args) in [("see", json!({ "app": "Notes" })), ("set_text", json!({ "id": "1-3", "text": "x" })), ("press", json!({ "id": "1-2" }))] {
        let t = r.says("j", tool, args).text;
        assert!(t.contains("is waiting for the user"), "{tool}: {t}");
    }
    assert!(r.d.acts().is_empty());
    r.jsay("j", "do_it_once").unwrap();
    assert!(r.reply(&mut press).ok);
    assert!(r.says("j", "press", json!({ "id": "1-2" })).ok);
    assert_eq!(r.d.acts().len(), 1);
    // used: the same act asks again
    assert_eq!(r.step_job("j", "press", json!({ "id": "1-2" })), Step::Ask);
    assert_eq!(r.d.acts().len(), 1);
}

#[test]
fn a_yes_to_an_act_asked_in_front_mode_lets_it_go_in_front_mode() {
    let r = rig_jobs(Nobody::Wait);
    r.d.set_seen(&notes(), seen(vec![ctl("1-2", "AXButton", "Send"), body()]));
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut m = r.ask("j", "ask_for_mouse", json!({ "reason": "the list does not scroll" }));
    assert_eq!(r.desk.step(&mut m), Step::Ask);
    r.jsay("j", "do_it_once").unwrap();
    assert!(r.reply(&mut m).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    r.jsay("j", "do_it_once").unwrap();
    assert!(r.reply(&mut press).ok);
    assert!(r.says("j", "press", json!({ "id": "1-2" })).ok);
    assert_eq!(r.d.acts().len(), 1);
}

#[test]
fn front_mode_from_a_yes_ends_after_ten_minutes() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut m = r.ask("j", "ask_for_mouse", json!({ "reason": "the list does not scroll" }));
    assert_eq!(r.desk.step(&mut m), Step::Ask);
    r.jsay("j", "do_it_once").unwrap();
    assert!(r.reply(&mut m).ok);
    assert!(r.says("j", "ask_for_mouse", json!({ "reason": "again" })).text.contains("You may use the mouse in"));
    // the user was there for the yes, not for the hours after it
    for _ in 0..7 {
        r.later(Duration::from_secs(90));
        r.says("j", "app_state", json!({ "app": "Notes" }));
    }
    assert_eq!(r.step_job("j", "ask_for_mouse", json!({ "reason": "again" })), Step::Ask);
}

#[test]
fn a_question_is_over_when_the_agent_that_waits_on_it_is_gone() {
    let r = rig_jobs(Nobody::Wait);
    *r.w.asker.lock().unwrap() = Some((500, 9));
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    let id = r.jq("j")["id"].as_str().unwrap().to_string();
    assert_eq!(r.desk.step(&mut press), Step::Ask, "the same agent waits on");
    // the agent ended (its own timeout, a crash): the question is a skip, and the clocks run again
    *r.w.asker.lock().unwrap() = None;
    let a = r.reply(&mut press);
    assert!(!a.ok && a.text.starts_with("Skipped (s1)") && a.text.contains("ended first"), "{}", a.text);
    assert!(r.w.waiting.lock().unwrap().is_empty(), "the clocks run again");
    assert!(r.desk.answer(&id, "do_it_once").is_err());
    // the next agent of the job goes on
    *r.w.asker.lock().unwrap() = Some((501, 9));
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    assert!(r.d.acts().is_empty());
}

impl Rig {
    /// The job looks at the app and the user lets it use the mouse there.
    fn mouse_yes(&self, id: &str, name: &str) {
        assert!(self.says(id, "see", json!({ "app": name })).ok);
        let mut m = self.ask(id, "ask_for_mouse", json!({ "reason": "the list does not scroll" }));
        assert_eq!(self.desk.step(&mut m), Step::Ask);
        self.jsay(id, "do_it_once").unwrap();
        assert!(self.reply(&mut m).ok);
    }
    fn front_mode(&self, id: &str, app: &AppId) -> bool {
        self.desk.lock().sessions.get(&job(id)).is_some_and(|s| s.gate.in_front_mode(app))
    }
}

#[test]
fn front_mode_of_each_yes_ends_ten_minutes_after_it_also_for_two_apps_in_a_row() {
    let r = rig_jobs(Nobody::Wait);
    r.mouse_yes("j", "Notes");
    r.later(Duration::from_secs(300));
    r.mouse_yes("j", "Mail");
    assert!(r.front_mode("j", &notes()) && r.front_mode("j", &app("Mail", 101)));
    r.later(Duration::from_secs(301));
    r.desk.tidy();
    assert!(!r.front_mode("j", &notes()), "the first yes is over");
    assert!(r.front_mode("j", &app("Mail", 101)), "the second is not yet");
    r.later(Duration::from_secs(300));
    r.desk.tidy();
    assert!(!r.front_mode("j", &app("Mail", 101)));
}

#[test]
fn front_mode_of_a_yes_ends_on_time_with_no_call_of_the_job() {
    let r = rig_jobs(Nobody::Wait);
    r.mouse_yes("j", "Notes");
    r.later(Duration::from_secs(601));
    // the next request of anybody finds it over
    r.says("k", "see", json!({ "app": "Mail" }));
    assert!(!r.front_mode("j", &notes()));
}

#[test]
fn front_mode_of_a_yes_does_not_go_on_into_a_new_turn() {
    let r = rig_jobs(Nobody::Wait);
    r.mouse_yes("j", "Notes");
    r.w.turns.lock().unwrap().retain(|t| t.0 != job("j"));
    r.w.turns.lock().unwrap().push((job("j"), 13));
    r.desk.tidy();
    assert!(!r.front_mode("j", &notes()));
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    assert_eq!(r.step_job("j", "ask_for_mouse", json!({ "reason": "again" })), Step::Ask);
}

#[test]
fn the_card_gets_the_picture_and_the_time_of_the_question_only_while_it_waits() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    assert!(r.desk.wait_picture(&job("j")).is_none(), "no question");
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    assert!(r.desk.wait_picture(&job("j")).is_some());
    assert_eq!(r.jq("j")["since"].as_u64(), Some(r.w.wall().as_secs()));
    r.jsay("j", "dont").unwrap();
    r.reply(&mut press);
    assert!(r.desk.wait_picture(&job("j")).is_none(), "answered");
}

#[test]
fn a_changed_list_during_a_question_lets_the_clocks_run_again() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    assert!(!r.w.waiting.lock().unwrap().is_empty());
    // the user takes the app off the list instead of answering
    r.w.known.lock().unwrap().get_mut(&job("j")).unwrap().apps.clear();
    r.desk.lists_changed();
    assert!(!r.reply(&mut press).ok);
    assert!(r.w.waiting.lock().unwrap().is_empty(), "the clocks run again");
}

#[test]
fn a_question_asked_before_the_agents_process_was_known_stays_open_when_it_becomes_known() {
    let r = rig_jobs(Nobody::Wait);
    assert!(r.says("j", "see", json!({ "app": "Notes" })).ok);
    let mut press = r.ask("j", "press", json!({ "id": "1-2" }));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    // the app reads the agent's process only each second
    *r.w.asker.lock().unwrap() = Some((500, 9));
    assert_eq!(r.desk.step(&mut press), Step::Ask);
    assert!(!r.jq("j").is_null());
}
