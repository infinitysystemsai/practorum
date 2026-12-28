// Company sign-in in Settings → Account (company-settings.tsx, account.rs, team.rs). cfg.sso: what sso_get gives; the fake core
// changes it as the server does.
import { as, TO_ACCOUNT } from "./team.mjs";

export const stub = `
    case "account_company_sign_in": if (!args.email.endsWith("@acme.com")) throw "There is no company sign-in for " + args.email.split("@")[1] + ".";
      window.__signingIn = true; return null;
    case "sso_get": return cfg.sso || null;
    case "sso_save": { const c = args.change;
      if (c.issuer && !c.issuer.startsWith("https://")) throw "The issuer must be an https address with a public host name.";
      if (c.domain) cfg.sso = { ...cfg.sso, domain: c.domain, proven: false, tried: null, record: { name: "_practorum." + c.domain, value: "practorum-domain=abc" } };
      if (c.issuer) cfg.sso = { ...cfg.sso, issuer: c.issuer, client_id: c.client_id, has_secret: true, tried: null };
      if ("company_only" in c) cfg.sso = { ...cfg.sso, company_only: c.company_only }; return cfg.sso; }
    case "sso_check_domain": if (!cfg.dns) throw "There is no TXT record _practorum.acme.com with this value yet."; return cfg.sso = { ...cfg.sso, proven: true };
    case "sso_try": return null;
    case "sso_remove": cfg.sso = null; return null;
    case "scim_token": cfg.scimMade = (cfg.scimMade || 0) + 1; cfg.sso = { ...cfg.sso, scim: { address: "https://api.practorum.com/scim/v2", last_at: null, refused: null } };
      return { address: "https://api.practorum.com/scim/v2", token: "tok" + cfg.scimMade };
    case "scim_off": cfg.sso = { ...cfg.sso, scim: null }; return null;
    case "team_let_in": cfg.members = { ...cfg.members, removed: cfg.members.removed.filter((p) => p.id !== args.account) }; return null;
`;

const FEATURES = ["relay", "roles", "sso", "team_policies"];
const NEW = { plan: true, redirect_uri: "https://api.practorum.com/v1/auth/sso/callback/org_1", domain: "", record: null, proven: false, issuer: "", client_id: "", has_secret: false, company_only: false, tried: null };
const owner = (sso = true) => { const a = as("ann", "owner", FEATURES); return { ...a, plan: "enterprise", org: { ...a.org, sso } }; };
const bob = (over = {}) => ({ ...as("bob@acme.com", "member", FEATURES), company: true, plan: "enterprise", paidOpen: true, ...over });
const LIST = { seats: 4, members: [{ id: 1, login: "ann", role: "owner", joined: true, you: true }, { id: 500000000000007, login: "bob@acme.com", role: "member", joined: true, you: false, company: true },
  { id: 2, login: "cid", role: "member", joined: true, you: false, no_seat: true }], removed: [{ id: "acc_9", login: "eve@acme.com" }] };
const READY = { ...NEW, domain: "acme.com", proven: true, issuer: "https://acme.okta.com", client_id: "c", has_secret: true, tried: { at: 1, ok: true, note: "ann@acme.com" } };
const REFUSED = "cid@acme.com: all 4 paid seats of your Practorum team are taken. Add a seat in the billing portal, or remove somebody; then provision this person again.";
const SCIM = { seats: 4, admins_by_group: true, members: [LIST.members[0], { ...LIST.members[1], scim: true, role: "admin" }, { id: 500000000000008, login: "dee@acme.com", role: "member", joined: false, you: false, company: true, scim: true },
  { id: 500000000000009, login: "old@acme.com", role: "member", joined: true, you: false, company: true }] };
const set = (id, v) => `__set(__q("${id}"), ${JSON.stringify(v)}); await __sleep(20);`;

export default () => [
  { name: "company: signed out, a work email starts the company sign-in, and an unknown company is said in the form", cfg: {}, body: `
    ${TO_ACCOUNT}
    const both = !!__q("#account-sign-in") && !__q("#company-email");
    __click("#account-company"); await __until(() => __q("#company-email"));
    ${set("#company-email", "bob@other.com")} __click("#company-go");
    const why = await __until(() => text("#company-error").includes("no company sign-in for other.com")) && !!__q("#company-email");
    ${set("#company-email", "bob@acme.com")} __click("#company-go");
    const waits = await __until(() => __q("#account-cancel")) && last("account_company_sign_in").email === "bob@acme.com" && !__q("#company-email") && __count("account_sign_in") === 0;
    return { ok: both && why && waits, detail: JSON.stringify({ both, why, waits }) };` },

  { name: "company: the owner sets it up step by step: domain, record, provider, try, only company sign-in", cfg: { account: owner(), members: LIST, sso: NEW }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#sso")); const step = (n) => __q('#sso [data-step="' + n + '"]');
    const first = !!step(1) && !step(2) && !step(3) && !__q("#sso-only") && !__q("#sso-remove");
    ${set("#sso-domain", "acme.com")} __click("#sso-domain-save"); await __until(() => __q("#sso-record"));
    const record = text("#sso-record-name") === "_practorum.acme.com" && text("#sso-record-value") === "practorum-domain=abc" && text("#sso-redirect") === ${JSON.stringify(NEW.redirect_uri)};
    __click("#sso-check"); const early = await __until(() => text("#sso-error").includes("no TXT record"));
    __cfg.dns = true; __click("#sso-check"); const proven = await __until(() => step(1).dataset.done === "true" && !__q("#sso-record") && !__q("#sso-error"));
    ${set("#sso-issuer", "http://idp")} ${set("#sso-client_id", "client1")} const wants = __q("#sso-save").disabled; ${set("#sso-secret", "s3cret")} const hidden = __q("#sso-secret").type === "password";
    __click("#sso-save"); const bad = await __until(() => text("#sso-error").includes("https address"));
    ${set("#sso-issuer", "https://acme.okta.com")} __click("#sso-save"); await __until(() => step(3));
    const sent = last("sso_save").change; const saved = sent.issuer === "https://acme.okta.com" && sent.client_id === "client1" && sent.client_secret === "s3cret" && __q("#sso-secret").value === "" && step(2).dataset.done === "true";
    const locked = __q("#sso-only").hasAttribute("data-disabled") || __q("#sso-only").disabled;
    __click("#sso-try"); await __until(() => __count("sso_try") === 1);
    __cfg.sso = { ...__cfg.sso, tried: { at: 1, ok: false, note: "Your provider sent no <b>email</b> address." } }; window.dispatchEvent(new Event("focus"));
    const failed = await __until(() => text("#sso-tried").includes("It did not work. Your provider sent no <b>email</b>")) && !__q("#sso-tried b");
    __cfg.sso = { ...__cfg.sso, tried: { at: 2, ok: true, note: "ann@acme.com" } }; window.dispatchEvent(new Event("focus"));
    const works = await __until(() => text("#sso-tried").includes("ann@acme.com") && step(3).dataset.done === "true");
    __click("#sso-only"); await __until(() => __q("#sso-confirm-yes")); const asked = !__cfg.sso.company_only && text("#sso-confirm").includes("except you"); __click("#sso-confirm-yes");
    const only = await __until(() => __sw("#sso-only") === "true") && last("sso_save").change.company_only === true;
    const r = { first, record, early, proven, wants, hidden, bad, saved, locked, failed, works, asked, only };
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },

  { name: "company: another provider or domain asks first, since it signs everybody out; removing it too", cfg: { account: owner(), members: LIST, sso: { ...NEW, domain: "acme.com", proven: true, issuer: "https://acme.okta.com", client_id: "c", has_secret: true } }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#sso-secret"));
    ${set("#sso-secret", "new")} __click("#sso-save"); const only = await __until(() => __count("sso_save") === 1) && !__q("#sso-confirm");
    await __until(() => __q("#sso-secret").value === "");
    ${set("#sso-issuer", "https://acme.auth0.com/")} const again = __q("#sso-save").disabled; ${set("#sso-secret", "x")} __click("#sso-save");
    await __until(() => __q("#sso-confirm-yes")); const asked = text("#sso-confirm").includes("signed out") && __count("sso_save") === 1; __click("#sso-confirm-yes");
    const saved = await __until(() => __count("sso_save") === 2 && !__q("#sso-confirm"));
    __click("#sso-remove"); await __until(() => __q("#sso-confirm-yes")); __click("#sso-confirm-yes"); const gone = await __until(() => __count("sso_remove") === 1);
    return { ok: only && again && asked && saved && gone, detail: JSON.stringify({ only, again, asked, saved, gone }) };` },

  { name: "company: after the plan lost it, the owner can only turn it off or remove it; without it nothing shows", cfg: { account: owner(), members: LIST, sso: { ...NEW, plan: false, domain: "acme.com", proven: true, issuer: "https://a.com", company_only: true } }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#sso-ended")); const little = !__q("#sso") && !!__q("#sso-remove") && __sw("#sso-only") === "true";
    __click("#sso-only"); const off = await __until(() => !__q("#sso-only")) && last("sso_save").change.company_only === false && !document.body.textContent.includes("Still on");
    __cfg.account = ${JSON.stringify(owner(false))}; __click('[data-tab="general"]'); await __until(() => __q("#set-budget-usd")); const n = __count("sso_get"); __click('[data-tab="account"]'); await __until(() => __q("#account-members"));
    return { ok: little && off && !__q("#sso-only") && !__q("#sso-remove") && __count("sso_get") === n, detail: JSON.stringify({ little, off }) };` },

  { name: "company: the list names company members by email, counts no seat for who has none, removes them and lets them in again", cfg: { account: owner(false), members: structuredClone(LIST) }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#account-members")); const row = (l) => __q('#account-members [data-login="' + l + '"]');
    const names = row("bob@acme.com").querySelector(".font-mono").textContent === "bob@acme.com" && row("ann").querySelector(".font-mono").textContent === "@ann";
    const seats = text("#account-seats") === "2 of 4 seats used" && row("cid").textContent.includes("Must sign in with the company");
    row("bob@acme.com").querySelector(".team-remove").click(); await __until(() => __q("#team-remove-yes"));
    const says = text("#team-remove").includes("let them in again"); __click("#team-remove-yes");
    const gone = await __until(() => !row("bob@acme.com")) && last("team_remove").id === 500000000000007;
    __q("#team-removed").open = true; __q('#team-removed [data-login="eve@acme.com"] .team-let-in').click();
    const back = await __until(() => !__q("#team-removed")) && last("team_let_in").account === "acc_9";
    return { ok: names && seats && says && gone && back, detail: JSON.stringify({ names, seats, says, gone, back }) };` },

  { name: "company: SCIM is turned on after a question, shows its token once, tells the last call and refusal, and is turned off", cfg: { account: owner(), members: LIST, sso: READY }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#scim-token-new")); const off = !__q("#scim-address") && !__q("#scim-off");
    __click("#scim-token-new"); await __until(() => __q("#sso-confirm-yes")); const asked = __count("scim_token") === 0 && text("#sso-confirm").includes("only people whom your provider sends"); __click("#sso-confirm-yes");
    await __until(() => __q("#scim-token") && __q("#scim-address")); const shown = text("#scim-token") === "tok1" && text("#scim-address") === "https://api.practorum.com/scim/v2" && text("#scim-last").includes("has not called yet");
    __cfg.sso = { ...__cfg.sso, scim: { ...__cfg.sso.scim, last_at: 1766600000, refused: { at: 1766600000, note: ${JSON.stringify("<b>x</b> " + REFUSED)} } } }; window.dispatchEvent(new Event("focus"));
    const said = await __until(() => text("#scim-refused").includes("<b>x</b> cid@acme.com: all 4 paid seats") && text("#scim-last").includes("last called")) && !__q("#scim-refused b");
    __click("#scim-token-new"); await __until(() => __q("#sso-confirm-yes")); const again = text("#sso-confirm").includes("stops at once"); __click("#sso-confirm-yes"); const second = await __until(() => text("#scim-token") === "tok2");
    __click('[data-tab="general"]'); await __until(() => __q("#set-budget-usd")); __click('[data-tab="account"]'); await __until(() => __q("#scim-address")); const once = !__q("#scim-token");
    __click("#scim-off"); await __until(() => __q("#sso-confirm-yes")); __click("#sso-confirm-yes"); const ended = await __until(() => !__q("#scim-address") && __count("scim_off") === 1);
    const r = { off, asked, shown, said, again, second, once, ended };
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },

  { name: "company: without the plan SCIM can only be turned off", cfg: { account: owner(), members: LIST, sso: { ...READY, plan: false, scim: { address: "https://api.practorum.com/scim/v2", last_at: 1, refused: null } } }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#scim-off")); const only = !__q("#scim-token-new") && !__q("#sso-only") && !document.body.textContent.includes("Still on");
    __click("#scim-off"); await __until(() => __q("#sso-confirm-yes")); __click("#sso-confirm-yes"); const ended = await __until(() => !__q("#scim"));
    return { ok: only && ended, detail: JSON.stringify({ only, ended }) };` },

  { name: "company: who came from the provider is marked, is not removed by hand, and the group decides who is an admin", cfg: { account: owner(false), members: SCIM }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#account-members")); const row = (l) => __q('#account-members [data-login="' + l + '"]');
    const bob = row("bob@acme.com"), dee = row("dee@acme.com"), old = row("old@acme.com");
    const marked = bob.textContent.includes("From your provider") && !old.textContent.includes("From your provider") && dee.textContent.includes("Not signed in yet");
    const kept = !bob.querySelector(".team-remove") && !dee.querySelector(".team-remove") && !!old.querySelector(".team-remove");
    const role = !__q("#team-role-500000000000007") && bob.textContent.includes("Admin") && !!__q("#team-role-500000000000009");
    const says = text("#team-scim").includes("would add them again") && text("#team-scim").includes("Practorum Admins");
    __cfg.account = ${JSON.stringify(bob())}; __cfg.members = ${JSON.stringify({ seats: 4, members: [{ ...LIST.members[0], you: false }, { ...LIST.members[1], you: true, scim: true }] })}; __on.account({ payload: { ok: true } });
    const stays = await __until(() => text("#account").includes("Signed in as bob@acme.com") && __q("#team-scim")) && !__q("#team-leave");
    return { ok: marked && kept && role && says && stays, detail: JSON.stringify({ marked, kept, role, says, stays }) };` },

  { name: "company: a company account has no billing and no upgrade, and leaving the team signs it out", cfg: { account: bob(), members: { seats: 4, members: [{ ...LIST.members[0], you: false }, { ...LIST.members[1], you: true }] } }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#team-leave"));
    const plain = text("#account").includes("Signed in as bob@acme.com") && text("#account").includes("Through your company") && !__q("#account-portal") && !__q("#sso-remove") && !text("#account").includes("github.com");
    __click("#team-leave"); await __until(() => __q("#team-remove-yes")); const says = text("#team-remove").includes("next company sign-in"); __click("#team-remove-yes");
    const out = await __until(() => __count("account_sign_out") === 1 && __q("#account-sign-in"));
    __cfg.account = ${JSON.stringify(bob({ org: null, plan: "free", entitlements: [] }))}; __on.account({ payload: { ok: true } });
    const none = await __until(() => text("#account").includes("gives this account no seat now")) && !__q("#account-upgrade-pro");
    __cfg.account = ${JSON.stringify({ ...as("cid", "member", []), org: null, plan: "free", companyWanted: "Acme" })}; __on.account({ payload: { ok: true } });
    const wanted = await __until(() => text("#account").includes("The team Acme takes only company sign-in"));
    return { ok: plain && says && out && none && wanted, detail: JSON.stringify({ plain, says, out, none, wanted }) };` },

  { name: "company: picture of the set-up card", shot: "company-setup", cfg: { account: owner(), members: LIST, sso: { ...NEW, domain: "acme.com", record: { name: "_practorum.acme.com", value: "practorum-domain=Zk3vX0rY5cQm1nB8tLwPj7hSg2dFaUe9oIiKxVbN4M" }, issuer: "https://acme.okta.com",
      client_id: "0oa1b2c3d4", has_secret: true, tried: { at: 1, ok: false, note: "Your provider sent no email address. Give the client the email claim, and the person an address." } } }, body: `
    ${TO_ACCOUNT} await __until(() => __q("#sso")); __q("#sso").scrollIntoView(); await __sleep(300); return { ok: true, detail: "" };` },
  { name: "company: picture of SCIM in the card", shot: "company-scim", cfg: { account: owner(), members: SCIM, sso: { ...READY, scim: { address: "https://api.practorum.com/scim/v2", last_at: 1766600000, refused: { at: 1766600000, note: REFUSED } } } }, body: `
    ${TO_ACCOUNT} await __until(() => __q("#scim-token-new")); __click("#scim-token-new"); await __until(() => __q("#sso-confirm-yes")); __click("#sso-confirm-yes"); await __until(() => __q("#scim-token"));
    __cfg.sso = { ...__cfg.sso, scim: { ...__cfg.sso.scim, last_at: 1766600000, refused: { at: 1766600000, note: ${JSON.stringify(REFUSED)} } } }; window.dispatchEvent(new Event("focus")); await __until(() => __q("#scim-refused"));
    __q("#scim-address").scrollIntoView({ block: "center" }); await __sleep(300); return { ok: true, detail: "" };` },
  { name: "company: picture of the list with people of the provider", shot: "company-scim-list", cfg: { account: owner(false), members: SCIM }, body: `
    ${TO_ACCOUNT} await __until(() => __q("#team-scim")); __q("#account-members").scrollIntoView(); await __sleep(300); return { ok: true, detail: "" };` },
  { name: "company: picture of the sign-in and the list", shot: "company-list", cfg: { account: owner(false), members: LIST }, body: `
    ${TO_ACCOUNT} await __until(() => __q("#account-members")); __q("#team-removed").open = true; __q("#account-members").scrollIntoView(); await __sleep(300); return { ok: true, detail: "" };` },
  { name: "company: picture of the sign-in form", shot: "company-sign-in", cfg: {}, body: `
    ${TO_ACCOUNT} __click("#account-company"); await __until(() => __q("#company-email")); await __sleep(300); return { ok: true, detail: "" };` },
];
