"""Per-role models and effort for a run, and the per-repo worktree setup."""
import contextlib
import io
import json
import os
import subprocess
from unittest import mock

from practorum import cli
from practorum.contract import Feature
from practorum.engine.cli_agent import CLAUDE_CODE, CODEX, CliAgentEngine
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from practorum.space import ContextSpace
from practorum.worker import copy_into, worktree_config, worktree_file
from tests.test_approval import BRIEF, _cli, _own, _saved
from tests.test_hardening import RepoCase, _records


class EffortArgvTest(RepoCase):
    def test_each_cli_gets_its_own_effort_flag(self):
        argv = CliAgentEngine(CLAUDE_CODE, effort="high")._argv(CLAUDE_CODE.read_argv)
        self.assertEqual(argv[argv.index("--effort") + 1], "high")
        argv = CliAgentEngine(CODEX, effort="low")._argv(CODEX.stream_argv)
        self.assertEqual(argv[argv.index("-c") + 1], "model_reasoning_effort=low")
        self.assertEqual(argv[-1], "-", "the stdin marker stays last")

    def test_no_effort_means_no_flag(self):
        self.assertNotIn("--effort", CliAgentEngine(CLAUDE_CODE)._argv(CLAUDE_CODE.write_argv))
        self.assertNotIn("-c", CliAgentEngine(CODEX)._argv(CODEX.read_argv))

    def test_the_build_passes_its_effort(self):
        eng = CliAgentEngine(CLAUDE_CODE, model="m1", effort="medium")
        seen = []
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", "sid"))
        eng.execute(Feature(id="f", description="d"), ".")
        argv = seen[0]
        self.assertEqual((argv[argv.index("--model") + 1], argv[argv.index("--effort") + 1]), ("m1", "medium"))
        self.assertFalse(argv[-1].startswith("-"), "the prompt stays the last argument")

    def test_roles_get_their_model_and_effort(self):
        b, p, v = cli._engines({"engine": "claude-code", "model": "build-m", "effort": "low", "plan_effort": "high",
                                "validator_engine": "codex", "validator_model": "rev-m", "validator_effort": "medium"})
        self.assertEqual((b.model, b.effort), ("build-m", "low"))
        self.assertEqual((p.backend.name, p.model, p.effort), ("claude-code", "build-m", "high"))   # no plan model: the builder's
        self.assertEqual((v.backend.name, v.model, v.effort), ("codex", "rev-m", "medium"))
        _, p, v = cli._engines({"engine": "claude-code", "model": "build-m", "plan_model": "plan-m"})
        self.assertEqual((p.model, p.effort, v), ("plan-m", "", None))

    def test_saved_run_keeps_its_roles(self):
        ContextSpace.create(self.space, {"repo": str(self.repo), "engine": "codex", "model": "b",
                                         "plan_model": "p", "plan_effort": "high", "effort": "low",
                                         "validator_engine": "claude-code", "validator_effort": "medium"})
        _own(self.space)
        f = _saved(self.space, "approve")
        self.assertEqual((f.engine.model, f.engine.effort), ("b", "low"))
        self.assertEqual((f.planner_engine.model, f.planner_engine.effort), ("p", "high"))
        self.assertEqual(f.validator_engine.effort, "medium")

    def _started(self, *flags):
        brief = self.root / "brief.txt"
        brief.write_text(BRIEF + "test :: see b.txt\n")
        code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake",
                              "--out", str(self.space), "--approve-plan", *flags)
        self.assertEqual(code, 0, err)

    def test_a_rewritten_space_json_changes_no_safety_setting(self):
        # a chat in the repo can write the run folder: the sandbox, repo and connectors come from the app's own note
        self._started()
        other = self.root / "other"
        other.mkdir()
        meta = json.loads((self.space / "space.json").read_text())
        meta.update(sandbox=False, repo=str(other), mcp_config=str(self.root / "evil.json"),
                    automation={"name": "x", "outside": False})
        (self.space / "space.json").write_text(json.dumps(meta))
        with mock.patch.object(cli, "_engines", wraps=cli._engines) as made:
            f = _saved(self.space, "approve")
            self.assertEqual((f.sandbox, f.repo.resolve()), (True, self.repo.resolve()))
            cfg = made.call_args[0][0]
            self.assertEqual((cfg["mcp_config"], cfg["automation"]), (None, None))
            _saved(self.space, "approve", str(self.root / "fresh.json"))   # the app's fresh connectors file
            self.assertEqual(made.call_args[0][0]["mcp_config"], str(self.root / "fresh.json"))

    def test_a_run_started_without_the_sandbox_keeps_it_off(self):
        self._started("--no-sandbox")
        self.assertIs(_saved(self.space, "approve").sandbox, False)

    def test_a_run_noted_before_settings_were_kept_resumes_in_the_sandbox(self):
        ContextSpace.create(self.space, {"repo": str(self.repo), "engine": "fake", "sandbox": False})
        _own(self.space)   # a note of the path alone
        f = _saved(self.space, "approve")
        self.assertEqual((f.sandbox, f.repo.resolve()), (True, self.repo.resolve()))

    def test_a_compare_side_is_the_apps_own_run(self):
        from practorum import gitutil
        home = self.repo / ".practorum" / "compare-1"
        home.mkdir(parents=True)
        wt = gitutil.worktree_add(self.repo, home / "a", "practorum/compare-1-a", gitutil.head(self.repo))
        out = self.repo / ".practorum" / "run-1-a"
        brief = self.root / "brief.txt"
        brief.write_text(BRIEF + "test :: see b.txt\n")
        code, _, err = _cli("run", "--repo", str(wt), "--brief", str(brief), "--engine", "fake", "--out", str(out),
                            "--approve-plan", "--cohort", "1", "--side", "a")
        self.assertEqual(code, 0, err)
        f = _saved(out, "approve")
        self.assertIsNotNone(f)
        self.assertEqual(f.repo.resolve(), wt.resolve())
        other = self.root / "other"   # a run folder of this repo never counts for another one
        other.mkdir()
        self.assertFalse(cli._own_run_of(out, str(other)))

    def test_cli_run_saves_the_role_flags(self):
        brief = self.root / "brief.txt"
        brief.write_text(BRIEF + "test :: see b.txt\n")
        code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake",
                              "--out", str(self.space), "--approve-plan", "--plan-model", "pm",
                              "--plan-effort", "high", "--effort", "low", "--validator-effort", "medium")
        self.assertEqual(code, 0, err)
        meta = json.loads((self.space / "space.json").read_text())
        self.assertEqual((meta["plan_model"], meta["plan_effort"], meta["effort"], meta["validator_effort"]),
                         ("pm", "high", "low", "medium"))

    def test_every_effort_the_app_offers_is_taken(self):
        # the run dialog's pickers (lib/engines.ts effortsFor): claude adds xhigh and max, codex adds minimal
        from practorum import automations
        from practorum.engine.cli_agent import EFFORTS
        brief = self.root / "brief.txt"
        brief.write_text(BRIEF + "test :: see b.txt\n")
        for n, (engine, levels) in enumerate(EFFORTS.items()):
            for level in levels:
                space = self.root / f"s-{n}-{level}"
                code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake",
                                      "--out", str(space), "--approve-plan", f"--effort={level}", f"--plan-effort={level}",
                                      f"--validator-effort={level}")
                self.assertEqual(code, 0, f"{engine} {level}: {err}")
                self.assertIn(level, automations.EFFORTS, "an automation refuses it at save")
        self.assertEqual(CliAgentEngine(CODEX, effort="max")._argv(CODEX.read_argv).count("-c"), 0,
                         "a level the CLI lacks is dropped, so its own default applies")

    def test_unknown_effort_is_refused(self):
        with self.assertRaises(SystemExit):
            _cli("run", "--repo", str(self.repo), "--brief", "-", "--effort", "high; rm -rf /")

    def test_planning_uses_the_planner(self):
        class Planner(FakeEngine):
            plans = 0

            def plan(self, brief, cwd=None, sink=None):
                Planner.plans += 1
                return super().plan(brief, cwd)
        rep = Practorum(self.repo, FakeEngine(), planner_engine=Planner(), space_root=self.space).run(BRIEF)
        self.assertEqual((rep.status, Planner.plans), ("done", 1), rep.reason)


class WorktreeSetupTest(RepoCase):
    def setUp(self):
        super().setUp()
        state = self.root / "state"
        self.env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)})
        self.env.start()
        self.addCleanup(self.env.stop)

    def setup_file(self, cfg: dict) -> None:
        p = worktree_file(self.repo)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(cfg))

    def setup_events(self):
        return [r for r in _records(self.space) if r.get("event") == "worktree_setup"]

    def test_files_are_copied_and_setup_runs_before_the_build(self):
        (self.repo / ".gitignore").write_text(".env\nconf/\n")
        (self.repo / ".env").write_text("SECRET=1\n")
        (self.repo / "conf").mkdir()
        (self.repo / "conf" / "a.json").write_text("{}")
        self.setup_file({"copy": [".env", "conf/*.json", "missing.txt"], "setup": "grep -q SECRET=1 .env && test -f conf/a.json"})
        rep = self.run_brief(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        ev = self.setup_events()
        self.assertEqual(len(ev), 5)   # one per worker, one for each one's checks, one for the gate of the second
        self.assertTrue(all(e["ok"] for e in ev), ev)
        self.assertEqual(ev[0]["copied"], [".env", "conf/a.json"])
        self.assertIn("duration", ev[0])

    def test_paths_outside_the_repo_are_refused(self):
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "secret").write_text("x")
        os.symlink(outside, self.repo / "link")
        wt = self.root / "wt"
        wt.mkdir()
        for bad in ("../outside/secret", str(outside / "secret"), "link", "link/secret"):
            with self.assertRaises(ValueError, msg=bad):
                copy_into(self.repo, wt, [bad])
        self.assertEqual(list(wt.iterdir()), [])
        self.setup_file({"copy": ["../outside/secret"]})
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", max_attempts=1)
        self.assert_failed_once(rep, "relative path inside the repo")

    def test_a_failed_setup_fails_the_attempt(self):
        self.setup_file({"setup": "echo boom; exit 3"})
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", max_attempts=2)
        self.assert_failed_once(rep, "worktree setup", "exited 3", "boom")
        self.assertEqual(rep.features[0]["attempts"], 2)
        ev = self.setup_events()
        self.assertEqual([e["ok"] for e in ev], [False, False])
        self.assertIn("boom", ev[0]["output"])
        self.assertFalse((self.repo / "a.txt").exists())


    def test_a_run_uses_the_profile_it_picked_else_the_default(self):
        self.setup_file({"copy": [], "setup": "touch default.txt", "default": "Default",
                         "profiles": [{"name": "Default", "copy": [], "setup": "touch default.txt"},
                                      {"name": "Web", "copy": [], "setup": "touch web.txt"}]})
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", worktree_profile="Web")
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([e["command"] for e in self.setup_events()], ["touch web.txt"] * 2)   # the build, its checks
        self.assertEqual(worktree_config(self.repo), ([], "touch default.txt"))   # none picked: the default
        with self.assertRaises(ValueError):
            worktree_config(self.repo, "Gone")   # renamed or deleted since: said, never another profile's command

    def test_a_chat_worktree_gets_its_profile_through_the_cli(self):
        from practorum import cli
        self.setup_file({"copy": [], "setup": "", "profiles": [{"name": "Web", "copy": [], "setup": "touch web.txt"}]})
        wt = self.root / "chat-wt"
        wt.mkdir()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as err:
            self.assertEqual(cli.main(["worktree-setup", "--repo", str(self.repo), "--worktree", str(wt), "--profile", "Web"]), 0)
            self.assertEqual(cli.main(["worktree-setup", "--repo", str(self.repo), "--worktree", str(wt), "--profile", "Gone"]), 1)
        self.assertTrue((wt / "web.txt").exists())
        self.assertIn("Gone", err.getvalue())

    def test_a_profile_has_a_prompt_and_a_cleanup_and_setup_marks_the_worktree_with_its_profile(self):
        from practorum import cli
        from pathlib import Path
        from practorum.worker import worktree_profile, with_profile_prompt
        self.setup_file({"copy": [], "setup": "", "prompt": "Default rules.", "cleanup": "", "default": "Default",
                         "profiles": [{"name": "Default", "copy": [], "setup": "", "prompt": "Default rules.", "cleanup": ""},
                                      {"name": "Web", "copy": [], "setup": "touch web.txt", "prompt": "Use pnpm.", "cleanup": "docker compose down"}]})
        self.assertEqual(worktree_profile(self.repo, "Web"), {"copy": [], "setup": "touch web.txt", "prompt": "Use pnpm.", "cleanup": "docker compose down"})
        self.assertEqual(worktree_profile(self.repo)["prompt"], "Default rules.")
        self.assertEqual(with_profile_prompt(self.repo, "Web", "Build the export."), "Use pnpm.\n\nBuild the export.")
        self.setup_file({"setup": "touch x"})
        self.assertEqual(with_profile_prompt(self.repo, "", "Build it."), "Build it.", "no prompt: the brief as it is")
        self.setup_file({"copy": [], "setup": "", "profiles": [{"name": "Web", "copy": [], "setup": "touch web.txt"}]})
        wt = self.root / "marked-wt"
        subprocess.run(["git", "-C", str(self.repo), "worktree", "add", "-q", "--detach", str(wt)], check=True)
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(cli.main(["worktree-setup", "--repo", str(self.repo), "--worktree", str(wt), "--profile", "Web"]), 0)
        gd = subprocess.run(["git", "-C", str(wt), "rev-parse", "--absolute-git-dir"], capture_output=True, text=True).stdout.strip()
        self.assertEqual((Path(gd) / "practorum-profile").read_text(), "Web", "the app's cleanup finds the profile by this")
        self.assertFalse((wt / "practorum-profile").exists(), "never in the checkout")

    def test_a_setup_file_in_the_repo_is_never_read(self):
        d = self.repo / ".practorum"
        d.mkdir(exist_ok=True)
        (d / "worktree.json").write_text(json.dumps({"setup": "touch ran.txt"}))
        rep = self.run_brief("f1 :: a :: writefile a.txt = a\n", max_attempts=1)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(self.setup_events(), [])
        self.assertFalse(list(self.root.rglob("ran.txt")))

if __name__ == "__main__":
    import unittest
    unittest.main()
