---
name: advisory-remediation
description: Fix one security advisory in a dependency: check that the project reaches it, upgrade or patch, prove it with a test, and record the outcome.
---

# Fix a security advisory

You get one advisory (its id, the package, the affected and fixed versions).

1. Confirm it applies. Find the package in the lock file and the version installed. Search the code for the
   affected function or module. If the project never reaches it, say "not affected" with the evidence (the
   import graph, the call sites you checked) and change nothing.
2. Pick the smallest fix. Prefer the lowest version that has the fix and the same major version. If no fixed
   version exists, pin away from the affected range or patch the call site, and say why.
3. Upgrade only that package (and what its upgrade needs). Run the install so the lock file changes the normal way.
4. Prove it. Run the project's tests. Add a test when the advisory names a behaviour the project uses.
   Run the ecosystem's audit tool again (npm audit, pip-audit, cargo audit) and show that this advisory is gone.
5. Report: the advisory id, the outcome (fixed, not affected, accept risk, defer), the versions before and after,
   the checks you ran and anything left for the user to decide.
