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

use windows_sys::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, FILETIME, GENERIC_ALL, HANDLE, STILL_ACTIVE};
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::*;

use crate::desk::built::{copy_folder, not_started, wants_admin, windows_env, windows_line, windows_plain, End, Files, For, Host, Most, Plan, Started};
use crate::desk::own::Proc;
use crate::grants::NoGrants as _;

/// How long the end of a program may take; the job ends all at once, so this is only for one that hangs in the kernel.
const ENDS: Duration = Duration::from_secs(5);
/// The most processes its job may hold at once: an app and its helpers, not a fork bomb.
const ACTIVE: u32 = 256;
/// How long its copy is tried to be removed: a program file is free a moment after its process.
const FREES: Duration = Duration::from_secs(2);
const HIDDEN: &str = "This run hides a secret, so the app it built is not started.";
const HIDDEN_UNKNOWN: &str = "It is not known whether this run hides a secret, so the app it built is not started.";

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
    fs::create_dir_all(&dir).map_err(|e| format!("The folder of the copies could not be made, so nothing was started: {e}"))?;
    // what holds the copies is a folder itself, so the copy, its check and the end of it stay there
    if [f.state.join("desk-built"), dir.clone()].iter().any(|d| !fs::symlink_metadata(d).is_ok_and(|m| m.is_dir() && !reparse(&m))) {
        return Err(format!("{} is a link or a junction, so nothing was started.", dir.display()));
    }
    fs::write(&p.note, format!("{me} {}", started(me).unwrap_or(0)))
        .map_err(|e| format!("The note on the copy could not be written, so nothing was started: {e}"))?;
    // the folder is held while it is copied: Windows renames no folder on the way to an open one; and the way to it is looked at
    // again before and after, as plan saw it. shortcut: a folder in WSL's own disk is not held by that (Linux renames it anyway),
    // so a swap there and back within the copy is not seen; the copy is then of a folder in WSL, outside any Windows folder only
    // where WSL reaches /mnt
    let held = hold(&plan.folder)?;
    let still = |when: &str| {
        let wt = Disk.real(f.worktree);
        let ok = wt.as_ref().is_some_and(|wt| windows_plain(&plan.program, wt, &Disk) && windows_plain(&plan.folder, wt, &Disk))
            && final_path(&held).is_some_and(|at| at.as_os_str().eq_ignore_ascii_case(plan.folder.as_os_str()));
        if ok { Ok(()) } else { Err(format!("{} has changed {when} it was checked: start it again.", plan.program.display())) }
    };
    still("since")?;
    copy_folder(&plan.folder, &p.copy, Most::WINDOWS)?;   // dropping `p` removes the note
    still("while")?;
    drop(held);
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
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = ACTIVE;
    let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
    // nor may it log the user off, shut down, or change the display or the system's settings. Desktops stay allowed: Chromium's
    // sandbox makes one of its own
    let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS { UIRestrictionsClass: JOB_OBJECT_UILIMIT_EXITWINDOWS | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS };
    if unsafe { SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) } == 0
        || unsafe { SetInformationJobObject(job, JobObjectBasicUIRestrictions, (&raw const ui).cast(), size_of_val(&ui) as u32) } == 0 {
        return Err(format!("The job object could not be set up, so nothing was started: {}", std::io::Error::last_os_error()));
    }
    let (process, pid) = match reduced()? {
        None => as_the_app(&program, plan, &p.copy, &f, job)?,
        Some(token) => with(&token, &program, plan, &p.copy, &f, job)?,
    };
    p.pid = pid as i32;
    p.started = born(process.as_raw_handle()).ok_or("Windows did not say when the program started.")?;
    Ok(Box::new(p))
}

/// The start with the app's own rights, when they are a normal user's: held until it is in the job, so nothing it starts is
/// outside; no console window, and its window does not take the front.
fn as_the_app(program: &Path, plan: &Plan, copy: &Path, f: &For, job: HANDLE) -> Result<(OwnedHandle, u32), String> {
    let log = |l: &File| l.try_clone().map(Stdio::from).map_err(|e| format!("The log of the program could not be opened: {e}"));
    let mut cmd = Command::new(program);
    cmd.args(&plan.args).current_dir(copy).stdin(Stdio::null()).stdout(log(&f.log)?).stderr(log(&f.log)?);
    for (k, _) in std::env::vars_os() {
        cmd.env_remove(k);
    }
    cmd.envs(windows_env(std::env::vars_os(), f.ports));
    cmd.creation_flags(CREATE_SUSPENDED | crate::wsl::NO_WINDOW).show_window(4);   // SW_SHOWNOACTIVATE
    let mut child = cmd.no_grants().spawn().map_err(|e| not_started(&e))?;
    let held = unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) } != 0;
    if !held || unsafe { ResumeThread(child.main_thread_handle().as_raw_handle()) } == u32::MAX {
        let why = std::io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("The program could not be held in its job, so it was ended: {why}"));
    }
    let pid = child.id();
    Ok((child.into(), pid))
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt as _;
    s.encode_wide().chain([0]).collect()
}

/// The start with `token`, the app's rights without those of an administrator: in its job from its first instruction, given only
/// its log of the app's handles. Any step that fails refuses the start; it never falls back to the app's own rights.
fn with(token: &OwnedHandle, program: &Path, plan: &Plan, copy: &Path, f: &For, job: HANDLE) -> Result<(OwnedHandle, u32), String> {
    let failed = |what: &str| format!("The program was not started: Windows could not {what} ({}).", std::io::Error::last_os_error());
    let mut line = wide(windows_line(program, &plan.args)?.as_ref());
    let mut env: Vec<_> = windows_env(std::env::vars_os(), f.ports);
    env.sort_by_key(|(k, _)| k.to_string_lossy().to_uppercase());   // as Windows keeps an environment block
    let mut block: Vec<u16> = env.iter().flat_map(|(k, v)| {
        let mut kv = k.clone();
        kv.push("=");
        kv.push(v);
        wide(&kv)
    }).collect();
    block.extend([0, 0]);   // the end; also the two of an empty block
    // what it may inherit, and only that: an inheritable copy of the log and of NUL, closed again when it has them
    let inheritable = |h: HANDLE| {
        let mut d: HANDLE = std::ptr::null_mut();
        let me = unsafe { GetCurrentProcess() };
        (unsafe { DuplicateHandle(me, h, me, &mut d, 0, 1, DUPLICATE_SAME_ACCESS) } != 0).then(|| unsafe { OwnedHandle::from_raw_handle(d) })
    };
    let nul = File::open("NUL").map_err(|e| format!("The program was not started: NUL could not be opened ({e})."))?;
    let (input, output) = (inheritable(nul.as_raw_handle()).ok_or_else(|| failed("give it its input"))?,
                           inheritable(f.log.as_raw_handle()).ok_or_else(|| failed("give it its log"))?);
    let handles = [input.as_raw_handle(), output.as_raw_handle()];
    let jobs = [job];
    let mut size = 0usize;
    unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut size) };
    let mut list = vec![0u64; size.div_ceil(8)];
    let attrs: LPPROC_THREAD_ATTRIBUTE_LIST = list.as_mut_ptr().cast();
    if unsafe { InitializeProcThreadAttributeList(attrs, 2, 0, &mut size) } == 0 {
        return Err(failed("make the list of what it is given"));
    }
    struct List(LPPROC_THREAD_ATTRIBUTE_LIST);
    impl Drop for List {
        fn drop(&mut self) {
            unsafe { DeleteProcThreadAttributeList(self.0) }
        }
    }
    let _list = List(attrs);
    let set = |what: u32, v: *const std::ffi::c_void, n: usize| unsafe {
        UpdateProcThreadAttribute(attrs, 0, what as usize, v, n, std::ptr::null_mut(), std::ptr::null()) != 0
    };
    if !set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles.as_ptr().cast(), size_of_val(&handles))
        || !set(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_ptr().cast(), size_of_val(&jobs)) {
        return Err(failed("give it only its log and its job"));
    }
    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.StartupInfo.wShowWindow = 4;   // SW_SHOWNOACTIVATE: its window does not take the front
    (si.StartupInfo.hStdInput, si.StartupInfo.hStdOutput, si.StartupInfo.hStdError) = (handles[0], handles[1], handles[1]);
    si.lpAttributeList = attrs;
    let mut pi = PROCESS_INFORMATION::default();
    let (name, at) = (wide(program.as_os_str()), wide(copy.as_os_str()));
    let flags = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT;
    // SAFETY: every pointer is to a value that lives until the call returns
    let made = unsafe {
        CreateProcessAsUserW(token.as_raw_handle(), name.as_ptr(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1, flags,
            block.as_ptr().cast(), at.as_ptr(), (&raw const si).cast(), &mut pi)
    } != 0;
    if !made {
        return Err(not_started(&std::io::Error::last_os_error()));
    }
    let (process, thread) = unsafe { (OwnedHandle::from_raw_handle(pi.hProcess), OwnedHandle::from_raw_handle(pi.hThread)) };
    let mut is = 0;
    let held = unsafe { IsProcessInJob(process.as_raw_handle(), job, &mut is) } != 0 && is != 0;
    if !held || unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
        let why = std::io::Error::last_os_error();
        unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        return Err(format!("The program could not be held in its job, so it was ended: {why}"));
    }
    Ok((process, pi.dwProcessId))
}

/// The groups whose rights are an administrator's: BUILTIN Administrators, Account, Server, Print and Backup Operators, and
/// a domain's Domain, Schema, Enterprise Admins and Group Policy Creator Owners; also "local account and member of
/// Administrators".
fn admin_like(sid: PSID) -> bool {
    unsafe {
        let nt = (*GetSidIdentifierAuthority(sid)).Value == [0, 0, 0, 0, 0, 5];
        let n = u32::from(*GetSidSubAuthorityCount(sid));
        let sub = |i: u32| *GetSidSubAuthority(sid, i);
        nt && n >= 1 && match (sub(0), n) {
            (32, 2) => matches!(sub(1), 544 | 548 | 549 | 550 | 551),
            (21, 5) => matches!(sub(4), 512 | 518 | 519 | 520),
            (114, 1) => true,
            _ => false,
        }
    }
}

/// What `class` of `token` says, in a buffer aligned for it.
fn info(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Option<Vec<u64>> {
    let mut n = 0u32;
    unsafe { GetTokenInformation(token, class, std::ptr::null_mut(), 0, &mut n) };
    let mut b = vec![0u64; (n as usize).div_ceil(8)];
    (unsafe { GetTokenInformation(token, class, b.as_mut_ptr().cast(), n, &mut n) } != 0).then_some(b)
}

/// A well-known SID of one sub-authority, as Windows lays it out: S-1-`authority`-`rid`.
#[repr(C, align(4))]
struct Sid1([u8; 12]);

impl Sid1 {
    const fn new(authority: u8, rid: u32) -> Sid1 {
        let r = rid.to_le_bytes();
        Sid1([1, 1, 0, 0, 0, 0, 0, authority, r[0], r[1], r[2], r[3]])
    }
    fn ptr(&self) -> PSID {
        self.0.as_ptr().cast_mut().cast()
    }
}

/// The rights a program the run built gets when the app runs as administrator: the app's own token with every administrator
/// group deny-only, no privilege but the one each process has, at Medium integrity, and owner and default rights of the user (an
/// elevated token gives its objects to Administrators, which it then could not open). None: the app is not elevated, so its own
/// rights are a normal user's already.
fn reduced() -> Result<Option<OwnedHandle>, String> {
    // the test machines run as the built-in Administrator: their tests start with the reduced token all the same, so that what it
    // gives is seen; `the_built_in_administrator_starts_nothing` asks the refusal itself
    reduced_for(cfg!(test))
}

/// `builtin`: also for the built-in Administrator (RID 500), whom deny-only groups do not reduce where a right was given to that
/// account itself; refused but in tests.
fn reduced_for(builtin: bool) -> Result<Option<OwnedHandle>, String> {
    let failed = |what: &str| format!("The program was not started: Windows could not {what} ({}).", std::io::Error::last_os_error());
    let mut own: HANDLE = std::ptr::null_mut();
    let access = TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT;
    if unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut own) } == 0 {
        return Err(failed("read the app's own rights"));
    }
    let own = unsafe { OwnedHandle::from_raw_handle(own) };
    let elevated = info(own.as_raw_handle(), TokenElevation).ok_or_else(|| failed("say whether the app runs as administrator"))?;
    if unsafe { (*elevated.as_ptr().cast::<TOKEN_ELEVATION>()).TokenIsElevated } == 0 {
        return Ok(None);
    }
    let user = info(own.as_raw_handle(), TokenUser).ok_or_else(|| failed("read the app's user"))?;
    let me = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    if !builtin && unsafe { *GetSidSubAuthority(me, u32::from(*GetSidSubAuthorityCount(me)).saturating_sub(1)) } == 500 {
        return Err("Practorum runs as the built-in Administrator, whose rights no program can be started without, so it was not started. Run Practorum as another user.".into());
    }
    let groups = info(own.as_raw_handle(), TokenGroups).ok_or_else(|| failed("read the app's groups"))?;
    let groups = unsafe {
        let g = &*groups.as_ptr().cast::<TOKEN_GROUPS>();
        std::slice::from_raw_parts(g.Groups.as_ptr(), g.GroupCount as usize)
    };
    let off: Vec<SID_AND_ATTRIBUTES> = groups.iter().filter(|g| admin_like(g.Sid)).map(|g| SID_AND_ATTRIBUTES { Sid: g.Sid, Attributes: 0 }).collect();
    const LOGON_ID: u32 = 0xC000_0000;   // SE_GROUP_LOGON_ID
    let logon = groups.iter().find(|g| g.Attributes & LOGON_ID == LOGON_ID).map(|g| g.Sid);
    let mut new: HANDLE = std::ptr::null_mut();
    let made = unsafe {
        CreateRestrictedToken(own.as_raw_handle(), DISABLE_MAX_PRIVILEGE, off.len() as u32, off.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null(), &mut new)
    } != 0;
    if !made {
        return Err(failed("make the rights of a normal user"));
    }
    let new = unsafe { OwnedHandle::from_raw_handle(new) };
    let set = |class: TOKEN_INFORMATION_CLASS, v: *const std::ffi::c_void, n: usize| unsafe { SetTokenInformation(new.as_raw_handle(), class, v, n as u32) != 0 };
    const INTEGRITY: u32 = 0x20;   // SE_GROUP_INTEGRITY
    let (medium, system) = (Sid1::new(16, 0x2000), Sid1::new(5, 18));
    let label = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: medium.ptr(), Attributes: INTEGRITY } };
    if !set(TokenIntegrityLevel, (&raw const label).cast(), size_of::<TOKEN_MANDATORY_LABEL>() + size_of::<Sid1>()) {
        return Err(failed("lower the program's integrity to that of a normal app"));
    }
    let owner = TOKEN_OWNER { Owner: me };
    if !set(TokenOwner, (&raw const owner).cast(), size_of::<TOKEN_OWNER>()) {
        return Err(failed("make the user the owner of what the program makes"));
    }
    let sids: Vec<PSID> = [Some(me), Some(system.ptr()), logon].into_iter().flatten().collect();
    let size = size_of::<ACL>() + sids.iter().map(|s| size_of::<ACCESS_ALLOWED_ACE>() - 4 + unsafe { GetLengthSid(*s) } as usize).sum::<usize>();
    let mut acl = vec![0u64; size.div_ceil(8)];
    let pacl: *mut ACL = acl.as_mut_ptr().cast();
    let filled = unsafe { InitializeAcl(pacl, size as u32, ACL_REVISION) } != 0
        && sids.iter().all(|s| unsafe { AddAccessAllowedAce(pacl, ACL_REVISION, GENERIC_ALL, *s) } != 0);
    let dacl = TOKEN_DEFAULT_DACL { DefaultDacl: pacl };
    if !filled || !set(TokenDefaultDacl, (&raw const dacl).cast(), size_of::<TOKEN_DEFAULT_DACL>()) {
        return Err(failed("give the user the rights to what the program makes"));
    }
    Ok(Some(new))
}

/// Whether a process runs as administrator (the live tests ask it of what was started).
#[cfg(test)]
fn is_elevated(pid: i32) -> Option<bool> {
    let h = open(pid)?;
    let mut t: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(h.as_raw_handle(), TOKEN_QUERY, &mut t) } == 0 {
        return None;
    }
    let t = unsafe { OwnedHandle::from_raw_handle(t) };
    info(t.as_raw_handle(), TokenElevation).map(|e| unsafe { (*e.as_ptr().cast::<TOKEN_ELEVATION>()).TokenIsElevated } != 0)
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
    let root = state.join("desk-built");
    if !fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir() && !reparse(&m)) {
        return;
    }
    // never through a link or a junction: what it leads to is not a copy of ours
    let plain = |d: &Path| fs::symlink_metadata(d).is_ok_and(|m| m.is_dir() && !reparse(&m));
    for job in dirs(&root).into_iter().filter(|j| plain(j)) {
        let ours = |n: &Path| n.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".note"))
            .is_some_and(|h| h.len() == 12 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        for note in dirs(&job).into_iter().filter(|n| ours(n)) {
            let who = fs::read_to_string(&note).unwrap_or_default();
            let app = who.split_once(' ').and_then(|(pid, at)| Some((pid.parse::<i32>().ok()?, at.parse::<u64>().ok()?)));
            if app.is_some_and(|(pid, at)| started(pid) == Some(at)) {
                continue;
            }
            let copy = note.with_extension("");
            if fs::symlink_metadata(&copy).is_ok_and(|m| reparse(&m)) {
                let _ = fs::remove_dir(&copy);   // the link itself, never what it leads to
            }
            if fs::remove_dir_all(&copy).is_ok() || !copy.exists() {
                let _ = fs::remove_file(&note);
            }
        }
        let _ = fs::remove_dir(&job);   // only when it is empty
    }
}

fn reparse(m: &fs::Metadata) -> bool {
    m.file_attributes() & 0x400 != 0   // FILE_ATTRIBUTE_REPARSE_POINT: a link, a junction, a link that WSL made
}

/// The folder, open so that it can be neither renamed nor removed, nor any folder on the way to it.
fn hold(folder: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt as _;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE};
    fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(folder)
        .map_err(|e| format!("The folder {} could not be held while it is copied, so nothing was started: {e}", folder.display()))
}

/// Where an open file or folder is, as canonicalize says it (\\?\C:\... or \\?\UNC\...).
fn final_path(f: &File) -> Option<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::{GetFinalPathNameByHandleW, VOLUME_NAME_DOS};
    let mut b = vec![0u16; 32 * 1024];
    let n = unsafe { GetFinalPathNameByHandleW(f.as_raw_handle(), b.as_mut_ptr(), b.len() as u32, VOLUME_NAME_DOS) } as usize;
    (n > 0 && n < b.len()).then(|| std::ffi::OsString::from_wide(&b[..n]).into())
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

impl Host for Disk {
    fn files(&self) -> &dyn Files {
        self
    }
    fn start(&self, f: For, plan: &Plan) -> Result<Box<dyn Started>, String> {
        start(f, plan)
    }
    fn proc_of(&self, pid: i32, mine: &dyn Fn(i32) -> bool) -> Option<Proc> {
        proc_of(pid, mine)
    }
    /// A program file here has no id that Windows vouches for, so a risky act in it always asks.
    fn told_id(&self, _: i32) -> String {
        String::new()
    }
    fn installed(&self, _: &str, _: &Path, _: &Path) -> bool {
        true   // never asked: it needs an id
    }
    fn copies(&self, state: &Path, job: &str) -> PathBuf {
        copies(state, job)
    }
    fn sweep(&self, state: &Path) {
        sweep(state)
    }
}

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
