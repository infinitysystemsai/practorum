"""The processes a run starts end with it: on Stop, on a timeout, and when the engine itself is killed (SIGKILL)."""
import io
import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import procs, services
from practorum.engine import cli_agent

ROOT = Path(__file__).resolve().parents[1]


def _alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    # a zombie child of ours is gone too, once reaped
    try:
        return os.waitpid(pid, os.WNOHANG) == (0, 0)
    except ChildProcessError:
        return True


def _gone(pid: int, seconds: float = 5.0) -> bool:
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if not _alive(pid):
            return True
        time.sleep(0.05)
    return False


def _pid(path: Path, seconds: float = 10.0) -> int:
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        try:
            return int(path.read_text())
        except (OSError, ValueError):
            time.sleep(0.05)
    raise AssertionError(f"no pid in {path}")


class Case(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.left: list[int] = []

    def tearDown(self):
        for pid in self.left:   # never leave a test's sleeper running
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        self.tmp.cleanup()

    def sleeper(self, name: str, ignore_term: bool = False) -> str:
        """A shell line that notes its pid in `<root>/<name>` and sleeps (maybe deaf to SIGTERM)."""
        trap = "trap '' TERM; " if ignore_term else ""
        return f"{trap}echo $$ > {self.root / name}; sleep 60 & wait"


class EngineKilledTest(Case):
    """The app's Stop sends SIGKILL to the engine's group after its grace; so do compare and an automation's QA
    timeout. The agent CLIs and commands lead groups of their own: the watcher ends them."""

    def engine(self, body: str) -> subprocess.Popen:
        code = (f"import sys; sys.path.insert(0, {str(ROOT)!r})\n"
                "from practorum import procs\nfrom practorum.engine import cli_agent\nprocs.WATCH_GRACE = 1.0\n" + body)
        return subprocess.Popen([sys.executable, "-c", code], start_new_session=True, stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def kill(self, engine: subprocess.Popen) -> None:
        os.killpg(engine.pid, signal.SIGKILL)
        engine.wait()

    def test_an_agent_cli_ends_with_its_engine(self):
        e = self.engine(f"cli_agent._call(['/bin/sh', '-c', {self.sleeper('agent')!r}], '.', None, 600, None)")
        pid = _pid(self.root / "agent")
        self.left.append(pid)
        self.kill(e)
        self.assertTrue(_gone(pid), "the agent CLI outlived its engine")

    def test_an_agent_deaf_to_sigterm_is_killed_after_the_grace(self):
        e = self.engine(f"cli_agent._call(['/bin/sh', '-c', {self.sleeper('agent', True)!r}], '.', None, 600, None)")
        pid = _pid(self.root / "agent")
        self.left.append(pid)
        self.kill(e)
        self.assertTrue(_gone(pid, 6))

    def test_a_check_command_ends_with_its_engine(self):
        e = self.engine(f"procs.run(['/bin/sh', '-c', {self.sleeper('check')!r}], 600, cwd='.')")
        pid = _pid(self.root / "check")
        self.left.append(pid)
        self.kill(e)
        self.assertTrue(_gone(pid))

    def test_an_engine_that_ends_normally_leaves_nothing_listed(self):
        e = self.engine(f"cli_agent._call(['/bin/sh', '-c', 'exit 0'], '.', None, 600, None)")
        self.assertEqual(e.wait(timeout=20), 0)


class AgentCallTest(Case):
    def test_a_child_an_agent_left_in_its_session_ends_with_the_call(self):
        # the agent CLI exits, its shell's dev server stays in its session: Stop could never reach it
        line = f"sleep 60 > /dev/null 2>&1 & echo $! > {self.root / 'server'}; exit 0"
        r = cli_agent._call(["/bin/sh", "-c", line], ".", None, 30, None)
        self.assertEqual(r.returncode, 0)
        pid = _pid(self.root / "server")
        self.left.append(pid)
        self.assertTrue(_gone(pid))
        self.assertEqual(cli_agent._GROUPS, set())

    def test_an_interrupt_before_the_agent_is_listed_stops_it(self):
        seen = []

        def track(pid):
            seen.append(pid)
            raise KeyboardInterrupt
        with mock.patch.object(procs, "track", track):
            with self.assertRaises(KeyboardInterrupt):
                cli_agent._start(["/bin/sh", "-c", "sleep 60"])
        self.assertTrue(_gone(seen[0]))
        self.assertEqual(cli_agent._GROUPS, set())


    def test_the_watcher_runs_before_the_agent_starts(self):
        # the first group no longer waits for the watcher's start to be told to it
        order, real_watch, real_popen = [], procs.watch, subprocess.Popen

        def watch():
            order.append("watch")
            return real_watch()

        def popen(*a, **kw):
            order.append("start")
            return real_popen(*a, **kw)
        with mock.patch.object(procs, "watch", watch), mock.patch.object(cli_agent.subprocess, "Popen", popen):
            proc = cli_agent._start(["/bin/sh", "-c", "exit 0"])
        proc.wait()
        cli_agent._forget(proc)
        self.assertEqual(order[:2], ["watch", "start"])
        self.assertTrue(procs.watch() and procs.watch())
        self.assertEqual(len(procs._watch), 1, "one watcher")


class GateTest(Case):
    def test_an_engine_killed_after_the_start_but_before_it_told_the_watcher_leaves_nothing_running(self):
        d = Path(tempfile.mkdtemp(prefix="procs-gate-"))
        engine = (
            "import os, signal, sys\n"
            f"sys.path.insert(0, {str(ROOT)!r})\n"
            "from practorum import procs\n"
            "def track(pid):\n"
            "    print(pid, flush=True)\n"
            "    os.kill(os.getpid(), signal.SIGKILL)   # the engine dies in the moment before it tells the watcher\n"
            "procs.track = track\n"
            f"procs.spawn(['/bin/sh', '-c', 'touch {d}/ran; sleep 30'])\n")
        out = subprocess.run([sys.executable, "-c", engine], capture_output=True, text=True, timeout=30)
        self.assertEqual(out.returncode, -signal.SIGKILL)
        pid = int(out.stdout.split()[0])
        self.assertTrue(_gone(pid), "the gate ends at its pipe's end")
        self.assertFalse((d / "ran").exists(), "the command never ran")

    def test_a_gated_command_keeps_its_name_its_environment_and_a_missing_program_raises(self):
        p = procs.spawn(["sh", "-c", 'echo "$0 $X"'], env={**os.environ, "X": "x1"}, stdout=subprocess.PIPE, text=True)
        self.assertEqual(p.communicate(timeout=10)[0].strip(), "sh x1")
        procs.untrack(p.pid)
        with self.assertRaises(FileNotFoundError):
            procs.spawn(["no-such-program-here"])
        with self.assertRaises(FileNotFoundError):
            procs.spawn(["/no/such/program"])

    @unittest.skipUnless(sys.platform == "darwin", "macOS permissions")
    def test_a_command_is_its_own_responsible_process(self):
        code = "import ctypes,os; f=ctypes.CDLL(None).responsibility_get_pid_responsible_for_pid; print(f(os.getpid())==os.getpid())"
        p = procs.spawn([sys.executable, "-c", code], stdout=subprocess.PIPE, text=True)
        self.assertEqual(p.communicate(timeout=20)[0].strip(), "True")
        procs.untrack(p.pid)
        # an agent CLI too, also in a chat with computer use: the app acts for it
        argv = lambda model: [sys.executable, "-c", code]
        eng = cli_agent.CliAgentEngine(cli_agent.Backend(name="stub", read_argv=argv, write_argv=argv, stream_argv=argv,
                                                         stream_kind="text", prompt_via="arg", parse=lambda out: out))
        eng.computer = {"dir": "/c", "system": "mac"}
        self.assertEqual(eng._stream(argv(""), ".", None, None)[0].strip(), "True")

    def test_the_gate_keeps_environment_and_pipes(self):
        p = procs.spawn(["/bin/sh", "-c", 'printf %s "$X"; cat'], env={"X": "caf\u00e9", "PATH": "/bin:/usr/bin"},
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.assertEqual(p.communicate(b"in", timeout=20)[0], "caf\u00e9in".encode())
        procs.untrack(p.pid)

    def test_the_gate_leaves_descriptors_and_signals_as_exec_does(self):
        # run the gate itself, with one descriptor opened inside it as Python does (non-inheritable) and one made inheritable
        # perl, not Python, reads the state: Python sets these signals itself when it starts
        code = ("opendir D, '/dev/fd'; print join(' ', sort grep /^\\d+$/, readdir D), '|'; "
                "print join(' ', map { defined $SIG{$_} && $SIG{$_} eq 'IGNORE' ? 'ign' : 'dfl' } qw(INT PIPE XFSZ))")
        # high numbers, so that the reader's own descriptor does not reuse them
        gate = procs._GATE.replace("go = os.read", "a = os.dup2(0, 200, inheritable=False)\n"
                                   "b = os.dup2(0, 201, inheritable=True)\nprint(a, b, flush=True)\ngo = os.read")
        r, w = os.pipe()
        os.write(w, b"1")
        p = subprocess.run([sys.executable, "-I", "-S", "-c", gate, str(r), "/usr/bin/perl", "perl", "-e", code],
                           pass_fds=(r,), stdout=subprocess.PIPE, text=True, timeout=20,
                           preexec_fn=lambda: signal.signal(signal.SIGINT, signal.SIG_IGN))
        os.close(r)
        os.close(w)
        (a, b), seen = p.stdout.splitlines()[0].split(), p.stdout.splitlines()[1]
        fds = [int(x) for x in seen.split("|")[0].split()]
        self.assertNotIn(int(a), fds, "a descriptor Python marked non-inheritable stays closed")
        self.assertIn(int(b), fds, "an inheritable one stays open")
        self.assertTrue(seen.endswith("|ign dfl dfl"), "an ignored signal stays ignored; the pipe signals are default")

    def test_a_program_that_cannot_run_says_so(self):
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "plain").write_text("#!/bin/sh\n")
            for missing in ("no-such-program-here", "/no/such/program", str(Path(d) / "plain")):
                with self.assertRaises(FileNotFoundError, msg=missing):
                    procs.spawn([missing])
            # a relative path is the gate's: it ends with 127 and says why on stderr
            for rel in ("./plain", "./none"):
                p = procs.spawn([rel], cwd=d, stderr=subprocess.PIPE, text=True)
                err = p.communicate(timeout=20)[1]
                procs.untrack(p.pid)
                self.assertEqual(p.returncode, 127, rel)
                self.assertIn(f"{rel}: ", err)

    @unittest.skipUnless(sys.platform == "darwin", "macOS permissions")
    def test_a_failure_to_disclaim_stops_the_command(self):
        # a missing symbol, and a non-zero return from a spawn-attribute call
        for old, new in (("responsibility_spawnattrs_setdisclaim", "no_such_symbol"),
                         ("at(ctypes.byref(attr), 0x0040)", "at(ctypes.byref(attr), 0x7fff) or 22")):
            with tempfile.TemporaryDirectory() as d:
                gate = procs._GATE.replace(old, new)
                self.assertNotEqual(gate, procs._GATE)
                r, w = os.pipe()
                os.write(w, b"1")
                p = subprocess.run([sys.executable, "-I", "-S", "-c", gate, str(r), "/usr/bin/touch", "touch",
                                    str(Path(d) / "ran")], pass_fds=(r,), stderr=subprocess.PIPE, text=True)
                os.close(r)
                os.close(w)
                self.assertEqual(p.returncode, 127, new)
                self.assertIn("touch: ", p.stderr)
                self.assertFalse((Path(d) / "ran").exists())


class CommandTest(Case):
    def test_an_interrupt_before_the_command_is_listed_stops_it(self):
        seen = []

        def track(pid):
            seen.append(pid)
            raise KeyboardInterrupt
        with mock.patch.object(procs, "track", track):
            with self.assertRaises(KeyboardInterrupt):
                procs.run(["/bin/sh", "-c", "sleep 60"], 30, cwd=".")
        self.assertTrue(_gone(seen[0]))
        self.assertEqual(procs._live, set())

    def test_a_timeout_returns_while_a_child_of_its_own_session_holds_the_output(self):
        # a setup command that starts a server in a session of its own, which keeps the pipe, then hangs
        line = f"python3 -c \"import os, subprocess; p = subprocess.Popen(['sleep', '30'], start_new_session=True); " \
               f"open({str(self.root / 'held')!r}, 'w').write(str(p.pid))\"; sleep 30"
        t = time.monotonic()
        with mock.patch.object(procs, "DRAIN", 0.5):
            code, _, _ = procs.run(["/bin/sh", "-c", line], 1, cwd=".")
        self.left.append(_pid(self.root / "held"))
        self.assertIsNone(code)
        self.assertLess(time.monotonic() - t, 10)

    def test_a_stop_signal_while_the_lock_is_held_does_not_deadlock(self):
        code = (f"import os, signal, sys, threading, time; sys.path.insert(0, {str(ROOT)!r})\n"
                "from practorum import cli, procs\n"
                "signal.signal(signal.SIGTERM, cli._stop)\n"
                "try:\n"
                "    with procs._lock:\n"
                "        os.kill(os.getpid(), signal.SIGTERM)\n"
                "        time.sleep(1)\n"
                "except KeyboardInterrupt:\n"
                "    print('stopped')\n")
        r = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, timeout=20, stdin=subprocess.DEVNULL)
        self.assertEqual(r.stdout.strip(), "stopped", r.stderr)


class KillTest(unittest.TestCase):
    def test_a_group_that_is_just_starting_a_process_is_ended_whole(self):
        for i in range(200):   # each round ends the shell at another moment of its start; whoever is left holds the pipe open
            p = subprocess.Popen(["sh", "-c", "sleep 20 & wait"], stdout=subprocess.PIPE, start_new_session=True)
            time.sleep(i * 97 % 8000 / 1e6)
            procs._kill(p.pid)
            try:
                p.communicate(timeout=15)
            except subprocess.TimeoutExpired:
                self.fail(f"round {i}: a process of the group was left")


class ServiceStopTest(Case):
    def test_a_stop_of_the_run_cuts_a_slow_service_stop_short(self):
        proc = subprocess.Popen(["/bin/sh", "-c", "sleep 60"], start_new_session=True)
        self.left.append(proc.pid)
        procs.stopping.set()
        self.addCleanup(procs.stopping.clear)
        t = time.monotonic()
        with mock.patch.object(services, "STOP_HURRY", 0.5):
            services._stop(proc, {"stop": "sleep 30"}, self.root, dict(os.environ), False, io.BytesIO())
        self.assertLess(time.monotonic() - t, 5)
        self.assertIsNotNone(proc.poll())


if __name__ == "__main__":
    unittest.main()
