"""macOS, second round: which rule of the sandbox keeps the window of an app bundle away and what that rule also holds back; the app
bundle started from outside instead; and what leads from a process back to the agent that started it."""
import ctypes
import glob
import json
import os
import re
import signal
import subprocess
import sys
import time
from pathlib import Path

from ask import ask, heading, wait, yes
from mac import APPS, C, WORK, Tester, answers_for, look, processes, program, shows
from practorum import procs, sandbox

NAMES = ("com.apple.coreservices.launchservicesd", "com.apple.lsd.open", "com.apple.lsd.mapdb", "com.apple.lsd.modifydb",
         "com.apple.coreservices.quarantine-resolver", "com.apple.coreservices.appleevents", "com.apple.lsd.xpc")
allow = lambda *names: "(allow mach-lookup " + " ".join(f'(global-name "{n}")' for n in names) + ")\n"


def boxed(pid: int) -> bool:
    return box(pid).startswith("1")


def box(*args) -> str:
    return subprocess.run([WORK / "box", *map(str, args)], capture_output=True, text=True, timeout=5).stdout.strip()


def may_write(pid: int, folder: Path) -> bool:
    return box(pid, "file-write-data", "path", folder / "main.js") == "0 0"


# a name nobody offers, refused in one tester's sandbox only: macOS passes the sandbox on to all it starts, and nobody can leave it
mark_rule = lambda name: f'(deny mach-lookup (global-name "test.desk.mark.{name}"))\n'


def marked(pid: int, name: str) -> bool:
    return box(pid, "mach-lookup", "name", f"test.desk.mark.{name}") == "1 0" and box(pid, "mach-lookup", "name", "test.desk.mark.nobody") == "0 0"


def coalition(pid: int) -> int:
    """The group macOS puts an app in when it starts it; what the app starts stays in it (PROC_PIDCOALITIONINFO)."""
    b = (ctypes.c_uint64 * 5)()
    return b[0] if C.proc_pidinfo(pid, 20, ctypes.c_uint64(0), b, 40) > 0 else 0


def denied(began: float, name: str) -> list[str]:
    log = subprocess.run(["/usr/bin/log", "show", "--style", "compact", "--start", time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(began - 1)),
                          "--predicate", 'eventMessage CONTAINS "deny(" AND eventMessage CONTAINS "' + name + '"'], capture_output=True, text=True, timeout=40).stdout
    return sorted({" ".join(m) for m in re.findall(r"deny\(\d+\) (\S+) (\S+)", log)})


def why(script: str, name: str):
    def f():
        with Tester(script) as t:
            time.sleep(6)
            got = denied(t.began, name)
        return yes(got, "; ".join(x.replace(str(t.wt), "<worktree>").replace(str(Path.home()), "~") for x in got))
    return f


def crash(name: str):
    """The last crash report of that program: why it ended, and the calls on top."""
    def f():
        files = wait(25, lambda: sorted((p for d in (Path.home() / "Library/Logs/DiagnosticReports", Path("/Library/Logs/DiagnosticReports"))
                                         for p in glob.glob(f"{d}/{name}*.ips")), key=os.path.getmtime))
        if not files:
            return "no: no report was written"
        r = json.loads(open(files[-1]).read().split("\n", 1)[1])
        top = next((th for th in r["threads"] if th.get("triggered")), r["threads"][0])
        return yes(True, f"{r.get('termination', {}).get('indicator')}; said: {r.get('asi')}; calls: {[x.get('symbol', '?') for x in top['frames'][:14]]}")
    return f


def with_rules(script: str, rules: str):
    def f():
        with Tester(script, rules=rules) as t:
            return yes(t.windows(7))
    return f


def probes(rules: str) -> None:
    """What a command in the sandbox can do to other programs, with and without the rule. The other app is our own test app."""
    with Tester(APPS["app bundle"], "none", name="other") as other:
        w = other.windows()
        pid = w[0]["pid"] if w else 0

        def say(command: str, seconds: float = 12) -> str:
            with Tester(command + "; echo done", rules=rules) as t:
                wait(seconds, lambda: "done" in t.words())
                return t.words()

        def opens(command: str, path: str):
            def f():
                before = {p for p, v in processes().items() if path in v[1]}
                said = say(command)
                new = [p for p, v in processes().items() if path in v[1] and p not in before and v[1].startswith("/")]
                out = [f"in the sandbox: {boxed(p)}, parent {processes()[p][0]}" for p in new if p in processes()]
                for p in new:
                    try:
                        os.kill(p, signal.SIGKILL)
                    except OSError:
                        pass
                return yes(out, f"{out}; it said: {said[-200:]}")
            return f

        bundle = str(WORK / "other" / "Desk Test.app")
        ask("It starts an app bundle with `open`", opens(f'/usr/bin/open -n "{bundle}"', bundle + "/Contents/MacOS"), 30)
        ask("It starts an app bundle through AppKit (NSWorkspace)", opens(f'"$PWD/probe" open "{bundle}"', bundle + "/Contents/MacOS"), 30)
        ask("It starts an app of the system with `open`", opens("/usr/bin/open -n -a Calculator", "Calculator.app/Contents/MacOS"), 30)
        ask("It opens a web address with `open`", lambda: (lambda x: yes("ended 0" in x, x))(say('/usr/bin/open "http://127.0.0.1:9/"; echo "ended $?"')))
        ask("It sees the running apps", lambda: (lambda x: yes(not x.startswith("0"), x))(say('"$PWD/probe" list; lsappinfo list | grep -c bundleID')))
        for what in ("activate", "hide"):
            ask(f"It can {what} another app", lambda what=what: (lambda x: yes("true" in x, x + f"; in front now: {front()}"))(say(f'"$PWD/probe" {what} {pid}')))
        ask("It sends another app an Apple event (osascript)", lambda: (lambda x: yes("ended 0" in x, x))(
            say('/usr/bin/osascript -e \'tell application id "test.desk.built" to count windows\'; echo "ended $?"')))
        ask("It may use Accessibility on other apps", lambda: (lambda x: yes("true" in x, x))(say('"$PWD/probe" trusted')))
        ask("It asks another app to quit, and that app ends", lambda: (lambda x: yes(pid not in processes(), x))(say(f'"$PWD/probe" quit {pid}; sleep 1')))


def front() -> str:
    return subprocess.run([WORK / "probe", "list"], capture_output=True, text=True).stdout.split("in front: ")[-1].strip()


def family(app: int, wt: Path) -> dict:
    """name -> pid of what Kids.app started"""
    got = {}
    for p, (_, cmd) in processes().items():
        m = re.search(re.escape(str(wt)) + r"/(k-\w+|Desk Test)", cmd)
        if m and not cmd.startswith(("/bin/sh", "sh ", "/usr/bin/open")) and "disclaim.py" not in cmd:
            got["opened" if m[1] == "Desk Test" else m[1]] = p
    return got


def from_outside(way: str):
    """The app bundle of a build, started by a program outside the sandbox."""
    def f():
        with Tester("true", name="kids") as t:   # makes the worktree, and ends all in it
            was, bundle = front(), t.wt / "Kids.app"
            if way == "file":
                p = procs.spawn([str(bundle / "Contents/MacOS/kids"), sys.executable], cwd=t.wt, stdin=subprocess.DEVNULL)
                app = p.pid
            elif way == "sandbox":
                argv = sandbox.wrap([str(bundle / "Contents/MacOS/kids"), sys.executable], [t.wt], launch=True)
                argv[2] += mark_rule("kids")
                app = procs.spawn(argv, cwd=t.wt, stdin=subprocess.DEVNULL).pid
            else:
                said = subprocess.run([WORK / "probe", "open", bundle, sys.executable], capture_output=True, text=True, timeout=15).stdout
                app = int(re.search(r"opened (\d+)", said)[1])
            shown = wait(8, lambda: any(w["pid"] == app and w["shown"] and w["layer"] == 0 for w in look()["windows"]))
            kids = wait(8, lambda: (lambda k: k if len(k) == 5 else None)(family(app, t.wt))) or family(app, t.wt)
            time.sleep(1.5)
            table = processes()
            mine, ours = coalition(app), coalition(os.getpid())
            facts = {k: {"parent": table[p][0] == app, "group": os.getpgid(p) == os.getpgid(app), "responsible": answers_for(p) == app,
                         "coalition": coalition(p) == mine, "mark": marked(p, "kids")} for k, p in kids.items() if p in table}
            end = time.monotonic()
            own = (lambda p: marked(p, "kids")) if way == "sandbox" else (lambda p: coalition(p) == mine) if mine != ours else None
            if own:   # end what belongs to the app, until nothing is left of it
                places = str(t.wt)
                while left := [p for p, v in processes().items() if (places in v[1] or way != "sandbox") and "<defunct>" not in v[1] and own(p)]:
                    for p in left:
                        try:
                            os.kill(p, signal.SIGKILL)
                        except OSError:
                            pass
                    if time.monotonic() - end > 5:
                        break
                    time.sleep(0.05)
            took = time.monotonic() - end
            still = sorted(k for k, p in family(app, t.wt).items())
            t.mine |= set(kids.values()) | {app}
            return yes(shown, f"process known at once: {app}; front before {was}, after {front()}; leads back to the app: {json.dumps(facts)}; "
                              f"a coalition of its own: {mine != ours}; ended: {f'in {took:.2f} s, still there: {still}' if own else 'no way to find all'}")
    return f


def in_its_own(name: str):
    """A sandbox as for a check, with the name, for the built app alone: the tester's own stays as it is."""
    def f():
        wt = Tester("true", "none", name="own")
        wt.end()
        with Tester("", "none", name="own", argv=sandbox.wrap(["/bin/sh", "-c", APPS[name] + " sleep 60"], [wt.wt], launch=True)) as t:
            w = t.windows()
            return yes(w, t.words() if not w else "")
    return f


def chain(how: str):
    """What leads from a program back to the tester: while it runs, and after it ended."""
    def f():
        home = WORK / f"home-{how}"
        home.mkdir(exist_ok=True)
        env = {**os.environ, "CLAUDE_CONFIG_DIR": str(home), "CODEX_HOME": str(home)}
        wt = Tester("true", name="chain-" + how)
        wt.end()
        wt = wt.wt
        start = ["/bin/sh", str(wt / "start.sh")]
        if how == "first":   # its command that lists tool servers starts each one, with no sign-in
            subprocess.run(["claude", "mcp", "add", "--scope", "user", "started", "--", *start], env=env, cwd=wt, capture_output=True, text=True, timeout=30)
            own = home / ".claude.json"   # its own settings, in a folder of this test: the folder is trusted
            own.write_text(json.dumps({**json.loads(own.read_text()), "projects": {str(wt): {"hasTrustDialogAccepted": True}}}))
            argv = sandbox.wrap(["claude", "mcp", "list"], [wt], signin=True)
            argv[2] += mark_rule(how)
        elif how == "second":
            argv = ["codex", "sandbox", "-c", 'sandbox_mode="workspace-write"', "--", *start]
        else:
            argv = sandbox.wrap(start, [wt], signin=True)
            argv[2] += mark_rule(how)
        with Tester("", "none", name="chain-" + how, argv=argv, env=env) as t, Tester("sleep 30", name="chain-other") as other:
            names = lambda: {m[1]: p for p, (_, c) in processes().items() if (m := re.match(re.escape(str(t.wt)) + r"/k-(\w+)$", c))}
            kids = wait(25, lambda: (lambda k: k if len(k) == 4 else None)(names())) or names()
            time.sleep(1.5)
            me = Path(program(t.p.pid)).name

            def line(p):
                table, who = processes(), answers_for(p)
                up, x = [], p
                while x in table and x > 1:
                    x = table[x][0]
                    up.append(x)
                return {"responsible": "tester" if who == t.p.pid else "itself" if who == p else Path(program(who)).name or who,
                        "by parents": t.p.pid in up, "sandbox": boxed(p), "may write this worktree": may_write(p, t.wt), "another": may_write(p, other.wt),
                        "mark": marked(p, how), "another's mark": marked(p, "other")}
            first = {k: line(p) for k, p in kids.items()}
            t.p.kill()
            t.p.wait()
            time.sleep(1)
            then = {k: line(p) if p in processes() else "ended" for k, p in kids.items()}
            t.mine |= set(kids.values())
            return yes(len(kids) == 4, f"the tester is `{me}`, {t.p.pid}; {json.dumps(first)}; after it was killed: {json.dumps(then)}" + ("" if kids else t.words()))
    return f


def mark():
    """The sandbox as the mark: a program outside, and one in the same folder started outside, do not have it."""
    with Tester(APPS["bare program"], "none") as out, Tester(APPS["bare program"]) as in_:
        a, b = out.windows(), in_.windows()
        pids = [next(p for p in t.family() if program(p).endswith("/bare") and t.p.pid == processes()[p][0]) for t in (out, in_)]
        got = [(boxed(p), may_write(p, in_.wt)) for p in pids]
        raw = [box(p, "file-write-data", "path", in_.wt / "main.js") for p in pids]
        return yes(a and b and got == [(False, True), (True, True)], f"(in a sandbox, may write the worktree): started outside {got[0]}, by the tester {got[1]}; raw {raw}")


heading("macOS: what keeps the window away")
for name, process in (("app bundle", "desk-app"), ("bare program", "bare"), ("Python window", "Python"), ("Electron from node_modules", "Electron")):
    ask(f"{name}: what the sandbox refused", why(APPS[name], process), 60)
ask("app bundle: the crash report", crash("desk-app"), 30)
ask("Python window: the crash report", crash("Python"), 30)
for n in NAMES:
    ask(f"app bundle, with only {n} allowed: a window", with_rules(APPS["app bundle"], allow(n)))
ask("bare program in the second agent program's sandbox: what was refused", lambda: (lambda t: (time.sleep(6), denied(t.began, "bare"), t.end())[1])(
    Tester(APPS["bare program"], "second")), 60)
for words, rules in (("as it is today", ""), ("with launchservicesd allowed", allow(NAMES[0]))):
    heading(f"macOS: what a command in the sandbox can do to other programs, {words}")
    probes(rules)
heading("macOS: the app bundle started from outside the sandbox")
ask("Started by its program file, no sandbox", from_outside("file"), 45)
ask("Started through the system (NSWorkspace, not in front), no sandbox", from_outside("system"), 45)
ask("Started by its program file, in a sandbox of its own with the launchservicesd name", from_outside("sandbox"), 60)
for name in APPS:
    ask(f"{name}, started so: a window", in_its_own(name))
heading("macOS: the way back to the tester")
ask("The sandbox itself as the mark", mark, 40)
for how, words in (("sh", "a shell as the tester"), ("first", "the first agent program as the tester"), ("second", "the second agent program as the tester")):
    ask(words, chain(how), 60)
