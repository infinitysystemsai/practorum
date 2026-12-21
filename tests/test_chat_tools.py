"""Session tools of a chat: fork and rewind options, compact, hand-off, and the usage they report."""
import json
import os
import threading
import time
from pathlib import Path
import tempfile
import unittest
from unittest import mock

from practorum.chat import ChatStore, chat_tool, chat_turn
from practorum.engine import cli_agent
from practorum.engine.cli_agent import chat_argv
from practorum.engine.fake import FakeEngine


class Recorder(FakeEngine):
    """Remembers every chat call; replies like the fake engine."""

    def __init__(self, at="msg-1", reply=None):
        super().__init__()
        self.calls, self.at, self.reply = [], at, reply

    def chat(self, message, **kw):
        self.calls.append({"message": message, **kw})
        self.last_message_id = self.at
        if kw.get("sink"):
            kw["sink"]({"event": "usage", "input_tokens": 1, "cached_tokens": 0, "output_tokens": 2})
            kw["sink"]({"event": "agent_message", "text": "not for the thread"})
        out = super().chat(message, **{k: v for k, v in kw.items() if k != "sink"})
        return (self.reply, out[1]) if self.reply is not None else out


def events(store, cid):
    return [m["event"] for m in store.messages(cid)]


class ArgvTest(unittest.TestCase):
    def test_claude_fork_and_rewind(self):
        a = chat_argv("claude-code", None, "high", False, "s1", fork=True)
        self.assertEqual(a[a.index("--resume") + 1], "s1")
        self.assertIn("--fork-session", a)
        self.assertNotIn("--resume-session-at", a)
        b = chat_argv("claude-code", None, "high", False, "s1", resume_at="u9")
        self.assertEqual(b[b.index("--resume-session-at") + 1], "u9")
        self.assertIn("--fork-session", b)   # a rewind never cuts the original session
        self.assertNotIn("--fork-session", chat_argv("claude-code", None, "high", False, "s1"))
        self.assertNotIn("--resume", chat_argv("claude-code", None, "high", False, None, fork=True))

    def test_a_chat_with_an_agent_passes_it_to_claude(self):
        self.assertIn("--agent=reviewer", chat_argv("claude-code", None, "high", False, agent="reviewer"))
        self.assertFalse(any(x.startswith("--agent") for x in chat_argv("codex", None, "high", False, agent="reviewer")))
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            calls = []
            for meta in ({"agent": "reviewer"}, {}, {"agent": "reviewer", "untrusted": True, "cwd": d}):
                cid = store.new("claude-code")
                store.set_meta(cid, **meta)
                eng = Recorder()
                chat_turn(store, cid, "hi", eng)
                calls.append(eng.calls[0].get("agent"))
            # the CLI finds profiles in the folder and the ones above it: an untrusted chat runs as none
            self.assertEqual(calls, ["reviewer", None, None])

    def test_a_change_of_meta_is_never_written_through_a_link(self):
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(Path(d) / "chats")
            cid = store.new("claude-code")
            mine = Path(d) / "mine.txt"
            mine.write_text("mine")
            tmp = store.root / cid / f"meta.json.{os.getpid()}.{threading.get_ident()}.tmp"
            tmp.symlink_to(mine)   # an agent can guess the name
            store.set_meta(cid, title="T")
            self.assertEqual((mine.read_text(), store.meta(cid)["title"]), ("mine", "T"))
            self.assertFalse((store.root / cid / "meta.json").is_symlink() or tmp.is_symlink())

    def test_claude_chats_stream_partial_text_and_codex_does_not(self):
        self.assertIn("--include-partial-messages", chat_argv("claude-code", None, "high", False))
        self.assertNotIn("--include-partial-messages", chat_argv("codex", None, "high", False))

    def test_codex_options_come_before_resume_and_fork(self):
        a = chat_argv("codex", "m", "off", False, "t1", "low", ["/a/x.png"], fork=True)
        self.assertEqual(a[:4], ["codex", "exec", "--sandbox", "read-only"])
        self.assertEqual(a[a.index("fork") + 1], "t1")
        self.assertNotIn("resume", a)
        self.assertLess(a.index("-m"), a.index("fork"))
        self.assertEqual(a[a.index("-i"):a.index("-i") + 3], ["-i", "/a/x.png", "--json"])
        self.assertEqual(chat_argv("codex", None, "low", False, "t1")[4:6], ["resume", "t1"])


class UsageEventTest(unittest.TestCase):
    def test_a_resumed_turn_reports_its_own_cost_and_the_context(self):
        evs = cli_agent._claude_events({
            "type": "result", "total_cost_usd": 0.74,   # the whole session so far
            "model_usage_since_last_result": {"a": {"costUSD": 0.2}, "b": {"costUSD": 0.05}},
            "modelUsage": {"a": {"contextWindow": 200000}, "b": {"contextWindow": 1000000}},
            "usage": {"input_tokens": 3, "output_tokens": 9, "cache_read_input_tokens": 100,
                      "iterations": [{"input_tokens": 1, "cache_read_input_tokens": 50, "cache_creation_input_tokens": 5,
                                      "output_tokens": 4},
                                     {"input_tokens": 2, "cache_read_input_tokens": 50, "cache_creation_input_tokens": 0,
                                      "output_tokens": 5}]}})
        self.assertEqual(evs, [{"event": "usage", "input_tokens": 3, "cached_tokens": 100, "output_tokens": 9,
                                "cost_usd": 0.25, "context_tokens": 57, "context_window": 1000000}])

    def test_compaction_becomes_a_notice(self):
        evs = cli_agent._claude_events({"type": "system", "subtype": "compact_boundary",
                                        "compact_metadata": {"pre_tokens": 82488, "post_tokens": 31595}})
        self.assertEqual(evs[0]["event"], "notice")
        self.assertEqual((evs[0]["kind"], evs[0]["pre_tokens"]), ("compacted", 82488))
        self.assertIn("82K to 31K", evs[0]["text"])


    def test_thinking_carries_its_duration(self):
        ev = cli_agent._claude_events({"type": "assistant", "thinking_duration_ms": 2781,
                                       "message": {"content": [{"type": "thinking", "thinking": "x"}]}})
        self.assertEqual(ev, [{"event": "reasoning", "text": "x", "ms": 2781}])

    def test_a_retry_record_becomes_a_retry_notice_with_its_attempt(self):
        """shape assumed from SDKAPIRetryMessage; not seen live in claude 2.1.346"""
        ev = cli_agent._claude_events({"type": "system", "subtype": "api_retry", "attempt": 2, "max_retries": 10,
                                       "retry_delay_ms": 4000, "error_status": 529, "session_id": "s"})
        self.assertEqual(ev, [{"event": "notice", "kind": "retry", "attempt": 2, "max": 10, "delay_ms": 4000,
                               "status": 529, "text": "Retrying the model call (attempt 2 of 10)"}])
        bare = cli_agent._claude_events({"type": "system", "subtype": "api_retry"})
        self.assertEqual((bare[0]["attempt"], bare[0]["max"], bare[0]["status"]), (0, 0, None))

class LiveTailTest(unittest.TestCase):
    """A claude reply streams into <chat>/tail.json while it is written; the thread still records each block once."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.store = ChatStore(self.tmp.name)
        self.cid = self.store.new("claude-code")
        self.tail = self.store._dir(self.cid) / "tail.json"

    def tearDown(self):
        self.tmp.cleanup()

    def test_a_record_cut_short_by_a_kill_does_not_break_the_chat(self):
        chat_turn(self.store, self.cid, "hello", FakeEngine())
        with (self.store._dir(self.cid) / "messages.jsonl").open("a") as f:
            f.write('{"ts": "2026-12-14T00:00:00Z", "event": "agent_mess')   # no newline: the write never ended
        for _ in range(2):
            chat_turn(self.store, self.cid, "again", FakeEngine())
        users = [m["text"] for m in self.store.messages(self.cid) if m["event"] == "user"]
        self.assertEqual(users, ["hello", "again", "again"], "the record after the cut one is kept")

    def test_text_deltas_become_partial_events(self):
        ev = lambda e, **kw: cli_agent._claude_events({"type": "stream_event", "event": e, **kw})
        self.assertEqual(ev({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                         [{"event": "partial", "text": "", "new": True}])
        self.assertEqual(ev({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hel"}}),
                         [{"event": "partial", "text": "Hel"}])
        for e in ({"type": "content_block_delta", "delta": {"type": "thinking_delta", "thinking": ""}},
                  {"type": "content_block_delta", "delta": {"type": "signature_delta", "signature": "x"}},
                  {"type": "message_stop"}, {"type": "content_block_start", "content_block": {"type": "thinking"}}):
            self.assertEqual(ev(e), [], e)
        self.assertEqual(ev({"type": "content_block_delta", "delta": {"type": "text_delta", "text": "sub"}},
                            parent_tool_use_id="t1"), [], "a subagent's text is not the reply")

    def test_text_deltas_fill_the_tail_and_the_whole_message_is_recorded_once(self):
        seen = {}
        tail = self.tail

        class Streams(FakeEngine):
            def chat(self, message, sink=None, **kw):
                sink({"event": "partial", "text": "", "new": True})
                sink({"event": "partial", "text": "Hel"})
                sink({"event": "partial", "text": "lo"})
                seen["during"] = json.loads(tail.read_text())
                sink({"event": "agent_message", "text": "Hello"})
                seen["after"] = tail.exists()
                return "Hello", "s1"
        chat_turn(self.store, self.cid, "hi", Streams())
        self.assertEqual(seen, {"during": {"text": "Hello"}, "after": False})
        msgs = self.store.messages(self.cid)
        self.assertEqual([m["text"] for m in msgs if m["event"] == "agent_message"], ["Hello"])
        self.assertFalse([m for m in msgs if m["event"] == "partial"])

    def test_a_record_in_the_middle_of_a_reply_keeps_its_live_tail_whole(self):
        seen = {}
        tail = self.tail

        class Interrupted(FakeEngine):
            def chat(self, message, sink=None, **kw):
                sink({"event": "partial", "text": "", "new": True})
                sink({"event": "partial", "text": "Here is the first half. "})
                sink({"event": "subagent", "id": "t1", "status": "running"})   # a background agent reports mid-sentence
                sink({"event": "partial", "text": "second half"})
                seen["tail"] = json.loads(tail.read_text())
                sink({"event": "agent_message", "text": "Here is the first half. second half"})
                seen["after"] = tail.exists()
                return "ok", "s1"
        chat_turn(self.store, self.cid, "hi", Interrupted())
        self.assertEqual(seen, {"tail": {"text": "Here is the first half. second half"}, "after": False})

    def test_a_stale_tail_is_cleared_when_a_turn_starts_and_ends(self):
        self.tail.write_text(json.dumps({"text": "old"}))
        tail = self.tail

        class Dies(FakeEngine):
            def chat(self, message, sink=None, **kw):
                assert not tail.exists(), "a tail from before the turn is gone when it starts"
                sink({"event": "partial", "text": "half"})
                raise RuntimeError("boom")
        with self.assertRaises(RuntimeError):
            chat_turn(self.store, self.cid, "hi", Dies())
        self.assertFalse(self.tail.exists())
        self.assertEqual(self.store.messages(self.cid)[-1]["event"], "turn_done")

    def test_a_side_question_never_records_partials(self):
        from practorum.chat import side_question

        class Side(FakeEngine):
            def chat(self, message, sink=None, **kw):
                sink({"event": "partial", "text": "x", "new": True})
                sink({"event": "agent_message", "text": "answer"})
                return "answer", "s2"
        self.store.set_meta(self.cid, session_id="s1")
        side_question(self.store, self.cid, "why?", Side())
        side = (self.store._dir(self.cid) / "side.jsonl").read_text()
        self.assertNotIn('"partial"', side)
        self.assertIn("answer", side)


class TurnNoticeTest(unittest.TestCase):
    """A turn that hits the usage limit or finds the CLI signed out says so in the thread, before its error."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.store = ChatStore(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def fail_with(self, exc, engine="claude-code"):
        cid = self.store.new(engine)

        class Fails(FakeEngine):
            def chat(self, *a, **k):
                raise exc
        with self.assertRaises(type(exc)):
            chat_turn(self.store, cid, "hi", Fails())
        return [{k: v for k, v in m.items() if k != "ts"} for m in self.store.messages(cid)]

    def test_a_usage_limit_error_records_a_limit_notice_with_the_reset(self):
        from practorum.engine import UsageLimit
        for exc in (UsageLimit("limit", reset_at=1797710400.0),
                    RuntimeError("claude exited 1: You've hit your usage limit|1797710400")):
            recs = self.fail_with(exc)
            self.assertEqual([r["event"] for r in recs[-3:]], ["notice", "error", "turn_done"], recs)
            self.assertEqual((recs[-3]["kind"], recs[-3]["reset"]), ("limit", 1797710400.0))

    def test_a_signed_out_cli_records_an_auth_notice(self):
        recs = self.fail_with(RuntimeError("claude exited 1: Not logged in · Please run /login"))
        self.assertEqual((recs[-3]["kind"], recs[-3]["engine"]), ("auth", "claude-code"))
        recs = self.fail_with(RuntimeError("codex exited 1: Not logged in. Run `codex login` to sign in."), engine="codex")
        self.assertEqual((recs[-3]["kind"], recs[-3]["engine"]), ("auth", "codex"))
        recs = self.fail_with(RuntimeError("boom"))
        self.assertFalse([r for r in recs if r["event"] == "notice"])

    def test_auth_error_matches_what_the_clis_say(self):
        for yes in ("Not logged in · Please run /login", "Invalid API key · Please run /login",
                    "Not logged in. Run `codex login` to sign in.", '{"error": "authentication_failed"}'):
            self.assertTrue(cli_agent.auth_error(yes), yes)
        for no in ("rate limit 429", "boom", ""):
            self.assertFalse(cli_agent.auth_error(no), no)


class ModelNoticeTest(unittest.TestCase):
    def test_a_changed_model_is_recorded_as_a_notice_once(self):
        ev = cli_agent._claude_events
        self.assertEqual(ev({"type": "system", "subtype": "init", "model": "claude-sonnet-5-5", "session_id": "s"}),
                         [{"event": "model", "model": "claude-sonnet-5-5"}])
        self.assertEqual(ev({"type": "system", "subtype": "init", "model": "<synthetic>", "session_id": "s"}), [])
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("claude-code")

            class Says(FakeEngine):
                def __init__(self, m):
                    super().__init__()
                    self.m = m

                def chat(self, message, sink=None, **kw):
                    sink({"event": "model", "model": self.m})
                    return "ok", "s1"
            for m in ("a", "a", "b"):
                chat_turn(store, cid, "go " + m, Says(m))
            msgs = store.messages(cid)
            notes = [(i, r) for i, r in enumerate(msgs) if r.get("event") == "notice" and r.get("kind") == "model"]
            self.assertEqual([r["model"] for _, r in notes], ["b"])
            users = [i for i, r in enumerate(msgs) if r.get("event") == "user"]
            self.assertGreater(notes[0][0], users[2])
            self.assertFalse([r for r in msgs if r.get("event") == "model"])
            self.assertEqual(store.meta(cid)["last_model"], "b")
            # codex names no model in its stream: the requested one counts
            cx = store.new("codex")

            class Codex(FakeEngine):
                def __init__(self, model):
                    super().__init__()
                    self.model = model

                def chat(self, message, sink=None, **kw):
                    return "ok", "t1"
            for m in ("gpt-x", "gpt-y", None):
                chat_turn(store, cx, "go", Codex(m))
            self.assertEqual(len([r for r in store.messages(cx) if r.get("kind") == "model"]), 2, "the default counts as a model too")
            chat_turn(store, cx, "go", Codex("gpt-y"))   # back from the default: a divider again
            self.assertEqual([r["model"] for r in store.messages(cx) if r.get("kind") == "model"], ["gpt-y", "default", "gpt-y"])


class ToolImagesTest(unittest.TestCase):
    """A tool's pictures are saved next to the chat; the thread keeps their paths, not their bytes."""
    PNG = ("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=")

    def test_tool_result_images_are_files_not_inline(self):
        import base64
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("claude-code")
            folder = store._dir(cid)
            before = {p.name for p in folder.iterdir()}
            store.append(cid, {"event": "tool_result", "id": "toolu_../1", "ok": True, "output": "",
                               "images": ["data:image/png;base64," + self.PNG, "data:text/html;base64,PGI+", "data:image/png;base64,!!"]})
            rec = store.messages(cid)[0]
            self.assertEqual(rec["images"], [str(folder / "images" / "toolu_1-0.png")])
            self.assertEqual((folder / "images" / "toolu_1-0.png").read_bytes(), base64.b64decode(self.PNG))
            self.assertNotIn("data:", (folder / "messages.jsonl").read_text())
            self.assertEqual({p.name for p in folder.iterdir()} - before, {"images", "messages.jsonl"} - before)

    def test_a_picture_linked_into_a_fork_is_never_written_through(self):
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("claude-code")
            pic = store._dir(cid) / "images" / "toolu_1-0.png"
            pic.parent.mkdir()
            other = Path(d) / "fork.png"
            other.write_bytes(b"old")
            os.link(other, pic)   # the fork's copy, as the app links it
            store.append(cid, {"event": "tool_result", "id": "toolu_1", "ok": True, "output": "",
                               "images": ["data:image/png;base64," + self.PNG]})
            self.assertEqual(other.read_bytes(), b"old")

    def test_a_record_without_images_is_written_as_is(self):
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("claude-code")
            store.append(cid, {"event": "agent_message", "text": "hi"})
            self.assertEqual({k: v for k, v in store.messages(cid)[0].items() if k != "ts"}, {"event": "agent_message", "text": "hi"})
            self.assertFalse((store._dir(cid) / "images").exists())


class TurnOptionsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.store = ChatStore(self.tmp.name)
        self.cid = self.store.new("claude-code")

    def tearDown(self):
        self.tmp.cleanup()

    def test_fork_rewind_and_seed_apply_to_one_turn(self):
        self.store.set_meta(self.cid, session_id="s1", fork=True, resume_at="u1", seed="EARLIER")
        eng = Recorder(at="u2")
        chat_turn(self.store, self.cid, "next", eng)
        call = eng.calls[0]
        self.assertTrue(call["message"].startswith("EARLIER"))
        self.assertTrue(call["message"].endswith("next"))
        self.assertEqual((call["resume_id"], call["fork"], call["resume_at"]), ("s1", True, "u1"))
        meta = self.store.meta(self.cid)
        self.assertEqual((meta["session_id"], meta["fork"], meta["resume_at"], meta["seed"]), ("s1-fork", False, "", ""))
        self.assertEqual(self.store.messages(self.cid)[0]["text"], "next")   # the thread keeps what you wrote
        self.assertEqual(self.store.messages(self.cid)[-1], {"ts": self.store.messages(self.cid)[-1]["ts"],
                                                             "event": "turn_done", "at": "u2"})
        chat_turn(self.store, self.cid, "again", eng)
        self.assertNotIn("fork", eng.calls[1])   # cleared after the turn that used it
        self.assertEqual(eng.calls[1]["message"], "again")

    def test_a_failed_turn_keeps_the_options_and_records_no_point(self):
        self.store.set_meta(self.cid, session_id="s1", fork=True)

        class Broken(FakeEngine):
            last_message_id = "u7"

            def chat(self, *a, **k):
                raise RuntimeError("boom")
        with self.assertRaises(RuntimeError):
            chat_turn(self.store, self.cid, "x", Broken())
        self.assertTrue(self.store.meta(self.cid)["fork"])
        self.assertNotIn("at", self.store.messages(self.cid)[-1])


class ToolsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.store = ChatStore(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def chat(self, engine="claude-code", sid="s1"):
        cid = self.store.new(engine, cwd="/repo")
        self.store.set_meta(cid, session_id=sid, title="Fix login")
        return cid

    def test_claude_compacts_in_its_own_session(self):
        cid, eng = self.chat(), Recorder()
        chat_tool(self.store, cid, "compact", eng)
        call = eng.calls[0]
        self.assertEqual((call["message"], call["raw"], call["resume_id"]), ("/compact", True, "s1"))
        self.assertNotIn("fork", call)
        self.assertEqual(events(self.store, cid), ["usage", "turn_done"])   # its stray text stays out
        self.assertEqual(self.store.meta(cid)["session_id"], "s1")

    def test_a_turn_past_compact_at_compacts_first(self):
        from practorum.chat import chat_turn
        state = Path(tempfile.mkdtemp())
        ws = state / "tracks" / "abc"
        ws.mkdir(parents=True)

        def turn(compact_at, used):
            (ws / "meta.json").write_text(json.dumps({"id": "abc", **({"compact_at": compact_at} if compact_at is not None else {})}))
            cid = self.chat()
            self.store.set_meta(cid, track="abc")
            self.store.append(cid, {"event": "usage", "input_tokens": used, "cached_tokens": 300, "output_tokens": 5})
            eng = Recorder()
            with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
                chat_turn(self.store, cid, "go on", eng)
            return [c["message"] for c in eng.calls]
        got = turn(1000, 900)
        self.assertEqual(got[0], "/compact")
        self.assertIn("go on", got[1])
        self.assertEqual(len(turn(5000, 900)), 1, "under the budget")
        self.assertEqual(len(turn(0, 10 ** 6)), 1, "0: off")
        self.assertEqual(len(turn(None, 290_000)), 1, "the default is about 300k")
        self.assertEqual(turn(None, 310_000)[0], "/compact")

    def test_a_plain_chat_past_its_engines_threshold_compacts_first(self):
        from practorum.chat import chat_turn
        state = Path(tempfile.mkdtemp())

        def turn(sizes, used, engine="claude-code"):
            if sizes is not None:
                (state / "chat-compact.json").write_text(json.dumps(sizes))
            cid = self.chat(engine)
            self.store.append(cid, {"event": "usage", "input_tokens": used, "cached_tokens": 0, "output_tokens": 5})
            eng = Recorder(reply="Goal: x")
            with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
                chat_turn(self.store, cid, "go on", eng)
            return [c["message"] for c in eng.calls]
        self.assertEqual(len(turn(None, 10 ** 6)), 1, "no threshold set: the CLI's own compaction only")
        got = turn({"claude-code": 1000}, 1500)
        self.assertEqual((got[0], len(got)), ("/compact", 2))
        self.assertIn("go on", got[1])
        self.assertEqual(len(turn({"claude-code": 1000}, 900)), 1, "under it")
        self.assertEqual(len(turn({"claude-code": 1000}, 1500, "codex")), 1, "another engine's threshold")
        self.assertEqual(len(turn({"claude-code": "lots"}, 1500)), 1, "a bad value is no threshold")

    def test_a_compaction_is_capped_by_the_turn_and_one_that_fails_does_not_fail_the_turn(self):
        from practorum.chat import chat_turn
        state = Path(tempfile.mkdtemp())
        (state / "chat-compact.json").write_text(json.dumps({"claude-code": 1000}))

        class FailsToCompact(Recorder):
            max_usd = None

            def chat(self, message, **kw):
                self.calls.append({"message": message, "max_usd": self.max_usd})
                if message == "/compact":
                    raise RuntimeError("compact exited 1")
                return super().chat(message, **kw)
        cid = self.chat()
        self.store.append(cid, {"event": "usage", "input_tokens": 1500, "cached_tokens": 0, "output_tokens": 5})
        eng = FailsToCompact()
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            chat_turn(self.store, cid, "go on", eng, max_usd=2.0)
        self.assertEqual([(c["message"], c["max_usd"]) for c in eng.calls[:1]], [("/compact", 2.0)])
        self.assertIn("go on", eng.calls[-1]["message"], "the turn went on")
        notes = [m for m in self.store.messages(cid) if m.get("kind") == "compact_failed"]
        self.assertEqual(len(notes), 1)
        self.assertIn("compact exited 1", notes[0]["text"])

    def test_codex_compacts_into_a_fresh_seeded_session(self):
        cid, eng = self.chat("codex"), Recorder(reply="Goal: fix login")
        chat_tool(self.store, cid, "compact", eng)
        call = eng.calls[0]
        self.assertTrue(call["fork"])   # the summary comes from a fork: the session itself is untouched
        self.assertEqual(call["autonomy"], "off")
        meta = self.store.meta(cid)
        self.assertEqual(meta["session_id"], "")
        self.assertIn("Goal: fix login", meta["seed"])
        notice = [m for m in self.store.messages(cid) if m["event"] == "notice"][0]
        self.assertEqual((notice["kind"], notice["summary"]), ("compacted", "Goal: fix login"))
        self.assertEqual(events(self.store, cid)[-1], "turn_done")

    def test_an_orchestrator_compacted_on_codex_keeps_its_role_before_the_summary(self):
        state = Path(tempfile.mkdtemp())
        ws = state / "tracks" / "abc"
        ws.mkdir(parents=True)
        (ws / "intro.md").write_text("You are the orchestrator of the track. [practorum] comes from the app.")
        cid, eng = self.chat("codex"), Recorder(reply="Goal: fix login")
        self.store.set_meta(cid, track="abc")
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            chat_tool(self.store, cid, "compact", eng)
        seed = self.store.meta(cid)["seed"]
        self.assertTrue(seed.startswith("You are the orchestrator"), seed)
        self.assertLess(seed.index("[practorum]"), seed.index("Goal: fix login"))

    def test_handoff_starts_a_seeded_chat_on_another_engine(self):
        cid, eng = self.chat(), Recorder(reply="Goal: fix login\nNext steps: test")
        new = chat_tool(self.store, cid, "handoff", eng, to_engine="codex", to_model="m2")
        meta = self.store.meta(new)
        self.assertEqual((meta["engine"], meta["model"], meta["cwd"], meta["session_id"]), ("codex", "m2", "/repo", ""))
        self.assertEqual(meta["title"], "Fix login (hand-off)")
        self.assertIn("Next steps: test", meta["seed"])
        self.assertEqual(events(self.store, new), ["notice", "turn_done"])
        back = [m for m in self.store.messages(cid) if m["event"] == "notice"][0]
        self.assertEqual(back["chat"], new)
        self.assertEqual(self.store.meta(cid)["session_id"], "s1")

    def test_a_handoff_names_its_chat_as_the_parent_for_the_fork_tree(self):
        cid = self.chat()
        before = len(self.store.messages(cid))
        new = chat_tool(self.store, cid, "handoff", Recorder(reply="Goal: x"), to_engine="codex")
        meta = self.store.meta(new)
        self.assertEqual((meta["parent"], meta["parent_kind"]), (cid, "handoff"))
        self.assertGreaterEqual(meta["parent_at"], before)   # where it branches off: after what the chat had then

    def test_a_handoff_to_another_folder_starts_there_and_asks_trust_again(self):
        cid = self.chat()
        self.store.set_meta(cid, untrusted=True)
        new = chat_tool(self.store, cid, "handoff", Recorder(reply="Goal"), to_cwd="/other")
        self.assertEqual(self.store.meta(new)["cwd"], "/other")
        self.assertFalse(self.store.meta(new).get("untrusted"), "another folder: its own trust is asked")
        same = chat_tool(self.store, cid, "handoff", Recorder(reply="Goal"), to_cwd="")
        self.assertEqual((self.store.meta(same)["cwd"], self.store.meta(same)["untrusted"]), ("/repo", True))
        inside = chat_tool(self.store, cid, "handoff", Recorder(reply="Goal"), to_cwd="/repo/web/../api")
        self.assertTrue(self.store.meta(inside)["untrusted"], "a folder inside an untrusted one stays untrusted")

    def test_a_recap_is_written_read_only_from_a_fork_with_a_next_line(self):
        cid, eng = self.chat(), Recorder(reply="It fixed login. Tests pass.\nNext: open a PR.")
        self.assertEqual(chat_tool(self.store, cid, "recap", eng), "")
        call = eng.calls[0]
        self.assertEqual((call["fork"], call["autonomy"], call["resume_id"]), (True, "off", "s1"))
        self.assertIn("Next:", call["message"])
        self.assertEqual(events(self.store, cid), ["usage", "recap", "turn_done"])
        self.assertEqual([m for m in self.store.messages(cid) if m["event"] == "recap"][0]["text"], "It fixed login. Tests pass.\nNext: open a PR.")
        self.assertEqual(self.store.meta(cid)["session_id"], "s1")

    def test_context_breakdown_is_parsed_from_the_cli_output(self):
        from practorum.chat import parse_context
        text = (Path(__file__).parent / "fixtures" / "claude-context.md").read_text()
        got = parse_context(text)
        self.assertEqual((got["model"], got["used"], got["window"]), ("claude-sonnet-5-5", 33400, 1_000_000))
        counted = [c for c in got["categories"] if c["kind"] == "used"]
        # the CLI rounds each figure to a tenth of a thousand
        self.assertAlmostEqual(sum(c["tokens"] for c in counted), got["used"], delta=50 * len(counted), msg="the counted categories sum to the total")
        kinds = {c["name"]: c["kind"] for c in got["categories"]}
        self.assertEqual((kinds["Free space"], kinds["Autocompact buffer"], kinds["MCP tools (deferred)"]), ("free", "reserved", "deferred"))
        self.assertEqual(got["tabs"]["MCP Tools"][0], {"name": "mcp__gh__create_issue", "source": "gh", "tokens": 1500})
        self.assertEqual(got["tabs"]["Skills"][0]["tokens"], 20)
        self.assertEqual(sorted(got["tabs"]), ["Custom Agents", "MCP Tools", "Memory Files", "Skills"])
        self.assertIsNone(parse_context("no table here"))

    def test_claude_context_runs_read_only_in_a_fork_and_is_recorded(self):
        text = (Path(__file__).parent / "fixtures" / "claude-context.md").read_text()
        cid, eng = self.chat(), Recorder(reply=text)
        chat_tool(self.store, cid, "context", eng)
        call = eng.calls[0]
        self.assertEqual((call["message"], call["raw"], call["fork"], call["autonomy"]), ("/context", True, True, "off"))
        rec = [m for m in self.store.messages(cid) if m["event"] == "context"][0]
        self.assertEqual(rec["used"], 33400)
        self.assertEqual(self.store.meta(cid)["session_id"], "s1")
        with self.assertRaises(ValueError):
            chat_tool(self.store, self.chat("codex"), "context", Recorder())

    def test_codex_context_is_read_from_its_own_session_file_without_a_model_call(self):
        sid = "01a27169-c82b-74e0-a6ed-6d18743be034"
        cid = self.chat("codex")
        self.store.set_meta(cid, session_id=sid)
        dev = lambda text: {"type": "response_item", "payload": {"type": "message", "role": "developer", "content": [{"type": "input_text", "text": text}]}}
        recs = [{"type": "session_meta", "payload": {"id": sid}},
                {"type": "event_msg", "payload": {"type": "task_started", "model_context_window": 258400}},
                {"type": "response_item", "payload": {"type": "additional_tools", "tools": [
                    {"type": "namespace", "name": "functions", "tools": [{"name": "exec", "description": "x" * 4000}]},
                    {"type": "namespace", "name": "mcp__linear", "tools": [{"name": "list_issues", "description": "y" * 800}]}]}},
                dev("s" * 8000), dev("<skills_instructions>\n## Skills\n- writer: writes\n" + "k" * 2000),
                {"type": "world_state", "payload": {"state": {"agents_md": {"directory": "/repo", "text": "r" * 1200}}}},
                {"type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]}},
                {"type": "event_msg", "payload": {"type": "token_count", "info": {"last_token_usage": {"total_tokens": 9000},
                                                                                  "model_context_window": 258400}}}]
        with tempfile.TemporaryDirectory() as home, mock.patch.dict(os.environ, {"CODEX_HOME": home}):
            day = Path(home, "sessions", "2026", "12", "13")
            day.mkdir(parents=True)
            (day / f"rollout-2026-12-13T22-58-07-{sid}.jsonl").write_text("".join(json.dumps(r) + "\n" for r in recs))
            eng = Recorder()
            chat_tool(self.store, cid, "context", eng)
            self.assertEqual(eng.calls, [], "no model call")
            rec = [m for m in self.store.messages(cid) if m["event"] == "context"][0]
            self.assertEqual((rec["used"], rec["window"]), (9000, 258400))
            cats = {c["name"]: c for c in rec["categories"]}
            self.assertEqual(cats["System instructions"]["tokens"], 2000)
            self.assertEqual(cats["Skills"]["tokens"], (len("<skills_instructions>\n## Skills\n- writer: writes\n") + 2000) // 4)
            self.assertEqual(cats["Memory files"]["tokens"], 300)
            self.assertEqual(cats["Free space"]["kind"], "free")
            self.assertEqual(cats["Free space"]["tokens"], 258400 - 9000)
            used = sum(c["tokens"] for c in rec["categories"] if c["kind"] == "used")
            self.assertEqual(used, 9000, "messages are what is left of the reported total")
            self.assertEqual(rec["tabs"]["MCP tools"][0]["name"], "mcp__linear__list_issues")
            self.assertEqual(rec["tabs"]["Memory files"], [{"name": "/repo/AGENTS.md", "source": "project", "tokens": 300}])
            self.store.set_meta(cid, session_id="../../etc")
            with self.assertRaises(ValueError):
                chat_tool(self.store, cid, "context", eng)

    def test_a_read_only_fork_leaves_no_session_file_behind(self):
        fork, kept = "0f1e2d3c-4b5a-4968-8776-655443322110", "11111111-2222-4333-8444-555555555555"
        text = (Path(__file__).parent / "fixtures" / "claude-context.md").read_text()

        class Forks(Recorder):
            def chat(self, message, **kw):
                return super().chat(message, **kw)[0], fork

        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"CLAUDE_CONFIG_DIR": d}):
            proj = Path(d, "projects", "-Users-me-repo")
            for name in (fork, kept):
                proj.mkdir(parents=True, exist_ok=True)
                (proj / f"{name}.jsonl").write_text("{}\n")
                (proj / name / "subagents").mkdir(parents=True)
            outside = Path(d, "elsewhere.jsonl")
            outside.write_text("keep")
            for tool, reply in (("context", text), ("recap", "A recap\nNext: go on"), ("skill", "---\nname: x\ndescription: y\n---\n")):
                (proj / f"{fork}.jsonl").write_text("{}\n"); (proj / fork).mkdir(exist_ok=True)
                cid = self.chat()
                chat_tool(self.store, cid, tool, Forks(reply=reply))
                self.assertFalse((proj / f"{fork}.jsonl").exists() or (proj / fork).exists(), f"{tool}: the fork's files are gone")
                self.assertTrue((proj / f"{kept}.jsonl").exists() and (proj / kept / "subagents").is_dir(), "other sessions stay")
            from practorum.chat import _drop_fork
            for bad in ("../elsewhere", "s1-fork", "", "*", f"{fork}/../../elsewhere"):
                _drop_fork(bad)
            self.assertTrue(outside.exists())

    def test_a_skill_is_drafted_read_only_from_a_fork_and_left_for_review(self):
        cid, eng = self.chat(), Recorder(reply="---\nname: fix-login\ndescription: Fix login bugs\n---\n# Steps\n")
        self.assertEqual(chat_tool(self.store, cid, "skill", eng), "")
        call = eng.calls[0]
        self.assertEqual((call["fork"], call["autonomy"], call["resume_id"]), (True, "off", "s1"))
        self.assertIn("SKILL.md", call["message"])
        self.assertEqual(events(self.store, cid), ["usage", "notice", "turn_done"])
        notice = [m for m in self.store.messages(cid) if m["event"] == "notice"][0]
        self.assertEqual((notice["kind"], notice["draft"]), ("skill_draft", "---\nname: fix-login\ndescription: Fix login bugs\n---\n# Steps"))
        self.assertEqual(self.store.meta(cid)["session_id"], "s1")

    def test_a_chat_without_a_session_has_nothing_to_compact(self):
        cid = self.chat(sid="")
        with self.assertRaises(ValueError):
            chat_tool(self.store, cid, "compact", Recorder())
        msgs = self.store.messages(cid)
        self.assertEqual([m["event"] for m in msgs], ["error", "turn_done"])
        self.assertIn("send a message first", msgs[0]["text"])

    def test_the_cli_runs_a_tool_and_prints_the_new_chat(self):
        import contextlib
        import io
        from practorum import cli
        cid = self.store.new("fake")
        chat_turn(self.store, cid, "hello", FakeEngine())
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = cli.main(["chat", "--store", self.tmp.name, "--id", cid, "--message", "", "--engine", "fake",
                           "--tool", "handoff", "--to-engine", "fake", "--to-cwd", "/x"])
        self.assertEqual(rc, 0)
        new = out.getvalue().strip()
        self.assertEqual(self.store.meta(new)["engine"], "fake")
        self.assertEqual(self.store.meta(new)["cwd"], "/x")
        self.assertTrue(json.dumps(self.store.meta(new)["seed"]))


if __name__ == "__main__":
    unittest.main()


class UntrustedFolderTest(unittest.TestCase):
    def test_a_chat_in_someone_elses_checkout_loads_only_the_users_own_settings(self):
        from practorum.engine.cli_agent import chat_argv
        argv = chat_argv("claude-code", None, "low", False, untrusted=True)
        self.assertEqual(argv[argv.index("--setting-sources") + 1], "user")
        self.assertIn("--strict-mcp-config", argv)
        self.assertNotIn("--setting-sources", chat_argv("claude-code", None, "low", False))
        with self.assertRaises(ValueError):   # codex cannot skip the folder's settings, so it is refused there
            chat_argv("codex", None, "low", False, untrusted=True)

    def test_an_untrusted_chat_never_bypasses_permissions(self):
        argv = chat_argv("claude-code", None, "high", False, untrusted=True)
        self.assertEqual(argv[argv.index("--permission-mode") + 1], "auto")
        trusted = chat_argv("claude-code", None, "high", False)
        self.assertEqual(trusted[trusted.index("--permission-mode") + 1], "bypassPermissions")


# a stand-in agent CLI that speaks claude's stream-json both ways: it answers the first message, waits for a
# second one (sent during the turn), answers that, ends the turn, then waits for stdin to close
_STEERABLE = r'''
import json, sys
say = lambda t: print(json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": t}]}}), flush=True)
text = lambda line: json.loads(line)["message"]["content"][0]["text"]
print(json.dumps({"type": "system", "session_id": "s9"}), flush=True)
say("got " + text(sys.stdin.readline()))
second = sys.stdin.readline()
say("steered by " + text(second))
print(json.dumps({"type": "result", "result": "steered by " + text(second)}), flush=True)
sys.stdin.read()
'''

# like _STEERABLE, but its second line is the app's stop for one subagent: it answers the control request and stops it
_STOPPABLE = r'''
import json, sys
say = lambda t: print(json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": t}]}}), flush=True)
print(json.dumps({"type": "system", "session_id": "s9"}), flush=True)
say("got " + json.loads(sys.stdin.readline())["message"]["content"][0]["text"])
req = json.loads(sys.stdin.readline())
if req.get("type") == "control_request" and req["request"]["subtype"] == "stop_task":
    task = req["request"]["task_id"]
    print(json.dumps({"type": "control_response", "response": {"subtype": "success", "request_id": req["request_id"]}}), flush=True)
    print(json.dumps({"type": "system", "subtype": "task_notification", "task_id": task, "tool_use_id": "toolu_A", "status": "stopped"}), flush=True)
    say("stopped " + task)
print(json.dumps({"type": "result", "result": "done"}), flush=True)
sys.stdin.read()
'''


class SteerTest(unittest.TestCase):
    def engine(self, script, kind="claude-json", steer=("--steer",)):
        import os
        import sys
        from practorum.engine.cli_agent import Backend, CliAgentEngine
        exe = Path(tempfile.mkdtemp()) / "agent"   # a program of its own: the connectors' flags come right after it
        exe.write_text(f"#!{sys.executable}\n{script}")
        os.chmod(exe, 0o755)
        argv = lambda model: [str(exe)]
        return CliAgentEngine(Backend(name="stub", read_argv=argv, write_argv=argv, stream_argv=argv, stream_kind=kind,
                                      prompt_via="arg", parse=lambda out: out, steer_argv=steer), build_timeout=20)

    def test_a_message_sent_during_the_turn_joins_it_and_is_recorded(self):
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("claude-code")
            steer = store._dir(cid) / "steer"
            steer.mkdir()
            (steer / "0.json").write_text(json.dumps({"text": "from an earlier turn"}))   # dropped when the turn starts
            store.set_meta(cid, session_id="s0")   # a session under way: the message goes as it is (no card note)

            def send():   # like the app: once the turn is under way
                while not any(m.get("text") == "got fix it" for m in store.messages(cid)):
                    time.sleep(0.05)
                steer.mkdir(exist_ok=True)
                (steer / "1.json").write_text(json.dumps({"text": "use tabs"}))
            threading.Thread(target=send, daemon=True).start()
            chat_turn(store, cid, "fix it", lambda: self.engine(_STEERABLE))
            msgs = store.messages(cid)
            self.assertIn({"event": "user", "text": "use tabs", "steer": True}, [{k: v for k, v in m.items() if k != "ts"} for m in msgs])
            self.assertEqual([m["text"] for m in msgs if m["event"] == "agent_message"], ["got fix it", "steered by use tabs"])
            self.assertEqual(store.meta(cid)["session_id"], "s9")
            self.assertFalse(steer.exists(), "the turn's steer folder is gone once it ends")
            self.assertNotIn("from an earlier turn", json.dumps(msgs))

    def test_a_stop_for_one_subagent_goes_in_as_a_control_request(self):
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("claude-code")
            store.set_meta(cid, session_id="s0")
            steer = store._dir(cid) / "steer"

            def stop():
                while not any(m.get("text") == "got fix it" for m in store.messages(cid)):
                    time.sleep(0.05)
                steer.mkdir(exist_ok=True)
                (steer / "1.json").write_text(json.dumps({"stop_task": "t2"}))
            threading.Thread(target=stop, daemon=True).start()
            chat_turn(store, cid, "fix it", lambda: self.engine(_STOPPABLE))
            msgs = store.messages(cid)
            self.assertTrue(any(m["event"] == "subagent" and m.get("status") == "stopped" and m.get("task") == "t2" for m in msgs))
            self.assertIn("stopped t2", [m["text"] for m in msgs if m["event"] == "agent_message"])
            self.assertFalse(any(m["event"] == "user" and m.get("steer") for m in msgs), "a stop is no message")

    def test_without_a_steer_folder_or_for_a_cli_command_the_prompt_is_an_argument(self):
        echo = "import sys; print(sys.argv[-1])"
        eng = self.engine(echo, kind="text")
        self.assertEqual(eng.chat("hello", autonomy="high")[0], "hello")
        eng.steer = Path(tempfile.mkdtemp())
        self.assertEqual(eng.chat("/greet now", autonomy="off")[0], "/greet now", "a skill command stays first, no stdin")
        self.assertTrue(eng.chat("plain", autonomy="off")[0].endswith("--steer"), "a steerable turn reads stdin")


class _Recorder:
    """An engine that keeps what each turn was given."""
    def __init__(self):
        self.calls = []

    def chat(self, prompt, **kw):
        self.calls.append({"prompt": prompt, **kw})
        return "ok", "s1"


class ChatPreambleTest(unittest.TestCase):
    def test_a_new_session_learns_the_card_format_once(self):
        from practorum.chat import CARD_NOTE
        with tempfile.TemporaryDirectory() as d:
            store, eng = ChatStore(d), _Recorder()
            cid = store.new("claude-code")
            chat_turn(store, cid, "show me a table", eng)
            chat_turn(store, cid, "and another", eng)
            first, second = eng.calls[0]["prompt"], eng.calls[1]["prompt"]
            self.assertTrue(first.startswith(CARD_NOTE) and first.endswith("show me a table"))
            self.assertIn("practorum-card", CARD_NOTE)
            self.assertEqual(second, "and another", "the session already knows it")
            self.assertEqual(store.messages(cid)[0]["text"], "show me a table", "the thread shows only the message")
            other = store.new("claude-code")
            chat_turn(store, other, "/compact", eng)
            self.assertEqual(eng.calls[-1]["prompt"], "/compact", "a CLI command stays first")

    def test_an_orchestrator_turn_is_read_only_whatever_level_is_sent(self):
        with tempfile.TemporaryDirectory() as d:
            store, eng = ChatStore(d), _Recorder()
            cid = store.new("claude-code")
            store.set_meta(cid, track="abc123", computer={"on": True, "apps": ["Notes"]})
            eng.computer = None
            chat_turn(store, cid, "go", eng, autonomy="high")
            self.assertEqual(eng.calls[0]["autonomy"], "off")
            self.assertIsNone(eng.computer, "no computer use in a read-only turn")

    def test_a_turn_learns_the_names_of_the_chats_own_list_and_where_those_of_a_shared_one_are(self):
        with tempfile.TemporaryDirectory() as d:
            store, eng = ChatStore(d), _Recorder()
            cid = store.new("claude-code")
            store.set_meta(cid, computer={"on": True, "apps": ["Notes"]})
            eng.computer = None
            with mock.patch("practorum.chat.app_system", return_value="mac"):
                chat_turn(store, cid, "go", eng, autonomy="high")
                self.assertEqual(eng.computer, {"dir": str(store._dir(cid)), "system": "mac"})
                chat_turn(store, cid, "go", eng, autonomy="high", shared_apps=True)
            own, shared = (c["prompt"] for c in eng.calls)
            self.assertIn("work in these apps on the user's Mac: Notes. You work", own)
            self.assertNotIn("setup", own)
            self.assertNotIn("Notes", shared)
            self.assertIn("the apps on a list of the user's Mac: setup names them. You work", shared)


class SideQuestionTest(unittest.TestCase):
    def test_a_side_question_forks_read_only_and_never_touches_the_thread(self):
        from practorum.chat import side_question
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("claude-code", cwd="/repo")
            store.set_meta(cid, session_id="s1")
            store.append(cid, {"event": "user", "text": "main"})
            before = store.messages(cid)
            eng = Recorder(reply="it is X")
            self.assertEqual(side_question(store, cid, "what is X?", eng), "it is X")
            call = eng.calls[0]
            self.assertEqual((call["resume_id"], call["fork"], call["autonomy"], call["cwd"]), ("s1", True, "off", "/repo"))
            self.assertEqual(store.messages(cid), before)
            self.assertEqual(store.meta(cid)["session_id"], "s1")
            side_question(store, cid, "and Y?", eng)   # a follow-up goes on in the side chat's own session
            self.assertEqual((eng.calls[1]["resume_id"], eng.calls[1]["fork"]), ("s1-fork", False))
            side = [json.loads(x) for x in (store._dir(cid) / "side.jsonl").read_text().splitlines()]
            self.assertEqual([r["event"] for r in side], ["user", "usage", "agent_message", "turn_done"] * 2)
            self.assertEqual(side[-1]["session"], "s1-fork")
            self.assertIsNone(getattr(eng, "ask", None), "its questions could not reach the thread")


    def test_a_side_question_takes_images_and_files(self):
        from practorum.chat import side_question
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(d)
            cid = store.new("claude-code", cwd="/repo")
            pic, notes = str(store._dir(cid) / "attachments/a.png"), str(store._dir(cid) / "attachments/n.txt")
            eng = _Recorder()
            side_question(store, cid, "what is in these?", eng, attachments=[pic, notes])
            call = eng.calls[0]
            self.assertEqual(call["attachments"], [pic, notes], "images go to the CLI as images")
            self.assertIn(f"- {notes}", call["prompt"])
            side = [json.loads(x) for x in (store._dir(cid) / "side.jsonl").read_text().splitlines()]
            self.assertEqual(side[0]["attachments"], [pic, notes])
            self.assertEqual(store.messages(cid), [], "nothing enters the thread")


class EffortPerEngineTest(unittest.TestCase):
    def test_effort_is_passed_only_when_the_engine_takes_it(self):
        from practorum.engine.cli_agent import chat_argv
        claude = chat_argv("claude-code", None, "low", False, effort="max")
        self.assertEqual(claude[claude.index("--effort") + 1], "max")
        self.assertIn("xhigh", chat_argv("claude-code", None, "low", False, effort="xhigh"))
        self.assertFalse(any("model_reasoning_effort" in a for a in chat_argv("codex", None, "low", False, effort="max")), "codex has no max")
        self.assertIn("model_reasoning_effort=minimal", chat_argv("codex", None, "low", False, effort="minimal"))
        self.assertNotIn("--effort", chat_argv("claude-code", None, "low", False, effort="minimal"), "claude has no minimal")
        self.assertNotIn("--effort", chat_argv("claude-code", None, "low", False, effort="max; rm -rf /"))


class RetiredModelTest(unittest.TestCase):
    def test_a_retired_model_runs_as_its_replacement_in_runs_loops_and_automations_too(self):
        from practorum.engine import cli_agent
        from practorum.engine.cli_agent import CLAUDE_CODE, CliAgentEngine, fallback_for
        listed = json.loads((Path(__file__).resolve().parents[1] / "desktop/ui/src/lib/models.json").read_text())
        want = {m["id"]: m["deprecated"] for e, ms in listed.items() if isinstance(ms, list) for m in ms if m.get("deprecated")}
        self.assertEqual(cli_agent.RETIRED, want, "keep in step with desktop/ui/src/lib/models.json")
        self.assertEqual(CliAgentEngine(CLAUDE_CODE, model="claude-opus-4-5").model, "claude-opus-5-5")
        self.assertEqual(CliAgentEngine(CLAUDE_CODE, model="claude-sonnet-5-5").model, "claude-sonnet-5-5")
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PRACTORUM_STATE": d}):
            Path(d, "fallback-models.json").write_text(json.dumps({"chat": "claude-sonnet-4-5,claude-haiku-5-5"}))
            self.assertEqual(fallback_for("chat"), "claude-sonnet-5-5,claude-haiku-5-5")


class CodexRetiredTest(unittest.TestCase):
    def test_a_codex_model_past_its_retirement_runs_as_its_catalog_upgrade(self):
        from practorum.engine.cli_agent import CODEX, CLAUDE_CODE, CliAgentEngine, codex_retired
        up = lambda to, at: {"model": to, "migration_markdown": "Meet it", "retirement_at": at}
        models = [{"slug": "gpt-old", "upgrade": up("gpt-new", "2020-01-01T00:00:00Z")},
                  {"slug": "gpt-ms", "upgrade": up("gpt-new", 1_000_000_000_000)},
                  {"slug": "gpt-later", "upgrade": up("gpt-new", "2999-01-01")},      # only offered: not retired yet
                  {"slug": "gpt-offer", "upgrade": up("gpt-new", None)},
                  {"slug": "gpt-bad", "upgrade": up("gpt new; rm -rf /", "2020-01-01")},
                  {"slug": "gpt-self", "upgrade": up("gpt-self", "2020-01-01")}, "not a model", {"slug": "x", "upgrade": "gpt-new"}]
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"CODEX_HOME": d}):
            Path(d, "models_cache.json").write_text(json.dumps({"models": models}))
            self.assertEqual(codex_retired(), {"gpt-old": "gpt-new", "gpt-ms": "gpt-new"})
            self.assertEqual(CliAgentEngine(CODEX, model="gpt-old").model, "gpt-new")
            self.assertEqual(CliAgentEngine(CODEX, model="gpt-later").model, "gpt-later")
            self.assertEqual(CliAgentEngine(CLAUDE_CODE, model="gpt-old").model, "gpt-old", "Codex's catalog is Codex's only")
            Path(d, "models_cache.json").write_text("{not json")
            self.assertEqual(codex_retired(), {})


class FallbackModelTest(unittest.TestCase):
    def test_claude_gets_its_fallback_models_and_codex_none(self):
        from practorum.engine.cli_agent import chat_argv, fallback_for
        argv = chat_argv("claude-code", None, "low", False, fallback="claude-sonnet-5-5")
        self.assertEqual(argv[argv.index("--fallback-model") + 1], "claude-sonnet-5-5")
        self.assertNotIn("--fallback-model", chat_argv("codex", None, "low", False, fallback="claude-sonnet-5-5"))
        self.assertNotIn("--fallback-model", chat_argv("claude-code", None, "low", False, fallback="x --dangerously-skip-permissions"))
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PRACTORUM_STATE": d}):
            self.assertEqual(fallback_for("chat"), "")
            Path(d, "fallback-models.json").write_text(json.dumps({"chat": "claude-sonnet-5-5,claude-haiku-5-5", "build": "bad value!"}))
            self.assertEqual(fallback_for("chat"), "claude-sonnet-5-5,claude-haiku-5-5")
            self.assertEqual(fallback_for("build"), "", "a value that is not model ids is ignored")


def _jsonl(path: Path, lines) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join((x if isinstance(x, str) else json.dumps(x)) + "\n" for x in lines))
    return path


class ImportSessionTest(unittest.TestCase):
    """A session the claude or codex CLI stored on disk becomes a chat whose next turn continues it."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.home = Path(self.tmp.name) / "home"
        self.store = ChatStore(Path(self.tmp.name) / "chats")

    def tearDown(self):
        self.tmp.cleanup()

    def claude_file(self):
        return _jsonl(self.home / ".claude/projects/-Users-me-repo/aaaaaaaa-1111-4111-8111-000000000001.jsonl", [
            {"type": "summary", "summary": "old"},
            {"type": "user", "message": {"role": "user", "content": "fix the bug"}, "cwd": "/Users/me/repo", "sessionId": "aaaaaaaa-1111-4111-8111-000000000001",
             "uuid": "u1", "timestamp": "2026-12-01T10:00:00Z"},
            {"type": "assistant", "message": {"content": [{"type": "text", "text": "Looking."}]}, "uuid": "a1"},
            {"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}]}, "uuid": "a2"},
            {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": [
                {"type": "text", "text": "file.py"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0KGgo="}}]}]}, "uuid": "u2"},
            {"type": "assistant", "message": {"content": [{"type": "text", "text": "Fixed."}]}, "uuid": "a3"},
            "{not json",
            {"type": "user", "isMeta": True, "message": {"content": "<command-name>/clear</command-name>"}, "uuid": "m1"},
            {"type": "user", "isSidechain": True, "message": {"content": "a subagent's prompt"}, "uuid": "s1"},
            {"type": "user", "message": {"content": [{"type": "text", "text": "thanks"}]}, "uuid": "u3"},
            {"type": "assistant", "message": {"content": [{"type": "text", "text": "Welcome."}]}, "uuid": "a4"},
        ])

    def test_an_imported_claude_session_becomes_a_chat_that_resumes_it(self):
        from practorum.sessions import import_session, list_sessions
        f = self.claude_file()
        listed = list_sessions("claude-code", self.home)
        self.assertEqual([(x["session_id"], x["cwd"], x["prompt"]) for x in listed], [("aaaaaaaa-1111-4111-8111-000000000001", "/Users/me/repo", "fix the bug")])
        self.assertEqual(listed[0]["path"], str(f))
        cid = import_session(self.store, "claude-code", f, self.home)
        self.assertEqual(events(self.store, cid), ["turn_start", "user", "agent_message", "tool_call", "tool_result", "agent_message",
                                                   "turn_done", "turn_start", "user", "agent_message", "turn_done"])
        msgs = self.store.messages(cid)
        self.assertEqual([m["text"] for m in msgs if m["event"] == "user"], ["fix the bug", "thanks"])
        self.assertEqual(msgs[6].get("at"), "a3", "a rewind to the second message resumes after the first turn")
        self.assertEqual(msgs[3]["name"], "Bash")
        pics = msgs[4].get("images") or []
        self.assertTrue(len(pics) == 1 and Path(pics[0]).is_file() and str(self.store.root) in pics[0],
                        f"a picture in a tool result is kept as a file of the chat, not inline: {pics}")
        meta = self.store.meta(cid)
        self.assertEqual((meta["engine"], meta["session_id"], meta["fork"], meta["cwd"], meta["title"]),
                         ("claude-code", "aaaaaaaa-1111-4111-8111-000000000001", True, "/Users/me/repo", "fix the bug"))
        eng = Recorder()
        chat_turn(self.store, cid, "go on", eng)
        kw = {k: v for k, v in eng.calls[0].items() if k in ("resume_id", "fork")}
        self.assertEqual(kw, {"resume_id": "aaaaaaaa-1111-4111-8111-000000000001", "fork": True}, "the CLI's own session is continued in a fork")
        argv = chat_argv("claude-code", None, "high", False, kw["resume_id"], fork=kw["fork"])
        self.assertEqual(argv[argv.index("--resume") + 1], "aaaaaaaa-1111-4111-8111-000000000001")
        self.assertEqual(import_session(self.store, "claude-code", f, self.home), cid, "a second import opens the same chat")

    def test_a_session_deleted_while_listing_is_left_out(self):
        from unittest import mock
        from practorum import sessions
        f = self.claude_file()
        gone = f.with_name("aaaaaaaa-1111-4111-8111-000000000009.jsonl")
        gone.write_text(f.read_text())
        real = sessions._inside

        def inside(p, root):   # the CLI deletes this session right after it was looked at
            ok = real(p, root)
            if p == gone:
                gone.unlink()
            return ok
        with mock.patch.object(sessions, "_inside", inside):
            listed = sessions.list_sessions("claude-code", self.home)
        self.assertEqual([x["path"] for x in listed], [str(f)])

    def test_an_imported_codex_session_becomes_a_chat(self):
        from practorum.sessions import import_session, list_sessions
        item = lambda p: {"timestamp": "2026-12-01T10:00:00Z", "type": "response_item", "payload": p}
        f = _jsonl(self.home / ".codex/sessions/2026/12/01/rollout-2026-12-01T10-00-00-bbbbbbbb-2222-4222-8222-000000000002.jsonl", [
            {"type": "session_meta", "payload": {"id": "bbbbbbbb-2222-4222-8222-000000000002", "cwd": "/Users/me/repo", "timestamp": "2026-12-01T10:00:00Z"}},
            item({"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "rules"}]}),
            item({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<environment_context>cwd</environment_context>"}]}),
            item({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "add a test"}]}),
            item({"type": "reasoning", "summary": [], "encrypted_content": "x"}),
            item({"type": "function_call", "name": "shell", "arguments": "{\"command\": [\"ls\"]}", "call_id": "c1"}),
            item({"type": "function_call_output", "call_id": "c1", "output": "a.py"}),
            item({"type": "custom_tool_call", "name": "apply_patch", "input": "*** Begin Patch", "call_id": "c2"}),
            item({"type": "custom_tool_call_output", "call_id": "c2", "output": [{"type": "input_text", "text": "Done"}]}),
            item({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Added."}]}),
        ])
        listed = list_sessions("codex", self.home)
        self.assertEqual([(x["session_id"], x["cwd"], x["prompt"]) for x in listed], [("bbbbbbbb-2222-4222-8222-000000000002", "/Users/me/repo", "add a test")])
        cid = import_session(self.store, "codex", f, self.home)
        self.assertEqual(events(self.store, cid), ["turn_start", "user", "tool_call", "tool_result", "tool_call", "tool_result",
                                                   "agent_message", "turn_done"])
        msgs = self.store.messages(cid)
        self.assertEqual((msgs[4]["output"] if "output" in msgs[4] else "", msgs[5]["output"]), ("", "Done"))
        meta = self.store.meta(cid)
        self.assertEqual((meta["engine"], meta["session_id"], meta["fork"]), ("codex", "bbbbbbbb-2222-4222-8222-000000000002", True))

    def test_only_a_file_in_the_clis_own_sessions_folder_is_read(self):
        from practorum.sessions import import_session, list_sessions
        self.claude_file()
        outside = _jsonl(Path(self.tmp.name) / "elsewhere/aaaaaaaa-1111-4111-8111-000000000001.jsonl", [{"type": "user", "message": {"content": "hi"}, "sessionId": "x"}])
        for kind, path in (("claude-code", outside), ("codex", self.home / ".claude/projects/-Users-me-repo/aaaaaaaa-1111-4111-8111-000000000001.jsonl"),
                           ("claude-code", self.home / ".claude/projects/../projects/-Users-me-repo/nope.jsonl"), ("bogus", outside)):
            with self.assertRaises(ValueError):
                import_session(self.store, kind, path, self.home)
        link = self.home / ".claude/projects/-Users-me-repo/link.jsonl"
        link.symlink_to(outside)
        with self.assertRaises(ValueError):
            import_session(self.store, "claude-code", link, self.home)
        self.assertEqual(len(list_sessions("claude-code", self.home)), 1, "a link out of the folder is not listed")
        self.assertEqual(self.store.list(), [])


    def test_only_a_session_id_the_cli_makes_is_resumed(self):
        from practorum.sessions import import_session, list_sessions
        proj = self.home / ".claude/projects/-Users-me-repo"
        bad = [_jsonl(proj / "--dangerously-skip-permissions.jsonl", [{"type": "user", "message": {"content": "hi"}, "cwd": "/r"}]),
               _jsonl(self.home / ".codex/sessions/2026/12/01/rollout-x.jsonl", [
                   {"type": "session_meta", "payload": {"id": "-c sandbox=none", "cwd": "/r"}},
                   {"type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]}}])]
        self.assertEqual(list_sessions("claude-code", self.home) + list_sessions("codex", self.home), [])
        for kind, f in zip(("claude-code", "codex"), bad):
            with self.assertRaises(ValueError):
                import_session(self.store, kind, f, self.home)
        self.assertEqual(self.store.list(), [])

    def test_listing_reads_at_most_the_head_of_a_file_and_leaves_out_one_too_big_to_import(self):
        import builtins
        from practorum import sessions
        proj = self.home / ".claude/projects/-Users-me-repo"
        _jsonl(proj / "dddddddd-4444-4444-8444-000000000004.jsonl", ["x" * (3 * sessions.HEAD_BYTES)])   # one long line
        most = [0]

        class Spy:
            def __init__(self, f): self.f = f
            def __enter__(self): return self
            def __exit__(self, *a): self.f.close()
            def readline(self, n=-1):
                line = self.f.readline(n)
                most[0] = max(most[0], len(line))
                return line
            def __iter__(self):
                while line := self.readline():
                    yield line
        with mock.patch.object(sessions, "open", lambda *a, **k: Spy(builtins.open(*a, **k)), create=True):
            self.assertEqual(sessions.list_sessions("claude-code", self.home), [])
        self.assertLessEqual(most[0], sessions.HEAD_BYTES + 1, "a line longer than the head is not read whole")
        self.claude_file()
        with mock.patch.object(sessions, "FILE_MAX", 100):
            self.assertEqual(sessions.list_sessions("claude-code", self.home), [], "a file too big to import is not listed")

    def test_an_import_that_fails_halfway_leaves_no_chat(self):
        from practorum import sessions
        f = self.claude_file()
        with mock.patch.object(sessions, "_keep_images", side_effect=RuntimeError("disk full")):
            with self.assertRaises(ValueError):
                sessions.import_session(self.store, "claude-code", f, self.home)
        self.assertEqual(self.store.list(), [])

    def test_an_odd_file_is_skipped_in_the_list_and_refused_on_import(self):
        from practorum.sessions import import_session, list_sessions
        self.claude_file()
        proj = self.home / ".claude/projects/-Users-me-repo"
        odd = [_jsonl(proj / "11111111-1111-4111-8111-111111111111.jsonl", ["[" * 100_000]),   # RecursionError in json
               _jsonl(proj / "22222222-2222-4222-8222-222222222222.jsonl", [{"type": "user", "message": "a string"}])]  # AttributeError
        self.assertEqual([x["prompt"] for x in list_sessions("claude-code", self.home)], ["fix the bug"])
        for f in odd:
            with self.assertRaises(ValueError):
                import_session(self.store, "claude-code", f, self.home)


class ImportSessionCliTest(unittest.TestCase):
    def test_the_cli_lists_and_imports_and_refuses_in_one_line(self):
        import contextlib
        import io
        from practorum import cli
        with tempfile.TemporaryDirectory() as d:
            home = Path(d) / "home"
            f = _jsonl(home / ".claude/projects/-r/cccccccc-9999-4999-8999-000000000009.jsonl", [{"type": "user", "message": {"content": "hello"}, "cwd": "/r"}])
            with mock.patch.object(Path, "home", return_value=home):
                out, err = io.StringIO(), io.StringIO()
                with contextlib.redirect_stdout(out):
                    self.assertEqual(cli.main(["import-session", "--store", d + "/chats", "--kind", "claude-code"]), 0)
                self.assertEqual([x["session_id"] for x in json.loads(out.getvalue())], ["cccccccc-9999-4999-8999-000000000009"])
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    self.assertEqual(cli.main(["import-session", "--store", d + "/chats", "--kind", "claude-code", "--file", str(f)]), 0)
                cid = json.loads(out.getvalue())["id"]
                self.assertEqual(ChatStore(d + "/chats").meta(cid)["session_id"], "cccccccc-9999-4999-8999-000000000009")
                with contextlib.redirect_stderr(err):
                    self.assertEqual(cli.main(["import-session", "--store", d + "/chats", "--kind", "codex", "--file", str(f)]), 2)
                self.assertIn("not a session file", err.getvalue())


class MetaLockTest(unittest.TestCase):
    def test_set_meta_keeps_every_writers_change_and_waits_for_the_apps_lock(self):
        import fcntl
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(Path(d))
            cid = store.new("claude-code")
            ts = [threading.Thread(target=lambda i=i: [store.set_meta(cid, **{f"k{i}_{j}": j}) for j in range(25)]) for i in range(8)]
            [t.start() for t in ts]
            [t.join() for t in ts]
            self.assertEqual(sum(k.startswith("k") for k in store.meta(cid)), 8 * 25, "no change is lost")
            self.assertEqual(sorted(p.name for p in store._dir(cid).iterdir()), ["messages.jsonl", "meta.json"], "no temp file left")
            # the app (update_meta in chat_tools.rs) holds the same lock on the chat's folder while it changes meta.json
            fd = os.open(store._dir(cid), os.O_RDONLY)
            fcntl.flock(fd, fcntl.LOCK_EX)
            t = threading.Thread(target=lambda: store.set_meta(cid, late=1))
            t.start()
            time.sleep(0.2)
            self.assertTrue(t.is_alive(), "it waits while the app changes meta.json")
            os.close(fd)
            t.join()
            self.assertEqual(store.meta(cid)["late"], 1)
