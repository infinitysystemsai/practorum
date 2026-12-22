"""The QA tester's recorded browser: a headless Chrome it drives step by step, filmed as it goes.

The tester (practorum/qa.py) runs, from its sandbox, in this order:

    python3 -m practorum.qa_drive --rec <dir> start
    python3 -m practorum.qa_drive --rec <dir> open <url>
    python3 -m practorum.qa_drive --rec <dir> click <css selector>
    python3 -m practorum.qa_drive --rec <dir> type <css selector> <text>
    python3 -m practorum.qa_drive --rec <dir> key <Enter|Tab|Escape|…>
    python3 -m practorum.qa_drive --rec <dir> wait <ms>
    python3 -m practorum.qa_drive --rec <dir> step <n>      # the moment step n ends: a screenshot <dir>/shots/NN.png
    python3 -m practorum.qa_drive --rec <dir> stop

Each command but stop films the page for a moment after it (JPEG frames in <dir>/frames, named by the milliseconds
since start), so the report has a video of what happened, with each step's moment in <dir>/moments.jsonl. Chrome
opens no DevTools port: a broker the QA pass starts (`serve`) holds its `--remote-debugging-pipe` and passes each
command's DevTools messages to it over a Unix socket in <dir>, a folder only this user may enter.
"""
from __future__ import annotations

import argparse
import base64
import fcntl
import json
import os
import selectors
import signal
import socket
import stat
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

FRAME_EVERY = 0.25    # seconds between frames while filming
FILM_FOR = 1.5        # seconds filmed after each command
FIND_FOR = 10.0   # seconds a click or type waits for its element: the page may still load
START_WAIT = 60   # seconds the browser gets to open its page: its first start on a busy machine is slow
WAIT_MAX = 10_000     # ms one wait may take
KEYS = {"Enter": 13, "Tab": 9, "Escape": 27, "Backspace": 8, "ArrowDown": 40, "ArrowUp": 38, "ArrowLeft": 37, "ArrowRight": 39, "Space": 32}


SOCK = "cdp.sock"   # the broker's socket, in the recording folder
MSG_MAX = 1 << 20   # bytes of one driver message to the broker
SOCK_MAX = 103      # bytes of a Unix socket's path (macOS: 104 with the closing NUL)


def _sock(rec: Path) -> str:
    """The broker's socket in `rec`, once `rec` is a plain folder of this user's that no other may enter (0700)."""
    try:
        st = os.lstat(rec)
    except OSError:
        raise RuntimeError("no recorded browser: the QA pass starts it") from None
    if not stat.S_ISDIR(st.st_mode) or st.st_uid != os.getuid() or st.st_mode & 0o077:
        raise RuntimeError(f"the recording folder {rec} is not a private folder of this user's (0700): refused")
    path = str(rec / SOCK)
    if len(os.fsencode(path)) > SOCK_MAX:   # a longer one would be cut short, or refused, by the system
        raise RuntimeError(f"the browser's socket path {path} is longer than {SOCK_MAX} bytes: use a shorter state folder")
    return path


class Browser:
    """The recorded browser, reached through the broker's socket: DevTools messages, each ended by a NUL, as on
    Chrome's own pipe. With `session` set, page commands go to that page."""

    def __init__(self, rec: Path, timeout: float = 10):
        path = _sock(rec)
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.s.settimeout(timeout)
        try:
            self.s.connect(path)
        except OSError:
            self.s.close()
            raise RuntimeError("no recorded browser: the QA pass starts it") from None
        self.chunks: list[bytes] = []
        self.next, self.session = 0, None

    def _recv(self) -> dict:
        while not (self.chunks and b"\0" in self.chunks[-1]):
            got = self.s.recv(1 << 20)
            if not got:
                raise RuntimeError("the recorded browser closed the connection")
            self.chunks.append(got)
        msg, rest = b"".join(self.chunks).split(b"\0", 1)
        self.chunks = [rest] if rest else []
        return json.loads(msg)

    def call(self, method: str, **params):
        """One DevTools command; its result (events that come first are skipped)."""
        self.next += 1
        want = self.next
        msg = {"id": want, "method": method, "params": params}
        if self.session and not method.startswith(("Target.", "Broker.")):
            msg["sessionId"] = self.session
        self.s.sendall(json.dumps(msg).encode() + b"\0")
        while True:
            got = self._recv()
            if got.get("id") == want:
                if "error" in got:
                    raise RuntimeError(f"{method}: {got['error'].get('message', 'failed')}")
                return got.get("result") or {}

    def close(self) -> None:
        try:
            if self.session:   # sessions live on the browser's one pipe: none is left behind
                self.call("Target.detachFromTarget", sessionId=self.session)
        except (OSError, RuntimeError, ValueError):
            pass
        try:
            self.s.close()
        except OSError:
            pass


def _session(rec: Path) -> dict:
    try:
        return json.loads((rec / "session.json").read_text())
    except (OSError, ValueError):
        raise RuntimeError("no recorded browser: run `start` first") from None


def _page(rec: Path) -> Browser:
    b = Browser(rec)
    try:
        pages = [t for t in b.call("Target.getTargets").get("targetInfos") or [] if t.get("type") == "page"]
        if not pages:
            raise RuntimeError("the recorded browser has no page")
        b.session = b.call("Target.attachToTarget", targetId=pages[0]["targetId"], flatten=True)["sessionId"]
    except BaseException:
        b.close()
        raise
    return b


def _ms(rec: Path) -> int:
    return int((time.time() - float(_session(rec)["t0"])) * 1000)


def _film(rec: Path, ws: Browser, seconds: float = FILM_FOR) -> None:
    frames = rec / "frames"
    frames.mkdir(exist_ok=True)
    end = time.monotonic() + seconds
    while True:
        try:
            data = ws.call("Page.captureScreenshot", format="jpeg", quality=55).get("data")
        except RuntimeError:   # between two pages (a navigation is committing): no frame this time
            data = None
        if data:
            (frames / f"{_ms(rec):09d}.jpg").write_bytes(base64.b64decode(data))
        if time.monotonic() >= end:
            return
        time.sleep(FRAME_EVERY)


def start(rec: Path) -> str:
    """(Re)start the browser the broker holds; filming time counts from now."""
    b = Browser(rec, timeout=START_WAIT)
    try:
        b.call("Broker.start")   # a second start ends the first browser
        end = time.monotonic() + START_WAIT
        try:
            while not any(t.get("type") == "page" for t in b.call("Target.getTargets").get("targetInfos") or []):
                if time.monotonic() > end:
                    raise RuntimeError("no page in time")
                time.sleep(0.1)
        except RuntimeError as e:
            raise RuntimeError(f"the browser did not start ({e})") from None
    finally:
        b.close()
    (rec / "session.json").write_text(json.dumps({"t0": time.time()}))
    return "started"


def stop(rec: Path) -> str:
    """Stop the browser the broker holds, and forget its session."""
    try:
        b = Browser(rec)
        try:
            hit = b.call("Broker.stop").get("stopped") is True
        finally:
            b.close()
    except (OSError, RuntimeError, ValueError):
        hit = False
    try:   # never through a link the tester left in place of the folder
        top = os.open(rec, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            os.unlink("session.json", dir_fd=top)
        finally:
            os.close(top)
    except OSError:
        pass
    return "stopped" if hit else "not running"


class _Broker:
    """Holds Chrome's DevTools pipe (fds 3 and 4 of the browser) and passes the driver's messages to it: each message
    gets an id of the broker's, and only its answer goes back, to the connection that sent it."""

    def __init__(self, rec: Path, chrome: str):
        self.rec, self.chrome = rec, chrome
        self.sel = selectors.DefaultSelector()
        self.proc: subprocess.Popen | None = None
        self.to = self.fr = -1
        self.parts: list[bytes] = []
        self.clients: dict[socket.socket, bytes] = {}
        self.pending: dict[int, tuple] = {}   # the broker's id: (connection, its own id)
        self.next = 0

    def launch(self) -> None:
        self.end()
        cmd_r, to = os.pipe()
        fr, out_w = os.pipe()
        self.err = tempfile.TemporaryFile()   # what it says before it dies: end() gives the last of it as the reason
        # copies above 4, so that putting them on 3 and 4 in the child never overwrites one with the other
        keep = [fcntl.fcntl(fd, fcntl.F_DUPFD_CLOEXEC, 10) for fd in (cmd_r, out_w)]
        try:
            self.proc = subprocess.Popen(
                [self.chrome, "--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check",
                 "--use-mock-keychain",   # the sandbox hides the Keychain: never ask it for Chrome's storage key
                 "--no-sandbox",   # Chrome's own sandbox cannot start inside Practorum's, which confines it instead
                 f"--user-data-dir={self.rec / 'profile'}", "--remote-debugging-pipe", "--window-size=1280,800", "about:blank"],
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=self.err,
                # Linux: its crash handler opens a database under the home folder, which the sandbox keeps read-only, and
                # Chrome aborts when the handler cannot start
                env={**os.environ, "XDG_CONFIG_HOME": str(self.rec / "profile"),
                     "BREAKPAD_DUMP_LOCATION": str(self.rec / "profile" / "Crash Reports")},
                close_fds=False,   # every other descriptor of the broker's is close-on-exec already
                preexec_fn=lambda: (os.dup2(keep[0], 3), os.dup2(keep[1], 4)))
        except BaseException:
            os.close(to)
            os.close(fr)
            raise
        finally:
            for fd in (cmd_r, out_w, *keep):
                os.close(fd)
        os.set_blocking(fr, False)   # an event the select gave for the browser before a restart reads nothing here
        self.to, self.fr, self.parts = to, fr, []
        self.sel.register(fr, selectors.EVENT_READ, "chrome")

    def end(self) -> bool:
        """End the browser, if one runs; the commands it had not answered fail."""
        if self.proc is None:
            return False
        self.sel.unregister(self.fr)
        os.close(self.fr)
        os.close(self.to)
        self.proc.terminate()
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
        why = f"the browser exited with {self.proc.returncode}"
        with self.err as f:
            f.seek(max(0, f.seek(0, os.SEEK_END) - 20_000))
            said = [x.strip() for x in f.read().decode("utf-8", "replace").splitlines() if x.strip()]
        said = [x for x in said if "FATAL" in x or "ERROR" in x] or said   # a crash ends in a stack trace, after its reason
        self.proc, self.to, self.fr = None, -1, -1
        waiting, self.pending = self.pending, {}
        for c, i in waiting.values():
            self.reply(c, i, error=": ".join([why, *said[-3:]]))
        return True

    def send(self, c: socket.socket, msg: dict) -> None:
        if c in self.clients:
            try:
                c.sendall(json.dumps(msg).encode() + b"\0")
            except OSError:
                self.drop(c)

    def reply(self, c: socket.socket, i, result: dict | None = None, error: str = "") -> None:
        self.send(c, {"id": i, "error": {"message": error}} if error else {"id": i, "result": result or {}})

    def drop(self, c: socket.socket) -> None:
        if self.clients.pop(c, None) is not None:
            self.sel.unregister(c)
            c.close()

    def handle(self, c: socket.socket, raw: bytes) -> None:
        try:
            msg = json.loads(raw)
            i, method = msg["id"], msg["method"]
        except (ValueError, TypeError, KeyError):
            return self.drop(c)
        if method == "Broker.start":
            try:
                self.launch()
            except OSError as e:
                return self.reply(c, i, error=f"the browser did not start: {e}")
            return self.reply(c, i)
        if method == "Broker.stop":
            return self.reply(c, i, {"stopped": self.end()})
        if self.proc is None:
            return self.reply(c, i, error="no recorded browser: run `start` first")
        self.next += 1
        self.pending[self.next] = (c, i)
        data = json.dumps({**msg, "id": self.next}).encode() + b"\0"
        try:
            while data:
                data = data[os.write(self.to, data):]
        except OSError:
            self.end()

    def from_client(self, c: socket.socket) -> None:
        try:
            got = c.recv(1 << 16)
        except OSError:
            got = b""
        if not got:
            return self.drop(c)
        *msgs, rest = (self.clients[c] + got).split(b"\0")
        if len(rest) > MSG_MAX:
            return self.drop(c)
        self.clients[c] = rest
        for raw in msgs:
            if c in self.clients:
                self.handle(c, raw)

    def from_chrome(self) -> None:
        try:
            got = os.read(self.fr, 1 << 20)
        except BlockingIOError:
            return
        except OSError:
            got = b""
        if not got:   # the browser exited
            self.end()
            return
        self.parts.append(got)
        if b"\0" not in got:
            return
        *msgs, rest = b"".join(self.parts).split(b"\0")
        self.parts = [rest]
        for raw in msgs:
            try:
                msg = json.loads(raw)
                to = self.pending.pop(msg.get("id"), None)   # events go nowhere: the driver waits only for answers
            except (ValueError, AttributeError, TypeError):
                continue
            if to:
                self.send(to[0], {**msg, "id": to[1]})

    def loop(self, srv: socket.socket) -> None:
        self.sel.register(srv, selectors.EVENT_READ, "listen")
        while True:
            for key, _ in self.sel.select():
                if key.data == "listen":
                    try:
                        c, _ = srv.accept()
                    except OSError:
                        continue
                    c.settimeout(30)   # a driver that stops reading is dropped, not waited for
                    self.clients[c] = b""
                    self.sel.register(c, selectors.EVENT_READ, "client")
                elif key.data == "client":
                    self.from_client(key.fileobj)
                elif self.proc is not None:
                    self.from_chrome()


def serve(rec: Path, chrome: str) -> None:
    """The broker (`broker <chrome>`, which the QA pass starts): Chrome talks DevTools only over its pipe, so it opens
    no port; the driver reaches it through a socket in the private recording folder. Ends on SIGTERM, with its browser."""
    os.umask(0o077)   # the socket, and all the browser writes, for this user only
    path = _sock(rec)
    if os.path.lexists(path):   # each pass has a fresh folder: whatever is there was not left by a broker
        raise RuntimeError(f"something is already at {path} (a folder, a link or a file): the browser's broker does not start over it")
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(path)
    srv.listen(8)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    b = _Broker(rec, chrome)
    try:
        b.loop(srv)
    finally:
        b.end()
        try:
            os.unlink(path)
        except OSError:
            pass


def _is_sock(p: Path) -> bool:
    try:
        return stat.S_ISSOCK(os.lstat(p).st_mode)
    except OSError:
        return False


APPS = ("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium")


@contextmanager
def broker(rec: Path, chrome: str, writable: list):
    """The broker for one QA pass, in the sandbox with the tester's `writable` folders, in a session of its own that
    the engine's watcher ends if the engine goes first (practorum/procs.py); ended with its browser when the pass ends."""
    from . import sandbox
    from .engine.cli_agent import _start, _stop
    root = str(Path(__file__).resolve().parent.parent)
    chrome = os.path.realpath(chrome)   # once: the broker starts this very file, never what a link names later
    app = chrome in APPS   # starts only with LaunchServices; never a path a sandboxed build may write
    p = _start(sandbox.wrap([sys.executable, "-P", "-B", "-m", "practorum.qa_drive", "--rec", str(rec), "broker", chrome], writable, launch=app),
               cwd=str(rec), env={**os.environ, "PYTHONPATH": root}, stdin=subprocess.DEVNULL)
    try:
        end = time.monotonic() + 30   # a busy machine: the sandbox and Python's start may be slow
        while not _is_sock(rec / SOCK):
            if p.poll() is not None or time.monotonic() > end:
                why = " ".join((p.stderr.read() if p.poll() is not None else "").split()[-40:])
                raise RuntimeError(f"the recorded browser did not start{': ' + why if why else ''}")
            time.sleep(0.05)
        yield
    finally:
        _stop(p)
        p.stdout.close()
        p.stderr.close()


def _js(text: str) -> str:
    return json.dumps(text)


def act(rec: Path, cmd: str, args: list[str]) -> str:
    ws = _page(rec)
    try:
        if cmd == "open":
            url = args[0] if args else ""
            if not url.startswith(("http://", "https://", "file://")):
                raise RuntimeError("open: give an http, https or file address")
            ws.call("Page.navigate", url=url)
            ws.close()   # a navigation may swap the page's process: film it over a fresh connection
            time.sleep(FRAME_EVERY)
            ws = _page(rec)
        elif cmd in ("click", "type"):
            if not args:
                raise RuntimeError(f"{cmd}: give a CSS selector")
            sel = _js(args[0])
            if cmd == "click":
                js = f"(() => {{ const e = document.querySelector({sel}); if (!e) return false; e.scrollIntoView({{block: 'center'}}); e.click(); return true }})()"
            else:
                js = (f"(() => {{ const e = document.querySelector({sel}); if (!e) return false; e.focus(); "
                      f"const set = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), 'value'); "
                      f"if (set && set.set) set.set.call(e, {_js(' '.join(args[1:]))}); else e.textContent = {_js(' '.join(args[1:]))}; "
                      f"e.dispatchEvent(new Event('input', {{bubbles: true}})); e.dispatchEvent(new Event('change', {{bubbles: true}})); return true }})()")
            end = time.monotonic() + FIND_FOR
            while (ws.call("Runtime.evaluate", expression=js, returnByValue=True).get("result") or {}).get("value") is not True:
                if time.monotonic() > end:
                    raise RuntimeError(f"{cmd}: nothing matches {args[0]}")
                time.sleep(0.1)
        elif cmd == "key":
            name = args[0] if args else ""
            if len(name) == 1:
                ws.call("Input.insertText", text=name)
            elif name in KEYS:
                for kind in ("keyDown", "keyUp"):
                    ws.call("Input.dispatchKeyEvent", type=kind, key=name, code=name, windowsVirtualKeyCode=KEYS[name],
                            **({"text": "\r"} if name == "Enter" and kind == "keyDown" else {}))
            else:
                raise RuntimeError(f"key: one of {', '.join(KEYS)} or a single character")
        elif cmd == "wait":
            ms = int(args[0]) if args and args[0].isdigit() else 0
            _film(rec, ws, min(ms, WAIT_MAX) / 1000)
            return "waited"
        elif cmd == "step":
            n = int(args[0]) if args and args[0].isdigit() else 0
            if not 1 <= n <= 99:
                raise RuntimeError("step: give the step's number, 1 to 99")
            shots = rec / "shots"
            shots.mkdir(exist_ok=True)
            data = ""
            for _ in range(8):   # a page still committing has no picture yet
                try:
                    data = ws.call("Page.captureScreenshot", format="png").get("data") or ""
                    break
                except RuntimeError:
                    time.sleep(FRAME_EVERY)
            if not data:
                raise RuntimeError("step: the page gave no screenshot")
            (shots / f"{n:02d}.png").write_bytes(base64.b64decode(data))
            with (rec / "moments.jsonl").open("a") as f:
                f.write(json.dumps({"step": n, "at": _ms(rec)}) + "\n")
            return f"step {n} marked"
        else:
            raise RuntimeError(f"unknown command {cmd!r}")
        _film(rec, ws)
        return "done"
    finally:
        ws.close()


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="practorum.qa_drive", description="drive and film the QA tester's headless browser")
    p.add_argument("--rec", required=True, help="the recording's folder (the QA pass gives it)")
    p.add_argument("command", choices=["start", "open", "click", "type", "key", "wait", "step", "stop", "broker"])
    p.add_argument("args", nargs="*")
    a = p.parse_args(argv)
    rec = Path(a.rec)
    try:
        if a.command == "broker":   # the QA pass's own: the tester's commands are the others
            serve(rec, a.args[0] if a.args else "")
        elif a.command == "start":
            print(start(rec))
        elif a.command == "stop":
            print(stop(rec))
        else:
            print(act(rec, a.command, a.args))
    except Exception as e:   # one line the tester can read
        print(f"error: {' '.join(str(e).split())[:300]}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
