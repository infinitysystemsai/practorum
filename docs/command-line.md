# Command line

`prac` keeps to the settings that a company put on the computer, as the app does: [Managed settings](managed-settings.md).

Running Practorum from a terminal, chats with loops, projects and the Inbox.

## Run it

Run the commands from this folder, or use `bin/prac` (the same command line, from anywhere once it is
linked into your PATH: `ln -s "$PWD/bin/prac" /usr/local/bin/prac`). The target repo needs at least one commit.

Demo with no keys (fake engine, DSL brief; its `test ::` line is the end-to-end check):

    python3 -m practorum.cli run --repo /path/to/a/git/repo --brief examples/todo.brief --engine fake

Real build on your subscriptions (plain-English brief in a file), with a
cross-vendor check — one engine builds, the other reviews:

    python3 -m practorum.cli run --repo /path/to/a/git/repo --brief brief.txt --engine claude-code --validator-engine codex

Each role can have its own model and reasoning effort (`low`, `medium`, `high`;
empty means the CLI's default). Planning uses the builder's engine; with no
`--plan-model` it uses the builder's model. `approve` and `resume` keep these settings.

    python3 -m practorum.cli run --repo <repo> --brief brief.txt --engine claude-code --plan-model <model> \
        --plan-effort high --effort medium --validator-engine codex --validator-effort low

Effort maps to `--effort` for `claude` and to `-c model_reasoning_effort=` for `codex exec`.

Each feature is built in a fresh git worktree, which lacks untracked files such as `.env` or
`node_modules`. To prepare each one, set it in **Settings → Worktrees**. It is saved as
`~/.practorum/worktrees/<repo path, with / as %2F>.json`:

    {"copy": [".env", "config/*.local.json"], "setup": "npm ci"}

`copy` lists paths or globs copied from your checkout; paths outside the repo are
refused and files the worktree already has are left alone. `setup` runs in the
worktree before the builder starts (with a timeout). The run log records it as
`worktree_setup`. A failed setup fails that attempt.
The file is kept outside the repo on purpose: a cloned repo cannot bring a setup command
that runs on your Mac. A `worktree.json` inside a repo is never read.

**Profiles and cleanup.** Settings → Worktrees keeps several named profiles per repo in the same file
(`"profiles": [{"name", "copy", "setup"}], "default": "<name>", "keep": 20`); the default profile's `copy` and
`setup` are also written at the top, so the engine reads them unchanged. A file from before profiles reads as one
profile named Default. A run picks a profile in New run → Advanced (`run --worktree-profile <name>`, saved with the
run, so approve and Resume keep it; the readiness check and every build and check worktree of the run use it), and a
chat's own worktree picks one in its workspace menu ("Work in an own worktree · <name>"; the app runs its copy and
setup through `practorum worktree-setup`, sandboxed to the worktree). None picked: the default profile. A profile that
no longer exists fails the setup with its name, never another profile's command. Cleanup lists the worktrees under `<repo>/.practorum/` (runs, chats, pull-request fixes) with
size and uncommitted files, and the app's leftover branches (`practorum-work/…`, `practorum/…`) no worktree has checked
out. Remove asks first; one with uncommitted changes or an unmerged branch is refused and named, and goes only after a
second confirm (Remove anyway); one a working run or chat uses is always refused. After the app makes a chat or
pull-request worktree, and after a run's engine exits (its worktrees made), the oldest clean run and pull-request
worktrees beyond `keep` are removed (their branches stay;
a chat's own worktree never is).

Limits: `--max-parallel` (builders at once, default 4), `--max-attempts` (per feature, 3), `--budget-steps` (50) and
`--budget-seconds` (1800), plus the guards below: `--budget-usd`, `--idle-minutes` and `--allow-no-e2e`. The app sets
all of them in New run → Advanced (each starts from Settings → General → Run limits); **Save as … defaults** keeps
them for the project, as numbers (an empty field is saved as the engine's default; defaults saved as text by older
versions still read). A track's runs send the same numbers.

**Readiness gate.** Before the first build (after approval, and again on resume) the run checks, in a fresh worktree
of HEAD: git and the engines' agent CLIs are installed, the checkout has no uncommitted changes to tracked files, the
worktree setup works, the repo builds, its services start, and each `tests_pass` command of the plan runs.

- **Build**: found conservatively in the worktree (in the run's working folder, when it has one), first match only:
  `package.json` with a `build` script and `package-lock.json` (`npm ci` when `node_modules` is missing, then
  `npm run build`) or `yarn.lock` (`yarn install --frozen-lockfile`, `yarn build`); `Cargo.toml` (`cargo build`); a
  `Makefile` with a `build:` target (`make build`, never the default target); `pyproject.toml` or `setup.py`
  (`python3 -m compileall -q .`). pnpm is not run (its store is outside the sandbox). Nothing found: no build check.
  The steps are fixed argvs (never a shell string made from repo text), run sandboxed, 10 minutes at most together;
  the output is kept in the run's `evidence/readiness/build.log`. A failing build fails the check.
- **Tests**: each command runs to its end (5 minutes at most), with the services up. Its result is shown ("passes",
  "runs; fails (exit 1): …"), but nothing is built yet, so only a command that cannot run at all (not found, not
  executable) fails the check, unless `--readiness-block-tests` (Settings → General → **Block on failing tests in the
  readiness check**) makes a failing or unfinished test fail it too.

The result is the `readiness` record and `documents/readiness.json`.
`--readiness block` stops the run with the failing checks as its reason; `warn` (the CLI default, so automations on a
repo with work in progress still run) only records them; `off` skips them. The app passes Settings → General →
**Check readiness before building** (Block by default). A run the gate stopped shows **Build anyway** under the
checks: it resumes the run past the gate (`approve --space <run> --proceed`), records `readiness_override` in the log
and `readiness.override` in the run folder, and later resumes of that run skip the gate too. The same checks run on
demand for a project:

    python3 -m practorum.cli readiness --repo <repo> --engine claude-code    # JSON; test commands from the latest plan

In the app: the project menu → **Readiness report** (the last result is kept in `~/.practorum/readiness/`). Only a plan
this app made counts: its run folder holds the app's `space.json` and nothing in it is tracked by git, so a cloned
repo that ships a `.practorum/run-*` cannot choose the commands. The app keeps `<repo>/.practorum` out of git with its own
`.practorum/.gitignore` (`*`), written by runs, chat worktrees and this report; your `.gitignore` is not touched.

Ask before building, then approve or reject the plan:

    python3 -m practorum.cli run --repo <repo> --brief brief.txt --engine claude-code --approve-plan
    python3 -m practorum.cli approve --space <repo>/.practorum/run-*            # build it
    python3 -m practorum.cli approve --space <repo>/.practorum/run-* --reject   # or end the run

Inspect, continue, or open a pull request for a run:

    python3 -m practorum.cli status --space <repo>/.practorum/run-*
    python3 -m practorum.cli resume --repo <repo> --space <repo>/.practorum/run-* --engine claude-code
    python3 -m practorum.cli pr --repo <repo> --space <repo>/.practorum/run-*
    python3 -m practorum.cli pr --repo <repo> --space <repo>/.practorum/run-* --draft   # as a draft PR
    python3 -m practorum.cli pr --repo <repo> --space <repo>/.practorum/run-* --no-line # without "opened with Practorum" at its end

### Ask before merge

Without `--merge-approval` a run, and each side of a `compare`, asks as the project's default in the app says, then as
Settings say, then not at all. A folder of a project counts as that project; a repo that is no project takes what Settings
say. With `--merge-approval high` a run waits for your yes before it merges a risky change, with `always` before each merge
(what is risky, and who can say yes: [Ask before merge](safety.md#ask-before-merge)):

    python3 -m practorum.cli run --repo <repo> --brief brief.txt --engine claude-code --merge-approval high
    python3 -m practorum.cli merge --space <repo>/.practorum/run-*                           # what waits, and why
    python3 -m practorum.cli merge --space <repo>/.practorum/run-* --feature login           # yes: merge it
    python3 -m practorum.cli merge --space <repo>/.practorum/run-* --feature login --reject --note "keep the old form"

The answer is for the change the run shows at that moment. The setting is saved with the run, so `approve` and `resume`
keep it. An answer you give while the run is stopped counts after a resume. The app shows the same merges as cards.

### Questions from the agents

An agent asks you before some commands, a delete for example, or when a decision is yours. The run waits. In a terminal it
prints the question, the whole command and how to answer it. Lines with a bar (`|`) in front are the agent's own words. The
end of the id stands for what you saw: an answer to a changed command does not count. From another terminal:

    python3 -m practorum.cli answer --space <repo>/.practorum/run-*                          # the open questions
    python3 -m practorum.cli answer --space <repo>/.practorum/run-* --id <id> --text allow   # yes to a command
    python3 -m practorum.cli answer --space <repo>/.practorum/run-* --id <id> --text deny    # no; or write why not

With no answer in half of the build's time limit, a command is not allowed, and the agent decides a question on its own. The
app shows the same questions as cards. A `compare` and an automation do not print them: use `answer` with the run's folder.

### Check a merge record

With the Team plan, a run signs one line in `<run>/merges.jsonl` for each merge (what it holds and proves:
[Merge record](safety.md#merge-record)). To check it:

    python3 -m practorum.cli verify <repo>/.practorum/run-<id>
    python3 -m practorum.cli verify merges.jsonl --key key.pub --repo <repo>    # a file somebody sent you

It prints the problems, then notes, then the key. Exit code 0: no problems. 1: problems. 2: no merge record there.
A run folder inside a repo is compared with that repo; for another place, name the repo with `--repo`. `--key` is the
public key the lines must be signed with. Without it, only one key for all lines is required, so compare the `SHA256:` text
with the sender's.

To let somebody else check your merges, send them `merges.jsonl` and `~/.practorum/merge-key/key.pub` (never the file
`key` beside it). Checking is free: they need no plan and no account.

## What a run does to your repo

- Merges land on the branch that is checked out. A run refuses to start while a
  merge or rebase of yours is in progress, and it never aborts one.
- If a merge would overwrite your uncommitted changes, the run stops and tells
  you which files to commit or stash.
- Run state lives in `<repo>/.practorum/`, which ignores itself (`.gitignore` with `*`).
- Work branches are `practorum-work/<run>/…`; they and their worktrees are removed
  when the run ends. A stopped (killed) run can leave some; `resume` cleans them.

## Loops in a chat

`/loop every 10m [max 5] [until DONE] <prompt>` (or the repeat button in the chat header) sends the prompt now and
then on that interval while the app is open (or, with Settings → Chats → Keep loops and goals running when the app is closed on, a small
launch agent sends the due turns every minute while it is closed), as a normal message with the engine, model, access and reasoning the
chat had when the loop started. It ends after its runs (10 when not given, at most 100), when a reply contains the
`until` text, when a turn fails or you stop one, or with **Stop loop** in the bar under the header (`/loop stop`). The
loop is kept in the chat's `meta.json`; the app's ticker (every 5 s) sends a run only while the chat is idle, and the
core refuses a second turn while one runs. The interval counts from the start of a run, at least 1 minute.

## Projects and the Inbox

A **project** is a name, a git repo and the run defaults saved for it. The switcher at the top of the
run list picks the open project: the list shows its runs, and New run starts from its defaults. Add one
with **Add project…** (pick the folder, give it a name). In New run, **Save as … defaults** stores the
builder, reviewer, models, efforts, run limits and "Ask me before building" for the project; anything not saved
falls back to Settings. A new chat works in the open project's repo. Projects are saved in
`~/.practorum/projects.json`:

    {"projects": [{"name": "web", "repo": "/Users/me/web", "defaults": {"engine": "codex", "approvePlan": false}}]}

- The repo must be a git repo; it is saved as the top of the repo. Names are unique (case ignored).
- On the first start the app's recent repos become projects, the latest one open. It does this once.
- A file that cannot be read counts as no projects and is kept as `projects.json.bad` at the next save.
- Removing a project only forgets it; its repo and runs stay.

The **Inbox** (⌘I) lists what needs you across all projects and chats: plans waiting for approval, merges waiting for your yes,
runs paused on a usage limit, failed runs, finished runs and chat turns, and agent questions with no
answer yet. Each item can be opened, marked done, or acted on (Approve plan, Merge or Send back, Resume now, Answer).
The rail shows the number of unread items; what you open counts as read. Read and done state is saved
in `~/.practorum/inbox.json`. The first look marks the runs and chat turns that had already finished as done.

- Keys (outside text fields): J / K move the selection, G G first, ⇧G last, Enter or O opens, E marks done (on a done
  item: restores it), U marks read or unread, ⇧E marks all shown items done, S opens the snooze menu, I shows the
  details panel. Chips show one type: plans, questions, paused, failed or finished.
- **Open / All**: All also shows the items marked done; Restore (or E) brings one back.
- **Settings → Inbox** picks which events make items (plans, questions, review comments, paused, failed, finished runs, chat turns);
  `list_inbox(kinds, all)` filters by it, so the unread count and the Dock badge follow. The unread count is also
  on the Dock icon (`set_badge`; none at 0).
- Snooze an item until later today (3 hours), tomorrow 9:00, next Monday 9:00 or a time you pick. It leaves
  the Inbox and comes back unread at that time.

**Organizing the run and chat lists.** Each row has a menu: pin it to the top, archive a run (the Archived filter
shows archived runs), or move it to a section of your own (you can also drag a row onto a section). The bookmark
button saves the list's filter, search and project as a view; click a view to bring them back. All of this, and the
Inbox snoozes, is saved in `~/.practorum/organize.json`:

    {"pinned": ["run:<run folder>", "chat:<id>"], "archived": ["<run folder>"],
     "sections": [{"name": "Release", "items": ["run:<run folder>"]}],
     "views": [{"name": "Failing", "mode": "runs", "filter": "failed", "q": "", "project": "<repo>"}],
     "snoozed": {"<inbox item id>": <unix ms>}}

The row menu also snoozes a run or chat (later today, tomorrow 9:00, next Monday 9:00; saved in `snoozed` under
the row's key): it waits in Snoozed at the bottom of the list until then, or until Wake now. Mark as unread marks the
row's inbox items unread (a dot shows on the row). The list can be grouped by status (runs) or read state (chats),
or by project; the rail's sections can be reordered by dragging or with ⌥⇧↑ / ⌥⇧↓ on a focused one. ⌘B hides the list.

**All runs and chats** (the rows icon in the rail) is one table of every run of every project and every chat
(`list_sessions`): name, kind, status, project, engine, last change and cost. Click a column to sort, filter by
kind, status, project or engine, search names; a row opens its run or chat.

An unreadable file counts as empty and is kept as `organize.json.bad` at the next save.
