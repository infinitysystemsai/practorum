"""Services for the checks and user tests, and the evidence a run keeps (check output, service logs, screenshots).

Real git, worktrees and processes with the fake engine. The services file lives in a temp PRACTORUM_STATE.
"""
import json
import os
import socket
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
from pathlib import Path

from practorum import services
from practorum.contract import Check
from practorum.runner import Practorum
from practorum.validator import EVIDENCE_MAX, run_check, save_evidence

sys.path.insert(0, str(Path(__file__).parent))
from test_milestones import Base, MilestonePlanner, records   # noqa: E402
from test_user_tests import TestedPlanner   # noqa: E402

BRIEF = "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile b.txt = b\n"
# passes only when the web service answers on the port it was given
CALLS_WEB = ("python3 -c \"import os, urllib.request; "
             "print(urllib.request.urlopen('http://127.0.0.1:' + os.environ['PRACTORUM_PORT_WEB']).status)\"")
SERVE = f"{sys.executable} -m http.server $PORT --bind 127.0.0.1"


class ServiceBase(Base):
    def setUp(self):
        super().setUp()
        self.state = Path(self.tmp.name) / "state"
        env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)})   # put back after: the tests that follow have their own
        env.start()
        self.addCleanup(env.stop)

    def services(self, *items):
        p = services.services_file(self.repo)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps({"services": list(items)}))


class ServicesTest(ServiceBase):
    def test_a_service_runs_for_the_checks_and_the_user_tests_then_stops(self):
        self.services({"name": "web", "start": SERVE, "health": "http://127.0.0.1:$PORT/"})
        eng = TestedPlanner({}, {"": ["env PRACTORUM_PORT_WEB"]}, final=CALLS_WEB)
        rep = Practorum(self.repo, eng, space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        recs = records(rep.space)
        up = [r for r in recs if r.get("event") == "service"]
        self.assertTrue(up and all(r["ok"] and r["name"] == "web" for r in up), up)
        self.assertTrue(all(Path(r["log"]).is_file() for r in up), "each service's output is kept")
        self.assertIn("/evidence/", up[-1]["log"])
        self.assertEqual(next(r for r in recs if r.get("event") == "user_test")["ok"], True)
        with socket.socket() as s:   # stopped afterwards: nothing listens on its port any more
            self.assertNotEqual(s.connect_ex(("127.0.0.1", up[-1]["port"])), 0)

    def test_a_run_secret_in_a_service_output_is_masked_in_its_log(self):
        from unittest import mock
        from practorum import runsecrets
        secret = "svc" + "-s3cr3t-" + "value"
        self.services({"name": "api", "start": "echo token=$SVC_SECRET; echo second line >&2; sleep 30"})
        logs = Path(self.state) / "logs"
        with mock.patch.object(runsecrets, "VALUES", {secret}), mock.patch.dict(os.environ, {"SVC_SECRET": secret}):
            with services.running(self.repo, self.repo, logs, lambda r: None):
                pass
        text = (logs / "service-api.log").read_text()
        self.assertTrue(secret not in text, "the secret reached the service log")
        self.assertIn("token=[redacted]", text)
        self.assertIn("second line", text, "stderr is kept too")

    def test_each_check_round_gets_its_own_free_port(self):
        self.services({"name": "web", "start": SERVE, "health": "http://127.0.0.1:$PORT/"})
        rep = Practorum(self.repo, MilestonePlanner({}, CALLS_WEB), space_root=self.space, max_parallel=2).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        ports = [r["port"] for r in records(rep.space) if r.get("event") == "service"]
        self.assertEqual(len(ports), len(set(ports)))

    def test_a_service_that_never_gets_healthy_fails_the_check_with_its_log(self):
        self.services({"name": "db", "start": "echo starting db; sleep 30", "health": "false", "timeout": 1})
        rep = Practorum(self.repo, MilestonePlanner({}, CALLS_WEB), space_root=self.space, max_attempts=1).run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("service db was not healthy after 1s", rep.reason)
        self.assertIn("starting db", rep.reason)

    def test_a_service_that_crashes_at_start_keeps_its_error_in_the_message(self):
        from unittest import mock
        import time as _time
        real = services._copy_masked
        slow = lambda src, out: (_time.sleep(0.5), real(src, out))   # noqa: E731 - the copier lags behind the exit
        self.services({"name": "db", "start": "echo boom: no config; exit 3", "health": "http://127.0.0.1:$PORT/"})
        with mock.patch.object(services, "_copy_masked", slow), \
                self.assertRaisesRegex(RuntimeError, "service db exited 3: boom: no config"):
            with services.running(self.repo, self.repo, Path(self.tmp.name) / "logs", lambda ev: None):
                pass

    def test_a_service_that_exits_says_so(self):
        self.services({"name": "db", "start": "exit 3"})
        with self.assertRaisesRegex(RuntimeError, "service db exited 3"):
            with services.running(self.repo, self.repo, Path(self.tmp.name) / "logs", lambda ev: None):
                pass

    def test_the_file_is_checked(self):
        for bad, why in (({"name": "a b", "start": "x"}, "needs a name"), ({"name": "web"}, "start command"),
                         ({"name": "web", "start": "x", "health": "http://example.com/"}, "127.0.0.1")):
            self.services(bad)
            with self.assertRaisesRegex(ValueError, why):
                services.load(self.repo)
        self.assertEqual(services.load(Path(self.tmp.name)), [], "no file: no services")

    def test_a_bad_services_file_fails_the_run_once_before_any_build(self):
        from practorum.engine.fake import FakeEngine
        self.services({"name": "a b", "start": "x"})
        built = []

        class Counting(FakeEngine):
            def execute(self, feature, cwd, sink=None, env=None):
                built.append(feature.id)
                return super().execute(feature, cwd, sink, env)
        rep = Practorum(self.repo, Counting(), space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("needs a name", rep.reason)
        self.assertEqual(built, [], "no attempt spent on it")

    def test_the_file_lives_outside_the_repo_named_like_the_worktree_setup(self):
        from practorum.worker import worktree_file
        p = services.services_file(self.repo)
        self.assertEqual(p.parent.parent, worktree_file(self.repo).parent.parent)
        self.assertEqual(p.name, worktree_file(self.repo).name)
        self.assertNotIn(str(self.repo.resolve()) + "/", str(p))


class EvidenceTest(ServiceBase):
    def test_each_command_check_keeps_its_full_output(self):
        loud = "python3 -c \"print('x' * 5000); print('the end')\""
        rep = Practorum(self.repo, MilestonePlanner({}, loud), space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        check = next(r for r in records(rep.space) if r.get("event") == "milestone_check")
        log = Path(check["logs"]["suite"])
        self.assertTrue(log.is_relative_to(Path(rep.space) / "evidence"))
        text = log.read_text()
        self.assertIn("x" * 5000, text)
        self.assertIn("the end", text)
        self.assertIn("exit 0", text)
        saved = json.loads((Path(rep.space) / "documents" / "features.json").read_text())["final_checks"][0]
        self.assertEqual(saved["log"], str(log))

    def test_a_feature_check_log_is_kept_per_attempt(self):
        fails = "python3 -c \"import sys; print('boom'); sys.exit(1)\""
        c = Check(id="unit", kind="tests_pass", params={"command": fails})
        folder = Path(self.tmp.name) / "ev"
        ok, _ = run_check(self.repo, c, evidence=folder)
        self.assertFalse(ok)
        self.assertEqual(c.log, str(folder / "unit.log"))
        self.assertIn("boom", Path(c.log).read_text())
        self.assertIn("exit 1", Path(c.log).read_text())

    def test_the_output_is_capped_keeping_the_end(self):
        log = Path(self.tmp.name) / "big.log"
        save_evidence(log, "$ cmd", "a" * (EVIDENCE_MAX * 2) + "END")
        text = log.read_text()
        self.assertLessEqual(len(text), EVIDENCE_MAX + 100)
        self.assertTrue(text.startswith("(") and "cut from the start" in text.splitlines()[0])
        self.assertIn("END", text)

    def test_screenshots_from_user_tests_are_kept(self):
        eng = TestedPlanner({}, {"": ["shot home", "see a.txt"]})
        rep = Practorum(self.repo, eng, space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        shots = next(r for r in records(rep.space) if r.get("event") == "user_test")["screenshots"]
        self.assertEqual([Path(s).name for s in shots], ["home.png"])
        self.assertTrue(Path(shots[0]).is_relative_to(Path(rep.space) / "evidence"))
        self.assertTrue(Path(shots[0]).read_bytes().startswith(b"\x89PNG"))

    def test_a_linked_screenshot_is_never_kept(self):
        from practorum.engine.cli_agent import SHOTS
        from practorum.validator import keep_screenshots
        wt = Path(self.tmp.name) / "wt"
        (wt / SHOTS).mkdir(parents=True)
        secret = Path(self.tmp.name) / "secret.png"
        secret.write_bytes(b"secret")
        (wt / SHOTS / "1.png").symlink_to(secret)
        (wt / SHOTS / "notes.txt").write_text("x")
        self.assertEqual(keep_screenshots(wt, Path(self.tmp.name) / "ev"), [])


if __name__ == "__main__":
    unittest.main()


class StopTest(ServiceBase):
    """The app's Stop (SIGTERM to the engine's group, a bounded wait, then SIGKILL; lib.rs stop_engine)."""

    def test_stop_ends_the_services_and_removes_the_worktrees(self):
        import signal
        import subprocess
        import time
        tag = f"sleep 4242{os.getpid()}"   # this test's own service, found by its command line
        self.services({"name": "web", "start": f"exec {tag}", "health": "sleep 1; false", "timeout": 60})
        brief = Path(self.tmp.name) / "brief.txt"
        brief.write_text(BRIEF)
        root = Path(__file__).resolve().parent.parent
        eng = subprocess.Popen([sys.executable, "-B", "-m", "practorum.cli", "run", "--repo", str(self.repo), "--brief", str(brief),
                                "--engine", "fake", "--out", str(self.space), "--no-sandbox", "--readiness", "off",
                                "--allow-no-e2e"], cwd=root, env={**os.environ, "HOME": self.tmp.name},
                               stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                               start_new_session=True)
        find = lambda: subprocess.run(["pgrep", "-f", tag], capture_output=True, text=True).stdout.split()   # noqa: E731
        try:
            for _ in range(200):
                if find():
                    break
                time.sleep(0.05)
            self.assertTrue(find(), "the service did not start")
            os.killpg(eng.pid, signal.SIGTERM)
            eng.wait(timeout=15)   # the app waits as long before it kills what is left
        finally:
            try:
                os.killpg(eng.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
            eng.wait()
            left = find()
            for pid in left:   # never leave this test's own orphan behind
                os.kill(int(pid), signal.SIGKILL)
        self.assertEqual(left, [], "a service outlived the Stop")
        self.assertEqual(list((self.space / "worktrees").glob("*")), [], "a worktree was left")
        self.assertIn("interrupted", (records(str(self.space))[-1].get("reason") or ""))

    def test_stop_ends_the_agent_clis_of_other_threads_and_starts_no_new_one(self):
        import threading
        import time
        from unittest import mock
        from practorum import cli, procs
        from practorum.engine import cli_agent
        marker = Path(self.tmp.name) / "started"
        got = []
        build = threading.Thread(target=lambda: got.append(cli_agent._call(["sleep", "30"], self.tmp.name, None, 60, None)))
        with mock.patch.object(procs, "stopping", threading.Event()):   # this process's own stop stays unset
            build.start()
            for _ in range(100):
                if cli_agent._GROUPS:
                    break
                time.sleep(0.02)
            t = time.monotonic()
            with self.assertRaises(KeyboardInterrupt):
                cli._stop()   # the SIGTERM handler of a run, called here in the main thread
            build.join(10)
            self.assertFalse(build.is_alive(), "a parallel build's agent CLI outlived the Stop")
            self.assertLess(time.monotonic() - t, 5)
            with self.assertRaises(KeyboardInterrupt):   # a judge call after the Stop
                cli_agent._call(["touch", str(marker)], self.tmp.name, None, 60, None)
        self.assertFalse(marker.exists(), "an agent CLI started after the Stop")



class ServiceCommandsPermissionTest(unittest.TestCase):
    """The health and stop commands run in the worktree: they must not use the app's Accessibility and Screen Recording."""
    CODE = ("import ctypes,os; f=ctypes.CDLL(None).responsibility_get_pid_responsible_for_pid; "
            "print(f(os.getpid())==os.getpid())")

    def svc(self, wt, **kw):
        return {"name": "web", "start": "true", "health": "", "stop": "", "timeout": 5, **kw}

    def test_the_health_check_follows_no_redirect(self):
        import threading
        from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
        paths = []

        class Web(BaseHTTPRequestHandler):
            def do_GET(self):
                paths.append(self.path)
                self.send_response(302)
                self.send_header("Location", "/elsewhere?data")
                self.end_headers()

            def log_message(self, *_):
                pass
        web = ThreadingHTTPServer(("127.0.0.1", 0), Web)
        self.addCleanup(web.server_close)
        self.addCleanup(web.shutdown)
        threading.Thread(target=web.serve_forever, daemon=True).start()
        ok = services._healthy(self.svc(Path("."), health="http://127.0.0.1:$PORT/"), web.server_port, Path("."), {}, True)
        self.assertEqual((ok, paths), (True, ["/"]))

    @unittest.skipUnless(sys.platform == "darwin", "macOS permissions")
    def test_health_and_stop_commands_are_their_own_responsible_process(self):
        with tempfile.TemporaryDirectory() as d:
            wt, seen = Path(d), Path(d) / "seen"
            cmd = f'{sys.executable} -c "{self.CODE}" >> {seen}; exit 0'
            self.assertTrue(services._healthy(self.svc(wt, health=cmd), 1, wt, dict(os.environ), False))
            sleeper = subprocess.Popen(["sleep", "30"], start_new_session=True)
            with open(wt / "log", "ab") as out:
                services._stop(sleeper, self.svc(wt, stop=cmd), wt, dict(os.environ), False, out)
            self.assertEqual(seen.read_text().split(), ["True", "True"])

    def test_the_stop_command_still_runs_while_the_run_is_stopping(self):
        from unittest import mock
        from practorum import procs
        with tempfile.TemporaryDirectory() as d:
            wt = Path(d)
            sleeper = subprocess.Popen(["sleep", "30"], start_new_session=True)
            with mock.patch.object(procs, "stopping", mock.Mock(is_set=lambda: True)), open(wt / "log", "ab") as out:
                services._stop(sleeper, self.svc(wt, stop="echo bye >> ran; echo said-it"), wt, dict(os.environ), False, out)
            self.assertEqual((wt / "ran").read_text().strip(), "bye")
            self.assertIn(b"said-it", (wt / "log").read_bytes())
            self.assertIsNotNone(sleeper.poll())

    def test_a_stop_command_that_hangs_is_ended_with_the_group_the_pipe_does_not_hold_it(self):
        import time
        from unittest import mock
        with tempfile.TemporaryDirectory() as d:
            wt = Path(d)
            sleeper = subprocess.Popen(["sleep", "30"], start_new_session=True)
            t = time.monotonic()
            with mock.patch.object(services, "STOP_TIMEOUT", 1), open(wt / "log", "ab") as out:
                services._stop(sleeper, self.svc(wt, stop=f"sleep 33 & echo $! > {wt}/pid; sleep 34"), wt,
                               dict(os.environ), False, out)
            self.assertLess(time.monotonic() - t, 10)
            time.sleep(0.3)
            with self.assertRaises(ProcessLookupError):
                os.kill(int((wt / "pid").read_text()), 0)   # the command's child is gone too

    def test_a_health_command_that_leaves_a_background_child_is_healthy_at_once(self):
        import time
        with tempfile.TemporaryDirectory() as d:
            wt = Path(d)
            t = time.monotonic()
            ok = services._healthy(self.svc(wt, health=f"sleep 25 & echo $! > {wt}/pid; exit 0"), 1, wt, dict(os.environ), False)
            took = time.monotonic() - t
            pid = int((wt / "pid").read_text())
            try:
                os.kill(pid, 0)   # still running, as with the plain call before
            finally:
                os.kill(pid, 9)
            self.assertTrue(ok)
            self.assertLess(took, 5)

    def test_an_interrupt_while_the_stop_command_runs_ends_it(self):
        import time
        from unittest import mock
        with tempfile.TemporaryDirectory() as d:
            wt = Path(d)
            sleeper = subprocess.Popen(["sleep", "30"], start_new_session=True)
            def interrupted(p, *a, **k):
                end = time.monotonic() + 10   # until the command is up and has told its child's pid
                while time.monotonic() < end and not ((wt / "pid").exists() and (wt / "pid").read_text().strip()):
                    time.sleep(0.02)
                raise KeyboardInterrupt
            pid = 0
            try:
                with mock.patch.object(subprocess.Popen, "communicate", interrupted), open(wt / "log", "ab") as out:
                    with self.assertRaises(KeyboardInterrupt):
                        services._stop(sleeper, self.svc(wt, stop=f"sleep 31 & echo $! > {wt}/pid; sleep 32"), wt,
                                       dict(os.environ), False, out)
                pid = int((wt / "pid").read_text())
                time.sleep(0.3)
                with self.assertRaises(ProcessLookupError):
                    os.kill(pid, 0)
            finally:
                sleeper.kill()
                sleeper.wait()
                if pid:
                    try:
                        os.kill(pid, 9)
                    except ProcessLookupError:
                        pass

    def test_a_health_command_with_a_closed_pipe_is_healthy_quickly(self):
        import time
        with tempfile.TemporaryDirectory() as d:
            wt = Path(d)
            t = time.monotonic()
            ok = services._healthy(self.svc(wt, health="(while :; do echo x; done) | head -1 | grep -q x"), 1, wt,
                                   dict(os.environ), False)
            self.assertTrue(ok)
            self.assertLess(time.monotonic() - t, 5)
