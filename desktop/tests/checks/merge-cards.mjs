// Ask before a merge: the card in the run view and the Inbox, both answers, an answer that did not count, the keyboard,
// the notification and the settings. SHOTS=dir also leaves the pictures.
const RUN = "/demo/.practorum/run-a", C1 = "c1".repeat(20), C2 = "c2".repeat(20);
const merge = (feature, commit, more) => ({ feature, description: "Keep a user signed in for 30 days", risk: "high",
  reasons: ["changes files about sign-in: src/auth/session.py, src/auth/login.py", "deletes a test: tests/test_session.py"], files: 4, lines: 212,
  base: "b0".repeat(20), commit, warning: null, answered: null,
  checks: [{ id: "session-lasts", kind: "tests_pass", status: "pass" }, { id: "login-page", kind: "file_contains", status: "pass" }], ...more });
const low = (feature, commit) => merge(feature, commit, { description: "Show the last sign-in on the profile page", risk: "low", reasons: [], files: 1, lines: 1, checks: [] });
const FEATURES = [{ id: "session", description: "Keep a user signed in for 30 days", status: "merge_waiting", checks: merge("x", "y").checks },
  { id: "profile", description: "Show the last sign-in on the profile page", status: "merge_waiting", checks: [] }, { id: "export", description: "Export as CSV", status: "pending", checks: [] }];
const run = (merges, more) => ({ runStatus: "merge_waiting", features: FEATURES, runExtra: { title: "Stay signed in", merges }, ...more });
const card = (f) => `__q('#run .merge-card[data-feature="${f}"]')`;
const inboxItem = (f, commit, m) => ({ id: `merge:${RUN}:${f}:${commit.slice(0, 12)}`, kind: "merge", project: "demo", title: "Stay signed in", time: 1, seen: false, space: RUN, merge: m || merge(f, commit) });
const answers = `__calls.filter((x) => x.cmd === "answer_merge").map((x) => x.args)`;

// merge_default: the choice the core kept in its state folder. Like merges.rs: an answer stays until the engine takes it, and a run with an answer to each merge works on
export const stub = `
    case "merge_default": return cfg.mergeKept ?? null;
    case "answer_merge": {
      if (cfg.answerError) throw cfg.answerError;
      if (cfg.answerNext) { cfg.runExtra.merges = cfg.answerNext; return null; }   // the engine took it before the app looks again
      const m = (cfg.runExtra?.merges || []).find((x) => x.feature === args.feature);
      if (m) { m.answered = args.ok; if (cfg.runExtra.merges.every((x) => x.answered != null) && cfg.runStatus === "merge_waiting") cfg.runStatus = "running"; }
      cfg.inbox = (cfg.inbox || []).filter((i) => !(i.merge && i.merge.feature === args.feature));
      return null;
    }`;

export default ({ runA, axeScan, axeResult, startNew, DIFF, option, AUTOS, toAutos, toast, WS_CFG }) => [
  { name: "a merge that waits shows why, what is in it and its checks; Merge answers for the commit shown", cfg: run([merge("session", C1), low("profile", C2)]), body: `
    ${runA} const c = await __until(() => ${card("session")});
    const text = c.textContent, named = document.getElementById(c.getAttribute("aria-labelledby")).textContent;
    const reasons = [...c.querySelectorAll(".merge-reason")].map((x) => x.textContent.replace("•", "")), checks = [...c.querySelectorAll(".merge-checks .font-mono")].map((x) => x.textContent);
    const other = ${card("profile")}, calm = other.dataset.risk === "low" && other.textContent.includes("Low risk") && !other.querySelector(".merge-reason") && other.querySelector(".merge-size").textContent === "1 file, 1 changed line";
    const badge = __q("#run-badge").textContent, stations = __q('#stations .st[data-active]').textContent, controls = !!__q("#pause") && !!__q("#stop");
    c.querySelector(".merge-yes").click(); await __until(() => __q('.merge-answered[data-feature="session"]'));
    const said = __q('.merge-answered[data-feature="session"]').textContent;
    const sent = ${answers};
    return { ok: named === "Merge session?" && text.includes("High risk") && text.includes("Keep a user signed in for 30 days") && reasons.length === 2 && reasons[0] === "It changes files about sign-in: src/auth/session.py, src/auth/login.py"
               && !${card("session")} && checks.join() === "session-lasts,login-page" && calm && badge === "merge waits for you" && stations === "Merge" && controls
               && said.includes("You said yes to session") && !!${card("profile")} && JSON.stringify(sent) === JSON.stringify([{ space: "${RUN}", feature: "session", commit: "${C1}", ok: true, note: "" }]),
             detail: JSON.stringify({ named, reasons, checks, calm, badge, stations, controls, said, sent }) };` },

  { name: "Send back sends the note; Cancel sends nothing; the last answer lets the run work on", cfg: run([merge("session", C1)]), body: `
    ${runA} const c = await __until(() => ${card("session")});
    c.querySelector(".merge-back").click(); const box = await __until(() => c.querySelector(".merge-note")); const focused = document.activeElement === box, noYes = !c.querySelector(".merge-yes");
    c.querySelector(".merge-back-cancel").click(); await __until(() => document.activeElement === c.querySelector(".merge-back")); const back = document.activeElement === c.querySelector(".merge-back") && ${answers}.length === 0;
    c.querySelector(".merge-back").click(); __set(await __until(() => c.querySelector(".merge-note")), "Keep the old test"); await __sleep(30);
    c.querySelector(".merge-back-send").click(); await __until(() => __q(".merge-answered"));
    const said = __q(".merge-answered").textContent, sent = ${answers};
    await __until(() => __q("#run-badge").textContent === "running");
    __cfg.runExtra.merges = []; await __until(() => !__q(".merge-answered"), 6000);   // the engine took it
    return { ok: focused && noYes && back && said.includes("You sent session back") && sent.length === 1 && sent[0].ok === false && sent[0].note === "Keep the old test" && sent[0].commit === "${C1}"
               && __q("#run-badge").textContent === "running" && !__q(".merge-answered"), detail: JSON.stringify({ focused, noYes, back, said, sent }) };` },

  { name: "an answer that did not count brings the card back with the reason, and a refused one keeps the note", cfg: run([merge("session", C1)]), body: `
    ${runA} const c = await __until(() => ${card("session")}); c.querySelector(".merge-yes").click(); await __until(() => __q(".merge-answered"));
    const why = "an answer to the merge of session is ignored: it is behind a link";
    Object.assign(__cfg.runExtra.merges[0], { answered: null, warning: why }); __cfg.runStatus = "merge_waiting";
    const again = await __until(() => ${card("session")}?.querySelector(".merge-back:not(:disabled)") && ${card("session")}, 6000), alert = again.querySelector('[role="alert"]').textContent;
    __cfg.answerError = "session changed since you looked at it: look at the new version, then answer";
    again.querySelector(".merge-back").click(); __set(await __until(() => again.querySelector(".merge-note")), "smaller please"); await __sleep(30); again.querySelector(".merge-back-send").click();
    const told = await __until(() => ${toast("changed since you looked at it")});
    return { ok: alert === why && told && again.querySelector(".merge-note").value === "smaller please", detail: JSON.stringify({ alert, told }) };` },

  { name: "⌘↵ merges the only one in sight, not from a field or behind the open change, and a second press does not hit the next one", cfg: run([merge("session", C1)], { diff: DIFF }), body: `
    ${runA} const c = await __until(() => ${card("session")});
    __key(__q("#run-search"), "Enter", true); await __sleep(80); const fromField = ${answers}.length;
    c.querySelector(".merge-diff").click(); await __until(() => __q(".merge-sheet .diff-file"));
    const asked = __calls.filter((x) => x.cmd === "git_diff").pop().args;
    __key(document.body, "Enter", true); await __sleep(80); const behind = ${answers}.length;
    __key(document.activeElement, "Escape"); await __until(() => !__q(".merge-sheet")); document.activeElement.blur();
    __key(document.body, "Enter", true); __key(document.body, "Enter", true); await __until(() => __q(".merge-answered"));
    __cfg.runExtra.merges.push(${JSON.stringify(low("profile", C2))}); __cfg.runStatus = "merge_waiting"; await __until(() => ${card("profile")}, 6000);
    __key(document.body, "Enter", true); await __sleep(80); const sent = ${answers}.map((a) => a.feature).join();
    await __until(() => !${card("profile")}.querySelector(".merge-yes").disabled); __key(document.body, "Enter", true); await __until(() => !${card("profile")});
    return { ok: fromField === 0 && asked.cwd === "/demo" && asked.from === "${"b0".repeat(20)}" && asked.to === "${C1}" && behind === 0 && sent === "session" && ${answers}.map((a) => a.feature).join() === "session,profile",
             detail: JSON.stringify({ fromField, asked, behind, sent, all: ${answers}.map((a) => a.feature) }) };` },

  { name: "a second press does not hit the next merge, also when the engine takes the first answer at once", cfg: run([merge("session", C1)], { answerNext: [low("profile", C2)] }), body: `
    ${runA} const c = await __until(() => ${card("session")}); c.querySelector(".merge-yes").click();
    const next = await __until(() => ${card("profile")}), held = next.querySelector(".merge-yes").disabled; next.querySelector(".merge-yes").click(); await __sleep(50); const sent = ${answers}.map((a) => a.feature).join();
    const free = await __until(() => !next.querySelector(".merge-yes").disabled);
    return { ok: held && sent === "session" && !!free, detail: JSON.stringify({ held, sent }) };` },

  { name: "⌘↵ with two merges: the one that holds the focus, none without focus, none while a note is open", cfg: run([merge("session", C1), low("profile", C2)]), body: `
    ${runA} const c = await __until(() => ${card("profile")}); document.activeElement.blur();
    __key(document.body, "Enter", true); await __sleep(150); const none = ${answers}.length;
    ${card("session")}.querySelector(".merge-back").click(); await __until(() => __q(".merge-note"));
    c.querySelector(".merge-diff").focus(); __key(document.activeElement, "Enter", true); await __sleep(150); const noted = ${answers}.length;
    __q(".merge-back-cancel").click(); await __until(() => !__q(".merge-note")); await __sleep(50);
    c.querySelector(".merge-diff").focus(); __key(document.activeElement, "Enter", true); await __until(() => __q('.merge-answered[data-feature="profile"]'));
    const sent = ${answers}.map((a) => a.feature + a.ok).join();
    return { ok: none === 0 && noted === 0 && sent === "profiletrue", detail: JSON.stringify({ none, noted, sent }) };` },

  { name: "⌘↵ does nothing while the only merge is out of sight", cfg: run([merge("session", C1)], { height: 500 }), body: `
    ${runA} const c = await __until(() => ${card("session")}); document.activeElement.blur();
    let box = c.parentElement; while (box && !/auto|scroll/.test(getComputedStyle(box).overflowY)) box = box.parentElement;
    const pad = document.createElement("div"); pad.style.height = "2000px"; pad.style.flexShrink = "0"; c.parentElement.append(pad); box.scrollTop = 1500; await __sleep(150);
    const away = c.getBoundingClientRect().bottom < 0; __key(document.body, "Enter", true); await __sleep(150); const none = ${answers}.length;
    box.scrollTop = 0; await __sleep(150); __key(document.body, "Enter", true); await __until(() => __q(".merge-answered"));
    return { ok: away && none === 0 && ${answers}.length === 1, detail: JSON.stringify({ away, none }) };` },

  { name: "the card follows the run: a new commit asks anew with its reason, a paused run says when the answer counts, a run that ended has none", cfg: run([merge("session", C1)]), body: `
    ${runA} await __until(() => ${card("session")});
    Object.assign(__cfg.runExtra.merges[0], { commit: "${C2}", warning: "main moved and the code to merge for session is no longer what you said yes to: it asks again" });
    await __until(() => ${card("session")}.querySelector(".merge-warning"), 6000); await __until(() => !${card("session")}.querySelector(".merge-yes").disabled);
    __cfg.runStatus = "paused"; await __until(() => __q("#unpause"), 6000);
    ${card("session")}.querySelector(".merge-yes").click(); const said = (await __until(() => __q(".merge-answered"))).textContent, commit = ${answers}[0].commit;
    __cfg.runStatus = "failed"; __cfg.runExtra.merges = []; await __until(() => __q("#run-error"), 6000);
    return { ok: commit === "${C2}" && said.includes("once the run goes on") && !__q(".merge-answered") && !__q(".merge-card"), detail: JSON.stringify({ commit, said }) };` },

  { name: "the Inbox shows the merge with the same card, its own type, and drops it once answered", cfg: { inbox: [inboxItem("session", C1), inboxItem("profile", C2, low("profile", C2)),
      { id: "plan:/demo/.practorum/run-p", kind: "plan", project: "demo", title: "run-p", time: 1, seen: false, space: "/demo/.practorum/run-p" }] }, body: `
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item .merge-card"));
    __q('.inbox-chip[data-type="merge"]').click(); await __until(() => document.querySelectorAll(".inbox-item").length === 2);
    const first = __q('.inbox-item[data-kind="merge"]'), head = first.textContent.includes("Merge waiting for your yes") && first.textContent.includes("Stay signed in");
    first.querySelector(".merge-back").click(); const box = await __until(() => first.querySelector(".merge-note")); __set(box, "e");
    for (const k of ["e", "j", "u"]) __key(box, k); await __sleep(80); const typed = __count("mark_inbox") === 0 && document.activeElement === box;   // letters in the note are no inbox keys
    first.querySelector(".merge-back-send").click(); await __until(() => document.querySelectorAll(".inbox-item").length === 1);
    const next = __q(".inbox-item .merge-yes"), held = next.disabled; next.click(); await __sleep(50); const guarded = ${answers}.length === 1;
    await __until(() => !__q(".inbox-item .merge-yes").disabled); __q(".inbox-item .merge-yes").click(); await __until(() => !__q(".inbox-item"));
    const sent = ${answers};
    return { ok: head && typed && held && guarded && sent.length === 2 && sent[0].space === "${RUN}" && sent[0].feature === "session" && sent[0].ok === false && sent[0].note === "e" && sent[1].feature === "profile" && sent[1].ok === true && sent[1].commit === "${C2}",
             detail: JSON.stringify({ head, typed, held, guarded, sent }) };` },

  { name: "each merge that starts to wait sends one notification, also while another one waits already", cfg: run([merge("session", C1)]), body: `
    ${runA} await __sleep(300); const before = __notes.length; const tick = async () => { __on["runs-changed"]({ payload: "/demo" }); await __sleep(250); };
    await tick(); __cfg.runExtra.merges.push(${JSON.stringify(low("profile", C2))}); await tick(); await tick(); await __until(() => __notes.length > before, 5000); await __sleep(1300);
    const got = __notes.slice(before), extra = __noteExtras[__noteExtras.length - 1];
    return { ok: before === 0 && got.length === 1 && got[0].startsWith("A merge waits for your yes: ") && got[0].includes("profile") && extra && extra.space === "${RUN}", detail: JSON.stringify({ before, got, extra }) };` },

  { name: "Settings has Ask me before a merge (off at first), says what each choice does, and a new run starts with it", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); const seg = await __until(() => __q("#set-merge-approval"));
    const row = () => __q("#set-merge-approval").closest(".border-b").textContent, pressed = () => __q('#set-merge-approval [aria-pressed="true"]').dataset.value;
    const first = pressed(), off = row().includes("merged at once"); seg.querySelector('[data-value="high"]').click(); await __sleep(80); const high = row().includes("deletes a test"); seg.querySelector('[data-value="always"]').click(); await __sleep(80);
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).mergeApproval, always = row().includes("Every change waits for your yes");
    __q('[data-tab="notifications"]').click(); const note = !!(await __until(() => __q("#notify-merge"))); __q('[data-tab="inbox"]').click(); const kind = !!(await __until(() => __q("#inbox-kind-merge")));
    __q('.mtab[data-mode="runs"]').click(); practorum.setRepo("/demo"); __q("#new").click(); const pick = await __until(() => __q("#run-merge-ask")), start = pick.textContent, why = __q("#run-merge-ask-why").textContent;
    pick.click(); ${option("Risky changes")} __set(__q("#brief"), "x"); await __sleep(20); __q("#start").click(); await __until(() => __count("start_run"));
    const sent = __calls.find((x) => x.cmd === "start_run").args.options.mergeApproval;
    return { ok: first === "off" && off && high && always && saved === "always" && note && kind && start.startsWith("Always") && why.startsWith("Every change") && sent === "high", detail: JSON.stringify({ first, off, high, always, saved, note, kind, start, why, sent }) };` },

  { name: "a run started with nothing set says nothing about a merge, a picked Off over the project's Always is said, and a project keeps its own choice", cfg: {
      projects: [{ name: "demo", repo: "/demo", defaults: {} }, { name: "strict", repo: "/strict", defaults: { mergeApproval: "always" } }] }, body: `
    const start = async (repo, pick) => { practorum.setRepo(repo); __q("#new").click(); const box = await __until(() => __q("#run-merge-ask")), first = box.textContent.replace(/[^A-Za-z ]/g, "");
      if (pick) { box.click(); (await __until(() => [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.startsWith(pick)))).click(); await __sleep(80); }
      __set(__q("#brief"), "x"); await __sleep(20); const n = __count("start_run"); __q("#start").click(); await __until(() => __count("start_run") > n && !__q("#run-merge-ask"));
      return first + ":" + __calls.filter((x) => x.cmd === "start_run").pop().args.options.mergeApproval; };
    const sent = [await start("/demo"), await start("/demo", "Off"), await start("/demo", "Always"), await start("/strict"), await start("/strict", "Off"), await start("/strict/web", "Off")].join();
    practorum.setRepo("/demo"); __q("#new").click(); (await __until(() => __q("#run-merge-ask"))).click(); ${option("Always")} __q("#save-defaults").click(); await __until(() => __count("save_project"));
    const kept = __calls.find((x) => x.cmd === "save_project").args.project.defaults.mergeApproval;
    return { ok: sent === "Off:undefined,Off:undefined,Off:always,Always:always,Always:off,Always:off" && kept === "always", detail: JSON.stringify({ sent, kept }) };` },

  { name: "a list of saved settings that is damaged does not turn the kept choice off: the window takes it over", cfg: { settingsRaw: "{", mergeKept: "high" }, body: `
    __q('.mtab[data-mode="settings"]').click(); const high = await __until(() => __q('#set-merge-approval [data-value="high"][aria-pressed="true"]'));
    const told = () => __calls.filter((x) => x.cmd === "set_merge_default").map((x) => x.args.value).join(), first = told();
    __q('#set-merge-approval [data-value="off"]').click(); await __until(() => told().endsWith("off"));
    return { ok: !!high && !first.includes("off") && told().endsWith("off"), detail: JSON.stringify({ first, then: told() }) };` },

  { name: "with nothing chosen in Settings the window writes no choice", cfg: {}, body: `
    await __until(() => __count("merge_default")); await __sleep(200); return { ok: __count("set_merge_default") === 0, detail: String(__count("set_merge_default")) };` },

  { name: "the Running filter keeps a run that waits for a merge while it builds on", cfg: run([merge("session", C1)]), body: `
    practorum.setRepo("/demo"); await __until(() => __q("#runlist .run")); __q('#run-chips [data-f="running"]').click(); await __sleep(200);
    const rows = [...document.querySelectorAll("#runlist .run")].map((r) => r.textContent); __q('#run-chips [data-f="done"]').click(); await __sleep(200);
    return { ok: rows.length > 0 && rows.some((r) => r.includes("run-a")) && ![...document.querySelectorAll("#runlist .run")].some((r) => r.textContent.includes("run-a")), detail: JSON.stringify(rows) };` },

  { name: "after an answer the focus is on the line that confirms it, and the live region was there before its text; a refused one keeps the focus", cfg: run([merge("session", C1), low("profile", C2)]), body: `
    ${runA} const c = await __until(() => ${card("session")}), live = c.parentElement.querySelector('[role="status"]'); await __until(() => live.textContent.includes("waits for your yes"));
    const yes = c.querySelector(".merge-yes"); yes.focus(); yes.click(); const line = await __until(() => __q('.merge-answered[data-feature="session"]')); await __until(() => document.activeElement === line);
    await __until(() => live.textContent.includes("You said yes")); const same = live.isConnected && !line.matches('[role="status"]');
    __cfg.answerError = "no"; const p = ${card("profile")}; await __until(() => !p.querySelector(".merge-yes").disabled); p.querySelector(".merge-yes").focus(); p.querySelector(".merge-yes").click();
    await __until(() => __count("answer_merge") === 2); const refused = await __until(() => document.activeElement === p.querySelector(".merge-yes"));
    return { ok: same && refused, detail: JSON.stringify({ same, refused, said: live.textContent }) };` },

  ...["open", "all"].map((scope) => ({ name: `an answer in the Inbox (${scope}) moves the focus to the next item`, cfg: { inbox: [inboxItem("session", C1), inboxItem("profile", C2, low("profile", C2))] }, body: `
    __q('.mtab[data-mode="inbox"]').click(); (await __until(() => __q('[data-scope="${scope}"]'))).click(); await __sleep(100); const yes = await __until(() => __q('.inbox-item .merge-card[data-feature="session"] .merge-yes')); yes.focus(); yes.click();
    await __until(() => document.querySelectorAll(".inbox-item").length === 1); const on = await __until(() => document.activeElement === __q(".inbox-item"));
    return { ok: !!on && __q(".inbox-item .merge-card").dataset.feature === "profile" && ${toast("You said yes to session")}, detail: document.activeElement.className };` })),

  { name: "an automation without a choice shows what the project says and stores none; a picked one is stored, and can be taken back", cfg: { autos: [AUTOS[0], { ...AUTOS[0], name: "quiet", merge_approval: "off" }], settings: { mergeApproval: "high" } }, body: `
    const open = async (n) => { __q('.mtab[data-mode="runs"]').click(); await __sleep(100); ${toAutos} __q('.auto-row[data-name="' + n + '"] .auto-open').click(); await __until(() => __q('[data-tab="config"]')); await __until(() => document.body.textContent.includes("Plan review"));
      const line = document.body.textContent.includes("asks before a risky merge"); __q('[data-tab="config"]').click(); return [line, (await __until(() => __q("#auto-merge-ask"))).textContent]; };
    const pick = async (l) => { __q("#auto-merge-ask").click(); (await __until(() => [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.startsWith(l)))).click(); await __sleep(80); };
    const save = async () => { const n = __count("create_automation"); __q("#auto-add").click(); await __until(() => __count("create_automation") > n); const e = __calls.filter((x) => x.cmd === "create_automation").pop().args.extra; return "merge-approval" in e ? "=" + e["merge-approval"] : "none"; };
    const old = await open("nightly"); __set(__q("#auto-brief"), "Only the brief"); await __sleep(30); const brief = await save();
    await open("nightly"); await pick("Always"); const why = __q("#auto-merge-ask-why").textContent, picked = await save();
    const quiet = await open("quiet"), kept = await save(); await open("quiet"); await pick("As the project says"); const back = await save();
    return { ok: old[0] && old[1].startsWith("As the project says (Risky changes)") && brief === "none" && why.startsWith("Every change") && picked === "=always" && !quiet[0] && quiet[1].startsWith("Off") && kept === "=off" && back === "=",
             detail: JSON.stringify({ old, brief, why, picked, quiet, kept, back }) };` },

  { name: "a new automation starts with its project's Ask before a merge, then Settings, and follows the project until one is picked", cfg: { autos: AUTOS, settings: { mergeApproval: "high" },
      projects: [{ name: "demo", repo: "/demo", defaults: { mergeApproval: "always" } }, { name: "other", repo: "/other", defaults: {} }, { name: "free", repo: "/free", defaults: { mergeApproval: "off" } }] }, body: `
    const word = () => __q("#auto-merge-ask").textContent.replace(/[^A-Za-z() ]/g, "");
    ${toAutos} __q("#auto-new").click(); await __until(() => __q("#auto-merge-ask")); const seen = [word()];
    for (const r of ["/other", "/free", "/demo"]) { practorum.setRepo(r); await __sleep(150); seen.push(word()); }
    __q("#auto-merge-ask").click(); ${option("Off")} practorum.setRepo("/other"); await __sleep(150); seen.push(word()); practorum.setRepo("/demo"); await __sleep(150);
    __set(__q("#auto-name"), "n2"); __set(__q("#auto-brief"), "Do it"); await __sleep(30); __q("#auto-add").click(); await __until(() => __count("create_automation"));
    const sent = __calls.find((x) => x.cmd === "create_automation").args.extra["merge-approval"];
    return { ok: seen.join() === "Always,Risky changes,Off,Always".split(",").map((v) => "As the project says (" + v + ")").join() + ",Off" && sent === "off", detail: JSON.stringify({ seen, sent }) };` },

  { name: "the automation of a new track stores no Ask before a merge: nobody picked one, so it follows its project", cfg: { ...WS_CFG, settings: { mergeApproval: "high" },
      projects: [{ name: "demo", repo: "/demo", defaults: {} }, { name: "other", repo: "/other", defaults: { mergeApproval: "always" } }] }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="tracks"]').click(); const make = async (project) => {
      (await __until(() => __q("#ws-add"))).click(); await __until(() => __q("#ws-new")); __q('.ws-template[data-template="ci"]').click(); await __until(() => __q("#ws-auto"));
      if (project) { __q("#ws-project").click(); (await __until(() => [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.startsWith(project)))).click(); await __sleep(150); }
      const n = __count("create_automation"); __q("#ws-create").click(); await __until(() => __count("create_automation") > n); await __until(() => !__q("#ws-new"));
      const a = __calls.filter((x) => x.cmd === "create_automation").pop().args; return a.repo + ":" + ("merge-approval" in a.extra); };
    const got = [await make(), await make("other")].join();
    return { ok: got === "/demo:false,/other:false", detail: got };` },

  { name: "a track has its own Ask before a merge, as its project says until set", cfg: { ...WS_CFG, settings: { mergeApproval: "always" } }, body: `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('.ws-row[data-id="w1"]'));
    (await __until(() => __q('[data-tab="ws-settings"]'))).click(); const pick = await __until(() => __q("#ws-merge-ask")), first = pick.textContent, why = __q("#ws-merge-ask-why").textContent;
    pick.click(); ${option("Risky changes")} const sent = __calls.filter((x) => x.cmd === "update_track").pop().args.patch;
    return { ok: first.startsWith("As the project says (Always)") && why.startsWith("Every change") && why.includes("Its automations follow this") && JSON.stringify(sent) === '{"merge_approval":"high"}', detail: JSON.stringify({ first, why, sent }) };` },

  { name: "a run that a track starts asks as the track says, also Off over Settings; without a choice it leaves it to the engine", cfg: { settings: { mergeApproval: "high" },
      wsRequests: ["always", "off", null].map((mergeApproval, i) => ({ ws: "w1", id: `r-00000000003${i}`, tool: "start_run", text: `Add ${i}`, title: "Add", repo: "/demo", name: "W", approvePlan: true, mergeApproval })) }, body: `
    await __until(() => __count("start_run") === 3, 8000);
    const sent = __calls.filter((x) => x.cmd === "start_run").map((x) => [x.args.brief, x.args.options.mergeApproval]).sort().join(";");
    return { ok: sent === "Add 0,always;Add 1,off;Add 2,", detail: sent };` },

  ...["light", "dark"].flatMap((theme) => [
    { name: `no serious accessibility problem on the merge cards (${theme})`, cfg: run([merge("session", C1, { warning: "an answer to the merge of session is ignored: it is behind a link" }), low("profile", C2), { ...low("export", C2), answered: true }],
        { axe: true, diff: DIFF, settings: { theme }, inbox: [inboxItem("session", C1)] }), body: axeScan + `
      ${runA} await __until(() => ${card("session")}); await scan("merge cards");
      ${card("session")}.querySelector(".merge-back").click(); await scan("the note"); ${card("profile")}.querySelector(".merge-diff").click(); await __until(() => __q(".merge-sheet .diff-file")); await scan("the change"); await esc();
      __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item .merge-card")); await scan("inbox");` + axeResult },
    { name: `picture: the merge cards (${theme})`, shot: `merge-cards-${theme}`, cfg: run([merge("session", C1), low("profile", C2)], { settings: { theme }, width: 1280, height: 900 }), body: `
      ${runA} await __until(() => ${card("session")}); await __sleep(700); return { ok: true, detail: "" };` },
    { name: `picture: an answer that did not count, and the note (${theme})`, shot: `merge-ignored-${theme}`, cfg: run([merge("session", C1, { warning: "an answer to the merge of session is ignored: it is for another version of the change (a1b2c3d4e5f6, not c1c1c1c1c1c1)" }), { ...low("profile", C2), answered: true }], { settings: { theme }, width: 1280, height: 900 }), body: `
      ${runA} await __until(() => ${card("session")}?.querySelector(".merge-back:not(:disabled)")); ${card("session")}.querySelector(".merge-back").click(); __set(await __until(() => __q(".merge-note")), "Keep tests/test_session.py and change it instead."); await __sleep(700); return { ok: true, detail: "" };` },
    { name: `picture: the change itself (${theme})`, shot: `merge-change-${theme}`, cfg: run([merge("session", C1)], { settings: { theme }, diff: DIFF, width: 1280, height: 900 }), body: `
      ${runA} await __until(() => ${card("session")}); ${card("session")}.querySelector(".merge-diff").click(); await __until(() => __q(".merge-sheet .diff-file")); await __sleep(900); return { ok: true, detail: "" };` },
    { name: `picture: the merge in the Inbox (${theme})`, shot: `merge-inbox-${theme}`, cfg: { settings: { theme }, inbox: [inboxItem("session", C1), inboxItem("profile", C2, low("profile", C2))], width: 1280, height: 900 }, body: `
      __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item .merge-card")); await __sleep(700); return { ok: true, detail: "" };` },
    { name: `picture: the setting (${theme})`, shot: `merge-setting-${theme}`, cfg: { settings: { theme, mergeApproval: "high" }, width: 1280, height: 900 }, body: `
      __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("#set-merge-approval")); await __sleep(700); return { ok: true, detail: "" };` },
  ]),
];
