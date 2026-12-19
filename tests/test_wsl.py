"""Windows: the start that runs the engine inside WSL 2 turns Windows paths into WSL paths and records its pid."""
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import wsl


class WslTest(unittest.TestCase):
    def test_windows_paths_become_wsl_paths_and_other_text_stays(self):
        self.assertEqual(wsl.to_wsl("C:\\Users\\me\\code\\app"), "/mnt/c/Users/me/code/app")
        self.assertEqual(wsl.to_wsl("d:/work/x y"), "/mnt/d/work/x y")
        self.assertEqual(wsl.to_wsl("C:\\"), "/mnt/c/")
        self.assertEqual(wsl.to_wsl("--mcp-config=C:\\Users\\me\\.practorum\\m.json"), "--mcp-config=/mnt/c/Users/me/.practorum/m.json")
        self.assertEqual(wsl.to_wsl("\\\\wsl.localhost\\Ubuntu\\home\\me\\app"), "/home/me/app")
        self.assertEqual(wsl.to_wsl("\\\\wsl$\\Ubuntu-24.04\\home\\me"), "/home/me")
        self.assertEqual(wsl.to_wsl("\\\\wsl$\\Ubuntu"), "/")
        self.assertEqual(wsl.to_wsl("\\\\?\\D:\\work\\x"), "/mnt/d/work/x")
        self.assertEqual(wsl.to_wsl("\\\\?\\UNC\\wsl.localhost\\Ubuntu\\home\\me"), "/home/me")
        for same in ["run", "--repo", "/home/me/app", "C:", "a:b", "--x=y", "\\\\server\\share\\x", "fix C:\\x please"]:
            self.assertEqual(wsl.to_wsl(same), same)

    def test_the_module_runs_with_wsl_paths_after_its_pid_is_written(self):
        with tempfile.TemporaryDirectory() as d:
            pid_file = Path(d) / "run.pid.wsl"
            ran = {}
            with mock.patch.dict(os.environ, {"PRACTORUM_WSL_PID": str(pid_file)}), \
                    mock.patch.object(wsl, "_login_path", return_value="/home/me/.local/bin:/usr/bin"), \
                    mock.patch.object(wsl.os, "setpgid"), mock.patch.object(wsl, "sys", wraps=wsl.sys) as fake_sys, \
                    mock.patch.object(wsl.runpy, "run_module", side_effect=lambda m, **kw: ran.update(
                        module=m, argv=list(fake_sys.argv), path=os.environ["PATH"], pid_env=os.environ.get("PRACTORUM_WSL_PID"))):
                wsl.main(["practorum.cli", "run", "--repo", "C:\\code\\app"])
            self.assertEqual(pid_file.read_text(), str(os.getpid()))
        self.assertEqual(ran, {"module": "practorum.cli", "argv": ["practorum.cli", "run", "--repo", "/mnt/c/code/app"],
                               "path": "/home/me/.local/bin:/usr/bin", "pid_env": None})

    def test_only_the_engines_own_modules_run(self):
        with self.assertRaises(SystemExit):
            wsl.main(["os", "x"])
        with self.assertRaises(SystemExit):
            wsl.main([])


if __name__ == "__main__":
    unittest.main()
