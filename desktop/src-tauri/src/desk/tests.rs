use super::driver::fake::FakeDriver;
use super::driver::{AppId, Seen};
use super::*;

struct Place {
    app: Arc<App>,
    dir: PathBuf,
}

/// A chat `ab12` with a trusted turn; computer use on for Notes, in the app and in the chat's file.
fn place() -> Place {
    place_on(System::Mac)
}

fn place_on(sys: System) -> Place {
    static N: AtomicU64 = AtomicU64::new(0);
    let base = std::env::temp_dir().join(format!("practorum-desk-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&base);
    let dir = base.join("chats/ab12");
    fs::create_dir_all(dir.join("desk/requests")).unwrap();
    fs::create_dir_all(base.join("state")).unwrap();
    fs::write(dir.join("messages.jsonl"), "{\"event\":\"turn_start\"}\n").unwrap();
    let p = Place { app: Arc::new(App::new(sys, base.join("chats"), base.join("state"))), dir };
    p.meta(json!({"id": "ab12", "title": "T", "cwd": "", "computer": {"on": true, "apps": ["Notes"]}}));
    p.app.allow("ab12", true, &[("Notes".into(), "com.apple.Notes".into())], 0, None).unwrap();
    p.app.turn_starts("ab12", false, &json!({"cwd": ""}));
    p
}

fn rid(n: u32) -> String {
    format!("d-{n:012x}")
}

impl Place {
    fn meta(&self, v: Value) {
        fs::write(self.dir.join("meta.json"), v.to_string()).unwrap();
    }
    fn file(&self, name: &str, v: Value) {
        fs::write(self.dir.join("desk/requests").join(name), v.to_string()).unwrap();
    }
    fn ask(&self, n: u32, tool: &str, args: Value) {
        self.file(&format!("{}.json", rid(n)), json!({"id": rid(n), "tool": tool, "args": args, "at": seconds(), "turn": 1.0}));
    }
    fn answer(&self, n: u32) -> Option<Value> {
        read_plain(&self.dir.join("desk/responses").join(format!("{}.json", rid(n))), 4 << 20)
    }
    fn refused(&self, n: u32) -> String {
        let a = self.answer(n).unwrap_or_else(|| panic!("no answer to {n}"));
        assert_eq!(a["ok"], false);
        a["text"].as_str().unwrap().to_string()
    }
}

#[test]
fn a_request_is_taken_once_and_answered_once() {
    let p = place();
    p.ask(2, "see", json!({"app": "Notes"}));
    let mut earlier = json!({"tool": "setup", "args": {}, "at": seconds() - 5.0, "chat": "cd34"});
    p.app.turns.lock().unwrap().get_mut("ab12").unwrap().since -= 100.0;
    p.file(&format!("{}.json", rid(1)), earlier.clone());
    let got = p.app.take();
    assert_eq!(got.iter().map(|r| r.id.clone()).collect::<Vec<_>>(), [rid(1), rid(2)], "oldest first");
    assert!(got.iter().all(|r| r.job.owner == "ab12".into()), "the folder says which chat, not the file");
    // read once, the file goes: it may hold a password, and a quit while a question waits must not leave it
    assert!(p.app.take().is_empty() && !p.dir.join(format!("desk/requests/{}.taken", rid(1))).exists());
    // the same id again while it is open: dropped
    earlier["at"] = json!(seconds());
    p.file(&format!("{}.json", rid(1)), earlier);
    assert!(p.app.take().is_empty());
    let r = Reply { ok: true, text: "hi".into(), image: Some(Arc::new(vec![1, 2, 3, 4])), stop: false };
    p.app.respond(&"ab12".into(), &rid(1), &r);
    assert_eq!(p.answer(1).unwrap(), json!({"ok": true, "text": "hi", "image": "AQIDBA=="}));
    p.app.respond(&"ab12".into(), &rid(2), &Reply { stop: true, ..no("x") });
    assert_eq!(p.answer(2).unwrap(), json!({"ok": false, "text": "x", "stop": true}));
    let left: Vec<_> = fs::read_dir(p.dir.join("desk/requests")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_bad_old_or_homeless_request_is_refused() {
    let p = place();
    p.ask(1, "eval", json!({}));
    p.ask(2, "see", json!({"app": "Notes", "approved": true}));
    let at = |n: u32, at: Value| p.file(&format!("{}.json", rid(n)), json!({"tool": "setup", "args": {}, "at": at}));
    p.app.turns.lock().unwrap().get_mut("ab12").unwrap().since -= 1000.0;
    at(3, json!(seconds() - 61.0));
    at(4, json!(seconds() + 100.0));
    at(5, json!("now"));
    p.file(&format!("{}.json", rid(6)), json!("x".repeat(70_000)));
    fs::write(p.dir.join(format!("desk/requests/{}.json", rid(7))), "{").unwrap();
    for bad in ["d-1.json", "b-000000000001.json", "d-00000000000G.json"] {
        p.file(bad, json!({"tool": "setup", "args": {}, "at": seconds()}));
    }
    assert!(p.app.take().is_empty());
    for (n, why) in [(1, "tool"), (2, "only these"), (3, "old"), (4, "old"), (5, "old"), (7, "old")] {
        assert!(p.refused(n).contains(why), "{n}: {}", p.refused(n));
    }
    assert!(p.answer(6).is_none(), "too large to look at");
    let mut left: Vec<_> = fs::read_dir(p.dir.join("desk/requests")).unwrap().flatten().map(|e| e.file_name()).collect();
    left.sort();
    assert_eq!(left, ["b-000000000001.json", "d-00000000000G.json", "d-1.json"], "what is no request is not touched");
    // filed in an earlier turn
    at(8, json!(seconds() - 2.0));
    p.app.turn_starts("ab12", false, &json!({"cwd": ""}));
    assert!(p.app.take().is_empty() && p.refused(8).contains("old"));
    // no turn runs
    p.app.turn_ends(p.app.turns()[0].1);
    p.ask(9, "setup", json!({}));
    assert!(p.app.take().is_empty() && p.refused(9).contains("turn"));
}

#[test]
fn on_windows_the_time_of_the_file_counts_and_elsewhere_the_one_in_it() {
    // (the clock in the request, the time of the file: seconds ago), and whether it is taken
    for (sys, at, file, taken) in [
        (System::Windows, 300.0, 1, true), (System::Windows, 0.0, 61, false), (System::Windows, 300.0, 50, true),
        (System::Windows, 0.0, 200, false),   // from before this turn
        (System::Mac, 300.0, 1, false), (System::Mac, 0.0, 61, true), (System::X11, 300.0, 1, false), (System::Wayland, 0.0, 61, true),
    ] {
        let p = place_on(sys);
        p.app.turns.lock().unwrap().get_mut("ab12").unwrap().since -= 100.0;
        p.file(&format!("{}.json", rid(1)), json!({"tool": "setup", "args": {}, "at": seconds() - at}));
        let f = fs::File::options().write(true).open(p.dir.join(format!("desk/requests/{}.json", rid(1)))).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(file)).unwrap();
        drop(f);
        let got = p.app.take();
        assert_eq!(got.len() == 1, taken, "{sys:?} {at} {file}");
        if !taken {
            assert!(p.refused(1).contains("old"));
        } else if sys == System::Windows {
            let left = Duration::from_secs(540 - file);
            assert!(got[0].job.until <= p.app.now() + left, "its time runs from then too, less what the tool may have waited before");
        }
        // a file from the future: the tool gives up 630 s after its call, which was up to 55 s before this
        if sys == System::Windows {
            let p = place_on(sys);
            p.ask(3, "setup", json!({}));
            let f = fs::File::options().write(true).open(p.dir.join(format!("desk/requests/{}.json", rid(3)))).unwrap();
            f.set_modified(SystemTime::now() + Duration::from_secs(50)).unwrap();
            drop(f);
            assert!(p.app.take()[0].job.until <= p.app.now() + Duration::from_secs(630 - 55 - 30));
        }
        // filed in an earlier turn, a moment ago
        let p = place_on(sys);
        p.ask(2, "setup", json!({}));
        std::thread::sleep(Duration::from_millis(20));
        p.app.turn_starts("ab12", false, &json!({"cwd": ""}));
        assert!(p.app.take().is_empty() && p.refused(2).contains("old"), "{sys:?}");
    }
}

#[test]
fn only_so_many_requests_are_open_at_once() {
    let p = place();
    (1..=10).for_each(|n| p.ask(n, "setup", json!({})));
    assert_eq!(p.app.take().len(), OPEN_MAX);
    assert_eq!((1..=10).filter(|n| p.answer(*n).is_some_and(|a| a["text"].as_str().unwrap().contains("Too many"))).count(), 2);
}

#[cfg(unix)]
#[test]
fn links_and_pipes_are_never_followed() {
    use std::os::unix::fs::symlink;
    let p = place();
    let out = p.dir.parent().unwrap().parent().unwrap().join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("r.json"), json!({"tool": "setup", "args": {}, "at": seconds()}).to_string()).unwrap();
    symlink(out.join("r.json"), p.dir.join(format!("desk/requests/{}.json", rid(1)))).unwrap();
    assert!(p.app.take().is_empty() && out.join("r.json").exists() && p.answer(1).is_none());
    // the answers' folder, a planted temp file, and the whole desk folder
    symlink(&out, p.dir.join("desk/responses")).unwrap();
    p.ask(2, "eval", json!({}));
    assert!(p.app.take().is_empty());
    fs::remove_file(p.dir.join("desk/responses")).unwrap();
    fs::create_dir(p.dir.join("desk/responses")).unwrap();
    symlink(out.join("stolen"), p.dir.join(format!("desk/responses/{}.json.tmp", rid(3)))).unwrap();
    p.ask(3, "eval", json!({}));
    assert!(p.app.take().is_empty() && p.refused(3).contains("tool"));
    fs::rename(p.dir.join("desk"), out.join("desk")).unwrap();
    symlink(out.join("desk"), p.dir.join("desk")).unwrap();
    p.ask(4, "setup", json!({}));
    assert!(p.app.take().is_empty() && out.join("desk/requests").join(format!("{}.json", rid(4))).exists());
    assert_eq!(fs::read_dir(&out).unwrap().count(), 2, "nothing new");
    // a pipe in the place of the chat's file does not hold us up
    fs::remove_file(p.dir.join("meta.json")).unwrap();
    let c = std::ffi::CString::new(p.dir.join("meta.json").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    assert!(!p.app.known(&"ab12".into()).on);
}

#[test]
fn the_chats_file_takes_away_and_never_gives() {
    let yes = json!({"apps": [{"name": "Notes", "id": "com.apple.Notes"}, {"name": "com.apple.mail", "id": "com.apple.mail"}, {"name": "Foo", "id": ""}]});
    let file = |on: bool, apps: Value| json!({"computer": {"on": on, "apps": apps}});
    let names = |k: &Known| k.apps.iter().map(|a| a.0.clone()).collect::<Vec<_>>();
    let k = compare(Some(&yes), &file(true, json!(["notes", "COM.apple.mail", "Foo"])));
    assert!(k.on && !k.claims_on && k.claims.is_empty());
    assert_eq!(names(&k), ["Notes", "com.apple.mail", "Foo"]);
    // an agent adds an app
    let k = compare(Some(&yes), &file(true, json!(["Notes", "Safari", 3, "com.apple.Notes"])));
    assert_eq!((names(&k), k.claims.clone()), (vec!["Notes".to_string()], vec!["Safari".to_string()]));
    let k = compare(Some(&yes), &file(false, json!(["Notes"])));
    assert!(!k.on && !k.claims_on);
    let k = compare(None, &file(true, json!(["Notes"])));
    assert!(!k.on && k.claims_on && k.apps.is_empty() && k.claims == ["Notes"]);
    for odd in [json!(null), json!({}), json!({"computer": "on"}), json!({"computer": {"on": "true", "apps": "Notes"}})] {
        assert!(!compare(Some(&yes), &odd).on, "{odd}");
    }
}

#[test]
fn the_window_learns_which_apps_the_user_confirmed() {
    let p = place();
    let file = |apps: Value| fs::write(p.dir.join("meta.json"), json!({"computer": {"on": true, "apps": apps}}).to_string()).unwrap();
    file(json!(["Notes", "Safari"]));
    assert_eq!(p.app.list("ab12"), json!({"on": true, "apps": ["Notes"], "open": ["Safari"], "more": 0, "shared": null}));
    p.app.forbid(None, false).unwrap();
    assert_eq!(p.app.list("ab12"), json!({"on": false, "apps": ["Notes"], "open": ["Safari"], "more": 0, "shared": null}), "a Stop forgets no name");
    p.app.forbid(Some("ab12"), true).unwrap();
    assert_eq!(p.app.list("ab12"), json!({"on": false, "apps": [], "open": ["Notes", "Safari"], "more": 0, "shared": null}), "a deleted chat is forgotten");
    assert_eq!(p.app.list("../x"), json!({"on": false, "apps": [], "open": [], "more": 0, "shared": null}));
}

#[test]
fn the_names_of_a_chats_file_cannot_hide_what_they_are_nor_fill_the_window() {
    let p = place();
    let mut apps = vec!["Notes\u{202e}  gnihtyna”. Confirm".to_string(), "x".repeat(5000)];
    apps.extend((0..100).map(|n| format!("App {n}")));
    fs::write(p.dir.join("meta.json"), json!({"computer": {"on": true, "apps": apps}}).to_string()).unwrap();
    let l = p.app.list("ab12");
    assert_eq!(l["open"][0], "Notes‹U+202E› gnihtyna\". Confirm");
    assert_eq!(l["open"][1], format!("{}… (4936 more characters)", "x".repeat(64)));
    assert_eq!((l["open"].as_array().unwrap().len(), &l["more"]), (20, &json!(82)));
}

#[test]
fn what_the_user_confirmed_outlives_the_app_but_not_an_edit_while_it_runs() {
    let p = place();
    let file = p.app.state.join("desk-confirmed.json");
    let again = || App::new(System::Mac, p.app.root.clone(), p.app.state.clone());
    assert_eq!(again().confirmed().get("ab12"), Some(&json!({"on": true, "apps": [{"name": "Notes", "id": "com.apple.Notes"}], "project": null, "closed": null})));
    fs::write(&file, json!({"ab12": {"apps": [{"name": "Safari", "id": "com.apple.Safari"}]}}).to_string()).unwrap();
    assert_eq!(p.app.known(&"ab12".into()).apps, [("Notes".to_string(), "com.apple.Notes".to_string())]);
    p.app.allow("cd34", true, &[], 0, None).unwrap();
    assert_eq!(again().confirmed().len(), 2, "what the app knows is written whole");
    p.app.forbid(Some("ab12"), true).unwrap();
    assert!(!p.app.known(&"ab12".into()).on && p.app.known(&"ab12".into()).claims_on);
    p.app.forbid(None, true).unwrap();
    assert!(again().confirmed().is_empty());
}

#[test]
fn off_is_off_whatever_the_chats_file_says_and_the_confirmed_names_stay() {
    let p = place();   // the chat's file says on for Notes, all the time
    let notes = [("Notes".to_string(), "com.apple.Notes".to_string())];
    let off = |app: &App| { let k = app.known(&"ab12".into()); !k.on && k.claims_on && k.apps == notes && k.claims.is_empty() };
    let again = || App::new(System::Mac, p.app.root.clone(), p.app.state.clone());
    for chat in [None, Some("ab12")] {
        p.app.forbid(chat, false).unwrap();
        assert!(off(&p.app) && off(&again()), "Stop, and a restart after it: {chat:?}");
        let n = p.app.offs.load(Ordering::Relaxed);
        p.app.allow("ab12", true, &notes, n, None).unwrap();
        assert!(p.app.known(&"ab12".into()).on);
    }
    // the switch off, with the list as the user left it, also when a Stop came in between
    p.app.allow("ab12", false, &notes, 0, None).unwrap();
    assert!(off(&p.app) && off(&again()));
    // nothing of a chat that is off is taken without a turn, and the desk refuses what comes in one
    let desk = Arc::new(Desk::new(System::Mac, Arc::new(FakeDriver::default()), p.app.clone()));
    p.ask(1, "see", json!({"app": "Notes"}));
    work(&desk, &p.app, &mut p.app.take());
    assert!(p.refused(1).contains("not confirmed") && desk.status().is_empty(), "{}", p.refused(1));
    // a copy of before the switch was in it counts as it did; one with something else there is off
    for (on, counts) in [(None, true), (Some(json!(true)), true), (Some(json!(false)), false), (Some(json!("true")), false)] {
        let mut c = json!({"apps": [{"name": "Notes", "id": "com.apple.Notes"}]});
        on.into_iter().for_each(|on| c["on"] = on);
        assert_eq!(compare(Some(&c), &json!({"computer": {"on": true, "apps": ["Notes"]}})).on, counts, "{c}");
    }
}

#[test]
fn a_yes_that_was_on_its_way_when_the_user_said_stop_does_not_count() {
    let p = place();
    let then = p.app.offs.load(Ordering::Relaxed);
    p.app.forbid(None, false).unwrap();
    assert!(p.app.allow("ab12", true, &[], then, None).is_err());
    assert!(!p.app.known(&"ab12".into()).on);
    p.app.allow("ab12", true, &[], then + 1, None).unwrap();
}

#[test]
fn the_turn_says_whether_it_may_write_and_where_it_works() {
    let p = place();
    let k = p.app.known(&"ab12".into());
    assert!(k.on && k.trusted && !k.read_only && k.title == "T");
    let start = |read_only: bool, meta: Value| {
        p.app.turn_starts("ab12", read_only, &meta);
        p.app.known(&"ab12".into())
    };
    assert!(start(true, json!({"cwd": ""})).read_only);
    assert!(start(false, json!({"cwd": "", "track": "t1"})).read_only);
    assert!(!start(false, json!({"cwd": "", "untrusted": true})).trusted);
    // a folder: only with the user's trust; what the agent writes into the file since does not count
    let folder = p.app.state.parent().unwrap().join("repo");
    fs::create_dir_all(&folder).unwrap();
    assert!(!start(false, json!({"cwd": folder})).trusted);
    crate::permissions::set_trust_in(&p.app.state, folder.to_str().unwrap(), Some(true)).unwrap();
    assert!(p.app.known(&"ab12".into()).trusted);
    crate::permissions::set_trust_in(&p.app.state, folder.to_str().unwrap(), Some(false)).unwrap();
    assert!(!p.app.known(&"ab12".into()).trusted);
    // the file can still take away
    assert!(start(false, json!({"cwd": ""})).trusted);
    p.meta(json!({"cwd": "", "untrusted": true, "track": "x", "computer": {"on": true, "apps": ["Notes"]}}));
    let k = p.app.known(&"ab12".into());
    assert!(!k.trusted && k.read_only);
}

/// A trusted repo with Mail on its list, Safari on the list for everything, and Notes on the chat's own, which works in the repo.
fn three_lists() -> (Place, Arc<FakeDriver>, Arc<Desk>) {
    let app = |name: &str, id: &str, pid| AppId { name: name.into(), id: id.into(), pid, started: 7 };
    let apps = [app("Notes", "com.apple.Notes", 100), app("Mail", "com.apple.mail", 101), app("Safari", "com.apple.Safari", 102)];
    let p = place();
    let repo = p.app.state.with_file_name("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    let repo = repo.canonicalize().unwrap();
    crate::permissions::set_trust_in(&p.app.state, repo.to_str().unwrap(), Some(true)).unwrap();
    let meta = json!({"id": "ab12", "title": "T", "cwd": repo, "computer": {"on": true, "apps": ["Notes"]}});
    p.meta(meta.clone());
    p.app.forbid(Some("ab12"), true).unwrap();
    p.app.turn_starts("ab12", false, &meta);
    p.app.allow("ab12", true, &[("Notes".into(), "com.apple.Notes".into())], p.app.offs.load(Ordering::Relaxed), None).unwrap();
    let listed = |n: usize| vec![(apps[n].name.clone(), apps[n].id.clone())];
    p.app.rules.with(|l| {
        l.rules.all = listed(2);
        l.rules.projects.insert(repo, rules::Project { apps: listed(1), ..Default::default() });
    });
    let mut d = FakeDriver::default();
    for a in &apps {
        d = d.with_app(a.clone());
        d.set_seen(a, Seen { jpeg: vec![1, 2, 3], scale: 1.0, controls: vec![], covered: false, left_out: false, no_page: false, no_picture: None });
    }
    let d = Arc::new(d);
    let desk = Arc::new(Desk::new(System::Mac, d.clone(), p.app.clone()));
    (p, d, desk)
}

/// The agent looks at an app, and the user says yes to it when asked. Gives the answer.
fn looks(p: &Place, desk: &Arc<Desk>, n: u32, app: &str) -> Value {
    p.ask(n, "see", json!({"app": app}));
    let mut open = p.app.take();
    work(desk, &p.app, &mut open);
    if let Some(q) = desk.status().iter().find_map(|s| s["question"]["id"].as_str().map(String::from)) {
        desk.answer(&q, "allow_app").unwrap();
        work(desk, &p.app, &mut open);
    }
    p.answer(n).unwrap_or_else(|| panic!("no answer to {n}"))
}

#[test]
fn in_each_mode_a_chat_works_in_the_apps_of_that_list_only() {
    use rules::Lists;
    let (p, _, desk) = three_lists();
    let project_of_chat = p.app.state.with_file_name("repo").canonicalize().unwrap();
    let mut n = 0;
    for (lists, may) in [(Lists::Own, "Notes"), (Lists::Project, "Mail"), (Lists::All, "Safari"), (Lists::Own, "Notes")] {
        p.app.rules.with(|l| l.rules.lists = lists);
        desk.lists_changed();
        let shared = match lists { Lists::Own => Value::Null, Lists::Project => json!({"project": project_of_chat, "ids": ["com.apple.mail"]}), Lists::All => json!({"project": null, "ids": ["com.apple.Safari"]}) };
        assert_eq!(p.app.list("ab12"), json!({"on": true, "apps": [may], "open": [], "more": 0, "shared": shared}), "what the window shows");
        for app in ["Notes", "Mail", "Safari"] {
            n += 1;
            let a = looks(&p, &desk, n, app);
            assert_eq!(a["ok"], app == may, "{lists:?} {app}: {a}");
            assert!(app == may || a["text"].as_str().unwrap().contains("not on this chat's app list"), "{lists:?} {app}: {a}");
        }
    }
}

#[test]
fn an_app_the_user_takes_off_a_shared_list_is_refused_at_the_next_act_of_the_turn() {
    let (p, d, desk) = three_lists();
    p.app.rules.with(|l| l.rules.lists = rules::Lists::All);
    assert_eq!(looks(&p, &desk, 1, "Safari")["ok"], true);
    desk.lists_changed();
    assert_eq!(desk.status().len(), 1, "a change that is not for this chat takes nothing");
    p.app.rules.with(|l| l.rules.all.clear());
    desk.lists_changed();
    assert!(desk.status().is_empty() && desk.picture(&"ab12".into()).is_none(), "the app is free at once");
    p.ask(2, "press_key", json!({"app": "Safari", "key": "a"}));
    work(&desk, &p.app, &mut p.app.take());
    assert!(!p.refused(2).is_empty() && d.acts().is_empty(), "{}", p.refused(2));
    // a question that was open ends too, and a yes to it comes too late
    p.app.rules.with(|l| l.rules.all = vec![("Safari".into(), "com.apple.Safari".into())]);
    p.ask(3, "see", json!({"app": "Safari"}));
    let mut open = p.app.take();
    work(&desk, &p.app, &mut open);
    let q = desk.status()[0]["question"]["id"].as_str().unwrap().to_string();
    p.app.rules.with(|l| l.rules.all.clear());
    desk.lists_changed();
    assert!(desk.status().is_empty() && desk.answer(&q, "allow_app").is_err());
    work(&desk, &p.app, &mut open);
    assert!(open.is_empty() && !p.refused(3).is_empty());
}

/// `three_lists` by project, and another trusted repo with Safari on its list. The chat's file can name that one as its folder.
fn two_projects() -> (Place, Arc<Desk>, impl Fn(&Place, &Path), PathBuf, PathBuf) {
    let (p, _, desk) = three_lists();
    let other = p.app.state.with_file_name("other");
    fs::create_dir_all(other.join(".git")).unwrap();
    let (repo, other) = (p.app.state.with_file_name("repo").canonicalize().unwrap(), other.canonicalize().unwrap());
    crate::permissions::set_trust_in(&p.app.state, other.to_str().unwrap(), Some(true)).unwrap();
    p.app.rules.with(|l| {
        l.rules.lists = rules::Lists::Project;
        l.rules.projects.insert(other.clone(), rules::Project { apps: vec![("Safari".into(), "com.apple.Safari".into())], ..Default::default() });
    });
    let moves = |p: &Place, to: &Path| p.meta(json!({"id": "ab12", "title": "T", "cwd": to, "computer": {"on": true, "apps": ["Notes"]}}));
    (p, desk, moves, repo, other)
}

#[test]
fn a_yes_counts_only_for_the_project_that_the_window_showed() {
    let (p, _, moves, repo, other) = two_projects();
    let (all, safari) = (json!({"project": null, "ids": ["com.apple.Safari"]}), json!({"project": other, "ids": ["com.apple.Safari"]}));
    let notes = [("Notes".to_string(), "com.apple.Notes".to_string())];
    let yes = |shown: &Value| p.app.allow("ab12", true, &notes, p.app.offs.load(Ordering::Relaxed), (!shown.is_null()).then_some(shown));
    p.app.forbid(Some("ab12"), true).unwrap();
    lock(&p.app.turns).clear();
    let shown = p.app.list("ab12");
    assert_eq!((&shown["apps"], &shown["shared"]), (&json!(["Mail"]), &json!({"project": repo, "ids": ["com.apple.mail"]})));
    // the folder in the chat's file changes between the look and the click
    moves(&p, &other);
    assert!(yes(&shown["shared"]).unwrap_err().contains("look at it and try again"));
    assert!(p.app.confirmed().is_empty() && !p.app.known(&"ab12".into()).on);
    // so does the mode, also to and from the chat's own list
    for (lists, shown) in [(rules::Lists::All, &safari), (rules::Lists::Own, &all), (rules::Lists::All, &Value::Null), (rules::Lists::Project, &Value::Null)] {
        p.app.rules.with(|l| l.rules.lists = lists);
        assert!(yes(shown).is_err() && p.app.confirmed().is_empty(), "{lists:?} {shown}");
    }
    // the window draws what counts now, and a yes to that is one
    let shown = p.app.list("ab12");
    assert_eq!((&shown["on"], &shown["apps"], &shown["shared"]), (&json!(false), &json!(["Safari"]), &safari));
    // and for the apps on it: one that came to the list since was not shown
    let list = |apps: &[&str]| p.app.rules.with(|l| l.rules.projects.get_mut(&other).unwrap().apps = apps.iter().map(|a| (a.to_string(), format!("com.apple.{a}"))).collect());
    list(&["Safari", "Photos"]);
    assert!(yes(&shown["shared"]).is_err() && p.app.confirmed().is_empty());
    list(&["Safari"]);
    yes(&shown["shared"]).unwrap();
    assert!(p.app.known(&"ab12".into()).on);
    // off always counts
    moves(&p, &repo);
    p.app.allow("ab12", false, &notes, 0, Some(&shown["shared"])).unwrap();
    assert!(!is_on(&p.app.confirmed()["ab12"]));
}

#[test]
fn the_rules_stay_as_they_are_while_a_yes_is_written_down() {
    let p = place();
    let (done, ended) = std::sync::mpsc::channel();
    let (app, wait) = (&p.app, Duration::from_millis(100));
    std::thread::scope(|s| {
        app.with_confirmed(|_, _| {
            s.spawn(|| app.allow("ab12", true, &[], 0, None));
            std::thread::sleep(wait);   // it has compared the list, and waits to write
            s.spawn(move || { app.rules.with(|l| l.rules.lists = rules::Lists::All); done.send(()) });
            assert!(ended.recv_timeout(wait).is_err());
        });
    });
    assert!(ended.recv().is_ok());
}

#[test]
fn a_turn_in_another_project_than_the_confirmed_one_gets_no_app_until_the_user_confirms_that_one() {
    let (p, desk, moves, repo, other) = two_projects();
    let turn = |p: &Place| p.app.turn_starts("ab12", false, &read_meta(&p.dir).unwrap());
    p.app.allow("ab12", true, &[("Notes".into(), "com.apple.Notes".into())], p.app.offs.load(Ordering::Relaxed), Some(&json!({"project": repo, "ids": ["com.apple.mail"]}))).unwrap();
    assert_eq!(looks(&p, &desk, 1, "Mail")["ok"], true);
    // the file names another folder: the turn that runs works where it did
    moves(&p, &other);
    assert_eq!(looks(&p, &desk, 2, "Mail")["ok"], true);
    assert_eq!(looks(&p, &desk, 3, "Safari")["ok"], false);
    assert_eq!(p.app.list("ab12")["shared"]["project"], json!(repo), "and the window shows that one");
    // the next turn runs in that folder
    turn(&p);
    for (n, app) in [(4, "Mail"), (5, "Safari"), (6, "Notes")] {
        assert_eq!(looks(&p, &desk, n, app)["ok"], false, "{app}");
    }
    let shown = p.app.list("ab12");
    assert_eq!((&shown["on"], &shown["apps"]), (&json!(false), &json!(["Safari"])));
    p.app.allow("ab12", true, &[("Notes".into(), "com.apple.Notes".into())], p.app.offs.load(Ordering::Relaxed), Some(&shown["shared"])).unwrap();
    assert_eq!(looks(&p, &desk, 7, "Safari")["ok"], true);
    assert_eq!(looks(&p, &desk, 8, "Mail")["ok"], false);
}

#[test]
fn a_damaged_rules_file_gives_no_chat_an_app_until_the_user_confirms_it_again() {
    let (p, _, _) = three_lists();
    fs::write(p.app.state.join("desk-rules.json"), "{").unwrap();
    let app = Arc::new(App::new(System::Mac, p.app.root.clone(), p.app.state.clone()));
    app.turn_starts("ab12", false, &read_meta(&p.dir).unwrap());
    let k = app.known(&"ab12".into());
    assert!(!k.on && k.claims_on && k.apps.is_empty() && k.claims == ["Notes"], "{k:?}");
    app.allow("ab12", true, &[("Notes".into(), "com.apple.Notes".into())], 0, None).unwrap();
    let k = app.known(&"ab12".into());
    assert!(k.on && k.apps.len() == 1 && k.claims.is_empty(), "{k:?}");
}

#[test]
fn the_end_of_an_old_turn_does_not_end_the_next_one() {
    let p = place();
    let old = p.app.turns()[0].1;
    let new = p.app.turn_starts("ab12", false, &json!({"cwd": ""}));
    p.app.turn_ends(old);
    assert_eq!(p.app.turns(), [("ab12".into(), new)]);
    p.app.turn_ends(new);
    assert!(p.app.turns().is_empty() && !p.app.known(&"ab12".into()).trusted);
}

#[test]
fn a_note_goes_into_the_running_turn_only() {
    let p = place();
    let log = || fs::read_to_string(p.dir.join("messages.jsonl")).unwrap();
    p.app.note(&"ab12".into(), "hi");
    assert!(log().ends_with("{\"event\":\"notice\",\"kind\":\"computer\",\"text\":\"hi\"}\n"), "{}", log());
    fs::write(p.dir.join("messages.jsonl"), "{\"event\":\"turn_done\"}\n").unwrap();
    p.app.note(&"ab12".into(), "late");
    assert!(!log().contains("late"), "a closed turn stays closed");
}

#[test]
fn what_is_left_of_a_turn_is_removed() {
    let p = place();
    fs::create_dir_all(p.dir.join("desk/responses")).unwrap();
    p.app.respond(&"ab12".into(), &rid(1), &no("x"));
    fs::write(p.dir.join("desk/responses/other.txt"), "").unwrap();
    // the next turn has an answer already
    std::thread::sleep(Duration::from_millis(20));
    p.app.turn_starts("ab12", false, &json!({"cwd": ""}));
    std::thread::sleep(Duration::from_millis(20));
    p.app.respond(&"ab12".into(), &rid(2), &no("x"));
    p.app.over(&"ab12".into());
    assert!(p.answer(1).is_none() && p.answer(2).is_some());
    p.app.turn_ends(p.app.turns()[0].1);
    p.app.over(&"ab12".into());
    let left: Vec<_> = fs::read_dir(p.dir.join("desk/responses")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["other.txt"]);
}

#[test]
fn a_request_left_taken_by_a_crash_goes_when_the_app_starts_or_a_turn_begins() {
    let p = place();
    let other = p.dir.with_file_name("cd34");
    fs::create_dir_all(other.join("desk/requests")).unwrap();
    let names = |dir: &Path| { let mut n: Vec<_> = fs::read_dir(dir.join("desk/requests")).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect(); n.sort(); n };
    for dir in [&p.dir, &other] {
        for name in [format!("{}.taken", rid(1)), format!("{}.json", rid(2)), "notes.taken".into()] {
            fs::write(dir.join("desk/requests").join(name), "{\"args\": {\"text\": \"hunter2\"}}").unwrap();
        }
    }
    p.app.turn_starts("cd34", false, &json!({"cwd": ""}));
    assert_eq!(names(&other), [format!("{}.json", rid(2)), "notes.taken".into()], "only what has the name of a request");
    assert_eq!(names(&p.dir).len(), 3, "another chat's turn changes nothing here");
    p.app.left_taken();
    assert_eq!(names(&p.dir), [format!("{}.json", rid(2)), "notes.taken".into()]);
}

#[test]
fn what_a_request_of_an_ended_turn_did_is_told_to_nobody() {
    let p = place();
    let desk = Arc::new(Desk::new(System::Mac, Arc::new(FakeDriver::default()), p.app.clone()));
    p.ask(1, "setup", json!({}));
    let mut open = p.app.take();
    p.app.turn_ends(p.app.turns()[0].1);
    work(&desk, &p.app, &mut open);
    assert!(open.is_empty() && p.answer(1).is_none() && lock(&p.app.open).is_empty());
    assert!(fs::read_dir(p.dir.join("desk/requests")).unwrap().next().is_none());
}

#[test]
fn the_time_of_a_request_runs_from_when_it_was_filed() {
    let p = place();
    p.app.turns.lock().unwrap().get_mut("ab12").unwrap().since -= 100.0;
    for (n, ago, left) in [(1, 50.0, 550), (2, -50.0, 600)] {
        p.file(&format!("{}.json", rid(n)), json!({"tool": "setup", "args": {}, "at": seconds() - ago}));
        let until = p.app.take()[0].job.until;
        let left = Duration::from_secs(left);
        assert!(until <= p.app.now() + left && until + Duration::from_secs(5) > p.app.now() + left, "{ago}: {until:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_folder_that_is_swapped_for_a_link_changes_nothing_elsewhere() {
    let p = place();
    let victim = p.app.state.join("victim");
    fs::create_dir_all(&victim).unwrap();
    for n in ["a", "c"] {
        fs::write(victim.join(n), "mine").unwrap();
    }
    let requests = p.dir.join("desk/requests");
    fs::write(requests.join("a"), "theirs").unwrap();
    let f = p.app.folder(&"ab12".into()).unwrap().sub("requests").unwrap();
    fs::rename(&requests, p.dir.join("desk/old")).unwrap();
    std::os::unix::fs::symlink(&victim, &requests).unwrap();
    assert_eq!(f.read("a", 100).unwrap(), b"theirs");
    f.rename("a", "b").unwrap();
    f.remove("c");
    f.write("new", b"x").unwrap();
    assert_eq!(fs::read_dir(&victim).unwrap().count(), 2);
    assert_eq!(fs::read_to_string(victim.join("a")).unwrap() + &fs::read_to_string(victim.join("c")).unwrap(), "minemine");
    let mut there: Vec<_> = fs::read_dir(p.dir.join("desk/old")).unwrap().flatten().map(|e| e.file_name()).collect();
    there.sort();
    assert_eq!(there, ["b", "new"]);
    assert!(p.app.folder(&"ab12".into()).unwrap().sub("requests").is_none(), "and a link is not opened");
}

#[test]
fn a_chat_is_served_in_order_and_a_panic_ends_only_its_request() {
    let p = place();
    let notes = AppId { name: "Notes".into(), id: "com.apple.Notes".into(), pid: 100, started: 7 };
    let d = Arc::new(FakeDriver::default().with_app(notes.clone()));
    d.set_seen(&notes, Seen { jpeg: vec![1], scale: 1.0, controls: vec![], covered: false, left_out: false, no_page: false, no_picture: None });
    let desk = Arc::new(Desk::new(System::Mac, d.clone(), p.app.clone()));
    p.ask(1, "see", json!({"app": "Notes"}));
    p.ask(2, "setup", json!({}));
    let mut open = p.app.take();
    open.sort_by(|a, b| a.id.cmp(&b.id));
    work(&desk, &p.app, &mut open);
    assert!(open.len() == 2 && p.answer(2).is_none(), "the second waits for the first");
    let q = desk.status()[0]["question"]["id"].as_str().unwrap().to_string();
    desk.answer(&q, "allow_app").unwrap();
    d.on("see", |_| panic!("the driver broke (this panic is part of the test)"));
    work(&desk, &p.app, &mut open);
    assert!(p.refused(1).contains("went wrong"));
    work(&desk, &p.app, &mut open);
    assert!(open.is_empty() && p.answer(2).unwrap()["ok"] == true);
    p.ask(3, "see", json!({"app": "Notes"}));
    let mut open = p.app.take();
    work(&desk, &p.app, &mut open);
    assert_eq!(open.len(), 1, "asks again: a yes does not outlive a panic");
}

#[test]
fn a_window_is_chosen_only_for_an_app_the_user_confirmed() {
    let p = place();
    let d = Arc::new(FakeDriver::default().with_app(AppId { name: "Notes".into(), id: "com.apple.Notes".into(), pid: 100, started: 7 }));
    let desk = Arc::new(Desk::new(System::Wayland, d.clone(), p.app.clone()));
    let choose = |app: &str| choose_with(&desk, &p.app, "ab12", app, 1.0);
    assert_eq!(choose("Notes"), Ok(vec![7]));
    assert_eq!(d.shared(), [("ab12".to_string(), "com.apple.Notes".to_string())]);
    // only the chat's file names it
    p.meta(json!({"id": "ab12", "cwd": "", "computer": {"on": true, "apps": ["Notes", "Mail"]}}));
    for (app, chat) in [("Mail", "ab12"), ("Notes", "cd34")] {
        assert!(choose_with(&desk, &p.app, chat, app, 1.0).unwrap_err().contains("Turn computer use on"), "{app}");
    }
    // Stop, also one that comes while the picker is open
    stop_with(&desk, &p.app, Some("ab12")).unwrap();
    assert!(d.shared().is_empty() && choose("Notes").is_err());
    p.app.allow("ab12", true, &[("Notes".into(), "com.apple.Notes".into())], p.app.offs.load(Ordering::Relaxed), None).unwrap();
    let (late, app) = (desk.clone(), p.app.clone());
    d.on("choose", move |_| _ = stop_with(&late, &app, None));
    assert!(choose("Notes").is_err() && d.shared().is_empty());
    // any change of the list ends it too
    p.app.allow("ab12", true, &[("Notes".into(), "".into())], p.app.offs.load(Ordering::Relaxed), None).unwrap();
    assert_eq!(choose("Notes"), Ok(vec![7]), "an app that was not there when it was confirmed");
    desk.reset(Some(&"ab12".into()));
    assert!(d.shared().is_empty());
}

#[test]
fn a_stop_needs_no_folder() {
    let notes = AppId { name: "Notes".into(), id: "com.apple.Notes".into(), pid: 100, started: 7 };
    for chat in [Some("ab12"), None] {
        let p = place();
        let d = Arc::new(FakeDriver::default().with_app(notes.clone()));
        d.set_seen(&notes, Seen { jpeg: vec![1], scale: 1.0, controls: vec![], covered: false, left_out: false, no_page: false, no_picture: None });
        let desk = Arc::new(Desk::new(System::Mac, d, p.app.clone()));
        p.ask(1, "see", json!({"app": "Notes"}));
        let mut open = p.app.take();
        work(&desk, &p.app, &mut open);
        let q = desk.status()[0]["question"]["id"].as_str().unwrap().to_string();
        desk.answer(&q, "allow_app").unwrap();
        work(&desk, &p.app, &mut open);
        assert_eq!(desk.status().len(), 1, "it has the app");
        // the agent moves its folder away
        fs::rename(&p.dir, p.dir.with_file_name("away")).unwrap();
        assert_eq!(stop_with(&desk, &p.app, chat), Ok(1), "{chat:?}");
        assert!(desk.status().is_empty() && !p.app.confirmed().values().any(is_on));
        assert_eq!(crate::computer::stop_in(&p.app.root, Some("ab12")), Ok(0), "a missing folder is no error");
        fs::rename(p.dir.with_file_name("away"), &p.dir).unwrap();
        p.ask(2, "see", json!({"app": "Notes"}));
        work(&desk, &p.app, &mut p.app.take());
        assert!(p.refused(2).contains("pressed Stop"), "{}", p.refused(2));
        assert_eq!(stop_with(&desk, &p.app, chat), Ok(0), "nothing was on any more");
    }
}

#[test]
fn a_saved_list_keeps_the_app_of_a_name_that_was_confirmed_before() {
    let app = |id: &str| AppId { name: "Tool".into(), id: id.into(), pid: 0, started: 0 };
    let p = place();
    let d = FakeDriver::default().with_app(app("com.example.installed")).with_app(app("com.example.first"));
    let desk = Desk::new(System::Mac, Arc::new(d), p.app.clone());
    let names = ["Tool".to_string(), "Nowhere".to_string()];
    let ids = |had: &[(String, String)]| with_ids(&desk, had, &names).into_iter().map(|a| a.1).collect::<Vec<_>>();
    assert_eq!(ids(&[("tool".into(), "com.example.first".into())]), ["com.example.first", ""]);
    assert_eq!(ids(&[]), ["com.example.installed", ""]);
}
