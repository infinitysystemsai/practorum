# Health and memory

**Health.** After 2 failed runs in a row, an automation is marked as failing. After 5, it pauses itself. Both send a notification and an Inbox item. A run that works clears it.

**Memory.** Each automation has its own folder outside the repo. Its runs can:

- leave a short note for the next run,
- report an outcome: did work, nothing to do, or failed,
- publish one HTML page as its dashboard.

A run started by outside input, such as a webhook body or a GitHub event, gets none of these tools. Text from others cannot leave notes for later runs.
