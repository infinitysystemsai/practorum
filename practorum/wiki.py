"""Wiki: docs for a repo, written by one read-only agent call into the app's state, never into the repo.

    <out>/pages/<slug>.md      one page each
    <out>/pages/index.json     {"pages": [{"slug", "title"}], "generated": ..., "engine": ...}
    <out>/status.json          {"state": "running" | "done" | "failed", "error": ..., "at": ...}

`<out>` is `~/.practorum/wiki/<repo path, / as %2F>/` (the app chooses it). The agent runs with autonomy Off (the CLI's
read-only mode) and returns the pages as JSON; this module checks them and swaps the new pages in whole, so a failed
generation keeps the last good wiki. The app's Export copies the pages into the repo (`docs/wiki/`) only when asked.
"""
from __future__ import annotations
import json
import re
import shutil
import time
from pathlib import Path

from .engine.cli_agent import extract_json

PROMPT = """Write a small wiki for the repository in the current folder, for a developer who is new to it. Read the code first: the README, AGENTS.md if present, the build files, the main folders and the entry points. Do not change any files.

Output ONLY a JSON object, no prose, in this shape:
{"pages": [{"slug": "overview", "title": "Overview", "markdown": "<the page in Markdown>"}]}

Pages: 4 to 10. The first is "overview": what the project does, how to set it up, run it and test it. Then "architecture": the main parts and how they talk to each other. Then one page per major part or concept. Slugs are lower-case words joined by hyphens. Each page: a short intro, then sections with headings; name files and folders as relative paths in backticks; at most about 150 lines. Write only what the code shows; say so where something is unclear."""
SLUG = re.compile(r"^[a-z0-9][a-z0-9-]{0,63}$")
MAX_PAGES = 30
MAX_PAGE = 200_000   # characters


def _now() -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


def _status(out: Path, state: str, error: str = "") -> None:
    (out / "status.json").write_text(json.dumps({"state": state, "error": error, "at": _now()}))


def clean_pages(raw) -> list[dict]:
    """The agent's pages, checked: a safe slug, a title and Markdown each; repeats and bad ones dropped."""
    out, seen = [], set()
    for p in raw if isinstance(raw, list) else []:
        if not isinstance(p, dict):
            continue
        slug, title, md = str(p.get("slug") or "").strip().lower(), " ".join(str(p.get("title") or "").split()), p.get("markdown")
        if not SLUG.match(slug) or slug in seen or not isinstance(md, str) or not md.strip():
            continue
        seen.add(slug)
        out.append({"slug": slug, "title": title[:120] or slug, "markdown": md[:MAX_PAGE]})
        if len(out) == MAX_PAGES:
            break
    return out


def write_pages(out: Path, pages: list[dict], engine: str = "") -> None:
    """Write the pages beside the old ones, then swap them in (the old wiki stays if anything fails)."""
    out.mkdir(parents=True, exist_ok=True)
    new, old = out / "pages.new", out / "pages.old"
    shutil.rmtree(new, ignore_errors=True)
    new.mkdir()
    for p in pages:
        (new / f"{p['slug']}.md").write_text(p["markdown"])
    (new / "index.json").write_text(json.dumps({"pages": [{"slug": p["slug"], "title": p["title"]} for p in pages],
                                                "generated": _now(), "engine": engine}, indent=2))
    shutil.rmtree(old, ignore_errors=True)
    if (out / "pages").exists():
        (out / "pages").rename(old)
    new.rename(out / "pages")
    shutil.rmtree(old, ignore_errors=True)


def generate(repo: str | Path, out: str | Path, engine, sink=None) -> list[dict]:
    """One read-only agent call over the repo; its pages replace the wiki in `out`. Raises when it gives none."""
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    _status(out, "running")
    try:
        if callable(engine) and not hasattr(engine, "chat"):
            engine = engine()
        reply, _ = engine.chat(PROMPT, cwd=str(repo), sink=sink, autonomy="off")
        pages = clean_pages(extract_json(reply or "", "pages")["pages"])
        if not pages:
            raise RuntimeError("the agent returned no wiki pages")
        write_pages(out, pages, getattr(engine, "name", "") or "")
    except Exception as e:
        _status(out, "failed", " ".join(str(e).split())[:400] or type(e).__name__)
        raise
    _status(out, "done")
    return pages
