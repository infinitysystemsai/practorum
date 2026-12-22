"""Thin git helpers: isolated worktrees, commits, and a gated merge."""
from __future__ import annotations
import contextlib
import os
import shutil
import signal
import subprocess
import threading
import time
from pathlib import Path

from . import secretscan


class GitError(RuntimeError):
    pass


class MergeInProgress(GitError):
    """The checkout already has a merge or rebase under way (`op` says which)."""
    def __init__(self, op: str):
        super().__init__(f"a {op} is already in progress")
        self.op = op


class RepoDirty(GitError):
    """Git refused to merge because it would overwrite the local `files`."""
    def __init__(self, files: list[str]):
        super().__init__("local changes would be overwritten: " + ", ".join(files))
        self.files = files


class MergeConflict(GitError):
    pass


class Moved(GitError):
    """A folder the engine made is not where it was made: a command moved it, or put a link in its place."""
    def __init__(self, folder: str):
        super().__init__(f"{folder} is not the folder that was made here: it was moved or replaced by a link, so nothing is done in it")


class SecretFound(GitError):
    """The secret scan stopped a commit; `hits` say where and what kind (never the value)."""
    def __init__(self, hits: list[dict]):
        super().__init__(f"{secretscan.describe(hits)}; nothing was committed. Remove it, or allow it once "
                         "with a reason (Run -> Allow once)")
        self.hits = hits


_OWN = False   # set by a run's own engine process (own_config): its repo is one the user trusted and configured


@contextlib.contextmanager
def own_config(on: bool = True):
    """While it holds (`on`), git uses the repo's own config as the user's git does (its filters, signing): only the
    engine command of a run in a trusted repo (run, approve, revise, resume, compare), whose worktrees share that config
    and which a sandboxed build cannot write. Process-wide, not per thread: parallel builds need it too."""
    global _OWN
    was, _OWN = _OWN, _OWN or on
    try:
        yield
    finally:
        _OWN = was


_places: dict[str, str] = {}   # a folder the engine made -> where it really was then


def keep(folder: str | Path) -> None:
    """Note where a folder the engine just made is, so that `real` knows it. One in a `.practorum` folder needs no note."""
    here = os.path.abspath(folder)
    _places[here] = _places[os.path.realpath(here)] = os.path.realpath(here)


def real(folder: str | Path) -> str:
    """Where `folder` really is; raises Moved when it, or a folder above it that the engine made, is not where it was made.
    Asked each time before a command, or git outside the sandbox, starts in `folder`: what ran there before could have left
    a link in its place. Everything in a project's `.practorum` folder is the engine's, so no link is followed there; above it,
    above a noted folder, and in the app's own `~/.practorum`, a link is the user's own.
    shortcut: a process that still runs could change the folder after this look; what the sandbox closes it cannot."""
    p = Path(os.path.abspath(folder))
    now, state = os.path.realpath(p), Path.home() / ".practorum"
    for up in (p, *p.parents):
        place = _places.get(str(up)) or (os.path.realpath(up) if up.name == ".practorum" and up != state else "")
        if place and os.path.normcase(now) != os.path.normcase(os.path.normpath(os.path.join(place, p.relative_to(up)))):
            raise Moved(str(p))
    return now


def run(repo: str | Path, *args: str, errors: str = "strict", env: dict | None = None, own_session: bool = False) -> subprocess.CompletedProcess:
    """git in `repo`, the way every git the engine runs outside the sandbox goes: with guard_env, so a folder's git
    config (one that arrived with its own `.git`, a PR checkout, a repo nobody trusted) starts none of its programs,
    unless own_config() said this is a run's own trusted repo. core.fsmonitor stays off either way, here and in any git
    this one starts in a repo a build made inside (status and diff never enter one: --ignore-submodules=all).
    `env` adds to the environment; `own_session`: a signal to the engine's group does not reach this git."""
    real(repo)
    base = os.environ if _OWN else guard_env(repo)
    return subprocess.run(["git", "-C", str(repo), "-c", "core.fsmonitor=false", *args], capture_output=True, text=True,
                          errors=errors, env={**base, **(env or {})}, start_new_session=own_session)


def _git(repo: str | Path, *args: str, errors: str = "strict") -> str:
    r = run(repo, *args, errors=errors)
    if r.returncode != 0:
        raise GitError(f"git {' '.join(args)}: {r.stderr.strip() or r.stdout.strip()}")
    return r.stdout.strip()


def head(repo: str | Path) -> str:
    return _git(repo, "rev-parse", "HEAD")


def current_branch(repo: str | Path) -> str:
    return _git(repo, "rev-parse", "--abbrev-ref", "HEAD")


def _git_dir(repo: str | Path) -> Path:
    return Path(_git(repo, "rev-parse", "--absolute-git-dir"))


def in_progress(repo: str | Path) -> str | None:
    """'merge' or 'rebase' when the checkout has one under way, else None."""
    gd = _git_dir(repo)
    if (gd / "MERGE_HEAD").exists():
        return "merge"
    if (gd / "rebase-merge").exists() or (gd / "rebase-apply").exists():
        return "rebase"
    return None


def unfinished(repo: str | Path, op: str) -> str:
    """One line telling the user how to clear their own merge or rebase."""
    return (f"a {op} is in progress in {Path(repo).resolve()}: finish or abort your {op} "
            f"(`git {op} --continue` or `git {op} --abort`)")


def blocker(repo: str | Path) -> str | None:
    """Why a run cannot start in this repo (one line a person can act on), or None."""
    where = Path(repo).resolve()
    try:
        op = in_progress(repo)
    except GitError:
        return f"{where} is not a git repository: run `git init` there and make a first commit"
    if op:
        return unfinished(repo, op)
    try:
        head(repo)
    except GitError:
        return f"{where} has no commits yet: make a first commit"
    if current_branch(repo) == "HEAD":
        return (f"{where} is on a detached HEAD, so what a run merges would be on no branch: run `git switch <branch>` there, or "
                "`git switch -c <new branch>`")
    return None


def worktree_add(repo: str | Path, worktree_dir: str | Path, branch: str,
                 base: str) -> Path:
    """Create `branch` from `base` in its own checkout at `worktree_dir`."""
    wt = Path(worktree_dir)
    if wt.exists():
        raise GitError(f"worktree path already exists: {wt}")
    _git(repo, *NO_HOOKS, "worktree", "add", "-b", branch, str(wt), base)   # post-checkout would run here
    keep(wt)
    return wt


def discard_work(repo: str | Path, worktree_dir: str | Path, branch: str) -> None:
    """Remove a work checkout and its branch. Best effort: never raises."""
    wt = Path(worktree_dir)
    try:
        if wt.is_symlink():
            real(wt.parent)
            wt.unlink()   # the link alone, never what it leads to
        elif wt.exists():
            real(wt)
            _git(repo, "worktree", "remove", "--force", str(wt))
    except Moved:
        pass   # below a link: not the engine's folder
    except GitError:
        shutil.rmtree(wt, ignore_errors=True)   # a folder git no longer knows about
    try:
        _git(repo, "worktree", "prune")   # a branch still listed for a gone checkout cannot be deleted
    except GitError:
        pass
    branch_delete(repo, branch)
    from . import sandbox   # here: it imports this module
    sandbox.prune_caches()   # the checkout's own tool caches go with it


def discard_run(repo: str | Path, worktrees_dir: str | Path, branch_prefix: str) -> None:
    """Remove every work checkout under `worktrees_dir` and every branch under
    `branch_prefix`. Best effort: never raises."""
    wts = Path(worktrees_dir)
    for wt in (sorted(wts.iterdir()) if wts.is_dir() else []):
        discard_work(repo, wt, branch_prefix + wt.name)
    try:
        left = _git(repo, "for-each-ref", "--format=%(refname:short)",
                    f"refs/heads/{branch_prefix}").split()
    except GitError:
        return
    for b in left:
        branch_delete(repo, b)


# The engine's own commit and merge run outside the sandbox, after a build that could have edited the hooks in its
# worktree (a husky folder, a pre-commit config): they never run the repo's hooks.
NO_HOOKS: tuple[str, ...] = ("-c", "core.hooksPath=/dev/null")

_LFS = ("git-lfs clean -- %f", "git-lfs smudge -- %f", "git-lfs filter-process")


# where git connects and whom it trusts: a repo's own value (`curloptresolve` plus its own CA) could hand the user's
# saved sign-in to another server, and no safe value can be set back through the environment
_ROUTES = ("sslcainfo", "sslcapath", "sslcert", "sslkey", "sslbackend", "pinnedpubkey", "curloptresolve",
           "proxysslcainfo", "proxysslcert", "proxysslkey", "cookiefile", "extraheader")
_GUARDED = (r"^(filter\..+\.(clean|smudge|process)|lfs\.(customtransfer|extension)\..+|lfs\.standalonetransferagent"
            r"|core\.(sshcommand|askpass|alternaterefscommand)|remote\..+\.(uploadpack|receivepack)|credential\.(.+\.)?helper"
            r"|gpg\.(.+\.)?(program|defaultkeycommand)|merge\..+\.driver|core\.gitproxy|http\.(.+\.)?(proxy|sslverify)"
            r"|remote\..+\.(proxy|proxyauthmethod)|http\.(.+\.)?(" + "|".join(_ROUTES) + "))$")
_PROTOCOLS = ("protocol.allow", "protocol.file.allow", "protocol.git.allow", "protocol.ssh.allow", "protocol.http.allow", "protocol.https.allow")


def _program_default(key: str) -> str | None:
    """What a program setting is when the user has none of their own: git's default, or one that runs nothing."""
    section, name = key.split(".", 1)[0], key.rsplit(".", 1)[-1]
    if (section, name) == ("core", "sshcommand"):
        return "ssh"
    if (section, name) in (("core", "askpass"), ("core", "alternaterefscommand"), ("credential", "helper"), ("gpg", "defaultkeycommand")):
        return ""
    if (section, name) == ("gpg", "program"):
        return {"gpg.ssh.program": "ssh-keygen", "gpg.x509.program": "gpgsm"}.get(key, "gpg")
    if (section, name) == ("http", "proxy"):
        return ""   # no proxy of the repo's own between git and the remote
    if (section, name) == ("http", "sslverify"):
        return "true"
    return "false" if (section, name) == ("merge", "driver") else None   # the repo's own merge driver: a conflict instead


def guard_env(repo: str | Path) -> dict[str, str]:
    """Environment for git (or a tool that runs git, like gh) in `repo` that runs none of the repo's own hooks,
    fsmonitor, filter drivers or the programs its config names (ssh, credential helpers, signing, merge drivers), and
    signs nothing: the same GIT_CONFIG_* overrides as the desktop app's guard_env."""
    real(repo)
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_CONFIG_")}
    out = subprocess.run(["git", "-C", str(repo), "-c", "core.fsmonitor=false", "config", "--show-scope", "-z", "--get-regexp", _GUARDED],
                         capture_output=True, text=True, env=env).stdout.split("\0")
    entries = [(s, *(kv.split("\n", 1) + [""])[:2]) for s, kv in zip(out[::2], out[1::2])]
    own = lambda scope: scope in ("global", "system")
    lfs_runs = any(not own(s) and k.startswith("lfs.") for s, k, _ in entries)
    users_lfs = not lfs_runs and any(own(s) and k.startswith("filter.lfs.") and v in _LFS for s, k, v in entries)
    names = ["lfs"] if lfs_runs else []
    for s, k, v in entries:
        n = k[len("filter."):].rsplit(".", 1)[0] if k.startswith("filter.") else None
        if n and not own(s) and not (users_lfs and v in _LFS) and n not in names:
            names.append(n)
    sets = [("core.hooksPath", "/dev/null"), ("core.fsmonitor", "false"), ("commit.gpgSign", "false"), ("tag.gpgSign", "false"),
            ("push.gpgSign", "false"), ("log.showSignature", "false"), ("protocol.ext.allow", "never"),
            ("submodule.recurse", "false")]   # a checkout never enters a submodule, whose own config would run
    sets += [(f"filter.{n}.{k}", v) for n in names for k, v in (("clean", "cat"), ("smudge", "cat"), ("process", ""))]
    # git keeps the first upload-pack or receive-pack a remote names, the repo's: then no fetch or push goes at all
    # likewise when the repo routes or trusts connections its own way (_ROUTES, a remote's own proxy)
    if any(not own(s) and (k.startswith("remote.") and k.endswith((".uploadpack", ".receivepack", ".proxy", ".proxyauthmethod"))
                           or k.startswith("http.") and k.rsplit(".", 1)[-1] in _ROUTES) for s, k, _ in entries):
        sets += [(k, "never") for k in _PROTOCOLS]
    seen = set()
    for s, k, _ in entries:
        default = _program_default(k)
        if default is None or own(s) or k in seen:
            continue
        seen.add(k)
        mine = [v for s2, k2, v in entries if own(s2) and k2 == k]
        sets += [(k, ""), *((k, v) for v in mine)] if k.startswith("credential.") else [(k, mine[-1] if mine else default)]
    for i, (k, v) in enumerate(sets):
        env[f"GIT_CONFIG_KEY_{i}"], env[f"GIT_CONFIG_VALUE_{i}"] = k, v
    env["GIT_CONFIG_COUNT"] = str(len(sets))
    # git takes the first core.gitProxy it reads, the repo's before any set here; a set GIT_PROXY_COMMAND, even empty,
    # is read instead of them all. shortcut: the user's own gitProxy is dropped too in such a repo (git:// is rare)
    if any(not own(s) and k == "core.gitproxy" for s, k, _ in entries):
        env["GIT_PROXY_COMMAND"] = ""
    return env


# what a build or a pull request must not change (as reviews.rs AGENT_CONFIG): an agent CLI loads these, and hooks or
# connectors in them run commands. The bare folder names: a `.claude` that is itself a link
AGENT_CONFIG = (":(glob,icase)**/.claude/**", ":(glob,icase)**/.mcp.json", ":(glob,icase)**/.codex/**",
                ":(glob,icase)**/.grok/**", ":(glob,icase)**/.cursor/**", ":(glob,icase)**/.grok", ":(glob,icase)**/.cursor",
                ":(glob,icase)**/.agents/**", ":(glob,icase)**/CLAUDE*.md", ":(glob,icase)**/AGENTS*.md",
                ":(glob,icase)**/.claude", ":(glob,icase)**/.codex", ":(glob,icase)**/.agents")


class AgentConfigChanged(GitError):
    """A build changed agent settings or instructions (`paths`): nothing was committed."""
    def __init__(self, paths: list[str]):
        super().__init__(f"the build changed agent settings or instructions ({', '.join(paths)[:200]}), which agents "
                         "started later would load: nothing was committed; make such a change by hand")
        self.paths = paths


def staged_agent_config(worktree: str | Path) -> list[str]:
    """The staged paths that add, change or remove agent config (AGENT_CONFIG), also through a link of those names
    (a `.claude` that points at another folder of the repo)."""
    wt = Path(worktree)
    # dirty: a repo the build made at such a path counts, and git never looks inside it
    names = lambda *spec: set(_git(wt, "diff", "--cached", "--name-only", "-z", "--no-renames",
                                   "--ignore-submodules=dirty", "--", *spec).split("\0")) - {""}
    hits = names(*AGENT_CONFIG)
    links = [ln.split("\t", 1)[1] for ln in _git(wt, "ls-files", "-s", "-z", "--", *AGENT_CONFIG).split("\0")
             if ln.startswith("120000 ") and "\t" in ln]
    if links:
        targets = [os.path.realpath(wt / ln) for ln in links]
        hits |= {c for c in names() if any(os.path.realpath(wt / c) == t or os.path.realpath(wt / c).startswith(t + os.sep)
                                           for t in targets)}
    return sorted(hits)


def commit_all(worktree: str | Path, message: str,
               author: str = "Practorum <practorum@localhost>", allow_secrets: bool = False,
               agent_config: bool = True) -> str | None:
    """Stage everything and commit. Returns the new sha, or None if nothing changed.

    Raises SecretFound, committing nothing, when the added lines hold a likely secret (unless `allow_secrets`);
    a diff that cannot be read stops the commit too (GitError). With `agent_config` False (a build), a change to
    agent config raises AgentConfigChanged, committing nothing."""
    _git(worktree, "add", "-A")
    # a repo the build made inside the worktree is staged as a gitlink: git is never run inside it (its own config)
    status = _git(worktree, "status", "--porcelain", "--ignore-submodules=all")
    if not status:
        return None
    if not agent_config:
        changed = staged_agent_config(worktree)
        if changed:
            raise AgentConfigChanged(changed)
    if not allow_secrets:
        # fixed prefixes, no colour, binary as text: the repo's or user's diff settings cannot hide a line
        hits = secretscan.scan_diff(_git(worktree, "-c", "core.quotePath=false", "diff", "--cached", "--ignore-submodules=all", "--no-ext-diff",
                                         "--no-textconv", "--no-color", "--text", "--no-renames", "-U0",
                                         "--src-prefix=a/", "--dst-prefix=b/", errors="replace"))
        if hits:
            raise SecretFound(hits)
    name, email = _split_author(author)
    _git(worktree, *NO_HOOKS, "-c", f"user.name={name}", "-c", f"user.email={email}",
         "commit", "--no-verify", "-m", message)
    return head(worktree)


LOCK_WAITS = (0.2, 0.5, 1.0, 2.0)   # seconds between looks while another git holds the index


def _wait_for_index(git_dir: Path) -> None:
    """Wait a few seconds while another git (an IDE, the app's status poll) holds index.lock."""
    for wait in LOCK_WAITS:
        if not (git_dir / "index.lock").exists():
            return
        time.sleep(wait)


@contextlib.contextmanager
def _stop_waits():
    """Hold a stop (SIGTERM, Ctrl-C) back until the block ends: a merge cut in half stays open in the user's checkout."""
    if threading.current_thread() is not threading.main_thread():   # a stop unwinds the main thread; this one ends its merge
        yield
        return
    held: list[int] = []
    old = {s: signal.signal(s, lambda n, _: held.append(n)) for s in (signal.SIGTERM, signal.SIGINT)}
    try:
        yield
    finally:
        for s, handler in old.items():
            signal.signal(s, handler or signal.SIG_DFL)
        if held:
            signal.raise_signal(held[0])


def merge_ff_or_noff(repo: str | Path, branch: str, message: str,
                     author: str = "Practorum <practorum@localhost>", ff: bool = False) -> str:
    """Merge `branch` into the checkout's current branch (a merge commit unless `ff`).

    Never touches a merge it did not start: raises MergeInProgress when one is
    already under way, RepoDirty when local changes block it (git starts nothing
    then), and MergeConflict after aborting its own conflicted merge. A stop waits until the merge is whole.
    """
    with _stop_waits():
        return _merge(repo, branch, message, author, ff)


def _merge(repo: str | Path, branch: str, message: str, author: str, ff: bool) -> str:
    op = in_progress(repo)
    if op:
        raise MergeInProgress(op)
    target = _git(repo, "rev-parse", f"{branch}^{{commit}}")
    name, email = _split_author(author)
    merge_head = _git_dir(repo) / "MERGE_HEAD"
    for attempt in range(3):
        _wait_for_index(merge_head.parent)
        r = run(repo, *NO_HOOKS, "-c", f"user.name={name}", "-c", f"user.email={email}",
                "merge", "--no-verify", "--ff" if ff else "--no-ff", "-m", message, branch,
                env={"LC_ALL": "C"}, own_session=True)   # the refusal text is matched below
        out = (r.stdout + r.stderr).strip()
        if r.returncode == 0 or attempt == 2 or not ("index.lock" in out or "Unable to write index" in out):
            break
        # another git took the index first: git changed no file, but it may have left its MERGE_HEAD
        _wait_for_index(merge_head.parent)
        if merge_head.exists() and merge_head.read_text().split()[:1] == [target]:
            _git(repo, "merge", "--abort")
    if r.returncode == 0:
        return head(repo)
    if merge_head.exists():
        if merge_head.read_text().split()[:1] != [target]:
            raise MergeInProgress("merge")   # someone else's merge began meanwhile: leave it alone
        _git(repo, "merge", "--abort")
        conflicts = [ln for ln in out.splitlines() if ln.startswith("CONFLICT")]
        raise MergeConflict("; ".join(conflicts) or out)
    if "would be overwritten by merge" in out:
        raise RepoDirty([ln.strip() for ln in out.splitlines() if ln[:1] in (" ", "\t")])
    raise GitError(f"git merge {branch}: {out}")


def branch_delete(repo: str | Path, branch: str) -> None:
    try:
        _git(repo, "branch", "-D", branch)
    except GitError:
        pass  # a branch that was merged or never created is fine to ignore


def _split_author(author: str) -> tuple[str, str]:
    # "Name <email>" -> ("Name", "email")
    if "<" in author and author.endswith(">"):
        name, email = author.split("<", 1)
        return name.strip() or "practorum", email[:-1].strip() or "practorum@localhost"
    return author, "practorum@localhost"
