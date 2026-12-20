// The app a run built, on Windows: a copy of its folder (`<state>/desk-built/<job>/<n>/`), started outside the sandbox in a job
// object. The job holds all that the program starts, also through ShellExecute, and it ends all of it when it is closed, also
// when the app is killed (KILL_ON_JOB_CLOSE). What a program has the system start for it (WMI, the task scheduler, a service) is
// not in the job: it is not own, and it lives on.

use std::fs::{self, File};
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::fs::MetadataExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::os::windows::process::{ChildExt as _, CommandExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{FILETIME, HANDLE, STILL_ACTIVE};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::*;

use crate::desk::built::{copy_folder, not_started, wants_admin, windows_env, End, Files, Most, Plan, Started};
use crate::desk::own::Proc;
use crate::grants::NoGrants as _;

/// How long the end of a program may take; the job ends all at once, so this is only for one that hangs in the kernel.
const ENDS: Duration = Duration::from_secs(5);
/// How long its copy is tried to be removed: a program file is free a moment after its process.
const FREES: Duration = Duration::from_secs(2);
const HIDDEN: &str = "This run hides a secret, so the app it built is not started.";
const HIDDEN_UNKNOWN: &str = "It is not known whether this run hides a secret, so the app it built is not started.";

/// What the app knows of a job when it starts a program for it.
pub struct For<'a> {
    pub state: &'a Path,
    pub job: &'a str,
    /// Whether the run hides a secret, from the app's own notes of the run; None: not known. Both that and yes refuse.
    pub hides: Option<bool>,
    /// The services of the run: ("PRACTORUM_PORT_WEB", 4100).
    pub ports: &'a [(String, u16)],
    /// Where what it prints goes.
    pub log: File,
}

/// The copies of a job: what is own on Windows is a program file in here (own.rs takes its real path as the worktree).
pub fn copies(state: &Path, job: &str) -> PathBuf {
    state.join("desk-built").join(job)
}

/// Starts what `plan` checked, from a new copy of its folder. It returns when the program runs.
pub fn start(f: For, plan: &Plan) -> Result<Box<dyn Started>, String> {
    match f.hides {
        Some(false) => {}
        Some(true) => return Err(HIDDEN.into()),
        None => return Err(HIDDEN_UNKNOWN.into()),
    }
    if !(1..=64).contains(&f.job.len()) || !f.job.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-')) {
        return Err("This job has no plain id.".into());
    }
    let inside = plan.program.strip_prefix(&plan.folder).map_err(|_| "The program is not in its folder.")?;
    let dir = copies(f.state, f.job);
    let mut b = [0u8; 6];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b).map_err(|_| "no random bytes")?;
    let name: String = b.iter().map(|b| format!("{b:02x}")).collect();
    let mut p = Program { job: None, pid: 0, started: 0, copy: dir.join(&name), note: dir.join(format!("{name}.note")), gone: false };
    // first: without it a copy that a killed app left would never go
    let me = std::process::id() as i32;
    fs::create_dir_all(&dir).and_then(|_| fs::write(&p.note, format!("{me} {}", started(me).unwrap_or(0))))
        .map_err(|e| format!("The note on the copy could not be written, so nothing was started: {e}"))?;
    copy_folder(&plan.folder, &p.copy, Most::WINDOWS)?;   // dropping `p` removes the note
    let program = p.copy.join(inside);
    if File::open(&program).and_then(wants_admin).map_err(|e| format!("The copy of the program could not be read: {e}"))? {
        return Err("The program asks for administrator rights, so it was not started.".into());
    }
    // SAFETY: documented calls with their own sizes; the handle is owned at once and closed with it
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(format!("Windows gave no job object, so nothing was started: {}", std::io::Error::last_os_error()));
    }
    let job = p.job.insert(unsafe { OwnedHandle::from_raw_handle(job) }).as_raw_handle();
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
    if unsafe { SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) } == 0 {
        return Err(format!("The job object could not be set up, so nothing was started: {}", std::io::Error::last_os_error()));
    }
    let log = |l: &File| l.try_clone().map(Stdio::from).map_err(|e| format!("The log of the program could not be opened: {e}"));
    let mut cmd = Command::new(&program);
    cmd.args(&plan.args).current_dir(&p.copy).stdin(Stdio::null()).stdout(log(&f.log)?).stderr(log(&f.log)?);
    for (k, _) in std::env::vars_os() {
        cmd.env_remove(k);
    }
    cmd.envs(windows_env(std::env::vars_os(), f.ports));
    // held until it is in the job, so nothing it starts is outside; no console window, and its window does not take the front
    cmd.creation_flags(CREATE_SUSPENDED | crate::wsl::NO_WINDOW).show_window(4);   // SW_SHOWNOACTIVATE
    let mut child = cmd.no_grants().spawn().map_err(|e| not_started(&e))?;
    let held = unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) } != 0;
    if !held || unsafe { ResumeThread(child.main_thread_handle().as_raw_handle()) } == u32::MAX {
        let why = std::io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("The program could not be held in its job, so it was ended: {why}"));
    }
    p.pid = child.id() as i32;
    p.started = born(child.as_raw_handle()).ok_or("Windows did not say when the program started.")?;
    Ok(Box::new(p))
}

struct Program {
    /// None until there is one; closing it ends all in it.
    job: Option<OwnedHandle>,
    pid: i32,
    started: u64,
    copy: PathBuf,
    note: PathBuf,
    gone: bool,
}

impl Program {
    /// The processes in its job now. None: Windows did not say.
    fn left(&self) -> Option<Vec<i32>> {
        const MOST: usize = 4096;
        #[repr(C)]
        struct List {
            assigned: u32,
            listed: u32,
            pids: [usize; MOST],
        }
        let job = self.job.as_ref()?.as_raw_handle();
        let mut l = List { assigned: 0, listed: 0, pids: [0; MOST] };
        let ok = unsafe { QueryInformationJobObject(job, JobObjectBasicProcessIdList, (&raw mut l).cast(), size_of::<List>() as u32, std::ptr::null_mut()) } != 0;
        (ok && l.listed <= l.assigned).then(|| l.pids[..l.listed as usize].iter().map(|p| *p as i32).collect())
    }
}

impl Started for Program {
    fn pid(&self) -> i32 {
        self.pid
    }
    fn started(&self) -> u64 {
        self.started
    }
    fn mine(&self, pid: i32) -> bool {
        let Some(job) = &self.job else { return false };
        let Some(h) = open(pid) else { return false };
        let mut is = 0;
        unsafe { IsProcessInJob(h.as_raw_handle(), job.as_raw_handle(), &mut is) != 0 && is != 0 }
    }
    fn end(&mut self) -> End {
        if self.gone {
            return End::Gone;
        }
        if let Some(job) = &self.job {
            let until = Instant::now() + ENDS;
            loop {
                // again each time: a process may be born while the others end
                unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
                match self.left() {
                    Some(l) if l.is_empty() => break,
                    l if Instant::now() >= until => return l.map_or(End::NotSure, End::Left),
                    _ => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        }
        self.gone = true;
        self.job = None;
        let until = Instant::now() + FREES;
        while fs::remove_dir_all(&self.copy).is_err() && self.copy.exists() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        if !self.copy.exists() {
            let _ = fs::remove_file(&self.note);   // else the next start of the app removes it (`sweep`)
        }
        End::Gone
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.end();
    }
}

/// When the app starts, before any job: the copies that an app which is gone left behind. The job of that app ended their
/// programs with it. What an app that runs now started is not touched.
pub fn sweep(state: &Path) {
    let dirs = |d: &Path| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    for job in dirs(&state.join("desk-built")) {
        for note in dirs(&job).into_iter().filter(|n| n.extension().is_some_and(|e| e == "note")) {
            let who = fs::read_to_string(&note).unwrap_or_default();
            let app = who.split_once(' ').and_then(|(pid, at)| Some((pid.parse::<i32>().ok()?, at.parse::<u64>().ok()?)));
            if app.is_some_and(|(pid, at)| started(pid) == Some(at)) {
                continue;
            }
            let copy = note.with_extension("");
            if fs::remove_dir_all(&copy).is_ok() || !copy.exists() {
                let _ = fs::remove_file(&note);
            }
        }
        let _ = fs::remove_dir(&job);   // only when it is empty
    }
}

// ---------- a process as it runs ----------

fn open(pid: i32) -> Option<OwnedHandle> {
    let h: HANDLE = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, u32::try_from(pid).ok()?) };
    // SAFETY: a handle that OpenProcess just gave, owned here
    (!h.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
}

/// When a process that still runs began, in 100 ns since 1601.
pub fn started(pid: i32) -> Option<u64> {
    let h = open(pid)?;
    let mut code = 0u32;
    // SAFETY: an open handle and a place for its exit code
    let runs = unsafe { GetExitCodeProcess(h.as_raw_handle(), &mut code) } != 0 && code == STILL_ACTIVE as u32;
    born(h.as_raw_handle()).filter(|_| runs)
}

/// When the process of a handle began, also one that has ended since.
fn born(h: HANDLE) -> Option<u64> {
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [born, ended, kernel, user] = &mut t;
    // SAFETY: an open handle and four places for the times
    (unsafe { GetProcessTimes(h, born, ended, kernel, user) } != 0).then(|| u64::from(born.dwHighDateTime) << 32 | u64::from(born.dwLowDateTime))
}

/// The program file of a process.
fn program_of(pid: i32) -> Option<PathBuf> {
    let h = open(pid)?;
    let (mut name, mut len) = (vec![0u16; 32 * 1024], 32 * 1024u32);
    let ok = unsafe { QueryFullProcessImageNameW(h.as_raw_handle(), PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut len) } != 0;
    ok.then(|| std::ffi::OsString::from_wide(&name[..len as usize]).into())
}

/// `mine`: what `Runs::mine` says of it. None: it is gone, or the number went to another process while it was read. Its program
/// is a real path, as own.rs compares it with the real path of `copies`.
/// Its program runs as it was copied: Windows does not let a file that runs be written, and the copy is out of the agents' reach.
pub fn proc_of(pid: i32, mine: &dyn Fn(i32) -> bool) -> Option<Proc> {
    let started = started(pid)?;
    let p = Proc { pid, started, program: program_of(pid).and_then(|p| p.canonicalize().ok()), script: None, mine: mine(pid) };
    (self::started(pid) == Some(started)).then_some(p)
}

// ---------- the disk ----------

pub struct Disk;

impl Files for Disk {
    /// A reparse point that leads nowhere else is no path: a link that WSL made may look like one that is plain here.
    fn real(&self, p: &Path) -> Option<PathBuf> {
        let r = p.canonicalize().ok()?;
        let link = fs::symlink_metadata(p).ok()?.file_attributes() & 0x400 != 0;   // FILE_ATTRIBUTE_REPARSE_POINT
        (!link || !r.as_os_str().eq_ignore_ascii_case(p.as_os_str())).then_some(r)
    }
    fn is_dir(&self, p: &Path) -> bool {
        p.is_dir()
    }
    fn can_run(&self, p: &Path) -> bool {
        fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
    }
    fn main_of(&self, _: &Path) -> Option<String> {
        None
    }
    fn id_of(&self, _: &Path) -> Option<String> {
        None
    }
    fn which(&self, _: &str) -> Option<PathBuf> {
        None
    }
    fn library(&self) -> Option<PathBuf> {
        None
    }
    fn bundle(&self, _: &Path, _: &Path) -> Result<Option<PathBuf>, String> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
