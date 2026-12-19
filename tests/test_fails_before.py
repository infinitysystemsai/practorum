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
        return trees[1:], gitutil._git(self.repo, "branch", "--list", "practorum-work/*", "t-*")


class FailsBeforeTest(Case):
    """validator.fails_before, with a plain folder as the build's checkout."""
    def setUp(self):
        super().setUp()
        self.build, self.old, self.logs = self.tmp / "build", self.tmp / "old", self.tmp / "evidence"
        self.build.mkdir()
        (self.build / "calc.py").write_text(FIX)
        (self.build / "test_calc.py").write_text(TEST)

    def check(self, files=("test_calc.py",), command=f"{PY} test_calc.py", sandbox=True, **kw):
        c = Check(id="c1", kind="tests_pass", params={"command": command, "fails_before": list(files) if isinstance(files, tuple) else files})
        out = validator.fails_before(self.repo, self.base, self.build, c, worktree=self.old, branch="t-before",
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
            self.assertIn("link", detail)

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
            self.assertFalse(ok)
            self.assertIn("link", detail)
        self.assertEqual((outside / "t.py").read_text(), "the user's file")

    def test_a_folder_of_the_same_name_in_the_old_code_takes_no_file(self):
        outside = self.tmp / "outside.py"
        outside.write_text("the user's file")
        (self.repo / "t.py").mkdir()
        (self.repo / "t.py" / "t.py").symlink_to(outside)
        self.base = gitutil.commit_all(self.repo, "a folder named like a file")
        (self.build / "t.py").write_text("raise SystemExit(1)\n")
        ok, detail = self.check(("t.py",), f"{PY} t.py")
        self.assertFalse(ok)
        self.assertIn("could not run it on the old code", detail)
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


if __name__ == "__main__":
    unittest.main()
