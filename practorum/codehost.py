"""Which code host a repo's pull requests live on, read from its remote URL, and GitLab over the user's own `glab`.

GitHub (`gh`) stays the default; a repo whose remote is on a GitLab host gets merge requests here: the open ones listed
for the `pr` automation event, and a run's merge request opened. Only `glab api` is used (its REST paths stay the same
across glab versions). glab is pointed at the remote's own host, never one a variable or a repo's config picks, and a
token in the environment goes only to the host it is meant for. Text goes on stdin as JSON, never into argv.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
from urllib.parse import urlsplit

from . import gitutil

GITHUB_ONLY = "This project's remote is on GitLab: this works on GitHub only."
NO_GLAB = "GitLab CLI `glab` not found — install it and run `glab auth login`, then try again."
_HOST_VARS = ("GITLAB_HOST", "GITLAB_URI", "GITLAB_URL", "GL_HOST")
_TOKEN_VARS = ("GITLAB_TOKEN", "GITLAB_ACCESS_TOKEN", "OAUTH_TOKEN")
_HOSTNAME = re.compile(r"[a-z0-9][a-z0-9.-]{0,252}")
_PROJECT = "projects/:fullpath/"   # a project API path's placeholder: _glab puts the GitLab remote's project there


def host_of_url(url: str) -> str | None:
    """The host name of `https://host/…`, `ssh://user@host:port/…` or scp-like `user@host:path`."""
    url = (url or "").strip()
    if "://" in url:
        h = urlsplit(url).hostname
    elif ":" in url and not url.startswith("/"):
        h = url.split(":", 1)[0].rsplit("@", 1)[-1]
    else:
        h = None
    h = (h or "").lower()
    return h if h and "/" not in h else None


def _own_host(users_host: str | None) -> str | None:
    """The host a GITLAB_HOST value names (a URL or a bare host name); None when it is unset or blank."""
    users_host = (users_host or "").strip()
    return (host_of_url(users_host) or users_host.lower()) if users_host else None


def _is_gitlab(h: str, users_host: str | None) -> bool:
    """One of its labels is `gitlab` (gitlab.com, gitlab.example.com), or the user's own GITLAB_HOST names it."""
    return "gitlab" in h.rstrip(".").split(".") or _own_host(users_host) == h


def host_of_remote(url: str) -> str:
    """gitlab when the remote's host is a GitLab host; else github."""
    h = host_of_url(url)
    return "gitlab" if h and _is_gitlab(h, os.environ.get("GITLAB_HOST")) else "github"


def _remotes(repo) -> list[tuple[str, str]]:
    """(name, fetch URL) of each remote, origin first."""
    r = gitutil.run(repo, "remote", "-v")
    out: dict[str, str] = {}
    for line in (r.stdout if r.returncode == 0 else "").splitlines():
        name, _, rest = line.partition("\t")
        if rest.endswith(" (fetch)") and not name.startswith("-"):
            out.setdefault(name, rest[:-len(" (fetch)")].strip())
    return sorted(out.items(), key=lambda nu: nu[0] != "origin")


def gitlab_remote(repo) -> tuple[str, str] | None:
    """The remote a project's merge requests live on: the first on a GitLab host (origin first). None when any remote
    is on GitHub: then the pull requests are there, wherever origin points (as codehost.rs picks it)."""
    rs = _remotes(repo)
    hosts = [(n, u, host_of_url(u)) for n, u in rs]
    if any(h and (h == "github.com" or h.endswith(".github.com")) for _, _, h in hosts):
        return None
    users_host = os.environ.get("GITLAB_HOST")
    return next(((n, u) for n, u, h in hosts if h and _is_gitlab(h, users_host)), None)


def host(repo) -> str:
    """The code host of the repo: `gitlab` or `github` (also with no remote, as before)."""
    return "gitlab" if gitlab_remote(repo) else "github"


_PART = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.-]*")


def project_of_url(url: str) -> str | None:
    """The project path of a remote URL, URL-encoded as GitLab's API takes it (`group%2Fsub%2Fproject`); each part as
    GitLab allows it, so nothing in it can change the API path."""
    url = (url or "").strip()
    path = urlsplit(url).path if "://" in url else url.split(":", 1)[1] if ":" in url else ""
    path = path.strip("/")
    parts = (path[:-4] if path.endswith(".git") else path).split("/")
    return "%2F".join(parts) if len(parts) >= 2 and all(_PART.fullmatch(p) for p in parts) else None


def _token_meant_for(h: str, users_host: str | None) -> bool:
    """The token is for the host the user's own GITLAB_HOST names, or gitlab.com when it names none."""
    own = _own_host(users_host)
    return own == h if own else h == "gitlab.com"


def _glab(repo, *args: str, input: str | None = None) -> str:
    remote = gitlab_remote(repo)
    h = host_of_url(remote[1]) if remote else None
    if not h or not _HOSTNAME.fullmatch(h):
        raise RuntimeError("this project has no GitLab remote")
    project = project_of_url(remote[1])
    if not project:
        raise RuntimeError("the GitLab remote's URL names no project glab can be asked about")
    # the GitLab remote's own project, never one glab picks itself (from another remote, or one it resolved before)
    args = tuple(f"projects/{project}/{a[len(_PROJECT):]}" if a.startswith(_PROJECT) else a for a in args)
    # a repo's own glab settings could point glab and its token elsewhere; the engine runs unattended, so never here
    gd = gitutil.run(repo, "rev-parse", "--absolute-git-dir").stdout.strip()
    if (gd and os.path.lexists(os.path.join(gd, "glab-cli"))) or os.path.lexists(os.path.join(str(repo), ".glab-cli")):
        raise RuntimeError("this project has its own glab settings (.git/glab-cli or .glab-cli): remove them to use GitLab here")
    env = gitutil.guard_env(repo)  # glab reads the remotes with git: the repo's own config starts nothing
    users_host = os.environ.get("GITLAB_HOST")
    for v in _HOST_VARS:
        env.pop(v, None)
    if not _token_meant_for(h, users_host):
        for v in _TOKEN_VARS:
            env.pop(v, None)
    env.update(NO_PROMPT="1", NO_COLOR="1", GLAB_CHECK_UPDATE="false")
    try:
        # no body: glab gets no stdin at all, never the engine's own (a child that reads it would wait on it)
        feed = {"input": input} if input is not None else {"stdin": subprocess.DEVNULL}
        r = subprocess.run(["glab", args[0], "--hostname", h, *args[1:]], cwd=str(repo), capture_output=True,
                           text=True, timeout=60, env=env, **feed)
    except FileNotFoundError:
        raise RuntimeError(NO_GLAB) from None
    if r.returncode != 0:
        raise RuntimeError(" ".join((r.stderr or r.stdout).split())[-200:] or f"glab exit {r.returncode}")
    return r.stdout


def _get(repo, path: str, **fields) -> object:
    args = ["api", "--method", "GET", f"projects/:fullpath/{path}"]
    for k, v in fields.items():
        args += ["-f", f"{k}={v}"]
    return json.loads(_glab(repo, *args) or "null")


def _send(repo, method: str, path: str, body: dict) -> object:
    out = _glab(repo, "api", "--method", method, f"projects/:fullpath/{path}", "--input", "-", input=json.dumps(body))
    try:
        return json.loads(out)
    except ValueError:
        return None


def open_requests(repo) -> list[dict]:
    """Open merge requests as `gh pr list --json number,title,body,url` gives pull requests."""
    rows = _get(repo, "merge_requests", state="opened", per_page=30, order_by="created_at")
    return [{"number": m.get("iid"), "title": m.get("title") or "", "body": m.get("description") or "", "url": m.get("web_url") or ""}
            for m in rows if isinstance(m, dict)] if isinstance(rows, list) else []


def open_merge_request(repo, branch: str, base: str, title: str, body: str, draft: bool = False) -> str:
    """Open a merge request from `branch` into `base`: its URL, the open one's when the branch has one, else glab's own
    first line on a failure."""
    try:
        m = _send(repo, "POST", "merge_requests", {"source_branch": branch, "target_branch": base,
                                                    "title": f"Draft: {title}" if draft else title, "description": body})
        url = (m or {}).get("web_url") if isinstance(m, dict) else None
        return url or "glab gave no merge request link."
    except RuntimeError as e:
        if "already exists" not in str(e):
            return str(e)
        try:
            rows = _get(repo, "merge_requests", state="opened", source_branch=branch)
        except RuntimeError:
            return str(e)
        found = next((m.get("web_url") for m in rows if isinstance(m, dict) and m.get("web_url")), None) if isinstance(rows, list) else None
        return found or str(e)
