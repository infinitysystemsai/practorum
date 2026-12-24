"""The Grok Build engine: drives the `grok` CLI (2.x, the Cursor CLI before) headlessly, on the user's own sign-in.

It differs from the other two agent CLIs in what it needs around it:
- It takes connectors only from a config file in its home folder. So each call gets a home folder of its own
  (`<state>/grok/...`), with links to the big program files of the user's install. A chat keeps its home: the
  conversation is stored there. The user's own ~/.grok gives the sign-in and nothing else.
- It does not keep commands from writing outside the folder. So every call runs in practorum/sandbox.py, at every level,
  and where that sandbox does not exist the engine does not run.
- A headless call cannot ask: a tool that would need a yes ends the turn. So a level gets only the tools it may use.
"""
from __future__ import annotations
import contextlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

from .. import connectors, gitutil, managed, permissions as perms, runsecrets, sandbox as sandboxing
from . import cli_agent as cli

READ_TOOLS = ("read_file", "grep", "list_dir")
EDIT_TOOLS = (*READ_TOOLS, "search_replace", "write", "todo_write")
KEEP = 90 * 86400   # a chat's home that no turn used for this long is removed
# what other agents' folders would add to a call: their hooks and MCP servers run commands
_ENV = {"GROK_DISABLE_AUTOUPDATER": "1", "GROK_MEMORY": "0",
        **{f"GROK_{who}_{what}_ENABLED": "0" for who in ("CLAUDE", "CURSOR") for what in ("HOOKS", "MCPS")}}


def user_home() -> Path:
    return Path(os.environ.get("GROK_HOME") or Path.home() / ".grok")


def signin_file() -> str:
    """Where the user's `grok login` keeps the sign-in."""
    return os.environ.get("GROK_AUTH_PATH") or str(user_home() / "auth.json")


def homes() -> Path:
    from ..worker import state_dir
    return state_dir() / "grok"


def argv(model: str | None, *flags: str) -> list[str]:
    """`-p` without a value reads the prompt from stdin. Without a model: Auto, the one every plan has."""
    return ["grok", "-p", "--output-format", "streaming-messages-json", "-m", model or "auto",
            "--disallowed-tools", "SendFeedback,AskQuestion", *flags]   # one writes to its maker, the other finds nobody


def _flags(level: str) -> list[str]:
    if level == "off":
        return ["--permission-mode", "dontAsk", "--tools", ",".join(READ_TOOLS)]
    if level == "low":
        return ["--permission-mode", "acceptEdits", "--tools", ",".join(EDIT_TOOLS)]
    return ["--permission-mode", "auto" if level == "medium" else "bypassPermissions"]


def _toml(v) -> str:
    if isinstance(v, dict):
        return "{ " + ", ".join(f"{json.dumps(str(k), ensure_ascii=False)} = {_toml(x)}" for k, x in v.items()) + " }"
    if isinstance(v, list):
        return "[" + ", ".join(map(_toml, v)) + "]"
    return json.dumps(v if isinstance(v, (bool, int)) else str(v), ensure_ascii=False).replace("\x7f", "\\u007f")


def config(servers: dict) -> str:
    """The home's config.toml: these MCP servers and no others."""
    out = ["[cli]\nauto_update = false\n"]
    for name, s in servers.items():
        keep = {k: s[k] for k in ("command", "args", "env", "url", "headers", "tool_timeout_sec") if s.get(k)}
        if "command" in keep or "url" in keep:
            out.append(f"[mcp_servers.{json.dumps(name, ensure_ascii=False)}]\n" + "".join(f"{k} = {_toml(v)}\n" for k, v in keep.items()))
    return "\n".join(out)


# ---------- its stream, as the claude CLI's ----------

_NAMES = {"run_terminal_command": "Bash", "run_terminal_cmd": "Bash", "read_file": "Read", "search_replace": "Edit", "write": "Write",
          "grep": "Grep", "glob": "Glob", "list_dir": "LS", "todo_write": "TodoWrite", "web_search": "WebSearch", "web_fetch": "WebFetch",
          "spawn_subagent": "Agent", "search_tool": "ToolSearch"}


def _tool(b: dict) -> dict:
    name, inp = str(b.get("name") or "tool"), b.get("input") if isinstance(b.get("input"), dict) else {}
    if name == "use_tool" and inp.get("tool_name"):   # a connector's tool, `<server>__<tool>`
        name, inp = f"mcp__{inp['tool_name']}", inp.get("tool_input") if isinstance(inp.get("tool_input"), dict) else {}
    elif name == "Execute":
        inp = {"command": inp.get("code"), **inp}
    path = inp.get("target_file") or inp.get("target_directory")
    return {**b, "name": _NAMES.get(name, name), "input": {**inp, "path": path} if path and not inp.get("path") else inp}


def _said(content) -> tuple[str | list, bool]:
    """(what a tool result says, whether the tool failed): its content is JSON text with one shape per tool."""
    try:
        v = json.loads(content) if isinstance(content, str) else content
    except (ValueError, RecursionError):
        return content, False
    if isinstance(v, list):
        return [c.get("content") if isinstance(c, dict) and isinstance(c.get("content"), dict) else c for c in v], False
    if not isinstance(v, dict):
        return str(content), False
    if v.get("type") == "Bash":
        code = v.get("exit_code")
        return str(v.get("output_for_prompt") or ""), bool(v.get("timed_out")) or code not in (0, None)
    if v.get("type") == "GrepSearch":
        return "\n".join(f"{f.get('path')}:{m.get('line_number')}:{m.get('content')}" for f in v.get("file_matches") or [] if isinstance(f, dict)
                         for m in f.get("matches") or [] if isinstance(m, dict)), False
    if v.get("type") == "MCP":
        out = v.get("output")
        out, failed = (next(iter(out.values()), ""), "OkayOutput" not in out) if isinstance(out, dict) else (out, False)
        return out if isinstance(out, str) else json.dumps(out, ensure_ascii=False), failed
    for inner in (x for x in v.values() if isinstance(x, dict)):   # {"type": "ReadFile", "FileContent": {"content": ...}}
        for k in ("raw_output", "tool_output_for_prompt_concise", "summary_for_prompt", "content"):
            if isinstance(inner.get(k), str):
                return inner[k], False
    return str(content), False


def plain(obj: dict) -> dict:
    """One line of its stream with the tool names, inputs and results the claude reader knows."""
    msg = obj.get("message")
    if obj.get("type") not in ("assistant", "user") or not isinstance(msg, dict) or not isinstance(msg.get("content"), list):
        return obj
    blocks = []
    for b in msg["content"]:
        if isinstance(b, dict) and b.get("type") == "tool_use":
            b = _tool(b)
        elif isinstance(b, dict) and b.get("type") == "tool_result":
            text, failed = _said(b.get("content"))
            b = {**b, "content": text, "is_error": bool(b.get("is_error")) or failed}
        blocks.append(b)
    return {**obj, "message": {**msg, "content": blocks}}


def final(out: str) -> str:
    """The reply in the output of one unstreamed call. A call that a refused tool stopped still exits with 0."""
    for line in reversed(out.splitlines()):
        try:
            obj = json.loads(line)
        except ValueError:
            continue
        if isinstance(obj, dict) and obj.get("type") == "result":
            if obj.get("is_error"):
                raise RuntimeError(f"grok stopped: {stopped(obj)}")
            return str(obj.get("result") or "")
    return out.strip()


def stopped(obj: dict) -> str:
    why = "; ".join(map(str, obj.get("errors") or [])) or str(obj.get("result") or "")
    return "it wanted to do something that this access level does not allow" if why == "cancelled" else why or "it gave no reason"


# ---------- its home folder ----------

def _new_home() -> Path:
    root = homes()
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    for d in root.iterdir():   # a chat that is long gone, or a run that was killed
        with contextlib.suppress(OSError):
            if time.time() - d.stat().st_mtime > (KEEP if _SHORT.match(d.name) else 86400):
                shutil.rmtree(d)
    # shortcut: its socket is in there, and a socket's path may have about 100 characters: a very long state folder is too long
    home = Path(tempfile.mkdtemp(prefix="t-", dir=root))
    for part in ("runtime", "bundled"):   # 370 MB that it would else unpack for each call
        if (user_home() / part).is_dir():
            (home / part).symlink_to(os.path.realpath(user_home() / part))
    return home


_SHORT = re.compile(r"^[0-9a-f]{12}$")


def chat_home(session_id: str) -> Path:
    short = (session_id or "").replace("-", "").lower()[:12]
    if not _SHORT.match(short):
        raise ValueError("bad session id")
    return homes() / short


def drop_chat(session_id: str) -> None:
    with contextlib.suppress(ValueError):
        shutil.rmtree(chat_home(session_id), ignore_errors=True)


class GrokEngine(cli.CliAgentEngine):

    def build_sandbox(self) -> str:
        return sandboxing.kind()   # always, also when the run's sandbox is off

    def model_hosts(self) -> list[str]:
        return list(HOSTS)

    def no_job(self) -> str:
        return "Grok Build cannot use your apps yet: choose Claude Code for this"

    def job_waits(self) -> bool:
        return False

    def _built_tree(self) -> bool:
        return False   # as Codex: the runner gives a reviewer a checkout of the commit alone

    def _hidden_tools(self, *a, **k) -> str:
        return ""   # its start line does not name the connectors' tools

    def _priced(self, ev: dict, obj: dict, sid: str) -> dict:
        """On a plan it says 0 dollars: then the tokens count, not a price of nothing."""
        if ev["event"] != "usage" or ev.get("cost_usd"):
            return ev
        return {**{k: v for k, v in ev.items() if k != "cost_usd"}, "no_price": self.model or "auto"}

    def _servers(self, level: str) -> tuple[dict, list[str]]:
        """(the MCP servers of a call, its rules for them). Below Medium no connector: a call to one would end the turn."""
        if self._provider_error:
            raise RuntimeError(self._provider_error)
        servers, rules = {}, []
        if self.mcp_config and Path(self.mcp_config).is_file():
            self._keep_own_names()
            try:
                servers = json.loads(Path(self.mcp_config).read_text()).get("mcpServers", {})
                off = connectors.disabled_tools()
            except (OSError, ValueError) as e:
                raise RuntimeError(f"connectors not passed on: {e}") from None
            if servers and level in ("off", "low"):
                self.left_out.append("Grok Build uses your connectors only at Medium and High: below that it cannot ask you first.")
                servers = {}
            rules = [f"--deny=MCPTool({cli._tool_word(n)}__{cli._tool_word(t)})" for n, ts in off.items() if n in servers for t in ts]
        if self.ask:   # its tools never act: they ask, or show a card
            servers = {**servers, cli.ASK: {**self._ask_server(), "tool_timeout_sec": int(self.build_timeout)}}
            rules += [f"--allow=MCPTool({cli.ASK}__*)"]
        return servers, rules

    def _rules(self, level: str) -> list[str]:
        """The user's rules, and at every level the secret files it may not read. It cannot ask, so an ask rule refuses the
        command, as for the others without a user; so does the default ask list in a chat at Medium."""
        mine = {k: list(v) for k, v in (self.permissions or {}).items() if v and k != "allow"}
        if level == "medium" and perms.switches()["default_ask"]:
            mine["ask"] = [*mine.get("ask", []), *perms.DEFAULT_ASK]
        r = perms.claude_settings(mine)["permissions"]
        return [f"--deny={x}" for x in dict.fromkeys(r.get("deny", []) + r.get("ask", []))]

    @contextlib.contextmanager
    def _confined(self, args: list[str], level: str, writable: list, home: Path | None = None):
        """(argv in the sandbox, the environment to add) for one call. Without `home` the call gets one that ends with it."""
        if not self.build_sandbox():
            raise RuntimeError("Grok Build runs only in Practorum's sandbox, and this computer has none")
        servers, rules = self._servers(level)
        own = home or _new_home()
        try:
            f = own / "config.toml"
            f.unlink(missing_ok=True)   # what an earlier turn's commands left there does not count
            with open(os.open(f, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w", encoding="utf-8") as out:
                out.write(config(servers))
            roots = [*writable, own] + ([self.ask["log"]] if self.ask else [])
            yield (sandboxing.wrap(args + rules + self._rules(level), roots, self.model_hosts(),
                                   grok=signin_file()),
                   {**_ENV, "GROK_HOME": str(own), "GROK_AUTH_PATH": signin_file()})
        finally:
            if home:   # a chat keeps its home, but not the connectors' keys in this file
                (own / "config.toml").unlink(missing_ok=True)
            else:
                shutil.rmtree(own, ignore_errors=True)

    def _env(self) -> dict | None:
        from .. import gateway
        extra = gateway.no_proxy()
        return {k: v for k, v in {**os.environ, **extra}.items() if v is not None} if extra else None

    def _args(self, *flags: str) -> list[str]:
        return argv(self.model, *flags, *(["--effort", self.effort] if self.effort in cli.EFFORTS["grok"] else []))

    def _run(self, prompt: str, cwd, *, write: bool, sink=None, writable: list | None = None, timeout: float | None = None,
             env: dict | None = None, untrusted: bool = False, job=None, only_tools: bool = False) -> str:
        if job and job.ok or only_tools:
            raise RuntimeError(self.no_job())
        if untrusted:
            raise ValueError(UNTRUSTED)
        if write:
            managed.check_write(True)   # _confined refuses without a sandbox
        level, timeout = "high" if write else "off", timeout or self.timeout
        roots = (writable or [gitutil.real(cwd)]) if write else []
        prompt += runsecrets.hint(False) if write else ""
        with self._confined(self._args(*_flags(level)), level, roots) as (args, own):
            try:
                r = cli._call(args, cwd=str(cwd), stdin=prompt, timeout=timeout, env={**(self._env() or os.environ), **own, **(env or {})})
            except subprocess.TimeoutExpired:
                raise RuntimeError(f"{self.name} gave no answer within {timeout:.0f}s and was stopped") from None
        return self._answer(r, sink)

    def execute(self, feature, cwd, sink=None, env: dict | None = None) -> str:
        managed.check_write(True)
        prompt = self._build_prompt(feature, env, True)
        root = gitutil.real(self.write_root or cwd)
        with self._confined(self._args(*_flags("high")), "high", [root]) as (args, own):
            reply, _ = self._stream(args, cwd, prompt, sink, idle=self.idle_timeout, env={**own, **(env or {})})
        return (reply or "done")[:cli._MSG]

    def chat(self, message: str, cwd=None, sink=None, resume_id: str | None = None, spec: bool = False, autonomy: str = "high",
             effort: str = "", attachments: list[str] = (), fork: bool = False, resume_at: str = "", raw: bool = False,
             untrusted: bool = False, agent: str = "") -> tuple[str, str]:
        if untrusted:
            raise ValueError(UNTRUSTED)
        if self.track:
            raise ValueError("Grok Build cannot lead a track yet: choose Claude Code or Codex for its lead agent")
        autonomy = managed.load().level(autonomy, "grok")
        level = cli.chat_level(autonomy, spec, False)
        prompt = message if raw or message.startswith("/") else cli.chat_prompt(message, autonomy, spec)
        me = effort if effort in cli.EFFORTS["grok"] else ""
        args = argv(self.model, *_flags(level), "--include-partial-messages", *(["--effort", me] if me else []))
        old = chat_home(resume_id) if resume_id else None
        if old and not old.is_dir():
            raise RuntimeError("Grok Build no longer has this conversation: start a new chat")
        args += (["-r", resume_id] if old else []) + (["--fork-session"] if old and fork else [])
        same = old and not fork
        home = old if same else _new_home()
        try:
            if old and not same:   # the original stays as it was
                skip = lambda d, names: [n for n in names if n in ("runtime", "bundled") or n.endswith(".sock")]
                shutil.copytree(old, home, symlinks=True, ignore=skip, dirs_exist_ok=True)
            self.left_out = []
            with self._confined(args, level, [gitutil.real(cwd or ".")] if level != "off" else [], home) as (wrapped, own):
                for text in self.left_out if sink else []:
                    sink({"event": "notice", "kind": "connector", "text": text})
                reply, sid = self._stream(wrapped, cwd, prompt, sink, env=own)
            sid = sid or resume_id or ""
            if same:
                os.utime(home)   # still in use: see _new_home
            elif sid:
                drop_chat(sid)
                home.rename(chat_home(sid))
        finally:
            if not same:
                shutil.rmtree(home, ignore_errors=True)
        if spec and sink:
            sink({"event": "spec_ready", "text": reply[:400]})
        return reply, sid


UNTRUSTED = ("Grok Build does not work in someone else's checkout (a pull request) yet; use Claude Code for this")
# seen in use, and the ones for a key or a sign-in of x.ai
HOSTS = tuple(f"{h}:443" for h in ("api2.cursor.sh", "api3.cursor.sh", "api2direct.cursor.sh", "cli-chat-proxy.grok.com", "auth.x.ai",
                                   "api.x.ai"))
