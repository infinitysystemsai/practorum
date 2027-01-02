// The settings a company put on the computer (managed.rs): what the app locks and what Diagnostics lists. cfg.managed: managed_settings.
export const stub = `
    case "managed_settings": return cfg.managed || { values: {}, problems: {}, unknown: [], damaged: null };
`;
const managed = (values, over = {}) => ({ values, problems: {}, unknown: [], damaged: null, ...over });
const SOURCE = { id: "acme", name: "Acme AI", kind: "openai", base_url: "https://ai.acme.test/v1", models: ["m-1"] };
const START = `const off = (s) => !!__q(s)?.matches(":disabled, [data-disabled], [aria-disabled=true]");
  const note = (k) => __q('p[data-managed="' + k + '"]')?.textContent.startsWith("Set by your organization");
  const tab = async (id) => { __click('[data-tab="' + id + '"]'); await __sleep(150); };
  const options = async (s) => { __q(s).click(); await __until(() => __q('[role="option"]'));
    const l = [...document.querySelectorAll('[role="option"]')].map((o) => ({ text: o.textContent, off: o.matches("[data-disabled], [aria-disabled=true]") }));
    __key(document.activeElement, "Escape"); await __sleep(200); return l; };
  const r = {}, done = () => ({ ok: Object.values(r).every((x) => x === true), detail: JSON.stringify(r) });`;
const SETTINGS = `${START} __click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="general"]')); await tab("general");`;

export default (h) => [
  { name: "managed settings: what the company decided is locked in Settings and says so", cfg: { providers: [SOURCE], settings: { sandbox: false, engine: "claude-code", practorumHome: "/tmp/mine" },
      managed: managed({ DisableUpdates: true, HighestAccessLevel: "medium", AllowedAgents: ["codex"], DisableModelSources: true, DisableConnectors: true, CompanyDomain: "acme.test", RequireCompanySignIn: true }) }, body: `
    ${SETTINGS}
    r.updates = await __until(() => note("DisableUpdates")) === true && !__q("#update-check") && !__q("#set-auto-update");
    r.sandbox = off("#set-sandbox") && __sw("#set-sandbox") === "true" && note("HighestAccessLevel");
    await tab("engines"); r.agent = note("AllowedAgents") && __q("#set-engine").textContent.includes("Codex");
    const agents = await options("#set-engine"); r.agents = agents.every((o) => o.off === !o.text.startsWith("Codex")) && agents.length > 2;
    await tab("chats"); r.level = note("HighestAccessLevel") && __q("#chat-claude-code-auto").textContent.includes("Safe commands");
    const levels = await options("#chat-claude-code-auto"); r.levels = levels.length === 3 && !levels.some((o) => o.text.includes("Full access"));
    await tab("models"); r.sources = note("DisableModelSources") && off("#prov-connect") && off("#prov-new") && off(".prov-test");
    await tab("connectors"); await __until(() => __q('[data-name="github"]'));
    r.connectors = note("DisableConnectors") && ["#conn-new", "#conn-browse", "#conn-import", '[data-name="github"] .conn-switch', '[data-name="github"] .conn-test'].every(off) && __sw('[data-name="github"] .conn-switch') === "false" && !__q(".conn-connect");
    await tab("advanced"); r.home = off("#set-home") && __q("#set-home").value === "" && note("engine");
    await tab("account"); await __until(() => __q("#account")); r.account = note("RequireCompanySignIn") && !__q("#account-sign-in") && __q("#account").textContent.includes("only with your acme.test account");
    __q("#account-company").click(); r.company = !!await __until(() => __calls.some((c) => c.cmd === "account_company_sign_in" && c.args.email === "acme.test")) && !__q("#company-email");
    return done();` },

  { name: "managed settings: a chat shows the highest level and offers no higher one, and no model of a source", cfg: { chatEngine: "claude-code", settings: { chatDefaultSet: true, chat: { "claude-code": { autonomy: "high" } } },
      providers: [{ ...SOURCE, kind: "anthropic" }], managed: managed({ HighestAccessLevel: "low", DisableModelSources: true }) }, body: `
    ${START} ${h.toChat} await __until(() => __q("#chat-auto")?.textContent.includes("Edit files")); r.shown = __q("#chat-auto").textContent.includes("Edit files");
    const levels = await options("#chat-auto"); r.levels = levels.length === 4 && levels.every((o) => o.off === /^(Full access|Safe commands)/.test(o.text)) && levels[0].text.includes("Set by your organization");
    __q("#chat-model").click(); await __until(() => __q(".model-item")); r.models = !__q(".model-source");
    return done();` },

  { name: "managed settings: Diagnostics lists them, what is wrong and what is not known; an administrator's change shows when the window is back", cfg: {
      managed: managed({ AllowedAgents: ["codex", "grok"], AuditAddress: "https://audit.acme.test/in", AuditHeader: "Authorization: …", HighestAccessLevel: "off", DisableUpdates: false },
        { problems: { HighestAccessLevel: "write off, low, medium, high or full" }, unknown: ["Colour"] }) }, body: `
    ${SETTINGS} r.free = !!__q("#update-check") && !note("DisableUpdates");
    await tab("diagnostics"); await __until(() => __q("#diag-managed")); const says = (k) => __q('#diag-managed [data-managed="' + k + '"]')?.textContent;
    r.values = says("AllowedAgents") === "codex, grok" && says("AuditHeader") === "Authorization: …" && says("DisableUpdates") === "no" && says("AuditAddress") === "https://audit.acme.test/in";
    r.wrong = __q("#diag-managed").textContent.includes("HighestAccessLevel is wrong, and an administrator must correct it: write off, low, medium, high or full");
    r.unknown = __q("#diag-managed-unknown").textContent.includes("Colour");
    __cfg.managed = { values: { DisableUpdates: true }, problems: { DisableUpdates: "x" }, unknown: [], damaged: "the settings of your organization cannot be used. /etc/x is damaged: write it again" };
    dispatchEvent(new Event("focus")); r.damaged = !!await __until(() => __q("#diag-managed-damaged")?.textContent.includes("/etc/x is damaged"));
    __cfg.managed = { values: {}, problems: {}, unknown: [], damaged: null }; dispatchEvent(new Event("focus")); r.gone = !!await __until(() => !__q("#diag-managed"));
    return done();` },

  { name: "managed settings: without any, nothing is locked and Diagnostics has no such list", cfg: { providers: [SOURCE] }, body: `
    ${SETTINGS} await tab("connectors"); await __until(() => __q('[data-name="github"]')); r.on = !off("#conn-new") && !off('[data-name="github"] .conn-switch');
    await tab("models"); r.sources = !off("#prov-new"); await tab("advanced"); r.home = !off("#set-home");
    await tab("diagnostics"); await __until(() => __q("#slow-ui")); r.none = !__q("#diag-managed") && !document.body.textContent.includes("Set by your organization");
    return done();` },
];
