//! macOS lets a program use the Accessibility and Screen Recording permission of the app that started it, also one given
//! after the start. Practorum may hold both (computer use), and what it starts can run things an agent wrote: git a repo's
//! hooks and filters, a shell a worktree's script, and those can leave a program waiting for the permission. So every
//! such program is started as one that answers for itself, whatever the app holds just then, and all it starts goes by
//! that. `practorum/procs.py` does the same for what the engine starts. Left as they are: Apple's own programs at their
//! fixed paths with the app's own arguments (`screencapture` needs the permission); the test below knows them by name.

use std::process::Command;

pub(crate) trait NoGrants {
    /// Start without the app's permissions. The last call before the start: an argument or variable set later is lost.
    fn no_grants(&mut self) -> &mut Self;
}

#[cfg(not(target_os = "macos"))]
impl NoGrants for Command {
    fn no_grants(&mut self) -> &mut Self { self }
}

#[cfg(target_os = "macos")]
impl NoGrants for Command {
    fn no_grants(&mut self) -> &mut Self { give_up(self, None) }
}

/// The PATH of what the app starts, once `split_path` ran.
#[cfg(unix)]
static CHILD_PATH: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// Where the programs the app starts are looked for: the login shell's PATH.
#[cfg(unix)]
pub(crate) fn child_path() -> Option<std::ffi::OsString> { CHILD_PATH.get().cloned().or_else(|| std::env::var_os("PATH")) }

/// The login shell's PATH (else the one the app was given) is for `no_grants` alone; the app's own becomes Apple's folders.
/// So a program that a dependency starts by name, with the app's permissions, is Apple's: the updater ends with a `touch`.
/// It is also in a variable: the app that an update restarts inherits it, for when the login shell does not answer then.
/// SAFETY: only at startup, before the app starts any other thread that reads the environment.
#[cfg(target_os = "macos")]
pub(crate) unsafe fn split_path(login: Option<std::ffi::OsString>) {
    const LAST: &str = "PRACTORUM_LOGIN_PATH";
    if let Some(p) = login.or_else(|| std::env::var_os(LAST)).or_else(|| std::env::var_os("PATH")) {
        unsafe { std::env::set_var(LAST, &p) }
        let _ = CHILD_PATH.set(p);
    }
    unsafe { std::env::set_var("PATH", "/usr/bin:/bin:/usr/sbin:/sbin") }
}

/// Names, for `no_grants`, the one descriptor past 0, 1 and 2 that a program gets (lib.rs pass_providers).
#[cfg(unix)]
pub(crate) const HANDED_ON: &str = "PRACTORUM_PROVIDERS_FD";

#[cfg(target_os = "macos")]
pub(crate) use mac::give_up;

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CStr, CString, OsStr, OsString};
    use std::io::Error;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::Command;

    /// What posix_spawn needs, made before the fork: nothing is allocated after it.
    struct Start {
        _text: Vec<CString>,   // what the pointers below point to
        argv: Vec<*mut libc::c_char>,
        env: Vec<*mut libc::c_char>,
        attr: libc::posix_spawnattr_t,
        files: libc::posix_spawn_file_actions_t,
    }

    unsafe extern "C" {
        // in <spawn.h>, not in the libc crate
        fn posix_spawn_file_actions_addinherit_np(files: *mut libc::posix_spawn_file_actions_t, fd: libc::c_int) -> libc::c_int;
    }

    // SAFETY: the pointers are to memory the struct owns, and nothing writes to it after it is made
    unsafe impl Send for Start {}
    unsafe impl Sync for Start {}

    impl Drop for Start {
        fn drop(&mut self) {
            // SAFETY: each made by its init, or null when that failed
            if !self.attr.is_null() { unsafe { libc::posix_spawnattr_destroy(&mut self.attr) }; }
            if !self.files.is_null() { unsafe { libc::posix_spawn_file_actions_destroy(&mut self.files) }; }
        }
    }

    /// The private call that makes a program answer for itself; looked up by name, so a macOS without it starts nothing
    /// here and the app still opens.
    const DISCLAIM: &CStr = c"responsibility_spawnattrs_setdisclaim";

    impl Start {
        /// Err: the system's error number.
        fn of(cmd: &Command, argv0: Option<&OsStr>, disclaim: &CStr) -> Result<Start, i32> {
            let mut env: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
            env.extend(super::child_path().map(|p| ("PATH".into(), p)));
            for (k, v) in cmd.get_envs() {
                match v { Some(v) => { env.insert(k.into(), v.into()); } None => { env.remove(k); } }
            }
            let text = |b: &[u8]| CString::new(b).map_err(|_| libc::EINVAL);
            let args = std::iter::once(cmd.get_program()).chain([argv0.unwrap_or(cmd.get_program())]).chain(cmd.get_args())
                .map(|a| text(a.as_bytes())).collect::<Result<Vec<_>, _>>()?;   // the program, then its argv
            let vars = env.iter().map(|(k, v)| text(&[k.as_bytes(), b"=", v.as_bytes()].concat())).collect::<Result<Vec<_>, _>>()?;
            let ptrs = |v: &[CString]| v.iter().map(|s| s.as_ptr().cast_mut()).chain([std::ptr::null_mut()]).collect::<Vec<_>>();
            let mut s = Start { argv: ptrs(&args), env: ptrs(&vars), attr: std::ptr::null_mut(), files: std::ptr::null_mut(), _text: args.into_iter().chain(vars).collect() };
            let ok = |rc: i32| if rc == 0 { Ok(()) } else { Err(rc) };
            // SAFETY: plain calls on an attribute this struct owns; the symbol has had this signature since macOS 10.14
            unsafe {
                let f = libc::dlsym(libc::RTLD_DEFAULT, disclaim.as_ptr());
                if f.is_null() { return Err(libc::ENOSYS) }
                let f: unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int = std::mem::transmute(f);
                ok(libc::posix_spawnattr_init(&mut s.attr))?;
                // every open file of the app stays here but those named below: one that another start is just making (macOS
                // marks a pipe to be closed only after it made it) would keep that start waiting for as long as this program runs
                ok(libc::posix_spawnattr_setflags(&mut s.attr, (libc::POSIX_SPAWN_SETEXEC | libc::POSIX_SPAWN_CLOEXEC_DEFAULT) as libc::c_short))?;
                ok(f(&mut s.attr, 1))?;
                ok(libc::posix_spawn_file_actions_init(&mut s.files))?;
                let handed = cmd.get_envs().find(|(k, _)| *k == super::HANDED_ON).and_then(|(_, v)| v?.to_str()?.parse().ok());
                for fd in [0, 1, 2].into_iter().chain(handed) { ok(posix_spawn_file_actions_addinherit_np(&mut s.files, fd))?; }
            }
            Ok(s)
        }

        /// Becomes the program, as execvp does, so it returns only when that failed.
        fn become_it(&self) -> Error {
            // SAFETY: in the forked child, the only thread; both lists end in null and live as long as `self`
            unsafe {
                *libc::_NSGetEnviron() = self.env.as_ptr().cast_mut();   // the program is looked for in its own PATH
                Error::from_raw_os_error(libc::posix_spawnp(std::ptr::null_mut(), self.argv[0], &self.files, &self.attr,
                                                            self.argv[1..].as_ptr(), self.env.as_ptr()))
            }
        }
    }

    /// `no_grants` for a program that is told another name than its own (`-zsh`, a login shell).
    /// The flag belongs to posix_spawn, which with SETEXEC replaces the calling process: called in the forked child, after
    /// all else that std prepares there, the program keeps its pid, group, folder and pipes, and a failure is an error of
    /// spawn(): nothing starts with the permissions.
    pub(crate) fn give_up<'a>(cmd: &'a mut Command, argv0: Option<&OsStr>) -> &'a mut Command {
        with(cmd, argv0, DISCLAIM)
    }

    pub(super) fn with<'a>(cmd: &'a mut Command, argv0: Option<&OsStr>, disclaim: &CStr) -> &'a mut Command {
        let start = Start::of(cmd, argv0, disclaim);
        // SAFETY: after the fork it only sets a pointer and calls posix_spawnp, as std's own start does with execvp
        unsafe {
            cmd.pre_exec(move || Err(match &start { Ok(s) => s.become_it(), Err(e) => Error::from_raw_os_error(*e) }))
        }
    }
}

/// For the tests of every place that starts something.
#[cfg(all(test, target_os = "macos"))]
pub(crate) mod probe {
    use std::path::Path;

    unsafe extern "C" { fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t; }

    /// The process that answers for `pid`.
    pub(crate) fn answers_for(pid: i32) -> i32 { unsafe { responsibility_get_pid_responsible_for_pid(pid) } }

    /// A shell line that writes to `file` who answers for the program that runs it.
    pub(crate) fn line(file: &Path) -> String {
        format!("python3 -c 'import ctypes,os; print(ctypes.CDLL(None).responsibility_get_pid_responsible_for_pid(os.getpid()))' > '{}'", file.display())
    }

    /// What `line` wrote is a process that is not the one this test (the app) goes by.
    #[track_caller]
    pub(crate) fn assert_apart(file: &Path) {
        let said = std::fs::read_to_string(file).unwrap_or_default();
        let pid: i32 = said.trim().parse().unwrap_or_else(|_| panic!("it did not run: {said:?}"));
        assert!(pid > 0 && pid != answers_for(std::process::id() as i32), "it goes by the app's permissions");
    }
}

#[cfg(test)]
mod tests {
    /// `text` with its strings, characters and comments blanked, byte for byte, so that its brackets count.
    fn mask(text: &str) -> String {
        let raw = ["###", "##", "#", ""].map(|h| format!(r#"\bb?r{h}".*?"{h}"#)).join("|");
        regex::Regex::new(&format!(r#"(?s)//[^\n]*|/\*.*?\*/|{raw}|"(?:\\.|[^"\\])*"|'(?:\\[^\n][^'\n]*|[^\\'\n])'"#)).unwrap()
            .replace_all(text, |c: &regex::Captures| c[0].bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }).collect::<String>()).into_owned()
    }

    /// Whether the chain of calls goes on after a block: `match x { … }.map(…)`.
    fn goes_on(rest: &str) -> bool { [".", "?", ")", ";", ",", "else"].iter().any(|w| rest.trim_start().starts_with(w)) }

    /// Where the statement or item that begins at `from` ends.
    fn end_of(m: &str, from: usize) -> usize {
        let mut depth = 0;
        for (i, b) in m.bytes().enumerate().skip(from) {
            match b {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth -= 1;
                    if depth < 0 { return i }
                    if depth == 0 && b == b'}' && !goes_on(&m[i + 1..]) { return i + 1 }
                }
                b';' if depth == 0 => return i + 1,
                _ => {}
            }
        }
        m.len()
    }

    /// Where the expression that ends at `at` begins, so that a start is matched with its own statement only.
    fn start_of(m: &str, at: usize) -> usize {
        let mut depth = 0;
        for (i, b) in m.bytes().enumerate().take(at).collect::<Vec<_>>().into_iter().rev() {
            match b {
                b'}' if depth == 0 && !goes_on(&m[i + 1..]) => return i + 1,
                b')' | b']' | b'}' => depth += 1,
                b'(' | b'[' | b'{' if depth == 0 => return i + 1,
                b'(' | b'[' | b'{' => depth -= 1,
                b';' | b',' if depth == 0 => return i + 1,
                _ => {}
            }
        }
        0
    }

    /// The code that a macOS build of the app does not have.
    const NOT_HERE: [&str; 6] = ["windows", "target_os = \"linux\"", "not(target_os = \"macos\")", "not(unix)", "any(windows, test)", "not(any(target_os = \"macos\", windows))"];

    /// Apple's own, at their fixed paths, that run nothing of a repo, an agent or the user and read no file an agent may
    /// have written; by their whole name, as a git, python3, env or shell is in these folders too.
    const APPLE: [&str; 8] = ["/usr/bin/open", "/usr/bin/afplay", "/usr/bin/ditto", "/usr/bin/security", "/usr/bin/sips", "/usr/bin/du",
        "/usr/sbin/screencapture", "/bin/launchctl"];

    /// (file, its code): starts whose program another line names, checked by hand, and a `.status()` that is no start.
    const KNOWN: [(&str, &str); 4] = [("worktrees.rs", "wsl::inside(du)"), ("desk/mac/mod.rs", "Command::new(program).args(args)"),
        ("background.rs", "Command::new(launchctl)"), ("desk/mod.rs", "|d| d")];

    /// The starts of a file: how many, and what is wrong with them.
    /// Dependencies are not covered: a new one, or a new version, is read by hand. Read for starts on macOS: all that Cargo.lock
    /// holds for it, 2026-12-20. Those that start something at run time: tauri (`/usr/bin/open`, the app itself), open
    /// (`/usr/bin/open`), tauri-plugin-updater (`touch`, by name: `split_path`; an installer script as administrator, with macOS's
    /// own PATH), portable-pty (a shell; not used for that on macOS), tokio (only what its user starts; nobody does).
    fn unmarked(file: &str, text: &str) -> (usize, Vec<String>) {
        let mut code = text.replace("\r\n", "\n");
        let mut m = mask(&code);
        let mut from = 0;
        while let Some(i) = m[from..].find("#[cfg(").map(|i| from + i) {
            let end = i + m[i..].find(")]").unwrap_or(0) + 2;
            let cond = &code[i + 6..end - 2];
            from = end;
            if cond == "test" || cond.starts_with("all(test") || NOT_HERE.contains(&cond) {
                let to = end_of(&m, end);
                let blank = |s: &str| s.bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }).collect::<String>();
                (code, m) = (format!("{}{}{}", &code[..i], blank(&code[i..to]), &code[to..]), format!("{}{}{}", &m[..i], blank(&m[i..to]), &m[to..]));
                from = to;
            }
        }
        let apple = |i: usize| code[i..].strip_prefix('"').and_then(|p| p.split('"').next()).is_some_and(|p| APPLE.contains(&p));
        let line = |i: usize| format!("{file}:{}: {}", code[..i].matches('\n').count() + 1, code[..i].rsplit('\n').next().unwrap_or("").trim());
        let mut bad = vec![];
        // other ways to start something, and an environment no_grants cannot see
        let other = regex::Regex::new(r"\bCommand::(?:spawn|output|status|exec)\b|\.exec\(|\.spawn_command\(|\.env_clear\(|libc::(?:posix_spawn|exec|fork|vfork|system|popen)|\bNSTask\b").unwrap();
        if file != "grants.rs" { bad.extend(other.find_iter(&m).map(|f| line(f.end()))) }
        if file == "desk/mac/mod.rs" {   // what the `run` of KNOWN is given
            bad.extend(m.match_indices(" run(").map(|(i, w)| i + w.len()).filter(|&i| !apple(i) && !code[i..].starts_with("program: &str")).map(line));
        }
        let starts = regex::Regex::new(r"\.(?:spawn|output|status)\(\)").unwrap();
        let mut seen = 0;
        for at in starts.find_iter(&m).map(|f| f.start()) {
            seen += 1;
            let from = start_of(&m, at);
            let chain = m[from..at].trim_end();
            if chain.ends_with(".no_grants()") || chain.ends_with("grants::give_up(&mut c, Some(&name))") { continue }
            let fixed = chain.find("Command::new(").is_some_and(|i| apple(from + i + "Command::new(".len()));
            if !fixed && !KNOWN.iter().any(|(f, w)| file == *f && chain.contains(w)) { bad.push(line(at)) }
        }
        (seen, bad)
    }

    /// Every place that starts a program gives the permissions up, or is named above: a new one fails here until it does.
    #[test]
    fn every_start_gives_the_permissions_up_or_is_a_fixed_system_program() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut dirs, mut bad, mut seen) = (vec![src.clone()], vec![], 0);
        while let Some(d) = dirs.pop() {
            for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
                if p.is_dir() { if !p.ends_with("tests") { dirs.push(p) } continue }
                if p.extension().is_none_or(|e| e != "rs") || p.ends_with("tests.rs") { continue }
                let name = p.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
                let text = std::fs::read_to_string(&p).unwrap();
                let m = mask(&text);
                for b in ["()", "[]", "{}"] { assert_eq!(m.matches(&b[..1]).count(), m.matches(&b[1..]).count(), "{name} was not read right: {b}") }
                let (n, b) = unmarked(&name, &text);
                seen += n;
                bad.extend(b);
            }
        }
        assert!(seen > 60, "the search found the starts: {seen}");
        assert!(bad.is_empty(), "these programs could use the app's Accessibility and Screen Recording permission (grants.rs):\n{}", bad.join("\n"));
    }

    #[test]
    fn the_search_tells_a_start_with_the_permissions_from_one_without() {
        for ok in [
            "let o = cmd.arg(\"}\").no_grants().output();", "Command::new(\"/usr/bin/open\").arg(x)\n    // why; not\n    .status();",
            "#[cfg(windows)]\nfn f() { Command::new(\"cmd\").output(); }", "#[cfg(test)]\nmod tests { fn f() { c.spawn(); } }", "#[cfg(target_os = \"linux\")]\nlet a = c.status();",
            "// c.spawn();\nlet s = \"c.spawn()\";", "let q = match x { A => 1 }.max(Command::new(\"/usr/bin/du\").status());",
        ] { assert_eq!(unmarked("x.rs", ok).1, [""; 0], "{ok}") }
        for no in [
            "c.spawn();", "Command::new(\"/usr/bin/open\").status();\nlet o = c.output();", "Command::new(\"/usr/bin/open\").status();   // x\nif a { b }\nc.output()",
            "a.no_grants(); c.spawn()", "Command::new(\"/usr/bin/git\").output()", "Command::new(\"cmd\").output()", "Command::new(\"open\").output()", "Command::new(launchctl).output()",
            "#[cfg(windows)]\nfn f() {}\nfn g() { c.spawn(); }", "#[cfg(unix)]\nfn f() { c.spawn(); }", "let c = '\"'; d.spawn(); let e = '\"';",
            "x.map(Command::output)", "Command::status(&mut c)", "c.exec()", "unsafe { libc::posix_spawnp(a) }", "pair.slave.spawn_command(cmd)", "c.env_clear()",
            "f(c.no_grants(), d.spawn())",
        ] { assert_eq!(unmarked("x.rs", no).1.len(), 1, "{no}") }
        assert_eq!(unmarked("desk/mac/mod.rs", "let a = run(\"/usr/bin/env\", b);").1.len(), 1);
    }

    #[cfg(target_os = "macos")]
    mod mac {
        use super::super::{NoGrants as _, mac::with, probe};
        use std::io::{ErrorKind, Write as _};
        use std::os::unix::ffi::OsStrExt as _;
        use std::os::unix::process::CommandExt as _;
        use std::process::{Command, Stdio};

        fn tmp(name: &str) -> std::path::PathBuf {
            let d = std::env::temp_dir().join(format!("practorum-grants-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            d.canonicalize().unwrap()
        }

        #[test]
        fn a_program_answers_for_itself_and_keeps_all_it_was_given() {
            let d = tmp("keeps");
            let odd = std::ffi::OsStr::from_bytes(b"caf\xc3\xa9 \xff");
            let mut c = Command::new("sh");
            c.args(["-c", "cat; printf '|%s|%s|%s|%s' \"$ODD\" \"${HOME-none}\" \"$PWD\" \"$1\"; echo err >&2; exit 127", "sh"]).arg(odd)
                .env("ODD", odd).env_remove("HOME").current_dir(&d).process_group(0)
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut child = c.no_grants().spawn().unwrap();
            let pid = child.id() as i32;
            assert_eq!(probe::answers_for(pid), pid, "it answers for itself");
            assert_ne!(probe::answers_for(std::process::id() as i32), pid);
            assert_eq!(unsafe { libc::getpgid(pid) }, pid, "the group it was started in");
            child.stdin.take().unwrap().write_all(b"in").unwrap();
            let out = child.wait_with_output().unwrap();
            assert_eq!(out.status.code(), Some(127));
            assert_eq!(out.stderr, b"err\n");
            assert_eq!(out.stdout, [b"in|", odd.as_bytes(), b"|none|", d.as_os_str().as_bytes(), b"|", odd.as_bytes()].concat());
        }

        #[test]
        fn it_gets_no_open_file_of_the_app_but_the_one_handed_on() {
            // descriptors as a framework, or another start just then, leaves them: not marked to be closed
            let (read, write) = std::io::pipe().unwrap();
            let stray = std::os::fd::AsRawFd::as_raw_fd(&write);
            assert_eq!(unsafe { libc::fcntl(stray, libc::F_SETFD, 0) }, 0);
            let seen = |c: &mut Command| {
                let out = c.args(["-c", "import os,sys\nfor n in range(256):\n try: os.fstat(n); print(n, end=' ')\n except OSError: pass"]).no_grants().output().unwrap();
                String::from_utf8(out.stdout).unwrap().trim().to_string()
            };
            assert_eq!(seen(&mut Command::new("/usr/bin/python3")), "0 1 2", "and not {stray}");
            let mut engine = Command::new("/usr/bin/python3");
            crate::pass_providers(&mut engine, Some("{}".into()));
            assert_eq!(seen(&mut engine), "0 1 2 3", "the engine gets its keys on 3");
            drop((read, write));
        }

        /// The app's own lookups by name (a dependency's too, such as the updater's `touch`) find Apple's programs only; what
        /// `no_grants` starts is looked for, and looks, in the login shell's PATH. In a process of its own: it changes PATH.
        #[test]
        fn a_planted_program_is_found_by_what_the_app_starts_but_not_by_the_app() {
            const OWN: &str = "PRACTORUM_TEST_OWN_PATH";
            const AGAIN: &str = "PRACTORUM_TEST_RESTARTED";
            if let Some(d) = std::env::var_os(OWN) {
                unsafe { super::super::split_path(std::env::var_os(AGAIN).is_none().then(|| d.clone())) };
                let ran = std::path::Path::new(&d).join("ran");
                assert!(Command::new("touch").arg(std::path::Path::new(&d).join("x")).status().unwrap().success());
                assert!(!ran.exists(), "the app ran a program planted in PATH");
                assert!(Command::new("touch").arg("x").no_grants().status().unwrap().success());
                assert_eq!(std::fs::read(&ran).unwrap(), [d.as_bytes(), b"\n"].concat(), "what the app starts has the login shell's PATH");
                assert_eq!(super::super::child_path(), Some(d));
                // as the restart after an update: it inherits the app's variables, and this time the login shell does not answer
                if std::env::var_os(AGAIN).is_none() {
                    std::fs::remove_file(ran).unwrap();
                    let out = Command::new(std::env::current_exe().unwrap()).env(AGAIN, "1").args(std::env::args_os().skip(1)).output().unwrap();
                    assert!(out.status.success(), "restarted: {}", String::from_utf8_lossy(&out.stderr));
                }
                return;
            }
            let d = tmp("path");
            std::fs::write(d.join("touch"), format!("#!/bin/sh\necho \"$PATH\" > '{}'\n", d.join("ran").display())).unwrap();
            std::fs::set_permissions(d.join("touch"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            let out = Command::new(std::env::current_exe().unwrap()).env(OWN, &d)
                .args(["grants::tests::mac::a_planted_program_is_found_by_what_the_app_starts_but_not_by_the_app", "--exact", "--nocapture"]).output().unwrap();
            let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            assert!(out.status.success() && text.contains("1 passed"), "{text}");
        }

        #[test]
        fn a_kill_of_the_group_reaches_what_it_started() {
            let mut c = Command::new("sh");
            c.args(["-c", "sleep 60 & echo $!; wait"]).process_group(0).stdout(Stdio::piped());
            let mut child = c.no_grants().spawn().unwrap();
            let mut line = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut line).unwrap();
            let inner: i32 = line.trim().parse().unwrap();
            assert_eq!(probe::answers_for(inner), child.id() as i32, "what it starts goes by it, not by the app");
            crate::kill_tree(child.id() as i32);
            assert_eq!(std::os::unix::process::ExitStatusExt::signal(&child.wait().unwrap()), Some(libc::SIGKILL));
            assert!((0..100).any(|_| unsafe { libc::kill(inner, 0) } != 0 || { std::thread::sleep(std::time::Duration::from_millis(20)); false }));
        }

        #[test]
        fn what_cannot_start_is_the_same_error_and_the_program_is_looked_for_in_its_own_path() {
            let d = tmp("errors");
            let kind = |c: &mut Command| c.no_grants().spawn().err().map(|e| e.kind());
            assert_eq!(kind(&mut Command::new("no-such-program-here")), Some(ErrorKind::NotFound));
            assert_eq!(kind(Command::new("true").current_dir("/no/such/folder")), Some(ErrorKind::NotFound));
            let own = d.join("only-here");
            std::fs::write(&own, "echo found $1\n").unwrap();   // no #! line: the shell runs it, as with execvp
            assert_eq!(kind(&mut Command::new(&own)), Some(ErrorKind::PermissionDenied));
            std::fs::set_permissions(&own, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            let out = Command::new("only-here").arg("x").env("PATH", &d).no_grants().output().unwrap();
            assert_eq!(out.stdout, b"found x\n");
        }

        #[test]
        fn nothing_starts_when_the_permissions_cannot_be_given_up() {
            let ran = tmp("refuse").join("ran");
            let e = with(Command::new("/usr/bin/touch").arg(&ran), None, c"no_such_symbol").status().unwrap_err();
            assert_eq!(e.raw_os_error(), Some(libc::ENOSYS));
            assert!(!ran.exists());
        }

        #[test]
        fn a_trusted_repos_hook_and_filter_do_not_go_by_the_app() {
            let d = tmp("git");
            let r = d.join("r");
            std::fs::create_dir_all(&r).unwrap();
            let g = |args: &[&str]| crate::git_in(&r, args, true).unwrap();
            g(&["init", "-q"]);
            let (filter, hook) = (d.join("filter"), d.join("hook"));
            let script = d.join("clean.sh");
            std::fs::write(&script, format!("{}; cat\n", probe::line(&filter))).unwrap();
            g(&["config", "filter.f.clean", &format!("sh '{}'", script.display())]);
            std::fs::write(r.join(".gitattributes"), "*.txt filter=f\n").unwrap();
            std::fs::write(r.join("a.txt"), "a\n").unwrap();
            std::fs::write(r.join(".git/hooks/pre-commit"), format!("#!/bin/sh\n{}\n", probe::line(&hook))).unwrap();
            std::fs::set_permissions(r.join(".git/hooks/pre-commit"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            g(&["add", "."]);
            g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-qm", "one"]);
            probe::assert_apart(&filter);
            probe::assert_apart(&hook);
            // the engine's own git in a trusted repo: the engine gave them up, so what it starts does not have them
            std::fs::remove_file(&filter).unwrap();
            std::fs::write(r.join("a.txt"), "b\n").unwrap();
            let mut engine = Command::new("python3");
            engine.env("PYTHONPATH", concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).arg("-Bc")
                .arg("import sys\nfrom practorum import gitutil\nwith gitutil.own_config(): gitutil._git(sys.argv[1], 'add', '.')").arg(&r);
            let out = crate::run_with_stdin(engine, "").unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            probe::assert_apart(&filter);
        }

        /// It could wait for the moment the user gives Practorum the permission, so what the app holds at the start does not count.
        #[test]
        fn what_a_hook_leaves_running_does_not_go_by_the_app() {
            let d = tmp("left");
            let (r, pid) = (d.join("r"), d.join("pid"));
            std::fs::create_dir_all(&r).unwrap();
            crate::git_in(&r, &["init", "-q"], true).unwrap();
            let hook = r.join(".git/hooks/pre-commit");
            std::fs::write(&hook, format!("#!/bin/sh\nsleep 60 >/dev/null 2>&1 </dev/null &\necho $! > '{}'\n", pid.display())).unwrap();
            std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            crate::git_in(&r, &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "--allow-empty", "-qm", "one"], true).unwrap();
            let left: i32 = std::fs::read_to_string(&pid).unwrap().trim().parse().unwrap();
            let (runs, answers) = (unsafe { libc::kill(left, 0) } == 0, probe::answers_for(left));
            unsafe { libc::kill(left, libc::SIGKILL) };
            assert!(runs, "the app does not end what a hook leaves running");
            assert_ne!(answers, probe::answers_for(std::process::id() as i32), "it goes by the app, so also by a permission given later");
        }

        #[test]
        fn the_shared_starts_and_the_login_shell_do_not_go_by_the_app() {
            let d = tmp("shared");
            let sh = |f: &str| { let mut c = Command::new("sh"); c.arg("-c").arg(probe::line(&d.join(f))); c };
            crate::run_with_stdin(sh("stdin"), "").unwrap();
            crate::codehost::output_within(sh("within"), None, std::time::Duration::from_secs(20)).unwrap().unwrap();
            crate::run_cancellable(sh("call"), "", "grants-test").unwrap();
            let profile = d.join("shell");
            std::fs::write(&profile, format!("#!/bin/sh\n{}\n", probe::line(&d.join("login")))).unwrap();
            std::fs::set_permissions(&profile, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            crate::shell_vars_in(profile.to_str().unwrap(), &["PATH"], &[], std::time::Duration::from_secs(20));
            for f in ["stdin", "within", "call", "login"] { probe::assert_apart(&d.join(f)) }
        }
    }
}
