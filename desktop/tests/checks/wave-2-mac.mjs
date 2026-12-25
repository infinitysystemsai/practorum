// Wave 2 (mac) checks: the default export gets the helpers of ui-check.mjs (h.toChat, h.say, h.PICK …) and returns
// this part's checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
// cfg.updater: the build has an updater (updater_configured); without it every update control stays hidden and idle.
export const stub = `
    case "updater_configured": if (cfg.updateBadChecks) { const real = window.setTimeout; window.setTimeout = (f, ms, ...a) => real(f, ms === 60000 ? 50 : ms, ...a); }   // the minute before the next try
      return !!cfg.updater;
    case "take_deep_link": { const l = cfg.link || null; cfg.link = null; return l; }`;

// the app menu sends an id to the UI (shell::on_menu)
const menu = (id) => `await __until(() => __on["menu"]); __on["menu"]({ payload: "${id}" });`;

export default (h) => [
  { name: "the menu event check-updates opens the update dialog with the version from check_update", cfg: { updater: true, update: "1.2.0" }, body: `
    ${menu("check-updates")}
    const shown = await __until(() => (__q("#update-dialog") || {}).textContent?.includes("1.2.0"));
    __q("#update-dialog-install").click(); await __until(() => __calls.some((x) => x.cmd === "check_update" && x.args.install));
    const calls = __calls.filter((x) => x.cmd === "check_update").map((x) => x.args.install);
    return { ok: shown && calls.at(-1) === true && calls.filter((x) => !x).length >= 1, detail: "shown=" + shown + " calls=" + JSON.stringify(calls) };` },
  { name: "while an update installs, only the moving logo and a line to wait are on the screen, and Escape does not close it", cfg: { updater: true, update: "1.2.0", installing: true }, body: `
    ${menu("check-updates")} (await __until(() => __q("#update-dialog-install"))).click();
    const page = await __until(() => __q("#update-installing")), css = getComputedStyle(page.querySelector(".mark-busy circle"));
    await __sleep(300); document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); await __sleep(200);
    const r = page.getBoundingClientRect(), whole = r.width === innerWidth && r.height === innerHeight, alone = !__q("#update-dialog") && !page.querySelector("button"), text = page.textContent;
    return { ok: css.animationName === "mark-busy" && whole && alone && page.isConnected && text.includes("version 1.2.0") && text.includes("Please wait"), detail: JSON.stringify({ text, a: css.animationName, w: r.width, h: r.height, alone, on: page.isConnected }) };` },
  { name: "an update that fails to install says why in the dialog", cfg: { updater: true, update: "1.2.0", installError: "the download stopped" }, body: `
    ${menu("check-updates")} (await __until(() => __q("#update-dialog-install"))).click();
    const said = await __until(() => (__q("#update-dialog") || {}).textContent?.includes("the download stopped"));
    return { ok: !!said && !__q("#update-installing") && !!__q("#update-dialog-install"), detail: (__q("#update-dialog") || {}).textContent };` },
  { name: "the update dialog says what installing stops, and nothing when no work runs", cfg: { updater: true, update: "1.2.0", work: { runs: 2, chats: 1 } }, body: `
    ${menu("check-updates")} const line = await __until(() => __q("#update-work"));
    const text = line.textContent; __cfg.work = { runs: 0, chats: 0 };
    [...document.querySelectorAll("#update-dialog button")].find((b) => b.textContent === "Close").click();
    await __until(() => !__q("#update-dialog")); __on["menu"]({ payload: "check-updates" }); await __until(() => __q("#update-dialog-install"));
    const gone = await __until(() => !__q("#update-work"));
    return { ok: text.includes("2 runs") && text.includes("1 chat turn") && text.includes("Installing stops them") && gone, detail: JSON.stringify({ text, gone }) };` },
  { name: "the update dialog says that installing stops an automation that works in the user's apps", cfg: { updater: true, update: "1.2.0", work: { runs: 0, chats: 0, tasks: 2 } }, body: `
    ${menu("check-updates")} const line = await __until(() => __q("#update-tasks"));
    return { ok: line.textContent.includes("2 automations are working in your apps") && !__q("#update-work"), detail: __q("#update-dialog").textContent };` },
  { name: "check-updates says up to date when check_update finds nothing", cfg: { updater: true }, body: `
    ${menu("check-updates")}
    const ok = await __until(() => (__q("#update-dialog") || {}).textContent?.includes("up to date"));
    return { ok: ok && !__q("#update-dialog-install"), detail: (__q("#update-dialog") || {}).textContent };` },
  { name: "without an updater check-updates does nothing", cfg: { update: "1.2.0" }, body: `
    ${menu("check-updates")} await __until(() => __count("updater_configured") > 0); await __sleep(300);
    return { ok: !__q("#update-dialog") && __count("check_update") === 0, detail: "dialog=" + !!__q("#update-dialog") + " checks=" + __count("check_update") };` },
  { name: "when check_update answers 1.2.0 the footer's update button turns on and clicking it installs", cfg: { updater: true, update: "1.2.0" }, body: `
    const button = await __until(() => __q("#update-button:not([aria-disabled])")); const label = button && button.getAttribute("aria-label");
    button.click(); const install = await __until(() => __q("#update-dialog-install")); install.click();
    await __until(() => __calls.some((x) => x.cmd === "check_update" && x.args.install));
    const calls = __calls.filter((x) => x.cmd === "check_update").map((x) => x.args.install);
    return { ok: !!label?.includes("1.2.0") && JSON.stringify(calls) === "[false,true]", detail: "label=" + label + " calls=" + JSON.stringify(calls) };` },
  { name: "a newer version is told in a message, and its Update button opens the dialog without installing", cfg: { updater: true, update: "1.2.0" }, body: `
    const said = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].find((x) => x.textContent.includes("Version 1.2.0 is available")));
    said.querySelector("[data-action]").click(); const install = await __until(() => __q("#update-dialog-install"));
    const calls = __calls.filter((x) => x.cmd === "check_update").map((x) => x.args.install);
    return { ok: !!install && JSON.stringify(calls) === "[false]", detail: "calls=" + JSON.stringify(calls) };` },
  { name: "a check for updates that fails at launch runs again and then tells the newer version", cfg: { updater: true, update: "1.2.0", updateBadChecks: 1 }, body: `
    const button = await __until(() => __q("#update-button:not([aria-disabled])")); await __sleep(300);
    return { ok: !!button && __count("check_update") === 2, detail: "checks=" + __count("check_update") };` },
  { name: "with no newer version the footer's update button is off and a click opens nothing", cfg: { updater: true }, body: `
    const button = await __until(() => __q("#update-button")); await __until(() => __count("check_update") > 0); await __sleep(200); button.click(); await __sleep(200);
    return { ok: button.getAttribute("aria-disabled") === "true" && !__q("#update-dialog"), detail: button.outerHTML.slice(0, 200) };` },
  { name: "the header's theme button sits left of the search and switches the theme", cfg: {}, body: `
    const b = await __until(() => __q("#theme-toggle")); const was = document.documentElement.classList.contains("dark"), label = b.getAttribute("aria-label");
    const left = b.getBoundingClientRect().right <= b.nextElementSibling.getBoundingClientRect().left && b.nextElementSibling.textContent.includes("Search");
    b.click(); const switched = await __until(() => document.documentElement.classList.contains("dark") !== was);
    return { ok: left && !!switched && __q("#theme-toggle").getAttribute("aria-label") !== label, detail: "left=" + left + " switched=" + switched };` },
  { name: "without an updater there is no background check and no update button", cfg: { update: "1.2.0" }, body: `
    await __until(() => __count("updater_configured") > 0); await __sleep(300);
    return { ok: !__q("#update-button") && __count("check_update") === 0, detail: "button=" + !!__q("#update-button") + " checks=" + __count("check_update") };` },
  { name: "with the automatic update switch on check_update runs once at load, and the switch turns it off", cfg: { updater: true }, body: `
    await __until(() => __count("check_update") > 0); await __sleep(300); const once = __count("check_update");
    __q('.mtab[data-mode="settings"]').click(); const sw = await __until(() => __q("#set-auto-update"));
    const on = __sw("#set-auto-update"); sw.click(); await __until(() => __sw("#set-auto-update") === "false");
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).autoUpdate;
    return { ok: once === 1 && on === "true" && saved === false, detail: "checks=" + once + " on=" + on + " saved=" + saved };` },
  { name: "with the automatic update switch off check_update never runs by itself", cfg: { updater: true, settings: { autoUpdate: false } }, body: `
    await __until(() => __count("updater_configured") > 0); await __sleep(300);
    return { ok: __count("check_update") === 0, detail: "checks=" + __count("check_update") };` },
  { name: "without an updater the automatic update switch is hidden", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("#update-check")); await __until(() => __count("updater_configured") > 0); await __sleep(200);
    return { ok: !__q("#set-auto-update"), detail: "switch=" + !!__q("#set-auto-update") };` },
  { name: "the menu event report-bug invokes save_bug_report and shows the zip in Finder; diagnostics opens Diagnostics", cfg: {}, body: `
    ${menu("report-bug")} await __until(() => __count("reveal_file") > 0);
    const reveal = (__calls.find((x) => x.cmd === "reveal_file") || {}).args;
    __on["menu"]({ payload: "diagnostics" }); const diag = await __until(() => __q('[data-tab="diagnostics"][aria-current="true"]'));
    return { ok: __count("save_bug_report") === 1 && reveal?.root === "/Users/me/Downloads" && reveal?.path === "practorum-report-1.zip" && !!diag,
             detail: "saves=" + __count("save_bug_report") + " reveal=" + JSON.stringify(reveal) + " diag=" + !!diag };` },
  { name: "picking a sound file stores its path in notifySounds and Try it invokes play_sound once with the chosen volume", cfg: { settings: { notifySound: "Glass" } }, body: `
    const saved = () => JSON.parse(localStorage.getItem("practorum.settings"));
    __TAURI__.dialog.open = async (o) => (o && o.filters ? "/Users/me/ding.aiff" : null);
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="notifications"]')); __q('[data-tab="notifications"]').click();
    await __until(() => __q("#notify-sound-done")); __q("#notify-sound-done").click();
    await __until(() => [...document.querySelectorAll('[role="option"]')].some((o) => o.textContent === "Choose file…"));
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent === "Choose file…").click();
    const picked = await __until(() => (saved().notifySounds || {}).done === "/Users/me/ding.aiff");
    const shown = await __until(() => __q("#notify-sound-done").textContent.includes("ding.aiff"));
    __set(__q("#notify-volume"), "40"); await __until(() => saved().notifyVolume === 0.4);
    __q("#notify-test").click(); await __until(() => __count("play_sound") > 0); await __sleep(200);
    const plays = __calls.filter((x) => x.cmd === "play_sound").map((x) => x.args);
    return { ok: picked && shown && plays.length === 1 && plays[0].sound === "Glass" && plays[0].volume === 0.4 && !!plays[0].id && __notes.length === 1 && !__notes[0].includes("["),
             detail: JSON.stringify({ picked, shown, plays, notes: __notes }) };` },
  { name: "four run notifications within a second send one summary notification, which opens the Inbox", cfg: {}, body: `
    const real = __TAURI__.core.invoke; let st = "running";
    __TAURI__.core.invoke = async (cmd, args) => cmd === "list_runs" && args.repo === "/demo"
      ? (__calls.push({ cmd, args }), [1, 2, 3, 4].map((i) => ({ space: "/demo/.practorum/run-" + i, status: st, features: 1, done: 0, modified: i }))) : real(cmd, args);
    practorum.setRepo("/demo"); await __until(() => __on["runs-changed"]);
    const lists = () => __count("list_runs"); let n = lists(); __on["runs-changed"]({ payload: "/demo" }); await __until(() => lists() > n);
    st = "done"; n = lists(); __on["runs-changed"]({ payload: "/demo" }); await __until(() => lists() > n);
    await __until(() => __notes.length > 0, 3000); await __sleep(1300);
    const extra = __noteExtras[0];
    __on["notification-open"]({ payload: { inbox: true } }); const inbox = await __until(() => __q('.mtab[data-mode="inbox"][aria-pressed="true"]'));
    return { ok: __notes.length === 1 && __notes[0].includes("4") && extra?.inbox === "1" && !!inbox, detail: JSON.stringify({ notes: __notes, extra, inbox: !!inbox }) };` },
  { name: "three notifications in a burst still go one by one", cfg: {}, body: `
    const real = __TAURI__.core.invoke; let st = "running";
    __TAURI__.core.invoke = async (cmd, args) => cmd === "list_runs" && args.repo === "/demo"
      ? (__calls.push({ cmd, args }), [1, 2, 3].map((i) => ({ space: "/demo/.practorum/run-" + i, status: st, features: 1, done: 0, modified: i }))) : real(cmd, args);
    practorum.setRepo("/demo"); await __until(() => __on["runs-changed"]);
    const lists = () => __count("list_runs"); let n = lists(); __on["runs-changed"]({ payload: "/demo" }); await __until(() => lists() > n);
    st = "failed"; n = lists(); __on["runs-changed"]({ payload: "/demo" }); await __until(() => lists() > n);
    await __until(() => __notes.length === 3, 3000);
    return { ok: __notes.length === 3 && __notes.every((x) => x.startsWith("Run failed")), detail: JSON.stringify(__notes) };` },
  { name: "focusing the window invokes clear_notifications", cfg: {}, body: `
    const before = __count("clear_notifications"); dispatchEvent(new Event("focus"));
    const ok = await __until(() => __count("clear_notifications") === before + 1);
    return { ok, detail: "before=" + before + " after=" + __count("clear_notifications") };` },
  { name: "with two tiles open ⌘W closes the focused tile and the window stays", cfg: { storage: { "practorum.chatTiles": JSON.stringify({ layout: 2, ids: ["c1", "c2"] }) } }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __until(() => document.querySelectorAll("#chat-tiles .chat-tile").length === 2);
    (await __until(() => __q('#chatlist [data-key="chat:c2"] .run'))).click(); await __until(() => __q(".tile .ring-2, .tile.ring-2"));
    __key(document.body, "w", true); await __until(() => document.querySelectorAll("#chat-tiles .chat-tile").length < 2 || !__q("#chat-tiles"));
    const ids = JSON.parse(localStorage.getItem("practorum.chatTiles")).ids;
    ${menu("close")} await __until(() => __count("close_window") > 0);
    return { ok: JSON.stringify(ids) === '["c1"]' && __count("close_window") === 1, detail: JSON.stringify({ ids, closes: __count("close_window") }) };` },
  { name: "a practorum:// link opens the chat it names, also at a cold start", cfg: { link: { open: { chat: "c2" } } }, body: `
    const cold = await __until(() => (__q("#chat-title") || {}).textContent === "chat two");
    __cfg.link = { open: { space: "/demo/.practorum/run-a" } }; await __until(() => __on["deep-link"]); __on["deep-link"]({ payload: null });
    const run = await __until(() => __count("read_run") > 0 && __q('.mtab[data-mode="runs"][aria-pressed="true"]'));
    return { ok: cold && !!run, detail: "cold=" + cold + " run=" + !!run };` },
  { name: "a practorum:// draft link puts its text in a new chat's box and sends nothing", cfg: { link: { draft: "Fix the login bug" } }, body: `
    const box = await __until(() => __count("new_chat") === 1 && (__q("#chat-input") || {}).value === "Fix the login bug", 5000);
    await __sleep(300);
    return { ok: box && __count("send_chat") === 0 && __count("new_chat") === 1, detail: "box=" + box + " value=" + JSON.stringify((__q("#chat-input") || {}).value)
               + " sends=" + __count("send_chat") + " new=" + __count("new_chat") };` },
  { name: "a practorum:// draft link never lands in the chat already on screen", cfg: {}, body: `
    ${h.toChat} const before = __q("#chat-input"); __cfg.link = { draft: "from a link" };
    await __until(() => __on["deep-link"]); __on["deep-link"]({ payload: null });
    const moved = await __until(() => __q("#chat-input") && __q("#chat-input") !== before && __q("#chat-input").value === "from a link", 5000);
    return { ok: moved && before.value === "" && __count("send_chat") === 0, detail: "moved=" + moved + " old=" + JSON.stringify(before.value) };` },
];
