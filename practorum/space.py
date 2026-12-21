"""Context space: the shared, local state for one run.

Mirrors the idea of a shared workspace with documents and a per-session record
log, but kept entirely on local disk (no cloud service). Layout:

    <space>/
      space.json                 run metadata
      documents/<name>           shared documents (contract, validation, ...)
      sessions/<id>/records.jsonl append-only event log for one session
"""
from __future__ import annotations
import json
import os
import threading
import time
from pathlib import Path

from . import runsecrets


def ignore_folder(folder: str | Path) -> None:
    """Keep the app's `<repo>/.practorum` out of git: its own `.gitignore` of `*` (the user's .gitignore is not touched).
    Run files inside the user's repo must never be staged."""
    if os.path.islink(folder) or not Path(folder).is_dir():
        return   # a `.practorum` the repo made a link: never write where it points
    try:   # never through a link (dangling too) in its place, which would write where it points
        fd = os.open(Path(folder) / ".gitignore", os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
    except FileExistsError:
        return
    with os.fdopen(fd, "w") as f:
        f.write("*\n")


def write_atomic(path: str | Path, text: str) -> None:
    """Write `text` to `path` through a temp file and a rename: a write cut off (a full disk, a Stop) never leaves
    a torn file, only the old one."""
    path = Path(path)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.{threading.get_ident()}.tmp")
    try:
        tmp.write_text(text)
        tmp.replace(path)
    finally:
        tmp.unlink(missing_ok=True)


class ContextSpace:
    on_record = None   # optional callback(record) after each append: the runner counts cost with it

    def __init__(self, root: str | Path):
        self.root = Path(root)
        self.documents = self.root / "documents"
        self.sessions = self.root / "sessions"

    @classmethod
    def create(cls, root: str | Path, meta: dict) -> "ContextSpace":
        s = cls(root)
        s.documents.mkdir(parents=True, exist_ok=True)
        s.sessions.mkdir(parents=True, exist_ok=True)
        if s.root.parent.name == ".practorum":
            ignore_folder(s.root.parent)
        from . import __version__
        data = {"createdAt": _now(), "engine_version": __version__, **meta}   # the app warns while an older engine works
        write_atomic(s.root / "space.json", json.dumps(data, indent=2))
        return s

    def meta(self) -> dict | None:
        """The run's settings (space.json), or None when it is missing or unreadable."""
        try:
            data = json.loads((self.root / "space.json").read_text())
        except (OSError, ValueError):
            return None
        return data if isinstance(data, dict) else None

    def update_meta(self, **values) -> None:
        """Set keys in space.json; nothing happens when it is missing or unreadable."""
        data = self.meta()
        if data is not None and any(data.get(k) != v for k, v in values.items()):
            write_atomic(self.root / "space.json", json.dumps({**data, **values}, indent=2))

    def stamp_engine(self) -> None:
        """Record this engine's version in space.json (the app warns while an older engine works on the run)."""
        from . import __version__
        self.update_meta(engine_version=__version__)

    # documents -------------------------------------------------------------
    def put_document(self, name: str, text: str, mask: bool = True) -> Path:
        """Write a document, with every run secret masked unless `mask` is False: a document the engine reads back
        whole (the plan) masks only its text for people itself, as a masked check command would fail."""
        p = self.documents / name
        p.parent.mkdir(parents=True, exist_ok=True)
        write_atomic(p, runsecrets.mask(text) if mask else text)   # a check's output in a report or the validation state
        return p

    def get_document(self, name: str) -> str:
        return (self.documents / name).read_text()

    # per-session records ---------------------------------------------------
    def append_record(self, session_id: str, record: dict) -> None:
        d = self.sessions / session_id
        d.mkdir(parents=True, exist_ok=True)
        rec = {"ts": _now(), **record}
        line = json.dumps(rec)
        if runsecrets.VALUES:   # a run secret the agent printed stays out of the records
            line = runsecrets.mask(line)
            rec = json.loads(line)
        with (d / "records.jsonl").open("a") as f:
            f.write(line + "\n")
        if self.on_record:
            self.on_record(rec)

    def read_records(self, session_id: str) -> list[dict]:
        p = self.sessions / session_id / "records.jsonl"
        if not p.exists():
            return []
        out = []
        for line in p.read_text(errors="replace").splitlines():
            try:
                rec = json.loads(line)
            except ValueError:
                continue   # empty, or the last line of a write cut off by a crash or a full disk
            if isinstance(rec, dict):
                out.append(rec)
        return out

    def all_records(self) -> list[dict]:
        """Every session's records, merged in time order."""
        names = sorted(p.name for p in self.sessions.iterdir()) if self.sessions.is_dir() else []
        return sorted((r for n in names for r in self.read_records(n)), key=lambda r: str(r.get("ts") or ""))


_last_ms = [0]
_ms_lock = threading.Lock()


def _now() -> str:
    # milliseconds: records of several sessions are merged by time, and an approval can follow the plan within a second;
    # never the same twice in one process, so two records of different sessions keep their order when merged
    with _ms_lock:
        ms = _last_ms[0] = max(int(time.time() * 1000), _last_ms[0] + 1)
    return time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(ms / 1000)) + f".{ms % 1000:03d}Z"


def path_name(path: str) -> str:
    """A path as one file name (as `path_name` in desktop/src-tauri/src/lib.rs)."""
    return path.replace("%", "%25").replace("/", "%2F").replace("\\", "%5C").replace(":", "%3A")


def merge_answer(root, feature: str) -> Path:
    """Where the user's answer to a feature's merge goes. In the app's state, not in the run folder: a chat that may edit
    the repo, a commit and a build could write it there. The app writes the same name (`answer_file` in merges.rs)."""
    folder, run = os.path.split(os.path.realpath(root))
    state = Path(os.environ.get("PRACTORUM_STATE") or Path.home() / ".practorum")
    return state / "merge" / path_name(folder) / run / f"{feature}.json"


def _own_runs_file() -> Path:
    return Path(os.environ.get("PRACTORUM_STATE") or Path.home() / ".practorum") / "own-runs.txt"


def remember_run(root, settings: dict | None = None) -> None:
    """Note a run folder the app made, with the settings that decide how safely it runs (`settings`: its repo, sandbox
    on or off, automation). The list is outside every repo, where neither a sandboxed build nor a chat in the repo
    writes, so a cloned repo cannot add to it and a rewritten space.json changes none of them. One line a run:
    `<real path>` or `<real path>\t<settings as JSON>` (desktop/src-tauri/src/lib.rs own_runs reads the path)."""
    f = _own_runs_file()
    f.parent.mkdir(parents=True, exist_ok=True)
    with f.open("a") as fh:
        fh.write(os.path.realpath(root) + ("\t" + json.dumps(settings, sort_keys=True) if settings else "") + "\n")


def own_run(root) -> dict | None:
    """The settings noted when this app made the run folder (remember_run), judged by its real path, the last note
    for it: {} for a note from before settings were kept, None for a folder this app did not make."""
    real = os.path.realpath(root)
    try:
        lines = _own_runs_file().read_text().splitlines()
    except OSError:
        return None
    found = None
    for line in lines:
        path, _, settings = line.partition("\t")
        if path == real:
            try:
                found = json.loads(settings) if settings else {}
            except ValueError:
                found = {}
            found = found if isinstance(found, dict) else {}
    return found


def is_own_run(root) -> bool:
    """True for a run folder this app made (see remember_run)."""
    return own_run(root) is not None
