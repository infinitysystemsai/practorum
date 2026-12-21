"""Sessions the claude and codex CLIs keep on disk, listed and imported as chats.

claude: ~/.claude/projects/<folder>/<session id>.jsonl, the CLI's own records, one per line.
codex: ~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<thread id>.jsonl, a `session_meta` line, then `response_item` lines.
An imported chat continues the session in a fork (meta `fork`), so the CLI's own session stays as it was.
"""
from __future__ import annotations

import json
import re
import time
from pathlib import Path

from .chat import _keep_images
from .engine.cli_agent import MAC, MAC_OLD, _MSG, _OUT, _claude_events, _cut, unseen

ROOTS = {"claude-code": ".claude/projects", "codex": ".codex/sessions"}
PATTERNS = {"claude-code": "*/*.jsonl", "codex": "*/*/*/rollout-*.jsonl"}
LIST_MAX = 200
HEAD_BYTES = 1 << 20      # read while listing, to find the cwd and the first prompt
FILE_MAX = 256 << 20      # a bigger session file is not imported
_KEEP = {"agent_message", "reasoning", "tool_call", "tool_result"}
_UUID = re.compile(r"([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$")


def _valid_id(sid: str) -> bool:
    """Only an id the CLI makes (a UUID) goes to `--resume <id>` / `exec fork <id>`: never an option or a path."""
    return bool(re.fullmatch(_UUID.pattern, sid))


def _root(kind: str, home: Path) -> Path:
    if kind not in ROOTS:
        raise ValueError(f"unknown CLI: {kind}")
    return Path(home) / ROOTS[kind]


def _inside(path: Path, root: Path) -> bool:
    """A real .jsonl file inside the CLI's own folder: no link, nothing outside it."""
    try:
        real, base = path.resolve(strict=True), root.resolve(strict=True)
    except OSError:
        return False
    return not path.is_symlink() and real.is_file() and real.suffix == ".jsonl" and base in real.parents


def _lines(path: Path, max_bytes: int | None = None):
    """The JSON objects of a file, one per line; a line that is not one is skipped. With `max_bytes`, no more than
    that is read, even when it is all one line."""
    read = 0
    with open(path, encoding="utf-8", errors="replace") as f:
        while line := f.readline(-1 if max_bytes is None else max_bytes - read + 1):
            read += len(line)
            if max_bytes is not None and read > max_bytes:
                return
            try:
                o = json.loads(line)
            except ValueError:
                continue
            if isinstance(o, dict):
                yield o


def _ts(o: dict) -> dict:
    return {"ts": o["timestamp"]} if isinstance(o.get("timestamp"), str) else {}


# ---------- claude ----------

def _claude_prompt(o: dict) -> str | None:
    """The text of a prompt the user typed; None for tool results, the CLI's own notes and a subagent's records."""
    if o.get("type") != "user" or o.get("isMeta") or o.get("isSidechain"):
        return None
    c = (o.get("message") or {}).get("content")
    if isinstance(c, list):
        if any(isinstance(b, dict) and b.get("type") == "tool_result" for b in c):
            return None
        c = "\n".join(str(b.get("text") or "") for b in c if isinstance(b, dict) and b.get("type") == "text")
    if not isinstance(c, str):
        return None
    c = c.strip()
    if not c or c.startswith(("<command-", "<local-command-", "Caveat: The messages below")):
        return None
    return c


def _claude_info(o: dict, info: dict) -> None:
    if not info["cwd"] and isinstance(o.get("cwd"), str):
        info["cwd"] = o["cwd"]


def _claude_records(path: Path) -> tuple[dict, list[dict]]:
    info, recs, at, open_ = {"session_id": path.stem, "cwd": ""}, [], "", False
    mac_calls: set[str] = set()
    for o in _lines(path):
        _claude_info(o, info)
        if o.get("isSidechain"):
            continue
        prompt = _claude_prompt(o)
        if prompt is not None:
            if open_:
                recs.append({"event": "turn_done", **({"at": at} if at else {})})
            recs += [{"event": "turn_start", **_ts(o)}, {"event": "user", "text": prompt, **_ts(o)}]
            open_, at = True, ""
        elif open_ and o.get("type") in ("assistant", "user"):
            recs += [{**_ts(o), **unseen(e, mac_calls)} for e in _claude_events(o) if e.get("event") in _KEEP]
            if o.get("type") == "assistant" and isinstance(o.get("uuid"), str):
                at = o["uuid"]   # where a rewind to the next message resumes, as a live turn records it
    if open_:
        recs.append({"event": "turn_done", **({"at": at} if at else {})})
    return info, recs


# ---------- codex ----------

def _texts(content, kind: str) -> str:
    if isinstance(content, str):
        return content
    return "\n".join(str(b.get("text") or "") for b in content or [] if isinstance(b, dict) and b.get("type") == kind)


def _codex_prompt(p: dict) -> str | None:
    if p.get("type") != "message" or p.get("role") != "user":
        return None
    text = _texts(p.get("content"), "input_text").strip()
    # the context codex adds as user messages (environment, AGENTS.md) is not something the user typed
    if not text or (text.startswith("<") and text.endswith(">")) or text.startswith("# AGENTS.md instructions"):
        return None
    return text


def _codex_tool(p: dict) -> dict:
    name, args = str(p.get("name") or "tool"), p.get("arguments") if p.get("type") == "function_call" else p.get("input")
    detail = args if isinstance(args, str) else json.dumps(args or "")
    try:
        cmd = json.loads(detail).get("command") if p.get("type") == "function_call" else None
    except (ValueError, AttributeError):
        cmd = None
    if cmd:
        detail = " ".join(cmd) if isinstance(cmd, list) else str(cmd)
    shown = {"shell": "Shell", "exec_command": "Shell", "local_shell": "Shell", "apply_patch": "Edit"}.get(name, name)
    # a tool of the computer-use server, also when Codex calls it from a script
    if any(m in f"{p.get('namespace')} {name}" or (name == "exec" and f"mcp__{m}__" in detail) for m in (MAC, MAC_OLD)):
        shown = f"mcp__{MAC}__{name.rpartition('__')[2]}"
    return {"event": "tool_call", "id": str(p.get("call_id") or ""), "name": shown, "status": "running",
            "detail": _cut(" ".join(detail.split()), 300)}


def _codex_output(p: dict) -> dict:
    out = p.get("output")
    if isinstance(out, list):
        out = _texts(out, "input_text") or _texts(out, "output_text")
    out = str(out or "")
    try:   # older codex wrapped a command's output: {"output": .., "metadata": {"exit_code": ..}}
        o = json.loads(out)
        if isinstance(o, dict) and "output" in o:
            ok = (o.get("metadata") or {}).get("exit_code") in (0, None)
            return {"event": "tool_result", "id": str(p.get("call_id") or ""), "ok": ok, "output": _cut(o["output"], _OUT)}
    except ValueError:
        pass
    return {"event": "tool_result", "id": str(p.get("call_id") or ""), "ok": True, "output": _cut(out, _OUT)}


def _codex_items(path: Path, max_bytes: int | None = None):
    """(line, item) for each item; older rollouts put the item itself on the line, newer ones in `payload`."""
    for o in _lines(path, max_bytes):
        p = o.get("payload") if isinstance(o.get("payload"), dict) else o
        yield o, p


def _codex_info(o: dict, p: dict, info: dict) -> None:
    if o.get("type") == "session_meta" or (not info["session_id"] and "instructions" in o and "id" in o):
        info["session_id"] = info["session_id"] or str(p.get("id") or "")
        info["cwd"] = info["cwd"] or str(p.get("cwd") or "")


def _codex_records(path: Path) -> tuple[dict, list[dict]]:
    info, recs, open_ = {"session_id": "", "cwd": ""}, [], False
    mac_calls: set[str] = set()
    for o, p in _codex_items(path):
        _codex_info(o, p, info)
        if o.get("type") not in ("response_item", None) and o.get("type") != p.get("type"):
            continue
        prompt = _codex_prompt(p)
        if prompt is not None:
            if open_:
                recs.append({"event": "turn_done"})
            recs += [{"event": "turn_start", **_ts(o)}, {"event": "user", "text": prompt, **_ts(o)}]
            open_ = True
        elif not open_:
            continue
        elif p.get("type") == "message" and p.get("role") == "assistant":
            text = _texts(p.get("content"), "output_text").strip()
            if text:
                recs.append({"event": "agent_message", "text": _cut(text, _MSG), **_ts(o)})
        elif p.get("type") in ("function_call", "custom_tool_call"):
            recs.append({**_ts(o), **unseen(_codex_tool(p), mac_calls)})
        elif p.get("type") in ("function_call_output", "custom_tool_call_output"):
            recs.append({**_ts(o), **unseen(_codex_output(p), mac_calls)})
    if open_:
        recs.append({"event": "turn_done"})
    if not info["session_id"] and (m := _UUID.search(path.stem)):
        info["session_id"] = m.group(1)
    return info, recs


# ---------- listing and importing ----------

def _head(kind: str, path: Path) -> dict:
    """The cwd, session id and first prompt, from the start of the file."""
    info, prompt = {"session_id": path.stem if kind == "claude-code" else "", "cwd": ""}, ""
    if kind == "claude-code":
        for o in _lines(path, HEAD_BYTES):
            _claude_info(o, info)
            prompt = prompt or _claude_prompt(o) or ""
            if prompt and info["cwd"]:
                break
    else:
        for o, p in _codex_items(path, HEAD_BYTES):
            _codex_info(o, p, info)
            prompt = prompt or _codex_prompt(p) or ""
            if prompt:
                break
        if not info["session_id"] and (m := _UUID.search(path.stem)):
            info["session_id"] = m.group(1)
    return {**info, "prompt": _cut(prompt, 300)}


def _imported(store, kind: str) -> dict[str, str]:
    return {m["imported_session"]: m["id"] for m in store.list() if m.get("engine") == kind and m.get("imported_session")}


def list_sessions(kind: str, home: Path | None = None, store=None) -> list[dict]:
    """The CLI's sessions, newest first: {path, session_id, cwd, prompt, date, chat (once imported)}."""
    root = _root(kind, Path(home or Path.home()))
    files = []
    for p in root.glob(PATTERNS[kind]):
        try:   # a session the CLI deletes while this lists is left out
            st = p.stat()
        except OSError:
            continue
        if _inside(p, root) and st.st_size <= FILE_MAX:   # the import refuses a bigger one
            files.append((st.st_mtime, p))
    files.sort(key=lambda x: x[0], reverse=True)
    done = _imported(store, kind) if store is not None else {}
    out = []
    for mtime, p in files[:LIST_MAX]:
        try:
            h = _head(kind, p)
            date = time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(mtime))
        except Exception:   # an odd file (deep nesting, unexpected shapes) is left out, the others are listed
            continue
        if not h["prompt"] or not _valid_id(h["session_id"]):
            continue   # nothing was said in it, or no session the CLI could resume
        out.append({"path": str(p), **h, "date": date, **({"chat": done[h["session_id"]]} if h["session_id"] in done else {})})
    return out


def import_session(store, kind: str, path, home: Path | None = None) -> str:
    """A chat from one session file; a session imported before opens the chat made then. Returns the chat id."""
    root, path = _root(kind, Path(home or Path.home())), Path(path)
    if not _inside(path, root):
        raise ValueError(f"not a session file of this CLI (it must be a .jsonl file in ~/{ROOTS[kind]})")
    if path.stat().st_size > FILE_MAX:
        raise ValueError("this session file is too big to import")
    try:
        info, recs = (_claude_records if kind == "claude-code" else _codex_records)(path)
    except Exception as e:   # an odd file is refused in one line, never a crash
        raise ValueError(f"this session file could not be read ({type(e).__name__})") from e
    if not info["session_id"] or not any(r["event"] == "user" for r in recs):
        raise ValueError("there is no conversation in this session file")
    if not _valid_id(info["session_id"]):
        raise ValueError("this session file does not name a session the CLI can resume")
    if info["session_id"] in (done := _imported(store, kind)):
        return done[info["session_id"]]
    first = next(r["text"] for r in recs if r["event"] == "user").splitlines()[0][:48] or "Chat"
    cid = store.new(kind, cwd=info["cwd"], title=first)
    try:
        now = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime()) + "Z"
        d = store._dir(cid)
        recs = [_keep_images(d, r) if r.get("images") else r for r in recs]   # pictures as files of the chat, as a live turn keeps them
        (d / "messages.jsonl").write_text("".join(json.dumps({"ts": now, **r}) + "\n" for r in recs))
        store.set_meta(cid, session_id=info["session_id"], fork=True, imported_session=info["session_id"], imported_from=str(path))
    except Exception as e:   # no half-made chat is left behind
        store.delete(cid)
        raise ValueError(f"the session could not be imported: {e}") from e
    return cid
