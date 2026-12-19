"""Readiness: checks that a repo can be built in, before any agent works on it.

The run's gate (before its first build) and the per-project report (`practorum.cli readiness`) run the same checks.
Each result is {"name", "ok", "detail"}:

  tool: <cli>      git and each engine's agent CLI are installed
  clean checkout   no uncommitted changes to tracked files (the run merges into this checkout)
  worktree setup   a fresh worktree of HEAD can be made, and the repo's setup (Settings -> Worktrees) works in it
  build: <steps>   the repo's own install and build, when one is found (see `build_steps`), within BUILD_TIMEOUT
  services         the repo's services (Settings -> Services) start; they run while the test commands do
  command: <cmd>   each test command of the plan runs to its end (or TEST_TIMEOUT) in that worktree. Its result is
                   shown; a failing test passes this check (nothing is built yet) unless `block_tests` is set. Only
                   a command that cannot run at all (not found, not executable) always fails it.

Everything that runs repo code (the build, the services, the test commands) runs in the sandbox when `sandbox` is
set, from a fixed argv (never a shell string made from repo text), and only after the user approved the plan.
"""
from __future__ import annotations
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from . import gitutil, procs, runsecrets
from . import sandbox as sandboxing
from . import services
from .worker import setup_worktree

TEST_TIMEOUT = 300.0    # seconds one test command may run here
BUILD_TIMEOUT = 600.0   # seconds the install and build may run together


def _line(text) -> str:
    return " ".join(str(text).split())[:300]


def _result(name: str, ok: bool, detail: str) -> dict:
    return {"name": name, "ok": bool(ok), "detail": _line(detail)}


def tools(engines) -> list[dict]:
    """git and the agent CLI of each engine that has one (the fake engine has none)."""
    out = [_result("tool: git", bool(shutil.which("git")), "found" if shutil.which("git") else
                   "git is not installed or not on PATH")]
    seen = set()
    for e in engines:
        if e is None or not hasattr(e, "available"):
            continue
        cli = e.backend.read_argv(None)[0]
        if cli in seen:
            continue
        seen.add(cli)
        ok = e.available()
        out.append(_result(f"tool: {cli}", ok, "found" if ok else f"{cli} is not installed or not on PATH"))
    return out


def clean(repo: Path) -> dict:
    r = gitutil.run(repo, "status", "--porcelain", "--untracked-files=no", "--ignore-submodules=all")   # never git in a nested repo
    if r.returncode:
        return _result("clean checkout", False, r.stderr.strip() or "git status failed")
    files = [ln[3:] for ln in r.stdout.splitlines() if ln.strip()]
    if not files:
        return _result("clean checkout", True, "no uncommitted changes")
    return _result("clean checkout", False, f"uncommitted changes in {', '.join(files[:5])}"
                   + (f" and {len(files) - 5} more" if len(files) > 5 else "") + ": commit or stash them")


def build_steps(wt: Path) -> list[list[str]]:
    """The repo's install and build as fixed argvs, found conservatively; [] when none is known.

    Only the first of these that fits counts:
      package.json with a "build" script and package-lock.json (npm) or yarn.lock (yarn): install when node_modules
                   is missing (the worktree setup may copy it in), then `npm run build` / `yarn build`
      Cargo.toml   cargo build
      Makefile     make build, only when it has a `build:` target
      pyproject.toml or setup.py   python3 -m compileall -q . (every file compiles)
    A package manager whose store lies outside the sandbox (pnpm) is not run.
    """
    wt = Path(wt)
    pkg = wt / "package.json"
    if pkg.is_file():
        try:
            scripts = json.loads(pkg.read_text()).get("scripts") or {}
        except (OSError, ValueError, AttributeError):
            scripts = {}
        if isinstance(scripts, dict) and scripts.get("build"):
            pm = "npm" if (wt / "package-lock.json").is_file() else "yarn" if (wt / "yarn.lock").is_file() else ""
            if pm:
                install = [] if (wt / "node_modules").exists() else \
                    [["npm", "ci"] if pm == "npm" else ["yarn", "install", "--frozen-lockfile"]]
                return install + [["npm", "run", "build"] if pm == "npm" else ["yarn", "build"]]
    if (wt / "Cargo.toml").is_file():
        return [["cargo", "build"]]
    mk = wt / "Makefile"
    if mk.is_file():
        try:
            if any(ln.startswith("build:") for ln in mk.read_text(errors="replace").splitlines()):
                return [["make", "build"]]
        except OSError:
            pass
    if (wt / "pyproject.toml").is_file() or (wt / "setup.py").is_file():
        return [[sys.executable or "python3", "-m", "compileall", "-q", "."]]
    return []


def _run(argv: list[str], cwd: Path, sandbox: bool, env: dict | None, timeout: float, root: Path | None = None):
    """(exit code or None on timeout, output, seconds). The whole process group is killed on timeout."""
    t0 = time.monotonic()
    code, out, _ = procs.run(sandboxing.wrap(argv, [Path(root or cwd)]) if sandbox else argv, max(1.0, timeout),
                             cwd=cwd, env={**os.environ, **env} if env else None, merge=True)
    return code, out, time.monotonic() - t0


def _keep(logs: Path | None, name: str, text: str) -> None:
    if logs is not None:
        try:
            Path(logs).mkdir(parents=True, exist_ok=True)
            (Path(logs) / name).write_text(runsecrets.mask(text), errors="replace")
        except OSError:
            pass


def build(wt: Path, sandbox: bool = False, logs: Path | None = None, root: Path | None = None) -> dict | None:
    """Run the repo's install and build (`build_steps`) in `wt`; None when the repo has none."""
    steps = build_steps(wt)
    if not steps:
        return None
    name = "build: " + " then ".join(" ".join(s) for s in steps)
    left, out = BUILD_TIMEOUT, []
    for argv in steps:
        if not shutil.which(argv[0]):
            return _result(name, False, f"{argv[0]} is not installed or not on PATH")
        try:
            code, text, took = _run(argv, Path(wt), sandbox, None, left, root)
        except OSError as e:
            return _result(name, False, f"{argv[0]} cannot start: {e.strerror or e}")
        out.append(f"$ {' '.join(argv)}\n{text}")
        _keep(logs, "build.log", "\n".join(out))
        left -= took
        if code is None or left <= 0:
            return _result(name, False, f"`{' '.join(argv)}` did not finish within {BUILD_TIMEOUT:.0f} s (stopped)")
        if code:
            return _result(name, False, f"`{' '.join(argv)}` exited {code}: {' '.join(text.split())[-200:]}")
    return _result(name, True, f"builds ({BUILD_TIMEOUT - left:.0f} s)")


def runs(command: str, cwd: Path, sandbox: bool = False, env: dict | None = None, block_tests: bool = False,
         root: Path | None = None) -> dict:
    """Run one test command to its end (at most TEST_TIMEOUT). It must be able to run; whether it passes counts
    only with `block_tests` (nothing is built yet, so a new feature's test usually fails here)."""
    name = f"command: {command}"
    try:
        argv = shlex.split(command)
    except ValueError as e:
        return _result(name, False, f"cannot read the command: {e}")
    if not argv:
        return _result(name, False, "empty command")
    prog = argv[0]
    if not ((Path(cwd) / prog).exists() if "/" in prog else shutil.which(prog)):
        return _result(name, False, f"{prog} is not installed or not on PATH" if "/" not in prog
                       else f"{prog} is not in the repo")
    try:
        code, out, took = _run(argv, Path(cwd), sandbox, env, TEST_TIMEOUT, root)
    except OSError as e:
        return _result(name, False, f"{prog} cannot start: {e.strerror or e}")
    tail = " ".join(out.split())[-200:]
    if code in (126, 127):   # the shell's "cannot run" and "not found"
        return _result(name, False, f"exit {code}: {tail}")
    if code == 0:
        return _result(name, True, "passes")
    why = f"did not finish within {TEST_TIMEOUT:.0f} s (stopped)" if code is None else f"fails (exit {code}): {tail}"
    return _result(name, not block_tests, why if block_tests else f"runs; {why}")


def check(repo: str | Path, wt: Path, branch: str, commands: list[str], engines=(), sandbox: bool = False,
          record=None, logs: Path | None = None, block_tests: bool = False, workdir: str = "",
          profile: str = "", build_step: bool = True, custom_commands=(), scored: list | None = None) -> list[dict]:
    """All the checks; the worktree `wt` on `branch` is made from HEAD and removed again.

    `logs` keeps the build's and the services' output (a temp folder when None); `workdir` is the run's working
    folder in the repo: the build is looked for there and the test commands run there; `profile` is the
    worktree profile the worktree is set up with. `custom_commands` are the user's command criteria: each runs there
    like a test command that must pass, and (criterion, result) goes into `scored`."""
    repo = Path(repo)
    record = record or (lambda ev: None)
    results = tools(engines) + [clean(repo)]
    tmp = None
    if logs is None:
        tmp = tempfile.TemporaryDirectory(prefix="practorum-ready-logs-")
        logs = Path(tmp.name)
    try:
        gitutil.discard_work(repo, wt, branch)
        gitutil.worktree_add(repo, wt, branch, gitutil.head(repo))
        setup_worktree(repo, wt, record, sandbox=sandbox, profile=profile)
        results.append(_result("worktree setup", True, "a fresh worktree is ready"))
    except (OSError, ValueError, RuntimeError) as e:   # GitError is a RuntimeError
        results.append(_result("worktree setup", False, str(e)))
        _discard(repo, wt, branch, tmp)
        return results
    try:
        here = Path(wt) / workdir if workdir else Path(wt)
        here.mkdir(parents=True, exist_ok=True)
        # the build runs the repo's own scripts: only in a run's gate, after the user approved the plan
        built = build(here, sandbox, logs, root=Path(wt)) if build_step else None
        results += [built] if built else []
        try:
            with services.running(repo, wt, logs, record, sandbox) as env:
                if env:
                    results.append(_result("services", True, "running on " + ", ".join(f"{k}={v}" for k, v in env.items())))
                results += [runs(c, here, sandbox, env, block_tests, root=Path(wt)) for c in dict.fromkeys(commands)]
                for c in custom_commands:
                    (scored if scored is not None else []).append((c, runs(str(c.get("value") or ""), here, sandbox, env, True, root=Path(wt))))
        except (ValueError, RuntimeError) as e:   # a bad services file, or a service that did not come up
            results.append(_result("services", False, str(e)))
    finally:
        _discard(repo, wt, branch, tmp)
    return results


def _discard(repo: Path, wt: Path, branch: str, tmp) -> None:
    try:
        gitutil.discard_work(repo, wt, branch)
    except (OSError, RuntimeError):
        pass
    if tmp is not None:
        tmp.cleanup()


def plan_commands(contract) -> list[str]:
    """The tests_pass commands of a plan: its features' checks and its whole-repo checks."""
    return list(dict.fromkeys(str(c.params.get("command", "")) for c in
                              [c for f in contract.features for c in f.checks] + contract.final_checks
                              if c.kind == "tests_pass" and c.params.get("command")))


# Scored criteria: what makes a repo easy for an agent to work in. They only score; `check` alone blocks a run.
# Each is (name, category, level, test) where test(repo) -> (ok, rationale). They read files only, never run repo
# code, and their rationale names only fixed file names, never text taken from the repo.
README_MAX = 200_000
RUN_HEADING = ("run", "usage", "getting started", "quick start", "quickstart", "install", "development", "setup",
               "build", "how to")


def _file(repo: Path, rel: str) -> bool:
    p = repo / rel
    return p.is_file() and not p.is_symlink()


def _first(repo: Path, names) -> str:
    return next((n for n in names if _file(repo, n)), "")


def _found(repo: Path, names, what: str):
    n = _first(repo, names)
    return (True, f"found {n}") if n else (False, f"no {what} ({', '.join(names[:4])}…)")


def _text(repo: Path, rel: str) -> str:
    try:
        return (repo / rel).read_text(errors="replace")[:README_MAX] if _file(repo, rel) else ""
    except OSError:
        return ""


def _pyproject_has(repo: Path, *tables: str) -> bool:
    t = _text(repo, "pyproject.toml")
    return any(f"[{x}]" in t for x in tables)


def _readme_run(repo: Path):
    name = _first(repo, ("README.md", "README.markdown", "README.rst", "README.txt", "README", "readme.md"))
    if not name:
        return False, "no README"
    heads = [ln.lstrip("#=").strip().lower() for ln in _text(repo, name).splitlines() if ln.startswith("#")]
    if any(h.startswith(w) or f" {w}" in h for h in heads for w in RUN_HEADING):
        return True, f"{name} has a section on running or building the project"
    return False, f"{name} has no section on how to install, build or run the project"


def _lint(repo: Path):
    names = (".eslintrc", ".eslintrc.json", ".eslintrc.js", ".eslintrc.cjs", "eslint.config.js", "eslint.config.mjs",
             "eslint.config.ts", "biome.json", ".prettierrc", ".prettierrc.json", "prettier.config.js", "ruff.toml",
             ".ruff.toml", ".flake8", "rustfmt.toml", ".rustfmt.toml", ".golangci.yml", ".editorconfig", ".swiftlint.yml")
    if _pyproject_has(repo, "tool.ruff", "tool.black", "tool.isort", "tool.pylint"):
        return True, "pyproject.toml configures a linter or formatter"
    return _found(repo, names, "lint or format config")


def _types(repo: Path):
    if _pyproject_has(repo, "tool.mypy", "tool.pyright"):
        return True, "pyproject.toml configures a type checker"
    return _found(repo, ("tsconfig.json", "mypy.ini", ".mypy.ini", "pyrightconfig.json", "Cargo.toml", "go.mod",
                         "Package.swift", "build.gradle", "build.gradle.kts", "pom.xml"), "type check (typed language or checker config)")


def _tests(repo: Path):
    try:
        scripts = json.loads(_text(repo, "package.json") or "{}").get("scripts") or {}
    except (ValueError, AttributeError):
        scripts = {}
    if isinstance(scripts, dict) and scripts.get("test"):
        return True, "package.json has a test script"
    if any(ln.startswith("test:") for ln in _text(repo, "Makefile").splitlines()):
        return True, "Makefile has a test target"
    if _pyproject_has(repo, "tool.pytest.ini_options"):
        return True, "pyproject.toml configures pytest"
    if (repo / "tests").is_dir() or (repo / "test").is_dir():
        return True, "has a tests folder"
    return _found(repo, ("pytest.ini", "tox.ini", "noxfile.py", "Cargo.toml", "go.mod", "Package.swift"), "test command")


def _ci(repo: Path):
    wf = repo / ".github" / "workflows"
    n = len([p for p in wf.glob("*.y*ml") if p.is_file()]) if wf.is_dir() and not wf.is_symlink() else 0
    if n:
        return True, f"{n} workflow file(s) in .github/workflows"
    return _found(repo, (".gitlab-ci.yml", ".circleci/config.yml", "Jenkinsfile", "azure-pipelines.yml",
                         "bitbucket-pipelines.yml", ".buildkite/pipeline.yml"), "CI workflow")


def _precommit(repo: Path):
    if (repo / ".husky").is_dir():
        return True, "found .husky"
    return _found(repo, (".pre-commit-config.yaml", "lefthook.yml", ".lefthook.yml", ".pre-commit-hooks.yaml"),
                  "pre-commit hooks")


CRITERIA = [
    ("readme run steps", "Docs", 2, _readme_run),
    ("agent docs", "Docs", 2, lambda r: _found(r, ("AGENTS.md", "CLAUDE.md", ".github/copilot-instructions.md",
                                                   ".cursorrules", "CONTRIBUTING.md"), "agent docs file")),
    ("test command", "Testing", 3, _tests),
    ("lint or format config", "Style", 3, _lint),
    ("type check", "Build", 4, _types),
    ("CI workflow", "Testing", 4, _ci),
    ("pre-commit hooks", "Style", 5, _precommit),
    (".env example", "Environment", 5, lambda r: _found(r, (".env.example", ".env.sample", ".env.template",
                                                            ".env.dist"), "example env file")),
]


def criteria(repo: str | Path) -> list[dict]:
    """The scored criteria for the repo's checkout: {name, category, level, ok, score, rationale}."""
    repo, out = Path(repo), []
    for name, cat, lvl, test in CRITERIA:
        try:
            ok, why = test(repo)
        except OSError as e:
            ok, why = False, f"could not read the repo: {e.strerror or e}"
        out.append({"name": name, "category": cat, "level": lvl, "ok": bool(ok), "score": int(bool(ok)),
                    "rationale": _line(why)})
    return out


def gate_criteria(checks: list[dict]) -> list[dict]:
    """The gate's checks as level-1 criteria: a repo the gate blocks has no level."""
    return [{"name": c["name"], "category": "Gate", "level": 1, "ok": bool(c["ok"]), "score": int(bool(c["ok"])),
             "rationale": c.get("detail", "")} for c in checks]


def level_of(crit: list[dict]) -> int:
    """The highest level 1-5 whose criteria, and those of every level below it, all pass; 0 when a level-1 one fails."""
    level = 0
    for n in range(1, 6):
        if any(not c["ok"] for c in crit if c["level"] == n):
            break
        level = n
    return level


def custom(item: dict, ok: bool, why: str) -> dict:
    """A user's own criterion (kept per project in the app, never in the repo) as a scored criterion."""
    try:
        level = min(5, max(1, int(item.get("level") or 1)))
    except (TypeError, ValueError):
        level = 1
    return {"name": _line(item.get("name") or "custom")[:80], "category": _line(item.get("category") or "Custom")[:40],
            "level": level, "ok": bool(ok), "score": int(bool(ok)), "rationale": _line(why)}


def custom_files(repo: str | Path, items: list[dict]) -> list[dict]:
    """The file criteria: a path in the repo that must exist (never one outside it)."""
    repo, out = Path(repo).resolve(), []
    for c in items:
        if c.get("kind") != "file":
            continue
        rel = str(c.get("value") or "").strip()
        p = repo / rel
        inside = bool(rel) and not Path(rel).is_absolute() and ".." not in Path(rel).parts
        try:
            ok = inside and p.exists() and p.resolve().is_relative_to(repo)
        except OSError:
            ok = False
        out.append(custom(c, ok, f"found {rel}" if ok else f"{rel or 'the path'} is not in the repo"))
    return out
