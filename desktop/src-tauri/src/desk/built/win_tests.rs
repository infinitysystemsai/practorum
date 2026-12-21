// The Windows side of the start tool: what is offered, what may be started, the copy, the environment and administrator rights.
// Pure: they run on every system. What needs Windows itself is in win/built/tests.rs.

use std::ffi::OsString;
use std::fs;

use super::*;

const WT: &str = "/r/.practorum/run-1/wt";

/// Made-up files: a path is what it leads to. A folder ends in "/", a file in "*". None: a link of WSL, which leads nowhere here.
struct Disk(Vec<(&'static str, Option<&'static str>)>);

fn disk() -> Disk {
    let wt = |p: &'static str| (p, Some(p));
    Disk(vec![
        (WT, Some("/r/.practorum/run-1/wt/")), wt("/r/.practorum/run-1/wt/app/"), wt("/r/.practorum/run-1/wt/app/my.exe*"), wt("/r/.practorum/run-1/wt/my.exe*"),
        wt("/r/.practorum/run-1/wt/app/MY.EXE*"), wt("/r/.practorum/run-1/wt/app/sub/"), wt("/r/.practorum/run-1/wt/app/sub/my.exe*"),
        wt("/r/.practorum/run-1/wt/app/my*"), wt("/r/.practorum/run-1/wt/app/run.bat*"), wt("/r/.practorum/run-1/wt/app/run.cmd*"), wt("/r/.practorum/run-1/wt/app/run.ps1*"),
        wt("/r/.practorum/run-1/wt/app/run.vbs*"), wt("/r/.practorum/run-1/wt/app/run.js*"), wt("/r/.practorum/run-1/wt/app/run.lnk*"), wt("/r/.practorum/run-1/wt/app/setup.msi*"),
        wt("/r/.practorum/run-1/wt/app/run.com*"), wt("/r/.practorum/run-1/wt/app/run.exe.bat*"), wt("/r/.practorum/run-1/wt/app/dir.exe/"),
        wt("/r/.practorum/run-1/wt/app/python.exe*"), wt("/r/.practorum/run-1/wt/app/node.exe*"), wt("/r/.practorum/run-1/wt/app/cmd.exe*"),
        wt("/r/.practorum/run-1/wt/app/PowerShell.exe*"), wt("/r/.practorum/run-1/wt/app/Practorum.exe*"), wt("/r/.practorum/run-1/wt/app/regedit.exe*"),
        wt("/r/.practorum/run-1/wt/other/"), wt("/r/.practorum/run-1/wt/other/my.exe*"),
        // a link and a junction to elsewhere, one within the worktree, a link of WSL; the file under each
        ("/r/.practorum/run-1/wt/out", Some("/r/")), ("/r/.practorum/run-1/wt/out/my.exe", Some("/r/my.exe*")), ("/r/.practorum/run-1/wt/app/leads-out.exe", Some("/r/my.exe*")),
        ("/r/.practorum/run-1/wt/inside", Some("/r/.practorum/run-1/wt/app/")), ("/r/.practorum/run-1/wt/inside/my.exe", Some("/r/.practorum/run-1/wt/app/my.exe*")),
        ("/r/.practorum/run-1/wt/app/to-my.exe", Some("/r/.practorum/run-1/wt/app/my.exe*")),
        ("/r/.practorum/run-1/wt/wsl", None), ("/r/.practorum/run-1/wt/wsl/my.exe", Some("/r/.practorum/run-1/wt/wsl/my.exe*")),
        wt("/r/.practorum/run-1/wt-2/"), wt("/r/.practorum/run-1/wt-2/my.exe*"), wt("/r/my.exe*"), wt("/w/System32/notepad.exe*"),
    ])
}

impl Disk {
    fn is(&self, p: &Path, end: char) -> bool {
        self.0.iter().any(|(_, to)| to.and_then(|t| t.strip_suffix(end)).is_some_and(|t| Path::new(t) == p))
    }
}

impl Files for Disk {
    fn real(&self, p: &Path) -> Option<PathBuf> {
        let p = p.to_str().unwrap().replace('\\', "/");   // on Windows a join puts its own separator
        self.0.iter().find(|(at, _)| at.trim_end_matches(['/', '*']) == p.trim_end_matches('/'))?.1.map(|to| PathBuf::from(to.trim_end_matches(['/', '*']).replace('/', std::path::MAIN_SEPARATOR_STR)))
    }
    fn is_dir(&self, p: &Path) -> bool { self.is(p, '/') }
    fn can_run(&self, p: &Path) -> bool { self.is(p, '*') }
    fn main_of(&self, _: &Path) -> Option<String> { None }
    fn id_of(&self, _: &Path) -> Option<String> { None }
    fn which(&self, name: &str) -> Option<PathBuf> { (name == "notepad.exe").then(|| "/w/System32/notepad.exe".into()) }
    fn library(&self) -> Option<PathBuf> { None }
    fn bundle(&self, _: &Path, _: &Path) -> Result<Option<PathBuf>, String> { Err("an extension".into()) }   // the Mac's rule: no bundles on Windows
}

fn ask(program: &str, folder: &str) -> Result<Plan, String> {
    let a = Ask { program: program.into(), folder: folder.into(), args: vec!["--x".into(), "C:\\a b".into()] };
    plan(System::Windows, &a, Path::new(WT), &disk())
}

#[track_caller]
fn refused(program: &str, folder: &str, why: &str) {
    let e = ask(program, folder).expect_err(program);
    assert!(e.contains(why), "{program} in {folder:?}: {e}");
}

// ---------- offered ----------

#[test]
fn on_windows_only_a_runs_tester_gets_the_tool_and_only_with_the_projects_switch() {
    assert_eq!(offered(System::Windows, "run", true), Ok(()));
    assert!(offered(System::Windows, "run", false).unwrap_err().contains("Built Windows programs may run outside the sandbox"));
    assert_eq!(offered(System::Windows, "qa", true).unwrap_err(), "A QA pass does not start Windows programs: they would run outside the sandbox.");
    for kind in ["chat", "task", ""] {
        assert!(offered(System::Windows, kind, true).is_err(), "{kind}");
        assert!(offered(System::Mac, kind, true).is_err(), "{kind}");
    }
    for kind in ["run", "qa"] {
        assert_eq!(offered(System::Mac, kind, false), Ok(()), "the Mac has no switch of its own: {kind}");
        for sys in [System::X11, System::Wayland] {
            assert!(offered(sys, kind, true).unwrap_err().contains("Linux"));
        }
    }
}

// ---------- what may be started ----------

#[test]
fn a_program_file_of_the_worktree_is_started_from_its_folder() {
    let at = |p: &str| Path::new(WT).join(p);
    for (program, folder, real, there) in [("my.exe", "app", "app/my.exe", "app"), ("sub/my.exe", "app", "app/sub/my.exe", "app"), ("MY.EXE", "app", "app/MY.EXE", "app"),
                                           ("my.exe", "", "my.exe", ""), ("app/my.exe", "", "app/my.exe", ""), ("./my.exe", "./app/", "app/my.exe", "app"),
                                           ("/r/.practorum/run-1/wt/app/my.exe", "app", "app/my.exe", "app")] {
        let p = ask(program, folder).unwrap_or_else(|e| panic!("{program}: {e}"));
        assert_eq!((p.program, p.folder, p.script), (at(real), at(there), None), "{program}");
        assert_eq!(p.args, ["--x", "C:\\a b"]);
    }
}

#[test]
fn a_program_outside_the_worktree_or_reached_through_any_link_is_refused() {
    let outside = "is not in the worktree of this run";
    for p in ["/r/my.exe", "/r/.practorum/run-1/wt-2/my.exe", "notepad.exe", "/w/System32/notepad.exe"] {
        refused(p, "", if p == "notepad.exe" { "is not there" } else { outside });
    }
    refused("my.exe", "/r/.practorum/run-1/wt-2", outside);
    for p in ["../my.exe", "app/../my.exe", "../wt/my.exe"] {
        refused(p, "", "must not go up");
    }
    refused("my.exe", "app/..", "must not go up");
    let link = "through a link";
    for (p, f) in [("out/my.exe", ""), ("my.exe", "out"), ("leads-out.exe", "app"), ("inside/my.exe", ""), ("my.exe", "inside"), ("to-my.exe", "app"),
                   ("wsl/my.exe", "")] {
        refused(p, f, link);
    }
    refused("my.exe", "wsl", "is not there");   // a link of WSL that Windows can not follow
}

#[test]
fn only_a_program_file_and_never_a_script_an_interpreter_or_a_program_of_the_never_list() {
    for p in ["run.bat", "run.cmd", "run.ps1", "run.vbs", "run.js", "run.lnk", "setup.msi", "run.com", "run.exe.bat", "my"] {
        refused(p, "app", "only a program file (.exe)");
    }
    refused("dir.exe", "app", "is not a file that can be run");
    refused("none.exe", "app", "is not there");
    for p in ["python.exe", "node.exe"] {
        refused(p, "app", "runs other programs");
    }
    for p in ["cmd.exe", "PowerShell.exe", "Practorum.exe", "regedit.exe"] {
        refused(p, "app", "may never use");
    }
}

#[test]
fn the_program_is_in_the_folder_that_is_copied() {
    refused("/r/.practorum/run-1/wt/my.exe", "app", "in the folder app");
    refused("app", "", "only a program file (.exe)");
    refused("my.exe", "app/my.exe", "is not a folder");
    refused("my.exe", "none", "is not there");
}

// ---------- the copy ----------

struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Tmp {
        let d = std::env::temp_dir().join(format!("practorum-copy-{}-{:?}", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("from/sub/deeper")).unwrap();
        fs::write(d.join("from/my.exe"), b"MZ program").unwrap();
        fs::write(d.join("from/sub/data.txt"), b"0123456789").unwrap();
        fs::write(d.join("from/sub/deeper/more.dll"), b"MZ").unwrap();
        Tmp(d)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ROOMY: Most = Most { bytes: 1 << 20, files: 100 };

#[test]
fn a_folder_is_copied_whole() {
    let t = Tmp::new();
    copy_folder(&t.0.join("from"), &t.0.join("to"), ROOMY).unwrap();
    assert_eq!(fs::read(t.0.join("to/my.exe")).unwrap(), b"MZ program");
    assert_eq!(fs::read(t.0.join("to/sub/data.txt")).unwrap(), b"0123456789");
    assert_eq!(fs::read(t.0.join("to/sub/deeper/more.dll")).unwrap(), b"MZ");
    assert!(copy_folder(&t.0.join("from"), &t.0.join("to"), ROOMY).unwrap_err().contains("could not be made"), "never into one that is there");
    assert!(t.0.join("to/my.exe").exists(), "and that one stays");
}

#[test]
fn a_folder_over_the_limits_is_refused_and_leaves_nothing() {
    let t = Tmp::new();
    // 22 bytes in three files and two folders
    for (most, why) in [(Most { bytes: 21, files: 100 }, "is over"), (Most { bytes: 1 << 20, files: 4 }, "more than 4 files")] {
        let e = copy_folder(&t.0.join("from"), &t.0.join("to"), most).unwrap_err();
        assert!(e.contains(why), "{e}");
        assert!(!t.0.join("to").exists());
    }
    copy_folder(&t.0.join("from"), &t.0.join("to"), Most { bytes: 22, files: 5 }).unwrap();
    assert_eq!(Most::WINDOWS.bytes, 2 << 30);
    assert_eq!(Most::WINDOWS.files, 50_000);
}

#[cfg(unix)]
#[test]
fn a_link_anywhere_in_the_folder_is_refused_and_leaves_nothing() {
    for (link, to) in [("from/sub/out", "/etc"), ("from/sub/deeper/back.exe", "../../my.exe"), ("from/self", ".")] {
        let t = Tmp::new();
        std::os::unix::fs::symlink(to, t.0.join(link)).unwrap();
        let e = copy_folder(&t.0.join("from"), &t.0.join("to"), ROOMY).unwrap_err();
        assert!(e.contains("is a link") && e.contains(Path::new(link).file_name().unwrap().to_str().unwrap()), "{e}");
        assert!(!t.0.join("to").exists(), "{link}");
    }
    let t = Tmp::new();
    std::os::unix::fs::symlink(t.0.join("from"), t.0.join("link")).unwrap();
    assert!(copy_folder(&t.0.join("link"), &t.0.join("to"), ROOMY).unwrap_err().contains("is a link"), "the folder itself too");
}

// ---------- the environment ----------

#[test]
fn the_program_gets_the_users_plain_environment_and_the_ports_and_nothing_else() {
    let all = [("Path", "C:\\Windows"), ("SYSTEMROOT", "C:\\Windows"), ("TEMP", "C:\\t"), ("USERPROFILE", "C:\\Users\\u"), ("LOCALAPPDATA", "C:\\l"),
               ("ProgramFiles(x86)", "C:\\p"), ("https_proxy", "http://p:1"), ("GH_TOKEN", "x"), ("GITHUB_TOKEN", "x"), ("OPENAI_API_KEY", "x"),
               ("AWS_SECRET_ACCESS_KEY", "x"), ("PRACTORUM_STATE", "x"), ("PRACTORUM_PROVIDERS_FILE", "x"), ("WSLENV", "x"), ("SSH_AUTH_SOCK", "x"),
               ("PRACTORUM_PORT_WEB", "1"), ("NPM_CONFIG_USERCONFIG", "x"), ("PYTHONPATH", "x")];
    let env = windows_env(all.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))), &[("PRACTORUM_PORT_WEB".into(), 4100)]);
    let names: Vec<_> = env.iter().map(|(k, _)| k.to_str().unwrap()).collect();
    assert_eq!(names, ["Path", "SYSTEMROOT", "TEMP", "USERPROFILE", "LOCALAPPDATA", "ProgramFiles(x86)", "https_proxy", "PRACTORUM_PORT_WEB"]);
    assert_eq!(env.last().unwrap().1, "4100", "the port the app knows, not the one in its own environment");
    // a proxy that carries a user, and so maybe a password, is not passed on
    let proxies = [("HTTP_PROXY", "http://user:secret@p:1"), ("https_proxy", "u@p:1"), ("ALL_PROXY", "http://p:1/a@b"), ("NO_PROXY", "localhost")];
    let env = windows_env(proxies.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))), &[]);
    assert_eq!(env.iter().map(|(k, _)| k.to_str().unwrap()).collect::<Vec<_>>(), ["ALL_PROXY", "NO_PROXY"]);
}

#[test]
fn a_command_line_gives_each_argument_back_as_it_was() {
    let line = |args: &[&str]| windows_line(Path::new("C:\\c\\my app.exe"), &args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    assert_eq!(line(&[]).unwrap(), r#""C:\c\my app.exe""#);
    assert_eq!(line(&["--x", "C:\\a b", "", "a\"b", "a\\\"b", "end\\", "end\\ x", "C:\\d\\"]).unwrap(),
        r#""C:\c\my app.exe" --x "C:\a b" "" "a\"b" "a\\\"b" end\ "end\ x" C:\d\"#);
    assert!(line(&["a\0b"]).is_err());
    assert!(windows_line(Path::new("C:\\a\"b.exe"), &[]).is_err());
    assert!(line(&[&"x".repeat(33_000)]).is_err());
}

// ---------- administrator ----------

#[test]
fn a_program_that_asks_for_administrator_rights_is_found_by_its_manifest() {
    let manifest = |level: &str| format!(r#"MZ....<assembly><trustInfo><security><requestedPrivileges><requestedExecutionLevel level="{level}" uiAccess="false"/>"#);
    for (level, wants) in [("requireAdministrator", true), ("highestAvailable", true), ("asInvoker", false)] {
        assert_eq!(wants_admin(manifest(level).as_bytes()).unwrap(), wants, "{level}");
        assert_eq!(wants_admin(manifest(&level.to_uppercase()).as_bytes()).unwrap(), wants, "in any case: {level}");
    }
    // across the pieces it is read in
    for at in [CHUNK - 5, CHUNK - 1, CHUNK, 2 * CHUNK - 10] {
        let mut b = vec![b'.'; at];
        b.extend_from_slice(b"requireAdministrator");
        b.extend_from_slice(&vec![b'.'; 100]);
        assert!(wants_admin(&b[..]).unwrap(), "{at}");
    }
    assert!(!wants_admin(&b"MZ no manifest"[..]).unwrap());
}

#[test]
fn a_program_that_windows_will_not_start_without_administrator_rights_is_told_so() {
    assert!(not_started(&std::io::Error::from_raw_os_error(740)).contains("asks for administrator rights"));
    assert!(not_started(&std::io::Error::from_raw_os_error(2)).starts_with("Windows did not start the program"));
}
