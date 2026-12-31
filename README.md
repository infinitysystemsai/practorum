<p align="center">
  <img src="desktop/src-tauri/icons/128x128@2x.png" width="112" height="112" alt="Practorum icon">
</p>

<h1 align="center">Practorum</h1>

<p align="center">
  <b>Let AI agents build. Merge only what passes.</b>
</p>

<p align="center">
  <a href="https://practorum.com/demo/app/">Try it in the browser</a> ·
  <a href="https://practorum.com">Website and film</a> ·
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#documentation">Docs</a>
</p>

<p align="center">
  <img src="docs/assets/demo.webp" alt="A run in Practorum: you approve a plan of three features, each is built and checked, one try is refused and built again, and all three merge" width="900">
</p>

Practorum is a desktop app and a command line tool that runs the coding agents you already have,
**Claude Code** and **Codex**. You write a brief. An agent turns it into a plan with checks, and you approve it.
Each feature is then built in its own git worktree, checked outside the agent that built it, and merged only
when every check passes.

It runs on your machine. The app needs no account, and a run is plain files in your repo.

## Why

Agents say "done" too early. Their own tests pass, and the code is still wrong.

<table>
  <tr>
    <td width="46%"><img src="docs/assets/attempt.webp" alt="A feature's history: the builder's own tests pass, the reviewer refuses the first attempt, and the second attempt passes"></td>
    <td>
      <b>From the <a href="https://practorum.com/demo/app/">demo</a>, a scripted run you can click through:</b><br><br>
      The builder writes the feature and reports: "All 9 tests pass."<br><br>
      The reviewer, a separate agent, reads the change. It finds money rounded down where the brief says half up,
      and refuses it.<br><br>
      The builder gets the reason and tries again. Only attempt 2 is merged.<br><br>
      Your branch never had the bug.
    </td>
  </tr>
</table>

- **Nothing merges red.** A merge gate runs the checks again on the merged result, not only on the feature alone.
- **You approve first.** The run stops after the plan and shows every feature and every command it will run.
- **Two agents, not one.** Pick a reviewer, let one build and the other review, so a second model looks at every change.
- **Builders stay in their folder.** A sandbox lets a builder write only to its worktree, temp folders and tool caches of its own.
- **Your accounts.** Use your own subscription, an API key, Amazon Bedrock or Google Vertex.

## How a run goes

```
Brief  →  Plan  →  Build  →  Check  →  Merge
 you      you       agents    tests +   only what
 write    approve   in        a second  passes
                    parallel  agent
```

| | |
|---|---|
| <img src="docs/assets/plan.webp" alt="The plan, waiting for approval, with the commands its checks will run"> | <img src="docs/assets/changes.webp" alt="The changes of a run beside the list of what must be true, 6 of 6 proven"> |
| **Approve the plan.** See the features, the checks and the commands before anything is built. | **Read the result.** Every change, next to the list of what it had to prove. |

## What else it does

- **Chats** with an agent in any project, from read-only to full access.
- **Tracks** for a long goal: a lead agent starts runs and chats, and keeps a log.
- **Automations** on a schedule, a commit, a file change, a webhook or GitHub activity.
- **Reviews**: guided tours of pull requests, and pull requests opened through your own `gh`.
- **Issue links**: paste a GitHub, Linear, Jira or Slack link and get a brief.
- **Connectors** for MCP servers, with their secrets in your system keychain.
- **Inbox**: every question, finished plan and failure in one place.
- **Computer use** in a chat, off by default: the agent works in the apps you list, in the background, and asks before
  each new app and each risky act. On the Mac; on Windows and Linux it does less and was tried only on test machines, see
  [what each system can do](docs/safety.md#computer-use-on-windows-and-linux).

## Install

| System | Status | |
|---|---|---|
| macOS, Apple Silicon | First release | `.dmg` from [Releases](https://github.com/infinitysystemsai/practorum/releases), or `brew install --cask infinitysystemsai/tap/practorum` |
| Windows 10 and 11 | Beta, needs WSL 2 | `.exe` from [Releases](https://github.com/infinitysystemsai/practorum/releases), or `winget install InfinitySystems.Practorum` |
| Linux, x86-64 | Beta | `.deb` or `.rpm` from [Releases](https://github.com/infinitysystemsai/practorum/releases) |

You also need:

- `git`
- an agent you are signed in to: [Claude Code](https://docs.anthropic.com/en/docs/claude-code) (`claude`),
  [Codex](https://github.com/openai/codex) (`codex`), or [Grok Build](https://docs.grok.com/build/overview) (`grok`). Practorum never asks for that sign-in or keeps it.
- `gh`, only if you want it to open pull requests

## Quick start

**In the app:** open a git repo, press **New run**, write what you want in plain English, and approve the plan.

**On the command line** (Python 3.11 or newer), first with a fake agent, so it needs no account:

```sh
git clone https://github.com/infinitysystemsai/practorum && cd practorum
python3 -m practorum.cli run --repo /path/to/a/git/repo --brief examples/todo.brief --engine fake
```

Then a real one, where one agent builds and the other reviews:

```sh
python3 -m practorum.cli run --repo /path/to/a/git/repo --brief brief.txt \
  --engine claude-code --validator-engine codex
```

## Documentation

| | |
|---|---|
| [How it works](docs/how-it-works.md) | The parts of a run, and what the loop does |
| [Safety](docs/safety.md) | Approval, the sandbox, permissions, trusted folders |
| [Desktop app](docs/desktop-app.md) | Every screen, and how to build the app |
| [Command line](docs/command-line.md) | Every command and option |
| [Settings and model sources](docs/settings.md) | Settings, API keys, cloud providers |
| [Managed settings](docs/managed-settings.md) | What a company can set and lock on its computers |
| [Your own server](docs/self-hosting.md) | How a company runs the server for accounts, relay and sync itself |
| [Audit export](docs/audit.md) | Who did what in a company, as lines for its log system |
| [Tracks](docs/tracks.md) | Long goals with a lead agent |
| [Automations](docs/automations.md) | Triggers, schedules, webhooks |
| [Connectors and issue links](docs/integrations.md) | MCP servers, and issues that become briefs |
| [Skills, reviews and the wiki](docs/skills-reviews-wiki.md) | Agent skills, pull requests, stats, the repo wiki |
| [Development](docs/development.md) · [Releasing](docs/release.md) | Tests, code layout, signing and publishing |

## Contributing

Bug reports and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md) and the
[Code of Conduct](CODE_OF_CONDUCT.md). For a security problem, read [SECURITY.md](SECURITY.md) first.

## License

[AGPL-3.0-only](LICENSE). Copyright 2026 Infinity Systems LLC; see [NOTICE](NOTICE). Versions published before
2026-12-18 remain under the Apache License 2.0. A commercial license is available from Infinity Systems LLC. The name
and icon are trademarks and are not covered by the license.
