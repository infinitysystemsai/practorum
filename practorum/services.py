"""Services a repo's checks and user tests need (a database, a dev server): started per worktree, stopped after.

A repo's services live outside the repo, like its worktree setup (`~/.practorum/services/<repo path, / as %2F>.json`):
a cloned repo must not bring commands that run on this Mac. The desktop app writes the same file
(Settings → Services, `services_file` in lib.rs):

    {"services": [{"name": "web", "start": "npm run dev -- --port $PORT",
                   "health": "http://127.0.0.1:$PORT/", "stop": "", "timeout": 60}]}

Each service gets a free port on 127.0.0.1: `PORT` in its own commands, `PRACTORUM_PORT_<NAME>` for the checks,
the user tests and the services after it. `health` is a command (exit 0 = up) or an http://127.0.0.1 or
http://localhost URL (any answer below 500 = up); `$PORT` in a URL becomes the port. Without one, a service
counts as up once it has run for a second without exiting. Commands are the user's
own and run with /bin/sh in the worktree, sandboxed like the checks. Each service's output is kept in the
run's evidence folder.
"""
from __future__ import annotations
import json
import os
import re
import signal
import socket
import subprocess
import threading
import time
import urllib.error
import urllib.request
from contextlib import ExitStack, contextmanager
from pathlib import Path

from . import gitutil, procs, runsecrets, sandbox as sandboxing
from .worker import project_repo, state_dir

NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,39}$")
LOCAL_URL = re.compile(r"^http://(127\.0\.0\.1|localhost)(:[0-9]+|:\$PORT)?(/.*)?$")
HEALTH_TIMEOUT = 60.0   # seconds a service may take to come up, unless it sets "timeout"
STOP_TIMEOUT = 30.0
STOP_HURRY = 5.0   # the stop command's time when the run is being stopped


def services_file(repo: Path) -> Path:
    """Where a repo's services live: the app's state folder, named like the worktree setup."""
    name = str(project_repo(repo)).replace("%", "%25").replace("/", "%2F").replace("\\", "%5C").replace(":", "%3A")
    return state_dir() / "services" / f"{name}.json"


def load(repo: Path) -> list[dict]:
    """A repo's services, checked; [] when it has none. A bad file raises ValueError with what is wrong."""
    p = services_file(repo)
    if not p.is_file():
        return []
    try:
        raw = json.loads(p.read_text()).get("services") or []
    except (ValueError, AttributeError):
        raise ValueError(f"{p} is not valid JSON with a \"services\" list") from None
    out = []
    for s in raw if isinstance(raw, list) else []:
        if not isinstance(s, dict):
            continue
        name, start = str(s.get("name") or ""), str(s.get("start") or "").strip()
        health = str(s.get("health") or "").strip()
        if not NAME.match(name) or not start:
            raise ValueError(f"{p}: a service needs a name (letters, digits, - and _) and a start command")
        if health.startswith(("http:", "https:")) and not LOCAL_URL.match(health):
            raise ValueError(f"{p}: the health URL of {name} must be http://127.0.0.1 or http://localhost")
        try:
            timeout = float(s.get("timeout") or HEALTH_TIMEOUT)
        except (TypeError, ValueError):
            timeout = HEALTH_TIMEOUT
        out.append({"name": name, "start": start, "health": health, "stop": str(s.get("stop") or "").strip(),
                    "timeout": max(1.0, min(timeout, 600.0))})
    return out


def env_name(name: str) -> str:
    return "PRACTORUM_PORT_" + re.sub(r"[^A-Z0-9]", "_", name.upper())


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def _sh(command: str, wt: Path, sandbox: bool) -> list[str]:
    argv = ["/bin/sh", "-c", command]   # the user's own command from their settings, so a shell is fine
    return sandboxing.wrap(argv, [wt]) if sandbox else argv


class _Stay(urllib.request.HTTPRedirectHandler):
    """Follows no redirect: a sandboxed service would send this request, made outside the sandbox, to any host."""
    def redirect_request(self, *_):
        return None


def _healthy(s: dict, port: int, wt: Path, env: dict, sandbox: bool) -> bool:
    if not s["health"]:
        return True
    if s["health"].startswith("http:"):
        try:
            with urllib.request.build_opener(_Stay).open(s["health"].replace("$PORT", str(port)), timeout=2) as r:
                return r.status < 500
        except urllib.error.HTTPError as e:
            return e.code < 500
        except (OSError, ValueError):
            return False
    try:
        return procs.run(_sh(s["health"], wt, sandbox), 10, cwd=wt, env=env, discard=True)[0] == 0   # None: it timed out
    except RuntimeError:   # the run is stopping
        return False


def _tail(log: Path) -> str:
    try:
        return " ".join(log.read_text(errors="replace").split())[-200:]
    except OSError:
        return ""


def _copy_masked(src, out) -> None:
    """Copy a service's output to its log line by line, with the run's secrets masked."""
    for line in iter(src.readline, b""):
        try:
            out.write(runsecrets.mask(line.decode("utf-8", "replace")).encode())
            out.flush()
        except ValueError:   # the log was closed: the run is over
            return


def _stop(proc: subprocess.Popen, s: dict, wt: Path, env: dict, sandbox: bool, out) -> None:
    # a Stop of the run: shorter, so the cleanup ends within the app's grace before it kills the engine (the watcher
    # then ends what is left, procs.track)
    hurry = procs.stopping.is_set()
    if s["stop"]:
        p = None   # spawn, not procs.run: that refuses to start once the run is stopping, and that is when this is needed
        try:
            p = procs.spawn(_sh(s["stop"], wt, sandbox), cwd=wt, env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            try:
                got = p.communicate(timeout=STOP_HURRY if hurry else STOP_TIMEOUT)[0]
            except BaseException:   # a timeout, or an interrupt: it does not outlive this call
                procs._kill(p.pid)   # its children too: one that keeps the pipe open must not hang this
                p.stdout.close()
                p.wait()
                raise
            out.write(runsecrets.mask(got.decode("utf-8", "replace")).encode())
        except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired):   # refused to start: the service ends below
            pass
        finally:
            if p:
                procs.untrack(p.pid)
    for sig, wait in ((signal.SIGTERM, 2 if hurry else 5), (signal.SIGKILL, 1 if hurry else 5)):   # the whole group too
        if proc.poll() is not None:
            break
        try:
            os.killpg(proc.pid, sig)
            proc.wait(timeout=wait)
        except (ProcessLookupError, subprocess.TimeoutExpired):
            pass
    procs.untrack(proc.pid)


@contextmanager
def running(repo: Path, wt: Path, logs: Path, record, sandbox: bool = False):
    """Start the repo's services in `wt` and yield the env with their ports; stop them all afterwards.

    A service that exits or does not become healthy in time raises RuntimeError (after stopping the others).
    """
    services = load(repo)
    if not services:
        yield {}
        return
    wt = Path(gitutil.real(wt))
    env_out: dict[str, str] = {}
    started: list[tuple] = []
    with ExitStack() as ports:   # the services' ports, reachable from a limited sandbox while they run
        try:
            for s in services:
                if procs.stopping.is_set():
                    raise RuntimeError("the run is stopping")
                port = free_port()
                ports.enter_context(sandboxing.service_port(port))
                env = {**os.environ, **env_out, "PORT": str(port)}
                log = Path(logs) / f"service-{s['name']}.log"
                log.parent.mkdir(parents=True, exist_ok=True)
                out = log.open("ab")
                # through a pipe, not to the file: a run secret in its output is masked before it is kept
                proc = procs.spawn(_sh(s["start"], wt, sandbox), cwd=wt, env=env, stdin=subprocess.DEVNULL,
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT)   # ended by the watcher if the engine is killed first
                copier = threading.Thread(target=_copy_masked, args=(proc.stdout, out), daemon=True)
                copier.start()
                started.append((proc, s, env, out, copier))
                t0, ok = time.monotonic(), False
                if not s["health"]:   # no health check: up once it has run a second without exiting
                    time.sleep(1.0)
                while time.monotonic() - t0 < s["timeout"] and proc.poll() is None and not procs.stopping.is_set():
                    if _healthy(s, port, wt, env, sandbox):
                        ok = proc.poll() is None
                        break
                    time.sleep(0.5)
                record({"event": "service", "name": s["name"], "port": port, "ok": ok, "log": str(log),
                        "duration": round(time.monotonic() - t0, 2)})
                if not ok:
                    if proc.poll() is not None:
                        copier.join(timeout=2)   # its last lines reach the log before the tail is read
                    why = f"exited {proc.returncode}" if proc.poll() is not None else f"was not healthy after {s['timeout']:.0f}s"
                    raise RuntimeError(f"service {s['name']} {why}: {_tail(log)}")
                env_out[env_name(s["name"])] = str(port)
            yield dict(env_out)
        finally:
            for proc, s, env, out, copier in reversed(started):
                _stop(proc, s, wt, env, sandbox, out)
                copier.join(timeout=5)   # a child that kept the pipe open: its last lines may be lost, never unmasked
                if not copier.is_alive():
                    proc.stdout.close()
                out.close()
