use std::cell::{Cell, RefCell};

use super::*;
use crate::desk::driver::fake::FakeDriver;
use crate::desk::driver::{AppId, Control, Seen};

const ID: &str = "00000000000a";
const OTHER: &str = "00000000000b";

/// A world in which the job `record` may begin.
struct World_ {
    repo: PathBuf,
    alive: Cell<bool>,
    own: Cell<bool>,
    state: Cell<&'static str>,
    trusted: Cell<bool>,
    locked: Cell<bool>,
    about: RefCell<Option<About>>,
}

impl Default for World_ {
    fn default() -> Self {
        let about = RefCell::new(Some(About { look: true, act: true, mouse: true, missing: vec![] }));
        World_ { repo: "/r".into(), alive: true.into(), own: true.into(), state: "running".into(), trusted: true.into(), locked: false.into(), about }
    }
}

impl Facts for World_ {
    fn alive(&self, pid: i32, started: u64) -> bool {
        self.alive.get() && (pid, started) == (4242, 77)
    }
    fn own_run(&self, space: &str) -> Option<PathBuf> {
        (self.own.get() && space == "/r/.practorum/run-1").then(|| self.repo.clone())
    }
    fn run_state(&self, _: &str) -> &'static str {
        self.state.get()
    }
    fn real(&self, folder: &str) -> Option<PathBuf> {
        (folder == "/r").then(|| "/r".into())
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
}

fn record(id: &str) -> Value {
    json!({ "id": id, "kind": "run", "space": "/r/.practorum/run-1", "repo": "/r", "worktree": "/r/wt", "automation": null, "outside": false,
            "sandbox": true, "brief_sha": "", "engine_pid": 4242, "engine_started": 77, "tester": null })
}

fn notes() -> AppId {
    AppId { name: "Notes".into(), id: "com.apple.Notes".into(), pid: 100, started: 7 }
}

fn rules(repo: &Path) -> Rules {
    Rules { projects: [(repo.to_path_buf(), vec![("Notes".to_string(), "com.apple.Notes".to_string())])].into() }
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
    let app = Arc::new(App::new(System::Mac, base.join("chats"), base.join("state")));
    *lock(&app.rules) = rules(&repo);
    let d = Arc::new(FakeDriver::default().with_app(notes()).with_app(AppId { name: "Mail".into(), id: "com.apple.mail".into(), pid: 101, started: 7 }));
    let bold = Control { id: "1-1".into(), role: "AXButton".into(), name: "Bold".into(), secure: false, can_press: true, frame: [0.0, 0.0, 9.0, 9.0] };
    d.set_seen(&notes(), Seen { jpeg: vec![1, 2, 3], controls: vec![bold], covered: false, left_out: false, no_page: false, no_picture: None });
    let desk = Arc::new(Desk::new(System::Mac, d.clone(), app.clone()));
    Place { app, d, desk, jobs, w: World_ { repo, ..Default::default() } }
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
        let all = fs::read_to_string(self.jobs.join(format!("{id}.log.jsonl"))).unwrap_or_default();
        all.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).map(|v| (v["kind"].as_str().unwrap().into(), v["text"].as_str().unwrap().into())).collect()
    }
}

fn text(v: &Value) -> &str {
    v["text"].as_str().unwrap()
}

#[test]
fn each_thing_that_must_be_so_refuses_with_its_own_words() {
    let file = |f: fn(&mut Value)| { let mut v = record(ID); f(&mut v); serde_json::from_value::<JobFile>(v).unwrap() };
    let judge = |j: &JobFile, w: &World_| check(j, &rules(Path::new("/r")), w);
    for kind in ["run", "qa", "task"] {
        let mut j = file(|_| {});
        j.kind = kind.into();
        assert_eq!(judge(&j, &World_::default()), Ok("/r".into()), "{kind}");
    }
    let mut texts = vec![];
    let records: [(&str, fn(&mut Value)); 7] = [
        ("kind", |v| v["kind"] = json!("chat")), ("sandbox", |v| v["sandbox"] = json!(false)), ("outside", |v| v["outside"] = json!(true)),
        ("over", |v| v["engine_started"] = json!(78)), ("did not start", |v| v["space"] = json!("/r/.practorum/run-2")),
        ("gone", |v| (v["kind"], v["repo"]) = (json!("qa"), json!("/elsewhere"))), ("gone", |v| (v["kind"], v["repo"]) = (json!("task"), json!(""))),
    ];
    for (why, f) in records {
        let e = judge(&file(f), &World_::default()).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
        texts.push(e);
    }
    texts.pop();
    let worlds: [(&str, fn(&World_)); 11] = [
        ("over", |w| w.alive.set(false)), ("did not start", |w| w.own.set(false)), ("not trusted", |w| w.trusted.set(false)), ("locked", |w| w.locked.set(true)),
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
    assert_eq!(texts.len(), 14, "each its own, but for the two that mean the same: {texts:#?}");
    // one part of a run waits for a yes to its merge while the engine works on; looking works where acting does not
    let w = World_::default();
    w.state.set("merge_waiting");
    *w.about.borrow_mut() = Some(About { look: true, act: false, mouse: false, missing: vec!["x".into()] });
    assert!(judge(&file(|_| {}), &w).is_ok());
    // without a word in the rules nobody may do anything: this is what the app starts with
    assert!(check(&file(|_| {}), &Rules::default(), &World_::default()).unwrap_err().contains("in this project"));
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
    assert_eq!(p.says(ID), json!({ "ok": true, "why": "", "apps": ["Notes"] }));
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
    let log = p.log(ID);
    assert_eq!(log.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["act", "refused", "refused"]);
    assert_eq!(log[0].1, "Pressed “Bold” in “Notes”: done");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(p.jobs.join(format!("{ID}.log.jsonl"))).unwrap().permissions()) & 0o777, 0o600);
    assert_eq!(p.desk.status()[0]["job"], ID);
    assert!(p.desk.status()[0]["chat"].is_null());
    assert!(p.desk.picture(&Owner::Job(ID.into())).is_some() && p.desk.picture(&Owner::Chat(ID.into())).is_none(), "a chat with the same id is another");
    // no refusal in a job speaks of a chat
    p.job(OTHER);
    p.round();
    let busy = p.done(OTHER, 1, "see", json!({"app": "Notes"}));
    assert!(text(&busy).starts_with("The job “run” uses “Notes” now."), "{busy}");
    *lock(&p.app.rules) = Rules::default();
    for (n, tool) in [(2, "setup"), (3, "see")] {
        let a = p.done(OTHER, n, tool, if tool == "see" { json!({"app": "Notes"}) } else { json!({}) });
        assert!(text(&a).contains("is off") && !text(&a).contains("chat"), "{a}");
    }
}

#[test]
fn a_flood_of_refusals_does_not_fill_the_disk_nor_hide_an_act() {
    let p = place();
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
    fs::remove_file(p.jobs.join(format!("{ID}.json"))).unwrap();
    p.round();
    assert!(p.app.turns().is_empty() && p.desk.status().is_empty() && p.desk.picture(&Owner::Job(ID.into())).is_none());
    assert!(p.answer(ID, 1).is_none(), "no picture stays");
    work(&p.desk, &p.app, &mut taken);
    assert!(p.work().is_empty() && p.d.acts().is_empty());
    for n in [2, 3] {
        assert_eq!(p.answer(ID, n).unwrap(), json!({"ok": false, "text": "This job is over."}), "{n}");
    }
    // once the engine removed the folder it is forgotten, and only then
    assert_eq!(lock(&p.app.jobs).len(), 1);
    fs::remove_dir_all(p.jobs.join(ID)).unwrap();
    p.round();
    assert!(lock(&p.app.jobs).is_empty());
}

#[test]
fn an_open_job_is_judged_again_each_second() {
    let cases: [(&str, fn(&Place)); 6] = [
        ("over", |p| p.w.alive.set(false)), ("paused", |p| p.w.state.set("paused")), ("not trusted", |p| p.w.trusted.set(false)),
        ("in this project", |p| *lock(&p.app.rules) = Rules::default()),
        ("could not read", |p| { let mut v = record(ID); v["repo"] = json!("/other"); p.file(ID, &v) }),
        ("could not read", |p| fs::write(p.jobs.join(format!("{ID}.json")), "{").unwrap()),
    ];
    for (why, f) in cases {
        let p = place();
        p.job(ID);
        p.round();
        assert_eq!(p.done(ID, 1, "see", json!({"app": "Notes"}))["ok"], true);
        // the engine adds the agent's process, and a lock of the screen is the gate's matter
        let mut v = record(ID);
        v["tester"] = json!([5, 6]);
        p.file(ID, &v);
        p.w.locked.set(true);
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
        *lock(&p.app.rules) = rules(&p.w.repo);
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
    assert_eq!(stop_with(&p.desk, &p.app, None), Ok(1));
    p.round();
    let a = p.done(ID, 3, "see", json!({"app": "Notes"}));
    assert!(a["stop"] == true && text(&a).contains("pressed Stop"), "{a}");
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
    // a run of this app in a trusted repo, and one it did not start
    let repo = p.app.state.with_file_name("repo");
    let (mine, theirs) = (repo.join(".practorum/run-1"), repo.join(".practorum/run-2"));
    [&mine, &theirs].iter().for_each(|d| fs::create_dir_all(d).unwrap());
    fs::write(p.app.state.join("own-runs.txt"), format!("{}\n{}\n", mine.canonicalize().unwrap().display(), repo.canonicalize().unwrap().display())).unwrap();
    let real = repo.canonicalize().unwrap();
    assert_eq!(here.own_run(mine.to_str().unwrap()), Some(real.clone()));
    for no in [theirs.to_str().unwrap(), repo.to_str().unwrap(), "", "/nowhere/.practorum/run-1"] {
        assert_eq!(here.own_run(no), None, "{no}");
    }
    assert_eq!((here.real(repo.to_str().unwrap()), here.real("")), (Some(real.clone()), None));
    assert!(here.trusted(&real));
    crate::permissions::set_trust_in(&p.app.state, repo.to_str().unwrap(), Some(false)).unwrap();
    assert!(!here.trusted(&real));
    assert_eq!(here.run_state(mine.to_str().unwrap()), "failed", "no engine");
    assert!(here.about().is_some() && Here(&p.app, None).about().is_none());
}
