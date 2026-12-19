// wave-8-sessions checks: the default export gets the helpers of ui-check.mjs and returns its checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
export const stub = `
    case "chat_note": chats[args.id].messages.push({ event: "notice", kind: "settings", text: args.text }); return null;
    case "list_cli_sessions": return args.kind === "codex"
      ? [{ path: "/Users/me/.codex/sessions/2026/12/01/rollout-a.jsonl", session_id: "th-1", cwd: "/Users/me/api", prompt: "add a test", date: "2026-12-01T10:00:00" }]
      : [{ path: "/Users/me/.claude/projects/-r/s1.jsonl", session_id: "s1", cwd: "/Users/me/repo", prompt: "fix the login bug", date: "2026-12-02T09:30:00" },
         { path: "/Users/me/.claude/projects/-r/s2.jsonl", session_id: "s2", cwd: "/Users/me/web", prompt: "tidy the styles", date: "2026-12-01T08:00:00", chat: "c2" }];
    case "import_cli_session": return args.path.endsWith("s2.jsonl") ? "c2" : "c1";
    case "chat_tree": return { id: "c2", title: "Root plan", at: null, archived: false, children: [
      { id: args.id, title: "This one", at: 4, archived: false, children: [{ id: "c7", title: "Deeper", at: 6, archived: false, children: [] }] },
      { id: "c8", title: "Before rewind", at: 2, archived: true, children: [] }] };
    case "pause_loop": if (window.__loop) { window.__loop.paused = args.paused || undefined; } return window.__loop;
`;

// read_chat answers with the loop the page keeps in window.__loop (start_loop sets it, stop_loop clears it)
const withLoop = `
    const orig = __TAURI__.core.invoke; window.__loop = null;
    __TAURI__.core.invoke = async (cmd, args) => {
      if (cmd === "read_chat") { const r = await orig(cmd, args); if (__loop) r.meta.loop = { ...__loop }; return r; }
      if (cmd === "start_loop") { __calls.push({ cmd, args });
        return (__loop = { prompt: args.prompt, every: args.every, max: args.max, until: args.until, runs: 1, next: Math.floor(Date.now() / 1000) + args.every, pending: false }); }
      if (cmd === "stop_loop") { __calls.push({ cmd, args }); __loop = null; return null; }
      return orig(cmd, args);
    };`;

export default (h) => [
  { name: "the loop bar pauses and resumes a loop, and says it runs only while Practorum is open", cfg: {}, body: `
    ${withLoop}
    ${h.toChat}
    ${h.say("/loop every 10m max 3 check CI")}
    const bar = await __until(() => __q("#chat-loop-bar .loop-pause"));
    const note = bar && (__q("#chat-loop-bar").textContent + " " + (__q("#chat-loop-bar").title || "")).includes("only while Practorum is open");
    bar.click();
    const paused = await __until(() => __calls.some((x) => x.cmd === "pause_loop" && x.args.id === "c1" && x.args.paused === true)
      && (__q("#chat-loop-bar") || {}).textContent.includes("Paused") && __q("#chat-loop-bar .loop-pause").textContent.includes("Resume"));
    __q("#chat-loop-bar .loop-pause").click();
    const resumed = await __until(() => __calls.some((x) => x.cmd === "pause_loop" && x.args.paused === false)
      && !__q("#chat-loop-bar").textContent.includes("Paused") && __q("#chat-loop-bar .loop-pause").textContent.includes("Pause"));
    return { ok: !!bar && note && paused && resumed, detail: JSON.stringify({ bar: !!bar, note, paused, resumed }) };` },
  { name: "/goal <prompt> until <MARKER> starts a goal loop with no wait between turns; the bar names it a goal; one without a marker is refused", cfg: {}, body: `
    ${withLoop}
    ${h.toChat}
    ${h.say("/goal make the tests pass")}
    const refused = await __until(() => document.body.textContent.includes("/goal <prompt> until <TEXT>")) && __count("start_loop") === 0;
    ${h.say("/goal make the tests pass until \\\"ALL GREEN\\\"")}
    const started = await __until(() => __calls.some((x) => x.cmd === "start_loop" && x.args.id === "c1" && x.args.prompt === "make the tests pass"
      && x.args.every === 0 && x.args.max === 50 && x.args.until === "ALL GREEN"));
    const bar = await __until(() => ["Working toward a goal", "run 1 of 50", "ALL GREEN"].every((t) => ((__q("#chat-loop-bar") || {}).textContent || "").includes(t)));
    const notSent = __count("send_chat") === 0;
    return { ok: refused && started && bar && notSent, detail: JSON.stringify({ refused, started, bar, notSent }) };` },
  { name: "the session tree lists forks and opens one, and forks from a node (axe clean)", cfg: { axe: true }, body: `
    ${h.axeScan}
    ${h.toChat}
    ${h.chatMenu("tree")}
    const dlg = await __until(() => __q("#session-tree") && __q('#session-tree [data-node="c7"]'));
    const rows = [...document.querySelectorAll("#session-tree [data-node]")].map((r) => r.dataset.node);
    const asked = __calls.some((x) => x.cmd === "chat_tree" && x.args.id === "c1");
    const here = (__q('#session-tree [data-node="c1"]') || {}).textContent || "";
    const marks = here.includes("This chat") && __q('#session-tree [data-node="c8"]').textContent.includes("Archived");
    const nested = !!__q('#session-tree [data-node="c1"] [data-node="c7"]');
    await scan("session tree");
    __q('#session-tree [data-node="c2"] .tree-open').click();
    const opened = await __until(() => !__q("#session-tree") && __calls.some((x) => x.cmd === "read_chat" && x.args.id === "c2"));
    ${h.chatMenu("tree")}
    await __until(() => __q('#session-tree [data-node="c2"] .tree-fork'));
    __q('#session-tree [data-node="c2"] .tree-fork').click();
    const forked = await __until(() => __calls.some((x) => x.cmd === "fork_chat" && x.args.id === "c2") && !__q("#session-tree")
      && __calls.some((x) => x.cmd === "read_chat" && x.args.id === "c9"));
    const r = { dlg: !!dlg, rows, asked, marks, nested, opened, forked, axe: found };
    return { ok: !!dlg && rows.join() === "c2,c1,c7,c8" && asked && marks && nested && forked && opened && !found.length, detail: JSON.stringify(r) };` },
  { name: "/tree opens the session tree", cfg: {}, body: `
    ${h.toChat}
    ${h.say("/tree")}
    const open = await __until(() => __q('#session-tree [data-node="c2"]'));
    return { ok: !!open && __count("send_chat") === 0, detail: JSON.stringify({ open: !!open }) };` },
  { name: "importing a CLI session opens it as a chat: the palette lists Claude Code and Codex sessions, one imported before opens its chat (axe clean)", cfg: { axe: true }, body: `
    ${h.axeScan}
    await practorum.openPalette(); await __until(() => __q("[cmdk-input]"));
    __set(__q("[cmdk-input]"), "import"); const act = await __until(() => __q('[data-cmd="import-sessions"]')); act.click();
    const listed = await __until(() => __q('#import-sessions [data-session="s1"]') && __q('#import-sessions [data-session="s2"]'));
    const shows = listed && __q('#import-sessions [data-session="s1"]').textContent.includes("fix the login bug") && __q('#import-sessions [data-session="s1"]').textContent.includes("/Users/me/repo");
    const again = listed && __q('#import-sessions [data-session="s2"] .session-import').textContent.includes("Open");
    __set(__q("#import-filter"), "styles"); const filtered = await __until(() => !__q('#import-sessions [data-session="s1"]') && __q('#import-sessions [data-session="s2"]'));
    __set(__q("#import-filter"), "");
    __q('#import-sessions [data-kind="codex"]').click();
    const codex = await __until(() => __q('#import-sessions [data-session="th-1"]') && __calls.some((x) => x.cmd === "list_cli_sessions" && x.args.kind === "codex"));
    await scan("import dialog");
    __q('#import-sessions [data-kind="claude-code"]').click();
    await __until(() => __q('#import-sessions [data-session="s1"] .session-import')); __q('#import-sessions [data-session="s1"] .session-import').click();
    const imported = await __until(() => __calls.some((x) => x.cmd === "import_cli_session" && x.args.kind === "claude-code" && x.args.path === "/Users/me/.claude/projects/-r/s1.jsonl")
      && !__q("#import-sessions") && __calls.some((x) => x.cmd === "read_chat" && x.args.id === "c1"));
    const r = { listed: !!listed, shows, again, filtered: !!filtered, codex: !!codex, imported, axe: found };
    return { ok: !!listed && shows && again && !!filtered && !!codex && imported && !found.length, detail: JSON.stringify(r) };` },
  { name: "an applied settings card leaves a receipt line in the chat: what changed and what was skipped",
    cfg: { chatTail: [{ event: "agent_message", text: h.card({ type: "setting", changes: [{ key: "textSize", value: "l" }, { key: "density", value: "compact" }] }) }] }, body: `
    ${h.toChat} await __until(() => __q(".rich-card .setting-apply"));
    const s = JSON.parse(localStorage.getItem("practorum.settings") || "{}"); s.density = "comfortable"; localStorage.setItem("practorum.settings", JSON.stringify(s));
    __q(".rich-card .setting-apply").click(); await __until(() => __q("#setting-confirm-apply")); __q("#setting-confirm-apply").click();
    const note = await __until(() => __calls.find((x) => x.cmd === "chat_note" && x.args.id === "c1"));
    const text = note ? note.args.text : "";
    const says = ["Text size", "Large", "Tool rows", "skipped"].every((w) => text.includes(w));
    __on["chat-changed"]({ payload: "c1" });
    const shown = await __until(() => [...document.querySelectorAll(".e-notice")].some((e) => e.textContent.includes("Text size")));
    await __sleep(100);
    const once = __count("chat_note") === 1;
    return { ok: says && shown && once, detail: JSON.stringify({ text, shown, once }) };` },
  { name: "chat details tag a setting that comes from the chat, and one that comes from Settings (axe clean)",
    cfg: { axe: true, storage: { "practorum.settings": JSON.stringify({ chat: { "claude-code": { effort: "high" } } }) } }, body: `
    ${h.axeScan}
    ${h.toChat} await __until(() => __q("#chat-auto")); __q("#chat-input").focus();
    const before = __q("#chat-auto").textContent;
    dispatchEvent(new KeyboardEvent("keydown", { key: "p", metaKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    await __until(() => __q("#chat-auto").textContent !== before);
    ${h.chatMenu("details")}
    const dlg = await __until(() => __q('#details-dialog [data-from]'));
    const from = (k) => (__q('#details-dialog [data-k="' + k + '"] [data-from]') || {}).dataset?.from;
    const tags = { model: from("Model"), effort: from("Effort"), autonomy: from("Agent may") };
    const text = (__q("#details-dialog") || {}).textContent || "";
    await scan("details");
    const ok = !!dlg && tags.model === "settings" && tags.effort === "settings" && tags.autonomy === "chat" && text.includes("This chat") && text.includes("Settings");
    return { ok: ok && !found.length, detail: JSON.stringify({ tags, before, axe: found }) };` },
];
