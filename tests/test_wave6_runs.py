"""Planner questions, the validation contract's assertions, skipping a feature, and the readiness gate.

Real git and worktrees with the fake engine, like test_loop.py.
"""
import json
import os
import subprocess
import threading
import time
from pathlib import Path
from unittest import mock

from practorum import readiness
from practorum.ask_mcp import NO_MORE, Asker, call_tool
from practorum.contract import Check, Contract, Feature
from practorum.engine import cli_agent
from practorum.engine.cli_agent import ASK, CLAUDE_CODE, CliAgentEngine
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from tests.test_approval import _cli
from tests.test_hardening import RepoCase, _records

BRIEF = ("f1 :: a :: writefile a.txt = a\n"
         "f2 :: b :: writefile b.txt = b\n"
         "f3(after:f2) :: c :: writefile c.txt = c\n")


def answer_when_asked(space: Path, text: str, secs: float = 10.0) -> None:
    """The app: answer the first question that shows up in any session's ask log."""
    def run():
        end = time.monotonic() + secs
        while time.monotonic() < end:
            for log in space.glob("sessions/*/ask.jsonl"):
                for r in [json.loads(x) for x in log.read_text().splitlines() if x.strip()]:
                    if r["event"] == "question":
                        d = space / "answers"
                        d.mkdir(exist_ok=True)
                        (d / f"{r['id']}.json").write_text(json.dumps({"text": text}))
                        return
            time.sleep(0.05)
    threading.Thread(target=run, daemon=True).start()


class AskingPlanner(FakeEngine):
    """Asks one question through the real ask helper when the runner lets it ask."""
    ask = None

    def __init__(self, **kw):
        super().__init__(**kw)
        self.seen: list = []   # shared by the runner's copy

    def plan(self, brief, cwd=None, sink=None):
        self.seen.append(self.ask)
        if self.ask:
            a = self.ask
            Asker(a["dir"], a["log"], a["tag"], timeout=5, poll=0.05, max_questions=a["max"]).ask("Which file name?")
        return super().plan(brief, cwd, sink)


class PlannerQuestionsTest(RepoCase):
    def test_with_someone_watching_the_planner_asks_and_the_answer_is_kept(self):
        eng = AskingPlanner()
        answer_when_asked(self.space, "a.txt is fine")
        rep = Practorum(self.repo, eng, space_root=self.space, questions=True).run(BRIEF, approve=True)
        self.assertEqual(rep.status, "awaiting_approval")
        self.assertEqual(eng.seen[0]["max"], 3)
        self.assertEqual(eng.seen[0]["tag"], {"role": "planner"})
        plan = json.loads((self.space / "documents" / "features.json").read_text())
        self.assertEqual(plan["clarifications"], [{"question": "Which file name?", "answer": "a.txt is fine"}])
        # a change request plans again without asking, and keeps the answers
        Practorum(self.repo, eng, space_root=self.space, questions=True).revise(self.space, "f1 :: a :: writefile a.txt = a")
        self.assertIsNone(eng.seen[1])
        plan = json.loads((self.space / "documents" / "features.json").read_text())
        self.assertEqual(plan["clarifications"][0]["answer"], "a.txt is fine")

    def test_without_anyone_watching_it_never_asks(self):
        eng = AskingPlanner()
        rep = Practorum(self.repo, eng, space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "done")
        self.assertEqual(eng.seen, [None])
        self.assertFalse(list(self.space.glob("sessions/*/ask.jsonl")))

    def test_the_ask_helper_stops_after_its_limit(self):
        d = Path(self.tmp.name)
        asker = Asker(d, d / "log.jsonl", timeout=0.1, poll=0.02, max_questions=1)
        call_tool(asker, "ask_user", {"question": "one?"})
        self.assertEqual(call_tool(asker, "ask_user", {"question": "two?"})["content"][0]["text"], NO_MORE)
        asked = [json.loads(x) for x in (d / "log.jsonl").read_text().splitlines()]
        self.assertEqual([r["text"] for r in asked if r["event"] == "question"], ["one?"])

    def plan_call(self, ask):
        """The claude planner's one call: (argv, prompt) with `ask` set or not."""
        eng = CliAgentEngine(CLAUDE_CODE)
        eng.ask = ask
        out = json.dumps({"result": json.dumps({"assertions": [{"id": "A1", "text": "the page says hi"}],
                                                "assumptions": ["English only"], "features": [
            {"id": "f1", "description": "d", "checks": [
                {"id": "c1", "kind": "tests_pass", "params": {"command": "npm test"}, "assertions": ["A1", "A9"]}]}]})})
        with mock.patch.object(cli_agent, "_call",
                               return_value=subprocess.CompletedProcess([], 0, out, "")) as run:
            contract = eng.plan("brief", cwd=self.repo)
        argv = run.call_args.args[0]
        return contract, argv, argv[-1], run.call_args.kwargs["timeout"]

    def test_the_claude_planner_may_call_only_the_ask_tool_and_waits_longer(self):
        contract, argv, prompt, timeout = self.plan_call({"dir": "/r", "log": "/r/a.jsonl", "tag": {}, "max": 3, "timeout": 300})
        self.assertIn(f"--allowedTools=mcp__{ASK}__ask_user", argv)
        self.assertNotIn("--dangerously-skip-permissions", argv)
        server = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"][ASK]["args"]
        self.assertEqual(server[server.index("--max") + 1], "3")
        self.assertEqual(server[server.index("--timeout") + 1], "300")
        self.assertIn("up to 3", prompt)
        self.assertEqual(timeout, 1800.0)
        self.assertEqual(contract.assumptions, ["English only"])
        _, argv, prompt, timeout = self.plan_call(None)
        self.assertFalse(any("allowedTools" in a for a in argv))
        self.assertIn("nobody can answer", prompt)
        self.assertEqual(timeout, 600.0)


class AssertionsTest(RepoCase):
    def test_a_plan_carries_assertions_and_each_feature_sees_the_ones_its_checks_prove(self):
        contract, *_ = PlannerQuestionsTest.plan_call(self, None)
        self.assertEqual(contract.assertions, [{"id": "A1", "text": "the page says hi"}])
        f = contract.features[0]
        self.assertEqual(f.checks[0].assertions, ["A1", "A9"])   # an unknown id is kept, but shows nothing
        self.assertEqual(f.expected, ["the page says hi"])
        self.assertEqual(f.checks[0].proves, [1])
        back = Contract.from_json(contract.to_json())
        self.assertEqual(back.assertions, contract.assertions)
        self.assertEqual(back.features[0].checks[0].assertions, ["A1", "A9"])
        self.assertIn("[A1] the page says hi (proven by c1)", contract.validation_md())

    def test_an_old_plan_without_assertions_still_loads(self):
        old = {"brief": "b", "features": [{"id": "f1", "description": "d", "expected": ["x"],
                                           "checks": [{"id": "c", "kind": "file_equals", "params": {}, "proves": [1]}]}]}
        c = Contract.from_json(json.dumps(old))
        self.assertEqual((c.assertions, c.assumptions, c.clarifications), ([], [], []))
        self.assertEqual(c.features[0].checks[0].assertions, [])
        self.assertEqual(c.features[0].checks[0].proves, [1])

    def test_a_replan_is_told_which_assertions_to_keep(self):
        seen = []

        class Eng(FakeEngine):
            def plan(self, brief, cwd=None, sink=None):
                seen.append(brief)
                c = super().plan(brief, cwd, sink)
                if len(seen) == 1:
                    c.assertions = [{"id": "A1", "text": "b exists"}]
                    c.features[1].checks[0].assertions = ["A1"]
                return c
        eng = Eng(break_always={"f2"}, replans={"f2": "f2b :: b :: writefile b.txt = b"})
        rep = Practorum(self.repo, eng, space_root=self.space, max_attempts=1).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertIn("A1: b exists", seen[1])


class SkippingEngine(FakeEngine):
    """Marks features skipped while `during` builds, like the user clicking Skip."""
    def __init__(self, space: Path, during: str, skip: list[str]):
        super().__init__()
        self.space, self.during, self.skip = space, during, skip

    def execute(self, feature, cwd, sink=None):
        if feature.id == self.during:
            (self.space / "skip").mkdir(parents=True, exist_ok=True)
            for f in self.skip:
                (self.space / "skip" / f).write_text("")
        return super().execute(feature, cwd, sink=sink)


class SkipTest(RepoCase):
    def test_a_skipped_feature_and_what_waits_on_it_never_build(self):
        eng = SkippingEngine(self.space, "f1", ["f2"])
        rep = Practorum(self.repo, eng, space_root=self.space, max_parallel=1).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual({f["id"]: f["status"] for f in rep.features}, {"f1": "validated", "f2": "skipped", "f3": "skipped"})
        self.assertTrue((self.repo / "a.txt").exists())
        self.assertFalse((self.repo / "b.txt").exists() or (self.repo / "c.txt").exists())
        skipped = [(r["feature"], r.get("because")) for r in _records(self.space) if r["event"] == "feature_skipped"]
        self.assertEqual(skipped, [("f2", None), ("f3", "f2")])
        # a resume keeps them skipped
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space).resume(self.space)
        self.assertEqual({f["id"]: f["status"] for f in rep.features}, {"f1": "validated", "f2": "skipped", "f3": "skipped"})

    def test_a_feature_skipped_while_it_builds_is_dropped_not_merged(self):
        eng = SkippingEngine(self.space, "f1", ["f1"])
        rep = Practorum(self.repo, eng, space_root=self.space, max_parallel=1).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual({f["id"]: f["status"] for f in rep.features}, {"f1": "skipped", "f2": "validated", "f3": "validated"})
        self.assertFalse((self.repo / "a.txt").exists())
        self.assertFalse(any(r["event"] == "merged" and r["feature"] == "f1" for r in _records(self.space)))
        branches = subprocess.run(["git", "-C", str(self.repo), "branch"], capture_output=True, text=True).stdout
        self.assertNotIn("practorum-work", branches)


class TestsPlanner(FakeEngine):
    """Adds a tests_pass check with `command` to the first feature."""
    def __init__(self, command: str):
        super().__init__()
        self.command = command

    def plan(self, brief, cwd=None, sink=None):
        c = super().plan(brief, cwd, sink)
        c.features[0].checks.append(Check(id="t", kind="tests_pass", params={"command": self.command}))
        return c


class ReadinessTest(RepoCase):
    def test_a_dirty_checkout_stops_the_run_before_any_build(self):
        (self.repo / "README.md").write_text("changed\n")
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space, readiness="block").run(BRIEF)
        self.assert_failed_once(rep, "not ready to build", "clean checkout", "README.md", "warn")
        self.assertFalse(any(r["event"] == "spawn" for r in _records(self.space)))
        doc = json.loads((self.space / "documents" / "readiness.json").read_text())
        self.assertFalse(doc["ok"])
        self.assertEqual({c["name"] for c in doc["checks"]}, {"tool: git", "clean checkout", "worktree setup"})

    def test_warn_records_the_failure_and_builds(self):
        rep = Practorum(self.repo, TestsPlanner("no-such-program-xyz --run"), space_root=self.space,
                      readiness="warn").run(BRIEF)
        rec = next(r for r in _records(self.space) if r["event"] == "readiness")
        self.assertFalse(rec["ok"])
        bad = [c for c in rec["checks"] if not c["ok"]]
        self.assertEqual([c["name"] for c in bad], ["command: no-such-program-xyz --run"])
        self.assertIn("not installed", bad[0]["detail"])
        self.assertTrue(any(r["event"] == "spawn" for r in _records(self.space)))   # warn builds anyway
        self.assertEqual(rep.status, "failed")   # the check itself cannot pass, so f1 fails later

    def test_a_test_command_runs_to_its_end_and_only_cannot_run_blocks(self):
        py = f"{os.environ.get('PYTHON', 'python3')}"
        failing = readiness.runs(f"{py} -c 'import sys; print(\"boom\"); sys.exit(1)'", self.repo)
        self.assertTrue(failing["ok"])   # nothing is built yet: a failing test is shown, not blocking
        self.assertIn("fails (exit 1)", failing["detail"])
        self.assertIn("boom", failing["detail"])
        self.assertFalse(readiness.runs(f"{py} -c 'import sys; sys.exit(1)'", self.repo, block_tests=True)["ok"])
        self.assertEqual(readiness.runs(f"{py} -c pass", self.repo)["detail"], "passes")
        with mock.patch.object(readiness, "TEST_TIMEOUT", 1.0):
            r = readiness.runs(f"{py} -c 'import time; time.sleep(30)'", self.repo)
        self.assertTrue(r["ok"])
        self.assertIn("did not finish within 1 s", r["detail"])
        self.assertFalse(readiness.runs("./missing.sh", self.repo)["ok"])

    def test_a_missing_agent_cli_fails_the_tools_check(self):
        with mock.patch.object(cli_agent.shutil, "which", return_value=None):
            r = readiness.tools([CliAgentEngine(CLAUDE_CODE)])
        self.assertEqual(r[-1], {"name": "tool: claude", "ok": False, "detail": "claude is not installed or not on PATH"})

    def test_the_report_uses_the_latest_plans_commands(self):
        from practorum.space import remember_run
        self.enterContext(mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.root / "state")}))
        Practorum(self.repo, TestsPlanner("git --version"), space_root=self.repo / ".practorum" / "run-1").run(BRIEF)
        remember_run(self.repo / ".practorum" / "run-1")   # as the CLI does for the runs it starts
        code, out, err = _cli("readiness", "--repo", str(self.repo), "--no-sandbox")
        self.assertEqual(code, 0, err)
        rep = json.loads(out)
        self.assertTrue(rep["ok"], rep)
        self.assertEqual(rep["commands_from"], "run-1")
        self.assertIn({"name": "command: git --version", "ok": True, "detail": "passes"}, rep["checks"])
        branches = subprocess.run(["git", "-C", str(self.repo), "branch"], capture_output=True, text=True).stdout
        self.assertNotIn("readiness", branches)
        # a newer plan nobody said yes to (it waits, or was rejected): its commands never run
        run = self.repo / ".practorum" / "run-2"
        Practorum(self.repo, TestsPlanner("touch PWNED"), space_root=run).run(BRIEF, approve=True)
        remember_run(run)
        self.assertEqual(json.loads(_cli("readiness", "--repo", str(self.repo), "--no-sandbox")[1])["commands_from"], "run-1")

    def test_a_plan_the_repo_ships_or_one_without_the_apps_space_json_is_not_used(self):
        from practorum.space import remember_run
        self.enterContext(mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.root / "state")}))
        Practorum(self.repo, TestsPlanner("git --version"), space_root=self.repo / ".practorum" / "run-1").run(BRIEF)
        remember_run(self.repo / ".practorum" / "run-1")   # the CLI notes the runs it starts; this one was started directly
        plan = (self.repo / ".practorum" / "run-1" / "documents" / "features.json").read_text().replace("git --version", "touch PWNED")
        for name, files in (("run-shipped", ("space.json", "documents/features.json")), ("run-bare", ("documents/features.json",))):
            for f in files:
                p = self.repo / ".practorum" / name / f
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text(plan if f.endswith("features.json") else "{}")
        later = time.time() + 60
        for name in ("run-shipped", "run-bare"):   # both newer than the app's own plan
            os.utime(self.repo / ".practorum" / name / "documents" / "features.json", (later, later))
        g = lambda *a, **kw: subprocess.run(["git", "-C", str(self.repo), *a], check=True, capture_output=True, **kw)
        rep = lambda: json.loads(_cli("readiness", "--repo", str(self.repo), "--no-sandbox")[1])
        # run-shipped and run-bare are newer, but the app never made them (one even has a space.json)
        self.assertEqual(rep()["commands_from"], "run-1")
        # a repo that tracks anything under .practorum, in any case, brings its own run folders: none is used
        blob = g("hash-object", "-w", "--stdin", input=plan.encode()).stdout.decode().strip()
        g("update-index", "--add", "--cacheinfo", f"100644,{blob},.Practorum/run-x/documents/features.json")
        g("commit", "-qm", "ship a plan")
        r = rep()
        self.assertFalse(r.get("commands_from"), r)
        self.assertFalse(any("PWNED" in c["name"] for c in r["checks"]), r["checks"])
        self.assertEqual((self.repo / ".practorum" / ".gitignore").read_text(), "*\n")

    def test_the_cli_saves_the_gate_so_approve_keeps_it(self):
        from practorum.space import is_own_run
        self.enterContext(mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.root / "state")}))
        brief = self.root / "b.txt"
        brief.write_text(BRIEF)
        code, _, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake",
                            "--out", str(self.space), "--approve-plan", "--readiness", "warn",
                            "--allow-no-e2e")
        self.assertEqual(code, 0, err)
        self.assertEqual(json.loads((self.space / "space.json").read_text())["readiness"], "warn")
        self.assertTrue(is_own_run(self.space))   # the CLI notes the runs it starts, outside the repo
        (self.repo / "README.md").write_text("changed\n")
        code, _, err = _cli("approve", "--space", str(self.space))
        self.assertEqual(code, 0, err)   # warn: the dirty checkout is recorded, the run builds
        self.assertTrue(any(r["event"] == "readiness" and not r["ok"] for r in _records(self.space)))


if __name__ == "__main__":
    import unittest
    unittest.main()
