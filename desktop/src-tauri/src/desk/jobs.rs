// Background mode in a run, a QA pass and an app task. Their agent runs in the engine's sandbox, so the engine opens a job for it
// (practorum/desk_job.py): a record `<state>/desk-jobs/<id>.json` and a folder `<id>/` for the requests. No sandboxed command
// reaches the records, and only the job's own agent its folder. This app finds the record, judges it and answers in
// `<id>.app.json`; from then on the job is to `Desk` what the turn of a chat is, until its record goes or something in `still`
// is not so any more. A record says what the job is, never what it may do: that is in the user's rules.

use std::collections::HashSet;

use serde::Deserialize;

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

const OVER: &str = "This job is over.";
const UNREADABLE: &str = "Practorum could not read what this job is. It may be older than the engine: update it.";
const FILE_MAX: u64 = 64 * 1024;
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
    pub engine_pid: i32,
    pub engine_started: u64,
    /// Its agent's process, once it runs: the pid, and when it started (as `started` gives it).
    pub tester: Option<(i32, u64)>,
}

/// Who may use what.
/// shortcut: nothing fills it, so every job is refused, until the user's rules (rules.rs) take its place.
#[derive(Clone, Default)]
pub struct Rules {
    /// A project where testers may use apps on this computer, and its apps: name and id.
    pub projects: BTreeMap<PathBuf, Vec<(String, String)>>,
}

impl Rules {
    /// The apps on the list for this job, or why its agent may not use any app. `repo`: its project, as the app knows it.
    pub fn apps(&self, _j: &JobFile, repo: &Path) -> Result<Vec<(String, String)>, String> {
        self.projects.get(repo).cloned().ok_or("Testers may not use apps on this computer in this project.".into())
    }
}

/// What the app knows besides the record; a fake in the tests.
pub trait Facts {
    /// A process that started at that time still runs.
    fn alive(&self, pid: i32, started: u64) -> bool;
    /// The repo of a run that this app started.
    fn own_run(&self, space: &str) -> Option<PathBuf>;
    /// As the run's page says it (`run_state`).
    fn run_state(&self, space: &str) -> &'static str;
    /// A folder as this app names it. None: it is not there.
    fn real(&self, folder: &str) -> Option<PathBuf>;
    fn trusted(&self, repo: &Path) -> bool;
    fn locked(&self) -> bool;
    fn about(&self) -> Option<About>;
}

/// Whether a job may begin: its project, or why not, in words for the user.
pub fn check(j: &JobFile, rules: &Rules, w: &dyn Facts) -> Result<PathBuf, String> {
    let repo = still(j, rules, w)?;
    match w.about() {
        None => return Err("Practorum cannot use other apps on this computer.".into()),
        Some(a) if !a.look => return Err(a.why()),
        Some(_) => {}
    }
    if w.locked() {
        return Err("The screen was locked.".into());
    }
    Ok(repo)
}

/// What must stay so while the job is open. (The screen may lock meanwhile: then the gate refuses each act.)
fn still(j: &JobFile, rules: &Rules, w: &dyn Facts) -> Result<PathBuf, String> {
    let no = |t: &str| Err(t.to_string());
    if !matches!(j.kind.as_str(), "run" | "qa" | "task") {
        return no("This version of Practorum does not know this kind of job.");
    }
    if !j.sandbox {
        return no("Using apps on this computer needs the sandbox.");
    }
    if j.outside {
        return no("This job holds text from outside, so its agent may not use apps on this computer.");
    }
    if !w.alive(j.engine_pid, j.engine_started) {
        return no(OVER);
    }
    let repo = if j.kind == "run" {
        let Some(repo) = w.own_run(&j.space) else { return no("Practorum did not start this run.") };
        match w.run_state(&j.space) {
            "running" | "merge_waiting" => {}
            "paused" => return no("The run was paused."),
            "awaiting" => return no("The plan of this run waits for your approval."),
            _ => return no("The run was over."),
        }
        repo   // the one its folder is in, whatever the record says
    } else {
        let Some(repo) = w.real(&j.repo) else { return no("The folder of this project is gone.") };
        repo
    };
    if !w.trusted(&repo) {
        return no("The folder of this project is not trusted.");
    }
    rules.apps(j, &repo)?;
    Ok(repo)
}

// ---------- the facts ----------

/// This app, and what drives the other apps here, if anything does.
pub(super) struct Here<'a>(pub &'a App, pub Option<&'a Arc<Desk>>);

impl Facts for Here<'_> {
    fn alive(&self, pid: i32, started: u64) -> bool {
        self::started(pid) == Some(started)
    }
    fn own_run(&self, space: &str) -> Option<PathBuf> {
        let space = crate::wsl::from_wsl(space);
        let real = Path::new(&space).canonicalize().ok().filter(|_| crate::valid_space(&space))?;
        crate::own_runs(&self.0.state).contains(&real).then(|| real.parent()?.parent().map(PathBuf::from)).flatten()
    }
    fn run_state(&self, space: &str) -> &'static str {
        crate::run_state(Path::new(&crate::wsl::from_wsl(space)))
    }
    fn real(&self, folder: &str) -> Option<PathBuf> {
        Path::new(&crate::wsl::from_wsl(folder)).canonicalize().ok().filter(|_| !folder.is_empty())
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

// ---------- the jobs of this app ----------

/// A job this app saw.
pub(super) struct Open {
    n: u64,
    /// Seconds since 1970.
    since: f64,
    /// When it is judged again, in the time of `World::now`.
    next: Duration,
    /// Err: why its agent may do nothing (more).
    is: Result<Live, String>,
}

#[derive(Clone)]
struct Live {
    file: JobFile,
    repo: PathBuf,
    title: String,
}

fn valid_id(id: &str) -> bool {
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
        let (there, now, rules) = (self.job_records(), self.now(), lock(&self.rules).clone());
        let known: Vec<(String, u64, Option<JobFile>, bool)> = lock(&self.jobs).iter()
            .map(|(id, o)| (id.clone(), o.n, o.is.as_ref().ok().map(|l| l.file.clone()), now >= o.next)).collect();
        for id in there.iter().filter(|id| !known.iter().any(|k| k.0 == **id)) {
            self.job_opens(id, &rules, w);
        }
        let mut ended = vec![];
        for (id, n, file, due) in known {
            let Some(file) = file else {
                if !there.contains(&id) && fs::symlink_metadata(self.jobs_dir().join(&id)).is_err() {
                    lock(&self.jobs).remove(&id);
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
                    Some(now) => still(&now, &rules, w).map(|_| now),
                    None => Err(UNREADABLE.into()),
                };
                match judged {
                    Ok(file) => {
                        if let Some(Open { next, is: Ok(live), .. }) = lock(&self.jobs).get_mut(&id) {
                            (*next, live.file) = (now + AGAIN, file);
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
            if gone {
                self.clear_answers(&Owner::Job(id));
            } else {
                self.job_answer(&id, &Err(why));
            }
            ended.push(n);
        }
        if !ended.is_empty() {
            self.changed();
        }
        ended
    }

    fn job_opens(&self, id: &str, rules: &Rules, w: &dyn Facts) {
        let is = match self.job_file(id) {
            None => Err(UNREADABLE.into()),
            Some(file) => check(&file, rules, w).map(|repo| {
                let title = if file.kind == "run" { crate::run_title(Path::new(&crate::wsl::from_wsl(&file.space))) } else { file.automation.clone().unwrap_or_default() };
                Live { title: if title.is_empty() { file.kind.clone() } else { title }, file, repo }
            }),
        };
        let owner = Owner::Job(id.into());
        self.clear_taken(&owner);
        let says = is.as_ref().map(|_| ()).map_err(String::clone);
        lock(&self.jobs).insert(id.into(), Open { n: number(), since: seconds(), next: self.now() + AGAIN, is });
        let says = says.map(|()| self.known(&owner).apps.iter().map(|a| label(&a.0)).collect());
        self.job_answer(id, &says);
        self.changed();   // Stop has something to stop now
    }

    /// For the engine: the names for the prompt, or why not.
    fn job_answer(&self, id: &str, says: &Result<Vec<String>, String>) {
        let v = match says {
            Ok(apps) => json!({ "ok": true, "why": "", "apps": apps }),
            Err(why) => json!({ "ok": false, "why": why, "apps": [] }),
        };
        // when it cannot be written, the engine goes on without it: no answer is a no
        let _ = Folder::open(&self.jobs_dir()).map(|d| d.write(&format!("{id}.app.json"), v.to_string().as_bytes()));
    }

    /// The jobs whose agent may work now, with their numbers.
    pub(super) fn jobs_open(&self) -> Vec<(Owner, u64)> {
        lock(&self.jobs).iter().filter(|(_, o)| o.is.is_ok()).map(|(id, o)| (Owner::Job(id.clone()), o.n)).collect()
    }

    pub(super) fn job_runs(&self, id: &str) -> Result<(u64, f64), String> {
        let jobs = lock(&self.jobs);
        let o = jobs.get(id).ok_or(OVER)?;
        o.is.as_ref().map(|_| (o.n, o.since)).map_err(String::clone)
    }

    /// Read from the rules each time: what the user takes away ends with the next act.
    pub(super) fn job_known(&self, id: &str) -> Known {
        let Some(live) = lock(&self.jobs).get(id).and_then(|o| o.is.as_ref().ok().cloned()) else { return Known::default() };
        let apps = lock(&self.rules).apps(&live.file, &live.repo);
        Known { title: live.title, trusted: crate::permissions::trusted(&self.state, &live.repo), on: apps.is_ok(), apps: apps.unwrap_or_default(), ..Default::default() }
    }

    /// A line in the job's log, which its agent can neither read nor write.
    pub(super) fn job_log(&self, id: &str, kind: &str, text: &str) {
        let mut o = fs::OpenOptions::new();
        crate::no_follow(o.append(true).create(true));
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let Ok(mut f) = o.open(self.jobs_dir().join(format!("{id}.log.jsonl"))) else { return };
        if kind == "act" || f.metadata().is_ok_and(|m| m.len() < LOG_MAX) {
            let _ = f.write_all(format!("{}\n", json!({ "at": seconds(), "kind": kind, "text": text })).as_bytes());
        }
    }
}

#[cfg(test)]
mod tests;
