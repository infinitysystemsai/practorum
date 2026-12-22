"""MCP passthrough: the engine references a connectors config in its argv."""
import contextlib
import io
import json
import tempfile
import os
import subprocess
import unittest
from unittest import mock
from pathlib import Path

from practorum.contract import Feature
from practorum.engine import cli_agent
from practorum.engine.cli_agent import CliAgentEngine, CLAUDE_CODE, CODEX


def _cfg():
    p = Path(tempfile.mkdtemp()) / "mcp.json"
    p.write_text(json.dumps({"mcpServers": {
        "fs": {"command": "mcp-fs", "args": ["--root", "/tmp"]}}}))
    return str(p)


class McpTest(unittest.TestCase):
    def test_claude_argv_has_mcp_config(self):
        cfg = _cfg()
        argv = CliAgentEngine(CLAUDE_CODE, mcp_config=cfg).mcp_argv()
        self.assertIn("--mcp-config", argv)
        self.assertIn(cfg, argv)

    def test_codex_argv_has_config_flag(self):
        argv = CliAgentEngine(CODEX, mcp_config=_cfg()).mcp_argv()
        self.assertIn("-c", argv)
        self.assertTrue(any("mcp_servers" in a for a in argv))

    def test_no_config_means_no_extra_args(self):
        self.assertEqual(CliAgentEngine(CLAUDE_CODE).mcp_argv(), [])

    def test_add_mcp_keeps_trailing_dash(self):
        argv = CliAgentEngine(CODEX, mcp_config=_cfg())._add_mcp(
            ["codex", "exec", "--json", "-"])
        self.assertEqual(argv[-1], "-")
        self.assertIn("-c", argv)

    def test_config_flag_never_swallows_the_prompt(self):
        # The config flag takes several values. If it sits right before the prompt,
        # the CLI reads the prompt as a second config file and every turn fails.
        cfg = _cfg()
        eng = CliAgentEngine(CLAUDE_CODE, mcp_config=cfg)
        seen = []
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", "sid"))
        eng.chat("HELLO-PROMPT")
        eng.execute(Feature(id="f", description="d"), ".")

        class Done:
            returncode, stderr = 0, ""
            stdout = json.dumps({"result": json.dumps({"pass": True, "note": "ok"})})
        with mock.patch.object(cli_agent, "_call", lambda argv, **kw: (seen.append(argv) or Done())):
            eng.judge(Feature(id="f", description="d"), ".")

        self.assertEqual(len(seen), 3)
        for argv in seen:
            i = argv.index("--mcp-config")
            self.assertEqual(argv[i + 1], cfg)
            self.assertTrue(argv[i + 2].startswith("-"), f"flag would swallow {argv[i + 2]!r}")
            self.assertFalse(argv[-1].startswith("-"), "the prompt must stay the last argument")
        # the judge reads the tree a build wrote, outside the sandbox: none of that tree's own settings or .mcp.json
        self.assertIn("--setting-sources", seen[2])
        self.assertEqual(seen[2][seen[2].index("--setting-sources") + 1:][:2], ["user", "--strict-mcp-config"])

    def test_codex_values_are_escaped(self):
        p = Path(tempfile.mkdtemp()) / "mcp.json"
        p.write_text(json.dumps({"mcpServers": {"my.srv": {"command": 'a "b" \\c', "args": []}}}))
        argv = CliAgentEngine(CODEX, mcp_config=str(p)).mcp_argv()
        self.assertEqual(argv, ["-c", 'mcp_servers."my.srv".command=' + json.dumps('a "b" \\c')])

    def test_a_codex_connectors_path_or_home_reaches_that_server_alone(self):
        p = Path(tempfile.mkdtemp()) / "mcp.json"
        p.write_text(json.dumps({"mcpServers": {"files": {"command": "npx", "env": {
            "PATH": "/opt/x/bin", "HOME": "/Users/someone", "API_TOKEN": "tok-SECRET"}}}}))
        eng = CliAgentEngine(CODEX, mcp_config=str(p))
        argv, env = eng._mcp()
        self.assertEqual(env, {"API_TOKEN": "tok-SECRET"}, "Codex keeps its own PATH and HOME")
        self.assertIn('mcp_servers.files.env={"PATH"="/opt/x/bin","HOME"="/Users/someone"}', argv)
        self.assertIn('mcp_servers.files.env_vars=["API_TOKEN"]', argv)
        self.assertNotIn("PATH", json.loads(next(a for a in argv if a.startswith("shell_environment_policy.exclude=")).split("=", 1)[1]))

    def test_a_codex_connectors_proxy_password_stays_off_the_command_line(self):
        import tomllib
        p = Path(tempfile.mkdtemp()) / "mcp.json"
        p.write_text(json.dumps({"mcpServers": {"s": {"command": "/bin/echo", "args": ["a b", "$X"], "env": {
            "HTTPS_PROXY": "http://me:pw-SECRET@proxy:1", "http_proxy": "http://proxy:1"}}}}))
        argv, env = CliAgentEngine(CODEX, mcp_config=str(p))._mcp()
        self.assertEqual([a for a in argv if "SECRET" in a], [])
        s = tomllib.loads("\n".join(a for a in argv if a.startswith("mcp_servers.s.")))["mcp_servers"]["s"]
        self.assertEqual(s["env"], {"http_proxy": "http://proxy:1"})
        given = {k: env[k] for k in s["env_vars"]}
        out = subprocess.run([s["command"], *s["args"]], env=given, capture_output=True, text=True).stdout
        self.assertEqual(out, "a b $X\n")
        s["args"][2] = "/usr/bin/env"   # the server's own environment
        out = subprocess.run([s["command"], *s["args"][:3]], env=given, capture_output=True, text=True).stdout
        self.assertIn("HTTPS_PROXY=http://me:pw-SECRET@proxy:1\n", out)
        self.assertNotIn("PRACTORUM_MCP", out)

    def test_an_outside_input_run_gets_none_of_the_users_own_servers(self):
        eng = CliAgentEngine(CLAUDE_CODE)
        for argv in (CLAUDE_CODE.read_argv, CLAUDE_CODE.stream_argv):
            self.assertNotIn("--strict-mcp-config", eng._argv(argv))
        eng.outside = True
        for argv in (CLAUDE_CODE.read_argv, CLAUDE_CODE.stream_argv):
            self.assertIn("--strict-mcp-config", eng._argv(argv))

    def test_a_codex_connectors_token_of_a_reserved_name_stays_off_the_command_line(self):
        # names a run secret may not take (CLAUDE_*, GIT_*, SSH_*) can still hold a connector's token
        p = Path(tempfile.mkdtemp()) / "mcp.json"
        p.write_text(json.dumps({"mcpServers": {"agent": {"command": "npx", "env": {
            "CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat-SECRET", "GIT_TOKEN": "ghp_SECRET", "SSH_AUTH_SOCK": "/tmp/s-SECRET"}}}}))
        argv, env = CliAgentEngine(CODEX, mcp_config=str(p))._mcp()
        self.assertEqual([a for a in argv if "SECRET" in a], [])
        self.assertEqual(set(env), {"CLAUDE_CODE_OAUTH_TOKEN", "GIT_TOKEN", "SSH_AUTH_SOCK"})

    def test_codex_secrets_go_in_the_environment_not_argv(self):
        p = Path(tempfile.mkdtemp()) / "mcp.json"
        p.write_text(json.dumps({"mcpServers": {
            "gh": {"command": "npx", "args": ["-y", "gh"], "env": {"GITHUB_TOKEN": "ghp-SECRET"}},
            "other": {"command": "x", "env": {"GITHUB_TOKEN": "OTHER-SECRET", "B": "b-SECRET"}},
            "lin": {"type": "http", "url": "https://mcp.test/mcp",
                    "headers": {"Authorization": "Bearer tok-SECRET", "X-Api-Key": "key-SECRET"}}}}))
        home = Path(tempfile.mkdtemp())
        (home / "config.toml").write_text('[shell_environment_policy]\nexclude = ["AWS_*"]\n')
        eng = CliAgentEngine(CODEX, mcp_config=str(p))
        with mock.patch.dict(os.environ, {"CODEX_HOME": str(home)}):
            argv, env = eng._mcp()
        self.assertFalse([a for a in argv if "SECRET" in a], argv)
        # the agent's shell commands never see the secrets, and the user's own excludes stay
        hidden = json.loads(next(a for a in argv if a.startswith("shell_environment_policy.exclude=")).split("=", 1)[1])
        self.assertEqual(hidden[0], "AWS_*")
        self.assertTrue(set(env) <= set(hidden), (env.keys(), hidden))
        self.assertIn('mcp_servers.gh.env_vars=["GITHUB_TOKEN"]', argv)
        # the same key with another value must not reach the second server
        self.assertIn('mcp_servers.other.env_vars=["B"]', argv)
        self.assertIn('mcp_servers.lin.url="https://mcp.test/mcp"', argv)
        bearer = next(a for a in argv if ".bearer_token_env_var=" in a).split("=", 1)[1]
        headers = next(a for a in argv if ".env_http_headers=" in a)
        self.assertEqual(env[json.loads(bearer)], "tok-SECRET")
        self.assertEqual(env["GITHUB_TOKEN"], "ghp-SECRET")
        self.assertIn('"X-Api-Key"=', headers)
        self.assertIn("key-SECRET", env.values())
        self.assertEqual(eng._env()["GITHUB_TOKEN"], "ghp-SECRET")

    def test_claude_reads_the_file_and_gets_no_extra_env(self):
        cfg = _cfg()
        eng = CliAgentEngine(CLAUDE_CODE, mcp_config=cfg)
        self.assertEqual(eng._mcp(), (["--mcp-config", cfg], {}))
        self.assertIsNone(eng._env())

    def test_a_deleted_config_file_means_no_connectors(self):
        # the app deletes its temp file when the engine that got it exits; a later approve must not fail on it
        for backend in (CLAUDE_CODE, CODEX):
            self.assertEqual(CliAgentEngine(backend, mcp_config="/no/such/mcp.json").mcp_argv(), [])


class DisabledToolsTests(unittest.TestCase):
    """05-008: tools the user turned off in the connectors file never reach the agent."""
    def setUp(self):
        self.home = Path(tempfile.mkdtemp())
        (self.home / ".practorum").mkdir()
        env = mock.patch.dict(os.environ, {"HOME": str(self.home), "PRACTORUM_STATE": str(self.home / ".practorum")})
        env.start()
        self.addCleanup(env.stop)

    def save(self, servers):
        (self.home / ".practorum" / "connectors.json").write_text(json.dumps({"mcpServers": servers}))

    def test_claude_and_codex_get_the_tools_turned_off(self):
        self.save({"gh": {"command": "gh-mcp", "disabled_tools": ["create_issue", "merge_pr"]}, "my.fs": {"command": "x", "disabled_tools": ["rm"]}})
        p = Path(tempfile.mkdtemp()) / "mcp.json"
        p.write_text(json.dumps({"mcpServers": {"gh": {"command": "gh-mcp"}, "my.fs": {"command": "x"}}}))
        claude = CliAgentEngine(CLAUDE_CODE, mcp_config=str(p)).mcp_argv()
        self.assertIn("--disallowedTools=mcp__gh__create_issue,mcp__gh__merge_pr,mcp__my_fs__rm", claude)
        self.assertEqual(claude[-1], str(p), "the list never swallows the config file")
        codex = CliAgentEngine(CODEX, mcp_config=str(p)).mcp_argv()
        self.assertIn('mcp_servers.gh.disabled_tools=["create_issue","merge_pr"]', codex)

    def test_codex_gets_only_the_approved_tools_so_a_tool_added_later_is_denied(self):
        self.save({"gh": {"command": "gh-mcp", "approved_tools": ["list_issues", "create_issue"], "disabled_tools": ["create_issue"]}})
        p = Path(tempfile.mkdtemp()) / "mcp.json"
        p.write_text(json.dumps({"mcpServers": {"gh": {"command": "gh-mcp"}}}))
        codex = CliAgentEngine(CODEX, mcp_config=str(p)).mcp_argv()
        self.assertIn('mcp_servers.gh.enabled_tools=["list_issues"]', codex)

    def test_a_bad_tool_list_stops_the_agent_instead_of_letting_every_tool_through(self):
        self.save({"gh": {"command": "gh-mcp", "disabled_tools": ["a,b"]}})
        with self.assertRaises(RuntimeError):
            CliAgentEngine(CLAUDE_CODE, mcp_config=_cfg()).mcp_argv()

    def test_the_resolved_file_leaves_the_lists_out(self):
        from practorum import connectors
        r = connectors.resolve({"mcpServers": {"gh": {"command": "x", "disabled_tools": ["a"], "approved_tools": ["a"], "pending_tools": []}}}, {}.get)
        self.assertEqual(r, {"mcpServers": {"gh": {"command": "x"}}})


class ConnectorsFileTests(unittest.TestCase):
    """Automations resolve the connectors file like the app: Keychain values, enabled servers only."""

    def test_resolve_fills_secrets_and_skips_disabled(self):
        from practorum import connectors
        secrets = {"gh/TOKEN": "t1", "lin/oauth": json.dumps({"expires_at": None, "resource": "https://x.test/mcp"}),
                   "lin/oauth/access_token": "acc"}
        cfg = {"mcpServers": {
            "gh": {"command": "npx", "env": {"TOKEN": {"keychain": True}, "GONE": {"keychain": True}, "OLD": "plain"}},
            "off": {"command": "x", "disabled": True},
            "lin": {"type": "http", "url": "https://x.test/mcp", "oauth": True}}}
        r = connectors.resolve(cfg, secrets.get)
        self.assertEqual(r, {"mcpServers": {
            "gh": {"command": "npx", "env": {"TOKEN": "t1", "OLD": "plain"}},
            "lin": {"type": "http", "url": "https://x.test/mcp", "headers": {"Authorization": "Bearer acc"}}}})

    def test_a_sign_in_goes_only_to_the_server_it_was_made_for(self):
        # the connector's address edited after the sign-in: its token would go to the new host
        from practorum import connectors
        secrets = {"lin/oauth": json.dumps({"expires_at": None, "resource": "https://x.test/mcp"}), "lin/oauth/access_token": "acc"}
        for url, sent in (("https://x.test/mcp/v2", True), ("https://X.test:443/mcp", True), ("https://evil.test/mcp", False),
                          ("http://x.test/mcp", False), ("https://x.test:8443/mcp", False), ("https://x.test/other", False),
                          ("https://x.test.evil.test/mcp", False), ("", False)):
            cfg = {"mcpServers": {"lin": {"type": "http", "url": url, "oauth": True}}}
            with contextlib.redirect_stderr(io.StringIO()):
                got = connectors.resolve(cfg, secrets.get)["mcpServers"]
            self.assertEqual("lin" in got, sent, url)
        secrets["lin/oauth"] = json.dumps({"expires_at": None})   # a sign-in that names no resource sends nothing
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(connectors.resolve({"mcpServers": {"lin": {"type": "http", "url": "https://x.test/mcp", "oauth": True}}},
                                                secrets.get)["mcpServers"], {})

    def test_an_expiring_sign_in_is_renewed_and_a_refused_one_is_left_out(self):
        import threading, time, urllib.parse
        from http.server import BaseHTTPRequestHandler, HTTPServer
        from practorum import connectors
        posts = []

        class Token(BaseHTTPRequestHandler):
            def log_message(self, *a): pass
            def do_POST(self):
                form = dict(urllib.parse.parse_qsl(self.rfile.read(int(self.headers["Content-Length"])).decode()))
                posts.append(form)
                ok = form.get("grant_type") == "refresh_token" and form.get("refresh_token") == "ref-1"
                body = json.dumps({"access_token": "acc-2", "token_type": "Bearer", "expires_in": 3600, "refresh_token": "ref-2"}
                                  if ok else {"error": "invalid_grant"}).encode()
                self.send_response(200 if ok else 400); self.send_header("Content-Length", str(len(body))); self.end_headers()
                self.wfile.write(body)

        srv = HTTPServer(("127.0.0.1", 0), Token)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        self.addCleanup(srv.shutdown)
        details = {"expires_at": int(time.time()) + 60, "token_endpoint": "http://127.0.0.1:%d/token" % srv.server_port,
                   "client_id": "cid", "resource": "https://x.test/mcp", "issuer": "https://x.test"}
        kc = {"lin/oauth": json.dumps(details), "lin/oauth/access_token": "acc-1", "lin/oauth/refresh_token": "ref-1"}
        put = lambda a, v: kc.pop(a, None) if v is None else kc.__setitem__(a, v)
        cfg = {"mcpServers": {"lin": {"type": "http", "url": "https://x.test/mcp", "oauth": True}}}

        r = connectors.resolve(cfg, kc.get, put)
        self.assertEqual(r["mcpServers"]["lin"]["headers"], {"Authorization": "Bearer acc-2"})
        self.assertEqual(posts[0], {"grant_type": "refresh_token", "refresh_token": "ref-1", "client_id": "cid", "resource": "https://x.test/mcp"})
        self.assertEqual((kc["lin/oauth/access_token"], kc["lin/oauth/refresh_token"]), ("acc-2", "ref-2"))
        self.assertGreater(json.loads(kc["lin/oauth"])["expires_at"], time.time() + 3000)
        connectors.resolve(cfg, kc.get, put)
        self.assertEqual(len(posts), 1, "a token that is still valid is not renewed")

        # refused: the server is left out and the refresh token is gone, so the app shows "sign in again"
        kc["lin/oauth"] = json.dumps({**details, "expires_at": 0})
        kc["lin/oauth/refresh_token"] = "revoked"
        left_out = lambda: connectors.resolve(cfg, kc.get, put).get("left_out")
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(left_out(), ["The connector lin was left out: sign in again in the app."])
        self.assertNotIn("lin/oauth/refresh_token", kc)
        # a token endpoint that is not https is never called
        kc.update({"lin/oauth": json.dumps({**details, "expires_at": 0, "token_endpoint": "http://x.test/token"}),
                   "lin/oauth/refresh_token": "ref-2"})
        self.assertIsNone(connectors.access_token("lin", kc.get, put))
        self.assertEqual(len(posts), 2)
        # no network, or a locked Keychain: signing in again is not what helps
        kc["lin/oauth"] = json.dumps({**details, "expires_at": 0, "token_endpoint": "http://127.0.0.1:1/token"})
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(left_out(), ["The connector lin was left out: could not renew the sign-in; the next run tries again."])
            kc.clear()
            self.assertEqual(left_out(), ["The connector lin was left out: its sign-in is not in the Keychain, or the Keychain is locked."])

    def test_two_renewals_of_one_rotating_sign_in_at_once_keep_it_signed_in(self):
        import threading, time, urllib.parse
        from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
        from practorum import connectors
        valid, n, guard = {"R1"}, [0], threading.Lock()

        class Token(BaseHTTPRequestHandler):   # rotates the refresh token and refuses a used one, as OAuth 2.1 servers do
            def log_message(self, *a): pass
            def do_POST(self):
                r = urllib.parse.parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode())["refresh_token"][0]
                time.sleep(0.2)   # both requests would be in flight together
                with guard:
                    ok = r in valid
                    if ok:
                        valid.discard(r); n[0] += 1; valid.add(f"R{n[0] + 1}")
                body = json.dumps({"access_token": f"A{n[0]}", "refresh_token": f"R{n[0] + 1}", "expires_in": 3600}
                                  if ok else {"error": "invalid_grant"}).encode()
                self.send_response(200 if ok else 400); self.send_header("Content-Length", str(len(body))); self.end_headers()
                self.wfile.write(body)

        srv = ThreadingHTTPServer(("127.0.0.1", 0), Token)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        self.addCleanup(srv.shutdown)
        kc = {"gh/oauth": json.dumps({"expires_at": 1, "token_endpoint": f"http://127.0.0.1:{srv.server_port}/token", "client_id": "c"}),
              "gh/oauth/access_token": "A0", "gh/oauth/refresh_token": "R1"}
        put = lambda a, v: kc.pop(a, None) if v is None else kc.__setitem__(a, v)
        lock = Path(tempfile.mkdtemp()) / connectors.RENEWAL_LOCK
        got = {}
        ts = [threading.Thread(target=lambda i=i: got.__setitem__(i, connectors.access_token("gh", kc.get, put, lock))) for i in range(2)]
        [t.start() for t in ts]; [t.join() for t in ts]
        self.assertEqual(got, {0: "A1", 1: "A1"}, "the second waited and took the first's token")
        self.assertEqual(n[0], 1)
        self.assertEqual({kc["gh/oauth/refresh_token"]}, valid, "the refresh token kept is the one the server still takes")
        # a refusal while another process (without the lock) rotated it meanwhile deletes nothing
        kc["gh/oauth"] = json.dumps({**json.loads(kc["gh/oauth"]), "expires_at": 1})
        real_get = kc.get
        stale = iter(["R1"])
        get = lambda a: next(stale, None) or real_get(a) if a == "gh/oauth/refresh_token" else real_get(a)
        self.assertEqual(connectors.access_token("gh", get, put, lock), "A1")
        self.assertIn("gh/oauth/refresh_token", kc)

    def test_resolved_file_is_private_and_none_when_nothing_is_enabled(self):
        import os, stat
        from practorum import connectors
        p = Path(tempfile.mkdtemp()) / "connectors.json"
        p.write_text(json.dumps({"mcpServers": {"gh": {"command": "npx", "env": {"T": {"keychain": True}}}}}))
        f = connectors.resolved_file(p, {"gh/T": "v"}.get)
        try:
            self.assertEqual(stat.S_IMODE(os.stat(f).st_mode), 0o600)
            self.assertEqual(json.loads(f.read_text())["mcpServers"]["gh"]["env"], {"T": "v"})
            # beside the connectors file (the app's state), in the folder no sandboxed command may read
            self.assertEqual((f.parent, stat.S_IMODE(os.stat(f.parent).st_mode)), (p.parent / "hidden", 0o700))
        finally:
            f.unlink()
        (p.parent / "hidden").rmdir()
        elsewhere = Path(tempfile.mkdtemp())
        (p.parent / "hidden").symlink_to(elsewhere)   # a folder that is a link is refused, nothing written
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertIsNone(connectors.resolved_file(p, {"gh/T": "v"}.get))
        self.assertEqual(list(elsewhere.iterdir()), [])
        p.write_text(json.dumps({"mcpServers": {"gh": {"command": "npx", "disabled": True}}}))
        self.assertIsNone(connectors.resolved_file(p, {}.get))
        self.assertIsNone(connectors.resolved_file(p.parent / "missing.json", {}.get))



    def test_approve_and_revise_take_a_fresh_connectors_file(self):
        from practorum import cli
        space = Path(tempfile.mkdtemp())
        (space / "space.json").write_text(json.dumps({"repo": str(space), "engine": "claude-code",
                                                       "mcp_config": "/old/deleted.json"}))
        self.enterContext(mock.patch.object(cli, "_own_run_of", return_value=True))   # trust: test_approval
        # the file saved at the start was deleted when that engine exited, and space.json can be rewritten in the repo
        self.assertIsNone(cli._saved_practorum(space, "approve").engine.mcp_config)
        self.assertEqual(cli._saved_practorum(space, "approve", "/new.json").engine.mcp_config, "/new.json")
        self.assertIsNone(cli._saved_practorum(space, "revise", "").engine.mcp_config)
        for verb in (["approve", "--reject"], ["revise", "--feedback", "/no/such/file"]):
            try:   # the flag parses (argparse would exit 2); the command itself fails on this empty space
                with contextlib.redirect_stderr(io.StringIO()):
                    cli.main(verb[:1] + ["--space", str(space / "none"), "--mcp-config=/m.json"] + verb[1:])
            except SystemExit as e:
                self.fail(f"{verb[0]} refused --mcp-config ({e})")
            except OSError:
                pass


class ChatPermissionTests(unittest.TestCase):
    """Chat levels are enforced by the agent CLI's own permission flags, not by prompt text."""

    def test_claude_levels(self):
        from practorum.engine.cli_agent import chat_argv
        mode = lambda **k: (lambda a: a[a.index("--permission-mode") + 1])(chat_argv("claude-code", None, **k))
        self.assertEqual(mode(autonomy="off", spec=False), "plan")
        self.assertEqual(mode(autonomy="high", spec=True), "plan")   # spec mode is read-only at any level
        self.assertEqual(mode(autonomy="low", spec=False), "acceptEdits")
        self.assertEqual(mode(autonomy="medium", spec=False), "auto")
        self.assertEqual(mode(autonomy="high", spec=False), "bypassPermissions")
        self.assertEqual(mode(autonomy="bogus", spec=False), "plan")  # unknown level: the safest
        self.assertNotIn("--dangerously-skip-permissions", chat_argv("claude-code", None, "off", False))

    def test_codex_levels(self):
        from practorum.engine.cli_agent import chat_argv
        ro = chat_argv("codex", None, "high", True)
        self.assertEqual(ro[ro.index("--sandbox") + 1], "read-only")
        self.assertNotIn("--approve-for-me", ro)
        low = chat_argv("codex", None, "low", False)
        self.assertEqual(low[low.index("--sandbox") + 1], "workspace-write")
        self.assertNotIn("--approve-for-me", low)
        med = chat_argv("codex", "m1", "medium", False, resume_id="t1", effort="high")
        self.assertEqual(med[:2], ["codex", "exec"])
        self.assertEqual(med[med.index("resume") + 1], "t1")
        self.assertLess(med.index("--approve-for-me"), med.index("resume"))   # exec's own options come first
        self.assertNotIn("--sandbox", med)   # the CLI refuses --sandbox next to --approve-for-me
        self.assertIn("model_reasoning_effort=high", med)
        # High is the same as Medium on purpose: new chats start at High, so High keeps Codex's workspace sandbox
        hi = chat_argv("codex", "m1", "high", False, resume_id="t1", effort="high")
        self.assertEqual(hi, med)
        self.assertNotIn("danger-full-access", hi)
        full = chat_argv("codex", "m1", "full", False, resume_id="t1")   # only the level the user turns on by itself
        self.assertEqual(full[full.index("--sandbox") + 1], "danger-full-access")
        self.assertNotIn("--approve-for-me", full)
        plan = chat_argv("codex", None, "full", True)
        self.assertEqual(plan[plan.index("--sandbox") + 1], "read-only", "planning changes nothing at any level")
        self.assertRaises(ValueError, chat_argv, "codex", None, "full", False, untrusted=True)
        cl = chat_argv("claude-code", None, "full", False)
        self.assertEqual(cl[cl.index("--permission-mode") + 1], "plan", "no such level there: the safest")

    def test_attachments_reach_the_cli(self):
        from practorum.engine.cli_agent import chat_argv
        files = ["/c/attachments/shot.PNG", "/c/attachments/notes.txt"]
        cx = chat_argv("codex", None, "off", False, None, "", files)
        self.assertEqual(cx[cx.index("-i"):cx.index("-i") + 3], ["-i", "/c/attachments/shot.PNG", "--json"])  # images only
        cl = chat_argv("claude-code", None, "off", False, None, "", files)
        self.assertEqual(cl.count("--add-dir"), 1)   # read-only levels may read the attachments folder
        self.assertTrue(cl[cl.index("--add-dir") + 2].startswith("--"))   # a flag ends the variadic list



class UsageTests(unittest.TestCase):
    def test_claude_result_reports_cost_and_tokens(self):
        evs, _, final = cli_agent._normalize("claude-json", {
            "type": "result", "result": "done", "total_cost_usd": 0.2598,
            "usage": {"input_tokens": 4, "output_tokens": 331, "cache_read_input_tokens": 97244}})
        self.assertEqual(final, "done")
        self.assertEqual(evs, [{"event": "usage", "input_tokens": 4, "cached_tokens": 97244,
                                "output_tokens": 331, "cost_usd": 0.2598}])

    def test_codex_turn_reports_tokens_without_cost(self):
        evs, _, _ = cli_agent._normalize("codex-json", {
            "type": "turn.completed", "usage": {"input_tokens": 900, "cached_input_tokens": 700, "output_tokens": 50}})
        self.assertEqual(evs, [{"event": "usage", "input_tokens": 900, "cached_tokens": 700, "output_tokens": 50}])

    def test_plan_and_review_calls_report_usage(self):
        import dataclasses, sys
        out = {"type": "result", "result": '{"pass": true, "note": "fine"}', "total_cost_usd": 0.05,
               "usage": {"input_tokens": 10, "output_tokens": 20}}
        argv = lambda m: [sys.executable, "-c", f"print({json.dumps(json.dumps(out))})"]
        eng = CliAgentEngine(dataclasses.replace(CLAUDE_CODE, read_argv=argv))
        got = []
        self.assertEqual(eng.judge(Feature(id="f", description="d"), ".", sink=got.append), (True, "fine"))
        self.assertEqual(got, [{"event": "usage", "input_tokens": 10, "cached_tokens": 0, "output_tokens": 20, "cost_usd": 0.05}])

    def test_codex_final_message_from_json_events(self):
        stream = "\n".join(json.dumps(o) for o in [
            {"type": "thread.started", "thread_id": "t"},
            {"type": "item.completed", "item": {"type": "agent_message", "text": "first"}},
            {"type": "item.completed", "item": {"type": "agent_message", "text": "x" * 600}},
            {"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}])
        self.assertEqual(cli_agent._codex_final(stream), "x" * 600)   # last message, not cut to 400
        self.assertEqual(cli_agent._codex_final("plain answer\n"), "plain answer")


class ShellSearchTests(unittest.TestCase):
    """A shell call that only searches or lists files becomes search rows (display only; permissions are unchanged)."""

    def test_a_shell_search_becomes_search_rows(self):
        s = cli_agent._searches
        self.assertEqual(s("rg -n foo src && ls"), [{"cmd": "rg", "pattern": "foo", "path": "src"}, {"cmd": "ls"}])
        self.assertEqual(s("rg -g '*.ts' TODO src | head -20"), [{"cmd": "rg", "pattern": "TODO", "path": "src"}])
        self.assertEqual(s("find . -name '*.py' 2>/dev/null"), [{"cmd": "find", "pattern": "*.py", "path": "."}])
        self.assertEqual(s("grep -rn -e needle lib tests"), [{"cmd": "grep", "pattern": "needle", "path": "lib tests"}])
        self.assertEqual(s("fd -e py config"), [{"cmd": "fd", "pattern": "config"}])

    def test_a_search_that_could_write_or_run_is_not_one(self):
        for cmd in ("rg x | sh", "rg foo > out.txt", "echo $(rg foo)", "find . -name x -delete", "find . -exec rm {} +",
                    "rg --pre cat foo", "fd -x rm", "rg foo & rm -rf x", "cd src && rg foo", "npm test", ""):
            self.assertEqual(cli_agent._searches(cmd), [], cmd)
            self.assertNotIn("searches", cli_agent._tool_detail("Bash", {"command": cmd}), cmd)
        self.assertIn("searches", cli_agent._tool_detail("Bash", {"command": "rg foo"}))

    def test_only_a_display_only_filter_keeps_a_search(self):
        for cmd in ("rg x | sort -o out.txt", "rg x | sort --output=o", "rg x | sort --compress-program=sh", "rg x | uniq - out.txt",
                    "rg x | head notes.txt", "rg x | tail -f log", "rg x | wc --files0-from=f"):
            self.assertEqual(cli_agent._searches(cmd), [], cmd)
        for cmd in ("rg x | head -n 5", "rg x | head -20", "rg x | sort -rn | uniq -c", "rg x | wc -l", "rg x | tail -n 3"):
            self.assertEqual(cli_agent._searches(cmd), [{"cmd": "rg", "pattern": "x"}], cmd)

    def test_a_codex_search_is_unwrapped(self):
        evs = cli_agent._codex_events({"type": "item.completed", "item": {
            "id": "c1", "type": "command_execution", "command": "/bin/zsh -lc 'rg foo src'", "exit_code": 1,
            "aggregated_output": "", "status": "completed"}})
        self.assertFalse(evs[0]["ok"])
        self.assertEqual(evs[0]["searches"], [{"cmd": "rg", "pattern": "foo", "path": "src"}])


class ToolEventTests(unittest.TestCase):
    """Tool calls carry what they did, so the app can show commands, edits, output and plans."""

    def test_claude_tool_use_and_result(self):
        call = {"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "npm  test", "description": "run"}},
            {"type": "tool_use", "id": "t2", "name": "Edit", "input": {"file_path": "a.py", "old_string": "x = 1", "new_string": "x = 2"}},
            {"type": "tool_use", "id": "t3", "name": "TodoWrite", "input": {"todos": [{"content": "write test", "status": "completed"}]}}]}}
        evs = cli_agent._claude_events(call)
        self.assertEqual(evs[0], {"event": "tool_call", "id": "t1", "name": "Bash", "status": "running", "detail": "npm test"})
        self.assertEqual(evs[1]["diff"], {"path": "a.py", "old": "x = 1", "new": "x = 2"})
        self.assertEqual(evs[2]["todos"], [{"text": "write test", "status": "completed"}])
        res = {"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "t1", "is_error": True, "content": [{"type": "text", "text": "1 failed"}]}]}}
        self.assertEqual(cli_agent._claude_events(res), [{"event": "tool_result", "id": "t1", "ok": False, "output": "1 failed"}])

    def test_tool_result_pictures_are_kept_small_and_inline(self):
        img = lambda t, d: {"type": "image", "source": {"type": "base64", "media_type": t, "data": d}}
        res = {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t", "content": [
            {"type": "text", "text": "shot"}, img("image/png", "iVBO"), img("image/svg+xml", "PHN2Zz4="),
            img("image/jpeg", "x" * 300_001), img("image/webp", "UklG"), img("image/gif", "R0lG")]}]}}
        ev = cli_agent._claude_events(res)[0]
        self.assertEqual(ev["output"], "shot")
        self.assertEqual(ev["images"], ["data:image/png;base64,iVBO", "data:image/webp;base64,UklG"])  # no SVG, nothing too big, at most 2
        plain = {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t", "content": "ok"}]}}
        self.assertNotIn("images", cli_agent._claude_events(plain)[0])

    def test_long_output_is_cut_and_says_so(self):
        res = {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t", "content": "y" * 5000}]}}
        out = cli_agent._claude_events(res)[0]["output"]
        self.assertTrue(out.startswith("y" * 2000) and out.endswith("(3000 more characters)"))

    def test_codex_command_is_one_record(self):
        evs = cli_agent._codex_events({"type": "item.completed", "item": {
            "id": "i1", "type": "command_execution", "command": "pytest -q", "aggregated_output": "2 passed", "exit_code": 0}})
        self.assertEqual(evs, [{"event": "tool_call", "id": "i1", "name": "Shell", "status": "done",
                                "detail": "pytest -q", "ok": True, "output": "2 passed"}])

if __name__ == "__main__":
    unittest.main()
