---
name: autoresearch
description: Experiment loop on a metric: measure the baseline and its noise, change one thing, measure again, print the metric lines, keep or discard the change.
---

# Run one experiment

The brief names a metric (what, how to measure it, which way is better) and one idea to try.

1. Baseline. Measure the metric on the unchanged code at least three times. Note the median and the spread: the
   spread is the noise.
2. Change one thing: the idea in the brief, nothing else.
3. Measure again the same way, the same number of times.
4. Print these lines at the end of your report, exactly in this form, so the lead agent can record them:

   METRIC name=<metric> baseline=<median before> value=<median after> noise=<spread> direction=<up|down>

5. Keep the change only when it beats the noise in the better direction and the tests still pass. Otherwise
   revert it and say so. Either way, say what you would try next.
