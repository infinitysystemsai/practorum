"""Automations: install/remove OS triggers that fire a saved brief.

Tests point the artifact dirs at temp paths and pass activate=False, so nothing
touches the real launchd or the user's repos.
"""
import os
import plistlib
import json
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock
from pathlib import Path

from practorum import automations as au
from tests import private_state as setUpModule   # noqa: F401  never the real state folder

ROOT = str(Path(__file__).resolve().parent.parent)   # where `python -m practorum.cli` works
REAL_NOTIFY = au._notify   # setUpModule replaces it with a stand-in


class AutomationsTest(unittest.TestCase):
    def setUp(self):
        self.home = tempfile.mkdtemp()
        self.la = tempfile.mkdtemp()           # fake ~/Library/LaunchAgents
        self.repo = tempfile.mkdtemp()
        (Path(self.repo) / ".git" / "hooks").mkdir(parents=True, exist_ok=True)

    def _install(self, kind, name, repo=None):
        return au.install_automation(kind, repo or self.repo, "Build X", "fake", name,
                                     home=self.home, launch_agents=self.la,
                                     practorum_home=ROOT, activate=False)

    def _remove(self, name):
        return au.remove_automation(name, home=self.home, activate=False)

    def test_cron_writes_entry_and_is_idempotent(self):
        p1 = self._install("cron", "nightly")
        args = plistlib.loads(Path(p1).read_bytes())["ProgramArguments"]
        for word in ("practorum.cli", "automation", "fire", "nightly"):
            self.assertIn(word, args)
        # re-install same name: no duplicate registry entry (Review Focus: idempotent)
        self._install("cron", "nightly")
        self.assertEqual(len(au.list_automations(home=self.home)), 1)
        self.assertEqual(len(list(Path(self.la).iterdir())), 1)
        # remove deletes artifact + registry entry
        self._remove("nightly")
        self.assertFalse(Path(p1).exists())
        self.assertEqual(au.list_automations(home=self.home), [])

    def test_plist_is_valid_for_odd_repo_paths(self):
        odd = tempfile.mkdtemp(suffix=" R&D <x>")
        d = plistlib.loads(Path(self._install("watch", "odd", repo=odd)).read_bytes())
        self.assertEqual(d["WatchPaths"], [odd])
        self.assertIn("PATH", d["EnvironmentVariables"])    # launchd's own PATH cannot find the CLIs
        self.assertTrue(d["StandardErrorPath"].endswith("odd.log"))
        # nor the app's state folder: a job reading another one would miss the connector tools turned off there
        self.assertEqual(d["EnvironmentVariables"]["PRACTORUM_STATE"], os.path.abspath(os.environ["PRACTORUM_STATE"]))

    def test_bad_names_are_refused(self):
        for bad in ("../../escaped", "a b", "x/y", "", ".hidden"):
            with self.assertRaises(ValueError, msg=bad):
                self._install("cron", bad)
        self.assertEqual(list(Path(self.la).iterdir()), [])

    def test_git_hook_written_executable(self):
        hook = Path(self._install("git-hook", "onsave"))
        self.assertIn("practorum.cli", hook.read_text())
        self.assertTrue(os.access(hook, os.X_OK))

    def test_git_hook_keeps_the_users_hook_and_other_automations(self):
        hook = Path(self.repo) / ".git" / "hooks" / "post-commit"
        hook.write_text("#!/bin/sh\necho mine\n")
        self._install("git-hook", "one")
        self._install("git-hook", "two")
        self._install("git-hook", "one")                    # re-install: still one block
        text = hook.read_text()
        self.assertIn("echo mine", text)
        self.assertEqual(text.count("--name one"), 1)
        self.assertEqual(text.count("--name two"), 1)
        self._remove("one")
        text = hook.read_text()
        self.assertNotIn("--name one", text)
        self.assertIn("--name two", text)                   # removing "one" must not take "two"
        self._remove("two")
        self.assertEqual(hook.read_text(), "#!/bin/sh\necho mine\n")   # the user's hook is back as it was

    def test_hook_file_is_deleted_only_when_nothing_else_is_in_it(self):
        hook = Path(self._install("git-hook", "solo"))
        self._remove("solo")
        self.assertFalse(hook.exists())

    def test_non_shell_hook_is_not_touched(self):
        hook = Path(self.repo) / ".git" / "hooks" / "post-commit"
        hook.write_text("#!/usr/bin/env python3\nprint('mine')\n")
        with self.assertRaises(ValueError):
            self._install("git-hook", "nope")
        self.assertEqual(hook.read_text(), "#!/usr/bin/env python3\nprint('mine')\n")
        self.assertEqual(au.list_automations(home=self.home), [])

    def _fake_launchctl(self, fail_bootstraps: int) -> Path:
        """A launchctl on PATH (the only thing there) that logs its calls and refuses the first N bootstraps."""
        bin_dir = Path(tempfile.mkdtemp())
        log, left = bin_dir / "calls.log", bin_dir / "left"
        left.write_text(str(fail_bootstraps))
        script = bin_dir / "launchctl"
        script.write_text(f"""#!/bin/sh
echo "$@" >> '{log}'
if [ "$1" = bootstrap ]; then
  read n < '{left}'
  if [ "$n" -gt 0 ]; then echo $((n - 1)) > '{left}'; echo "Bootstrap failed: 5: Input/output error" >&2; exit 5; fi
fi
exit 0
""")
        script.chmod(0o755)
        return bin_dir

    @unittest.skipUnless(sys.platform == "darwin", "a stand-in launchctl; LinuxSchedulerTest covers systemd")
    def test_an_edit_launchd_refuses_keeps_the_old_automation(self):
        from unittest import mock
        bin_dir = self._fake_launchctl(fail_bootstraps=0)
        kw = dict(home=self.home, launch_agents=self.la, practorum_home=ROOT)
        with mock.patch.dict(os.environ, {"PATH": str(bin_dir)}):
            au.install_automation("cron", self.repo, "nightly brief", "fake", "nightly", schedule={"at": "02:00"}, **kw)
            plist = Path(self.la) / "com.practorum.nightly.plist"
            old = plist.read_bytes()
            (bin_dir / "left").write_text("1")   # launchd refuses the edited job once
            with self.assertRaisesRegex(RuntimeError, "Input/output error; the old one is kept"):
                au.install_automation("cron", self.repo, "nightly brief v2", "fake", "nightly", schedule={"at": "02:30"}, **kw)
        reg = au._load_registry(self.home)
        self.assertEqual(reg["nightly"]["schedule"], {"at": "02:00", "days": list(au.DAYS)})
        self.assertEqual(plist.read_bytes(), old)
        self.assertEqual(Path(reg["nightly"]["brief_file"]).read_text(), "nightly brief")
        # the old job was loaded again after the refused one
        calls = (bin_dir / "calls.log").read_text().splitlines()
        self.assertEqual([c.split()[0] for c in calls], ["bootout", "bootstrap", "bootout", "bootout", "bootstrap", "bootout", "bootstrap"])

    @unittest.skipUnless(sys.platform == "darwin", "a stand-in launchctl; LinuxSchedulerTest covers systemd")
    def test_edit_or_remove_is_refused_while_a_launchd_run_works(self):
        from unittest import mock
        bin_dir = self._fake_launchctl(fail_bootstraps=0)
        kw = dict(home=self.home, launch_agents=self.la, practorum_home=ROOT)
        with mock.patch.dict(os.environ, {"PATH": str(bin_dir)}):
            au.install_automation("cron", self.repo, "b", "fake", "busy", **kw)
            lock = Path(self.home) / "automations" / "busy.lock"
            lock.write_text(str(os.getpid()))   # a live run holds it
            with self.assertRaisesRegex(ValueError, "in progress"):
                au.install_automation("cron", self.repo, "b2", "fake", "busy", **kw)
            with self.assertRaisesRegex(ValueError, "in progress"):
                au.remove_automation("busy", home=self.home)
            self.assertNotIn("bootout", (bin_dir / "calls.log").read_text().splitlines()[2:])   # the run was never stopped
            self.assertIn("busy", au._load_registry(self.home))
            lock.unlink()
            self.assertTrue(au.remove_automation("busy", home=self.home))

    def test_an_unreadable_registry_is_never_saved_over(self):
        for n in ("a", "b"):
            self._install("git-hook", n)
        p = Path(self.home) / "automations.json"
        half = p.read_text()[:40]
        p.write_text(half)
        with self.assertRaisesRegex(ValueError, "cannot be read"):
            au.list_automations(home=self.home)
        with self.assertRaisesRegex(ValueError, "cannot be read"):
            self._install("git-hook", "c")
        self.assertEqual(p.read_text(), half)
        self.assertEqual(oct(p.stat().st_mode & 0o777), "0o600")

    def test_registry_writers_in_two_processes_keep_each_others_entries(self):
        code = ("import sys; from practorum import automations as au\n"
                "for i in range(15): au.install_automation('after' if i else 'git-hook', sys.argv[2], 'b', 'fake', "
                "f'{sys.argv[1]}{i}', trigger={'after': f'{sys.argv[1]}0'}, home=sys.argv[3], launch_agents=sys.argv[3], "
                "practorum_home='.', activate=False)\n")
        procs = [subprocess.Popen([sys.executable, "-c", code, w, self.repo, self.home], cwd=ROOT) for w in ("x", "y")]
        self.assertEqual([p.wait() for p in procs], [0, 0])
        self.assertEqual(len(au._load_registry(self.home)), 30)





class FireTest(unittest.TestCase):
    """fire() runs the brief once and ignores the echo of its own run."""
    def setUp(self):
        self.home = tempfile.mkdtemp()
        self.repo = tempfile.mkdtemp()
        (Path(self.repo) / ".git" / "hooks").mkdir(parents=True)
        au.install_automation("git-hook", self.repo, "Build X", "fake", "f1",
                              home=self.home, practorum_home=ROOT, activate=False)
        self.calls = []
        self.run = lambda entry, log, space: (self.calls.append(entry["repo"]) or "done")

    def test_runs_then_skips_inside_the_cooldown(self):
        self.assertEqual(au.fire("f1", home=self.home, run=self.run), "done")
        self.assertTrue(au.fire("f1", home=self.home, run=self.run).startswith("skipped"))
        self.assertEqual(self.calls, [self.repo])

    def test_skips_while_a_run_is_in_progress(self):
        lock = Path(self.home) / "automations" / "f1.lock"
        lock.write_text(str(os.getpid()))                   # a live process holds the lock
        self.assertTrue(au.fire("f1", home=self.home, run=self.run).startswith("skipped"))
        self.assertEqual(self.calls, [])

    def test_a_stale_lock_does_not_block(self):
        lock = Path(self.home) / "automations" / "f1.lock"
        lock.write_text("999999999")                        # no such process
        self.assertEqual(au.fire("f1", home=self.home, run=self.run), "done")

    def test_unknown_name(self):
        self.assertEqual(au.fire("ghost", home=self.home, run=self.run), "unknown automation")

    def test_history_records_each_outcome_newest_first(self):
        au.fire("f1", home=self.home, run=self.run)                          # ran
        au.fire("f1", home=self.home, run=self.run)                          # cooldown echo
        (Path(self.home) / "automations" / "f1.last").unlink()
        au.fire("f1", home=self.home, run=lambda e, l, sp: "failed (exit 1)")
        (Path(self.home) / "automations" / "f1.last").unlink()
        with self.assertRaises(OSError):
            au.fire("f1", home=self.home, run=lambda e, l, sp: (_ for _ in ()).throw(OSError("disk full")))
        h = au.history("f1", home=self.home)
        self.assertEqual([x["outcome"] for x in h], ["error", "ran", "skipped", "ran"])
        self.assertEqual(h[0]["error"], "disk full")
        self.assertEqual(h[1]["status"], "failed")
        self.assertEqual(h[3]["status"], "done")
        self.assertTrue(h[3]["space"].startswith(str(Path(self.repo) / ".practorum" / "run-")))
        self.assertIn("just ended", h[2]["why"])
        self.assertTrue(all("ts" in x for x in h))
        self.assertEqual(len(au.history("f1", home=self.home, limit=2)), 2)
        self.assertEqual(au.history("other", home=self.home), [])

    def test_runs_per_day_are_counted_beyond_the_trimmed_history_and_follow_an_override(self):
        files, keep = Path(self.home) / "automations", au.HISTORY_KEEP
        au.HISTORY_KEEP = 2   # the history file keeps only a few lines; the day counts keep them all
        try:
            for _ in range(6):
                au._record(files, "f1", outcome="ran", status="done", result="did_work")
            au._record(files, "f1", outcome="ran", status="done", result="no_op")
            au._record(files, "f1", outcome="error", error="x")
            au._record(files, "f1", outcome="ran", status="awaiting")
            au._record(files, "f1", outcome="skipped", why="paused")
        finally:
            au.HISTORY_KEEP = keep
        today = time.strftime("%Y-%m-%d", time.gmtime())
        days = au.list_automations(home=self.home)[0]["days"]
        self.assertEqual(days, {today: {"done": 6, "noop": 1, "failed": 1}})
        ran = au._record(files, "f1", outcome="ran", status="done", result="did_work") or au.history("f1", home=self.home)[0]["ts"]
        au.override("f1", ran, "failed", home=self.home)
        self.assertEqual(au.list_automations(home=self.home)[0]["days"][today], {"done": 6, "noop": 1, "failed": 2})
        au.override("f1", ran, "no_op", home=self.home)
        self.assertEqual(au.list_automations(home=self.home)[0]["days"][today], {"done": 6, "noop": 2, "failed": 1})

    def test_paused_records_a_skip_and_runs_nothing(self):
        self.assertTrue(au.set_paused("f1", True, home=self.home))
        self.assertEqual(au.fire("f1", home=self.home, run=self.run), "skipped: paused")
        self.assertEqual(self.calls, [])
        last = au.history("f1", home=self.home)[0]
        self.assertEqual((last["outcome"], last["why"]), ("skipped", "paused"))
        # an edit (re-install) keeps the pause and the history
        au.install_automation("git-hook", self.repo, "Build Y", "fake", "f1",
                              home=self.home, practorum_home=ROOT, activate=False)
        self.assertTrue(au.list_automations(home=self.home)[0]["paused"])
        self.assertEqual(au.list_automations(home=self.home)[0]["brief"], "Build Y")
        self.assertEqual(len(au.history("f1", home=self.home)), 1)
        self.assertTrue(au.set_paused("f1", False, home=self.home))
        self.assertEqual(au.fire("f1", home=self.home, run=self.run), "done")
        self.assertFalse(au.set_paused("ghost", True, home=self.home))

class ScheduleTest(unittest.TestCase):
    def setUp(self):
        self.home, self.la, self.repo = tempfile.mkdtemp(), tempfile.mkdtemp(), tempfile.mkdtemp()

    def _plist(self, schedule):
        p = au.install_automation("cron", self.repo, "b", "fake", "s", schedule=schedule, home=self.home,
                                  launch_agents=self.la, practorum_home=ROOT, activate=False)
        return plistlib.loads(Path(p).read_bytes())

    def test_time_on_chosen_days(self):
        d = self._plist({"at": "7:05", "days": ["fri", "mon"]})
        self.assertEqual(d["StartCalendarInterval"], [{"Weekday": 1, "Hour": 7, "Minute": 5},
                                                      {"Weekday": 5, "Hour": 7, "Minute": 5}])
        self.assertEqual(au.list_automations(home=self.home)[0]["schedule"], {"at": "07:05", "days": ["mon", "fri"]})
        self.assertEqual(self._plist({"at": "23:59", "days": ["sun"]})["StartCalendarInterval"],
                         [{"Weekday": 7, "Hour": 23, "Minute": 59}])

    def test_every_day_and_the_default(self):
        self.assertEqual(self._plist({"at": "18:30"})["StartCalendarInterval"], {"Hour": 18, "Minute": 30})
        self.assertEqual(self._plist(None)["StartCalendarInterval"], {"Hour": 9, "Minute": 0})

    def test_interval(self):
        d = self._plist({"every": "90"})
        self.assertEqual(d["StartInterval"], 5400)
        self.assertNotIn("StartCalendarInterval", d)

    def test_bad_schedules_are_refused_with_a_clear_error(self):
        for bad, words in (({"at": "25:00"}, "HH:MM"), ({"at": "9am"}, "HH:MM"), ({"days": []}, "at least one day"),
                           ({"days": ["funday"]}, "unknown day"), ({"every": 4}, "at least 5"),
                           ({"every": "x"}, "whole number"), ({"every": 10, "at": "09:00"}, "not both")):
            with self.assertRaises(ValueError, msg=bad) as cm:
                self._plist(bad)
            self.assertIn(words, str(cm.exception))
        with self.assertRaises(ValueError):
            au.install_automation("watch", self.repo, "b", "fake", "w", schedule={"every": 10},
                                  home=self.home, launch_agents=self.la, activate=False)
        self.assertEqual(list(Path(self.la).iterdir()), [])

    def test_cli_install_pause_and_history(self):
        def cli(*args, stdin="b"):
            return subprocess.run([sys.executable, "-m", "practorum.cli", "automation", *args, "--home", self.home],
                                  cwd=ROOT, input=stdin, capture_output=True, text=True)
        # a valid CLI install would load a real launchd agent: install through the engine, refuse through the CLI
        bad = cli("install", "--kind=cron", f"--repo={self.repo}", "--name=c", "--days=")
        self.assertEqual(bad.returncode, 2)
        self.assertIn("at least one day", bad.stderr)
        self._plist({"every": 30})
        self.assertEqual(cli("pause", "--name=s").stdout.strip(), "paused")
        self.assertEqual(cli("fire", "--name=s").stdout.strip(), "skipped: paused")
        self.assertEqual(json.loads(cli("history", "--name=s").stdout)[0]["why"], "paused")
        self.assertEqual(cli("resume", "--name=s").stdout.strip(), "resumed")
        self.assertEqual(cli("pause", "--name=ghost").returncode, 2)

    def test_cli_installs_github_automations_with_and_without_an_action(self):
        import contextlib, io, warnings
        from unittest import mock
        from practorum import cli
        # Python tells about files that another test left open at a time of its own: not in this test's stderr
        self.enterContext(warnings.catch_warnings())
        warnings.simplefilter("ignore", ResourceWarning)
        real = au.install_automation
        fake_launchd = lambda *a, **k: real(*a, **{**k, "launch_agents": self.la, "activate": False})
        def run(*args):
            err = io.StringIO()
            with mock.patch.object(au, "install_automation", fake_launchd), mock.patch("sys.stdin", io.StringIO("b")), \
                 contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
                return cli.main(["automation", "install", f"--home={self.home}", "--kind=github", f"--repo={self.repo}",
                                 "--engine=fake", *args]), err.getvalue()
        self.assertEqual(run("--name=g1", "--event=issue"), (0, ""))
        self.assertEqual(run("--name=g2", "--event=pr", "--action=qa"), (0, ""))
        self.assertEqual(run("--name=g3", "--event=pr", "--action=build"), (0, ""))
        reg = au._load_registry(self.home)
        self.assertEqual(sorted(reg), ["g1", "g2", "g3"])
        self.assertEqual(reg["g2"].get("action"), "qa")
        self.assertNotIn("action", reg["g3"])


@unittest.skipUnless(shutil.which("git"), "needs git")
class HookTriggerTest(unittest.TestCase):
    """The real hook, in a real repo: user commits fire it, a run's own commits do not."""
    def _git(self, cwd, *args, env=None):
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=cwd,
                       check=True, capture_output=True, env={**os.environ, **(env or {})})

    def _commit(self, cwd, name, env=None):
        (Path(cwd) / name).write_text(name)
        self._git(cwd, "add", "-A")
        self._git(cwd, "commit", "-m", name, env=env)

    def _fired(self, wait):
        log = Path(self.home) / "automations" / "h.log"
        end = time.time() + wait
        while time.time() < end:
            if log.exists():
                return True
            time.sleep(0.1)
        return log.exists()

    def test_only_a_users_commit_in_the_main_checkout_fires(self):
        self.home = tempfile.mkdtemp()
        repo = tempfile.mkdtemp()
        self._git(repo, "init", "-q")
        self._commit(repo, "seed")
        au.install_automation("git-hook", repo, "Build X", "fake", "h",
                              home=self.home, practorum_home=ROOT, activate=False)
        # 1. a commit made by a Practorum run (marked in the environment): no fire
        self._commit(repo, "by-run", env={"PRACTORUM_RUN": "1"})
        # 2. a commit in a linked worktree (where workers build): no fire
        wt = tempfile.mkdtemp() + "/wt"
        self._git(repo, "worktree", "add", "-q", "-b", "w", wt)
        self._commit(wt, "by-worker")
        self.assertFalse(self._fired(1.5), "the hook fired for a run's own commit")
        # 3. a normal commit in the main checkout: fires, and does not block the commit
        t = time.time()
        self._commit(repo, "by-user")
        self.assertLess(time.time() - t, 2.0, "the hook must not block the commit")
        self.assertTrue(self._fired(10), "the hook did not fire for a user commit")


if __name__ == "__main__":
    unittest.main()


class TemplateTest(unittest.TestCase):
    def test_every_template_has_a_memory_strategy(self):
        for t in au.templates():
            self.assertIsInstance(t.get("memory"), str, t["id"])
            self.assertTrue(20 <= len(t["memory"]) <= au.TEXT_MAX, t["id"])

    def test_every_template_installs_and_the_vulnerability_fix_template_is_there(self):
        ids = [t["id"] for t in au.templates()]
        self.assertIn("vulnerability-fixes", ids)
        self.assertEqual(len(ids), len(set(ids)))
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            (repo / ".git" / "hooks").mkdir(parents=True)
            for t in au.templates():
                if t["kind"] == "after":
                    continue   # needs another automation to follow
                au.install_automation(t["kind"], str(repo), t["brief"], "fake", t["id"], schedule=t.get("schedule"),
                                      trigger=t.get("trigger"), options={"memory": t["memory"]}, home=str(Path(tmp) / "home"),
                                      launch_agents=str(Path(tmp) / "la"), practorum_home=str(Path(tmp)), activate=False)

    def test_a_brief_with_dashboard_gets_the_scaffold_and_style_rules(self):
        from practorum.dashboard_scaffold import HTML
        self.assertNotIn("<script", HTML.lower())
        self.assertIn("prefers-color-scheme: dark", HTML)
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "home"
            repo = Path(tmp) / "repo"
            (repo / ".git" / "hooks").mkdir(parents=True)
            au.install_automation("cron", str(repo), "Count issues", "fake", "n", options={"visualization": "issues by label"},
                                  home=str(home), launch_agents=str(Path(tmp) / "la"), practorum_home=tmp, activate=False)
            brief, _ = au._compose("n", au._load_registry(str(home))["n"], str(home))
            self.assertIn("prefers-color-scheme: dark", brief)
            self.assertIn("no scripts", brief)
        from practorum import ask_mcp
        self.assertIn("dashboard_scaffold", Path(ask_mcp.__file__).read_text())


class LinuxSchedulerTest(unittest.TestCase):
    """Linux runs the same launchd job description as systemd user units."""

    def test_a_calendar_job_becomes_a_timer_and_a_service_with_the_same_program(self):
        job = {"Label": "com.practorum.n", "ProgramArguments": ["/usr/bin/python3", "-m", "x", "--home", "/h/100% $x"],
               "WorkingDirectory": "/opt/prac", "EnvironmentVariables": {"PYTHONPATH": "/opt/prac", "PATH": "/usr/bin"},
               "StandardOutPath": "/h/n.log", "StandardErrorPath": "/h/n.log",
               **au._launchd_schedule(au.make_schedule(at="09:30", days=["mon", "sun"]))}
        units = au._systemd_units(job, "com.practorum.n")
        self.assertEqual(sorted(units), ["com.practorum.n.service", "com.practorum.n.timer"])
        svc, timer = units["com.practorum.n.service"], units["com.practorum.n.timer"]
        self.assertIn('ExecStart="/usr/bin/python3" "-m" "x" "--home" "/h/100%% $$x"\n', svc)
        self.assertIn('Environment="PYTHONPATH=/opt/prac"\n', svc)
        self.assertIn("StandardError=append:/h/n.log\n", svc)
        self.assertIn("KillMode=process", svc)
        self.assertIn("\nWorkingDirectory=/opt/prac\n", svc)   # systemd takes a quote here as a part of the path and refuses the unit
        self.assertIn("OnCalendar=Mon *-*-* 09:30:00\nOnCalendar=Sun *-*-* 09:30:00\nPersistent=true", timer)

    def test_an_interval_a_watch_and_the_listener(self):
        base = {"ProgramArguments": ["/p"]}
        every = au._systemd_units({**base, **au._launchd_schedule(au.make_schedule(every=10))}, "l")
        self.assertIn("OnActiveSec=600\nOnUnitActiveSec=600", every["l.timer"])
        watch = au._systemd_units({**base, "WatchPaths": ["/r/repo"]}, "l")
        self.assertIn("PathChanged=/r/repo", watch["l.path"])
        keep = au._systemd_units({**base, "RunAtLoad": True, "KeepAlive": True}, "l")
        self.assertEqual(list(keep), ["l.service"])
        self.assertIn("Restart=always", keep["l.service"])
        with self.assertRaises(ValueError):
            au._systemd_units({"ProgramArguments": ["/p", "a\nExecStartPre=/bin/evil"]}, "l")
        with self.assertRaises(ValueError):
            au._systemd_units({**base, "WatchPaths": ["/r\nUnit=evil.service"]}, "l")

    def test_loading_writes_the_units_and_enables_the_trigger(self):
        units, calls = tempfile.mkdtemp(), []
        fake = lambda *a: calls.append(a) or ""   # noqa: E731
        with mock.patch.dict(os.environ, {"XDG_CONFIG_HOME": units}), mock.patch.object(au, "_systemctl", fake):
            self.assertEqual(au._systemd_load({"ProgramArguments": ["/p"], "StartInterval": 60}, "com.practorum.n"), "")
            d = Path(units) / "systemd" / "user"
            self.assertTrue((d / "com.practorum.n.timer").is_file() and (d / "com.practorum.n.service").is_file())
            self.assertIn(("enable", "--now", "com.practorum.n.timer"), calls)
            au._systemd_unload("com.practorum.n")
            self.assertFalse(any(d.iterdir()))
            self.assertIn(("disable", "--now", "com.practorum.n.timer", "com.practorum.n.service"), calls)

    def test_a_notification_uses_notify_send_on_linux(self):
        with mock.patch.object(au.sys, "platform", "linux"), mock.patch.object(au.shutil, "which", return_value="/usr/bin/notify-send"), \
                mock.patch.object(au.subprocess, "run") as run:
            REAL_NOTIFY("Plan ready", "-x text")
        self.assertEqual(run.call_args[0][0], ["notify-send", "--app-name=Practorum", "--", "Plan ready", "-x text"])
