---
task: Open Settings with ⌘,.
event: view:settings
preset: autonomy=low
---
# Staying safe

Practorum runs agents on your Mac. These guards keep them in bounds.

- **Trusted folders**: the first chat or run in a folder asks if you trust it. An untrusted folder's own agent settings are not loaded.
- **Sandbox**: once you approve a plan, builds and checks may write only in their worktree, temp folders and tool caches.
- **Permissions**: allow, ask and block lists for commands, for all projects or one. See Settings → Permissions.
- **Secrets** stay in the macOS Keychain. Settings → Secrets lists them by name, never by value.

When something goes wrong, Settings → Diagnostics saves a bug report with secrets taken out.

A chat you start while this lesson is open begins at **Edit files**: Claude Code edits files but asks before most commands. Codex works inside its sandbox and asks before anything more.
