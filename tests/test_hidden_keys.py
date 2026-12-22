"""A whole run on a model source with a remote connector: its agent and its checks use both keys and find neither of them
(practorum/gateway.py). Made-up keys, a pretend service on this computer and a stand-in for the agent CLI."""
import json
import os
import shlex
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import connectors, sandbox
from practorum.engine.cli_agent import CLAUDE_CODE, CODEX, CliAgentEngine
from tests.test_gateway import Service, ask
from tests.test_hardening import _init_repo

ROOT = Path(__file__).resolve().parents[1]
FIND = ROOT / "tests" / "fixtures" / "find_key.py"
MODEL_KEY = "gw-" + "Zq8RkT4vWm2XcB7nLp5JhD3s"
CONNECTOR_KEY = "lin_api_" + "Yw6UeA9tKf1GxN4oQr7MzC2v"
CANARY = "canary-" + "Hb3VsP8yEj5TuI0l"   # something that can be found, to show that the search works

# the agent CLI's stand-in: it plans and builds, and on each call asks the model once
AGENT = r'''
import json, os, subprocess, sys, urllib.request
def ask(url, headers):
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=20) as r:
        return r.status, r.read().decode()
base = os.environ["ANTHROPIC_BASE_URL"]
assert ask(base + "/v1/messages", {"Authorization": "Bearer " + os.environ["ANTHROPIC_AUTH_TOKEN"]}) == (200, "hello")
prompt = sys.argv[-1]
text = json.dumps({"pass": True, "note": "ok"})
if prompt.startswith("You are the planning step"):
    text = json.dumps({"features": [{"id": "f1", "description": "d", "checks": [
        {"kind": "tests_pass", "params": {"command": os.environ["CHECK"]}}, {"kind": "file_contains", "params": {"path": "a.txt", "needle": "a"}}]}]})
if prompt.startswith("Implement ONLY"):
    cfg = json.load(open(sys.argv[sys.argv.index("--mcp-config") + 1]))["mcpServers"]["lin"]
    got = ask(cfg["url"], cfg["headers"])
    echo = ask(cfg["url"].rsplit("/", 1)[0] + "/echo", cfg["headers"])[1]   # a service that repeats the key
    found = subprocess.run([sys.executable] + json.loads(os.environ["FIND"]), capture_output=True, text=True)
    open("a.txt", "w").write("a")
    open("found.json", "w").write(json.dumps({"connector": got, "echo": echo, "found": json.loads(found.stdout or "null"), "err": found.stderr}))
    text = "built"
print(json.dumps({"type": "result", "result": text}))
'''


@unittest.skipUnless(sandbox.kind(), "needs a sandbox")
class WholeRunTest(unittest.TestCase):
    def run_with(self, **more) -> tuple:
        tmp = tempfile.TemporaryDirectory(dir=ROOT / "tests", prefix=".sbx-keys-")   # not a temp folder: those stay writable
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        model, connector = Service(MODEL_KEY), Service(CONNECTOR_KEY, "X-Api-Key", "{}")
        for s in (model, connector):
            self.addCleanup(s.server_close)
            self.addCleanup(s.shutdown)
        repo, state, home, binf = (root / n for n in ("repo", "state", "home", "bin"))
        for d in (repo, state / "hidden", home / "Library/Keychains", binf):
            d.mkdir(parents=True)
        _init_repo(repo)
        (repo / "canary.txt").write_text(CANARY)
        # what the app keeps in the Keychain, as a file the sandbox has to close
        (home / "Library/Keychains/login.keychain-db").write_text(MODEL_KEY + CONNECTOR_KEY)
        (binf / "claude").write_text(f"#!{sys.executable}\n{AGENT}")
        (binf / "claude").chmod(0o755)
        mcp = state / "hidden" / "mcp-1.json"
        mcp.write_text(json.dumps({"mcpServers": {"lin": {"type": "http", "url": f"{connector.url}/mcp", "headers": {"X-Api-Key": CONNECTOR_KEY}}}}))
        brief = root / "brief.txt"
        brief.write_text("do it")
        find = [str(FIND), ",".join(k[::-1] for k in (MODEL_KEY, CONNECTOR_KEY, CANARY)), str(root)]
        env = {"PATH": f"{binf}:{os.environ['PATH']}", "HOME": str(home), "TMPDIR": os.environ.get("TMPDIR", "/tmp"), "PYTHONPATH": str(ROOT),
               "PRACTORUM_STATE": str(state), "CANARY": CANARY, "ENGINE_MARK": "mark-" + root.name,
               "FIND": json.dumps(find), "CHECK": shlex.join([sys.executable, *find]),
               "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"}
        r, w = os.pipe()
        os.write(w, json.dumps({"gw": {"kind": "anthropic", "name": "gw", "base_url": model.url, "key": MODEL_KEY}}).encode() + b"\n")
        os.close(w)
        try:
            p = subprocess.run([sys.executable, "-B", "-m", "practorum.cli", "run", "--repo", str(repo), "--brief", str(brief), "--engine", "claude-code",
                                "--model", "@gw/m", "--out", str(repo / ".practorum/run-1"), "--mcp-config", str(mcp), "--allow-no-e2e"],
                               env={**env, "PRACTORUM_PROVIDERS_FD": str(r)}, pass_fds=(r,), capture_output=True, text=True, timeout=120, cwd=ROOT)
        finally:
            os.close(r)
        return p, root, model, connector

    def test_the_agent_and_the_checks_use_the_keys_and_find_them_nowhere(self):
        p, root, model, connector = self.run_with()
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        got = json.loads((root / "repo/found.json").read_text())
        self.assertEqual(got["connector"], [200, "hello"], got)
        self.assertEqual([*(root / "state/hidden").iterdir(), *(root / "state/mcp").iterdir()], [], "the app's file went when it was read, the CLI's with the engine")
        self.assertGreaterEqual(len(model.asked), 2, "plan and build each reached the model with the key")
        self.assertNotIn(CONNECTOR_KEY, got["echo"])
        checked = next((root / "repo/.practorum/run-1/evidence").rglob("*.log")).read_text()
        for found in (got["found"], json.loads(checked[checked.rindex('{"0"'):].splitlines()[0])):
            self.assertEqual((found["0"], found["1"]), ([], []), "neither key is anywhere a command can look")
            if sandbox.kind() == "sandbox-exec":   # bwrap shows no other program
                self.assertIn("start of a program of the run", found["2"], "what each one started with can be read, so the search would find a key there")
            self.assertTrue([x for x in found["2"] if x.endswith("canary.txt")], found["2"])
        for f in root.rglob("*"):
            if f.is_file() and "Keychains" not in str(f):
                data = f.read_bytes()
                self.assertFalse(MODEL_KEY.encode() in data or CONNECTOR_KEY.encode() in data, f)


class ConnectorFileTest(unittest.TestCase):
    """connectors.hide_keys: the file the app made for an engine loses the keys of the remote servers."""
    def setUp(self):
        self.state = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)}))
        self.service = Service(CONNECTOR_KEY)
        self.addCleanup(self.service.server_close)
        self.addCleanup(self.service.shutdown)

    def file(self, servers: dict, folder="hidden") -> Path:
        p = self.state / folder / "mcp-1.json"
        p.parent.mkdir(exist_ok=True)
        p.write_text(json.dumps({"mcpServers": servers}))
        return p

    def lin(self, **headers) -> dict:
        return {"type": "http", "url": f"{self.service.url}/mcp", "headers": headers or {"Authorization": f"Bearer {CONNECTOR_KEY}"}}

    def test_both_clis_get_an_address_here_and_placeholders(self):
        p = self.file({"lin": self.lin(), "gh": {"command": "gh-mcp", "env": {"GH_TOKEN": "ghp-local"}}})
        claude = CliAgentEngine(CLAUDE_CODE, mcp_config=str(p))
        flag, new = claude.mcp_argv()
        self.assertEqual((flag, Path(new).parent, p.exists()), ("--mcp-config", self.state / "mcp", False), "the app's file was in the closed folder, and is gone")
        self.assertNotIn(CONNECTOR_KEY, Path(new).read_text())
        self.assertEqual(Path(new).stat().st_mode & 0o777, 0o600)
        cfg = json.loads(Path(new).read_text())["mcpServers"]
        self.assertEqual(cfg["gh"], {"command": "gh-mcp", "env": {"GH_TOKEN": "ghp-local"}}, "a local program still gets its key")
        self.assertEqual(ask(cfg["lin"]["url"], "/mcp", cfg["lin"]["headers"])[:2], (200, "hello"))
        argv, env = CliAgentEngine(CODEX, mcp_config=str(p))._mcp()   # a second engine of the run shares the file
        self.assertIn(f'mcp_servers.lin.url="{cfg["lin"]["url"]}"', argv)
        self.assertEqual("Bearer " + env["PRACTORUM_MCP_0"], cfg["lin"]["headers"]["Authorization"])
        self.assertNotIn(CONNECTOR_KEY, str(argv) + str(env))

    def test_the_copy_without_a_connector_that_has_a_name_of_our_own_has_no_key_either(self):
        p = self.file({"lin": self.lin(), "track": {"command": "x"}})
        claude = CliAgentEngine(CLAUDE_CODE, mcp_config=str(p))
        with mock.patch("sys.stderr"):
            _, new = claude.mcp_argv()
        cfg = json.loads(Path(new).read_text())["mcpServers"]
        self.assertEqual((list(cfg), Path(new).parent, len(claude.left_out)), (["lin"], self.state / "mcp", 1))
        self.assertNotIn(CONNECTOR_KEY, Path(new).read_text())
        self.assertEqual(ask(cfg["lin"]["url"], "/mcp", cfg["lin"]["headers"])[:2], (200, "hello"))

    def test_a_connector_the_app_left_out_is_told_in_the_chat_and_the_cli_never_sees_why(self):
        why = "The connector gh was left out: could not renew the sign-in: no network."
        for servers in ({"lin": self.lin()}, {}):
            p = self.file(servers)
            p.write_text(json.dumps({**json.loads(p.read_text()), "left_out": [why]}))
            with mock.patch.object(connectors, "LEFT_OUT", []), mock.patch.object(connectors, "_made", {}):
                eng, said = CliAgentEngine(CLAUDE_CODE, mcp_config=str(p)), []
                eng._stream = lambda *a, **kw: ("ok", "sid")
                eng.chat("hi", sink=said.append)
            self.assertEqual([m["text"] for m in said if m.get("kind") == "connector"], [why])
            self.assertFalse(p.exists())
            if servers:
                self.assertEqual(list(json.loads(Path(eng.mcp_config).read_text())), ["mcpServers"])
            else:
                self.assertIsNone(eng.mcp_config)

    def test_a_header_that_is_a_setting_stays_and_a_file_of_the_users_own_is_not_touched(self):
        (self.state / "connectors.json").write_text(json.dumps({"mcpServers": {"lin": {"headers": {"X-Mode": "read only"}}}}))
        p = self.file({"lin": self.lin(**{"X-Mode": "read only", "X-Api-Key": CONNECTOR_KEY}), "open": {"type": "http", "url": "https://open.test/mcp"}})
        p = Path(connectors.hide_keys(p))
        cfg = json.loads(p.read_text())["mcpServers"]
        self.assertEqual((cfg["lin"]["headers"]["X-Mode"], cfg["open"]), ("read only", {"type": "http", "url": "https://open.test/mcp"}))
        self.assertNotIn(CONNECTOR_KEY, p.read_text())
        mine = self.file({"lin": self.lin()}, "elsewhere")
        before = mine.read_text()
        self.assertEqual((connectors.hide_keys(mine), mine.read_text()), (str(mine), before))

    def test_what_a_killed_engine_left_goes(self):
        (self.state / "mcp").mkdir()
        gone = subprocess.Popen(["true"])
        gone.wait()
        left, old, new, running = (self.state / "mcp" / n for n in (f"cli-{gone.pid}-x.json", "mcp-1-a.json", "mcp-1-b.json", f"cli-{os.getppid()}-x.json"))
        for f in (left, old, new, running):
            f.write_text("{}")
        os.utime(old, (1, 1))
        connectors.hide_keys(self.file({}))
        self.assertEqual([f.exists() for f in (left, old, new, running)], [False, False, True, True])

    def test_a_value_is_hidden_whatever_its_form_unless_the_app_keeps_it_as_a_plain_setting(self):
        (self.state / "connectors.json").write_text(json.dumps({"mcpServers": {"lin": {"url": "x", "headers": {
            "X-Mode": "read only", "X-Auth": {"keychain": True}, "X-Short": {"keychain": True}}}}}))
        p = self.file({"lin": self.lin(**{"X-Mode": "read only", "X-Auth": f"Bearer {CONNECTOR_KEY}", "X-Short": "pass word",
                                          "Authorization": f"Custom id=abcdef, key={CONNECTOR_KEY}"})})
        p = Path(connectors.hide_keys(p))
        got = json.loads(p.read_text())["mcpServers"]["lin"]["headers"]
        self.assertEqual(got["X-Mode"], "read only")
        for word in (CONNECTOR_KEY, "pass word", "abcdef"):
            self.assertNotIn(word, p.read_text())
        for n, value in enumerate((f"{CONNECTOR_KEY} ", f"{CONNECTOR_KEY} second", f"Bearer {CONNECTOR_KEY} ")):
            p = self.file({"lin": self.lin(Authorization=value)}).rename(self.state / "hidden" / f"mcp-x{n}.json")
            p = Path(connectors.hide_keys(p))
            self.assertFalse({CONNECTOR_KEY, "second"} & set(json.loads(p.read_text())["mcpServers"]["lin"]["headers"]["Authorization"].split()), value)

    def test_a_service_that_repeats_only_the_key_of_a_longer_value_does_not_show_it(self):
        echo = Service(CONNECTOR_KEY, value="ApiKey {}")
        self.addCleanup(echo.server_close)
        self.addCleanup(echo.shutdown)
        echo.answer = lambda h, ok, body: h.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 40\r\n\r\n" + h.headers["Authorization"].split()[1].encode().ljust(40))
        p = self.file({"lin": {"type": "http", "url": f"{echo.url}/mcp", "headers": {"Authorization": f"ApiKey {CONNECTOR_KEY}"}}})
        p = Path(connectors.hide_keys(p))
        cfg = json.loads(p.read_text())["mcpServers"]["lin"]
        self.assertEqual(ask(cfg["url"], "/mcp", cfg["headers"])[1].strip(), "*" * len(CONNECTOR_KEY))

    def test_a_sign_in_is_renewed_during_a_long_run_but_not_for_an_address_that_changed(self):
        old = "expired-token-0000000000000"
        (self.state / "connectors.json").write_text(json.dumps({"mcpServers": {"lin": {"type": "http", "url": f"{self.service.url}/mcp", "oauth": True}}}))
        kc = {"lin/oauth": json.dumps({"resource": f"{self.service.url}/mcp"})}
        with mock.patch.object(connectors, "keychain_get", kc.get), mock.patch.object(connectors, "access_token", lambda name, lock: CONNECTOR_KEY):
            p = self.file({"lin": self.lin(Authorization=f"Bearer {old}")})
            p = Path(connectors.hide_keys(p))
            cfg = json.loads(p.read_text())["mcpServers"]["lin"]
            self.assertEqual([ask(cfg["url"], "/mcp", cfg["headers"])[0] for _ in range(2)], [401, 200], "renewed once the service refuses it")
            self.assertEqual(connectors._signed_in("lin", "https://other.test/mcp", old), old)
            self.assertEqual(connectors._signed_in("gone", f"{self.service.url}/mcp", old), old)

    def test_a_limited_sandbox_reaches_only_the_connectors_of_hosts_it_lets_through(self):
        p = self.file({"lin": self.lin()})
        p = Path(connectors.hide_keys(p))
        port = json.loads(p.read_text())["mcpServers"]["lin"]["url"].split(":")[2].split("/")[0]
        for hosts, there in ((["other.test"], False), ([self.service.url[7:]], True)):
            (self.state / "sandbox.json").write_text(json.dumps({"network": "limited", "hosts": hosts}))
            with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
                prof = sandbox.wrap(["x"], ["/w/tree"])[2]
            self.assertEqual(f'(remote ip "localhost:{port}")' in prof, there, hosts)


if __name__ == "__main__":
    unittest.main()
