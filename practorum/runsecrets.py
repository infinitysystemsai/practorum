"""Secrets for runs (Settings -> Secrets -> For runs): values the user gives builds, QA passes or automations.

    <state>/run-secrets.json   {"secrets": [{"name": "STRIPE_TEST_KEY", "kinds": ["build", "qa", "automation"],
                                             "repos": ["/abs/repo", ...] or ["*"] for every repo}]}
    values: Keychain, service "practorum.run-secrets", account = the name (desktop/src-tauri/src/run_secrets.rs)

When a run of a kind starts in a repo, the secrets scoped to both go into the engine's environment, so the agent and
the checks can read them; they never go into a brief. A value also never goes into the run's records: ContextSpace
masks every value set here. A name that would change how programs run (PATH, DYLD_*, GIT_*, ...) is never set.
"""
from __future__ import annotations
import contextlib
import json
import os
import re
import tempfile
from pathlib import Path

from .wsl import HANDED, to_wsl

SERVICE = "practorum.run-secrets"
KINDS = ("build", "qa", "automation")


def _take() -> dict[str, str]:
    """The values a Windows app hands over (they are in the system keychain there, which nothing inside WSL can read),
    or a parent engine that has them (`given`)."""
    fd = os.environ.pop("PRACTORUM_RUN_SECRETS_FD", "")
    if fd.isdigit():
        with contextlib.suppress(OSError, ValueError), os.fdopen(int(fd), encoding="utf-8") as f:
            return json.load(f)
    return HANDED.pop("RUN_SECRETS", {})


_GIVEN = _take()
VALUES: set[str] = set()   # every value set in this process, masked in records
_NAME = re.compile(r"^[A-Z][A-Z0-9_]{0,63}$")
# also what sends the agent CLIs, gh or a package manager elsewhere (a proxy, a model URL or its headers, a config
# folder, a package index, the certificates trusted)
_RESERVED = re.compile(r"^(PATH|HOME|SHELL|USER|LOGNAME|TMPDIR|PWD|IFS|ENV|BASH_ENV|PS4|NODE_OPTIONS|"
                       r"HTTP_PROXY|HTTPS_PROXY|ALL_PROXY|NO_PROXY|ANTHROPIC_BASE_URL|OPENAI_BASE_URL|ZDOTDIR|EDITOR|VISUAL|"
                       r"PERL5OPT|PERL5LIB|RUBYOPT|RUBYLIB|JAVA_TOOL_OPTIONS|GH_HOST|GITLAB_HOST|GH_REPO|GH_CONFIG_DIR|"
                       r"ANTHROPIC_AUTH_TOKEN|ANTHROPIC_CUSTOM_HEADERS|GOPROXY|GOFLAGS|GONOSUMDB|GOSUMDB|GOINSECURE|"
                       r"NODE_EXTRA_CA_CERTS|NODE_TLS_REJECT_UNAUTHORIZED|SSL_CERT_FILE|SSL_CERT_DIR|REQUESTS_CA_BUNDLE|"
                       r"CURL_CA_BUNDLE|"
                       r"(LD_|DYLD|PYTHON|GIT_|PRACTORUM|SSH_|GPG_|CLAUDE_|CODEX_|XDG_|NPM_CONFIG_|PIP_|UV_|YARN_).*)$")   # GIT_ but not GITHUB_TOKEN


@contextlib.contextmanager
def given():
    """(environment, descriptors to pass on) for an engine this one starts, so it has the values the Windows app handed
    over: in a file with no name, never in the environment, which the kernel shows to this user's other programs."""
    if not _GIVEN:
        yield {}, ()
        return
    with tempfile.TemporaryFile("w+", encoding="utf-8") as f:
        json.dump(_GIVEN, f)
        f.flush()
        f.seek(0)
        yield {"PRACTORUM_RUN_SECRETS_FD": str(f.fileno())}, (f.fileno(),)


def valid_name(name: str) -> bool:
    """A plain environment variable name that changes nothing about how programs start. Keep in step with
    `valid_name` in desktop/src-tauri/src/run_secrets.rs."""
    return bool(_NAME.match(name)) and not _RESERVED.match(name)


def _entries() -> list[dict]:
    p = Path(os.environ.get("PRACTORUM_STATE") or Path.home() / ".practorum") / "run-secrets.json"
    try:
        got = json.loads(p.read_text()).get("secrets")
    except (OSError, ValueError, AttributeError):
        return []
    return [e for e in got if isinstance(e, dict)] if isinstance(got, list) else []


def _real(p) -> str:
    return os.path.realpath(str(p))


def env_for(kind: str, repo, get=None) -> dict[str, str]:
    """The secrets for a run of `kind` in `repo`: {name: value}. `get(name)` reads a value (the Keychain)."""
    if kind not in KINDS:
        return {}
    if get is None:
        from .connectors import keychain_get
        get = lambda name: _GIVEN.get(name) or keychain_get(name, SERVICE)   # noqa: E731
    out = {}
    for e in _entries():
        name, kinds, repos = str(e.get("name") or ""), e.get("kinds") or [], e.get("repos") or []
        if not valid_name(name) or kind not in kinds or not isinstance(repos, list):
            continue
        if "*" not in repos and _real(repo) not in {_real(p) for p in (to_wsl(r) for r in repos if isinstance(r, str)) if os.path.isabs(p)}:
            continue
        value = get(name)
        if value:
            out[name] = value
    return out


def apply(kind: str, repo, get=None) -> None:
    """Put this run's secrets into the environment of this process and of everything it starts."""
    got = env_for(kind, repo, get)
    VALUES.update(v for v in got.values() if len(v) >= 4)   # a shorter value would mask ordinary words
    os.environ.update(got)


def mask(text: str) -> str:
    """`text` (a JSON line or plain text) with every run secret value taken out, as written or JSON-escaped."""
    for v in sorted(VALUES, key=len, reverse=True):
        for form in dict.fromkeys((v, json.dumps(v)[1:-1], json.dumps(v, ensure_ascii=False)[1:-1])):
            text = text.replace(form, "[redacted]")
    return text
