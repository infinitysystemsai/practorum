// What lets a job start the app its run built, what of that reaches its record, and the end of it. Nothing starts here: the host is
// a fake, and its programs are numbers.
use std::sync::atomic::{AtomicBool, AtomicI32};

use super::*;
use crate::desk::built::{End, Files, For, Host, Plan, Started};
use crate::desk::own::Proc;
use crate::desk::programs::Programs;

/// What the fake was asked to start.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    pid: i32,
    job: String,
    worktree: PathBuf,
    ports: Vec<(String, u16)>,
    args: Vec<String>,
}

#[derive(Default)]
struct Fake {
    next: AtomicI32,
    asked: Mutex<Vec<Asked>>,
    /// Each program that lives: its pid and its file.
    lives: Arc<Mutex<BTreeMap<i32, PathBuf>>>,
    installed: AtomicBool,
    swept: AtomicBool,
}

struct Program(i32, Arc<Mutex<BTreeMap<i32, PathBuf>>>);

impl Started for Program {
    fn pid(&self) -> i32 { self.0 }
    fn started(&self) -> u64 { 7 }
    fn mine(&self, pid: i32) -> bool { pid == self.0 && lock(&self.1).contains_key(&pid) }
    fn end(&mut self) -> End {
        lock(&self.1).remove(&self.0);
        End::Gone
    }
}

impl Files for Fake {
    fn real(&self, p: &Path) -> Option<PathBuf> { p.canonicalize().ok() }
    fn is_dir(&self, p: &Path) -> bool { p.is_dir() }
    fn can_run(&self, p: &Path) -> bool { p.is_file() }
    fn main_of(&self, _: &Path) -> Option<String> { Some("Shop".into()) }
    fn id_of(&self, _: &Path) -> Option<String> { Some("com.example.shop".into()) }
    fn which(&self, _: &str) -> Option<PathBuf> { None }
    fn library(&self) -> Option<PathBuf> { None }
    fn bundle(&self, _: &Path, _: &Path) -> Result<Option<PathBuf>, String> { Ok(None) }
}

struct Shared(Arc<Fake>);

impl Host for Shared {
    fn files(&self) -> &dyn Files { &*self.0 }
    fn start(&self, f: For, plan: &Plan) -> Result<Box<dyn Started>, String> {
        assert_eq!(f.hides, Some(false));
        let pid = 300 + self.0.next.fetch_add(1, Ordering::SeqCst);
        lock(&self.0.asked).push(Asked { pid, job: f.job.into(), worktree: f.worktree.into(), ports: f.ports.to_vec(), args: plan.args.clone() });
        lock(&self.0.lives).insert(pid, plan.program.clone());
        Ok(Box::new(Program(pid, self.0.lives.clone())))
    }
    fn proc_of(&self, pid: i32, mine: &dyn Fn(i32) -> bool) -> Option<Proc> {
        let mine = mine(pid);   // it asks `Program::mine`, which takes the same lock
        let program = lock(&self.0.lives).get(&pid).cloned();
        program.map(|p| Proc { pid, started: 7, program: Some(p), script: None, mine })
    }
    fn told_id(&self, _: i32) -> String { String::new() }
    fn installed(&self, _: &str, _: &Path, _: &Path) -> bool { self.0.installed.load(Ordering::SeqCst) }
    fn copies(&self, state: &Path, job: &str) -> PathBuf { state.join("built").join(job) }
    fn sweep(&self, _: &Path) { self.0.swept.store(true, Ordering::SeqCst) }
}

struct Built {
    p: Place,
    host: Arc<Fake>,
    space: PathBuf,
}

/// A run with the worktree of one task, in which `build/Shop.app` was built.
fn built() -> Built {
    built_on(System::Mac)
}
fn built_on(sys: System) -> Built {
    let mut p = place();
    let host = Arc::new(Fake::default());
    let mut app = App::new(sys, p.app.root.clone(), p.app.state.clone());
    app.programs = Arc::new(Programs::with(sys, &p.app.state, Some(Box::new(Shared(host.clone())))));
    app.rules.with(|l| l.rules = rules(&p.w.repo));
    p.app = Arc::new(app);
    p.desk = Arc::new(Desk::new(sys, p.d.clone(), p.app.clone()));
    p.w.sys = sys;
    let space = p.w.repo.join(".practorum/run-1");
    let app = space.join("worktrees/t1/build/Shop.app/Contents/MacOS");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("Shop"), "").unwrap();
    Built { p, host, space }
}

impl Built {
    fn worktree(&self) -> PathBuf {
        self.space.join("worktrees/t1")
    }
    fn record(&self, id: &str) -> Value {
        let mut v = record(id);
        (v["space"], v["repo"], v["worktree"], v["hides"]) = (json!(self.space), json!(self.p.w.repo), json!(self.worktree()), json!(false));
        v
    }
    /// A job opens with this record; what the engine reads of it.
    fn opens(&self, id: &str, v: &Value) -> Value {
        self.p.job(id);
        self.p.file(id, v);
        self.p.round();
        // for Windows the time of a request is that of its file, which Linux and Windows take from a clock that is up to a tick behind
        std::thread::sleep(Duration::from_millis(20));
        self.p.says(id)
    }
    /// The request until its answer. The start is in a thread of its own, and the fake clock of nobody runs here.
    fn answer(&self, id: &str, n: u32, tool: &str, args: Value) -> Value {
        self.p.ask(id, n, tool, args);
        let mut open = self.p.work();
        let end = Instant::now() + Duration::from_secs(20);
        while !open.is_empty() {
            assert!(Instant::now() < end, "no answer to {tool}");
            std::thread::sleep(Duration::from_millis(5));
            // the first window of each program that runs
            let all: Vec<AppId> = lock(&self.host.lives).keys().map(|pid| shop(*pid)).collect();
            self.p.d.set_shown(&all);
            work(&self.p.desk, &self.p.app, &mut open);
        }
        self.p.answer(id, n).unwrap()
    }
    fn starts(&self, id: &str, n: u32) -> Value {
        self.answer(id, n, "start_built_app", json!({"program": "build/Shop.app", "folder": "", "args": ["--key", "s3cret"]}))
    }
    fn lives(&self) -> Vec<i32> {
        lock(&self.host.lives).keys().copied().collect()
    }
    fn all_end(&self, why: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.lives().is_empty() {
            assert!(Instant::now() < end, "{why}: a program lives on");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn shop(pid: i32) -> AppId {
    AppId { name: "Shop".into(), id: String::new(), pid, started: 7 }
}

/// Its window has a button that sends.
fn shows_shop(b: &Built) {
    let send = Control { id: "9-1".into(), role: "AXButton".into(), name: "Send to Ana".into(), secure: false, can_press: true, frame: [0.0; 4] };
    b.p.d.set_seen(&shop(0), Seen { jpeg: vec![7, 7], scale: 1.0, controls: vec![send], covered: false, left_out: false, no_page: false, no_picture: None });
}

#[test]
fn a_run_starts_what_it_built_uses_it_and_keeps_a_picture_and_the_log_holds_no_text() {
    let b = built();
    shows_shop(&b);
    let mut v = b.record(ID);
    v["ports"] = json!({"PRACTORUM_PORT_WEB": "4100", "PATH": "1", "PRACTORUM_PORT_X=1": "2", "PRACTORUM_PORT_BAD": "70000", "PRACTORUM_PORT_": "3", "PRACTORUM_PORT_ZERO": "0"});
    let says = b.opens(ID, &v);
    assert_eq!((&says["ok"], &says["start"], &says["start_why"]), (&json!(true), &json!(true), &Value::Null), "{says}");
    let a = b.starts(ID, 1);
    assert!(a["ok"] == true && text(&a).contains("“Shop”") && text(&a).contains(&format!("{ID}/desk/out/1.log")), "{a}");
    let asked = lock(&b.host.asked).clone();
    assert_eq!(asked, [Asked { pid: 300, job: ID.into(), worktree: b.worktree(), ports: vec![("PRACTORUM_PORT_WEB".into(), 4100)], args: vec!["--key".into(), "s3cret".into()] }]);
    assert!(b.p.jobs.join(ID).join("desk/out/1.log").is_file());
    for (n, tool, args) in [(2, "see", json!({"app": "Shop"})), (3, "press", json!({"id": "9-1"})), (4, "keep_picture", json!({"scenario": 2, "note": "the basket"})),
                            (5, "see", json!({"app": "Notes"})), (6, "press", json!({"id": "1-1"}))] {
        let a = b.answer(ID, n, tool, args);
        assert_eq!(a["ok"], true, "{tool}: {a}");
    }
    assert!(text(&b.answer(ID, 7, "keep_picture", json!({"scenario": 2, "note": "their notes"}))).contains("is not an app that this run built"));
    // practorum/desk_job.py `used` reads these lines (tests/test_desk_job.py has the same)
    assert_eq!(b.p.lines(ID), [
        json!({"kind": "look", "app": "Shop", "own": true, "private": false}),
        json!({"kind": "act", "app": "Shop", "own": true, "private": false, "act": "press", "result": "done"}),
        json!({"kind": "picture", "n": 1, "scenario": 2, "note": "the basket", "app": "Shop"}),
        json!({"kind": "look", "app": "Notes", "own": false, "private": true}),
        json!({"kind": "act", "app": "Notes", "own": false, "private": true, "act": "press", "result": "done"}),
        json!({"kind": "refused"}),
    ]);
    let all: String = fs::read_dir(&b.p.jobs).unwrap().filter_map(|f| fs::read_to_string(f.unwrap().path()).ok()).collect();
    assert!(!all.contains("s3cret") && !all.contains("Ana"), "{all}");
}

#[test]
fn the_same_app_of_the_user_keeps_the_question_and_no_picture() {
    let b = built();
    shows_shop(&b);
    b.host.installed.store(true, Ordering::SeqCst);
    b.opens(ID, &b.record(ID));
    assert_eq!(b.starts(ID, 1)["ok"], true);
    assert_eq!(b.answer(ID, 2, "see", json!({"app": "Shop"}))["ok"], true);
    assert!(text(&b.answer(ID, 3, "press", json!({"id": "9-1"}))).starts_with("Skipped (s1)"));
    assert_eq!(*b.p.lines(ID).last().unwrap(), json!({"kind": "skipped", "n": 1, "app": "Shop", "own": true, "private": true, "act": "press", "why": "this may send, delete or pay for something"}));
    assert_eq!(b.answer(ID, 4, "keep_picture", json!({"scenario": 1, "note": ""}))["ok"], false);
    assert!(!b.p.jobs.join(format!("{ID}.pictures")).exists());
}

#[test]
fn a_record_that_lies_or_does_not_say_gets_no_start_and_the_rest_goes_on() {
    let cases: [(&str, fn(&Built, &mut Value)); 9] = [
        ("not where Practorum made it", |b, v| v["worktree"] = json!(b.p.w.repo)),
        ("not where Practorum made it", |b, v| v["worktree"] = json!(b.space)),
        ("not where Practorum made it", |b, v| v["worktree"] = json!(b.space.join("worktrees"))),
        ("not where Practorum made it", |b, v| v["worktree"] = json!(b.worktree().join("build"))),
        ("not where Practorum made it", |b, v| v["worktree"] = json!(b.space.join("worktrees/none"))),
        ("not where Practorum made it", |b, v| {   // a link among the worktrees
            let link = b.space.join("worktrees/t2");
            std::os::unix::fs::symlink(&b.p.w.repo, &link).unwrap();
            v["worktree"] = json!(link);
        }),
        ("hides a secret", |_, v| v["hides"] = json!(true)),
        ("not known whether", |_, v| _ = v.as_object_mut().unwrap().remove("hides")),
        // the engine says no, the list of the user says yes
        ("hides a secret", |b, _| fs::write(b.p.app.state.join("run-secrets.json"), json!({"secrets": [{"name": "K", "kinds": ["build"], "repos": ["*"], "hidden": ["x"]}]}).to_string()).unwrap()),
    ];
    for (i, (why, f)) in cases.into_iter().enumerate() {
        let b = built();
        let mut v = b.record(ID);
        f(&b, &mut v);
        let says = b.opens(ID, &v);
        assert_eq!((&says["ok"], &says["start"]), (&json!(true), &json!(false)), "{i}: {says}");
        assert!(says["start_why"].as_str().unwrap().contains(why), "{i}: {says}");
        // the agent asks all the same
        let a = b.starts(ID, 1);
        assert!(a["ok"] == false && text(&a).contains(why), "{i}: {a}");
        assert!(lock(&b.host.asked).is_empty());
        assert_eq!(b.answer(ID, 2, "see", json!({"app": "Notes"}))["ok"], true, "{i}");
    }
}

#[test]
fn a_system_or_a_switch_that_does_not_allow_it_refuses_the_request_too() {
    let on = |b: &Built| b.p.app.rules.with(|l| l.rules.projects.values_mut().for_each(|p| p.windows_programs = true));
    for (sys, switch, kind, may) in [(System::X11, true, "run", false), (System::Wayland, true, "run", false), (System::Windows, false, "run", false), (System::Windows, true, "run", true),
                                     (System::Mac, false, "task", false)] {
        let b = built_on(sys);
        if switch { on(&b) }
        let mut v = b.record(ID);
        if kind == "task" {
            (v["kind"], v["automation"], v["brief_sha"]) = (json!("task"), json!("a"), json!("s"));
            let auto = Auto { apps: vec![("Notes".into(), "com.apple.Notes".into())], nobody: None, tied: Some(tied()) };
            b.p.app.rules.with(|l| l.rules.automations = [("a".to_string(), auto)].into());
        }
        let says = b.opens(ID, &v);
        assert_eq!(says["ok"], true, "{sys:?} {kind}: {says}");
        assert_eq!(says["start"], if kind == "task" { Value::Null } else { json!(may) }, "{sys:?}: {says}");
        if may { continue }
        for (n, tool, args) in [(1, "start_built_app", json!({"program": "build/Shop.app", "folder": "", "args": []})), (2, "keep_picture", json!({"scenario": 1, "note": ""}))] {
            assert_eq!(b.answer(ID, n, tool, args)["ok"], false, "{sys:?} {kind} {tool}");
        }
        assert!(lock(&b.host.asked).is_empty());
    }
}

#[test]
fn a_qa_pass_gets_what_was_built_and_no_app_of_the_user() {
    let b = built();
    shows_shop(&b);
    let mut v = b.record(ID);
    (v["kind"], v["token"], v["space"]) = (json!("qa"), json!("t"), json!(""));
    // the worktree that this app gave the pass, whatever the record says
    b.p.app.pass_starts("t", &b.p.w.repo, &b.worktree().join("build"), false);
    let says = b.opens(ID, &v);
    assert_eq!((&says["ok"], &says["apps"], &says["start"]), (&json!(true), &json!([]), &json!(false)), "{says}");
    b.p.app.pass_starts("t", &b.p.w.repo, &b.worktree(), false);
    v["id"] = json!(OTHER);
    let says = b.opens(OTHER, &v);
    assert_eq!((&says["ok"], &says["apps"], &says["start"]), (&json!(true), &json!([]), &json!(true)), "{says}");
    assert_eq!(b.starts(OTHER, 1)["ok"], true);
    assert_eq!(b.answer(OTHER, 2, "see", json!({"app": "Shop"}))["ok"], true);
    assert_eq!(b.answer(OTHER, 3, "see", json!({"app": "Notes"}))["ok"], false, "Notes is on the list of the project");
}

#[test]
fn whatever_ends_the_job_ends_what_it_started_and_nothing_of_another_job() {
    let cases: [(&str, fn(&Built)); 7] = [
        ("the engine closes the job", |b| { fs::remove_file(b.p.jobs.join(format!("{ID}.json"))).unwrap(); b.p.round() }),
        ("the engine was killed", |b| { let v = b.p.says(OTHER); assert_eq!(v["ok"], true); b.p.w.alive.set(false); b.p.round() }),
        ("the run was paused", |b| { b.p.w.state.set("paused"); b.p.round() }),
        ("the switch of the testers", |b| { b.p.app.rules.with(|l| l.rules.projects.values_mut().for_each(|p| p.testers = false)); b.p.round() }),
        ("Stop", |b| _ = stop_with(&b.p.desk, &b.p.app, None)),
        ("Stop for this job", |b| assert!(stop_job_with(&b.p.desk, &b.p.app, ID))),
        ("Practorum quits", |b| b.p.app.programs.quit()),
    ];
    for (why, f) in cases {
        let b = built();
        for id in [ID, OTHER] {
            b.opens(id, &b.record(id));
            assert_eq!(b.starts(id, 1)["ok"], true);
        }
        assert_eq!(b.lives(), [300, 301]);
        f(&b);
        if ["the engine closes the job", "Stop for this job"].contains(&why) {
            let end = Instant::now() + Duration::from_secs(20);
            while b.lives().contains(&300) {
                assert!(Instant::now() < end, "{why}");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(b.lives(), [301], "{why}");
        } else {
            b.all_end(why);
        }
        // nothing starts for it any more
        assert!(!b.p.app.programs.runs.mine(ID, 300));
        if why != "the engine closes the job" {
            b.p.w.alive.set(true);
            assert_eq!(b.starts(ID, 2)["ok"], false, "{why}");
        }
        assert!(!b.lives().contains(&302), "{why}");
    }
}

#[test]
fn what_an_app_that_was_killed_left_running_ends_at_the_next_start() {
    let b = built();
    // the threads run until the tests end
    let (app, desk): (&'static Arc<App>, &'static Arc<Desk>) = (Box::leak(Box::new(b.p.app.clone())), Box::leak(Box::new(b.p.desk.clone())));
    super::super::super::threads(app, Some(desk), World_::default());
    let end = Instant::now() + Duration::from_secs(20);
    while !b.host.swept.load(Ordering::SeqCst) {
        assert!(Instant::now() < end, "nothing was swept");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_switch_for_windows_programs_ends_them_when_it_goes_off() {
    let b = built_on(System::Windows);
    let switch = |on: bool| b.p.app.rules.with(|l| l.rules.projects.values_mut().for_each(|p| p.windows_programs = on));
    switch(true);
    b.opens(ID, &b.record(ID));
    // a plain program: Windows has no app folders
    let exe = b.worktree().join("Shop.exe");
    fs::write(&exe, "").unwrap();
    let a = b.answer(ID, 1, "start_built_app", json!({"program": "Shop.exe", "folder": "", "args": []}));
    assert!(a["ok"] == true && b.lives() == [300], "{a}");
    switch(false);
    assert_eq!(b.answer(ID, 2, "see", json!({"app": "Shop"}))["ok"], false, "at once");
    b.p.round();
    b.all_end("the switch");
    assert_eq!(b.p.says(ID)["ok"], true, "its listed apps stay");
}

#[test]
fn nobody_but_its_tester_uses_what_a_job_started() {
    let b = built();
    for id in [ID, OTHER] {
        b.opens(id, &b.record(id));
        assert_eq!(b.starts(id, 1)["ok"], true);
    }
    use crate::desk::own::Own as Is;
    let own = |o: Owner, pid: i32| b.p.app.own_app(&o, &shop(pid));
    assert_eq!((own(Owner::Job(ID.into()), 300), own(Owner::Job(OTHER.into()), 301)), (Ok(Is::Yes), Ok(Is::Yes)));
    for o in [Owner::Job(OTHER.into()), Owner::Chat("ab12".into())] {
        assert!(own(o, 300).unwrap_err().contains("only its tester"));
    }
    assert_eq!((own(Owner::Job(ID.into()), 100), own(Owner::Chat("ab12".into()), 100)), (Ok(Is::No), Ok(Is::No)), "any other program");
    // its number went to another process, or its program did not stay in the worktree
    assert!(b.p.app.own_app(&Owner::Job(ID.into()), &AppId { started: 8, ..shop(300) }).is_err());
    lock(&b.host.lives).insert(300, "/bin/sh".into());
    assert_eq!(own(Owner::Job(ID.into()), 300), Ok(Is::No));
}

#[test]
fn a_picture_goes_into_a_new_file_that_no_agent_reaches() {
    let b = built();
    b.opens(ID, &b.record(ID));
    let keep = |n: u8| b.p.app.job_keeps(ID, "Shop", n, "x", &[n]);
    let dir = b.p.jobs.join(format!("{ID}.pictures"));
    for n in 1..=10 {
        assert_eq!(keep(n), Ok(n));
    }
    assert!(keep(11).unwrap_err().contains("10 pictures are kept already"));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 10);
    assert_eq!(b.p.lines(ID).iter().filter(|l| l["kind"] == "picture").count(), 10);
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(dir.join("1.jpg")).unwrap().permissions()) & 0o777, 0o600);
    // a file or a link that is there already is not written through, and a link for the folder is not followed
    fs::remove_dir_all(&dir).unwrap();
    fs::create_dir(&dir).unwrap();
    let out = b.p.jobs.with_file_name("out.jpg");
    fs::write(&out, "mine").unwrap();
    std::os::unix::fs::symlink(&out, dir.join("1.jpg")).unwrap();
    assert_eq!(keep(1), Ok(2));
    assert_eq!(fs::read_to_string(&out).unwrap(), "mine");
    fs::remove_dir_all(&dir).unwrap();
    let elsewhere = b.p.jobs.with_file_name("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
    assert!(keep(1).is_err() && fs::read_dir(&elsewhere).unwrap().count() == 0);
    // the engine closed the job: nothing comes back
    fs::remove_file(&dir).unwrap();
    fs::remove_file(b.p.jobs.join(format!("{ID}.json"))).unwrap();
    assert!(keep(1).is_err() && !dir.exists());
}

#[test]
fn a_job_starts_so_many_programs_and_the_folder_for_what_they_print_is_no_link() {
    let b = built();
    b.opens(ID, &b.record(ID));
    let out = b.p.jobs.join(ID).join("desk/out");
    let elsewhere = b.p.jobs.with_file_name("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &out).unwrap();
    assert!(b.starts(ID, 1)["ok"] == false && fs::read_dir(&elsewhere).unwrap().count() == 0);
    fs::remove_file(&out).unwrap();
    fs::create_dir(&out).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("x"), out.join("1.log")).unwrap();
    let a = b.starts(ID, 2);
    assert!(text(&a).contains("/out/2.log") && !elsewhere.join("x").exists(), "{a}");
    (3..=200).for_each(|n| fs::write(out.join(format!("{n}.log")), "").unwrap());
    assert!(text(&b.starts(ID, 3)).contains("Too many programs"));
}
