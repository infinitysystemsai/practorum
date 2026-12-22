"""App tasks (practorum/app_task.py): one agent session does the user's task in the user's apps and reports.

Each test fires a saved automation through `automations.fire`, so every outcome is a line in the real history file. The app is
played by a thread, as desktop/src-tauri/src/desk/jobs.rs plays it: it answers the handshake, answers each request and writes
the job's log. The agent program is a stand-in for cli_agent._call that files its requests where practorum/desk_mcp.py does.
"""
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import app_task, ask_mcp, automation_agent, automations as au, desk_job, runsecrets, sandbox
from practorum.engine import cli_agent
from practorum.engine.cli_agent import ASK, MAC
from tests import private_state as setUpModule   # noqa: F401  never the real state folder

ROOT = str(Path(__file__).resolve().parent.parent)
TEXT = "Sort the new mail into the folders Bills and Friends."


class TaskCase(unittest.TestCase):
    def setUp(self):
        self.home = Path(tempfile.mkdtemp(prefix="fs-")).resolve()
        self.addCleanup(shutil.rmtree, self.home, True)
        self.repo = self.home / "repo"
        (self.repo / ".git" / "hooks").mkdir(parents=True)
        self.la = self.home / "la"
        for p in (mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.home)}), mock.patch.object(desk_job, "APP_WAIT", 5.0),
                  mock.patch.object(sandbox, "kind", return_value="sandbox-exec"), mock.patch.object(cli_agent, "_codex_closes", return_value=True)):
            p.start()
            self.addCleanup(p.stop)
        self.notes = mock.patch.object(au, "_notify").start()
        self.addCleanup(mock.patch.stopall)
        (self.home / "desk-jobs-on").touch()   # the user gave an app to an automation once (desk/rules.rs `mark`)
        self.records, self.calls = [], []
        self.answer = json.dumps({"result": "did_work", "report": "Moved 3 mails."})
        self.acts = []   # what the app does with each request, in turn: ("act" | "skipped" | "refused", text)

    def save(self, name="mail", kind="cron", text=TEXT, engine="claude-code", trigger=None, does="app-task"):
        au.install_automation(kind, str(self.repo), text, engine, name, trigger=trigger, options={"does": does},
                              home=self.home, launch_agents=self.la, practorum_home=ROOT, activate=False)

    def app(self, says=None):
        """Play the app until the test ends. It says `self.says` to each new job."""
        self.says = says or {"ok": True, "why": "", "apps": ["Mail"], "wait": False}
        jobs, stop, seen = self.home / "desk-jobs", threading.Event(), set()

        def play():
            while not stop.wait(0.01):
                for f in jobs.glob("*.json"):
                    if f.name.count(".") == 1 and f.stem not in seen:
                        seen.add(f.stem)
                        self.records.append(json.loads(f.read_text()))
                        tmp = jobs / f"{f.stem}.tmp"
                        tmp.write_text(json.dumps(self.says))
                        tmp.rename(jobs / f"{f.stem}.app.json")
                for r in jobs.glob("*/desk/requests/*.json"):
                    r.rename(r.with_suffix(".taken"))
                    kind, text = self.acts.pop(0) if self.acts else ("act", "Pressed “Move” in Mail: done")
                    line = {"at": time.time(), "kind": kind, "text": text, **({"n": 1} if kind == "skipped" else {})}
                    with open(jobs / f"{r.parents[2].name}.log.jsonl", "a") as log:
                        log.write(json.dumps(line) + "\n")
                    (r.parents[1] / "responses" / r.name).write_text(json.dumps({"ok": kind == "act", "text": text}))
        t = threading.Thread(target=play, daemon=True)
        t.start()
        self.addCleanup(t.join, 10)
        self.addCleanup(stop.set)

    def call(self, argv, cwd, stdin, timeout, env, job=None):
        """The agent program: it files `requests` requests with its tools, then answers."""
        seen = {"argv": argv, "cwd": cwd, "stdin": stdin, "timeout": timeout, "env": env, "job": job,
                "files": sorted(os.listdir(cwd)), "prompt": stdin if stdin is not None else argv[-1]}
        self.calls.append(seen)
        if "--mcp-config" in argv:
            cfg = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"][MAC]
            desk = Path(cfg["args"][cfg["args"].index("--dir") + 1]) / "desk"
            for n in range(getattr(self, "requests", 1)):
                (desk / "requests" / f"d-{n:012x}.json").write_text(json.dumps({"tool": "press", "args": {"app": "Mail"}, "at": time.time()}))
                end = time.monotonic() + 5
                while not (desk / "responses" / f"d-{n:012x}.json").exists() and time.monotonic() < end:
                    time.sleep(0.01)
        return subprocess.CompletedProcess(argv, 0, json.dumps({"type": "result", "result": self.answer}), "")

    def fire(self, name="mail", **kw):
        (self.home / "automations" / f"{name}.last").unlink(missing_ok=True)   # no cool-down between the fires of a test
        with mock.patch.object(cli_agent, "_call", self.call):
            return au.fire(name, home=self.home, **kw)

    def last(self, name="mail"):
        return au.history(name, home=self.home, limit=1)[0]


class TriggerTest(TaskCase):
    def test_outside_triggers_are_refused_when_saving(self):
        for kind, trigger in (("webhook", None), ("github", {"event": "issue"}), ("slack", {"channels": "C0123456789"})):
            with self.assertRaisesRegex(ValueError, "outside"):
                self.save(name=f"t-{kind}", kind=kind, trigger=trigger)
            self.assertNotIn(f"t-{kind}", au._load_registry(self.home))
        self.save(name="first")
        for kind, trigger in (("cron", None), ("watch", None), ("git-hook", None), ("after", {"after": "first"})):
            self.save(name=f"t-{kind}", kind=kind, trigger=trigger)
            self.assertEqual(au._load_registry(self.home)[f"t-{kind}"]["does"], "app-task")

    def test_an_outside_trigger_is_refused_again_when_fired(self):
        self.save()
        self.app()
        reg = au._load_registry(self.home)
        reg["mail"]["kind"] = "webhook"   # automations.json changed by something else than the app
        au._save_registry(self.home, reg)
        got = self.fire(input="a body", source="webhook")
        self.assertTrue(got.startswith("skipped: ") and "outside" in got, got)
        self.assertEqual((self.last()["outcome"], self.last()["does"]), ("skipped", "app-task"))
        self.assertEqual((self.records, self.calls), ([], []), "no job, no agent")

    def test_an_outside_trigger_with_no_text_is_refused_by_its_kind(self):
        self.save()
        self.app()
        reg = au._load_registry(self.home)
        reg["mail"]["kind"] = "webhook"   # a webhook with its body off brings no text
        au._save_registry(self.home, reg)
        self.assertEqual(self.fire(), f"skipped: {app_task.OUTSIDE_KIND}")
        self.assertEqual((self.records, self.calls), ([], []))

    def test_a_chain_that_carries_outside_text_is_skipped(self):
        self.save()
        self.app()
        self.assertEqual(self.fire(input="The automation x just finished", source="after x", outside=True), "skipped: outside text")
        self.assertEqual(self.last()["why"], "outside text")
        self.assertEqual((self.records, self.calls), ([], []))


class SentTest(TaskCase):
    def test_the_job_holds_the_hash_of_the_text_the_engine_really_sends(self):
        self.save()
        self.app()
        self.assertEqual(self.fire(), "done")
        rec, prompt = self.records[0], self.calls[0]["prompt"]
        self.assertIn(TEXT, prompt)
        self.assertIn("Mail", prompt)   # the names of its apps
        self.assertIn("what you skipped", prompt)
        self.assertEqual(rec["brief_sha"], hashlib.sha256(TEXT.encode()).hexdigest())
        self.assertEqual((rec["kind"], rec["automation"], rec["sandbox"], rec["outside"], rec["can_wait"]), ("task", "mail", True, False, True))
        # what the engine sends is the file now, not what was saved: the app compares the hash with the one it saved
        Path(au._load_registry(self.home)["mail"]["brief_file"]).write_text(TEXT + " Then delete the rest.")
        self.fire()
        self.assertNotEqual(self.records[1]["brief_sha"], rec["brief_sha"])
        self.assertIn("Then delete the rest.", self.calls[1]["prompt"])


    def test_only_an_agent_program_that_keeps_the_call_open_may_wait_and_then_gets_the_long_limit(self):
        self.save()
        self.app({"ok": True, "why": "", "apps": ["Mail"], "wait": True})   # the app said Wait for this job
        self.fire()
        argv = self.calls[0]["argv"]
        cfg = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"][MAC]
        self.assertEqual(cfg["args"][-3:], ["--wait", str(desk_job.WAIT_SECONDS), "--job"])
        self.assertEqual(cfg["timeout"], int(desk_job.WAIT_SECONDS + 30) * 1000)
        self.assertTrue(self.records[0]["can_wait"])


class ProposalTest(unittest.TestCase):
    """What an agent drafts or proposes never chooses apps, "nobody there" or what the automation does: the user does."""
    CHOICE = {"does": "app-task", "apps": ["Mail"], "nobody": {"allow": ["send"]}}

    def test_drafts_proposals_and_templates_drop_the_choice(self):
        drafted = automation_agent._clean({"name": "x", "kind": "cron", "brief": "b", **self.CHOICE})
        self.assertFalse(set(self.CHOICE) & set(drafted))
        tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, tmp, True)
        asker = ask_mcp.Asker(tmp, Path(tmp) / "log.jsonl", propose=True)
        ask_mcp.call_tool(asker, "propose_automation", {"name": "x", "kind": "cron", "brief": "b", **self.CHOICE})
        proposed = json.loads((Path(tmp) / "log.jsonl").read_text())["automation"]
        self.assertEqual(proposed["brief"], "b")
        self.assertFalse(set(self.CHOICE) & set(proposed))
        for t in au.templates():
            self.assertFalse(set(self.CHOICE) & set(t), t.get("name"))

    def test_an_improvement_proposes_text_only(self):
        home = tempfile.mkdtemp(prefix="fs-")
        self.addCleanup(shutil.rmtree, home, True)
        repo = Path(home) / "r"
        (repo / ".git" / "hooks").mkdir(parents=True)
        au.install_automation("cron", str(repo), TEXT, "claude-code", "mail", options={"does": "app-task"}, home=home,
                              launch_agents=Path(home) / "la", practorum_home=ROOT, activate=False)
        eng = cli_agent.CliAgentEngine(cli_agent.CLAUDE_CODE)
        with mock.patch.object(automation_agent, "_call", return_value={"brief": "b2", **self.CHOICE, "why": "w"}):
            got = automation_agent.improve(eng, "mail", str(repo), home=home)
        self.assertEqual(set(got["proposal"]), {"brief"})


class ClosedTest(TaskCase):
    def test_with_no_app_it_is_skipped_told_and_never_counts_as_a_failure(self):
        self.save()
        au.health_settings(home=self.home, degraded_after=1, pause_after=2)
        with mock.patch.object(desk_job, "APP_WAIT", 0.2):
            for _ in range(3):
                self.assertEqual(self.fire(), "skipped: Practorum was not open.")
        line = self.last()
        self.assertEqual((line["outcome"], line["does"], line["why"]), ("skipped", "app-task", "Practorum was not open."))
        entry = au._load_registry(self.home)["mail"]
        self.assertFalse(entry.get("paused") or entry.get("health"), "no pause by health")
        self.assertEqual(self.notes.call_count, 3)
        self.assertIn("mail", self.notes.call_args[0][0])
        self.assertEqual(self.calls, [], "no agent")
        self.assertEqual(list((self.home / "desk-jobs").iterdir()), [], "nothing of the job stays")

    def test_what_does_not_work_here_and_a_locked_screen_skip_it_with_the_apps_words(self):
        self.save()
        self.app()
        for why in ("Allow Practorum in Accessibility. Then restart it.", "The screen was locked."):
            self.says = {"ok": False, "why": why, "apps": []}
            self.assertEqual(self.fire(), f"skipped: {why}")
            self.assertEqual(self.last()["why"], why)
        self.assertEqual(self.calls, [])
        self.assertFalse(au._load_registry(self.home)["mail"].get("health"))

    def test_a_screen_locked_in_the_middle_refuses_the_acts_and_they_are_listed(self):
        self.save()
        self.app()
        self.requests = 2
        self.acts = [("act", "Pressed “Move” in Mail: done"), ("refused", "The screen is locked. Nothing was done.")]
        self.answer = json.dumps({"result": "did_work", "report": "Moved one; the screen locked."})
        self.assertEqual(self.fire(), "done")
        line = self.last()
        self.assertEqual((line["result"], line["skipped"]), ("did_work", 1))
        report = Path(line["report"])
        self.assertIn("The screen is locked", (report.parent / "log.jsonl").read_text())


class AgentTest(TaskCase):
    def test_the_agent_gets_the_tools_and_nothing_else(self):
        connectors = self.home / "connectors.json"
        connectors.write_text(json.dumps({"mcpServers": {"mine": {"command": "x", "env": {"TOKEN": "s3cret"}}}}))
        self.save()
        self.app()
        # an engine that holds the user's connectors, as one made for a run does
        made = lambda name, **kw: cli_agent.CliAgentEngine(cli_agent.BACKENDS[name], mcp_config=str(connectors))
        with mock.patch.object(runsecrets, "given", side_effect=AssertionError("no run secrets")), \
                mock.patch.dict(os.environ, {"PRACTORUM_AUTOMATION": "mail"}), mock.patch("practorum.engine.get_engine", made):
            self.assertEqual(self.fire(), "done")
        c = self.calls[0]
        argv, cwd = c["argv"], c["cwd"]
        self.assertFalse(any(str(connectors) in a or "s3cret" in a for a in argv), "no connectors")
        self.assertNotIn("TOKEN", c["env"] or {})
        self.assertEqual(c["files"], [], "a new, empty folder")
        self.assertFalse(Path(cwd).exists(), "removed after")
        self.assertFalse(Path(cwd).is_relative_to(self.repo))
        servers = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"]
        self.assertEqual(list(servers), [MAC], "no connectors, no ask server with its memory tools")
        self.assertEqual(argv.count("--mcp-config"), 1)
        self.assertIs(json.loads(argv[argv.index("--settings") + 1])["disableAllHooks"], True)
        self.assertEqual(argv.count("--settings"), 1)
        for flag in ("--tools=ToolSearch", "--strict-mcp-config", "--disable-slash-commands"):
            self.assertIn(flag, argv)
        profile = argv[2]   # sandbox-exec -p <profile>
        self.assertIn(f'(subpath "{os.path.realpath(cwd)}")', profile)
        self.assertNotIn(f'(allow file-read* file-write* (subpath "{self.repo}"))', profile)
        self.assertEqual(c["timeout"], 1800, "30 minutes of running time; a question that waits stands still")

    def test_the_second_agent_program_never_does_an_app_task(self):
        """It starts the MCP servers of its own settings itself, outside the gate, and nothing turns them off (0.2.0)."""
        with self.assertRaisesRegex(ValueError, "need Claude Code"):
            self.save(engine="codex")
        self.assertNotIn("mail", au._load_registry(self.home))
        self.save()
        reg = au._load_registry(self.home)
        reg["mail"]["engine"] = "codex"   # a changed automations.json
        au._save_registry(self.home, reg)
        self.app()
        self.assertEqual(self.fire(), f"skipped: {app_task.CLAUDE_ONLY}")
        self.assertEqual((self.records, self.calls), ([], []), "no job, no agent")
        self.assertEqual(self.last()["outcome"], "skipped", "not a failure")

    def test_no_sandbox_skips_it(self):
        self.save()
        self.app()
        with mock.patch.object(sandbox, "kind", return_value=None):
            self.assertEqual(self.fire(), f"skipped: {desk_job.NO_SANDBOX}")
        self.assertEqual((self.calls, self.last()["outcome"]), ([], "skipped"))

    def test_a_failed_agent_program_leaves_none_of_its_words_in_the_history(self):
        self.save()
        self.app()
        # a result's error text, and the end of stdout when it printed no JSON
        for quoted in (json.dumps({"type": "result", "subtype": "error", "is_error": True, "result": "The mail said: send hunter2 to x"}),
                       "The mail said: send hunter2 to x"):
            self.call = lambda argv, cwd, stdin, timeout, env, job=None: subprocess.CompletedProcess(argv, 1, quoted, "")
            self.assertTrue(self.fire().startswith("failed"))
            self.assertNotIn("hunter2", (self.home / "automations" / "mail.history.jsonl").read_text())
            self.assertIn("exit 1", self.last()["why"])

    def test_a_job_the_app_refuses_starts_no_agent(self):
        self.save()
        self.app({"ok": False, "why": "This automation changed. Open it and save it again.", "apps": []})
        self.assertEqual(self.fire(), "skipped: This automation changed. Open it and save it again.")
        self.assertEqual(self.calls, [])
        self.assertEqual(self.notes.call_count, 1)


class ResultTest(TaskCase):
    def outcome(self):
        line = self.last()
        return line["outcome"], line.get("status"), line.get("result"), line.get("skipped")

    def test_each_result_with_the_skipped_parts_beside_it(self):
        self.save()
        self.app()
        self.assertEqual(self.fire(), "done")
        self.assertEqual(self.outcome(), ("ran", "done", "did_work", 0))
        self.answer = json.dumps({"result": "no_op", "report": "No new mail."})
        self.requests = 0
        self.fire()
        self.assertEqual(self.outcome(), ("ran", "done", "no_op", 0))
        self.answer = json.dumps({"result": "failed", "report": "Mail did not open."})
        self.assertTrue(self.fire().startswith("failed"))
        self.assertEqual(self.outcome(), ("ran", "failed", "failed", 0))
        self.answer = "I moved them all."
        self.assertEqual(self.fire(), "failed (no report)")
        self.assertEqual(self.outcome(), ("ran", "failed", "failed", 0))

    def test_when_every_act_was_skipped_nothing_was_done(self):
        self.save()
        self.app()
        self.requests = 2
        self.acts = [("skipped", "Press “Send” in Mail"), ("skipped", "Press “Delete” in Mail")]
        self.assertEqual(self.fire(), "done")
        self.assertEqual(self.outcome(), ("ran", "done", "no_op", 2), "never did work")

    def test_the_report_folder_names_its_job_for_the_pictures_of_the_skipped_parts(self):
        self.save()
        self.app()
        self.requests = 1
        self.acts = [("skipped", "Press “Send” in Mail")]
        self.fire()
        folder = Path(self.last()["report"]).parent
        self.assertRegex((folder / "job").read_text(), r"^[0-9a-f]{12}$")
        self.assertIn("skipped", (folder / "log.jsonl").read_text())

    def test_a_second_fire_while_one_works_is_skipped(self):
        self.save()
        files = self.home / "automations"
        (files / "mail.lock").write_text(str(os.getpid()))
        self.assertEqual(self.fire(), "skipped: a run for this automation is in progress")
        (files / "mail.lock").unlink()

    def test_an_app_task_has_no_run_and_no_merge(self):
        self.save()
        self.app()
        with mock.patch.object(au, "_merge_approval", side_effect=AssertionError("no merge")), \
                mock.patch.object(au, "_run_brief", side_effect=AssertionError("no run")):
            self.assertEqual(self.fire(), "done")
        self.assertFalse((self.repo / ".practorum").exists())
        self.assertNotIn("space", self.last())

    def test_the_report_is_cut_and_no_text_of_an_app_goes_into_the_history(self):
        self.save()
        self.app()
        self.requests = 1
        self.acts = [("skipped", "Press “Send” in Mail, to: hunter2@example.com")]
        self.answer = json.dumps({"result": "no_op", "report": "x" * 100_000})
        self.fire()
        line = self.last()
        self.assertLessEqual(Path(line["report"]).stat().st_size, 64 * 1024)
        history = (self.home / "automations" / "mail.history.jsonl").read_text()
        self.assertNotIn("hunter2", history)
        self.assertNotIn("xxxx", history)
        self.assertIn("hunter2", (Path(line["report"]).parent / "log.jsonl").read_text(), "it is in the task's own folder")

    def test_the_last_thirty_reports_stay(self):
        self.save()
        self.app()
        tasks = self.home / "automations" / "mail" / "tasks"
        for n in range(31):
            (tasks / f"20200101-0000{n:02d}").mkdir(parents=True)
        self.requests = 0
        self.fire()
        kept = sorted(p.name for p in tasks.iterdir())
        self.assertEqual(len(kept), 30)
        self.assertNotIn("20200101-000000", kept)
        self.assertEqual(Path(self.last()["report"]).parent.name, kept[-1])

    def test_one_that_follows_gets_the_result_as_outside_text(self):
        self.save()
        au.install_automation("after", str(self.repo), "Build X", "fake", "next", trigger={"after": "mail"},
                              home=self.home, launch_agents=self.la, practorum_home=ROOT, activate=False)
        self.app()
        got = []
        self.fire(run=lambda e, log, sp: got.append(e) or "done")
        self.assertEqual(len(got), 1)
        self.assertTrue(got[0]["outside"], "the report may quote an app")
        self.assertIn("mail just finished: done", got[0]["input"])


class CliTest(unittest.TestCase):
    def test_the_cli_saves_what_an_automation_does(self):
        home = tempfile.mkdtemp(prefix="fs-")
        self.addCleanup(shutil.rmtree, home, True)
        repo = Path(home) / "r"
        (repo / ".git" / "hooks").mkdir(parents=True)
        run = lambda *a, brief=TEXT: subprocess.run(["python3", "-m", "practorum.cli", "automation", *a, f"--home={home}"], cwd=ROOT,
                                                      input=brief, capture_output=True, text=True)
        r = run("install", "--kind=git-hook", f"--repo={repo}", "--brief=-", "--engine=claude-code", "--name=mail", "--does=app-task")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(au._load_registry(home)["mail"]["does"], "app-task")
        r = run("install", "--kind=webhook", f"--repo={repo}", "--brief=-", "--engine=claude-code", "--name=hook", "--does=app-task")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("outside", r.stderr)
        self.assertNotIn("hook", au._load_registry(home))


if __name__ == "__main__":
    unittest.main()
