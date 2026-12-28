"""PR helpers: branch name + title/body from a run's contract."""
import tempfile
import unittest

from practorum import github
from practorum.space import ContextSpace
from practorum.contract import Contract, Feature


def _space(brief, feats):
    d = tempfile.mkdtemp()
    sp = ContextSpace.create(d, {"engine": "fake"})
    Contract(brief=brief, features=feats).save(sp)
    return d


class GithubTest(unittest.TestCase):
    def test_branch_name_from_run_id(self):
        self.assertEqual(
            github.pr_branch("/x/y/.practorum/run-20261210-1400"),
            "practorum/run-20261210-1400")

    def test_title_and_body_from_contract(self):
        feats = [
            Feature(id="add-storage", description="add + JSON storage",
                    status="validated", commit_id="be043ecab"),
            Feature(id="list", description="list tasks",
                    status="validated", commit_id="ab12cd34"),
            Feature(id="extra-cleanup", description="unfinished",
                    status="failed", commit_id=None),
        ]
        space = _space("Build a tiny to-do CLI.", feats)
        title, body = github.pr_title_body(space)
        self.assertIn("to-do CLI", title)
        # validated features + short commits are listed
        self.assertIn("add-storage", body)
        self.assertIn("be043ec", body)
        self.assertIn("list", body)
        # the failed feature is not listed
        self.assertNotIn("extra-cleanup", body)

    def test_the_pr_body_gets_the_behaviour_section_from_a_cached_walkthrough(self):
        import json, os
        from pathlib import Path
        from unittest import mock
        space = _space("Build a tiny to-do CLI.", [Feature(id="add", description="add", status="validated", commit_id="be043ecab")])
        sp = ContextSpace(space)
        sp.append_record("w1", {"event": "worker_start", "feature": "add", "base": "aaaaaaa1111"})
        sp.append_record("main", {"event": "merged", "feature": "add", "head": "bbbbbbb2222"})
        state = Path(tempfile.mkdtemp())
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            self.assertNotIn("What changes in behaviour", github.pr_title_body(space)[1], "no walkthrough yet")
            (state / "reviews").mkdir()
            (state / "reviews" / "run-aaaaaaa1111-bbbbbbb2222.json").write_text(json.dumps(
                {"text": "Adds an `add` command that stores tasks in a JSON file.\n\n## Changes\n- `cli.py`: new command"}))
            body = github.pr_title_body(space)[1]
        self.assertIn("## What changes in behaviour\n\nAdds an `add` command that stores tasks in a JSON file.", body)
        self.assertNotIn("cli.py`: new command", body, "only the summary, not the file list")
        # a walkthrough with layers gives its product layer: what a user sees
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            (state / "reviews" / "run-aaaaaaa1111-bbbbbbb2222.json").write_text(json.dumps(
                {"text": "Adds a command.", "layers": {"product": "You can run `todo add milk`.", "internal": "- `cli.py`"}}))
            self.assertIn("## What changes in behaviour\n\nYou can run `todo add milk`.", github.pr_title_body(space)[1])

    def test_missing_gh_returns_clear_message(self):
        # Review Focus: no gh installed → a clear, non-crashing message (not a raise/hang)
        space = _space("Build a tiny to-do CLI.", [])
        orig = github.shutil.which
        github.shutil.which = lambda name: None
        try:
            msg = github.open_pr("/tmp/does-not-matter", space)
        finally:
            github.shutil.which = orig
        self.assertIn("gh", msg)
        self.assertIn("auth login", msg)

    def test_draft_reaches_gh(self):
        space = _space("Build a tiny to-do CLI.", [])
        calls = []

        inputs = []

        def fake_run(argv, **kw):
            calls.append(argv)
            inputs.append(kw.get("input"))
            return github.subprocess.CompletedProcess(argv, 0, "https://github.com/o/r/pull/3\n", "")
        orig_which, orig_run = github.shutil.which, github.subprocess.run
        github.shutil.which = lambda name: "/usr/bin/gh"
        github.subprocess.run = fake_run
        try:
            plain = github.open_pr("/tmp/repo", space)
            draft = github.open_pr("/tmp/repo", space, draft=True)
            github.open_pr("/tmp/repo", space, line=False)
        finally:
            github.shutil.which, github.subprocess.run = orig_which, orig_run
        self.assertEqual((plain, draft), ("https://github.com/o/r/pull/3",) * 2)
        gh = [c for c in calls if c[0] == "gh"]
        self.assertNotIn("--draft", gh[0])
        self.assertEqual(gh[1][:3], ["gh", "pr", "create"])
        self.assertIn("--draft", gh[1])
        at = calls.index(gh[0])   # the body on stdin, never an argument
        self.assertEqual(gh[0][gh[0].index("--body-file") + 1], "-")
        self.assertNotIn("--body", gh[0])
        self.assertTrue(inputs[at] and "to-do" in inputs[at], inputs[at])
        self.assertTrue(inputs[at].endswith("\n\n— opened with [Practorum](https://practorum.com)"), inputs[at])
        off = inputs[-1]   # the third call has the same argv as the first
        self.assertIn("to-do", off)
        self.assertNotIn("ractorum", off, "the line is off: no name and no link")

    def test_cli_pr_passes_draft(self):
        import contextlib
        import io
        from practorum import cli
        seen = {}
        orig = github.open_pr
        github.open_pr = lambda repo, space, **kw: seen.update(kw) or "ok"
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                cli.main(["pr", "--repo", "/r", "--space", "/r/.practorum/run-1", "--draft"])
        finally:
            github.open_pr = orig
        self.assertTrue(seen["draft"])


if __name__ == "__main__":
    unittest.main()
