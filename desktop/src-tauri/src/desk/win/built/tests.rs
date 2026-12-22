// The programs here have no window: a copy of ping.exe, which waits as long as it is told. Those with one are live:
// PRACTORUM_LIVE_DESK=1 with PRACTORUM_BUILT, the worktree in WSL where tests-live/built-win.sh built them (desk.yml).

use std::process::Command;
use std::sync::Arc;
use std::thread::sleep;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};

use super::*;
use crate::desk::built::{plan, Ask, Runs};
use crate::desk::own::{own, Ids, Own};
use crate::desk::system::System;

/// A state folder and a worktree of its own, gone after.
struct Work {
    dir: PathBuf,
    state: PathBuf,
    wt: PathBuf,
}

impl Work {
    fn new() -> Work {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("practorum-win-built-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("state")).unwrap();
        fs::create_dir_all(dir.join("wt/bin")).unwrap();
        Work { state: dir.join("state"), wt: dir.join("wt"), dir }
    }
    /// ping.exe as a program the run built, in bin/.
    fn with_waits() -> Work {
        let w = Work::new();
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
        fs::copy(system.join("System32\\PING.EXE"), w.wt.join("bin\\waits.exe")).unwrap();
        w
    }
    fn plan(&self, wt: &Path, program: &str, folder: &str, args: &[&str]) -> Result<Plan, String> {
        let a = Ask { program: program.into(), folder: folder.into(), args: args.iter().map(|a| a.to_string()).collect() };
        plan(System::Windows, &a, wt, &Disk)
    }
    fn job<'a>(&'a self, job: &'a str) -> For<'a> {
        For { state: &self.state, job, worktree: &self.wt, hides: Some(false), ports: &[], log: File::create(self.dir.join(format!("{job}.log"))).unwrap() }
    }
    fn start(&self, runs: &Runs, job: &str, plan: Plan) -> Result<(i32, u64), String> {
        runs.start(job, plan, &Disk, |p| start(self.job(job), p))
    }
    fn waits(&self, runs: &Runs, job: &str) -> i32 {
        let p = self.plan(&self.wt, "waits.exe", "bin", &["-n", "120", "127.0.0.1"]).unwrap();
        self.start(runs, job, p).unwrap().0
    }
    /// What is in the copies of a job: copies and their notes.
    fn copies(&self, job: &str) -> Vec<String> {
        fs::read_dir(copies(&self.state, job)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn runs_now(pid: i32) -> bool {
    started(pid).is_some()
}

#[track_caller]
fn until(limit: f64, what: &str, mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed().as_secs_f64() < limit, "{what}: not within {limit} s");
        sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_program_starts_from_a_copy_runs_in_its_job_and_all_of_it_ends_with_the_copy() {
    let w = Work::with_waits();
    let runs = Runs::default();
    let pid = w.waits(&runs, "job-1");
    assert!(runs_now(pid) && runs.mine("job-1", pid) && !runs.mine("job-2", pid));
    let area = copies(&w.state, "job-1").canonicalize().unwrap();
    let p = proc_of(pid, &|p| runs.mine("job-1", p)).unwrap();
    let program = p.program.clone().unwrap();
    assert!(program.parent().unwrap().parent() == Some(&area) && program.ends_with("waits.exe"), "the folder bin is what is copied: {program:?}");
    assert_eq!(w.copies("job-1").len(), 2, "a copy and its note");
    // own: in the job and in its copy; the same program file started by somebody else is not
    assert_eq!(own(&p, &w.wt.canonicalize().unwrap(), &area, &Ids::new(None, ""), &|_| false), Own::IdNotKnown);
    let mut other = Command::new(&program).args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
    let o = proc_of(other.id() as i32, &|p| runs.mine("job-1", p)).unwrap();
    assert_eq!((o.program.as_ref(), own(&o, &w.wt.canonicalize().unwrap(), &area, &Ids::new(None, ""), &|_| false)), (Some(&program), Own::No));
    let _ = other.kill();   // it holds the copy, as what WMI starts would: the live test shows that
    let _ = other.wait();
    let t = Instant::now();
    assert_eq!(runs.end("job-1"), End::Gone);
    assert!(!runs_now(pid) && t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert!(w.copies("job-1").is_empty(), "{:?}", w.copies("job-1"));
}

#[test]
fn the_same_program_again_ends_the_first_one_and_a_stop_ends_every_job() {
    let w = Work::with_waits();
    let runs = Runs::default();
    let first = w.waits(&runs, "job-1");
    let again = w.waits(&runs, "job-1");
    assert!(!runs_now(first) && runs_now(again) && w.copies("job-1").len() == 2);
    let other = w.waits(&runs, "job-2");
    let t = Instant::now();
    assert_eq!(runs.end_every(), End::Gone);
    assert!(!runs_now(again) && !runs_now(other) && t.elapsed() < Duration::from_secs(2));
    assert!(w.copies("job-1").is_empty() && w.copies("job-2").is_empty());
}

#[test]
fn what_is_refused_starts_nothing_and_leaves_no_copy() {
    let w = Work::with_waits();
    let runs = Runs::default();
    let p = w.plan(&w.wt, "waits.exe", "bin", &[]).unwrap();
    for (hides, why) in [(None, "not known whether this run hides a secret"), (Some(true), "hides a secret")] {
        let e = runs.start("job-1", p.clone(), &Disk, |p| start(For { hides, ..w.job("job-1") }, p)).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    assert!(runs.start("job-1", p.clone(), &Disk, |p| start(w.job("Job 1"), p)).unwrap_err().contains("no plain id"));
    // a program that asks for administrator rights, as its manifest says
    let mut admin = fs::read(w.wt.join("bin\\waits.exe")).unwrap();
    admin.extend_from_slice(br#"<requestedExecutionLevel level="requireAdministrator"/>"#);
    fs::create_dir(w.wt.join("admin")).unwrap();
    fs::write(w.wt.join("admin\\asks.exe"), admin).unwrap();
    let e = w.start(&runs, "job-1", w.plan(&w.wt, "asks.exe", "admin", &[]).unwrap()).unwrap_err();
    assert!(e.contains("administrator rights"), "{e}");
    // a folder that holds a junction: the copy stops, and nothing of it is left
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(w.wt.join("bin\\out")).arg(&w.dir).status().unwrap().success());
    let e = w.start(&runs, "job-1", p).unwrap_err();
    assert!(e.contains("out is a link"), "{e}");
    assert!(w.copies("job-1").is_empty(), "{:?}", w.copies("job-1"));
}

#[test]
fn the_built_in_administrator_starts_nothing() {
    let mut t: HANDLE = std::ptr::null_mut();
    assert!(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) } != 0);
    let t = unsafe { OwnedHandle::from_raw_handle(t) };
    let user = info(t.as_raw_handle(), TokenUser).unwrap();
    let me = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let builtin = unsafe { *GetSidSubAuthority(me, u32::from(*GetSidSubAuthorityCount(me)) - 1) } == 500;
    let elevated = is_elevated(std::process::id() as i32).unwrap();
    println!("this test runs as the built-in Administrator: {builtin}; as administrator: {elevated}");
    match reduced_for(false) {
        Err(e) => assert!(builtin && elevated && e.contains("built-in Administrator"), "{e}"),
        Ok(token) => assert!(!builtin || !elevated, "the built-in Administrator got a token: {}", token.is_some()),
    }
    // the tests' own way gives it a reduced token when it is elevated, and none when it is not
    assert_eq!(reduced_for(true).unwrap().is_some(), elevated);
}

#[test]
fn a_folder_swapped_for_a_junction_after_the_plan_is_not_copied() {
    let w = Work::with_waits();
    let runs = Runs::default();
    let p = w.plan(&w.wt, "waits.exe", "bin", &[]).unwrap();
    // the agent moves the folder away and puts a junction in its place, here to the same files
    fs::rename(w.wt.join("bin"), w.wt.join("away")).unwrap();
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(w.wt.join("bin")).arg(w.wt.join("away")).status().unwrap().success());
    let e = w.start(&runs, "job-1", p).unwrap_err();
    assert!(e.contains("has changed since it was checked"), "{e}");
    assert!(w.copies("job-1").is_empty(), "{:?}", w.copies("job-1"));
}

#[test]
fn the_sweep_follows_no_junction_and_takes_only_its_own_notes() {
    let w = Work::new();
    let victim = w.dir.join("victim");
    fs::create_dir_all(victim.join("0123456789ab")).unwrap();
    fs::write(victim.join("0123456789ab.note"), "1 1").unwrap();
    fs::write(victim.join("0123456789ab\\keep"), "").unwrap();
    fs::create_dir_all(w.state.join("desk-built")).unwrap();
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(copies(&w.state, "job-1")).arg(&victim).status().unwrap().success());
    // and in a plain job folder, a note of another name, and a copy that is a junction
    let job = copies(&w.state, "job-2");
    fs::create_dir_all(job.join("other")).unwrap();
    fs::write(job.join("other.note"), "1 1").unwrap();
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(job.join("ba9876543210")).arg(&victim).status().unwrap().success());
    fs::write(job.join("ba9876543210.note"), "1 1").unwrap();
    sweep(&w.state);
    assert!(victim.join("0123456789ab\\keep").exists() && victim.join("0123456789ab.note").exists(), "it went through a junction");
    assert!(job.join("other").exists() && job.join("other.note").exists(), "it took what is not its own");
    assert!(!job.join("ba9876543210").exists() && !job.join("ba9876543210.note").exists(), "the junction is its own copy: it goes, not what it leads to");
}

#[test]
fn what_holds_the_copies_must_be_a_folder_itself() {
    let w = Work::with_waits();
    let runs = Runs::default();
    fs::create_dir_all(w.dir.join("elsewhere")).unwrap();
    fs::create_dir_all(w.state.join("desk-built")).unwrap();
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(copies(&w.state, "job-1")).arg(w.dir.join("elsewhere")).status().unwrap().success());
    let e = w.start(&runs, "job-1", w.plan(&w.wt, "waits.exe", "bin", &[]).unwrap()).unwrap_err();
    assert!(e.contains("is a link or a junction"), "{e}");
    assert!(fs::read_dir(w.dir.join("elsewhere")).unwrap().next().is_none(), "nothing was made where it leads");
}

#[test]
fn a_junction_or_a_link_on_the_way_to_the_program_is_refused() {
    let w = Work::with_waits();
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(w.wt.join("junction")).arg(w.wt.join("bin")).status().unwrap().success());
    for (program, folder) in [("junction/waits.exe", ""), ("waits.exe", "junction"), ("bin/waits.exe", "junction/..")] {
        let e = w.plan(&w.wt, program, folder, &[]).unwrap_err();
        assert!(e.contains(if folder.ends_with("..") { "must not go up" } else { "through a link" }), "{program} in {folder}: {e}");
    }
    // a link to a file needs a right that a test machine has, and a person's computer may not
    if Command::new("cmd").args(["/c", "mklink"]).arg(w.wt.join("bin\\link.exe")).arg(w.wt.join("bin\\waits.exe")).status().unwrap().success() {
        assert!(w.plan(&w.wt, "link.exe", "bin", &[]).unwrap_err().contains("through a link"));
    }
    // a path as WSL writes it, joined to the real path of the worktree, which has the long form \\?\
    let real = w.wt.canonicalize().unwrap();
    assert!(real.to_string_lossy().starts_with("\\\\?\\"));
    assert_eq!(w.plan(&w.wt, "bin/waits.exe", "", &[]).unwrap().program, real.join("bin\\waits.exe"));
    assert_eq!(w.plan(&w.wt, "waits.exe", "./bin/", &[]).unwrap().folder, real.join("bin"));
}

/// Not a test of its own: the app of the next one, which is killed.
#[test]
#[ignore]
fn plays_the_app_that_is_killed() {
    let Some(dir) = std::env::var_os("PRACTORUM_TEST_APP") else { return };
    let at = std::env::var_os("PRACTORUM_TEST_PROGRAM").map(PathBuf::from);
    let wt = at.clone().unwrap_or_else(|| Path::new(&dir).join("wt"));
    let w = std::mem::ManuallyDrop::new(Work { dir: dir.clone().into(), state: Path::new(&dir).join("state"), wt });
    let runs = Runs::default();
    let pid = match at {
        Some(at) => w.start(&runs, "job-1", w.plan(&at, "built.exe", "bin", &[]).unwrap()).unwrap().0,
        None => w.waits(&runs, "job-1"),
    };
    fs::write(w.dir.join("pid.tmp"), pid.to_string()).unwrap();
    fs::rename(w.dir.join("pid.tmp"), w.dir.join("pid")).unwrap();
    sleep(Duration::from_secs(60));
}

/// The app is killed: all that it started ends at once, and the copy goes at its next start.
fn the_app_is_killed(w: &Work, program: Option<&Path>, also: impl Fn() -> Vec<i32>) {
    let mut app = Command::new(std::env::current_exe().unwrap());
    app.args(["--exact", "--ignored", "desk::win::built::tests::plays_the_app_that_is_killed"]).env("PRACTORUM_TEST_APP", &w.dir);
    if let Some(p) = program {
        app.env("PRACTORUM_TEST_PROGRAM", p);
    }
    let mut app = app.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    until(30.0, "it starts", || w.dir.join("pid").exists());
    let pid: i32 = fs::read_to_string(w.dir.join("pid")).unwrap().parse().unwrap();
    sleep(Duration::from_secs(2));
    let all: Vec<i32> = [pid].into_iter().chain(also()).collect();
    assert!(all.iter().all(|p| runs_now(*p)), "{all:?}");
    app.kill().unwrap();
    app.wait().unwrap();
    until(2.0, "they live on", || all.iter().all(|p| !runs_now(*p)));
    assert_eq!(w.copies("job-1").len(), 2, "the copy goes at the next start");
    // Windows lets go of the files of a process a moment after it ended
    until(5.0, "the copy goes", || {
        sweep(&w.state);
        !copies(&w.state, "job-1").exists()
    });
}

#[test]
fn when_the_app_is_killed_all_ends_within_two_seconds() {
    the_app_is_killed(&Work::with_waits(), None, Vec::new);
}

#[test]
fn the_next_start_of_the_app_leaves_the_copies_of_an_app_that_runs() {
    let w = Work::with_waits();
    let runs = Runs::default();
    let pid = w.waits(&runs, "job-1");
    sweep(&w.state);
    assert!(runs_now(pid) && w.copies("job-1").len() == 2);
}

// ---------- live: programs built in WSL, with windows ----------

fn live() -> Option<(Work, PathBuf, std::sync::MutexGuard<'static, ()>)> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // the programs built in WSL are there only in the job that built them (desk.yml built-app-windows)
    if !std::env::var("PRACTORUM_LIVE_DESK").is_ok_and(|v| v == "1") || std::env::var_os("PRACTORUM_BUILT").is_none() {
        return None;
    }
    let alone = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (mut w, wt) = (Work::new(), PathBuf::from(std::env::var_os("PRACTORUM_BUILT").unwrap()));
    w.wt = wt.clone();   // the worktree of its jobs; what is removed after is `dir`
    Some((w, wt, alone))
}

/// title -> process, of the visible windows of tests-live/built-win.c.
fn windows() -> Vec<(String, i32)> {
    unsafe extern "system" fn each(h: HWND, all: LPARAM) -> BOOL {
        let all = unsafe { &mut *(all.0 as *mut Vec<(String, i32)>) };
        let (mut class, mut title, mut pid) = ([0u16; 80], [0u16; 80], 0u32);
        unsafe {
            let n = GetClassNameW(h, &mut class) as usize;
            if String::from_utf16_lossy(&class[..n]) == "built" && IsWindowVisible(h).as_bool() {
                let t = GetWindowTextW(h, &mut title) as usize;
                GetWindowThreadProcessId(h, Some(&mut pid));
                all.push((String::from_utf16_lossy(&title[..t]), pid as i32));
            }
        }
        true.into()
    }
    let mut all: Vec<(String, i32)> = vec![];
    unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) }.unwrap();
    all
}

fn window(title: &str) -> Option<i32> {
    windows().into_iter().find(|(t, _)| t == title).map(|(_, p)| p)
}

/// What the program said that Windows answered when it started the others (tests-live/built-win.c).
fn said(w: &Work) -> String {
    let all = fs::read_dir(copies(&w.state, "job-1")).into_iter().flatten().flatten();
    all.filter_map(|e| fs::read_to_string(e.path().join("built.exe.log")).ok()).collect::<Vec<_>>().join(", ").replace('\n', ", ")
}

#[track_caller]
fn all_shown(w: &Work, titles: &[&str]) {
    let t = Instant::now();
    while !titles.iter().all(|t| window(t).is_some()) && t.elapsed() < Duration::from_secs(20) {
        sleep(Duration::from_millis(100));
    }
    assert!(titles.iter().all(|t| window(t).is_some()), "after {:?} there are {:?}; Windows said to the program: {}", t.elapsed(), windows(), said(w));
}

/// Ends what WMI started for a test: nobody else does.
fn end_outside(pid: Option<i32>) {
    if let Some(p) = pid {
        let _ = Command::new("taskkill").args(["/f", "/pid", &p.to_string()]).stdout(Stdio::null()).status();
    }
}

#[test]
fn live_a_program_built_in_wsl_shows_its_window_and_all_it_starts_in_its_job_is_own() {
    let Some((w, wt, _alone)) = live() else { return };
    let runs = Arc::new(Runs::default());
    let (pid, _) = w.start(&runs, "job-1", w.plan(&wt, "built.exe", "bin", &[]).unwrap()).unwrap();
    until(10.0, "its window", || window("Built main") == Some(pid));
    all_shown(&w, &["Built child", "Built shell", "Built service"]);
    let service = window("Built service");
    let is = |title: &str| {
        let p = proc_of(window(title).unwrap(), &|p| runs.mine("job-1", p)).unwrap();
        own(&p, &wt.canonicalize().unwrap(), &copies(&w.state, "job-1").canonicalize().unwrap(), &Ids::new(None, ""), &|_| false)
    };
    let said = said(&w);
    println!("what Windows said to the program: {said}");
    // the app may run as administrator (the test machine's does): what it starts runs as a normal user, at Medium integrity
    let app = is_elevated(std::process::id() as i32);
    println!("the app runs as administrator: {app:?}; the program: {:?}", is_elevated(pid));
    assert_eq!(is_elevated(pid), Some(false));
    assert_eq!(super::super::windows::rights(pid), Some(0x2000), "{said}");
    assert!(said.contains("admin no") && said.contains("integrity 8192"), "{said}");
    // and gets none of the app's own variables, but those a program needs
    assert!(said.contains("env PRACTORUM_LIVE_DESK no") && said.contains("env PRACTORUM_BUILT no") && said.contains("env PATH yes"), "{said}");
    for t in ["Built main", "Built child", "Built shell"] {
        assert_eq!(is(t), Own::IdNotKnown, "{t}");
    }
    assert_eq!(is("Built service"), Own::No, "what WMI started is not in the job");
    assert!(window("Built away").is_none() && said.contains("away no"), "leaving the job is refused: {said}");
    let held: Vec<i32> = ["Built main", "Built child", "Built shell"].iter().filter_map(|t| window(t)).collect();
    // the end waits for the copy, which what WMI started holds open: the processes are timed here
    let (t, ends) = (Instant::now(), { let runs = runs.clone(); std::thread::spawn(move || runs.end("job-1")) });
    until(2.0, "its windows", || !windows().iter().any(|(_, p)| held.contains(p)));
    assert!(held.iter().all(|p| !runs_now(*p)), "{held:?}");
    println!("{} processes ended in {:?}", held.len(), t.elapsed());
    assert!(service.is_some_and(runs_now), "what WMI started lives on, as the docs say");
    end_outside(service);
    assert_eq!(ends.join().unwrap(), End::Gone);
}

#[test]
fn live_a_stop_and_a_killed_app_end_a_program_built_in_wsl_and_its_children() {
    let Some((w, wt, _alone)) = live() else { return };
    let runs = Runs::default();
    w.start(&runs, "job-1", w.plan(&wt, "built.exe", "bin", &[]).unwrap()).unwrap();
    all_shown(&w, &["Built main", "Built child", "Built shell", "Built service"]);
    end_outside(window("Built service"));   // it is outside the job and holds the copy
    let held: Vec<i32> = windows().iter().map(|(_, p)| *p).filter(|p| runs.mine("job-1", *p)).collect();
    let t = Instant::now();
    assert_eq!(runs.end_every(), End::Gone);
    assert!(held.len() == 3 && held.iter().all(|p| !runs_now(*p)) && t.elapsed() < Duration::from_secs(2), "{held:?} {:?}", t.elapsed());
    assert!(w.copies("job-1").is_empty());
    the_app_is_killed(&w, Some(&wt), || {
        all_shown(&w, &["Built child", "Built shell", "Built service"]);
        end_outside(window("Built service"));
        vec![window("Built child").unwrap(), window("Built shell").unwrap()]
    });
}

#[test]
fn live_links_that_wsl_made_scripts_and_a_program_that_wants_administrator_are_refused() {
    let Some((w, wt, _alone)) = live() else { return };
    let runs = Runs::default();
    // a link that WSL made: Windows may not follow it at all, or follow it elsewhere; either way it is no path to a program
    for (program, folder) in [("out/built.exe", ""), ("built.exe", "out"), ("again.exe", "links")] {
        let e = w.plan(&wt, program, folder, &[]).unwrap_err();
        println!("{program} in {folder}: {e}");
        assert!(e.contains("through a link") || e.contains("is not there"), "{program} in {folder}: {e}");
    }
    for (program, folder, why) in [("run.bat", "scripts", "only a program file (.exe)"), ("built.exe", "..", "must not go up")] {
        let e = w.plan(&wt, program, folder, &[]).unwrap_err();
        assert!(e.contains(why), "{program} in {folder}: {e}");
    }
    let e = w.start(&runs, "job-1", w.plan(&wt, "built.exe", "linked", &[]).unwrap()).unwrap_err();
    assert!(e.contains("out is a link"), "a link inside the folder: {e}");
    let e = w.start(&runs, "job-1", w.plan(&wt, "built.exe", "admin", &[]).unwrap()).unwrap_err();
    assert!(e.contains("administrator rights"), "{e}");
    assert!(w.copies("job-1").is_empty() && window("Built main").is_none());
}
