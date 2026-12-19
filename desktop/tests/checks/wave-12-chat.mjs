// wave-12-chat checks: the default export gets the helpers of ui-check.mjs and returns its checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.

// the core's page server (charts.rs) stands in as the test preview server's /__page route, which serves what the URL holds
// (a wrapper page whose policy lets its one frame load only the chart, as charts.rs serves it)
export const pages = { "/w12-landing": "<script>top.postMessage('arrived ' + new URLSearchParams(location.search).get('from'), '*')</script>" };

export const stub = `case "background_loops": return !!window.__bgLoops;
case "set_background_loops": window.__bgLoops = args.on; return args.on;
case "chart_page": { const inner = cfg.previewBase + "/__page?doc=" + encodeURIComponent(args.html);
  const wrap = '<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src \\'none\\'; style-src \\'unsafe-inline\\'; frame-src ' + cfg.previewBase + '/__page">'
    + '<style>html,body{margin:0;height:100%}iframe{border:0;width:100%;height:100%}</style><iframe title="chart" sandbox="allow-scripts" src="' + inner.replace(/"/g, "&quot;") + '"></iframe>';
  return cfg.previewBase + "/__page?doc=" + encodeURIComponent(wrap); }`;

// in an open chat: send "x" and return the send_chat call's args
const SEND = `const send = async () => { __set(__q("#chat-input"), "x"); await __sleep(20); const n = __count("send_chat"); __key(__q("#chat-input"), "Enter");
  await __until(() => __count("send_chat") === n + 1); return __calls.filter((x) => x.cmd === "send_chat").pop().args; };`;

// a 200-line file for read_file, so a line far down needs a scroll
const LONG_FILE = `const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (cmd, args) => cmd === "read_file" && !args.path.endsWith(".md")
  ? (__calls.push({ cmd, args }), Array.from({ length: 200 }, (_, i) => "line " + (i + 1)).join("\\n") + "\\n") : orig(cmd, args);`;
// the shown preview's scroller: where line n of the text is, against the scroller's visible top and bottom
const LINE_SEEN = `const seen = (n) => { const mark = __q("#preview-line-mark"), box = mark && mark.closest(".overflow-auto");
  if (!mark || !box) return false; const m = mark.getBoundingClientRect(), b = box.getBoundingClientRect();
  return mark.dataset.line === String(n) && m.top >= b.top && m.bottom <= b.bottom; };
  const where = () => { const marks = [...document.querySelectorAll(".preview-line-mark")].map((mark) => { const box = mark.closest(".overflow-auto"), m = mark.getBoundingClientRect(), b = box.getBoundingClientRect();
    return { line: mark.dataset.line, mark: [m.top, m.bottom], box: [b.top, b.bottom], scroll: [box.scrollTop, box.scrollHeight, box.clientHeight] }; }); return { marks }; };`;

// a reply with one scripted chart card
// a scripted chart runs only on a click (script-chart.tsx)
const RUN = `await __until(() => __q(".script-run")); __q(".script-run").click();`;
const SCRIPT_CARD = (script, extra = {}) => [{ event: "agent_message", text: "Here:\n\n```practorum-card\n" + JSON.stringify({ type: "script", title: "Builds", html: "<div id=c></div>", data: { n: [3, 5, 2] }, script, ...extra }) + "\n```" }, { event: "turn_done" }];
const DRAW = "const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); s.setAttribute('width', '120'); s.setAttribute('height', '60'); data.n.forEach((v, i) => { const r = document.createElementNS('http://www.w3.org/2000/svg', 'rect'); r.setAttribute('x', i * 30); r.setAttribute('y', 60 - v * 10); r.setAttribute('width', 20); r.setAttribute('height', v * 10); s.appendChild(r); }); document.getElementById('c').appendChild(s);";
// what the frame reports back to the check (its messages to the parent)
const HEARD = `window.__heard = []; addEventListener("message", (e) => { if (typeof e.data === "string") __heard.push(e.data); });`;

// paste into the chat box: an event with these clipboard types; returns whether the page let the default paste run
const PASTE = `const paste = (el, types) => { const dt = new DataTransfer(); for (const [k, v] of Object.entries(types)) dt.setData(k, v);
  el.focus(); const e = new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }); el.dispatchEvent(e); return !e.defaultPrevented; };`;

export default (h) => [
  { name: "pasted rich text lands in the chat box as Markdown; plain text and styled-only text paste as they are", cfg: {}, body: `
    ${PASTE} ${h.toChat} const box = await __until(() => __q("#chat-input"));
    const html = '<h2>Plan</h2><p>Use <b>bold</b>, <i>care</i> and <code>npm test</code>, see <a href="https://example.com/x">the docs</a>.</p>'
      + '<ul><li>one</li><li>two<ul><li>deep</li></ul></li></ul><ol><li>first</li></ol><blockquote>quoted</blockquote><pre>a &lt; b\\n  c</pre>'
      + '<table><tr><th>k</th><th>v</th></tr><tr><td>a</td><td>1</td></tr></table><a href="javascript:alert(1)">bad</a><script>x()</script>';
    const native = paste(box, { "text/html": html, "text/plain": "Plan Use bold" });
    await __until(() => box.value.includes("first"));
    const want = ["## Plan", "Use **bold**, *care* and \`npm test\`, see [the docs](https://example.com/x).", "- one", "- two", "  - deep", "1. first",
      "> quoted", "\`\`\`\\na < b\\n  c\\n\`\`\`", "| k | v |", "| --- | --- |", "| a | 1 |"];
    const got = box.value, missing = want.filter((w) => !got.includes(w)), unsafe = got.includes("javascript:") || got.includes("x()");
    __set(box, ""); await __sleep(20);
    const plain = paste(box, { "text/plain": "just text" });
    const styled = paste(box, { "text/html": '<span style="color:red">just</span> <span>text</span>', "text/plain": "just text" });
    return { ok: !native && !missing.length && !unsafe && got.includes("bad") && plain && styled, detail: JSON.stringify({ missing, unsafe, plain, styled, got }) };` },
  { name: "a Google Docs paste is not all bold, and sub-items under a numbered item nest under it", cfg: {}, body: `
    ${PASTE} ${h.toChat} const box = await __until(() => __q("#chat-input"));
    const items = Array.from({ length: 10 }, (_, i) => "<li><p>n" + (i + 1) + "</p>" + (i === 0 || i === 9 ? "<ul><li>sub" + (i + 1) + "</li></ul>" : "") + "</li>").join("");
    const html = '<meta charset="utf-8"><b style="font-weight:normal;" id="docs-internal-guid-1a2b"><p dir="ltr"><span>Hello</span> <b>world</b></p><ol>' + items + '</ol></b>';
    paste(box, { "text/html": html, "text/plain": "Hello world" });
    await __until(() => box.value.includes("n10"));
    const got = box.value, want = ["Hello **world**", "1. n1\\n   - sub1", "10. n10\\n    - sub10"], missing = want.filter((w) => !got.includes(w));
    return { ok: !missing.length && !got.startsWith("**"), detail: JSON.stringify({ missing, got }) };` },
  { name: "loops keep running when the app is closed only once the user turns it on in Settings › Chats, with the engine location set there", cfg: { settings: { practorumHome: "/eng" } }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="chats"]').click();
    const sw = await __until(() => __q("#set-background-loops")); await __until(() => __count("background_loops") > 0);
    const offAtFirst = __sw("#set-background-loops") === "false" && !__calls.some((x) => x.cmd === "set_background_loops");
    sw.click(); const on = await __until(() => __calls.some((x) => x.cmd === "set_background_loops" && x.args.on === true && x.args.home === "/eng"));
    const shownOn = await __until(() => __sw("#set-background-loops") === "true");
    sw.click(); const off = await __until(() => __calls.some((x) => x.cmd === "set_background_loops" && x.args.on === false));
    return { ok: offAtFirst && on && shownOn && off, detail: JSON.stringify({ offAtFirst, on, shownOn, off }) };` },
  { name: "a scripted chart runs in a locked frame: its script draws, and PNG and HTML downloads work", cfg: { chatCwd: "/demo", chatTail: SCRIPT_CARD(DRAW) }, body: `
    ${h.toChat} ${RUN} const fr = await __until(() => __q("iframe.script-view"));
    const sandbox = fr && fr.getAttribute("sandbox"), page = __calls.find((x) => x.cmd === "chart_page");
    const saves = () => __calls.filter((x) => x.cmd === "save_download").map((x) => x.args);
    await __until(() => fr.dataset.loaded === "1");
    __q(".script-png").click(); const gotPng = await __until(() => saves().length === 1, 5000);
    const png = saves()[0] || {};
    __q(".script-html").click(); await __until(() => saves().length === 2); const html = new TextDecoder().decode(new Uint8Array((saves()[1] || {}).bytes || []));
    return { ok: sandbox === "allow-scripts" && !!page && gotPng && png.name === "builds.png" && JSON.stringify((png.bytes || []).slice(0, 4)) === "[137,80,78,71]"
               && (saves()[1] || {}).name === "builds.html" && html.includes("data.n.forEach") && html.includes("Content-Security-Policy"),
             detail: JSON.stringify({ sandbox, page: !!page, gotPng, png: png.name, html: html.length }) };` },
  { name: "a scripted chart reaches no network, no app and no bridge", cfg: { chatCwd: "/demo", chatTail: SCRIPT_CARD(
      "const say = (m) => top.postMessage(m, '*');"
      + "fetch('/data.json').then(() => say('net-ok'), () => say('net-blocked'));"
      + "document.addEventListener('securitypolicyviolation', (e) => say('ws-refused-' + e.effectiveDirective));"
      + "try { const w = new WebSocket(location.origin.replace('http', 'ws') + '/'); w.onopen = () => say('ws-open'); } catch (e) { say('ws-refused-throw'); }"
      + "try { parent.document.title; say('parent-ok'); } catch (e) { say('parent-blocked'); }"
      + "say(window.__TAURI__ || window.__TAURI_INTERNALS__ || window.ipc ? 'bridge-ok' : 'bridge-none');"
      + "say(typeof RTCPeerConnection === 'undefined' && typeof webkitRTCPeerConnection === 'undefined' ? 'rtc-none' : 'rtc-ok');") }, body: `
    ${HEARD} ${h.toChat} ${RUN}
    const all = await __until(() => ["net-", "ws-", "parent-", "bridge-", "rtc-"].every((k) => __heard.some((m) => m.startsWith(k))), 5000);
    await __sleep(300);   // a WebSocket refused by the policy fails a moment later; nothing may arrive
    return { ok: all && ["net-blocked", "parent-blocked", "bridge-none", "rtc-none"].every((m) => __heard.includes(m)) && __heard.some((m) => m.startsWith("ws-refused"))
               && !__heard.some((m) => ["net-ok", "parent-ok", "ws-open", "bridge-ok"].includes(m)),
             detail: JSON.stringify(__heard) };` },
  { name: "a scripted chart cannot navigate its frame anywhere: the request is refused before it is sent", cfg: { chatCwd: "/demo", chatTail: SCRIPT_CARD(
      "setTimeout(() => { location.href = '/w12-landing?from=chart'; }, 50);") }, body: `
    ${HEARD} ${h.toChat} ${RUN} await __until(() => __q("iframe.script-view")?.dataset.loaded === "1");
    await __sleep(1500);   // the chart has tried; a page that loaded would have said so by now
    const chart = __heard.filter((m) => m.startsWith("arrived"));
    const ctl = document.createElement("iframe"); ctl.src = __cfg.previewBase + "/w12-landing?from=control"; document.body.appendChild(ctl);
    const control = await __until(() => __heard.includes("arrived control"), 5000);   // the landing page does say it when it loads
    ctl.remove();
    return { ok: control && !chart.length, detail: JSON.stringify({ heard: __heard, control }) };` },
  { name: "a scripted chart over the size cap is refused and never served", cfg: { chatCwd: "/demo", chatTail: SCRIPT_CARD("/*" + "x".repeat(300000) + "*/") }, body: `
    ${h.toChat} const bad = await __until(() => __q(".rich-card-bad"));
    return { ok: !!bad && bad.textContent.includes("256 KB") && !__calls.some((x) => x.cmd === "chart_page") && !__q("iframe.script-view"),
             detail: JSON.stringify({ bad: bad && bad.textContent.slice(-120) }) };` },
  { name: "a Codex chat with a session can break its context down too", cfg: { chatCwd: "/demo",
      chatTail: [{ event: "usage", input_tokens: 9, output_tokens: 3, context_tokens: 9000, context_window: 258400 }, { event: "turn_done" }] }, body: `
    __chats.c1.engine = "codex"; __chats.c1.session = "01a27169-c82b-74e0-a6ed-6d18743be034"; ${h.toChat}
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="context"]')); __q('[data-tool="context"]').click();
    const btn = await __until(() => __q("#context-breakdown")); if (btn) __q("#context-breakdown").click();
    const asked = await __until(() => __calls.some((x) => x.cmd === "chat_tool" && x.args.tool === "context"));
    return { ok: !!btn && asked, detail: JSON.stringify({ btn: !!btn, asked, dlg: (__q("#usage-dialog") || {}).textContent }) };` },
  { name: "the side chat acts at the chat's level and says so; it cannot start agents, ask or leave work running", cfg: { settings: { chat: { "claude-code": { autonomy: "low" } } } }, body: `
    ${h.toChat} await __until(() => __q("#chat-input"));
    __q("#chat-side").click(); await __until(() => __q("#side-input"));
    __set(__q("#side-input"), "fix the typo"); await __sleep(20); __q("#side-send").click();
    const sent = await __until(() => __calls.find((x) => x.cmd === "side_chat"));
    const about = (__q("#side-chat") || {}).textContent || "";
    return { ok: !!sent && sent.args.autonomy === "low" && about.includes("at this chat's level") && !about.includes("cannot change files"),
             detail: JSON.stringify({ args: sent && sent.args, about: about.slice(0, 200) }) };` },
  { name: "a side question in an undecided folder asks to trust it, as the chat's first turn does; the answer is saved and the question asked", cfg: { chatCwd: "/demo" }, body: `
    const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (cmd, args) => {
      if (cmd === "side_chat" && !__calls.some((x) => x.cmd === "set_folder_trust")) { __calls.push({ cmd, args }); throw "trust-needed:/demo"; }
      return orig(cmd, args); };
    ${h.toChat} __q("#chat-side").click(); await __until(() => __q("#side-input"));
    __set(__q("#side-input"), "what is here?"); await __sleep(20); __q("#side-send").click();
    // the core asks natively (the check's answer: Trust), then the question goes again
    const asked = await __until(() => __calls.some((x) => x.cmd === "set_folder_trust")), again = await __until(() => __count("side_chat") === 2);
    const t = (__calls.find((x) => x.cmd === "set_folder_trust") || {}).args || {}, q = __calls.filter((x) => x.cmd === "side_chat").pop().args.question;
    return { ok: asked && t.folder === "/demo" && t.trusted === true && again && q === "what is here?", detail: JSON.stringify({ asked, t, again, q }) };` },
  { name: "the side chat takes images and files: chips, the secret stop with a reason, and the files shown on the question", cfg: { pick: ["/tmp/shot.png", "/tmp/notes.txt"] }, body: `
    const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (cmd, args) => {
      if (cmd === "side_chat" && !(args || {}).allowSecrets && (args.attachments || []).length > 1) { __calls.push({ cmd, args }); throw "secret-scan: possible secret in notes.txt:2 (GitHub token). Nothing was attached. Remove it, or go on with a reason."; }
      if (cmd === "side_chat") { __calls.push({ cmd, args }); window.__side = [...(window.__side || []), { event: "user", text: args.question, attachments: args.attachments }, { event: "agent_message", text: "a cat" }, { event: "turn_done" }]; return null; }
      return orig(cmd, args); };
    ${h.toChat} __q("#chat-side").click(); await __until(() => __q("#side-input"));
    __q("#side-attach").click(); const chips = await __until(() => document.querySelectorAll("#side-chat .side-file").length === 2);
    __set(__q("#side-input"), "what is in it?"); await __sleep(20); __q("#side-send").click();
    const stop = await __until(() => __q("#secret-stop") && (__q("#secret-what") || {}).textContent.includes("notes.txt:2"));
    const kept = document.querySelectorAll("#side-chat .side-file").length === 2;   // a refused file must not cost the question
    __set(__q("#secret-reason"), "a revoked test token"); await __sleep(20); __q("#secret-go").click();
    const sent = await __until(() => __calls.some((x) => x.cmd === "side_chat" && x.args.allowSecrets === "a revoked test token" && x.args.attachments.length === 2));
    const shown = await __until(() => [...document.querySelectorAll("#side-chat .side-q .side-q-file")].map((e) => e.textContent).join(",") === "shot.png,notes.txt");
    const cleared = !document.querySelectorAll("#side-chat .side-file").length;
    return { ok: chips && stop && kept && sent && shown && cleared, detail: JSON.stringify({ chips, stop, kept, sent, shown, cleared }) };` },
  { name: "a goal's spend limit is set in Settings › Chats and goes with each /goal; a bad value is refused", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="chats"]').click(); await __until(() => __q("#set-goal-usd"));
    const saved = () => JSON.parse(localStorage.getItem("practorum.settings") || "{}").goalUsd;
    const field = __q("#set-goal-usd"), shown = field.placeholder;
    __set(field, "0"); field.focus(); field.blur();
    const refused = await __until(() => document.body.textContent.includes("from 0.5 to 1000")) && saved() === undefined;
    __set(field, "7.5"); field.focus(); field.blur(); const kept = await __until(() => saved() === 7.5);
    ${h.toChat} ${h.say("/goal ship it until DONE")}
    const sent = await __until(() => __calls.some((x) => x.cmd === "start_loop" && x.args.maxUsd === 7.5));
    return { ok: shown === "20" && refused && kept && sent, detail: JSON.stringify({ shown, refused, kept, sent, saved: saved() }) };` },
  { name: "Task n in a chat a track started is a chip in the Chat view too; it opens the task in its track", cfg: { ...h.WS_CFG, chatTail: [{ event: "agent_message", text: "Done with Task 2; Task 9 is not ours." }, { event: "turn_done" }] }, body: `
    __chats.c1.shared_from = "w1"; ${h.toChat}
    const chip = await __until(() => __q('#chat-view .task-chip[data-task="t2"], .task-chip[data-task="t2"]')), ghost = !!__q('.task-chip[data-task="t9"]');
    chip.click(); const row = await __until(() => __q('.ws-task[data-id="t2"][data-highlight]'));
    const tab = __q('[data-tab="ws-tasks"]')?.getAttribute("aria-selected");
    return { ok: !!row && !ghost && tab === "true", detail: JSON.stringify({ row: !!row, ghost, tab }) };` },
  ...[false, true].map((calm) => ({ name: "a path:line in a reply opens the file at that line, marked, and the same file at another line scrolls there" + (calm ? ", with Reduce motion on too" : ""), cfg: { calm, chatCwd: "/demo", chatTail: [{ event: "agent_message",
      text: "See \`src/lib/util.ts:150\` and then \`src/lib/util.ts:20\`." }, { event: "turn_done" }] }, body: `
    ${LONG_FILE} ${LINE_SEEN} ${h.toChat}
    await __until(() => __q('.ref-link[data-path="src/lib/util.ts"]'));
    const refs = document.querySelectorAll('.ref-link[data-path="src/lib/util.ts"]'); refs[0].click();
    const at150 = await __until(() => seen(150));
    refs[1].click(); const at20 = await __until(() => seen(20));
    return { ok: at150 && at20, detail: JSON.stringify({ at150, at20, mark: __q("#preview-line-mark")?.dataset.line, ...(at20 ? {} : where()) }) };` })),
  { name: "a chat reopens with the reasoning effort it was last sent with", cfg: { settings: { chat: { "claude-code": { model: "", effort: "high" } } } }, body: `
    __chats.c1.effort = "low";   // what send_chat kept in the chat's meta
    ${SEND} ${h.toChat} await __until(() => __q("#chat-model")); const sent = (await send()).effort;
    return { ok: sent === "low", detail: JSON.stringify({ sent }) };` },
  { name: "a kept effort the chat's engine does not offer falls back to the Settings default", cfg: { settings: { chat: { "claude-code": { model: "", effort: "high" } } } }, body: `
    __chats.c1.effort = "turbo";
    ${SEND} ${h.toChat} await __until(() => __q("#chat-model")); const sent = (await send()).effort;
    return { ok: sent === "high", detail: JSON.stringify({ sent }) };` },
];
