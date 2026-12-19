// Wave 2 (palette) checks: the default export gets the helpers of ui-check.mjs (h.toChat, h.say, h.PICK …) and returns
// this part's checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
// search_sessions: like search_chats, plus cfg.runHits after the chats, in pages of cfg.searchPage (the cursor is an index)
export const stub = `
    case "search_sessions": { const q = args.query.toLowerCase(), from = Number(args.before || 0), page = cfg.searchPage ?? 50;
      const all = Object.keys(chats).filter((id) => chats[id].title.toLowerCase().includes(q) || chats[id].messages.some((m) => (m.text || "").toLowerCase().includes(q)))
        .map((id) => ({ kind: "chat", id, title: chats[id].title, snippet: "…" + q + "…" })).concat(cfg.runHits || []);
      const more = from + page < all.length; return { hits: all.slice(from, from + page), more, before: more ? String(from + page) : null }; }`;

// the palette open, with a key sent to its input (shift for ⇧Tab) and the selected tab
const PAL = `const inp = () => __q("[cmdk-input]"), tabOf = () => __q('#pal-tabs [aria-selected="true"]')?.dataset.palTab;
  const press = (key, shift) => inp().dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey: !!shift, bubbles: true, cancelable: true }));
  const items = () => [...document.querySelectorAll("[cmdk-list] [cmdk-item]")];
  await practorum.openPalette(); await __until(() => inp());`;

// two saved projects; /web has a run of its own (the fake list_runs answers the same for every repo)
const PROJECTS2 = [{ name: "demo", repo: "/demo", defaults: {} }, { name: "web", repo: "/web", defaults: {} }];
const WEB_RUNS = `const core = __TAURI__.core, real = core.invoke;
  core.invoke = (cmd, args) => cmd === "list_runs" && args.repo === "/web"
    ? (__calls.push({ cmd, args }), Promise.resolve([{ space: "/web/.practorum/run-webfix", status: "done", features: 1, modified: 5 }])) : real(cmd, args);`;
const WS1 = [{ id: "e1", name: "Ship docs", goal: "g", repo: "/demo", engine: "claude-code", chat: "c1", approve_plan: true, max_parallel: 2, max_per_day: 6, created: 1 }];

export default (h) => [
  { name: "in the palette, Tab moves to Chats, then Runs, each with its own kind only; Commands lists Wiki and Readiness", cfg: {}, body: `
    practorum.setRepo("/demo"); ${PAL}
    const first = tabOf(); press("Tab"); await __until(() => tabOf() === "chats" && __q('[data-session="chat:c2"]'));
    const only = (k) => items().length > 0 && items().every((x) => x.dataset.session?.startsWith(k + ":")), chatsOnly = only("chat");
    press("Tab"); await __until(() => tabOf() === "runs" && __q('[data-session="run:/demo/.practorum/run-a"]')); const sessionsOnly = chatsOnly && only("run");
    press("Tab"); press("Tab"); await __until(() => tabOf() === "commands" && __q('[data-page="wiki"]'));
    const pages = items().map((x) => x.dataset.page).filter(Boolean);
    __set(inp(), "wki"); await __until(() => items()[0]?.dataset.page === "wiki");
    const fuzzy = items()[0]?.dataset.page;
    press("Tab", true); await __until(() => tabOf() === "tracks"); const back = tabOf();
    __set(inp(), ""); __q('#pal-tabs [data-pal-tab="commands"]').click(); await __until(() => tabOf() === "commands");
    __q('[data-page="stats"]').click(); const stats = await __until(() => __q("#stats-days") || !inp());
    return { ok: first === "all" && sessionsOnly && pages.includes("wiki") && pages.includes("readiness") && pages.includes("reviews")
               && fuzzy === "wiki" && back === "tracks" && !inp(),
             detail: JSON.stringify({ first, sessionsOnly, pages, fuzzy, back, open: !!inp() }) };` },
  { name: "the palette finds a run of another project and opening it switches project", cfg: { projects: PROJECTS2, tracks: WS1 }, body: `
    ${WEB_RUNS} practorum.setRepo("/demo"); ${PAL}
    __set(inp(), "webfix"); const hit = await __until(() => __q('[data-session="run:/web/.practorum/run-webfix"]'));
    const named = !!hit && hit.textContent.includes("web");
    __set(inp(), ""); const kinds = (k) => (__q('#pal-tabs [data-pal-tab="' + ({ ws: "tracks", chat: "chats", run: "runs" })[k] + '"]').click(), __until(() => items().length && items().every((x) => x.dataset.session?.startsWith(k + ":"))));
    const ws = await kinds("ws"), chats = await kinds("chat"), runs = await kinds("run");
    const both = items().map((x) => x.dataset.session).filter((x) => x.includes("run-webfix") || x.includes("run-a")).length;
    __q('[data-session="run:/web/.practorum/run-webfix"]').click();
    await __until(() => __calls.some((x) => x.cmd === "read_run" && x.args.space === "/web/.practorum/run-webfix"));
    const project = JSON.parse(localStorage.getItem("practorum.settings") || "{}").project, closed = await __until(() => !inp());
    return { ok: named && ws && chats && runs && both === 2 && project === "web" && closed,
             detail: JSON.stringify({ named, ws, chats, runs, both, project, closed }) };` },
  { name: "pasting https://github.com/o/r/pull/7 in ⌘K offers Open PR and opens Reviews on #7; typing \"sound\" lists the notification sound field",
    cfg: { ...h.REVIEW_CFG, projects: [{ name: "demo", repo: "/demo", defaults: {} }] }, body: `
    ${PAL}
    __set(inp(), "https://github.com/o/demo/pull/7"); const offer = await __until(() => __q("[data-open-pr]"));
    const label = offer && offer.textContent, firstIsPr = items()[0] === offer;
    offer.click(); const reviews = await __until(() => __q("#reviews") && __calls.some((x) => x.cmd === "pr_view" && x.args.number === 7));
    const link = __calls.find((x) => x.cmd === "pr_from_link");
    await __until(() => !inp()); await practorum.openPalette(); await __until(() => inp());
    __set(inp(), "sound"); const field = await __until(() => __q('[data-setting-field="Play a sound"]'));
    const fields = document.querySelectorAll("[data-setting-field]").length;
    __set(inp(), "e"); await __until(() => document.querySelectorAll("[data-setting-field]").length);
    const capped = document.querySelectorAll("[data-setting-field]").length;
    __set(inp(), "sound"); await __until(() => __q('[data-setting-field="Play a sound"]'));
    __q('[data-setting-field="Play a sound"]').click();
    const shown = await __until(() => __q("#notify-kinds") && __q("[data-found]") && __q("[data-found]").textContent.includes("Play a sound"));
    return { ok: !!offer && label.includes("#7") && firstIsPr && reviews && link && link.args.repo === "/demo" && !!field && fields >= 1 && capped <= 8 && capped > 0 && shown,
             detail: JSON.stringify({ offer: !!offer, label, firstIsPr, reviews, link: link && link.args, field: !!field, fields, capped, shown }) };` },
  { name: "after opening chat two, the empty palette lists it under Recent sessions; the palette keeps 8 recent commands",
    cfg: { storage: { "practorum.recentCommands": JSON.stringify(["inbox", "runs", "chat", "tracks", "sessions", "reviews", "automations", "stats", "wiki"]) } }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __until(() => document.querySelectorAll("#chatlist .run").length > 1);
    [...document.querySelectorAll("#chatlist .run")].find((x) => x.textContent.includes("chat two")).click();
    await __until(() => __calls.some((x) => x.cmd === "read_chat" && x.args.id === "c2"));
    ${PAL}
    const recent = await __until(() => __q('#pal-recent-sessions [data-recent-session="chat:c2"]'));
    const title = recent && recent.textContent, shown = document.querySelectorAll("#pal-recent [data-cmd]").length;
    __set(inp(), "chat two"); await __until(() => !__q("#pal-recent-sessions")); const hiddenOnQuery = !__q("#pal-recent-sessions");
    __set(inp(), ""); await __until(() => __q("#pal-recent-sessions")); __q('[data-cmd="theme-dark"]').click();
    const kept = JSON.parse(localStorage.getItem("practorum.recentCommands")), sessions = JSON.parse(localStorage.getItem("practorum.recentSessions") || "[]");
    return { ok: !!recent && title.includes("chat two") && shown === 8 && hiddenOnQuery && kept.length === 8 && kept[0] === "theme-dark" && sessions[0] === "chat:c2",
             detail: JSON.stringify({ recent: !!recent, title, shown, hiddenOnQuery, kept, sessions }) };` },
  { name: "the palette says when search stopped at its cap and Search older goes on", cfg: { searchPage: 1 }, body: `
    ${PAL} __q('#pal-tabs [data-pal-tab="chats"]').click(); __set(inp(), "chat");
    const note = await __until(() => __q("#pal-incomplete")), older = __q("[data-search-older]"), label = older && older.textContent;
    const one = document.querySelectorAll("#pal-messages [data-chat]").length;
    older.click(); await __until(() => document.querySelectorAll("#pal-messages [data-chat]").length === 2);
    const call = __calls.filter((x) => x.cmd === "search_sessions").pop(), open = !!inp(), done = !__q("[data-search-older]") && !__q("#pal-incomplete");
    __cfg.searchPage = 0; __set(inp(), "chat t"); const all = await __until(() => __q("[data-search-older]") && __q("[data-search-older]").textContent.includes("all history"));
    return { ok: !!note && label.includes("Search older") && one === 1 && call.args.before === "1" && open && done && all,
             detail: JSON.stringify({ note: !!note, label, one, call: call && call.args, open, done, all }) };` },
  { name: "the palette finds text in runs (brief, plan, log) and chats together, and a run hit opens that run in its project",
    cfg: { projects: PROJECTS2, runHits: [{ kind: "run", id: "/web/.practorum/run-webfix", title: "run-webfix", project: "web", where: "brief", snippet: "Add a second CSV export" }] }, body: `
    ${WEB_RUNS} ${PAL} __set(inp(), "second");
    const run = await __until(() => __q('#pal-messages [data-run-hit="/web/.practorum/run-webfix"]')), chat = __q('#pal-messages [data-chat="c2"]');
    const text = run && run.textContent;
    run.click(); await __until(() => __calls.some((x) => x.cmd === "read_run" && x.args.space === "/web/.practorum/run-webfix"));
    const project = JSON.parse(localStorage.getItem("practorum.settings") || "{}").project;
    return { ok: !!run && !!chat && text.includes("run-webfix") && text.includes("web") && text.includes("CSV export") && project === "web",
             detail: JSON.stringify({ run: !!run, chat: !!chat, text, project }) };` },
  { name: "settings search forgives a typo and ranks: 'notifcation' and 'sandbx' each list the right setting first", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("#settings-search"));
    const first = async (q) => { __set(__q("#settings-search"), q); await __until(() => __q(".settings-hit") || __q("#settings-results")); return (__q(".settings-hit") || {}).textContent || ""; };
    const notif = await first("notifcation"), sandbox = await first("sandbx"), exact = await first("sound"), word = await first("theme");
    return { ok: notif.startsWith("Notify me when") && sandbox.startsWith("Sandbox the build agent") && exact.startsWith("Play a sound") && word.startsWith("Theme"),
             detail: JSON.stringify({ notif, sandbox, exact, word }) };` },
  { name: "settings search finds the settings wave 2 added: volume, automatic updates, the theme file", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("#settings-search"));
    const first = async (q) => { __set(__q("#settings-search"), q); await __until(() => __q(".settings-hit")); return (__q(".settings-hit") || {}).textContent || ""; };
    const vol = await first("volume"), up = await first("automatically"), theme = await first("theme json");
    return { ok: vol.startsWith("Volume") && up.startsWith("Updates") && theme.startsWith("Theme file"), detail: JSON.stringify({ vol, up, theme }) };` },
];
