use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;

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
    fn which(&self, name: &str) -> Option<PathBuf> {
        ["python3", "java", "node", "open"].contains(&name).then(|| Path::new("/usr/bin").join(name))
    }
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
    Plan { program: name.into(), script: None, folder: "/w".into(), args: vec![] }
}

fn go(pid: i32, ends: &Arc<AtomicUsize>, says: End) -> impl FnOnce(&Plan) -> Result<Box<dyn Started>, String> {
    let f = Fake { pid, ends: ends.clone(), says, lives: true };
    move |_| Ok(Box::new(f))
}

#[test]
fn the_same_program_again_ends_the_first_one() {
    let (runs, n) = (Runs::default(), Arc::default());
    assert_eq!(runs.start("j", a_plan("/a"), go(10, &n, End::Gone)), Ok((10, 5)));
    assert!(runs.mine("j", 10) && runs.mine("j", 1010) && !runs.mine("j", 11) && !runs.mine("k", 10), "each job has its own");
    assert_eq!(runs.start("j", a_plan("/a"), go(11, &n, End::Gone)), Ok((11, 5)));
    assert!(!runs.mine("j", 10) && runs.mine("j", 11));
    assert!(n.load(SeqCst) >= 1);
    assert_eq!(runs.start("k", a_plan("/a"), go(12, &n, End::Gone)), Ok((12, 5)), "another job's is another one");
    assert!(runs.mine("j", 11));
}

#[test]
fn at_most_three_at_once_and_one_that_ended_gives_its_place() {
    let (runs, n) = (Runs::default(), Arc::default());
    for (i, p) in ["/a", "/b", "/c"].iter().enumerate() {
        runs.start("j", a_plan(p), go(10 + i as i32, &n, End::Gone)).unwrap();
    }
    assert!(runs.start("j", a_plan("/d"), |_| panic!("it starts")).unwrap_err().contains("At most 3"));
    runs.start("j", a_plan("/b"), go(20, &n, End::Gone)).unwrap();
    let dead = Fake { pid: 30, ends: n.clone(), says: End::Gone, lives: false };
    runs.start("j", a_plan("/c"), move |_| Ok(Box::new(dead))).unwrap();
    runs.start("j", a_plan("/d"), go(21, &n, End::Gone)).unwrap();
    assert!(!runs.mine("j", 1030) && runs.mine("j", 10) && runs.mine("j", 20) && runs.mine("j", 21));
}

#[test]
fn one_that_does_not_end_stays_the_jobs_and_is_told() {
    let (runs, n) = (Runs::default(), Arc::default());
    for (pid, says) in [(10, End::NotSure), (11, End::Left(vec![7]))] {
        let job = format!("j{pid}");
        runs.start(&job, a_plan("/a"), go(pid, &n, says.clone())).unwrap();
        assert!(runs.start(&job, a_plan("/a"), |_| panic!("it starts")).unwrap_err().contains("did not end"));
        assert!(runs.mine(&job, pid));
        runs.start(&job, a_plan("/b"), go(pid + 50, &n, End::Gone)).unwrap();
        for _ in 0..2 {
            assert_eq!(runs.end(&job), says, "never told as gone, and tried again");
        }
        assert!(runs.mine(&job, pid) && !runs.mine(&job, pid + 50));
        assert_eq!(runs.end_every(), says);
        std::mem::take(&mut *super::super::lock(&runs.0));
    }
}

#[test]
fn after_the_end_nothing_runs_and_nothing_starts_also_not_what_was_starting() {
    let (runs, n) = (Arc::new(Runs::default()), Arc::default());
    runs.start("j", a_plan("/a"), go(10, &n, End::Gone)).unwrap();
    let (other, m) = (runs.clone(), Arc::default());
    let late = go(11, &m, End::Gone);
    let r = runs.start("j", a_plan("/b"), move |p| {
        assert_eq!(other.end("j"), End::Gone);   // Stop, while it starts
        late(p)
    });
    assert_eq!(r, Err(OVER.into()));
    assert!(m.load(SeqCst) == 1 && !runs.mine("j", 10) && !runs.mine("j", 11));
    assert_eq!(runs.start("j", a_plan("/a"), |_| panic!("it starts")), Err(OVER.into()));
    runs.start("k", a_plan("/a"), go(12, &n, End::Gone)).unwrap();
    assert_eq!(runs.end_every(), End::Gone);
    assert!(!runs.mine("k", 12));
}

#[test]
fn one_that_does_not_start_leaves_nothing() {
    let runs = Runs::default();
    assert_eq!(runs.start("j", a_plan("/a"), |_| Err("why".into())), Err("why".into()));
    assert!(super::super::lock(&runs.0)["j"].runs.is_empty());
}
