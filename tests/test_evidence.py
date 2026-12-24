"""The signed merge record: what a run writes after each merge, and what `prac verify` finds when it was changed."""
import base64
import contextlib
import hashlib
import io
import json
import os
import shutil
import signal
import subprocess
import tempfile
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest import mock

from practorum import cli, evidence, runsecrets, sandbox
from practorum.contract import Check
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from practorum.space import ContextSpace, remember_run
from tests.test_loop import BRIEF, _init_repo

WARNING = "merge record is off: open the app to renew the Team plan"


class StateCase(unittest.TestCase):
    """A state folder (so a key) of its own, and an empty run folder."""
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.state = self.tmp / "state"
        self.state.mkdir()
        env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)})
        env.start()
        self.addCleanup(env.stop)
        self.root = self.tmp / "root"
        self.root.mkdir()


@unittest.skipUnless(shutil.which("ssh-keygen"), "needs ssh-keygen")
class SignedLinesTest(StateCase):
    def new_key(self) -> str:
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(self.tmp / "other")], check=True)
        return (self.tmp / "other.pub").read_text()

    def test_three_lines_verify(self):
        for n in range(3):
            self.assertEqual(evidence.append(self.root, {"head": str(n)}), "")
        got = evidence.verify(self.root / "merges.jsonl")
        self.assertEqual((got["merges"], got["problems"]), (3, []))
        shown = subprocess.run(["ssh-keygen", "-l", "-f", str(sandbox.merge_key_dir() / "key.pub")], capture_output=True, text=True)
        self.assertIn(got["key"], shown.stdout.split(), "the fingerprint ssh-keygen shows")
        self.assertTrue(got["key"].startswith("SHA256:"))
        self.assertIn("signed on this computer", got["notes"])

    def test_the_key_is_private_to_this_user(self):
        evidence.append(self.root, {"head": "h"})
        d = sandbox.merge_key_dir()
        self.assertEqual((d.stat().st_mode & 0o777, (d / "key").stat().st_mode & 0o777), (0o700, 0o600))

    def test_a_changed_removed_or_moved_line_shows(self):
        for n in range(3):
            evidence.append(self.root, {"head": f"h{n}"})
        f = self.root / "merges.jsonl"
        a, b, c = f.read_text().splitlines()
        for bad, line in (([a, b.replace("h1", "hX"), c], "2"), ([a, c], "2"), ([b, a, c], "1")):
            f.write_text("\n".join(bad) + "\n")
            problems = evidence.verify(f)["problems"]
            self.assertTrue(any(p.startswith(f"line {line}:") for p in problems), problems)

    def test_another_key_is_refused(self):
        evidence.append(self.root, {"head": "h"})
        self.assertEqual(evidence.verify(self.root / "merges.jsonl", key=self.new_key())["problems"],
                         ["line 1: signed with another key"])

    def test_a_key_file_with_no_key_in_it_is_not_taken_for_no_key(self):
        evidence.append(self.root, {"head": "h"})
        for bad in ("", "\n", "-----BEGIN OPENSSH PRIVATE KEY-----", "ssh-rsa AAAA"):
            got = evidence.verify(self.root, key=bad)
            self.assertIn("the key given is not a key that signs merge records", got["problems"])
            self.assertNotIn("signed on this computer", got["notes"])

    def test_a_key_not_of_this_computer_is_noted(self):
        evidence.append(self.root, {"head": "h"})
        shutil.rmtree(sandbox.merge_key_dir())
        got = evidence.verify(self.root)
        self.assertEqual(got["problems"], [])
        self.assertIn("the key is not known here: compare it with the sender's", got["notes"])

    def test_without_ssh_keygen_the_line_is_kept_unsigned(self):
        with mock.patch("shutil.which", return_value=None):
            self.assertIn("ssh-keygen", evidence.append(self.root, {"head": "h"}))
        self.assertEqual(evidence.verify(self.root / "merges.jsonl")["problems"], ["line 1: not signed"])

    def test_a_signature_nobody_could_check_is_a_problem(self):
        evidence.append(self.root, {"head": "h"})
        with mock.patch.object(evidence.subprocess, "run", side_effect=FileNotFoundError("no ssh-keygen")):
            self.assertEqual(evidence.verify(self.root)["problems"], ["line 1: signature could not be checked: no ssh-keygen"])

    def test_a_cut_line_does_not_swallow_the_next(self):
        evidence.append(self.root, {"head": "h0"})
        with (self.root / "merges.jsonl").open("a") as f:
            f.write('{"record": "{')
        evidence.append(self.root, {"head": "h1"})
        got = evidence.verify(self.root / "merges.jsonl")
        self.assertEqual((got["merges"], got["problems"]), (2, ["line 2: unreadable"]))

    def test_a_file_made_to_break_the_check_only_gives_problems(self):
        evidence.append(self.root, {"head": "h"})
        f = self.root / "merges.jsonl"
        good = json.loads(f.read_text())
        bad = [[], 1, {}, {"record": 1}, {"record": "[]"}, {"record": "\ud800"}, {**good, "sig": 5}, {**good, "key": None},
               {**good, "key": "cert-authority " + good["key"]}, {**good, "key": good["key"] + "\nx"}]
        f.write_text("".join(json.dumps(x) + "\n" for x in bad) + "\xff\n")
        self.assertGreaterEqual(len(evidence.verify(f)["problems"]), len(bad) + 1)

    def test_words_beside_the_signed_text_are_refused(self):
        evidence.append(self.root, {"head": "h"})
        f = self.root / "merges.jsonl"
        good = f.read_text()
        end = "-----END SSH SIGNATURE-----\\n"
        for bad in (good.replace('{"record"', '{"record": "{}", "record"', 1), good.replace("}\n", ', "approved_by": "me"}\n'),
                    good.replace(end, end + "approved by me")):
            self.assertNotEqual(bad, good)
            f.write_text(bad)
            self.assertTrue(evidence.verify(f)["problems"], bad)

    def test_a_lost_public_key_is_made_again(self):
        evidence.append(self.root, {"head": "h0"})
        (sandbox.merge_key_dir() / "key.pub").unlink()
        self.assertEqual(evidence.append(self.root, {"head": "h1"}), "")
        self.assertEqual(evidence.verify(self.root / "merges.jsonl", key=evidence.own_key())["problems"], [])

    def test_a_line_with_an_odd_number_does_not_stop_the_record(self):
        (self.root / "merges.jsonl").write_bytes(evidence._line('{"n": "x"}', "", "") + b"\n")
        self.assertEqual(evidence.append(self.root, {"head": "h"}), "")

    def test_files_that_never_end_are_not_read(self):
        os.mkfifo(self.root / "merges.jsonl")
        self.assertRaises(OSError, evidence.verify, self.root)
        self.assertRaises(OSError, evidence.append, self.root, {"head": "h"})
        with (self.root / "big.log").open("wb") as f:
            f.truncate(evidence.LOG_MAX + 1)
        self.assertEqual(evidence._log_sha(self.root, "big.log"), "")

    def test_two_runs_make_one_key(self):
        roots = [self.root / str(n) for n in range(8)]
        for r in roots:
            r.mkdir()
        with ThreadPoolExecutor(8) as ex:
            self.assertEqual(set(ex.map(lambda r: evidence.append(r, {"head": "h"}), roots)), {""})
        self.assertEqual(len({evidence.verify(r / "merges.jsonl")["key"] for r in roots}), 1)

    def test_a_run_secret_is_masked_before_signing(self):
        with mock.patch.object(runsecrets, "VALUES", {"s3cret-value-123"}):
            evidence.append(self.root, {"note": "s3cret-value-123"})
        f = self.root / "merges.jsonl"
        self.assertNotIn("s3cret-value-123", f.read_text())
        self.assertEqual(evidence.verify(f)["problems"], [])


class TestsPassEngine(FakeEngine):
    """The fake engine, whose plans also have a command check for each feature."""
    def plan(self, brief, cwd=None, sink=None):
        c = super().plan(brief, cwd, sink)
        for f in c.features:
            f.checks.append(Check(id=f"{f.id}-cmd", kind="tests_pass", params={"command": f"echo {f.id}"}))
        return c


class RunCase(StateCase):
    def setUp(self):
        super().setUp()
        self.repo = self.tmp / "repo"
        self.repo.mkdir()
        _init_repo(self.repo)
        self.space = self.tmp / "space"

    def account(self, **payload):
        """The app's account file, with a token that holds `payload`."""
        body = base64.urlsafe_b64encode(json.dumps(payload).encode()).decode().rstrip("=")
        (self.state / "account.json").write_text(json.dumps({"me": {}, "token": f"e30.{body}.c2ln"}))

    def team(self):
        self.account(plan="team", ent=["relay", "evidence_record"], exp=int(time.time()) + 3600)

    def practorum(self, engine=None, **kw) -> Practorum:
        return Practorum(self.repo, engine or FakeEngine(), space_root=self.space, **kw)

    def run_brief(self, engine=None, **kw):
        rep = self.practorum(engine, **kw).run(BRIEF)
        self.assertEqual(rep.status, "done", rep.reason)

    def records(self) -> list[dict]:
        return [json.loads(json.loads(x)["record"]) for x in (self.space / "merges.jsonl").read_text().splitlines()]

    def warnings(self) -> list[str]:
        return [r["text"] for r in ContextSpace(self.space).all_records() if r.get("event") == "warning" and "merge record" in r["text"]]

    def git(self, *a) -> str:
        return subprocess.run(["git", "-C", str(self.repo), "-c", "user.name=u", "-c", "user.email=u@localhost", *a],
                              check=True, capture_output=True, text=True).stdout.strip()


@unittest.skipUnless(shutil.which("ssh-keygen"), "needs ssh-keygen")
class RunRecordTest(RunCase):
    def setUp(self):
        super().setUp()
        self.team()

    def test_a_run_leaves_one_verified_line_per_merge(self):
        before = self.git("rev-parse", "HEAD")
        self.run_brief()
        got = evidence.verify(self.space, repo=self.repo)
        self.assertEqual((got["merges"], got["problems"]), (2, []))
        self.assertEqual(got["notes"], ["signed on this computer"])
        first, second = self.records()
        self.assertEqual((first["run"], first["before"], second["before"]), ("space", before, first["head"]))
        self.assertEqual(second["head"], self.git("rev-parse", "HEAD"))
        self.assertEqual(first["feature"], {"id": "f1", "description": "create alpha", "expected": [], "deps": [], "stage": "", "attempts": 1,
                                            "spec": {"action": "writefile", "path": "alpha.txt", "content": "alpha"}})
        self.assertTrue(all(c["status"] == "pass" for c in first["checks"]))
        self.assertEqual(first["builder"], {"engine": "fake", "model": ""})
        self.assertIsNone(first["reviewer"])
        self.assertFalse(first["commands_approved"])
        self.assertFalse(first["replanned"])
        self.assertEqual(second["tree"], second["tested_tree"])
        self.assertEqual((first["rechecked"], second["rechecked"]), ([], [c["id"] for c in first["checks"]]))
        self.assertEqual(self.warnings(), [])

    def test_the_teams_rules_are_named_and_an_older_line_still_verifies(self):
        self.run_brief()
        self.assertIsNone(self.records()[0]["team_rules"])
        self.assertEqual(evidence.verify(self.space)["rules"], ["none"])
        rules = '{"budget_usd":0,"checks":[],"merge_approval":"off","other_vendor":false}'
        body = base64.urlsafe_b64encode(json.dumps({"typ": "team_rules", "org": "o1", "version": 4, "salt": "s", "rules": rules,
                                                    "exp": time.time() + 60}).encode()).decode().rstrip("=")
        (self.state / "team-rules.json").write_text(json.dumps({"token": f"h.{body}.s"}))
        self.space = self.tmp / "two"
        self.practorum().run("f9 :: more :: writefile more.txt = more\n")
        sha = hashlib.sha256(rules.encode()).hexdigest()
        self.assertEqual(self.records()[0]["team_rules"], {"org": "o1", "version": 4, "sha256": sha})
        got = evidence.verify(self.space, repo=self.repo)
        self.assertEqual((got["problems"], got["rules"]), ([], [f"version 4 ({sha[:12]})"]))
        # a line as 0.2.3 wrote it
        (self.tmp / "old").mkdir()
        evidence.append(self.tmp / "old", {"run": "old", "feature": {"id": "f1"}, "commit": "c", "tree": "t", "tested_tree": "t"})
        got = evidence.verify(self.tmp / "old")
        self.assertEqual((got["merges"], got["problems"], got["rules"]), (1, [], []))

    def test_a_failure_to_record_never_fails_the_run(self):
        with mock.patch.object(evidence, "append", side_effect=OSError("disk full")):
            self.run_brief()
        self.assertEqual(self.warnings(), ["merge record of f1: disk full", "merge record of f2: disk full"])

    def test_an_unsigned_line_is_warned_about_once_per_run(self):
        with mock.patch.object(evidence.shutil, "which", return_value=None):
            self.run_brief()
        self.assertEqual(len(self.warnings()), 1, self.warnings())
        self.assertIn("ssh-keygen", self.warnings()[0])
        self.assertEqual(evidence.verify(self.space)["problems"], ["line 1: not signed", "line 2: not signed"])

    def test_a_changed_check_output_shows_and_a_missing_one_is_noted(self):
        self.run_brief(TestsPassEngine())
        self.assertEqual(evidence.verify(self.space, repo=self.repo)["problems"], [])
        check = next(c for c in self.records()[0]["checks"] if c["kind"] == "tests_pass")
        log = self.space / check["log"]
        self.assertFalse(os.path.isabs(check["log"]))
        with log.open("a") as f:
            f.write("more")
        self.assertEqual(evidence.verify(self.space)["problems"], ["line 1: the output of check f1-cmd was changed"])
        log.unlink()
        got = evidence.verify(self.space)
        self.assertEqual(got["problems"], [])
        self.assertIn("the output of these checks is not here, so it was not compared: f1-cmd", got["notes"])

    def test_a_record_names_no_file_outside_its_run(self):
        (self.tmp / "secret").write_text("x")
        evidence.append(self.root, {"checks": [{"id": "c", "log": "../secret", "log_sha256": "0"}]})
        self.assertEqual(evidence.verify(self.root)["problems"], [], "not read, so not compared")

    def test_a_rewritten_commit_shows(self):
        self.run_brief()
        evidence.append(self.space, {**self.records()[1], "head": "1" * 40})
        self.assertEqual(evidence.verify(self.space, repo=self.repo)["problems"], [f"line 3: commit {'1' * 40} is not in this repo"])
        evidence.append(self.space, {**self.records()[1], "head": "--help"})
        self.assertIn("line 4: commit --help is not in this repo", evidence.verify(self.space, repo=self.repo)["problems"])

    def test_a_commit_taken_off_the_branch_is_noted(self):
        self.run_brief()
        head = self.records()[1]["head"]
        self.git("commit", "--amend", "-m", "other words")
        got = evidence.verify(self.space, repo=self.repo)
        self.assertEqual(got["problems"], [])
        self.assertIn(f"line 2: commit {head} is not in the branch that is checked out", got["notes"])

    def test_code_committed_after_the_last_check_is_named(self):
        gate = Practorum._gate

        def commit_meanwhile(*a, **kw):   # the user commits while the merge gate runs
            (self.repo / "mine.txt").write_text("mine")
            self.git("add", "mine.txt")
            self.git("commit", "-m", "mine")
            return gate(*a, **kw)
        with mock.patch.object(Practorum, "_gate", staticmethod(commit_meanwhile)):
            self.run_brief()
        got = evidence.verify(self.space, repo=self.repo)
        self.assertEqual(got["problems"], [])
        self.assertIn("line 2: the merged code differs from the code the checks ran on", got["notes"])

    def test_a_missing_last_line_shows(self):
        self.run_brief()
        f = self.space / "merges.jsonl"
        f.write_text(f.read_text().splitlines()[0] + "\n")
        self.assertEqual(evidence.verify(self.space)["problems"], ["merge of f2 has no line"])

    def test_the_record_of_another_run_does_not_stand_for_this_one(self):
        self.run_brief()
        other, self.space = self.space, self.tmp / "space2"
        self.git("rm", "-q", "-r", "alpha.txt", "sub")
        self.git("commit", "-q", "-m", "again")
        self.run_brief()
        shutil.copy(other / "merges.jsonl", self.space)
        self.assertEqual(evidence.verify(self.space, repo=self.repo)["problems"], ["merge of f1 has no line", "merge of f2 has no line"])

    def test_a_line_taken_out_before_the_next_merge_shows(self):
        taken = []

        def append(root, record, real=evidence.append):
            if taken == ["f1"]:
                (root / "merges.jsonl").write_text("")
            taken.append(record["feature"]["id"])
            return real(root, record)
        with mock.patch.object(evidence, "append", append):
            self.run_brief()
        shutil.copy(self.space / "merges.jsonl", self.root)
        self.assertEqual(evidence.verify(self.root / "merges.jsonl")["problems"], ["merge of f1 has no line"], "without the run log too")

    def test_lines_of_another_run_are_named(self):
        self.run_brief()
        evidence.append(self.space, {"run": "run-x"})
        self.assertEqual(evidence.verify(self.space / "merges.jsonl")["problems"], ["line 3: from another run, run-x"])

    def test_a_run_of_this_computer_needs_its_own_key(self):
        self.run_brief()
        remember_run(self.space)   # as `prac run` does
        with mock.patch.object(evidence, "own_key", return_value="ssh-ed25519 AAAA"):
            self.assertIn("line 1: signed with another key", evidence.verify(self.space)["problems"])
            self.assertEqual(evidence.verify(self.space / "merges.jsonl")["problems"][:1], ["line 1: signed with another key"])
            shutil.copy(self.space / "merges.jsonl", self.root)
            self.assertEqual(evidence.verify(self.root / "merges.jsonl")["problems"], [])
        shutil.rmtree(sandbox.merge_key_dir())
        self.assertIn("this computer's key is gone", evidence.verify(self.space)["problems"][0])

    def test_a_stop_while_signing_loses_neither_the_line_nor_the_merge(self):
        def append(root, record, real=evidence.append):
            signal.raise_signal(signal.SIGINT)
            return real(root, record)
        # a shell starts what it runs in the background with Ctrl-C ignored
        self.addCleanup(signal.signal, signal.SIGINT, signal.signal(signal.SIGINT, signal.default_int_handler))
        with mock.patch.object(evidence, "append", append):
            self.assertNotEqual(self.practorum().run(BRIEF).status, "done")
        self.assertEqual([r["feature"] for r in ContextSpace(self.space).all_records() if r.get("event") == "merged"], ["f1"])
        self.assertEqual(evidence.verify(self.space, repo=self.repo)["problems"], [])

    def test_a_repo_that_names_a_server_is_not_fetched_from(self):
        self.run_brief()
        called = self.tmp / "called"
        (self.tmp / "ssh").write_text(f"#!/bin/sh\ntouch '{called}'\nexit 1\n")
        (self.tmp / "ssh").chmod(0o755)
        bare = self.tmp / "repo2"
        self.git("init", "-q", str(bare))
        for k, v in (("core.repositoryformatversion", "1"), ("extensions.partialClone", "origin"),
                     ("remote.origin.url", "ssh://host.invalid/x"), ("remote.origin.promisor", "true")):
            subprocess.run(["git", "-C", str(bare), "config", k, v], check=True)
        with mock.patch.dict(os.environ, {"PATH": f"{self.tmp}:{os.environ['PATH']}"}):
            problems = evidence.verify(self.space, repo=bare)["problems"]
        self.assertTrue(problems)
        self.assertFalse(called.exists(), "git went to the server the repo names")

    def test_a_run_log_that_cannot_be_read_is_a_problem(self):
        self.run_brief()
        (self.space / "sessions" / "zz").mkdir()
        os.mkfifo(self.space / "sessions" / "zz" / "records.jsonl")
        self.assertTrue(any(p.startswith("the run log cannot be read") for p in evidence.verify(self.space)["problems"]))

    def test_resume_continues_the_chain(self):
        rep = self.practorum(FakeEngine(break_always={"f2"}), max_attempts=1).run(BRIEF)
        self.assertEqual(rep.status, "failed")
        rep = self.practorum().resume(self.space)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([r["n"] for r in self.records()], [1, 2])
        self.assertEqual(evidence.verify(self.space, repo=self.repo)["problems"], [])

    def test_the_reviewer_is_named(self):
        self.run_brief(validator_engine=FakeEngine(label="second"))
        self.assertEqual(self.records()[0]["reviewer"], {"engine": "second", "model": "", "ok": True, "note": "second: looks correct"})
        self.assertNotIn("judge", [c["kind"] for c in self.records()[0]["checks"]])
        self.assertEqual(self.records()[1]["rechecked"], ["f1-exists"], "the gate runs no review again")

    def test_approved_commands_and_a_replanned_feature_are_named(self):
        engine = TestsPassEngine(break_always={"f1"}, replans={"f1": "f1b :: alpha again :: writefile alpha.txt = alpha"})
        rep = self.practorum(engine, max_attempts=1).run(BRIEF, approve=True)
        self.assertEqual(rep.status, "awaiting_approval", rep.reason)
        rep = self.practorum(engine, max_attempts=1).resume(self.space)
        self.assertEqual(rep.status, "awaiting_approval", "the new feature's command was not approved yet")
        rep = self.practorum(engine, max_attempts=1).resume(self.space)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual({r["feature"]["id"]: (r["commands_approved"], r["replanned"]) for r in self.records()},
                         {"f2": (True, False), "f1b": (True, True)})


@unittest.skipUnless(shutil.which("ssh-keygen"), "needs ssh-keygen")
class WhoGetsItTest(RunCase):
    """Writing a record is for a Team plan, as the app's own token says."""
    def test_without_the_entitlement_nothing_is_written_or_said(self):
        later = int(time.time()) + 3600
        for n, token in enumerate((None, {"ent": ["relay"], "exp": later}, {"ent": "evidence_record", "exp": later},
                                   {"ent": ["evidence_record"]}, [], "not a token")):
            self.space = self.tmp / f"space{n}"
            if isinstance(token, str):
                (self.state / "account.json").write_text(json.dumps({"token": token}))
            elif token is not None:
                (self.account(**token) if token else (self.state / "account.json").write_text("{"))
            with self.subTest(token=token):
                self.assertEqual(evidence.entitled(), "off")
                self.run_brief()
                self.assertFalse((self.space / "merges.jsonl").exists())
                self.assertEqual(self.warnings(), [])
                self.git("rm", "-q", "-r", "alpha.txt", "sub")
                self.git("commit", "-q", "-m", "again")

    def test_an_expired_token_writes_nothing_and_warns_once(self):
        self.account(ent=["evidence_record"], exp=int(time.time()) - 1)
        self.run_brief()
        self.assertFalse((self.space / "merges.jsonl").exists())
        self.assertEqual(self.warnings(), [WARNING])

    def test_a_plan_that_started_halfway_leaves_the_first_merge_without_a_line(self):
        self.practorum(FakeEngine(break_always={"f2"}), max_attempts=1).run(BRIEF)
        self.team()
        self.practorum().resume(self.space)
        got = evidence.verify(self.space, repo=self.repo)
        self.assertEqual((got["merges"], got["problems"]), (1, ["merge of f1 has no line"]))


@unittest.skipUnless(shutil.which("ssh-keygen"), "needs ssh-keygen")
class VerifyCommandTest(RunCase):
    def verify(self, *args) -> tuple[int, str]:
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            code = cli.main(["verify", *map(str, args)])
        return code, out.getvalue()

    def test_a_good_run_a_changed_one_and_no_record(self):
        self.team()
        self.space = self.repo / ".practorum" / "run-1"   # where the app keeps it: the repo is found from it
        self.run_brief()
        key = sandbox.merge_key_dir() / "key.pub"
        for args in ((self.space,), (self.space / "merges.jsonl",), (self.space, "--repo", self.repo), (self.space, "--key", key)):
            code, out = self.verify(*args)
            self.assertEqual(code, 0, out)
            self.assertIn("2 merges, no problems", out)
            self.assertIn("SHA256:", out)
            self.assertIn(str(key), out)
            self.assertNotIn("not compared with a repo", out)
        f = self.space / "merges.jsonl"
        good = f.read_text()
        f.write_text(good.replace("alpha.txt", "alphA.txt", 1))
        code, out = self.verify(self.space)
        self.assertEqual(code, 1)
        self.assertIn("line 1: signature does not match", out)
        self.assertNotIn("no problems", out)
        f.write_text("")
        self.assertEqual(self.verify(self.space)[0], 1, "an emptied file of a run that merged")
        f.unlink()
        self.assertEqual(self.verify(self.space)[0], 2)

    def test_an_empty_folder_and_a_missing_one_hold_no_record(self):
        for path in (self.root, self.root / "none"):
            code, out = self.verify(path)
            self.assertEqual(code, 2)
            self.assertIn("no merge record", out)

    def test_a_sent_file_is_checked_with_the_senders_key(self):
        self.team()
        self.run_brief()
        sent = self.tmp / "sent"
        sent.mkdir()
        shutil.copy(self.space / "merges.jsonl", sent)
        shutil.move(sandbox.merge_key_dir() / "key.pub", sent)
        shutil.rmtree(sandbox.merge_key_dir())
        (self.state / "account.json").unlink()   # checking needs no plan
        code, out = self.verify(sent / "merges.jsonl", "--key", sent / "key.pub")
        self.assertEqual(code, 0, out)
        self.assertIn("not compared with a repo", out)
        self.assertNotIn("merge-key", out, "not this computer's key")
        self.assertEqual(self.verify(sent / "merges.jsonl", "--key", self.repo / "README.md")[0], 1)
        code, out = self.verify(sent / "merges.jsonl", "--key", sent / "none.pub")
        self.assertEqual(code, 1)
        self.assertIn("cannot read the key", out)
