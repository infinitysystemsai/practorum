"""Windows: the start that runs the engine inside WSL 2 turns Windows paths into WSL paths and records its pid."""
import json
import os
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

from practorum import automations, chat, runsecrets, track_mcp, wsl
from practorum.chat import ChatStore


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

    def test_a_chat_keeps_the_windows_path_the_app_reads_and_works_in_the_wsl_one(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {wsl.MARK: "1", "WSL_DISTRO_NAME": "Ubuntu"}):
            store = ChatStore(d)
            for linux, win in (("/mnt/c/work/app", "\\\\?\\C:\\work\\app"), ("/home/me/app", "\\\\?\\UNC\\wsl.localhost\\Ubuntu\\home\\me\\app")):
                cid = store.new("fake", cwd=linux)
                store.set_meta(cid, title="x")
                self.assertEqual(store.meta(cid)["cwd"], linux)
                self.assertEqual(next(m for m in store.list() if m["id"] == cid)["cwd"], win)
        with mock.patch.dict(os.environ):
            os.environ.pop(wsl.MARK, None)
            self.assertEqual(wsl.from_wsl("/mnt/c/x"), "/mnt/c/x", "no Windows app: paths stay")

    def test_a_chats_lock_is_a_file_the_windows_app_sees(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {wsl.MARK: "1"}):
            store = ChatStore(d)
            cid = store.new("fake")
            lock = Path(d) / cid / "meta.lock"
            add = lambda i: [store.set_meta(cid, **{f"k{i}_{j}": j}) for j in range(20)]
            threads = [threading.Thread(target=add, args=(i,)) for i in range(5)]
            [t.start() for t in threads]
            [t.join() for t in threads]
            self.assertEqual(sum(k.startswith("k") for k in store.meta(cid)), 100, "no change is lost")
            self.assertFalse(lock.exists())
            lock.write_text("")   # its holder crashed
            with mock.patch.object(chat, "LOCK_WAIT", 0.05):
                store.set_meta(cid, title="after")
            self.assertEqual(store.meta(cid)["title"], "after")
            with self.assertRaises(FileNotFoundError):
                store.set_meta("none", title="x")

    def test_a_tracks_run_is_alive_by_its_linux_pid(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "run.pid"
            p.write_text("999999")
            (Path(d) / "run.pid.wsl").write_text(str(os.getpid()))
            ps = mock.Mock(stdout="python3 -m practorum.cli run")
            with mock.patch.object(track_mcp.subprocess, "run", return_value=ps) as run:
                self.assertTrue(track_mcp._alive(p))
                self.assertEqual(run.call_args.args[0][2], str(os.getpid()))
                (Path(d) / "run.pid.wsl").unlink()
                self.assertFalse(track_mcp._alive(p))

    def test_background_jobs_and_run_secrets_know_the_windows_app(self):
        with mock.patch.dict(os.environ, {wsl.MARK: "1"}):
            self.assertEqual(automations._job_env("/e")[wsl.MARK], "1")
            self.assertIn(f"{wsl.MARK}=1 PYTHONPATH=/e ", automations._block("n", ["x"], "/e"))
        with mock.patch.dict(os.environ):
            os.environ.pop(wsl.MARK, None)
            self.assertNotIn(wsl.MARK, automations._job_env("/e"))
            self.assertNotIn(wsl.MARK, automations._block("n", ["x"], "/e"))
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PRACTORUM_STATE": d}), \
                mock.patch.object(runsecrets, "_GIVEN", {"KEY": "v4lue"}):
            (Path(d) / "run-secrets.json").write_text(json.dumps({"secrets": [
                {"name": "KEY", "kinds": ["build"], "repos": ["\\\\?\\C:\\work\\app"]}]}))
            self.assertEqual(runsecrets.env_for("build", "/mnt/c/work/app"), {"KEY": "v4lue"})
            self.assertEqual(runsecrets.env_for("build", "/mnt/c/work/other"), {})
            self.assertEqual(runsecrets.given(), {"PRACTORUM_RUN_SECRETS": '{"KEY": "v4lue"}'})

    def test_a_stopped_run_is_stopped_though_its_engine_recorded_an_interrupt(self):
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "sessions" / "o").mkdir(parents=True)
            (Path(d) / "sessions" / "o" / "records.jsonl").write_text('{"ts": "1", "event": "run_failed", "reason": "interrupted"}\n')
            self.assertEqual(track_mcp.run_state(d), "failed")
            (Path(d) / "run.stopped").write_text("1")
            self.assertEqual(track_mcp.run_state(d), "stopped")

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
