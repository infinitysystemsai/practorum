import { useCallback, useEffect, useState } from "react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Switch } from "@/components/ui/switch"
import { t, tn } from "@/lib/i18n"
import { isManaged, useManaged } from "@/lib/managed"
import { invoke, onEvent } from "@/lib/tauri"
import { errorText, toastError } from "@/lib/errors"
import { shownName } from "@/lib/team"
import { Row, Section, Seg } from "@/views/settings-view"
import { ManagedNote } from "@/components/managed-note"
import { TeamRules } from "@/views/team-rules"
import { TeamInvites, TeamMembers } from "@/views/team-settings"
import { SyncSettings } from "@/views/sync-settings"
import { AuditExport } from "@/views/audit-export"
import { CompanySettings, CompanySignIn } from "@/views/company-settings"

// account.rs: the plan and entitlements come from the server's signed token, checked in the core
type Org = { id: string; name: string; role: "owner" | "admin" | "member"; seats: number; sso?: boolean }
/** `billing`: this account pays for a plan, also after a payment that failed. `company`: signed in through a company, which pays. `companyWanted`: the team that takes only that, and this account is from GitHub. */
export type Account = { signedIn: boolean; signingIn: boolean; login: string | null; company?: boolean; companyWanted?: string | null; org: Org | null; invites?: Invite[] | null
  plan: "free" | "pro" | "team" | "enterprise"; entitlements: string[]; relay: "off" | "connecting" | "connected"; paidOpen: boolean; billing?: boolean | null; ownServer?: OwnServer | null }
/** The company's own server (docs/self-hosting.md): no billing. `licence` is only for who manages the team. */
type OwnServer = { phone?: string; github?: boolean; licence?: { ok: boolean; note: string; seats?: number; end?: string } }
export type Invite = { org: string; name: string; by: string }
type Telemetry = { on: boolean; report: Record<string, string | number> }

const PLAN_NAMES: Record<Account["plan"], string> = { free: "Free", pro: "Pro", team: "Team", enterprise: "Enterprise" }
const PLANS: [plan: "pro" | "team", name: string, price: Record<"month" | "year", string>, what: string][] = [
  ["pro", "Pro", { month: "$10 a month", year: "$96 a year" },
   "Approve plans and watch runs from your phone or the web, notifications, sync across machines and cloud triggers."],
  ["team", "Team", { month: "$30 a seat a month", year: "$288 a seat a year" },
   "Everything in Pro and one bill for the team: shared policies, a record of each merge, shared skills and roles."],
]
const RELAY: Record<Account["relay"], string> = { off: "Off", connecting: "Connecting", connected: "Connected" }

/** Settings → Account: sign-in with GitHub or a company, the plan and its billing, team seats, and the opt-in usage counts. */
export function AccountSettings() {
  const [a, setA] = useState<Account | null>(null), [err, setErr] = useState("")
  const [period, setPeriod] = useState<"year" | "month">("year")
  const [busy, setBusy] = useState(""), [work, setWork] = useState(false)
  const load = useCallback(async () => {
    try { setA(await invoke<Account | null>("account_status")) } catch { /* the core answers below */ }
    try { setA(await invoke<Account | null>("account_refresh")); setErr("") } catch (e) { setErr(errorText(e)) }
  }, [])
  useEffect(() => { load() }, [load])
  useEffect(() => onEvent<{ ok?: boolean; error?: string }>("account", (p) => {
    if (p.error) toast.error(t("Could not sign in"), { description: p.error }); else toast.success(t("Signed in"))
    load()
  }), [load])

  async function act(id: string, cmd: string, args?: Record<string, unknown>, fail = "Something went wrong") {
    setBusy(id)
    try { await invoke(cmd, args) } catch (e) { toastError(e, t(fail)); load() }   // a session the server ended signs out
    setBusy("")
  }
  async function signIn() {
    await act("sign-in", "account_sign_in", undefined, "Could not start the sign-in")
    await started()
  }
  async function companySignIn() {   // the organization set the domain on this computer: there is no email to ask for
    await act("sign-in", "account_company_sign_in", { email: domain }, "Could not start the sign-in")
    await started()
  }
  async function started() { setWork(false); setA(await invoke<Account | null>("account_status").catch(() => null)) }
  async function cancel() { await invoke("account_cancel_sign_in"); setA(a && { ...a, signingIn: false }) }
  async function signOut() {
    try { setA(await invoke<Account | null>("account_sign_out")); toast.success(t("Signed out")) } catch (e) { toastError(e, t("Could not sign out")) }
  }

  async function signOutPhones() {
    setBusy("phones")
    try { await invoke("account_sign_out_phones"); toast.success(t("All phones are signed out")) } catch (e) { toastError(e, t("Could not sign out the phones")); load() }
    setBusy("")
  }

  const { values } = useManaged(), companyOnly = isManaged("RequireCompanySignIn"), domain = values.CompanyDomain ? String(values.CompanyDomain) : ""   // the core refuses the sign-in with GitHub then
  const plan = a?.signedIn ? a.plan : "free", own = a?.ownServer
  return (
    <div className="flex flex-col gap-10">
      <Section title="Account" description={own ? "Practorum works fully without an account. This computer uses your company's own server." : "Practorum works fully without an account. An account adds Pro or Team on top."}>
        {err && <p role="alert" id="account-error" className="text-sm text-muted-foreground">{t("Could not reach Practorum. Showing the last known plan.")} ({err})</p>}
        <div id="account" className="rounded-lg border bg-card" data-plan={plan}>
          <ManagedNote k="RequireCompanySignIn" className="border-b px-4 py-2" />
          {!a?.signedIn && !a?.signingIn && (
            <Row label="Not signed in" vars={{ domain }} hint={companyOnly ? (domain ? "Sign in here only with your {domain} account." : undefined)
              : own ? "Sign in with your work email. Whoever set up the server signs in with a code: choose Other ways to sign in."
              : "Sign in with your GitHub account to upgrade or use your plan on this computer, or with your work email when your company uses Practorum."}>
              <div className="flex flex-col gap-2">
                {!companyOnly && <Button id="account-sign-in" size="sm" disabled={busy === "sign-in"} onClick={signIn}>{t(own ? "Other ways to sign in" : "Sign in with GitHub")}</Button>}
                {domain ? <Button id="account-company" size="sm" variant={companyOnly ? "default" : "outline"} disabled={busy === "sign-in"} onClick={companySignIn}>{t("Sign in with your company")}</Button>
                  : <Button id="account-company" size="sm" variant="outline" aria-expanded={work} onClick={() => setWork(!work)}>{t("Sign in with your company")}</Button>}
              </div>
            </Row>
          )}
          {!a?.signedIn && !a?.signingIn && work && <CompanySignIn onStarted={started} />}
          {!a?.signedIn && a?.signingIn && (
            <Row label="Finish signing in in your browser" hint="Practorum opens again when you are done.">
              <Button id="account-cancel" size="sm" variant="ghost" onClick={cancel}>{t("Cancel")}</Button>
            </Row>
          )}
          {a?.signedIn && (
            <Row label="Signed in as {login}" vars={{ login: a.login ? shownName(a.login) : t("your GitHub account") }} hint={a.company ? "Through your company. This account is in its team only." : undefined}>
              <Button id="account-sign-out" size="sm" variant="outline" onClick={signOut}>{t("Sign out")}</Button>
            </Row>
          )}
          {a?.signedIn && a.company && !a.org && <Row label="Your company's plan gives this account no seat now" hint="Ask the owner of its Practorum team. Your projects and runs on this computer stay.">{null}</Row>}
          {a?.signedIn && a.companyWanted && <Row label="The team {team} takes only company sign-in" vars={{ team: a.companyWanted }}
            hint="This account gets nothing of the team until then. Sign out, then choose Sign in with your company. Your projects and runs on this computer stay.">{null}</Row>}
          <Row label="Plan" hint={plan === "free" ? "Everything on this computer: runs, checks, merges, automations." : undefined}>
            <div className="flex items-center gap-2">
              <Badge id="account-plan" variant={plan === "free" ? "outline" : "secondary"}>{t(PLAN_NAMES[plan])}</Badge>
              {a?.signedIn && (a.billing ?? plan !== "free") && !a.company && !own && <Button id="account-portal" size="sm" variant="outline" disabled={busy === "portal"}
                onClick={() => act("portal", "account_portal", undefined, "Could not open billing")}>{t("Manage billing")}</Button>}
            </div>
          </Row>
          {a?.signedIn && own?.licence && (
            <Row label={own.licence.ok ? "Licence until {end}" : "The licence does not count"} vars={{ end: own.licence.end ?? "" }} hint={own.licence.note || undefined}>
              {own.licence.ok && <span id="account-licence" className="text-sm text-muted-foreground">{tn(own.licence.seats ?? 0, "{n} seat", "{n} seats")}</span>}
            </Row>
          )}
          {a?.signedIn && a.entitlements.includes("relay") && (
            <Row label="Phone and web approvals" vars={{ page: own?.phone?.replace("https://", "") ?? "app.practorum.com" }} hint={a.company || own
              ? "Open {page} on your phone to approve plans and merges while this app runs. Lost a phone? Sign out all phones here, and tell your company, or it can sign in again."
              : "Open {page} on your phone to approve plans and merges while this app runs. Lost a phone? Sign out all phones here, and end its session on github.com too, or it can sign in again."}>
              <div className="flex items-center gap-2">
                <span id="account-relay" className="text-sm text-muted-foreground">{t(RELAY[a.relay] || "Off")}</span>
                <Button id="account-sign-out-phones" size="sm" variant="outline" disabled={busy === "phones"} onClick={signOutPhones}>{t("Sign out phones")}</Button>
              </div>
            </Row>
          )}
        </div>
      </Section>

      {a?.signedIn && <SyncSettings entitled={a.entitlements.includes("sync")} />}

      {a?.signedIn && a.paidOpen && plan === "free" && !a.company && (
        <Section title="Upgrade" action={<Seg id="account-interval" label="Billing period" value={period}
          options={[["year", "Yearly (20% off)"], ["month", "Monthly"]]} onChange={(v) => setPeriod(v as "year" | "month")} />}>
          <div className="grid gap-3 sm:grid-cols-2">
            {PLANS.map(([id, name, price, what]) => (
              <div key={id} className="flex flex-col gap-2 rounded-lg border bg-card p-4">
                <div className="flex items-baseline justify-between gap-2"><span className="text-sm font-medium">{t(name)}</span>
                  <span className="text-xs text-muted-foreground">{t(price[period])}</span></div>
                <p className="flex-1 text-xs text-muted-foreground">{t(what)}</p>
                <Button id={"account-upgrade-" + id} size="sm" disabled={busy === id}
                  onClick={() => act(id, "account_checkout", { plan: id, interval: period }, "Could not open checkout")}>{t("Get {name}", { name: t(name) })}</Button>
              </div>
            ))}
          </div>
          <p className="text-xs text-muted-foreground">{t("Checkout opens in your browser. New to this plan? The first 14 days are free.")}</p>
        </Section>
      )}

      {a?.signedIn && !!a.invites?.length && <TeamInvites invites={a.invites} org={a.org} onAnswer={load} />}

      {a?.signedIn && a.org && (a.org.role === "owner" || a.entitlements.includes("roles")) && (
        <TeamMembers org={a.org} own={own} roles={a.entitlements.includes("roles")} onLeft={a.company ? signOut : load} />
      )}
      {a?.signedIn && a.org?.role === "owner" && a.org.sso && <CompanySettings own={!!own} onChange={load} />}
      {a?.signedIn && a.org && a.org.role !== "member" && a.entitlements.includes("audit_export") && <AuditExport owner={a.org.role === "owner"} />}
      {a && <TeamRules signedIn={a.signedIn} loaded={a} manages={a.entitlements.includes("team_policies") && !!a.org && a.org.role !== "member"} />}

      {a && !own && <UsageData />}
    </div>
  )
}

function UsageData() {
  const [tel, setTel] = useState<Telemetry | null>(null)
  useEffect(() => { invoke<Telemetry | null>("telemetry_get").then(setTel, () => setTel(null)) }, [])
  async function set(on: boolean) {
    try { setTel(await invoke<Telemetry>("telemetry_set", { on })) } catch (e) { toastError(e, t("Could not save it")) }
  }
  return (
    <Section title="Usage data" description="Off unless you turn it on. Practorum works the same either way, with or without an account.">
      <div className="rounded-lg border bg-card">
        <Row label="Send weekly usage counts" htmlFor="telemetry-on"
          hint="Once a week: a random ID made on this computer, your OS, the app version, the week, how many runs you started and how many changes merged after their checks passed. Never code, prompts, file or repo names, or your account.">
          <Switch id="telemetry-on" checked={!!tel?.on} onCheckedChange={set} />
        </Row>
      </div>
      {tel?.report && <div className="flex flex-col gap-1.5">
        <span className="text-xs text-muted-foreground">{t(tel.on ? "The next report, exactly as sent:" : "What would be sent:")}</span>
        <pre id="telemetry-report" className="overflow-x-auto rounded-md border bg-muted/40 px-3 py-2 font-mono text-xs">{JSON.stringify(tel.report, null, 2)}</pre>
      </div>}
    </Section>
  )
}
