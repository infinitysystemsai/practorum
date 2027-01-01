"""Command line: `practorum run` and `practorum status`."""
from __future__ import annotations
import argparse
import contextlib
import json
import os
import re
import shlex
import signal
import sys
import threading
import time
import unicodedata
from dataclasses import asdict
from pathlib import Path

from . import providers  # noqa: F401  first: takes the model sources' keys out of this process's environment
from . import audit, managed, risk, runsecrets
from .budget import Budget
from .engine import get_engine
from .engine.cli_agent import ANY_EFFORT
from .runner import Practorum, never_approved
from .space import ContextSpace, is_own_run, own_run, remember_run
from .worker import project_repo, state_dir


# the settings of each role (plan, build, review); saved with the run so approve and resume keep them
_ROLE_KEYS = ("engine", "model", "effort", "plan_model", "plan_effort",
              "validator_engine", "validator_model", "validator_effort")
EFFORTS = list(ANY_EFFORT)   # each CLI's own levels (the UI offers those); the engine drops one its CLI lacks


def _engines(c: dict):
    """(builder, planner, reviewer or None) from run settings. Planning uses the builder's CLI.

    The builder gets its inactivity limit; it and the reviewer (the user tests' tester) get the command permission
    rules (a bad rules file raises ValueError).
    """
    from . import permissions
    mcp = c.get("mcp_config") or None
    name = c.get("engine") or "fake"
    engine = get_engine(name, model=c.get("model"), mcp_config=mcp, effort=c.get("effort") or "")
    if hasattr(engine, "idle_timeout"):
        idle = c.get("idle_minutes")
        engine.idle_timeout = 600.0 if idle is None else max(0.0, float(idle)) * 60
    rules = permissions.rules(project_repo(c["repo"]) if c.get("repo") else None)
    planner = get_engine(name, model=c.get("plan_model") or c.get("model"), mcp_config=mcp,
                         effort=c.get("plan_effort") or "")
    if hasattr(planner, "role"):
        planner.role = "plan"
    validator = (get_engine(c["validator_engine"], model=c.get("validator_model"), mcp_config=mcp,
                            effort=c.get("validator_effort") or "") if c.get("validator_engine") else None)
    for e in (engine, validator):   # the reviewer runs the user tests: its commands follow the same rules
        if hasattr(e, "permissions"):
            e.permissions = rules
    from .worker import track_files
    for e in (engine, planner, validator):   # a run a track started reads its shared folder
        if hasattr(e, "outside"):
            e.outside = bool((c.get("automation") or {}).get("outside"))
        if hasattr(e, "read_dirs"):
            e.read_dirs = track_files(str(c.get("track") or ""))
    return engine, planner, validator


def _automation_env(auto) -> None:
    """The builders' memory tools (remember, report_outcome, publish_dashboard; practorum/ask_mcp.py) are on only in
    an automation's run without outside input. The run's saved config says which, so approve and resume keep it."""
    if isinstance(auto, dict) and auto.get("name") and not auto.get("outside"):
        os.environ["PRACTORUM_AUTOMATION"] = str(auto["name"])
    else:
        os.environ.pop("PRACTORUM_AUTOMATION", None)


def _new_run_folder(parent: Path) -> Path:
    """A new `run-<time>` folder; a second run started in the same second gets `-2` (and so on), never the first's."""
    stamp = time.strftime("%Y%m%d-%H%M%S")
    for n in range(1, 1000):
        p = parent / (f"run-{stamp}" + (f"-{n}" if n > 1 else ""))
        try:
            p.mkdir(parents=True)
            return p
        except FileExistsError:
            continue
    raise RuntimeError(f"no new run folder under {parent}")


def _cmd_run(a: argparse.Namespace) -> int:
    brief = sys.stdin.read() if a.brief == "-" else Path(a.brief).read_text()
    from .worker import with_profile_prompt
    try:   # the worktree profile's prompt goes before the brief
        brief = with_profile_prompt(Path(a.repo), a.worktree_profile, brief)
    except ValueError:
        pass   # a profile gone since: the worktree setup says so when it builds
    out = a.out or _new_run_folder(Path(a.repo) / ".practorum")
    merge_approval = a.merge_approval or risk.default_approval(a.repo, state_dir())
    budget = Budget(max_steps=a.budget_steps, max_seconds=a.budget_seconds, max_usd=a.budget_usd)
    config = {"repo": str(Path(a.repo).resolve()), **{k: getattr(a, k) for k in _ROLE_KEYS},
              "mcp_config": a.mcp_config or None, "max_attempts": a.max_attempts, "max_parallel": a.max_parallel,
              "budget_steps": a.budget_steps, "budget_seconds": a.budget_seconds, "budget_usd": a.budget_usd,
              "sandbox": not a.no_sandbox, "allow_no_e2e": a.allow_no_e2e, "idle_minutes": a.idle_minutes,
              "readiness": a.readiness, "worktree_profile": a.worktree_profile,
              "automation": {"name": a.automation, "outside": a.outside_input} if a.automation else None,
              "block_tests": a.readiness_block_tests, "block_notes": not a.allow_notes, "workdir": a.workdir or "",
              "skip_user_tests": a.no_user_tests, "track": a.track, "approve_plan": a.approve_plan,
              "merge_approval": merge_approval,
              **({"cohort": {"id": a.cohort, "side": a.side}} if a.cohort else {})}
    # approve and resume take these from the note, never from space.json, which a chat in the repo can rewrite;
    # the readiness report uses plans only from run folders the app made
    remember_run(out, {k: config[k] for k in _NOTED})
    _automation_env(config["automation"])
    try:
        engine, planner, validator = _engines(config)
    except ValueError as e:   # a bad permissions file: one clear line
        print(e, file=sys.stderr)
        return 2
    practorum = Practorum(a.repo, engine, space_root=out, validator_engine=validator, planner_engine=planner,
                      budget=budget, max_attempts=a.max_attempts,
                      max_parallel=a.max_parallel, config=config, sandbox=config["sandbox"],
                      questions=a.questions, readiness=a.readiness, require_e2e=not a.allow_no_e2e,
                      worktree_profile=a.worktree_profile, block_tests=a.readiness_block_tests,
                      block_notes=not a.allow_notes, workdir=a.workdir or "", skip_user_tests=a.no_user_tests,
                      merge_approval=merge_approval)
    with _questions_shown(out):
        report = practorum.run(brief, approve=a.approve_plan)
    print(runsecrets.mask(json.dumps(asdict(report), indent=2)))
    return 0 if report.status in ("done", "awaiting_approval", "awaiting_ack") else 1


_SIDE = re.compile(r"([a-z][a-z0-9-]{0,39})(?::([A-Za-z0-9][\w.\-/\[\]]{0,99}))?")


def _side(v: str) -> tuple[str, str | None] | None:
    """One side of a compare, `engine` or `engine:model`, or None when it is not one."""
    m = _SIDE.fullmatch(v or "")
    return (m.group(1), m.group(2)) if m else None


def _cmd_compare(a: argparse.Namespace) -> int:
    """The same brief as two runs, one per side, each in its own worktree on its own branch, under one cohort id the
    app's compare view groups them by. Waits for both."""
    sides = [_side(a.a), _side(a.b)]
    if None in sides or sides[0] == sides[1]:
        print("compare needs two different sides, each an engine or engine:model (e.g. claude-code:opus)", file=sys.stderr)
        return 2
    import secrets
    import subprocess
    from . import gitutil
    brief = sys.stdin.read() if a.brief == "-" else Path(a.brief).read_text()
    repo = Path(a.repo).resolve()
    try:
        base_commit = gitutil.head(repo)
    except gitutil.GitError as e:
        print(f"compare needs a git repo with a commit: {e}", file=sys.stderr)
        return 2
    cohort = time.strftime("%Y%m%d-%H%M%S") + "-" + secrets.token_hex(3)
    home = repo / ".practorum" / f"compare-{cohort}"
    home.mkdir(parents=True)
    (home / "brief.md").write_text(brief)   # both sides read the very same text
    root = str(Path(__file__).resolve().parent.parent)
    kids, runs, made = [], [], []
    try:   # both worktrees before either run: a failure on the way starts nothing, or stops what started
        for side in "ab":
            branch = f"practorum/compare-{cohort}-{side}"
            gitutil.worktree_add(repo, home / side, branch, base_commit)
            made.append((home / side, branch))
        for side, (engine, model) in zip("ab", sides):
            wt = home / side
            out = repo / ".practorum" / f"run-{cohort}-{side}"
            argv = [sys.executable, "-B", "-m", "practorum.cli", "run", "--repo", str(wt), "--brief", str(home / "brief.md"),
                    "--engine", engine, "--out", str(out), "--cohort", cohort, "--side", side,
                    "--merge-approval", a.merge_approval or risk.default_approval(repo, state_dir()),   # one answer for both sides
                    "--budget-usd", str(a.budget_usd), "--idle-minutes", str(a.idle_minutes),
                    *(["--model", model] if model else []), *(["--validator-engine", a.validator_engine] if a.validator_engine else []),
                    *(["--approve-plan"] if a.approve_plan else []), *(["--no-sandbox"] if a.no_sandbox else []),
                    *(["--allow-no-e2e"] if a.allow_no_e2e else [])]
            out.mkdir(parents=True)
            # its own group: Stop on its run.pid (the app kills the group) takes its agent CLI too; its output goes
            # where the app reads a run's failure reason
            env, fds = {**os.environ, "PYTHONPATH": root}, _provider_pipe()
            if fds:
                env["PRACTORUM_PROVIDERS_FD"] = str(fds[0])
            try:
                with open(out / "engine.log", "ab") as log, managed.given() as (managed_env, more):
                    kids.append(subprocess.Popen(argv, cwd=root, env=env | managed_env, stdout=log, stderr=subprocess.STDOUT,
                                                 start_new_session=True, pass_fds=(*fds, *more)))
            finally:
                for fd in fds:
                    os.close(fd)
            runs.append({"side": side, "engine": engine, "model": model, "space": str(out), "worktree": str(wt)})
    except BaseException as e:   # an interrupt here too: nothing half made stays
        import shutil
        _stop_groups(kids)
        for wt, branch in made:
            gitutil.discard_work(repo, wt, branch)
        for side in "ab":
            shutil.rmtree(repo / ".practorum" / f"run-{cohort}-{side}", ignore_errors=True)
        shutil.rmtree(home, ignore_errors=True)
        if not isinstance(e, (OSError, RuntimeError)):
            raise
        print(f"compare could not start: {e}", file=sys.stderr)
        return 2
    stopped = signal.signal(signal.SIGTERM, _interrupt)
    try:
        codes = [k.wait() for k in kids]
    except KeyboardInterrupt:   # Ctrl-C or SIGTERM: a stop, not a crash (the finally stops both sides)
        print("compare stopped", file=sys.stderr)
        return 130
    finally:   # interrupted (Ctrl-C, SIGTERM): the sides no longer share this group, so stop them here
        signal.signal(signal.SIGTERM, stopped)
        _stop_groups(kids)
    print(json.dumps({"cohort": cohort, "runs": runs}, indent=2))
    return 0 if not any(codes) else 1


def _provider_pipe() -> tuple[int, ...]:
    """The read end of a pipe holding this process's model sources and Claude token, as the app gives them to an engine
    (practorum/providers.py), for a child run; () when there are none."""
    sources = dict(providers.PROVIDERS)
    if providers.CLAUDE_TOKEN is not None:
        sources["@claude_token"] = providers.CLAUDE_TOKEN
    if not sources:
        return ()
    import threading
    r, w = os.pipe()

    def feed() -> None:   # off-thread: a list the pipe cannot hold waits for the child to read it
        with contextlib.suppress(OSError), os.fdopen(w, "w", encoding="utf-8") as f:
            f.write(json.dumps(sources) + "\n")
    threading.Thread(target=feed, daemon=True).start()
    return (r,)


def _interrupt(*_):
    raise KeyboardInterrupt


def _stop(*_):
    """Stop (SIGTERM) or Ctrl-C on a run: end the commands it started in groups of their own, then unwind like an
    interrupt, so its services stop and its worktrees go before the engine exits. A second signal changes nothing."""
    from . import procs
    from .engine.cli_agent import stop_groups
    first = not procs.stopping.is_set()
    procs.stop_all()
    stop_groups()   # the agent CLIs a parallel build runs in its threads lead sessions of their own too
    if first:
        raise KeyboardInterrupt


def _stop_groups(kids: list) -> None:
    """SIGTERM each still running child's whole group, then SIGKILL what is left after a grace."""
    import subprocess
    for sig in (signal.SIGTERM, signal.SIGKILL):
        live = [k for k in kids if k.poll() is None]
        for k in live:
            try:
                os.killpg(k.pid, sig)
            except (ProcessLookupError, PermissionError):
                pass
        for k in live:
            try:
                k.wait(timeout=5)
            except subprocess.TimeoutExpired:
                pass


_NOTED = ("repo", "sandbox", "automation", "merge_approval")   # what decides how safely a run goes on: kept in the app's own note too


def _saved(space: Path) -> tuple[dict, dict | None]:
    """(the run's settings, the app's note of it or None): space.json with the noted settings in place of its own. A
    note from before settings were noted ({}) keeps space.json's repo and automation and turns the sandbox on."""
    cfg = json.loads((space / "space.json").read_text())
    if not isinstance(cfg, dict):
        raise ValueError("space.json holds no settings")
    note = own_run(space)
    if note is not None:
        cfg.update({k: note[k] for k in _NOTED if k in note})
        cfg["sandbox"] = note.get("sandbox", True) is not False
    # a run from before the setting goes on as its project says now; its folder lies in the project
    cfg["merge_approval"] = (risk.approval((cfg if note is None else note).get("merge_approval"))
                             or risk.default_approval(cfg.get("repo") or space, state_dir()))
    return cfg, note


def _saved_practorum(space: Path, verb: str, mcp_config: str | None = None, proceed: bool = False,
                   steps: int | None = None):
    """A Practorum with the settings `run` saved in the run folder, or None (and a message).

    `mcp_config` replaces the saved connectors file: the app passes a fresh one each time. `proceed`: pass a
    readiness gate that blocked ("Build anyway"). `steps`: a new step cap, saved in the run.
    """
    try:
        cfg, _ = _saved(space)
        repo = cfg["repo"]
    except (OSError, ValueError, KeyError):
        print(f"cannot {verb} {space}: its saved run settings are missing; "
              "use `resume` with --repo and --engine instead", file=sys.stderr)
        return None
    if not _own_run_of(space, repo):
        print(f"cannot {verb} {space}: this app did not start that run (a repo can ship its own run folders)",
              file=sys.stderr)
        return None
    if steps is not None:
        if steps < 1:
            print(f"cannot {verb} {space}: the step cap must be at least 1", file=sys.stderr)
            return None
        cfg["budget_steps"] = steps
        ContextSpace(space).update_meta(budget_steps=steps)
    # the connectors come from the app each time: the file saved at the start was deleted when that engine exited
    cfg["mcp_config"] = mcp_config or None
    _automation_env(cfg.get("automation"))
    try:
        engine, planner, validator = _engines(cfg)
    except ValueError as e:
        print(e, file=sys.stderr)
        return None
    budget = Budget(max_steps=cfg.get("budget_steps", 50), max_seconds=cfg.get("budget_seconds", 1800.0),
                    max_usd=float(cfg.get("budget_usd") or 0))
    return Practorum(repo, engine, space_root=space, validator_engine=validator, planner_engine=planner, budget=budget,
                   max_attempts=cfg.get("max_attempts", 3), max_parallel=cfg.get("max_parallel", 4),
                   sandbox=cfg.get("sandbox", True) is not False, readiness=cfg.get("readiness") or "off",
                   require_e2e=cfg.get("allow_no_e2e") is False, worktree_profile=str(cfg.get("worktree_profile") or ""),
                   block_tests=cfg.get("block_tests") is True, block_notes=cfg.get("block_notes") is True,
                   proceed=proceed, workdir=str(cfg.get("workdir") or ""), skip_user_tests=cfg.get("skip_user_tests") is True,
                   approve_plan=cfg.get("approve_plan") is True, merge_approval=cfg["merge_approval"])


def _ships_run_folders(repo: Path) -> bool:
    """True when git tracks anything under the repo's `.practorum` (or git cannot say): the repo brings its own run
    folders. icase: this Mac's file system reads a shipped `.Practorum` as `.practorum`."""
    from . import gitutil
    listed = gitutil.run(repo, "ls-files", "-z", "--", ":(icase).practorum")
    return listed.returncode != 0 or any(listed.stdout.split("\0"))


def _own_run_of(space: Path, repo) -> bool:
    """A run folder this app made for `repo`: noted when it started, a real folder, under that repo's `.practorum`
    when it is under any, and the repo tracks no `.practorum` of its own."""
    if not is_own_run(space) or space.is_symlink() or space.parent.is_symlink() or not isinstance(repo, str):
        return False
    real, mine = Path(os.path.realpath(space)), Path(os.path.realpath(repo))
    # a compare side builds in its own worktree, <repo>/.practorum/compare-<id>/<side>, and keeps its run folder beside
    side = mine.parent.parent == real.parent and mine.parent.name.startswith("compare-")
    if real.parent.name == ".practorum" and real.parent.parent != mine and not side:
        return False
    return not _ships_run_folders(Path(repo))


def _cmd_worktree_setup(a: argparse.Namespace) -> int:
    """A chat's own worktree gets a setup profile like a run's (sandboxed: it may write only in the worktree)."""
    from .worker import setup_worktree
    try:
        setup_worktree(Path(a.repo), Path(a.worktree), lambda ev: print(json.dumps(ev)), sandbox=True, profile=a.profile)
    except (OSError, ValueError, RuntimeError) as e:
        print(e, file=sys.stderr)
        return 1
    return 0


def _cmd_approve(a: argparse.Namespace) -> int:
    """Build a plan that waits for approval (with the settings saved by `run`), or reject it."""
    from .runner import reject_plan
    space = Path(a.space)
    if a.reject:
        err = reject_plan(space, a.origin)
        print(err or "rejected", file=sys.stderr if err else sys.stdout)
        return 2 if err else 0
    practorum = _saved_practorum(space, "approve", a.mcp_config, proceed=a.proceed, steps=a.budget_steps)
    if practorum is None:
        return 2
    practorum.origin = a.origin
    with _questions_shown(space):
        report = practorum.resume(space)
    print(runsecrets.mask(json.dumps(asdict(report), indent=2)))
    return 0 if report.status in ("done", "awaiting_ack") else 1


def _open_questions(space: Path) -> dict[str, dict]:
    """The questions of a run's agents (practorum/ask_mcp.py) that have no answer yet, by id."""
    asked, done = {}, set()
    for f in space.glob("sessions/*/ask.jsonl"):
        with contextlib.suppress(OSError):
            for line in f.read_text(errors="replace").splitlines():
                with contextlib.suppress(ValueError, AttributeError):   # the last line can be half written
                    r = json.loads(line)
                    qid = str(r.get("id") or "")
                    if r.get("event") == "answer":
                        done.add(qid)
                    elif r.get("event") == "question" and re.fullmatch(r"q-[a-z0-9]{1,62}", qid):
                        asked[qid] = r
    return {q: r for q, r in asked.items() if q not in done and not (space / "answers" / f"{q}.json").exists()}


def _rows(line: str) -> list[str]:
    """`line` in pieces that fit the terminal beside the bar: a row that the terminal itself wraps would have none."""
    wide = 80
    with contextlib.suppress(OSError):   # stderr is no terminal
        wide = os.get_terminal_size(2).columns or wide
    rows, used = [""], 0
    for c in line:
        cells = 2 if unicodedata.east_asian_width(c) in "WFA" else 1
        if used + cells > max(wide - 4, 2):
            rows.append("")
            used = 0
        rows[-1] += c
        used += cells
    return rows


def _question_text(space: Path, qid: str, r: dict) -> str:
    """One question for the terminal: all of what would run, then how to answer. The agent wrote the first part, so each
    row of it has a bar in front, and no control character may hide a part of it."""
    from .ask_mcp import shown
    inp = r.get("input") if isinstance(r.get("input"), dict) else {}
    permission = r.get("kind") == "permission"
    said = [f"{r.get('feature') or r.get('role') or 'agent'}: {r.get('text')}" + (f" ({r['risk']})" if r.get("risk") else "")]
    if r.get("hidden"):
        said.append("(this call hides what it carries)")
    elif permission:
        said.append(str(inp["command"]) if "command" in inp and set(inp) <= {"command", "description"} else json.dumps(inp, ensure_ascii=False))
    else:
        if r.get("context"):
            said.append(str(r["context"]))
        if isinstance(r.get("options"), list) and r["options"]:
            said.append("choices: " + " | ".join(map(str, r["options"])))
        if r.get("recommended"):
            said.append(f"recommended: {r['recommended']}")
    clean = lambda x: "".join(c if c.isprintable() else "\ufffd" for c in x.expandtabs(4))
    prac = Path(__file__).resolve().parents[1] / "bin" / "prac"   # the whole path: the user may be in any folder
    how = f"{shlex.quote(str(prac))} answer --space {shlex.quote(str(space.resolve()))} --id {qid}.{shown(r)} --text"
    return "\n".join(["An agent asks:"]
                     + ["  | " + row for x in said for line in runsecrets.mask(x).splitlines() for row in _rows(clean(line))]
                     + ([f"yes: {how} allow", f"no:  {how} deny"] if permission else [f"answer: {how} '...'"]))


@contextlib.contextmanager
def _questions_shown(space, every: float = 2.0):
    """While a run works, print each question of its agents on stderr: without the app nobody else shows it, and the
    agent waits. Not for the app, which shows cards and keeps stderr as the run's log, and not for an automation."""
    space, over, told = Path(space), threading.Event(), set()

    def app() -> bool:
        if os.environ.get("PRACTORUM_WSL_PID") or os.environ.get("PRACTORUM_AUTOMATION"):
            return True
        with contextlib.suppress(OSError, ValueError, AttributeError):
            return os.path.samestat(os.fstat(sys.stderr.fileno()), os.stat(space / "engine.log"))
        return False

    def watch() -> None:
        while not over.wait(every):
            for qid, r in _open_questions(space).items():
                if qid not in told:
                    told.add(qid)
                    print(f"\nThe run waits for you. {_question_text(space, qid, r)}\n", file=sys.stderr, flush=True)

    t = None if app() else threading.Thread(target=watch, daemon=True)
    if t:
        t.start()
    try:
        yield
    finally:
        over.set()
        if t:
            t.join()


def _cmd_answer(a: argparse.Namespace) -> int:
    """Show the questions of a run's agents that wait for the user, or answer one."""
    from .ask_mcp import shown
    from .space import write_atomic
    space = Path(a.space)
    if not is_own_run(space):
        print(f"cannot answer for {space}: this app did not start that run (a repo can ship its own run folders)", file=sys.stderr)
        return 2
    waits = _open_questions(space)
    if bool(a.id) != bool(a.text.strip()):
        print("an answer needs both --id and --text", file=sys.stderr)
        return 2
    if not a.id:
        print("\n\n".join(_question_text(space, q, r) for q, r in waits.items()) or "no open questions")
        return 0
    qid, _, seen = a.id.partition(".")
    if qid not in waits or shown(waits[qid]) != seen:
        print(f"{a.id} is not an open question of this run, or it changed since you saw it", file=sys.stderr)
        return 2
    (space / "answers").mkdir(exist_ok=True)
    write_atomic(space / "answers" / f"{qid}.json", json.dumps({"text": a.text, "shown": seen}))
    print(f"answered {qid}")
    return 0


def _cmd_merge(a: argparse.Namespace) -> int:
    """Show the merges that wait for the user's yes, or answer one. The run itself merges it, or builds it again."""
    from .space import merge_answer, write_atomic
    from .track_mcp import _alive
    space = Path(a.space)
    if not is_own_run(space):
        print(f"cannot answer for {space}: this app did not start that run (a repo can ship its own run folders)", file=sys.stderr)
        return 2
    waits = risk.waiting(ContextSpace(space).all_records())
    if not a.feature:
        if a.reject or a.note:
            print("name the feature to answer for with --feature", file=sys.stderr)
            return 2
        for fid, r in waits.items():
            s = lambda n, word: f"{n} {word}{'' if n == 1 else 's'}"
            print(f"{fid}: {r['risk']} risk, {s(r['files'], 'file')}, {s(r['lines'], 'line')}")
            for why in r["reasons"]:
                print(f"  it {why}")
            print(f"  see it: git diff {r['base'][:12]} {r['commit'][:12]}")
        if not waits:
            print("nothing waits for your yes to merge")
        return 0
    rec = waits.get(a.feature)
    if rec is None:
        print(f"{a.feature} does not wait for your yes to merge", file=sys.stderr)
        return 2
    file = merge_answer(space, a.feature)
    with contextlib.suppress(OSError, ValueError, AttributeError):   # one for an older commit, or damaged, is replaced
        if json.loads(file.read_text()).get("commit") == rec["commit"]:
            print(f"{a.feature} already has an answer", file=sys.stderr)
            return 2
    file.parent.mkdir(parents=True, exist_ok=True)
    write_atomic(file, json.dumps({"ok": not a.reject, "note": a.note, "commit": rec["commit"], "from": "terminal"}))
    print(f"{'no' if a.reject else 'yes'} to {a.feature} at {rec['commit'][:12]}"
          + ("" if _alive(space / "run.pid") else "; the run is not working now: resume it to go on"))
    return 0


def _cmd_revise(a: argparse.Namespace) -> int:
    """Plan again with the user's requested changes; the new plan waits for approval."""
    space = Path(a.space)
    feedback = sys.stdin.read() if a.feedback == "-" else Path(a.feedback).read_text()
    if not feedback.strip():
        print("no changes were asked for", file=sys.stderr)
        return 2
    practorum = _saved_practorum(space, "revise", a.mcp_config)
    if practorum is None:
        return 2
    practorum.origin = a.origin
    report = practorum.revise(space, feedback)
    print(runsecrets.mask(json.dumps(asdict(report), indent=2)))
    return 0 if report.status == "awaiting_approval" else 1


def _cmd_resume(a: argparse.Namespace) -> int:
    try:
        engine, planner, validator = _engines(vars(a))
    except ValueError as e:
        print(e, file=sys.stderr)
        return 2
    try:   # the run goes on asking before a merge, as it was started
        kept = _saved(Path(a.space))[0]
    except (OSError, ValueError):
        kept = own_run(a.space) or {}
    budget = Budget(max_steps=a.budget_steps, max_seconds=a.budget_seconds, max_usd=a.budget_usd)
    practorum = Practorum(a.repo, engine, space_root=a.space, validator_engine=validator, planner_engine=planner,
                      budget=budget, max_attempts=a.max_attempts, max_parallel=a.max_parallel,
                      sandbox=not a.no_sandbox, readiness=a.readiness, merge_approval=risk.approval(kept.get("merge_approval")) or risk.default_approval(a.repo, state_dir()))
    with _questions_shown(a.space):
        report = practorum.resume(a.space)
    print(runsecrets.mask(json.dumps(asdict(report), indent=2)))
    return 0 if report.status == "done" else 1


def _cmd_chat(a: argparse.Namespace) -> int:
    from .chat import ChatStore, chat_tool, chat_turn, side_question
    store = ChatStore(a.store)
    msg = sys.stdin.read() if a.message == "-" else a.message
    engine = lambda: get_engine(a.engine, model=a.model, mcp_config=(a.mcp_config or None))
    try:
        if a.side:
            side_question(store, a.id, msg, engine, attachments=a.attach, autonomy=a.autonomy, max_usd=a.max_usd)
            return 0
        if a.tool:
            new = chat_tool(store, a.id, a.tool, engine, to_engine=a.to_engine, to_model=a.to_model, to_cwd=a.to_cwd,
                            max_usd=a.max_usd)
            if new:
                print(new)
            return 0
        chat_turn(store, a.id, msg, engine,
                  spec=a.spec, autonomy=a.autonomy, effort=a.effort, attachments=a.attach, max_usd=a.max_usd, shared_apps=a.shared_apps)
    except Exception as e:   # already recorded in the thread; one clear line here, not a traceback
        print(f"chat turn failed: {' '.join(str(e).split())}", file=sys.stderr)
        return 1
    return 0


def _cmd_wiki(a: argparse.Namespace) -> int:
    from .wiki import generate
    try:
        pages = generate(a.repo, a.out, lambda: get_engine(a.engine, model=a.model))
    except Exception as e:   # already in status.json; one clear line here, not a traceback
        print(f"wiki failed: {' '.join(str(e).split())}", file=sys.stderr)
        return 1
    print(f"wrote {len(pages)} wiki pages to {a.out}")
    return 0


def _cmd_pr(a: argparse.Namespace) -> int:
    from . import github
    print(github.open_pr(a.repo, a.space, base=a.base, remote=a.remote, draft=a.draft, line=not a.no_line))
    return 0


def _cmd_automation(a: argparse.Namespace) -> int:
    from . import automations as au
    home = a.home or None
    try:
        if a.action == "list":
            print(json.dumps(au.list_automations(home=home), indent=2))
        elif a.action == "install":
            brief = sys.stdin.read() if a.brief == "-" else Path(a.brief).read_text()
            schedule = {k: v for k, v in (("at", a.at), ("every", a.every_minutes), ("text", a.schedule),
                                          ("days", None if a.days is None else a.days.split(",")))
                        if v is not None}
            trigger = {"after": a.after, "on": a.on, "body": a.body == "on", "event": a.event, "label": a.label,
                       "branch": a.branch, "filter_path": a.filter_path, "filter_op": a.filter_op,
                       "filter_value": a.filter_value, "per_hour": a.per_hour, "action": a.pr_action, "channels": a.channels, "emoji": a.emoji,
                       "trigger": a.cloud_trigger, "source": a.cloud_source,
                       "address": os.environ.pop("PRACTORUM_CLOUD_ADDRESS", None)}   # not an argument: those show in the list of processes
            options = {"model": a.model, "effort": a.effort, "cwd": a.cwd, "description": a.description,
                       "visualization": a.visualization, "memory": a.memory, "evolve": a.evolve, "track": a.track,
                       "merge_approval": a.merge_approval, "does": a.does}
            ask = None if a.ask is None else a.ask == "on"
            print(au.install_automation(a.kind, a.repo, brief, a.engine, a.name, schedule=schedule,
                                        trigger=trigger, ask=ask, options=options, home=home))
        elif a.action == "schedule":
            print(json.dumps(au.preview_schedule(a.schedule or "")))
        elif a.action == "rotate":
            print(au.rotate_secret(a.name, home=home))
        elif a.action == "health":
            print(json.dumps(au.health_settings(home=home, degraded_after=a.degraded_after, pause_after=a.pause_after)))
        elif a.action == "notes":   # the user's edit on stdin, refused when the notes changed since --expect
            au.set_notes(a.name, sys.stdin.read(), expect=a.expect or "", home=home)
            print("saved")
        elif a.action == "files":
            print(json.dumps(au.files(a.name, home=home)))
        elif a.action == "file":   # the user's edit of state.json or a skill on stdin, refused when it changed since --expect
            au.set_file(a.name, a.path or "", sys.stdin.read(), expect=a.expect or "", delete=a.delete, home=home)
            print("saved")
        elif a.action == "override":
            au.override(a.name, a.ts or "", a.result or "", home=home)
            print("marked")
        elif a.action == "dashboard":
            print(au.dashboard(a.name, run=a.run, home=home), end="")
        elif a.action in ("draft", "improve"):
            from . import automation_agent as ag
            given = json.loads(sys.stdin.read() or "{}")
            engine = get_engine(a.engine, model=a.model or None, effort=a.effort or "")
            out = (ag.draft(engine, str(given.get("text") or ""), a.repo or ".", home=home) if a.action == "draft"
                   else ag.improve(engine, a.name, a.repo or ".", home=home))
            print(json.dumps(out))
        elif a.action in ("ci-preview", "ci-install"):
            from . import ci_workflows as ci
            fn = ci.preview if a.action == "ci-preview" else ci.install
            print(json.dumps(fn(a.repo, a.template, a.engine, a.command)))
        elif a.action == "ci-status":
            from . import ci_workflows as ci
            print(json.dumps(ci.status(a.repo)))
        elif a.action == "ci-remove":
            from . import ci_workflows as ci
            print(json.dumps(ci.remove(a.repo, a.template)))
        elif a.action == "remove":
            print("removed" if au.remove_automation(a.name, home=home) else "not found")
        elif a.action in ("pause", "resume"):
            if not au.set_paused(a.name, a.action == "pause", home=home):
                print("not found", file=sys.stderr)
                return 2
            print("paused" if a.action == "pause" else "resumed")
        elif a.action == "history":
            print(json.dumps(au.history(a.name, home=home), indent=2))
        elif a.action == "fire":
            given = None if a.input is None else sys.stdin.read() if a.input == "-" else Path(a.input).read_text()
            print(au.fire(a.name, home=home, input=given, source=a.source))
        elif a.action == "poll":
            print(au.poll(a.name, home=home))
        elif a.action == "event":   # a cloud trigger's event from the app, as JSON on stdin
            print(au.cloud_event(a.name, json.loads(sys.stdin.read()), home=home))
        elif a.action == "serve":
            au.serve(home=home)
    except (ValueError, RuntimeError, OSError) as e:   # one clear line for the UI, not a traceback
        print(" ".join(str(e).split()) or type(e).__name__, file=sys.stderr)
        return 2
    return 0


def _cmd_intake(a: argparse.Namespace) -> int:
    from . import intake
    text = sys.stdin.read() if a.text == "-" else a.text
    try:
        print(intake.brief_from_issue(text))
    except intake.IntakeError as e:   # one clear line for the app: which key is missing, or what the service said
        print(e, file=sys.stderr)
        return 2
    return 0


def _cmd_import_session(a: argparse.Namespace) -> int:
    """List a CLI's stored sessions, or import one as a chat: JSON on stdout, a refusal as one line on stderr."""
    from .chat import ChatStore
    from .sessions import import_session, list_sessions
    store = ChatStore(a.store)
    try:
        out = {"id": import_session(store, a.kind, a.file)} if a.file else list_sessions(a.kind, store=store)
    except (ValueError, OSError) as e:
        print(e, file=sys.stderr)
        return 2
    print(json.dumps(out))
    return 0


def _cmd_readiness(a: argparse.Namespace) -> int:
    """Readiness needs no trust: the folder may have arrived with its own `.git`, so its git config starts nothing
    (gitutil guards every git of a process that is not a run's own)."""
    return _readiness_report(a)


def _readiness_report(a: argparse.Namespace) -> int:
    """The readiness checks for a repo, on demand: the test commands are those of its latest plan.

    Only a plan this app made, and the user did not reject or still has to approve, counts: its run folder has the app's space.json, and nothing in it is tracked by git
    (a cloned repo could ship a `.practorum/run-*` whose check commands would then run here)."""
    import tempfile
    from . import gitutil, readiness
    from .contract import Contract
    from .space import ignore_folder
    repo = Path(a.repo).resolve()
    ignore_folder(repo / ".practorum")
    shipped = _ships_run_folders(repo)   # then none of its run folders is used
    commands, source = [], ""
    for plan in sorted(repo.glob(".practorum/run-*/documents/features.json"), key=lambda p: p.stat().st_mtime, reverse=True):
        run = plan.parents[1]
        if (shipped or not is_own_run(run) or run.is_symlink() or run.parent.is_symlink() or not (run / "space.json").is_file()):
            continue
        try:
            if never_approved(ContextSpace(run).all_records()):   # its commands never run
                continue
            commands, source = readiness.plan_commands(Contract.from_json(plan.read_text())), plan.parents[1].name
            break
        except (OSError, ValueError, KeyError, TypeError):
            continue
    engine, _, validator = _engines({"engine": a.engine, "validator_engine": a.validator_engine})
    try:   # the user's own criteria: the app keeps them per project, outside the repo
        items = [c for c in json.loads(Path(a.criteria).read_text()) if isinstance(c, dict)] if a.criteria else []
    except (OSError, ValueError, TypeError) as e:
        print(f"cannot read the criteria: {e}", file=sys.stderr)
        return 2
    cmds = [c for c in items if c.get("kind") == "command"]
    scored = []
    with tempfile.TemporaryDirectory(prefix="practorum-ready-") as tmp:
        checks = readiness.check(repo, Path(tmp) / "wt", f"practorum-work/readiness-{os.getpid()}", commands,
                                 [engine, validator], not a.no_sandbox or managed.load().boxed, build_step=False,   # on demand: no repo scripts
                                 custom_commands=cmds if a.run_criteria else (), scored=scored)
    ran = {id(c): r for c, r in scored}
    crit = readiness.gate_criteria(checks) + readiness.criteria(repo) + readiness.custom_files(repo, items) + [
        readiness.custom(c, ran[id(c)]["ok"], ran[id(c)]["detail"]) if id(c) in ran else
        readiness.custom(c, False, "not run: trust this folder to run command criteria" if not a.run_criteria
                         else "not run: the worktree did not set up") for c in cmds]
    git = lambda *args: gitutil.run(repo, *args).stdout.strip()
    print(json.dumps({"ok": all(c["ok"] for c in checks), "checks": checks, "commands_from": source,
                      "at": int(time.time()), "criteria": crit, "level": readiness.level_of(crit),
                      "score": round(100 * sum(c["score"] for c in crit) / max(1, len(crit))),
                      "commit": git("rev-parse", "HEAD"), "branch": git("branch", "--show-current")}, indent=2))
    return 0


def _cmd_open(a: argparse.Namespace) -> int:
    import subprocess
    from urllib.parse import urlencode
    space = Path(a.space).resolve()
    if not (space.is_dir() and space.name.startswith("run-") and space.parent.name == ".practorum"):
        print(f"{a.space} is not a run folder (<repo>/.practorum/run-…)", file=sys.stderr)
        return 1
    # the app checks the link like a notification's target: only a run of a project it knows opens
    return subprocess.run(["/usr/bin/open", "practorum://open?" + urlencode({"target": f"run:{space}"})]).returncode


def _cmd_status(a: argparse.Namespace) -> int:
    space = Path(a.space)
    try:
        feats = json.loads((space / "documents" / "features.json").read_text())
    except (OSError, ValueError):
        print(f"no plan in {space}: documents/features.json is missing or unreadable",
              file=sys.stderr)
        return 1
    state_p = space / "documents" / "validation-state.json"
    state = json.loads(state_p.read_text()) if state_p.exists() else {}
    for f in feats["features"]:
        st = state.get(f["id"], {}).get("status", "?")
        print(f"{f['id']:20s} {st:13s} {f.get('commit_id') or '-'}")
    for fid, r in risk.waiting(ContextSpace(space).all_records()).items():
        print(f"{fid} waits for your yes to merge ({r['risk']} risk): prac merge --space {space}")
    return 0


def _cmd_verify(a: argparse.Namespace) -> int:
    from . import evidence, sandbox
    path = Path(a.path).resolve()
    folder = path if path.is_dir() else path.parent
    repo = a.repo or (folder.parent.parent if folder.parent.name == ".practorum" else None)
    try:
        key = Path(a.key).read_text() if a.key else None
    except (OSError, ValueError) as e:
        print(f"cannot read the key {a.key}: {e}", file=sys.stderr)
        return 1
    try:
        got = evidence.verify(path, repo=repo, key=key)
    except FileNotFoundError:
        got = {"merges": 0, "problems": []}
    except OSError as e:
        print(f"cannot read the merge record: {e}", file=sys.stderr)
        return 1
    merges, problems = got["merges"], got["problems"]
    if not merges and not problems:
        print(f"no merge record in {path}", file=sys.stderr)
        return 2
    print(f"{merges} merge{'' if merges == 1 else 's'}, "
          f"{len(problems) or 'no'} problem{'' if len(problems) == 1 else 's'}" + (f" ({got['run']})" if got["run"] else ""))
    for line in problems:
        print(line)
    for line in got["notes"] + ([] if repo else ["not compared with a repo: name it with --repo"]):
        print(f"note: {line}")
    if got["rules"]:
        print(f"rules of the team: {', '.join(got['rules'])}")
    if got["key"]:
        own = got["key"] == evidence.fingerprint(evidence.own_key())
        print(f"key: {got['key']}" + (f" ({sandbox.merge_key_dir() / 'key.pub'})" if own else ""))
    return 1 if problems else 0


def _sandbox_flag(p: argparse.ArgumentParser) -> None:
    p.add_argument("--no-sandbox", action="store_true",
                   help="let the build agent, worktree setup and check commands write outside the worktree")


def _merge_flag(p: argparse.ArgumentParser) -> None:
    p.add_argument("--merge-approval", default=None, choices=risk.APPROVALS,
                   help="wait for your yes (`merge`) before a feature is merged: always, or only when its change is risky "
                        "(default: as the project says in the app, then Settings, then off)")


def _readiness_flag(p: argparse.ArgumentParser) -> None:
    # warn by default, so an automation on a repo with work in progress still runs; the app passes its setting
    p.add_argument("--readiness", default="warn", choices=["block", "warn", "off"],
                   help="quick checks before the first build (tools, clean checkout, worktree setup, test commands); "
                        "block stops the run when one fails, warn (default) only records it")


def _limit_flags(p: argparse.ArgumentParser) -> None:
    p.add_argument("--budget-usd", type=float, default=0.0,
                   help="stop when the run's agent calls cost more than this many USD (0: no cap; Codex costs are estimated at API prices)")
    p.add_argument("--idle-minutes", type=float, default=10.0,
                   help="stop a build that streams no output for this many minutes; it counts as a failed attempt (0: never)")


def _role_flags(p: argparse.ArgumentParser) -> None:
    p.add_argument("--plan-model", default=None, help="model id for planning (default: the builder's model)")
    for flag, role in (("--effort", "building"), ("--plan-effort", "planning"), ("--validator-effort", "review")):
        p.add_argument(flag, default="", choices=EFFORTS, help=f"reasoning effort for {role} (default: the CLI's own)")


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="practorum", description="run coding agents, check their work, merge what passes")
    sub = p.add_subparsers(dest="cmd", required=True)

    r = sub.add_parser("run", help="run a brief against a repo")
    r.add_argument("--repo", required=True, help="git repo to build in")
    r.add_argument("--brief", required=True, help="brief file, or - for stdin")
    r.add_argument("--engine", default="fake", help="engine that builds")
    r.add_argument("--model", default=None, help="model id for the builder engine")
    r.add_argument("--validator-engine", default=None,
                   help="engine that reviews — use a different model for a cross-vendor check")
    r.add_argument("--validator-model", default=None, help="model id for the review engine")
    _role_flags(r)
    r.add_argument("--out", default=None, help="context space dir (default: <repo>/.practorum/run-*)")
    r.add_argument("--mcp-config", default="", help="MCP connectors JSON file (passed to the agent CLI)")
    r.add_argument("--approve-plan", action="store_true",
                   help="stop after planning; build only after `approve --space <run dir>`")
    _merge_flag(r)
    r.add_argument("--max-attempts", type=int, default=3)
    r.add_argument("--max-parallel", type=int, default=4)
    r.add_argument("--budget-steps", type=int, default=50)
    r.add_argument("--budget-seconds", type=float, default=1800.0)
    r.add_argument("--questions", action="store_true",
                   help="someone watches (the app): the planner may ask up to 3 questions before it plans")
    _readiness_flag(r)
    _limit_flags(r)
    r.add_argument("--track", default="", help="the track that started this run: its agents read its shared folder")
    r.add_argument("--cohort", default="", help="the compare this run is one side of (set by `compare`)")
    r.add_argument("--side", default="", choices=["", "a", "b"], help="which side of the compare it is")
    r.add_argument("--no-user-tests", action="store_true",
                   help="run the plan's checks but skip its user tests (a notice says so)")
    r.add_argument("--allow-no-e2e", action="store_true",
                   help="allow a plan without an end-to-end check (a user test or a whole-repo check)")
    r.add_argument("--worktree-profile", default="", help="the worktree setup profile to use (default: the repo's default)")
    r.add_argument("--automation", default="", help="the automation this run belongs to (its builders keep its notes)")
    r.add_argument("--outside-input", action="store_true", help="the brief carries outside text: no memory tools")
    r.add_argument("--readiness-block-tests", action="store_true",
                   help="the readiness gate also blocks when a test command fails (default: only when one cannot run)")
    r.add_argument("--allow-notes", action="store_true",
                   help="do not wait at the end for each left-undone note to be acknowledged; they show as warnings")
    r.add_argument("--workdir", default="",
                   help="a folder inside the repo where builders start and checks run (the worktree is still the whole repo)")
    _sandbox_flag(r)
    r.set_defaults(fn=_cmd_run)

    cp = sub.add_parser("compare", help="run one brief on two engines or models, each in its own worktree")
    cp.add_argument("--repo", required=True, help="git repo to compare in (its own checkout is left alone)")
    cp.add_argument("--brief", required=True, help="brief file, or - for stdin")
    cp.add_argument("--a", required=True, help="side A: engine or engine:model")
    cp.add_argument("--b", required=True, help="side B: engine or engine:model")
    cp.add_argument("--validator-engine", default=None, help="one judge for both sides (default: each side's own engine)")
    cp.add_argument("--approve-plan", action="store_true", help="both plans wait for approval")
    cp.add_argument("--allow-no-e2e", action="store_true", help="allow plans without an end-to-end check")
    _merge_flag(cp)
    _limit_flags(cp)   # each side's own
    _sandbox_flag(cp)
    cp.set_defaults(fn=_cmd_compare)

    ws = sub.add_parser("worktree-setup", help="copy files and run a setup profile in a worktree the app made")
    ws.add_argument("--repo", required=True)
    ws.add_argument("--worktree", required=True)
    ws.add_argument("--profile", default="", help="the profile's name (default: the repo's default)")
    ws.set_defaults(fn=_cmd_worktree_setup)

    ap = sub.add_parser("approve", help="build a plan that waits for approval, or --reject it")
    ap.add_argument("--space", required=True, help="the run dir that waits for approval")
    ap.add_argument("--reject", action="store_true", help="end the run without building")
    ap.add_argument("--proceed", action="store_true",
                    help="resume past a readiness gate that blocked (Build anyway); recorded in the run")
    ap.add_argument("--budget-steps", type=int, default=None,
                    help="a new step cap for the run, saved in it (the steps it used so far still count)")
    ap.add_argument("--mcp-config", default=None, help="MCP connectors JSON file (default: the one the run started with)")
    ap.set_defaults(fn=_cmd_approve)

    mg = sub.add_parser("merge", help="show the merges that wait for your yes, or answer one")
    mg.add_argument("--space", required=True, help="the run dir")
    mg.add_argument("--feature", default="", help="the feature to merge (without it: show what waits and why)")
    mg.add_argument("--reject", action="store_true", help="do not merge it: it is built again")
    mg.add_argument("--note", default="", help="what to change, for the next build")
    mg.set_defaults(fn=_cmd_merge)

    aq = sub.add_parser("answer", help="show the questions of a run's agents that wait for you, or answer one")
    aq.add_argument("--space", required=True, help="the run dir")
    aq.add_argument("--id", default="", help="the question to answer (without it: show the open questions)")
    aq.add_argument("--text", default="", help="your answer; for a command that asks first: allow, deny, or why not")
    aq.set_defaults(fn=_cmd_answer)

    rv = sub.add_parser("revise", help="plan again for a waiting plan, with the changes you ask for")
    rv.add_argument("--space", required=True, help="the run dir that waits for approval")
    rv.add_argument("--feedback", required=True, help="file with the requested changes, or - for stdin")
    rv.add_argument("--mcp-config", default=None, help="MCP connectors JSON file (default: the one the run started with)")
    rv.set_defaults(fn=_cmd_revise)

    rs = sub.add_parser("resume", help="continue a stopped run (keeps validated features)")
    rs.add_argument("--repo", required=True)
    rs.add_argument("--space", required=True, help="the context space dir of the run to resume")
    rs.add_argument("--engine", default="fake")
    rs.add_argument("--model", default=None, help="model id for the builder engine")
    rs.add_argument("--validator-engine", default=None)
    rs.add_argument("--validator-model", default=None, help="model id for the review engine")
    _role_flags(rs)
    rs.add_argument("--mcp-config", default="", help="MCP connectors JSON file (passed to the agent CLI)")
    rs.add_argument("--max-attempts", type=int, default=3)
    rs.add_argument("--max-parallel", type=int, default=4)
    rs.add_argument("--budget-steps", type=int, default=50)
    rs.add_argument("--budget-seconds", type=float, default=1800.0)
    _readiness_flag(rs)
    _limit_flags(rs)
    _sandbox_flag(rs)
    rs.set_defaults(fn=_cmd_resume)

    c = sub.add_parser("chat", help="run one chat turn in a thread")
    c.add_argument("--store", required=True, help="chats root directory")
    c.add_argument("--id", required=True, help="chat thread id")
    c.add_argument("--message", required=True, help="the message, or - for stdin")
    c.add_argument("--engine", default="fake")
    c.add_argument("--model", default=None)
    c.add_argument("--spec", action="store_true", help="plan-first (propose, don't change files)")
    c.add_argument("--autonomy", default="off", choices=["off", "low", "medium", "high", "full"],
                   help="what the agent may do (default off: read only; full: codex without its sandbox; the app always passes its level)")
    c.add_argument("--effort", default="", help="reasoning effort (where the engine supports it)")
    c.add_argument("--mcp-config", default="", help="MCP connectors JSON file (passed to the agent CLI)")
    c.add_argument("--attach", action="append", default=[], help="a file attached to the message (repeatable)")
    c.add_argument("--max-usd", type=float, default=0.0, help="most this turn may spend (claude-code; 0: no cap)")
    c.add_argument("--shared-apps", action="store_true", help="computer use: the chat uses a list of apps that is not its own")
    c.add_argument("--tool", default="", choices=["", "compact", "handoff", "skill", "recap", "context"],
                   help="instead of a message: compact the conversation, hand it off to a new chat, draft a skill, or "
                        "write a recap")
    c.add_argument("--side", action="store_true", help="a read-only question beside the thread (side.jsonl)")
    c.add_argument("--to-engine", default="", help="handoff: the new chat's engine (default: this chat's)")
    c.add_argument("--to-model", default="", help="handoff: the new chat's model")
    c.add_argument("--to-cwd", default="", help="handoff: the new chat's folder (default: this chat's)")
    c.set_defaults(fn=_cmd_chat)

    im = sub.add_parser("import-session", help="list the claude or codex CLI's stored sessions, or import one as a chat (JSON)")
    im.add_argument("--store", required=True, help="chats root directory")
    im.add_argument("--kind", required=True, choices=["claude-code", "codex"])
    im.add_argument("--file", default="", help="the session file to import (without it: list the sessions)")
    im.set_defaults(fn=_cmd_import_session)

    w = sub.add_parser("wiki", help="write docs for a repo with one read-only agent call (outside the repo)")
    w.add_argument("--repo", required=True)
    w.add_argument("--out", required=True, help="the wiki folder (the app uses ~/.practorum/wiki/<repo path, / as %%2F>)")
    w.add_argument("--engine", default="fake")
    w.add_argument("--model", default=None)
    w.set_defaults(fn=_cmd_wiki)

    pr = sub.add_parser("pr", help="open a GitHub PR for a finished run (uses your gh CLI)")
    pr.add_argument("--repo", required=True)
    pr.add_argument("--space", required=True, help="the context space dir of the run")
    pr.add_argument("--base", default="main", help="base branch for the PR")
    pr.add_argument("--remote", default="origin")
    pr.add_argument("--draft", action="store_true", help="open it as a draft PR")
    pr.add_argument("--no-line", action="store_true", help="leave out the last line, `opened with Practorum`")
    pr.set_defaults(fn=_cmd_pr)

    from .automations import KINDS as _AU_KINDS, ON as _AU_ON, GITHUB_EVENTS as _AU_EVENTS
    at = sub.add_parser("automation", help="install/remove OS triggers that run a brief")
    at.add_argument("action", choices=["list", "install", "remove", "pause", "resume", "history", "fire", "poll", "serve", "event",
                                       "schedule", "rotate", "health", "dashboard", "draft", "improve", "notes", "files", "file", "override",
                                       "ci-preview", "ci-install", "ci-status", "ci-remove"])
    at.add_argument("--home", default="", help="automations state dir (default: ~/.practorum)")
    at.add_argument("--kind", choices=list(_AU_KINDS), default="cron")
    at.add_argument("--repo", default="")
    at.add_argument("--brief", default="-", help="brief file, or - for stdin")
    at.add_argument("--engine", default="fake")
    at.add_argument("--name", default="")
    at.add_argument("--at", default=None, help="cron: time of day, HH:MM (default 09:00)")
    at.add_argument("--days", default=None, help="cron: comma list of mon..sun (default every day)")
    at.add_argument("--every-minutes", default=None, help="cron: run every N minutes instead (at least 5); github: poll interval")
    at.add_argument("--ask", choices=["on", "off"], default=None,
                    help="stop at the plan and wait for approval (default: on for a new automation, kept on edit)")
    at.add_argument("--merge-approval", choices=["", *risk.APPROVALS], default=None,
                    help="its runs wait for your yes before a merge: always, or only for a risky change (default, and with an "
                         "empty value: as the project says in the app, then Settings, then off; kept on edit)")
    at.add_argument("--does", default=None, help="install: app-task (a task in the user's apps; the app ties it to the apps "
                                                 "it may use), or empty for a run that builds and checks (default; kept on edit)")
    at.add_argument("--after", default=None, help="after: the automation to follow")
    at.add_argument("--on", choices=list(_AU_ON), default="any", help="after: which finished runs to follow")
    at.add_argument("--body", choices=["on", "off"], default="off", help="webhook: append the request body to the brief")
    at.add_argument("--event", choices=list(_AU_EVENTS), default=None, help="github: the kind of event to watch")
    at.add_argument("--label", default=None, help="github: only issues with this label")
    at.add_argument("--channels", default=None, help="slack: the channel ids to watch for mentions, comma separated")
    at.add_argument("--emoji", default=None, help="slack: run on your reaction with this emoji (its name, no colons) instead of mentions")
    at.add_argument("--action", dest="pr_action", default=None, choices=["build", "qa"], help="github pr: build from the brief (default) or a QA pass")
    at.add_argument("--branch", default=None, help="github ci-failed / push: the branch (default: the default branch)")
    at.add_argument("--schedule", default=None,
                    help="cron: a cron expression or plain words (every weekday at 9); schedule: preview this text")
    at.add_argument("--filter-path", default=None, help="webhook: run only when the JSON body has this dot path ...")
    at.add_argument("--filter-op", default=None, choices=["equals", "contains", "matches"], help="webhook: ... that equals / contains / matches (a safe pattern)")
    at.add_argument("--filter-value", default=None, help="webhook: ... this value")
    at.add_argument("--per-hour", default=None, help="webhook: the most runs an hour (default 10)")
    for key, what in (("trigger", "its id"), ("source", "github, linear, slack or other")):
        at.add_argument(f"--cloud-{key}", default=None, help=f"cloud: the server's trigger, {what} (the app fills it in)")
    at.add_argument("--model", default=None, help="the run's model (empty: the engine's own); draft / improve: the agent's")
    at.add_argument("--effort", default=None, help=f"the run's reasoning effort: {', '.join(EFFORTS[1:])} (empty: the CLI's)")
    at.add_argument("--cwd", default=None, help="a folder in the repo the run works in")
    at.add_argument("--description", default=None, help="one line saying what it does")
    at.add_argument("--visualization", default=None, help="what each run's dashboard shows (empty: no dashboard asked for)")
    at.add_argument("--memory", default=None, help="what runs keep in the automation's notes (the user's own instruction)")
    at.add_argument("--evolve", default=None, help="every N finished runs an agent proposes changes for review (0: off)")
    at.add_argument("--expect", default=None, help="notes, file: the sha256 of the text the edit started from")
    at.add_argument("--path", default=None, help="file: state.json or skills/<name>.md")
    at.add_argument("--delete", action="store_true", help="file: remove the skill")
    at.add_argument("--ts", default=None, help="override: the time of the run to mark")
    at.add_argument("--result", default=None, help="override: did_work, no_op or failed")
    at.add_argument("--run", default=None, help="dashboard: the run whose dashboard to show (default: the latest)")
    at.add_argument("--track", default=None, help="the track it belongs to (its id); its runs are listed there")
    at.add_argument("--degraded-after", default=None, help="health: failed runs in a row before it is marked as failing (0: off)")
    at.add_argument("--pause-after", default=None, help="health: failed runs in a row before it pauses itself (0: off)")
    at.add_argument("--template", default="code-review", help="ci-preview / ci-install: code-review, security-review, walkthrough, qa-smoke, docs-build")
    at.add_argument("--command", default=None, help="ci-preview / ci-install: the command a QA or docs workflow runs")
    at.add_argument("--input", default=None, help="fire: outside input to append to the brief (file, or - for stdin)")
    at.add_argument("--source", default="", help="fire: where the input came from")
    at.set_defaults(fn=_cmd_automation)

    it = sub.add_parser("intake", help="turn a pasted issue (text or URL) into a brief")
    it.add_argument("--text", default="-", help="issue text/URL, or - for stdin")
    it.set_defaults(fn=_cmd_intake)

    rd = sub.add_parser("readiness", help="check that a repo is ready to build in (JSON)")
    rd.add_argument("--repo", required=True)
    rd.add_argument("--engine", default="fake", help="builder engine whose CLI must be installed")
    rd.add_argument("--validator-engine", default=None, help="reviewer engine whose CLI must be installed")
    rd.add_argument("--criteria", default="", help="a JSON file of the project's own criteria (file or command)")
    rd.add_argument("--run-criteria", action="store_true",
                    help="run the command criteria (the app passes this only for a folder the user trusts)")
    _sandbox_flag(rd)
    rd.set_defaults(fn=_cmd_readiness)

    op = sub.add_parser("open", help="open a run in the desktop app (its practorum:// link)")
    op.add_argument("space", help="the run folder, <repo>/.practorum/run-…")
    op.set_defaults(fn=_cmd_open)

    s = sub.add_parser("status", help="show a run's features and validation state")
    s.add_argument("--space", required=True)
    s.set_defaults(fn=_cmd_status)

    vf = sub.add_parser("verify", help="check a run's signed merge record (exit 0: no problems, 1: problems, 2: no record)")
    vf.add_argument("path", help="the run folder, <repo>/.practorum/run-…, or a merges.jsonl somebody sent")
    vf.add_argument("--repo", default=None, help="compare with this repo's history (found from a run folder inside it)")
    vf.add_argument("--key", default=None, help="the public key file (key.pub) the lines must be signed with")
    vf.set_defaults(fn=_cmd_verify)

    a = p.parse_args(argv)
    # where the user answered, for the audit lines. In the environment: an older engine ignores it. Taken out: no agent of the run gets it
    a.origin = {"app": "app", "phone": "phone"}.get(os.environ.pop("PRACTORUM_FROM", ""), "terminal")
    with contextlib.suppress(Exception):   # audit lines that wait since a break go now, in a process of their own
        audit.start()
    kind, repo = _secret_scope(a)
    if kind:
        runsecrets.apply(kind, repo)
    import threading
    stops = ({s: signal.signal(s, _stop) for s in (signal.SIGTERM, signal.SIGINT)}
             if a.cmd in ("run", "approve", "resume", "revise") and threading.current_thread() is threading.main_thread()
             else {})
    from . import gitutil
    try:
        # a run's own engine in a repo the user trusted: its own git config holds there (filters, signing)
        with gitutil.own_config(a.cmd in ("run", "compare", "approve", "resume", "revise")):
            return a.fn(a)
    finally:
        for s, handler in stops.items():
            signal.signal(s, handler)


def _secret_scope(a: argparse.Namespace) -> tuple[str, str]:
    """(run kind, repo) whose run secrets this command gets; ("", "") for none. A run whose brief carries outside
    text (a webhook, an issue) gets none: that text could steer the agent to them."""
    if a.cmd == "run":
        if getattr(a, "outside_input", False):
            return "", ""
        return ("automation" if getattr(a, "automation", "") else "build"), str(project_repo(a.repo))
    if a.cmd in ("resume", "approve") and not getattr(a, "reject", False):
        try:
            auto = _saved(Path(a.space))[0].get("automation")
        except (OSError, ValueError, AttributeError):
            return "", ""   # settings that cannot be read could be an outside run's
        if isinstance(auto, dict) and auto.get("outside"):
            return "", ""
        repo = a.repo if a.cmd == "resume" else str(Path(a.space).resolve().parent.parent)   # <repo>/.practorum/<run>
        # an automation's run keeps its kind when the app builds it (approve) or resumes it
        return ("automation" if isinstance(auto, dict) and auto.get("name") else "build"), str(project_repo(repo))
    return "", ""


if __name__ == "__main__":
    import contextlib
    from .connectors import private_dir
    from .engine.cli_agent import stop_agents_on_sigterm
    from .worker import state_dir
    with contextlib.suppress(OSError):   # transcripts, briefs and logs: no other user of this Mac opens them
        private_dir(state_dir())
    stop_agents_on_sigterm()
    raise SystemExit(main())
