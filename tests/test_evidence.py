"""The signed merge record: what a run writes after each merge, and what `prac verify` finds when it was changed."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest import mock

from practorum import evidence, runsecrets, sandbox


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
