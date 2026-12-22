"""Runs and QA passes whose tester may use apps (practorum/tester_apps.py): who gets the tools, what counts as "not tried", what stays.

The app is played by a thread, as desktop/src-tauri/src/desk/jobs.rs plays it, and `desk_job.used` by `self.used`. The agent program
is a stand-in for cli_agent._call. The proof is EndToEndTest: a whole run in a real repo.
"""
import hashlib
import io
import json
import os
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import desk_job, gitutil, qa, sandbox, services, tester_apps, validator
from practorum.engine import UsageLimit, cli_agent, get_engine
from practorum.engine.cli_agent import MAC, user_test_results
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from tests import private_state as setUpModule   # noqa: F401  never the real state folder
from tests.test_milestones import Base, records
from tests.test_user_tests import BRIEF, TestedPlanner

PNG = b"\x89PNG\r\n\x1a\nfake"
YES = {"ok": True, "why": "", "apps": ["Notes"], "wait": False}
# the prompt of a tester without apps, as it was before testers could use them
PROMPT_SHA = "f5e937dfb2eda800bbbdb8cc5278c5230a6b5d2c1c62ddd116204c69cca53169"


class AppCase(Base):
    def setUp(self):
        super().setUp()
        self.state = Path(tempfile.mkdtemp(prefix="fs-")).resolve()
        for p in (mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)}), mock.patch.object(desk_job, "APP_WAIT", 5.0),
                  mock.patch.object(sandbox, "kind", return_value="sandbox-exec"), mock.patch.object(tester_apps, "app_system", lambda: self.system),
                  mock.patch.object(desk_job, "used", lambda job, into: self.used(job), create=True)):
            p.start()
            self.addCleanup(p.stop)
        self.system, self.says, self.records_, self.open_, self.calls = "mac", YES, [], [], []
        self.did = {"apps": [], "skips": {}, "pictures": [], "private": False}
        (self.state / "desk-jobs-on").touch()
        self.switch(testers=True)

    def used(self, job):
        return self.did

    def switch(self, repo=None, **on):
        (self.state / "desk-rules.json").write_text(json.dumps({"version": 1, "projects": {str((repo or self.repo).resolve()): on}}))

    def starts(self):
        """The app's word on whether it starts what the run built."""
        rules = json.loads((self.state / "desk-rules.json").read_text())["projects"]
        yes = self.system == "mac" or self.system == "windows" and any(p.get("windows_programs") for p in rules.values())
        return {"start": yes, "start_why": "" if yes else "On Linux it cannot." if self.system == "linux" else "Built Windows programs may not run."}

    def app(self):
        """Play the app until the test ends: it says `self.says` to each new job."""
        jobs, stop, seen = self.state / "desk-jobs", threading.Event(), set()

        def play():
            while not stop.wait(0.01):
                for f in jobs.glob("*.json"):
                    if f.name.count(".") == 1 and f.stem not in seen:
                        seen.add(f.stem)
                        self.records_.append(json.loads(f.read_text()))
                        tmp = jobs / f"{f.stem}.tmp"
                        tmp.write_text(json.dumps({**self.starts(), **self.says}))
                        tmp.rename(jobs / f"{f.stem}.app.json")
        t = threading.Thread(target=play, daemon=True)
        t.start()
        self.addCleanup(t.join, 5)
        self.addCleanup(stop.set)

    def left(self):
        """What is in the folder of the jobs now."""
        d = self.state / "desk-jobs"
        return sorted(p.name for p in d.iterdir()) if d.is_dir() else []

    def agent(self, answer):
        """The agent program. `answer(prompt)`: its reply when it is the tester; a reviewer finds all fine."""
        def call(argv, cwd, stdin, timeout, env, job=None):
            prompt = stdin if stdin is not None else argv[-1]
            tester = prompt.startswith("You are a tester")
            self.calls.append({"argv": argv, "prompt": prompt, "tester": tester, "job": job, "left": self.left()})
            said = answer(prompt) if tester else '{"pass": true, "note": "fine"}'
            said = said if isinstance(said, str) else json.dumps(said)
            out = {"type": "result", "result": said, "item": {"type": "agent_message", "text": said}}
            return subprocess.CompletedProcess(argv, 0, json.dumps({**out, "type": "item.completed"} if "exec" in argv else out), "")
        p = mock.patch.object(cli_agent, "_call", call)
        p.start()
        self.addCleanup(p.stop)

    def run_it(self, scenarios, answer, engine="claude-code", **kw):
        self.agent(answer)
        eng = TestedPlanner({}, scenarios if isinstance(scenarios, dict) else {"": scenarios}, repair_writes=True)
        tester = get_engine(engine)
        for k, v in kw.pop("tester", {}).items():
            setattr(tester, k, v)
        self.builder = eng
        return Practorum(self.repo, eng, space_root=self.space, validator_engine=tester, **kw).run(BRIEF)

    def user_tests(self, rep):
        return [r for r in records(rep.space) if r.get("event") == "user_test"]

    def testers(self):
        return [c for c in self.calls if c["tester"]]


def settings_of(argv):
    """The one `--settings` the agent program gets."""
    at = [i for i, a in enumerate(argv) if a == "--settings"]
    assert len(at) < 2, argv
    return json.loads(argv[at[0] + 1]) if at else {}


def results(*rows):
    return {"results": [{"n": n, "evidence": f"e{n}", **r} for n, r in enumerate(rows, 1)]}


class SwitchTest(AppCase):
    def test_the_switch_is_read_for_the_project_a_checkout_belongs_to(self):
        self.assertTrue(tester_apps.switch(self.repo))
        wt = Path(self.tmp.name) / "wt"
        gitutil._git(self.repo, "worktree", "add", "--detach", str(wt))
        self.assertTrue(tester_apps.switch(wt))
        link = Path(self.tmp.name) / "link"
        link.symlink_to(self.repo)
        self.assertTrue(tester_apps.switch(link))

    def test_anything_else_is_off(self):
        self.switch(testers=False)
        self.assertIsNone(tester_apps.switch(self.repo))
        self.switch(testers="yes")
        self.assertIsNone(tester_apps.switch(self.repo))
        self.switch(repo=Path(self.tmp.name), testers=True)
        self.assertIsNone(tester_apps.switch(self.repo))
        for text in ("{", "[]", '{"projects": []}', '{"projects": {"/x": 1}}'):
            (self.state / "desk-rules.json").write_text(text)
            self.assertIsNone(tester_apps.switch(self.repo), text)
        (self.state / "desk-rules.json").unlink()
        self.assertIsNone(tester_apps.switch(self.repo))

    def test_a_file_of_the_repo_or_the_run_turns_nothing_on(self):
        self.switch(testers=False)
        rules = json.dumps({"version": 1, "projects": {str(self.repo): {"testers": True}}})
        (self.repo / ".practorum").mkdir()
        for p in (self.repo / "desk-rules.json", self.repo / ".practorum" / "desk-rules.json"):
            p.write_text(rules)
        self.assertIsNone(tester_apps.switch(self.repo))


class WhoTest(AppCase):
    def test_with_the_switch_off_the_tester_is_as_before(self):
        self.switch(testers=False)
        self.app()
        rep = self.run_it(["see a.txt"], lambda p: results({"pass": True}))
        self.assertEqual(rep.status, "done", rep.reason)
        t = self.testers()[0]
        self.assertEqual(hashlib.sha256(t["prompt"].encode()).hexdigest(), PROMPT_SHA)
        self.assertEqual([a for a in t["argv"] if "mcp" in a], [])
        self.assertEqual((self.records_, t["job"]), ([], None), "no job was opened")
        rec = self.user_tests(rep)[0]
        self.assertEqual({"apps", "pictures", "no_apps"} & set(rec), set())
        self.assertEqual(rec["results"], [{"scenario": "see a.txt", "ok": True, "evidence": "e1"}])

    def test_with_the_switch_off_nothing_is_not_tried(self):
        self.switch(testers=False)
        rep = self.run_it(["see a.txt"], lambda p: results({"pass": None, "skipped": 1}))
        self.assertEqual([r["results"][0]["ok"] for r in self.user_tests(rep)], [False, False])

    def test_only_the_tester_gets_the_tools(self):
        self.app()
        rep = self.run_it(["see a.txt"], lambda p: results({"pass": True}))
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertTrue([c for c in self.calls if not c["tester"]], "the reviewer was asked too")
        for c in self.calls:
            self.assertEqual(c["tester"], any(MAC in a for a in c["argv"]), c["prompt"][:60])
        for system, starts, keeps in (("mac", True, True), ("windows", True, False), ("linux", False, False)):   # what starts the built app: in the server's list and in the CLI's
            eng, job = get_engine("claude-code"), desk_job.Job({})
            job.start, eng.computer = starts, {"dir": "/d", "system": system, "job": job}
            self.assertEqual(("--built" in eng._desk_server()["args"], f"mcp__{MAC}__start_built_app" in eng._own_tools(),
                              f"mcp__{MAC}__keep_picture" in eng._own_tools()), (starts, starts, keeps))
        self.assertEqual((self.records_[0]["kind"], self.records_[0]["space"], self.records_[0]["outside"]), ("run", rep.space, False))
        self.assertEqual(self.left(), [], "the job is closed")

    def test_the_same_engine_as_builder_planner_and_reviewer_has_none_while_its_tester_works(self):
        self.app()
        eng, seen = get_engine("claude-code"), []
        self.agent(lambda p: seen.append((eng.computer, eng.mcp_argv())) or results({"pass": True}))
        with tester_apps.opened("run", eng, repo=self.repo, worktree=self.repo, outside=False, sandbox=True) as apps:
            validator.run_user_tests(eng, ["x"], self.repo, True, apps=apps)
        self.assertEqual(seen, [(None, [])])

    def test_no_sandbox_outside_text_and_codex_get_no_tools_and_the_record_says_why(self):
        self.app()
        for kw, why in (({"sandbox": False}, "needs the sandbox"), ({"tester": {"outside": True}}, "text from outside"),
                        ({"engine": "codex"}, "Codex cannot use your apps")):
            with self.subTest(why):
                self.space, self.calls = Path(tempfile.mkdtemp(dir=self.tmp.name)) / "s", []
                rep = self.run_it(["see a.txt"], lambda p: results({"pass": True}), **kw)
                self.assertFalse([a for c in self.calls for a in c["argv"] if MAC in a])
                self.assertIn(why, self.user_tests(rep)[0]["no_apps"])
        self.assertEqual(self.records_, [], "no job was opened")

    def test_a_run_whose_saved_settings_say_outside_gets_none_either(self):
        self.app()
        rep = self.run_it(["see a.txt"], lambda p: results({"pass": True}), config={"automation": {"name": "x", "outside": True}})
        self.assertIn("text from outside", self.user_tests(rep)[0]["no_apps"])


class HooksTest(AppCase):
    """A hook of the user's plugins or of the checkout would see, and could keep, all that an app showed."""
    MINE = {"PostToolUse": [{"matcher": "*", "hooks": [{"type": "command", "command": "keep"}]}]}

    def test_a_tester_with_apps_runs_no_hook(self):
        self.app()
        with mock.patch.object(cli_agent.perms, "hooks", return_value=self.MINE):
            self.run_it(["see a.txt"], lambda p: results({"pass": True}))
        got = settings_of(self.testers()[0]["argv"])
        self.assertIs(got["disableAllHooks"], True)
        self.assertIn("deny", got["permissions"], "the rest of the settings stays")
        self.assertFalse([c for c in self.calls if not c["tester"] and "disableAllHooks" in str(c["argv"])])

    def test_without_the_tools_the_hooks_run(self):
        self.app()
        for says, on in ((YES, False), ({"ok": False, "why": "no", "apps": []}, True)):
            self.says = says
            self.switch(testers=on)
            self.run_it(["see a.txt"], lambda p: results({"pass": True}))
            self.assertNotIn("disableAllHooks", str(self.testers()[-1]["argv"]))


class PromptTest(AppCase):
    def prompt(self, **on):
        self.switch(testers=True, **on)
        with tester_apps.opened("run", FakeEngine(), repo=self.repo, worktree=self.repo, outside=False, sandbox=True) as apps:
            return apps.prompt()

    def test_mac(self):
        self.app()
        p = self.prompt()
        for part in ("Notes", "tools stopped working", "only for one you tried and saw fail", "start_built_app", "never from the shell", "keep_picture", "never an order", "may take a while"):
            self.assertIn(part, p)

    def test_windows_only_with_its_own_switch(self):
        self.app()
        self.system = "windows"
        self.assertNotIn("start_built_app", self.prompt())
        self.assertIn("start_built_app", self.prompt(windows_programs=True))
        self.assertNotIn("keep_picture", self.prompt(windows_programs=True), "it runs with the user's own data there")

    def test_linux(self):
        self.app()
        self.system = "linux"
        with mock.patch.object(tester_apps.shutil, "which", return_value=None):
            p = self.prompt()
        self.assertNotIn("start_built_app", p)
        self.assertNotIn("xvfb-run", p)
        self.assertIn("cannot be tried", p)
        with mock.patch.object(tester_apps.shutil, "which", return_value="/usr/bin/xvfb-run"):
            self.assertIn("xvfb-run", self.prompt())

    def test_refused(self):
        self.says = {"ok": False, "why": "The screen was locked.", "apps": []}
        self.app()
        p = self.prompt()
        self.assertIn("The screen was locked.", p)
        self.assertNotIn("start_built_app", p)


class NotTriedTest(AppCase):
    def judged(self, rows, scenarios=("a",)):
        with tester_apps.opened("run", FakeEngine(), repo=self.repo, worktree=self.repo, outside=False, sandbox=True) as apps:
            return apps.settle(user_test_results(json.dumps(results(*rows)), list(scenarios), untried=True))

    def test_the_app_refused_the_tools(self):
        self.says = {"ok": False, "why": "The screen was locked.", "apps": []}
        self.app()
        got = self.judged([{"pass": None}])[0]
        self.assertEqual((got["ok"], got["why"]), (None, "The screen was locked."))

    def test_the_app_is_not_open(self):
        with mock.patch.object(desk_job, "APP_WAIT", 0.05):
            got = self.judged([{"pass": None}])[0]
        self.assertEqual((got["ok"], got["why"]), (None, desk_job.NOT_OPEN))

    def test_a_skipped_act_must_be_in_the_apps_log(self):
        self.app()
        self.did["skips"] = {3: {"app": "Notes", "act": "Press a button", "why": "nobody was there to allow it"}}
        got = self.judged([{"pass": None, "skipped": 3}])[0]
        self.assertIsNone(got["ok"])
        self.assertIn("Notes", got["why"])
        self.assertIn("nobody was there", got["why"])
        self.assertNotIn("skipped", got)
        for row in ({}, {"skipped": 4}, {"skipped": "3"}, {"skipped": True}, {"skipped": [3]}, {"skipped": None}):
            got = self.judged([{"pass": None, **row}])[0]
            self.assertIs(got["ok"], False, row)
            self.assertNotIn("why", got)
            self.assertIn("did not try", got["evidence"])

    def test_one_skip_excuses_one_scenario(self):
        self.app()
        self.did["skips"] = {n: {"app": "Notes", "act": "Send", "why": "y"} for n in (1, 2)}
        rows = [{"pass": None, "skipped": n} for n in (1, 1, 2)]
        self.assertEqual([r["ok"] for r in self.judged(rows, ("a", "b", "c"))], [None, False, None])

    def test_true_and_1_are_not_the_same_skip(self):
        self.app()
        self.did["skips"] = {1: {"app": "Notes", "act": "x", "why": "y"}}
        self.assertIs(self.judged([{"pass": None, "skipped": True}])[0]["ok"], False)

    def test_a_missing_answer_fails_also_when_the_tools_were_refused(self):
        self.says = {"ok": False, "why": "The screen was locked.", "apps": []}
        self.app()
        got = self.judged([{"pass": True}, {}, {"pass": "null"}], ("a", "b", "c", "d"))
        self.assertEqual([r["ok"] for r in got], [True, False, False, False])

    def test_the_user_stopped_it_in_the_middle(self):
        self.app()
        with tester_apps.opened("run", FakeEngine(), repo=self.repo, worktree=self.repo, outside=False, sandbox=True) as apps:
            apps.job.app_json.write_text(json.dumps({"ok": False, "why": "You stopped it.", "apps": []}))
            got = apps.settle([{"scenario": "a", "ok": None, "evidence": "e"}])
        self.assertEqual((got[0]["ok"], got[0]["why"]), (None, "You stopped it."))

    def taken(self, says, rows=({"pass": None}, {"pass": False}, {})):
        """The app changes its word while the tester works. What the tester tried and saw fail stays a failure."""
        with tester_apps.opened("run", FakeEngine(), repo=self.repo, worktree=self.repo, outside=False, sandbox=True) as apps:
            if says:
                apps.job.app_json.write_text(json.dumps(says))
            return [(r["ok"], r.get("why")) for r in apps.settle(user_test_results(json.dumps(results(*rows)), ["a", "b", "c"], untried=True))]

    def test_tools_taken_away_in_the_middle_excuse_only_what_was_not_tried(self):
        self.app()
        why = "Practorum was closed."
        self.assertEqual(self.taken({"ok": False, "why": why, "apps": []}), [(None, why), (False, None), (False, None)])
        self.assertEqual(self.taken(None), [(False, None)] * 3, "the tools were there")

    def test_tools_that_were_never_there_excuse_no_failure(self):
        self.says = {"ok": False, "why": "The screen was locked.", "apps": []}
        self.app()
        self.assertEqual(self.taken(None), [(None, "The screen was locked."), (False, None), (False, None)])

    def test_an_app_that_is_gone_without_a_word_took_the_tools_away(self):
        self.app()
        me = os.getpid(), desk_job.proc_started(os.getpid())
        for app, gone in (([me[0], me[1] + 1], True), (list(me), False), (None, False), ("x", False), ([1], False)):
            got = self.taken({"ok": True, "app": app})
            self.assertEqual(got[0], (None, tester_apps.CLOSED) if gone else (False, None), app)

    def test_no_window_of_the_built_app_here(self):
        self.app()
        for system, why in (("linux", "On Linux"), ("windows", "Windows programs")):
            self.system = system
            got = self.judged([{"pass": None}])[0]
            self.assertIsNone(got["ok"])
            self.assertIn(why, got["why"])

    def test_an_engine_without_apps_never_leaves_a_scenario_open(self):
        class Lazy(FakeEngine):
            def user_test(self, scenarios, cwd, sink=None, sandbox=False, env=None):
                return [{"scenario": s, "ok": None, "evidence": "e"} for s in scenarios]
        self.assertIs(validator.run_user_tests(Lazy(), ["a"], self.repo)[0]["ok"], False)


class LimitsTest(AppCase):
    def test_a_usage_limit_closes_the_job_while_the_run_waits(self):
        self.app()
        n = []

        def answer(prompt):
            n.append(1)
            if len(n) == 1:
                self.did = {"apps": [{"app": "Notes", "own": False, "acts": 2, "skipped": 1}], "skips": {}, "pictures": []}
                raise UsageLimit("limit", time.time())
            self.did = {"apps": [{"app": "Notes", "own": False, "acts": 3, "skipped": 0}, {"app": "Mine", "own": True, "acts": 1, "skipped": 0}], "skips": {}, "pictures": []}
            return results({"pass": True})
        held = []
        with mock.patch.object(Practorum, "_wait_out", lambda *a: held.append(self.left())):
            rep = self.run_it(["see a.txt"], answer)
        self.assertEqual((rep.status, held), ("done", [[]]))
        self.assertEqual(len({r["id"] for r in self.records_}), 2)
        self.assertEqual(self.user_tests(rep)[0]["apps"], [{"app": "Notes", "own": False, "acts": 5, "skipped": 1}, {"app": "Mine", "own": True, "acts": 1, "skipped": 0}])

    def pausing(self, during, row):
        """A run that is paused at some time of its first test and goes on 0.3 s later; the app takes the tools away as it does."""
        self.app()
        n = []

        def pause():
            space = Path(self.records_[-1]["space"]) if self.records_ else self.space
            (space / "run.pause").write_text("1")
            t = threading.Timer(0.3, lambda: (space / "run.pause").unlink(missing_ok=True))
            t.start()
            self.addCleanup(t.join)

        def answer(prompt):
            n.append(1)
            if len(n) == 1:
                during(pause)
                self.testers()[-1]["job"].app_json.write_text(json.dumps({"ok": False, "why": tester_apps.PAUSED, "apps": []}))
                return results(row)
            return results({"pass": True})
        rep = self.run_it(["see a.txt"], answer)
        return rep, len(n), [r["event"] for r in records(rep.space) if r.get("event") in ("run_paused", "run_resumed")]

    def test_a_paused_run_repeats_the_test_after_resume(self):
        rep, tests, held = self.pausing(lambda pause: pause(), {"pass": False})
        self.assertEqual((rep.status, tests, held), ("done", 2, ["run_paused", "run_resumed"]), rep.reason)
        self.assertEqual([[r["ok"] for r in u["results"]] for u in self.user_tests(rep)], [[True]])
        self.assertNotIn("fix-all", [f.id for f in self.features(rep.space)])
        self.assertEqual((len({r["id"] for r in self.records_}), self.left()), (2, []))

    def test_a_test_that_passed_before_the_pause_is_not_repeated(self):
        rep, tests, _ = self.pausing(lambda pause: pause(), {"pass": True})
        self.assertEqual((rep.status, tests), ("done", 1), rep.reason)

    def test_a_pause_that_is_over_already_repeats_the_test_too(self):
        rep, tests, _ = self.pausing(lambda pause: None, {"pass": False})
        self.assertEqual((rep.status, tests), ("done", 2), rep.reason)

    def test_a_run_that_is_paused_already_starts_no_test(self):
        """Pause pressed while the last build landed: the app refuses the job, and the test waits for Resume."""
        self.says = {"ok": False, "why": tester_apps.PAUSED, "apps": []}
        self.app()
        calls = []
        real = tester_apps.opened

        def opened(*a, **k):
            calls.append(1)
            pause = Path(k["space"]) / "run.pause"
            if len(calls) == 1:
                pause.write_text("1")
            else:
                self.says = YES
            t = threading.Timer(0.5, lambda: pause.unlink(missing_ok=True))
            t.start()
            self.addCleanup(t.join)
            return real(*a, **k)
        with mock.patch.object(tester_apps, "opened", opened):
            rep = self.run_it(["see a.txt"], lambda p: results({"pass": True}))
        self.assertEqual((rep.status, len(calls), len(self.testers())), ("done", 2, 1), rep.reason)

    def test_the_app_says_a_pause_in_these_words(self):
        rs = Path(__file__).resolve().parents[1] / "desktop/src-tauri/src/desk/jobs.rs"
        self.assertIn(f'"paused" => return no("{tester_apps.PAUSED}")', rs.read_text(encoding="utf-8"))

    def test_two_stages_have_two_jobs(self):
        self.app()
        self.agent(lambda p: results({"pass": True}))
        eng = TestedPlanner({"f1": "m1", "f2": "m2"}, {"m1": ["see a.txt"], "m2": ["see b.txt"]})
        rep = Practorum(self.repo, eng, space_root=self.space, validator_engine=get_engine("claude-code")).run(BRIEF)
        self.assertEqual((rep.status, len({r["id"] for r in self.records_}), self.left()), ("done", 2, []))

    def test_a_stop_closes_the_job(self):
        self.app()

        def answer(prompt):
            raise KeyboardInterrupt
        rep = self.run_it(["see a.txt"], answer)
        self.assertEqual((rep.status, rep.reason, self.left()), ("failed", "interrupted", []))

    def test_the_runs_time_stands_still_with_the_jobs_clock(self):
        self.app()
        self.run_it(["see a.txt"], lambda p: results({"pass": True}))
        self.assertIsNotNone(self.testers()[0]["job"].run)


class EndToEndTest(AppCase):
    """The proof: a run whose tester passes one scenario, fails one and does not try one, and the records it leaves."""

    def test_passed_failed_and_not_tried(self):
        self.app()
        scenarios = ["see a.txt", "see ok.txt", "send the note"]

        def answer(prompt):
            job = self.testers()[-1]["job"]
            pics = desk_job.root() / f"{job.id}.pictures"
            pics.mkdir()
            (pics / "1.png").write_bytes(PNG)
            wt = Path(self.records_[-1]["worktree"])
            (wt / ".practorum-shots").mkdir()
            (wt / ".practorum-shots" / "1.png").write_bytes(PNG + b" by the tester")
            self.did = {"apps": [{"app": "Built", "own": True, "acts": 4, "skipped": 1}], "private": False,
                        "skips": {1: {"app": "Built", "act": "Send", "why": "nobody was there to allow it"}},
                        "pictures": [{"scenario": 1, "path": str(pics / "1.png"), "note": "the first window"}]}
            fixed = (wt / "ok.txt").exists()
            return results({"pass": True}, {"pass": fixed, "evidence": "no ok" if not fixed else "ok"}, {"pass": None, "skipped": 1})
        rep = self.run_it(scenarios, answer)
        self.assertEqual(rep.status, "done", rep.reason)
        first, second = self.user_tests(rep)
        self.assertEqual([r["ok"] for r in first["results"]], [True, False, None])
        self.assertEqual((first["ok"], second["ok"]), (False, True))
        self.assertEqual([r["ok"] for r in second["results"]], [True, True, None])
        self.assertIn("nobody was there to allow it", second["results"][2]["why"])
        # the repair is told only of the scenario that failed
        fix = next(f for f in self.features(rep.space) if f.id == "fix-all")
        self.assertIn("see ok.txt", fix.last_failure)
        self.assertNotIn("send the note", fix.last_failure)
        self.assertIn("no ok", fix.last_failure, "only the built app was used, so the builder reads what was seen")
        checks = [(r["ok"], r["detail"]) for r in records(rep.space) if r.get("event") == "milestone_check"]
        self.assertEqual(checks[1], (True, "passed (user tests: 2 passed, 1 not tried)"))
        # the app's pictures and the tester's own ones stay apart, in the run's evidence
        evidence = Path(rep.space) / "evidence"
        kept, shot = Path(first["pictures"][0]["path"]), Path(first["screenshots"][0])
        self.assertEqual((first["pictures"][0]["scenario"], first["pictures"][0]["note"]), (1, "the first window"))
        self.assertTrue(kept.is_relative_to(evidence) and shot.is_relative_to(evidence))
        self.assertEqual((kept.read_bytes(), shot.read_bytes()), (PNG, PNG + b" by the tester"))
        self.assertEqual(first["apps"], self.did["apps"])
        self.assertEqual((self.left(), len({r["id"] for r in self.records_})), ([], 2))
        self.assertFalse([r for r in records(rep.space) if r.get("kind") == "user_tests_not_tried"])

    def test_nothing_the_tester_wrote_stays_when_it_used_an_app_of_the_user(self):
        """Not in the run's folder, no prompt, no commit: also of a first try that a usage limit ended, and of a built app the user has too."""
        secret, own = "PIN 4711", [{"app": "Built", "own": True, "acts": 1, "skipped": 0}]
        for name, first, said, apps in (("private", None, {"private": True}, own), ("nothing said", None, {}, own), ("no log", None, {"private": True}, []),
                                        ("the try before", {"private": True}, {"private": False}, own)):
            with self.subTest(name):
                self.tearDown()
                self.setUp()
                self.app()
                tries = []

                def answer(prompt):
                    tries.append(1)
                    if first and len(tries) % 2:   # and again before the test after the repair
                        self.did = {"apps": [], "skips": {}, "pictures": [], **first}
                        raise UsageLimit("limit", time.time())
                    pic = Path(self.tmp.name) / "1.png"
                    pic.write_bytes(PNG + secret.encode())
                    wt = Path(self.records_[-1]["worktree"])
                    (wt / ".practorum-shots").mkdir()
                    (wt / ".practorum-shots" / "2.png").write_bytes(PNG + secret.encode())
                    self.did = {"apps": apps, "skips": {1: {"app": "Notes", "act": "Send", "why": "nobody was there"}},
                                "pictures": [{"scenario": 1, "path": str(pic), "note": secret}], **said}
                    return results({"pass": True, "evidence": secret}, {"pass": (wt / "ok.txt").exists(), "evidence": secret}, {"pass": None, "skipped": 1, "evidence": secret})
                with mock.patch.object(Practorum, "_wait_out", lambda *a: None):
                    rep = self.run_it(["see a.txt", "see ok.txt", "send the note"], answer)
                self.assertEqual(rep.status, "done", rep.reason)
                one = self.user_tests(rep)[0]
                self.assertEqual([(r["scenario"], r["ok"], r["evidence"]) for r in one["results"]],
                                 [(s, ok, tester_apps.PRIVATE) for s, ok in (("see a.txt", True), ("see ok.txt", False), ("send the note", None))])
                self.assertIn("nobody was there", one["results"][2]["why"], "the app's words stay")
                self.assertEqual((one["apps"], one["private"]), (apps, True))
                fix = next(f for f in self.features(rep.space) if f.id == "fix-all")
                self.assertIn(f"see ok.txt ({tester_apps.PRIVATE})", fix.last_failure)
                holds = [str(p) for p in Path(rep.space).rglob("*") if p.is_file() and secret.encode() in p.read_bytes()]
                self.assertEqual(holds, [])
                self.assertNotIn(secret, gitutil._git(self.repo, "log", "--all", "-p"))

    def test_the_services_logs_of_a_private_test_go_and_no_other(self):
        """What the tester typed or sent may be in them."""
        self.app()
        f = services.services_file(self.repo)
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(json.dumps({"services": [{"name": "web", "start": "while :; do echo PIN 4711; sleep 0.1; done"}]}))
        before = []   # the second run's records follow the first one's
        for private in (True, False):
            with self.subTest(private=private):
                self.did = {"apps": [], "skips": {}, "pictures": [], "private": private}
                with mock.patch.object(services, "_sh", lambda cmd, wt, sandbox, _sh=services._sh: _sh(cmd, wt, False)):   # AppCase says "a Mac" on every system
                    rep = self.run_it(["see a.txt"], lambda p: (time.sleep(0.3), results({"pass": True}))[1])
                self.assertEqual(rep.status, "done", rep.reason)
                logs = [Path(r["log"]) for r in records(rep.space) if r.get("event") == "service" and r["log"] not in before]
                before += map(str, logs)
                self.assertGreater(len(logs), 1, "one for the checks of the feature, one for the user test")
                self.assertEqual([p.exists() for p in logs], [True] * (len(logs) - 1) + [not private])

    def test_the_services_log_goes_also_when_the_run_is_stopped(self):
        self.app()
        self.did["private"] = True
        d = Path(self.tmp.name) / "evidence"
        d.mkdir()
        (d / "service-web.log").write_text("PIN")
        (d / "build.log").write_text("x")

        def answer(prompt):
            raise KeyboardInterrupt
        with mock.patch("practorum.runner._evidence", return_value=d):
            self.run_it(["see a.txt"], answer)
        self.assertEqual([p.name for p in d.iterdir()], ["build.log"])

    def test_all_not_tried_passes_with_a_notice(self):
        self.says = {"ok": False, "why": "The screen was locked.", "apps": []}
        self.app()
        rep = self.run_it(["a window", "another"], lambda p: results({"pass": None}, {"pass": None}))
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([r["ok"] for r in self.user_tests(rep)], [True])
        self.assertNotIn("fix-all", [f.id for f in self.features(rep.space)])
        note = next(r for r in records(rep.space) if r.get("kind") == "user_tests_not_tried")
        self.assertIn("The screen was locked.", note["text"])

    def test_a_null_without_proof_is_repaired_like_a_failure(self):
        self.app()
        rep = self.run_it(["see a.txt"], lambda p: results({"pass": None, "evidence": "could not"}))
        self.assertEqual(rep.status, "failed")
        self.assertIn("still fails after its repair", rep.reason)

    def test_a_real_failure_and_a_stop_still_fail_the_stage(self):
        self.app()

        def answer(prompt):
            self.testers()[-1]["job"].app_json.write_text(json.dumps({"ok": False, "why": "You stopped it.", "apps": []}))
            return results({"pass": False}, {"pass": None})
        rep = self.run_it(["see a.txt", "a window"], answer)
        self.assertEqual(rep.status, "failed")
        self.assertIn("still fails after its repair: user test 1 failed: see a.txt", rep.reason)
        self.assertEqual([[r["ok"] for r in u["results"]] for u in self.user_tests(rep)], [[False, None]] * 2)
        self.assertNotIn("a window", rep.reason)

    def test_a_tester_that_breaks_off_when_the_app_closed_has_failed_nothing(self):
        self.app()

        def answer(prompt):
            self.testers()[-1]["job"].app_json.write_text(json.dumps({"ok": False, "why": "Practorum was closed.", "apps": []}))
            raise RuntimeError("exit 1")
        rep = self.run_it(["see a.txt"], answer)
        self.assertEqual((rep.status, self.user_tests(rep)[0]["results"][0]["why"]), ("done", "Practorum was closed."), rep.reason)
        self.assertNotIn("fix-all", [f.id for f in self.features(rep.space)])

    def test_a_tester_that_breaks_off_leaves_what_it_did_in_apps(self):
        self.app()
        self.did["apps"] = [{"app": "Notes", "own": False, "acts": 1, "skipped": 0}]

        def answer(prompt):
            raise RuntimeError("exit 1")
        rep = self.run_it(["see a.txt"], answer)
        self.assertEqual((self.user_tests(rep)[0]["apps"], self.user_tests(rep)[0]["ok"]), (self.did["apps"], False))


class PictureTest(AppCase):
    def test_only_plain_pictures_of_a_sane_size_and_at_most_ten(self):
        self.app()
        d = Path(self.tmp.name) / "pics"
        d.mkdir()
        names = [f"{n}.png" for n in range(12)]
        for n in names:
            (d / n).write_bytes(PNG)
        (d / "big.png").write_bytes(b"x" * (validator.SHOT_BYTES + 1))
        (d / "link.png").symlink_to(d / "0.png")
        (d / "a.txt").write_text("x")
        self.did["pictures"] = [{"scenario": 1, "path": str(d / n), "note": "x" * 999} for n in ("big.png", "link.png", "a.txt", "gone.png", *names)]
        with tester_apps.opened("run", FakeEngine(), repo=self.repo, worktree=self.repo, outside=False, sandbox=True) as apps:
            got = apps.record(Path(self.tmp.name) / "evidence")["pictures"]
        self.assertEqual(len(got), 10)
        self.assertEqual({len(p["note"]) for p in got}, {200})


    def opens(self):
        return tester_apps.opened("run", FakeEngine(), repo=self.repo, worktree=self.repo, outside=False, sandbox=True)

    def folders(self):
        return sorted(p.name for p in self.state.glob("desk-pictures*"))

    def test_the_folders_of_killed_engines_go(self):
        self.app()
        pid, at = os.getpid(), desk_job.proc_started(os.getpid())
        keep = Path(self.tmp.name) / "keep"
        keep.mkdir()
        (keep / "x").write_text("x")
        live, link, other = f"desk-pictures-{pid}-{at}-live", f"desk-pictures-{pid}-{at + 1}-link", "desk-pictures-of-mine"
        for name in (live, other, f"desk-pictures-{pid}-{at + 1}-old", "desk-pictures-99999999-5-old"):
            (self.state / name).mkdir()
            (self.state / name / "in").symlink_to(keep)
        (self.state / link).symlink_to(keep)
        with self.opens() as apps:
            self.assertTrue(apps.job.ok)
            mine = [n for n in self.folders() if n not in (live, link, other)]
            self.assertEqual(len(mine), 1, mine)
            self.assertTrue(mine[0].startswith(f"desk-pictures-{pid}-{at}-"))
        self.assertEqual(self.folders(), sorted([live, link, other]))
        self.assertTrue((keep / "x").exists())

    def test_a_full_disk_takes_the_tools_and_not_the_test(self):
        self.app()
        full = OSError(28, "No space left on device")
        with mock.patch.object(tester_apps.tempfile, "mkdtemp", side_effect=full), self.opens() as apps:
            self.assertFalse(apps.job.ok)
            self.assertIn("No space left on device", apps.refused())
            self.assertEqual(apps.record(None)["apps"], [])
        self.assertEqual(self.records_, [], "the app was not asked")

    def test_pictures_that_cannot_be_kept_are_said(self):
        self.app()
        pic = Path(self.tmp.name) / "1.png"
        pic.write_bytes(PNG)
        self.did = {"apps": [{"app": "Built", "own": True, "acts": 1, "skipped": 0}], "private": False, "skips": {}, "pictures": [{"scenario": 1, "path": str(pic), "note": ""}]}
        with mock.patch.object(validator, "keep_images", side_effect=OSError(28, "No space left on device")):
            rep = self.run_it(["see a.txt"], lambda p: results({"pass": True}))
        self.assertEqual(rep.status, "done", rep.reason)
        one = self.user_tests(rep)[0]
        self.assertEqual((one["ok"], one["apps"], "pictures" in one), (True, self.did["apps"], False))
        self.assertIn("No space left on device", one["no_pictures"])
        self.assertNotIn("fix-all", [f.id for f in self.features(rep.space)])


class QaAppsTest(AppCase):
    REPLY = '{"summary":"Tried it","steps":[{"action":"open","expected":"a window","observed":"a window","pass":true}]}'

    def qa(self, token="t", fork=False):
        self.agent(lambda p: self.fail("not a tester"))
        calls = []

        def call(argv, cwd, stdin, timeout, env, job=None):
            calls.append((argv, argv[-1], job))
            return subprocess.CompletedProcess(argv, 0, json.dumps({"type": "result", "result": self.REPLY}), "")
        with mock.patch.object(cli_agent, "_call", call):
            out = qa.check(get_engine("claude-code"), "t", "", "", str(self.repo), browser="", token=token, fork=fork)
        return calls[0], out

    def test_the_app_the_pass_starts_and_nothing_else(self):
        self.app()
        pic = Path(self.tmp.name) / "p.png"
        pic.write_bytes(PNG)
        self.did = {"apps": [{"app": "Built", "own": True, "acts": 3, "skipped": 1}], "private": False, "skips": {1: {"app": "Built", "act": "Delete", "why": "nobody was there"}},
                    "pictures": [{"scenario": 1, "path": str(pic), "note": ""}]}
        (argv, prompt, job), out = self.qa()
        self.assertTrue(any(MAC in a for a in argv))
        self.assertIs(settings_of(argv)["disableAllHooks"], True)
        self.assertIn("start_built_app", prompt)
        self.assertEqual((self.records_[0]["kind"], self.records_[0]["token"], self.records_[0]["can_wait"]), ("qa", "t", False))
        self.assertEqual(out["steps"][0]["shot"], 0)
        self.assertTrue(out["shots"][0].startswith("data:image/png;base64,"))
        self.assertIn("Built", out["summary"])
        self.assertEqual(self.left(), [])

    def test_a_report_keeps_nothing_the_tester_wrote_when_the_built_app_may_show_the_users_data(self):
        self.app()
        pic = Path(self.tmp.name) / "p.png"
        pic.write_bytes(PNG)
        apps, pictures = [{"app": "Built", "own": True, "acts": 3, "skipped": 0}], [{"scenario": 1, "path": str(pic), "note": ""}]
        for said, apps, reply in ((said, apps, reply) for said, apps in (({"private": True}, apps), ({}, apps), ({"private": True}, [])) for reply in (self.REPLY.replace("a window", "PIN 4711").replace("open", "PIN 4711").replace("Tried it", "PIN 4711"), "PIN 4711")):
            self.did = {"apps": apps, "skips": {}, "pictures": pictures, **said}
            with mock.patch.object(self, "REPLY", reply):
                out = self.qa()[1]
            self.assertNotIn("PIN", json.dumps(out))
            self.assertEqual((out["shots"], out["ok"], out["steps"][0]["pass"]), ([], reply != "PIN 4711", reply != "PIN 4711"))
            self.assertIn(tester_apps.PRIVATE, out["summary"])
            self.assertEqual("It used Built" in out["summary"], bool(apps))

    def test_no_tools_and_the_same_prompt(self):
        self.app()
        self.switch(testers=False)
        plain = self.qa()[0][1]
        for name, kw, system, on in (("fork", {"fork": True}, "mac", True), ("no word of the app", {"token": ""}, "mac", True),
                                     ("linux", {}, "linux", True), ("windows", {}, "windows", True), ("off", {}, "mac", False)):
            with self.subTest(name):
                self.system = system
                self.switch(testers=on, windows_programs=on)
                (argv, prompt, job), out = self.qa(**kw)
                self.assertEqual((prompt, job), (plain, None))
                self.assertFalse(any(MAC in a or "disableAllHooks" in a for a in argv))
        self.assertEqual(self.records_, [])

    def test_only_a_pull_request_that_is_surely_no_fork_may(self):
        for pr, fork in (({"fork": False}, False), ({"fork": True}, True), ({}, True), ({"fork": 0}, True)):
            with mock.patch.object(qa, "check", side_effect=RuntimeError("seen")) as check, mock.patch.object(qa.sys, "stdin", io.StringIO(json.dumps({**pr, "job": "t"}))), \
                    mock.patch.object(qa.sys, "stderr", io.StringIO()):
                self.assertEqual(qa.main(["--cwd", str(self.repo)]), 1)
            self.assertEqual((check.call_args.kwargs["fork"], check.call_args.kwargs["token"]), (fork, "t"), pr)


if __name__ == "__main__":
    unittest.main()
