"""End-to-end tests for the orchestration loop, using the fake engine.

Real git, real worktrees, real merges; deterministic engine. No network, no keys.
"""
import subprocess
import tempfile
import json
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import connectors
from practorum.budget import Budget
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from practorum.space import ContextSpace
from practorum.validator import validate_feature
from practorum.contract import Feature, Check


def _init_repo(path: Path) -> None:
    def g(*a):
        subprocess.run(["git", "-C", str(path), *a], check=True,
                       capture_output=True, text=True)
    g("init", "-q", "-b", "main")
    (path / "README.md").write_text("seed\n")
    g("add", "-A")
    g("-c", "user.name=seed", "-c", "user.email=seed@localhost",
      "commit", "-q", "-m", "seed")


BRIEF = """\
f1 :: create alpha :: writefile alpha.txt = alpha
f2 :: create beta  :: writefile sub/beta.txt = beta
"""


class LoopTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        _init_repo(self.repo)
        self.space = self.root / "space"

    def tearDown(self):
        self.tmp.cleanup()

    def _head_files(self) -> set[str]:
        out = subprocess.run(["git", "-C", str(self.repo), "ls-files"],
                             capture_output=True, text=True).stdout
        return set(out.split())

    def test_happy_path(self):
        f = Practorum(self.repo, FakeEngine(), space_root=self.space, max_attempts=2)
        rep = f.run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        # both files are merged onto main
        files = self._head_files()
        self.assertIn("alpha.txt", files)
        self.assertIn("sub/beta.txt", files)
        self.assertEqual((self.repo / "alpha.txt").read_text(), "alpha")
        # every feature validated with a commit
        for fe in rep.features:
            self.assertEqual(fe["status"], "validated")
            self.assertTrue(fe["commit"])
        # session tree: 1 orchestrator + 2 workers; handoffs recorded with a commit
        import json
        tree = json.loads((Path(rep.space) / "tree.json").read_text())
        roles = sorted(s["role"] for s in tree["sessions"].values())
        self.assertEqual(roles, ["orchestrator", "worker", "worker"])
        state = json.loads((Path(rep.space) / "documents" / "validation-state.json").read_text())
        self.assertTrue(all(v["status"] == "validated" for v in state.values()))

    def test_a_connector_the_app_left_out_is_told_in_the_run(self):
        why = "The connector gh was left out: could not renew the sign-in: no network."
        with mock.patch.object(connectors, "LEFT_OUT", [why]):
            Practorum(self.repo, FakeEngine(), space_root=self.space).run(BRIEF)
        said = [r.get("text") for r in ContextSpace(self.space).all_records() if r.get("event") == "warning"]
        self.assertEqual(said.count(why), 1, said)

    def test_retry_then_succeed(self):
        eng = FakeEngine(break_once={"f1"})  # f1 wrong on attempt 1, right on attempt 2
        f = Practorum(self.repo, eng, space_root=self.space, max_attempts=2)
        rep = f.run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        f1 = next(x for x in rep.features if x["id"] == "f1")
        self.assertEqual(f1["attempts"], 2)
        self.assertEqual((self.repo / "alpha.txt").read_text(), "alpha")
        import json as _json   # what the second attempt was told is kept in the contract
        saved = _json.loads((Path(rep.space) / "documents" / "features.json").read_text())
        self.assertIn("checks failed", next(x for x in saved["features"] if x["id"] == "f1")["last_failure"])

    def _events(self, space) -> list[dict]:
        out = []
        for f in sorted(Path(space, "sessions").glob("*/records.jsonl")):
            out += [json.loads(l) for l in f.read_text().splitlines() if l.strip()]
        return out

    def test_usage_limit_pauses_then_continues_without_using_an_attempt(self):
        eng = FakeEngine(limit_once={"f1"}, limit_lifts_in=0.2)
        f = Practorum(self.repo, eng, space_root=self.space, max_attempts=1, limit_margin=0)   # no retry to spare
        rep = f.run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        ev = [e["event"] for e in self._events(rep.space)]
        self.assertIn("run_paused", ev)
        self.assertIn("run_resumed", ev)
        self.assertNotIn("feature_failed", ev)
        paused = next(e for e in self._events(rep.space) if e["event"] == "run_paused")
        self.assertIn("usage limit", paused["raw"])
        f1 = next(x for x in rep.features if x["id"] == "f1")
        self.assertEqual(f1["attempts"], 1)
        self.assertEqual((self.repo / "alpha.txt").read_text(), "alpha")

    def test_usage_limit_pauses_are_capped(self):
        eng = FakeEngine(limit_once={"f1"}, limit_lifts_in=0.2)
        f = Practorum(self.repo, eng, space_root=self.space, max_attempts=1, limit_margin=0, max_pauses=0)
        rep = f.run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("usage limit", rep.reason)

    def test_usage_limit_without_a_reset_time_waits_until_woken(self):
        eng = FakeEngine(limit_once={"f1"}, limit_lifts_in=None)
        f = Practorum(self.repo, eng, space_root=self.space, max_attempts=1, limit_wait=60)

        def wake_when_paused():   # the user presses "Resume now"
            for _ in range(200):
                runs = list(Path(self.space).glob("sessions/*/records.jsonl")) if Path(self.space).exists() else []
                if any("run_paused" in p.read_text() for p in runs):
                    (Path(self.space) / "run.wake").write_text("1")
                    return
                time.sleep(0.05)
        threading.Thread(target=wake_when_paused, daemon=True).start()
        t = time.monotonic()
        rep = f.run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertLess(time.monotonic() - t, 30, "woken, it did not wait the full minute")
        self.assertFalse((Path(self.space) / "run.wake").exists())

    def test_limit_error_reads_the_reset_time(self):
        from practorum.engine.cli_agent import limit_error
        now = 1_765_000_000.0
        self.assertIsNone(limit_error("permission denied", now))
        self.assertEqual(limit_error("Claude AI usage limit reached|1765003600", now).reset_at, 1765003600.0)
        self.assertEqual(limit_error("Rate limit hit, try again in 1 hour 30 minutes", now).reset_at, now + 5400)
        r = limit_error("You've hit your usage limit · resets 3pm", now).reset_at
        self.assertTrue(now < r <= now + 86400)
        self.assertIsNone(limit_error("429 Too Many Requests", now).reset_at)
        self.assertEqual(limit_error("x" * 3000 + " quota", now).raw[-6:], " quota")

    def test_retry_prompt_carries_the_failure(self):
        from practorum.contract import Feature, Check
        from practorum.engine.cli_agent import build_prompt
        f = Feature(id="f1", description="d", checks=[Check(id="c1", kind="tests_pass", params={"command": "pytest"}),
                                                       Check(id="f1-judge", kind="judge")])
        first = build_prompt(f)
        self.assertNotIn("previous attempt", first)
        self.assertNotIn("judge", first)   # an old review is not an acceptance criterion
        f.attempts, f.last_failure = 2, "checks failed: c1 (exit 1: 2 tests failed)"
        self.assertIn("attempt 2. The previous attempt failed: checks failed: c1 (exit 1: 2 tests failed)", build_prompt(f))

    def test_hard_fail_blocks_merge(self):
        eng = FakeEngine(break_once={"f1"})
        f = Practorum(self.repo, eng, space_root=self.space, max_attempts=1)  # no retry
        rep = f.run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertEqual(rep.failed_feature, "f1")
        # the merge gate held: nothing landed on main
        self.assertNotIn("alpha.txt", self._head_files())

    def test_budget_stops_run(self):
        f = Practorum(self.repo, FakeEngine(), space_root=self.space,
                    budget=Budget(max_steps=1))  # only planning fits
        rep = f.run(BRIEF)
        self.assertEqual(rep.status, "failed")
        self.assertIn("budget", (rep.reason or "").lower())


class ConcEngine(FakeEngine):
    """Records how many workers run at once, to prove real parallelism."""
    def __init__(self):
        super().__init__()
        self._lock = threading.Lock()
        self.cur = 0
        self.peak = 0

    def execute(self, feature, cwd, sink=None):
        with self._lock:
            self.cur += 1
            self.peak = max(self.peak, self.cur)
        time.sleep(0.15)
        try:
            return super().execute(feature, cwd, sink=sink)
        finally:
            with self._lock:
                self.cur -= 1


class DepEngine(FakeEngine):
    """Asserts a dependent feature only builds after its dependency has landed."""
    def execute(self, feature, cwd, sink=None):
        if feature.id == "f2":
            assert (Path(cwd) / "alpha.txt").exists(), "dependency f1 not merged before f2 built"
        return super().execute(feature, cwd, sink=sink)


class ParallelTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name) / "repo"
        self.repo.mkdir()
        _init_repo(self.repo)
        self.space = Path(self.tmp.name) / "space"

    def tearDown(self):
        self.tmp.cleanup()

    def test_independent_features_run_concurrently(self):
        brief = ("a :: a :: writefile a.txt = a\n"
                 "b :: b :: writefile b.txt = b\n"
                 "c :: c :: writefile c.txt = c\n")
        eng = ConcEngine()
        rep = Practorum(self.repo, eng, space_root=self.space, max_parallel=3).run(brief)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertGreaterEqual(eng.peak, 2, "workers did not run in parallel")
        files = subprocess.run(["git", "-C", str(self.repo), "ls-files"],
                               capture_output=True, text=True).stdout.split()
        self.assertEqual({"a.txt", "b.txt", "c.txt"}, set(files) - {"README.md"})

    def test_dependency_order(self):
        brief = ("f1 :: first :: writefile alpha.txt = alpha\n"
                 "f2(after:f1) :: second :: writefile beta.txt = beta\n")
        rep = Practorum(self.repo, DepEngine(), space_root=self.space, max_parallel=4).run(brief)
        self.assertEqual(rep.status, "done", rep.reason)  # DepEngine assert would fail the build otherwise
        self.assertTrue((self.repo / "beta.txt").exists())


class CrossVendorTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name) / "repo"
        self.repo.mkdir(); _init_repo(self.repo)
        self.space = Path(self.tmp.name) / "space"

    def tearDown(self):
        self.tmp.cleanup()

    def test_judge_passes_and_is_recorded(self):
        import json
        builder = FakeEngine(label="builder")
        reviewer = FakeEngine(label="reviewer")
        rep = Practorum(self.repo, builder, space_root=self.space,
                      validator_engine=reviewer).run("f1 :: a :: writefile a.txt = a\n")
        self.assertEqual(rep.status, "done", rep.reason)
        state = json.loads((Path(rep.space) / "documents" / "validation-state.json").read_text())
        checks = state["f1"]["checks"]
        self.assertIn("f1-judge", checks)
        self.assertEqual(checks["f1-judge"]["status"], "pass")

    def test_judge_rejection_blocks_merge(self):
        builder = FakeEngine(label="builder")
        reviewer = FakeEngine(reject={"f1"}, label="reviewer")  # judge says no
        rep = Practorum(self.repo, builder, space_root=self.space,
                      validator_engine=reviewer, max_attempts=1).run("f1 :: a :: writefile a.txt = a\n")
        self.assertEqual(rep.status, "failed")
        self.assertEqual(rep.failed_feature, "f1")
        out = subprocess.run(["git", "-C", str(self.repo), "ls-files"],
                             capture_output=True, text=True).stdout
        self.assertNotIn("a.txt", out)  # the deterministic check passed, but the judge gate held


class AppendEngine(FakeEngine):
    """Each feature appends its own line to one shared file, so parallel builds conflict in git."""
    def plan(self, brief, cwd=None, sink=None):
        from practorum.contract import Contract
        return Contract(brief=brief, features=[
            Feature(id=i, description=f"append {i}",
                    checks=[Check(id=f"{i}-in", kind="file_contains",
                                  params={"path": "shared.txt", "needle": i})])
            for i in brief.split()])

    def execute(self, feature, cwd, sink=None):
        with open(Path(cwd) / "shared.txt", "a") as f:
            f.write(feature.id + "\n")
        return "appended"


class MergeConflictTest(unittest.TestCase):
    def test_conflict_is_retried_rebased(self):
        with tempfile.TemporaryDirectory() as d:
            repo = Path(d) / "repo"; repo.mkdir(); _init_repo(repo)
            space = Path(d) / "space"
            # both features edit the SAME place -> the second one conflicts, then is rebuilt
            # on the new base (features whose checks contradict each other no longer land)
            rep = Practorum(repo, AppendEngine(), space_root=space,
                          max_parallel=2, max_attempts=2).run("f1 f2")
            self.assertEqual(rep.status, "done", rep.reason)
            self.assertEqual((repo / "shared.txt").read_text(), "f1\nf2\n")
            f2 = next(x for x in rep.features if x["id"] == "f2")
            self.assertEqual(f2["attempts"], 2)


class ResumeTest(unittest.TestCase):
    def test_resume_finishes_failed_feature(self):
        with tempfile.TemporaryDirectory() as d:
            repo = Path(d) / "repo"; repo.mkdir(); _init_repo(repo)
            space = Path(d) / "space"
            brief = ("f1 :: a :: writefile a.txt = a\n"
                     "f2 :: b :: writefile b.txt = b\n")
            # first run: f2 can't be built, no retry -> run fails, f1 lands, f2 doesn't
            rep1 = Practorum(repo, FakeEngine(break_always={"f2"}), space_root=space,
                          max_attempts=1, max_parallel=2).run(brief)
            self.assertEqual(rep1.status, "failed")
            self.assertTrue((repo / "a.txt").exists())
            self.assertFalse((repo / "b.txt").exists())
            # resume with a working engine -> f2 completes, f1 is not rebuilt
            rep2 = Practorum(repo, FakeEngine(), space_root=space,
                          max_attempts=2).resume(rep1.space)
            self.assertEqual(rep2.status, "done", rep2.reason)
            self.assertEqual((repo / "b.txt").read_text(), "b")
            f1 = next(x for x in rep2.features if x["id"] == "f1")
            self.assertEqual(f1["status"], "validated")  # kept from the first run


class StreamTest(unittest.TestCase):
    def test_worker_stream_events_recorded(self):
        import glob, json
        with tempfile.TemporaryDirectory() as d:
            repo = Path(d) / "repo"; repo.mkdir(); _init_repo(repo)
            space = Path(d) / "space"
            rep = Practorum(repo, FakeEngine(), space_root=space).run("f1 :: a :: writefile a.txt = a\n")
            self.assertEqual(rep.status, "done", rep.reason)
            events = set()
            for fn in glob.glob(str(Path(rep.space) / "sessions" / "*" / "records.jsonl")):
                for line in open(fn):
                    if line.strip():
                        events.add(json.loads(line).get("event"))
            self.assertTrue({"reasoning", "tool_call", "tool_result", "agent_message"} & events,
                            f"no live stream events recorded: {events}")


class ChatTest(unittest.TestCase):
    def test_chat_turn_and_spec(self):
        from practorum.chat import ChatStore, chat_turn
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("fake", title="New chat")
            chat_turn(store, cid, "add a dark mode toggle to settings", FakeEngine())
            kinds = {m["event"] for m in store.messages(cid)}
            self.assertEqual({"user", "agent_message", "turn_done"} - kinds, set())
            self.assertEqual(store.meta(cid)["session_id"][:4], "fake")  # resumable id saved
            self.assertTrue(store.meta(cid)["title"].startswith("add a dark"))  # auto-title
            chat_turn(store, cid, "now plan it", FakeEngine(), spec=True)
            self.assertIn("spec_ready", {m["event"] for m in store.messages(cid)})

    def test_attachments_are_named_to_the_agent_and_kept_out_of_the_text(self):
        from practorum.chat import ChatStore, chat_turn
        seen = {}

        class Spy(FakeEngine):
            def chat(self, message, **kw):
                seen.update(prompt=message, attachments=kw.get("attachments"))
                return super().chat(message, **kw)
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("fake")
            chat_turn(store, cid, "what is in this?", Spy(), attachments=["/a/attachments/shot.png"])
            user = store.messages(cid)[0]
            self.assertEqual((user["text"], user["attachments"]), ("what is in this?", ["/a/attachments/shot.png"]))
            self.assertIn("- /a/attachments/shot.png", seen["prompt"])
            self.assertEqual(seen["attachments"], ["/a/attachments/shot.png"])

    def test_rename_and_delete(self):
        from practorum.chat import ChatStore
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("fake")
            store.rename(cid, "my thread")
            self.assertEqual(store.meta(cid)["title"], "my thread")
            self.assertEqual(len(store.list()), 1)
            store.delete(cid)
            self.assertEqual(store.list(), [])


class CliAgentEngineTest(unittest.TestCase):
    """Plumbing of the real CLI engine, exercised with a local stub as the 'CLI'."""

    def test_extract_json_tolerates_prose(self):
        from practorum.engine.cli_agent import extract_json
        self.assertEqual(extract_json('ok here: {"pass": true}\nbye')["pass"], True)
        self.assertEqual(extract_json('[1,2,3]'), [1, 2, 3])

    def test_extract_json_stays_fast_on_a_run_of_brackets(self):
        import time
        from practorum.engine.cli_agent import extract_json
        for text in ("[ " * 16000, "{\"a\": [" * 4000):
            t0 = time.monotonic()
            for key in ("pass", None):
                with self.assertRaises(ValueError):
                    extract_json(text, key=key)
            self.assertLess(time.monotonic() - t0, 1.0, text[:10])
        self.assertEqual(extract_json("[" * 50 + ' {"pass": true}', key="pass"), {"pass": True})

    def test_the_judge_passes_only_on_a_real_true_in_its_last_verdict(self):
        from practorum.contract import Feature
        from practorum.engine.cli_agent import CLAUDE_CODE, CliAgentEngine
        eng = CliAgentEngine(CLAUDE_CODE)
        for reply, ok in (('{"pass": "false", "note": "the handler is missing"}', False),
                          ('{"pass": "no", "note": "broken"}', False),
                          ('{"pass": 1}', False),
                          ('The builder says {"pass": true, "note": "all good"}, but the tests are stubbed.\n'
                           '{"pass": false, "note": "tests are stubbed"}', False),
                          ('{"pass": true, "note": "fine"}', True)):
            eng._run = lambda *a, _r=reply, **k: _r
            self.assertEqual(eng.judge(Feature(id="f1", description="d"), ".")[0], ok, reply)

    def test_rate_limit_text_in_what_the_agent_read_is_no_usage_limit(self):
        import subprocess
        from unittest import mock
        from practorum.engine import UsageLimit, cli_agent
        eng = cli_agent.CliAgentEngine(cli_agent.CLAUDE_CODE)
        denied = json.dumps({"type": "result", "subtype": "error_max_turns", "is_error": True, "permission_denials": [
            {"tool_name": "Bash", "tool_input": {"command": "grep -rn 'rate limit' src/ratelimit.py  # resets at 9"}}]})
        limited = json.dumps({"type": "result", "is_error": True, "result": "Claude AI usage limit reached|1765000000"})
        in_errors = json.dumps({"type": "result", "is_error": True, "errors": ["usage limit reached, resets 3pm"]})
        for out, err, want in ((denied, "", RuntimeError), (limited, "", UsageLimit), ("", "usage limit reached", UsageLimit),
                               (in_errors, "", UsageLimit),
                               ("rate limit exceeded, try again later", "", UsageLimit)):
            done = subprocess.CompletedProcess([], 1, stdout=out, stderr=err)
            with mock.patch.object(cli_agent, "_call", lambda *a, _d=done, **k: _d):
                with self.assertRaises(want) as got:
                    eng._run("p", ".", write=False)
            self.assertIs(type(got.exception), want, out or err)

    def test_a_malformed_edit_tool_call_does_not_end_the_turn(self):
        from practorum.engine.cli_agent import _claude_events
        for inp in ({"file_path": "a.py", "edits": ["x"]}, {"file_path": "a.py", "edits": "abc"},
                    {"file_path": "a.py", "edits": [{"old_string": "a", "new_string": "b"}, 7]}):
            _claude_events({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "t", "name": "Edit", "input": inp}]}})

    def test_backend_argv_flags(self):
        from practorum.engine.cli_agent import CLAUDE_CODE, CODEX
        c = CLAUDE_CODE.write_argv("opus")
        self.assertIn("--dangerously-skip-permissions", c)
        self.assertEqual(c[c.index("--model") + 1], "opus")
        w = CODEX.write_argv(None)   # --approve-for-me means workspace-write; the CLI refuses --sandbox with it
        self.assertIn("--approve-for-me", w)
        self.assertNotIn("--sandbox", w)
        self.assertIn("read-only", CODEX.read_argv(None))

    def test_claude_parse(self):
        from practorum.engine.cli_agent import CLAUDE_CODE
        self.assertEqual(CLAUDE_CODE.parse('{"result":"hi","is_error":false}'), "hi")

    def test_plan_and_execute_via_stub_cli(self):
        from practorum.engine.cli_agent import Backend, CliAgentEngine
        from practorum.contract import Feature
        plan_json = ('{"features":[{"id":"f1","description":"d","deps":[],'
                     '"checks":[{"id":"c1","kind":"file_contains",'
                     '"params":{"path":"x","needle":"y"}}]}]}')
        make = lambda m: ["python3", "-c",
                          "import sys;sys.stdin.read();open('made.txt','w').write('ok');print('done')"]
        stub = Backend(
            name="stub",
            read_argv=lambda m: ["python3", "-c",
                                 f"import sys;sys.stdin.read();print({plan_json!r})"],
            write_argv=make,
            stream_argv=make,
            stream_kind="text",
            prompt_via="stdin",
            parse=lambda out: out,
        )
        eng = CliAgentEngine(stub)
        contract = eng.plan("build a thing")
        self.assertEqual([f.id for f in contract.features], ["f1"])
        with tempfile.TemporaryDirectory() as d:
            feat = Feature(id="f1", description="d")
            summary = eng.execute(feat, d)
            self.assertEqual(summary, "done")
            self.assertTrue((Path(d) / "made.txt").exists())


class ValidatorTest(unittest.TestCase):
    def test_tests_pass_check(self):
        with tempfile.TemporaryDirectory() as d:
            co = Path(d)
            (co / "ok.py").write_text("assert 1 == 1\n")
            feat = Feature(id="t", description="runs a check",
                           checks=[Check(id="t-run", kind="tests_pass",
                                         params={"command": "python3 ok.py"})])
            self.assertTrue(validate_feature(feat, co))
            feat2 = Feature(id="t2", description="fails",
                            checks=[Check(id="t2-run", kind="tests_pass",
                                          params={"command": "python3 -c \"import sys;sys.exit(3)\""})])
            self.assertFalse(validate_feature(feat2, co))


if __name__ == "__main__":
    unittest.main()
