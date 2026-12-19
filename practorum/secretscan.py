"""Secret scan: find likely secrets in the lines a change adds, before the engine commits them.

The rules live in secret_patterns.json, shared with the app. A hit is {"file", "line", "rule", "name", "length"}:
where it is and what kind, never the value or any part of it, so a hit can go into logs and messages.

The user can let one stopped commit through with a reason (Run -> Allow once): `allow_once` writes it into the
run folder, the next commit that the scan would stop takes it (and deletes it), and the run log records it.
"""
from __future__ import annotations
import json
import os
import re
from pathlib import Path

OVERRIDE = "secret-override.json"


def _load() -> list[tuple[str, str, re.Pattern]]:
    data = json.loads(Path(__file__).with_name("secret_patterns.json").read_text())
    return [(r["id"], r["name"], re.compile(r["regex"])) for r in data["rules"]]


RULES = _load()


def scan_line(text: str) -> list[dict]:
    """The rules that match one line: [{"rule", "name", "length"}]; a value of this run's secrets is one too, whatever
    its form (a service could have written it into a file of the worktree)."""
    from .runsecrets import VALUES   # here: the values this run put into its environment
    out = []
    for rid, name, rx in RULES:
        m = rx.search(text)
        if m:
            out.append({"rule": rid, "name": name, "length": len(m.group(1) if rx.groups else m.group(0))})
    out += [{"rule": "run-secret", "name": "a run secret", "length": len(v)} for v in VALUES if v in text][:1]
    return out


def _path(header: str) -> str:
    """The new path of a `+++ ` header line: `b/x`, `"b/x y"`, or /dev/null for a deleted file."""
    p = header[4:].rstrip("\r")
    if p.startswith('"') and p.endswith('"'):
        p = p[1:-1]
    return p[2:] if p.startswith("b/") else p


def scan_diff(diff: str) -> list[dict]:
    """Hits in the added lines of a unified diff (`git diff`, any context size)."""
    hits, file, line, in_hunk = [], "", 0, False
    for row in diff.split("\n"):   # not splitlines: a form feed inside a line must not shift the line numbers
        if row.startswith("diff --git "):
            in_hunk = False
        elif not in_hunk and row.startswith("+++ "):
            file = _path(row)
        elif row.startswith("@@"):
            m = re.match(r"@@ -\d+(?:,\d+)? \+(\d+)", row)
            in_hunk, line = bool(m), int(m.group(1)) if m else 0
        elif in_hunk and row.startswith("+"):
            hits += [{"file": file, "line": line, **h} for h in scan_line(row[1:])]
            line += 1
        elif in_hunk and row.startswith(" "):
            line += 1
    return hits


def describe(hits: list[dict]) -> str:
    """One line naming where the hits are and what kind, never their values."""
    shown = ", ".join(f"{h['file']}:{h['line']} ({h['name']})" for h in hits[:5])
    more = f" and {len(hits) - 5} more" if len(hits) > 5 else ""
    return f"possible secret{'s' if len(hits) > 1 else ''} in {shown}{more}"


def _seen(hits: list[dict]) -> set[tuple[str, str]]:
    return {(str(h.get("file")), str(h.get("rule"))) for h in hits if isinstance(h, dict)}


def allow_once(space: str | Path, reason: str, feature: str, hits: list[dict]) -> None:
    """Let the next commit of `feature` go through when the scan finds only these `hits` (by file and rule: the ones
    the user saw); `reason` goes into the run log."""
    reason = " ".join(str(reason).split())
    if not reason or len(reason) > 500:
        raise ValueError("give a reason of at most 500 characters")
    seen = sorted(_seen(hits))
    if not feature or not seen:
        raise ValueError("an override names the feature and the hits it allows")
    p = Path(space) / OVERRIDE
    tmp = p.with_suffix(".tmp")
    tmp.write_text(json.dumps({"reason": reason, "feature": feature, "hits": [{"file": f, "rule": r} for f, r in seen]}))
    os.replace(tmp, p)


def take_override(space: str | Path, feature: str, hits: list[dict]) -> str:
    """The run's override reason when it was given for `feature` and covers every one of `hits`; it is deleted as it is
    taken (used once). "" otherwise, and an override for other hits stays for the commit it was given for."""
    p = Path(space) / OVERRIDE
    try:
        got = json.loads(p.read_text())
        reason, allowed = got.get("reason"), _seen(got.get("hits") or [])
        if got.get("feature") != feature or not isinstance(reason, str) or not reason.strip() or not _seen(hits) <= allowed:
            return ""
        p.unlink()
    except (OSError, ValueError, AttributeError, TypeError):
        return ""
    return reason.strip()
