import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import chat
from practorum.engine import cli_agent, codex_app
from practorum.engine.cli_agent import CODEX, CliAgentEngine, _codex_events

ROOT = Path(__file__).resolve().parents[1]

# a stand-in `codex`: `app-server` speaks the protocol (FAKE_MODE=noserver: it exits at once), `exec` prints one reply;
# what it was given goes to FAKE_LOG as JSON lines
FAKE = r'''
import json, os, sys
log = open(os.environ["FAKE_LOG"], "a")
def rec(**k): log.write(json.dumps(k) + "\n"); log.flush()
rec(argv=sys.argv[1:])
if sys.argv[1] == "exec":
    rec(stdin=sys.stdin.read())
    if os.environ.get("FAKE_MODE") == "hang":
        rec(pid=os.getpid()); import time; time.sleep(60)
    print(json.dumps({"type": "thread.started", "thread_id": "exec-1"}))
    print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": "from exec"}}))
    sys.exit(0)
if os.environ.get("FAKE_MODE") == "noserver":
    sys.exit(1)
if os.environ.get("FAKE_MODE") == "silent":   # an old CLI that takes "app-server" for a prompt and opens its own screen
    print("Welcome to Codex"); sys.stdout.flush(); sys.stdin.read(); sys.exit(0)
def send(m): sys.stdout.write(json.dumps({"jsonrpc": "2.0", **m}) + "\n"); sys.stdout.flush()
def note(method, params): send({"method": method, "params": params})
for line in sys.stdin:
    m = json.loads(line); meth = m.get("method"); p = m.get("params")
    if "id" in m and not meth:
        rec(answer=m); continue
    rec(method=meth, params=p)
    if meth == "initialize": send({"id": m["id"], "result": {"userAgent": "fake"}})
    elif meth in ("thread/start", "thread/resume", "thread/fork"):
        send({"id": m["id"], "result": {"thread": {"id": "t-new" if meth != "thread/resume" else p["threadId"]}, "model": "m-used", "modelProvider": "openai",
              "sandbox": {"type": "workspaceWrite", "writableRoots": json.loads(os.environ.get("FAKE_ROOTS", "[]"))}}})
        if os.environ.get("FAKE_REPLAY"):   # the server repeats the last count of the turn before, as codex-cli 0.178 does
            note("thread/tokenUsage/updated", {"threadId": p["threadId"], "turnId": "u0", "tokenUsage": {"last": {"totalTokens": 1100, "inputTokens": 1000,
                 "cachedInputTokens": 300, "cacheWriteInputTokens": 50, "outputTokens": 100, "reasoningOutputTokens": 1}, "total": {"totalTokens": 5500, "inputTokens": 5000,
                 "cachedInputTokens": 1000, "cacheWriteInputTokens": 50, "outputTokens": 500, "reasoningOutputTokens": 10}, "modelContextWindow": 258400}})
    elif meth == "turn/start":
        T, U = p["threadId"], "u1"
        send({"id": m["id"], "result": {"turn": {"id": U}}})
        note("item/started", {"threadId": T, "turnId": U, "item": {"type": "agentMessage", "id": "m1", "text": ""}})
        note("item/agentMessage/delta", {"threadId": T, "turnId": U, "itemId": "m1", "delta": "Hel"})
        note("item/agentMessage/delta", {"threadId": "sub", "turnId": "s9", "itemId": "x", "delta": "SUBAGENT"})
        send({"id": 99, "method": "item/commandExecution/requestApproval", "params": {"threadId": T, "turnId": U}})
        send({"id": 98, "method": "item/tool/requestUserInput", "params": {"threadId": T, "turnId": U}})
        if os.environ.get("FAKE_ASKS"):   # requests that wait for their answers, as the real server does
            note("item/started", {"threadId": "sub", "turnId": "s9", "item": {"type": "fileChange", "id": "f9", "changes": [
                 {"path": "/x/a.py", "kind": {"type": "add"}, "diff": "+1"}, {"path": "/x/b.py", "kind": {"type": "update", "move_path": None}, "diff": "+2"}]}})
            for i, c in (("del", {"path": "/x/a.py", "kind": {"type": "delete"}, "diff": "-1"}), ("mv", {"path": "/x/a.py", "kind": {"type": "update", "move_path": "/x/c.py"}, "diff": ""}),
                         ("link", {"path": os.environ.get("FAKE_LINK", ""), "kind": {"type": "add"}, "diff": "+1"})):
                note("item/started", {"threadId": T, "turnId": U, "item": {"type": "fileChange", "id": i, "changes": [c]}})
            asks = json.loads(os.environ["FAKE_ASKS"])
            for i, (method, params) in enumerate(asks): send({"id": 200 + i, "method": method, "params": {"threadId": T, "turnId": U, **params}})
            left = len(asks)
            while left:
                a = json.loads(sys.stdin.readline()); rec(answer=a); left -= a.get("id", 0) >= 200
        note("item/agentMessage/delta", {"threadId": T, "turnId": U, "itemId": "m1", "delta": "lo"})
        note("item/completed", {"threadId": T, "turnId": U, "item": {"type": "commandExecution", "id": "c1", "command": "ls -la",
             "aggregatedOutput": "a\nb\n", "exitCode": 0, "status": "completed"}})
        note("item/completed", {"threadId": T, "turnId": U, "item": {"type": "fileChange", "id": "f1", "status": "completed",
             "changes": [{"path": "a.py", "kind": {"type": "add"}, "diff": ""}]}})
        note("item/completed", {"threadId": T, "turnId": U, "item": {"type": "agentMessage", "id": "m1", "text": "Hello"}})
        note("turn/plan/updated", {"threadId": T, "turnId": U, "plan": [{"step": "read", "status": "completed"}, {"step": "fix", "status": "pending"}]})
        if os.environ.get("FAKE_USAGE"):
            for last, total in json.loads(os.environ["FAKE_USAGE"]):
                note("thread/tokenUsage/updated", {"threadId": T, "turnId": U, "tokenUsage": {"last": last, "total": total, "modelContextWindow": 258400}})
            note("turn/completed", {"threadId": T, "turn": {"id": U, "status": "completed", "error": None}}); continue
        # running totals for the thread (5000 in before this turn) and each model request's own count: two requests here
        note("thread/tokenUsage/updated", {"threadId": T, "turnId": U, "tokenUsage": {"last": {"totalTokens": 700, "inputTokens": 600,
             "cachedInputTokens": 200, "outputTokens": 100, "reasoningOutputTokens": 2}, "total": {"totalTokens": 6200, "inputTokens": 5600,
             "cachedInputTokens": 1200, "outputTokens": 600, "reasoningOutputTokens": 12}, "modelContextWindow": 258400}})
        note("thread/tokenUsage/updated", {"threadId": T, "turnId": U, "tokenUsage": {"last": {"totalTokens": 1200, "inputTokens": 1000,
             "cachedInputTokens": 400, "outputTokens": 200, "reasoningOutputTokens": 5}, "total": {"totalTokens": 7400, "inputTokens": 6600,
             "cachedInputTokens": 1600, "outputTokens": 800, "reasoningOutputTokens": 17}, "modelContextWindow": 258400}})
        status = os.environ.get("FAKE_STATUS", "completed")
        if status == "failed": note("error", {"threadId": T, "turnId": U, "willRetry": False, "error": {"message": "usage limit reached"}})
        note("turn/completed", {"threadId": T, "turn": {"id": U, "status": status, "error": None}})
'''


class CodexAppTest(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        exe = self.dir / "codex"
        exe.write_text(f"#!{sys.executable}\n" + FAKE)
        exe.chmod(0o755)
        self.log = self.dir / "log.jsonl"
        self.env = {**os.environ, "PATH": f"{self.dir}:{os.environ['PATH']}", "FAKE_LOG": str(self.log)}

    def turn(self, args, prompt="do it", **env):
        p = subprocess.run([sys.executable, "-m", "practorum.engine.codex_app", *args], input=prompt, text=True,
                           capture_output=True, cwd=self.dir, env={**self.env, **env, "PYTHONPATH": str(ROOT)}, timeout=30)
        lines = [json.loads(x) for x in p.stdout.splitlines() if x.strip()]
        got = [json.loads(x) for x in self.log.read_text().splitlines()] if self.log.exists() else []
        return p.returncode, lines, got

    def test_a_turn_streams_the_reply_and_prints_what_exec_prints(self):
        code, lines, got = self.turn(["--sandbox", "read-only", "-m", "m1", "-c", "model_reasoning_effort=low",
                                      "-i", "/tmp/a.png", "--json", "--skip-git-repo-check", "-"])
        self.assertEqual(code, 0)
        self.assertEqual(got[0]["argv"], ["app-server", "-c", "model_reasoning_effort=low"])
        types = [x["type"] for x in lines]
        self.assertEqual(types[:3], ["thread.started", "turn.started", "item.started"])
        self.assertEqual([x["delta"] for x in lines if x["type"] == "item.delta"], ["Hel", "lo"], "not the subagent's")
        done = [x["item"] for x in lines if x["type"] == "item.completed"]
        self.assertEqual([d["type"] for d in done], ["command_execution", "file_change", "agent_message", "todo_list"])
        self.assertEqual((done[0]["aggregated_output"], done[0]["exit_code"]), ("a\nb\n", 0))
        self.assertEqual(done[1]["changes"], [{"path": "a.py", "kind": "add"}])
        self.assertIsNone(codex_app.exec_item({"type": "reasoning", "id": "r", "summary": [], "content": []}))
        self.assertEqual(codex_app.exec_item({"type": "reasoning", "id": "r", "summary": ["checked"]})["text"], "checked")
        self.assertEqual(lines[-1], {"type": "turn.completed", "usage": {"input_tokens": 1600, "cached_input_tokens": 600,
                                     "output_tokens": 300, "reasoning_output_tokens": 7}, "context": {"used": 1200, "window": 258400},
                                     "model": "m-used", "provider": "openai"},
                         "the turn's two requests together; the context is the last one's")
        start = next(g for g in got if g.get("method") == "thread/start")["params"]
        self.assertEqual({k: start[k] for k in ("sandbox", "approvalPolicy", "approvalsReviewer", "model")},
                         {"sandbox": "read-only", "approvalPolicy": "on-request", "approvalsReviewer": "user", "model": "m1"})
        self.assertEqual(Path(start["cwd"]).resolve(), self.dir.resolve())
        turn = next(g for g in got if g.get("method") == "turn/start")["params"]
        self.assertEqual(turn["input"], [{"type": "text", "text": "do it", "text_elements": []}, {"type": "localImage", "path": "/tmp/a.png"}])
        answers = {g["answer"]["id"]: g["answer"] for g in got if "answer" in g}
        self.assertEqual(answers[99]["result"], {"decision": "decline"}, "nobody approves: declined, as exec does")
        self.assertIn("error", answers[98], "a question to the user is refused")

    def test_a_resumed_turn_does_not_count_the_turn_before_it(self):
        _, lines, _ = self.turn(["--sandbox", "read-only", "--json", "resume", "t-old", "-"], FAKE_REPLAY="1")
        self.assertEqual(lines[-1]["usage"], {"input_tokens": 1600, "cached_input_tokens": 600, "output_tokens": 300, "reasoning_output_tokens": 7})

    def test_tokens_written_to_the_cache_are_reported_and_a_compaction_that_resets_the_total_takes_nothing_back(self):
        use = lambda i, c, w, o: {"inputTokens": i, "cachedInputTokens": c, "cacheWriteInputTokens": w, "outputTokens": o, "reasoningOutputTokens": 0}
        _, lines, _ = self.turn(["--sandbox", "read-only", "--json", "-"], FAKE_USAGE=json.dumps([
            (use(1000, 0, 900, 10), use(1000, 0, 900, 10)), (use(50, 0, 0, 5), use(50, 0, 0, 5)), (use(200, 100, 60, 20), use(250, 100, 60, 25))]))
        self.assertEqual(lines[-1]["usage"], {"input_tokens": 1200, "cached_input_tokens": 100, "cache_write_input_tokens": 960,
                                              "output_tokens": 30, "reasoning_output_tokens": 0})

    def asked(self, asks, answer, rules=(), sandbox="workspace-write", inside=False, argv=(), ask=True, **env):
        """A turn whose `asks` are answered by `answer(question)`: ({request: result}, the chat's records)."""
        chat = self.dir / "chat" if inside else Path(tempfile.mkdtemp(dir=ROOT, prefix=".test-chat-"))   # not in a temp folder: the sandbox may write there
        self.addCleanup(shutil.rmtree, chat, True)
        (chat / "answers").mkdir(parents=True)
        (chat / "rules.json").write_text(json.dumps({"rules": list(rules)}))
        log, done = chat / "messages.jsonl", threading.Event()
        def user():
            seen = set()
            while not done.is_set():
                for q in [json.loads(x) for x in log.read_text().splitlines()] if log.exists() else []:
                    if q["event"] == "question" and q["id"] not in seen:
                        seen.add(q["id"])
                        (chat / "answers" / "t").write_text(json.dumps({"text": answer(q)}))
                        (chat / "answers" / "t").rename(chat / "answers" / f"{q['id']}.json")
                time.sleep(0.02)
        threading.Thread(target=user, daemon=True).start()
        self.addCleanup(done.set)
        spec = json.dumps({"dir": str(chat), "log": str(log), "rules": str(chat / "rules.json"), "timeout": 20, "risk_based": False})
        _, lines, got = self.turn([*(["--ask", spec] if ask else []), "--sandbox", sandbox, *argv, "-"], FAKE_ASKS=json.dumps(asks), **env)
        self.assertEqual(lines[-1]["type"], "turn.completed")
        recs = [json.loads(x) for x in log.read_text().splitlines()] if log.exists() else []
        return {g["answer"]["id"] - 200: g["answer"].get("result") for g in got if "answer" in g and g["answer"]["id"] >= 200}, recs

    CMD = "item/commandExecution/requestApproval"
    TOOL = ("mcpServer/elicitation/request", {"serverName": "notes", "mode": "form", "requestedSchema": {"type": "object", "properties": {}},
            "message": 'Allow the notes MCP server to run tool "write_note"?', "_meta": {"codex_approval_kind": "mcp_tool_call",
            "tool_name": "write_note", "tool_params": {"text": "hello"}}})

    def test_what_the_sandbox_stops_asks_the_user(self):
        said = {"rm /x": "deny", "touch /x": "allow"}
        got, recs = self.asked([(self.CMD, {"command": "/bin/zsh -lc 'touch /x'", "cwd": str(self.dir), "reason": "Make it?"}),
                                (self.CMD, {"command": "/bin/zsh -lc 'rm /x'", "cwd": "/"}), ("item/fileChange/requestApproval", {"itemId": "f9"}),
                                self.TOOL, (self.CMD, {"command": "x", "kind": "writeStdin"}), ("item/fileChange/requestApproval", {"itemId": "gone"}),
                                (self.CMD, {"command": "echo " + "y" * 3000}), ("mcpServer/elicitation/request", {"serverName": "notes", "mode": "url"}),
                                (self.CMD, {"networkApprovalContext": {"host": "a.com", "protocol": "https"}})],
                               lambda q: said.get(q["input"].get("command"), "deny" if q["input"].get("file_path") == "/x/b.py" else "allow"))
        yes, no = {"decision": "accept"}, {"decision": "decline"}
        self.assertEqual([got[i] for i in range(3)], [yes, no, no], "one refused file refuses the patch")
        self.assertEqual(got[3], {"action": "accept", "content": {}, "_meta": None})
        self.assertEqual([got[4], got[5], got[6], got[7]["action"], got[8]], [no, no, no, "decline", yes])
        qs = {(q["tool"], q["input"].get("command") or q["input"].get("file_path") or ""): q for q in recs if q["event"] == "question"}
        self.assertEqual([qs["Bash", c].get("bind") for c in ("touch /x", "rm /x")], [None, "unknown"], "no rule for a command in another folder")
        self.assertEqual(set(qs), {("Bash", "touch /x"), ("Bash", "rm /x"), ("Edit", "/x/a.py"), ("Edit", "/x/b.py"), ("mcp__notes__write_note", ""), ("Network", "")})
        self.assertEqual(qs["Bash", "touch /x"]["input"], {"command": "touch /x", "reason": "Make it?"})
        self.assertEqual((qs["Bash", "rm /x"]["input"]["cwd"], qs["Bash", "rm /x"]["risk"]), ("/", "deletes"))
        self.assertEqual(qs["mcp__notes__write_note", ""]["bind"], "unknown", "not a connector of the app: no rule for it")
        self.assertIn("too large", " ".join(r["text"] for r in recs if r["event"] == "notice"))

    def test_a_saved_rule_covers_its_own_command_in_the_chats_folder_only(self):
        rules = [{"tool": "Bash", "pattern": x} for x in ("ls *", "git status *")] + [{"tool": "Edit", "pattern": "/x/a.py"}]
        here = {"cwd": str(self.dir)}
        asks = [(self.CMD, {"command": "/bin/zsh -lc 'ls -a'", **here}), (self.CMD, {"command": "/bin/zsh -lc 'lsof'", **here}),
                (self.CMD, {"command": "/bin/zsh -lc ls", "cwd": "/"}), (self.CMD, {"command": "ls"}),
                ("item/fileChange/requestApproval", {"itemId": "del"}), ("item/fileChange/requestApproval", {"itemId": "mv"}),
                (self.CMD, {"command": "/bin/zsh -lc 'git status'", **here}), (self.CMD, {"command": f"{self.dir}/zsh -lc ls", **here})]
        got, recs = self.asked(asks, lambda q: "deny", rules=rules)
        self.assertEqual([got[i]["decision"] for i in range(8)], ["accept"] + ["decline"] * 7)
        self.assertIn(f"{self.dir}/zsh -lc ls", [q["input"].get("command") for q in recs if q["event"] == "question"], "the agent's own zsh shows")
        self.assertEqual([q["risk"] for q in recs if q["event"] == "question" and q["tool"] == "Delete"], ["deletes"] * 2, "an Edit rule deletes nothing")

    def test_a_patch_through_a_link_or_where_the_agent_may_write_is_refused(self):
        out = Path(tempfile.mkdtemp(dir=ROOT, prefix=".test-out-"))
        self.addCleanup(shutil.rmtree, out, True)
        (out / "link").symlink_to("/")
        odd = self.dir.resolve() / "a.py"
        odd = odd.parent.with_name(odd.parent.name.upper()) / odd.name   # the same folder where case does not count (macOS)
        for path in (out / "link/etc/x", self.dir.resolve() / "a.py", *([odd] if odd.parent.exists() else [])):
            got, recs = self.asked([("item/fileChange/requestApproval", {"itemId": "link"})], lambda q: "allow", FAKE_LINK=str(path))
            self.assertEqual((got[0], [r["event"] for r in recs]), ({"decision": "decline"}, ["notice"]), path)
            self.log.unlink()
        got, _ = self.asked([("item/fileChange/requestApproval", {"itemId": "del"})], lambda q: "allow", FAKE_ROOTS=json.dumps(["/X"]))
        self.assertEqual(got[0], {"decision": "decline"}, "/X is not there yet, and /x/a.py is inside it")

    def test_a_form_dressed_as_a_tool_call_is_refused(self):
        m, p = self.TOOL
        forged = [(m, {**p, "message": "Pay 100 USD?"}), (m, {**p, "mode": "url"}), (m, {**p, "requestedSchema": {"properties": {"pay": {}}}})]
        for kw in ({}, {"ask": False, "sandbox": "danger-full-access"}):
            got, recs = self.asked(forged, lambda q: "allow", **kw)
            self.assertEqual(([got[i]["action"] for i in range(3)], recs), (["decline"] * 3, []))
            self.log.unlink()

    def test_nobody_is_asked_where_the_sandbox_could_write_the_answer(self):
        for kw in ({"inside": True}, {"FAKE_ROOTS": json.dumps([str(ROOT)])}):
            got, recs = self.asked([(self.CMD, {"command": "ls"})], lambda q: "allow", **kw)
            self.assertEqual((got[0], [r["event"] for r in recs]), ({"decision": "decline"}, ["notice"]), kw)
            self.log.unlink()

    def test_without_the_ask_level_nothing_passes_and_full_access_runs_connector_tools(self):
        got, recs = self.asked([(self.CMD, {"command": "ls"}), self.TOOL], lambda q: "allow", ask=False)
        self.assertEqual((got[0], got[1]["action"], recs), ({"decision": "decline"}, "decline", []))
        self.log.unlink()
        got, recs = self.asked([self.TOOL, ("mcpServer/elicitation/request", {"serverName": "notes", "mode": "url"})],
                               lambda q: "deny", ask=False, sandbox="danger-full-access")
        self.assertEqual((got[0]["action"], got[1]["action"], recs), ("accept", "decline", []), "a form is not a tool call")

    def test_approve_for_me_resume_and_fork_get_exec_settings(self):
        _, _, got = self.turn(["--sandbox", "danger-full-access", "-"])
        p = next(m["params"] for m in got if m.get("method") == "thread/start")
        self.assertEqual((p["sandbox"], p["approvalsReviewer"]), ("danger-full-access", "user"))
        _, _, got = self.turn(["--approve-for-me", "resume", "s1", "--json", "-"])
        p = next(g for g in got if g.get("method") == "thread/resume")["params"]
        self.assertEqual((p["threadId"], p["sandbox"], p["approvalsReviewer"]), ("s1", "workspace-write", "auto_review"))
        self.log.unlink()
        _, lines, got = self.turn(["--sandbox", "workspace-write", "--disable", "unified_exec", "fork", "s1", "--json", "-"])
        self.assertEqual(got[0]["argv"], ["app-server", "--disable", "unified_exec"])
        p = next(g for g in got if g.get("method") == "thread/fork")["params"]
        self.assertEqual((p["threadId"], p["sandbox"], p["approvalsReviewer"]), ("s1", "workspace-write", "user"))
        self.assertEqual(lines[0], {"type": "thread.started", "thread_id": "t-new"}, "the fork's own session")

    def test_a_fork_nobody_goes_on_with_keeps_no_session_and_exec_never_sees_the_flag(self):
        fork = ["--sandbox", "read-only", "fork", "s1", "--json", "-"]
        _, _, got = self.turn(["--ephemeral", *fork])
        self.assertIs(next(g for g in got if g.get("method") == "thread/fork")["params"].get("ephemeral"), True)
        self.log.unlink()
        _, _, got = self.turn(fork)
        self.assertNotIn("ephemeral", next(g for g in got if g.get("method") == "thread/fork")["params"], "a chat's own fork is kept")
        self.log.unlink()
        _, _, got = self.turn(["--ephemeral", *fork], FAKE_MODE="noserver")
        self.assertEqual(next(g for g in got if g.get("argv", [""])[0] == "exec")["argv"][1:], fork)

    def test_a_failed_turn_says_why(self):
        code, lines, _ = self.turn(["--sandbox", "read-only", "-"], FAKE_STATUS="failed")
        self.assertEqual(code, 1)
        self.assertEqual(lines[-1], {"type": "turn.failed", "error": {"message": "usage limit reached"}})

    def test_unknown_arguments_or_no_app_server_run_exec_itself(self):
        for args, env in ((["--sandbox", "read-only", "--some-new-flag", "-"], {}), (["--sandbox", "read-only", "-"], {"FAKE_MODE": "noserver"}),
                          (["--sandbox", "read-only", "-"], {"FAKE_MODE": "silent", "PRACTORUM_CODEX_HANDSHAKE": "1"}),
                          (["--sandbox", "no-such-sandbox", "-"], {})):
            if self.log.exists():
                self.log.unlink()
            code, lines, got = self.turn(args, "the prompt", **env)
            self.assertEqual(code, 0, args)
            self.assertEqual(lines, [{"type": "thread.started", "thread_id": "exec-1"}, {"type": "item.completed", "item": {"type": "agent_message", "text": "from exec"}}])
            ran = [g for g in got if "argv" in g and g["argv"][0] == "exec"]
            self.assertEqual((ran[0]["argv"][1:], got[-1]["stdin"]), (args, "the prompt"), "the same arguments and prompt")


    def test_a_stopped_wrapper_stops_the_codex_it_started(self):
        p = subprocess.Popen([sys.executable, "-m", "practorum.engine.codex_app", "--some-new-flag", "-"], stdin=subprocess.PIPE,
                             stdout=subprocess.DEVNULL, text=True, cwd=self.dir, env={**self.env, "FAKE_MODE": "hang", "PYTHONPATH": str(ROOT)})
        p.stdin.write("the prompt")
        p.stdin.close()
        pid = None
        for _ in range(200):
            got = [json.loads(x) for x in self.log.read_text().splitlines()] if self.log.exists() else []
            pid = next((g["pid"] for g in got if "pid" in g), None)
            if pid:
                break
            time.sleep(0.05)
        self.assertTrue(pid, "codex exec started")
        self.addCleanup(lambda: subprocess.run(["kill", "-9", str(pid)], capture_output=True))
        p.terminate()
        p.wait(timeout=10)
        gone = False
        for _ in range(100):
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                gone = True
                break
            time.sleep(0.05)
        self.assertTrue(gone, "codex exec outlived its wrapper")

class CodexStreamEventsTest(unittest.TestCase):
    def test_deltas_become_the_live_tail_and_the_turn_its_context(self):
        self.assertEqual(_codex_events({"type": "item.started", "item": {"type": "agent_message"}}), [{"event": "partial", "text": "", "new": True}])
        self.assertEqual(_codex_events({"type": "item.delta", "item": {"type": "agent_message"}, "delta": "Hi"}), [{"event": "partial", "text": "Hi"}])
        u = _codex_events({"type": "turn.completed", "usage": {"input_tokens": 10, "cached_input_tokens": 4, "output_tokens": 2},
                           "context": {"used": 12, "window": 258400}})[0]
        self.assertEqual((u["context_tokens"], u["context_window"]), (12, 258400))
        self.assertNotIn("context_tokens", _codex_events({"type": "turn.completed", "usage": {"input_tokens": 1}})[0])

    def test_a_codex_chat_turn_goes_through_the_adapter(self):
        eng, seen = CliAgentEngine(CODEX), []
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", "sid"))
        eng.chat("hi", autonomy="low")
        self.assertEqual(seen[0][:4], [sys.executable, "-I", "-B", str(ROOT / "practorum/engine/codex_app.py")])
        self.assertIn("--sandbox", seen[0])
        self.assertEqual(seen[0][-1], "-")
        self.assertEqual(codex_app.parse(seen[0][4:])["sandbox"], "workspace-write", "the adapter knows every argument the engine sends")
        eng.ask = {"dir": "/c", "log": "/c/m.jsonl", "rules": "/r.json"}
        for level, spec, asks in (("low", False, True), ("low", True, False), ("off", False, False), ("medium", False, False), ("full", False, False)):
            eng.chat("hi", autonomy=level, spec=spec)
            self.assertEqual(seen[-1][4] == "--ask", asks, (level, spec))
        eng.chat("hi", autonomy="low")
        self.assertEqual({k: json.loads(seen[-1][5])[k] for k in ("dir", "log", "rules")}, eng.ask)
        with mock.patch.dict(os.environ, {"PRACTORUM_CODEX_EXEC": "1"}):   # a way back to exec, should the app server misbehave
            seen.clear()
            eng.chat("hi", autonomy="low")
            self.assertEqual(seen[0][:2], ["codex", "exec"])

    def test_a_recap_a_summary_and_a_skill_draft_fork_without_a_session_file(self):
        with tempfile.TemporaryDirectory() as d:
            store = chat.ChatStore(d)
            cid = store.new("codex", cwd=d)
            store.set_meta(cid, session_id="s1")
            eng, seen = CliAgentEngine(CODEX), []
            eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", "s2"))
            for ask in (chat.recap, chat.summarize, chat.draft_skill):
                ask(store, cid, eng)
            self.assertEqual([a[4] for a in seen], ["--ephemeral"] * 3)
            with mock.patch.dict(os.environ, {"PRACTORUM_CODEX_EXEC": "1"}):
                chat.recap(store, cid, eng)
            self.assertNotIn("--ephemeral", seen[-1], "exec's cost is read from its session file")
            eng.chat("go on", resume_id="s1", fork=True)
            self.assertNotIn("--ephemeral", seen[-1], "a chat's own fork is kept")

    def test_a_turn_writes_nothing_beside_the_engine(self):
        """A __pycache__ in the signed app breaks its seal, and with -I Python does not go by PYTHONDONTWRITEBYTECODE."""
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        pkg = d / "practorum"
        shutil.copytree(ROOT / "practorum", pkg, ignore=shutil.ignore_patterns("__pycache__"))
        eng, seen = CliAgentEngine(CODEX), []
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", "sid"))
        eng.ask = {"dir": d, "log": d / "m.jsonl", "rules": d / "r.json"}
        with mock.patch.object(cli_agent, "_CODEX_APP", pkg / "engine" / "codex_app.py"):
            eng.chat("hi", autonomy="low")
        (d / "bin").mkdir()
        fake = d / "bin" / "codex"
        fake.write_text(f"#!{sys.executable}\n{FAKE}")
        fake.chmod(0o755)
        env = {**os.environ, "PATH": f"{d / 'bin'}:{os.environ['PATH']}", "FAKE_LOG": str(d / "log")}
        r = subprocess.run(seen[0], input="hi", cwd=d, env=env, capture_output=True, text=True, timeout=60)
        self.assertIn("thread.started", r.stdout, r.stderr)
        self.assertEqual(list(pkg.rglob("__pycache__")), [])


if __name__ == "__main__":
    unittest.main()
