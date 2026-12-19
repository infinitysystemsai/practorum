"""Milestones with whole-repo checks, builder handoff notes, and the one re-plan of a failed feature.

Real git and worktrees with the fake engine, like test_loop.py.
"""
import json
import sys
import tempfile
import time
import unittest
from pathlib import Path

from practorum.contract import Check, Contract, Feature
from practorum.engine import UsageLimit
from practorum.engine.cli_agent import build_prompt
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from practorum.space import ContextSpace
from practorum.worker import read_handoff

sys.path.insert(0, str(Path(__file__).parent))
from test_loop import _init_repo   # noqa: E402

# passes once ok.txt is in the checkout; no shell needed
NEEDS_OK = "python3 -c \"import pathlib; pathlib.Path('ok.txt').read_text()\""
PASSES = "python3 -c \"print('suite ok')\""


def records(space: str) -> list[dict]:
    """Every record of the run, in time order."""
    sp = ContextSpace(space)
    out = [r for d in sorted(sp.sessions.iterdir()) for r in sp.read_records(d.name)]
    return sorted(out, key=lambda r: r["ts"])


class MilestonePlanner(FakeEngine):
    """The fake planner, plus milestones and whole-repo checks."""
    def __init__(self, milestones: dict[str, str], final: str | None, repair_writes: bool = False, **kw):
        super().__init__(**kw)
        self.milestones, self.final, self.repair_writes = milestones, final, repair_writes
        self.built: list[str] = []

    def plan(self, brief, cwd=None, sink=None):
        c = super().plan(brief, cwd, sink)
        for f in c.features:
            f.milestone = self.milestones.get(f.id, f.milestone)
        if self.final and "Re-plan feature" not in brief:
            c.final_checks = [Check(id="suite", kind="tests_pass", params={"command": self.final})]
        return c

    def execute(self, feature, cwd, sink=None):
        self.built.append(feature.id)
        if "repair" in feature.spec:
            if not self.repair_writes:
                raise RuntimeError("cannot repair")
            (Path(cwd) / "ok.txt").write_text("ok")
            return "fixed the suite"
        return super().execute(feature, cwd, sink=sink)


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name) / "repo"
        self.repo.mkdir()
        _init_repo(self.repo)
        self.space = Path(self.tmp.name) / "space"

    def tearDown(self):
        self.tmp.cleanup()

    def features(self, space) -> list[Feature]:
        return Contract.from_json(ContextSpace(space).get_document("features.json")).features


class ResumeChecksTest(Base):
    """A run cut off at a milestone's check: its features already landed, so the resume runs the check first."""
    BRIEF = "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile b.txt = b\n"

    def test_a_stop_during_the_last_check_is_followed_by_the_check_on_resume(self):
        from unittest import mock
        from practorum import runner
        real, calls = runner.run_check, []

        def stopped_once(*a, **k):   # the Stop arrives while the whole-repo check runs
            calls.append(1)
            if len(calls) == 1:
                raise KeyboardInterrupt
            return real(*a, **k)
        with mock.patch.object(runner, "run_check", stopped_once):
            first = Practorum(self.repo, MilestonePlanner({}, PASSES), space_root=self.space).run("f1 :: a :: writefile a.txt = a")
            self.assertEqual((first.status, first.reason), ("failed", "interrupted"))
            self.assertEqual([f.status for f in self.features(first.space)], ["validated"])
            again = Practorum(self.repo, MilestonePlanner({}, PASSES), space_root=self.space).resume(first.space)
        self.assertEqual(again.status, "done", again.reason)
        recs = records(again.space)
        after = [r for r in recs[[r.get("event") for r in recs].index("resume_start"):] if r.get("event") == "milestone_check"]
        self.assertEqual([(r["milestone"], r["ok"]) for r in after], [("", True)])

    def test_a_resume_after_a_passed_check_does_not_run_it_again(self):
        eng = lambda: MilestonePlanner({"f1": "m1", "f2": "m2"}, PASSES, break_always={"f2"})   # noqa: E731
        rep = Practorum(self.repo, eng(), space_root=self.space).run(self.BRIEF)
        self.assertEqual(rep.status, "failed")
        again = Practorum(self.repo, eng(), space_root=self.space).resume(rep.space)
        checks = [r["milestone"] for r in records(again.space) if r.get("event") == "milestone_check"]
        self.assertEqual(checks.count("m1"), 1, checks)


class ContractTest(unittest.TestCase):
    def test_old_features_json_loads(self):
        old = {"brief": "b", "features": [{"id": "f1", "description": "d", "spec": {}, "checks": [
            {"id": "c", "kind": "file_equals", "params": {"path": "a", "content": "a"}, "status": "pass", "detail": ""}],
            "deps": [], "status": "validated", "worker_session": None, "commit_id": "abc", "attempts": 1,
            "last_failure": ""}]}
        c = Contract.from_json(json.dumps(old))
        self.assertEqual((c.features[0].milestone, c.features[0].handoff, c.final_checks), ("", {}, []))
        c.features[0].milestone, c.features[0].handoff = "m1", {"left_undone": ["x"]}
        c.final_checks = [Check(id="s", kind="tests_pass", params={"command": "pytest"})]
        again = Contract.from_json(c.to_json())
        self.assertEqual((again.features[0].milestone, again.features[0].handoff["left_undone"]), ("m1", ["x"]))
        self.assertEqual(again.final_checks[0].params["command"], "pytest")
        self.assertIn("Whole-repo checks", c.validation_md())

    def test_cli_planner_reads_milestones_and_final_checks(self):
        from practorum.engine.cli_agent import Backend, CliAgentEngine
        plan = json.dumps({"features": [{"id": "f1", "description": "d", "milestone": "core", "checks": [
            {"id": "c1", "kind": "file_contains", "params": {"path": "x", "needle": "y"}}]}],
            "final_checks": [{"id": "all", "kind": "tests_pass", "params": {"command": "pytest -q"}},
                             {"kind": "file_contains", "params": {"path": "x"}}, "junk", {"kind": "tests_pass"}]})
        argv = lambda m: ["python3", "-c", f"import sys;sys.stdin.read();print({plan!r})"]
        stub = Backend(name="stub", read_argv=argv, write_argv=argv, stream_argv=argv, stream_kind="text",
                       prompt_via="stdin", parse=lambda out: out)
        c = CliAgentEngine(stub).plan("brief")
        self.assertEqual(c.features[0].milestone, "core")
        self.assertEqual([(x.id, x.params["command"]) for x in c.final_checks], [("all", "pytest -q")])


class MilestoneCheckTest(Base):
    BRIEF = "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile b.txt = b\n"

    def test_checks_run_after_each_milestone_and_order_the_milestones(self):
        eng = MilestonePlanner({"f1": "m1", "f2": "m2"}, PASSES)
        rep = Practorum(self.repo, eng, space_root=self.space, max_parallel=4).run(self.BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        recs = records(rep.space)
        checks = [(r["milestone"], r["ok"]) for r in recs if r.get("event") == "milestone_check"]
        self.assertEqual(checks, [("m1", True), ("m2", True)])
        order = [(r["event"], r.get("feature") or r.get("milestone")) for r in recs
                 if r.get("event") in ("spawn", "milestone_check")]
        self.assertEqual(order, [("spawn", "f1"), ("milestone_check", "m1"), ("spawn", "f2"), ("milestone_check", "m2")])

    def test_without_milestones_the_check_runs_once_at_the_end(self):
        rep = Practorum(self.repo, MilestonePlanner({}, PASSES), space_root=self.space, max_parallel=4).run(self.BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([r["milestone"] for r in records(rep.space) if r.get("event") == "milestone_check"], [""])

    def test_approval_lists_the_final_check_commands(self):
        rep = Practorum(self.repo, MilestonePlanner({}, "pytest -q"), space_root=self.space).run(self.BRIEF, approve=True)
        self.assertEqual(rep.status, "awaiting_approval")
        ready = next(r for r in records(rep.space) if r.get("event") == "plan_ready")
        self.assertIn("pytest -q", ready["commands"])

    def test_a_final_check_that_needs_a_shell_is_refused_before_building(self):
        rep = Practorum(self.repo, MilestonePlanner({}, "pytest | tee out"), space_root=self.space).run(self.BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("whole-repo checks", rep.reason)

    def test_failure_makes_one_repair_that_lands(self):
        eng = MilestonePlanner({"f1": "m1", "f2": "m2"}, NEEDS_OK, repair_writes=True)
        rep = Practorum(self.repo, eng, space_root=self.space, max_attempts=2).run(self.BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        checks = [(r["milestone"], r["ok"], r.get("repair")) for r in records(rep.space) if r.get("event") == "milestone_check"]
        self.assertEqual(checks, [("m1", False, "fix-m1"), ("m1", True, None), ("m2", True, None)])
        self.assertEqual(eng.built, ["f1", "fix-m1", "f2"])   # m2 waits for the repaired m1
        fix = next(f for f in self.features(rep.space) if f.id == "fix-m1")
        self.assertEqual((fix.milestone, fix.deps, fix.status), ("m1", [], "validated"))
        self.assertIn("ok.txt", fix.last_failure)
        self.assertEqual((self.repo / "ok.txt").read_text(), "ok")

    def test_a_repair_that_fails_fails_the_run(self):
        eng = MilestonePlanner({"f1": "m1", "f2": "m2"}, NEEDS_OK)
        rep = Practorum(self.repo, eng, space_root=self.space, max_attempts=2).run(self.BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertEqual(rep.failed_feature, "fix-m1")
        self.assertIn("whole-repo check after stage m1 fails, and its repair fix-m1 failed after 2 attempts", rep.reason)
        self.assertEqual(eng.built, ["f1", "fix-m1", "fix-m1"])   # one repair, no re-plan of it, m2 never started
        self.assertEqual(sum(r.get("event") == "replan" for r in records(rep.space)), 0)

    def test_the_check_failing_again_after_the_repair_fails_the_run(self):
        f = Practorum(self.repo, MilestonePlanner({}, NEEDS_OK, repair_writes=True), space_root=self.space)
        real = f._milestone_check

        def check(space, orch, contract, *a):   # the repair passed its own checks; then the suite breaks again
            if any(g.id == "fix-all" and g.status == "validated" for g in contract.features):
                contract.final_checks = [Check(id="suite", kind="tests_pass",
                                               params={"command": "python3 -c \"raise SystemExit(1)\""})]
            return real(space, orch, contract, *a)
        f._milestone_check = check
        rep = f.run("f1 :: a :: writefile a.txt = a\n")
        self.assertEqual(rep.status, "failed")
        self.assertIn("still fails after its repair", rep.reason)
        self.assertEqual([x.id for x in self.features(rep.space)], ["f1", "fix-all"])


class HandoffTest(Base):
    def test_notes_reach_the_retry_prompt_and_run_done(self):
        prompts: dict[str, list[str]] = {}

        class Spy(FakeEngine):
            def execute(self, feature, cwd, sink=None):
                prompts.setdefault(feature.id, []).append(build_prompt(feature))
                return super().execute(feature, cwd, sink=sink)

        eng = Spy(break_once={"f1"}, handoffs={"f1": {"left_undone": ["the edge case"], "issues_found": ["a slow test"]}})
        rep = Practorum(self.repo, eng, space_root=self.space, max_attempts=2).run(
            "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile b.txt = b\n")
        self.assertEqual(rep.status, "done", rep.reason)
        first, second = prompts["f1"]
        self.assertNotIn("the edge case", first)
        self.assertIn("The previous attempt left this undone:\n- the edge case", second)
        self.assertIn("The previous attempt found these issues:\n- a slow test", second)
        recs = records(rep.space)
        handoff = next(r for r in recs if r.get("event") == "handoff" and r["feature"] == "f2")
        self.assertEqual((handoff["left_undone"], handoff["issues_found"]), ([], []))
        self.assertTrue(handoff["summary"].startswith("wrote b.txt"))
        done = next(r for r in recs if r.get("event") == "run_done")
        self.assertEqual(done["notes"], [{"feature": "f1", "kind": "left_undone", "text": "the edge case",
                                          "key": "f1.0", "acked": False},
                                         {"feature": "f1", "kind": "issues_found", "text": "a slow test"}])

    def test_read_handoff_is_defensive(self):
        empty = {"verification": [], "tests_added": [], "skill_feedback": []}
        self.assertEqual(read_handoff("did it\n```json\n{\"left_undone\": \"not a list\", \"issues_found\": [\" x \", 3, \"\"]}\n```"),
                         ("did it", {"left_undone": [], "issues_found": ["x", "3"], **empty}))
        self.assertEqual(read_handoff(""), ("", {"left_undone": [], "issues_found": [], **empty}))
        self.assertEqual(read_handoff("{broken")[1], {"left_undone": [], "issues_found": [], **empty})


class ReplanTest(Base):
    BRIEF = "f1 :: hard :: writefile a.txt = a\nf2(after:f1) :: later :: writefile c.txt = c\n"

    def test_replan_replaces_the_feature_and_rewires_deps(self):
        eng = FakeEngine(break_always={"f1"}, handoffs={"f1": {"issues_found": ["too big"]}},
                         replans={"f1": "f2 :: part a :: writefile a.txt = a\nF1/B(after:f2) :: part b :: writefile b.txt = b"})
        seen = []
        real = eng.plan
        eng.plan = lambda brief, cwd=None, sink=None: (seen.append(brief), real(brief, cwd, sink))[1]
        rep = Practorum(self.repo, eng, space_root=self.space, max_attempts=2).run(self.BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        replans = [r for r in records(rep.space) if r.get("event") == "replan"]
        self.assertEqual([(r["feature"], r["into"]) for r in replans], [("f1", ["f2-2", "f1-b"])])
        feats = {f.id: f for f in self.features(rep.space)}
        self.assertEqual(list(feats), ["f2-2", "f1-b", "f2"])   # in the old feature's place
        self.assertEqual((feats["f1-b"].deps, feats["f2"].deps), (["f2-2"], ["f1-b"]))
        self.assertTrue(all(f.status == "validated" for f in feats.values()))
        self.assertIn("Its last failure: checks failed", seen[1])
        self.assertIn("- too big", seen[1])

    def test_replan_happens_once_and_its_features_failing_fails_the_run(self):
        eng = FakeEngine(break_always={"f1", "f1x"}, replans={"f1": "f1x :: smaller :: writefile a.txt = a"})
        rep = Practorum(self.repo, eng, space_root=self.space, max_attempts=1).run(self.BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertEqual(rep.failed_feature, "f1x")
        self.assertIn("f1x failed after 1 attempts", rep.reason)
        self.assertEqual(sum(r.get("event") == "replan" for r in records(rep.space)), 1)

    def test_a_replan_error_fails_the_run_as_before(self):
        rep = Practorum(self.repo, FakeEngine(break_always={"f1"}), space_root=self.space, max_attempts=1).run(self.BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertEqual(rep.failed_feature, "f1")
        self.assertIn("f1 failed after 1 attempts", rep.reason)
        self.assertIn("re-planning it failed: no re-plan for f1", rep.reason)

    def test_too_many_replacements_are_refused(self):
        lines = "\n".join(f"p{n} :: p :: writefile p{n}.txt = p" for n in range(4))
        rep = Practorum(self.repo, FakeEngine(break_always={"f1"}, replans={"f1": lines}),
                      space_root=self.space, max_attempts=1).run(self.BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("the planner gave 4 features, not 1 to 3", rep.reason)

    def test_a_usage_limit_during_the_replan_waits_it_out(self):
        class Limited(FakeEngine):
            hit = False

            def plan(self, brief, cwd=None, sink=None):
                if "Re-plan feature" in brief and not self.hit:
                    self.hit = True
                    raise UsageLimit("usage limit (fake)", time.time())
                return super().plan(brief, cwd, sink)
        eng = Limited(break_always={"f1"}, replans={"f1": "f1x :: smaller :: writefile a.txt = a"})
        rep = Practorum(self.repo, eng, space_root=self.space, max_attempts=1, limit_margin=0).run(self.BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        events = [r.get("event") for r in records(rep.space)]
        self.assertLess(events.index("run_paused"), events.index("replan"))


if __name__ == "__main__":
    unittest.main()
