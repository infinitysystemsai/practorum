"""The settings a company put on this computer (docs/managed-settings.md): what they say, and what is refused because of them.

The engine reads them itself, so they hold the same for a run from the app, from an automation and from `prac`. The app reads
them with desktop/src-tauri/src/managed.rs. Both turn the raw values into the same answer: tests/fixtures/managed-cases.json has the
cases that both must pass.

Where they come from: a place only an administrator can write. Nothing in the environment, the home folder, the app's state or a
repo can replace them or switch them off. (What the environment hands over, below, counts only where that place says nothing.)

- macOS: `/Library/Managed Preferences/dev.practorum.desktop.plist`. The system writes what a configuration profile of the
  computer forces there, and only that: `defaults write` goes elsewhere. A profile of one user (a folder with their name beside
  it) does not count, because people may install such a profile themselves. The file is read and not asked for through the
  preferences service: a program in a sandbox may not reach that service, and would then be told that nothing is forced.
- Linux: `/etc/practorum/managed.json`.
- WSL: the policies of Windows, asked for with reg.exe. Without it, what the Windows app handed over (wsl.py, or the engine that
  started this one: `given`), then the file of Linux. Where nothing shows that this is WSL, the file comes before what was handed over.

A value that is wrong counts as the strictest one, with a text that says what an administrator must correct. A process reads the
settings once: a run that is under way keeps the limits it started with.
"""
from __future__ import annotations

import functools
import glob
import json
import os
import plistlib
import re
import stat
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

from . import wsl

LEVELS = ("off", "low", "medium", "high", "full")
AGENTS = ("claude-code", "codex", "grok")
MAX = 64 * 1024
ROOT = 0   # who must own the files (a test's are its own)
MAC, LINUX = Path("/Library/Managed Preferences/dev.practorum.desktop.plist"), Path("/etc/practorum/managed.json")
WSL_SIGNS = ("/proc/sys/fs/binfmt_misc/WSLInterop", "/proc/sys/fs/binfmt_misc/WSLInterop-late", "/run/WSL")
REG = "/mnt/c/Windows/System32/reg.exe"   # shortcut: the default mount root, as in wsl.to_wsl

# what counts while a value is wrong; a key that is not in the source at all is not limited
CLOSED = {"ServerAddress": None, "ServerKey": None, "CompanyDomain": None, "RequireCompanySignIn": True, "AllowedAgents": [],
          "HighestAccessLevel": "off", "DisableModelSources": True, "DisableConnectors": True, "AuditAddress": None,
          "AuditHeader": None, "DisableUpdates": True}
_LABEL = r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?"
_URL = re.compile(rf"(?i:https)://((?i:{_LABEL}(?:\.{_LABEL})*))(?::([0-9]{{1,5}}))?(/[A-Za-z0-9._~:/\[\]@!$&'()*+,;=%-]*)?")
_DOMAIN = re.compile(rf"(?i:{_LABEL}(?:\.{_LABEL})+)")
_KEY = re.compile(r"[A-Za-z0-9_-]{43}")
_HEADER = re.compile(r"([A-Za-z0-9!#$%&'*+.^_`|~-]+):[ \t]*([!-~](?:[ -~]*[!-~])?)")


def _take() -> None:
    """What an engine that has settings from the Windows app gave this one (`given`)."""
    if fd := os.environ.pop("PRACTORUM_MANAGED_FD", ""):
        try:
            with os.fdopen(int(fd), encoding="utf-8") as f:
                got = json.load(f)
            wsl.HANDED["MANAGED"] = got if isinstance(got, dict) else wsl.LOST
        except (OSError, ValueError):
            wsl.HANDED["MANAGED"] = wsl.LOST


_take()


def given():
    """(environment, descriptors to pass on) for every engine this one starts, so it keeps to what the Windows app handed over: it may
    not be able to ask Windows either."""
    return wsl.on_fd("PRACTORUM_MANAGED_FD", wsl.HANDED.get("MANAGED"))


class Damaged(Exception):
    """The settings are there and cannot be trusted or read. The text says what an administrator does about it."""


# ---------- what the values mean ----------

def _text(v) -> str:
    return v.strip(" \t\r\n") if isinstance(v, str) else ""


def _https(v, path: bool) -> str | None:
    m = _URL.fullmatch(_text(v))
    if not m or len(m[1]) > 253 or (m[2] and not 0 < int(m[2]) < 65536) or (m[3] not in (None, "/") and not path):
        return None
    return f"https://{m[1].lower()}{':' + m[2] if m[2] else ''}{m[3] if m[3] not in (None, '/') else ''}"


def parse(raw: dict) -> dict:
    """{"values", "problems", "unknown"} of the raw settings: each key's value as it counts, what is wrong with the ones that
    count as CLOSED, and the names that this version does not know."""
    values, problems = {}, {}

    def bad(key: str, why: str) -> None:
        values[key], problems[key] = CLOSED[key], why

    for key in ("ServerAddress", "AuditAddress"):
        if key in raw:
            values[key] = _https(raw[key], path=key == "AuditAddress")
            if not values[key]:
                bad(key, "write an https address without a user name, a question mark or a #, like https://audit.example.com/practorum"
                    if key == "AuditAddress" else "write an https address without a path, like https://practorum.example.com")
    if "ServerKey" in raw:
        values["ServerKey"] = _text(raw["ServerKey"])
        if not _KEY.fullmatch(values["ServerKey"]):
            bad("ServerKey", "write the server's public key: 43 letters, digits, - and _")
    for key, other in (("ServerAddress", "ServerKey"), ("ServerKey", "ServerAddress")):
        if key in raw and other not in raw:
            bad(key, f"set {other} too: the app takes a server only with both")
            bad(other, f"set it too: {key} is set, and the app takes a server only with both")
        elif key in problems and other not in problems:
            bad(other, f"correct {key}: the app takes a server only with both")

    if "CompanyDomain" in raw:
        values["CompanyDomain"] = _text(raw["CompanyDomain"]).lower()
        if not _DOMAIN.fullmatch(values["CompanyDomain"]) or len(values["CompanyDomain"]) > 253:
            bad("CompanyDomain", "write the domain of your company, like example.com")
    for key in ("RequireCompanySignIn", "DisableModelSources", "DisableConnectors", "DisableUpdates"):
        if key in raw:
            v = raw[key]
            if isinstance(v, bool) or type(v) is int and v in (0, 1):
                values[key] = bool(v)
            else:
                bad(key, "write true or false (1 or 0 on Windows)")
    if values.get("RequireCompanySignIn") and "RequireCompanySignIn" not in problems and not values.get("CompanyDomain"):
        bad("RequireCompanySignIn", "set CompanyDomain to the domain of your company")

    if "AllowedAgents" in raw:
        names = raw["AllowedAgents"] if isinstance(raw["AllowedAgents"], list) else []
        said = [_text(n).lower() for n in names]
        values["AllowedAgents"] = [n for n in dict.fromkeys(said) if n in AGENTS]
        if not values["AllowedAgents"] or any(n not in AGENTS for n in said):
            problems["AllowedAgents"] = "write a list with one or more of claude-code, codex and grok, and nothing else"
    if "HighestAccessLevel" in raw:
        values["HighestAccessLevel"] = _text(raw["HighestAccessLevel"]).lower()
        if values["HighestAccessLevel"] not in LEVELS:
            bad("HighestAccessLevel", "write off, low, medium, high or full")

    if "AuditHeader" in raw:   # never in a text: it holds a secret
        m = _HEADER.fullmatch(_text(raw["AuditHeader"]))
        if not m:
            bad("AuditHeader", "write one header as Name: value")
        elif "AuditAddress" not in raw:
            bad("AuditHeader", "set AuditAddress too: a header alone sends nothing")
        else:
            values["AuditHeader"] = f"{m[1]}: {m[2]}"
    return {"values": values, "problems": problems, "unknown": sorted(k for k in raw if k not in CLOSED)}


@dataclass(frozen=True)
class Managed:
    values: dict = field(default_factory=dict)
    problems: dict = field(default_factory=dict)
    unknown: list = field(default_factory=list)

    def agent(self, name: str) -> str:
        """Why no work may go to this agent; "" when it may."""
        allowed = self.values.get("AllowedAgents")
        if allowed is None or name in allowed:
            return ""
        return f"your organization does not allow the agent {name} on this computer" + (f"; it allows {', '.join(allowed)}" if allowed else "") + self._wrong("AllowedAgents")

    def _wrong(self, key: str) -> str:
        return f". The setting {key} is wrong, and an administrator must correct it: {self.problems[key]}" if key in self.problems else ""

    def level(self, own: str, agent: str) -> str:
        """The access level a chat gets when its own is `own`: never above the highest one. One that the agent does not have is "off"."""
        highest = self.values.get("HighestAccessLevel")
        if highest is None:
            return own
        if own not in LEVELS or (own == "full" and agent != "codex"):
            return "off"
        return min(own, highest, key=LEVELS.index)

    @property
    def boxed(self) -> bool:
        """Whether an agent may change files only inside a sandbox."""
        return LEVELS.index(self.values.get("HighestAccessLevel", "full")) < LEVELS.index("high")

    def write(self, sandboxed: bool) -> str:
        """Why no agent may work on files by itself, as the builders and testers of a run do; "" when it may."""
        highest = self.values.get("HighestAccessLevel", "full")
        if LEVELS.index(highest) < LEVELS.index("medium"):
            return f"the highest access level your organization allows is {highest}, and a run needs medium: its agents change files without asking" + self._wrong("HighestAccessLevel")
        if self.boxed and not sandboxed:
            return f"the highest access level your organization allows is {highest}, so agents change files only in a sandbox, and there is none here"
        return ""


# ---------- where they are ----------

def _file(path: Path) -> bytes | None:
    """What a file holds that only an administrator can have written; None when there is none."""
    try:
        for p, kind in ((path.parent, stat.S_ISDIR), (path, stat.S_ISREG)):
            st = os.lstat(p)
            if not kind(st.st_mode):
                raise Damaged(f"{p} is a link or something else than expected: put a plain {'file' if p == path else 'folder'} there")
            if st.st_uid != ROOT or st.st_mode & 0o022:
                raise Damaged(f"{p} must belong to root, and only root may write it")
        if st.st_size > MAX:
            raise Damaged(f"{path} is larger than {MAX // 1024} KB")
        return path.read_bytes()
    except FileNotFoundError:
        return None
    except OSError as e:
        raise Damaged(f"{path} cannot be read ({e.strerror}): every user of this computer must be able to read it") from None


def _table(path: Path, load) -> dict | None:
    data = _file(path)
    if data is None:
        return None
    try:
        got = load(data)
    except Exception:   # each reader has errors of its own
        got = None
    if not isinstance(got, dict):
        raise Damaged(f"{path} is damaged: write it again")
    return got


def _reg(out: str) -> dict:
    """The values that `reg query` printed."""
    raw = {}
    for m in re.finditer(r"^ {4}(\S.*?) {4}(REG_[A-Z_]+)(?: {4}(.*?))?\r?$", out, re.M):
        name, kind, v = m[1], m[2], m[3] or ""
        raw[name] = (int(v, 16) if kind == "REG_DWORD" else v if kind in ("REG_SZ", "REG_EXPAND_SZ")
                     else [x for x in v.split("\\0") if x] if kind == "REG_MULTI_SZ" else None)
    return raw


def _in_wsl() -> bool:
    """Whether this is WSL, by what only root can make: a kernel of one's own need not have the name."""
    try:
        if "microsoft" in Path("/proc/sys/kernel/osrelease").read_text().lower():
            return True
    except OSError:
        pass
    return any(os.path.exists(p) for p in WSL_SIGNS)


def _windows() -> dict | None:
    """The policies of Windows; None when there are none, or when Windows cannot be asked. Damaged: they are there and cannot be read."""
    policies = r"HKLM\Software\Policies"   # always there: an answer without our key says that there are none
    ask = lambda key, env: subprocess.run([REG, "query", key], capture_output=True, timeout=5, stdin=subprocess.DEVNULL, cwd="/", env=env)   # noqa: E731
    # the way to Windows is a socket that the environment names: an old or a wrong name there must not hide the policies
    ways = sorted(glob.glob(f"{WSL_SIGNS[-1]}/*_interop"), key=lambda p: os.stat(p).st_mtime if os.path.exists(p) else 0, reverse=True)
    seen = False
    for env in [None, *({**os.environ, "WSL_INTEROP": w} for w in ways[:2])]:
        try:
            r = ask(policies, env)
            if r.returncode:
                continue
            if not re.search(rb"(?im)\\Policies\\Practorum\r?$", r.stdout):
                return None
            seen = True
            r = ask(policies + r"\Practorum", env)
            if not r.returncode:
                return _reg(r.stdout.decode("utf-8", "replace")) or None
        except (OSError, ValueError, subprocess.SubprocessError):
            pass
    if seen:
        raise Damaged(rf"the policies in {policies}\Practorum are there and cannot be read")
    return None


def _raw() -> dict:
    if sys.platform == "darwin":
        return {k: v for k, v in (_table(MAC, plistlib.loads) or {}).items() if not k.startswith("Payload")}   # the profile's own keys
    handed = wsl.HANDED.get("MANAGED") or {}
    if _in_wsl():   # elsewhere a user could put a reg.exe of their own there
        try:
            if raw := _windows():
                return raw
        except Damaged:
            if not handed.get("raw"):   # the app read them
                raise
    if handed.get("damaged"):
        raise Damaged(str(handed["damaged"]))
    if handed.get("raw") and _in_wsl():
        return handed["raw"]
    return _table(LINUX, lambda b: json.loads(b.decode("utf-8"))) or handed.get("raw") or {}


@functools.cache
def load() -> Managed:
    try:
        return Managed(**parse(_raw()))
    except Damaged as e:
        return Managed(dict(CLOSED), {k: f"the settings of your organization cannot be used. {e}" for k in CLOSED})


# ---------- for the engines ----------

NO_CONNECTORS = "Your organization turned connectors off on this computer: the agents got none."
# what points an agent program at another model service without a model source of the app
ENDPOINTS = ("ANTHROPIC_BASE_URL", "ANTHROPIC_UNIX_SOCKET", "CLAUDE_CODE_API_BASE_URL", "CLAUDE_CODE_RUNNER_MODEL_SOCKET", "CLAUDE_CODE_USE_GATEWAY",
             "CLAUDE_CODE_USE_BEDROCK", "ANTHROPIC_BEDROCK_BASE_URL", "CLAUDE_CODE_USE_MANTLE", "ANTHROPIC_BEDROCK_MANTLE_BASE_URL",
             "CLAUDE_CODE_USE_ANTHROPIC_AWS", "ANTHROPIC_AWS_BASE_URL", "CLAUDE_CODE_USE_VERTEX", "ANTHROPIC_VERTEX_BASE_URL",
             "CLAUDE_CODE_USE_FOUNDRY", "ANTHROPIC_FOUNDRY_BASE_URL", "ANTHROPIC_FOUNDRY_RESOURCE",
             "OPENAI_BASE_URL", "CODEX_OSS_BASE_URL", "CODEX_OSS_PORT", "CODEX_APP_SERVER_CHATGPT_BASE_URL",
             "GROK_CLI_BASE_URL", "GROK_CLI_CHAT_PROXY_BASE_URL", "GROK_XAI_API_BASE_URL", "GROK_MODELS_BASE_URL", "GROK_LOCAL_ADMISSION_BASE_URL",
             "GROK_CODE_BACKEND_URL", "GROK_WS_URL", "XAI_API_BASE_URL", "CURSOR_API_ENDPOINT", "CURSOR_API_URL")


def check_agent(name: str) -> None:
    """Called before an engine is made: ValueError for an agent that is not allowed."""
    if why := load().agent(name):
        from . import audit   # here: it imports this module
        audit.stopped("AllowedAgents", agent=name)
        raise ValueError(why)
    if load().values.get("DisableModelSources"):
        for k in ENDPOINTS:
            os.environ.pop(k, None)


def check_write(sandboxed: bool) -> None:
    if why := load().write(sandboxed):
        from . import audit
        audit.stopped("HighestAccessLevel", highest=load().values.get("HighestAccessLevel", ""))
        raise RuntimeError(why)
