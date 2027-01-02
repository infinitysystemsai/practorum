// paid-features checks: Settings → Account (account.rs, telemetry.rs). The default export gets the helpers of
// ui-check.mjs and returns its checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
// cfg.account: what account_status gives (unset: signed out); cfg.members: account_members.

export const stub = `
    case "account_status": case "account_refresh": case "account_sign_out":
      if (cmd === "account_sign_out") cfg.account = null;
      return cfg.account || { signedIn: false, signingIn: !!window.__signingIn, login: null, org: null, plan: "free", entitlements: [], relay: "off" };
    case "account_sign_in": window.__signingIn = true; return null;
    case "account_cancel_sign_in": window.__signingIn = false; return null;
    case "account_checkout": case "account_portal": case "account_sign_out_phones": return null;
    case "account_members": return cfg.members || null;
    case "telemetry_get": case "telemetry_set": if (cmd === "telemetry_set") window.__tel = args.on;
      return { on: !!window.__tel, report: { install_id: window.__tel ? "${"i".repeat(43)}" : "(made when you turn this on)", os: "macos",
               app_version: "0.1.0", week: "2026-W50", runs: 3, green_merges: 2 } };
`;

const TO_ACCOUNT = `__click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="account"]'));
  __click('[data-tab="account"]'); await __until(() => __q("#account") && __q("#telemetry-on"));
  const text = (s) => (__q(s) || {}).textContent || "";
  const last = (c) => (__calls.filter((x) => x.cmd === c).pop() || {}).args;`;

export default () => [
  { name: "signed out, Account shows the Free plan and a GitHub sign-in that can be cancelled; usage data is off and shows exactly what it would send", cfg: {}, body: `
    ${TO_ACCOUNT}
    const free = text("#account-plan") === "Free" && !__q("#account-upgrade-pro") && !__q("#account-portal") && !__q("#account-relay");
    __click("#account-sign-in"); const waiting = await __until(() => __q("#account-cancel")) && __count("account_sign_in") === 1;
    __click("#account-cancel"); const back = await __until(() => __q("#account-sign-in")) && __count("account_cancel_sign_in") === 1;
    const off = __sw("#telemetry-on") === "false";
    const report = JSON.parse(text("#telemetry-report") || "{}");
    const six = Object.keys(report).sort().join() === "app_version,green_merges,install_id,os,runs,week";
    __click("#telemetry-on"); const on = await __until(() => __sw("#telemetry-on") === "true") && last("telemetry_set")?.on === true;
    const id = await __until(() => text("#telemetry-report").includes("${"i".repeat(43)}"));
    // a finished sign-in (account.rs emits "account") reads the account again
    const before = __count("account_status"); __on.account({ payload: { ok: true } });
    const reread = await __until(() => __count("account_status") > before);
    return { ok: free && waiting && back && off && six && on && id && reread, detail: JSON.stringify({ free, waiting, back, off, report, on, id, reread }) };` },

  { name: "while the server says paid plans are not open, a signed-in Free account sees no Upgrade", cfg: {
      account: { signedIn: true, signingIn: false, login: "ann", org: null, plan: "free", entitlements: [], relay: "off", paidOpen: false } }, body: `
    ${TO_ACCOUNT}
    const who = await __until(() => __q("#account-sign-out"));
    return { ok: !!who && !__q("#account-upgrade-pro") && !__q("#account-upgrade-team") && !__q("#account-interval"), detail: text("#account") };` },

  { name: "signed in on Free, Account offers Pro and Team yearly first, and Get Pro opens checkout for the period picked", cfg: {
      account: { signedIn: true, signingIn: false, login: "ann", org: null, plan: "free", entitlements: [], relay: "off", paidOpen: true } }, body: `
    ${TO_ACCOUNT}
    const who = text("#account").includes("Signed in as @ann") && !!__q("#account-sign-out");
    await __until(() => __q("#account-upgrade-pro"));
    const yearly = __q('#account-interval [aria-pressed="true"]')?.dataset.value === "year" && !!__q("#account-upgrade-team");
    __click('#account-interval [data-value="month"]'); await __sleep(50);
    __click("#account-upgrade-pro"); await __until(() => __count("account_checkout"));
    const asked = last("account_checkout");
    return { ok: who && yearly && asked?.plan === "pro" && asked?.interval === "month" && !__q("#account-portal") && !__q("#account-relay"),
             detail: JSON.stringify({ who, yearly, asked }) };` },

  { name: "after a payment that failed, a Free account still opens billing, and checkout promises a free trial only for a new plan", cfg: {
      account: { signedIn: true, signingIn: false, login: "ann", org: null, plan: "free", entitlements: [], relay: "off", paidOpen: true, billing: true } }, body: `
    ${TO_ACCOUNT}
    const button = !!(await __until(() => __q("#account-portal"))) && !!__q("#account-upgrade-pro");
    if (button) __click("#account-portal");
    const portal = button && await __until(() => __count("account_portal") === 1);
    const trial = document.body.textContent.includes("New to this plan? The first 14 days are free.");
    return { ok: button && portal && trial, detail: JSON.stringify({ button, portal, trial }) };` },

  { name: "a Team member who does not pay sees no Manage billing", cfg: {
      account: { signedIn: true, signingIn: false, login: "bob", org: { id: "o", name: "Acme", role: "member", seats: 3 }, plan: "team",
                 entitlements: ["relay", "team_policies"], relay: "connected", paidOpen: true, billing: false } }, body: `
    ${TO_ACCOUNT}
    const plan = await __until(() => text("#account-plan") === "Team");
    return { ok: !!plan && !!__q("#account-sign-out") && !__q("#account-portal"), detail: text("#account") };` },

  { name: "a Team owner sees the plan, relay state, billing and seats with no upgrade offer, and signing out goes back to Sign in", cfg: {
      account: { signedIn: true, signingIn: false, login: "ann", org: { id: "o", name: "Acme", role: "owner", seats: 3 }, plan: "team",
                 entitlements: ["relay", "team_policies"], relay: "connected" },
      members: { seats: 3, members: [{ id: 1, login: "ann", role: "owner", joined: true, you: true }, { id: 2, login: "bob", role: "member", joined: false, you: false }] } }, body: `
    ${TO_ACCOUNT}
    const plan = text("#account-plan") === "Team" && text("#account-relay") === "Connected" && !__q("#account-upgrade-pro");
    const seats = await __until(() => __q("#account-members")) && document.querySelectorAll("#account-members li").length === 2
      && text("#account-members").includes("Not accepted yet") && text("#account-seats") === "2 of 3 seats used";
    __click("#account-sign-out-phones"); const phones = await __until(() => __count("account_sign_out_phones") === 1) && !!__q("#account-sign-out");
    __click("#account-portal"); const portal = await __until(() => __count("account_portal") === 1);
    __click("#account-sign-out"); const out = await __until(() => __q("#account-sign-in")) && !__q("#account-members") && text("#account-plan") === "Free";
    return { ok: plan && seats && phones && portal && out, detail: JSON.stringify({ plan, seats, phones, portal, out, plan_: text("#account-plan"), seats_: text("#account-seats") }) };` },
];
