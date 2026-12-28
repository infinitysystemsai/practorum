"""Open a GitHub PR for a finished run, using the user's own `gh` CLI.

No tokens in the repo: `gh` carries the user's auth. We derive a stable branch
name from the run id and a title/body from the run's contract (features.json).
"""
from __future__ import annotations
import re
import json
import shutil
import subprocess
from pathlib import Path

from . import codehost, gitutil
from .contract import Contract


def _contract(space) -> Contract:
    return Contract.from_json((Path(space) / "documents" / "features.json").read_text())


def pr_branch(space) -> str:
    """Stable branch name for a run's PR, from the run dir name."""
    return f"practorum/{Path(space).name or 'run'}"


def _title_from_brief(brief: str) -> str:
    first = next((ln.strip() for ln in brief.splitlines() if ln.strip()), "Practorum run")
    return first[:72]


def pr_title_body(space, line: bool = True) -> tuple[str, str]:
    """Title from the brief; body lists the run's validated features + commits, and ends with our line unless it is off."""
    c = _contract(space)
    title = _title_from_brief(c.brief)
    validated = [f for f in c.features if f.status == "validated"]
    lines = [c.brief.strip(), "", "## Features", ""]
    if validated:
        for f in validated:
            sha = (f.commit_id or "")[:7]
            lines.append(f"- **{f.id}** — {f.description}" + (f" (`{sha}`)" if sha else ""))
    else:
        lines.append("_No validated features._")
    behaviour = _behaviour(space)
    if behaviour:
        lines += ["", "## What changes in behaviour", "", behaviour]
    if line:
        lines += ["", "— opened with [Practorum](https://practorum.com)"]
    return title, "\n".join(lines)


def _behaviour(space) -> str:
    """The product layer (else the first paragraph) of the run's walkthrough, when the app has one saved for its changes
    (`<state>/reviews/run-<first base>-<last merged head>.json`, written by the review of a run's changes)."""
    from .worker import state_dir
    base = head = None
    for f in sorted(Path(space, "sessions").glob("*/records.jsonl")):
        for line in f.read_text(errors="replace").splitlines():
            try:
                r = json.loads(line)
            except ValueError:
                continue
            if r.get("event") == "worker_start" and r.get("base") and base is None:
                base = r["base"]
            if r.get("event") == "merged" and r.get("head"):
                head = r["head"]
    ok = lambda s: isinstance(s, str) and 7 <= len(s) <= 64 and all(c in "0123456789abcdef" for c in s)
    if not (ok(base) and ok(head)):
        return ""
    try:
        saved = json.loads((state_dir() / "reviews" / f"run-{base}-{head}.json").read_text())
        product = str((saved.get("layers") or {}).get("product") or "").strip()
        if product:   # the walkthrough's user-visible layer says it best
            return product[:1500]
        text = saved.get("text") or ""
    except (OSError, ValueError, AttributeError):
        return ""
    first = next((p.strip() for p in str(text).split("\n\n") if p.strip() and not p.lstrip().startswith("#")), "")
    return first[:1500]


def _keep_url(space, url: str) -> None:
    try:   # kept with the run, so a track lists its pull requests
        (Path(space) / "documents" / "pr_url.txt").write_text(url + "\n")
    except OSError:
        pass


def open_pr(repo, space, *, base: str = "main", remote: str = "origin", draft: bool = False,
            line: bool = True) -> str:
    """Point the run branch at HEAD, push it, and open a PR (or a draft PR) via `gh`.

    Returns only the PR URL when there is one (also when the PR already existed
    and the push updated it), else a clear one-line message on a known issue
    (no gh, no plan, no remote, push/create failure). Never raises for those cases.
    """
    repo = Path(repo)
    remote_gl = codehost.gitlab_remote(repo)
    gitlab = remote_gl is not None
    if gitlab and shutil.which("glab") is None:
        return codehost.NO_GLAB
    if gitlab:
        remote = remote_gl[0]   # the branch goes to the remote whose project the merge request is opened on
    if not gitlab and shutil.which("gh") is None:
        return "GitHub CLI `gh` not found — install it and run `gh auth login`, then try again."
    branch = pr_branch(space)
    try:
        title, body = pr_title_body(space, line)
    except (OSError, ValueError, KeyError, TypeError):
        return (f"No plan in {space}: documents/features.json is missing or unreadable, "
                "so there is nothing to open a PR for.")

    def git(*args):
        return gitutil.run(repo, *args)

    r = git("branch", "-f", branch, "HEAD")
    if r.returncode != 0:
        return f"Could not create branch {branch}: {r.stderr.strip()}"
    if git("remote", "get-url", remote).returncode != 0:
        return f"No git remote `{remote}` — add one (e.g. `gh repo create`) and try again."
    # the run's commits may carry hooks a build wrote (a husky folder): the push runs none of them
    push = git(*gitutil.NO_HOOKS, "push", "--no-verify", "-u", remote, branch, "--force-with-lease")
    if push.returncode != 0:
        return f"Push failed: {push.stderr.strip()}"
    if gitlab:
        url = codehost.open_merge_request(repo, branch, base, title, body, draft)
        if url.startswith("https://"):
            _keep_url(space, url)
        return url
    # the body on stdin, as the app sends it: never an argument (`ps` shows those, and they have a length limit)
    argv = ["gh", "pr", "create", "--base", base, "--head", branch, "--title", title, "--body-file", "-"]
    if draft:
        argv.append("--draft")
    pr = subprocess.run(argv, cwd=str(repo), capture_output=True, text=True, input=body)
    url = re.search(r"https://\S+/pull/\d+", pr.stdout) or re.search(r"https://\S+/pull/\d+", pr.stderr)
    if url:
        _keep_url(space, url.group(0))
        return url.group(0)
    lines = (pr.stderr.strip() or pr.stdout.strip()).splitlines()
    return lines[0] if lines else ("gh pr create failed." if pr.returncode != 0 else "PR created.")
