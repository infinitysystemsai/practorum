// The app that a run built, for its tester: what of a job lets it start one (its record, the app's own notes, the user's rules),
// what each process is to a job, the pictures its tester keeps, and the end of all of it. What may start is said in built.rs,
// what is own in own.rs; how, in the system's own part.

use std::fs::File;
use std::io::ErrorKind;

use super::built::{self, Ask, End, For, Host, Runs};
use super::driver::AppId;
use super::jobs::{JobFile, Live, OVER};
use super::own::{own, Own};
use super::session::Starting;
use super::system::never_named;
use super::*;

/// The pictures one job keeps (practorum/desk_job.py PICTURES).
const PICTURES: u8 = 10;
/// What the programs of one job may print to: one file for each start.
const LOGS: u32 = 200;
/// How long the app waits for the end of the programs when it quits; they end without it too.
const QUITS: Duration = Duration::from_secs(3);
const HIDES: &str = "This run hides a secret from its agent, so the app it built is not started here.";
const HIDES_UNKNOWN: &str = "It is not known whether this run hides a secret from its agent, so the app it built is not started here.";

pub(super) struct Programs {
    sys: System,
    state: PathBuf,
    pub(super) runs: Runs,
    /// None: nothing can be started on this system.
    host: Option<Box<dyn Host>>,
}

/// None in the tests: they start nothing on this computer, unless one gives its own.
fn host() -> Option<Box<dyn Host>> {
    #[cfg(all(target_os = "macos", not(test)))]
    return Some(Box::new(mac::built::Disk));
    #[cfg(all(windows, not(test)))]
    return Some(Box::new(win::built::Disk));
    #[cfg(any(test, not(any(target_os = "macos", windows))))]
    None
}

impl Programs {
    pub(super) fn new(sys: System, state: &Path) -> Programs {
        Programs::with(sys, state, host())
    }

    pub(super) fn with(sys: System, state: &Path, host: Option<Box<dyn Host>>) -> Programs {
        Programs { sys, state: state.into(), runs: Runs::default(), host }
    }

    fn start(&self, job: &str, ask: &Ask, worktree: &Path, ports: &[(String, u16)], log: File) -> Result<(i32, u64), String> {
        let host = self.host.as_deref().ok_or("There is nothing to start it with here.")?;
        let plan = built::plan(self.sys, ask, worktree, host.files())?;
        self.runs.start(job, plan, host.files(), |p| host.start(For { state: &self.state, job, worktree, hides: Some(false), ports, log }, p))
    }

    /// `worktree`: its real path. Err: nobody may use it.
    fn own(&self, job: &str, app: &AppId, worktree: &Path) -> Result<Own, String> {
        let gone = || format!("{} does not run any more", app.name);
        let host = self.host.as_deref().ok_or_else(gone)?;
        let p = host.proc_of(app.pid, &|pid| self.runs.mine(job, pid)).filter(|p| p.mine && p.started == app.started).ok_or_else(gone)?;
        let ids = self.runs.ids(job, &p, &host.told_id(app.pid));
        if ids.never(self.sys, &app.name) || never_named(self.sys, &app.name, &app.id) {
            return Err(format!("{} is never used by an agent", app.name));
        }
        let copies = host.copies(&self.state, job);
        Ok(own(&p, worktree, &copies.canonicalize().unwrap_or(copies), &ids, &|id| host.installed(id, worktree, &self.state)))
    }

    /// The job is over: all that it started ends, and nothing starts for it any more. It takes seconds, so nobody waits for it.
    pub(super) fn end_soon(self: &Arc<Self>, job: &str) {
        let (me, job) = (self.clone(), job.to_string());
        std::thread::spawn(move || {
            // what is left after that ends when the app quits, or at its next start
            for _ in 0..10 {
                if me.runs.end(&job) == End::Gone {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }

    pub(super) fn sweep(&self) {
        self.host.iter().for_each(|h| h.sweep(&self.state));
    }

    pub(super) fn quit(self: &Arc<Self>) {
        let (me, (done, ended)) = (self.clone(), channel());
        std::thread::spawn(move || { me.runs.end_every(); let _ = done.send(()); });
        let _ = ended.recv_timeout(QUITS);
    }
}

/// The ports of the run's services, as the engine named them. What is no such name or number is left out: it goes into the
/// environment of the program.
fn ports(j: &JobFile) -> Vec<(String, u16)> {
    let name = |n: &str| n.strip_prefix("PRACTORUM_PORT_").is_some_and(|r| !r.is_empty() && r.len() <= 64 && r.bytes().all(|b| matches!(b, b'A'..=b'Z' | b'0'..=b'9' | b'_')));
    j.ports.iter().filter(|(n, _)| name(n)).filter_map(|(n, p)| Some((n.clone(), p.parse().ok().filter(|p| *p > 0)?))).collect()
}

impl App {
    /// The worktree of a job, as its engine named it, and its real path. The record names it, so it counts only where the app itself
    /// knows one: in the folder of the run, or the one the QA pass was started for.
    fn worktree_of(&self, j: &JobFile) -> Result<(PathBuf, PathBuf), String> {
        let named = PathBuf::from(crate::wsl::from_wsl(&j.worktree));
        let real = named.canonicalize().ok().filter(|_| named.is_absolute()).filter(|real| match j.kind.as_str() {
            "run" => Path::new(&crate::wsl::from_wsl(&j.space)).canonicalize().is_ok_and(|s| real.parent() == Some(&s.join("worktrees"))),
            "qa" => self.pass_worktree(&j.token).is_some_and(|w| w == *real),
            _ => false,
        });
        real.map(|real| (named, real)).ok_or("The worktree of this job is not where Practorum made it.".into())
    }

    /// Whether the run hides a secret: by the user's own list of them, and by what the engine did when it started. None: not known.
    fn hides(&self, j: &JobFile, repo: &Path) -> Option<bool> {
        let kinds: &[&str] = if j.kind == "qa" { &["qa"] } else { &["build", "automation"] };
        match (crate::run_secrets::hides(&self.state.join("run-secrets.json"), kinds, repo), j.hides) {
            (Some(false), Some(false)) => Some(false),
            (Some(true), _) | (_, Some(true)) => Some(true),
            _ => None,
        }
    }

    /// Whether the agent of a job may use what the run built, now: the worktree, as in `worktree_of`. Asked before each act too, so
    /// a switch the user turns off counts at once.
    fn builds(&self, live: &Live) -> Result<(PathBuf, PathBuf), String> {
        built::offered(self.sys, &live.file.kind, self.rules.rules().project(&live.project).windows_programs)?;
        self.worktree_of(&live.file)
    }

    /// The same for a start. For the handshake: why its agent does not get the tool.
    pub(super) fn may_start(&self, live: &Live) -> Result<PathBuf, String> {
        let (named, _) = self.builds(live)?;
        match self.hides(&live.file, &live.repo) {
            Some(false) => Ok(named),
            Some(true) => Err(HIDES.into()),
            None => Err(HIDES_UNKNOWN.into()),
        }
    }

    /// The user turned off what lets the programs of this job run.
    pub(super) fn built_over(&self, id: &str) -> bool {
        self.programs.runs.any(id) && self.job_live(id).is_ok_and(|l| self.builds(&l).is_err())
    }

    pub(super) fn own_app(&self, owner: &Owner, app: &AppId) -> Result<Own, String> {
        let Some(whose) = Some(app.pid).filter(|p| *p > 0).and_then(|p| self.programs.runs.whose(p)) else { return Ok(Own::No) };
        match owner {
            Owner::Job(id) if *id == whose => {
                let (_, worktree) = self.builds(&self.job_live(id)?)?;
                self.programs.own(id, app, &worktree)
            }
            _ => Err(format!("{} was started for the test of a run, and only its tester may use it", app.name)),
        }
    }

    pub(super) fn starts_built(&self, owner: &Owner, ask: &Ask) -> Result<Starting, String> {
        let live = match owner {
            Owner::Job(id) => self.job_live(id)?,
            Owner::Chat(_) => return Err("Only the tester of a run and a QA pass may start the app a run built.".into()),
        };
        let worktree = self.may_start(&live)?;
        let out = self.folder(owner).and_then(|d| { d.make("out"); d.sub("out") }).ok_or("The folder for what it prints could not be made.")?;
        let (name, log) = (1..=LOGS).find_map(|n| match out.create(&format!("{n}.log")) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => None,
            made => Some(made.map(|f| (format!("{n}.log"), f))),
        }).ok_or("Too many programs were started in this job.")?.map_err(|e| format!("The file for what it prints could not be made: {e}."))?;
        let path = self.jobs_dir().join(&live.file.id).join("desk/out").join(name);
        let (programs, ask, ports, (done, answer)) = (self.programs.clone(), ask.clone(), ports(&live.file), channel());
        std::thread::spawn(move || done.send(programs.start(&live.file.id, &ask, &worktree, &ports, log)));
        Ok(Starting { log: crate::wsl::to_wsl(&path.to_string_lossy()), answer })
    }

    /// Outside every folder that an agent reaches, in a new file each: the tester can neither make one nor lead it elsewhere. The
    /// engine takes it from there (practorum/desk_job.py `used`).
    pub(super) fn job_keeps(&self, id: &str, app: &str, scenario: u8, note: &str, jpeg: &[u8]) -> Result<u8, String> {
        self.builds(&self.job_live(id)?)?;
        let dir = Folder::open(&self.jobs_dir()).filter(|_| self.has_record(id)).ok_or(OVER)?;
        let name = format!("{id}.pictures");
        dir.make(&name);
        let to = dir.sub(&name).ok_or("The folder for pictures could not be made.")?;
        for n in 1..=PICTURES {
            let file = format!("{n}.jpg");
            let made = match to.create(&file) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                made => made.and_then(|mut f| f.write_all(jpeg)),
            };
            if let Err(e) = made {
                to.remove(&file);
                return Err(format!("The picture could not be kept: {e}."));
            }
            self.job_writes(id, json!({ "at": seconds(), "kind": "picture", "n": n, "scenario": scenario, "note": note, "app": app }));
            return Ok(n);
        }
        Err(format!("{PICTURES} pictures are kept already, and no more are. Say in words what you saw."))
    }
}
