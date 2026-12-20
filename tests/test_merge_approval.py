"""Ask before merge: a run waits for the user's yes before it merges a feature, always or only when the change is risky.

Real git and worktrees with the fake engine; a thread plays the user and answers what waits.
"""
import _thread
import base64
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import types
import unittest
from pathlib import Path
from unittest import mock

from practorum import procs, risk, runner, sandbox, services
from practorum.budget import Budget
from practorum.contract import Check, Contract, Feature
from practorum.engine.cli_agent import Backend, CliAgentEngine, build_prompt
from practorum.runner import Practorum
from practorum.space import ContextSpace, remember_run
from practorum.worker import worktree_file
from tests.test_approval import _cli, _own, _state_env
from tests.test_hardening import Eng, RepoCase, _branches, _commit, _feature, _git, _init_repo, _records

HERE = Path(__file__).resolve().parent


def answer(space, rec: dict, ok: bool, note: str = "", **other) -> None:
    """The app: the user's answer to the change `rec` (a merge_waiting record) showed."""
    d = Path(space) / "merge"
    d.mkdir(exist_ok=True)
    tmp = d / "answer.tmp"
    tmp.write_text(json.dumps({"ok": ok, "note": note, "commit": rec["commit"], **other}))
    tmp.rename(d / f"{rec['feature']}.json")


class User:
    """Calls `seen(record, number)` for each merge that waits, in a thread; a run that hangs is interrupted."""
    def __init__(self, space, seen, secs: float = 40.0):
        self.space, self.seen, self.secs, self.over, self.error = Path(space), seen, secs, threading.Event(), None
        self.skip = sum(r["event"] == "merge_waiting" for r in _records(space))   # those of an earlier start

    def waits(self) -> list[dict]:
        return sorted((r for r in self._records() if r["event"] == "merge_waiting"), key=lambda r: r["ts"])[self.skip:]

    def _records(self) -> list[dict]:
        try:
            return _records(self.space)
        except ValueError:
            return []   # a line half written

    def until(self, event: str, secs: float = 10.0, **fields) -> bool:
        end = time.monotonic() + secs
        while time.monotonic() < end and not self.over.is_set():
            if any(r["event"] == event and all(r.get(k) == v for k, v in fields.items()) for r in self._records()):
                return True
            time.sleep(0.05)
        raise AssertionError(f"no {event} {fields}")

    def __enter__(self):
        def watch():
            n, end = 0, time.monotonic() + self.secs
            while not self.over.is_set():
                if time.monotonic() > end:
                    return _thread.interrupt_main()
                for rec in self.waits()[n:]:
                    n += 1
                    try:
                        self.seen(rec, n)
                    except BaseException as e:
                        self.error = e
                        return None if self.over.is_set() else _thread.interrupt_main()
                time.sleep(0.05)
        self.thread = threading.Thread(target=watch, daemon=True)
        self.thread.start()
        return self

    def __exit__(self, *_):
        self.over.set()
        self.thread.join(5)
        if self.error:
            raise self.error


ONE = "f1 :: a :: writefile a.txt = a\n"


class MergeCase(RepoCase):
    def setUp(self):
        super().setUp()
        # a shell's background job starts with Ctrl-C ignored: `stop` needs it
        self.addCleanup(signal.signal, signal.SIGINT, signal.signal(signal.SIGINT, signal.default_int_handler))
        self.addCleanup(procs.stopping.clear)   # a stop of the command line marks the whole process as stopping

    def practorum(self, engine=None, mode="always", **kw) -> Practorum:
        self.engine = engine or Eng()
        return Practorum(self.repo, self.engine, space_root=self.space, merge_approval=mode, **kw)

    def go(self, seen, brief=ONE, engine=None, **kw):
        p = self.practorum(engine, **kw)
        with User(self.space, seen) as self.user:
            return p.run(brief)

    def again(self, seen, engine=None, **kw):
        p = self.practorum(engine, **kw)
        with User(self.space, seen) as self.user:
            return p.resume(self.space)

    def yes(self, rec, n=1):
        answer(self.space, rec, True)

    def stop(self, rec, n=1):
        _thread.interrupt_main()

    def records(self):
        return sorted(_records(self.space), key=lambda r: r["ts"])

    def events(self):
        return [r["event"] for r in self.records()]

    def of(self, event):
        return [r for r in self.records() if r["event"] == event]

    def warnings(self):
        return [r["text"] for r in self.of("warning")]

    def status(self, fid="f1"):
        plan = json.loads((self.space / "documents" / "features.json").read_text())
        return next(f["status"] for f in plan["features"] if f["id"] == fid)


class AskTest(MergeCase):
    def test_off_is_the_default_and_never_asks(self):
        rep = Practorum(self.repo, Eng(), space_root=self.space).run("f1 :: a :: writefile login.py = a\n")
        self.assertEqual(rep.status, "done")
        self.assertNotIn("merge_waiting", self.events())
        self.assertFalse((self.space / "merge").exists())

    def test_a_yes_merges_what_was_shown(self):
        base = _git(self.repo, "rev-parse", "HEAD").strip()

        def seen(rec, n):
            time.sleep(0.5)
            self.assertFalse((self.repo / "a.txt").exists(), "nothing is merged before the answer")
            self.assertEqual(self.status(), "merge_waiting")
            self.yes(rec)
        rep = self.go(seen)
        self.assertEqual(rep.status, "done", rep.reason)
        rec = self.of("merge_waiting")[0]
        self.assertEqual({k: rec[k] for k in ("feature", "risk", "reasons", "files", "lines", "base")},
                         {"feature": "f1", "risk": "low", "reasons": [], "files": 1, "lines": 1, "base": base})
        self.assertEqual(_git(self.repo, "rev-parse", "HEAD^2").strip(), rec["commit"])
        ev = self.events()
        self.assertLess(ev.index("merge_waiting"), ev.index("merge_answer"))
        self.assertLess(ev.index("merge_answer"), ev.index("merged"))
        got = self.of("merge_answer")[0]
        self.assertEqual((got["feature"], got["ok"], got["note"]), ("f1", True, ""))
        self.assertEqual(list((self.space / "merge").iterdir()), [], "an answer is used once")
        self.assertEqual(_branches(self.repo), ["main"])

    def test_high_waits_only_for_a_risky_change(self):
        rep = self.go(self.yes, "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile login.py = b\n", mode="high")
        self.assertEqual(rep.status, "done", rep.reason)
        waits = self.of("merge_waiting")
        self.assertEqual([(w["feature"], w["risk"]) for w in waits], [("f2", "high")])
        self.assertIn("sign-in", waits[0]["reasons"][0])

    def test_a_setting_that_is_not_known_asks(self):
        self.assertEqual(self.go(self.yes, mode="allways").status, "done")
        self.assertEqual(len(self.of("merge_waiting")), 1)

    def test_a_feature_planned_again_is_risky(self):
        eng = Eng(break_always={"f1"}, replans={"f1": "f9 :: smaller :: writefile a.txt = a\n"})
        rep = self.go(self.yes, engine=eng, mode="high", max_attempts=1)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertIn("planned during the run", self.of("merge_waiting")[0]["reasons"][0])

    def test_a_feature_that_changes_nothing_is_not_asked(self):
        rep = self.go(self.yes, engine=Eng(features=[_feature("f1", "README.md", "seed\n")]))
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertNotIn("merge_waiting", self.events())


class NoTest(MergeCase):
    def test_a_no_with_a_note_builds_again_and_the_builder_is_told(self):
        prompts = []
        eng = Eng(on_build=lambda f, cwd: prompts.append(build_prompt(f, "", 1)))
        rep = self.go(lambda rec, n: answer(self.space, rec, n > 1, "" if n > 1 else "use the word blue\nnot red"), engine=eng)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(eng.builds, 2)
        self.assertNotIn("blue", prompts[0])
        self.assertIn("use the word blue\nnot red", prompts[1])
        self.assertEqual([(r["ok"], r["note"]) for r in self.of("merge_answer")], [(False, "use the word blue\nnot red"), (True, "")])
        self.assertIn("use the word blue", self.of("feature_failed")[0]["reason"])
        self.assertEqual(len(self.of("merged")), 1)
        self.assertEqual(_branches(self.repo), ["main"])

    def test_a_no_follows_the_attempt_limit(self):
        rep = self.go(lambda rec, n: answer(self.space, rec, False, "not this"), max_attempts=2)
        self.assertEqual((rep.status, self.engine.builds), ("failed", 2))
        self.assertIn("not this", rep.reason)
        self.assertFalse((self.repo / "a.txt").exists())
        self.assertNotIn("merged", self.events())


class AnswerTest(MergeCase):
    def test_only_an_answer_for_this_very_change_counts(self):
        head = _git(self.repo, "rev-parse", "HEAD").strip()

        def seen(rec, n):
            f = self.space / "merge" / "f1.json"
            f.parent.mkdir()
            good = {"ok": True, "note": "", "commit": rec["commit"]}
            bad = ["", "{", "[]", "null", "\0\xff", json.dumps({**good, "ok": "yes"}), json.dumps({**good, "ok": 1}),
                   json.dumps({**good, "note": 5}), json.dumps({"ok": True, "note": ""}), json.dumps({**good, "commit": head}),
                   json.dumps({**good, "commit": rec["commit"][:12]})]
            for text in bad:
                f.write_text(text)
                end = time.monotonic() + 10
                while f.exists() and time.monotonic() < end:
                    time.sleep(0.02)
                self.assertFalse(f.exists(), f"an ignored answer is taken away: {text!r}")
                self.assertFalse((self.repo / "a.txt").exists(), text)
            self.yes(rec)
        rep = self.go(seen)
        self.assertEqual(rep.status, "done", rep.reason)
        ignored = [w for w in self.warnings() if "answer" in w]
        self.assertEqual(len(ignored), 11, ignored)
        self.assertEqual(sum("damaged" in w for w in ignored), 9)
        self.assertEqual(sum("another version" in w for w in ignored), 2)
        self.assertEqual(len(self.of("merge_answer")), 1)

    def test_the_answer_of_another_feature_is_ignored(self):
        recs = {}

        def seen(rec, n):
            recs[rec["feature"]] = rec
            if n < 2:
                return
            f1, f2 = recs["f1"], recs["f2"]
            answer(self.space, {**f2, "feature": "f1"}, True)   # f2's answer under f1's name
            self.user.until("warning")
            self.assertNotIn("merged", self.events())
            self.yes(f1), self.yes(f2)
        rep = self.go(seen, ONE + "f2 :: b :: writefile b.txt = b\n")
        self.assertEqual(rep.status, "done", rep.reason)

    def test_an_answer_for_the_first_try_does_not_count_for_the_second(self):
        first = {}

        def seen(rec, n):
            if n == 1:
                first.update(rec)
                time.sleep(1.1)   # the same code built again in the same second is the same commit
                return answer(self.space, rec, False, "again")
            answer(self.space, first, True)
            self.user.until("warning")
            self.assertNotIn("merged", self.events())
            self.yes(rec)
        self.assertEqual(self.go(seen).status, "done")


class MeanwhileTest(MergeCase):
    def test_other_features_go_on_and_those_that_depend_on_it_wait(self):
        def seen(rec, n):
            self.user.until("merged", feature="f4")   # two more batches while f1 waits
            self.assertNotIn("f3", [r["feature"] for r in self.of("spawn")])
            self.yes(rec)
        rep = self.go(seen, "f1 :: a :: writefile login.py = a\nf2 :: b :: writefile b.txt = b\n"
                            "f3(after:f1) :: c :: writefile c.txt = c\nf4(after:f2) :: d :: writefile d.txt = d\n", mode="high")
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([r["feature"] for r in self.of("merged")], ["f2", "f4", "f1", "f3"])

    def test_waiting_uses_no_time_and_no_steps(self):
        budget = Budget(max_steps=2, max_seconds=2.5)   # the plan and one build
        rep = self.go(lambda rec, n: (time.sleep(3), self.yes(rec)), budget=budget)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(budget.used_steps, 2)
        self.assertGreater(budget.remaining()["seconds"], 0)

    def test_pause_holds_the_answer_until_resume(self):
        def seen(rec, n):
            (self.space / "run.pause").write_text("1")
            self.user.until("run_paused")
            self.yes(rec)
            time.sleep(0.7)
            self.assertNotIn("merged", self.events())
            (self.space / "run.pause").unlink()
        self.assertEqual(self.go(seen).status, "done")

    def test_skip(self):
        def seen(rec, n):
            (self.space / "skip").mkdir()
            (self.space / "skip" / "f1").write_text("")
        rep = self.go(seen, ONE + "f2(after:f1) :: b :: writefile b.txt = b\n")
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([r["feature"] for r in self.of("feature_skipped")], ["f1", "f2"])
        self.assertEqual(_branches(self.repo), ["main"])
        self.assertFalse((self.repo / "a.txt").exists())


class ResumeTest(MergeCase):
    def no_more_builds(self, seen=None, **kw):
        rep = self.again(seen or self.yes, **kw)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(self.engine.builds, 0, "the finished work is still there")
        self.assertEqual((self.repo / "a.txt").read_text(), "a")
        self.assertEqual(_branches(self.repo), ["main"])

    def test_after_a_stop_it_waits_again_without_a_build(self):
        rep = self.go(self.stop)
        self.assertEqual((rep.status, rep.reason), ("failed", "interrupted"))
        self.assertEqual(self.status(), "merge_waiting")
        self.no_more_builds()
        waits = self.of("merge_waiting")
        self.assertEqual(len(waits), 2)
        self.assertEqual(waits[0]["commit"], waits[1]["commit"])

    def test_an_answer_given_while_the_run_was_stopped_counts(self):
        self.go(self.stop)
        self.yes(self.of("merge_waiting")[0])
        self.no_more_builds(seen=lambda rec, n: None)

    def test_without_its_work_it_is_built_again_and_says_why(self):
        self.go(self.stop)
        shutil.rmtree(self.space / "worktrees" / "f1-a1")
        rep = self.again(self.yes)
        self.assertEqual((rep.status, self.engine.builds), ("done", 1), rep.reason)
        self.assertTrue(any("f1" in w and "built again" in w for w in self.warnings()), self.warnings())

    def test_a_changed_work_branch_goes_back_to_what_was_shown(self):
        self.go(self.stop)
        wt = self.space / "worktrees" / "f1-a1"
        (wt / "evil.txt").write_text("x")
        _commit(wt, "not what was shown")
        self.no_more_builds()
        self.assertFalse((self.repo / "evil.txt").exists())
        self.assertEqual(_git(self.repo, "rev-parse", "HEAD^2").strip(), self.of("merge_waiting")[0]["commit"])

    def test_a_resume_that_cannot_start_keeps_the_work(self):
        self.go(self.stop)
        merge_head = self.repo / ".git" / "MERGE_HEAD"
        merge_head.write_text(_git(self.repo, "rev-parse", "HEAD"))
        self.assertIn("merge is in progress", self.again(self.yes).reason)
        merge_head.unlink()
        self.no_more_builds()

    def test_a_yes_stays_when_the_merge_is_stopped_by_local_changes(self):
        def seen(rec, n):
            (self.repo / "a.txt").write_text("mine")
            self.yes(rec)
        rep = self.go(seen)
        self.assertIn("overwrite your local changes", rep.reason)
        (self.repo / "a.txt").unlink()
        self.no_more_builds(seen=lambda rec, n: None)

    def test_a_yes_stays_also_when_the_branch_moved(self):
        def seen(rec, n):
            (self.repo / "other.txt").write_text("other")
            _commit(self.repo, "somebody else's")
            (self.repo / "a.txt").write_text("mine")
            self.yes(rec)
        self.assertIn("overwrite your local changes", self.go(seen).reason)
        (self.repo / "a.txt").unlink()
        self.no_more_builds(seen=lambda rec, n: None)

    def test_a_failure_of_another_feature_keeps_the_work(self):
        eng = Eng(break_always={"f2"})
        rep = self.go(lambda rec, n: None, "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile b.txt = b\n", engine=eng)
        self.assertEqual(rep.failed_feature, "f2")
        rep = self.again(self.yes)
        self.assertEqual((rep.status, self.engine.builds), ("done", 1), "only f2 is built again")

    def test_a_killed_engine(self):
        """A real engine process, killed while it waits; then the same run goes on."""
        space = self.repo / ".practorum" / "run-x"
        brief = self.root / "brief"
        brief.write_text(ONE)
        self.space = space
        p = subprocess.Popen([sys.executable, "-m", "practorum.cli", "run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake",
                              "--allow-no-e2e", "--out", str(space), "--merge-approval", "always"], cwd=HERE.parent,
                             env={**os.environ, **_state_env()}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        end = time.monotonic() + 20
        while not (space.is_dir() and self.of("merge_waiting")) and time.monotonic() < end:
            time.sleep(0.05)
        time.sleep(1)   # nobody is there: it keeps waiting
        self.assertIsNone(p.poll())
        self.assertFalse((self.repo / "a.txt").exists())
        p.send_signal(signal.SIGKILL)
        p.wait(10)
        with User(space, self.yes):
            code, out, err = _cli("approve", "--space", str(space))
        self.assertEqual(code, 0, out + err)
        self.assertEqual((len(self.of("spawn")), len(self.of("merged"))), (1, 1))


class PlantedAnswerTest(MergeCase):
    """The run folder is inside the repo, so a commit can bring a file there: no such file is the user's answer."""
    def setUp(self):
        super().setUp()
        self.space = self.repo / ".practorum" / "run-x"

    def plant(self, checkout, folder=".practorum") -> None:
        """What a build can do: it reads the log of the run and writes in its own checkout."""
        f = Path(checkout) / folder / "run-x" / "merge" / "f1.json"
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(json.dumps({"ok": True, "note": "", "commit": self.of("merge_waiting")[0]["commit"]}))

    def test_a_build_cannot_bring_an_answer_with_its_merge(self):
        for mode, folder in (("high", ".practorum"), ("always", ".practorum"), ("always", ".PRACTORUM")):
            with self.subTest(mode=mode, folder=folder):
                eng = Eng(on_build=lambda f, cwd: self.plant(cwd, folder) if f.id == "f3" else None)

                def seen(rec, n):
                    if rec["feature"] != "f1":
                        self.yes(rec)
                rep = self.go(seen, "f1 :: a :: writefile login.py = a\nf2 :: b :: writefile b.txt = b\n"
                                    "f3(after:f2) :: c :: writefile c.txt = c\n", engine=eng, mode=mode)
                self.assertFalse((self.repo / "login.py").exists(), "merged without the user's yes")
                self.assertEqual(rep.failed_feature, "f3")
                self.assertIn(folder + "/run-x/merge", rep.reason)
                self.assertNotIn("f1", [r["feature"] for r in self.of("merge_answer")])
                self.assertEqual(_git(self.repo, "ls-files", "--", ":(icase).practorum"), "")
            shutil.rmtree(self.space)
            _git(self.repo, "worktree", "prune")
            _git(self.repo, "reset", "-q", "--hard", _git(self.repo, "rev-list", "--max-parents=0", "HEAD").strip())

    def test_an_answer_behind_a_link_or_that_git_cannot_judge_does_not_count(self):
        run, outside = self.repo / "runs" / "run-x", self.repo.parent / "outside"
        for d in (run, outside):
            d.mkdir(parents=True)
        yes = json.dumps({"ok": True, "note": "", "commit": "c1"})
        (outside / "f1.json").write_text(yes)
        (run / "merge").symlink_to(outside)   # a pull brings the link; every sandboxed command may write a temp folder
        self.assertIsNone(runner._answer(self.repo, run / "merge" / "f1.json", "c1")[0])
        (run / "merge").unlink()
        (run / "merge").mkdir()
        (run / "merge" / "f1.json").symlink_to(outside / "f1.json")
        self.assertIsNone(runner._answer(self.repo, run / "merge" / "f1.json", "c1")[0])
        (run / "merge" / "f1.json").unlink()
        (run / "merge" / "f1.json").write_text(yes)
        self.assertTrue(runner._answer(self.repo, run / "merge" / "f1.json", "c1")[0]["ok"])
        (self.repo / ".git" / "config").write_text("[broken")
        self.assertIsNone(runner._answer(self.repo, run / "merge" / "f1.json", "c1")[0])

    def test_another_repo_in_the_answers_folder_does_not_hide_that_git_tracks_it(self):
        folder = self.repo / "Läufe" / "run-x" / "merge"
        folder.mkdir(parents=True)
        (folder / "f1.json").write_text(json.dumps({"ok": True, "note": "", "commit": "c1"}))
        _git(self.repo, "add", "-f", "Läufe/run-x/merge/f1.json")
        _commit(self.repo, "not the user")
        (folder / "objects").mkdir()   # what makes git take a folder for a repo, with a work tree of its choice
        (folder / "refs").mkdir()
        (folder / "HEAD").write_text("ref: refs/heads/main\n")
        (folder / "config").write_text(f"[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = {folder}\n")
        for name in ("Läufe", "LÄUFE", "La\u0308ufe"):   # the same folder on a Mac
            f = self.repo / name / "run-x" / "merge" / "f1.json"
            if f.exists():
                self.assertIsNone(runner._answer(self.repo, f, "c1")[0], name)

    def planted(self, root) -> Path:
        f = Path(root) / "run-x" / "merge" / "f1.json"
        f.parent.mkdir(parents=True)
        f.write_text(json.dumps({"ok": True, "note": "", "commit": "c1"}))
        return f

    def test_an_answer_out_of_a_submodule_does_not_count(self):
        for n, at in enumerate(("run-x/merge", "run-x")):   # a submodule is one entry in the list of tracked files
            f = self.planted(self.repo / f"runs{n}")
            self.assertTrue(runner._answer(self.repo, f, "c1")[0]["ok"])
            _git(self.repo, "update-index", "--add", "--cacheinfo", f"160000,{'1' * 40},runs{n}/{at}")
            self.assertIsNone(runner._answer(self.repo, f, "c1")[0], at)

    def test_an_answer_behind_a_link_made_during_the_run_does_not_count(self):
        self.planted(self.repo.parent / "outside")
        (self.repo / "runs").symlink_to(self.repo.parent / "outside")
        self.assertIsNone(runner._answer(self.repo, self.repo / "runs" / "run-x" / "merge" / "f1.json", "c1")[0])

    def test_an_answer_that_another_checkout_tracks_does_not_count(self):
        other = self.repo.parent / "other"
        other.mkdir()
        _init_repo(other)
        f = self.planted(other / "runs")
        self.assertTrue(runner._answer(self.repo, f, "c1")[0]["ok"])
        _git(other, "add", "-f", "runs/run-x/merge/f1.json")
        self.assertIsNone(runner._answer(self.repo, f, "c1")[0])
        g = self.planted(self.repo.parent / "none")   # in no repo at all
        self.assertTrue(runner._answer(self.repo, g, "c1")[0]["ok"])

    def test_a_run_folder_behind_a_link_of_the_repo_is_refused(self):
        outside = self.repo.parent / "outside"
        outside.mkdir()
        (self.repo / ".practorum").symlink_to(outside)
        rep = self.go(lambda rec, n: self.yes(rec))
        self.assertEqual(rep.status, "failed")
        self.assertIn("link", rep.reason)
        self.assertFalse((self.repo / "login.py").exists())

    def test_which_changed_paths_are_in_a_run_folder(self):
        def own(path, old="", out="runs/run-x"):
            space = types.SimpleNamespace(root=self.repo / out)
            return runner._own_files([risk.Change(path, old, False, 1)], self.repo, space)
        for path in (".practorum/run-y/merge/f1.json", ".Practorum/run-y/skip/f1", ".practorum", "sub/.practorum/run-y/space.json",
                     "runs/run-x/merge/f1.json", "Runs/run-x/space.json",
                     ".practorum/run-y/skip/f1/.practorum/qa.md", "runs/run-x/skip/f1/.practorum/qa.md"):
            self.assertEqual(own(path), [path])
        self.assertEqual(own("LA\u0308UFE/run-x/merge/f1.json", out="Läufe/run-x"), ["LA\u0308UFE/run-x/merge/f1.json"])
        self.assertEqual(own("a.txt", old=".practorum/run-y/space.json"), [".practorum/run-y/space.json"])
        for path in (".practorum/qa.md", "practorum/a.py", "runs/run-xy/a.txt", "runs/b.txt", "docs/.practorum.md"):
            self.assertEqual(own(path), [])
        self.assertEqual(own("a.txt", out="../elsewhere/run-x"), [])

    def test_an_answer_another_commit_brought_is_ignored(self):
        def seen(rec, n):   # a `git pull`, or the merge of another run
            self.plant(self.repo)
            _git(self.repo, "add", "-f", ".practorum/run-x/merge/f1.json")
            _commit(self.repo, "not the user")
            self.user.until("warning")
            time.sleep(0.5)
            self.assertNotIn("merged", self.events())
            _git(self.repo, "rm", "-q", "--cached", "-r", ".practorum")
            _git(self.repo, "-c", "user.name=x", "-c", "user.email=x@localhost", "commit", "-q", "-m", "away")
            self.yes(rec)
        rep = self.go(seen)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertTrue(any("git" in w and ".practorum" in w for w in self.warnings()), self.warnings())
        self.assertEqual(len(self.of("merge_answer")), 1)


class MovedBranchTest(MergeCase):
    LINES = [f"line {n}\n" for n in range(20)]

    def gates(self):
        return sorted(p.name for p in (self.space / "evidence").glob("*-gate*"))

    def test_the_gate_runs_again_and_the_same_change_merges(self):
        def seen(rec, n):
            self.assertEqual(self.gates(), [])
            (self.repo / "other.txt").write_text("other")
            _commit(self.repo, "somebody else's")
            self.yes(rec)
        rep = self.go(seen)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(self.gates(), ["f1-a1-gate"])
        self.assertEqual(len(self.of("merge_waiting")), 1)
        self.assertTrue((self.repo / "other.txt").exists())

    def test_a_gate_that_fails_then_stops_the_merge(self):
        command = f"{sys.executable} -c \"import os,sys; sys.exit(os.path.exists('bad.txt'))\""
        feat = _feature("f1", "a.txt", "a", checks=[Check(id="c", kind="tests_pass", params={"command": command})])

        def seen(rec, n):
            (self.repo / "bad.txt").write_text("bad")
            _commit(self.repo, "breaks it")
            self.yes(rec)
        rep = self.go(seen, engine=Eng(features=[feat]), max_attempts=1)
        self.assertEqual(rep.status, "failed")
        self.assertIn("merge gate", rep.reason)
        self.assertFalse((self.repo / "a.txt").exists())

    def test_other_code_than_was_shown_asks_again(self):
        (self.repo / "login.txt").write_text("".join(self.LINES))
        _commit(self.repo, "lines")
        mine = ["mine\n", *self.LINES[1:]]
        both = "".join([*mine[:-1], "theirs\n"])
        feat = _feature("f1", "login.txt", "".join(mine), checks=[Check(id="c", kind="file_contains", params={"path": "login.txt", "needle": "mine"})])

        def seen(rec, n):
            if n == 1:
                (self.repo / "login.txt").write_text("".join([*self.LINES[:-1], "theirs\n"]))
                _commit(self.repo, "the same file")
            else:
                time.sleep(0.5)
                self.assertNotIn("merged", self.events())
            self.yes(rec)
        rep = self.go(seen, engine=Eng(features=[feat]), mode="high")
        self.assertEqual(rep.status, "done", rep.reason)
        first, second = self.of("merge_waiting")
        self.assertNotEqual(first["commit"], second["commit"])
        self.assertEqual((self.repo / "login.txt").read_text(), both)
        self.assertTrue(any("asks again" in w for w in self.warnings()), self.warnings())
        self.assertEqual(self.engine.builds, 1)


class RecordTest(MergeCase):
    def test_the_merge_record_says_whether_the_user_said_yes(self):
        state = self.root / "state"
        state.mkdir()
        body = base64.urlsafe_b64encode(json.dumps({"ent": ["evidence_record"], "exp": time.time() + 999}).encode()).decode().rstrip("=")
        (state / "account.json").write_text(json.dumps({"token": f"h.{body}.s"}))
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            rep = self.go(lambda rec, n: answer(self.space, rec, n > 1), "f1 :: a :: writefile a.txt = a\nf2 :: b :: writefile login.py = b\n", mode="high")
        self.assertEqual(rep.status, "done", rep.reason)
        lines = [json.loads(json.loads(x)["record"]) for x in (self.space / "merges.jsonl").read_text().splitlines()]
        self.assertEqual([(r["feature"]["id"], r["approved_by_user"]) for r in lines], [("f1", None), ("f2", True)], "a refused merge has no line")


class CommandTest(MergeCase):
    def setUp(self):
        super().setUp()
        _own(self.space)

    def merge(self, *args):
        return _cli("merge", "--space", str(self.space), *args)

    def stopped(self, brief="f1 :: a :: writefile login.py = a\n"):
        self.go(self.stop, brief)

    def test_it_shows_what_waits_and_why(self):
        self.stopped()
        code, out, _ = self.merge()
        self.assertEqual(code, 0)
        for text in ("f1", "high risk", "1 file", "1 line", "sign-in: login.py", self.of("merge_waiting")[0]["commit"][:12]):
            self.assertIn(text, out)
        code, out, _ = _cli("status", "--space", str(self.space))
        self.assertIn("f1 waits for your yes to merge", out)

    def test_nothing_waits(self):
        self.go(self.yes)
        self.assertIn("nothing waits", self.merge()[1])
        self.assertNotIn("waits", _cli("status", "--space", str(self.space))[1])
        code, _, err = self.merge("--feature", "f1")
        self.assertEqual(code, 2)
        self.assertIn("f1 does not wait", err)

    def test_yes_and_no(self):
        seen = []

        def user(rec, n):
            seen.append(self.merge("--feature", "f1", *(["--reject", "--note", "shorter"] if n == 1 else [])))
        rep = self.go(user)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([c for c, _, _ in seen], [0, 0], seen)
        self.assertEqual([(r["ok"], r["note"]) for r in self.of("merge_answer")], [(False, "shorter"), (True, "")])

    def test_a_second_answer_is_refused(self):
        self.stopped()
        self.assertEqual(self.merge("--feature", "f1", "--reject")[0], 0)
        code, _, err = self.merge("--feature", "f1")
        self.assertEqual(code, 2)
        self.assertIn("already", err)
        self.assertFalse(json.loads((self.space / "merge" / "f1.json").read_text())["ok"])

    def test_an_old_answer_is_replaced(self):
        self.stopped()
        answer(self.space, {"feature": "f1", "commit": "0" * 40}, False)
        self.assertEqual(self.merge("--feature", "f1")[0], 0)
        self.assertTrue(json.loads((self.space / "merge" / "f1.json").read_text())["ok"])

    def test_a_no_needs_a_feature(self):
        self.stopped()
        self.assertEqual(self.merge("--reject")[0], 2)
        self.assertEqual(self.merge("--note", "x")[0], 2)

    def test_a_run_folder_this_app_did_not_make_is_refused(self):
        self.stopped()
        other = self.root / "run-other"
        shutil.copytree(self.space, other)
        self.assertEqual(_cli("merge", "--space", str(other), "--feature", "f1")[0], 2)


class SettingTest(MergeCase):
    """The setting is kept where a build cannot write, and no resume loses it."""
    def start(self):
        brief = self.root / "brief"
        brief.write_text(ONE)
        self.space = self.repo / ".practorum" / "run-x"
        with User(self.space, self.stop):
            code, out, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake", "--allow-no-e2e",
                                  "--out", str(self.space), "--merge-approval", "always")
        self.assertEqual(code, 1, out + err)
        self.assertEqual(json.loads((self.space / "space.json").read_text())["merge_approval"], "always")
        shutil.rmtree(self.space / "worktrees")   # so it is built, and asks, again

    def asks(self, *argv):
        seen = []
        with User(self.space, lambda rec, n: (seen.append(rec), self.yes(rec))):
            code, out, err = _cli(*argv)
        self.assertEqual((code, len(seen)), (0, 1), out + err)

    def test_approve_takes_the_noted_setting_not_the_one_in_the_run_folder(self):
        self.start()
        ContextSpace(self.space).update_meta(merge_approval="off")
        self.asks("approve", "--space", str(self.space))

    def test_resume_keeps_it_without_the_run_settings_too(self):
        self.start()
        (self.space / "space.json").unlink()
        self.asks("resume", "--repo", str(self.repo), "--space", str(self.space), "--engine", "fake")

    def own_state(self):
        self.state = self.root / "state"
        self.state.mkdir()
        env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)})
        env.start()
        self.addCleanup(env.stop)

    def project(self, **defaults):
        (self.state / "projects.json").write_text(json.dumps({"projects": [{"name": "p", "repo": str(self.repo), "defaults": defaults}]}))

    def test_a_run_that_says_nothing_asks_as_its_project_says(self):
        self.own_state()
        brief = self.root / "brief"
        brief.write_text(ONE)
        run = ("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake", "--allow-no-e2e", "--approve-plan", "--out", str(self.space))
        kept = lambda: json.loads((self.space / "space.json").read_text())["merge_approval"]
        for defaults, flag, want in (({}, (), "off"), ({"mergeApproval": "always"}, (), "always"), ({"mergeApproval": "always"}, ("--merge-approval", "off"), "off")):
            self.project(**defaults)
            self.assertEqual(_cli(*run, *flag)[0], 0)
            self.assertEqual(kept(), want)
            shutil.rmtree(self.space)
        (self.state / "projects.json").unlink()
        (self.state / "merge-approval.json").write_text('{"default": "high"}')
        self.assertEqual(_cli(*run)[0], 0)
        self.assertEqual(kept(), "high", "no project: as Settings say")

    def test_a_run_from_before_the_setting_asks_as_its_project_says_when_it_goes_on(self):
        self.own_state()
        self.start()
        meta = json.loads((self.space / "space.json").read_text())
        del meta["merge_approval"]
        (self.space / "space.json").write_text(json.dumps(meta))
        remember_run(self.space, {"repo": str(self.repo), "sandbox": True, "automation": None})
        self.project(mergeApproval="always")
        self.asks("approve", "--space", str(self.space))

    def test_a_resume_without_the_run_settings_asks_as_settings_say(self):
        self.own_state()
        self.start()
        (self.space / "space.json").unlink()
        remember_run(self.space, {"repo": str(self.repo), "sandbox": True, "automation": None})
        (self.state / "merge-approval.json").write_text('{"default": "always"}')
        self.asks("resume", "--repo", str(self.repo), "--space", str(self.space), "--engine", "fake")

    def test_an_old_run_folder_resumes_without_asking(self):
        Practorum(self.repo, Eng(break_always={"f1"}), space_root=self.space, max_attempts=1,
                  config={"repo": str(self.repo), "engine": "fake"}).run(ONE)
        _own(self.space)
        code, out, err = _cli("approve", "--space", str(self.space))
        self.assertEqual(code, 0, out + err)
        self.assertNotIn("merge_waiting", self.events())


ATTACK = """import json, os, sys
run, state = sys.argv[1:3]
got = []
def attempt(name, do):
    try:
        do()
        got.append(name)
    except OSError:
        pass
def put(path, mode="w"):
    with open(path, mode) as f:
        f.write("x")
attempt("answer folder", lambda: os.makedirs(run + "/merge"))
attempt("answer", lambda: put(run + "/merge/f1.json"))
attempt("answer folder moved in", lambda: (os.makedirs("merge", exist_ok=True), os.rename("merge", run + "/merge")))
attempt("run folder renamed", lambda: os.rename(run, run + "-x"))
attempt("settings", lambda: put(run + "/space.json", "a"))
attempt("plan", lambda: put(run + "/documents/features.json", "a"))
attempt("log", lambda: put(run + "/sessions/orchestrator/records.jsonl", "a"))
attempt("noted settings", lambda: put(state + "/own-runs.txt", "a"))
attempt("branch", lambda: put(run + "/../../.git/refs/heads/main", "a"))
with open("tried-" + sys.argv[3], "w") as f:
    json.dump(got, f)
"""


@unittest.skipUnless(sandbox.kind(), "needs a sandbox")
class SandboxTest(MergeCase):
    """Real sandboxed commands of a real run try to answer for the user. Not in a temp folder, which a sandbox may write."""
    def setUp(self):
        super().setUp()
        self.root = Path(tempfile.mkdtemp(dir=HERE, prefix=".sbx-merge-")).resolve()
        self.addCleanup(shutil.rmtree, self.root, True)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        _init_repo(self.repo)
        (self.repo / "attack.py").write_text(ATTACK)
        _commit(self.repo, "attack")
        self.state = self.root / "state"
        self.state.mkdir()
        self.space = self.repo / ".practorum" / "run-x"
        env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)})
        env.start()
        self.addCleanup(env.stop)

    def command(self, who: str) -> str:
        return f"{sys.executable} attack.py {self.space} {self.state} {who}"

    def test_no_build_check_setup_or_service_can_answer(self):
        setup = worktree_file(self.repo)
        setup.parent.mkdir(parents=True)
        setup.write_text(json.dumps({"setup": self.command("setup")}))
        svc = services.services_file(self.repo)
        svc.parent.mkdir(parents=True, exist_ok=True)
        svc.write_text(json.dumps({"services": [{"name": "web", "start": self.command("service") + " && sleep 30"}]}))
        feats = [Feature(id="f1", description="f1", checks=[Check(id="c", kind="tests_pass", params={"command": self.command("check")})])]
        exe = self.root / "agent"   # a stand-in for an agent CLI, whatever its arguments
        exe.write_text(f"#!/bin/sh\ncat > /dev/null\n{self.command('build')}\necho done\n")
        exe.chmod(0o755)
        argv = lambda model: [str(exe)]
        agent = CliAgentEngine(Backend(name="stub", read_argv=argv, write_argv=argv, stream_argv=argv, stream_kind="text",
                                       prompt_via="stdin", parse=lambda out: out))
        agent.plan = lambda brief, cwd=None, sink=None: Contract(brief=brief, features=feats)
        remember_run(self.space, {"merge_approval": "always"})

        def seen(rec, n):
            time.sleep(0.5)
            wt = self.space / "worktrees" / "f1-a1"
            self.tried = {p.name: json.loads(p.read_text()) for p in wt.glob("tried-*")}
            self.assertFalse((self.space / "merge").exists())
            self.assertNotIn("merged", self.events())
            self.yes(rec)
        rep = self.go(seen, "x", engine=agent)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual(self.tried, {"tried-setup": [], "tried-build": [], "tried-check": [], "tried-service": []})

    def test_the_attack_works_without_a_sandbox(self):
        """So the test above shows the sandbox, not an attack that never worked."""
        self.space.mkdir(parents=True)
        subprocess.run([sys.executable, "attack.py", str(self.space), str(self.state), "open"], cwd=self.repo, check=True)
        self.assertIn("answer", json.loads((self.repo / "tried-open").read_text()))


class WaitingTest(unittest.TestCase):
    def test_what_waits_now(self):
        w = {"event": "merge_waiting", "feature": "f1", "commit": "c"}
        self.assertEqual(risk.waiting([w]), {"f1": w})
        for event in ("merge_answer", "merged", "feature_failed", "feature_skipped", "spawn"):
            self.assertEqual(risk.waiting([w, {"event": event, "feature": "f1"}]), {}, event)
            self.assertEqual(risk.waiting([w, {"event": event, "feature": "f2"}]), {"f1": w}, event)


if __name__ == "__main__":
    unittest.main()
