// Settings → Account → Audit export and the lines of this computer in Diagnostics (audit-export.tsx, audit.rs). cfg.audit: what
// audit_get gives, cfg.own: what audit_status gives; the fake core changes the first as the server does.
import { as, TO_ACCOUNT } from "./team.mjs";

export const stub = `
    case "audit_get": if (!cfg.audit) throw "The audit export needs the Enterprise plan."; return cfg.audit;
    case "audit_save": { const c = args.change;
      if (!c.address.startsWith("https://")) throw "The address must be an https address with a public host name.";
      return cfg.audit = { ...cfg.audit, address: c.address, header: "header" in c ? c.header.split(":")[0] : cfg.audit.header, ok_at: 1798000000, error: null, waiting: 0 }; }
    case "audit_remove": cfg.audit = { ...cfg.audit, address: "", header: "" }; return null;
    case "audit_download": if (cfg.noDownload) throw "Could not reach Practorum: timeout"; return "/Users/me/Downloads/practorum-audit-1." + args.format;
    case "audit_status": return cfg.own || null;
`;

const HAS = ["roles", "audit_export"];
const NONE = { lines: 12, oldest: 1797000000, address: "", header: "", waiting: 0, skipped: 0, ok_at: null, error: null };

export default (h) => [
  { name: "audit export: an owner downloads a range, sends the lines on and sees when that fails", cfg: { account: as("ann", "owner", HAS), audit: NONE }, body: `
    ${TO_ACCOUNT} const r = {};
    await __until(() => __q("#audit-jsonl")); r.kept = text("#audit-kept").includes("12 lines since") && !__q("#audit-state") && !__q("#audit-stop");
    __set(__q("#audit-from"), "2026-12-01"); __set(__q("#audit-to"), "2026-12-02"); __click("#audit-csv"); await __until(() => __count("audit_download") === 1);
    const d = last("audit_download"); r.range = d.format === "csv" && d.to - d.from === 2 * 86400 - 1 && d.from === new Date("2026-12-01T00:00:00").getTime() / 1000;
    __set(__q("#audit-to"), "2026-11-01"); r.wrongWay = !!await __until(() => __q("#audit-csv").disabled && __q("#audit-jsonl").disabled); __set(__q("#audit-to"), "2026-12-02");
    r.empty = __q("#audit-save").disabled; __set(__q("#audit-address"), "http://logs.acme.com"); await __until(() => !__q("#audit-save").disabled); __click("#audit-save");
    r.refused = !!await __until(() => text("#audit-problem").includes("https address")) && __q("#audit-address").value === "http://logs.acme.com";
    __set(__q("#audit-address"), "https://logs.acme.com/in"); __set(__q("#audit-header"), "Authorization: Splunk abc"); __click("#audit-save");
    r.saved = !!await __until(() => text("#audit-state").includes("last took a line on")) && last("audit_save").change.header === "Authorization: Splunk abc" && !__q("#audit-problem");
    r.secret = __q("#audit-header").type === "password" && __q("#audit-header").value === "" && __q("#audit-header").placeholder.startsWith("Authorization: kept");
    __cfg.audit = { ...__cfg.audit, waiting: 7, skipped: 3, error: { at: 1798000100, note: "The address answered HTTP 403." } }; dispatchEvent(new Event("focus"));
    r.fails = !!await __until(() => text("#audit-state").includes("The address answered HTTP 403.")) && text("#audit-state").includes("7 lines wait") && text("#audit-state").includes("3 lines were not sent");
    __click("#audit-stop"); await __until(() => __q("#audit-confirm")); r.asks = __count("audit_remove") === 0; __click("#audit-confirm-yes");
    r.stopped = !!await __until(() => __count("audit_remove") === 1 && !__q("#audit-state"));
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },
  { name: "audit export: an admin sees and downloads but does not set the address, a member and a team without it do not even ask the server", cfg: { account: as("bob", "admin", HAS), audit: { ...NONE, address: "https://logs.acme.com/in", waiting: 2 }, noDownload: true }, body: `
    ${TO_ACCOUNT} const r = {};
    await __until(() => __q("#audit-jsonl")); __click("#audit-jsonl"); r.says = !!await __until(() => text("#audit-problem").includes("Could not reach Practorum"));
    r.reads = text("#audit-owner").includes("They go to https://logs.acme.com/in. Only the team's owner") && text("#audit-state").includes("2 lines wait") && !__q("#audit-address") && !__q("#audit-save") && !__q("#audit-stop");
    const n = __count("audit_get");
    for (const [k, a] of Object.entries({ member: ${JSON.stringify(as("cid", "member", HAS))}, plan: ${JSON.stringify(as("ann", "owner", ["roles"]))} })) {
      __cfg.account = a; __click('[data-tab="general"]'); await __until(() => __q("#set-budget-usd")); __click('[data-tab="account"]'); await __until(() => __q("#telemetry-on"));
      await __sleep(100); r[k] = !__q("#audit-export");
    }
    r.quiet = __count("audit_get") === n;
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },
  { name: "audit lines: Diagnostics says how many wait and what went wrong, only where the organization wants them", cfg: { own: { waiting: 4, lost: 2, ok_at: null, error: "The address answered HTTP 500.", error_at: 1798000000 } }, body: `
    __click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="diagnostics"]')); __click('[data-tab="diagnostics"]'); await __until(() => __q("#diag-audit"));
    const text = (s) => (__q(s) || {}).textContent || "", r = {};
    r.waiting = text("#diag-audit-waiting") === "4"; r.lost = text("#diag-audit-lost") === "2"; r.never = text("#diag-audit-ok") === "Never"; r.error = text("#diag-audit-error").includes("HTTP 500");
    __cfg.own = null; dispatchEvent(new Event("focus")); r.none = !!await __until(() => !__q("#diag-audit"));
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },
];
