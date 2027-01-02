# Settings and model sources

A setting with **Set by your organization** is one that your company set on this computer: [Managed settings](managed-settings.md).

## Settings and help

- **Ask me before a merge** (Settings → General → Safety, off at first): when a run waits for your yes before it merges a
  feature. **Off**: never. **Risky changes**: only when the [risk](safety.md#ask-before-merge) is high. **Always**: each
  time. It is the default for New run, for tracks, for automations and for runs you start in
  a terminal, which can each have their own. The order: what was picked for it, the project's default, Settings, off. An
  automation or a track that picked nothing shows **As the project says** and follows a later change. An agent
  cannot change it or propose to.
- **Plugins** (Settings → Plugins) drives the `claude` CLI (checked with 2.1.345): `claude plugin marketplace list --json`
  and `claude plugin list --json --available` fill the page; add, update and remove a marketplace
  (`claude plugin marketplace add <owner/repo | https URL | folder>`, `update [name]`, `remove <name>`); install,
  uninstall, enable and disable a plugin (`claude plugin install|uninstall|enable|disable <name@marketplace> --scope
  user|project|local`, project scopes run in the project). Every change asks first. No `-y` is passed, so a plugin that
  installs by running a command its marketplace declares is refused here (the CLI wants a person to see it).
- **Secrets** (Settings → Secrets) lists every secret the app keeps in the Keychain, by name and where it is used:
  connector variables and headers, connector sign-ins, model-source keys, issue-link keys. Values never leave the core.
  Replace writes a new value; delete removes the item and the file's pointer to it (a sign-in is signed out).
  **For runs** holds run secrets: named values (an API key a test suite needs) put into the engine's environment when
  a run of the kinds you pick (builds, QA passes, automations) starts in one of the repos you pick, so the agent and
  the checks can read them; they never go into a brief or a run's records. The names and scopes are in
  `~/.practorum/run-secrets.json`, the values in the Keychain (`practorum.run-secrets`); names that change how programs
  run (`PATH`, `HOME`, `NODE_OPTIONS`, `DYLD_*`, `GIT_*`, proxies …) are refused. **Hide from the agent** gives the run a
  placeholder and puts the real key in on the way to the **Hosts** you name, in one **Header** (`Authorization`, or one such
  as `X-Api-Key`): the agent can use the key but not read it. The value moves to a store of its own
  (`practorum.hidden-secrets`). Which tools work with it is in [safety.md](safety.md).
- **Computer use** (Settings → Computer use) says which apps agents may use, for chats and for
  [automations that work in apps](automations.md#a-task-in-your-apps): a list for each, one for each project, or one for everything. **When
  nobody is there** says what an automation does with an act that needs your yes. When a change gives agents more, a dialog of the system
  asks you first. **Testers may use apps**, for each project and off at first, lets the tester of a run work in the project's listed
  apps and try the app that the run built, and on a Mac the QA pass of a pull request the app that it started. The new run dialog
  says whether it is on. What the agent can do on each system, and the risks, are in [safety.md](safety.md#computer-use-off-by-default).
- **Account** (Settings → Account) is optional: everything on this computer works with no account and no network.
  Sign in with GitHub opens the browser (PKCE: the verifier stays in memory, and a `practorum://auth` link for a
  sign-in the app did not start is ignored); the session goes to the keychain (`practorum.account`). The page shows
  the plan, Upgrade (Stripe Checkout in the browser; only when the server says that paid plans are open), Manage billing (the Customer Portal; only for the account that pays, also after a payment that failed) and, for a team owner, the
  seats. The plan comes from a signed entitlement token, checked in the app against the key in `account.rs`
  (`ENTITLEMENT_KEY`, set at release from the server's `npm run keygen`); it only shows or hides paid parts. With the
  `relay` entitlement the app keeps a WebSocket to the server, sends run states and the plans and merges that wait, and applies an
  answer from a phone or the web (`app.practorum.com`: approve, change or reject; merge or send back) through the same commands as its
  own buttons. The server keeps no run: a phone that connects gets the active ones from the app. A yes counts only for the plan or
  commit that the phone showed. **Sign out phones** ends every phone's session at once.
  With the `notifications` entitlement the phone page also has **Notifications** (off until turned on): a push to that phone, or an
  email to an address you confirm, when a plan or a merge waits, a run failed or a run is done, also while no page is open. The app
  must run and be online. A push names the run, encrypted so that the push service cannot read it; an email names no run.
  With `cloud_triggers` too, the events of cloud triggers (`docs/automations.md`) come over the same WebSocket, only to the
  computer that made the trigger: it is known by a random ID in `~/.practorum/computer-id`.
  What a team has here: [Teams](teams.md). **Sign in with your company** asks for a work email and opens the company's own page:
  [Company sign-in](enterprise.md#company-sign-in-sso).
  With the `sync` entitlement the page has **Sync**, off until you turn it on: your settings, the skills in `~/.claude/skills` and your
  newest 200 runs of each computer (plan, log, checks, costs) on all your computers. Each piece is locked on the computer
  with a key that is only in your keychains (`practorum.sync`) and, locked by it, behind your recovery code; the server sees how many
  pieces there are, their rough sizes and when they change. A second computer gets the key by two 6-digit codes that you type, or by the recovery
  code. With the codes it knows the newest state from the other computer. With the recovery code it cannot tell whether the server gave it an older
  one, only that it is not older than the code; so it shows the date of the data it got. Never synced: secrets, sign-ins, permissions and trust, the sandbox, merge approval, limits, computer use, connectors, model
  sources, services, hooks, automations, chats, skills whose header has more than simple lines without a say in what may run, and anything that names a folder. The newest change of each setting and skill wins; a
  skill that was replaced or removed stays in `<state>/sync/kept`. Runs of other computers are single files in `<state>/sync/runs`,
  to read only. Signing out stops it, and leaves the key and the copies here: **Turn off** first if they must go. **Remove a lost computer** makes a new key and sends everything again. How it works and what a lying server could still do:
  the top of `desktop/src-tauri/src/sync/mod.rs`.
  **Usage data**, off unless turned on, sends once a week exactly `{install_id, os, app_version, week, runs,
  green_merges}`; the page shows the report as it would go out. For a local server: `PRACTORUM_API=http://localhost:8787`
  and, in a debug build, `PRACTORUM_ENTITLEMENT_KEY=<its public key>`.
- **Diffs** (Settings → Diffs): unified or split, wrap long lines, + / − signs or color only, and hide
  whitespace-only changes (a removed and an added line that differ only in spaces show as unchanged; a file with
  nothing else is left out). Every diff view reads them.
- **Diagnostics** (Settings → Diagnostics, or Help): versions of the app, macOS, Python, `claude`, `codex`, `grok`, `gh` and
  `git`, the app's folders, the runtime check, and the last error lines of the logs (automations, the 10 newest chats'
  and runs' `engine.log`). Copy report puts it on the clipboard; Save bug report writes
  `~/Downloads/practorum-report-<time>.zip` with the report and the last 256 KB of each log. Both pass through a
  redaction first: known token formats (`ghp_`, `github_pat_`, `sk-`, `xoxb-`, `AKIA`, JWTs, …), the value of any name
  that ends with or has a part token, secret, password, pass, key, auth, bearer, cookie or credential (`GITHUB_TOKEN=…`,
  `MY_API_KEY: …`, `"accessToken": "…"`, `--token …`, a whole `Cookie:` line), whole `-----BEGIN … PRIVATE KEY-----`
  blocks, base64 runs of 24+ characters that look random, long random words, e-mail addresses and the home folder (`~`).
  Where your organization asks for [audit lines](audit.md) of this computer, it shows how many wait and the last error.
- **New chat screen** (Settings → Appearance): a built-in look, or a PNG, JPEG, GIF or WebP of 600 KB at most kept as a
  data URL in the app's settings, behind it; and a logo: one of six built-in marks, or your own square PNG, JPEG, GIF or
  WebP of 100 KB at most, kept the same way.
- **Select several** (the check-list button over the run or chat list, or the boxes on All runs and chats): pin, archive,
  move to a section, or delete (after a confirm; a working run is refused; a run goes with its build worktrees and
  `practorum-work/<run>/` branches).
- **Help** (the ? in the rail): Lessons, Set up this Mac, keyboard shortcuts and Diagnostics. **Lessons** is a card that
  stays open beside the app (not a modal): three tracks (Getting started; Runs and review; Automations and connectors)
  of five lessons and a three-question quiz each. A lesson can hold a step to do in the app ("Open the Inbox with ⌘I");
  it ticks by itself when the view that does it sends its act (`didAct()`, a fixed list in `desktop/ui/src/lib/academy.ts`:
  a rail view opened, the command menu, Add project, New run, Approve & build, a chat message, Changes, a connector or
  automation saved), or by **Mark done**. Progress per lesson and track, with a reset per track, is kept in
  localStorage (`practorum.academy`); the Help menu shows a ring of it. Lessons are `desktop/ui/src/lessons/<track>/*.md`
  (front matter `task:` and `event:`); tracks and quizzes are `desktop/ui/src/lessons/tracks.json`. English only.
  **Set up this Mac** lists what is missing. It also sits on top of the Inbox until you hide it, and the sidebar names the next step: GitHub signed in (`gh auth status`), `claude`, `codex` and `grok` installed and signed in, one of them is enough (`claude auth status
  --json`, `codex login status`, and for `grok` its sign-in file or a key; only yes or no reaches the window), a first project, notifications allowed; each with
  a fix (install page, copy the sign-in command, Add project, Allow).

## Grok Build

Grok Build (`grok`, once the Cursor CLI) is an engine for runs and chats beside Claude Code and Codex. Install it, then sign in with `grok login`,
with a Grok or a Cursor plan. It must be 2.0.25 or newer. A key in `CURSOR_API_KEY` or `XAI_API_KEY` works too.

It always works in Practorum's own sandbox ([Safety](safety.md#sandbox)), also in a chat, and does not start where there is none. So it writes only in
its folder and temp folders, and a chat cannot commit in a worktree. It cannot ask you anything during a command, so its levels are:

| Level in a chat | What it does |
|---|---|
| Sandbox, no review | Runs any command, in the sandbox |
| Sandbox + review | Runs commands in the sandbox; Grok refuses the ones it judges unsafe |
| Edit files | Edits files, but runs no commands |
| Read only | Reads files |

Your rules that ask or block become a refusal. At **Sandbox + review** a chat also refuses the commands that Practorum else asks about, such as `rm -rf` and
`git push --force`. No level reads secret files such as `.env` with its own tools, unless you turn that off in the rules editor. Connectors work at the two upper levels only.

What it does not do yet:

- Lead a track, use your apps (computer use), or use the tools of the Browser panel.
- Review a pull request of someone else, or work in a folder that is not trusted.
- Use a model source from the next section. With `grok` you use the models of your Grok plan.
- Load your own Grok settings, plugins and connectors (`~/.grok`). It loads the skills of the project.
- Import chats that you started in Grok itself.
- Say what it cost: a plan has no price per call, so a dollar limit does not stop it. Time and round limits do.

## Model sources

Runs and chats can use models from other providers with your own key. Add them in **Settings → Model sources**.
They are saved in `~/.practorum/providers.json` (mode 0600), which never holds a key:

    {"providers": [{"id": "openrouter", "name": "OpenRouter", "kind": "openrouter",
                    "base_url": "https://openrouter.ai/api/v1", "models": ["qwen/qwen3-coder"], "key": {"keychain": true}}]}

| Kind | Engine | What the agent CLI gets |
|---|---|---|
| `openai` (OpenAI-compatible URL), `openrouter` | codex | `-c model_provider="practorum"`, `-c model_providers.practorum.base_url=…`, `wire_api="responses"`, `env_key="PRACTORUM_PROVIDER_KEY"`; the placeholder in that variable |
| `ollama` (on this Mac) | codex | `--oss --local-provider ollama`, `CODEX_OSS_BASE_URL=<base_url>/v1` |
| `anthropic` (Anthropic-compatible URL) | claude-code | `ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN` (a Bearer token), the model aliases set to the chosen model |

**Connect OpenRouter** signs you in to your own OpenRouter account in the browser and adds it as a source, with no key to
copy. OpenRouter makes a key for Practorum and bills you; you can set a limit for that key on OpenRouter's page. To change
the models, test the source, then edit it. To end the access, remove the source and delete the key at OpenRouter.

Buttons in the form fill in the address, and mostly a model id, of Z.ai (GLM), DeepSeek, Kimi, MiniMax, xAI (Grok), LM Studio
and Vercel AI Gateway. A model id may end in `[1m]`: it tells Claude Code that the model takes a million tokens, and is not sent.

- With a key, the CLI never gets the source's own URL or the key: its base URL is an address on this computer, and it holds
  a placeholder. The engine puts the key into each request ([Safety](safety.md#sandbox), "Keys the agent does not hold").
- A source's models appear in every model picker under its name, as `@<id>/<model>`.
- The URL must be https; plain http only to `localhost`, `127.0.0.1` or `[::1]`. Codex no longer speaks the
  Chat Completions API, so an OpenAI-compatible URL must offer `/responses`.
- The key lives in the Keychain (service `practorum.providers`, account `<id>/api_key`). When the app starts an engine
  it passes the sources on an inherited pipe, never in the engine's environment (where `ps` would show them); the
  engine reads and closes it at once, so neither the agent CLI nor checks, setup commands and git ever see a key. A key helper runs
  in the engine too: at each call, again after 5 minutes, and when the service refuses the key.
- The engine, not the CLI, checks the source's certificate. A company's own certificate must be in a file that `SSL_CERT_FILE` or
  `NODE_EXTRA_CA_CERTS` names. A proxy in `HTTPS_PROXY` is used (an `http://` one).
- An Anthropic-compatible source without a key still gets a placeholder token, so the CLI never sends its own
  sign-in to that endpoint.
- Test sends one small request from the app: the model list, or a 1-token answer for an Anthropic-compatible URL.
  The key never shows in its result.
- An automation may pick a model and a reasoning level (its Config tab); without one it uses the engine's own.
