// The Team features in Settings → Account (team.rs). cfg.team: the member list the fake core changes; cfg.teamRules: team_rules.
export const stub = `
    case "team_invite": if (args.login === "ghost") throw "No GitHub user has that login.";
      cfg.members.members.push({ login: args.login.toLowerCase(), role: "member", joined: false }); return null;
    case "team_remove": cfg.members.members = cfg.members.members.filter((m) => m.login !== args.login);
      if (args.login === cfg.account.login) cfg.account = { ...cfg.account, org: null, plan: "free", entitlements: [] }; return null;
    case "team_set_role": cfg.members.members = cfg.members.members.map((m) => m.login === args.login ? { ...m, role: args.role } : m); return null;
`;

export const TO_ACCOUNT = `__click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="account"]'));
  __click('[data-tab="account"]'); await __until(() => __q("#account") && __q("#telemetry-on"));
  const text = (s) => (__q(s) || {}).textContent || "";
  const last = (c) => (__calls.filter((x) => x.cmd === c).pop() || {}).args;`;
export const as = (login, role, entitlements) => ({ signedIn: true, signingIn: false, login, org: { id: "o", name: "Acme", role, seats: 4 }, plan: "team", entitlements, relay: "off" });
const ROLES = ["evidence_record", "relay", "roles", "shared_library", "team_policies"];
const members = () => ({ seats: 4, members: [{ login: "ann", role: "owner", joined: true }, { login: "bob", role: "admin", joined: true }, { login: "cid", role: "member", joined: true }] });
const ROW = `const row = (l, s) => __q('#account-members [data-login="' + l + '"] ' + s);`;

export default () => [
  { name: "team: the owner invites, makes an admin and removes a person after a question", cfg: { account: as("ann", "owner", ROLES), members: members() }, body: `
    ${TO_ACCOUNT} ${ROW}
    await __until(() => __q("#team-invite"));
    __set(__q("#team-invite"), "@Dee"); await __sleep(20); __click("#team-invite-go");
    const invited = await __until(() => row("dee", ".font-mono")) && last("team_invite").login === "Dee" && text("#account-seats") === "4 of 4 seats used";
    __click('#team-role-cid [data-value="admin"]'); const role = await __until(() => row("cid", '[data-value="admin"][aria-pressed="true"]')) && last("team_set_role").role === "admin";
    row("bob", ".team-remove").click(); await __until(() => __q("#team-remove-yes"));
    const asked = __count("team_remove") === 0 && text("#team-remove").includes("@bob");
    __click("#team-remove-yes"); const gone = await __until(() => !row("bob", ".font-mono")) && last("team_remove").login === "bob";
    const self = !row("ann", ".team-remove") && !__q("#team-leave");
    return { ok: invited && role && asked && gone && self, detail: JSON.stringify({ invited, role, asked, gone, self }) };` },

  { name: "team: an admin removes members only, changes no role, and a refused invite says why", cfg: { account: as("bob", "admin", ROLES), members: members() }, body: `
    ${TO_ACCOUNT} ${ROW}
    await __until(() => __q("#team-invite"));
    const may = !!row("cid", ".team-remove") && !row("ann", ".team-remove") && !row("bob", ".team-remove") && !__q('[id^="team-role-"]') && !!__q("#team-leave");
    __set(__q("#team-invite"), "ghost"); await __sleep(20); __click("#team-invite-go");
    const why = await __until(() => document.body.textContent.includes("No GitHub user has that login."));
    return { ok: may && why && __q("#team-invite").value === "ghost", detail: JSON.stringify({ may, why }) };` },

  { name: "team: a member sees the list and can only leave", cfg: { account: as("cid", "member", ROLES), members: members() }, body: `
    ${TO_ACCOUNT} ${ROW}
    await __until(() => __q("#team-leave"));
    const only = !__q("#team-invite") && !__q(".team-remove") && !__q('[id^="team-role-"]');
    __click("#team-leave"); await __until(() => __q("#team-remove-yes")); __click("#team-remove-yes");
    const left = await __until(() => !__q("#account-members")) && last("team_remove").login === "cid";
    return { ok: only && left, detail: JSON.stringify({ only, left }) };` },

  { name: "team: without the roles entitlement the owner sees the seats and no new control", cfg: { account: as("ann", "owner", ["relay"]), members: members() }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#account-members"));
    return { ok: document.querySelectorAll("#account-members li").length === 3 && !__q("#team-invite") && !__q(".team-remove") && !__q('[id^="team-role-"]') && !__q("#team-leave"), detail: text("#account-members") };` },
];
