"""Background mode in a run, a QA pass and an app task: the agent may work in the user's other apps (practorum/desk_mcp.py).

The engine opens a job, waits for the app's answer and closes the job when its agent has ended. All of it is in
`<state>/desk-jobs`, which sandbox.wrap closes to every sandboxed command; only the job's own agent gets its folder back:

    <id>.json          the engine: what this job is
    <id>.app.json      the app: {"ok", "why", "apps", "wait", "start", "start_why", "by": its process}, and "ok" false once it quits
                       (`Job.over`); while a question waits for the user also
                       "waiting_since" and "asked", what it is about (`Clock`)
    <id>.log.jsonl     the app, for an app task: {"at", "kind": "act" | "refused", "text"} for each act and each refusal. For a
                       run and a QA pass the lines `used` reads, which hold no text of an app; it is there from the app's yes on
    <id>.pictures/     the app: <n>.jpg, the pictures a run's tester kept of the apps the run built (`used`)
    <id>/desk/         requests and responses, and in out/ what a started program printed: all that the agent may reach (`Job.reach`)

The app decides (desktop/src-tauri/src/desk/jobs.rs). Nothing in here gives a right: which apps count, and whether any do, the
app knows from the user's own settings, and whose job it is from its own notes of what it started. No sandbox, no job.
"""
from __future__ import annotations
import json
import os
import secrets
import shutil
import stat
import sys
import time
from contextlib import contextmanager, suppress
from pathlib import Path
from typing import Iterator

from . import runsecrets
from . import sandbox as sandboxing

KINDS = ("run", "qa", "task")
APP_WAIT = 10.0   # seconds the app has to answer: it looks every 0.1 s
WAIT_SECONDS = 45000.0   # 12.5 h: the tool limit of a job that may wait for the user's yes (desk_mcp.py --wait)
NO_SANDBOX = "Using apps on this computer needs the sandbox."
NOT_OPEN = "Practorum was not open."
CLOSED = "Practorum was closed."
NO_REASON = "The app gave no reason."
NOT_WANTED = "Only chats may use apps on this computer."
PICTURES, PICTURE_MAX = 10, 2_000_000   # how many one job keeps, and the bytes of one: the app takes no more either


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


def _is_process(v) -> bool:
    return isinstance(v, list) and len(v) == 2 and all(type(n) is int for n in v)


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
        return app is None or (_is_process(app) and proc_started(app[0]) == app[1])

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
        self.start = False              # its agent gets start_built_app and keep_picture (desk_mcp.py --built)
        self.start_why = ""             # why not, in words for the user
        self.folder = root() / self.id  # for --dir and `writable`
        self._record = {**record, "id": self.id}
        self._log: list[dict | None] | None = None
        self._shots: dict[int, bytes] | None = None
        self._over: str | None = None

    @property
    def app_json(self) -> Path:
        """Where the app writes this job's answer and, for a Clock, its `waiting_since`/`waited`."""
        return root() / f"{self.id}.app.json"

    def over(self) -> str:
        """Why the app gives the job's tools to nobody: from the start, or since (a Stop, a switch turned off, the app quit or
        crashed). "": it gives them. After the end: what it was then."""
        if not self.ok:
            return self.why or NO_REASON
        if self._over is not None:
            return self._over
        said = self._said() or {}
        if said.get("ok") is False:
            return str(said.get("why") or NO_REASON)
        # shortcut: a crash is not seen on Windows, whose app WSL does not see; add "by" there once it can be
        by = said.get("by")
        return CLOSED if _is_process(by) and proc_started(by[0]) != by[1] else ""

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
        return [line for line in self._lines() if line is not None]

    def _lines(self) -> list[dict | None]:
        """None for what cannot be read: a line (the app may write it now), or the whole log."""
        if self._log is not None:
            return self._log
        try:
            lines = (root() / f"{self.id}.log.jsonl").read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError:
            return [None]
        out = []
        for line in lines:
            try:
                rec = json.loads(line)
            except ValueError:
                rec = None
            out.append(rec if isinstance(rec, dict) else None)
        return out

    def pictures(self) -> dict[int, bytes]:
        """The pictures the app kept for this job, by number. After the end: what there was then."""
        if self._shots is not None:
            return self._shots
        out = {}
        for n in range(1, PICTURES + 1):
            with suppress(OSError):
                fd = os.open(root() / f"{self.id}.pictures" / f"{n}.jpg", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
                with open(fd, "rb") as f:
                    if stat.S_ISREG(os.fstat(fd).st_mode) and len(data := f.read(PICTURE_MAX + 1)) <= PICTURE_MAX:
                        out[n] = data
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
        self.start, self.start_why = self.ok and said.get("start") is True, str(said.get("start_why") or "")

    def _said(self) -> dict | None:
        try:
            said = json.loads((root() / f"{self.id}.app.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        return said if isinstance(said, dict) else None

    def _close(self) -> None:
        """Nothing of it stays. The app sees that the record is gone."""
        self._log, self._shots, self._over = self._lines(), self.pictures(), self.over()
        for p in [root() / f"{self.id}.json", *root().glob(f"{self.id}*")]:
            if p.is_dir() and not p.is_symlink():   # its agent may have put a link in the folder's place
                shutil.rmtree(p, ignore_errors=True)
            else:
                with suppress(OSError):
                    p.unlink()


def used(job: Job, into: Path) -> dict:
    """What a run or a QA pass did with apps, from the app's own log, also after the job's end:
    {"apps": [{"app", "own", "private", "acts", "skipped"}], "skips": {number: {"app", "act", "why"}},
     "pictures": [{"scenario", "path", "note"}], "private": bool}.
    `own`: the app was built in this run. `private`: its window may have shown data of the user; for the whole job also when the app
    said yes and its log is not there or not whole. What the tester saw is not to be passed on then. `number`: the one the agent was told with the skip. The pictures are written into the folder
    `into`, which is made when there are any."""
    apps: dict[tuple[str, bool], dict] = {}
    skips, pictures, shots = {}, [], job.pictures()
    private = job.ok and None in job._lines()

    def of(line: dict) -> dict:
        key = (str(line["app"]), line.get("own") is True)
        app = apps.setdefault(key, {"app": key[0], "own": key[1], "private": False, "acts": 0, "skipped": 0})
        app["private"] |= line.get("private") is not False
        return app
    for line in job.log():
        kind, n = line.get("kind"), line.get("n")
        if not isinstance(line.get("app"), str):
            private |= kind != "refused"   # only that one has none
            continue
        if kind == "look":
            of(line)
        elif kind == "act":
            of(line)["acts"] += line.get("result") != "refused"
        elif kind == "skipped" and type(n) is int:
            of(line)["skipped"] += 1
            skips[n] = {k: str(line.get(k) or "") for k in ("app", "act", "why")}
        elif kind == "picture" and type(n) is int and type(line.get("scenario")) is int and n in shots:
            if path := _put(into, f"desk-{job.id}-{n}.jpg", shots[n]):
                pictures.append({"scenario": line["scenario"], "path": path, "note": str(line.get("note") or "")})
        else:
            private |= kind not in ("picture", "refused")
    return {"apps": list(apps.values()), "skips": skips, "pictures": pictures,
            "private": private or any(a["private"] for a in apps.values())}


def _put(folder: Path, name: str, data: bytes) -> str:
    """Write a new file into `folder`, never through a link; its path, or "" when that cannot be done."""
    try:
        folder.mkdir(parents=True, exist_ok=True)
        at = os.open(folder, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            with suppress(FileNotFoundError):   # of an earlier call, or put there
                os.unlink(name, dir_fd=at)
            with open(os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=at), "wb") as f:
                f.write(data)
        finally:
            os.close(at)
    except OSError:
        return ""
    return str(folder / name)


@contextmanager
def opened(kind: str, *, space, repo, worktree="", automation: str | None = None, outside: bool = False, sandbox: bool,
           brief_sha: str = "", token: str = "", why_not: str = "", can_wait: bool = False, ports: dict[str, str] | None = None) -> Iterator[Job]:
    """A job while inside; `ok` says whether its agent gets the tools. `kind`: "run", "qa" or "task". `outside`: it carries text
    from outside (a webhook, a fork), which never gets them. `sandbox`: whether its agent runs in the sandbox. The app believes
    neither: a yes needs its own notes too. `token`: what the app gave this QA pass on its stdin. `why_not`: a no of the engine
    (CliAgentEngine.no_job). `can_wait`: its agent program keeps a tool call open while the user is asked
    (CliAgentEngine.job_waits); else the app treats the user's "Wait for me" as "Skip". `ports`: the services' (services.running), for
    the programs the app starts for it."""
    if kind not in KINDS:
        raise ValueError(f"no such kind of job: {kind}")
    job = Job({"kind": kind, "space": str(space or ""), "repo": str(repo), "worktree": str(worktree or ""), "automation": automation,
               "outside": bool(outside), "sandbox": bool(sandbox), "brief_sha": brief_sha, "token": token,
               "engine_pid": os.getpid(), "engine_started": proc_started(os.getpid()), "tester": None, "can_wait": bool(can_wait),
               "hides": bool(runsecrets.HIDING),   # what such a run built could hand the secret out, so the app starts it only on a plain no
               **({"ports": ports} if ports else {})})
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
