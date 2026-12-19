"""Model sources: a "@<id>/<model>" model runs its agent CLI against that endpoint, with the key only in the child's env."""
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import providers, runsecrets
from practorum.contract import Feature
from practorum.engine.cli_agent import CliAgentEngine, CLAUDE_CODE, CODEX

KEY = "sk-test-KEY-123456"
SOURCES = {
    "router": {"kind": "openrouter", "name": "OpenRouter", "base_url": "https://openrouter.ai/api/v1", "key": KEY},
    "local": {"kind": "ollama", "name": "Ollama", "base_url": "http://localhost:11434"},
    "gw": {"kind": "anthropic", "name": "Gateway", "base_url": "https://gw.example.test", "key": KEY},
}


def _engine(backend, model, **kw):
    with mock.patch.dict(providers.PROVIDERS, SOURCES, clear=True):
        return CliAgentEngine(backend, model=model, **kw)


def _calls(eng):
    """argv and env of a chat turn and a build, as the engine would start them."""
    seen = []
    eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append((argv, eng._env())) or ("ok", "sid"))
    eng.chat("hello")
    eng.execute(Feature(id="f", description="d"), ".")
    return seen


class OneSettingsTest(unittest.TestCase):
    def test_every_settings_flag_is_merged_into_one(self):
        from practorum.engine.cli_agent import one_settings
        a = ["sandbox-exec", "-p", "(version 1) --settings", "claude", "-p", "--settings", json.dumps({"permissions": {"deny": ["Read(.env)"]}, "hooks": {"Stop": [1]}}),
             "--model", "m", "--settings", json.dumps({"apiKeyHelper": "h", "permissions": {"deny": ["Bash(rm *)"], "ask": ["Bash(git push*)"]}, "hooks": {"Stop": [2]}}), "--settings"]
        out = one_settings(a)
        self.assertEqual(out.count("--settings"), 2, "the profile text and the prompt-like last word are left alone")
        i = out.index("--settings")
        self.assertEqual(out[:i], a[:5])
        self.assertEqual(json.loads(out[i + 1]), {"permissions": {"deny": ["Read(.env)", "Bash(rm *)"], "ask": ["Bash(git push*)"]},
                                                  "hooks": {"Stop": [1, 2]}, "apiKeyHelper": "h"}, "no rule is lost")
        self.assertEqual(out[i + 2:], ["--model", "m", "--settings"])
        self.assertEqual(one_settings(["claude", "--settings", "{}"]), ["claude", "--settings", "{}"])

    def test_a_streamed_call_starts_the_cli_with_one_settings_flag(self):
        from practorum.engine import cli_agent
        eng = CliAgentEngine(CLAUDE_CODE)
        seen = []
        def popen(argv, **kw):
            seen.append(argv)
            raise OSError("stop here")
        with mock.patch.object(cli_agent.procs, "spawn", popen), self.assertRaises(OSError):
            eng._stream(["claude", "--settings", '{"a": [1]}', "--settings", '{"a": [2]}'], ".", None, None)
        self.assertEqual(seen[0], ["claude", "--settings", '{"a": [1, 2]}'])


class ProvidersTest(unittest.TestCase):
    def test_the_engine_process_drops_the_variable_at_start(self):
        code = ("import os, practorum.cli, practorum.providers as p; "
                "print(os.environ.get('PRACTORUM_PROVIDERS'), sorted(p.PROVIDERS))")
        env = {**os.environ, "PRACTORUM_PROVIDERS": json.dumps(SOURCES), "PYTHONPATH": str(Path(__file__).resolve().parents[1])}
        out = subprocess.run([sys.executable, "-c", code], env=env, capture_output=True, text=True, check=True).stdout
        self.assertEqual(out.split(), ["None", "['gw',", "'local',", "'router']"])

    def test_the_engine_reads_the_sources_from_an_inherited_pipe_and_closes_it(self):
        r, w = os.pipe()
        os.write(w, json.dumps(SOURCES).encode())
        os.close(w)
        code = ("import os, practorum.cli, practorum.providers as p\n"
                "try:\n    os.fstat(%d); state = 'open'\nexcept OSError:\n    state = 'closed'\n"
                "print(os.environ.get('PRACTORUM_PROVIDERS_FD'), sorted(p.PROVIDERS), state)" % r)
        env = {**os.environ, "PRACTORUM_PROVIDERS_FD": str(r), "PYTHONPATH": str(Path(__file__).resolve().parents[1])}
        env.pop("PRACTORUM_PROVIDERS", None)
        try:
            out = subprocess.run([sys.executable, "-c", code], env=env, capture_output=True, text=True, check=True,
                                 pass_fds=(r,)).stdout
        finally:
            os.close(r)
        self.assertEqual(out.split(), ["None", "['gw',", "'local',", "'router']", "closed"])

    def test_the_engine_reads_one_line_from_the_pipe_while_another_process_holds_its_write_end(self):
        r, w = os.pipe()
        os.write(w, (json.dumps(SOURCES) + "\n").encode())   # w stays open here, as a leaked copy would elsewhere
        code = "import practorum.providers as p; print(sorted(p.PROVIDERS))"
        env = {**os.environ, "PRACTORUM_PROVIDERS_FD": str(r), "PYTHONPATH": str(Path(__file__).resolve().parents[1])}
        env.pop("PRACTORUM_PROVIDERS", None)
        try:
            out = subprocess.run([sys.executable, "-c", code], env=env, capture_output=True, text=True, check=True,
                                 pass_fds=(r,), timeout=20).stdout
        finally:
            os.close(r)
            os.close(w)
        self.assertEqual(out.split(), ["['gw',", "'local',", "'router']"])

    def test_a_saved_claude_token_comes_on_the_pipe_and_reaches_no_environment_nor_source_list(self):
        r, w = os.pipe()
        os.write(w, (json.dumps({**SOURCES, "@claude_token": "sk-ant-oat01-SECRET"}) + "\n").encode())
        os.close(w)
        code = ("import os, practorum.cli, practorum.providers as p\n"
                "print(p.CLAUDE_TOKEN, sorted(p.PROVIDERS), any('SECRET' in v for v in os.environ.values()))")
        env = {**os.environ, "PRACTORUM_PROVIDERS_FD": str(r), "PYTHONPATH": str(Path(__file__).resolve().parents[1])}
        env.pop("PRACTORUM_PROVIDERS", None)
        try:
            out = subprocess.run([sys.executable, "-c", code], env=env, capture_output=True, text=True, check=True,
                                 pass_fds=(r,), timeout=20).stdout
        finally:
            os.close(r)
        self.assertEqual(out.split(), ["sk-ant-oat01-SECRET", "['gw',", "'local',", "'router']", "False"])

    def _engine_start(self, code: str, line: str | None, extra_env: dict | None = None) -> str:
        """What `code` prints in a fresh engine process given `line` on the provider pipe (None: no pipe)."""
        env = {**os.environ, "PYTHONPATH": str(Path(__file__).resolve().parents[1]), **(extra_env or {})}
        env.pop("PRACTORUM_PROVIDERS", None)
        env.pop("PRACTORUM_PROVIDERS_FD", None)
        fds = ()
        if line is not None:
            r, w = os.pipe()
            os.write(w, (line + "\n").encode())
            os.close(w)
            env["PRACTORUM_PROVIDERS_FD"], fds = str(r), (r,)
        try:
            return subprocess.run([sys.executable, "-c", code], env=env, capture_output=True, text=True, check=True,
                                  pass_fds=fds, timeout=20, stdin=subprocess.DEVNULL).stdout
        finally:
            for fd in fds:
                os.close(fd)

    def test_the_token_and_the_source_keys_are_masked_in_run_records_and_chat_transcripts(self):
        code = ("import practorum.cli, json, os, tempfile, practorum.providers as p\n"
                "from practorum.engine.cli_agent import CliAgentEngine, CLAUDE_CODE\n"
                "from practorum.space import ContextSpace\nfrom practorum.chat import ChatStore\n"
                "CliAgentEngine(CLAUDE_CODE, model='@gw/m')\n"
                "d = tempfile.mkdtemp()\nsp = ContextSpace.create(os.path.join(d, 'run'), {})\n"
                "printed = 'CLAUDE_CODE_OAUTH_TOKEN=sk-ant-oat01-SECRET KEY=%s'\n"
                "sp.append_record('s', {'event': 'tool_result', 'text': printed})\n"
                "chats = ChatStore(os.path.join(d, 'chats')); cid = chats.new('claude-code')\n"
                "chats.append(cid, {'event': 'text', 'text': printed}); chats.set_tail(cid, printed)\n"
                "text = open(os.path.join(d, 'run/sessions/s/records.jsonl')).read() + "
                "open(os.path.join(d, 'chats', cid, 'messages.jsonl')).read() + "
                "open(os.path.join(d, 'chats', cid, 'tail.json')).read()\n"
                "print('SECRET' in text, %r in text, text.count('[redacted]'))" % (KEY, KEY))
        out = self._engine_start(code, json.dumps({**SOURCES, "@claude_token": "sk-ant-oat01-SECRET"}))
        self.assertEqual(out.split(), ["False", "False", "6"])

    def test_a_token_inherited_from_the_shell_leaves_the_environment_and_counts_as_token_mode(self):
        code = ("import os, practorum.cli, practorum.providers as p, practorum.runsecrets as rs\n"
                "print(p.CLAUDE_TOKEN, 'CLAUDE_CODE_OAUTH_TOKEN' in os.environ, p.CLAUDE_TOKEN in rs.VALUES)")
        shell = {"CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat01-SHELL"}
        self.assertEqual(self._engine_start(code, None, shell).split(), ["sk-ant-oat01-SHELL", "False", "True"])
        self.assertEqual(self._engine_start(code, json.dumps({"@claude_token": "sk-ant-oat01-SAVED"}), shell).split(),
                         ["sk-ant-oat01-SAVED", "False", "True"], "the saved token wins")
        self.assertEqual(self._engine_start(code, "{}").split(), ["None", "False", "False"], "no token: Keychain mode")

    def test_a_saved_token_the_app_could_not_read_is_still_token_mode(self):
        code = "import practorum.cli, practorum.providers as p; print(repr(p.CLAUDE_TOKEN))"
        self.assertEqual(self._engine_start(code, json.dumps({"@claude_token": ""}),
                                            {"CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat01-SHELL"}).strip(), "''")

    def test_codex_on_an_openai_compatible_source(self):
        for argv, env in _calls(_engine(CODEX, "@router/qwen/qwen3-coder", mcp_config=None)):
            line = " ".join(argv)
            self.assertNotIn(KEY, line)
            self.assertIn("-m qwen/qwen3-coder", line)
            for flag in ('model_provider="practorum"', 'model_providers.practorum.base_url="https://openrouter.ai/api/v1"',
                         'model_providers.practorum.wire_api="responses"', 'model_providers.practorum.env_key="PRACTORUM_PROVIDER_KEY"'):
                self.assertIn(flag, argv)
            self.assertEqual(env["PRACTORUM_PROVIDER_KEY"], KEY)
            # hidden from the commands the agent runs, like a connector's secret
            exclude = [a for a in argv if a.startswith("shell_environment_policy.exclude=")]
            self.assertEqual(len(exclude), 1)
            self.assertIn("PRACTORUM_PROVIDER_KEY", json.loads(exclude[0].split("=", 1)[1]))
            self.assertEqual(argv[-1], "-")

    def test_codex_keeps_connector_secrets_hidden_too(self):
        import tempfile
        cfg = Path(tempfile.mkdtemp()) / "mcp.json"
        cfg.write_text(json.dumps({"mcpServers": {"gh": {"command": "gh-mcp", "env": {"GH_TOKEN": "ghp_x"}}}}))
        argv, env = _calls(_engine(CODEX, "@router/m1", mcp_config=str(cfg)))[0]
        exclude = json.loads(next(a for a in argv if a.startswith("shell_environment_policy.exclude=")).split("=", 1)[1])
        self.assertTrue({"PRACTORUM_PROVIDER_KEY", "GH_TOKEN"} <= set(exclude))
        self.assertEqual((env["PRACTORUM_PROVIDER_KEY"], env["GH_TOKEN"]), (KEY, "ghp_x"))

    def test_codex_on_local_ollama_uses_oss(self):
        for argv, env in _calls(_engine(CODEX, "@local/llama3.2:3b")):
            line = " ".join(argv)
            self.assertIn("--oss --local-provider ollama", line)
            self.assertIn("-m llama3.2:3b", line)
            self.assertEqual(env["CODEX_OSS_BASE_URL"], "http://localhost:11434/v1")
            self.assertNotIn("PRACTORUM_PROVIDER_KEY", env)

    def test_claude_on_an_anthropic_compatible_source(self):
        with mock.patch.dict(os.environ, {"ANTHROPIC_API_KEY": "users-own"}):
            calls = _calls(_engine(CLAUDE_CODE, "@gw/glm-5"))
        for argv, env in calls:
            self.assertNotIn(KEY, " ".join(argv))
            self.assertIn("glm-5", argv)
            self.assertEqual((env["ANTHROPIC_BASE_URL"], env["ANTHROPIC_AUTH_TOKEN"]), ("https://gw.example.test", KEY))
            self.assertEqual(env["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "glm-5")
            self.assertNotIn("ANTHROPIC_API_KEY", env)
            self.assertNotIn("PRACTORUM_PROVIDER_KEY", env)

    def test_claude_without_a_key_never_falls_back_to_its_sign_in(self):
        with mock.patch.dict(providers.PROVIDERS, {"gw": {**SOURCES["gw"], "key": ""}}, clear=True):
            _, _, env = providers.cli_config("claude-code", "@gw/m")
        self.assertEqual(env["ANTHROPIC_AUTH_TOKEN"], "none")

    def test_an_x_api_key_source_reads_its_key_from_an_env_variable(self):
        src = {**SOURCES["gw"], "key": "", "key_source": "env:MY_KEY", "auth": "x-api-key"}
        with mock.patch.dict(providers.PROVIDERS, {"gw": src}, clear=True), mock.patch.dict(os.environ, {"MY_KEY": "from-env"}):
            _, _, env = providers.cli_config("claude-code", "@gw/m")
        self.assertEqual(env["ANTHROPIC_API_KEY"], "from-env")
        self.assertIsNone(env["ANTHROPIC_AUTH_TOKEN"], "no bearer token goes along")
        with mock.patch.dict(providers.PROVIDERS, {"gw": src}, clear=True), mock.patch.dict(os.environ, {}, clear=True):
            with self.assertRaises(ValueError):   # not set: refused, never sent without a key
                providers.cli_config("claude-code", "@gw/m")
        # an app started from the Dock lacks the shell's variables: the app gives the login shell's value with the source
        shell = {**src, "key": "from-login-shell"}
        with mock.patch.dict(providers.PROVIDERS, {"gw": shell}, clear=True), mock.patch.dict(os.environ, {}, clear=True):
            self.assertEqual(providers.cli_config("claude-code", "@gw/m")[2]["ANTHROPIC_API_KEY"], "from-login-shell")
        with mock.patch.dict(providers.PROVIDERS, {"gw": shell}, clear=True), mock.patch.dict(os.environ, {"MY_KEY": "from-env"}):
            self.assertEqual(providers.cli_config("claude-code", "@gw/m")[2]["ANTHROPIC_API_KEY"], "from-env", "the engine's own value first")

    def test_codex_reads_an_env_key_into_its_hidden_variable(self):
        src = {**SOURCES["router"], "key": "", "key_source": "env:ROUTER_KEY"}
        with mock.patch.dict(providers.PROVIDERS, {"router": src}, clear=True), mock.patch.dict(os.environ, {"ROUTER_KEY": "rk"}):
            _, argv, env = providers.cli_config("codex", "@router/m")
        self.assertEqual(env, {providers.KEY_VAR: "rk"})
        self.assertIn(f'model_providers.practorum.env_key="{providers.KEY_VAR}"', argv)

    def test_a_key_helper_is_run_by_the_engine_and_a_failing_one_stops_the_call(self):
        helper = f"helper:{sys.executable} -c \"print('hk-1')\""
        src = {**SOURCES["gw"], "key": "", "key_source": helper, "slots": ["sonnet"]}
        with mock.patch.dict(providers.PROVIDERS, {"gw": src, "router": {**SOURCES["router"], "key": "", "key_source": helper}}, clear=True):
            _, argv, env = providers.cli_config("claude-code", "@gw/m")
            # the CLI runs the helper itself and again every 5 minutes (and on a 401): a long build gets a fresh key
            self.assertEqual(argv[0], "--settings")
            self.assertEqual(json.loads(argv[1]), {"apiKeyHelper": f"{sys.executable} -c 'print('\"'\"'hk-1'\"'\"')'"})
            self.assertEqual(subprocess.run(["/bin/sh", "-c", json.loads(argv[1])["apiKeyHelper"]], capture_output=True, text=True).stdout, "hk-1\n",
                             "the same argv through the CLI's shell")
            self.assertEqual((env["ANTHROPIC_AUTH_TOKEN"], env["ANTHROPIC_API_KEY"], env["CLAUDE_CODE_API_KEY_HELPER_TTL_MS"]), (None, None, "300000"))
            self.assertEqual((env["ANTHROPIC_DEFAULT_SONNET_MODEL"], "ANTHROPIC_DEFAULT_OPUS_MODEL" in env), ("m", False), "only the slot it behaves like")
            _, argv, env = providers.cli_config("codex", "@router/m")
            self.assertEqual(env, {}, "no key in Codex's environment: it runs the helper itself")
            auth = f'model_providers.practorum.auth={{command={json.dumps(sys.executable)},args=["-c","print(\'hk-1\')"],refresh_interval_ms=300000,timeout_ms=30000}}'
            self.assertIn(auth, argv)
            self.assertFalse(any("env_key" in a for a in argv), "auth and env_key do not go together")
        for bad in (f"helper:{sys.executable} -c \"import sys; sys.exit(3)\"", f"helper:{sys.executable} -c \"print('')\"",
                    "helper:/no/such/helper", "helper:echo $(id)"):
            with mock.patch.dict(providers.PROVIDERS, {"gw": {**src, "key_source": bad}}, clear=True), self.assertRaises(ValueError, msg=bad):
                providers.cli_config("claude-code", "@gw/m")

    def test_a_fresh_key_from_a_helper_the_cli_runs_itself_is_masked_too(self):
        d = Path(tempfile.mkdtemp(prefix="helper-"))
        (d / "n").write_text("0")
        (d / "helper.py").write_text("from pathlib import Path\np = Path(__file__).with_name('n')\ni = int(p.read_text()) + 1\n"
                                     "p.write_text(str(i))\nprint(f'fresh-key-{i}')\n")
        src = {**SOURCES["gw"], "key": "", "key_source": f"helper:{sys.executable} {d / 'helper.py'}", "slots": ["sonnet"]}
        with mock.patch.object(providers, "MASK_EVERY", 0.05), mock.patch.object(runsecrets, "VALUES", set()):
            with mock.patch.dict(providers.PROVIDERS, {"gw-mask": src}, clear=True):
                providers.cli_config("claude-code", "@gw-mask/m")
                end = time.monotonic() + 10
                while "fresh-key-3" not in runsecrets.VALUES and time.monotonic() < end:
                    time.sleep(0.05)
                self.assertTrue({"fresh-key-1", "fresh-key-2", "fresh-key-3"} <= runsecrets.VALUES, "each key the helper gave is masked")
                providers.cli_config("claude-code", "@gw-mask/m")
                self.assertEqual(sum(t.name == "mask-gw-mask" for t in threading.enumerate()), 1, "one refresher per source")
            end = time.monotonic() + 10   # the source is gone (while the refresher still wakes often): so is it
            while any(t.name == "mask-gw-mask" for t in threading.enumerate()) and time.monotonic() < end:
                time.sleep(0.05)
            self.assertFalse(any(t.name == "mask-gw-mask" for t in threading.enumerate()))

    def test_a_sandboxed_claude_call_gets_the_key_from_a_helper_the_engine_runs(self):
        """A helper run inside the sandbox would lack the network, the keychain or ~/.gnupg and its token cache."""
        from practorum.engine import cli_agent
        src = {**SOURCES["gw"], "key": "", "key_source": f"helper:{sys.executable} -c \"print('hk-boxed')\""}
        with mock.patch.dict(providers.PROVIDERS, {"gw": src}, clear=True):
            eng = CliAgentEngine(CLAUDE_CODE, model="@gw/m", sandbox=True)
            seen, real_popen = [], subprocess.Popen
            def start(argv, **kw):
                if "env" not in kw:   # the helper the engine runs
                    return real_popen(argv, **kw)
                seen.append((argv, kw["env"]))
                raise OSError("stop here")
            with mock.patch.object(cli_agent.sandboxing, "kind", lambda: "sandbox-exec"), \
                 mock.patch.object(cli_agent.sandboxing, "wrap", lambda argv, w, h=(), signin=False: ["sandbox-exec", *argv]), \
                 mock.patch.object(cli_agent.procs, "spawn", start):
                with self.assertRaises(OSError):
                    eng.execute(Feature(id="f", description="d"), ".")
                with self.assertRaises(OSError):
                    eng._run("p", ".", write=True, writable=[Path(".").resolve()])
                with self.assertRaises(OSError):
                    eng._run("p", ".", write=False)
        for argv, env in seen[:2]:
            self.assertEqual(argv[0], "sandbox-exec")
            self.assertNotIn("apiKeyHelper", " ".join(argv), "the CLI in the sandbox does not run the helper")
            self.assertEqual(env["ANTHROPIC_AUTH_TOKEN"], "hk-boxed")
            self.assertNotIn("hk-boxed", " ".join(argv))
        argv, env = seen[2]
        self.assertIn("apiKeyHelper", " ".join(argv), "outside the sandbox the CLI runs it itself, again during a long call")
        self.assertNotIn("ANTHROPIC_AUTH_TOKEN", env)

    def test_bedrock_vertex_and_azure_sources(self):
        cloud = {"bed": {"kind": "bedrock", "name": "Bedrock", "base_url": "", "region": "us-east-1", "profile": "work"},
                 "vx": {"kind": "vertex", "name": "Vertex", "base_url": "", "region": "us-east5", "project": "my-proj-1"},
                 "az": {"kind": "azure", "name": "Azure", "base_url": "https://me.openai.azure.com/openai", "api_version": "2025-04-01-preview", "key": KEY}}
        with mock.patch.dict(providers.PROVIDERS, cloud, clear=True):
            _, argv, env = providers.cli_config("claude-code", "@bed/us.anthropic.claude-x")
            self.assertEqual((argv, env["CLAUDE_CODE_USE_BEDROCK"], env["AWS_REGION"], env["AWS_PROFILE"]), ([], "1", "us-east-1", "work"))
            self.assertIsNone(env["ANTHROPIC_AUTH_TOKEN"])
            _, _, env = providers.cli_config("claude-code", "@vx/claude-x")
            self.assertEqual((env["CLAUDE_CODE_USE_VERTEX"], env["CLOUD_ML_REGION"], env["ANTHROPIC_VERTEX_PROJECT_ID"]), ("1", "us-east5", "my-proj-1"))
            _, argv, env = providers.cli_config("codex", "@az/gpt-x")
            self.assertIn('model_providers.practorum.query_params={"api-version"="2025-04-01-preview"}', argv)
            self.assertIn('model_providers.practorum.base_url="https://me.openai.azure.com/openai"', argv)
            self.assertEqual(env, {providers.KEY_VAR: KEY})
            with self.assertRaises(ValueError):
                providers.cli_config("codex", "@bed/x")
        bad = {"bed": {**cloud["bed"], "region": "us-east-1\nX=1"}}
        with mock.patch.dict(providers.PROVIDERS, bad, clear=True), self.assertRaises(ValueError):
            providers.cli_config("claude-code", "@bed/x")
        eng = _engine(CLAUDE_CODE, "@gw/m")
        with mock.patch.dict(providers.PROVIDERS, cloud, clear=True):
            self.assertEqual(CliAgentEngine(CLAUDE_CODE, model="@bed/x").model_hosts(), ["bedrock-runtime.us-east-1.amazonaws.com:443"])
            self.assertIn("us-east5-aiplatform.googleapis.com:443", CliAgentEngine(CLAUDE_CODE, model="@vx/x").model_hosts())
        self.assertEqual(eng.model_hosts(), ["gw.example.test:443"])

    def test_plain_models_are_untouched(self):
        eng = _engine(CODEX, "gpt-5")
        self.assertEqual((eng.model, eng.mcp_argv(), eng._env()), ("gpt-5", [], None))

    def test_unknown_or_unfit_sources_fail_at_the_first_call(self):
        for backend, model, text in ((CODEX, "@gone/m", "not set up"), (CODEX, "@gw/m", "does not work with the codex"),
                                     (CLAUDE_CODE, "@router/m", "does not work with the claude")):
            eng = _engine(backend, model)
            with self.assertRaisesRegex(RuntimeError, text):
                eng.chat("hi")


if __name__ == "__main__":
    unittest.main()
