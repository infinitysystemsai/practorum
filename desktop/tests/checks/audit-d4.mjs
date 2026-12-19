// audit-d4 checks (the 2026-12-14 audit's UI-14, UI-34 and UI-35): the default export gets the helpers of
// ui-check.mjs and returns its checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
export const stub = `case "track_artifacts": return __cfg.wsArtifacts || [];
    case "cancel_agent_call": return null;`;

// a long build of f1: its worker's messages, for the feature sheet
const STEPS = Array.from({ length: 2000 }, (_, i) => ({ ts: "2026-01-01T00:00:02Z", event: "agent_message", feature: "f1", text: "step " + i }));
// the log box: its drawn lines, whether it is at its end, its last line
// console errors from here on, and whether a drawn row (\`sel\`) shows in the scrolling box \`sc\` wherever \`list\` does
const WATCH = `const errs = []; { const ce = console.error; console.error = (...a) => { errs.push(a.map(String).join(" ").slice(0, 120)); ce(...a); }; }
  const shows = (sc, list, sel) => { const v = sc.getBoundingClientRect(), l = list.getBoundingClientRect(), on = (b) => b.bottom > v.top + 1 && b.top < v.bottom - 1;
    return !on(l) || [...list.querySelectorAll(sel)].some((e) => on(e.getBoundingClientRect())); };`;
// a feature transcript whose log boxes and worker rows take turns: a \`subagent\` line every 7th record
const MIXED = Array.from({ length: 400 }, (_, i) => i % 7 === 6 ? { ts: "2026-01-01T00:00:02Z", event: "subagent", feature: "f1", text: "sub " + i }
  : { ts: "2026-01-01T00:00:02Z", event: "agent_message", feature: "f1", text: "step " + i + " " + "word ".repeat((i * 13) % 50) });
const LOG = `const term = __q("#term"), rows = () => term.querySelectorAll(".ln").length, total = () => Number(__q('[data-tab="log"] span').textContent);
  const tail = () => term.scrollHeight - term.scrollTop - term.clientHeight < 8, last = () => ([...term.querySelectorAll(".ln")].pop() || {}).textContent || "";`;

export default (h) => [
  { name: "UI-14: a long run log draws only the lines in view, opens at its end and follows it as it grows; a scroll draws the lines there", cfg: { logLines: 5000, logGrow: true }, body: `
    ${h.runA} ${h.logTab} ${LOG} await __until(() => rows() > 0);
    const opened = { rows: rows(), tail: tail(), last: last(), total: total() };
    const was = last(); await __until(() => last() !== was, 4000);
    const grown = { rows: rows(), tail: tail(), last: last(), total: total() };
    const ends = (s) => s.last.endsWith("line " + (s.total - 2));   // plan_start, then line 0 … line n-1
    __scrollTo(term, 0); const top = await __until(() => term.textContent.includes("line 0") && rows() < 80);
    __scrollTo(term, term.scrollHeight / 2); const mid = await __until(() => /line 2[45]\\d\\d/.test(term.textContent) && !term.textContent.includes("line 0"));
    return { ok: opened.rows < 80 && opened.tail && ends(opened) && grown.rows < 80 && grown.tail && ends(grown) && grown.total > opened.total && top && mid,
             detail: JSON.stringify({ opened, grown, top, mid, midRows: rows() }) };` },

  { name: "UI-14: a long log kept mounted behind another tab comes back at its end; find on the page draws every line while it is open", cfg: { logLines: 3000, logGrow: true }, body: `
    ${h.runA} ${h.logTab} ${LOG} await __until(() => rows() > 0);
    __q('[data-tab="changes"]').click(); await __sleep(1400); __q('[data-tab="log"]').click(); await __sleep(150);
    const back = tail() && last().endsWith("line " + (total() - 2)) && rows() < 80;
    __key(document.body, "f", true); const all = await __until(() => rows() === total());
    const input = await __until(() => __q('#find-bar input')); __set(input, "line 1234"); const found = await __until(() => __q("#find-count").textContent === "1 of 1");
    __key(input, "Escape"); const bounded = await __until(() => rows() < 80);
    return { ok: back && all && !!found && bounded, detail: JSON.stringify({ back, all, found: !!found, bounded, rows: rows(), total: total() }) };` },

  { name: "UI-14: a long feature transcript draws only the rows in view of its sheet, and the rest as the sheet scrolls", cfg: { logTail: STEPS }, body: `
    ${h.runA} __q("#board .feat").click(); const tr = await __until(() => __q("#feature-transcript [data-wi]") && __q("#feature-transcript"));
    const drawn = () => tr.querySelectorAll("[data-wi]").length, first = tr.textContent.includes("step 0") && !tr.textContent.includes("step 1999");
    const n = drawn(), sc = tr.closest(".overflow-y-auto");
    // WebKit scrolls to the sheet's first focused button a frame later, undoing a jump made before it
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    sc.scrollTop = sc.scrollHeight; sc.dispatchEvent(new Event("scroll"));
    const end = await __until(() => tr.textContent.includes("step 1999") && !tr.textContent.includes("step 0 "));
    return { ok: n > 0 && n < 100 && first && end && drawn() < 100, detail: JSON.stringify({ n, first, end, after: drawn() }) };` },

  { name: "UI-14: a feature transcript of log boxes and builder rows scrolled 37px at a time draws rows in view at every step and never loops", cfg: { logTail: MIXED }, body: `
    ${WATCH} ${h.runA} __q("#board .feat").click(); const tr = await __until(() => __q("#feature-transcript [data-wi]") && __q("#feature-transcript"));
    const sc = tr.closest(".overflow-y-auto"); let alive = true, blank = -1;
    for (let y = 0; y < sc.scrollHeight; y += 37) {
      sc.scrollTop = y; await __sleep(30);
      if (!__q("#feature-transcript")) { alive = false; break; }
      if (blank < 0 && !shows(sc, tr, "[data-wi]")) blank = y;
    }
    return { ok: alive && blank < 0 && !errs.length && sc.scrollTop > 20000, detail: JSON.stringify({ alive, blank, errs: errs.slice(0, 1), y: sc.scrollTop, h: sc.scrollHeight }) };` },

  { name: "UI-14: a run log scrolled 3px at a time past its New divider draws lines in view at every step and never loops", cfg: { logLines: 400, runReadAt: 200, runStatus: "done" }, body: `
    ${WATCH} ${h.runA} ${h.logTab} ${LOG} await __until(() => rows() > 0); __scrollTo(term, 200 * 20); const div = await __until(() => term.querySelector(".new-divider"));
    const at = div.getBoundingClientRect().top - term.getBoundingClientRect().top + term.scrollTop;
    let alive = true, blank = -1;
    for (let y = at - 600; y < at + 400; y += 3) {
      term.scrollTop = y; await __sleep(30);
      if (!__q("#term")) { alive = false; break; }
      if (blank < 0 && !shows(term, term, ".ln")) blank = y;
    }
    return { ok: alive && blank < 0 && !errs.length && term.scrollTop > at, detail: JSON.stringify({ alive, blank, errs: errs.slice(0, 1), y: term.scrollTop, h: term.scrollHeight }) };` },

  { name: "UI-14: a feature transcript that opens empty draws its rows once the feature's records come", cfg: { logTail: [] }, body: `
    ${h.runA} __q("#board .feat").click(); const empty = await __until(() => __q('[role="dialog"]') && __q('[role="dialog"]').textContent.includes("Nothing yet"));
    __cfg.logTail = [{ ts: "2026-01-01T00:00:02Z", event: "agent_message", feature: "f1", text: "first step" }];
    const drawn = await __until(() => __q("#feature-transcript [data-wi]") && __q("#feature-transcript").textContent.includes("first step"), 6000);
    return { ok: !!empty && !!drawn, detail: JSON.stringify({ empty: !!empty, drawn: !!drawn, text: (__q("#feature-transcript") || {}).textContent }) };` },

  { name: "UI-14: a line selected in a growing run log keeps its row and the selection while the log follows its end", cfg: { logLines: 200 }, body: `
    ${h.runA} ${h.logTab} ${LOG} await __until(() => rows() > 0 && tail());
    const line = [...term.querySelectorAll(".ln")].at(-3), text = line.textContent, range = document.createRange(); range.selectNodeContents(line);
    getSelection().removeAllRanges(); getSelection().addRange(range); await __sleep(100);
    const was = total(); __cfg.logLines = 260; const grown = await __until(() => total() >= was + 60, 6000); await __sleep(300);
    const kept = line.isConnected && getSelection().toString().includes(text.slice(8));
    getSelection().removeAllRanges();
    return { ok: !!grown && kept, detail: JSON.stringify({ grown: !!grown, kept, connected: line.isConnected, sel: getSelection().toString().slice(0, 40), text, was, total: total() }) };` },

  { name: "UI-34: the track Files tab lists what the core gives for each run and chat, with the item's title, and reads no run or chat log", cfg: { ...h.WS_CFG,
      wsArtifacts: [{ work: "/demo/.practorum/run-a", files: [{ path: "/demo/src/a.ts", rel: "src/a.ts", action: "created", times: 1 }] },
                    { work: "c2", files: [{ path: "/demo/README.md", rel: "README.md", action: "edited", times: 2 }] }] }, body: `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('[data-tab="ws-files"]'));
    const reads = () => __calls.filter((x) => x.cmd === "read_run" || (x.cmd === "read_chat" && x.args.id === "c2")).length, before = reads();
    __q('[data-tab="ws-files"]').click(); await __until(() => document.querySelectorAll(".ws-file").length === 2);
    const rows = [...document.querySelectorAll(".ws-file")].map((x) => x.textContent), asked = __calls.find((x) => x.cmd === "track_artifacts");
    await __sleep(300); const after = reads() - before;
    return { ok: rows[0].includes("src/a.ts") && rows[0].includes("Add export") && rows[1].includes("README.md") && rows[1].includes("Why is CI red?") && !!asked && asked.args.ws === "w1" && after === 0,
             detail: JSON.stringify({ rows, asked: asked && asked.args, after }) };` },

  { name: "UI-35: closing Describe it while it drafts cancels that agent call in the core and drops its late draft; a draft that comes back sends no cancel", cfg: {}, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === "automation_agent" && !window.__fast) { window.__asked = a; await __sleep(800); } return orig(c, a); }; }
    practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q("#auto-describe"));
    __q("#auto-describe").click(); await __until(() => __q("#auto-describe-text"));
    __set(__q("#auto-describe-text"), "every weekday at 9 summarize the open PRs"); __q("#auto-describe-go").click();
    const call = (await __until(() => window.__asked)).call;
    [...__q("#auto-describe-dialog").querySelectorAll("button")].find((b) => b.textContent === "Cancel").click();
    const cancel = await __until(() => __calls.find((x) => x.cmd === "cancel_agent_call"));
    await __sleep(1200); const dropped = !(__q("#auto-name") && __q("#auto-name").value === "pr-digest");
    window.__fast = true; __q("#auto-describe").click(); await __until(() => __q("#auto-describe-text"));
    __set(__q("#auto-describe-text"), "every weekday at 9"); __q("#auto-describe-go").click();
    const drafted = await __until(() => __q("#auto-name") && __q("#auto-name").value === "pr-digest", 4000);
    const cancels = __count("cancel_agent_call");
    return { ok: !!call && /^[0-9a-f-]{36}$/.test(call) && !!cancel && cancel.args.call === call && dropped && drafted && cancels === 1,
             detail: JSON.stringify({ call, cancel: cancel && cancel.args, dropped, drafted, cancels }) };` },

  { name: "UI-35: closing Review and improve while it reviews cancels that agent call in the core; a review that came back sends no cancel", cfg: { autos: h.AUTOS }, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === "automation_agent" && !window.__fast) { window.__asked = a; await __sleep(800); } return orig(c, a); }; }
    ${h.toAutos} const improve = async () => { __q('.auto-row[data-name="nightly"] .auto-menu').click(); await __until(() => __q('[data-action="improve"]')); __q('[data-action="improve"]').click(); await __until(() => __q("#auto-improve")); };
    const close = async () => { [...__q("#auto-improve").querySelectorAll("button")].find((b) => b.textContent === "Cancel").click(); await __until(() => !__q("#auto-improve")); };
    await improve(); const call = (await __until(() => window.__asked)).call; await close();
    const cancel = await __until(() => __calls.find((x) => x.cmd === "cancel_agent_call"));
    window.__fast = true; await improve(); const shown = await __until(() => __q("#auto-improve .diff-file")); await close(); await __sleep(200);
    const cancels = __count("cancel_agent_call");
    return { ok: !!call && /^[0-9a-f-]{36}$/.test(call) && !!cancel && cancel.args.call === call && !!shown && cancels === 1,
             detail: JSON.stringify({ call, cancel: cancel && cancel.args, shown: !!shown, cancels }) };` },
  { name: "UI-34: the track Files tab asks again every few seconds while an item runs, and stops once the tab is left", cfg: { ...h.WS_CFG,
      wsArtifacts: [{ work: "/demo/.practorum/run-a", files: [{ path: "/demo/src/a.ts", rel: "src/a.ts", action: "created", times: 1 }] }] }, body: `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('[data-tab="ws-files"]'));
    __q('[data-tab="ws-files"]').click(); await __until(() => document.querySelectorAll(".ws-file").length === 1);
    __cfg.wsArtifacts = [{ work: "/demo/.practorum/run-a", files: [{ path: "/demo/src/b.ts", rel: "src/b.ts", action: "created", times: 1 }, { path: "/demo/src/a.ts", rel: "src/a.ts", action: "created", times: 1 }] }];
    const grew = await __until(() => document.querySelectorAll(".ws-file").length === 2, 7000);
    __q('[data-tab="ws-tasks"]').click(); await __sleep(100); const asked = __count("track_artifacts"); await __sleep(5500);
    return { ok: !!grew && __count("track_artifacts") === asked, detail: JSON.stringify({ grew: !!grew, asked, after: __count("track_artifacts") }) };` },
];
