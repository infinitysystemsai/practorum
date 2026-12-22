// Background mode in a run, a QA pass and an app task. Their agent runs in the engine's sandbox, so the engine opens a job for it
// (practorum/desk_job.py): a record `<state>/desk-jobs/<id>.json` and a folder `<id>/` for the requests. No sandboxed command
// reaches the records, and only the job's own agent its folder. This app finds the record, judges it and answers in
// `<id>.app.json`; from then on the job is to `Desk` what the turn of a chat is, until its record goes or something in `still`
// is not so any more. A record says what the job is, never what it may do: that is in the user's rules. Whose it is, and whether
// its agent is in the sandbox and reads no text from outside, the app takes from its own notes (`Own`): the record may only say no.

use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;

use super::rules::{project_of, App as Listed, Nobody, Rules, Scope, Tied};
use super::session::Before;
use super::*;

/// Whose agent it is: a chat's, or a job's. With the id.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Owner {
    Chat(String),
    Job(String),
}

impl Owner {
    /// For a text to its agent.
    pub fn word(&self) -> &'static str {
        match self {
            Owner::Chat(_) => "chat",
            Owner::Job(_) => "job",
        }
    }
    pub fn over(&self) -> &'static str {
        match self {
            Owner::Chat(_) => "This turn is over.",
            Owner::Job(_) => OVER,
        }
    }
}

#[cfg(test)]
impl From<&str> for Owner {
    fn from(chat: &str) -> Owner {
        Owner::Chat(chat.into())
    }
}

pub(super) const OVER: &str = "This job is over.";
/// Also the beginning of what `Desk` says then.
pub(super) const STOPPED: &str = "The user pressed Stop. Do not use these tools again in this turn.";
const UNREADABLE: &str = "Practorum could not read what this job is. It may be older than the engine: update it.";
const FILE_MAX: u64 = 64 * 1024;
/// An app task whose text, repo, engine or trigger is not what the user saved in the app.
pub(super) const CHANGED: &str = "This automation changed. Open it and save it again.";
/// Refusals in a job's log: an agent can make any number of them. What was done is always written.
const LOG_MAX: u64 = 1 << 20;
/// How often an open job is judged again: its engine may have been killed, or the run paused.
const AGAIN: Duration = Duration::from_secs(1);

/// The record of the engine. What else is in it counts for nothing.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct JobFile {
    pub id: String,
    pub kind: String,
    pub space: String,
    pub repo: String,
    pub worktree: String,
    pub automation: Option<String>,
    pub outside: bool,
    pub sandbox: bool,
    pub brief_sha: String,
    /// What this app gave a QA pass when it started it.
    #[serde(default)]
    pub token: String,
    pub engine_pid: i32,
    pub engine_started: u64,
    /// Its agent's process, once it runs: the pid, and when it started (as `started` gives it).
    pub tester: Option<(i32, u64)>,
    /// Whether its agent program keeps a tool call open while the user is asked. Not said: it does not, so Wait acts as Skip.
    #[serde(default)]
    pub can_wait: bool,
    /// Whether the engine hides a secret from the agents of this run. Not said: not known.
    #[serde(default)]
    pub hides: Option<bool>,
    /// The ports of the run's services, by their variable.
    #[serde(default)]
    pub ports: BTreeMap<String, String>,
}

/// The apps on the list for this job, or why its agent may not use any app. `project`: as `project_for_rules` gives it.
fn apps_of(sys: System, rules: &Rules, j: &JobFile, project: &Path) -> Result<Vec<Listed>, String> {
    if j.kind != "task" {
        if !rules.project(project).testers {
            return Err("Testers may not use apps on this computer in this project.".into());
        }
        // it reads what a stranger wrote, so whatever the lists say it gets only the app that was built
        if j.kind == "qa" {
            return super::built::offered(sys, "qa", false).map(|()| vec![]);
        }
        return Ok(rules.apps_for(&Scope::Run { project }));
    }
    let apps = rules.apps_for(&Scope::Automation { name: j.automation.as_deref().unwrap_or(""), project });
    if apps.is_empty() { Err("No app is on the list for this automation.".into()) } else { Ok(apps) }
}

/// What happens to an act of this job that needs a yes.
fn nobody_of(rules: &Rules, j: &JobFile) -> Nobody {
    let n = match j.kind.as_str() {
        "run" => rules.nobody_for(None),
        "task" => rules.nobody_for(j.automation.as_deref()),
        _ => Nobody::Skip,   // a QA pass reads what a stranger wrote
    };
    // an agent program that does not keep the call open would ask again and again, at a cost: Settings says so
    if n == Nobody::Wait && !j.can_wait { Nobody::Skip } else { n }
}

/// The engine reads `<id>.app.json` while the jobs thread and the requests thread both write it: one change at a time.
static APP_JSON: Mutex<()> = Mutex::new(());

/// A question that waited is over: the clocks of the engine run again. What it was about, when one was open.
fn wait_ends(v: &mut Map<String, Value>) -> Option<Value> {
    v.remove("waiting_since")?;
    v.remove("asked")
}

/// What the agent is told when this app quit while its question waited.
const CLOSED: &str = "Practorum was closed while the question waited for the user.";

/// The rules know a project by the main folder of its repo.
fn project_for_rules(repo: &Path) -> PathBuf {
    project_of(repo).unwrap_or_else(|| repo.into())
}

/// What this app knows of a run, a QA pass or an app task from its own notes.
#[derive(Clone, Debug, PartialEq)]
pub struct Own {
    pub repo: PathBuf,
    pub sandbox: bool,
    pub outside: bool,
    /// The user pressed Stop and did not allow it again.
    pub stopped: bool,
}

/// What the app knows besides the record; a fake in the tests.
pub trait Facts {
    fn sys(&self) -> System {
        System::here()
    }
    /// A process that started at that time still runs.
    fn alive(&self, pid: i32, started: u64) -> bool;
    /// What this app started and whose engine asks; None: not so.
    fn own(&self, j: &JobFile) -> Option<Own>;
    /// As the run's page says it, for a run whose engine lives.
    fn run_state(&self, space: &str) -> &'static str;
    fn trusted(&self, repo: &Path) -> bool;
    fn locked(&self) -> bool;
    fn about(&self) -> Option<About>;
    /// What the saved automation of an app task is now, with the hash of the text its engine sends. None: there is none.
    fn task(&self, _: &JobFile) -> Option<Tied> {
        None
    }
}

const LOCKED: &str = "The screen was locked.";

/// Whether a job may begin: its project, or why not, in words for the user.
pub fn check(j: &JobFile, rules: &Rules, w: &dyn Facts) -> Result<PathBuf, String> {
    let repo = still(j, rules, w)?;
    match w.about() {
        None => return Err("Practorum cannot use other apps on this computer.".into()),
        Some(a) if !a.look || (j.kind == "task" && !a.act) => return Err(a.why()),   // an app task that cannot act is nothing
        // macOS says it at the first look only (mac/mod.rs `about`): a user test would fail for a permission the user did not give
        Some(a) if j.kind != "task" && w.sys() == System::Mac && !a.missing.is_empty() => return Err(a.why()),
        Some(_) => {}
    }
    if w.locked() {
        return Err(LOCKED.into());
    }
    Ok(repo)
}

/// What must stay so while the job is open. (The screen may lock meanwhile: see `jobs_round`.)
fn still(j: &JobFile, rules: &Rules, w: &dyn Facts) -> Result<PathBuf, String> {
    let no = |t: &str| Err(t.to_string());
    if !matches!(j.kind.as_str(), "run" | "qa" | "task") {
        return no("This version of Practorum does not know this kind of job.");
    }
    if !w.alive(j.engine_pid, j.engine_started) {
        return no(OVER);
    }
    let Some(own) = w.own(j) else {
        return Err(format!("Practorum did not start this {}.", match j.kind.as_str() { "run" => "run", "qa" => "QA pass", _ => "app task" }));
    };
    if !(j.sandbox && own.sandbox) {
        return no("Using apps on this computer needs the sandbox.");
    }
    if j.outside || own.outside {
        return no("This job holds text from outside, so its agent may not use apps on this computer.");
    }
    if own.stopped {
        return no(STOPPED);
    }
    if j.kind == "run" {
        match w.run_state(&j.space) {
            "running" | "merge_waiting" => {}
            "paused" => return no("The run was paused."),
            "awaiting" => return no("The plan of this run waits for your approval."),
            _ => return no("The run was over."),
        }
    }
    if !w.trusted(&own.repo) {
        return no("The folder of this project is not trusted.");
    }
    apps_of(w.sys(), rules, j, &project_for_rules(&own.repo))?;
    if j.kind == "task" {
        let saved = j.automation.as_deref().and_then(|a| rules.automations.get(a)?.tied.as_ref());
        if saved.is_none() || saved != w.task(j).as_ref() {
            return no(CHANGED);
        }
    }
    Ok(own.repo)
}

// ---------- the facts ----------

/// This app, and what drives the other apps here, if anything does.
pub(super) struct Here<'a>(pub &'a App, pub Option<&'a Arc<Desk>>);

impl Facts for Here<'_> {
    fn sys(&self) -> System {
        self.0.sys
    }
    fn alive(&self, pid: i32, started: u64) -> bool {
        self::started(pid) == Some(started)
    }
    fn own(&self, j: &JobFile) -> Option<Own> {
        match j.kind.as_str() {
            "run" => self.0.own_run(j),
            "qa" => self.0.own_pass(j),
            "task" => self.0.own_task(j),
            _ => None,
        }
    }
    fn run_state(&self, space: &str) -> &'static str {
        // `still` and `own_run` have just seen its engine, so no `ps` runs for it
        crate::run_state_unlocked(Path::new(&crate::wsl::from_wsl(space)), |_| true)
    }
    fn trusted(&self, repo: &Path) -> bool {
        crate::permissions::trusted(&self.0.state, repo)
    }
    fn locked(&self) -> bool {
        self.1.is_some_and(|d| d.locked())
    }
    fn about(&self) -> Option<About> {
        self.1.map(|d| d.about())
    }
    fn task(&self, j: &JobFile) -> Option<Tied> {
        let entry = crate::automations(&self.0.state).remove(j.automation.as_deref()?)?;
        Some(Tied::of(&entry, &j.brief_sha))
    }
}

/// When a process started, as practorum/desk_job.py `proc_started` reads it. The engine runs in WSL on Windows.
fn started(pid: i32) -> Option<u64> {
    if pid <= 1 {
        return None;
    }
    #[cfg(target_os = "macos")]
    return mac::ax::started(pid);
    #[cfg(target_os = "linux")]
    return stat_started(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?);
    #[cfg(windows)]
    return stat_started(&crate::wsl::linux_proc(pid, "stat")?);
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    None
}

/// The start of a process in its `/proc/<pid>/stat`. The name in it may hold spaces and brackets.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn stat_started(stat: &str) -> Option<u64> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
}

// ---------- what this app started, and the user's Stop ----------

/// A QA pass this app started and that runs now.
pub(super) struct Pass {
    own: Own,
    /// The real path of the pull request's worktree.
    worktree: PathBuf,
    /// The one job it opened.
    job: Option<String>,
}

/// What the user's Stop for everything holds back, in `<state>/desk-stopped.json`: each run there was then, until the user allows
/// it again, and each automation that worked then, until it ends.
#[derive(Default)]
pub(super) struct Stops {
    /// Seconds since 1970.
    at: f64,
    runs: HashSet<PathBuf>,
    /// The notes on the runs could not be read: each one is held, and they come into `runs` when they can be.
    unread: bool,
}

/// Ends with the QA pass.
pub(crate) struct PassGuard(pub String);

impl Drop for PassGuard {
    fn drop(&mut self) {
        lock(&APP.passes).remove(&self.0);
    }
}

impl App {
    fn own_run(&self, j: &JobFile) -> Option<Own> {
        let space = crate::wsl::from_wsl(&j.space);
        let real = Path::new(&space).canonicalize().ok().filter(|_| crate::valid_space(&space))?;
        // the last note for it counts, as in practorum/space.py own_run. One without settings is from an older version: no sandbox known
        let notes = fs::read_to_string(self.state.join("own-runs.txt")).ok()?;
        let note = notes.lines().rev().map(|l| l.split_once('\t').unwrap_or((l, ""))).find(|l| Path::new(&crate::wsl::from_wsl(l.0)) == real)?.1;
        let note: Value = serde_json::from_str(note).unwrap_or_default();
        crate::read_pid(&real.join("run.pid")).filter(|pid| pid.checked_abs() == Some(j.engine_pid))?;
        let stopped = self.with_stops(|_, s| s.holds(&real));
        Some(Own { repo: real.parent()?.parent()?.into(), sandbox: note["sandbox"] == true, outside: note["automation"]["outside"] == true, stopped })
    }

    /// Its token counts for the first job that brings it.
    fn own_pass(&self, j: &JobFile) -> Option<Own> {
        let mut all = lock(&self.passes);
        let pass = all.get_mut(&j.token)?;
        (pass.job.get_or_insert_with(|| j.id.clone()) == &j.id).then(|| pass.own.clone())
    }

    /// The process that holds the lock of an automation works for it (practorum/automations.py `_take_lock`).
    fn own_task(&self, j: &JobFile) -> Option<Own> {
        let name = j.automation.as_deref()?;
        let saved = crate::automations(&self.state);
        let entry = saved.get(name).filter(|e| e["does"] == "app-task")?;
        let file = self.state.join("automations").join(format!("{name}.lock"));
        crate::number_in(&file).filter(|pid| *pid == j.engine_pid)?;
        let began = fs::metadata(&file).and_then(|m| m.modified()).ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs_f64();
        let repo = Path::new(entry["repo"].as_str()?).canonicalize().ok()?;
        // the sandbox: an app task has no switch for it, and its engine starts no agent without one
        Some(Own { repo, sandbox: true, outside: from_outside(&saved, name), stopped: self.with_stops(|_, s| began <= s.at) })
    }

    pub(super) fn pass_worktree(&self, token: &str) -> Option<PathBuf> {
        lock(&self.passes).get(token).map(|p| p.worktree.clone())
    }

    pub(super) fn pass_starts(&self, token: &str, repo: &Path, worktree: &Path, outside: bool) {
        let own = Own { repo: repo.into(), sandbox: true, outside, stopped: false };   // practorum/qa.py runs in no other way
        lock(&self.passes).insert(token.into(), Pass { own, worktree: worktree.into(), job: None });
    }

    fn with_stops<T>(&self, f: impl FnOnce(&Path, &mut Stops) -> T) -> T {
        let file = self.state.join("desk-stopped.json");
        let mut s = lock(&self.stops);
        let s = s.get_or_insert_with(|| {
            let v = match fs::symlink_metadata(&file) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stops::default(),
                _ => read_plain(&file, META_MAX).filter(|v| v["runs"].is_array()),
            };
            match v {
                Some(v) => Stops { at: v["at"].as_f64().unwrap_or(0.0), runs: v["runs"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect(), unread: false },
                None => Stops { at: seconds(), unread: true, ..Default::default() },   // damaged: as if the user had just pressed it
            }
        });
        if s.unread && s.read(&self.state) {
            let _ = s.save(&file);
        }
        f(&file, s)
    }

    /// The user's Stop for everything holds each run, QA pass and app task there is now. It counts also when the file cannot be
    /// written.
    pub(super) fn jobs_hold(&self) -> Result<(), String> {
        lock(&self.passes).values_mut().for_each(|p| p.own.stopped = true);
        self.halts.fetch_add(1, Ordering::Relaxed);   // a job that was judged until now does not open while the notes are read
        let saved = self.with_stops(|file, s| {
            s.at = seconds();
            s.read(&self.state);
            s.save(file)
        });
        self.halts.fetch_add(1, Ordering::Relaxed);   // nor one that was judged without them
        saved
    }

    /// Then the open jobs end. A job that opens from `jobs_hold` on sees the Stop itself (`job_opens`). Gives how many there were.
    /// This app quits: what waits for the user ends as it would at the next start, so no agent waits for hours meanwhile. Each open job
    /// gets a no: that its agent has no tools from here on is none of its doing. The next start answers again; "wait" is for it.
    pub(super) fn jobs_quit(&self) {
        let ids: Vec<(String, bool)> = lock(&self.jobs).iter().map(|(id, o)| (id.clone(), o.is.is_ok())).collect();
        for (id, open) in ids {
            if let Some(asked) = self.job_asks(&id).then(|| self.app_json(&id, wait_ends)).flatten() {
                self.closed_while_asked(&id, &asked, true);
            }
            if open && self.has_record(&id) {
                self.app_json(&id, |v| v.extend([("ok".into(), json!(false)), ("why".into(), json!("Practorum was closed."))]));
            }
        }
    }

    pub(super) fn jobs_stop(&self) -> usize {
        let open = self.jobs_open();
        for (owner, _) in &open {
            if let Owner::Job(id) = owner { self.job_stop(id); }
        }
        open.len()
    }

    /// The user's Stop for one job: it ends, and its engine learns it. Its run or automation goes on without apps. Whether it was open.
    pub(super) fn job_stop(&self, id: &str) -> bool {
        match lock(&self.jobs).get_mut(id) {
            Some(o) if o.is.is_ok() => o.is = Err(STOPPED.into()),
            _ => return false,
        }
        self.programs.end_soon(id);
        self.job_answer(id, &Err(STOPPED.into()), None);
        true
    }

    /// The user allows a run again after a Stop. What its rules say stays as it is.
    pub(super) fn run_allowed(&self, space: &str) -> Result<(), String> {
        crate::own_run_in(&self.state, space)?;
        let real = Path::new(space).canonicalize().map_err(|e| e.to_string())?;
        self.with_stops(|file, s| {
            if !s.runs.remove(&real) {
                return Ok(());
            }
            s.save(file).inspect_err(|_| _ = s.runs.insert(real))
        })
    }

    pub(super) fn run_stopped(&self, space: &str) -> bool {
        Path::new(space).canonicalize().is_ok_and(|real| self.with_stops(|_, s| s.holds(&real)))
    }
}

impl Stops {
    fn holds(&self, run: &Path) -> bool {
        self.unread || self.runs.contains(run)
    }
    /// Holds each run there is now, beside those held already. Whether the notes could be read.
    fn read(&mut self, state: &Path) -> bool {
        let runs = crate::read_own_runs(state);
        self.unread = runs.is_none();
        self.runs.extend(runs.into_iter().flatten());
        !self.unread
    }
    /// Without `runs` the next start takes the file as damaged, which holds all.
    fn save(&self, file: &Path) -> Result<(), String> {
        crate::permissions::write_json(file, &json!({ "at": self.at, "runs": (!self.unread).then_some(&self.runs) }))
    }
}

/// Whether text from outside may start this automation. One that follows another has the text of that one.
fn from_outside(saved: &Map<String, Value>, name: &str) -> bool {
    let mut at = name;
    for _ in 0..20 {   // a chain is as long as the user made it, and a damaged file may hold a ring
        let Some(entry) = saved.get(at) else { return true };
        match entry["kind"].as_str() {
            Some("cron" | "watch" | "git-hook") => return false,
            Some("after") => at = entry["after"].as_str().unwrap_or(""),
            _ => return true,
        }
    }
    true
}

// ---------- the jobs of this app ----------

/// A job this app saw.
pub(super) struct Open {
    n: u64,
    /// Seconds since 1970.
    since: f64,
    /// When it is judged again, in the time of `World::now`.
    next: Duration,
    /// Its process, and when that started. None: the record could not be read.
    engine: Option<(i32, u64)>,
    /// Err: why its agent may do nothing (more).
    is: Result<Live, String>,
    /// An app task: its log says what was done in words. The one of a run or a QA pass goes into its record, so it has none.
    task: bool,
}

#[derive(Clone)]
pub(super) struct Live {
    pub(super) file: JobFile,
    pub(super) repo: PathBuf,
    pub(super) project: PathBuf,
    title: String,
    /// It got the longer tool limit when it opened: only then may a question wait for the user, for the limit stays.
    waits: bool,
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 12 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl App {
    pub(super) fn jobs_dir(&self) -> PathBuf {
        self.state.join("desk-jobs")
    }

    /// The ids that have a record.
    fn job_records(&self) -> HashSet<String> {
        let names = Folder::open(&self.jobs_dir()).map(|d| d.names()).unwrap_or_default();
        names.iter().filter_map(|n| n.strip_suffix(".json")).filter(|id| valid_id(id)).map(String::from).collect()
    }

    fn job_file(&self, id: &str) -> Option<JobFile> {
        let v = read_plain(&self.jobs_dir().join(format!("{id}.json")), FILE_MAX)?;
        serde_json::from_value::<JobFile>(v).ok().filter(|j| j.id == id)
    }

    /// When the app starts: what is left of jobs whose engine is gone. What the Inbox shows is no job's.
    pub(super) fn jobs_left(&self, w: &dyn Facts) {
        let Some(dir) = Folder::open(&self.jobs_dir()) else { return };
        for name in dir.names() {
            let id = name.split('.').next().unwrap_or("");
            if !valid_id(id) || self.job_file(id).is_some_and(|j| w.alive(j.engine_pid, j.engine_started)) {
                continue;
            }
            let p = self.jobs_dir().join(&name);
            let is_dir = fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir());
            let _ = if is_dir { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
        }
    }

    /// One look at the records: new jobs are judged and answered, open ones judged again. Gives the numbers of those that ended.
    /// Only one thread calls it, and no lock is held while `w` is asked.
    pub(super) fn jobs_round(&self, w: &dyn Facts) -> Vec<u64> {
        let (there, now, rules) = (self.job_records(), self.now(), self.rules.rules());
        let known: Vec<_> = lock(&self.jobs).iter()
            .map(|(id, o)| (id.clone(), o.n, o.is.as_ref().ok().map(|l| l.file.clone()), now >= o.next, o.engine)).collect();
        for id in there.iter().filter(|id| !known.iter().any(|k| k.0 == **id)) {
            self.job_opens(id, &rules, w);
        }
        let mut ended = vec![];
        for (id, n, file, due, engine) in known {
            let Some(file) = file else {
                if !there.contains(&id) && fs::symlink_metadata(self.jobs_dir().join(&id)).is_err() {
                    lock(&self.jobs).remove(&id);
                } else if due {
                    if let Some(o) = lock(&self.jobs).get_mut(&id) {
                        o.next = now + AGAIN;
                    }
                    if !there.contains(&id) || engine.is_some_and(|(pid, at)| !w.alive(pid, at)) {   // nobody waits for an answer any more
                        self.clear_answers(&Owner::Job(id));
                    }
                }
                continue;
            };
            let why = if !there.contains(&id) {
                OVER.into()
            } else if !due {
                continue;
            } else {
                // the engine may add the agent's process, and nothing else
                let same = |now: &JobFile| JobFile { tester: None, ..now.clone() } == JobFile { tester: None, ..file.clone() };
                let judged = match self.job_file(&id).filter(same) {
                    // the gate refuses each act then, and the engine would take that for a test that failed. Not while a question
                    // waits: the user is away, and nothing is refused
                    Some(now) => self.jobs_may().and_then(|()| still(&now, &rules, w)).and_then(|_| {
                        if now.kind != "task" && w.locked() && !self.job_asks(&id) { Err(LOCKED.into()) } else { Ok(now) }
                    }),
                    None => Err(UNREADABLE.into()),
                };
                match judged {
                    Ok(file) => {
                        if let Some(Open { next, is: Ok(live), .. }) = lock(&self.jobs).get_mut(&id) {
                            (*next, live.file) = (now + AGAIN, file);
                        }
                        if self.built_over(&id) {
                            self.programs.end_soon(&id);
                        }
                        continue;
                    }
                    Err(why) => why,
                }
            };
            let gone = !there.contains(&id) || !w.alive(file.engine_pid, file.engine_started);
            if let Some(o) = lock(&self.jobs).get_mut(&id) {
                o.is = Err(why.clone());
            }
            self.programs.end_soon(&id);
            if gone {
                self.clear_answers(&Owner::Job(id));
            } else {
                self.job_answer(&id, &Err(why), None);
            }
            ended.push(n);
        }
        if !ended.is_empty() {
            self.changed();
        }
        ended
    }

    /// Whether any job may use apps on this computer. The mark: without it the engine leaves the folder open to some agents.
    fn jobs_may(&self) -> Result<(), String> {
        if self.rules.marked() { Ok(()) } else { Err("Only chats may use apps on this computer.".into()) }
    }

    fn job_opens(&self, id: &str, rules: &Rules, w: &dyn Facts) {
        let stops = || self.halts.load(Ordering::Relaxed);
        let before = stops();
        let file = self.job_file(id);
        let engine = file.as_ref().map(|f| (f.engine_pid, f.engine_started));
        // an answer from an earlier start of this app: the engine read its tool limit then, once, so Wait only if it was Wait then
        let earlier = read_plain(&self.jobs_dir().join(format!("{id}.app.json")), FILE_MAX).filter(|v| v.get("ok").is_some());
        let waited = earlier.as_ref().is_none_or(|v| v["wait"] == true);
        let mut is = match file {
            None => Err(UNREADABLE.into()),
            Some(file) => self.jobs_may().and_then(|()| check(&file, rules, w)).map(|repo| {
                let title = if file.kind == "run" { crate::run_title(Path::new(&crate::wsl::from_wsl(&file.space))) } else { file.automation.clone().unwrap_or_default() };
                let waits = waited && nobody_of(rules, &file) == Nobody::Wait;
                Live { title: if title.is_empty() { file.kind.clone() } else { title }, file, project: project_for_rules(&repo), repo, waits }
            }),
        };
        let owner = Owner::Job(id.into());
        self.clear_taken(&owner);
        let task = is.as_ref().is_ok_and(|l: &Live| l.file.kind == "task");
        let start = is.as_ref().ok().filter(|_| !task).map(|l| self.may_start(l).map(|_| ()));
        let mut jobs = lock(&self.jobs);
        if stops() != before {   // while it was judged. A Stop from here on finds it in the list
            is = Err(STOPPED.into());
        }
        let says = is.as_ref().map(|_| ()).map_err(String::clone);
        jobs.insert(id.into(), Open { n: number(), since: seconds(), next: self.now() + AGAIN, engine, is, task });
        drop(jobs);
        // before the answer, so an engine that got a yes and finds no log knows that it was lost. `earlier`: then it was there
        if says.is_ok() && !task && earlier.is_none() {
            let _ = self.job_log_file(id, true);
        }
        let says = says.map(|()| self.known(&owner).apps.iter().map(|a| label(&a.0)).collect());
        // a Wait job may hold a tool call open for the user, so the engine gives it the longer tool limit (desk_job.py)
        let waits = lock(&self.jobs).get(id).and_then(|o| o.is.as_ref().ok()).is_some_and(|l| l.waits);
        if let Some(asked) = self.job_answer(id, &says, Some((waits, start))) {
            self.closed_while_asked(id, &asked, false);
        }
        self.changed();   // Stop has something to stop now
    }

    /// This app quit while a question of this job waited (the job is new to this start, but its answer says it waits): the act
    /// is skipped, for the Inbox and the log, and the calls its agent still waits on get that answer.
    /// `quits`: this app quits now, and knows which calls still wait. Else it starts: a call whose answer is there was answered
    /// before (refused while the question waited).
    fn closed_while_asked(&self, id: &str, asked: &Value, quits: bool) {
        let text = |k: &str| asked[k].as_str().unwrap_or("").to_string();
        let n = self.job_skipped(id).last.saturating_add(1);
        let s = super::session::Skipped { n, times: 1, app: text("app"), own: asked["own"] == true, private: asked["private"] != false, act: text("act"), what: text("what"), says: String::new(), why: "Practorum was closed".into(), picture: Err("Practorum was closed".into()) };
        self.job_skips(id, &s);
        let reply = no(format!("{}{n}): {}. {CLOSED} Go on without it and say so in your report.", super::session::SKIPPED, s.what));
        let owner = Owner::Job(id.into());
        // shortcut: a refusal the agent already read cannot be told from a call that still waits, so after a start that one gets
        // an answer nobody reads; keep the asking rid alone if that ever matters
        let waits = |rid: &str| if quits {
            lock(&self.open).contains(&(owner.clone(), rid.to_string()))
        } else {
            fs::symlink_metadata(self.jobs_dir().join(id).join("desk/responses").join(format!("{rid}.json"))).is_err()
        };
        for rid in asked["rids"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|r| valid_rid(r) && waits(r)) {
            self.respond(&owner, rid, &reply);
        }
    }

    /// For the engine: the names for the prompt, or why not. `gets`, for a job that opens: whether it may wait for the user
    /// (Nobody::Wait), so it gets the longer tool limit; and for a run and a QA pass, whether its agent may start what was built, or
    /// why not. A question that waited is over with it (a Stop, a pause, a quit): what it was about, when one was open.
    fn job_answer(&self, id: &str, says: &Result<Vec<String>, String>, gets: Option<(bool, Option<Result<(), String>>)>) -> Option<Value> {
        let (waits, start) = gets.unwrap_or_default();
        // when it cannot be written, the engine goes on without it: no answer is a no
        self.app_json(id, |v| {
            let asked = wait_ends(v);
            v.clear();
            match says {
                Ok(apps) => v.extend([("ok".into(), json!(true)), ("why".into(), json!("")), ("apps".into(), json!(apps)), ("wait".into(), json!(waits))]),
                Err(why) => v.extend([("ok".into(), json!(false)), ("why".into(), json!(why)), ("apps".into(), json!([]))]),
            }
            // the engine sees by it that this app ended without quitting: then the agent did not give up, and nobody answers a question
            // (tester_apps.py `refused`, desk_job.py `Clock`). The engine of Windows runs in WSL, where this process is not seen
            #[cfg(not(windows))]
            if let (Ok(_), Some(at)) = (says, started(std::process::id() as i32)) {
                v.insert("app".into(), json!([std::process::id(), at]));
            }
            if let (Ok(_), Some(start)) = (says, &start) {
                v.extend([("start".into(), json!(start.is_ok())), ("start_why".into(), json!(start.as_ref().err()))]);
            }
            asked
        })
    }

    /// Read, change and write `<id>.app.json` in one step. The engine reads it whole: it is replaced, never written in part.
    fn app_json<T>(&self, id: &str, f: impl FnOnce(&mut Map<String, Value>) -> T) -> T {
        let _one = lock(&APP_JSON);
        let dir = self.jobs_dir();
        let mut v = read_plain(&dir.join(format!("{id}.app.json")), FILE_MAX).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let out = f(&mut v);
        let _ = Folder::open(&dir).map(|d| d.write(&format!("{id}.app.json"), Value::Object(v).to_string().as_bytes()));
        out
    }

    fn job_asks(&self, id: &str) -> bool {
        read_plain(&self.jobs_dir().join(format!("{id}.app.json")), FILE_MAX).is_some_and(|v| !v["waiting_since"].is_null())
    }

    /// The jobs whose agent may work now, with their numbers.
    pub(super) fn jobs_open(&self) -> Vec<(Owner, u64)> {
        lock(&self.jobs).iter().filter(|(_, o)| o.is.is_ok()).map(|(id, o)| (Owner::Job(id.clone()), o.n)).collect()
    }

    /// App tasks that work now. A run's jobs are part of the run, which goes on without the app.
    pub(super) fn tasks_open(&self) -> usize {
        lock(&self.jobs).values().filter(|o| o.is.as_ref().is_ok_and(|l| l.file.kind == "task")).count()
    }

    pub(super) fn job_live(&self, id: &str) -> Result<Live, String> {
        lock(&self.jobs).get(id).ok_or(OVER)?.is.clone()
    }

    /// Whether its log says what was done in words: only the one of an app task.
    pub(super) fn job_is_task(&self, id: &str) -> bool {
        lock(&self.jobs).get(id).is_some_and(|o| o.task)
    }

    pub(super) fn has_record(&self, id: &str) -> bool {
        fs::symlink_metadata(self.jobs_dir().join(format!("{id}.json"))).is_ok()
    }

    pub(super) fn job_runs(&self, id: &str) -> Result<(u64, f64), String> {
        let jobs = lock(&self.jobs);
        let o = jobs.get(id).ok_or(OVER)?;
        o.is.as_ref().map(|_| (o.n, o.since)).map_err(String::clone)
    }

    /// Read from the rules each time: what the user takes away ends with the next act.
    pub(super) fn job_known(&self, id: &str) -> Known {
        let Some(live) = lock(&self.jobs).get(id).and_then(|o| o.is.as_ref().ok().cloned()) else { return Known::default() };
        let rules = self.rules.rules();
        let apps = apps_of(self.sys, &rules, &live.file, &live.project);
        // Skip widened to Wait during the job: its calls keep the short limit, so a question would outlive the call that asked it
        let nobody = match nobody_of(&rules, &live.file) {
            Nobody::Wait if !live.waits => Nobody::Skip,
            n => n,
        };
        let start = live.file.kind != "task" && self.may_start(&live).is_ok();
        Known { nobody, start, title: live.title, trusted: crate::permissions::trusted(&self.state, &live.repo), on: apps.is_ok(), apps: apps.unwrap_or_default(), ..Default::default() }
    }

    /// What the log and the records say this job skipped before this app started. The log has each skip, but may have been lost.
    pub(super) fn job_skipped(&self, id: &str) -> Before {
        let mut b = Before { last: asked::last(&self.state, id), ..Default::default() };
        let mut o = fs::OpenOptions::new();
        crate::no_follow(o.read(true));
        let Ok(f) = o.open(self.jobs_dir().join(format!("{id}.log.jsonl"))) else { return Before { count: b.last, ..b } };
        for line in std::io::BufRead::lines(std::io::BufReader::new(f)).map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            // by the fields only: the text is for the reader
            if v["kind"] == "skipped" {
                b.count = b.count.saturating_add(1);
                b.last = b.last.max(v["n"].as_u64().unwrap_or(0).try_into().unwrap_or(u8::MAX));
            }
        }
        Before { count: b.count.max(b.last), ..b }
    }

    /// The log first: its numbers go on after a restart. Then for the Inbox. The job is known still: its agent just asked.
    pub(super) fn job_skips(&self, id: &str, s: &super::session::Skipped) {
        self.job_writes(id, if self.job_is_task(id) {
            json!({ "at": seconds(), "kind": "skipped", "n": s.n, "text": s.what })
        } else {
            // why it wants the mouse says the agent itself, and may hold what a window showed
            let why = if s.act == "ask_for_mouse" { "it asked for the mouse" } else { s.why.as_str() };
            json!({ "at": seconds(), "kind": "skipped", "n": s.n, "app": s.app, "own": s.own, "private": s.private, "act": s.act, "why": why })
        });
        let Some(of) = self.job_of(id) else { return };
        asked::keep(&self.state, id, of, s);
    }

    /// Whose a job is, for the Inbox: its kind, the run's folder, the repo and the run's or automation's title.
    pub(super) fn job_of(&self, id: &str) -> Option<Value> {
        let live = lock(&self.jobs).get(id).and_then(|o| o.is.as_ref().ok().cloned())?;
        Some(json!({ "kind": live.file.kind, "space": crate::wsl::from_wsl(&live.file.space), "repo": live.repo, "title": live.title }))
    }

    /// Its agent's process, while it lives.
    pub(super) fn job_asker(&self, id: &str) -> Option<(i32, u64)> {
        let tester = lock(&self.jobs).get(id).and_then(|o| o.is.as_ref().ok()).and_then(|l| l.file.tester)?;
        // shortcut: the agent runs in WSL, whose processes this side may not see, so only a replaced agent counts; a dead one waits
        // for the 12 h or the next start
        if cfg!(windows) {
            return Some(tester);
        }
        (started(tester.0) == Some(tester.1)).then_some(tester)
    }

    /// The job's agent waits for the user: while `waiting_since` is in its answer, the clocks of the engine stand still
    /// (practorum/desk_job.py `Clock`). `about`: the app and the act, kept with the calls that wait, for a next start of this app
    /// should it quit meanwhile (`closed_while_asked`). None: the question is over.
    pub(super) fn job_waiting(&self, id: &str, about: Option<&super::session::Asked>) {
        let rids: Vec<String> = lock(&self.open).iter().filter(|o| o.0 == Owner::Job(id.into())).map(|o| o.1.clone()).collect();
        self.app_json(id, |v| match about {
            Some(a) => {
                v.insert("waiting_since".into(), json!(seconds()));
                v.insert("asked".into(), json!({ "app": a.app, "what": a.what, "act": a.act, "own": a.own, "private": a.private, "rids": rids }));
            }
            None => _ = wait_ends(v),
        });
    }

    /// A line in the job's log, which its agent can neither read nor write. None once the engine closed the job: it would stay.
    pub(super) fn job_log(&self, id: &str, kind: &str, text: &str) {
        self.job_writes(id, json!({ "at": seconds(), "kind": kind, "text": text }));
    }

    pub(super) fn job_writes(&self, id: &str, line: Value) {
        if !self.has_record(id) {
            return;
        }
        let task = self.job_is_task(id);
        let written = self.job_log_file(id, task).and_then(|mut f| {
            let full = line["kind"] == "refused" && !f.metadata().is_ok_and(|m| m.len() < LOG_MAX);
            if full { Ok(()) } else { f.write_all(format!("{line}\n").as_bytes()) }
        });
        if written.is_err() && !task {   // a full disk, say: a log that lacks a line would say that nothing was seen
            let _ = fs::remove_file(self.jobs_dir().join(format!("{id}.log.jsonl")));
        }
    }

    /// `new`: made when it is not there. The one of a run is made once, so one that was lost stays lost.
    fn job_log_file(&self, id: &str, new: bool) -> std::io::Result<fs::File> {
        let mut o = fs::OpenOptions::new();
        crate::no_follow(o.append(true).create(new));
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        o.open(self.jobs_dir().join(format!("{id}.log.jsonl")))
    }
}

#[cfg(test)]
mod tests;
