# Desktop app

Install on any Mac (Apple Silicon):

1. Install git and the agent CLI you use (`claude`, `codex` or `grok`). `gh` is needed for pull requests. The app brings its
   own Python 3.12 for the engine. The app checks these when it starts; Settings → General lists what it found.
2. Open the `.dmg` from a release and drag Practorum to Applications. Open it from there, not from the disk image.
3. A build without a Developer ID signature asks once: System Settings → Privacy & Security → Open Anyway.

Install on Windows 10 or 11 (beta). The engine, git and the agents run inside WSL 2:

1. Run the `.exe` from a release and open Practorum. If WSL 2 is not ready, click **Set up WSL 2 for me**. It adds Ubuntu 24.04 with
   python3, bubblewrap, git, gh, openssl, lsof and curl, and a Linux user without a password, named after your Windows user.
   Windows can ask for your permission, and for a restart: after it, open Practorum and click the button again. In a Linux you
   have already, the button (**Install what is missing**) adds only the tools (Ubuntu, Debian).
2. Install the agent CLI you use inside WSL: Help → Set up this computer copies the command, and the one that signs you in. The ones
   installed on Windows itself are not used.
3. Keep projects in the Linux file system (`\\wsl.localhost\Ubuntu-24.04\home\you\code`):
   projects on `C:` work, but are slow. For those, run `git config --global core.autocrlf input` once in WSL: Git for
   Windows writes Windows line ends, and without it git in WSL shows every file as changed.

By hand instead: `wsl --install` in PowerShell as administrator, a restart, the Linux user it asks for, then
`sudo apt install -y git python3 bubblewrap lsof openssl` in WSL. The app needs Python 3.11 or newer: Ubuntu 24.04 has it. For
`sudo` in a Linux the app set up, give the user a password once: `wsl -u root passwd <name>` in PowerShell.

On Windows and Linux the shortcuts are with Ctrl where this page writes ⌘, and Alt with a digit opens a row of the list.
In the terminal panel Ctrl is the shell's: Ctrl+Shift+C copies and Ctrl+Shift+V pastes.

Install on Linux (beta, x86-64, Ubuntu 22.04, Debian 12, Fedora 36 and later): install the `.deb`
(`sudo apt install ./Practorum_*.deb`) or the `.rpm` (`sudo dnf install ./Practorum-*.rpm`). Install git and the agent
CLI you use. The packages bring in `bubblewrap`, which keeps agents in their worktree, and `at-spi2-core`, the
accessibility bus that computer use reads apps through. On Wayland a picture of an app comes through GStreamer: the `.deb`
recommends `gstreamer1.0-tools`, `gstreamer1.0-pipewire` and `gstreamer1.0-plugins-good`, the `.rpm` `gstreamer1`,
`pipewire-gstreamer` and `gstreamer1-plugins-good` (not tried). Without them the agent works with the names of buttons
and fields.

Computer use in a chat is in the app on the Mac, on Windows and on Linux. On Windows and Linux it does less, and only
GitHub's test machines have tried it; on Linux the dialog marks it "Limited". What it can and cannot do on each system,
and what was tested, is in [safety.md](safety.md#computer-use-on-windows-and-linux).

The app carries its own copy of this package. It looks for the engine in this order: Settings → Advanced
→ Engine location, then `PRACTORUM_HOME`, then the copy inside the app, then a source checkout
(`~/Projects/practorum`). Updates: Settings → General → Check for updates.
Other variables the engine reads: `PRACTORUM_STATE` (the state folder instead of `~/.practorum`, as the tests use),
`PRACTORUM_CODEX_EXEC=1` (Codex through `codex exec` instead of its app server) and `PRACTORUM_CHROME` (the Chrome binary
QA drives; without it QA takes `chrome-headless-shell` on PATH, then Google Chrome or Chromium from /Applications, then
Chromium or Google Chrome on PATH, then the newest Playwright headless shell. Only the two /Applications browsers'
sandbox may reach LaunchServices, and only the one name they need to start).
How to sign, notarize and publish a release: [docs/release.md](release.md).

Build it yourself:

    cd desktop && npm install && npm --prefix ui install
    npm run tauri dev          # opens the window (needs the Rust toolchain); uses this checkout's engine and python3
    npm run build              # builds practorum.app + a .dmg with its own Python

`npm run build` first runs `desktop/scripts/fetch-python.sh`: it downloads the pinned python-build-standalone release
for the build's target, checks its SHA-256, takes out what the engine does not use (tests, IDLE, Tk, pip, headers) and
puts it in `desktop/src-tauri/python` (not committed), which `src-tauri/tauri.python.conf.json` adds to the app.
A plain `npm run tauri build` makes an app without it, which runs the engine with the first `python3` on PATH (3.11+).

A Tauri app: Rust core (`desktop/src-tauri/src/lib.rs`), React + shadcn/ui
web UI (`desktop/ui/`, built with Vite). The core starts the engine with `python3 -m practorum.cli`, using the app's own
Python (`Resources/python/bin/python3`) when it has one. Before an update replaces the app, every process running that
Python (engines and their helpers) is stopped and waited for, so none reads a half-replaced file.

- **Runs**: review and approve the plan, then watch the run live (pipeline, the plan, agent
  stream, run log, session tree, budget, merge graph); time, tokens and cost; Stop and
  Resume; push and open a PR. A retry is told why the previous attempt failed.
  **Request changes** on a waiting plan (with a comment per feature) plans again. Select text of a
  feature in the plan and click Comment to quote it (`> text`) in the request.
  Each feature lists what must be true before it is built and what you can observe once it is done,
  with the checks that prove each (the planner's `preconditions`, `expected` and a check's `proves`).
  Each feature shows its builder's full transcript (messages, commands, output, edits).
  A **Changes** tab shows the run's diff; line comments start a follow-up run.
  A run with **Ask me before a merge** on shows a card for each feature that waits: why the risk is high, how many files
  and lines, **Read the change**, the checks, **Merge** and **Send back** (with a note for the builder). The core writes
  the answer (`desktop/src-tauri/src/merges.rs`) with the commit the card showed. Until the run takes it, one line says what
  you answered; when it did not count, the card comes back and says why. The rules: [Ask before merge](safety.md#ask-before-merge).
- **Live updates**: the core watches the open run, the run list and the open chat (file sizes and
  times, four times a second) and tells the window when one changed; the window then reads only the
  new records. A slow poll (5 s) covers a missed event. Long logs and threads render only new rows.
- **Diffs** (a run's Changes tab, a chat's Changes panel): mark a file **Viewed** to fold it (remembered
  per run or folder and per file content, so a file that changes again opens again), filter files by
  name, fold or open all, unified or split layout (remembered), syntax colors loaded on first open.
- **Usage limits**: when the agent's plan hits its usage limit, the run pauses instead of
  failing, goes on by itself when the limit lifts (or on "Resume now"), and uses no attempt.
- **Skip a feature**: in a running run's feature panel, **Skip this feature** writes `skip/<id>` in the run folder.
  The runner reads it between batches: the feature and everything that waits on it become `skipped`
  (`feature_skipped` records, with `because` for a dependent). A build of it in progress finishes and is dropped,
  never merged, so nothing is half merged. A resume keeps them skipped; a skipped feature counts as done for its stage.
- **Pause**: Pause on a running run writes `run.pause` in the run folder. The builds in progress
  finish and land; then no new one starts until Resume. Paused time does not count against the
  time budget, and Stop still works.
- **Notifications**: a macOS notification when a plan waits, an agent asks something, a run pauses, ends or
  fails, a chat reply arrives while the app is in the background, or an automation finishes (checked once a
  minute). **Settings → Notifications** turns each kind on or off, can hold them while you work in the app,
  and adds a macOS system sound; each kind can have its own sound or none. A click on a notification brings the
  window up and opens what it was about: its run or chat, a pull request's review comments on the Reviews page, an
  automation's dashboard (the core checks the target, `shell.rs` `notification_target`; the notification plugin reports the click; in a dev build macOS shows
  notifications as Terminal's, so the click opens Terminal instead). The Mac stays awake during runs.
- **Menus and windows**: the app's own menu (File, Edit, View, Window, Help; `menu.rs`) runs the same actions as
  the shortcuts, in the front window. File → New Window (⌘⇧N) opens another window (`win-2`, …) that can show
  another run or chat (a list row's menu has Open in new window); settings are shared (a window takes what another one saved), the Inbox is the same, and
  each window watches its own run and chat. Closing a window while another stays open just closes it.
- **Menu-bar item** (`tray.rs`): a template icon (a ring when idle, a dot inside while runs or chat turns work, a
  full disc while the Inbox has unread items or an agent asks about another app) with the unread count beside it, a status
  line, what each chat's agent does in your apps (a click opens the chat) with its own Stop, and Open, New run,
  New chat, Open Inbox, Pause all automations (pauses the running ones; again resumes only those) and Quit.
- **Quitting**: ⌘Q or closing the last window while a run's engine or a chat turn works, or while a loop or goal waits
  for its next turn (unless loops keep running when the app is closed), asks first. Runs and chat turns
  go on after the app quits: each engine is a process in its own process group, and the app never signals it on
  exit. The terminal panels close with the app; an agent's question waits for an answer until it times out. The
  connectors file an engine got (`~/.practorum/hidden/mcp-…`, with its secrets) is deleted by the
  engine when it has read it; the one it makes for the agent CLI (`~/.practorum/mcp/cli-…`) goes when the engine ends.
- **Errors**: a screen that fails to render shows an error page (the error, Reload, Copy details) instead of a
  blank window.
- **Chat**: a Changes panel to review uncommitted work, the last commit, the whole branch (since it left
  origin's default branch, else main or master) or a recent commit, comment on lines (sent to the
  agent), commit, push and open a PR. Threads you can create, rename, delete and resume; a spec approval
  bar (plan → Read the plan / Change it / Approve & build); model, access and effort controls. A chat starts from
  **Settings → Chats**: model, reasoning, what the agent may do (Safe commands unless you change it; an install from before that change
  keeps Full access) and a model for plans, per engine.
  - Read the plan opens it in a side pane, rendered: select text to comment on it (the comments go back as a
    plan turn), save it as a file inside the chat's folder (a new file only; `docs/specs/<name>.md` by
    default), or approve it with an access level, in this chat or in a new chat in the same folder.
  - Before its first message a chat in a git folder can work in place, on a new branch
    (`practorum/chat-<id>`), or in its own worktree on that branch under `<repo>/.practorum/chat-<id>`.
    With more than one worktree profile (Settings → Worktrees), the menu offers one own-worktree entry per profile.
    Deleting the chat removes that worktree only when it has no uncommitted work (else it stays, and the
    app says where); the branch and its commits stay.
  - `/create-skill`: the agent drafts a SKILL.md from the conversation (one read-only call on a fork of the
    session); the draft opens in the Add skill sheet to edit and save.
  The composer:
  - Attach files and images with the paperclip or by dropping them on the chat. Up to 10 files,
    20 MB each. They are copied into the chat's `attachments/` folder, and the agent is told where
    they are. Images also go through the agent CLI's image option where it has one. The thread shows each
    message's files by name, an image as a thumbnail (read through the core's checked image read).
  - Type `@` to pick a file of the chat's folder; it inserts `@path/to/file`.
  - ↑ and ↓ in an empty box bring back your earlier messages in this chat.
  - While the agent works, Enter queues the message. The queue above the box sends them one per turn;
    each can be edited, moved, removed or sent now. Send now on `claude` goes into the running turn: the app
    writes `<chat>/steer/<n>.json` and the engine, which keeps the CLI's stdin open
    (`--input-format stream-json`), passes it on; the thread shows it as "Sent during the turn". One that
    arrives after the turn's result is sent as the next turn. `codex exec` reads its prompt once, so there
    send now stops the turn and sends the message next. Stop asks first (Esc again, or a second click;
    **Settings → Chats** turns that off) and pauses the queue. Each chat keeps its queue, the text in the box, its
    attachments and its "while away" recaps while you look at another chat (in memory, until the app quits).
  - Type `/` in an empty box for commands: the session tools below, `/model`, `/effort`, `/access`, `/plan`,
    `/clear` (new chat), `/help`, `/rename <title>`, `/copy` (the last reply), `/btw <question>`, `/recap`;
    the engine's skills as `/<skill>` (`claude` runs a skill as a command; Codex is told to use it); and your
    own commands, `~/.practorum/commands/<name>.md`, whose text is sent with `$ARGUMENTS` replaced by what
    follows the command. Other text that starts with `/` is sent as it is.
  - ⇧Tab turns Plan first on or off, Tab moves to the next reasoning level (Esc, then Tab leaves the box),
    Esc Esc clears the box, ⌘⇧P changes what the agent may do, ⌘⇧M opens the model picker, ⌘F finds in the chat.
  - The mic button, or ⌥Space (hold to talk, tap to start and stop; also in the box, and Settings → Shortcuts turns
    it off there too), dictates into the box (the words still
    being heard show live). It uses WebKit's speech recognition; macOS asks once for the microphone and for
    speech recognition (`src-tauri/Info.plist`).
  - Replies: copy a message or a code block; ```` ```mermaid ```` blocks are drawn as diagrams (the library
    loads only when one is shown, with `securityLevel: "strict"`); click a diagram or an inline image to enlarge it.
  - Rich cards: an agent may print a ```` ```practorum-card ```` block holding one JSON object, shown as a card. The
    first turn of each chat session (never a build) starts with a short note of this format (`CARD_NOTE` in
    `practorum/chat.py`); the thread shows only your message
    (`components/rich-card.tsx` documents the shape): `table` (`columns`, `rows`), `json` (`data`; a list of
    objects shows as a table), `chart` (`kind` bar or line, `series` of `{label, value}` or numbers; plain SVG),
    `image` (inline PNG, JPEG, GIF or WebP data only), `email` (`to`, `cc`, `subject`, `body`; Copy, never
    sent) and `setting` (`key`, `value`, `reason`: Apply asks first, then uses the Settings page's own setter;
    only plain preferences such as theme, text size, density, cost cap and idle stop, never a safety switch).
    A block that does not parse or names something else shows as code with the reason; no field is rendered
    as HTML. A tool whose output is JSON shaped like a table shows a table (raw on demand), and pictures a
    `claude` tool returns (a screenshot, an image it read; up to 2 of at most 300 KB each) show under its row.
  - A recap card follows a turn that ran over 2 minutes or ended while the window was hidden: how long, tools
    run, files changed and the start of the last reply, from the turn's own records (no extra agent call).
  - Side chat (`/btw` or the header button): a question beside the chat. The agent answers at the chat's own level
    (a lead agent's side chat reads only), with nothing that asks, reaches other agents or outlives the turn, in a
    fork of the chat's session (its own session for follow-ups); questions and answers stay in
    `<chat>/side.jsonl` and never enter the thread.
- **Session tools** (the ⋯ menu in a chat's header, or `/`). A tool an engine cannot do is shown off, with the reason.
  - Fork: a new chat with this thread. Its next turn continues the agent session in a new one
    (`claude --resume <id> --fork-session`, `codex exec fork <id>`); the two chats then go on separately.
  - Rewind: pick one of your messages; it and everything after it leave the thread, and the message returns to
    the box. Changed files stay. `claude` continues from the agent message before it
    (`--resume <id> --resume-session-at <message id> --fork-session`; each turn's `turn_done` record keeps that
    id as `at`). Codex cannot: its next turn starts a new session that gets the kept messages as text.
  - Compact: `claude` runs its own `/compact` in the same session (shown as "Compacted … to … tokens").
    Codex has no headless compact: the agent writes a summary (in a fork of its session), and the next
    message starts a new session that gets it.
  - Hand off: the agent writes a structured summary (goal, decisions, work done, current state, open questions,
    next steps); a new chat on the engine and model you pick starts from it.
  - Context: what the last call of the turn read and wrote, against the model's window (`claude` only; Codex
    does not report it). Cost: this chat's tokens and cost, summed from its usage records. A resumed `claude`
    session reports its whole cost in each result, so a usage record keeps only that call's share.
  - Copy the session ID, the folder path or the chat as Markdown; Details shows the chat's ids, engine, model and folder.
  - Archive hides a chat from the list (`"archived": true` in its `meta.json`); the Archived filter shows it.
    The search box looks in chat titles and message text (at most 50 chats).
- **Tiles**: up to 4 chats or pull requests side by side (one, two, or a 2×2 grid) from the layout button in the chat
  header. Drag a chat from the list onto a tile, ⌘-click it, or use Open in tile in that menu or in the chat's row menu
  (⋯) to add one. A pull request comes in with **Open in tile** on its page in Reviews, or from the layout menu's
  list of pull requests you viewed lately; the tile is the same page as in Reviews (merge, review, checks, fix). The
  chat you click in has the keyboard. Drag the line between tiles (or focus it and use the arrow keys) to resize them; drag a tile's
  grip onto another tile (or focus the grip and use the arrow keys) to swap them. Layout, order and sizes are remembered.
- **Side panels** beside or below a run or chat, toggled from the header or with ⌘J (Terminal),
  ⌘⇧E (Files) and ⌘⇧B (Browser). They work in the run's repo or the chat's folder. Drag the edge to
  resize; which panel is open, where and how big is remembered for Runs and for Chat.
  - Terminal: your login shell (`$SHELL`) on a real PTY. Closing the panel only hides it. A new
    terminal, another folder or quitting the app hangs up the shell and its foreground job, then
    kills what is left. + opens another terminal in a tab; closing a tab hangs up its shell.
  - Files: what git lists, as a tree with a filter, and a preview with line numbers; Markdown is shown
    rendered (source on demand), PNG, JPEG, GIF and WebP images as images (by their bytes, up to 10 MB).
    A PDF (by its bytes, up to 50 MB) shows its first 20 pages as images: the page's content policy blocks frames
    of local data, so macOS's own PDFKit (through `osascript`'s JavaScript bridge, nothing extra installed, no
    network) draws each page into a PNG in a private temp folder (0700, removed after every preview, also on
    failure, 30 s at most), and they come back as `data:` images like any other preview. Copy path copies the
    file's full path; Show in Finder selects it (`open -R`, which never opens it), inside the folder only.
    The preview reads only files inside the folder (no `..`, no absolute paths, no symlink that
    leads out), up to 1 MB, and not binary files. Edit opens a text file in a plain editor (⌘S saves; an
    unsaved edit is never dropped when you pick another file). If the file changed on disk after it was opened (its
    modification time or size), a save asks: Reload (drop the edit, show the new content) or Overwrite. A save writes in one rename, keeps the
    file's mode, never writes through a symlink, never under `.git`, only inside the folder, up to 1 MB of
    text. Open in editor always uses the default text editor (`open -t`), so a file never runs, whatever its type.
  - Artifacts: the files the agent created, edited or deleted in this chat or run, from its tool records (`Write`,
    `Edit`, `MultiEdit`, Codex file changes; a call that failed is left out; a run's worktree paths map to the repo).
    A preview with the Files panel's rules (inside the folder only), Open in editor and Copy path.
  - Subagents: the subagents a `claude` agent started (its `Agent` tool), working first, each with its status, last
    activity and its own transcript; Focus shows one full screen. Their records keep `"parent": <Agent call id>` and
    stay out of the thread. The CLI streams them as messages with `parent_tool_use_id` and `system` events
    `task_started` / `task_progress` / `task_notification` (claude 2.1.345); Codex starts none.
  - Browser: shows `http://localhost:*` and `http://127.0.0.1:*` only, in a sandboxed frame (it cannot
    navigate the app window or open popups). Other addresses open in your browser. A dev server URL
    the terminal prints is offered. The frame never gets the app's bridge: Tauri injects it into the
    main frame only, and commands from any other origin are refused because no capability allows them.
    Tabs (+, each with its own page, console and requests); device sizes (fill, phone 390 × 844, tablet
    820 × 1180, desktop 1440 × 900, scaled to fit) and Rotate; Pick an element (the next click in the page
    puts its CSS selector and text into the chat box, Esc cancels); Screenshot (attaches a PNG of the
    preview to the chat; WKWebView's own snapshot of that part of the app window, never the screen);
    Developer tools (console lines, errors, and requests with method, status and time).
    How: a page of another origin cannot be inspected from the app's page, so the panel loads it through
    a small proxy in the core (`preview.rs`): one per dev server, on `127.0.0.1:<random port>`, which adds one
    script (`preview_agent.js`) to HTML pages and passes everything else through (scripts, images, web
    sockets for hot reload). The script reports by `postMessage`; the panel takes messages only from that
    tab's frame and proxy origin, shows them as text, and takes a pick only while you are picking. The proxy
    forwards only to its one loopback address and answers only requests addressed to itself (no DNS
    rebinding) that come from no other site (another site's request cannot pass as the dev server's own).
    The page still runs as a loopback origin in the sandboxed frame, so it reaches no command, file or
    secret; a Rust test keeps every capability on the main window with no remote origins. Limits: the
    page's origin is the proxy's, so its cookies and storage differ from the dev server's own; links that
    name the dev server's address leave the proxy (the page still shows, without developer tools); a page
    whose own content policy blocks the added script, or one sent compressed anyway, gets no reports.
- **Keyboard**: ⌘K search and commands (also chat message text, Settings sections, and the last five commands
  used on top), ⌘B hide or show the list, ⌘[ / ⌘] back and forward through the views you opened, ⌘+ / ⌘- / ⌘0
  zoom (50 to 200%, remembered), ⌘N new run or chat, ⌘1 / ⌘2 / ⌘3 Runs, Chat and
  Automations, ⌘, Settings, ⌥↑ / ⌥↓ previous or next item in the list, ⌘↵ approve the plan
  (or the merge: the one whose card holds the focus, else the only one that waits, when it is in sight), Esc stop what is on screen, ⌘J / ⌘⇧E / ⌘⇧B side panels, the Inbox keys (above); in a chat
  ⇧Tab, ⌘⇧P and ⌘⇧M (above); ⌘. stops computer use in every chat (always on), and
  Control+Option+. does so from any app, while a chat has computer use on (Ctrl+Alt+. on Windows and on Linux with
  X11; on Wayland the keys the desktop gives, see [safety.md](safety.md#computer-use-off-by-default)). ⌘/ shows them all. ⌘; starts keyboard navigation: R, S, M and P jump to the rail, the
  list, the main view and the side panel (badges show them; announced for screen readers), J / K move, H / L change
  area, Enter opens and leaves, Esc leaves; a text field getting the focus ends it. Settings → Shortcuts turns
  any shortcut off (keys you type with stay on); a turned-off key does nothing, and the menu drops it too. The
  table is `ui/src/lib/shortcuts.ts`, shared by the sheet, Settings and the guard that blocks turned-off keys; a
  Rust test (`menu.rs`) fails when two of its shortcuts claim the same key in the same place.
- **Run list**: each run shows how many of its features have merged (for example 3/5).
  Filter by running, paused, done, failed or archived. Pins, sections and saved views: see Projects and the Inbox.
- **Automations** page and **Settings** page (General, Appearance, Notifications, Inbox, Engines, Chats, Model sources,
  Connectors, Skills, Plugins, Worktrees, Services, Permissions, Secrets, Diffs, Diagnostics, Shortcuts, Advanced), with
  a search box over the sections and fields of every tab (a pick opens the tab and scrolls to the field);
  Engines holds the run defaults: model and effort for Plan, Build and Review. A new run uses
  them; its **Advanced** section changes them for that run. Worktrees edits the current repo's
  worktree setup.
  Connectors show the service logo, an on/off switch and a Test button, and can start from a list of
  known servers or be imported from other apps.
- **Appearance**: dark, light or system theme; 11 color presets, each with a dark and a light version; an
  accent color (swatches or any color, adjusted until it reads at 4.5:1); interface font (Geist, system,
  rounded, serif) and code font (Geist Mono, system mono, Menlo); text size; compact or comfortable tool rows;
  whether diffs open unified or split; reduce motion (follows macOS unless set). Changes show at once.
  `public/appearance.js` applies the saved choice in `<head>`, before the first paint, so nothing flashes.
- List search, start-from-issue.
