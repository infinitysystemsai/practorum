// The Team features in Settings → Account (team.rs). cfg.team: the member list the fake core changes; cfg.teamRules: team_rules.
export const stub = `
    case "team_invite": if (args.login === "ghost") throw "No GitHub user has that login.";
      cfg.members.members.push({ id: 9, you: false, login: args.login.toLowerCase(), role: "member", joined: false }); return null;
    case "team_answer": if (cfg.inviteFails) throw "This invite is no longer open.";
      cfg.account = { ...cfg.account, invites: cfg.account.invites.filter((i) => i.org !== args.org), ...(args.join ? { org: { id: args.org, name: "Acme", role: "member", seats: 4 }, plan: "team" } : {}) }; return null;
    case "team_remove": const mine = cfg.members.members.find((m) => m.id === args.id).you; cfg.members.members = cfg.members.members.filter((m) => m.id !== args.id);
      if (mine) cfg.account = { ...cfg.account, org: null, plan: "free", entitlements: [] }; return null;
    case "team_set_role": cfg.members.members = cfg.members.members.map((m) => m.id === args.id ? { ...m, role: args.role } : m); return null;
    case "team_rules": return cfg.teamRules || { state: "none" };
    case "team_rules_save": if (args.base !== cfg.teamRules.version) throw "Somebody else changed the team's rules. Look at them again, then save.";
      { const { checks, ...rules } = args.rules; cfg.teamRules = { ...cfg.teamRules, version: args.base + 1, rules, checks: checks.map((c) => ({ folder: null, accepted: false, ...c })) }; } return cfg.teamRules;
    case "team_accept": cfg.teamRules = { ...cfg.teamRules, checks: cfg.teamRules.checks.map((c) => c.command === args.command ? { ...c, accepted: true } : c) }; return cfg.teamRules;
    case "team_library": return cfg.library || null;
    case "team_library_set": cfg.teamRules = { ...cfg.teamRules, version: args.base + 1, library: args.address };
      cfg.library = args.address ? { address: args.address, accepted: false, fetched: 0, items: [] } : null; return cfg.teamRules;
    case "team_library_use": return cfg.library = { ...cfg.library, accepted: true, fetched: 1, items: cfg.shared };
    case "team_library_diff": return { hash: "h-" + args.path, diff: "=== SKILL.md\\n@@ -1 +1 @@\\n-old <b>rule</b>\\n+new <U+200B> rule" };
    case "team_library_accept": return cfg.library = { ...cfg.library, items: cfg.library.items.map((i) => i.path === args.path ? { ...i, status: "accepted" } : i) };
    case "team_templates": return cfg.sharedTemplates || [];
    case "team_rules_forget": cfg.teamRules = null; return { state: "none" };
`;
export const rules = (over = {}) => ({ state: "ok", org: "o", name: "Acme", version: 3, exp: 2e9, hash: "ab12cd34ef56ab12cd34", library: "",
  rules: { budget_usd: 5, merge_approval: "always", other_vendor: true }, checks: [{ repo: "", command: "npm test", folder: null, accepted: false }], ...over });

export const TO_ACCOUNT = `__click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="account"]'));
  __click('[data-tab="account"]'); await __until(() => __q("#account") && __q("#telemetry-on"));
  const text = (s) => (__q(s) || {}).textContent || "";
  const last = (c) => (__calls.filter((x) => x.cmd === c).pop() || {}).args;`;
export const as = (login, role, entitlements) => ({ signedIn: true, signingIn: false, login, org: { id: "o", name: "Acme", role, seats: 4 }, plan: "team", entitlements, relay: "off" });
const ROLES = ["evidence_record", "relay", "roles", "shared_library", "team_policies"];
const members = (you) => ({ seats: 4, members: [["ann", "owner"], ["bob", "admin"], ["cid", "member"]].map(([login, role], i) => ({ id: i + 1, login, role, joined: true, you: login === you })) });
const ROW = `const row = (l, s) => __q('#account-members [data-login="' + l + '"] ' + s);`;

const SHARED = [{ path: "skills/lint", kind: "skill", name: "lint", status: "new", hash: "x", about: "How we lint", own: true },
  { path: "skills/bad", kind: "skill", name: "bad", status: "left_out", own: false, problem: "it holds a link or a submodule" }];

const INVITES = [{ org: "org_a", name: "Acme", by: "ann" }, { org: "org_b", name: "Other", by: "eve" }];
const guest = (over = {}) => ({ ...as("dee", "member", []), org: null, plan: "free", invites: INVITES, ...over });

export default () => [
  { name: "team: an invite shows without a plan, says what joining means, and Join or Decline answers it", cfg: { account: guest() }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#team-invites")); const row = (o, s) => __q('#team-invites [data-org="' + o + '"] ' + s);
    const says = text("#team-invites").includes("@ann invites you to the team Acme") && document.body.textContent.includes("the team's rules count for the runs on this computer") && __count("team_answer") === 0;
    row("org_b", ".team-decline").click(); const no = await __until(() => !row("org_b", ".team-join")) && last("team_answer").join === false && last("team_answer").org === "org_b";
    await __until(() => !row("org_a", ".team-join").disabled); row("org_a", ".team-join").click();
    const yes = await __until(() => !__q("#team-invites")) && last("team_answer").join === true && last("team_answer").org === "org_a";
    return { ok: says && no && yes, detail: JSON.stringify({ says, no, yes }) };` },

  { name: "team: somebody in a team is told that only one counts and cannot join; a closed invite says so; none, no section", cfg: { account: guest({ org: as("dee", "member", []).org, invites: [INVITES[1]] }) }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#team-invites"));
    const told = text("#team-invites").includes("You are in the team Acme") && __q(".team-join").disabled && !__q(".team-decline").disabled;
    __cfg.inviteFails = true; __q(".team-decline").click(); const why = await __until(() => document.body.textContent.includes("This invite is no longer open."));
    __cfg.account = { ...__cfg.account, invites: null }; __click('[data-tab="general"]'); await __until(() => __q("#set-budget-usd")); __click('[data-tab="account"]'); await __until(() => __q("#telemetry-on"));
    return { ok: told && why && !__q("#team-invites"), detail: JSON.stringify({ told, why }) };` },

  { name: "team: an admin changes the rules, adds a check and removes it", cfg: { account: as("bob", "admin", ROLES), members: members("bob"), teamRules: rules() }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#team-rules"));
    __click('#team-merge [data-value="high"]'); const merge = await __until(() => __q('#team-merge [data-value="high"][aria-pressed="true"]')) && last("team_rules_save").base === 3
      && last("team_rules_save").rules.other_vendor === true && last("team_rules_save").rules.checks.length === 1;
    __set(__q("#team-check"), " make lint "); await __sleep(20); __click("#team-check-add");
    const added = await __until(() => __q('#team-checks [data-command="make lint"]')) && last("team_rules_save").base === 4 && __q("#team-check").value === "";
    __q('#team-checks [data-command="npm test"] .team-check-remove').click();
    const gone = await __until(() => !__q('#team-checks [data-command="npm test"]')) && text("#team-rules-hash").startsWith("Version 6");
    return { ok: merge && added && gone, detail: JSON.stringify({ merge, added, gone }) };` },

  { name: "team: a member sees the rules, changes none, and accepts a new check", cfg: { account: as("cid", "member", ROLES), members: members("cid"), teamRules: rules() }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#team-rules"));
    const only = text("#team-merge") === "Always" && text("#team-vendor") === "On" && text("#team-budget") === "$5" && !__q("#team-check") && !__q(".team-check-remove") && !__q("#team-rules button, #team-rules input");
    __q('#team-checks [data-command="npm test"] .team-accept').click();
    const yes = await __until(() => text('#team-checks [data-command="npm test"]').includes("Accepted")) && last("team_accept").repo === "";
    return { ok: only && yes, detail: JSON.stringify({ only, yes }) };` },

  { name: "team: rules that are too old, or that a signed-out app still has, are said", cfg: { account: as("cid", "member", ROLES), members: members("cid"), teamRules: rules({ state: "expired" }) }, body: `
    ${TO_ACCOUNT}
    const old = await __until(() => text("#account ~ *, main").includes("more than 14 days old") || document.body.textContent.includes("more than 14 days old"));
    __cfg.account = null; __click('[data-tab="general"]'); await __sleep(50); __click('[data-tab="account"]');
    await __until(() => __q("#team-rules-forget")); __click("#team-rules-forget");
    const gone = await __until(() => !__q("#team-rules-left"));
    return { ok: old && gone && __count("team_rules_forget") === 1, detail: JSON.stringify({ old, gone }) };` },

  { name: "team: the address of the shared skills needs a yes, then each skill does, for what was shown", cfg: { account: as("bob", "admin", ROLES), members: members("bob"), teamRules: rules(), shared: SHARED }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#team-library-address"));
    __set(__q("#team-library-address"), "git@h:acme/skills.git"); await __sleep(20); __click("#team-library-save");
    await __until(() => __q("#team-library-use")); const none = !__q("#team-library") && last("team_library_set").base === 3 && text("#team-library-ask").includes("git@h:acme/skills.git");
    __click("#team-library-use"); await __until(() => __q("#team-library"));
    const row = (p, s) => __q('#team-library [data-path="' + p + '"] ' + s);
    const rows = !!row("skills/lint", ".team-look") && !row("skills/bad", ".team-look") && text('#team-library [data-path="skills/bad"]').includes("a link") && text('#team-library [data-path="skills/lint"]').includes("yours is the one");
    row("skills/lint", ".team-look").click(); await __until(() => __q("#team-diff"));
    const shown = text("#team-diff").includes("-old <b>rule</b>") && text("#team-diff").includes("+new <U+200B> rule") && !__q("#team-diff b") && __count("team_library_accept") === 0;
    __click("#team-look-yes"); const used = await __until(() => text('#team-library [data-path="skills/lint"]').includes("In use") && !__q("#team-look")) && last("team_library_accept").hash === "h-skills/lint";
    return { ok: none && rows && shown && used, detail: JSON.stringify({ none, rows, shown, used }) };` },

  { name: "team: an accepted template of the team is offered for a new automation", cfg: { sharedTemplates: [{ id: "weekly", name: "Weekly look", kind: "cron", schedule: { at: "09:00", days: ["mon"] }, summary: "", brief: "Look at it" }] }, body: `
    practorum.setRepo("/demo");    __click('.mtab[data-mode="automations"]'); await __until(() => __q("#auto-template")); __click("#auto-template");
    const there = await __until(() => (__q('#auto-templates [data-id="weekly"]') || {}).textContent?.includes("from your team"));
    __click('#auto-templates [data-id="weekly"]'); const brief = await __until(() => [...document.querySelectorAll("textarea")].some((x) => x.value === "Look at it"));
    return { ok: there && brief, detail: JSON.stringify({ there, brief }) };` },

  ...[["evidence_record"], []].map((ent) => ({ name: "team: a run's merge record is saved from its menu " + (ent.length ? "with the plan" : "is not there without the plan"), cfg: { account: as("cid", "member", ent) }, body: `
    practorum.selectRun("/demo/.practorum/run-a"); const more = await __until(() => __q('[aria-label="More actions"]')); __click('[aria-label="More actions"]'); await __until(() => __q("#run-delete-item")); await __sleep(100);
    const item = __q("#run-merge-record"); if (${!ent.length}) return { ok: !item, detail: "hidden" };
    item.click(); await __until(() => __count("save_file_as")); const a = last("save_file_as");
    function last(c) { return (__calls.filter((x) => x.cmd === c).pop() || {}).args; }
    return { ok: a.root === "/demo/.practorum/run-a" && a.path === "merges.jsonl", detail: JSON.stringify(a) };` })),

  { name: "team: a setting that the team has a rule for says so, and nothing without a team", cfg: { teamRules: rules() }, body: `
    __click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="general"]')); __click('[data-tab="general"]');
    const says = await __until(() => text('[data-team-rule="merge_approval"]').includes("Acme: ask before every merge")) && text('[data-team-rule="budget_usd"]').includes("at most $5");
    function text(s) { return (__q(s) || {}).textContent || ""; }
    __cfg.teamRules = null; __click('[data-tab="account"]'); await __until(() => __q("#telemetry-on")); __click('[data-tab="general"]'); await __until(() => __q("#set-budget-usd")); await __sleep(50);
    return { ok: says && !__q("[data-team-rule]") && !__q("#team-rules"), detail: String(says) };` },

  { name: "team: the owner invites, makes an admin and removes a person after a question", cfg: { account: as("ann", "owner", ROLES), members: members("ann") }, body: `
    ${TO_ACCOUNT} ${ROW}
    await __until(() => __q("#team-invite"));
    __set(__q("#team-invite"), "@Dee"); await __sleep(20); __click("#team-invite-go");
    const invited = await __until(() => row("dee", ".font-mono")) && text('#account-members [data-login="dee"]').includes("Not accepted yet") && last("team_invite").login === "Dee" && text("#account-seats") === "4 of 4 seats used";
    __click('#team-role-3 [data-value="admin"]'); const role = await __until(() => row("cid", '[data-value="admin"][aria-pressed="true"]')) && last("team_set_role").id === 3;
    row("bob", ".team-remove").click(); await __until(() => __q("#team-remove-yes"));
    const asked = __count("team_remove") === 0 && text("#team-remove").includes("@bob");
    __click("#team-remove-yes"); const gone = await __until(() => !row("bob", ".font-mono")) && last("team_remove").id === 2;
    const self = !row("ann", ".team-remove") && !__q("#team-leave");
    return { ok: invited && role && asked && gone && self, detail: JSON.stringify({ invited, role, asked, gone, self }) };` },

  { name: "team: an admin removes members only, changes no role, and a refused invite says why", cfg: { account: as("bob", "admin", ROLES), members: members("bob") }, body: `
    ${TO_ACCOUNT} ${ROW}
    await __until(() => __q("#team-invite"));
    const may = !!row("cid", ".team-remove") && !row("ann", ".team-remove") && !row("bob", ".team-remove") && !__q('[id^="team-role-"]') && !!__q("#team-leave");
    __set(__q("#team-invite"), "ghost"); await __sleep(20); __click("#team-invite-go");
    const why = await __until(() => document.body.textContent.includes("No GitHub user has that login."));
    return { ok: may && why && __q("#team-invite").value === "ghost", detail: JSON.stringify({ may, why }) };` },

  { name: "team: a member sees the list and can only leave", cfg: { account: as("cid", "member", ROLES), members: members("cid") }, body: `
    ${TO_ACCOUNT} ${ROW}
    await __until(() => __q("#team-leave"));
    const only = !__q("#team-invite") && !__q(".team-remove") && !__q('[id^="team-role-"]');
    __click("#team-leave"); await __until(() => __q("#team-remove-yes")); __click("#team-remove-yes");
    const left = await __until(() => !__q("#account-members")) && last("team_remove").id === 3;
    return { ok: only && left, detail: JSON.stringify({ only, left }) };` },

  { name: "team: without the roles entitlement the owner sees the seats and no new control", cfg: { account: as("ann", "owner", ["relay"]), members: members("ann") }, body: `
    ${TO_ACCOUNT}
    await __until(() => __q("#account-members"));
    return { ok: document.querySelectorAll("#account-members li").length === 3 && !__q("#team-invite") && !__q(".team-remove") && !__q('[id^="team-role-"]') && !__q("#team-leave"), detail: text("#account-members") };` },
];
