"""Background mode on macOS: starts a program that a run built, in a sandbox of its own, and ends it with all that it started.

Run by the app (desktop/src-tauri/src/desk/mac/built.rs), outside the sandbox, once for each program:

  python3 -I -B practorum/desk_start.py --worktree W --folder F --mark ID --hidden no [--home H] [--port PRACTORUM_PORT_WEB=4100 ...] -- program args

It says {"pid", "started"} or {"error"} on one line and then waits. When its stdin closes (the app ended the job, quit or was
killed) it ends every process with the mark, says {"left": {ID: [pids it could not end]}} and ends itself; null in place of the list:
it is not sure that all are gone, so the app keeps the mark and tries again. What the program prints goes to the helper's stderr.
`--end ID ...` only does the last part, for a helper that was killed.

`--hidden`: whether the run hides a secret, from the app's own notes. Its commands run in a narrower sandbox, which this process
knows nothing of (runsecrets.HIDING is the engine's): so with anything but "no" nothing starts.

`--home`: a folder of the app in which the program keeps its data, in place of the user's own Library: that one it may not write, and
some (Electron) end at once without one.

The sandbox is that of a check, with the one name that lets a program show a window, and with the mark (sandbox.wrap). The checks of
the program's path are the app's; the sandbox holds whatever is at that path by then. Stdlib only.
"""
from __future__ import annotations
import argparse
import ctypes
import functools
import json
import os
import re
import select
import signal
import subprocess
import sys
import time
from contextlib import ExitStack, suppress
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))   # run by path with -I
from practorum import desk_job, gitutil, procs, sandbox  # noqa: E402

START = 10.0   # seconds until the program runs in its sandbox
AT_ONCE = 0.3  # seconds in which a program that ends is one that did not start
LIMIT = 5.0    # seconds to end all that has the mark
HIDDEN = "This run hides a secret, so the app it built is not started."
HIDDEN_UNKNOWN = "It is not known whether this run hides a secret, so the app it built is not started."
NO_MARK = "This version of macOS does not tell Practorum which windows belong to this run."
# what a program gets of the app's environment: nothing that could hold a secret, and nothing of the engine's
_ENV = re.compile(r"PATH|HOME|USER|LOGNAME|SHELL|TMPDIR|LANG|LC_[A-Z]+|__CF_USER_TEXT_ENCODING|(?:HTTPS?|ALL|NO)_PROXY|(?:https?|all|no)_proxy")


# ---------- whose a process is ----------

@functools.cache
def _system():
    c = ctypes.CDLL(None)
    f = c.sandbox_check   # not documented: AttributeError when a macOS has it no more
    f.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int]   # the name comes after them, as a variable argument
    return c, f


def _refused(pid: int, name: str) -> int:
    """Whether the sandbox of a process refuses the service `name`: 1 yes, 0 no, else the system did not say."""
    by_name, no_report = 2, 0x40000000
    return _system()[1](pid, b"mach-lookup", by_name | no_report, ctypes.c_char_p(name.encode()))


def _lives(pid: int) -> bool:
    return _system()[0].proc_pidinfo(pid, 13, ctypes.c_uint64(0), ctypes.create_string_buffer(64), 64) == 64   # 13: PROC_PIDT_SHORTBSDINFO


def marked(pid: int, mark: str) -> bool | None:
    """Whether a process has the mark, as desk/mac/built.rs reads it too; None when it is gone."""
    job, other = (_refused(pid, n) for n in sandbox.mark_names(mark))
    if (job, other) == (1, 1) and not _lives(pid):
        return None
    return (job, other) == (1, 0)


def pids() -> list[int]:
    """Every process, the newest first."""
    buf = (ctypes.c_int * 16384)()
    return list(buf[:max(0, _system()[0].proc_listallpids(buf, ctypes.sizeof(buf)))])


def end(mark: str, limit: float = LIMIT, reap=lambda: None) -> list[int] | None:
    """End every process with the mark until two rounds find none: []. After `limit` seconds what is left, or None: not sure that
    nothing is. A round counts only when each new process could be asked: one that was gone by then may have started another."""
    stop, quiet, known = time.monotonic() + limit, 0, set()
    while True:
        here = pids()
        found, unsure = [], False
        for p in here:
            ours = marked(p, mark)
            if ours:
                _signal(p, signal.SIGSTOP)   # all stand still before the first one ends: none can start another in its place
                found.append(p)
            unsure |= ours is None and p not in known
        for p in found:
            _signal(p, signal.SIGKILL)
        reap()
        known = set(here)
        quiet = 0 if found or unsure else quiet + 1
        if quiet == 2:
            return []
        if time.monotonic() > stop:
            return sorted(p for p in found if marked(p, mark)) or None
        time.sleep(0.01)


def _signal(pid: int, s: int) -> None:
    with suppress(OSError):   # gone meanwhile, or not ours to end: the next round sees it
        os.kill(pid, s)


# ---------- the start ----------

def port(s: str) -> tuple[str, int]:
    """The port of a service of the run, as services.running names it."""
    m = re.fullmatch(r"(PRACTORUM_PORT_[A-Z0-9_]+)=([0-9]{1,5})", s)
    if not m or not 0 < int(m[2]) < 65536:
        raise ValueError(f"{s!r} is not the port of a service")
    return m[1], int(m[2])


def _signs_in(proxy: str) -> bool:
    """Whether a proxy address carries a user, and so maybe a password (http://user:pass@host): it is not passed on."""
    return "@" in re.split(r"[/?#]", proxy.split("://", 1)[-1], maxsplit=1)[0]


def env_for(ports: dict[str, int], home: str = "", executable: str = "") -> dict[str, str]:
    """`executable`: the venv link by which a Python that starts by its real path finds the venv (desk/mac/built.rs `venv_refused`)."""
    return {**{k: v for k, v in os.environ.items() if _ENV.fullmatch(k) and not (k.upper().endswith("_PROXY") and _signs_in(v))},
            **{k: str(v) for k, v in ports.items()},
            **({"PYTHONEXECUTABLE": executable} if executable else {}),
            "ELECTRON_DISABLE_SANDBOX": "1",   # macOS takes no sandbox inside a sandbox: Electron's own would only end it
            **({"CFFIXED_USER_HOME": home} if home else {})}   # where the system's own calls look for Library; HOME stays for tools
            # this moves its own files, not its preferences: the marked sandbox denies the real ~/Library and preference writes (_marked)


def _spawn(argv: list[str], wt: str, mark: str, home: str = "", **kw) -> subprocess.Popen:
    return procs.spawn(sandbox.wrap(argv, [wt, *([home] if home else [])], launch=True, mark=mark), **kw)


def _until(p: subprocess.Popen, done, limit: float) -> bool:
    """Whether `done` came true; not later than the end of `p`."""
    stop = time.monotonic() + limit
    while not done():
        if p.poll() is not None or time.monotonic() > stop:
            return False
        time.sleep(0.01)
    return True


def reads_marks(mark: str, wt: str) -> None:
    """The test before each start: this macOS tells a process with the mark from one without it. Else nothing could end the program."""
    p = None
    try:
        if marked(os.getpid(), mark) is not False:
            raise RuntimeError(NO_MARK)
        p = _spawn(["/bin/cat"], wt, mark, cwd="/", env=env_for({}), stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if not _until(p, lambda: marked(p.pid, mark), START):
            raise RuntimeError(NO_MARK)
    except AttributeError:
        raise RuntimeError(NO_MARK) from None
    finally:
        if p:
            p.stdin.close()
            procs._kill(p.pid)
            p.wait()
            procs.untrack(p.pid)


def _program(pid: int) -> str:
    buf = ctypes.create_string_buffer(4096)
    _system()[0].proc_pidpath(pid, buf, len(buf))
    return os.fsdecode(buf.value)


def start(program: list[str], worktree: str, folder: str, mark: str, ports: dict[str, int], home: str = "",
          executable: str = "") -> subprocess.Popen:
    """The program, once it runs in its sandbox. RuntimeError, ValueError, OSError: it does not, and why."""
    wt, cwd = gitutil.real(worktree), gitutil.real(folder)   # each looked at once: these values are used from here on
    if not sandbox._within(cwd, wt):
        raise ValueError(f"{folder} is not in the worktree of this run")
    reads_marks(mark, wt)
    home = home and os.path.realpath(home)
    p = _spawn(program, wt, mark, home, cwd=cwd, env=env_for(ports, home, executable), stdin=subprocess.DEVNULL, stdout=2, stderr=2)
    before = (sandbox.SANDBOX_EXEC, "/usr/bin/env")   # what becomes the program, in the same process
    try:
        if not _until(p, lambda: marked(p.pid, mark) and _program(p.pid) not in before, START) and p.poll() is None:
            raise RuntimeError("The program did not start in time.")
        _until(p, lambda: False, AT_ONCE)
        if p.poll() is not None and not any(marked(x, mark) for x in pids()):   # else it only started another and ended
            raise RuntimeError(f"The program ended at once, with code {p.returncode}. See what it printed.")
    except BaseException:
        if p.poll() is None:   # it may not have the mark yet, by which `end` finds the rest
            procs._kill(p.pid)
            p.wait()
        procs.untrack(p.pid)
        raise
    return p


def _say(v: dict) -> None:
    with suppress(OSError, ValueError):   # the app is gone: all is ended just the same
        print(json.dumps(v), flush=True)


def _wait(app: int) -> None:
    """Until the app lets go: its end of stdin closes, or it is gone. Another program may hold a copy of that end."""
    while os.getppid() == app:
        if select.select([0], [], [], 0.5)[0] and not os.read(0, 4096):
            return


def main(argv: list[str]) -> int:
    app = os.getppid()
    own, _, program = (argv[:argv.index("--")], "--", argv[argv.index("--") + 1:]) if "--" in argv else (argv, "", [])
    a = argparse.ArgumentParser()
    a.add_argument("--worktree")
    a.add_argument("--folder")
    a.add_argument("--mark")
    a.add_argument("--hidden")
    a.add_argument("--home", default="")
    a.add_argument("--executable", default="")
    a.add_argument("--port", type=port, action="append", default=[])
    a.add_argument("--end", nargs="+")
    o = a.parse_args(own)
    if o.end:
        _say({"left": {m: end(m) for m in o.end}})
        return 0
    if not (program and o.worktree and o.folder and o.mark):
        a.error("a program, --worktree, --folder and --mark")

    if o.hidden != "no":
        _say({"error": HIDDEN if o.hidden == "yes" else HIDDEN_UNKNOWN, "left": {o.mark: []}})   # nothing was started
        return 0

    def stopped(*_):
        raise SystemExit(0)
    for s in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(s, stopped)
    p, error = None, None
    try:
        with ExitStack() as reach:
            for _, n in o.port:
                reach.enter_context(sandbox.service_port(n))
            p = start(program, o.worktree, o.folder, o.mark, dict(o.port), o.home, o.executable)
            _say({"pid": p.pid, "started": desk_job.proc_started(p.pid)})
            _wait(app)
    except (RuntimeError, ValueError, OSError) as e:
        error = str(e)
    finally:
        for s in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
            signal.signal(s, signal.SIG_IGN)
        left = [] if p is None else None
        with suppress(AttributeError, ValueError):   # no mark can be read; or it is no mark, and nothing was started
            left = end(o.mark, reap=lambda: p and p.poll())
        if p:
            procs.untrack(p.pid)
        _say({**({"error": error} if error else {}), "left": {o.mark: left}})
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
