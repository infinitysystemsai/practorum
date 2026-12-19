---
task: Send a message in a chat.
event: chat-sent
task2: Ask the agent to change a file, and watch its edit row show the change.
event2: file-edited
---
# Your first chat

A **chat** is a conversation with an agent CLI (`claude` or `codex`) in a folder.

Open **Chat** (⌘2) and click **New chat**. Before the first message, pick where it works: in place, on a new branch, or in its own worktree.

The picker next to the model sets what the agent may do:

- **Read only**: it changes nothing.
- **Edit files**: it edits files and asks before most commands.
- **Safe commands**: it edits files and runs commands that are safe.
- **Full access**: it runs any command without asking.

These are the Claude Code levels. Codex works in a sandbox, so it has its own: **Read only**, **Sandbox + ask** (it asks you before anything the sandbox stops), **Sandbox + review** (Codex reviews that itself), and **Full access**. Full access has no sandbox, and the app warns you before you turn it on.

More in the composer:

- Type **/** for commands and **@** to add a file.
- Hold ⌥Space to dictate.
- **Plan first** asks for a plan. Nothing changes until you read it and approve it.
