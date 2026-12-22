// The app that a run built, started by this app for its tester: what may be started, what runs for which job, and the end of all
// of it. How it starts and what belongs to it is the system's own part (mac/built.rs). The tester only asks: nothing it says is
// taken as it is. What runs is looked at again before each act (own.rs), so a file changed after the check here gains nothing.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use super::own::{Ids, Proc};
use super::system::System;

/// What the tester asks for.
#[derive(Clone, PartialEq)]
pub struct Ask {
    /// A path in the worktree, or the name of an interpreter.
    pub program: String,
    /// Where it starts, in the worktree; "": the worktree.
    pub folder: String,
    pub args: Vec<String>,
}

/// An argument may hold a secret.
impl std::fmt::Debug for Ask {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Ask")
    }
}

/// What was checked. Not printed anywhere: an argument may hold a secret.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Plan {
    /// The real path; of an interpreter the path as it was given, in its real folder: a Python environment is told by that.
    pub program: PathBuf,
    /// What an interpreter runs, also in `args`. Its real path.
    pub script: Option<PathBuf>,
    pub folder: PathBuf,
    pub args: Vec<String>,
    /// The app bundle that the program is in, as `plan` found it (Mac): it starts only from a checked copy of that, never from the
    /// worktree. None: no bundle.
    pub bundle: Option<PathBuf>,
}

/// The disk, as `plan` asks it.
pub trait Files {
    /// The real path, through every link; None: nothing is there.
    fn real(&self, p: &Path) -> Option<PathBuf>;
    fn is_dir(&self, p: &Path) -> bool;
    /// A plain file that may be run.
    fn can_run(&self, p: &Path) -> bool;
    /// The name of the program file of an `.app` folder, as its `Info.plist` says it.
    fn main_of(&self, app: &Path) -> Option<String>;
    /// The id of an `.app` folder, as its `Info.plist` says it now.
    fn id_of(&self, app: &Path) -> Option<String>;
    /// A program on the user's PATH.
    fn which(&self, name: &str) -> Option<PathBuf>;
    /// The real path of the user's own Library, which a started program may not read; None: there is none.
    fn library(&self) -> Option<PathBuf>;
    /// The app bundle around `program` (a program file in `wt`); None: there is none. Err: what in it the system would keep and could
    /// start after the test, outside it (an extension, a login item, a URL scheme); what cannot be read in full counts as such.
    fn bundle(&self, program: &Path, wt: &Path) -> Result<Option<PathBuf>, String>;
}

/// Programs that run the file named first in their arguments, without the endings and versions a name may have.
const RUN_A_FILE: &[&str] = &["python", "pythonw", "pypy", "node", "nodejs", "bun", "ruby", "perl", "lua", "luajit", "wish", "dotnet", "mono", "java", "electron"];

/// Whether a file lies where only runs build or their copies start. `p`: the real path; of Windows too, whatever reads it.
pub fn of_a_run(p: &Path) -> bool {
    p.to_string_lossy().split(['/', '\\']).any(|part| [".practorum", "desk-built", "desk-built-home"].iter().any(|d| part.eq_ignore_ascii_case(d)))
}

pub fn plain(program: &Path) -> String {
    let name = program.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).trim_end_matches(|c: char| c.is_ascii_digit() || ".-".contains(c)).into()
}

/// Whether a program from outside the worktree may run a file of it. `program`: the real path. Electron only as a package has it:
/// an installed app may have a program of that name too.
pub fn takes_a_script(program: &Path) -> bool {
    let name = plain(program);
    let parts: Vec<_> = program.components().filter_map(|c| if let Component::Normal(c) = c { c.to_str() } else { None }).collect();
    RUN_A_FILE.contains(&name.as_str()) && (name != "electron" || parts.windows(3).any(|p| p == ["node_modules", "electron", "dist"]))
}

/// Where in its arguments such a program is told what to run: the first one, for Java the one after `-jar`. None: something else.
pub fn script_at(program: &Path, args: &[String]) -> Option<usize> {
    let at = usize::from(plain(program) == "java");
    (at == 0 || args.first().is_some_and(|a| a == "-jar")).then_some(at).filter(|at| args.get(*at).is_some_and(|a| !a.is_empty() && !a.starts_with('-')))
}

/// The name of what is asked for, without its ending: what its app is likely called before its window says it.
pub fn stem(a: &Ask) -> Option<String> {
    let name = a.program.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()?;
    let name = [".app", ".exe"].iter().find_map(|e| name.len().checked_sub(e.len()).filter(|at| name.is_char_boundary(*at) && name[*at..].eq_ignore_ascii_case(e)).map(|at| &name[..at])).unwrap_or(name);
    (!name.is_empty()).then(|| name.into())
}

/// Checks what a tester asks for. Err: why not, for the tester.
pub fn plan(sys: System, a: &Ask, worktree: &Path, f: &dyn Files) -> Result<Plan, String> {
    if !matches!(sys, System::Mac | System::Windows) {
        return Err("On Linux the app a run built cannot be started for its tester.".into());
    }
    if a.args.iter().chain([&a.program, &a.folder]).any(|s| s.contains('\0')) {
        return Err("A path and an argument must not hold a null character.".into());
    }
    if a.program.trim().is_empty() {
        return Err("Say which program to start.".into());
    }
    if sys == System::Windows {
        return windows_plan(a, worktree, f);
    }
    let wt = f.real(worktree).ok_or("The worktree of this run is not there.")?;
    let within = |p: &Path| p.starts_with(&wt);   // whole steps of the path: not a neighbour whose name only begins the same
    let folder = f.real(&wt.join(&a.folder)).ok_or(format!("The folder {} is not there.", a.folder))?;
    if !within(&folder) {
        return Err(format!("The folder {} is not in the worktree of this run.", a.folder));
    }
    if !f.is_dir(&folder) {
        return Err(format!("{} is not a folder.", a.folder));
    }
    let given = Path::new(&a.program);
    let is_name = given.components().count() == 1 && matches!(given.components().next(), Some(Component::Normal(_)));
    let there = folder.join(given);
    let there = if f.real(&there).is_some() || !is_name { Some(there) } else { f.which(&a.program) };
    let (there, real) = there.and_then(|t| f.real(&t).map(|r| (t, r))).ok_or(format!("The program {} is not there.", a.program))?;
    if within(&real) {
        let program = if f.is_dir(&real) { main_file(&real, &a.program, f)? } else { real };
        if !f.can_run(&program) {
            return Err(format!("{} is not a file that can be run.", a.program));
        }
        let bundle = if sys == System::Mac { f.bundle(&program, &wt).map_err(|what| kept_why(&a.program, &what))? } else { None };
        return Ok(Plan { program, script: None, folder, args: a.args.clone(), bundle });
    }
    if sys == System::Mac && f.library().is_some_and(|l| real.starts_with(l)) {
        return Err(format!("{} is in your Library folder ({}), which a program started for the tester may not read. Use one from outside it, such as the system's or Homebrew's.", a.program, real.display()));
    }
    if !takes_a_script(&real) {
        return Err(format!("{} is not in the worktree of this run. Start a program that was built there, or python, node, java or the like with a file that is there.", a.program));
    }
    let program = there.parent().and_then(|d| f.real(d)).zip(there.file_name()).map(|(d, n)| d.join(n)).filter(|_| f.can_run(&real));
    let program = program.ok_or(format!("{} is not a file that can be run.", a.program))?;
    let at = script_at(&real, &a.args).ok_or(format!(
        "{} may only run a file of the worktree: name it {}.", a.program, if plain(&real) == "java" { "right after -jar" } else { "as the first argument" }))?;
    let script = f.real(&folder.join(&a.args[at])).ok_or(format!("{} is not there.", a.args[at]))?;
    if !within(&script) {
        return Err(format!("{} is not in the worktree of this run.", a.args[at]));
    }
    if f.is_dir(&script) && plain(&real) != "electron" {   // Electron takes the folder of an app
        return Err(format!("{} is a folder, not a file to run.", a.args[at]));
    }
    let mut args = a.args.clone();
    args[at] = script.to_str().ok_or("The path of this file is not plain text.")?.into();
    Ok(Plan { program, script: Some(script), folder, args, bundle: None })
}

/// The program file of an `.app` folder. `app`: its real path.
fn main_file(app: &Path, name: &str, f: &dyn Files) -> Result<PathBuf, String> {
    if !app.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")) {
        return Err(format!("{name} is a folder, not a program."));
    }
    let file = f.main_of(app).filter(|m| !m.is_empty() && !m.contains('\0')).ok_or(format!("The Info.plist of {name} names no program file."))?;
    let file = f.real(&app.join("Contents/MacOS").join(file)).ok_or(format!("The program file that the Info.plist of {name} names is not there."))?;
    if file.starts_with(app) { Ok(file) } else { Err(format!("The program file that the Info.plist of {name} names is not in it.")) }
}

/// Why a program in an app bundle that holds `what` is not started: the system would keep that part and could start it later.
pub fn kept_why(program: &str, what: &str) -> String {
    format!("{program} holds {what}, which the system would keep and could start after the test, outside it. Build it without that to \
             test it here.")
}

/// The `.app` folder that a program file is the program of.
fn app_of(program: &Path) -> Option<&Path> {
    program.parent().filter(|d| d.ends_with("Contents/MacOS"))?.ancestors().nth(2)
}

// ---------- what runs ----------

/// What became of a program and all that it started.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Gone,
    /// These could not be ended.
    Left(Vec<i32>),
    /// Nothing more was seen, but something may have been missed. Never to be taken for `Gone`.
    NotSure,
}

/// A program that this app started. Dropping it ends it as `end` does.
pub trait Started: Send {
    fn pid(&self) -> i32;
    fn started(&self) -> u64;
    /// The program file that runs, where it is not the one of the plan: a copy of it (mac/built.rs).
    fn program(&self) -> Option<PathBuf> {
        None
    }
    /// Whether a process is this program or something that it started, as the system tells it. Not sure: no.
    fn mine(&self, pid: i32) -> bool;
    /// Ends every process of it, children too. Where not all is gone, it is tried again at the latest when the app starts.
    fn end(&mut self) -> End;
}

/// What the app knows of a job when it starts a program for it.
pub struct For<'a> {
    pub state: &'a Path,
    pub job: &'a str,
    /// As the engine named it, not resolved: the start too looks whether it was moved or replaced.
    pub worktree: &'a Path,
    /// Whether the run hides a secret, from the app's own notes of the run; None: not known. Both that and yes refuse.
    pub hides: Option<bool>,
    /// The services of the run: ("PRACTORUM_PORT_WEB", 4100).
    pub ports: &'a [(String, u16)],
    /// Where what it prints goes. Opened by the app and never through a link: the tester can write where it is.
    pub log: std::fs::File,
}

/// The system's own part (mac/built.rs, win/built.rs); a fake in the tests.
pub trait Host: Send + Sync {
    fn files(&self) -> &dyn Files;
    fn start(&self, f: For, plan: &Plan) -> Result<Box<dyn Started>, String>;
    /// `mine`: what `Runs::mine` says of it. None: it is gone, or the number went to another process while it was read.
    fn proc_of(&self, pid: i32, mine: &dyn Fn(i32) -> bool) -> Option<Proc>;
    /// The id that the system knows of a process; "": none.
    fn told_id(&self, pid: i32) -> String;
    /// Whether the user has an app with this id that no run built.
    fn installed(&self, id: &str, worktree: &Path, state: &Path) -> bool;
    /// The copies that the programs of a job start from.
    fn copies(&self, state: &Path, job: &str) -> PathBuf;
    /// When the app starts, before any job: ends what an app that was killed left behind.
    fn sweep(&self, state: &Path);
}

/// Programs of one job at the same time.
const MOST: usize = 3;
const OVER: &str = "This job is over.";
/// How long the end of a job waits for a start that is under way; most take less than a second.
const UNDER_WAY: Duration = Duration::from_secs(10);

struct Run {
    plan: Plan,
    /// The id in its app folder, read before it started and when it ran. Never read again: an agent can write there at any time.
    ids: [Option<String>; 2],
    is: Box<dyn Started>,
    /// The program file that runs: `plan.program`, or a copy of it.
    ran: PathBuf,
}

#[derive(Default)]
struct Job {
    over: bool,
    /// Calls that start or end programs of this job just now. These are not all in `runs` meanwhile, so nobody may say that all is gone.
    busy: usize,
    runs: Vec<Run>,
}

/// What runs for which job, by the job's id.
#[derive(Default)]
pub struct Runs {
    jobs: Mutex<HashMap<String, Job>>,
    less_busy: Condvar,
}

/// One of `Job::busy`, also when the call that holds it fails or panics.
struct Busy<'a>(&'a Runs, &'a str);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.with(self.1, |j| j.busy -= 1);
        self.0.less_busy.notify_all();
    }
}

impl Runs {
    fn with<T>(&self, job: &str, f: impl FnOnce(&mut Job) -> T) -> T {
        f(super::lock(&self.jobs).entry(job.into()).or_default())
    }

    /// Starts a program for a job: its process and when that began. The same program again ends the first one. `go` takes seconds;
    /// nothing is locked meanwhile. `f` tells the app's id, only now (`ids`). What a Stop then finds under way it waits for (`end`), and what starts after it is ended here.
    pub fn start(&self, job: &str, plan: Plan, f: &dyn Files, go: impl FnOnce(&Plan) -> Result<Box<dyn Started>, String>) -> Result<(i32, u64), String> {
        let mut old = self.with(job, |j| {
            if j.over {
                return Err(OVER.to_string());
            }
            let same = |r: &Run| (&r.plan.program, &r.plan.script) == (&plan.program, &plan.script);
            let full = j.runs.iter().filter(|r| !same(r)).count() >= MOST;
            // with no place left, also those whose own process has ended
            let (old, keep): (Vec<_>, _) = std::mem::take(&mut j.runs).into_iter().partition(|r| same(r) || full && !r.is.mine(r.is.pid()));
            j.runs = keep;
            j.busy += 1;
            Ok(old)
        })?;
        let _busy = Busy(self, job);
        // one that did not end goes back to the others: it is still this job's, and is ended again with it
        old.retain_mut(|r| r.is.end() != End::Gone);
        let stuck = !old.is_empty();
        let (over, full) = self.with(job, |j| {
            j.runs.append(&mut old);
            (j.over, j.runs.len() >= MOST)
        });
        if over {
            return Err(OVER.into());
        }
        if stuck {
            return Err("The program that was started before did not end, so nothing was started.".into());
        }
        if full {
            return Err(format!("At most {MOST} programs run at once. Start one of them again to end the one that runs."));
        }
        let before = app_of(&plan.program).and_then(|a| f.id_of(a));
        let is = go(&plan)?;
        let ran = is.program().unwrap_or_else(|| plan.program.clone());
        let after = app_of(&ran).and_then(|a| f.id_of(a));   // of what runs: a copy, which no agent can write
        let new = Run { is, ids: [before, after], plan, ran };
        let is = (new.is.pid(), new.is.started());
        let mut new = Some(new);
        self.with(job, |j| if !j.over { j.runs.extend(new.take()) });
        let Some(mut late) = new else { return Ok(is) };
        if late.is.end() != End::Gone {
            self.with(job, |j| j.runs.push(late));
        }
        Err(OVER.into())
    }

    /// Whether a process is a program of this job, or something one of them started.
    pub fn mine(&self, job: &str, pid: i32) -> bool {
        super::lock(&self.jobs).get(job).is_some_and(|j| j.runs.iter().any(|r| r.is.mine(pid)))
    }

    /// The job that a process belongs to.
    pub fn whose(&self, pid: i32) -> Option<String> {
        super::lock(&self.jobs).iter().find(|(_, j)| j.runs.iter().any(|r| r.is.mine(pid))).map(|(id, _)| id.clone())
    }

    /// Whether anything runs for this job, or could.
    pub fn any(&self, job: &str) -> bool {
        super::lock(&self.jobs).get(job).is_some_and(|j| !j.runs.is_empty() || j.busy > 0)
    }

    /// The ids of a process of this job. `told`: what the system says. What a program started has only that one, and so has a
    /// process that went over to another program.
    pub fn ids(&self, job: &str, p: &Proc, told: &str) -> Ids {
        let jobs = super::lock(&self.jobs);
        let run = jobs.get(job).and_then(|j| j.runs.iter().find(|r| (r.is.pid(), r.is.started(), Some(&r.ran)) == (p.pid, p.started, p.program.as_ref())));
        Ids::new(run.map(|r| &r.ids), told)
    }

    /// The job is over or was stopped: all of it ends, and nothing starts for it any more. `Gone` also speaks for what was being
    /// started or ended by another call just then. What is not surely gone is kept: called again, this tries again.
    pub fn end(&self, job: &str) -> End {
        self.end_within(job, UNDER_WAY)
    }

    fn end_within(&self, job: &str, limit: Duration) -> End {
        let until = Instant::now() + limit;
        loop {
            let mut runs = {
                let mut jobs = super::lock(&self.jobs);
                loop {
                    let j = jobs.entry(job.into()).or_default();
                    j.over = true;
                    if !j.runs.is_empty() {
                        j.busy += 1;
                        break std::mem::take(&mut j.runs);
                    }
                    if j.busy == 0 {
                        return End::Gone;
                    }
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return End::NotSure;
                    }
                    jobs = self.less_busy.wait_timeout(jobs, left).unwrap_or_else(|e| e.into_inner()).0;
                }
            };
            let _busy = Busy(self, job);
            let ends = end_all(&mut runs);
            let mut ends_of = ends.iter();
            runs.retain(|_| ends_of.next() != Some(&End::Gone));
            if !runs.is_empty() {
                self.with(job, |j| j.runs.append(&mut runs));
                return sum(&ends);
            }
        }
    }

    /// The same for every job there is.
    pub fn end_every(&self) -> End {
        let jobs: Vec<String> = super::lock(&self.jobs).keys().cloned().collect();
        sum(&std::thread::scope(|s| {
            let all: Vec<_> = jobs.iter().map(|j| s.spawn(|| self.end(j))).collect();
            all.into_iter().map(|t| t.join().unwrap_or(End::NotSure)).collect::<Vec<_>>()
        }))
    }
}

/// All at the same time: each may take seconds.
fn end_all(runs: &mut [Run]) -> Vec<End> {
    std::thread::scope(|s| {
        let all: Vec<_> = runs.iter_mut().map(|r| s.spawn(|| r.is.end())).collect();
        all.into_iter().map(|t| t.join().unwrap_or(End::NotSure)).collect()
    })
}

fn sum(ends: &[End]) -> End {
    let left: Vec<i32> = ends.iter().flat_map(|e| if let End::Left(p) = e { p.clone() } else { vec![] }).collect();
    if !left.is_empty() { End::Left(left) } else if ends.contains(&End::NotSure) { End::NotSure } else { End::Gone }
}

// ---------- Windows ----------
// There the engine and its sandbox are inside WSL, where no Windows program can start. So a program built for Windows runs outside
// the sandbox, only in a project where the user turned that on, from a copy of its folder that the app makes (win/built.rs): nobody
// can swap the file after the check. What holds it is a job object, not a sandbox.

/// Whether a job of this kind gets the start tool, and if not, why. `windows_programs`: the project's switch, from the app's rules.
pub fn offered(sys: System, kind: &str, windows_programs: bool) -> Result<(), String> {
    match (sys, kind) {
        (System::X11 | System::Wayland, _) => Err("On Linux the app a run built cannot be started for its tester.".into()),
        (System::Mac, "run" | "qa") => Ok(()),
        (System::Windows, "run") if windows_programs => Ok(()),
        (System::Windows, "run") => Err("This project does not allow it: \"Built Windows programs may run outside the sandbox\" is off in Settings, Computer use.".into()),
        (System::Windows, "qa") => Err("A QA pass does not start Windows programs: they would run outside the sandbox.".into()),
        _ => Err("Only the tester of a run and a QA pass may start the app a run built.".into()),
    }
}

/// Only a program file of the worktree, in the folder that is copied, reached through no link of any kind: the copy would not
/// take one, and a link that WSL made is no link to the usual checks (a reparse point with its own tag).
fn windows_plan(a: &Ask, worktree: &Path, f: &dyn Files) -> Result<Plan, String> {
    if [&a.program, &a.folder].iter().any(|p| Path::new(p).components().any(|c| c == Component::ParentDir)) {
        return Err("A path must not go up with \"..\": name it from the worktree.".into());
    }
    let wt = f.real(worktree).ok_or("The worktree of this run is not there.")?;
    let plain = |p: &Path| windows_plain(p, &wt, f);
    let clean = |p: PathBuf| p.components().filter(|c| *c != Component::CurDir).collect::<PathBuf>();
    let folder = clean(wt.join(&a.folder));
    if !folder.starts_with(&wt) {
        return Err(format!("The folder {} is not in the worktree of this run.", a.folder));
    }
    if f.real(&folder).is_none() {
        return Err(format!("The folder {} is not there.", a.folder));
    }
    if !plain(&folder) {
        return Err(format!("The folder {} goes through a link, which is not copied. Name the folder itself.", a.folder));
    }
    if !f.is_dir(&folder) {
        return Err(format!("{} is not a folder.", a.folder));
    }
    let program = clean(folder.join(&a.program));
    if !program.starts_with(&wt) {
        return Err(format!("{} is not in the worktree of this run.", a.program));
    }
    if !program.starts_with(&folder) || program == folder {
        let named = if folder == wt { "the worktree".into() } else { format!("the folder {}", a.folder) };
        return Err(format!("{} must be in {named}, which is what is copied and started.", a.program));
    }
    if f.real(&program).is_none() {
        return Err(format!("The program {} is not there.", a.program));
    }
    if !plain(&program) {
        return Err(format!("{} goes through a link, which is not copied. Name the program file itself.", a.program));
    }
    let name = program.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if !Path::new(&name).extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        return Err(format!("{} can not be started here: only a program file (.exe) that the run built, never a script, a shortcut or an installer.", a.program));
    }
    if !f.can_run(&program) {
        return Err(format!("{} is not a file that can be run.", a.program));
    }
    if super::system::interpreters_id(&name) {
        return Err(format!("{name} runs other programs, which is not allowed here: start a program that the run built."));
    }
    let stem = name.get(..name.len() - 4).unwrap_or_default();
    if super::system::never_named(System::Windows, stem, &name) {
        return Err(format!("{name} has the name of a program that an agent may never use."));
    }
    Ok(Plan { program, script: None, folder, args: a.args.clone(), bundle: None })
}

/// Whether each step from the real worktree `wt` to `p` is itself: a link or a junction leads elsewhere, and one that Windows can
/// not follow is no path at all. Asked at the plan and again at the start, around the copy.
pub fn windows_plain(p: &Path, wt: &Path, f: &dyn Files) -> bool {
    p.starts_with(wt) && p.ancestors().take_while(|s| *s != wt).all(|s| f.real(s).is_some_and(|r| r.as_os_str().eq_ignore_ascii_case(s)))
}

/// The command line of a program and its arguments, as Windows programs split it again (CommandLineToArgvW). Err: an argument
/// that no command line can carry.
pub fn windows_line(program: &Path, args: &[String]) -> Result<String, String> {
    let program = program.to_str().filter(|p| !p.contains(['"', '\0'])).ok_or("The path of the program cannot be given to Windows.")?;
    let mut line = format!("\"{program}\"");
    for a in args {
        if a.contains('\0') {
            return Err("An argument holds a NUL, which Windows cannot be given.".into());
        }
        line.push(' ');
        if !a.is_empty() && !a.contains([' ', '\t', '"']) {
            line.push_str(a);
            continue;
        }
        line.push('"');
        // backslashes count only before a quote: there each is doubled and the quote escaped; so before the closing quote too
        let mut slashes = 0;
        for c in a.chars() {
            match c {
                '\\' => slashes += 1,
                '"' => { line.extend(std::iter::repeat_n('\\', slashes + 1)); slashes = 0; }
                _ => slashes = 0,
            }
            line.push(c);
        }
        line.extend(std::iter::repeat_n('\\', slashes));
        line.push('"');
    }
    if line.encode_utf16().count() >= 32_767 {
        return Err("The command line is longer than Windows takes.".into());
    }
    Ok(line)
}

/// What a copy may hold: the folder of a build, not a repo with all its packages.
#[derive(Clone, Copy)]
pub struct Most {
    pub bytes: u64,
    /// Files and folders.
    pub files: usize,
}

impl Most {
    pub const WINDOWS: Most = Most { bytes: 2 << 30, files: 50_000 };
}

/// Copies the folder `from` to `to`, which must not be there yet. A link of any kind in it, a file that is not plain, or more than
/// `most` is refused, and then nothing is left of the copy.
pub fn copy_folder(from: &Path, to: &Path, most: Most) -> Result<(), String> {
    use std::fs;
    let shown = |p: &Path| p.strip_prefix(from).ok().filter(|r| !r.as_os_str().is_empty()).unwrap_or(p).display().to_string();
    let failed = |p: &Path, e: std::io::Error| format!("{} could not be copied: {e}", shown(p));
    let link = |p: &Path| format!("{} is a link, which is not copied: build the program so that its folder holds the files themselves.", shown(p));
    if is_link(&fs::symlink_metadata(from).map_err(|e| failed(from, e))?) {
        return Err(link(from));
    }
    fs::create_dir(to).map_err(|e| format!("The copy could not be made: {e}"))?;
    let fill = || {
        let (mut bytes, mut files, mut dirs) = (0u64, 0usize, vec![(from.to_path_buf(), to.to_path_buf())]);
        while let Some((src, dst)) = dirs.pop() {
            for e in fs::read_dir(&src).map_err(|e| failed(&src, e))? {
                let s = e.map_err(|e| failed(&src, e))?.path();
                let d = dst.join(s.file_name().unwrap_or_default());
                files += 1;
                if files > most.files {
                    return Err(format!("The folder holds more than {} files and folders: name the folder of the build, not the worktree.", most.files));
                }
                let m = fs::symlink_metadata(&s).map_err(|e| failed(&s, e))?;
                if is_link(&m) {
                    return Err(link(&s));
                }
                if m.is_dir() {
                    fs::create_dir(&d).map_err(|e| failed(&s, e))?;
                    dirs.push((s, d));
                    continue;
                }
                if !m.is_file() {
                    return Err(format!("{} is not a plain file, which is not copied.", shown(&s)));
                }
                // no more than is left: a file may grow meanwhile
                let mut out = fs::File::create_new(&d).map_err(|e| failed(&s, e))?;
                bytes += fs::File::open(&s).and_then(|i| std::io::copy(&mut std::io::Read::take(i, most.bytes - bytes + 1), &mut out)).map_err(|e| failed(&s, e))?;
                if bytes > most.bytes {
                    return Err(format!("The folder is over {} GB: name the folder of the build, not the worktree.", most.bytes >> 30));
                }
            }
        }
        Ok(())
    };
    let done = fill();
    if done.is_err() {
        let _ = fs::remove_dir_all(to);
    }
    done
}

/// A link, a junction, a link that WSL made, or any other reparse point.
fn is_link(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    return std::os::windows::fs::MetadataExt::file_attributes(m) & 0x400 != 0;   // FILE_ATTRIBUTE_REPARSE_POINT
    #[cfg(not(windows))]
    m.file_type().is_symlink()
}

/// What a program started on Windows gets of the app's environment: what Windows and a program need to run and the proxy, then
/// the ports of the run's services. Nothing that could hold a secret or a token, and nothing of the engine's.
const WINDOWS_ENV: &[&str] = &["PATH", "PATHEXT", "SystemRoot", "SystemDrive", "windir", "ComSpec", "TEMP", "TMP", "USERPROFILE", "HOMEDRIVE",
    "HOMEPATH", "USERNAME", "USERDOMAIN", "COMPUTERNAME", "APPDATA", "LOCALAPPDATA", "ProgramData", "ALLUSERSPROFILE", "PUBLIC", "ProgramFiles",
    "ProgramFiles(x86)", "ProgramW6432", "CommonProgramFiles", "CommonProgramFiles(x86)", "CommonProgramW6432", "OS", "PROCESSOR_ARCHITECTURE",
    "PROCESSOR_IDENTIFIER", "PROCESSOR_LEVEL", "PROCESSOR_REVISION", "NUMBER_OF_PROCESSORS", "PSModulePath", "SESSIONNAME", "LOGONSERVER", "USERDOMAIN_ROAMINGPROFILE",
    "DriverData", "LANG", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"];

pub fn windows_env(all: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>, ports: &[(String, u16)]) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut env: Vec<_> = all.filter(|(k, v)| k.to_str().is_some_and(|k| WINDOWS_ENV.iter().any(|w| w.eq_ignore_ascii_case(k)))
        && !(k.to_str().is_some_and(|k| k.to_ascii_uppercase().ends_with("_PROXY")) && signs_in(&v.to_string_lossy()))).collect();
    env.extend(ports.iter().map(|(k, p)| (k.into(), p.to_string().into())));
    env
}

/// Whether a proxy address carries a user, and so maybe a password (`http://user:pass@host`): such a one is not passed on.
pub fn signs_in(proxy: &str) -> bool {
    let rest = proxy.split_once("://").map_or(proxy, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or_default().contains('@')
}

/// The piece in which a program file is read for its manifest.
const CHUNK: usize = 1 << 16;

/// Whether a program asks for administrator rights in its manifest. Without them Windows refuses to start it with no question
/// (`not_started`); an app that runs as administrator would start it so, and it is refused before that.
/// shortcut: reads a manifest that is UTF-8, as compilers write it; a UTF-16 one is caught only by Windows' refusal.
pub fn wants_admin(mut r: impl std::io::Read) -> std::io::Result<bool> {
    const ASKS: [&[u8]; 2] = [b"requireAdministrator", b"highestAvailable"];
    const KEEP: usize = 19;   // the longer one less a byte: what may go on in the next piece
    let (mut buf, mut kept) = (vec![0u8; CHUNK + KEEP], 0);
    loop {
        let n = r.read(&mut buf[kept..])?;
        if n == 0 {
            return Ok(false);
        }
        let have = kept + n;
        if ASKS.iter().any(|a| buf[..have].windows(a.len()).any(|w| w.eq_ignore_ascii_case(a))) {
            return Ok(true);
        }
        kept = have.min(KEEP);
        buf.copy_within(have - kept..have, 0);
    }
}

/// Why Windows did not start a program, for the tester.
pub fn not_started(e: &std::io::Error) -> String {
    const ERROR_ELEVATION_REQUIRED: i32 = 740;
    if e.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED) {
        "The program asks for administrator rights, so it was not started, and Windows did not ask the user.".into()
    } else {
        format!("Windows did not start the program: {e}")
    }
}

// the rules of the Mac, with paths as the Mac writes them
#[cfg(all(test, not(windows)))]
mod tests;
#[cfg(test)]
mod win_tests;
