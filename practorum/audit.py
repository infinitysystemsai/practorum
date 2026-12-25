"""The audit lines of this computer (docs/audit.md): what runs and agents did here, for the company whose managed settings name
an address (managed.py, AuditAddress). They go from here straight to that address, never to Practorum's server.

`line` writes one into `<state>/audit/queue`, a file each, and returns at once: no run waits for the network. A process of its own
(`python3 -m practorum.audit`) sends them, the oldest first and one at a time, and deletes each that the address took. One that it did not
take is sent again later with the same id. The address and the header, a secret, reach that process over its stdin: no argument, no
environment and no file of ours has them. The sandbox closes the folder to every command of a run (sandbox.wrap).

A line has no prompt, code, file name, command or secret in it. What comes from a plan, a repo or a person is not copied into one,
except the repo's address.
"""
from __future__ import annotations

import base64
import contextlib
import fcntl
import hashlib
import json
import os
import platform
import pwd
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

from . import managed, team
from .space import _now, write_atomic
from .worker import state_dir

MAX_QUEUE = 10_000   # lines that wait. Past it a new one is not kept but counted, and `audit.lines_lost` says how many: the oldest say how it began
WAITS = (2, 10, 60, 300, 600)   # seconds between the tries of one sender; the next line, `prac` or the app starts another one
TIMEOUT = 15
CHANNEL = "6f0b1c52-8a55-4c3e-9d0e-70726163746f"   # Splunk's raw address asks for one (any GUID), as in the server's audit.ts
_KEPT_ENV = ("PATH", "HOME", "LANG", "PRACTORUM_STATE", "SSL_CERT_FILE", "SSL_CERT_DIR", "https_proxy", "HTTPS_PROXY", "no_proxy", "NO_PROXY")


def folder() -> Path:
    return state_dir() / "audit"


def on() -> bool:
    """Whether the company wants the lines. Also while its address is wrong: they wait until an administrator corrected it."""
    return "AuditAddress" in managed.load().values


def _queue() -> list[str]:
    with contextlib.suppress(OSError):
        return sorted(n for n in os.listdir(folder() / "queue") if n.endswith(".json") and not n.startswith("."))
    return []


def _who() -> tuple[str, str]:
    """(the account of the app or this computer's user, the account's id)"""
    with contextlib.suppress(OSError, ValueError, KeyError, TypeError):
        a = json.loads((state_dir() / "account.json").read_text())["me"]["account"]
        return str(a["login"]), str(a["id"])
    return _user(), ""


def _user() -> str:
    try:
        return pwd.getpwuid(os.getuid()).pw_name
    except KeyError:
        return str(os.getuid())


def _put(what: str, on: str, result: str, details: dict) -> None:
    from .connectors import private_dir
    who, who_id = _who()
    ident = "aud_" + uuid.uuid4().hex
    private_dir(folder())
    private_dir(folder() / "queue")
    write_atomic(folder() / "queue" / f"{time.time_ns():020d}-{ident}.json", json.dumps({
        "v": 1, "id": ident, "timestamp": _now(), "from": "computer", "org": "", "who": who, "who_id": who_id,
        "computer": f"{_user()}@{platform.node()}", "what": what, "on": on, "result": result, "details": details}))


def line(what: str, on_what: str = "", result: str = "ok", **details) -> None:
    """Write one line, if the company wants them. Never raises: a run does not end because of it."""
    try:
        if not on():
            return
        if len(_queue()) < MAX_QUEUE:
            _put(what, on_what, result, details)
        else:
            _count_lost()
        start()
    except Exception as e:
        print(f"an audit line was not kept ({what}): {type(e).__name__}", file=sys.stderr)


def _count_lost() -> None:
    with (folder() / "lost").open("ab") as f:   # one byte for each: several engines may add at once
        f.write(b".")


_said: set[tuple] = set()


def stopped(rule: str, **details) -> None:
    """A managed setting or a team's rule stopped something. Said once by a process: what is refused may be asked for again and again."""
    key = (rule, *sorted(details.items()))
    if key not in _said:
        _said.add(key)
        line("rule.stopped", rule, "refused", **details)


def repo_name(repo) -> str:
    """`host/owner/name` of the repo's `origin`, without a user name or a token; "" for one that has no address, or when the company wants no lines.
    Never raises, as `line`."""
    from . import gitutil
    if not on():   # nobody asks for it: no git for nothing
        return ""
    try:
        r = gitutil.run(repo, "remote", "get-url", "origin")
        return next(iter(team.addresses(r.stdout.strip())), "") if r.returncode == 0 else ""
    except Exception:   # an address that is no text, no git
        return ""


def run_name(root) -> str:
    """The run's own name; "" for a folder that the user named."""
    name = os.path.basename(os.path.realpath(root))
    return name if re.fullmatch(r"run-[0-9]+(-[0-9]+)*(-[0-9a-f]{6}-[ab])?", name) else ""


def signed(entry: dict | None) -> dict | None:
    """What a line says of a merge's signed record (docs/safety.md, Merge record): enough to know it again, nothing of what is in it."""
    if not entry:
        return None
    key = entry["key"].split()
    return {"sha256": hashlib.sha256(entry["record"].encode()).hexdigest(), "signature": entry["sig"],
            "key": "SHA256:" + base64.b64encode(hashlib.sha256(base64.b64decode(key[1])).digest()).decode().rstrip("=") if len(key) > 1 else ""}


# ---------- sending ----------

@contextlib.contextmanager
def _alone():
    """True while no other process sends."""
    with (folder() / "send.lock").open("w") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            yield False
            return
        yield True   # closing the file gives the lock back


def start() -> None:
    """Start a sender for what waits, unless one is at work: that one looks again before it ends."""
    if not _queue():
        return
    m = managed.load()
    address, header = m.values.get("AuditAddress"), m.values.get("AuditHeader")
    wrong = next((k for k in ("AuditAddress", "AuditHeader") if k in m.problems), "")
    if wrong or not address:   # never without the header that the company wanted
        return _note(error=f"The setting {wrong} is wrong, and an administrator must correct it." if wrong else "There is no address any more.")
    with _alone() as free:
        if not free:
            return
    root = str(Path(__file__).resolve().parent.parent)
    p = subprocess.Popen([sys.executable, "-B", "-m", "practorum.audit"], cwd=root, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, start_new_session=True,
                         env={"PYTHONPATH": root, **{k: os.environ[k] for k in _KEPT_ENV if k in os.environ}})
    with contextlib.suppress(OSError), p.stdin as pipe:
        pipe.write(json.dumps([address, header]).encode())


class _Stay(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_):
        return None   # the header is for this address only


def _post(address: str, header: str | None, data: bytes) -> str:
    """"" when the address took the line, else why not, without what it answered."""
    headers = {"Content-Type": "application/json", "User-Agent": "Practorum-Audit/1"}
    if address.endswith("/services/collector/raw"):
        headers["X-Splunk-Request-Channel"] = CHANNEL
    if header:
        name, _, value = header.partition(":")
        headers[name] = value.strip()
    try:
        with urllib.request.build_opener(_Stay).open(urllib.request.Request(address, data, headers, method="POST"), timeout=TIMEOUT):
            return ""
    except urllib.error.HTTPError as e:
        e.close()
        return "The address sends on to another one, which is not followed." if 300 <= e.code < 400 else f"The address answered HTTP {e.code}."
    except Exception as e:   # only the kind: a text of the libraries may hold a header
        why = getattr(e, "reason", None)
        return f"The address could not be reached ({type(why if isinstance(why, Exception) else e).__name__})."


def _note(**now) -> None:
    """What Diagnostics shows: {"ok_at", "error", "error_at"}."""
    f = folder() / "status.json"
    was = {}
    with contextlib.suppress(OSError, ValueError):
        was = json.loads(f.read_text())
    if "error" in now:
        now["error_at"] = int(time.time())
    write_atomic(f, json.dumps({**was, **now}))


def _tell_lost() -> None:
    lost, mine = folder() / "lost", folder() / "lost.told"
    with contextlib.suppress(FileNotFoundError):
        if not mine.exists():   # there still: a sender ended here before its line was written
            lost.replace(mine)
        _put("audit.lines_lost", "", "failed", {"count": mine.stat().st_size})
        mine.unlink()


def _whole(data: bytes) -> bool:
    try:
        return isinstance(json.loads(data), dict)
    except ValueError:
        return False


def send(address: str, header: str | None, wait=time.sleep) -> None:
    """Send what waits, in order, until nothing does or the tries are over."""
    tries = 0
    while _queue():
        with _alone() as free:
            if not free:
                return
            while names := _queue():
                f = folder() / "queue" / names[0]
                data = f.read_bytes()
                if not _whole(data):   # the computer went off while it was written: no address takes it, and it would keep back all others
                    _count_lost()
                    f.unlink()
                    continue
                why = _post(address, header, data)
                if why:
                    _note(error=why)
                    if tries == len(WAITS):
                        return
                    wait(WAITS[tries])
                    tries += 1
                    continue
                f.unlink()
                tries = 0
                _note(ok_at=int(time.time()), error="")
                _tell_lost()
        # the lock is free: a line that came just before found it taken and started no sender, so look once more


def main(argv: list[str]) -> int:
    if argv == ["start"]:   # the app, now and then
        start()
    else:
        send(*json.loads(sys.stdin.read()))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
