# Automations

An automation runs a saved brief by itself. It has a name and one trigger:

- `cron`: on a schedule. Either a time on chosen days (`--at 07:30 --days mon,tue,wed,thu,fri`;
  every day when `--days` is left out), an interval (`--every-minutes 30`, at least 5), or
  `--schedule` with a 5-field cron expression (`0 9 * * 1-5`, ranges, lists, steps, month and day names,
  `@daily`) or plain words (`every weekday at 9`, `mondays and thursdays at 17:30`, `every 2 hours`,
  `every month on the 1st at 8am`), read by a small fixed parser (`practorum/schedule.py`, no model).
  launchd has no ranges or steps, so the expression becomes one calendar entry per time (at most 600);
  a schedule that never matches a date, runs less than 5 minutes apart, or needs `L`/`W`/`#` is refused.
  The form shows the next three runs. An automation saved before schedules existed runs daily at 09:00.
- `watch`: when the repo's top folder changes.
- `git-hook`: on each commit in the main checkout.
- `after`: when another automation's run finishes (`--after nightly`, `--on any|done|failed`).
  A chain that would loop is refused. A plan that waits for approval does not chain.
- `webhook`: a `POST` to `http://127.0.0.1:<port>/hook/<token>`. One listener (a launchd agent,
  running while any webhook automation exists) serves them all, on 127.0.0.1 only, on a random
  port kept in `~/.practorum/webhooks.json`. Each automation has its own random token (compared in
  constant time); any other path, method or token gets 404, a body over 64 KB gets 413. With
  `--body on` the body is appended to the brief, marked as untrusted input; it reaches the run on
  stdin, never in a command line or a log. The tokens live in `automations.json` (owner-only).
  A payload filter (`--filter-path pull_request.base.ref --filter-op equals|contains|matches --filter-value main`;
  `matches` takes a safe pattern, `practorum/safe_regex.py`, never a full regular expression) starts a run only when the
  JSON body matches (a miss is a skip in the history); `--per-hour` (default 10,
  at most 60) caps the runs an hour, more requests get 429. `automation rotate` gives a new token: the old
  URL stops working at once.
- `cloud` (paid, the `cloud_triggers` entitlement; made in the app only): an event of GitHub, Linear, Slack or another
  service, sent to an address on our server (`/v1/hooks/<token>`). The server checks the sender's signature and passes the
  event to the computer that made the trigger, over the socket that the app keeps open: no open port and no polling. While the
  app is closed an event waits on the server for up to 24 hours, at most 200 for an account (the oldest goes first, and the
  overview counts it). A waiting event is locked with a key made from the address, of which the server keeps only a hash; the
  server can still read an event as it arrives. The app deletes it there once the engine has it (`automation event`, on stdin).
  From there it goes the way of a webhook: the body, 64 KB at most, is untrusted input in the brief, with the same payload
  filter and runs an hour (what they stop is a skip in the history). Each event counts once: the same signed body
  again (GitHub's **Redeliver** too) starts nothing for 7 days, unless the first was dropped before it came here. One that comes while a run
  of the automation works or has just ended is held and tried again, since the service does not send it twice.
  A new computer made from a copy of the old one's disk takes over its triggers: events go to the one that connected last, and
  removing the automation on either ends the address for both. To use both computers, make the automation again on the new one.
  The signing secret is on our server (encrypted) and at the service, never in `automations.json`, a log or a run. It is
  shown once; **Rotate secret** replaces it. Linear and Slack make their own, which you paste in. Without the entitlement
  the automation stays and its overview says why it does not run. Deleting it deletes its address and what waits for it.
- `github`: every N minutes (`--every-minutes`, default 10) your `gh` CLI lists one kind of event:
  `issue` (optionally `--label bug`), `issue-labeled` (`--label` required), `issue-comment`, `issue-closed`,
  `pr` (opened), `pr-review-requested` (yours), `pr-review`, `pr-review-comment`, `pr-merged`, `ci-failed`
  and `push` (`--branch`, default the default branch), `release`, `discussion` (`gh api` for comments,
  commits and discussions). The first poll only learns what is there; then the oldest unseen event starts
  one run, with the event (and any text others wrote in it) appended to the brief as untrusted input, so
  the run always waits for plan review and gets no connectors. Seen ids are kept in `<name>.seen.json`;
  a change of event starts learning again.

- `slack`: every N minutes (`--every-minutes`) your Slack token (the one saved for issue links, Settings → Connectors → Issue links)
  reads the channels in `--channels C0123456789,C…` (ids, not names, at most 10) and starts a run for each new
  mention of you, or with `--emoji eyes` for each message you reacted to with that emoji instead. The message is
  appended to the brief as untrusted input, like a GitHub event.

`--ask on|off` sets Ask before building (default on for a new automation; an edit keeps it). `--merge-approval
off|high|always` sets [Ask before a merge](safety.md#ask-before-merge); without it
(or with an empty value, which takes a saved one back) its runs ask as the project's default in the app says, then as
Settings say, then not at all; a later change there counts for its next run. When the automation belongs to a track, the stricter of
the two counts, also while the app is closed.
`--model`, `--effort low|medium|high`, `--cwd web/app` (a folder inside the repo) and `--description` are kept per
automation (an empty value removes one). The folder becomes the run's working folder (`run --workdir web/app`): the
planner and the builders start there, and the checks (test commands, file checks, the tester) run there and see paths
from there. The worktree is still the whole repo, because git needs the repo root: a builder may change files outside
the folder (its sandbox is the whole worktree) when the brief asks, but a check can only look inside it. The run checks
the folder again when it starts (inside the repo, no link out); a commit without it gets it empty. Automation runs
pass `--allow-notes`: nobody watches their end, so left-undone notes do not hold them.

**Memory and outcome.** Each automation has a folder `~/.practorum/automations/<name>/` (outside the repo). The
builders of its runs get three more tools from the ask server: `remember` (a short note for the next run),
`report_outcome` (`did_work`, `no_op` or `failed`) and `publish_dashboard` (one HTML page). They write
records in the run folder; after the run `fire` appends the notes to `notes.md` (newest 8 KB kept), saves the
page as `dashboard.html` (512 KB at most) and records the outcome in the history (without a report: failed
when the run failed, did_work when a feature committed something, else no_op). The next run gets the notes
fenced as data, like outside input. A run with outside input (a webhook body, a GitHub or cloud event, a chained run)
gets none of these three tools, so that text cannot leave a note. The run saves which it is in its `space.json`
(`"automation": {"name", "outside"}`, from `run --automation <name> [--outside-input]`), so a plan approved in the app
(or a run resumed there) keeps the three tools, or keeps them off; a note found in such a run's folder anyway
is marked `(outside input)`, and a brief that carries a marked note is outside input itself: its plan waits
for review, it gets no connectors and no memory tools. A plan approved later in the app is collected at the next trigger.
The app shows the dashboard in a frame with every sandbox restriction (no scripts, no same origin); the
app's content policy also keeps remote images and styles out.

**Health.** After 2 failed runs in a row (errors count, skips do not) an automation is marked as failing, after 5 it
pauses itself; both notify, and the Inbox lists it ("Failing automations" in Settings → Inbox). A run that
works clears it; Resume clears it and starts the count again. `automation health --degraded-after N
--pause-after M` changes the numbers (0 turns a step off; kept in `~/.practorum/automation-health.json`).

**Agents.** Describe it (the page header) and Review and improve (a row's menu) make one read-only agent
call each (`automation draft` / `automation improve`, `practorum/automation_agent.py`): a draft opens in the add
form, proposed edits show as a diff and Accept puts them in the Config form. In a chat, the agent has a
`propose_automation` tool: it only adds a card to the chat; Review and save opens the form (edits of an
existing automation open its Config tab), Ask before building starts on. Nothing an agent proposes is saved
until you click Save. Duplicate opens a copy in the add form.

**CI workflows.** The page's menu adds a GitHub Actions workflow to the repo: code review on each pull
request (the engine's agent CLI reads the diff read-only and posts a comment; it needs the CLI's API key as
a repository secret), QA smoke tests or a docs build (a command guessed from the repo, which you can change).
You see the diff first; Commit makes `practorum/ci-<template>` in a temporary worktree (your checkout and
branch stay as they are) and never pushes (`automation ci-preview|ci-install`, `practorum/ci_workflows.py`).

Commands (`--name` picks the automation):

    python3 -m practorum.cli automation install --kind cron --repo <repo> --brief brief.txt --engine claude-code --name nightly --at 07:30
    python3 -m practorum.cli automation list
    python3 -m practorum.cli automation fire --name nightly       # run it now
    python3 -m practorum.cli automation pause --name nightly      # or resume
    python3 -m practorum.cli automation history --name nightly    # newest first, last 50
    python3 -m practorum.cli automation schedule --schedule "every weekday at 9"   # what it means, the next runs
    python3 -m practorum.cli automation rotate --name hook        # a new webhook secret
    python3 -m practorum.cli automation remove --name nightly

- Install with an existing name to edit it. The history and the pause stay.
- A paused automation keeps its trigger. Each time it fires, it only records "skipped: paused".
- Each fire adds one line to `~/.practorum/automations/<name>.history.jsonl`: the run folder and
  done or failed, or why it was skipped (paused, a run in progress, the echo of its own run), or an error.
- The app's Automations page does the same. Each automation opens to Overview (runs, done,
  nothing to do, failed, outcomes, health, last and next three runs, notes, the webhook address and Rotate secret),
  Dashboard (when a run published one), History (with links to the runs), Flow and Settings (the edit form). **From template** starts from one of 18 ready briefs
  (dependency updates, fix failing CI, issue triage, release notes and more), kept in
  `practorum/automation_templates.json`.

## A task in your apps

An automation can also do a task in the apps on your computer, instead of a run that builds and checks code. In the form, choose
**Do a task in apps** under **What it does**, write the task in your own words and add the apps it may use. One agent session does the task
(`practorum/app_task.py`). There is no plan, build, check or merge, and the agent has no shell and no files: only the tools
for its apps.

- **Only Claude Code**, and only a trigger with no text from outside: a webhook, GitHub, Slack or a cloud event cannot start it.
- **The app must be open and the screen unlocked.** Otherwise the task is skipped, with the reason in its history. It is not started later.
- **When nobody is there** says what happens to an act that needs your yes: skip it and tell you (the default), wait up to 12 hours for
  your answer in the Inbox, or go ahead with the kinds you tick. The form can keep the choice of Settings → Computer use or
  have its own. Read [Computer use](safety.md#computer-use-off-by-default) before you tick anything.
- **You see what it did.** Each time has a report, its acts in words and the skipped parts with their pictures. Skipped parts are
  also in the Inbox. While it works, its page, its line in the menu bar and the stop keys can stop it.
- It works for at most 30 minutes; time that it waits for you does not count. The last 30 reports are kept, in
  `~/.practorum/automations/<name>/tasks/`.
- An agent's draft of an automation never picks apps or an answer for when nobody is there: you choose both.
