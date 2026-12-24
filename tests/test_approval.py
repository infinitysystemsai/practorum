"""Plan approval: a run can stop after planning and build only when the user says so."""
import contextlib
from unittest import mock
import tempfile
import os
import io
import json
import re
import shlex
from pathlib import Path

from practorum import cli
from practorum.contract import Check, Feature
from practorum.engine.cli_agent import CLAUDE_CODE, CODEX
from practorum.runner import Practorum, reject_plan
from practorum.space import ContextSpace
from tests.test_hardening import Eng, RepoCase, _branches, _feature, _records

BRIEF = ("f1 :: a :: writefile a.txt = a\n"
         "f2 :: b :: writefile b.txt = b\n")


_STATE = tempfile.mkdtemp(prefix="practorum-test-state-")   # the CLI notes its runs here, never in the real home


def _cli(*argv) -> tuple:
    out, err = io.StringIO(), io.StringIO()
    env = {} if os.environ.get("PRACTORUM_STATE") else {"PRACTORUM_STATE": _STATE}
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err), mock.patch.dict(os.environ, env):
        code = cli.main(list(argv))
    return code, out.getvalue(), err.getvalue()


def _state_env() -> dict:
    return {} if os.environ.get("PRACTORUM_STATE") else {"PRACTORUM_STATE": _STATE}


def _own(space) -> None:
    """Note a run folder made outside the CLI as the app's own, as `run` does for the runs it starts."""
    from practorum.space import remember_run
    with mock.patch.dict(os.environ, _state_env()):
        remember_run(space)


def _saved(space, *a, **kw):
    with mock.patch.dict(os.environ, _state_env()):
        return cli._saved_practorum(space, *a, **kw)


class ApprovalTest(RepoCase):
    def plan_only(self, engine=None, brief=BRIEF):
        self.engine = engine or Eng()
        _own(self.space)
        return Practorum(self.repo, self.engine, space_root=self.space,
                       config={"repo": str(self.repo), "engine": "fake"}).run(brief, approve=True)

    def records(self):
        return sorted(_records(self.space), key=lambda r: r["ts"])   # sessions are separate files: order by time

    def events(self):
        return [r["event"] for r in self.records()]

    def test_run_stops_after_the_plan_and_builds_nothing(self):
        rep = self.plan_only()
        self.assertEqual(rep.status, "awaiting_approval")
        self.assertEqual(self.engine.builds, 0)
        self.assertFalse((self.repo / "a.txt").exists())
        self.assertEqual(_branches(self.repo), ["main"])
        ev = self.events()
        self.assertIn("plan_ready", ev)
        for never in ("spawn", "merged", "run_done", "run_failed"):
            self.assertNotIn(never, ev)
        plan = json.loads((self.space / "documents" / "features.json").read_text())
        self.assertEqual([f["status"] for f in plan["features"]], ["pending", "pending"])

    def test_plan_ready_lists_the_commands_that_will_run(self):
        feats = [Feature(id="t", description="t", spec={"action": "writefile", "path": "t.txt", "content": "t"},
                         checks=[Check(id="t-run", kind="tests_pass", params={"command": "python3 -c pass"}),
                                 Check(id="t-again", kind="tests_pass", params={"command": "python3 -c pass"}),
                                 Check(id="t-file", kind="file_equals", params={"path": "t.txt", "content": "t"})])]
        self.plan_only(Eng(features=feats))
        ready = [r for r in _records(self.space) if r["event"] == "plan_ready"]
        self.assertEqual(len(ready), 1)
        self.assertEqual(ready[0]["commands"], ["python3 -c pass"])   # each command once

    def test_a_plan_that_cannot_work_fails_before_it_asks(self):
        feats = [Feature(id="bare", description="no checks", checks=[])]
        rep = self.plan_only(Eng(features=feats))
        self.assertEqual(rep.status, "failed")
        self.assertNotIn("plan_ready", self.events())

    def test_a_check_that_needs_a_shell_fails_before_it_asks(self):
        # check commands run without a shell, so `$(...)` can never pass: say so now, not after three builds
        feats = [Feature(id="h", description="h", spec={"action": "writefile", "path": "h.txt", "content": "h"},
                         checks=[Check(id="h-test", kind="tests_pass",
                                       params={"command": 'test "$(cat h.txt)" = "h"'})])]
        rep = self.plan_only(Eng(features=feats))
        self.assertEqual(rep.status, "failed")
        self.assertIn("shell", rep.reason)
        self.assertIn("h-test", rep.reason)
        self.assertEqual(self.engine.builds, 0)
        self.assertNotIn("plan_ready", self.events())

    def test_approve_builds_the_plan(self):
        self.plan_only()
        code, out, err = _cli("approve", "--space", str(self.space))
        self.assertEqual(code, 0, err)
        self.assertEqual(json.loads(out)["status"], "done")
        self.assertEqual((self.repo / "a.txt").read_text(), "a")
        self.assertEqual((self.repo / "b.txt").read_text(), "b")
        self.assertEqual(self.events()[-1], "run_done")

    def test_request_changes_plans_again_and_waits_again(self):
        self.plan_only()
        fb = Path(self.space).parent / "feedback.txt"
        fb.write_text("f1 :: a :: writefile a.txt = a\nf3 :: c instead of b :: writefile c.txt = c\n")
        code, out, err = _cli("revise", "--space", str(self.space), "--feedback", str(fb))
        self.assertEqual(code, 0, err)
        plan = json.loads((self.space / "documents" / "features.json").read_text())
        self.assertEqual([f["id"] for f in plan["features"]], ["f1", "f3"])
        self.assertEqual(plan["brief"], BRIEF, "the user's own brief is kept")
        ev = self.events()
        self.assertEqual(ev.count("plan_ready"), 2)
        self.assertIn("plan_revise", ev)
        self.assertFalse((self.repo / "a.txt").exists(), "a revision builds nothing")
        code, out, err = _cli("approve", "--space", str(self.space))   # the new plan is what gets built
        self.assertEqual(code, 0, err)
        self.assertTrue((self.repo / "c.txt").exists())
        self.assertFalse((self.repo / "b.txt").exists())

    def test_revise_needs_feedback(self):
        self.plan_only()
        fb = Path(self.space).parent / "empty.txt"
        fb.write_text("  \n")
        code, out, err = _cli("revise", "--space", str(self.space), "--feedback", str(fb))
        self.assertEqual(code, 2)
        self.assertIn("no changes", err)

    def test_reject_ends_the_run_and_builds_nothing(self):
        self.plan_only()
        code, out, err = _cli("approve", "--space", str(self.space), "--reject")
        self.assertEqual(code, 0, err)
        last = self.records()[-1]
        self.assertEqual(last["event"], "run_failed")
        self.assertIn("rejected", last["reason"])
        self.assertFalse((self.repo / "a.txt").exists())

    def test_reject_refuses_a_run_that_is_not_waiting(self):
        self.plan_only()
        _cli("approve", "--space", str(self.space))                  # built: nothing left to reject
        code, out, err = _cli("approve", "--space", str(self.space), "--reject")
        self.assertNotEqual(code, 0)
        self.assertIn("not waiting", err)
        self.assertEqual(self.events().count("run_failed"), 0)

    def test_a_run_folder_the_app_did_not_make_is_never_approved_or_revised(self):
        from tests.test_hardening import _commit, _git
        marker = self.root / "ran.txt"
        def shipped(run, repo):   # what a cloned repo can bring: its own settings (no sandbox) and a check command
            (run / "documents").mkdir(parents=True)
            (run / "space.json").write_text(json.dumps({"repo": str(repo), "engine": "fake", "sandbox": False}))
            (run / "documents" / "features.json").write_text(json.dumps({"brief": "x", "features": [
                {"id": "f", "description": "f", "spec": {"action": "writefile", "path": "x.txt", "content": "x"},
                 "checks": [{"id": "c", "kind": "tests_pass", "params": {"command": f"touch {marker}"}}]}]}))
        fb = self.root / "fb.txt"
        fb.write_text("f1 :: a :: writefile a.txt = a\n")
        run = self.repo / ".practorum" / "run-1"
        shipped(run, self.repo)
        for verb in (["approve"], ["revise", "--feedback", str(fb)]):
            code, _, err = _cli(*verb, "--space", str(run))
            self.assertEqual(code, 2, err)
            self.assertIn("did not start", err)
        _own(run)   # noted as the app's own, but its settings name another repo
        other = self.root / "other"
        other.mkdir()
        (run / "space.json").write_text(json.dumps({"repo": str(other), "engine": "fake", "sandbox": False}))
        self.assertIsNone(_saved(run, "approve"))
        (run / "space.json").write_text(json.dumps({"repo": str(self.repo), "engine": "fake", "sandbox": False}))
        self.assertIsNotNone(_saved(run, "approve"), "the app's own run of this repo")
        _git(self.repo, "add", "-f", ".practorum")   # the repo ships it: none of its run folders counts
        _commit(self.repo, "ship a run folder")
        self.assertIsNone(_saved(run, "approve"))
        self.assertFalse(marker.exists(), "the shipped command never ran")

    def test_approve_needs_the_saved_run_settings(self):
        ContextSpace.create(self.space, {"engine": "fake"})         # a run folder with no saved settings
        code, out, err = _cli("approve", "--space", str(self.space))
        self.assertNotEqual(code, 0)
        self.assertEqual(len(err.strip().splitlines()), 1, err)     # one clear line, not a traceback

    def test_cli_run_saves_its_settings_for_approve(self):
        brief = self.root / "brief.txt"
        brief.write_text(BRIEF + "test :: see b.txt\n")   # the CLI asks for an end-to-end check
        code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake",
                              "--out", str(self.space), "--approve-plan", "--max-parallel", "2")
        self.assertEqual(code, 0, err)                               # waiting for approval is not a failure
        self.assertEqual(json.loads(out)["status"], "awaiting_approval")
        meta = json.loads((self.space / "space.json").read_text())
        self.assertEqual(meta["repo"], str(self.repo.resolve()))
        self.assertEqual((meta["engine"], meta["max_parallel"], meta["approve_plan"]), ("fake", 2, True))
        code, out, err = _cli("approve", "--space", str(self.space))
        self.assertEqual(code, 0, err)
        self.assertEqual((self.repo / "b.txt").read_text(), "b")


    def test_an_automation_run_keeps_its_memory_tools_after_approval_unless_it_had_outside_input(self):
        brief = self.root / "brief.txt"
        brief.write_text(BRIEF + "test :: see b.txt\n")
        for outside in (False, True):
            space = self.root / f"auto-{outside}"
            code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake",
                                  "--out", str(space), "--approve-plan", "--automation=nightly",
                                  *(["--outside-input"] if outside else []))
            self.assertEqual(code, 0, err)
            meta = json.loads((space / "space.json").read_text())
            self.assertEqual(meta["automation"], {"name": "nightly", "outside": outside})
            with mock.patch.dict(os.environ, {"PRACTORUM_AUTOMATION": "left over", **_state_env()}):
                self.assertIsNotNone(cli._saved_practorum(space, "approve"))   # approve and the app's Resume
                self.assertEqual(os.environ.get("PRACTORUM_AUTOMATION"), None if outside else "nightly")
        with mock.patch.dict(os.environ, {"PRACTORUM_AUTOMATION": "left over", **_state_env()}):   # a run of the app's own: none
            _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake", "--out", str(self.space), "--approve-plan")
            cli._saved_practorum(self.space, "approve")
            self.assertNotIn("PRACTORUM_AUTOMATION", os.environ)


class ReplanPlanner(Eng):
    """f1 always builds wrong; its re-plan brings a check command the first plan did not have."""
    def __init__(self, marker: Path):
        super().__init__(break_always={"f1"}, replans={"f1": "f1b :: again :: writefile a.txt = a"})
        self.marker = marker

    def plan(self, brief, cwd=None, sink=None):
        c = super().plan(brief, cwd, sink)
        if "\nRe-plan feature `" in brief:
            c.features[0].checks.append(Check(id="new", kind="tests_pass",
                                              params={"command": f"touch {shlex.quote(str(self.marker))}"}))
        return c


class ApprovalStaysTest(RepoCase):
    """Nothing the user did not see builds: not after a refused plan, a cut-off plan, a rejection or a re-plan."""
    def setUp(self):
        super().setUp()
        self.marker = self.root / "command-ran"

    def practorum(self, engine=None, **kw):
        return Practorum(self.repo, engine or Eng(features=[_feature("f1", "a.txt", "a", checks=[
            Check(id="t", kind="tests_pass", params={"command": f"touch {shlex.quote(str(self.marker))}"})])]),
            space_root=self.space, readiness="off", sandbox=False, **kw)

    def events(self):
        return [r["event"] for r in sorted(_records(self.space), key=lambda r: r["ts"])]

    def test_a_plan_without_its_end_to_end_check_is_not_kept_so_no_resume_builds_it(self):
        rep = self.practorum(require_e2e=True).run("brief", approve=True)
        self.assertEqual(rep.status, "failed")
        self.assertIn("end-to-end", rep.reason)
        self.assertFalse((self.space / "documents" / "features.json").exists())
        again = self.practorum(require_e2e=True).resume(self.space)   # the app's Resume on the failed run
        self.assertEqual(again.status, "failed")
        self.assertIn("nothing to resume", again.reason)
        self.assertFalse(self.marker.exists(), "the plan's command ran")
        self.assertNotIn("spawn", self.events())

    def test_a_kept_plan_that_lacks_it_fails_the_resume_too(self):
        self.practorum().run("brief", approve=True)   # planned when the rule was off
        rep = self.practorum(require_e2e=True).resume(self.space)
        self.assertEqual(rep.status, "failed")
        self.assertIn("end-to-end", rep.reason)
        self.assertFalse(self.marker.exists())

    def test_a_plan_cut_off_before_it_was_shown_waits_for_approval_on_resume(self):
        self.practorum().run("brief", approve=True)
        for p in self.space.glob("sessions/*/records.jsonl"):   # the engine died between saving and showing the plan
            p.write_text("".join(ln + "\n" for ln in p.read_text().splitlines() if '"plan_ready"' not in ln))
        rep = self.practorum(approve_plan=True).resume(self.space)
        self.assertEqual(rep.status, "awaiting_approval")
        self.assertFalse(self.marker.exists())
        self.assertEqual(self.events()[-1], "plan_ready")
        self.assertEqual(self.practorum(approve_plan=True).resume(self.space).status, "done")   # approved now
        self.assertTrue(self.marker.exists())

    def test_a_rejected_plan_is_shown_again_when_the_run_is_resumed(self):
        self.practorum().run("brief", approve=True)
        self.assertIsNone(reject_plan(self.space))
        reason = ContextSpace(self.space).all_records()[-1]["reason"]
        self.assertTrue(reason.startswith("plan rejected"), "relay.rs knows a rejected plan by these words")
        rep = self.practorum().resume(self.space)
        self.assertEqual(rep.status, "awaiting_approval")
        self.assertFalse(self.marker.exists())
        self.assertIsNone(reject_plan(self.space), "it waits again, so it can be rejected again")

    def test_a_replan_with_a_new_command_waits_for_approval_again(self):
        rep = self.practorum(ReplanPlanner(self.marker)).run("f1 :: one :: writefile a.txt = a", approve=True)
        self.assertEqual(rep.status, "awaiting_approval")
        (self.space / "run.approved").write_text("1")   # what the app's Approve leaves
        rep = self.practorum(ReplanPlanner(self.marker)).resume(self.space)
        self.assertEqual(rep.status, "awaiting_approval", rep.reason)
        self.assertFalse(self.marker.exists(), "the command the user never saw ran")
        self.assertFalse((self.space / "run.approved").exists(), "the app shows the plan as waiting again")
        ready = [r for r in sorted(_records(self.space), key=lambda r: r["ts"]) if r["event"] == "plan_ready"]
        self.assertEqual(len(ready), 2)
        self.assertIn(f"touch {shlex.quote(str(self.marker))}", ready[-1]["commands"])
        self.assertIn("f1b", [f["id"] for f in json.loads((self.space / "documents" / "features.json").read_text())["features"]])
        rep = self.practorum(ReplanPlanner(self.marker)).resume(self.space)   # approved: now it builds
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertTrue(self.marker.exists())


class ShellSyntaxTest(RepoCase):
    def test_plain_commands_are_fine(self):
        from practorum.validator import shell_syntax
        for ok in ("python3 -m pytest -q", "npm test", "python3 -c pass", 'grep -q "a | b; c" notes.txt',
                   "python3 -m unittest tests.test_x", "cargo test --lib", "./run-tests.sh --fast"):
            self.assertIsNone(shell_syntax(ok), ok)

    def test_shell_only_pieces_are_named(self):
        from practorum.validator import shell_syntax
        for bad in ('test "$(cat h.txt)" = "h"', "cat a.txt | grep b", "npm run build && npm test",
                    "make; make test", "pytest > out.txt", "pytest 2>&1", "echo `date`",
                    "test -n $HOME", "CI=1 npm test", "sleep 1 &"):
            self.assertIsNotNone(shell_syntax(bad), bad)

    def test_the_planner_is_told_the_rule(self):
        from practorum.engine import cli_agent
        self.assertIn("without a shell", cli_agent._PLAN_PROMPT)


class ReadOnlyRolesTest(RepoCase):
    def test_a_plan_without_a_yes_is_told_from_one_that_has_it(self):
        from practorum.runner import never_approved
        ev = lambda *names: [{"event": n} for n in names]
        for no in (("plan_ready",), ("plan_ready", "run_failed"), ("plan_ready", "resume_start", "run_failed", "plan_ready", "run_failed")):
            self.assertTrue(never_approved(ev(*no)), no)
        for yes in ((), ("run_done",), ("plan_ready", "resume_start"), ("plan_ready", "plan_revise", "plan_ready", "resume_start", "run_failed")):
            self.assertFalse(never_approved(ev(*yes)), yes)

    def test_planner_and_reviewer_cannot_write(self):
        flag = "--dangerously-skip-permissions"
        self.assertNotIn(flag, CLAUDE_CODE.read_argv(None))          # plan + review: read only
        read = CLAUDE_CODE.read_argv(None)   # nor by the mode and the allow rules of the user's own settings
        self.assertEqual(read[read.index("--permission-mode") + 1], "dontAsk")
        self.assertIn("--tools=Read,Grep,Glob,ToolSearch", read)
        self.assertIn(flag, CLAUDE_CODE.write_argv(None))
        self.assertIn(flag, CLAUDE_CODE.stream_argv(None))           # the build, after approval
        read = CODEX.read_argv(None)
        self.assertEqual(read[read.index("--sandbox") + 1], "read-only")

    def test_record_times_keep_their_order_inside_one_second(self):
        # the app sorts records from several sessions by time: approve can follow the plan within a second
        space = ContextSpace.create(self.space, {})
        space.append_record("s", {"event": "x"})
        ts = _records(self.space)[0]["ts"]
        self.assertRegex(ts, r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$")


if __name__ == "__main__":
    import unittest
    unittest.main()
