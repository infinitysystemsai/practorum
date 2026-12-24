"""Automations an agent drafts or reviews: one read-only engine call each; nothing is saved here.

  draft(text)    what the user wants, in their words -> {"draft": {name, kind, schedule, brief, description, ...}}
  improve(name)  reads the automation's settings, brief, notes and last runs -> {"proposal": {...}, "why", "diff"}

The app shows a draft in the add form and a proposal as a diff; only the user's Save stores anything. The agent
call is the planner's read-only call: it can read the repo, not write. The fake engine answers without a model.
"""
from __future__ import annotations
import difflib
import json
import re
from pathlib import Path

from . import automations as au
from . import schedule as sched

_KEYS = ("name", "kind", "schedule", "brief", "description", "event", "label", "branch", "after", "on",
         "filter_path", "filter_op", "filter_value")

DRAFT = """You set up an automation for a local work runner. An automation runs a brief (instructions for a
coding agent that plans, builds and checks the work in this repository) each time its trigger fires.
Read the repository if it helps. Do not modify any files.

What the user wants, in their words:
<<<
{text}
>>>

Automations that exist already: {names}

Reply with one JSON object and nothing else:
{{"name": "short-kebab-case-name",
  "kind": "cron | watch | git-hook | after | webhook | github",
  "schedule": "cron only: plain words like 'every weekday at 9' or a 5-field cron expression",
  "event": "github only: issue, issue-labeled, issue-comment, issue-closed, pr, pr-review-requested, pr-review, pr-review-comment, pr-merged, ci-failed, release, discussion or push",
  "label": "github issue / issue-labeled only", "branch": "github ci-failed / push only",
  "after": "after only: the automation to follow", "on": "after only: any, done or failed",
  "brief": "the full instructions each run follows; say what to do when there is nothing to do",
  "description": "one line"}}
Leave out the keys that do not apply."""

IMPROVE = """You review an automation of a local work runner and propose a better brief. Read the
repository if it helps. Do not modify any files.

Its settings (JSON): {settings}

Its brief:
<<<
{brief}
>>>

{history_head}
{history}
{history_end}

{notes_head}
{notes}
{notes_end}

Look for runs that failed or did nothing, unclear or missing steps, and what the brief should say about the
empty case. Keep what works. Reply with one JSON object and nothing else:
{{"brief": "the full improved brief", "description": "one line", "schedule": "a better schedule in plain words or cron, or empty to keep it", "why": "two or three short reasons"}}"""


def _call(engine, prompt: str, cwd: str) -> dict:
    from .engine.cli_agent import extract_json
    text = engine._run(prompt, cwd, write=False, sink=lambda _r: None)
    got = extract_json(text)
    if not isinstance(got, dict):
        raise ValueError("the agent did not answer with a JSON object")
    return got


def _clean(d: dict) -> dict:
    """The known keys as short strings; the name made valid; the schedule checked (a bad one is reported)."""
    out = {k: (str(d[k]).strip() if k == "brief" else " ".join(str(d[k]).split()))[:20000 if k == "brief" else 300]
           for k in _KEYS if isinstance(d.get(k), (str, int, float)) and str(d[k]).strip()}
    name = re.sub(r"[^A-Za-z0-9._-]+", "-", out.get("name", "")).strip("-._")[:63]
    out["name"] = name or "new-automation"
    if out.get("kind") not in au.KINDS:
        out["kind"] = "cron"
    if out["kind"] == "github" and out.get("event") not in au.GITHUB_EVENTS:
        out["event"] = "issue"
    if out.get("schedule"):
        try:
            au.make_schedule(text=out["schedule"])
        except ValueError as e:
            out["warning"] = str(e)
    return out


def _fake_schedule(text: str) -> str:
    """The first stretch of the words that the schedule parser reads (the fake engine's guess)."""
    words = text.replace(",", " ").split()
    for i in range(len(words)):
        for j in range(min(len(words), i + 8), i, -1):
            part = " ".join(words[i:j])
            if part.lower().startswith(("every", "daily", "hourly", "weekly", "monthly", "at ")):
                try:
                    sched.parse_words(part)
                    return part
                except ValueError:
                    continue
    return "every day at 9"


def draft(engine, text: str, cwd: str, *, home=None) -> dict:
    """A draft automation from the user's description."""
    text = str(text or "").strip()[:4000]
    if not text:
        raise ValueError("describe what the automation should do")
    names = ", ".join(au._load_registry(home)) or "none"
    if getattr(engine, "_run", None) is None:   # the fake engine: a fixed reading, so tests and demos need no model
        got = {"name": "-".join(re.findall(r"[a-z0-9]+", text.lower())[:3]), "kind": "cron",
               "schedule": _fake_schedule(text), "brief": text, "description": " ".join(text.split())[:120]}
    else:
        got = _call(engine, DRAFT.format(text=text, names=names), cwd)
    return {"draft": _clean(got)}


def _diff(path: str, old: str, new: str) -> str:
    lines = list(difflib.unified_diff(old.splitlines(), new.splitlines(), f"a/{path}", f"b/{path}", lineterm=""))
    return f"diff --git a/{path} b/{path}\n" + "\n".join(lines) + "\n" if lines else ""


def improve(engine, name: str, cwd: str, *, home=None) -> dict:
    """Proposed edits to an automation (brief, description, schedule) from its last runs, with a diff."""
    au._check_name(name)
    entry = au._load_registry(home).get(name)
    if entry is None:
        raise ValueError(f"no automation named {name!r}")
    brief = Path(entry["brief_file"]).read_text()
    settings = {k: v for k, v in entry.items() if k not in ("token", "address", "trigger", "brief_file", "artifact", "repo")}
    runs = [{k: e[k] for k in ("ts", "outcome", "status", "result", "why", "error", "via") if k in e}
            for e in au.history(name, home=home, limit=20)]
    memo = au.notes(name, home=home)
    if getattr(engine, "_run", None) is None:
        empty = "When there is nothing to do, say so and stop without changing files."
        first = (brief.strip().splitlines() or [""])[0][:120]
        got = {"brief": brief if empty in brief else f"{brief.rstrip()}\n\n{empty}",
               "description": entry.get("description") or first,
               "why": "Say what to do when there is nothing to do, so a quiet run ends early."}
    else:
        h_head, h_end = au._fence("The last runs (newest first)", "")
        n_head, n_end = au._fence("Notes kept by its runs", "")
        got = _call(engine, IMPROVE.format(settings=json.dumps(settings), brief=brief,
                                           history_head=h_head, history=json.dumps(runs, indent=1), history_end=h_end,
                                           notes_head=n_head, notes=memo or "(none)", notes_end=n_end), cwd)
    proposal = {k: str(got[k]).strip() for k in ("brief", "description", "schedule")
                if isinstance(got.get(k), str) and got[k].strip()}
    if proposal.get("schedule"):
        try:
            au.make_schedule(text=proposal["schedule"])
        except ValueError:
            proposal.pop("schedule")   # a schedule the engine cannot run is not offered
    if entry.get("kind") != "cron":
        proposal.pop("schedule", None)
    old_desc = entry.get("description") or ""
    diff = _diff("brief", brief, proposal.get("brief", brief))
    if proposal.get("description", old_desc) != old_desc:
        diff += _diff("description", old_desc, proposal["description"])
    if proposal.get("schedule"):
        s = entry.get("schedule") or {}
        diff += _diff("schedule", s.get("text") or s.get("cron") or json.dumps(s), proposal["schedule"])
    return {"proposal": proposal, "why": " ".join(str(got.get("why") or "").split())[:600], "diff": diff}
