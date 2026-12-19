// Wave 3 checks (localhost and browser loop): the default export gets the helpers of ui-check.mjs and returns this wave's checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for this wave's new commands.
// list_ports: window.__ports (a check changes it) or cfg.ports
export const stub = `
    case "list_ports": return window.__ports ?? cfg.ports ?? [];
    case "preview_file": return cfg.previewBase + "/w3/agent";
    case "open_in_apps": return [{ id: "com.microsoft.VSCode", name: "VS Code", terminal: false }, { id: "com.apple.Terminal", name: "Terminal", terminal: true }];
    case "open_in": return null;
    case "save_file_as": return cfg.saveAs ?? null;
    case "browser_panel": (window.__brPanel = window.__brPanel || []).push(args.chat + ":" + args.open); return null;
    case "take_browser_requests": { const r = window.__brReq || []; window.__brReq = []; return r; }
    case "answer_browser_request": (window.__brAns = window.__brAns || []).push(args); return null;
    case "preview_clear_data": return 1;
    case "file_at_head": return "const a = 0\\n";
    case "render_office": return "<html><body><p>Hello from Word</p><script>parent.__ran = 1</script></body></html>";
    case "video_poster": return "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg";
    case "pty_attach": if (window.__ptyAttach) return window.__ptyAttach; throw "terminal is closed";`;

// pages the check's own page server serves in the preview (desktop/tests/ui-check.mjs serves a file's `pages`)
// /w3/pick: a fake React fiber on #a (what a React dev build puts on a node), a long element, and a test hook: the page
// clicks the element {testClick} names (as a user would) and tells the app which numbered badges it shows {testBadges}
export const pages = {
  "/w3/pick": `<!doctype html><html><head><script src="/__practorum/agent.js"></script><title>Pick page</title>
<style>#card{display:flex;gap:6px;padding:8px;color:rgb(10, 20, 30)}</style></head>
<body><div id="card"><button id="a">Alpha</button><button id="b">Beta</button><p id="c">Gamma <b>bold</b></p></div><div id="big"></div>
<script>
document.getElementById("a")["__reactFiber$x1"] = { type: "button", _debugSource: { fileName: "/src/SaveButton.tsx", lineNumber: 12 },
  return: { type: { displayName: "SaveButton" }, return: { type: function Card() {}, return: null } } };
document.getElementById("big").innerHTML = "<span>" + "x".repeat(5000) + "</span>";
addEventListener("message", (e) => {
  if (e.data && e.data.testClick) document.querySelector(e.data.testClick).click();
  if (e.data && e.data.testKey) document.body.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...e.data.testKey }));
  if (e.data && e.data.testHl) parent.postMessage({ testHl: [(CSS.highlights.get("practorum-find") || { size: 0 }).size, (CSS.highlights.get("practorum-find-current") || { size: 0 }).size] }, "*");
  if (e.data && e.data.testBadges) parent.postMessage({ testBadges: [...document.querySelectorAll("[data-practorum-badge]")].map((b) => b.textContent) }, "*");
});
</script></body></html>`,
  "/w3/agent": `<!doctype html><html><head><script src="/__practorum/agent.js"></script><title>Agent page</title></head>
<body><main><h1>Orders</h1><label for="q">Search</label><input id="q" placeholder="name">
<button id="go" onclick="document.getElementById('out').textContent = 'clicked:' + document.getElementById('q').value + ':' + window.__inputs">Find</button>
<p id="out">none</p><a href="/w3/agent#docs">Docs</a><div hidden><button>Hidden one</button></div></main>
<script>window.__inputs = 0; document.getElementById("q").addEventListener("input", () => window.__inputs++);
addEventListener("message", (e) => { if (e.data && e.data.testOut) parent.postMessage({ testOut: document.getElementById("out").textContent }, "*");
  if (e.data && e.data.testDrag) { const [x0, y0, x1, y1] = e.data.testDrag, at = document.elementFromPoint(x0, y0), o = { bubbles: true, pointerId: 1 };
    at.dispatchEvent(new PointerEvent("pointerdown", { ...o, clientX: x0, clientY: y0 })); at.dispatchEvent(new PointerEvent("pointermove", { ...o, clientX: x1, clientY: y1 }));
    at.dispatchEvent(new PointerEvent("pointerup", { ...o, clientX: x1, clientY: y1 })); }
  if (e.data && e.data.testClick) document.querySelector(e.data.testClick).click();
  if (e.data && e.data.testGo) location.href = e.data.testGo;
  if (e.data && e.data.testFake) parent.postMessage({ practorumPreview: 1, kind: e.data.testFake, selector: "#fake", rect: { x: 1, y: 1, width: 20, height: 20 } }, "*"); });
</script></body></html>`,
  "/w3/popup": `<!doctype html><html><head><script src="/__practorum/agent.js"></script><title>Popup page</title></head>
<body><a id="blank" href="/w3/agent" target="_blank">New tab</a>
<script>addEventListener("message", (e) => { if (e.data && e.data.testClick) document.querySelector(e.data.testClick).click(); if (e.data && e.data.testOpen) window.open(e.data.testOpen); });</script></body></html>`,
  // what the preview proxy's 502 page looks like to the panel (preview.rs down_page)
  "/w3/down": `<!doctype html><html><head><meta charset="utf-8"><script src="/__practorum/agent.js"></script>
<meta name="practorum-error" content="refused" data-target="http://evil.test:1"><title>Dev server not answering</title></head><body>
<h1>The dev server does not answer</h1><p><code>x</code>: <span>nothing is listening on that port</span>.</p>
<p>This page reloads by itself once the server starts.</p></body></html>`,
};
// a request from the agent's browser tools, filed for the panel, and its answer once it came
const AGENT = `const ask = async (id, tool, args = {}, turn = 1) => { (window.__brReq = window.__brReq || []).push({ id, tool, args, turn });
      await __until(() => (window.__brAns || []).some((a) => a.id === id), 8000); return (window.__brAns || []).find((a) => a.id === id) || {}; };`;
// open /w3/pick through the stand-in proxy in a chat's Browser panel; `pick(sel)`: the page clicks it
const toPickPage = (h) => `${h.toChat} ${h.shiftKey("B")} await __until(() => __q("#browser-url"));
    __set(__q("#browser-url"), "localhost:5173/w3/pick"); await __sleep(20); __q("#browser-url").form.requestSubmit();
    await __until(() => __q("#browser-frame") && __q(".browser-tab button").textContent === "Pick page", 5000);
    const pick = (sel) => __q("#browser-frame").contentWindow.postMessage({ testClick: sel }, "*");`;
// distinct screenshot paths, so each attachment stays its own chip
const SHOTS = `const core = __TAURI__.core, real = core.invoke; let shot = 0;
    core.invoke = (cmd, args) => cmd === "preview_snapshot" ? (__calls.push({ cmd, args }), Promise.resolve("/tmp/practorum-preview/pick-" + (++shot) + ".png")) : real(cmd, args);`;

// the right pane's tabs: their ids in order (a preview tab with *), and one by id
const PANE = `const ids = () => [...document.querySelectorAll("#side-panel .pane-tab")].map((x) => x.dataset.tab + (x.dataset.preview === "true" ? "*" : ""));
    const tab = (id) => __q('#side-panel .pane-tab[data-tab="' + id + '"]');`;
const PORTS = [{ port: 5173, pid: 11, process: "node", title: "Vite App" }, { port: 8000, pid: 12, process: "python3", title: "" }];
// the Browser panel open on the runs view
const toBrowser = (h) => `${h.runA} ${h.shiftKey("B")} await __until(() => __q("#browser-url"));`;

export default (h) => [
  { name: "the ports list shows stubbed listening ports, opens one in the panel, copies another, and dots a new one until seen", cfg: { ports: PORTS }, body: `
    ${toBrowser(h)} navigator.clipboard.writeText = async (t) => { window.__clip = t; };
    const btn = await __until(() => __q("#browser-ports") && __q("#browser-ports").dataset.fresh === "true");
    const count = __q("#browser-ports").textContent.trim();
    __q("#browser-ports").click(); await __until(() => document.querySelectorAll("#browser-ports-list .port-row").length === 2);
    const rows = [...document.querySelectorAll("#browser-ports-list .port-row")].map((r) => r.dataset.port + ":" + r.dataset.fresh + ":" + r.textContent);
    __q('.port-row[data-port="8000"] .port-copy').click(); await __until(() => window.__clip);
    __q('.port-row[data-port="5173"] .port-open').click(); await __until(() => __q("#browser-frame"));
    const src = __q("#browser-frame").getAttribute("src"), closedAfterOpen = !__q("#browser-ports-list");
    const seenDot = __q("#browser-ports").dataset.fresh;
    window.__ports = [...__cfg.ports, { port: 3000, pid: 13, process: "ruby", title: "Rails" }]; dispatchEvent(new Event("focus"));
    const newDot = await __until(() => __q("#browser-ports").dataset.fresh === "true");
    __q("#browser-ports").click(); await __until(() => __q('.port-row[data-port="3000"]'));
    const dots = [...document.querySelectorAll("#browser-ports-list .port-row")].map((r) => r.dataset.port + "=" + r.dataset.fresh).sort().join();
    const polls = __count("list_ports");
    return { ok: btn && count === "2" && rows.length === 2 && rows[0].startsWith("5173:true:") && rows[0].includes("Vite App") && rows[0].includes("node")
               && window.__clip === "http://localhost:8000/" && src === "http://localhost:5173/" && closedAfterOpen && seenDot === "false" && newDot
               && dots === "3000=true,5173=false,8000=false" && polls >= 2,
             detail: JSON.stringify({ btn, count, rows, clip: window.__clip, src, closedAfterOpen, seenDot, newDot, dots, polls }) };` },
  { name: "a pick carries capped HTML, styles and the React component", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toPickPage(h)} const got = []; addEventListener("message", (e) => { if (e.data && e.data.kind === "pick") got.push(e.data); });
    __q("#browser-pick").click(); await __until(() => __q("#browser-pick").getAttribute("aria-pressed") === "true");
    pick("#big"); await __until(() => got.length === 1);
    __q("#browser-pick").click(); await __until(() => __q("#browser-pick").getAttribute("aria-pressed") === "true");
    pick("#a"); await __until(() => got.length === 2 && __q("#chat-input").value.includes("#a"));
    const [big, a] = got, box = __q("#chat-input").value;
    return { ok: big.html.length <= 2001 && big.html.startsWith('<div id="big">') && !big.html.includes("xxxxxxxxxx") && a.html === '<button id="a">Alpha</button>'
               && a.styles.display && Object.keys(a.styles).length >= 15 && a.components.join() === "SaveButton,Card" && a.source === "/src/SaveButton.tsx:12"
               && a.rect.width > 0 && box.includes("SaveButton") && box.includes("/src/SaveButton.tsx:12"),
             detail: JSON.stringify({ big: big.html.slice(0, 80), bigLen: big.html.length, a: { html: a.html, styles: a.styles, components: a.components, source: a.source, rect: a.rect }, box }) };` },
  { name: "design mode: three picks get numbers 1-3, each takes a comment, Send to chat puts one message with all three in #chat-input and clears the bar",
    cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toPickPage(h)} ${SHOTS} let badges = null; addEventListener("message", (e) => { if (e.data && e.data.testBadges) badges = e.data.testBadges; });
    __q("#browser-design").click(); await __until(() => __q("#browser-design").getAttribute("aria-pressed") === "true");
    for (const s of ["#a", "#b", "#c"]) { pick(s); await __until(() => document.querySelectorAll(".pick-row").length === ["#a", "#b", "#c"].indexOf(s) + 1); }
    const still = __q("#browser-design").getAttribute("aria-pressed");
    __q("#browser-frame").contentWindow.postMessage({ testBadges: 1 }, "*"); await __until(() => badges);
    const nums = [...document.querySelectorAll(".pick-row")].map((r) => r.dataset.n).join();
    [...document.querySelectorAll(".pick-comment")].forEach((c, i) => __set(c, "note " + (i + 1)));
    __q('.pick-row[data-n="2"] .pick-remove').click(); await __until(() => document.querySelectorAll(".pick-row").length === 2);
    __q("#picks-send").click(); await __until(() => __q("#chat-input").value.includes("note 3"));
    const box = __q("#chat-input").value, cleared = !__q(".pick-row");
    return { ok: still === "true" && badges.join() === "1,2,3" && nums === "1,2,3" && cleared && box.includes("http://localhost:5173/w3/pick")
               && box.includes("1. \\\`#a\\\`") && box.includes("note 1") && !box.includes("note 2") && box.includes("3. \\\`#c\\\`") && box.includes("note 3"),
             detail: JSON.stringify({ still, badges, nums, cleared, box }) };` },
  { name: "a design-mode send attaches one screenshot per pick", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toPickPage(h)} ${SHOTS}
    __q("#browser-design").click(); await __until(() => __q("#browser-design").getAttribute("aria-pressed") === "true");
    pick("#a"); await __until(() => document.querySelectorAll(".pick-row").length === 1); pick("#c"); await __until(() => document.querySelectorAll(".pick-row").length === 2);
    __q("#picks-send").click(); await __until(() => document.querySelectorAll(".attachment").length === 2);
    const f = __q("#browser-frame").getBoundingClientRect(), shots = __calls.filter((x) => x.cmd === "preview_snapshot").map((x) => x.args);
    const inside = shots.every((a) => a.x >= f.left - 1 && a.y >= f.top - 1 && a.x + a.width <= f.right + 1 && a.y + a.height <= f.bottom + 1 && a.width > 5 && a.height > 5 && a.width < f.width / 2);
    const box = __q("#chat-input").value, chips = [...document.querySelectorAll(".attachment")].map((c) => c.title);
    return { ok: shots.length === 2 && inside && chips.join() === "/tmp/practorum-preview/pick-1.png,/tmp/practorum-preview/pick-2.png"
               && box.includes("http://localhost:5173/w3/pick") && box.includes('<button id="a">Alpha</button>') && box.includes("display:"),
             detail: JSON.stringify({ shots, frame: [f.left, f.top, f.width, f.height], chips, box }) };` },
  { name: "an agent snapshot request is answered from the preview page and a click by ref reaches the element", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${h.toChat} ${h.shiftKey("B")} await __until(() => __q("#browser-url")); ${AGENT}
    const opened = await __until(() => (window.__brPanel || []).includes("c1:true"));
    const nav = await ask("b-000000000001", "navigate", { url: "http://localhost:5173/w3/agent" });
    const shown = __q("#browser-url").value, marked = !!__q(".browser-tab[data-agent='true']");
    const snap = await ask("b-000000000002", "snapshot");
    const ref = (re) => ((snap.text || "").match(re) || [])[1];
    const box = ref(/textbox "Search"[^\\n]*\\[ref=(e\\d+)\\]/), btn = ref(/button "Find" \\[ref=(e\\d+)\\]/);
    const typed = await ask("b-000000000003", "type", { ref: box, text: "abc" });
    const clicked = await ask("b-000000000004", "click", { ref: btn });
    let out = null; addEventListener("message", (e) => { if (e.data && e.data.testOut) out = e.data.testOut; });
    __q("#browser-frame").contentWindow.postMessage({ testOut: 1 }, "*"); await __until(() => out);
    const stale = await ask("b-000000000005", "click", { ref: "e999" });
    const away = await ask("b-000000000006", "navigate", { url: "https://example.com/" });
    const logs = await ask("b-000000000007", "console");
    ${h.shiftKey("B")} const closed = await __until(() => (window.__brPanel || []).includes("c1:false"));
    return { ok: opened && nav.ok && nav.text.includes("Agent page") && shown === "http://localhost:5173/w3/agent" && marked
               && snap.ok && snap.text.includes('heading "Orders"') && box && btn && !snap.text.includes("Hidden one") && snap.text.length <= 8192
               && typed.ok && clicked.ok && out === "clicked:abc:1" && !stale.ok && stale.text.includes("snapshot")
               && !away.ok && __opened.length === 0 && logs.ok && closed,
             detail: JSON.stringify({ opened, nav, shown, marked, snap: snap.text, box, btn, typed, clicked, out, stale, away, opened2: __opened, logs, closed }) };` },
  { name: "an agent request shows the bar; Take control makes the next request fail with the user's notice; Hand back lets it through; Stop ends this turn only",
    cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${h.toChat} ${h.shiftKey("B")} await __until(() => __q("#browser-url")); ${AGENT}
    const before = !__q("#agent-bar");
    const nav = await ask("b-000000000001", "navigate", { url: "http://localhost:5173/w3/agent" });
    const bar = await __until(() => __q("#agent-bar")), outlined = __q(".browser-viewport").dataset.agent;
    __q("#agent-take").click(); await __until(() => __q("#agent-back"));
    const held = await ask("b-000000000002", "snapshot");
    __q("#agent-back").click(); await __until(() => __q("#agent-take"));
    const back = await ask("b-000000000003", "snapshot");
    __q("#agent-stop").click();
    const stopped = await ask("b-000000000004", "snapshot");
    const next = await ask("b-000000000005", "snapshot", {}, 2);   // the agent's next turn
    return { ok: before && nav.ok && bar && outlined === "true" && !held.ok && !held.stop && held.text.includes("took control")
               && back.ok && !stopped.ok && stopped.stop === true && stopped.text.includes("stopped") && next.ok,
             detail: JSON.stringify({ before, nav: nav.ok, bar: !!bar, outlined, held, back: back.ok, stopped, next: next.ok }) };` },
  { name: "a dead preview offers Ask the agent to fix, which fills the chat box", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${h.toChat} ${h.shiftKey("B")} await __until(() => __q("#browser-url"));
    __set(__q("#browser-url"), "localhost:5173/w3/down"); await __sleep(20); __q("#browser-url").form.requestSubmit();
    const bar = await __until(() => __q("#page-down"), 5000), said = bar && bar.textContent;
    __q("#page-fix").click(); await __until(() => __q("#chat-input").value.includes("does not answer"));
    const box = __q("#chat-input").value;
    __set(__q("#browser-url"), "localhost:5173/w3/agent"); await __sleep(20); __q("#browser-url").form.requestSubmit();
    const gone = await __until(() => __q(".browser-tab button").textContent === "Agent page" && !__q("#page-down"), 5000);
    return { ok: !!bar && said.includes("nothing is listening") && box === "The dev server at http://localhost:5173 does not answer (nothing is listening on that port). Find why, fix it and restart it."
               && gone, detail: JSON.stringify({ said, box, gone }) };` },
  { name: "a blank browser tab lists listening dev servers and the last five addresses; clicking one loads it",
    cfg: { ports: PORTS, storage: { "practorum.browser.history": JSON.stringify(["http://localhost:3001/a", "http://localhost:3002/", "http://localhost:3003/", "http://localhost:3004/",
      "http://localhost:3005/", "http://localhost:3006/", "http://localhost:3007/"]) } }, body: `
    ${toBrowser(h)} await __until(() => document.querySelectorAll("#browser-blank .blank-port").length === 2);
    const ports = [...document.querySelectorAll("#browser-blank .blank-port")].map((b) => b.textContent);
    const recent = [...document.querySelectorAll("#browser-blank .blank-recent")].map((b) => b.dataset.url);
    __q('.blank-recent[data-url="http://localhost:3003/"]').click(); await __until(() => __q("#browser-frame"));
    const src = __q("#browser-frame").getAttribute("src"), saved = JSON.parse(localStorage.getItem("practorum.browser.history"));
    __q("#browser-new-tab").click(); await __until(() => __q(".blank-port"));
    __q('.blank-port[data-port="8000"]').click(); await __until(() => __q("#browser-frame") && __q("#browser-frame").getAttribute("src") === "http://localhost:8000/");
    const after = JSON.parse(localStorage.getItem("practorum.browser.history"));
    return { ok: ports.length === 2 && ports[0].includes("5173") && ports[0].includes("Vite App") && recent.join() === "http://localhost:3001/a,http://localhost:3002/,http://localhost:3003/,http://localhost:3004/,http://localhost:3005/"
               && src === "http://localhost:3003/" && saved[0] === "http://localhost:3003/" && saved.length === 7 && saved.filter((u) => u === "http://localhost:3003/").length === 1
               && after[0] === "http://localhost:8000/" && after.length === 8,
             detail: JSON.stringify({ ports, recent, src, saved, after }) };` },
  { name: "a Bash result that prints Local: http://localhost:5173/ makes the Browser panel suggest it", cfg: { chatCwd: "/demo", chatTail: [
      { event: "tool_call", id: "b1", name: "Bash", detail: "npm run dev" }, { event: "tool_result", id: "b1", ok: true, output: "  VITE v6  ready\\n  ➜  Local:   http://localhost:5173/\\n" },
      { event: "tool_call", id: "r1", name: "Read", detail: "notes.md", ok: true, output: "see http://localhost:9999/ in the notes" }] }, body: `
    ${h.toChat} await __until(() => __q(".e-tool_call")); ${h.shiftKey("B")} await __until(() => __q("#browser-url"));
    const hint = await __until(() => __q("#browser-suggest")) && __q("#browser-suggest").textContent;
    __q("#browser-suggest").click(); await __until(() => __q("#browser-frame"));
    return { ok: hint.includes("http://localhost:5173/") && __q("#browser-frame").getAttribute("src") === "http://localhost:5173/", detail: hint };` },
  { name: "a tool call that runs curl http://localhost:3000 makes the Browser panel suggest that address", cfg: { chatCwd: "/demo", chatTail: [
      { event: "tool_call", id: "b1", name: "Bash", detail: "curl -s http://localhost:3000/api/health", ok: true, output: "ok" }] }, body: `
    ${h.toChat} await __until(() => __q(".e-tool_call")); ${h.shiftKey("B")} await __until(() => __q("#browser-url"));
    const hint = await __until(() => __q("#browser-suggest")) && __q("#browser-suggest").textContent;
    return { ok: !!hint && hint.includes("http://localhost:3000/"), detail: String(hint) };` },
  { name: "a target=_blank link in the preview opens a new panel tab; window.open to another site goes to the system browser and shows the bar", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${h.toChat} ${h.shiftKey("B")} await __until(() => __q("#browser-url"));
    __set(__q("#browser-url"), "localhost:5173/w3/popup"); await __sleep(20); __q("#browser-url").form.requestSubmit();
    await __until(() => __q(".browser-tab button").textContent === "Popup page", 5000);
    const page = () => __q("#browser-frame").contentWindow;
    page().postMessage({ testClick: "#blank" }, "*");
    const tabs = await __until(() => document.querySelectorAll(".browser-tab").length === 2 && __q("#browser-url").value === "http://localhost:5173/w3/agent", 5000);
    const src = __q("#browser-frame").getAttribute("src");
    __q(".browser-tab button").click(); await __until(() => __q("#browser-url").value === "http://localhost:5173/w3/popup");
    page().postMessage({ testOpen: "https://example.com/x" }, "*");
    const bar = await __until(() => __q("#popup-bar")), quiet = __opened.length === 0;
    __q("#popup-open").click(); await __until(() => __opened.length === 1);
    const opened = __opened.slice(), barGone = !__q("#popup-bar");
    page().postMessage({ testOpen: "javascript:alert(1)" }, "*");
    const blocked = await __until(() => __q("#popup-bar") && !__q("#popup-open"));
    return { ok: tabs && src === __cfg.previewBase + "/w3/agent" && bar && quiet && opened.join() === "https://example.com/x" && barGone && blocked && __opened.length === 1,
             detail: JSON.stringify({ tabs, src, bar: !!bar, quiet, opened, barGone, blocked }) };` },
  { name: "closing a browser tab and pressing ⌘⇧T reopens it on the same address; Recently closed and the agent can reopen one too", cfg: { chatCwd: "/demo" }, body: `
    ${h.toChat} ${h.shiftKey("B")} await __until(() => __q("#browser-url")); ${AGENT}
    const go = async (u) => { __set(__q("#browser-url"), u); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __until(() => __q("#browser-frame") && __q("#browser-url").value === "http://" + u + "/"); };
    await go("localhost:5173"); __q("#browser-new-tab").click(); await __until(() => document.querySelectorAll(".browser-tab").length === 2); await go("localhost:3000");
    const count = () => document.querySelectorAll(".browser-tab").length;
    document.querySelectorAll(".browser-tab-close")[1].click(); await __until(() => count() === 1);
    __q("#browser-url").dispatchEvent(new KeyboardEvent("keydown", { key: "t", metaKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    const back = await __until(() => count() === 2 && __q("#browser-url").value === "http://localhost:3000/");
    document.querySelectorAll(".browser-tab-close")[1].click(); await __until(() => count() === 1);
    __q("#browser-closed").click(); const item = await __until(() => __q('[data-closed="http://localhost:3000/"]'));
    item.click(); const menu = await __until(() => count() === 2 && __q("#browser-url").value === "http://localhost:3000/");
    document.querySelectorAll(".browser-tab-close")[1].click(); await __until(() => count() === 1);
    const list = await ask("b-000000000011", "list_tabs");
    const re = await ask("b-000000000012", "reopen", { index: 1 });
    const agent = await __until(() => count() === 2 && __q("#browser-url").value === "http://localhost:3000/");
    return { ok: back && menu && list.ok && list.text.includes("http://localhost:5173/") && list.text.includes("Recently closed") && list.text.includes("1. http://localhost:3000/") && re.ok && agent,
             detail: JSON.stringify({ back, menu, list, re, agent }) };` },
  { name: "an .html file previews rendered in a frame; Source shows the text; zoom steps by 10%", cfg: { files: ["site/index.html", "README.md"] }, body: `
    ${h.runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="site/index.html"]') || __q("#files-list button"));
    __set(__q("#files-filter"), "index"); await __until(() => __q('#files-list [data-path="site/index.html"]'));
    __q('#files-list [data-path="site/index.html"]').click();
    const frame = await __until(() => __q("#preview-html")), call = __calls.find((x) => x.cmd === "preview_file");
    const src = frame && frame.getAttribute("src"), sandbox = frame && frame.getAttribute("sandbox");
    const scale = () => __q("#preview-html").style.transform;
    __q("#html-zoom-in").click(); await __until(() => scale() === "scale(1.1)"); __q("#html-zoom-in").click(); await __until(() => scale() === "scale(1.2)");
    const up = scale(), label = __q("#html-zoom-reset").textContent;
    for (let i = 0; i < 9; i++) __q("#html-zoom-out").click();
    await __until(() => scale() === "scale(0.5)"); const floor = __q("#html-zoom-out").disabled;
    __q("#files-source").click(); const text = await __until(() => !__q("#preview-html") && __q("#preview .preview-text"));
    return { ok: src === __cfg.previewBase + "/w3/agent" && call.args.root === "/demo" && call.args.path === "site/index.html" && sandbox === "allow-scripts allow-forms allow-modals"
               && up === "scale(1.2)" && label === "120%" && floor && !!text && __csp === 0,
             detail: JSON.stringify({ src, call: call && call.args, sandbox, up, label, floor, text: !!text, csp: __csp }) };` },
  { name: "⌘F with the Files panel focused searches the preview and counts matches; in the chat it still searches the chat", cfg: { chatCwd: "/demo" }, body: `
    ${h.toChat} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    __q('#files-list [data-path="README.md"]').click(); await __until(() => __q("#preview-md strong"));
    const row = __q('#files-list [data-path="README.md"]'); row.focus();
    row.dispatchEvent(new KeyboardEvent("keydown", { key: "f", metaKey: true, bubbles: true, cancelable: true }));
    const bar = await __until(() => __q("#files #find-bar")), chatBar = !!__q("#chat-thread #find-bar, main #find-bar:not(#files #find-bar)");
    __set(__q("#files #find-bar input"), "bold"); const n = await __until(() => __q("#files #find-count").textContent === "1 of 1");
    __q("#files #find-bar input").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    const closed = await __until(() => !__q("#files #find-bar"));
    __q("#chat-input").focus(); __key(__q("#chat-input"), "f", true);
    const chat = await __until(() => document.querySelectorAll("#find-bar").length === 1 && !__q("#files #find-bar"));
    return { ok: !!bar && !chatBar && n && closed && chat, detail: JSON.stringify({ bar: !!bar, chatBar, n, count: __q("#find-count") && __q("#find-count").textContent, closed, chat }) };` },
  { name: "Open in lists only the installed editors and remembers the last choice", cfg: {}, body: `
    ${h.runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    __q('#files-list [data-path="README.md"]').click(); await __until(() => __q("#open-in-menu"));
    __q("#open-in-menu").click(); await __until(() => document.querySelectorAll("[data-app]").length);
    const apps = [...document.querySelectorAll("[data-app]")].map((x) => x.dataset.app + "=" + x.textContent.trim());
    __q('[data-app="com.apple.Terminal"]').click(); await __until(() => __count("open_in") === 1);
    const first = __calls.find((x) => x.cmd === "open_in").args, label = await __until(() => __q("#open-in") && __q("#open-in").textContent.includes("Terminal"));
    __q("#open-in").click(); await __until(() => __count("open_in") === 2);
    const again = __calls.filter((x) => x.cmd === "open_in")[1].args;
    await __until(() => !__q("[data-app]")); __q("#files-open-folder-menu").click(); await __until(() => __q('[data-app="com.microsoft.VSCode"]'));
    __q('[data-app="com.microsoft.VSCode"]').click(); await __until(() => __count("open_in") === 3);
    const folder = __calls.filter((x) => x.cmd === "open_in")[2].args;
    return { ok: apps.join() === "com.microsoft.VSCode=VS Code,com.apple.Terminal=Terminal" && first.root === "/demo" && first.path === "README.md" && first.bundle === "com.apple.Terminal"
               && label && again.bundle === "com.apple.Terminal" && folder.path === "" && folder.bundle === "com.microsoft.VSCode",
             detail: JSON.stringify({ apps, first, label, again, folder }) };` },
  { name: "a file changed on disk shows the Reload bar; autosave saves after a pause; Lock disables Edit", cfg: {}, body: `
    const core = __TAURI__.core, real = core.invoke; window.__stamp = "s1";
    core.invoke = (cmd, args) => cmd === "file_stamp" ? (__calls.push({ cmd, args }), Promise.resolve(window.__stamp)) : real(cmd, args);
    ${h.runA} __q("#panel-files").click(); await __until(() => __q("#files-filter"));
    __set(__q("#files-filter"), "app.tsx"); await __until(() => __q('#files-list [data-path="src/app.tsx"]'));
    __q('#files-list [data-path="src/app.tsx"]').click(); await __until(() => __q("#files-edit"));
    const watched = await __until(() => __calls.some((x) => x.cmd === "watch_file" && x.args.root === "/demo" && x.args.path === "src/app.tsx"));
    __on["file-changed"]({ payload: "/demo/other.ts" }); await __sleep(100); const quiet = !__q("#file-changed-bar");
    window.__stamp = "s2"; __on["file-changed"]({ payload: "/demo/src/app.tsx" });
    const bar = await __until(() => __q("#file-changed-bar"));
    __q("#file-reload").click(); const reloaded = await __until(() => !__q("#file-changed-bar") && __count("read_file") >= 2);
    __q("#files-edit").click(); await __until(() => __q("#files-editor"));
    __q("#files-autosave").click(); __set(__q("#files-editor"), "const a = 2");
    const early = __count("write_file"); const saved = await __until(() => __count("write_file") === 1, 4000);
    const w = __calls.find((x) => x.cmd === "write_file").args, stillEditing = !!__q("#files-editor");
    __q("#files-cancel").click(); await __until(() => __q("#files-lock"));
    __q("#files-lock").click(); const locked = await __until(() => __q("#files-edit").disabled);
    const kept = localStorage.getItem("practorum.autosave");
    return { ok: watched && quiet && !!bar && reloaded && early === 0 && saved && w.text === "const a = 2" && w.expect === "s2" && stillEditing && locked && kept === "1",
             detail: JSON.stringify({ watched, quiet, bar: !!bar, reloaded, early, saved, w, stillEditing, locked, kept }) };` },
  { name: "the address bar searches the web for words and gives other hosts https; local addresses stay in the panel", cfg: {}, body: `
    ${toBrowser(h)} const go = async (u) => { __set(__q("#browser-url"), u); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __sleep(80); };
    await go("how to center a div"); await go("example.com/docs"); await go("http://example.org/"); await go("dashboard");
    const opened = __opened.slice(); await go("localhost:5173"); const src = __q("#browser-frame") && __q("#browser-frame").getAttribute("src");
    return { ok: opened.join() === "https://duckduckgo.com/?q=how%20to%20center%20a%20div,https://example.com/docs,http://example.org/,https://duckduckgo.com/?q=dashboard"
               && src === "http://localhost:5173/" && __opened.length === 4, detail: JSON.stringify({ opened, src }) };` },
  { name: "with seven tabs open only five frames exist; showing an unloaded tab loads it again", cfg: {}, body: `
    ${toBrowser(h)} const frames = () => document.querySelectorAll("#browser iframe").length;
    for (let i = 1; i <= 7; i++) {
      if (i > 1) { __q("#browser-new-tab").click(); await __until(() => document.querySelectorAll(".browser-tab").length === i); }
      __set(__q("#browser-url"), "localhost:300" + i); await __sleep(20); __q("#browser-url").form.requestSubmit();
      await __until(() => __q("#browser-frame") && __q("#browser-frame").getAttribute("src") === "http://localhost:300" + i + "/");
    }
    const seven = frames(), tip = __q(".browser-tab button").title;
    __q(".browser-tab button").click(); const back = await __until(() => __q("#browser-frame") && __q("#browser-frame").getAttribute("src") === "http://localhost:3001/");
    const after = frames(), unloaded = [...document.querySelectorAll(".browser-tab")].filter((t) => t.dataset.loaded === "false").length;
    return { ok: seven === 5 && tip.includes("reloads when shown") && back && after === 5 && unloaded === 2, detail: JSON.stringify({ seven, tip, back, after, unloaded }) };` },
  { name: "an unloaded browser tab comes back at the address its page moved to, not the one first typed", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${h.toChat} ${h.shiftKey("B")} await __until(() => __q("#browser-url"));
    __set(__q("#browser-url"), "localhost:5173/w3/agent"); await __sleep(20); __q("#browser-url").form.requestSubmit();
    await __until(() => __q("#browser-frame") && __q(".browser-tab button").textContent === "Agent page", 5000);
    __q("#browser-frame").contentWindow.postMessage({ testClick: 'a[href="/w3/agent#docs"]' }, "*");
    const moved = await __until(() => __q("#browser-url").value === "http://localhost:5173/w3/agent#docs");
    for (let i = 2; i <= 6; i++) { __q("#browser-new-tab").click(); await __until(() => document.querySelectorAll(".browser-tab").length === i); }
    const off = await __until(() => __q(".browser-tab").dataset.loaded === "false");
    __q(".browser-tab button").click();
    const src = await __until(() => __q("#browser-frame") && __q("#browser-frame").getAttribute("src"));
    return { ok: moved && off && src === __cfg.previewBase + "/w3/agent#docs", detail: JSON.stringify({ moved, off, src }) };` },
  { name: "browser zoom scales the frame in 10% steps; the Inspect tab shows the picked element's styles", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toPickPage(h)} const key = (k) => __q("#browser-url").dispatchEvent(new KeyboardEvent("keydown", { key: k, metaKey: true, bubbles: true, cancelable: true }));
    const tf = () => __q("#browser-frame").style.transform;
    key("="); key("="); const up = await __until(() => tf() === "scale(1.2)"), label = __q("#browser-zoom") && __q("#browser-zoom").textContent;
    key("-"); const down = await __until(() => tf() === "scale(1.1)");
    for (let i = 0; i < 12; i++) key("-"); const floor = await __until(() => tf() === "scale(0.5)");
    key("0"); const reset = await __until(() => !tf() || tf() === "scale(1)");
    __q("#browser-pick").click(); await __until(() => __q("#browser-pick").getAttribute("aria-pressed") === "true");
    pick("#a"); await __until(() => __q("#chat-input").value.includes("#a"));
    __q("#browser-devtools").click(); await __until(() => __q("#browser-inspect-tab")); __q("#browser-inspect-tab").click();
    const panel = await __until(() => __q("#browser-inspect")) && __q("#browser-inspect").textContent;
    return { ok: up && label === "120%" && down && floor && reset && panel.includes("#a") && panel.includes("display") && panel.includes("SaveButton") && panel.includes("padding"),
             detail: JSON.stringify({ up, label, down, floor, reset, panel }) };` },
  { name: "⌘F in the Browser panel highlights matches inside the preview page and counts them", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toPickPage(h)} __q("#browser-url").dispatchEvent(new KeyboardEvent("keydown", { key: "f", metaKey: true, bubbles: true, cancelable: true }));
    const bar = await __until(() => __q("#browser #find-bar")), chatBar = document.querySelectorAll("#find-bar").length;
    __set(__q("#browser #find-bar input"), "a"); const counted = await __until(() => __q("#browser #find-count").textContent === "1 of 5");
    __key(__q("#browser #find-bar input"), "Enter"); const next = await __until(() => __q("#browser #find-count").textContent === "2 of 5");
    let hl = null; addEventListener("message", (e) => { if (e.data && e.data.testHl) hl = e.data.testHl; });
    __q("#browser-frame").contentWindow.postMessage({ testHl: 1 }, "*"); await __until(() => hl); const during = hl.join();
    __q("#browser #find-bar input").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    const closed = await __until(() => !__q("#browser #find-bar")); hl = null;
    __q("#browser-frame").contentWindow.postMessage({ testHl: 1 }, "*"); await __until(() => hl);
    return { ok: !!bar && chatBar === 1 && counted && next && closed && during === "5,1" && hl.join() === "0,0", detail: JSON.stringify({ bar: !!bar, chatBar, counted, next, closed, during, hl, count: __q("#find-count") && __q("#find-count").textContent }) };` },
  { name: "an agent request on an unloaded tab waits for its page to load again", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${h.toChat} ${h.shiftKey("B")} await __until(() => __q("#browser-url")); ${AGENT}
    const nav = await ask("b-000000000021", "navigate", { url: "http://localhost:5173/w3/agent" });
    for (let i = 1; i <= 5; i++) {
      __q("#browser-new-tab").click(); await __until(() => document.querySelectorAll(".browser-tab").length === i + 1);
      __set(__q("#browser-url"), "localhost:300" + i + "/w3/pick"); await __sleep(20); __q("#browser-url").form.requestSubmit();
      await __until(() => __q("#browser-frame"));
    }
    const unloaded = (__q('.browser-tab[data-agent="true"]') || {}).dataset?.loaded;
    const t0 = Date.now(), snap = await ask("b-000000000022", "snapshot"), ms = Date.now() - t0;
    return { ok: nav.ok && unloaded === "false" && snap.ok && snap.text.includes("Orders") && ms < 6000, detail: JSON.stringify({ nav, unloaded, snap, ms }) };` },
  { name: "a design-mode screenshot is taken before the element's number badge shows", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toPickPage(h)} let badges = null; addEventListener("message", (e) => { if (e.data && e.data.testBadges) badges = e.data.testBadges; });
    const core = __TAURI__.core, real = core.invoke, atShot = [];
    core.invoke = async (cmd, args) => { if (cmd !== "preview_snapshot") return real(cmd, args);
      badges = null; __q("#browser-frame").contentWindow.postMessage({ testBadges: 1 }, "*"); await __until(() => badges); atShot.push(badges.join()); return "/tmp/practorum-preview/b" + atShot.length + ".png"; };
    __q("#browser-design").click(); await __until(() => __q("#browser-design").getAttribute("aria-pressed") === "true");
    pick("#a"); await __until(() => atShot.length === 1); await __sleep(50); pick("#b"); await __until(() => atShot.length === 2);
    badges = null; const timer = setInterval(() => __q("#browser-frame").contentWindow.postMessage({ testBadges: 1 }, "*"), 100);
    const after = await __until(() => badges && badges.join() === "1,2"); clearInterval(timer);
    return { ok: atShot.join("|") === "|1" && after, detail: JSON.stringify({ atShot, badges }) };` },
  { name: "a design-mode screenshot is captured where the frame is when it is asked for: the pick's row does not move the frame first", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toPickPage(h)} const core = __TAURI__.core, real = core.invoke, moved = [];
    const top = () => __q("#browser-frame").getBoundingClientRect().top;
    for (let y; y !== top(); ) { y = top(); await __sleep(300); }   // the panel has finished opening (late on a slow machine)
    // WebKit captures a moment after it is asked: the frame must still be where the box was measured
    core.invoke = async (cmd, args) => { if (cmd !== "preview_snapshot") return real(cmd, args);
      const at = top(); await __sleep(100); moved.push(top() - at); return "/tmp/practorum-preview/m" + moved.length + ".png"; };
    __q("#browser-design").click(); await __until(() => __q("#browser-design").getAttribute("aria-pressed") === "true");
    pick("#a"); await __until(() => document.querySelectorAll(".pick-row").length === 1); pick("#b"); await __until(() => document.querySelectorAll(".pick-row").length === 2 && moved.length === 2);
    return { ok: moved.join() === "0,0", detail: JSON.stringify({ moved }) };` },
  { name: "⌘F, ⌘= and ⌘⇧T pressed inside the preview page work as in the panel", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toPickPage(h)} const key = (k) => __q("#browser-frame").contentWindow.postMessage({ testKey: k }, "*");
    key({ key: "f" }); await __sleep(150); const plain = !__q("#browser #find-bar");
    key({ key: "f", metaKey: true }); const find = await __until(() => __q("#browser #find-bar"));
    key({ key: "=", metaKey: true }); const zoom = await __until(() => __q("#browser-frame").style.transform === "scale(1.1)");
    __q("#browser-new-tab").click(); await __until(() => document.querySelectorAll(".browser-tab").length === 2);
    __set(__q("#browser-url"), "localhost:3000"); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __until(() => __q("#browser-url").value === "http://localhost:3000/" && __q("#browser-frame"));
    document.querySelectorAll(".browser-tab-close")[1].click(); await __until(() => document.querySelectorAll(".browser-tab").length === 1 && __q("#browser-frame"));
    key({ key: "t", metaKey: true, shiftKey: true }); const reopened = await __until(() => document.querySelectorAll(".browser-tab").length === 2);
    return { ok: plain && !!find && zoom && reopened, detail: JSON.stringify({ plain, find: !!find, zoom, reopened }) };` },
  { name: "the Browser panel button shows how many dev servers listen, with the panel closed", cfg: { ports: PORTS }, body: `
    ${h.runA} const two = await __until(() => __q("#panel-browser .port-count") && __q("#panel-browser .port-count").textContent === "2");
    const label = __q("#panel-browser").getAttribute("aria-label"), closed = !__q("#browser-url");
    window.__ports = [...__cfg.ports, { port: 3000, pid: 13, process: "ruby", title: "Rails" }]; dispatchEvent(new Event("focus"));
    const three = await __until(() => __q("#panel-browser .port-count").textContent === "3");
    return { ok: two && label.includes("2 dev servers running") && closed && three, detail: JSON.stringify({ two, label, closed, three }) };` },
  { name: "Save as copies the open file to the place picked in the save dialog the core shows (the page never names it)", cfg: { saveAs: "/Users/me/Desktop/README copy.md" }, body: `
    ${h.runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    __q('#files-list [data-path="README.md"]').click(); await __until(() => __q("#files-save-as"));
    __q("#files-save-as").click(); const call = await __until(() => __calls.find((x) => x.cmd === "save_file_as"));
    const told = await __until(() => document.body.textContent.includes("Saved a copy at /Users/me/Desktop/README copy.md"));
    return { ok: !!call && call.args.root === "/demo" && call.args.path === "README.md" && !("dest" in call.args) && told,
             detail: JSON.stringify({ call: call && call.args, told }) };` },
  { name: "each worktree row opens its folder in an editor or terminal", cfg: { trees: { keep: 20, branches: [], worktrees: [
      { path: "/demo/.practorum/pr-12", branch: "", kind: "pr", size: 1024, dirty: [], inUse: false, modified: 1797000000, missing: false }] } }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="worktrees"]').click();
    const menu = await __until(() => __q('.wt-row[data-path="/demo/.practorum/pr-12"] [id$="-menu"]'));
    menu.click(); await __until(() => __q('[data-app="com.microsoft.VSCode"]')); __q('[data-app="com.microsoft.VSCode"]').click();
    const call = await __until(() => __calls.find((x) => x.cmd === "open_in"));
    return { ok: !!call && call.args.root === "/demo/.practorum/pr-12" && call.args.path === "" && call.args.bundle === "com.microsoft.VSCode", detail: JSON.stringify(call && call.args) };` },
  { name: "the Files panel locks the open file while an agent turn runs in its folder", cfg: { chatCwd: "/demo", chatRunning: true }, body: `
    ${h.toChat} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    __q('#files-list [data-path="README.md"]').click(); await __until(() => __q("#files-edit"));
    const locked = await __until(() => __q("#files-edit").disabled && __q("#files-lock").getAttribute("aria-pressed") === "true");
    const title = __q("#files-lock").title;
    return { ok: locked && title.includes("agent"), detail: JSON.stringify({ locked, title, edit: __q("#files-edit").disabled }) };` },
  { name: "an editor already open when an agent turn starts in its folder turns read only: no typing, Save, ⌘S or autosave", cfg: { chatCwd: "/demo" }, body: `
    localStorage.setItem("practorum.autosave", "1");
    ${h.toChat} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    __q('#files-list [data-path="README.md"]').click(); (await __until(() => __q("#files-edit"))).click();
    const open = await __until(() => __q("#files-editor")); if (!open) return { ok: false, detail: "no editor" };
    __cfg.chatRunning = true; __on["chat-changed"] && __on["chat-changed"]({ payload: __q("#chat").dataset.chat });
    const ro = await __until(() => __q("#files-editor") && __q("#files-editor").readOnly && __q("#files-save").disabled, 5000);
    if (!__q("#files-editor")) return { ok: false, detail: "the editor closed: " + JSON.stringify(!!__q("#files-edit")) };
    __set(__q("#files-editor"), "typed anyway\\n");   // a change that still got in
    __key(__q("#files-editor"), "s", true); await __sleep(1500);
    return { ok: !!ro && __count("write_file") === 0, detail: JSON.stringify({ ro: !!ro, writes: __count("write_file") }) };` },
  { name: "the Browser panel turns on page alert, confirm and prompt once", cfg: {}, body: `
    ${toBrowser(h)} const on = await __until(() => __count("page_dialogs") === 1);
    ${h.shiftKey("B")} await __until(() => !__q("#browser-url")); ${h.shiftKey("B")} await __until(() => __q("#browser-url")); await __sleep(100);
    return { ok: on && __count("page_dialogs") === 1, detail: JSON.stringify({ n: __count("page_dialogs") }) };` },
  { name: "the right pane keeps tabs: a preview tab is replaced, double-click keeps it, drag reorders, Close others leaves one",
    cfg: { chatCwd: "/demo", chatTail: [{ event: "agent_message", text: "See `src/app.tsx`, `src/lib/util.ts` and `README.md`." }] }, body: `
    ${h.toChat} await __until(() => __q('.ref-link[data-path="README.md"]')); ${PANE}
    __q('.ref-link[data-path="src/app.tsx"]').click(); await __until(() => tab("file:/demo:src/app.tsx"));
    const italic = getComputedStyle(tab("file:/demo:src/app.tsx").querySelector("button")).fontStyle;
    __q('.ref-link[data-path="src/lib/util.ts"]').click(); await __until(() => tab("file:/demo:src/lib/util.ts"));
    const replaced = ids().join();
    tab("file:/demo:src/lib/util.ts").querySelector("button").dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    const kept = await __until(() => tab("file:/demo:src/lib/util.ts").dataset.preview === "false");
    __q('.ref-link[data-path="README.md"]').click(); await __until(() => tab("file:/demo:README.md"));
    __q("#panel-files").click(); await __until(() => tab("files"));
    const before = ids().join(), dt = new DataTransfer(), at = tab("file:/demo:src/lib/util.ts");
    tab("files").dispatchEvent(new DragEvent("dragstart", { bubbles: true, dataTransfer: dt }));
    at.dispatchEvent(new DragEvent("dragover", { bubbles: true, cancelable: true, dataTransfer: dt }));
    at.dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: dt }));
    const moved = await __until(() => ids()[0] === "files"), after = ids().join();
    tab("file:/demo:README.md").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    (await __until(() => __q('[data-act="others"]'))).click();
    const one = await __until(() => ids().length === 1), left = ids().join();
    const saved = JSON.parse(localStorage.getItem("practorum.panels")).chat.tabs.map((x) => x.id).join();
    return { ok: italic === "italic" && replaced === "file:/demo:src/lib/util.ts*" && kept && before === "file:/demo:src/lib/util.ts,file:/demo:README.md*,files"
               && moved && after === "files,file:/demo:src/lib/util.ts,file:/demo:README.md*" && one && left === "file:/demo:README.md*" && saved === "file:/demo:README.md",
             detail: JSON.stringify({ italic, replaced, kept, before, after, left, saved }) };` },
  { name: "a file tab with an unsaved edit stays open past five newer tabs, and closing it asks first", cfg: { chatCwd: "/demo", files: ["a.ts", "b.ts", "c.ts", "d.ts", "e.ts", "f.ts", "g.ts"] }, body: `
    ${h.toChat} ${PANE} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="a.ts"]'));
    const keep = async (p) => { __q('#files-list [data-path="' + p + '"]').dispatchEvent(new MouseEvent("dblclick", { bubbles: true })); await __until(() => tab("file:/demo:" + p) && __q("#side-panel .file-tab:not([hidden]) #preview-path")); };
    await keep("a.ts"); (await __until(() => __q("#files-edit"))).click(); __set(await __until(() => __q("#files-editor")), "edited a\\n");
    await __until(() => (__q("#preview-path") || {}).textContent === "● a.ts");
    for (const p of ["b.ts", "c.ts", "d.ts", "e.ts", "f.ts", "g.ts"]) { tab("files").querySelector("button").click(); await __until(() => __q('#files-list [data-path="' + p + '"]')); await keep(p); }
    tab("file:/demo:a.ts").querySelector("button").click();
    const kept = await __until(() => __q("#files-editor") && __q("#files-editor").value === "edited a\\n");
    if (!kept) return { ok: false, detail: "the edit was dropped: " + ids().join() };
    tab("file:/demo:a.ts").querySelector(".pane-tab-close").click();
    const asked = await __until(() => __q("#tab-discard")); __q("#tab-discard-cancel").click();
    const stays = await __until(() => !__q("#tab-discard") && tab("file:/demo:a.ts"));
    tab("file:/demo:g.ts").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    (await __until(() => __q('[data-act="others"]'))).click(); await __until(() => __q("#tab-discard"));
    const others = ids().length;   // nothing closes before the answer
    __q("#tab-discard-cancel").click(); await __until(() => !__q("#tab-discard"));
    tab("file:/demo:a.ts").querySelector(".pane-tab-close").click(); (await __until(() => __q("#tab-discard-ok"))).click();
    const closed = await __until(() => !tab("file:/demo:a.ts") && !__q("#tab-discard"));
    return { ok: !!kept && !!asked && !!stays && others === 8 && closed && !__calls.some((x) => x.cmd === "write_file"), detail: JSON.stringify({ kept: !!kept, asked: !!asked, stays: !!stays, others, closed, ids: ids() }) };` },
  { name: "Ctrl+Tab cycles the pane's tabs; a double-click in the file list or an edit keeps a file in a tab of its own",
    cfg: { chatCwd: "/demo", chatTail: [{ event: "agent_message", text: "See `src/app.tsx`." }] }, body: `
    ${h.toChat} ${PANE} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    __q('#files-list [data-path="README.md"]').dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    const own = await __until(() => tab("file:/demo:README.md") && tab("file:/demo:README.md").dataset.preview === "false" && (__q("#preview-path") || {}).textContent === "README.md");
    __q('.ref-link[data-path="src/app.tsx"]').click(); await __until(() => tab("file:/demo:src/app.tsx") && __q("#files-edit") && (__q("#preview-path") || {}).textContent === "src/app.tsx");
    __q("#files-edit").click(); const edited = await __until(() => tab("file:/demo:src/app.tsx").dataset.preview === "false");
    __q("#files-cancel").click();
    const on = () => (__q("#side-panel .pane-tab > button[aria-pressed=true]") || {}).parentElement?.dataset.tab;
    const ctrl = (shift) => __q("#side-panel").dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", ctrlKey: true, shiftKey: !!shift, bubbles: true, cancelable: true }));
    const start = on(); ctrl(); const next = await __until(() => on() === "files"); ctrl(); const wrap = await __until(() => on() === "file:/demo:README.md");
    ctrl(true); const back = await __until(() => on() === "files");
    return { ok: own && edited && ids().join() === "files,file:/demo:README.md,file:/demo:src/app.tsx" && start === "file:/demo:src/app.tsx" && next && wrap && back,
             detail: JSON.stringify({ own, edited, ids: ids(), start, next, wrap, back }) };` },
  { name: "/btw opens the side chat as a pane tab; a pull request link of this project opens a PR tab, another one the browser",
    cfg: { chatCwd: "/demo", projects: [{ name: "demo", repo: "/demo", defaults: {} }],
      chatTail: [{ event: "agent_message", text: "Opened [the PR](https://github.com/o/demo/pull/12) and [another](https://github.com/x/y/pull/3)." }] }, body: `
    ${h.toChat} ${PANE} ${h.say("/btw what is X")}
    const side = await __until(() => tab("side") && __q("#side-panel #side-chat .side-a"), 5000), inPane = !__q('[role="dialog"] #side-chat');
    const link = (text) => [...document.querySelectorAll("#chat-thread a")].find((a) => a.textContent === text);
    link("the PR").click(); const pr = await __until(() => tab("pr:/demo#12") && __q("#side-panel .pr-tile"));
    const view = (__calls.find((x) => x.cmd === "pr_view") || {}).args;
    link("another").click(); const other = await __until(() => __opened.includes("https://github.com/x/y/pull/3"));
    tab("side").querySelector(".pane-tab-close").click(); const closed = await __until(() => !__q("#side-chat"));
    return { ok: !!side && inPane && !!pr && view && view.repo === "/demo" && view.number === 12 && other && !tab("pr:/demo#3") && closed,
             detail: JSON.stringify({ side: !!side, inPane, pr: !!pr, view, other, opened: __opened, closed, ids: ids(), links: __calls.filter((x) => x.cmd === "pr_from_link").map((x) => x.args) }) };` },
  { name: "a side chat in the pane hides while another tile is active, never as a sheet, and shows again when its chat is back", cfg: { chatCwd: "/demo" }, body: `
    ${h.toChat} ${PANE} document.querySelectorAll("#chatlist .run")[1].dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true }));
    await __until(() => document.querySelectorAll("#chat-tiles .chat-tile").length === 2 && __q("#chat-input"));
    const tile = (on) => [...document.querySelectorAll("#chat-tiles .chat-tile")].find((x) => !!x.dataset.active === on);
    const first = tile(true).dataset.chat, other = tile(false);
    ${h.say("/btw what is X")}
    const side = await __until(() => tab("side") && __q("#side-panel #side-chat .side-a"), 5000);
    other.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    await __until(() => other.dataset.active); await __sleep(300);
    const sheet = !!__q('[role="dialog"]'), gone = !__q("#side-chat"), kept = !!tab("side");
    const mine = __q('#chat-tiles .chat-tile[data-chat="' + first + '"]'); mine.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    const back = await __until(() => mine.dataset.active && tab("side") && __q("#side-panel #side-chat .side-a") && !__q('[role="dialog"]'));
    return { ok: !!side && !sheet && gone && kept && !!back, detail: JSON.stringify({ side: !!side, sheet, gone, kept, back: !!back, ids: ids() }) };` },
  { name: "a pull request link in a chat with no folder for its panel opens in the browser",
    cfg: { projects: [{ name: "demo", repo: "/demo", defaults: {} }], chatTail: [{ event: "agent_message", text: "Opened [the PR](https://github.com/o/demo/pull/12)." }] }, body: `
    practorum.setRepo("/demo"); ${h.toChat} const a = await __until(() => [...document.querySelectorAll("#chat-thread a")].find((x) => x.textContent === "the PR"));
    a.click(); const opened = await __until(() => __opened.includes("https://github.com/o/demo/pull/12"));
    const why = __q("#panel-terminal").getAttribute("aria-disabled") === "true" && __q("#panel-terminal").title;
    return { ok: opened && __count("pr_from_link") === 0 && why === "This chat has no folder to work in", detail: JSON.stringify({ opened, opens: __opened, n: __count("pr_from_link"), why }) };` },
  { name: "Clear cookies and site data calls preview_clear_data and reloads the tab", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toPickPage(h)} const old = __q("#browser-frame");
    __q("#browser-more").click(); (await __until(() => __q('[data-act="clear-data"]'))).click();
    const reloaded = await __until(() => __count("preview_clear_data") === 1 && __q("#browser-frame") && __q("#browser-frame") !== old);
    return { ok: reloaded, detail: JSON.stringify({ n: __count("preview_clear_data"), same: __q("#browser-frame") === old }) };` },
  { name: "Shift+Enter in the terminal writes ESC[13;2u only while the program has the kitty keyboard codes on, and a reloaded panel attaches to its shell again with its recent output", cfg: {}, body: `
    sessionStorage.setItem("practorum.pty:/demo:1", "7"); window.__ptyAttach = { recent: "restored line\\r\\n$ ", seq: 3 };
    ${h.runA} __key(document.body, "j", true);
    const attached = await __until(() => __calls.some((x) => x.cmd === "pty_attach" && x.args.id === 7), 5000), opened = __count("pty_open");
    const ta = await __until(() => __q("#terminal textarea")); ta.focus();
    const shiftEnter = () => ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", keyCode: 13, shiftKey: true, bubbles: true, cancelable: true }));
    const writes = () => __calls.filter((x) => x.cmd === "pty_write").map((x) => x.args.data);
    const out = (data) => __on["pty-output"]({ payload: { id: 7, data } });
    await __until(() => __q("#terminal").term.buffer.active.getLine(0).translateToString(true) === "restored line");
    shiftEnter(); await __until(() => writes().length === 1);
    out("\\x1b[>1u"); await __sleep(50); shiftEnter(); await __until(() => writes().length === 2);
    out("\\x1b[<u"); await __sleep(50); shiftEnter(); await __until(() => writes().length === 3);
    const w = __calls.find((x) => x.cmd === "pty_write"), restored = __q("#terminal").term.buffer.active.getLine(0).translateToString(true);
    return { ok: attached && opened === 0 && restored === "restored line" && w && w.args.id === 7 && writes().join() === ["\\r", "\\x1b[13;2u", "\\r"].join(),
             detail: JSON.stringify({ attached, opened, restored, writes: writes() }) };` },
  { name: "after a reload every terminal tab attaches to its own shell, and output during the attach shows once, in order", cfg: {}, body: `
    sessionStorage.setItem("practorum.pty:/demo:1", "7"); sessionStorage.setItem("practorum.pty:/demo:3", "9");
    window.__ptyAttach = new Promise((r) => { window.__ptyGo = r; });
    ${h.runA} __key(document.body, "j", true);
    await __until(() => __calls.filter((x) => x.cmd === "pty_attach").length === 2 && __on["pty-output"], 5000);
    // the fake core keeps one listener per event: the last terminal's (slot 3, shell 9)
    const out = (seq, data) => __on["pty-output"]({ payload: { id: 9, seq, data } });
    out(3, "after it\\r\\n");   // arrives before the attach answers
    window.__ptyGo({ recent: "first\\r\\nin the snapshot\\r\\n", seq: 2 });
    const screen = () => { const b = document.querySelectorAll(".term-view")[1].term.buffer.active; return Array.from({ length: b.length }, (_, i) => b.getLine(i)?.translateToString(true) || "").filter(Boolean).join("|"); };
    await __until(() => screen().includes("after it")); out(2, "in the snapshot\\r\\n"); out(4, "last\\r\\n");   // 2 came late: shown already
    const text = await __until(() => screen().includes("last") && screen());
    const tabs = [...document.querySelectorAll(".term-tab")].length, ids = __calls.filter((x) => x.cmd === "pty_attach").map((x) => x.args.id).sort().join();
    return { ok: text === "first|in the snapshot|after it|last" && tabs === 2 && ids === "7,9" && __count("pty_open") === 0, detail: JSON.stringify({ text, tabs, ids, opened: __count("pty_open") }) };` },
  { name: "in the file viewer ⌘[ goes back to the previous file and a deleted file shows its banner", cfg: {}, body: `
    const core = __TAURI__.core, real = core.invoke; window.__gone = false;
    core.invoke = (cmd, args) => cmd === "file_stamp" && window.__gone ? (__calls.push({ cmd, args }), Promise.reject("file not found")) : real(cmd, args);
    ${h.runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    const path = () => (__q("#preview-path") || {}).textContent, key = (k, o) => __q("#files-list").dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...o }));
    __q('#files-list [data-path="README.md"]').click(); await __until(() => path() === "README.md");
    __set(__q("#files-filter"), "app"); await __until(() => __q('#files-list [data-path="src/app.tsx"]'));
    __q('#files-list [data-path="src/app.tsx"]').click(); await __until(() => path() === "src/app.tsx" && __q("#files-edit"));
    key("[", { metaKey: true }); const back = await __until(() => path() === "README.md");
    key("ArrowLeft", { altKey: true }); await __sleep(100); const stays = path() === "README.md";
    key("Escape"); const closed = await __until(() => !__q("#preview-path"));
    __q('#files-list [data-path="src/app.tsx"]').click(); await __until(() => path() === "src/app.tsx" && __q("#files-edit"));
    window.__gone = true; __on["file-changed"]({ payload: "/demo/src/app.tsx" });
    const banner = await __until(() => __q("#file-gone") && __q("#preview").hidden);
    __q("#file-restore").click(); const editor = await __until(() => __q("#files-editor") && __q("#files-editor").value === "const a = 0\\n");
    __q("#files-save").click(); const w = await __until(() => __calls.find((x) => x.cmd === "write_file"));
    return { ok: back && stays && closed && banner && editor && w && w.args.path === "src/app.tsx" && w.args.create === true && w.args.expect === undefined && w.args.text === "const a = 0\\n",
             detail: JSON.stringify({ back, stays, closed, banner, editor, w: w && w.args }) };` },
  { name: "Esc and ⌘[ in the file viewer act only there: the chat is not stopped and the app does not go back", cfg: { chatCwd: "/demo" }, body: `
    ${h.toChat} let stops = 0, reached = []; addEventListener("practorum:stop-chat", () => stops++); addEventListener("keydown", (e) => reached.push(e.key));
    __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    const path = () => (__q("#preview-path") || {}).textContent, key = (k, o) => __q("#files-list").dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...o }));
    __q('#files-list [data-path="README.md"]').click(); await __until(() => path() === "README.md");
    __set(__q("#files-filter"), "app"); await __until(() => __q('#files-list [data-path="src/app.tsx"]'));
    __q('#files-list [data-path="src/app.tsx"]').click(); await __until(() => path() === "src/app.tsx");
    key("[", { metaKey: true }); const back = await __until(() => path() === "README.md");
    key("Escape"); const closed = await __until(() => !__q("#preview-path")); await __sleep(50);
    return { ok: back && closed && stops === 0 && reached.length === 0, detail: JSON.stringify({ back, closed, stops, reached }) };` },
  { name: "a dragged region in an HTML file preview attaches one screenshot of that rect to the chat; Pick puts an element in the chat box",
    cfg: { chatCwd: "/demo", files: ["site/index.html", "README.md"] }, body: `
    ${h.toChat} ${SHOTS} __q("#panel-files").click(); await __until(() => __q("#files-filter"));
    __set(__q("#files-filter"), "index"); await __until(() => __q('#files-list [data-path="site/index.html"]'));
    let ready = false; addEventListener("message", (e) => { if (e.data && e.data.practorumPreview === 1 && e.data.kind === "page") ready = true; });
    __q('#files-list [data-path="site/index.html"]').click();
    const frame = await __until(() => __q("#preview-html")); await __until(() => ready, 5000);
    frame.contentWindow.postMessage({ testFake: "pick" }, "*"); frame.contentWindow.postMessage({ testFake: "region" }, "*"); await __sleep(150);
    const unasked = !__q("#chat-input").value.includes("#fake") && !__calls.some((x) => x.cmd === "preview_snapshot");
    __q("#html-region").click(); const on = await __until(() => __q("#html-region").getAttribute("aria-pressed") === "true");
    frame.contentWindow.postMessage({ testFake: "region" }, "*");   // armed now, but an answer without the ask's number is not taken
    frame.contentWindow.postMessage({ testDrag: [10, 10, 60, 40] }, "*");
    const snap = await __until(() => __calls.find((x) => x.cmd === "preview_snapshot")), chips = await __until(() => document.querySelectorAll(".attachment").length === 1);
    const f = frame.getBoundingClientRect(), a = snap && snap.args, off = __q("#html-region").getAttribute("aria-pressed") === "false";
    __q("#html-pick").click(); await __until(() => __q("#html-pick").getAttribute("aria-pressed") === "true");
    frame.contentWindow.postMessage({ testClick: "#go" }, "*"); const picked = await __until(() => __q("#chat-input").value.includes("#go"));
    return { ok: unasked && on && chips && off && Math.abs(a.x - (f.left + 10)) < 2 && Math.abs(a.y - (f.top + 10)) < 2 && Math.abs(a.width - 50) < 2 && Math.abs(a.height - 30) < 2
               && __q(".attachment").title === "/tmp/practorum-preview/pick-1.png" && __q("#chat-input").value.includes("site/index.html") && picked,
             detail: JSON.stringify({ unasked, on, chips, off, a, f: [f.left, f.top], box: __q("#chat-input").value, picked }) };` },
  { name: "an HTML file preview that navigates itself off its file server shows its file again", cfg: { files: ["site/index.html"] }, body: `
    ${h.runA} __q("#panel-files").click(); await __until(() => __q("#files-filter"));
    __set(__q("#files-filter"), "index"); await __until(() => __q('#files-list [data-path="site/index.html"]'));
    const seen = []; addEventListener("message", (e) => { if (e.data && e.data.practorumPreview === 1 && e.data.kind === "page") seen.push(e.data.url); });
    __q('#files-list [data-path="site/index.html"]').click();
    const frame = await __until(() => __q("#preview-html")), home = __cfg.previewBase + "/w3/agent";
    await __until(() => seen.includes(home), 5000);
    const away = home.replace("127.0.0.1", "localhost"); frame.contentWindow.postMessage({ testGo: away }, "*");
    const left = await __until(() => seen.includes(away), 5000), back = await __until(() => seen.indexOf(away) >= 0 && seen.lastIndexOf(home) > seen.indexOf(away), 5000);
    return { ok: left && back, detail: JSON.stringify({ seen }) };` },
  { name: "PDF find lists the matching pages and the rail jumps to one; further pages load in batches of 20", cfg: { files: ["docs/big.pdf"] }, body: `
    const core = __TAURI__.core, real = core.invoke, PNG = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg";
    const texts = Array.from({ length: 45 }, (_, i) => "page " + (i + 1) + (i === 2 || i === 32 ? " the needle is here" : ""));
    document.head.insertAdjacentHTML("beforeend", "<style>.pdf-page{width:300px;height:400px}</style>");   // pages the size of real ones
    core.invoke = (cmd, args) => { if (cmd !== "render_pdf") return real(cmd, args); __calls.push({ cmd, args }); const from = args.from || 0;
      return Promise.resolve({ pages: Array.from({ length: Math.max(0, Math.min(args.count || 20, 20, 45 - from)) }, () => PNG), from, total: 45, texts }); };
    ${h.runA} __q("#panel-files").click(); await __until(() => __q("#files-filter")); __set(__q("#files-filter"), "big");
    await __until(() => __q('#files-list [data-path="docs/big.pdf"]'));
    __q('#files-list [data-path="docs/big.pdf"]').click(); await __until(() => document.querySelectorAll("#pdf-rail .pdf-thumb").length >= 20);
    __q("#files").dispatchEvent(new KeyboardEvent("keydown", { key: "f", metaKey: true, bubbles: true, cancelable: true }));
    const input = await __until(() => __q("#pdf-find input")); __set(input, "needle");
    const listed = await __until(() => [...document.querySelectorAll("#pdf-find .pdf-hit")].map((b) => b.dataset.page).join() === "2,32");
    const count = __q("#pdf-find-count").textContent;
    __q('#pdf-find .pdf-hit[data-page="32"]').click();
    const loaded = await __until(() => __q('#preview-pdf .pdf-page[data-page="32"]'));
    const batch = __calls.filter((x) => x.cmd === "render_pdf").map((x) => (x.args.from || 0) + ":" + (x.args.count || "")).join();
    const view = __q('#preview-pdf .pdf-page[data-page="32"]').parentElement.getBoundingClientRect(), at = () => __q('#preview-pdf .pdf-page[data-page="32"]').getBoundingClientRect();
    const shown = await __until(() => Math.abs(at().top - view.top) < 20);
    __q('#pdf-rail .pdf-thumb[data-page="1"]').click(); const page2 = await __until(() => Math.abs(__q('#preview-pdf .pdf-page[data-page="1"]').getBoundingClientRect().top - view.top) < 20);
    return { ok: listed && count === "2 pages" && !!loaded && batch.startsWith("0:,20:20") && shown && page2,
             detail: JSON.stringify({ listed, count, loaded: !!loaded, batch, shown, page2, top: at().top, viewTop: view.top }) };` },
  { name: "the files panel shows a CSV as a table and a .docx as rendered text; a video shows its poster", cfg: { files: ["data.csv", "memo.docx", "clip.mov"] }, body: `
    const core = __TAURI__.core, real = core.invoke;
    core.invoke = (cmd, args) => cmd === "read_file" && args.path === "data.csv" ? (__calls.push({ cmd, args }), Promise.resolve('name,qty\\n"Smith, J",3\\n"say ""hi""",4\\n')) : real(cmd, args);
    ${h.runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="data.csv"]'));
    __q('#files-list [data-path="data.csv"]').click();
    const table = await __until(() => __q("#preview-table"));
    const cells = [...document.querySelectorAll("#preview-table tr")].map((r) => [...r.children].map((c) => c.textContent).join("|"));
    __q("#files-source").click(); const src = await __until(() => !__q("#preview-table") && __q("#preview .preview-text"));
    __q('#files-list [data-path="memo.docx"]').click();
    const doc = await __until(() => __q("#preview-office")), sandbox = doc && doc.getAttribute("sandbox"), srcdoc = doc && doc.getAttribute("srcdoc");
    await __sleep(150);
    __q('#files-list [data-path="clip.mov"]').click(); const poster = await __until(() => __q("#preview-poster") || __q("#preview-video"));   // wave 13: it plays
    __q("#video-open").click(); const opened = await __until(() => __calls.some((x) => x.cmd === "open_file" && x.args.path === "clip.mov"));
    return { ok: cells.join("/") === "name|qty/Smith, J|3/say \\"hi\\"|4" && !!src && sandbox === "" && srcdoc.includes("Hello from Word") && !window.__ran && !!poster && opened,
             detail: JSON.stringify({ cells, src: !!src, sandbox, srcdoc, ran: window.__ran, poster: !!poster, opened }) };` },
  ...["light", "dark"].map((theme) => ({ name: "no serious accessibility problems on the wave 3 browser surfaces, " + theme,
    cfg: { proxy: true, chatCwd: "/demo", ports: PORTS, axe: true, settings: { theme }, storage: { "practorum.browser.history": JSON.stringify(["http://localhost:3001/"]) } }, body: `
    const found = []; const scan = async (where) => { await __sleep(400);
      const r = await axe.run(document, { iframes: false, resultTypes: ["violations"] });
      for (const v of r.violations) if (v.impact === "serious" || v.impact === "critical") found.push(where + ": " + v.id + " " + v.nodes.map((n) => n.target.join(" ")).join(" | ")); };
    ${h.toChat} ${h.shiftKey("B")} await __until(() => __q("#browser-blank .blank-port")); await scan("blank tab");
    __q("#browser-ports").click(); await __until(() => __q(".port-row")); await scan("ports list"); __q("#browser-ports").click();
    __set(__q("#browser-url"), "localhost:5173/w3/pick"); await __sleep(20); __q("#browser-url").form.requestSubmit();
    await __until(() => __q(".browser-tab button").textContent === "Pick page", 5000);
    const pick = (sel) => __q("#browser-frame").contentWindow.postMessage({ testClick: sel }, "*");
    __q("#browser-design").click(); await __until(() => __q("#browser-design").getAttribute("aria-pressed") === "true");
    pick("#a"); await __until(() => __q(".pick-row")); pick("#c"); await __until(() => document.querySelectorAll(".pick-row").length === 2); await scan("design notes");
    __q("#browser-devtools").click(); await __until(() => __q("#browser-inspect-tab")); __q("#browser-inspect-tab").click(); await __until(() => __q("#browser-inspect")); await scan("inspect");
    __q("#browser-url").dispatchEvent(new KeyboardEvent("keydown", { key: "f", metaKey: true, bubbles: true, cancelable: true })); await __until(() => __q("#browser #find-bar")); await scan("find in the page");
    ${AGENT} await ask("b-000000000021", "snapshot"); await __until(() => __q("#agent-bar")); await scan("agent bar");
    __q("#agent-take").click(); await __until(() => __q("#agent-back")); await scan("user has control");
    __set(__q("#browser-url"), "localhost:5173/w3/down"); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __until(() => __q("#page-down"), 5000); await scan("dev server down");
    return { ok: found.length === 0, detail: found.join(" ; ") || "clean" };` })),
];
