use std::cell::{Cell, RefCell};

use super::*;
use crate::desk::driver::fake::FakeDriver;
use crate::desk::driver::{AppId, Control, Seen};
use crate::desk::rules::{Auto, Lists, Project, Tied};

#[cfg(unix)]
mod built;

const ID: &str = "00000000000a";
const OTHER: &str = "00000000000b";

/// A world in which the job `record` may begin.
struct World_ {
    repo: PathBuf,
    alive: Cell<bool>,
    own: RefCell<Option<Own>>,
    state: Cell<&'static str>,
    trusted: Cell<bool>,
    locked: Cell<bool>,
    about: RefCell<Option<About>>,
    /// What the saved automation of an app task is now.
    task: RefCell<Option<Tied>>,
    sys: System,
}

impl Default for World_ {
    fn default() -> Self {
        let about = RefCell::new(Some(About { look: true, act: true, mouse: true, missing: vec![] }));
        World_ { repo: "/r".into(), alive: true.into(), own: RefCell::new(Some(own("/r"))), state: "running".into(), trusted: true.into(), locked: false.into(), about,
                 task: RefCell::new(Some(tied())), sys: System::Mac }
    }
}

/// What the user saved in the app for the automation "a", and what it is now.
fn tied() -> Tied {
    Tied { brief_sha: "s".into(), repo: "/r".into(), engine: "claude-code".into(), trigger_sha: "t".into() }
}

fn own(repo: &str) -> Own {
    Own { repo: repo.into(), sandbox: true, outside: false, stopped: false }
}

impl Facts for World_ {
    fn sys(&self) -> System {
        self.sys
    }
    fn alive(&self, pid: i32, started: u64) -> bool {
        self.alive.get() && (pid, started) == (4242, 77)
    }
    fn own(&self, _: &JobFile) -> Option<Own> {
        self.own.borrow().clone()
    }
    fn run_state(&self, _: &str) -> &'static str {
        self.state.get()
    }
    fn trusted(&self, repo: &Path) -> bool {
        self.trusted.get() && repo == self.repo
    }
    fn locked(&self) -> bool {
        self.locked.get()
    }
    fn about(&self) -> Option<About> {
        self.about.borrow().clone()
    }
    fn task(&self, _: &JobFile) -> Option<Tied> {
        self.task.borrow().clone()
    }
}

fn record(id: &str) -> Value {
    json!({ "id": id, "kind": "run", "space": "/r/.practorum/run-1", "repo": "/r", "worktree": "/r/wt", "automation": null, "outside": false,
            "sandbox": true, "brief_sha": "", "engine_pid": 4242, "engine_started": 77, "tester": null })
}

/// The record of an engine whose agent program keeps a tool call open.
fn can_wait(id: &str) -> Value {
    let mut v = record(id);
    v["can_wait"] = json!(true);
    v
}

fn notes() -> AppId {
    AppId { name: "Notes".into(), id: "com.apple.Notes".into(), pid: 100, started: 7 }
}

fn rules(repo: &Path) -> Rules {
    Rules { projects: [(repo.to_path_buf(), Project { apps: vec![("Notes".into(), "com.apple.Notes".into())], testers: true, ..Default::default() })].into(), ..Default::default() }
}

struct Place {
    app: Arc<App>,
    d: Arc<FakeDriver>,
    desk: Arc<Desk>,
    jobs: PathBuf,
    w: World_,
}

/// The app with Notes on the list of a trusted project, and no job yet.
fn place() -> Place {
    static N: AtomicU64 = AtomicU64::new(0);
    let base = std::env::temp_dir().join(format!("practorum-jobs-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&base);
    let jobs = base.join("state/desk-jobs");
    fs::create_dir_all(&jobs).unwrap();
    fs::create_dir_all(base.join("chats")).unwrap();
    fs::create_dir_all(base.join("repo")).unwrap();
    let repo = base.join("repo").canonicalize().unwrap();
    crate::permissions::set_trust_in(&base.join("state"), repo.to_str().unwrap(), Some(true)).unwrap();
    fs::write(base.join("state/desk-jobs-on"), "").unwrap();
    let app = Arc::new(App::new(System::Mac, base.join("chats"), base.join("state")));
    app.rules.with(|l| l.rules = rules(&repo));
    let d = Arc::new(FakeDriver::default().with_app(notes()).with_app(AppId { name: "Mail".into(), id: "com.apple.mail".into(), pid: 101, started: 7 }));
    let bold = Control { id: "1-1".into(), role: "AXButton".into(), name: "Bold".into(), secure: false, can_press: true, frame: [0.0, 0.0, 9.0, 9.0] };
    d.set_seen(&notes(), Seen { jpeg: vec![1, 2, 3], scale: 1.0, controls: vec![bold], covered: false, left_out: false, no_page: false, no_picture: None });
    let desk = Arc::new(Desk::new(System::Mac, d.clone(), app.clone()));
    Place { app, d, desk, jobs, w: World_ { own: RefCell::new(Some(own(repo.to_str().unwrap()))), repo, ..Default::default() } }
}

impl Place {
    fn file(&self, id: &str, v: &Value) {
        fs::write(self.jobs.join(format!("{id}.json")), v.to_string()).unwrap();
    }
    fn job(&self, id: &str) {
        self.file(id, &record(id));
        fs::create_dir_all(self.jobs.join(id).join("desk/requests")).unwrap();
        fs::create_dir_all(self.jobs.join(id).join("desk/responses")).unwrap();
    }
    /// One round of the app, in which each open job is judged again.
    fn round(&self) {
        lock(&self.app.jobs).values_mut().for_each(|o| o.next = Duration::ZERO);
        self.app.jobs_round(&self.w).into_iter().for_each(|n| self.desk.turn_ended(n));
    }
    fn says(&self, id: &str) -> Value {
        read_plain(&self.jobs.join(format!("{id}.app.json")), 1 << 20).unwrap_or_default()
    }
    fn ask(&self, id: &str, n: u32, tool: &str, args: Value) {
        let r = json!({ "tool": tool, "args": args, "at": seconds() });
        fs::write(self.jobs.join(id).join(format!("desk/requests/d-{n:012x}.json")), r.to_string()).unwrap();
    }
    /// The app takes the requests and runs them as far as they go.
    fn work(&self) -> Vec<Request> {
        let mut open = self.app.take();
        work(&self.desk, &self.app, &mut open);
        open
    }
    fn answer(&self, id: &str, n: u32) -> Option<Value> {
        read_plain(&self.jobs.join(id).join(format!("desk/responses/d-{n:012x}.json")), 4 << 20)
    }
    fn done(&self, id: &str, n: u32, tool: &str, args: Value) -> Value {
        self.ask(id, n, tool, args);
        assert!(self.work().is_empty(), "it waits for nobody");
        self.answer(id, n).unwrap_or_else(|| panic!("no answer to {n}"))
    }
    fn log(&self, id: &str) -> Vec<(String, String)> {
        self.lines(id).iter().map(|v| (v["kind"].as_str().unwrap().into(), v["text"].as_str().unwrap_or_default().into())).collect()
    }
    /// The lines of its log, without their time.
    fn lines(&self, id: &str) -> Vec<Value> {
        let all = fs::read_to_string(self.jobs.join(format!("{id}.log.jsonl"))).unwrap_or_default();
        let line = |l: &str| { let mut v: Value = serde_json::from_str(l).unwrap(); assert!(v.as_object_mut().unwrap().remove("at").unwrap().is_f64()); v };
        all.lines().map(line).collect()
    }
}

fn text(v: &Value) -> &str {
    v["text"].as_str().unwrap()
}

#[test]
fn each_thing_that_must_be_so_refuses_with_its_own_words() {
    let file = |f: fn(&mut Value)| { let mut v = record(ID); f(&mut v); serde_json::from_value::<JobFile>(v).unwrap() };
    let auto = Auto { apps: vec![("Notes".into(), "com.apple.Notes".into())], nobody: None, tied: Some(tied()) };
    let judge = |j: &JobFile, w: &World_| check(j, &Rules { automations: [("a".to_string(), auto.clone())].into(), ..rules(Path::new("/r")) }, w);
    for kind in ["run", "task"] {
        let mut j = file(|_| {});
        (j.kind, j.automation) = (kind.into(), Some("a".into()));
        assert_eq!(judge(&j, &World_::default()), Ok("/r".into()), "{kind}");
    }
    // a QA pass gets the app that was built, so only where one can be started; it needs no list, and the testers' switch counts for it too
    let qa = file(|v| v["kind"] = json!("qa"));
    assert_eq!(judge(&qa, &World_::default()), Ok("/r".into()));
    for (sys, why) in [(System::Windows, "A QA pass does not start"), (System::X11, "On Linux"), (System::Wayland, "On Linux")] {
        let e = judge(&qa, &World_ { sys, ..Default::default() }).unwrap_err();
        assert!(e.starts_with(why), "{sys:?}: {e}");
    }
    assert!(check(&qa, &Rules::default(), &World_::default()).unwrap_err().contains("in this project"));
    let mut texts = vec![];
    let records: [(&str, fn(&mut Value)); 4] = [
        ("kind", |v| v["kind"] = json!("chat")), ("sandbox", |v| v["sandbox"] = json!(false)), ("outside", |v| v["outside"] = json!(true)),
        ("over", |v| v["engine_started"] = json!(78)),
    ];
    for (why, f) in records {
        let e = judge(&file(f), &World_::default()).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
        texts.push(e);
    }
    let worlds: [(&str, fn(&World_)); 14] = [
        ("over", |w| w.alive.set(false)), ("did not start this run", |w| *w.own.borrow_mut() = None), ("pressed Stop", |w| w.own.borrow_mut().as_mut().unwrap().stopped = true),
        // the record says yes to both; what the app noted itself counts
        ("sandbox", |w| w.own.borrow_mut().as_mut().unwrap().sandbox = false), ("outside", |w| w.own.borrow_mut().as_mut().unwrap().outside = true), ("not trusted", |w| w.trusted.set(false)), ("locked", |w| w.locked.set(true)),
        ("paused", |w| w.state.set("paused")), ("approval", |w| w.state.set("awaiting")), ("was over", |w| w.state.set("done")), ("was over", |w| w.state.set("stopped")),
        ("cannot use", |w| *w.about.borrow_mut() = None),
        ("Allow it. Then restart.", |w| *w.about.borrow_mut() = Some(About { look: false, act: false, mouse: false, missing: vec!["Allow it.".into(), "Then restart.".into()] })),
        ("does not work", |w| *w.about.borrow_mut() = Some(About { look: false, act: false, mouse: false, missing: vec![] })),
    ];
    for (why, f) in worlds {
        let w = World_::default();
        f(&w);
        let e = judge(&file(|_| {}), &w).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
        texts.push(e);
    }
    texts.sort();
    texts.dedup();
    assert_eq!(texts.len(), 14, "each its own, but for those that mean the same: {texts:#?}");
    // the repo is the one the app noted
    let w = World_ { repo: "/r".into(), ..Default::default() };
    assert_eq!(judge(&file(|v| v["repo"] = json!("/mine")), &w), Ok("/r".into()));
    // one part of a run waits for a yes to its merge while the engine works on; looking works where acting does not
    let w = World_::default();
    w.state.set("merge_waiting");
    *w.about.borrow_mut() = Some(About { look: true, act: false, mouse: false, missing: vec!["x".into()] });
    assert!(judge(&file(|_| {}), &World_ { sys: System::X11, ..w }).is_ok());
    // on macOS the look itself would say it, and the user test would fail for a permission the user did not give
    let w = World_::default();
    *w.about.borrow_mut() = Some(About { look: true, act: true, mouse: true, missing: vec!["Allow it.".into()] });
    assert_eq!((judge(&file(|_| {}), &w), judge(&qa, &w)), (Err("Allow it.".into()), Err("Allow it.".into())));
    let task = JobFile { automation: Some("a".into()), ..file(|v| v["kind"] = json!("task")) };
    assert!(judge(&task, &w).is_ok(), "an app task starts, as before");
    // without a word in the rules nobody may do anything: this is what the app starts with
    assert!(check(&file(|_| {}), &Rules::default(), &World_::default()).unwrap_err().contains("in this project"));
}

#[test]
fn a_job_opens_only_with_the_mark() {
    let p = place();
    p.job(ID);
    p.round();
    assert_eq!(p.says(ID)["ok"], true, "{}", p.says(ID));
    let q = place();
    fs::remove_file(q.app.state.join("desk-jobs-on")).unwrap();
    q.job(ID);
    q.round();
    assert_eq!((q.says(ID)["ok"].clone(), q.says(ID)["why"].clone()), (json!(false), json!("Only chats may use apps on this computer.")));
    assert!(q.app.turns().is_empty());
}

#[test]
fn a_wait_job_gets_the_longer_tool_limit_only_when_its_agent_program_keeps_the_call_open() {
    let p = place();   // the default rule is Skip: a tool call is never held open
    p.job(ID);
    p.round();
    assert_eq!((p.says(ID)["ok"].clone(), p.says(ID)["wait"].clone()), (json!(true), json!(false)), "{}", p.says(ID));
    let q = place();
    q.waits();
    q.file(ID, &can_wait(ID));
    q.round();
    assert_eq!((q.says(ID)["ok"].clone(), q.says(ID)["wait"].clone()), (json!(true), json!(true)), "{}", q.says(ID));
    // the second agent program does not keep a call open: Wait acts as Skip for it, also when the record does not say
    let r = place();
    r.waits();
    r.job(ID);
    r.round();
    assert_eq!(r.says(ID)["wait"], false);
    assert!(text(&r.done(ID, 1, "see", json!({"app": "Notes"}))).contains("window"));
    let a = r.done(ID, 2, "press", json!({"id": "1-2"}));
    assert!(text(&a).starts_with("Skipped (s1)") && text(&a).contains("Nobody is there"), "{a}");
    assert!(r.desk.status().iter().all(|s| s["question"].is_null()));
}

impl Place {
    /// The user chose Wait, and Notes has a Send button.
    fn waits(&self) {
        self.app.rules.with(|l| l.rules.nobody = Nobody::Wait);
        let send = Control { id: "1-2".into(), role: "AXButton".into(), name: "Send".into(), secure: false, can_press: true, frame: [0.0, 0.0, 9.0, 9.0] };
        self.d.set_seen(&notes(), Seen { jpeg: vec![1, 2, 3], scale: 1.0, controls: vec![send], covered: false, left_out: false, no_page: false, no_picture: None });
    }
    /// A job whose agent program waits, with a question open about pressing Send: request 2 waits for the user. It is given back.
    fn asking(&self) -> Vec<Request> {
        self.asking_as(&can_wait(ID))
    }
    fn asking_as(&self, record: &Value) -> Vec<Request> {
        self.waits();
        self.file(ID, record);
        fs::create_dir_all(self.jobs.join(ID).join("desk/requests")).unwrap();
        fs::create_dir_all(self.jobs.join(ID).join("desk/responses")).unwrap();
        self.round();
        assert_eq!(self.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
        self.ask(ID, 2, "press", json!({"id": "1-2"}));
        let open = self.work();
        assert_eq!(open.len(), 1, "it waits for the user");
        assert!(self.says(ID)["waiting_since"].is_f64(), "{}", self.says(ID));
        open
    }
    /// A round of the requests that wait.
    fn again(&self, open: &mut Vec<Request>) {
        work(&self.desk, &self.app, open);
        assert!(open.is_empty(), "answered");
    }
    /// This app quits and starts again, on the same files.
    fn restart(self) -> Place {
        let state = self.jobs.parent().unwrap().to_path_buf();
        let app = Arc::new(App::new(System::Mac, state.parent().unwrap().join("chats"), state));
        app.rules.with(|l| l.rules = self.app.rules.rules());
        let desk = Arc::new(Desk::new(System::Mac, self.d.clone(), app.clone()));
        Place { app, desk, ..self }
    }
}

#[test]
fn a_question_open_when_practorum_quits_is_skipped_at_the_next_start_and_the_clock_runs_again() {
    let p = place();
    let _gone = p.asking();
    let qid = p.desk.status().iter().find_map(|s| s["question"]["id"].as_str().map(String::from)).unwrap();
    assert!(p.answer(ID, 2).is_none());
    let p = p.restart();
    p.round();
    let a = p.answer(ID, 2).expect("the call that waited gets an answer");
    assert!(a["ok"] == false && text(&a).starts_with("Skipped (s1): Press “Send” in “Notes”. Practorum was closed"), "{a}");
    assert!(p.says(ID)["waiting_since"].is_null() && p.says(ID)["ok"] == true, "{}", p.says(ID));
    assert!(p.log(ID).iter().any(|l| l.0 == "skipped"), "{:?}", p.log(ID));
    let kept = crate::desk::asked::all(p.jobs.parent().unwrap());
    assert!(kept.iter().any(|k| k["why"] == "Practorum was closed"), "{kept:?}");
    // a late answer to the old card counts for nothing
    assert!(p.desk.answer(&qid, "do_it_once").is_err());
    // the next skip of the job goes on counting
    assert!(text(&p.done(ID, 3, "see", json!({"app": "Notes"}))).contains("window"));
    p.app.rules.with(|l| l.rules.nobody = Nobody::Skip);
    assert!(text(&p.done(ID, 4, "press", json!({"id": "1-2"}))).starts_with("Skipped (s2)"));
}

#[test]
fn while_a_question_waits_the_other_calls_of_the_job_are_refused_at_once() {
    let p = place();
    let mut open = p.asking();
    p.ask(ID, 3, "see", json!({"app": "Notes"}));
    p.ask(ID, 4, "set_text", json!({"id": "1-3", "text": "x"}));
    open.extend(p.app.take());
    work(&p.desk, &p.app, &mut open);
    assert_eq!(open.len(), 1, "only the question waits");
    for n in [3, 4] {
        let a = p.answer(ID, n).unwrap_or_else(|| panic!("no answer to {n}"));
        assert!(a["ok"] == false && text(&a).contains("is waiting for the user"), "{a}");
    }
    assert!(p.answer(ID, 2).is_none());
}

#[test]
fn skip_widened_to_wait_during_a_job_stays_skip_for_it() {
    let p = place();   // Skip when the job opens: its calls get the short limit
    p.file(ID, &can_wait(ID));
    fs::create_dir_all(p.jobs.join(ID).join("desk/requests")).unwrap();
    fs::create_dir_all(p.jobs.join(ID).join("desk/responses")).unwrap();
    p.round();
    assert_eq!(p.says(ID)["wait"], false);
    p.waits();
    p.round();
    assert!(text(&p.done(ID, 1, "see", json!({"app": "Notes"}))).contains("window"));
    let a = p.done(ID, 2, "press", json!({"id": "1-2"}));
    assert!(text(&a).starts_with("Skipped (s1)") && text(&a).contains("Nobody is there"), "{a}");
    assert!(p.says(ID)["waiting_since"].is_null(), "{}", p.says(ID));
}

#[test]
fn skip_widened_to_wait_during_a_job_stays_skip_for_it_after_a_restart_of_practorum() {
    let p = place();   // Skip when the job opens: its calls get the short limit, read once by the engine
    p.file(ID, &can_wait(ID));
    fs::create_dir_all(p.jobs.join(ID).join("desk/requests")).unwrap();
    fs::create_dir_all(p.jobs.join(ID).join("desk/responses")).unwrap();
    p.round();
    assert_eq!(p.says(ID)["wait"], false);
    p.waits();
    let p = p.restart();
    p.round();
    assert_eq!(p.says(ID)["wait"], false, "{}", p.says(ID));
    assert!(text(&p.done(ID, 1, "see", json!({"app": "Notes"}))).contains("window"));
    let a = p.done(ID, 2, "press", json!({"id": "1-2"}));
    assert!(text(&a).starts_with("Skipped (s1)"), "{a}");
    assert!(p.says(ID)["waiting_since"].is_null(), "{}", p.says(ID));
    // a job that opened with Wait keeps it across a restart
    let q = place();
    q.waits();
    q.file(ID, &can_wait(ID));
    q.round();
    let q = q.restart();
    q.round();
    assert_eq!(q.says(ID)["wait"], true, "{}", q.says(ID));
}

#[test]
fn a_question_is_over_when_the_agent_process_of_the_job_changes() {
    let p = place();
    let me = std::process::id() as i32;
    // Windows: the app reads no start of a process in WSL (`job_asker`), so any number stands for it there
    let at = if cfg!(windows) { 1 } else { super::started(me).unwrap() };
    let mut v = can_wait(ID);
    v["tester"] = json!([me, at]);
    p.file(ID, &v);
    let mut open = p.asking_as(&v);
    // the engine started another agent: nobody waits on the question any more
    v["tester"] = json!([me, at + 1]);
    p.file(ID, &v);
    p.round();
    p.again(&mut open);
    let a = p.answer(ID, 2).unwrap();
    assert!(text(&a).starts_with("Skipped (s1)") && text(&a).contains("ended first"), "{a}");
    assert!(p.says(ID)["waiting_since"].is_null(), "{}", p.says(ID));
}

#[test]
fn when_practorum_quits_a_question_that_waits_is_a_skip_at_once() {
    let p = place();
    let _open = p.asking();
    // the engine counts the wait only while this app lives
    #[cfg(not(windows))]
    assert_eq!(p.says(ID)["app"], json!([std::process::id(), super::started(std::process::id() as i32).unwrap()]), "{}", p.says(ID));
    p.app.jobs_quit();
    let a = p.answer(ID, 2).expect("the call that waited gets an answer");
    assert!(a["ok"] == false && text(&a).starts_with("Skipped (s1): Press “Send” in “Notes”. Practorum was closed"), "{a}");
    assert!(p.says(ID)["waiting_since"].is_null() && p.says(ID)["asked"].is_null(), "{}", p.says(ID));
    // the next start finds nothing more to skip
    let p = p.restart();
    p.round();
    assert_eq!(p.log(ID).iter().filter(|l| l.0 == "skipped").count(), 1, "{:?}", p.log(ID));
}

#[test]
#[cfg(not(windows))]
fn the_engine_can_see_all_the_time_that_this_app_lives() {
    let p = place();
    let app = json!([std::process::id(), super::started(std::process::id() as i32).unwrap()]);
    let mut open = p.asking();
    assert_eq!(p.says(ID)["app"], app, "while a question waits");
    let qid = p.desk.status().iter().find_map(|s| s["question"]["id"].as_str().map(String::from)).unwrap();
    p.desk.answer(&qid, "dont").unwrap();
    p.again(&mut open);
    assert!(p.says(ID)["waiting_since"].is_null() && p.says(ID)["app"] == app, "and after it: {}", p.says(ID));
}

#[test]
fn when_practorum_quits_every_open_job_gets_a_no_with_the_reason() {
    let p = place();
    p.waits();
    p.file(ID, &can_wait(ID));
    p.job(OTHER);
    let refused = "00000000000c";
    let mut v = record(refused);
    v["kind"] = json!("chat");
    p.file(refused, &v);
    p.round();
    let was = p.says(refused);
    assert!(p.says(ID)["ok"] == true && p.says(ID)["wait"] == true && p.says(OTHER)["ok"] == true && was["ok"] == false);
    p.app.jobs_quit();
    for id in [ID, OTHER] {
        assert_eq!((&p.says(id)["ok"], &p.says(id)["why"]), (&json!(false), &json!("Practorum was closed.")), "{id}");
    }
    assert_eq!(p.says(refused), was, "it has a reason of its own");
    // open again, the app gives the tools again, and what the engine knows of Wait stays true
    let p = p.restart();
    p.round();
    assert!(p.says(ID)["ok"] == true && p.says(ID)["why"] == "" && p.says(ID)["wait"] == true, "{}", p.says(ID));
}

impl Place {
    /// A question waits for request 2, and request 3 came in the same moment and was refused.
    fn asking_with_another(&self) -> Vec<Request> {
        self.waits();
        self.file(ID, &can_wait(ID));
        fs::create_dir_all(self.jobs.join(ID).join("desk/requests")).unwrap();
        fs::create_dir_all(self.jobs.join(ID).join("desk/responses")).unwrap();
        self.round();
        assert_eq!(self.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
        self.ask(ID, 2, "press", json!({"id": "1-2"}));
        let mut open = self.app.take();
        work(&self.desk, &self.app, &mut open);
        self.ask(ID, 3, "set_text", json!({"id": "1-3", "text": "x"}));
        // as if it was taken before the question opened
        let asked = self.says(ID)["asked"].clone();
        let mut v = self.says(ID);
        v["asked"]["rids"] = json!([asked["rids"][0], "d-000000000003"]);
        fs::write(self.jobs.join(format!("{ID}.app.json")), v.to_string()).unwrap();
        open.extend(self.app.take());
        work(&self.desk, &self.app, &mut open);
        assert!(text(&self.answer(ID, 3).unwrap()).contains("is waiting for the user"));
        open
    }
}

#[test]
fn a_quit_or_the_next_start_answers_only_the_call_that_waits() {
    let p = place();
    let _open = p.asking_with_another();
    p.app.jobs_quit();
    assert!(text(&p.answer(ID, 2).unwrap()).starts_with("Skipped (s1)"));
    assert!(text(&p.answer(ID, 3).unwrap()).contains("is waiting for the user"), "the refusal stays");
    // the next start, after Practorum ended without quitting: an answer not read yet stays too
    let p = place();
    let _open = p.asking_with_another();
    let p = p.restart();
    p.round();
    assert!(text(&p.answer(ID, 2).unwrap()).starts_with("Skipped (s1)"));
    assert!(text(&p.answer(ID, 3).unwrap()).contains("is waiting for the user"), "the refusal stays");
}

#[test]
fn stop_and_pause_close_a_question_and_the_clock_runs_again() {
    // Stop
    let p = place();
    let mut open = p.asking();
    p.app.jobs_stop();
    p.round();
    p.again(&mut open);
    assert!(p.answer(ID, 2).unwrap()["stop"] == true);
    assert!(p.says(ID)["waiting_since"].is_null(), "{}", p.says(ID));
    p.desk.tidy();
    assert!(p.desk.status().iter().all(|s| s["question"].is_null()));
    // the run is paused
    let p = place();
    let mut open = p.asking();
    p.w.state.set("paused");
    p.round();
    p.again(&mut open);
    assert_eq!(text(&p.answer(ID, 2).unwrap()), "The run was paused.");
    assert!(p.says(ID)["waiting_since"].is_null(), "{}", p.says(ID));
    // an answer closes it as well
    let p = place();
    let mut open = p.asking();
    let qid = p.desk.status().iter().find_map(|s| s["question"]["id"].as_str().map(String::from)).unwrap();
    p.desk.answer(&qid, "dont").unwrap();
    p.again(&mut open);
    assert!(text(&p.answer(ID, 2).unwrap()).contains("The user said no"));
    assert!(p.says(ID)["waiting_since"].is_null() && p.says(ID)["asked"].is_null(), "{}", p.says(ID));
}

#[test]
fn each_mode_says_which_apps_a_job_gets() {
    let app = |n: &str| (n.to_string(), format!("com.example.{n}"));
    let mut r = rules(Path::new("/r"));
    r.all = vec![app("all")];
    let file = |kind: &str, name: Value| { let mut v = can_wait(ID); (v["kind"], v["automation"]) = (json!(kind), name); serde_json::from_value::<JobFile>(v).unwrap() };
    let got = |r: &Rules, j: &JobFile| apps_of(System::Mac, r, j, Path::new("/r")).map(|a| a.into_iter().map(|a| a.0).collect::<Vec<_>>().join(","));
    r.automations = [("a".to_string(), Auto { apps: vec![app("its own")], nobody: None, tied: None })].into();
    for (lists, run, task) in [(Lists::Own, "Notes", "its own"), (Lists::Project, "Notes", "Notes"), (Lists::All, "all", "all")] {
        r.lists = lists;
        assert_eq!(got(&r, &file("run", json!("a"))).unwrap(), run, "{lists:?}");
        let off = Rules { projects: [("/r".into(), Project { testers: false, ..r.project(Path::new("/r")) })].into(), ..r.clone() };
        assert!(got(&off, &file("run", json!("a"))).unwrap_err().contains("Testers may not"), "{lists:?}");
        assert_eq!(got(&r, &file("qa", json!("a"))).unwrap(), "", "{lists:?}: no app of the user");
        assert_eq!(got(&r, &file("task", json!("a"))).unwrap(), task, "{lists:?}");
        for none in [json!("b"), Value::Null] {
            assert!(got(&r, &file("task", none)).unwrap_err().contains("No app is on the list"), "{lists:?}");
        }
    }
    r.nobody = Nobody::Wait;
    r.automations.get_mut("a").unwrap().nobody = Some(Nobody::Allow(vec![]));
    for (kind, name, want) in [("run", json!("a"), Nobody::Wait), ("task", json!("a"), Nobody::Allow(vec![])), ("task", json!("b"), Nobody::Wait), ("qa", json!("a"), Nobody::Skip)] {
        assert_eq!(nobody_of(&r, &file(kind, name)), want, "{kind}");
    }
    // an agent program that does not keep a call open: Wait acts as Skip, other choices stay
    let no_wait = |kind: &str, name: Value| JobFile { can_wait: false, ..file(kind, name) };
    assert_eq!(nobody_of(&r, &no_wait("run", json!("a"))), Nobody::Skip);
    assert_eq!(nobody_of(&r, &no_wait("task", json!("a"))), Nobody::Allow(vec![]));
    let damaged = Rules { closed: Some(1), ..Default::default() };
    assert!(got(&damaged, &file("run", Value::Null)).is_err() && got(&damaged, &file("task", json!("a"))).is_err());
}

#[cfg(unix)]
#[test]
fn a_worktree_uses_the_rules_of_its_repo() {
    let p = place();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.test", "-c", "commit.gpgsign=false"]).args(args)
        .current_dir(&p.w.repo).output().unwrap().status.success(), "{args:?}");
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "a"]);
    git(&["worktree", "add", "-q", "../tree"]);
    let tree = p.w.repo.with_file_name("tree");
    let w = World_ { repo: tree.clone(), own: RefCell::new(Some(own(tree.to_str().unwrap()))), ..Default::default() };
    crate::permissions::set_trust_in(&p.app.state, tree.to_str().unwrap(), Some(true)).unwrap();
    p.job(ID);
    p.app.jobs_round(&w);
    assert_eq!(p.says(ID)["ok"], true, "{}", p.says(ID));
    assert!(p.app.known(&Owner::Job(ID.into())).on);
    assert_eq!(p.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
}

#[test]
fn what_the_user_takes_off_a_list_ends_at_once_in_a_job_that_runs() {
    let cases: [fn(&mut Rules); 3] = [|r| *r = Rules::default(), |r| r.projects.values_mut().for_each(|p| p.testers = false), |r| r.projects.values_mut().for_each(|p| p.apps.clear())];
    for f in cases {
        let p = place();
        p.job(ID);
        p.round();
        assert_eq!(p.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
        p.desk.lists_changed();
        assert_eq!(p.desk.status().len(), 1, "a change that is not for it takes nothing");
        p.app.rules.with(|l| f(&mut l.rules));
        p.desk.lists_changed();
        assert!(p.desk.status().is_empty() && p.desk.picture(&Owner::Job(ID.into())).is_none());
        assert_eq!(p.done(ID, 2, "press", json!({"id": "1-1"}))["ok"], false);
        assert!(p.d.acts().is_empty());
    }
}

#[test]
fn the_engine_gets_an_answer_and_what_the_record_asks_for_counts_for_nothing() {
    let p = place();
    let mut v = record(ID);
    (v["apps"], v["nobody"], v["trusted"]) = (json!(["Mail"]), json!("allow"), json!(true));
    p.file(ID, &v);
    v["id"] = json!(OTHER);
    v["kind"] = json!("chat");
    p.file(OTHER, &v);
    p.round();
    // the record does not say that nothing is hidden, nor is its worktree one that this app knows
    let mut says = p.says(ID);
    // so that a crash of this app is no fault of the agent
    let app = (!cfg!(windows)).then(|| json!([std::process::id(), super::started(std::process::id() as i32).unwrap()]));
    assert_eq!(says.as_object_mut().unwrap().remove("app"), app);
    assert_eq!(says, json!({ "ok": true, "why": "", "apps": ["Notes"], "wait": false, "start": false, "start_why": "The worktree of this job is not where Practorum made it." }));
    assert_eq!(p.says(OTHER)["ok"], false);
    assert_eq!(p.app.turns().iter().map(|t| t.0.clone()).collect::<Vec<_>>(), [Owner::Job(ID.into())]);
    let k = p.app.known(&Owner::Job(ID.into()));
    assert_eq!((k.on, k.apps, k.title.as_str()), (true, vec![("Notes".into(), "com.apple.Notes".into())], "run"));
    let none = p.app.known(&Owner::Job(OTHER.into()));
    assert!(!none.on && !none.trusted && none.apps.is_empty());
}

#[test]
fn a_record_that_is_no_plain_small_file_of_this_job_is_refused() {
    let p = place();
    p.file(ID, &json!({ "id": ID, "x": "y".repeat(70_000) }));
    p.file(OTHER, &record(ID));   // another job's words under this name
    fs::write(p.jobs.join("00000000000c.json"), "{").unwrap();
    #[cfg_attr(windows, allow(unused_mut))]   // the link below is for the other systems
    let mut ids = vec![ID, OTHER, "00000000000c"];
    #[cfg(unix)]
    {
        let out = p.jobs.with_file_name("out.json");
        fs::write(&out, record("00000000000d").to_string()).unwrap();
        std::os::unix::fs::symlink(&out, p.jobs.join("00000000000d.json")).unwrap();
        ids.push("00000000000d");
    }
    for odd in ["x.json", "0000000000AA.json", "00000000000a.app.json", "..json"] {
        fs::write(p.jobs.join(odd), record("x").to_string()).unwrap();
    }
    p.round();
    for id in ids {
        assert_eq!(p.says(id)["why"], UNREADABLE, "{id}");
    }
    assert!(p.app.turns().is_empty() && lock(&p.app.jobs).len() <= 4);
}

#[test]
fn the_agent_of_a_job_works_in_its_listed_app_and_the_log_tells_it() {
    let p = place();
    p.job(ID);
    p.round();
    let a = p.done(ID, 1, "see", json!({"app": "Notes"}));
    assert!(a["ok"] == true && a["image"].is_string(), "the list was the first yes: {a}");
    assert_eq!(p.done(ID, 2, "press", json!({"id": "1-1"}))["ok"], true);
    assert_eq!(p.d.acts().len(), 1);
    let a = p.done(ID, 3, "see", json!({"app": "Mail"}));
    assert!(text(&a).contains("not on this job's app list"), "{a}");
    assert!(text(&p.done(ID, 4, "eval", json!({}))).contains("no such tool"));
    // it goes into the run's record: nothing that a window shows, and no text of the agent
    assert_eq!(p.lines(ID), [json!({"kind": "look", "app": "Notes", "own": false, "private": true}), json!({"kind": "act", "app": "Notes", "own": false, "private": true, "act": "press", "result": "done"}),
                             json!({"kind": "refused"}), json!({"kind": "refused"})]);
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(p.jobs.join(format!("{ID}.log.jsonl"))).unwrap().permissions()) & 0o777, 0o600);
    assert_eq!(p.desk.status()[0]["job"], ID);
    assert!(p.desk.status()[0]["chat"].is_null());
    assert!(p.desk.picture(&Owner::Job(ID.into())).is_some() && p.desk.picture(&Owner::Chat(ID.into())).is_none(), "a chat with the same id is another");
    // no refusal in a job speaks of a chat
    p.job(OTHER);
    p.round();
    p.app.rules.with(|l| l.rules = Rules::default());
    for (n, tool) in [(2, "setup"), (3, "see")] {
        let a = p.done(OTHER, n, tool, if tool == "see" { json!({"app": "Notes"}) } else { json!({}) });
        assert!(text(&a).contains("is off") && !text(&a).contains("chat"), "{a}");
    }
}

#[test]
fn a_flood_of_refusals_does_not_fill_the_disk_nor_hide_an_act() {
    let p = place();
    p.job(ID);
    p.round();
    p.app.job_log(ID, "refused", &"x".repeat(LOG_MAX as usize));
    p.app.job_log(ID, "refused", "one more");
    p.app.job_log(ID, "act", "Pressed");
    let log = p.log(ID);
    assert_eq!((log.len(), log[1].1.as_str()), (2, "Pressed"));
}

#[test]
fn when_the_engine_closes_the_job_all_of_it_ends() {
    let p = place();
    p.job(ID);
    p.round();
    p.ask(ID, 1, "see", json!({"app": "Notes"}));
    assert!(p.work().is_empty() && p.answer(ID, 1).unwrap()["image"].is_string(), "nobody fetches this one");
    p.ask(ID, 2, "press", json!({"id": "1-1"}));
    let mut taken = p.app.take();
    p.ask(ID, 3, "setup", json!({}));
    for f in ["json", "log.jsonl"] {
        fs::remove_file(p.jobs.join(format!("{ID}.{f}"))).unwrap();
    }
    p.round();
    assert!(p.app.turns().is_empty() && p.desk.status().is_empty() && p.desk.picture(&Owner::Job(ID.into())).is_none());
    assert!(p.answer(ID, 1).is_none(), "no picture stays");
    work(&p.desk, &p.app, &mut taken);
    assert!(p.work().is_empty() && p.d.acts().is_empty());
    for n in [2, 3] {
        assert_eq!(p.answer(ID, n).unwrap(), json!({"ok": false, "text": "This job is over."}), "{n}");
    }
    assert!(!p.jobs.join(format!("{ID}.log.jsonl")).exists(), "the engine removed it, and it does not come back");
    // once the engine removed the folder it is forgotten, and only then
    assert_eq!(lock(&p.app.jobs).len(), 1);
    fs::remove_dir_all(p.jobs.join(ID)).unwrap();
    p.round();
    assert!(lock(&p.app.jobs).is_empty());
}

#[test]
fn an_open_job_is_judged_again_each_second() {
    let cases: [(&str, fn(&Place)); 7] = [
        ("over", |p| p.w.alive.set(false)), ("paused", |p| p.w.state.set("paused")), ("not trusted", |p| p.w.trusted.set(false)),
        ("in this project", |p| p.app.rules.with(|l| l.rules = Rules::default())),
        ("Only chats", |p| fs::remove_file(p.app.state.join("desk-jobs-on")).unwrap()),
        ("could not read", |p| { let mut v = record(ID); v["repo"] = json!("/other"); p.file(ID, &v) }),
        ("could not read", |p| fs::write(p.jobs.join(format!("{ID}.json")), "{").unwrap()),
    ];
    for (why, f) in cases {
        let p = place();
        p.job(ID);
        p.round();
        assert_eq!(p.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
        // the engine adds the agent's process
        let mut v = record(ID);
        v["tester"] = json!([5, 6]);
        p.file(ID, &v);
        p.round();
        assert_eq!(p.app.turns().len(), 1);
        f(&p);
        p.app.jobs_round(&p.w);
        assert_eq!(p.app.turns().len(), 1, "{why}: not asked again before its second is over");
        p.round();
        assert!(p.app.turns().is_empty() && p.desk.status().is_empty(), "{why}");
        // its agent may still run: it is told why, and an answer on its way stays; when the engine is gone nobody waits
        let gone = !p.w.alive.get();
        assert_eq!(p.answer(ID, 1).is_none(), gone, "{why}");
        assert!(text(&p.done(ID, 2, "setup", json!({}))).contains(why), "{why}");
        assert_eq!(p.says(ID)["ok"], gone, "{why}: the engine learns it too");
        // it never comes back
        (p.w.alive.set(true), p.w.state.set("running"), p.w.trusted.set(true));
        p.app.rules.with(|l| l.rules = rules(&p.w.repo));
        fs::write(p.app.state.join("desk-jobs-on"), "").unwrap();
        p.file(ID, &record(ID));
        p.round();
        assert!(p.app.turns().is_empty(), "{why}");
    }
}

#[test]
fn the_users_stop_stops_the_jobs_too() {
    let p = place();
    p.job(ID);
    p.round();
    assert_eq!(p.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
    assert_eq!(stop_with(&p.desk, &p.app, Some("ab12")), Ok(0), "another one's Stop is not its");
    assert_eq!(p.done(ID, 2, "see", json!({"app": "Notes"}))["ok"], true);
    p.ask(ID, 3, "see", json!({"app": "Notes"}));
    let mut on_its_way = p.app.take();
    assert_eq!(stop_with(&p.desk, &p.app, None), Ok(1));
    assert_eq!((p.says(ID)["ok"].clone(), p.says(ID)["why"].clone()), (json!(false), json!(STOPPED)), "the engine learns it at once");
    assert!(p.app.turns().is_empty() && p.desk.status().is_empty() && p.desk.picture(&Owner::Job(ID.into())).is_none());
    work(&p.desk, &p.app, &mut on_its_way);
    p.round();
    for (n, a) in [(3, p.answer(ID, 3).unwrap()), (4, p.done(ID, 4, "see", json!({"app": "Notes"})))] {
        assert!(a["stop"] == true && text(&a).contains("pressed Stop"), "{n}: {a}");
    }
    assert_eq!(stop_with(&p.desk, &p.app, None), Ok(0));
    // its engine ends without a word: an answer nobody fetched may hold a picture
    assert!(p.answer(ID, 4).is_some());
    p.w.alive.set(false);
    p.round();
    assert!(p.answer(ID, 4).is_none());
}

#[test]
fn a_stop_for_one_job_ends_that_job_and_no_other() {
    let p = place();
    p.job(ID);
    p.job(OTHER);
    p.round();
    assert_eq!(p.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
    assert!(stop_job_with(&p.desk, &p.app, ID));
    assert_eq!((p.says(ID)["ok"].clone(), p.says(ID)["why"].clone()), (json!(false), json!(STOPPED)), "its engine learns it at once");
    assert!(p.desk.picture(&Owner::Job(ID.into())).is_none());
    assert!(text(&p.done(ID, 2, "see", json!({"app": "Notes"}))).contains("pressed Stop"));
    // the other one works on, and a chat's Stop and a second Stop find nothing of it
    assert_eq!(p.says(OTHER)["ok"], true);
    assert_eq!(p.done(OTHER, 1, "see", json!({"app": "Notes"}))["ok"], true, "and gets the app the stopped one let go");
    assert!(!stop_job_with(&p.desk, &p.app, ID), "it was over");
    assert!(!stop_job_with(&p.desk, &p.app, "00000000000c"), "no such job");
    assert_eq!(p.app.jobs_open().len(), 1);
}

#[test]
fn a_stop_ends_what_agents_do_before_it_looks_at_any_job() {
    let p = place();
    for id in [ID, OTHER] {
        p.job(id);
    }
    p.round();
    assert_eq!(p.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
    let slow = p.app.stops.lock().unwrap();   // what the app notes of the jobs takes its time
    let (app, desk) = (p.app.clone(), p.desk.clone());
    let stop = std::thread::spawn(move || stop_with(&desk, &app, None));
    let end = Instant::now() + Duration::from_secs(20);
    while !p.desk.status().is_empty() {
        assert!(Instant::now() < end, "it waits for the jobs");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(p.app.turns().len(), 2, "the jobs are not looked at yet");
    for id in [ID, OTHER] {
        let a = p.done(id, 2, "see", json!({"app": "Notes"}));
        assert!(a["stop"] == true && text(&a).contains("pressed Stop"), "{a}");
    }
    drop(slow);
    assert_eq!(stop.join().unwrap(), Ok(2));
    assert!(p.app.turns().is_empty());
}

#[test]
fn a_job_whose_check_hangs_holds_up_no_chat() {
    /// Asked whose job it is, it says that it was asked, and then waits.
    struct Hangs(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);
    impl Facts for Hangs {
        fn alive(&self, _: i32, _: u64) -> bool { true }
        fn own(&self, _: &JobFile) -> Option<Own> {
            let _ = self.0.send(());
            let _ = self.1.recv();
            None
        }
        fn run_state(&self, _: &str) -> &'static str { "failed" }
        fn trusted(&self, _: &Path) -> bool { false }
        fn about(&self) -> Option<About> { None }
        fn locked(&self) -> bool { false }
    }
    let p = place();
    let chat = p.app.root.join("ab12");
    fs::create_dir_all(chat.join("desk/requests")).unwrap();
    fs::write(chat.join("meta.json"), json!({"cwd": "", "computer": {"on": true, "apps": ["Notes"]}}).to_string()).unwrap();
    p.app.allow("ab12", true, &[("Notes".into(), "com.apple.Notes".into())], 0, None).unwrap();
    p.app.turn_starts("ab12", false, &json!({"cwd": ""}));
    let (says, hangs) = channel();
    let (go, wait) = channel();
    p.job(ID);
    // the threads run until the tests end
    let (app, desk): (&'static Arc<App>, &'static Arc<Desk>) = (Box::leak(Box::new(p.app.clone())), Box::leak(Box::new(p.desk.clone())));
    super::super::threads(app, Some(desk), Hangs(says, wait));
    hangs.recv_timeout(Duration::from_secs(20)).unwrap();
    let r = json!({ "tool": "see", "args": {"app": "Notes"}, "at": seconds() });
    fs::write(chat.join("desk/requests/d-000000000001.json"), r.to_string()).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !chat.join("desk/responses/d-000000000001.json").exists() && p.desk.status().is_empty() {
        assert!(Instant::now() < end, "nobody took the request of the chat");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(p.says(ID).is_null(), "the job still waits");
    assert_eq!(stop_with(&p.desk, &p.app, None), Ok(1), "nor does it hold up the Stop");
    drop(go);
    while p.says(ID).is_null() {
        assert!(Instant::now() < end + Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_job_that_opens_while_the_user_stops_everything_does_not_go_on() {
    /// The Stop comes while the job is judged, after the app asked whether there was one.
    struct Late<'a>(&'a Place);
    impl Facts for Late<'_> {
        fn alive(&self, pid: i32, started: u64) -> bool { self.0.w.alive(pid, started) }
        fn own(&self, j: &JobFile) -> Option<Own> { self.0.w.own(j) }
        fn run_state(&self, space: &str) -> &'static str { self.0.w.run_state(space) }
        fn trusted(&self, repo: &Path) -> bool { self.0.w.trusted(repo) }
        fn about(&self) -> Option<About> { self.0.w.about() }
        fn locked(&self) -> bool {
            stop_with(&self.0.desk, &self.0.app, None).unwrap();
            false
        }
    }
    let p = place();
    p.job(ID);
    p.app.jobs_round(&Late(&p));
    assert_eq!((p.says(ID)["ok"].clone(), p.says(ID)["why"].clone()), (json!(false), json!(STOPPED)));
    assert!(p.app.turns().is_empty());
    p.round();
    assert!(p.app.turns().is_empty(), "nor later");
}

#[test]
fn a_job_that_opens_while_a_stop_reads_the_notes_is_ended() {
    /// Something happens while the job is judged.
    struct Meanwhile<'a>(&'a Place, &'a dyn Fn());
    impl Facts for Meanwhile<'_> {
        fn alive(&self, pid: i32, started: u64) -> bool { self.0.w.alive(pid, started) }
        fn own(&self, j: &JobFile) -> Option<Own> { self.0.w.own(j) }
        fn run_state(&self, space: &str) -> &'static str { self.0.w.run_state(space) }
        fn trusted(&self, repo: &Path) -> bool { self.0.w.trusted(repo) }
        fn about(&self) -> Option<About> { self.0.w.about() }
        fn locked(&self) -> bool {
            (self.1)();
            false
        }
    }
    let p = place();
    p.app.pass_starts("t", &p.w.repo, Path::new("/r/wt"), false);
    p.job(ID);
    let notes = p.app.stops.lock().unwrap();
    let stop = Cell::new(None);
    p.app.jobs_round(&Meanwhile(&p, &|| {
        let (app, desk) = (p.app.clone(), p.desk.clone());
        stop.set(Some(std::thread::spawn(move || stop_with(&desk, &app, None))));
        let end = Instant::now() + Duration::from_secs(20);
        while p.app.halts.load(Ordering::Relaxed) == 0 {
            assert!(Instant::now() < end, "the notes come first");
            std::thread::sleep(Duration::from_millis(5));
        }
    }));
    assert_eq!(p.says(ID)["why"], STOPPED, "judged before it, so it does not open");
    assert!(lock(&p.app.passes)["t"].own.stopped);
    // judged without the notes, in the middle of it
    p.job(OTHER);
    p.app.jobs_round(&p.w);
    assert_eq!(p.says(OTHER)["ok"], true);
    // and one whose judging ends after it
    let third = "00000000000c";
    p.job(third);
    let notes = Cell::new(Some(notes));
    p.app.jobs_round(&Meanwhile(&p, &|| {
        drop(notes.take());
        assert_eq!(stop.take().unwrap().join().unwrap(), Ok(1));
    }));
    assert_eq!((p.says(OTHER)["why"].clone(), p.says(third)["why"].clone()), (json!(STOPPED), json!(STOPPED)));
    assert!(p.app.turns().is_empty());
}

/// A run of this app with a live engine, as its own notes say it. Gives its folder and the record of a job it opens.
#[cfg(unix)]
fn real_run(p: &Place, name: &str, id: &str, settings: &str) -> (PathBuf, JobFile) {
    let space = p.w.repo.join(".practorum").join(name);
    fs::create_dir_all(&space).unwrap();
    fs::write(space.join("run.pid"), "4242").unwrap();
    let notes = p.app.state.join("own-runs.txt");
    let had = fs::read_to_string(&notes).unwrap_or_default();
    fs::write(notes, format!("{had}{}\t{settings}\n", space.display())).unwrap();
    let mut v = record(id);
    v["space"] = json!(space);
    (space, serde_json::from_value(v).unwrap())
}

#[cfg(unix)]
#[test]
fn a_stop_holds_for_each_run_until_the_user_allows_it_again() {
    let p = place();
    let sandboxed = r#"{"sandbox": true, "automation": null}"#;
    let (one, j1) = real_run(&p, "run-1", ID, sandboxed);
    let (_, j2) = real_run(&p, "run-2", ID, sandboxed);
    let stopped = |app: &App, j: &JobFile| Here(app, Some(&p.desk)).own(j).unwrap().stopped;
    assert!(!stopped(&p.app, &j1) && !p.app.run_stopped(one.to_str().unwrap()));
    assert_eq!(stop_with(&p.desk, &p.app, None), Ok(0), "between two tries of the run there is no job");
    let (_, j3) = real_run(&p, "run-3", ID, sandboxed);
    assert!(stopped(&p.app, &j1) && stopped(&p.app, &j2) && !stopped(&p.app, &j3), "a run started later is not stopped");
    // the app starts again
    let again = App::new(System::Mac, p.app.root.clone(), p.app.state.clone());
    assert!(stopped(&again, &j1) && stopped(&again, &j2) && !stopped(&again, &j3));
    again.run_allowed(one.to_str().unwrap()).unwrap();
    assert!(!stopped(&again, &j1) && stopped(&again, &j2), "only the one the user allowed");
    assert!(again.run_allowed("/elsewhere/.practorum/run-1").is_err() && again.run_allowed(p.w.repo.to_str().unwrap()).is_err());
    let again = App::new(System::Mac, p.app.root.clone(), p.app.state.clone());
    assert!(!stopped(&again, &j1) && stopped(&again, &j2));
    // runs that cannot be listed at a Stop: all are held, those held before too, also after a start, until they can be
    let notes = p.app.state.join("own-runs.txt");
    let had = fs::read(&notes).unwrap();
    fs::write(&notes, [0xff]).unwrap();
    stop_with(&p.desk, &again, None).unwrap();
    let next = App::new(System::Mac, p.app.root.clone(), p.app.state.clone());
    for app in [&again, &next] {
        assert!(app.run_stopped(one.to_str().unwrap()) && lock(&app.stops).as_ref().unwrap().unread);
    }
    assert!(!lock(&again.stops).as_ref().unwrap().runs.is_empty(), "nothing is let go");
    fs::write(&notes, had).unwrap();
    assert!(stopped(&next, &j1) && stopped(&next, &j2) && stopped(&next, &j3));
    next.run_allowed(one.to_str().unwrap()).unwrap();
    assert!(!stopped(&next, &j1) && stopped(&next, &j2) && stopped(&next, &j3));
    // a file that cannot be read holds all of them
    fs::write(p.app.state.join("desk-stopped.json"), "{").unwrap();
    let again = App::new(System::Mac, p.app.root.clone(), p.app.state.clone());
    assert!(stopped(&again, &j1) && stopped(&again, &j3));
    // and a stop of one chat is none of theirs
    let q = place();
    let (_, j) = real_run(&q, "run-1", ID, sandboxed);
    stop_with(&q.desk, &q.app, Some("ab12")).unwrap();
    assert!(!Here(&q.app, Some(&q.desk)).own(&j).unwrap().stopped);
}

#[cfg(unix)]
#[test]
fn what_a_run_is_the_app_takes_from_its_own_notes() {
    let p = place();
    let own = |j: &JobFile| Here(&p.app, Some(&p.desk)).own(j);
    let (space, j) = real_run(&p, "run-1", ID, r#"{"sandbox": true, "automation": {"name": "a", "outside": false}}"#);
    assert_eq!(own(&j), Some(super::tests::own(p.w.repo.to_str().unwrap())));
    assert_eq!(own(&JobFile { repo: "/mine".into(), ..j.clone() }).unwrap().repo, p.w.repo, "whatever the record says");
    assert_eq!(own(&JobFile { engine_pid: 4243, ..j.clone() }), None, "another engine");
    fs::remove_file(space.join("run.pid")).unwrap();
    assert_eq!(own(&j), None);
    for (settings, sandbox, outside) in [(r#"{"sandbox": false}"#, false, false), ("", false, false), ("{", false, false), (r#"{"sandbox": "true"}"#, false, false),
                                         (r#"{"sandbox": true, "automation": {"name": "a", "outside": true}}"#, true, true)] {
        let (_, j) = real_run(&p, "run-1", ID, settings);   // the last note counts
        let got = own(&j).unwrap();
        assert_eq!((got.sandbox, got.outside), (sandbox, outside), "{settings}");
        assert!(check(&j, &rules(&p.w.repo), &World_ { own: RefCell::new(Some(got)), repo: p.w.repo.clone(), ..Default::default() }).is_err());
    }
    // a folder that this app did not make, and what is no run
    let theirs = p.w.repo.join(".practorum/run-2");
    fs::create_dir_all(&theirs).unwrap();
    fs::write(theirs.join("run.pid"), "4242").unwrap();
    for no in [theirs.to_str().unwrap(), p.w.repo.to_str().unwrap(), "", "/nowhere/.practorum/run-1"] {
        assert_eq!(own(&JobFile { space: no.into(), ..j.clone() }), None, "{no}");
    }
}

#[test]
fn a_qa_pass_is_known_by_the_token_this_app_gave_it_and_only_for_one_job() {
    let p = place();
    let here = Here(&p.app, Some(&p.desk));
    let file = |id: &str, token: &str| { let mut v = record(id); (v["kind"], v["token"]) = (json!("qa"), json!(token)); serde_json::from_value::<JobFile>(v).unwrap() };
    p.app.pass_starts("t1", Path::new("/r"), Path::new("/r/wt"), false);
    p.app.pass_starts("t2", Path::new("/r"), Path::new("/r/wt"), true);
    for no in ["", "t3", "T1"] {
        assert_eq!(here.own(&file(ID, no)), None, "{no}");
    }
    assert_eq!(here.own(&file(ID, "t1")), Some(own("/r")));
    assert_eq!(here.own(&file(OTHER, "t1")), None, "another job shows it again");
    assert_eq!(here.own(&file(ID, "t1")), Some(own("/r")), "the same job is judged each second");
    assert!(here.own(&file(OTHER, "t2")).unwrap().outside, "a fork, whatever the record says");
    stop_with(&p.desk, &p.app, None).unwrap();
    assert!(here.own(&file(ID, "t1")).unwrap().stopped);
    // the token ends with the pass
    let guard = qa_starts(&p.w.repo, &p.w.repo, false).unwrap();
    let token = guard.0.clone();
    assert!(token.len() >= 43 && lock(&APP.passes).contains_key(&token));
    drop(guard);
    assert!(!lock(&APP.passes).contains_key(&token));
}

#[test]
fn an_app_task_is_known_by_the_saved_automation_and_the_process_that_works_for_it() {
    let p = place();
    let here = Here(&p.app, Some(&p.desk));
    let repo = p.w.repo.to_str().unwrap();
    let saved = |v: Value| fs::write(p.app.state.join("automations.json"), json!({ "a": v }).to_string()).unwrap();
    let file = |name: Value| { let mut v = record(ID); (v["kind"], v["automation"], v["repo"]) = (json!("task"), name, json!("/mine")); serde_json::from_value::<JobFile>(v).unwrap() };
    let mine = file(json!("a"));
    fs::create_dir_all(p.app.state.join("automations")).unwrap();
    let lock_file = p.app.state.join("automations/a.lock");
    saved(json!({ "kind": "cron", "repo": repo, "does": "app-task" }));
    assert_eq!(here.own(&mine), None, "it does not work now");
    fs::write(&lock_file, "4242").unwrap();
    assert_eq!(here.own(&mine), Some(own(repo)), "the repo is the saved one");
    for no in [Value::Null, json!("b"), json!("../a"), json!("")] {
        assert_eq!(here.own(&file(no.clone())), None, "{no}");
    }
    fs::write(&lock_file, "4243").unwrap();
    assert_eq!(here.own(&mine), None, "another process works for it");
    fs::write(&lock_file, "4242").unwrap();
    for (kind, outside) in [("webhook", true), ("github", true), ("slack", true), ("later", true), ("watch", false), ("git-hook", false), ("after", true)] {
        saved(json!({ "kind": kind, "repo": repo, "does": "app-task" }));
        assert_eq!(here.own(&mine).unwrap().outside, outside, "{kind}");
    }
    // one that follows others has the text of the first
    let chain = |of: &[(&str, &str, &str)]| {
        let all: Map<String, Value> = of.iter().map(|(n, kind, after)| (n.to_string(), json!({ "kind": kind, "after": after, "repo": repo, "does": "app-task" }))).collect();
        fs::write(p.app.state.join("automations.json"), Value::Object(all).to_string()).unwrap();
        here.own(&mine).unwrap().outside
    };
    let (a, b) = (("a", "after", "b"), ("b", "after", "c"));
    assert!(!chain(&[a, ("b", "cron", "")]) && !chain(&[a, b, ("c", "watch", "")]));
    assert!(chain(&[a, ("b", "webhook", "")]) && chain(&[a, b, ("c", "github", "")]));
    assert!(chain(&[a]) && chain(&[a, b]) && chain(&[a, b, ("c", "after", "a")]), "one that is gone, and a ring");
    saved(json!({ "kind": "cron", "repo": repo }));
    assert_eq!(here.own(&mine), None, "an automation that builds");
    // a Stop holds what works now, and not the next time it starts
    saved(json!({ "kind": "cron", "repo": repo, "does": "app-task" }));
    std::thread::sleep(Duration::from_millis(20));
    stop_with(&p.desk, &p.app, None).unwrap();
    assert!(here.own(&mine).unwrap().stopped);
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&lock_file, "4242").unwrap();
    assert!(!here.own(&mine).unwrap().stopped);
}

#[test]
fn nothing_of_a_job_stays_in_memory() {
    let sessions = |p: &Place| p.desk.sessions();
    for ends in [|p: &Place| p.w.state.set("done"), |p: &Place| { lock(&p.app.jobs).clear(); p.desk.tidy() }] {
        let p = place();
        p.job(ID);
        p.round();
        assert_eq!(p.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
        assert_eq!(sessions(&p), 1);
        ends(&p);
        p.round();
        assert_eq!(sessions(&p), 0);
    }
}

#[test]
fn when_the_app_starts_dead_jobs_go_and_live_ones_go_on() {
    let p = place();
    let dead = "00000000000c";
    for id in [ID, OTHER, dead] {
        p.job(id);
        fs::write(p.jobs.join(format!("{id}.log.jsonl")), "").unwrap();
        fs::write(p.jobs.join(id).join("desk/requests/d-000000000001.taken"), "hunter2").unwrap();
    }
    let mut v = record(OTHER);
    v["engine_started"] = json!(1);   // the pid is used again
    p.file(OTHER, &v);
    fs::remove_file(p.jobs.join(format!("{dead}.json"))).unwrap();
    fs::create_dir(p.jobs.join("asked")).unwrap();
    fs::write(p.jobs.join("asked/1.json"), "{}").unwrap();
    p.app.jobs_left(&p.w);
    let mut left: Vec<_> = fs::read_dir(&p.jobs).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, [ID.to_string(), format!("{ID}.json"), format!("{ID}.log.jsonl"), "asked".into()]);
    assert!(p.jobs.join("asked/1.json").exists(), "what the Inbox shows stays");
    p.round();
    assert_eq!(p.done(ID, 2, "see", json!({"app": "Notes"}))["ok"], true, "the app was closed in the middle of it");
    assert!(!p.jobs.join(ID).join("desk/requests/d-000000000001.taken").exists(), "it may hold a password");
}

#[cfg(unix)]
#[test]
fn a_job_cannot_take_the_place_of_another_one() {
    let p = place();
    p.job(ID);
    p.job(OTHER);
    p.round();
    // the agent of the first may do what it likes with its own folder
    fs::remove_dir_all(p.jobs.join(ID)).unwrap();
    std::os::unix::fs::symlink(p.jobs.join(OTHER), p.jobs.join(ID)).unwrap();
    p.ask(ID, 1, "setup", json!({}));   // lands in the folder of the other one
    let got = p.app.take();
    assert_eq!(got.iter().map(|r| r.job.owner.clone()).collect::<Vec<_>>(), [Owner::Job(OTHER.into())], "never through the link");
    // and a forged folder without a record is nobody's
    fs::create_dir_all(p.jobs.join("00000000000c/desk/requests")).unwrap();
    p.round();
    p.ask("00000000000c", 1, "setup", json!({}));
    assert!(p.app.take().is_empty() && p.answer("00000000000c", 1).is_none());
}

#[test]
fn the_start_of_a_process_is_read_as_the_engine_reads_it() {
    let stat = "4242 (a) b (c)) S 1 4242 4242 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 1 0 98765 1000 10 18446744073709551615";
    assert_eq!(stat_started(stat), Some(98765));
    assert_eq!((stat_started(""), stat_started("1 (x) S 1")), (None, None));
}

#[cfg(unix)]
#[test]
fn the_facts_come_from_this_computer() {
    let p = place();
    let here = Here(&p.app, Some(&p.desk));
    let me = std::process::id();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::process::Command::new("python3").args(["-c", "import sys; from practorum import desk_job; print(desk_job.proc_started(int(sys.argv[1])))", &me.to_string()])
        .env("PYTHONDONTWRITEBYTECODE", "1").current_dir(root).output().unwrap();
    let at: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or_else(|_| panic!("{out:?}"));
    assert!(here.alive(me as i32, at) && !here.alive(me as i32, at + 1) && !here.alive(1, at) && !here.alive(0, 0) && !here.alive(-1, 0));
    let (mine, _) = real_run(&p, "run-1", ID, "{}");
    let (repo, real) = (p.w.repo.clone(), p.w.repo.clone());
    assert!(here.trusted(&real));
    crate::permissions::set_trust_in(&p.app.state, repo.to_str().unwrap(), Some(false)).unwrap();
    assert!(!here.trusted(&real));
    // asked only for a run whose engine was just seen: no process is looked for again
    assert_eq!(here.run_state(mine.to_str().unwrap()), "running");
    fs::write(mine.join("run.pause"), "").unwrap();
    assert_eq!(here.run_state(mine.to_str().unwrap()), "paused");
    assert!(here.about().is_some() && Here(&p.app, None).about().is_none());
}

/// Its agent looks at Notes and presses "Send": with no box ticked.
fn skips(p: &Place, id: &str, n: u32) -> Value {
    let send = Control { id: "1-9".into(), role: "AXButton".into(), name: "Send".into(), secure: false, can_press: true, frame: [0.0; 4] };
    p.d.set_seen(&notes(), Seen { jpeg: vec![1, 2, 3], scale: 1.0, controls: vec![send], covered: false, left_out: false, no_page: false, no_picture: None });
    assert_eq!(p.done(id, n, "see", json!({"app": "Notes"}))["ok"], true);
    p.done(id, n + 1, "press", json!({"id": "1-9"}))
}

#[test]
fn a_skipped_act_is_kept_for_the_user_until_they_are_done_with_it() {
    let p = place();
    p.job(ID);
    p.round();
    let state = &p.app.state;
    let a = skips(&p, ID, 1);
    assert!(a["ok"] == false && text(&a).starts_with("Skipped (s1): Press “Send” in “Notes”."), "{a}");
    assert_eq!(*p.lines(ID).last().unwrap(), json!({"kind": "skipped", "n": 1, "app": "Notes", "own": false, "private": true, "act": "press", "why": "this may send, delete or pay for something"}));
    assert_eq!(p.log(ID).iter().filter(|l| l.0 == "refused").count(), 0, "one line for it");
    let asked = p.jobs.join("asked");
    let files = || { let mut f: Vec<String> = fs::read_dir(&asked).into_iter().flatten().map(|f| f.unwrap().file_name().into_string().unwrap()).collect(); f.sort(); f };
    assert_eq!(files(), [format!("{ID}-1.jpg"), format!("{ID}-1.json")]);
    #[cfg(unix)]
    for f in files() {
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(asked.join(&f)).unwrap().permissions()) & 0o777, 0o600, "{f}");
    }
    let all = asked::all(state);
    assert_eq!((all.len(), &all[0]["what"], &all[0]["title"], &all[0]["kind"]), (1, &json!("Press “Send” in “Notes”"), &json!("run"), &json!("run")));
    assert!(all[0]["no_picture"].is_null());
    assert_eq!(asked::picture(state, ID, 1), Some(vec![1, 2, 3]));
    fs::write(p.jobs.join("x-1.jpg"), "x").unwrap();
    assert_eq!(asked::picture(state, "../x", 1), None);
    // it outlives the job and the next start of the app
    fs::remove_file(p.jobs.join(format!("{ID}.json"))).unwrap();
    p.round();
    p.app.jobs_left(&p.w);
    assert_eq!(files().len(), 2);
    // of this job, and only what the user saw
    let (of, at) = (asked::whose(&all[0]), asked::time(&all[0]));
    asked::done(state, "run:/another", at);
    asked::done(state, &of, at - 1);
    assert_eq!(files().len(), 2);
    asked::done(state, &of, at);
    assert!(files().is_empty());
}

#[test]
fn after_a_week_a_skipped_act_is_forgotten() {
    let p = place();
    p.job(ID);
    p.round();
    skips(&p, ID, 1);
    let asked = p.jobs.join("asked");
    let age = |days: u64| {
        for f in fs::read_dir(&asked).unwrap().flatten() {
            fs::File::options().write(true).open(f.path()).unwrap().set_modified(SystemTime::now() - Duration::from_secs(days * 24 * 3600 + 60)).unwrap();
        }
    };
    age(6);
    assert_eq!(asked::all(&p.app.state).len(), 1);
    age(7);
    assert!(asked::all(&p.app.state).is_empty());
    assert_eq!(fs::read_dir(&asked).unwrap().count(), 0, "the picture too");
}

#[test]
fn a_skip_works_also_when_it_cannot_be_kept() {
    let p = place();
    p.job(ID);
    p.round();
    fs::write(p.jobs.join("asked"), "no folder").unwrap();
    assert!(text(&skips(&p, ID, 1)).starts_with("Skipped (s1)"));
    assert!(p.d.acts().is_empty());
    assert!(asked::all(&p.app.state).is_empty());
}

#[test]
fn what_nobody_allows_is_read_from_the_rules_each_time() {
    let p = place();
    p.job(ID);
    p.round();
    assert!(text(&skips(&p, ID, 1)).starts_with("Skipped"));
    p.app.rules.with(|l| l.rules.nobody = super::super::rules::Nobody::Allow(vec![super::super::rules::Kind::Send]));
    assert_eq!(skips(&p, ID, 3)["ok"], true);
    assert_eq!(p.d.acts().len(), 1);
    // an automation may have its own answer
    let auto = Auto { apps: vec![("Notes".into(), "com.apple.Notes".into())], nobody: Some(super::super::rules::Nobody::Skip), tied: Some(tied()) };
    p.app.rules.with(|l| l.rules.automations = [("a".to_string(), auto)].into());
    assert_eq!(p.done(ID, 5, "release", json!({}))["ok"], true);
    p.job(OTHER);
    let mut v = record(OTHER);
    (v["kind"], v["automation"]) = (json!("task"), json!("a"));
    p.file(OTHER, &v);
    assert_eq!(p.app.tasks_open(), 0, "a run's job is no task");
    p.round();
    assert_eq!(p.says(OTHER)["ok"], true, "{}", p.says(OTHER));
    assert_eq!((p.app.tasks_open(), p.app.jobs_open().len()), (1, 2));
    assert!(text(&skips(&p, OTHER, 1)).starts_with("Skipped"));
}

/// The app starts again on the same files, while the engine of the job runs on.
fn again(p: Place) -> Place {
    let app = Arc::new(App::new(System::Mac, p.app.root.clone(), p.app.state.clone()));
    app.rules.with(|l| l.rules = p.app.rules.rules());
    let desk = Arc::new(Desk::new(System::Mac, p.d.clone(), app.clone()));
    let p = Place { app, desk, ..p };
    p.round();
    p
}

#[test]
fn after_a_restart_no_skipped_act_takes_the_place_of_another() {
    let p = place();
    p.job(ID);
    p.round();
    skips(&p, ID, 1);
    skips(&p, ID, 3);
    let p = again(p);
    assert!(text(&skips(&p, ID, 5)).starts_with("Skipped (s2)"));
    let of = |p: &Place| { let mut v: Vec<_> = asked::all(&p.app.state).iter().map(|v| (v["n"].as_u64().unwrap(), v["times"].as_u64().unwrap())).collect(); v.sort(); v };
    assert_eq!(of(&p), [(1, 2), (2, 1)]);
    assert_eq!(p.app.job_skipped(ID), super::super::session::Before { last: 2, count: 3 });
    // by the fields: the text of a line counts for nothing
    let log = p.jobs.join(format!("{ID}.log.jsonl"));
    let mut lines = fs::read_to_string(&log).unwrap();
    lines += &format!("{}\n{}\n", json!({ "kind": "act", "text": "Skipped (s9): Press" }), json!({ "kind": "refused", "n": 12, "text": "Skipped (s12)" }));
    fs::write(&log, lines).unwrap();
    assert_eq!(p.app.job_skipped(ID), super::super::session::Before { last: 2, count: 3 });
    // also when the user is done with them: the log knows
    fs::remove_dir_all(p.jobs.join("asked")).unwrap();
    let p = again(p);
    assert!(text(&skips(&p, ID, 7)).starts_with("Skipped (s3)"));
    // and when the log is lost: the records know
    fs::remove_file(p.jobs.join(format!("{ID}.log.jsonl"))).unwrap();
    let p = again(p);
    assert!(text(&skips(&p, ID, 9)).starts_with("Skipped (s4)"));
}

/// The engine tells by the log whether the job may have seen data of the user: "no log" is not "nothing was done".
#[test]
fn the_log_of_a_run_is_there_from_its_start_and_a_lost_one_does_not_come_back() {
    let p = place();
    p.job(ID);
    let log = p.jobs.join(format!("{ID}.log.jsonl"));
    p.round();
    assert_eq!((p.says(ID)["ok"].clone(), fs::read_to_string(&log).unwrap()), (json!(true), String::new()));
    p.done(ID, 1, "see", json!({"app": "Notes"}));
    let p = again(p);
    assert_eq!(p.lines(ID).len(), 1, "it goes on after a restart");
    fs::remove_file(&log).unwrap();
    p.done(ID, 2, "press", json!({"id": "1-1"}));
    let p = again(p);
    p.done(ID, 3, "see", json!({"app": "Notes"}));
    assert!(!log.exists());
}

#[test]
#[cfg(unix)]
fn a_log_of_a_run_that_cannot_be_opened_is_removed() {
    for (kind, stays) in [("run", false), ("task", true)] {
        let p = place();
        let auto = Auto { apps: vec![("Notes".into(), "com.apple.Notes".into())], nobody: None, tied: Some(tied()) };
        p.app.rules.with(|l| l.rules.automations = [("a".to_string(), auto)].into());
        p.job(ID);
        let mut v = record(ID);
        (v["kind"], v["automation"]) = (json!(kind), json!("a"));
        p.file(ID, &v);
        p.round();
        // the engine could read this one, and it would say that nothing was done
        let (log, other) = (p.jobs.join(format!("{ID}.log.jsonl")), p.jobs.join("other"));
        let _ = fs::remove_file(&log);
        fs::write(&other, "").unwrap();
        std::os::unix::fs::symlink(&other, &log).unwrap();
        assert_eq!(p.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
        p.done(ID, 2, "press", json!({"id": "1-1"}));
        assert_eq!((log.symlink_metadata().is_ok(), fs::read_to_string(&other).unwrap()), (stays, String::new()), "{kind}");
    }
}

#[test]
fn a_flood_of_refusals_does_not_hide_a_skip_from_the_next_start() {
    let p = place();
    p.job(ID);
    p.round();
    fs::write(p.jobs.join(format!("{ID}.log.jsonl")), "x".repeat(LOG_MAX as usize) + "\n").unwrap();
    skips(&p, ID, 1);
    fs::remove_dir_all(p.jobs.join("asked")).unwrap();
    assert_eq!(p.app.job_skipped(ID).count, 1);
}

fn kept(p: &Place, job: &str, n: u8, times: u8, picture: usize) {
    let s = super::super::session::Skipped { n, times, app: "Mail".into(), own: false, private: true, act: "press".into(), what: "Press".into(), says: "".into(), why: "w".into(), picture: Ok(Arc::new(vec![n; picture])) };
    asked::keep(&p.app.state, job, json!({ "kind": "task", "space": "", "repo": "/r", "title": "a" }), &s);
}

#[test]
fn the_same_act_again_is_counted_in_its_record_and_the_first_picture_stays() {
    let p = place();
    kept(&p, ID, 1, 1, 3);
    let first = asked::all(&p.app.state).remove(0);
    std::thread::sleep(Duration::from_millis(5));
    kept(&p, ID, 1, 2, 9);
    let v = asked::all(&p.app.state).remove(0);
    assert_eq!((&v["times"], asked::picture(&p.app.state, ID, 1).unwrap().len()), (&json!(2), 3));
    // the user saw it before that
    asked::done(&p.app.state, &asked::whose(&first), asked::time(&first));
    assert_eq!(asked::all(&p.app.state).len(), 1);
    asked::done(&p.app.state, &asked::whose(&v), asked::time(&v));
    kept(&p, ID, 1, 3, 9);
    assert_eq!(asked::picture(&p.app.state, ID, 1).unwrap().len(), 9, "it is new for the user");
}

#[test]
fn a_picture_too_large_to_show_is_not_written_and_the_record_says_so() {
    let p = place();
    kept(&p, ID, 1, 1, (4 << 20) + 1);
    kept(&p, ID, 2, 1, 4 << 20);
    let all = asked::all(&p.app.state);
    let why = |n: u64| all.iter().find(|v| v["n"] == n).unwrap()["no_picture"].clone();
    assert_eq!((why(1), why(2)), (json!("it is too large to keep"), Value::Null));
    assert!(!p.jobs.join("asked").join(format!("{ID}-1.jpg")).exists());
}

#[test]
fn only_the_newest_200_records_stay_and_a_number_is_not_used_again() {
    let p = place();
    let asked = p.jobs.join("asked");
    let old = |job: &str, n: u8, ago: u64| for end in ["json", "jpg"] {
        let f = fs::File::options().write(true).open(asked.join(format!("{job}-{n}.{end}"))).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(ago)).unwrap();
    };
    p.job(ID);
    p.round();
    skips(&p, ID, 1);
    old(ID, 1, 9999);
    for i in 0..199u64 {
        let job = format!("f{i:011x}");
        kept(&p, &job, 1, 1, 1);
        old(&job, 1, 5000 - i);
    }
    assert_eq!(fs::read_dir(&asked).unwrap().count(), 400);
    kept(&p, OTHER, 1, 1, 1);
    assert_eq!(fs::read_dir(&asked).unwrap().count(), 400);
    assert!(!asked.join(format!("{ID}-1.json")).exists() && !asked.join(format!("{ID}-1.jpg")).exists(), "the oldest went");
    let p = again(p);
    assert!(text(&skips(&p, ID, 3)).starts_with("Skipped (s2)"));
}

#[test]
fn an_app_task_begins_only_as_the_user_saved_it_in_the_app() {
    let file = |kind: &str| { let mut v = record(ID); (v["kind"], v["automation"]) = (json!(kind), json!("a")); serde_json::from_value::<JobFile>(v).unwrap() };
    let rules = |tie: Option<Tied>| Rules { automations: [("a".to_string(), Auto { apps: vec![("Notes".into(), "com.apple.Notes".into())], nobody: None, tied: tie })].into(), ..rules(Path::new("/r")) };
    let w = World_::default();
    assert_eq!(check(&file("task"), &rules(Some(tied())), &w), Ok("/r".into()));
    // the text, the repo, the engine, the trigger or what it does changed in a file; or it was never saved in the app
    let changed = [
        Tied { brief_sha: "other".into(), ..tied() }, Tied { repo: "/other".into(), ..tied() }, Tied { engine: "codex".into(), ..tied() },
        Tied { trigger_sha: "other".into(), ..tied() },
    ];
    for now in changed.into_iter().map(Some).chain([None]) {
        *w.task.borrow_mut() = now.clone();
        assert_eq!(check(&file("task"), &rules(Some(tied())), &w), Err(CHANGED.into()), "{now:?}");
        assert_eq!(check(&file("run"), &rules(Some(tied())), &w), Ok("/r".into()), "a run does not care");
    }
    *w.task.borrow_mut() = Some(tied());
    assert_eq!(check(&file("task"), &rules(None), &w), Err(CHANGED.into()), "saved outside the app");
    // it acts or it is nothing: where acting does not work, it does not begin; a run's tester may still look
    *w.about.borrow_mut() = Some(About { look: true, act: false, mouse: false, missing: vec!["Allow it.".into(), "Then restart.".into()] });
    assert_eq!(check(&file("task"), &rules(Some(tied())), &w), Err("Allow it. Then restart.".into()));
    assert!(check(&file("run"), &rules(Some(tied())), &World_ { sys: System::X11, ..w }).is_ok());
}

/// Each act is refused then, which the engine would take for a test that failed.
#[test]
fn a_locked_screen_ends_the_job_of_a_run_and_a_qa_pass_but_no_app_task() {
    for (kind, ends) in [("run", true), ("qa", true), ("task", false)] {
        let p = place();
        let auto = Auto { apps: vec![("Notes".into(), "com.apple.Notes".into())], nobody: None, tied: Some(tied()) };
        p.app.rules.with(|l| l.rules.automations = [("a".to_string(), auto)].into());
        p.job(ID);
        let mut v = record(ID);
        (v["kind"], v["automation"]) = (json!(kind), json!("a"));
        p.file(ID, &v);
        p.round();
        assert_eq!(p.says(ID)["ok"], true, "{kind}: {}", p.says(ID));
        p.w.locked.set(true);
        p.round();
        assert_eq!(p.app.turns().is_empty(), ends, "{kind}");
        assert_eq!((p.says(ID)["ok"] == false, p.says(ID)["why"] == "The screen was locked."), (ends, ends), "{kind}: {}", p.says(ID));
        p.w.locked.set(false);
        p.round();
        assert_eq!(p.app.turns().is_empty(), ends, "{kind}: the engine was told");
    }
    // "Wait for me": the user went away, and nothing is refused while the question waits. It is still there when they come back
    let p = place();
    let mut open = p.asking();
    (p.w.locked.set(true), p.d.set_locked(true));
    p.round();
    work(&p.desk, &p.app, &mut open);
    assert!(open.len() == 1 && p.says(ID)["ok"] == true && p.says(ID)["waiting_since"].is_f64(), "{}", p.says(ID));
    (p.w.locked.set(false), p.d.set_locked(false));
    p.round();
    let qid = p.desk.status().iter().find_map(|s| s["question"]["id"].as_str().map(String::from)).unwrap();
    p.desk.answer(&qid, "dont").unwrap();
    p.again(&mut open);
    assert!(text(&p.answer(ID, 2).unwrap()).contains("The user said no"));
    // once it is answered, a lock ends the job
    p.w.locked.set(true);
    p.round();
    assert_eq!(p.says(ID)["why"], "The screen was locked.");
}

#[test]
fn an_app_task_is_what_its_saved_entry_and_its_text_are_now() {
    let p = place();
    let here = Here(&p.app, Some(&p.desk));
    let mut v = record(ID);
    (v["kind"], v["automation"], v["brief_sha"]) = (json!("task"), json!("a"), json!("s1"));
    let j = serde_json::from_value::<JobFile>(v).unwrap();
    assert_eq!(here.task(&j), None, "no saved automation");
    let entry = json!({ "kind": "cron", "repo": p.w.repo, "engine": "claude-code", "does": "app-task" });
    fs::write(p.app.state.join("automations.json"), json!({ "a": entry }).to_string()).unwrap();
    assert_eq!(here.task(&j), Some(Tied::of(&entry, "s1")));
    assert_eq!(here.task(&JobFile { automation: Some("b".into()), ..j }), None);
}
