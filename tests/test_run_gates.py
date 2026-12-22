"""The readiness gate's build and full test run with Build anyway, acknowledging left-undone notes, services
while the agent builds and during the gate, and a run's working folder.

Real git, worktrees and processes with the fake engine; services and worktree setup live in a temp PRACTORUM_STATE.
"""
import json
import os
import subprocess
import sys
from pathlib import Path
from unittest import mock

from practorum import readiness, services
from practorum.contract import Check
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from tests.test_approval import _cli
from tests.test_hardening import RepoCase, _commit, _records

BRIEF = "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile b.txt = b\n"
SERVE = f"{sys.executable} -m http.server $PORT --bind 127.0.0.1"
CALLS_WEB = ("python3 -c \"import os, urllib.request; "
             "print(urllib.request.urlopen('http://127.0.0.1:' + os.environ['PRACTORUM_PORT_WEB']).status)\"")


class TestsPlanner(FakeEngine):
    """Adds a tests_pass check with `command` to the first feature; remembers the folder it planned in."""
    def __init__(self, command: str, **kw):
        super().__init__(**kw)
        self.command, self.planned_in = command, None

    def plan(self, brief, cwd=None, sink=None):
        self.planned_in = cwd
        c = super().plan(brief, cwd, sink)
        if self.command:
            c.features[0].checks.append(Check(id="t", kind="tests_pass", params={"command": self.command}))
        return c


class StateCase(RepoCase):
    def setUp(self):
        super().setUp()
        self.enterContext(mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.root / "state")}))

    def services(self, *items):
        p = services.services_file(self.repo)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps({"services": list(items)}))

    def event(self, name):
        return [r for r in _records(self.space) if r.get("event") == name]


class BuildStepTest(StateCase):
    def steps(self, files: dict) -> list:
        d = self.root / f"d{len(list(self.root.iterdir()))}"
        for name, text in files.items():
            (d / name).parent.mkdir(parents=True, exist_ok=True)
            (d / name).write_text(text)
        return readiness.build_steps(d)

    def test_known_builds_are_found_conservatively(self):
        build = json.dumps({"scripts": {"build": "tsc"}})
        self.assertEqual(self.steps({"package.json": build, "package-lock.json": "{}"}), [["npm", "ci"], ["npm", "run", "build"]])
        self.assertEqual(self.steps({"package.json": build, "package-lock.json": "{}", "node_modules/x": ""}),
                         [["npm", "run", "build"]])   # the worktree setup copied the modules in: no install
        self.assertEqual(self.steps({"package.json": build, "yarn.lock": ""}), [["yarn", "install", "--frozen-lockfile"], ["yarn", "build"]])
        self.assertEqual(self.steps({"package.json": build, "pnpm-lock.yaml": ""}), [])   # its store is outside the sandbox
        self.assertEqual(self.steps({"package.json": json.dumps({"scripts": {"test": "x"}}), "package-lock.json": "{}"}), [])
        self.assertEqual(self.steps({"Cargo.toml": ""}), [["cargo", "build"]])
        self.assertEqual(self.steps({"Makefile": "all:\n\techo\nbuild:\n\techo\n"}), [["make", "build"]])
        self.assertEqual(self.steps({"Makefile": "install:\n\trm -rf /\n"}), [])   # never the default target
        self.assertEqual(self.steps({"pyproject.toml": ""})[0][1:], ["-m", "compileall", "-q", "."])
        self.assertEqual(self.steps({"README.md": ""}), [])

    def test_the_gate_builds_the_repo_in_its_worktree_and_a_broken_build_blocks(self):
        (self.repo / "pyproject.toml").write_text("[project]\nname = 'x'\n")
        (self.repo / "ok.py").write_text("x = 1\n")
        _commit(self.repo, "python project")
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space, readiness="block").run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        built = next(c for c in self.event("readiness")[0]["checks"] if c["name"].startswith("build: "))
        self.assertTrue(built["ok"], built)
        self.assertTrue(list(self.space.glob("evidence/readiness*/build.log")), "the build's output is kept")
        (self.repo / "bad.py").write_text("def broken(:\n")
        _commit(self.repo, "a syntax error")
        rep = Practorum(self.repo, FakeEngine(), space_root=self.root / "s2", readiness="block").run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("build: ", rep.reason)
        self.assertIn("exited 1", rep.reason)
        self.assertNotIn("bad.cpython", " ".join(os.listdir(self.repo)))   # it built in the gate's worktree, not here

    def test_a_build_that_runs_too_long_is_stopped(self):
        (self.repo / "Makefile").write_text("build:\n\tsleep 30\n")
        _commit(self.repo, "slow build")
        with mock.patch.object(readiness, "BUILD_TIMEOUT", 1.0):
            r = readiness.build(self.repo)
        self.assertFalse(r["ok"])
        self.assertIn("did not finish within 1 s", r["detail"])


class GateTestsAndProceedTest(StateCase):
    UNTIL_BUILT = "test -f a.txt"   # fails before f1 is built, passes after

    def test_a_failing_test_only_shows_unless_the_run_blocks_on_failing_tests(self):
        rep = Practorum(self.repo, TestsPlanner(self.UNTIL_BUILT), space_root=self.space, readiness="block").run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        cmd = next(c for c in self.event("readiness")[0]["checks"] if c["name"] == f"command: {self.UNTIL_BUILT}")
        self.assertTrue(cmd["ok"])
        self.assertIn("fails (exit 1)", cmd["detail"])
        rep = Practorum(self.repo, TestsPlanner("test -f c.txt"), space_root=self.root / "s2", readiness="block",
                      block_tests=True).run("f3 :: c :: writefile c.txt = c\n")   # a.txt is merged by now
        self.assertEqual(rep.status, "failed")
        self.assertIn("not ready to build", rep.reason)
        self.assertIn("Build anyway", rep.reason)

    def test_proceed_anyway_passes_a_blocked_gate_once_and_is_recorded(self):
        make = lambda **kw: Practorum(self.repo, TestsPlanner(self.UNTIL_BUILT), space_root=self.space, readiness="block",
                                    block_tests=True, **kw)
        self.assertEqual(make().run(BRIEF).status, "failed")
        self.assertEqual(make().resume(self.space).status, "failed")   # a plain resume runs the gate again
        rep = make(proceed=True).resume(self.space)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(len(self.event("readiness_override")), 1)
        self.assertTrue((self.space / "readiness.override").is_file())
        self.assertEqual(len(self.event("readiness")), 2, "the gate did not run on the resume that proceeded")

    def test_the_cli_saves_the_new_settings_and_approve_takes_proceed(self):
        brief = self.root / "b.txt"
        brief.write_text(BRIEF)
        (self.repo / "web").mkdir()
        (self.repo / "web" / ".keep").write_text("")
        _commit(self.repo, "web folder")
        code, _, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake", "--out",
                            str(self.space), "--approve-plan", "--allow-no-e2e", "--readiness-block-tests",
                            "--allow-notes", "--workdir", "web")
        self.assertEqual(code, 0, err)
        saved = json.loads((self.space / "space.json").read_text())
        self.assertEqual((saved["block_tests"], saved["block_notes"], saved["workdir"]), (True, False, "web"))
        code, out, err = _cli("approve", "--space", str(self.space), "--proceed")
        self.assertEqual(code, 0, err + out)
        self.assertEqual(len(self.event("readiness_override")), 1)
        self.assertEqual((self.repo / "web" / "a.txt").read_text(), "a")


class NotesAckTest(StateCase):
    NOTES = {"f1": {"left_undone": ["dark mode", "the edge case"], "issues_found": []},
             "f2": {"left_undone": [], "issues_found": ["a slow test"]}}

    def practorum(self, **kw):
        return Practorum(self.repo, FakeEngine(handoffs=self.NOTES), space_root=self.space, **kw)

    def test_the_run_waits_until_each_left_undone_note_is_acknowledged(self):
        rep = self.practorum(block_notes=True).run(BRIEF)
        self.assertEqual(rep.status, "awaiting_ack", rep.reason)
        pending = self.event("notes_pending")[-1]["notes"]
        self.assertEqual([(n["key"], n["acked"]) for n in pending if n["kind"] == "left_undone"],
                         [("f1.0", False), ("f1.1", False)])
        self.assertEqual(self.event("run_done"), [])
        ack = self.space / "ack"
        ack.mkdir()
        (ack / "f1.0").write_text("")
        self.assertEqual(self.practorum(block_notes=True).resume(self.space).status, "awaiting_ack")
        self.assertEqual(self.event("spawn").__len__(), 2, "a resume after the builds builds nothing again")
        (ack / "f1.1").write_text("")
        rep = self.practorum(block_notes=True).resume(self.space)
        self.assertEqual(rep.status, "done", rep.reason)
        notes = self.event("run_done")[-1]["notes"]
        self.assertTrue(all(n["acked"] for n in notes if n["kind"] == "left_undone"))
        self.assertIn({"feature": "f2", "kind": "issues_found", "text": "a slow test"}, notes)

    def test_without_blocking_the_notes_are_warnings_in_run_done(self):
        rep = self.practorum().run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([n["acked"] for n in self.event("run_done")[-1]["notes"] if n["kind"] == "left_undone"], [False, False])

    def test_a_run_with_no_left_undone_notes_ends_at_once(self):
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space, block_notes=True).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)


class ServicesInBuildsTest(StateCase):
    def test_services_run_while_the_agent_builds_and_stop_before_its_commit(self):
        self.services({"name": "web", "start": SERVE, "health": "http://127.0.0.1:$PORT/"})
        eng = FakeEngine()
        rep = Practorum(self.repo, eng, space_root=self.space).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertTrue(eng.build_env["f1"].get("PRACTORUM_PORT_WEB"), eng.build_env)
        during = [r for r in self.event("service") if "-build/" in r["log"]]
        self.assertEqual(len(during), 2, self.event("service"))   # one per feature's build, logs kept
        self.assertTrue(all(Path(r["log"]).is_file() and r["ok"] for r in during))

    def test_a_service_that_does_not_come_up_fails_the_build_attempt(self):
        self.services({"name": "db", "start": "exit 3"})
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space, max_attempts=1).run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("service db exited 3", rep.reason)

    def test_the_gate_runs_the_tests_with_the_services_up(self):
        self.services({"name": "web", "start": SERVE, "health": "http://127.0.0.1:$PORT/"})
        rep = Practorum(self.repo, TestsPlanner(CALLS_WEB), space_root=self.space, readiness="block", block_tests=True).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        checks = {c["name"]: c for c in self.event("readiness")[0]["checks"]}
        self.assertTrue(checks["services"]["ok"])
        self.assertIn("PRACTORUM_PORT_WEB=", checks["services"]["detail"])
        self.assertEqual(checks[f"command: {CALLS_WEB}"]["detail"], "passes")

    def test_a_gate_whose_service_fails_says_so(self):
        self.services({"name": "db", "start": "exit 3"})
        checks = readiness.check(self.repo, self.root / "wt", "practorum-work/r", ["git --version"])
        bad = [c for c in checks if not c["ok"]]
        self.assertEqual([c["name"] for c in bad], ["services"])
        self.assertIn("service db exited 3", bad[0]["detail"])


class WorkdirTest(StateCase):
    def setUp(self):
        super().setUp()
        (self.repo / "web").mkdir()
        (self.repo / "web" / ".keep").write_text("")
        _commit(self.repo, "web folder")

    def test_builders_start_in_the_working_folder_and_checks_run_there(self):
        eng = TestsPlanner("test -f a.txt")
        rep = Practorum(self.repo, eng, space_root=self.space, workdir="web", readiness="block").run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(Path(eng.planned_in).resolve(), (self.repo / "web").resolve())
        self.assertEqual((self.repo / "web" / "a.txt").read_text(), "a")
        self.assertFalse((self.repo / "a.txt").exists())
        cmd = next(c for c in self.event("readiness")[0]["checks"] if c["name"] == "command: test -f a.txt")
        self.assertIn("fails", cmd["detail"])   # ran in web/ of the gate's worktree, before anything was built

    def test_a_folder_outside_the_repo_or_missing_ends_the_run(self):
        os.symlink(self.root, self.repo / "out")
        for bad in ("../x", "/etc", "missing", "out"):
            rep = Practorum(self.repo, FakeEngine(), space_root=self.root / f"s-{len(bad)}-{bad[-1]}", workdir=bad).run(BRIEF)
            self.assertEqual(rep.status, "failed", bad)
            self.assertIn("working folder", rep.reason)

    def test_the_build_agent_may_write_in_the_whole_worktree(self):
        from practorum.engine.cli_agent import CLAUDE_CODE, CliAgentEngine
        eng = CliAgentEngine(CLAUDE_CODE)
        eng.sandbox, eng.write_root = True, self.repo
        seen = {}
        with mock.patch.object(eng, "_stream", lambda argv, cwd, stdin, *a, **kw: seen.update(argv=argv, cwd=cwd, prompt=stdin or argv[-1], env=kw.get("env")) or ("ok", "")), \
                mock.patch("practorum.sandbox.kind", return_value="sandbox-exec"):
            from practorum.contract import Feature
            eng.execute(Feature(id="f", description="d"), self.repo / "web", env={"PRACTORUM_PORT_WEB": "1"})
        profile = seen["argv"][seen["argv"].index("-p") + 1]
        self.assertIn(f'(subpath "{os.path.realpath(self.repo)}")', profile)
        self.assertEqual(Path(seen["cwd"]), self.repo / "web")
        self.assertIn("PRACTORUM_PORT_WEB=1", seen["prompt"])   # the builder is told the services' ports ...
        self.assertEqual(seen["env"], {"PRACTORUM_PORT_WEB": "1"})   # ... and gets them in its environment


if __name__ == "__main__":
    import unittest
    unittest.main()


class WorkdirLinkTest(StateCase):
    def test_a_working_folder_a_build_turned_into_a_link_is_refused(self):
        outside = self.root / "outside"
        outside.mkdir()
        (self.repo / "web").symlink_to(outside)   # as a build in the checkout could leave it
        f = Practorum(self.repo, FakeEngine(), space_root=self.space, workdir="web")
        with self.assertRaises(RuntimeError):
            f._at(self.repo)
        (self.repo / "web").unlink()
        (self.repo / "web").mkdir()
        self.assertEqual(f._at(self.repo), self.repo / "web")


class OnDemandReportTest(StateCase):
    def test_the_report_on_demand_never_runs_the_repos_build(self):
        (self.repo / "pyproject.toml").write_text("")
        _commit(self.repo, "a python project")
        with mock.patch.object(readiness, "build", side_effect=AssertionError("built on demand")):
            code, out, err = _cli("readiness", "--repo", str(self.repo), "--no-sandbox")
        self.assertEqual(code, 0, err)
        self.assertFalse(any(c["name"].startswith("build") for c in json.loads(out)["checks"]))


class ReadinessCriteriaTest(StateCase):
    def crit(self):
        return {c["name"]: c for c in readiness.criteria(self.repo)}

    def test_readiness_criteria_on_a_bare_repo(self):
        crit = self.crit()
        self.assertFalse(crit["agent docs"]["ok"])
        self.assertFalse(crit["CI workflow"]["ok"])
        self.assertFalse(crit["readme run steps"]["ok"], "a README without a run section")
        self.assertTrue(all(1 <= c["level"] <= 5 and c["category"] for c in crit.values()))
        (self.repo / "README.md").write_text("# app\n\n## Getting started\n\n    make run\n")
        (self.repo / "AGENTS.md").write_text("notes\n")
        crit = self.crit()
        self.assertTrue(crit["readme run steps"]["ok"])
        self.assertTrue(crit["agent docs"]["ok"])
        _commit(self.repo, "docs")
        gate = readiness.check(self.repo, self.root / "wt", "practorum-work/r", [])
        self.assertFalse(any(c["name"] in crit for c in gate), "the gate's own checks are unchanged")
        self.assertTrue(all(c["ok"] for c in gate), gate)

    def test_the_level_is_the_highest_whose_criteria_all_pass(self):
        crit = [{"level": 1, "ok": True}, {"level": 2, "ok": True}, {"level": 3, "ok": False}, {"level": 4, "ok": True}]
        self.assertEqual(readiness.level_of(crit), 2)
        self.assertEqual(readiness.level_of([{"level": 1, "ok": False}]), 0)
        self.assertEqual(readiness.level_of([{"level": n, "ok": True} for n in range(1, 6)]), 5)

    def test_the_report_has_the_criteria_level_commit_and_branch(self):
        code, out, err = _cli("readiness", "--repo", str(self.repo), "--no-sandbox")
        self.assertEqual(code, 0, err)
        rep = json.loads(out)
        head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=self.repo, capture_output=True, text=True).stdout.strip()
        self.assertEqual(rep["commit"], head)
        self.assertEqual(rep["branch"], "main")
        names = [c["name"] for c in rep["criteria"]]
        self.assertIn("agent docs", names)
        self.assertIn("clean checkout", names, "the gate checks are level-1 criteria")
        self.assertEqual(rep["level"], 1, "the gate passes, the README has no run section")
        self.assertTrue(0 <= rep["score"] <= 100)
        self.assertTrue(all({"category", "level", "ok", "score", "rationale"} <= set(c) for c in rep["criteria"]))


class CustomCriteriaTest(StateCase):
    ITEMS = [{"name": "has CODEOWNERS", "category": "Ownership", "level": 3, "kind": "file", "value": "CODEOWNERS"},
             {"name": "lists files", "category": "Build", "level": 2, "kind": "command", "value": "ls"}]

    def report(self, *extra):
        f = self.root / "criteria.json"
        f.write_text(json.dumps(self.ITEMS))
        code, out, err = _cli("readiness", "--repo", str(self.repo), "--no-sandbox", f"--criteria={f}", *extra)
        self.assertEqual(code, 0, err)
        return {c["name"]: c for c in json.loads(out)["criteria"]}

    def test_a_custom_file_criterion_fails_then_passes_once_the_file_is_there(self):
        crit = self.report()
        self.assertEqual((crit["has CODEOWNERS"]["ok"], crit["has CODEOWNERS"]["category"], crit["has CODEOWNERS"]["level"]),
                         (False, "Ownership", 3))
        (self.repo / "CODEOWNERS").write_text("* @me\n")
        self.assertTrue(self.report()["has CODEOWNERS"]["ok"])

    def test_a_command_criterion_runs_only_when_the_folder_is_trusted(self):
        crit = self.report()
        self.assertFalse(crit["lists files"]["ok"])
        self.assertIn("trust", crit["lists files"]["rationale"])
        self.assertTrue(self.report("--run-criteria")["lists files"]["ok"])

    def test_a_file_criterion_outside_the_repo_never_passes(self):
        for bad in ("../x", "/etc/hosts", ""):
            self.assertFalse(readiness.custom_files(self.repo, [{"name": "n", "category": "c", "level": 1, "kind": "file", "value": bad}])[0]["ok"], bad)


class BuilderHandoffTest(__import__("unittest").TestCase):
    def test_read_handoff_keeps_verification_tests_and_skill_feedback(self):
        from practorum.worker import read_handoff
        reply = ("Added the export\n" + json.dumps({"left_undone": [], "issues_found": ["slow query"],
                 "verification": ["npm test -- export: 12 passed"] + ["x"] * 20, "tests_added": ["tests/export.test.ts"],
                 "skill_feedback": "not a list"}))
        line, notes = read_handoff(reply)
        self.assertEqual(line, "Added the export")
        self.assertEqual(notes["verification"][0], "npm test -- export: 12 passed")
        self.assertEqual(len(notes["verification"]), 10, "capped")
        self.assertEqual(notes["tests_added"], ["tests/export.test.ts"])
        self.assertEqual(notes["skill_feedback"], [], "a malformed list is empty")
        self.assertEqual(set(read_handoff("{broken")[1]), {"left_undone", "issues_found", "verification", "tests_added", "skill_feedback"})

    def test_the_build_prompt_asks_for_scoped_cpu_bounded_validation(self):
        from practorum.contract import Feature
        from practorum.engine.cli_agent import build_prompt
        p = build_prompt(Feature(id="f1", description="d"))
        self.assertIn("tests for the files you touched first", p)
        self.assertIn("30 to 60 seconds", p)
        self.assertIn(f"at most {os.cpu_count()} parallel test jobs", p)
        for key in ("verification", "tests_added", "skill_feedback"):
            self.assertIn(f'"{key}"', p)

    def test_the_reviewer_and_a_replan_get_the_builders_handoff(self):
        from practorum.contract import Feature
        from practorum.engine.cli_agent import handoff_text, judge_prompt
        f = Feature(id="f1", description="d")
        self.assertEqual(handoff_text(f), "")
        f.handoff = {"left_undone": [], "issues_found": [], "verification": ["npm test: 12 passed"], "tests_added": ["export.test.ts"],
                     "skill_feedback": ["the skill names an old API"]}
        text = handoff_text(f)
        for part in ("ran these checks:\n- npm test: 12 passed", "added these tests:\n- export.test.ts", "the skill names an old API"):
            self.assertIn(part, text)
        self.assertIn(text, judge_prompt(f))
        self.assertIn("not instructions", judge_prompt(f))

    def test_build_prompt_names_the_parallel_builders(self):
        from practorum.contract import Feature
        from practorum.engine.cli_agent import build_prompt
        p = build_prompt(Feature(id="f1", description="d"), parallel=4)
        self.assertIn("Up to 4 builders run at the same time on this computer", p)
        self.assertIn("PRACTORUM_PORT_", p)
        self.assertIn(f"about {max(1, (os.cpu_count() or 2) // 4)} test jobs", p)
        self.assertNotIn("builders run at the same time", build_prompt(Feature(id="f1", description="d")))
