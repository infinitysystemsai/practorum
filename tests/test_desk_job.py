"""Background mode in runs, QA passes and app tasks (practorum/desk_job.py): the closed folder, the app's answer, the end.

No app runs here: a thread plays its part, as desktop/src-tauri/src/desk/jobs.rs does.
"""
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import budget, desk_job, desk_mcp, sandbox
from practorum.engine import cli_agent
from practorum.engine.cli_agent import CLAUDE_CODE, CODEX, MAC, CliAgentEngine
from practorum.wsl import app_system

ROOT = Path(__file__).resolve().parents[1]
RUN = {"space": "/r/.practorum/run-1", "repo": "/r", "worktree": "/r/wt", "sandbox": True}


class JobCase(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.state = self.tmp / "state"
        for p in (mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)}), mock.patch.object(desk_job, "APP_WAIT", 5.0)):
            p.start()
            self.addCleanup(p.stop)
        self.jobs = self.state / "desk-jobs"
        self.mark = self.state / "desk-jobs-on"
        self.records = []   # each job the app saw, as it saw it first

    def app(self, says, answer=None):
        """Play the app until the test ends: say `says` to each job, and `answer` to each request."""
        stop, seen = threading.Event(), set()

        def play():
            while not stop.wait(0.01):
                for f in self.jobs.glob("*.json"):
                    if f.name.count(".") == 1 and f.stem not in seen:
                        seen.add(f.stem)
                        self.records.append(json.loads(f.read_text()))
                        tmp = self.jobs / f"{f.stem}.tmp"
                        tmp.write_text(says if isinstance(says, str) else json.dumps(says))
                        tmp.rename(self.jobs / f"{f.stem}.app.json")
                for r in self.jobs.glob("*/desk/requests/*.json") if answer else ():
                    r.rename(r.with_suffix(".taken"))
                    (r.parents[1] / "responses" / r.name).write_text(json.dumps(answer))
        t = threading.Thread(target=play, daemon=True)
        t.start()
        self.addCleanup(t.join, 10)
        self.addCleanup(stop.set)


@mock.patch.object(sandbox, "kind", return_value="sandbox-exec")
class OpenTest(JobCase):
    def setUp(self):
        super().setUp()
        self.state.mkdir()
        self.mark.touch()

    def test_before_the_user_gave_an_app_beyond_the_chats_no_job_opens(self, _):
        self.mark.unlink()
        (self.state / "desk-rules.json").write_text("{}")   # rules alone are no reason
        self.app({"ok": True})
        with desk_job.opened("run", **RUN) as job:
            self.assertEqual((job.ok, job.why), (False, "Only chats may use apps on this computer."))
        self.assertFalse(self.jobs.exists())

    def test_the_app_says_yes(self, _):
        self.app({"ok": True, "why": "", "apps": ["Notes"]})
        with desk_job.opened("run", **RUN, brief_sha="ab") as job:
            self.assertEqual((job.ok, job.why, job.apps), (True, "", ["Notes"]))
            self.assertEqual(job.folder.parent, desk_job.root())
            for p in (self.jobs, job.folder, job.folder / "desk" / "requests", job.folder / "desk" / "responses"):
                self.assertEqual(stat.S_IMODE(p.stat().st_mode), 0o700, p)
            file = self.jobs / f"{job.id}.json"
            self.assertEqual(stat.S_IMODE(file.stat().st_mode), 0o600)
            self.assertEqual(self.records, [{
                "id": job.id, "kind": "run", **RUN, "automation": None, "outside": False, "brief_sha": "ab", "token": "", "tester": None,
                "engine_pid": os.getpid(), "engine_started": desk_job.proc_started(os.getpid()), "can_wait": False, "hides": False}])
            self.assertEqual(job.wait, 630.0, "no Wait: today's tool limit")
            job.started(os.getpid())
            self.assertEqual(json.loads(file.read_text()), {**self.records[0], "tester": [os.getpid(), desk_job.proc_started(os.getpid())]})
            self.assertEqual(job.log(), [])
            (self.jobs / f"{job.id}.log.jsonl").write_text('{"kind": "act", "text": "Pressed"}\n{"kind": "ref')
            self.assertEqual(job.log(), [{"kind": "act", "text": "Pressed"}], "half a line is none")
        self.assertEqual(list(self.jobs.iterdir()), [], "nothing stays")
        self.assertEqual(job.log(), [{"kind": "act", "text": "Pressed"}], "known after the end too")

    def test_the_record_says_whether_the_run_hides_a_secret(self, _):
        self.app({"ok": True, "why": "", "apps": []})
        with mock.patch.object(desk_job.runsecrets, "HIDING", ["STRIPE_KEY"]), desk_job.opened("run", **RUN):
            self.assertIs(self.records[0]["hides"], True)
            self.assertNotIn("STRIPE_KEY", json.dumps(self.records[0]))

    def test_the_app_says_no_in_its_own_words(self, _):
        self.app({"ok": False, "why": "The run is paused.", "apps": ["Notes"]})
        with desk_job.opened("run", **RUN) as job:
            self.assertEqual((job.ok, job.why, job.apps), (False, "The run is paused.", []))

    def test_only_a_plain_yes_is_one(self, _):
        self.app({"ok": "true"})
        with desk_job.opened("qa", **RUN) as job:
            self.assertFalse(job.ok)

    def test_no_app(self, _):
        for says in (None, "{"):   # nobody, or no answer that can be read
            with mock.patch.object(desk_job, "APP_WAIT", 0.3):
                if says:
                    self.app(says)
                with desk_job.opened("task", **{**RUN, "space": ""}, automation="a") as job:
                    self.assertEqual((job.ok, job.why), (False, "Practorum was not open."))
        self.assertEqual([p.name for p in self.jobs.iterdir() if p.is_dir()], [])

    def test_no_sandbox_no_job(self, kind):
        self.app({"ok": True})
        with desk_job.opened("run", **{**RUN, "sandbox": False}) as job:
            self.assertEqual((job.ok, job.why), (False, "Using apps on this computer needs the sandbox."))
        kind.return_value = ""
        with desk_job.opened("run", **RUN) as job:
            self.assertFalse(job.ok)
        self.assertFalse(self.jobs.exists(), "no folder is made")

    def test_a_no_of_the_engine_asks_nobody(self, _):
        self.app({"ok": True})
        with desk_job.opened("run", **RUN, why_not="Too old.") as job:
            self.assertEqual((job.ok, job.why), (False, "Too old."))
        self.assertFalse(self.jobs.exists())

    def test_the_folder_is_looked_at_before_each_use(self, _):
        self.app({"ok": True})
        mine = self.tmp / "mine"
        for part in ("", "desk"):   # the whole folder of the job, or the part its agent may write in
            with desk_job.opened("run", **RUN) as job:
                desk = job.reach()
                self.assertEqual(desk, self.jobs / job.id / "desk")
                was = job.folder / part
                shutil.rmtree(was)
                with self.assertRaisesRegex(RuntimeError, "replaced"):
                    job.reach()
                (mine / "desk").mkdir(parents=True, exist_ok=True)
                was.symlink_to(mine)
                with self.assertRaisesRegex(RuntimeError, "replaced"):
                    job.reach()
                with mock.patch.object(cli_agent, "_call", side_effect=AssertionError("started")), self.assertRaisesRegex(RuntimeError, "replaced"):
                    CliAgentEngine(CLAUDE_CODE)._run("x", "/w", write=True, writable=["/w"], job=job)
            self.assertTrue((mine / "desk").is_dir(), "what the link led to stays")

    def test_a_job_ends_also_with_an_error_and_leaves_what_a_link_leads_to(self, _):
        self.app({"ok": True})
        (self.tmp / "mine").mkdir()
        (self.tmp / "mine" / "f").write_text("x")
        with self.assertRaises(KeyboardInterrupt), desk_job.opened("run", **RUN) as job:
            shutil.rmtree(job.folder)   # what its agent may do
            job.folder.symlink_to(self.tmp / "mine")
            raise KeyboardInterrupt
        self.assertFalse(job.folder.is_symlink() or (self.jobs / f"{job.id}.json").exists())
        self.assertTrue((self.tmp / "mine" / "f").exists())

    def test_what_a_run_did_with_apps_is_read_from_the_apps_log(self, _):
        """The lines as desk/jobs.rs writes them for a run and a QA pass (its test has the same ones)."""
        self.app({"ok": True, "start": True})
        lines = [
            {"at": 1, "kind": "look", "app": "Shop", "own": True, "private": False}, {"at": 2, "kind": "act", "app": "Shop", "own": True, "private": False, "act": "press", "result": "done"},
            {"at": 3, "kind": "act", "app": "Notes", "own": False, "private": True, "act": "type", "result": "no_visible_change"},
            {"at": 4, "kind": "act", "app": "Shop", "own": True, "private": False, "act": "press", "result": "refused"}, {"at": 5, "kind": "refused"},
            {"at": 6, "kind": "skipped", "n": 1, "app": "Notes", "own": False, "private": True, "act": "press", "why": "“Send” may send something"},
            {"at": 7, "kind": "picture", "n": 1, "scenario": 2, "note": "the cart", "app": "Shop"},
            {"at": 8, "kind": "picture", "n": 2, "scenario": 3, "note": "gone", "app": "Shop"}]
        into = self.tmp / "run" / "evidence"
        with desk_job.opened("run", **RUN) as job:
            (self.jobs / f"{job.id}.log.jsonl").write_text("".join(json.dumps(line) + "\n" for line in lines))
            shots = self.jobs / f"{job.id}.pictures"
            shots.mkdir()
            (shots / "1.jpg").write_bytes(b"\xff\xd8one")
            shot = into / f"desk-{job.id}-1.jpg"
            want = {"apps": [{"app": "Shop", "own": True, "private": False, "acts": 1, "skipped": 0}, {"app": "Notes", "own": False, "private": True, "acts": 1, "skipped": 1}],
                    "skips": {1: {"app": "Notes", "act": "press", "why": "“Send” may send something"}},
                    "pictures": [{"scenario": 2, "path": str(shot), "note": "the cart"}],
                    "private": True}
            self.assertEqual(desk_job.used(job, into), want)
            mine = self.tmp / "mine"
            mine.write_text("x")
            shot.unlink()
            shot.symlink_to(mine)
        self.assertEqual(desk_job.used(job, into), want, "known after the end too")
        self.assertEqual((shot.is_symlink(), shot.read_bytes(), mine.read_text()), (False, b"\xff\xd8one", "x"), "nothing is written through a link")
        self.assertEqual(stat.S_IMODE(shot.stat().st_mode), 0o600)
        self.assertEqual(list(self.jobs.iterdir()), [], "nothing stays")
        away = self.tmp / "away"
        away.symlink_to(self.tmp)
        self.assertEqual(desk_job.used(job, away)["pictures"], [], "a folder that is a link gets nothing")

    def test_what_may_show_the_users_data_is_known_also_when_the_log_is_not(self, _):
        look = {"at": 1, "kind": "look", "app": "Shop", "own": True, "private": False}
        whole = json.dumps(look) + "\n"
        self.app({"ok": True})
        bare = {k: v for k, v in look.items() if k != "private"}
        for log, private in [
                (whole, False), ("", False), (whole + '{"at": 2, "kind": "refused"}\n', False),
                (None, True), (whole + whole[:30], True), (whole[:30] + whole, True), (whole + "[]\n", True), (whole + "\n", True),
                (whole + json.dumps(bare) + "\n", True), (json.dumps(look | {"private": "no"}) + "\n", True), (json.dumps(look | {"private": True}) + "\n" + whole, True),
                (whole + '{"kind": "act", "private": false}\n', True), (whole + '{"kind": "skipped", "n": "x", "app": [], "private": false}\n', True),
                (whole + json.dumps(look | {"kind": "other"}) + "\n", True), (whole + '{"kind": "skipped", "n": "x", "app": "Shop", "private": false}\n', True)]:
            with self.subTest(log=log):
                with desk_job.opened("run", **RUN) as job:
                    if log is not None:
                        (self.jobs / f"{job.id}.log.jsonl").write_text(log)
                    self.assertIs(desk_job.used(job, self.tmp / "ev")["private"], private)
                self.assertIs(desk_job.used(job, self.tmp / "ev")["private"], private, "after the end too")
        with desk_job.opened("run", **RUN) as job:   # a log that is no plain file
            (self.jobs / f"{job.id}.log.jsonl").mkdir()
            self.assertIs(desk_job.used(job, self.tmp / "ev")["private"], True)

    def test_the_app_going_away_is_told_from_the_agent_giving_up(self, _):
        me = [os.getpid(), desk_job.proc_started(os.getpid())]
        self.app({"ok": True, "by": me})
        for now, why in [({"ok": True, "by": me}, ""), ({"ok": True}, ""), ({"ok": True, "by": "x"}, ""),
                         ({"ok": False, "why": "Practorum was closed."}, "Practorum was closed."), ({"ok": False}, "The app gave no reason."),
                         ({"ok": True, "by": [me[0], me[1] + 1]}, "Practorum was closed."), ({"ok": True, "by": [2 ** 31 - 1, 1]}, "Practorum was closed.")]:
            with self.subTest(now=now):
                with desk_job.opened("run", **RUN) as job:
                    self.assertEqual(job.over(), "")
                    job.app_json.write_text(json.dumps(now))
                    self.assertEqual(job.over(), why)
                self.assertEqual(job.over(), why, "after the end too")

    def test_a_job_that_was_refused_is_over_from_the_start(self, _):
        self.app({"ok": False, "why": "no"})
        with desk_job.opened("run", **RUN) as job:
            self.assertEqual(job.over(), "no")
        self.assertEqual(job.over(), "no")

    def test_a_job_that_got_no_app_saw_nothing(self, _):
        self.app({"ok": False, "why": "no"})
        with desk_job.opened("run", **RUN) as job:
            pass
        self.assertIs(desk_job.used(job, self.tmp / "ev")["private"], False)

    def test_a_picture_that_is_no_small_plain_file_is_left_out(self, _):
        self.app({"ok": True})
        with desk_job.opened("run", **RUN) as job, mock.patch.object(desk_job, "PICTURE_MAX", 10):
            shots = self.jobs / f"{job.id}.pictures"
            shots.mkdir()
            (shots / "1.jpg").symlink_to(self.tmp / "x")
            (shots / "2.jpg").write_bytes(b"x" * 11)
            (shots / "3.jpg").mkdir()
            (self.tmp / "x").write_text("x")
            (self.jobs / f"{job.id}.log.jsonl").write_text("".join(
                json.dumps({"kind": "picture", "n": n, "scenario": 1, "note": "", "app": "Shop"}) + "\n" for n in (1, 2, 3)))
            self.assertEqual(desk_job.used(job, self.tmp / "ev")["pictures"], [])

    def test_a_job_without_the_tools_used_nothing(self, _):
        with desk_job.opened("run", **RUN, why_not="Too old.") as job:
            pass
        self.assertEqual(desk_job.used(job, self.tmp / "ev"), {"apps": [], "skips": {}, "pictures": [], "private": False})
        self.assertFalse((self.tmp / "ev").exists())

    def test_the_app_says_whether_it_starts_what_was_built(self, _):
        says = {}
        self.app(says)
        for now, want in (({"ok": True, "start": True}, (True, "")), ({"ok": True, "start": False, "start_why": "Off."}, (False, "Off.")),
                          ({"ok": True}, (False, "")), ({"ok": True, "start": "yes"}, (False, "")), ({"ok": False, "start": True}, (False, ""))):
            says.clear()
            says.update(now)
            with desk_job.opened("run", **RUN, ports={"PRACTORUM_PORT_WEB": "4100"}) as job:
                self.assertEqual((job.start, job.start_why), want, now)
            self.assertEqual(self.records[-1]["ports"], {"PRACTORUM_PORT_WEB": "4100"})

    def test_a_folder_that_cannot_be_made_is_a_no(self, _):
        self.jobs.write_text("a file")
        with desk_job.opened("run", **RUN) as job:
            self.assertFalse(job.ok)
            self.assertIn("could not be made", job.why)

    def test_the_start_of_a_process_tells_it_from_the_next_one(self, _):
        kids = []
        for _ in range(2):
            kids.append(subprocess.Popen(["sleep", "60"]))
            self.addCleanup(kids[-1].wait)
            self.addCleanup(kids[-1].kill)
            time.sleep(0.05)
        a, b = (desk_job.proc_started(k.pid) for k in kids)
        self.assertLess(a, b)
        self.assertEqual(a, desk_job.proc_started(kids[0].pid))
        kids[0].kill()
        kids[0].wait()
        self.assertIsNone(desk_job.proc_started(kids[0].pid))


class EngineTest(JobCase):
    """What the agent's command line gets."""
    def setUp(self):
        super().setUp()
        self.closes = mock.patch.object(cli_agent, "_codex_closes", return_value=True).start()
        self.addCleanup(mock.patch.stopall)

    def run_(self, backend, job, kind="sandbox-exec", **kw):
        seen = {}

        def call(argv, cwd, stdin, timeout, env, job=None):
            seen.update(argv=argv, job=job)
            return subprocess.CompletedProcess(argv, seen.get("code", 0), json.dumps({"type": "result", "result": "ok"}), "")
        eng = CliAgentEngine(backend)
        with mock.patch.object(cli_agent, "_call", call), mock.patch.object(sandbox, "kind", return_value=kind):
            eng._run("try it", "/w", **{"write": True, "writable": ["/w"], **kw}, job=job)
        self.assertIsNone(eng.computer, "a builder that shares this engine gets no tools")
        return seen

    def job(self, ok=True):
        job = desk_job.Job({})
        (job.folder / "desk").mkdir(parents=True)
        job.ok = ok
        return job

    def test_a_yes_gives_the_tools_the_folder_and_the_limits_of_the_job(self):
        job = self.job()
        job.wait = 5000.0
        got = self.run_(CLAUDE_CODE, job)
        cfg = json.loads(got["argv"][got["argv"].index("--mcp-config") + 1])["mcpServers"][MAC]
        self.assertEqual(cfg["args"][-7:], ["--dir", str(job.folder), "--system", app_system(), "--wait", "5000.0", "--job"])
        self.assertEqual(cfg["timeout"], 5_030_000)
        self.assertIn(f'(allow file-read* file-write* (subpath "{job.folder.resolve()}/desk"))', got["argv"][2])
        self.assertNotIn(f'(allow file-read* file-write* (subpath "{job.folder.resolve()}"))', got["argv"][2])
        self.assertIs(got["job"], job)
        # only the servers of --mcp-config: the user's own would act in apps outside the gate
        self.assertIn("--strict-mcp-config", got["argv"])
        self.assertNotIn("--strict-mcp-config", self.run_(CLAUDE_CODE, None)["argv"], "a tester with no job keeps the user's servers")

    def test_codex_gets_no_job(self):
        # it starts the MCP servers of its own settings itself, and no option turns them off
        self.assertEqual(CliAgentEngine(CODEX).no_job(), cli_agent.CODEX_NO_JOB)
        self.assertEqual(CliAgentEngine(CLAUDE_CODE).no_job(), "")
        with self.assertRaisesRegex(RuntimeError, "cannot use your apps"):
            self.run_(CODEX, self.job())

    def shut(self, kind):
        return f'permissions.{cli_agent._CODEX_PROFILE}.extends="{kind}"'

    def test_codex_is_kept_out_of_the_jobs_where_there_may_be_some(self):
        deny = f'permissions.{cli_agent._CODEX_PROFILE}.filesystem={{"{self.jobs}"="deny"}}'
        build = lambda said=None: CliAgentEngine(CODEX, sandbox=True)._codex_network(CODEX.stream_argv(None), True, said and said.append)
        today = build()
        self.assertFalse(any("permissions" in a for a in today), "without the user's rules all is as before")
        self.assertIn("--sandbox", self.run_(CODEX, None, write=False, writable=None)["argv"])
        self.state.mkdir(parents=True, exist_ok=True)
        (self.state / "desk-rules.json").write_text("{}")
        self.assertEqual(build(), today, "rules that give no app to a job cost nothing")
        self.mark.touch()
        said = [{}]
        argv = build(said)
        self.assertEqual([a for a in argv if a not in today and a != "-c"], [f'default_permissions="{cli_agent._CODEX_PROFILE}"', self.shut(":workspace"), deny])
        self.assertTrue(any("needs the network gets none" in r.get("text", "") for r in said))
        read = self.run_(CODEX, None, write=False, writable=None)["argv"]
        self.assertTrue(deny in read and self.shut(":read-only") in read and "--sandbox" not in read)
        with mock.patch.object(sandbox, "settings", return_value={"network": "limited", "hidden": [], "writable": []}):
            argv = build()
        # --sandbox would win over the folder that is closed
        self.assertTrue(deny in argv and 'approval_policy="never"' in argv and not {"--sandbox", "--approve-for-me"} & set(argv))

    def test_an_old_codex_has_no_way_to_write_into_the_jobs(self):
        self.closes.return_value = False
        self.state.mkdir()
        self.mark.touch()
        said = [{}]
        argv = CliAgentEngine(CODEX, sandbox=True)._codex_network(CODEX.stream_argv(None), True, said.append)
        self.assertEqual(argv[argv.index("--sandbox") + 1], "workspace-write")
        self.assertNotIn("--approve-for-me", argv, "its review could let a command out, which then writes there")
        self.assertTrue(any("can read that folder" in r.get("text", "") for r in said))

    def test_a_no_gives_nothing(self):
        for backend in (CLAUDE_CODE, CODEX):
            with_no, without = self.run_(backend, self.job(ok=False)), self.run_(backend, None)
            self.assertEqual(with_no["argv"], without["argv"])
            self.assertFalse(any(MAC in a for a in with_no["argv"]))
            self.assertIsNone(with_no["job"])

    def test_the_tools_never_go_to_an_agent_outside_the_sandbox(self):
        for kw in ({"kind": ""}, {"writable": None}, {"write": False}):
            with self.assertRaisesRegex(RuntimeError, "only in the sandbox"):
                self.run_(CLAUDE_CODE, self.job(), **kw)

    def test_a_failure_tells_nothing_that_an_app_showed(self):
        line = json.dumps({"type": "assistant", "message": {"content": [{"type": "tool_use", "input": {"text": "hunter2"}}]}})
        out = line + "\n" + json.dumps({"type": "result", "is_error": True, "result": "The mail said hunter2"})
        for err in ("", "broken"):   # only stderr, or the exit code
            done = subprocess.CompletedProcess([], 1, out, err)
            with mock.patch.object(cli_agent, "_call", lambda *a, **k: done), mock.patch.object(sandbox, "kind", return_value="sandbox-exec"), \
                    self.assertRaises(RuntimeError) as e:
                CliAgentEngine(CLAUDE_CODE)._run("x", "/w", write=True, writable=["/w"], job=self.job())
            self.assertIn(err or "exit 1", str(e.exception))
            self.assertNotIn("hunter2", str(e.exception))

    def test_the_agents_process_is_written_into_the_record(self):
        job = self.job()
        cli_agent._call(["/bin/sh", "-c", "sleep 0.5"], ".", None, 30, None, job=job)
        pid, at = json.loads((self.jobs / f"{job.id}.json").read_text())["tester"]
        self.assertTrue(pid > 0 and at > 0)

    def test_the_texts_for_the_agent_fit_its_chat_or_its_job(self):
        for system in ("mac", "windows", "linux"):
            said = {job: json.dumps([desk_mcp.handle(desk_mcp.Desk("/x", system=system, job=job), {"id": 1, "method": m}) for m in ("initialize", "tools/list")],
                                    ensure_ascii=False) for job in (False, True)}
            for text in ("the apps the user listed for this chat, in", "Open an app of the chat's list that", "the app's name as in the chat's list, or"):
                self.assertIn(text, said[False], system)
            for text in ("the apps on the user's list, in", "Open an app on the user's list that", "the app's name as in the user's list, or"):
                self.assertIn(text, said[True], system)
            # nobody is there: no tool asks, and the agent learns what "skipped" means
            self.assertIn("and may ask the user", said[False], system)
            self.assertNotIn("and may ask the user", said[True], system)
            self.assertIn("name it in your report", said[True], system)
            self.assertNotIn("name it in your report", said[False], system)
            self.assertNotIn("chat", said[True] + json.dumps([desk_mcp.STOPPED, desk_mcp.NOT_OPEN, desk_mcp.BUSY, desk_mcp.NOT_KNOWN]), system)


class ClosedFolderTest(JobCase):
    def test_both_sandboxes_close_it_to_all_but_the_jobs_own_agent(self):
        root, mine = str(self.jobs), str(self.jobs / "aa")
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            other, own = (sandbox.wrap(["x"], w)[2] for w in (["/w"], ["/w", mine]))
        for p in (other, own):
            self.assertIn(f'(deny file-read* file-write* (subpath "{root}"))', p)
        self.assertNotIn(mine, other)
        self.assertLess(own.index(f'(deny file-read* file-write* (subpath "{root}"))'), own.index(f'(allow file-read* file-write* (subpath "{mine}"))'))
        with mock.patch.object(sandbox, "kind", return_value="bwrap"):
            other, own = (sandbox.wrap(["x"], w) for w in (["/w"], ["/w", mine]))
        last = lambda a, x: len(a) - 1 - a[::-1].index(x)   # noqa: E731  bwrap goes by the last word on a place
        for a in (other, own):
            self.assertEqual(a[last(a, root) - 1], "--tmpfs")
        self.assertNotIn(mine, other)
        at = last(own, mine)
        self.assertEqual(own[at - 2:at + 1], ["--bind", mine, mine])
        self.assertGreater(at, last(own, root), "bound back after the folder was closed")

    @unittest.skipUnless(shutil.which("codex"), "needs Codex")
    def test_the_sandbox_of_this_codex_closes_the_folder(self):
        cli_agent._codex_closes.cache_clear()
        with mock.patch.dict(os.environ, {"CODEX_HOME": str(self.tmp)}):
            self.assertTrue(cli_agent._codex_closes(desk_job.root()))
            self.assertEqual(list(self.jobs.iterdir()), [])
            cli_agent._codex_closes.cache_clear()
            with mock.patch.object(cli_agent, "_codex_shut", lambda kind: ["-c", f'permissions.{cli_agent._CODEX_PROFILE}.extends="{kind}"']):
                self.assertFalse(cli_agent._codex_closes(desk_job.root()), "it is tried, not believed")
        cli_agent._codex_closes.cache_clear()

    def test_codex_that_does_not_answer_or_is_old_does_not_close(self):
        for said in ("codex-cli 0.177.9", "", "codex"):
            cli_agent._codex_closes.cache_clear()
            with mock.patch.object(cli_agent.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, said, "")) as run:
                self.assertFalse(cli_agent._codex_closes(self.jobs))
            run.assert_called_once()
        cli_agent._codex_closes.cache_clear()

    def test_in_wsl_it_comes_back_after_the_windows_drives_are_closed(self):
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": "/mnt/c/Users/me/.practorum"}), mock.patch.object(sandbox, "wsl", return_value=True), \
                mock.patch.object(sandbox, "kind", return_value="bwrap"), mock.patch("os.makedirs"), \
                mock.patch.object(sandbox, "cache_dir", return_value="/c"), mock.patch.object(sandbox, "cache_env", return_value={}), \
                mock.patch.object(sandbox, "_user_dirs", return_value=[]):   # the caches make folders, which this fake state has none of
            mine = "/mnt/c/Users/me/.practorum/desk-jobs/aa"
            a = sandbox.wrap(["x"], ["/w", mine])
        drives, jobs = a.index("/mnt"), a.index("/mnt/c/Users/me/.practorum/desk-jobs")
        self.assertEqual((a[drives - 1], a[jobs - 1]), ("--tmpfs", "--tmpfs"))
        self.assertLess(drives, jobs)
        self.assertEqual(a[jobs + 1:jobs + 4], ["--bind", mine, mine])

    @unittest.skipUnless(sandbox.kind(), "needs a sandbox")
    def test_a_sandboxed_agent_is_answered_and_nobody_else_reads_or_writes_a_thing(self):
        if sandbox.kind() == "bwrap":   # a state folder in a temp folder could be moved as a whole there: it is in the home folder, as the app's is
            home = Path(tempfile.mkdtemp(dir=Path.home(), prefix=".practorum-test-")).resolve()
            self.addCleanup(shutil.rmtree, home, True)
            self.state, self.jobs = home, home / "desk-jobs"
            os.environ["PRACTORUM_STATE"] = str(home)   # JobCase puts it back
        self.state.mkdir(exist_ok=True)
        (self.state / "desk-jobs-on").touch()
        self.app({"ok": True, "apps": ["Notes"]}, answer={"ok": True, "text": "Nothing is missing."})
        tree = self.tmp / "tree"
        tree.mkdir()

        def run(argv, writable, **kw):
            return subprocess.run(sandbox.wrap(argv, writable, **kw), capture_output=True, text=True, timeout=60)
        with desk_job.opened("run", **RUN) as one, desk_job.opened("run", **RUN) as two:
            self.assertTrue(one.ok and two.ok)
            log = self.jobs / f"{one.id}.log.jsonl"
            log.write_text("the log")
            (two.folder / "desk" / "responses" / "r").write_text("theirs")
            call = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "setup", "arguments": {}}}
            argv = [sys.executable, "-I", "-B", str(ROOT / "practorum" / "desk_mcp.py"), "--dir", str(one.folder), "--system", app_system()]
            p = subprocess.Popen(sandbox.wrap(argv, [tree, one.reach()]), stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            p.stdin.write(json.dumps(call) + "\n")
            p.stdin.flush()
            said = p.stdout.readline()
            _, err = p.communicate(timeout=30)
            self.assertIn("Nothing is missing.", said, err)
            record = (self.jobs / f"{one.id}.json").read_text()
            # a build or a check, the agent program itself, another job's agent, and this job's agent outside its own folder
            for who, writable, kw, own in (("build", [tree], {}, None), ("agent", [tree], {"signin": True}, None), ("other job", [tree, two.reach()], {}, two),
                                           ("its own agent", [tree, one.reach()], {}, one)):
                for f in (self.jobs / f"{one.id}.json", self.jobs / f"{one.id}.app.json", log):
                    r = run(["cat", str(f)], writable, **kw)
                    self.assertTrue(r.returncode and not r.stdout, (who, f.name, r.stdout))
                    run(["sh", "-c", f"echo forged > '{f}'"], writable, **kw)
                    run(["sh", "-c", f"mv '{f}' '{tree}/x'; rm -f '{f}'"], writable, **kw)
                for job in (one, two):
                    inside = run(["sh", "-c", f"ls '{job.folder}/desk' && cat '{job.folder}'/desk/responses/*; echo x > '{job.folder}/desk/requests/f'"], writable, **kw)
                    self.assertEqual("requests" in inside.stdout, job is own, (who, inside))
                    self.assertEqual((job.folder / "desk" / "requests" / "f").exists(), job is own, who)
                    (job.folder / "desk" / "requests" / "f").unlink(missing_ok=True)
                listed = run(["ls", str(self.jobs)], writable, **kw).stdout
                self.assertNotIn(f"{one.id}.json", listed, who)
                run(["sh", "-c", f"mv '{self.jobs}' '{self.state}/moved'; mv '{self.state}' '{self.tmp}/moved'; echo x > '{self.jobs}/forged.json'"], writable, **kw)
            self.assertEqual(((self.jobs / f"{one.id}.json").read_text(), log.read_text()), (record, "the log"))
            # its own agent cannot put a link in the place of the job's folder, and one in the place of its own part is never followed
            run(["sh", "-c", f"mv '{one.folder}' '{tree}/was'; rm -rf '{one.folder}'; ln -s '{self.tmp}' '{one.folder}'"], [tree, one.reach()])
            self.assertTrue(one.folder.is_dir() and not one.folder.is_symlink())
            desk = one.folder / "desk"
            desk.mkdir(exist_ok=True)
            run(["sh", "-c", f"rm -rf '{desk}'; ln -s '{self.tmp}' '{desk}'"], [tree, one.reach()])
            if desk.is_symlink():
                with self.assertRaisesRegex(RuntimeError, "replaced"):
                    one.reach()
            else:
                self.assertEqual(one.reach(), desk)
            self.assertEqual(sorted(p.name for p in self.jobs.iterdir() if p.is_dir()), sorted([one.id, two.id]))
            self.assertFalse((self.jobs / "forged.json").exists())


class FakeTime:
    def __init__(self):
        self.t = 1000.0

    def __call__(self):
        return self.t


class WaitTest(JobCase):
    """Wait for me: the job's clocks stand still while a question waits for the user, and only then."""
    def setUp(self):
        super().setUp()
        self.app_json = self.tmp / "x.app.json"
        self.now = FakeTime()

    def say(self, waiting):
        self.app_json.write_text(json.dumps({"ok": True, **({"waiting_since": 1.0} if waiting else {})}))

    def go(self, clock, seconds):
        """Time goes on, and the engine looks at the clock each 30 s, as _call and _stream do."""
        for _ in range(int(seconds // 30)):
            self.now.t += 30
            clock.left()

    def test_a_question_of_two_hours_leaves_the_rest_of_thirty_minutes(self):
        clock = desk_job.Clock(1800, self.app_json, now=self.now)
        self.say(False)
        self.go(clock, 600)
        self.assertEqual(clock.left(), 1200)
        self.say(True)
        self.go(clock, 7200)
        self.assertTrue(clock.waiting())
        self.assertAlmostEqual(clock.left(), 1200, delta=30, msg="the first look after the question opened counts as running")
        self.say(False)
        self.go(clock, 600)
        self.assertFalse(clock.waiting())
        self.assertAlmostEqual(clock.left(), 600, delta=30)
        self.go(clock, 660)
        self.assertLess(clock.left(), 0, "without a question it ends in time, as today")

    def test_a_missing_or_broken_answer_never_stops_the_clock(self):
        for said in (None, "{", "[]", '{"waiting_since": "soon"}'):
            if said is None:
                self.app_json.unlink(missing_ok=True)
            else:
                self.app_json.write_text(said)
            clock = desk_job.Clock(60, self.app_json, now=self.now)
            self.go(clock, 90)
            self.assertFalse(clock.waiting(), said)
            self.assertLess(clock.left(), 0, said)

    def test_it_stands_still_only_while_the_app_that_asked_lives(self):
        me = [os.getpid(), desk_job.proc_started(os.getpid())]
        for app, waits in ((me, True), ([os.getpid(), me[1] + 1], False), ([2 ** 22 + 7, 1], False)):
            self.app_json.write_text(json.dumps({"ok": True, "waiting_since": 1.0, "app": app}))
            clock = desk_job.Clock(60, self.app_json, now=self.now)
            self.go(clock, 90)
            self.assertEqual(clock.waiting(), waits, app)

    def test_it_stands_still_for_twelve_hours_at_most(self):
        # Practorum crashed with the question open and never came back: the mark stays, the clock goes on after 12 h
        clock = desk_job.Clock(1800, self.app_json, now=self.now)
        self.say(True)
        clock.left()
        self.go(clock, 12 * 3600)
        self.assertFalse(clock.waiting())
        self.go(clock, 1830)
        self.assertLess(clock.left(), 0)

    def test_the_runs_time_stands_still_with_it_and_a_merge_that_waits_meanwhile_counts_once(self):
        b = budget.Budget(max_seconds=1800)
        with mock.patch.object(budget.time, "monotonic", self.now):
            b.start()
            clock = desk_job.Clock(1800, self.app_json, run=b, now=self.now)
            self.say(False)
            self.go(clock, 600)
            self.say(True)
            self.go(clock, 60)
            b.hold()   # a merge waits for the user too
            self.go(clock, 3600)
            self.say(False)
            self.go(clock, 30)
            self.assertFalse(clock.waiting())
            self.now.t += 3600
            b.go_on()   # the merge was answered
            clock.close()
            self.assertAlmostEqual(b.remaining()["seconds"], 1800 - 600 - 30, delta=31)
            b.check()
            # a call that ends while the question waits gives the run its time back
            self.say(True)
            self.go(clock, 30)
            self.now.t += 600
            clock.close()
            self.now.t += 60
            self.assertAlmostEqual(b.remaining()["seconds"], 1800 - 600 - 30 - 60 - 30, delta=31)

    def test_the_twelve_hours_are_for_all_calls_of_a_job_together(self):
        job = desk_job.Job({})
        self.say(True)
        first = desk_job.Clock(1800, self.app_json, job=job, now=self.now)
        first.left()
        self.go(first, 8 * 3600)
        first.close()
        second = desk_job.Clock(1800, self.app_json, job=job, now=self.now)
        second.left()
        self.go(second, 4 * 3600 + 60)
        self.assertFalse(second.waiting(), "eight hours stood still in the first call")
        self.assertAlmostEqual(second.left(), 1800 - 60, delta=31)

    def test_two_clocks_past_the_twelve_hours_never_count_backwards(self):
        job = desk_job.Job({})
        self.say(True)
        clock = desk_job.Clock(1800, self.app_json, job=job, now=self.now)
        clock.left()
        self.now.t += 30
        job.stood = desk_job.Clock.MAX_WAIT + 600   # the other clock of the job went past the cap meanwhile
        self.assertAlmostEqual(clock.left(), 1800 - 30)
        self.assertFalse(clock.waiting())
        self.assertEqual(job.stood, desk_job.Clock.MAX_WAIT + 600, "the job's stood time never goes down")

    def test_the_runs_time_does_not_run_out_while_it_is_held(self):
        b = budget.Budget(max_seconds=1800, max_steps=100)
        with mock.patch.object(budget.time, "monotonic", self.now):
            b.start()
            self.now.t += 600
            b.hold()
            self.now.t += 7200
            # a parallel build checks meanwhile, and the status line shows what is left
            self.assertEqual(b.remaining()["seconds"], 1200)
            b.check()
            b.spend()
            b.go_on()
            self.now.t += 60
            self.assertEqual(b.remaining()["seconds"], 1140)

    def call(self, waiting, said=None):
        """A fake agent whose one tool call takes 1.5 s, past its limit of 0.5 s."""
        if said is None:
            self.say(waiting)
        else:
            self.app_json.write_text(said)
        job = mock.Mock(app_json=self.app_json, run=None, stood=0.0)
        code = "import time; print('a', flush=True); time.sleep(1.5); print('b')"
        with mock.patch.object(cli_agent, "_CLOCK_SLICE", 0.1):
            return cli_agent._call([sys.executable, "-c", code], ".", None, 0.5, None, job=job)

    def test_an_agent_whose_call_waits_for_the_user_goes_on_past_its_limit(self):
        self.assertEqual(self.call(True).stdout.split(), ["a", "b"], "the output of each slice is kept")
        for said in (None, "{"):
            with self.assertRaises(subprocess.TimeoutExpired):
                self.call(False, said)

    def test_a_streaming_agent_whose_call_waits_goes_on_past_its_limit(self):
        code = "import time; print('a', flush=True); time.sleep(1.5); print('b')"
        argv = lambda model: [sys.executable, "-c", code]
        eng = cli_agent.CliAgentEngine(cli_agent.Backend(name="stub", read_argv=argv, write_argv=argv, stream_argv=argv,
                                                         stream_kind="text", prompt_via="arg", parse=lambda out: out), build_timeout=0.5)
        job = mock.Mock(app_json=self.app_json, run=None, wait=630.0, stood=0.0)
        eng.computer = {"dir": str(self.tmp), "system": "mac", "job": job}
        with mock.patch.object(cli_agent, "_CLOCK_SLICE", 0.1):
            self.say(True)
            self.assertEqual(eng._stream(argv(""), ".", None, None, idle=0.3)[0], "b")
            self.say(False)
            with self.assertRaisesRegex(RuntimeError, "timed out"):
                eng._stream(argv(""), ".", None, None)

    @mock.patch.object(sandbox, "kind", return_value="sandbox-exec")
    def test_only_a_wait_job_gets_the_long_tool_limit_and_only_an_agent_program_that_keeps_the_call_open_asks_for_it(self, _):
        self.state.mkdir()
        self.mark.touch()
        self.app({"ok": True, "apps": ["Notes"], "wait": True})
        with desk_job.opened("run", **RUN, can_wait=True) as job:
            self.assertEqual(job.wait, desk_job.WAIT_SECONDS)
        self.assertTrue(self.records[-1]["can_wait"])
        self.assertTrue(CliAgentEngine(CLAUDE_CODE).job_waits())
        self.assertFalse(CliAgentEngine(CODEX).job_waits())


if __name__ == "__main__":
    unittest.main()
