"""Ask before merge: how risky a change is, by a fixed rule over its files, and which merges wait for the user's yes.

High risk when any is true: a changed path is about sign-in, secrets, payments, database migrations, or CI and deploy; a
dependency file changed; more than 400 changed lines or 20 files; a test file was deleted; the feature was planned during
the run. The rule reads names and numbers only: what it cannot see is in docs/safety.md, Ask before merge.
"""
from __future__ import annotations
import json
import os
import re
from dataclasses import dataclass
from pathlib import Path, PurePosixPath

from . import gitutil
from .contract import Feature
from .wsl import to_wsl

MAX_LINES, MAX_FILES = 400, 20
APPROVALS = ("off", "high", "always")   # when a merge waits for the user's yes, the strictest last


def approval(said) -> str | None:
    """A saved choice: None when nothing was chosen; one that is not in APPROVALS asks always."""
    return None if said is None or said == "" else said if isinstance(said, str) and said in APPROVALS else "always"


def kept_approval(file: Path, pick) -> str | None:
    """The choice `pick` finds in a file the app keeps: None when there is no file or no choice in it, "always" when the
    file cannot be read or is not what the app writes, so a damaged file never lets a merge through."""
    try:
        return approval(pick(json.loads(file.read_text(encoding="utf-8"))))
    except FileNotFoundError:
        return None
    except Exception:   # any wrong shape
        return "always"


def _project_choice(kept: dict, repo: str | Path):
    """The choice in projects.json for `repo`: of the nearest project with a choice that it is or lies in, so a checkout
    inside a project's `.practorum` and a folder of a project ask as that project, also when opened as their own."""
    here = Path(os.path.realpath(repo))
    if not isinstance(kept["projects"], list):
        raise ValueError("projects is no list")
    found = []
    for p in kept["projects"]:
        root = to_wsl(p["repo"])
        if not os.path.isabs(root):
            raise ValueError("a project without a folder")
        depth = next((len(d.parts) for d in (here, *here.parents) if _same(root, d)), 0)
        found += [(depth, p.get("defaults", {}).get("mergeApproval"))] if depth else []
    return next((said for _, said in sorted(found, key=lambda x: -x[0]) if approval(said)), None)


def _same(a: str, b: Path) -> bool:
    try:
        return os.path.samefile(a, b)   # also through a link, and on a disk that ignores the case of names
    except OSError:
        return False


def default_approval(repo: str | Path, state: Path) -> str:
    """What a run of `repo` asks when nobody said: as its project says in the app, then as Settings say, then off. The app
    keeps both in `state`, and shows the same (`mergeDefault` in desktop/ui/src/lib/settings.ts)."""
    return (kept_approval(state / "projects.json", lambda kept: _project_choice(kept, repo))
            or kept_approval(state / "merge-approval.json", lambda kept: kept["default"] or "unset") or "off")

# whole words of a path (`author.py` is not about auth), two that follow each other in one name too (sign-in, SignIn)
_WORDS = {
    "sign-in": {"auth", "authn", "authz", "oauth", "authenticate", "authentication", "authenticator", "authorize",
                "authorization", "login", "logout", "signin", "signout", "signup", "sso", "saml", "oidc", "jwt", "mfa", "2fa",
                "otp", "totp", "session", "sessions", "permission", "permissions", "passkey", "passkeys"},
    "secrets": {"secret", "secrets", "credential", "credentials", "password", "passwords", "passwd", "vault", "keychain",
                "apikey", "apikeys", "privatekey", "accesstoken", "refreshtoken"},
    "payments": {"payment", "payments", "billing", "checkout", "stripe", "paypal", "invoice", "invoices", "refund", "refunds",
                 "payout", "payouts", "subscription", "subscriptions"},
    "database migrations": {"migration", "migrations", "migrate", "alembic", "flyway"},
    "CI or deploy": {"deploy", "deployment", "deployments", "terraform", "kubernetes", "k8s", "helm", "ansible"},
}
# the whole path in small letters
_NAMES = {
    "secrets": re.compile(r"(^|/)(\.env(\.[^/]*)?|\.netrc|\.npmrc|\.pypirc|id_(rsa|ed25519|ecdsa)|[^/]+\.(pem|key|p12|pfx|jks|keystore))$"),
    "database migrations": re.compile(r"(^|/)(schema\.(prisma|rb|sql)|structure\.sql)$"),
    "CI or deploy": re.compile(
        r"(^|/)(\.github/(workflows|actions)|\.circleci|\.buildkite|\.husky)/"
        r"|(^|/)(\.gitlab-ci\.ya?ml|\.travis\.yml|\.drone\.yml|azure-pipelines\.ya?ml|bitbucket-pipelines\.yml|jenkinsfile"
        r"|cloudbuild\.ya?ml|\.pre-commit-config\.yaml|([^/]+\.)?dockerfile(\.[^/]*)?|(docker-)?compose(\.[^/]+)?\.ya?ml|procfile"
        r"|fly\.toml|vercel\.json|netlify\.toml|render\.yaml|wrangler\.(toml|jsonc?)|serverless\.ya?ml|[^/]+\.(tf|tfvars))$"),
}
_DEPENDENCIES = re.compile(
    r"(^|/)(package(-lock)?\.json|npm-shrinkwrap\.json|yarn\.lock|pnpm-(lock|workspace)\.yaml|bun\.lockb?|deno\.(jsonc?|lock)"
    r"|(requirements|constraints)([-_.][^/]*)?\.(txt|in)|requirements/[^/]+\.(txt|in)|pyproject\.toml|setup\.(py|cfg)|pipfile(\.lock)?"
    r"|(poetry|uv|pdm|mix|flake|podfile|pubspec|composer|cargo|gemfile)\.lock|environment\.ya?ml|cargo\.toml|go\.(mod|sum|work)"
    r"|gemfile|[^/]+\.gemspec|composer\.json|pom\.xml|(build|settings)\.gradle(\.kts)?|gradle\.lockfile|libs\.versions\.toml"
    r"|[^/]+\.(cs|fs|vb)proj|packages\.(config|lock\.json)|directory\.packages\.props|package\.(swift|resolved)|podfile"
    r"|cartfile(\.resolved)?|mix\.exs|pubspec\.yaml|flake\.nix|\.gitmodules)$")


@dataclass
class Change:
    path: str
    old: str       # its name before ("" when it was not renamed)
    deleted: bool
    lines: int     # added and removed


def _words(path: str) -> set[str]:
    out = set()
    for part in PurePosixPath(path).parts:
        words = [w.lower() for w in re.findall(r"[A-Z]+(?![a-z])|[A-Z]?[a-z0-9]+|\d+", part)]
        words = [w.rstrip("0123456789") or w for w in words]   # oauth2, test1
        out |= {*words, *(a + b for a, b in zip(words, words[1:]))}
    return out


def _is_test(path: str) -> bool:
    return bool(_words(path) & {"test", "tests", "conftest", "e2e"}
                or re.search(r"(^|/)(specs?|__tests__)/|[._-]spec\.\w+$", path.lower()))


def _diff(repo: str | Path, base: str, branch: str, *args: str) -> str:
    # attributes from an empty tree: a `.gitattributes` in the repo cannot make git show a text file without its lines
    empty = gitutil.run(repo, "hash-object", "-t", "tree", "/dev/null").stdout.strip()
    r = gitutil.run(repo, "diff-tree", "-r", "-z", "--no-ext-diff", "--no-textconv", *args, base, branch, "--", errors="replace",
                    env={"GIT_ATTR_SOURCE": empty} if empty else None)
    if r.returncode != 0:
        raise gitutil.GitError(f"git diff-tree {base} {branch}: {r.stderr.strip()}")
    return r.stdout


def changes(repo: str | Path, base: str, branch: str) -> list[Change]:
    """What merging `branch`, which holds `base`, changes in `base`."""
    deleted = set(_diff(repo, base, branch, "-M", "--name-only", "--diff-filter=D").split("\0"))
    fields = iter(_diff(repo, base, branch, "-M", "--numstat").split("\0"))
    out = []
    for field in fields:   # `added\tremoved\tpath`, or for a renamed file `added\tremoved\t`, the old and the new name
        if not field:
            continue
        added, removed, path = field.split("\t", 2)
        old = "" if path else next(fields)
        path = path or next(fields)
        out.append(Change(path, old, path in deleted, sum(int(n) for n in (added, removed) if n.isdigit())))
    return out


def same_change(repo: str | Path, one: tuple[str, str], two: tuple[str, str]) -> bool:
    """Do both (base, commit) pairs take the same files from the same to the same content?"""
    return _diff(repo, *one, "--raw", "--no-renames", "--no-abbrev") == _diff(repo, *two, "--raw", "--no-renames", "--no-abbrev")


def _listed(paths: list[str]) -> str:
    shown = ["".join(c if c.isprintable() else "?" for c in p)[:120] for p in paths[:3]]
    return ", ".join(shown) + (f" and {len(paths) - 3} more" if len(paths) > 3 else "")


def changed_tests(repo: str | Path, base: str, commit: str, feature: Feature) -> str:
    """The tests `base` already had that `commit` changed or deleted, in one line; "" for none. A new test is no change."""
    named = {f for c in feature.checks for f in c.params.get("fails_before") or []}
    old = _diff(repo, base, commit, "--name-only", "--no-renames", "--diff-filter=MDT").split("\0")
    return _listed([p for p in old if p and (_is_test(p) or p in named)])


def assess(repo: str | Path, base: str, branch: str, feature: Feature, replanned: bool) -> tuple[str, list[str]]:
    """("low" or "high", one plain line for each reason it is high) of merging `branch` into `base`."""
    files = changes(repo, base, branch)
    names = {c.path: [c.path, *([c.old] if c.old else [])] for c in files}   # a renamed file counts under both names
    words = {p: set().union(*map(_words, ns)) for p, ns in names.items()}
    reasons = []
    for topic, known in _WORDS.items():
        hits = [p for p, ns in names.items()
                if words[p] & known or topic in _NAMES and any(_NAMES[topic].search(n.lower()) for n in ns)]
        if hits:
            reasons.append(f"changes files about {topic}: {_listed(hits)}")
    dependencies = [p for p, ns in names.items() if any(_DEPENDENCIES.search(n.lower()) for n in ns)]
    if dependencies:
        reasons.append(f"changes dependencies: {_listed(dependencies)}")
    lines = sum(c.lines for c in files)
    if lines > MAX_LINES or len(files) > MAX_FILES:
        reasons.append("is large: " + (f"{lines} changed lines" if lines > MAX_LINES else f"{len(files)} changed files"))
    tests = [c.old or c.path for c in files if c.deleted and _is_test(c.path) or c.old and _is_test(c.old) and not _is_test(c.path)]
    if tests:
        reasons.append(f"deletes a test: {_listed(tests)}")
    if replanned:
        reasons.append("was not in the first plan: it was planned during the run")
    return ("high" if reasons else "low"), reasons


def waiting(records: list[dict]) -> dict[str, dict]:
    """The merges that wait for the user's yes now: feature id -> its `merge_waiting` record. `records`: a run's, in time order."""
    out: dict[str, dict] = {}
    for r in records:
        if r.get("event") == "merge_waiting":
            out[str(r.get("feature"))] = r
        elif r.get("event") in ("merge_answer", "merged", "feature_failed", "feature_skipped", "spawn"):
            out.pop(str(r.get("feature")), None)
    return out
