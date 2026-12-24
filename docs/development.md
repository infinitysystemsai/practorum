# Development

Tests and the code layout.

## Tests

    python3 -m unittest                                # on Linux, tests/test_linux_session.py also needs the packages that the linux job installs
    node desktop/tests/ui-check.mjs                    # UI checks in headless Chrome, axe-core in both themes and three color presets (ONLY=text runs a subset)
    (cd desktop/src-tauri && cargo test --lib)         # Rust core
    (cd desktop && node demo/build.mjs && node demo/check.mjs)   # the website's scripted demo

The live tests of computer use (in `desktop/src-tauri/src/desk`) start real apps and take the front. They run only with
`PRACTORUM_LIVE_DESK=1`, which only the `desk` workflow sets, on Windows (Server 2025 and 11 on ARM), Linux with X11
(Xvfb) and GNOME on Wayland without a screen: never set it on your own computer (the Mac's need `PRACTORUM_LIVE_MAC=1`,
which no workflow sets). The `app` workflow installs the built app on Windows, Ubuntu and Fedora. On Windows and Ubuntu it
drives it with `desktop/tests/app-e2e.mjs`, which also tries computer use there; on Fedora it only checks that the package
installs and finds its libraries. `desktop/src-tauri/tests-live/spike` is
the program that measured what each system allows; `desk` still runs it and keeps its tables.

## Layout

    practorum/
      contract.py     features + checks
      space.py        context space (documents + session records)
      tree.py         session tree
      worker.py       build one feature in a worktree, commit, hand off
      validator.py    deterministic checks + the judge seam
      tester_apps.py  apps for the tester of a run and a QA pass: who gets them, and what counts as not tried
      runner.py       the run loop (plan -> build -> check -> gate -> merge)
      evidence.py     the signed record of a run's merges, and its check
      risk.py         ask before merge: the fixed rule for a risky change, and what waits
      budget.py       step / time ceiling
      gitutil.py      worktrees, commits, guarded merge
      chat.py         chat threads (one agent, saved as files)
      sandbox.py      confine a command's file writes (sandbox-exec, bwrap)
      gateway.py      keys the agent never holds: placeholders, the local address and the opened TLS that add the real key
      ask_mcp.py      MCP server: the agent asks the user, the app answers
      track_mcp.py  MCP server: a track lead agent's tools (start work through the app, tasks, logbook)
      desk_mcp.py     MCP server: computer use for a chat that turned it on (files requests; the app, desktop/src-tauri/src/desk, decides and acts)
      wiki.py         docs for a repo from one read-only agent call, kept outside the repo
      github.py       pull request for a run, through your own `gh`
      review.py       a pull request walkthrough: one read-only reviewer call
      automations.py  triggers: schedule, repo change, commit, after another, webhook, GitHub, Slack, cloud event
      schedule.py     cron expressions and plain-word schedules -> launchd calendar entries
      automation_agent.py  an agent drafts an automation or proposes edits (read-only, nothing saved)
      ci_workflows.py GitHub Actions workflows committed on a new branch (never pushed)
      intake.py       pasted issue text or link -> brief (Linear, Jira and Slack links are fetched)
      readiness.py    the checks before the first build, and the per-project report
      services.py     start, health-check and stop a repo's services around builds, checks and the readiness gate
      permissions.py  allow / ask / block rules for builder commands
      skills.py       the skills a builder's CLI can load, for the planner
      engine/         pluggable brain: fake.py, cli_agent.py
      cli.py          run, approve, merge, resume, status, verify, chat, pr, automation, intake
