// wave-11-design checks: the default export gets the helpers of ui-check.mjs and returns its checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
// the Files panel's tree from the same list the old flat read gave (cfg.files), one folder at a time
export const stub = `
    case "list_dir": { const all = cfg.files || ["README.md", "src/app.tsx", "src/lib/util.ts"], pre = args.path ? args.path + "/" : "", seen = new Map();
      for (const f of all) if (f.startsWith(pre)) { const rest = f.slice(pre.length), i = rest.indexOf("/"); seen.set(i < 0 ? rest : rest.slice(0, i), i >= 0); }
      return [...seen].map(([name, dir]) => ({ name, dir })).sort((a, b) => b.dir - a.dir || a.name.localeCompare(b.name)); }
    case "find_files": return (cfg.files || ["README.md", "src/app.tsx", "src/lib/util.ts"]).filter((f) => f.toLowerCase().includes(args.q.trim().toLowerCase())).slice(0, 200);
    case "recent_files": return cfg.recentFiles || [];`;

// page code: answers of one command come `ms` late (installed before the page that reads it opens)
const slow = (cmd, ms) => `{ const o = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === ${JSON.stringify(cmd)}) await __sleep(${ms}); return o(c, a); }; }`;
// page code: window.__skel turns true once a skeleton row was in the page
const watchSkeleton = `window.__skel = false; new MutationObserver(() => { if (__q(".skeleton-row")) window.__skel = true; }).observe(document.body, { childList: true, subtree: true });`;

const SESSIONS = [{ kind: "run", id: "/demo/.practorum/run-a", title: "run-a", status: "running", project: "demo", engine: "claude-code", updated: Date.now(), costUsd: 1.5, features: 4, done: 3 },
                  { kind: "chat", id: "c1", title: "chat one", status: "idle", project: "demo", engine: "codex", updated: Date.now() - 60000, costUsd: null }];

// page code: run-a has PR #12 (and, with many, 60 more runs each with a PR of its own)
const withPrs = (many = 0) => `{ const o = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { const r = await o(c, a);
  if (c !== "list_runs") return r;
  const more = Array.from({ length: ${many} }, (_, i) => ({ ...r[1], space: "/demo/.practorum/run-m" + i, modified: r[1].modified - i - 1, pr: "https://github.com/o/r/pull/" + (100 + i) }));
  return [...r.map((x) => x.space.endsWith("run-a") ? { ...x, pr: "https://github.com/o/r/pull/12", branch: "practorum/run-a" } : { ...x, pr: "" }), ...more]; }; }`;
const ST = { open: true, draft: false, merged: false, conflicts: false, ready: false, review: "", failing: [], pending: [], blockers: [] };

const autosWithLast = (h) => [{ ...h.AUTOS[0], stats: { ...h.AUTOS[0].stats, last_event: { outcome: "ran", status: "failed" } } },
  { ...h.AUTOS[1], stats: { runs: 1, done: 1, failed: 0, awaiting: 0, noop: 0, last: "2026-12-13T08:00:00Z", last_event: { outcome: "ran", status: "done", result: "did_work" } } },
  { name: "aaa-paused", kind: "cron", repo: "/demo", engine: "fake", brief: "b", paused: true, schedule: { every: 30 } }];

// [shot name, cfg, page code that opens the screen] for the design review's screen tour
const tour = (h) => [
  ["new-chat", { chatCwd: "/demo" }, `__q('.mtab[data-mode="chat"]').click(); await __sleep(300); __q("#new-chat") && __q("#new-chat").click();`],
  ["chat", { chatCwd: "/demo", chatTail: h.TURN_B }, `${h.toChat}`],
  ["run", {}, `${h.runA}`],
  ["run-files", { recentFiles: ["src/app.tsx", "README.md"] }, `${h.runA} __q("#panel-files").click(); await __until(() => __q("#files-list .file-row"));`],
  ["inbox", { inbox: h.INBOX }, `__q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));`],
  ["inbox-empty", {}, `__q('.mtab[data-mode="inbox"]').click();`],
  ["sessions", { sessions: SESSIONS }, `__q('.mtab[data-mode="sessions"]').click(); await __until(() => __q(".session-row"));`],
  ["tracks", h.WS_CFG, `__q('.mtab[data-mode="tracks"]').click(); await __until(() => __q(".ws-row"));`],
  ["reviews", h.REVIEW_CFG, `${h.toReviews}`],
  ["pr", h.REVIEW_CFG, `${h.openPr}`],
  ["automations", { autos: autosWithLast(h) }, `${h.toAutos}`],
  ["automations-empty", {}, `practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click();`],
  ["automation-page", { autos: autosWithLast(h) }, `${h.toAutos} __q('.auto-row[data-name="nightly"] .auto-open').click(); (await __until(() => __q("#auto-open-page"))).click();`],
  ["stats", { stats: h.STATS }, `__q('.mtab[data-mode="stats"]').click();`],
  ["settings", {}, `__q('.mtab[data-mode="settings"]').click();`],
];

// page code: the font size of the first element a selector finds, in px ("none" when there is none)
const px = `const px = (sel) => { const e = typeof sel === "string" ? __q(sel) : sel; return e ? parseFloat(getComputedStyle(e).fontSize) : "none"; };`;

export default (h) => [
  // 11-1 the type scale
  { name: "type: body text is 13 px in the transcript, lists and buttons; metadata stays 12 px", cfg: { chatCwd: "/demo", chatTail: h.TURN_B, sessions: SESSIONS, autos: autosWithLast(h) }, body: `
    ${px} ${h.toChat} await __until(() => __q(".msg.agent"));
    const got = { user: px(".msg.user"), agent: px(".msg.agent .min-w-0"), button: px("#chat-tools") , row: px("#chatlist .run") };
    ${h.runA} __q("#panel-files").click(); await __until(() => __q("#files-list .file-row")); got.file = px("#files-list .file-row");
    __q('.mtab[data-mode="sessions"]').click(); await __until(() => __q(".session-row")); got.cell = px(".session-row td:nth-child(3)");
    ${h.toAutos} got.auto = px('.auto-row[data-name="nightly"] .an'); got.meta = px('.auto-row[data-name="nightly"] .an + * , .auto-row[data-name="nightly"] .auto-open .text-xs');
    const ok = ["user", "agent", "row", "file", "cell", "auto"].every((k) => got[k] === 13) && got.meta === 12;
    return { ok, detail: JSON.stringify(got) };` },
  { name: "type: section titles are 15 px with room above them", cfg: { stats: h.STATS }, body: `
    ${px} __q('.mtab[data-mode="stats"]').click(); await __until(() => [...document.querySelectorAll("#stats h2")].some((x) => x.textContent === "Badges"));
    const h2 = [...document.querySelectorAll("#stats h2")].find((x) => x.textContent === "Badges");
    const box = h2.getBoundingClientRect(), prev = h2.closest("section, div").previousElementSibling, room = prev ? box.top - prev.getBoundingClientRect().bottom : -1;
    const got = { stats: px(h2), room: Math.round(room) };   // read before the page goes
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("[data-tab]")); const sec = await __until(() => __q("#main-view section h2")); got.settings = px(sec);
    return { ok: got.stats === 15 && got.settings === 15 && got.room >= 16, detail: JSON.stringify(got) };` },
  // 11-7 the Files panel's lazy tree
  { name: "the Files tree reads one folder at a time: the root first, a folder when it opens, never the whole list", cfg: { chatCwd: "/demo",
      files: ["README.md", "src/app.tsx", "src/lib/util.ts", ...Array.from({ length: 6000 }, (_, i) => "big/f" + i + ".txt")] }, body: `
    ${h.runA} __q("#panel-files").click();
    await __until(() => __q('#files-list [data-path="src"]'));
    const first = __calls.filter((c) => c.cmd === "list_dir").map((c) => c.args.path);
    __q('#files-list [data-path="src"]').click(); const util = await __until(() => __q('#files-list [data-path="src/lib"]'));
    __q('#files-list [data-path="src/lib"]').click(); const leaf = await __until(() => __q('#files-list [data-path="src/lib/util.ts"]'));
    __q('#files-list [data-path="big"]').click(); const last = await __until(() => __q('#files-list [data-path="big/f5999.txt"]'));
    const paths = __calls.filter((c) => c.cmd === "list_dir").map((c) => c.args.path);
    return { ok: first.join() === "" && !!util && !!leaf && !!last && paths.join() === ",src,src/lib,big" && !__count("list_files"), detail: JSON.stringify({ first, paths, flat: __count("list_files") }) };` },
  { name: "the Files filter searches every file through the core and shows its hits", cfg: { chatCwd: "/demo", files: ["README.md", "src/app.tsx", "deep/a/b/c/needle.ts"] }, body: `
    ${h.runA} __q("#panel-files").click(); await __until(() => __q("#files-filter"));
    __set(__q("#files-filter"), "NEEDLE"); const hit = await __until(() => __q('#files-list [data-path="deep/a/b/c/needle.ts"]'));
    const asked = __calls.find((c) => c.cmd === "find_files");
    __set(__q("#files-filter"), "zzz"); const none = await __until(() => (__q("#files-list") || {}).textContent.includes("No match"));
    return { ok: !!hit && asked && asked.args.q === "NEEDLE" && none, detail: JSON.stringify({ hit: !!hit, asked: asked && asked.args, none }) };` },
  { name: "with no file open the Files panel lists the files changed lately, and one opens on a click", cfg: { chatCwd: "/demo", recentFiles: ["src/app.tsx", "README.md"] }, body: `
    ${h.runA} __q("#panel-files").click();
    const list = await __until(() => __q("#files-recent"));
    const rows = list ? [...list.querySelectorAll(".file-row")].map((r) => r.dataset.path) : [];
    list.querySelector('[data-path="src/app.tsx"]').click(); const shown = await __until(() => (__q("#preview-path") || {}).textContent === "src/app.tsx");
    const gone = !__q("#files-recent");
    return { ok: rows.join() === "src/app.tsx,README.md" && shown && gone, detail: JSON.stringify({ rows, shown, gone }) };` },
  // 11-4 automation detail as a page
  { name: "an automation opens as a full page from its quick view: breadcrumb, Run now, tabs with Flow, and back to the list", cfg: { autos: [...autosWithLast(h),
      { name: "fixer", kind: "after", after: "nightly", on: "failed", repo: "/demo", engine: "fake", brief: "fix it" }] }, body: `
    ${h.toAutos} __q('.auto-row[data-name="nightly"] .auto-open').click();
    const btn = await __until(() => __q("#auto-detail #auto-open-page")); btn.click();
    const page = await __until(() => __q("#auto-page") && !__q("#auto-detail") && !__q("#autos-table") && __q("#auto-page"));
    const tabs = page ? [...page.querySelectorAll("[data-tab]")].map((x) => x.dataset.tab) : [];
    const title = (__q("#auto-page h1") || {}).textContent, meta = (__q("#auto-page-meta") || {}).textContent || "", state = __q("#auto-page-state");
    __q("#auto-page-run").click(); const ran = await __until(() => __calls.some((c) => c.cmd === "run_automation" && c.args.name === "nightly"));
    __q('#auto-page [data-tab="flow"]').click();
    const flow = await __until(() => { const svg = __q("#auto-flow svg"); return svg && ["nightly", "fixer", "failed", "Every weekday at 9"].every((w) => svg.textContent.includes(w)); }, 15000);
    __q("#auto-crumb").click(); const back = await __until(() => __q("#autos-table") && !__q("#auto-page"));
    return { ok: !!page && tabs.join() === "overview,dashboard,events,flow,config" && title === "nightly" && meta.includes("Every weekday at 9") && (__q("#auto-page-state") || state).textContent === "Failing" && ran && flow && back,
      detail: JSON.stringify({ page: !!page, tabs, title, meta, ran, flow, back, svg: (__q("#auto-flow") || {}).textContent?.slice(0, 120) }) };` },
  // 11-3 automations table
  { name: "Automations is a table: name, trigger, next run, last result and health columns, each sortable", cfg: { autos: autosWithLast(h) }, body: `
    ${h.toAutos}
    const table = __q("#autos-table"), heads = table ? [...table.querySelectorAll("thead [data-sort]")].map((b) => b.dataset.sort) : [];
    const cell = (n, k) => (__q('.auto-row[data-name="' + n + '"] [data-col="' + k + '"]') || {}).textContent || "";
    const got = { trigger: cell("nightly", "trigger"), next: cell("nightly", "next"), last: cell("nightly", "last"), health: cell("nightly", "health"),
                  hookLast: cell("hook", "last"), hookHealth: cell("hook", "health"), never: cell("aaa-paused", "last"), pausedHealth: cell("aaa-paused", "health") };
    const order = () => [...document.querySelectorAll("#autos-table .auto-row")].map((r) => r.dataset.name).join();
    const byName = order();   // by name at first
    __q('[data-sort="name"]').click(); await __sleep(80); const byNameDown = order();
    __q('[data-sort="health"]').click(); await __sleep(80); const byHealth = order();
    __q('[data-sort="next"]').click(); await __sleep(80); const byNext = order();   // one with a next run first; paused and webhook last
    __q('[data-sort="last"]').click(); await __sleep(80); const byLast = order();
    const ok = heads.join() === "name,trigger,next,last,health" && got.trigger.startsWith("Every weekday at 9") && got.next.startsWith("Mon") && !got.next.includes("·")
      && got.last.includes("failed") && got.health === "Failing" && got.hookLast.includes("done") && got.hookHealth === "Healthy" && got.never === "Not yet" && got.pausedHealth === "Paused"
      && byName === "aaa-paused,hook,nightly" && byNameDown === "nightly,hook,aaa-paused" && byHealth.startsWith("nightly") && byLast.startsWith("hook") && byNext.startsWith("nightly")
      && !!__q('.auto-row[data-name="nightly"] .auto-run') && !!__q('.auto-row[data-name="nightly"] .auto-menu') && !!__q('.auto-row[data-name="nightly"] .auto-open');
    return { ok, detail: JSON.stringify({ heads, got, byName, byNameDown, byHealth, byLast, byNext }) };` },
  // 11-6 progress
  { name: "All sessions has a Progress column: a run's features merged of all, sortable; a chat shows none", cfg: { sessions: [...SESSIONS,
      { kind: "run", id: "/demo/.practorum/run-b", title: "run-b", status: "done", project: "demo", engine: "fake", updated: Date.now() - 1000, costUsd: null, features: 2, done: 2 }] }, body: `
    __q('.mtab[data-mode="sessions"]').click(); await __until(() => __q(".session-row"));
    const cell = (id) => __q('.session-row[data-id="' + id + '"] .session-progress');
    const a = cell("/demo/.practorum/run-a"), chat = cell("c1");
    const bar = a && a.querySelector('[role="progressbar"], [data-slot="progress"]');
    __q('[data-sort="progress"]').click(); await __sleep(100);
    const order = [...document.querySelectorAll(".session-row")].map((r) => r.dataset.id);
    return { ok: !!a && a.textContent.includes("3/4") && !!bar && chat && chat.textContent === "—" && order[0] === "/demo/.practorum/run-b",
      detail: JSON.stringify({ a: a && a.textContent, bar: !!bar, chat: chat && chat.textContent, order }) };` },
  { name: "a pull request's Checks tab shows a bar of passed, failed and running checks", cfg: { ...h.REVIEW_CFG, prChecks: [...h.PR_CHECKS, { name: "build", state: "IN_PROGRESS", bucket: "pending", link: "", workflow: "CI" },
      { name: "e2e", state: "SUCCESS", bucket: "pass", link: "", workflow: "CI" }] }, body: `
    ${h.openPr} ${h.prTab("checks")} const bar = await __until(() => __q("#pr-checks-progress"));
    const seg = (k) => { const e = bar && bar.querySelector('[data-part="' + k + '"]'); return e ? Math.round(parseFloat(e.style.width)) : -1; };
    return { ok: !!bar && seg("pass") === 50 && seg("fail") === 25 && seg("pending") === 25 && bar.textContent.includes("2 of 4"),
      detail: bar ? JSON.stringify({ text: bar.textContent, pass: seg("pass"), fail: seg("fail"), pending: seg("pending") }) : "no bar" };` },
  // 11-5 live PR state on sidebar rows
  ...[["open", {}, "open"], ["draft", { draft: true }, "draft"], ["merged", { open: false, merged: true }, "merged"], ["closed", { open: false }, "closed"],
      ["failing", { failing: [{ name: "test" }] }, "checks failing"]].map(([state, over, word]) => ({
    name: `a run row with a ${state} pull request shows that state on its #12 chip`, cfg: { ...h.REVIEW_CFG, mergeStatus: { ...ST, ...over } }, body: `
    ${withPrs()} practorum.setRepo("/demo");
    const chip = await __until(() => __q('#runlist [data-key="run:/demo/.practorum/run-a"] .row-pr[data-state]'));
    return { ok: !!chip && chip.dataset.state === "${state}" && chip.textContent === "#12" && chip.getAttribute("aria-label").includes(${JSON.stringify(word)}) && !!chip.querySelector("svg"),
      detail: chip ? JSON.stringify({ state: chip.dataset.state, label: chip.getAttribute("aria-label"), text: chip.textContent }) : "no state" };` })),
  { name: "PR states are read only for sidebar rows on screen", cfg: { ...h.REVIEW_CFG, mergeStatus: ST, height: 700 }, body: `
    ${withPrs(60)} practorum.setRepo("/demo");
    await __until(() => __q('#runlist [data-key="run:/demo/.practorum/run-a"] .row-pr[data-state]'));
    await __sleep(300);
    const asked = new Set(__calls.filter((c) => c.cmd === "pr_merge_status").map((c) => c.args.number));
    const last = __q('#runlist [data-key="run:/demo/.practorum/run-m59"] .row-pr');
    last.scrollIntoView(); const seen = await __until(() => __calls.some((c) => c.cmd === "pr_merge_status" && c.args.number === 159));
    return { ok: asked.size > 3 && asked.size < 40 && !asked.has(159) && seen, detail: JSON.stringify({ asked: asked.size, seen }) };` },

  // 11-2 loading
  { name: "a spinner stays invisible for its first 300 ms; a lasting-state spinner shows at once", cfg: {}, body: `
    const late = document.body.appendChild(Object.assign(document.createElement("span"), { className: "animate-spin" }));
    const now = document.body.appendChild(Object.assign(document.createElement("span"), { className: "animate-spin spin-now" }));
    const at0 = [getComputedStyle(late).opacity, getComputedStyle(now).opacity];
    await __sleep(450);
    const at450 = getComputedStyle(late).opacity;
    return { ok: at0[0] === "0" && at0[1] === "1" && at450 === "1", detail: JSON.stringify({ at0, at450 }) };` },
  { name: "a running run's status badge spins at once (it marks a lasting state)", cfg: {}, body: `
    ${h.runA}
    const spin = await __until(() => __q("main .animate-spin, #main-view .animate-spin"));
    return { ok: !!spin && spin.classList.contains("spin-now"), detail: spin ? spin.getAttribute("class") : "no spinner" };` },
  ...[["sessions", "list_sessions", ".session-row", { sessions: SESSIONS }], ["tracks", "list_tracks", ".ws-row", h.WS_CFG]].flatMap(([mode, cmd, row, cfg]) => [
    { name: `a slow ${mode} list shows skeleton rows until it loads`, cfg, body: `
      ${slow(cmd, 900)} ${watchSkeleton}
      __q('.mtab[data-mode="${mode}"]').click();
      const sk = await __until(() => __q(".skeleton-row"), 900);
      const rows = await __until(() => __q("${row}"), 3000);
      return { ok: !!sk && !!rows && !__q(".skeleton-row"), detail: JSON.stringify({ skeleton: !!sk, rows: !!rows, left: !!__q(".skeleton-row") }) };` },
    { name: `a fast ${mode} list never flashes a skeleton`, cfg, body: `
      ${watchSkeleton}
      __q('.mtab[data-mode="${mode}"]').click();
      await __until(() => __q("${row}")); await __sleep(400);
      return { ok: !!__q("${row}") && !window.__skel, detail: "skeleton seen: " + window.__skel };` },
  ]),
  // 11-8 design review fixes (the fix list in the wave plan)
  { name: "design: the Automations table shows a whole trigger and the list pages share one left edge", cfg: { autos: autosWithLast(h), sessions: SESSIONS, width: 1400 }, body: `
    ${h.toAutos} const when = __q('.auto-row[data-name="nightly"] .auto-when'), whole = when.scrollWidth <= when.clientWidth;
    const left = (sel) => Math.round(__q(sel).getBoundingClientRect().left);
    const autos = left("#main-view h1");
    __q('.mtab[data-mode="sessions"]').click(); await __until(() => __q(".session-row")); const sessions = left("#main-view h1");
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats h1")); const stats = left("#main-view h1");
    return { ok: whole && autos === sessions && sessions === stats, detail: JSON.stringify({ text: when.textContent, whole, autos, sessions, stats }) };` },
  { name: "design: an automation with no runs says so in its chart, dates show no seconds, and the page's tab line spans the page", cfg: { autos: autosWithLast(h) }, body: `
    ${h.toAutos} __q('.auto-row[data-name="aaa-paused"] .auto-open').click(); const chart = await __until(() => __q("#auto-runs-chart"));
    const empty = chart.textContent.includes("No runs in the last 30 days");
    __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#auto-detail"));
    __q('.auto-row[data-name="nightly"] .auto-open').click(); await __until(() => __q("#auto-last"));
    const last = __q("#auto-last").textContent; __q("#auto-open-page").click(); await __until(() => __q("#auto-page"));
    const meta = __q("#auto-page-meta").textContent, list = __q('#auto-page [data-slot="tabs-list"]'), page = __q("#auto-page");
    const span = list.getBoundingClientRect().width / page.getBoundingClientRect().width;
    const secs = /\d:\d\d:\d\d/;
    return { ok: empty && !secs.test(last) && !secs.test(meta) && span > 0.95, detail: JSON.stringify({ empty, last, meta, span }) };` },
  // 11-8 the screen tour for the design review: SHOTS=dir FILE=wave-11-design node tests/ui-check.mjs
  ...["light", "dark"].flatMap((theme) => tour(h).map(([shot, cfg, go]) => ({ name: `screen: ${shot} (${theme})`, shot: `${shot}-${theme}`,
    cfg: { width: 1400, height: 900, ...cfg, settings: { ...(cfg.settings || {}), theme } }, body: `${go} await __sleep(700); return { ok: true, detail: "" };` }))),
];
