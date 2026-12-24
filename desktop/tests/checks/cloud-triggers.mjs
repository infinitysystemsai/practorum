// cloud-triggers checks: automations of kind "cloud" (triggers.rs, components/cloud-trigger.tsx). The default export gets
// the helpers of ui-check.mjs and returns its checks. cfg.cloud: what cloud_trigger_status gives (unset: null, as without
// an account); cfg.badSecret: the server refuses a typed secret with this text.

export const stub = `
    case "cloud_trigger_status": return cfg.cloud || null;
    case "save_cloud_automation": {
      const a = args.automation, source = a.extra["cloud-source"], old = (cfg.autos || []).find((x) => x.name === a.name);
      if (!old) cfg.autos = [...(cfg.autos || []), { name: a.name, kind: "cloud", repo: a.repo, engine: a.engine, brief: a.brief, source, trigger: "t-new",
        address: "https://api.practorum.com/v1/hooks/new", per_hour: 10 }];
      return { made: !old, secret: !old && (source === "github" || source === "other") ? "made-secret-1" : null };
    }
    case "cloud_trigger_secret":
      if (args.secret && cfg.badSecret) throw cfg.badSecret;
      return args.secret ? null : "made-secret-2";
`;

const auto = (name, source, trigger, more = {}) => ({ name, kind: "cloud", repo: "/demo", engine: "fake", brief: "b", source, trigger,
  address: "https://api.practorum.com/v1/hooks/" + name, per_hour: 10, ask: true, ...more })
const row = (id, more = {}) => ({ id, ready: true, last_event_at: null, waiting: 0, lost: 0, ...more })
const ON = { entitled: true, relay: "connected", error: null, triggers: [] }

export default ({ PICK, axeScan, axeResult }) => {
  const GO = `practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q("#auto-new") || __q("#auto-kind"));
    const text = (s) => (__q(s) || {}).textContent || "";
    const form = async () => { if (!__q("#auto-kind")) __q("#auto-new").click(); await __until(() => __q("#auto-kind")); };
    const kinds = async () => { __q("#auto-kind").click(); await __until(() => document.querySelector('[role="option"]'));
      return [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent.trim()); };
    const open = async (n) => { await __until(() => __q('.auto-row[data-name="' + n + '"]')); __q('.auto-row[data-name="' + n + '"] .auto-open').click();
      await __until(() => __q("#cloud-url") && __q("#cloud-url").value.endsWith("/" + n)); };`
  return [
    { name: "cloud trigger: without the entitlement the form does not offer it", cfg: { cloud: { ...ON, entitled: false, triggers: null } }, body: `
      ${GO} await form(); await __until(() => __count("cloud_trigger_status") > 0); await __sleep(100);
      const k = await kinds();
      return { ok: k.length > 5 && !k.some((x) => /cloud/i.test(x)), detail: k.join(" | ") };` },

    { name: "cloud trigger: GitHub gives an address and a secret that shows once, with the steps; the ask switch is forced", cfg: { cloud: ON }, body: PICK + `
      ${GO} await form(); await __until(() => __count("cloud_trigger_status") > 0); await __sleep(100);
      await pick("#auto-kind", "On a cloud event"); await __until(() => __q("#auto-cloud-source"));
      const about = text("#auto-cloud-about");
      __q("#auto-ask").click(); await __sleep(50);
      const asked = __sw("#auto-ask") === "true" && text("#auto-ask-why").includes("Always on");
      const told = asked && about.includes("on this computer while Practorum is open") && about.includes("up to 24 hours") && about.includes("we could read it");
      __set(__q("#auto-filter-path"), "action"); __set(__q("#auto-filter-value"), "opened"); __set(__q("#auto-per-hour"), "3");
      __set(__q("#auto-name"), "prs"); __set(__q("#auto-brief"), "do x"); __q("#auto-add").click();
      await __until(() => __q("#cloud-secret"));
      const c = __calls.find((x) => x.cmd === "save_cloud_automation")?.args.automation;
      const sent = c && c.kind === "cloud" && c.extra["cloud-source"] === "github" && c.extra["filter-path"] === "action" && c.extra["filter-value"] === "opened" && c.extra["per-hour"] === "3" && !__count("create_automation");
      const shown = __q("#cloud-secret").value === "made-secret-1" && __q("#cloud-address").value.endsWith("/hooks/new") && text("#cloud-steps").includes("application/json") && !__q("#cloud-given");
      __q("#cloud-setup-done").click(); await __until(() => !__q("#cloud-setup"));
      if (!__q("#cloud-steps-open")) await open("new").catch(() => 0);
      if (!__q("#cloud-steps-open")) { __q('.auto-row[data-name="prs"] .auto-open').click(); await __until(() => __q("#cloud-steps-open")); }
      __q("#cloud-steps-open").click(); await __until(() => __q("#cloud-setup"));
      const once = !__q("#cloud-secret") && !document.body.innerHTML.includes("made-secret-1");
      return { ok: told && sent && shown && once, detail: JSON.stringify({ told, c, shown, once }) };` },

    { name: "cloud trigger: Slack's own signing secret is typed in; a refusal stays on the screen", cfg: { cloud: { ...ON, triggers: [row("t-1", { ready: false })] },
        badSecret: "A signing secret is 16 to 256 letters", autos: [auto("mentions", "slack", "t-1")] }, body: PICK + `
      ${GO} await open("mentions");
      const why = text("#cloud-why").includes("save the signing secret from Slack") && !__q("#cloud-rotate");
      __q("#cloud-steps-open").click(); await __until(() => __q("#cloud-given"));
      const hidden = __q("#cloud-given").type === "password" && text("#cloud-steps").includes("Basic Information");
      __set(__q("#cloud-given"), " typed-secret "); __q("#cloud-given-save").click();
      const bad = await __until(() => text("#cloud-err").includes("16 to 256"));
      cfg.badSecret = null; __q("#cloud-given-save").click();
      const saved = await __until(() => __q("#cloud-given").value === "" && !__q("#cloud-err"));
      const args = __calls.filter((x) => x.cmd === "cloud_trigger_secret").pop().args;
      return { ok: why && hidden && bad && saved && args.name === "mentions" && args.secret === "typed-secret", detail: JSON.stringify({ why, hidden, bad, saved, args }) };` },

    { name: "cloud trigger: the overview says when the last event came, what waits, and why it does not run", cfg: { cloud: { ...ON, relay: "connecting",
        triggers: [row("t-1", { last_event_at: 1798000000, waiting: 2, lost: 1 })] },
        autos: [auto("prs", "github", "t-1", { filter: { path: "action", op: "equals", value: "opened" }, per_hour: 5 })] }, body: `
      ${GO} await open("prs"); const d = text("#cloud-detail");
      const says = text("#cloud-last").includes("Last event") && d.includes("2 wait on our server") && d.includes("1 was dropped")
        && d.includes("Runs only when action equals “opened”. At most 5 runs an hour.") && text("#cloud-why").includes("not connected");
      return { ok: says, detail: d };` },

    { name: "cloud trigger: when the plan is gone it says so, can be removed, and offers no new secret", cfg: { cloud: { entitled: false, relay: "off", error: null, triggers: null },
        autos: [auto("prs", "github", "t-1")] }, body: `
      ${GO} await open("prs");
      return { ok: text("#cloud-why").includes("Pro or Team") && !__q("#cloud-rotate") && !!__q("#cloud-remove") && !__q("#cloud-last"), detail: text("#cloud-detail") };` },

    { name: "cloud trigger: one that our server does not know says so; Rotate asks first and shows the new secret once; Remove says what goes", cfg: { cloud: { ...ON, triggers: [row("t-1")] },
        autos: [auto("prs", "github", "t-1"), auto("lost", "other", "t-9")] }, body: `
      ${GO} await open("lost"); const unknown = text("#cloud-why").includes("does not know its address");
      await open("prs"); const fine = !__q("#cloud-why") && text("#cloud-last").includes("No event yet");
      __q("#cloud-rotate").click(); await __until(() => __q("#cloud-rotate-dialog-yes"));
      const asks = __count("cloud_trigger_secret") === 0; __q("#cloud-rotate-dialog-yes").click();
      await __until(() => __q("#cloud-secret")); const fresh = __q("#cloud-secret").value === "made-secret-2";
      const args = __calls.find((x) => x.cmd === "cloud_trigger_secret").args;
      __q("#cloud-setup-done").click(); await __until(() => !__q("#cloud-setup"));
      __q("#cloud-remove").click(); const gone = await __until(() => document.body.textContent.includes("events that wait on our server are deleted"));
      return { ok: unknown && fine && asks && fresh && args.name === "prs" && args.secret === null && gone, detail: JSON.stringify({ unknown, fine, asks, fresh, args, gone }) };` },

    ...["light", "dark"].map((theme) => ({ name: "cloud trigger: no serious accessibility problems in the form, the overview and the steps, " + theme,
      cfg: { cloud: { ...ON, relay: "connecting", triggers: [row("t-1")] }, autos: [auto("mentions", "slack", "t-1")], axe: true, settings: { theme } }, body: axeScan + PICK + `
      ${GO} await open("mentions"); await scan("overview"); __q("#cloud-steps-open").click(); await __until(() => __q("#cloud-setup")); await scan("steps");
      ${axeResult}` })),

    // pictures of the screens, to look at (SHOTS=dir)
    ...[["overview", ``], ["steps", `__q("#cloud-steps-open").click(); await __until(() => __q("#cloud-setup")); await __sleep(300);`],
      ["form", `await esc(); await form(); await pick("#auto-kind", "On a cloud event"); await __until(() => __q("#auto-cloud-about")); __q("#auto-cloud-about").scrollIntoView({ block: "center" });`],
    ].map(([shot, go]) => ({ name: "picture: cloud trigger " + shot, shot: "cloud-trigger-" + shot, cfg: { width: 1280, height: 900, cloud: { ...ON, triggers: [row("t-1", { last_event_at: 1798000000 })] },
      autos: [auto("mentions", "slack", "t-1")] }, body: axeScan + PICK + `${GO} await open("mentions"); ${go} await __sleep(300); return { ok: true, detail: "" };` })),
  ]
}
