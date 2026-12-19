"""The wiki: one read-only agent call writes checked pages outside the repo; a failed one keeps the last wiki."""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from practorum import wiki
from practorum.engine.fake import FakeEngine

ROOT = Path(__file__).resolve().parents[1]
PAGES = [{"slug": "overview", "title": "Overview", "markdown": "# Overview\n\nRun `make test`."},
         {"slug": "architecture", "title": "Architecture", "markdown": "# Parts\n"},
         {"slug": "../escape", "title": "Bad", "markdown": "x"},           # not a safe name: dropped
         {"slug": "overview", "title": "Again", "markdown": "repeat"},     # a repeat: dropped
         {"slug": "empty", "title": "Empty", "markdown": "  "}]


class WikiEngine(FakeEngine):
    """The fake engine, answering the wiki prompt with pages (or with `reply` when set)."""
    def __init__(self, reply=None):
        super().__init__()
        self.reply, self.calls = reply, []

    def chat(self, message, cwd=None, sink=None, **kw):
        self.calls.append({"message": message, "cwd": cwd, **kw})
        return (self.reply if self.reply is not None else "Here it is:\n" + json.dumps({"pages": PAGES})), "sid"


class WikiTest(unittest.TestCase):
    def setUp(self):
        self.repo = Path(tempfile.mkdtemp())
        (self.repo / "README.md").write_text("# demo\n")
        self.out = Path(tempfile.mkdtemp()) / "wiki" / "demo"

    def test_one_read_only_call_writes_checked_pages_outside_the_repo(self):
        eng = WikiEngine()
        pages = wiki.generate(self.repo, self.out, eng)
        self.assertEqual([p["slug"] for p in pages], ["overview", "architecture"])
        call = eng.calls[0]
        self.assertEqual((call["cwd"], call["autonomy"]), (str(self.repo), "off"))   # the CLI's read-only level
        self.assertIn("Do not change any files", call["message"])
        self.assertEqual(sorted(p.name for p in (self.out / "pages").iterdir()), ["architecture.md", "index.json", "overview.md"])
        index = json.loads((self.out / "pages" / "index.json").read_text())
        self.assertEqual(index["pages"], [{"slug": "overview", "title": "Overview"}, {"slug": "architecture", "title": "Architecture"}])
        self.assertEqual(json.loads((self.out / "status.json").read_text())["state"], "done")
        self.assertEqual(sorted(p.name for p in self.repo.iterdir()), ["README.md"], "nothing is written into the repo")
        self.assertFalse((self.out.parent / "escape.md").exists())

    def test_a_failed_generation_keeps_the_last_wiki_and_says_why(self):
        wiki.generate(self.repo, self.out, WikiEngine())
        for reply in ("Sorry, no JSON here", json.dumps({"pages": [{"slug": "BAD NAME", "markdown": "x"}]})):
            with self.assertRaises(Exception):
                wiki.generate(self.repo, self.out, WikiEngine(reply))
            status = json.loads((self.out / "status.json").read_text())
            self.assertEqual(status["state"], "failed")
            self.assertTrue(status["error"])
            self.assertTrue((self.out / "pages" / "overview.md").exists())

    def test_the_cli_reports_a_failure_in_one_line(self):
        r = subprocess.run([sys.executable, "-m", "practorum.cli", "wiki", "--repo", str(self.repo), "--out", str(self.out),
                            "--engine", "fake"], cwd=ROOT, capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 1)
        self.assertTrue(r.stderr.startswith("wiki failed: no JSON object"), r.stderr)
        self.assertEqual(json.loads((self.out / "status.json").read_text())["state"], "failed")


if __name__ == "__main__":
    unittest.main()
