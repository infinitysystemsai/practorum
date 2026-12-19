---
task: Open a project's readiness report (project menu → Readiness) and press Check now.
event: readiness-checked
task2: Press Fix in a chat to let an agent work on what failed.
event2: readiness-fix
---
# Is your repo ready?

Agents do better work in a repo that tells them how to build and test it. **Readiness** scores a project on that.

It checks what a run needs first: the agent tools are installed, the checkout is clean, and a fresh worktree sets up.
Then it looks for what helps an agent: run steps in the README, an agent docs file, a test command, lint and type
checks, CI, pre-commit hooks and an example env file.

Each check has a **level** from 1 to 5. The repo's level is the highest one whose checks, and all below it, pass.

**Fix in a chat** starts a chat in the repo with the failed checks as its first message. You can add your own checks
too: a file that must be there, or a command that must pass.
