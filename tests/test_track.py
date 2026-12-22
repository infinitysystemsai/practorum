"""A track's orchestrator tools (practorum/track_mcp.py), their wiring into the orchestrator chat, and the
subagent records of the claude stream."""
import io
import json
import os
import queue
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import track_mcp as wm
from tests import private_state as setUpModule   # noqa: F401  never the real state folder
from practorum.chat import ChatStore, chat_turn
from practorum.engine import cli_agent
from practorum.engine.cli_agent import ASK, CLAUDE_CODE, CODEX, WS, CliAgentEngine

ROOT = Path(__file__).resolve().parents[1]


def _lines(p):
    p = Path(p)
    return [json.loads(x) for x in p.read_text().splitlines() if x.strip()] if p.exists() else []


class Server:
    def __init__(self, argv):
        self.proc = subprocess.Popen(argv, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.out: queue.Queue = queue.Queue()
        threading.Thread(target=lambda: [self.out.put(json.loads(x)) for x in self.proc.stdout], daemon=True).start()
        self.n = 0

    def call(self, name, args=None, timeout=10) -> dict:
        self.n += 1
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": "tools/call",
                                          "params": {"name": name, "arguments": args or {}}}) + "\n")
        self.proc.stdin.flush()
        return self.out.get(timeout=timeout)["result"]

    def close(self):
        if self.proc.poll() is None:
            self.proc.stdin.close()
            self.proc.wait(5)


def text(result) -> str:
    return result["content"][0]["text"]


class TrackToolsTest(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.ws = self.dir / "ws"
        self.ws.mkdir()
        self.chats = self.dir / "chats"
        self.chats.mkdir()
        self.meta({"id": "abc", "name": "W", "repo": str(self.dir), "approve_plan": True, "max_parallel": 2, "max_per_day": 3})

    def meta(self, m):
        (self.ws / "meta.json").write_text(json.dumps(m))

    def server(self, wait=10) -> Server:
        s = Server([sys.executable, "-I", str(ROOT / "practorum" / "track_mcp.py"), "--dir", str(self.ws),
                    "--chats", str(self.chats), "--wait", str(wait)])
        self.addCleanup(s.close)
        return s

    def app(self, answer):
        """The app: takes each request, checks it, answers it and records the work, as the desktop core does."""
        seen = []

        def loop():
            req = self.ws / "requests"
            end = time.monotonic() + 10
            while time.monotonic() < end and not seen:
                for f in sorted(req.glob("*.json")) if req.is_dir() else []:
                    taken = f.with_suffix(".taken")
                    f.rename(taken)
                    r = json.loads(taken.read_text())
                    seen.append(r)
                    got = answer(r)
                    if got.get("ok"):
                        with (self.ws / "work.jsonl").open("a") as w:
                            w.write(json.dumps({"at": time.time(), "kind": got["kind"], "id": got["id"], "title": r["title"]}) + "\n")
                    (self.ws / "responses").mkdir(exist_ok=True)
                    (self.ws / "responses" / f"{r['id']}.json").write_text(json.dumps(got))
                    taken.unlink()
                time.sleep(0.05)
        t = threading.Thread(target=loop, daemon=True)
        t.start()
        return seen, t

    def test_it_lists_the_tools(self):
        s = self.server()
        s.n += 1
        s.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": s.n, "method": "tools/list"}) + "\n")
        s.proc.stdin.flush()
        names = [t["name"] for t in s.out.get(timeout=10)["result"]["tools"]]
        self.assertEqual(names, ["start_run", "start_chat", "list_work", "read_status", "add_task", "update_task", "note",
                                 "open_logbook", "update_logbook", "logbook_note", "request_review", "tell_user", "write_plan", "publish_insights", "record_experiment"])
        self.assertEqual(tuple(names), cli_agent.WS_TOOLS)
        run = next(t for t in wm.TOOLS if t["name"] == "start_run")
        self.assertEqual(list(run["inputSchema"]["properties"]), ["brief", "task"], "no approval or sandbox switch to ask for")

    def test_the_server_started_by_path_keeps_a_tasks_links_and_answers_every_call(self):
        s = self.server()
        self.assertEqual(text(s.call("add_task", {"title": "Login", "links": ["https://github.com/acme/web/issues/42"]})), "Added task Task 1")
        self.assertEqual(json.loads((self.ws / "tasks.json").read_text())["tasks"][0]["links"],
                         [{"url": "https://github.com/acme/web/issues/42", "source": "github"}])
        with mock.patch.object(wm, "call_tool", side_effect=KeyError("boom")):   # a tool that breaks still answers
            out = []
            wm.serve(wm.Track(str(self.ws), str(self.chats), 1), io.StringIO(json.dumps(
                {"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "note", "arguments": {}}}) + "\n"),
                type("W", (), {"write": lambda self, t: out.append(t), "flush": lambda self: None})())
            for _ in range(100):
                if out:
                    break
                time.sleep(0.02)
        self.assertEqual(json.loads(out[0])["error"]["code"], -32603)

    def test_tasks_and_the_logbook_are_files_and_every_call_is_recorded(self):
        s = self.server()
        self.assertEqual(text(s.call("add_task", {"title": "Fix login"})), "Added task Task 1")
        self.assertEqual(text(s.call("add_task", {"title": "Docs", "state": "waiting"})), "Added task Task 2")
        self.assertTrue(s.call("add_task", {"title": "x", "state": "nope"})["isError"])
        self.assertTrue(s.call("add_task", {})["isError"])
        self.assertEqual(text(s.call("update_task", {"id": "t1", "state": "done", "note": "merged"})), "Updated task Task 1")
        self.assertTrue(s.call("update_task", {"id": "t9", "state": "done"})["isError"])
        self.assertEqual(text(s.call("note", {"text": "Use the v2 API"})), "Noted in the logbook")
        tasks = json.loads((self.ws / "tasks.json").read_text())["tasks"]
        self.assertEqual([(t["id"], t["state"], t["note"]) for t in tasks], [("t1", "done", "merged"), ("t2", "waiting", "")])
        self.assertEqual([r["text"] for r in _lines(self.ws / "logbook.jsonl")], ["Use the v2 API"])
        acts = _lines(self.ws / "actions.jsonl")
        self.assertEqual([(a["tool"], a["ok"]) for a in acts], [("add_task", True), ("add_task", True), ("add_task", False),
                         ("add_task", False), ("update_task", True), ("update_task", False), ("note", True)])
        self.assertEqual(acts[0]["args"], {"title": "Fix login"})

    def call(self, name, args=None):
        """A tool call in this process, as the server makes it."""
        out = wm.call_tool(wm.Track(self.ws, self.chats, 2), name, args or {})
        return out["content"][0]["text"], not out.get("isError")

    def test_logbooks_have_state_estimate_tasks_and_history(self):
        self.call("add_task", {"title": "Export CSV"})
        self.assertEqual(self.call("open_logbook", {"title": "Export", "about": "CSV and JSON export", "tasks": ["Task 1"], "estimate": 10}),
                         ("Opened logbook L1", True))
        self.assertEqual(self.call("open_logbook", {"title": "Docs"}), ("Opened logbook L2", True))
        self.assertEqual(self.call("logbook_note", {"id": "L1", "text": "Picked the streaming writer"}), ("Noted in L1", True))
        self.assertEqual(self.call("update_logbook", {"id": "l1", "state": "done", "estimate": 100, "text": "Shipped"}), ("Updated L1", True))
        led = json.loads((self.ws / "logbooks" / "L1.json").read_text())
        self.assertEqual((led["title"], led["about"], led["state"], led["estimate"], led["tasks"], led["kind"]),
                         ("Export", "CSV and JSON export", "done", 100, ["t1"], "logbook"))
        self.assertEqual([h["text"] for h in led["history"]], ["Opened", "Picked the streaming writer", "Shipped"])
        self.assertEqual((led["history"][-1]["state"], led["history"][-1]["estimate"]), ("done", 100))
        # refused, and nothing changes
        for args in ({"id": "L1", "state": "finished"}, {"id": "L1", "estimate": 101}, {"id": "L1", "tasks": ["Task 9"]}, {"id": "L7", "text": "x"}):
            self.assertFalse(self.call("update_logbook", args)[1], args)
        self.assertFalse(self.call("open_logbook", {"title": "x", "tasks": ["t9"]})[1])
        self.assertFalse(self.call("open_logbook", {})[1])
        self.assertEqual(json.loads((self.ws / "logbooks" / "L1.json").read_text()), led)
        self.assertEqual(sorted(p.name for p in (self.ws / "logbooks").iterdir()), ["L1.json", "L2.json"])
        # documents it cites: paths inside the repository only
        self.assertTrue(self.call("update_logbook", {"id": "L2", "docs": ["docs/guide.md", "README.md"]})[1])
        self.assertEqual(json.loads((self.ws / "logbooks" / "L2.json").read_text())["docs"], ["docs/guide.md", "README.md"])
        for bad in (["../secret"], ["/etc/passwd"], "docs", ["x"] * 30):
            self.assertFalse(self.call("update_logbook", {"id": "L2", "docs": bad})[1], bad)
        # note() keeps writing the general logbook
        self.assertEqual(self.call("note", {"text": "Use v2"}), ("Noted in the logbook", True))
        self.assertEqual([r["text"] for r in _lines(self.ws / "logbook.jsonl")], ["Use v2"])

    def test_start_run_with_a_task_id_links_the_work(self):
        self.call("add_task", {"title": "Export CSV"})
        out, ok = self.call("start_run", {"brief": "Add CSV export", "task": "Task 7"})
        self.assertFalse(ok)
        self.assertIn("No task Task 7", out)
        self.assertFalse((self.ws / "requests").exists() and any((self.ws / "requests").iterdir()), "refused before any request")
        seen, t = self.app(lambda r: {"ok": True, "kind": "run", "id": str(self.dir / "repo/.practorum/run-1"), "approval": True})
        out = text(self.server().call("start_run", {"brief": "Add CSV export", "task": "Task 1"}))
        t.join(5)
        self.assertIn("Started run", out)
        self.assertEqual(seen[0]["task"], "t1")
        task = json.loads((self.ws / "tasks.json").read_text())["tasks"][0]
        self.assertEqual(task["state"], "in_progress")

    def test_a_promise_logbook_groups_runs_and_requests_a_read_only_review(self):
        run = str(self.dir / "repo/.practorum/run-1")
        with (self.ws / "work.jsonl").open("a") as w:
            w.write(json.dumps({"at": time.time(), "kind": "run", "id": run, "title": "CSV export"}) + "\n")
        out, ok = self.call("open_logbook", {"title": "Ship CSV export", "kind": "goal", "outcome": "Users export any table as CSV",
                                            "plan": "One run for the writer, one for the button", "validation": "An e2e test downloads a CSV"})
        self.assertEqual((out, ok), ("Opened logbook L1", True))
        self.assertTrue(self.call("update_logbook", {"id": "L1", "evidence": [run]})[1])
        self.assertFalse(self.call("update_logbook", {"id": "L1", "evidence": ["/not/started/here"]})[1], "evidence is work of this track")
        led = json.loads((self.ws / "logbooks" / "L1.json").read_text())
        self.assertEqual((led["kind"], led["outcome"], led["evidence"]), ("goal", "Users export any table as CSV", [run]))
        self.call("open_logbook", {"title": "Plain"})
        self.assertFalse(self.call("request_review", {"logbook": "L2"})[1], "only a goal is reviewed")
        seen, t = self.app(lambda r: {"ok": True, "kind": "chat", "id": "abc9"})
        out = text(self.server().call("request_review", {"logbook": "L1"}))
        t.join(5)
        self.assertIn("Started chat", out)
        r = seen[0]
        self.assertEqual((r["tool"], r["review"]), ("start_chat", "L1"))
        for part in ("Users export any table as CSV", "An e2e test downloads a CSV", run, "read-only", "VERDICT"):
            self.assertIn(part, r["text"])

    def test_update_task_takes_a_task_n_id(self):
        self.assertEqual(self.call("add_task", {"title": "Export"}), ("Added task Task 1", True))
        self.assertEqual(self.call("update_task", {"id": "Task 1", "state": "done"}), ("Updated task Task 1", True))
        self.assertEqual(self.call("update_task", {"id": "t1", "note": "merged"}), ("Updated task Task 1", True))
        self.assertFalse(self.call("update_task", {"id": "Task 2", "state": "done"})[1])
        task = json.loads((self.ws / "tasks.json").read_text())["tasks"][0]
        self.assertEqual((task["id"], task["state"], task["note"]), ("t1", "done", "merged"), "stored ids stay tN")

    def test_a_task_takes_a_stage_and_an_outcome(self):
        self.assertEqual(self.call("add_task", {"title": "GHSA-1 in lodash", "stage": "triage"}), ("Added task Task 1", True))
        self.assertEqual(self.call("update_task", {"id": "Task 1", "stage": "confirm", "outcome": "not-affected"}), ("Updated task Task 1", True))
        for bad in ({"id": "Task 1", "stage": "ship"}, {"id": "Task 1", "outcome": "maybe"}, {"id": "Task 1", "stage": 3}):
            self.assertFalse(self.call("update_task", bad)[1], bad)
        self.assertFalse(self.call("add_task", {"title": "x", "outcome": "later"})[1])
        tasks = json.loads((self.ws / "tasks.json").read_text())["tasks"]
        self.assertEqual([(t["id"], t["stage"], t["outcome"]) for t in tasks], [("t1", "confirm", "not-affected")])
        props = next(t for t in wm.TOOLS if t["name"] == "update_task")["inputSchema"]["properties"]
        self.assertEqual((props["stage"]["enum"], props["outcome"]["enum"]), (list(wm.TASK_STAGES), list(wm.TASK_OUTCOMES)))
        self.assertEqual(wm.TASK_STAGES, ("triage", "plan", "fix", "validate", "confirm"))
        self.assertEqual(wm.TASK_OUTCOMES, ("fixed", "accept-risk", "defer", "not-affected", "wont-fix"))

    def test_a_task_plan_is_a_markdown_file(self):
        self.call("add_task", {"title": "Export"})
        self.assertEqual(self.call("write_plan", {"task": "Task 1", "markdown": "# Plan\n\n1. Writer\n2. Button"}), ("Wrote the plan of Task 1", True))
        self.assertEqual((self.ws / "plans" / "t1.md").read_text(), "# Plan\n\n1. Writer\n2. Button")
        self.assertTrue(json.loads((self.ws / "tasks.json").read_text())["tasks"][0]["plan"])
        self.assertFalse(self.call("write_plan", {"task": "Task 9", "markdown": "x"})[1])
        self.assertFalse(self.call("write_plan", {"task": "Task 1", "markdown": "x" * 100_001})[1])
        self.assertFalse(self.call("write_plan", {"task": "Task 1", "markdown": " "})[1])
        self.assertEqual(sorted(p.name for p in (self.ws / "plans").iterdir()), ["t1.md"])

    def test_an_experiment_record_computes_delta_and_checks_direction(self):
        up = {"name": "cache", "metric": "req/s", "baseline": 100, "value": 112, "noise": 5, "goal": 110, "direction": "up", "cost_usd": 0.4, "kept": True}
        self.assertEqual(self.call("record_experiment", up), ("Recorded experiment cache: req/s 100 to 112 (+12), beats the noise, meets the goal", True))
        down = {"name": "lazy", "metric": "ms", "baseline": 80, "value": 78, "noise": 3, "goal": 60, "direction": "down"}
        self.assertTrue(self.call("record_experiment", down)[1])
        a, b = _lines(self.ws / "experiments.jsonl")
        self.assertEqual((a["delta"], a["beats_noise"], a["beats_goal"], a["kept"], a["cost_usd"]), (12, True, True, True, 0.4))
        self.assertEqual((b["delta"], b["beats_noise"], b["beats_goal"], b["kept"]), (-2, False, False, False))
        for bad in ({**up, "metric": ""}, {**up, "value": "fast"}, {**up, "direction": "sideways"}, {**up, "baseline": None}):
            self.assertFalse(self.call("record_experiment", bad)[1], bad)
        self.assertEqual(len(_lines(self.ws / "experiments.jsonl")), 2)

    def test_an_experiment_limit_is_the_worst_value_still_accepted(self):
        up = {"name": "a", "metric": "req/s", "baseline": 100, "value": 95, "limit": 90, "direction": "up"}
        self.assertEqual(self.call("record_experiment", up), ("Recorded experiment a: req/s 100 to 95 (-5), within the noise, within the limit", True))
        self.assertIn("past the limit", self.call("record_experiment", {**up, "value": 89})[0])
        down = {"name": "b", "metric": "ms", "baseline": 80, "value": 99, "limit": 100, "direction": "down"}
        self.assertIn("within the limit", self.call("record_experiment", down)[0])
        self.assertIn("past the limit", self.call("record_experiment", {**down, "value": 101})[0])
        self.assertNotIn("limit", self.call("record_experiment", {**down, "limit": None})[0])
        got = [r.get("within_limit") for r in _lines(self.ws / "experiments.jsonl")]
        self.assertEqual(got, [True, False, True, False, None])

    def test_insights_are_validated_and_saved(self):
        doc = {"version": 1, "blocks": [
            {"kind": "number", "title": "Open bugs", "value": 12, "unit": "bugs", "note": "down from 20"},
            {"kind": "flow", "title": "Pipeline", "steps": [{"label": "Triage", "value": 4}, {"label": "Fix", "value": 2}]},
            {"kind": "bars", "title": "Failures by suite", "bars": [{"label": "api", "value": 3}, {"label": "ui", "value": 1}]},
            {"kind": "list", "title": "Next", "items": ["Fix the CSV test", "Bump the parser"]},
            {"kind": "text", "title": "Summary", "text": "CI is green two days in a row."}]}
        self.assertEqual(self.call("publish_insights", {"doc": doc}), ("Published 5 insight blocks", True))
        saved = json.loads((self.ws / "insights.json").read_text())
        self.assertEqual(saved["blocks"], doc["blocks"])
        self.assertIsInstance(saved["at"], float)
        bad = [({"version": 1, "blocks": [{"kind": "pie", "title": "x"}]}, "blocks[0].kind"),
               ({"version": 1, "blocks": [{"kind": "text", "text": "x"}]}, "blocks[0].title"),
               ({"version": 1, "blocks": [{"kind": "list", "title": "x", "items": ["a"] * 51}]}, "blocks[0].items"),
               ({"version": 1, "blocks": [{"kind": "number", "title": "x", "value": "12"}]}, "blocks[0].value"),
               ({"version": 1, "blocks": [{"kind": "text", "title": "x", "text": "y", "html": "<b>"}]}, "blocks[0].html"),
               ({"version": 2, "blocks": []}, "version"),
               ({"version": 1, "blocks": [doc["blocks"][0]] * 31}, "blocks")]
        for d, field in bad:
            said, ok = self.call("publish_insights", {"doc": d})
            self.assertFalse(ok, d)
            self.assertIn(field, said)
        self.assertEqual(json.loads((self.ws / "insights.json").read_text())["blocks"], doc["blocks"], "a refused doc writes nothing")

    def test_a_task_keeps_its_links_with_their_source(self):
        self.assertTrue(self.call("add_task", {"title": "Login", "links": ["https://github.com/acme/web/issues/42", "https://example.com/x"]})[1])
        t = json.loads((self.ws / "tasks.json").read_text())["tasks"][0]
        self.assertEqual(t["links"], [{"url": "https://github.com/acme/web/issues/42", "source": "github"}, {"url": "https://example.com/x", "source": "link"}])
        self.assertTrue(self.call("update_task", {"id": "Task 1", "links": ["https://acme.sentry.io/issues/5/"]})[1])
        self.assertEqual(json.loads((self.ws / "tasks.json").read_text())["tasks"][0]["links"], [{"url": "https://acme.sentry.io/issues/5/", "source": "sentry"}])
        for bad in (["javascript:alert(1)"], ["ftp://x"], "https://github.com/a/b/issues/1", ["https://x.test/" + "a" * 600], ["https://x.test/a"] * 21):
            self.assertFalse(self.call("update_task", {"id": "Task 1", "links": bad})[1], bad)

    def test_tell_user_appends_and_returns_at_once(self):
        t0 = time.monotonic()
        self.assertEqual(self.call("tell_user", {"text": "The export run failed: the CSV test times out. I started a fix."}), ("Told the user", True))
        self.assertLess(time.monotonic() - t0, 1)
        self.assertFalse(self.call("tell_user", {"text": "  "})[1])
        self.call("tell_user", {"text": "x" * 9000})
        msgs = _lines(self.ws / "messages.jsonl")
        self.assertEqual([m["text"][:14] for m in msgs], ["The export run", "xxxxxxxxxxxxxx"])
        self.assertEqual(len(msgs[1]["text"]), 4000)
        self.assertIsInstance(msgs[0]["at"], float)

    def test_start_run_goes_through_the_app_and_keeps_plan_approval(self):
        seen, t = self.app(lambda r: {"ok": True, "kind": "run", "id": str(self.dir / "repo/.practorum/run-1"), "approval": True})
        s = self.server()
        # the agent tries to switch approval off: the request carries only the brief
        out = text(s.call("start_run", {"brief": "Add a health page", "approve": False, "sandbox": False}))
        t.join(5)
        self.assertIn("waits for the user's approval", out)
        self.assertEqual(set(seen[0]), {"id", "tool", "text", "title", "at"})
        self.assertEqual((seen[0]["tool"], seen[0]["text"]), ("start_run", "Add a health page"))
        work = json.loads(text(s.call("list_work")))
        self.assertEqual(len(work["work"]), 1)
        self.assertTrue(work["plan_approval"])
        self.assertEqual(work["limits"], {"max_parallel": 2, "max_per_day": 3})
        self.assertEqual(_lines(self.ws / "actions.jsonl")[0]["args"], {"brief": "Add a health page", "approve": False, "sandbox": False})

    def test_a_refusal_from_the_app_is_said(self):
        self.app(lambda r: {"ok": False, "error": "this folder is not trusted"})
        out = self.server().call("start_chat", {"prompt": "Look at the flaky test"})
        self.assertTrue(out["isError"])
        self.assertIn("not trusted", text(out))
        self.assertFalse((self.ws / "work.jsonl").exists())

    def work(self, *items):
        with (self.ws / "work.jsonl").open("a") as f:
            for it in items:
                f.write(json.dumps(it) + "\n")

    def awaiting_run(self, name) -> str:
        sp = self.dir / name
        (sp / "sessions" / "orch").mkdir(parents=True)
        (sp / "sessions" / "orch" / "records.jsonl").write_text(json.dumps({"ts": "1", "event": "plan_ready"}) + "\n")
        return str(sp)

    def test_the_daily_limit_holds(self):
        self.meta({"max_parallel": 9, "max_per_day": 1})
        self.work({"at": time.time(), "kind": "chat", "id": "c1", "title": "x"},
                  {"at": time.time() - 3 * 86400, "kind": "chat", "id": "c0", "title": "old"})
        out = self.server(wait=1).call("start_run", {"brief": "more"})
        self.assertTrue(out["isError"])
        self.assertIn("daily limit", text(out))
        self.assertFalse((self.ws / "requests").exists(), "nothing was asked of the app")
        self.assertFalse(_lines(self.ws / "actions.jsonl")[0]["ok"])

    def test_the_parallel_limit_counts_work_still_going(self):
        self.meta({"max_parallel": 1, "max_per_day": 9})
        done = self.dir / "done-run"
        (done / "sessions" / "o").mkdir(parents=True)
        (done / "sessions" / "o" / "records.jsonl").write_text(json.dumps({"ts": "1", "event": "run_done"}) + "\n")
        self.work({"at": 1, "kind": "run", "id": str(done), "title": "finished"})
        ws = wm.Track(self.ws, self.chats, wait=0.2)
        self.assertIn("did not pick up", ws.start("start_run", "b")[1], "a finished run does not count")
        self.assertFalse(list((self.ws / "requests").glob("*")), "an unanswered request is taken back")
        self.work({"at": 1, "kind": "run", "id": self.awaiting_run("waiting"), "title": "plan waits"})
        # full: the request still goes to the app, which queues it until a slot frees
        self.assertIn("did not pick up", ws.start("start_run", "b")[1])
        def queue_it():   # the app's answer to a request it queued
            for _ in range(100):
                for f in (self.ws / "requests").glob("*.json"):
                    (self.ws / "responses").mkdir(exist_ok=True)
                    (self.ws / "responses" / f.name).write_text(json.dumps({"ok": True, "queued": True}))
                    f.rename(f.with_suffix(".queued"))
                    return
                time.sleep(0.02)
        t = threading.Thread(target=queue_it, daemon=True)
        t.start()
        ok, why = wm.Track(self.ws, self.chats, wait=3).start("start_run", "c")
        t.join(5)
        self.assertTrue(ok)
        self.assertIn("Queued", why)

    def test_queued_requests_count_toward_the_daily_limit_and_a_queued_start_leaves_its_task(self):
        self.meta({"max_parallel": 1, "max_per_day": 2})
        req = self.ws / "requests"
        req.mkdir()
        for n in (1, 2):
            (req / f"r-00000000000{n}.queued").write_text("{}")
        ok, why = wm.Track(self.ws, self.chats, wait=0.2).start("start_run", "b")
        self.assertFalse(ok)
        self.assertIn("daily limit", why)
        (req / "r-000000000002.queued").unlink()
        self.meta({"max_parallel": 1, "max_per_day": 9})
        self.call("add_task", {"title": "Export CSV"})

        def queue_it():
            for _ in range(100):
                for f in req.glob("*.json"):
                    (self.ws / "responses").mkdir(exist_ok=True)
                    (self.ws / "responses" / f.name).write_text(json.dumps({"ok": True, "queued": True}))
                    f.rename(f.with_suffix(".queued"))
                    return
                time.sleep(0.02)
        t = threading.Thread(target=queue_it, daemon=True)
        t.start()
        ok, why = wm.Track(self.ws, self.chats, wait=3).start("start_run", "c", task="t1")
        t.join(5)
        self.assertTrue(ok and "Queued" in why, why)
        self.assertEqual(json.loads((self.ws / "tasks.json").read_text())["tasks"][0]["state"], "todo", "moved only once it really starts")

    def test_run_and_chat_states(self):
        self.assertEqual(wm.run_state(self.awaiting_run("r1")), "awaiting")
        sp = Path(self.awaiting_run("r2"))
        (sp / "run.approved").write_text("1")
        self.assertEqual(wm.run_state(sp), "failed", "approved, but no engine runs it")
        c = self.chats / "c1"
        c.mkdir()
        (c / "messages.jsonl").write_text('{"event":"user"}\n{"event":"turn_done"}\n')
        self.assertEqual(wm.chat_state(c), "idle")
        (c / "messages.jsonl").write_text('{"event":"user"}\n')
        self.assertEqual(wm.chat_state(c), "failed", "a turn open with no engine")

    def test_a_run_that_waits_for_a_yes_to_merge(self):
        sp = Path(self.awaiting_run("r4"))
        log = sp / "sessions" / "orch" / "records.jsonl"
        said = [{"event": "resume_start"}, {"event": "merge_waiting", "feature": "f1"}]
        log.write_text("".join(json.dumps({"ts": str(n), **r}) + "\n" for n, r in enumerate(said)))
        with mock.patch.object(wm, "_alive", return_value=True):
            self.assertEqual(wm.run_state(sp), "merge_waiting")
            self.assertIn("merge_waiting", wm.ACTIVE, "it still holds a slot of the track")
            (sp / "run.pause").write_text("1")
            self.assertEqual(wm.run_state(sp), "paused")
            (sp / "run.pause").unlink()
            with log.open("a") as f:
                f.write(json.dumps({"ts": "9", "event": "merge_answer", "feature": "f1", "ok": True}) + "\n")
            self.assertEqual(wm.run_state(sp), "running")
        self.assertEqual(wm.run_state(sp), "failed", "no engine")

    def test_list_work_names_a_work_item_by_its_rename(self):
        self.work({"at": 1, "kind": "chat", "id": "c1", "title": "First title"})
        (self.ws / "titles.json").write_text(json.dumps({"c1": "Renamed in the Agents tab", "c9": 5}))
        got = json.loads(text(self.server().call("list_work", {})))
        self.assertEqual([w["title"] for w in got["work"]], ["Renamed in the Agents tab"])
        (self.ws / "titles.json").write_text("not json")
        self.assertEqual(json.loads(text(self.server().call("list_work", {})))["work"][0]["title"], "First title")

    def test_read_status(self):
        sp = self.awaiting_run("r3")
        (Path(sp) / "documents").mkdir()
        (Path(sp) / "documents" / "features.json").write_text(json.dumps({"features": [{"id": "f1", "status": "pending"}]}))
        (Path(sp) / "documents" / "pr_url.txt").write_text("https://github.com/o/r/pull/7\n")
        self.work({"at": 1, "kind": "run", "id": sp, "title": "t"})
        got = self.server().call("read_status", {"id": sp})
        st = json.loads(text(got))
        self.assertEqual((st["status"], st["features"], st["pr"]), ("awaiting", [{"id": "f1", "status": "pending"}],
                                                                     "https://github.com/o/r/pull/7"))
        self.assertTrue(self.server().call("read_status", {"id": "/etc"})["isError"], "only its own work")


class OrchestratorWiringTest(unittest.TestCase):
    def engine(self, backend):
        eng = CliAgentEngine(backend)
        eng.ask = {"dir": "/c", "log": "/c/messages.jsonl"}
        eng.track = {"dir": "/s/tracks/abc", "chats": "/s/chats"}
        seen = []
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", "sid"))
        return eng, seen

    def test_claude_gets_the_server_and_may_call_its_tools(self):
        eng, seen = self.engine(CLAUDE_CODE)
        eng.chat("plan it", autonomy="off")
        argv = seen[0]
        servers = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"]
        self.assertEqual(servers[WS]["args"], ["-I", "-B", str(ROOT / "practorum" / "track_mcp.py"), "--dir", "/s/tracks/abc",
                                                   "--chats", "/s/chats"])
        allowed = next(a for a in argv if a.startswith("--allowedTools="))
        self.assertIn(f"mcp__{ASK}__ask_user", allowed)
        self.assertIn(f"mcp__{WS}__start_run", allowed)
        self.assertIn("--permission-mode", argv)
        # plan mode would refuse its tools: the default mode asks the user before anything but reads and its tools
        self.assertEqual(argv[argv.index("--permission-mode") + 1], "default")
        self.assertIn(f"--permission-prompt-tool=mcp__{ASK}__approve", argv)
        self.assertTrue(argv[-1].startswith("Answer only"), "and it is told to change nothing")

    def test_the_shared_folder_is_readable_without_a_prompt(self):
        eng, seen = self.engine(CLAUDE_CODE)
        eng.read_dirs = ["/s/tracks/abc/files"]
        eng.chat("plan it", autonomy="off")
        argv = seen[0]
        i = argv.index("--add-dir")
        self.assertEqual(argv[i + 1], "/s/tracks/abc/files")
        self.assertTrue(argv[i + 2].startswith("-"), "a flag follows: the variadic option cannot swallow the prompt")

    def test_a_chat_reads_the_shared_folder_but_may_not_edit_it(self):
        eng, seen = self.engine(CLAUDE_CODE)
        eng.track = None
        eng.read_dirs = ["/s/tracks/abc/files"]
        eng.chat("fix it", autonomy="low")
        denied = [a.split("=", 1)[1] for a in seen[0] if a.startswith("--disallowedTools=")]
        for t in ("Edit", "Write", "MultiEdit", "NotebookEdit"):
            self.assertIn(f"{t}(//s/tracks/abc/files/**)", denied)
        # not a working folder (acceptEdits would let its file commands change it): reading it is allowed by rules
        self.assertNotIn("--add-dir", seen[0])
        allowed = [a.split("=", 1)[1] for a in seen[0] if a.startswith("--allowedTools=")]
        for t in ("Read", "Grep", "Glob"):
            self.assertIn(f"{t}(//s/tracks/abc/files/**)", allowed)

    def test_a_chat_turn_spends_at_most_the_cap_the_app_gives(self):
        from practorum import chat as chat_mod
        from practorum import cli
        eng, seen = self.engine(CLAUDE_CODE)
        eng.track = None
        store = chat_mod.ChatStore(tempfile.mkdtemp())
        cid = store.new("claude-code", cwd=tempfile.mkdtemp())
        chat_mod.chat_turn(store, cid, "fix it", eng, autonomy="low", max_usd=0.6)
        self.assertEqual(seen[0][seen[0].index("--max-budget-usd") + 1], "0.6000")
        chat_mod.chat_turn(store, cid, "and this", eng, autonomy="low")
        self.assertNotIn("--max-budget-usd", seen[1], "no cap given: none")
        with mock.patch.object(chat_mod, "chat_turn") as turn:
            cli.main(["chat", "--store", tempfile.mkdtemp(), "--id", cid, "--message", "x",
                      "--engine", "claude-code", "--max-usd", "0.25"])
        self.assertEqual(turn.call_args.kwargs["max_usd"], 0.25)

    def test_a_chat_tool_turn_spends_at_most_the_cap_the_app_gives(self):
        from practorum import chat as chat_mod
        from practorum import cli
        eng, seen = self.engine(CLAUDE_CODE)
        eng.track = None
        store = chat_mod.ChatStore(tempfile.mkdtemp())
        cid = store.new("claude-code", cwd=tempfile.mkdtemp())
        store.set_meta(cid, session_id="s1")
        chat_mod.chat_tool(store, cid, "recap", eng, max_usd=0.3)
        self.assertEqual(seen[0][seen[0].index("--max-budget-usd") + 1], "0.3000")
        with mock.patch.object(chat_mod, "chat_tool", return_value="") as tool:
            cli.main(["chat", "--store", tempfile.mkdtemp(), "--id", cid, "--message", "", "--tool", "compact",
                      "--engine", "claude-code", "--max-usd", "0.25"])
        self.assertEqual(tool.call_args.kwargs["max_usd"], 0.25)

    def test_a_side_question_spends_at_most_the_cap_the_app_gives(self):
        from practorum import chat as chat_mod
        from practorum import cli
        eng, seen = self.engine(CLAUDE_CODE)
        eng.track = None
        store = chat_mod.ChatStore(tempfile.mkdtemp())
        cid = store.new("claude-code", cwd=tempfile.mkdtemp())
        with mock.patch.object(cli, "get_engine", return_value=eng):
            cli.main(["chat", "--side", "--store", str(store.root), "--id", cid, "--message", "why?",
                      "--engine", "claude-code", "--max-usd", "0.25"])
        self.assertEqual(seen[0][seen[0].index("--max-budget-usd") + 1], "0.2500")

    def test_the_orchestrator_the_work_it_starts_and_no_other_get_the_shared_folder(self):
        from practorum import chat as chat_mod
        from practorum.worker import track_files
        state = Path(tempfile.mkdtemp())
        files = state / "tracks" / "abc" / "files"
        files.mkdir(parents=True)
        (state / "tracks" / "def").mkdir()
        (state / "tracks" / "def" / "files").symlink_to(Path.home())
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            self.assertEqual(track_files("abc"), [str(files)])
            self.assertEqual(track_files("def"), [], "a link is never a shared folder")
            self.assertEqual(track_files("../x"), [])
            for meta, want in (({"track": "abc"}, [str(files)]), ({"shared_from": "abc"}, [str(files)]), ({}, [])):
                eng = CliAgentEngine(CLAUDE_CODE)
                chat_mod._point_track(chat_mod.ChatStore(str(state / "chats")), meta, eng)
                self.assertEqual(eng.read_dirs, want, meta)
            from practorum import cli
            built = cli._engines({"engine": "claude-code", "validator_engine": "claude-code", "track": "abc", "repo": str(state)})
            self.assertEqual([e.read_dirs for e in built], [[str(files)]] * 3, "a run it started: builder, planner, reviewer")

    def test_a_read_only_orchestrator_is_read_only_by_flags(self):
        eng, seen = self.engine(CLAUDE_CODE)
        eng.ask = {"dir": "/c", "log": "/c/messages.jsonl", "rules": "/s/chat-permissions.json", "propose": True}
        eng.chat("plan it", autonomy="off")
        argv = seen[0]
        self.assertIn("--tools=Read,Grep,Glob,ToolSearch", argv)   # the only built-in tools it has
        denied = next(a for a in argv if a.startswith("--disallowedTools=")).split("=", 1)[1].split(",")
        for t in ("Bash", "Edit", "Write", "MultiEdit", "NotebookEdit", "Task", "CronCreate", "EnterWorktree"):
            self.assertIn(t, denied)
        allowed = [a.split("=", 1)[1] for a in argv if a.startswith("--allowedTools=")]
        self.assertEqual(allowed, [",".join([f"mcp__{ASK}__ask_user", f"mcp__{ASK}__propose_automation"]
                                            + [f"mcp__{WS}__{t}" for t in cli_agent.WS_TOOLS])])
        ask = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"][ASK]["args"]
        self.assertNotIn("--rules", ask, "no saved chat rule answers its prompts")
        self.assertNotIn("--memory", ask)
        # a plain chat at Off stays in plan mode with its rules
        eng, seen = self.engine(CLAUDE_CODE)
        eng.track = None
        eng.ask = {"dir": "/c", "log": "/c/messages.jsonl", "rules": "/s/chat-permissions.json"}
        eng.chat("hi", autonomy="off")
        self.assertFalse([a for a in seen[0] if a.startswith(("--tools=", "--disallowedTools="))])
        self.assertIn("--rules", json.loads(seen[0][seen[0].index("--mcp-config") + 1])["mcpServers"][ASK]["args"])

    def test_an_orchestrator_stays_read_only_whatever_level_is_sent(self):
        for level in ("low", "medium", "high"):
            eng, seen = self.engine(CLAUDE_CODE)
            eng.ask = {"dir": "/c", "log": "/c/messages.jsonl", "rules": "/s/chat-permissions.json"}
            eng.chat("hi", autonomy=level)
            argv = seen[0]
            self.assertEqual(argv[argv.index("--permission-mode") + 1], "default", level)
            self.assertIn("--tools=Read,Grep,Glob,ToolSearch", argv)
            self.assertTrue(any(a.startswith("--disallowedTools=") for a in argv), level)
            self.assertNotIn("--rules", json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"][ASK]["args"])
            eng, seen = self.engine(CODEX)
            eng.chat("hi", autonomy=level)
            self.assertEqual(seen[0][seen[0].index("--sandbox") + 1], "read-only", level)

    def test_codex_pre_approves_them(self):
        eng, seen = self.engine(CODEX)
        eng.chat("plan it", autonomy="off")
        self.assertIn(f'mcp_servers.{WS}.default_tools_approval_mode="approve"', seen[0])

    def test_only_a_track_chat_gets_them(self):
        store = ChatStore(tempfile.mkdtemp())

        class Eng:
            track = None
            got = []

            def chat(self, *a, **k):
                Eng.got.append(self.track)
                return "ok", "s"
        plain = store.new("claude-code")
        chat_turn(store, plain, "hi", Eng())
        orch = store.new("claude-code")
        store.set_meta(orch, track="abc")
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": "/state"}):
            chat_turn(store, orch, "hi", Eng())
        self.assertEqual(Eng.got, [None, {"dir": "/state/tracks/abc", "chats": str(store.root)}])
        bad = store.new("claude-code")
        store.set_meta(bad, track="../x")
        with self.assertRaises(ValueError):
            chat_turn(store, bad, "hi", Eng())

    def test_every_orchestrator_turn_gets_the_logbook_reminder(self):
        from practorum import chat as chat_mod
        store = ChatStore(tempfile.mkdtemp())
        prompts = []

        class Eng:
            track = None

            def chat(self, prompt, *a, **k):
                prompts.append(prompt)
                return "ok", "s"
        orch = store.new("claude-code")
        store.set_meta(orch, track="abc", seed="You are the orchestrator")
        plain = store.new("claude-code")
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": "/state"}):
            chat_turn(store, orch, "go on", Eng())
            chat_turn(store, orch, "and then", Eng())
            chat_turn(store, orch, "/compact", Eng())
        chat_turn(store, plain, "hi", Eng())
        self.assertTrue(prompts[0].startswith("You are the orchestrator"))
        self.assertTrue(prompts[0].endswith(chat_mod.LOGBOOK_REMINDER), prompts[0][-200:])
        self.assertTrue(prompts[1].endswith(chat_mod.LOGBOOK_REMINDER))
        self.assertEqual(prompts[2], "/compact")
        self.assertNotIn(chat_mod.LOGBOOK_REMINDER, prompts[3])


# lines of a real `claude -p --output-format stream-json --verbose` turn (claude 2.1.345) that started one subagent
_STREAM = [
    {"type": "assistant", "uuid": "m1", "parent_tool_use_id": None, "message": {"content": [
        {"type": "tool_use", "id": "toolu_A", "name": "Agent", "input": {
            "description": "Run echo pong", "prompt": "Run `echo pong`.", "subagent_type": "general-purpose"}}]}},
    {"type": "system", "subtype": "task_started", "task_id": "t1", "tool_use_id": "toolu_A", "description": "Run echo pong",
     "subagent_type": "general-purpose", "prompt": "Run `echo pong`."},
    {"type": "user", "parent_tool_use_id": "toolu_A", "message": {"content": [{"type": "text", "text": "Run `echo pong`."}]}},
    {"type": "system", "subtype": "task_progress", "task_id": "t1", "tool_use_id": "toolu_A",
     "description": "Running Print pong via echo", "usage": {"total_tokens": 35888, "tool_uses": 1}, "last_tool_name": "Bash"},
    {"type": "assistant", "uuid": "m2", "parent_tool_use_id": "toolu_A", "message": {"content": [
        {"type": "tool_use", "id": "toolu_B", "name": "Bash", "input": {"command": "echo pong"}}]}},
    {"type": "user", "parent_tool_use_id": "toolu_A", "message": {"content": [
        {"tool_use_id": "toolu_B", "type": "tool_result", "content": "pong", "is_error": False}]}},
    {"type": "system", "subtype": "task_updated", "task_id": "t1", "patch": {"status": "completed"}},
    {"type": "system", "subtype": "task_notification", "task_id": "t1", "tool_use_id": "toolu_A", "status": "completed",
     "summary": "pong", "usage": {"total_tokens": 39415, "tool_uses": 1}},
    {"type": "user", "parent_tool_use_id": None, "message": {"content": [
        {"type": "tool_result", "tool_use_id": "toolu_A", "content": [{"type": "text", "text": "pong"}]}]}},
    {"type": "assistant", "uuid": "m3", "parent_tool_use_id": None, "message": {"content": [{"type": "text", "text": "done"}]}},
]


class SubagentStreamTest(unittest.TestCase):
    def test_subagent_records(self):
        evs = [e for line in _STREAM for e in cli_agent._claude_events(line)]
        self.assertEqual(evs[0], {"event": "tool_call", "id": "toolu_A", "name": "Agent", "status": "running",
                                  "detail": "Run echo pong", "agent_type": "general-purpose"})
        self.assertEqual(evs[1], {"event": "subagent", "id": "toolu_A", "status": "running", "type": "general-purpose",
                                  "text": "Run echo pong", "prompt": "Run `echo pong`.", "task": "t1"})
        self.assertEqual(evs[2], {"event": "subagent", "id": "toolu_A", "status": "running",
                                  "activity": "Running Print pong via echo", "tools": 1, "task": "t1"})
        self.assertEqual([e.get("parent") for e in evs[3:5]], ["toolu_A", "toolu_A"])
        self.assertEqual((evs[3]["name"], evs[4]["output"]), ("Bash", "pong"))
        self.assertEqual(evs[5], {"event": "subagent", "id": "toolu_A", "status": "completed", "summary": "pong", "tools": 1, "task": "t1"})
        self.assertEqual(evs[6], {"event": "tool_result", "id": "toolu_A", "ok": True, "output": "pong"})
        self.assertNotIn("parent", evs[6])
        self.assertEqual(evs[7], {"event": "agent_message", "text": "done"})

    def test_a_background_shell_task_is_recorded_by_its_bash_call(self):
        line = {"type": "system", "subtype": "task_started", "task_id": "bs22o5ju7", "tool_use_id": "toolu_S",
                "description": "Sleep in background", "task_type": "local_bash"}
        ev = cli_agent._claude_events(line)[0]
        self.assertEqual((ev["id"], ev["task"], ev["text"]), ("toolu_S", "bs22o5ju7", "Sleep in background"))

    def test_a_rewind_point_is_never_a_subagent_message(self):
        eng = CliAgentEngine(CLAUDE_CODE)
        script = Path(tempfile.mkdtemp()) / "fake.py"
        lines = _STREAM[:5] + [{"type": "result", "result": "done", "session_id": "s"}]
        script.write_text("import sys\n" + "".join(f"print({json.dumps(json.dumps(x))})\n" for x in lines))
        eng._stream([sys.executable, str(script)], None, None, None)
        self.assertEqual(eng.last_message_id, "m1")

    def test_a_budget_stop_reports_the_clis_reason_not_a_stream_line(self):
        eng = CliAgentEngine(CLAUDE_CODE)
        script = Path(tempfile.mkdtemp()) / "fake.py"
        lines = _STREAM[:5] + [{"type": "result", "subtype": "error_max_budget_usd", "is_error": True,
                                "errors": ["Reached maximum budget ($0.003)"], "session_id": "s"}]
        script.write_text("import sys\n" + "".join(f"print({json.dumps(json.dumps(x))})\n" for x in lines) + "sys.exit(1)\n")
        with self.assertRaisesRegex(RuntimeError, r"exited 1: Reached maximum budget \(\$0\.003\)"):
            eng._stream([sys.executable, str(script)], None, None, None)


if __name__ == "__main__":
    unittest.main()


class AutomationInTrackTest(unittest.TestCase):
    def test_an_automation_run_is_listed_in_its_track(self):
        from practorum import automations as au
        home, repo = Path(tempfile.mkdtemp()), Path(tempfile.mkdtemp())
        (repo / ".git" / "hooks").mkdir(parents=True)
        ws = home / "tracks" / "abc123"
        ws.mkdir(parents=True)
        (ws / "meta.json").write_text(json.dumps({"id": "abc123", "repo": str(repo)}))
        with self.assertRaises(ValueError):
            au.install_automation("git-hook", str(repo), "Keep CI green", "fake", "ci", home=str(home), activate=False,
                                  practorum_home=str(ROOT), options={"track": "nope99"})
        au.install_automation("git-hook", str(repo), "Keep CI green", "fake", "ci", home=str(home), activate=False,
                              practorum_home=str(ROOT), options={"track": "abc123"})
        self.assertEqual(au.list_automations(home=str(home))[0].get("track"), "abc123")
        seen = []
        out = au.fire("ci", home=str(home), run=lambda e, log, sp: (seen.append(_lines(ws / "work.jsonl")) or "done"))
        self.assertEqual(out, "done")
        self.assertEqual(len(seen[0]), 1, "listed before it runs, so the track shows it working")
        w = seen[0][0]
        self.assertEqual((w["kind"], w["automation"]), ("run", "ci"))
        self.assertIn("/.practorum/run-", w["id"])

    def test_a_track_automation_delivers_its_run(self):
        from practorum import automations as au
        home, repo = Path(tempfile.mkdtemp()), Path(tempfile.mkdtemp())
        (repo / ".git" / "hooks").mkdir(parents=True)
        ws = home / "tracks" / "abc123"
        ws.mkdir(parents=True)
        (ws / "meta.json").write_text(json.dumps({"id": "abc123", "repo": str(repo)}))
        au.install_automation("git-hook", str(repo), "Keep CI green", "fake", "ci", home=str(home), activate=False,
                              practorum_home=str(ROOT), options={"track": "abc123"})

        def run(entry, log, sp):
            (Path(sp) / "sessions" / "s1").mkdir(parents=True)
            (Path(sp) / "sessions" / "s1" / "r.jsonl").write_text(
                json.dumps({"ts": "1", "event": "handoff", "commitId": "abc", "summary": "Fixed the flaky export test"}) + "\n"
                + json.dumps({"ts": "2", "event": "run_done"}) + "\n")
            return "done"

        au.fire("ci", home=str(home), run=run)
        got = _lines(ws / "deliveries.jsonl")
        self.assertEqual(len(got), 1)
        d = got[0]
        self.assertEqual((d["automation"], d["status"], d["outcome"]), ("ci", "done", "did_work"))
        self.assertEqual(d["run"], _lines(ws / "work.jsonl")[0]["id"])
        self.assertIn("Fixed the flaky export test", d["summary"])
        # a plan that waits for approval delivers nothing yet
        au.install_automation("git-hook", str(repo), "Keep CI green", "fake", "ci2", home=str(home), activate=False,
                              practorum_home=str(ROOT), options={"track": "abc123"})
        au.fire("ci2", home=str(home), run=lambda e, log, sp: "awaiting approval")
        self.assertEqual(len(_lines(ws / "deliveries.jsonl")), 1)
