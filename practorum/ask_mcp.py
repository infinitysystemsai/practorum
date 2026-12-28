"""Ask the user: a small MCP server (JSON-RPC over stdio) that the agent CLIs start beside the connectors.

Tools:
  ask_user(question, options?)  a question the agent is blocked on; returns the user's answer
  approve(tool_name, input)     the claude CLI's permission prompt in chats (--permission-prompt-tool)
  with --memory (the builders of an automation's run):
    remember(note)              a short note the automation's next run reads   {"event": "automation_note", "text"}
    save_state(state)           the automation's state, a JSON object           {"event": "automation_state", "state"}
    report_outcome(outcome, why?)  did_work / no_op / failed                   {"event": "automation_outcome", ...}
    publish_dashboard(html)     the automation's HTML dashboard                {"event": "automation_dashboard", "html"}
    (practorum/automations.py collects these records from the run folder after the run)
  with --propose (chats):
    propose_automation(...)     a new or changed automation for the user to review in a card; nothing is saved
                                {"event": "proposal", "kind": "automation", "id": "p-<hex>", "automation": {...}}

A question is a record in the asking session's log (`--log`, a JSONL file: a run's worker records or a
chat's messages):
  {"event": "question", "id": "q-<hex>", "text": ..., "options": [...]}
  {"event": "question", "kind": "permission", "id": ..., "text": ..., "tool": ..., "input": {...},
   "risk": "read-only" | "writes files" | "network" | "deletes" | "runs shell" | "other", "pattern": <suggested rule>,
   "subject": <what an exact rule names>, "bind": <an MCP tool's server_hash; "unknown": no rule can be saved>}
The app answers by writing `<dir>/answers/<id>.json` = {"text": "..."}; the terminal's `answer` adds "shown", see shown(). The server then logs
  {"event": "answer", "id": ..., "text": ...}     ("text": "", "timeout": true when nobody answered in time;
                                                   "closed": true when the agent stopped while it waited)
and returns the text to the agent. A question with no answer record is still open.

A permission the user allowed for good is a rule {"tool": ..., "pattern": ...} in ~/.practorum/chat-permissions.json
(`--rules`, given for chats only); one allowed for this chat only is a rule in `<dir>/permissions.json`. A call a
rule covers is allowed without asking (a notice record says so). See `rule_matches` for what a pattern covers.
Without `--rules` (builds) no rule file is read: every permission prompt goes to the user.

Stdlib only, and run by path, so it needs nothing from the package:
  python3 -m practorum.ask_mcp --dir <dir> --log <file.jsonl> [--tag JSON] [--timeout seconds] [--max questions]
                             [--rules file] [--cwd folder] [--memory] [--propose]
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
import re
import secrets
import shlex
import signal
import sys
import threading
import time
from pathlib import Path
from urllib.parse import urlsplit

NO_ANSWER = "No answer from the user; use your best judgment and say what you assumed."
ASKED = "Asked. The user's answer will arrive as a message from them; go on with your work and do not wait for it."
NO_MORE = "You have asked as many questions as allowed; decide the rest yourself and say what you assumed."
_CUT = 2000   # longest string kept from a tool input in a record

TOOLS = [
    {"name": "ask_user",
     "description": "Ask the user a question and wait for the answer. Use it only when you are blocked on a "
                    "real decision that the task and the code cannot settle; otherwise decide yourself.",
     "inputSchema": {"type": "object", "required": ["question"], "properties": {
         "question": {"type": "string", "description": "The question, short and self-contained"},
         "options": {"type": "array", "items": {"type": "string"}, "description": "Suggested answers (optional)"},
         "context": {"type": "string", "description": "What the user needs to know to answer (Markdown, optional)"},
         "recommended": {"type": "string", "description": "The option you recommend (one of options, optional)"},
         "wait": {"type": "boolean", "description": "false (chats): ask without waiting; the answer arrives later as a "
                                                    "message from the user. Default true"}}}},
    {"name": "approve",
     "description": "Ask the user to allow or deny a tool call.",
     "inputSchema": {"type": "object", "required": ["tool_name", "input"], "properties": {
         "tool_name": {"type": "string"}, "input": {"type": "object"}}}},
]


_STR = {"type": "string"}
STATE_MAX = 16_000   # bytes of JSON an automation's state may hold
MEMORY_TOOLS = [
    {"name": "remember",
     "description": "Save a short note (one or two sentences) that the next run of this automation reads: what you "
                    "did, what to look at next time, ids already handled. Not for secrets.",
     "inputSchema": {"type": "object", "required": ["note"], "properties": {"note": _STR}}},
    {"name": "report_outcome",
     "description": "Say how this automation run went: did_work (you changed or produced something), no_op "
                    "(there was nothing to do) or failed (you could not do the job).",
     "inputSchema": {"type": "object", "required": ["outcome"], "properties": {
         "outcome": {"type": "string", "enum": ["did_work", "no_op", "failed"]}, "why": _STR}}},
    {"name": "save_state",
     "description": "Save this automation's state as one JSON object (ids handled, cursors, counters): the next run "
                    "gets it in its brief. It replaces the state before. At most 16 KB. Not for secrets.",
     "inputSchema": {"type": "object", "required": ["state"], "properties": {"state": {"type": "object"}}}},
    {"name": "publish_dashboard",
     "description": "Publish one self-contained HTML page (inline CSS, no scripts, images as data: URLs) as this "
                    "automation's dashboard; the user sees each run's. At most 512 KB. Start from the scaffold in the brief "
                    "(dashboard_scaffold: stat tiles, a table, colours for light and dark).",
     "inputSchema": {"type": "object", "required": ["html"], "properties": {"html": _STR}}},
]
_KINDS = ("cron", "watch", "git-hook", "after", "webhook", "github")   # as KINDS in practorum/automations.py
_PROPOSAL = {"name": 63, "kind": 20, "brief": 20000, "schedule": 200, "description": 300, "event": 40, "label": 50,
             "branch": 100, "after": 63, "on": 10, "model": 120, "effort": 10, "cwd": 200,
             "filter_path": 100, "filter_op": 10, "filter_value": 200}
PROPOSE_TOOLS = [
    {"name": "propose_automation",
     "description": "Propose a new automation, or changes to an existing one (give its name), for this project. "
                    "Nothing is saved: the user sees the proposal in a card, can change it and saves it only if they "
                    "agree. kind: cron (schedule: plain words like 'every weekday at 9' or a cron expression), watch, "
                    "git-hook, after (after: another automation, on: any/done/failed), webhook, github "
                    "(event: issue, issue-labeled, issue-comment, issue-closed, pr, pr-review-requested, pr-review, "
                    "pr-review-comment, pr-merged, ci-failed, release, discussion, push).",
     "inputSchema": {"type": "object", "required": ["name", "kind", "brief"], "properties": {
         **{k: _STR for k in _PROPOSAL}, "kind": {"type": "string", "enum": list(_KINDS)},
         "body": {"type": "boolean"}, "ask": {"type": "boolean"}, "per_hour": {"type": "integer"}}}},
]
DASHBOARD_MAX = 512 * 1024


def _now() -> str:
    t = time.time()
    return time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(t)) + f".{int(t * 1000) % 1000:03d}Z"


# ---------- permission rules ----------
_PATH_KEYS = ("file_path", "notebook_path", "path")
_SHELL_OPS = re.compile(r"[;&|`$<>(){}\n\r]")   # a chained, piped, redirected or substituted command
_READ_TOOLS = {"Read", "Glob", "Grep", "LS", "NotebookRead"}
_WRITE_TOOLS = {"Write", "Edit", "MultiEdit", "NotebookEdit"}
_READ_CMDS = {"ls", "cat", "head", "tail", "pwd", "echo", "grep", "rg", "wc", "which", "file", "stat", "tree", "du", "df",
              "find", "sort", "uniq", "diff", "date", "whoami", "true"}   # never env or xargs: they run other commands
_READ_GIT = {"status", "diff", "log", "show", "blame", "rev-parse", "ls-files"}
_NET_CMDS = {"curl", "wget", "ssh", "scp", "rsync", "nc", "ftp", "gh", "brew"}
_NET_GIT = {"push", "pull", "fetch", "clone"}
_INSTALL = {"npm", "pnpm", "yarn", "bun", "pip", "pip3", "uv", "cargo", "gem", "go"}


# programs that run code the project defines (scripts, build files, tests) or other commands: a wildcard never
# covers them, only an exact rule. Keep in step with RUNNERS in desktop/src-tauri/src/permissions.rs.
RUNNERS = {"npm", "npx", "yarn", "pnpm", "pnpx", "bun", "bunx", "deno", "make", "gmake", "just", "cargo", "go", "rustc",
           "python", "python3", "python2", "pip", "pip3", "uv", "uvx", "pipx", "poetry", "pipenv", "pytest", "tox", "nox",
           "node", "tsx", "ts-node", "ruby", "bundle", "rake", "gem", "perl", "php", "composer", "java", "gradle",
           "gradlew", "mvn", "mvnw", "ant", "sbt", "dotnet", "swift", "xcodebuild", "docker", "docker-compose",
           "podman", "kubectl", "bash", "sh", "zsh", "fish", "dash", "ksh", "csh", "tcsh", "osascript", "env",
           "xargs", "sudo", "doas", "nohup", "time", "timeout", "nice", "exec", "eval", "source", ".", "command",
           "builtin", "watch", "parallel", "awk", "gawk", "sed", "vim", "vi", "emacs"}
# commands a wildcard may be suggested for: they only read, once their arguments pass `_read_only`
_SAFE_WILD = {"ls", "cat", "head", "tail", "wc", "pwd", "grep", "rg", "find"}
_SAFE_GIT = {"status", "diff", "log", "show"}
_FIND_ACTS = {"-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf", "-fls"}


def _abs(p: str, cwd: str) -> str:
    """A path as the tool will use it: relative ones from the chat's folder, symlinks and `..` resolved."""
    return os.path.realpath(os.path.join(cwd or os.getcwd(), os.path.expanduser(p)))


def subject(tool: str, inp: dict, cwd: str = "") -> str:
    """What a rule's pattern is matched against: the command, the real file path, the URL or the query."""
    if tool == "Bash":
        return str(inp.get("command") or "")
    for k in _PATH_KEYS:
        if isinstance(inp.get(k), str):
            return _abs(inp[k], cwd)   # "src/../../x" or a symlink out must not pass for "src/*"
    if tool in _READ_TOOLS | _WRITE_TOOLS:
        return _abs(".", cwd)   # Glob and Grep without a path search the folder they run in
    for k in ("url", "query"):
        if isinstance(inp.get(k), str):
            return inp[k]
    return ""


def _words(cmd: str) -> list[list[str]]:
    """The command's simple commands, each as its words."""
    out = []
    for seg in re.split(r"\|\||&&|[;|\n]", cmd):
        try:
            w = shlex.split(seg)
        except ValueError:
            w = seg.split()
        if w:
            out.append(w)
    return out


def _argv(cmd: str) -> list[str] | None:
    """The words of one plain command; None for anything a shell would chain, redirect or substitute, or
    that does not parse."""
    if _SHELL_OPS.search(cmd):
        return None
    try:
        return shlex.split(cmd) or None
    except ValueError:
        return None


def _runner(words: list[str]) -> bool:
    """True when the command runs code the project defines or another command (see RUNNERS); also a program
    named by path (./build.sh) and a leading variable assignment (X=1 cmd)."""
    prog = words[0]
    return prog in RUNNERS or "/" in prog or "=" in prog


_QUOTED = re.compile(r"""'[^']*'|"(?:\\.|[^"\\])*"|\\.""", re.S)


def _globs(cmd: str) -> bool:
    """A `*`, `?` or `[` outside quotes in a command some of whose options run or write things: the shell turns it into
    file names after the check here (`find . -exe? sh x ?` with files named `-exec` and `;`)."""
    return (_argv(cmd) or [""])[0] in ("find", "git", "rg") and re.search(r"[*?\[]", _QUOTED.sub("", cmd)) is not None


def _read_only(words: list[str]) -> bool:
    """True for a command of the short read-only list whose arguments keep it read-only."""
    prog, args = words[0], words[1:]
    if prog == "git":
        return bool(args) and args[0] in _SAFE_GIT and not any(
            a.startswith(("--output", "--ext-diff", "--textconv", "-O")) for a in args)
    if prog == "find":
        return not _FIND_ACTS & set(args)
    if prog == "rg":
        # --hostname-bin (ripgrep 14+) runs a program to learn the host name for --hyperlink-format
        # -z also inside a cluster of short flags (-iz, -uuz): it runs a decompressor on each compressed file
        return not any(a.startswith(("--pre", "--search-zip", "--hostname-bin")) or (a[:1] == "-" and a[1:2] != "-" and "z" in a)
                       for a in args)
    return prog in _SAFE_WILD


def _unsafe_args(words: list[str]) -> bool:
    """Arguments that make a command more than its rule's author saw: `find -exec`, `rg --pre`,
    `git diff --output`, and git's own config overrides (`git -c core.pager=...`), which run commands."""
    if words[0] == "git" and any(a == "-c" or a.startswith(("--config-env", "--exec-path")) for a in words[1:]):
        return True
    reads = words[0] in _SAFE_WILD or (words[0] == "git" and len(words) > 1 and words[1] in _SAFE_GIT)
    return reads and not _read_only(words)


def too_broad(tool: str, pattern: str) -> str:
    """Why a rule pattern is too broad to save or to honour; "" when it is fine.
    Keep in step with `too_broad` in desktop/src-tauri/src/permissions.rs."""
    p = pattern.strip()
    if p == "*":
        return "a rule for anything at all"
    if ".." in p:
        return "a pattern with .."
    if tool == "Bash" and "*" in p:
        words = p.split()
        if "*" in words[0]:
            return "a wildcard in place of the program"
        if _runner(words):
            return f"a wildcard for {words[0]}, which runs any code"
    return ""


def risk(tool: str, inp: dict, cwd: str = "") -> str:
    """A rough label of what the call can do, from simple rules; it only informs, it never decides."""
    if tool in _READ_TOOLS:
        return "read-only"
    if tool == "Delete":   # a patch of Codex that deletes or moves a file (codex_app.py)
        return "deletes"
    if tool in _WRITE_TOOLS:
        return "writes files"
    if tool in ("WebFetch", "WebSearch", "Network"):   # Network: a host Codex's sandbox asks to open (codex_app.py)
        return "network"
    if tool != "Bash":
        return "other"
    cmd = subject(tool, inp, cwd)
    cmds = _words(cmd)
    def has(w, *seq):
        return any(w[i:i + len(seq)] == list(seq) for i in range(len(w)))
    # any word: "sudo rm", "xargs rm" and "env X=1 rm" delete too (a cautious label beats a missed one)
    if any({"rm", "rmdir", "unlink", "shred"} & set(w) or has(w, "git", "clean") or has(w, "git", "reset", "--hard")
           or (w[0] == "find" and "-delete" in w) for w in cmds):
        return "deletes"
    if any(w[0] in _NET_CMDS or (w[0] == "git" and len(w) > 1 and w[1] in _NET_GIT)
           or (w[0] in _INSTALL and len(w) > 1 and w[1] in ("install", "add", "i", "publish", "get")) for w in cmds):
        return "network"
    if cmds and ">" not in cmd and all((w[0] in _READ_CMDS and not (w[0] == "find" and "-exec" in w))
                                       or (w[0] == "git" and len(w) > 1 and w[1] in _READ_GIT) for w in cmds):
        return "read-only"
    return "runs shell"


def _plain(cmd: str) -> bool:
    """One plain command: it parses, chains and substitutes nothing, runs no project code and no extra options."""
    words = _argv(cmd)
    return bool(words) and not _runner(words) and not _unsafe_args(words) and not _globs(cmd)


def surely_reads(tool: str, inp: dict, cwd: str = "") -> bool:
    """True only when the call cannot change anything or reach a secret: a read tool, or one plain command of a short
    list (ls, cat, head, tail, wc, pwd), with plain option words and paths that, symlinks and .. resolved,
    stay inside the working folder and do not look like a secret file. Anything else is not a sure read (fail closed):
    grep, rg and find search whole trees and follow links, so they always ask."""
    root = os.path.realpath(cwd or os.getcwd())

    def inside(path: str) -> bool:
        if not isinstance(path, str) or path.startswith("~"):   # ~user, ~+: the shell's expansion is not this one's
            return False
        real = os.path.realpath(os.path.join(root, path))
        return (real == root or real.startswith(root + os.sep)) and not _SECRET_PATH.search(real[len(root):])

    if tool in _READ_KEYS:   # each tool's own keys only: another key could name what it really reads
        keys = _READ_KEYS[tool]
        if not set(inp) <= keys[1] or (keys[0] not in inp and tool in ("Read", "NotebookRead")):
            return False
        pattern = str(inp.get("pattern") or "")
        if pattern.startswith(("/", "~")) or ".." in pattern or "{" in pattern or "}" in pattern:   # {a,/etc}
            return False
        return inside(inp.get(keys[0], "."))
    if tool != "Bash":
        return False
    words = _argv(str(inp.get("command") or ""))
    if not words or not _plain(" ".join(shlex.quote(w) for w in words)):
        return False
    # not git: it runs what the repo's own config names (core.fsmonitor, clean/smudge filters, gpg.program)
    if words[0] not in _SURE_READS:
        return False
    for w in words[1:]:
        if w.startswith("-"):
            if not re.fullmatch(r"-[A-Za-z0-9]+|--[a-z][a-z-]*", w):   # no value attached (-f/x, --file=/x)
                return False
        elif any(c in w for c in "*?[") or not inside(w):
            return False
    return True


_SURE_READS = {"ls", "cat", "head", "tail", "wc", "pwd"}
# read tools that pass as sure reads: (the key that names what they read, every key they may have); not Grep, which
# reads every file of a tree
_READ_KEYS = {"Read": ("file_path", {"file_path", "offset", "limit"}), "NotebookRead": ("notebook_path", {"notebook_path", "cell_id"}),
              "LS": ("path", {"path", "ignore"}), "Glob": ("path", {"path", "pattern"})}
# a key, a password file or a sign-in folder: reading one is never a harmless read
_SECRET_PATH = re.compile(r"(^|/)(\.ssh|\.aws|\.gnupg|\.env[^/]*|[^/]*\.(pem|key|p12|pfx)|id_(rsa|dsa|ecdsa|ed25519)[^/]*|"
                          r"\.netrc|\.git-credentials|\.pgpass|Keychains)(/|$)", re.I)


def suggest(tool: str, inp: dict, cwd: str = "") -> str:
    """The rule pattern offered for "for this chat" and "always": the exact subject, except a wildcard over the
    arguments of a command on the short read-only list (`git status *`, `ls *`)."""
    subj = subject(tool, inp, cwd)
    if tool == "Bash":
        words = _argv(subj)
        if not words or not _read_only(words) or _globs(subj):
            return subj
        head = words[:2] if words[0] == "git" else words[:1]
        return " ".join(head) + " *"
    return subj


def _server_configs(cwd: str, home: Path | None) -> list[dict]:
    """The MCP server tables the agent CLI may load: practorum's connectors (enabled ones), the folder's .mcp.json and
    the user's ~/.claude.json (that folder's servers, then their own)."""
    def servers(path: Path, *keys: str) -> dict:
        try:
            got = json.loads(path.read_text())
        except (OSError, ValueError):
            return {}
        for k in keys:
            got = got.get(k) if isinstance(got, dict) else None
        got = got.get("mcpServers") if isinstance(got, dict) else None
        return got if isinstance(got, dict) else {}
    real = os.path.realpath(cwd) if cwd else ""
    state = home / ".practorum" if home else Path(os.environ.get("PRACTORUM_STATE") or Path.home() / ".practorum")
    home = home or Path.home()
    connectors = {n: c for n, c in servers(state / "connectors.json").items()
                  if isinstance(c, dict) and c.get("disabled") is not True}
    return [connectors, servers(Path(cwd or ".") / ".mcp.json"), servers(home / ".claude.json", "projects", cwd),
            servers(home / ".claude.json", "projects", real), servers(home / ".claude.json")]


def server_hash(tool: str, cwd: str = "", home: Path | None = None) -> str:
    """What an "always allow" rule for an MCP tool is bound to: a hash of its server's whole config (how it starts,
    its env and headers). "" for a tool that is not an MCP tool. "unknown" when no server, or more than one config,
    could own the tool: a rule then holds for nothing."""
    if not tool.startswith("mcp__"):
        return ""
    shapes = set()
    for table in _server_configs(cwd, home):
        for name, cfg in table.items():
            # the CLI names a tool mcp__<server>__<tool>, with characters outside [A-Za-z0-9_-] in the name made _
            if isinstance(cfg, dict) and tool.startswith("mcp__" + re.sub(r"[^A-Za-z0-9_-]", "_", str(name)) + "__"):
                shapes.add(json.dumps({k: v for k, v in cfg.items() if k != "disabled"}, sort_keys=True))
    if len(shapes) != 1:
        return "unknown"
    return hashlib.sha256(shapes.pop().encode()).hexdigest()


def rule_matches(rule: dict, tool: str, inp: dict, cwd: str = "", home: Path | None = None) -> bool:
    """A rule covers a call of its tool whose subject equals its pattern, or fits it where `*` stands for any text.

    A too broad rule (see `too_broad`) covers nothing. A wildcard covers only a plain shell command: one that
    parses, with no operators (; && | > $( ) ...), whose program does not run project code (see RUNNERS) and,
    for a command of the read-only list, whose arguments keep it read-only, with no file name pattern the shell
    would still fill in (see `_globs`). "git status *" also covers plain
    "git status". Path subjects are real paths (symlinks and .. resolved).
    """
    if not isinstance(rule, dict) or rule.get("tool") != tool:
        return False
    if tool.startswith("mcp__"):   # an approval holds only for the server config it was given for
        bind = server_hash(tool, cwd, home)
        if rule.get("bind") != bind or bind in ("", "unknown"):
            return False
    pat, subj = str(rule.get("pattern") or ""), subject(tool, inp, cwd)
    if too_broad(tool, pat):
        return False
    if subj == pat:
        return True
    if "*" not in pat:
        return False
    if tool == "Bash" and not _plain(subj):
        return False
    if pat.endswith(" *") and subj == pat[:-2]:
        return True
    return re.fullmatch(".*".join(map(re.escape, pat.split("*"))), subj, re.S) is not None


def load_rules(path: str | Path) -> list[dict]:
    try:
        got = json.loads(Path(path).read_text()).get("rules")
    except (OSError, ValueError, AttributeError):
        return []
    return [r for r in got if isinstance(r, dict)] if isinstance(got, list) else []


def shown(rec: dict) -> str:
    """A short code of what a question shows. The agent can write in its question log, so an answer that names the code
    of another text or command than the one that waits here counts as none."""
    return hashlib.sha256(json.dumps([rec.get(k) for k in ("text", "kind", "tool", "input", "options", "hidden")],
                                     sort_keys=True).encode()).hexdigest()[:16]


class Asker:
    def __init__(self, dir: str | Path, log: str | Path, tag: dict | None = None,
                 timeout: float = 1800.0, poll: float = 1.0, max_questions: int = 0, rules: str | Path | None = None,
                 cwd: str = "", memory: bool = False, propose: bool = False, risk_based: bool = False,
                 sure_reads: bool = True, own: list[str] | None = None):
        self.dir = Path(dir)
        self.risk_based = risk_based   # a call that surely only reads passes; a delete or an unreadable shell line always asks
        self.sure_reads = sure_reads   # off in someone else's checkout: there even a sure read asks
        self.own = own or []   # the computer-use tools the engine gave this turn: the app asks about each of their acts itself
        self.memory, self.propose = memory, propose   # the automation tools (see the module doc)
        # a chat's saved rules (`rules`, the app's chat-permissions.json), then its own; a build names none and
        # reads none: its ask rules must reach the user, never a chat's "always allow"
        self.rules = [Path(rules), self.dir / "permissions.json"] if rules else []
        self.cwd = cwd or os.getcwd()   # where the agent works: relative paths in its tool calls start there
        self.answers = Path(dir) / "answers"
        self.left = max_questions or None   # questions it may still ask; None: no limit
        self.log = Path(log)
        self.tag = tag or {}
        self.timeout, self.poll = timeout, poll
        self.pending: set[str] = set()
        self.closed = False
        self.lock = threading.Lock()

    def append(self, rec: dict) -> None:
        data = (json.dumps({"ts": _now(), **self.tag, **rec}) + "\n").encode()
        fd = os.open(self.log, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
        try:
            os.write(fd, data)   # one append: lines the engine writes to the same log never interleave
        finally:
            os.close(fd)

    def ask(self, text: str, **extra) -> str | None:
        """Log the question and wait for its answer file; None when nobody answered in time."""
        qid = "q-" + secrets.token_hex(6)
        with self.lock:   # with close(): a question that comes after it would stay open for ever
            if self.closed:
                return None
            self.pending.add(qid)
            rec = {"event": "question", "id": qid, "text": text, **extra}
            self.append(rec)
        path = self.answers / f"{qid}.json"
        end = time.monotonic() + self.timeout
        while True:
            try:
                got = json.loads(path.read_text())
                answer = got.get("text")
                answer = answer if isinstance(answer, str) and got.get("shown", shown(rec)) == shown(rec) else ""
            except (OSError, ValueError, AttributeError):
                answer = None   # not answered yet (the app writes the file in one rename)
            if answer is not None or time.monotonic() >= end:
                break
            time.sleep(max(0.0, min(self.poll, end - time.monotonic())))
        with self.lock:
            if qid not in self.pending:   # closed meanwhile
                return answer
            self.pending.discard(qid)
            self.append({"event": "answer", "id": qid, "text": answer} if answer is not None else
                        {"event": "answer", "id": qid, "text": "", "timeout": True})
        return answer

    def post(self, text: str, **extra) -> None:
        """Log a question the agent does not wait on: it stays open, and its answer reaches the agent as a message."""
        self.append({"event": "question", "id": "q-" + secrets.token_hex(6), "text": text, "wait": False, **extra})

    def close(self) -> None:
        """The agent is gone: close the questions it still waited on, so none stays open."""
        with self.lock:
            self.closed = True
            for qid in sorted(self.pending):
                self.append({"event": "answer", "id": qid, "text": "", "closed": True})
            self.pending.clear()


def _text(t: str, error: bool = False) -> dict:
    return {"content": [{"type": "text", "text": t}], **({"isError": True} if error else {})}


def _short(v):
    if isinstance(v, str):
        return v if len(v) <= _CUT else v[:_CUT] + f"… ({len(v) - _CUT} more characters)"
    if isinstance(v, dict):
        return {k: _short(x) for k, x in v.items()}
    if isinstance(v, list):
        return [_short(x) for x in v[:50]]
    return v


def call_tool(asker: Asker, name: str, args: dict) -> dict:
    if name == "ask_user":
        question = str(args.get("question") or "").strip()
        if not question:
            return _text("ask_user needs a question", error=True)
        options = args.get("options") if isinstance(args.get("options"), list) else []
        options = [str(o).strip() for o in options if str(o).strip()][:10]
        with asker.lock:
            if asker.left is not None:
                if asker.left <= 0:
                    return _text(NO_MORE)
                asker.left -= 1
        extra: dict = {"options": options}
        if str(args.get("context") or "").strip():
            extra["context"] = str(args["context"]).strip()[:_CUT]
        if str(args.get("recommended") or "").strip() in options:
            extra["recommended"] = str(args["recommended"]).strip()
        if args.get("wait") is False and asker.propose:   # a run has no way to send a later answer
            asker.post(question, **extra)
            return _text(ASKED)
        return _text(asker.ask(question, **extra) or NO_ANSWER)
    if name == "approve":
        tool = str(args.get("tool_name") or "tool")
        inp = args.get("input") if isinstance(args.get("input"), dict) else {}
        if _short(inp) != inp:   # the user must see all of what would run, so a cut input is never approved
            return _text(json.dumps({"behavior": "deny", "message": "This input is too large to show the user for "
                                     "approval; do it in smaller steps."}))
        if asker.risk_based and asker.sure_reads and surely_reads(tool, inp, asker.cwd):
            asker.append({"event": "notice", "kind": "permission", "text": f"Allowed {tool}: it only reads (risk-based approvals)"})
            return _text(json.dumps({"behavior": "allow", "updatedInput": inp}))
        # risk-based: a delete, or a shell line that is not one plain safe command, never passes on a saved rule
        risky = asker.risk_based and (risk(tool, inp, asker.cwd) == "deletes" or (tool == "Bash" and not _plain(subject(tool, inp))))
        for i, f in enumerate([] if risky else asker.rules):   # the user's saved rules, then this chat's own
            hit = next((r for r in load_rules(f) if rule_matches(r, tool, inp, asker.cwd)), None)
            if hit:
                asker.append({"event": "notice", "kind": "permission", "text": f"Allowed {tool} by a rule "
                              f"{'saved for good' if i == 0 else 'of this chat'}: {hit.get('pattern') or '*'}"})
                return _text(json.dumps({"behavior": "allow", "updatedInput": inp}))
        extra = {"bind": server_hash(tool, asker.cwd)} if tool.startswith("mcp__") else {}
        # the chat keeps this card, and a text to type may be a password; the card says that it hides something
        shown = inp
        if tool in asker.own:
            shown, extra["hidden"] = {}, True
        answer = asker.ask(f"Allow {tool}?", kind="permission", tool=tool, input=shown,
                           risk=risk(tool, shown, asker.cwd), pattern=suggest(tool, shown, asker.cwd),
                           subject=subject(tool, shown, asker.cwd), **extra)
        said = (answer or "").strip()
        if said.lower() == "allow":
            decision = {"behavior": "allow", "updatedInput": inp}
        else:   # the shape the claude CLI expects from a permission prompt tool
            decision = {"behavior": "deny", "message": "No answer from the user, so it was not allowed." if not said
                        else "The user denied this." if said.lower() == "deny" else f"The user denied this: {said}"}
        return _text(json.dumps(decision))
    if name in ("remember", "report_outcome", "publish_dashboard", "save_state") and asker.memory:
        if name == "save_state":
            state = args.get("state")
            if not isinstance(state, dict) or len(json.dumps(state)) > STATE_MAX:
                return _text(f"save_state needs one JSON object of at most {STATE_MAX // 1000} KB", error=True)
            asker.append({"event": "automation_state", "state": state})
            return _text("Saved; the next run of this automation gets it.")
        if name == "remember":
            note = " ".join(str(args.get("note") or "").split())[:500]
            if not note:
                return _text("remember needs a note", error=True)
            asker.append({"event": "automation_note", "text": note})
            return _text("Saved; the next run of this automation reads it.")
        if name == "report_outcome":
            outcome = str(args.get("outcome") or "")
            if outcome not in ("did_work", "no_op", "failed"):
                return _text("outcome is did_work, no_op or failed", error=True)
            asker.append({"event": "automation_outcome", "outcome": outcome, "why": " ".join(str(args.get("why") or "").split())[:300]})
            return _text(f"Recorded: {outcome}.")
        html = str(args.get("html") or "")
        if not html.strip() or len(html.encode()) > DASHBOARD_MAX:
            return _text("publish_dashboard needs an HTML page of at most 512 KB", error=True)
        asker.append({"event": "automation_dashboard", "html": html})
        return _text("Published; the user sees it on the automation's dashboard.")
    if name == "propose_automation" and asker.propose:
        got = {k: " ".join(str(args[k]).split()) if k != "brief" else str(args[k]).strip()
               for k in _PROPOSAL if isinstance(args.get(k), (str, int, float)) and str(args[k]).strip()}
        got = {k: v[:_PROPOSAL[k]] for k, v in got.items()}
        got.update({k: args[k] for k in ("body", "ask") if isinstance(args.get(k), bool)})
        if isinstance(args.get("per_hour"), int):
            got["per_hour"] = args["per_hour"]
        if not re.match(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$", got.get("name", "")):
            return _text("name: letters, digits, '.', '_' or '-', no spaces", error=True)
        if got.get("kind") not in _KINDS or not got.get("brief"):
            return _text(f"give a kind ({', '.join(_KINDS)}) and a brief", error=True)
        pid = "p-" + secrets.token_hex(6)
        asker.append({"event": "proposal", "kind": "automation", "id": pid, "automation": got})
        return _text(f"Proposed the automation {got['name']}. Nothing is saved yet: the user reviews it in a card, "
                     "may change it, and saves it only if they agree.")
    return _text(f"unknown tool {name}", error=True)


def handle(asker: Asker, msg: dict) -> dict:
    """The JSON-RPC reply to one request."""
    method, params = msg.get("method"), msg.get("params") or {}
    if method == "initialize":
        result = {"protocolVersion": params.get("protocolVersion") or "2025-06-18",
                  "capabilities": {"tools": {}}, "serverInfo": {"name": "practorum", "version": "1"}}
    elif method == "tools/list":
        result = {"tools": TOOLS + (MEMORY_TOOLS if asker.memory else []) + (PROPOSE_TOOLS if asker.propose else [])}
    elif method == "tools/call":
        result = call_tool(asker, str(params.get("name") or ""),
                           params.get("arguments") if isinstance(params.get("arguments"), dict) else {})
    elif method == "ping":
        result = {}
    else:
        return {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": f"no method {method}"}}
    return {"jsonrpc": "2.0", "id": msg["id"], "result": result}


def serve(asker: Asker, inp=None, out=None, handler=None) -> None:
    """Answer JSON-RPC requests line by line; `handler` replaces this server's tools (practorum/desk_mcp.py)."""
    inp, out = inp or sys.stdin, out or sys.stdout
    handler = handler or (lambda msg: handle(asker, msg))
    lock = threading.Lock()

    def send(reply: dict) -> None:
        with lock:
            out.write(json.dumps(reply) + "\n")
            out.flush()

    def answer(msg: dict) -> None:
        try:
            send(handler(msg))
        except (OSError, ValueError):
            pass   # the agent went away

    for line in inp:
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        if not isinstance(msg, dict) or msg.get("id") is None:
            continue   # a notification (initialized, cancelled): nothing to reply
        if msg.get("method") == "tools/call":   # a question waits; pings and other calls go on meanwhile
            threading.Thread(target=answer, args=(msg,), daemon=True).start()
        else:
            answer(msg)
    asker.close()


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="ask_mcp", description="MCP server: the agent asks the user")
    p.add_argument("--dir", required=True, help="folder whose answers/<id>.json hold the answers")
    p.add_argument("--log", required=True, help="JSONL record log the questions and answers go to")
    p.add_argument("--tag", default="{}", help="JSON object added to every record (e.g. the feature)")
    p.add_argument("--timeout", type=float, default=1800.0, help="seconds to wait for an answer")
    p.add_argument("--max", type=int, default=0, help="most questions ask_user may ask (0: no limit)")
    p.add_argument("--rules", default="", help="a chat's saved permission rules (chat-permissions.json); "
                                                "none: no rule answers for the user (builds)")
    p.add_argument("--cwd", default="", help="the agent's working folder (default: this process's)")
    p.add_argument("--memory", action="store_true", help="offer remember / report_outcome / publish_dashboard (automation runs)")
    p.add_argument("--propose", action="store_true", help="offer propose_automation (chats)")
    p.add_argument("--own", default="", help="comma-separated names of the app's computer-use tools in this turn: a card hides what they carry")
    p.add_argument("--risk-based", action="store_true", help="a call that surely only reads passes without a question")
    p.add_argument("--no-sure-reads", action="store_true", help="with --risk-based: no call passes as a sure read (untrusted folders)")
    a = p.parse_args(argv)
    tag = json.loads(a.tag)
    asker = Asker(a.dir, a.log, tag if isinstance(tag, dict) else {}, a.timeout, max_questions=a.max, rules=a.rules or None,
                  cwd=a.cwd, memory=a.memory, propose=a.propose, risk_based=a.risk_based,
                  sure_reads=not a.no_sure_reads, own=[t for t in a.own.split(",") if t])

    def stop(*_):   # stopped with the run or chat: close what waits, then go
        asker.close()
        os._exit(0)
    signal.signal(signal.SIGTERM, stop)
    serve(asker)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
