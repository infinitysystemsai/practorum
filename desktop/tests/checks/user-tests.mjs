// A tester that may use apps: the third state "Not tried" with its reason, the apps it used, the pictures the app took beside its
// own, the open question of its job in the run, the merge card meanwhile, and the state of the switch in the new-run dialog.
const RUN = "/demo/.practorum/run-a", E = RUN + "/evidence/check-all";
const TEST = { ts: "2026-01-01T00:00:03Z", event: "user_test", milestone: "", ok: false, by: "claude-code", results: [
  { scenario: "open the window", ok: true, evidence: "the title was there" }, { scenario: "save a note", ok: false, evidence: "nothing was saved" },
  { scenario: "send the note", ok: null, evidence: "the send button was not pressed", why: "Skipped in Mail: Send. Nobody was there to allow it." }],
  apps: [{ app: "Notes Demo", own: true, acts: 4, skipped: 0 }, { app: "Mail", own: false, acts: 1, skipped: 1 }],
  pictures: [{ scenario: 1, path: E + "/app/1.png", note: "the first window" }], screenshots: [E + "/1.png"] };
const LOCKED = { ts: "2026-01-01T00:00:03Z", event: "user_test", milestone: "", ok: true, by: "claude-code", apps: [], no_apps: "The screen was locked.", no_pictures: "The pictures could not be kept: No space left on device.",
  results: [{ scenario: "open the window", ok: null, evidence: "it needs a window", why: "The screen was locked." }] };
const Q = { id: "q-run", text: "Let the agent press “Send” in “Mail”?", why: "It asks because this may send something.", answers: ["do_it_once", "dont"], mouse: false };
const FEATURES = [{ id: "f1", description: "Keep notes", status: "validated", checks: [] }];
const rules = (testers) => ({ lists: "own", all: [], nobody: "skip", problem: null, system: { name: "Mac", windows: false, linux: false },
  projects: [{ name: "demo", repo: "/demo", apps: [], testers, windows_programs: false }] });

export const stub = "";

export default ({ runA, logTab, desk, axeScan, axeResult }) => {
  const row = (more) => `rows({ job: "0123456789ab", app: "Mail", mode: "background", waiting: false, question: null, of: { kind: "run", space: "${RUN}" }, ...${JSON.stringify(more)} });`;
  return [
    { name: "a scenario that was not tried says so with the app's reason, beside one that passed and one that failed", cfg: { runStatus: "failed", features: FEATURES, logTail: [TEST] }, body: `
      ${runA} await __until(() => document.querySelectorAll(".shot img").length === 2);
      const rows = [...document.querySelectorAll(".utest")].map((x) => x.dataset.ok + ":" + x.firstElementChild.textContent);
      const why = (__q(".utest-why") || {}).textContent, apps = [...document.querySelectorAll(".utest-apps li")].map((x) => x.textContent);
      const app = __q(".utest-pictures").textContent, own = (__q(".utest-by-tester") || {}).textContent;
      __q(".utest-pictures .shot").click(); await __until(() => __q("#evidence-dialog img")); const title = __q("#evidence-dialog").textContent;
      __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#evidence-dialog"));
      ${logTab} const term = __q("#term").textContent;
      return { ok: rows.join() === "true:Passed,false:Failed,null:Not tried" && why.includes("Nobody was there to allow it") && apps[0].includes("built by this run") && apps[1] === "Mail · 1 act · 1 skipped"
                 && app.includes("taken by Practorum") && own.includes("saved by the tester") && title.includes("Scenario 1: the first window")
                 && term.includes("(1/3 scenarios, 1 not tried)"),
               detail: JSON.stringify({ rows, why, apps, app, own, title, term: term.slice(-200) }) };` },
    { name: "a user test with nothing tried is not shown as passed, and the run says why there were no apps", cfg: { runStatus: "done", features: FEATURES, logTail: [LOCKED,
        { ts: "2026-01-01T00:00:04Z", event: "notice", kind: "user_tests_not_tried", text: "No user test of the plan was tried: The screen was locked." }] }, body: `
      ${runA} await __until(() => __q(".utest")); const text = __q(".user-tests").textContent;
      ${logTab} const term = __q("#term").textContent;
      return { ok: text.includes("Not tried") && !text.includes("Passed") && __q(".utest-no-apps").textContent.includes("The screen was locked.") && __q(".utest-no-pictures").textContent.includes("No space left")
                 && term.includes("User test not tried") && term.includes("No user test of the plan was tried"), detail: JSON.stringify({ text, term: term.slice(-300) }) };` },
    { name: "a question of the run's tester waits in the run too, and a yes there does it once", cfg: { runStatus: "running", features: FEATURES }, body: `
      ${desk} ${runA} __q('.mtab[data-mode="runs"]').click(); ${row({ waiting: true, question: Q })}
      const c = await __until(() => __q("#run .desk-card")); const text = c.innerText; await allowed();
      btn("do_it_once").click(); await __until(() => answers()); const gone = await __until(() => !__q("#run .desk-card"));
      ${row({ waiting: true, question: Q, of: { kind: "run", space: "/demo/.practorum/run-other" } })} await __sleep(300);
      return { ok: text.includes("press “Send” in “Mail”") && answers() === "q-run:do_it_once" && gone && !__q("#run .desk-card"), detail: JSON.stringify({ text, answers: answers(), gone }) };` },
    { name: "a merge answered while the tester uses apps counts once the user test has ended", cfg: { runStatus: "running", features: FEATURES, runExtra: { merges: [{ feature: "f1", description: "Keep notes", risk: "low",
        reasons: [], files: 1, lines: 1, base: "b".repeat(40), commit: "c".repeat(40), warning: null, answered: true, checks: [] }] } }, body: `
      ${desk} ${runA} const says = () => (__q("#run .merge-answered") || { textContent: "" }).textContent;
      await __until(() => says().includes("builds in progress")); const before = says();
      ${row({})} await __until(() => says().includes("user test")); const during = says();
      return { ok: before.includes("builds in progress") && during.includes("once the user test has ended"), detail: JSON.stringify({ before, during }) };` },
    ...[true, false].map((on) => ({ name: `the new-run dialog says that testers may ${on ? "" : "not "}use apps and leads to the setting`, cfg: { rules: rules(on) }, body: `
      practorum.setRepo("/demo"); __q("#new").click(); await __until(() => __q("#run-advanced")); __q("#run-advanced").click();
      const p = await __until(() => __q("#run-testers-apps")), text = p.textContent;
      __q("#run-testers-setting").click(); const there = await __until(() => __q('.desk-project[data-repo="/demo"]'));
      const gone = await __until(() => !__q("#modal"));
      return { ok: text.includes("Testers may use apps: ${on ? "on" : "off"}") && !!there && gone, detail: JSON.stringify({ text, there: !!there, gone }) };` })),
    { name: "the new-run dialog says nothing of apps when the project's switch is not known", cfg: { rules: { ...rules(true), projects: [] } }, body: `
      practorum.setRepo("/demo"); __q("#new").click(); await __until(() => __q("#run-advanced")); __q("#run-advanced").click(); await __until(() => __q("#run-user-tests")); await __sleep(200);
      return { ok: !__q("#run-testers-apps"), detail: "" };` },
    ...["light", "dark"].map((theme) => ({ name: `no serious accessibility problems in a user test with apps, ${theme}`, cfg: { runStatus: "failed", features: FEATURES, logTail: [TEST], axe: true, settings: { theme } }, body: `
      ${axeScan} ${runA} await __until(() => document.querySelectorAll(".shot img").length === 2); await scan("run"); ${axeResult}` })),
  ]
}
