"""Linux, second round: what a program that a builder of a run starts today reaches of the user's desktop from inside the engine's
sandbox, and what closes it. The other app is our own test app, started outside the sandbox."""
import json
import os
import socket
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent


def inside(what: str) -> None:
    """Runs inside the sandbox: one try, told in a line."""
    if what == "bus":   # starts a program through the user's service manager
        mark = sys.argv[3]
        r = subprocess.run(["systemd-run", "--user", "--quiet", "--wait", "/bin/sh", "-c", f"echo out > {mark}"], capture_output=True, text=True, timeout=8)
        return print("yes" if r.returncode == 0 else "no", r.stderr.strip()[-160:])
    if what == "abstract":   # the X server's second door, which is no file
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(2)
        try:
            s.connect("\0/tmp/.X11-unix/X" + sys.argv[3])
            return print("yes")
        except OSError as e:
            return print("no", e)
    if what == "scoped":   # Landlock's rule against sockets that are no files, then the command (Linux 6.12 and later)
        import ctypes
        c = ctypes.CDLL(None, use_errno=True)
        c.syscall.restype = ctypes.c_long
        rules = (ctypes.c_uint64 * 3)(0, 0, 1)
        fd = c.syscall(444, ctypes.byref(rules), ctypes.c_size_t(24), 0)
        if fd < 0 or c.prctl(38, 1, 0, 0, 0) or c.syscall(446, fd, 0):
            return print(f"error: this kernel ({os.uname().release}) does not have it: {os.strerror(ctypes.get_errno())}")
        os.execvp(sys.argv[3], sys.argv[3:])
    from Xlib import X, XK, display
    from Xlib.ext import xtest
    d = display.Display()
    root = d.screen().root
    ids = root.get_full_property(d.intern_atom("_NET_CLIENT_LIST"), X.AnyPropertyType).value
    windows = {d.create_resource_object("window", i).get_wm_name(): i for i in ids}
    w = d.create_resource_object("window", windows["Desk test gtk3"])
    at, size = w.translate_coords(root, 0, 0), w.get_geometry()
    x, y = -at.x, -at.y
    if what == "look":
        raw = w.get_image(0, 0, size.width, size.height, X.ZPixmap, 0xffffffff).data
        purple = sum(raw[i:i + 3] == b"\xff\x00\xff" for i in range(0, len(raw), 4))
        return print("yes", f"titles {sorted(windows)}, a picture of {size.width}x{size.height} with {purple} pixels of its own colour")
    # a click into its name field, then a key, as if the user did it
    field = int(sys.argv[3])
    xtest.fake_input(d, X.MotionNotify, x=x + size.width // 2, y=y + field)
    for kind in (X.ButtonPress, X.ButtonRelease):
        xtest.fake_input(d, kind, 1)
    d.sync()
    time.sleep(0.5)
    for kind in (X.KeyPress, X.KeyRelease):
        xtest.fake_input(d, kind, d.keysym_to_keycode(XK.XK_k))
    d.sync()
    print("sent")


if sys.argv[1:2] == ["--inside"]:
    inside(sys.argv[2])
    sys.exit()

from ask import OUT, ask, heading, yes  # noqa: E402
from linux import WORK, Tester  # noqa: E402
from practorum import procs, sandbox  # noqa: E402

RUN, SHOW = f"/run/user/{os.getuid()}", os.environ["DISPLAY"].lstrip(":").split(".")[0]
wt = WORK / "wt"
CHROME = "google-chrome --headless=new --disable-gpu --no-sandbox --no-first-run"


def argv(command: str, way: str) -> list[str]:
    """`command` as a builder runs it: "today" and "token" are the engine's own sandbox; the others put more rules in it."""
    if way == "outside":
        return ["/bin/sh", "-c", command]
    line = ["/bin/sh", "-c", command]
    if way == "scoped":
        line = ["/usr/bin/python3", "-B", f"{HERE}/linux2.py", "--inside", "scoped", *line]
    a = sandbox.wrap(line, [wt], signin=way != "token")
    bus = ["--tmpfs", RUN, "--unsetenv", "DBUS_SESSION_BUS_ADDRESS"]
    x = [*bus, "--tmpfs", "/tmp/.X11-unix", "--unsetenv", "DISPLAY"]
    more = {"today": [], "token": [], "bus": bus, "bus and X": x, "scoped": x, "no net": [*x, "--unshare-net"]}[way]
    i = a.index("--unshare-pid")
    return a[:i] + more + a[i:]


def run(command: str, way: str, seconds: float = 12) -> str:
    """What the command says; with the display's number given to it also where the variable is taken away."""
    log = Path(OUT) / f"try-{way.replace(' ', '-')}-{time.monotonic_ns()}.log"
    with log.open("w") as o:
        p = procs.spawn(argv(command, way), cwd=wt, stdin=subprocess.DEVNULL, stdout=o, stderr=subprocess.STDOUT)
        try:
            p.wait(seconds)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
        procs.untrack(p.pid)
    return " ".join(log.read_text(errors="replace").split())[-330:]


PY = f"DISPLAY=:{SHOW} /usr/bin/python3 -B {HERE}/linux2.py --inside"


def tries(way: str) -> None:
    with Tester(f'{sys.executable} "$PWD/desk-app-gtk.py" 3 &', "none") as app:
        if not app.window("Desk test gtk3"):
            return ask("The test app is there", lambda: "error: no window")
        time.sleep(1.5)

        def key():
            said = run(f"{PY} key 85", way)
            time.sleep(0.5)
            return yes("text Report name=k" in app.words(), f"{said[-160:]}; the test app said: {app.words()[-120:]}")

        def press():
            said = run(f"/usr/bin/python3 -B {HERE}/linux.py --tree 'Desk test gtk3'", way)
            time.sleep(0.5)
            return yes("pressed name=Count" in app.words(), f"{said[-200:]}; the test app said: {app.words()[-60:]}")

        def bus():
            mark = Path.home() / f"outside-{time.monotonic_ns()}"   # a place the sandbox does not let it write
            said = run(f"{PY} bus {mark}", way)
            there = mark.exists()
            mark.unlink(missing_ok=True)
            return yes(there, said)

        ask("It reads the titles and the picture of the test app's window (X)", lambda: (lambda x: yes(x.startswith("yes"), x))(run(f"{PY} look", way)))
        ask("It clicks and types into the test app (XTest)", key)
        ask("It presses a button of the test app (accessibility bus)", press)
        ask("It starts a program outside the sandbox (session bus)", bus)
        ask("The X server's door that is no file (abstract socket) is open", lambda: (lambda x: yes(x.startswith("yes"), x))(run(f"{PY} abstract {SHOW}", way)))


def works(way: str) -> None:
    (wt / "page.html").write_text("<title>Page</title><h1>Hello</h1>")
    shot = wt / "shot.png"

    def headless():
        shot.unlink(missing_ok=True)
        said = run(f'XDG_CONFIG_HOME="$PWD/profile" BREAKPAD_DUMP_LOCATION="$PWD/profile" {CHROME} --user-data-dir="$PWD/profile" --screenshot="$PWD/shot.png" "file://$PWD/page.html"', way, 18)
        return yes(shot.exists() and shot.stat().st_size > 1000, said[-120:])

    def headed(command: str):
        def f():
            said = run(f"{command} {sys.executable} $PWD/desk-app-gtk.py 3 & sleep 6; kill %1 2>/dev/null; echo over", way)
            return yes("rror" not in said and "cannot" not in said, said[-200:])
        return f

    ask("A headless browser takes a picture of a page", headless)
    ask("A program with a window starts on the user's screen", headed(""))
    ask("A program with a window starts on a screen of its own (xvfb-run)", headed("xvfb-run -a"))
    ask("The network is there", lambda: (lambda x: yes("200" in x, x))(run("curl -sS -o /dev/null -m 8 -w '%{http_code}' https://github.com", way)))
    ask("The first agent program starts and answers", lambda: (lambda x: yes("ended 0" in x, x))(run("claude mcp list; echo ended $?", way, 18)))


if __name__ == "__main__":
    wt.mkdir(exist_ok=True)
    for way, words in (("outside", "no sandbox, for comparison"), ("today", "a builder as a run starts it today, agent with its own sign-in"),
                       ("token", "a builder today, agent with a token or a model source; also checks and services"),
                       ("bus", "today's sandbox and the session's folder closed (the rule of a run with a hidden secret)")):
        heading(f"Linux, what it reaches: {words}")
        tries(way)
    rule = Path("/etc/X11/Xsession.d/35x11-common_xhost-local")
    heading("Linux: the X server lets every program of the user in")
    ask("This system has a start file that does it", lambda: yes(rule.exists(), rule.read_text()[-160:] if rule.exists() else ""))
    subprocess.run(["xhost", f"+si:localuser:{os.environ.get('USER') or os.getlogin()}"], capture_output=True)
    for way, words in (("token", "the same, where the desktop lets every program of the user in (xhost, as Debian and Ubuntu set it)"),
                       ("bus", "the session's folder closed, same xhost"),
                       ("bus and X", "and the X server's folder closed too, same xhost"),
                       ("scoped", "and sockets that are no files closed by Landlock, same xhost"),
                       ("no net", "and a network of its own (none) instead of Landlock, same xhost")):
        heading(f"Linux, what it reaches: {words}")
        tries(way)
    for way in ("today", "bus", "bus and X", "scoped", "no net"):
        heading(f"Linux, what still works: {way}")
        works(way)
