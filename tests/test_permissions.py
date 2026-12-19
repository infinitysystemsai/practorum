"""Permission rules for builder commands: allow / ask / block, global and per project, kept outside the repo.

A fake `claude` on PATH records the argv a build gets, so the rules are checked where they reach the CLI.
"""
import json
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path

from practorum import permissions
from practorum.contract import Feature
from practorum.engine.cli_agent import CLAUDE_CODE, CODEX, CliAgentEngine

sys.path.insert(0, str(Path(__file__).parent))
from test_approval import _cli   # noqa: E402

FAKE_CLAUDE = """#!/usr/bin/env python3
import json, os, sys
with open(os.environ["FAKE_ARGV"], "w") as f:
    json.dump(sys.argv[1:], f)
print(json.dumps({"type": "result", "result": "done"}))
"""


class PermissionsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        self.repo = root / "repo"
        self.repo.mkdir()
        bin_dir = root / "bin"
        bin_dir.mkdir()
        (bin_dir / "claude").write_text(FAKE_CLAUDE)
        (bin_dir / "claude").chmod(0o755 | stat.S_IEXEC)
        self.argv_file = root / "argv.json"
        self.env = {"PRACTORUM_STATE": str(root / "state"), "FAKE_ARGV": str(self.argv_file),
                    "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}"}
        self.old = {k: os.environ.get(k) for k in self.env}
        os.environ.update(self.env)

    def tearDown(self):
        for k, v in self.old.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        self.tmp.cleanup()

    def save(self, path: Path, rules: dict):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(rules))

    def build(self, eng) -> list[str]:
        eng.execute(Feature(id="f", description="d"), self.repo)
        return json.loads(self.argv_file.read_text())

    def test_global_and_project_rules_merge_and_the_project_wins(self):
        self.save(permissions.global_file(), {"block": ["git push", "rm -rf"], "ask": ["npm publish"], "default_ask": False})
        self.save(permissions.project_file(self.repo), {"allow": ["git push"]})
        r = permissions.rules(self.repo)
        self.assertEqual(r, {"allow": ["git push"], "ask": ["npm publish"], "block": ["rm -rf"]})
        self.assertEqual(permissions.rules(None)["block"], ["git push", "rm -rf"], "another repo keeps the global rule")

    def test_the_files_live_outside_the_repo(self):
        for p in (permissions.global_file(), permissions.project_file(self.repo)):
            self.assertFalse(p.resolve().is_relative_to(self.repo.resolve()))
            self.assertTrue(p.is_relative_to(Path(os.environ["PRACTORUM_STATE"])))

    def test_bad_patterns_are_refused(self):
        for bad in ("", "a\nb", "Bash(x", "x" * 201, "rm (now)"):
            with self.assertRaises(ValueError, msg=bad):
                permissions.check(bad)
        self.assertEqual(permissions.check(" Bash(npm publish:*) "), "Bash(npm publish:*)")
        self.save(permissions.global_file(), {"block": ["Bash(x"]})
        with self.assertRaisesRegex(ValueError, "permissions.json is not valid"):
            permissions.rules(self.repo)

    def test_a_claude_build_gets_deny_and_ask_rules_and_asks_through_the_ask_server(self):
        eng = CliAgentEngine(CLAUDE_CODE)
        eng.permissions = {"allow": ["npm test"], "ask": ["git push"], "block": ["rm", "WebFetch(domain:evil.test)"]}
        eng.ask = {"dir": self.tmp.name, "log": str(Path(self.tmp.name) / "ask.jsonl"), "tag": {}}
        argv = self.build(eng)
        settings = json.loads(argv[argv.index("--settings") + 1])
        deny = settings["permissions"].pop("deny")
        self.assertEqual(settings["permissions"], {"allow": ["Bash(npm test:*)"], "ask": ["Bash(git push:*)"]})
        self.assertEqual(deny[:2], ["Bash(rm:*)", "WebFetch(domain:evil.test)"])
        self.assertIn("--permission-prompt-tool=mcp__practorum__approve", argv)
        self.assertIn("--dangerously-skip-permissions", argv, "the rules hold with the checks off (checked with the CLI)")
        self.assertTrue(argv[-1].startswith("Implement ONLY this one feature"), "the prompt stays last")

    def test_the_default_ask_list_holds_until_the_user_decides_the_same_command(self):
        r = permissions.rules(None)
        self.assertIn("rm -rf", r["ask"])
        self.assertIn("git push --force", r["ask"])
        self.assertIn("Bash(rm -rf:*)", permissions.claude_settings(r)["permissions"]["ask"])
        self.save(permissions.project_file(self.repo), {"allow": ["rm -rf build", "git push origin feature"], "block": ["sudo"]})
        r = permissions.rules(self.repo)
        self.assertIn("rm -rf", r["ask"], "an allow for one command never lifts the ask for others")
        self.assertEqual(permissions.winner(r, "rm -rf src")["result"], "ask")
        self.assertEqual(permissions.winner(r, "git push origin feature --force")["result"], "ask")
        self.assertEqual((r["block"], "sudo" in r["ask"]), (["sudo"], False), "the user's block wins")
        self.assertIn("git push --force", r["ask"], "the rest stay")
        self.save(permissions.global_file(), {"default_ask": False})
        self.assertEqual(permissions.rules(None)["ask"], [], "the switch turns the list off")

    def test_reading_secret_files_is_denied_until_the_switch_is_off(self):
        deny = permissions.claude_settings({})["permissions"]["deny"]
        for rule in ("Read(./.env)", "Read(~/.ssh/**)", "Read(**/*.pem)", "Read(**/id_ed25519)"):
            self.assertIn(rule, deny)
        argv = self.build(CliAgentEngine(CLAUDE_CODE))
        self.assertIn("Read(~/.ssh/**)", json.loads(argv[argv.index("--settings") + 1])["permissions"]["deny"], "a build with no rules too")
        self.save(permissions.global_file(), {"deny_secret_reads": False})
        self.assertEqual(permissions.claude_settings({}), {"permissions": {}})

    def test_saved_hooks_reach_builds_and_every_chat_through_the_settings(self):
        hook = {"event": "PreToolUse", "matcher": "Bash", "command": "/usr/local/bin/audit-bash"}
        self.save(permissions.global_file(), {"hooks": [hook], "deny_secret_reads": False})
        want = {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "/usr/local/bin/audit-bash"}]}]}
        self.assertEqual(permissions.claude_settings({})["hooks"], want)
        argv = self.build(CliAgentEngine(CLAUDE_CODE))
        self.assertEqual(json.loads(argv[argv.index("--settings") + 1])["hooks"], want, "a build with no rules too")
        from practorum.engine.cli_agent import chat_settings_argv
        high = chat_settings_argv("high")
        self.assertEqual(json.loads(high[high.index("--settings") + 1]), {"hooks": want}, "a High chat keeps them too")

    def test_a_bad_hook_is_refused_not_skipped(self):
        for bad in ({"event": "OnAnything", "matcher": "", "command": "x"}, {"event": "Stop", "matcher": "", "command": ""},
                    {"event": "Stop", "matcher": "", "command": "a\nb"}, {"event": "PreToolUse", "matcher": "x" * 201, "command": "x"},
                    "Stop"):
            self.save(permissions.global_file(), {"hooks": [bad]})
            with self.assertRaises(ValueError, msg=str(bad)):
                permissions.claude_settings({})

    def test_the_default_ask_list_covers_the_other_spellings_of_its_commands(self):
        r = permissions.rules(None)
        for cmd in ("rm -r -f x", "rm -f -r x", "rm -R x", "rm -v -rf x", "rm --recursive x", "/bin/rm -rf x", "/usr/bin/rm x",
                    "git push origin +main", "git push --force-with-lease", "git push origin main --force", "git push origin main -f",
                    "/usr/bin/sudo ls", "sudo rm x"):
            self.assertEqual(permissions.winner(r, cmd)["result"], "ask", cmd)
        for cmd in ("rm x", "rm -f x", "git push origin main", "ls -r"):
            self.assertEqual(permissions.winner(r, cmd)["result"], "none", cmd)
        self.save(permissions.global_file(), {"allow": ["sudo ls"]})
        r = permissions.rules(None)
        self.assertIn("sudo", r["ask"], "a narrow allow does not remove the whole sudo ask")
        self.assertEqual(permissions.winner(r, "sudo rm -rf /x")["result"], "ask")
        ask = permissions.claude_settings(r)["permissions"]["ask"]
        self.assertIn("Bash(git push * +*)", ask, "a wildcard rule reaches the CLI as it is")
        self.assertIn("Bash(rm -r:*)", ask)

    def test_a_chat_below_high_asks_before_the_default_list(self):
        from practorum.engine.cli_agent import chat_level, chat_settings_argv
        low = chat_settings_argv(chat_level("low", False))
        self.assertIn("Bash(rm -rf:*)", json.loads(low[1])["permissions"]["ask"])
        self.assertEqual(low[0], "--settings")
        self.assertIn("Bash(git push --force:*)", json.loads(chat_settings_argv(chat_level("medium", False))[1])["permissions"]["ask"])
        self.assertEqual(chat_settings_argv(chat_level("high", False)), [], "High runs without asking")
        plan = json.loads(chat_settings_argv(chat_level("high", True))[1])["permissions"]
        self.assertEqual(("ask" in plan, "Read(./.env)" in plan["deny"]), (False, True), "planning writes nothing but reads")
        self.assertTrue(chat_settings_argv(chat_level("high", False, untrusted=True)), "an untrusted High chat runs at Medium, and asks")
        self.assertEqual(chat_level("bogus", False), "off")
        self.save(permissions.global_file(), {"default_ask": False, "deny_secret_reads": False})
        self.assertEqual(chat_settings_argv(chat_level("low", False)), [])

    def test_rule_tester_reports_the_winning_rule(self):
        self.save(permissions.global_file(), {"block": ["git push --force"]})
        self.save(permissions.project_file(self.repo), {"allow": ["git push", "git status", "git commit"]})
        r = permissions.rules(self.repo)
        got = permissions.winner(r, "git push --force origin")
        self.assertEqual((got["result"], got["rule"]), ("block", "git push --force"))
        self.assertEqual(got["tokens"], ["git", "push", "--force"])
        self.assertEqual(permissions.winner(r, "git push origin main")["result"], "allow")
        self.assertEqual(permissions.winner(r, "ls")["result"], "none")
        self.assertEqual(permissions.winner({"allow": ["Bash(npm test:*)"]}, "npm test --watch")["result"], "allow")

    def test_rule_tester_reads_tricky_shell_and_fails_closed(self):
        r = {"allow": ["git status", "git commit", "echo"], "ask": ["rm -rf"], "block": ["git push --force"]}
        w = lambda cmd: permissions.winner(r, cmd)["result"]   # noqa: E731
        self.assertEqual(w("git status; git push --force"), "block", "each part of a chain is checked")
        self.assertEqual(w("git status && rm -rf build"), "ask")
        self.assertEqual(w("git status || echo x | git push --force"), "block")
        self.assertEqual(w('git commit -m "fix; rm -rf / && done"'), "allow", "operators inside quotes are text")
        self.assertEqual(w("git commit -m 'a | git push --force'"), "allow")
        self.assertEqual(w("FOO=1 BAR='x y' git push --force"), "block", "an env prefix does not hide the command")
        for cmd in ("echo $(git push --force)", "echo `rm -rf /`", 'echo "$(ls)"', "git status\ngit push --force",
                    "echo 'unclosed", "env git push --force", "sh -c 'git push --force'", "eval git status",
                    "xargs rm -rf", "cat <(ls)", ""):
            self.assertEqual(w(cmd), "ask", f"fails closed on {cmd!r}")
        self.assertEqual(w("git status & git push --force"), "block", "a background job is a part too")
        self.assertEqual(w("git status > out.txt 2>&1"), "allow", "a redirection is not a command")
        self.assertEqual(w("(git push --force)"), "ask", "a subshell")

    def test_no_rules_no_flags(self):
        self.save(permissions.global_file(), {"default_ask": False, "deny_secret_reads": False})
        argv = self.build(CliAgentEngine(CLAUDE_CODE))
        self.assertNotIn("--settings", argv)
        self.assertFalse(any(a.startswith("--permission-prompt-tool") for a in argv))

    def test_codex_says_it_cannot_enforce_them(self):
        eng = CliAgentEngine(CODEX)
        eng.permissions = {"block": ["rm"]}
        events = []
        self.assertEqual(eng._permission_argv(events.append), [])
        self.assertIn("not enforced for Codex", events[0]["text"])

    def test_the_cli_builder_gets_the_rules_and_a_bad_file_is_one_line(self):
        from practorum import cli
        self.save(permissions.project_file(self.repo), {"block": ["curl"]})
        eng = cli._engines({"engine": "claude-code", "repo": str(self.repo)})[0]
        self.assertEqual(eng.permissions["block"], ["curl"])
        self.save(permissions.global_file(), {"ask": ["Bash(("]})
        brief = Path(self.tmp.name) / "brief.txt"
        brief.write_text("f1 :: a :: writefile a.txt = a\n")
        code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "claude-code",
                              "--out", str(Path(self.tmp.name) / "space"))
        self.assertEqual(code, 2)
        self.assertEqual(len(err.strip().splitlines()), 1, err)
        self.assertIn("permissions.json is not valid", err)


if __name__ == "__main__":
    unittest.main()
