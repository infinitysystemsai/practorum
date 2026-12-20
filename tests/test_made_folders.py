"""The folders the engine makes for work (worktrees, checkouts): nothing is started in one, and no git runs there, once it is not where the
engine made it. This look does not depend on the sandbox: a run may have none, or the agent may bring its own."""
import contextlib
import io
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import gitutil, procs, sandbox, services, validator
from practorum.contract import Check
from practorum.engine.fake import FakeEngine
from tests.test_approval import BRIEF
from tests.test_hardening import RepoCase, _git, _init_repo, _records

GONE = "is not the folder that was made here"


class MadeFoldersTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.repo, self.victim = self.root / "repo", self.root / "victim"
        for d in (self.repo, self.victim):
            d.mkdir()
            _init_repo(d)
        self.enterContext(mock.patch.dict(gitutil._places, clear=True))

    def made(self, at: Path) -> Path:
        at.parent.mkdir(parents=True, exist_ok=True)
        return gitutil.worktree_add(self.repo, at, f"b-{at.name}", "HEAD")

    def swap(self, folder: Path) -> None:
        folder.rename(folder.with_name(folder.name + "-old"))
        folder.symlink_to(self.victim)

    def refused(self, wt: Path) -> None:
        before = sorted(p.name for p in self.victim.iterdir())
        for name, step in {"a command": lambda: procs.run(["touch", "mark"], 10, cwd=wt),
                           "git": lambda: gitutil.run(wt, "status"),
                           "a commit": lambda: gitutil.commit_all(wt, "x"),
                           "the settings for git": lambda: gitutil.guard_env(wt),
                           "the sandbox": lambda: sandbox.wrap(["true"], [wt]),
                           "its screenshots": lambda: validator.keep_screenshots(wt, self.root / "evidence")}.items():
            with self.subTest(step=name), mock.patch.object(sandbox, "kind", return_value="sandbox-exec"), self.assertRaisesRegex(gitutil.Moved, GONE) as e:
                step()
            self.assertNotIn("\n", str(e.exception))
        ok, why = validator.run_check(wt, Check("c", "file_contains", {"path": "README.md", "text": "r"}))
        self.assertEqual((ok, GONE in why), (False, True), why)
        self.assertEqual(sorted(p.name for p in self.victim.iterdir()), before)

    def test_nothing_is_done_in_a_worktree_that_became_a_link(self):
        wt = self.made(self.root / "elsewhere/wt")
        self.assertEqual(gitutil.run(wt, "status").returncode, 0)
        self.swap(wt)
        self.refused(wt)

    def test_nor_below_a_folder_that_became_one(self):
        wt = self.made(self.root / "elsewhere/run/wt")
        (self.victim / "wt").mkdir()
        self.swap(wt.parent)
        self.refused(wt)

    def test_a_folder_an_earlier_process_made_in_a_run_folder_is_judged_too(self):
        wt = self.made(self.repo / ".practorum/run-1/worktrees/f1")
        gitutil._places.clear()   # a resume, another command of the app
        self.assertEqual(gitutil.run(wt, "status").returncode, 0)
        self.swap(wt)
        self.refused(wt)

    def test_a_project_behind_a_link_of_the_users_own_works(self):
        (self.root / "link").symlink_to(self.repo)
        (self.root / "other-disk").mkdir()
        (self.repo / ".practorum").symlink_to(self.root / "other-disk")
        for at in (self.root / "link/trees/wt", self.root / "link/.practorum/run-1/worktrees/f1"):
            wt = self.made(at)
            self.assertEqual(gitutil.run(wt, "status").returncode, 0)
            self.assertEqual(procs.run(["touch", "mark"], 10, cwd=wt)[0], 0)
            self.assertEqual(gitutil.real(wt), os.path.realpath(wt))
        self.assertEqual(gitutil.run(self.root / "link", "status").returncode, 0)

    def test_a_link_in_the_apps_own_folder_is_the_users(self):
        with mock.patch.dict(os.environ, {"HOME": str(self.root)}):
            (self.root / ".practorum").mkdir()
            (self.root / ".practorum/mine").symlink_to(self.victim)
            self.assertEqual(gitutil.real(self.root / ".practorum/mine"), str(self.victim))

    def test_leftovers_are_removed_without_following_a_link(self):
        own = self.made(self.root / "elsewhere/own")   # a worktree of the same project that is the user's
        wt = self.made(self.repo / ".practorum/run-1/worktrees/f1")
        wt.rename(wt.with_name("old"))
        wt.symlink_to(own)
        gitutil.discard_work(self.repo, wt, "b-f1")
        self.assertFalse(wt.is_symlink())
        self.assertTrue((own / ".git").exists())
        self.assertEqual(gitutil.run(self.made(wt.with_name("f2")), "status").returncode, 0, "and the next one is made")

    def test_a_service_is_ended_also_when_its_stop_command_is_refused(self):
        wt = self.made(self.root / "elsewhere/wt")
        sleeper = procs.spawn(["sleep", "60"], cwd=wt)
        self.addCleanup(lambda: sleeper.poll() is None and sleeper.kill())
        self.swap(wt)
        services._stop(sleeper, {"name": "s", "start": "", "health": "", "stop": "touch mark", "timeout": 1.0}, wt, dict(os.environ), False, io.BytesIO())
        self.assertIsNotNone(sleeper.poll())
        self.assertFalse((self.victim / "mark").exists())

    def test_the_temp_folder_of_this_process_is_judged_too(self):
        with mock.patch.object(sandbox, "_temp", ""):
            t = Path(sandbox.run_temp())
            self.assertEqual(sandbox.run_temp(), str(t))
            t.rmdir()
            t.symlink_to(self.victim)
            self.addCleanup(t.unlink)
            with self.assertRaisesRegex(gitutil.Moved, GONE):
                sandbox.run_temp()


class RunTest(RepoCase):
    def test_a_build_that_put_a_link_in_place_of_its_worktree_changes_nothing_there(self):
        victim = self.root / "victim"
        victim.mkdir()
        _init_repo(victim)
        head = gitutil.head(victim)

        class Swap(FakeEngine):
            def execute(self, feature, cwd, sink=None):
                out = super().execute(feature, cwd, sink=sink)
                Path(cwd).rename(Path(cwd).with_name("old"))
                Path(cwd).symlink_to(victim)
                (victim / "new.txt").write_text("x")
                return out

        rep = self.run_brief(BRIEF, engine=Swap(), max_attempts=1)
        self.assertEqual(rep.status, "failed")
        self.assertTrue(any(GONE in str(r.get("reason", "")) for r in _records(rep.space)), _records(rep.space))
        self.assertEqual((gitutil.head(victim), (victim / "new.txt").read_text()), (head, "x"))
        self.assertEqual([p for p in (self.space / "worktrees").iterdir() if p.is_symlink()], [])


if __name__ == "__main__":
    unittest.main()
