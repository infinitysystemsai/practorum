// wave-9-shell checks: the default export gets the helpers of ui-check.mjs and returns its checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.

export const stub = ``;

const toLooks = `__click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="appearance"]'); await __until(() => __q("#set-ui-font"));`;
// the font field's list, opened: the options' text
const fontList = `async () => { const input = __q("#set-ui-font"); input.focus(); input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
  await __until(() => !!__q('[role="listbox"]')); return [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent.trim()); }`;

const PAL = `const inp = () => __q("[cmdk-input]"); await practorum.openPalette(); await __until(() => inp());`;

const WS = [{ id: "e1", name: "Ship docs", goal: "g", repo: "/demo", engine: "claude-code", chat: "c1", approve_plan: true, max_parallel: 2, max_per_day: 6, created: 1 }];

// a key down on the page: "meta+shift+i" and the like; returns the event
const KEY = `const press = (el, test) => { const p = test.split("+"), key = p.pop();
  const e = new KeyboardEvent("keydown", { key: key === "Space" ? " " : key, code: key === "Space" ? "Space" : "", bubbles: true, cancelable: true, metaKey: p.includes("meta"), shiftKey: p.includes("shift"), ctrlKey: p.includes("ctrl"), altKey: p.includes("alt") });
  el.dispatchEvent(e); return e; };
  const mode = (m) => __q('.mtab[data-mode="' + m + '"]').getAttribute("aria-pressed") === "true";`;
const toKeys = `__q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="shortcuts"]')); __q('[data-tab="shortcuts"]').click(); await __until(() => __q("#shortcut-inbox"));`;
// in Settings → Shortcuts: whether recording a key for a shortcut keeps it (true) or refuses it (false); leaves nothing saved
const TRY = `const saved = () => JSON.parse(localStorage.getItem("practorum.settings") || "{}").shortcutKeys || {};
  const recording = () => document.documentElement.hasAttribute("data-recording-key");
  const tryKey = async (id, test) => {
    __q("#shortcut-change-" + id).click(); await __until(recording);
    press(document.body, test); await __until(() => __q("#shortcut-clash") || saved()[id]);
    const kept = saved()[id] === test;
    if (recording()) { press(document.body, "Escape"); await __until(() => !recording()); }
    if (saved()[id]) { __q("#shortcut-reset-" + id).click(); await __until(() => !(id in saved())); }
    return kept; };
  const tryAll = async (list) => { const got = {}; for (const [id, k] of list) got[id + " " + k] = await tryKey(id, k); return got; };`;

export default (h) => [
  { name: "a rebound shortcut runs on its new key, not the old one, and the menu and the sheet show the new key", cfg: { settings: { shortcutKeys: { inbox: "meta+shift+i" } } }, body: `
    ${KEY} await __until(() => mode("runs"));
    // ⌘I (old) then ⌘/ as a marker that both keys were handled
    press(document.body, "meta+i"); press(document.body, "meta+/"); await __until(() => __q("#shortcuts"));
    const oldIgnored = !mode("inbox"), sheet = (__q('#shortcuts [data-shortcut="inbox"]') || {}).textContent || "";
    press(document.activeElement, "Escape"); await __until(() => !__q("#shortcuts"));
    press(document.body, "meta+shift+i"); const moved = await __until(() => mode("inbox"));
    const menu = __calls.filter((x) => x.cmd === "set_menu_shortcuts").pop();
    return { ok: oldIgnored && moved && sheet.includes("⌘⇧I") && menu?.args.keys?.inbox === "meta+shift+i",
             detail: JSON.stringify({ oldIgnored, moved, sheet, menu: menu?.args }) };` },
  { name: "rebinding in Settings records a key, refuses one another shortcut or the system uses, and Reset brings the old key back", cfg: {}, body: `
    ${KEY} ${toKeys}
    const saved = () => JSON.parse(localStorage.getItem("practorum.settings") || "{}").shortcutKeys || {};
    const clash = () => (__q("#shortcut-clash") || {}).textContent || "";
    __q("#shortcut-change-inbox").click(); await __until(() => document.documentElement.hasAttribute("data-recording-key"));
    press(document.body, "meta+k"); const other = await __until(() => clash().includes("Search runs")) && clash();
    press(document.body, "meta+q"); const system = await __until(() => /system/i.test(clash())) && clash();
    const stillPalette = !__q("[cmdk-input]");   // the key went to the recorder, not to the app
    press(document.body, "meta+shift+i"); const kept = await __until(() => saved().inbox === "meta+shift+i");
    const shown = (__q('[data-shortcut="inbox"]') || {}).textContent || "";
    __q("#shortcut-reset-inbox").click(); const reset = await __until(() => !("inbox" in saved()));
    __q("#shortcut-change-inbox").click(); await __until(() => document.documentElement.hasAttribute("data-recording-key"));
    press(document.body, "Escape"); const cancelled = await __until(() => !document.documentElement.hasAttribute("data-recording-key"));
    return { ok: !!other && !!system && stillPalette && kept && shown.includes("⌘⇧I") && reset && cancelled && !("inbox" in saved()),
             detail: JSON.stringify({ other, system, stillPalette, kept, shown, reset, cancelled, saved: saved() }) };` },
  { name: "a shortcut of the chat box or the review box refuses a key without ⌘, ⌃ or ⌥; an Inbox one takes a plain letter", cfg: {}, body: `
    ${KEY} ${toKeys} ${TRY}
    const got = await tryAll([["recall", "a"], ["recall", "Space"], ["recall", "Backspace"], ["spec", "shift+r"], ["review-submit", "x"],
                              ["recall", "meta+shift+u"], ["inbox-next", "n"]]);
    const want = Object.fromEntries(Object.keys(got).map((k) => [k, k === "recall meta+shift+u" || k === "inbox-next n"]));
    return { ok: JSON.stringify(got) === JSON.stringify(want), detail: JSON.stringify(got) };` },
  { name: "a shortcut refuses ⌃ with a letter, and ⌘ or ⌥ with an arrow, Backspace or Delete: text fields edit with them", cfg: {}, body: `
    ${KEY} ${toKeys} ${TRY}
    const got = await tryAll([["inbox", "ctrl+a"], ["inbox", "ctrl+shift+e"], ["inbox", "meta+ArrowLeft"], ["inbox", "alt+ArrowRight"],
                              ["inbox", "meta+Backspace"], ["inbox", "alt+Delete"], ["recall", "alt+Backspace"],
                              ["inbox", "meta+ctrl+u"]]);
    const want = Object.fromEntries(Object.keys(got).map((k) => [k, k === "inbox meta+ctrl+u"]));
    return { ok: JSON.stringify(got) === JSON.stringify(want), detail: JSON.stringify(got) };` },
  { name: "a shortcut that works anywhere takes a named key only as Esc or F1–F24, not Space, an arrow, Backspace or Home", cfg: {}, body: `
    ${KEY} ${toKeys} ${TRY}
    const got = await tryAll([["inbox", "Space"], ["inbox", "ArrowDown"], ["inbox", "Backspace"], ["inbox", "Delete"], ["inbox", "Home"],
                              ["inbox", "End"], ["inbox", "PageDown"], ["inbox", "shift+ArrowUp"], ["inbox", "F5"], ["inbox", "shift+F12"]]);
    const want = Object.fromEntries(Object.keys(got).map((k) => [k, k === "inbox F5" || k === "inbox shift+F12"]));
    return { ok: JSON.stringify(got) === JSON.stringify(want), detail: JSON.stringify(got) };` },
  { name: "Settings → Shortcuts works from the keyboard: Tab leaves a recording, and Space reaches Reset though a saved key is Space", cfg: { settings: { shortcutKeys: { stop: "Space" } } }, body: `
    ${KEY} ${toKeys} const recording = () => document.documentElement.hasAttribute("data-recording-key");
    const change = __q("#shortcut-change-inbox"); change.click(); await __until(recording);
    const tab = press(change, "Tab"), left = await __until(() => !recording());
    const reset = __q("#shortcut-reset-stop"); reset.focus(); const space = press(reset, "Space");
    return { ok: left && !tab.defaultPrevented && !space.defaultPrevented, detail: JSON.stringify({ left, tab: tab.defaultPrevented, space: space.defaultPrevented }) };` },
  { name: "a rebound or turned-off ⌘ shortcut does not run on ⌃ either, and ⌘⇧M picks the model in a chat",
    cfg: { settings: { shortcutKeys: { inbox: "meta+shift+i", new: "meta+shift+y" }, shortcutsOff: ["palette"] } }, body: `
    ${KEY} ${h.toChat} await __until(() => __q("#chat-input"));
    press(document.body, "ctrl+i"); press(document.body, "ctrl+k"); press(document.body, "meta+/"); await __until(() => __q("#shortcuts"));
    const noInbox = !mode("inbox"), noPalette = !__q("[cmdk-input]");
    press(document.activeElement, "Escape"); await __until(() => !__q("#shortcuts"));
    press(document.body, "meta+shift+m"); const models = await __until(() => document.querySelectorAll('[role="menuitemradio"]').length > 0);
    return { ok: noInbox && noPalette && models, detail: JSON.stringify({ noInbox, noPalette, models }) };` },
  { name: "saved shortcut keys that are not text are dropped: the keys and Settings → Shortcuts still work, and Reset all clears every key",
    cfg: { settingsRaw: JSON.stringify({ shortcutKeys: { palette: 7, list: null, back: { k: 1 }, inbox: "meta+shift+i" } }) }, body: `
    ${KEY} await __until(() => mode("runs"));
    press(document.body, "meta+shift+i"); const moved = await __until(() => mode("inbox"));
    ${toKeys} const shown = (__q('[data-shortcut="palette"]') || {}).textContent || "";
    __q("#shortcuts-reset-all").click();
    const cleared = await __until(() => Object.keys(JSON.parse(localStorage.getItem("practorum.settings")).shortcutKeys || {}).length === 0);
    return { ok: moved && shown.includes("⌘K") && cleared && !__q("#shortcuts-reset-all"), detail: JSON.stringify({ moved, shown, cleared }) };` },
  { name: "saved shortcut keys of null do not stop a turned-off shortcut from being off", cfg: { settingsRaw: JSON.stringify({ shortcutKeys: null, shortcutsOff: ["inbox"] }) }, body: `
    ${KEY} await __until(() => mode("runs"));
    press(document.body, "meta+i"); press(document.body, "meta+/"); await __until(() => __q("#shortcuts"));
    return { ok: !mode("inbox"), detail: JSON.stringify({ inbox: mode("inbox") }) };` },
  { name: "rebinding refuses ⌃⌘F, the system's Full Screen key", cfg: {}, body: `
    ${KEY} ${toKeys} ${TRY} const got = await tryAll([["inbox", "meta+ctrl+f"]]);
    return { ok: got["inbox meta+ctrl+f"] === false, detail: JSON.stringify(got) };` },
  { name: "the Inbox's G G (first item) cannot get another key: its handler needs two presses", cfg: {}, body: `
    ${toKeys} const first = __q('[data-shortcut="inbox-first"]');
    return { ok: !!first && !__q("#shortcut-change-inbox-first") && !!__q("#shortcut-change-inbox-next"), detail: (first || {}).textContent };` },
  { name: "a shortcut of a text box refuses ⌥ with a letter (it types é, č, ®), but one outside text boxes takes it", cfg: {}, body: `
    ${KEY} ${toKeys} ${TRY}
    const got = await tryAll([["recall", "alt+r"], ["recall", "alt+shift+r"], ["spec", "alt+®"], ["review-submit", "alt+c"],
                              ["recall", "alt+F5"], ["inbox", "alt+r"]]);
    const want = Object.fromEntries(Object.keys(got).map((k) => [k, k === "recall alt+F5" || k === "inbox alt+r"]));
    return { ok: JSON.stringify(got) === JSON.stringify(want), detail: JSON.stringify(got) };` },
  { name: "the Customize menu adds chats and tracks to the run list, saved, and a chat row opens that chat", cfg: { tracks: WS }, body: `
    const keys = () => [...document.querySelectorAll("#runlist [data-key]")].map((e) => e.dataset.key);
    const pick = async (sel) => { __q("#list-customize").click(); await __until(() => __q(sel)); __q(sel).click(); await __until(() => !__q('[role="menu"]')); };
    practorum.setRepo("/demo"); await __until(() => keys().some((k) => k.startsWith("run:")));
    const before = keys().every((k) => k.startsWith("run:"));
    await pick('[data-kind-show="chat"]'); const chats = await __until(() => keys().includes("chat:c1"));
    await pick('[data-kind-show="ws"]'); const ws = await __until(() => keys().includes("ws:e1"));
    await pick('[data-kind-show="run"]'); const noRuns = await __until(() => !keys().some((k) => k.startsWith("run:")));
    const look = (JSON.parse(localStorage.getItem("practorum.settings")).listLook || {}).runs || {};
    __q('#runlist [data-key="chat:c1"] button.run').click(); const opened = await __until(() => __q("#chat-input"));
    return { ok: before && chats && ws && noRuns && JSON.stringify(look.kinds) === '["chat","ws"]' && !!opened, detail: JSON.stringify({ before, chats, ws, noRuns, look, keys: keys() }) };` },
  { name: "a draft from a Practorum link shows the text from a link banner until it is closed", cfg: { link: { draft: "Fix the login bug" } }, body: `
    const box = await __until(() => (__q("#chat-input") || {}).value === "Fix the login bug", 5000);
    const banner = await __until(() => __q("#link-draft")), said = banner && banner.textContent;
    __click("#link-draft-close"); const gone = await __until(() => !__q("#link-draft"));
    return { ok: box && !!banner && /link/i.test(said) && gone && __count("send_chat") === 0, detail: JSON.stringify({ box, said, gone }) };` },
  { name: "text a chat gets from elsewhere (a quote, the Browser panel) shows no link banner", cfg: {}, body: `
    ${h.toChat} await __until(() => __q("#chat-input"));
    const d = { text: "picked on the page", taken: false }; dispatchEvent(new CustomEvent("practorum:compose", { detail: d }));
    await __until(() => __q("#chat-input").value.includes("picked")); await __sleep(100);
    return { ok: d.taken && !__q("#link-draft"), detail: JSON.stringify({ taken: d.taken, banner: !!__q("#link-draft") }) };` },
  { name: "opening the palette reads the open project's runs once and the other projects' runs",
    cfg: { projects: [{ name: "demo", repo: "/demo", defaults: {} }, { name: "web", repo: "/web", defaults: {} }] }, body: `
    practorum.setRepo("/demo"); await __until(() => __calls.some((x) => x.cmd === "list_runs" && x.args.repo === "/demo"));
    await __sleep(50); const before = __calls.length;
    ${PAL} await __until(() => __calls.slice(before).some((x) => x.cmd === "list_runs" && x.args.repo === "/web"));
    const asked = __calls.slice(before).filter((x) => x.cmd === "list_runs").map((x) => x.args.repo);
    await __sleep(100); const again = __calls.slice(before).filter((x) => x.cmd === "list_runs").map((x) => x.args.repo);
    return { ok: again.filter((r) => r === "/web").length === 1 && again.filter((r) => r === "/demo").length === 1, detail: JSON.stringify(again) };` },
  { name: "clicking Search older twice quickly adds the older hits once", cfg: { searchPage: 1 }, body: `
    ${PAL} __q('#pal-tabs [data-pal-tab="chats"]').click(); __set(inp(), "chat");
    const older = await __until(() => __q("[data-search-older]")) && __q("[data-search-older]");
    older.click(); older.click();
    const rows = () => [...document.querySelectorAll("#pal-messages [data-chat]")].map((r) => r.dataset.chat);
    await __until(() => rows().length >= 2); await __sleep(150);
    const calls = __calls.filter((x) => x.cmd === "search_sessions" && x.args.before).length;
    return { ok: rows().length === 2 && new Set(rows()).size === 2 && calls === 1, detail: JSON.stringify({ rows: rows(), calls }) };` },
  { name: "a Mac font list that came back empty is asked for again on the next visit", cfg: { fonts: [] }, body: `
    ${toLooks} const list = ${fontList};
    await __until(() => __count("list_fonts") >= 1); const first = await list();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    __cfg.fonts = ["Menlo"];
    __click('[data-tab="general"]'); await __sleep(50); __click('[data-tab="appearance"]'); await __until(() => __q("#set-ui-font"));
    const asked = await __until(() => __count("list_fonts") >= 2);
    await __sleep(50); const second = await list();
    return { ok: !first.includes("Menlo") && asked && !!second, detail: JSON.stringify({ first, second, calls: __count("list_fonts") }) };` },
];
