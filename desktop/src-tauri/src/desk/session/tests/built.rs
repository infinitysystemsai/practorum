// The app that a run built: its tester starts it and uses it without a list and without a first yes.
use super::*;

fn j() -> Owner {
    Owner::Job("j".into())
}
fn k() -> Owner {
    Owner::Job("k".into())
}
/// A program that a run built: it has no id.
fn shop(pid: i32) -> AppId {
    AppId { name: "Shop".into(), id: String::new(), pid, started: pid as u64 }
}

/// `rig` with two jobs, `j` and `k`, that have no list. The fake finds what an app shows by its id, so twins need one each.
fn rig_built() -> Rig {
    rig_built_on(System::Mac)
}
fn rig_built_on(sys: System) -> Rig {
    let r = rig_on(sys);
    r.w.turns.lock().unwrap().extend([(j(), 11), (k(), 12)]);
    for (id, o) in [("j", j()), ("k", k())] {
        r.w.known.lock().unwrap().insert(o, Known { title: format!("Job {id}"), nobody: Nobody::Skip, start: true, apps: vec![], ..listed() });
    }
    r
}

impl Rig {
    fn asks(&self, o: &Owner, tool: &str, args: Value) -> Job {
        let turn = self.w.turns().iter().find(|t| t.0 == *o).unwrap().1;
        Job::new(o.clone(), turn, parse(self.desk.sys, tool, &args).unwrap(), self.w.now() + DEADLINE)
    }
    fn tells(&self, o: &Owner, tool: &str, args: Value) -> Reply {
        self.reply(&mut self.asks(o, tool, args))
    }
    /// This program runs for the job and has a window with a button that sends.
    fn runs(&self, o: &Owner, app: &AppId, own: Own) {
        self.w.programs.lock().unwrap().insert(app.pid, (o.clone(), Ok(own)));
        self.shows(app, seen(vec![ctl(&format!("{}-1", app.pid), "AXButton", "Send")]));
    }
    fn shows(&self, app: &AppId, s: Seen) {
        self.d.set_seen(app, s);
        let mut all = self.d.windows_of(&|pid| pid != app.pid);
        all.push(app.clone());
        self.d.set_shown(&all);
    }
    fn gone(&self, pid: i32) {
        self.w.programs.lock().unwrap().remove(&pid);
        self.d.set_shown(&self.d.windows_of(&|p| p != pid));
    }
}

#[test]
fn the_app_a_run_built_needs_no_list_no_first_yes_and_no_question() {
    let r = rig_built();
    r.runs(&j(), &shop(300), Own::Yes);   // `resolve` does not find it: the system lists it as no app
    let a = r.tells(&j(), "see", json!({"app": "Shop"}));
    assert!(a.ok && a.image.is_some(), "{a:?}");
    assert!(r.tells(&j(), "press", press("300-1")).ok, "a button that sends");
    assert_eq!(r.d.acts(), [(shop(300), Act::Press("300-1".into()), false)]);
    assert_eq!(*r.w.did.lock().unwrap(), [(j(), "Shop".into(), true, false, "see", "done"), (j(), "Shop".into(), true, false, "press", "done")]);
    // it may turn out to be one with the user's data only later, and may stop to be one: a look says it each time
    for own in [Own::SameIdInstalled, Own::IdNotKnown] {
        r.runs(&j(), &shop(300), own);
        r.tells(&j(), "see", json!({"app": "Shop"}));
        r.tells(&j(), "see", json!({"app": "Shop"}));
    }
    assert_eq!(r.w.did.lock().unwrap()[2..], [(j(), "Shop".into(), true, true, "see", "done"), (j(), "Shop".into(), true, false, "see", "done")]);
    r.runs(&j(), &shop(300), Own::Yes);
    r.w.did.lock().unwrap().clear();
    r.tells(&j(), "see", json!({"app": "Shop"}));
    // what the agent says itself adds nothing either: it is its own app
    assert!(r.tells(&j(), "press", json!({"id": "300-1", "effect": "pay"})).ok);
    // `open` would start the one the user has
    assert!(r.tells(&j(), "open_app", json!({"name": "Shop"})).text.contains("open already"));
    assert_eq!(r.d.acts().len(), 2);
}

#[test]
fn an_id_that_is_not_known_or_that_an_app_of_the_user_has_keeps_the_risk_question() {
    for own in [Own::IdNotKnown, Own::SameIdInstalled] {
        let r = rig_built();
        r.runs(&j(), &shop(300), own);
        assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok, "{own:?}: no list and no first yes");
        let a = r.tells(&j(), "press", press("300-1"));
        assert!(a.text.starts_with("Skipped (s1)"), "{own:?}: {a:?}");
        assert!(r.d.acts().is_empty());
        let s = r.w.skipped.lock().unwrap()[0].clone();
        assert_eq!((s.app.as_str(), s.own, s.act.as_str()), ("Shop", true, "press"));
    }
}

#[test]
fn the_id_an_app_gives_itself_adds_a_question_and_takes_none_away() {
    // Return sends in a mail app; Cmd+R reloads in a browser, and may be a reply anywhere else
    for (id, combo) in [("com.apple.mail", "enter"), ("com.apple.Safari", "cmd+r")] {
        let r = rig_built();
        let app = AppId { id: id.into(), ..shop(300) };
        r.runs(&j(), &app, Own::SameIdInstalled);
        r.d.set_target(Target { control: Some(ctl("300-1", "AXTextField", "Subject")), ..Default::default() });
        assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
        let a = r.tells(&j(), "key", json!({"app": "Shop", "combo": combo}));
        assert!(a.text.starts_with("Skipped (s1)"), "{id}: {a:?}");
    }
}

#[test]
fn a_name_that_fits_both_means_what_was_built() {
    let r = rig_built();
    r.change_job(&j(), |k| k.apps = listed().apps);
    let built = AppId { name: "Notes".into(), id: String::new(), pid: 300, started: 1 };
    r.runs(&j(), &built, Own::Yes);
    assert!(r.tells(&j(), "see", json!({"app": "notes"})).ok);
    r.tells(&j(), "press", press("300-1"));
    assert_eq!(r.d.acts().iter().map(|a| a.0.pid).collect::<Vec<_>>(), [300]);
    // it ended: the name does not go back to the app of the user, or the tester would act there
    r.gone(300);
    let a = r.tells(&j(), "see", json!({"app": "Notes"}));
    assert!(!a.ok && a.text.contains("has no window now"), "{a:?}");
    // another job never started one, so for it the name is the listed app
    r.change_job(&k(), |k| k.apps = listed().apps);
    assert!(r.tells(&k(), "see", json!({"app": "Notes"})).ok);
}

#[test]
fn two_jobs_with_the_same_name_each_get_their_own_process() {
    let r = rig_built();
    let (one, two) = (AppId { id: "one".into(), ..shop(300) }, AppId { id: "two".into(), ..shop(400) });
    r.runs(&j(), &one, Own::Yes);
    r.runs(&k(), &two, Own::Yes);
    for (o, id) in [(j(), "300-1"), (k(), "400-1")] {
        assert!(r.tells(&o, "see", json!({"app": "Shop"})).ok);
        assert!(r.tells(&o, "press", press(id)).ok);
    }
    assert_eq!(r.d.acts().iter().map(|a| a.0.pid).collect::<Vec<_>>(), [300, 400]);
    // neither by its process nor by its id
    for name in ["Shop (400)", "two"] {
        assert!(!r.tells(&j(), "see", json!({"app": name})).ok, "{name}");
    }
}

#[test]
fn twins_of_one_job_are_told_apart_by_their_process() {
    let r = rig_built();
    r.runs(&j(), &AppId { id: "one".into(), ..shop(300) }, Own::Yes);
    r.runs(&j(), &AppId { id: "two".into(), ..shop(400) }, Own::Yes);
    let a = r.tells(&j(), "setup", json!({}));
    assert!(a.text.contains("“Shop (300)”") && a.text.contains("“Shop (400)”"), "{}", a.text);
    assert!(r.tells(&j(), "see", json!({"app": "Shop (300)"})).ok);
    assert!(r.tells(&j(), "press", press("300-1")).ok);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok, "the newest one");
    assert!(r.tells(&j(), "press", press("400-1")).ok);
}

#[test]
fn the_app_starts_again_and_only_the_new_process_counts() {
    let r = rig_built();
    r.runs(&j(), &shop(300), Own::Yes);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    r.gone(300);
    r.runs(&j(), &shop(301), Own::Yes);
    let a = r.tells(&j(), "press", press("300-1"));
    assert!(!a.ok && r.d.acts().is_empty(), "the id of an old look: {a:?}");
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    assert!(r.tells(&j(), "press", press("301-1")).ok);
}

#[test]
fn what_is_own_is_asked_again_before_each_act() {
    let r = rig_built();
    r.runs(&j(), &shop(300), Own::Yes);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    // its process went over to another program
    r.w.programs.lock().unwrap().insert(300, (j(), Err("Shop is another program now".into())));
    assert!(!r.tells(&j(), "press", press("300-1")).ok);
    // while the target is looked for
    r.runs(&j(), &shop(300), Own::Yes);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    let w = r.w.clone();
    r.d.on("target", move |_| _ = w.programs.lock().unwrap().insert(300, (j(), Err("Shop is another program now".into()))));
    let a = r.tells(&j(), "press", press("300-1"));
    assert_eq!(a.text, "Shop is another program now.");
    // and the question comes back with an id that is not known any more
    r.runs(&j(), &shop(300), Own::Yes);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    r.runs(&j(), &shop(300), Own::IdNotKnown);
    assert!(r.tells(&j(), "press", press("300-1")).text.starts_with("Skipped"));
    assert!(r.d.acts().is_empty());
}

#[test]
fn nobody_else_uses_what_a_job_started_also_with_its_id_on_the_list() {
    let r = rig_built();
    let built = app("Notes", 300);
    r.runs(&j(), &built, Own::SameIdInstalled);
    r.d.add_app(built);   // `resolve` finds it before the app of the user
    r.change_job(&k(), |k| k.apps = listed().apps);
    assert!(r.tells(&k(), "see", json!({"app": "Notes"})).ok);
    assert!(r.look("a", "Mail").ok);
    let uses = |o: &Owner| r.desk.lock().sessions[o].holds.iter().map(|h| h.0.pid).collect::<Vec<_>>();
    assert_eq!(uses(&k()), [100], "the one of the user");
    // the app of the user ended: no fallback to the built one
    r.d.set_app(app("Notes", 300));
    assert!(r.tells(&k(), "see", json!({"app": "Notes"})).text.contains("only its tester"));
    assert!(r.done("a", "see", json!({"app": "Notes"})).text.contains("only its tester"));
}

#[test]
fn stop_the_lock_the_never_list_and_the_user_in_it_stay_for_a_built_app() {
    let cases: [(&str, fn(&Rig)); 4] = [
        ("locked", |r| r.d.set_locked(true)),
        ("not trusted", |r| r.change_job(&j(), |k| k.trusted = false)),
        ("is off", |r| r.change_job(&j(), |k| k.on = false)),
        ("Stop", |r| r.desk.stop(None)),
    ];
    for (why, f) in cases {
        let r = rig_built();
        r.runs(&j(), &shop(300), Own::Yes);
        assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
        f(&r);
        for (tool, args) in [("press", press("300-1")), ("see", json!({"app": "Shop"})), ("start_built_app", json!({"program": "x", "folder": "", "args": []}))] {
            let a = r.tells(&j(), tool, args);
            assert!(!a.ok && a.text.contains(why), "{why} {tool}: {a:?}");
        }
        assert!(r.d.acts().is_empty());
    }
    let r = rig_built();
    r.runs(&j(), &AppId { name: "Terminal".into(), ..shop(300) }, Own::Yes);
    assert!(r.tells(&j(), "see", json!({"app": "Terminal"})).text.contains("never"));
    let r = rig_built();
    r.runs(&j(), &shop(300), Own::Yes);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    r.d.set_front(Some(shop(300)));
    r.d.set_idle(Some(S));
    assert_eq!(r.desk.step(&mut r.asks(&j(), "press", press("300-1"))), Step::Wait);
}

#[test]
fn an_act_that_opens_a_window_of_another_process_does_not_open_that_one() {
    let r = rig_built();
    r.runs(&j(), &shop(300), Own::Yes);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    assert!(r.tells(&j(), "press", press("300-1")).ok);
    r.d.set_front(Some(app("Mail", 101)));
    let a = r.tells(&j(), "see", json!({"app": "Mail"}));
    assert!(!a.ok && a.text.contains("not on this job's app list"), "{a:?}");
}

#[test]
fn a_look_without_a_picture_gives_the_controls_and_no_point() {
    let r = rig_built();
    r.runs(&j(), &shop(300), Own::Yes);
    r.shows(&shop(300), Seen { no_picture: Some("the screen is off".into()), ..seen(vec![ctl("300-1", "AXButton", "Buy")]) });
    let a = r.tells(&j(), "see", json!({"app": "Shop"}));
    assert!(a.ok && a.image.is_none() && a.text.contains("Buy"), "{a:?}");
    assert_eq!(r.tells(&j(), "click", json!({"app": "Shop", "x": 1, "y": 1})), no(NO_POINT));
    assert!(r.tells(&j(), "press", press("300-1")).ok);
    let a = r.tells(&j(), "keep_picture", json!({"scenario": 1, "note": "x"}));
    assert!(!a.ok && a.text.contains("the screen is off") && r.w.pictures.lock().unwrap().is_empty(), "{a:?}");
}

// ---------- the start ----------

impl Rig {
    fn change_job(&self, o: &Owner, f: impl FnOnce(&mut Known)) {
        f(self.w.known.lock().unwrap().get_mut(o).unwrap());
    }
    /// A start of the app, and what gives its answer.
    fn starts(&self) -> (Job, std::sync::mpsc::Sender<Result<(i32, u64), String>>) {
        let (says, answer) = channel();
        self.w.starts.lock().unwrap().push(Starting { log: "/out/1.log".into(), answer });
        (self.asks(&j(), "start_built_app", json!({"program": "build/Shop.app", "folder": "", "args": ["--key", "s3cret"]})), says)
    }
}

#[test]
fn a_start_waits_for_the_first_window_and_holds_up_nobody() {
    let r = rig_built();
    let (mut a, says) = r.starts();
    assert_eq!(r.desk.step(&mut a), Step::Wait);
    assert_eq!(r.desk.step(&mut a), Step::Wait);
    assert!(r.look("a", "Notes").ok, "a chat works meanwhile");
    says.send(Ok((300, 300))).unwrap();
    r.w.programs.lock().unwrap().insert(300, (j(), Ok(Own::Yes)));
    assert_eq!(r.desk.step(&mut a), Step::Wait, "no window yet");
    r.runs(&j(), &shop(300), Own::Yes);
    let a = r.reply(&mut a);
    assert!(a.ok && a.text.contains("“Shop”") && a.text.contains("/out/1.log"), "{a:?}");
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
}

#[test]
fn a_start_that_fails_ends_at_once_or_shows_nothing_says_so() {
    let r = rig_built();
    let a = r.tells(&j(), "start_built_app", json!({"program": "/usr/bin/true", "folder": "", "args": []}));
    assert_eq!(a, no("Nothing was started. It is not in the worktree of this run."));
    let (mut a, says) = r.starts();
    r.desk.step(&mut a);
    says.send(Err("The disk is full.".into())).unwrap();
    assert_eq!(r.reply(&mut a), no("Nothing was started. The disk is full."));
    let (mut a, says) = r.starts();
    r.desk.step(&mut a);
    drop(says);
    assert!(!r.reply(&mut a).ok, "its thread died");
    let (mut a, says) = r.starts();
    r.desk.step(&mut a);
    says.send(Ok((300, 300))).unwrap();
    assert!(r.reply(&mut a).text.contains("has ended already"));
    let (mut a, says) = r.starts();
    r.desk.step(&mut a);
    says.send(Ok((300, 300))).unwrap();
    r.w.programs.lock().unwrap().insert(300, (j(), Ok(Own::Yes)));
    assert_eq!(r.desk.step(&mut a), Step::Wait);
    r.later(WINDOW_IN);
    assert!(r.reply(&mut a).text.contains("no window yet"));
    // it runs without a window: its name does not mean an app of the user
    r.change_job(&j(), |k| k.apps = vec![("Shop".into(), "com.apple.Mail".into())]);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).text.contains("has no window now"));
}

#[test]
fn a_refused_start_takes_no_listed_app_away() {
    let r = rig_built();
    r.change_job(&j(), |k| k.apps = listed().apps);
    let start = || {
        let (says, answer) = channel();
        r.w.starts.lock().unwrap().push(Starting { log: "/out/1.log".into(), answer });
        (r.asks(&j(), "start_built_app", json!({"program": "build/Notes.app", "folder": "", "args": []})), says)
    };
    let see = || r.tells(&j(), "see", json!({"app": "Notes"}));
    let guarded = || see().text.contains("has no window now");
    let (mut a, says_a) = start();
    r.desk.step(&mut a);
    assert!(guarded(), "it may be the one that starts");
    let (mut b, says_b) = start();
    r.desk.step(&mut b);
    says_a.send(Err("It is not in the worktree of this run.".into())).unwrap();
    assert!(!r.reply(&mut a).ok);
    assert!(guarded(), "the other one still starts");
    says_b.send(Err("It is not in the worktree of this run.".into())).unwrap();
    assert!(!r.reply(&mut b).ok);
    assert!(see().ok, "nothing of that name was started");
    // nobody knows whether that one started
    let (mut a, says) = start();
    r.desk.step(&mut a);
    drop(says);
    assert!(!r.reply(&mut a).ok && guarded());
    // started once, it is the job's name for good, also after a later start was refused
    let r = rig_built();
    r.change_job(&j(), |k| k.apps = listed().apps);
    for said in [Ok((300, 300)), Err("The disk is full.".to_string())] {
        let (mut a, says) = r.starts();
        r.desk.step(&mut a);
        says.send(said).unwrap();
        r.reply(&mut a);
        assert!(r.tells(&j(), "see", json!({"app": "Shop"})).text.contains("has no window now"));
    }
}

#[test]
fn a_start_that_comes_to_the_front_goes_back() {
    let r = rig_built();
    let (mut a, says) = r.starts();
    r.desk.step(&mut a);
    says.send(Ok((300, 300))).unwrap();
    r.runs(&j(), &shop(300), Own::Yes);
    r.d.set_front(Some(shop(300)));
    let a = r.reply(&mut a);
    assert!(a.ok && r.d.activated() == [editor()], "{a:?}");
}

#[test]
fn a_chat_and_an_app_task_are_refused_the_start_and_nothing_is_printed_of_the_arguments() {
    let r = rig_built();
    for (tool, args) in [("start_built_app", json!({"program": "x", "folder": "", "args": ["s3cret"]})), ("keep_picture", json!({"scenario": 1, "note": ""}))] {
        assert!(!r.done("a", tool, args).ok, "{tool}");
    }
    let (mut a, says) = r.starts();
    r.desk.step(&mut a);
    says.send(Err("no".into())).unwrap();
    let a = r.reply(&mut a);
    let notes = format!("{a:?} {:?} {:?} {:?}", r.w.notes.lock().unwrap(), r.w.did.lock().unwrap(), r.asks(&j(), "start_built_app", json!({"program": "x", "args": ["s3cret"]})).call);
    assert!(!notes.contains("s3cret"), "{notes}");
}

#[test]
fn the_two_tools_take_exactly_their_arguments() {
    let p = |t: &str, a: Value| parse(System::Mac, t, &a);
    assert_eq!(p("start_built_app", json!({"program": "a", "folder": "b", "args": ["c"]})),
               Ok(Call::StartBuilt(Ask { program: "a".into(), folder: "b".into(), args: vec!["c".into()] })));
    assert_eq!(p("keep_picture", json!({"scenario": 3, "note": "it adds"})), Ok(Call::KeepPicture(3, "it adds".into())));
    for (tool, args) in [
        ("start_built_app", json!({"folder": ""})), ("start_built_app", json!({"program": ""})), ("start_built_app", json!({"program": "a", "args": "b"})),
        ("start_built_app", json!({"program": "a", "args": [1]})), ("start_built_app", json!({"program": "a", "args": vec!["b"; 101]})),
        ("start_built_app", json!({"program": "a", "args": ["b".repeat(TEXT_MAX + 1)]})), ("start_built_app", json!({"program": "a", "env": {}})),
        ("keep_picture", json!({"note": "a"})), ("keep_picture", json!({"scenario": 0, "note": "a"})), ("keep_picture", json!({"scenario": 100, "note": "a"})),
        ("keep_picture", json!({"scenario": "1", "note": "a"})), ("keep_picture", json!({"scenario": 1, "note": "a".repeat(301)})),
        ("keep_picture", json!({"scenario": 1, "note": "a", "path": "/x"})),
    ] {
        assert!(p(tool, args.clone()).is_err(), "{tool} {}", args.to_string().chars().take(80).collect::<String>());
    }
}

// ---------- pictures ----------

#[test]
fn a_picture_is_kept_of_the_built_app_only_and_of_the_newest_look() {
    let keep = |r: &Rig| r.tells(&j(), "keep_picture", json!({"scenario": 2, "note": "the basket"}));
    let r = rig_built();
    assert!(keep(&r).text.contains("Look at the app with see first"));
    for own in [Own::Yes, Own::IdNotKnown] {
        r.w.pictures.lock().unwrap().clear();
        r.runs(&j(), &shop(300), own);
        assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
        assert!(keep(&r).ok, "{own:?}");
        assert_eq!(*r.w.pictures.lock().unwrap(), [("Shop".to_string(), 2, "the basket".to_string(), vec![1, 2, 3])]);
    }
    // on Windows it runs with the user's own folders
    for own in [Own::Yes, Own::IdNotKnown] {
        let r = rig_built_on(System::Windows);
        r.runs(&j(), &shop(300), own);
        assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
        assert_eq!(keep(&r), no("“Shop” runs with the user's own folders here, so its window may show their data and its picture is not kept. Say in words what you saw."));
        assert!(r.w.pictures.lock().unwrap().is_empty());
    }
    r.w.pictures.lock().unwrap().clear();
    // the user has an app with its id: the window may show what is theirs
    r.runs(&j(), &shop(300), Own::SameIdInstalled);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    assert!(keep(&r).text.contains("may show their data"));
    // a listed app of the user, also after a look at the built one
    r.runs(&j(), &shop(300), Own::Yes);
    r.change_job(&j(), |k| k.apps = listed().apps);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    assert!(r.tells(&j(), "see", json!({"app": "Notes"})).ok);
    assert!(keep(&r).text.contains("is not an app that this run built"));
    // too large to send, so nobody saw it
    r.shows(&shop(300), Seen { jpeg: vec![0; PICTURE_MAX], ..seen(vec![]) });
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    assert!(keep(&r).text.contains("too large"));
    assert!(r.w.pictures.lock().unwrap().is_empty());
}

#[test]
fn a_program_that_changed_while_its_picture_was_taken_gives_none() {
    let r = rig_built();
    r.runs(&j(), &shop(300), Own::Yes);
    let w = r.w.clone();
    r.d.on("see", move |_| _ = w.programs.lock().unwrap().insert(300, (j(), Err("Shop is another program now".into()))));
    assert!(!r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    assert!(!r.tells(&j(), "keep_picture", json!({"scenario": 1, "note": ""})).ok && r.w.pictures.lock().unwrap().is_empty());
}

#[test]
fn a_return_in_a_built_web_page_app_on_windows_goes_nowhere_in_the_background() {
    let r = rig_built_on(System::Windows);
    r.runs(&j(), &shop(300), Own::Yes);
    r.d.set_web(true);
    assert!(r.tells(&j(), "see", json!({"app": "Shop"})).ok);
    let a = r.tells(&j(), "key", json!({"app": "Shop", "combo": "enter"}));
    assert!(!a.ok && a.text.contains("takes no Return"), "{a:?}");
    assert!(r.tells(&j(), "press", press("300-1")).ok);
}
