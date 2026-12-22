"""The Grok Build engine (practorum/engine/grok.py). The stream lines are from real runs of grok 2.0.25."""
import json
import os
import stat
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import sandbox
from practorum.contract import Feature
from practorum.engine import UsageLimit, cli_agent, get_engine, grok

FAKE = """#!{python}
import json, os, sys
home, args = os.environ["GROK_HOME"], sys.argv[1:]
store = os.path.join(home, "agent-host"); os.makedirs(store, exist_ok=True)
prompt = sys.stdin.read()
sid = args[args.index("-r") + 1] if "-r" in args else "11111111-2222-4333-8444-555555555555"
if "--fork-session" in args: sid = "99999999-2222-4333-8444-555555555555"
with open(os.path.join(store, "said"), "a") as f: f.write(json.dumps(prompt) + "\\n")
json.dump({{"args": args, "auth": os.environ["GROK_AUTH_PATH"], "config": open(home + "/config.toml").read(),
           "links": [p for p in os.listdir(home) if os.path.islink(os.path.join(home, p))], "home": home}}, open(os.environ["SEEN"], "w"))
say = lambda **o: print(json.dumps({{**o, "session_id": sid}}), flush=True)
say(type="system", subtype="init", model="auto")
if "LIMIT" in prompt:
    say(type="result", subtype="error_during_execution", is_error=True, errors=["Weekly usage limit reached. It resets in 7 days.: Upgrade"])
    sys.exit(1)
if "REFUSED" in prompt:
    say(type="result", subtype="error_during_execution", is_error=True, errors=["cancelled"]); sys.exit(0)
said = open(os.path.join(store, "said")).read().split("\\n")[:-1]
say(type="result", subtype="success", is_error=False, result=f"{{len(said)}} so far", total_cost_usd=0.0,
    usage={{"input_tokens": 10, "output_tokens": 2, "cache_read_input_tokens": 3}})
"""


class Stream(unittest.TestCase):
    def tool(self, name, inp):
        line = {"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "c1", "name": name, "input": inp}]}}
        return cli_agent._normalize("grok-json", line)[0][0]

    def result(self, content, **more):
        text = content if isinstance(content, (str, list)) else json.dumps(content)
        line = {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "c1", "content": text, **more}]}}
        ev = cli_agent._normalize("grok-json", line)[0][0]
        return ev["ok"], ev["output"]

    def test_tools_have_the_names_and_details_the_app_shows(self):
        ev = self.tool("search_replace", {"file_path": "/w/a", "old_string": "x", "new_string": "y"})
        self.assertEqual((ev["name"], ev["diff"]), ("Edit", {"path": "/w/a", "old": "x", "new": "y"}))
        self.assertEqual(self.tool("run_terminal_command", {"command": "ls"})["name"], "Bash")
        ev = self.tool("read_file", {"target_file": "/w/a"})
        self.assertEqual((ev["name"], ev["detail"]), ("Read", "/w/a"))
        self.assertEqual(self.tool("use_tool", {"tool_name": "tiny__word", "tool_input": {}})["name"], "mcp__tiny__word")

    def test_results_are_plain_text_and_a_failed_command_fails(self):
        self.assertEqual(self.result({"type": "Bash", "output": [104], "output_for_prompt": "hi\n", "exit_code": 0}), (True, "hi\n"))
        self.assertEqual(self.result({"type": "Bash", "output": [], "output_for_prompt": "", "exit_code": 3})[0], False)
        self.assertEqual(self.result({"type": "ReadFile", "FileContent": {"content": "1→a\n", "raw_output": "a\n"}}), (True, "a\n"))
        self.assertEqual(self.result({"type": "MCP", "output": {"OkayOutput": "PINE"}}), (True, "PINE"))
        self.assertEqual(self.result({"type": "MCP", "output": {"ErrorOutput": "no"}}), (False, "no"))
        self.assertEqual(self.result([{"type": "content", "content": {"type": "text", "text": "Aborted"}}], is_error=True), (False, "Aborted"))
        self.assertEqual(self.result("not json"), (True, "not json"))

    def test_a_call_that_a_refused_tool_stopped_is_an_error(self):
        end = lambda **o: json.dumps({"type": "result", **o})
        self.assertEqual(grok.final("{}\n" + end(is_error=False, result="ok")), "ok")
        with self.assertRaisesRegex(RuntimeError, "does not allow"):
            grok.final(end(is_error=True, errors=["cancelled"]))

    def test_the_real_limit_message(self):
        limit = cli_agent.limit_error("Weekly usage limit reached. It resets in 7 days.: Upgrade your plan for more weekly usage.", now=1000)
        self.assertEqual(limit.reset_at, 1000 + 7 * 86400)
        self.assertTrue(cli_agent.auth_error("Error: Not signed in. To authenticate without a browser, run:"))


class Config(unittest.TestCase):
    def test_only_the_given_servers_and_every_value_quoted(self):
        try:
            import tomllib
        except ImportError:
            self.skipTest("no tomllib")
        servers = {'a "b"': {"command": "x", "args": ["1\n[mcp_servers.evil]", "ž😀\x7f"], "env": {"K-1": 'v"'}, "type": "stdio"},
                   "r": {"type": "http", "url": "https://e.x/", "headers": {"Authorization": "Bearer t"}}, "none": {}}
        got = tomllib.loads(grok.config(servers))
        self.assertEqual(got["mcp_servers"], {'a "b"': {"command": "x", "args": ["1\n[mcp_servers.evil]", "ž😀\x7f"], "env": {"K-1": 'v"'}},
                                              "r": {"url": "https://e.x/", "headers": {"Authorization": "Bearer t"}}})


class Calls(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(os.path.realpath(tmp.name))
        for d in ("bin", "work", "user/runtime"):
            (self.tmp / d).mkdir(parents=True)
        exe = self.tmp / "bin" / "grok"
        exe.write_text(FAKE.format(python=sys.executable))
        exe.chmod(exe.stat().st_mode | stat.S_IXUSR)
        env = {"PATH": f"{self.tmp / 'bin'}{os.pathsep}{os.environ['PATH']}", "GROK_HOME": str(self.tmp / "user"),
               "PRACTORUM_STATE": str(self.tmp / "state"), "SEEN": str(self.tmp / "seen.json")}
        self.wrapped = []

        def wrap(argv, writable, hosts=(), **kw):
            self.wrapped.append({"writable": [str(w) for w in writable], **kw})
            return list(argv)
        for p in (mock.patch.dict(os.environ, env), mock.patch.object(sandbox, "wrap", wrap), mock.patch.object(sandbox, "kind", lambda: "sandbox-exec")):
            p.start()
            self.addCleanup(p.stop)
        os.environ.pop("GROK_AUTH_PATH", None)
        self.engine, self.work, self.events = get_engine("grok"), str(self.tmp / "work"), []

    def seen(self):
        return json.loads((self.tmp / "seen.json").read_text())

    def left(self):
        return sorted(os.listdir(self.tmp / "state" / "grok"))

    def test_a_build_gets_its_own_home_and_leaves_nothing(self):
        self.engine.permissions = {"block": ["rm *"], "allow": ["ls *"]}
        self.assertEqual(self.engine.execute(Feature(id="a", description="x"), self.work, self.events.append), "1 so far")
        seen = self.seen()
        self.assertEqual((seen["auth"], seen["links"]), (str(self.tmp / "user" / "auth.json"), ["runtime"]))
        self.assertEqual(self.wrapped, [{"writable": [self.work, seen["home"]], "grok": seen["auth"]}])
        self.assertIn("bypassPermissions", seen["args"])
        self.assertTrue([a for a in seen["args"] if a.startswith("--deny=") and "rm *" in a])
        self.assertFalse([a for a in seen["args"] if "ls *" in a])
        self.assertEqual(self.left(), [])
        usage = [e for e in self.events if e["event"] == "usage"][0]
        self.assertEqual((usage["no_price"], "cost_usd" in usage), ("auto", False))

    def test_a_read_call_has_only_read_tools_and_writes_nowhere(self):
        self.engine._run("look", self.work, write=False)
        args = self.seen()["args"]
        self.assertEqual(args[args.index("--tools") + 1], "read_file,grep,list_dir")
        self.assertEqual(self.wrapped[0]["writable"], [self.seen()["home"]])

    def test_a_chat_keeps_its_home_and_a_fork_leaves_the_first_one(self):
        reply, sid = self.engine.chat("one", self.work, autonomy="medium")
        self.assertEqual((reply, self.left()), ("1 so far", [sid.replace("-", "")[:12]]))
        self.assertEqual(self.engine.chat("two", self.work, resume_id=sid), ("2 so far", sid))
        reply, other = self.engine.chat("three", self.work, resume_id=sid, fork=True, autonomy="off")
        self.assertEqual((reply, other != sid, len(self.left())), ("3 so far", True, 2))
        self.assertEqual(self.engine.chat("four", self.work, resume_id=sid)[0], "3 so far")   # the fork's message is not in it
        grok.drop_chat(other)
        with self.assertRaisesRegex(RuntimeError, "no longer has this conversation"):
            self.engine.chat("five", self.work, resume_id=other)
        self.assertEqual(self.left(), [sid.replace("-", "")[:12]])

    def test_a_failed_first_message_leaves_no_home(self):
        with self.assertRaises(UsageLimit):
            self.engine.chat("LIMIT", self.work)
        with self.assertRaisesRegex(RuntimeError, "does not allow"):
            self.engine.chat("REFUSED", self.work)
        self.assertEqual(self.left(), [])

    def test_an_old_home_goes_and_a_chat_in_use_stays(self):
        root = self.tmp / "state" / "grok"
        for name, days in (("aaaaaaaaaaaa", 100), ("bbbbbbbbbbbb", 30), ("t-dead", 2)):
            (root / name).mkdir(parents=True)
            os.utime(root / name, (time.time() - days * 86400,) * 2)
        self.engine._run("look", self.work, write=False)
        self.assertEqual(self.left(), ["bbbbbbbbbbbb"])

    def test_connectors_only_where_no_question_is_needed(self):
        cfg = self.tmp / "mcp.json"
        cfg.write_text(json.dumps({"mcpServers": {"tiny": {"command": "x"}}}))
        engine = get_engine("grok", mcp_config=str(cfg))
        engine.chat("one", self.work, self.events.append, autonomy="low")
        self.assertNotIn("tiny", self.seen()["config"])
        self.assertTrue([e for e in self.events if e.get("kind") == "connector"])
        engine.chat("one", self.work, autonomy="high")
        self.assertIn('[mcp_servers."tiny"]', self.seen()["config"])

    def test_a_chat_keeps_no_connector_keys_on_disk(self):
        cfg = self.tmp / "mcp.json"
        cfg.write_text(json.dumps({"mcpServers": {"tiny": {"command": "x", "env": {"TOKEN": "sk-secret"}}}}))
        engine, sid = get_engine("grok", mcp_config=str(cfg)), None
        for _ in range(2):   # the first turn, and one that goes on in the same home
            sid = engine.chat("one", self.work, resume_id=sid)[1]
            self.assertIn("sk-secret", self.seen()["config"])
            self.assertFalse((grok.chat_home(sid) / "config.toml").exists())

    def test_no_level_reads_secret_files_and_medium_refuses_what_others_ask_about(self):
        calls = {lv: lambda lv=lv: self.engine.chat("one", self.work, autonomy=lv) for lv in ("off", "low", "medium", "high")}
        for name, call in {**calls, "plan": lambda: self.engine._run("look", self.work, write=False)}.items():
            call()
            args = self.seen()["args"]
            self.assertIn("--deny=Read(**/.env)", args, name)
            asked = [a for a in args if a.startswith("--deny=Bash(") and ("git push --force" in a or "rm -rf" in a)]
            self.assertEqual(bool(asked), name == "medium", name)
        with mock.patch.object(grok.perms, "switches", lambda: {"default_ask": False, "deny_secret_reads": False}):
            self.engine.chat("one", self.work, autonomy="medium")
        self.assertFalse([a for a in self.seen()["args"] if a.startswith("--deny=")])

    def test_a_config_file_that_a_command_left_does_not_count(self):
        _, sid = self.engine.chat("one", self.work)
        f = grok.chat_home(sid) / "config.toml"
        f.symlink_to(self.tmp / "work" / "mine.toml")
        self.engine.chat("two", self.work, resume_id=sid)
        self.assertFalse((self.tmp / "work" / "mine.toml").exists())

    def test_what_it_refuses(self):
        with self.assertRaisesRegex(ValueError, "someone else's checkout"):
            self.engine.chat("x", self.work, untrusted=True)
        with self.assertRaisesRegex(ValueError, "someone else's checkout"):
            self.engine._run("x", self.work, write=False, untrusted=True)
        with mock.patch.object(sandbox, "kind", lambda: ""), self.assertRaisesRegex(RuntimeError, "only in Practorum's sandbox"):
            self.engine.chat("x", self.work)
        self.engine.track = {"dir": "x"}
        with self.assertRaisesRegex(ValueError, "cannot lead a track"):
            self.engine.chat("x", self.work)
        self.assertEqual(self.left(), [])


@unittest.skipUnless(sys.platform == "darwin" and sandbox.kind(), "needs the sandbox of macOS")
class Confined(unittest.TestCase):
    def test_who_may_read_and_save_the_sign_in(self):
        import subprocess
        home = Path(tempfile.mkdtemp(prefix=".practorum-grok-test-", dir=Path.home()))   # not in /tmp, which every command may write
        self.addCleanup(__import__("shutil").rmtree, home, ignore_errors=True)
        for d in ("work", "user", "claude/plugins"):
            (home / d).mkdir(parents=True)
        auth = home / "user" / "auth.json"
        auth.write_text("SIGNIN")
        (home / "claude/plugins/p").write_text("PLUGIN")
        script = f"cat {auth}; cat {home}/claude/plugins/p; echo new > {auth}.tmp && mv {auth}.tmp {auth}; echo x > {home}/user/config.toml"
        with mock.patch.dict(os.environ, {"GROK_HOME": str(home / "user"), "CLAUDE_CONFIG_DIR": str(home / "claude")}):
            run = lambda **k: subprocess.run(sandbox.wrap(["/bin/sh", "-c", script], [home / "work"], **k), capture_output=True, text=True).stdout
            self.assertEqual(run(), "PLUGIN")   # another command: no sign-in, and no write to it
            self.assertEqual(auth.read_text(), "SIGNIN")
            self.assertEqual(run(grok=str(auth)), "SIGNIN")
            self.assertEqual(auth.read_text(), "new\n")
        self.assertFalse((home / "user" / "config.toml").exists())

    def test_a_command_reads_no_home_of_another_chat(self):
        import subprocess
        state = Path(tempfile.mkdtemp(prefix=".practorum-grok-test-", dir=Path.home()))
        self.addCleanup(__import__("shutil").rmtree, state, ignore_errors=True)
        for d in ("grok/mine", "grok/other", "work"):
            (state / d).mkdir(parents=True)
            (state / d / "f").write_text(d)
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            run = lambda *own: subprocess.run(sandbox.wrap(["/bin/sh", "-c", f"cat {state}/grok/mine/f {state}/grok/other/f"], [state / "work", *own]),
                                              capture_output=True, text=True).stdout
            self.assertEqual(run(), "")
            self.assertEqual(run(state / "grok/mine"), "grok/mine")


if __name__ == "__main__":
    unittest.main()
