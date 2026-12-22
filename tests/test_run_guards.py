"""Run guards: the required end-to-end check, the builder's issues, architecture notes, the inactivity
timeout, the USD budget and a skill per feature.

Real git and worktrees with the fake engine; stub backends or stubbed calls where the agent CLI's input matters.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

from practorum.budget import Budget, BudgetExceeded
from practorum.contract import Check, Feature
from practorum.engine.cli_agent import CLAUDE_CODE, Backend, CliAgentEngine, build_prompt
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from practorum.space import ContextSpace

sys.path.insert(0, str(Path(__file__).parent))
from test_approval import _cli   # noqa: E402
from test_milestones import Base, records   # noqa: E402

BRIEF = "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile b.txt = b\n"
PLAN = {"features": [{"id": "f1", "description": "d", "checks": [
    {"kind": "file_contains", "params": {"path": "a.txt", "needle": "a"}}]}]}


def planner(plan: dict, seen: list | None = None) -> CliAgentEngine:
    """A claude-code engine whose agent call returns `plan`; `seen` gets each prompt."""
    eng, seen = CliAgentEngine(CLAUDE_CODE), seen if seen is not None else []
    eng._run = lambda prompt, cwd, **kw: (seen.append(prompt) or json.dumps(plan))
    return eng


class EndToEndCheckTest(Base):
    def test_a_plan_without_one_fails_early_with_a_clear_reason(self):
        eng = FakeEngine()
        rep = Practorum(self.repo, eng, space_root=self.space, require_e2e=True).run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("no end-to-end check", rep.reason)
        self.assertIn("--allow-no-e2e", rep.reason)
        self.assertFalse((self.repo / "a.txt").exists(), "nothing is built")

    def test_a_user_test_or_a_whole_repo_check_counts(self):
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space, require_e2e=True).run(BRIEF + "test :: see b.txt\n")
        self.assertEqual(rep.status, "done", rep.reason)
        from test_milestones import MilestonePlanner, PASSES
        rep = Practorum(self.repo, MilestonePlanner({}, PASSES), space_root=Path(self.tmp.name) / "s2",
                      require_e2e=True).run(BRIEF.replace("a.txt", "c.txt").replace("b.txt", "d.txt"))
        self.assertEqual(rep.status, "done", rep.reason)

    def test_the_setting_allows_a_plan_without_one(self):
        self.assertEqual(Practorum(self.repo, FakeEngine(), space_root=self.space).run(BRIEF).status, "done")

    def test_the_planner_is_told_only_when_it_is_required(self):
        seen = []
        eng = planner(PLAN, seen)
        Practorum(self.repo, eng, space_root=self.space, require_e2e=True).run("brief", approve=True)
        self.assertIn("End-to-end check (required)", seen[0])
        eng2 = planner(PLAN, seen)
        Practorum(self.repo, eng2, space_root=Path(self.tmp.name) / "s2").run("brief", approve=True)
        self.assertNotIn("End-to-end check (required)", seen[1])

    def test_the_cli_requires_it_unless_allowed_and_saves_the_choice(self):
        brief = Path(self.tmp.name) / "brief.txt"
        brief.write_text(BRIEF)
        code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--out", str(self.space))
        self.assertEqual(code, 1)
        self.assertIn("no end-to-end check", json.loads(out)["reason"])
        other = Path(self.tmp.name) / "s2"
        code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--out", str(other), "--allow-no-e2e")
        self.assertEqual(code, 0, out + err)
        self.assertIs(json.loads((other / "space.json").read_text())["allow_no_e2e"], True)


class IssuesFoundTest(Base):
    def test_an_unresolved_issue_fails_the_attempt_with_its_text(self):
        eng = FakeEngine(handoffs={"f1": {"issues_found": ["the cache is unresolved after a restart"]}})
        rep = Practorum(self.repo, eng, space_root=self.space, max_attempts=2).run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("the cache is unresolved after a restart", rep.reason)
        reviews = [r for r in records(rep.space) if r.get("event") == "issue_review"]
        self.assertEqual([r["ok"] for r in reviews], [False, False])
        self.assertEqual(reviews[0]["results"][0]["issue"], "the cache is unresolved after a restart")
        self.assertFalse((self.repo / "a.txt").exists(), "it never merged")

    def test_handled_issues_let_it_merge_and_the_reviewer_confirms_them(self):
        eng = FakeEngine(handoffs={"f1": {"issues_found": ["a typo in a comment"]}})
        rep = Practorum(self.repo, eng, space_root=self.space, validator_engine=FakeEngine(label="reviewer")).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        review = next(r for r in records(rep.space) if r.get("event") == "issue_review")
        self.assertEqual((review["by"], review["ok"], review["results"][0]["note"]), ("reviewer", True, "reviewer: handled"))

    def test_no_issues_no_review(self):
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space).run(BRIEF)
        self.assertFalse([r for r in records(rep.space) if r.get("event") == "issue_review"])

    def test_the_cli_reviewer_answers_per_issue_and_a_missing_answer_is_open(self):
        eng = CliAgentEngine(CLAUDE_CODE)
        seen = []
        eng._run = lambda prompt, cwd, **kw: (seen.append((prompt, kw)) or
                                              '{"results":[{"n":1,"handled":true,"note":"fixed in a.py"}]}')
        out = eng.review_issues(Feature(id="f1", description="d"), ["one", "two"], "/tmp")
        self.assertEqual([(r["issue"], r["ok"]) for r in out], [("one", True), ("two", False)])
        self.assertEqual(out[0]["note"], "fixed in a.py")
        self.assertIn("1. one\n2. two", seen[0][0])
        self.assertIs(seen[0][1]["write"], False, "a read-only review")


class NotesTest(Base):
    def test_the_plan_notes_are_saved_and_every_builder_prompt_has_them(self):
        prompts = []

        class Builder(CliAgentEngine):
            def _stream(self, argv, cwd, stdin_data, sink, **kw):
                prompts.append(argv[-1])
                spec = next(f for f in plan.features if f.id in argv[-1]).spec   # write what the fake plan asks
                (Path(cwd) / spec["path"]).write_text(spec["content"])
                return "done", ""
        plan = FakeEngine().plan(BRIEF)
        builder = Builder(CLAUDE_CODE)
        rep = Practorum(self.repo, builder, planner_engine=FakeEngine(), space_root=self.space, sandbox=False).run(
            BRIEF + "notes :: Use only the standard library.\n")
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(ContextSpace(rep.space).get_document("notes.md"), "Use only the standard library.\n")
        self.assertEqual(len(prompts), 2)
        self.assertTrue(all("Use only the standard library." in p for p in prompts))

    def test_the_cli_planner_reads_notes_and_the_prompt_asks_for_them(self):
        seen = []
        c = planner({**PLAN, "notes": "## Layout\nsrc/ holds the code"}, seen).plan("brief")
        self.assertEqual(c.notes, "## Layout\nsrc/ holds the code")
        self.assertIn('"notes"', seen[0])
        self.assertEqual(planner({**PLAN, "notes": 5}).plan("brief").notes, "")

    def test_a_resumed_contract_keeps_the_saved_notes(self):
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space).run(BRIEF + "notes :: keep me\n", approve=True)
        Practorum(self.repo, FakeEngine(), space_root=self.space).resume(rep.space)
        self.assertEqual(ContextSpace(rep.space).get_document("notes.md"), "keep me\n")


class InactivityTest(unittest.TestCase):
    def engine(self, script: str, idle: float) -> CliAgentEngine:
        argv = lambda m: [sys.executable, "-c", script]
        eng = CliAgentEngine(Backend(name="stub", read_argv=argv, write_argv=argv, stream_argv=argv,
                                     stream_kind="text", prompt_via="stdin", parse=lambda o: o))
        eng.idle_timeout = idle
        return eng

    def test_a_build_with_no_output_for_the_limit_is_stopped(self):
        eng = self.engine("import sys,time; sys.stdin.read(); print('start', flush=True); time.sleep(30)", 0.6)
        with self.assertRaisesRegex(RuntimeError, r"no progress for 0\.01 minutes"):
            eng.execute(Feature(id="f", description="d"), ".")

    def test_output_keeps_it_going_and_an_open_question_is_not_idle(self):
        eng = self.engine("import sys,time; sys.stdin.read()\nfor i in range(4): print(i, flush=True); time.sleep(0.3)", 0.6)
        self.assertEqual(eng.execute(Feature(id="f", description="d"), "."), "3")
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "ask.jsonl"
            log.write_text(json.dumps({"event": "question", "id": "q-1", "text": "which?"}) + "\n")
            eng = self.engine("import sys,time; sys.stdin.read(); time.sleep(1.2); print('done', flush=True)", 0.4)
            eng.ask = {"dir": d, "log": str(log), "tag": {}}
            self.assertEqual(eng.execute(Feature(id="f", description="d"), "."), "done")

    def test_the_cli_saves_the_setting_and_the_builder_gets_it(self):
        from practorum import cli
        eng, _, _ = cli._engines({"engine": "claude-code", "idle_minutes": 3})
        self.assertEqual(eng.idle_timeout, 180)
        self.assertEqual(cli._engines({"engine": "claude-code"})[0].idle_timeout, 600)


class Costly(FakeEngine):
    """Every build reports what it cost, like the claude CLI's result record."""
    def execute(self, feature, cwd, sink=None):
        if sink:
            sink({"event": "usage", "input_tokens": 1, "cached_tokens": 0, "output_tokens": 1, "cost_usd": 1.0})
        return super().execute(feature, cwd, sink)


class UsdBudgetTest(Base):
    BRIEF3 = BRIEF + "f3 :: c :: writefile c.txt = c\n"

    def test_the_budget_counts_cost_and_stops_when_over(self):
        b = Budget(max_usd=1.5)
        b.add_cost(1.0)
        b.check()
        b.add_cost(1.0)
        with self.assertRaisesRegex(BudgetExceeded, r"cost budget exceeded \(\$2\.00 of \$1\.50\)"):
            b.check()
        self.assertEqual(Budget().remaining().get("usd"), None)

    def test_a_run_stops_like_the_step_budget_when_its_cost_is_over(self):
        rep = Practorum(self.repo, Costly(), space_root=self.space, max_parallel=1,
                      budget=Budget(max_usd=1.5)).run(self.BRIEF3)
        self.assertEqual(rep.status, "failed")
        self.assertIn("cost budget exceeded", rep.reason)
        self.assertIn("--budget-usd", rep.reason)
        self.assertFalse((self.repo / "c.txt").exists(), "the third build never started")

    def test_resume_counts_what_the_run_already_cost(self):
        rep = Practorum(self.repo, Costly(), space_root=self.space, budget=Budget(max_usd=10)).run(self.BRIEF3, approve=True)
        sp = ContextSpace(rep.space)
        sp.append_record("earlier", {"event": "usage", "cost_usd": 9.5})
        again = Practorum(self.repo, Costly(), space_root=self.space, max_parallel=1, budget=Budget(max_usd=10)).resume(rep.space)
        self.assertEqual(again.status, "failed")
        self.assertIn("cost budget exceeded", again.reason)

    def test_the_cli_takes_and_saves_it(self):
        brief = Path(self.tmp.name) / "brief.txt"
        brief.write_text(BRIEF)
        code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--out", str(self.space),
                              "--allow-no-e2e", "--budget-usd", "2.5", "--approve-plan")
        self.assertEqual(code, 0, err)
        self.assertEqual(json.loads((self.space / "space.json").read_text())["budget_usd"], 2.5)


class CostThenMore(FakeEngine):
    """Three builds at once each report a cost, then go on streaming; `finished` counts those that got to the end."""
    def __init__(self):
        super().__init__()
        import threading
        self.together, self.finished = threading.Barrier(3, timeout=10), []

    def execute(self, feature, cwd, sink=None):
        sink({"event": "usage", "input_tokens": 1, "cached_tokens": 0, "output_tokens": 1, "cost_usd": 1.0})
        self.together.wait()   # all three have reported before any goes on
        sink({"event": "reasoning", "text": "still working"})
        self.finished.append(feature.id)
        return super().execute(feature, cwd, sink)


class CostCapMidBatchTest(Base):
    def test_the_cost_cap_stops_the_builds_of_a_batch_that_passes_it(self):
        eng = CostThenMore()
        rep = Practorum(self.repo, eng, space_root=self.space, max_parallel=3, budget=Budget(max_usd=1.5)).run(
            BRIEF + "f3 :: c :: writefile c.txt = c\n")
        self.assertEqual(rep.status, "failed")
        self.assertIn("cost budget exceeded", rep.reason)
        self.assertEqual(eng.finished, [], "a build went on after the cap was passed")

    def test_a_step_budget_says_the_steps_used_still_count(self):
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space, budget=Budget(max_steps=1)).run(BRIEF)
        self.assertIn("step budget exceeded", rep.reason)
        self.assertIn("the steps used so far still count, so raise the step cap", rep.reason)


class StepsKeptTest(Base):
    """PY-16: the steps a run used are kept in it, so a resume goes on counting; a raised cap lets it go on."""

    def steps(self) -> int:
        return ContextSpace(self.space).meta()["used_steps"]

    def go(self, cap: int):
        return Practorum(self.repo, FakeEngine(), space_root=self.space, budget=Budget(max_steps=cap)).resume(self.space)

    def test_a_resume_counts_the_steps_used_before_and_a_raised_cap_goes_on(self):
        first = Practorum(self.repo, FakeEngine(), space_root=self.space, max_parallel=1,
                        budget=Budget(max_steps=2)).run(BRIEF)
        self.assertIn("step budget exceeded (3/2)", first.reason)
        self.assertEqual(self.steps(), 2, "the plan and f1; the step the cap refused never ran")
        again = self.go(2)
        self.assertEqual(again.status, "failed")
        self.assertIn("step budget exceeded (3/2)", again.reason, "a resume does not start a new step budget")
        self.assertEqual(self.steps(), 2)
        done = self.go(3)
        self.assertEqual(done.status, "done", done.reason)
        self.assertEqual(self.steps(), 3)

    def test_a_parallel_batch_is_cut_to_the_steps_left_so_no_feature_that_never_ran_is_charged(self):
        brief = BRIEF + "f3 :: c :: writefile c.txt = c\nf4 :: d :: writefile d.txt = d\n"
        first = Practorum(self.repo, FakeEngine(), space_root=self.space, max_parallel=4,
                        budget=Budget(max_steps=3)).run(brief)
        self.assertIn("step budget exceeded (4/3)", first.reason)
        self.assertEqual(self.steps(), 3, "the plan and the two features that built")
        built = [r["feature"] for r in records(self.space) if r.get("event") == "merged"]
        self.assertEqual(sorted(built), ["f1", "f2"])
        again = Practorum(self.repo, FakeEngine(), space_root=self.space, max_parallel=4,
                        budget=Budget(max_steps=4)).resume(self.space)
        self.assertIn("step budget exceeded (5/4)", again.reason, "one more step builds one more feature")
        self.assertEqual(self.steps(), 4)
        done = Practorum(self.repo, FakeEngine(), space_root=self.space, max_parallel=4,
                       budget=Budget(max_steps=5)).resume(self.space)
        self.assertEqual(done.status, "done", done.reason)
        self.assertEqual(self.steps(), 5, "each feature charged once")

    def test_revising_a_waiting_plan_is_not_charged(self):
        Practorum(self.repo, FakeEngine(), space_root=self.space, budget=Budget(max_steps=1)).run(BRIEF, approve=True)
        self.assertEqual(self.steps(), 1)
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space, budget=Budget(max_steps=1)).revise(self.space, BRIEF)
        self.assertEqual(rep.status, "awaiting_approval", rep.reason)
        self.assertEqual(self.steps(), 1, "the revision at the cap keeps the user's feedback and costs no step")

    def test_approve_with_a_new_cap_saves_it_and_resumes(self):
        from test_approval import _own
        _own(self.space)
        Practorum(self.repo, FakeEngine(), space_root=self.space, max_parallel=1, budget=Budget(max_steps=2),
                config={"repo": str(self.repo), "engine": "fake", "budget_steps": 2}).run(BRIEF)
        code, _, err = _cli("approve", "--space", str(self.space), "--budget-steps", "0")
        self.assertEqual(code, 2)
        self.assertIn("at least 1", err)
        code, out, err = _cli("approve", "--space", str(self.space), "--budget-steps", "4")
        self.assertEqual(code, 0, out + err)
        meta = ContextSpace(self.space).meta()
        self.assertEqual((meta["budget_steps"], meta["used_steps"]), (4, 3), "the new cap is the run's from now on")


class BranchTest(Base):
    def git(self, *a):
        import subprocess
        return subprocess.run(["git", "-C", str(self.repo), *a], check=True, capture_output=True, text=True).stdout.strip()

    def test_a_branch_switch_while_a_feature_builds_ends_the_run_before_it_merges(self):
        self.git("branch", "hotfix")
        repo, git = self.repo, self.git

        class Switcher(FakeEngine):
            def execute(self, feature, cwd, sink=None):
                if feature.id == "f1":
                    git("checkout", "-q", "hotfix")   # the user, in their own checkout
                return super().execute(feature, cwd, sink)
        rep = Practorum(repo, Switcher(), space_root=self.space).run("f1 :: a :: writefile a.txt = a\nf2(after:f1) :: b :: writefile b.txt = b")
        self.assertEqual(rep.status, "failed")
        self.assertIn("is on hotfix now, but this run merges into main", rep.reason)
        self.assertEqual(self.git("rev-list", "--count", "hotfix"), "1", "nothing was merged into the other branch")
        self.assertEqual(json.loads((self.space / "space.json").read_text())["branch"], "main")
        self.git("checkout", "-q", "main")
        again = Practorum(repo, FakeEngine(), space_root=self.space).resume(self.space)   # switched back: it goes on
        self.assertEqual(again.status, "done", again.reason)
        self.assertEqual(self.git("rev-list", "--count", "hotfix"), "1")

    def test_a_run_on_no_branch_does_not_start_and_goes_on_once_there_is_one(self):
        self.git("checkout", "-q", "--detach")
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space).run("f1 :: a :: writefile a.txt = a")
        self.assertEqual(rep.status, "failed")
        self.assertIn("detached HEAD", rep.reason)
        self.assertIn("git switch -c", rep.reason)
        self.git("checkout", "-q", "main")
        meta = ContextSpace(self.space)
        meta.update_meta(branch="HEAD")   # as an older engine saved it
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space).run("f1 :: a :: writefile a.txt = a")
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(meta.meta()["branch"], "main")
        self.assertEqual(self.git("show", "main:a.txt"), "a")

    def test_a_merge_waits_out_another_git_holding_the_index(self):
        import threading
        from practorum import gitutil
        self.git("checkout", "-q", "-b", "work")
        (self.repo / "w.txt").write_text("w")
        self.git("add", "w.txt")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "w")
        self.git("checkout", "-q", "main")
        lock = self.repo / ".git" / "index.lock"
        lock.write_text("")   # an IDE or a status poll, for a moment
        threading.Timer(0.5, lambda: lock.unlink()).start()
        gitutil.merge_ff_or_noff(self.repo, "work", "Merge work")
        self.assertTrue((self.repo / "w.txt").exists())

    def test_a_merge_that_lost_the_index_to_another_git_is_undone_and_tried_again(self):
        from unittest import mock
        from practorum import gitutil
        self.git("checkout", "-q", "-b", "work")
        (self.repo / "w.txt").write_text("w")
        self.git("add", "w.txt")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "w")
        self.git("checkout", "-q", "main")
        lock, looks = self.repo / ".git" / "index.lock", []
        lock.write_text("")   # taken between the look and the merge: git leaves its MERGE_HEAD behind

        def look(_):
            looks.append(1)
            if len(looks) == 2:
                lock.unlink()
        with mock.patch.object(gitutil, "_wait_for_index", look):
            gitutil.merge_ff_or_noff(self.repo, "work", "Merge work")
        self.assertTrue((self.repo / "w.txt").exists())
        self.assertEqual(self.git("log", "-1", "--format=%s"), "Merge work")


class StateFilesTest(Base):
    def test_a_torn_last_record_line_is_skipped(self):
        sp = ContextSpace.create(self.space, {})
        sp.append_record("s", {"event": "one"})
        with (sp.sessions / "s" / "records.jsonl").open("a") as f:
            f.write('{"event": "tw')   # a write cut off by a full disk or a Stop
        self.assertEqual([r["event"] for r in sp.read_records("s")], ["one"])

    def test_records_of_two_sessions_keep_their_order_when_merged(self):
        sp = ContextSpace.create(self.space, {})
        for n in range(200):   # a plan and its rejection can land within one millisecond
            sp.append_record("b-plan" if n % 2 else "a-reject", {"event": "e", "n": n})
        self.assertEqual([r["n"] for r in sp.all_records()], list(range(200)))

    def test_a_document_write_that_fails_keeps_the_old_file(self):
        from unittest import mock
        sp = ContextSpace.create(self.space, {})
        sp.put_document("features.json", '{"old": 1}')
        def torn(path, text):   # what open(..., "w") leaves when the disk is full or the engine is stopped
            path.open("w").close()
            raise OSError("disk full")
        with mock.patch.object(Path, "write_text", torn), self.assertRaises(OSError):
            sp.put_document("features.json", '{"new": 1}')
        self.assertEqual(sp.get_document("features.json"), '{"old": 1}')
        self.assertEqual([p.name for p in sp.documents.iterdir()], ["features.json"], "no temp file is left")


class SkillTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.home = Path(self.tmp.name) / "claude"
        for name, desc in (("pdf", "Read and write PDF files"), ("old", "Turned off")):
            d = self.home / "skills" / name
            d.mkdir(parents=True)
            (d / "SKILL.md").write_text(f"---\nname: {name}\ndescription: {desc}\n---\nbody\n")
        plug = Path(self.tmp.name) / "plug"
        (plug / "skills" / "charts").mkdir(parents=True)
        (plug / "skills" / "charts" / "SKILL.md").write_text("---\nname: charts\ndescription: >\n  Draw charts\n---\n")
        (self.home / "plugins").mkdir()
        (self.home / "plugins" / "installed_plugins.json").write_text(json.dumps(
            {"plugins": {"viz@m": [{"scope": "user", "installPath": str(plug)}]}}))
        (self.home / "settings.json").write_text(json.dumps({"skillOverrides": {"old": "off"}, "enabledPlugins": {"viz@m": True}}))
        os.environ["PRACTORUM_CLAUDE_HOME"] = str(self.home)

    def tearDown(self):
        os.environ.pop("PRACTORUM_CLAUDE_HOME", None)
        self.tmp.cleanup()

    def test_available_skills_leave_out_the_ones_turned_off(self):
        from practorum import skills
        got = {s["name"]: s["description"] for s in skills.available("claude-code") if not Path(s["path"]).is_relative_to(skills.STARTER)}
        self.assertEqual(got, {"pdf": "Read and write PDF files", "charts": "Draw charts"})
        self.assertEqual(skills.available("fake"), [])

    def test_the_planner_sees_the_skills_and_a_feature_keeps_a_real_one(self):
        seen = []
        plan = {"features": [dict(PLAN["features"][0], skill="pdf", instructions="Use pypdf."),
                             dict(PLAN["features"][0], id="f2", skill="made-up")]}
        c = planner(plan, seen).plan("brief")
        self.assertIn("- pdf: Read and write PDF files", seen[0])
        self.assertEqual(c.features[0].spec["skill"]["name"], "pdf")
        self.assertEqual(c.features[0].spec["instructions"], "Use pypdf.")
        self.assertNotIn("skill", c.features[1].spec, "a skill it made up is dropped")
        prompt = build_prompt(c.features[0])
        self.assertIn("Use the skill `pdf`", prompt)
        self.assertIn(str(self.home / "skills" / "pdf" / "SKILL.md"), prompt)
        self.assertIn("Instructions for this feature:\nUse pypdf.", prompt)


if __name__ == "__main__":
    unittest.main()
