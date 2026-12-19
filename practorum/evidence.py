"""The signed record of a run's merges: one line in `<run>/merges.jsonl` for each, and the check of such a file.

    {"record": "<JSON text, sorted keys>", "sig": "<SSH signature, or empty>", "key": "<public key: type and base64>"}

The signature covers the bytes of the `record` text. Each record holds the hash of the one before it (`prev`), so a
changed, removed or moved line shows. The key is made on first use and stays on this computer (sandbox.merge_key_dir).
What this proves, and what it does not: docs/safety.md, Merge record.
"""
from __future__ import annotations
import base64
import fcntl
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

from . import __version__, gitutil, runsecrets, sandbox
from .contract import Feature
from .space import ContextSpace, _now
from .worker import state_dir

NAMESPACE = "practorum-merge"
ENTITLEMENT = "evidence_record"
OFF = "merge record is off: open the app to renew the Team plan"
_KEY = re.compile(r"ssh-ed25519 [A-Za-z0-9+/]+=*")


def _keygen(*args: str, text: str = "") -> subprocess.CompletedProcess:
    # a session of its own: Ctrl-C on a run does not cut a signature off
    return subprocess.run(["ssh-keygen", *args], input=text, capture_output=True, encoding="utf-8", errors="replace",
                          timeout=10, start_new_session=True)


def _made(r: subprocess.CompletedProcess) -> str:
    if r.returncode != 0:
        raise OSError(f"ssh-keygen: {' '.join(r.stderr.split()) or f'exit {r.returncode}'}")
    return r.stdout


def _key_file() -> Path:
    """The private key, made on first use. Made inside its own folder, which every running sandbox already hides: a
    folder renamed into its place would drop a Linux sandbox's cover."""
    d = sandbox.merge_key_dir()
    d.mkdir(mode=0o700, parents=True, exist_ok=True)
    key = d / "key"
    if not key.exists():
        with (d / "lock").open("w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)   # two runs at once: the second takes the first one's key
            if not key.exists():
                with tempfile.TemporaryDirectory(dir=d) as tmp:
                    _made(_keygen("-q", "-t", "ed25519", "-N", "", "-C", "practorum", "-f", f"{tmp}/key"))
                    os.replace(f"{tmp}/key.pub", d / "key.pub")   # the private key last: once it is there, both are
                    os.replace(f"{tmp}/key", key)
    return key


def public_key(text: str) -> str:
    """The type and base64 of a public key file's text, without its comment."""
    return " ".join(text.split()[:2])


def own_key() -> str:
    """This computer's public key, or "" when it has none yet."""
    try:
        return public_key((sandbox.merge_key_dir() / "key.pub").read_text())
    except (OSError, ValueError):
        return ""


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _read(line: bytes) -> tuple[dict, dict] | None:
    """(the line, its record) or None for a line that is not one."""
    try:
        entry = json.loads(line)
        record = json.loads(entry["record"])
        entry["record"].encode()   # a lone surrogate has no bytes to sign
        ok = isinstance(record, dict) and isinstance(entry["sig"], str) and isinstance(entry["key"], str)
    except (ValueError, KeyError, TypeError, RecursionError):
        return None
    return (entry, record) if ok else None


def _lines(data: bytes) -> list[tuple[dict, dict] | None]:
    return [_read(ln) for ln in data.split(b"\n") if ln.strip()]


def append(root: Path, record: dict) -> str:
    """Add one signed line to `root`/merges.jsonl. Returns "" or why the line is not signed; OSError when it could
    not be written."""
    f = Path(root) / "merges.jsonl"
    data = f.read_bytes() if f.exists() else b""
    last = next((x for x in reversed(_lines(data)) if x), None)
    record = json.loads(runsecrets.mask(json.dumps(record)))
    text = json.dumps({**record, "v": 1, "n": (last[1].get("n") or 0) + 1 if last else 1,
                       "prev": _sha(last[0]["record"].encode()) if last else "", "ts": _now()}, sort_keys=True)
    sig = key = why = ""
    if not shutil.which("ssh-keygen"):
        why = "not signed: ssh-keygen is not on this computer"
    else:
        try:
            private = _key_file()
            key = own_key()
            sig = _made(_keygen("-Y", "sign", "-f", str(private), "-n", NAMESPACE, text=text))
        except (OSError, subprocess.SubprocessError) as e:
            sig, why = "", f"not signed: {e}"
    with f.open("ab") as out:   # a line a crash cut off ends here, so this one stays whole
        out.write((b"\n" if data and not data.endswith(b"\n") else b"")
                  + json.dumps({"record": text, "sig": sig, "key": key}).encode() + b"\n")
    return why


def entitled() -> str:
    """Whether this user's plan writes merge records: "on", "expired" (the app renews the token while it is open) or
    "off". Read from the token the app keeps, whose signature is not checked here: the standard library has no Ed25519,
    and the code is open, so this is a label of what is paid for, not a lock."""
    try:
        body = json.loads((state_dir() / "account.json").read_text())["token"].split(".")[1]
        payload = json.loads(base64.urlsafe_b64decode(body + "=" * (-len(body) % 4)))
        if not isinstance(payload["ent"], list) or ENTITLEMENT not in payload["ent"]:
            return "off"
        return "on" if payload["exp"] > time.time() else "expired"
    except (OSError, ValueError, KeyError, TypeError, IndexError, AttributeError):
        return "off"


def record_merge(space: ContextSpace, repo: Path, feature: Feature, *, before: str, branch: str, commands_approved: bool,
                 rechecked: list[str], builder, reviewer) -> None:
    """Sign a record of the merge that just landed `feature`, while its work `branch` is still there. Never raises: what
    goes wrong is a warning in the feature's session. A stop waits until the line is whole."""
    def warn(text: str, once: bool = False) -> None:
        if once and any(r.get("event") == "warning" and str(r.get("text")).endswith(text) for r in space.all_records()):
            return
        space.append_record(feature.worker_session or "gate", {
            "event": "warning", "text": text if text == OFF else f"merge record of {feature.id}: {text}"})

    with gitutil._stop_waits():
        try:
            plan = entitled()
            if plan == "on":
                why = append(space.root, _merge(space, repo, feature, before, branch, commands_approved, rechecked, builder, reviewer))
                if why:
                    warn(why, once=True)
            elif plan == "expired":
                warn(OFF, once=True)
        except Exception as e:
            try:
                warn(str(e))
            except Exception:
                pass   # the run's own next record meets the same disk or budget


def _merge(space, repo, f: Feature, before: str, branch: str, commands_approved: bool, rechecked: list[str], builder, reviewer) -> dict:
    def engine(e) -> dict:
        return {"engine": e.name, "model": getattr(e, "model", None) or ""}
    judge = next((c for c in f.checks if c.kind == "judge"), None)
    return {
        "run": space.root.name, "engine_version": __version__,
        "feature": {"id": f.id, "description": f.description, "spec": f.spec, "expected": f.expected, "deps": f.deps,
                    "stage": f.milestone, "attempts": f.attempts},
        "commands_approved": commands_approved,
        "replanned": "repair" in f.spec or any(r.get("event") == "replan" and f.id in r["into"] for r in space.all_records()),
        "checks": [{"id": c.id, "kind": c.kind, "params": c.params, "status": c.status,
                    "log": os.path.relpath(c.log, space.root) if c.log else "",
                    "log_sha256": (_log_sha(space.root, os.path.relpath(c.log, space.root)) or "") if c.log else ""}
                   for c in f.checks if c.kind != "judge"],
        "rechecked": rechecked,
        "builder": engine(builder),
        "reviewer": {**engine(reviewer), "ok": judge.status == "pass", "note": judge.detail} if judge else None,
        "before": before, "head": gitutil.head(repo), "commit": f.commit_id,
        "tree": gitutil._git(repo, "rev-parse", "HEAD^{tree}"), "tested_tree": gitutil._git(repo, "rev-parse", f"{branch}^{{tree}}"),
    }


def _log_sha(folder: Path, log: str) -> str | None:
    """The hash of a check's output file, or None when it is not there or not inside the run folder."""
    try:
        root, p = Path(folder).resolve(), (Path(folder) / log).resolve()
        return _sha(p.read_bytes()) if root in p.parents and p.is_file() else None
    except (OSError, ValueError):
        return None


def _bad_signature(entry: dict) -> str:
    """Why the line's signature is not good, or ""."""
    if not _KEY.fullmatch(entry["key"]):   # it goes into a file where other words would be options
        return "signature does not match"
    with tempfile.TemporaryDirectory() as tmp:
        signers, sig = Path(tmp, "signers"), Path(tmp, "sig")
        signers.write_text(f"practorum {entry['key']}\n")
        sig.write_text(entry["sig"], encoding="utf-8", errors="replace")
        try:
            r = _keygen("-Y", "verify", "-f", str(signers), "-I", "practorum", "-n", NAMESPACE, "-s", str(sig),
                        text=entry["record"])
        except (OSError, subprocess.SubprocessError) as e:
            return f"signature could not be checked: {e}"
    return "" if r.returncode == 0 else "signature does not match"


def verify(path: Path, repo: Path | None = None, key: str | None = None) -> dict:
    """Check a run folder's merges.jsonl, or such a file: {"merges", "problems", "notes", "key"}. `key` is the text of
    the public key file the lines must be signed with; without it they must all have the first one's. The file may come
    from somebody else, so nothing in it is trusted."""
    path = Path(path)
    folder = path if path.is_dir() else path.parent
    f = path / "merges.jsonl" if path.is_dir() else path
    lines = _lines(f.read_bytes())
    problems: list[str] = []
    notes: list[str] = []
    if key is None:
        expected = next((x[0]["key"] for x in lines if x and x[0]["sig"]), "")
    else:
        expected = public_key(key)
        if not _KEY.fullmatch(expected):
            problems.append("the key given is not a key that signs merge records")
    prev, seen, missing = "", set(), []
    for n, x in enumerate(lines, 1):
        if not x:
            problems.append(f"line {n}: unreadable")
            continue
        entry, record = x
        why = ("not signed" if not entry["sig"] else "signed with another key" if entry["key"] != expected
               else _bad_signature(entry))
        if why:
            problems.append(f"line {n}: {why}")
        if record.get("prev") != prev:
            problems.append(f"line {n}: a line before it was changed or removed")
        prev = _sha(entry["record"].encode())
        feature = record.get("feature")
        seen.add((_shown(feature.get("id")) if isinstance(feature, dict) else "", _shown(record.get("commit"))))
        checks = record.get("checks")
        for c in checks if isinstance(checks, list) else []:
            if not isinstance(c, dict) or not isinstance(c.get("log"), str) or not c["log"]:
                continue
            now = _log_sha(folder, c["log"])
            if now is None:
                missing.append(_shown(c.get("id")))
            elif now != c.get("log_sha256"):
                problems.append(f"line {n}: the output of check {_shown(c.get('id'))} was changed")
        if record.get("tree") != record.get("tested_tree"):
            notes.append(f"line {n}: the merged code differs from the code the checks ran on")
        if repo is not None:
            _compare(repo, f"line {n}: commit {_shown(record.get('head'))}", record, problems, notes)
    if (folder / "sessions").is_dir():
        # with its commit: a line of another run, whose feature may have the same id, does not count
        merged = dict.fromkeys((_shown(r.get("feature")), _shown(r.get("commitId")))
                               for r in ContextSpace(folder).all_records() if r.get("event") == "merged")
        problems += [f"merge of {m[0]} has no line" for m in merged if m not in seen]
    else:
        notes.append("only the run folder can show that lines at the end are missing")
    if missing:
        notes.append("the output of these checks is not here, so it was not compared: " + ", ".join(missing))
    if expected and key is None:
        notes.append("signed on this computer" if expected == own_key() else
                     "the key is not known here: compare it with the sender's")
    return {"merges": sum(1 for x in lines if x), "problems": problems, "notes": notes, "key": fingerprint(expected)}


def _shown(value) -> str:
    """A value from the file as it may go to a terminal: one line, no control characters."""
    return "".join(ch if ch.isprintable() else "?" for ch in str(value))[:200]


def _compare(repo: Path, commit: str, record: dict, problems: list[str], notes: list[str]) -> None:
    """Compare a record's merge with the repo's history; `commit` starts each message."""
    head = record.get("head")
    if not isinstance(head, str) or not re.fullmatch(r"[0-9a-f]{40,64}", head):   # never an option to git
        problems.append(f"{commit} is not in this repo")
        return
    tree = gitutil.run(repo, "rev-parse", "--verify", "--quiet", f"{head}^{{tree}}")
    if tree.returncode != 0:
        problems.append(f"{commit} is not in this repo")
    elif tree.stdout.strip() != record.get("tree"):
        problems.append(f"{commit} holds other code than the line says")
    elif gitutil.run(repo, "merge-base", "--is-ancestor", head, "HEAD").returncode != 0:
        notes.append(f"{commit} is not in the branch that is checked out")


def fingerprint(key: str) -> str:
    """A public key as `ssh-keygen -l` shows it."""
    if not _KEY.fullmatch(key):
        return ""
    try:
        blob = base64.b64decode(key.split()[1])
    except ValueError:
        return ""
    return "SHA256:" + base64.b64encode(hashlib.sha256(blob).digest()).decode().rstrip("=")
