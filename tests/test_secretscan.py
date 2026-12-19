"""The secret scan before the engine commits: it stops on a secret, never shows it, and can be overridden once.

Fake secrets are built from pieces, so this file holds none a scanner would stop on. A failing assertion here
never prints a secret: they use assertTrue(secret not in text) with a fixed message.
"""
from __future__ import annotations
import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from practorum import gitutil, secretscan
from practorum.contract import Check, Contract, Feature
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum

AWS = "AKIA" + "Z7QX4MLD2PRT8WNA"
GH = "ghp" + "_" + "Ab3dEf6hIj9kLm2nOp5qRs8tUv1wXy4zAb7c"


def _git(path, *args) -> str:
    return subprocess.run(["git", "-C", str(path), *args], check=True, capture_output=True, text=True).stdout


def _repo(path: Path) -> Path:
    path.mkdir()
    _git(path, "init", "-q", "-b", "main")
    (path / "README.md").write_text("seed\n")
    _git(path, "add", "-A")
    _git(path, "-c", "user.name=s", "-c", "user.email=s@l", "commit", "-q", "-m", "seed")
    return path


def _records(space) -> list:
    out = []
    for p in sorted(Path(space).glob("sessions/*/records.jsonl")):
        out += [json.loads(line) for line in p.read_text().splitlines() if line.strip()]
    return out


class ScanDiff(unittest.TestCase):
    def test_finds_added_lines_only_with_file_line_and_rule(self):
        diff = ("diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -3,0 +4,2 @@\n"
                f"+x = 1\n+key = '{AWS}'\n"
                "diff --git a/old.py b/old.py\n--- a/old.py\n+++ b/old.py\n@@ -1 +1 @@\n"
                f"-token = '{GH}'\n+token = ''\n")
        hits = secretscan.scan_diff(diff)
        self.assertEqual([(h["file"], h["line"], h["rule"]) for h in hits], [("app.py", 5, "aws-access-key")])
        self.assertTrue(AWS not in json.dumps(hits), "a hit must not hold the secret")

    def test_a_new_file_and_a_private_key_header_are_found(self):
        diff = ("diff --git a/k b/k\nnew file mode 100644\n--- /dev/null\n+++ b/deploy/id_rsa\n@@ -0,0 +1,2 @@\n"
                "+-----BEGIN RSA " + "PRIVATE KEY-----\n+MIIEpAIBAAKCAQEA\n")
        self.assertEqual([(h["file"], h["line"]) for h in secretscan.scan_diff(diff)], [("deploy/id_rsa", 1)])

    def test_a_run_secret_value_in_an_added_line_is_a_hit_even_without_a_rule(self):
        from unittest import mock
        from practorum import runsecrets
        value = "plain" + "-run-secret-" + "9876"
        diff = f"diff --git a/log.txt b/log.txt\n+++ b/log.txt\n@@ -0,0 +1,2 @@\n+ok\n+token: {value}\n"
        self.assertEqual(secretscan.scan_diff(diff), [])
        with mock.patch.object(runsecrets, "VALUES", {value}):
            hits = secretscan.scan_diff(diff)
        self.assertEqual([(h["file"], h["line"], h["rule"]) for h in hits], [("log.txt", 2, "run-secret")])
        self.assertTrue(value not in json.dumps(hits), "a hit never holds the value")

    def test_the_message_names_where_but_not_what(self):
        hits = secretscan.scan_diff(f"+++ b/a.txt\n@@ -0,0 +1 @@\n+{GH}\n")
        text = str(gitutil.SecretFound(hits))
        self.assertIn("a.txt:1", text)
        self.assertTrue(GH not in text and GH[4:12] not in text, "the message must not show the secret")


    def test_a_long_line_of_url_like_text_is_scanned_in_time(self):
        import time
        start = time.monotonic()
        self.assertEqual(secretscan.scan_line("a." * 200_000), [])   # was minutes: the scheme had no end
        self.assertLess(time.monotonic() - start, 3)
        self.assertEqual(secretscan.scan_line("postgresql+psycopg2://app:hunter22@db/x")[0]["rule"], "url-password")


class SharedRules(unittest.TestCase):
    def test_python_loads_every_rule_of_the_shared_file(self):
        file = json.loads((Path(secretscan.__file__).with_name("secret_patterns.json")).read_text())["rules"]
        self.assertEqual(len(secretscan.RULES), len(file))
        self.assertGreaterEqual(len(file), 50)
        self.assertEqual(len({r["id"] for r in file}), len(file), "rule ids are unique")


class CommitAll(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = _repo(Path(self.tmp.name) / "repo")

    def tearDown(self):
        self.tmp.cleanup()

    def test_a_secret_stops_the_commit(self):
        (self.repo / "conf.py").write_text(f"AWS = '{AWS}'\n")
        before = gitutil.head(self.repo)
        with self.assertRaises(gitutil.SecretFound) as e:
            gitutil.commit_all(self.repo, "add conf")
        self.assertEqual(gitutil.head(self.repo), before, "no commit was made")
        self.assertEqual([(h["file"], h["rule"]) for h in e.exception.hits], [("conf.py", "aws-access-key")])
        self.assertTrue(AWS not in str(e.exception), "the error must not show the secret")

    def test_an_override_lets_the_commit_land(self):
        (self.repo / "conf.py").write_text(f"AWS = '{AWS}'\n")
        sha = gitutil.commit_all(self.repo, "add conf", allow_secrets=True)
        self.assertEqual(gitutil.head(self.repo), sha)

    def test_a_clean_change_commits(self):
        (self.repo / "a.py").write_text("print('hi')\n")
        self.assertTrue(gitutil.commit_all(self.repo, "a"))

    def test_a_binary_file_is_scanned_on_its_text_and_commits(self):
        (self.repo / "logo.png").write_bytes(b"\x89PNG\r\n\x1a\n\xff\xfe\x00\xc3\x28 not utf-8\n")
        self.assertTrue(gitutil.commit_all(self.repo, "logo"))
        (self.repo / "font.bin").write_bytes(b"\xff\xfe\x00" + f"AWS = '{AWS}'\n".encode())
        with self.assertRaises(gitutil.SecretFound):
            gitutil.commit_all(self.repo, "font")


class Builder(FakeEngine):
    def plan(self, brief, cwd=None, sink=None):
        return Contract(brief=brief, features=[Feature(id="f1", description="conf", checks=[
            Check(id="f1-c", kind="file_contains", params={"path": "conf.py", "needle": "AWS"})])])

    def execute(self, feature, cwd, sink=None):
        (Path(cwd) / "conf.py").write_text(f"AWS = '{AWS}'\n")
        return "wrote conf"


class RunOverride(unittest.TestCase):
    def test_a_run_stops_on_a_secret_and_lands_once_the_user_gives_a_reason(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, space = _repo(Path(tmp) / "repo"), Path(tmp) / "space"
            first = Practorum(repo, Builder(), space_root=space, max_attempts=1).run("conf")
            self.assertEqual(first.status, "failed")
            recs = _records(first.space)
            found = [r for r in recs if r.get("event") == "secret_found"]
            self.assertEqual([(h["file"], h["rule"]) for h in found[0]["hits"]], [("conf.py", "aws-access-key")])
            self.assertTrue(AWS not in json.dumps(recs) and AWS not in first.reason, "the run must not log the secret")
            self.assertIn("secret", first.reason)
            hits = found[0]["hits"]
            secretscan.allow_once(first.space, "for another file", "f1", [{"file": "other.py", "rule": "aws-access-key"}])
            secretscan.allow_once(first.space, "for another feature", "f2", hits)
            self.assertEqual(Practorum(repo, Builder(), space_root=space, max_attempts=1).resume(first.space).status, "failed",
                             "an override for other hits or another feature lets nothing through")
            secretscan.allow_once(first.space, "test fixture, not a real key", "f1", hits)
            again = Practorum(repo, Builder(), space_root=space, max_attempts=1).resume(first.space)
            self.assertEqual(again.status, "done", again.reason)
            over = [r for r in _records(first.space) if r.get("event") == "secret_override"]
            self.assertEqual(over[0]["reason"], "test fixture, not a real key")
            self.assertFalse((Path(first.space) / secretscan.OVERRIDE).exists(), "an override is used once")
            self.assertIn("AWS", (repo / "conf.py").read_text())

    def test_a_secret_stops_the_run_at_once_without_rebuilding_or_replanning(self):
        calls = []

        class Counting(Builder):
            def plan(self, brief, cwd=None, sink=None):
                calls.append("plan")
                return super().plan(brief, cwd, sink)

            def execute(self, feature, cwd, sink=None):
                calls.append("build")
                return super().execute(feature, cwd, sink)
        with tempfile.TemporaryDirectory() as tmp:
            repo, space = _repo(Path(tmp) / "repo"), Path(tmp) / "space"
            r = Practorum(repo, Counting(), space_root=space, max_attempts=3).run("conf")
            self.assertEqual(r.status, "failed")
            self.assertIn("secret", r.reason)
            self.assertEqual(calls, ["plan", "build"], "one build, no retry and no re-plan before the user decides")

if __name__ == "__main__":
    unittest.main()
