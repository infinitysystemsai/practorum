"""practorum: a small, local work-orchestrator.

A brief becomes a numbered contract. An orchestrator splits it into tasks. One
worker per task runs in its own git worktree and commits. A separate validator
(ideally a different model vendor) checks every task against written assertions.
Work is merged only when all checks pass. State lives in plain files.
"""

__version__ = "0.2.2"
