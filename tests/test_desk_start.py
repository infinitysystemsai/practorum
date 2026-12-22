"""The helper that starts a program a run built (practorum/desk_start.py): its sandbox, its mark, its environment, its end.

The real ones (macOS) are programs without a window; the windows are asked in desktop/src-tauri/src/desk/mac/built/tests.rs.
"""
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from contextlib import suppress
from pathlib import Path
from unittest import mock

from practorum import desk_start, procs, sandbox

ROOT = Path(__file__).resolve().parents[1]
HELPER = [sys.executable, "-I", "-B", str(ROOT / "practorum" / "desk_start.py")]


def tearDownModule():
    # the watcher that spawn() started in this process lives until the pipe closes; end and reap it so none is left at exit
    for w in procs._watch:
        with suppress(OSError):
            os.close(w)
    procs._watch.clear()
    for p in procs._watcher:
        try:
            p.wait(procs.WATCH_GRACE + 2)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
    procs._watcher.clear()


class MarkTest(unittest.TestCase):
    def test_the_jobs_name_refused_and_the_other_one_allowed_is_ours_and_nothing_else_is(self):
        def said(job, other, lives=True):
            answers = dict(zip(sandbox.mark_names("a-1"), (job, other)))
            with mock.patch.object(desk_start, "_refused", lambda pid, name: answers[name]), mock.patch.object(desk_start, "_lives", lambda pid: lives):
                return desk_start.marked(7, "a-1")
        self.assertIs(said(1, 0), True)
        self.assertIs(said(1, 1), False)   # another sandbox, that refuses all it does not know
        self.assertIs(said(0, 0), False)
        self.assertIs(said(0, 1), False)
        for error in ((-1, 0), (1, -1), (-1, -1)):
            self.assertIs(said(*error), False)
        self.assertIsNone(said(1, 1, lives=False))   # the system says so of a process that is gone


class Table:
    """Processes made up: pid -> whether it is ours. `born` is called before each list is read."""
    def __init__(self, ours, others=(1, 2), stays=(), born=lambda t: None, respawn=False):
        self.respawn = respawn
        self.now = {**{p: True for p in ours}, **{p: False for p in others}}
        self.stays, self.born, self.killed, self.stopped = set(stays), born, [], set()

    def pids(self):
        self.born(self)
        return list(self.now)

    def look(self, pid, mark):
        return self.now.get(pid)

    def kill(self, pid, sig):
        if self.now.get(pid) is False:
            raise AssertionError("somebody else's process")
        if pid not in self.now:
            raise ProcessLookupError
        if sig == signal.SIGSTOP:
            return self.stopped.add(pid)
        assert sig == signal.SIGKILL
        self.killed.append(pid)
        if self.respawn and pid in self.now and set(p for p, ours in self.now.items() if ours) - self.stopped:
            self.now[max(self.now) + 1] = True   # another that still runs starts one in its place
        if pid not in self.stays:
            del self.now[pid]

    def end(self, limit=5.0):
        with mock.patch.object(desk_start, "marked", self.look), mock.patch.object(desk_start, "pids", self.pids), mock.patch.object(os, "kill", self.kill):
            return desk_start.end("a-1", limit=limit)


class EndTest(unittest.TestCase):
    def test_every_process_with_the_mark_ends_and_no_other(self):
        t = Table([10, 11, 12, 13])   # a child, one in a session of its own, an orphan, one that answers for itself: only the mark counts
        self.assertEqual(t.end(), [])
        self.assertEqual(sorted(t.killed), [10, 11, 12, 13])
        self.assertEqual(list(t.now), [1, 2])

    def test_one_born_while_they_end_ends_too(self):
        births = iter([None, 20, 21, None, 22])   # the last one after a round that found nothing
        t = Table([10], born=lambda t: (lambda p: p and t.now.update({p: True}))(next(births, None)))
        self.assertEqual(t.end(), [])
        self.assertEqual(sorted(t.killed), [10, 20, 21, 22])

    def test_a_new_one_gone_before_it_was_asked_may_have_left_another(self):
        n = iter(range(100, 200))

        def born(t):   # each starts the next and ends; the first three are too fast to be asked
            p = next(n)
            t.now = {k: v for k, v in t.now.items() if v is not None}
            t.now[p] = None if p < 103 else True if p == 103 else False
        t = Table([], born=born)
        self.assertEqual(t.end(), [])
        self.assertEqual(t.killed, [103])

    def test_what_cannot_be_ended_is_named_after_the_limit(self):
        t = Table([10, 11], stays=[11])
        began = time.monotonic()
        self.assertEqual(t.end(limit=0.3), [11])
        self.assertLess(time.monotonic() - began, 2)


    def test_those_that_replace_each_other_stand_still_before_the_first_one_ends(self):
        t = Table([10, 11, 12], respawn=True)
        self.assertEqual(t.end(), [])
        self.assertEqual(sorted(t.killed), [10, 11, 12])

    def test_when_it_is_not_sure_that_all_are_gone_it_does_not_say_so(self):
        n = iter(range(100, 10 ** 9))

        def born(t):   # one after the other, each gone before it could be asked
            t.now = {k: v for k, v in t.now.items() if v is not None}
            t.now[next(n)] = None
        self.assertIsNone(Table([10], born=born).end(limit=0.2))


class HiddenTest(unittest.TestCase):
    def test_a_run_that_hides_a_secret_or_does_not_say_so_gets_no_start(self):
        for given, why in ((["--hidden", "yes"], "hides a secret"), ([], "not known"), (["--hidden", ""], "not known"), (["--hidden", "NO"], "not known")):
            r = subprocess.run([*HELPER, "--worktree", "/", "--folder", "/", "--mark", "a-1", *given, "--", "/usr/bin/true"],
                               stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=20)
            said = json.loads(r.stdout)
            self.assertIn(why, said["error"], given)
            self.assertNotIn("pid", said)


class EnvTest(unittest.TestCase):
    def test_a_program_gets_the_ports_and_nothing_of_the_engine_or_the_users_secrets(self):
        with mock.patch.dict(os.environ, {"PATH": "/usr/bin", "HOME": "/h", "LC_ALL": "C", "HTTPS_PROXY": "http://p:1", "PRACTORUM_STATE": "/s",
                                          "PRACTORUM_PROVIDERS_FD": "3", "SOME_TOKEN": "t", "OWN_KEY": "k", "PYTHONPATH": "/x", "DYLD_INSERT_LIBRARIES": "/x",
                                          "PRACTORUM_PORT_OLD": "1", "CFFIXED_USER_HOME": "/other"}, clear=True):
            self.assertEqual(desk_start.env_for({"PRACTORUM_PORT_WEB": 4100}),
                             {"PATH": "/usr/bin", "HOME": "/h", "LC_ALL": "C", "HTTPS_PROXY": "http://p:1", "PRACTORUM_PORT_WEB": "4100",
                              "ELECTRON_DISABLE_SANDBOX": "1"})

    def test_a_proxy_that_carries_a_user_is_not_passed_on(self):
        with mock.patch.dict(os.environ, {"HTTP_PROXY": "http://u:secret@p:1", "https_proxy": "u@p:1", "ALL_PROXY": "http://p:1/a@b",
                                          "NO_PROXY": "localhost"}, clear=True):
            env = desk_start.env_for({})
        self.assertEqual({k: v for k, v in env.items() if k.upper().endswith("_PROXY")}, {"ALL_PROXY": "http://p:1/a@b", "NO_PROXY": "localhost"})

    def test_a_venvs_python_started_by_its_real_path_is_told_the_link_and_nothing_else_is(self):
        with mock.patch.dict(os.environ, {"PATH": "/usr/bin", "PYTHONEXECUTABLE": "/other"}, clear=True):
            self.assertNotIn("PYTHONEXECUTABLE", desk_start.env_for({}))
            self.assertEqual(desk_start.env_for({}, executable="/wt/venv/bin/python")["PYTHONEXECUTABLE"], "/wt/venv/bin/python")

    def test_a_port_is_a_name_of_a_service_and_a_number(self):
        self.assertEqual(desk_start.port("PRACTORUM_PORT_WEB=4100"), ("PRACTORUM_PORT_WEB", 4100))
        for bad in ("PATH=1", "PRACTORUM_PORT_WEB=", "PRACTORUM_PORT_WEB=0", "PRACTORUM_PORT_WEB=65536", "PRACTORUM_PORT_WEB=*", "PRACTORUM_PORT_web=1", "PRACTORUM_PORT_A=1\n"):
            with self.assertRaises(ValueError, msg=bad):
                desk_start.port(bad)


# starts itself again in each way a program can leave the one that started it; each copy writes its pid and waits
FAMILY = """import ctypes, os, sys, time
here, way = sys.argv[1:3]
def note(name):
    open(os.path.join(here, name + ".tmp"), "w").write(str(os.getpid()))
    os.rename(os.path.join(here, name + ".tmp"), os.path.join(here, name + ".pid"))
def start(name, disclaim=False):
    argv = [sys.executable, __file__, here, name]
    if not disclaim:
        return os.posix_spawn(argv[0], argv, os.environ)
    c, attr, pid = ctypes.CDLL(None), ctypes.c_void_p(), ctypes.c_int()
    c.posix_spawnattr_init(ctypes.byref(attr))
    c.responsibility_spawnattrs_setdisclaim(ctypes.byref(attr), 1)
    c.posix_spawn(ctypes.byref(pid), argv[0].encode(), None, ctypes.byref(attr), (ctypes.c_char_p * 5)(*map(str.encode, argv), None),
                  (ctypes.c_char_p * (len(os.environb) + 1))(*[k + b"=" + v for k, v in os.environb.items()], None))
if way == "main":
    start("child")
    start("own", disclaim=True)
    if not os.fork():
        os.setsid()
        if not os.fork():
            start("session")
        os._exit(0)
note(way)
print("here is", way, flush=True)
time.sleep(60)
"""


@unittest.skipUnless(sys.platform == "darwin", "the sandbox of macOS")
class RealTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.wt = self.tmp / "wt"
        self.wt.mkdir()
        self.mark = f"t{os.getpid()}-{len(self.id())}-{time.monotonic_ns()}"
        self.log = self.tmp / "out.log"
        self.env = {**os.environ, "PRACTORUM_STATE": str(self.tmp / "state"), "SOME_TOKEN": "not-for-it"}
        self.addCleanup(desk_start.end, self.mark)

    def start(self, *program, more=()):
        with self.log.open("ab") as log:
            p = subprocess.Popen([*HELPER, "--worktree", self.wt, "--folder", self.wt, "--mark", self.mark, "--hidden", "no", *more, "--", *program],
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True, env=self.env, start_new_session=True)
        self.addCleanup(lambda: (p.kill(), p.wait(), p.stdin.close(), p.stdout.close()))
        return p, json.loads(p.stdout.readline())

    def family(self):
        (self.wt / "family.py").write_text(FAMILY)
        p, said = self.start(sys.executable, str(self.wt / "family.py"), str(self.wt), "main")
        self.assertIn("pid", said, self.log.read_text())
        names = ("main", "child", "own", "session")
        end = time.monotonic() + 10
        while not all((self.wt / f"{n}.pid").exists() for n in names):
            self.assertLess(time.monotonic(), end, self.log.read_text())
            time.sleep(0.05)
        pids = {n: int((self.wt / f"{n}.pid").read_text()) for n in names}
        self.assertEqual(pids["main"], said["pid"])
        self.assertEqual(said["started"], desk_start.desk_job.proc_started(said["pid"]))
        for n, pid in pids.items():
            self.assertIs(desk_start.marked(pid, self.mark), True, n)
            self.assertIs(desk_start.marked(pid, self.mark + "0"), False, n)   # another job's
        return p, pids

    def gone(self, pids, seconds):
        end = time.monotonic() + seconds
        while left := [n for n, p in pids.items() if desk_start.marked(p, self.mark)]:
            self.assertLess(time.monotonic(), end, left)
            time.sleep(0.02)

    def test_all_it_started_has_the_mark_and_ends_when_the_app_lets_go(self):
        p, pids = self.family()
        p.stdin.close()
        self.gone(pids, 2)
        self.assertEqual(json.loads(p.stdout.readline()), {"left": {self.mark: []}})
        self.assertEqual(p.wait(5), 0)
        self.assertIn("here is main", self.log.read_text())

    def test_a_stop_of_the_helper_ends_them_and_one_that_was_killed_is_cleaned_up_after(self):
        p, pids = self.family()
        p.send_signal(signal.SIGTERM)
        self.gone(pids, 2)
        p.wait(5)
        for f in self.wt.glob("*.pid"):
            f.unlink()
        p, pids = self.family()
        p.kill()
        p.wait()
        r = subprocess.run([*HELPER, "--end", self.mark, "t-none"], capture_output=True, text=True, env=self.env, timeout=20)
        self.assertEqual(json.loads(r.stdout), {"left": {self.mark: [], "t-none": []}}, r.stderr)
        self.gone(pids, 0)

    def test_the_program_writes_only_in_its_worktree_and_cannot_end_the_helper(self):
        outside = self.tmp / "wt-2"
        outside.mkdir()
        self.env["PRACTORUM_STATE"] = str(self.tmp / "state")
        script = self.wt / "a.py"
        script.write_text("import json, os, signal, sys, time\n"
                          "out = {'cwd': os.getcwd(), 'env': sorted(os.environ)}\n"
                          "try:\n    os.kill(os.getppid(), signal.SIGKILL); out['kill'] = 'done'\n"
                          "except OSError as e:\n    out['kill'] = e.errno\n"
                          "open('said.tmp', 'w').write(json.dumps(out)); os.rename('said.tmp', 'said.json'); time.sleep(60)\n")
        p, said = self.start(sys.executable, str(script), more=("--port", "PRACTORUM_PORT_WEB=4100"))
        self.assertIn("pid", said)
        end = time.monotonic() + 10
        while not (self.wt / "said.json").exists():
            self.assertLess(time.monotonic(), end, self.log.read_text())
            time.sleep(0.05)
        out = json.loads((self.wt / "said.json").read_text())
        self.assertEqual((out["cwd"], out["kill"]), (str(self.wt), 1))   # EPERM
        self.assertIn("PRACTORUM_PORT_WEB", out["env"])
        self.assertEqual([n for n in out["env"] if n in ("SOME_TOKEN", "PRACTORUM_STATE", "PYTHONPATH")], [])
        self.assertIsNone(p.poll())

    def test_what_does_not_start_says_why_and_leaves_nothing(self):
        p, said = self.start("/usr/bin/false")
        self.assertIn("ended at once, with code 1", said["error"])
        self.assertEqual(p.wait(10), 0)
        (self.wt / "link").symlink_to(self.tmp)
        for folder in (self.tmp, self.wt / "link"):
            r = subprocess.run([*HELPER, "--worktree", self.wt, "--folder", folder, "--mark", self.mark, "--hidden", "no", "--", "/usr/bin/true"],
                               stdin=subprocess.DEVNULL, capture_output=True, text=True, env=self.env, timeout=20)
            self.assertIn("not in the worktree", json.loads(r.stdout)["error"])

    def test_it_keeps_its_data_in_the_folder_it_was_given(self):
        home = self.tmp / "home"
        home.mkdir()
        ask = ("import ctypes, os, time\nc = ctypes.CDLL('/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation')\n"
               "c.CFCopyHomeDirectoryURL.restype = ctypes.c_void_p\nb = ctypes.create_string_buffer(1024)\n"
               "c.CFURLGetFileSystemRepresentation(ctypes.c_void_p(c.CFCopyHomeDirectoryURL()), 1, b, 1024)\n"
               "open(os.path.join(b.value.decode(), 'data'), 'w').write(b.value.decode())\n"
               "try:\n    os.rename(b.value, b.value + b'2')\nexcept OSError:\n    print('stays', flush=True)\ntime.sleep(60)\n")
        (self.wt / "a.py").write_text(ask)
        p, said = self.start(sys.executable, str(self.wt / "a.py"), more=("--home", str(home)))
        self.assertIn("pid", said)
        end = time.monotonic() + 10
        while "stays" not in (got := self.log.read_text()):
            self.assertLess(time.monotonic(), end, got)
            time.sleep(0.05)
        self.assertEqual((home / "data").read_text(), str(home))

    def test_it_writes_nowhere_else_and_takes_on_no_other_sandbox(self):
        place = Path.home() / "Library" / "Application Support" / f"practorum-test-{self.mark}"
        self.addCleanup(shutil.rmtree, place, True)
        p, said = self.start("/bin/sh", "-c", f"mkdir '{place}'; /usr/bin/sandbox-exec -p '(version 1)(allow default)' /bin/echo another; echo; sleep 60")
        self.assertIn("pid", said)
        end = time.monotonic() + 10
        while (got := self.log.read_text()).count("not permitted") < 2 and time.monotonic() < end:
            time.sleep(0.05)
        self.assertEqual((got.count("not permitted"), "another" in got, place.exists()), (2, False, False), got)

    def test_it_cannot_read_the_users_real_library_nor_another_apps_cache_but_reads_its_own_home(self):
        lib = Path.home() / "Library"
        secret = lib / "Application Support" / f"practorum-test-{self.mark}"   # stands for another app's data
        cache = lib / "Caches" / f"practorum-test-{self.mark}"   # another app's cache: a browser's, say
        self.addCleanup(secret.unlink, True)
        self.addCleanup(cache.unlink, True)
        secret.write_text("another app's data")
        cache.write_text("a cache")
        mine = self.tmp / "home"   # its own data folder, given as --home
        (mine / "Library" / "Application Support").mkdir(parents=True)
        (mine / "Library" / "Application Support" / "mine").write_text("its own data")
        (self.wt / "read.py").write_text(
            "import json, os, sys, time\n"
            "def rd(p):\n    try:\n        return open(p).read()\n    except OSError as e:\n        return f'error {e.errno}'\n"
            "out = {'users': rd(sys.argv[1]), 'caches': rd(sys.argv[2]), 'own': rd(sys.argv[3])}\n"
            "open('said.tmp', 'w').write(json.dumps(out)); os.rename('said.tmp', 'said.json'); time.sleep(60)\n")
        p, said = self.start(sys.executable, str(self.wt / "read.py"), str(secret), str(cache),
                             str(mine / "Library/Application Support/mine"), more=("--home", str(mine)))
        self.assertIn("pid", said)
        end = time.monotonic() + 10
        while not (self.wt / "said.json").exists():
            self.assertLess(time.monotonic(), end, self.log.read_text())
            time.sleep(0.05)
        out = json.loads((self.wt / "said.json").read_text())
        self.assertTrue(out["users"].startswith("error"), out)   # the user's real ~/Library is denied
        self.assertTrue(out["caches"].startswith("error"), out)  # so is every cache there: its own go to its own home
        self.assertEqual(out["own"], "its own data")             # and its own data folder
        self.assertIsNone(p.poll())

    def test_without_the_answer_of_the_system_nothing_starts(self):
        for broken in ({"_refused": mock.Mock(side_effect=AttributeError("no such call"))}, {"_refused": lambda pid, name: 0}, {"_refused": lambda pid, name: 1}):
            with mock.patch.multiple(desk_start, START=0.5, **broken), mock.patch.object(procs, "spawn", wraps=procs.spawn) as spawn:
                with self.assertRaisesRegex(RuntimeError, "does not tell Practorum which windows"):
                    desk_start.reads_marks(self.mark, str(self.wt))
            for c in spawn.mock_calls:
                self.assertIn("/bin/cat", c.args[0] if c.args else ["/bin/cat"])


if __name__ == "__main__":
    unittest.main()
