---
task: Open All runs and chats from the rail.
event: view:sessions
---
# While it builds

After you approve, each feature is built in its own git worktree.

1. A **builder** builds the feature and commits.
2. A **checker** runs the feature's checks.
3. The **merge gate** runs the checks again on the merged result: this feature plus all that already landed. It merges only on a pass.

An optional judge can review each feature too. It can fail a feature, never pass one.

A **budget** caps the steps and the time. A run that hits a usage limit pauses. **Resume** goes on.

**All runs and chats** in the rail is one table of every run and chat. Sort it, filter it, and open a row.
