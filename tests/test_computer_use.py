"""Computer use (practorum/mac_mcp.py): the opt-in gate, the deny and allow lists, approvals and the takeover stop.

Every check here uses a fake driver: nothing moves the real mouse, types into a real app or captures the screen.
"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import ask_mcp, mac_mcp
from practorum.chat import ChatStore, chat_turn, computer_allowed
from practorum.engine.cli_agent import ASK, MAC, CliAgentEngine, CLAUDE_CODE, CODEX

ROOT = Path(__file__).resolve().parents[1]


# the apps installed on the fake Mac: name -> bundle identifier
IDS = {"Safari": "com.apple.Safari", "Notes": "com.apple.Notes", "Mail": "com.apple.mail", "Finder": "com.apple.finder",
       "Terminal": "com.apple.Terminal", "iTerm": "com.googlecode.iterm2", "System Settings": "com.apple.systempreferences",
       "Keychain Access": "com.apple.keychainaccess", "1Password 7": "com.agilebits.onepassword7",
       "1Password": "com.1password.1password", "Bitwarden": "com.bitwarden.desktop", "practorum": "dev.practorum.desktop"}


class FakeDriver:
    """The driver's interface, recording what it was asked to do instead of doing it. Windows carry their owner's
    name and bundle identifier, front to back; the front app has a window over the whole screen at the back."""
    def __init__(self, front="Safari"):
        self.front, self.mouse, self.size = front, [10.0, 10.0], [1440.0, 900.0]
        self.wins: list = []   # windows above the front app's, front to back
        self.done: list = []

    def win(self, name, bounds, layer=0, bid=None, wid=None):
        return {"name": name, "id": IDS.get(name, "") if bid is None else bid, "wid": wid or 100 + len(self.wins),
                "layer": layer, "bounds": list(bounds)}

    def info(self):
        return {"front": self.front, "front_id": IDS.get(self.front, ""), "mouse": list(self.mouse), "size": list(self.size)}

    def windows(self):
        return self.wins + [self.win(self.front, [0, 0, *self.size], wid=1)]

    def bundle_id(self, name):
        return IDS.get(name, "")

    hashes: dict = {}   # window id -> what a tiny screenshot of it hashes to now
    then = None         # called after each action: a test's stand-in for what the action did to the screen

    def window_hash(self, wid):
        return self.hashes.get(wid, "same")

    def screenshot(self, wid, width):
        self.done.append(("screenshot", wid, width))
        return b"\xff\xd8fake-jpeg"

    def click(self, x, y, button, count):
        self.done.append(("click", x, y, button, count))
        self.mouse = [x, y]

    def type_text(self, text):
        self.done.append(("type", text))
        if self.then:
            self.then()

    def key(self, parts):
        self.done.append(("key", parts))
        if self.then:
            self.then()

    def scroll(self, x, y, dx, dy):
        self.done.append(("scroll", x, y, dx, dy))
        self.mouse = [x, y]

    def open_app(self, bundle_id):
        self.done.append(("open", bundle_id))
        self.front = next(n for n, i in IDS.items() if i == bundle_id)

    perms = {"screen": True, "accessibility": False}

    def permissions(self):
        return dict(self.perms)


class ComputerCase(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.log = self.dir / "messages.jsonl"
        self.meta({"on": True, "apps": ["Safari", "Notes", "Terminal"]})
        self.asker = ask_mcp.Asker(self.dir, self.log)
        self.answers, self.asked = [], []
        self.asker.ask = lambda text, **kw: (self.asked.append((text, kw)), self.answers.pop(0) if self.answers else None)[1]
        self.driver = FakeDriver()
        self.pc = mac_mcp.Computer(self.asker, self.driver, self.dir, settle=0)

    def meta(self, computer, **extra):
        (self.dir / "meta.json").write_text(json.dumps({"id": "c1", "computer": computer, **extra}))

    def notices(self):
        return [json.loads(x)["text"] for x in self.log.read_text().splitlines() if x.strip()] if self.log.exists() else []

    def act(self, tool, answer=None, **args):
        if answer:
            self.answers.append(answer)
        r = self.pc.act(tool, args)
        return r, r["content"][-1]["text"] if r.get("content") else ""

    def acted(self):   # what reached the "Mac": the fake's actions other than bringing an app back
        return [d for d in self.driver.done if d[0] != "open"]


class ComputerTest(ComputerCase):
    def test_the_opt_in_gate_and_the_deny_list(self):
        # off (or never set), or in an untrusted folder: nothing is asked and nothing reaches the Mac
        for computer, extra in (({"on": False, "apps": ["Safari"]}, {}), ({}, {}), ({"on": True, "apps": ["Safari"]}, {"untrusted": True})):
            self.meta(computer, **extra)
            r, text = self.act("click", "Allow", x=5, y=5)
            self.assertTrue(r.get("isError"), text)
            self.assertIn("not trusted" if extra else "off for this chat", text)
        self.assertEqual((self.driver.done, self.asked), ([], []))
        # on, with Terminal even on the app list: the deny list wins, for typing, opening and clicking alike
        self.meta({"on": True, "apps": ["Safari", "Terminal", "1Password 7", "System Settings"]})
        self.driver.front = "Terminal"
        for tool, args in (("type", {"text": "rm -rf ~"}), ("key", {"combo": "enter"})):
            self.assertIn("deny list", self.act(tool, "Allow", **args)[1])
        self.driver.front = "Safari"
        self.assertIn("deny list", self.act("open_app", "Allow", name="1Password 7")[1])
        self.assertIn("deny list", self.act("open_app", "Allow", name="practorum.app")[1])
        self.driver.wins = [self.driver.win("System Settings", [250, 150, 100, 100])]
        self.assertIn("deny list", self.act("click", "Allow", x=300, y=200)[1])
        # by bundle identifier, not by the name an app shows: a password manager named "Notes" is still denied,
        # and an app that calls itself Safari is not Safari
        self.driver.wins = [self.driver.win("Notes", [250, 150, 100, 100], bid="com.1password.1password")]
        self.assertIn("deny list", self.act("click", "Allow", x=300, y=200)[1])
        self.driver.wins = [self.driver.win("Safari", [250, 150, 100, 100], bid="com.example.fake")]
        self.assertIn("not on this chat's app list", self.act("click", "Allow", x=300, y=200)[1])
        self.driver.wins = [self.driver.win("helper", [250, 150, 100, 100], bid="")]
        self.assertIn("could not be identified", self.act("click", "Allow", x=300, y=200)[1])
        self.driver.wins = []
        self.assertEqual((self.acted(), self.asked), ([], []))
        self.assertTrue(all(n.startswith("Refused: ") for n in self.notices()))

    def test_the_chat_turn_gives_the_server_only_where_the_user_turned_it_on(self):
        on = {"computer": {"on": True, "apps": ["Notes"]}}
        self.assertTrue(computer_allowed(on))
        for meta, spec, auto in ((on, True, "high"), (on, False, "off"), ({**on, "untrusted": True}, False, "high"),
                                 ({"computer": {"on": False}}, False, "high"), ({}, False, "high")):
            self.assertFalse(computer_allowed(meta, spec, auto), (meta, spec, auto))
        store = ChatStore(tempfile.mkdtemp())
        cid = store.new("claude-code")
        seen = []
        eng = CliAgentEngine(CLAUDE_CODE)
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv + [stdin or ""]) or ("ok", "sid"))
        chat_turn(store, cid, "hello", eng)
        self.assertIsNone(eng.computer)
        self.assertFalse(any(MAC in a for a in seen[-1]))
        store.set_meta(cid, computer={"on": True, "apps": ["Notes"]})
        chat_turn(store, cid, "write a note", eng)
        self.assertEqual(eng.computer["dir"], str(store.root / cid))
        argv = seen[-1]
        cfg = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"]
        self.assertEqual(set(cfg), {ASK, MAC})
        self.assertEqual(cfg[MAC]["args"][:2], ["-I", str(ROOT / "practorum" / "mac_mcp.py")])
        self.assertIn(f"--allowedTools=mcp__{MAC}", argv)   # its own server asks before each action
        self.assertIn("Notes", argv[-1])
        chat_turn(store, cid, "plan it", eng, spec=True)   # a read-only turn never gets it
        self.assertIsNone(eng.computer)

    def test_codex_gets_it_pre_approved_because_it_asks_the_user_itself(self):
        eng = CliAgentEngine(CODEX)
        eng.computer = {"dir": "/c", "log": "/c/messages.jsonl"}
        seen = []
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", "sid"))
        eng.chat("hi", autonomy="medium")
        self.assertIn(f'mcp_servers.{MAC}.default_tools_approval_mode="approve"', seen[0])

    def test_each_action_asks_unless_allowed_for_the_session(self):
        r, text = self.act("click", "Allow", x=100, y=50)
        self.assertFalse(r.get("isError"), text)
        q, kw = self.asked[-1]
        self.assertEqual(q, "Let the agent click at (100, 50) in Safari?")
        self.assertEqual((kw["kind"], kw["options"]), ("computer", ["Allow", "Allow for this session", "Deny"]))
        self.assertEqual(self.acted(), [("click", 100.0, 50.0, "left", 1)])
        self.assertIn(("open", "com.apple.Safari"), self.driver.done)   # brought back by bundle id after the answer
        for answer in ("Deny", None):   # denied, or no answer in time
            r, text = self.act("type", answer, text="hello")
            self.assertTrue(r.get("isError"))
            self.assertIn("did not allow", text)
        self.assertEqual([d for d in self.acted() if d[0] == "type"], [])
        self.act("type", "Allow for this session", text="hello")
        self.assertTrue((self.dir / "computer-ok").exists())
        n = len(self.asked)
        self.act("key", combo="cmd+s")
        self.assertEqual(len(self.asked), n, "allowed for the session: no question")
        self.assertEqual(self.acted()[-2:], [("type", "hello"), ("key", ["cmd", "s"])])
        self.assertIn("Press cmd+s in Safari", self.notices())

    def test_a_click_where_no_listed_window_is_goes_to_the_desktop_not_the_front_app(self):
        (self.dir / "computer-ok").touch()
        small = self.driver.win("Safari", [100, 100, 400, 300], wid=7)
        self.driver.windows = lambda: [small]   # as the real list: the desktop is left out of it
        r, text = self.act("click", x=1300, y=700, count=2)
        self.assertTrue(r.get("isError"))
        self.assertIn("Finder (the desktop) is not on this chat's app list", text)
        self.assertEqual(self.acted(), [])
        self.meta({"on": True, "apps": ["Safari", "com.apple.finder"]})   # the user allowed Finder: the desktop is its
        self.act("click", x=1300, y=700)
        self.assertEqual(self.acted(), [("click", 1300, 700, "left", 1)])

    def test_allow_list_blocked_keys_and_bad_arguments(self):
        (self.dir / "computer-ok").touch()
        self.driver.front = "Mail"
        self.assertIn("not on this chat's app list", self.act("type", text="hi")[1])
        self.assertIn("not on this chat's app list", self.act("open_app", name="Mail")[1])
        self.driver.front = "Safari"
        refused = ("cmd+space", "Command+Tab", "cmd+option+esc", "ctrl+up", "ctrl+cmd+q", "cmd+q", "cmd+h", "cmd+m",
                   "cmd+shift+q", "cmd+shift+3", "cmd+alt+d", "ctrl+a", "alt+e", "cmd+,", "f3", "shift+f11", "ctrl+left",
                   "cmd+shift+a", "alt+tab", "cmd+delete")
        for combo in refused:
            self.assertIn("not a key the agent may press", self.act("key", combo=combo)[1], combo)
        self.assertIn("not a key combination", self.act("key", combo="cmd+shift")[1])
        allowed = ("a", "A", "shift+a", "enter", "return", "tab", "shift+tab", "escape", "delete", "space", "cmd+c",
                   "cmd+v", "cmd+x", "cmd+z", "cmd+shift+z", "cmd+a", "cmd+s", "cmd+f", "cmd+w", "cmd+t", "cmd+n",
                   "cmd+l", "cmd+r", "cmd+left", "alt+right", "shift+down", "cmd+shift+up", "alt+shift+left", "pagedown")
        for combo in allowed:
            self.assertTrue(mac_mcp.key_allowed(mac_mcp.parse_combo(combo)), combo)
        for combo in refused:
            self.assertFalse(mac_mcp.key_allowed(mac_mcp.parse_combo(combo)), combo)
        self.assertIn("off the screen", self.act("click", x=5000, y=5)[1])
        self.assertIn("1 to 2000", self.act("type", text="x" * 2001)[1])
        self.assertEqual(self.acted(), [])
        self.assertEqual(mac_mcp.parse_combo("Shift+CMD+t"), ["shift", "cmd", "t"])
        self.assertEqual(mac_mcp.parse_combo("return"), ["enter"])

    def test_the_user_moving_the_mouse_stops_it_for_the_turn(self):
        (self.dir / "computer-ok").touch()
        self.act("click", x=100, y=100)
        self.driver.mouse = [400.0, 300.0]   # the user took the mouse
        r, text = self.act("click", x=120, y=100)
        self.assertTrue(r.get("isError"))
        self.assertIn("moved the mouse", text)
        self.driver.mouse = [120.0, 100.0]
        self.assertIn("moved the mouse", self.act("type", text="go on")[1], "it stays stopped")
        self.assertEqual(self.acted(), [("click", 100.0, 100.0, "left", 1)])

    def test_turning_it_off_while_a_question_waits_refuses_the_action(self):
        def ask(text, **kw):
            self.meta({"on": False, "apps": ["Safari"]})
            return "Allow"
        self.asker.ask = ask
        self.assertIn("off for this chat", self.act("click", x=1, y=1)[1])
        self.assertEqual(self.acted(), [])

    def test_a_screenshot_is_one_window_of_an_app_on_the_list(self):
        d = self.driver
        d.front = "practorum"   # the user just wrote in Practorum; Keychain Access, Finder and a notification are on screen too
        d.wins = [d.win("Keychain Access", [0, 0, 400, 300]), d.win("Notification Center", [1100, 30, 340, 80], layer=23,
                                                                     bid="com.apple.notificationcenterui"),
                  d.win("Finder", [100, 100, 500, 400]), d.win("Safari", [200, 50, 1000, 700], wid=42),
                  d.win("Notes", [0, 0, 800, 600])]
        def ask(text, **kw):   # answering in Practorum brings Practorum to the front
            self.asked.append(text)
            d.front = "practorum"
            return "Allow"
        self.asker.ask = ask
        r, text = self.act("screenshot")
        self.assertEqual(self.asked, ["Let the agent take a screenshot of the window of Safari?"])
        self.assertEqual(r["content"][0], {"type": "image", "data": "/9hmYWtlLWpwZWc=", "mimeType": "image/jpeg"})
        # only the frontmost window of a listed app: never the denied, unlisted or notification windows above it
        self.assertEqual(d.done, [("open", "com.apple.Safari"), ("screenshot", 42, 1000)])
        self.assertIn("The window of Safari only, 1000 x 700 points", text)
        self.assertIn("top-left corner is at (200, 50)", text)
        # no listed app has a window on the screen: refused, nothing captured
        d.wins, d.front, d.done = [d.win("1Password", [0, 0, 400, 300]), d.win("Finder", [0, 0, 900, 900])], "Mail", []
        self.assertIn("No window of an app on this chat's app list", self.act("screenshot")[1])
        self.assertEqual(d.done, [])
        # an app list entry may be a bundle id too, and a denied app stays denied even on the list
        self.meta({"on": True, "apps": ["com.apple.mail", "Terminal"]})
        d.wins = [d.win("Terminal", [0, 0, 900, 900])]
        (self.dir / "computer-ok").touch()
        r, text = self.act("screenshot")
        self.assertIn("The window of Mail only", text)
        self.assertEqual(d.done, [("screenshot", 1, 1440.0)])

    def test_the_server_answers_over_stdio_and_refuses_while_off(self):
        self.meta({"on": False, "apps": []})   # refused before the real driver is ever touched
        p = subprocess.Popen([sys.executable, "-I", str(ROOT / "practorum" / "mac_mcp.py"), "--dir", str(self.dir), "--log", str(self.log)],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        msgs = [{"jsonrpc": "2.0", "id": 1, "method": "tools/list"},
                {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "click", "arguments": {"x": 1, "y": 1}}}]
        replies = {}
        for m in msgs:   # one at a time: a tool call is answered from a thread of its own
            p.stdin.write(json.dumps(m) + "\n")
            p.stdin.flush()
            r = json.loads(p.stdout.readline())
            replies[r["id"]] = r
        p.stdin.close()
        p.wait(timeout=20)
        p.stdout.close()
        self.assertEqual({t["name"] for t in replies[1]["result"]["tools"]}, {"screenshot", "click", "type", "key", "scroll", "open_app", "app_state", "setup", "release"})
        self.assertTrue(replies[2]["result"]["isError"])
        self.assertFalse((self.dir / "computer.pid").exists(), "its pid file goes with it")


if __name__ == "__main__":
    unittest.main()


class DriverArgvTest(unittest.TestCase):
    def test_values_never_become_osascript_or_open_options(self):
        from unittest import mock
        seen = []
        d = mac_mcp.MacDriver()
        with mock.patch.object(mac_mcp.MacDriver, "_run", lambda self, argv, timeout=15: seen.append(argv) or ""):
            d.bundle_id("-e")
            with self.assertRaises(ValueError):
                d.open_app("-a")
        self.assertEqual(seen[0][-2:], ["--", "-e"])   # after `--`: a script argument, not an option
        self.assertEqual(len(seen), 1)                 # the bad identifier never reached `open`


class PermissionsTest(unittest.TestCase):
    def test_only_a_chat_turn_with_computer_use_keeps_the_apps_permissions(self):
        for computer, want in (({"dir": "d", "log": "l"}, True), (None, False)):
            eng = CliAgentEngine(CLAUDE_CODE)
            eng.computer = computer
            with mock.patch("practorum.engine.cli_agent._start", side_effect=RuntimeError("stop")) as start:
                with self.assertRaises(RuntimeError):
                    eng._stream(["x"], ".", None, lambda *a, **k: None)
            self.assertIs(start.call_args.kwargs.get("keep_permissions"), want)


class MoreToolsTest(ComputerCase):
    def test_app_state_tells_about_the_chats_apps_only_without_asking(self):
        self.meta({"on": True, "apps": ["Safari", "Notes", "Terminal", "Nowhere"]})
        self.driver.front = "Mail"   # not on the list: its name stays out
        self.driver.wins = [self.driver.win("Safari", [10, 20, 300, 200]), self.driver.win("Safari", [40, 50, 100, 100]),
                            self.driver.win("1Password", [0, 0, 50, 50])]
        r, text = self.act("app_state")
        self.assertFalse(r.get("isError"), text)
        state = json.loads(text.split("\n", 1)[1])
        self.assertEqual(state["front"], "another app")
        by = {a["app"]: a for a in state["apps"]}
        self.assertEqual((by["Safari"]["windows"], by["Safari"]["front_window"]), (2, [10, 20, 300, 200]))
        self.assertEqual((by["Notes"]["windows"], by["Notes"]["installed"]), (0, True))
        self.assertTrue(by["Terminal"]["denied"])
        self.assertFalse(by["Nowhere"]["installed"])
        self.assertNotIn("1Password", text)
        self.assertNotIn("Mail", text)
        self.assertEqual((self.asked, self.acted()), ([], []), "a read: nothing asked, nothing done")

    def test_setup_says_what_is_missing(self):
        self.meta({"on": True, "apps": ["Safari", "Keychain Access", "Nowhere"]})
        r, text = self.act("setup")
        self.assertFalse(r.get("isError"), text)
        self.assertIn("Accessibility is not granted", text)
        self.assertNotIn("Screen Recording is not granted", text)
        self.assertIn("Keychain Access is on the deny list", text)
        self.assertIn("Nowhere is not installed", text)
        self.assertIn("Each action asks the user", text)
        (self.dir / "computer-ok").touch()
        self.assertIn("allowed for this session", self.act("setup")[1])
        self.assertEqual(self.asked, [])

    def test_release_hands_the_mac_back_for_the_rest_of_the_turn(self):
        r, text = self.act("release")
        self.assertFalse(r.get("isError"), text)
        self.assertIn("handed the Mac back", self.notices()[-1])
        r, text = self.act("click", "Allow", x=5, y=5)
        self.assertTrue(r.get("isError"))
        self.assertIn("handed the Mac back", text)
        self.assertEqual(self.acted(), [])

    def test_the_new_tools_are_off_like_the_others(self):
        self.meta({"on": False, "apps": ["Safari"]})
        for tool in ("app_state", "setup", "release"):
            r, text = self.act(tool)
            self.assertTrue(r.get("isError"), tool)
            self.assertIn("off for this chat", text)


class ActionResultTest(ComputerCase):
    """Each action says what it did to the screen: compared before and after, by the target's front app, its window and
    a hash of a tiny screenshot of that window (only of an app on the chat's list)."""
    def result(self, tool, **args):
        r, text = self.act(tool, "Allow", **args)
        self.assertFalse(r.get("isError"), text)
        return json.loads(text.split("Result: ", 1)[1])

    def test_an_unchanged_window_is_no_visible_change(self):
        self.assertEqual(self.result("type", text="hi")["outcome"], "no_visible_change")

    def test_without_screen_recording_the_outcome_is_unknown(self):
        def no_capture(wid):
            raise PermissionError("no Screen Recording")
        self.driver.window_hash = no_capture
        r, text = self.act("type", "Allow", text="hi")
        self.assertEqual(json.loads(text.split("Result: ", 1)[1])["outcome"], "unknown", text)
        self.assertIn("not known", text)

    def test_a_window_that_looks_different_changed(self):
        self.driver.then = lambda: self.driver.hashes.update({1: "new"})
        r = self.result("type", text="hi")
        self.assertEqual((r["outcome"], r["front"], r["window"]), ("changed", "Safari", 1))

    def test_another_app_in_front_is_focus_left_target(self):
        def mail():   # a new Mail window over Safari's, which stays open behind it
            self.driver.front, self.driver.wins = "Mail", [self.driver.win("Safari", [0, 0, 800, 600], wid=1)]
        self.driver.then = mail
        r = self.result("key", combo="cmd+n")
        self.assertEqual((r["outcome"], r["front"]), ("focus_left_target", "Mail"))

    def test_a_target_with_no_window_left_is_app_closed(self):
        def gone():
            self.driver.front, self.driver.wins = "Finder", []
        self.driver.then = gone
        self.assertEqual(self.result("key", combo="cmd+w")["outcome"], "app_closed")

    def test_a_target_that_changes_while_the_before_snapshot_is_taken_is_refused(self):
        def swap(wid):   # Terminal comes forward while the window is captured
            self.driver.front = "Terminal"
            return "same"
        self.driver.window_hash = swap
        r, text = self.act("type", "Allow", text="rm -rf ~")
        self.assertTrue(r.get("isError"), text)
        self.assertNotIn(("type", "rm -rf ~"), self.driver.done)

    def test_a_screenshot_has_no_result_line(self):
        r, text = self.act("screenshot", "Allow")
        self.assertNotIn("Result:", text)


class RiskTest(ComputerCase):
    def test_risk_flags_and_notice_cap(self):
        self.act("type", "Allow", text="hello")   # Safari is a browser: typing there may send data
        self.assertIn("may send data", self.asked[-1][0])
        self.act("key", "Allow", combo="cmd+s")
        self.assertIn("saves", self.asked[-1][0])
        self.act("key", "Allow", combo="cmd+w")
        self.assertIn("closes", self.asked[-1][0])
        self.act("open_app", "Allow", name="Notes")
        self.assertIn("first time this turn", self.asked[-1][0])
        self.act("click", "Allow", x=5, y=5)   # Notes now: not a browser, a click
        self.assertNotIn("(", self.asked[-1][0].split("?")[-1])
        self.act("open_app", "Allow", name="Notes")
        self.assertNotIn("first time this turn", self.asked[-1][0])
        self.act("key", "Allow", combo="enter")
        self.pc.flush()
        notes = self.notices()
        self.assertEqual(len(notes), 6, notes)
        self.assertEqual(notes[-1], "…and 2 more actions")
        self.meta({"on": False})   # a refusal always shows, past the cap
        self.act("click", x=5, y=5)
        self.assertTrue(self.notices()[-1].startswith("Refused"), self.notices())

    def test_mail_is_flagged_too(self):
        self.meta({"on": True, "apps": ["Mail"]})
        self.driver.front = "Mail"
        self.act("type", "Allow", text="hi")
        self.assertIn("may send data", self.asked[-1][0])


@unittest.skipUnless(__import__("os").environ.get("PRACTORUM_LIVE_MAC") == "1", "drives the real Mac: PRACTORUM_LIVE_MAC=1")
class LiveMacTest(ComputerCase):
    """End to end on this Mac's TextEdit (needs Screen Recording and Accessibility for the terminal running it)."""
    def test_typing_into_textedit_changes_its_window(self):
        self.meta({"on": True, "apps": ["TextEdit"]})
        self.pc = mac_mcp.Computer(self.asker, mac_mcp.MacDriver(), self.dir, settle=0.6)
        self.assertFalse(self.act("open_app", "Allow", name="TextEdit")[0].get("isError"))
        self.act("key", "Allow", combo="cmd+n")
        r, text = self.act("type", "Allow", text="hello from practorum")
        self.assertIn('"outcome": "changed"', text)
        self.act("key", "Allow", combo="cmd+a")
        r, _ = self.act("screenshot", "Allow")
        self.assertEqual(r["content"][0]["type"], "image")
