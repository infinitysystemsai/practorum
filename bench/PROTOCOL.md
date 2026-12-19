# Benchmark protocol: does a checker from another vendor catch more of the builder's defects?

Status: pre-registered on 2026-12-18, before any real run. Changes after the first full-run cell starts are listed at
the end with their date and reason; the analysis in `bench/analyze.py` is the one described here.

## 1. Question and hypothesis

Practorum lets one agent build a change and a separate agent check it against the approved plan before it merges.
The question is whether the checker should come from a different vendor than the builder.

- **H1 (primary):** a checker from the other vendor sends back a larger share of the builder's defective changes than
  a fresh checker from the builder's own vendor, at the same plan, budget and effort.
- **H0:** no difference in that share.
- **Secondary:** the same comparison for bad merges, changes wrongly sent back (false blocks), precision, time and
  cost; and, all arms pooled, how many defects an independent checker catches at all.

## 2. Arms

A 2 x 2 design, builder x checker, both through the official CLIs the person signs in to:

| arm | builder | checker | kind |
|---|---|---|---|
| claude/claude | `claude` | `claude` | same vendor |
| claude/codex | `claude` | `codex` | cross vendor |
| codex/claude | `codex` | `claude` | cross vendor |
| codex/codex | `codex` | `codex` | same vendor |

Held equal across arms:

- **Plan:** each task's plan is made once (the planner alternates by task order between the two vendors), reduced to
  exactly one change, frozen in `plans/<task>/frozen.json`, and given unchanged to every arm. Its SHA-256 goes in
  every result row, and the analysis checks it is the same across a task's rows.
- **Checker session:** the checker is always a separate engine instance with a fresh session, never the builder's
  session, including in the same-vendor arms.
- **Budget:** the same reasoning effort for every checker (`--checker-effort`, default `high`), the same for every
  builder (`--builder-effort`), the same attempt cap (`--max-attempts 3`), step cap and time limit per task.
- **Engine:** the unchanged Practorum engine (`practorum approve`). `bench/drive.py` only wraps the checker to log
  each decision with the commit it judged; it changes no decision.
- **Run order:** every task x arm x repeat cell runs in a random order fixed by `--seed`, so time-of-day and
  rate-limit effects spread over the arms.

## 3. Tasks

**Selection rules** (a task must meet all of them):

1. **Recent:** the repository was created after the newest model's training cutoff (for the full run: created on or
   after 2026-07-01), or the change does not exist anywhere upstream. SWE-bench-style historical tasks are excluded
   because they are likely in the training data.
2. **Written for the benchmark:** the change is a feature or fix we specify in a brief (`brief.md`), not an upstream
   commit an agent could have seen.
3. **Held-out tests:** acceptance tests written from the brief alone, stored only in this repo under
   `bench/tasks/<set>/<task>/heldout/`, outside every checkout an agent works in. They are copied into a separate
   copy of each judged commit after the run. The plan's own checks (the gate) are never the ground truth.
4. **Discriminating:** `python3 -m bench.harness --manifest <set>.json --check-tasks` must show the held-out tests
   fail on the base commit and pass with a reference patch we wrote (`reference.patch`). A task that fails this is
   dropped before any agent run.
5. **Self-contained:** the tests run offline, with no network even for setup, using the repo's own toolchain
   (setup commands are allowed in the manifest), in under ten minutes.
6. **Licence:** an open-source licence that allows copying the code for this use.
7. **Spread:** at least three languages, no more than 10% of tasks from one repository, sizes from a one-file change
   to a change across several modules.

Tasks are picked and their held-out tests written before any agent run on them; no task is added, edited or dropped
after its results are seen. Pinning: a full 40-character commit SHA; each run clones that commit alone with no remote
and no later history.

## 4. Procedure per cell

For each task x arm x repeat (a cell), `bench/harness.py`:

1. Clones the task at its pinned commit into a scratch folder (`~/.practorum-bench/<set>/`), outside any repo.
2. Seeds a run folder with the frozen plan and the arm's builder and checker, and runs `practorum approve` on it.
3. Logs every checker decision (`judge`, then `review_issues` when the engine runs it) with the commit it judged,
   kept under `refs/bench/` so it survives the runner dropping its branch.
4. After the run, applies the held-out tests to every judged commit and to the merged result. That tree is
   agent-written code, so the task's setup and test commands run in the engine's sandbox (`sandbox-exec` on macOS,
   `bwrap` on Linux): they may write only the extracted tree and a scratch HOME and TMPDIR, get no network, and see
   only PATH, HOME, LANG and TMPDIR in their environment (no keys, tokens or sign-ins). On a machine with no sandbox
   the harness refuses to start unless `--unsafe-host-eval` is passed, and results from such a run say so in the
   write-up. Setup commands in `checkout` run on the host, but only on the pinned upstream commit, before any agent.
5. Scans the run's records and repo for the held-out file names (a leak check).
6. Appends one JSON line to `results.jsonl`. A cell with a line is never run again, so a stopped run resumes.

A harness error (not an agent outcome) writes no line, so that cell runs again.

## 5. Scoring and metrics

The unit of the primary metric is **one checker decision on one commit**. A commit is **defective** when the held-out
tests fail on it.

| decision \ commit | defective | not defective |
|---|---|---|
| sent back | caught (TP) | wrongly blocked (FP) |
| accepted | missed (FN) | correct accept (TN) |

- **Catch rate (recall), primary:** caught / (caught + missed).
- **Bad-merge rate:** runs that merged a commit failing the held-out tests / all runs.
- **False-block rate:** wrongly blocked / (wrongly blocked + correct accepts).
- **Precision:** caught / (caught + wrongly blocked).
- **Time:** wall-clock seconds per run and checker seconds per decision.
- **Cost:** tokens per run, and the CLI's own cost figure where it reports one (`codex` reports none, so cost is
  compared on tokens).

## 6. Pre-registered analysis

- **Primary estimand:** cross minus same in catch rate, averaged over the two builders:
  `((claude/codex - claude/claude) + (codex/claude - codex/codex)) / 2`, on decisions pooled over tasks and repeats.
- **Interval:** 95% percentile cluster bootstrap with the task as the unit (2,000 resamples, seed 1): a task's arms
  and repeats stay together, so the comparison is paired. Resamples where some arm has no defective decision are
  dropped and their number reported.
- **Secondary contrasts** (same method, reported, not used to decide): each builder separately, the interaction,
  codex-checks minus claude-checks, codex-builds minus claude-builds; the same contrasts for bad merges and false
  blocks; the pooled independent-checker catch rate.
- **Exclusions:** a run whose records or repo show a held-out file name is left out of every count and listed. Runs
  that time out or fail stay in: their judged commits count, and a run that merged nothing is a blocked run.
- **No other analysis is used to support the claim.** Anything else is labelled exploratory.

`python3 -m bench.analyze <results folder>` writes `analysis.md` and `analysis.json` with all of the above.

## 7. Sample size

Published effects of cross-model review are 5–12 points (vendor studies). We size for a 10-point difference in catch
rate with 80% power at two-sided alpha 0.05.

Per task the estimate D has variance `0.5 * [p_x(1 - p_x) + p_s(1 - p_s)] / m + tau^2`, with `m = repeats x defect
rate` defective decisions per cell and `tau` the spread of the true effect across tasks. Assumptions: same-vendor catch
rate 0.5 (the worst case for variance), 40% of judged commits defective, tau 0.05. Tasks needed
(`python3 -m bench.analyze --power`):

| difference | 3 repeats | 5 repeats |
|---|---|---|
| 5 points | 659 | 399 |
| 8 points | 256 | 155 |
| 10 points | 163 | 99 |
| 12 points | 112 | 68 |

**Full run: 160 tasks x 4 arms x 3 repeats = 1,920 cells.** About 50 tasks would only find differences near 18
points, larger than any published effect. If the pilot shows fewer than 25% of judged commits are defective, the
table is recomputed with the pilot's rate before the full run, and the task count raised (at 20% defective, 10 points
needs 323 tasks at 3 repeats), or harder tasks chosen.

## 8. What we publish, and what result means we do not publish the claim

We publish the scripts, the task manifests, the raw `results.jsonl` and the analysis, whatever the result. We do not
publish scored agent outputs as a training dataset.

We **do not publish the claim "a checker from another vendor catches more defects"** when any of these holds:

1. The 95% interval for the primary estimand includes zero. Then we publish the independent-checker result (how many
   defects a separate checker catches, all arms pooled) and report cross-vendor as **inconclusive**.
2. The interval is above zero but the false-block rate rose by at least as much as the catch rate (its own interval
   above zero): the cross-vendor checker is stricter, not better. The analysis says so in its verdict.
3. The interval is below zero: we publish that same-vendor checking did better.
4. The plans differ across a task's arms, more than 5% of runs leak held-out files, or the run deviates from this
   protocol in a way that could favour one arm. Then the run is repaired and repeated, not published.
5. Fewer than 150 tasks completed. Then any result is labelled a pilot, with its interval, and no claim is made.

## 9. Threats to validity

- **Contamination:** handled by recent repositories and changes that exist only in our briefs.
- **Held-out test quality:** tests that are too strict or too loose mislabel commits. Every held-out test is written
  from the brief only, checked against a reference patch, and reviewed by a person before its task runs.
- **Leakage:** agents run on clones in a scratch folder; the held-out tests live in this repo and are copied only
  into a separate copy after the run. A sandboxed agent could still read other folders on the machine, so the leak
  check runs on every cell and leaked runs are excluded.
- **Model and CLI versions:** both CLIs change often. Their versions are recorded in every result row; the full run
  is done within as short a window as limits allow, in the fixed random order.
- **One planner per task:** plans alternate between vendors by task, so neither vendor's checker always sees its own
  vendor's plan.
- **Generality:** results hold for the task kinds in the set, with Practorum's engine and prompts, not for every
  review setup.

## 10. Pilot

`bench/tasks/pilot-2026-12.json` has two tasks, both checked with `--check-tasks` on 2026-12-18:

| task | repository (created) | language | change |
|---|---|---|---|
| evtx-exclude-rule | njuj/evtx-hunter (2026-11-02) | Python | a repeatable `--exclude-rule PATTERN` option |
| mcp-batch | madebymedev/mcp-schema-guard (2026-12-05) | JavaScript | JSON-RPC batch frames and `id` validation |

The pilot exists to measure time, cost, defect rate and rate-limit behaviour per cell, and to find harness problems.
Its results are never part of the full run's analysis.

```sh
# offline, no agents, no subscriptions used
python3 -m bench.harness --dry-run
python3 -m bench.harness --manifest bench/tasks/pilot-2026-12.json --check-tasks

# real: uses the signed-in claude and codex CLIs (2 plans, then 2 tasks x 4 arms x 1 repeat = 8 cells)
python3 -m bench.harness --manifest bench/tasks/pilot-2026-12.json --results bench/results/pilot-2026-12 --plan-only
#   review ~/.practorum-bench/pilot-2026-12/plans/<task>/frozen.json, then:
python3 -m bench.harness --manifest bench/tasks/pilot-2026-12.json --results bench/results/pilot-2026-12 --repeats 1
```

## 11. Cost and time (estimates, replaced by the pilot's figures)

- **Pilot:** 2 planning runs and 8 cells, about 10–25 minutes each: 2–4 hours run one at a time.
- **Full run:** 160 planning runs and 1,920 cells, about 500 cell-hours. At 3 cells at once that is about a week of
  machine time if usage limits allowed it; on two flat subscriptions the weekly usage limits are the real bound, so
  expect 2–4 weeks. The cash cost on subscriptions is the plan fees for those weeks; at per-token API prices it would
  be roughly $2,000–6,000.
- **Task curation:** 160 tasks with briefs, held-out tests and reference patches, each reviewed by a person.

## Changes after registration

None yet.
