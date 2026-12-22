"""Pause and Resume by the user, and a feature's preconditions and expected behavior.

Real git and worktrees with the fake engine, like test_loop.py.
"""
import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

from practorum.budget import Budget
from practorum.contract import Check, Contract, Feature
from practorum.engine.cli_agent import build_prompt
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum

sys.path.insert(0, str(Path(__file__).parent))
from test_loop import _init_repo   # noqa: E402
from test_milestones import records   # noqa: E402

BRIEF = ("f1 :: a :: writefile a.txt = a\n"
         "f2 :: b :: writefile b.txt = b\n"
         "f3(after:f1) :: c :: writefile c.txt = c\n")


class PausingEngine(FakeEngine):
    """Presses Pause while f1 builds, like the user clicking it mid-batch."""
    def __init__(self, space: Path):
        super().__init__()
        self.space = space

    def execute(self, feature, cwd, sink=None):
        if feature.id == "f1":
            (self.space / "run.pause").write_text("1")
        return super().execute(feature, cwd, sink=sink)


def wait_for(cond, secs=20.0) -> bool:
    end = time.monotonic() + secs
    while time.monotonic() < end:
        if cond():
            return True
        time.sleep(0.05)
    return False


def paused(space: Path) -> bool:
    return any("run_paused" in p.read_text() for p in space.glob("sessions/*/records.jsonl"))


class PauseTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name) / "repo"
        self.repo.mkdir()
        _init_repo(self.repo)
        self.space = Path(self.tmp.name) / "space"

    def tearDown(self):
        self.tmp.cleanup()

    def _run_with(self, on_pause, budget=None):
        seen = {}

        def user():
            if wait_for(lambda: paused(self.space)):
                seen["files"] = {p.name for p in self.repo.iterdir()}
                seen["spawns"] = [r["feature"] for r in records(str(self.space)) if r["event"] == "spawn"]
                on_pause()
        threading.Thread(target=user, daemon=True).start()
        rep = Practorum(self.repo, PausingEngine(self.space), space_root=self.space, budget=budget).run(BRIEF)
        return rep, seen

    def test_pause_waits_between_batches_and_resume_goes_on(self):
        def resume():
            time.sleep(0.5)
            (self.space / "run.pause").unlink()   # Resume
        rep, seen = self._run_with(resume)
        self.assertEqual(rep.status, "done", rep.reason)
        # the batch in flight landed before the pause; the next one had not started
        self.assertTrue({"a.txt", "b.txt"} <= seen["files"], seen)
        self.assertNotIn("c.txt", seen["files"])
        self.assertEqual(sorted(seen["spawns"]), ["f1", "f2"])
        ev = records(rep.space)
        names = [r["event"] for r in ev]
        p = next(r for r in ev if r["event"] == "run_paused")
        self.assertEqual(p["reason"], "paused by you")
        self.assertNotIn("resume_at", p)
        spawn3 = next(i for i, r in enumerate(ev) if r["event"] == "spawn" and r["feature"] == "f3")
        self.assertLess(names.index("run_paused"), names.index("run_resumed"))
        self.assertLess(names.index("run_resumed"), spawn3)
        self.assertTrue((self.repo / "c.txt").is_file())
        self.assertFalse((self.space / "run.pause").exists())

    def test_resume_now_marker_also_resumes_and_clears_the_pause(self):
        rep, _ = self._run_with(lambda: (self.space / "run.wake").write_text("1"))
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertFalse((self.space / "run.pause").exists())
        self.assertFalse((self.space / "run.wake").exists())

    def test_paused_time_does_not_count_against_the_time_budget(self):
        def resume():
            time.sleep(10.5)   # longer than the whole budget, which leaves a busy machine time to do the run
            (self.space / "run.pause").unlink()
        rep, _ = self._run_with(resume, budget=Budget(max_seconds=10))
        self.assertEqual(rep.status, "done", rep.reason)

    def test_stop_while_paused_ends_the_run_and_resume_does_not_pause_again(self):
        code = ("import sys; from pathlib import Path; sys.path[:0] = [{root!r}, {tests!r}]\n"
                "from test_pause_detail import PausingEngine, BRIEF\nfrom practorum.runner import Practorum\n"
                "sp = Path({space!r}); Practorum({repo!r}, PausingEngine(sp), space_root=sp).run(BRIEF)\n").format(
            root=str(Path(__file__).parent.parent), tests=str(Path(__file__).parent),
            space=str(self.space), repo=str(self.repo))
        proc = subprocess.Popen([sys.executable, "-c", code], start_new_session=True,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            self.assertTrue(wait_for(lambda: paused(self.space)), "it paused")
            os.killpg(proc.pid, signal.SIGTERM)   # what Stop sends
            self.assertIsNotNone(proc.wait(timeout=10))
        finally:
            if proc.poll() is None:
                proc.kill()
        self.assertFalse((self.repo / "c.txt").exists(), "nothing was built after the stop")
        self.assertTrue((self.space / "run.pause").exists())
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space).resume(self.space)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertTrue((self.repo / "c.txt").is_file())
        self.assertFalse((self.space / "run.pause").exists())


class FeatureDetailTest(unittest.TestCase):
    def test_round_trip_and_old_file(self):
        f = Feature(id="f1", description="d", preconditions=["db exists"], expected=["login works", "logout works"],
                    checks=[Check(id="c1", kind="tests_pass", params={"command": "pytest"}, proves=[1, 2])])
        again = Contract.from_json(Contract("b", [f]).to_json()).features[0]
        self.assertEqual((again.preconditions, again.expected, again.checks[0].proves),
                         (["db exists"], ["login works", "logout works"], [1, 2]))
        old = {"brief": "b", "features": [{"id": "f1", "description": "d", "checks": [
            {"id": "c", "kind": "file_equals", "params": {}, "status": "pass", "detail": ""}]}]}
        g = Contract.from_json(json.dumps(old)).features[0]
        self.assertEqual((g.preconditions, g.expected, g.checks[0].proves), ([], [], []))

    def test_cli_planner_reads_them_and_the_builder_is_told(self):
        from practorum.engine.cli_agent import Backend, CliAgentEngine
        plan = json.dumps({"features": [{"id": "f1", "description": "d", "preconditions": ["api is up", ""],
                                         "expected": ["GET /x answers 200"], "checks": [
            {"id": "c1", "kind": "file_contains", "params": {"path": "x", "needle": "y"}, "proves": [1]},
            {"id": "c2", "kind": "file_contains", "params": {"path": "x", "needle": "z"}, "proves": "junk"}]},
            {"id": "f2", "description": "e", "expected": "not a list", "checks": [
                {"kind": "file_contains", "params": {"path": "x", "needle": "y"}, "proves": 1}]}]})
        argv = lambda m: ["python3", "-c", f"import sys;sys.stdin.read();print({plan!r})"]
        stub = Backend(name="stub", read_argv=argv, write_argv=argv, stream_argv=argv, stream_kind="text",
                       prompt_via="stdin", parse=lambda out: out)
        f1, f2 = CliAgentEngine(stub).plan("brief").features
        self.assertEqual((f1.preconditions, f1.expected), (["api is up"], ["GET /x answers 200"]))
        self.assertEqual([c.proves for c in f1.checks], [[1], []])
        self.assertEqual((f2.expected, f2.checks[0].proves), ([], [1]))
        prompt = build_prompt(f1)
        self.assertIn("Already true before you start:\n- api is up", prompt)
        self.assertIn("Observable when you are done:\n- GET /x answers 200", prompt)
        self.assertNotIn("Already true", build_prompt(f2))


if __name__ == "__main__":
    unittest.main()
