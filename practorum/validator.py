"""Validator: confirm a feature against its written checks, in its checkout.

Deterministic checks run here (file_equals, file_contains, tests_pass). In the
real build this is also where a different-vendor judge model reviews the diff;
that judge plugs in behind the same call and only sharpens, never relaxes, these
checks. The validator never trusts the worker's self-report.
"""
from __future__ import annotations
import json
import os
import re
import shlex
from pathlib import Path

from . import procs, runsecrets
from . import sandbox as sandboxing
from .contract import Feature, Check
from .space import ContextSpace

TESTS_TIMEOUT = 900.0   # seconds one tests_pass command may run
EVIDENCE_MAX = 256_000   # characters of a check's output kept in its evidence file (the end, which says why)


def _inside(checkout: Path, path: str) -> Path | None:
    """`path` inside the checkout, or None when it points outside it."""
    root = checkout.resolve()
    p = (root / path).resolve()
    return p if root in p.parents else None


def _check_file_equals(checkout: Path, c: Check) -> tuple[bool, str]:
    p = _inside(checkout, c.params["path"])
    want = c.params["content"]
    if p is None:
        return False, "path escapes the checkout"
    if not p.exists():
        return False, "missing"
    got = p.read_text()
    if got.rstrip("\n") == want.rstrip("\n"):
        return True, "ok"
    return False, f"content mismatch (got {got[:40]!r})"


def _check_file_contains(checkout: Path, c: Check) -> tuple[bool, str]:
    p = _inside(checkout, c.params["path"])
    needle = c.params["needle"]
    if p is None:
        return False, "path escapes the checkout"
    if not p.exists():
        return False, "missing"
    return (True, "ok") if needle in p.read_text() else (False, "needle not found")


def save_evidence(log: Path, head: str, out, err="") -> None:
    """Keep a command's full output (its end, when longer than EVIDENCE_MAX) for the run view."""
    def text(v):
        return v.decode(errors="replace") if isinstance(v, bytes) else str(v or "")
    body = f"{head}\n\n--- stdout ---\n{text(out)}\n--- stderr ---\n{text(err)}"
    if len(body) > EVIDENCE_MAX:
        body = f"({len(body) - EVIDENCE_MAX} characters cut from the start)\n" + body[-EVIDENCE_MAX:]
    log.parent.mkdir(parents=True, exist_ok=True)
    log.write_text(runsecrets.mask(body))   # a check that printed a run secret


def _check_tests_pass(checkout: Path, c: Check, sandbox: bool = False, env: dict | None = None,
                      log: Path | None = None, root: Path | None = None) -> tuple[bool, str]:
    # No shell: the command may be model-generated later, so never let it reach
    # a shell. shlex.split handles the ordinary "prog arg arg" test commands.
    argv = shlex.split(c.params["command"])
    if sandbox:   # it may write only in the worktree (`root`, else the checkout), temp folders and caches
        argv = sandboxing.wrap(argv, [root or checkout])
    head = f"$ {c.params['command']}\n(in {checkout})"
    # its own process group: a timeout ends the test runner's children too
    code, out, err = procs.run(argv, TESTS_TIMEOUT, cwd=checkout, env={**os.environ, **env} if env else None)
    if code is None:
        if log:
            save_evidence(log, head + f"\ntimed out after {TESTS_TIMEOUT:.0f}s", out, err)
        return False, f"timed out after {TESTS_TIMEOUT:.0f}s"
    ok = code == 0
    if log:
        save_evidence(log, head + f"\nexit {code}", out, err)
    # masked before it is cut: a cut through a run secret would leave a part no mask finds
    return ok, ("ok" if ok else f"exit {code}: {runsecrets.mask(err or out)[-120:]}")


_CHECKERS = {
    "file_equals": _check_file_equals,
    "file_contains": _check_file_contains,
    "tests_pass": _check_tests_pass,
}


_SHELL_OPS = set("();<>|&")
_SHELL_EXPANSION = re.compile(r"\$[A-Za-z_{(]|`")
_ENV_PREFIX = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")


def shell_syntax(command: str) -> str | None:
    """The first piece of `command` that only a shell understands, or None.

    Check commands run without a shell (they can be model-written), so a pipe,
    `&&`, a redirect, `$(...)`, `$VAR` or a `VAR=value` prefix can never work.
    """
    lex = shlex.shlex(command, posix=True, punctuation_chars=True)
    lex.whitespace_split = True
    try:
        tokens = list(lex)
    except ValueError:
        return None   # unbalanced quotes: the check itself reports that when it runs
    for n, tok in enumerate(tokens):
        if set(tok) <= _SHELL_OPS or _SHELL_EXPANSION.search(tok) or (n == 0 and _ENV_PREFIX.match(tok)):
            return tok
    return None


def evidence_file(folder: Path, c: Check) -> Path:
    """Where a check's output is kept inside an evidence folder."""
    return Path(folder) / f"{re.sub(r'[^A-Za-z0-9._-]+', '-', c.id).strip('.-') or 'check'}.log"


def run_check(checkout: str | Path, c: Check, sandbox: bool = False, env: dict | None = None,
              evidence: Path | None = None, root: str | Path | None = None) -> tuple[bool, str]:
    """Run one deterministic check. A check that cannot run fails; it never raises.

    `env` adds variables for a command (the services' ports); with `evidence` (a folder) a command's full
    output is kept there and `c.log` names the file. `root`: the worktree a command may write in, when `checkout`
    is a working folder inside it (default: the checkout).
    """
    checker = _CHECKERS.get(c.kind)
    if checker is None:
        return False, f"unknown check kind {c.kind}"
    try:
        if c.kind == "tests_pass":
            log = evidence_file(evidence, c) if evidence else None
            if log:
                c.log = str(log)
            return _check_tests_pass(Path(checkout), c, sandbox, env, log, Path(root) if root else None)
        return checker(Path(checkout), c)
    except KeyError as e:
        return False, f"check has no {e} param"
    except Exception as e:   # bad quoting, missing program, unreadable file, wrong param type
        return False, f"could not run: {e}"


def validate_feature(feature: Feature, checkout: str | Path, sandbox: bool = False, env: dict | None = None,
                     evidence: Path | None = None, root: str | Path | None = None) -> bool:
    all_ok = bool(feature.checks)   # nothing to check is not a pass
    for c in feature.checks:
        ok, detail = run_check(checkout, c, sandbox, env, evidence, root)
        c.status = "pass" if ok else "fail"
        c.detail = detail
        all_ok = all_ok and ok
    return all_ok


def run_judge(engine, feature: Feature, checkout: str | Path, sink=None) -> tuple[bool, str]:
    """Ask a validator engine for a second opinion, if it offers one.

    Returns (ok, note). An engine with no `judge` method abstains (passes).
    """
    judge = getattr(engine, "judge", None)
    if judge is None:
        return True, "no judge configured"
    return judge(feature, Path(checkout), sink=sink)


def run_issue_review(engine, feature: Feature, issues: list[str], checkout: str | Path,
                     sink=None) -> list[dict] | None:
    """Ask the reviewer whether each issue the builder found is handled or harmless: one {issue, ok, note} each.

    None when the engine cannot review (it abstains, like a missing judge).
    """
    review = getattr(engine, "review_issues", None)
    if review is None:
        return None
    return review(feature, list(issues), Path(checkout), sink=sink)


def run_user_tests(engine, scenarios: list[str], checkout: str | Path, sandbox: bool = False,
                   sink=None, env: dict | None = None) -> list[dict] | None:
    """Have the tester try each scenario in the checkout: one {scenario, ok, evidence} each.

    `env` holds the running services' ports. None when the engine has no tester (it abstains, like a missing judge).
    """
    tester = getattr(engine, "user_test", None)
    if tester is None:
        return None
    return tester(list(scenarios), Path(checkout), sink=sink, sandbox=sandbox, env=env or {})


SHOT_TYPES, SHOTS_MAX, SHOT_BYTES = (".png", ".jpg", ".jpeg"), 10, 5_000_000


def keep_screenshots(checkout: str | Path, evidence: Path) -> list[str]:
    """Move the images a tester saved in the checkout's screenshot folder into `evidence`; their new paths.

    Only plain image files (no links: the checkout is the agent's) of a sane size, at most SHOTS_MAX.
    """
    from .engine.cli_agent import SHOTS
    folder = Path(checkout) / SHOTS
    if folder.is_symlink() or not folder.is_dir():
        return []
    kept = []
    for p in sorted(folder.iterdir()):
        if len(kept) >= SHOTS_MAX:
            break
        if p.is_symlink() or not p.is_file() or p.suffix.lower() not in SHOT_TYPES or p.stat().st_size > SHOT_BYTES:
            continue
        dest = Path(evidence) / re.sub(r"[^A-Za-z0-9._-]+", "-", p.name)
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(p.read_bytes())
        kept.append(str(dest))
    return kept


def write_state(space: ContextSpace, features: list[Feature]) -> None:
    state = {f.id: {"status": f.status,   # the output is masked, never the ids
                    "checks": {c.id: {"status": c.status, "detail": runsecrets.mask(c.detail)} for c in f.checks}}
             for f in features}
    space.put_document("validation-state.json", json.dumps(state, indent=2), mask=False)
