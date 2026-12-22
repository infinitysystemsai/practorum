// Wave 7 checks: the default export gets the helpers of ui-check.mjs and returns this wave's checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for this wave's new commands.
export const stub = `
    case "readiness_criteria": return window.__crit || cfg.criteria || [];
    case "set_readiness_criteria": window.__crit = args.criteria; return args.criteria;
    case "network_check": return [{ group: "Models", host: "api.anthropic.com", status: "ok", detail: "HTTP 404 in 120 ms" },
      { group: "Models", host: "api.openai.com", status: "fail", detail: "TLS: the secure connection failed" },
      { group: "GitHub", host: "github.com", status: "warn", detail: "HTTP 503 in 300 ms" },
      { group: "Connectors", host: "MCP Registry", status: "fail", detail: "DNS: could not resolve the host" }];
    case "computer_permissions": return window.__perms || { screen: true, accessibility: false };
    case "plan_limits": return cfg.limits || [];
    case "update_cli": if (cfg.holdUpdate) await __until(() => window.__updGo, 5000); else await __sleep(100); if (args.cli === "claude") throw "1 runs and 0 chat turns are working: update when they are done"; return "$ brew upgrade codex\\nUpgraded codex";
    case "disk_space": return window.__disk || cfg.disk || { free: 200e9, total: 500e9, level: "ok" };`;

// a scored report at level 2: one level-3 criterion fails; its rationale carries markup that must stay text
const crit = (name, category, level, ok, rationale) => ({ name, category, level, ok, score: ok ? 1 : 0, rationale });
export const REPORT = { ok: true, at: 0, commands_from: "", commit: "abc1234", branch: "main", level: 2, score: 75, checks: [],
  criteria: [crit("tool: git", "Gate", 1, true, "found"), crit("readme run steps", "Docs", 2, true, "README.md has a section"),
    crit("agent docs", "Docs", 2, true, "found AGENTS.md"), crit("test command", "Testing", 3, false, "no test <b>command</b>"),
    crit("CI workflow", "Testing", 4, false, "no CI workflow")] };
const openReady = (report, days = 0) => `window.__ready = { ...${JSON.stringify(report)}, at: Math.floor(Date.now() / 1000) - ${days} * 86400 };
    await __until(() => __calls.some((x) => x.cmd === "list_runs"));
    __q("#repo").click(); await __until(() => __q("#project-readiness")); __q("#project-readiness").click();
    await __until(() => __q("#ready-status"));`;

const saved = (ext) => `__calls.filter((x) => x.cmd === "save_download" && x.args.name.endsWith("${ext}")).map((x) => new TextDecoder().decode(new Uint8Array(x.args.bytes))).pop() || ""`;

// no connector saved until save_connector is called
const noConnectors = `const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (cmd, args) => {
      if (cmd === "read_connectors") { __calls.push({ cmd, args }); return { mcpServers: window.__savedConn ? { github: { type: "http", url: "https://x" } } : {} }; }
      if (cmd === "save_connector") window.__savedConn = true;
      return orig(cmd, args);
    };`;

const openLesson = (id) => `__q("#help-menu").click(); await __until(() => __q("#help-lessons")); __q("#help-lessons").click();
    await __until(() => __q("#academy .track")); __q('#academy [data-track="${id.split("/")[0]}"]').click();
    await __until(() => __q('#academy [data-lesson="${id}"]')); __q('#academy [data-lesson="${id}"]').click(); await __until(() => __q("#lesson-step"));`;

// 30 days of cost: nothing, then $2 on day 28 and $0.5 the last day
const COST_DAYS = Array.from({ length: 30 }, (_, i) => ({ day: "2026-11-" + String(i + 1).padStart(2, "0"), costUsd: i === 27 ? 2 : i === 29 ? 0.5 : 0 }));

const NO_RESULTS = { perMerged: { count: 0, costUsd: null }, estimated: false, unpriced: 0, merged: 0, firstTime: 0, started: 0, redone: 0, ended: 0, alone: 0 };

export default (h) => [
  { name: "the runtime gate lists the oldest claude and codex versions the engine works with", cfg: { runtimeBadChecks: 1 }, body: `
    const mins = (__q("#runtime-mins") || {}).textContent || "";
    return { ok: !!__q("#runtime-block") && mins.includes("claude 2.1.86") && mins.includes("codex 0.46.0") && mins.includes("grok 2.0.25") && __count("setup_status") === 0, detail: mins };` },
  { name: "a track run on an almost full disk starts nothing and tells the lead agent why; on a low disk it starts with the banner", cfg: {
      disk: { free: 0.5e9, total: 500e9, level: "critical" }, wsRequests: [
        { ws: "w1", id: "r-000000000071", tool: "start_run", text: "Add it", title: "Add it", repo: "/demo", name: "W", approvePlan: true },
        { ws: "w1", id: "r-000000000072", tool: "start_chat", text: "Why?", title: "Why?", repo: "/demo", name: "W", approvePlan: true }] }, body: `
    const first = await __until(() => __count("answer_track_request") === 2, 5000);
    const ans = __calls.filter((x) => x.cmd === "answer_track_request").map((x) => x.args.result);
    const refused = ans[0].ok === false && /disk/i.test(ans[0].error) && __count("start_run") === 0 && ans[1].ok === true;
    window.__disk = { free: 3e9, total: 500e9, level: "low" };
    __cfg.wsRequests = [{ ws: "w1", id: "r-000000000073", tool: "start_run", text: "Add it", title: "Add it", repo: "/demo", name: "W", approvePlan: true }];
    const started = await __until(() => __count("start_run") === 1, 5000);
    const banner = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].some((e) => e.textContent.includes("Low disk space")));
    return { ok: first && refused && started && banner && !__q("#low-disk-ask"), detail: JSON.stringify({ ans, started, banner }) };` },
  { name: "Diagnostics shows each line an agent CLI update prints while it runs", cfg: { holdUpdate: true, diag: { ...h.DIAG, versions: { ...h.DIAG.versions, codex: "codex-cli 0.40.0" } } }, body: `
    __q("#help-menu").click(); await __until(() => __q("#help-diagnostics")); __q("#help-diagnostics").click();
    (await __until(() => __q("#diag-update-codex"))).click();
    await __until(() => __on["cli-update-line"]);
    __on["cli-update-line"]({ payload: { cli: "codex", line: "$ brew upgrade codex" } });
    __on["cli-update-line"]({ payload: { cli: "codex", line: "==> Downloading codex 0.50.0" } });
    const log = () => (__q("#diag-update-log") || {}).textContent || "";
    const live = await __until(() => log().includes("Downloading codex 0.50.0") && log().includes("$ brew upgrade codex"));
    const other = __q("#diag-update-claude"), blocked = !!other && other.disabled;
    window.__updGo = true;
    const done = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].some((e) => e.textContent.includes("Upgraded codex")));
    const free = await __until(() => !__q("#diag-update-claude").disabled);
    return { ok: live && blocked && done && free && !__q("#diag-update-log"), detail: JSON.stringify({ live, blocked, done, free, log: log() }) };` },
  { name: "a bug report says what goes in it, and engine logs go in only when picked", cfg: { diag: h.DIAG }, body: `
    __q("#help-menu").click(); await __until(() => __q("#help-diagnostics")); __q("#help-diagnostics").click();
    const what = await __until(() => __q("#diag-what"));
    __q("#diag-save").click(); await __until(() => __count("save_bug_report") === 1);
    const first = __calls.filter((x) => x.cmd === "save_bug_report").pop().args.withLogs;
    __q("#diag-with-logs").click(); await __sleep(50); __q("#diag-save").click(); await __until(() => __count("save_bug_report") === 2);
    const second = __calls.filter((x) => x.cmd === "save_bug_report").pop().args.withLogs;
    return { ok: !!what && /chat messages/i.test(what.textContent) && first === false && second === true, detail: JSON.stringify({ what: what && what.textContent, first, second }) };` },
  { name: "a run and a chat that an older engine still works on say so", cfg: { runStatus: "running", chatRunning: true }, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (cmd, args) => { const r = await orig(cmd, args); return (cmd === "read_run" || cmd === "read_chat") && r ? { ...r, olderEngine: true } : r; };
    ${h.runA}
    const run = await __until(() => __q("#run-older-engine"));
    ${h.toChat}
    const chat = await __until(() => __q("#chat-older-engine"));
    return { ok: !!run && !!chat && run.textContent.includes("older engine"), detail: JSON.stringify({ run: run && run.textContent, chat: !!chat }) };` },
  { name: "Diagnostics shows the licenses the released app carries, and says so when a build has none", cfg: { diag: h.DIAG }, body: `
    __q("#help-menu").click(); await __until(() => __q("#help-diagnostics")); __q("#help-diagnostics").click();
    const btn = await __until(() => __q("#diag-licenses")), real = window.fetch, text = () => __q("#licenses-dialog pre")?.textContent || "";
    window.fetch = async () => new Response("<!doctype html><p>app</p>"); btn.click();
    const none = await __until(() => text().includes("does not include"));
    __key(document.activeElement, "Escape"); await __until(() => !__q("#licenses-dialog"));
    window.fetch = async (u) => new Response(u === "/THIRD-PARTY-NOTICES.txt" ? "Third-party software\\nkatex 0.18.10" : ""); btn.click();
    const some = await __until(() => text().includes("katex 0.18.10")); window.fetch = real;
    return { ok: !!none && !!some, detail: JSON.stringify({ none, some }) };` },
  { name: "Diagnostics updates an agent CLI with its Update button and says what happened, or why it refused", cfg: { diag: { ...h.DIAG, versions: { ...h.DIAG.versions, codex: "codex-cli 0.40.0" } } }, body: `
    __q("#help-menu").click(); await __until(() => __q("#help-diagnostics")); __q("#help-diagnostics").click();
    const btn = await __until(() => __q("#diag-update-codex")); btn.click();
    const ok = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].some((e) => e.textContent.includes("Upgraded codex")));
    __q("#diag-update-claude").click();
    const no = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].some((e) => e.textContent.includes("chat turns are working")));
    const asked = __calls.filter((x) => x.cmd === "update_cli").map((x) => x.args.cli).join();
    return { ok: ok && no && asked === "codex,claude" && !__q("#diag-update-git"), detail: JSON.stringify({ ok, no, asked }) };` },
  { name: "the setup card says an agent CLI older than the minimum needs an update, and its fix opens Diagnostics", cfg: { diag: h.DIAG, setup: { ...h.SETUP,
      claude: { installed: true, signedIn: true, version: "1.0.5", min: "2.1.86", old: true } } }, body: `
    __q('.mtab[data-mode="inbox"]').click(); const item = await __until(() => __q('.setup-item[data-item="claude"]'));
    const done = !!item.dataset.done, says = item.textContent;
    item.querySelector(".setup-fix").click(); const diag = await __until(() => __q("#diagnostics"));
    return { ok: !done && says.includes("Update needed") && says.includes("2.1.86") && !!diag, detail: JSON.stringify({ done, says, diag: !!diag }) };` },
  { name: "the setup card asks for the CLI status once, and asks again when an update finishes so Update needed goes away", cfg: { holdUpdate: true, diag: { ...h.DIAG, versions: { ...h.DIAG.versions, codex: "codex-cli 0.40.0" } }, setup: { ...h.SETUP,
      codex: { installed: true, signedIn: true, version: "0.40.0", min: "0.46.0", old: true } } }, body: `
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q('#setup-checklist .setup-item[data-item="codex"]'));
    __q("#help-menu").click(); await __until(() => __q("#help-setup")); __q("#help-setup").click();
    await __until(() => __q('#setup-dialog .setup-item[data-item="codex"]'));
    const once = __count("setup_status");
    __key(document.activeElement, "Escape"); await __until(() => !__q("#setup-dialog"));
    __q("#help-menu").click(); await __until(() => __q("#help-diagnostics")); __q("#help-diagnostics").click();
    (await __until(() => __q("#diag-update-codex"))).click();
    __cfg.setup = { ...__cfg.setup, codex: { installed: true, signedIn: true, version: "0.50.0", min: "0.46.0", old: false } };
    window.__updGo = true;
    await __until(() => __count("setup_status") > once); __q('.mtab[data-mode="inbox"]').click(); 
    const item = () => __q('#setup-checklist .setup-item[data-item="codex"]');
    const fresh = await __until(() => item() && item().dataset.done !== undefined && !item().textContent.includes("Update needed"));
    return { ok: once === 1 && !!fresh, detail: JSON.stringify({ once, calls: __count("setup_status"), says: item() && item().textContent }) };` },
  { name: "a forced 300 ms task shows in Diagnostics under Slow UI with the view name", cfg: { diag: h.DIAG }, body: `
    __q('.mtab[data-mode="stats"]').click(); await __sleep(300);
    const end = performance.now() + 300; while (performance.now() < end) {}   // block the page for 300 ms
    await __sleep(300);
    __q("#help-menu").click(); await __until(() => __q("#help-diagnostics")); __q("#help-diagnostics").click();
    const row = await __until(() => [...document.querySelectorAll("#slow-ui .slow-row")].find((r) => r.dataset.view === "stats" && Number(r.dataset.ms) >= 290));
    return { ok: !!row, detail: JSON.stringify([...document.querySelectorAll("#slow-ui .slow-row")].map((r) => r.dataset.view + ":" + r.dataset.ms)) };` },
  { name: "Stats shows a bar per plan window with how much is used and when it resets", cfg: { stats: h.STATS, limits: [
      { engine: "codex", window: "5h", used: 40, resets_at: Math.floor(Date.now() / 1000) + 5400 }, { engine: "codex", window: "weekly", used: 12.5, resets_at: null }] }, body: `
    __q('.mtab[data-mode="stats"]').click(); await __until(() => document.querySelectorAll("#stats-limits .limit").length === 2);
    const rows = [...document.querySelectorAll("#stats-limits .limit")].map((r) => r.dataset.window + ":" + r.querySelector("[role=meter]").getAttribute("aria-valuenow") + ":" + r.textContent);
    return { ok: rows[0].startsWith("5h:40:") && rows[0].includes("40%") && rows[0].includes("Resets") && rows[1].startsWith("weekly:12.5:"), detail: JSON.stringify(rows) };` },
  { name: "Stats lists the most and least used tools, and the connectors and skills never used", cfg: { stats: { ...h.STATS, tools: {
      tools: [{ name: "Edit", count: 40 }, { name: "Read", count: 12 }, { name: "Grep", count: 1 }],
      connectors: [{ name: "github", count: 2 }, { name: "linear", count: 0 }], skills: [{ name: "pdf", count: 3 }, { name: "unused", count: 0 }] } } }, body: `
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats-tools"));
    const rows = (k) => [...document.querySelectorAll('#stats-tools [data-kind="' + k + '"] .tool-row')].map((r) => r.dataset.name + ":" + (r.dataset.never ? "never" : r.dataset.count));
    const tools = rows("tools").join(), conns = rows("connectors").join(), skills = rows("skills").join();
    return { ok: tools === "Edit:40,Read:12,Grep:1" && conns === "github:2,linear:never" && skills === "pdf:3,unused:never",
             detail: JSON.stringify({ tools, conns, skills }) };` },
  { name: "Stats shows a cost bar per day and clicking a bar pins its tooltip; the Pareto view sorts cost by model with a cumulative line", cfg: { stats: { ...h.STATS, costDays: COST_DAYS,
      models: [{ engine: "codex", model: "a", tokens: 1, costUsd: 1 }, { engine: "claude-code", model: "b", tokens: 1, costUsd: 3 }, { engine: "codex", model: "c", tokens: 1, costUsd: null }] } }, body: `
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats-cost-days .cost-day"));
    const bars = document.querySelectorAll("#stats-cost-days .cost-day"); bars[27].click();
    const tip = await __until(() => __q("#cost-tip[data-pinned]"));
    const says = tip ? tip.textContent : "";
    bars[27].dispatchEvent(new MouseEvent("mouseleave", { bubbles: true })); await __sleep(50);
    const stays = !!__q("#cost-tip[data-pinned]");
    bars[27].click(); const unpinned = await __until(() => !__q("#cost-tip[data-pinned]"));
    const order = [...document.querySelectorAll("#stats-pareto .pareto-bar")].map((b) => b.dataset.label).join();
    const cum = [...document.querySelectorAll("#stats-pareto .pareto-bar")].map((b) => b.dataset.cum).join();
    return { ok: bars.length === 30 && says.includes("$2.00") && stays && unpinned && order === "claude-code/b,codex/a" && cum === "75,100" && !!__q("#stats-pareto polyline"),
             detail: JSON.stringify({ n: bars.length, says, stays, unpinned, order, cum }) };` },
  { name: "Stats shows the cost per merged pull request, with how many were opened and not checked, and per validated feature", cfg: { stats: { ...h.STATS, perPr: { count: 2, costUsd: 1.5, opened: 5, unknown: 1 }, perFeature: { count: 8, costUsd: 0.25 } } }, body: `
    __q('.mtab[data-mode="stats"]').click(); const pr = await __until(() => __q("#stat-per-pr"));
    const a = pr ? pr.textContent : "", b = (__q("#stat-per-feature") || {}).textContent || "";
    return { ok: a.includes("Cost per merged pull request") && a.includes("$1.50") && a.includes("2 merged of 5 opened") && a.includes("1 not checked")
               && b.includes("$0.25") && b.includes("8 features"), detail: JSON.stringify({ a, b }) };` },
  { name: "Stats shows the results of the last 30 days beside the 30 days before, and says when a cost is estimated", cfg: { stats: h.STATS }, body: `
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats-results"));
    const got = ["cost", "first", "redo", "alone"].map((k) => { const x = __q("#result-" + k); return x ? x.querySelector(".stat-value").textContent + " | " + x.querySelector(".stat-note").textContent : "missing"; });
    return { ok: got.join(" / ") === "$1.25 | estimated · 6 merged · $2.10 before / 75% | 6 of 8 merged · 50% before / 33% | 3 of 9 started · 50% before / 71% | 5 of 7 runs · 40% before", detail: JSON.stringify(got) };` },
  { name: "Stats results without any run show dashes, never 0% or NaN; an older core's stats show no results", cfg: { stats: { ...h.STATS, results: { now: { ...NO_RESULTS, unpriced: 2 }, before: NO_RESULTS } } }, body: `
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats-results"));
    const got = [...document.querySelectorAll("#stats-results .stat")].map((x) => x.querySelector(".stat-value").textContent + x.querySelector(".stat-note").textContent);
    cfg.stats = { ...cfg.stats, results: undefined }; __q("#stats-refresh").click(); const gone = await __until(() => !__q("#stats-results")), page = !!__q("#stat-runs");
    return { ok: got.length === 4 && got[0] === "—— before" && got.every((x) => x.startsWith("—") && x.endsWith("— before") && !/%|NaN|\\$/.test(x)) && gone && page, detail: JSON.stringify({ got, gone, page }) };` },
  ...["light", "dark"].map((theme) => ({ name: "each Stats result says how it is counted on keyboard focus, and how many runs had no cost, " + theme, cfg: { stats: h.STATS, settings: { theme } }, body: `
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats-results"));
    const tips = {}; document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));   // focus shows a tooltip for the keyboard only
    for (const k of ["first", "redo", "alone", "cost"]) { const b = __q("#result-" + k + " .stat-help"); b.focus(); await __until(() => b.hasAttribute("data-popup-open"));
      const tip = await __until(() => [...document.querySelectorAll('[data-slot="tooltip-content"]')].find((x) => x.hasAttribute("data-open"))); await __sleep(200);
      tips[k] = { shown: tip ? tip.textContent : "", label: b.getAttribute("aria-label") }; }
    return { ok: Object.values(tips).every((x) => x.shown.length > 30 && x.label.endsWith(x.shown)) && tips.cost.shown.includes("2 runs without any cost are left out") && tips.cost.shown.includes("Estimated")
               && tips.first.shown.includes("first attempt") && tips.redo.shown.includes("merge conflict") && tips.alone.shown.includes("Approving the plan"), detail: JSON.stringify(tips) };` })),
  { name: "choosing the data role puts the data connectors first in Add a connector and is kept after reload", cfg: { setup: h.SETUP }, body: `
    ${noConnectors}
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q("#setup-checklist .setup-item")); __q("#setup-recheck").click();
    await __until(() => __q('.setup-item[data-item="connectors"] .setup-fix'));
    __q('#setup-checklist .role-tile[data-role="data"]').click();
    const pressed = await __until(() => __q('#setup-checklist .role-tile[data-role="data"][aria-pressed="true"]'));
    __q('.setup-item[data-item="connectors"] .setup-fix').click(); await __until(() => __q(".setup-pick"));
    const picks = [...document.querySelectorAll("#setup-checklist .setup-pick")].map((b) => b.dataset.id);
    const saved = (JSON.parse(localStorage.getItem("practorum.settings")) || {}).role;
    __q("#help-menu").click(); await __until(() => __q("#help-setup")); __q("#help-setup").click();
    const again = await __until(() => __q('#setup-dialog .role-tile[data-role="data"][aria-pressed="true"]'));
    __key(document.activeElement, "Escape"); await __until(() => !__q("#setup-dialog"));
    __q("#help-menu").click(); await __until(() => __q("#help-lessons")); __q("#help-lessons").click(); await __until(() => __q("#academy .track"));
    const tracks = [...document.querySelectorAll("#academy .track")].map((b) => b.dataset.track).join();
    return { ok: !!pressed && ["supabase", "neon"].includes(picks[0]) && !picks.slice(0, 3).includes("figma") && saved === "data" && !!again
               && tracks === "getting-started,automations-and-connectors,runs-and-review",
             detail: JSON.stringify({ picks, saved, again: !!again, tracks }) };` },
  { name: "an auto-advance lesson moves to the next one when its act fires, and a delayed tip shows after its delay", cfg: {}, body: `
    const st = window.setTimeout; window.setTimeout = (f, ms, ...a) => st(f, ms >= 5000 ? 50 : ms, ...a);   // fake timers: a tip's delay passes at once
    ${openLesson("getting-started/01-find-your-way")}
    const tip = await __until(() => __q("#lesson-tip"));
    dispatchEvent(new CustomEvent("practorum:did", { detail: "palette-opened" }));
    const moved = await __until(() => __q("#academy-title").textContent === "Add a project");
    const saved = JSON.parse(localStorage.getItem("practorum.academy")).done.includes("getting-started/01-find-your-way");
    return { ok: !!tip && tip.textContent.includes("⌘K") && moved && saved, detail: JSON.stringify({ tip: tip && tip.textContent, moved, saved, title: __q("#academy-title").textContent }) };` },
  { name: "a lesson's preset sets the autonomy of the next chat started from it, and only that one", cfg: {}, body: `
    const orig = __TAURI__.core.invoke; let made = 3;   // each new chat its own id (the stub always answers c3)
    __TAURI__.core.invoke = async (cmd, args) => { if (cmd !== "new_chat") return orig(cmd, args);
      __calls.push({ cmd, args }); const id = "c" + ++made; __chats[id] = { title: "New chat", engine: args.engine, messages: [] }; return id; };
    __q('.mtab[data-mode="chat"]').click(); await __until(() => __q("#new-chat"));
    ${openLesson("getting-started/05-staying-safe")}
    const sendIn = async () => { __q("#new-chat").click(); await __until(() => __q("#chat-input")); await __sleep(150);
      const n = __count("send_chat"); __set(__q("#chat-input"), "hi"); __key(__q("#chat-input"), "Enter"); await __until(() => __count("send_chat") > n);
      return __calls.filter((x) => x.cmd === "send_chat").pop().args.autonomy; };
    const first = await sendIn(); const second = await sendIn();
    return { ok: first === "low" && second !== "low", detail: JSON.stringify({ first, second }) };` },
  { name: "a lesson with a spotlight step dims everything but its anchor, and the worked example shows its pins in order", cfg: {}, body: `
    ${openLesson("runs-and-review/01-start-a-run")}
    const spot = await __until(() => __q("#spotlight"));
    const a = __q("#new").getBoundingClientRect(), r = spot && spot.getBoundingClientRect();
    const fits = r && Math.abs(r.left - a.left) <= 6 && Math.abs(r.top - a.top) <= 6 && Math.abs(r.width - a.width) <= 12 && Math.abs(r.height - a.height) <= 12;
    const dims = spot && getComputedStyle(spot).boxShadow.includes("9999px"), through = spot && getComputedStyle(spot).pointerEvents === "none";
    const pins = [...document.querySelectorAll("#lesson-body .example-line .example-pin")].map((p) => p.textContent).join();
    const notes = [...document.querySelectorAll("#lesson-body .example-note")].map((p) => p.dataset.pin).join();
    __q("#lesson-done").click(); const gone = await __until(() => !__q("#spotlight"));
    return { ok: fits && dims && through && pins === "1,2,3" && notes === "1,2,3" && gone, detail: JSON.stringify({ fits, dims, through, pins, notes, gone }) };` },
  { name: "a lesson step with an anchor shows a coachmark next to that element and hides it when the step is done", cfg: {}, body: `
    ${openLesson("getting-started/02-add-a-project")}
    const mark = await __until(() => __q("#coachmark"));
    const a = __q("#repo").getBoundingClientRect(), c = mark && mark.getBoundingClientRect();
    const gap = c ? Math.max(c.left - a.right, a.left - c.right, c.top - a.bottom, a.top - c.bottom) : 99;
    const says = mark ? mark.textContent : "";
    __q("#lesson-done").click(); const gone = await __until(() => !__q("#coachmark"));
    return { ok: !!mark && gap >= 0 && gap <= 16 && says.includes("Add project") && gone, detail: JSON.stringify({ gap, says, gone }) };` },
  { name: "the first-chat lesson's edit step ticks on any file edit (here a Write), not on a read", cfg: { chatRunning: true }, body: `
    ${h.toChat}
    ${openLesson("getting-started/04-your-first-chat")}
    __q("#lesson-done").click(); await __until(() => __q("#lesson-step").dataset.step === "2");
    const waiting = __q("#lesson-step").dataset.stepState;
    __chats.c1.messages.push({ event: "tool_call", name: "Read", detail: "a.txt" }); await __sleep(600);
    const still = __q("#lesson-step").dataset.stepState;
    __chats.c1.messages.push({ event: "tool_call", name: "Write", detail: "a.txt" });
    const done = await __until(() => __q("#lesson-step").dataset.stepState === "done", 4000);
    const saved = JSON.parse(localStorage.getItem("practorum.academy")).done.includes("getting-started/04-your-first-chat");
    return { ok: waiting === "waiting" && still === "waiting" && done && saved, detail: JSON.stringify({ waiting, still, done, saved }) };` },
  { name: "the readiness lesson ticks when the report arrives and again when Fix starts a chat", cfg: { projects: h.PROJECTS, settings: { project: "web" } }, body: `
    await __until(() => __calls.some((x) => x.cmd === "list_runs"));
    ${openLesson("getting-started/06-is-your-repo-ready")}
    const first = __q("#lesson-step").dataset.step + ":" + __q("#lesson-step").dataset.stepState;
    __q("#repo").click(); await __until(() => __q("#project-readiness")); __q("#project-readiness").click();
    await __until(() => __q("#ready-check")); __q("#ready-check").click();
    await __until(() => __q("#lesson-step").dataset.step === "2");
    const second = __q("#lesson-step").dataset.step + ":" + __q("#lesson-step").dataset.stepState;
    await __until(() => __q("#ready-fix")); __q("#ready-fix").click();
    await __until(() => __q("#lesson-step").dataset.stepState === "done");
    const saved = JSON.parse(localStorage.getItem("practorum.academy")).done.includes("getting-started/06-is-your-repo-ready");
    return { ok: first === "1:waiting" && second === "2:waiting" && saved, detail: JSON.stringify({ first, second, saved }) };` },
  { name: "the computer use card shows Screen Recording granted and Accessibility missing from a stubbed computer_permissions, and Open Settings opens the privacy pane", cfg: {}, body: `
    ${h.toChat}
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="computer"]')); __q('[data-tool="computer"]').click();
    const screen = await __until(() => __q('#computer-perms [data-perm="screen"]'));
    const states = [...document.querySelectorAll("#computer-perms [data-perm]")].map((r) => r.dataset.perm + ":" + r.dataset.granted).join();
    const buttons = document.querySelectorAll("#computer-perms .perm-open").length;
    __q('#computer-perms [data-perm="accessibility"] .perm-open').click(); await __until(() => __count("open_privacy_pane"));
    const pane = __calls.find((x) => x.cmd === "open_privacy_pane").args.pane;
    window.__perms = { screen: true, accessibility: true }; window.dispatchEvent(new Event("focus"));   // back from System Settings
    const after = await __until(() => __q('#computer-perms [data-perm="accessibility"][data-granted="true"]'));
    return { ok: !!screen && states === "screen:true,accessibility:false" && buttons === 1 && pane === "accessibility" && !!after,
             detail: JSON.stringify({ states, buttons, pane, after: !!after }) };` },
  { name: "Help → Check network lists each host with ok or the failure in three groups, and Copy puts their lines on the clipboard", cfg: { diag: h.DIAG }, body: `
    navigator.clipboard.writeText = async (t) => { window.__copied = t; };
    __q("#help-menu").click(); await __until(() => __q("#help-network")); __q("#help-network").click();
    await __until(() => document.querySelectorAll("#net-results .net-row").length === 4);
    const groups = [...document.querySelectorAll("#net-results [data-group]")].map((g) => g.dataset.group).join();
    const rows = [...document.querySelectorAll("#net-results .net-row")].map((r) => r.dataset.status + ":" + r.textContent);
    __q("#net-copy").click(); await __until(() => window.__copied);
    const lines = (window.__copied || "").split("\\n");
    return { ok: groups === "Models,GitHub,Connectors" && rows[1].startsWith("fail:") && rows[1].includes("TLS") && rows[0].startsWith("ok:")
               && lines.some((l) => l.includes("FAIL") && l.includes("api.openai.com")) && lines.some((l) => l.includes("WARN") && l.includes("github.com")) && __count("network_check") === 1,
             detail: JSON.stringify({ groups, rows, copied: window.__copied }) };` },
  { name: "low disk shows the banner with the largest worktrees and opens Worktrees settings; under 1 GB the start asks first", cfg: { trees: h.TREES, disk: { free: 3e9, total: 500e9, level: "low" } }, body: `
    ${h.startNew}
    const banner = await __until(() => [...document.querySelectorAll("[data-sonner-toast]")].find((e) => e.textContent.includes("pr-12")));
    const order = banner ? banner.textContent.indexOf("pr-12") < banner.textContent.indexOf("chat-x") : false;
    const started = !!c;
    [...banner.querySelectorAll("button")].find((b) => b.textContent.includes("Clean up")).click();
    const settings = await __until(() => __q("#wt-profiles"));
    window.__disk = { free: 5e8, total: 500e9, level: "critical" }; __calls.length = 0;
    practorum.setRepo("/demo"); __q("#new").click(); await __until(() => __q("#brief")); __set(__q("#brief"), "y"); await __sleep(20); __q("#start").click();
    const asked = await __until(() => __q("#low-disk-ask"));
    [...__q("#low-disk-ask").querySelectorAll("button")].find((b) => b.textContent === "Cancel").click(); await __sleep(200);
    const none = !__calls.some((x) => x.cmd === "start_run");
    return { ok: !!banner && order && started && !!settings && !!asked && none, detail: JSON.stringify({ banner: !!banner, order, started, settings: !!settings, asked: !!asked, none }) };` },
  { name: "on a folder's first run, an almost full disk is asked about once, not again after the trust step", cfg: { askTrust: "/demo", disk: { free: 5e8, total: 500e9, level: "critical" } }, body: `
    practorum.setRepo("/demo"); __q("#new").click(); await __until(() => __q("#brief")); __set(__q("#brief"), "y"); await __sleep(20); __q("#start").click();
    await __until(() => __q("#low-disk-ask"));
    [...__q("#low-disk-ask").querySelectorAll("button")].find((b) => b.textContent === "Start anyway").click();
    const started = await __until(() => __count("start_run") === 2 && !__q("#modal"));
    return { ok: started && __count("disk_space") === 1 && !__q("#low-disk-ask"), detail: JSON.stringify({ starts: __count("start_run"), disk: __count("disk_space"), asked: !!__q("#low-disk-ask") }) };` },
  { name: "the sidebar names only the next setup step on every page, and opens the whole list on top of the Inbox", cfg: { setup: h.SETUP }, body: `
    ${noConnectors}
    const next = await __until(() => __q("nav #setup-next")), says = next.textContent, list = !!__q("#setup-checklist");
    __q('.mtab[data-mode="chat"]').click(); await __until(() => __q("#chat-input") || __q("#chatlist"));
    const onChats = !!__q("nav #setup-next"); __q("#setup-next").click();
    const inInbox = !!(await __until(() => __q("#setup-checklist .setup-item") && __q("#inbox"))), twice = !!__q("#setup-next");
    return { ok: says.includes("Set up Claude Code") && says.includes("left") && !list && onChats && inInbox && !twice, detail: JSON.stringify({ says, list, onChats, inInbox, twice }) };` },
  { name: "setup counts the steps left (the two agent CLIs count as one), offers connector picks, and ticks Add a connector after one is saved", cfg: { setup: h.SETUP }, body: `
    ${noConnectors}
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q("#setup-checklist .setup-item")); __q("#setup-recheck").click();
    await __until(() => __q('.setup-item[data-item="connectors"]') && !__q('.setup-item[data-item="connectors"][data-done]'));
    const count = __q("#setup-count").textContent;
    __q('.setup-item[data-item="connectors"] .setup-fix').click(); await __until(() => __q(".setup-pick"));
    const picks = [...document.querySelectorAll(".setup-pick")].map((b) => b.dataset.id);
    __q('.setup-pick[data-id="github"]').click(); await __until(() => __q("#conn-name") && __q("#conn-name").value === "github");
    __q("#conn-add").click(); await __until(() => window.__savedConn); await __sleep(100);
    __q('.mtab[data-mode="inbox"]').click(); const ticked = await __until(() => __q('.setup-item[data-item="connectors"][data-done]'));
    return { ok: count === "3 steps left" && picks.length >= 3 && picks.length <= 6 && picks.includes("github") && !!ticked,
             detail: JSON.stringify({ count, picks, ticked: !!ticked }) };` },
  { name: "a project's own readiness criteria are added and deleted on the readiness page", cfg: { projects: h.PROJECTS, settings: { project: "web" },
      criteria: [{ name: "lists files", category: "Build", level: 2, kind: "command", value: "ls" }] }, body: `
    ${openReady(REPORT)}
    const row0 = await __until(() => __q("#ready-own .own-crit"));
    __set(__q("#own-name"), "has CODEOWNERS"); __set(__q("#own-value"), "CODEOWNERS"); __set(__q("#own-category"), "Ownership");
    __q("#own-add").click(); await __until(() => __count("set_readiness_criteria") === 1);
    const added = __calls.filter((x) => x.cmd === "set_readiness_criteria").pop().args;
    await __until(() => document.querySelectorAll("#ready-own .own-crit").length === 2);
    document.querySelector("#ready-own .own-crit .own-delete").click(); await __until(() => __q("#own-delete-confirm-yes")); __q("#own-delete-confirm-yes").click();
    await __until(() => __count("set_readiness_criteria") === 2);
    const left = __calls.filter((x) => x.cmd === "set_readiness_criteria").pop().args.criteria;
    return { ok: !!row0 && added.repo === "/web" && added.criteria.length === 2 && added.criteria[1].kind === "file" && added.criteria[1].value === "CODEOWNERS"
               && added.criteria[1].category === "Ownership" && left.length === 1 && left[0].name === "has CODEOWNERS",
             detail: JSON.stringify({ added, left }) };` },
  { name: "a readiness report dated 31 days ago shows Stale; one from today does not", cfg: { projects: h.PROJECTS, settings: { project: "web" } }, body: `
    ${openReady(REPORT, 31)}
    const stale = !!__q("#ready-stale") && __q("#ready-stale").textContent.includes("Stale");
    window.__ready.at = Math.floor(Date.now() / 1000);
    __q('.mtab[data-mode="chat"]').click(); await __until(() => !__q("#readiness-view"));
    __q("#repo").click(); await __until(() => __q("#project-readiness")); __q("#project-readiness").click();
    await __until(() => __q("#ready-status")); await __sleep(50);
    __q("#ready-print").click(); await __until(() => __count("print_page"));
    return { ok: stale && !__q("#ready-stale") && __count("print_page") === 1, detail: JSON.stringify({ stale, now: !!__q("#ready-stale") }) };` },
  { name: "the readiness page shows Level 2 of 5 and Export Markdown writes a file listing each failed criterion", cfg: { projects: h.PROJECTS, settings: { project: "web" } }, body: `
    ${openReady(REPORT)}
    const level = __q("#ready-level").textContent, bars = [...document.querySelectorAll("#ready-categories [data-category]")].map((e) => e.dataset.category);
    __q("#ready-export-md").click(); const md = await __until(() => ${saved(".md")});
    __q("#ready-export-html").click(); const html = await __until(() => ${saved(".html")});
    return { ok: level.includes("Level 2 of 5") && bars.join() === "Gate,Docs,Testing" && md.includes("test command") && md.includes("CI workflow")
               && md.includes("abc1234") && md.includes("main") && html.includes("no test &lt;b&gt;command&lt;/b&gt;") && !html.includes("<b>command"),
             detail: JSON.stringify({ level, bars, md, html: html.slice(0, 400) }) };` },
  { name: "Fix on the readiness page starts a chat in the repo whose first message names each failed check", cfg: { projects: h.PROJECTS, settings: { project: "web" } }, body: `
    ${openReady(REPORT)}
    __q("#ready-fix").click(); await __until(() => __calls.some((x) => x.cmd === "send_chat"));
    const made = __calls.find((x) => x.cmd === "new_chat").args, sent = __calls.find((x) => x.cmd === "send_chat").args;
    const chat = await __until(() => __q("#chat-input"));
    return { ok: made.cwd === "/web" && sent.message.includes("test command") && sent.message.includes("CI workflow") && !sent.message.includes("agent docs") && !!chat,
             detail: JSON.stringify({ made, sent }) };` },
];
