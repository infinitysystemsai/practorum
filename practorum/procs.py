"""The commands a run starts in a process group of their own: worktree setup, the readiness gate, check commands.

Their own group lets a timeout end a command with its children (a test runner's workers, an install's scripts),
but it also keeps them out of the signal Stop sends to the engine's group: `stop_all` ends them when the engine is
stopped, and no new one starts after that. Every such group (the agent CLIs and services too) is also told to a
watcher process (`track`), which ends the groups still listed once the engine is gone, even after a SIGKILL that no
handler of the engine sees.
"""
from __future__ import annotations
import errno
import os
import shutil
import signal
import subprocess
import sys
import threading
import time

from . import gitutil

stopping = threading.Event()   # set once the engine is stopped
_live: set[int] = set()
_lock = threading.RLock()   # stop_all runs in the signal handler, maybe while the thread it interrupted holds it
DRAIN = 2.0   # seconds the output of a command killed on its timeout is still read (a child of its own may keep it)

# the watcher: reads "+<group>" and "-<group>" lines until the engine's end of the pipe closes (its exit, a SIGKILL),
# then sends SIGTERM to the groups still listed and SIGKILL to what is left after `grace` seconds
_WATCHER = """
import os, signal, sys, time
groups = set()
for line in sys.stdin:
    if line[:1] in "+-" and line[1:].strip().isdigit():
        (groups.add if line[0] == "+" else groups.discard)(int(line[1:]))
def alive(g):
    try:
        os.killpg(g, 0)
        return True
    except OSError:
        return False
for g in groups:
    try:
        os.killpg(g, signal.SIGTERM)
    except OSError:
        pass
end = time.monotonic() + float(sys.argv[1])
while time.monotonic() < end and any(alive(g) for g in groups):
    time.sleep(0.1)
for g in groups:
    try:
        os.killpg(g, signal.SIGKILL)
    except OSError:
        pass
"""
WATCH_GRACE = 8.0   # as cli_agent.STOP_GRACE: an agent's wrapper (codex_app.py) stops the CLI it started meanwhile
_watch: list[int] = []   # the write end of the watcher's pipe, once it runs
_watcher: list[subprocess.Popen] = []   # the watcher itself, kept so it is not collected while it still runs (a test reaps it)
_watch_lock = threading.Lock()


def watch() -> bool:
    """Start the watcher, once; whether it runs. Called before a group is started (spawn), so the group is told to it
    right after its start and not only once the watcher has started."""
    with _watch_lock:
        if not _watch:
            r, w = os.pipe()   # neither end is inherited by the commands the engine starts
            try:
                # a session of its own: the signal that ends the engine's group does not end it
                p = subprocess.Popen([sys.executable, "-I", "-S", "-c", _WATCHER, str(WATCH_GRACE)], stdin=r,
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, cwd="/", start_new_session=True)
            except OSError:
                os.close(w)
                return False
            finally:
                os.close(r)
            _watch.append(w)
            _watcher.append(p)
        return True


def _tell(line: str) -> None:
    if not watch():
        return
    with _watch_lock:
        try:
            os.write(_watch[0], line.encode())
        except OSError:
            pass


# waits for the engine's word on the pipe `fd`, then becomes the command; the pipe's end with no word (the engine died
# before it told the watcher) ends it before the command runs. On macOS a child counts as part of the app that started
# it and may use that app's Accessibility and Screen Recording grants; so there the command is started through
# posix_spawn as a process that answers for itself. SETEXEC makes that a replacement of this process,
# like execv, so descriptors Python marked non-inheritable stay closed and signals and masks pass on as they do there.
# A step that does not work stops the command (127): it never starts with the grant.
_GATE = """import os, sys
fd = int(sys.argv[1])
go = os.read(fd, 1)
os.close(fd)
if not go:
    os._exit(125)
import signal
for n in ("SIGPIPE", "SIGXFSZ"):   # Python ignores these at its start; a command gets them as subprocess gives them
    if hasattr(signal, n):
        signal.signal(getattr(signal, n), signal.SIG_DFL)
try:
    if sys.platform == "darwin":
        import ctypes
        c = ctypes.CDLL(None)
        sp = c.posix_spawn
        sp.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_void_p, ctypes.c_void_p,
                       ctypes.POINTER(ctypes.c_char_p), ctypes.POINTER(ctypes.c_char_p)]
        at = c.posix_spawnattr_setflags
        at.argtypes = [ctypes.c_void_p, ctypes.c_short]
        dc = c.responsibility_spawnattrs_setdisclaim
        dc.argtypes = [ctypes.c_void_p, ctypes.c_int]
        attr = ctypes.c_void_p()
        c.posix_spawnattr_init.argtypes = [ctypes.c_void_p]
        for rc in (c.posix_spawnattr_init(ctypes.byref(attr)), at(ctypes.byref(attr), 0x0040),
                   dc(ctypes.byref(attr), 1)):
            if rc:
                raise OSError(rc, os.strerror(rc))
        args = sys.argv[3:]
        argv = (ctypes.c_char_p * (len(args) + 1))(*map(os.fsencode, args), None)
        env = [k + b"=" + v for k, v in os.environb.items()]
        envp = (ctypes.c_char_p * (len(env) + 1))(*env, None)
        rc = sp(None, os.fsencode(sys.argv[2]), None, ctypes.byref(attr), argv, envp)   # returns only on failure
        raise OSError(rc, os.strerror(rc))
    os.execv(sys.argv[2], sys.argv[3:])
except (OSError, AttributeError, ImportError) as e:
    sys.stderr.write(f"{sys.argv[3]}: {getattr(e, 'strerror', None) or e}\\n")
    os._exit(127)
"""


def spawn(argv: list[str], **kw) -> subprocess.Popen:
    """`Popen(argv, **kw)` in a session of its own, told to the watcher before `argv` runs: it waits in a gate until
    then, so an engine killed in between leaves nothing running. Raises FileNotFoundError as Popen does. On macOS the
    command does not use the app's Accessibility and Screen Recording grants. Raises gitutil.Moved when its `cwd` is no
    longer the folder the engine made."""
    if kw.get("cwd"):
        gitutil.real(kw["cwd"])
    watch()
    exe = argv[0]
    if os.sep not in exe:
        exe = shutil.which(exe, path=(kw.get("env") or os.environ).get("PATH")) or ""
    if not exe or (os.path.isabs(exe) and not os.access(exe, os.X_OK)):   # a relative path is the gate's, in cwd
        raise FileNotFoundError(errno.ENOENT, os.strerror(errno.ENOENT), argv[0])
    r, w = os.pipe()
    try:
        p = subprocess.Popen([sys.executable, "-I", "-S", "-c", _GATE, str(r), exe, *argv],
                             pass_fds=(r,), start_new_session=True, **kw)
    except BaseException:
        os.close(w)
        raise
    finally:
        os.close(r)
    try:
        track(p.pid)
        os.write(w, b"1")
    finally:
        os.close(w)
    return p


def track(pgid: int) -> None:
    """List a process group the engine started: the watcher ends it if the engine goes first."""
    _tell(f"+{pgid}\n")


def untrack(pgid: int) -> None:
    """The group has ended (or was ended): the watcher forgets it."""
    _tell(f"-{pgid}\n")


def _kill(pid: int) -> None:
    """End the whole group: a test runner's or an install's children too. One signal misses a process that the group is just
    starting, so it is sent until nobody of the group can be signalled."""
    for _ in range(10):
        try:
            os.killpg(pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            return
        time.sleep(0.005)


def _text(b) -> str:
    return b.decode("utf-8", "replace") if isinstance(b, bytes) else (b or "")


def run(argv: list[str], timeout: float, *, cwd, env: dict | None = None, merge: bool = False, discard: bool = False):
    """Run `argv` in its own process group: (exit code or None on timeout, stdout, stderr).

    The output is text, with bytes that are not UTF-8 replaced. `merge` puts stderr into stdout. Raises
    RuntimeError once the engine is stopping, and OSError when the program cannot start. With `discard` the output goes
    nowhere: a child it leaves behind, holding no pipe, does not keep the call waiting."""
    if stopping.is_set():
        raise RuntimeError("the run is stopping")
    p = spawn(argv, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL if discard else subprocess.PIPE,
              stderr=subprocess.DEVNULL if discard else subprocess.STDOUT if merge else subprocess.PIPE,
              text=True, errors="replace")
    try:
        with _lock:
            _live.add(p.pid)
        if stopping.is_set():   # stop_all ran between the check above and the add
            _kill(p.pid)
        try:
            out, err = p.communicate(timeout=timeout)
            return p.returncode, out or "", err or ""
        except subprocess.TimeoutExpired:
            _kill(p.pid)
            try:
                out, err = p.communicate(timeout=DRAIN)
            except subprocess.TimeoutExpired as e:   # a child in a session of its own still holds the pipe
                out, err = _text(e.output), _text(e.stderr)
                for pipe in (p.stdout, p.stderr):
                    if pipe:
                        pipe.close()
                p.wait()
            return None, out or "", err or ""
    except BaseException:   # an interrupt while it runs (or before it was listed): it does not outlive the engine
        _kill(p.pid)
        raise
    finally:
        with _lock:
            _live.discard(p.pid)
        untrack(p.pid)


def stop_all() -> None:
    """The engine is being stopped: end every command group still running, and start no new one."""
    stopping.set()
    with _lock:
        live = list(_live)
    for pid in live:
        _kill(pid)
