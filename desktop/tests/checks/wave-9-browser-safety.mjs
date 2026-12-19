// wave-9-browser-safety checks: the default export gets the helpers of ui-check.mjs and returns its checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
export const stub = `
    case "codex_retired": return cfg.codexRetired || [];`;

// open site/index.html in the Files panel (its preview: wave 3's /w3/agent page); seen: the frame's page reports, and
// "bare" once a page without the panel's script loaded
export const pages = {
  "/w9/bare": `<!doctype html><html><body><p>another port's page, without the panel's script</p><script>parent.postMessage({ testBare: 1 }, "*")</script></body></html>`,
};
const openHtml = (h) => `const seen = []; addEventListener("message", (e) => { const d = e.data || {};
      if (d.practorumPreview === 1 && d.kind === "page") seen.push(d.url); else if (d.testBare) seen.push("bare"); });
    ${h.runA} __q("#panel-files").click(); await __until(() => __q("#files-filter"));
    __set(__q("#files-filter"), "index"); await __until(() => __q('#files-list [data-path="site/index.html"]'));
    __q('#files-list [data-path="site/index.html"]').click();
    const frame = await __until(() => __q("#preview-html")), home = __cfg.previewBase + "/w3/agent";
    await __until(() => seen.includes(home), 5000);
    const away = __cfg.previewBase.replace("127.0.0.1", "localhost") + "/w9/bare";`;

const toBrowser = (h) => `${h.runA} ${h.shiftKey("B")} await __until(() => __q("#browser-url"));`;

export default (h) => [
  { name: "an https localhost address opens in the panel through the preview proxy; https elsewhere opens in the browser", cfg: { proxy: true }, body: `
    ${toBrowser(h)}
    __set(__q("#browser-url"), "https://localhost:8443/page"); await __sleep(20); __q("#browser-url").form.requestSubmit();
    await __until(() => __q("#browser-frame"));
    const call = __calls.find((x) => x.cmd === "preview_proxy")?.args?.target, src = __q("#browser-frame").getAttribute("src");
    const shown = await __until(() => __q("#browser-url").value === "https://localhost:8443/page");
    const box = __q("#browser-url"), frame = __q("#browser-frame"), origin = new URL(src).origin;
    const loaded = () => window.dispatchEvent(new MessageEvent("message", { origin, source: frame.contentWindow, data: { practorumPreview: 1, kind: "page", url: origin + "/page", title: "Page" } }));
    box.focus(); __set(box, "https://192.168.1.5:8443/"); await __sleep(20); loaded(); await __sleep(50);
    const kept = box.value === "https://192.168.1.5:8443/";   // the page has loaded while the next address is typed
    box.form.requestSubmit();
    const lan = await __until(() => __calls.filter((x) => x.cmd === "preview_proxy").length === 1 && window.__opened.includes("https://192.168.1.5:8443/"));
    return { ok: call === "https://localhost:8443/page" && src.startsWith(__cfg.previewBase) && shown && kept && lan,
             detail: JSON.stringify({ call, src, shown, kept, lan, cmds: __calls.map((x) => x.cmd).slice(-6) }) };` },
  { name: "after a page load the view's left shells are taken back at once, without showing the Terminal panel", cfg: {}, body: `
    sessionStorage.setItem("practorum.pty:/demo:1", "7"); window.__ptyAttach = { recent: "left\\r\\n", seq: 1 };
    ${h.runA}
    const attached = await __until(() => __calls.some((x) => x.cmd === "pty_attach" && x.args.id === 7), 5000);
    const loaded = __count("pty_page_loaded"), hidden = !__q("#terminal") || !__q("#terminal").offsetParent, opened = __count("pty_open");
    return { ok: attached && loaded === 1 && hidden && opened === 0, detail: JSON.stringify({ attached, loaded, hidden, opened }) };` },
  { name: "a kitty keyboard code split across two output chunks still turns Shift+Enter into ESC[13;2u", cfg: {}, body: `
    ${h.runA} __key(document.body, "j", true);
    const ta = await __until(() => __q("#terminal textarea"), 5000); ta.focus();
    await __until(() => __count("pty_open") === 1 && __on["pty-output"], 5000);
    const shiftEnter = () => ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", keyCode: 13, shiftKey: true, bubbles: true, cancelable: true }));
    const writes = () => __calls.filter((x) => x.cmd === "pty_write").map((x) => x.args.data);
    const out = (data) => __on["pty-output"]({ payload: { id: 7, data } });
    out("ready \\x1b[>"); out("1u"); await __sleep(50); shiftEnter(); await __until(() => writes().length === 1);
    out("\\x1b[<"); out("u"); await __sleep(50); shiftEnter(); await __until(() => writes().length === 2);
    return { ok: writes().join() === ["\\x1b[13;2u", "\\r"].join(), detail: JSON.stringify({ writes: writes() }) };` },
  { name: "PDF find in a PDF whose text the first batch carried only in part asks the core, which reads every page", cfg: { files: ["long.pdf"] }, body: `
    const core = __TAURI__.core, real = core.invoke, PNG = "${h.PNG1}";
    core.invoke = (cmd, args) => {
      if (cmd === "render_pdf") { __calls.push({ cmd, args }); return Promise.resolve({ pages: [PNG, PNG], from: 0, total: 3000, texts: ["page one", "page two"], cut: true }); }
      if (cmd === "find_in_pdf") { __calls.push({ cmd, args }); return Promise.resolve(args.query.toLowerCase() === "zebra" ? [{ page: 2500, text: "far in the zebra part" }] : []); }
      return real(cmd, args); };
    ${h.runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="long.pdf"]'));
    __q('#files-list [data-path="long.pdf"]').click(); await __until(() => __q("#preview-pdf .pdf-page"));
    __q("#files").dispatchEvent(new KeyboardEvent("keydown", { key: "f", metaKey: true, bubbles: true, cancelable: true }));
    const input = await __until(() => __q("#pdf-find input")); __set(input, "Zebra");
    const listed = await __until(() => [...document.querySelectorAll("#pdf-find .pdf-hit")].map((b) => b.dataset.page + ":" + b.textContent).join() === "2500:Page 2501 · far in the zebra part");
    const asked = __calls.filter((x) => x.cmd === "find_in_pdf").map((x) => x.args.query + "@" + x.args.path);
    __set(input, "page one"); const none = await __until(() => __q("#pdf-find-count").textContent === "0 pages");
    return { ok: listed && asked.at(-1) === "Zebra@long.pdf" && asked.length === 1 && none, detail: JSON.stringify({ listed, asked, none, hits: __q("#pdf-find").textContent }) };` },
  { name: "PDF find keeps the current query's pages when an older query's answer comes later", cfg: { files: ["long.pdf"] }, body: `
    const core = __TAURI__.core, real = core.invoke, PNG = "${h.PNG1}";
    let release; const slow = new Promise((r) => { release = r; });
    core.invoke = (cmd, args) => {
      if (cmd === "render_pdf") return Promise.resolve({ pages: [PNG, PNG], from: 0, total: 3000, texts: ["page one", "page two"], cut: true });
      if (cmd === "find_in_pdf") { __calls.push({ cmd, args });
        return args.query === "zeb" ? slow.then(() => []) : Promise.resolve([{ page: 2500, text: "far in the zebra part" }]); }
      return real(cmd, args); };
    ${h.runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="long.pdf"]'));
    __q('#files-list [data-path="long.pdf"]').click(); await __until(() => __q("#preview-pdf .pdf-page"));
    __q("#files").dispatchEvent(new KeyboardEvent("keydown", { key: "f", metaKey: true, bubbles: true, cancelable: true }));
    const input = await __until(() => __q("#pdf-find input")); __set(input, "zeb");
    await __until(() => __count("find_in_pdf") === 1); __set(input, "zebra");
    const listed = await __until(() => __q("#pdf-find-count").textContent === "1 page");
    release(); await slow; await __sleep(150);   // the older answer has come: it must not take the list's place
    const kept = __q("#pdf-find-count").textContent;
    return { ok: listed && kept === "1 page", detail: JSON.stringify({ listed, kept, asked: __calls.filter((x) => x.cmd === "find_in_pdf").map((x) => x.args.query) }) };` },
  { name: "an HTML file preview that went to a bare port's page (no panel script there) shows its file again", cfg: { files: ["site/index.html"] }, body: `
    ${openHtml(h)}
    frame.contentWindow.postMessage({ testGo: away }, "*");
    const left = await __until(() => seen.includes("bare"), 5000);
    const back = await __until(() => seen.lastIndexOf(home) > seen.indexOf("bare"), 6000);
    return { ok: left && back, detail: JSON.stringify({ seen }) };` },
  { name: "a saved Codex model past its retirement shows as its catalog upgrade in Settings", cfg: { codexModels: [["gpt-new", "GPT-New"]], codexRetired: [["gpt-old", "gpt-new"]],
      settings: { chat: { codex: { model: "gpt-old" } } } }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="chats"]')); __q('[data-tab="chats"]').click();
    const sel = await __until(() => __q("#chat-codex-model"));
    const shown = await __until(() => __q("#chat-codex-model").textContent.includes("GPT-New"));
    return { ok: !!sel && !!shown && __count("codex_retired") === 1, detail: JSON.stringify({ text: sel && sel.textContent, asked: __count("codex_retired") }) };` },
  { name: "a connector whose sign-in could not be renewed during a run shows the sign-in error panel with Retry", cfg: {}, body: `
    const srv = { linear: { type: "http", url: "https://mcp.linear.app/mcp", oauth: true, auth: "expired",
      oauth_error: { step: "refresh", status: null, message: "linear: the sign-in has expired; sign in again", at: 1 } } };
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => {
      if (c === "read_connectors") return { mcpServers: JSON.parse(JSON.stringify(srv)) };
      if (c === "connect_connector") { __calls.push({ cmd: c, args }); return null; }
      return orig(c, args); };
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="connectors"]')); __q('[data-tab="connectors"]').click();
    const panel = await __until(() => __q('[data-name="linear"] .oauth-error')?.textContent, 5000);
    const expired = __q('[data-name="linear"] .conn-auth')?.dataset.auth;
    __q('[data-name="linear"] .oauth-retry').click(); const retried = await __until(() => __count("connect_connector") === 1);
    return { ok: !!panel && panel.includes("renewing the sign-in") && panel.includes("sign in again") && expired === "expired" && retried,
             detail: JSON.stringify({ panel, expired, retried }) };` },
];
