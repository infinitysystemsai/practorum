// Windows: the engine and the agent CLIs run inside WSL2 (the default distribution), so builds use the same bubblewrap
// sandbox as on Linux; the app itself runs natively. The engine starts as `wsl.exe python3 -m practorum.wsl <module>`:
// wsl.exe starts it in the app's working folder as a WSL path, WSLENV hands it the variables below (the /p ones as
// WSL paths), and practorum/wsl.py turns the Windows paths in its arguments into WSL paths before the module runs.
// git, gh, glab and the agent CLIs the app runs itself are the ones inside WSL too (`inside`), so the app and the engine
// see one git, one set of sign-ins and one folder layout. The app keeps Windows paths (`\\?\C:\x`, as canonicalize gives
// them); `to_wsl` and `from_wsl` turn them at the edge.
// The pure parts (reading the probe, paths, arguments) are built everywhere so their tests run on every system.
#![cfg_attr(not(windows), allow(dead_code))]

use serde_json::{json, Value};
#[cfg(windows)]
use std::os::windows::process::CommandExt as _;
#[cfg(windows)]
use std::path::Path;
use std::process::Command;
#[cfg(windows)]
use std::sync::Mutex;
use std::time::Duration;

/// CREATE_NO_WINDOW: a console program the app starts opens no console window.
pub(crate) const NO_WINDOW: u32 = 0x0800_0000;

/// The variables an engine gets inside WSL (unset ones are skipped); /p: a path, translated.
const WSLENV: &str = "PYTHONPATH/p:PRACTORUM_STATE/p:PRACTORUM_HOME/p:PRACTORUM_WSL_PID:PRACTORUM_PROVIDERS_FILE:PRACTORUM_RUN_SECRETS_FILE:PRACTORUM_INTAKE_FILE:PRACTORUM_MANAGED_FILE:PRACTORUM_MANAGED_SET:PRACTORUM_CLOUD_ADDRESS:PRACTORUM_FROM";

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

/// The distribution a Windows path is in (`\\wsl.localhost\Ubuntu\home` -> `Ubuntu`); None: on a drive of Windows.
#[cfg(any(windows, test))]
fn distro_of(p: &str) -> Option<&str> {
    let p = p.strip_prefix(r"\\?\UNC\").or_else(|| p.strip_prefix(r"\\"))?;
    let (share, rest) = p.split_once('\\')?;
    ["wsl.localhost", "wsl$"].iter().any(|s| share.eq_ignore_ascii_case(s)).then(|| rest.split('\\').next().unwrap_or(""))
}

/// Err for a folder in another distribution than the default one, where the engine runs: it would look for the same path there.
pub(crate) fn in_default_distro(_p: &str) -> Result<(), String> {
    #[cfg(windows)]
    if let (Some(of), Some(d)) = (distro_of(_p), distro()) && !of.eq_ignore_ascii_case(&d.name) {
        return Err(format!("this folder is in {of}, and Practorum works in your default Linux distribution, {}. Move the folder there, or run \
            `wsl --set-default {of}` in PowerShell and open Practorum again.", d.name));
    }
    Ok(())
}

/// An argument or a variable's value for a program inside WSL: a Windows path, also one after `--name=`, as its WSL path.
fn value_to_wsl(v: &str) -> String {
    match v.split_once('=') {
        Some((k, p)) if k.starts_with("--") && k[2..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
            format!("{k}={}", to_wsl(p)),
        _ => to_wsl(v),
    }
}

/// `cmd` for inside WSL: the arguments of `env` (the variables it removes, `path` as PATH, the program and its arguments)
/// and the variables it sets. Those go in the environment, never in the arguments: the process list shows arguments, and
/// a connector's variables hold its keys. An empty one is an argument: Windows has no empty variables.
fn env_args(cmd: &Command, path: Option<&str>) -> (Vec<String>, Vec<(String, String)>) {
    let text = |s: &std::ffi::OsStr| s.to_string_lossy().into_owned();
    let mut v = Vec::new();
    for (k, _) in cmd.get_envs().filter(|(_, v)| v.is_none()) {
        v.extend(["-u".to_string(), text(k)]);
    }
    v.extend(path.map(|p| format!("PATH={p}")));
    let (empty, set): (Vec<_>, Vec<_>) = cmd.get_envs().filter_map(|(k, v)| Some((text(k), value_to_wsl(&text(v?))))).partition(|(_, v)| v.is_empty());
    v.extend(empty.iter().map(|(k, _)| format!("{k}=")));
    v.push(value_to_wsl(&text(cmd.get_program())));
    v.extend(cmd.get_args().map(|a| value_to_wsl(&text(a))));
    (v, set)
}

/// WSLENV, the names wsl.exe hands on: `names`, then the user's own.
#[cfg(windows)]
fn wslenv(names: &str) -> String {
    std::env::var("WSLENV").ok().filter(|v| !v.is_empty()).map_or(names.to_string(), |v| format!("{names}:{v}"))
}

/// `cmd` (git, gh, an agent CLI) as the user has it. On Windows that is the program inside WSL: its folder, variables,
/// arguments and paths go with it, so set them before this, and stdin, stdout and stderr after it. A program that is
/// not there ends with exit code 127.
#[cfg(not(windows))]
pub(crate) fn inside(cmd: Command) -> Command {
    cmd
}

#[cfg(windows)]
pub(crate) fn inside(cmd: Command) -> Command {
    let dir = cmd.get_current_dir().map_or("/".into(), |d| to_wsl(&d.to_string_lossy()));
    let (args, set) = env_args(&cmd, distro().map(|d| d.path).as_deref());
    let mut c = wsl();
    c.args(["--cd", &dir, "--exec", "env"]).args(args);
    if !set.is_empty() {
        c.env("WSLENV", wslenv(&set.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(":"))).envs(set);
    }
    c
}

/// A program of Windows itself, with no console window.
pub(crate) fn quiet(cmd: Command) -> Command {
    #[cfg(windows)]
    let cmd = { let mut cmd = cmd; cmd.creation_flags(NO_WINDOW); cmd };
    cmd
}

/// The Windows form of a path inside the distribution `name`, reached over `share`; a relative one stays as it is.
fn windows_path(p: &str, name: &str, share: &str) -> String {
    let b = p.as_bytes();
    if p.starts_with("/mnt/") && b.len() > 5 && b[5].is_ascii_alphabetic() && matches!(b.get(6), None | Some(b'/')) {
        return format!(r"{}:\{}", (b[5] as char).to_ascii_uppercase(), p.get(7..).unwrap_or("").replace('/', r"\"));
    }
    if !p.starts_with('/') { return p.to_string() }
    format!(r"\\{share}\{name}{}", p.replace('/', r"\"))
}

/// The path a program inside WSL printed or wrote, as the app keeps a folder: canonical when it exists.
#[cfg(not(windows))]
pub(crate) fn from_wsl(p: &str) -> String {
    p.to_string()
}

#[cfg(windows)]
pub(crate) fn from_wsl(p: &str) -> String {
    let Some(d) = distro().filter(|_| p.starts_with('/')) else { return p.to_string() };
    // older Windows 10 knows only the second share name
    ["wsl.localhost", "wsl$"].iter().find_map(|s| std::fs::canonicalize(windows_path(p, &d.name, s)).ok())
        .map_or_else(|| windows_path(p, &d.name, "wsl.localhost"), |p| p.to_string_lossy().into_owned())
}

/// git's output with the absolute paths in it as the app keeps them.
pub(crate) fn git_output(args: &[&str], out: String) -> String {
    if !cfg!(windows) { return out }
    const PATHS: [&str; 6] = ["--show-toplevel", "--absolute-git-dir", "--git-dir", "--git-common-dir", "--git-path", "--path-format=absolute"];
    let each = |f: &dyn Fn(&str) -> String| out.split('\n').map(f).collect::<Vec<_>>().join("\n");
    if args.contains(&"rev-parse") && args.iter().any(|a| PATHS.contains(a)) { return each(&from_wsl) }
    if args.starts_with(&["worktree", "list"]) {
        return each(&|l| l.strip_prefix("worktree ").map_or(l.to_string(), |p| format!("worktree {}", from_wsl(p))));
    }
    out
}

/// The user's home folder, where the agent CLIs keep their settings.
pub(crate) fn home() -> std::path::PathBuf {
    #[cfg(windows)]
    if let Some(d) = distro() { return from_wsl(&d.home).into() }
    std::env::var("HOME").unwrap_or_default().into()
}

/// The default distribution: its name, the user's home in it and their login shell's PATH.
#[cfg(windows)]
#[derive(Clone)]
struct Distro { name: String, home: String, path: String }

/// Kept once WSL has answered; a new `probe` (the start screen's Retry) reads it again.
#[cfg(windows)]
static DISTRO: Mutex<Option<Distro>> = Mutex::new(None);

#[cfg(windows)]
fn distro() -> Option<Distro> {
    let mut d = DISTRO.lock().unwrap_or_else(|e| e.into_inner());
    if d.is_none() {
        let (_, text) = ask(&format!("{LOGIN}printf '%s\\n' \"$WSL_DISTRO_NAME\" \"$HOME\" \"$PATH\"")).filter(|a| a.0)?;
        let mut l = text.lines().map(String::from);
        *d = Some(Distro { name: l.next()?, home: l.next()?, path: l.next()? });
    }
    d.clone()
}

/// What `sh -c <script>` printed inside WSL (None: no distribution), and whether it succeeded.
#[cfg(windows)]
fn ask(script: &str) -> Option<(bool, String)> {
    let mut cmd = wsl();
    cmd.args(["--exec", "sh", "-c", script]);
    let Some(out) = crate::codehost::output_within(cmd, None, ANSWER_LIMIT).ok()? else { return Some((false, SILENT.into())) };
    // an older wsl.exe ignores WSL_UTF8 and writes its own messages in UTF-16
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace('\0', "");
    Some((out.status.success(), format!("{}{}", text(&out.stdout), text(&out.stderr))))
}

/// WSL may have to start its machine first.
const ANSWER_LIMIT: Duration = Duration::from_secs(60);
const SILENT: &str = "no answer from WSL";

/// PATH as the user's login shell sets it, for the agent CLIs a profile adds. In a session of its own and ended with
/// SIGKILL: an interactive shell with no terminal waits for one for ever, and SIGTERM does not end it.
const LOGIN: &str = r#"p=$(setsid -w timeout -s KILL 4 "${SHELL:-/bin/sh}" -ilc 'printf "__FP__%s__FP__" "$PATH"' </dev/null 2>/dev/null | sed -n 's/.*__FP__\(.*\)__FP__.*/\1/p')
[ -n "$p" ] && PATH=$p
"#;

/// `python3 -B -m <module>` of the engine in `home`, inside WSL.
#[cfg(windows)]
pub(crate) fn engine(home: &Path, module: &str) -> Command {
    let mut cmd = wsl();
    cmd.current_dir(home).env("PYTHONPATH", home).env("PRACTORUM_STATE", crate::state_dir()).env("WSLENV", wslenv(WSLENV))
        .args(["--exec", "python3", "-B", "-m", "practorum.wsl", module]);
    if let Some(v) = crate::managed::for_wsl() {
        cmd.env("PRACTORUM_MANAGED_SET", "1");   // so that an engine that does not get them stops, and does not run without limits
        hand(&mut cmd, "PRACTORUM_MANAGED_FILE", &v);
    }
    cmd
}

/// Secrets for an engine: in a new file in the app's state that only this user reads, named by `var`. practorum/wsl.py
/// deletes it as it reads it, before it starts any program. Never in the environment itself: the kernel shows a process's
/// start environment to every program of the same user. One whose engine never started goes after 3 days (write_temp).
#[cfg(windows)]
pub(crate) fn hand(cmd: &mut Command, var: &str, secrets: &Value) {
    match crate::connectors::write_temp(&crate::state_dir().join("mcp"), secrets) {
        Ok(p) => { cmd.env(var, to_wsl(&p.to_string_lossy())); }
        Err(e) => eprintln!("secrets not passed on: {e}"),
    }
}

/// Whether this Windows user has a distribution, as WSL keeps them in the registry. Never ask wsl.exe that: Windows 11
/// without WSL has one that opens a window ("Press any key to install") and waits there for a minute.
#[cfg(windows)]
fn registered() -> bool {
    use windows::core::{w, PWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
    let mut key = HKEY::default();
    // SAFETY: the key opened here is closed here; the name buffer's size is passed with it
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Lxss"), None, KEY_READ, &mut key) != ERROR_SUCCESS { return false }
        let found = (0..).map_while(|i| {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            (RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) == ERROR_SUCCESS).then_some(name[0])
        }).any(|first| first == u16::from(b'{'));   // one key per distribution, named by its GUID
        let _ = RegCloseKey(key);
        found
    }
}

/// `wsl.exe` in the default distribution. With no distribution it is a program that is not there, so nothing starts.
#[cfg(windows)]
fn wsl() -> Command {
    wsl_exe(if registered() { "wsl.exe" } else { "no-wsl-distribution" })
}

/// With no console window and its own messages in UTF-8.
#[cfg(windows)]
fn wsl_exe(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.creation_flags(NO_WINDOW).env("WSL_UTF8", "1");
    cmd
}

/// One `wsl.exe` start that tells what the engine needs inside WSL: the kernel (WSL 2 or 1), the distribution, python3's
/// version, which tools the login shell's PATH has, and whether bwrap can make its namespace. It ends with `exit 0`, so a
/// failure is wsl.exe's own (not installed, no distribution).
fn probe_script() -> String {
    // a tool found on the Windows drive (an npm shim in Windows' own PATH) is Windows' one, which does not run here
    format!(r#"echo "kernel=$(uname -r)"; echo "distro=$WSL_DISTRO_NAME"
{LOGIN}echo "python=$(python3 --version 2>&1)"
for t in claude codex grok git gh bwrap; do case $(command -v "$t") in ''|/mnt/*) ;; *) echo "has=$t";; esac; done
bwrap --ro-bind / / -- true >/dev/null 2>&1 && echo "bwrap=ok"
exit 0"#)
}

const SLOW: &str = "Keep projects in the Linux file system (such as \\\\wsl.localhost\\Ubuntu\\home\\you\\code): \
                    projects on the Windows drive (C:\\, /mnt/c inside WSL) work but are slow.";
const GUIDE: &str = "https://learn.microsoft.com/windows/wsl/install";

/// check_runtime on Windows: what the probe printed (None: no distribution, or no wsl.exe; else whether it succeeded and its
/// output) -> the same fields as elsewhere, plus a title and a guide for the start screen, and `setup`: what `wsl_setup`
/// can do about it ("wsl": WSL 2 with a distribution, "tools": python3 and bubblewrap), or null.
pub(crate) fn runtime(out: Option<(bool, String)>) -> Value {
    let block = |title: &str, message: String, setup: Option<&str>| json!({ "setup": setup, "python": null, "ok": false, "title": title, "url": GUIDE,
        "message": format!("{message} {SLOW}"), "claude": false, "codex": false, "grok": false, "git": false, "gh": false, "sandbox": null, "note": SLOW });
    const NO_WSL: &str = "Practorum runs its engine and the agents inside WSL 2, which is not ready here. In PowerShell as \
                          administrator run `wsl --install`, restart Windows, create the Linux user it asks for, then click Retry.";
    let Some((ran, text)) = out else { return block("Practorum needs WSL 2", NO_WSL.into(), Some("wsl")) };
    let low = text.to_lowercase();
    if !ran {
        if low.contains("no installed distributions") || low.contains("distro_not_found") {
            return block("Practorum needs a Linux distribution in WSL 2", "WSL 2 has no Linux distribution yet. Run \
                `wsl --install -d Ubuntu` in PowerShell, create the Linux user it asks for, then click Retry.".into(), Some("wsl"));
        }
        if text == SILENT {
            return block("WSL 2 does not answer", format!("WSL gave no answer within {} seconds. Run `wsl --shutdown` in \
                PowerShell, then click Retry.", ANSWER_LIMIT.as_secs()), None);
        }
        // a distribution is there (`wsl`), and the button would put ours in its place
        let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no answer");
        return block("Practorum needs WSL 2", format!("WSL did not start ({first}). {NO_WSL}"), None);
    }
    let field = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(&format!("{k}="))).unwrap_or("").to_string();
    let has = |t: &str| text.lines().any(|l| l.trim() == format!("has={t}"));
    let kernel = field("kernel");
    let distro = Some(field("distro")).filter(|d| !d.is_empty()).unwrap_or_else(|| "<name>".into());
    // WSL 1 kernels say "4.4.0-19041-Microsoft"; WSL 2 ones "…-microsoft-standard-WSL2"
    if kernel.contains("Microsoft") && !kernel.to_lowercase().contains("microsoft-standard") {
        return block("Practorum needs WSL 2", format!("{distro} runs on WSL 1, and builds need WSL 2. Run \
            `wsl --set-version {distro} 2` in PowerShell, then click Retry."), None);
    }
    if others(&distro) {
        return block("Practorum needs a Linux distribution in WSL 2", format!("Your default distribution, {distro}, belongs to another \
            program, so the agents cannot work in it. Run `wsl --install -d Ubuntu`, then `wsl --set-default Ubuntu` in PowerShell, then \
            click Retry."), Some("wsl"));
    }
    let (python, ok, _) = crate::python_status(Some(&field("python")));
    if !ok {
        const FIX: &str = "Run `wsl sudo apt install -y python3` in PowerShell (Ubuntu 24.04 or newer), then click Retry.";
        let message = match &python {
            Some(v) => format!("Practorum needs Python 3.11 or newer; {distro} has Python {v}. {FIX}"),
            None => format!("python3 is not installed in {distro}. {FIX}"),
        };
        // an old python3 is the distribution's own: a newer one means a newer distribution, which is the user's to choose
        return json!({ "setup": python.is_none().then_some("tools"), "python": python, "ok": false, "title": "Practorum needs Python 3.11 or newer in WSL", "url": GUIDE,
            "message": format!("{message} {SLOW}"), "claude": has("claude"), "codex": has("codex"), "grok": has("grok"), "git": has("git"), "gh": has("gh"),
            "sandbox": null, "note": SLOW });
    }
    if !has("bwrap") {
        return block("Practorum needs bubblewrap in WSL", format!("bubblewrap (bwrap) is not installed in {distro}, and it keeps \
            each agent to its worktree. Run `wsl sudo apt install -y bubblewrap openssl` in PowerShell (Ubuntu, Debian), then click Retry."), Some("tools"));
    }
    let sandbox = if text.lines().any(|l| l.trim() == "bwrap=ok") { String::new() } else {
        format!("bwrap could not make its namespace in {distro}, so agents are not kept to their worktree. Run `wsl --update` in \
                 PowerShell, then reopen Practorum.")
    };
    json!({ "python": python, "ok": true, "message": "", "claude": has("claude"), "codex": has("codex"), "grok": has("grok"), "git": has("git"),
            "gh": has("gh"), "sandbox": sandbox, "note": SLOW })
}

/// A distribution another program made for itself (Docker Desktop, Rancher Desktop, Podman).
fn others(distro: &str) -> bool {
    ["docker-desktop", "rancher-desktop", "podman-"].iter().any(|n| distro.starts_with(n))
}

/// The distribution `wsl_setup` adds: it has Python 3.12 and bubblewrap.
const OURS: &str = "Ubuntu-24.04";

/// The Linux user for the Windows user `name`: what `useradd` takes, else `dev`.
fn linux_user(name: &str) -> String {
    let n: String = name.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(32).collect();
    if n.starts_with(|c: char| c.is_ascii_alphabetic()) { n } else { "dev".into() }
}

/// As root in a new distribution, `$1`: the user's name. They have no password: `wsl -u root` is how Windows' user
/// becomes root there. A name the system has already becomes `dev`; a user from an earlier try is kept.
const ADD_USER: &str = r#"set -e
n=$(awk -F: '$3>=1000 && $3<65000 {print $1; exit}' /etc/passwd)
if [ -z "$n" ]; then
  n=$1
  if getent passwd "$n" >/dev/null || getent group "$n" >/dev/null; then n=dev; fi
  useradd -m -s /bin/bash "$n"
fi
printf '\n[user]\ndefault=%s\n' "$n" >> /etc/wsl.conf"#;

/// As root: what the engine needs (docs/desktop-app.md). An old or broken extra source must not stop it, and gh is not in
/// every distribution.
const ADD_TOOLS: &str = r#"command -v apt-get >/dev/null || { echo "this distribution has no apt-get: install python3 and bubblewrap with its own tool"; exit 1; }
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq python3 bubblewrap git openssl lsof curl ca-certificates || exit 1
apt-get install -y -qq gh || true"#;

/// The end of what a program said, for the start screen.
#[cfg(any(windows, test))]
fn said(text: &str) -> String {
    let t = text.replace('\0', "");
    let lines: Vec<&str> = t.split(['\n', '\r']).map(str::trim).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join(" ")
}

/// The user id in what `id -u` printed. WSL can print warnings of its own beside it; with no id in it, Err with what it said.
#[cfg(any(windows, test))]
fn user_id(text: &str) -> Result<u32, String> {
    text.lines().find_map(|l| l.trim().parse().ok()).ok_or_else(|| said(text))
}

/// `cmd` to its end: Err with what it said when it failed or took longer than half an hour (a download is in it).
#[cfg(windows)]
fn done(cmd: Command) -> Result<String, String> {
    let out = crate::codehost::output_within(cmd, None, Duration::from_secs(1800)).map_err(|e| e.to_string())?
        .ok_or("no end after 30 minutes: check the network, then try again")?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.success() { Ok(text) } else { Err(said(&text)) }
}

/// The start screen's "Set up WSL 2 for me": the next missing piece, then what comes after it. `restart`: Windows must
/// restart first, and then the same button goes on.
#[tauri::command(async)]
pub fn wsl_setup() -> Result<Value, String> {
    #[cfg(windows)]
    {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.try_lock().map_err(|_| "the setup is already running")?;
        return set_up().map(|restart| json!({ "restart": restart }));
    }
    #[cfg(not(windows))]
    Err("only on Windows".into())
}

#[cfg(windows)]
fn set_up() -> Result<bool, String> {
    let missing = || runtime(probe())["setup"].as_str().map(String::from);
    let run = |args: &[&str]| { let mut c = wsl_exe("wsl.exe"); c.args(args); done(c) };
    // a file that is there from before the app adds its distribution until that has its user: the agents must not work as root
    // in it, also when a try stops in the middle. Someone's own distribution of this name keeps the user it has
    let begun = crate::state_dir().join("wsl-setup");
    let add_user = || {
        run(&["-d", OURS, "-u", "root", "--exec", "sh", "-c", ADD_USER, "sh", &linux_user(&std::env::var("USERNAME").unwrap_or_default())])?;
        run(&["--terminate", OURS])?;   // it reads wsl.conf when it starts
        std::fs::remove_file(&begun).map_err(|e| e.to_string())
    };
    match missing().as_deref() {
        None => return Ok(false),
        Some("wsl") => {
            // as the user, never as the administrator: a distribution belongs to the account that adds it. WSL asks for the
            // administrator's yes itself; the wsl.exe of older Windows cannot, so there the app asks, for WSL alone
            let add = ["--install", "-d", OURS, "--no-launch"];
            let user = || if registered() { user_id(&run(&["-d", OURS, "--exec", "id", "-u"])?) } else { Err("no distribution".into()) };
            if user().is_err() {
                std::fs::create_dir_all(crate::state_dir()).and_then(|_| std::fs::write(&begun, "")).map_err(|e| e.to_string())?;
                if run(&add).is_err() {
                    let mut ask = quiet(Command::new("powershell.exe"));
                    ask.args(["-NoProfile", "-NonInteractive", "-Command",
                        "$ErrorActionPreference='Stop'; exit (Start-Process wsl.exe -ArgumentList '--install','--no-distribution' -Verb RunAs -Wait -PassThru).ExitCode"]);
                    done(ask)?;
                    run(&add)?;
                }
            }
            // WSL ends well without the distribution when Windows has to restart first
            if !registered() { return Ok(true) }
            if user()? == 0 && begun.exists() { add_user()?; }
            run(&["--set-default", OURS])?;
        }
        _ => if begun.exists() && distro().is_some_and(|d| d.name == OURS && d.home == "/root") { add_user()?; }
    }
    if missing().is_some() { run(&["-u", "root", "--exec", "sh", "-c", ADD_TOOLS])?; }
    Ok(false)
}

/// The start screen's "Restart now", after `wsl_setup` asked for it. Windows lets an app with unsaved work stop it.
#[tauri::command(async)]
pub fn restart_windows() -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut c = quiet(Command::new("shutdown.exe"));
        c.args(["/r", "/t", "0"]);
        return done(c).map(|_| ());
    }
    #[cfg(not(windows))]
    Err("only on Windows".into())
}

#[cfg(windows)]
pub(crate) fn probe() -> Option<(bool, String)> {
    *DISTRO.lock().unwrap_or_else(|e| e.into_inner()) = None;
    ask(&probe_script())
}

/// Keep WSL running while the app runs: WSL stops its distribution a little after its last program ends, and with it
/// the engine's automations (systemd user timers there). A `cat` waits on a pipe only the app holds, so it ends, and
/// WSL may stop, when the app exits however it exits.
#[cfg(windows)]
pub(crate) fn keep_up() {
    static UP: std::sync::OnceLock<std::process::Child> = std::sync::OnceLock::new();
    use std::process::Stdio;
    if UP.get().is_some() { return }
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

/// `/proc/<pid>/<name>` of the default distribution, as text.
#[cfg(windows)]
pub(crate) fn linux_proc(pid: i32, name: &str) -> Option<String> {
    let d = distro()?;
    let got = ["wsl.localhost", "wsl$"].iter().find_map(|s| std::fs::read(windows_path(&format!("/proc/{pid}/{name}"), &d.name, s)).ok())?;
    Some(String::from_utf8_lossy(&got).into_owned())
}

/// Linux process `pid` of the default distribution is alive and is an engine.
#[cfg(windows)]
pub(crate) fn linux_engine(pid: i32) -> bool {
    linux_proc(pid, "cmdline").is_some_and(|c| c.contains("practorum.cli") || c.contains("practorum.qa"))
}

/// Stop an engine: SIGTERM to its process group inside WSL (`linux`: its pid there; one that leads no group is signalled
/// alone), up to `grace_ms` for it to clean up, then SIGKILL to the same and to the wsl.exe that started it (`pid`).
#[cfg(windows)]
pub(crate) fn stop(pid: Option<i32>, linux: Option<i32>, grace_ms: u64, alive: impl Fn() -> bool) {
    let signal = |sig: &str| if let Some(l) = linux.filter(|&l| l > 1) {
        let kill = |to: String| wsl().args(["--exec", "kill", sig, "--", &to]).stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
        if !kill(format!("-{l}")) { kill(l.to_string()); }
    };
    signal("-TERM");
    let until = std::time::Instant::now() + std::time::Duration::from_millis(grace_ms);
    while std::time::Instant::now() < until && alive() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if alive() {
        signal("-KILL");
        if let Some(pid) = pid { crate::kill_tree(pid) }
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

    #[test]
    fn the_distribution_of_a_folder_is_in_its_share() {
        for (p, of) in [(r"\\?\UNC\wsl.localhost\Ubuntu\home\me", Some("Ubuntu")), (r"\\wsl$\Debian\srv", Some("Debian")), (r"\\WSL.localhost\Debian", Some("Debian")),
                        (r"\\?\C:\x", None), (r"C:\x", None), (r"\\server\share\x", None), ("/home/me", None)] {
            assert_eq!(distro_of(p), of, "{p}");
        }
        assert!(cfg!(windows) || in_default_distro("/home/me").is_ok());
    }

    #[test]
    fn the_engine_in_wsl_gets_the_address_of_a_cloud_trigger() {
        assert!(WSLENV.split(':').any(|n| n == "PRACTORUM_CLOUD_ADDRESS"), "{WSLENV}");
    }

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
        assert!(!ok && m.contains("`wsl sudo apt install -y bubblewrap openssl`"), "{m}");
    }

    #[test]
    fn the_button_offers_only_what_it_can_do() {
        let setup = |o: Option<(bool, &str)>| runtime(o.map(|(ran, t)| (ran, t.to_string())))["setup"].as_str().map(String::from);
        let wsl = Some("wsl".to_string());
        assert_eq!(setup(None), wsl);
        assert_eq!(setup(Some((false, "Windows Subsystem for Linux has no installed distributions."))), wsl);
        assert_eq!(setup(Some((true, &GOOD.replace("distro=Ubuntu", "distro=docker-desktop")))), wsl, "another program's distribution");
        assert_eq!(setup(Some((true, &GOOD.replace("Python 3.12.3", "sh: 1: python3: not found")))).as_deref(), Some("tools"));
        assert_eq!(setup(Some((true, &GOOD.replace("has=bwrap\nbwrap=ok\n", "")))).as_deref(), Some("tools"));
        // the user's own Linux: only the written command. One that did not start is there, and ours must not take its place
        assert_eq!(setup(Some((false, "The attempted operation is not supported for the type of object referenced."))), None);
        assert_eq!(setup(Some((true, "kernel=4.4.0-19041-Microsoft\ndistro=Debian\n"))), None);
        assert_eq!(setup(Some((true, &GOOD.replace("Python 3.12.3", "Python 3.10.12")))), None);
        assert_eq!(setup(Some((false, SILENT))), None);
        assert_eq!(setup(Some((true, GOOD))), None);
    }

    #[test]
    fn a_warning_of_wsl_beside_the_user_id_does_not_hide_root() {
        const WARNING: &str = "wsl: A localhost proxy configuration was detected but not mirrored into WSL.\r\n";
        for (said, is) in [("0\n".to_string(), Ok(0)), (format!("0\n{WARNING}"), Ok(0)), (format!("{WARNING}0\n"), Ok(0)), (format!("1000\n{WARNING}"), Ok(1000))] {
            assert_eq!(user_id(&said), is, "{said}");
        }
        // not known is not "no root": the setup stops and says what WSL said
        assert_eq!(user_id("wsl: Error 0\r\n"), Err("wsl: Error 0".into()));
    }

    #[test]
    fn a_windows_name_becomes_a_linux_user() {
        for (win, linux) in [("Ana Marić", "anamari"), ("dev.user", "devuser"), ("42", "dev"), ("", "dev"), ("名前", "dev"), ("x; rm -rf /", "xrm-rf"), ("-a", "dev")] {
            assert_eq!(linux_user(win), linux, "{win}");
        }
        assert_eq!(said("a\0b\r\n\r\n10%\r20%\r\nError: x\r\n"), "ab 10% 20% Error: x");
    }

    #[test]
    #[cfg(unix)]
    fn the_setup_scripts_are_right_for_sh() {
        for s in [ADD_USER, ADD_TOOLS] {
            assert!(Command::new("sh").args(["-n", "-c", s]).status().unwrap().success(), "{s}");
        }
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
    fn paths_from_wsl_become_windows_paths() {
        for (linux, win) in [("/mnt/c/Users/me/app", r"C:\Users\me\app"), ("/mnt/d", r"D:\"), ("/mnt/data/x", r"\\wsl.localhost\Ubuntu\mnt\data\x"),
                             ("/home/me/app", r"\\wsl.localhost\Ubuntu\home\me\app"), (".git", ".git"), ("", "")] {
            assert_eq!(windows_path(linux, "Ubuntu", "wsl.localhost"), win, "{linux}");
            if win.len() > 4 { assert_eq!(to_wsl(win), linux) }
        }
    }

    #[test]
    fn a_command_goes_into_wsl_with_its_variables_and_paths() {
        let mut c = Command::new("git");
        c.arg("-C").arg(r"\\?\C:\work").args(["log", "--file=D:\\m.txt", "-m", "a: b=C:\\x", "", r"^remote\..*\.url$"])
            .env("GIT_INDEX_FILE", r"C:\t\index").env("EMPTY", "").env_remove("GIT_CONFIG_COUNT");
        let (args, set) = env_args(&c, Some("/usr/bin:/home/me/.local/bin"));
        assert_eq!(set, [("GIT_INDEX_FILE".to_string(), "/mnt/c/t/index".to_string())], "a value is never an argument");
        assert_eq!(args, ["-u", "GIT_CONFIG_COUNT", "PATH=/usr/bin:/home/me/.local/bin", "EMPTY=", "git", "-C", "/mnt/c/work",
                    "log", "--file=/mnt/d/m.txt", "-m", "a: b=C:\\x", "", r"^remote\..*\.url$"]);
    }

    // the scripts run on Linux and in WSL; here: they are valid sh and say what the app reads
    #[cfg(target_os = "linux")]
    #[test]
    fn the_probe_answers_without_a_terminal() {
        let out = Command::new("sh").args(["-c", &probe_script()]).stdin(std::process::Stdio::null()).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("kernel=") && text.contains("python="), "{text}");
    }

    #[test]
    fn a_silent_wsl_is_said_to_be_silent() {
        let v = runtime(Some((false, SILENT.into())));
        assert!(!v["ok"].as_bool().unwrap() && v["message"].as_str().unwrap().contains("`wsl --shutdown`"));
    }

    #[test]
    fn the_linux_pid_file_sits_beside_the_app_one() {
        assert_eq!(linux_pid_file(std::path::Path::new("/s/run-1/run.pid")), std::path::PathBuf::from("/s/run-1/run.pid.wsl"));
    }
}
