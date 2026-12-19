// Windows: the engine and the agent CLIs run inside WSL2 (the default distribution), so builds use the same bubblewrap
// sandbox as on Linux; the app itself runs natively. The engine starts as `wsl.exe python3 -m practorum.wsl <module>`:
// wsl.exe starts it in the app's working folder as a WSL path, WSLENV hands it the variables below (the /p ones as
// WSL paths), and practorum/wsl.py turns the Windows paths in its arguments into WSL paths before the module runs.
// The pure parts (reading the probe) are built everywhere so their tests run on every system.
#![cfg_attr(not(windows), allow(dead_code))]

use serde_json::{json, Value};
#[cfg(windows)]
use std::os::windows::process::CommandExt as _;
#[cfg(windows)]
use std::path::Path;
#[cfg(windows)]
use std::process::Command;

/// CREATE_NO_WINDOW: a console program the app starts opens no console window.
pub(crate) const NO_WINDOW: u32 = 0x0800_0000;

/// The variables an engine gets inside WSL (unset ones are skipped); /p: a path, translated.
const WSLENV: &str = "PYTHONPATH/p:PRACTORUM_STATE/p:PRACTORUM_HOME/p:PRACTORUM_WSL_PID/p:PRACTORUM_PROVIDERS";

/// Where the engine writes its pid inside WSL, beside the app's pid file of its wsl.exe (`run.pid` -> `run.pid.wsl`).
pub(crate) fn linux_pid_file(pid_file: &std::path::Path) -> std::path::PathBuf {
    let mut p = pid_file.as_os_str().to_owned();
    p.push(".wsl");
    p.into()
}

/// The WSL path of a Windows path, as `wslpath -a` gives it and practorum/wsl.py `to_wsl` makes it (the engine names
/// per-repo files after it): `C:\x\y` -> `/mnt/c/x/y`, `\\wsl.localhost\Ubuntu\home\me` -> `/home/me`, with or
/// without the `\\?\` prefix canonicalize adds. Anything else is returned as it is.
/// shortcut: assumes the default mount root (/mnt), as wsl.py does.
pub(crate) fn to_wsl(p: &str) -> String {
    let p = p.strip_prefix(r"\\?\UNC\").map(|r| format!(r"\\{r}")).unwrap_or_else(|| p.strip_prefix(r"\\?\").unwrap_or(p).to_string());
    let b = p.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        return format!("/mnt/{}/{}", (b[0] as char).to_ascii_lowercase(), p[3..].replace('\\', "/"));
    }
    let low = p.to_ascii_lowercase();
    for share in [r"\\wsl$\", r"\\wsl.localhost\"] {
        if low.starts_with(share) {
            let rest = &p[share.len()..];
            return rest.find('\\').map_or("/".into(), |i| rest[i..].replace('\\', "/"));
        }
    }
    p
}

/// `python3 -B -m <module>` of the engine in `home`, inside WSL.
#[cfg(windows)]
pub(crate) fn engine(home: &Path, module: &str) -> Command {
    let mut cmd = wsl();
    let env = std::env::var("WSLENV").ok().filter(|v| !v.is_empty()).map_or(WSLENV.to_string(), |v| format!("{WSLENV}:{v}"));
    cmd.current_dir(home).env("PYTHONPATH", home).env("PRACTORUM_STATE", crate::state_dir()).env("WSLENV", env)
        .args(["--exec", "python3", "-B", "-m", "practorum.wsl", module]);
    cmd
}

/// `wsl.exe` in the default distribution, with no console window and its own messages in UTF-8.
#[cfg(windows)]
fn wsl() -> Command {
    let mut cmd = Command::new("wsl.exe");
    cmd.creation_flags(NO_WINDOW).env("WSL_UTF8", "1");
    cmd
}

/// One `wsl.exe` start that tells what the engine needs inside WSL: the kernel (WSL 2 or 1), the distribution, python3's
/// version, which tools the login shell's PATH has, and whether bwrap can make its namespace. It ends with `exit 0`, so a
/// failure is wsl.exe's own (not installed, no distribution).
const PROBE: &str = r#"echo "kernel=$(uname -r)"; echo "distro=$WSL_DISTRO_NAME"
p=$(timeout 4 "${SHELL:-/bin/sh}" -ilc 'printf "__FP__%s__FP__" "$PATH"' </dev/null 2>/dev/null | sed -n 's/.*__FP__\(.*\)__FP__.*/\1/p')
[ -n "$p" ] && PATH=$p
echo "python=$(python3 --version 2>&1)"
for t in claude codex git gh bwrap; do command -v "$t" >/dev/null 2>&1 && echo "has=$t"; done
bwrap --ro-bind / / -- true >/dev/null 2>&1 && echo "bwrap=ok"
exit 0"#;

const SLOW: &str = "Keep projects in the Linux file system (such as \\\\wsl.localhost\\Ubuntu\\home\\you\\code): \
                    projects on the Windows drive (C:\\, /mnt/c inside WSL) work but are slow.";
const GUIDE: &str = "https://learn.microsoft.com/windows/wsl/install";

/// check_runtime on Windows: what the probe printed (None: wsl.exe did not start; else whether it succeeded and its
/// output) -> the same fields as elsewhere, plus a title and a guide for the start screen.
pub(crate) fn runtime(out: Option<(bool, String)>) -> Value {
    let block = |title: &str, message: String| json!({ "python": null, "ok": false, "title": title, "url": GUIDE,
        "message": format!("{message} {SLOW}"), "claude": false, "codex": false, "git": false, "gh": false, "sandbox": null, "note": SLOW });
    const NO_WSL: &str = "Practorum runs its engine and the agents inside WSL 2, which is not installed. In PowerShell as \
                          administrator run `wsl --install`, restart Windows, create the Linux user it asks for, then click Retry.";
    let Some((ran, text)) = out else { return block("Practorum needs WSL 2", NO_WSL.into()) };
    let low = text.to_lowercase();
    if !ran {
        if low.contains("no installed distributions") || low.contains("distro_not_found") {
            return block("Practorum needs a Linux distribution in WSL 2", "WSL 2 has no Linux distribution yet. Run \
                `wsl --install -d Ubuntu` in PowerShell, create the Linux user it asks for, then click Retry.".into());
        }
        let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no answer");
        return block("Practorum needs WSL 2", format!("WSL did not start ({first}). {NO_WSL}"));
    }
    let field = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(&format!("{k}="))).unwrap_or("").to_string();
    let has = |t: &str| text.lines().any(|l| l.trim() == format!("has={t}"));
    let kernel = field("kernel");
    let distro = Some(field("distro")).filter(|d| !d.is_empty()).unwrap_or_else(|| "<name>".into());
    // WSL 1 kernels say "4.4.0-19041-Microsoft"; WSL 2 ones "…-microsoft-standard-WSL2"
    if kernel.contains("Microsoft") && !kernel.to_lowercase().contains("microsoft-standard") {
        return block("Practorum needs WSL 2", format!("{distro} runs on WSL 1, and builds need WSL 2. Run \
            `wsl --set-version {distro} 2` in PowerShell, then click Retry."));
    }
    let (python, ok, _) = crate::python_status(Some(&field("python")));
    if !ok {
        const FIX: &str = "Run `wsl sudo apt install -y python3` in PowerShell (Ubuntu 24.04 or newer), then click Retry.";
        let message = match &python {
            Some(v) => format!("Practorum needs Python 3.11 or newer; {distro} has Python {v}. {FIX}"),
            None => format!("python3 is not installed in {distro}. {FIX}"),
        };
        return json!({ "python": python, "ok": false, "title": "Practorum needs Python 3.11 or newer in WSL", "url": GUIDE,
            "message": format!("{message} {SLOW}"), "claude": has("claude"), "codex": has("codex"), "git": has("git"), "gh": has("gh"),
            "sandbox": null, "note": SLOW });
    }
    if !has("bwrap") {
        return block("Practorum needs bubblewrap in WSL", format!("bubblewrap (bwrap) is not installed in {distro}, and it keeps \
            each agent to its worktree. Run `wsl sudo apt install -y bubblewrap` in PowerShell (Ubuntu, Debian), then click Retry."));
    }
    let sandbox = if text.lines().any(|l| l.trim() == "bwrap=ok") { String::new() } else {
        format!("bwrap could not make its namespace in {distro}, so agents are not kept to their worktree. Run `wsl --update` in \
                 PowerShell, then reopen Practorum.")
    };
    json!({ "python": python, "ok": true, "message": "", "claude": has("claude"), "codex": has("codex"), "git": has("git"),
            "gh": has("gh"), "sandbox": sandbox, "note": SLOW })
}

/// Run the probe (a few seconds at most: the login shell gets 4).
#[cfg(windows)]
pub(crate) fn probe() -> Option<(bool, String)> {
    let out = wsl().args(["--exec", "sh", "-c", PROBE]).stdin(std::process::Stdio::null()).output().ok()?;
    // an older wsl.exe ignores WSL_UTF8 and writes its own messages in UTF-16
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace('\0', "");
    Some((out.status.success(), format!("{}{}", text(&out.stdout), text(&out.stderr))))
}

/// Keep WSL running while the app runs: WSL stops its distribution a little after its last program ends, and with it
/// the engine's automations (systemd user timers there). A `cat` waits on a pipe only the app holds, so it ends, and
/// WSL may stop, when the app exits however it exits.
#[cfg(windows)]
pub(crate) fn keep_up() {
    static UP: std::sync::OnceLock<std::process::Child> = std::sync::OnceLock::new();
    use std::process::Stdio;
    if let Ok(c) = wsl().args(["--exec", "cat"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        let _ = UP.set(c);
    }
}

/// Process `pid` is alive and runs `exe` (a file name, any case): a pid file can be stale and its number reused.
#[cfg(windows)]
pub(crate) fn alive(pid: i32, exe: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::*;
    if pid <= 0 { return false }
    // SAFETY: a handle opened here is closed here; the name buffer's size is passed with it
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
        if h.is_null() { return false }
        let mut code = 0u32;
        let mut name = [0u16; 1024];
        let mut len = name.len() as u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32
            && QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        ok && String::from_utf16_lossy(&name[..len as usize]).rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case(exe))
    }
}

/// Stop an engine: SIGTERM to its process group inside WSL (`linux`: the pid practorum/wsl.py wrote, which leads it),
/// up to `grace_ms` for it to clean up, then SIGKILL to the group and the wsl.exe that started it (`pid`).
#[cfg(windows)]
pub(crate) fn stop(pid: i32, linux: Option<i32>, grace_ms: u64, alive: impl Fn() -> bool) {
    let signal = |sig: &str| if let Some(l) = linux.filter(|&l| l > 1) {
        let _ = wsl().args(["--exec", "kill", sig, "--", &format!("-{l}")]).stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()).status();
    };
    signal("-TERM");
    let until = std::time::Instant::now() + std::time::Duration::from_millis(grace_ms);
    while std::time::Instant::now() < until && alive() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if alive() {
        signal("-KILL");
        crate::kill_tree(pid);
    }
}

/// Free and total bytes of the disk that holds `path`.
#[cfg(windows)]
pub(crate) fn disk(path: &str) -> Result<(u64, u64), String> {
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let (mut free, mut total, mut all_free) = (0u64, 0u64, 0u64);
    // SAFETY: `wide` is NUL-terminated; the out values are plain integers
    if unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut all_free) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((free, total))
}

/// (year, day key) of `secs` in local time: two times on one local day get the same pair.
#[cfg(windows)]
pub(crate) fn local_day(secs: f64) -> (i32, i32) {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    // FILETIME counts 100 ns steps from 1601; unix time from 1970
    let ticks = ((secs.max(0.0) * 1e7) as u64).saturating_add(116_444_736_000_000_000);
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    // SAFETY: plain structs, a null zone means the current one
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return (0, 0);
        }
    }
    (local.wYear as i32, local.wMonth as i32 * 32 + local.wDay as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "kernel=5.15.167.4-microsoft-standard-WSL2\ndistro=Ubuntu\npython=Python 3.12.3\nhas=claude\nhas=git\nhas=bwrap\nbwrap=ok\n";

    #[test]
    fn each_missing_piece_names_the_one_command_that_fixes_it() {
        let msg = |v: Value| (v["ok"].as_bool().unwrap(), v["message"].as_str().unwrap().to_string());
        let (ok, m) = msg(runtime(None));
        assert!(!ok && m.contains("`wsl --install`") && m.contains("/mnt/c"), "{m}");
        let (ok, m) = msg(runtime(Some((false, "Windows Subsystem for Linux has no installed distributions.\r\n".into()))));
        assert!(!ok && m.contains("`wsl --install -d Ubuntu`"), "{m}");
        let (ok, m) = msg(runtime(Some((true, "kernel=4.4.0-19041-Microsoft\ndistro=Debian\n".into()))));
        assert!(!ok && m.contains("`wsl --set-version Debian 2`"), "{m}");
        let (ok, m) = msg(runtime(Some((true, GOOD.replace("Python 3.12.3", "sh: 1: python3: not found")))));
        assert!(!ok && m.contains("`wsl sudo apt install -y python3`"), "{m}");
        let (ok, m) = msg(runtime(Some((true, GOOD.replace("Python 3.12.3", "Python 3.10.12")))));
        assert!(!ok && m.contains("3.10.12"), "{m}");
        let (ok, m) = msg(runtime(Some((true, GOOD.replace("has=bwrap\nbwrap=ok\n", "")))));
        assert!(!ok && m.contains("`wsl sudo apt install -y bubblewrap`"), "{m}");
    }

    #[test]
    fn a_ready_distribution_reports_its_tools_and_the_sandbox() {
        let v = runtime(Some((true, GOOD.into())));
        assert_eq!((v["ok"].as_bool(), v["python"].as_str(), v["sandbox"].as_str()), (Some(true), Some("3.12.3"), Some("")));
        assert_eq!((v["claude"].as_bool(), v["codex"].as_bool(), v["git"].as_bool()), (Some(true), Some(false), Some(true)));
        assert!(v["note"].as_str().unwrap().contains("slow"));
        let v = runtime(Some((true, GOOD.replace("bwrap=ok\n", ""))));
        assert!(v["ok"].as_bool().unwrap() && v["sandbox"].as_str().unwrap().contains("`wsl --update`"));
    }

    #[test]
    fn windows_paths_become_the_paths_the_engine_sees() {
        for (win, linux) in [(r"C:\Users\me\code\app", "/mnt/c/Users/me/code/app"), (r"\\?\D:\work\x y", "/mnt/d/work/x y"),
                             ("C:/a/b", "/mnt/c/a/b"), (r"\\wsl.localhost\Ubuntu\home\me\app", "/home/me/app"),
                             (r"\\?\UNC\wsl$\Ubuntu-24.04\home\me", "/home/me"), (r"\\wsl$\Ubuntu", "/"),
                             ("/home/me", "/home/me"), (r"\\server\share\x", r"\\server\share\x"), ("C:", "C:")] {
            assert_eq!(to_wsl(win), linux, "{win}");
        }
    }

    #[test]
    fn the_linux_pid_file_sits_beside_the_app_one() {
        assert_eq!(linux_pid_file(std::path::Path::new("/s/run-1/run.pid")), std::path::PathBuf::from("/s/run-1/run.pid.wsl"));
    }
}
