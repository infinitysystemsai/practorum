"""A check with `fails_before`: its test must fail on the code before the change, with only the test files copied in.

Real git, worktrees and commands with the fake engine.
"""
import json
import os
import shlex
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import gitutil, procs, validator
from practorum.contract import Check
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from practorum.space import ContextSpace

sys.path.insert(0, str(Path(__file__).parent))
from test_loop import _init_repo   # noqa: E402
from test_milestones import records   # noqa: E402

PY = shlex.quote(sys.executable)
BUG, FIX = "def add(a, b):\n    return a - b\n", "def add(a, b):\n    return a + b\n"
TEST = "from calc import add\nassert add(2, 2) == 4, 'wrong sum'\n"


class Case(unittest.TestCase):
    """A repo whose calc.py has a bug; the app's state folder is a temporary one."""
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.tmp / "state")})
        env.start()
        self.addCleanup(env.stop)
        self.repo = self.tmp / "repo"
        self.repo.mkdir()
        _init_repo(self.repo)
        (self.repo / "calc.py").write_text(BUG)
        self.base = gitutil.commit_all(self.repo, "a bug")

    def leftovers(self) -> tuple[list, str]:
        """(work checkouts git still lists, work branches)"""
        trees = [ln for ln in gitutil._git(self.repo, "worktree", "list", "--porcelain").splitlines() if ln.startswith("worktree ")]
        return [ln for ln in trees[1:] if not ln.endswith("/build")], gitutil._git(self.repo, "branch", "--list", "practorum-work/*", "t-*")


class FailsBeforeTest(Case):
    """validator.fails_before; what the tests put in `build` is committed as the build's work."""
    def setUp(self):
        super().setUp()
        self.build, self.old, self.logs = self.tmp / "build", self.tmp / "old", self.tmp / "evidence"
        gitutil.worktree_add(self.repo, self.build, "build", self.base)
        (self.build / "calc.py").write_text(FIX)
        (self.build / "test_calc.py").write_text(TEST)

    def check(self, files=("test_calc.py",), command=f"{PY} test_calc.py", sandbox=True, **kw):
        c = Check(id="c1", kind="tests_pass", params={"command": command, "fails_before": list(files) if isinstance(files, tuple) else files})
        commit = gitutil.commit_all(self.build, "the build") or gitutil.head(self.build)
        out = validator.fails_before(self.repo, self.base, commit, c, worktree=self.old, branch="t-before",
                                     lock=threading.Lock(), record=lambda ev: None, sandbox=sandbox, evidence=self.logs, **kw)
        self.assertFalse(self.old.exists(), "the temporary worktree is gone")
        self.assertEqual(self.leftovers(), ([], ""))
        return out

    def test_a_test_that_finds_the_bug_is_a_proof(self):
        ok, detail = self.check()
        self.assertTrue(ok, detail)
        self.assertIn("failed on the old code", detail)
        self.assertIn("wrong sum", (self.logs / "c1-before.log").read_text())

    def test_a_test_that_passes_on_both_is_refused(self):
        (self.build / "test_calc.py").write_text("import calc\n")
        self.assertEqual(self.check(), (False, "the test also passes without the change"))
        self.assertIn("exit 0", (self.logs / "c1-before.log").read_text())

    def test_only_the_listed_files_are_copied(self):
        (self.build / "test_calc.py").write_text("import os\nassert os.path.exists('other.txt')\n")
        (self.build / "other.txt").write_text("not listed")
        self.assertTrue(self.check()[0])
        self.assertFalse(self.check(("test_calc.py", "other.txt"))[0])

    def test_a_file_in_a_new_folder_is_copied(self):
        (self.build / "tests" / "unit").mkdir(parents=True)
        (self.build / "tests" / "unit" / "t.py").write_text("print('here')\nraise SystemExit(3)\n")
        ok, detail = self.check(("tests/unit/t.py",), f"{PY} tests/unit/t.py")
        self.assertTrue(ok, detail)
        self.assertIn("here", (self.logs / "c1-before.log").read_text())

    def test_a_missing_file_is_named(self):
        ok, detail = self.check(("test_calc.py", "test_gone.py"))
        self.assertFalse(ok)
        self.assertIn("test_gone.py", detail)

    def test_a_path_outside_the_checkout_or_a_wrong_value_copies_nothing(self):
        (self.tmp / "out.py").write_text("raise SystemExit(1)\n")
        with mock.patch.object(gitutil, "worktree_add", side_effect=AssertionError("nothing may be made")):
            for bad in (("../out.py",), (str(self.tmp / "out.py"),), (".git",), ("sub/.GIT/config",), (".",), ("",), (),
                        tuple(f"t{n}.py" for n in range(21)), "test_calc.py", (1,), None):
                ok, detail = self.check(bad)
                self.assertFalse(ok, bad)
                self.assertNotIn("nothing may be made", detail)

    def test_a_link_in_the_build_is_refused(self):
        (self.tmp / "outside").mkdir()
        (self.tmp / "outside" / "t.py").write_text("raise SystemExit(1)\n")
        (self.build / "t.py").symlink_to(self.tmp / "outside" / "t.py")
        (self.build / "dir").symlink_to(self.tmp / "outside")
        for path in ("t.py", "dir/t.py"):
            ok, detail = self.check((path,), f"{PY} {path}")
            self.assertFalse(ok)
            self.assertIn("no plain file " + path, detail)

    def test_a_file_the_build_did_not_commit_is_missing(self):
        (self.build / ".gitignore").write_text("t.py\n")
        (self.build / "t.py").write_text("raise SystemExit(1)\n")
        ok, detail = self.check(("t.py",), f"{PY} t.py")
        self.assertFalse(ok)
        self.assertIn("t.py", detail)

    def test_a_link_in_the_old_code_is_never_written_through(self):
        outside = self.tmp / "outside"
        outside.mkdir()
        (outside / "t.py").write_text("the user's file")
        (self.repo / "dir").symlink_to(outside)
        (self.repo / "t.py").symlink_to(outside / "t.py")
        self.base = gitutil.commit_all(self.repo, "links")
        (self.build / "dir").mkdir()
        for path in ("t.py", "dir/t.py"):
            (self.build / path).write_text("raise SystemExit(1)\n")
            ok, detail = self.check((path,), f"{PY} {path}")
            self.assertTrue(ok, detail)   # the file took the link's place
        self.assertEqual((outside / "t.py").read_text(), "the user's file")

    def test_a_folder_of_the_same_name_in_the_old_code_leads_nowhere(self):
        outside = self.tmp / "outside.py"
        outside.write_text("the user's file")
        (self.repo / "t.py").mkdir()
        (self.repo / "t.py" / "t.py").symlink_to(outside)
        self.base = gitutil.commit_all(self.repo, "a folder named like a file")
        (self.build / "t.py").write_text("raise SystemExit(1)\n")
        self.check(("t.py",), f"{PY} t.py")
        self.assertEqual(outside.read_text(), "the user's file")

    def test_a_timeout_is_not_a_proof(self):
        (self.build / "test_calc.py").write_text("import time\ntime.sleep(30)\n")
        with mock.patch.object(validator, "TESTS_TIMEOUT", 0.5):
            ok, detail = self.check()
        self.assertFalse(ok)
        self.assertIn("could not run it on the old code", detail)

    def test_a_program_that_cannot_start_is_not_a_proof(self):
        (self.build / "run.sh").write_text("#!/bin/sh\nexit 0\n")   # the build made it, and did not list it
        (self.repo / "plain.txt").write_text("not a program")
        self.base = gitutil.commit_all(self.repo, "plain")
        for sandbox in (True, False):
            for command in ("./run.sh", "no-such-program-xyz", "./plain.txt"):
                ok, detail = self.check(command=command, sandbox=sandbox)
                self.assertFalse(ok, (command, sandbox, detail))
                self.assertIn("could not run it on the old code", detail)

    def test_a_failing_setup_is_not_a_proof(self):
        from practorum.worker import worktree_file
        worktree_file(self.repo).parent.mkdir(parents=True, exist_ok=True)
        worktree_file(self.repo).write_text(json.dumps({"setup": "exit 4"}))
        ok, detail = self.check()
        self.assertFalse(ok)
        self.assertIn("could not run it on the old code", detail)

    def test_a_repo_the_setup_made_in_the_working_folder_runs_nothing(self):
        from practorum.worker import worktree_file
        (self.build / "app").mkdir()
        for folder in (self.build, self.build / "app"):
            (folder / "t.py").write_text("raise SystemExit(1)\n")
        marker, objects = self.tmp / "ran-outside", self.repo.resolve() / ".git" / "objects"
        # a repo of its own that knows the build's commit and names a program git runs on checkout
        evil = (f"git init -q app && echo '{objects}' > app/.git/objects/info/alternates && "
                f"git -C app config filter.x.smudge 'touch {marker}; cat' && echo '* filter=x' > app/.gitattributes")
        worktree_file(self.repo).parent.mkdir(parents=True, exist_ok=True)
        worktree_file(self.repo).write_text(json.dumps({"setup": evil}))
        with gitutil.own_config():   # as in a run's own process
            ok, detail = self.check(("t.py",), f"{PY} t.py", at=lambda wt: Path(wt) / "app")
        self.assertFalse(marker.exists(), "git ran a program the setup named")
        self.assertTrue(ok, detail)

    def test_it_runs_in_the_sandbox_of_the_old_checkout(self):
        with mock.patch.object(validator.sandboxing, "wrap", wraps=validator.sandboxing.wrap) as wrap:
            self.assertTrue(self.check()[0])
        self.assertEqual([c.args[1] for c in wrap.call_args_list], [[self.old]])

    def test_a_stop_is_not_a_proof_and_leaves_nothing(self):
        (self.build / "test_calc.py").write_text("import time\nopen('started', 'w').close()\ntime.sleep(30)\n")
        got = []
        with mock.patch.object(procs, "stopping", threading.Event()):
            t = threading.Thread(target=lambda: got.append(self.check()))
            t.start()
            end = time.monotonic() + 20
            while not (self.old / "started").exists() and time.monotonic() < end:
                time.sleep(0.05)
            procs.stop_all()
            t.join(20)
        self.assertEqual([ok for ok, _ in got], [False])


class Fixer(FakeEngine):
    """Plans one tests_pass check per brief line (with `fails_before` unless `plain`) and writes the files it is given:
    `attempts` has one {path: text} per attempt, the last one for every attempt after it."""
    def __init__(self, *attempts: dict, plain: bool = False, **kw):
        super().__init__(**kw)
        self.attempts, self.plain, self.told = attempts, plain, []

    def plan(self, brief, cwd=None, sink=None):
        c = super().plan(brief, cwd, sink)
        for f in c.features:
            test = {} if self.plain else {"fails_before": ["test_calc.py"]}
            f.checks = [Check(id=f"{f.id}-test", kind="tests_pass", params={"command": f"{PY} test_calc.py", **test})]
        return c

    def execute(self, feature, cwd, sink=None, env=None):
        self.told.append(feature.last_failure)
        if feature.id != "fix":
            return super().execute(feature, cwd, sink=sink)
        for path, text in self.attempts[min(feature.attempts, len(self.attempts)) - 1].items():
            (Path(cwd) / path).parent.mkdir(parents=True, exist_ok=True)
            (Path(cwd) / path).write_text(text)
        return "fixed it"


GOOD, WEAK = {"calc.py": FIX, "test_calc.py": TEST}, {"calc.py": FIX, "test_calc.py": "import calc\n"}


class RunTest(Case):
    def go(self, engine, brief="fix :: add is wrong :: writefile x = x", **kw):
        self.space = self.tmp / "space"
        rep = Practorum(self.repo, engine, space_root=self.space, **kw).run(brief)
        self.assertEqual(self.leftovers(), ([], ""))
        self.assertEqual(list((self.space / "worktrees").glob("*")), [])
        return rep

    def proofs(self) -> list[dict]:
        return [r for r in records(str(self.space)) if r.get("event") == "fails_before"]

    def detail(self) -> str:
        doc = json.loads(ContextSpace(self.space).get_document("features.json"))
        return doc["features"][0]["checks"][0]["detail"]

    def test_a_proven_fix_lands(self):
        rep = self.go(Fixer(GOOD))
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual((self.repo / "calc.py").read_text(), FIX)
        self.assertIn("failed on the old code", self.detail())
        [r] = self.proofs()
        self.assertEqual((r["feature"], r["check"], r["ok"]), ("fix", "fix-test", True))
        self.assertIn("wrong sum", Path(r["log"]).read_text())

    def test_a_test_that_never_failed_fails_the_attempt_and_the_next_one_is_told(self):
        eng = Fixer(WEAK, GOOD)
        rep = self.go(eng)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([r["ok"] for r in self.proofs()], [False, True])
        self.assertIn("the test also passes without the change", eng.told[1])

    def test_a_test_that_never_failed_does_not_land(self):
        rep = self.go(Fixer(WEAK), max_attempts=1)
        self.assertEqual(rep.status, "failed")
        self.assertIn("the test also passes without the change", rep.reason)
        self.assertEqual((self.repo / "calc.py").read_text(), BUG)
        saved = json.loads(ContextSpace(self.space).get_document("features.json"))["features"][0]["checks"][0]
        self.assertEqual(saved["status"], "fail")
        self.assertTrue(saved["log"].endswith("fix-test-before.log"), "Output shows the run on the old code")

    def test_the_old_code_runs_only_after_the_normal_checks_passed(self):
        rep = self.go(Fixer({"test_calc.py": TEST}), max_attempts=1)
        self.assertEqual(rep.status, "failed")
        self.assertIn("wrong sum", rep.reason)
        self.assertEqual(self.proofs(), [])

    def test_the_merge_gate_does_not_run_it_again(self):
        # `other` lands first, so the gate runs the fix's own checks again on the merged result
        eng = Fixer(GOOD)
        plan = eng.plan

        def with_other(*a, **kw):
            c = plan(*a, **kw)
            c.features[0].checks = [Check(id="o", kind="file_contains", params={"path": "o.txt", "needle": "o"})]
            return c
        eng.plan = with_other
        rep = self.go(eng, "other :: o :: writefile o.txt = o\nfix :: add is wrong :: writefile x = x")
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertTrue(list((self.space / "evidence").glob("fix-a1-gate/fix-test.log")), "the gate ran the check")
        self.assertEqual(len(self.proofs()), 1)

    def test_a_plan_without_it_behaves_as_before(self):
        rep = self.go(Fixer(WEAK, plain=True))
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual((self.proofs(), self.detail()), ([], "ok"))
        self.assertEqual(list((self.space / "evidence").rglob("*before*")), [])

    def test_a_working_folder_is_where_the_paths_start(self):
        (self.repo / "app").mkdir()
        (self.repo / "app" / "calc.py").write_text(BUG)
        gitutil.commit_all(self.repo, "an app folder")
        rep = self.go(Fixer(GOOD), workdir="app")
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([r["ok"] for r in self.proofs()], [True])
        self.assertEqual((self.repo / "app" / "calc.py").read_text(), FIX)

    def test_the_old_code_has_services_of_its_own(self):
        from practorum import services
        # the service serves its own checkout, so a test that asks it must see the old code there
        services.services_file(self.repo).parent.mkdir(parents=True, exist_ok=True)
        services.services_file(self.repo).write_text(json.dumps({"services": [
            {"name": "web", "start": f"{PY} -m http.server $PORT --bind 127.0.0.1", "health": "http://127.0.0.1:$PORT/"}]}))
        ask = ("import os, urllib.request\n"
               "url = 'http://127.0.0.1:' + os.environ['PRACTORUM_PORT_WEB'] + '/calc.py'\n"
               "assert b'a + b' in urllib.request.urlopen(url).read(), 'the service has the old code'\n")
        rep = self.go(Fixer({"calc.py": FIX, "test_calc.py": ask}), max_attempts=1)
        self.assertEqual(rep.status, "done", rep.reason)
        [r] = self.proofs()
        self.assertIn("the service has the old code", Path(r["log"]).read_text())


class PlannerTest(unittest.TestCase):
    """The planner's JSON: where `fails_before` is read, and what it is told about it."""
    def plan(self, *checks, final=()):
        from test_run_guards import planner
        seen, said = [], []
        c = planner({"features": [{"id": "f1", "description": "d", "checks": list(checks)}], "final_checks": list(final)},
                    seen).plan("brief", sink=said.append)
        return c, [e["text"] for e in said if e["event"] == "warning"], seen[0]

    def test_a_valid_list_is_kept(self):
        params = {"command": "python3 t.py", "fails_before": ["tests/t.py"]}
        c, warned, _ = self.plan({"id": "c", "kind": "tests_pass", "params": params})
        self.assertEqual((c.features[0].checks[0].params, warned), (params, []))

    def test_an_invalid_value_is_dropped_with_a_warning_and_the_check_stays(self):
        for bad in ("t.py", [], ["../t.py"], ["/t.py"], [1], [f"t{n}.py" for n in range(21)], None):
            c, warned, _ = self.plan({"id": "c", "kind": "tests_pass", "params": {"command": "x", "fails_before": bad}})
            self.assertEqual(c.features[0].checks[0].params, {"command": "x"})
            self.assertEqual(len(warned), 1, bad)
            self.assertIn("fails_before", warned[0])
            self.assertIn("c", warned[0])

    def test_only_a_features_own_command_can_have_it(self):
        files = {"fails_before": ["t.py"]}
        c, warned, _ = self.plan({"id": "c", "kind": "file_contains", "params": {"path": "a", "needle": "a", **files}},
                                 final=[{"id": "suite", "kind": "tests_pass", "params": {"command": "x", **files}}])
        self.assertEqual(c.features[0].checks[0].params, {"path": "a", "needle": "a"})
        self.assertEqual(c.final_checks[0].params, {"command": "x"})
        self.assertEqual(len(warned), 2)

    def test_the_planner_is_told_when_to_use_it(self):
        self.assertIn("params.fails_before", self.plan({"kind": "tests_pass", "params": {"command": "x"}})[2])


if __name__ == "__main__":
    unittest.main()
