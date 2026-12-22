# How it works

The parts of a run and what the loop does today.

## The five parts

1. **Plan** — `features.json` (machine state) + `validation.md` (written checks). The plan's `assertions`
   (`[{"id": "A1", "text": "..."}]`) are the behaviour the work must show; each check names the ones it proves
   (`"assertions": ["A1"]`), and a feature's `expected` lines are the assertions its checks prove. The run view
   counts an assertion proven once one of its checks passed. A plan from before assertions uses its features'
   `expected` lines and `proves` numbers instead.
2. **Context space** — a run folder: shared documents + a per-session record log.
3. **Session tree** — one planner session and the builder sessions it starts.
4. **Builder** — builds one feature in its own worktree, commits, writes a handoff.
5. **Check** — tests each feature against its own checks. A check of a bug fix can also
   prove its test: the same command must fail on the code before the change (`fails_before`, see
   [Run guards](safety.md#run-guards); `fails_before` in the log). The **merge gate**
   then re-runs the checks on the merged result (this feature plus everything
   already landed) and merges only on a pass. An optional judge engine reviews
   each feature too; it can only fail a feature, never pass one.

A **budget** caps steps and wall-clock time. Time is checked between batches and
before each merge; each agent call and each check also has its own timeout. The steps a run used are kept in it
(`used_steps` in `space.json`), so a resume goes on counting; only the time budget starts again. A run stopped at its
step cap offers "Raise the step cap and resume" (`approve --space <run> --budget-steps <n>`, which saves the new cap; the app takes a cap above the steps used and at most 1000 more).

## What works

- The full loop (plan → build → check → gate → merge) with real git worktrees.
- **Parallel builders**: independent features build at once, each in its own
  worktree; dependencies (`id(after:other)`) are respected; merges are serialized.
  A feature that conflicts with one that just landed is rebuilt on the new base.
- **Cross-vendor check**: `--validator-engine` makes a different engine review
  each feature after the deterministic checks.
- **Ask before merge** (`--merge-approval high` or `always`): a feature that passed waits for your yes, always or only
  when its change is risky (`merge_waiting` and `merge_answer` in the log). Other features go on building. See
  [Ask before merge](safety.md#ask-before-merge).
- **Resume**: keeps the features that already landed and re-runs only the rest.
- **Stages**: a bigger plan groups its features into 1 to 4 stages, built in order.
  The plan may also give whole-repo checks (`final_checks`, the full test suite). They run on
  the merged result after each stage (or after the last feature), are logged as
  `milestone_check`, and are listed with the commands you approve. A failure adds one repair
  feature (`fix-<stage>`); if it fails too, or the check still fails after it, the run fails.
- **User tests**: the plan may give `user_tests`, short scenarios a user would try per stage
  ("start the dev server, open /login, sign in, see the dashboard"). Once a stage's whole-repo
  checks pass, the reviewer engine (else the builder) tries each one in a fresh, sandboxed check
  worktree with the tools it has (shell, curl, a headless browser if the repo has one) and answers
  pass or fail with evidence per scenario (`user_test` in the log; shown under the stage and
  listed in the approval). A failure is handled like a failed whole-repo check: one repair, then
  the run fails. A plan without them runs none. With [apps allowed for the project's testers](safety.md#computer-use-off-by-default)
  the tester may also open the built app in its window. A scenario that needed an act nobody was there to allow is then
  **Not tried**: it starts no repair and the run goes on, with the reason in the log and the run view.
- **Handoff notes**: each builder ends with what it left undone and what issues it found. A retry
  is told the previous attempt's notes; `run_done` lists the notes of the landed features, and
  the app shows them under "Left undone" and "Issues found". Issues found are confirmed by the
  reviewer before the merge. Left-undone notes need acknowledgement: once every feature landed, a
  run with unacknowledged ones ends with `notes_pending` (status "notes to acknowledge") instead of
  `run_done`. The run view shows each with **Acknowledge** (`ack/<feature>.<n>` in the run folder);
  the last one resumes the run, which then ends with `run_done` (each note says `acked`). A plain
  resume waits again while any is open. With `--allow-notes` (Settings → General → **Don't block
  on left-undone notes**) the run does not wait, and the unacknowledged notes show as warnings.
- **One re-plan**: when a feature fails all its attempts, the planner is asked once to rewrite it
  or split it into 1 to 3 smaller features (`replan` in the log). Features that waited for it wait
  for the last new one. If the re-plan errors or its features fail, the run fails.
- **Every run ends with a result**: `run_done`, or `run_failed` with a reason a
  person can act on.
- **Pull requests**, **automations** (each trigger has a lock and a cooldown, so
  a run does not re-trigger itself), **connectors** (MCP servers, secrets in the
  Keychain; see [Connectors](integrations.md#connectors)) and **issue intake** (paste text or a link; see [Issue links](integrations.md#issue-links)).
