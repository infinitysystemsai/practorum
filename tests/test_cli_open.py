"""`practorum open <run>`: the app opens the run through its practorum:// link."""
import contextlib
import io
import os
import subprocess
import tempfile
import unittest
from unittest import mock
from urllib.parse import parse_qs, urlparse

from practorum import cli


class OpenTest(unittest.TestCase):
    def test_open_hands_the_run_link_to_macos(self):
        repo = tempfile.mkdtemp()
        space = os.path.join(repo, ".practorum", "run-1")
        os.makedirs(space)
        with mock.patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0)) as run:
            self.assertEqual(cli.main(["open", os.path.relpath(space)]), 0)
        argv = run.call_args.args[0]
        self.assertEqual(argv[0], "/usr/bin/open")
        link = urlparse(argv[1])
        self.assertEqual((link.scheme, link.netloc), ("practorum", "open"))
        self.assertEqual(parse_qs(link.query)["target"], ["run:" + os.path.realpath(space)])

    def test_open_refuses_a_folder_that_is_no_run(self):
        with mock.patch.object(subprocess, "run") as run, contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(cli.main(["open", tempfile.mkdtemp()]), 1)
        run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
