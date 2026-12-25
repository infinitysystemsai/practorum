"""The skills a builder's agent CLI can load, for the planner to pick one per feature.

The same folders as Settings → Skills (desktop/src-tauri/src/skills.rs): for `claude`, `~/.claude/skills/<name>/SKILL.md`,
`<repo>/.claude/skills/` and the skills of enabled user plugins; for `codex`, `~/.codex/skills/` (and `.system`).
A skill turned off with `"skillOverrides": {"<name>": "off"}` is left out. After them come the starter skills in
practorum/starter_skills (advisory remediation, a root-cause hunt, an experiment loop, document files); a user's skill of the same
name wins. `PRACTORUM_CLAUDE_HOME` and
`PRACTORUM_CODEX_HOME` (or `CODEX_HOME`) point at other folders.
"""
from __future__ import annotations
import json
import os
from pathlib import Path

MAX_SKILLS, DESC_MAX = 60, 160
STARTER = Path(__file__).resolve().parent / "starter_skills"   # read-only skills Practorum brings; the user's own win


def _home(var: str, *more: str, default: str) -> Path:
    for v in (var, *more):
        if os.environ.get(v):
            return Path(os.environ[v])
    return Path.home() / default


def _front_matter(text: str) -> dict[str, str]:
    """`name` and `description` from a SKILL.md front matter (plain or quoted one-line values, `>` blocks)."""
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return {}
    out, key = {}, None
    for line in lines[1:]:
        if line.strip() == "---":
            break
        if line[:1] in (" ", "\t") and key:
            out[key] = (out[key] + " " + line.strip()).strip()
            continue
        k, sep, v = line.partition(":")
        if not sep:
            continue
        key, v = k.strip(), v.strip()
        out[key] = "" if v in (">", "|", ">-", "|-") else v.strip("\"'")
    return out


def _scan(root: Path, off: dict) -> list[dict]:
    out = []
    try:
        real_root = root.resolve(strict=True)
        dirs = sorted(d for d in root.iterdir() if d.is_dir() and not d.name.startswith("."))
    except OSError:
        return []
    for d in dirs:
        md = d / "SKILL.md"
        try:
            real = md.resolve(strict=True)
            if real_root not in real.parents or not real.is_file():
                continue   # a link out of the folder is never read
            fm = _front_matter(real.read_text(errors="replace")[:20000])
        except OSError:
            continue
        name = fm.get("name") or d.name
        if off.get(name) == "off":
            continue
        out.append({"name": name, "description": " ".join(fm.get("description", "").split())[:DESC_MAX],
                    "path": str(md)})
    return out


def own_tool_list(agent: str, folders: list[Path]) -> bool:
    """Whether an agent profile says itself which tools it gets. `folders`: where profiles are, the ones that win first. One that
    is not there (a plugin's, a built-in one) is not known, so it may."""
    for md in (f for d in folders for f in sorted(d.rglob("*.md")) if f.is_file()):
        try:
            fm = _front_matter(md.read_text(errors="replace")[:20000])
        except OSError:
            continue
        if (fm.get("name") or md.stem) == agent:
            return "tools" in fm or "disallowedTools" in fm
    return True


def _json(p: Path) -> dict:
    try:
        v = json.loads(p.read_text())
        return v if isinstance(v, dict) else {}
    except (OSError, ValueError):
        return {}


def available(engine: str, repo: str | Path | None = None, shared: bool = True) -> list[dict]:
    """[{name, description, path}] of the skills `engine`'s CLI can load in `repo`; names are unique. `shared`: with those of the
    team that the user accepted (team_library.py), where no skill of the user's own has the name; without: all of the user's own."""
    found: list[dict] = []
    if engine == "claude-code":
        home = _home("PRACTORUM_CLAUDE_HOME", default=".claude")
        settings = _json(home / "settings.json")
        off = settings.get("skillOverrides") if isinstance(settings.get("skillOverrides"), dict) else {}
        found += _scan(home / "skills", off)
        if repo:
            found += _scan(Path(repo) / ".claude" / "skills", off)
        enabled = settings.get("enabledPlugins") if isinstance(settings.get("enabledPlugins"), dict) else {}
        plugins = _json(home / "plugins" / "installed_plugins.json").get("plugins")
        for pid, entries in (plugins.items() if isinstance(plugins, dict) else []):
            for e in entries if isinstance(entries, list) else []:
                if isinstance(e, dict) and e.get("scope", "user") == "user" and enabled.get(pid) is True and e.get("installPath"):
                    found += _scan(Path(e["installPath"]) / "skills", {})
    elif engine == "codex":
        home = _home("PRACTORUM_CODEX_HOME", "CODEX_HOME", default=".codex")
        found += _scan(home / "skills", {}) + _scan(home / "skills" / ".system", {})
    elif engine == "grok":   # the user's other agents' folders are closed to it: the repository's own skills
        for d in (".grok", ".claude") if repo else ():
            found += _scan(Path(repo) / d / "skills", {})
    else:
        return []
    seen, out = set(), []
    for s in found:
        if s["name"] not in seen:
            seen.add(s["name"])
            out.append(s)
    if not shared:
        return out
    from . import team_library   # here: it reads skills with this module
    team = [s for s in team_library.accepted_skills() if s["name"] not in seen]
    seen.update(s["name"] for s in team)
    # the team's and the starter skills always make the list (a user's own skill of the same name wins); the cap cuts the user's
    starters = [s for s in _scan(STARTER, {}) if s["name"] not in seen]
    return out[:MAX_SKILLS - len(starters)] + team + starters
