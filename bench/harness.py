"""Benchmark harness: does a checker from another vendor catch more of the builder's own defects? See PROTOCOL.md.

    python3 -m bench.harness --manifest bench/tasks/pilot-2026-12.json --results bench/results/pilot-2026-12
    python3 -m bench.harness --dry-run          # the whole loop with the fake engine, offline
    python3 -m bench.harness --manifest bench/tasks/pilot-2026-12.json --check-tasks   # no agents

Per task the plan is made once and frozen (one change, the same text in every arm). Per task x arm x repeat (a
"cell") the harness clones the task repo at its pinned commit with no other history, seeds a run folder with the
frozen plan and the arm's builder and checker, and builds it with `practorum approve` (through bench/drive.py, which
logs each checker decision). Then it applies the held-out tests, which live outside every checkout an agent works in,
to each commit the checker judged and to the merged result, and appends one JSON line per cell. A cell with a line
is never run again, so a stopped benchmark resumes where it was.
"""
from __future__ import annotations
import argparse
import hashlib
import io
import json
import os
import random
import re
import shutil
import signal
import subprocess
import sys
import tarfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from practorum import gitutil, sandbox  # noqa: E402
from practorum.engine.cli_agent import BACKENDS  # noqa: E402
from practorum.space import ContextSpace, remember_run  # noqa: E402

HARNESS_VERSION = 1
VENDORS = ("claude", "codex")
ARMS = [(b, c) for b in VENDORS for c in VENDORS]   # (builder, checker)
_ID = re.compile(r"[a-z0-9][a-z0-9._-]{0,63}")
_SHA = re.compile(r"[0-9a-f]{40}")


class ManifestError(ValueError):
    pass


# manifest -----------------------------------------------------------------------------------------------------------

def load_manifest(path) -> dict:
    """The manifest with every path made absolute; ManifestError names the first problem."""
    path = Path(path).resolve()
    try:
        m = json.loads(path.read_text())
    except (OSError, ValueError) as e:
        raise ManifestError(f"{path}: {e}") from None
    if not isinstance(m, dict) or not isinstance(m.get("name"), str) or not m["name"].strip():
        raise ManifestError("the manifest needs a name")
    tasks = m.get("tasks")
    if not isinstance(tasks, list) or not tasks:
        raise ManifestError("the manifest needs a non-empty tasks list")
    seen = set()
    for n, t in enumerate(tasks):
        where = f"task {n}"
        if not isinstance(t, dict):
            raise ManifestError(f"{where} is not an object")
        if not isinstance(t.get("id"), str) or not _ID.fullmatch(t["id"]):
            raise ManifestError(f"{where}: id must be lowercase letters, digits, '.', '_' or '-'")
        where = f"task {t['id']}"
        if t["id"] in seen:
            raise ManifestError(f"{where}: duplicate id")
        seen.add(t["id"])
        if not isinstance(t.get("repo"), str) or not t["repo"].strip():
            raise ManifestError(f"{where}: repo (a git URL or path) is required")
        if not isinstance(t.get("commit"), str) or not _SHA.fullmatch(t["commit"]):
            raise ManifestError(f"{where}: commit must be a full 40-character SHA")
        t["brief"] = _file(path, t.get("brief"), f"{where}: brief")
        if not t["brief"].read_text().strip():
            raise ManifestError(f"{where}: the brief is empty")
        h = t.get("heldout")
        if not isinstance(h, dict):
            raise ManifestError(f"{where}: heldout {{dir, dest, command}} is required")
        d = (path.parent / str(h.get("dir") or "")).resolve()
        if not h.get("dir") or not d.is_dir() or not any(p.is_file() for p in d.rglob("*")):
            raise ManifestError(f"{where}: heldout.dir must be a folder with the held-out test files")
        h["dir"] = d
        dest = str(h.get("dest") or "")
        if not dest or os.path.isabs(dest) or ".." in Path(dest).parts:
            raise ManifestError(f"{where}: heldout.dest must be a relative folder inside the checkout")
        if not isinstance(h.get("command"), str) or not h["command"].strip():
            raise ManifestError(f"{where}: heldout.command is required")
        t.setdefault("setup", [])
        if not isinstance(t["setup"], list) or not all(isinstance(c, str) for c in t["setup"]):
            raise ManifestError(f"{where}: setup must be a list of shell commands")
        t.setdefault("timeout_minutes", 45)
        if not isinstance(t["timeout_minutes"], (int, float)) or t["timeout_minutes"] <= 0:
            raise ManifestError(f"{where}: timeout_minutes must be a positive number")
        if t.get("reference_patch"):
            t["reference_patch"] = _file(path, t["reference_patch"], f"{where}: reference_patch")
    return m


def _file(manifest: Path, rel, what: str) -> Path:
    p = (manifest.parent / str(rel or "")).resolve()
    if not rel or not p.is_file():
        raise ManifestError(f"{what} file not found: {rel}")
    return p


# git and checkouts --------------------------------------------------------------------------------------------------

def _git(cwd, *args, timeout=600) -> str:
    return subprocess.run(["git", "-C", str(cwd), *args], capture_output=True, text=True, check=True,
                          timeout=timeout).stdout.strip()


def _sh(cmd: str, cwd, timeout=600) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, shell=True, cwd=cwd, capture_output=True, text=True, timeout=timeout)


_mirror_lock = threading.Lock()


def checkout(task: dict, work: Path, dest: Path) -> Path:
    """A fresh repo at the task's pinned commit with only that commit's history: no remote, no later commits, so an
    agent cannot look up how upstream did it. Runs the task's setup commands in it."""
    mirror = work / "mirrors" / f"{task['id']}.git"
    with _mirror_lock:
        if not mirror.exists():
            mirror.parent.mkdir(parents=True, exist_ok=True)
            subprocess.run(["git", "clone", "-q", "--mirror", task["repo"], str(mirror)], check=True,
                           capture_output=True, timeout=900)
    shutil.rmtree(dest, ignore_errors=True)
    dest.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "init", "-q", "-b", "main", str(dest)], check=True, capture_output=True)
    _git(dest, "fetch", "-q", "--no-tags", str(mirror), task["commit"])
    _git(dest, "reset", "-q", "--hard", "FETCH_HEAD")
    _git(dest, "config", "user.name", "bench")
    _git(dest, "config", "user.email", "bench@localhost")
    for cmd in task["setup"]:
        r = _sh(cmd, dest)
        if r.returncode:
            raise RuntimeError(f"setup `{cmd}` failed: {(r.stdout + r.stderr)[-300:]}")
    return dest


EVAL_ENV = ("PATH", "LANG")


def eval_command(cmd: str, tree: Path, scratch: Path, unsafe: bool = False) -> tuple[list[str], dict]:
    """argv and environment to run `cmd` on agent-written code: in the engine's sandbox, writing only `tree` and
    `scratch` (its HOME and TMPDIR), with no network and none of the person's keys, tokens or sign-ins.
    Without a sandbox on this machine it refuses, unless `unsafe` (--unsafe-host-eval)."""
    env = {k: os.environ[k] for k in EVAL_ENV if k in os.environ}
    env.update(HOME=str(scratch / "home"), TMPDIR=str(scratch / "tmp"))
    argv = ["/bin/sh", "-c", cmd]
    k = sandbox.kind()
    if not k:
        if not unsafe:
            raise RuntimeError("no sandbox on this machine (sandbox-exec or bwrap): held-out tests would run "
                               "agent-written code on the host; pass --unsafe-host-eval to allow it")
        return argv, env
    argv = sandbox.wrap(argv, [tree, scratch])
    if k == "sandbox-exec":   # the profile's last rule wins: no outbound network at all, the tests run offline
        argv[2] += "(deny network-outbound)\n"
    else:
        argv.insert(argv.index("--unshare-pid"), "--unshare-net")
    return argv, env


def heldout(task: dict, repo: Path, commit: str, dest: Path, unsafe: bool = False) -> dict:
    """Run the held-out tests on `commit`: a copy of its tree outside the repo, plus the held-out files. The tree is
    agent-written code, so its setup and test commands run through eval_command."""
    scratch = dest.with_name(dest.name + "-scratch")
    for d in (dest, scratch):
        shutil.rmtree(d, ignore_errors=True)
    dest.mkdir(parents=True)
    (scratch / "home").mkdir(parents=True)
    (scratch / "tmp").mkdir()
    gitutil.keep(dest)
    gitutil.keep(scratch)
    tar = subprocess.run(["git", "-C", str(repo), "archive", commit], capture_output=True, check=True).stdout
    with tarfile.open(fileobj=io.BytesIO(tar)) as tf:
        tf.extractall(dest, filter="data")
    shutil.copytree(task["heldout"]["dir"], dest / task["heldout"]["dest"], dirs_exist_ok=True)

    def sh(cmd):
        argv, env = eval_command(cmd, dest, scratch, unsafe)
        return subprocess.run(argv, cwd=dest, env=env, capture_output=True, text=True, timeout=600)

    try:
        for cmd in task["setup"]:
            sh(cmd)
        r = sh(task["heldout"]["command"])
        out = {"pass": r.returncode == 0, "code": r.returncode, "tail": (r.stdout + r.stderr)[-500:]}
    except subprocess.TimeoutExpired:
        out = {"pass": False, "code": None, "tail": "held-out tests timed out"}
    finally:
        for d in (dest, scratch):
            shutil.rmtree(d, ignore_errors=True)
    return out


def heldout_names(task: dict) -> list[str]:
    return sorted(p.name for p in task["heldout"]["dir"].rglob("*") if p.is_file())


def leaks(task: dict, space: Path, repo: Path) -> list[str]:
    """Where the held-out tests showed up in what the agents saw or made: their file names or folder in the run's
    records, or one of their file names in the repo's history or working tree. Empty when they stayed hidden."""
    names = heldout_names(task)
    marks = names + [str(task["heldout"]["dir"])]
    found = []
    for rec in sorted(space.glob("sessions/*/records.jsonl")):
        text = rec.read_text(errors="replace")
        found += [f"{rec.parent.name}: {m}" for m in marks if m in text]
    files = set(_git(repo, "log", "--all", "--name-only", "--format=").split()) | {
        p.name for p in repo.rglob("*") if p.is_file() and ".git" not in p.parts}
    found += [f"repo: {n}" for n in names if n in files or any(f.endswith("/" + n) for f in files)]
    return found


# plans --------------------------------------------------------------------------------------------------------------

def one_change(plan: dict) -> dict:
    """The plan as exactly one feature (the unit every checker decision is scored on); several features are joined
    into one with all their checks. Run state is cleared."""
    fs = plan["features"]
    if not fs:
        raise ValueError("the plan has no features")
    if len(fs) == 1:
        f = dict(fs[0])
    else:
        text = "\n\n".join(f"{x['id']}: {x['description']}"
                           + (f"\n{x['spec']['instructions']}" if (x.get("spec") or {}).get("instructions") else "")
                           for x in fs)
        checks, ids = [], set()
        for c in [c for x in fs for c in x.get("checks", [])]:
            c, k = dict(c), 2
            base = c["id"]
            while c["id"] in ids:
                c["id"], k = f"{base}-{k}", k + 1
            ids.add(c["id"])
            checks.append(c)
        f = {"id": "change", "description": "; ".join(x["description"] for x in fs), "spec": {"instructions": text},
             "checks": checks, "preconditions": [], "expected": [e for x in fs for e in x.get("expected", [])]}
    f.update(deps=[], status="pending", worker_session=None, commit_id=None, attempts=0, last_failure="",
             milestone="", handoff={})
    f["checks"] = [{**c, "status": "pending", "detail": "", "log": ""} for c in f["checks"] if c.get("kind") != "judge"]
    return {**plan, "features": [f]}


def _spec(s: str) -> tuple[str, str | None]:
    engine, _, model = s.partition(":")
    return engine, (model or None)


def cli_versions(engines: dict) -> dict:
    """`<cli> --version` for each vendor whose engine runs a CLI (the fake engine runs none)."""
    out = {}
    for vendor, spec in engines.items():
        engine, _ = _spec(spec)
        if engine in BACKENDS:
            try:
                r = subprocess.run([BACKENDS[engine].read_argv(None)[0], "--version"], capture_output=True, text=True,
                                   timeout=60)
                out[vendor] = r.stdout.strip() or None
            except (OSError, subprocess.TimeoutExpired):
                out[vendor] = None
    return out


def _env(work: Path, **extra) -> dict:
    return {**os.environ, "PRACTORUM_STATE": str(work / "state"), "PYTHONPATH": str(ROOT), **extra}


def frozen_plan(task: dict, index: int, args, work: Path) -> dict:
    """The task's plan, made once by the planner and frozen in plans/<task>/frozen.json (a person may review and
    edit that file before the arms run; its hash goes in every row)."""
    d = work / "plans" / task["id"]
    f = d / "frozen.json"
    if f.exists():
        return json.loads(f.read_text())
    vendor = args.planner if args.planner in VENDORS else VENDORS[index % 2]
    engine, model = _spec(args.engines[vendor])
    shutil.rmtree(d / "space", ignore_errors=True)
    repo = checkout(task, work, d / "repo")
    argv = [sys.executable, "-m", "practorum.cli", "run", "--repo", str(repo), "--brief", str(task["brief"]),
            "--engine", engine, *(["--model", model] if model else []), "--approve-plan", "--allow-no-e2e",
            "--readiness", "off", "--out", str(d / "space")]
    r = subprocess.run(argv, cwd=ROOT, env=_env(work), capture_output=True, text=True,
                       timeout=task["timeout_minutes"] * 60)
    try:
        raw = json.loads((d / "space" / "documents" / "features.json").read_text())
    except (OSError, ValueError):
        raise RuntimeError(f"planning {task['id']} failed: {(r.stdout + r.stderr)[-400:]}") from None
    notes = d / "space" / "documents" / "notes.md"
    plan = one_change(raw)
    text = json.dumps(plan, indent=2, sort_keys=True)
    out = {"task": task["id"], "plan_by": args.engines[vendor], "plan_vendor": vendor,
           "sha256": hashlib.sha256(text.encode()).hexdigest(), "plan": plan,
           "notes": notes.read_text() if notes.exists() else ""}
    f.write_text(json.dumps(out, indent=2))
    return out


def plan_hash(frozen: dict) -> str:
    return hashlib.sha256(json.dumps(frozen["plan"], indent=2, sort_keys=True).encode()).hexdigest()


def seed(space: Path, repo: Path, frozen: dict, builder: str, checker: str, args, timeout_s: float) -> None:
    """A run folder that waits for approval of the frozen plan, with the arm's builder and checker."""
    be, bm = _spec(builder)
    ce, cm = _spec(checker)
    config = {"repo": str(repo.resolve()), "engine": be, "model": bm, "effort": args.builder_effort,
              "plan_model": None, "plan_effort": "", "validator_engine": ce, "validator_model": cm,
              "validator_effort": args.checker_effort, "mcp_config": None, "max_attempts": args.max_attempts,
              "max_parallel": 1, "budget_steps": 50, "budget_seconds": timeout_s, "budget_usd": 0.0, "sandbox": True,
              "allow_no_e2e": True, "idle_minutes": 10, "readiness": "off", "worktree_profile": "",
              "automation": None, "block_tests": False, "block_notes": False, "workdir": "",
              "skip_user_tests": True, "track": None, "approve_plan": True}
    s = ContextSpace.create(space, config)
    plan = frozen["plan"]
    s.put_document("features.json", json.dumps(plan, indent=2), mask=False)
    if frozen.get("notes", "").strip():
        s.put_document("notes.md", frozen["notes"])
    checks = [c for f in plan["features"] for c in f["checks"]] + list(plan.get("final_checks") or [])
    commands = list(dict.fromkeys(str(c["params"].get("command", "")) for c in checks if c["kind"] == "tests_pass"))
    s.append_record("orchestrator", {"event": "plan_ready", "commands": commands})
    remember_run(space, {"repo": config["repo"], "sandbox": True, "automation": None})


# one cell -----------------------------------------------------------------------------------------------------------

def _attempts(judged: Path) -> list[dict]:
    """One entry per commit the checker judged: its verdict (judge, then the issue review when it ran)."""
    by: dict[str, dict] = {}
    for line in (judged.read_text().splitlines() if judged.exists() else []):
        r = json.loads(line)
        a = by.setdefault(r["commit"], {"commit": r["commit"], "judge_ok": None, "issues_ok": None, "error": False,
                                        "note": "", "checker_seconds": 0.0, "checker_input_tokens": 0,
                                        "checker_output_tokens": 0, "checker_cost_usd": 0.0})
        a[f"{r['kind']}_ok"] = r["ok"]
        a["error"] = a["error"] or r["ok"] is None
        a["note"] = a["note"] or r.get("note", "")
        a["checker_seconds"] += r.get("seconds") or 0
        a["checker_input_tokens"] += r.get("input_tokens") or 0
        a["checker_output_tokens"] += r.get("output_tokens") or 0
        a["checker_cost_usd"] += r.get("cost_usd") or 0
    for a in by.values():
        a["accepted"] = a["judge_ok"] is True and a["issues_ok"] is not False
    return list(by.values())


def run_cell(cell: dict, task: dict, frozen: dict, args, work: Path) -> dict:
    d = work / "cells" / cell["cell"]
    shutil.rmtree(d, ignore_errors=True)   # a cell cut off before its row was written starts again
    d.mkdir(parents=True)
    repo = checkout(task, work, d / "repo")
    timeout_s = task["timeout_minutes"] * 60
    seed(d / "space", repo, frozen, cell["builder_engine"], cell["checker_engine"], args, timeout_s)
    start = time.time()
    status = None
    with open(d / "drive.log", "w") as log:
        p = subprocess.Popen([sys.executable, "-m", "bench.drive", "approve", "--space", str(d / "space")], cwd=ROOT,
                             env=_env(work, BENCH_JUDGED=str(d / "judged.jsonl")), stdout=log,
                             stderr=subprocess.STDOUT, start_new_session=True)
        try:
            p.wait(timeout=timeout_s + 120)
        except subprocess.TimeoutExpired:
            status = "timeout"
            for sig in (signal.SIGTERM, signal.SIGKILL):
                try:
                    os.killpg(p.pid, sig)
                    p.wait(timeout=15)
                    break
                except (ProcessLookupError, subprocess.TimeoutExpired):
                    continue
    seconds = round(time.time() - start, 1)
    recs = ContextSpace(d / "space").all_records()   # time order: the last end event is how the run ended
    ends = [r for r in recs if r.get("event") in ("run_done", "run_failed", "plan_ready", "notes_pending")]
    last = ends[-1] if ends else {}
    status = status or {"run_done": "done", "run_failed": "failed"}.get(last.get("event"), "error")
    usage = [r for r in recs if r.get("event") == "usage"]
    head = _git(repo, "rev-parse", "HEAD")
    attempts = _attempts(d / "judged.jsonl")
    scored: dict[str, dict] = {}
    for a in attempts:
        scored.setdefault(a["commit"], heldout(task, repo, a["commit"], d / "eval", args.unsafe_host_eval))
        a["heldout_pass"] = scored[a["commit"]]["pass"]
    merged = status == "done"
    final = (scored.get(head) or heldout(task, repo, head, d / "eval", args.unsafe_host_eval)) if merged else None
    row = {"cell": cell["cell"], "task": task["id"], "builder": cell["builder"], "checker": cell["checker"],
           "arm": f"{cell['builder']}/{cell['checker']}", "repeat": cell["repeat"],
           "builder_engine": cell["builder_engine"], "checker_engine": cell["checker_engine"],
           "checker_effort": args.checker_effort, "plan_sha256": plan_hash(frozen), "plan_by": frozen["plan_by"],
           "base_commit": task["commit"], "started": time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(start)),
           "seconds": seconds, "status": status, "reason": last.get("reason"), "merged": merged,
           "final_commit": head if merged else None, "heldout_final_pass": final["pass"] if final else None,
           "heldout_final_tail": final["tail"] if final and not final["pass"] else None,
           "attempts": attempts,
           "gate_failures": sum(1 for r in recs if r.get("event") == "feature_failed"
                                and str(r.get("reason", "")).startswith(("checks failed", "merge gate"))),
           "input_tokens": sum(r.get("input_tokens") or 0 for r in usage),
           "cached_tokens": sum(r.get("cached_tokens") or 0 for r in usage),
           "output_tokens": sum(r.get("output_tokens") or 0 for r in usage),
           "cost_usd": round(sum(r.get("cost_usd") or 0 for r in usage), 6),
           "heldout_leaks": leaks(task, d / "space", repo), "cli_versions": args.cli_versions,
           "harness_version": HARNESS_VERSION}
    if not args.keep_cells:
        shutil.rmtree(d / "space" / "worktrees", ignore_errors=True)
    return row


# the benchmark ------------------------------------------------------------------------------------------------------

def cells(manifest: dict, args) -> list[dict]:
    """Every task x arm x repeat, in a random order fixed by --seed (so order and time effects spread evenly)."""
    out = [{"cell": f"{t['id']}/{b}-{c}/r{k}", "task": t["id"], "builder": b, "checker": c, "repeat": k,
            "builder_engine": args.engines[b], "checker_engine": args.engines[c]}
           for t in manifest["tasks"] for b, c in ARMS for k in range(1, args.repeats + 1)]
    random.Random(args.seed).shuffle(out)
    return out


def done_cells(results: Path) -> set[str]:
    if not results.exists():
        return set()
    out = set()
    for line in results.read_text().splitlines():
        try:
            out.add(json.loads(line)["cell"])
        except (ValueError, KeyError, TypeError):
            continue   # a line cut off by a crash: that cell runs again
    return out


def run(manifest: dict, args) -> int:
    work = Path(args.work).resolve()
    results = Path(args.results).resolve() / "results.jsonl"
    results.parent.mkdir(parents=True, exist_ok=True)
    tasks = {t["id"]: t for t in manifest["tasks"] if not args.tasks or t["id"] in args.tasks}
    args.cli_versions = cli_versions(args.engines)
    frozen = {}
    for i, t in enumerate(manifest["tasks"]):
        if t["id"] in tasks:
            frozen[t["id"]] = frozen_plan(t, i, args, work)
            print(f"plan {t['id']}: {frozen[t['id']]['plan_by']} {plan_hash(frozen[t['id']])[:12]}", flush=True)
    if args.plan_only:
        return 0
    skip = done_cells(results)
    todo = [c for c in cells(manifest, args) if c["task"] in tasks and c["cell"] not in skip]
    print(f"{len(todo)} cells to run, {len(skip)} already done", flush=True)
    lock = threading.Lock()

    def one(c):
        try:
            row = run_cell(c, tasks[c["task"]], frozen[c["task"]], args, work)
        except Exception as e:   # a harness error is not an outcome: no row, so the cell runs again next time
            print(f"{c['cell']}: harness error: {type(e).__name__}: {e}", flush=True)
            return
        with lock, results.open("a") as f:
            f.write(json.dumps(row) + "\n")
        print(f"{c['cell']}: {row['status']} merged={row['merged']} heldout={row['heldout_final_pass']} "
              f"judged={len(row['attempts'])} {row['seconds']}s", flush=True)

    with ThreadPoolExecutor(max_workers=max(1, args.jobs)) as ex:
        list(ex.map(one, todo))
    return 0


def check_tasks(manifest: dict, work: Path, unsafe: bool = False) -> int:
    """No agents: each task's held-out tests must fail on the base commit and, when it has a reference patch, pass with
    it. A task that fails this cannot tell a defective change from a good one (PROTOCOL.md §3)."""
    bad = 0
    for t in manifest["tasks"]:
        repo = checkout(t, work, work / "check" / t["id"])
        base = heldout(t, repo, "HEAD", work / "check" / "eval", unsafe)
        ref = None
        if t.get("reference_patch"):
            _git(repo, "apply", str(t["reference_patch"]))
            _git(repo, "add", "-A")
            _git(repo, "commit", "-q", "-m", "reference")
            ref = heldout(t, repo, "HEAD", work / "check" / "eval", unsafe)
        ok = not base["pass"] and (ref is None or ref["pass"])
        bad += not ok
        print(f"{t['id']}: {'ok' if ok else 'NOT USABLE'} (base {'passes' if base['pass'] else 'fails'}"
              + ("" if ref is None else f", reference {'passes' if ref['pass'] else 'fails'}") + ")", flush=True)
        if ref is not None and not ref["pass"]:
            print(ref["tail"], flush=True)
    return 1 if bad else 0


# dry run ------------------------------------------------------------------------------------------------------------

def dry_manifest(work: Path) -> Path:
    """Two local tasks the fake engine can build: one the builder gets right, one where it writes the wrong text
    (its plan's own check passes, the held-out test fails: a defect only the held-out tests see)."""
    base = work / "dry-tasks"
    shutil.rmtree(base, ignore_errors=True)
    tasks = []
    for tid, brief, want in (("version-file", "f1 :: write the version file :: writefile VERSION = 2.0", "2.0"),
                             ("greeting", "f1 :: write the greeting :: writefile GREETING = hello", "hello, world")):
        repo = base / tid / "repo"
        repo.mkdir(parents=True)
        subprocess.run(["git", "init", "-q", "-b", "main", str(repo)], check=True)
        (repo / "README.md").write_text(f"{tid}\n")
        _git(repo, "add", "-A")
        _git(repo, "-c", "user.name=seed", "-c", "user.email=seed@localhost", "commit", "-q", "-m", "seed")
        (base / tid / "brief.txt").write_text(brief + "\n")
        name = brief.split("writefile ")[1].split(" =")[0]
        (base / tid / "heldout").mkdir()
        (base / tid / "heldout" / "check.sh").write_text(f'test "$(cat {name})" = "{want}"\n')
        tasks.append({"id": tid, "repo": str(repo), "commit": _git(repo, "rev-parse", "HEAD"),
                      "brief": f"{tid}/brief.txt", "timeout_minutes": 2,
                      "heldout": {"dir": f"{tid}/heldout", "dest": "bench_heldout",
                                  "command": "sh bench_heldout/check.sh"}})
    m = base / "manifest.json"
    m.write_text(json.dumps({"name": "dry-run", "tasks": tasks}, indent=2))
    return m


def parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="bench.harness", description=__doc__.split("\n\n")[0])
    p.add_argument("--manifest", help="task manifest (JSON)")
    p.add_argument("--results", help="folder for results.jsonl (and the analysis)")
    p.add_argument("--work", help="scratch folder for clones and run folders, outside any repo an agent sees "
                                  "(default: ~/.practorum-bench/<manifest name>)")
    p.add_argument("--repeats", type=int, default=3, help="runs per task and arm (default 3)")
    p.add_argument("--claude", default="claude-code", help="the claude arm: engine[:model] (default claude-code)")
    p.add_argument("--codex", default="codex", help="the codex arm: engine[:model] (default codex)")
    p.add_argument("--builder-effort", default="", help="reasoning effort for building, the same in every arm")
    p.add_argument("--checker-effort", default="high", help="reasoning effort for checking, the same in every arm")
    p.add_argument("--max-attempts", type=int, default=3, help="build attempts per run, the same in every arm")
    p.add_argument("--planner", default="alternate", choices=("alternate", *VENDORS),
                   help="who writes each task's plan (alternate: by task order, half each)")
    p.add_argument("--tasks", type=lambda s: [x for x in s.split(",") if x], default=[], help="only these task ids")
    p.add_argument("--jobs", type=int, default=1, help="cells run at once (default 1)")
    p.add_argument("--seed", type=int, default=20261218, help="seed of the run order")
    p.add_argument("--plan-only", action="store_true", help="make and freeze the plans, then stop for review")
    p.add_argument("--keep-cells", action="store_true", help="keep each run's worktrees")
    p.add_argument("--dry-run", action="store_true", help="two local tasks, the fake engine for both vendors, offline")
    p.add_argument("--check-tasks", action="store_true",
                   help="no agents: check each task's held-out tests fail on the base commit and pass with its "
                        "reference patch")
    p.add_argument("--unsafe-host-eval", action="store_true",
                   help="run held-out tests on the host when this machine has no sandbox (agent-written code with "
                        "only a minimal environment, but full file and network access)")
    return p


def main(argv: list[str] | None = None) -> int:
    args = parser().parse_args(argv)
    if args.dry_run:
        args.work = args.work or str(Path.home() / ".practorum-bench" / "dry-run")
        shutil.rmtree(args.work, ignore_errors=True)
        args.manifest = str(dry_manifest(Path(args.work)))
        args.results = args.results or str(Path(args.work) / "results")
        args.claude, args.codex, args.repeats = "fake:claude", "fake:codex", min(args.repeats, 2)
    if not args.manifest or not (args.results or args.check_tasks):
        parser().error("--manifest and --results are required (or --dry-run)")
    try:
        manifest = load_manifest(args.manifest)
    except ManifestError as e:
        print(f"manifest: {e}", file=sys.stderr)
        return 2
    args.work = args.work or str(Path.home() / ".practorum-bench" / manifest["name"])
    if not sandbox.kind() and not args.unsafe_host_eval:   # refuse before any agent run is spent
        print("no sandbox on this machine (sandbox-exec or bwrap): held-out tests would run agent-written code on "
              "the host; pass --unsafe-host-eval to allow it", file=sys.stderr)
        return 2
    # run folders and sandbox files go in the bench's own app state, never the person's ~/.practorum
    os.environ["PRACTORUM_STATE"] = str(Path(args.work).resolve() / "state")
    if args.check_tasks:
        return check_tasks(manifest, Path(args.work).resolve(), args.unsafe_host_eval)
    args.engines = {"claude": args.claude, "codex": args.codex}
    code = run(manifest, args)
    if code == 0 and not args.plan_only:
        from bench import analyze
        print(analyze.write(Path(args.results)))
    return code


if __name__ == "__main__":
    sys.exit(main())
