"""The settings a company put on this computer: what they mean, where they may come from, and that no way round the app holds."""
import contextlib
import io
import json
import os
import plistlib
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock
from xml.etree import ElementTree

from practorum import automations, chat, cli, connectors, managed, providers, sandbox, wsl
from practorum.engine import get_engine
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from practorum.space import ContextSpace
from tests.test_approval import _cli
from tests.test_merge_approval import MergeCase

BRIEF = "f1 :: create alpha :: writefile alpha.txt = alpha\n"
IN_WSL = managed._in_wsl   # the tests of the places stand in for it
SAMPLES = Path(__file__).parent.parent / "packaging" / "managed"
CASES = json.loads((Path(__file__).parent / "fixtures" / "managed-cases.json").read_text())


@contextlib.contextmanager
def company(raw: dict):
    """This computer has these settings, for this process."""
    managed.load.cache_clear()
    try:
        with mock.patch.object(managed, "_raw", lambda: raw):
            yield
    finally:
        managed.load.cache_clear()


class Meaning(unittest.TestCase):
    def test_the_cases_that_the_app_shares(self):
        for c in CASES:
            with self.subTest(c["name"]):
                self.assertEqual(managed.parse(c["raw"]), {k: c[k] for k in ("values", "problems", "unknown")})

    def test_no_text_holds_the_audit_secret(self):
        for c in CASES:
            self.assertNotIn("secret", json.dumps(managed.parse(c["raw"])["problems"]))

    def test_every_key_has_a_value_for_when_it_is_wrong(self):
        got = managed.parse({k: {"no": "value"} for k in managed.CLOSED})
        self.assertEqual((got["values"], set(got["problems"])), (managed.CLOSED, set(managed.CLOSED)))

    def test_the_samples_for_administrators_are_right_and_have_every_key(self):
        for raw in (json.loads((SAMPLES / "managed.json").read_text()), plistlib.loads((SAMPLES / "practorum.mobileconfig").read_bytes())["PayloadContent"][0]):
            m = managed.parse({k: v for k, v in raw.items() if not k.startswith("Payload")})
            self.assertEqual((set(m["values"]), m["problems"], m["unknown"]), (set(managed.CLOSED), {}, []))
        ns = {"p": "http://schemas.microsoft.com/GroupPolicy/2006/07/PolicyDefinitions"}
        admx, adml = (ElementTree.parse(SAMPLES / f).getroot() for f in ("Practorum.admx", "en-US/Practorum.adml"))
        policies = admx.findall(".//p:policy", ns)
        self.assertEqual({p.get(k) for p in policies for k in ("key", "class")}, {r"Software\Policies\Practorum", "Machine"})
        named = [e.get("valueName") for p in policies for e in p.iter() if e.get("valueName")]
        self.assertEqual(sorted(named), sorted(managed.CLOSED))
        for kind in ("string", "presentation"):   # every text and form that the ADMX names is in the ADML
            asked = set(re.findall(rf"\$\({kind}\.(\w+)\)", (SAMPLES / "Practorum.admx").read_text()))
            self.assertEqual(asked, {e.get("id") for e in adml.findall(f".//p:{kind}", ns)})
        fields = {e.get("id") for e in admx.findall(".//p:elements/*", ns)}
        self.assertEqual(fields, {e.get("refId") for e in adml.iter() if e.get("refId")})

    def test_the_stricter_level_counts_and_full_is_only_a_level_of_codex(self):
        m = managed.Managed({"HighestAccessLevel": "high"})
        self.assertEqual([m.level(x, "codex") for x in managed.LEVELS], ["off", "low", "medium", "high", "high"])
        self.assertEqual([managed.Managed({"HighestAccessLevel": h}).level(own, "claude-code") for h in ("off", "high") for own in ("full", "odd")], ["off"] * 4,
                         "a level the agent does not have: it must not become high")
        self.assertEqual(managed.Managed().level("full", "codex"), "full")
        self.assertEqual(managed.Managed({"HighestAccessLevel": "low"}).level("high", "grok"), "low")


class Source(unittest.TestCase):
    """The files belong to the user who runs the tests, so that user stands in for root here."""

    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.dir = Path(os.path.realpath(d.name)) / "practorum"
        self.dir.mkdir(mode=0o755)
        self.file = self.dir / "managed.json"
        for p in (mock.patch.object(managed, "ROOT", os.getuid()), mock.patch.object(managed, "LINUX", self.file),
                  mock.patch.object(managed, "MAC", self.dir / managed.MAC.name), mock.patch.object(sys, "platform", "linux"),
                  mock.patch.object(managed, "_in_wsl", lambda: False)):
            p.start()
            self.addCleanup(p.stop)
        managed.load.cache_clear()
        self.addCleanup(managed.load.cache_clear)

    def write(self, text='{"HighestAccessLevel": "low"}', mode=0o644):
        self.file.write_text(text)
        self.file.chmod(mode)

    def damaged(self, says: str):
        managed.load.cache_clear()
        m = managed.load()
        self.assertEqual(m.values, managed.CLOSED)
        self.assertIn(says, m.problems["AllowedAgents"])

    def test_no_file_sets_nothing_and_a_good_one_counts(self):
        self.assertEqual(managed.load(), managed.Managed())
        self.write()
        self.assertEqual(managed.load(), managed.Managed(), "a process reads once: a run keeps its limits")
        managed.load.cache_clear()
        self.assertEqual(managed.load().values, {"HighestAccessLevel": "low"})

    def test_a_file_that_somebody_else_can_write_closes_everything(self):
        self.write(mode=0o666)
        self.damaged("only root may write it")
        self.write()
        self.dir.chmod(0o777)
        self.damaged("only root may write it")
        self.dir.chmod(0o755)
        with mock.patch.object(managed, "ROOT", os.getuid() + 1):
            self.damaged("must belong to root")

    def test_a_link_a_big_one_and_a_broken_one_close_everything(self):
        other = self.dir / "other.json"
        other.write_text("{}")
        self.file.symlink_to(other)
        self.damaged("is a link")
        self.file.unlink()
        self.write(" " * managed.MAX + "{}")
        self.damaged("is larger than 64 KB")
        for text in ("{", "[]", '\ufeff{}'):
            self.write(text)
            self.damaged("is damaged")
        self.file.unlink()
        other.unlink()
        self.dir.rmdir()
        self.dir.symlink_to(Path(tempfile.gettempdir()))
        self.damaged("is a link")

    @unittest.skipIf(os.getuid() == 0, "root reads everything")
    def test_a_file_that_cannot_be_read_closes_everything(self):
        self.write(mode=0o200)
        self.damaged("cannot be read")

    def test_mac_takes_the_profile_of_the_computer_and_none_of_a_user(self):
        import pwd
        mine = self.dir / pwd.getpwuid(os.getuid()).pw_name
        mine.mkdir(mode=0o755)
        (mine / managed.MAC.name).write_bytes(plistlib.dumps({"HighestAccessLevel": "full"}))
        with mock.patch.object(sys, "platform", "darwin"):
            self.assertEqual(managed.load().values, {})
            managed.MAC.write_bytes(plistlib.dumps({"HighestAccessLevel": "medium", "DisableUpdates": True, "PayloadUUID": "x"}, fmt=plistlib.FMT_BINARY))
            managed.load.cache_clear()
            self.assertEqual((managed.load().values, managed.load().unknown), ({"HighestAccessLevel": "medium", "DisableUpdates": True}, []))
            managed.MAC.write_bytes(b"no plist")
            self.damaged("is damaged")

    def test_wsl_asks_windows_then_the_app_then_the_file(self):
        self.write('{"HighestAccessLevel": "high"}')
        handed = {"MANAGED": {"raw": {"HighestAccessLevel": "medium"}}}
        level = lambda: (managed.load.cache_clear(), managed.load().values["HighestAccessLevel"])[1]
        reg = self.dir / "reg.exe"
        with mock.patch.object(managed, "REG", str(reg)), mock.patch.dict(wsl.HANDED, handed):
            self.assertEqual(level(), "high", "outside WSL the file of root comes first")
            with mock.patch.object(managed, "_in_wsl", lambda: True):
                self.assertEqual(level(), "medium")
                reg.write_text("#!/bin/sh\nprintf '\\r\\nHKEY_LOCAL_MACHINE\\\\Software\\\\Policies\\\\Practorum\\r\\n"   # to both questions
                               "    HighestAccessLevel    REG_SZ    low\\r\\n    DisableUpdates    REG_DWORD    0x1\\r\\n"
                               "    AllowedAgents    REG_MULTI_SZ    codex\\\\0grok\\r\\n    AuditHeader    REG_SZ    A: b  c\\r\\n"
                               "    AuditAddress    REG_SZ    https://a.example.com\\r\\n    Odd    REG_BINARY    00\\r\\n    CompanyDomain    REG_SZ    \\r\\n\\r\\n'\n")
                reg.chmod(0o755)
                self.assertEqual(level(), "low")
                self.assertEqual(managed.load().values, {"HighestAccessLevel": "low", "DisableUpdates": True, "AllowedAgents": ["codex", "grok"],
                                                         "AuditHeader": "A: b  c", "AuditAddress": "https://a.example.com", "CompanyDomain": None})
                self.assertEqual(managed.load().unknown, ["Odd"])
                reg.write_text("#!/bin/sh\necho 'ERROR: not found' >&2\nexit 1\n")
                self.assertEqual(level(), "medium")
                wsl.HANDED["MANAGED"] = {"damaged": "the registry cannot be read"}
                self.damaged("the registry cannot be read")
                wsl.HANDED["MANAGED"] = {"raw": {}}
                self.assertEqual(level(), "high")

    def test_a_wrong_way_to_windows_hides_no_policy_and_no_policy_costs_one_question(self):
        reg, said, ways = self.dir / "reg.exe", self.dir / "said", self.dir / "WSL"
        ways.mkdir()
        (ways / "7_interop").touch()
        asks = lambda: (managed.load.cache_clear(), managed.load().values, said.read_text().split("\n")[:-1], said.unlink())[1:3]   # noqa: E731
        script = ("#!/bin/sh\necho \"$2 $WSL_INTEROP\" >> '%s'\n[ \"$WSL_INTEROP\" = '%s' ] || { echo 'WSL ERROR' >&2; exit 1; }\n"
                  "printf 'HKEY_LOCAL_MACHINE\\\\Software\\\\Policies\\\\%s\\r\\n    DisableUpdates    REG_DWORD    0x1\\r\\n'\n")
        good, top = str(ways / "7_interop"), r"HKLM\Software\Policies"
        with mock.patch.object(managed, "REG", str(reg)), mock.patch.object(managed, "_in_wsl", lambda: True), \
                mock.patch.object(managed, "WSL_SIGNS", (str(ways),)), mock.patch.dict(os.environ, {"WSL_INTEROP": "/old"}):
            reg.write_text(script % (said, good, "Practorum"))
            reg.chmod(0o755)
            self.assertEqual(asks(), ({"DisableUpdates": True}, [f"{top} /old", f"{top} {good}", rf"{top}\Practorum {good}"]))
            os.environ["WSL_INTEROP"] = good
            reg.write_text(script % (said, good, "Practorum Two"))
            self.assertEqual(asks(), ({}, [f"{top} {good}"]))
            # they are there and cannot be read: closed, unless the app handed them over
            reg.write_text("#!/bin/sh\ncase $2 in *Practorum) exit 1;; esac\nprintf 'HKEY_LOCAL_MACHINE\\\\Software\\\\Policies\\\\Practorum\\r\\n'\n")
            self.damaged("are there and cannot be read")
            with mock.patch.dict(wsl.HANDED, {"MANAGED": {"raw": {"HighestAccessLevel": "low"}}}):
                managed.load.cache_clear()
                self.assertEqual(managed.load().values, {"HighestAccessLevel": "low"})

    def test_a_reg_exe_outside_wsl_is_not_asked(self):
        self.write('{"HighestAccessLevel": "low"}')
        reg = self.dir / "reg.exe"
        reg.write_text("#!/bin/sh\nprintf 'HKEY_LOCAL_MACHINE\\\\Software\\\\Policies\\\\Practorum\\r\\n    HighestAccessLevel    REG_SZ    full\\r\\n'\n")
        reg.chmod(0o755)
        with mock.patch.object(managed, "REG", str(reg)):
            managed.load.cache_clear()
            self.assertEqual(managed.load().values["HighestAccessLevel"], "low")
            with mock.patch.object(managed, "_in_wsl", lambda: True):
                managed.load.cache_clear()
                self.assertEqual(managed.load().values["HighestAccessLevel"], "full", "this reg.exe does answer")

    def test_what_the_app_set_but_could_not_hand_over_stops_the_engine(self):
        with mock.patch.dict(os.environ, {"PRACTORUM_MANAGED_SET": "1"}), mock.patch.object(managed, "REG", str(self.dir / "none")), \
                mock.patch.object(managed, "_in_wsl", lambda: True), mock.patch.dict(wsl.HANDED, wsl._take_handed()):
            self.assertNotIn("PRACTORUM_MANAGED_SET", os.environ)
            self.damaged("did not reach the engine")

    def test_what_was_handed_over_counts_where_nothing_shows_that_this_is_wsl(self):
        with mock.patch.object(managed, "REG", str(self.dir / "none")), mock.patch.dict(wsl.HANDED, {"MANAGED": {"raw": {"HighestAccessLevel": "low"}}}):
            self.assertEqual(managed.load().values, {"HighestAccessLevel": "low"})
            wsl.HANDED["MANAGED"] = wsl.LOST
            self.damaged("did not reach the engine")
            self.write()
            self.damaged("did not reach the engine")

    def test_a_kernel_of_ones_own_is_still_wsl(self):
        sign = self.dir / "WSLInterop"
        with mock.patch.object(managed, "WSL_SIGNS", (str(sign),)), mock.patch.object(Path, "read_text", return_value="6.6.1-mine"):
            self.assertFalse(IN_WSL())
            sign.touch()
            self.assertTrue(IN_WSL())


class HandedOn(MergeCase):
    """An engine that this one starts may not be able to ask Windows: it gets what the app handed over, and in no environment."""
    RAW = {"raw": {"HighestAccessLevel": "low", "AuditAddress": "https://a.example.com", "AuditHeader": "A: secret"}}

    def test_a_child_has_the_same_limits_or_none_at_all_runs(self):
        child = "import json, os; from practorum import managed, wsl; print(json.dumps([wsl.HANDED.get('MANAGED'), 'PRACTORUM_MANAGED_FD' in os.environ]))"
        def start(env, fds):
            return json.loads(subprocess.run([sys.executable, "-c", child], env={**os.environ, **env}, pass_fds=fds, capture_output=True, text=True,
                                             cwd=Path(__file__).parent.parent, check=True).stdout)
        with mock.patch.dict(wsl.HANDED, {"MANAGED": self.RAW}), managed.given() as (env, fds):
            self.assertNotIn("secret", json.dumps(env))
            self.assertEqual(start(env, fds), [self.RAW, False])
            self.assertEqual(start(env, ()), [wsl.LOST, False])
        with managed.given() as got:
            self.assertEqual(got, ({}, ()))

    def test_every_engine_that_this_one_starts_gets_them(self):
        got, real_popen, real_run = [], subprocess.Popen, subprocess.run
        def seen(real):
            def start(argv, *a, **kw):
                if "-m" not in argv or not argv[argv.index("-m") + 1].startswith("practorum."):
                    return real(argv, *a, **kw)
                fd = int(kw["env"].get("PRACTORUM_MANAGED_FD", -1))
                got.append(fd in kw.get("pass_fds", ()) and json.loads(os.pread(fd, 9999, 0)))
                raise OSError("stop here")
            return start
        log, space = self.space.parent / "log", str(self.space)
        (self.space.parent / "brief.txt").write_text(BRIEF)
        entry = {"repo": str(self.repo), "engine": "fake", "brief_file": "b", "input": "x"}
        starts = {"a webhook": lambda: automations._spawn_fire("n", "x", self.space.parent),
                  "QA": lambda: automations._qa_in(entry, log, space, 7, self.repo, self.repo, {}, "/"),
                  "outside input": lambda: automations._run_brief({**entry, "outside": True}, log, space, self.space.parent),
                  "a brief": lambda: automations._run_brief({**entry, "outside": False}, log, space, self.space.parent),
                  "compare": lambda: cli.main(["compare", "--repo", str(self.repo), "--brief", str(self.space.parent / "brief.txt"), "--a", "fake", "--b", "fake:m"])}
        with mock.patch.dict(wsl.HANDED, {"MANAGED": self.RAW}), mock.patch.object(subprocess, "Popen", side_effect=seen(real_popen)), \
                mock.patch.object(subprocess, "run", side_effect=seen(real_run)), mock.patch.object(automations, "_gh"), \
                mock.patch.object(automations, "agent_config_changes", return_value=[]), contextlib.redirect_stderr(io.StringIO()):
            for name, start in starts.items():
                with self.subTest(name):
                    got.clear()
                    with contextlib.suppress(OSError):
                        start()
                    self.assertEqual(got[:1], [self.RAW])


class Agents(unittest.TestCase):
    def test_only_an_allowed_agent_is_ever_made(self):
        with company({"AllowedAgents": ["codex"]}):
            self.assertEqual(get_engine("codex").name, "codex")
            for name in ("claude-code", "grok"):
                with self.assertRaisesRegex(ValueError, f"does not allow the agent {name} on this computer; it allows codex"):
                    get_engine(name)
        with company({"AllowedAgents": "codex"}), self.assertRaisesRegex(ValueError, "The setting AllowedAgents is wrong"):
            get_engine("codex")

    def test_a_chat_says_so_and_ends(self):
        with tempfile.TemporaryDirectory() as d, company({"AllowedAgents": ["codex"]}):
            store = chat.ChatStore(d)
            cid = store.new(engine="claude-code", cwd=d)
            with self.assertRaises(ValueError):
                chat.chat_turn(store, cid, "hi", lambda: get_engine("claude-code"))
            events = [(r["event"], r.get("text", "")) for r in chat._records(store._dir(cid) / "messages.jsonl")]
            self.assertTrue(any(e == "error" and "does not allow" in t for e, t in events), events)
            self.assertEqual(events[-1][0], "turn_done")

    def test_no_automation_is_saved_for_another_agent(self):
        with tempfile.TemporaryDirectory() as d, company({"AllowedAgents": ["codex"]}):
            with self.assertRaisesRegex(ValueError, "does not allow the agent grok"):
                automations.install_automation("cron", d, "x", "grok", "a", schedule={"hour": 1}, home=d, activate=False)
            self.assertEqual(os.listdir(d), [])


class Level(unittest.TestCase):
    def argv(self, name: str, autonomy: str, raw: dict) -> list:
        """What the agent program is started with, for a chat turn at `autonomy`."""
        with company(raw):
            engine = get_engine(name)
            with mock.patch.object(type(engine), "_stream", return_value=("ok", "abcdef012345")) as stream:
                engine.chat("hi", autonomy=autonomy)
            return stream.call_args[0][0]

    def test_a_chat_never_runs_above_the_highest_level(self):
        mode = lambda *a: (x := self.argv("claude-code", *a))[x.index("--permission-mode") + 1]
        self.assertEqual(mode("high", {}), "bypassPermissions")
        self.assertNotEqual(mode("high", {"HighestAccessLevel": "medium"}), "bypassPermissions")
        self.assertEqual(mode("high", {"HighestAccessLevel": "nonsense"}), "plan")
        self.assertEqual(mode("full", {"HighestAccessLevel": "high"}), "plan")
        self.assertIn("danger-full-access", self.argv("codex", "full", {}))
        self.assertNotIn("danger-full-access", self.argv("codex", "full", {"HighestAccessLevel": "high"}))
        self.assertIn("read-only", self.argv("codex", "full", {"HighestAccessLevel": "off"}))

    def test_a_chat_of_grok_too(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PRACTORUM_STATE": d}), \
                mock.patch.object(sandbox, "kind", lambda: "seatbelt"), mock.patch.object(sandbox, "wrap", lambda argv, *a, **k: argv):
            self.assertIn("bypassPermissions", self.argv("grok", "high", {}))
            self.assertIn("dontAsk", self.argv("grok", "high", {"HighestAccessLevel": "off"}))

    def test_the_tools_of_a_turn_go_by_the_same_level(self):
        """Computer use and the browser are given before the engine starts."""
        class Spy(FakeEngine):
            name, seen = "claude-code", None

            def chat(self, message, **kw):
                self.seen = kw["autonomy"]
                return "ok", "s"
        for raw, want in (({}, "high"), ({"HighestAccessLevel": "low"}, "low")):
            with tempfile.TemporaryDirectory() as d, company(raw), mock.patch.object(chat, "_point_browser", return_value="") as browser:
                store, spy = chat.ChatStore(d), Spy()
                chat.chat_turn(store, store.new(engine="claude-code", cwd=d), "hi", spy, autonomy="high")
                self.assertEqual((spy.seen, browser.call_args[0][4]), (want, want))

    def test_no_engine_writes_without_a_level_or_a_sandbox_for_it(self):
        feature = mock.Mock(id="f", spec={}, checks=[], description="d", deps=[])
        for raw, kind, says in (({"HighestAccessLevel": "low"}, "seatbelt", "a run needs medium"), ({"HighestAccessLevel": "medium"}, "", "only in a sandbox")):
            with company(raw), mock.patch.object(sandbox, "kind", lambda: kind):
                engine = get_engine("claude-code", sandbox=True)
                with self.assertRaisesRegex(RuntimeError, says):
                    engine.execute(feature, ".")
                with self.assertRaisesRegex(RuntimeError, says):
                    engine._run("x", ".", write=True, writable=["."])
        with company({"HighestAccessLevel": "low"}):
            for call in (lambda e: e.execute(feature, "."), lambda e: e._run("x", ".", write=True)):
                with self.assertRaisesRegex(RuntimeError, "a run needs medium"):
                    call(get_engine("grok"))


class Runs(MergeCase):
    def run_it(self, raw: dict, **kw):
        with company(raw):
            p = Practorum(self.repo, FakeEngine(), space_root=self.space, **kw)
            return p, p.run(BRIEF)

    def test_a_run_needs_medium(self):
        _, rep = self.run_it({"HighestAccessLevel": "low"})
        self.assertEqual(rep.status, "failed")
        self.assertIn("the highest access level your organization allows is low", rep.reason)
        self.assertNotIn("plan", [r.get("event") for r in ContextSpace(self.space).all_records()])

    def test_the_sandbox_cannot_be_turned_off_below_high(self):
        with mock.patch("practorum.sandbox.kind", return_value=""):
            p, rep = self.run_it({"HighestAccessLevel": "medium"}, sandbox=False)
            self.assertTrue(p.sandbox)
            self.assertIn("only in a sandbox", rep.reason)
        self.assertFalse(Practorum(self.repo, FakeEngine(), space_root=self.space, sandbox=False).sandbox)


class Sandboxed(unittest.TestCase):
    def test_no_containers_where_the_sandbox_is_the_limit(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PRACTORUM_STATE": d}):
            (Path(d) / "sandbox.json").write_text('{"docker": true}')
            for raw, docker in (({}, True), ({"HighestAccessLevel": "high"}, True), ({"HighestAccessLevel": "medium"}, False)):
                with company(raw):
                    self.assertIs(sandbox.settings()["docker"], docker)


class Sources(unittest.TestCase):
    def test_model_sources_are_refused_and_no_variable_brings_one_back(self):
        source = {"mine": {"kind": "anthropic", "name": "Mine", "base_url": "https://m.example.com"}}
        with mock.patch.dict(providers.PROVIDERS, source), mock.patch.dict(os.environ, {"ANTHROPIC_BASE_URL": "https://m.example.com", "OPENAI_BASE_URL": "x"}):
            get_engine("claude-code", model="@mine/m")
            self.assertIn("ANTHROPIC_BASE_URL", os.environ)
            with company({"DisableModelSources": True}):
                with self.assertRaisesRegex(ValueError, "turned model sources off"):
                    providers.cli_config("claude-code", "@mine/m")
                with self.assertRaisesRegex(RuntimeError, "turned model sources off"):
                    get_engine("claude-code", model="@mine/m").chat("hi")
                self.assertFalse({"ANTHROPIC_BASE_URL", "OPENAI_BASE_URL"} & set(os.environ))

    def test_no_variable_that_moves_an_agent_to_another_service_stays(self):
        moves = dict.fromkeys((
            "CLAUDE_CODE_USE_MANTLE", "ANTHROPIC_BEDROCK_MANTLE_BASE_URL", "CLAUDE_CODE_USE_ANTHROPIC_AWS", "ANTHROPIC_AWS_BASE_URL", "CLAUDE_CODE_USE_GATEWAY",
            "CLAUDE_CODE_API_BASE_URL", "ANTHROPIC_UNIX_SOCKET", "CLAUDE_CODE_RUNNER_MODEL_SOCKET", "ANTHROPIC_FOUNDRY_RESOURCE",
            "CODEX_APP_SERVER_CHATGPT_BASE_URL", "XAI_API_BASE_URL", "GROK_CLI_BASE_URL", "GROK_CLI_CHAT_PROXY_BASE_URL", "GROK_MODELS_BASE_URL"), "x")
        with mock.patch.dict(os.environ, moves):
            with company({"DisableModelSources": True}):
                for name in managed.AGENTS:
                    get_engine(name)
            self.assertEqual(set(moves) & set(os.environ), set())

    def test_connectors_reach_no_agent(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.object(connectors, "LEFT_OUT", []):
            f = Path(d) / "mcp.json"
            f.write_text(json.dumps({"mcpServers": {"x": {"command": "x"}}}))
            with company({"DisableConnectors": True}):
                for name in managed.AGENTS:
                    engine = get_engine(name, mcp_config=str(f))
                    self.assertIsNone(engine.mcp_config)
                    self.assertEqual(engine.left_out, [managed.NO_CONNECTORS])
                self.assertIn("--strict-mcp-config", get_engine("claude-code")._argv(lambda m: ["claude", "-p"]))
            self.assertNotIn("--strict-mcp-config", get_engine("claude-code")._argv(lambda m: ["claude", "-p"]))


class CommandLine(MergeCase):
    def test_a_run_and_a_resume_are_refused_with_one_clear_line(self):
        brief = Path(self.space).parent / "brief.txt"
        brief.write_text(BRIEF)
        with company({"AllowedAgents": ["codex"]}):
            for args in (("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "claude-code", "--out", str(self.space)),
                         ("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "codex", "--validator-engine", "grok", "--out", str(self.space)),
                         ("resume", "--repo", str(self.repo), "--space", str(self.space), "--engine", "claude-code")):
                code, _, err = _cli(*args)
                self.assertEqual(code, 2, args)
                self.assertIn("your organization does not allow the agent", err)

    def test_the_readiness_check_keeps_the_sandbox_too(self):
        for raw, boxed in (({}, False), ({"HighestAccessLevel": "medium"}, True)):
            with company(raw), mock.patch("practorum.readiness.check", return_value=[]) as check:
                _cli("readiness", "--repo", str(self.repo), "--no-sandbox")
            self.assertEqual(check.call_args[0][5], boxed)

    def test_a_run_that_waits_goes_on_only_with_an_allowed_agent(self):
        """Approve reads the agents that the run was saved with."""
        saved = {"repo": str(self.repo), "engine": "claude-code", "sandbox": False}
        with company({"AllowedAgents": ["codex"]}), self.assertRaisesRegex(ValueError, "does not allow the agent claude-code"):
            cli._engines(saved)


if __name__ == "__main__":
    unittest.main()
