use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use super::super::own::{own, Own};
use super::*;

// ---------- what may be started ----------

/// Made-up files: a path is what it leads to. A folder ends in "/", a file that can run in "*".
struct Disk(Vec<(&'static str, &'static str)>);

const WT: &str = "/r/.practorum/run-1/wt";

fn disk() -> Disk {
    Disk(vec![
        ("/link-to-wt", "/r/.practorum/run-1/wt/"), (WT, "/r/.practorum/run-1/wt/"), ("/r/.practorum/run-1/wt/app", "/r/.practorum/run-1/wt/app/"),
        ("/r/.practorum/run-1/wt/app/my", "/r/.practorum/run-1/wt/app/my*"), ("/r/.practorum/run-1/wt/my", "/r/.practorum/run-1/wt/my*"),
        ("/r/.practorum/run-1/wt/out", "/r/"), ("/r/.practorum/run-1/wt/out/my", "/r/my*"), ("/r/.practorum/run-1/wt/leads-out", "/r/my*"),
        ("/r/.practorum/run-1/wt/../my", "/r/.practorum/run-1/my*"), ("/r/.practorum/run-1/wt/..", "/r/.practorum/run-1/"),
        ("/r/.practorum/run-1/wt-2/my", "/r/.practorum/run-1/wt-2/my*"), ("/r/.practorum/run-1/wt-2", "/r/.practorum/run-1/wt-2/"),
        ("/r/.practorum/run-1/wt/text", "/r/.practorum/run-1/wt/text"),
        ("/r/.practorum/run-1/wt/main.py", "/r/.practorum/run-1/wt/main.py"), ("/r/.practorum/run-1/wt/app/main.py", "/r/.practorum/run-1/wt/app/main.py"),
        ("/r/.practorum/run-1/wt/a.jar", "/r/.practorum/run-1/wt/a.jar"), ("/r/.practorum/run-1/wt/out.py", "/r/x.py"), ("/r/x.py", "/r/x.py"),
        ("/r/.practorum/run-1/wt/index.html", "/r/.practorum/run-1/wt/index.html"), ("/r/.practorum/run-1/wt/.", "/r/.practorum/run-1/wt/"),
        ("/r/.practorum/run-1/wt/.venv/bin", "/r/.practorum/run-1/wt/.venv/bin/"), ("/r/.practorum/run-1/wt/.venv/bin/python", "/opt/py/bin/python3.13*"),
        ("/r/.practorum/run-1/wt/My.app", "/r/.practorum/run-1/wt/My.app/"), ("/r/.practorum/run-1/wt/My.app/Contents/MacOS/my", "/r/.practorum/run-1/wt/My.app/Contents/MacOS/my*"),
        ("/r/.practorum/run-1/wt/Up.app", "/r/.practorum/run-1/wt/Up.app/"), ("/r/.practorum/run-1/wt/Up.app/Contents/MacOS/../../../my", "/r/.practorum/run-1/wt/my*"),
        ("/r/.practorum/run-1/wt/None.app", "/r/.practorum/run-1/wt/None.app/"), ("/r/.practorum/run-1/wt/Gone.app", "/r/.practorum/run-1/wt/Gone.app/"),
        ("/usr/bin", "/usr/bin/"), ("/usr/bin/python3", "/usr/bin/python3*"), ("/usr/bin/java", "/usr/bin/java*"), ("/usr/bin/node", "/usr/bin/node*"),
        ("/bin/sh", "/bin/sh*"), ("/usr/bin/open", "/usr/bin/open*"), ("/usr/bin/osascript", "/usr/bin/osascript*"),
        ("/Applications/Web.app/Contents/MacOS/Web", "/Applications/Web.app/Contents/MacOS/Web*"), ("/Applications/Web.app", "/Applications/Web.app/"),
        ("/Applications/Code.app/Contents/MacOS/Electron", "/Applications/Code.app/Contents/MacOS/Electron*"),
        ("/store/node_modules/electron/dist/Electron.app/Contents/MacOS", "/store/node_modules/electron/dist/Electron.app/Contents/MacOS/"),
        (ELECTRON, "/store/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron*"),
        ("/u/Library/Python/3.9/bin", "/u/Library/Python/3.9/bin/"), ("/u/Library/Python/3.9/bin/python3", "/u/Library/Python/3.9/bin/python3*"),
        ("/r/.practorum/run-1/wt/.venv-user/bin", "/r/.practorum/run-1/wt/.venv-user/bin/"), ("/r/.practorum/run-1/wt/.venv-user/bin/python", "/u/Library/Python/3.9/bin/python3*"),
    ])
}

const ELECTRON: &str = "/store/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron";

impl Disk {
    fn is(&self, p: &Path, end: char) -> bool {
        self.0.iter().any(|(_, to)| to.strip_suffix(end).is_some_and(|t| Path::new(t) == p))
    }
}

impl Files for Disk {
    fn real(&self, p: &Path) -> Option<PathBuf> {
        let p = p.to_str().unwrap();   // as text: a path ending in "/." is the same Path without it
        self.0.iter().find(|(at, _)| *at == p.trim_end_matches('/')).map(|(_, to)| PathBuf::from(to.trim_end_matches(['/', '*'])))
    }
    fn is_dir(&self, p: &Path) -> bool { self.is(p, '/') }
    fn can_run(&self, p: &Path) -> bool { self.is(p, '*') }
    fn main_of(&self, app: &Path) -> Option<String> {
        Some(match app.file_name()?.to_str()? { "My.app" => "my", "Up.app" => "../../../my", "Gone.app" => "gone", _ => return None }.into())
    }
    fn id_of(&self, _: &Path) -> Option<String> { None }
    fn which(&self, name: &str) -> Option<PathBuf> {
        ["python3", "java", "node", "open"].contains(&name).then(|| Path::new("/usr/bin").join(name))
    }
    fn library(&self) -> Option<PathBuf> { Some("/u/Library".into()) }
    fn bundle(&self, _: &Path, _: &Path) -> Result<Option<PathBuf>, String> { Ok(None) }
}

fn ask(program: &str, folder: &str, args: &[&str]) -> Result<Plan, String> {
    let a = Ask { program: program.into(), folder: folder.into(), args: args.iter().map(|a| a.to_string()).collect() };
    plan(System::Mac, &a, Path::new(WT), &disk())
}

#[track_caller]
fn refused(program: &str, folder: &str, args: &[&str], why: &str) {
    let e = ask(program, folder, args).expect_err(program);
    assert!(e.contains(why), "{program} {folder} {args:?}: {e}");
}

#[test]
fn an_interpreter_in_the_users_library_is_refused_with_why() {
    // a --user Python, an IDE's JDK, node of fnm: the started program may not read the user's Library, so it would not run
    refused("/u/Library/Python/3.9/bin/python3", "", &["main.py"], "is in your Library folder");
    refused(".venv-user/bin/python", "", &["main.py"], "is in your Library folder");
    assert!(ask("/usr/bin/python3", "", &["main.py"]).is_ok());
}

#[test]
fn an_app_with_parts_the_system_keeps_and_starts_later_is_refused_with_why() {
    // what the bundle holds is the disk's to tell (mac/built.rs kept, tested on a real disk there); here: that plan asks and refuses
    for program in ["My.app", "My.app/Contents/MacOS/my"] {
        let a = Ask { program: program.into(), folder: "".into(), args: vec![] };
        let e = plan(System::Mac, &a, Path::new(WT), &Keeps(disk())).expect_err(program);
        assert_eq!(e, kept_why(program, "My.app/Contents/PlugIns"));
        assert!(e.contains("which the system would keep") && e.contains("Build it without"), "{e}");
        // a Mac matter: Windows starts only an .exe (Task 8), and never asks the disk about a bundle
        let e = plan(System::Windows, &a, Path::new(WT), &Keeps(disk())).unwrap_err();
        assert!(!e.contains("which the system would keep"), "{program}: {e}");
        assert!(ask(program, "", &[]).is_ok(), "a plain app still starts");
    }
}

/// The made-up disk, on which the app in the worktree holds an extension.
struct Keeps(Disk);

impl Files for Keeps {
    fn real(&self, p: &Path) -> Option<PathBuf> { self.0.real(p) }
    fn is_dir(&self, p: &Path) -> bool { self.0.is_dir(p) }
    fn can_run(&self, p: &Path) -> bool { self.0.can_run(p) }
    fn main_of(&self, app: &Path) -> Option<String> { self.0.main_of(app) }
    fn id_of(&self, app: &Path) -> Option<String> { self.0.id_of(app) }
    fn which(&self, name: &str) -> Option<PathBuf> { self.0.which(name) }
    fn library(&self) -> Option<PathBuf> { self.0.library() }
    fn bundle(&self, program: &Path, wt: &Path) -> Result<Option<PathBuf>, String> {
        assert_eq!(wt, Path::new(WT));
        if program.starts_with(Path::new(WT).join("My.app")) { Err("My.app/Contents/PlugIns".into()) } else { Ok(None) }
    }
}

#[test]
fn a_program_of_the_worktree_starts_by_its_real_path() {
    let at = |p: &str| Path::new(WT).join(p);
    for (program, folder, real, there) in [("my", "", "my", ""), ("my", "app", "app/my", "app"), ("app/my", "", "app/my", ""), ("/r/.practorum/run-1/wt/my", "app", "my", "app"),
                                           ("My.app", "", "My.app/Contents/MacOS/my", "")] {
        let p = ask(program, folder, &["--x", "/etc/hosts"]).unwrap();
        assert_eq!((p.program, p.folder, p.script), (at(real), Path::new(WT).join(there), None), "{program}");
        assert_eq!(p.args, ["--x", "/etc/hosts"]);   // its own arguments are its own matter: the sandbox holds it
    }
    let a = Ask { program: "my".into(), folder: "".into(), args: vec![] };
    assert_eq!(plan(System::Mac, &a, Path::new("/link-to-wt"), &disk()).unwrap().program, at("my"), "the real worktree counts");
}

#[test]
fn what_is_outside_the_worktree_or_no_program_is_refused() {
    let outside = "is not in the worktree of this run";
    for p in ["../my", "/r/.practorum/run-1/wt-2/my", "out/my", "leads-out", "/bin/sh", "/Applications/Web.app", "/Applications/Web.app/Contents/MacOS/Web", "open", "/usr/bin/osascript"] {
        refused(p, "", &["index.html"], outside);
    }
    for f in ["..", "out", "/r/.practorum/run-1/wt-2"] {
        refused("my", f, &[], outside);
    }
    refused("my", "none", &[], "is not there");
    refused("my", "text", &[], "is not a folder");
    refused("none", "", &[], "is not there");
    refused("sh", "", &[], "is not there");
    refused("app", "", &[], "is a folder, not a program");
    refused("text", "", &[], "is not a file that can be run");
    for p in ["", " "] {
        refused(p, "", &[], "Say which program");
    }
    for (p, f, a) in [("my\0", "", "a"), ("my", "app\0", "a"), ("my", "", "a\0b")] {
        refused(p, f, &[a], "null character");
    }
    let a = Ask { program: "my".into(), folder: "".into(), args: vec![] };
    assert!(plan(System::Mac, &a, Path::new("/none"), &disk()).unwrap_err().contains("worktree of this run is not there"));
    for sys in [System::X11, System::Wayland] {
        assert!(plan(sys, &a, Path::new(WT), &disk()).unwrap_err().contains("Linux"));
    }
}

#[test]
fn the_program_file_of_an_app_folder_is_in_it() {
    refused("Up.app", "", &[], "is not in it");
    refused("None.app", "", &[], "names no program file");
    refused("Gone.app", "", &[], "is not there");
}

#[test]
fn an_interpreter_runs_a_file_of_the_worktree_and_nothing_else() {
    let script = |p: &str| Some(Path::new(WT).join(p));
    for (program, folder, args, real, runs) in [
        ("python3", "", &["main.py", "-c", "x"][..], "/usr/bin/python3", "main.py"),
        ("python3", "app", &["main.py"], "/usr/bin/python3", "app/main.py"),
        ("/usr/bin/node", "", &["app/main.py"], "/usr/bin/node", "app/main.py"),
        ("java", "", &["-jar", "a.jar", "x"], "/usr/bin/java", "a.jar"),
        (ELECTRON, "", &["."], ELECTRON, ""),
        (ELECTRON, "", &["main.py"], ELECTRON, "main.py"),
        (".venv/bin/python", "", &["main.py"], "/r/.practorum/run-1/wt/.venv/bin/python", "main.py"),   // as it was given: else it has no packages
    ] {
        let p = ask(program, folder, args).unwrap_or_else(|e| panic!("{program} {args:?}: {e}"));
        assert_eq!((p.program.to_str().unwrap(), &p.script), (real, &script(runs)), "{program} {args:?}");
        let at = usize::from(program == "java");
        assert_eq!(Path::new(&p.args[at]), script(runs).unwrap(), "it gets the path that was checked");
        assert_eq!(p.args.len(), args.len());
    }
    for args in [&["-c", "main.py"][..], &["-m", "main.py"], &["-", "main.py"], &["-u", "main.py"], &[], &[""]] {
        refused("python3", "", args, "as the first argument");
        refused("node", "", args, "as the first argument");
    }
    for args in [&["main.py"][..], &["-cp", "a.jar"], &["-jar"], &["-jar", "-x", "a.jar"]] {
        refused("java", "", args, "right after -jar");
    }
    for s in ["/r/x.py", "out.py"] {
        refused("python3", "", &[s, "main.py"], "is not in the worktree");
    }
    refused("python3", "", &["none.py"], "is not there");
    refused("python3", "", &["app"], "is a folder");
    refused("/Applications/Code.app/Contents/MacOS/Electron", "", &["."], "is not in the worktree");
}

#[test]
fn versions_and_endings_are_no_part_of_an_interpreters_name() {
    for p in ["/a/python3.13", "/a/Python", "/a/node-22", "/a/node.exe", "/a/pythonw.exe", "/a/java"] {
        assert!(takes_a_script(Path::new(p)), "{p}");
    }
    for p in ["/a/sh", "/a/bash", "/a/env", "/a/open", "/a/pythonista", "/a/Electron", "/a/electron/dist/Electron", "/a/npm", "/"] {
        assert!(!takes_a_script(Path::new(p)), "{p}");
    }
}

// ---------- what runs ----------

struct Fake {
    pid: i32,
    ends: Arc<AtomicUsize>,
    says: End,
    lives: bool,
}

impl Started for Fake {
    fn pid(&self) -> i32 { self.pid }
    fn started(&self) -> u64 { 5 }
    fn mine(&self, pid: i32) -> bool { self.lives && pid == self.pid || pid == self.pid + 1000 }
    fn end(&mut self) -> End {
        self.ends.fetch_add(1, SeqCst);
        self.says.clone()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.end();
    }
}

fn a_plan(name: &str) -> Plan {
    Plan { program: name.into(), script: None, folder: "/w".into(), args: vec![], bundle: None }
}

fn go(pid: i32, ends: &Arc<AtomicUsize>, says: End) -> impl FnOnce(&Plan) -> Result<Box<dyn Started>, String> {
    let f = Fake { pid, ends: ends.clone(), says, lives: true };
    move |_| Ok(Box::new(f))
}

#[test]
fn the_same_program_again_ends_the_first_one() {
    let (runs, n) = (Runs::default(), Arc::default());
    assert_eq!(runs.start("j", a_plan("/a"), &disk(), go(10, &n, End::Gone)), Ok((10, 5)));
    assert!(runs.mine("j", 10) && runs.mine("j", 1010) && !runs.mine("j", 11) && !runs.mine("k", 10), "each job has its own");
    assert_eq!(runs.start("j", a_plan("/a"), &disk(), go(11, &n, End::Gone)), Ok((11, 5)));
    assert!(!runs.mine("j", 10) && runs.mine("j", 11));
    assert!(n.load(SeqCst) >= 1);
    assert_eq!(runs.start("k", a_plan("/a"), &disk(), go(12, &n, End::Gone)), Ok((12, 5)), "another job's is another one");
    assert!(runs.mine("j", 11));
}

#[test]
fn at_most_three_at_once_and_one_that_ended_gives_its_place() {
    let (runs, n) = (Runs::default(), Arc::default());
    for (i, p) in ["/a", "/b", "/c"].iter().enumerate() {
        runs.start("j", a_plan(p), &disk(), go(10 + i as i32, &n, End::Gone)).unwrap();
    }
    assert!(runs.start("j", a_plan("/d"), &disk(), |_| panic!("it starts")).unwrap_err().contains("At most 3"));
    runs.start("j", a_plan("/b"), &disk(), go(20, &n, End::Gone)).unwrap();
    let dead = Fake { pid: 30, ends: n.clone(), says: End::Gone, lives: false };
    runs.start("j", a_plan("/c"), &disk(), move |_| Ok(Box::new(dead))).unwrap();
    runs.start("j", a_plan("/d"), &disk(), go(21, &n, End::Gone)).unwrap();
    assert!(!runs.mine("j", 1030) && runs.mine("j", 10) && runs.mine("j", 20) && runs.mine("j", 21));
}

#[test]
fn one_that_does_not_end_stays_the_jobs_and_is_told() {
    let (runs, n) = (Runs::default(), Arc::default());
    for (pid, says) in [(10, End::NotSure), (11, End::Left(vec![7]))] {
        let job = format!("j{pid}");
        runs.start(&job, a_plan("/a"), &disk(), go(pid, &n, says.clone())).unwrap();
        assert!(runs.start(&job, a_plan("/a"), &disk(), |_| panic!("it starts")).unwrap_err().contains("did not end"));
        assert!(runs.mine(&job, pid));
        runs.start(&job, a_plan("/b"), &disk(), go(pid + 50, &n, End::Gone)).unwrap();
        for _ in 0..2 {
            assert_eq!(runs.end(&job), says, "never told as gone, and tried again");
        }
        assert!(runs.mine(&job, pid) && !runs.mine(&job, pid + 50));
        assert_eq!(runs.end_every(), says);
        std::mem::take(&mut *super::super::lock(&runs.jobs));
    }
}

#[test]
fn after_the_end_nothing_runs_and_nothing_starts_also_not_what_was_starting() {
    let (runs, n) = (Arc::new(Runs::default()), Arc::default());
    runs.start("j", a_plan("/a"), &disk(), go(10, &n, End::Gone)).unwrap();
    let (other, m) = (runs.clone(), Arc::default());
    let late = go(11, &m, End::Gone);
    let r = runs.start("j", a_plan("/b"), &disk(), move |p| {
        assert_eq!(other.end_within("j", Duration::ZERO), End::NotSure);   // Stop, while it starts
        late(p)
    });
    assert_eq!(r, Err(OVER.into()));
    assert!(m.load(SeqCst) >= 1 && !runs.mine("j", 10) && !runs.mine("j", 11));
    assert_eq!(runs.start("j", a_plan("/a"), &disk(), |_| panic!("it starts")), Err(OVER.into()));
    runs.start("k", a_plan("/a"), &disk(), go(12, &n, End::Gone)).unwrap();
    assert_eq!(runs.end_every(), End::Gone);
    assert!(!runs.mine("k", 12));
}

#[test]
fn one_that_does_not_start_leaves_nothing() {
    let runs = Runs::default();
    assert_eq!(runs.start("j", a_plan("/a"), &disk(), |_| Err("why".into())), Err("why".into()));
    assert!(super::super::lock(&runs.jobs)["j"].runs.is_empty());
}

/// An app folder whose id is another one each time it is read.
struct Says(Mutex<Vec<Option<&'static str>>>);

impl Files for Says {
    fn real(&self, _: &Path) -> Option<PathBuf> { None }
    fn is_dir(&self, _: &Path) -> bool { false }
    fn can_run(&self, _: &Path) -> bool { false }
    fn main_of(&self, _: &Path) -> Option<String> { None }
    fn id_of(&self, app: &Path) -> Option<String> {
        assert_eq!(app, Path::new("/w/My.app"));
        self.0.lock().unwrap().remove(0).map(Into::into)   // a third time: it panics
    }
    fn which(&self, _: &str) -> Option<PathBuf> { None }
    fn library(&self) -> Option<PathBuf> { None }
    fn bundle(&self, _: &Path, _: &Path) -> Result<Option<PathBuf>, String> { Ok(None) }
}

#[test]
fn the_id_is_read_twice_for_a_start_and_kept_for_that_process_only() {
    const MY: &str = "/w/My.app/Contents/MacOS/my";
    let (my, used, n) = (Some("com.example.my"), Some("com.example.used"), Arc::default());
    let at = |pid, started, program: &str| Proc { pid, started, program: Some(program.into()), script: None, mine: true };
    for (said, is) in [([my, my], Own::Yes), ([used, used], Own::SameIdInstalled), ([used, my], Own::IdNotKnown), ([my, used], Own::IdNotKnown), ([None, my], Own::IdNotKnown), ([my, None], Own::IdNotKnown)] {
        let runs = Runs::default();
        runs.start("j", a_plan(MY), &Says(Mutex::new(said.into())), go(10, &n, End::Gone)).unwrap();
        let own = |job: &str, p: &Proc, told: &str| own(p, Path::new("/w"), Path::new("/s/desk-built/j"), &runs.ids(job, p, told), &|id| id == "com.example.used");
        for _ in 0..2 {
            assert_eq!(own("j", &at(10, 5, MY), ""), is, "{said:?}");
        }
        // what it started, the same number used again, another program in the same process, another job
        for (job, p) in [("j", at(1010, 5, MY)), ("j", at(10, 6, MY)), ("j", at(10, 5, "/w/Other.app/Contents/MacOS/my")), ("k", at(10, 5, MY))] {
            assert_eq!(own(job, &p, ""), Own::IdNotKnown, "{said:?} {p:?}");
            assert_eq!(own(job, &p, "com.example.used"), Own::SameIdInstalled);
        }
    }
}

// ---------- a Stop while something is under way ----------

/// Its end says that it began, waits for a word and answers with it; with nobody left to give one, it is gone.
struct Asked {
    began: Sender<()>,
    answer: Receiver<End>,
}

impl Started for Asked {
    fn pid(&self) -> i32 { 10 }
    fn started(&self) -> u64 { 5 }
    fn mine(&self, pid: i32) -> bool { pid == 10 }
    fn end(&mut self) -> End {
        let _ = self.began.send(());
        self.answer.recv().unwrap_or(End::Gone)
    }
}

fn asked() -> (Asked, Receiver<()>, Sender<End>) {
    let ((began, b), (a, answer)) = (channel(), channel());
    (Asked { began, answer }, b, a)
}

const LONG: Duration = Duration::from_secs(10);

/// The answer of a Stop, given in a thread of its own. It is sure to have begun.
fn stop(runs: &Arc<Runs>) -> Receiver<End> {
    let (tx, rx) = channel();
    let r = runs.clone();
    std::thread::spawn(move || tx.send(r.end("j")));
    while !runs.with("j", |j| j.over) {
        std::thread::yield_now();
    }
    rx
}

#[track_caller]
fn not_yet(answer: &Receiver<End>) {
    assert_eq!(answer.recv_timeout(Duration::from_millis(200)).ok(), None, "it answers while one may still live");
}

fn start_again(runs: &Arc<Runs>) -> Receiver<Result<(i32, u64), String>> {
    let (tx, rx) = channel();
    let r = runs.clone();
    std::thread::spawn(move || tx.send(r.start("j", a_plan("/a"), &disk(), |_| panic!("it starts after the Stop"))));
    rx
}

#[test]
fn a_stop_waits_for_a_program_that_a_start_is_ending() {
    let runs = Arc::new(Runs::default());
    let (first, began, say) = asked();
    runs.start("j", a_plan("/a"), &disk(), |_| Ok(Box::new(first))).unwrap();
    let started = start_again(&runs);
    began.recv_timeout(LONG).unwrap();
    let answer = stop(&runs);
    not_yet(&answer);
    say.send(End::Gone).unwrap();
    assert_eq!(answer.recv_timeout(LONG), Ok(End::Gone));
    assert_eq!(started.recv_timeout(LONG), Ok(Err(OVER.into())));
}

#[test]
fn a_stop_tries_again_what_a_start_could_not_end_and_never_calls_it_gone() {
    let runs = Arc::new(Runs::default());
    let (first, began, say) = asked();
    runs.start("j", a_plan("/a"), &disk(), |_| Ok(Box::new(first))).unwrap();
    let started = start_again(&runs);
    began.recv_timeout(LONG).unwrap();
    let answer = stop(&runs);
    say.send(End::NotSure).unwrap();   // to the start
    began.recv_timeout(LONG).expect("the Stop tries it again");
    say.send(End::Left(vec![10])).unwrap();
    assert_eq!(answer.recv_timeout(LONG), Ok(End::Left(vec![10])));
    assert_eq!(started.recv_timeout(LONG), Ok(Err(OVER.into())));
    let answer = stop(&runs);
    began.recv_timeout(LONG).expect("so does the next one");
    say.send(End::Gone).unwrap();
    assert_eq!(answer.recv_timeout(LONG), Ok(End::Gone));
}

#[test]
fn a_stop_waits_for_what_is_starting_and_its_end_counts() {
    for (says, then) in [(End::Gone, None), (End::NotSure, Some(End::NotSure)), (End::NotSure, Some(End::Gone))] {
        let runs = Arc::new(Runs::default());
        let (new, began, say) = asked();
        let ((here, is_here), (go_on, on)) = (channel(), channel::<()>());
        let (r, (tx, started)) = (runs.clone(), channel());
        std::thread::spawn(move || tx.send(r.start("j", a_plan("/a"), &disk(), move |_| {
            here.send(()).unwrap();
            on.recv().unwrap();
            Ok(Box::new(new))
        })));
        is_here.recv_timeout(LONG).unwrap();
        let answer = stop(&runs);
        not_yet(&answer);
        go_on.send(()).unwrap();
        began.recv_timeout(LONG).unwrap();
        not_yet(&answer);
        say.send(says).unwrap();
        if let Some(then) = &then {
            began.recv_timeout(LONG).expect("the Stop tries it again");
            say.send(then.clone()).unwrap();
        }
        assert_eq!(answer.recv_timeout(LONG), Ok(then.unwrap_or(End::Gone)));
        assert_eq!(started.recv_timeout(LONG), Ok(Err(OVER.into())));
    }
}

#[test]
fn a_second_stop_waits_for_the_first_one() {
    let runs = Arc::new(Runs::default());
    let (one, began, say) = asked();
    runs.start("j", a_plan("/a"), &disk(), |_| Ok(Box::new(one))).unwrap();
    let first = stop(&runs);
    began.recv_timeout(LONG).unwrap();
    let second = stop(&runs);
    not_yet(&second);
    say.send(End::Gone).unwrap();
    assert_eq!((first.recv_timeout(LONG), second.recv_timeout(LONG)), (Ok(End::Gone), Ok(End::Gone)));
}

#[test]
fn a_start_that_failed_or_panicked_keeps_no_stop_waiting_and_one_that_hangs_is_not_called_gone() {
    let runs = Arc::new(Runs::default());
    assert_eq!(runs.start("j", a_plan("/a"), &disk(), |_| Err("why".into())), Err("why".into()));
    let r = runs.clone();
    assert!(std::thread::spawn(move || r.start("j", a_plan("/a"), &disk(), |_| panic!("on purpose"))).join().is_err());
    assert_eq!(runs.with("j", |j| j.busy), 0);
    assert_eq!(stop(&runs).recv_timeout(LONG / 2), Ok(End::Gone));
    let (hold, held) = channel::<()>();
    let (r, (here, is_here)) = (runs.clone(), channel());
    let t = std::thread::spawn(move || r.start("k", a_plan("/a"), &disk(), move |_| {
        here.send(()).unwrap();
        let _ = held.recv();
        Err("late".into())
    }));
    is_here.recv_timeout(LONG).unwrap();
    assert_eq!(runs.end_within("k", Duration::from_millis(50)), End::NotSure);
    drop(hold);
    assert_eq!(t.join().unwrap(), Err("late".into()));
    assert_eq!(runs.end("k"), End::Gone);
}
