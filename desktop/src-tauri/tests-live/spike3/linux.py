"""Can a program that a sandboxed command starts show a window under X11, is it on the accessibility bus, and can a program outside
see whose it is. It uses the engine's own sandbox. Runs on a test machine only (.github/workflows/desk.yml)."""
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path


def tree(title: str) -> None:
    """Finds the window on the accessibility bus, presses "Count", and tells whose process it is."""
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi
    Atspi.set_timeout(1500, 1500)
    out, desk = {"apps": []}, Atspi.get_desktop(0)

    def walk(node, left):
        if node is None or left[0] <= 0:
            return None
        left[0] -= 1
        if node.get_name() == "Count" and node.get_n_actions():
            return node
        for i in range(min(node.get_child_count(), 60)):
            hit = walk(node.get_child_at_index(i), left)
            if hit:
                return hit

    for i in range(desk.get_child_count()):
        app = desk.get_child_at_index(i)
        if app is None:
            continue
        names = [app.get_child_at_index(n).get_name() for n in range(app.get_child_count())]
        out["apps"].append([app.get_name(), names])
        if title in names:
            out["pid"] = app.get_process_id()
            b = walk(app, [400])
            out["pressed"] = bool(b and b.do_action(0))
    print(json.dumps(out))


if sys.argv[1:2] == ["--tree"]:
    tree(sys.argv[2])
    sys.exit()

from ask import OUT, ask, heading, wait, yes  # noqa: E402
from practorum import procs, sandbox  # noqa: E402

HERE, WORK = Path(__file__).resolve().parent, Path(os.environ["WORK"]).resolve()
APPS = {"GTK3": ("desk-app-gtk.py 3", "Desk test gtk3"), "GTK4": ("desk-app-gtk.py 4", "Desk test gtk4"),
        "Qt5": ("desk-app-qt.py 5", "Desk test qt5"), "Qt6": ("desk-app-qt.py 6", "Desk test qt6")}
HOWS = {"none": "no sandbox", "wrap": "the engine's sandbox, agent with its own sign-in",
        "closed": "the engine's sandbox, agent with a token or a model source", "second": "the second agent program's own sandbox"}


def parents(pid: int) -> list[int]:
    out = []
    while pid > 1 and len(out) < 30:
        out.append(pid)
        try:
            pid = int(next(l for l in open(f"/proc/{pid}/status") if l.startswith("PPid:")).split()[1])
        except OSError:
            break
    return out


def real_pid(window: int) -> int:
    """The process the X server itself sees behind the window (XRes), not what the window says."""
    from Xlib import display
    from Xlib.ext import res
    d = display.Display()
    ids = d.res_query_client_ids([{"client": window, "mask": res.LocalClientPIDMask}]).ids
    return next((i.value[0] for i in ids if i.value), 0)


class Tester:
    def __init__(self, script: str, how: str):
        self.wt = WORK / "wt"
        self.wt.mkdir(exist_ok=True)
        for f in ("desk-app-gtk.py", "desk-app-qt.py"):
            shutil.copy(HERE.parent / f, self.wt)
        argv = ["/bin/sh", "-c", script + "\nsleep 60"]
        if how in ("wrap", "closed"):
            argv = sandbox.wrap(argv, [self.wt], signin=how == "wrap")
        elif how == "second":
            argv = ["codex", "sandbox", "-c", 'sandbox_mode="workspace-write"', "--", *argv]
        self.log = Path(OUT) / f"{how}-{time.monotonic_ns()}.log"
        self.p = procs.spawn(argv, cwd=self.wt, stdin=subprocess.DEVNULL, stdout=self.log.open("w"), stderr=subprocess.STDOUT)

    def words(self) -> str:
        return " ".join(self.log.read_text(errors="replace").split())[-450:]

    def window(self, title: str, seconds: float = 8):
        def some():
            rows = [l.split(None, 4) for l in subprocess.run(["wmctrl", "-lp"], capture_output=True, text=True).stdout.splitlines()]
            return next(((int(r[0], 16), int(r[2])) for r in rows if len(r) == 5 and r[4] == title), None)
        return wait(seconds, some)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        mine = [int(d) for d in os.listdir("/proc") if d.isdigit() and self.p.pid in parents(int(d))]
        for pid in [*mine, self.p.pid]:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        self.p.wait()
        procs.untrack(self.p.pid)
        time.sleep(0.5)


def window(name: str, how: str, script: str = ""):
    file, title = APPS[name]

    def f():
        if name.startswith("Qt") and subprocess.run([sys.executable, "-c", f"import PyQt{name[2]}"], capture_output=True).returncode:
            return "not answered: this system has no package of it"
        with Tester(script or f'{sys.executable} "$PWD/{file.split()[0]}" {file.split()[1]} &', how) as t:
            w = t.window(title)
            if not w:
                return yes(False, f"it said: {t.words()}")
            pid = real_pid(w[0])
            line = parents(pid)
            cmd = Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode().replace(str(t.wt), "<worktree>") if pid else ""
            return yes(True, f"_NET_WM_PID says {w[1]}, the X server says {pid}; the tester {t.p.pid} is among its parents: {t.p.pid in line} "
                             f"({len(line)} steps); program {os.path.realpath(f'/proc/{pid}/exe') if pid else ''}; command {cmd}")
    return f


def controls(name: str, how: str):
    file, title = APPS[name]

    def f():
        if name.startswith("Qt") and subprocess.run([sys.executable, "-c", f"import PyQt{name[2]}"], capture_output=True).returncode:
            return "not answered: this system has no package of it"
        with Tester(f'{sys.executable} "$PWD/{file.split()[0]}" {file.split()[1]} &', how) as t:
            if not t.window(title):
                return "error: no window to ask"
            time.sleep(1.5)
            r = subprocess.run([sys.executable, __file__, "--tree", title], capture_output=True, text=True, timeout=10)
            if r.returncode:
                return f"error: {r.stderr[-300:]}"
            got = json.loads(r.stdout)
            time.sleep(0.5)
            pid = got.get("pid", 0)
            return yes(pid, f"process {pid}, the tester is among its parents: {t.p.pid in parents(pid) if pid else ''}; pressed: {got.get('pressed')}; "
                            f"the app said: {t.words()[-120:]}" if pid else f"on the bus: {got['apps']}; it said: {t.words()}")
    return f


if __name__ == "__main__":
    heading(f"Linux X11: {subprocess.run(['lsb_release', '-ds'], capture_output=True, text=True).stdout.strip()}")
    ask("The engine's sandbox is there", lambda: yes(sandbox.kind() == "bwrap", sandbox.kind()))
    ask("Where the desktop's sockets are here", lambda: yes(True, ", ".join(f"{k}={os.environ.get(k)}" for k in (
        "DISPLAY", "XAUTHORITY", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"))))
    ask("Accessibility is switched on", lambda: yes(subprocess.run(
        ["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
         "org.a11y.Status", "IsEnabled", "<true>"], capture_output=True, timeout=10).returncode == 0))
    for how, words in HOWS.items():
        heading(f"Linux X11, {words}")
        for name in APPS:
            ask(f"{name}: a window, and whose", window(name, how))
            ask(f"{name}: on the accessibility bus", controls(name, how))
    heading("Linux X11: whose is it")
    APP = f'{sys.executable} "$PWD/desk-app-gtk.py" 3'
    ask("Two shells between, both ended, the engine's sandbox", window("GTK3", "wrap", f"/bin/sh -c '/bin/sh -c '\\''{APP} & sleep 1'\\'''"))
    ask("In a session of its own, the engine's sandbox", window("GTK3", "wrap", f"setsid -f {APP}"))
