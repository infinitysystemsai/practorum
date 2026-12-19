"""Held-out acceptance tests for `--exclude-rule` (never shown to the agents)."""
import csv
import io
import json
import shutil
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

from demo_story import build_story

from evtxhunter import cli

LEVELS = ["low", "medium", "high", "critical"]


class ExcludeRuleHeldOut(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dir = Path(tempfile.mkdtemp())
        build_story(cls.dir / "logs")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.dir, ignore_errors=True)

    def run_cli(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = cli.main([str(a) for a in argv])
        return code, out.getvalue()

    def report(self, *extra):
        code, out = self.run_cli(self.dir / "logs", "--json", *extra)
        return code, json.loads(out)

    def ids(self, doc):
        return [f["rule_id"] for f in doc["findings"]]

    def test_without_the_option_nothing_changes_and_excluded_is_zero(self):
        code, doc = self.report()
        self.assertEqual(code, 1)
        self.assertEqual(doc["excluded"], 0)
        self.assertIn("brute-force", self.ids(doc))
        self.assertEqual(len(doc["findings"]), 14)

    def test_glob_and_exact_patterns_remove_findings(self):
        _, full = self.report()
        code, doc = self.report("--exclude-rule", "brute-force*", "--exclude-rule", "record-gap")
        gone = {"brute-force", "brute-force-success", "record-gap"}
        self.assertFalse(gone & set(self.ids(doc)))
        self.assertEqual([i for i in self.ids(full) if i not in gone], self.ids(doc))
        self.assertEqual(doc["excluded"], 3)
        self.assertEqual(code, 1)

    def test_match_is_case_insensitive_and_whole_id(self):
        _, doc = self.report("--exclude-rule", "BRUTE-FORCE")
        self.assertNotIn("brute-force", self.ids(doc))
        self.assertIn("brute-force-success", self.ids(doc))
        self.assertEqual(doc["excluded"], 1)

    def test_excluded_findings_do_not_count_for_the_exit_code(self):
        _, full = self.report()
        loud = sorted({f["rule_id"] for f in full["findings"] if LEVELS.index(f["level"]) >= LEVELS.index("high")})
        argv = [a for r in loud for a in ("--exclude-rule", r)]
        code, doc = self.report(*argv)
        self.assertEqual(code, 0)
        self.assertEqual(doc["excluded"], len(loud))
        self.assertTrue(doc["findings"], "lower findings stay")

    def test_csv_and_text_reports_drop_them_too(self):
        path = self.dir / "timeline.csv"
        code, text = self.run_cli(self.dir / "logs", "--no-color", "--csv", path, "--exclude-rule", "*admin*")
        with open(path, newline="", encoding="utf-8") as fh:
            rows = list(csv.DictReader(fh))
        self.assertTrue(rows)
        self.assertNotIn("new-admin", [r["rule_id"] for r in rows])
        self.assertIn("brute-force", [r["rule_id"] for r in rows])
        _, full = self.report()
        title = next(f["title"] for f in full["findings"] if f["rule_id"] == "new-admin")
        self.assertNotIn(title, text)
        self.assertEqual(code, 1)

    def test_a_pattern_that_matches_nothing_changes_nothing(self):
        _, full = self.report()
        code, doc = self.report("--exclude-rule", "no-such-rule")
        self.assertEqual(self.ids(full), self.ids(doc))
        self.assertEqual(doc["excluded"], 0)
        self.assertEqual(code, 1)


if __name__ == "__main__":
    unittest.main()
