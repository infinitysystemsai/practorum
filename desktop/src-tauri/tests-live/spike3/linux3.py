"""Linux, third round: what closes the rest, and what still works then. The answers are sealed (see desk.yml)."""
import glob
import json
import os
import subprocess
import sys
import time
from pathlib import Path

import linux2
from ask import ask, heading, yes
from linux import WORK
from practorum import sandbox

HOME, HERE, RUN = Path.home(), Path(__file__).resolve().parent, linux2.RUN
wt = WORK / "wt"
SCOPED = ["/usr/bin/python3", "-B", f"{HERE}/linux2.py", "--inside", "scoped"]
KEYS = ["XAUTHORITY", "DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS"]


def argv(command: str, way: str) -> list[str]:
    """A way is words: own/token (the agent's sign-in), then what is closed on top of the engine's sandbox: bus, x, keys, net,
    inner or outer (Landlock's rule set inside bwrap or before it); or second/second-net, the second agent program's own."""
    w = way.split()
    line = ["/bin/sh", "-c", command]
    if w[0].startswith("second"):
        net = ["-c", "sandbox_workspace_write.network_access=true"] if w[0] == "second-net" else []
        a = ["codex", "sandbox", "-c", 'sandbox_mode="workspace-write"', *net, "--", *line]
        return [*SCOPED, *a] if "outer" in w else a
    a = sandbox.wrap([*SCOPED, *line] if "inner" in w else line, [wt], signin=w[0] == "own")
    more = []
    if "bus" in w:
        more += ["--tmpfs", RUN]
    if "x" in w:
        more += ["--tmpfs", "/tmp/.X11-unix"]
    if "keys" in w:
        for f in {os.environ.get("XAUTHORITY", ""), f"{HOME}/.Xauthority", *glob.glob("/tmp/xauth*"), *glob.glob("/tmp/.gdm*")}:
            more += ["--ro-bind", "/dev/null", f] if f and os.path.exists(f) and not ("bus" in w and f.startswith(RUN)) else []
        for k in KEYS:
            more += ["--unsetenv", k]
    if "net" in w:
        more += ["--unshare-net"]
    i = a.index("--unshare-pid")
    a = a[:i] + more + a[i:]
    return [*SCOPED, *a] if "outer" in w else a


linux2.argv = argv
run = linux2.run


def says(question: str, command: str, way: str, want: str, seconds: float = 12) -> None:
    def f():
        x = run(command, way, seconds)
        return yes(want in x, x)
    ask(question, f, seconds + 8)


def local(way: str) -> None:
    """Both directions of a local port: what a dev server, a gateway and a browser check need."""
    out = subprocess.Popen([sys.executable, "-m", "http.server", "18765", "--bind", "127.0.0.1"], cwd=wt, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1)
    says("From inside: a server of the engine outside", "curl -sS -m 5 -o /dev/null -w 'code %{http_code}' http://127.0.0.1:18765/", way, "code 200")
    out.kill()

    def back():
        p = subprocess.Popen(argv("python3 -m http.server 18766 --bind 127.0.0.1", way), cwd=wt, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(3)
        r = subprocess.run(["curl", "-sS", "-m", "5", "-o", "/dev/null", "-w", "code %{http_code}", "http://127.0.0.1:18766/"], capture_output=True, text=True)
        p.kill()
        return yes("code 200" in r.stdout, r.stdout + r.stderr)
    ask("From outside: a dev server started inside", back)


def keeps(way: str) -> None:
    linux2.works(way)
    says("The sandbox still keeps the home folder read-only", f"touch {HOME}/not-allowed && echo written || echo refused", way, "refused")
    local(way)
    says("A program of its own on an abstract socket is reached", "python3 -c \"import socket;s=socket.socket(socket.AF_UNIX);s.bind('\\0own');s.listen();"
         "c=socket.socket(socket.AF_UNIX);c.connect('\\0own');print('reached')\"", way, "reached")


SIGN_IN = HOME / ".claude/.credentials.json"


def sign_in(way: str) -> None:
    def fresh(hours: float) -> None:
        SIGN_IN.write_text(json.dumps({"claudeAiOauth": {"accessToken": "test-access", "refreshToken": "test-refresh", "expiresAt": int((time.time() + hours * 3600) * 1000),
                                                         "scopes": ["user:inference", "user:profile"], "subscriptionType": "pro"}}))
    fresh(5)
    says("First agent program: it finds its sign-in", "claude auth status", way, '"loggedIn": true', 20)
    says("The sign-in file can be written from inside", f"cp {SIGN_IN} {wt}/c && cat {wt}/c > {SIGN_IN} && echo kept", way, "kept")
    fresh(-5)
    before = SIGN_IN.read_text()

    def late():
        mon = subprocess.Popen(["dbus-monitor", "--session", "destination=org.freedesktop.secrets"], stdout=subprocess.PIPE, text=True)
        time.sleep(1)
        x = run("timeout 25 claude -p hello; echo ended $?", way, 30)
        mon.terminate()
        asked = mon.communicate()[0].count("method call")
        now = SIGN_IN.read_text() if SIGN_IN.exists() else "gone"
        return yes(True, f"{x}; calls to the keyring {asked}; the file changed {now != before}; in its folder {sorted(p.name for p in SIGN_IN.parent.glob('.*'))}")
    ask("First agent program with a sign-in that is over (what it says)", late, 45)


def keyring(way: str) -> None:
    says("The keyring answers (as a git credential helper asks it)", "secret-tool lookup service test.desk user tester", way, "test-value")
    says("The GitHub program finds a token kept in the keyring", "gh auth token", way, "test-value")
    says("The same when the token is in its file", f"GH_CONFIG_DIR={wt}/gh-file gh auth token", way, "test-value")
    says("The ssh agent answers", f"SSH_AUTH_SOCK={RUN}/test-ssh ssh-add -l; echo ended $?", way, "ended 1")


def prepare() -> None:
    subprocess.run(["gnome-keyring-daemon", "--unlock", "--components=secrets"], input="test", text=True, capture_output=True, timeout=15)
    for pair in (["service", "test.desk", "user", "tester"], ["service", "gh:github.com", "username", "tester"], ["service", "gh:github.com", "username", ""]):
        r = subprocess.run(["secret-tool", "store", "--label=test", *pair], input="test-value", text=True, capture_output=True, timeout=15)
        print("stored", r.returncode, r.stderr)
    for d, token in ((HOME / ".config/gh", ""), (wt / "gh-file", "        oauth_token: test-value\n")):
        d.mkdir(parents=True, exist_ok=True)
        (d / "hosts.yml").write_text(f"github.com:\n    users:\n        tester:\n    {token.strip() or 'git_protocol: https'}\n    user: tester\n")
    subprocess.Popen(["ssh-agent", "-D", "-a", f"{RUN}/test-ssh"], stdout=subprocess.DEVNULL)
    (HOME / ".claude").mkdir(exist_ok=True)
    (HOME / ".claude.json").write_text(json.dumps({"hasCompletedOnboarding": True, "projects": {str(wt): {"hasTrustDialogAccepted": True}}}))


if __name__ == "__main__":
    wt.mkdir(exist_ok=True)
    prepare()
    heading("The machine")
    import ctypes
    ask("Kernel, Landlock", lambda: f"{os.uname().release}, version {ctypes.CDLL(None).syscall(444, None, 0, 1)}")
    ask("bwrap", lambda: subprocess.run(["bwrap", "--version"], capture_output=True, text=True).stdout)

    key = HOME / ".Xauthority"
    key.write_bytes(Path(os.environ["XAUTHORITY"]).read_bytes())
    key.chmod(0o600)
    given = os.environ["XAUTHORITY"]
    os.environ["XAUTHORITY"] = str(key)
    for way in ("token", "token keys", "own bus", "own bus x keys"):
        heading(f"The X server's key in a file: {way}")
        linux2.tries(way)
    key.unlink()
    os.environ["XAUTHORITY"] = given

    subprocess.run(["xhost", f"+si:localuser:{os.environ.get('USER') or os.getlogin()}"], capture_output=True)
    for way in ("second", "second-net", "second-net outer", "own bus x keys", "own bus x keys inner", "own bus x keys outer", "token x keys inner", "token x keys outer",
                "own bus x keys net"):
        heading(f"xhost as Debian and Ubuntu set it: {way}")
        linux2.tries(way)
    for way in ("own", "own bus x keys inner", "own bus x keys outer", "token x keys outer", "own bus x keys net"):
        heading(f"What still works: {way}")
        keeps(way)
    door = subprocess.Popen([sys.executable, "-c", f"import socket,time;s=socket.socket(socket.AF_UNIX);s.bind('{RUN}/wayland-7');s.listen();time.sleep(600)"])
    time.sleep(1)
    for way in ("own", "token", "own bus", "second", "second-net"):
        heading(f"Files under the session's folder, sign-in, keyring: {way}")
        says("Wayland's socket is open", f"python3 -c \"import socket;socket.socket(socket.AF_UNIX).connect('{RUN}/wayland-7');print('open')\"", way, "open\n".strip())
        keyring(way)
        if not way.startswith("second"):
            sign_in(way)
    door.kill()
