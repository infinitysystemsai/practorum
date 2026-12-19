---
task: Approve a plan with Approve & build, or ⌘↵.
event: plan-approved
---
# Read the plan

Before you approve, look at three things:

- **Features**: one card per piece of work, with what it depends on.
- **Checks**: the exact commands that decide if a feature passes. Nothing else can pass it.
- **Assertions**: the behaviour the work must show. Each check names the assertions it proves.

A plan needs at least one end-to-end check: a user test or a check of the whole repo.

Then pick one:

- **Approve & build** (⌘↵) starts the work.
- **Request changes** sends the plan back with your note.
- **Reject** ends the run.
