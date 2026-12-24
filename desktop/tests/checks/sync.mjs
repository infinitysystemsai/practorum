// sync checks: Settings → Account → Sync and the runs of other computers (sync/mod.rs). The default export gets the helpers
// of ui-check.mjs and returns its checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
// cfg.sync: what sync_status gives; cfg.syncExists: the account has synced data; cfg.synced: the rows of sync_runs;
// cfg.pair: what sync_pair_look gives, one after the other; cfg.syncPatch: what sync_settings wants changed.

export const stub = `
    case "sync_status": return window.__syncOn || cfg.sync || { on: false };
    case "sync_look": return { exists: !!cfg.syncExists };
    case "sync_begin": case "sync_new_code": case "sync_remove": return "ABCD-EFGH-JKMN-PQRS-TVWX-YZ01-2345-6789";
    case "sync_code_kept": case "sync_join": window.__syncOn = { on: true, name: "Laptop", last: Date.now(), computers: [{ id: "a", name: "Laptop", os: "macos", seen: Date.now(), me: true }], log: [], left: [] }; return cmd === "sync_join" ? Date.UTC(2026, 11, 20, 12) : null;
    case "sync_pair": return { new: args.new, stage: "wait", code: null, tries: 3 };
    case "sync_pair_look": return (cfg.pair || []).length > 1 ? cfg.pair.shift() : (cfg.pair || [])[0];
    case "sync_pair_code": return args.code.replace(/\\D/g, "") === "123456" ? { stage: "done" } : { new: true, stage: "type", tries: 2 };
    case "sync_code_cancel": case "sync_pair_cancel": case "sync_now": case "sync_off": case "sync_delete": return null;
    case "sync_settings": { const p = cfg.syncPatch || {}; cfg.syncPatch = null; return p; }
    case "sync_runs": return cfg.synced || [];
    case "sync_run": return cfg.syncedRun;
`;

const account = (entitlements) => ({ signedIn: true, signingIn: false, login: "ann", org: null, plan: entitlements.length ? "pro" : "free", entitlements, relay: "off", paidOpen: false });
const RID = "a".repeat(32) + "/" + "b".repeat(24);
const synced = [{ id: RID, name: "run-20261224-100000", title: "Add the login page", status: "done", computer: "Desk PC", project: "repo", modified: Date.now() / 1000 - 300 }];
const syncedRun = { ...synced[0], brief: "Add <img src=x onerror=window.__pwned=1> login", error: "", notes: "", pr: "", assertions: [], assumptions: [], clarifications: [], limits: {}, tree: { sessions: {} },
  features: [{ id: "f1", description: "The page", status: "validated", expected: ["It shows"], checks: [{ id: "t1", kind: "test", status: "pass" }] }],
  log: [{ ts: "2026-12-24T10:00:00Z", event: "plan_start" }, { ts: "2026-12-24T10:01:00Z", event: "tool_call", name: "Edit", status: "completed", diff: { path: "a.ts", old: "one", new: "two" } },
    { ts: "2026-12-24T10:02:00Z", event: "usage", cost_usd: 1.5, input_tokens: 10 }, { ts: "2026-12-24T10:03:00Z", event: "run_done" }] };

const ON = { on: true, name: "Laptop", last: Date.now(), problem: "The server gave back older data",
      computers: [{ id: "a", name: "Laptop", os: "macos", seen: Date.now(), me: true }, { id: "b", name: "Desk PC", os: "windows", seen: Date.now() - 7200000, me: false }], settings: 4, skills: 2, runs: 9,
      left: [["skill", "power", "tools"]], log: [{ at: Date.now(), what: "skill_changed", name: "hunt", from: "Desk PC" }, { at: Date.now(), what: "settings", name: "2", from: "Desk PC" }] };

const TO_ACCOUNT = `__click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="account"]'));
  __click('[data-tab="account"]'); await __until(() => __q("#account-sign-out")); await __sleep(100);
  const text = (s) => (__q(s) || {}).textContent || "";
  const last = (c) => (__calls.filter((x) => x.cmd === c).pop() || {}).args;`;

export default () => [
  { name: "sync: without the entitlement nothing of it shows; when the plan ended while it was on, only turning off and deleting", cfg: { account: account([]) }, body: `
    ${TO_ACCOUNT}
    const hidden = !__q("#sync") && !text("#account").includes("Sync") && !__q("#synced-runs");
    window.__syncOn = { on: true, name: "Laptop", last: 1, computers: [] }; __on.sync({ payload: null });
    const ended = await __until(() => __q("#sync-delete")) && __q("#sync-off") && !__q("#sync-now") && !__q("#sync-add") && !__q("#sync-what");
    return { ok: hidden && !!ended, detail: JSON.stringify({ hidden, ended: !!ended }) };` },

  { name: "sync: the first computer sees its recovery code, and nothing is turned on before it says that the code is kept", cfg: { account: account(["sync"]) }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#sync-on")); const never = text("#sync-what").includes("Never syncs: secrets");
    __click("#sync-on"); await __until(() => __q("#sync-name"));
    const needsName = __q("#sync-begin").disabled; __set(__q("#sync-name"), "Laptop"); await __sleep(50);
    __click("#sync-begin"); await __until(() => __q("#sync-code"));
    const shown = text("#sync-code").startsWith("ABCD-EFGH") && last("sync_begin").name === "Laptop" && last("sync_begin").again === false;
    const locked = __q("#sync-code-kept").disabled && !__count("sync_code_kept");
    __click("#sync-kept"); await __sleep(50); __click("#sync-code-kept");
    const on = await __until(() => __q("#sync-now") && !__q("#sync-dialog")) && text("#sync").includes("Laptop");
    // closing instead forgets the code
    __click("#sync-new-code"); await __until(() => __q("#sync-code")); __click("#sync-cancel");
    const cancelled = await __until(() => __count("sync_code_cancel") === 1) && __count("sync_code_kept") === 1;
    return { ok: never && needsName && shown && locked && on && cancelled, detail: JSON.stringify({ never, needsName, shown, locked, on, cancelled }) };` },

  { name: "sync: a new computer shows a code, then takes the other one's; a wrong one says how many tries are left", cfg: { account: account(["sync"]), syncExists: true,
      pair: [{ new: true, stage: "wait", tries: 3 }, { new: true, stage: "show", code: "654321", tries: 3 }, { new: true, stage: "type", tries: 3 }] }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#sync-on")); __click("#sync-on"); await __until(() => __q("#sync-by-computer"));
    __set(__q("#sync-name"), "Laptop"); await __sleep(50); __click("#sync-by-computer");
    const wait = await __until(() => __q("#sync-wait")) && last("sync_pair").new === true;
    const show = await __until(() => text("#sync-pair-code") === "654 321", 8000);
    await __until(() => __q("#sync-pair-typed"), 8000); const gone = !__q("#sync-pair-code");
    __set(__q("#sync-pair-typed"), "111111"); await __sleep(50); __click("#sync-pair-send");
    const wrong = await __until(() => text("#sync-error").includes("2 tries left"));
    __set(__q("#sync-pair-typed"), "123 456"); await __sleep(50); __click("#sync-pair-send");
    const done = await __until(() => !__q("#sync-dialog"));
    return { ok: wait && show && gone && wrong && done, detail: JSON.stringify({ wait, show, gone, wrong, done }) };` },

  { name: "sync: after joining with the recovery code the date of the data shows until the user has read it", cfg: { account: account(["sync"]), syncExists: true }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#sync-on")); __click("#sync-on"); await __until(() => __q("#sync-recovery"));
    __set(__q("#sync-name"), "Laptop"); __set(__q("#sync-recovery"), "abcd"); await __sleep(50); __click("#sync-by-code");
    const dated = await __until(() => /2026/.test(text("#sync-joined")) && /20/.test(text("#sync-joined"))) && last("sync_join").code === "abcd";
    __click("#sync-cancel"); const on = await __until(() => !__q("#sync-dialog") && __q("#sync-now"));
    return { ok: dated && !!on && !__count("sync_code_cancel"), detail: JSON.stringify({ dated, on: !!on, t: text("#sync-joined") }) };` },

  { name: "sync: on shows the computers, a problem and what happened; a lost computer and deleting ask first", cfg: { account: account(["sync"]), sync: ON }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#sync-now"));
    const says = text("#sync-computers").includes("Desk PC") && text("#sync-problem").includes("older data") && text("#sync-log").includes("Skill hunt changed, from Desk PC")
      && text("#sync-log").includes("2 settings changed") && text("#sync-left").includes("its header says which tools may run") && text("#sync-what").includes("4 settings, 2 skills, 9 runs");
    __click("#sync-remove"); await __until(() => __q("#sync-confirm-yes")); const asked = !__count("sync_remove"); __click("#sync-confirm-yes");
    const code = await __until(() => __q("#sync-code")); __click("#sync-cancel"); await __until(() => !__q("#sync-dialog"));
    __click("#sync-delete"); await __until(() => __q("#sync-confirm-yes")); const asked2 = !__count("sync_delete"); __click("#sync-confirm-yes");
    const deleted = await __until(() => __count("sync_delete") === 1);
    return { ok: says && asked && !!code && asked2 && deleted, detail: JSON.stringify({ says, asked, code: !!code, asked2, deleted, t: text("#account-sync") }) };` },

  { name: "sync: a run of another computer stands apart in the list with that computer's name and opens to read only", cfg: { synced, syncedRun,
      sessions: [{ kind: "run", id: "/r/.practorum/run-1", title: "Mine", status: "done", project: "repo", engine: "codex", updated: Date.now(), costUsd: 1 },
        { kind: "run", id: RID, title: "Add the login page", status: "done", project: "repo", engine: "codex", updated: Date.now(), costUsd: 1.5, computer: "Desk PC" }] }, body: `
    const row = await __until(() => __q(".synced-run")); const named = row && row.textContent.includes("Desk PC") && !row.closest(".run-row") && !row.parentElement.querySelector(".row-menu");
    const before = __calls.length; row.click(); await __until(() => __q("#synced-run-log"));
    const sheet = __q("#synced-run"), txt = sheet.textContent;
    const reads = txt.includes("From Desk PC. Read only") && txt.includes("The page") && txt.includes("$1.50") && txt.includes("Change in a.ts") && txt.includes("Run done");
    const plain = !sheet.querySelector("img") && !window.__pwned && txt.includes("<img src=x");
    // nothing in it can act: its only button closes it, and the only call was the read
    const buttons = [...sheet.querySelectorAll("button, a, input")].map((b) => b.textContent.trim());
    const calls = __calls.slice(before).map((x) => x.cmd).filter((c) => /run|merge|approve|resume/.test(c));
    sheet.querySelector('[data-slot="sheet-close"]')?.click(); await __until(() => !__q("#synced-run"));
    __click('.mtab[data-mode="sessions"]'); await __until(() => __q("#sessions-table"));
    const picks = document.querySelectorAll(".session-pick").length === 1 && __q(".session-computer")?.textContent === "Desk PC";
    __q(".session-computer").closest("button").click(); const again = await __until(() => __q("#synced-run-log"));
    return { ok: named && reads && plain && buttons.length <= 1 && calls.join() === "sync_run" && picks && !!again, detail: JSON.stringify({ named, reads, plain, buttons, calls, picks, again: !!again }) };` },

  { name: "sync: the window tells the core its settings and takes what another computer changed, null as the default", cfg: { settings: { theme: "dark", density: "compact", chatLook: { image: "data:image/png;base64,AAAA" } }, syncPatch: { theme: "light", density: null } }, body: `
    const saved = () => JSON.parse(localStorage.getItem("practorum.settings"));
    const took = await __until(() => saved().theme === "light") && !("density" in saved()) && !document.documentElement.classList.contains("dark");
    const first = __calls.find((x) => x.cmd === "sync_settings").args.settings;
    const said = first.theme === "dark" && !("chatLook" in first);
    const told = await __until(() => (__calls.filter((x) => x.cmd === "sync_settings").pop().args.settings.theme) === "light");
    return { ok: took && said && told, detail: JSON.stringify({ took, said, told, saved: saved() }) };` },

  // pictures, with SHOTS=dir
  ...["light", "dark"].flatMap((theme) => [
    ["on", { sync: ON }, `await __until(() => __q("#sync-now")); __q("#sync").scrollIntoView();`],
    ["code", {}, `await __until(() => __q("#sync-on")); __click("#sync-on"); await __until(() => __q("#sync-name")); __set(__q("#sync-name"), "Laptop"); await __sleep(50); __click("#sync-begin"); await __until(() => __q("#sync-code"));`],
    ["join", { syncExists: true }, `await __until(() => __q("#sync-on")); __click("#sync-on"); await __until(() => __q("#sync-by-computer"));`],
    ["run", { synced, syncedRun }, `__click('.mtab[data-mode="runs"]'); await __until(() => __q(".synced-run")); __click(".synced-run"); await __until(() => __q("#synced-run-log"));`],
  ].map(([shot, cfg, go]) => ({ name: `picture: sync ${shot} (${theme})`, shot: `sync-${shot}-${theme}`, cfg: { account: account(["sync"]), width: 1280, height: 1000, settings: { theme }, ...cfg }, body: `
    ${TO_ACCOUNT} ${go} await __sleep(400); return { ok: true, detail: "" };` }))),
];
