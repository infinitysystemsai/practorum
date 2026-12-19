// Wave 4 checks: the default export gets the helpers of ui-check.mjs and returns this wave's checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for this wave's new commands.
export const stub = `
    case "set_engine_home": if (__cfg.engineRefuse && args.home && args.home !== (__cfg.engineHome || "")) throw "the engine location was not changed: the user did not agree";
      __cfg.engineHome = args.home; return null;
    case "get_engine_home": return __cfg.engineHome || "";
    case "track_defaults": return __cfg.wsDefaults || {};
    case "set_track_defaults": __cfg.wsDefaults = { ...(__cfg.wsDefaults || {}), ...args.patch }; return __cfg.wsDefaults;
    case "read_track_plan": return "# Plan for " + args.task + "\\n\\n1. Writer\\n2. Button";
    case "track_from_chat": { if (__cfg.wsRefuse) { const e = __cfg.wsRefuse; __cfg.wsRefuse = ""; throw e; }
      const w = { id: "c9", name: args.name, goal: args.goal, repo: "/demo", engine: "claude-code", chat: args.chat, approve_plan: true, max_parallel: 2, max_per_day: 6, created: 9 };
      __cfg.tracks = [...(__cfg.tracks || []), w]; return w; }
    case "track_from_run": { if (__cfg.wsRunRefuse) throw __cfg.wsRunRefuse; const w = { id: "r9", name: "Add CSV export", goal: "Add CSV export", repo: "/demo", engine: args.engine, chat: "c1", approve_plan: true,
      max_parallel: 2, max_per_day: 6, created: 9 }; __cfg.tracks = [...(__cfg.tracks || []), w]; return w; }
    case "list_track_tasks": return __cfg.allTasks || [];
    case "keep_awake": return !__cfg.awakeOff;
    case "chat_compact": return __cfg.chatCompact || {};
    case "run_read_at": return __cfg.runReadAt ?? null;
    case "rename_track_work": __cfg.wsWork = (__cfg.wsWork || []).map((w) => (w.id === args.work ? { ...w, title: args.title } : w)); return null;
    case "list_track_files": return { dir: "/state/tracks/w1/files", files: (__cfg.wsShared || []).map((name) => ({ name, size: 7, at: 1797000000 })) };
    case "upload_track_files": { const names = args.paths.map((p) => p.split("/").pop()); __cfg.wsShared = [...(__cfg.wsShared || []), ...names]; return names; }
    case "list_doc_comments": return JSON.parse(JSON.stringify((__cfg.docThreads || {})[args.doc] || []));
    case "add_doc_comment": { const all = (__cfg.docThreads = __cfg.docThreads || {}), l = (all[args.doc] = all[args.doc] || []);
      let th = l.find((x) => x.id === args.thread); if (!th) l.push(th = { id: args.thread, events: [] });
      const e = { ...args.event, at: 1797000000 + l.length + th.events.length }; th.events.push(e); return e; }
    case "set_chat_compact": __cfg.chatCompact = { ...(__cfg.chatCompact || {}), [args.engine]: args.tokens }; return __cfg.chatCompact;
    case "open_track_logbook": { const l = { id: "L" + (((__cfg.wsRead || {}).logbooks || []).length + 1), title: args.topic, about: "", kind: args.kind || "logbook", state: "open", estimate: 0, tasks: [],
      history: [{ at: 1797000900, text: "Opened by the user" }], updated: 1797000900 }; __cfg.wsRead = { ...(__cfg.wsRead || {}), logbooks: [...((__cfg.wsRead || {}).logbooks || []), l] }; return l; }`;

// select the text of the first element matching sel inside root, then tell the pane (mouseup)
const pickText = (root, sel) => `{ const el = __q("${root} ${sel}"); const r = document.createRange(); r.selectNodeContents(el); getSelection().removeAllRanges(); getSelection().addRange(r);
  el.dispatchEvent(new MouseEvent("mouseup", { bubbles: true })); }`;
const toWs = (tab) => `__q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('[data-tab="${tab}"]')); __q('[data-tab="${tab}"]').click();`;

const LOGBOOKS = [
  { id: "L1", title: "Export", about: "CSV and JSON export", kind: "logbook", state: "open", estimate: 40, tasks: ["t1"], updated: 1797000500,
    history: [{ at: 1797000000, text: "Opened" }, { at: 1797000500, text: "Picked the streaming writer", estimate: 40 }] },
  { id: "L2", title: "Docs", about: "", kind: "logbook", state: "done", estimate: 100, tasks: [], updated: 1797000100,
    history: [{ at: 1797000000, text: "Opened" }, { at: 1797000100, text: "Published the guide", state: "done" }] },
];
const INSIGHTS = { version: 1, at: 1797000000, blocks: [
  { kind: "number", title: "Open bugs", value: 12, unit: "bugs", note: "down from 20" },
  { kind: "flow", title: "Pipeline", steps: [{ label: "Triage", value: 4 }, { label: "Fix", value: 2 }] },
  { kind: "bars", title: "Failures by suite", bars: [{ label: "api", value: 3 }, { label: "ui", value: 1 }] },
  { kind: "list", title: "Next", items: ["Fix the CSV test", "Bump the parser"] },
  { kind: "text", title: "Summary", text: "CI is green two days in a row." }] };
// Signals 1 (todo, nothing started), Triage 1 (waiting), Build 1 (running), Validate 1 (awaiting), Deploy 1 (done with a PR)
const STAGED = [{ id: "t1", title: "New", state: "todo", work: [] }, { id: "t2", title: "Asked", state: "waiting", work: [] },
  { id: "t3", title: "Building", state: "in_progress", work: [{ kind: "run", id: "/demo/.practorum/run-b", title: "b", status: "running" }] },
  { id: "t4", title: "Checking", state: "in_progress", work: [{ kind: "run", id: "/demo/.practorum/run-c", title: "c", status: "awaiting" }] },
  { id: "t5", title: "Shipped", state: "done", work: [{ kind: "run", id: "/demo/.practorum/run-d", title: "d", status: "done", pr: "https://github.com/o/r/pull/9" }] },
  { id: "t6", title: "Dropped", state: "canceled", work: [] }];
const EXP = (name, value, cost, kept, at) => ({ at, name, metric: "req/s", baseline: 100, value, delta: value - 100, direction: "up",
  beats_noise: value - 100 > 5, beats_goal: value >= 110, kept, noise: 5, goal: 110, limit: 150, cost_usd: cost });
const EXPERIMENTS = [EXP("cache", 112, 0.4, true, 1), EXP("pool", 104, 0.2, true, 2), EXP("batch", 120, 0.9, true, 3), EXP("gzip", 98, 0.1, false, 4),
  EXP("http2", 115, 0.6, true, 5), EXP("arena", 101, 0.3, false, 6), EXP("simd", 125, 1.2, true, 7)];
const WS = (h, extra = {}) => ({ ...h.WS_CFG, wsRead: { logbooks: LOGBOOKS }, ...extra });

export default (h) => [
  { name: "wave 4: the Log tab lists the logbooks and opens one's history", cfg: WS(h), body: `
    ${toWs("ws-logbook")} const rows = await __until(() => document.querySelectorAll(".ws-logbook").length === 2 && document.querySelectorAll(".ws-logbook"));
    const docs = [...rows].find((r) => r.textContent.includes("Docs")); docs.click();
    const hist = await __until(() => (__q(".ws-logbook-detail") || {}).textContent?.includes("Published the guide"));
    const entries = document.querySelectorAll(".ws-logbook-detail .ws-logbook-entry").length;
    return { ok: !!rows && hist && entries === 2, detail: JSON.stringify({ rows: rows && rows.length, hist, entries }) };` },
  { name: "wave 4: a track's settings set when the lead agent is woken: on or off, a day, quiet minutes, check-in", cfg: h.WS_CFG, body: `
    ${toWs("ws-settings")} const sw = await __until(() => __q("#ws-wake"));
    sw.click(); const off = await __until(() => __calls.some((x) => x.cmd === "update_track" && x.args.patch.wake === false));
    const blur = (el, v) => { __set(el, v); el.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); };
    blur(__q("#ws-wake-day"), "4"); blur(__q("#ws-wake-quiet"), "30"); blur(__q("#ws-checkin"), "24");
    const saved = await __until(() => ["wake_per_day", "wake_quiet_min", "checkin_hours"].every((k) => __calls.some((x) => x.cmd === "update_track" && x.args.patch[k] === ({ wake_per_day: 4, wake_quiet_min: 30, checkin_hours: 24 })[k])));
    return { ok: off && saved, detail: JSON.stringify(__calls.filter((x) => x.cmd === "update_track").map((x) => x.args.patch)) };` },
  { name: "wave 4: a task shows Task n and the runs and chats started for it, with their status, and opens one", cfg: WS(h, {
      wsTasks: [{ id: "t1", title: "Export CSV", state: "in_progress", work: [{ kind: "run", id: "/demo/.practorum/run-a", title: "Add export", status: "awaiting" },
                                                                          { kind: "chat", id: "c2", title: "Why is CI red?", status: "idle" }] },
                { id: "t2", title: "Docs", state: "todo", work: [] }] }), body: `
    ${toWs("ws-tasks")} const row = await __until(() => __q('.ws-task[data-id="t1"]'));
    const label = row.textContent.includes("Task 1"), linked = row.querySelectorAll(".ws-task-work").length, badge = !!row.querySelector('.ws-task-work[data-kind="run"]')?.textContent.includes("needs approval");
    row.querySelector('.ws-task-work[data-kind="chat"] .ws-open').click();
    const opened = await __until(() => __q('.mtab[data-mode="chat"]').getAttribute("aria-pressed") === "true");
    return { ok: label && linked === 2 && badge && opened, detail: JSON.stringify({ label, linked, badge, opened }) };` },
  { name: "wave 4: what the lead agent tells the user is an Inbox item that opens its track, and the newest shows in the track's header", cfg: WS(h, {
      inbox: [{ id: "wsmsg:w1:1797000000500", kind: "track_message", project: "demo", title: "Ship export: The run failed.", text: "The run failed.\\nI started a fix.",
                time: 1797000000, seen: false, track: "w1" }],
      wsRead: { logbooks: LOGBOOKS, messages: [{ at: 1797000000.5, text: "The run failed.\\nI started a fix." }] } }), body: `
    __q('.mtab[data-mode="inbox"]').click(); const row = await __until(() => __q('.inbox-item[data-kind="track_message"]'));
    const said = row && row.textContent.includes("I started a fix");
    row.querySelector(".inbox-open").click();
    const opened = await __until(() => (__q("#ws-title") || {}).textContent === "Ship export");
    const head = await __until(() => (__q("#ws-said") || {}).textContent?.includes("I started a fix"));
    return { ok: !!row && said && opened && head, detail: JSON.stringify({ row: !!row, said, opened, head, text: row && row.textContent }) };` },
  { name: "wave 4: /log <topic> in a lead agent chat opens a logbook and asks the lead agent to fill it in; a plain chat has no /log", cfg: { chatTrack: "w1" }, body: `
    ${h.toChat} __set(__q("#chat-input"), "/"); const listed = await __until(() => __q('#slash-menu [data-cmd="log"]'));
    __key(document.activeElement, "Escape"); await __until(() => !__q("#slash-menu"));
    ${h.say("/log Export")} const opened = await __until(() => __calls.some((x) => x.cmd === "open_track_logbook" && x.args.ws === "w1" && x.args.topic === "Export"));
    const sent = await __until(() => __calls.some((x) => x.cmd === "send_chat" && x.args.message.includes("L1") && x.args.message.includes("Export")));
    return { ok: !!listed && opened && sent, detail: JSON.stringify({ listed: !!listed, opened, sent, calls: __calls.filter((x) => x.cmd === "send_chat").map((x) => x.args.message) }) };` },
  { name: "wave 4: a plain chat offers no /log or /deliver", cfg: {}, body: `
    ${h.toChat} __set(__q("#chat-input"), "/"); await __until(() => __q("#slash-menu [data-cmd]"));
    const cmds = [...document.querySelectorAll("#slash-menu [data-cmd]")].map((x) => x.dataset.cmd);
    return { ok: cmds.length > 5 && !cmds.includes("log") && !cmds.includes("deliver"), detail: JSON.stringify(cmds) };` },
  { name: "wave 4: after /log in the track's thread the Log tab opens by itself on the new logbook", cfg: WS(h, { chatTrack: "w1" }), body: `
    __q('.mtab[data-mode="tracks"]').click(); const box = await __until(() => __q("#tracks textarea"));
    __set(box, "/log Export"); await __sleep(20); __key(box, "Enter");
    const tab = await __until(() => __q('[data-tab="ws-logbook"]').getAttribute("aria-selected") === "true", 5000);
    const picked = await __until(() => (__q('.ws-logbook[aria-pressed="true"]') || {}).textContent?.includes("Export"));
    return { ok: tab && picked, detail: JSON.stringify({ tab, picked, calls: __calls.filter((x) => x.cmd === "open_track_logbook").length }) };` },
  { name: "wave 4: the logbook list puts the latest activity first with an estimate meter; Task n and L-n links and document chips open their target", cfg: WS(h, {
      wsTasks: [{ id: "t1", title: "Export CSV", state: "in_progress" }, { id: "t2", title: "Docs", state: "todo" }],
      wsRead: { logbooks: [{ ...LOGBOOKS[0], docs: ["docs/export.md"], history: [...LOGBOOKS[0].history, { at: 1797000600, text: "Blocked on Task 2, see L2" }] },
                          { ...LOGBOOKS[1], updated: 1797000900 }] } }), body: `
    ${toWs("ws-logbook")} const rows = await __until(() => document.querySelectorAll(".ws-logbook").length === 2 && [...document.querySelectorAll(".ws-logbook")]);
    const order = rows.map((r) => r.dataset.id).join(), meter = rows.find((r) => r.dataset.id === "L1").querySelector(".ws-logbook-meter");
    const at = meter && meter.getAttribute("aria-valuenow");
    rows.find((r) => r.dataset.id === "L1").click(); const chip = await __until(() => __q('.ws-logbook-detail .ws-doc[data-path="docs/export.md"]'));
    chip.click(); const preview = await __until(() => __calls.some((x) => x.cmd === "read_file" && x.args.path === "docs/export.md" && x.args.root === "/demo"));
    const l2 = await __until(() => __q('.ws-logbook-detail .ws-link[data-to="L2"]')); l2.click();
    const toL2 = await __until(() => (__q('.ws-logbook[aria-pressed="true"]') || {}).dataset?.id === "L2");
    __q('.ws-logbook[data-id="L1"]').click(); const link = await __until(() => __q('.ws-logbook-detail .ws-link[data-to="Task 2"]')); link.click();
    const tasks = await __until(() => __q('[data-tab="ws-tasks"]').getAttribute("aria-selected") === "true" && __q('.ws-task[data-id="t2"][data-highlight="true"]'));
    return { ok: order === "L2,L1" && at === "40" && !!chip && preview && toL2 && !!tasks, detail: JSON.stringify({ order, at, chip: !!chip, preview, toL2, tasks: !!tasks }) };` },
  { name: "wave 4: a review the lead agent asks for starts read-only on the reviewer engine from Settings", cfg: { projects: [{ name: "demo", repo: "/demo", defaults: {} }],
      settings: { engine: "claude-code", validator: "codex" },
      wsRequests: [{ ws: "w1", id: "r-000000000031", tool: "start_chat", text: "Review the goal", title: "Review of L1", repo: "/demo", name: "W", approvePlan: true, review: "L1" }] }, body: `
    const sent = await __until(() => __calls.find((x) => x.cmd === "send_chat"), 5000);
    const made = __calls.find((x) => x.cmd === "new_chat");
    const ans = await __until(() => __calls.find((x) => x.cmd === "answer_track_request"));
    return { ok: !!sent && sent.args.autonomy === "off" && sent.args.engine === "codex" && made.args.engine === "codex" && ans.args.result.ok === true,
             detail: JSON.stringify({ sent: sent && sent.args, made: made && made.args }) };` },
  { name: "wave 4: /deliver in a lead agent chat opens a goal logbook and asks the lead agent to agree the outcome first", cfg: { chatTrack: "w1" }, body: `
    ${h.toChat} __set(__q("#chat-input"), "/"); const listed = await __until(() => __q('#slash-menu [data-cmd="deliver"]'));
    __key(document.activeElement, "Escape"); await __until(() => !__q("#slash-menu"));
    ${h.say("/deliver CSV export")} const opened = await __until(() => __calls.some((x) => x.cmd === "open_track_logbook" && x.args.kind === "goal" && x.args.topic === "CSV export"));
    const sent = await __until(() => __calls.some((x) => x.cmd === "send_chat" && x.args.message.includes("L1") && x.args.message.includes("validat")));
    return { ok: !!listed && opened && sent, detail: JSON.stringify({ listed: !!listed, opened, sent, msgs: __calls.filter((x) => x.cmd === "send_chat").map((x) => x.args.message) }) };` },
  { name: "wave 4: a goal shows its outcome, plan, validation and evidence, and the reviewer's verdict in its history", cfg: WS(h, { wsRead: { logbooks: [{ id: "L1", title: "Ship CSV", kind: "goal", state: "open", estimate: 80,
      outcome: "Users export any table as CSV", plan: "Two runs", validation: "An e2e test downloads a CSV", evidence: ["/demo/.practorum/run-a"], tasks: [], updated: 1797000500,
      history: [{ at: 1797000000, text: "Opened" }, { at: 1797000500, text: "Review verdict: VERDICT: delivered", review: "c2" }] }] } }), body: `
    ${toWs("ws-logbook")} const d = await __until(() => __q(".ws-logbook-detail .ws-goal"));
    const text = d ? d.textContent : "", badge = (__q('.ws-logbook[data-id="L1"]') || {}).textContent?.includes("Goal");
    const ev = d && d.querySelector('.ws-evidence[data-id="/demo/.practorum/run-a"]');
    const verdict = (__q(".ws-logbook-detail") || {}).textContent?.includes("VERDICT: delivered");
    return { ok: text.includes("Users export any table as CSV") && text.includes("An e2e test downloads") && !!ev && badge && verdict, detail: JSON.stringify({ text, badge, ev: !!ev, verdict }) };` },
  { name: "wave 4: the Tasks tab has a board, a filter and its own keys (⌘B board, F filter, ⇧F clear), axe clean in both themes", cfg: WS(h, { ...h.AXE_CFG, ...h.WS_CFG, axe: true, wsRead: { logbooks: LOGBOOKS },
      wsTasks: [{ id: "t1", title: "Export CSV", state: "in_progress" }, { id: "t2", title: "Write docs", state: "todo", detail: "after the export" },
                { id: "t3", title: "Review the plan", state: "waiting" }, { id: "t4", title: "Ship", state: "done" }] }), body: h.axeScan + `
    ${toWs("ws-tasks")} const pane = await __until(() => __q("#ws-tasks-pane"));
    const shift = (el, key) => el.dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey: true, bubbles: true, cancelable: true }));
    __key(pane, "b", true); const board = await __until(() => __q(".ws-board") && document.querySelectorAll(".ws-board .ws-column").length === 5);
    const sidebar = !__q("#sidebar[data-collapsed]");
    __key(pane, "f"); const focused = await __until(() => document.activeElement === __q("#ws-task-filter"));
    __set(__q("#ws-task-filter"), "export"); const only = await __until(() => [...document.querySelectorAll(".ws-task")].map((x) => x.dataset.id).join() === "t1,t2");
    shift(pane, "F"); const all = await __until(() => document.querySelectorAll(".ws-task").length === 4 && __q("#ws-task-filter").value === "");
    const kept = localStorage.getItem("practorum.wsTaskView") === "board";
    for (const theme of ["light", "dark"]) {
      localStorage.setItem("practorum.settings", JSON.stringify({ ...JSON.parse(localStorage.getItem("practorum.settings") || "{}"), theme }));
      dispatchEvent(new StorageEvent("storage", { key: "practorum.settings" })); await __until(() => document.documentElement.classList.contains("dark") === (theme === "dark"));
      await scan(theme + ": tasks board");
    }
    if (!(board && sidebar && focused && only && all && kept)) return { ok: false, detail: JSON.stringify({ board, sidebar, focused, only, all, kept }) };
    ` + h.axeResult },
  { name: "wave 4: All tasks lists every track's tasks by track or by state, filters by agent, and opens a task in its track", cfg: WS(h, {
      tracks: [...h.WS_CFG.tracks, { ...h.WS_CFG.tracks[0], id: "w2", name: "Docs site" }],
      allTasks: [{ ws: "w1", name: "Ship export", id: "t1", title: "Export CSV", state: "in_progress", agent: "/demo/.practorum/run-a", work: [{ kind: "run", id: "/demo/.practorum/run-a", title: "Add export", status: "running" }] },
                 { ws: "w1", name: "Ship export", id: "t2", title: "Write docs", state: "todo", agent: "unassigned", work: [] },
                 { ws: "w2", name: "Docs site", id: "t1", title: "New theme", state: "todo", agent: "unassigned", work: [] }] }), body: `
    __q('.mtab[data-mode="tracks"]').click(); const btn = await __until(() => __q("#ws-all-tasks")); btn.click();
    const byWs = await __until(() => document.querySelectorAll(".ws-all-task").length === 3 && [...document.querySelectorAll("#ws-all section")].map((x) => x.getAttribute("aria-label")).join());
    __q('#ws-all [data-group="state"]').click();
    const byState = await __until(() => [...document.querySelectorAll("#ws-all section")].map((x) => x.getAttribute("aria-label")).join() === "In progress,To do");
    __q("#ws-all-agent").click(); ${h.option("Unassigned")}
    const unassigned = await __until(() => [...document.querySelectorAll(".ws-all-task")].map((x) => x.dataset.key).join() === "w1:t2,w2:t1");
    __q('.ws-all-task[data-key="w2:t1"] .ws-all-open').click();
    const opened = await __until(() => (__q("#ws-title") || {}).textContent === "Docs site" && __q('[data-tab="ws-tasks"]').getAttribute("aria-selected") === "true");
    return { ok: byWs === "Ship export,Docs site" && byState && unassigned && opened, detail: JSON.stringify({ byWs, byState, unassigned, opened }) };` },
  { name: "wave 4: a track's budget shows a banner at 80% and past it, its settings hold the cap and the models, and work it starts uses them", cfg: WS(h, {
      tracks: [{ ...h.WS_CFG.tracks[0], budget_usd: 10 }], wsRead: { logbooks: LOGBOOKS, spent: 8.4 },
      wsRequests: [{ ws: "w1", id: "r-000000000041", tool: "start_run", text: "Add it", title: "Add it", repo: "/demo", name: "W", approvePlan: true, models: { build_model: "opus", plan_effort: "high" } }] }), body: `
    const run = await __until(() => __calls.find((x) => x.cmd === "start_run"), 5000);
    __q('.mtab[data-mode="tracks"]').click(); const near = await __until(() => (__q("#ws-budget-near") || {}).textContent?.includes("8.40"));
    __cfg.wsRead.spent = 10.5; const over = await __until(() => __q("#ws-budget-over") && !__q("#ws-budget-near"), 5000);
    __q('[data-tab="ws-settings"]').click(); const cap = await __until(() => __q("#ws-budget"));
    __set(cap, "25"); cap.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    __set(__q("#ws-build-model"), "sonnet"); __q("#ws-build-model").dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const saved = await __until(() => __calls.some((x) => x.cmd === "update_track" && x.args.patch.budget_usd === 25) && __calls.some((x) => x.cmd === "update_track" && x.args.patch.build_model === "sonnet"));
    return { ok: !!run && run.args.model === "opus" && run.args.planEffort === "high" && near && !!over && saved, detail: JSON.stringify({ run: run && run.args, near, over: !!over, saved }) };` },
  { name: "wave 4: a run's notes show the checks its builders ran, the tests they added and their feedback on the skill", cfg: { runStatus: "done",
      logTail: [{ event: "run_done", notes: [{ feature: "f1", kind: "verification", text: "npm test: 12 passed" }, { feature: "f1", kind: "tests_added", text: "export.test.ts" },
                                             { feature: "f1", kind: "skill_feedback", text: "the skill names an old API" }] }] }, body: `
    ${h.runA} await __until(() => __q("#run-notes"));
    const got = ["verification", "tests_added", "skill_feedback"].map((k) => (__q("#run-notes ." + k + " .note") || {}).textContent || "");
    return { ok: got[0].includes("12 passed") && got[1].includes("export.test.ts") && got[2].includes("old API"), detail: JSON.stringify(got) };` },
  { name: "wave 4: Settings can stop agents keeping the Mac awake", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); const sw = await __until(() => __q("#set-keep-awake"));
    sw.click();   // on by default: the first click turns it off
    const off = await __until(() => __calls.some((x) => x.cmd === "set_keep_awake" && x.args.on === false));
    return { ok: off, detail: JSON.stringify({ off, calls: __calls.filter((x) => x.cmd === "set_keep_awake") }) };` },
  { name: "wave 4: a start queued past the at-once limit shows in the Agents tab until it starts", cfg: WS(h, { wsRead: { logbooks: LOGBOOKS,
      queued: [{ ws: "w1", id: "r-0000000000b1", tool: "start_run", text: "Add CSV", title: "CSV export", task: "t2" }] } }), body: `
    ${toWs("ws-agents")} const q = await __until(() => __q(".ws-queued"));
    const text = q && q.textContent, tab = __q('[data-tab="ws-agents"]').textContent;
    return { ok: !!q && text.includes("CSV export") && text.includes("Task 2") && tab.includes("3"), detail: JSON.stringify({ text, tab }) };` },
  { name: "wave 4: the Keep CI green template makes the track and its weekday cron automation together; switched off, only the track", cfg: h.WS_CFG, body: `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q("#ws-add")); __q("#ws-add").click();
    await __until(() => __q('#ws-new [data-template="ci"]')); __q('#ws-new [data-template="ci"]').click();
    const sw = await __until(() => __q("#ws-auto")); const on = !!sw && __sw("#ws-auto") === "true";
    __q("#ws-create").click();
    const a = await __until(() => __calls.find((x) => x.cmd === "create_automation"));
    const w = __calls.find((x) => x.cmd === "create_track");
    const good = !!a && a.args.kind === "cron" && a.args.at === "09:00" && a.args.days.join() === "mon,tue,wed,thu,fri" && a.args.extra.track === "e2"
      && /^[a-z0-9][a-z0-9._-]*$/.test(a.args.name) && a.args.repo === "/demo" && a.args.brief.length > 20 && w.args.template === "ci";
    await __until(() => !__q("#ws-new")); __q("#ws-add").click(); await __until(() => __q('#ws-new [data-template="ci"]')); __q('#ws-new [data-template="ci"]').click();
    await __until(() => __q("#ws-auto")); __q("#ws-auto").click(); await __until(() => __sw("#ws-auto") === "false");
    __q("#ws-create").click(); await __until(() => __count("create_track") === 2); await __sleep(100);
    return { ok: !!sw && on && good && __count("create_automation") === 1, detail: JSON.stringify({ on, a: a && a.args, n: __count("create_automation") }) };` },
  { name: "wave 4: Settings › Chats sets the context size at which each engine's chats are compacted, and shows the saved one", cfg: { chatCompact: { codex: 90000 } }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="chats"]').click();
    const box = await __until(() => __q("#chat-claude-code-compact")); const shown = await __until(() => __q("#chat-codex-compact").value === "90");
    __set(box, "150"); box.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const saved = await __until(() => __calls.some((x) => x.cmd === "set_chat_compact" && x.args.engine === "claude-code" && x.args.tokens === 150000));
    const off = __q("#chat-codex-compact"); __set(off, ""); off.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const cleared = await __until(() => __calls.some((x) => x.cmd === "set_chat_compact" && x.args.engine === "codex" && x.args.tokens === 0));
    return { ok: !!box && shown && saved && cleared, detail: JSON.stringify({ shown, saved, cleared, calls: __calls.filter((x) => x.cmd === "set_chat_compact").map((x) => x.args) }) };` },
  { name: "wave 4: a spec folder set in Settings › Chats is where Save as file writes the spec", cfg: { chatCwd: "/demo", chatTail: h.SPEC_MD, settings: { specDir: "notes/specs" } }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="chats"]').click();
    const box = await __until(() => __q("#set-spec-dir")); const shown = box && box.value === "notes/specs";
    ${h.toChat} await __until(() => __q("#spec-review")); __q("#spec-review").click(); await __until(() => __q("#spec-save"));
    const hint = __q("#spec-path").placeholder; __q("#spec-save").click(); await __until(() => __count("write_file") === 1);
    const w = __calls.find((x) => x.cmd === "write_file").args;
    return { ok: shown && hint === "notes/specs/plan.md" && w.path === "notes/specs/plan.md" && w.root === "/demo", detail: JSON.stringify({ shown, hint, w }) };` },
  { name: "wave 4: the Insights tab draws each block kind the lead agent published and the stage strip from the tasks, axe clean in both themes", cfg: WS(h, { ...h.AXE_CFG, ...h.WS_CFG, axe: true,
      wsTasks: STAGED, wsRead: { logbooks: LOGBOOKS, insights: INSIGHTS } }), body: h.axeScan + `
    ${toWs("ws-insights")} const pane = await __until(() => __q(".ws-insights"));
    const kinds = [...document.querySelectorAll(".ws-insights [data-block]")].map((b) => b.dataset.block).join();
    const stages = [...document.querySelectorAll(".ws-stage")].map((s) => s.dataset.stage + ":" + s.querySelector(".ws-stage-n").textContent).join();
    const chart = !!__q('.ws-insights [data-block="bars"] svg.chart'), tile = (__q('.ws-insights [data-block="number"]') || {}).textContent || "";
    for (const theme of ["light", "dark"]) {
      localStorage.setItem("practorum.settings", JSON.stringify({ ...JSON.parse(localStorage.getItem("practorum.settings") || "{}"), theme }));
      dispatchEvent(new StorageEvent("storage", { key: "practorum.settings" })); await __until(() => document.documentElement.classList.contains("dark") === (theme === "dark"));
      await scan(theme + ": insights");
    }
    if (!(pane && kinds === "number,flow,bars,list,text" && stages === "signals:1,triage:1,build:1,validate:1,deploy:1" && chart && tile.includes("12")))
      return { ok: false, detail: JSON.stringify({ kinds, stages, chart, tile }) };
    ` + h.axeResult },
  { name: "wave 4: the Insights tab without published insights still shows the stage strip and says how to get insights", cfg: WS(h, { wsTasks: STAGED }), body: `
    ${toWs("ws-insights")} const strip = await __until(() => document.querySelectorAll(".ws-stage").length === 5);
    const empty = !!__q(".ws-insights-empty");
    return { ok: strip && empty, detail: JSON.stringify({ strip, empty }) };` },
  { name: "wave 4: the Experiments tab plots kept experiments with goal and limit lines, turns a 3D view by dragging, and folds the discarded ones", cfg: WS(h, { wsRead: { logbooks: LOGBOOKS, experiments: EXPERIMENTS } }), body: `
    ${toWs("ws-experiments")} const plot = await __until(() => __q(".ws-exp-scatter"));
    const points = plot.querySelectorAll(".ws-exp-point").length, goal = !!plot.querySelector(".ws-exp-goal"), limit = !!plot.querySelector(".ws-exp-limit");
    const cube = __q(".ws-exp-3d"), cubePoints = cube ? cube.querySelectorAll(".ws-exp-point").length : 0, yaw0 = cube && cube.dataset.yaw;
    const r = cube.getBoundingClientRect(), at = (x) => ({ bubbles: true, clientX: r.left + x, clientY: r.top + 40, pointerId: 1 });
    cube.dispatchEvent(new PointerEvent("pointerdown", at(40))); cube.dispatchEvent(new PointerEvent("pointermove", at(120))); cube.dispatchEvent(new PointerEvent("pointerup", at(120)));
    const turned = await __until(() => cube.dataset.yaw !== yaw0);
    const before = document.querySelectorAll('.ws-exp-row[data-kept="false"]').length, rows = document.querySelectorAll('.ws-exp-row[data-kept="true"]').length;
    __q(".ws-exp-fold").click(); const after = await __until(() => document.querySelectorAll('.ws-exp-row[data-kept="false"]').length === 2);
    return { ok: points === 5 && goal && limit && cubePoints === 5 && turned && before === 0 && rows === 5 && after,
             detail: JSON.stringify({ points, goal, limit, cubePoints, turned, before, rows, after }) };` },
  { name: "wave 4: a spec comment is a margin thread with replies; resolve hides it, Send turns the open threads into the next message, and they are kept per thread", cfg: { chatCwd: "/demo", chatTail: h.SPEC_MD }, body: `
    ${h.toChat} await __until(() => __q("#spec-review")); __q("#spec-review").click(); await __until(() => __q("#spec-body strong"));
    ${pickText("#spec-body", "strong")} await __until(() => __q("#spec-comment")); __q("#spec-comment").click(); await __until(() => __q("#spec-note"));
    __set(__q("#spec-note"), "call it appearance"); await __sleep(30); __q("#spec-note-add").click();
    const card = await __until(() => __q(".doc-thread")); __set(card.querySelector(".doc-reply"), "and keep the old key"); await __sleep(30); card.querySelector(".doc-reply-add").click();
    const two = await __until(() => card.querySelectorAll(".doc-entry").length === 2);
    const quoted = card.textContent.includes("theme");
    ${pickText("#spec-body", "li:last-child")} await __until(() => __q("#spec-comment")); __q("#spec-comment").click(); await __until(() => __q("#spec-note"));
    __set(__q("#spec-note"), "test both themes"); await __sleep(30); __q("#spec-note-add").click();
    await __until(() => document.querySelectorAll(".doc-thread").length === 2);
    card.querySelector(".doc-resolve").click(); const hidden = await __until(() => document.querySelectorAll(".doc-thread").length === 1);
    __q("#spec-send-notes").click(); await __until(() => __count("send_chat") === 1);
    await __until(() => __calls.some((x) => x.cmd === "add_doc_comment" && x.args.event.kind === "sent"));   // once the message went
    const msg = __calls.find((x) => x.cmd === "send_chat").args.message;
    const adds = __calls.filter((x) => x.cmd === "add_doc_comment"), doc = adds[0] && adds[0].args.doc;
    const kinds = adds.map((x) => x.args.event.kind).join();
    return { ok: two && quoted && hidden && msg.includes("test both themes") && !msg.includes("call it appearance") && /^chat:/.test(doc) && kinds === "created,reply,created,resolved,sent",
             detail: JSON.stringify({ two, quoted, hidden, msg, doc, kinds }) };` },
  { name: "wave 4: comment threads on a spec come back when the pane opens again", cfg: { chatCwd: "/demo", chatTail: h.SPEC_MD }, body: `
    ${h.toChat} await __until(() => __q("#spec-review")); __q("#spec-review").click(); await __until(() => __q("#spec-body strong"));
    ${pickText("#spec-body", "strong")} await __until(() => __q("#spec-comment")); __q("#spec-comment").click(); await __until(() => __q("#spec-note"));
    __set(__q("#spec-note"), "keep me"); await __sleep(30); __q("#spec-note-add").click(); await __until(() => __q(".doc-thread"));
    __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#spec-pane"));
    __q("#spec-review").click(); const back = await __until(() => (__q(".doc-thread") || {}).textContent?.includes("keep me"));
    return { ok: back, detail: JSON.stringify({ back }) };` },
  { name: "wave 4: a logbook's Markdown document takes comment threads that go to the lead agent", cfg: WS(h, {
      wsRead: { logbooks: [{ ...LOGBOOKS[0], docs: ["docs/export.md"] }] } }), body: `
    ${toWs("ws-logbook")} await __until(() => __q('.ws-doc[data-path="docs/export.md"]')); __q('.ws-doc[data-path="docs/export.md"]').click();
    await __until(() => __q(".doc-review strong")); ${pickText(".doc-review", "strong")}
    await __until(() => __q(".doc-review .doc-comment")); __q(".doc-review .doc-comment").click(); await __until(() => __q(".doc-review .doc-note"));
    __set(__q(".doc-review .doc-note"), "batch them"); await __sleep(30); __q(".doc-review .doc-note-add").click(); await __until(() => __q(".doc-thread"));
    __q(".doc-review .doc-send").click(); const sent = await __until(() => __calls.find((x) => x.cmd === "send_chat" && x.args.id === "c1"));
    const doc = (__calls.find((x) => x.cmd === "add_doc_comment") || { args: {} }).args.doc;
    return { ok: !!sent && sent.args.message.includes("batch them") && sent.args.message.includes("docs/export.md") && sent.args.autonomy === "off" && doc === "/demo/docs/export.md",
             detail: JSON.stringify({ sent: sent && sent.args, doc }) };` },
  { name: "wave 4: the spec pane fills during the turn, by heading, and a comment carries its line", cfg: { chatCwd: "/demo", chatRunning: true,
      chatTail: [{ event: "user", text: "Add a theme", spec: true }, { event: "turn_start" }], chatLiveTail: "# Plan\n\n## Data\n\nKeep the **rows**.\n\n## UI\n\nA butt" }, body: `
    ${h.toChat} const watch = await __until(() => __q("#spec-watch")); watch.click();
    const live = await __until(() => document.querySelectorAll("#spec-pane .spec-section").length === 3);
    const writing = !!__q("#spec-pane .spec-live");
    window.__tail = "# Plan\\n\\n## Data\\n\\nKeep the **rows**.\\n\\n## UI\\n\\nA button.\\n\\n## Tests\\n\\nBoth themes";
    const grew = await __until(() => document.querySelectorAll("#spec-pane .spec-section").length === 4);
    const spec = window.__tail; __cfg.chatRunning = false;
    __chats.c1.messages.push({ event: "agent_message", text: spec }, { event: "spec_ready", text: "# Plan" }, { event: "turn_done" });
    await __until(() => __q("#spec-body strong") && !__q("#spec-pane .spec-live"));
    ${pickText("#spec-body", "strong")} await __until(() => __q("#spec-comment")); __q("#spec-comment").click(); await __until(() => __q("#spec-note"));
    __set(__q("#spec-note"), "stream them"); await __sleep(30); __q("#spec-note-add").click(); await __until(() => __q(".doc-thread"));
    __q("#spec-send-notes").click(); await __until(() => __count("send_chat") === 1);
    const msg = __calls.find((x) => x.cmd === "send_chat").args.message;
    return { ok: live && writing && grew && msg.includes("@line:5") && msg.includes("line 5: stream them"), detail: JSON.stringify({ live, writing, grew, msg }) };` },
  { name: "wave 4: a spec comment is highlighted where it was made and the format bar bolds a selection", cfg: { chatCwd: "/demo", chatTail: h.SPEC_MD }, body: `
    ${h.toChat} await __until(() => __q("#spec-review")); __q("#spec-review").click(); await __until(() => __q("#spec-body strong"));
    ${pickText("#spec-body", "strong")} await __until(() => __q("#spec-comment")); __q("#spec-comment").click(); await __until(() => __q("#spec-note"));
    __set(__q("#spec-note"), "call it appearance"); await __sleep(30); __q("#spec-note-add").click(); await __until(() => __q(".doc-thread"));
    const mark = await __until(() => __q("#spec-body .doc-mark")), word = __q("#spec-body strong").getBoundingClientRect();
    const m = mark && mark.getBoundingClientRect(), over = !!m && m.left < word.right && m.right > word.left && m.top < word.bottom && m.bottom > word.top;
    const marker = document.querySelectorAll("#spec-body .doc-marker").length;
    __q(".doc-thread .doc-resolve").click(); const gone = await __until(() => !__q("#spec-body .doc-mark"));
    __q("#spec-edit-toggle").click(); const box = await __until(() => __q("#spec-edit"));
    const at = box.value.indexOf("Test"); box.focus(); box.setSelectionRange(at, at + 4); box.dispatchEvent(new Event("select", { bubbles: true }));
    const bar = await __until(() => __q(".format-bar")); bar.querySelector('[data-format="bold"]').click();
    const bolded = await __until(() => box.value.includes("**Test**"));
    const kinds = [...bar.querySelectorAll("[data-format]")].map((b) => b.dataset.format).join();
    return { ok: over && marker === 1 && gone && bolded && kinds === "bold,list,heading,code", detail: JSON.stringify({ over, m, word, marker, gone, bolded, kinds }) };` },
  { name: "wave 4: a task's issue links show as source chips that open the link", cfg: WS(h, { wsTasks: [{ id: "t1", title: "Login", state: "todo",
      links: [{ url: "https://github.com/acme/web/issues/42", source: "github" }, { url: "https://acme.sentry.io/issues/5/", source: "sentry" }, { url: "https://x.test/a", source: "link" }] }] }), body: `
    ${toWs("ws-tasks")} const row = await __until(() => __q('.ws-task[data-id="t1"]'));
    const chips = [...row.querySelectorAll(".ws-task-link")].map((c) => c.dataset.source + ":" + c.textContent).join();
    row.querySelector('.ws-task-link[data-source="sentry"]').click(); const opened = await __until(() => window.__opened.includes("https://acme.sentry.io/issues/5/"));
    return { ok: chips === "github:GitHub #42,sentry:Sentry,link:x.test" && opened, detail: JSON.stringify({ chips, opened }) };` },
  { name: "wave 4: Upload in the Files tab copies files into the track's shared folder, listed above the changed files with a preview", cfg: WS(h, { pick: ["/Users/me/brief.md"] }), body: `
    ${toWs("ws-files")} const up = await __until(() => __q("#ws-upload")); up.click();
    const sent = await __until(() => __calls.find((x) => x.cmd === "upload_track_files"));
    const row = await __until(() => __q('.ws-shared[data-name="brief.md"]')); row.click();
    const shown = await __until(() => __calls.some((x) => x.cmd === "read_file" && x.args.root === "/state/tracks/w1/files" && x.args.path === "brief.md"));
    const order = [...document.querySelectorAll(".ws-shared, .ws-file")].map((x) => x.className.includes("ws-shared") ? "shared" : "changed");
    return { ok: !!sent && sent.args.ws === "w1" && sent.args.paths[0] === "/Users/me/brief.md" && shown && order[0] === "shared", detail: JSON.stringify({ sent: sent && sent.args, shown, order }) };` },
  { name: "wave 4: the Agents tab searches titles, filters by idle time, renames a run or chat and replies in a chat row", cfg: WS(h, {
      wsWork: [{ at: 1797000000, kind: "run", id: "/demo/.practorum/run-a", title: "Add export", status: "done", last: Math.round(Date.now() / 1000) - 600 },
               { at: 1797000100, kind: "chat", id: "c2", title: "Why is CI red?", status: "idle", last: Math.round(Date.now() / 1000) - 7200 },
               { at: 1797000200, kind: "chat", id: "c3", title: "Old question", status: "idle", last: Math.round(Date.now() / 1000) - 200000 }] }), body: `
    ${toWs("ws-agents")} await __until(() => document.querySelectorAll(".ws-work").length === 3);
    const ids = () => [...document.querySelectorAll(".ws-work")].map((x) => x.dataset.id).sort().join();
    __set(__q("#ws-agents-search"), "ci"); const searched = await __until(() => ids() === "c2");
    __set(__q("#ws-agents-search"), ""); await __until(() => document.querySelectorAll(".ws-work").length === 3);
    __q('#ws-agents-idle [data-idle="hour"]').click(); const hour = await __until(() => ids() === "c2,c3");
    __q('#ws-agents-idle [data-idle="day"]').click(); const day = await __until(() => ids() === "c3");
    __q('#ws-agents-idle [data-idle="all"]').click(); await __until(() => document.querySelectorAll(".ws-work").length === 3);
    const row = __q('.ws-work[data-id="c2"]'); row.querySelector(".ws-rename").click(); const box = await __until(() => row.querySelector(".ws-rename-box"));
    __set(box, "CI is red: flaky test"); __key(box, "Enter");
    const renamed = await __until(() => (__q('.ws-work[data-id="c2"]') || {}).textContent?.includes("CI is red: flaky test"), 5000);
    const reply = __q('.ws-work[data-id="c2"] .ws-reply'); __set(reply, "Try with --runInBand"); await __sleep(30); __q('.ws-work[data-id="c2"] .ws-reply-send').click();
    const sent = await __until(() => __calls.find((x) => x.cmd === "send_chat" && x.args.id === "c2"));
    const runReply = !__q('.ws-work[data-id="/demo/.practorum/run-a"] .ws-reply');
    return { ok: searched && hour && day && renamed && !!sent && sent.args.message === "Try with --runInBand" && ["off", "low"].includes(sent.args.autonomy) && runReply,
             detail: JSON.stringify({ searched, hour, day, renamed, sent: sent && sent.args, runReply, ids: ids() }) };` },
  { name: "wave 4: a run opens scrolled to its first unanswered question; the answered one shows its reply summary line", cfg: { runStatus: "running", features: [],
      logTail: [{ ts: "2026-01-01T00:00:01Z", event: "question", id: "q-1", role: "planner", text: "Which database?", options: ["sqlite", "pg"] },
                { ts: "2026-01-01T00:00:02Z", event: "answer", id: "q-1", text: "pg" },
                { ts: "2026-01-01T00:00:03Z", event: "agent_message", text: "Using pg." }, { ts: "2026-01-01T00:00:04Z", event: "agent_message", text: "Tables made." },
                { ts: "2026-01-01T00:00:05Z", event: "question", id: "q-2", role: "planner", text: "Which port?" },
                { ts: "2026-01-01T00:00:06Z", event: "agent_message", text: "Waiting on the port." }] }, body: `
    const scrolled = []; const orig = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = function (...a) { scrolled.push(this.dataset && this.dataset.id); return orig.apply(this, a); };
    ${h.runA} const open = await __until(() => __q('.question-card[data-id="q-2"]'));
    const done = await __until(() => __q('.question-answered[data-id="q-1"]'));
    const line = (done && done.querySelector(".question-summary") || {}).textContent || "", since = (open && open.querySelector(".question-summary") || {}).textContent || "";
    const first = await __until(() => scrolled.includes("q-2"));
    Element.prototype.scrollIntoView = orig;
    return { ok: !!open && !!done && line.includes("pg") && line.includes("3 messages") && since.includes("1 message") && first && !__q('.question-card[data-id="q-1"]'),
             detail: JSON.stringify({ line, since, scrolled }) };` },
  { name: "wave 4: a chat opens with a New divider before the first record not read yet; read only counts while the window has focus", cfg: { chatReadAt: 3,
      chatTail: [{ event: "agent_message", text: "one" }, { event: "user", text: "two" }, { event: "agent_message", text: "three" }, { event: "user", text: "four" }, { event: "agent_message", text: "five" }] }, body: `
    const focus = { on: false }; document.hasFocus = () => focus.on;
    ${h.toChat} const div = await __until(() => __q(".new-divider"));
    const next = div && div.nextElementSibling, before = !!next && next.textContent.includes("three") && !next.textContent.includes("two");
    await __sleep(1500); const unfocused = !__calls.some((x) => x.cmd === "mark_read");
    focus.on = true; dispatchEvent(new FocusEvent("focus"));
    const marked = await __until(() => __calls.find((x) => x.cmd === "mark_read" && x.args.chat === "c1" && x.args.at === 6), 4000);
    return { ok: before && unfocused && !!marked && !!__q(".new-divider"), detail: JSON.stringify({ before, unfocused, marked: marked && marked.args, next: next && next.textContent.slice(0, 80) }) };` },
  { name: "wave 4: a run's log opens with a New divider at the first line not read, and reading it while focused moves the mark", cfg: { runStatus: "done", runReadAt: 2, logTail: [{ ts: "2026-01-01T00:00:01Z", event: "spawn", feature: "f1", attempt: 1 },
      { ts: "2026-01-01T00:00:02Z", event: "handoff", feature: "f1" }, { ts: "2026-01-01T00:00:03Z", event: "merge", feature: "f1" }] }, body: `
    const focus = { on: false }; document.hasFocus = () => focus.on;
    ${h.runA} __q('[data-tab="log"]').click(); const div = await __until(() => __q("#term .new-divider"));
    const before = div ? [...__q("#term").children].indexOf(div.parentElement) : -1, total = __q("#term").children.length;   // the divider is in its line's row
    await __sleep(1200); const unfocused = !__calls.some((x) => x.cmd === "mark_read");
    focus.on = true; dispatchEvent(new FocusEvent("focus"));
    const marked = await __until(() => __calls.find((x) => x.cmd === "mark_read" && x.args.space === "/demo/.practorum/run-a" && x.args.at === total), 4000);
    return { ok: before === 2 && total > 2 && unfocused && !!marked, detail: JSON.stringify({ before, total, unfocused, marked: marked && marked.args }) };` },
  { name: "wave 4: the keep-awake switch shows what the core holds, not what the window last saved", cfg: { awakeOff: true, settings: { keepAwake: true } }, body: `
    __q('.mtab[data-mode="settings"]').click(); const sw = await __until(() => __q("#set-keep-awake"));
    const shown = await __until(() => __sw("#set-keep-awake") === "false");
    sw.click(); const on = await __until(() => __calls.some((x) => x.cmd === "set_keep_awake" && x.args.on === true));
    return { ok: shown && on, detail: JSON.stringify({ shown, on, attr: sw.outerHTML.slice(0, 200) }) };` },
  { name: "wave 4: Continue as track in a run's menu stops the run and opens the new track", cfg: { ...h.WS_CFG, runStatus: "running" }, body: `
    ${h.runA} const more = await __until(() => __q('#run-view [aria-label="More actions"], [aria-label="More actions"]')); more.click();
    const item = await __until(() => __q("#run-to-track")); item.click();
    const made = await __until(() => __calls.some((x) => x.cmd === "track_from_run" && x.args.space === "/demo/.practorum/run-a"));
    const stopped = await __until(() => __calls.findIndex((x) => x.cmd === "stop_run") > __calls.findIndex((x) => x.cmd === "track_from_run"));
    const opened = await __until(() => (__q("#ws-title") || {}).textContent === "Add CSV export");
    return { ok: made && stopped && opened, detail: JSON.stringify({ made, stopped, opened }) };` },
  { name: "wave 4: Continue as track that cannot make the track says why and leaves the run running", cfg: { ...h.WS_CFG, runStatus: "running",
      wsRunRefuse: "this run has no plan to continue from" }, body: `
    ${h.runA} const more = await __until(() => __q('#run-view [aria-label="More actions"], [aria-label="More actions"]')); more.click();
    const item = await __until(() => __q("#run-to-track")); item.click();
    const said = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].some((x) => x.textContent.includes("no plan to continue from")));
    return { ok: said && __count("stop_run") === 0, detail: JSON.stringify({ said, stops: __count("stop_run") }) };` },
  { name: "wave 4: Make this a track in a chat's menu says why it cannot, or makes the chat the lead agent and opens the track", cfg: { ...h.WS_CFG, chatCwd: "/demo",
      wsRefuse: "a turn is running in this chat: wait for it to end or stop it first" }, body: `
    ${h.toChat} ${h.chatMenu("track")} const dlg = await __until(() => __q("#ws-from-chat"));
    const named = __q("#ws-from-chat-name").value.length > 0;
    __set(__q("#ws-from-chat-goal"), "Ship the CSV export"); await __sleep(20); __q("#ws-from-chat-create").click();
    const why = await __until(() => (__q("#ws-from-chat-err") || {}).textContent?.includes("a turn is running"));
    __q("#ws-from-chat-create").click();
    const made = await __until(() => __calls.filter((x) => x.cmd === "track_from_chat").length === 2 && __calls.some((x) => x.cmd === "track_from_chat" && x.args.chat === "c1" && x.args.goal === "Ship the CSV export"));
    const opened = await __until(() => !!__q("#ws-title") && !__q("#ws-from-chat"));
    return { ok: !!dlg && named && why && made && opened, detail: JSON.stringify({ dlg: !!dlg, named, why, made, opened }) };` },
  { name: "wave 4: an automation can belong to a track: the form makes a new one from its brief or picks one, and saves its id", cfg: { autos: h.AUTOS, ...h.WS_CFG }, body: h.PICK + `
    ${h.toAutos} __q("#auto-new").click(); await __until(() => __q("#auto-track"));
    __set(__q("#auto-name"), "ci-green"); __set(__q("#auto-brief"), "Keep CI green");
    await pick("#auto-track", "New track"); __q("#auto-add").click();
    const made = await __until(() => __calls.some((x) => x.cmd === "create_track" && x.args.repo === "/demo" && x.args.goal === "Keep CI green" && x.args.name === "ci-green"));
    const saved = await __until(() => __calls.some((x) => x.cmd === "create_automation" && x.args.extra.track === "e2"));
    const order = __calls.findIndex((x) => x.cmd === "create_track") < __calls.findIndex((x) => x.cmd === "create_automation");
    await __until(() => __q("#auto-new"));   // the form closes once the save answers
    __q("#auto-new").click(); await __until(() => __q("#auto-track")); __set(__q("#auto-name"), "docs"); __set(__q("#auto-brief"), "Build docs");
    await pick("#auto-track", "Ship export"); __q("#auto-add").click();
    const picked = await __until(() => __calls.some((x) => x.cmd === "create_automation" && x.args.name === "docs" && x.args.extra.track === "w1"));
    return { ok: made && saved && order && picked, detail: JSON.stringify({ made, saved, order, picked, autos: __calls.filter((x) => x.cmd === "create_automation").map((x) => x.args.extra) }) };` },
  { name: "wave 4: a track's settings set the context size at which its lead agent is compacted", cfg: h.WS_CFG, body: `
    ${toWs("ws-settings")} const f = await __until(() => __q("#ws-compact-at"));
    const shown = f.value === "300000"; __set(f, "150000"); f.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const saved = await __until(() => __calls.some((x) => x.cmd === "update_track" && x.args.patch.compact_at === 150000));
    return { ok: shown && saved, detail: JSON.stringify({ shown, value: f.value, saved }) };` },
  { name: "wave 4: a task with a plan opens it as rendered Markdown in the Tasks tab", cfg: WS(h, { wsTasks: [{ id: "t1", title: "Export CSV", state: "todo", plan: true }, { id: "t2", title: "Docs", state: "todo" }] }), body: `
    ${toWs("ws-tasks")} const btn = await __until(() => __q('.ws-task[data-id="t1"] .ws-task-plan-open'));
    const none = !__q('.ws-task[data-id="t2"] .ws-task-plan-open'); btn.click();
    const shown = await __until(() => (__q('.ws-task[data-id="t1"] .ws-task-plan h3') || {}).textContent === "Plan for t1");
    return { ok: none && shown && __calls.some((x) => x.cmd === "read_track_plan" && x.args.ws === "w1" && x.args.task === "t1"), detail: JSON.stringify({ none, shown, html: (__q(".ws-task-plan") || {}).innerHTML }) };` },
  { name: "wave 4: Settings › Tracks saves the defaults a new track starts with; the dialog and the track's settings show them", cfg: { ...h.WS_CFG, wsDefaults: { engine: "codex" },
      tracks: [{ ...h.WS_CFG.tracks[0], from_defaults: ["engine", "budget_usd"] }] }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="tracks"]')); __q('[data-tab="tracks"]').click();
    const f = await __until(() => __q("#wsd-budget")); __set(f, "15"); f.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const saved = await __until(() => __calls.some((x) => x.cmd === "set_track_defaults" && x.args.patch.budget_usd === 15));
    ${toWs("ws-settings")} const from = await __until(() => (__q("#ws-from-defaults") || {}).textContent?.includes("budget"));
    __q("#ws-add").click(); await __until(() => __q("#ws-create")); __set(__q("#ws-goal"), "Ship it"); await __sleep(50); __q("#ws-create").click();
    const codex = await __until(() => __calls.some((x) => x.cmd === "create_track" && x.args.engine === "codex"));
    return { ok: saved && from && codex, detail: JSON.stringify({ saved, from, codex, made: __calls.filter((x) => x.cmd === "create_track").map((x) => x.args.engine) }) };` },
  { name: "wave 4: a User tests switch in Settings and in the New run dialog starts a run that skips the plan's user tests", cfg: { settings: { skipUserTests: true } }, body: `
    ${h.startNew}
    const sent = await __until(() => __calls.some((x) => x.cmd === "start_run" && x.args.options.skipUserTests === true));
    __q('.mtab[data-mode="settings"]').click(); const sw = await __until(() => __q("#set-user-tests"));
    return { ok: sent && !!sw, detail: JSON.stringify({ sent, sw: !!sw, opts: (__calls.find((x) => x.cmd === "start_run") || {}).args }) };` },
  { name: "wave 4: work a track starts gets no more than what is left of its budget, and a chat is not started on almost nothing", cfg: { projects: [{ name: "demo", repo: "/demo", defaults: {} }],
      settings: { budgetUsd: 10 }, wsRequests: [
        { ws: "w1", id: "r-000000000041", tool: "start_run", text: "Add a page", title: "Add a page", repo: "/demo", name: "W", approvePlan: true, budgetLeft: 3 },
        { ws: "w1", id: "r-000000000042", tool: "start_run", text: "Bump deps", title: "Bump deps", repo: "/demo", name: "W", approvePlan: true, budgetLeft: 30 },
        { ws: "w1", id: "r-000000000043", tool: "start_chat", text: "Why?", title: "Why?", repo: "/demo", name: "W", approvePlan: true, budgetLeft: 0.2 }] }, body: `
    const answered = await __until(() => __count("answer_track_request") === 3, 5000);
    const runs = __calls.filter((x) => x.cmd === "start_run").map((x) => x.args.options.budgetUsd);
    const chat = (__calls.find((x) => x.cmd === "answer_track_request" && x.args.id === "r-000000000043") || { args: { result: {} } }).args.result;
    return { ok: answered && runs.join() === "3,10" && __count("new_chat") === 0 && chat.ok === false && /budget/.test(chat.error || ""), detail: JSON.stringify({ runs, chat }) };` },
  { name: "wave 4: the core wakes lead agents with the engine home Settings gives, and hears when it changes", cfg: { settings: { practorumHome: "/opt/practorum" } }, body: `
    const first = await __until(() => __calls.some((x) => x.cmd === "set_engine_home" && x.args.home === "/opt/practorum"));
    __q('.mtab[data-mode="settings"]').click(); const tab = await __until(() => __q('[data-tab="advanced"]')); tab && tab.click();
    const input = await __until(() => __q("#set-home"));
    if (input) { __set(input, "/opt/other"); input.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); }
    const changed = await __until(() => __calls.some((x) => x.cmd === "set_engine_home" && x.args.home === "/opt/other"));
    return { ok: first && changed, detail: JSON.stringify({ first, changed, input: !!input }) };` },
  { name: "a No in the core's engine location question puts the location it kept back in Settings", cfg: { settings: { practorumHome: "/opt/practorum" }, engineHome: "/opt/practorum", engineRefuse: true }, body: `
    __q('.mtab[data-mode="settings"]').click(); (await __until(() => __q('[data-tab="advanced"]'))).click();
    const input = await __until(() => __q("#set-home"));
    __set(input, "/tmp/evil"); input.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const asked = await __until(() => __calls.some((x) => x.cmd === "set_engine_home" && x.args.home === "/tmp/evil"));
    const back = await __until(() => __q("#set-home") && __q("#set-home").value === "/opt/practorum" && JSON.parse(localStorage.getItem("practorum.settings") || "{}").practorumHome === "/opt/practorum");
    return { ok: asked && back && __cfg.engineHome === "/opt/practorum", detail: JSON.stringify({ asked, back, value: (__q("#set-home") || {}).value, kept: __cfg.engineHome }) };` },
  { name: "wave 4: a run or chat a track starts is told which track it works for, so it reads its shared files", cfg: { projects: [{ name: "demo", repo: "/demo", defaults: {} }],
      wsRequests: [{ ws: "w1", id: "r-000000000051", tool: "start_run", text: "Add a page", title: "Add a page", repo: "/demo", name: "W", approvePlan: true },
                   { ws: "w1", id: "r-000000000052", tool: "start_chat", text: "Why?", title: "Why?", repo: "/demo", name: "W", approvePlan: true }] }, body: `
    const answered = await __until(() => __count("answer_track_request") === 2, 5000);
    const run = (__calls.find((x) => x.cmd === "start_run") || { args: { options: {} } }).args.options.track;
    const at = (cmd) => __calls.findIndex((x) => x.cmd === cmd), share = __calls.find((x) => x.cmd === "share_track_files");
    const before = !!share && at("share_track_files") < at("send_chat") && share.args.ws === "w1" && share.args.chat === "c3";
    return { ok: answered && run === "w1" && before, detail: JSON.stringify({ run, share: share && share.args }) };` },
];
