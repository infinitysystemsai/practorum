"""The team's shared skills and automation templates, from the one git repo that the team's rules name.

    skills/<name>/SKILL.md (and other text files in that folder)      templates/<name>.json (as in automation_templates.json)

The app fetches it with the user's own git sign-in, only ever to read, after the user accepted the address (desktop/src-tauri/src/
team.rs). Nothing is checked out: the files are read from git's objects, so no hook, no submodule and no link of that repo does
anything here. What is new or changed waits for the user's yes, and only the content that got it is copied to
`<state>/team-library/accepted`, where agents find it (skills.py). The yes is kept as the content's hash and checked at each use.

    python3 -m practorum.team_library   (for the app) stdin {"op": "fetch" | "list" | "diff" | "accept" | "templates", "address", "path", "hash"}
"""
from __future__ import annotations
import difflib
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from . import automations, skills
from .worker import state_dir

ADDRESS = re.compile(r"(https://[A-Za-z0-9][A-Za-z0-9.-]*(:\d{1,5})?/|ssh://([A-Za-z0-9_][\w.-]*@)?[A-Za-z0-9][A-Za-z0-9.-]*(:\d{1,5})?/"
                     r"|[A-Za-z0-9_][\w.-]*@[A-Za-z0-9][A-Za-z0-9.-]*:(?!-))[A-Za-z0-9_~./+%-]+", re.ASCII)
NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", re.ASCII)
PART = re.compile(r"(?!\.+$)(?!\.git$)[A-Za-z0-9_.()+@ -]{1,100}", re.ASCII | re.IGNORECASE)
MAX_ITEMS, MAX_FILES, MAX_FILE, MAX_ITEM = 60, 60, 128 * 1024, 512 * 1024
MAX_FETCH, SECONDS = 50 * 1024 * 1024, 120
MAX_LIST = 2 * 1024 * 1024   # of the names of all files: a small repo can hold a tree without an end
PROTOCOLS = "https:ssh"
FOLDERS = ("skills", "templates")
BRANCH = "refs/heads/team"
_TEXT = {"id": 80, "name": 80, "summary": 300, "brief": 20_000, "memory": 20_000}


class LibraryError(Exception):
    pass


def _dir() -> Path:
    return state_dir() / "team-library"


def _note() -> dict:
    try:
        v = json.loads((_dir() / "library.json").read_text())
        return v if isinstance(v, dict) and isinstance(v.get("yes"), dict) else {"yes": {}}
    except (OSError, ValueError):
        return {"yes": {}}


def _save(note: dict) -> None:
    tmp = _dir() / f"library.json.{os.getpid()}.tmp"
    tmp.write_text(json.dumps(note, indent=1))
    tmp.replace(_dir() / "library.json")


def _git(*args: str, repo: Path | None = None, network: bool = False, most: int = MAX_FILE) -> bytes:
    """git in the library's own bare repo (or in `repo`), and at most `most` bytes of what it prints. Nothing from the caller's
    git environment points it at another repo."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_") or k.startswith(("GIT_SSH", "GIT_ASKPASS", "GIT_CONFIG_GLOBAL"))}
    env.update(GIT_TERMINAL_PROMPT="0", GIT_ALLOW_PROTOCOL=PROTOCOLS, GIT_NO_REPLACE_OBJECTS="1")
    limit = None
    if network and os.name == "posix":
        import resource

        def limit():   # a pack that is larger than this ends the fetch, not the disk
            resource.setrlimit(resource.RLIMIT_FSIZE, (MAX_FETCH, MAX_FETCH))
    with tempfile.TemporaryFile() as err:
        p = subprocess.Popen(["git", "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "gc.auto=0", "-c", "maintenance.auto=false",
                              "-c", "fetch.unpackLimit=1", "--git-dir", str(repo or _dir() / "repo.git"), *args],
                             stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=err, env=env, preexec_fn=limit, start_new_session=True)
        late = threading.Timer(SECONDS, _kill, [p])
        late.start()
        try:
            out = p.stdout.read(most + 1)
            if len(out) > most:
                raise LibraryError("the team's repo has too many files")
            code = p.wait()
        finally:
            late.cancel()
            _kill(p)
            p.stdout.close()
        err.seek(0)
        said = err.read(20_000).decode(errors="replace").strip().splitlines()
    if code != 0:
        raise LibraryError(" ".join(said)[-400:] if said else f"git ended with code {code}: it took over {SECONDS} seconds, or the repo is larger than {MAX_FETCH >> 20} MB")
    return out


def _kill(p: subprocess.Popen) -> None:
    """git with what it started (ssh, a pack reader)."""
    if p.poll() is None:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except (OSError, AttributeError):
            p.kill()
        p.wait()


def fetch(address: str) -> None:
    """The newest state of the team's repo, one commit deep. What the repo no longer has goes from the accepted copies too."""
    if len(address) > 300 or not ADDRESS.fullmatch(address):
        raise LibraryError("the team's address is not an https or ssh address of a git repo")
    if _note().get("address") != address:   # another repo: nothing that was accepted for the old one counts
        shutil.rmtree(_dir(), ignore_errors=True)
    _dir().mkdir(parents=True, exist_ok=True)
    # a new repo each time: older packs do not add up, and one that fails leaves nothing. As one pack (fetch.unpackLimit), so that
    # the limit of a file is that of the whole
    with tempfile.TemporaryDirectory(dir=_dir()) as tmp:
        fresh = Path(tmp) / "repo.git"
        _git("init", "-q", "--bare", "--template=", str(fresh), repo=fresh)
        _git("fetch", "-q", "--depth=1", "--no-tags", "--no-recurse-submodules", "--force", "--end-of-options", address, f"HEAD:{BRANCH}",
             repo=fresh, network=True)
        if sum(f.stat().st_size for f in fresh.rglob("*") if f.is_file()) > MAX_FETCH:
            raise LibraryError(f"the team's repo is larger than {MAX_FETCH >> 20} MB")
        shutil.rmtree(_dir() / "repo.git", ignore_errors=True)
        fresh.rename(_dir() / "repo.git")
    note = {**_note(), "address": address, "fetched": int(time.time())}
    there = {i["path"] for i in _items()}
    for path in [p for p in note["yes"] if p not in there]:
        del note["yes"][path]
        note.get("programs", {}).pop(path, None)
        _drop(path)
    _save(note)


def _drop(path: str) -> None:
    shutil.rmtree(_dir() / "accepted" / path, ignore_errors=True)


def _items() -> list[dict]:
    """What the fetched repo offers: {"path", "files": {name: (executable, git object)}} or {"path", "problem"}."""
    found: dict[str, dict] = {}
    for row in _git("ls-tree", "-r", "-z", "-l", "--full-tree", BRANCH, "--", *FOLDERS, most=MAX_LIST).split(b"\0"):
        if not row:
            continue
        meta, _, raw = row.partition(b"\t")
        mode, _, obj, size = meta.split()
        folder, _, rest = raw.decode("utf-8", "replace").partition("/")
        if folder == "skills":
            name, _, inner = rest.partition("/")
            if not inner:
                continue   # a README next to the skills
        else:
            name, inner = rest.removesuffix(".json"), "template.json"
            if "/" in rest or not rest.endswith(".json"):
                continue
        if not NAME.fullmatch(name):
            continue
        if f"{folder}/{name}" not in found and len(found) >= MAX_ITEMS:
            raise LibraryError(f"the team's repo has more than {MAX_ITEMS} skills and templates")
        item = found.setdefault(f"{folder}/{name}", {"path": f"{folder}/{name}", "files": {}, "size": 0})
        if mode not in (b"100644", b"100755"):
            item["problem"] = "it holds a link or a submodule"
            continue
        item["size"] += int(size)
        if not all(PART.fullmatch(p) for p in inner.split("/")) or inner.casefold() in {f.casefold() for f in item["files"]}:
            item["problem"] = f"it has a file name that is not allowed: {inner[:80]!r}"
        elif int(size) > MAX_FILE or item["size"] > MAX_ITEM or len(item["files"]) >= MAX_FILES:
            item["problem"] = f"it is too large (at most {MAX_FILES} files, {MAX_FILE >> 10} KB each, {MAX_ITEM >> 10} KB together)"
        else:
            item["files"][inner] = (mode == b"100755", obj.decode())
    return list(found.values())


def _read(item: dict) -> dict[str, tuple[bool, str]]:
    """The item's files as text: {name: (executable, content)}. Raises when it is not one that can be offered."""
    if item.get("problem"):
        raise LibraryError(item["problem"])
    out = {}
    for name, (exe, obj) in sorted(item["files"].items()):
        try:
            text = _git("cat-file", "blob", obj).decode("utf-8")
        except UnicodeDecodeError:
            text = "\0"
        if "\0" in text:
            raise LibraryError(f"{name} is not a text file, so its change cannot be shown")
        out[name] = (exe, text)
    kind, _, name = item["path"].partition("/")
    if kind == "templates":
        _template(name, out["template.json"][1])
    elif "SKILL.md" not in out:
        raise LibraryError("it has no SKILL.md")
    elif (said := skills._front_matter(out["SKILL.md"][1]).get("name") or name) != name:
        raise LibraryError(f"its SKILL.md names it {said[:64]!r}, not as its folder")
    return out


def _template(name: str, text: str) -> dict:
    """A template the app can offer: the known fields, each of its own type."""
    def need(ok, why: str) -> None:
        if not ok:
            raise ValueError(why)
    try:
        t = json.loads(text)
        need(isinstance(t, dict) and set(t) <= {*_TEXT, "kind", "schedule", "trigger"}, "a field that is not known")
        t.setdefault("id", name)
        need(all(isinstance(t.get(k, ""), str) and len(t.get(k, "")) <= n for k, n in _TEXT.items()), "a text that is too long or none")
        need(t["id"] == name and t.get("name") and t.get("brief"), "no name or no brief, or an id that is not the file's name")
        need(t.get("kind") in {x["kind"] for x in automations.templates()}, "a kind that is not known")
        if t["kind"] == "cron":
            need(isinstance(t.get("schedule"), dict) and set(t["schedule"]) <= {"at", "days", "every", "text"}, "no schedule")
            automations.make_schedule(**t["schedule"])
        else:
            t.pop("schedule", None)
        trigger = t.get("trigger", {})
        need(isinstance(trigger, dict) and all(k in ("event", "label", "body", "on") and isinstance(v, bool if k == "body" else str) and len(str(v)) <= 100
                                               for k, v in trigger.items()), "a trigger that is not known")
        return {"summary": "", **t}
    except (ValueError, TypeError, RecursionError) as e:   # the last: lists in lists without an end
        raise LibraryError(f"it is not a template: {str(e)[:200]}")


def _hash(path: str, files: dict[str, tuple[bool, str]]) -> str:
    return hashlib.sha256(json.dumps([path, sorted((n, e, t) for n, (e, t) in files.items())]).encode()).hexdigest()


def _accepted(path: str, note: dict) -> dict[str, tuple[bool, str]]:
    """The accepted copy, as long as it is still the content that got the yes; {} otherwise. Which files are programs is what the
    yes noted, not what the disk says: on a Windows drive WSL shows every file as one."""
    root, files, programs = _dir() / "accepted" / path, {}, note.get("programs", {}).get(path, [])
    try:
        for f in sorted(root.rglob("*")):
            if f.is_symlink():
                return {}
            if f.is_file():
                name = f.relative_to(root).as_posix()
                files[name] = (name in programs, f.read_bytes().decode("utf-8"))
    except (OSError, ValueError):
        return {}
    return files if files and _hash(path, files) == note["yes"].get(path) else {}


def _own_names() -> set[str]:
    return {s["name"] for e in ("claude-code", "codex") for s in skills.available(e, shared=False)}


def listing(address: str) -> dict:
    """{"fetched", "items": [{path, kind, name, status: "new" | "changed" | "accepted" | "left_out", hash, about, own, problem}]}"""
    note = _note()
    if note.get("address") != address or not address:
        return {"fetched": 0, "items": []}
    out, own = [], _own_names()
    for item in _items():
        kind, _, name = item["path"].partition("/")
        row = {"path": item["path"], "kind": kind[:-1], "name": name, "own": kind == "skills" and name in own}
        try:
            files = _read(item)
        except LibraryError as e:
            out.append({**row, "status": "left_out", "problem": str(e)})
            continue
        now = _hash(item["path"], files)
        have = bool(_accepted(item["path"], note))
        about = _template(name, files["template.json"][1])["summary"] if kind == "templates" else skills._front_matter(files["SKILL.md"][1]).get("description", "")
        out.append({**row, "status": "accepted" if have and note["yes"][item["path"]] == now else "changed" if have else "new",
                    "hash": now, "about": _visible(about)[:300]})
    return {"fetched": note.get("fetched", 0), "items": out}


# Unicode's Default_Ignorable_Code_Point (characters that show nothing) as far as Python calls them printable, and the empty braille sign
_NO_SIGN = re.compile("[\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u2800\u3164\ufe00-\ufe0f\uffa0\U000e0000-\U000e0fff]")


def _visible(text: str) -> str:
    """Characters that a reader would not see, or that turn the text around, as `<U+200B>`: a yes is for what is really there."""
    return "".join(c if c == "\t" or c.isprintable() and not _NO_SIGN.match(c) else f"<U+{ord(c):04X}>" for c in text)


def _one(path: str) -> dict[str, tuple[bool, str]]:
    item = next((i for i in _items() if i["path"] == path), None)
    if not item:
        raise LibraryError("the team's repo does not have it any more")
    return _read(item)


def diff(path: str) -> dict:
    """{"hash", "diff"}: every line that a yes would add or take away, against the copy that was accepted before."""
    new, old = _one(path), _accepted(path, _note())
    out = []
    for name in sorted({*new, *old}):
        a, b = (side.get(name) for side in (old, new))
        if a == b:
            continue
        out.append(f"=== {name}{' (removed)' if not b else ' (new file)' if not a else ''}{' (can be run as a program)' if b and b[0] else ''}")
        lines = [[_visible(x) for x in side[1].split("\n")] if side else [] for side in (a, b)]
        out += list(difflib.unified_diff(*lines, lineterm=""))[2:]
    return {"hash": _hash(path, new), "diff": "\n".join(out)}


def accept(path: str, content: str) -> None:
    """The user's yes to the content with this hash, and to no other: agents get it from now on."""
    files = _one(path)
    if _hash(path, files) != content:
        raise LibraryError("it changed meanwhile: look at it again")
    note, target = _note(), _dir() / "accepted" / path
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=_dir()) as tmp:
        fresh = Path(tmp) / "new"
        for name, (exe, text) in files.items():
            f = fresh / name
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_bytes(text.encode())
            f.chmod(0o755 if exe else 0o644)
        if target.exists():
            target.rename(Path(tmp) / "old")
        fresh.rename(target)
    note["yes"][path] = content
    note.setdefault("programs", {})[path] = [name for name, (exe, _) in files.items() if exe]
    _save(note)


def accepted_skills() -> list[dict]:
    """The accepted skills, as skills.py lists them. One whose copy is not what got the yes is not there."""
    note = _note()
    out = []
    for path in sorted(p for p in note["yes"] if p.startswith("skills/")):
        files = _accepted(path, note)
        if files:
            fm = skills._front_matter(files["SKILL.md"][1])
            out.append({"name": path.partition("/")[2], "description": " ".join(fm.get("description", "").split())[:skills.DESC_MAX],
                        "path": str(_dir() / "accepted" / path / "SKILL.md")})
    return out


def shared(skill: dict) -> bool:
    """One of the team's, not the user's own."""
    return Path(skill["path"]).is_relative_to(_dir() / "accepted")


def usable(skill: dict) -> bool:
    """False for a shared skill that a plan chose and whose copy is no longer what got the yes. Others are not asked about."""
    return not shared(skill) or skill["path"] in [s["path"] for s in accepted_skills()]


def templates() -> list[dict]:
    note = _note()
    return [_template(p.partition("/")[2], files["template.json"][1]) for p in sorted(note["yes"])
            if p.startswith("templates/") and (files := _accepted(p, note))]


def main() -> int:
    ask = json.loads(sys.stdin.read())
    op, address, path = ask["op"], str(ask.get("address") or ""), str(ask.get("path") or "")
    try:
        if op == "fetch":
            fetch(address)
        elif op == "accept":
            accept(path, str(ask.get("hash") or ""))
        out = diff(path) if op == "diff" else {"templates": templates()} if op == "templates" else listing(address)
    except (LibraryError, OSError) as e:
        out = {"error": str(e)}
    print(json.dumps(out))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
