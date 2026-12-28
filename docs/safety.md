# Safety

How Practorum keeps agents in bounds: the approval step, the sandbox, agent questions, trusted folders, computer use and run guards.

A company can lock the agents, the highest access level, connectors and more on its computers: [Managed settings](managed-settings.md).

## Safety: read this first

What protects you is the **approval step** and, after it, a **sandbox** for file writes:

- **Planning and review are read-only.** Those agent calls keep their permission
  checks on: they can read the repo, not write files or run commands. Claude Code gets only its read tools there, whatever
  mode and allow rules your own Claude Code settings have. A run whose brief holds outside text (a GitHub issue, a Slack
  message, a webhook, a cloud event) also gets none of the MCP servers of your own Claude Code settings.
- **The plan waits for you.** With `--approve-plan` (the desktop app does this by
  default) a run stops after planning. You see the features and every command
  the checks will run. Nothing is built until you approve; you can reject.
- **After approval, writes are sandboxed (on by default).** The build agent runs with its
  permission checks off, so the sandbox confines it: the `claude` builder, the worktree
  setup command and the plan's `tests_pass` commands (chosen by a model; one program with
  arguments, no shell, with a timeout) may write only in the feature's worktree, the temp
  folders and tool caches of its own. Reads stay open, and so does the network unless you turn on
  the limit (Settings → Advanced → Network in the sandbox, macOS). Codex builds in its own
  workspace-write sandbox. See [Sandbox](#sandbox) below.
- **A plain `run` does not ask; an automation asks unless you turn it off.** A new
  automation has **Ask before building** on: its run stops at the plan, you get a
  notification, and the plan waits in the Inbox. Automations saved before the switch, and
  ones you turn it off for, build at once. Use those on repos and briefs you trust.
- **A merge can wait for you too.** With **Ask me before a merge** (Settings → General, off by default; `--merge-approval
  high` or `always`) a run asks before it merges a feature. See [Ask before merge](#ask-before-merge).
- **Chat levels are enforced by the agent CLI.** Each engine has its own levels, from read-only to Full
  access, and the menu says what each one allows. They map to the CLI's own permission and sandbox
  options. Codex gets Full access (no sandbox) only after you confirm a warning.

## Sandbox

`practorum/sandbox.py` wraps a command so that it may write only in its worktree and this short list:

| Writable | Why |
|---|---|
| `$TMPDIR` (a folder of the run's own), `/tmp`, `/private/tmp` | temp files of every tool and test runner |
| each worktree's own folders among your temp and cache folders (macOS: `/private/var/folders/…/T/practorum-…` and `…/C/practorum-…`, removed with its tool caches) | what Foundation, xcrun, clang, Metal and Xcode keep there whatever `TMPDIR` says |
| new folders only, in your own temp folder (macOS): `TemporaryDirectory.*`, and xcodebuild's `TemporaryItems/NSIRD_xcodebuild_*` | a swift build step and xcodebuild that do not use the worktree's own folder; files may be added inside a new folder there, but nothing there may be written into once it is there, and no link may be made there |
| `/dev` | `/dev/null` and terminals |
| tool caches of its own, in `~/.practorum/caches` | npm / npx, pip, uv, Yarn, Bun, Deno, cargo, Go, Playwright, Puppeteer, Cypress, Electron, clang modules, ccache, Composer, and what follows `XDG_CACHE_HOME` |
| `~/Library/Keychains/login.keychain-db` (macOS), the agent CLI only, not when `CLAUDE_CODE_OAUTH_TOKEN` is set | the `claude` CLI saves a refreshed sign-in there |

Checks, setup commands and services (everything but the agent CLI) may not write the login keychain, read
`~/Library/Keychains` or run `/usr/bin/security`: an item that tool saved (the app's own secrets too) is read by it with
no prompt. The agent CLI keeps all three, as `claude` reads and saves its sign-in through `security`, so a command the
agent runs can still reach them (read every Keychain item, delete the login keychain); `security` is on the default ask
list for that. A `claude` build on a model source with a key needs no sign-in, so it loses all three as the checks do
(on Linux the keyring is closed to every sandboxed command, the agent CLI too).

**Claude sign-in.** The app never asks for or keeps a Claude account sign-in (Anthropic's terms do not let apps
store Claude.ai credentials or tokens). Claude builds use Claude Code's own sign-in: run `claude` once and sign in
there with your Claude plan. To use an Anthropic API key, Amazon Bedrock or Google Vertex instead, add a model source
(Settings → Model sources). An older version kept a `claude setup-token` token; the app deletes it at start. A
`CLAUDE_CODE_OAUTH_TOKEN` you set for Claude Code in your own shell is taken out of the engine's environment and
given only to each `claude` CLI it starts, whose sandbox is then the checks' one: no write to the login keychain, no
`~/Library/Keychains`, no `security`. It and the model-source keys are masked in run records and chat transcripts.

**Keys the agent does not hold.** The key of a model source and the keys and sign-ins of remote connectors stay in the
engine's memory (`practorum/gateway.py`). The agent CLI gets an address on this computer (`http://127.0.0.1:<port>`) and a
random placeholder that looks like the key; the engine puts the real key into each request on its way out. A command of
the agent finds the key neither in its environment, nor in the one any program of the run started with, nor in a file or a
record. The rules:

- The key goes only to the service it belongs to, and only in its one header. The service's certificate is checked.
- The address answers only to a request that holds the placeholder. Once the engine ends, the placeholder is worth nothing.
- When the service repeats the key in an answer, the agent sees the placeholder: in plain text, in base64 and with the usual
  escapes. Another way to write it (reversed, in capitals, with spaces in it) is not seen, and an answer that says it is in
  a way to write text where letters are not plain bytes (UTF-16, for example) is refused. So give a key only to a service you
  trust with it.
- When an answer has only a part of the key, 10 or more of its secret characters (13 for a key of `0-9` and `a-f`), the answer
  ends there, the run's records say so, and the key is not used again in this run. A service that repeats what a tool sends could else tell it, guess by guess, what the key is. Fewer
  characters, such as the last 4 that many services show, come through. So a service that gives back the piece of the key a
  tool asks for (its first 5 characters, then the next 5) can tell all of it, piece by piece: nothing here sees that. A connector's or a model source's key with fewer than 20
  letters and digits has less: only all of it is hidden, a part comes through, and one under 8 characters is not hidden in answers.
- The placeholder must stand alone in its header: after one word such as `Bearer`, or as the user or the password of `Basic`.
  Any other text beside it is refused.

**The agent can use the key but not read it.** A command may call the service with the placeholder, so give the key few
rights. Not covered: the agent CLI's own sign-in and the cloud sign-in of Bedrock and Vertex; a connector that is a program on this
computer (it starts with its keys in its environment); a key in a connector's address; a connectors file of your own given with
`--mcp-config`; a key read from an environment variable, which every program you start has; and a service that hands out new
keys. A build on the CLI's own sign-in, a chat and a run with no sandbox can still read the Keychain, where the app
keeps these keys (above).

**Run secrets hidden from the agent.** With **Hide from the agent** on (Settings → Secrets → For runs), a run's commands get
a placeholder in place of the key: the agent, its checks, the setup command and the services. They go out through a small
proxy in the engine. It opens the TLS of exactly the hosts you name and puts the key into the one header you name. It does
not read the traffic to any other host. The rules above hold here too, and these:

- A certificate is made for the run, for those hosts only. The key that signs it is never written to a file and is dropped
  after one use. No certificate goes into the Keychain: the run's commands learn of it from variables such as `SSL_CERT_FILE`
  and `NODE_EXTRA_CA_CERTS`, with a file in `~/.practorum/ca` that also has the certificates this computer trusts.
- A tool that does not accept the certificate gets no answer and no key. The run says so. The real key is never given instead.
- When the key cannot be hidden, the run goes without it and says why: no sandbox, no `openssl`, a value with fewer than 20
  letters and digits, the same value in a variable of your own shell (every program you start can read that), or, on Linux, a
  session bus that the sandbox cannot close (see [Linux](#linux-your-desktop-session)).
- On macOS the value is in a keychain file of its own, in `~/.practorum/hidden`, which no sandboxed command may open. On
  Linux it is in the Secret Service, which no sandboxed command reaches, the agent CLI included, unless the bus is one that cannot
  be closed.
- In such a run a command cannot use Docker, as a container could open what the sandbox closes.
  On macOS it reaches no socket and no named pipe outside its worktree and a temp folder of its own (`TMPDIR`), and it cannot
  remove or move a folder in `/tmp`. On Linux `/tmp` is that folder: the command does not see what else is in yours.
- **Codex**: the commands Codex runs get no placeholder, and in such a run they get no network and cannot ask for more rights. With a
  network they could ask the Keychain themselves. The run's checks, setup and services do get the placeholder.

| Tool | With a hidden key |
|---|---|
| `curl`, `git` over https, npm, pip, uv, cargo, Python (`urllib`, `requests`, `httpx`), Node 24 | works |
| Go programs such as `gh` | on Linux yes; on macOS those built with Go 1.27 (`gh` 2.108 is one); older ones refuse the certificate |
| The Python 3.9 of macOS with `urllib`; Node 18 | does not work |
| HTTP/2 only (gRPC), web sockets, signed requests (AWS), a key in an address or a body | does not work |

While a host has a hidden key, a tool that refuses the certificate cannot reach that host at all in this run. A company certificate that is
only in the Keychain is not known to the run's tools: name its file in `SSL_CERT_FILE` before you start the app. A company proxy
in `HTTPS_PROXY` stays in use when it is an `http://` one, so while a run goes on, a program on this computer can use that
proxy, with its sign-in, through the engine.

A run secret that is **not** hidden is in the environment of the run's commands. On macOS any program that runs as you can read
the environment of another one, also from inside the sandbox (its rules have no way to forbid it), so a run that goes on at the
same time can read it. Hide a secret that matters.

Not covered: a run with no sandbox; a chat; a program of yours that takes commands on a network port (Docker, a browser's
debugging port) or, on a Linux older than 6.12, through X11; a run with no hidden secret of its own that may use Docker, or Codex with the network on:
it can ask for the store. On macOS a command of another run can see the placeholder and use the key while this run goes on, but
not read it.

`~/.claude` and `~/.claude.json` are not writable on purpose: a real sandboxed `claude -p` build runs without
them, and the settings and hooks there would run unsandboxed later. Things this list leaves out (a pnpm
store in `~/Library/pnpm`, Gradle and Maven in `~/.gradle` and `~/.m2`) fail inside the sandbox: turn it off for such repos.

**Tool caches.** The caches your own programs share (`~/.cache`, `~/Library/Caches`, `~/.npm`, `~/.cargo`) and the rest of
`/private/var/folders` (your cache folder, xcrun's list of where each developer tool is, clang's modules) are read-only in the
sandbox: what a command planted there would run later outside it, as a shell start file in `~/.cache`, an `npx` package, an
unpacked crate or a compiler's module does. Each worktree gets cache folders of its own instead, in `~/.practorum/caches`, and
each tool is sent there by its variable (`npm_config_cache`, `PIP_CACHE_DIR`, `CARGO_HOME`, `XDG_CACHE_HOME` and the others in
`CACHE_VARS` in `practorum/sandbox.py`). Every command of that worktree shares them, so its second install is warm. They go
when the worktree is removed, or after 30 days with no command; while it lives they grow as each tool's cache does for that one
project (its downloads: tens to hundreds of MB for a Node or Rust project). A new worktree downloads its packages again.
Browsers Playwright has already downloaded, and cargo's `config.toml`, are used read-only from where they are (no new download,
no sign-in). npm's native builds (node-gyp) find the headers they downloaded before, but cannot download those of a Node
version new to this computer: run that install once outside. A tool with a cache folder and no variable for it may warn that it
cannot save there (SwiftPM does) or fail. Each run's commands also get a `TMPDIR` of the run's own, removed when it ends, and on macOS
each worktree gets temp and cache folders of its own among yours (`DIRHELPER_USER_DIR_SUFFIX`), where macOS's own tools keep what
they would keep in yours; they go with its tool caches. A swift build leaves a few small folders in your temp folder that it cannot remove there; macOS removes old temp files. One gap stays: while an xcodebuild you run outside the sandbox is saving a file, a sandboxed command at that same moment
could remove or rename the copy xcodebuild stages in `TemporaryItems/NSIRD_xcodebuild_*`, and so change the saved file.

The sandbox also keeps
the worktree's `.git` pointer read-only (the runner checks it again before it commits), and it blocks
starting apps, sending Apple events, giving launchd a job, and adding a login or background item, which would run outside it. On macOS it also refuses to start a helper service (an
XPC service, which a program's own app can carry): it would run outside too. So an app that shows web pages with the macOS
web view draws nothing while it is tested inside the sandbox. On macOS it also refuses changes to any app's settings
(its preferences, as `defaults write` makes them), which that app would act on later, outside: a program in it still reads
back what it sets while it runs, but nothing is saved. An app that a run built also cannot read the settings of your other apps. It is a guard, not a full security
boundary: do not run work you do not trust with the sandbox as your only guard.

- **macOS**: `sandbox-exec` with a profile that allows everything except file writes, then allows the list.
- **Linux**: `bwrap` (the tree read-only, the list bound writable). Without `bwrap` a run records a
  `warning` once and runs unsandboxed; so does any other system. Your desktop session is closed too: see
  [Linux](#linux-your-desktop-session).
- **Both**: an open `tmux` or `screen` is closed to every command in this sandbox. One that a command starts itself keeps its
  sockets in a temp folder of the run.
- **Both**: the folders of the list stay where they are. A command cannot move, remove or replace one, or a folder above it, and it cannot
  make a link where one is not there yet. What is inside stays writable: `rm -rf "$TMPDIR"` empties the folder and then says that it
  cannot remove the folder itself. On Linux a move between such a folder and the one above it is a copy.
  An extra folder from Settings that leads to another place than when you saved it stops the command, and the message says where it leads.
- **Every run**, also one with Codex or without a sandbox: before a command or the run's own git starts in a worktree, Practorum looks whether it
  is still the folder it made. If not, that step fails and nothing is done there. A project that you keep behind a link works.
  Without the sandbox above, a process that goes on after its command could still change the folder after this look.
- **Off**: `run --no-sandbox` (saved with the run, so `approve` and the app's Resume keep it; `resume`
  takes the flag too), or the switch in
  **Settings → General**. Each builder's `worker_start` record says which sandbox it used
  (`sandbox-exec`, `bwrap`, `codex` or `""`); the feature panel shows it.

### Linux: your desktop session

No sandboxed command of a run or a QA pass (the agent CLI, checks, the setup command, services) reaches your desktop session, whatever the
agent signs in with, except for what the last line of the table and "What stays open" say. A chat with Claude Code does not run in this sandbox. The run needs no setting for it.

| Closed | From |
|---|---|
| All of `/run/user/<your id>`: the session bus, the accessibility bus, the keyring, Wayland, sound, rootless Docker and Podman. The command sees an empty folder | every Linux with `bwrap` |
| The key files of your X server, its socket in `/tmp/.X11-unix`, and the variables that name any of these (`DISPLAY`, `DBUS_SESSION_BUS_ADDRESS` and others) | every Linux with `bwrap` |
| The system's bus (`/run/dbus`) | every Linux with `bwrap` |
| Sockets that have a name but no file, as X servers and some buses also open | Linux 6.12 or later, where its Landlock is on |

Where the last line does not hold and an X server or a bus listens on such a socket, the run records a `warning` once, in the same place
as the one for a missing `bwrap`: "the sandbox cannot close the windows on your screen (X11) on this system". A QA pass says it in its summary.
Every system with a kernel before 6.12 is like this: Ubuntu 22.04, Ubuntu 24.04 with its first kernel (6.8), Debian 12, and WSL with an older
kernel. `uname -r` shows yours. A newer kernel closes it. The warning also comes for a session bus on a network address, which no kernel closes.

What this stops inside a run, on purpose:

- A keyring lookup: git's credential helper for the keyring, or `gh` with its token in the keyring. A token in a variable or in `gh`'s own file works.
- An ssh agent under `/run/user`, where GNOME and others have it. `git fetch` over ssh then says `Permission denied (publickey)`, or that the host is not
  known while the agent is also kept from your secret files (`~/.ssh`). The run does not need it: Practorum merges, pushes and opens the pull request outside the sandbox.
- A window on your screen. A headless browser works, and so does a program on a screen of its own (`xvfb-run`).
  A bus of its own (`dbus-run-session`) starts on Ubuntu 22.04 but not on 26.04, where it asks AppArmor in a way the read-only tree refuses.

The sandbox closes what is there when a command starts. A key file of the X server that is replaced while the command runs, or a `tmux` with a
socket in a place of its own (`tmux -S`), is not covered.

What stays open: the network with the ports on this computer, and a program of yours that takes commands on a socket somewhere else.

**Docker and your SSH agent, on Linux and macOS.** A sandboxed command reaches neither. A container can open any file of yours, and an agent
signs in as you. For tests that start containers turn on **Settings → General → Builds may use Docker** (`"docker": true` in
`~/.practorum/sandbox.json`); then the sandbox no longer protects your files from such a build. A run with a hidden secret never gets
Docker, and the SSH agent has no switch. The usual places of Docker, Podman, containerd, Colima, Lima, OrbStack, Rancher Desktop and
Incus are closed, and the ones `DOCKER_HOST` and `SSH_AUTH_SOCK` name. Not covered: Docker on a network port, and a socket that only a Docker
context names.

**Browsers in a build on Ubuntu 24.04 and later.** With the `.deb`, a command in the sandbox gets no capabilities, also not in a
namespace of its own. A browser that makes a sandbox of its own, such as Chrome started by Puppeteer, cannot do so there: start it with
`--no-sandbox`. Our sandbox stays around it.

**The Browser panel's cookies.** The panel shows a dev server through a small proxy that keeps the page's cookies. On macOS it listens on
the ports 47800 to 47863, which the sandbox closes, so a build also cannot use a server of its own there, and the panel shows no page from them. On Linux the proxy gives the
cookies only to the app's own web view. On Windows a build runs in WSL, which does not reach the proxy, unless you set WSL to mirrored
networking: then a program in it could use the cookies of a page in the panel. A program outside the sandbox on macOS can too.

**Codex** brings its own sandbox, which closes all this as long as its network is off, as it comes. With `network_access = true` in your own Codex
settings, its commands reach your desktop session on Linux. Your setting stays as it is, and the run records a `warning`. Only the main part
of `~/.codex/config.toml` counts: a profile or a repo's own `.codex/config.toml` cannot turn the network on for a build.

**Grok Build** runs in the sandbox above in runs and in chats, and the switch in Settings does not turn it off. It gets a small home of its own in
Practorum's state folder, which no other command can read. The keys of your connectors are there only while a turn runs. Of your `~/.grok` it can change only the sign-in file, which `grok` renews, so a command it runs can read that sign-in too.
Every other sandboxed command cannot read `~/.grok`. Grok also cannot read the plugins and settings of your other agents
(`~/.claude/plugins`, `~/.claude/settings.json`, `~/.cursor`), which it would start by itself.

**macOS permissions of the app.** macOS lets a program use the Accessibility and Screen Recording permission of the app
that started it, even in the sandbox. So what Practorum starts gives them up first, and everything such a program starts
goes without them too: they cannot click or type in other apps, or read their windows, because Practorum may. Their own
permission, if you gave it one, still counts. If that cannot be set up, the program does not start.

- **What gives them up**: the engine with all it starts (agent CLIs, checks, setup commands, services, a model source's
  key helper, its own git with a trusted repo's filters and signing), the app's own git (Commit, push, pull, new
  worktrees, with a trusted repo's hooks), `gh` and `glab`, the Terminal panel, a worktree's cleanup command, a
  connector's test, plugin and skill commands, updates of the agent CLIs, and the macOS programs that read a PDF or an
  office document for a preview, a search or an attachment. Those get a copy of the file. This is also so in a chat with
  **computer use** on (below): there the app itself acts, never the agent's programs.
- **A permission you give later** does not reach them either, nor a program that a hook or a cleanup command left running.
- **What keeps them**: eight of Apple's own programs at their fixed places, with Practorum's own arguments: `screencapture`
  and `sips` for the pictures of computer use, `open`, `afplay`, `ditto`, `du`, `security` and `launchctl`. Practorum itself
  looks for programs only in the folders of macOS, so a program of the same name in your own PATH never runs with its
  permissions, also not during an update of Practorum.
- **Closed-app loops** are started by macOS as Practorum itself, which may have its permissions; the engine it starts does not.
  An automation that fires on its own is started by macOS too, as the engine's Python and not by Practorum, so it should
  not have Practorum's permissions. That was read from the code, not tested in the installed app.

The folder questions of macOS go by the same rule. If a project is in Documents, Desktop, Downloads or iCloud Drive, or on
an external or network disk, macOS can ask about the folder again in the name of git, `gh`, the engine's Python, the shell
in the Terminal panel or an agent. Allow it, or that program cannot read the project. A preview works from a copy and does
not ask again; only a file on another disk than your home folder is read where it is, so there macOS can ask for the
preview too. Other permissions (Full Disk Access, Automation, Local Network) probably follow the same rule; that was not
tested.

## Agent questions

A build or chat agent that is blocked on a real decision can ask you. `practorum/ask_mcp.py` is a small MCP
server the agent CLIs start next to your connectors, with a tool `ask_user(question, options?)`. The question
appears as a card at the top of the run or chat (with a macOS notification); your answer goes back to the
agent. A run that you start in a terminal [prints it there](command-line.md#questions-from-the-agents). With no answer in time (half the turn's timeout), the agent is told to decide and say what it
assumed. In chats below Full access, the `claude` CLI's permission prompts come to you the same way, with a rough
risk label (read-only, writes files, network, deletes, runs shell): allow once, for this chat, or always
(a saved rule), or deny. A rule is a tool and a pattern where `*` stands for any text (`Bash` `git status *`,
`Edit` `/repo/src/*`). The card shows the pattern it will save beside both rule buttons, and you can edit it. It
offers the exact call (the command, or the file's real path with relative paths taken from the chat's folder);
only a command of a short read-only list (`ls`, `cat`, `head`, `tail`, `wc`, `pwd`, `grep`, `rg`, `find`,
`git status/diff/log/show`) whose arguments keep it read-only (no `find -exec/-delete`, `rg --pre`,
`git diff --output`) gets a wildcard over its arguments. A wildcard covers only a command that parses, has no
`; && | > $(` and whose program does not run project code: `npm`, `yarn`, `pnpm`, `bun`, `npx`, `make`, `just`,
`cargo`, `go`, `pytest`, `gradle`, `mvn`, `docker`, interpreters and shells (`python`, `node`, `ruby`, `perl`,
`bash`, `sh`, …), `env`, `xargs`, `sudo` and any `./script` need an exact rule. Path rules are matched against
real paths, so a symlink is judged by where it leads. Too broad a rule is refused when saved and ignored when read:
`*` alone, a wildcard program, `<program> *` for one of those runners, and any pattern with `..`.
Rules for good are in `~/.practorum/chat-permissions.json` (shown and removable in Settings › Permissions; the
`permissions.json` beside it holds the allow / ask / block lists for builds), a chat's own in its folder's
`permissions.json`; a call a rule covers is allowed without asking (a notice says so). Only chats read these
rules: a build's ask server reads none, so a build's ask rule always reaches you.
Codex has its own sandbox, so the app shows its own levels for it:

- **Read only**: `--sandbox read-only`.
- **Sandbox + ask**: `--sandbox workspace-write`. Commands run without asking inside the sandbox. What it stops (a command
  outside it, a file outside the folder, a connector's tool) is a permission card with the same buttons and saved rules as
  Claude Code's. A patch asks once per file; a file it deletes or moves away has its own tool name, `Delete`, so an `Edit`
  rule does not cover it. No rule counts, and none can be saved, for a command that starts in another folder than the
  chat's, for `git` (it runs what a repo's own config names), and for a connector from your own Codex settings. Refused
  without a card: what it cannot show in full, a patch that goes through a symlink or also changes files in the chat's
  folder, and every request while the sandbox may write the app's own state folder (the chat's folder holds it, it is in a
  temp folder, or your Codex settings make it writable), because a command in the sandbox could write the answer there.
  The cards need Codex's app server; with `PRACTORUM_CODEX_EXEC=1`, or when it does not start, such a request fails.
- **Sandbox + review**: `--approve-for-me`. The same sandbox; Codex's automatic review decides what needs more.
- **Full access**: `--sandbox danger-full-access`. Any command and any connector's tool, with no sandbox and no questions.
  The app asks before you turn it on (in a chat, in the plan pane and in Settings → Chats), the shortcut that changes the
  level skips it, a chat a track starts never gets it, and a plan turn stays read only. It is saved as its own level
  (`full`): a chat or default saved as `high` from before runs as Sandbox + review.

`propose_automation` never prompts at any level: it only shows a card, and nothing is saved until you confirm there.

## Trusted folders

The first chat turn or run in a folder asks whether agents may work there (**Trust folder** or **Keep restricted**; an agent there reads files and runs code,
and in a trusted folder also loads the folder's own agent settings, whose hooks and connectors run commands).
The answer is kept in `~/.practorum/trusted.json` and covers the folders inside (a chat worktree follows its repo).
In a folder you do not trust, `claude` chats start with `--setting-sources user --strict-mcp-config` (the same
switch pull-request checkouts get), Codex chats do not start, and runs do not start. The core enforces this in
`send_chat` and `start_run`, in every one-off agent call (a PR's guided tour, PR text, review guidelines, a run's
guided tour: they run as untrusted chats do), and for automations (saved, drafted and run now only for a trusted
repo); Approve, Resume and Revise continue only a run this app started in a trusted repo, never a `.practorum/run-*`
a repo ships. Settings › Permissions changes or forgets a decision. Runs an automation starts outside the app are
not checked again.

Records (in the builder's session log, or in the chat's `messages.jsonl`):

    {"event": "question", "id": "q-<hex>", "text": "...", "options": [...]}
    {"event": "question", "kind": "permission", "id": ..., "tool": "Bash", "input": {...}, "risk": "deletes", "pattern": "..."}
    {"event": "answer", "id": ..., "text": "..."}          # also "timeout": true or "closed": true

A question with no answer record of the same id is open. The app answers with
`answer_question(space | chat, id, text)`, which writes `<run or chat folder>/answers/<id>.json`.
The terminal's `answer` also writes `shown`, a code of the question it showed; with another code than the waiting question's
the answer counts as none.

**The planner asks first.** A run the app starts passes `--questions`: its planner gets the same tool and may ask up
to 3 short clarifying questions before it writes the plan (each waits 5 minutes at most; the plan call then has the
build timeout). The answers come back into that planning call and are kept in the plan as `clarifications`, so a
**Request changes** re-plan sees them too. Without `--questions` (automations, the plain CLI) nobody is asked: the
planner decides and lists what it settled in `assumptions`. A waiting plan shows both.

## Computer use (off by default)

> **Warning.** With computer use on, an agent looks at and works in other apps on your computer, as you. A wrong click can send
> a message, delete something or buy something, and pictures of the apps go to the AI provider of the chat. List only the
> apps the task needs, and read each question before you allow it.

The agent works **in the background**: you keep the mouse, the keyboard and the app in front. It gets a small server
(`practorum/desk_mcp.py`) that only files requests in the chat's folder. The app (`desktop/src-tauri/src/desk`) checks
each request, asks you, acts and answers. It is in the app on the Mac, on Windows and on Linux. Windows and Linux can do
less than the Mac: the dialog lists what it cannot do there, and on Linux it marks the switch **Limited**. See
[Computer use on Windows and Linux](#computer-use-on-windows-and-linux).

- **Per chat, off by default.** **Computer use…** in the **⋯** menu of the chat → **Let the agent use this Mac** (this computer, on Windows and Linux). Only a
  turn of this chat that the app started can use it: no side chat, no chat in a folder you do not trust, and no
  read-only turn (Plan first, Auto: Off). Nothing happens while the screen is locked. The app keeps its own copy of the
  switch and the app list, and the chat's file can only take away from it. Stop and the switch keep the names you
  confirmed, but nothing is allowed until you turn it on again; a deleted chat is forgotten. A chat that had it on in an older version, or
  an app that is only in the chat's file, must be confirmed once: the bar under the chat header says so, and
  until you confirm or remove such a name in the dialog, you can change nothing else there but switch computer use off.
- **Runs and automations, off by default (Settings → Computer use).** The tester of a run may use apps when you turn on
  **Testers may use apps** for its project, and an automation that works in apps uses the ones on its list. Both need the sandbox,
  a trusted folder and no text from outside. The list you confirmed is the yes for the first use of
  each app, so these do not ask again. For an act that needs a yes, **When nobody is there** decides: **Skip it and tell me** (the
  default; what was skipped is in the Inbox), **Wait for me** (the question waits in the Inbox for up to 12 hours; Codex cannot
  wait, so there it is skipped), or **Do what I tick** (acts of the kinds you tick, Send, Delete or Pay, go ahead **without
  asking**, all others are skipped). Text inside an app can trick an agent into such an act.
- **Which testers get apps.** Only the agent that tries a stage's [user tests](how-it-works.md): no plan, build, check or lead
  agent of a run ever does, and no tester that runs in Codex. The same switch lets the
  [QA pass](skills-reviews-wiki.md) of a pull request use the app that it started itself, and no other, on a Mac: not for a
  pull request from a fork, and not in an automation. The app checks its own copy of the switch, the list and the job; nothing
  in the repo, the plan or the run's folder can turn this on.
- **What a tester did not try.** A user test may end as **Not tried**, which is no failure and starts no repair. The app must
  have a reason for it: it wrote down the act it skipped (one skipped act excuses one test), it gave no tools or took them away
  (a Stop, a quit), or the system cannot show the window of the built app (Linux, and Windows without the switch for built
  programs). Without a reason the test counts as failed, and so does a test that was tried and failed, whatever happened later.
  **What this does not prove:** once the tools are refused or gone, or no window is possible, the tester's word decides which
  tests needed them. It could call a test "not tried" that it could have tried in another way, so look at those yourself.
  When you pause the run and the app takes the tools away, the whole test is done again after Resume, unless all passed.
- **What a run keeps of it.** The app says which apps were used, with how many acts and how many skipped. When only the built app
  was used, the run also keeps what the tester wrote about each test, its own screenshots, and at most 10 pictures per user test
  that the app took of the built app, in `<run>/evidence/`; a builder that repairs a failure reads what the tester wrote.
  When an app was used that may show your own data (an app on your list, a built app that is also installed, any built program on
  Windows, or when the app cannot tell), nothing the tester wrote and no picture is kept or given to a builder: only the test,
  its outcome and the app's reason; the logs of the services that ran for this test are deleted too. A QA report then keeps only which steps passed. On Windows no pictures are taken at all.
  **What stays open:** the calls of one run share a temp folder, and `/tmp` is open to all of them, so a file that the tester
  leaves there can be read by a later builder.
- **No hooks.** While a tester, a QA pass or an app task may use apps, no hook runs in its session: not yours, not one of a plugin,
  not one of the repo. A hook could keep what an app showed. A hook of yours that blocks commands does not work there either; your
  permission rules do. Only hooks that an organisation sets by policy still run. In a chat your hooks run as always.
- **Opening an app.** On the Mac an agent opens only apps in the Applications folders of the system and of the user. Any other app
  you open yourself. This holds for chats and app tasks too.
- **A run that hides a secret** (Settings → Secrets, **Hide from the agent**) cannot start the built app.
- **An app list per chat.** Apps are told apart by **bundle identifier**, not by the name they show. A list entry is an
  app's name, resolved to its identifier when you save the list, or an identifier such as `com.apple.Safari`. On Windows and Linux the
  id comes from the app's program or package (a Flatpak's app id), never from the name it shows; an app run by an
  interpreter, such as a Python script, has no id of its own and is never used. The agent sees only a window of a listed
  app, never the whole screen.
- **Tools that your own settings hide.** A deny rule in your Claude Code settings (a plugin may have written it) can take
  some of these tools away from the agent. The chat then says which ones are missing and names the settings file when it
  finds the rule. It says so once, not in each turn. Codex does not report its tools, so there the chat cannot tell.
- **Code editors.** A code editor has a terminal inside: an agent that may use it can run commands there,
  outside its sandbox.
- **A never list that wins over it**: terminals, System Settings, Keychain Access, Passwords and other password managers,
  Script Editor, Automator, Shortcuts, the Installer, the windows in which macOS asks you something, virtual machines, remote desktops and Practorum itself. On Windows: terminals (also Command Prompt and
  PowerShell), Settings, Control Panel, Task Manager, Registry Editor, password managers, remote shells and desktops, virtual machines,
  installers, the windows in which Windows asks for a password, apps that run as administrator and Practorum itself. On
  Linux: terminals, Settings, System Monitor, disk tools, remote shells and desktops, virtual machines, keyrings and
  password managers, software stores, app launchers, automation tools, installers, the windows in which Linux asks for a
  password, apps run by an interpreter and Practorum itself.
- **On Windows, a program outside the system's folders is known by its file and its folder.** Another file with the same
  name in another folder is another app, and asks again. A renamed copy of a program on the never list stays on it.
- **The first use of each app asks you**, also for a look. A yes counts until you press Stop, change the settings or quit
  Practorum, and only until that app quits. When another copy of the app has a window on the screen, the question says so
  and names the window of the copy it asks about; the copy you allow stays the one that is used. If the agent has
  your mouse, moving it ends every yes of that chat too.
- **Risky acts ask every time**: what sends, deletes or pays, and text for a password field or for a field
  with a name like "API key" or "Token". The app judges this by the control, its window, an open dialog and the app, and by what the agent says; the agent can only make an act more risky. An
  act it cannot judge, such as a click on a control without a name or a key it does not know, asks too. **Allow unclear
  clicks and keys** lets those go in that app until you press Stop; a Return or Space that may press or send something still
  asks each time, and so does all that sends, deletes or pays. A yes counts for exactly what the question shows: if the target changes, the app asks again. No answer within ten minutes is
  a no. Codex can give up sooner, after about five. The judgement goes by words and can be wrong.
- **A stuck agent is stopped.** When the same act on the same control changed nothing three times, the app does not do it again. It
  tells the agent to look or to try another way, and the chat shows it. The count starts anew when an act worked or may have
  worked, with the first look, when a new look shows anything else than the last one, and with each turn. So an agent that repeats itself in a
  window where something always moves, such as a clock, is not noticed.
- **Your own use of an app comes first.** While you work in the same app, the agent waits. If an act brings an app to the
  front, your app is put back. Windows does not always allow that: after an app that the agent's app started comes
  forward, Windows may keep it in front, and the chat says that your app could not be put back; click it.
- **One chat at a time works in an app.** An act that runs stops too, also in the middle of a text: when
  you use that app, when you move the mouse while the agent has it, and when the screen is locked.
- **A small green arrow** shows for a second where the agent presses, writes or scrolls in the background, when you can see
  that place. It is only a sign: clicks go through it, and it is in no picture the agent gets. No arrow does not mean that
  nothing was done: the chat lists each act. Linux has no arrow.
- **The mouse only after a yes.** Some apps ignore acts in the background. The agent may then ask for the mouse: it counts
  for that app and that turn, starts when you have not used mouse and keyboard for 3 seconds, and moving the mouse ends the
  agent's work in other apps for the turn.
- **On Windows, while an agent types with your real keyboard**, Practorum listens only to note that a key was pressed, never which key: Windows tells only of the newest input, so without it a single key of yours could land in the agent's text instead of stopping it.
- **Keys are a short list**: plain keys and Shift+key, cmd+c/v/x/z/shift+z/a/s/f/w/t/n/l/r, and the arrows with
  cmd/alt/shift. On Windows and Linux: Ctrl in place of cmd, and the arrows only with Ctrl or Shift. Function keys and all
  other shortcuts are refused.
- **An open menu gets no keys**: while a menu of the app is open, the agent can press one of its lines, which is judged by its
  name like any button, or close it with Escape. No text and no other key is sent, since it would choose a line. When the agent
  has the mouse, an open menu of another app stops its keys too. Return is also not sent while the list of another field is open.
- **What the chat keeps**: each act (the control, and the text it wrote), and each question with your answer. A question
  also names the controls under the point and holds up to 400 characters of an open dialog. With Claude Code there is one row
  per call with the app's own short answer; with Codex the row of a turn has no answer at all (an imported Codex session: as with Claude Code). Not kept: pictures, the names and texts
  a look showed, what a Codex script got from these tools, a text that is secret or went to an unknown place, and the
  arguments of a call (a permission card for these tools says that it shows none; Practorum asks about each risky act itself).
  A connector with a name of Practorum's own servers, such as `practorum_computer` (or `practorum_mac`, its name up to 0.2.0), cannot be saved; one that was there before is left out of the turn, and the chat says so (a run or an
  automation says it only in the engine's error output). What the agent itself writes in the chat about an app
  stays there.
- **What others keep**: pictures and texts of the apps go to the AI provider of the chat. The agent's CLI also keeps its own
  session files (`~/.claude/projects`, `~/.codex/sessions`), which hold what the agent saw and all it typed, secrets too.
- **Stop**: the Stop button in the bar under the chat header (this chat), **Stop the agent in …** in the menu-bar item (that
  chat), ⌘. anywhere in Practorum (every chat), or Control+Option+. in any app (every chat). On Windows and Linux: the
  tray item, Ctrl+. in Practorum (not in its Terminal panel), and Ctrl+Alt+. in any app (on Wayland the keys the desktop gives, below). The
  agent does nothing more in other apps in that turn, every yes is gone and the switch is off.
- **The Stop keys for any app** are yours to change or turn off in Settings → Shortcuts. Practorum takes them from the other
  apps only while a chat has computer use on or an agent has an app. They work only while the computer use dialog of a chat
  names them: another app can have the same keys for itself, and then Settings says so. An app that takes them after
  Practorum did is not noticed; the other ways to stop always work. On a keyboard where "." needs Shift (French) you press
  Shift too: the dialog and Settings show the keys for your keyboard. When no key types the sign, Settings says that the
  keys do not work on this keyboard.
  On Windows, where Ctrl+Alt+. types a character on one of your keyboards (AltGr, as on Serbian Latin, Croatian and
  Slovenian), the keys are Ctrl+Alt+Shift+., and Settings says why; where that types too, Settings asks you for others.
  Keys with the Windows key, F12, Tab, Escape, Alt+F4 and Ctrl+Alt+Delete cannot be chosen there. On Wayland the keys come
  from the desktop, which asks you for them: GNOME 48 or later and KDE have this. Elsewhere, or when you say no, there
  are no Stop keys for any app, and Settings says how to stop without them.
- **macOS permissions** (on the Mac): Practorum needs Accessibility (to read and use controls) and Screen Recording (for pictures). It
  does not need Automation any more. Neither the agent's programs nor the Terminal panel, git or its hooks
  get these permissions ([Sandbox](#sandbox) says how). At the first picture macOS may show
  its own window about screen recording, also when the permission is granted. It comes in front of your app for some seconds,
  and what you type then does not reach your app. Practorum cannot prevent that.

What stays open:
- An agent that runs without a sandbox runs as you. It can write the app's saved copy of the switch and the list
  (`~/.practorum/desk-confirmed.json`): that counts only after Practorum is started again, and the first use of each app
  still asks you. It can also file a request in the folder of another chat that has computer use on and a turn running: such
  a request uses the yes you gave in that other chat, so for an app you allowed there you are not asked again (a risky act
  still asks). Without a sandbox run: Claude Code chats at every level (below Full access its CLI asks you first or judges
  the command itself) and Codex chats at Full access. Codex chats at the other levels have Codex's sandbox.
  Such an agent can also write the note by which a run or an automation asks for apps (`~/.practorum/desk-jobs`) while one
  works, and then uses the apps on its list as that one may: also what you ticked for when nobody is there.
- **On Windows and Linux the system asks no permission for this.** On the Mac only an app you gave Accessibility can use
  other apps. Windows has no such permission, and neither has the accessibility bus of Linux or an X11 screen. So an agent
  that runs without a sandbox (the chats just named) can read and use your apps itself, with its own programs, past every
  question of Practorum, whether computer use is on or not. The dialog says so. On Wayland a picture needs a pick in the
  desktop's own window, but pressing and setting text through the accessibility bus does not. In GNOME without a screen
  even the pick could be made by a program (below).
- Text in an app can try to give the agent orders. It is marked as data, but only the guards above hold for sure.
- On Windows, if Practorum crashes while a run or an automation waits for your answer to an act in another app, the agent's
  call waits until its limit (at most 12.5 hours while the computer is awake) or until Practorum starts again.
- The live tests ran on one Mac: in the background against a test app, Chrome and an Electron app, by hand also in TextEdit,
  Notes and Slack (only a look); with the real mouse against a test app and Chrome. A second display was not tried.

### Computer use on Windows and Linux

What follows was measured on GitHub's machines, not on a person's computer. The live tests of the driver run in the
`desk` workflow, the installed app in the `app` workflow. The runs on this release:
[desk 50710918822](https://github.com/infinitysystemsai/practorum/actions/runs/50710918822), green, and
[app 50710932283](https://github.com/infinitysystemsai/practorum/actions/runs/50710932283), green on its second try (the
first failed in a timing test of the engine). What nobody has tried is at the end of each part.

**Windows** (tested on Windows Server 2025 and on Windows 11 on ARM)

| | |
|---|---|
| In the background | Press, set text, choose in lists, tabs and drop-downs, and scroll: in a test app, Notepad, File Explorer and Edge, and presses in VS Code, while another app keeps the front, the focus and the pointer, and no letter typed there was lost. Typing and keys only in kinds of window that were tried. Pictures of a covered window |
| Browsers and Electron apps (Edge, VS Code) | Set text and press. Typing and Return need your mouse. A posted click would bring Edge to the front, so none is sent |
| Need your mouse | The menus of the older Notepad (on Windows Server; the Notepad of Windows 11 opened them in the background), the text in VS Code's editor, all keys in File Explorer and in web pages, keys with Shift, shortcuts. With the mouse only the test app and Edge were tried |
| Refused | Apps that run as administrator: Windows lets a normal app neither read nor use them, and its input does not arrive there without saying so. Practorum sees that before the act and refuses |
| Open an app | Only an app in the list of the Start menu; an entry that is started with arguments is not found. File Explorer opens at "Home", which the agent cannot use |
| With the mouse | Practorum brings the app to the front; when Windows does not allow it, the agent asks you to click its window. The act goes out as real input, the pointer goes back, and your app comes back when nothing was done. While the agent types with your keyboard, Practorum notes that a key was pressed (above). A real key combination may also start a hotkey of another program |
| The installed app (Windows Server 2025 only) | A press after "Allow in this app", a Delete that asks again and is denied, and the Stop key |

Known on Windows: in an Edge page whose script did not run, a press on a button that was not covered was said as done
while the page did nothing. It happened in more than one run. What the app saw change there is not known.

Nobody has tried on Windows: a person's PC with a real keyboard and mouse (the machines have no mouse, and the keys came
from another program), Practorum as a normal user (the machines run everything as administrator), Windows 10, sleep and
wake, the locked screen, two screens with another scale each, a covered browser on a real graphics card, Firefox, Office,
Qt, Java and WPF apps, apps that use WebView2, an input method, an app as administrator in front while the agent types,
the Stop keys on a keyboard where AltGr types, the tray item's Stop, and security software that reacts to the keyboard
listener.

**Built Windows programs** (off by default; per project: **Built Windows programs may run outside the sandbox** in Settings,
Computer use). The tester of a run may then start a program file (`.exe`) the run built, from a copy of its folder, in a
job object that ends all it started when the test ends. When Practorum runs as administrator, the program gets the rights
of a normal user (Medium integrity, the administrator groups deny-only), and it gets only the variables a program needs,
never a token or a proxy with a password. It still runs as you, outside the sandbox: it reads and writes your files and
settings, and what it has Windows start for it is not in the job and lives on: a task of the Task Scheduler, a service, a
program started by WMI or by COM, a Run key or a Startup folder entry, a page handed to a browser that already runs. It can
also open Practorum itself, which runs as the same user, and change it. The never list goes by the file name of the program
there: a copy of a system program under another name is not seen.

**Linux with X11** (tested on Ubuntu 22.04 and 24.04, under Xvfb with the openbox window manager)

| | |
|---|---|
| In the background | Press and set text in GTK 3, GTK 4, Qt 5, Qt 6 (only on 24.04) and Firefox apps; choose in GTK lists; scroll in Firefox only. Another window kept the focus and lost no letter, and the pointer did not move. Pictures of a covered window |
| Does not answer | Check boxes in GTK 4, lists in Qt, text fields of Firefox on Ubuntu 22.04 (they stay empty) |
| Chrome and Electron apps | They show their controls only when started with `--force-renderer-accessibility` while computer use is on, and then the agent can only press. Tried with Chrome; VS Code once by the measuring program; other Electron apps not |
| Qt apps | One that was open before computer use was turned on may show no controls: close it and open it again |
| Only with your mouse | Typing, keys, clicks at a point, scrolling outside Firefox, and buttons that open a menu. Then the act goes out as real input, and a menu that is open, or a program that holds the keyboard, stops every key |
| Not done | Opening an app: the agent asks you to open it |
| The installed app | The `.deb` on Ubuntu 22.04 and 24.04: text set in the Text Editor after "Allow in this app", a Python app refused, and the Stop key. The `.rpm` installs on Fedora with every library found; the dialog was not opened there |

An X11 screen lets every program of yours read every window and send keys to it, so the point above about running
without a sandbox holds there in full.

**Linux with Wayland** (tested on GNOME 46 and GNOME 50 without a screen, Ubuntu 24.04 and 26.04)

| | |
|---|---|
| In the background | Press and set text in GTK 4 apps on GNOME 46 and 50, while the app in front noticed nothing; the measuring program saw the same in GTK 3 and Qt 6 apps on GNOME 46. No check boxes in GTK 4, no lists in Qt |
| Pictures | Only of a window you choose with **Choose its window** in the dialog of a chat, in the desktop's own picker; another chat gets no picture of it until you choose for that chat too. The dialog then shows what the agent gets. Without it the agent works with the names of buttons and fields. Sharing ends with Stop, the switch, a change of the list, the window or the app |
| No mouse | Every act that needs it (typing, keys, scrolling, clicks at a point) is refused with a reason, and you are not asked |
| Stop keys | From the desktop, which asks you (GNOME 48 or later, KDE). Not tried: the headless GNOME has the question but nobody could answer it there |

In GNOME without a screen a plain program could also press keys through `org.gnome.Mutter.RemoteDesktop` without any
question, and with them choose a window in the desktop's picker: the tests do both. Whether a real GNOME session allows the
same was not tried. If it does, an agent without a sandbox can do so too, and get pictures without your pick.

Nobody has tried on Linux: a real desktop of any kind. That is GNOME and KDE on Wayland, an X11 desktop with a login
session (and with it the rule that nothing happens while the screen is locked: the check of the installed app starts a
stand-in that says "not locked", and the driver's tests skip the rule), Debian and Fedora, the dialog, the window picker,
the first question and the tray item on a real screen, KDE at all, Firefox, Chrome and Electron apps on Wayland, a button
that opens a menu on Wayland (on X11 such a menu took the keys typed in another app), LibreOffice and Java apps, Flatpak
and Snap apps, an input method, sleep and wake, a sharp screen (HiDPI) and two monitors, NVIDIA graphics, VMware, and
Wayland desktops without these services, such as Sway, where only the controls could work.

## Run guards

- **An end-to-end check is required.** The planner is told that a plan needs at least one check that tries the
  result as a whole: a user test or a whole-repo check (`final_checks`). A plan without one fails right after
  planning with that reason. `run --allow-no-e2e` (Settings → General → Run limits, or New run → Advanced) allows it; the choice is saved
  with the run.
- **A test must fail before the fix.** For a bug fix the planner can name the test files of a `tests_pass` check
  (`"params": {"command": "…", "fails_before": ["tests/test_login.py"]}`, 1 to 20 files). Once the feature's checks passed, the
  same command runs on the code from before the change, with only those files copied in from the build's commit. It must fail
  there; a test that passes on both proves nothing, and the attempt fails with "the test also passes without the change". The
  old code gets a checkout of its own, with the worktree setup, the sandbox, the environment and services of its own as the
  normal check has, and it is removed afterwards. A timeout, a program that cannot start (exit 126 or 127), one killed from
  outside, or a setup or service that fails is not a proof either. The merge gate does not run it again. The output is kept
  beside the check's as `<check>-before.log`. The limit: a test can also fail on the old code for a simple reason, for
  example because it imports a function the fix added, or needs a package only the build installed. The log shows why.
- **A changed test is shown.** When a build changes or deletes a test that was there before, the run log gets a `warning` with
  the names. It stops nothing: a real change often needs its tests changed. What counts as a test is its name or folder
  (`tests/`, `x.spec.ts`), and the files named in `fails_before`. A new test gives no warning.
- **What passes is the commit.** A feature's checks and the merge gate run in a fresh checkout of the commit, with the
  worktree setup, and the reviewer reads another one without it. What a build left in its own folder and git ignores (a cached
  file, installed packages, agent settings) counts for nothing. So a project whose tests need installed packages needs a
  setup command (Settings → Worktrees), as the whole-repo checks do; it runs once more for each round of checks.
- **The builder's issues need an answer.** When a builder hands off `issues_found`, the feature merges only after the
  reviewer (else the builder's engine) reads the tree and confirms each issue is handled or harmless
  (`issue_review` in the log). An open one fails the attempt with the issue's text as the reason.
- **Architecture notes.** The planner writes short `notes` (architecture, libraries, conventions), saved as
  `documents/notes.md`. Every build prompt includes them; the run view shows them under Notes.
- **A skill per feature.** The planner sees the skills the builder's CLI can load (the folders of Settings → Skills,
  skills turned off left out) and may name one per feature, or give extra instructions; the build prompt includes
  them. A skill name that does not exist is dropped.
- **Inactivity timeout.** A build that streams nothing for 10 minutes (`--idle-minutes`, Settings → General; 0 = never)
  is stopped and counts as a failed attempt: "no progress for N minutes". Time waiting for your answer to a question
  does not count.
- **USD budget.** `--budget-usd` (Settings → General) caps a run's cost, summed from the usage records (resume counts
  what the run folder already cost). Over it, the run stops like the step budget. The run header shows "of $cap".
  Codex reports its tokens but no cost, so the engine estimates it: the tokens times the API prices in
  `practorum/prices.json`, which names the page and the day they were read. The usage record then has
  `"cost_estimated": true`, and the stop says "estimated at API prices". On a ChatGPT plan you pay no price per token:
  there the figure says how much a run used, not what it cost you. What the estimate cannot do:
  - A build reports its tokens when its turn ends, so a run can pass the cap before it stops. A build that fails or is
    stopped reports none, and neither do the subagents and the approval reviewer Codex starts itself.
  - It uses the standard rates: a faster service tier of your own Codex settings costs more, and so does a request over
    272,000 input tokens, which needs a raised context window.
  - A model that is not in the table, a model source of your own and a model provider of your own Codex settings get no
    estimate, never a guess. A run with a cap then warns once: "no price for …: the dollar limit cannot stop this run".
- **Evidence.** Each command check keeps its full output (the last 256 KB) in `<run>/evidence/<feature>-a<attempt>/`,
  the merge gate's in `…-gate/`, the whole-repo checks' in `check-<stage>/`; the run view opens it with Output.
  A tester that has a headless browser in the repo (for example Playwright) may save screenshots; they are kept there
  too and shown as thumbnails under the user test.

### Ask before merge

`run --merge-approval` says when a feature that passed its checks waits for your yes before it is merged: `off` (the
default), `always`, or `high`, only when the change is risky. In the app it is **Ask me before a merge** (Off, Risky
changes, Always): the default in Settings → General, and a choice of its own for each run, track and automation. A team
can ask for more, and then the stricter one counts ([Teams](teams.md#rules-for-runs)). What
waits shows as a card in the run and in the Inbox, with the reasons, the size, the change itself and the checks, and
**Merge** and **Send back**. `prac merge --space <run>` shows it in a terminal
(see [Command line](command-line.md#ask-before-merge)). A **yes** merges it. A **no** builds it again: the builder is told
your note, and it counts as a failed attempt.

**What is risky is a fixed rule, not a model's opinion.** The risk is high when any of these is true, else low:

- A changed path is about sign-in, secrets, payments, database migrations, or CI and deploy. Whole words count:
  `auth/user.py` and `SignIn.tsx` do, `author.py` does not. A renamed file counts under both names.
- A dependency file or a lock file changed.
- More than 400 changed lines, or more than 20 changed files.
- A test file was deleted, or moved to where it is no test.
- The feature was not in the first plan: a re-plan made it, or it repairs a whole-repo check.

The rule reads names and numbers only. A risky change in a file with a plain name is low, and so is a test that was
emptied but not deleted. Use `always` when that is not enough. The words are in `practorum/risk.py`.

**How it waits:**

- Other features go on building. Features that depend on it, and later stages, wait too. An answer takes effect once the
  builds in progress have ended. Waiting uses no steps and no time budget.
- Your answer counts only for the commit you were shown. One for another commit, or a damaged file, is ignored, and the run
  log says so. In the app the card then comes back with the reason.
- When the branch moved before your yes, the merge gate runs again. When the code to merge is then no longer the same (the
  same files, from the same to the same content), the run asks again.
- After a stop, a crash or another end, the finished work stays. A resume waits again without a new build. When the work is
  gone, the feature is built again and the log says why.
- An automation asks too, when you set it (`automation install --merge-approval`), or when its track or, without a setting
  of its own, the project or Settings say so. When the file that holds one of these choices is damaged, it asks before every merge. Nobody there means that it keeps waiting:
  it never merges by itself. While it waits, its next runs are skipped.
- A feature that changes nothing is not asked about.

**Who can say yes.** The answer is a file in the app's own state (`~/.practorum/merge/<folder, / as %2F>/<run>/<feature>.json`),
not in the repo: a file in the run folder is no answer, so neither a commit nor a chat that may edit the repo can bring one. Commands in the
[sandbox](#sandbox) cannot write it: not the build agent, a check, the worktree setup or a service. The setting is fixed
when the run starts. It is also kept in `~/.practorum/own-runs.txt`, so a changed `space.json` does not turn it off.
A feature that changes files in a run folder (any `.practorum` but its `qa.md`)
counts as failed and is not merged, whatever the setting says.
A run that asks does not start when its run folder goes through a link in the repo.
The app writes an answer only for a run it started itself in a folder you trust, only while that change waits, and only
once. With the Pro or Team relay your phone can answer too. A merge has an id of its own there, so a late answer never
counts for another change. The phone gets the feature's description, the reasons without the file names, and the size; the
change itself stays on this computer.
Practorum cannot promise this:

- With the sandbox off, or on a system without one: every command of the run can write the answer, or merge by itself.
- For builds by Codex, which brings its own sandbox. That one does not open the run folder, but its automatic review can let
  a command run outside it, and your own Codex settings can open more folders.
- For a repo or a run folder (`--out`) in a temp folder (`/tmp`, `$TMPDIR`), also when a link in another repo leads there:
  every sandboxed command may write in it.
- Against an agent outside the run that can run commands as you: a chat with full access, or a command you allow in a chat.

### Merge record

With the Team plan, a run adds one signed line to `<run>/merges.jsonl` for each feature it merges: the feature as planned,
whether you approved its check commands, whether you said yes to the merge (`approved_by_user`: `true`, or `null` when
nobody was asked), each check with its result and the hash of its output, the checks of earlier
features that ran again, the builder, the reviewer and its answer, the [rules of the team](teams.md#rules-for-runs) that applied
(`team_rules`: version and SHA-256, or `null` when there were none on this computer), and the commits and the code (git trees)
before and after. Run secrets are masked before the line is signed. `prac verify` checks the file and says which rules
applied (see [Command line](command-line.md#check-a-merge-record)); checking needs no plan. A run's menu › **Save merge
record…** saves a copy for somebody else to check. Settings › Account shows the version and the start of the hash of the
rules that you have, to compare. Where a company asks for [audit lines](audit.md), the line of a merge has the hash and the signature of this one.

The key is made on first use with the system's `ssh-keygen` and kept in `~/.practorum/merge-key/`. Each line also holds
the hash of the line before it. When a line cannot be signed or written, the merge still lands and the run log gets a
`warning`.

What it proves, and what it does not:

- It shows any later change by somebody without the key: a changed, removed or moved line, a changed check output, a merge
  without a line, a line of another run, a commit that is not in the repo. Each line names the merges before it, so a line
  taken out shows once a later one is there. Lines cut from the end show only in the run folder, whose log names each merge;
  that log is not signed, and a `merges.jsonl` on its own cannot show it.
- Without `--key`, a run folder of this computer must be signed with this computer's key. In any other file a stranger's own
  key passes, with a note: give the sender's `key.pub`.
- It does not prove anything against the owner of the computer, who holds the key.
- Commands in the [sandbox](#sandbox) cannot read the key. An agent that runs outside it can: a chat with full access, a
  run with the sandbox off, and a build by an engine that brings its own sandbox, which leaves reads open.

### Services

Checks and user tests that need a database or a dev server get them from **Settings → Services**, saved outside
the repo like the worktree setup (`~/.practorum/services/<repo path, / as %2F>.json`; a cloned repo cannot bring
commands that run):

    {"services": [{"name": "web", "start": "npm run dev -- --port $PORT", "health": "http://127.0.0.1:$PORT/",
                   "stop": "", "timeout": 60}]}

While the agent builds a feature (stopped before its commit), before the feature's checks, the merge gate, each
whole-repo check with its user tests, and the readiness gate's test commands, every service starts in that checkout
(sandboxed like the checks) on a free port: `PORT` in its own commands, `PRACTORUM_PORT_<NAME>` for the builder (in its
environment and its prompt), the checks, the tester and later services. `health` is a command (exit 0) or an `http://127.0.0.1` / `http://localhost` URL; without
one, a service is up once it has run a second. One that exits or is not up in time fails that round (a build
attempt, a check round, or the readiness gate's `services` check) with the end of its log. All are stopped afterwards (the stop command, then the process group); each output is kept in the evidence
folder (`service` records give the port and the log).

### Permission rules

Allow, ask and block lists for the commands a builder runs, in **Settings → Permissions**: global
(`~/.practorum/permissions.json`) and per project (`~/.practorum/permissions/<repo>.json`, wins for the same pattern),
never read from a repo:

    {"allow": ["npm test"], "ask": ["git push"], "block": ["rm -rf", "Bash(curl:*)"]}

A pattern is a command prefix or a `claude` rule. For `claude` builds they become `--settings
'{"permissions": {"allow": […], "ask": […], "deny": […]}}'` (a prefix `git push` as `Bash(git push:*)`); checked with
claude 2.1.345, deny and ask rules hold with `--dangerously-skip-permissions`. An ask rule goes to you through the
ask-the-user server (`--permission-prompt-tool mcp__practorum__approve`), like a chat's permission prompt. Every
agent call that may write gets them: the build, the user tests' tester (the reviewer engine too) and a pull
request's QA pass (with the rules of the repo the checkout belongs to). Codex 0.177 has no per-run option (its
`.rules` files are read only from its own config folder or a trusted project), so a Codex call records a warning
and runs without them. A bad rules file stops `run` with one line.
