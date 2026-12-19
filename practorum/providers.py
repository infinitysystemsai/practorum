"""Model sources (Settings -> Model sources): other model endpoints the agent CLIs can use.

The app gives an engine its providers, keys included, on an inherited pipe whose descriptor PRACTORUM_PROVIDERS_FD
names (desktop/src-tauri/src/lib.rs `pass_providers`), never in the environment, where `ps` and the start
environment the kernel keeps for this process would show them; PRACTORUM_PROVIDERS (the same JSON in the environment)
is still read for a command line start:
    {"<id>": {"kind": "openai" | "openrouter" | "ollama" | "anthropic", "name": "...", "base_url": "...", "key": "..."},
     "@claude_token": "<CLAUDE_CODE_OAUTH_TOKEN of the user's own environment, from a parent engine only>"}
Both are taken when this module is imported (practorum.cli imports it first): the pipe is read and closed, the
variables leave this process's environment, so no command the engine runs (checks, setup, git, gh) inherits a key. A model "@<id>/<model>" runs on provider <id>;
`cli_config` gives the agent CLI what it needs, the key only in that child's environment, never on its argv:

- codex, openai / openrouter: `-c model_provider=...` and `model_providers.practorum.{name,base_url,wire_api,env_key}`;
  the key in PRACTORUM_PROVIDER_KEY (the caller hides it from the agent's shell with shell_environment_policy.exclude).
- codex, ollama: `--oss --local-provider ollama`, with CODEX_OSS_BASE_URL=<base_url>/v1.
- codex, azure: as openai, plus `query_params={"api-version"=<api_version>}`.
- claude, bedrock: CLAUDE_CODE_USE_BEDROCK=1 with AWS_REGION (and AWS_PROFILE); vertex: CLAUDE_CODE_USE_VERTEX=1 with
  CLOUD_ML_REGION and ANTHROPIC_VERTEX_PROJECT_ID. Their sign-in is the cloud's own (AWS or gcloud), never a key here.
- claude, anthropic: ANTHROPIC_BASE_URL and ANTHROPIC_AUTH_TOKEN (sent as a Bearer token), or ANTHROPIC_API_KEY with
  "auth": "x-api-key" (sent as X-Api-Key); never empty, so the CLI's own sign-in is not sent there, and the other one
  of the user's own is dropped (None = remove from the env). The CLI's model aliases named in "slots" (all three
  unless set) point at the chosen model.
- "key_source": "keychain" (the key the app gives, the default), "env:NAME" (read from this process's environment at
  the call, else the login shell's value the app gives as "key"; not set is an error), "helper:<command>" (no shell; its one line of output is the key) or "none". A helper
  runs here once at each call, so a broken one stops it, and then the CLI runs it itself and again every
  HELPER_REFRESH_MS (claude: apiKeyHelper in --settings; codex: model_providers.<id>.auth), so a long build gets a
  fresh key; no key sits in the CLI's environment, though its agent can still run the helper itself. A claude call the build sandbox wraps is the
  exception: there the helper would lack the network, the keychain and its cache, so the engine runs it at that call.
  The claude CLI passes its environment on to the commands its agent runs, so those can read this token: a key
  given to that CLI is readable by its agent (docs/settings.md, Model sources). Codex hides it (see above).
"""
from __future__ import annotations
import json
import os
import re
import shlex
import subprocess
import threading
import time

from . import runsecrets
from .wsl import HANDED

KEY_VAR = "PRACTORUM_PROVIDER_KEY"
HELPER_REFRESH_MS = 300_000
_CODEX_KINDS = ("openai", "openrouter", "ollama", "azure")
_CLOUD = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$")   # a region, profile, project or API version


def _take() -> dict:
    if "PROVIDERS" in HANDED:   # from a Windows app
        return HANDED.pop("PROVIDERS")
    raw = os.environ.pop("PRACTORUM_PROVIDERS", "")
    fd = os.environ.pop("PRACTORUM_PROVIDERS_FD", "")
    if fd.isdigit():
        try:
            with os.fdopen(int(fd), encoding="utf-8") as f:
                raw = f.readline()   # one line: a write end some other process holds never keeps this waiting
        except (OSError, ValueError):
            raw = ""
    try:
        got = json.loads(raw) if raw else {}
    except ValueError:
        return {}
    return got if isinstance(got, dict) else {}


PROVIDERS: dict = _take()
TOKEN_VAR = "CLAUDE_CODE_OAUTH_TOKEN"   # where the claude CLI takes a long-lived sign-in token from (`claude setup-token`)
# A Claude sign-in token the user set for Claude Code in their own environment: taken out of this process's
# environment (so no check, service or model source's CLI gets it) and given back only to each claude CLI child, which
# then needs no Keychain (practorum/engine/cli_agent.py, practorum/sandbox.py `signin`). A child run gets it on the same
# pipe under a key no source id can have (practorum/cli.py). The app itself never keeps or sends one.
_inherited = os.environ.pop(TOKEN_VAR, "")
CLAUDE_TOKEN: str | None = PROVIDERS.pop("@claude_token", None)
if CLAUDE_TOKEN is None:
    CLAUDE_TOKEN = _inherited or None
elif not isinstance(CLAUDE_TOKEN, str):
    CLAUDE_TOKEN = ""
if CLAUDE_TOKEN and len(CLAUDE_TOKEN) >= 4:
    runsecrets.VALUES.add(CLAUDE_TOKEN)   # an agent that prints its environment writes it into no record


_SLOTS = ("opus", "sonnet", "haiku")
_ENV_NAME = re.compile(r"^[A-Za-z_][A-Za-z0-9_]{0,127}$")


def _key(pid: str, p: dict) -> str:
    """The key of a source, by its key_source, masked in this process's records from now on; ValueError for one that
    cannot give a key."""
    key = _source_key(pid, p)
    if len(key) >= 4:
        runsecrets.VALUES.add(key)
    return key


def _source_key(pid: str, p: dict) -> str:
    src = str(p.get("key_source") or "keychain")
    if src in ("keychain", "none"):
        return (p.get("key") or "") if src == "keychain" else ""
    kind, _, arg = src.partition(":")
    if kind == "env" and _ENV_NAME.match(arg) and not arg.startswith("PRACTORUM_"):
        # an app started from the Dock has no shell variables: it gives the login shell's value as "key"
        if not (os.environ.get(arg) or p.get("key")):
            raise ValueError(f"model source {pid!r} reads its key from ${arg}, which is not set where the app runs")
        return os.environ.get(arg) or str(p["key"])
    # a helper runs here, at each call, without a shell (so no shell syntax): a failed or empty one stops the call
    # rather than leave the CLI to fall back to its own sign-in
    if kind == "helper" and (argv := _helper(pid, p)):
        try:
            r = subprocess.run(argv, capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL)
        except (OSError, ValueError, subprocess.TimeoutExpired) as e:
            raise ValueError(f"model source {pid!r}: its key helper did not run: {e}") from None
        key = r.stdout.strip()
        if r.returncode != 0 or not key or "\n" in key:
            raise ValueError(f"model source {pid!r}: its key helper exited {r.returncode} without one line of key")
        return key
    raise ValueError(f"model source {pid!r}: its key source {src!r} is not valid")


MASK_EVERY = 60.0   # seconds between the engine's own runs of a helper the CLI runs itself
_masking: set[str] = set()


def _keep_masking(pid: str, p: dict) -> None:
    """The CLI runs this source's helper itself, again every HELPER_REFRESH_MS, so a fresh key never passes through
    here: run it here too, now and then, so a fresh key is masked in records as well (shortcut: a helper that gives a
    new key at each run, with no cache, gives the CLI one this never sees; mask by pattern if that shows up)."""
    if pid in _masking:
        return
    _masking.add(pid)

    def loop():
        time.sleep(MASK_EVERY)
        while PROVIDERS.get(pid) is p:   # until the source is no longer this one
            try:
                _key(pid, p)
            except ValueError:
                pass   # the CLI's own run reports a broken helper
            time.sleep(MASK_EVERY)
        _masking.discard(pid)
    threading.Thread(target=loop, daemon=True, name=f"mask-{pid}").start()


def _helper(pid: str, p: dict) -> list[str] | None:
    """A helper key source's argv (no shell syntax, at most 500 characters); None for another key source."""
    kind, _, arg = str(p.get("key_source") or "").partition(":")
    if kind != "helper":
        return None
    if not arg.strip() or len(arg) > 500 or any(c in arg for c in "$`|;&<>\n\r"):
        raise ValueError(f"model source {pid!r}: its key source {p.get('key_source')!r} is not valid")
    try:
        return shlex.split(arg) or None
    except ValueError:
        raise ValueError(f"model source {pid!r}: its key helper is not a command") from None


def cli_config(backend: str, model: str | None, helper_in_cli: bool = True) -> tuple[str | None, list[str], dict[str, str | None]]:
    """(model for the CLI, extra argv, extra env) for one engine. A plain model passes through unchanged.
    `helper_in_cli=False`: the claude CLI will run in the build sandbox, where a key helper lacks the network, the
    keychain or its token cache; its key, run here, goes in the CLI's environment as a stored key does.

    Raises ValueError for a provider that is not set up or does not fit the engine.
    """
    if not model or not model.startswith("@"):
        return model, [], {}
    pid, _, name = model[1:].partition("/")
    p = PROVIDERS.get(pid)
    if not isinstance(p, dict) or not name:
        raise ValueError(f"model source {pid!r} is not set up on this Mac (Settings -> Model sources)")
    kind, base = p.get("kind"), str(p.get("base_url") or "").rstrip("/")
    key = _key(pid, p) if kind not in ("bedrock", "vertex") else ""
    def field(k: str, required: bool = True) -> str:
        v = str(p.get(k) or "")
        if (v or required) and not _CLOUD.match(v):
            raise ValueError(f"model source {pid!r}: its {k.replace('_', ' ')} {v!r} is not valid")
        return v
    if backend == "claude-code" and kind in ("bedrock", "vertex"):
        env = {"ANTHROPIC_AUTH_TOKEN": None, "ANTHROPIC_API_KEY": None, "ANTHROPIC_BASE_URL": None,
               **{f"ANTHROPIC_DEFAULT_{x.upper()}_MODEL": name for x in _SLOTS}}
        if kind == "bedrock":
            profile = field("profile", required=False)
            return name, [], {**env, "CLAUDE_CODE_USE_BEDROCK": "1", "CLAUDE_CODE_USE_VERTEX": None, "AWS_REGION": field("region"),
                              **({"AWS_PROFILE": profile} if profile else {})}
        return name, [], {**env, "CLAUDE_CODE_USE_VERTEX": "1", "CLAUDE_CODE_USE_BEDROCK": None, "CLOUD_ML_REGION": field("region"),
                          "ANTHROPIC_VERTEX_PROJECT_ID": field("project")}
    if backend == "codex" and kind in _CODEX_KINDS:
        if kind == "ollama":
            return name, ["--oss", "--local-provider", "ollama"], {"CODEX_OSS_BASE_URL": f"{base}/v1"}
        pre = "model_providers.practorum"
        argv = ["-c", 'model_provider="practorum"', "-c", f"{pre}.name={json.dumps(str(p.get('name') or pid))}",
                "-c", f"{pre}.base_url={json.dumps(base)}", "-c", f'{pre}.wire_api="responses"']
        if kind == "azure":
            argv += ["-c", f'{pre}.query_params={{"api-version"={json.dumps(field("api_version"))}}}']
        if not key:
            return name, argv, {}
        if helper := _helper(pid, p):   # Codex runs it again itself (a bearer token), so a long build gets a fresh key
            _keep_masking(pid, p)
            cmd, args = helper[0], ",".join(json.dumps(a) for a in helper[1:])
            return name, argv + ["-c", f"{pre}.auth={{command={json.dumps(cmd)},args=[{args}],refresh_interval_ms={HELPER_REFRESH_MS},timeout_ms=30000}}"], {}
        return name, argv + ["-c", f'{pre}.env_key="{KEY_VAR}"'], {KEY_VAR: key}
    if backend == "claude-code" and kind == "anthropic":
        slots = p.get("slots") or list(_SLOTS)
        if not isinstance(slots, list) or not slots or any(x not in _SLOTS for x in slots):
            raise ValueError(f"model source {pid!r}: slots must name opus, sonnet or haiku")
        env = {"ANTHROPIC_BASE_URL": base, **{f"ANTHROPIC_DEFAULT_{x.upper()}_MODEL": name for x in slots}}
        if helper_in_cli and (helper := _helper(pid, p)):   # the CLI runs it in its shell: the same argv, each word quoted
            _keep_masking(pid, p)
            return name, ["--settings", json.dumps({"apiKeyHelper": " ".join(shlex.quote(a) for a in helper)})], {
                **env, "ANTHROPIC_AUTH_TOKEN": None, "ANTHROPIC_API_KEY": None, "CLAUDE_CODE_API_KEY_HELPER_TTL_MS": str(HELPER_REFRESH_MS)}
        # always a key of its own: without one the CLI would send its own sign-in to this endpoint
        if p.get("auth") == "x-api-key":
            return name, [], {**env, "ANTHROPIC_API_KEY": key or "none", "ANTHROPIC_AUTH_TOKEN": None}
        return name, [], {**env, "ANTHROPIC_AUTH_TOKEN": key or "none", "ANTHROPIC_API_KEY": None}
    engine = "claude" if backend == "claude-code" else backend
    raise ValueError(f"model source {pid!r} ({kind}) does not work with the {engine} engine")
