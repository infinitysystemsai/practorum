"""Worker: build one feature in its own git worktree, then commit and hand off.

Each worker is an isolated session: a fresh branch off the current base, its own
checkout, one task. It records a handoff (commit id + summary) into the context
space, as a handoff JSON per feature.
"""
from __future__ import annotations
import contextlib
import copy
import inspect
import json
import os
import shutil
import subprocess
import time
from pathlib import Path

from . import gitutil, procs, risk, secretscan
from . import sandbox as sandboxing
from .contract import Feature, safe_id
from .engine.cli_agent import extract_json
from .space import ContextSpace, path_name
from .tree import SessionTree
from .validator import _inside

SETUP_TIMEOUT = 900.0   # seconds the repo's worktree setup command may run


class WorkResult:
    def __init__(self, session_id: str, branch: str, worktree: Path,
                 commit_id: str | None, summary: str):
        self.session_id = session_id
        self.branch = branch
        self.worktree = worktree
        self.commit_id = commit_id
        self.summary = summary


def work_prefix(space: ContextSpace) -> str:
    """Branch namespace of one run's work branches (the PR branch owns `practorum/<run>`)."""
    return f"practorum-work/{safe_id(space.root.name).strip('.-') or 'run'}/"


def work_names(space: ContextSpace, feature_id: str, attempt: int) -> tuple[str, Path]:
    """Branch and checkout folder of one build attempt."""
    name = f"{feature_id}-a{attempt}"
    return work_prefix(space) + name, space.root / "worktrees" / name


def state_dir() -> Path:
    """The app's own state folder (`PRACTORUM_STATE`, else `~/.practorum`): never inside a repo."""
    return Path(os.environ.get("PRACTORUM_STATE") or Path.home() / ".practorum")


def track_files(ws: str) -> list[str]:
    """A track's shared folder (`<state>/tracks/<ws>/files`), for the agents to read without a prompt;
    empty unless it is a real folder."""
    d = state_dir() / "tracks" / ws / "files"
    return [str(d)] if ws.isalnum() and d.is_dir() and not d.is_symlink() else []


def project_repo(repo: str | Path) -> Path:
    """The project whose settings (rules, worktree setup, services, run secrets) apply in `repo`: the repo itself, or,
    for a checkout made inside a project's `.practorum` folder (a compare side, a pull request's checkout), that project."""
    p = Path(repo).resolve()
    return next((d.parent for d in p.parents if d.name == ".practorum"), p)


def worktree_file(repo: Path) -> Path:
    """Where a repo's worktree setup lives. Not in the repo: a cloned repo must not bring a command
    that runs here. The desktop app writes the same name (`worktree_file` in lib.rs)."""
    return state_dir() / "worktrees" / f"{path_name(str(project_repo(repo)))}.json"


def worktree_profile(repo: Path, profile: str = "") -> dict:
    """A repo's worktree profile: {copy: paths or globs to copy in, setup: command, prompt: text put before the first
    message or brief that uses it, cleanup: command the app runs in a worktree before it removes it}. Empty when there
    is none. `profile` names one of the profiles Settings → Worktrees saves; "" is the default one (the top-level keys)."""
    p = worktree_file(repo)
    if not p.is_file():
        if profile:
            raise ValueError(f"the worktree profile {profile!r} does not exist (Settings → Worktrees)")
        return {"copy": [], "setup": "", "prompt": "", "cleanup": ""}
    try:
        data = json.loads(p.read_text())
        if profile:
            data = next((x for x in data.get("profiles") or [] if isinstance(x, dict) and x.get("name") == profile), None)
            if data is None:
                raise ValueError(f"the worktree profile {profile!r} does not exist (Settings → Worktrees)")
        return {"copy": [str(c) for c in data.get("copy") or []],
                **{k: str(data.get(k) or "").strip() for k in ("setup", "prompt", "cleanup")}}
    except (AttributeError, TypeError, json.JSONDecodeError):
        raise ValueError(f"{p} is not valid: it needs {{\"copy\": [paths], \"setup\": \"command\"}}") from None


def worktree_config(repo: Path, profile: str = "") -> tuple[list[str], str]:
    """A repo's worktree setup: (paths or globs to copy in, setup command). Empty when there is none."""
    p = worktree_profile(repo, profile)
    return p["copy"], p["setup"]


def with_profile_prompt(repo: Path, profile: str, brief: str) -> str:
    """The brief with the profile's prompt (the user's own text from Settings → Worktrees) before it, when it has one."""
    prompt = worktree_profile(repo, profile)["prompt"]
    return f"{prompt}\n\n{brief}" if prompt else brief


def _mark_profile(wt: Path, profile: str) -> None:
    """Which profile set the worktree up, in git's folder for it (never the checkout): its cleanup is found by this."""
    r = gitutil.run(wt, "rev-parse", "--absolute-git-dir")
    if r.returncode == 0 and r.stdout.strip():
        (Path(r.stdout.strip()) / "practorum-profile").write_text(profile)


def copy_into(repo: Path, wt: Path, patterns: list[str]) -> list[str]:
    """Copy untracked files a build needs (.env, node_modules) from the main checkout.

    A path outside the repo is refused, never followed: a link in the repo could point anywhere.
    """
    root, dest = repo.resolve(), Path(gitutil.real(wt))
    copied: list[str] = []
    for pat in patterns:
        if not pat.strip() or Path(pat).is_absolute() or ".." in Path(pat).parts:
            raise ValueError(f"worktree.json copy entry {pat!r} must be a relative path inside the repo")
        for src in sorted(root.glob(pat)):
            rel = src.relative_to(root)
            if rel.parts[0] in (".git", ".practorum"):   # git's own data, and the run folders (holding this worktree)
                continue
            dst = dest / rel
            if dst.exists() or dst.is_symlink():   # tracked: the checkout has it; never overwrite with local edits
                continue
            # a link in either checkout must not lead the copy out of it
            if _inside(root, str(rel)) is None or (dst.parent.resolve() != dest and _inside(dest, str(rel.parent)) is None):
                raise ValueError(f"worktree.json copy entry {pat!r} leads outside the repo ({rel})")
            dst.parent.mkdir(parents=True, exist_ok=True)
            if src.is_dir():
                shutil.copytree(src, dst, symlinks=True, dirs_exist_ok=True)   # links inside stay links
            else:
                shutil.copy2(src, dst)
            copied.append(str(rel))
    return copied


def setup_worktree(repo: Path, wt: Path, record, sandbox: bool = False, profile: str = "") -> None:
    """Copy files and run the repo's setup command (of `profile`, "" the default) in a fresh worktree;
    raise when setup fails.

    With `sandbox`, the command may write only in the worktree (and temp folders and caches).
    """
    patterns, command = worktree_config(repo, profile)
    if profile:
        _mark_profile(wt, profile)
    if not patterns and not command:
        return
    t0 = time.monotonic()
    copied = copy_into(repo, wt, patterns)
    ok, out = True, ""
    if command:
        # the user's own command from their repo settings, so a shell is fine here
        argv = ["/bin/sh", "-c", command]
        code, out, _ = procs.run(sandboxing.wrap(argv, [wt]) if sandbox else argv, SETUP_TIMEOUT, cwd=wt, merge=True)
        ok = code == 0
        why = f"exited {code}" if code is not None else f"timed out after {SETUP_TIMEOUT:.0f}s"
    tail = " ".join((out or "").split())[-400:]
    record({"event": "worktree_setup", "ok": ok, "copied": copied, "command": command,
            "duration": round(time.monotonic() - t0, 2), "output": tail})
    if not ok:
        raise RuntimeError(f"worktree setup `{command}` {why}: {tail[-200:]}")


HANDOFF_KEYS = ("left_undone", "issues_found", "verification", "tests_added", "skill_feedback")


def read_handoff(reply: str) -> tuple[str, dict]:
    """Split a builder's reply into its summary line and its notes. A missing or malformed list is empty."""
    reply = str(reply or "")
    notes = {}
    for key in HANDOFF_KEYS:
        try:
            value = extract_json(reply, key=key)[key]
        except ValueError:
            value = []
        items = value if isinstance(value, list) else []
        notes[key] = [t for t in (" ".join(str(x).split())[:300] for x in items[:10]) if t]
    line = next((x.strip() for x in reply.splitlines() if x.strip() and x.strip()[0] not in "{[`"), "")
    return line[:200], notes


def run_worker(feature: Feature, *, repo: str | Path, base: str,
               space: ContextSpace, tree: SessionTree, orchestrator_sid: str,
               engine, attempt: int, author: str = "Practorum <practorum@localhost>",
               repo_lock=None, sandbox: bool = False, profile: str = "", workdir: str = "",
               services=None) -> WorkResult:
    """`workdir`: the folder of the repo the builder starts in (it may still write anywhere in its worktree).
    `services(worktree, record)`: a context manager that runs the repo's services while the agent builds
    and yields their ports, which the builder gets."""
    repo = Path(repo)
    branch, wt_dir = work_names(space, feature.id, attempt)
    sid = tree.add(role="worker", parent_id=orchestrator_sid, title=feature.id)
    feature.worker_session = sid
    feature.attempts = attempt
    if hasattr(engine, "ask"):   # an agent CLI: its own copy, so parallel workers each log to their session
        engine = copy.copy(engine)
        # its own file: the sandboxed agent can write the ask log, so the app takes only questions and answers from it
        engine.ask = {"dir": str(space.root), "log": str(space.sessions / sid / "ask.jsonl"),
                      "tag": {"feature": feature.id, "attempt": attempt}}
        engine.sandbox = sandbox
        engine.write_root = wt_dir   # a working folder moves where the build starts, not where it may write
        notes = space.documents / "notes.md"   # the planner's architecture notes: the same for every builder
        engine.notes = notes.read_text(errors="replace") if notes.is_file() else ""
    build = getattr(engine, "build_sandbox", lambda: "")
    space.append_record(sid, {"event": "worker_start", "feature": feature.id,
                              "branch": branch, "base": base, "sandbox": build()})

    # `git worktree add` touches the main repo's worktree list, so serialize it
    # when workers run in parallel. The build and commit happen in the isolated
    # worktree (its own index), which is safe concurrently.
    def checkout() -> None:
        gitutil.discard_work(repo, wt_dir, branch)   # leftovers of a killed run under the same name
        gitutil.worktree_add(repo, wt_dir, branch, base)
    if repo_lock is not None:
        with repo_lock:
            checkout()
    else:
        checkout()
    setup_worktree(repo, wt_dir, lambda ev: space.append_record(sid, {**ev, "feature": feature.id, "attempt": attempt}),
                   sandbox=sandbox, profile=profile)
    # stream the agent's live work into this worker's record log
    def sink(ev: dict) -> None:   # tagged, so the app can show one feature's transcript
        space.append_record(sid, {**ev, "feature": feature.id, "attempt": attempt})
    pointer, before = (wt_dir / ".git").read_bytes(), gitutil.head(wt_dir)
    start = wt_dir / workdir if workdir else wt_dir
    start.mkdir(parents=True, exist_ok=True)
    with (services(wt_dir, sink) if services else contextlib.nullcontext({})) as env:
        takes_env = "env" in inspect.signature(engine.execute).parameters   # an engine without it builds without the ports
        reply = engine.execute(feature, start, sink=sink, **({"env": env} if env and takes_env else {}))
    summary, feature.handoff = read_handoff(reply)
    # git below runs unsandboxed in the worktree: a build that redirected `.git` could make it run code
    gitutil.real(wt_dir)
    dot_git = wt_dir / ".git"
    if dot_git.is_symlink() or not dot_git.is_file() or dot_git.read_bytes() != pointer:
        raise RuntimeError(f"the build changed {dot_git}, so its work is not committed")
    try:
        # agent settings a build wrote would load in the agents that read the repo outside the sandbox later
        commit = gitutil.commit_all(wt_dir, f"{feature.id}: {feature.description}", author=author, agent_config=False)
    except gitutil.SecretFound as e:
        reason = secretscan.take_override(space.root, feature.id, e.hits)
        if not reason:
            space.append_record(sid, {"event": "secret_found", "feature": feature.id, "attempt": attempt, "hits": e.hits})
            raise
        commit = gitutil.commit_all(wt_dir, f"{feature.id}: {feature.description}", author=author, allow_secrets=True,
                                    agent_config=False)
        space.append_record(sid, {"event": "secret_override", "feature": feature.id, "reason": reason, "hits": e.hits})
    feature.commit_id = commit
    if commit and (tests := risk.changed_tests(wt_dir, before, commit, feature)):
        sink({"event": "warning", "text": f"this build changed or deleted tests that were there before: {tests}. "
                                          "Look whether they still check the same"})

    space.append_record(sid, {"event": "handoff", "feature": feature.id,
                              "commitId": commit, "successState": "built" if commit else "no-op",
                              "summary": summary, **feature.handoff})
    return WorkResult(sid, branch, wt_dir, commit, summary)
