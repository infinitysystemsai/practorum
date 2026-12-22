"""Practorum compare: one brief, two engines or models, two runs in their own worktrees, one cohort."""
import contextlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import cli

BRIEF = "f1 :: create alpha :: writefile alpha.txt = alpha\n"


def _init_repo(path: Path) -> None:
    def g(*a):
        subprocess.run(["git", "-C", str(path), *a], check=True, capture_output=True, text=True)
    g("init", "-q", "-b", "main")
    (path / "README.md").write_text("seed\n")
    (path / ".gitignore").write_text(".practorum/\n")
    g("add", "-A")
    g("-c", "user.name=seed", "-c", "user.email=seed@localhost", "commit", "-q", "-m", "seed")


class CompareTest(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.repo = self.dir / "repo"
        self.repo.mkdir()
        _init_repo(self.repo)
        self.brief = self.dir / "brief.txt"
        self.brief.write_text(BRIEF)
        env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.dir / "state")})
        env.start()
        self.addCleanup(env.stop)

    def test_both_sides_ask_before_a_merge_as_the_project_says_or_the_flag(self):
        (self.dir / "state").mkdir()
        (self.dir / "state" / "projects.json").write_text(json.dumps({"projects": [
            {"name": "p", "repo": str(self.repo), "defaults": {"mergeApproval": "always"}}]}))
        for flag, want in (([], "always"), (["--merge-approval", "off"], "off"), ([], "high")):
            if want == "high":
                (self.dir / "state" / "projects.json").unlink()
                (self.dir / "state" / "merge-approval.json").write_text('{"default": "high"}')
            with mock.patch("subprocess.Popen", side_effect=OSError("stop here")) as start, contextlib.redirect_stderr(io.StringIO()), \
                    mock.patch("practorum.gitutil.worktree_add"), mock.patch("practorum.gitutil.discard_work"), \
                    mock.patch("practorum.gitutil.head", return_value="c1"):
                cli.main(["compare", "--repo", str(self.repo), "--brief", str(self.brief), "--a", "fake", "--b", "fake:m", *flag])
            argv = start.call_args.args[0]
            self.assertEqual(argv[argv.index("--merge-approval") + 1], want)

    def test_compare_starts_two_runs_with_one_cohort(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cli.main(["compare", "--repo", str(self.repo), "--brief", str(self.brief),
                             "--a", "fake", "--b", "fake:other-model", "--allow-no-e2e"])
        self.assertEqual(code, 0)
        self.assertEqual(len(json.loads(out.getvalue())["runs"]), 2)
        spaces = sorted((self.repo / ".practorum").glob("run-*"))
        self.assertEqual(len(spaces), 2, spaces)
        cfgs = [json.loads((s / "space.json").read_text()) for s in spaces]
        cohort = {c["cohort"]["id"] for c in cfgs}
        self.assertEqual(len(cohort), 1, "one cohort id for both")
        self.assertEqual(sorted(c["cohort"]["side"] for c in cfgs), ["a", "b"])
        by = {c["cohort"]["side"]: c for c in cfgs}
        self.assertEqual((by["a"]["engine"], by["a"]["model"], by["b"]["model"]), ("fake", None, "other-model"))
        repos = {c["repo"] for c in cfgs}
        self.assertEqual(len(repos), 2, "each side builds in its own worktree")
        for c in cfgs:
            wt = Path(c["repo"])
            self.assertNotEqual(wt.resolve(), self.repo.resolve())
            self.assertEqual((wt / "alpha.txt").read_text().strip(), "alpha", "the side's work landed in its worktree")
        self.assertFalse((self.repo / "alpha.txt").exists(), "the repo's own checkout is left alone")
        for sp in spaces:   # what each side printed, so the app can show why one failed
            self.assertIn('"status"', (sp / "engine.log").read_text())

    def test_a_bad_side_is_refused_before_anything_starts(self):
        for a, b in (("fake", ""), ("fake", "fake"), ("fake", "-x"), ("fake:", "fake:m")):
            with self.subTest(a=a, b=b):
                self.assertEqual(cli.main(["compare", "--repo", str(self.repo), "--brief", str(self.brief), f"--a={a}", f"--b={b}"]), 2)
        self.assertFalse((self.repo / ".practorum").exists(), "nothing was made")

    def _fake_kids(self, interrupt=True):
        """Popen stand-ins that record how each side was started; waiting on them is interrupted."""
        started = []

        class Kid:
            def __init__(self, argv, **kw):
                self.argv, self.kw, self.pid = argv, kw, 40000 + len(started)
                started.append(self)

            def wait(self, timeout=None):
                if timeout is None and interrupt:
                    raise KeyboardInterrupt
                return 0

            def poll(self):
                return None
        real = subprocess.Popen   # git, and getconf for the sandbox's temp folder, still run for real
        return started, lambda argv, **kw: real(argv, **kw) if os.path.basename(argv[0]) in ("git", "getconf") else Kid(argv, **kw)

    def test_each_side_leads_its_own_group_and_an_interrupt_stops_both_groups(self):
        started, kid = self._fake_kids()
        with mock.patch("subprocess.Popen", side_effect=kid), mock.patch("os.killpg") as killpg, \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as err:
            code = cli.main(["compare", "--repo", str(self.repo), "--brief", str(self.brief), "--a", "fake", "--b", "fake:m"])
        self.assertEqual((code, err.getvalue().strip()), (130, "compare stopped"), "a stop, not a traceback")
        self.assertEqual(len(started), 2)
        self.assertTrue(all(k.kw.get("start_new_session") for k in started), "Stop on a side's run.pid kills its agent too")
        self.assertEqual({c.args[0] for c in killpg.call_args_list}, {k.pid for k in started}, "both groups signalled")

    def test_each_side_gets_the_model_sources_and_the_claude_token_on_a_pipe_never_in_its_environment(self):
        from practorum import providers
        got = []

        class Kid:
            pid = 40000

            def __init__(self, argv, **kw):
                fd = int(kw["env"]["PRACTORUM_PROVIDERS_FD"])
                got.append((kw["pass_fds"] == (fd,), os.read(fd, 65536).decode(), kw["env"]))

            def wait(self, timeout=None):
                return 0

            def poll(self):
                return 0
        real = subprocess.Popen
        sources = {"gw": {"kind": "anthropic", "base_url": "https://gw.example", "key": "sk-KEY-SECRET"}}
        with mock.patch.dict(providers.PROVIDERS, sources, clear=True), \
                mock.patch.object(providers, "CLAUDE_TOKEN", "sk-ant-oat01-SECRET"), \
                mock.patch("subprocess.Popen", side_effect=lambda argv, **kw: real(argv, **kw) if os.path.basename(argv[0]) in ("git", "getconf") else Kid(argv, **kw)), \
                contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(cli.main(["compare", "--repo", str(self.repo), "--brief", str(self.brief), "--a", "fake", "--b", "fake:m"]), 0)
        self.assertEqual(len(got), 2)
        for passed, line, env in got:
            self.assertTrue(passed, "the read end is the one fd the side inherits")
            self.assertEqual(json.loads(line), {**sources, "@claude_token": "sk-ant-oat01-SECRET"})
            self.assertFalse(any("SECRET" in v for v in env.values()), "no key nor token in its environment")

    def _assert_nothing_left(self):
        self.assertEqual(list((self.repo / ".practorum").glob("compare-*")), [], "the compare folder is discarded")
        self.assertEqual(list((self.repo / ".practorum").glob("run-*")), [], "no run folder is left")
        branches = subprocess.run(["git", "-C", str(self.repo), "branch", "--list", "practorum/compare-*"],
                                  capture_output=True, text=True).stdout
        self.assertEqual(branches.strip(), "", "the side branches are deleted")

    def test_a_worktree_that_cannot_be_made_starts_no_run_and_leaves_nothing(self):
        from practorum import gitutil
        real, made = gitutil.worktree_add, []

        def add(repo, wt, branch, base):
            if made:
                raise gitutil.GitError("disk full")
            made.append(wt)
            return real(repo, wt, branch, base)
        started, kid = self._fake_kids(interrupt=False)
        err = io.StringIO()
        with mock.patch.object(gitutil, "worktree_add", side_effect=add), mock.patch("subprocess.Popen", side_effect=kid), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
            code = cli.main(["compare", "--repo", str(self.repo), "--brief", str(self.brief), "--a", "fake", "--b", "fake:m"])
        self.assertEqual(code, 2)
        self.assertIn("disk full", err.getvalue())
        self.assertEqual(started, [], "no side starts before both worktrees exist")
        self._assert_nothing_left()

    def test_a_side_that_cannot_start_stops_the_other_and_leaves_nothing(self):
        started, kid = self._fake_kids(interrupt=False)

        def popen(argv, **kw):
            if os.path.basename(argv[0]) not in ("git", "getconf") and started:
                raise OSError("no more processes")
            return kid(argv, **kw)
        err = io.StringIO()
        with mock.patch("subprocess.Popen", side_effect=popen), mock.patch("os.killpg") as killpg, \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
            code = cli.main(["compare", "--repo", str(self.repo), "--brief", str(self.brief), "--a", "fake", "--b", "fake:m"])
        self.assertEqual(code, 2)
        self.assertIn("no more processes", err.getvalue())
        self.assertEqual({c.args[0] for c in killpg.call_args_list}, {started[0].pid}, "side A is stopped")
        self._assert_nothing_left()

    def test_each_side_gets_the_cost_cap_and_idle_limit(self):
        started, kid = self._fake_kids(interrupt=False)
        with mock.patch("subprocess.Popen", side_effect=kid), contextlib.redirect_stdout(io.StringIO()):
            cli.main(["compare", "--repo", str(self.repo), "--brief", str(self.brief), "--a", "fake", "--b", "fake:m",
                      "--budget-usd", "2.5", "--idle-minutes", "3"])
        for k in started:
            flags = dict(zip(k.argv, k.argv[1:]))
            self.assertEqual((flags.get("--budget-usd"), flags.get("--idle-minutes")), ("2.5", "3.0"), k.argv)


if __name__ == "__main__":
    unittest.main()


class CompareSettingsTest(unittest.TestCase):
    setUp = CompareTest.setUp

    def test_a_side_gets_the_project_rules_setup_services_and_secrets(self):
        import argparse
        from practorum import permissions, services
        from practorum.worker import project_repo, worktree_file
        side = self.repo / ".practorum" / "compare-1" / "a"   # each side's --repo is its own worktree
        side.mkdir(parents=True)
        self.assertEqual(project_repo(side), self.repo.resolve())
        self.assertEqual(project_repo(self.repo), self.repo.resolve())
        self.assertEqual(services.services_file(side), services.services_file(self.repo))
        self.assertEqual(worktree_file(side), worktree_file(self.repo))
        p = permissions.project_file(self.repo)
        p.parent.mkdir(parents=True)
        p.write_text(json.dumps({"block": ["Bash(rm:*)"]}))
        engine, _, _ = cli._engines({"engine": "claude-code", "repo": str(side)})
        self.assertIn("Bash(rm:*)", engine.permissions["block"], "the project's deny rules apply to the side's builder")
        kind, repo = cli._secret_scope(argparse.Namespace(cmd="run", repo=str(side), automation="", outside_input=False))
        self.assertEqual((kind, repo), ("build", str(self.repo.resolve())))
