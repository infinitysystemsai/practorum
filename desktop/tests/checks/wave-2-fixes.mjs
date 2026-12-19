// Wave 2 review fixes: the default export gets the helpers of ui-check.mjs (h.toChat, h.card …) and returns these checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands (none yet).
export const stub = ``;

const toasts = `const toastEls = () => [...document.querySelectorAll("[data-sonner-toast]")];
    const undoIn = (el) => [...el.querySelectorAll("button")].find((b) => b.textContent === "Undo");`;

export default (h) => [
  { name: "fixes: Undo on the first of two archive toasts brings back only that run", cfg: { runStatus: "done" }, body: `
    ${toasts}
    const row = (n) => __q('#runlist [data-key="run:/demo/.practorum/' + n + '"]');
    const archive = async (n) => { row(n).querySelector(".row-menu").click(); await __until(() => __q(".row-archive")); __q(".row-archive").click(); await __until(() => !row(n)); };
    practorum.setRepo("/demo"); await __until(() => row("run-a") && row("run-old"));
    await archive("run-a"); await __until(() => toastEls().length === 1); await archive("run-old"); await __until(() => toastEls().length === 2);
    const first = toastEls().find((el) => el.dataset.index === "1"); undoIn(first).click();
    const back = await __until(() => row("run-a")); await __sleep(300);
    const last = __calls.filter((x) => x.cmd === "set_organize" && x.args.key === "archived").pop().args.value;
    return { ok: !!back && !row("run-old") && JSON.stringify(last) === '["/demo/.practorum/run-old"]', detail: JSON.stringify({ back: !!back, old: !!row("run-old"), last }) };` },
  { name: "fixes: a bulk Archive in the Archived chats view changes nothing and offers no Undo", cfg: {}, body: `
    ${toasts}
    __chats.c2.archived = true;
    __q('.mtab[data-mode="chat"]').click(); await __until(() => __q('#chat-chips-list [data-f="archived"]')); __q('#chat-chips-list [data-f="archived"]').click();
    const row = await __until(() => __q('#chatlist [data-key="chat:c2"]'));
    __q("#bulk-toggle").click(); await __until(() => __q(".row-pick")); row.querySelector(".row-pick").click(); await __sleep(50);
    __q("#list-bulk .bulk-archive").click(); const shown = await __until(() => toastEls().length);
    const undo = toastEls().some(undoIn), calls = __calls.filter((x) => x.cmd === "archive_chat").map((x) => x.args);
    return { ok: !!shown && !undo && calls.every((a) => a.archived) && __chats.c2.archived === true, detail: JSON.stringify({ shown: !!shown, undo, calls, text: toastEls().map((e) => e.textContent) }) };` },
  { name: "fixes: with Runs and Chats hidden from the sidebar their lists still show when their page is open", cfg: {}, body: `
    const hide = async (id) => { __q('#rail [data-rail="' + id + '"]').dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 40, clientY: 200 }));
      await __until(() => __q(".rail-hide")); __q(".rail-hide").click(); await __until(() => !__q('#rail [data-rail="' + id + '"]')); };
    practorum.setRepo("/demo"); await __until(() => __q("#runlist .run"));
    await hide("runs"); const runs = await __until(() => __q("#runlist .run"));
    await hide("chat"); __q("#rail-more").click(); await __until(() => __q('.more-item[data-rail="chat"]')); __q('.more-item[data-rail="chat"]').click();
    const chats = await __until(() => __q("#chatlist .run"));
    return { ok: !!runs && !!chats, detail: JSON.stringify({ runs: !!runs, chats: !!chats }) };` },
  { name: "fixes: a track picked in the sidebar is not opened again the next time the page opens", cfg: { ...h.WS_CFG, inbox: h.INBOX,
      tracks: [...h.WS_CFG.tracks, { ...h.WS_CFG.tracks[0], id: "w2", name: "Two" }] }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q('#rail .recent[data-key="ws:w2"]'));
    __q('#rail .recent[data-key="ws:w2"]').click(); const two = await __until(() => (__q("#ws-title") || {}).textContent === "Two");
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => !__q("#tracks"));
    __cfg.tracks = __cfg.tracks.filter((w) => w.id !== "w2");   // deleted meanwhile
    __q('.mtab[data-mode="tracks"]').click(); const first = await __until(() => (__q("#ws-title") || {}).textContent === "Ship export");
    return { ok: two && first, detail: JSON.stringify({ two, first, title: (__q("#ws-title") || {}).textContent }) };` },
  { name: "fixes: applying a saved view without look settings puts the list back on the default look", cfg: { settings: { listLook: { runs: { sort: "name", since: "week", pr: "with", hide: ["progress"] } } },
      org: { pinned: [], archived: [], sections: [], views: [{ name: "Plain", mode: "runs", filter: "", q: "", project: "/demo" }], snoozed: {} } }, body: `
    practorum.setRepo("/demo"); await __until(() => __q('#views .view[data-name="Plain"]'));
    __q('#views .view[data-name="Plain"] .view-apply').click();
    const look = await __until(() => { const l = (JSON.parse(localStorage.getItem("practorum.settings")).listLook || {}).runs; return l && !l.sort && !l.since && !l.pr && !l.hide && l; });
    return { ok: !!look, detail: JSON.stringify((JSON.parse(localStorage.getItem("practorum.settings")).listLook || {}).runs) };` },
  { name: "fixes: with the sidebar folded the Reviews list has a project switcher, and one #repo is on screen open or folded",
    cfg: { ...h.REVIEW_CFG, projects: [{ name: "demo", repo: "/demo", defaults: {} }, { name: "api", repo: "/api", defaults: {} }], settings: { project: "demo" } }, body: `
    practorum.setRepo("/demo"); await __until(() => __q('.mtab[data-mode="reviews"]')); __q('.mtab[data-mode="reviews"]').click();
    __key(document.body, "\\\\", true); const sw = await __until(() => __q("#sidebar[data-collapsed]") && __q("#reviews #repo"));
    await __until(() => document.querySelectorAll("#repo").length === 1); const one = document.querySelectorAll("#repo").length;   // the folding sidebar's own leaves when it has slid away
    sw.click(); await __until(() => __q('.project[data-name="api"]')); __q('.project[data-name="api"]').click();
    const switched = await __until(() => __calls.some((x) => x.cmd === "pr_list" && x.args.repo === "/api"));
    await __until(() => !__q('[role="menu"]')); __key(document.body, "\\\\", true); const unfolded = await __until(() => !__q("#sidebar[data-collapsed]") && !__q("#reviews #repo"));
    const open = document.querySelectorAll("#repo").length;
    return { ok: !!sw && one === 1 && switched && unfolded && open === 1, detail: JSON.stringify({ sw: !!sw, one, switched, unfolded, open }) };` },
  { name: "fixes: renaming an archived project that is open shows no Archived toast", cfg: { projects: [{ name: "demo", repo: "/demo", defaults: {}, archived: true }], settings: { project: "demo" } }, body: `
    await __until(() => (__q("#repo") || {}).textContent?.includes("demo"));
    __q("#repo").click(); await __until(() => __q("#rename-project")); __q("#rename-project").click(); await __until(() => __q("#project-rename-input"));
    __set(__q("#project-rename-input"), "Demo app"); await __sleep(30); __q("#project-rename-save").click();
    await __until(() => __calls.some((x) => x.cmd === "save_project" && x.args.project.name === "Demo app")); await __sleep(400);
    const texts = [...document.querySelectorAll("[data-sonner-toast]")].map((e) => e.textContent);
    return { ok: !texts.some((x) => x.includes("Archived")), detail: JSON.stringify(texts) };` },
  { name: "fixes: a settings card never turns a run limit off, a batch confirmation lists each change, and a repeated key refuses the card",
    cfg: { chatCwd: "/demo", chatTail: [{ event: "agent_message", text: [
      h.card({ type: "setting", changes: [{ key: "budgetUsd", value: 0 }, { key: "idleMinutes", value: 0 }, { key: "budgetUsd", value: 5 }] }),
      h.card({ type: "setting", changes: [{ key: "idleMinutes", value: 0 }, { key: "textSize", value: "l" }] }),
      h.card({ type: "setting", changes: [{ key: "textSize", value: "l" }, { key: "density", value: "compact" }] })].join("\n\n") }] }, body: `
    ${h.toChat} await __until(() => document.querySelectorAll(".rich-card, .rich-card-bad").length === 3);
    const repeated = (__q(".rich-card-bad") || {}).textContent || "";
    const idle = __q('.rich-card .setting-change[data-key="idleMinutes"]'), idleState = idle && idle.dataset.state;
    const batch = [...document.querySelectorAll(".rich-card")].find((c) => c.querySelector('[data-key="density"]'));
    batch.querySelector(".setting-apply").click(); const dlg = await __until(() => __q("#setting-confirm"));
    const text = dlg.textContent;
    return { ok: repeated.includes("budgetUsd") && idleState === "refused" && text.includes("Text size") && text.includes("Large") && text.includes("Tool rows") && text.includes("Compact"),
             detail: JSON.stringify({ repeated, idleState, text }) };` },
  { name: "fixes: a draft link whose new chat could not be made puts its text in no chat", cfg: {}, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (cmd, args) => { if (cmd === "new_chat") { __calls.push({ cmd, args }); throw "disk full"; } return orig(cmd, args); };
    practorum.setRepo("/demo"); await __until(() => __on["deep-link"]);
    __cfg.link = { draft: "hidden words" }; __on["deep-link"]({ payload: null });
    await __until(() => __count("new_chat") > 0);
    __q('.mtab[data-mode="chat"]').click(); await __until(() => __q('#chatlist [data-key="chat:c1"]')); __q('#chatlist [data-key="chat:c1"] .run').click();
    const box = await __until(() => __q("#chat-input")); await __sleep(800);
    return { ok: !!box && !box.value.includes("hidden words"), detail: JSON.stringify({ box: !!box, value: box && box.value }) };` },
  { name: "fixes: a draft link puts its text in the chat it just made", cfg: {}, body: `
    practorum.setRepo("/demo"); await __until(() => __on["deep-link"]);
    __cfg.link = { draft: "fresh words" }; __on["deep-link"]({ payload: null });
    const got = await __until(() => __q("#chat") && __q("#chat").dataset.chat === "c3" && (__q("#chat-input") || {}).value === "fresh words");
    return { ok: got, detail: JSON.stringify({ chat: (__q("#chat") || {}).dataset?.chat, value: (__q("#chat-input") || {}).value }) };` },
];
