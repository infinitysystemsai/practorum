"""User tests: after a milestone's checks pass, a tester agent tries the plan's user scenarios.

Real git and worktrees with the fake engine, like test_milestones.py. The fake tester passes
`see <path>` when that file is in the checkout.
"""
import json
import sys
import unittest
from pathlib import Path

from practorum.engine.cli_agent import Backend, CliAgentEngine, plan_user_tests, user_test_results
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum

sys.path.insert(0, str(Path(__file__).parent))
from test_milestones import Base, MilestonePlanner, records   # noqa: E402

BRIEF = "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile b.txt = b\n"


class TestedPlanner(MilestonePlanner):
    """The milestone planner, plus user tests per milestone."""
    def __init__(self, milestones, user_tests, final=None, **kw):
        super().__init__(milestones, final, **kw)
        self.user_tests = user_tests

    def plan(self, brief, cwd=None, sink=None):
        c = super().plan(brief, cwd, sink)
        c.user_tests = dict(self.user_tests)
        return c


def tests_of(space):
    return [(r["milestone"], r["ok"], [x["ok"] for x in r["results"]]) for r in records(space) if r.get("event") == "user_test"]


class UserTestRunTest(Base):
    def test_passing_scenarios_are_recorded_per_milestone(self):
        eng = TestedPlanner({"f1": "m1", "f2": "m2"}, {"m1": ["see a.txt"], "m2": ["see a.txt", "see b.txt"]})
        rep = Practorum(self.repo, eng, space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(tests_of(rep.space), [("m1", True, [True]), ("m2", True, [True, True])])
        rec = next(r for r in records(rep.space) if r.get("event") == "user_test")
        self.assertEqual((rec["results"][0]["scenario"], rec["by"]), ("see a.txt", "fake"))
        self.assertTrue(rec["results"][0]["evidence"])

    def test_the_reviewer_tries_them_when_there_is_one(self):
        rep = Practorum(self.repo, TestedPlanner({}, {"": ["see a.txt"]}), space_root=self.space,
                      validator_engine=FakeEngine(label="reviewer")).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(next(r for r in records(rep.space) if r.get("event") == "user_test")["by"], "reviewer")

    def test_a_failure_makes_one_repair_and_the_scenario_is_tried_again(self):
        eng = TestedPlanner({}, {"": ["see ok.txt"]}, repair_writes=True)
        rep = Practorum(self.repo, eng, space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(tests_of(rep.space), [("", False, [False]), ("", True, [True])])
        checks = [(r["ok"], r.get("repair")) for r in records(rep.space) if r.get("event") == "milestone_check"]
        self.assertEqual(checks, [(False, "fix-all"), (True, None)])
        fix = next(f for f in self.features(rep.space) if f.id == "fix-all")
        self.assertEqual((fix.status, fix.checks), ("validated", []))   # no suite: the scenario is its test
        self.assertIn("ok.txt is missing", fix.last_failure)
        self.assertIn("user scenarios", fix.description)

    def test_a_failure_after_the_repair_fails_the_run(self):
        eng = TestedPlanner({}, {"": ["see never.txt"]}, repair_writes=True)
        rep = Practorum(self.repo, eng, space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("still fails after its repair", rep.reason)
        self.assertIn("never.txt", rep.reason)
        self.assertEqual(eng.built.count("fix-all"), 1)

    def test_they_run_only_after_the_whole_repo_checks_pass(self):
        eng = TestedPlanner({}, {"": ["see a.txt"]}, final="python3 -c \"raise SystemExit(1)\"")
        rep = Practorum(self.repo, eng, space_root=self.space, max_attempts=1).run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertEqual(tests_of(rep.space), [])

    def test_a_plan_without_user_tests_runs_none(self):
        rep = Practorum(self.repo, MilestonePlanner({}, None), space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        events = {r.get("event") for r in records(rep.space)}
        self.assertFalse(events & {"user_test", "milestone_check"})

    def test_the_approval_lists_the_scenarios(self):
        rep = Practorum(self.repo, TestedPlanner({}, {"": ["see a.txt"]}), space_root=self.space).run(BRIEF, approve=True)
        self.assertEqual(rep.status, "awaiting_approval")
        ready = next(r for r in records(rep.space) if r.get("event") == "plan_ready")
        self.assertEqual(ready["user_tests"], {"": ["see a.txt"]})
        self.assertNotIn("user_tests", next(r for r in records(
            Practorum(self.repo, MilestonePlanner({}, None), space_root=Path(self.tmp.name) / "s2").run(BRIEF, approve=True).space)
            if r.get("event") == "plan_ready"))


class ResumeUserTestsTest(Base):
    """A resume never reports done for a run whose user tests did not pass (or never ran)."""

    def test_the_step_budget_running_out_at_the_user_test_is_followed_by_the_test_on_resume(self):
        from practorum.budget import Budget
        eng = lambda: TestedPlanner({}, {"": ["see a.txt"]})   # noqa: E731
        first = Practorum(self.repo, eng(), space_root=self.space, budget=Budget(max_steps=2)).run("f1 :: a :: writefile a.txt = a")
        self.assertEqual(first.status, "failed")
        self.assertIn("step budget", first.reason)
        self.assertEqual(tests_of(first.space), [])
        again = Practorum(self.repo, eng(), space_root=self.space).resume(first.space)
        self.assertEqual(again.status, "done", again.reason)
        self.assertEqual(tests_of(again.space), [("", True, [True])])

    def test_a_scenario_that_still_fails_after_its_repair_fails_the_resume_too(self):
        eng = lambda: TestedPlanner({}, {"": ["see never.txt"]}, repair_writes=True)   # noqa: E731
        first = Practorum(self.repo, eng(), space_root=self.space).run(BRIEF)
        self.assertEqual(first.status, "failed")
        self.assertIn("still fails after its repair", first.reason)
        again = Practorum(self.repo, eng(), space_root=self.space).resume(first.space)
        self.assertEqual(again.status, "failed")
        self.assertIn("still fails after its repair", again.reason)
        self.assertEqual(len(tests_of(again.space)), 3, "the scenario was tried again on resume")


class SkipUserTestsTest(Base):
    def test_skip_user_tests_runs_checks_but_no_tester(self):
        eng = TestedPlanner({"f1": "m1", "f2": "m2"}, {"m1": ["see a.txt"], "m2": ["see nothing.txt"]})
        rep = Practorum(self.repo, eng, space_root=self.space, skip_user_tests=True).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)   # the failing scenario was never tried
        self.assertEqual(tests_of(rep.space), [])
        notes = [r for r in records(rep.space) if r.get("event") == "notice" and r.get("kind") == "user_tests_skipped"]
        self.assertEqual([n["milestone"] for n in notes], ["m1", "m2"])


class ParseTest(unittest.TestCase):
    def test_planner_user_tests_are_read_defensively(self):
        self.assertEqual(plan_user_tests({"core": ["open /", "  two\nlines "], "nope": ["x"], "ui": "junk"}, {"core", "ui"}, "ui"),
                         {"core": ["open /", "two lines"], "ui": ["x"]})
        self.assertEqual(plan_user_tests(["a", 3, "", "b"], {""}, ""), {"": ["a", "b"]})
        self.assertEqual(plan_user_tests(None, {""}, ""), {})
        self.assertEqual(plan_user_tests("text", {""}, ""), {})
        self.assertEqual(len(plan_user_tests([str(i) for i in range(9)], {""}, "")[""]), 5)

    def test_tester_replies_are_read_defensively(self):
        sc = ["one", "two", "three"]
        r = user_test_results('Done. {"results":[{"n":2,"pass":true,"evidence":"saw it"},{"n":"x","pass":"yes"}]}', sc)
        self.assertEqual([x["ok"] for x in r], [False, True, False])   # "yes" is not true; 3 is missing
        self.assertEqual(r[1]["evidence"], "saw it")
        self.assertIn("no result", r[2]["evidence"])
        self.assertEqual([x["ok"] for x in user_test_results("no json here", sc)], [False] * 3)
        self.assertEqual([x["ok"] for x in user_test_results('{"results": "bad"}', sc)], [False] * 3)

    def test_cli_engine_plans_and_runs_user_tests(self):
        plan = json.dumps({"features": [{"id": "f1", "description": "d", "milestone": "core", "checks": [
            {"id": "c1", "kind": "file_contains", "params": {"path": "x", "needle": "y"}}]}],
            "user_tests": {"core": ["start it, see hello"]}})
        reply = json.dumps({"results": [{"n": 1, "pass": True, "evidence": "curl printed hello"}]})
        script = ("import sys; p = sys.stdin.read(); "
                  f"print({reply!r} if 'You are a tester' in p and '1. start it, see hello' in p else {plan!r})")
        argv = lambda m: ["python3", "-c", script]
        stub = Backend(name="stub", read_argv=argv, write_argv=argv, stream_argv=argv, stream_kind="text",
                       prompt_via="stdin", parse=lambda out: out)
        eng = CliAgentEngine(stub)
        self.assertEqual(eng.plan("brief").user_tests, {"core": ["start it, see hello"]})
        self.assertEqual(eng.user_test(["start it, see hello"], Path(".")),
                         [{"scenario": "start it, see hello", "ok": True, "evidence": "curl printed hello"}])


if __name__ == "__main__":
    unittest.main()
