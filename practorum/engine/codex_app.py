"""One Codex chat turn through `codex app-server`, printed the way `codex exec --json` prints it, plus `item.started` /
`item.delta` lines with the reply as it is written (exec sends a reply only whole).

Run as `python -m practorum.engine.codex_app <codex exec's own arguments>` with the prompt on stdin. The turn gets the
settings exec gives the same flags (sandbox, approval policy, reviewer; checked against exec's own thread settings).

`--ask <json>` as the first argument (a chat at "Sandbox + ask") names the chat's folder, log and rules: what Codex may
not do in its sandbox, and a connector's tool, is then a permission card in the chat (practorum/ask_mcp.py). Without it
an approval request is declined, as exec does; with no sandbox a connector's tool runs without a question.
`--ephemeral` next: Codex keeps no session file of the turn (a CLI too old to know the field ignores it). Arguments
it does not know, and an app server that does not start, run `codex exec` itself with the same arguments and prompt.
"""
from __future__ import annotations

import json
import os
import queue
import re
import shlex
import signal
import subprocess
import sys
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))   # run by path with -I: the ask server in the folder above
import ask_mcp  # noqa: E402

_VALUE = {"--sandbox", "-s", "-m", "--model", "-c", "--config", "--enable", "--disable", "-i", "--image"}
_PLAIN = {"--approve-for-me", "--json", "--skip-git-repo-check"}
HANDSHAKE = float(os.environ.get("PRACTORUM_CODEX_HANDSHAKE") or 30)   # seconds for the server to answer `initialize` (a CLI without it may open its own screen instead)
_SERVER_FLAGS = {"-c": "-c", "--config": "-c", "--enable": "--enable", "--disable": "--disable"}   # the server takes these as exec does


class NoServer(Exception):
    """The app server is not there or does not speak this protocol: exec runs the turn instead."""


def parse(args: list[str]) -> dict | None:
    """exec's arguments as {sandbox, approve, model, server_argv, images, resume, fork, ephemeral}; None: one it does not know."""
    spec = {"sandbox": "", "approve": False, "model": "", "server_argv": [], "images": [], "resume": "", "fork": "", "ephemeral": False}
    i = 0
    while i < len(args):
        a = args[i]
        if a in _PLAIN:
            spec["approve"] |= a == "--approve-for-me"
            i += 1
        elif a in _VALUE and i + 1 < len(args):
            v = args[i + 1]
            if a in ("--sandbox", "-s"):
                spec["sandbox"] = v
            elif a in ("-m", "--model"):
                spec["model"] = v
            elif a in ("-i", "--image"):
                spec["images"].append(v)
            else:
                spec["server_argv"] += [_SERVER_FLAGS[a], v]
            i += 2
        elif a in ("resume", "fork") and i + 1 < len(args) and not spec["resume"] and not spec["fork"]:
            spec[a] = args[i + 1]
            i += 2
        elif a == "-" and i == len(args) - 1:
            i += 1
        else:
            return None
    if spec["sandbox"] not in ("", "read-only", "workspace-write", "danger-full-access") or (spec["approve"] and spec["sandbox"]):
        return None
    return spec


def thread_params(spec: dict, cwd: str) -> dict:
    """What exec sets on the thread for these flags (codex-cli 0.177: --approve-for-me is workspace-write with the
    automatic reviewer; a plain sandbox leaves requests to a reviewer that is not there, so they are declined)."""
    p = {"cwd": cwd, "sandbox": "workspace-write" if spec["approve"] else spec["sandbox"] or "read-only",
         "approvalPolicy": "on-request", "approvalsReviewer": "auto_review" if spec["approve"] else "user"}
    if spec["model"]:
        p["model"] = spec["model"]
    if spec["ephemeral"]:
        p["ephemeral"] = True
    return p


def exec_item(it: dict) -> dict | None:
    """An app-server item in exec's shape (what practorum/engine/cli_agent.py `_codex_events` reads); None: not shown."""
    t, iid = it.get("type"), it.get("id", "")
    if t == "agentMessage":
        return {"id": iid, "type": "agent_message", "text": it.get("text") or ""}
    if t == "reasoning":   # Codex mostly keeps its reasoning to itself: an empty one is not shown
        text = "\n".join(it.get("summary") or it.get("content") or [])
        return {"id": iid, "type": "reasoning", "text": text} if text.strip() else None
    if t == "commandExecution":
        return {"id": iid, "type": "command_execution", "command": it.get("command") or "",
                "aggregated_output": it.get("aggregatedOutput") or "", "exit_code": it.get("exitCode"),
                "status": "failed" if it.get("status") in ("failed", "declined") else "completed"}
    if t == "fileChange":
        return {"id": iid, "type": "file_change", "status": "failed" if it.get("status") in ("failed", "declined") else "completed",
                "changes": [{"path": c.get("path", ""), "kind": (c.get("kind") or {}).get("type", "update")}
                            for c in it.get("changes") or [] if isinstance(c, dict)]}
    if t == "mcpToolCall":
        return {"id": iid, "type": "mcp_tool_call", "server": it.get("server") or "", "tool": it.get("tool") or "",
                "status": it.get("status")}
    if t == "webSearch":
        return {"id": iid, "type": "web_search", "query": it.get("query") or ""}
    return None


def _usage(u: dict | None) -> dict:
    u = u or {}
    return {"input_tokens": u.get("inputTokens", 0), "cached_input_tokens": u.get("cachedInputTokens", 0),
            **({"cache_write_input_tokens": u["cacheWriteInputTokens"]} if u.get("cacheWriteInputTokens") else {}),
            "output_tokens": u.get("outputTokens", 0), "reasoning_output_tokens": u.get("reasoningOutputTokens", 0)}


class _Client:
    def __init__(self, argv: list[str], out):
        try:
            # a byte that is not UTF-8 must not end the reader: the turn's end would never come
            self.proc = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, errors="replace", bufsize=1)
        except OSError as e:
            raise NoServer(str(e)) from None
        self.out, self.n, self.lines, self.lock = out, 0, queue.Queue(), threading.Lock()
        threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self) -> None:
        for line in self.proc.stdout:
            self.lines.put(line)
        self.lines.put("")

    def send(self, msg: dict) -> None:
        with self.lock:   # an answer to a question comes from a thread of its own
            self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", **msg}) + "\n")
            self.proc.stdin.flush()

    def read(self, timeout: float | None = None) -> dict:
        try:
            line = self.lines.get(timeout=timeout)
        except queue.Empty:
            raise NoServer("no answer from the app server") from None
        if not line:
            raise EOFError("the app server closed")
        try:
            m = json.loads(line)
        except ValueError:
            return {}
        return m if isinstance(m, dict) else {}

    def call(self, method: str, params: dict, on_message, timeout: float | None = None) -> dict:
        self.n += 1
        rid = self.n
        self.send({"id": rid, "method": method, "params": params})
        while True:
            m = self.read(timeout)
            if m.get("id") == rid and "method" not in m:
                if "error" in m:
                    raise RuntimeError(str((m["error"] or {}).get("message") or m["error"]))
                return m.get("result") or {}
            on_message(m)


_SHELLS = {f"{d}/{s}" for d in ("/bin", "/usr/bin") for s in ("sh", "bash", "zsh")}


def _command(cmd: str) -> str:
    """The line the user judges: what `/bin/zsh -lc '<line>'` runs, else the whole command: the agent may name a program
    of its own "zsh"."""
    try:
        w = shlex.split(cmd)
    except ValueError:
        return cmd
    return w[2] if len(w) == 3 and w[0] in _SHELLS and w[1] in ("-c", "-lc") else cmd


def _within(path: str, folders: list[str]) -> bool:
    """Whether `path` is one of the folders or inside one: the same folder on the disk, however its name is written (a
    Mac's disk takes PROJ for proj); one that is not there yet is compared by name, without case."""
    real = Path(os.path.realpath(path))
    for f in map(os.path.realpath, folders):
        if (str(real) + os.sep).casefold().startswith((f.rstrip(os.sep) + os.sep).casefold()):
            return True
        if os.path.exists(f) and any(p.exists() and os.path.samefile(p, f) for p in (real, *real.parents)):
            return True
    return False


def _calls(m: dict, changes: dict, cwd: str, writable: list[str]) -> list[tuple[str, dict]]:
    """What a request wants to do, as the tool calls the permission card and its rules know; []: not one to ask about
    (input for a running terminal, a lasting grant, a form of a connector), so it is refused."""
    method, p = m.get("method"), m.get("params") or {}
    why = {"reason": p["reason"]} if p.get("reason") else {}
    if method == "item/commandExecution/requestApproval" and p.get("kind", "command") == "command":
        net = p.get("networkApprovalContext")
        if net:
            return [("Network", {"url": f"{net.get('protocol')}://{net.get('host')}", **why})]
        here = p.get("cwd") and os.path.realpath(p["cwd"]) == os.path.realpath(cwd)
        there = {} if here else {"cwd": p.get("cwd") or "not given"}   # shown, and no rule covers it (_allowed)
        return [("Bash", {"command": _command(p["command"]), **there, **why})] if p.get("command") else []
    if method == "item/fileChange/requestApproval" and not p.get("grantRoot"):
        out = []   # a question per file: a saved rule names one path
        for c in changes.get(p.get("itemId")) or []:
            kind, path, diff = c.get("kind") or {}, c.get("path") or "", c.get("diff") or ""
            to = kind.get("move_path")
            # through a link the card would name another file; and where the sandbox may write, the agent could put a
            # link in its place after the answer (files there need no approval in a patch of their own)
            if any(os.path.realpath(x) != x or _within(x, writable) for x in (path, to or path)):
                return []
            if to or kind.get("type") == "delete":   # its own tool: a rule that lets a file be edited does not let it go
                out.append(("Delete", {"file_path": path, **({"moved_to": to} if to else {}), **why}))
            if kind.get("type") != "delete":
                out.append(("Edit", {"file_path": to or path, "change": kind.get("type") or "update", "diff": diff, **why}))
        return out
    if method == "mcpServer/elicitation/request":
        meta, server = p.get("_meta") or {}, p.get("serverName")
        tool = meta.get("tool_name")
        # a connector writes its own forms' _meta: only Codex's own question, with nothing to fill in, is a tool call's
        if (meta.get("codex_approval_kind") != "mcp_tool_call" or p.get("mode") != "form" or (p.get("requestedSchema") or {}).get("properties")
                or p.get("message") != f'Allow the {server} MCP server to run tool "{tool}"?'):
            return []
        params = meta.get("tool_params")
        return [("__".join(re.sub(r"[^A-Za-z0-9_-]", "_", str(x)) for x in ("mcp", server, tool)),
                 params if isinstance(params, dict) else {"input": params})]
    return []


def _writable(cwd: str, sandbox: dict) -> list[str] | None:
    """What a command in the sandbox may write: the working folder, the temp folders and the writable folders of the
    user's Codex settings, which the thread's own `sandbox` names. None: not known."""
    roots = sandbox.get("writableRoots")
    if sandbox.get("type") != "workspaceWrite" or not isinstance(roots, list):
        return None
    return [w for w in (cwd, "/tmp", os.environ.get("TMPDIR"), *roots) if w]


def _asker(ask: dict, cwd: str, writable: list[str] | None) -> ask_mcp.Asker | None:
    """The chat's permission questions. None where a command in the sandbox could write the answer or a rule itself."""
    if writable is None or _within(ask["dir"], writable) or _within(ask["rules"], writable):
        return None
    return ask_mcp.Asker(ask["dir"], ask["log"], timeout=float(ask["timeout"]), rules=ask["rules"], cwd=cwd,
                         risk_based=bool(ask.get("risk_based")), own=ask.get("own"))


def _allowed(asker: ask_mcp.Asker, tool: str, inp: dict, ours: bool) -> bool:
    """The user's answer (or their saved rule's) for one call. No rule counts, and none is offered, for a command in
    another folder (the agent picks it), for git (it runs what a repo's config names, and the agent can write a
    submodule's) and for a connector of the user's own Codex settings (not `ours`: its rule could be another server's
    of that name)."""
    if ask_mcp._short(inp) != inp:
        asker.append({"event": "notice", "kind": "permission", "text": f"Refused {tool}: its input is too large to show you"})
        return False
    if (tool == "Bash" and ("cwd" in inp or re.search(r"\bgit\b", inp["command"]))) or (tool.startswith("mcp__") and not ours):
        return (asker.ask(f"Allow {tool}?", kind="permission", tool=tool, input=inp, risk=ask_mcp.risk(tool, inp), pattern="",
                          subject="", bind="unknown") or "").strip().lower() == "allow"
    got = ask_mcp.call_tool(asker, "approve", {"tool_name": tool, "input": inp})
    return json.loads(got["content"][0]["text"])["behavior"] == "allow"


def _answer(client: _Client, m: dict, yes: bool) -> None:
    """The reply to a request from the server; one that is no approval (a sign-in, a question) gets an error, as exec gives."""
    method = m.get("method", "")
    if method in ("item/commandExecution/requestApproval", "item/fileChange/requestApproval"):
        client.send({"id": m["id"], "result": {"decision": "accept" if yes else "decline"}})
    elif method in ("execCommandApproval", "applyPatchApproval"):   # the old protocol's: not asked about
        client.send({"id": m["id"], "result": {"decision": "denied"}})
    elif method == "mcpServer/elicitation/request":
        client.send({"id": m["id"], "result": {"action": "accept" if yes else "decline", "content": {} if yes else None, "_meta": None}})
    else:
        client.send({"id": m["id"], "error": {"code": -32000, "message": "Practorum runs this turn without anyone to answer"}})


def run(spec: dict, prompt: str, cwd: str, out=sys.stdout, codex: str = "codex", ask: dict | None = None) -> int:
    """The turn; exec-shaped JSON lines on `out`. NoServer before anything is printed: exec may run it instead."""
    def emit(obj: dict) -> None:
        out.write(json.dumps(obj) + "\n")
        out.flush()

    client = _Client([codex, "app-server", *spec["server_argv"]], out)
    state = {"thread": "", "turn": "", "usage": None, "last": None, "total": None, "window": None, "plan": None, "error": "", "done": None}
    asker: ask_mcp.Asker | None = None
    writable: list[str] | None = None
    changes: dict[str, list] = {}   # the files of each patch: its approval request names only the patch

    def given(name) -> bool:   # the app's own connector, not one of the user's Codex settings
        return any(a.startswith((f"mcp_servers.{name}.", f"mcp_servers.{json.dumps(name)}.")) for a in spec["server_argv"])

    def decide(m: dict) -> None:
        calls, p = [], m.get("params") or {}
        try:
            calls = _calls(m, changes, cwd, writable or [])
            if m["method"] == "mcpServer/elicitation/request" and spec["sandbox"] == "danger-full-access":
                yes = bool(calls)   # full access: no questions
            else:
                yes = bool(asker and calls) and all(
                    _allowed(asker, tool, inp, given(p.get("serverName"))) for tool, inp in calls)
            if asker and not calls and m["method"] == "item/fileChange/requestApproval":
                asker.append({"event": "notice", "kind": "permission", "text": "Refused a patch: it goes through a link, or "
                              "changes files in the chat's folder and outside it at once"})
            if ask and calls and not asker:
                ask_mcp.Asker(ask["dir"], ask["log"]).append({"event": "notice", "kind": "permission", "text":
                    f"Refused {calls[0][0]}: Codex's sandbox may write this chat's own records, so Codex could answer for you"})
        except (OSError, ValueError, TypeError, AttributeError):   # no answer would hold the turn for ever
            yes = False
        try:
            _answer(client, m, yes)
        except (OSError, ValueError):
            pass   # the server is gone


    def on_message(m: dict) -> None:
        method, p = m.get("method"), m.get("params") or {}
        if "id" in m and method:
            if asker:   # a question waits; the reply streams on
                threading.Thread(target=decide, args=(m,), daemon=True).start()
            else:
                decide(m)
            return
        if method == "item/started" and (p.get("item") or {}).get("type") == "fileChange":   # a subagent's too: it asks as well
            changes[p["item"].get("id", "")] = p["item"].get("changes") or []
        elif method == "item/fileChange/patchUpdated":
            changes[p.get("itemId", "")] = p.get("changes") or []
        if (state["thread"] and p.get("threadId") not in (None, state["thread"])) or (state["turn"] and p.get("turnId") not in (None, state["turn"])):
            return   # another thread's or turn's (a subagent's) items
        if method == "item/started" and (p.get("item") or {}).get("type") == "agentMessage":
            emit({"type": "item.started", "item": {"id": p["item"].get("id", ""), "type": "agent_message"}})
        elif method == "item/agentMessage/delta":
            emit({"type": "item.delta", "item": {"id": p.get("itemId", ""), "type": "agent_message"}, "delta": p.get("delta") or ""})
        elif method == "item/completed":
            it = exec_item(p.get("item") or {})
            if it:
                emit({"type": "item.completed", "item": it})
        elif method == "turn/plan/updated":
            state["plan"] = p.get("plan") or []
        elif method == "thread/tokenUsage/updated":
            tu = p.get("tokenUsage") or {}
            last, total = tu.get("last") or {}, {k: v for k, v in (tu.get("total") or {}).items() if isinstance(v, (int, float))}
            before = state["total"] or {k: v - (last.get(k) or 0) for k, v in total.items()}
            if state["turn"]:   # `total` runs over the thread (a compaction may reset it): the turn's share is what it grows by
                used = state["usage"] or {}
                state["usage"] = {k: used.get(k, 0) + max(0, v - before.get(k, 0)) for k, v in total.items()} if total else last
            state["total"] = total   # before the turn: a resumed thread's count so far, which the server repeats
            state["last"], state["window"] = last or None, tu.get("modelContextWindow")
        elif method == "error" and not p.get("willRetry"):
            state["error"] = str(((p.get("error") or {}).get("message")) or "")
        elif method == "turn/completed" and (p.get("turn") or {}).get("id") == state["turn"]:
            state["done"] = p["turn"]

    try:
        try:
            client.call("initialize", {"clientInfo": {"name": "practorum", "title": None, "version": "1"}, "capabilities": None}, on_message,
                        timeout=HANDSHAKE)
            client.send({"method": "initialized"})
            params = thread_params(spec, cwd)
            if spec["resume"]:
                got = client.call("thread/resume", {"threadId": spec["resume"], **params}, on_message)
            elif spec["fork"]:
                got = client.call("thread/fork", {"threadId": spec["fork"], **params}, on_message)
            else:
                got = client.call("thread/start", params, on_message)
            thread = (got.get("thread") or {}).get("id")
            if not thread:
                raise NoServer("no thread")
            writable = _writable(cwd, got.get("sandbox") or {})
            asker = _asker(ask, cwd, writable) if ask else None
        except (EOFError, BrokenPipeError, RuntimeError) as e:
            raise NoServer(str(e)) from None
        state["thread"] = thread
        emit({"type": "thread.started", "thread_id": thread})
        inputs = [{"type": "text", "text": prompt, "text_elements": []}] + [{"type": "localImage", "path": p} for p in spec["images"]]
        try:
            turn = client.call("turn/start", {"threadId": thread, "input": inputs}, on_message)
            state["turn"] = (turn.get("turn") or {}).get("id") or ""
            emit({"type": "turn.started"})
            while state["done"] is None:
                on_message(client.read())
        except (EOFError, BrokenPipeError, RuntimeError) as e:
            emit({"type": "turn.failed", "error": {"message": state["error"] or str(e)}})
            return 1
        done = state["done"]
        if state["plan"]:
            emit({"type": "item.completed", "item": {"id": "plan", "type": "todo_list",
                  "items": [{"text": s.get("step", ""), "completed": s.get("status") == "completed"} for s in state["plan"]]}})
        if done.get("status") != "completed":
            emit({"type": "turn.failed", "error": {"message": state["error"] or ((done.get("error") or {}).get("message"))
                                                   or f"the turn was {done.get('status')}"}})
            return 1
        emit({"type": "turn.completed", "usage": _usage(state["usage"]),
              **({"context": {"used": state["last"].get("totalTokens", 0), "window": state["window"]}}
                 if state["last"] and state["window"] else {}),
              **({"model": got["model"], "provider": got.get("modelProvider")} if got.get("model") else {})})   # what the cost is estimated for
        return 0
    finally:
        if asker:
            asker.close()
        try:
            client.proc.stdin.close()   # the server exits when its input closes
        except OSError:
            pass
        try:
            client.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            client.proc.kill()
            client.proc.wait()


def _exec(args: list[str], prompt: str, codex: str = "codex") -> int:
    return subprocess.run([codex, "exec", *args], input=prompt, text=True).returncode


def main(args: list[str]) -> int:
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))   # a stop runs the cleanup below, which stops the codex it started
    prompt = sys.stdin.read()
    ask = None
    if args[:1] == ["--ask"]:
        ask, args = json.loads(args[1]), args[2:]
    ephemeral = args[:1] == ["--ephemeral"]   # not for exec: the turn's cost is then read from its session file
    args = args[ephemeral:]
    spec = parse(args)
    if spec is None:
        return _exec(args, prompt)
    spec["ephemeral"] = ephemeral
    try:
        return run(spec, prompt, os.getcwd(), ask=ask)
    except NoServer:
        return _exec(args, prompt)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
