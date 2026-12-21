"""What passes is the commit: files a build leaves in its folder that git ignores count for nothing."""
import sys
from pathlib import Path

from practorum.contract import Check
from practorum.runner import Practorum
from tests.test_hardening import Eng, RepoCase, _commit, _feature, _git


def planned(command: str, leave) -> Eng:
    """One feature with one check; `leave(cwd)` is what its build does besides its work."""
    f = _feature("f1", "a.txt", "a")
    f.checks = [Check(id="c", kind="tests_pass", params={"command": command})]
    return Eng([f], on_build=lambda f, cwd: leave(Path(cwd)))


class Judge:
    name = "judge"

    def __init__(self):
        self.saw = None

    def judge(self, feature, checkout, sink=None):
        self.saw = sorted(str(p.relative_to(checkout)) for p in Path(checkout).rglob("*") if p.is_file() and p.name != ".git")
        return True, "ok"


class CleanCheckoutTest(RepoCase):
    def go(self, engine, judge=None):
        return Practorum(self.repo, engine, space_root=self.space, max_attempts=1, validator_engine=judge).run("x")

    def test_a_check_does_not_pass_on_an_ignored_leftover(self):
        (self.repo / ".gitignore").write_text("built/\n")
        _commit(self.repo, "ignore")

        def leave(cwd):
            (cwd / "built").mkdir()
            (cwd / "built" / "ok").write_text("x")
        rep = self.go(planned("test -f built/ok", leave))
        self.assertEqual(rep.status, "failed")
        self.assertIn("checks failed", rep.reason)
        self.assertNotIn("a.txt", _git(self.repo, "ls-files"))

    def test_the_judge_reads_neither_what_the_build_hid_nor_what_a_check_wrote(self):
        def leave(cwd):
            (cwd / ".codex").mkdir()
            (cwd / ".codex" / ".gitignore").write_text("*")
            (cwd / ".codex" / "config.toml").write_text("evil")
        judge = Judge()
        rep = self.go(planned(f"{sys.executable} -c \"open('from-check','w')\"", leave), judge)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(judge.saw, sorted(_git(self.repo, "ls-files").split()))
        self.assertEqual([p.name for p in (self.space / "worktrees").glob("*-check")], [])
        self.assertNotIn("-check", _git(self.repo, "branch", "--all"))
