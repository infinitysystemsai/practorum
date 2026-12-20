# Tracks

A **track** (the rail's waypoints icon) is a long-lived goal in one project with a lead agent: a chat whose
agent plans the work and starts runs and chats for it. Start one from a template (ship a feature end to end, keep CI
green, triage and fix issues, pay down tech debt) or blank; then talk to its lead agent in **Thread**. **Agents** lists
the runs and chats it started with their status, **Tasks** its task list, **Logbook** its decisions and notes, **PRs** the
pull requests of its runs, **Files** the files its work changed, **Activity** every tool call it made (refused ones too),
**Settings** the switches below.

- The lead agent's tools come from `practorum/track_mcp.py`, an MCP server only that chat gets: `start_run(brief)`,
  `start_chat(prompt)`, `list_work`, `read_status(id)`, `add_task` / `update_task` and `note(text)`.
- It starts nothing itself. A start writes a request; the app takes it (every 2 seconds while it is open, on any page). Each request
  then **waits for your approval**: a card at the top of the track shows the whole brief or prompt with Approve
  and Decline (a toast says one came in; Decline tells the lead agent no). **Start work without asking** in its
  Settings (off by default, with a warning when on) skips that card. An approved request starts with the same calls as
  New run and a new chat: the folder's trust, the project's defaults and Settings (sandbox, permission rules,
  readiness), and **Ask before building** from the track (on by default; a warning shows while it is off), so
  each plan still waits in the Inbox. **Ask before a merge** is the track's own too (As the project says until you pick one): its
  runs then wait for your yes before they merge, and the lead agent sees `merge_waiting` but cannot answer.
  Its automations follow it too: the stricter of the track's and the automation's own setting counts. A request holds only the brief or prompt. Its chats start with your default
  access for chats, at most **Edit files** (on Codex **Sandbox + ask**: it works inside its sandbox and asks before anything more). With the app closed, nothing starts (the tool says so).
- Limits per track: how many of its runs and chats may work at once (a run that runs, pauses or waits for
  approval or a merge; a chat whose turn runs; default 2) and how many may start a day (default 6). Requests taken and not yet
  answered (waiting for you included) count as both. The tool refuses past them, and so does the app when it takes a
  request (the lead agent gets the reason), so the limits hold even if the tool's check is skipped. A request file
  that is a symbolic link is removed and refused.
- **Settings** in a track renames it and edits its goal; the lead agent gets the change with its next turn.
- The lead agent chat is always at Read only, whatever level is sent (the engine pins it; the chat shows the
  selector locked): it reads and calls these tools, and anything else asks you first
  (`claude` plan mode refuses every MCP tool, so a lead agent at Off runs in the CLI's default mode and is kept
  read-only by flags: `--tools=Read,Grep,Glob,ToolSearch` leaves it only the read tools, `--disallowedTools` denies the
  ones that write, run code or start agents and jobs (Bash, Edit, Write, MultiEdit, NotebookEdit, Task, Workflow, Cron…,
  worktrees, Skill), which a saved allow rule cannot bring back; `--allowedTools` names only these tools, `ask_user` and
  `propose_automation`,
  and its approval prompts read no saved chat rule, so every other prompt is sent to you).
- Stored in `~/.practorum/tracks/<id>/` (outside every repo): `meta.json`, `work.jsonl`, `tasks.json`,
  `logbook.jsonl`, `actions.jsonl`, `requests/`, `responses/`. Delete forgets the track; its runs and chats stay.
