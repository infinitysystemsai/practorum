import json
import tempfile
import unittest

from practorum.chat import ChatStore, side_question
from practorum.engine.cli_agent import CLAUDE_CODE, CODEX, CliAgentEngine


def _engine(backend):
    eng, seen = CliAgentEngine(backend), []
    eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append((argv, kw.get("env"))) or ("ok", "sid"))
    return eng, seen


class SideActsTest(unittest.TestCase):
    """A side question acts under the chat's rules, but nothing in it may reach other agents, ask the user or outlive it."""

    def test_claude_side_turn_has_the_chat_level_only_safe_tools_and_no_background_work(self):
        eng, seen = _engine(CLAUDE_CODE)
        eng.side = True
        eng.chat("fix the typo", autonomy="low")
        argv, env = seen[0]
        self.assertEqual(argv[argv.index("--permission-mode") + 1], "acceptEdits", "the chat's own level")
        tools = next(a for a in argv if a.startswith("--tools=")).split("=", 1)[1].split(",")
        self.assertIn("Edit", tools)
        self.assertIn("Bash", tools)
        for t in ("Task", "Agent", "AskUserQuestion", "CronCreate", "Monitor", "Workflow", "SendMessage", "EnterWorktree"):
            self.assertNotIn(t, tools)
        self.assertFalse(any(a.startswith("--permission-prompt-tool") for a in argv), "no dialogs: what would ask is refused")
        self.assertIn("--settings", argv, "the chat's ask list and secret denials still hold")
        self.assertEqual((env or {}).get("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS"), "1")
        self.assertEqual((env or {}).get("CLAUDE_CODE_DISABLE_CRON"), "1")
        servers = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"] if "--mcp-config" in argv else {}
        self.assertFalse([s for s in servers if s.startswith("practorum_")], "no ask, track, browser or computer server")

    def test_codex_side_turn_has_no_subagents_and_no_background_terminals(self):
        eng, seen = _engine(CODEX)
        eng.side = True
        eng.chat("fix the typo", autonomy="medium", resume_id="s1", fork=True)
        argv = seen[0][0]
        self.assertTrue(argv[3].endswith("codex_app.py"), "through the app server, with exec's own arguments")
        disabled = [argv[i + 1] for i, a in enumerate(argv) if a == "--disable"]
        self.assertEqual(sorted(disabled), ["multi_agent", "multi_agent_v2", "unified_exec"])
        self.assertLess(max(i for i, a in enumerate(argv) if a == "--disable"), argv.index("fork"), "exec's own flags")

    def test_a_plain_chat_turn_is_unchanged(self):
        eng, seen = _engine(CLAUDE_CODE)
        eng.chat("hi", autonomy="low")
        self.assertFalse([a for a in seen[0][0] if a.startswith("--tools=")])
        self.assertIsNone(seen[0][1])

    def test_side_question_uses_the_chat_level_except_for_an_orchestrator(self):
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("claude-code", cwd="/repo")
            got = []

            class Eng:
                side = False

                def chat(self, prompt, **kw):
                    got.append({"side": self.side, **kw})
                    return "ok", "s2"

            side_question(store, cid, "fix it", Eng(), autonomy="medium")
            self.assertEqual((got[0]["autonomy"], got[0]["side"]), ("medium", True))
            side_question(store, cid, "and this", Eng())
            self.assertEqual(got[1]["autonomy"], "off", "read only unless the app sends the chat's level")
            store.set_meta(cid, track="abc123")
            side_question(store, cid, "go", Eng(), autonomy="high")
            self.assertEqual(got[2]["autonomy"], "off", "an orchestrator reads only")
            store.set_meta(cid, track="", untrusted=True)
            side_question(store, cid, "go", Eng(), autonomy="high")
            self.assertTrue(got[3]["untrusted"], "the engine keeps someone else's checkout restricted")


if __name__ == "__main__":
    unittest.main()
