"""The team's rules on this computer: which apply to a run, and what is still missing before it may start.

The app gets the rules signed from the server, checks the signature and keeps them in `<state>/team-rules.json`
(desktop/src-tauri/src/team.rs). Here they are only read: the standard library has no Ed25519, and the code is open, so this is
no lock against the owner of the computer (docs/teams.md). What it does promise: rules that are damaged, too old or not there
although the team has some never count as "no rules". Then no run starts.

    python3 -m practorum.team   (for the app) stdin {"salt", "repos": [folder], "command"} -> {"ids": {folder: [hash]}, "shell"}
"""
from __future__ import annotations
import base64
import hashlib
import json
import re
import subprocess
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path
from urllib.parse import urlsplit

from . import gitutil, providers, risk
from .contract import Check
from .worker import state_dir

KEYS = {"budget_usd", "checks", "merge_approval", "other_vendor"}
COMMAND = re.compile(r"[!-~](?:[ -~]{0,498}[!-~])?")   # as the server takes them: one line of signs that all show
RENEW = "open the app while you are online and signed in, then start again"
# hosts that a git service also answers on, for networks that close the ssh port
_SAME_HOST = {"ssh.github.com": "github.com", "altssh.gitlab.com": "gitlab.com", "altssh.bitbucket.org": "bitbucket.org"}
_MAKERS = [(re.compile(rf"\b({names})", re.I), maker) for names, maker in (
    ("claude|anthropic|fable|opus|sonnet|haiku", "Anthropic"), (r"gpt|openai|codex|o\d", "OpenAI"), ("grok|x-ai", "xAI"),
    ("gemini|gemma", "Google"), ("mistral|codestral|devstral", "Mistral"), ("llama", "Meta"), ("qwen|qwq", "Alibaba"),
    ("deepseek", "DeepSeek"), ("kimi|moonshot", "Moonshot"), ("glm", "Zhipu"))]
_CLI_MAKER = {"claude-code": "Anthropic", "codex": "OpenAI", "grok": "xAI"}


@dataclass
class Team:
    """The rules for one repo. `problem`: why no run may start here; the rest then says nothing."""
    org: str = ""
    version: int = 0
    sha256: str = ""         # of the rules' text as the server signed it
    merge_approval: str = "off"
    budget_usd: float = 0.0
    other_vendor: bool = False
    commands: list[str] = field(default_factory=list)   # the checks that must pass before any merge
    waiting: list[str] = field(default_factory=list)    # those of them the user has not accepted yet
    note: str = ""
    problem: str = ""

    def checks(self, fid: str, checks: list[Check], folder: bool = False) -> list[Check]:
        """A feature's checks with the team's of today. One the plan has already is not run twice, unless the run works in a
        `folder` of the repo: there the plan's own runs in that folder and the team's at the top."""
        own = [c for c in checks if not c.params.get("team")]
        have = set() if folder else {c.params.get("command") for c in own if c.kind == "tests_pass"}
        return own + [Check(id=f"{fid}-team-{n}", kind="tests_pass", params={"command": cmd, "team": True})
                      for n, cmd in enumerate(self.commands, 1) if cmd not in have]

    def text(self) -> str:
        """What applies, in one line for the run's log; "" when the team asks for nothing here."""
        parts = [f"these checks must pass before a merge: {', '.join(self.commands)}" if self.commands else "",
                 "the reviewer is from another vendor than the builder" if self.other_vendor else "",
                 {"high": "a risky change waits for your yes", "always": "every change waits for your yes"}.get(self.merge_approval, ""),
                 f"a run costs at most ${self.budget_usd:.2f}" if self.budget_usd else ""]
        said = "; ".join(p for p in parts if p)
        return f"rules of your team (version {self.version}): {said}" if said else ""


def stricter(own: str, team: str) -> str:
    """The stricter of two answers to "ask before a merge". One that is not known asks every time, so it stays."""
    return max(own, team, key=risk.APPROVALS.index) if own in risk.APPROVALS else own


def maker(engine) -> str:
    """Who makes the model an engine works with; "" when its name does not say so (a model source of the user's own)."""
    model = str(getattr(engine, "_source", None) or getattr(engine, "model", None) or "")
    source, _, rest = model.partition("/")
    if model.startswith("@"):
        if (providers.PROVIDERS.get(source[1:]) or {}).get("kind") in ("bedrock", "vertex"):
            return "Anthropic"
        model = rest
    known = next((m for pattern, m in _MAKERS if pattern.search(model)), "")
    return known or ("" if source.startswith("@") else _CLI_MAKER.get(engine.name, engine.name))


def vendor_problem(builder, reviewer) -> str:
    """Why this pair breaks the rule that another vendor reviews; "" when it does not."""
    fix = "choose a builder and a reviewer of two vendors, then start again"
    if reviewer is None:
        return f"your team asks for a reviewer from another vendor than the builder, and this run has none: {fix}"
    one, two = maker(builder), maker(reviewer)
    if not one or not two:
        return f"your team asks for a reviewer from another vendor, and the model name of the {'reviewer' if one else 'builder'} does not say who makes it: {fix}"
    return f"your team asks for a reviewer from another vendor, and both models are by {one}: {fix}" if one == two else ""


def _host(host: str) -> str:
    """The real host behind an ssh alias (`Host work` in ~/.ssh/config)."""
    try:
        r = subprocess.run(["ssh", "-G", "--", host], capture_output=True, text=True, timeout=5, stdin=subprocess.DEVNULL)
        host = next((ln.split()[1] for ln in r.stdout.splitlines() if ln.startswith("hostname ")), host)
    except (OSError, ValueError, IndexError, subprocess.SubprocessError):
        pass
    return host


def addresses(url: str) -> list[str]:
    """`host/path` of a remote, in small letters, the same for https and ssh: the best one first, and for an ssh alias also
    as it is written. Nothing for a folder on this computer."""
    scp = re.fullmatch(r"(?:[^@/:]+@)?([^/:@]+):(?!//)(.+)", url)
    try:
        parts = urlsplit(url)
        host, path = scp.groups() if scp else (parts.hostname or "", parts.path)
    except ValueError:
        return []
    if not scp and parts.scheme not in ("https", "http", "ssh", "git", "git+ssh", "ssh+git") or not host:
        return []
    path = re.sub(r"/+", "/", path).strip("/").removesuffix(".git").rstrip("/")
    hosts = [_host(host), host] if scp or "ssh" in parts.scheme else [host]
    return list(dict.fromkeys(f"{_SAME_HOST.get(h.lower(), h.lower())}/{path.lower()}" for h in hosts)) if path else []


def repo_ids(repo: str | Path, salt: str) -> list[str]:
    """How the team's rules may name this repo: a hash of each remote's address, `origin` first. The server never sees more."""
    r = gitutil.run(repo, "remote", "-v")
    rows = [ln.split("\t", 1) for ln in r.stdout.splitlines() if "\t" in ln] if r.returncode == 0 else []
    urls = [re.sub(r" \((fetch|push)\)( \[.*\])?$", "", rest) for _, rest in sorted(rows, key=lambda x: x[0] != "origin")]
    found = dict.fromkeys(a for u in urls for a in addresses(u))
    return [hashlib.sha256(f"{salt}\n{a}".encode()).hexdigest() for a in found]


def accept_id(org: str, repo: str, command: str) -> str:
    """What the user says yes to: this command of this team for this repo. A change of any of them asks again."""
    return hashlib.sha256(f"{org}\n{repo}\n{command}".encode()).hexdigest()


def load(repo: str | Path) -> Team:
    """The rules for a run in `repo`. Never raises: what is wrong is the result's `problem`."""
    file = state_dir() / "team-rules.json"
    try:
        if not file.exists():
            try:
                due = json.loads((state_dir() / "account.json").read_text()).get("teamRules") is True
            except (OSError, ValueError, AttributeError):   # nobody is signed in
                due = False
            return Team(problem=f"your team has rules and they are not on this computer: {RENEW}" if due else "")
        body = json.loads(file.read_text(encoding="utf-8"))["token"].split(".")[1]
        p = json.loads(base64.urlsafe_b64decode(body + "=" * (-len(body) % 4)))
        if p["typ"] != "team_rules" or not isinstance(p["rules"], str):
            raise ValueError("not team rules")
        if p["exp"] <= time.time():
            return Team(problem=f"the rules of your team on this computer are too old, so there may be newer ones: {RENEW}")
        rules = json.loads(p["rules"])
        if set(rules) != KEYS:
            return Team(problem="your team has a rule that this version of Practorum does not know: update the app, then start again")
        if rules["merge_approval"] not in risk.APPROVALS or not isinstance(rules["other_vendor"], bool):
            raise ValueError("unknown value")
        usd = rules["budget_usd"]
        if isinstance(usd, bool) or not isinstance(usd, (int, float)) or not usd >= 0:
            raise ValueError("unknown value")
        wanted = [(str(c["repo"]), str(c["command"])) for c in rules["checks"]]
        if not all(COMMAND.fullmatch(c) for _, c in wanted):   # what the user is shown must be what runs
            raise ValueError("a command with signs that do not show")
        named = any(r for r, _ in wanted)
        ids = repo_ids(repo, str(p["salt"])) if named else []
        mine = [(r, c) for r, c in wanted if not r or r in ids]
        accepted = _accepted()
        return Team(org=str(p["org"]), version=int(p["version"]), sha256=hashlib.sha256(p["rules"].encode()).hexdigest(),
                    merge_approval=rules["merge_approval"], budget_usd=float(usd), other_vendor=rules["other_vendor"],
                    commands=list(dict.fromkeys(c for _, c in mine)),
                    waiting=list(dict.fromkeys(c for r, c in mine if accept_id(str(p["org"]), r, c) not in accepted)),
                    note="" if ids or not named else "this repo has no remote address, so only the team's rules for every repo apply here")
    except Exception as e:   # any wrong shape, also one of a file that somebody edited
        return Team(problem=f"the rules of your team on this computer cannot be read ({type(e).__name__}): {RENEW}")


def _accepted() -> set[str]:
    try:
        return set(json.loads((state_dir() / "team-accepted.json").read_text())["commands"])
    except (OSError, ValueError, KeyError, TypeError):
        return set()   # nothing is accepted: it asks again


def main() -> int:
    from .validator import shell_syntax
    ask = json.loads(sys.stdin.read())
    print(json.dumps({"ids": {r: repo_ids(r, ask["salt"]) for r in ask.get("repos") or []},
                      "shell": shell_syntax(ask.get("command") or "")}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
