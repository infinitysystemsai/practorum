// The app a run built, on macOS: it starts in the engine's sandbox with a mark in it (practorum/sandbox.py `wrap`, desk_start.py),
// which macOS passes on to all that it starts and which nobody can take off. So a process tells whose it is, whatever it calls
// itself and whoever its parent is. The answer comes from `sandbox_check`, which Apple does not document: it is looked up while the
// app runs, and where it is gone or says something else, nothing is started and nothing is own.

use std::ffi::{c_char, c_int, c_void, CString};
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::LazyLock;
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSData, NSDictionary, NSString};
use serde_json::Value;

use super::ax;
use crate::desk::built::{script_at, takes_a_script, End, Files, For, Host, Plan, Started};
use crate::desk::own::Proc;
use crate::grants::NoGrants as _;

/// The helper tries the mark and waits for the program (desk_start.py START, twice), and it ends all (LIMIT).
const STARTS: Duration = Duration::from_secs(30);
const ENDS: Duration = Duration::from_secs(8);

// ---------- the mark ----------

type Check = unsafe extern "C" fn(pid: c_int, operation: *const c_char, kind: c_int, ...) -> c_int;

static CHECK: LazyLock<Option<Check>> = LazyLock::new(|| {
    let f = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"sandbox_check".as_ptr()) };
    // SAFETY: the signature it has had since it is there; the live test asks it on each new macOS
    (!f.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, Check>(f) })
});

/// The two names of practorum/sandbox.py `mark_names`.
fn names(mark: &str) -> [String; 2] {
    [format!("com.practorum.job.{mark}"), format!("com.practorum.nojob.{mark}")]
}

/// What the system says of both names: 1 refused, 0 allowed, else an error. The job's refused and the other one allowed: the mark.
/// Both refused: another sandbox, which refuses all it does not know, or a process that is gone.
fn means(said: [c_int; 2]) -> bool {
    said == [1, 0]
}

fn marked(pid: i32, mark: &str) -> bool {
    const BY_NAME: c_int = 2;
    const NO_REPORT: c_int = 0x4000_0000;
    let Some(check) = *CHECK else { return false };
    pid > 0 && means(names(mark).map(|n| CString::new(n).map_or(-1, |n| unsafe { check(pid, c"mach-lookup".as_ptr(), BY_NAME | NO_REPORT, n.as_ptr()) })))
}

/// A new mark for a program of this job: nobody can have it already.
fn new_mark(job: &str) -> Result<String, String> {
    let mut b = [0u8; 6];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b).map_err(|_| "no random bytes")?;
    let mark = format!("{job}-{}", b.iter().map(|b| format!("{b:02x}")).collect::<String>());
    if is_mark(&mark) { Ok(mark) } else { Err("This job has no plain id.".into()) }
}

fn is_mark(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

// ---------- the start and the end ----------

/// One file for each mark in use, which says whose app it is: what a killed helper or a killed app left is found by it.
fn notes(state: &Path) -> PathBuf {
    state.join("desk-built")
}

/// Where the programs of a job keep their data, so that one started again finds it: they may not write in the user's own Library.
/// Only the app makes it, and only the first time is anything made in it: afterwards a program may have put links there.
fn home(state: &Path, job: &str) -> std::io::Result<PathBuf> {
    let home = homes(state).join(job);
    let mut dir = fs::DirBuilder::new();
    dir.recursive(true).mode(0o700).create(homes(state))?;
    match dir.recursive(false).create(&home) {
        Ok(()) => dir.recursive(true).create(home.join("Library/Application Support"))?,
        // a link there, which only someone outside the sandbox could put, would lead the program's data anywhere
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && fs::symlink_metadata(&home)?.is_dir() => {}
        Err(e) => return Err(e),
    }
    Ok(home)
}

fn homes(state: &Path) -> PathBuf {
    state.join("desk-built-home")
}

fn helper(state: &Path) -> Command {
    let mut cmd = Command::new(crate::python());
    #[cfg(not(test))]
    let home = crate::practorum_home();
    #[cfg(test)]
    let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    cmd.args(["-I", "-B"]).arg(home.join("practorum/desk_start.py")).env("PRACTORUM_STATE", state).current_dir("/");
    cmd.process_group(0).stdout(Stdio::piped());
    cmd
}

/// The copies that the app bundles of a job start from, one folder for each start, named by its mark (as its note is). No sandboxed
/// command may write there (sandbox.py `desk_built_root`), so what was checked in a copy is what runs.
pub fn copies(state: &Path, job: &str) -> PathBuf {
    notes(state).join(job)
}

/// Starts what `plan` checked. A program in an app bundle starts from a copy of the bundle, which is checked again (`kept`): the
/// agent can write the worktree at any time, also after `plan`, and the system keeps what it finds in a bundle that ran. It returns
/// when the program runs, after some tenths of a second; at most 30 s.
pub fn start(f: For, plan: &Plan) -> Result<Box<dyn Started>, String> {
    from(f, plan, true)
}

/// `copied`: false only for the live test of the sandbox behind the check, which starts a bundle the check refuses from the worktree.
fn from(f: For, plan: &Plan, copied: bool) -> Result<Box<dyn Started>, String> {
    crate::still_there(f.worktree)?;
    let wt = f.worktree.canonicalize().map_err(|_| "The worktree of this run is not there.")?;
    let hidden = match f.hides { Some(false) => "no", Some(true) => "yes", None => "unknown" };
    let mark = new_mark(f.job)?;
    let home = home(f.state, f.job).map_err(|e| format!("The folder for the program's data could not be made, so it was not started: {e}"))?;
    let note = notes(f.state).join(&mark);
    let me = std::process::id() as i32;
    // first: without it nobody could end the program after a crash; and a copy without its note is taken away (`drop_copies`)
    fs::DirBuilder::new().recursive(true).mode(0o700).create(notes(f.state)).and_then(|_| fs::write(&note, format!("{me} {}", ax::started(me).unwrap_or(0))))
        .map_err(|e| format!("The note on the program could not be written, so it was not started: {e}"))?;
    drop_copies(f.state);
    let copy = copies(f.state, f.job).join(&mark);
    let gone = |why: String| {
        let _ = fs::remove_dir_all(&copy);
        let _ = fs::remove_file(&note);
        why
    };
    let mut head = if copied { what_runs(plan, &wt, &copy, f.state).map_err(gone)? } else { vec![plan.program.clone()] };
    let mut cmd = helper(f.state);
    cmd.arg("--worktree").arg(f.worktree).arg("--folder").arg(&plan.folder).args(["--mark", &mark, "--hidden", hidden, "--home"]).arg(home);
    if plan.script.is_some() && head.first() != Some(&plan.program) && crate::desk::built::plain(&head[0]).starts_with("python") {
        cmd.arg("--executable").arg(&plan.program);
    }
    for (name, port) in f.ports {
        cmd.arg("--port").arg(format!("{name}={port}"));
    }
    cmd.arg("--").args(&head).args(&plan.args).stdin(Stdio::piped()).stderr(f.log);
    let mut child = cmd.no_grants().spawn().map_err(|e| gone(format!("The helper that starts the program did not start: {e}")))?;
    let said = lines(&mut child);
    let mut p = Program { child, said, state: f.state.into(), mark, copy, program: head.swap_remove(0), pid: 0, started: 0, gone: false };
    let said = p.said.recv_timeout(STARTS).unwrap_or_default();
    if let (Some(pid), Some(started)) = (said["pid"].as_i64().and_then(|p| i32::try_from(p).ok()), said["started"].as_u64()) {
        (p.pid, p.started) = (pid, started);
        return Ok(Box::new(p));
    }
    let why = said["error"].as_str().unwrap_or("The helper that starts the program gave no answer.").to_string();
    p.settle(&said);
    Err(why)   // dropping `p` ends what there may be
}

/// What the helper starts, looked at again now, as the worktree may have changed since `plan`: the arguments before the program's own.
/// A program planned in a bundle runs from a checked copy of the bundle and a native program from a checked copy of its file, both
/// in `copy`; a script by the interpreter its #! line names, which only reads it; an interpreter's script only from the worktree and
/// outside any bundle. What no longer agrees with the plan is refused. An interpreter only from where no sandboxed command writes.
fn what_runs(plan: &Plan, wt: &Path, copy: &Path, state: &Path) -> Result<Vec<PathBuf>, String> {
    let changed = || format!("{} has changed since it was checked: start it again.", plan.program.display());
    let real = |p: &Path| p.canonicalize().ok();
    let plain = |p: &Path| real(p).as_deref() == Some(p);   // no link on the way to it
    if let Some(script) = &plan.script {
        let ok = real(&plan.program).is_some_and(|r| !r.starts_with(wt)) && plain(script) && script.starts_with(wt) && bundle_root(script, wt).is_none();
        if !ok {
            return Err(changed());
        }
        // what starts is the file checked here, never the link, which the agent can swap after the check; a venv's Python is told
        // the link's path apart (`--executable`), by which it finds the venv's packages
        let it = real(&plan.program).ok_or_else(changed)?;
        if let Some(why) = interpreter_refused(&it, &writable(state, wt)?).or_else(|| venv_refused(&plan.program, &it)) {
            return Err(format!("{} ({}) {why}", plan.program.display(), it.display()));
        }
        return Ok(vec![it]);
    }
    match (&plan.bundle, bundle_root(&plan.program, wt)) {
        (Some(app), Some(now)) if app == now => {
            let inside = plan.program.strip_prefix(app).map_err(|_| changed())?;
            let to = copy_into(app, copy)?;
            checked_copy(&to, inside, copy).map(|p| vec![p]).map_err(|kept| match kept {
                Some(what) => crate::desk::built::kept_why(&plan.program.display().to_string(), &what),
                None => changed(),
            })
        }
        (None, None) if plain(&plan.program) && plan.program.starts_with(wt) => {
            if mach_o(&plan.program) {
                let to = copy_into(&plan.program, copy)?;
                let inside = real(copy).is_some_and(|c| to.starts_with(c));
                return if inside && plain(&to) && fs::symlink_metadata(&to).is_ok_and(|m| m.is_file()) && mach_o(&to) { Ok(vec![to]) } else { Err(changed()) };
            }
            let words = shebang(&plan.program).ok_or_else(|| format!(
                "{} is neither a program nor a script whose first line names its interpreter (#!).", plan.program.display()))?;
            let mut head = interpreter(&words, &writable(state, wt)?).map_err(|why| format!("The #! line of {}: {why}", plan.program.display()))?;
            head.push(plan.program.clone());
            Ok(head)
        }
        _ => Err(changed()),
    }
}

/// Why a Python reached by `link`, a venv's link to `it`, may not start by `it`: a Python older than 3.10 does not take the venv
/// from PYTHONEXECUTABLE, so its packages would not be found; a venv whose version is not known is refused alike.
fn venv_refused(link: &Path, it: &Path) -> Option<String> {
    if link == it || !crate::desk::built::plain(it).starts_with("python") {
        return None;
    }
    let cfg = link.ancestors().skip(1).take(2).find_map(|d| fs::read_to_string(d.join("pyvenv.cfg")).ok())?;
    let version = cfg.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| matches!(k.trim(), "version" | "version_info"))
        .and_then(|(_, v)| { let mut n = v.trim().split('.').map(|n| n.parse::<u32>().ok()); Some((n.next()??, n.next()??)) });
    match version {
        Some(v) if v >= (3, 10) => None,
        _ => Some("is a venv's Python older than 3.10 or of no known version: it would not find the venv's packages. Make the venv with Python 3.10 or later.".into()),
    }
}

/// Where `/usr/bin/env NAME` on a #! line may find NAME: the system's folders and Homebrew's, never the PATH a tester or agent set.
const ENV_PATH: [&str; 4] = ["/usr/bin", "/bin", "/usr/local/bin", "/opt/homebrew/bin"];

/// The options an interpreter may have on a #! line: none that runs something other than the script (`-c`, `-m`, `-S` of env).
fn options_of(interpreter: &str) -> &'static [&'static str] {
    if interpreter == "python" { &["-u", "-E", "-s", "-I"] } else { &[] }
}

/// What starts a script whose #! line has `words`: the interpreter's real path and its options, all checked. Err: why not.
fn interpreter(words: &[PathBuf], writable: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let (first, rest) = words.split_first().ok_or("it names no interpreter.")?;
    let real = |p: &Path| p.canonicalize().ok().filter(|r| fs::metadata(r).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0));
    let mut it = real(first).filter(|_| first.is_absolute()).ok_or(format!("{} is not a program that is there.", first.display()))?;
    let mut options = rest;
    if it == Path::new("/usr/bin/env") {
        let [name] = rest else { return Err("/usr/bin/env may only be given the bare name of an interpreter.".into()) };
        let n = name.to_str().filter(|n| !n.starts_with('-') && !n.contains(['/', '='])).ok_or("/usr/bin/env may only be given the bare name of an interpreter.")?;
        it = ENV_PATH.iter().find_map(|d| real(&Path::new(d).join(n))).ok_or(format!("{n} is in none of {}.", ENV_PATH.join(", ")))?;
        options = &[];
    }
    if let Some(why) = interpreter_refused(&it, writable) {
        return Err(format!("{} {why}", it.display()));
    }
    let allowed = options_of(&crate::desk::built::plain(&it));
    if let Some(o) = options.iter().find(|o| !o.to_str().is_some_and(|o| allowed.contains(&o))) {
        return Err(format!("{} is not an option that {} may be given there.", o.display(), it.display()));
    }
    Ok([&[it][..], options].concat())
}

/// Why `interpreter`, a real path, may not run a script: in a folder a sandboxed command may write (`writable`, a run's folder) it
/// could be anything an agent made, and in an app bundle the system would keep what the bundle holds. Asked of the disk, so that
/// no spelling of a path gets past it.
fn interpreter_refused(interpreter: &Path, writable: &[PathBuf]) -> Option<String> {
    let id = |p: &Path| fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    let roots: Vec<_> = writable.iter().filter_map(|r| id(r)).collect();
    let runs = interpreter.iter().any(|c| c.eq_ignore_ascii_case(".practorum"));
    if runs || interpreter.ancestors().skip(1).any(|a| id(a).is_some_and(|a| roots.contains(&a))) {
        return Some("is in a folder that a sandboxed command may write, so it could be anything an agent made.".into());
    }
    bundle_root(interpreter, Path::new("/")).is_some().then(|| "is in an app bundle: start it as one.".into())
}

/// The folders that a sandboxed command may write (sandbox.py `_defaults` and `settings`), besides the folders of runs. Err: the
/// user's sandbox settings are not valid, so what they allow is not known.
fn writable(state: &Path, wt: &Path) -> Result<Vec<PathBuf>, String> {
    // the state holds each worktree's own caches (sandbox.py `cache_dir`), /private/var/folders its own temp and cache folders
    // (`_user_dirs`); the tool caches the user's programs share are read-only there
    let mut roots: Vec<PathBuf> = [wt, state, Path::new("/tmp"), Path::new("/private/tmp"), Path::new("/dev"), Path::new("/private/var/folders")].map(PathBuf::from).into();
    roots.extend(std::env::var_os("TMPDIR").map(PathBuf::from));
    let file = state.join("sandbox.json");
    let bad = |e: String| format!("{} is not valid ({e}), so where a sandboxed command may write is not known.", file.display());
    match fs::read(&file) {
        Ok(text) => {
            let v: Value = serde_json::from_slice(&text).map_err(|e| bad(e.to_string()))?;
            match &v["writable"] {
                Value::Null => {}
                Value::Array(a) => roots.extend(a.iter().map(|f| f.as_str().map(PathBuf::from).ok_or_else(|| bad("a folder that is not text".into()))).collect::<Result<Vec<_>, _>>()?),
                _ => return Err(bad("writable is not a list".into())),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(bad(e.to_string())),
    }
    Ok(roots)
}

/// The interpreter and its arguments on the #! line of a script, split as macOS splits them. None: no such line.
fn shebang(script: &Path) -> Option<Vec<PathBuf>> {
    let mut b = [0u8; 512];
    let n = fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(script).and_then(|mut f| f.read(&mut b)).ok()?;
    let line = b[..n].strip_prefix(b"#!")?.split(|c| *c == b'\n').next()?;
    let words: Vec<PathBuf> = line.split(|c| matches!(c, b' ' | b'\t')).filter(|w| !w.is_empty()).map(|w| std::ffi::OsStr::from_bytes(w).into()).collect();
    (!words.is_empty()).then_some(words)
}

/// The app bundle that `program` (its real path) is in: the outermost folder in `wt` whose next step towards it is its Contents
/// folder, as the disk finds that.
fn bundle_root<'a>(program: &'a Path, wt: &Path) -> Option<&'a Path> {
    let next_is_contents = |d: &Path| match (program.strip_prefix(d).ok().and_then(|r| r.iter().next()), contents(d)) {
        (Some(next), Some(c)) => same(&d.join(next), &c),
        _ => false,
    };
    program.ancestors().skip(1).take_while(|d| d.starts_with(wt)).filter(|d| next_is_contents(d)).last()
}

/// Copies `app`, a bundle or a file, into the new folder `into`: APFS clones it at once, else it is copied, links as links. Its path.
fn copy_into(app: &Path, into: &Path) -> Result<PathBuf, String> {
    const CLONE_NOFOLLOW: u32 = 1;
    let failed = |e: std::io::Error| format!("The app could not be copied to start it from there: {e}");
    fs::DirBuilder::new().recursive(true).mode(0o700).create(into.parent().unwrap_or(into)).map_err(failed)?;
    fs::DirBuilder::new().mode(0o700).create(into).map_err(failed)?;
    let to = into.join(app.file_name().unwrap_or_default());
    let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|_| "A path of the app holds a null character.".to_string());
    // SAFETY: two paths that live for the call
    if unsafe { libc::clonefile(c(app)?.as_ptr(), c(&to)?.as_ptr(), CLONE_NOFOLLOW) } == 0 {
        return Ok(to);
    }
    let e = std::io::Error::last_os_error();
    if !matches!(e.raw_os_error(), Some(libc::EXDEV | libc::ENOTSUP)) {
        return Err(failed(e));
    }
    let ok = Command::new("/bin/cp").arg("-RP").arg(app).arg(&to).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).no_grants().status();
    ok.map_err(failed)?.success().then_some(to).ok_or_else(|| "The app could not be copied to start it from there.".into())
}

/// The program in the copy `to` of a bundle (in the folder `copy`), at `inside` it, once the copy is seen to be that bundle: the disk
/// finds the bundle there again, no link is on the way from the copy to the program, and nothing in it is kept. Err(Some): what
/// is kept; Err(None): it is not that bundle.
fn checked_copy(to: &Path, inside: &Path, copy: &Path) -> Result<PathBuf, Option<String>> {
    let (Ok(copy), Ok(to)) = (copy.canonicalize(), to.canonicalize()) else { return Err(None) };
    let program = to.join(inside);
    if program.canonicalize().ok().as_ref() != Some(&program) || !program.starts_with(&copy) || bundle_root(&program, &copy) != Some(&to) {
        return Err(None);
    }
    kept(&program, &copy).map_or(Ok(program), |what| Err(Some(what)))
}

/// Takes away the copies that no start holds any more: their note is gone, as their app was killed or ended them.
fn drop_copies(state: &Path) {
    let dirs = |d: &Path| fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect::<Vec<_>>();
    for job in dirs(&notes(state)) {
        for copy in dirs(&job) {
            if copy.file_name().is_none_or(|m| !notes(state).join(m).is_file()) {
                let _ = fs::remove_dir_all(&copy);
            }
        }
        let _ = fs::remove_dir(&job);   // only when it is empty
    }
}

/// Each line of a helper, as it comes.
fn lines(child: &mut Child) -> Receiver<Value> {
    let (tx, rx) = channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(serde_json::from_str(&line).unwrap_or_default());
            }
        });
    }
    rx
}

struct Program {
    child: Child,
    said: Receiver<Value>,
    state: PathBuf,
    mark: String,
    /// The folder of its copy; there may be none.
    copy: PathBuf,
    /// What runs: the program in the copy, or in the worktree.
    program: PathBuf,
    pid: i32,
    started: u64,
    gone: bool,
}

impl Program {
    /// Takes what the helper said of the end. Only then are its copy and then its note done with.
    fn settle(&mut self, said: &Value) -> End {
        let end = end_in(said, &self.mark);
        if end == End::Gone {
            self.gone = true;
            if fs::remove_dir_all(&self.copy).is_ok() || !self.copy.exists() {
                let _ = self.copy.parent().map(fs::remove_dir);   // the job's folder, when it is empty
                let _ = fs::remove_file(notes(&self.state).join(&self.mark));
            }
        }
        end
    }
}

/// What {"left": {mark: …}} says. Anything that is not a plain list of processes: not sure.
fn end_in(said: &Value, mark: &str) -> End {
    let pids = said["left"][mark].as_array().and_then(|l| l.iter().map(|p| p.as_i64().and_then(|p| i32::try_from(p).ok())).collect::<Option<Vec<_>>>());
    match pids {
        None => End::NotSure,
        Some(p) if p.is_empty() => End::Gone,
        Some(p) => End::Left(p),
    }
}

impl Started for Program {
    fn pid(&self) -> i32 {
        self.pid
    }
    fn started(&self) -> u64 {
        self.started
    }
    fn program(&self) -> Option<PathBuf> {
        Some(self.program.clone())
    }
    fn mine(&self, pid: i32) -> bool {
        marked(pid, &self.mark)
    }
    fn end(&mut self) -> End {
        if self.gone {
            return End::Gone;
        }
        if self.child.stdin.take().is_some() {   // lets go of the helper, which ends all
            let said = self.said.recv_timeout(ENDS).unwrap_or_default();
            let _ = self.child.kill();
            let _ = self.child.wait();
            if self.settle(&said) == End::Gone {
                return End::Gone;
            }
        }
        // the helper was killed, or could not do it
        let said = end_marks(&self.state, std::slice::from_ref(&self.mark));
        self.settle(&said)
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.end();
    }
}

/// A helper that only ends what has these marks.
fn end_marks(state: &Path, marks: &[String]) -> Value {
    let mut cmd = helper(state);
    cmd.arg("--end").args(marks).stdin(Stdio::null()).stderr(Stdio::null());
    let Ok(mut child) = cmd.no_grants().spawn() else { return Value::Null };
    let said = lines(&mut child).recv_timeout(ENDS * marks.len() as u32).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    said
}

/// When the app starts, before any job: ends what an app or a helper that was killed left behind. What another copy of the app that
/// runs now has started is not touched. A note goes only when all of it is surely gone, and then the data of its job too.
pub fn sweep(state: &Path) {
    let dir = notes(state);
    let notes = fs::read_dir(&dir).into_iter().flatten().flatten().filter(|f| f.file_type().is_ok_and(|t| t.is_file()));
    let marks: Vec<String> = notes.filter_map(|f| f.file_name().into_string().ok()).filter(|m| is_mark(m)).filter(|m| {
        let who = fs::read_to_string(dir.join(m)).unwrap_or_default();
        let app = who.split_once(' ').and_then(|(pid, at)| Some((pid.parse::<i32>().ok()?, at.parse::<u64>().ok()?)));
        app.is_none_or(|(pid, at)| pid == std::process::id() as i32 || ax::started(pid) != Some(at))
    }).collect();
    let said = if marks.is_empty() { Value::Null } else { end_marks(state, &marks) };
    for m in marks.iter().filter(|m| end_in(&said, m) == End::Gone) {
        let _ = fs::remove_file(dir.join(m));
    }
    drop_copies(state);
    let names = |d: &Path| fs::read_dir(d).into_iter().flatten().flatten().filter_map(|f| f.file_name().into_string().ok()).collect::<Vec<_>>();
    let in_use = names(&dir);
    for job in names(&homes(state)).iter().filter(|j| !in_use.iter().any(|m| mark_of_job(m, j))) {
        let _ = fs::remove_dir_all(homes(state).join(job));
    }
}

/// Whether a mark (`<job>-<12 hex>`, new_mark) is this job's. The whole id, so one job's id being the start of another's (run, run-1)
/// does not keep the shorter job's data from being cleared.
fn mark_of_job(mark: &str, job: &str) -> bool {
    mark.strip_prefix(job).and_then(|r| r.strip_prefix('-')).is_some_and(|h| h.len() == 12 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

// ---------- a process as it runs ----------

/// `mine`: what `Runs::mine` says of it. None: it is gone, or the number went to another process while it was read.
pub fn proc_of(pid: i32, mine: &dyn Fn(i32) -> bool) -> Option<Proc> {
    let started = ax::started(pid)?;
    let program = program_of(pid);
    let script = program.as_deref().filter(|p| takes_a_script(p)).and_then(|p| {
        let args = args_of(pid)?;
        let script = Path::new(args.get(script_at(p, &args)?)?);
        folder_of(pid).unwrap_or_default().join(script).canonicalize().ok()
    });
    let p = Proc { pid, started, program, script, mine: mine(pid) };
    (ax::started(pid) == Some(started)).then_some(p)
}

#[repr(C)]
struct Region {
    /// `struct proc_regioninfo`; its last two are the address and the size.
    info: [u64; 12],
    file: libc::vnode_info_path,
}

/// The program file of a process, when that file is still the one that runs: it was not replaced or deleted since.
pub(super) fn program_of(pid: i32) -> Option<PathBuf> {
    const MOST: usize = 4096;
    const REGION: i32 = 8;   // PROC_PIDREGIONPATHINFO
    let mut buf = [0u8; 4 * libc::PATH_MAX as usize];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(buf.get(..usize::try_from(n).ok().filter(|n| *n > 0)?)?));
    let there = fs::symlink_metadata(&path).ok().filter(|m| m.is_file())?;
    let (mut r, mut at): (Region, u64) = (unsafe { std::mem::zeroed() }, 0);
    let size = size_of::<Region>() as i32;
    for _ in 0..MOST {
        if unsafe { libc::proc_pidinfo(pid, REGION, at, (&raw mut r).cast(), size) } != size {
            return None;
        }
        let file = &r.file.vip_vi.vi_stat;
        if (u64::from(file.vst_dev), file.vst_ino) == (there.dev(), there.ino()) {
            return Some(path);
        }
        at = r.info[10].checked_add(r.info[11]).filter(|next| *next > at)?;
    }
    None
}

fn folder_of(pid: i32) -> Option<PathBuf> {
    let mut i: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_vnodepathinfo>() as i32;
    if unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut i).cast(), size) } != size {
        return None;
    }
    let path = i.pvi_cdir.vip_path.as_flattened().iter().take_while(|c| **c != 0).map(|c| *c as u8).collect::<Vec<_>>();
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&path)))
}

/// The arguments of a process, without its name. It can change them, so they only count for a process that is the job's own.
fn args_of(pid: i32) -> Option<Vec<String>> {
    let mut buf = vec![0u8; 1 << 20];   // as much as the system allows
    let (mut mib, mut len) = ([libc::CTL_KERN, libc::KERN_PROCARGS2, pid], buf.len());
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) } != 0 {
        return None;
    }
    args_in(buf.get(..len)?)
}

/// How many there are, the program's path, some zeros, then each argument.
fn args_in(b: &[u8]) -> Option<Vec<String>> {
    let (n, rest) = b.split_first_chunk::<4>()?;
    let n = usize::try_from(i32::from_ne_bytes(*n)).ok()?;
    let rest = &rest[rest.iter().position(|c| *c == 0)?..];
    let rest = &rest[rest.iter().position(|c| *c != 0)?..];
    Some(rest.split(|c| *c == 0).take(n).skip(1).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
}

// ---------- the disk and the installed apps ----------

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
    fn told_id(&self, pid: i32) -> String {
        told_id(pid)
    }
    fn installed(&self, id: &str, worktree: &Path, state: &Path) -> bool {
        installed(id, worktree, state)
    }
    fn copies(&self, state: &Path, job: &str) -> PathBuf {
        copies(state, job)
    }
    fn sweep(&self, state: &Path) {
        sweep(state)
    }
}

impl Files for Disk {
    fn real(&self, p: &Path) -> Option<PathBuf> {
        p.canonicalize().ok()
    }
    fn is_dir(&self, p: &Path) -> bool {
        p.is_dir()
    }
    fn can_run(&self, p: &Path) -> bool {
        p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    fn main_of(&self, app: &Path) -> Option<String> {
        in_plist(app, "CFBundleExecutable")
    }
    fn id_of(&self, app: &Path) -> Option<String> {
        in_plist(app, "CFBundleIdentifier")
    }
    fn which(&self, name: &str) -> Option<PathBuf> {
        std::env::split_paths(&crate::grants::child_path()?).filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| self.can_run(p))
    }
    fn library(&self) -> Option<PathBuf> {
        account_home()?.join("Library").canonicalize().ok()
    }
    fn bundle(&self, program: &Path, wt: &Path) -> Result<Option<PathBuf>, String> {
        match kept(program, wt) {
            Some(what) => Err(what),
            None => Ok(bundle_root(program, wt).map(Into::into)),
        }
    }
}

/// Folders of a bundle that the system finds and keeps on its own once the app has run: Quick Look and Spotlight plug-ins, login
/// items, launchd jobs, privileged helpers, system extensions. In the Contents folder of any bundle in it.
const KEPT: &[&str] = &["Library/QuickLook", "Library/Spotlight", "Library/LoginItems", "Library/SystemExtensions", "Library/LaunchAgents",
                        "Library/LaunchDaemons", "Library/LaunchServices"];
/// Where the system looks for app extensions. An app may keep its own libraries there too (Qt does), so these may hold folders and
/// plain Mach-O libraries only: no bundle, nothing else.
const PLUG_INS: &[&str] = &["PlugIns", "Extensions"];
/// What a bundle in such a folder is called.
const BUNDLE_KINDS: &[&str] = &["appex", "bundle", "plugin", "app", "xpc"];
/// Bundles of that kind wherever they are in it.
const KEPT_KINDS: &[&str] = &["appex", "qlgenerator", "mdimporter", "systemextension", "dext", "kext"];
/// What an Info.plist declares that lets the system open the app or a part of it later: a URL scheme, a document or file type, a
/// service, a privileged helper, an extension.
const DECLARED: &[&str] = &["CFBundleURLTypes", "CFBundleDocumentTypes", "UTExportedTypeDeclarations", "NSServices", "SMPrivilegedExecutables",
                            "SMAuthorizedClients", "NSExtension", "EXAppExtensionAttributes"];
/// A bundle with more files is not looked through, so it is refused.
const MOST_FILES: usize = 100_000;

/// The same file: what the disk says, which folds case as it does.
fn same(a: &Path, b: &Path) -> bool {
    matches!((fs::symlink_metadata(a), fs::symlink_metadata(b)), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

/// The Contents folder of a bundle at `d`, found by the disk; not a link.
fn contents(d: &Path) -> Option<PathBuf> {
    let c = d.join("Contents");
    fs::symlink_metadata(&c).is_ok_and(|m| m.is_dir()).then_some(c)
}

/// What in a plug-in folder is more than folders and plain Mach-O libraries, or cannot be read.
fn not_plain(folder: &Path) -> Option<PathBuf> {
    let (mut todo, mut files) = (vec![folder.to_path_buf()], 0);
    while let Some(dir) = todo.pop() {
        let Some(entries) = fs::read_dir(&dir).ok().and_then(|d| d.collect::<Result<Vec<_>, _>>().ok()) else { return Some(dir) };
        for e in entries {
            files += 1;
            let p = e.path();
            let m = fs::symlink_metadata(&p);
            let kind = |ks: &[&str]| p.extension().is_some_and(|x| ks.iter().any(|k| x.eq_ignore_ascii_case(k)));
            let plain_dir = m.as_ref().is_ok_and(|m| m.is_dir()) && !kind(BUNDLE_KINDS) && fs::symlink_metadata(p.join("Contents")).is_err();
            if files > MOST_FILES || !(plain_dir || m.as_ref().is_ok_and(|m| m.is_file()) && kind(&["dylib", "so"]) && mach_o(&p)) {
                return Some(p);
            }
            if plain_dir {
                todo.push(p);
            }
        }
    }
    None
}

/// Whether a file begins as a Mach-O file does, thin or fat, of either byte order.
fn mach_o(file: &Path) -> bool {
    let mut b = [0u8; 4];
    fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(file).and_then(|mut f| f.read_exact(&mut b)).is_ok()
        && [0xfeed_face, 0xfeed_facf, 0xcefa_edfe, 0xcffa_edfe, 0xcafe_babe, 0xbeba_feca, 0xcafe_babf, 0xbfba_feca].contains(&u32::from_be_bytes(b))
}

/// One of a framework's own links: `Versions/Current` to a version beside it, or one at its top into `Versions/Current`. What it
/// leads to is in the bundle, and looked through there.
fn frameworks_own(link: &Path) -> bool {
    let (Some(dir), Ok(to)) = (link.parent(), fs::read_link(link)) else { return false };
    let framework = |d: &Path| d.extension().is_some_and(|x| x == "framework");
    let plain = |p: &Path| p.components().all(|c| matches!(c, std::path::Component::Normal(_)));
    let to_version = link.file_name().is_some_and(|n| n == "Current") && dir.file_name().is_some_and(|n| n == "Versions")
        && dir.parent().is_some_and(framework) && to.components().count() == 1 && plain(&to);
    to_version || framework(dir) && plain(&to) && to.strip_prefix("Versions/Current").is_ok_and(|r| r.components().count() == 1)
}

/// What in the app bundle around `program` (its real path, in `wt`) the system would keep and could start after the test (Files::kept).
/// The whole bundle is looked through, bundles in it too. Fail closed: a link (but for a framework's own), a name the disk would read
/// as another plain one, what cannot be read and too many files count as such a part. Whether a kept folder is there is asked of
/// the disk, which folds case by its own rules. None: nothing, or no bundle.
pub fn kept(program: &Path, wt: &Path) -> Option<String> {
    let root = bundle_root(program, wt)?;
    let name = |p: &Path| p.strip_prefix(wt).unwrap_or(p).display().to_string();
    let folds = |c: char| !c.is_ascii() && c.to_lowercase().chain(c.to_uppercase()).any(|u| u.is_ascii());
    let (mut todo, mut files) = (vec![root.to_path_buf()], 0);
    while let Some(dir) = todo.pop() {
        if let Some(c) = contents(&dir) {
            if let Some(k) = KEPT.iter().map(|k| c.join(k)).find(|k| fs::symlink_metadata(k).is_ok()) {
                return Some(name(&k));
            }
            if let Some(p) = PLUG_INS.iter().map(|k| c.join(k)).filter(|k| fs::symlink_metadata(k).is_ok()).find_map(|k| not_plain(&k)) {
                return Some(format!("{}, in a plug-in folder, which may hold only plain libraries (.dylib, .so) here", name(&p)));
            }
        }
        let Some(entries) = fs::read_dir(&dir).ok().and_then(|d| d.collect::<Result<Vec<_>, _>>().ok()) else {
            return Some(format!("{}, a folder that could not be read", name(&dir)));
        };
        for e in entries {
            files += 1;
            if files > MOST_FILES {
                return Some(format!("more than {MOST_FILES} files, too many to look through"));
            }
            let p = e.path();
            if p.extension().is_some_and(|x| KEPT_KINDS.iter().any(|k| x.eq_ignore_ascii_case(k))) {
                return Some(name(&p));
            }
            if e.file_name().to_string_lossy().chars().any(folds) {
                return Some(format!("{}, a name with a letter that the disk reads as a plain one", name(&p)));
            }
            let Ok(t) = e.file_type() else { return Some(format!("{}, a file that could not be read", name(&p))) };
            if t.is_symlink() {
                if !frameworks_own(&p) || !p.canonicalize().is_ok_and(|r| r.starts_with(root)) {
                    return Some(format!("{}, a link, which only a framework's own may be here", name(&p)));
                }
            } else if t.is_dir() {
                todo.push(p);
            } else if e.file_name().eq_ignore_ascii_case("Info.plist") {
                let Some(dict) = plist_at(&p) else { return Some(format!("{}, an Info.plist that could not be read", name(&p))) };
                let has = |k: &str| dict.objectForKey(&NSString::from_str(k)).is_some();
                // a helper inside that runs in the background only may be one that the system starts
                let own = p.parent().is_some_and(|c| c.parent() == Some(root) && contents(root).is_some_and(|rc| same(c, &rc)));
                if let Some(k) = DECLARED.iter().copied().chain((!own).then_some("LSBackgroundOnly")).find(|k| has(k)) {
                    return Some(format!("{k} in {}", name(&p)));
                }
            }
        }
    }
    None
}

/// The user's home from the account record, not $HOME: the one whose Library the marked sandbox denies (sandbox.py).
fn account_home() -> Option<PathBuf> {
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: the documented reentrant call, given a buffer and its size; what `pw` points to lives in `buf`, read before it goes
    let (mut pw, mut found) = (unsafe { std::mem::zeroed::<libc::passwd>() }, std::ptr::null_mut());
    let ok = unsafe { libc::getpwuid_r(libc::getuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut found) } == 0 && !found.is_null() && !pw.pw_dir.is_null();
    ok.then(|| PathBuf::from(std::ffi::OsStr::from_bytes(unsafe { std::ffi::CStr::from_ptr(pw.pw_dir) }.to_bytes())))
}

/// A text in the `Info.plist` of an `.app` folder.
fn in_plist(app: &Path, key: &str) -> Option<String> {
    let text = plist_at(&app.join("Contents/Info.plist"))?.objectForKey(&NSString::from_str(key))?;
    text.downcast::<NSString>().ok().map(|s| ax::string(&s))
}

/// The dictionary in a plist file. An agent may have put it there: it must not keep the app waiting.
fn plist_at(file: &Path) -> Option<Retained<NSDictionary>> {
    const MAX: u64 = 1 << 20;
    let f = fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(file).ok()?;
    f.metadata().ok().filter(|m| m.is_file() && m.len() <= MAX)?;
    let mut b = vec![];
    f.take(MAX).read_to_end(&mut b).ok()?;
    let (data, none) = (NSData::with_bytes(&b), std::ptr::null_mut::<*mut AnyObject>());
    // SAFETY: the documented call; every object it gives is checked for its kind before use
    let all: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSPropertyListSerialization), propertyListWithData: &*data, options: 0usize, format: std::ptr::null_mut::<usize>(), error: none] };
    all?.downcast::<NSDictionary>().ok()
}

/// The id that the system knows of a process, for `Runs::ids`. For a program in this sandbox it often knows none (macOS 15 and 26).
pub fn told_id(pid: i32) -> String {
    ax::running(pid).and_then(|a| a.bundleIdentifier()).map(|b| ax::string(&b)).unwrap_or_default()
}

/// Whether the user has an app with this id: one that is not in this worktree, nor in a folder where runs build, nor a copy that
/// the app started a built one from (`state`: the app's state folder).
pub fn installed(id: &str, worktree: &Path, state: &Path) -> bool {
    let all = NSWorkspace::sharedWorkspace().URLsForApplicationsWithBundleIdentifier(&NSString::from_str(id));
    all.iter().filter_map(|u| u.path()).any(|p| elsewhere(Path::new(&ax::string(&p)), worktree, state))
}

fn elsewhere(app: &Path, worktree: &Path, state: &Path) -> bool {
    let app = app.canonicalize().unwrap_or_else(|_| app.into());
    let copies = notes(state).canonicalize().unwrap_or_else(|_| notes(state));
    !app.starts_with(worktree) && !app.starts_with(copies) && !app.components().any(|c| c.as_os_str() == ".practorum")
}

#[cfg(test)]
mod tests;
