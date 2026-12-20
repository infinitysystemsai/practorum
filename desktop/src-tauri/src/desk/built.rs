// The app that a run built, started by this app for its tester: what may be started, what runs for which job, and the end of all
// of it. How it starts and what belongs to it is the system's own part (mac/built.rs). The tester only asks: nothing it says is
// taken as it is. What runs is looked at again before each act (own.rs), so a file changed after the check here gains nothing.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use super::system::System;

/// What the tester asks for.
pub struct Ask {
    /// A path in the worktree, or the name of an interpreter.
    pub program: String,
    /// Where it starts, in the worktree; "": the worktree.
    pub folder: String,
    pub args: Vec<String>,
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
    /// A program on the user's PATH.
    fn which(&self, name: &str) -> Option<PathBuf>;
}

/// Programs that run the file named first in their arguments, without the endings and versions a name may have.
const RUN_A_FILE: &[&str] = &["python", "pythonw", "pypy", "node", "nodejs", "bun", "ruby", "perl", "lua", "luajit", "wish", "dotnet", "mono", "java", "electron"];

fn plain(program: &Path) -> String {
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
        return Ok(Plan { program, script: None, folder, args: a.args.clone() });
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
    Ok(Plan { program, script: Some(script), folder, args })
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
    /// Whether a process is this program or something that it started, as the system tells it. Not sure: no.
    fn mine(&self, pid: i32) -> bool;
    /// Ends every process of it, children too. Where not all is gone, it is tried again at the latest when the app starts.
    fn end(&mut self) -> End;
}

/// Programs of one job at the same time.
const MOST: usize = 3;
const OVER: &str = "This job is over.";

struct Run {
    plan: Plan,
    is: Box<dyn Started>,
}

#[derive(Default)]
struct Job {
    over: bool,
    runs: Vec<Run>,
}

/// What runs for which job, by the job's id.
#[derive(Default)]
pub struct Runs(Mutex<HashMap<String, Job>>);

impl Runs {
    fn with<T>(&self, job: &str, f: impl FnOnce(&mut Job) -> T) -> T {
        f(super::lock(&self.0).entry(job.into()).or_default())
    }

    /// Starts a program for a job: its process and when that began. The same program again ends the first one. `go` takes seconds;
    /// nothing is locked meanwhile, so a Stop does not wait for it, and what starts after the Stop is ended here.
    pub fn start(&self, job: &str, plan: Plan, go: impl FnOnce(&Plan) -> Result<Box<dyn Started>, String>) -> Result<(i32, u64), String> {
        let mut old = self.with(job, |j| {
            if j.over {
                return Err(OVER.to_string());
            }
            let same = |r: &Run| (&r.plan.program, &r.plan.script) == (&plan.program, &plan.script);
            let full = j.runs.iter().filter(|r| !same(r)).count() >= MOST;
            // with no place left, also those whose own process has ended
            let (old, keep): (Vec<_>, _) = std::mem::take(&mut j.runs).into_iter().partition(|r| same(r) || full && !r.is.mine(r.is.pid()));
            j.runs = keep;
            Ok(old)
        })?;
        // one that did not end goes back to the others: it is still this job's, and is ended again with it
        old.retain_mut(|r| r.is.end() != End::Gone);
        let stuck = !old.is_empty();
        let full = self.with(job, |j| {
            j.runs.append(&mut old);
            j.runs.len() >= MOST
        });
        if stuck {
            return Err("The program that was started before did not end, so nothing was started.".into());
        }
        if full {
            return Err(format!("At most {MOST} programs run at once. Start one of them again to end the one that runs."));
        }
        let new = Run { is: go(&plan)?, plan };
        let is = (new.is.pid(), new.is.started());
        let mut new = Some(new);
        self.with(job, |j| if !j.over { j.runs.extend(new.take()) });
        if new.is_some() {   // dropped here, so it ends
            return Err(OVER.into());
        }
        Ok(is)
    }

    /// Whether a process is a program of this job, or something one of them started.
    pub fn mine(&self, job: &str, pid: i32) -> bool {
        super::lock(&self.0).get(job).is_some_and(|j| j.runs.iter().any(|r| r.is.mine(pid)))
    }

    /// The job is over or was stopped: all of it ends, and nothing starts for it any more. What is not surely gone is kept: called
    /// again, this tries again.
    pub fn end(&self, job: &str) -> End {
        let mut runs = self.with(job, |j| {
            j.over = true;
            std::mem::take(&mut j.runs)
        });
        let ends = end_all(&mut runs);
        let mut ends_of = ends.iter();
        runs.retain(|_| ends_of.next() != Some(&End::Gone));
        self.with(job, |j| j.runs.append(&mut runs));
        sum(&ends)
    }

    /// The same for every job there is.
    pub fn end_every(&self) -> End {
        let jobs: Vec<String> = super::lock(&self.0).keys().cloned().collect();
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

#[cfg(test)]
#[path = "built/tests.rs"]
mod tests;
