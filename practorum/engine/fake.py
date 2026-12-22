"""Deterministic engine for tests and demos. No model, no network.

It understands a tiny brief DSL so the orchestration loop is real while the
'thinking' is stubbed. One line per feature:

    <id> :: <description> :: writefile <path> = <content>

`plan` turns those lines into a Contract (each line becomes one feature with a
file_equals check). `execute` performs the feature's write in the given cwd.
A line with `writefile_bad` writes the wrong content, so validation failure and
the retry path can be exercised in tests. Two more line forms:

    test :: <scenario>     a user test after the last feature (an end-to-end check)
    notes :: <text>        the plan's architecture notes
"""
from __future__ import annotations
import json
import re
import time
from pathlib import Path

from ..contract import Contract, Feature, Check
from . import UsageLimit


class FakeEngine:
    def __init__(self, break_once: set[str] | None = None,
                 break_always: set[str] | None = None,
                 reject: set[str] | None = None, label: str = "fake",
                 limit_once: set[str] | None = None, limit_lifts_in: float | None = 0.3,
                 handoffs: dict[str, dict] | None = None, replans: dict[str, str] | None = None):
        self.name = label
        self.computer: dict | None = None   # {"dir", "system"}: a chat turn may use the user's apps (see `_desk`)
        # feature id -> the builder's notes ({"left_undone": [...], "issues_found": [...]}) it hands off
        self.handoffs = dict(handoffs or {})
        # feature id -> the brief lines a re-plan of that feature returns (see Practorum._replan)
        self.replans = dict(replans or {})
        # feature ids that should fail validation on their FIRST attempt, then succeed
        self.break_once = set(break_once or ())
        # feature ids that always build wrong (to model a feature this engine can't do)
        self.break_always = set(break_always or ())
        # feature ids this engine (as a judge) always rejects — exercises the judge gate
        self.reject = set(reject or ())
        self._attempted: set[str] = set()
        # feature ids whose FIRST build hits a usage limit (lifting after `limit_lifts_in` s; None = unknown)
        self.limit_once = set(limit_once or ())
        self.limit_lifts_in = limit_lifts_in
        self._limited: set[str] = set()
        self.build_env: dict[str, dict] = {}   # feature id -> the env (services' ports) its last build got

    def plan(self, brief: str, cwd=None, sink=None) -> Contract:
        # a revision request (see Practorum.revise): in this fake, the requested changes ARE the new plan
        if "asks for these changes:\n" in brief:
            brief = brief.split("asks for these changes:\n", 1)[1].split("\n\nWrite the complete new plan", 1)[0]
        if "\nRe-plan feature `" in brief:   # a re-plan (see Practorum._replan): the lines given for that feature
            fid = brief.split("\nRe-plan feature `", 1)[1].split("`", 1)[0]
            if fid not in self.replans:
                raise ValueError(f"no re-plan for {fid}")
            brief = self.replans[fid]
        features: list[Feature] = []
        tests, notes = [], []
        for raw in brief.splitlines():
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            parts = [p.strip() for p in line.split("::")]
            if len(parts) == 2 and parts[0] in ("test", "notes"):
                (tests if parts[0] == "test" else notes).append(parts[1])
                continue
            if len(parts) != 3:
                raise ValueError(f"bad brief line: {raw!r}")
            fid, desc, action = parts
            fid, deps = _parse_deps(fid)
            path, content = _parse_writefile(action)
            feat = Feature(
                id=fid, description=desc, deps=deps,
                spec={"action": "writefile", "path": path, "content": content},
                checks=[Check(id=f"{fid}-exists", kind="file_equals",
                              params={"path": path, "content": content})],
            )
            features.append(feat)
        if not features:
            raise ValueError("brief produced no features")
        return Contract(brief=brief, features=features, user_tests={"": tests} if tests else {}, notes="\n".join(notes))

    def execute(self, feature: Feature, cwd: Path, sink=None, env: dict | None = None) -> str:
        self.build_env[feature.id] = dict(env or {})   # the services' ports this build was given
        if feature.id in self.limit_once and feature.id not in self._limited:
            self._limited.add(feature.id)
            lifts = None if self.limit_lifts_in is None else time.time() + self.limit_lifts_in
            raise UsageLimit("usage limit reached (fake)", lifts)
        spec = feature.spec
        if spec.get("action") != "writefile":
            raise ValueError(f"fake engine cannot do action {spec.get('action')!r}")
        path = Path(cwd) / spec["path"]
        path.parent.mkdir(parents=True, exist_ok=True)
        content = spec["content"]
        # exercise the retry path: wrong content on the first attempt only
        if feature.id in self.break_once and feature.id not in self._attempted:
            self._attempted.add(feature.id)
            content = content + "_WRONG"
        if feature.id in self.break_always:
            content = content + "_WRONG"
        # emit a little live stream so the UI has something to show without a model
        if sink:
            sink({"event": "reasoning", "text": f"writing {spec['path']}"})
            sink({"event": "tool_call", "name": "write_file", "status": "running"})
        path.write_text(content)
        if sink:
            sink({"event": "tool_result", "ok": True})
            sink({"event": "agent_message", "text": f"wrote {spec['path']}"})
        notes = self.handoffs.get(feature.id, {})
        return (f"wrote {spec['path']} ({len(content)} bytes)\n"
                + json.dumps({"left_undone": notes.get("left_undone", []), "issues_found": notes.get("issues_found", [])}))

    def chat(self, message: str, cwd=None, sink=None, resume_id: str | None = None,
             spec: bool = False, autonomy: str = "high", effort: str = "",
             attachments: list[str] = (), fork: bool = False, resume_at: str = "",
             raw: bool = False, untrusted: bool = False, agent: str = "", ephemeral: bool = False) -> tuple[str, str]:
        """One deterministic conversational turn (for tests/demo). Returns (reply, session_id)."""
        sid = resume_id or f"fake-{abs(hash(message)) % 100000:05d}"
        if fork or resume_at:   # like the agent CLIs: a fork continues in a new session
            sid = f"{sid}-fork"
        if sink:
            sink({"event": "reasoning", "text": f"thinking about: {message[:60]}"})
        if self.computer and any(line.startswith("desk ") for line in message.splitlines()):
            reply = self._desk(message, sink)
        elif spec:
            reply = ("Here is my plan:\n1. Add a `theme` setting.\n2. Add a toggle on the "
                     "Settings page.\nI will verify with the existing UI tests.")
            if sink:
                sink({"event": "agent_message", "text": reply})
                sink({"event": "spec_ready", "text": reply})
        else:
            if sink:
                sink({"event": "tool_call", "name": "Edit", "status": "running"})
                sink({"event": "tool_result", "ok": True})
            reply = f"Done: handled '{message[:60]}'."
            if sink:
                sink({"event": "agent_message", "text": reply})
        return reply, sid

    def _desk(self, message: str, sink=None) -> str:
        """Computer use, for the end-to-end check of the installed app: each line `desk <tool> <JSON arguments>` is one call,
        where an argument "@<name>" is the id of the control of that name in the newest see, or else of the first one of that
        kind ("@textarea": an editor's text, which has no name), and `desk wait <file>` waits up
        to 5 minutes for that file in the chat folder. Each answer is one line: the tool, ok or refused, and the app's own
        sentence; what the app showed is data and is kept nowhere."""
        from .. import desk_mcp
        from .cli_agent import MAC_MARK
        desk, ids, out = desk_mcp.Desk(self.computer["dir"], system=self.computer["system"]), {}, []
        for line in message.splitlines():
            _, tool, rest = (line.split(" ", 2) + ["", ""])[:3] if line.startswith("desk ") else ("", "", "")
            if tool == "wait":
                until = time.monotonic() + 300
                while not (Path(self.computer["dir"]) / rest).exists() and time.monotonic() < until:
                    time.sleep(0.2)
            elif tool:
                args = {k: ids.get(v[1:], v) if isinstance(v, str) and v.startswith("@") else v for k, v in json.loads(rest or "{}").items()}
                r = desk_mcp.call_tool(desk, tool, args)
                text = r["content"][-1]["text"]
                if tool == "see":
                    rows = re.findall(r"^(\S+) (\S+) (?:\u201c(.*?)\u201d)?", text.partition("\nControls: id, kind, name.")[2], re.M)
                    ids = {**{kind: i for i, kind, _ in reversed(rows)}, **{name: i for i, _, name in rows if name}}
                out.append(f"{tool}: {'refused' if r.get('isError') else 'ok'}: {text.partition(MAC_MARK)[0].strip()}")
                if sink:
                    sink({"event": "agent_message", "text": out[-1]})
        return "\n".join(out)

    def judge(self, feature: Feature, cwd: Path, sink=None) -> tuple[bool, str]:
        """Review role: a second opinion after the deterministic checks pass.

        The real validator engine reads the diff and judges intent; this fake
        passes unless the feature id is in `reject`, so the judge gate is testable.
        """
        if feature.id in self.reject:
            return False, f"{self.name}: rejected on review"
        return True, f"{self.name}: looks correct"


    def review_issues(self, feature: Feature, issues: list[str], cwd: Path, sink=None) -> list[dict]:
        """Reviewer role for the builder's issues: one that says "unresolved" stays open; any other is handled."""
        return [{"issue": t, "ok": "unresolved" not in t, "note": f"{self.name}: " + ("still open" if "unresolved" in t else "handled")}
                for t in issues]

    def user_test(self, scenarios: list[str], cwd: Path, sink=None, sandbox: bool = False, env: dict | None = None, apps=None) -> list[dict]:
        """Tester role: `see <path>` passes when that file is in the checkout, `env <VAR>` when a service gave
        that variable, `shot <name>` saves a screenshot and passes, `window <n>` is not tried and names the skipped act n;
        any other passes."""
        from .cli_agent import SHOTS
        out = []
        for s in scenarios:
            verb, _, arg = s.partition(" ")
            if verb == "window":
                out.append({"scenario": s, "ok": None, "evidence": f"{self.name}: it needs a window", "skipped": int(arg) if arg.isdigit() else None})
                continue
            ok = True
            if verb == "see":
                ok = (Path(cwd) / arg.strip()).exists()
            elif verb == "env":
                ok = arg.strip() in (env or {})
            elif verb == "shot":
                (Path(cwd) / SHOTS).mkdir(exist_ok=True)
                (Path(cwd) / SHOTS / f"{arg.strip()}.png").write_bytes(b"\x89PNG\r\n\x1a\nfake")
            out.append({"scenario": s, "ok": ok, "evidence": f"{self.name}: " + (f"{arg.strip()} is missing" if not ok else "tried it")})
        return out


def _parse_deps(fid: str) -> tuple[str, list[str]]:
    """`f3(after:f1,f2)` -> ("f3", ["f1","f2"]); plain id -> (id, [])."""
    if "(after:" not in fid:
        return fid, []
    base, rest = fid.split("(after:", 1)
    deps = [d.strip() for d in rest.rstrip(")").split(",") if d.strip()]
    return base.strip(), deps


def _parse_writefile(action: str) -> tuple[str, str]:
    verb, _, rest = action.partition(" ")
    if verb not in ("writefile", "writefile_bad"):
        raise ValueError(f"unknown action: {action!r}")
    path, sep, content = rest.partition("=")
    if not sep:
        raise ValueError(f"writefile needs 'path = content': {action!r}")
    return path.strip(), content.strip()
