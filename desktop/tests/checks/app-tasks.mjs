// App tasks on the Automations page: the form (what it does, the task, its apps, what happens when nobody is there), the
// detail (history, report, acts in words, skipped parts with their pictures, Run now, the chat's bar and card while it works),
// the toast after a Stop, and the Inbox item of a skipped one. The fake core: save_app_task keeps its arguments in
// window.__saved; app_task_report answers from cfg.taskReport; desk_rules from cfg.rules (computer-settings.mjs).
const JPEG = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==";
const JOB = "0123456789ab";
const TASK = { name: "weekly-report", kind: "cron", repo: "/demo", engine: "claude-code", does: "app-task", brief: "Send the weekly report to the team in Mail.",
  description: "The Friday mail", schedule: { at: "09:00", days: ["fri"] }, next: ["2026-12-25T09:00"],
  stats: { runs: 3, done: 2, failed: 1, awaiting: 0, noop: 1, did_work: 1, no_op: 1, last: "2026-12-20T09:00:00Z" } };
const BUILD = { name: "nightly", kind: "cron", repo: "/demo", engine: "claude-code", brief: "Check the build.", schedule: { at: "02:00" } };
const REPORT = "/s/automations/weekly-report/tasks/";
const HIST = [
  { ts: "2026-12-20T09:00:00Z", outcome: "ran", status: "done", result: "did_work", does: "app-task", why: "", skipped: 1, report: REPORT + "20261220-090000/report.md", ms: 64000 },
  { ts: "2026-12-19T09:00:00Z", outcome: "ran", status: "done", result: "no_op", does: "app-task", why: "", skipped: 0, report: REPORT + "20261219-090000/report.md", ms: 9000 },
  { ts: "2026-12-18T09:00:00Z", outcome: "ran", status: "failed", result: "failed", does: "app-task", why: "no report", skipped: 0, report: REPORT + "20261218-090000/report.md", ms: 5000 },
  { ts: "2026-12-17T09:00:00Z", outcome: "skipped", does: "app-task", why: "Practorum was not open.", skipped: 0, report: REPORT + "20261217-090000/report.md" }];
const TASK_REPORT = { report: "Sent the report to 3 of 4 people.\nSkipped Ann: Send needs your yes.",
  lines: [{ kind: "act", text: "Pressed “New Message” in Mail" }, { kind: "skipped", n: 1, text: "Press “Send” in “Mail”" }, { kind: "refused", text: "Not on the list: Notes" }],
  skipped: [{ job: JOB, n: 1, times: 1, app: "Mail", what: "Press “Send” in “Mail”", says: "", why: "This may send something.", no_picture: null }] };
const app = (name, id) => ({ name, id, real: null });
const RULES = { lists: "own", all: [], nobody: "skip", problem: null, projects: [{ name: "demo", repo: "/demo", apps: [], testers: false, windows_programs: false }],
  automations: { "weekly-report": { apps: [app("Mail", "com.apple.mail")], nobody: "wait" } },
  system: { name: "macOS", windows: false, linux: false }, works: { look: true, act: true, mouse: true, missing: [] } };
const CFG = { autos: [TASK, BUILD], autoHistory: HIST, taskReport: TASK_REPORT, rules: RULES };

export const stub = `
    case "save_app_task": window.__saved = args; if (cfg.saveFails) throw cfg.saveFails; return null;
    case "app_task_report": return cfg.taskReport || { report: "", lines: [], skipped: [] };
    case "desk_stop_job": return true;
    case "desk_skipped_picture": return args.job === "${JOB}" ? ${JSON.stringify(JPEG)} : null;`;

export default ({ PICK, axeScan, axeResult, toast }) => {
  const toTasks = `${PICK} practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q('.auto-row[data-name="weekly-report"]'));`;
  const newTask = `${toTasks} __q("#auto-new").click(); await __until(() => __q("#auto-does")); await pick("#auto-does", "Do a task in apps"); await __until(() => __q("#auto-task-apps"));`;
  const addApp = (name) => `__set(__q('#auto-task-apps input[aria-label="App name"]'), "${name}"); await __sleep(30);
    __q('#auto-task-apps button[type="submit"]').click(); await __until(() => [...document.querySelectorAll("#auto-task-apps .desk-app")].some((a) => a.textContent.includes("${name}")));`;
  const fill = `__set(__q("#auto-name"), "inbox-tidy"); __set(__q("#auto-brief"), "Move the newsletters to the Read later folder."); await __sleep(50);`;
  const saved = () => `await __until(() => window.__saved); const s = window.__saved;`;
  const open = (tab) => `${toTasks} __q('.auto-row[data-name="weekly-report"] .auto-open').click(); await __until(() => __q("#auto-detail"));
    ${tab ? `__q('[data-tab="${tab}"]').click();` : ""}`;
  // the job of weekly-report in desk_status: what its agent does in Mail
  const working = (extra) => `const inner = __TAURI__.core.invoke; window.__rows = [{ job: "${JOB}", app: "Mail", mode: "background", waiting: false, question: null,
      picture: null, of: { kind: "task", space: "", repo: "/demo", title: "weekly-report" }, ...${JSON.stringify(extra || {})} }];
    __TAURI__.core.invoke = async (cmd, args) => { if (cmd === "desk_stop_job") __calls.push({ cmd, args }); return cmd === "desk_status" ? structuredClone(window.__rows) : inner(cmd, args); };
    __on["desk-changed"] && __on["desk-changed"]({ payload: null });`;
  return [
    { name: "the form asks what an automation does, and a task in apps has no plan, branch or merge fields", cfg: CFG, body: `
      ${toTasks} __q("#auto-new").click(); await __until(() => __q("#auto-does"));
      const first = __q("#auto-does").textContent, before = !!__q("#auto-ask") && !!__q("#auto-merge-ask") && !!__q("#auto-cwd");
      await pick("#auto-does", "Do a task in apps"); await __until(() => __q("#auto-task-apps"));
      const gone = ["#auto-ask", "#auto-merge-ask", "#auto-cwd", "#auto-track", "#auto-visualization", "#auto-memory"].filter((s) => __q(s));
      const label = __q('label[for="auto-brief"]').textContent, note = __q("#auto-task-note").textContent, nobody = __q("#auto-nobody").textContent;
      return { ok: first.includes("Build and check") && before && !gone.length && label === "Task" && note.includes("Practorum must be open and the screen unlocked")
                   && nobody.includes("As in Settings") && nobody.includes("Wait for me"), detail: JSON.stringify({ first, gone, label, note, nobody: nobody.slice(0, 120) }) };` },
    // a closed select's list can stay in the page, so each waits for its own select to open (an Escape too early closes the sheet)
    { name: "a task in apps offers no trigger with outside text and only Claude Code, and says why", cfg: CFG, body: `
      ${newTask}
      __q("#auto-kind").click(); await __until(() => __q("#auto-kind").getAttribute("aria-expanded") === "true"); await __sleep(150);
      const off = [...document.querySelectorAll('[role="option"]')].filter((o) => o.getAttribute("aria-disabled") === "true" || o.hasAttribute("data-disabled")).map((o) => o.textContent.trim());
      __key(document.activeElement, "Escape"); await __sleep(200);
      __q("#auto-engine").click(); await __until(() => __q("#auto-engine").getAttribute("aria-expanded") === "true"); await __sleep(150);
      const engines = [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent.trim() + (o.getAttribute("aria-disabled") === "true" || o.hasAttribute("data-disabled") ? ":off" : ""));
      __key(document.activeElement, "Escape"); await __sleep(200);
      const why = __q("#auto-outside-why").textContent, ewhy = __q("#auto-engine-why").textContent;
      return { ok: off.length === 3 && ["web request", "GitHub", "Slack"].every((k) => off.some((o) => o.includes(k))) && why.includes("outside text")
                   && engines.includes("Claude Code") && engines.includes("Codex:off") && ewhy === "App tasks need Claude Code for now.",
               detail: JSON.stringify({ off, engines, why, ewhy }) };` },
    { name: "an app task with no apps cannot be saved", cfg: CFG, body: `
      ${newTask} ${fill} __q("#auto-add").click(); await __until(() => __q("#auto-err")); await __sleep(200);
      const err = __q("#auto-err").textContent;
      return { ok: err.includes("at least one app") && !__calls.some((c) => c.cmd === "save_app_task" || c.cmd === "create_automation"), detail: err };` },
    { name: "an app task is saved with its apps and its own answer for nobody there, or as in Settings", cfg: CFG, body: `
      ${newTask} ${fill} ${addApp("Mail")} ${addApp("Notes")}
      __q('#auto-nobody [data-value="allow"]').click(); await __until(() => __q('#auto-ticks [data-kind="send"]')); __q('#auto-ticks [data-kind="send"]').click(); await __sleep(50);
      __q("#auto-add").click(); ${saved()}
      const a = s.automation, ok1 = a.kind === "cron" && a.name === "inbox-tidy" && a.brief.startsWith("Move the newsletters") && a.engine === "claude-code" && a.at === "09:00"
        && a.homeOverride !== undefined && !("ask" in a) && JSON.stringify(s.rules) === '{"apps":["Mail","Notes"],"nobody":{"allow":["send"]}}' && !__calls.some((c) => c.cmd === "create_automation");
      await __until(() => !__q("#auto-task-apps")); window.__saved = null;
      __q("#auto-new").click(); await __until(() => __q("#auto-does")); await pick("#auto-does", "Do a task in apps"); await __until(() => __q("#auto-task-apps"));
      ${fill} ${addApp("Mail")} __q("#auto-add").click(); await __until(() => window.__saved);
      return { ok: ok1 && window.__saved.rules.nobody === null, detail: JSON.stringify({ first: s, second: window.__saved.rules }) };` },
    { name: "when the system dialog is refused, nothing is saved and the form says so", cfg: { ...CFG, saveFails: "nothing changed: the user did not agree" }, body: `
      ${newTask} ${fill} ${addApp("Mail")} __q("#auto-add").click(); await __until(() => __q("#auto-err")); await __sleep(100);
      return { ok: __q("#auto-err").textContent.includes("Nothing was saved") && !!__q("#auto-task-apps"), detail: __q("#auto-err").textContent };` },
    { name: "an agent's draft chooses no apps and nothing for nobody there, and the form says the user must", cfg: CFG, body: `
      ${toTasks} __q("#auto-describe").click(); await __until(() => __q("#auto-describe-text")); __set(__q("#auto-describe-text"), "Each Friday send the report"); await __sleep(30);
      __q("#auto-describe-go").click(); await __until(() => __q("#auto-does")); await pick("#auto-does", "Do a task in apps"); await __until(() => __q("#auto-task-draft"));
      return { ok: __q("#auto-task-draft").textContent.includes("choose them") && !__q("#auto-task-apps .desk-app") && __q('#auto-nobody [aria-pressed="true"]').dataset.value === "settings",
               detail: __q("#auto-task-draft").textContent };` },
    { name: "an app task's settings show its apps and its answer from the app's own rules", cfg: CFG, body: `
      ${open("config")} await __until(() => __q("#auto-task-apps .desk-app"));
      const apps = [...document.querySelectorAll("#auto-task-apps .desk-app")].map((a) => a.textContent), does = __q("#auto-does").textContent;
      const pressed = __q('#auto-nobody [aria-pressed="true"]').dataset.value;
      __q("#auto-add").click(); await __until(() => window.__saved);
      return { ok: apps.length === 1 && apps[0].startsWith("Mail") && does.includes("Do a task in apps") && pressed === "wait" && __q("#auto-name").disabled
                   && JSON.stringify(window.__saved.rules) === '{"apps":["Mail"],"nobody":"wait"}' && window.__saved.automation.name === "weekly-report",
               detail: JSON.stringify({ apps, does, pressed, saved: window.__saved }) };` },
    { name: "an app task's history says did work, nothing to do, failed, and skipped with why", cfg: CFG, body: `
      ${open("events")} await __until(() => document.querySelectorAll(".hist-row").length === 4);
      const rows = [...document.querySelectorAll(".hist-row")].map((r) => r.textContent);
      return { ok: rows[0].includes("did work") && rows[0].includes("1 part skipped") && rows[1].includes("nothing to do") && rows[2].includes("failed") && rows[2].includes("no report")
                   && rows[3].includes("skipped") && rows[3].includes("Practorum was not open.") && !document.querySelector(".hist-open"), detail: JSON.stringify(rows) };` },
    { name: "a time an app task ran shows its report, its acts in words and the skipped parts with their pictures", cfg: CFG, body: `
      ${open("events")} await __until(() => __q(".hist-report")); __q(".hist-report").click(); await __until(() => __q(".task-report") && __q(".skipped-acts img"));
      const asked = __calls.find((c) => c.cmd === "app_task_report"), acts = [...document.querySelectorAll(".task-acts li")].map((l) => l.textContent), report = __q(".task-report").textContent;
      return { ok: asked.args.name === "weekly-report" && asked.args.at === "20261220-090000" && report.includes("3 of 4 people")
                   && acts.join("|") === "Did: Pressed “New Message” in Mail|Skipped: Press “Send” in “Mail”|Refused: Not on the list: Notes"
                   && __q(".skipped-acts").textContent.includes("This may send something."), detail: JSON.stringify({ args: asked.args, acts, report }) };` },
    { name: "Run now starts an app task from its page", cfg: CFG, body: `
      ${toTasks} __q('.auto-row[data-name="weekly-report"] .auto-menu').click(); await __until(() => __q('[data-action="page"]')); __q('[data-action="page"]').click();
      await __until(() => __q("#auto-page-run")); __q("#auto-page-run").click(); await __sleep(150);
      const about = __q("#auto-task-about").textContent;
      return { ok: __calls.some((c) => c.cmd === "run_automation" && c.args.name === "weekly-report") && about.includes("Mail") && about.includes("Wait for me"), detail: about };` },
    { name: "while its app task works, its page has the chat's bar, and Stop ends the task and offers to pause it", cfg: CFG, body: `
      ${working()} ${open()} await __until(() => __q("#auto-task-live .computer-state"));
      const state = __q("#auto-task-live .computer-state").textContent;
      __q("#auto-task-live .computer-stop").click(); await __until(() => __calls.some((c) => c.cmd === "desk_stop_job"));
      const stop = __calls.find((c) => c.cmd === "desk_stop_job");
      const offered = await __until(() => ${toast("Pause automation")});
      [...document.querySelectorAll("[data-sonner-toast] button")].find((b) => b.textContent === "Pause automation").click();
      await __until(() => __calls.some((c) => c.cmd === "set_automation_paused"));
      const paused = __calls.find((c) => c.cmd === "set_automation_paused").args;
      return { ok: state.includes("Working in “Mail”") && stop.args.job === "${JOB}" && offered && paused.name === "weekly-report" && paused.paused === true,
               detail: JSON.stringify({ state, stop, paused }) };` },
    { name: "a question of its app task shows on its page on the chat's card", cfg: CFG, body: `
      ${working({ waiting: true, question: { id: "q-job", text: "Let the agent press “Send” in “Mail”?", why: "It asks because this may send something.", answers: ["do_it_once", "dont"], mouse: false } })}
      ${open()} const card = await __until(() => __q("#auto-task-live .desk-card"));
      return { ok: !!card && card.textContent.includes("press “Send” in “Mail”") && !!card.querySelector('[data-answer="do_it_once"]'), detail: card ? card.textContent.slice(0, 120) : "none" };` },
    { name: "a Stop from the menu bar or the keys offers to pause the automations it ended", cfg: CFG, body: `
      ${toTasks} __on["tasks-stopped"]({ payload: ["weekly-report"] });
      const shown = await __until(() => ${toast("Pause automation")}), text = [...document.querySelectorAll("[data-sonner-toast]")].map((t) => t.textContent).join("|");
      return { ok: shown && text.includes("weekly-report"), detail: text };` },
    { name: "a skipped app task is in the Inbox with the skipped, not with the failures", cfg: { ...CFG, inbox: [{ id: "app-task:weekly-report:2026-12-17T09:00:00Z", kind: "app-task",
      project: "demo", title: "weekly-report was skipped: Practorum was not open.", time: 1, seen: false, automation: "weekly-report" }] }, body: `
      __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
      const shown = (type) => { __q('[data-type="' + type + '"]').click(); return __sleep(150).then(() => !!__q('.inbox-item[data-kind="app-task"]')); };
      const skipped = await shown("desk"), failed = await shown("failed"), label = (await shown("all"), __q(".inbox-item").textContent);
      return { ok: skipped && !failed && label.includes("App task skipped"), detail: JSON.stringify({ skipped, failed, label }) };` },
    ...["light", "dark"].flatMap((theme) => [
      { name: `no serious accessibility problem in the app task form and detail (${theme})`, cfg: { ...CFG, axe: true, settings: { theme } }, body: axeScan + `
        ${newTask} ${addApp("Mail")} __q('#auto-nobody [data-value="allow"]').click(); await __until(() => __q("#auto-ticks")); await scan("app task form");
        await esc(); ${working({ waiting: true, question: { id: "q-job", text: "Let the agent press “Send” in “Mail”?", why: "It may send something.", answers: ["do_it_once", "dont"], mouse: false } })}
        __q('.auto-row[data-name="weekly-report"] .auto-open').click(); await __until(() => __q("#auto-task-live .desk-card")); await scan("app task detail");
        __q('[data-tab="events"]').click(); await __until(() => __q(".hist-report")); __q(".hist-report").click(); await __until(() => __q(".skipped-acts img")); await scan("app task report");` + axeResult },
      ...[["form", {}, `${newTask} ${addApp("Mail")} ${addApp("Notes")} __q('#auto-nobody [data-value="allow"]').click(); await __until(() => __q("#auto-ticks"));`],
        ["form-narrow", { width: 720, height: 1400 }, `${newTask} ${addApp("Mail")}`],
        ["detail", {}, `${working()} ${open()} await __until(() => __q("#auto-task-live .computer-state"));`],
        ["report", {}, `${open("events")} await __until(() => __q(".hist-report")); __q(".hist-report").click(); await __until(() => __q(".skipped-acts img"));`],
      ].map(([shot, size, go]) => ({ name: `picture: app task ${shot} (${theme})`, shot: `app-task-${shot}-${theme}`, cfg: { ...CFG, width: 1280, height: 1000, settings: { theme }, ...size }, body: `
        ${go} await __sleep(600); return { ok: true, detail: "" };` })),
    ]),
  ];
};
