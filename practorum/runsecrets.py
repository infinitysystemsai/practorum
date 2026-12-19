"""Secrets for runs (Settings -> Secrets -> For runs): values the user gives builds, QA passes or automations.

    <state>/run-secrets.json   {"secrets": [{"name": "STRIPE_TEST_KEY", "kinds": ["build", "qa", "automation"],
                                             "repos": ["/abs/repo", ...] or ["*"] for every repo}]}
    values: Keychain, service "practorum.run-secrets", account = the name (desktop/src-tauri/src/run_secrets.rs)

An entry with `"hidden": {"hosts": ["api.example.com"], "header": "Authorization"}` is hidden from the agent: its value is
in a store of its own (connectors.hidden_get), and the run's sandboxed commands get a placeholder, for which the engine
puts the value in on the way to those hosts (gateway.py). Where that cannot be done the run goes without the secret and
says why; the value is never given instead.

When a run of a kind starts in a repo, the secrets scoped to both go into the engine's environment, so the agent and
the checks can read them; they never go into a brief. A value also never goes into the run's records: ContextSpace
masks every value set here. A name that would change how programs run (PATH, DYLD_*, GIT_*, ...) is never set.
"""
from __future__ import annotations
import contextlib
import json
import os
import re
import sys
import tempfile
from pathlib import Path

from . import gateway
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
HIDING: list[str] = []     # the secrets of this run that are hidden from its agent, also when they could not be given
LEFT_OUT: list[str] = []   # why one of them was not given, for the run's records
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


def any_hidden() -> bool:
    """Whether this computer keeps a secret hidden from the agent, for this run or another."""
    return any("hidden" in e for e in _entries())


def _real(p) -> str:
    return os.path.realpath(str(p))


def _scoped(kind: str, repo) -> list[dict]:
    """The entries for a run of `kind` in `repo`."""
    out = []
    for e in _entries() if kind in KINDS else []:
        name, kinds, repos = str(e.get("name") or ""), e.get("kinds") or [], e.get("repos") or []
        if not valid_name(name) or kind not in kinds or not isinstance(repos, list):
            continue
        if "*" not in repos and _real(repo) not in {_real(p) for p in (to_wsl(r) for r in repos if isinstance(r, str)) if os.path.isabs(p)}:
            continue
        out.append(e)
    return out


def env_for(kind: str, repo, get=None) -> dict[str, str]:
    """The secrets for a run of `kind` in `repo` that are not hidden: {name: value}. `get(name)` reads a value (the Keychain)."""
    if get is None:
        from .connectors import keychain_get
        get = lambda name: _GIVEN.get(name) or keychain_get(name, SERVICE)   # noqa: E731
    return {e["name"]: v for e in _scoped(kind, repo) if "hidden" not in e and (v := get(e["name"]))}


def _places(hidden) -> tuple[list[str], str]:
    """(hosts, header) of a hidden entry; ValueError when one is not valid. Keep in step with `hidden` in run_secrets.rs."""
    from .sandbox import host_port
    h = hidden if isinstance(hidden, dict) else {}
    hosts, header = h.get("hosts"), h.get("header") or "Authorization"
    if not isinstance(hosts, list) or not hosts or not all(isinstance(x, str) and "/" not in x for x in hosts):
        raise ValueError("it names no host")
    hosts = [host_port(x) for x in hosts]
    for x in hosts:
        if x.rsplit(":", 1)[0] == "localhost" or x.startswith("127."):
            raise ValueError(f"{x} is on this computer, where no proxy is used")
    if not isinstance(header, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", header) or header.lower() in _HEADERS:
        raise ValueError(f"{header!r} is not a header for a key")
    return hosts, header


# headers the proxy reads, sets or drops itself (gateway.request_head)
_HEADERS = {"host", "connection", "keep-alive", "proxy-connection", "proxy-authorization", "upgrade", "http2-settings", "te",
            "accept-encoding", "content-length", "transfer-encoding", "range", "if-range", "expect"}


def _hide(kind: str, repo, get=None) -> None:
    if get is None:
        from .connectors import hidden_get
        get = lambda name: _GIVEN.get(name) or hidden_get(name)   # noqa: E731
    from .sandbox import session_bus
    found, started = {}, dict(os.environ)
    for e in _scoped(kind, repo):
        if "hidden" not in e:
            continue
        name = e["name"]
        HIDING.append(name)
        os.environ.pop(name, None)   # the user's own shell may have another: nothing this engine starts gets it from there
        try:
            places = _places(e["hidden"])
            value = get(name)
            if not value:
                raise ValueError("its value could not be read (save it again in Settings, Secrets)")
            VALUES.add(value)
            if not gateway.shaped(value):
                raise ValueError("it is too short to hide, or is not one plain word")
            at = [n for n, v in started.items() if value in v]
            for n in at:
                os.environ.pop(n, None)
            if at:   # the system shows a program's start environment to the user's other programs, also in the sandbox
                raise ValueError(f"the variable {at[0]} of your own environment has the same value, where the agent could read it. "
                                 "Take it out there (your shell's start files) and open Practorum again")
            if sys.platform.startswith("linux") and session_bus()[1]:
                raise ValueError("the bus of your desktop session has an address the sandbox cannot close, and over it the agent "
                                 "could read your keyring")
            found[name] = (value, *places)
        except ValueError as why:
            LEFT_OUT.append(f"{name} is hidden from the agent and was not given to this run: {why}")
    if found:
        try:
            gateway.hide(found)
        except ValueError as why:
            LEFT_OUT.extend(f"{n} is hidden from the agent and was not given to this run: {why}" for n in found)


def apply(kind: str, repo, get=None, get_hidden=None) -> None:
    """Put this run's secrets into the environment of this process and of everything it starts; the hidden ones stay in
    this process (gateway.hide)."""
    got = env_for(kind, repo, get)
    VALUES.update(v for v in got.values() if len(v) >= 4)   # a shorter value would mask ordinary words
    os.environ.update(got)
    _hide(kind, repo, get_hidden)


def tell(record, boxed: bool) -> None:
    """Say in the run's records (`record(event)`) which hidden secrets it goes without, and later which tool refused one.
    `boxed`: its commands run in the sandbox, without which no placeholder is given."""
    for text in LEFT_OUT + ([] if boxed or not gateway.opening else [
            f"{n} is hidden from the agent and was not given to this run: there is no sandbox to hide it behind"
            for n in gateway.opening.placeholders]):
        record({"event": "warning", "text": text})
    if gateway.opening:
        gateway.opening.tell = record


def hint(codex: bool = False) -> str:
    """What an agent whose commands get placeholders is told about them; "" with none."""
    o = gateway.opening
    if not o:
        return ""
    at = {n: ", ".join(h.removesuffix(":443") for h, keys in o.hosts.items() if n in keys) for n in o.placeholders}
    if codex:
        return ("\nThese variables are set for the checks, the setup and the services, but not for the commands you run: "
                + ", ".join(at) + ". Do not ask for them and do not write code that works without them.\n")
    return ("\nThese variables hold placeholders, not the real keys. Use them as they are: the real key is put in on the way to the host. "
            + "; ".join(f"{n}: {h}" for n, h in at.items()) + ". A certificate error there means that the tool cannot be used with a "
            "hidden key. Do not work around it and do not turn certificate checks off: use another tool, or say so.\n")


def mask(text: str) -> str:
    """`text` (a JSON line or plain text) with every run secret value taken out, as written or JSON-escaped."""
    for v in sorted(VALUES, key=len, reverse=True):
        for form in dict.fromkeys((v, json.dumps(v)[1:-1], json.dumps(v, ensure_ascii=False)[1:-1])):
            text = text.replace(form, "[redacted]")
    return text
