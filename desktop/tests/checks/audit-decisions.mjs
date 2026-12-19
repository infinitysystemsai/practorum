// Checks of the 2026-12-14 audit decisions (PY-02 Claude sign-in, PY-16 steps): the default export gets the helpers of
// ui-check.mjs and returns its checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
export const stub = ``;

// the fake core answers `cmd` with `fn(args)` from here on
const answer = (cmd, fn) => `{ const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => c === "${cmd}" ? (${fn})(a) : orig(c, a); }`;
const toModels = `__q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="models"]').click();`;
const CAPPED = { runStatus: "failed", runExtra: { limits: { budget_steps: 50, used_steps: 50 } },
  logTail: [{ event: "run_failed", reason: "step budget exceeded (51/50): the steps used so far still count, so raise the step cap (--budget-steps), then resume" }] };

export default (h) => [
  { name: "PY-02: Model sources keeps no Claude sign-in token: it says to sign in with claude, or to add a key or cloud", cfg: {}, body: `
    ${toModels} const note = await __until(() => __q("#claude-signin"));
    const text = note ? note.textContent : "";
    const ok = text.includes("run \`claude\`") && text.includes("Bedrock") && !__q("#claude-token-value") && !text.includes("setup-token");
    return { ok, detail: text };` },
  { name: "PY-16: a run stopped at its step cap offers a higher cap, prefilled, and resumes with it", cfg: CAPPED, body: `
    ${h.runA} const field = await __until(() => __q("#raise-steps-value"));
    const pre = field.value, plain = !__q("#run-failed-resume"), why = (__q("#raise-steps-why") || {}).textContent || "";
    const used = __q("#steps").textContent;
    __set(field, "50"); await __sleep(30); const low = __q("#raise-steps-resume").disabled;
    __set(field, "80"); await __sleep(30); __q("#raise-steps-resume").click();
    const resumed = await __until(() => __count("resume_run") === 1);
    const a = (__calls.find((c) => c.cmd === "resume_run") || {}).args || {};
    return { ok: pre === "75" && plain && why.includes("still count") && used === "50" && low && resumed && a.budgetSteps === 80 && a.proceed === false,
             detail: JSON.stringify({ pre, plain, why, used, low, resumed, a }) };` },
  { name: "PY-16: a run that used 1000 steps can still raise its cap, up to 1000 more", cfg: { ...CAPPED, runExtra: { limits: { budget_steps: 1000, used_steps: 1000 } } }, body: `
    ${h.runA} const field = await __until(() => __q("#raise-steps-value")); const pre = field.value;
    const go = !__q("#raise-steps-resume").disabled;
    __set(field, "2001"); await __sleep(30); const over = __q("#raise-steps-resume").disabled;
    __set(field, "2000"); await __sleep(30); __q("#raise-steps-resume").click();
    await __until(() => __count("resume_run") === 1);
    const a = __calls.find((c) => c.cmd === "resume_run").args;
    return { ok: pre === "1500" && go && over && a.budgetSteps === 2000, detail: JSON.stringify({ pre, go, over, a }) };` },
  { name: "PY-16: a run that failed for another reason resumes as before, without a new cap", cfg: { runStatus: "failed" }, body: `
    ${h.runA} await __until(() => __q("#run-failed-resume")); const none = !__q("#raise-steps");
    __q("#run-failed-resume").click(); await __until(() => __count("resume_run") === 1);
    const a = __calls.find((c) => c.cmd === "resume_run").args;
    return { ok: none && a.budgetSteps === null, detail: JSON.stringify({ none, a }) };` },
];
