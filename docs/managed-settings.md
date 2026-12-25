# Managed settings

A company can set some of Practorum's settings on the computers it manages, with the tool it already uses for that (Jamf, Intune, Group Policy,
Ansible). People cannot change them: the app shows such a setting with **Set by your organization**, and both the app and the engine keep to it,
also when somebody runs `prac` in a terminal, when an automation runs while the app is closed, and when an old run is resumed.

They need no account, no plan and no network. They only ever make things stricter: where a [team's rule](teams.md#rules-for-runs) or a person's own setting is
stricter, that one counts.

## The keys

| Key | Value | What it does |
|---|---|---|
| `ServerAddress` | `https://practorum.example.com` (no path) | The app uses this server ([your own](self-hosting.md)) instead of Practorum's for the account, sync, the relay and cloud triggers. Needs `ServerKey`. |
| `ServerKey` | 43 characters (Ed25519, base64url) | The public key of what that server signs: plans and team rules. Needs `ServerAddress`. |
| `CompanyDomain` | `example.com` | The domain of your company, for the company sign-in. |
| `RequireCompanySignIn` | true or false | The app takes only an account that signed in with `CompanyDomain`. Needs that key. An account from before no longer counts. |
| `AllowedAgents` | a list of `claude-code`, `codex`, `grok` | Only these agents work here: in runs (as builder and as reviewer), chats, loops, goals, tracks, reviews and automations. |
| `HighestAccessLevel` | `off`, `low`, `medium`, `high` or `full` | The most an agent may do by itself. See [below](#the-highest-access-level). |
| `DisableModelSources` | true or false | Nobody adds or uses a [model source](settings.md#model-sources) of their own. The variables that point Claude Code or Codex at another service are taken out too. |
| `DisableConnectors` | true or false | Nobody adds or uses a [connector](connectors.md) of their own, and Claude Code gets no MCP server from its own settings or from the repo either. |
| `AuditAddress` | `https://audit.example.com/practorum` | Where this computer sends a line about each run, plan, merge and access level: [Audit export](audit.md#lines-of-the-computers). A port may be in it. |
| `AuditHeader` | `Name: value` | One header to send with them, for signing in there. Needs `AuditAddress`. |
| `DisableUpdates` | true or false | The app never looks for a newer version of itself and never installs one. You install the updates. |

A key that you leave out limits nothing. Samples with every key are in [packaging/managed](../packaging/managed): a configuration profile for
macOS, an ADMX with its ADML for Windows, and a `managed.json` for Linux.

`AuditHeader` holds a secret that every user of the computer can read, because the app runs as that user. Give it a token that can only write.
In the [sandbox](safety.md#sandbox) an agent cannot read it. The app never shows its value, and a bug report has only the names of the keys.

As soon as one key is set, two more things hold: the variables for testers (`PRACTORUM_API` and the like) do not count, and neither does
an engine location that somebody chose under Settings → Advanced. The app uses the engine that came with it.

### The highest access level

People may pick a lower level in a chat, and a level above the highest one runs as the highest one.

- `high`: no chat gets **Full access** of Codex, which is Codex without its sandbox.
- `medium`: also, the builders and testers of a run always work in the [sandbox](safety.md#sandbox), and it cannot be given Docker.
  On a computer where the sandbox does not work, a run does not start.
- `low` and `off`: also, there are no runs, because the agents of a run change files without asking. Chats work.

A permission rule of the user (**Always allow**) is a yes that they saved: at `low` it still answers a question of the agent.

## macOS

A configuration profile with a payload for `dev.practorum.desktop`; [practorum.mobileconfig](../packaging/managed/practorum.mobileconfig) is one.
macOS writes the values to `/Library/Managed Preferences/dev.practorum.desktop.plist`, and the app and the engine read them there. What somebody writes with
`defaults write` goes to another place and never counts.

The profile must be one of the **computer**. A profile of one user does not count, because people may install such a profile themselves.

- **Jamf Pro**: Computers → Configuration Profiles → New, Level **Computer Level**, then Application & Custom Settings → Upload, preference
  domain `dev.practorum.desktop`, and the keys as a property list.
- **Intune**: Devices → macOS → Configuration → Create → Templates → **Custom**, deployment channel **Device channel**, and upload the
  `.mobileconfig`.

To see what arrived: `plutil -p "/Library/Managed Preferences/dev.practorum.desktop.plist"`.

## Windows

The values are in `HKEY_LOCAL_MACHINE\Software\Policies\Practorum`. Nothing under `HKEY_CURRENT_USER` counts. A text is `REG_SZ`, a switch is `REG_DWORD`
(1 or 0), and `AllowedAgents` is `REG_MULTI_SZ`.

- **Group Policy**: copy `Practorum.admx` to the `PolicyDefinitions` folder of the domain and `en-US\Practorum.adml` to its `en-US` folder. The settings are under
  Computer Configuration → Administrative Templates → Practorum.
- **Intune**: Devices → Configuration → Import ADMX, with both files, then a profile from **Imported Administrative templates**.

The engine works inside WSL there. It asks Windows for the policies itself, with `reg.exe`, so `prac` in a WSL terminal keeps to them too. Where
WSL cannot start Windows programs (`interop` is off in `/etc/wsl.conf`), the app hands them to the engine, and that one to each engine it starts; `prac` without the app then sees only `/etc/practorum/managed.json` of that distribution. Whoever is root in
their own WSL can get around all of this: if that matters, do not let people use a distribution of their own.

## Linux

Write `/etc/practorum/managed.json`, for example with [this sample](../packaging/managed/managed.json):

```sh
sudo install -d -m 755 -o root -g root /etc/practorum
sudo install -m 644 -o root -g root managed.json /etc/practorum/managed.json
```

The folder and the file must belong to root, nobody else may write them, everybody must be able to read them, neither may be a link, and the file has at most 64 KB.

## When something is wrong

The app always opens, and **Settings → Diagnostics** lists every setting, what is wrong with it, and what an administrator must write instead.

- **A wrong value** counts as the strictest one until it is corrected: a wrong level is `off`, a wrong list of agents allows only the right names in it, a wrong
  switch is on, and with a wrong server address or key the app talks to no server at all. The other keys work as they are.
- **A file that is damaged**, or that somebody other than root could have written, closes every key.
- **A name that this version does not know** is not used and is listed too, so a key for a newer version does no harm.

## When a change counts

The app reads the settings at every question it asks them, so a change counts at once; the screens show it when the window comes to the front. The engine reads them
when it starts: for each turn of a chat, each start of an automation, and once for a run. A run that is under way keeps the limits it started with, and a
run that is resumed gets the ones of now, not those it was started with.

## Changing the server

The app keeps a sign-in for one server only. After `ServerAddress` changes, it forgets the account and the team's rules of the old server and people sign in again; no
session, sync key or code of one server is sent to another, and what another key signed is not accepted.

## What this does not do

These settings hold for Practorum. They do not take power from somebody who can run any program on the computer:

- Practorum's engine is open source. People can run a changed or an older copy of it (an automation that
  they saved with their own engine location keeps it until it is saved again), or start `claude`, `codex` or `grok` themselves. To limit that, manage
  those programs as well: each has its own managed settings.
- Those programs also read files of their own, and Practorum does not check them: a model provider or an MCP server in `~/.codex/config.toml`, or an address
  in the `.claude/settings.json` of a repo.
- An administrator (or root) can change everything here.
- An agent runs as the user, so it can do what the user can. The sandbox keeps the agents of a run in their worktree; a chat has only its level.
- `RequireCompanySignIn` goes by the domain that the server signed into the account's plan pass. A changed app does not look at it, so turn on **Only company sign-in** at the server too: that is where it is certain.
- `DisableUpdates` is about Practorum. **Update** in Diagnostics still updates the agents' own programs.
- A workflow that Practorum wrote for GitHub Actions runs at GitHub, where none of this counts.

Tested with files of the test's own: the reading, the owner and link checks, each limit, and the samples against the keys. Not tried: a real Jamf, Intune or Group
Policy installation, and WSL with real policies.
