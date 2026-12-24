"""The runner: a plain, dependency-aware scheduler that drives one run.

Deliberately auditable control flow (the 'thinking' lives in the engine). It
plans, then works features in parallel batches: every feature whose dependencies
have landed builds at once, each in its own isolated git worktree. A feature is
merged only when its validator passes and the checks of the features already
landed still pass on the merged result; merges are serialized so main stays
consistent. Attempt limit per feature, hard budget over the whole run. Every
way a run can end leaves one `run_done` or `run_failed` record.

Isolated-worktree parallelism is the edge over a shared-worktree runner: two
workers never see each other's half-built tree.
"""
from __future__ import annotations
import contextlib
import copy
import json
import os
import shutil
import sys
import threading
import time
import unicodedata
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path

from . import audit, connectors, gateway, gitutil, managed, procs, runsecrets
from . import readiness as ready
from . import risk, tester_apps
from . import sandbox as sandboxing
from . import services, team, team_library
from .budget import Budget, BudgetExceeded
from .contract import Contract, Feature, Check, safe_id
from .engine import UsageLimit
from .engine.cli_agent import handoff_text
from .evidence import record_merge, replanned
from .space import ContextSpace, merge_answer, write_atomic
from .tree import SessionTree
from .wsl import MARK
from .worker import run_worker, work_names, work_prefix, setup_worktree
from .validator import (validate_feature, write_state, run_judge, run_check, run_user_tests, shell_syntax,
                        run_issue_review, keep_screenshots, fails_before, evidence_file)


@dataclass
class Report:
    status: str                      # done | failed | awaiting_approval | awaiting_ack
    space: str
    features: list[dict] = field(default_factory=list)
    failed_feature: str | None = None
    reason: str | None = None
    budget_remaining: dict | None = None


class AwaitingApproval(Exception):
    """The plan is ready; the run stops here until the user approves it."""
    def __init__(self, commands: list[str], user_tests: dict | None = None):
        super().__init__("awaiting approval")
        self.commands = commands
        self.user_tests = user_tests or {}   # the scenarios a tester will try, shown with the plan


class AwaitingAck(Exception):
    """Every feature landed, but builders left work undone that the user has not acknowledged yet."""


class RunFailed(Exception):
    """Ends the run with a reason the user can act on; `feature` is the one at fault, if any."""
    def __init__(self, reason: str, feature: str | None = None):
        super().__init__(reason)
        self.reason, self.feature = reason, feature


class RuleStop(RunFailed):
    """A rule of the team, or a setting of the user's organization, does not let the run go on (`rule`: which, for the audit line)."""
    def __init__(self, rule: str, reason: str):
        super().__init__(reason)
        self.rule = rule


def _line(text) -> str:
    """Any message as one line, short enough to show in the app."""
    return " ".join(str(text).split())[:400]


def _notes(contract: Contract | None, space=None) -> list[dict]:
    """What the builders of the landed features left undone or found, for the user to read at the end.

    A left-undone note has a `key` (`<feature>.<n>`) and whether the user acknowledged it (the app writes
    `ack/<key>` in the run folder)."""
    out = []
    for f in (contract.features if contract else []):
        if f.status != "validated":
            continue
        for k in ("left_undone", "issues_found", "verification", "tests_added", "skill_feedback"):
            for n, t in enumerate(f.handoff.get(k, [])):
                note = {"feature": f.id, "kind": k, "text": t}
                if k == "left_undone":
                    key = f"{f.id}.{n}"
                    note.update(key=key, acked=bool(space and (space.root / "ack" / key).exists()))
                out.append(note)
    return out


def _write_pid(root: Path) -> None:
    # run.pid is the Windows app's own there (its wsl.exe, wsl.py): the Linux pid goes beside it
    # whole at once: the app wrote its number there already, and shows a run whose file is empty as failed
    write_atomic(root / ("run.pid.wsl" if os.environ.get(MARK) else "run.pid"), str(os.getpid()))


def _subfolder(repo: Path, workdir: str) -> bool:
    """Is `workdir` a folder inside the repo (relative, no `..`, not the repo itself, not through a link out)?"""
    if not workdir or os.path.isabs(workdir) or ".." in Path(workdir).parts:
        return False
    root = os.path.realpath(repo)
    full = os.path.realpath(os.path.join(root, workdir))
    return os.path.commonpath([root, full]) == root and full != root and os.path.isdir(full)


PLAN_QUESTION_WAIT = 300   # seconds the planner waits for each answer (3 questions at most)


def _clarifications(log: Path) -> list[dict]:
    """The planner's questions with the user's answers ("" when none came), from its ask log."""
    try:
        recs = [json.loads(ln) for ln in log.read_text().splitlines() if ln.strip()]
    except (OSError, ValueError):
        return []
    said = {r.get("id"): str(r.get("text") or "") for r in recs if r.get("event") == "answer"}
    return [{"question": str(r.get("text") or ""), "answer": said.get(r.get("id"), "")}
            for r in recs if r.get("event") == "question"]


def _int(v) -> int:
    """A count saved in the run's settings; 0 for anything that is not a whole number of at least 0."""
    return v if isinstance(v, int) and not isinstance(v, bool) and v >= 0 else 0


def _spent(space) -> tuple[float, bool]:
    """The cost in USD the usage records of a run folder add up to, and whether a part of it is an estimate."""
    total, estimated = 0.0, False
    for d in (space.sessions.iterdir() if space.sessions.is_dir() else []):
        try:
            used = [r for r in space.read_records(d.name) if r.get("event") == "usage"]
            total += sum(float(r.get("cost_usd") or 0) for r in used)
            estimated |= any(r.get("cost_estimated") is True for r in used)
        except (OSError, ValueError, TypeError):
            continue
    return total, estimated


def _evidence(space, name: str) -> Path:
    """A new folder in the run's evidence/ for one round of checks (a check's output, service logs, screenshots)."""
    base = space.root / "evidence" / (safe_id(name) or "checks")
    p, k = base, 2
    while p.exists():
        p, k = base.with_name(f"{base.name}-{k}"), k + 1
    p.mkdir(parents=True)
    return p


def _commands(features, final=()) -> list[str]:
    """The commands the checks of `features` (and the whole-repo checks) run on this machine: what the user approves."""
    return list(dict.fromkeys(str(c.params.get("command", "")) for c in [c for f in features for c in f.checks]
                              + list(final) if c.kind == "tests_pass"))


def _approved(records: list[dict]) -> tuple[bool, set[str]]:
    """(was a plan of this run approved, the commands of the plans that were). A plan is approved by the resume
    that follows its `plan_ready` (`approve`); the newest one, when it still waits, by the call that reads this."""
    ever, commands, waiting = False, set(), None
    for r in records:
        e = r.get("event")
        if e == "plan_ready":
            waiting = [str(c) for c in r.get("commands") or []]
        elif e == "resume_start" and waiting is not None:
            ever, commands, waiting = True, commands | set(waiting), None
        elif e in ("run_done", "run_failed", "plan_revise"):   # rejected, or planned again
            waiting = None
    if waiting is not None:
        ever, commands = True, commands | set(waiting)
    return ever, commands


def _waiting(records: list[dict]) -> bool:
    """Does the run wait for its plan's approval: is a `plan_ready` its newest outcome?"""
    ends = ("plan_ready", "run_done", "run_failed", "resume_start", "plan_revise", "notes_pending")
    return next((r.get("event") for r in reversed(records) if r.get("event") in ends), None) == "plan_ready"


def never_approved(records: list[dict]) -> bool:
    """Is the run's newest plan one the user was asked about and has not said yes to (it waits, or was rejected)?"""
    return next((r["event"] for r in reversed(records) if r.get("event") in ("plan_ready", "resume_start")), None) == "plan_ready"


def _answer(file: Path, commit: str) -> tuple[dict | None, str]:
    """(the user's answer to a merge, or None when there is none that counts; why the one there does not count)."""
    try:
        got = json.loads(file.read_text())
    except FileNotFoundError:
        return None, ""
    except (OSError, ValueError):
        got = None
    if not (isinstance(got, dict) and isinstance(got.get("ok"), bool) and isinstance(got.get("note", ""), str)
            and isinstance(got.get("commit"), str)):
        return None, "the answer file is damaged"
    if got["commit"] != commit:
        return None, f"it is for another version of the change ({_line(got['commit'])[:12]}, not {commit[:12]})"
    return got, ""


def _folded(path) -> str:
    """One spelling for all names that are the same file on a disk which ignores letter case and how an accent is written."""
    return unicodedata.normalize("NFD", unicodedata.normalize("NFD", str(path)).casefold())


def _behind_link(repo: Path, root: Path) -> bool:
    """Does a run folder inside `repo` go through a link there (a `.practorum` the repo made a link)?"""
    top, here = os.path.realpath(repo), Path(os.path.abspath(root))
    inside = next((p for p in (here, *here.parents) if os.path.realpath(p) == top), None)
    return inside is not None and os.path.realpath(here) != os.path.join(top, here.relative_to(inside))


def _own_files(files: list[risk.Change], repo: Path, space) -> list[str]:
    """The changed paths that are in a run folder (this run's, or any `.practorum`): a merge would write there, outside
    the sandbox, what the engine reads as the user's answers and settings. `.practorum/qa.md` is the repo's own."""
    try:
        here = _folded(space.root.resolve().relative_to(repo.resolve())) + "/"
    except ValueError:
        here = ".practorum/"
    return [p for c in files for p in (c.path, c.old) if p and p != ".practorum/qa.md"
            and (".practorum" in _folded(p).split("/") or f"{_folded(p)}/".startswith(here))]


def _persist(space, contract) -> None:
    """Refresh both state files so `status` reflects commits and check results."""
    contract.save(space)
    write_state(space, contract.features)


def _normalize_ids(contract: Contract, taken: set[str] | None = None) -> None:
    """Make planner ids safe for branch names and paths, and unique (also against `taken`); deps follow."""
    taken = set(taken or ())
    renamed: dict[str, str] = {}
    for n, f in enumerate(contract.features, 1):
        base = safe_id(f.id) or f"f{n}"
        new, k = base, 2
        while new in taken:
            new, k = f"{base}-{k}", k + 1
        taken.add(new)
        renamed.setdefault(f.id, new)   # a dep on a duplicated id means its first holder
        f.id = new
    for f in contract.features:
        f.deps = [renamed.get(d) or safe_id(d) for d in f.deps]


class Practorum:
    origin = "terminal"   # where the user's answer to a plan came from, for the audit lines: app | phone | terminal

    def __init__(self, repo: str | Path, engine, *, space_root: str | Path,
                 validator_engine=None, planner_engine=None, budget: Budget | None = None,
                 max_attempts: int = 3, max_parallel: int = 4,
                 author: str = "Practorum <practorum@localhost>", config: dict | None = None,
                 limit_wait: float = 900.0, limit_margin: float = 60.0, max_pauses: int = 8,
                 sandbox: bool = True, questions: bool = False, readiness: str = "off", require_e2e: bool = False,
                 worktree_profile: str = "", block_tests: bool = False, block_notes: bool = False,
                 proceed: bool = False, workdir: str = "", skip_user_tests: bool = False, approve_plan: bool = False,
                 merge_approval: str = "off"):
        self.config = config or {}               # saved with the run, so `approve` can continue it
        self.approve_plan = approve_plan         # the run was started to stop at its plan: nothing builds unapproved
        self.team = team.load(repo)              # the rules of the user's team, if there is one: the stricter one counts
        self.merge_approval = team.stricter(merge_approval, self.team.merge_approval)   # wait for the user's yes before a merge: off | high (risk) | always
        self.skip_user_tests = skip_user_tests   # the plan's user tests are not tried (a notice says so)
        self.worktree_profile = worktree_profile  # the worktree setup profile ("" the repo's default)
        self.require_e2e = require_e2e           # a plan needs a user test or a whole-repo check
        self.questions = questions               # the app watches: the planner may ask the user first
        self.readiness = readiness               # the gate before the first build: block | warn | off
        self.block_tests = block_tests           # the gate also blocks on a failing test command, not only on one that cannot run
        self.proceed = proceed                   # "Build anyway": this resume passes a gate that blocked
        self.block_notes = block_notes           # the run ends only once the user acknowledged each left-undone note
        self.workdir = workdir.strip("/")        # the run's working folder in the repo ("" = the repo root)
        self.sandbox = sandbox or managed.load().boxed   # builds, setup and check commands may write only in their worktree
        self.repo = Path(repo)
        self.engine = engine                     # worker (builder) engine
        self.validator_engine = validator_engine  # judge engine; ideally a different model
        self.planner_engine = planner_engine or engine   # the builder's CLI, maybe another model or effort
        if hasattr(self.planner_engine, "require_e2e"):   # the planner is told, and a plan without one fails
            self.planner_engine.require_e2e = require_e2e
        self.space_root = Path(space_root)
        self.budget = budget or Budget()
        cap = self.team.budget_usd
        self._team_cap = cap > 0 and (not self.budget.max_usd or cap < self.budget.max_usd)
        if self._team_cap:
            self.budget.max_usd = cap
        self.max_attempts = max_attempts
        self.max_parallel = max(1, max_parallel)
        if hasattr(engine, "parallel"):   # builders are told how many share the Mac
            engine.parallel = self.max_parallel
        self.author = author
        self.limit_wait = limit_wait       # how long to pause on a usage limit that gave no reset time
        self.limit_margin = limit_margin   # extra wait after a stated reset time (clocks differ)
        self.max_pauses = max_pauses       # a limit read from error text can be wrong: never pause forever
        self._pauses = 0
        self._limited: dict[str, UsageLimit] = {}   # features of this batch that hit a usage limit
        self._secret: set[str] = set()   # features of this batch whose commit the secret scan stopped
        self._contract: Contract | None = None
        self._replanned: set[str] = set()   # features re-planned, or made by a re-plan, in this run
        self._approved: set[str] | None = None   # with approval on, the commands the user approved
        self._asks: dict[str, dict] = {}   # features whose merge waits for the user: the (base, commit) shown
        self._branch = ""   # the branch the run merges into: the one checked out when it started

    def run(self, brief: str, approve: bool = False) -> Report:
        """Plan and build. With `approve`, stop after the plan and wait for the user's go-ahead."""
        if self.merge_approval != "off" and _behind_link(self.repo, self.space_root):
            return Report("failed", str(self.space_root), reason=_line(
                f"the run folder {self.space_root} is behind a link in the repo, where another program could write your "
                "yes to a merge: remove the link, or turn off ask before merge"))
        try:
            self.space_root.mkdir(parents=True, exist_ok=True)
            _write_pid(self.space_root)   # first: until it is there the app shows the folder as a failed run
            space = ContextSpace.create(self.space_root, {"engine": self.engine.name, **self.config})
        except OSError as e:   # no folder, so nowhere to leave a record
            return Report("failed", str(self.space_root),
                          reason=_line(f"cannot create the run folder {self.space_root}: {e}"))
        return self._guarded(space, "planner",
                             lambda tree, orch: self._plan(space, tree, orch, brief, approve))

    def resume(self, space_dir: str | Path) -> Report:
        """Continue a stopped run: keep validated features, retry the rest."""
        space = ContextSpace(space_dir)
        if not space.root.is_dir():
            return Report("failed", str(space.root), reason=f"run folder not found: {space.root}")
        return self._guarded(space, "planner (resume)",
                             lambda tree, orch: self._resume(space, tree, orch))

    def _guarded(self, space, title: str, body) -> Report:
        """Run `body`; every way out leaves one terminal record and no work checkouts."""
        self._contract = None
        self._replanned = set()
        self._approved = None
        self._asks = {}
        self._ended = "failed"   # why the run did not finish, one word for the audit line
        orch = "orchestrator"   # used only when the session tree itself cannot be written
        reason = feature = waiting = None
        acking = False
        try:
            _write_pid(space.root)
            self._tell(space, "run.started", more=lambda: {**self._facts(), "again": title != "planner"})
            for marker in ("run.stopped", "run.pause"):   # a resumed run is neither stopped nor paused
                (space.root / marker).unlink(missing_ok=True)
            space.stamp_engine()   # the engine that works on it now, also for a run an older engine started
            tree = SessionTree(space.root / "tree.json")
            orch = tree.add(role="orchestrator", title=title)
            self.budget.start()
            self._space = space
            self._no_price_said = False
            gitutil.keep(space.root)   # the worktrees in it, those of an earlier process too, are judged by this
            self.budget.used_usd, self.budget.estimated = _spent(space)   # what this run folder already cost (planning, earlier builds)
            # and the steps it used: a resume goes on counting (only the time budget starts again)
            self.budget.used_steps = _int((space.meta() or {}).get("used_steps"))
            self.budget.on_steps = lambda n: space.update_meta(used_steps=n)
            space.on_record = lambda rec: self._count(rec, space, orch)
            runsecrets.tell(lambda rec: space.append_record(orch, rec), bool(self.sandbox and sandboxing.kind()))
            for text in connectors.LEFT_OUT:
                space.append_record(orch, {"event": "warning", "text": text})
            self._team_rules(space, orch)
            why = gitutil.blocker(self.repo)
            if why:
                raise RunFailed(f"{why}, then start again")
            try:
                services.load(self.repo)
            except ValueError as e:   # the same file for every build: the run fails once, not each attempt
                raise RunFailed(f"{e}: fix it, then start again") from None
            if self.workdir and not _subfolder(self.repo, self.workdir):
                raise RunFailed(f"the working folder {self.workdir!r} is not a folder inside {self.repo}")
            meta, self._branch = space.meta() or {}, gitutil.current_branch(self.repo)
            if meta.get("branch") not in (None, "", "HEAD"):   # HEAD: an older engine started it on no branch
                self._branch = str(meta["branch"])
            else:
                space.update_meta(branch=self._branch)
            body(tree, orch)
        except AwaitingApproval as e:
            waiting = {"commands": e.commands, **({"user_tests": e.user_tests} if e.user_tests else {})}
        except AwaitingAck:
            acking = True
        except RunFailed as e:
            reason, feature = e.reason, e.feature
            if isinstance(e, RuleStop):
                self._ended = "rule"
                self._stopped(space, e.rule)
        except BudgetExceeded as e:   # a resume counts the cost and the steps so far again, but starts a new time budget
            self._ended = "budget"
            if "cost" in str(e) and self._team_cap:
                self._stopped(space, "budget_usd")
            reason = (f"{e}: this is the most your team lets a run cost" if "cost" in str(e) and self._team_cap else
                      f"{e}: raise --budget-usd, then resume" if "cost" in str(e) else
                      f"{e}: the steps used so far still count, so raise the step cap (--budget-steps), then resume"
                      if "step" in str(e) else
                      f"{e}: resume to go on with a new time budget, or raise --budget-seconds")
        except gitutil.GitError as e:
            reason, self._ended = str(e) if isinstance(e, gitutil.Moved) else f"git error: {e}", "git"
        except KeyboardInterrupt:
            reason = self._ended = "interrupted"
        except Exception as e:
            self._ended = "error"
            reason = f"unexpected error: {type(e).__name__}: {e}"
        reason = _line(reason) if reason is not None else None
        contract = self._contract
        space.on_record = None   # the records below are written whatever the budget says
        self._discard(space, contract)
        try:
            if contract is not None:
                for f in contract.features:
                    if f.status in ("building", "validating"):   # cut off mid-build: resume starts it again
                        f.status = "pending"
                _persist(space, contract)
        except OSError:
            pass   # the terminal record below matters more than the state files
        try:
            for rec in gateway.opening.used() if gateway.opening else []:
                space.append_record(orch, rec)
            if waiting is not None:   # a plan waits again (a re-plan brought new commands): the app shows it again
                (space.root / "run.approved").unlink(missing_ok=True)
            space.append_record(orch, {"event": "plan_ready", **waiting} if waiting is not None else
                                {"event": "notes_pending", "notes": _notes(contract, space)} if acking else
                                {"event": "run_done", "notes": _notes(contract, space)} if reason is None else
                                {"event": "run_failed", "reason": reason, "feature": feature})
        except OSError:
            pass   # nowhere left to write; the report still carries the reason
        status = ("awaiting_approval" if waiting is not None else "awaiting_ack" if acking
                  else "done" if reason is None else "failed")
        self._tell(space, "run.ended", {"done": "ok", "failed": "failed"}.get(status, "waiting"),
                   **({"why": self._ended} if status == "failed" else {}), usd=round(self.budget.used_usd, 2))
        return Report(status, str(space.root),
                      features=self._summ(contract) if contract else [],
                      failed_feature=feature, reason=reason,
                      budget_remaining=self.budget.remaining())

    def _tell(self, space, what: str, result: str = "ok", more=dict, **details) -> None:
        """An audit line about this run, where the company wants them; `more` gives details that take work. It never ends the run."""
        try:
            if audit.on():
                audit.line(what, audit.repo_name(self.repo), result, run=audit.run_name(space.root), **details, **more())
        except Exception as e:
            print(f"an audit line was not kept ({what}): {type(e).__name__}", file=sys.stderr)

    def _facts(self) -> dict:
        """What the audit line of a start says about the run: how it is set up, nothing of what it is about."""
        def agent(e) -> dict | None:
            return {"agent": e.name, "vendor": team.maker(e)} if e else None
        return {"builder": agent(self.engine), "reviewer": agent(self.validator_engine),
                "sandbox": bool(self.sandbox and sandboxing.kind()), "merge_approval": self.merge_approval,
                "automation": bool(self.config.get("automation")), "team_rules": self.team.version}

    def _stopped(self, space, rule: str) -> None:
        """An audit line: a rule stopped this run, or a change in it. Never which command or change."""
        audit.line("rule.stopped", rule, "refused", run=audit.run_name(space.root), repo=audit.repo_name(self.repo),
                   team=self.team.org, team_rules=self.team.version)

    def _team_check_failed(self, f: Feature) -> bool:
        return any(c.status == "fail" and c.params.get("command") in self.team.commands for c in f.checks if c.kind == "tests_pass")

    def _team_rules(self, space, orch: str) -> None:
        """Before anything is planned or built: the settings of this computer allow a run, and the team's rules are there, fit this run,
        and hold no command the user has not seen. What applies goes into the log."""
        rules = self.team
        if rules.problem:
            raise RuleStop("team_rules", rules.problem)
        if why := managed.load().write(bool(self.sandbox and sandboxing.kind())):
            raise RuleStop("HighestAccessLevel", why)
        if rules.waiting:
            raise RuleStop("checks", "your team added a check that would run on this computer, and you have not accepted it yet: "
                           f"{', '.join(f'`{c}`' for c in rules.waiting)}. Look at it in Settings › Account, then start again")
        shell = next((c for c in rules.commands if shell_syntax(c)), None)
        if shell:
            raise RuleStop("checks", f"the team's check `{shell}` needs a shell, and check commands run without one: ask the team's "
                           "owner to change it")
        if rules.other_vendor and (why := team.vendor_problem(self.engine, self.validator_engine)):
            raise RuleStop("other_vendor", why)
        for text in filter(None, (rules.text(), rules.note)):
            space.append_record(orch, {"event": "notice", "kind": "team_rules", "text": text})

    @staticmethod
    def _planned(features, final_checks=()) -> None:
        """Only the runner marks a check as the team's: a plan that says so of its own gets no say in what was accepted."""
        for c in [*(c for f in features for c in f.checks), *final_checks]:
            c.params.pop("team", None)

    def _discard(self, space, contract: Contract | None) -> None:
        """Remove the run's work checkouts and branches, but those of a merge that waits for the user: a resume asks again."""
        try:   # no contract: the run ended before it read its plan
            features = (contract or Contract.from_json(space.get_document("features.json"))).features
        except (OSError, ValueError, KeyError, TypeError):
            features = []
        keep = {work_names(space, f.id, f.attempts)[1].name for f in features if f.status == "merge_waiting"}
        wts = space.root / "worktrees"
        if not keep:
            return gitutil.discard_run(self.repo, wts, work_prefix(space))
        for wt in sorted(wts.iterdir()) if wts.is_dir() else []:
            if wt.name not in keep:
                gitutil.discard_work(self.repo, wt, work_prefix(space) + wt.name)

    def _count(self, rec: dict, space, orch: str) -> None:
        """Each record of the run: its cost counts at once, and once the cost cap is passed the next record of any
        agent stops it (its sink raises, and the CLI is stopped), not only the next stage."""
        if rec.get("event") == "usage":
            self.budget.add_cost(rec.get("cost_usd"), rec.get("cost_estimated") is True)
            if rec.get("no_price") and self.budget.max_usd and not self._no_price_said:
                self._no_price_said = True
                space.append_record(orch, {"event": "warning", "text":
                                           f"no price for {rec['no_price']}: the dollar limit cannot stop this run"})
        self.budget.check_cost()

    def _on_branch(self, feature: str | None = None) -> None:
        """The run merges only into the branch it started on: a checkout switched meanwhile ends it."""
        now = gitutil.current_branch(self.repo)
        if now != self._branch:
            raise RunFailed(f"the checkout {self.repo.resolve()} is on {'a detached HEAD' if now == 'HEAD' else now} "
                            f"now, but this run merges into {self._branch}: switch back (`git switch {self._branch}`), "
                            "then resume", feature)

    def revise(self, space_dir: str | Path, feedback: str) -> Report:
        """Plan again for a plan that waits, with the user's requested changes; it waits again."""
        space = ContextSpace(space_dir)
        return self._guarded(space, "planner (revise)",
                             lambda tree, orch: self._revise(space, tree, orch, feedback))

    def _revise(self, space, tree, orch, feedback: str) -> None:
        try:
            old = Contract.from_json(space.get_document("features.json"))
        except (OSError, ValueError, KeyError, TypeError):
            raise RunFailed("nothing to revise: the run has no plan yet")
        space.append_record(orch, {"event": "plan_revise", "feedback": _line(feedback)})
        self._tell(space, "plan.rejected", **{"from": self.origin}, changes_asked=True)
        shown = "\n".join(f"- {f.id}: {f.description} (checks: "
                          + ", ".join(f"{c.kind} {json.dumps(c.params)}" for c in f.checks if c.kind != "judge") + ")"
                          for f in old.features)
        answered = "".join(f"- {c['question']} {c['answer'] or '(no answer)'}\n" for c in old.clarifications)
        request = (f"{old.brief}\n\n" + (f"The user answered these questions before:\n{answered}\n" if answered else "")
                   + f"You proposed this plan before:\n{shown}\n\n"
                   f"The user reviewed it and asks for these changes:\n{feedback.strip()}\n\n"
                   "Write the complete new plan with those changes.")
        self._plan(space, tree, orch, request, approve=True, keep_brief=old.brief, clarified=old.clarifications)

    def _plan(self, space, tree, orch, brief: str, approve: bool = False, keep_brief: str | None = None,
              clarified: list[dict] | None = None) -> None:
        space.append_record(orch, {"event": "plan_start", "brief": keep_brief or brief})
        if keep_brief is None:   # planning counts as a step; a revision the user asked for does not
            self.budget.spend()
        planner, asked = self.planner_engine, space.sessions / orch / "ask.jsonl"
        if self.questions and keep_brief is None and hasattr(planner, "ask"):
            planner = copy.copy(planner)   # its questions go to this session, where the app shows them
            planner.ask = {"dir": str(space.root), "log": str(asked), "tag": {"role": "planner"},
                           "max": 3, "timeout": PLAN_QUESTION_WAIT}
        while True:
            try:
                contract = planner.plan(brief, cwd=self._at(self.repo), sink=lambda ev: space.append_record(orch, ev))
                break
            except UsageLimit as e:
                self._wait_out(space, orch, e)
            except BudgetExceeded:
                raise
            except Exception as e:
                raise RunFailed(f"planning error: {e}")
        _normalize_ids(contract)
        self._planned(contract.features, contract.final_checks)
        if keep_brief is not None:
            contract.brief = keep_brief   # a revision keeps the user's own brief, not the revision request
        contract.clarifications = (clarified or []) + _clarifications(asked)
        space.append_record(orch, {"event": "plan_done",
                                   "features": [f.id for f in contract.features]})
        # a plan that cannot work, or lacks its end-to-end check, fails now and is not kept: no resume can build it
        self._require_checks(contract.features, contract.final_checks)
        self._require_e2e(contract)
        self._contract = contract
        contract.save(space)
        if approve:
            raise AwaitingApproval(_commands(contract.features, contract.final_checks), contract.user_tests)
        self._schedule(space, tree, orch, contract, set())

    def _resume(self, space, tree, orch) -> None:
        try:
            contract = Contract.from_json(space.get_document("features.json"))
        except (OSError, ValueError, KeyError, TypeError):
            raise RunFailed(f"nothing to resume: {space.documents / 'features.json'} is missing "
                            "or unreadable (the run never finished planning); start a new run")
        self._contract = contract
        for f in contract.features:   # the team's checks of an earlier start: today's come with the next build
            f.checks = [c for c in f.checks if not c.params.get("team") or c.params.get("command") in self.team.commands]
        self._require_e2e(contract)   # a plan kept from before the rule was checked first
        records = space.all_records()
        if self.approve_plan or any(r.get("event") == "plan_ready" for r in records):
            ever, self._approved = _approved(records)
            self._approved |= set(self.team.commands)   # the user accepted each of them by itself
            if not ever or set(_commands(contract.features, contract.final_checks)) - self._approved:
                # never shown, or a command in it never was: it waits for the user's go-ahead first
                raise AwaitingApproval(_commands(contract.features, contract.final_checks), contract.user_tests)
        if _waiting(records):   # this start is the user's yes to the plan
            self._tell(space, "plan.approved", **{"from": self.origin})
        done_ids = {f.id for f in contract.features if f.status == "validated"}
        skipped = {f.id for f in contract.features if f.status == "skipped"}   # the user's choice stands
        asks = {r["feature"]: r for r in records if r.get("event") == "merge_waiting"}   # the newest of each
        again = {f.id: self._work_gone(space, f, asks.get(f.id)) for f in contract.features if f.status == "merge_waiting"}
        for f in contract.features:
            if f.id not in done_ids | skipped and again.get(f.id) != "":   # give unfinished features a clean slate
                f.status, f.attempts = "pending", 0
                f.checks = [c for c in f.checks if c.kind != "judge"]
        space.append_record(orch, {"event": "resume_start", "done": sorted(done_ids)})
        for fid, why in again.items():
            if why:
                space.append_record(orch, {"event": "warning", "feature": fid, "text":
                                           f"{fid} waited for your yes to merge and is built again: {why}"})
            else:
                self._ask(space, orch, asks[fid])
        self._schedule(space, tree, orch, contract, done_ids | skipped)

    def _ask(self, space, orch, rec: dict) -> None:
        """Wait for the user's yes to a merge; `rec` is its `merge_waiting` record, with the change the user is shown."""
        self._asks[rec["feature"]] = {"base": rec["base"], "commit": rec["commit"]}
        space.append_record(orch, {k: v for k, v in rec.items() if k != "ts"})

    def _work_gone(self, space, f: Feature, rec: dict | None) -> str:
        """Why the finished work of a feature that waited for the user cannot wait on ("" when it can)."""
        branch, wt = work_names(space, f.id, f.attempts)
        if not rec or not (wt / ".git").is_file():
            return "its finished work is no longer there"
        passed = {c.params.get("command") for c in f.checks if c.kind == "tests_pass" and c.status == "pass"
                  and (c.params.get("team") or not self.workdir)}
        by_other = any(c.kind == "judge" and c.status == "pass" and (m := c.params.get("makers")) and all(m) and m[0] != m[1] for c in f.checks)
        if set(self.team.commands) - passed or (self.team.other_vendor and not by_other):
            return "your team's rules changed meanwhile, and it has not passed them"
        try:   # back to what the user was shown: a run that ended after a yes may have moved it up already
            gitutil._git(wt, *gitutil.NO_HOOKS, "reset", "--hard", rec["commit"])
            on = gitutil._git(self.repo, "rev-parse", f"refs/heads/{branch}")
        except gitutil.GitError as e:
            return _line(e)
        return "" if on == rec["commit"] else "its work branch is gone"

    def _answered(self, space, orch, remaining) -> list[tuple[Feature, bool, str]]:
        """The merges the user answered, as `_build_validate` gives its results. The answer file stays until the
        answer was carried out, so a run that ends in between still has it after a resume."""
        out = []
        for fid, ask in self._asks.items():
            file = merge_answer(space.root, fid)
            got, why = _answer(file, ask["commit"])
            if why:
                space.append_record(orch, {"event": "warning", "feature": fid,
                                           "text": f"an answer to the merge of {fid} is ignored: {why}"})
                file.unlink(missing_ok=True)
            elif got:
                note = got.get("note", "").strip()
                space.append_record(orch, {"event": "merge_answer", "feature": fid, "ok": got["ok"], "note": note})
                ask["from"] = got.get("from") if got.get("from") in ("app", "phone") else "terminal"
                if not got["ok"]:
                    self._tell(space, "merge.rejected", "refused", commit=ask["commit"], **{"from": ask["from"]})
                out.append((remaining[fid], got["ok"], "" if got["ok"] else
                            "the user looked at the change and sent it back" + (f": {note}" if note else "")))
        return out

    def _await_answer(self, space, remaining) -> None:
        """Nothing is left to build: wait until the user answers, skips a feature or pauses. Not budget time."""
        files = [space.root / "run.pause", *(merge_answer(space.root, i) for i in self._asks),
                 *(space.root / "skip" / i for i in remaining)]
        with self.budget.held():
            while not any(f.exists() for f in files):
                time.sleep(0.2)

    def _schedule(self, space, tree, orch, contract, done_ids) -> None:
        """Build, gate and merge until every feature landed; raises RunFailed otherwise."""
        repo_lock = threading.Lock()   # guards worktree_add on the shared repo
        remaining = {f.id: f for f in contract.features if f.id not in done_ids}
        # a repair made for a failed user test may have no checks: the milestone check after it is its test
        self._require_checks([f for f in remaining.values() if "repair" not in f.spec], contract.final_checks)
        conflicts: dict[str, int] = {}   # rebuilds forced by a merge conflict; not attempts
        max_conflicts = len(contract.features)   # each round lands at least one, so real work stays under this
        if self.sandbox and not sandboxing.kind():
            # bwrap there but refused its namespace (Ubuntu 24.04+ without the .deb's AppArmor profile): Settings has the fix
            why = ("bwrap cannot make its namespace here (Settings › Tools shows the one command that allows it)"
                   if sys.platform.startswith("linux") and shutil.which(sandboxing.bwrap()) else "no sandbox on this system (sandbox-exec or bwrap)")
            space.append_record(orch, {"event": "warning", "text": f"{why}: "
                                       "the build agent and the check commands can write outside their worktree"})
        elif self.sandbox and (note := sandboxing.open_note("run")):
            space.append_record(orch, {"event": "warning", "text": note})
        self._on_branch()
        if self.readiness in ("block", "warn") and remaining:
            self._readiness(space, orch, contract)
        # a run cut off at a milestone's check (or failed in it) runs that check first: its features already landed
        passed = {r.get("milestone") for r in space.all_records() if r.get("event") == "milestone_check" and r.get("ok")}
        for m in dict.fromkeys(f.milestone for f in contract.features):
            if m not in passed and any(g.status == "validated" for g in contract.features if g.milestone == m):
                failed = self._milestone_check(space, orch, contract, m, done_ids, remaining)
                if failed:
                    raise failed

        def limit(f: Feature) -> int:
            return self.max_attempts + conflicts.get(f.id, 0)

        order = list(dict.fromkeys(f.milestone for f in contract.features if f.milestone))

        def started(f: Feature) -> bool:   # a milestone starts once every earlier one has landed
            earlier = set(order[:order.index(f.milestone)]) if f.milestone else set()
            return all(g.id in done_ids for g in contract.features if g.milestone in earlier)

        while remaining:
            if (space.root / "run.pause").exists():   # Pause: builds in flight have landed; start no new ones
                self._hold(space, orch, {"reason": "paused by you"}, None)
            self._skip(space, orch, contract, remaining, done_ids)
            if not remaining:
                break
            results = self._answered(space, orch, remaining)   # first what the user answered, then new builds
            ready = [f for f in remaining.values()
                     if not results
                     and f.status in ("pending", "failed")
                     and f.attempts < limit(f)
                     and all(d in done_ids for d in f.deps) and started(f)]
            if not ready and not results and self._asks:
                self._await_answer(space, remaining)
                continue
            if not ready and not results:
                # deadlock: everything left waits on a dependency that will never land
                stuck = next((i for i in sorted(remaining) if any(d not in done_ids for d in remaining[i].deps)),
                             sorted(remaining)[0])
                missing = [d for d in remaining[stuck].deps if d not in done_ids]
                raise RunFailed(f"{stuck} is blocked: its dependency {', '.join(missing)} is not "
                                "in the plan or never landed; fix the plan's deps and start again",
                                stuck)

            base = gitutil.head(self.repo)   # all workers in this batch branch off here
            if ready:
                # no more than the steps left, charged together: a batch-mate the cap leaves out is not charged, and
                # when none fits the cap stops the run having charged nothing
                batch = ready[:max(1, min(self.max_parallel, self.budget.max_steps - self.budget.used_steps))]
                self._on_branch()
                self.budget.spend(len(batch))    # one step per attempt, charged up front
                for f in batch:
                    f.status = "building"
                    space.append_record(orch, {"event": "spawn", "feature": f.id,
                                               "attempt": f.attempts + 1})

                # build + validate the batch in parallel (isolated worktrees)
                with ThreadPoolExecutor(max_workers=len(batch)) as ex:
                    results = list(ex.map(
                        lambda f: self._build_validate(f, base, space, tree, orch, repo_lock),
                        batch))
                self.budget.check()   # the builds may have used up the time

            # merge passed features one at a time; retry or fail the rest
            failed: RunFailed | None = None   # raised only after the whole batch is handled
            ask = False   # a re-plan brought a command the user has not approved
            for f, ok, reason in results:
                branch, worktree = work_names(space, f.id, f.attempts)
                conflict = False
                answered = f.id in self._asks   # the user said yes (ok) or no to this merge
                answer_from = self._asks.get(f.id, {}).get("from", "")
                if (space.root / "skip" / f.id).exists():   # skipped while it built: its work is dropped, never merged
                    self._limited.pop(f.id, None)
                    gitutil.discard_work(self.repo, worktree, branch)
                    lim_branch, lim_tree = work_names(space, f.id, f.attempts + 1)
                    gitutil.discard_work(self.repo, lim_tree, lim_branch)
                    f.status = "pending"
                    continue
                if ok:
                    self.budget.check()
                    before = gitutil.head(self.repo)
                    conflict, reason = self._land(f, base, branch, worktree, contract, orch)
                    if f.id in self._asks:   # it waits for the user, the first time or again
                        continue
                    if answered:
                        merge_answer(space.root, f.id).unlink(missing_ok=True)
                    if not reason:
                        landed = [g for g in contract.features if g.status == "validated"]
                        f.status = "validated"
                        done_ids.add(f.id)
                        remaining.pop(f.id, None)
                        try:   # first: a stop while the record is signed ends the run right after it
                            space.append_record(orch, {"event": "merged", "feature": f.id,
                                                       "commitId": f.commit_id,
                                                       "head": gitutil.head(self.repo)})   # what the run's diff ends at
                        finally:
                            signed = record_merge(
                                space, self.repo, f, before=before, branch=branch, landed=landed,
                                commands_approved=self._approved is not None and set(_commands([f])) <= self._approved,
                                builder=self.engine, reviewer=self.validator_engine,
                                approved_by_user=True if answered else None, rules=self.team)
                            with gitutil._stop_waits():
                                self._tell(space, "merge", more=lambda: self._merge_facts(contract, f, answer_from, signed))
                            gitutil.discard_work(self.repo, worktree, branch)
                        failed = failed or self._milestone_check(space, orch, contract, f.milestone,
                                                                 done_ids, remaining)
                        _persist(space, contract)
                        continue
                if f.id in self._limited:   # the plan's limit, not the feature: no attempt, no step
                    f.status = "pending"
                    self.budget.refund()
                    lim_branch, lim_tree = work_names(space, f.id, f.attempts + 1)   # the attempt that was cut off
                    gitutil.discard_work(self.repo, lim_tree, lim_branch)
                    continue
                # failure path: build error, failed checks, failed gate, conflict or a no → discard, retry/fail
                f.status = "failed"
                if self._asks.pop(f.id, None):
                    merge_answer(space.root, f.id).unlink(missing_ok=True)
                gitutil.discard_work(self.repo, worktree, branch)
                if conflict:
                    conflicts[f.id] = conflicts.get(f.id, 0) + 1
                    space.append_record(orch, {"event": "merge_conflict",
                                               "feature": f.id, "detail": reason[:160]})
                    reason = "merge conflict"
                space.append_record(orch, {"event": "feature_failed", "feature": f.id,
                                           "attempt": f.attempts, "reason": reason})
                f.last_failure = ("it conflicted with work merged meanwhile; build it on the current code"
                                  if conflict else reason)
                if f.id in self._secret:
                    self._secret.discard(f.id)
                    failed = failed or RunFailed(reason, f.id)
                elif conflicts.get(f.id, 0) > max_conflicts:
                    failed = failed or RunFailed(
                        f"{f.id} still conflicts with other changes after {max_conflicts} "
                        "rebuilds: split the work so features do not edit the same lines", f.id)
                elif f.attempts >= limit(f):
                    remaining.pop(f.id, None)
                    why = f"{f.id} failed after {self.max_attempts} attempts: {reason}"
                    if "repair" in f.spec:
                        why = f"the whole-repo check after stage {f.spec['repair'] or '(all)'} fails, and its repair " + why
                    # one re-plan per feature, never of a repair or of a re-plan's own features
                    new, err = ((None, "") if failed or f.id in self._replanned or "repair" in f.spec
                                else self._replan(space, orch, contract, f))
                    if new:
                        remaining.update((g.id, g) for g in new)
                        ask = ask or (self._approved is not None and bool(set(_commands(new)) - self._approved))
                    else:
                        failed = failed or RunFailed(why + (f"; re-planning it failed: {err}" if err else ""), f.id)
                _persist(space, contract)
            if failed:
                raise failed
            if ask:   # like the first plan: nothing it brought runs before the user saw it
                raise AwaitingApproval(_commands(contract.features, contract.final_checks), contract.user_tests)
            if self._limited:
                hit = next(iter(self._limited.values()))
                self._limited.clear()
                self._wait_out(space, orch, hit)
        if self.block_notes and any(n["kind"] == "left_undone" and not n["acked"] for n in _notes(contract, space)):
            raise AwaitingAck()   # like a plan that waits: the app acknowledges each note, then resumes the run

    def _merge_facts(self, contract, f: Feature, answer_from: str, signed: dict | None) -> dict:
        """What the audit line of a merge says. A part of the plan is only its number and a check only its kind: their names come from the brief."""
        judge = next((c for c in f.checks if c.kind == "judge"), None)
        result = lambda c: "ok" if c.status == "pass" else "failed"
        checks = [{"kind": c.kind, "team": c.params.get("command") in self.team.commands, "result": result(c)} for c in f.checks if c.kind != "judge"]
        return {"part": contract.features.index(f) + 1, "commit": f.commit_id, "head": gitutil.head(self.repo), "checks": checks[:50], "checks_count": len(checks),
                "builder": self._facts()["builder"],
                "reviewer": {"agent": judge.params["by"], "vendor": judge.params["makers"][1], "result": result(judge)} if judge else None,
                "approved": bool(answer_from), "approved_from": answer_from,
                "commands_approved": self._approved is not None and set(_commands([f])) <= self._approved,
                "team": self.team.org, "team_rules": self.team.version, "record": audit.signed(signed)}

    def _skip(self, space, orch, contract, remaining, done_ids) -> None:
        """Skip the features the user marked (a file `skip/<id>` in the run folder), and those that wait on them.

        Read between batches only, so a feature is never half merged. A skipped feature counts as finished
        for its milestone; what depends on it never builds.
        """
        marked = sorted(p.name for p in (space.root / "skip").glob("*") if p.name in remaining)
        why = {i: None for i in marked}
        grew = True
        while grew:
            more = {g.id: next(d for d in g.deps if d in why) for g in remaining.values()
                    if g.id not in why and any(d in why for d in g.deps)}
            why.update(more)
            grew = bool(more)
        for i, because in why.items():
            f = remaining.pop(i)
            if self._asks.pop(i, None):   # it waited for the user: its finished work goes
                branch, worktree = work_names(space, i, f.attempts)
                gitutil.discard_work(self.repo, worktree, branch)
                merge_answer(space.root, i).unlink(missing_ok=True)
            f.status = "skipped"
            done_ids.add(i)
            space.append_record(orch, {"event": "feature_skipped", "feature": i,
                                       **({"because": because} if because else {})})
        if why:
            _persist(space, contract)

    def _readiness(self, space, orch, contract) -> None:
        """The gate before the first build: tools, a clean checkout, worktree setup, the repo's build, its services,
        the test commands run. "Build anyway" (a resume with `proceed`) passes it once and for the rest of the run."""
        override = space.root / "readiness.override"
        if self.proceed and not override.exists():
            override.write_text(str(int(time.time())))
            space.append_record(orch, {"event": "readiness_override"})
        if override.exists():
            return
        branch, wt = work_names(space, "readiness", 0)
        checks = ready.check(self.repo, wt, branch, ready.plan_commands(contract),
                             [self.engine, self.validator_engine], self.sandbox,
                             record=lambda ev: space.append_record(orch, {**ev, "feature": "readiness"}),
                             logs=_evidence(space, "readiness"), block_tests=self.block_tests, workdir=self.workdir,
                             profile=self.worktree_profile)
        ok = all(c["ok"] for c in checks)
        space.put_document("readiness.json", json.dumps({"ok": ok, "checks": checks, "mode": self.readiness}, indent=2))
        space.append_record(orch, {"event": "readiness", "ok": ok, "mode": self.readiness, "checks": checks})
        if not ok and self.readiness == "block":
            bad = "; ".join(f"{c['name']}: {c['detail']}" for c in checks if not c["ok"])
            raise RunFailed(f"not ready to build: {bad}. Fix it, then resume, or choose Build anyway; to only "
                            "warn, start a new run with the readiness gate set to warn")

    def _milestone_check(self, space, orch, contract, milestone: str, done_ids, remaining) -> RunFailed | None:
        """Once every feature of `milestone` has landed, run the whole-repo checks on the repo head,
        then, when they pass, the milestone's user tests (a tester agent tries each scenario).

        A failure adds one repair feature to the milestone; a failure after the repair ends the run.
        """
        group = [g for g in contract.features if g.milestone == milestone]
        scenarios = contract.user_tests.get(milestone) or []
        if not (contract.final_checks or scenarios) or not all(g.id in done_ids for g in group):
            return None
        self.budget.check()
        name = safe_id(f"check-{milestone or 'all'}")
        branch, wt = work_names(space, name, 0)   # attempt 0: never a feature's build
        bad, logs, tried = [], {}, ""
        try:
            gitutil.discard_work(self.repo, wt, branch)
            gitutil.worktree_add(self.repo, wt, branch, gitutil.head(self.repo))
            note = lambda ev: space.append_record(orch, {**ev, "feature": name, "milestone": milestone})
            setup_worktree(self.repo, wt, note, sandbox=self.sandbox, profile=self.worktree_profile)
            evidence = _evidence(space, name)
            with services.running(self.repo, wt, evidence, note, self.sandbox) as env:
                for c in contract.final_checks:
                    ok, detail = run_check(self._at(wt), c, self.sandbox, env, evidence, root=wt)
                    logs[c.id] = c.log
                    if not ok:
                        bad.append(f"{c.id} ({detail})")
                if scenarios and not bad and self.skip_user_tests:
                    space.append_record(orch, {"event": "notice", "kind": "user_tests_skipped", "milestone": milestone,
                                               "text": f"User tests of {milestone or 'the plan'} skipped: the run was started with them off"})
                elif scenarios and not bad:
                    failed, tried = self._user_tests(space, orch, milestone, scenarios, wt, env, evidence)
                    bad += failed
        except BudgetExceeded:
            raise
        except (OSError, ValueError, RuntimeError) as e:   # worktree setup failed: the check cannot pass
            bad.append(f"setup: {e}")
        finally:
            gitutil.discard_work(self.repo, wt, branch)
        detail = _line("; ".join(bad)) if bad else "passed" + tried
        rec = {"event": "milestone_check", "milestone": milestone, "ok": not bad, "detail": detail,
               **({"logs": logs} if logs else {})}
        if not bad:
            space.append_record(orch, rec)
            return None
        if any(g.spec.get("repair") == milestone for g in contract.features if "repair" in g.spec):
            space.append_record(orch, rec)
            return RunFailed(f"the whole-repo check after stage {milestone or '(all)'} still fails "
                             f"after its repair: {detail}")
        taken = {g.id for g in contract.features}
        fid, k = safe_id(f"fix-{milestone or 'all'}"), 2
        while fid in taken:
            fid, k = safe_id(f"fix-{milestone or 'all'}-{k}"), k + 1
        what = "Make these user scenarios work" if bad[0].startswith("user test") else "Make the whole test suite pass again"
        repair = Feature(id=fid, description=_line(f"{what}: {detail}")[:200],
                         spec={"repair": milestone}, milestone=milestone, last_failure=detail,
                         checks=[Check(id=f"{fid}-{c.id}", kind=c.kind, params=dict(c.params))
                                 for c in contract.final_checks])
        contract.features.append(repair)
        remaining[fid] = repair
        space.append_record(orch, {**rec, "repair": fid})
        return None

    def _user_tests(self, space, orch, milestone: str, scenarios: list[str], root: Path,
                    env: dict | None = None, evidence: Path | None = None) -> tuple[list[str], str]:
        """Let the reviewer (else the builder) try the scenarios in the check worktree `root`; return the failures, and how many
        were not tried, for the check's detail ("": none).

        `env` holds the services' ports; screenshots the tester saved are kept in `evidence`."""
        tester, wt = self.validator_engine or self.engine, self._at(root)
        self.budget.spend()   # one agent session, like a build
        sink = lambda ev: space.append_record(orch, {**ev, "milestone": milestone})
        # an approved or resumed run has it in its engine; what the run folder says can only take the tools away
        auto = (space.meta() or {}).get("automation")
        outside = getattr(tester, "outside", False) or isinstance(auto, dict) and auto.get("outside") is not False
        used, limit, paused, pause = {}, None, False, space.root / "run.pause"
        while True:
            # a job for each try: none is open while the run waits for a usage limit
            with tester_apps.opened("run", tester, repo=self.repo, space=space.root, worktree=gitutil.real(root), outside=outside,
                                    sandbox=self.sandbox, run=self.budget, ports=env) as apps:
                try:
                    limit, paused = None, bool(apps) and apps.refused() == tester_apps.PAUSED and pause.exists()   # before the test began
                    results = [] if paused else run_user_tests(tester, scenarios, wt, self.sandbox, sink=sink, env=env, apps=apps)
                except UsageLimit as e:
                    limit = e
                except BudgetExceeded:
                    raise
                except Exception as e:   # a tester that cannot answer leaves the scenarios unproven
                    ok = None if apps and apps.taken() else False   # it broke off with the tools gone: nothing was tried
                    results = tester_apps.settle([{"scenario": s, "ok": ok, "evidence": _line(f"tester error: {e}")} for s in scenarios], apps)
                finally:   # also when the run is stopped
                    if apps and evidence and apps.private():   # a service's log may hold what the tester sent it; what it still writes goes with the file
                        for log in evidence.glob("service-*.log"):
                            log.unlink(missing_ok=True)
                if apps:
                    # the user paused the run, and the app took the tools away: tried again after Resume, unless all passed
                    paused = paused or not limit and apps.taken() == tester_apps.PAUSED and not all(r["ok"] for r in results or [])
                    did = apps.record(None if limit or paused or used.get("private") else evidence)
                    used = {**({"private": True} if used.get("private") else {}), **did, "apps": tester_apps.together(used.get("apps", []), did["apps"])}
            if limit:
                self._wait_out(space, orch, limit)
            elif paused:
                self._hold(space, orch, {"reason": "paused by you"}, None)
            else:
                break
        if results is None:   # no tester for this engine: nothing was tried
            space.append_record(orch, {"event": "user_test", "milestone": milestone, "ok": True, "skipped": True,
                                       "results": [{"scenario": s, "ok": True, "evidence": "not tried: the engine has no tester"}
                                                   for s in scenarios]})
            return [], ""
        private = used.get("private")   # in one try: the next one may have read what it left in the checkout
        if private:
            results = tester_apps.hide(results)
        failed = [(n, r) for n, r in enumerate(results, 1) if r["ok"] is False]
        untried = [r for r in results if r["ok"] is None]
        shots = keep_screenshots(wt, evidence) if evidence and not private else []
        space.append_record(orch, {"event": "user_test", "milestone": milestone, "ok": not failed,
                                   "by": tester.name, "results": results, **({"screenshots": shots} if shots else {}), **used})
        if untried and len(untried) == len(results):
            space.append_record(orch, {"event": "notice", "kind": "user_tests_not_tried", "milestone": milestone,
                                       "text": f"No user test of {milestone or 'the plan'} was tried: {untried[0]['why']}"})
        tried = f" (user tests: {len(results) - len(failed) - len(untried)} passed, {len(untried)} not tried)" if untried else ""
        return [_line(f"user test {n} failed: {r['scenario']} ({r['evidence']})") for n, r in failed], tried

    def _replan(self, space, orch, contract, f: Feature) -> tuple[list[Feature] | None, str]:
        """Ask the planner once to rewrite a feature that failed, or split it into 1-3 smaller ones.

        Returns (the new features, now in the contract in its place, or None; the error when it failed).
        """
        self._replanned.add(f.id)
        checks = ", ".join(f"{c.kind} {json.dumps(c.params)}" for c in f.checks if c.kind != "judge")
        notes = handoff_text(f)
        others = ", ".join(g.id for g in contract.features if g is not f)
        proved = {a for c in f.checks for a in c.assertions}
        proved = "".join(f"- {a['id']}: {a['text']}\n" for a in contract.assertions if a.get("id") in proved)
        request = (f"{contract.brief}\n\nThe plan for this brief had a feature that failed {f.attempts} times:\n"
                   f"- {f.id}: {f.description} (checks: {checks})\nIts last failure: {f.last_failure}\n"
                   + (f"What its last builder reported:\n{notes}" if notes else "")
                   + (f"Its checks proved these assertions; give the new checks the same ids in `assertions`:\n{proved}"
                      if proved else "")
                   + f"\nRe-plan feature `{f.id}` only: rewrite it, or split it into 1 to 3 smaller features, "
                   "each with its own checks. Write a plan that holds only those features. "
                   + (f"They may depend on these features of the plan: {others}." if others else ""))
        self.budget.spend()   # re-planning counts as a step
        self.planner_engine.built = True   # the repo now holds what builds wrote: its own agent settings do not load
        while True:
            try:
                new = self.planner_engine.plan(request, cwd=self._at(self.repo),
                                               sink=lambda ev: space.append_record(orch, ev)).features
                break
            except UsageLimit as e:
                self._wait_out(space, orch, e)
            except BudgetExceeded:
                raise
            except Exception as e:
                return None, _line(e)
        if not 1 <= len(new) <= 3:
            return None, f"the planner gave {len(new)} features, not 1 to 3"
        self._planned(new)
        _normalize_ids(Contract("", new), taken={g.id for g in contract.features if g is not f})
        try:
            self._require_checks(new)
        except RunFailed as e:
            return None, e.reason
        ids = [g.id for g in new]
        for g in new:
            g.milestone = f.milestone
        for g in contract.features:   # what waited for the old feature now waits for the last new one
            if g is not f:
                g.deps = [ids[-1] if d == f.id else d for d in g.deps]
        i = contract.features.index(f)
        contract.features[i:i + 1] = new
        self._replanned.update(ids)
        space.append_record(orch, {"event": "replan", "feature": f.id, "into": ids})
        return new, ""

    def _wait_out(self, space, orch, e: UsageLimit) -> None:
        """Pause the run until the usage limit lifts, or until the user says "Resume now".

        Nothing is lost: the features that hit the limit build again afterwards, and the paused
        time does not count against the time budget. Stop still ends the run.
        """
        self._pauses += 1
        if self._pauses > self.max_pauses:
            raise RunFailed(f"still at a usage limit after {self.max_pauses} pauses: {_line(str(e))}")
        now = time.time()
        resume_at = max(e.reset_at, now) + self.limit_margin if e.reset_at else now + self.limit_wait
        resume_at = min(resume_at, now + 6 * 3600)   # a reset time far off is more likely misread
        self._hold(space, orch, {"reason": _line(str(e)), "resume_at": round(resume_at),
                                 "raw": e.raw}, resume_at)   # the full error, to check what matched as a limit

    def _hold(self, space, orch, rec: dict, resume_at: float | None) -> None:
        """Wait until `resume_at` (None: until Resume removes run.pause) or run.wake; not budget time."""
        space.append_record(orch, {"event": "run_paused", **rec})
        wake, pause = space.root / "run.wake", space.root / "run.pause"
        with self.budget.held():
            while not wake.exists() and (pause.exists() if resume_at is None else time.time() < resume_at):
                time.sleep(0.2 if resume_at is None else min(2.0, max(0.05, resume_at - time.time())))
        wake.unlink(missing_ok=True)
        if resume_at is None:
            pause.unlink(missing_ok=True)
        space.append_record(orch, {"event": "run_resumed"})

    def _require_e2e(self, contract: Contract) -> None:
        """A plan must try the result as a whole (a user test or a whole-repo check), unless the run allows it."""
        if self.require_e2e and not (contract.final_checks or any(contract.user_tests.values())):
            raise RunFailed("the plan has no end-to-end check (a user test, or a whole-repo check that runs the "
                            "test suite or the app): say in the brief how to try the result, or turn on \"Allow "
                            "plans without an end-to-end check\" (--allow-no-e2e), then start again")

    @contextlib.contextmanager
    def _clean(self, branch: str, worktree: Path, commit: str, record=None, lock=None):
        """A checkout of `commit` beside a build's own `worktree`, so nothing the build left there that git ignores (a cached
        file, agent settings) has a say in what passes. `record`: the repo's worktree setup runs in it and is noted there."""
        branch, wt = f"{branch}-check", worktree.with_name(f"{worktree.name}-check")
        lock = lock or contextlib.nullcontext()
        try:
            with lock:
                gitutil.discard_work(self.repo, wt, branch)   # leftovers of a killed run under the same name
                gitutil.worktree_add(self.repo, wt, branch, commit)
            if record:
                setup_worktree(self.repo, wt, record, sandbox=self.sandbox, profile=self.worktree_profile)
            yield wt
        finally:
            with lock:
                gitutil.discard_work(self.repo, wt, branch)

    def _review_issues(self, feature: Feature, res, space, tree: Path) -> str:
        """The issues the builder found must be handled or harmless: the reviewer (else the builder's engine)
        reads `tree` and confirms each. Returns why the attempt fails, or "" when it may merge."""
        issues = feature.handoff.get("issues_found") or []
        reviewer = self.validator_engine or self.engine
        results = run_issue_review(reviewer, feature, issues, self._at(tree),
                                   sink=lambda ev: space.append_record(res.session_id, {**ev, "feature": feature.id})) if issues else None
        if results is None:
            return ""
        still = [r["issue"] for r in results if not r["ok"]]
        space.append_record(res.session_id, {"event": "issue_review", "feature": feature.id, "by": reviewer.name,
                                             "ok": not still, "results": results})
        return _line("issues the builder found are not handled: " + "; ".join(still)) if still else ""

    def _at(self, checkout) -> Path:
        """Where builders start and checks run in a checkout: the run's working folder, else its root.

        The worktree is always the whole repo (git needs its root); a working folder only moves the starting point,
        and a checkout of a commit that lacks the folder gets it empty."""
        if not self.workdir:
            return Path(checkout)
        root = Path(checkout)
        p = root / self.workdir
        # a build may have made the folder a link: checks run (and may write) there, so it must stay in the checkout
        parts = [root.joinpath(*Path(self.workdir).parts[:i + 1]) for i in range(len(Path(self.workdir).parts))]
        if any(q.is_symlink() for q in parts) or not os.path.realpath(p).startswith(os.path.realpath(root) + os.sep):
            raise RuntimeError(f"the working folder {self.workdir} leads outside the checkout")
        p.mkdir(parents=True, exist_ok=True)
        return p

    @staticmethod
    def _require_checks(features, final=()) -> None:
        features = list(features)
        bare = [f.id for f in features if not f.checks]
        if bare:
            raise RunFailed(f"planner gave feature {', '.join(bare)} no usable checks: every "
                            "feature needs a tests_pass, file_contains or file_equals check; "
                            "say in the brief how to verify it and start again", bare[0])
        for fid, c in [(f.id, c) for f in features for c in f.checks] + [(None, c) for c in final]:
            piece = shell_syntax(str(c.params.get("command", ""))) if c.kind == "tests_pass" else None
            if piece:
                raise RunFailed(f"check {c.id} of {fid or 'the whole-repo checks'} needs a shell ({piece!r} in "
                                f"`{c.params.get('command')}`), and check commands run without one, "
                                "so it can never pass: start again (the planner is told to use one "
                                "plain program with arguments)", fid)

    def _build_validate(self, feature: Feature, base: str, space, tree, orch,
                        repo_lock) -> tuple[Feature, bool, str]:
        """Build and check one feature. An error in any stage fails this attempt, not the run."""
        attempt = feature.attempts + 1
        stage = "worker"
        try:
            # the repo's services run while the agent builds too (on their own ports), and stop before the commit
            build_logs = _evidence(space, f"{feature.id}-a{attempt}-build") if services.load(self.repo) else None
            feature.checks = self.team.checks(feature.id, feature.checks, bool(self.workdir))   # before the build, so that the builder knows them
            skill = feature.spec.get("skill")
            if isinstance(skill, dict) and not team_library.usable(skill):   # the builder's prompt leaves it out too
                space.append_record(orch, {"event": "warning", "feature": feature.id, "text":
                                           f"{feature.id} is built without your team's skill {skill['name']}: its copy here is no longer what you accepted"})
            res = run_worker(feature, repo=self.repo, base=base, space=space, tree=tree,
                             orchestrator_sid=orch, engine=self.engine,
                             attempt=attempt, author=self.author,
                             repo_lock=repo_lock, sandbox=self.sandbox, profile=self.worktree_profile,
                             workdir=self.workdir,
                             services=(lambda wt, note: services.running(self.repo, wt, build_logs, note, self.sandbox))
                             if build_logs else None)
            stage = "validator"
            feature.status = "validating"
            built = res.commit_id or base
            # fresh judge result each attempt
            feature.checks = [c for c in feature.checks if c.kind != "judge"]
            if feature.checks or "repair" not in feature.spec:
                evidence = _evidence(space, f"{feature.id}-a{attempt}")
                note = lambda ev: space.append_record(res.session_id, {**ev, "feature": feature.id})
                with self._clean(res.branch, res.worktree, built, note, repo_lock) as wt, \
                        services.running(self.repo, wt, evidence, note, self.sandbox) as env:
                    passed = validate_feature(feature, self._at(wt), self.sandbox, env, evidence, root=wt)
                # only now, with the services stopped: the old code starts its own. The merge gate does not do this again
                for c in feature.checks if passed else []:
                    if c.kind != "tests_pass" or "fails_before" not in c.params:
                        continue
                    passed, c.detail = fails_before(
                        self.repo, base, built, c, branch=f"{res.branch}-before",
                        worktree=res.worktree.with_name(f"{res.worktree.name}-before"), lock=repo_lock, record=note,
                        evidence=evidence, sandbox=self.sandbox, profile=self.worktree_profile, at=self._at)
                    log = evidence_file(evidence, c, "-before")
                    note({"event": "fails_before", "check": c.id, "ok": passed, "detail": c.detail, "log": str(log)})
                    if not passed:
                        c.status, c.log = "fail", str(log) if log.exists() else c.log
                        break
                if not passed:
                    if self._team_check_failed(feature):
                        self._stopped(space, "checks")
                    return feature, False, _line("checks failed: " + "; ".join(
                        f"{c.id} ({c.detail})" for c in feature.checks if c.status == "fail"))
            stage = "judge" if self.validator_engine is not None else "issue review"
            if self.validator_engine is None and not feature.handoff.get("issues_found"):
                return feature, True, ""
            # a checkout of its own, not the checks': the reviewer reads it outside the sandbox, and a check runs the build's code
            with self._clean(res.branch, res.worktree, built, lock=repo_lock) as wt:
                if self.validator_engine is not None:
                    jok, note = run_judge(self.validator_engine, feature, self._at(wt),
                                          sink=lambda ev: space.append_record(res.session_id, {**ev, "feature": feature.id}))
                    feature.checks.append(Check(id=f"{feature.id}-judge", kind="judge",
                                                params={"by": self.validator_engine.name,
                                                        "makers": [team.maker(self.engine), team.maker(self.validator_engine)]},
                                                status="pass" if jok else "fail", detail=note))
                    space.append_record(res.session_id, {"event": "judge", "feature": feature.id,
                                                         "by": self.validator_engine.name,
                                                         "ok": jok, "note": note})
                    if not jok:
                        return feature, False, _line(f"judge rejected it: {note}")
                stage = "issue review"
                unhandled = self._review_issues(feature, res, space, wt)
            return feature, not unhandled, unhandled
        except UsageLimit as e:
            feature.attempts = attempt - 1   # the plan's limit, not the feature's: the attempt does not count
            self._limited[feature.id] = e
            return feature, False, _line(f"usage limit: {e}")
        except gitutil.SecretFound as e:   # the user decides (Allow once): a rebuild or a new plan would only repeat it
            feature.attempts = attempt
            self._secret.add(feature.id)
            return feature, False, _line(str(e))
        except Exception as e:
            feature.attempts = attempt   # a build that died early still used its attempt
            return feature, False, _line(f"{stage} error: {e}")

    def _land(self, f: Feature, base: str, branch: str, worktree: Path,
              contract: Contract, orch: str) -> tuple[bool, str]:
        """Gate a validated feature on the merged result, then merge it into the repo, or ask the user first.

        Returns (conflict, reason); the reason is empty when the feature landed, or waits for the user (then it is in
        `_asks`). One that is in `_asks` already has the user's yes, for the change it was shown.
        """
        space, shown = self._space, self._asks.pop(f.id, None)
        self._on_branch(f.id)
        base = shown["base"] if shown else base
        tested = bool(shown)   # the gate ran before the user was asked
        while True:
            now = gitutil.head(self.repo)
            if now != base:   # others landed since this build began: test what main will really hold
                try:
                    gitutil.merge_ff_or_noff(worktree, now, f"Update {f.id} to the current base",
                                             author=self.author, ff=True)   # a no-op build just moves up
                except gitutil.GitError as e:
                    return True, _line(e)
            bad: list[str] = []
            if now != base or not tested and any(g.status == "validated" for g in contract.features):   # some check to run again
                evidence = _evidence(space, f"{f.id}-a{f.attempts}-gate")
                note = lambda ev: space.append_record(f.worker_session or "gate", {**ev, "feature": f.id})
                try:
                    with self._clean(branch, worktree, gitutil.head(worktree), note) as wt, \
                            services.running(self.repo, wt, evidence, note, self.sandbox) as env:
                        bad = self._gate(f, self._at(wt), contract, rerun_own=now != base, sandbox=self.sandbox,
                                         env=env, evidence=evidence, root=wt)
                except RuntimeError as e:   # the worktree setup, or a service; a run that is stopping keeps the work
                    if procs.stopping.is_set():
                        raise
                    bad = [str(e)]
            if bad:
                if self._team_check_failed(f):
                    self._stopped(space, "checks")
                return False, _line("merge gate: checks failed on the merged result: " + "; ".join(bad))
            if self.merge_approval == "off" or gitutil.head(self.repo) == now:
                break
            base, tested = now, True   # the branch moved while the gate ran: the user is asked about what will merge
        if self.merge_approval != "off":
            branch = gitutil._git(self.repo, "rev-parse", f"refs/heads/{branch}")   # this very commit is judged and merged
        files = risk.changes(self.repo, now, branch)
        own = _own_files(files, self.repo, space)   # also with "off": another run of this repo may be waiting
        if own:
            return False, _line(f"it changes files in the app's run folder, which no feature may: {', '.join(own)}")
        if self.merge_approval != "off":
            same = shown and risk.same_change(self.repo, (shown["base"], shown["commit"]), (now, branch))
            if files and not same:
                level, reasons = risk.assess(self.repo, now, branch, f, replanned(space, f))
                if shown:   # its answer goes before the new question is there, never an answer to that one
                    merge_answer(space.root, f.id).unlink(missing_ok=True)
                    space.append_record(orch, {"event": "warning", "feature": f.id, "text":
                                               f"{self._branch} moved and the code to merge for {f.id} is no longer what you "
                                               "said yes to: it asks again"})
                if shown or self.merge_approval != "high" or level == "high":
                    f.status = "merge_waiting"   # first: a stop right after the record keeps the work
                    _persist(space, contract)   # before the record: the app shows these check results once it reads it
                    self._ask(space, orch, {"event": "merge_waiting", "feature": f.id, "risk": level, "reasons": reasons,
                                            "files": len(files), "lines": sum(c.lines for c in files),
                                            "base": now, "commit": branch})
                    return False, ""
        try:
            gitutil.merge_ff_or_noff(self.repo, branch,
                                     f"Merge {f.id}: {f.description}", author=self.author)
        except gitutil.MergeInProgress as e:
            raise RunFailed(f"{gitutil.unfinished(self.repo, e.op)}, then resume this run", f.id)
        except gitutil.RepoDirty as e:
            raise RunFailed(f"cannot merge {f.id}: it would overwrite your local changes in "
                            f"{self.repo.resolve()}; commit or stash {', '.join(e.files)} "
                            "(`git stash -u` also takes untracked files), then resume this run",
                            f.id)
        except gitutil.MergeConflict as e:   # the repo moved between the update and the merge
            return True, _line(e)
        return False, ""

    @staticmethod
    def _gate(f: Feature, worktree: Path, contract: Contract, rerun_own: bool, sandbox: bool = False,
              env: dict | None = None, evidence: Path | None = None, root: Path | None = None) -> list[str]:
        """Run the deterministic checks the merged result must keep green; return the failures."""
        own = [c for c in f.checks if c.kind != "judge"]
        landed = [c for g in contract.features if g.status == "validated"
                  for c in g.checks if c.kind != "judge"]

        def key(c: Check) -> tuple[str, str]:
            return c.kind, json.dumps(c.params, sort_keys=True, default=str)
        seen = set() if rerun_own else {key(c) for c in own}   # own checks just passed on this very commit
        bad = []
        for c in (own if rerun_own else []) + landed:
            if key(c) in seen:
                continue
            seen.add(key(c))
            ok, detail = run_check(worktree, c, sandbox, env, evidence if c in own else None, root)
            if c in own:
                c.status, c.detail = ("pass" if ok else "fail"), detail
            if not ok:
                bad.append(f"{c.id} ({detail})")
        return bad

    @staticmethod
    def _summ(contract: Contract) -> list[dict]:
        return [{"id": f.id, "status": f.status, "commit": f.commit_id,
                 "attempts": f.attempts} for f in contract.features]


def reject_plan(space_dir: str | Path, origin: str = "terminal") -> str | None:
    """End a run that waits for approval; `origin`: see Practorum. Returns one error line when it is not waiting."""
    space = ContextSpace(space_dir)
    if not _waiting(space.all_records()):
        return f"{space.root} is not waiting for approval: there is no plan to reject"
    orch = SessionTree(space.root / "tree.json").add(role="orchestrator", title="planner (rejected)")
    space.append_record(orch, {"event": "run_failed", "feature": None,
                               "reason": "plan rejected: nothing was built"})
    repo = (space.meta() or {}).get("repo")
    audit.line("plan.rejected", audit.repo_name(repo) if repo else "", run=audit.run_name(space.root), **{"from": origin}, changes_asked=False)
    return None
