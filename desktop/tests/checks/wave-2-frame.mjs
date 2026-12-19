// Wave 2 (frame) checks: the default export gets the helpers of ui-check.mjs (h.toChat, h.say, h.PICK …) and returns
// this part's checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
export const stub = `
    case "wiki_read": return cfg.wiki || null;`;

// the h1 sizes of the main view per page, and any text under 10 px on screen
const typeLook = `
  const sizes = {}, small = new Set();
  const look = async (where, ready) => {
    await __until(ready, 4000);
    sizes[where] = [...document.querySelectorAll("#main-view h1")].filter((e) => e.getClientRects().length).map((e) => getComputedStyle(e).fontSize).join("/") || "none";
    for (const el of document.querySelectorAll("body *")) {
      if (!el.getClientRects().length || el.closest("svg")) continue;
      if ([...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim()) && parseFloat(getComputedStyle(el).fontSize) < 10) small.add(where + ": <" + el.tagName.toLowerCase() + "> " + el.textContent.trim().slice(0, 20));
    }
  };`;

export default (h) => [
  { name: "every page's title is a 24 px h1 and no text on the main screens is under 10 px", cfg: { ...h.AXE_CFG, ...h.REVIEW_CFG, ...h.WS_CFG, inbox: h.INBOX, autos: h.AUTOS }, body: `
    ${typeLook}
    practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-a"); await look("runs", () => __q("#run-title"));
    for (const [m, ready] of [["inbox", () => __q(".inbox-item")], ["sessions", () => __q(".session-row")], ["automations", () => __q(".auto-row")],
        ["stats", () => __q("#stats-days")], ["tracks", () => __q("#ws-title")], ["wiki", () => __q("#wiki h1")], ["settings", () => __q("[data-tab]")]]) {
      __q('.mtab[data-mode="' + m + '"]').click(); await look(m, ready);
    }
    __q('.mtab[data-mode="reviews"]').click(); await __until(() => __q(".pr-row")); __q('.pr-row[data-number="12"]').click(); await look("reviews", () => __q("#pr-detail h1"));
    __q("#repo").click(); await __until(() => __q("#project-readiness")); __q("#project-readiness").click(); await look("readiness", () => __q("#readiness-view h1"));
    const bad = Object.entries(sizes).filter(([, s]) => s !== "24px");
    return { ok: Object.keys(sizes).length === 10 && !bad.length && !small.size, detail: JSON.stringify({ sizes, small: [...small].slice(0, 8) }) };` },
  { name: "the sidebar labels every place, lists a run, a chat and a track together, and ⌘\\ hides it and shows it again", cfg: { ...h.WS_CFG, inbox: h.INBOX }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
    const ids = "inbox,runs,chat,tracks,reviews,automations,stats,wiki,readiness,sessions,connectors".split(",");
    const unlabeled = ids.filter((id) => { const b = __q('#rail [data-rail="' + id + '"]'); return !b || !b.innerText.trim(); });
    const together = await __until(() => __q('#rail .recent[data-key="run:/demo/.practorum/run-a"]') && __q('#rail .recent[data-key="chat:c1"]') && __q('#rail .recent[data-key="ws:w1"]'));
    __q('#rail .recent[data-key="ws:w1"]').click(); const ws = await __until(() => (__q("#ws-title") || {}).textContent === "Ship export");
    __key(document.body, "\\\\", true); const folded = await __until(() => __q("#sidebar[data-collapsed]") && !__q("#rail"));   // folded, the sidebar leaves whole
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).sidebarHidden === true;
    __key(document.body, "\\\\", true); const open = await __until(() => !__q("#sidebar[data-collapsed]") && __q('#rail [data-rail="runs"]').innerText.trim() === "Runs");
    __key(document.body, "/", true); const listed = !!(await __until(() => __q("#shortcuts") && __q("#shortcuts").textContent.includes("Hide or show the sidebar")));
    return { ok: !unlabeled.length && !!together && ws && !!folded && saved && !!open && listed, detail: JSON.stringify({ unlabeled, together: !!together, ws, folded: !!folded, saved, open: !!open, listed }) };` },
  { name: "⌘\\ turned off in Settings leaves the sidebar as it is", cfg: { settings: { shortcutsOff: ["sidebar"] } }, body: `
    await __until(() => __q("#sidebar")); __key(document.body, "\\\\", true); await __sleep(300);
    return { ok: !!__q("#sidebar") && !__q("#sidebar[data-collapsed]"), detail: "collapsed=" + !!__q("#sidebar[data-collapsed]") };` },
  { name: "the sidebar is axe clean in both themes, open and folded", cfg: { ...h.AXE_CFG, ...h.WS_CFG, inbox: h.INBOX, axe: true }, body: h.axeScan + `
    for (const theme of ["light", "dark"]) {
      localStorage.setItem("practorum.settings", JSON.stringify({ ...JSON.parse(localStorage.getItem("practorum.settings") || "{}"), theme }));
      dispatchEvent(new StorageEvent("storage", { key: "practorum.settings" })); await __until(() => document.documentElement.classList.contains("dark") === (theme === "dark"));
      practorum.setRepo("/demo"); __q('.mtab[data-mode="runs"]').click(); await __until(() => __q("#runlist .run")); await scan(theme + ": runs");
      __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q("#rail .recent")); await scan(theme + ": inbox with recent items");
      __key(document.body, "\\\\", true); await __until(() => __q("#sidebar[data-collapsed]")); await scan(theme + ": folded");
      __key(document.body, "\\\\", true); await __until(() => !__q("#sidebar[data-collapsed]"));
    }
    ` + h.axeResult },
  { name: "settings tabs sit under Workspace, Agents, Safety and Support, and each opens with a 24 px title and one line about it", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("[data-tab]"));
    const groups = [...document.querySelectorAll("[data-settings-group]")].map((g) => g.querySelector("h2, [role=heading]")?.textContent).join();
    const tabs = [...document.querySelectorAll("[data-settings-group] [data-tab]")].map((b) => b.dataset.tab), all = [...document.querySelectorAll("[data-tab]")].filter((b) => b.offsetParent).length;
    const bad = [];
    for (const tab of tabs) {
      __q('[data-tab="' + tab + '"]').click();
      const ok = await __until(() => { const h = __q("#settings-title"), d = __q("#settings-title-desc");
        return h && h.tagName === "H1" && getComputedStyle(h).fontSize === "24px" && h.textContent === __q('[data-tab="' + tab + '"]').textContent && d && d.textContent.trim().length > 10; });
      if (!ok) bad.push(tab);
      const title = __q("#settings-title")?.textContent;   // the page title is never repeated by a heading under it
      if ([...document.querySelectorAll("h2, h3")].some((x) => x.offsetParent && x.textContent === title)) bad.push(tab + ":repeated");
    }
    return { ok: groups === "Workspace,Agents,Safety,Support" && tabs.length === all && tabs.length >= 18 && !bad.length, detail: JSON.stringify({ groups, tabs: tabs.length, all, bad }) };` },
  { name: "at 1400 px lists and tables use the width (Inbox, Automations, Stats over 1000 px) and the chat and the wiki read in a 720 to 800 px column", cfg: { width: 1400, sessions: h.AXE_CFG.sessions, inbox: h.INBOX, autos: h.AUTOS, stats: h.STATS, wiki: { pages: [{ slug: "a", title: "A", markdown: "Some text." }] } }, body: `
    const w = (el) => el ? Math.round(el.getBoundingClientRect().width) : 0, got = {};
    practorum.setRepo("/demo");
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item")); got.inbox = w(__q(".inbox-item"));
    __q('.mtab[data-mode="automations"]').click(); await __until(() => __q("#autos-list")); got.autos = w(__q("#autos-list"));
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats-days")); got.stats = w(__q("#stats-days"));
    __q('.mtab[data-mode="sessions"]').click(); await __until(() => __q("#sessions table")); got.sessions = w(__q("#sessions table"));
    __q('.mtab[data-mode="chat"]').click(); await __until(() => __q("#chatlist .run")); __q("#chatlist .run").click(); await __until(() => __q("#chat-thread")); got.chat = w(__q("#chat > div"));
    __q('.mtab[data-mode="wiki"]').click(); await __until(() => __q("#wiki-body .wiki-read")); got.wiki = w(__q("#wiki-body .wiki-read"));
    const wide = ["inbox", "autos", "stats", "sessions"].every((k) => got[k] >= 1000 && got[k] <= 1200), read = ["chat", "wiki"].every((k) => got[k] >= 720 && got[k] <= 800);
    return { ok: wide && read, detail: JSON.stringify(got) };` },
  { name: "a list that loads slower than 300 ms shows skeleton rows (runs, reviews, automations); a fast one never does", cfg: { listDelay: 900, ...h.REVIEW_CFG, autos: h.AUTOS }, body: `
    let seen = 0; new MutationObserver(() => { if (__q(".skeleton-row")) seen++; }).observe(document.body, { childList: true, subtree: true });
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (cmd, args) => { if (cmd === "pr_list" || cmd === "list_automations") await __sleep(900); return orig(cmd, args); };
    const t0 = performance.now(); practorum.setRepo("/demo");
    const early = await __until(() => __q("#runlist .skeleton-row"), 250) && performance.now() - t0 < 300;   // a slow machine may look late
    const runs = await __until(() => __q("#runlist .skeleton-row"), 800), runsGone = await __until(() => __q("#runlist .run") && !__q("#runlist .skeleton-row"), 2000);
    __q('.mtab[data-mode="reviews"]').click(); const prs = await __until(() => __q("#pr-list .skeleton-row"), 900), prsGone = await __until(() => __q(".pr-row") && !__q(".skeleton-row"), 2000);
    __q('.mtab[data-mode="automations"]').click(); const autos = await __until(() => __q("#autos-list .skeleton-row"), 900), autosGone = await __until(() => __q(".auto-row") && !__q(".skeleton-row"), 2000);
    __TAURI__.core.invoke = orig; seen = 0;
    __q('.mtab[data-mode="reviews"]').click(); await __until(() => __q(".pr-row")); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q(".auto-row")); await __sleep(400);
    return { ok: !early && !!runs && runsGone && !!prs && prsGone && !!autos && autosGone && seen === 0, detail: JSON.stringify({ early: !!early, runs: !!runs, runsGone, prs: !!prs, prsGone, autos: !!autos, autosGone, fastSeen: seen }) };` },
  { name: "a run with a PR shows a #12 chip that opens the PR; a chat on a branch shows the branch", cfg: { ...h.REVIEW_CFG }, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (cmd, args) => { const r = await orig(cmd, args);
      if (cmd === "list_runs") return r.map((x) => x.space.endsWith("run-a") ? { ...x, pr: "https://github.com/o/r/pull/12", branch: "practorum/run-a" } : { ...x, pr: "", branch: "" });
      if (cmd === "list_chats") return r.map((c) => c.id === "c1" ? { ...c, branch: "practorum/chat-c1" } : c);
      return r; };
    practorum.setRepo("/demo"); const chip = await __until(() => __q('#runlist [data-key="run:/demo/.practorum/run-a"] .row-pr'));
    const text = chip && chip.textContent, none = !__q('#runlist [data-key="run:/demo/.practorum/run-old"] .row-pr');
    chip.click(); const opened = await __until(() => (__q("#pr-detail") || {}).dataset?.number === "12");
    __q('.mtab[data-mode="chat"]').click(); const branch = await __until(() => (__q('#chatlist [data-key="chat:c1"] .row-branch') || {}).textContent === "practorum/chat-c1");
    return { ok: text === "#12" && none && opened && branch, detail: JSON.stringify({ text, none, opened, branch }) };` },
  { name: "the Open PRs view lists only runs with a PR, Needs me only rows with an open Inbox item, and a saved view keeps its icon and colour", cfg: { inbox: [h.INBOX[0]] }, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (cmd, args) => { const r = await orig(cmd, args);
      return cmd === "list_runs" ? r.map((x) => x.space.endsWith("run-old") ? { ...x, pr: "https://github.com/o/r/pull/7", branch: "practorum/run-old" } : x) : r; };
    const shown = () => [...document.querySelectorAll("#runlist .run .nm")].map((e) => e.textContent).join();
    practorum.setRepo("/demo"); await __until(() => shown() === "run-a,run-old");
    __q('#views [data-builtin="prs"]').click(); const prs = await __until(() => shown() === "run-old") && __q('#views [data-builtin="prs"]').getAttribute("aria-pressed") === "true";
    __q('#views [data-builtin="needs"]').click(); const needs = await __until(() => shown() === "run-a");
    __q('#views [data-builtin="needs"]').click(); const all = await __until(() => shown() === "run-a,run-old");
    __q("#save-view").click(); await __until(() => __q("#name-input")); __set(__q("#name-input"), "Hot");
    __q('#view-icons [data-icon="flag"]').click(); __q('#view-colors [data-color="red"]').click();
    await __until(() => __q('#view-colors [data-color="red"]').getAttribute("aria-checked") === "true" && __q('#view-icons [data-icon="flag"]').getAttribute("aria-checked") === "true"); __q("#name-save").click();
    const saved = await __until(() => __calls.some((x) => x.cmd === "set_organize" && x.args.key === "views" && x.args.value.some((v) => v.name === "Hot" && v.icon === "flag" && v.color === "red")));
    const drawn = await __until(() => __q('#views .view[data-name="Hot"] [data-icon="flag"][data-color="red"]'));
    return { ok: prs && needs && all && saved && !!drawn, detail: JSON.stringify({ prs, needs, all, saved, drawn: !!drawn, rows: shown() }) };` },
  { name: "the open run stays in Running after its status becomes done until another run is opened", cfg: { listLive: true, liveDoneAt: 1200, settings: { sidebarGroup: "status" } }, body: `
    const groupOf = (n) => __q('#runlist [data-key="run:/demo/.practorum/' + n + '"]')?.closest("[data-group]")?.dataset.group;
    practorum.setRepo("/demo"); await __until(() => groupOf("run-live") === "group:running");
    practorum.selectRun("/demo/.practorum/run-live"); await __until(() => __q('#runlist [data-key="run:/demo/.practorum/run-live"] .run.sel'));
    const done = await __until(() => __q("#run-badge") && __q("#run-badge").textContent.toLowerCase().includes("done"), 6000);
    await __sleep(300); const held = groupOf("run-live");
    __q('#runlist [data-key="run:/demo/.practorum/run-a"] .run').click(); const moved = await __until(() => groupOf("run-live") === "group:done");
    return { ok: !!done && held === "group:running" && moved, detail: JSON.stringify({ done: !!done, held, moved }) };` },
  { name: "the row menu Rename renames the chat without opening it; Fork creates a forked chat; Copy link copies its practorum:// link", cfg: {}, body: `
    navigator.clipboard.writeText = async (x) => { window.__copied = x; };
    const menu = async (key, item) => { __q('#chatlist [data-key="' + key + '"] .row-menu').click(); const at = "[data-open] " + item; await __until(() => __q(at)); __q(at).click(); };
    __q('.mtab[data-mode="chat"]').click(); await __until(() => __q('#chatlist [data-key="chat:c2"]'));
    await menu("chat:c2", ".row-rename"); await __until(() => __q("#name-input")); const pre = __q("#name-input").value;
    __set(__q("#name-input"), "renamed two"); await __sleep(30); __q("#name-save").click();
    const renamed = await __until(() => __calls.some((x) => x.cmd === "rename_chat" && x.args.id === "c2" && x.args.title === "renamed two"));
    const notOpened = !__calls.some((x) => x.cmd === "read_chat" && x.args.id === "c2");
    await __until(() => !__q("#name-dialog"));
    await menu("chat:c1", ".row-fork"); const t0 = Date.now(), asked = await __until(() => __calls.some((x) => x.cmd === "fork_chat" && x.args.id === "c1")), dt = Date.now() - t0;
    const forked = asked && await __until(() => __q('#chatlist [data-key="chat:c9"]'));
    await menu("chat:c1", ".row-link"); const link = await __until(() => window.__copied);
    const want = "practorum://open?target=" + encodeURIComponent("chat:c1");
    return { ok: pre === "chat two" && renamed && notOpened && !!forked && link === want, detail: JSON.stringify({ pre, renamed, notOpened, forked: !!forked, asked, dt, link }) };` },
  { name: "archiving a run then Undo in the toast restores it to the list and set_organize gets the old archived list; the bulk bar's Archive offers Undo too", cfg: { runStatus: "done", org: { pinned: [], archived: ["/demo/.practorum/run-x"], sections: [], views: [], snoozed: {} } }, body: `
    const row = (n) => __q('#runlist [data-key="run:/demo/.practorum/' + n + '"]');
    const undo = () => [...document.querySelectorAll("[data-sonner-toast] button")].find((b) => b.textContent === "Undo");
    const sets = () => __calls.filter((x) => x.cmd === "set_organize" && x.args.key === "archived").map((x) => x.args.value.join("+"));
    practorum.setRepo("/demo"); await __until(() => row("run-old"));
    row("run-old").querySelector(".row-menu").click(); await __until(() => __q(".row-archive")); __q(".row-archive").click();
    const hidden = await __until(() => !row("run-old")); const u = await __until(undo); u.click();
    const back = await __until(() => row("run-old"));
    __q("#bulk-toggle").click(); await __until(() => __q(".row-pick")); row("run-a").querySelector(".row-pick").click(); await __sleep(50);
    __q("#list-bulk .bulk-archive").click(); await __until(() => !row("run-a"));
    const newest = () => [...document.querySelectorAll('[data-sonner-toast][data-index="0"] button')].find((b) => b.textContent === "Undo");   // the bulk archive's own toast
    await __until(newest); newest().click();
    const bulkBack = await __until(() => row("run-a"));
    const want = ["/demo/.practorum/run-x+/demo/.practorum/run-old", "/demo/.practorum/run-x", "/demo/.practorum/run-x+/demo/.practorum/run-a", "/demo/.practorum/run-x"].join();
    return { ok: hidden && !!back && !!bulkBack && sets().join() === want, detail: JSON.stringify({ hidden, back: !!back, bulkBack: !!bulkBack, sets: sets() }) };` },
  { name: "sorting the run list by name and hiding the progress field changes row order and drops .feat-progress; both are saved and a view keeps them", cfg: { listLive: true, runStatus: "done" }, body: `
    const shown = () => [...document.querySelectorAll("#runlist .run .nm")].map((e) => e.textContent).join();
    const pick = async (sel) => { __q("#list-customize").click(); await __until(() => __q(sel)); __q(sel).click(); await __until(() => !__q('[role="menu"]')); };
    practorum.setRepo("/demo"); await __until(() => shown() === "run-a,run-old,run-live");
    const before = !!__q("#runlist .feat-progress");
    await pick('[data-sort="name"]'); const sorted = await __until(() => shown() === "run-a,run-live,run-old");
    await pick('[data-field="progress"]'); const dropped = await __until(() => !__q("#runlist .feat-progress"));
    const look = (JSON.parse(localStorage.getItem("practorum.settings")).listLook || {}).runs || {};
    __q("#save-view").click(); await __until(() => __q("#name-input")); __set(__q("#name-input"), "Tidy"); await __sleep(30); __q("#name-save").click();
    const view = await __until(() => (__calls.filter((x) => x.cmd === "set_organize" && x.args.key === "views").pop()?.args.value || []).find((v) => v.name === "Tidy"));
    return { ok: before && sorted && dropped && look.sort === "name" && (look.hide || []).includes("progress") && view && view.sort === "name" && view.hide.includes("progress"),
             detail: JSON.stringify({ before, sorted, dropped, look, view, rows: shown() }) };` },
  { name: "applying a view then Previous restores the earlier filter; Reset clears it", cfg: { org: { pinned: [], archived: [], sections: [], views: [{ name: "Failing", mode: "runs", filter: "failed", q: "", project: "/demo" }], snoozed: {} } }, body: `
    const on = () => __q('#run-chips [aria-pressed="true"]')?.dataset.f;
    practorum.setRepo("/demo"); await __until(() => __q('#views .view[data-name="Failing"]'));
    const none = !__q("#view-previous");
    __q('#run-chips [data-f="running"]').click(); __set(__q("#run-search"), "run"); await __until(() => on() === "running");
    __q('#views .view[data-name="Failing"] .view-apply').click(); const applied = await __until(() => on() === "failed" && __q("#run-search").value === "");
    __q("#view-previous").click(); const back = await __until(() => on() === "running" && __q("#run-search").value === "run");
    __q("#view-reset").click(); const reset = await __until(() => on() === "all" && __q("#run-search").value === "" && !__q("#view-reset"));
    return { ok: none && applied && back && reset, detail: JSON.stringify({ none, applied, back, reset, on: on() }) };` },
  { name: "renaming a section and moving it up saves sections in the new order with the new name; ⌥⇧↓ on its header moves it back", cfg: { org: { pinned: [], archived: [], views: [], snoozed: {},
      sections: [{ name: "Alpha", items: ["run:/demo/.practorum/run-a"] }, { name: "Bravo", items: ["run:/demo/.practorum/run-old"] }] } }, body: `
    const saved = () => (__calls.filter((x) => x.cmd === "set_organize" && x.args.key === "sections").pop()?.args.value || []).map((x) => x.name + ":" + x.items.length).join();
    const head = (n) => __q('#runlist [data-group="section:' + n + '"] .section-head');
    const menu = async (n, item) => { head(n).querySelector(".section-menu").click(); await __until(() => __q(item)); __q(item).click(); };
    practorum.setRepo("/demo"); await __until(() => head("Bravo"));
    await menu("Bravo", ".section-rename"); await __until(() => __q("#name-input")); const pre = __q("#name-input").value;
    __set(__q("#name-input"), "Beta"); await __sleep(30); __q("#name-save").click();
    const renamed = await __until(() => saved() === "Alpha:1,Beta:1" && head("Beta"));
    await __until(() => !__q("#name-dialog")); await menu("Beta", ".section-up"); const up = await __until(() => saved() === "Beta:1,Alpha:1");
    const order = await __until(() => [...document.querySelectorAll("#runlist .section-head")].map((e) => e.dataset.section).join() === "Beta,Alpha");
    head("Beta").focus(); head("Beta").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    const down = await __until(() => saved() === "Alpha:1,Beta:1");
    return { ok: pre === "Bravo" && !!renamed && up && order && down, detail: JSON.stringify({ pre, renamed: !!renamed, up, order, down, saved: saved() }) };` },
  { name: "holding Control shows 1–9 on rows after 500 ms and Control+2 opens the second row; it can be turned off", cfg: {}, body: `
    const ctrl = (type, key) => document.body.dispatchEvent(new KeyboardEvent(type, { key, ctrlKey: type === "keydown", bubbles: true, cancelable: true }));
    practorum.setRepo("/demo"); await __until(() => document.querySelectorAll("#runlist .run").length === 2);
    ctrl("keydown", "Control"); await __sleep(250); const early = document.querySelectorAll("#runlist .row-hint").length;
    const hints = await __until(() => [...document.querySelectorAll("#runlist .row-hint")].map((e) => e.textContent).join() === "1,2", 1500);
    ctrl("keydown", "2"); const opened = await __until(() => __calls.some((x) => x.cmd === "read_run" && x.args.space === "/demo/.practorum/run-old"));
    ctrl("keyup", "Control"); const gone = await __until(() => !__q("#runlist .row-hint"));
    localStorage.setItem("practorum.settings", JSON.stringify({ ...JSON.parse(localStorage.getItem("practorum.settings")), shortcutsOff: ["row-n"] }));
    ctrl("keydown", "1"); await __sleep(300); const off = !__calls.some((x) => x.cmd === "read_run" && x.args.space === "/demo/.practorum/run-a");
    __key(document.body, "/", true); const listed = !!(await __until(() => __q("#shortcuts") && __q("#shortcuts").textContent.includes("Open the first to ninth row of the list")));
    return { ok: early === 0 && !!hints && opened && gone && off && listed, detail: JSON.stringify({ early, hints: !!hints, opened, gone, off, listed }) };` },
  { name: "grouping by time puts a run modified today under Today and one from 10 days ago under Older; by status a run done 10 days ago folds into Older", cfg: { runStatus: "done" }, body: `
    const orig = __TAURI__.core.invoke, now = Date.now() / 1000;
    __TAURI__.core.invoke = async (cmd, args) => { const r = await orig(cmd, args);
      return cmd === "list_runs" ? r.map((x) => ({ ...x, modified: x.space.endsWith("run-a") ? now - 60 : now - 10 * 86400 })) : r; };
    const groupOf = (n) => __q('#runlist [data-key="run:/demo/.practorum/' + n + '"]')?.closest("[data-group]")?.dataset.group;
    const by = async (g) => { __q("#group-by").click(); await __until(() => __q('[data-group-by="' + g + '"]')); __q('[data-group-by="' + g + '"]').click(); };
    practorum.setRepo("/demo"); await __until(() => document.querySelectorAll("#runlist .run").length === 2);
    await by("time"); const time = await __until(() => groupOf("run-a") === "group:today" && groupOf("run-old") === "group:older");
    const names = [...document.querySelectorAll("#runlist .list-group")].map((g) => g.getAttribute("aria-label")).join();
    await by("status"); const status = await __until(() => groupOf("run-a") === "group:done" && groupOf("run-old") === "group:older");
    return { ok: time && names === "Today,Older" && status, detail: JSON.stringify({ time, names, status, a: groupOf("run-a"), old: groupOf("run-old") }) };` },
  { name: "archiving a running run asks first and Cancel keeps it in the list; the bulk bar asks too", cfg: { runStatus: "running" }, body: `
    const row = (n) => __q('#runlist [data-key="run:/demo/.practorum/' + n + '"]'), archives = () => __calls.filter((x) => x.cmd === "set_organize" && x.args.key === "archived").length;
    practorum.setRepo("/demo"); await __until(() => row("run-a"));
    row("run-a").querySelector(".row-menu").click(); await __until(() => __q(".row-archive")); __q(".row-archive").click();
    const asked = await __until(() => __q("#archive-confirm"));
    [...__q("#archive-confirm").querySelectorAll("button")].find((b) => b.textContent === "Cancel").click(); await __until(() => !__q("#archive-confirm"));
    await __sleep(200); const kept = !!row("run-a") && archives() === 0;
    __q("#bulk-toggle").click(); await __until(() => __q(".row-pick")); row("run-old").querySelector(".row-pick").click(); await __sleep(50);
    __q("#list-bulk .bulk-archive").click(); const bulkAsked = await __until(() => __q("#list-bulk-archive"));
    __q("#list-bulk-archive-yes").click(); const archived = await __until(() => !row("run-old") && archives() === 1);
    return { ok: !!asked && kept && !!bulkAsked && archived, detail: JSON.stringify({ asked: !!asked, kept, bulkAsked: !!bulkAsked, archived }) };` },
  { name: "hiding Wiki removes it from the rail and More lists it; More opens it and shows it again", cfg: {}, body: `
    const rail = () => [...document.querySelectorAll("#rail [data-rail]")].map((b) => b.dataset.rail);
    practorum.setRepo("/demo"); await __until(() => __q('#rail [data-rail="wiki"]'));
    const none = !__q("#rail-more");
    __q('#rail [data-rail="wiki"]').dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 40, clientY: 400 }));
    await __until(() => __q(".rail-hide")); __q(".rail-hide").click();
    const gone = await __until(() => !rail().includes("wiki") && __q("#rail-more"));
    const saved = (JSON.parse(localStorage.getItem("practorum.settings")).railHidden || []).join();
    __q("#rail-more").click(); const listed = await __until(() => __q('.more-item[data-rail="wiki"]'));
    __q('.more-item[data-rail="wiki"]').click(); const opened = await __until(() => __q("#wiki"));
    __q("#rail-more").click(); await __until(() => __q('.more-show[data-rail="wiki"]')); __q('.more-show[data-rail="wiki"]').click();
    const back = await __until(() => rail().includes("wiki") && !__q("#rail-more"));
    return { ok: none && !!gone && saved === "wiki" && !!listed && !!opened && back, detail: JSON.stringify({ none, gone: !!gone, saved, listed: !!listed, opened: !!opened, back }) };` },
  { name: "the project menu renames the open project and keeps its repo; Archive hides it from the menu and Archived projects brings it back", cfg: { projects: [{ name: "api", repo: "/api", defaults: {} }, { name: "demo", repo: "/demo", defaults: {} }], settings: { project: "demo" } }, body: `
    const open = async (sel) => { __q("#repo").click(); await __until(() => __q(sel)); __q(sel).click(); };
    await __until(() => (__q("#repo") || {}).textContent?.includes("demo"));
    await open("#rename-project"); await __until(() => __q("#project-rename-input")); const pre = __q("#project-rename-input").value;
    __set(__q("#project-rename-input"), "Demo app"); await __sleep(30); __q("#project-rename-save").click();
    const renamed = await __until(() => __calls.some((x) => x.cmd === "save_project" && x.args.previous === "demo" && x.args.project.name === "Demo app" && x.args.project.repo === "/demo"));
    await __until(() => __q("#repo").textContent.includes("Demo app"));
    await open("#archive-project"); const archived = await __until(() => __calls.some((x) => x.cmd === "save_project" && x.args.project.archived === true));
    __q("#repo").click(); await __until(() => __q('.project[data-name="api"]')); const hidden = !__q('.project[data-name="Demo app"]') && !!__q('.project-archived[data-name="Demo app"]');
    __q('.project-archived[data-name="Demo app"]').click(); const back = await __until(() => __calls.some((x) => x.cmd === "save_project" && x.args.project.archived === false));
    return { ok: pre === "demo" && renamed && archived && hidden && back, detail: JSON.stringify({ pre, renamed, archived, hidden, back }) };` },
];
