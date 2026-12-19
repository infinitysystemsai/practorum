---
name: fault-line
description: Root-cause hunt for a failure: reproduce it, narrow it to the first bad change or the smallest input, write the failing test, then fix the cause.
---

# Find the fault line

Work from evidence, one step at a time. Do not fix anything before you can make the failure happen.

1. Reproduce. Run the failing command or test exactly as reported. Note the error, the exit code and how long it
   took. If it does not fail, find what differs (environment, data, order, timing) before going on.
2. Narrow. Make the failure smaller: one test instead of the suite, the smallest input, the fewest steps. If it
   worked before, find the first bad commit (`git bisect run` with the smallest command that fails).
3. Explain. Name the line or the change that causes it and why, in one or two sentences. Check the explanation
   with one more experiment that it predicts.
4. Fix the cause, not the symptom. Add a test that fails before the fix and passes after it.
5. Report: how you reproduced it, the cause, the fix, the test, and what you ruled out on the way.
