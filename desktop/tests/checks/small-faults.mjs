// Small faults of the UI, 2026-12-22: one check for each.
const PASTE = `const paste = (el, types) => { const dt = new DataTransfer(); for (const [k, v] of Object.entries(types)) dt.setData(k, v);
  el.focus(); el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true })); };`;
// two files of 10,000 lines, each in two hunks
const LONG = ["a.ts", "b.ts"].map((f) => `diff --git a/${f} b/${f}\n--- a/${f}\n+++ b/${f}\n` + [101, 5201].map((at) => `@@ -${at},2500 +${at},2500 @@\n`
  + Array.from({ length: 2500 }, (_, i) => `-const old${at + i} = "${f}"\n+const new${at + i} = "${f}"`).join("\n")).join("\n")).join("\n") + "\n";
const CARD = (changes) => "```practorum-card\n" + JSON.stringify({ type: "setting", changes }) + "\n```";

export default (h) => [
  { name: "a path with a line and a column in a reply opens the file at the line", cfg: { chatCwd: "/demo", chatTail: [{ event: "agent_message", text: "It fails at `src/app.py:2:5`, see also `src/app.py:1-2`." }] }, body: `
    ${h.toChat} const ref = await __until(() => [...document.querySelectorAll(".ref-link")].find((x) => x.textContent === "src/app.py:2"));
    if (!ref) return { ok: false, detail: "no link" };
    ref.click(); const mark = await __until(() => __q("#preview-line-mark"));
    const read = __calls.filter((x) => x.cmd === "read_file").pop(), refs = [...document.querySelectorAll(".ref-link")].map((x) => x.dataset.path).join();
    return { ok: refs === "src/app.py,src/app.py" && !!mark && mark.dataset.line === "2" && read.args.path === "src/app.py", detail: JSON.stringify({ refs, line: mark && mark.dataset.line }) };` },
  { name: "a pasted table cell with line breaks stays one row", cfg: {}, body: `
    ${PASTE} ${h.toChat} const box = await __until(() => __q("#chat-input"));
    paste(box, { "text/html": "<table><tr><th>k</th><th>v</th></tr><tr><td>one<br>two</td><td><p>a</p><p>b</p></td></tr></table>", "text/plain": "k v" });
    await __until(() => box.value.includes("two"));
    return { ok: box.value.trim() === "| k | v |\\n| --- | --- |\\n| one two | a b |", detail: JSON.stringify(box.value) };` },
  { name: "a settings card whose value is already set shows as applied after the chat is opened again", cfg: { chatCwd: "/demo", settings: { theme: "light", density: "compact" }, chatTail: [
      { event: "agent_message", text: CARD([{ key: "theme", value: "light" }]) },
      { event: "agent_message", text: CARD([{ key: "density", value: "compact" }, { key: "textSize", value: "l" }]) }] }, body: `
    ${h.toChat} await __until(() => document.querySelectorAll(".rich-card").length === 2);
    const [one, two] = document.querySelectorAll(".rich-card"), state = (one.querySelector(".setting-state") || {}).textContent;
    const none = !one.querySelector(".setting-apply"), label = two.querySelector(".setting-apply").textContent;
    two.querySelector(".setting-apply").click(); (await __until(() => __q("#setting-confirm-apply"))).click();
    const note = await __until(() => __calls.find((x) => x.cmd === "chat_note"));
    return { ok: state === "Applied" && none && label === "Apply…" && note.args.text === "Settings changed: Text size → Large" && two.querySelector(".setting-state").textContent === "Applied",
             detail: JSON.stringify({ state, none, label, note: note && note.args.text }) };` },
  { name: "tooltips, the sidebar, the palette and the chat's menu show a shortcut's new key, and no key once it is turned off", cfg: { chatCwd: "/demo", settings: { sidebarHidden: false, shortcutsOff: ["forward"],
      shortcutKeys: { palette: "meta+alt+k", back: "meta+alt+b", terminal: "meta+alt+j", list: "meta+alt+l", autonomy: "meta+alt+o", spec: "meta+alt+s", stop: "F6", "rail-up": "meta+alt+u" } } }, body: `
    ${h.toChat} const got = { back: __q("#nav-back").title, forward: __q("#nav-forward").title, terminal: __q("#panel-terminal").title, header: __q("header kbd").textContent,
      box: document.getElementById(__q("#chat-input").getAttribute("aria-describedby")).textContent.split(". ")[1], rail: __q("#rail-hint").textContent };
    __set(__q("#chat-input"), "/"); const row = await __until(() => __q('[data-cmd="access"]')); got.access = row.querySelector("[data-slot=command-shortcut]").textContent;
    __key(document.activeElement, "Escape"); await __until(() => !__q('[data-cmd="access"]'));
    __q("header kbd").parentElement.click(); got.palette = (await __until(() => __q('[data-cmd="sidebar"]'))).querySelector("[data-slot=command-shortcut]").textContent;
    const want = { back: "Back (⌘⌥B)", forward: "Forward", terminal: "Terminal (⌘⌥J)", header: "⌘⌥K", box: "Command Option S turns Plan first on or off",
      rail: "Drag a section, or press Command Option U or Option Shift Down on it, to change the order.", access: "⌘⌥O", palette: "⌘⌥L" };
    const bad = Object.keys(want).filter((k) => got[k] !== want[k]);
    return { ok: !bad.length, detail: JSON.stringify(bad.map((k) => [k, got[k]])) };` },
  { name: "a file tab with an unsaved edit has a sign and says so, also while another tab is open", cfg: { chatCwd: "/demo", files: ["a.ts", "b.ts"] }, body: `
    const tab = (p) => __q('#side-panel .pane-tab[data-tab="file:/demo:' + p + '"]'), sign = (p) => tab(p).querySelector('button > [aria-label="Unsaved edit"]');
    ${h.toChat} __q("#panel-files").click();
    const keep = async (p) => { (await __until(() => __q('#files-list [data-path="' + p + '"]'))).dispatchEvent(new MouseEvent("dblclick", { bubbles: true })); await __until(() => tab(p) && (__q("#side-panel .file-tab:not([hidden]) #preview-path") || {}).textContent === p); };
    await keep("a.ts"); (await __until(() => __q("#files-edit"))).click(); const clean = !sign("a.ts"); __set(await __until(() => __q("#files-editor")), "edited a\\n");
    await __until(() => __q("#preview-path").textContent === "● a.ts");
    __q('#side-panel .pane-tab[data-tab="files"] button').click(); await keep("b.ts");
    return { ok: clean && !!sign("a.ts") && !sign("b.ts"), detail: JSON.stringify({ clean, a: tab("a.ts").textContent, b: tab("b.ts").textContent }) };` },
  { name: "the same /btw question, and the same quoted text, reach the side chat a second time", cfg: { chatCwd: "/demo", chatTail: [{ event: "agent_message", text: "The port is 8080." }] }, body: `
    ${h.toChat} const asked = () => __count("side_chat"), answers = (n) => __until(() => document.querySelectorAll(".side-a").length === n);
    ${h.say("/btw what is X")} await __until(() => asked() === 1); await answers(1);
    ${h.say("/btw what is X")} const twice = await __until(() => asked() === 2); await answers(2);
    const quote = async () => { const p = [...document.querySelectorAll("#chat-thread p")].find((x) => x.textContent === "The port is 8080."), r = document.createRange(); r.selectNodeContents(p);
      const s = getSelection(); s.removeAllRanges(); s.addRange(r); document.dispatchEvent(new Event("selectionchange")); p.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
      (await __until(() => __q(".sel-side"))).click(); return __until(() => (__q("#side-input") || {}).value === "> The port is 8080.\\n\\n"); };
    const first = await quote(); __set(__q("#side-input"), ""); await __until(() => !__q(".sel-side")); const again = await quote();
    return { ok: twice && first && again && asked() === 2, detail: JSON.stringify({ asked: asked(), first, again }) };` },
  // Chrome's Tab reaches these without it, so the check reads the attribute WebKit goes by
  { name: "the first Tab makes plain buttons and checkboxes Tab stops for WebKit; those kept out of the order, and disabled ones, stay out", cfg: { chatCwd: "/demo", files: ["a.ts", "b.ts"] }, body: `
    ${h.toChat} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="b.ts"]'));
    const plain = document.body.appendChild(document.createElement("button")), off = document.body.appendChild(document.createElement("button")), out = document.body.appendChild(document.createElement("button"));
    const box = document.body.appendChild(document.createElement("input")); box.type = "checkbox"; off.disabled = true; out.tabIndex = -1;
    const row = __q("#chatlist .run"), before = row.getAttribute("tabindex");
    __key(document.body, "a"); const early = row.getAttribute("tabindex"); __key(document.body, "Tab");
    const tree = [...document.querySelectorAll("#files-list .file-row")].map((r) => r.tabIndex).join(), at = [row, plain, box, off, out].map((e) => e.getAttribute("tabindex"));
    const missed = [...document.querySelectorAll("button:not([tabindex], :disabled)")].length;
    return { ok: before === null && early === null && at.join() === "0,0,0,,-1" && tree === "0,-1" && !missed, detail: JSON.stringify({ before, early, at, tree, missed }) };` },
  { name: "in full screen the empty place of the window buttons goes away, and comes back after", cfg: {}, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => c === "plugin:window|is_fullscreen" ? !!window.__full : orig(c, a); }
    ${h.toChat} const left = () => Math.round(__q("#nav-back").getBoundingClientRect().left), full = (on) => { window.__full = on; __on["tauri://resize"]?.({ payload: {} }); };
    const got = [left()]; full(true); await __until(() => left() < 40); got.push(left()); full(false); await __until(() => left() === got[0]); got.push(left());
    __q("#sidebar-fold").click(); await __until(() => __q("#sidebar").dataset.collapsed && left() === 76); got.push(left()); full(true); await __until(() => left() < 40); got.push(left());
    return { ok: got[0] === 76 && got[1] < 40 && got[2] === 76 && got[3] === 76 && got[4] < 40, detail: got.join() };` },
  { name: "a diff of 20,000 lines draws only the lines near the view; find, the page's find, a comment, Expand, Split and Viewed still work", cfg: { runStatus: "done", logTail: h.MERGED, diff: LONG, fileLength: 9000 }, body: `
    ${h.runA} __q('[data-tab="changes"]').click(); await __until(() => __q("#diff-view .hljs-keyword"));
    const rows = () => document.querySelectorAll("#diff-view .diff-row").length, file = (f) => __q('.diff-file[data-path="' + f + '"]'), out = {};
    const main = __q("#main-view"), seen = (e) => { const r = e && e.getBoundingClientRect(), m = main.getBoundingClientRect(); return !!r && r.height > 0 && r.top >= m.top && r.bottom <= m.bottom; };
    out.few = rows() > 20 && rows() < 1000; const start = rows(), high = file("a.ts").getBoundingClientRect().height;
    const num = (f, n) => file(f).querySelector('.diff-row[data-new="' + n + '"]');
    __set(__q("#diff-filter"), "new6000 "); await __until(() => __q("#diff-find-count")?.textContent === "1 of 2");
    __key(__q("#diff-filter"), "Enter"); out.find = await __until(() => seen(__q(".diff-match-current")) && __q(".diff-match-current").parentElement.closest(".diff-file").dataset.path === "b.ts");
    __set(__q("#diff-filter"), ""); await __until(() => !__q("#diff-find-count"));
    out.height = Math.abs(file("a.ts").getBoundingClientRect().height - high) < 2;
    num("b.ts", 6000).querySelector(".comment-line").click(); __set(await __until(() => __q("#diff-view textarea")), "why this"); await __until(() => !__q(".save-comment").disabled); __q(".save-comment").click();
    out.comment = await __until(() => __q(".diff-note")?.textContent.includes("why this"));
    main.scrollTop = 0; await __until(() => !seen(num("b.ts", 6000))); out.kept = !!__q(".diff-note") && __q("#review-bar").textContent.includes("1 comment");
    document.activeElement.blur(); __key(document.body, "f", true); __set(await __until(() => __q("#find-bar input")), "old7000 "); await __until(() => __q("#find-count").textContent === "1 of 2");
    out.pageFind = await __until(() => { const r = file("a.ts").querySelector('.diff-row[data-old="7000"]'); return seen(r); });
    __key(__q("#find-bar input"), "Escape"); await __until(() => !__q("#find-bar"));
    const text = file("a.ts").textContent; out.text = text.includes("new101 ") && text.includes("new2321 ") && text.includes("new7700 ");
    const up = file("a.ts").querySelectorAll('.diff-expand[data-dir="up"]')[1]; up.scrollIntoView({ block: "center" }); up.click(); out.expand = await __until(() => num("a.ts", 5181));
    __q('[data-layout="split"]').click(); await __until(() => !rows()); out.split = await __until(() => { const n = document.querySelectorAll("#diff-view .comment-line").length; return n > 20 && n < 3000; });
    file("a.ts").querySelector(".diff-viewed").click(); out.viewed = await __until(() => !file("a.ts").querySelector(".comment-line") && __q("#diff-viewed").textContent === "1 of 2 viewed");
    const bad = Object.keys(out).filter((k) => !out[k]); return { ok: !bad.length, detail: JSON.stringify({ bad, start, end: rows() }) };` },
];
