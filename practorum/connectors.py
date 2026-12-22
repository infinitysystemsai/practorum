"""The connectors file -> the config an agent CLI reads, with secrets from the macOS Keychain (on Linux the Secret
Service, through `secret-tool`, with attributes `service` and `account`, as the app's keychain.rs saves them).

Automations run without the app, so they resolve the file here. The rules are the app's
(desktop/src-tauri/src/connectors.rs): `{"keychain": true}` values come from the Keychain item
with service "practorum.connectors" and account "<server>/<KEY>"; disabled servers are left out;
`"oauth": true` adds `Authorization: Bearer <access token>` from the sign-in items (keychain.rs),
renewing the token first when it expires within 2 minutes (connectors/oauth.rs).

That file is for one engine and goes into a folder that no sandboxed command may read. The engine makes the agent CLI's file
from it, without the keys of the remote servers, and deletes it (`hide_keys`): the agent CLI gets an address on this computer and placeholders (practorum/gateway.py). A local server's
keys stay: the CLI starts that program with them in its environment.
"""
from __future__ import annotations
import atexit
import contextlib
import fcntl
import json
import re
import os
import stat
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Callable

from . import gateway

SERVICE = "practorum.connectors"
HIDDEN_SERVICE = "practorum.hidden-secrets"   # its own, so that an app from before it finds no value to give away
EARLY = 120   # renew a token that expires within this many seconds
LOOK = 60.0   # how often an engine looks whether a sign-in it uses needs that
RENEWAL_LOCK = "oauth.lock"   # beside connectors.json, as the app's (connectors/oauth.rs)


def _secret_tool(args: list[str], stdin: str = "") -> subprocess.CompletedProcess | None:
    try:
        return subprocess.run(["secret-tool", *args], input=stdin, capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired):
        return None


def keychain_get(account: str, service: str = SERVICE, file: str = "") -> str | None:
    """A Keychain secret, or None. `-g` prints `"text"`, or `0x<HEX>  "..."` for other bytes. `file`: a keychain file of
    our own in place of the user's keychains (macOS)."""
    if sys.platform.startswith("linux"):
        r = _secret_tool(["lookup", "service", service, "account", account])
        return r.stdout if r is not None and r.returncode == 0 else None
    try:
        r = subprocess.run(["security", "find-generic-password", "-s", service, "-a", account, "-g", *([file] if file else [])],
                           capture_output=True, text=True, timeout=20, stdin=subprocess.DEVNULL)
    except (OSError, subprocess.TimeoutExpired):
        return None
    for line in r.stderr.splitlines() if r.returncode == 0 else []:
        if line.startswith("password: "):
            rest = line[len("password: "):]
            if rest.startswith("0x"):
                return bytes.fromhex(rest[2:].split()[0]).decode("utf-8", "replace")
            return rest[1:-1] if len(rest) >= 2 and rest[0] == rest[-1] == '"' else rest
    return None


def _quoted(v: str) -> str:   # for a line of `security -i`
    return '"' + v.replace("\\", "\\\\").replace('"', '\\"') + '"'


def hidden_dir() -> Path:
    """What no sandboxed command may read, of this run or another: the keychain file of the hidden run secrets (macOS), and a
    connectors file between the app and the engine it is for."""
    return _state() / "hidden"


def hidden_get(name: str, password: Callable[[str, str], str | None] = keychain_get) -> str | None:
    """The value of a run secret that is hidden from the agent, or None (desktop/src-tauri/src/keychain.rs saves it). On
    macOS it is in a keychain file of its own, whose random password is in the login keychain: an agent that uses its own
    sign-in may read the password, but not the file."""
    if sys.platform != "darwin":
        return keychain_get(name, HIDDEN_SERVICE)
    file = os.path.join(os.path.realpath(hidden_dir()), "keys.keychain-db")
    pw = password(file, HIDDEN_SERVICE) if os.path.isfile(file) else None
    if not pw or len(pw) + len(file) > 2000 or re.search(r"[\r\n]", pw + file):
        return None
    try:   # a read of a keychain that is still locked would open a password window, so only after this one went well
        r = subprocess.run(["security", "-i"], input=f"unlock-keychain -p {_quoted(pw)} {_quoted(file)}\n",
                           capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return keychain_get(name, HIDDEN_SERVICE, file) if r.returncode == 0 and not r.stderr.strip() else None


def keychain_put(account: str, secret: str | None) -> None:
    """Save a Keychain secret (None deletes it). Like the app, the secret goes to `security -i` on stdin."""
    if sys.platform.startswith("linux"):   # the secret goes on stdin here too, never on the command line
        _secret_tool(["clear", "service", SERVICE, "account", account] if secret is None else
                     ["store", f"--label={SERVICE}", "service", SERVICE, "account", account], secret or "")
        return
    if secret is None:
        args, line = ["security", "delete-generic-password", "-s", SERVICE, "-a", account], None
    else:
        line = f"add-generic-password -U -s {_quoted(SERVICE)} -a {_quoted(account)} -w {_quoted(secret)}\n"
        if "\n" in secret or "\r" in secret or len(line.encode()) > 4096:   # one command per line, at most 4096 bytes
            return
        args = ["security", "-i"]
    try:
        subprocess.run(args, input=line or "", capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired):
        pass


def _token_endpoint_ok(url: str) -> bool:
    # https only; plain http to 127.0.0.1 never leaves this Mac (the tests use it)
    return url.startswith("https://") or url.startswith("http://127.0.0.1:")


@contextlib.contextmanager
def _renewing(lock: Path | None):
    """One renewal at a time across processes (the app takes the same file lock, connectors/oauth.rs): a refresh token
    can be single-use, and two automations, or the app and a closed-app run, may renew one sign-in at once."""
    if lock is None:
        yield
        return
    lock.parent.mkdir(parents=True, exist_ok=True)
    with open(lock, "a") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        yield


def access_token(name: str, get: Callable[[str], str | None] = keychain_get,
                 put: Callable[[str, str | None], None] = keychain_put, lock: Path | None = None) -> str | None:
    """A signed-in server's access token, renewed first when it expires within 2 minutes, holding `lock` (the
    renewal lock file) meanwhile. None means: sign in again in the app. A refused renewal deletes the refresh token,
    as the app does, unless another process renewed it meanwhile."""
    with _renewing(lock):
        return _access_token(name, get, put)


def _access_token(name: str, get: Callable[[str], str | None], put: Callable[[str, str | None], None]) -> str | None:
    try:
        details = json.loads(get(f"{name}/oauth") or "")
    except ValueError:
        return None
    if not isinstance(details, dict):
        return None
    exp = details.get("expires_at")
    expiring = isinstance(exp, (int, float)) and exp <= time.time() + EARLY
    token = get(f"{name}/oauth/access_token")
    if token and not expiring:
        return token
    refresh, endpoint = get(f"{name}/oauth/refresh_token"), str(details.get("token_endpoint") or "")
    if not refresh or not _token_endpoint_ok(endpoint):
        return None
    body = urllib.parse.urlencode({"grant_type": "refresh_token", "refresh_token": refresh,
                                   "client_id": details.get("client_id") or "", "resource": details.get("resource") or ""})
    req = urllib.request.Request(endpoint, data=body.encode(), method="POST",
                                 headers={"Content-Type": "application/x-www-form-urlencoded", "Accept": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            reply = json.loads(r.read(1 << 20))
    except urllib.error.HTTPError as e:
        if e.code in (400, 401):
            if get(f"{name}/oauth/refresh_token") != refresh:   # renewed meanwhile by a process without the lock
                return get(f"{name}/oauth/access_token")
            put(f"{name}/oauth/refresh_token", None)
        return None
    except (OSError, ValueError):
        return None
    access = reply.get("access_token") if isinstance(reply, dict) else None
    if not isinstance(access, str) or not access:
        return None
    life = reply.get("expires_in")
    try:
        details["expires_at"] = int(time.time()) + int(life) if life is not None else None
    except (TypeError, ValueError):
        details["expires_at"] = None
    put(f"{name}/oauth/access_token", access)
    if isinstance(reply.get("refresh_token"), str) and reply["refresh_token"]:
        put(f"{name}/oauth/refresh_token", reply["refresh_token"])
    put(f"{name}/oauth", json.dumps(details))
    return access


# the per-tool lists the app keeps per server (connectors.rs): never part of the config an agent CLI reads
TOOL_LISTS = ("disabled_tools", "approved_tools", "pending_tools")
_TOOL = re.compile(r"^[A-Za-z0-9_.-]{1,128}$")


def _tool_list(key: str, path: Path | None) -> dict[str, list[str]]:
    p = Path(path) if path else _state() / "connectors.json"
    try:
        servers = json.loads(p.read_text()).get("mcpServers") or {}
    except (OSError, ValueError, AttributeError):
        return {}
    out = {}
    for name, s in servers.items():
        tools = s.get(key) if isinstance(s, dict) else None
        if tools is None:
            continue
        if not isinstance(tools, list) or not all(isinstance(t, str) and _TOOL.match(t) for t in tools):
            raise ValueError(f"{p}: the {key.replace('_', ' ')} of {name} are not a list of tool names")
        out[name] = tools
    return out


def disabled_tools(path: Path | None = None) -> dict[str, list[str]]:
    """{server: [tool, ...]} the user turned off, from the app's connectors file (no secrets in it). A list that is
    not valid is refused (ValueError): skipping it would hand every tool to the agent."""
    return {k: v for k, v in _tool_list("disabled_tools", path).items() if v}


def approved_tools(path: Path | None = None) -> dict[str, list[str]]:
    """{server: [tool, ...]} the user has seen (the connector review), for a server that was reviewed at all. Only
    Codex is held to it (enabled_tools): Claude Code can deny named tools but cannot allow only some of a server's."""
    return _tool_list("approved_tools", path)


def _for_url(details: str | None, url: str) -> bool:
    """Whether a sign-in's stored resource is the server at `url`: the same origin, and `url` under its path (as
    `for_url` in desktop/src-tauri/src/connectors/oauth.rs), so a token never goes to a host the address was edited to."""
    def parts(u: str):
        p = urllib.parse.urlsplit(u)
        if p.scheme not in ("http", "https") or not p.hostname:
            raise ValueError(u)
        return (p.scheme, p.hostname, p.port or (443 if p.scheme == "https" else 80)), p.path or "/"
    try:
        resource = json.loads(details or "").get("resource")
        (uo, up), (ro, rp) = parts(url), parts(str(resource or ""))
    except (ValueError, AttributeError):
        return False
    return uo == ro and up.startswith(rp.rstrip("/"))


def resolve(cfg: dict, get: Callable[[str], str | None] = keychain_get,
            put: Callable[[str, str | None], None] = keychain_put, lock: Path | None = None) -> dict:
    """The enabled servers with their secrets filled in. A secret that is not found is left out;
    a signed-in server whose sign-in cannot be renewed is left out, and `left_out` says why (hide_keys)."""
    out, left_out = {}, []
    for name, s in (cfg.get("mcpServers") or {}).items():
        if not isinstance(s, dict) or s.get("disabled") is True:
            continue
        s = {k: v for k, v in s.items() if k not in ("disabled", "oauth", *TOOL_LISTS)}
        for field in ("env", "headers"):
            if isinstance(s.get(field), dict):
                filled = {}
                for k, v in s[field].items():
                    v = get(f"{name}/{k}") if isinstance(v, dict) and v.get("keychain") is True else v
                    if isinstance(v, str):
                        filled[k] = v
                s[field] = filled
        if cfg["mcpServers"][name].get("oauth") is True:
            signed, token, why = get(f"{name}/oauth"), None, "its sign-in is not in the Keychain, or the Keychain is locked"
            if signed and not _for_url(signed, str(s.get("url") or "")):   # its address was edited since
                why = "its address changed since the sign-in; sign in again in the app"
            elif signed and not (token := access_token(name, get, put, lock)):   # a refused renewal took the refresh token
                why = ("could not renew the sign-in; the next run tries again" if get(f"{name}/oauth/refresh_token")
                       else "sign in again in the app")
            if not token:
                left_out.append(f"The connector {name} was left out: {why}.")
                print(left_out[-1], file=sys.stderr)
                continue
            s.setdefault("headers", {})["Authorization"] = f"Bearer {token}"
        out[name] = s
    return {"mcpServers": out, **({"left_out": left_out} if left_out else {})}


def private_dir(d: Path) -> Path:
    """`d`, made a 0700 folder; OSError when it is a link or another user's: the files there hold secrets in clear."""
    d.mkdir(mode=0o700, parents=True, exist_ok=True)
    st = os.lstat(d)
    if not stat.S_ISDIR(st.st_mode) or st.st_uid != os.getuid():
        raise OSError(f"{d} is not a folder of this user's own")
    os.chmod(d, 0o700)
    return d


def private_file(cfg: dict, d: Path) -> Path:
    """`cfg`, which may hold secrets, in a new 0600 file of the private folder `d`. The caller deletes it; one that
    was left goes after 3 days (connectors.rs write_temp, hide_keys)."""
    fd, name = tempfile.mkstemp(prefix="mcp-", suffix=".json", dir=private_dir(d))   # 0600
    with os.fdopen(fd, "w") as f:
        json.dump(cfg, f)
    return Path(name)


def resolved_file(path: Path, get: Callable[[str], str | None] = keychain_get) -> Path | None:
    """Write the resolved config to a new 0600 file (the caller deletes it), or None if nothing is enabled. It goes in
    `hidden` beside the connectors file, as the app's own does (connectors.rs)."""
    try:
        cfg = json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return None
    resolved = resolve(cfg, get, lock=Path(path).with_name(RENEWAL_LOCK))
    if not resolved["mcpServers"] and not resolved.get("left_out"):
        return None
    try:
        return private_file(resolved, Path(path).parent / "hidden")
    except OSError as e:
        print(f"connectors not passed on: {e}", file=sys.stderr)
        return None


def _state() -> Path:
    return Path(os.environ.get("PRACTORUM_STATE") or Path.home() / ".practorum")


def _is_setting(name: str, header: str, value: str) -> bool:
    """Whether the app keeps this header value as plain text (a mode, a region), not as a key in the Keychain."""
    try:
        return json.loads((_state() / "connectors.json").read_text())["mcpServers"][name]["headers"][header] == value
    except (OSError, ValueError, KeyError, TypeError):
        return False   # nothing says so: it is a key


def _signed_in(name: str, url: str, given: str) -> str:
    """The access token of the server the user signed in to, renewed when needed; `given` when this is not it any more."""
    try:
        s = json.loads((_state() / "connectors.json").read_text())["mcpServers"][name]
        same = s.get("oauth") is True and s.get("url") == url and _for_url(keychain_get(f"{name}/oauth"), url)
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        same = False
    return (access_token(name, lock=_state() / RENEWAL_LOCK) if same else None) or given


_made: dict[str, str] = {}   # a file this process was given -> the one it made from it
_taking = threading.Lock()
LEFT_OUT: list[str] = []   # why an enabled connector is not in the file this process was given, for its chat or run


def hide_keys(path) -> str:
    """The connectors file for the agent CLI in place of the resolved one at `path`, which is deleted: in it each remote server
    has a local address and placeholders for its header values. Only for the app's own files, which are for one engine; a
    file the user names stays as it is. Once per file: this process's engines share it. The new one is in `<state>/mcp`: not
    the temp folder, which a sandboxed build may write, while the judge reads it outside the sandbox."""
    p, ours = os.path.realpath(path), _state() / "mcp"
    if os.path.dirname(p) not in (os.path.realpath(hidden_dir()), os.path.realpath(ours)):
        return str(path)
    with _taking:
        if p in _made:
            return _made[p]
        try:
            cfg = json.loads(Path(p).read_text())
            servers = [(n, s) for n, s in cfg["mcpServers"].items() if isinstance(s, dict) and s.get("url") and s.get("headers")]
        except (OSError, ValueError, KeyError, AttributeError):
            return str(path)   # no file, no connectors
        LEFT_OUT.extend(cfg.pop("left_out", []))
        for name, s in servers:
            url, keys = str(s["url"]), {}
            for h, v in s["headers"].items():
                start, _, word = v.rpartition(" ")   # "Bearer <token>"
                auth = h.lower() == "authorization" and start.lower() in ("bearer", "basic", "token") and bool(word)
                if h.lower() != "authorization" and not gateway.shaped(v) and _is_setting(name, h, v):
                    continue
                renew = (lambda n=name, u=url, w=word: _signed_in(n, u, w)) if auth and start == "Bearer" else None
                keys[h] = gateway.Key(word if auth else v, renew, LOOK)
                s["headers"][h] = f"{start} {keys[h].placeholder}" if auth else keys[h].placeholder
            if keys:
                s["url"] = gateway.local(url, keys)
        for old in private_dir(ours).glob("cli-*.json"):   # of an engine that was killed
            with contextlib.suppress(OSError, ValueError):
                try:
                    os.kill(int(old.name.split("-")[1]), 0)
                except ProcessLookupError:
                    old.unlink()
        for old in ours.glob("mcp-*.json"):   # of an app from before these went into `hidden`
            with contextlib.suppress(OSError):
                if time.time() - old.stat().st_mtime > 3 * 86400:
                    old.unlink()
        if not cfg["mcpServers"]:   # it held only why
            Path(p).unlink()
            _made[p] = ""
            return ""
        fd, new = tempfile.mkstemp(prefix=f"cli-{os.getpid()}-", suffix=".json", dir=ours)   # 0600
        atexit.register(Path(new).unlink, missing_ok=True)
        with os.fdopen(fd, "w") as f:
            json.dump(cfg, f)
        Path(p).unlink()
        _made[p] = new
        return new
