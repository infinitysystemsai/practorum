// wave-13-browser checks: the default export gets the helpers of ui-check.mjs and returns its checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
export const stub = `
    case "app_for_link": if (/^ssh:/.test(args.url)) throw "ssh: links are not opened from a page"; return "Visual Studio Code";
    case "open_app_link": (window.__appLinks = window.__appLinks || []).push(args.url); return null;
    case "make_document": if (!args.overwrite && (window.__made = (window.__made || 0) + 1) === 1) throw "exists:" + args.path.replace(/\\.json$/, ""); return args.path.replace(/\\.json$/, "");
    case "preview_import_cookies": if (cfg.importError) throw cfg.importError; return 2;`;

// more preview pages, served by the harness's preview server
export const pages = {
  "/w13/applink": `<!doctype html><html><head><script src="/__practorum/agent.js"></script><title>App links</title></head><body>
<a id="app" href="vscode://file/src/x.ts">Open in the editor</a> <a id="ssh" href="ssh://deploy@prod">Shell</a>
<script>addEventListener("message", (e) => { if (e.data && e.data.testClick) document.querySelector(e.data.testClick).click() })</script></body></html>`,
  // B11: sets a cookie, loads again, and says what document.cookie held on the second load
  "/w13/cookie": `<!doctype html><html><head><script src="/__practorum/agent.js"></script><title>Cookie page</title></head><body><script>
if (!location.search) { document.cookie = "w13=yes; path=/w13"; location.replace(location.pathname + "?again") }
else parent.postMessage({ w13cookie: document.cookie }, "*")
</script></body></html>`,
  "/w13/where": `<!doctype html><html><head><script src="/__practorum/agent.js"></script></head><body><script>
parent.postMessage({ w13where: location.search + location.hash }, "*")
</script></body></html>`,
};

const toBrowser = (h) => `${h.runA} ${h.shiftKey("B")} await __until(() => __q("#browser-url"));`;
const open = (url) => `__set(__q("#browser-url"), ${url}); await __sleep(20); __q("#browser-url").form.requestSubmit();`;

export default (h) => [
  { name: "B11: a cookie a preview page sets is there after it loads again (the panel's frame is third-party to the app)", cfg: { proxy: true }, body: `
    // the page on localhost inside the app on 127.0.0.1: another site, as the 127.0.0.1 frame is inside tauri://localhost
    __cfg.previewBase = __cfg.previewBase.replace("127.0.0.1", "localhost");
    let got = null; addEventListener("message", (e) => { if (e.data && "w13cookie" in e.data) got = e.data.w13cookie; });
    ${toBrowser(h)} ${open('"http://localhost:5173/w13/cookie"')}
    await __until(() => got !== null, 5000);
    return { ok: got === "w13=yes", detail: JSON.stringify({ got }) };` },
  { name: "B11: the panel's load carries the proxy's pass, and the page never sees it in its address", cfg: { proxy: true, proxyPass: "ab12" }, body: `
    let got = null; addEventListener("message", (e) => { if (e.data && "w13where" in e.data) got = e.data.w13where; });
    ${toBrowser(h)} ${open('"http://localhost:5173/w13/where"')}
    await __until(() => got !== null, 5000);
    const src = __q("#browser-frame").getAttribute("src"), url = __q("#browser-url").value;
    return { ok: got === "" && src.endsWith("/w13/where?__practorum_pass=ab12") && url === "http://localhost:5173/w13/where", detail: JSON.stringify({ got, src, url }) };` },
  { name: "13-5: importing a site's cookies asks the core for that site only, and a refusal imports and reloads nothing", cfg: { proxy: true }, body: `
    ${toBrowser(h)}
    const menu = async () => { __q("#browser-more").click(); return await __until(() => __q('[data-act="import-chrome"]')); };
    await menu(); const item = __q('[data-act="import-chrome"]'), off = item.getAttribute("aria-disabled") === "true" || item.hasAttribute("data-disabled");
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); await __until(() => !__q('[data-act="import-chrome"]'));
    ${open('"http://localhost:5173/page"')} await __until(() => __q("#browser-frame"));
    __cfg.importError = "not imported: the user did not agree";
    const before = __q("#browser-frame");
    await menu(); __q('[data-act="import-chrome"]').click();
    await __until(() => __count("preview_import_cookies") === 1); await __sleep(150);
    const quiet = __q("#browser-frame") === before && !/Could not import/.test(document.body.textContent);
    __cfg.importError = null;
    await menu(); __q('[data-act="import-safari"]').click();
    await __until(() => __count("preview_import_cookies") === 2);
    const args = __calls.filter((x) => x.cmd === "preview_import_cookies").map((x) => x.args);
    const told = await __until(() => /Imported 2 cookies for localhost/.test(document.body.textContent));
    const reloaded = await __until(() => __q("#browser-frame") !== before);
    return { ok: off && quiet && JSON.stringify(args) === JSON.stringify([{ browser: "chrome", site: "localhost" }, { browser: "safari", site: "localhost" }]) && told && reloaded,
      detail: JSON.stringify({ off, quiet, args, told, reloaded }) };` },
  { name: "ports: a dev server that answers with JSON is listed under APIs, apart from the pages, in the list and on a new tab", cfg: { ports: [
      { port: 5173, pid: 1, process: "node", title: "Vite App", api: false }, { port: 8000, pid: 2, process: "python3", title: "", api: true }] }, body: `
    ${toBrowser(h)}
    const blank = await __until(() => __q('#browser-blank [data-port="8000"]'));
    const groups = [...__q("#browser-blank").querySelectorAll("section")].map((x) => x.getAttribute("aria-label") + ":" + [...x.querySelectorAll("[data-port]")].map((b) => b.dataset.port).join(","));
    __q("#browser-ports").click(); await __until(() => __q("#browser-ports-list"));
    const list = __q("#browser-ports-list"), head = list.querySelector("#ports-apis"), api = list.querySelector('.port-row[data-port="8000"]');
    const after = head && api && (head.compareDocumentPosition(api) & Node.DOCUMENT_POSITION_FOLLOWING) && !!list.querySelector('.port-row[data-port="5173"]')
      && (api.compareDocumentPosition(list.querySelector('.port-row[data-port="5173"]')) & Node.DOCUMENT_POSITION_PRECEDING);
    const label = api && /JSON|API/.test(api.textContent);
    return { ok: !!blank && JSON.stringify(groups).includes('"Running on this Mac:5173"') && JSON.stringify(groups).includes('"APIs on this Mac:8000"') && !!after && label,
      detail: JSON.stringify({ groups, after: !!after, label, text: list.textContent }) };` },
  { name: "13-1: a dev server the agent's shell starts during a turn opens in a panel tab by itself, as the agent's tab; an old one does not", cfg: { proxy: true, chatCwd: "/demo", chatRunning: true, chatTail: [
      { event: "tool_call", id: "b0", name: "Bash", detail: "npm run dev", ok: true, output: "Local: http://localhost:4000/" }] }, body: `
    ${h.toChat} await __until(() => __q(".e-tool_call")); await __sleep(400);
    const quiet = !__q("#browser-frame") && __count("preview_proxy") === 0;
    __chats.c1.messages.push({ event: "tool_call", id: "b2", name: "Bash", detail: "curl http://localhost:8000/api/health", ok: true, output: "ok" },
      { event: "tool_call", id: "b1", name: "Bash", detail: "npm run dev" },
      { event: "tool_result", id: "b1", ok: true, output: "  VITE v6  ready\\n  ➜  Local:   http://localhost:5173/\\n" });
    const opened = await __until(() => __q("#browser-frame") && __q("#browser-url").value === "http://localhost:5173/", 5000);
    const agent = !!__q('.browser-tab[data-agent="true"]') && document.querySelectorAll(".browser-tab").length === 1;
    const once = __calls.filter((x) => x.cmd === "preview_proxy").map((x) => x.args.target);
    return { ok: quiet && opened && agent && JSON.stringify(once) === '["http://localhost:5173/"]', detail: JSON.stringify({ quiet, opened, agent, once }) };` },
  { name: "13-2: 4K and a Custom device size (kept for next time); a port can be renamed, and the name stays", cfg: { proxy: true, ports: [{ port: 5173, pid: 1, process: "node", title: "Vite App" }] }, body: `
    ${toBrowser(h)} ${open('"http://localhost:5173/page"')} await __until(() => __q("#browser-frame"));
    const pick = async (k) => { __q("#browser-device").click(); (await __until(() => __q('[data-device="' + k + '"]'))).click(); await __sleep(50); };
    await pick("uhd"); const uhd = __q(".browser-viewport").dataset.size;
    await pick("custom"); const w = await __until(() => __q("#device-w"));
    __set(w, "500"); __set(__q("#device-h"), "700"); await __sleep(50);
    const custom = __q(".browser-viewport").dataset.size;
    __set(w, "5"); await __sleep(50); const clamped = __q(".browser-viewport").dataset.size;
    const kept = JSON.parse(localStorage.getItem("practorum.browser.device") || "{}");
    const keptDevice = kept.device === "custom";
    __q("#browser-ports").click(); await __until(() => __q('.port-row[data-port="5173"]'));
    __q('.port-row[data-port="5173"] .port-rename').click();
    const field = await __until(() => __q('.port-row[data-port="5173"] input'));
    __set(field, "Shop front"); __key(field, "Enter"); await __until(() => !__q('.port-row[data-port="5173"] input'));
    const named = __q('.port-row[data-port="5173"]').textContent.includes("Shop front");
    const stored = JSON.parse(localStorage.getItem("practorum.browser.portNames") || "{}")["5173"];
    __q('.port-row[data-port="5173"] .port-rename').click(); const f2 = await __until(() => __q('.port-row[data-port="5173"] input'));
    __set(f2, ""); __key(f2, "Enter"); await __until(() => !__q('.port-row[data-port="5173"] input'));
    const back = __q('.port-row[data-port="5173"]').textContent.includes("Vite App");
    return { ok: uhd === "3840x2160" && custom === "500x700" && clamped === "200x700" && kept.custom && kept.custom.w === 200 && keptDevice && named && stored === "Shop front" && back,
      detail: JSON.stringify({ uhd, custom, clamped, kept, named, stored, back }) };` },
  { name: "13-3: a video plays in the Files panel from the folder's file server; find works inside an HTML file's preview", cfg: { files: ["clip.mov", "site/index.html"] }, body: `
    ${h.runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="clip.mov"]'));
    __q('#files-list [data-path="clip.mov"]').click();
    const video = await __until(() => __q("#preview-video"));
    const asked = __calls.find((x) => x.cmd === "preview_file" && x.args.path === "clip.mov");
    const plays = !!video && video.controls && video.getAttribute("src") === __cfg.previewBase + "/w3/agent" && !!__q("#video-open");
    __set(__q("#files-filter"), "index"); await __until(() => __q('#files-list [data-path="site/index.html"]'));
    __q('#files-list [data-path="site/index.html"]').click();
    const frame = await __until(() => __q("#preview-html")); await __sleep(300);
    __key(__q("#preview"), "f", true);
    const input = await __until(() => __q("#html-find input"));
    __set(input, "orders"); const count = await __until(() => /1 of 1/.test(__q("#html-find").textContent), 4000);
    __set(input, "zzzz"); const none = await __until(() => /No matches/.test(__q("#html-find").textContent), 4000);
    __key(input, "Escape"); const closed = await __until(() => !__q("#html-find"));
    return { ok: plays && !!asked && count && none && closed, detail: JSON.stringify({ plays, asked: !!asked, count, none, closed, bar: (__q("#html-find") || {}).textContent }) };` },
  { name: "13-6: a .pdf.json spec in the Files panel makes the PDF beside it, asks before replacing one, then opens it", cfg: { files: ["docs/report.pdf.json", "notes.json"] }, body: `
    ${h.runA} __q("#panel-files").click(); await __until(() => __q("#files-filter"));
    __set(__q("#files-filter"), "notes"); await __until(() => __q('#files-list [data-path="notes.json"]'));
    __q('#files-list [data-path="notes.json"]').click(); await __until(() => __q("#preview .preview-text"));
    const plain = !__q("#doc-make");
    __set(__q("#files-filter"), "report"); await __until(() => __q('#files-list [data-path="docs/report.pdf.json"]'));
    __q('#files-list [data-path="docs/report.pdf.json"]').click();
    const btn = await __until(() => __q("#doc-make")), label = btn.textContent;
    btn.click();
    const ask = await __until(() => __q("#doc-replace")), asked = ask && /report\\.pdf/.test(ask.textContent);
    __q("#doc-replace-yes").click();
    await __until(() => __calls.some((x) => x.cmd === "make_document" && x.args.overwrite === true));
    const opened = await __until(() => __calls.some((x) => x.cmd === "render_pdf" && x.args.path === "docs/report.pdf"));
    return { ok: plain && /report\\.pdf/.test(label) && asked && opened, detail: JSON.stringify({ plain, label, asked, opened, calls: __calls.filter((x) => x.cmd === "make_document").map((x) => x.args) }) };` },
  { name: "13-4: a page's link to another app opens only on a click in a bar that names the app; a refused one stays blocked; the frame may ask for camera and microphone", cfg: { proxy: true }, body: `
    ${toBrowser(h)} ${open('"http://localhost:5173/w13/applink"')}
    await __until(() => __q(".browser-tab button").textContent === "App links", 5000);
    const allow = (await __until(() => __q("#browser-frame").getAttribute("allow"))) && __q("#browser-frame").getAttribute("allow") || "";   // once the core's question is in
    __q("#browser-frame").contentWindow.postMessage({ testClick: "#app" }, "*");
    const bar = await __until(() => __q("#popup-bar") && /Visual Studio Code/.test(__q("#popup-bar").textContent), 4000);
    const quiet = !(window.__appLinks || []).length && !__opened.length;
    const waits = __q("#popup-app").disabled;   // a page cannot swap the link under the user's click
    await __until(() => !__q("#popup-app").disabled, 3000);
    __q("#popup-app").click();
    const opened = await __until(() => (window.__appLinks || []).includes("vscode://file/src/x.ts"));
    __q("#browser-frame").contentWindow.postMessage({ testClick: "#ssh" }, "*");
    const blocked = await __until(() => __q("#popup-bar") && /blocked/.test(__q("#popup-bar").textContent) && !__q("#popup-app"), 4000);
    return { ok: /camera/.test(allow) && /microphone/.test(allow) && bar && quiet && waits && opened && blocked && (window.__appLinks || []).length === 1 && __q(".browser-tab button").textContent === "App links",
      detail: JSON.stringify({ allow, bar, quiet, waits, opened, blocked, links: window.__appLinks, text: (__q("#popup-bar") || {}).textContent }) };` },
];
