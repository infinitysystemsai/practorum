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
from functools import partial
from pathlib import Path

from . import __version__, gitutil, runsecrets, sandbox
from .contract import Feature
from .space import ContextSpace, _now, is_own_run
from .worker import state_dir

NAMESPACE = "practorum-merge"
ENTITLEMENT = "evidence_record"
OFF = "merge record is off: open the app to renew the Team plan"
_KEY = re.compile(r"ssh-ed25519 [A-Za-z0-9+/]+=*")
_SIG = re.compile(r"-----BEGIN SSH SIGNATURE-----\n[A-Za-z0-9+/=\n]+-----END SSH SIGNATURE-----\n?")
LOG_MAX = 4 * 1024 * 1024   # a check keeps the last 256 KB of its output: a longer file is not one a run wrote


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
    if not (d / "key.pub").exists():   # moved away, for example to send it: made again from the private key
        (d / "key.pub").write_text(_made(_keygen("-y", "-f", str(key))))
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


def _line(record: str, sig: str, key: str) -> bytes:
    return json.dumps({"record": record, "sig": sig, "key": key}).encode()


def _read(line: bytes) -> tuple[dict, dict] | None:
    """(the line, its record) or None for a line that is not one, also when it holds more than a run writes: that part
    would not be signed."""
    try:
        entry = json.loads(line)
        if line.strip() != _line(entry["record"], entry["sig"], entry["key"]):
            return None
        record = json.loads(entry["record"])
        entry["record"].encode()   # a lone surrogate has no bytes to sign
        ok = isinstance(record, dict) and isinstance(entry["sig"], str) and isinstance(entry["key"], str)
    except (ValueError, KeyError, TypeError, RecursionError):
        return None
    return (entry, record) if ok else None


def _lines(data: bytes) -> list[tuple[dict, dict] | None]:
    return [_read(ln) for ln in data.split(b"\n") if ln.strip()]


def _bytes(f: Path) -> bytes:
    if f.exists() and not f.is_file():   # a pipe would never end
        raise OSError(f"{f.name} is not a plain file")
    return f.read_bytes()


def append(root: Path, record: dict) -> str:
    """Add one signed line to `root`/merges.jsonl. Returns "" or why the line is not signed; OSError when it could
    not be written."""
    f = Path(root) / "merges.jsonl"
    data = _bytes(f) if f.exists() else b""
    last = next((x for x in reversed(_lines(data)) if x), None)
    number = last[1].get("n") if last else 0
    record = json.loads(runsecrets.mask(json.dumps(record)))
    text = json.dumps({**record, "v": 1, "n": number + 1 if isinstance(number, int) else 1,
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
                  + _line(text, sig, key) + b"\n")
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
                 landed: list[Feature], builder, reviewer, approved_by_user: bool | None = None, rules=None) -> dict | None:
    """Sign a record of the merge that just landed `feature`, while its work `branch` is still there. `landed`: the
    features merged before it, whose checks the merge gate ran again. `approved_by_user`: True when the user said yes to
    this merge, None when nobody was asked. `rules`: the team's that applied (team.Team). Gives the line, None when there is none. Never raises: what goes wrong is a warning in the feature's session. A stop waits until the line is whole."""
    def warn(text: str, once: bool = False) -> None:
        if once and any(r.get("event") == "warning" and str(r.get("text")).endswith(text) for r in space.all_records()):
            return
        space.append_record(feature.worker_session or "gate", {
            "event": "warning", "text": text if text == OFF else f"merge record of {feature.id}: {text}"})

    with gitutil._stop_waits():
        try:
            plan = entitled()
            if plan == "on":
                why = append(space.root, {
                    **_merge(space, repo, feature, before, branch, commands_approved, landed, builder, reviewer),
                    "approved_by_user": approved_by_user,
                    "team_rules": {"org": rules.org, "version": rules.version, "sha256": rules.sha256} if rules and rules.org else None})
                if why:
                    warn(why, once=True)
                return _lines(_bytes(space.root / "merges.jsonl"))[-1][0]
            elif plan == "expired":
                warn(OFF, once=True)
        except Exception as e:
            try:
                warn(str(e))
            except Exception:
                pass   # the run's own next record meets the same disk or budget
    return None


def replanned(space: ContextSpace, f: Feature) -> bool:
    """Was `f` planned during the run: by a re-plan, or as the repair of a whole-repo check?"""
    return "repair" in f.spec or any(r.get("event") == "replan" and f.id in r["into"] for r in space.all_records())


def _merge(space, repo, f: Feature, before: str, branch: str, commands_approved: bool, landed: list[Feature], builder, reviewer) -> dict:
    def engine(e) -> dict:
        return {"engine": e.name, "model": getattr(e, "model", None) or ""}
    judge = next((c for c in f.checks if c.kind == "judge"), None)
    return {
        "run": space.root.name, "engine_version": __version__,
        "feature": {"id": f.id, "description": f.description, "spec": f.spec, "expected": f.expected, "deps": f.deps,
                    "stage": f.milestone, "attempts": f.attempts},
        "commands_approved": commands_approved,
        "replanned": replanned(space, f),
        "checks": [{"id": c.id, "kind": c.kind, "params": c.params, "status": c.status,
                    "log": os.path.relpath(c.log, space.root) if c.log else "",
                    "log_sha256": (_log_sha(space.root, os.path.relpath(c.log, space.root)) or "") if c.log else ""}
                   for c in f.checks if c.kind != "judge"],
        "rechecked": [c.id for g in landed for c in g.checks if c.kind != "judge"],
        # signed here, so a line that was taken out before this merge shows
        "landed": [{"feature": g.id, "commit": g.commit_id} for g in landed],
        "builder": engine(builder),
        "reviewer": {**engine(reviewer), "ok": judge.status == "pass", "note": judge.detail} if judge else None,
        "before": before, "head": gitutil.head(repo), "commit": f.commit_id,
        "tree": gitutil._git(repo, "rev-parse", "HEAD^{tree}"), "tested_tree": gitutil._git(repo, "rev-parse", f"{branch}^{{tree}}"),
    }


def _log_sha(folder: Path, log: str) -> str | None:
    """The hash of a check's output file ("": too long to be one), or None when it is not there or not inside the run
    folder."""
    try:
        root, p = Path(folder).resolve(), (Path(folder) / log).resolve()
        if root not in p.parents or not p.is_file():
            return None
        return _sha(p.read_bytes()) if p.stat().st_size <= LOG_MAX else ""
    except (OSError, ValueError, RuntimeError):   # RuntimeError: links in a circle, before Python 3.13
        return None


def _bad_signature(entry: dict) -> str:
    """Why the line's signature is not good, or ""."""
    # the key goes into a file where other words would be options; text after a signature's end would not be checked
    if not _KEY.fullmatch(entry["key"]) or not _SIG.fullmatch(entry["sig"]):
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
    """Check a run folder's merges.jsonl, or such a file: {"merges", "problems", "notes", "key", "run", "rules"}. `rules`: which rules of
    a team the lines say applied, each once; a line from before they were recorded says nothing. `key` is the text
    of the public key file the lines must be signed with; without it, a run of this computer must have this computer's, and
    in another file all lines must have the first one's. The file may come from somebody else, so nothing in it is trusted."""
    path = Path(path)
    folder = path if path.is_dir() else path.parent
    f = path / "merges.jsonl" if path.is_dir() else path
    lines = _lines(_bytes(f))
    problems: list[str] = []
    notes: list[str] = []
    first = next((x[0]["key"] for x in lines if x and x[0]["sig"]), "")
    if key is None:
        expected = own_key() if is_own_run(folder) else first
        if first and not expected:   # never the file's own key instead: anybody could have signed it
            problems.append("this computer's key is gone, so nothing shows who signed: give a saved key.pub with --key")
    else:
        expected = public_key(key)
        if not _KEY.fullmatch(expected):
            problems.append("the key given is not a key that signs merge records")
    run = next((x[1].get("run") for x in lines if x), None)
    prev, seen, missing = "", set(), []
    rules: dict[str, None] = {}
    merged: dict[tuple[str, str], None] = {}   # each merge that must have a line: (feature, commit)
    hashes: dict[str, str | None] = {}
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
        if record.get("run") != run:
            problems.append(f"line {n}: from another run, {_shown(record.get('run'))}")
        if "team_rules" in record:
            r = record["team_rules"]
            rules["none" if r is None else f"version {_shown(r.get('version'))} ({_shown(r.get('sha256'))[:12]})" if isinstance(r, dict) else "unreadable"] = None
        landed = record.get("landed")
        for m in landed if isinstance(landed, list) else []:
            merge = (_shown(m.get("feature")), _shown(m.get("commit"))) if isinstance(m, dict) else ("", "")
            if merge not in seen:
                merged[merge] = None
        feature = record.get("feature")
        seen.add((_shown(feature.get("id")) if isinstance(feature, dict) else "", _shown(record.get("commit"))))
        checks = record.get("checks")
        for c in checks if isinstance(checks, list) else []:
            if not isinstance(c, dict) or not isinstance(c.get("log"), str) or not c["log"]:
                continue
            if c["log"] not in hashes:
                hashes[c["log"]] = _log_sha(folder, c["log"])
            now = hashes[c["log"]]
            if now is None:
                missing.append(_shown(c.get("id")))
            elif not now or now != c.get("log_sha256"):
                problems.append(f"line {n}: the output of check {_shown(c.get('id'))} was changed")
        if record.get("tree") != record.get("tested_tree"):
            notes.append(f"line {n}: the merged code differs from the code the checks ran on")
        if record.get("head") and record.get("head") == record.get("before"):
            notes.append(f"line {n}: this merge added nothing: the code was already on the branch")
        if repo is not None:
            _compare(repo, f"line {n}: commit {_shown(record.get('head'))}", record, problems, notes)
    if (folder / "sessions").is_dir():
        # with its commit: a line of another run, whose feature may have the same id, does not count
        try:
            for log in folder.glob("sessions/*/records.jsonl"):
                if not log.is_file():
                    raise OSError(f"{log.parent.name}/{log.name} is not a plain file")
            merged.update(dict.fromkeys((_shown(r.get("feature")), _shown(r.get("commitId")))
                                        for r in ContextSpace(folder).all_records() if r.get("event") == "merged"))
        except (OSError, RecursionError) as e:
            problems.append(f"the run log cannot be read: {_shown(e)}")
        if run and run != folder.name:
            notes.append(f"this is the record of {_shown(run)}, not of {_shown(folder.name)}")
    else:
        notes.append("only the run folder can show that lines at the end are missing")
    problems += [f"merge of {m[0]} has no line" for m in merged if m not in seen]
    if missing:
        notes.append("the output of these checks is not here, so it was not compared: " + ", ".join(missing))
    if first and key is None:
        notes.append("signed on this computer" if first == own_key() else
                     "the key is not known here: compare it with the sender's")
    return {"merges": sum(1 for x in lines if x), "problems": problems, "notes": notes, "key": fingerprint(expected),
            "run": _shown(run or ""), "rules": list(rules)}


def _shown(value) -> str:
    """A value from the file as it may go to a terminal: one line, no control characters."""
    return "".join(ch if ch.isprintable() else "?" for ch in str(value))[:200]


def _compare(repo: Path, commit: str, record: dict, problems: list[str], notes: list[str]) -> None:
    """Compare a record's merge with the repo's history; `commit` starts each message."""
    head = record.get("head")
    if not isinstance(head, str) or not re.fullmatch(r"[0-9a-f]{40,64}", head):   # never an option to git
        problems.append(f"{commit} is not in this repo")
        return
    # a repo from somebody else may say where to fetch a missing commit: git goes to no server here
    git = partial(gitutil.run, repo, errors="replace", env={"GIT_ALLOW_PROTOCOL": ""})
    tree = git("rev-parse", "--verify", "--quiet", f"{head}^{{tree}}")
    if tree.returncode != 0:
        problems.append(f"{commit} is not in this repo")
    elif tree.stdout.strip() != record.get("tree"):
        problems.append(f"{commit} holds other code than the line says")
    elif git("merge-base", "--is-ancestor", head, "HEAD").returncode != 0:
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
