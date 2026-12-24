// Settings → Account on a company's own server (docs/self-hosting.md): nothing to buy, no billing, no usage counts, and the licence for the owner.
import { as } from "./team.mjs";

const FEATURES = ["relay", "roles", "sso", "team_policies"];
const OWN = { phone: "https://prac.acme.com", github: false, licence: { ok: true, note: "", seats: 4, end: "2027-12-31" } };
const owner = (own) => ({ ...as("owner@prac.acme.com", "owner", FEATURES), plan: "enterprise", ownServer: own });
const LIST = { seats: 4, members: [{ id: 1, login: "owner@prac.acme.com", role: "owner", joined: true, you: true }] };
const OUT = { signedIn: false, signingIn: false, login: null, org: null, plan: "free", entitlements: [], relay: "off", paidOpen: false, ownServer: {} };
const TO = `__click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="account"]')); __click('[data-tab="account"]'); await __until(() => __q("#account-plan"));
  const text = (s) => (__q(s) || {}).textContent || ""; const page = () => document.body.textContent;`;

export default () => [
  { name: "own server: the owner sees the licence and the server's phone page, and nothing of billing, GitHub invites or usage counts", cfg: { account: owner(OWN), members: LIST }, body: `
    ${TO}
    await __until(() => __q("#account-members") && __q("#account-licence"));
    const licence = text("#account").includes("Licence until 2027-12-31") && text("#account-licence") === "4 seats";
    const phone = text("#account").includes("Open prac.acme.com on your phone") && !text("#account").includes("github.com");
    const none = !__q("#account-portal") && !__q("#team-invite") && !__q("#telemetry-on") && !page().includes("billing portal") && !page().includes("app.practorum.com");
    __cfg.account = ${JSON.stringify({ ...owner({ ...OWN, licence: { ok: false, note: "The licence ended on 2027-12-31." } }), plan: "free", entitlements: [] })}; __on.account({ payload: { ok: true } });
    const ended = await __until(() => text("#account").includes("The licence does not count") && text("#account").includes("The licence ended on 2027-12-31.")) && !__q("#account-upgrade-pro");
    return { ok: licence && phone && none && ended, detail: JSON.stringify({ licence, phone, none, ended }) };` },

  { name: "own server: before the sign-in the second way in is not named after GitHub", cfg: { account: OUT }, body: `
    ${TO}
    const named = await __until(() => text("#account-sign-in") === "Other ways to sign in") && text("#account").includes("work email") && !page().includes("Pro or Team");
    return { ok: named && !__q("#telemetry-on"), detail: text("#account") };` },
];
