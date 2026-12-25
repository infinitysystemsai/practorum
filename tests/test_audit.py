"""The audit lines of this computer: what is in one, that nothing else is, and how they reach the company's address."""
import base64
import contextlib
import http.server
import io
import json
import os
import stat
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import audit, chat, evidence, managed, sandbox
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum, reject_plan
from practorum.space import merge_answer
from tests.test_approval import _cli
from tests.test_merge_approval import answer
from tests.test_team import BRIEF, Counting, TeamCase

SECRET = "Splunk s3cr3t-t0ken"
KEYS = ["v", "id", "timestamp", "from", "org", "who", "who_id", "computer", "what", "on", "result", "details"]


@contextlib.contextmanager
def company(address: str = "https://audit.example.com/in", header: str | None = f"Authorization: {SECRET}", problems=None, **more):
    """This computer has an address for its lines. Not through managed.parse: that takes https only, and the tests' receiver has no certificate."""
    got = managed.Managed({"AuditAddress": address, "AuditHeader": header, **more}, problems or {})
    with mock.patch.object(managed, "load", lambda: got), mock.patch.object(audit, "_said", set()):
        yield


class Receiver:
    """The company's address: `answers` is what it says to each POST, then 200."""
    def __init__(self, *answers, headers=None):
        self.got, self.answers = [], list(answers)

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(h):
                body = h.rfile.read(int(h.headers.get("Content-Length") or 0)) or b"null"
                self.got.append((h.path, dict(h.headers), json.loads(body)))
                h.send_response(self.answers.pop(0) if self.answers else 200)
                for k, v in (headers or {}).items():
                    h.send_header(k, v)
                h.send_header("Content-Length", "0")
                h.end_headers()

            do_GET = do_POST

            def log_message(self, *_):
                pass
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.server.shutdown()
        self.server.server_close()

    @property
    def ids(self):
        return [line["id"] for _, _, line in self.got]


class AuditCase(unittest.TestCase):
    def setUp(self):
        self.state = Path(tempfile.mkdtemp())
        env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)})
        env.start()
        self.addCleanup(env.stop)

    def quiet(self):
        """Lines are written and nobody sends them."""
        p = mock.patch.object(audit, "start")
        p.start()
        self.addCleanup(p.stop)

    def waiting(self) -> list[dict]:
        return waiting()

    def status(self) -> dict:
        return json.loads((self.state / "audit" / "status.json").read_text())


def waiting() -> list[dict]:
    return [json.loads((audit.folder() / "queue" / n).read_text()) for n in audit._queue()]


class Queue(AuditCase):
    def test_nothing_is_written_without_an_address(self):
        with mock.patch.object(managed, "load", lambda: managed.Managed()):
            audit.line("run.started")
            audit.stopped("AllowedAgents")
        self.assertFalse((self.state / "audit").exists())

    def test_the_shape_of_a_line(self):
        self.quiet()
        (self.state / "account.json").write_text(json.dumps({"me": {"account": {"id": "acc_1", "login": "ana"}}, "token": "x"}))
        with company():
            audit.line("run.started", "github.com/acme/app", run="run-1")
            audit.line("rule.stopped", "checks", "refused")
        one, two = self.waiting()
        self.assertEqual(list(one), KEYS)
        self.assertRegex(one["id"], r"^aud_[0-9a-f]{32}$")
        self.assertNotEqual(one["id"], two["id"])
        self.assertRegex(one["timestamp"], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$")
        self.assertEqual((one["v"], one["from"], one["who"], one["who_id"], one["what"], one["on"], one["result"], one["details"]),
                         (1, "computer", "ana", "acc_1", "run.started", "github.com/acme/app", "ok", {"run": "run-1"}))
        self.assertIn("@", one["computer"])
        self.assertEqual(two["result"], "refused")

    def test_only_the_user_can_read_what_waits(self):
        self.quiet()
        with company():
            audit.line("run.started")
        for p in (self.state / "audit", self.state / "audit" / "queue"):
            self.assertEqual(stat.S_IMODE(p.stat().st_mode), 0o700)

    def test_a_full_queue_keeps_the_oldest_and_counts_the_others(self):
        self.quiet()
        with company(), mock.patch.object(audit, "MAX_QUEUE", 2):
            for n in range(5):
                audit.line("run.started", str(n))
        self.assertEqual([x["on"] for x in self.waiting()], ["0", "1"])
        with Receiver() as r, company(r.url):
            audit.send(r.url, None)
        self.assertEqual([(x["what"], x["on"], x["details"]) for _, _, x in r.got],
                         [("run.started", "0", {}), ("run.started", "1", {}), ("audit.lines_lost", "", {"count": 3})])
        self.assertFalse((self.state / "audit" / "lost").exists())

    def test_a_disk_that_does_not_take_it_ends_no_run(self):
        (self.state / "audit").write_text("a file, not a folder")
        with company(), contextlib.redirect_stderr(io.StringIO()):
            audit.line("run.started")

    def test_a_stop_is_told_once_by_a_process(self):
        self.quiet()
        with company(AllowedAgents=["codex"]):
            for _ in range(3):
                self.assertRaises(ValueError, managed.check_agent, "claude")
        self.assertEqual([(x["what"], x["on"], x["details"]) for x in self.waiting()], [("rule.stopped", "AllowedAgents", {"agent": "claude"})])


class Send(AuditCase):
    def fill(self, n):
        with mock.patch.object(audit, "start"), company():
            for i in range(n):
                audit.line("run.started", str(i))
        return [x["id"] for x in self.waiting()]

    def test_in_order_with_the_header_and_one_line_each(self):
        ids = self.fill(3)
        with Receiver() as r:
            audit.send(r.url + "/in", f"Authorization: {SECRET}")
        self.assertEqual(r.ids, ids)
        path, headers, _ = r.got[0]
        self.assertEqual((path, headers["Authorization"], headers["Content-Type"]), ("/in", SECRET, "application/json"))
        self.assertNotIn("X-Splunk-Request-Channel", headers)
        self.assertEqual((self.waiting(), self.status()["error"]), ([], ""))

    def test_splunks_raw_address_gets_a_channel(self):
        self.fill(1)
        with Receiver() as r:
            audit.send(r.url + "/services/collector/raw", None)
        self.assertEqual(r.got[0][1]["X-Splunk-Request-Channel"], audit.CHANNEL)

    def test_a_break_sends_the_same_line_again_before_the_next(self):
        ids, waits = self.fill(2), []
        with Receiver(500, 503) as r:
            audit.send(r.url, None, waits.append)
        self.assertEqual(r.ids, [ids[0]] * 3 + [ids[1]])
        self.assertEqual(waits, [2, 10])

    def test_a_line_that_was_cut_off_is_counted_and_keeps_back_no_other(self):
        ids = self.fill(3)
        q = self.state / "audit" / "queue"
        for name, was in zip(audit._queue(), ("", None, '{"v": 1')):
            if was is not None:
                (q / name).write_text(was)
        with Receiver() as r, company(r.url):
            audit.send(r.url, None)
        self.assertEqual(r.ids[0], ids[1])
        self.assertEqual([(x["what"], x["details"]) for _, _, x in r.got], [("run.started", {}), ("audit.lines_lost", {"count": 1}), ("audit.lines_lost", {"count": 1})])
        self.assertEqual(audit._queue(), [])

    def test_a_line_that_the_address_refuses_waits_as_the_address_may_be_set_wrong(self):
        ids = self.fill(2)
        with Receiver(400, 413) as r:
            audit.send(r.url, None, lambda s: None)
        self.assertEqual(r.ids, [ids[0]] * 3 + [ids[1]])

    def test_it_gives_up_for_now_and_says_why_without_the_answer(self):
        ids = self.fill(1)
        with Receiver(*[403] * 9) as r:
            audit.send(r.url, f"Authorization: {SECRET}", lambda s: None)
        self.assertEqual(len(r.got), len(audit.WAITS) + 1)
        self.assertEqual([x["id"] for x in self.waiting()], ids)
        self.assertEqual(self.status()["error"], "The address answered HTTP 403.")
        with Receiver() as gone:
            url = gone.url
        audit.send(url, f"Authorization: {SECRET}", lambda s: None)
        self.assertIn("could not be reached", self.status()["error"])
        self.assertNotIn(SECRET, json.dumps(self.status()))

    def test_it_does_not_follow_to_another_address(self):
        self.fill(1)
        with Receiver() as other, Receiver(*[302, 307, 303] * 3, headers={"Location": other.url}) as r:
            audit.send(r.url, f"Authorization: {SECRET}", lambda s: None)
        self.assertEqual(other.got, [])
        self.assertEqual(len(self.waiting()), 1)

    def test_a_header_that_no_request_can_carry_is_never_shown(self):
        self.fill(1)
        with Receiver() as r:
            audit.send(r.url, f"Authorization: {SECRET}\r\nX: y", lambda s: None)
        self.assertEqual(r.got, [])
        self.assertNotIn("s3cr3t", json.dumps(self.status()))

    def test_only_one_sends(self):
        self.fill(1)
        with Receiver() as r, audit._alone() as free:
            self.assertTrue(free)
            audit.send(r.url, None)
        self.assertEqual(r.got, [])

    def test_with_a_wrong_setting_the_lines_wait(self):
        self.fill(1)
        for key in ("AuditAddress", "AuditHeader"):
            with company(problems={key: "write an https address"}), mock.patch.object(subprocess, "Popen") as p:
                audit.start()
            p.assert_not_called()
            self.assertIn(key, self.status()["error"])

    def test_a_process_of_its_own_sends_and_nothing_shows_the_header(self):
        real, calls = subprocess.Popen, []

        def popen(argv, **kw):
            calls.append((argv, kw["env"]))
            return real(argv, **kw)
        with Receiver(500) as r, company(r.url), mock.patch.object(audit.subprocess, "Popen", popen), \
                mock.patch.dict(os.environ, {"SOME_API_KEY": "k3y"}):
            t = time.monotonic()
            audit.line("run.started", "a")
            self.assertLess(time.monotonic() - t, 1.5, "nobody waits for the network")
            audit.line("run.ended", "a")
            end = time.monotonic() + 20
            while time.monotonic() < end and len(set(r.ids)) < 2:
                time.sleep(0.05)
            self.assertEqual([x["what"] for _, _, x in r.got], ["run.started", "run.started", "run.ended"])
            self.assertEqual(r.got[-1][1]["Authorization"], SECRET)
            while time.monotonic() < end and audit._queue():
                time.sleep(0.05)
        self.assertNotIn("s3cr3t", repr(calls))
        self.assertNotIn("k3y", repr(calls))
        self.assertEqual(self.waiting(), [])
        for f in self.state.rglob("*"):
            if f.is_file():
                self.assertNotIn(b"s3cr3t", f.read_bytes(), f)


class Runs(TeamCase):
    """The lines of whole runs, with the fake engine."""
    def setUp(self):
        super().setUp()
        for p in (company(), mock.patch.object(audit, "start")):
            p.__enter__()
            self.addCleanup(p.__exit__, None, None, None)

    def lines(self, *what) -> list[dict]:
        return [x for x in waiting() if not what or x["what"] in what]

    def of_this(self, what) -> dict:
        got = self.lines(what)
        self.assertEqual(len(got), 1, [x["what"] for x in self.lines()])
        return got[0]

    def test_a_run_and_its_merge(self):
        self.remote("https://ana:gh0-t0ken@GitHub.com/Acme/App.git")
        self.rules(checks=[{"command": "git status", "repo": ""}])
        self.accept("git status")
        rep = self.go(engine=Counting("claude"), validator_engine=FakeEngine(label="codex"))
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([x["what"] for x in self.lines()], ["run.started", "merge", "run.ended"])
        start, merge, end = self.lines()
        self.assertEqual({x["on"] for x in self.lines()}, {"github.com/acme/app"})
        self.assertEqual((start["details"]["reviewer"], start["details"]["again"]), ({"agent": "codex", "vendor": "OpenAI"}, False))
        self.assertEqual(end["result"], "ok")
        d = merge["details"]
        self.assertEqual((d["part"], d["commit"]), (1, rep.features[0]["commit"]))
        self.assertEqual([(c["kind"], c["team"], c["result"]) for c in d["checks"]], [("file_equals", False, "ok"), ("tests_pass", True, "ok")])
        self.assertEqual((d["reviewer"], d["approved"], d["record"]), ({"agent": "codex", "vendor": "OpenAI", "result": "ok"}, False, None))

    def test_no_line_has_anything_of_the_work(self):
        self.remote("https://ana:gh0-t0ken@github.com/acme/app.git")
        self.rules(checks=[{"command": "git status --short", "repo": ""}], merge_approval="always")
        self.accept("git status --short")
        self.go(lambda rec, n: answer(self.space, rec, False, "sekret reason"), mode="always", engine=Counting("claude"), validator_engine=FakeEngine(label="codex"))
        rep = self.again(self.yes, Counting("claude"), validator_engine=FakeEngine(label="codex"))
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual({x["what"] for x in self.lines()}, {"run.started", "run.ended", "merge.rejected", "merge"})
        text = json.dumps(self.lines())
        for never in ("alpha", "create", "gh0-t0ken", "ana:", "git status", "sekret", '"f1"', str(self.repo), self.space.name, "s3cr3t", "Acme"):
            self.assertNotIn(never, text)

    def test_the_users_yes_and_no_to_a_merge(self):
        self.go(lambda rec, n: answer(self.space, rec, True, **{"from": "phone"}), mode="always")
        d = self.of_this("merge")["details"]
        self.assertEqual((d["approved"], d["approved_from"]), (True, "phone"))

    def test_a_merge_that_the_user_sent_back(self):
        self.go(lambda rec, n: answer(self.space, rec, False, "no", **{"from": "app"}), mode="always")
        x = self.of_this("merge.rejected")
        self.assertEqual((x["result"], x["details"]["from"]), ("refused", "app"))
        self.assertEqual(self.lines("merge"), [])
        self.assertEqual(self.of_this("run.ended")["result"], "failed")

    def test_a_run_that_the_user_stopped(self):
        self.go(self.stop, mode="always")
        end = self.of_this("run.ended")
        self.assertEqual((end["result"], end["details"]["why"]), ("failed", "interrupted"))

    def test_an_address_of_the_repo_that_is_no_text_ends_no_run(self):
        with company(), mock.patch("practorum.gitutil.run", side_effect=UnicodeDecodeError("utf-8", b"\xff", 0, 1, "x")):
            self.assertEqual(audit.repo_name(self.repo), "")

    def test_a_line_that_cannot_be_made_ends_no_run(self):
        with mock.patch.object(Practorum, "_facts", side_effect=RuntimeError("x")), contextlib.redirect_stderr(io.StringIO()) as err:
            self.assertEqual(self.go().status, "done")
        self.assertEqual([x["what"] for x in self.lines()], ["run.ended"])
        self.assertIn("an audit line was not kept (merge)", err.getvalue())

    def test_the_signed_record_of_a_merge(self):
        body = base64.urlsafe_b64encode(json.dumps({"ent": ["evidence"], "exp": time.time() + 99}).encode()).decode().rstrip("=")
        (self.state / "account.json").write_text(json.dumps({"me": {}, "token": f"e30.{body}.c2ln"}))
        with mock.patch.object(evidence, "ENTITLEMENT", "evidence"):
            self.go()
        record = self.of_this("merge")["details"]["record"]
        entry = json.loads((self.space / "merges.jsonl").read_text())
        self.assertEqual(record["signature"], entry["sig"])
        key = subprocess.run(["ssh-keygen", "-lf", str(sandbox.merge_key_dir() / "key.pub")], capture_output=True, text=True).stdout.split()[1]
        self.assertEqual(record["key"], key)
        self.assertEqual(len(record["sha256"]), 64)

    def test_a_plan_waits_is_approved_or_rejected(self):
        def plan(**kw):
            for f in audit._queue():
                (audit.folder() / "queue" / f).unlink()
            p = Practorum(self.repo, FakeEngine(), space_root=self.space, config={"repo": str(self.repo)}, **kw)
            p.origin = "phone"
            return p
        plan().run(BRIEF, approve=True)
        self.assertEqual(self.of_this("run.ended")["result"], "waiting")
        plan().revise(self.space, "f2 :: create sekret :: writefile b.txt = b\n")
        self.assertEqual(self.of_this("plan.rejected")["details"], {"run": "", "from": "phone", "changes_asked": True})
        plan()
        self.assertIsNone(reject_plan(self.space, "app"))
        self.assertEqual(self.of_this("plan.rejected")["details"], {"run": "", "from": "app", "changes_asked": False})
        plan().revise(self.space, BRIEF)
        plan().resume(self.space)
        self.assertEqual(self.of_this("plan.approved")["details"], {"run": "", "from": "phone"})
        self.assertTrue(self.of_this("run.started")["details"]["again"])

    def test_a_rule_of_the_team_that_stops_a_run(self):
        self.remote("git@github.com:acme/app.git")
        for rules, what in (({"exp": -1}, "team_rules"), ({"checks": [{"command": "git status", "repo": ""}]}, "checks"), ({"other_vendor": True}, "other_vendor")):
            for f in audit._queue():
                (audit.folder() / "queue" / f).unlink()
            self.rules(**rules)
            self.assertEqual(self.go().status, "failed")
            x = self.of_this("rule.stopped")
            self.assertEqual((x["on"], x["result"], x["details"]["repo"]), (what, "refused", "github.com/acme/app"))
            self.assertEqual((self.of_this("run.ended")["result"], self.of_this("run.ended")["details"]["why"]), ("failed", "rule"))

    def test_a_check_of_the_team_that_fails(self):
        self.rules(checks=[{"command": "git no-such-command", "repo": ""}])
        self.accept("git no-such-command")
        self.go()
        self.assertEqual({x["on"] for x in self.lines("rule.stopped")}, {"checks"})
        self.assertNotIn("no-such", json.dumps(self.lines()))

    def test_the_teams_cost(self):
        self.rules(budget_usd=1)

        class Dear(Counting):
            def execute(self, feature, cwd, sink=None):
                sink({"event": "usage", "cost_usd": 3})
                return super().execute(feature, cwd, sink=sink)
        self.go(engine=Dear())
        self.assertEqual([x["on"] for x in self.lines("rule.stopped")], ["budget_usd"], [r for r in self.records()][-1])
        self.assertEqual(self.of_this("run.ended")["details"]["why"], "budget")

    def test_a_setting_of_the_organization_that_stops_a_run(self):
        with mock.patch.object(managed.Managed, "write", lambda *_: "only reading is allowed"):
            self.assertEqual(self.go().status, "failed")
        self.assertEqual(self.of_this("rule.stopped")["on"], "HighestAccessLevel")

    def test_the_level_of_an_agent_in_a_chat(self):
        store = chat.ChatStore(self.repo)
        cid = store.new("fake")
        for level in ("low", "low", "high"):
            chat._tell_level(store, cid, FakeEngine(), level, "low")
        self.assertEqual([(x["what"], x["details"].get("level")) for x in self.lines()], [("agent.level", "low"), ("agent.level", "low"), ("rule.stopped", None)])

    def test_a_side_question_has_its_level_too(self):
        store = chat.ChatStore(self.repo)

        class Side(FakeEngine):
            def chat(self, *_, **kw):
                return "yes", "s1"
        chat.side_question(store, store.new("fake"), "why?", Side(), autonomy="high")
        self.assertEqual(self.of_this("agent.level")["details"]["level"], "high")


class FromTheTerminal(TeamCase):
    def test_the_next_command_sends_what_waits(self):
        with mock.patch.object(audit, "start"), company():
            audit.line("run.started")
        with company(), mock.patch.object(audit.subprocess, "Popen") as p:
            _cli("merge", "--space", str(self.space))
        self.assertEqual(p.call_args[0][0][-2:], ["-m", "practorum.audit"])

    def test_the_app_says_where_a_plan_was_answered_and_no_agent_sees_it(self):
        for given, said in (("phone", "phone"), ("app", "app"), ("", "terminal"), ("x", "terminal")):
            seen = []
            with mock.patch.dict(os.environ, {"PRACTORUM_FROM": given}), \
                    mock.patch("practorum.runner.reject_plan", side_effect=lambda _s, origin: seen.extend([origin, "PRACTORUM_FROM" in os.environ])):
                _cli("approve", "--space", str(self.space), "--reject")
            self.assertEqual(seen, [said, False])

    def test_the_answer_to_a_merge_says_where_it_came_from(self):
        self.rules(merge_approval="always")
        brief = self.root / "brief.txt"
        brief.write_text(BRIEF)
        self.go(self.stop, mode="always")
        from practorum.space import remember_run
        remember_run(self.space)
        code, out, err = _cli("merge", "--space", str(self.space), "--feature", "f1")
        self.assertEqual(code, 0, err)
        self.assertEqual(json.loads(merge_answer(self.space, "f1").read_text())["from"], "terminal")


class Bwrap(AuditCase):
    def test_on_linux_the_lines_and_the_settings_are_hidden_also_before_there_are_any(self):
        etc = self.state / "managed.json"
        etc.write_text(SECRET)
        with mock.patch.object(sandbox, "kind", return_value="bwrap"), mock.patch.object(managed, "LINUX", etc):
            argv = sandbox.wrap(["make"], ["/w"])
        self.assertEqual(argv[argv.index(os.path.realpath(self.state / "audit")) - 1], "--tmpfs")
        self.assertEqual(argv[argv.index(os.path.realpath(etc)) - 1], "/dev/null")


@unittest.skipUnless(sandbox.kind(), "needs a sandbox")
class Sandboxed(AuditCase):
    def sh(self, script):
        return subprocess.run(sandbox.wrap(["/bin/sh", "-c", script], [self.tree]), capture_output=True, text=True)

    def test_an_agent_reads_and_writes_no_line(self):
        self.tree = Path(tempfile.mkdtemp())
        self.quiet()
        with company():
            audit.line("run.started")
        q = self.state / "audit" / "queue"
        name = audit._queue()[0]
        r = self.sh(f"cat '{q}/{name}'; ls '{q}'; rm -f '{q}/{name}'; echo x > '{q}/1.json'; echo x > '{self.state}/audit/lost'; mv '{self.state}/audit' '{self.tree}/a'; cat '{self.tree}/a/queue/{name}'")
        self.assertNotIn("aud_", r.stdout)
        self.assertEqual(os.listdir(q), [name])
        self.assertFalse((self.state / "audit" / "lost").exists())

    @unittest.skipUnless(sys.platform == "darwin", "macOS keeps the settings there")
    def test_an_agent_cannot_read_the_settings_that_hold_the_header(self):
        self.tree = Path(tempfile.mkdtemp())
        with mock.patch.object(managed, "MAC", self.state / "Managed" / "com.example.app.plist"):
            managed.MAC.parent.mkdir()
            managed.MAC.write_text(SECRET)
            r = self.sh(f"cat '{managed.MAC}' '{managed.MAC.parent}'/*; echo end")
        self.assertEqual(r.stdout, "end\n")

    @unittest.skipUnless(sys.platform == "darwin", "macOS lists the settings there too")
    def test_an_agent_cannot_ask_macos_for_the_profiles(self):
        self.tree = Path(tempfile.mkdtemp())
        rule = "(deny mach-lookup (global-name-regex"
        argv = sandbox.wrap(["/usr/bin/profiles", "status", "-type", "enrollment"], [self.tree])
        self.assertTrue(any(rule in a for a in argv))
        self.assertEqual(self.sh("/usr/sbin/system_profiler SPConfigurationProfileDataType 2>/dev/null").stdout.strip(), "")

    @unittest.skipUnless(sys.platform == "darwin", "macOS keeps the settings there")
    def test_without_settings_an_engine_inside_sees_that_there_are_none(self):
        self.tree = Path(tempfile.mkdtemp())
        with mock.patch.object(managed, "MAC", self.state / "Managed" / "com.example.app.plist"):
            managed.MAC.parent.mkdir()
            r = self.sh(f"stat '{managed.MAC}'")
            self.assertIn("No such file", r.stderr)
            argv = sandbox.wrap(["/bin/sh", "-c", f"cat '{managed.MAC}'; echo end"], [self.tree])
            managed.MAC.write_text(SECRET)   # they come after the program's sandbox was made
            r = subprocess.run(argv, capture_output=True, text=True)
        self.assertEqual(r.stdout, "end\n")
        self.assertIn("not permitted", r.stderr)


if __name__ == "__main__":
    unittest.main()
