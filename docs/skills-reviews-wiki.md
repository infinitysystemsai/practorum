# Skills, reviews and the wiki

## Skills

**Settings → Skills** lists the skills the agent CLIs can load, with name, description, source and path:

- `claude`: your skills in `~/.claude/skills/<name>/SKILL.md`, the project's in `<repo>/.claude/skills/`, and those
  of installed plugins (listed in `~/.claude/plugins/installed_plugins.json`, each in its `installPath/skills/`).
- `codex`: `~/.codex/skills/` (and its own `skills/.system/`) and plugins in `~/.codex/plugins/cache/`.

Grok Build loads the project's skills (`.grok/skills/`, `.claude/skills/`) and Practorum's own; this list does not show them.
The skills that your team shares are in Settings → Account ([Teams](teams.md#shared-skills-and-templates)).

View shows a SKILL.md; Show in Finder reveals it. A user or project skill is turned off with
`"skillOverrides": {"<name>": "off"}` in `~/.claude/settings.json` (the switch writes it and keeps the other settings);
a `claude` plugin with `claude plugin enable|disable`. Codex skills and plugins are shown read-only.
Add skill creates `<name>/SKILL.md` (front matter with name and description, then your instructions) in your skills
or the project's. The app reads and writes only inside these folders: a skill folder that links elsewhere is listed
but not read. `PRACTORUM_CLAUDE_HOME` and `PRACTORUM_CODEX_HOME` point it at other folders.

## Reviews and Stats

**Reviews** (the pull request icon in the rail) lists the open project's open pull requests through your own `gh`:
review requested from you (or a team of yours), from a team only, yours, all open ones, or the ones you opened here
lately (kept on this Mac), with author, update time and the state of their checks. The search box takes GitHub
qualifiers (`label:bug author:ann`; `is:merged` also shows closed ones); a search can be saved as a view. Paste a
`https://github.com/<owner>/<repo>/pull/<n>` link of the project's own repo to open it. Open one to read its
Conversation (description, comments and reviews, then the line comment threads), Files (the PR diff; comment on lines
with the same diff view as a run), Checks, a Guided tour and QA. Beside them:

- **Merge status**: conflicts, failing and running checks (required ones named), the review decision and what branch
  rules say. **Fix** starts the fix chat below with what blocks the merge (conflicts, failing checks, requested changes).
- **Auto-fix** (a switch per PR): a few seconds after the app starts, then every 5 minutes while it is open, a problem a machine reports (a newly failing
  check, by name; merge conflicts; the branch behind its base) starts that same fix chat in the background, at most 3
  a day per PR (more wait for the next day, or for **Fix**). Text written by others never starts an agent on its own:
  new comments and reviews give a notification and an Inbox item "New review comments on PR #n — Fix?", and their fix
  chat starts only when you click **Fix** there (comments already there when it was turned on are left alone). Each
  fix is listed under the switch. It never pushes on its own: the chat asks before most commands, and you push. A PR that is merged
  or closed, changes agent settings, or whose worktree cannot be checked out turns it off (the reason is listed).
  Kept in `~/.practorum/autofix.json`.
- **Fix ready to review**: when the PR's fix worktree (`<repo>/.practorum/pr-<n>`, used by Fix, Fix with agent and
  auto-fix) has changes or commits GitHub lacks, a card offers **Review changes** (the whole diff, new files too).
  From that review, **Commit and push to the PR…** asks first and names the local branch, the remote (and its URL)
  and the branch it lands on, with a commit message; on yes every change becomes one commit, pushed (never forced) to
  the branch `gh pr checkout` set up, a fork's too. Hooks do not run for that commit and push (the checkout's files
  come from the PR's author). If the worktree's branch, remote, push URL or target branch differs from what the dialog
  showed, nothing happens; the push goes to the confirmed URL itself, not the remote's name.
- **Reviewers, assignees, labels**: add from the repo's labels and assignable people, or remove.
- **Stack**: a PR whose base is another open PR's branch shows where it sits; click to go up or down. Rebasing the
  stack is left to your own tools.
- **More** (⋯): auto-merge on or off (with the chosen merge method), draft or ready, close or reopen, each after a confirm.
- **Comments**: reply (a quote in a new comment), react, and edit or delete your own; line comment threads can be
  replied to and resolved. Edits and deletes are checked with GitHub first: the comment must be yours and on this PR.
- **QA**: after a confirm, an agent (always `claude`, with only your own settings) starts the app from the PR's
  worktree and tries what changed, in the sandbox: it may write only in the worktree, the temp folders and its own folder
  in `~/.practorum/qa-rec` (its recording, which no other sandboxed command may read or reach), but it runs the
  PR's code without asking per command and can read your files and the network, so run it only for code you would run
  yourself. Without a sandbox it refuses. The report lists steps with pass or fail, and screenshots in order when this
  Mac has Chrome (else it says there is no recording). With **Testers may use apps** on for the project (Settings → Computer
  use), on a Mac and not for a fork, it may also use the app it started in its window; the summary says so. Kept per head commit in `~/.practorum/qa/<sha>.json`.

- **Guided tour**: one read-only call to the reviewer engine (Settings or the project's reviewer, else the builder)
  through `python3 -m practorum.review`. It can read the repo, not change it. It is kept per head commit in
  `~/.practorum/reviews/<sha>.json` and shows its tokens and cost; "Write again" asks anew.
- **Review**: Approve, Request changes or Comment (`gh pr review`, the text on stdin). Line comments you add in Files
  go with the review as one `gh api` call to the PR's reviews endpoint.
- **Merge**: merge commit, squash or rebase, after a confirm. The branch is not deleted.
- **Fix with agent**: tick the comments to act on (line comments and conversation comments), and a chat starts in a
  worktree on the PR's branch (`<repo>/.practorum/pr-<n>`, made with `gh pr checkout`) with them as its first message. Comments can come from anyone, so this chat starts at Edit files: the agent may edit files but asks before
  most commands. A pull request that changes agent settings or instructions (`.claude/`, `.mcp.json`, `.codex/`,
  `CLAUDE.md`, `AGENTS.md`) is refused: hooks and connectors in them would run commands; review those files by hand. The chat's
  `claude` agent also loads only your own settings there (`--setting-sources user --strict-mcp-config`), never the
  checkout's. Codex has no such switch, so this chat always uses `claude`, and Codex refuses to run in it.
  Commit and push from the chat's Changes sheet. A chat fits a review fix better than a run: it is one short follow-up,
  not a plan of features to merge.
- **Before a run's PR**: a finished run has **Review changes** next to "Push & open PR": everything it merged
  (`base..head`) in the diff view, a guided tour of it from the reviewer, and the PR button.
- Every `gh` call is an argument list run in the project's repo (never a shell); the repo must be a saved project and
  PR numbers must be whole numbers; logins, labels and comment ids are checked, and text goes on stdin. A missing `gh` or sign-in is said plainly (`brew install gh`, `gh auth login`).
  The app never switches your `gh` account.

**Stats** (the chart icon) adds up all projects and chats on this Mac: runs (done, failed), chats and turns, active
time (first to last record of each run, plus each chat turn), tokens and cost by engine and model, the longest run,
the top projects, and runs and chat turns per day for the last 365 days (UTC days): a heatmap of the year, the
last 30 days as bars, the current and longest streak of active days, and local badges (first run, 10 and 100 runs,
first chat, a week and a month in a row, a million tokens). Usage records carry no model, so a
run's are split by role: planning (plan model), building (model), and a feature's records after its handoff, which are
the reviewer's. Each run is read again only when its session files grow, each chat when its messages do.

**Results** shows four numbers for the runs that ended in the last 30 days, each beside the same number for the 30 days
before. A run counts once and whole, resumed or not, in the period its last record is in; a run still going or waiting for
you does not count. Nothing to count shows a dash. The question mark on each number says how it is counted.

- **Cost per merged change**: the cost of the ended runs, failed ones too, divided by the changes they merged. Runs without
  any cost are left out with their changes (the tooltip says how many), and a cost with estimated parts says "estimated".
  (**Cost per merged feature** is another number: all time, without the runs that merged nothing.)
- **Passed first time**: merged changes that needed no redo, of all merged changes.
- **Needed a redo**: changes with another attempt after a failed one, a new plan or a merge conflict, of all changes that
  builders started. A build that a usage limit cut off is not a redo. What a new plan makes of a change is that change's
  redo, not new work; it did not pass first time either.
- **Finished without you**: runs that finished with no question to you, no **Build anyway** and no secret let through, of
  all ended runs. Approving the plan or resuming a run does not count as help.

A deleted run stays in these numbers, unless it was deleted before the app counted them.

## Wiki

The **Wiki** page (book icon) writes docs for the current project with one read-only agent call (Read only,
the project's builder engine, a trusted folder only): 4 to 10 Markdown pages (overview, architecture, one per major
part) in `~/.practorum/wiki/<repo path, / as %2F>/pages/`, outside the repo. The page shows the list, a search over
titles and text, and the page itself; **Regenerate** writes them again (a failed try keeps the last wiki and says
why). Nothing goes into the repo unless you click **Export** twice, which copies the pages to `docs/wiki/` of a
trusted repo; it refuses when `docs`, `docs/wiki` or a page file is a symbolic link, so it writes nowhere else.

    python3 -m practorum.cli wiki --repo <repo> --out <folder> --engine claude-code
