"""A Windows program built inside WSL: can it be read over \\\\wsl.localhost, and does a job object hold it, its children, and end them.
Runs on a test machine only (.github/workflows/desk.yml)."""
import ctypes
import hashlib
import os
import shutil
import subprocess
import sys
import time
from ctypes import wintypes as w
from pathlib import Path

K, U = ctypes.WinDLL("kernel32", use_last_error=True), ctypes.WinDLL("user32", use_last_error=True)
for name, gives, *takes in (
        ("CreateJobObjectW", w.HANDLE, w.LPVOID, w.LPCWSTR), ("AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE),
        ("SetInformationJobObject", w.BOOL, w.HANDLE, ctypes.c_int, w.LPVOID, w.DWORD),
        ("QueryInformationJobObject", w.BOOL, w.HANDLE, ctypes.c_int, w.LPVOID, w.DWORD, w.LPVOID),
        ("OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD), ("CloseHandle", w.BOOL, w.HANDLE),
        ("GetExitCodeProcess", w.BOOL, w.HANDLE, w.LPVOID), ("ResumeThread", w.DWORD, w.HANDLE)):
    f = getattr(K, name)
    f.restype, f.argtypes = gives, takes


class Startup(ctypes.Structure):
    _fields_ = [("cb", w.DWORD), ("a", w.LPWSTR * 3), ("b", w.DWORD * 7), ("flags", w.DWORD), ("show", w.WORD), ("c", w.WORD), ("d", w.LPVOID), ("e", w.HANDLE * 3)]


class Started(ctypes.Structure):
    _fields_ = [("process", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]


class Limits(ctypes.Structure):   # JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    _fields_ = [("times", ctypes.c_int64 * 2), ("flags", w.DWORD), ("sizes", ctypes.c_size_t * 2), ("active", w.DWORD), ("affinity", ctypes.c_size_t),
                ("rest", w.DWORD * 2), ("io", ctypes.c_uint64 * 6), ("memory", ctypes.c_size_t * 4)]


def check(ok):
    if not ok:
        raise ctypes.WinError(ctypes.get_last_error())
    return ok


def start(exe: Path):
    """The program in a job that ends all in it when its last handle closes: stopped at first, so nothing runs outside the job."""
    job = check(K.CreateJobObjectW(None, None))
    limits = Limits(flags=0x2000)   # KILL_ON_JOB_CLOSE
    check(K.SetInformationJobObject(job, 9, ctypes.byref(limits), ctypes.sizeof(limits)))
    s, p = Startup(cb=ctypes.sizeof(Startup), flags=1, show=4), Started()   # shown, not active
    check(K.CreateProcessW(str(exe), ctypes.create_unicode_buffer(f'"{exe}"'), None, None, False, 0x4, None, str(exe.parent), ctypes.byref(s), ctypes.byref(p)))
    check(K.AssignProcessToJobObject(job, p.process))
    K.ResumeThread(p.thread)
    return job, p.pid


def members(job) -> list[int]:
    b = (ctypes.c_size_t * 130)()
    check(K.QueryInformationJobObject(job, 3, b, ctypes.sizeof(b), None))
    n = b[0] >> 32
    return list(b[1:1 + n])


def windows() -> dict:
    """title -> pid, of the test program's windows"""
    got = {}

    @ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def each(h, _):
        t, c, pid = ctypes.create_unicode_buffer(80), ctypes.create_unicode_buffer(80), w.DWORD()
        U.GetClassNameW(h, c, 80)
        if c.value == "built" and U.IsWindowVisible(h):
            U.GetWindowTextW(h, t, 80)
            U.GetWindowThreadProcessId(h, ctypes.byref(pid))
            got[t.value] = pid.value
        return True
    U.EnumWindows(each, 0)
    return got


if sys.argv[1:2] == ["--hold"]:   # a process that holds the job and is killed from outside
    start(Path(sys.argv[2]))
    print("held", flush=True)
    time.sleep(60)
    sys.exit()

from ask import ask, heading, wait, yes  # noqa: E402

FROM, WORK = Path(os.environ["BUILT"]), Path(os.environ["WORK"])
EXE = WORK / "copy" / "built.exe"
sha = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()[:12]


def readable():
    return yes(True, f"{sorted(x.name for x in FROM.iterdir())}; built.exe {sha(FROM / 'built.exe')}, {(FROM / 'built.exe').stat().st_size} bytes")


def links():
    link = FROM / "out"   # a link to a folder outside the worktree
    try:
        through = sorted(x.name for x in link.iterdir())[:3]
    except OSError as e:
        through = f"can not be followed ({e})"
    return yes(link.is_symlink(), f"lstat attributes {os.lstat(link).st_file_attributes:#x}, tag {os.lstat(link).st_reparse_tag:#x}; real path {os.path.realpath(link)}; inside: {through}")


def copied():
    t = time.monotonic()
    shutil.copytree(FROM, WORK / "copy", symlinks=False, ignore=lambda d, names: [n for n in names if (Path(d) / n).is_symlink()])
    zone = subprocess.run(["cmd", "/c", "dir", "/r", str(EXE.parent)], capture_output=True, text=True).stdout
    n = sum(1 for _ in EXE.parent.rglob("*"))
    return yes(sha(EXE) == sha(FROM / "built.exe"), f"{n} files in {time.monotonic() - t:.1f} s; a mark of the internet on it: {'Zone.Identifier' in zone}")


def direct():
    """The program started from WSL's own disk, not from the copy."""
    job, pid = start(FROM / "built.exe")
    try:
        return yes(wait(8, lambda: windows().get("Built main") == pid))
    finally:
        K.CloseHandle(job)
        time.sleep(2)
        subprocess.run(["taskkill", "/f", "/im", "built.exe"], capture_output=True)


state = {}


def starts():
    state["job"], state["pid"] = start(EXE)
    got = wait(8, lambda: windows().get("Built main"))
    return yes(got == state["pid"], f"process {got}, started {state['pid']}")


def children():
    wait(12, lambda: "Built service" in windows())
    time.sleep(1)
    got, held = windows(), members(state["job"])
    state["all"] = got
    log = EXE.with_name("built.exe.log").read_text().replace("\n", ", ")
    return yes(got.get("Built child") in held, "in the job: " + ", ".join(f"{k} {p in held}" for k, p in sorted(got.items())) + f"; {len(held)} in the job; Windows said: {log}")


def gone():
    held = {k: p for k, p in state["all"].items() if p in members(state["job"])}
    t = time.monotonic()
    check(K.CloseHandle(state["job"]))
    left = lambda: {k for k, p in windows().items() if p in held.values()}
    wait(10, lambda: not left())
    took, stay = time.monotonic() - t, sorted(windows())
    subprocess.run(["taskkill", "/f", "/im", "built.exe"], capture_output=True)
    return yes(not left(), f"{len(held)} windows after {took:.2f} s; still open: {stay}")


def killed():
    p = subprocess.Popen([sys.executable, __file__, "--hold", str(EXE)], stdout=subprocess.PIPE, text=True)
    p.stdout.readline()
    wait(8, lambda: "Built child" in windows())
    before, t = sorted(windows()), time.monotonic()
    p.kill()
    left = lambda: {"Built main", "Built child"} & set(windows())
    wait(10, lambda: not left())
    took = time.monotonic() - t
    subprocess.run(["taskkill", "/f", "/im", "built.exe"], capture_output=True)
    return yes(before and not left(), f"open before: {before}; gone after {took:.2f} s")


def removed():
    shutil.rmtree(EXE.parent)
    return yes(not EXE.parent.exists())


heading("Windows: a program built inside WSL")
ask("Its folder on \\\\wsl.localhost is readable by a native program", readable)
ask("A link in it that leads out is seen as a link", links)
ask("The folder is copied to this disk, without links", copied)
ask("The copy starts inside a job and shows a window", starts)
ask("What it starts is in the job too", children)
ask("All in the job is gone when the job closes", gone)
ask("All is gone when the process that holds the job is killed", killed)
ask("The copy can be removed after", removed)
ask("Started straight from \\\\wsl.localhost it shows a window", direct)
