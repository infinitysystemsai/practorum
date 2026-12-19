// wave-8-tools checks: the default export gets the helpers of ui-check.mjs and returns its checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
export const stub = `
    case "compare_runs": return __cfg.compares || [];
    case "hold_track_comment": (__cfg.held = __cfg.held || []).push({ ws: args.ws, id: String(__cfg.held.length + 1), message: args.message, chat: "c1", engine: "claude-code" }); return null;
    case "held_track_comments": { const seen = new Set(); return (__cfg.held || []).filter((c) => !seen.has(c.ws) && seen.add(c.ws)); }
    case "drop_held_track_comment": __cfg.held = (__cfg.held || []).filter((c) => !(c.ws === args.ws && c.id === args.id)); return null;`;

// select the text of the first element matching sel inside root, then tell the pane (mouseup)
const pickText = (root, sel) => `{ const el = __q("${root} ${sel}"); const r = document.createRange(); r.selectNodeContents(el); getSelection().removeAllRanges(); getSelection().addRange(r);
  el.dispatchEvent(new MouseEvent("mouseup", { bubbles: true })); }`;
const toWs = (tab) => `__q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('[data-tab="${tab}"]')); __q('[data-tab="${tab}"]').click();`;
const LOGBOOK = { id: "L1", title: "Export", about: "", kind: "logbook", state: "open", estimate: 40, tasks: [], docs: ["docs/export.md"], updated: 1797000500,
  history: [{ at: 1797000000, text: "Opened" }] };
const WS = (h, extra = {}) => ({ ...h.WS_CFG, wsRead: { logbooks: [LOGBOOK] }, ...extra });

// open the logbook's document, comment on its bold text and send it
const commentAndSend = (text) => `${toWs("ws-logbook")} await __until(() => __q('.ws-doc[data-path="docs/export.md"]')); __q('.ws-doc[data-path="docs/export.md"]').click();
    await __until(() => __q(".doc-review strong")); ${pickText(".doc-review", "strong")}
    await __until(() => __q(".doc-review .doc-comment")); __q(".doc-review .doc-comment").click(); await __until(() => __q(".doc-review .doc-note"));
    __set(__q(".doc-review .doc-note"), "${text}"); await __sleep(30); __q(".doc-review .doc-note-add").click(); await __until(() => __q(".doc-thread"));
    __q(".doc-review .doc-send").click();`;
const markedSent = `__calls.some((x) => x.cmd === "add_doc_comment" && x.args.event && x.args.event.kind === "sent")`;

export default (h) => [
  { name: "wave 8-tools: a comment held for a busy lead agent waits on disk and leaves it once delivered", cfg: WS(h, { sendError: "a turn is already running in this chat" }), body: `
    ${commentAndSend("keep me")}
    const held = await __until(() => (__cfg.held || []).length === 1 && __cfg.held[0].ws === "w1" && __cfg.held[0].message.includes("keep me"));
    const marked = await __until(() => ${markedSent});
    __cfg.sendError = "";
    const sent = await __until(() => __calls.some((x) => x.cmd === "send_chat" && !__cfg.sendError && (x.args.message || "").includes("keep me")) && __count("drop_held_track_comment") === 1, 6000);
    return { ok: !!held && !!marked && !!sent && !__cfg.held.length, detail: JSON.stringify({ held, marked, sent, left: __cfg.held }) };` },
  { name: "wave 8-tools: comments that fail to send stay open, not marked sent", cfg: WS(h, { sendError: "the disk is full" }), body: `
    ${commentAndSend("try again")}
    const said = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].some((x) => x.textContent.includes("the disk is full")));
    await __sleep(100);
    const open = !${markedSent} && !!__q(".doc-review .doc-send") && !(__cfg.held || []).length;
    return { ok: !!said && open, detail: JSON.stringify({ said, open, held: __cfg.held }) };` },
  { name: "wave 8-tools: comments sent while the lead agent's turn runs are queued and go to it when the turn ends", cfg: WS(h, { sendError: "a turn is already running in this chat" }), body: `
    ${toWs("ws-logbook")} await __until(() => __q('.ws-doc[data-path="docs/export.md"]')); __q('.ws-doc[data-path="docs/export.md"]').click();
    await __until(() => __q(".doc-review strong")); ${pickText(".doc-review", "strong")}
    await __until(() => __q(".doc-review .doc-comment")); __q(".doc-review .doc-comment").click(); await __until(() => __q(".doc-review .doc-note"));
    __set(__q(".doc-review .doc-note"), "batch them"); await __sleep(30); __q(".doc-review .doc-note-add").click(); await __until(() => __q(".doc-thread"));
    __q(".doc-review .doc-send").click();
    const queued = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].some((x) => x.textContent.includes("when its turn ends")));
    const refused = [...document.querySelectorAll("[data-sonner-toast]")].some((x) => x.textContent.includes("already running"));
    const tries = __count("send_chat"); __cfg.sendError = "";
    const sent = await __until(() => __calls.filter((x) => x.cmd === "send_chat" && x.args.id === "c1").length > tries, 6000);
    await __sleep(2500); const once = __calls.filter((x) => x.cmd === "send_chat").length === tries + 1;
    const msg = (__calls.filter((x) => x.cmd === "send_chat").pop() || { args: {} }).args.message || "";
    return { ok: queued && !refused && sent && once && msg.includes("batch them"), detail: JSON.stringify({ queued, refused, tries, sent, once, msg }) };` },
  { name: "wave 8-tools: a comment whose quote is no longer in the document says so on its card and to the lead agent", cfg: WS(h, { docThreads: { "/demo/docs/export.md": [
      { id: "a", events: [{ kind: "created", quote: "bold", text: "still here", at: 1797000000 }] },
      { id: "b", events: [{ kind: "created", quote: "words taken out", text: "this went away", at: 1797000001 }] }] } }), body: `
    ${toWs("ws-logbook")} await __until(() => __q('.ws-doc[data-path="docs/export.md"]')); __q('.ws-doc[data-path="docs/export.md"]').click();
    await __until(() => document.querySelectorAll(".doc-thread").length === 2);
    const gone = await __until(() => __q('.doc-thread[data-id="b"] .doc-gone'));
    const kept = !__q('.doc-thread[data-id="a"] .doc-gone') && !!__q('.doc-mark[data-thread="a"]');
    __q(".doc-review .doc-send").click(); const sent = await __until(() => __calls.find((x) => x.cmd === "send_chat" && x.args.id === "c1"));
    const msg = sent ? sent.args.message : "", said = msg.split("\\n\\n").some((p) => p.includes("words taken out") && p.includes("no longer in this version")) && !/bold[^\\n]*no longer/.test(msg);
    return { ok: !!gone && kept && said, detail: JSON.stringify({ gone: !!gone, kept, msg }) };` },
  { name: "wave 8-tools: a comment on text across two paragraphs is found in the document, not flagged as gone", cfg: WS(h, { docThreads: { "/demo/docs/export.md": [
      { id: "a", events: [{ kind: "created", quote: "Read me\n\nSome  bold", text: "both", at: 1797000000 }] }] } }), body: `
    ${toWs("ws-logbook")} await __until(() => __q('.ws-doc[data-path="docs/export.md"]')); __q('.ws-doc[data-path="docs/export.md"]').click();
    await __until(() => __q('.doc-thread[data-id="a"]'));
    const marked = await __until(() => __q('.doc-mark[data-thread="a"]'));
    return { ok: !!marked && !__q(".doc-gone"), detail: JSON.stringify({ marked: !!marked, gone: !!__q(".doc-gone") }) };` },
  { name: "wave 8-tools: an experiment past its limit says so in the Experiments table", cfg: WS(h, { wsRead: { logbooks: [LOGBOOK], experiments: [
      { at: 1, name: "fast", metric: "ms", baseline: 80, value: 70, delta: -10, direction: "down", beats_noise: true, beats_goal: false, kept: true, limit: 100, within_limit: true },
      { at: 2, name: "slow", metric: "ms", baseline: 80, value: 120, delta: 40, direction: "down", beats_noise: false, beats_goal: false, kept: true, limit: 100, within_limit: false }] } }), body: `
    ${toWs("ws-experiments")} const rows = await __until(() => document.querySelectorAll(".ws-exp-row").length === 2 && [...document.querySelectorAll(".ws-exp-row")]);
    const past = rows.filter((r) => r.querySelector(".ws-exp-past")).map((r) => r.cells[0].textContent);
    return { ok: past.length === 1 && past[0] === "slow" && rows.find((r) => r.cells[0].textContent === "slow").textContent.includes("past the limit"), detail: JSON.stringify({ past }) };` },
  { name: "wave 8-tools: the Triage security advisories template makes a track whose goal runs the audit tools", cfg: h.WS_CFG, body: `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q("#ws-add")); __q("#ws-add").click();
    const tpl = await __until(() => __q('#ws-new [data-template="advisories"]')); tpl.click();
    const named = tpl.textContent.includes("Triage security advisories"), goal = await __until(() => __q("#ws-goal").value.includes("npm audit") && __q("#ws-goal").value);
    __q("#ws-create").click(); const w = await __until(() => __calls.find((x) => x.cmd === "create_track"));
    return { ok: named && !!goal && /pip-audit/.test(goal) && /cargo audit/.test(goal) && w.args.template === "advisories", detail: JSON.stringify({ named, goal, w: w && w.args }) };` },
  { name: "wave 8-tools: a finding's stage and outcome show as chips on its task", cfg: WS(h, { wsTasks: [
      { id: "t1", title: "GHSA-1 in lodash", state: "in_progress", stage: "fix", work: [] },
      { id: "t2", title: "GHSA-2 in left-pad", state: "done", stage: "confirm", outcome: "not-affected", work: [] },
      { id: "t3", title: "Write docs", state: "todo", work: [] }] }), body: `
    ${toWs("ws-tasks")} const a = await __until(() => __q('.ws-task[data-id="t1"]'));
    const fix = a.querySelector('.ws-task-stage[data-stage="fix"]'), b = __q('.ws-task[data-id="t2"]');
    const out = b.querySelector('.ws-task-outcome[data-outcome="not-affected"]'), plain = !__q('.ws-task[data-id="t3"] .ws-task-stage, .ws-task[data-id="t3"] .ws-task-outcome');
    return { ok: !!fix && fix.textContent.includes("Fix") && !!out && out.textContent.includes("Not affected") && plain, detail: JSON.stringify({ fix: fix && fix.textContent, out: out && out.textContent, plain }) };` },
  { name: "wave 8-tools: Task n in the lead agent's reply is a chip that opens the task", cfg: WS(h, { chatTail: [{ event: "agent_message", text: "I started Task 2 and noted the export (see `Task 9`)." }, { event: "turn_done" }] }), body: `
    __q('.mtab[data-mode="tracks"]').click(); const chip = await __until(() => __q('.task-chip[data-task="t2"]'));
    const icon = !!chip && !!chip.querySelector("svg"), ghost = __q('.task-chip[data-task="t9"]');
    chip.click(); const row = await __until(() => __q('.ws-task[data-id="t2"][data-highlight]'));
    return { ok: icon && !!row && chip.textContent.includes("Task 2") && !ghost, detail: JSON.stringify({ icon, row: !!row, ghost: !!ghost }) };` },
  { name: "wave 8-tools: an agent waiting on a background task and reading its finished output shows Waiting on and Received result for", cfg: { chatTail: [{ event: "user", text: "build it" },
      { event: "tool_call", id: "b1", name: "Bash", detail: "npm run build" }, { event: "tool_result", id: "b1", ok: true, output: "Command running in background with ID: bs1." },
      { event: "subagent", id: "b1", status: "running", task: "bs1", text: "Build the app" },
      { event: "tool_call", id: "s1", name: "Bash", detail: "sleep 30" }, { event: "tool_result", id: "s1", ok: true, output: "" },
      { event: "subagent", id: "b1", status: "completed", task: "bs1", summary: "built" },
      { event: "tool_call", id: "r1", name: "Read", detail: "/tmp/s/tasks/bs1.output" }, { event: "tool_result", id: "r1", ok: true, output: "built" },
      { event: "tool_call", id: "s2", name: "Bash", status: "running", detail: "sleep 5" }] }, body: `
    ${h.toChat} await __until(() => document.querySelectorAll("#chat-thread .e-tool_call").length >= 4);
    const texts = [...document.querySelectorAll("#chat-thread .e-tool_call")].map((e) => e.textContent);
    const waited = texts.some((x) => x.includes("Waited on Build the app")), got = texts.some((x) => x.includes("Received result for Build the app"));
    const plain = texts.filter((x) => x.includes("sleep 5")).length === 1 && !texts.some((x) => x.includes("Waiting on"));
    return { ok: waited && got && plain, detail: JSON.stringify({ texts }) };` },
  { name: "wave 8-tools: New run marks the missing verify part of a brief and still starts the run", cfg: {}, body: `
    practorum.setRepo("/demo"); __q("#new").click(); await __until(() => __q("#brief"));
    __set(__q("#brief"), "Add a CSV export to src/export.ts so users can download their rows. Only touch the export module."); await __sleep(20);
    const list = await __until(() => __q("#brief-check"));
    const have = (p) => __q('#brief-check [data-part="' + p + '"]').dataset.ok === "true";
    const parts = { outcome: have("outcome"), context: have("context"), constraints: have("constraints"), verify: have("verify") };
    const hint = (__q('#brief-check [data-part="verify"]') || {}).textContent || "";
    __set(__q("#brief"), __q("#brief").value + " Run npm test to check it."); await __sleep(20);
    const fixed = await __until(() => have("verify"));
    __q("#start").click(); const started = await __until(() => __count("start_run") === 1);
    return { ok: parts.outcome && parts.context && parts.constraints && !parts.verify && /test|check/i.test(hint) && fixed && started, detail: JSON.stringify({ parts, hint, fixed, started }) };` },
  { name: "wave 8-tools: New run's brief checklist never blocks Start, even with every part missing", cfg: {}, body: `
    practorum.setRepo("/demo"); __q("#new").click(); await __until(() => __q("#brief"));
    __set(__q("#brief"), "x"); await __sleep(20);
    const missing = await __until(() => document.querySelectorAll('#brief-check [data-ok="false"]').length === 4);
    __q("#start").click(); const started = await __until(() => __count("start_run") === 1);
    return { ok: missing && started, detail: JSON.stringify({ missing, started }) };` },
  { name: "wave 8-tools: Stats shows a compare's two sides with pass rate, cost and time, and opens a side's run", cfg: { stats: h.STATS, compares: [{ id: "20261213-100000-abc123", project: "demo", sides: [
      { side: "a", engine: "claude-code", model: "opus", space: "/demo/.practorum/run-x-a", name: "run-x-a", status: "done", validated: 2, features: 2, passRate: 1, costUsd: 1.5, ms: 300000 },
      { side: "b", engine: "codex", model: "", space: "/demo/.practorum/run-x-b", name: "run-x-b", status: "failed", validated: 1, features: 4, passRate: 0.25, costUsd: null, ms: 120000 }] }] }, body: `
    __q('.mtab[data-mode="stats"]').click(); const rows = await __until(() => document.querySelectorAll("#stats-compares .compare-side").length === 2 && [...document.querySelectorAll("#stats-compares .compare-side")]);
    const a = rows[0].textContent, b = rows[1].textContent;
    const good = a.includes("opus") && a.includes("100%") && a.includes("2/2") && a.includes("$1.50") && b.includes("25%") && b.includes("1/4") && b.includes("—");
    rows[1].querySelector(".compare-open").click(); const opened = await __until(() => __q('.mtab[data-mode="runs"]').getAttribute("aria-pressed") === "true" || __calls.some((x) => x.cmd === "read_run" && x.args.space === "/demo/.practorum/run-x-b"));
    return { ok: good && opened, detail: JSON.stringify({ a, b, opened }) };` },
];
