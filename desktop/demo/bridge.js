/* The scripted demo: the app's own UI against a made-up project, with no engine, no network and nothing saved.
   It stands in for the Tauri bridge (window.__TAURI__) before the UI starts. The run waits for approval; Approve
   plays a scripted build (the timeline below) that the page polls like a live run. data.json comes from
   generate.mjs: the example project's real commits and diffs. Any command not listed answers null, as the app's
   UI checks do. */
(() => {
  const REPO = "/demo/billing-service", SPACE = REPO + "/.practorum/run-upgrades", NAME = "billing-service"
  const T0 = Date.now()   // the plan was made a few seconds before the page opened; the build is timed from Approve
  const ts = (s, from = T0) => new Date(from + s * 1000).toISOString()
  const SPEED = +new URLSearchParams(location.search).get("speed") || 1   // only the demo's own check asks for more
  const ready = fetch("data.json").then((r) => r.json())
  let D = null, startedAt = 0, approvedAt = 0
  const sha = (i) => D.commits[i].sha

  const BRIEF = `Add mid-cycle plan upgrades with proration to the billing service:
- \`upgrade(sub, new_plan, on)\` moves a subscription to a more expensive plan on a date inside its billing period.
- The customer is credited for the unused days of the old plan and charged for the remaining days of the new plan: one invoice line each.
- Amounts are whole cents, rounded half up.
- A new \`upgrade\` command prints both lines and the net amount due.
Add tests for each.
`
  const CMD = { f1: "python3 -m unittest tests.test_proration.DaysLeftTest", f2: "python3 -m unittest tests.test_upgrade.UpgradeTest", f3: "python3 -m unittest tests.test_cli_upgrade.UpgradeCommandTest" }
  const ASSERTIONS = [
    { id: "A1", text: "`days_left` counts from the upgrade day to the last day of the billing period, both days included." },
    { id: "A2", text: "A date outside the current billing period is refused." },
    { id: "A3", text: "`upgrade` returns one credit line for the unused days of the old plan and one charge line for the rest of the period on the new plan." },
    { id: "A4", text: "Amounts are whole cents rounded half up: $19.99 for 17 of 30 days is 1133 cents, not 1132." },
    { id: "A5", text: "A downgrade, or a move to the same plan, is refused." },
    { id: "A6", text: "`python3 -m billing upgrade <sub> <plan> --on YYYY-MM-DD` prints both lines and the net due, and exits with an error for a downgrade or a bad date." },
  ]
  const PLAN = {
    f1: { description: "`days_left(start, end, on)` counts the days of a billing period from a date to its last day, and refuses a date outside the period.",
          spec: "Add billing/proration.py with `period_days` and `days_left`. Both ends of the period count. A date before the start or after the end raises ValueError. Tests in a class named DaysLeftTest.",
          assertions: ["A1", "A2"], deps: [] },
    f2: { description: "`upgrade(sub, new_plan, on)` returns a credit line for the unused days of the old plan and a charge line for the remaining days of the new plan, in whole cents rounded half up.",
          spec: "Add `Line`, `prorate` and `upgrade` to billing/proration.py. Do the arithmetic on integers: money must not go through floats. Refuse a downgrade. Tests in a class named UpgradeTest.",
          assertions: ["A2", "A3", "A4", "A5"], deps: ["f1"] },
    f3: { description: "The `upgrade` command prints both lines and the net due, and exits with an error for a downgrade or a bad date.",
          spec: "Add `upgrade <subscription> <plan> --on YYYY-MM-DD` to billing/cli.py. Print each line with its amount, then `Net due today`. Errors go to stderr with exit code 1. Tests in a class named UpgradeCommandTest.",
          assertions: ["A6"], deps: ["f2"] },
  }
  const ID = { f1: "days-left", f2: "upgrade-lines", f3: "upgrade-command" }   // what the page shows for each feature
  const fresh = () => Object.fromEntries(Object.keys(PLAN).map((id) => [id, { status: "pending", tests: undefined, judge: undefined, attempts: 0, commit: "" }]))

  // ---- the timeline: [seconds after Approve, record, effect on the features' state]
  const TL = []
  const at = (s, rec, fx) => TL.push({ s, rec, fx })
  const tools = (cmds) => cmds   // [tool, detail, output] per call
  // a builder's turn: its tool calls (each with its result), then what it says; the handoff and the judge come later
  const build = (f, a, s0, notes) => {
    at(s0, { event: "spawn", feature: f, attempt: a }, (st) => { st[f].status = "building"; st[f].attempts = a })
    at(s0 + 0.2, { event: "worker_start", feature: f, attempt: a, branch: `practorum-work/run-upgrades/${ID[f]}-a${a}`, base: "", sandbox: "sandbox-exec" })
    notes.calls.forEach(([name, detail, out], j) => {
      const id = `${f}-a${a}-${j}`, t = s0 + 2 + j * 1.4
      at(t, { event: "tool_call", id, name, status: "running", detail, feature: f, attempt: a })
      at(t + 0.7, { event: "tool_result", id, ok: true, output: out, feature: f, attempt: a })
    })
    at(s0 + 2 + notes.calls.length * 1.4, { event: "agent_message", feature: f, attempt: a, text: notes.message })
  }
  const judge = (f, a, s, ok, note) => at(s, { event: "judge", feature: f, by: "reviewer", ok, note }, (st) => { if (!ok) st[f].judge = "fail" })
  const handoff = (f, s, verification, tests_added) => at(s, { event: "handoff", feature: f, commitId: "", successState: "built", summary: "", left_undone: [], issues_found: [], verification: [verification], tests_added: [tests_added], skill_feedback: [] },
    (st) => { st[f].status = "validating"; st[f].tests = "pass" })

  at(0.1, { event: "approve" })
  at(0.8, { event: "readiness", ok: true, mode: "warn", checks: [{ name: "tool: git", ok: true, detail: "found" }, { name: "tool: builder agent", ok: true, detail: "found" }, { name: "tool: reviewer agent", ok: true, detail: "found" }, { name: "clean checkout", ok: true, detail: "no uncommitted changes" }, { name: "worktree setup", ok: true, detail: "a fresh worktree is ready" }] })

  // feature 1
  build("f1", 1, 1.5, { calls: tools([
    ["Bash", "cat billing/subscription.py billing/plans.py; ls tests", "from dataclasses import dataclass\nfrom datetime import date\n\n@dataclass\nclass Subscription:\n    id: str\n    plan: str\n    period_start: date\n    period_end: date\n…"],
    ["Write", "billing/proration.py", "created billing/proration.py"],
    ["Write", "tests/test_proration.py", "created tests/test_proration.py"],
    ["Bash", CMD.f1, "....\n----------------------------------------------------------------------\nRan 4 tests in 0.001s\n\nOK"],
  ]), message: "Added `period_days` and `days_left` in billing/proration.py. Both ends of the period count and a date outside it raises ValueError. `python3 -m unittest` passes all 5 tests, including the 4 new DaysLeftTest cases." })
  handoff("f1", 10, "python3 -m unittest: Ran 5 tests, OK", "DaysLeftTest: first day is the whole period, last day counts as one, mid-period, dates outside the period refused")
  at(10.4, { event: "usage", input_tokens: 4, cached_tokens: 48210, output_tokens: 1930, cost_usd: 0.182, context_tokens: 50144, context_window: 1000000 })
  judge("f1", 1, 13, true, "Both ends of the period are counted, the boundary days are tested, and a date outside the period raises ValueError.")
  at(13.2, { event: "check", feature: "f1" }, (st) => { st.f1.judge = "pass" })
  at(13.6, { event: "merged", feature: "f1", commitId: "@1", head: "@1" }, (st) => { st.f1.status = "validated"; st.f1.commit = "@1" })

  // feature 2: the first try rounds down and the second reviewer says so
  build("f2", 1, 14, { calls: tools([
    ["Bash", "sed -n 1,40p billing/proration.py; cat billing/plans.py", "…def days_left(start, end, on): …"],
    ["Edit", "billing/proration.py", "added Line, prorate, upgrade"],
    ["Write", "tests/test_upgrade.py", "created tests/test_upgrade.py"],
    ["Bash", CMD.f2, "....\n----------------------------------------------------------------------\nRan 4 tests in 0.001s\n\nOK"],
  ]), message: "`upgrade` returns a credit line and a charge line, computed as `int(price * days / period)`. All 9 tests pass, 4 of them new." })
  handoff("f2", 22.5, "python3 -m unittest: Ran 9 tests, OK", "UpgradeTest: credit and charge, refused downgrade, refused date")
  judge("f2", 1, 25, false, "`prorate` truncates with int(): $19.99 for 17 of 30 days is 1132.77 cents and must round to 1133, not 1132. The tests only use values that divide evenly, so they pass.")
  at(25.2, { event: "feature_failed", feature: "f2", attempt: 1, reason: "judge rejected it: `prorate` truncates with int(): $19.99 for 17 of 30 days is 1132.77 cents and must round to 1133, not 1132. The tests only use values that divide evenly, so they pass." }, (st) => { st.f2.status = "pending"; st.f2.judge = "fail" })
  build("f2", 2, 26, { calls: tools([
    ["Bash", "git diff HEAD~0; sed -n 1,60p billing/proration.py", "…credit = int(old.price_cents * left / total) …"],
    ["Edit", "billing/proration.py", "prorate now does integer half-up: (price * days * 2 + period) // (period * 2)"],
    ["Edit", "tests/test_upgrade.py", "added test_rounds_half_up (1999, 17, 30 → 1133; 100, 1, 8 → 13)"],
    ["Bash", CMD.f2, "....\n----------------------------------------------------------------------\nRan 5 tests in 0.001s\n\nOK"],
  ]), message: "`prorate` now works on integers and rounds half up, so $19.99 for 17 of 30 days is 1133 cents. Added a test for the cases that do not divide evenly. `python3 -m unittest` passes all 10 tests." })
  handoff("f2", 34, "python3 -m unittest: Ran 10 tests, OK", "UpgradeTest.test_rounds_half_up")
  at(34.4, { event: "usage", input_tokens: 6, cached_tokens: 91244, output_tokens: 3310, cost_usd: 0.341, context_tokens: 95010, context_window: 1000000 })
  judge("f2", 2, 37, true, "Integer half-up arithmetic, one credit line and one charge line, and the rounding case is now tested.")
  at(37.2, { event: "check", feature: "f2" }, (st) => { st.f2.judge = "pass" })
  at(37.6, { event: "merged", feature: "f2", commitId: "@2", head: "@2" }, (st) => { st.f2.status = "validated"; st.f2.commit = "@2" })

  // feature 3
  build("f3", 1, 38, { calls: tools([
    ["Bash", "cat billing/cli.py", "def main(argv): …"],
    ["Edit", "billing/cli.py", "added the upgrade command and money()"],
    ["Write", "tests/test_cli_upgrade.py", "created tests/test_cli_upgrade.py"],
    ["Bash", "python3 -m billing upgrade sub_1 pro --on 2026-12-14", "Unused time on Basic      -$11.33\nRemaining time on Pro     +$28.33\nNet due today             +$17.00"],
    ["Bash", CMD.f3, "...\n----------------------------------------------------------------------\nRan 3 tests in 0.001s\n\nOK"],
  ]), message: "Added `upgrade <subscription> <plan> --on YYYY-MM-DD`. It prints both lines and the net due, and a downgrade or a bad date exits with code 1 and a message on stderr. `python3 -m unittest` passes all 13 tests." })
  handoff("f3", 48, "python3 -m unittest: Ran 13 tests, OK", "UpgradeCommandTest: both lines and net, refused downgrade, refused date")
  judge("f3", 1, 50, true, "The command prints the credit, the charge and the net, and both error cases exit 1 with a message on stderr.")
  at(50.2, { event: "check", feature: "f3" }, (st) => { st.f3.judge = "pass" })
  at(50.6, { event: "merged", feature: "f3", commitId: "@3", head: "@3" }, (st) => { st.f3.status = "validated"; st.f3.commit = "@3" })
  at(52.5, { event: "milestone_check", milestone: "", ok: true, detail: "passed", logs: { "full-suite": SPACE + "/evidence/check-all/full-suite.log" } })
  at(53, { event: "run_done", notes: [] })
  const END = 53
  TL.sort((a, b) => a.s - b.s)

  // base records: what the plan page already has
  const baseLog = () => [
    { ts: ts(-45), event: "plan_start", brief: BRIEF },
    { ts: ts(-16), event: "usage", input_tokens: 4, cached_tokens: 69282, output_tokens: 2880, cost_usd: 0.32, context_tokens: 73484, context_window: 1000000 },
    { ts: ts(-15), event: "plan_done", features: Object.keys(PLAN) },
    { ts: ts(-15), event: "plan_ready", commands: [...Object.values(CMD), "python3 -m unittest"] },
  ]
  const state = () => {
    const elapsed = approvedAt ? ((Date.now() - approvedAt) / 1000) * SPEED : -1
    const st = fresh(), log = baseLog(), heads = {}
    let prev = 0
    for (const e of TL) {
      if (e.s > elapsed) break
      const rec = { ts: ts(e.s / SPEED, approvedAt), ...e.rec }
      if (rec.feature) rec.feature = ID[rec.feature]
      if (rec.event === "check") { e.fx && e.fx(st); continue }   // a check turning green is not a record
      if (rec.event === "worker_start") rec.base = sha(prev)
      for (const k of ["commitId", "head"]) if (rec[k] && rec[k][0] === "@") { rec[k] = sha(+rec[k].slice(1)); if (k === "head") prev = +e.rec.head.slice(1) }
      if (rec.event === "handoff") rec.commitId = sha(prev + 1)
      log.push(rec); e.fx && e.fx(st)
    }
    const done = elapsed >= END
    return { st, log, elapsed, status: !approvedAt ? "awaiting" : done ? "done" : "running" }
  }
  const features = (st, status) => Object.keys(PLAN).map((id) => {
    const p = PLAN[id], s = st[id], over = s.status === "validated"
    const cs = (v) => (v === "fail" ? "fail" : v)
    return { id: ID[id], description: p.description, spec: { instructions: p.spec }, deps: p.deps.map((d) => ID[d]), milestone: "", status: s.status, attempts: s.attempts || undefined, commit_id: s.commit && sha(+s.commit.slice(1)),
      checks: [
        { id: `${ID[id]}-tests`, kind: "tests_pass", params: { command: CMD[id] }, status: cs(s.tests), assertions: p.assertions, log: over ? `${SPACE}/evidence/${ID[id]}/${ID[id]}-tests.log` : "" },
        { id: `${ID[id]}-judge`, kind: "judge", params: { by: "reviewer" }, status: cs(s.judge), assertions: [], log: "" },
      ] }
  })
  const tree = { sessions: { orch: { role: "orchestrator", parent: null, title: "planner", children: ["s-f1", "s-f2a", "s-f2b", "s-f3"] },
    "s-f1": { role: "worker", parent: "orch", title: "days-left", children: [] }, "s-f2a": { role: "worker", parent: "orch", title: "upgrade-lines", children: [] },
    "s-f2b": { role: "worker", parent: "orch", title: "upgrade-lines (retry)", children: [] }, "s-f3": { role: "worker", parent: "orch", title: "upgrade-command", children: [] } } }
  const GEN = 7
  const readRun = (args) => {
    const { st, log, status } = state()
    const data = { space: SPACE, title: "Add mid-cycle plan upgrades with proration", status, error: "", brief: BRIEF, tree, notes: "", budgetUsd: null,
      assertions: ASSERTIONS, assumptions: ["Amounts are whole cents; there is no tax or currency conversion.", "A billing period is the dates between `period_start` and `period_end`, both counted."], clarifications: [],
      limits: { max_parallel: 3, max_attempts: 3, budget_steps: 50, budget_seconds: 1800, used_steps: log.filter((r) => r.event === "spawn").length + 1 },
      features: features(st, status) }
    // like the core: a copy from this log generation gets only the records it has not seen
    return args && args.logGen === GEN && args.logFrom <= log.length ? { ...data, log: log.slice(args.logFrom), logFrom: args.logFrom, logGen: GEN } : { ...data, log, logFrom: 0, logGen: GEN }
  }
  const evidence = (p) => /full-suite/.test(p) ? "........\n----------------------------------------------------------------------\nRan 13 tests in 0.004s\n\nOK\n"
    : /days-left/.test(p) ? "....\n----------------------------------------------------------------------\nRan 4 tests in 0.001s\n\nOK\n" : "....\n----------------------------------------------------------------------\nRan 5 tests in 0.001s\n\nOK\n"
  const rangeDiff = (from, to) => {
    const i = D.commits.findIndex((c) => c.sha === from), j = D.commits.findIndex((c) => c.sha === to)
    return i >= 0 && j > i ? D.diffs[`${i}-${j}`] : ""
  }

  window.__TAURI__ = {
    opener: { openUrl: async () => {} }, dialog: { open: async () => null },
    event: { listen: async () => () => {} },
    notification: { isPermissionGranted: async () => false, requestPermission: async () => "denied", sendNotification: () => {} },
    core: { invoke: async (cmd, args = {}) => {
      D = D || await ready
      switch (cmd) {
        case "list_projects": return [{ name: NAME, repo: REPO }]
        case "list_runs": { const { st, status } = state(); return [{ space: SPACE, status, features: 3, done: Object.values(st).filter((s) => s.status === "validated").length,
          modified: Math.floor(Date.now() / 1000) - 60, title: "Add mid-cycle plan upgrades with proration" }] }
        case "read_run": return readRun(args)
        case "approve_run": if (!approvedAt) approvedAt = Date.now(); return null
        case "git_diff": return { diff: rangeDiff(args.from, args.to), truncated: false }
        case "git_commits": return D.commits.slice(1).reverse().map((c, i, l) => ({ sha: c.sha, parent: D.commits[D.commits.indexOf(c) - 1].sha, subject: c.subject, when: "today" }))
        case "git_merge_base": return { branch: "origin/main", base: sha(0) }
        case "git_changed_count": return 0
        case "read_file": return /evidence/.test(args.path || "") ? evidence(args.path) : (D.files[args.path] ?? "")
        case "list_files": return Object.keys(D.files)
        case "file_stamp": return "s1"
        case "read_evidence_image": return null
        case "list_chats": case "list_inbox": case "list_automations": case "list_tracks": case "list_sessions": case "list_agents": case "list_commands":
        case "list_permission_rules": case "list_secrets": case "codex_models": case "automation_history": case "pr_list": case "pr_checks_list": case "pr_stack": return []
        case "list_trusted_folders": return { [REPO]: true }
        case "get_organize": case "set_organize": return { pinned: [], archived: [], sections: [], views: [], snoozed: {} }
        case "list_skills": return { skills: [], plugins: [] }
        case "read_providers": return { providers: [] }
        case "read_permissions": return { allow: [], ask: [], block: [] }
        case "read_worktree_profiles": return { profiles: [{ name: "Default", copy: [], setup: "" }], default: "Default", keep: 20 }
        case "read_services": return []
        case "list_worktrees": return { worktrees: [], branches: [], keep: 20 }
        case "run_unmerged": return []
        default: (window.__unknown = window.__unknown || new Set()).add(cmd); return null
      }
    } },
  }
  localStorage.setItem("practorum.settings", JSON.stringify({ theme: "dark" }))
  window.__practorumDemo = { restart: () => { approvedAt = 0 } }
})()
