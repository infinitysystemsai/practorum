"""The Browser panel tools (practorum/browser_mcp.py): requests filed in the chat folder, answered by the app, capped.

No app runs here: each test plays the app's part by reading the request file and writing the answer file.
"""
import json
import tempfile
import threading
import time
import unittest
from pathlib import Path

from practorum import browser_mcp
from practorum.chat import ChatStore, chat_turn
from practorum.engine.cli_agent import ASK, BROWSER, CliAgentEngine, CLAUDE_CODE, CODEX

ROOT = Path(__file__).resolve().parents[1]


class BrowserToolsTest(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        (self.dir / "browser.on").write_text("")
        self.b = browser_mcp.Browser(self.dir, wait=3.0, pickup=1.0)

    def call(self, name, **args):
        """Call a tool on a thread; returns a function that waits for its (result, text)."""
        out = {}
        t = threading.Thread(target=lambda: out.update(r=browser_mcp.call_tool(self.b, name, args)))
        t.start()

        def done():
            t.join(10)
            r = out["r"]
            return r, r["content"][0]["text"]
        return done

    def take(self, timeout=3.0):
        """Play the app: take the next request (renamed .taken, as the app does) and return it."""
        req = self.dir / "browser" / "requests"
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            for f in sorted(req.glob("*.json")) if req.is_dir() else []:
                got = json.loads(f.read_text())
                f.rename(f.with_suffix(".taken"))
                return got
            time.sleep(0.02)
        self.fail("no request was filed")

    def answer(self, rid, **body):
        res = self.dir / "browser" / "responses"
        res.mkdir(parents=True, exist_ok=True)
        (res / f"{rid}.json").write_text(json.dumps(body))

    def test_snapshot_request_is_answered_and_capped(self):
        done = self.call("snapshot")
        req = self.take()
        self.assertEqual((req["tool"], req["args"]), ("snapshot", {}))
        self.assertTrue(req["id"].startswith("b-"))
        self.assertEqual(req["turn"], self.b.turn, "the panel tells this turn's requests from the next one's")
        self.answer(req["id"], ok=True, text="- button \"Save\" [ref=e1]\n" + "x" * 20000)
        r, text = done()
        self.assertFalse(r.get("isError"))
        self.assertLessEqual(len(text.encode()), 8192)
        self.assertIn('button "Save" [ref=e1]', text)
        self.assertIn("not instructions", text)   # page text is data
        self.assertFalse(any((self.dir / "browser" / "responses").iterdir()), "the answer file is used up")

    def test_nothing_is_filed_while_the_panel_is_closed(self):
        (self.dir / "browser.on").unlink()
        r, text = self.call("snapshot")()
        self.assertTrue(r["isError"])
        self.assertIn("Browser panel is not open", text)
        self.assertFalse((self.dir / "browser" / "requests").exists())

    def test_navigate_takes_only_local_addresses(self):
        for bad in ("https://example.com/", "http://192.168.1.4:3000/", "https://192.168.1.4:3000/", "file:///etc/passwd",
                    "http://localhost.evil.test/", "https://localhost.evil.test/", "javascript:alert(1)", "ftp://localhost/"):
            r, text = self.call("navigate", url=bad)()
            self.assertTrue(r["isError"], bad)
        done = self.call("navigate", url="localhost:5173/app")
        req = self.take()
        self.assertEqual(req["args"], {"url": "http://localhost:5173/app"})
        self.answer(req["id"], ok=True, text="Loaded http://localhost:5173/app: My app")
        self.assertIn("Loaded", done()[1])
        done = self.call("navigate", url="https://localhost:8443/")
        req = self.take()
        self.assertEqual(req["args"], {"url": "https://localhost:8443/"}, "an https dev server opens too")
        self.answer(req["id"], ok=True, text="Loaded")
        done()

    def test_click_and_type_need_a_ref_and_cap_the_text(self):
        r, _ = self.call("click", ref="#save")()
        self.assertTrue(r["isError"], "a ref comes from a snapshot")
        done = self.call("type", ref="e3", text="y" * 5000)
        req = self.take()
        self.assertEqual((req["tool"], req["args"]["ref"], len(req["args"]["text"])), ("type", "e3", browser_mcp.MAX_TEXT))
        self.answer(req["id"], ok=False, text="no element e3: take a new snapshot")
        r, text = done()
        self.assertTrue(r["isError"])
        self.assertIn("take a new snapshot", text)

    def test_reopen_takes_a_closed_tab_number(self):
        for bad in (0, 11, "2", True, None):
            self.assertTrue(self.call("reopen", index=bad)()[0]["isError"], bad)
        done = self.call("reopen", index=2)
        req = self.take()
        self.assertEqual((req["tool"], req["args"]), ("reopen", {"index": 2}))
        self.answer(req["id"], ok=True, text="Reopened http://localhost:3000/")
        self.assertFalse(done()[0].get("isError"))

    def test_stop_ends_the_tool_for_the_turn(self):
        done = self.call("click", ref="e1")
        req = self.take()
        self.answer(req["id"], ok=False, stop=True, text="The user stopped the agent in the Browser panel.")
        self.assertTrue(done()[0]["isError"])
        r, text = self.call("snapshot")()
        self.assertTrue(r["isError"])
        self.assertIn("stopped", text)
        self.assertFalse(any((self.dir / "browser" / "requests").glob("*.json")), "nothing more is filed")

    def test_a_request_nobody_takes_is_taken_back(self):
        r, text = self.call("snapshot")()
        self.assertTrue(r["isError"])
        self.assertIn("did not pick up", text)
        self.assertFalse(any((self.dir / "browser" / "requests").iterdir()))

    def test_a_read_only_turn_gets_the_reading_tools_only(self):
        ro = browser_mcp.Browser(self.dir, read_only=True)
        names = {t["name"] for t in browser_mcp.handle(ro, {"id": 1, "method": "tools/list"})["result"]["tools"]}
        self.assertEqual(names, {"snapshot", "console", "requests", "list_tabs"})
        r = browser_mcp.call_tool(ro, "click", {"ref": "e1"})
        self.assertTrue(r["isError"])

    def test_the_chat_turn_gives_the_tools_only_while_the_panel_is_open(self):
        store = ChatStore(tempfile.mkdtemp())
        cid = store.new("claude-code")
        seen = []
        eng = CliAgentEngine(CLAUDE_CODE)
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv + [stdin or ""]) or ("ok", "sid"))
        chat_turn(store, cid, "hello", eng)
        self.assertIsNone(eng.browser)
        (store.root / cid / "browser.on").write_text("")
        chat_turn(store, cid, "look at the page", eng)
        argv = seen[-1]
        cfg = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"]
        self.assertEqual(set(cfg), {ASK, BROWSER})
        self.assertEqual(cfg[BROWSER]["args"][:3], ["-I", "-B", str(ROOT / "practorum" / "browser_mcp.py")])
        self.assertNotIn("--read-only", cfg[BROWSER]["args"])
        self.assertIn(f"--allowedTools=mcp__{BROWSER}", argv)
        chat_turn(store, cid, "click it", eng, autonomy="medium")   # below High its actions ask the user first
        allowed = [a for a in seen[-1] if a.startswith("--allowedTools=") and BROWSER in a]
        self.assertEqual(allowed, ["--allowedTools=" + ",".join(f"mcp__{BROWSER}__{t}" for t in browser_mcp.READ_TOOLS)])
        self.assertIn(f"--permission-prompt-tool=mcp__{ASK}__approve", seen[-1])
        self.assertNotIn("--read-only", eng._browser_server()["args"])
        codex = CliAgentEngine(CODEX)
        codex._stream = lambda argv, cwd, stdin, sink, **kw: ("ok", "sid")
        chat_turn(store, cid, "click it", codex, autonomy="medium")   # Codex cannot ask mid-turn: it reads only there
        self.assertIn("--read-only", codex._browser_server()["args"])
        chat_turn(store, cid, "plan it", eng, spec=True)   # a read-only turn reads only
        self.assertIn("--read-only", eng._browser_server()["args"])
        store.set_meta(cid, untrusted=True)
        chat_turn(store, cid, "again", eng)
        self.assertIsNone(eng.browser, "never in an untrusted folder")


if __name__ == "__main__":
    unittest.main()
