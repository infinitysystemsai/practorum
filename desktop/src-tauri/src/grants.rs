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
    }

    // SAFETY: the pointers are to memory the struct owns, and nothing writes to it after it is made
    unsafe impl Send for Start {}
    unsafe impl Sync for Start {}

    impl Drop for Start {
        fn drop(&mut self) {
            // SAFETY: made by posix_spawnattr_init, or null when that failed
            if !self.attr.is_null() { unsafe { libc::posix_spawnattr_destroy(&mut self.attr) }; }
        }
    }

    /// The private call that makes a program answer for itself; looked up by name, so a macOS without it starts nothing
    /// here and the app still opens.
    const DISCLAIM: &CStr = c"responsibility_spawnattrs_setdisclaim";

    impl Start {
        /// Err: the system's error number.
        fn of(cmd: &Command, argv0: Option<&OsStr>, disclaim: &CStr) -> Result<Start, i32> {
            let mut env: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
            for (k, v) in cmd.get_envs() {
                match v { Some(v) => { env.insert(k.into(), v.into()); } None => { env.remove(k); } }
            }
            let text = |b: &[u8]| CString::new(b).map_err(|_| libc::EINVAL);
            let args = std::iter::once(cmd.get_program()).chain([argv0.unwrap_or(cmd.get_program())]).chain(cmd.get_args())
                .map(|a| text(a.as_bytes())).collect::<Result<Vec<_>, _>>()?;   // the program, then its argv
            let vars = env.iter().map(|(k, v)| text(&[k.as_bytes(), b"=", v.as_bytes()].concat())).collect::<Result<Vec<_>, _>>()?;
            let ptrs = |v: &[CString]| v.iter().map(|s| s.as_ptr().cast_mut()).chain([std::ptr::null_mut()]).collect::<Vec<_>>();
            let mut s = Start { argv: ptrs(&args), env: ptrs(&vars), attr: std::ptr::null_mut(), _text: args.into_iter().chain(vars).collect() };
            let ok = |rc: i32| if rc == 0 { Ok(()) } else { Err(rc) };
            // SAFETY: plain calls on an attribute this struct owns; the symbol has had this signature since macOS 10.14
            unsafe {
                let f = libc::dlsym(libc::RTLD_DEFAULT, disclaim.as_ptr());
                if f.is_null() { return Err(libc::ENOSYS) }
                let f: unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int = std::mem::transmute(f);
                ok(libc::posix_spawnattr_init(&mut s.attr))?;
                ok(libc::posix_spawnattr_setflags(&mut s.attr, libc::POSIX_SPAWN_SETEXEC as libc::c_short))?;
                ok(f(&mut s.attr, 1))?;
            }
            Ok(s)
        }

        /// Becomes the program, as execvp does, so it returns only when that failed.
        fn become_it(&self) -> Error {
            // SAFETY: in the forked child, the only thread; both lists end in null and live as long as `self`
            unsafe {
                *libc::_NSGetEnviron() = self.env.as_ptr().cast_mut();   // the program is looked for in its own PATH
                Error::from_raw_os_error(libc::posix_spawnp(std::ptr::null_mut(), self.argv[0], std::ptr::null(), &self.attr,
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
    /// Every place that starts a program says what it does about the permissions: a new one fails here until it does.
    #[test]
    fn every_start_gives_the_permissions_up_or_is_a_fixed_system_program() {
        let mut files = vec![];
        let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() { dirs.push(p) } else if p.extension().is_some_and(|e| e == "rs") && !p.components().any(|c| c.as_os_str() == "tests") && !p.ends_with("tests.rs") { files.push(p) }
            }
        }
        // Apple's own, at their fixed paths, that run nothing of a repo, an agent or the user; by their whole name, as a
        // git, python3, env or shell is in these folders too
        const APPLE: [&str; 12] = ["/usr/bin/open", "/usr/bin/osascript", "/usr/bin/afplay", "/usr/bin/ditto", "/usr/bin/textutil",
            "/usr/bin/security", "/usr/bin/caffeinate", "/usr/bin/sips", "/usr/bin/du", "/usr/sbin/screencapture",
            "/usr/sbin/system_profiler", "/bin/launchctl"];
        // programs of the other systems, where nothing is given up, and the two a test passes a stand-in for
        const OTHER: [&str; 10] = ["\"cmd\"", "\"taskkill\"", "\"tar\"", "\"wsl.exe\"", "\"systemd-inhibit\"", "\"secret-tool\"", "\"fc-list\"", "&bwrap", "launchctl", "systemctl"];
        let apple = |p: &str| p.strip_prefix('"').and_then(|p| p.split('"').next()).is_some_and(|p| APPLE.contains(&p));
        // functions given only such programs, and a `.status()` that is no start
        const KNOWN: [&str; 4] = ["wsl::inside(du)", "fn run(program: &str, args: &[&str], limit: Duration, ended: &AtomicBool)", "wsl().args([\"--exec\", ", "DESK.as_ref()"];
        let tests = regex::Regex::new(r"(?ms)^#\[cfg\((?:all\()?test\b[^\n]*\n(?:pub(?:\([a-z]+\))? )?(?:mod|fn) [^\n]*\{\n.*?^\}$").unwrap();
        let (mut bad, mut seen) = (vec![], 0);
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap().replace("\r\n", "\n");
            let code = tests.replace_all(&text, "\n");
            assert!(!code.contains(".env_clear("), "{}: no_grants cannot see that the environment was cleared", f.display());
            for (i, w) in code.match_indices(" run(") {   // what KNOWN's `run` is given
                let p = &code[i + w.len()..];
                if p.starts_with("\"/") && !apple(p) { bad.push(format!("{}: {}", f.display(), p.lines().next().unwrap_or(""))) }
            }
            for at in [".spawn()", ".output()", ".status()"].iter().flat_map(|w| code.match_indices(w)).map(|(i, _)| i) {
                seen += 1;
                let before = code[..at].trim_end();
                if before.ends_with(".no_grants()") || before.ends_with("give_up(&mut c, Some(&name))") { continue }
                let mut from = before.len().saturating_sub(500);
                while !code.is_char_boundary(from) { from += 1 }
                let near = &before[from..];
                let statement = [";\n", "{\n", "}\n"].iter().filter_map(|e| near.rfind(e)).max().map_or(near, |i| &near[i + 2..]);
                let program = statement.rsplit_once("Command::new(").map_or("", |(_, p)| p);
                if !apple(program) && !OTHER.iter().any(|p| program.starts_with(p)) && !KNOWN.iter().any(|k| near.contains(k)) {
                    bad.push(format!("{}: {}", f.display(), near.lines().last().unwrap_or("").trim()));
                }
            }
        }
        assert!(seen > 60, "the search found the starts: {seen}");
        assert!(bad.is_empty(), "these programs could use the app's Accessibility and Screen Recording permission (grants.rs):\n{}", bad.join("\n"));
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
