"""GitHub Actions workflows the app can add to a repo: code review on a pull request, a QA smoke run, a docs build.

  preview(repo, template, engine, command) -> {"path", "content", "diff", "exists", "command"}
  install(repo, template, engine, command) -> {"branch", "commit", "path"}
  status(repo) -> [{"template", "name", "path", "runs"}]   the app's workflows the repo has, with their last runs
  remove(repo, template) -> {"branch", "commit", "path"}   the deletion, committed like install

`install` commits the file on a new branch made in a temporary worktree, so the user's checkout and current
branch stay as they are. Nothing is pushed: the user pushes the branch and opens the PR when they want.
The code review job runs the engine's agent CLI read-only on the diff (it needs that CLI's API key as a
repository secret) and posts its answer as a PR comment; the other two run a command from the repo.
"""
from __future__ import annotations
import difflib
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

from . import gitutil

TEMPLATES = {
    "code-review": {"name": "Code review", "file": "practorum-code-review.yml",
                    "summary": "Reviews each pull request with an agent CLI and posts the review as a comment."},
    "walkthrough": {"name": "Guided tour", "file": "practorum-walkthrough.yml",
                    "summary": "Writes a guided tour of each pull request with an agent CLI and keeps it in one comment."},
    "security-review": {"name": "Security review", "file": "practorum-security-review.yml",
                        "summary": "Reviews each pull request for security problems with an agent CLI and posts them as a comment."},
    "qa-smoke": {"name": "QA smoke", "file": "practorum-qa-smoke.yml",
                 "summary": "Runs the repo's smoke tests on each pull request and on demand."},
    "docs-build": {"name": "Docs build", "file": "practorum-docs-build.yml",
                   "summary": "Builds the docs on pull requests and pushes that touch them."},
}
# the agent CLI each engine runs in the code review job: (API key secret, command reading pr.diff)
_PROMPT = ("Review the pull request diff in pr.diff (the repository is checked out). Do not modify any files. "
           "Follow the review guidelines in .github/review-guidelines.md when that file exists. "
           "Write a short markdown review: what changed, then problems worth fixing, each with file and line.")
GUIDES_PATH = ".github/review-guidelines.md"


def _guidelines(repo: Path) -> str:
    """The review guidelines the user saved for this repo in the app (its state, never the repo), or ""."""
    from .worker import state_dir
    try:
        saved = json.loads((state_dir() / "guidelines.json").read_text())
    except (OSError, ValueError):
        return ""
    text = saved.get(str(repo)) if isinstance(saved, dict) else None
    return text.strip() if isinstance(text, str) else ""


def _file_diff(repo: Path, path: str, text: str) -> tuple[str, bool]:
    """A file's diff against what the repo's HEAD has at that path, and whether it is there."""
    r = gitutil.run(repo, "show", f"HEAD:{path}")
    old = r.stdout if r.returncode == 0 else ""
    lines = list(difflib.unified_diff(old.splitlines(), text.splitlines(), "a/" + path if old else "/dev/null", "b/" + path, lineterm=""))
    head = f"diff --git a/{path} b/{path}\n" + ("" if old else "new file mode 100644\n")
    return (head + "\n".join(lines) + "\n" if lines else ""), bool(old)
_PROMPTS = {
    "code-review": _PROMPT,
    "walkthrough": ("Write a walkthrough of the pull request diff in pr.diff for a reviewer (the repository is checked out). "
                    "Do not modify any files. Markdown: one paragraph on what the change does and why; Changes: a bullet "
                    "per file or group of files in reading order; Look closer: the few spots worth checking."),
    "security-review": ("Review the pull request diff in pr.diff for security problems (the repository is checked out). Do not "
                        "modify any files. Look for leaked secrets, injection (SQL, shell, path, template), broken "
                        "authentication or authorization, unsafe deserialization, and risky new or upgraded dependencies. "
                        "Write a short markdown report: each problem with file, line, why it matters and the fix; say "
                        "No security problems found when there are none."),
}
_AGENTS = {
    "claude-code": ("ANTHROPIC_API_KEY", 'npx -y @anthropic-ai/claude-code -p "{prompt}" --output-format text > review.md'),
    "codex": ("OPENAI_API_KEY", 'npx -y @openai/codex exec --sandbox read-only --output-last-message review.md "{prompt}"'),
}
_SETUP = {
    "node": "      - uses: actions/setup-node@v4\n        with:\n          node-version: 20\n",
    "python": "      - uses: actions/setup-python@v5\n        with:\n          python-version: \"3.12\"\n",
    "go": "      - uses: actions/setup-go@v5\n        with:\n          go-version: stable\n",
    "rust": "",
}


def _detect(repo: Path, template: str) -> tuple[str, str]:
    """(setup kind, command) guessed from the repo's files; command "" when there is no good guess."""
    pkg = {}
    try:
        pkg = json.loads((repo / "package.json").read_text()).get("scripts") or {}
    except (OSError, ValueError, AttributeError):
        pass
    if template == "docs-build":
        if (repo / "mkdocs.yml").exists():
            return "python", "pip install mkdocs && mkdocs build --strict"
        if (repo / "docs" / "conf.py").exists():
            return "python", "pip install sphinx && sphinx-build -W docs docs/_build"
        for script in ("docs:build", "build:docs", "docs"):
            if script in pkg:
                return "node", f"npm ci && npm run {script}"
        return "node" if (repo / "package.json").exists() else "python", ""
    if (repo / "package.json").exists():
        return "node", "npm ci && npm run smoke" if "smoke" in pkg else "npm ci && npm test"
    if (repo / "Cargo.toml").exists():
        return "rust", "cargo test"
    if (repo / "go.mod").exists():
        return "go", "go test ./..."
    if any((repo / f).exists() for f in ("pyproject.toml", "setup.py", "requirements.txt")):
        return "python", "python -m unittest discover -s tests" if (repo / "tests").is_dir() else "python -m pytest"
    return "node", ""


def _setup_of(command: str, guess: str) -> str:
    first = command.split()[0] if command.split() else ""
    return ("node" if first in ("npm", "npx", "yarn", "pnpm", "node") else "python" if first in ("pip", "python", "python3", "pytest", "mkdocs", "sphinx-build")
            else "go" if first == "go" else "rust" if first == "cargo" else guess)


def render(repo: str | Path, template: str, engine: str = "claude-code", command: str | None = None) -> tuple[str, str]:
    """(workflow text, the command it runs) for a template."""
    if template not in TEMPLATES:
        raise ValueError(f"workflow: pick one of {', '.join(TEMPLATES)}, not {template!r}")
    if template in _PROMPTS:
        if engine not in _AGENTS:
            raise ValueError(f"workflow: the {TEMPLATES[template]['name'].lower()} runs {' or '.join(_AGENTS)}, not {engine!r}")
        secret, cmd = _AGENTS[engine][0], _AGENTS[engine][1].format(prompt=_PROMPTS[template])
        return (f"name: {TEMPLATES[template]['name']}\n"
                "on:\n  pull_request:\n    types: [opened, synchronize, ready_for_review]\n"
                "permissions:\n  contents: read\n  pull-requests: write\n"
                "jobs:\n  review:\n    if: github.event.pull_request.draft == false\n    runs-on: ubuntu-latest\n"
                "    timeout-minutes: 20\n    steps:\n"
                "      - uses: actions/checkout@v4\n        with:\n          fetch-depth: 0\n"
                + _SETUP["node"] +
                "      - name: Review the change (read-only)\n"
                f"        env:\n          {secret}: ${{{{ secrets.{secret} }}}}\n"
                "          BASE: ${{ github.event.pull_request.base.sha }}\n"
                "        run: |\n          git diff \"$BASE\"...HEAD > pr.diff\n"
                f"          {cmd}\n"
                "      - name: Post the review\n        env:\n          GH_TOKEN: ${{ github.token }}\n"
                "          PR: ${{ github.event.pull_request.number }}\n"
                + ("        run: gh pr comment \"$PR\" --edit-last --body-file review.md || gh pr comment \"$PR\" --body-file review.md\n"
                   if template == "walkthrough" else "        run: gh pr comment \"$PR\" --body-file review.md\n")), cmd
    guess, found = _detect(Path(repo), template)
    command = " ".join(str(command or "").split()) or found
    if not command:
        raise ValueError("workflow: give the command that builds the docs" if template == "docs-build"
                         else "workflow: give the command that runs the smoke tests")
    if len(command) > 500 or "${{" in command:
        raise ValueError("workflow: the command must be one line under 500 characters, without ${{ }}")
    trigger = ("on:\n  pull_request:\n  workflow_dispatch:\n" if template == "qa-smoke" else
               "on:\n  pull_request:\n    paths: [\"docs/**\", \"mkdocs.yml\", \"**/*.md\"]\n"
               "  push:\n    paths: [\"docs/**\", \"mkdocs.yml\", \"**/*.md\"]\n  workflow_dispatch:\n")
    step = "Smoke test" if template == "qa-smoke" else "Build the docs"
    return (f"name: {TEMPLATES[template]['name']}\n{trigger}permissions:\n  contents: read\n"
            f"jobs:\n  {template.split('-')[0]}:\n    runs-on: ubuntu-latest\n    timeout-minutes: 20\n    steps:\n"
            "      - uses: actions/checkout@v4\n" + _SETUP[_setup_of(command, guess)] +
            f"      - name: {step}\n        run: {json.dumps(command)}\n"), command


def _path(template: str) -> str:
    return f".github/workflows/{TEMPLATES[template]['file']}"


def preview(repo: str | Path, template: str, engine: str = "claude-code", command: str | None = None) -> dict:
    """The workflow file and its diff against what the repo's HEAD has at that path."""
    repo = Path(repo)
    if not (repo / ".git").exists():
        raise ValueError(f"not a git repo: {repo}")
    text, cmd = render(repo, template, engine, command)
    path = _path(template)
    diff, exists = _file_diff(repo, path, text)
    guides = _guidelines(repo) if template == "code-review" else ""
    if guides:   # the code review reads them from the repo: they go in the same commit
        diff += _file_diff(repo, GUIDES_PATH, guides + "\n")[0]
    return {"path": path, "content": text, "exists": exists, "command": cmd, "diff": diff,
            **({"guidelines": guides} if guides else {})}


def _write_inside(root: Path, rel: str, text: str) -> None:
    """Write `rel` under `root`, refusing when a folder or the file on the way is a link: the checked-out repo may
    commit `.github` as a link to anywhere, and its content is not ours to trust."""
    p = root
    for part in Path(rel).parts:
        p = p / part
        if p.is_symlink():
            raise ValueError(f"{rel}: {p.relative_to(root)} in the repo is a link; refusing to write through it")
    p.parent.mkdir(parents=True, exist_ok=True)
    if p.parent.resolve() != (root.resolve() / rel).parent:
        raise ValueError(f"{rel}: its folder is not inside the repo")
    p.write_text(text)


def _author(repo: Path) -> str:
    get = lambda k: gitutil.run(repo, "config", k).stdout.strip()
    name, email = get("user.name"), get("user.email")
    return f"{name} <{email}>" if name and email else "Practorum <practorum@localhost>"


def _on_branch(repo: Path, base: str, title: str, change) -> dict:
    """Make a change in a temporary worktree on a new branch `base` (or -2, -3 ...) and commit it; never pushed."""
    taken = lambda b: gitutil.run(repo, "rev-parse", "--verify", "--quiet", f"refs/heads/{b}").returncode == 0
    branch = next(b for b in [base] + [f"{base}-{i}" for i in range(2, 100)] if not taken(b))
    tmp = Path(tempfile.mkdtemp(prefix="practorum-ci-"))
    wt = tmp / "wt"
    try:
        gitutil.worktree_add(repo, wt, branch, "HEAD")
        change(wt)
        sha = gitutil.commit_all(wt, title, author=_author(repo))
    finally:
        gitutil.run(repo, "worktree", "remove", "--force", str(wt))
        shutil.rmtree(tmp, ignore_errors=True)
        gitutil.run(repo, "worktree", "prune")
    return {"branch": branch, "commit": sha}


def _installed(repo: Path) -> list[str]:
    """The templates whose workflow file the repo's HEAD has."""
    return [k for k in TEMPLATES if gitutil.run(repo, "cat-file", "-e", f"HEAD:{_path(k)}").returncode == 0]


def status(repo: str | Path) -> list[dict]:
    """The app's workflows the repo has, each with its last 10 runs from gh (empty when gh cannot say)."""
    repo, out = Path(repo), []
    for k in _installed(repo):
        r = subprocess.run(["gh", "run", "list", "--workflow", TEMPLATES[k]["file"], "--limit", "10", "--json",
                            "databaseId,status,conclusion,createdAt,url,headBranch"], cwd=repo, capture_output=True, text=True, timeout=60)
        try:
            runs = json.loads(r.stdout) if r.returncode == 0 else []
        except ValueError:
            runs = []
        out.append({"template": k, "name": TEMPLATES[k]["name"], "path": _path(k), "runs": runs if isinstance(runs, list) else [],
                    **({"error": " ".join(r.stderr.split())[-200:]} if r.returncode != 0 else {})})
    return out


def remove(repo: str | Path, template: str) -> dict:
    """Commit the deletion of one of the app's workflows on a new branch `practorum/ci-remove-<template>`; never pushed."""
    repo = Path(repo)
    if template not in TEMPLATES:
        raise ValueError(f"workflow: pick one of {', '.join(TEMPLATES)}, not {template!r}")
    if template not in _installed(repo):
        raise ValueError(f"{_path(template)} is not in this repo")
    def change(wt: Path):
        f = wt / _path(template)
        if f.is_symlink() or any(p.is_symlink() for p in f.parents if wt in p.parents):
            raise ValueError(f"{_path(template)}: a folder on the way is a link; refusing")
        f.unlink()
    got = _on_branch(repo, f"practorum/ci-remove-{template}", f"Remove the {TEMPLATES[template]['name']} GitHub Actions workflow", change)
    return {**got, "path": _path(template)}


def install(repo: str | Path, template: str, engine: str = "claude-code", command: str | None = None) -> dict:
    """Commit the workflow on a new branch `practorum/ci-<template>` (or -2, -3 ...); never pushed."""
    repo = Path(repo)
    p = preview(repo, template, engine, command)
    if not p["diff"]:
        raise ValueError(f"{p['path']} already has this content")
    def change(wt: Path):
        _write_inside(wt, p["path"], p["content"])
        if p.get("guidelines"):
            _write_inside(wt, GUIDES_PATH, p["guidelines"] + "\n")
    got = _on_branch(repo, f"practorum/ci-{template}", f"Add the {TEMPLATES[template]['name']} GitHub Actions workflow"
                     + (" and the review guidelines" if p.get("guidelines") else ""), change)
    return {**got, "path": p["path"]}
