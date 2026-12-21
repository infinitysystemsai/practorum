"""Can a program that a sandboxed command starts show a window on macOS, and can a program outside see whose it is. It uses the
engine's own sandbox and its own way to start an agent. Runs on a test machine only (.github/workflows/desk.yml)."""
import ctypes
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

from ask import OUT, ask, heading, wait, yes
from practorum import procs, sandbox

HERE, WORK = Path(__file__).resolve().parent, Path(os.environ["WORK"]).resolve()
C = ctypes.CDLL(None)
BUNDLE = "Desk Test.app/Contents/MacOS/desk-app"
CODEX = ["codex", "sandbox", "-c", 'sandbox_mode="workspace-write"', "--"]


def look(*args) -> dict:
    return json.loads(subprocess.run([WORK / "look", *map(str, args)], capture_output=True, text=True, timeout=18).stdout)


def answers_for(pid: int) -> int:
    return C.responsibility_get_pid_responsible_for_pid(pid)


def program(pid: int) -> str:
    b = ctypes.create_string_buffer(4096)
    return os.fsdecode(b.value) if C.proc_pidpath(pid, b, 4096) > 0 else ""


def processes() -> dict:
    """pid -> (parent, command line)"""
    out = subprocess.run(["/bin/ps", "-axww", "-o", "pid=,ppid=,command="], capture_output=True, text=True).stdout
    rows = (l.split(None, 2) for l in out.splitlines())
    return {int(r[0]): (int(r[1]), r[2]) for r in rows if len(r) == 3}


def worktree(name: str) -> Path:
    wt = WORK / name
    if not wt.exists():
        shutil.copytree(WORK / "built", wt, symlinks=True)
    return wt


class Tester:
    """A command started as the engine starts the agent that tries a build; `how`: wrap, launch, second, none."""
    def __init__(self, script: str, how: str = "wrap", name: str = "wt", stay: bool = True, rules: str = "", argv=None, env=None):
        self.wt, self.how = worktree(name), how
        argv = argv or ["/bin/sh", "-c", script + ("\nsleep 60" if stay else "")]
        if how in ("wrap", "launch"):
            argv = sandbox.wrap(argv, [self.wt], signin=True, launch=how == "launch")
            argv[2] += rules   # the last rule that fits wins
        elif how == "second":
            argv = CODEX + argv
        self.began = time.time()
        self.log = Path(OUT) / f"{name}-{how}-{time.monotonic_ns()}.log"
        self.p = procs.spawn(argv, cwd=self.wt, env=env, stdin=subprocess.DEVNULL, stdout=self.log.open("w"), stderr=subprocess.STDOUT)
        self.mine: set[int] = set()

    def family(self) -> dict:
        all_ = processes()
        got = {p: v for p, v in all_.items() if p != self.p.pid and (str(self.wt) in v[1] or answers_for(p) == self.p.pid)
               and not v[1].startswith(("/bin/sh", "sleep", "sh "))}
        self.mine |= set(got)
        return got

    def windows(self, seconds: float = 14) -> list:
        def some():
            pids = set(self.family())
            return [w for w in look()["windows"] if w["pid"] in pids and w["layer"] == 0 and w["w"] > 100 and w["h"] > 100 and w["shown"]]
        return wait(seconds, some)

    def end(self):
        self.family()
        for kill, pid in [(os.killpg, self.p.pid), *((os.kill, p) for p in self.mine)]:
            try:
                kill(pid, signal.SIGKILL)
            except OSError:
                pass
        self.p.wait()
        procs.untrack(self.p.pid)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.end()

    def words(self) -> str:
        return " ".join(self.log.read_text(errors="replace").split())[-500:]


def about(t: Tester, w: dict) -> str:
    pid = w["pid"]
    r = next((x for x in look()["apps"] if x["pid"] == pid), None)
    who = answers_for(pid)
    parent, command = processes().get(pid, (0, ""))
    place = lambda s: s.replace(str(t.wt), "<worktree>").replace(str(Path.home()), "~")
    return (f"window {w['w']:.0f}x{w['h']:.0f} of \"{w['owner']}\"; in the list of running apps: "
            + (f"yes, id \"{r['id']}\", name \"{r['name']}\", kind {r['kind']}" if r else "no")
            + f"; answers for it: {'the tester' if who == t.p.pid else 'itself' if who == pid else f'another ({place(program(who))})'}"
            + f"; parent {'the tester' if parent == t.p.pid else parent}; program {place(program(pid))}; command {place(command)[:200]}")


def shows(script: str, how: str):
    def f():
        with Tester(script, how) as t:
            w = t.windows()
            if w:
                return yes(True, about(t, w[0]))
            alive = [f"{v[1].replace(str(t.wt), '<worktree>')[:90]}" for v in t.family().values()]
            return yes(False, f"still running: {alive}; it said: {t.words()}")
    return f


def reads(script: str, how: str):
    def f():
        with Tester(script, how) as t:
            w = t.windows(8)
            if not w:
                return "error: no window to ask"
            r = look("press", w[0]["pid"])
            return yes(r.get("press") == 0 and r.get("after"), json.dumps(r))
    return f


def picture(script: str, how: str):
    def f():
        with Tester(script, how) as t:
            w = t.windows(8)
            if not w:
                return "error: no window to ask"
            time.sleep(1)
            to = Path(OUT) / f"window-{how}.png"
            r = subprocess.run(["/usr/sbin/screencapture", "-x", "-o", f"-l{w[0]['id']}", to], capture_output=True, text=True, timeout=8)
            return yes(to.exists(), f"{to.stat().st_size if to.exists() else 0} bytes; allowed: {look()['pictures']}; {r.stderr}")
    return f


def whose(script: str, stay: bool = True, after: float = 3):
    """Who answers for the window's process when the commands between it and the tester have ended."""
    def f():
        with Tester(script, stay=stay) as t:
            w = t.windows()
            if not w:
                return f"error: no window; it said: {t.words()}"
            time.sleep(after)
            pid, over = w[0]["pid"], t.p.poll() is not None
            who, parent = answers_for(pid), processes().get(pid, (0, ""))[0]
            return yes(who == t.p.pid, f"answers for it: {who}, the tester is {t.p.pid} (ended: {over}), the app is {pid}, its parent is {parent}")
    return f


def two():
    """Two testers with the same app at the same time."""
    with Tester(APPS["bare program"], name="wt") as a, Tester(APPS["bare program"], name="wt2") as b:
        wait(12, lambda: a.windows(0) and b.windows(0))
        got = [[(answers_for(w["pid"]) == t.p.pid, program(w["pid"]).startswith(str(t.wt))) for w in t.windows(0)] for t in (a, b)]
        ids = [x["id"] for x in look()["apps"] if x["pid"] in a.mine | b.mine]
        return yes(all(g and all(all(x) for x in g) for g in got), f"own by descent and by place: {got}; ids {ids}")


def outside():
    with Tester(APPS["app bundle"], "none") as t, Tester("true") as other:
        w = t.windows()
        return yes(w and answers_for(w[0]["pid"]) != other.p.pid, f"answers for it: its own starter: {w and answers_for(w[0]['pid']) == t.p.pid}")


def through_open():
    """`open` asks another process of the system to start the app."""
    with Tester(f'/usr/bin/open -n "$PWD/Desk Test.app"; echo "open ended with $?"', stay=True) as t:
        w = t.windows(8)
        return yes(w, (about(t, w[0]) if w else "") + f"; it said: {t.words()}")


def leaves():
    """The app makes a child that answers for itself: is it still the tester's."""
    script = f'"{sys.executable}" -I "$PWD/disclaim.py" "$PWD/bare"'
    with Tester(script) as t:
        w = t.windows()
        return yes(w and answers_for(w[0]["pid"]) == t.p.pid, about(t, w[0]) if w else f"no window; it said: {t.words()}")


APPS = {
    "app bundle": f'"$PWD/{BUNDLE}" &',
    "bare program": '"$PWD/bare" &',
    "Electron from node_modules": "node_modules/.bin/electron . &",
    "Electron from node_modules, its own sandbox off": "node_modules/.bin/electron . --no-sandbox &",
    "Python window": f'"{sys.executable}" "$PWD/window.py" &',
}

if __name__ == "__main__":
    heading(f"macOS {subprocess.run(['sw_vers', '-productVersion'], capture_output=True, text=True).stdout.strip()}")
    ask("The engine's sandbox is there", lambda: yes(sandbox.kind() == "sandbox-exec", sandbox.kind()))
    ask("This machine lets our outside program read controls, take pictures", lambda: (lambda r: yes(r["trusted"], f"controls {r['trusted']}, pictures {r['pictures']}"))(look()))
    for name, script in APPS.items():
        ask(f"{name}, no sandbox: a window", shows(script, "none"))
    for name, script in APPS.items():
        ask(f"{name}, in the engine's sandbox: a window", shows(script, "wrap"))
    for name in ["app bundle", "Python window", *list(APPS)[2:4]]:
        ask(f"{name}, in the engine's sandbox with the one name a browser gets (launch): a window", shows(APPS[name], "launch"))
    for name, script in APPS.items():
        ask(f"{name}, in the second agent program's own sandbox: a window", shows(script, "second"))
    heading("macOS: whose is it")
    app = '"$PWD/bare"'
    ask("The tester answers for it, started by its own shell", whose(app + " &"))
    ask("The same, two shells between, both ended", whose(f"/bin/sh -c '/bin/sh -c '\\''{app} & sleep 1'\\'''"))
    ask("The same, in a session of its own (setsid, two forks)", whose(
        f'"{sys.executable}" -I -c "import os,sys\nif os.fork(): os._exit(0)\nos.setsid()\nif os.fork(): os._exit(0)\nos.execv(sys.argv[1], sys.argv[1:])" {app}'))
    ask("The same, after the tester itself has ended", whose(app + " &\nsleep 3", stay=False, after=4))
    ask("Two testers, the same app: each has its own", two)
    ask("Started outside: not the tester's", outside)
    ask("Started with `open` from the sandbox: does it come at all", through_open)
    ask("A child that was made to answer for itself still counts as the tester's", leaves)
    heading("macOS: reading and pressing from outside")
    for how in ("none", "wrap"):
        for name, script in APPS.items():
            ask(f"{name}, {'no sandbox' if how == 'none' else 'engine sandbox'}: controls are read and Count is pressed", reads(script, how))
        ask(f"bare program, {'no sandbox' if how == 'none' else 'engine sandbox'}: a picture of its window", picture(APPS["bare program"], how))
