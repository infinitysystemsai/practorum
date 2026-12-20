//! Terminals for the side panel: the user's login shell on a PTY, output streamed as events.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtyPair, PtySize};
use serde_json::json;
use tauri::{AppHandle, Emitter};

struct Session {
    master: Mutex<Box<dyn MasterPty + Send>>,
    input: SyncSender<Vec<u8>>,  // to the session's writer thread: a program that does not read blocks that thread only
    pid: Option<i32>,
    exited: Arc<AtomicBool>,
    recent: Mutex<(String, u64)>,  // the newest output, for a panel that attaches again after a reload, and its last chunk's number
    page: Mutex<(String, u64)>,  // the window whose panel holds it, and that window's page load (PAGE when it opened or attached)
}

/// How many times a window's page has loaded; a reload runs no cleanup, so its panels' shells are left behind.
static PAGE: AtomicU64 = AtomicU64::new(0);

/// How many writes a terminal holds while its program does not read; past that a write is refused, never waited for.
const INPUT_QUEUE: usize = 256;

/// How much of a terminal's newest output it keeps for a panel that attaches again.
const RECENT: usize = 200 * 1024;

/// `add` after `r`, keeping only the newest `cap` bytes (cut at a character).
fn keep_recent(r: &mut String, add: &str, cap: usize) {
    r.push_str(add);
    if r.len() > cap {
        let mut cut = r.len() - cap;
        while !r.is_char_boundary(cut) { cut += 1 }
        r.drain(..cut);
    }
}

static SESSIONS: LazyLock<Mutex<HashMap<u32, Arc<Session>>>> = LazyLock::new(Default::default);
static NEXT: AtomicU32 = AtomicU32::new(1);

fn session(id: u32) -> Result<Arc<Session>, String> {
    SESSIONS.lock().unwrap().get(&id).cloned().ok_or_else(|| "terminal is closed".into())
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { cols: cols.clamp(2, 1000), rows: rows.clamp(1, 500), pixel_width: 0, pixel_height: 0 }
}

/// Text from the bytes read so far; an incomplete UTF-8 sequence at the end waits for the next read.
fn take_utf8(buf: &mut Vec<u8>) -> String {
    let keep = match std::str::from_utf8(buf) {
        Err(e) if e.error_len().is_none() => buf.split_off(e.valid_up_to()),
        _ => Vec::new(),
    };
    let text = String::from_utf8_lossy(buf).into_owned();
    *buf = keep;
    text
}

#[cfg(not(target_os = "macos"))]
fn start(pair: &PtyPair, cmd: CommandBuilder) -> Result<Box<dyn Child + Send + Sync>, String> {
    pair.slave.spawn_command(cmd).map_err(|e| e.to_string())
}

/// `cmd` on the terminal, without the app's macOS permissions (grants.rs), also when they are given later: a shell runs on
/// for days. portable_pty leaves no way in for that, so this does what its spawn_command does.
#[cfg(target_os = "macos")]
fn start(pair: &PtyPair, cmd: CommandBuilder) -> Result<Box<dyn Child + Send + Sync>, String> {
    use std::os::unix::{fs::OpenOptionsExt as _, process::CommandExt as _};
    let shell = cmd.get_shell();
    let (program, name, args) = match cmd.get_argv().split_first() {
        Some((p, args)) => (p.clone(), p.clone(), args),
        None => (shell.clone().into(), format!("-{}", shell.rsplit('/').next().unwrap_or(&shell)).into(), &[][..]),   // `-zsh`: a login shell
    };
    let path = pair.master.tty_name().ok_or("the terminal has no name")?;
    let tty = || std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY).open(&path).map_err(|e| e.to_string());
    let mut c = std::process::Command::new(program);
    c.args(args).envs(cmd.iter_extra_env_as_str()).stdin(tty()?).stdout(tty()?).stderr(tty()?);
    if let Some(d) = cmd.get_cwd() { c.current_dir(d); }
    if std::env::var_os("SHELL").is_none() { c.env("SHELL", &shell); }
    // SAFETY: only async-signal-safe calls between fork and exec
    unsafe {
        c.pre_exec(|| {
            for s in [libc::SIGCHLD, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGALRM] { libc::signal(s, libc::SIG_DFL); }
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 { return Err(std::io::Error::last_os_error()) }
            // files the system's frameworks left open for children. shortcut: the first 10240 (an app has 256 unless raised)
            for fd in 3..libc::getdtablesize().min(10_240) { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC); }
            Ok(())
        });
    }
    Ok(Box::new(crate::grants::give_up(&mut c, Some(&name)).spawn().map_err(|e| format!("could not start {}: {e}", c.get_program().display()))?))
}

/// Start `cmd` on a new PTY in `cwd`. Output goes to `on_output` with each chunk's number (1, 2, …); `on_exit` runs once
/// the program has exited.
fn spawn(
    mut cmd: CommandBuilder,
    cwd: &str,
    cols: u16,
    rows: u16,
    window: &str,
    on_output: impl Fn(u32, String, u64) + Send + 'static,
    on_exit: impl FnOnce(u32) + Send + 'static,
) -> Result<u32, String> {
    if cwd.is_empty() || !Path::new(cwd).is_dir() {
        return Err(format!("not a folder: {cwd}"));
    }
    // wsl.exe takes the folder itself; a long-path prefix (`\\?\`) is no folder to start a program in
    if cfg!(windows) { cmd.args(["--cd", &crate::wsl::to_wsl(cwd)]) } else { cmd.cwd(cwd) }
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    if std::env::var_os("LANG").is_none() {
        cmd.env("LANG", "en_US.UTF-8"); // an app started from Finder has no locale; shells then mangle UTF-8
    }
    let pair = native_pty_system().openpty(size(cols, rows)).map_err(|e| e.to_string())?;
    let mut child = start(&pair, cmd)?;
    drop(pair.slave); // only the child holds the slave, so reads end when it is gone
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let (input, queued) = std::sync::mpsc::sync_channel::<Vec<u8>>(INPUT_QUEUE);
    std::thread::spawn(move || {
        for d in queued {
            if writer.write_all(&d).and_then(|_| writer.flush()).is_err() { break }
        }
    });
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let exited = Arc::new(AtomicBool::new(false));
    let s = Session {
        master: Mutex::new(pair.master),
        input,
        pid: child.process_id().map(|p| p as i32),
        exited: exited.clone(),
        recent: Mutex::new((String::new(), 0)),
        page: Mutex::new((window.to_string(), PAGE.load(Ordering::SeqCst))),
    };
    let s = Arc::new(s);
    SESSIONS.lock().unwrap().insert(id, s.clone());

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let (mut buf, mut chunk) = (Vec::new(), [0u8; 8192]);
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            let text = take_utf8(&mut buf);
            if !text.is_empty() {
                let n = { let mut r = s.recent.lock().unwrap(); keep_recent(&mut r.0, &text, RECENT); r.1 += 1; r.1 };
                on_output(id, text, n);
            }
        }
        let _ = done_tx.send(());
    });
    std::thread::spawn(move || {
        let _ = child.wait();
        exited.store(true, Ordering::SeqCst);
        // let the last output arrive first; a background job holding the PTY must not delay the exit
        let _ = done_rx.recv_timeout(Duration::from_millis(300));
        SESSIONS.lock().unwrap().remove(&id);
        on_exit(id);
    });
    Ok(id)
}

#[cfg(unix)]
use libc::{SIGHUP as HANGUP, SIGKILL as KILL};
// Windows has no hangup: either ends the shell's process tree
#[cfg(windows)]
const HANGUP: i32 = 1;
#[cfg(windows)]
const KILL: i32 = 9;

#[cfg(windows)]
fn signal(s: &Session, _: i32) {
    if let Some(pid) = s.pid { crate::kill_tree(pid) }
}

/// Hang up the shell and the job in the foreground (each is its own process group).
#[cfg(unix)]
fn signal(s: &Session, sig: i32) {
    let fg = s.master.lock().unwrap().process_group_leader();
    for pg in [fg, s.pid].into_iter().flatten() {
        unsafe { libc::killpg(pg, sig) };
    }
}

fn kill(s: Arc<Session>) {
    if s.exited.load(Ordering::SeqCst) {
        return;
    }
    signal(&s, HANGUP); // an interactive shell passes the hangup on to its jobs
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        if !s.exited.load(Ordering::SeqCst) {
            signal(&s, KILL);
        }
    });
}

/// A terminal opens in the home folder itself (a plain terminal) or in a folder the app knows (permissions.rs known).
fn check_cwd(state: &Path, chats: &Path, home: &str, cwd: &str) -> Result<(), String> {
    let real = |p: &str| Path::new(p).canonicalize().ok();
    if !home.is_empty() && real(cwd).is_some() && real(cwd) == real(home) {
        return Ok(());
    }
    crate::permissions::known_in(state, chats, cwd)
}

#[tauri::command(async)]
pub fn pty_open(app: AppHandle, window: tauri::Window, cwd: String, cols: u16, rows: u16) -> Result<u32, String> {
    check_cwd(&crate::state_dir(), &crate::chats_root(), &std::env::var("HOME").unwrap_or_default(), &cwd)?;
    let out = app.clone();
    spawn(
        // $SHELL as a login shell; on Windows the shell inside WSL, where the agent CLIs are installed and signed in
        if cfg!(windows) { CommandBuilder::new("wsl.exe") } else { CommandBuilder::new_default_prog() },
        &cwd,
        cols,
        rows,
        window.label(),
        move |id, data, seq| { let _ = out.emit("pty-output", json!({ "id": id, "data": data, "seq": seq })); },
        move |id| { let _ = app.emit("pty-exit", json!({ "id": id })); },
    )
}

/// A panel that was reloaded takes its live terminal back: {recent, seq}: the terminal's newest output to show again, and
/// the number of its last chunk (`pty-output` events up to it are in `recent` already).
#[tauri::command]
pub fn pty_attach(window: tauri::Window, id: u32) -> Result<serde_json::Value, String> { pty_attach_in(id, window.label()) }

fn pty_attach_in(id: u32, window: &str) -> Result<serde_json::Value, String> {
    let s = session(id)?;
    if s.exited.load(Ordering::SeqCst) { return Err("terminal is closed".into()) }
    *s.page.lock().unwrap() = (window.to_string(), PAGE.load(Ordering::SeqCst));
    let r = s.recent.lock().unwrap();
    Ok(json!({ "recent": r.0, "seq": r.1 }))
}

/// A window's page loaded (at start or after a reload): a shell that window's earlier page left that no panel of this one
/// takes back within `grace` is closed, so a terminal whose panel is never shown again does not run on until the app
/// quits. Other windows' shells are left alone.
fn page_loaded(window: &str, grace: Duration) {
    let now = PAGE.fetch_add(1, Ordering::SeqCst) + 1;
    let window = window.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(grace);
        let left: Vec<u32> = SESSIONS.lock().unwrap().iter()
            .filter(|(_, s)| { let p = s.page.lock().unwrap(); p.0 == window && p.1 < now })
            .map(|(id, _)| *id).collect();
        left.into_iter().for_each(pty_close);
    });
}

#[tauri::command]
pub fn pty_page_loaded(window: tauri::Window) { page_loaded(window.label(), Duration::from_secs(30)) }

#[tauri::command(async)]
pub fn pty_write(id: u32, data: String) -> Result<(), String> {
    session(id)?.input.try_send(data.into_bytes()).map_err(|e| match e {
        TrySendError::Full(_) => "the terminal is not taking input: the program in it may be stuck".into(),
        TrySendError::Disconnected(_) => "terminal is closed".into(),
    })
}

#[tauri::command]
pub fn pty_resize(id: u32, cols: u16, rows: u16) -> Result<(), String> {
    session(id)?.master.lock().unwrap().resize(size(cols, rows)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pty_close(id: u32) {
    if let Some(s) = SESSIONS.lock().unwrap().remove(&id) {
        kill(s);
    }
}

/// A window was closed: its terminals go with it (nothing could show or stop them any more).
pub fn window_closed(window: &str) {
    let mine: Vec<u32> = SESSIONS.lock().unwrap().iter().filter(|(_, s)| s.page.lock().unwrap().0 == window).map(|(id, _)| *id).collect();
    mine.into_iter().for_each(pty_close);
}

/// On app quit: hang up every terminal, then kill what is left.
pub fn close_all() {
    let all: Vec<_> = SESSIONS.lock().unwrap().drain().map(|(_, s)| s).collect();
    if all.is_empty() {
        return;
    }
    all.iter().for_each(|s| signal(s, HANGUP));
    std::thread::sleep(Duration::from_millis(150));
    all.iter().filter(|s| !s.exited.load(Ordering::SeqCst)).for_each(|s| signal(s, KILL));
}

#[cfg(all(test, unix))]   // the tests drive /bin/sh
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// page_loaded affects every terminal of a window: the tests that start shells take turns.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    #[test]
    fn a_terminal_opens_only_in_the_home_folder_or_a_known_one() {
        let base = std::env::temp_dir().join(format!("practorum-pty-cwd-{}", std::process::id()));
        let (state, chats, home) = (base.join("state"), base.join("chats"), base.join("home"));
        for d in [&state, &chats, &home.join("proj"), &home.join("other")] { std::fs::create_dir_all(d).unwrap() }
        let s = |p: &Path| p.to_string_lossy().into_owned();
        std::fs::write(state.join("projects.json"), serde_json::json!({"projects": [{"name": "p", "repo": s(&home.join("proj"))}]}).to_string()).unwrap();
        let open = |cwd: &Path| check_cwd(&state, &chats, &s(&home), &s(cwd));
        assert_eq!(open(&home), Ok(()), "a plain terminal");
        assert_eq!(open(&home.join("proj")), Ok(()), "a project");
        assert!(open(&home.join("other")).unwrap_err().starts_with(crate::permissions::UNKNOWN_FOLDER), "a folder the app does not know");
        assert!(open(Path::new("/")).is_err());
        let _ = std::fs::remove_dir_all(base);
    }

    fn wait_for(mut done: impl FnMut() -> bool) -> bool {
        for _ in 0..100 {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn utf8_split_across_reads_is_kept_whole() {
        let mut buf = "é".as_bytes()[..1].to_vec();
        assert_eq!(take_utf8(&mut buf), "");
        buf.extend_from_slice(&"é".as_bytes()[1..]);
        assert_eq!(take_utf8(&mut buf), "é");
        assert!(buf.is_empty());
    }

    #[test]
    fn a_reattached_terminal_gets_its_recent_output() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = String::new();
        keep_recent(&mut r, "héllo ", 8);
        keep_recent(&mut r, "world", 8);
        assert_eq!(r, "lo world", "only the newest bytes, cut at a character");
        keep_recent(&mut r, "ééééé", 8);
        assert_eq!(r, "éééé");
        let (tx, rx) = mpsc::channel::<(String, u64)>();
        let id = spawn(CommandBuilder::new("/bin/sh"), std::env::temp_dir().to_str().unwrap(), 80, 24, "main",
            move |_, d, n| { let _ = tx.send((d, n)); }, |_| {}).unwrap();
        // the prompt first: a line typed before it is echoed ahead of it, so the output would follow the prompt on its line
        let (mut out, mut last) = rx.recv_timeout(Duration::from_secs(5)).expect("the prompt");
        pty_write(id, "echo hello-again\n".into()).unwrap();
        while !out.lines().any(|l| l.trim() == "hello-again") {
            let (d, n) = rx.recv_timeout(Duration::from_secs(5)).expect("shell output");
            assert_eq!(n, last + 1, "each chunk carries the next number");
            out.push_str(&d); last = n;
        }
        let a = pty_attach_in(id, "main").unwrap();
        assert!(a["recent"].as_str().unwrap().lines().any(|l| l.trim() == "hello-again"), "the reloaded panel shows what was there");
        let seq = a["seq"].as_u64().unwrap();
        while last < seq { let (d, n) = rx.recv_timeout(Duration::from_secs(5)).unwrap(); out.push_str(&d); last = n; }
        assert_eq!(a["recent"].as_str().unwrap(), out, "seq: the newest chunk in it, so the panel skips events up to there");
        pty_close(id);
        assert!(pty_attach_in(id, "main").is_err() && pty_attach_in(999_999, "main").is_err(), "only a live terminal");
    }

    #[test]
    fn a_shell_runs_echoes_and_close_kills_it_and_its_foreground_job() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        assert!(spawn(CommandBuilder::new("/bin/sh"), "/no/such/dir", 80, 24, "main", |_, _, _| {}, |_| {}).is_err());
        let (tx, rx) = mpsc::channel::<String>();
        let (exit_tx, exit_rx) = mpsc::channel::<u32>();
        let dir = std::env::temp_dir();
        let id = spawn(CommandBuilder::new("/bin/sh"), dir.to_str().unwrap(), 80, 24, "main",
            move |_, d, _| { let _ = tx.send(d); }, move |id| { let _ = exit_tx.send(id); }).unwrap();
        let mut out = String::new();
        let mut read_until = |want: &dyn Fn(&str) -> bool| {
            while !want(&out) {
                out.push_str(&rx.recv_timeout(Duration::from_secs(5)).expect("shell output"));
            }
        };
        read_until(&|o| !o.is_empty());   // the prompt first (see a_reattached_terminal_gets_its_recent_output)
        pty_write(id, "echo hi\n".into()).unwrap();
        // the typed line is echoed back too; "hi" alone on a line is the command's output
        read_until(&|o| o.lines().any(|l| l.trim() == "hi"));
        pty_resize(id, 100, 30).unwrap();
        pty_write(id, "sh -c 'echo pid=$$; exec sleep 300'\n".into()).unwrap();
        read_until(&|o| o.contains("pid=") && o.split("pid=").last().unwrap().starts_with(|c: char| c.is_ascii_digit()));
        let job: i32 = out.split("pid=").last().unwrap().chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap();
        let shell = session(id).unwrap().pid.unwrap();
        assert!(alive(shell) && alive(job));
        #[cfg(target_os = "macos")]
        assert_eq!([shell, job].map(crate::grants::probe::answers_for), [shell; 2], "they do not go by the app's macOS permissions");
        pty_close(id);
        assert!(wait_for(|| !alive(shell) && !alive(job)), "shell and its job are gone");
        assert_eq!(exit_rx.recv_timeout(Duration::from_secs(3)), Ok(id));
        assert!(pty_write(id, "x".into()).is_err());
    }

    #[test]
    fn the_users_shell_is_a_login_shell_with_the_terminal_as_its_own() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = mpsc::channel::<String>();
        let mut cmd = CommandBuilder::new_default_prog();
        cmd.env("SHELL", "/bin/sh");
        cmd.env("HOME", "/var/empty");   // no profile of the user's
        let id = spawn(cmd, "/", 80, 24, "main", move |_, d, _| { let _ = tx.send(d); }, |_| {}).unwrap();
        pty_write(id, "echo \"[$0 $PWD $TERM]\" > /dev/tty\n".into()).unwrap();
        let mut out = String::new();
        while !out.contains("[-sh / xterm-256color]") { out.push_str(&rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{out}"))); }
        pty_close(id);
    }

    #[test]
    fn a_program_that_does_not_read_never_blocks_a_write() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "stty raw; sleep 30"]);   // a hung TUI: raw mode, never reads
        let id = spawn(cmd, std::env::temp_dir().to_str().unwrap(), 80, 24, "main", |_, _, _| {}, |_| {}).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let paste = "x".repeat(65536);
            let refused = (0..INPUT_QUEUE + 8).map(|_| pty_write(id, paste.clone())).any(|r| r.is_err());
            let _ = tx.send(refused);
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(true), "every write returns at once, and a full queue is refused");
        pty_close(id);
    }

    #[test]
    fn closing_a_window_closes_its_terminals_only() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir();
        let open = |w: &str| spawn(CommandBuilder::new("/bin/sh"), dir.to_str().unwrap(), 80, 24, w, |_, _, _| {}, |_| {}).unwrap();
        let (gone, stays) = (open("win-closed"), open("win-open"));
        let (gone_pid, stays_pid) = (session(gone).unwrap().pid.unwrap(), session(stays).unwrap().pid.unwrap());
        window_closed("win-closed");
        assert!(wait_for(|| !alive(gone_pid)), "the closed window's shell is gone");
        assert!(alive(stays_pid), "another window's shell runs on");
        pty_close(stays);
    }

    #[test]
    fn a_page_load_in_one_window_leaves_another_windows_shells_alone() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir();
        let open = |w: &str| spawn(CommandBuilder::new("/bin/sh"), dir.to_str().unwrap(), 80, 24, w, |_, _, _| {}, |_| {}).unwrap();
        let (other, mine) = (open("win-other"), open("win-mine"));
        let (other_pid, mine_pid) = (session(other).unwrap().pid.unwrap(), session(mine).unwrap().pid.unwrap());
        page_loaded("win-mine", Duration::from_millis(300));
        assert!(wait_for(|| !alive(mine_pid)), "the reloaded window's old shell is gone");
        assert!(alive(other_pid) && pty_attach_in(other, "win-other").is_ok(), "the other window's shell runs on");
        pty_close(other);
    }

    #[test]
    fn after_a_page_load_a_shell_no_panel_takes_back_is_closed() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir();
        let open = || spawn(CommandBuilder::new("/bin/sh"), dir.to_str().unwrap(), 80, 24, "main", |_, _, _| {}, |_| {}).unwrap();
        let (left, taken) = (open(), open());
        let (left_pid, taken_pid) = (session(left).unwrap().pid.unwrap(), session(taken).unwrap().pid.unwrap());
        page_loaded("main", Duration::from_millis(300));
        pty_attach_in(taken, "main").unwrap();
        let later = open();  // opened by the new page
        assert!(wait_for(|| !alive(left_pid)), "the shell no panel took back is gone");
        assert!(pty_attach_in(left, "main").is_err());
        assert!(alive(taken_pid) && pty_attach_in(taken, "main").is_ok() && pty_attach_in(later, "main").is_ok(), "taken back and new shells stay");
        pty_close(taken); pty_close(later);
    }
}
