"""Permission rules for the commands a builder runs: allow, ask and block lists, global and per project.

Kept outside every repo, like the worktree setup: a cloned repo must not loosen its own rules.

    ~/.practorum/permissions.json                       global
    ~/.practorum/permissions/<repo path, / as %2F>.json  one project (wins over a global rule for the same pattern)

    {"allow": ["npm test"], "ask": ["git push"], "block": ["rm -rf", "curl"]}

A pattern is a command prefix (`git push` matches `git push origin main`) or a rule of the `claude` CLI
(`Bash(npm publish:*)`, `WebFetch(domain:example.com)`). For `claude` builds they become permission rules in
`--settings` (block = deny); these hold even with its permission checks off. An ask rule sends the command to
you through the ask-the-user server (`--permission-prompt-tool`), like a chat's permission prompt. Codex has
no per-run option for this (its rules files live in its own config folder), so a Codex build records a
warning and runs without them.
"""
from __future__ import annotations
import argparse
import json
import re
import shlex
import sys
from pathlib import Path

KINDS = ("allow", "ask", "block")
_RULE = re.compile(r"^[A-Za-z][A-Za-z0-9_]*(\([^()\n]*\))?$")


def global_file() -> Path:
    from .worker import state_dir   # here: the worker imports the engine, which imports this
    return state_dir() / "permissions.json"


def project_file(repo: str | Path) -> Path:
    from .worker import state_dir
    name = str(Path(repo).resolve()).replace("%", "%25").replace("/", "%2F").replace("\\", "%5C").replace(":", "%3A")
    return state_dir() / "permissions" / f"{name}.json"


def check(pattern: str) -> str:
    """The pattern, trimmed; ValueError when it is not one plain line or a well-formed CLI rule."""
    p = str(pattern).strip()
    if not p or len(p) > 200 or any(ord(c) < 32 or ord(c) == 127 for c in p):
        raise ValueError(f"permission pattern {pattern!r} must be one line of at most 200 characters")
    if ("(" in p or ")" in p) and not _RULE.match(p):
        raise ValueError(f"permission pattern {pattern!r}: write a command prefix (git push) or a rule like Bash(git push:*)")
    return p


def _read(p: Path) -> dict[str, list[str]]:
    if not p.is_file():
        return {k: [] for k in KINDS}
    try:
        data = json.loads(p.read_text())
        return {k: [check(x) for x in data.get(k) or []] for k in KINDS}
    except (ValueError, AttributeError, TypeError) as e:
        raise ValueError(f"{p} is not valid: {e}") from None


# Asked about before a build or a chat below High runs them, unless the user decided the same pattern: an allow for a
# narrower command does not lift one (the CLI checks ask before allow, so `sudo ls` asks too). The CLI's own
# wildcard rules (`*` anywhere) catch the other spellings: options apart or later, a path to the program, a forced
# refspec. A command prefix cannot say "curl ... | sh"; chats label it "runs shell" through the ask server's risk check.
DEFAULT_ASK = ("rm -rf", "rm -fr", "rm -r", "rm -R", "rm --recursive", "Bash(rm * -r*)", "Bash(rm * -R*)", "Bash(rm * -fr*)",
               "Bash(*/rm *)", "git push --force", "git push -f", "git push --force-with-lease", "Bash(git push * --force*)",
               "Bash(git push * -f*)", "Bash(git push * +*)", "git reset --hard", "git clean -f", "sudo", "Bash(*/sudo *)",
               "chmod -R 777", "dd if=", "dd of=", "mkfs", "diskutil erase",
               # reads any Keychain item it saved with no prompt (the app's secrets, the CLI's sign-in)
               "security", "Bash(*/security *)")


def switches() -> dict[str, bool]:
    """The rules editor's switches in the global file; each is on unless set to false."""
    try:
        data = json.loads(global_file().read_text())
    except (OSError, ValueError):
        data = {}
    data = data if isinstance(data, dict) else {}
    return {**{k: data.get(k) is not False for k in ("default_ask", "deny_secret_reads")},
            "risk_based": data.get("risk_based") is True}   # off unless switched on


def rules(repo: str | Path | None) -> dict[str, list[str]]:
    """The rules for builds in `repo`: global ones, then the project's (the project wins for the same pattern),
    with DEFAULT_ASK under them."""
    decided: dict[str, str] = {}
    for p in [global_file()] + ([project_file(repo)] if repo else []):
        for kind, patterns in _read(p).items():
            for x in patterns:
                decided.pop(x, None)
                decided[x] = kind
    out = {k: [x for x, d in decided.items() if d == k] for k in KINDS}
    if switches()["default_ask"]:
        out["ask"] += [x for x in DEFAULT_ASK if x not in decided]
    return out


def claude_rule(pattern: str) -> str:
    """A pattern as a `claude` permission rule: a command prefix becomes Bash(<prefix>:*)."""
    return pattern if _RULE.match(pattern) and "(" in pattern else f"Bash({pattern}:*)"


# Files that hold keys and passwords: the agent may not read them (the CLI's Read rules, gitignore-style paths).
# Masking what a tool shows stays with the CLI; this keeps the file out of the agent's hands altogether.
DENY_READS = ("Read(./.env)", "Read(./.env.*)", "Read(**/.env)", "Read(**/.env.*)", "Read(**/*.pem)", "Read(**/*.key)",
              "Read(**/id_rsa)", "Read(**/id_ed25519)", "Read(**/id_ecdsa)", "Read(**/id_dsa)",
              "Read(~/.ssh/**)", "Read(~/.aws/**)", "Read(~/.gnupg/**)")


# the claude CLI's hook events (Settings › Permissions › Hooks); keep in step with hooks.rs
HOOK_EVENTS = ("PreToolUse", "PostToolUse", "UserPromptSubmit", "Notification", "Stop", "SubagentStop", "PreCompact",
               "SessionStart", "SessionEnd")


def hooks() -> dict:
    """The user's own hooks from the global rules file, in the CLI's shape ({event: [{matcher, hooks}]}). A hook that is
    not valid is refused (ValueError), never skipped: it may be the user's own guard."""
    try:
        data = json.loads(global_file().read_text())
    except (OSError, ValueError):
        return {}
    out: dict[str, list] = {}
    for h in (data.get("hooks") if isinstance(data, dict) else None) or []:
        ok = isinstance(h, dict) and h.get("event") in HOOK_EVENTS and all(isinstance(h.get(k, ""), str) for k in ("matcher", "command"))
        cmd, matcher = (str(h.get("command", "")).strip(), str(h.get("matcher", "")).strip()) if ok else ("", "")
        if not ok or not cmd or len(cmd) > 1000 or len(matcher) > 200 or any(ord(c) < 32 for c in cmd + matcher):
            raise ValueError(f"{global_file()}: hook {h!r} is not valid (an event, a matcher of one line, a command of one line)")
        out.setdefault(h["event"], []).append({"matcher": matcher, "hooks": [{"type": "command", "command": cmd}]})
    return out


def claude_settings(r: dict[str, list[str]]) -> dict:
    """The `--settings` object for these rules (block is the CLI's deny), with DENY_READS unless switched off, and the
    user's own hooks."""
    names = {"allow": "allow", "ask": "ask", "block": "deny"}
    out = {names[k]: [claude_rule(x) for x in r.get(k, [])] for k in KINDS if r.get(k)}
    if switches()["deny_secret_reads"]:
        out["deny"] = out.get("deny", []) + list(DENY_READS)
    h = hooks()
    return {"permissions": out, **({"hooks": h} if h else {})}


# ---------- the rules editor's test box ----------

_OPS = {";", "&&", "||", "|", "&", "|&"}
_UNSURE = ("$(", "`", "<(", ">(", "\n", "\r")
# programs that run another command from their arguments: what they run cannot be read off the words
_WRAPPERS = {"env", "sh", "bash", "zsh", "dash", "fish", "eval", "exec", "xargs", "command", "builtin", "nohup", "time",
             "nice", "timeout", "watch", "parallel", "find", "osascript", "python", "python3", "node", "perl", "ruby"}


def _parts(cmd: str) -> list[list[str]] | None:
    """The simple commands of a shell line, each as its words without leading NAME=value; None when it cannot be read
    for sure (a substitution, a newline, unbalanced quotes, a program that runs another command)."""
    if not cmd.strip() or any(u in cmd for u in _UNSURE):
        return None
    try:
        lex = shlex.shlex(cmd, posix=True, punctuation_chars=True)
        lex.whitespace_split = True
        words = list(lex)
    except ValueError:
        return None
    parts, cur = [], []
    for w in words + [";"]:
        if w in _OPS:
            if cur:
                parts.append(cur)
            cur = []
        elif set(w) <= set("<>&"):   # a redirection (> f, 2>&1): it changes where output goes, not what runs
            cur.append(w)
        elif set(w) <= set("();<>|&"):   # a subshell or an operator shlex did not split
            return None
        else:
            cur.append(w)
    out = []
    for part in parts:
        while part and re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", part[0]):
            part = part[1:]
        if not part or part[0].rsplit("/", 1)[-1] in _WRAPPERS:
            return None
        out.append(part)
    return out or None


def _prefix(pattern: str) -> list[str] | None:
    """A Bash rule's command words: `git push` and `Bash(git push:*)` give ["git", "push"]; another tool's rule None."""
    m = re.match(r"^Bash\((.*?)(:\*)?\)$", pattern)
    body = m.group(1) if m else (None if "(" in pattern else pattern)
    try:
        return shlex.split(body) if body else None
    except ValueError:
        return None


def _matches(pattern: str, words: list[str]) -> list[str] | None:
    """The pattern's literal words when it matches the command `words`, else None. A CLI rule with `*` in it
    (`Bash(git push * +*)`) is a wildcard over the whole command line, as the CLI reads it; anything else a prefix."""
    toks = _prefix(pattern)
    if not toks:
        return None
    if pattern.startswith("Bash(") and "*" in pattern[5:-1].removesuffix(":*"):
        body = pattern[5:-1].removesuffix(":*")
        rx = ".*".join(re.escape(x) for x in body.split("*"))
        return [t for t in toks if "*" not in t] if re.fullmatch(rx, " ".join(words), re.S) else None
    return toks if words[:len(toks)] == toks else None


def winner(r: dict[str, list[str]], cmd: str) -> dict:
    """Which rule decides `cmd` in a build: {"result": "block" | "ask" | "allow" | "none", "rule", "tokens", "parts"}.
    The CLI checks block, then ask, then allow, for each part of a chain; the strictest part decides. A line that
    cannot be read for sure is "ask" (fail closed)."""
    parts = _parts(cmd)
    if parts is None:
        return {"result": "ask", "rule": "", "tokens": [], "parts": [], "why": "cannot be read for sure"}
    rank = {"block": 3, "ask": 2, "none": 1, "allow": 0}
    rows = []
    for words in parts:
        hit = {"result": "none", "rule": "", "tokens": []}
        for kind in ("block", "ask", "allow"):
            for pat in r.get(kind, []):
                toks = _matches(pat, words)
                if toks is not None:
                    hit = {"result": kind, "rule": pat, "tokens": toks}
                    break
            if hit["result"] != "none":
                break
        rows.append({"command": " ".join(words), **hit})
    top = max(rows, key=lambda x: rank[x["result"]])
    return {**top, "parts": rows}


def main(argv: list[str] | None = None) -> int:
    """`python3 -m practorum.permissions --repo R` with the command on stdin: the winning rule as JSON (the app's test
    box)."""
    p = argparse.ArgumentParser(prog="practorum.permissions")
    p.add_argument("--repo", default="")
    a = p.parse_args(argv)
    try:
        print(json.dumps(winner(rules(a.repo or None), sys.stdin.read().strip())))
    except ValueError as e:
        print(" ".join(str(e).split()), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
