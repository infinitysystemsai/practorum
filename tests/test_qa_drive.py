import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import procs, qa, qa_drive, runsecrets, sandbox
from tests import private_state as setUpModule   # noqa: F401  never the real state folder

JPEG = b"\xff\xd8\xff\xe0" + b"frame" * 10
PNG = b"\x89PNG\r\n\x1a\n" + b"x" * 20


FAKE_CHROME = r"""#!{python}
# a browser on its DevTools pipe: reads NUL-ended commands on fd 3, answers on fd 4 (an event first, as Chrome sends them)
import base64, json, os, sys
prof = next(a.split("=", 1)[1] for a in sys.argv if a.startswith("--user-data-dir="))
os.makedirs(prof, exist_ok=True)
log = open(os.path.join(prof, "calls.jsonl"), "a", buffering=1)
log.write(json.dumps({{"argv": sys.argv[1:], "pid": os.getpid()}}) + "\n")
buf = b""
while True:
    got = os.read(3, 65536)
    if not got:
        break
    buf += got
    while b"\0" in buf:
        raw, buf = buf.split(b"\0", 1)
        msg = json.loads(raw)
        m, p = msg["method"], msg.get("params") or {{}}
        log.write(json.dumps({{"method": m, "params": p, "session": msg.get("sessionId")}}) + "\n")
        if m == "Target.getTargets":
            r = {{"targetInfos": [{{"targetId": "T1", "type": "page"}}]}}
        elif m == "Target.attachToTarget":
            r = {{"sessionId": "S1"}}
        elif m == "Page.captureScreenshot":
            r = {{"data": base64.b64encode({jpeg!r} if p.get("format") == "jpeg" else {png!r}).decode()}}
        elif m == "Runtime.evaluate":
            r = {{"result": {{"value": "nope" not in p["expression"]}}}}
        else:
            r = {{}}
        for out in ({{"method": "Page.loadEventFired", "params": {{}}}}, {{"id": msg["id"], "result": r}}):
            os.write(4, json.dumps(out).encode() + b"\0")
"""


def private_rec() -> Path:
    rec = Path(tempfile.mkdtemp(prefix="qa-rec-")).resolve() / "rec"   # resolved: the sandbox allows sockets by real path
    rec.mkdir(mode=0o700)
    return rec


def gone(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return False
    except ProcessLookupError:
        return True


def wait_gone(test, pid: int) -> None:
    end = time.monotonic() + 10
    while not gone(pid) and time.monotonic() < end:
        time.sleep(0.05)
    test.assertTrue(gone(pid), f"process {pid} still runs")


def browsers(rec: Path) -> list[int]:
    """The host's process ids of the pass's browser: bwrap gives the sandbox process numbers of its own."""
    out = subprocess.run(["pgrep", "-f", f"user-data-dir={rec / 'profile'}"], capture_output=True, text=True).stdout
    return [int(p) for p in out.split()]


class QaDriveTest(unittest.TestCase):
    """The driver's commands through the broker (in the sandbox, as in a QA pass) to a fake browser on its pipe."""

    def setUp(self):
        self.rec = private_rec()
        self.fake = self.rec.parent / "chrome.py"
        self.fake.write_text(FAKE_CHROME.format(python=sys.executable, jpeg=JPEG, png=PNG))
        self.fake.chmod(0o755)
        cm = qa_drive.broker(self.rec, str(self.fake), [self.rec.parent])
        cm.__enter__()
        self.addCleanup(cm.__exit__, None, None, None)
        self.assertEqual(qa_drive.start(self.rec), "started")
        p = mock.patch.object(qa_drive, "FILM_FOR", 0.3)
        p.start()
        self.addCleanup(p.stop)

    def log(self) -> list[dict]:
        return [json.loads(line) for line in (self.rec / "profile" / "calls.jsonl").read_text().splitlines()]

    def calls(self) -> list[tuple]:
        return [(c["method"], c["params"]) for c in self.log() if "method" in c and not c["method"].startswith("Target.")]

    def test_each_command_drives_the_page_and_films_it_and_a_step_marks_its_moment(self):
        self.assertEqual(qa_drive.act(self.rec, "open", ["http://127.0.0.1:3000/"]), "done")
        self.assertEqual(qa_drive.act(self.rec, "type", ["#q", "hello", "world"]), "done")
        self.assertEqual(qa_drive.act(self.rec, "click", ["button.go"]), "done")
        qa_drive.act(self.rec, "key", ["Enter"])
        self.assertEqual(qa_drive.act(self.rec, "step", ["1"]), "step 1 marked")
        calls = self.calls()
        methods = [m for m, _ in calls]
        self.assertEqual(methods[0], "Page.navigate")
        self.assertEqual(calls[0][1], {"url": "http://127.0.0.1:3000/"})
        self.assertIn("hello world", next(p["expression"] for m, p in calls if m == "Runtime.evaluate"))
        self.assertIn(("Input.dispatchKeyEvent", {"type": "keyDown", "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "text": "\r"}), calls)
        # page commands go to the attached page, and each command's session is let go again
        log = [c for c in self.log() if "method" in c]
        self.assertTrue(all(c["session"] == "S1" for c in log if not c["method"].startswith("Target.")))
        self.assertEqual(sum(c["method"] == "Target.attachToTarget" for c in log), sum(c["method"] == "Target.detachFromTarget" for c in log))
        frames = sorted((self.rec / "frames").glob("*.jpg"))
        self.assertGreaterEqual(len(frames), 4, "each command films a moment")
        self.assertEqual(frames[0].read_bytes(), JPEG)
        self.assertEqual((self.rec / "shots" / "01.png").read_bytes(), PNG)
        moment = json.loads((self.rec / "moments.jsonl").read_text())
        self.assertEqual(moment["step"], 1)
        self.assertGreaterEqual(moment["at"], int(frames[-1].stem) - 5)

    def test_bad_commands_are_refused_and_nothing_is_driven(self):
        for cmd, args, why in [("open", ["javascript:alert(1)"], "http"), ("click", ["#nope"], "nothing matches"), ("step", ["0"], "1 to 99"),
                               ("key", ["F13"], "key:"), ("fly", [], "unknown")]:
            with self.subTest(cmd=cmd), self.assertRaises(RuntimeError) as e:
                qa_drive.act(self.rec, cmd, args)
            self.assertIn(why, str(e.exception))
        self.assertNotIn("Page.navigate", [m for m, _ in self.calls()])

    def test_the_browser_opens_no_port_and_a_second_start_and_stop_end_it(self):
        first = self.log()[0]
        self.assertIn("--remote-debugging-pipe", first["argv"])
        self.assertFalse([a for a in first["argv"] if a.startswith(("--remote-debugging-port", "--remote-debugging-address"))])
        before = browsers(self.rec)
        self.assertTrue(before)
        self.assertEqual(qa_drive.start(self.rec), "started")   # a second start ends the first browser
        for pid in before:
            wait_gone(self, pid)
        second = [c for c in self.log() if "pid" in c][-1]["pid"]
        self.assertNotEqual(second, first["pid"])
        after = browsers(self.rec)
        self.assertTrue(after)
        self.assertEqual(qa_drive.stop(self.rec), "stopped")
        for pid in after:
            wait_gone(self, pid)
        self.assertFalse((self.rec / "session.json").exists())
        self.assertEqual(qa_drive.stop(self.rec), "not running")
        with self.assertRaisesRegex(RuntimeError, "run `start` first"):
            qa_drive.act(self.rec, "click", ["a"])
        # a session file naming another process (the tester can write it) stops nothing
        other = subprocess.Popen(["sleep", "30"], start_new_session=True)
        self.addCleanup(lambda: (other.kill(), other.wait()))
        (self.rec / "session.json").write_text(json.dumps({"port": 1, "pid": other.pid, "t0": 0}))
        qa_drive.stop(self.rec)
        self.assertIsNone(other.poll(), "a process that is not the recorder's browser keeps running")

    def test_a_recording_folder_others_may_enter_is_refused(self):
        self.rec.chmod(0o755)
        self.addCleanup(self.rec.chmod, 0o700)
        with self.assertRaisesRegex(RuntimeError, "private folder"):
            qa_drive.act(self.rec, "click", ["a"])
        self.assertEqual(qa_drive.stop(self.rec), "not running")
        link = self.rec.parent / "link"
        link.symlink_to(self.rec)
        self.rec.chmod(0o700)
        with self.assertRaisesRegex(RuntimeError, "private folder"):   # a link in place of the folder: refused too
            qa_drive.act(link, "click", ["a"])
        # nor does the broker listen in such a folder
        shared = self.rec.parent / "shared"
        shared.mkdir(mode=0o755)
        shared.chmod(0o755)
        with self.assertRaisesRegex(RuntimeError, "did not start.*private folder"):
            with qa_drive.broker(shared, str(self.fake), [self.rec.parent]):
                pass
        self.assertFalse((shared / qa_drive.SOCK).exists())
        self.assertEqual(stat.S_IMODE((self.rec / qa_drive.SOCK).stat().st_mode) & 0o077, 0, "the socket is the user's only")


class BrokerStartTest(unittest.TestCase):
    def test_the_broker_starts_the_browser_the_link_named_when_the_pass_began(self):
        rec = private_rec()
        fake, swapped = rec.parent / "chrome.py", rec.parent / "swapped"
        fake.write_text(FAKE_CHROME.format(python=sys.executable, jpeg=JPEG, png=PNG))
        other = rec.parent / "other.sh"
        other.write_text(f"#!/bin/sh\ntouch '{swapped}'\n")
        for f in (fake, other):
            f.chmod(0o755)
        link = rec.parent / "chrome"
        link.symlink_to(fake)
        with qa_drive.broker(rec, str(link), [rec.parent]):
            link.unlink()   # a build swaps the link it may write once the pass has checked it
            link.symlink_to(other)
            self.assertEqual(qa_drive.start(rec), "started")
            self.assertEqual(qa_drive.stop(rec), "stopped")
        self.assertFalse(swapped.exists(), "the swapped-in program never runs")
        self.assertTrue((rec / "profile" / "calls.jsonl").exists())

    def test_the_broker_refuses_to_start_over_something_at_its_socket_or_a_socket_path_too_long(self):
        mask = os.umask(0o022)
        os.umask(mask)
        self.addCleanup(os.umask, mask)   # serve sets the process's umask
        for kind in ("folder", "link"):
            with self.subTest(kind=kind):
                rec = private_rec()
                target = rec.parent / "target"
                target.mkdir()
                at = rec / qa_drive.SOCK
                at.mkdir() if kind == "folder" else at.symlink_to(target)
                with self.assertRaisesRegex(RuntimeError, "already at"):
                    qa_drive.serve(rec, "/x/chrome")
                with self.assertRaisesRegex(RuntimeError, "did not start.*already at"):
                    with qa_drive.broker(rec, "/x/chrome", [rec.parent]):
                        pass
                self.assertTrue(os.path.lexists(at) and target.is_dir() and not list(target.iterdir()))
        deep = private_rec().parent / ("d" * 100)
        deep.mkdir(mode=0o700)
        with self.assertRaisesRegex(RuntimeError, "longer than 103 bytes"):
            qa_drive.serve(deep, "/x/chrome")
        self.assertFalse(os.path.lexists(deep / qa_drive.SOCK))


def _real_browsers() -> list[str]:
    """Each kind of browser on this machine a QA pass may pick: an installed app and a headless shell."""
    with mock.patch.dict(os.environ, {"PRACTORUM_CHROME": ""}), mock.patch.object(qa_drive, "APPS", ()):
        shell = qa.find_browser()
    app = next((p for p in qa_drive.APPS if os.access(p, os.X_OK)), "")
    return list(dict.fromkeys(b for b in (app, shell) if b))


class BrowserChoiceTest(unittest.TestCase):
    def test_a_headless_shell_on_path_comes_before_an_installed_app_and_the_newest_of_playwrights_comes_last(self):
        home = Path(tempfile.mkdtemp(prefix="qa-home-"))
        shells = {}
        for n in ("1248", "1259", "beta"):
            d = home / "Library/Caches/ms-playwright" / f"chromium_headless_shell-{n}" / "chrome-headless-shell-mac-arm64"
            d.mkdir(parents=True)
            shells[n] = d / "chrome-headless-shell"
        on_path, chromium, app = home / "bin/chrome-headless-shell", home / "bin/chromium", home / "Chrome.app/Contents/MacOS/Chrome"
        for f in (*shells.values(), on_path, chromium, app):
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_text("#!/bin/sh\n")
            f.chmod(0o755)
        with mock.patch.dict(os.environ, {"PRACTORUM_CHROME": "", "HOME": str(home), "PATH": str(on_path.parent)}):
            with mock.patch.object(qa_drive, "APPS", (str(home / "none"), str(app))):
                self.assertEqual(qa.find_browser(), str(on_path), "a headless shell needs no LaunchServices")
                with mock.patch.dict(os.environ, {"PRACTORUM_CHROME": str(shells["1248"])}):
                    self.assertEqual(qa.find_browser(), str(shells["1248"]), "the named browser comes first")
                on_path.unlink()
                self.assertEqual(qa.find_browser(), str(app), "an installed app before another browser on PATH")
            with mock.patch.object(qa_drive, "APPS", ()):
                self.assertEqual(qa.find_browser(), str(chromium))
                chromium.unlink()
                self.assertEqual(qa.find_browser(), str(shells["1259"]))
                shutil.rmtree(home / "Library")
                self.assertEqual(qa.find_browser(), "")

    def test_only_an_installed_app_gets_launchservices_in_its_sandbox_never_a_look_alike(self):
        seen = []

        def wrap(argv, writable, launch=False):
            seen.append(launch)
            raise OSError("stop here")
        home = Path(tempfile.mkdtemp(prefix="qa-app-"))
        exe = home / "Some Browser.app/Contents/MacOS/Some Browser"
        exe.parent.mkdir(parents=True)
        exe.write_text("")
        link = home / "chrome-headless-shell"
        link.symlink_to(exe)
        with mock.patch.object(sandbox, "wrap", wrap):
            for apps in ((), (os.path.realpath(exe),)):
                with mock.patch.object(qa_drive, "APPS", apps):
                    for b in (str(exe), str(link), str(home / "other")):
                        with self.assertRaises(OSError):
                            with qa_drive.broker(private_rec(), b, []):
                                pass
        # a bundle a build could make (in a folder it may write) gets nothing; the installed one, also through a link, does
        self.assertEqual(seen, [False, False, False, True, True, False])


class RealBrowserTest(unittest.TestCase):
    @unittest.skipUnless(_real_browsers() and shutil.which("lsof"), "no Chrome or lsof on this machine")
    def test_each_real_browser_is_driven_over_its_pipe_in_the_sandbox_and_listens_on_no_port(self):
        for browser in _real_browsers():
            for hiding in ([], ["PAY_KEY"]):   # a run with a hidden secret has a temp folder of its own
                with self.subTest(browser=browser, hiding=hiding), mock.patch.object(runsecrets, "HIDING", hiding):
                    self._drive(browser)

    def _drive(self, browser: str):
        qa = sandbox.qa_root()   # where a pass keeps it: Chrome.app's profile lock needs the folders on the way
        qa.mkdir(mode=0o700, parents=True, exist_ok=True)
        rec = Path(tempfile.mkdtemp(prefix="", dir=qa)).resolve() / "rec"
        rec.mkdir(mode=0o700)
        page = rec.parent / "page.html"
        page.write_text('<input id="q"><button onclick="document.title = document.querySelector(\'#q\').value">go</button>')
        with mock.patch.object(qa_drive, "FILM_FOR", 0.3), qa_drive.broker(rec, browser, [rec.parent]):
            self.assertEqual(qa_drive.start(rec), "started")
            pids = subprocess.run(["pgrep", "-f", f"user-data-dir={rec / 'profile'}"], capture_output=True, text=True).stdout.split()
            self.assertTrue(pids)
            listening = subprocess.run(["lsof", "-a", "-nP", "-iTCP", "-sTCP:LISTEN", "-p", ",".join(pids)], capture_output=True, text=True).stdout
            self.assertEqual(listening, "", "the browser listens on no TCP port")
            for cmd, args in (("open", [page.as_uri()]), ("type", ["#q", "hi"]), ("click", ["button"]), ("step", ["1"])):
                self.assertIn(qa_drive.act(rec, cmd, args), ("done", "step 1 marked"))
            b = qa_drive._page(rec)
            try:
                self.assertEqual(b.call("Runtime.evaluate", expression="document.title", returnByValue=True)["result"]["value"], "hi")
            finally:
                b.close()
            self.assertEqual((rec / "shots" / "01.png").read_bytes()[:8], PNG[:8])
            self.assertTrue(list((rec / "frames").glob("*.jpg")))
            self.assertEqual(qa_drive.stop(rec), "stopped")
        for pid in pids:
            wait_gone(self, int(pid))


class QaVideoTest(unittest.TestCase):
    def test_the_report_gets_the_frames_with_their_times_and_each_step_its_moment(self):
        rec = Path(tempfile.mkdtemp(prefix="qa-video-"))
        (rec / "frames").mkdir()
        for ms in (0, 250, 500, 4000):
            (rec / "frames" / f"{ms:09d}.jpg").write_bytes(JPEG)
        (rec / "frames" / "000000900.jpg").write_bytes(b"not a jpeg")
        (rec / "moments.jsonl").write_text('{"step": 1, "at": 520}\n{"step": 2, "at": 4100}\nnot json\n')
        video = qa._video(rec)
        self.assertEqual(video["times"], [0, 250, 500, 4000])
        self.assertTrue(all(f.startswith("data:image/jpeg;base64,") for f in video["frames"]))
        self.assertEqual(video["moments"], {1: 520, 2: 4100})
        self.assertIsNone(qa._video(Path(tempfile.mkdtemp())))

    def test_links_the_tester_left_in_the_recording_are_not_followed(self):
        rec = Path(tempfile.mkdtemp(prefix="qa-video-"))
        outside = Path(tempfile.mkdtemp(prefix="qa-outside-"))
        (outside / "000000001.jpg").write_bytes(JPEG)
        (outside / "secret.txt").write_text('{"step": 1, "at": 5}\n')
        (rec / "frames").symlink_to(outside)
        self.assertIsNone(qa._video(rec))
        (rec / "frames").unlink()
        (rec / "frames").mkdir()
        (rec / "frames" / "000000001.jpg").symlink_to(outside / "000000001.jpg")
        (rec / "frames" / "000000002.jpg").write_bytes(JPEG)
        (rec / "moments.jsonl").symlink_to(outside / "secret.txt")
        video = qa._video(rec)
        self.assertEqual((video["times"], video["moments"]), ([2], {}))
        os.link(outside / "000000001.jpg", rec / "frames" / "000000003.jpg")   # a hard link: left out too
        self.assertEqual(qa._video(rec)["times"], [2])
        (rec / "shots").symlink_to(outside)
        (outside / "01.png").write_bytes(PNG)
        self.assertEqual(qa._shots(rec / "shots"), ([], {}))

    def test_a_long_recording_is_thinned_to_the_caps(self):
        rec = Path(tempfile.mkdtemp(prefix="qa-video-"))
        (rec / "frames").mkdir()
        for i in range(qa.FRAMES_MAX * 3):
            (rec / "frames" / f"{i * 100:09d}.jpg").write_bytes(JPEG)
        video = qa._video(rec)
        self.assertLessEqual(len(video["frames"]), qa.FRAMES_MAX)
        self.assertEqual((video["times"][0], video["times"] == sorted(video["times"])), (0, True))
        reads = []
        real = qa._read_plain
        with mock.patch.object(qa, "_read_plain", lambda fd, name, cap: reads.append(name) or real(fd, name, cap)):
            qa._video(rec)
        self.assertLessEqual(len([r for r in reads if r.endswith(".jpg")]), qa.FRAMES_MAX, "no more frames are read than are kept")
        with mock.patch.object(qa, "VIDEO_BYTES", len(JPEG) * 10):
            self.assertLessEqual(len(qa._video(rec)["frames"]), 10)

    @unittest.skipUnless(sys.platform == "darwin", "the browser's broker starts under sandbox-exec")
    def test_a_qa_pass_tells_the_tester_to_drive_the_recorded_browser(self):
        seen = {}

        class E:
            def _run(self, prompt, cwd, **kw):
                seen["prompt"] = prompt
                rec = Path(prompt.split('--rec "')[1].split('"')[0])
                (rec / "frames").mkdir(parents=True)
                (rec / "frames" / "000000100.jpg").write_bytes(JPEG)
                (rec / "shots").mkdir(exist_ok=True)
                (rec / "shots" / "01.png").write_bytes(PNG)
                (rec / "moments.jsonl").write_text('{"step": 1, "at": 120}\n')
                return '{"summary": "ok", "steps": [{"action": "open", "expected": "a", "observed": "a", "pass": true, "shot": 1}]}'

        with mock.patch.object(qa.sandbox, "kind", lambda: "sandbox-exec"):
            out = qa.check(E(), "t", "b", "diff --git a/x b/x\n", tempfile.mkdtemp(), browser="/x/chrome")
        self.assertIn("practorum.qa_drive", seen["prompt"])
        self.assertIn("step <n>", seen["prompt"])
        self.assertEqual(seen["prompt"].count("practorum.qa_drive"), 1, "the command is written once")
        self.assertEqual(out["steps"][0]["at"], 120)
        self.assertEqual(out["steps"][0]["shot"], 0)
        self.assertEqual(len(out["video"]["frames"]), 1)
        self.assertIn("video", out["recording"])


PROBE = r"""
import os, socket, sys
rec, out = sys.argv[1], []
for f in (lambda: os.listdir(rec), lambda: open(os.path.join(rec, "planted"), "w").close(),
          lambda: socket.socket(socket.AF_UNIX).connect(os.path.join(rec, "cdp.sock"))):
    try:
        f()
        out.append("yes")
    except OSError:
        out.append("no")
print(" ".join(out))
"""


class QaRecordingIsPrivateTest(unittest.TestCase):
    @unittest.skipUnless(sandbox.kind() == "sandbox-exec", "the sandbox-exec profile is what keeps it private")
    def test_no_other_sandboxed_command_may_read_write_or_reach_the_browser_of_a_pass(self):
        seen = {}
        other = Path(tempfile.mkdtemp(prefix="other-build-")).resolve()   # another run's worktree, under the temp folder too

        class E:
            def _run(self, prompt, cwd, writable, **kw):
                rec = prompt.split('--rec "')[1].split('"')[0]
                seen["rec"] = rec
                for who, folders in (("other", [other]), ("own", writable)):
                    seen[who] = subprocess.run(sandbox.wrap([sys.executable, "-I", "-c", PROBE, rec], folders), stdin=subprocess.DEVNULL,
                                               capture_output=True, text=True).stdout.split()
                return '{"summary": "s", "steps": []}'

        qa.check(E(), "t", "b", "diff --git a/x b/x\n", str(other), browser="/x/chrome")
        self.assertTrue(seen["rec"].startswith(os.path.realpath(sandbox.qa_root()) + "/"))
        self.assertEqual(seen["other"], ["no", "no", "no"], "list, write, connect to the broker")
        self.assertEqual(seen["own"], ["yes", "yes", "yes"])

    @unittest.skipUnless(sandbox.kind() == "sandbox-exec" and os.path.isdir("/Applications/Google Chrome.app"),
                         "needs sandbox-exec and Google Chrome.app")
    def test_a_sandbox_that_may_start_the_app_browser_still_cannot_start_an_app_with_open(self):
        tmp = Path(tempfile.mkdtemp(prefix="qa-open-")).resolve()
        prof = f"--user-data-dir={tmp / 'profile'}"
        argv = ["/usr/bin/open", "-n", "-g", "-j", "-a", "Google Chrome", "--args", "--headless=new", prof, "about:blank"]
        r = subprocess.run(sandbox.wrap(argv, [tmp], launch=True), stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
        time.sleep(3)   # an app open did start takes a moment to show
        pids = subprocess.run(["pgrep", "-f", prof], capture_output=True, text=True).stdout.split()
        for pid in pids:
            os.kill(int(pid), 9)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(pids, [], "open started Chrome from the sandbox")


class QaFallsBackWithoutItsBrowserTest(unittest.TestCase):
    @unittest.skipUnless(sandbox.kind(), "QA runs only in a sandbox")
    def test_a_broker_that_cannot_start_leaves_a_pass_without_a_browser_and_the_report_says_why(self):
        seen = {}

        class E:
            def _run(self, prompt, cwd, **kw):
                seen["prompt"] = prompt
                return '{"summary": "s", "steps": [{"action": "a", "expected": "e", "observed": "o", "pass": true}]}'

        long_state = Path(tempfile.mkdtemp(prefix="qa-state-")) / ("s" * 80)   # the socket's path would not fit
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(long_state)}):
            out = qa.check(E(), "t", "b", "diff --git a/x b/x\n", tempfile.mkdtemp(), browser="/x/chrome")
        self.assertIn(qa.NO_BROWSER, seen["prompt"])
        self.assertNotIn("practorum.qa_drive", seen["prompt"])
        self.assertTrue(out["ok"])
        self.assertRegex(out["recording"], r"^none: the recorded browser did not start: .*longer than 103 bytes")


class QaStopsItsBrowserTest(unittest.TestCase):
    @unittest.skipUnless(sandbox.kind(), "QA runs only in a sandbox")
    def test_the_broker_runs_for_the_pass_with_the_watcher_and_ends_also_when_the_tester_fails(self):
        seen = {}

        class E:
            def _run(self, prompt, cwd, **kw):
                rec = prompt.split('--rec "')[1].split('"')[0]
                seen["rec"] = rec
                seen["mode"] = stat.S_IMODE(os.lstat(rec).st_mode)
                seen["pids"] = [int(p) for p in subprocess.run(["pgrep", "-f", f"practorum.qa_drive --rec {rec} broker"],
                                                               capture_output=True, text=True).stdout.split()]
                raise TimeoutError("the tester ran out of time")

        tracked, untracked = [], []
        with mock.patch.object(procs, "track", tracked.append), \
                mock.patch.object(procs, "untrack", untracked.append), self.assertRaises(TimeoutError):
            qa.check(E(), "t", "b", "diff --git a/x b/x\n", tempfile.mkdtemp(), browser="/x/chrome")
        self.assertEqual(seen["mode"], 0o700)
        self.assertTrue(seen["pids"], "the broker runs while the tester does")
        self.assertEqual(tracked, seen["pids"][:1], "the watcher knows the broker's group: it ends it if the engine goes first")
        self.assertEqual(untracked, tracked)
        for pid in seen["pids"]:
            wait_gone(self, pid)
        self.assertFalse(os.path.exists(seen["rec"]))


if __name__ == "__main__":
    unittest.main()
