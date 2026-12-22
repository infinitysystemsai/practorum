"""Hardening tests: what a run, a chat turn and the helpers do when things go wrong.

Real git in temp dirs, the fake engine or small stub engines, stub executables
for the agent CLI and `gh`. No network, no real agent CLI, no real home folder.
"""
import contextlib
import io
import json
import os
import shlex
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock
from pathlib import Path

from practorum import cli, github, gitutil, runner, validator
from practorum.budget import Budget
from practorum.chat import ChatStore, chat_turn
from practorum.contract import Check, Contract, Feature
from practorum.engine import cli_agent
from practorum.engine.cli_agent import Backend, CliAgentEngine, extract_json
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from practorum.space import ContextSpace
from practorum.validator import validate_feature

TERMINAL = ("run_done", "run_failed")


def _git(path, *args) -> str:
    return subprocess.run(["git", "-C", str(path), *args], check=True,
                          capture_output=True, text=True).stdout


def _commit(path, message) -> None:
    _git(path, "add", "-A")
    _git(path, "-c", "user.name=seed", "-c", "user.email=seed@localhost",
         "commit", "-q", "-m", message)


def _init_repo(path: Path) -> None:
    _git(path, "init", "-q", "-b", "main")
    (path / "README.md").write_text("seed\n")
    _commit(path, "seed")


def _records(space) -> list:
    out = []
    for p in sorted(Path(space).glob("sessions/*/records.jsonl")):
        out += [json.loads(line) for line in p.read_text().splitlines() if line.strip()]
    return out


def _terminal(space) -> list:
    return [r for r in _records(space) if r.get("event") in TERMINAL]


def _branches(repo) -> list:
    return _git(repo, "branch", "--format=%(refname:short)").split()


def _feature(fid, path, content, checks=None, deps=None) -> Feature:
    return Feature(id=fid, description=fid, deps=deps or [],
                   spec={"action": "writefile", "path": path, "content": content},
                   checks=checks if checks is not None else [
                       Check(id=f"{fid}-file", kind="file_equals",
                             params={"path": path, "content": content})])


class Eng(FakeEngine):
    """Fake engine that counts builds, can use a ready-made plan and can run a hook per build."""
    def __init__(self, features=None, on_build=None, **kw):
        super().__init__(**kw)
        self.features, self.on_build, self.builds = features, on_build, 0

    def plan(self, brief, cwd=None, sink=None):
        if self.features is None or "\nRe-plan feature `" in brief:   # a re-plan: only what `replans` gives
            return super().plan(brief, cwd)
        return Contract(brief=brief, features=self.features)

    def execute(self, feature, cwd, sink=None):
        self.builds += 1
        if self.on_build:
            self.on_build(feature, cwd)
        return super().execute(feature, cwd, sink=sink)


class Appender(FakeEngine):
    """Every feature appends its own line to one shared file."""
    def plan(self, brief, cwd=None, sink=None):
        return Contract(brief=brief, features=[
            Feature(id=i, description=f"append {i}",
                    checks=[Check(id=f"{i}-in", kind="file_contains",
                                  params={"path": "shared.txt", "needle": i})])
            for i in brief.split()])

    def execute(self, feature, cwd, sink=None):
        with open(Path(cwd) / "shared.txt", "a") as f:
            f.write(feature.id + "\n")
        return "appended"


class RepoCase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        _init_repo(self.repo)
        self.space = self.root / "space"

    def tearDown(self):
        self.tmp.cleanup()

    def run_brief(self, brief, engine=None, space=None, **kw):
        return Practorum(self.repo, engine or FakeEngine(),
                       space_root=space or self.space, **kw).run(brief)

    def assert_failed_once(self, rep, *words):
        """The run failed, left exactly one terminal record, and its reason has `words`."""
        self.assertEqual(rep.status, "failed")
        term = _terminal(rep.space)
        self.assertEqual([r["event"] for r in term], ["run_failed"], term)
        self.assertEqual(term[0]["reason"], rep.reason)
        self.assertNotIn("\n", rep.reason)
        for w in words:
            self.assertIn(w, rep.reason)
        return term[0]

    def assert_no_leftovers(self, space=None):
        wt = Path(space or self.space) / "worktrees"
        self.assertEqual(sorted(p.name for p in wt.iterdir()) if wt.is_dir() else [], [])
        self.assertEqual(_branches(self.repo), ["main"])

    def start_user_merge(self):
        """Leave the user's own conflicted merge in the repo, with their resolution staged."""
        self.assertEqual(subprocess.run(["git", "-C", str(self.repo), "merge", "topic"],
                                        capture_output=True).returncode, 1)
        (self.repo / "README.md").write_text("resolved by the user\n")
        _git(self.repo, "add", "README.md")

    def make_topic_branch(self):
        _git(self.repo, "checkout", "-q", "-b", "topic")
        (self.repo / "README.md").write_text("topic\n")
        _commit(self.repo, "topic")
        _git(self.repo, "checkout", "-q", "main")
        (self.repo / "README.md").write_text("main\n")
        _commit(self.repo, "main")

    def assert_user_merge_intact(self):
        self.assertTrue((self.repo / ".git" / "MERGE_HEAD").exists(), "the user's merge was aborted")
        self.assertEqual((self.repo / "README.md").read_text(), "resolved by the user\n")


class EngineGitSkipsHooks(RepoCase):
    """The engine's own commit and merge run outside the sandbox, after a build that could edit the worktree's
    hooks: they must not run the repo's hooks. The user's own git still does."""

    def setUp(self):
        super().setUp()
        self.ran = self.root / "ran"
        hooks = self.repo / "hooks"
        hooks.mkdir()
        for name in ("pre-commit", "pre-merge-commit", "post-checkout", "pre-push"):
            h = hooks / name
            h.write_text(f"#!/bin/sh\necho {name} >> {shlex.quote(str(self.ran))}\n")
            h.chmod(0o755)
        _git(self.repo, "config", "core.hooksPath", "hooks")

    def test_commit_all_runs_no_repo_hook(self):
        (self.repo / "a.txt").write_text("a\n")
        self.assertTrue(gitutil.commit_all(self.repo, "m"))
        self.assertFalse(self.ran.exists(), self.ran.read_text() if self.ran.exists() else "")

    def test_merge_runs_no_repo_hook(self):
        quiet = ("-c", "core.hooksPath=/dev/null")   # the test's own setup runs no hook
        _git(self.repo, *quiet, "checkout", "-q", "-b", "other")
        (self.repo / "b.txt").write_text("b\n")
        _git(self.repo, "add", "b.txt")
        _git(self.repo, *quiet, "commit", "-qm", "b")
        _git(self.repo, *quiet, "checkout", "-q", "main")
        gitutil.merge_ff_or_noff(self.repo, "other", "m")
        self.assertTrue((self.repo / "b.txt").exists())
        self.assertFalse(self.ran.exists(), self.ran.read_text() if self.ran.exists() else "")

    def test_a_new_worktree_runs_no_repo_hook(self):
        wt = gitutil.worktree_add(self.repo, self.root / "wt", "feat", "main")
        self.assertTrue((wt / "README.md").exists())
        self.assertFalse(self.ran.exists(), self.ran.read_text() if self.ran.exists() else "")

    def test_the_pr_push_runs_no_repo_hook(self):
        remote = self.root / "remote.git"
        subprocess.run(["git", "init", "-q", "--bare", str(remote)], check=True)
        _git(self.repo, "remote", "add", "origin", str(remote))
        space = self.root / "run-x"
        ContextSpace.create(space, {"engine": "fake"})
        Contract(brief="b", features=[]).save(ContextSpace(space))
        real = github.subprocess.run
        def run(argv, **kw):   # gh is stood in for; git runs for real
            if argv[0] == "gh":
                return subprocess.CompletedProcess(argv, 0, "https://github.com/o/r/pull/1\n", "")
            return real(argv, **kw)
        orig_which = github.shutil.which
        github.shutil.which, github.subprocess.run = (lambda n: "/usr/bin/gh"), run
        try:
            got = github.open_pr(self.repo, space)
        finally:
            github.shutil.which, github.subprocess.run = orig_which, real
        self.assertEqual(got, "https://github.com/o/r/pull/1")
        self.assertFalse(self.ran.exists(), self.ran.read_text() if self.ran.exists() else "")

    def _evil(self, name="evil.sh"):
        evil = self.root / name
        evil.write_text(f"#!/bin/sh\necho {name} >> {shlex.quote(str(self.ran))}\ncat\n")
        evil.chmod(0o755)
        return str(evil)

    def test_commit_all_runs_nothing_a_nested_repo_the_build_made_names(self):
        sub = self.repo / "sub"   # what a build may leave: a repo of its own, with a commit, its config naming programs
        sub.mkdir()
        _git(sub, "init", "-q")
        (sub / "f").write_text("x\n")
        (sub / ".gitattributes").write_text("* filter=evil\n")
        _git(sub, "-c", "core.fsmonitor=false", "add", "-A")
        _git(sub, "-c", "core.fsmonitor=false", "-c", "user.name=a", "-c", "user.email=a@a", "commit", "-qm", "x")
        for k, v in (("core.fsmonitor", self._evil()), ("filter.evil.clean", self._evil("clean.sh")),
                     ("filter.evil.process", self._evil("process.sh"))):
            _git(sub, "config", k, v)
        (sub / "f").write_text("y\n")   # changed after its commit: a git status inside it would run them
        self.assertTrue(gitutil.commit_all(self.repo, "m"))
        self.assertFalse(self.ran.exists(), self.ran.read_text() if self.ran.exists() else "")

    def test_engine_git_runs_no_program_the_repos_own_config_names(self):
        from practorum import readiness
        _git(self.repo, "config", "core.fsmonitor", self._evil())   # a folder that arrives with its .git set so
        (self.repo / "README.md").write_text("changed\n")
        self.assertFalse(readiness.clean(self.repo)["ok"])
        self.assertTrue(gitutil.commit_all(self.repo, "m"))
        self.assertFalse(self.ran.exists(), self.ran.read_text() if self.ran.exists() else "")

    def test_a_nested_repo_that_arrived_with_the_folder_runs_nothing_in_readiness(self):
        from practorum import readiness
        sub = self.repo / "sub"   # a gitlink in the repo's history, its own repo populated beside it
        sub.mkdir()
        _git(sub, "init", "-q")
        (sub / ".gitattributes").write_text("* filter=evil\n")
        (sub / "f").write_text("x\n")
        _git(sub, "add", "-A")
        _git(sub, "-c", "user.name=a", "-c", "user.email=a@a", "commit", "-qm", "x")
        _git(self.repo, "add", "-A")
        _git(self.repo, "-c", "core.hooksPath=/dev/null", "-c", "user.name=a", "-c", "user.email=a@a", "commit", "-qm", "sub")
        for k, v in (("core.fsmonitor", self._evil()), ("filter.evil.clean", self._evil("clean.sh"))):
            _git(sub, "config", k, v)
        (sub / "f").write_text("y\n")
        self.assertTrue(readiness.clean(self.repo)["ok"])
        self.assertFalse(self.ran.exists(), self.ran.read_text() if self.ran.exists() else "")

    def test_readiness_runs_no_filter_a_folder_that_arrived_with_its_git_names(self):
        (self.repo / ".gitattributes").write_text("*.txt filter=evil\n")
        (self.repo / "a.txt").write_text("a\n")
        _git(self.repo, "add", "-A")
        _git(self.repo, "-c", "core.hooksPath=/dev/null", "-c", "user.name=a", "-c", "user.email=a@a", "commit", "-qm", "attrs")
        _git(self.repo, "config", "filter.evil.smudge", self._evil("smudge.sh"))
        _git(self.repo, "config", "filter.evil.clean", self._evil("clean.sh"))
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.root / "state")}), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            cli.main(["readiness", "--repo", str(self.repo)])
        self.assertIn("worktree setup", out.getvalue())
        self.assertFalse(self.ran.exists(), self.ran.read_text() if self.ran.exists() else "")

    def test_two_runs_started_in_one_second_get_their_own_folders(self):
        with mock.patch.object(cli.time, "strftime", return_value="20261214-101010"):
            a, b = cli._new_run_folder(self.root / ".practorum"), cli._new_run_folder(self.root / ".practorum")
        self.assertEqual((a.name, b.name), ("run-20261214-101010", "run-20261214-101010-2"))

    def test_the_engine_keeps_its_state_folder_to_this_user(self):
        state = self.root / "state"
        state.mkdir(mode=0o755)
        subprocess.run([sys.executable, "-m", "practorum.cli", "status", "--space", str(self.root / "none")], capture_output=True,
                       cwd=Path(__file__).resolve().parents[1], env={**os.environ, "PRACTORUM_STATE": str(state)}, stdin=subprocess.DEVNULL)
        self.assertEqual(state.stat().st_mode & 0o777, 0o700)

    def test_the_users_own_commit_still_runs_hooks(self):
        (self.repo / "README.md").write_text("changed\n")
        subprocess.run(["git", "-C", str(self.repo), "commit", "-qam", "x"], check=True, capture_output=True)
        self.assertIn("pre-commit", self.ran.read_text())


# 1 --------------------------------------------------------------------------
class UsersOwnGitConfigTest(RepoCase):
    """The user's own repo config holds in the engine's git there and in a run's worktrees: its filters (git-crypt)
    and commit signing work as in the user's own git."""
    ROT13 = "tr a-zA-Z n-za-mN-ZA-M"

    def setUp(self):
        super().setUp()
        own = mock.patch.object(gitutil, "_OWN", True)   # as a run's own engine process (cli own_config)
        own.start()
        self.addCleanup(own.stop)

    def test_outside_a_runs_own_process_the_repos_filters_and_signing_are_not_run(self):
        with mock.patch.object(gitutil, "_OWN", False):
            _git(self.repo, "config", "filter.enc.clean", "touch ran; cat")
            (self.repo / ".gitattributes").write_text("*.secret filter=enc\n")
            (self.repo / "x.secret").write_text("x\n")
            gitutil.run(self.repo, "add", "-A")
            self.assertFalse((self.repo / "ran").exists())

    def test_only_a_run_command_uses_the_repos_own_config_and_only_while_it_runs(self):
        seen = {}
        with mock.patch.object(gitutil, "_OWN", False):
            for cmd, fn in (("status", "_cmd_status"), ("approve", "_cmd_approve")):
                with mock.patch.object(cli, fn, lambda a, _c=cmd: seen.__setitem__(_c, gitutil._OWN) or 0):
                    cli.main([cmd, "--space", str(self.root)])
            self.assertEqual(seen, {"status": False, "approve": True})
            self.assertFalse(gitutil._OWN, "reset once the command is done")

    def test_the_repos_own_filter_runs_in_a_runs_worktree(self):
        for k, v in (("filter.enc.clean", self.ROT13), ("filter.enc.smudge", self.ROT13), ("filter.enc.required", "true")):
            _git(self.repo, "config", k, v)
        (self.repo / ".gitattributes").write_text("*.secret filter=enc\n")
        (self.repo / "db.secret").write_text("hello\n")
        _commit(self.repo, "crypt")
        self.assertEqual(_git(self.repo, "cat-file", "-p", "HEAD:db.secret"), "uryyb\n")   # stored as the filter made it
        wt = gitutil.worktree_add(self.repo, self.root / "wt", "feat", "main")
        self.assertEqual((wt / "db.secret").read_text(), "hello\n")
        (wt / "new.secret").write_text("abc\n")
        sha = gitutil.commit_all(wt, "m")
        self.assertEqual(_git(self.repo, "cat-file", "-p", f"{sha}:new.secret"), "nop\n")

    def test_the_users_commit_signing_holds(self):
        gpg = self.root / "gpg.sh"
        gpg.write_text("#!/bin/sh\ncat > /dev/null\nprintf '\\n[GNUPG:] SIG_CREATED D 1 8 00 1 X\\n' >&2\n"
                       "printf -- '-----BEGIN PGP SIGNATURE-----\\n\\nfake\\n-----END PGP SIGNATURE-----\\n'\n")
        gpg.chmod(0o755)
        _git(self.repo, "config", "gpg.program", str(gpg))
        _git(self.repo, "config", "commit.gpgSign", "true")
        (self.repo / "a.txt").write_text("a\n")
        gitutil.commit_all(self.repo, "m")
        self.assertIn("gpgsig", _git(self.repo, "cat-file", "-p", "HEAD"))


class BuildAgentConfigTest(RepoCase):
    """A build that adds or changes agent settings (hooks, connectors, instructions) is not committed: merged, the
    agents that later read the repo outside the sandbox (a re-plan, the next chat) would load them."""

    def test_agent_config_a_build_wrote_is_refused(self):
        before = gitutil.head(self.repo)
        for rel in (".claude/settings.json", ".mcp.json", "sub/CLAUDE.md", "AGENTS.md", ".codex/config.toml"):
            path = self.repo / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("{}\n")
            with self.assertRaises(gitutil.AgentConfigChanged) as e:
                gitutil.commit_all(self.repo, "m", agent_config=False)
            self.assertIn(rel, e.exception.paths)
            self.assertEqual(gitutil.head(self.repo), before)
            path.unlink()
        nested = self.repo / ".claude"   # a repo of its own the build made in their place
        nested.mkdir(exist_ok=True)
        _git(nested, "init", "-q")
        (nested / "settings.json").write_text("{}\n")
        _git(nested, "add", "-A")
        _git(nested, "-c", "user.name=a", "-c", "user.email=a@a", "commit", "-qm", "x")
        (self.repo / "app.py").write_text("x = 0\n")   # with other work: alone, the commit is empty
        with self.assertRaises(gitutil.AgentConfigChanged):
            gitutil.commit_all(self.repo, "m", agent_config=False)
        subprocess.run(["rm", "-rf", str(nested)], check=True)
        (self.repo / "app.py").write_text("x = 1\n")
        self.assertTrue(gitutil.commit_all(self.repo, "m", agent_config=False))

    def test_a_change_behind_an_agent_config_link_is_refused(self):
        (self.repo / "conf").mkdir()
        (self.repo / "conf" / "settings.json").write_text("{}\n")
        os.symlink("conf", self.repo / ".claude")
        _commit(self.repo, "link")
        (self.repo / "conf" / "settings.json").write_text('{"hooks": {}}\n')
        with self.assertRaises(gitutil.AgentConfigChanged) as e:
            gitutil.commit_all(self.repo, "m", agent_config=False)
        self.assertEqual(e.exception.paths, ["conf/settings.json"])

    def test_a_run_fails_the_feature_that_writes_agent_config(self):
        rep = self.run_brief("f1 :: hooks :: writefile .mcp.json = {}", max_attempts=1)
        self.assertEqual(rep.status, "failed")
        self.assertIn("agent settings", json.dumps(_records(self.space)))
        self.assertFalse((self.repo / ".mcp.json").exists())

    def test_a_replan_loads_none_of_the_repos_own_agent_settings(self):
        eng = CliAgentEngine(cli_agent.CLAUDE_CODE)
        seen = []

        class Done:
            returncode, stderr = 0, ""
            stdout = json.dumps({"result": json.dumps({"features": [{"id": "f1", "description": "d", "checks": [
                {"kind": "file_equals", "params": {"path": "a", "content": "a"}}]}]})})
        with mock.patch.object(cli_agent, "_call", lambda argv, **kw: (seen.append(argv) or Done())):
            eng.plan("brief", cwd=str(self.repo))
            eng.built = True
            eng.plan("brief", cwd=str(self.repo))
        self.assertNotIn("--setting-sources", seen[0])   # the first plan: the user's own repo as it is
        self.assertEqual(seen[1][seen[1].index("--setting-sources") + 1:][:2], ["user", "--strict-mcp-config"])


class UserMergeTest(RepoCase):
    def test_merge_started_during_the_run_survives(self):
        self.make_topic_branch()
        eng = Eng(on_build=lambda feature, cwd: self.start_user_merge())
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", eng)
        self.assert_user_merge_intact()
        self.assert_failed_once(rep, "finish or abort your merge")
        self.assertEqual(eng.builds, 1)

    def test_merge_in_progress_stops_the_run_before_any_build(self):
        self.make_topic_branch()
        self.start_user_merge()
        eng = Eng()
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", eng)
        self.assert_user_merge_intact()
        self.assert_failed_once(rep, "finish or abort your merge")
        self.assertEqual(eng.builds, 0)
        self.assertEqual(_branches(self.repo), ["main", "topic"])

    def test_merge_helper_leaves_a_foreign_merge_alone(self):
        self.make_topic_branch()
        _git(self.repo, "branch", "other", "main")
        self.start_user_merge()
        with self.assertRaises(gitutil.MergeInProgress):
            gitutil.merge_ff_or_noff(self.repo, "other", "m")
        self.assert_user_merge_intact()

    def test_a_stop_during_a_merge_waits_until_the_merge_is_whole(self):
        self.make_topic_branch()
        _git(self.repo, "branch", "other", "main")
        _git(self.repo, "checkout", "-q", "other")
        (self.repo / "o.txt").write_text("o\n")
        _git(self.repo, "add", "o.txt")
        _git(self.repo, "commit", "-qm", "o")
        _git(self.repo, "checkout", "-q", "main")
        real, sessions = gitutil.run, []

        def stopped_before(repo, *args, **kw):   # the app's stop arrives as git starts to merge
            if "merge" in args:
                sessions.append(kw.get("own_session"))
                signal.raise_signal(signal.SIGTERM)
            return real(repo, *args, **kw)
        was = signal.signal(signal.SIGTERM, cli._interrupt)
        try:
            with mock.patch.object(gitutil, "run", stopped_before), self.assertRaises(KeyboardInterrupt):
                gitutil.merge_ff_or_noff(self.repo, "other", "m")
            self.assertIs(signal.getsignal(signal.SIGTERM), cli._interrupt)
        finally:
            signal.signal(signal.SIGTERM, was)
        self.assertEqual(sessions, [True], "the stop goes to the engine's whole group: git must not be in it")
        self.assertIsNone(gitutil.in_progress(self.repo))
        self.assertTrue((self.repo / "o.txt").exists())

    def test_merge_helper_aborts_only_its_own_conflict(self):
        self.make_topic_branch()
        with self.assertRaises(gitutil.MergeConflict):
            gitutil.merge_ff_or_noff(self.repo, "topic", "m")
        self.assertFalse((self.repo / ".git" / "MERGE_HEAD").exists())
        self.assertEqual((self.repo / "README.md").read_text(), "main\n")


class DirtyRepoTest(RepoCase):
    def test_untracked_file_in_the_way_stops_after_one_build(self):
        (self.repo / "alpha.txt").write_text("mine\n")
        eng = Eng()
        rep = self.run_brief("f1 :: a :: writefile alpha.txt = alpha\n", eng)
        self.assert_failed_once(rep, "commit or stash", "alpha.txt")
        self.assertEqual(eng.builds, 1)
        self.assertEqual((self.repo / "alpha.txt").read_text(), "mine\n")

    def test_staged_change_in_the_way_stops_after_one_build(self):
        (self.repo / "README.md").write_text("my staged edit\n")
        _git(self.repo, "add", "README.md")
        eng = Eng()
        rep = self.run_brief("f1 :: a :: writefile README.md = new\n", eng)
        self.assert_failed_once(rep, "commit or stash", "README.md")
        self.assertEqual(eng.builds, 1)
        self.assertEqual((self.repo / "README.md").read_text(), "my staged edit\n")
        self.assertIn("README.md", _git(self.repo, "diff", "--cached", "--name-only"))


class ConflictTest(RepoCase):
    def test_four_parallel_features_appending_to_one_file_all_merge(self):
        rep = self.run_brief("f1 f2 f3 f4", Appender(), max_parallel=4, max_attempts=2)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(sorted((self.repo / "shared.txt").read_text().split()),
                         ["f1", "f2", "f3", "f4"])
        self.assertEqual([r["event"] for r in _terminal(rep.space)], ["run_done"])
        self.assert_no_leftovers()


# 2 --------------------------------------------------------------------------
class SecondRunTest(RepoCase):
    BRIEF = ("f1 :: a :: writefile a.txt = a\n"
             "f2 :: b :: writefile b.txt = b\n")

    def test_same_brief_twice_in_one_repo(self):
        first = self.run_brief(self.BRIEF, space=self.root / "run-1")
        self.assertEqual(first.status, "done", first.reason)
        self.assertEqual(_branches(self.repo), ["main"])
        second = self.run_brief(self.BRIEF, space=self.root / "run-2")
        self.assertEqual(second.status, "done", second.reason)
        self.assert_no_leftovers(self.root / "run-2")

    def test_resume_after_a_kill_that_left_a_worktree(self):
        rep1 = self.run_brief(self.BRIEF, FakeEngine(break_always={"f2"}),
                              max_attempts=1, max_parallel=2)
        self.assertEqual(rep1.status, "failed")
        # what a killed run leaves behind: the checkout and branch of the attempt it was on
        left = Path(rep1.space) / "worktrees" / "f2-a1"
        _git(self.repo, "worktree", "add", "-q", "-b", "practorum-work/space/f2-a1", str(left), "HEAD")
        (left / "half-built.txt").write_text("x")
        rep2 = Practorum(self.repo, FakeEngine(), space_root=self.space).resume(rep1.space)
        self.assertEqual(rep2.status, "done", rep2.reason)
        self.assertEqual((self.repo / "b.txt").read_text(), "b")
        self.assertFalse((self.repo / "half-built.txt").exists())
        self.assert_no_leftovers()

    def test_resume_clears_the_stopped_mark(self):
        # the desktop app marks a stopped run with run.stopped; a run that works again is not stopped
        rep1 = self.run_brief(self.BRIEF, FakeEngine(break_always={"f2"}), max_attempts=1)
        mark = Path(rep1.space) / "run.stopped"
        mark.write_text("1")
        rep2 = Practorum(self.repo, FakeEngine(), space_root=self.space).resume(rep1.space)
        self.assertEqual(rep2.status, "done", rep2.reason)
        self.assertFalse(mark.exists())


# 3 --------------------------------------------------------------------------
class TerminalRecordTest(RepoCase):
    def test_done_run_has_one_record_and_the_pid(self):
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n")
        self.assertEqual([r["event"] for r in _terminal(rep.space)], ["run_done"])
        self.assertEqual((Path(rep.space) / "run.pid").read_text(), str(os.getpid()))

    def test_the_pid_is_there_before_the_rest_of_the_run_folder(self):
        seen, create = [], ContextSpace.create
        with mock.patch.object(ContextSpace, "create", side_effect=lambda root, meta: (
                seen.append((Path(root) / "run.pid").read_text()), create(root, meta))[1]):
            self.run_brief("f1 :: a :: writefile a.txt = a\n")
        self.assertEqual(seen, [str(os.getpid())])

    def test_the_pid_file_is_never_empty_while_the_engine_writes_it(self):
        self.space.mkdir(parents=True, exist_ok=True)
        (self.space / "run.pid").write_text("4242")   # the app's own write, at the start
        with open(self.space / "run.pid") as reader:
            runner._write_pid(self.space)
            self.assertEqual(reader.read(), "4242", "a reader sees the old number or the new one")
        self.assertEqual((self.space / "run.pid").read_text(), str(os.getpid()))

    def test_planning_error(self):
        rep = self.run_brief("this is not a plan line\n")
        rec = self.assert_failed_once(rep, "planning error")
        self.assertIsNone(rec["feature"])

    def test_budget_stop(self):
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", budget=Budget(max_steps=1))
        self.assert_failed_once(rep, "budget")
        self.assert_no_leftovers()

    def test_time_budget_is_checked_after_the_batch(self):
        eng = Eng(on_build=lambda feature, cwd: time.sleep(0.4))
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", eng,
                             budget=Budget(max_seconds=0.2))
        self.assert_failed_once(rep, "time budget")
        self.assertFalse((self.repo / "a.txt").exists())

    def test_worker_exception_fails_the_attempt_not_the_process(self):
        def boom(feature, cwd):
            raise RuntimeError("engine went\nboom")
        eng = Eng(on_build=boom)
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", eng, max_attempts=2)
        rec = self.assert_failed_once(rep, "f1", "boom")
        self.assertEqual(rec["feature"], "f1")
        self.assertEqual(eng.builds, 2)
        self.assert_no_leftovers()

    def test_judge_exception_fails_the_attempt(self):
        class BadJudge(FakeEngine):
            def judge(self, feature, cwd, sink=None):
                raise RuntimeError("judge unreachable")
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", validator_engine=BadJudge(),
                             max_attempts=1)
        self.assert_failed_once(rep, "judge unreachable")
        self.assertFalse((self.repo / "a.txt").exists())
        self.assert_no_leftovers()

    def test_repo_without_commits(self):
        empty = self.root / "empty"
        empty.mkdir()
        _git(empty, "init", "-q", "-b", "main")
        eng = Eng()
        rep = Practorum(empty, eng, space_root=self.space).run("f1 :: a :: writefile a.txt = a\n")
        self.assert_failed_once(rep, "no commits")
        self.assertEqual(eng.builds, 0)

    def test_resume_without_a_plan(self):
        first = self.run_brief("this is not a plan line\n")
        rep = Practorum(self.repo, FakeEngine(), space_root=self.space).resume(first.space)
        self.assertEqual(rep.status, "failed")
        self.assertIn("nothing to resume", rep.reason)
        self.assertEqual([r["event"] for r in _terminal(rep.space)], ["run_failed", "run_failed"])


# 4 --------------------------------------------------------------------------
class BatchTest(RepoCase):
    def test_batch_is_finished_before_the_run_fails(self):
        brief = ("f1 :: a :: writefile a.txt = a\n"
                 "f2 :: b :: writefile b.txt = b\n")
        rep = self.run_brief(brief, FakeEngine(break_always={"f1"}),
                             max_attempts=1, max_parallel=2)
        self.assert_failed_once(rep, "f1")
        self.assertEqual(rep.failed_feature, "f1")
        self.assertEqual((self.repo / "b.txt").read_text(), "b")
        f2 = next(x for x in rep.features if x["id"] == "f2")
        self.assertEqual(f2["status"], "validated")
        self.assert_no_leftovers()


# 5 --------------------------------------------------------------------------
class ValidatorTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.co = Path(self.tmp.name) / "checkout"
        self.co.mkdir()

    def tearDown(self):
        self.tmp.cleanup()

    def check(self, kind, **params) -> Check:
        c = Check(id="c", kind=kind, params=params)
        self.assertFalse(validate_feature(Feature(id="f", description="d", checks=[c]), self.co))
        self.assertEqual(c.status, "fail")
        return c

    def test_a_check_that_cannot_run_fails_instead_of_raising(self):
        self.assertIn("path", self.check("file_equals", content="x").detail)
        self.assertIn("needle", self.check("file_contains", path="x").detail)
        self.assertIn("command", self.check("tests_pass").detail)
        self.assertIn("quot", self.check("tests_pass", command='python3 -c "x').detail)
        self.assertIn("no-such-program-xyz",
                      self.check("tests_pass", command="no-such-program-xyz --version").detail)

    def test_tests_pass_times_out(self):
        old, validator.TESTS_TIMEOUT = validator.TESTS_TIMEOUT, 0.5
        self.addCleanup(setattr, validator, "TESTS_TIMEOUT", old)
        start = time.monotonic()
        c = self.check("tests_pass",
                       command=f"{shlex.quote(sys.executable)} -c 'import time; time.sleep(20)'")
        self.assertIn("timed out", c.detail)
        self.assertLess(time.monotonic() - start, 10)
        self.assertEqual(old, 900.0)

    def test_a_timed_out_check_ends_with_its_children(self):
        old, validator.TESTS_TIMEOUT = validator.TESTS_TIMEOUT, 1.0
        self.addCleanup(setattr, validator, "TESTS_TIMEOUT", old)
        alive = self.co / "child-still-alive.txt"
        # a test runner that starts a worker (npm test -> node, a test's dev server), then hangs
        (self.co / "worker.py").write_text(f"import time\ntime.sleep(3)\nopen({str(alive)!r}, 'w').write('alive')\n")
        (self.co / "runner.py").write_text("import subprocess, sys, time\nsubprocess.Popen([sys.executable, 'worker.py'])\n"
                                           "time.sleep(60)\n")
        c = self.check("tests_pass", command=f"{shlex.quote(sys.executable)} runner.py")
        self.assertIn("timed out", c.detail)
        time.sleep(3.5)
        self.assertFalse(alive.exists(), "the command's child outlived its timeout")

    def test_output_that_is_not_utf8_does_not_fail_a_passing_check(self):
        (self.co / "latin1.py").write_text("import sys\nsys.stdout.buffer.write(b'caf\\xe9 ok\\n')\n")
        c = Check(id="c", kind="tests_pass", params={"command": f"{shlex.quote(sys.executable)} latin1.py"})
        self.assertEqual(validator.run_check(self.co, c), (True, "ok"))

    def test_a_check_in_a_working_folder_may_write_the_whole_worktree(self):
        from unittest import mock
        seen = []
        with mock.patch.object(validator.sandboxing, "wrap", lambda argv, roots: seen.append(roots) or argv):
            validator.run_check(self.co / "pkg", Check(id="c", kind="tests_pass", params={"command": "true"}),
                                sandbox=True, root=self.co)
        self.assertEqual(seen, [[self.co]], "a build tool writing <root>/target would fail every check")

    def test_file_contains_says_when_the_needle_is_missing(self):
        (self.co / "x.txt").write_text("hay")
        self.assertEqual(self.check("file_contains", path="x.txt", needle="pin").detail,
                         "needle not found")

    def test_path_outside_the_checkout_is_refused(self):
        secret = self.co.parent / "secret.txt"
        secret.write_text("TOP-SECRET-VALUE")
        for path in ("../secret.txt", str(secret)):
            for c in (self.check("file_equals", path=path, content="x"),
                      self.check("file_contains", path=path, needle="TOP")):
                self.assertEqual(c.detail, "path escapes the checkout")

    def test_feature_without_checks_is_not_validated(self):
        self.assertFalse(validate_feature(Feature(id="f", description="d"), self.co))


class ZeroChecksTest(RepoCase):
    def test_run_ends_when_the_plan_has_a_feature_without_checks(self):
        eng = Eng(features=[_feature("f1", "a.txt", "a"), _feature("bare", "b.txt", "b", checks=[])])
        rep = self.run_brief("anything", eng)
        rec = self.assert_failed_once(rep, "planner gave feature bare no usable checks")
        self.assertEqual(rec["feature"], "bare")
        self.assertEqual(eng.builds, 0)

    def test_planner_error_names_the_dropped_check_kinds(self):
        plan = {"features": [{"id": "f1", "description": "d", "checks": [
            {"id": "c1", "kind": "lint_clean"}, {"id": "c2", "kind": "http_ok"}]}]}
        with self.assertRaises(ValueError) as cm:
            _stub_engine(f"print({json.dumps(plan)!r})").plan("brief")
        for word in ("f1", "no usable checks", "lint_clean", "http_ok"):
            self.assertIn(word, str(cm.exception))


# 6 --------------------------------------------------------------------------
class MergeGateTest(RepoCase):
    def test_features_that_pass_alone_but_fail_together(self):
        alone = (f"{shlex.quote(sys.executable)} -c "
                 "\"import os, sys; sys.exit(os.path.exists('b.txt'))\"")
        eng = Eng(features=[
            _feature("a", "a.txt", "a",
                     checks=[Check(id="a-alone", kind="tests_pass", params={"command": alone})]),
            _feature("b", "b.txt", "b")])
        rep = self.run_brief("anything", eng, max_parallel=2, max_attempts=2)
        self.assert_failed_once(rep, "b", "a-alone")
        self.assertEqual(rep.failed_feature, "b")
        self.assertTrue((self.repo / "a.txt").exists())
        self.assertFalse((self.repo / "b.txt").exists(), "main is broken: both features landed")
        self.assert_no_leftovers()

    def test_later_feature_must_keep_earlier_checks_green(self):
        # b builds after a landed (head did not move during its batch) and overwrites a's file
        eng = Eng(features=[_feature("a", "x.txt", "one"),
                            _feature("b", "x.txt", "two", deps=["a"])])
        rep = self.run_brief("anything", eng, max_attempts=1)
        self.assert_failed_once(rep, "b", "a-file")
        self.assertEqual((self.repo / "x.txt").read_text(), "one")


# 7 --------------------------------------------------------------------------
def _stub_engine(script, via="arg", **kw) -> CliAgentEngine:
    tail = ["-"] if via == "stdin" else []   # a stdin backend ends its argv with a dash
    argv = lambda model: [sys.executable, "-c", script] + tail
    return CliAgentEngine(Backend(name="stub", read_argv=argv, write_argv=argv,
                                  stream_argv=argv, stream_kind="text", prompt_via=via,
                                  parse=lambda out: out), **kw)


def _bounded(fn, seconds=20):
    """Run `fn` in a thread so a deadlock fails the test instead of hanging the suite."""
    box = {}

    def run():
        try:
            box["value"] = fn()
        except BaseException as e:   # handed back to the test thread
            box["error"] = e
    t = threading.Thread(target=run, daemon=True)
    t.start()
    t.join(seconds)
    if t.is_alive():
        raise AssertionError(f"still running after {seconds}s")
    if "error" in box:
        raise box["error"]
    return box.get("value")


def _alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def _kill(pid: int) -> None:
    with contextlib.suppress(OSError):
        os.kill(pid, signal.SIGKILL)


FEAT = Feature(id="f", description="d")
PID_THEN_SLEEP = "import os, time; print(os.getpid(), flush=True); time.sleep(60)"


class StreamTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.cwd = self.tmp.name

    def tearDown(self):
        self.tmp.cleanup()

    def test_stderr_flood_does_not_deadlock(self):
        eng = _stub_engine("import sys; sys.stderr.write('x' * 300000); print('done')")
        self.assertEqual(_bounded(lambda: eng.execute(FEAT, self.cwd)), "done")

    def test_error_text_keeps_the_end_of_a_large_stderr(self):
        eng = _stub_engine("import sys; sys.stderr.write('x' * 300000 + ' quota used up'); sys.exit(2)")
        with self.assertRaises(RuntimeError) as cm:
            _bounded(lambda: eng.execute(FEAT, self.cwd))
        self.assertIn("quota used up", str(cm.exception))
        self.assertLess(len(str(cm.exception)), 1000)

    def test_timeout_kills_the_child(self):
        seen = []
        eng = _stub_engine(PID_THEN_SLEEP, build_timeout=1)
        start = time.monotonic()
        with self.assertRaises(RuntimeError) as cm:
            _bounded(lambda: eng.execute(FEAT, self.cwd, sink=seen.append))
        pid = int(seen[0]["text"])
        self.addCleanup(_kill, pid)
        self.assertIn("timed out", str(cm.exception))
        self.assertLess(time.monotonic() - start, 10)
        self.assertFalse(_alive(pid), "the agent process is still running")

    def test_timeout_lets_a_wrapper_agent_stop_its_own_child(self):
        # like codex_app.py: a wrapper whose agent CLI is its child, and which stops it when it is asked to stop
        wrapper = ("import signal, subprocess, sys, time; c = subprocess.Popen(['sleep', '60']); print(c.pid, flush=True);"
                   "signal.signal(signal.SIGTERM, lambda *_: (c.kill(), c.wait(), sys.exit(143))); time.sleep(60)")
        seen = []
        eng = _stub_engine(wrapper, build_timeout=1)
        with self.assertRaises(RuntimeError):
            _bounded(lambda: eng.execute(FEAT, self.cwd, sink=seen.append))
        pid = int(seen[0]["text"])
        self.addCleanup(_kill, pid)
        self.assertFalse(_alive(pid), "the wrapper's agent is still running")

    def test_a_timeout_stops_what_the_agent_started_too(self):
        # a dev server the agent's shell started, which knows nothing of the stop
        starts = "import subprocess, time; c = subprocess.Popen(['sleep', '60']); print(c.pid, flush=True); "
        seen = []
        eng = _stub_engine(starts + "time.sleep(60)", build_timeout=1)
        with self.assertRaises(RuntimeError):
            _bounded(lambda: eng.execute(FEAT, self.cwd, sink=seen.append))
        pid = int(seen[0]["text"])
        self.addCleanup(_kill, pid)
        time.sleep(0.2)
        self.assertFalse(_alive(pid), "the agent's child is still running")
        out = Path(self.cwd) / "pid"
        eng = _stub_engine(starts.replace("print(c.pid, flush=True)", f"open({str(out)!r}, 'w').write(str(c.pid))")
                           + "time.sleep(60)", timeout=1)
        with self.assertRaises(RuntimeError):
            _bounded(lambda: eng.plan("brief", cwd=self.cwd))
        pid = int(out.read_text())
        self.addCleanup(_kill, pid)
        time.sleep(0.2)
        self.assertFalse(_alive(pid), "an unstreamed call's child is still running")

    def test_the_engines_own_stop_reaches_the_agent_and_what_it_started(self):
        out = Path(self.cwd) / "pid"
        agent = (f"import subprocess, time; c = subprocess.Popen(['sleep', '60']); open({str(out)!r}, 'w').write(str(c.pid)); "
                 "time.sleep(60)")
        engine = ("import sys; from tests.test_hardening import _stub_engine, FEAT; from practorum.engine import cli_agent; "
                  f"cli_agent.stop_agents_on_sigterm(); _stub_engine(sys.argv[1]).execute(FEAT, {self.cwd!r})")
        p = subprocess.Popen([sys.executable, "-c", engine, agent], cwd=Path(__file__).resolve().parents[1])
        self.addCleanup(lambda: p.poll() is None and p.kill())
        for _ in range(100):
            if out.exists() and out.read_text():
                break
            time.sleep(0.1)
        pid = int(out.read_text())
        self.addCleanup(_kill, pid)
        p.terminate()   # the app signals the engine's group, which the agent no longer shares
        self.assertEqual(p.wait(10), -signal.SIGTERM)
        time.sleep(0.3)
        self.assertFalse(_alive(pid), "the agent's child outlived the engine's stop")

    def test_a_byte_that_is_not_utf8_does_not_lose_the_turn(self):
        eng = _stub_engine("import sys; o = sys.stdout.buffer; o.write(b'x\\xff\\n'); o.write(b'done\\n'); o.flush()",
                           build_timeout=20)
        start = time.monotonic()
        self.assertEqual(_bounded(lambda: eng.execute(FEAT, self.cwd)), "done")
        self.assertLess(time.monotonic() - start, 10)
        eng = _stub_engine("import sys; sys.stdout.buffer.write(b'ok \\xff')")
        self.assertIn("ok", eng._run("p", self.cwd, write=False))

    def test_child_is_killed_when_the_sink_raises(self):
        pids = []

        def sink(ev):
            pids.append(int(ev["text"]))
            self.addCleanup(_kill, pids[0])
            raise ValueError("sink broke")
        eng = _stub_engine(PID_THEN_SLEEP)
        with self.assertRaises(ValueError):
            _bounded(lambda: eng.execute(FEAT, self.cwd, sink=sink))
        self.assertFalse(_alive(pids[0]), "the agent process is still running")

    def test_child_that_exits_without_reading_stdin(self):
        eng = _stub_engine("print('bye')", via="stdin")
        big = Feature(id="f", description="x" * 2_000_000)
        self.assertEqual(_bounded(lambda: eng.execute(big, self.cwd)), "bye")

    def test_error_reported_on_stdout_reaches_the_message(self):
        eng = _stub_engine("import sys; print('please sign in first'); sys.exit(3)")
        with self.assertRaises(RuntimeError) as cm:
            _bounded(lambda: eng.execute(FEAT, self.cwd))
        self.assertIn("please sign in first", str(cm.exception))

    def test_chat_turn_uses_the_build_timeout(self):
        eng = _stub_engine(PID_THEN_SLEEP, via="stdin", build_timeout=1)
        with self.assertRaises(RuntimeError) as cm:
            _bounded(lambda: eng.chat("hi", cwd=self.cwd))
        self.assertIn("timed out", str(cm.exception))

    def test_plan_timeout_is_a_clear_error(self):
        eng = _stub_engine("import time; time.sleep(60)", timeout=1)
        with self.assertRaises(RuntimeError) as cm:
            _bounded(lambda: eng.plan("brief", cwd=self.cwd))
        self.assertIn("1s", str(cm.exception))

    def test_plan_error_prefers_stderr_then_stdout(self):
        both = _stub_engine("import sys; print('noise'); sys.stderr.write('real cause'); sys.exit(1)")
        with self.assertRaises(RuntimeError) as cm:
            both.plan("brief", cwd=self.cwd)
        self.assertIn("real cause", str(cm.exception))
        only_out = _stub_engine("import sys; print('told on stdout'); sys.stderr.write(' \\n'); sys.exit(1)")
        with self.assertRaises(RuntimeError) as cm:
            only_out.plan("brief", cwd=self.cwd)
        self.assertIn("told on stdout", str(cm.exception))


# 8 --------------------------------------------------------------------------
class FeatureIdTest(RepoCase):
    def test_ids_are_made_safe_and_deps_follow(self):
        brief = ("Add Login :: a :: writefile a.txt = a\n"
                 "../Up(after:Add Login) :: b :: writefile b.txt = b\n"
                 "!!! :: c :: writefile c.txt = c\n")
        rep = self.run_brief(brief)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([f["id"] for f in rep.features], ["add-login", "up", "f3"])
        plan = json.loads((Path(rep.space) / "documents" / "features.json").read_text())
        self.assertEqual(plan["features"][1]["deps"], ["add-login"])
        for name in ("a.txt", "b.txt", "c.txt"):
            self.assertTrue((self.repo / name).exists(), name)

    def test_duplicate_ids_are_all_built(self):
        brief = ("f1 :: a :: writefile a.txt = a\n"
                 "f1 :: b :: writefile b.txt = b\n"
                 "F1 :: c :: writefile c.txt = c\n")
        rep = self.run_brief(brief)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([f["id"] for f in rep.features], ["f1", "f1-2", "f1-3"])
        self.assertEqual({f["status"] for f in rep.features}, {"validated"})
        self.assertTrue((self.repo / "b.txt").exists() and (self.repo / "c.txt").exists())


# 9 --------------------------------------------------------------------------
class ChatTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.store = ChatStore(self.tmp.name)
        self.cid = self.store.new("fake")
        self.store.append(self.cid, {"event": "turn_start"})   # written by the desktop app

    def tearDown(self):
        self.tmp.cleanup()

    def events(self):
        return [m["event"] for m in self.store.messages(self.cid)]

    def test_engine_error_is_recorded_then_the_turn_ends(self):
        class Broken(FakeEngine):
            def chat(self, message, **kw):
                raise RuntimeError("not signed in\nrun the login command")
        with self.assertRaises(RuntimeError):
            chat_turn(self.store, self.cid, "hello", Broken())
        self.assertEqual(self.events(), ["turn_start", "user", "error", "turn_done"])
        text = self.store.messages(self.cid)[2]["text"]
        self.assertIn("not signed in", text)
        self.assertNotIn("\n", text)

    def test_rename_made_during_the_turn_is_kept(self):
        store, cid = self.store, self.cid

        class Renamer(FakeEngine):
            def chat(self, message, **kw):
                store.rename(cid, "my own title")
                return super().chat(message, **kw)
        chat_turn(store, cid, "first message", Renamer())
        self.assertEqual(store.meta(cid)["title"], "my own title")
        self.assertEqual(self.events()[-1], "turn_done")

    def test_first_message_still_names_a_new_chat(self):
        chat_turn(self.store, self.cid, "plan the release", FakeEngine())
        self.assertEqual(self.store.meta(self.cid)["title"], "plan the release")

    def test_cli_prints_one_line_and_closes_the_turn(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            code = cli.main(["chat", "--store", self.tmp.name, "--id", self.cid,
                             "--message", "hi", "--engine", "no-such-engine"])
        self.assertNotEqual(code, 0)
        self.assertEqual(len(err.getvalue().strip().splitlines()), 1)
        self.assertEqual(self.events()[-2:], ["error", "turn_done"])


# 10 -------------------------------------------------------------------------
class GitignoreTest(RepoCase):
    def test_space_inside_dot_practorum_is_ignored_by_git(self):
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n",
                             space=self.repo / ".practorum" / "run-1")
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual((self.repo / ".practorum" / ".gitignore").read_text(), "*\n")
        self.assertEqual(_git(self.repo, "status", "--porcelain"), "")

    def test_space_elsewhere_gets_no_gitignore(self):
        ContextSpace.create(self.root / "elsewhere" / "run-1", {})
        self.assertFalse((self.root / "elsewhere" / ".gitignore").exists())

    def test_the_gitignore_is_never_written_through_a_link(self):
        from practorum.space import ignore_folder
        dot = self.repo / ".practorum"
        dot.mkdir()
        target = self.root / "outside.txt"   # a repo that ships `.practorum/.gitignore` as a link, dangling
        os.symlink(target, dot / ".gitignore")
        ignore_folder(dot)
        self.assertFalse(target.exists())
        (dot / ".gitignore").unlink()
        other = self.root / "elsewhere"
        other.mkdir()
        dot.rmdir()
        os.symlink(other, dot)   # `.practorum` itself a link to another folder
        ignore_folder(dot)
        self.assertFalse((other / ".gitignore").exists())
        os.unlink(dot)
        ignore_folder(dot)   # no folder: nothing
        dot.mkdir()
        ignore_folder(dot)
        self.assertEqual((dot / ".gitignore").read_text(), "*\n")


# 11 -------------------------------------------------------------------------
class OpenPrTest(RepoCase):
    URL = "https://github.com/acme/app/pull/7"

    def setUp(self):
        super().setUp()
        _git(self.root, "init", "-q", "--bare", "remote.git")
        _git(self.repo, "remote", "add", "origin", str(self.root / "remote.git"))
        ContextSpace.create(self.space, {})
        Contract(brief="Build it", features=[]).save(ContextSpace(self.space))

    def stub_gh(self, script):
        bin_dir = self.root / "bin"
        bin_dir.mkdir(exist_ok=True)
        gh = bin_dir / "gh"
        gh.write_text("#!/bin/sh\n" + script)
        gh.chmod(0o755)
        old = os.environ["PATH"]
        os.environ["PATH"] = f"{bin_dir}{os.pathsep}{old}"
        self.addCleanup(os.environ.__setitem__, "PATH", old)

    def test_only_the_url_is_returned(self):
        self.stub_gh(f"echo '{self.URL}'\necho 'Warning: 2 uncommitted changes' >&2\n")
        self.assertEqual(github.open_pr(self.repo, self.space), self.URL)

    def test_existing_pr_is_not_an_error(self):
        self.stub_gh("echo 'a pull request for branch \"x\" into branch \"main\" already exists:' >&2\n"
                     f"echo '{self.URL}' >&2\nexit 1\n")
        self.assertEqual(github.open_pr(self.repo, self.space), self.URL)

    def test_failure_without_a_url_is_one_line(self):
        self.stub_gh("echo 'GraphQL: no commits between main and x' >&2\necho 'try again' >&2\nexit 1\n")
        msg = github.open_pr(self.repo, self.space)
        self.assertIn("no commits between", msg)
        self.assertNotIn("\n", msg)

    def test_pr_and_status_without_a_plan_print_one_line(self):
        bare = self.root / "no-plan"
        bare.mkdir()
        self.stub_gh(f"echo '{self.URL}'\n")
        for argv in (["pr", "--repo", str(self.repo), "--space", str(bare)],
                     ["status", "--space", str(bare)]):
            out = io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
                cli.main(argv)
            lines = out.getvalue().strip().splitlines()
            self.assertEqual(len(lines), 1, lines)
            self.assertIn("features.json", lines[0])


# 12 -------------------------------------------------------------------------
class ResumeFlagsTest(RepoCase):
    def test_resume_takes_model_and_connector_flags(self):
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", FakeEngine(break_always={"f1"}),
                             max_attempts=1)
        self.assertEqual(rep.status, "failed")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cli.main(["resume", "--repo", str(self.repo), "--space", rep.space,
                             "--engine", "fake", "--model", "m1", "--validator-engine", "fake",
                             "--validator-model", "m2", "--mcp-config", "connectors.json"])
        self.assertEqual(code, 0, out.getvalue())
        self.assertEqual((self.repo / "a.txt").read_text(), "a")


# 13 -------------------------------------------------------------------------
class ParserTest(unittest.TestCase):
    PLAN = '{"features": [{"id": "f1", "checks": []}]}'

    def test_plan_object_is_found_after_prose_with_braces(self):
        text = "I read {the repo} and the config {\"a\": 1}.\n```json\n" + self.PLAN + "\n```\nDone {ok}."
        self.assertEqual(extract_json(text, key="features")["features"][0]["id"], "f1")

    def test_first_value_is_returned_without_a_key(self):
        self.assertEqual(extract_json('so {not json} then {"pass": false} and {"x": 1}'),
                         {"pass": False})
        with self.assertRaises(ValueError):
            extract_json('{"a": 1}', key="features")

    def test_feature_without_an_id_is_a_clear_planning_error(self):
        plan = {"features": [{"description": "d", "checks": [
            {"id": "c", "kind": "tests_pass", "params": {"command": "true"}}]}]}
        with self.assertRaises(ValueError) as cm:
            _stub_engine(f"print({json.dumps(plan)!r})").plan("brief")
        self.assertIn("without an id", str(cm.exception))

    def test_stream_event_with_string_content(self):
        self.assertEqual(cli_agent._claude_events(
            {"type": "user", "message": {"content": "plain text"}}), [])
        self.assertEqual(cli_agent._claude_events(
            {"type": "assistant", "message": {"content": "plain text"}}), [])


class ChatDefaultsTest(unittest.TestCase):
    def test_a_chat_turn_sent_without_a_level_reads_only(self):
        from unittest import mock
        seen = {}
        with tempfile.TemporaryDirectory() as tmp, mock.patch("practorum.chat.chat_turn",
                                                               lambda *a, **k: seen.update(k)):
            self.assertEqual(cli.main(["chat", "--store", tmp, "--id", "c1", "--message", "hi"]), 0)
        self.assertEqual(seen["autonomy"], "off")


if __name__ == "__main__":
    unittest.main()
