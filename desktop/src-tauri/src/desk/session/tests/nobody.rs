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
    for n in [Nobody::Skip, Nobody::Wait, Nobody::Allow(vec![Tick::Delete, Tick::Pay])] {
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
    *r.w.before.lock().unwrap() = Before { last: 7, count: 18, amount: false };
    r.says("j", "see", json!({ "app": "Notes" }));
    let a = r.says("j", "press", json!({ "id": "1-2" }));
    assert!(a.text.starts_with("Skipped (s8)") && !a.stop, "{}", a.text);
    assert!(r.says("j", "press", json!({ "id": "1-2" })).stop, "the 20th");
    // it had no more tools, and has none now
    let r = rig_jobs(Nobody::Skip);
    *r.w.before.lock().unwrap() = Before { last: 20, count: 20, amount: false };
    let a = r.says("j", "see", json!({ "app": "Notes" }));
    assert!(a.stop && a.text == MANY, "{}", a.text);
}

#[test]
fn in_a_job_an_amount_is_a_payment_also_when_it_was_written_before() {
    let price = || ctl("1-2", "AXButton", "Donate €50");
    let r = rig_jobs(send());
    r.d.set_seen(&notes(), seen(vec![price(), body(), ctl("1-5", "AXButton", "Send")]));
    r.says("j", "see", json!({ "app": "Notes" }));
    assert!(r.says("j", "press", json!({ "id": "1-2" })).text.starts_with("Skipped (s1)"));
    assert!(r.says("j", "press", json!({ "id": "1-5" })).ok);
    assert!(r.says("j", "set_text", json!({ "id": "1-3", "text": "I send 50 CHF" })).ok, "writing pays nothing");
    assert!(r.says("j", "press", json!({ "id": "1-5" })).text.starts_with("Skipped (s2)"));
    // in that app only
    r.says("j", "see", json!({ "app": "Mail" }));
    assert!(r.says("j", "press", json!({ "id": "2-1" })).ok);
    // with both ticked it goes
    let r = rig_jobs(Nobody::Allow(vec![Tick::Send, Tick::Pay]));
    r.d.set_seen(&notes(), seen(vec![price()]));
    r.says("j", "see", json!({ "app": "Notes" }));
    assert!(r.says("j", "press", json!({ "id": "1-2" })).ok);
    // after a restart it is not known where it was written
    let r = rig_jobs(send());
    *r.w.before.lock().unwrap() = Before { amount: true, ..Default::default() };
    r.says("j", "see", json!({ "app": "Notes" }));
    assert!(r.says("j", "press", json!({ "id": "1-2" })).text.starts_with("Skipped"));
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
