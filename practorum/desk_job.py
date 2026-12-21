"""Background mode in a run, a QA pass and an app task: the agent may work in the user's other apps (practorum/desk_mcp.py).

The engine opens a job, waits for the app's answer and closes the job when its agent has ended. All of it is in
`<state>/desk-jobs`, which sandbox.wrap closes to every sandboxed command; only the job's own agent gets its folder back:

    <id>.json          the engine: what this job is
    <id>.app.json      the app: {"ok", "why", "apps", "wait"}; while a question waits for the user also "waiting_since"
                       and "asked", what it is about (`Clock`)
    <id>.log.jsonl     the app: {"at", "kind": "act" | "refused", "text"} for each act and each refusal
    <id>/desk/         requests and responses, all that the agent may reach (`Job.reach`)

The app decides (desktop/src-tauri/src/desk/jobs.rs). Nothing in here gives a right: which apps count, and whether any do, the
app knows from the user's own settings, and whose job it is from its own notes of what it started. No sandbox, no job.
"""
from __future__ import annotations
import json
import os
import secrets
import shutil
import sys
import time
from contextlib import contextmanager, suppress
from pathlib import Path
from typing import Iterator

from . import sandbox as sandboxing

KINDS = ("run", "qa", "task")
APP_WAIT = 10.0   # seconds the app has to answer: it looks every 0.1 s
WAIT_SECONDS = 45000.0   # 12.5 h: the tool limit of a job that may wait for the user's yes (desk_mcp.py --wait)
NO_SANDBOX = "Using apps on this computer needs the sandbox."
NOT_OPEN = "Practorum was not open."
NOT_WANTED = "Only chats may use apps on this computer."


def root() -> Path:
    return sandboxing.desk_jobs_root()


def wanted() -> bool:
    """Whether there may be jobs on this computer: the user's rules gave an app to a run, a QA pass or an automation at some time
    (desktop/src-tauri/src/desk/rules.rs `mark`). From then on the folder is closed to Codex's commands too, at a cost
    (cli_agent.py `_codex_network`); before, no job opens."""
    return (root().parent / "desk-jobs-on").exists()


def proc_started(pid: int) -> int | None:
    """When a process started, in the number the app reads for it too (desk/jobs.rs `started`): microseconds since 1970 on
    macOS, clock ticks since the start of the system on Linux. A pid that is used again has another one."""
    if sys.platform == "darwin":
        import ctypes
        info = ctypes.create_string_buffer(136)   # struct proc_bsdinfo; its last two fields are the start: seconds, microseconds
        if ctypes.CDLL(None).proc_pidinfo(pid, 3, ctypes.c_uint64(0), info, len(info)) != len(info):   # 3: PROC_PIDTBSDINFO
            return None
        return int.from_bytes(info[120:128], sys.byteorder) * 1_000_000 + int.from_bytes(info[128:136], sys.byteorder)
    try:   # the name in it may hold spaces and brackets
        return int(Path(f"/proc/{pid}/stat").read_bytes().rpartition(b")")[2].split()[19])
    except (OSError, ValueError, IndexError):
        return None


class Clock:
    """The running time a job's agent has left: it stands still while the app says a question of the job waits for the user
    (`waiting_since` in `<id>.app.json`). Counted here, on the same clock as the time run, so a sleep of the computer counts
    as neither. At most 12 h stand still for one clock, or for all of a job; a missing or broken file never stops it. `run`: the run's Budget, whose
    time stands still with it (runner.py, where a merge that waits does the same: hours of both at once count once). Looked at
    each time `left` or `waiting` is asked: cli_agent.py `_call` and `_stream` do so at least every `_CLOCK_SLICE` seconds.
    `job`: its `stood` is the time all clocks of the job stood still, so the 12 h are for the job, not for each call."""
    MAX_WAIT = 12 * 3600.0

    def __init__(self, budget: float, app_json: Path | None = None, run=None, now=time.monotonic, job=None):
        self.budget, self._app_json, self._run, self._now, self._job = budget, app_json, run, now, job
        self._start = self._last = now()
        self._stood = 0.0
        self._waits = False   # at the last look

    def _says_waiting(self) -> bool:
        try:
            said = json.loads(Path(self._app_json).read_text(encoding="utf-8")) if self._app_json else None
        except (OSError, ValueError):
            return False
        if not (isinstance(said, dict) and isinstance(said.get("waiting_since"), (int, float))):
            return False
        # the app that asked: should it end without quitting, nobody answers. Not said on Windows, whose app WSL does not see
        app = said.get("app")
        return app is None or (isinstance(app, list) and len(app) == 2 and all(type(n) is int for n in app)
                               and proc_started(app[0]) == app[1])

    def _look(self) -> None:
        now = self._now()
        if self._waits:
            step = min(now - self._last, self._may_stand())
            self._stood += step
            if self._job is not None:
                self._job.stood += step
        self._last = now
        waits = self._may_stand() > 0 and self._says_waiting()
        if waits != self._waits and self._run:
            (self._run.hold if waits else self._run.go_on)()
        self._waits = waits

    def _may_stand(self) -> float:
        return max(0.0, self.MAX_WAIT - (self._job.stood if self._job is not None else self._stood))

    def waiting(self) -> bool:
        self._look()
        return self._waits

    def left(self) -> float:
        """Seconds of running time left: the budget, minus the time run, the time stood still aside."""
        self._look()
        return self.budget - (self._now() - self._start) + self._stood

    def close(self) -> None:
        """The call ended: the run's time goes on, also when it ended while a question waited."""
        if self._waits and self._run:
            self._run.go_on()
        self._waits = False


class Job:
    wait = 630.0   # seconds a tool waits for the app's answer (practorum/desk_mcp.py --wait); WAIT_SECONDS for a Wait job
    run = None     # the run's Budget, when a run's agent works in this job: its time stands still while a question waits
    stood = 0.0    # seconds its clocks stood still, all calls together (Clock)

    def __init__(self, record: dict):
        self.id = secrets.token_hex(6)
        self.ok, self.why = False, ""   # why not, in words for the user
        self.apps: list[str] = []       # names for the prompt
        self.folder = root() / self.id  # for --dir and `writable`
        self._record = {**record, "id": self.id}
        self._log: list[dict] | None = None

    @property
    def app_json(self) -> Path:
        """Where the app writes this job's answer and, for a Clock, its `waiting_since`/`waited`."""
        return root() / f"{self.id}.app.json"

    def reach(self) -> Path:
        """The one folder its agent may write in. Asked before each call: an earlier one may have put a link there, which would
        open what it leads to."""
        d = Path(os.path.realpath(root())) / self.id / "desk"
        if os.path.realpath(d) != str(d) or not d.is_dir():
            raise RuntimeError("the folder for using apps on this computer was replaced")
        return d

    def started(self, pid: int) -> None:
        """The agent of this job runs, as process `pid`."""
        if at := proc_started(pid):
            self._record["tester"] = [pid, at]
            with suppress(OSError):   # a full disk: only a note is missing
                self._write()

    def log(self) -> list[dict]:
        """What the app wrote: each act and each refusal, the oldest first. After the end: what it was then."""
        if self._log is not None:
            return self._log
        out = []
        try:
            lines = (root() / f"{self.id}.log.jsonl").read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError:
            return out
        for line in lines:
            try:
                rec = json.loads(line)
            except ValueError:   # the app writes it now
                continue
            out += [rec] if isinstance(rec, dict) else []
        return out

    def _write(self) -> None:
        """In one step: the app never reads half of it."""
        tmp = root() / f"{self.id}.json.tmp"
        with open(os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as f:
            json.dump(self._record, f)
        os.replace(tmp, root() / f"{self.id}.json")

    def _open(self) -> None:
        root().mkdir(mode=0o700, parents=True, exist_ok=True)
        self._write()   # first: at its start the app removes each folder that has no job
        for d in (self.folder, self.folder / "desk", self.folder / "desk" / "requests", self.folder / "desk" / "responses"):
            d.mkdir(mode=0o700)
        end = time.monotonic() + APP_WAIT
        while not (said := self._said()):
            if time.monotonic() >= end:
                self.why = NOT_OPEN
                return
            time.sleep(0.05)
        self.ok, self.why = said.get("ok") is True, str(said.get("why") or "")
        self.apps = [a for a in said.get("apps") or [] if isinstance(a, str)] if self.ok else []
        if self.ok and said.get("wait"):   # a Wait job: its tool call may stay open for the user, up to 12.5 h
            self.wait = WAIT_SECONDS

    def _said(self) -> dict | None:
        try:
            said = json.loads((root() / f"{self.id}.app.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        return said if isinstance(said, dict) else None

    def _close(self) -> None:
        """Nothing of it stays. The app sees that the record is gone."""
        self._log = self.log()
        for p in [root() / f"{self.id}.json", *root().glob(f"{self.id}*")]:
            if p.is_dir() and not p.is_symlink():   # its agent may have put a link in the folder's place
                shutil.rmtree(p, ignore_errors=True)
            else:
                with suppress(OSError):
                    p.unlink()


@contextmanager
def opened(kind: str, *, space, repo, worktree="", automation: str | None = None, outside: bool = False, sandbox: bool,
           brief_sha: str = "", token: str = "", why_not: str = "", can_wait: bool = False) -> Iterator[Job]:
    """A job while inside; `ok` says whether its agent gets the tools. `kind`: "run", "qa" or "task". `outside`: it carries text
    from outside (a webhook, a fork), which never gets them. `sandbox`: whether its agent runs in the sandbox. The app believes
    neither: a yes needs its own notes too. `token`: what the app gave this QA pass on its stdin. `why_not`: a no of the engine
    (CliAgentEngine.no_job). `can_wait`: its agent program keeps a tool call open while the user is asked
    (CliAgentEngine.job_waits); else the app treats the user's "Wait for me" as "Skip"."""
    if kind not in KINDS:
        raise ValueError(f"no such kind of job: {kind}")
    job = Job({"kind": kind, "space": str(space or ""), "repo": str(repo), "worktree": str(worktree or ""), "automation": automation,
               "outside": bool(outside), "sandbox": bool(sandbox), "brief_sha": brief_sha, "token": token,
               "engine_pid": os.getpid(), "engine_started": proc_started(os.getpid()), "tester": None, "can_wait": bool(can_wait)})
    if why_not or not (sandbox and sandboxing.kind()) or not wanted():
        job.why = why_not or (NOT_WANTED if sandbox and sandboxing.kind() else NO_SANDBOX)
        yield job
        return
    try:
        try:
            job._open()
        except OSError as e:   # a full disk: the run goes on without the tools
            job.ok, job.why = False, f"The folder for using apps could not be made: {e.strerror}."
        yield job
    finally:
        job._close()
