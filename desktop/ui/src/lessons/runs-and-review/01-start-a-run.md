---
task: Start a run with New run (⌘N).
event: run-started
anchor: new
spotlight: true
---
# Start a run

A **run** turns a short brief into working, checked code.

1. Pick a project in the switcher.
2. Click **New run** (⌘N).
3. Describe what you want in a few sentences. Say what done looks like.
4. Keep **Ask me before building** on, then start.

A brief that plans well, with what makes it work:

```example
Add a dark mode switch to the Settings page. [1]
It keeps the choice after the app restarts. [2]
Done when the switch changes the theme and npm test passes. [3]
---
1: It says what to build and where.
2: It names a behaviour a check can prove.
3: It says what done looks like, as a command.
```

The planner reads the repo and writes a plan: the features to build and the checks that prove each one.

With Ask me before building on, the run stops there and waits for you. The plan also shows in the Inbox.

**Save as … defaults** in New run keeps the engines, models and limits for this project.
