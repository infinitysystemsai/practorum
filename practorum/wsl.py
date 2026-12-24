"""Windows: the app starts the engine inside WSL 2 as `python3 -m practorum.wsl <module> <args...>`
(desktop/src-tauri/src/wsl.rs), so builds run on Linux with the bubblewrap sandbox.

Before anything else: the secrets the app hands over are read from their files, which are deleted (HANDED).
Before the module runs: each argument that is a Windows path (C:\\x, \\\\wsl.localhost\\Ubuntu\\x, or one after
`--name=`) becomes its WSL path; the engine leads its own process group and writes its pid where PRACTORUM_WSL_PID
says (the app stops it by signalling that group, as it does on macOS and Linux); and PATH becomes the login shell's,
so agent CLIs installed through the user's shell profile are found.
"""
from __future__ import annotations

import contextlib
import json
import os
import pwd
import re
import runpy
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

_DRIVE = re.compile(r"([A-Za-z]):[\\/](.*)", re.S)
_WSL_SHARE = re.compile(r"\\\\wsl(?:\$|\.localhost)\\[^\\]+(\\.*)?", re.I | re.S)
_OPTION = re.compile(r"(--[\w-]+=)(.*)", re.S)
MARK = "PRACTORUM_WINDOWS"   # set while a Windows app's engine runs
HANDED: dict[str, dict] = {}   # "PROVIDERS" and "RUN_SECRETS": taken by providers.py and runsecrets.py; "MANAGED": read by managed.py, and stays
LOST = {"damaged": "the settings of your organization did not reach the engine: start Practorum again"}
LOGIN_WAIT = 4   # seconds a login shell gets to print its PATH, as the app gives one on macOS and Linux


def to_wsl(arg: str) -> str:
    """The WSL path of a Windows path, as `wslpath -a` gives it (desktop/src-tauri/src/wsl.rs `to_wsl` is the same);
    any other text as it is.
    shortcut: assumes the default mount root (/mnt); read /etc/wsl.conf if someone changes automount.root."""
    if m := _OPTION.fullmatch(arg):
        return m.group(1) + to_wsl(m.group(2))
    if arg.startswith("\\\\?\\"):   # the long-path prefix a canonical Windows path carries
        arg = "\\\\" + arg[8:] if arg[4:8].upper() == "UNC\\" else arg[4:]
    if m := _DRIVE.fullmatch(arg):
        return f"/mnt/{m.group(1).lower()}/" + m.group(2).replace("\\", "/")
    if m := _WSL_SHARE.fullmatch(arg):
        return (m.group(1) or "\\").replace("\\", "/")
    return arg


def app_system() -> str:
    """The system of the app that started this engine: "windows" (the engine runs in WSL, where Python says linux), "mac" or
    "linux"."""
    return "windows" if os.environ.get(MARK) else "mac" if sys.platform == "darwin" else "linux"


def from_wsl(path: str) -> str:
    """A folder as the Windows app keeps it (`from_wsl` in desktop/src-tauri/src/wsl.rs); the path as it is when no
    Windows app started this engine.
    shortcut: names the share wsl.localhost; Windows 10 without WSL from the Store has only wsl$."""
    if not os.environ.get(MARK) or not path.startswith("/"):
        return path
    if m := re.fullmatch(r"/mnt/([a-z])(?:/(.*))?", path, re.S):
        return f"\\\\?\\{m.group(1).upper()}:\\" + (m.group(2) or "").replace("/", "\\")
    return f"\\\\?\\UNC\\wsl.localhost\\{os.environ.get('WSL_DISTRO_NAME', '')}" + path.replace("/", "\\")


def _login_path() -> str | None:
    """The PATH the user's login shell sets up (its profile adds ~/.local/bin, nvm and the like), or None."""
    try:
        shell = pwd.getpwuid(os.getuid()).pw_shell or "/bin/sh"
        p = subprocess.Popen([shell, "-ilc", 'printf "__FP__%s__FP__" "$PATH"'], stdin=subprocess.DEVNULL,
                             stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, start_new_session=True)
    except (OSError, KeyError):
        return None
    try:
        out, _ = p.communicate(timeout=LOGIN_WAIT)
    except subprocess.TimeoutExpired:   # a profile that hangs: end it with all it started
        with contextlib.suppress(OSError):
            os.killpg(p.pid, signal.SIGKILL)
        p.wait()
        return None
    m = re.search(r"__FP__(.*?)__FP__", out, re.S)
    return m.group(1) if m and m.group(1) else None


def _take_handed() -> dict[str, dict]:
    """What the app's one-time files hold. No program started later finds the files, or their names in its environment."""
    got = {}
    for what in ("PROVIDERS", "RUN_SECRETS", "INTAKE", "MANAGED"):
        if path := os.environ.pop(f"PRACTORUM_{what}_FILE", ""):
            with contextlib.suppress(OSError, ValueError):
                try:
                    got[what] = json.loads(Path(path).read_text(encoding="utf-8"))
                finally:
                    Path(path).unlink(missing_ok=True)
    if os.environ.pop("PRACTORUM_MANAGED_SET", "") and not isinstance(got.get("MANAGED"), dict):
        got["MANAGED"] = LOST
    return got


@contextlib.contextmanager
def on_fd(var: str, value):
    """(environment, descriptors to pass on) for one engine that this one starts, so it has a value that was handed over: in a file
    with no name, never in the environment, which the kernel shows to this user's other programs."""
    if not value:
        yield {}, ()
        return
    with tempfile.TemporaryFile("w+", encoding="utf-8") as f:
        json.dump(value, f)
        f.flush()
        f.seek(0)
        yield {var: str(f.fileno())}, (f.fileno(),)


def main(argv: list[str]) -> None:
    if not argv or not argv[0].startswith("practorum."):
        sys.exit("usage: python3 -m practorum.wsl practorum.<module> [args...]")
    from practorum import wsl as shared   # this file runs as __main__: the engine's modules import another copy of it
    shared.HANDED.update(_take_handed())
    module, args = argv[0], [to_wsl(a) for a in argv[1:]]
    with contextlib.suppress(OSError):   # already a group (and session) leader: nothing to do
        os.setpgid(0, 0)
    if pid_file := os.environ.pop("PRACTORUM_WSL_PID", ""):
        Path(pid_file).write_text(str(os.getpid()))
    os.environ[MARK] = "1"
    if path := _login_path():
        os.environ["PATH"] = path
    sys.argv = [module, *args]
    runpy.run_module(module, run_name="__main__", alter_sys=True)


if __name__ == "__main__":
    main(sys.argv[1:])
