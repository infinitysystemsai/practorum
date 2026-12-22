// Settings › Computer use: the app lists, what happens when nobody is there, the projects' switches, and what works here.
// The fake core keeps the rules in window.__rules; __yes is the user's answer to the dialog of the system.
import fs from "node:fs";

const START = { lists: "own", all: [], nobody: "skip", problem: null, projects: [
  { name: "demo", repo: "/demo", apps: [], testers: false, windows_programs: false }, { name: "other", repo: "/other", apps: [], testers: false, windows_programs: false }],
  system: { name: "macOS", windows: false, linux: false }, works: { look: true, act: true, mouse: true, missing: [] } };

export const stub = `
    case "desk_rules": window.__rules = window.__rules || structuredClone(cfg.rules || ${JSON.stringify(START)}); if (cfg.rulesFail) throw "no answer"; return structuredClone(__rules);
    case "set_desk_rules": { const c = args.change, r = __rules, list = (p) => p ? r.projects.find((x) => x.repo === p).apps : r.all;
      await __sleep(cfg.rulesDelay || 0);
      if (window.__yes === false) throw "nothing changed: the user did not agree";
      if (c.add && /terminal/i.test(c.add.app)) throw c.add.app + " is on the deny list: the agent never operates it";
      if (c.forget) r.projects = r.projects.filter((x) => x.repo !== c.forget.project);
      if (c.lists) r.lists = c.lists; if (c.nobody) r.nobody = c.nobody;
      if (c.add) list(c.add.project).push({ name: c.add.app, id: "id." + c.add.app, real: c.add.app === "code" ? "Visual Studio Code" : null }); if (c.remove) { const l = list(c.remove.project); l.splice(l.findIndex((a) => a.name === c.remove.app), 1); }
      for (const k of ["testers", "windows_programs"]) if (c[k]) r.projects.find((x) => x.repo === c[k].project)[k] = c[k].on;
      r.problem = null; return structuredClone(r); }`;

const open = `__q('.mtab[data-mode="settings"]').click(); (await __until(() => __q('[data-tab="computer"]'))).click(); await __until(() => __q("#desk-lists") || __q("#desk-unread"));
    const sets = () => __calls.filter((x) => x.cmd === "set_desk_rules").map((x) => JSON.stringify(x.args.change)), last = () => sets().at(-1);
    const on = (id) => [...document.querySelectorAll("#" + id + ' [aria-pressed="true"]')].map((b) => b.dataset.value).join(), pick = (id, v) => __q("#" + id + ' [data-value="' + v + '"]').click();
    const proj = (repo) => __q('.desk-project[data-repo="' + repo + '"]'), chips = (el) => [...el.querySelectorAll(".desk-app")].map((c) => c.textContent).join();
    const add = (el, name) => { const i = el.querySelector("input:not([type=checkbox])"); __set(i, name); i.form.requestSubmit(); return i; };`;
const LONG = "A very long name of an app that somebody gave it, " + "x".repeat(14);
const apps = (...names) => names.map((name) => ({ name, id: "id." + name, real: null }));
const FULL = { ...START, lists: "all", all: [...apps("Notes", "Safari"), { name: "code", id: "com.microsoft.VSCode", real: "Visual Studio Code" }, ...apps(LONG, "y".repeat(64))], nobody: { allow: ["send"] }, projects: [
  { name: "demo", repo: "/demo", apps: apps("Notes"), testers: true, windows_programs: false },
  { name: "a-project-with-a-name-that-does-not-end-" + "z".repeat(40), repo: "/very/long/" + "folder/".repeat(20) + "repo", apps: apps(LONG), testers: false, windows_programs: false }] };
const WIN = { ...FULL, lists: "project", system: { name: "Windows", windows: true, linux: false }, works: { look: true, act: false, mouse: false, missing: [] } };
const LINUX = { ...FULL, lists: "own", system: { name: "Linux", windows: false, linux: true }, works: { look: false, act: false, mouse: false,
  missing: ["The accessibility service of this computer does not answer. Ask the user to install the package at-spi2-core and to log in again."] } };

export default ({ axeScan, axeResult, desk, openChat }) => {
  // a chat whose project's list is shared, with its computer use window open
  const shared = `${desk} const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (cmd, args) => cmd === "desk_confirmed" ? { ...await orig(cmd, args), shared: { project: window.__shared || "/work/demo", ids: ["com.apple.mail"] } } : orig(cmd, args);
    ${openChat} __desk.known = { on: true, apps: ["Mail"], open: [], more: 0 }; __tell(); __q("#chat-tools").click(); (await __until(() => __q('[data-tool="computer"]'))).click();`;
  return [
  { name: "computer use settings: everything is off at the start, and only what counts is shown", cfg: {}, body: `
    ${open} const r = { lists: on("desk-lists"), nobody: on("desk-nobody"), switches: [...document.querySelectorAll(".desk-project [role=switch]")].map((s) => s.getAttribute("aria-checked")).join(),
      apps: document.querySelectorAll(".desk-apps").length, ticks: !!__q("#desk-ticks"), sets: sets().length, works: __q("#desk-works").textContent.includes("On macOS agents can look at other apps and work in them."),
      grants: !!(await __until(() => __q("#computer-perms"))), voice: /voice/i.test(__q("#desk-lists").closest(".max-w-3xl").textContent) };
    return { ok: JSON.stringify(r) === JSON.stringify({ lists: "own", nobody: "skip", switches: "false,false", apps: 0, ticks: false, sets: 0, works: true, grants: true, voice: false }), detail: JSON.stringify(r) };` },

  { name: "computer use settings: each choice, tick and switch is sent as one change, and the page shows what the core saved", cfg: {}, body: `
    ${open} const r = [];
    const step = async (go, change, shows) => { go(); r.push([change, await __until(() => last() === JSON.stringify(change)), !!(await __until(shows))]); };
    await step(() => pick("desk-lists", "project"), { lists: "project" }, () => on("desk-lists") === "project" && document.querySelectorAll(".desk-apps").length === 2);
    await step(() => add(proj("/demo"), " Notes "), { add: { project: "/demo", app: "Notes" } }, () => chips(proj("/demo")) === "Notes" && !proj("/demo").querySelector("form input").value);
    await step(() => proj("/demo").querySelector("[role=switch]").click(), { testers: { project: "/demo", on: true } }, () => proj("/demo").querySelector("[role=switch]").getAttribute("aria-checked") === "true");
    await step(() => pick("desk-lists", "all"), { lists: "all" }, () => __q("#desk-all") && document.querySelectorAll(".desk-apps").length === 1);
    await step(() => add(__q("#desk-all"), "Safari"), { add: { app: "Safari" } }, () => chips(__q("#desk-all")) === "Safari");
    await step(() => __q("#desk-all .desk-app button").click(), { remove: { app: "Safari" } }, () => chips(__q("#desk-all")) === "" && document.activeElement === __q("#desk-all form input"));
    await step(() => pick("desk-lists", "own"), { lists: "own" }, () => document.querySelectorAll(".desk-apps").length === 1 && chips(proj("/demo")) === "Notes");
    await step(() => pick("desk-nobody", "wait"), { nobody: "wait" }, () => on("desk-nobody") === "wait");
    await step(() => pick("desk-nobody", "allow"), { nobody: { allow: [] } }, () => __q("#desk-ticks"));
    r.push(["warning", document.body.textContent.includes("Text inside an app can trick an agent into doing this."), [...document.querySelectorAll("#desk-ticks input")].map((x) => x.dataset.kind).join() === "send,delete,pay"]);
    const money = !__q("#desk-send-pays");
    await step(() => __q('[data-kind="send"]').click(), { nobody: { allow: ["send"] } }, () => __q('[data-kind="send"]').checked);
    r.push(["send can pay", money, __q("#desk-send-pays")?.textContent === "In an app that pays, sending can also send money: tick Send only if every app of the job may do that."]);
    await step(() => __q('[data-kind="pay"]').click(), { nobody: { allow: ["send", "pay"] } }, () => __q('[data-kind="pay"]').checked);
    await step(() => __q('[data-kind="send"]').click(), { nobody: { allow: ["pay"] } }, () => !__q('[data-kind="send"]').checked);
    await step(() => pick("desk-nobody", "skip"), { nobody: "skip" }, () => on("desk-nobody") === "skip" && !__q("#desk-ticks"));
    const n = sets().length; pick("desk-nobody", "skip"); await __sleep(100);
    return { ok: r.every((x) => x[1] && x[2]) && sets().length === n, detail: JSON.stringify(r.filter((x) => !x[1] || !x[2])) + " of " + r.length };` },

  { name: "computer use settings: a No in the dialog of the system changes nothing, one change at a time, and a refused app says why", cfg: { rulesDelay: 150 }, body: `
    ${open} window.__yes = false; const r = {}, b = __q('#desk-lists [data-value="all"]'); b.focus(); b.click(); pick("desk-nobody", "wait");
    r.said = await __until(() => [...document.querySelectorAll("[role=status]")].some((s) => s.textContent.includes("a dialog of the system asks you first")));
    r.told = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].some((x) => x.textContent.includes("Nothing changed.")));
    r.same = on("desk-lists") === "own" && on("desk-nobody") === "skip"; r.one = sets().length === 1; r.focus = document.activeElement === b;
    const sw = proj("/demo").querySelector("[role=switch]"); sw.click(); await __until(() => sets().length === 2); await __sleep(300); r.sw = sw.getAttribute("aria-checked") === "false";
    window.__yes = true; pick("desk-lists", "all"); await __until(() => __q("#desk-all")); const i = add(__q("#desk-all"), "Terminal");
    r.never = await __until(() => document.body.textContent.includes("Terminal is on the deny list")); r.kept = i.value === "Terminal" && chips(__q("#desk-all")) === "";
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },

  ...[["Windows", "Win32", WIN], ["Linux", "Linux x86_64", LINUX]].map(([name, platform, rules]) => ({ name: "computer use settings on " + name + ": what works there, the second switch on Windows only, and no word of a Mac", cfg: { platform, rules }, body: `
    ${open} const all = __q("#desk-lists").closest(".max-w-3xl"), text = all.textContent, sw = all.textContent.includes("Built Windows programs may run outside the sandbox"), r = {};
    r.mac = !/\\bMac\\b|macOS|[Kk]eychain|Script Editor|Automator|System Settings/.test(text); r.grants = !__q("#computer-perms"); r.computer = text.includes("Testers may use apps on this computer");
    if (${name === "Windows"}) { r.sw = sw && text.includes("Unchecked code from this project then runs with all your rights: it can leave programs running and change Practorum itself."); r.works = text.includes("On Windows agents can look at other apps, but they cannot press or type."); r.off = proj("/demo").querySelectorAll("[role=switch]").length === 2; r.hint = !text.includes("tries the app");
      r.other = document.querySelectorAll(".desk-project")[1].querySelectorAll("[role=switch]").length === 1;
      proj("/demo").querySelectorAll("[role=switch]")[1].click(); r.sent = await __until(() => last() === '{"windows_programs":{"project":"/demo","on":true}}'); r.tries = await __until(() => proj("/demo").textContent.includes("tries the app that the run built")); }
    else { r.sw = !sw; r.window = text.includes("An app that a run built cannot be tried in its window."); r.missing = text.includes("Install the package at-spi2-core and log in again."); }
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` })),

  ...[["broken", "The saved settings are damaged"], ["new", "A newer Practorum saved these settings"]].map(([problem, says]) => ({ name: "computer use settings: a file that does not count is said: " + problem, cfg: { rules: { ...START, problem } }, body: `
    ${open} const said = __q("#desk-problem").textContent; pick("desk-nobody", "wait"); const gone = await __until(() => !__q("#desk-problem"));
    return { ok: said.startsWith(${JSON.stringify(says)}) && said.includes("no agent may use another app now") && gone, detail: said };` })),

  { name: "computer use settings: a damaged file can be replaced by the settings as they are shown", cfg: { rules: { ...START, problem: "broken" } }, body: `
    ${open} const b = __q("#desk-problem button"); b.focus(); b.click(); const sent = await __until(() => last() === '{"lists":"own"}'), gone = await __until(() => !__q("#desk-problem"));
    const focus = document.activeElement === __q('#desk-lists [data-value="own"]');
    return { ok: !!sent && !!gone && focus, detail: String(last()) + " " + focus };` },

  { name: "computer use settings: an app known by another name says which one was found", cfg: { rules: { ...START, lists: "all" } }, body: `
    ${open} add(__q("#desk-all"), "code"); await __until(() => __q(".desk-app")); add(__q("#desk-all"), "Notes"); await __until(() => document.querySelectorAll(".desk-app").length === 2);
    const got = chips(__q("#desk-all")); return { ok: got === "code (Visual Studio Code, id.code),Notes" && document.querySelectorAll(".desk-app")[1].title === "id.Notes", detail: got };` },

  { name: "computer use settings: a dialog of the system is promised only for this page", cfg: {}, body: `
    ${open} const text = __q("#desk-lists").closest("section").textContent; return { ok: text.includes("When you add one on this page, the system asks you first."), detail: text.slice(0, 160) };` },

  { name: "computer use settings: the focus is never lost when a list, a switch or a project goes away", cfg: { platform: "Win32", rules: { ...WIN, lists: "own", projects: [
      { name: "demo", repo: "/demo", apps: apps("Notes"), testers: false, windows_programs: true }, { name: "old", repo: "/old", apps: [], testers: true, windows_programs: false, gone: true }] } }, body: `
    ${open} const r = {}, testers = () => document.activeElement === proj("/demo").querySelector("[role=switch]"), app = proj("/demo").querySelector(".desk-app button");
    app.focus(); app.click(); await __until(() => !proj("/demo").querySelector(".desk-apps")); r.app = !!(await __until(testers));
    const win = proj("/demo").querySelectorAll("[role=switch]")[1]; win.focus(); win.click(); await __until(() => proj("/demo").querySelectorAll("[role=switch]").length === 1); r.windows = !!(await __until(testers));
    const b = proj("/old").querySelector(".desk-forget"); r.gone = proj("/old").textContent.includes("This folder is gone"); b.focus(); b.click(); r.sent = !!(await __until(() => last() === '{"forget":{"project":"/old"}}'));
    await __until(() => !proj("/old")); r.forget = !!(await __until(() => document.activeElement === __q("#desk-projects")));
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },

  { name: "computer use settings: when the core does not answer, nothing is shown as a choice", cfg: { rulesFail: true }, body: `
    ${open} return { ok: !!__q("#desk-unread") && !__q("#desk-lists"), detail: __q("#desk-unread")?.textContent };` },

  { name: "computer use settings: with no project it says so", cfg: { rules: { ...START, projects: [] } }, body: `
    ${open} return { ok: __q("#desk-no-projects").textContent.startsWith("No projects yet."), detail: "" };` },

  { name: "computer use settings: every text goes through t()", cfg: {}, node: () => {
    const src = fs.readFileSync(new URL("../../ui/src/views/computer-settings.tsx", import.meta.url), "utf8");
    const bare = [...src.matchAll(/(?:[a-z"}\/]>)([^<>{}=();]*[A-Za-z]{2,}[^<>{}=();]*)<\//g)].map((m) => m[1]).concat([...src.matchAll(/(?:aria-label|placeholder|title)="([^"]+)"/g)].map((m) => m[1]).filter((x) => !["App lists", "When nobody is there", "Projects"].includes(x)));
    return { ok: !bare.length, detail: JSON.stringify(bare) }; } },

  // text that spills out of its box fails each check by itself
  ...[["Windows", 720, WIN], ["macOS", 720, { ...FULL, lists: "project" }], ["Windows", 1400, WIN]].map(([system, width, rules]) => ({ name: `computer use settings: long names and folders fit at ${width} px (${system}), and each control stays in its card and takes the focus`, cfg: { width, height: 800, rules }, body: `
    ${open} ${system === "macOS" ? 'await __until(() => __q(".perm-open"));' : ""} const pane = __q("#desk-lists").closest(".overflow-y-auto"), wide = pane.scrollWidth > pane.clientWidth, bad = [];
    const controls = [...pane.querySelectorAll("button, input:not([aria-hidden]), [role=switch]")].filter((x) => x.checkVisibility() && !x.disabled);
    for (const c of controls) { c.focus(); const b = c.getBoundingClientRect(); if (document.activeElement !== c || b.right > (c.closest(".bg-card") ?? pane).getBoundingClientRect().right + 1 || (c.matches("form input") && b.width < 100)) bad.push(c.outerHTML.slice(0, 120)); }
    __q(".desk-project").scrollIntoView(); return { ok: !wide && !bad.length && controls.length > 12, detail: JSON.stringify({ wide, bad, n: controls.length }) };` })),

  { name: "the computer use dialog of a chat with a shared list shows that list and where to change it", cfg: {}, body: `
    ${shared}
    await __until(() => __q("#computer-shared")); const d = __q("#computer-dialog"), r = {};
    r.says = __q("#computer-shared").textContent.includes("the list of the project “demo”"); r.list = [...d.querySelectorAll(".computer-app")].map((c) => c.textContent).join() === "“Mail”";
    r.whose = d.textContent.includes("The agent works in the apps of the project “demo”") && !d.textContent.includes("only in this chat"); r.fixed = !__q("#computer-app") && !d.querySelector(".computer-app button"); __q("#computer-settings").click();
    r.there = await __until(() => __q("#desk-lists") && !__q("#computer-dialog") && __q('[data-tab="computer"]').getAttribute("aria-current") === "true");
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },

  { name: "the computer use dialog: a click meant for the list of one project confirms no other project's", cfg: {}, body: `
    ${shared}
    const conf = () => __q("#computer-confirm"), sent = () => __calls.filter((x) => x.cmd === "set_chat_computer"), r = {};
    __desk.known = { on: false, apps: ["Mail"], open: [], more: 0 }; __tell(); r.ready = await __until(() => conf() && !conf().disabled);
    window.__shared = "/work/other"; __tell(); await __until(() => __q("#computer-shared").textContent.includes("“other”")); const t0 = performance.now(); conf().click(); r.early = conf().disabled && !sent().length;
    await __until(() => !conf().disabled); r.wait = performance.now() - t0 > 400; conf().click(); r.sent = await __until(() => sent().length === 1 && JSON.stringify(sent()[0].args.shared) === '{"project":"/work/other","ids":["com.apple.mail"]}');
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },

  ...["light", "dark"].flatMap((theme) => [
    { name: `no serious accessibility problem in the computer use settings (${theme})`, cfg: { axe: true, rules: WIN, settings: { theme } }, body: axeScan + `
      ${open} await scan("windows"); pick("desk-lists", "all"); await __until(() => __q("#desk-all")); await scan("one list"); pick("desk-nobody", "wait"); await __until(() => !__q("#desk-ticks")); await scan("wait");` + axeResult },
    { name: `picture: the computer use window of a chat with a shared list (${theme})`, shot: `computer-chat-shared-${theme}`, cfg: { width: 1280, height: 1000, settings: { theme } }, body: `
      ${shared} await __until(() => __q("#computer-shared")); await __sleep(600); return { ok: true, detail: "" };` },
    ...[["start", START, {}], ["used", { ...FULL, projects: [FULL.projects[0], START.projects[1]], all: [...apps("Notes", "Safari"), FULL.all[2]] }, {}], ["project", { ...FULL, lists: "project" }, { to: ".desk-project" }], ["narrow", FULL, { width: 720, height: 1500 }],
      ["windows", WIN, { platform: "Win32", to: ".desk-project" }], ["linux", LINUX, { platform: "Linux x86_64" }], ["gone", { ...FULL, lists: "own", projects: [{ ...FULL.projects[0], gone: true }] }, { to: "#desk-projects" }], ["problem", { ...START, problem: "broken", works: { ...START.works, missing: ["x"] } }, {}],
    ].map(([shot, rules, { to, ...cfg }]) => ({ name: `picture: computer use settings, ${shot} (${theme})`, shot: `computer-${shot}-${theme}`, cfg: { width: 1280, height: 1250, rules, settings: { theme }, ...cfg }, body: `
      ${open} ${to ? `__q("${to}").scrollIntoView();` : ""} await __sleep(600); return { ok: true, detail: "" };` })),
  ]),
];
};
