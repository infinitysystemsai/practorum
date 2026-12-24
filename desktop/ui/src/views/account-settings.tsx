import { useCallback, useEffect, useState } from "react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Switch } from "@/components/ui/switch"
import { t } from "@/lib/i18n"
import { isManaged, useManaged } from "@/lib/managed"
import { invoke, onEvent } from "@/lib/tauri"
import { errorText, toastError } from "@/lib/errors"
import { Row, Section, Seg } from "@/views/settings-view"
import { ManagedNote } from "@/components/managed-note"
import { TeamRules } from "@/views/team-rules"
import { TeamInvites, TeamMembers } from "@/views/team-settings"
import { SyncSettings } from "@/views/sync-settings"

// account.rs: the plan and entitlements come from the server's signed token, checked in the core
type Org = { id: string; name: string; role: "owner" | "admin" | "member"; seats: number }
export type Account = { signedIn: boolean; signingIn: boolean; login: string | null; org: Org | null; invites?: Invite[] | null
  plan: "free" | "pro" | "team" | "enterprise"; entitlements: string[]; relay: "off" | "connecting" | "connected"; paidOpen: boolean }
export type Invite = { org: string; name: string; by: string }
type Telemetry = { on: boolean; report: Record<string, string | number> }

const PLAN_NAMES: Record<Account["plan"], string> = { free: "Free", pro: "Pro", team: "Team", enterprise: "Enterprise" }
const PLANS: [plan: "pro" | "team", name: string, price: Record<"month" | "year", string>, what: string][] = [
  ["pro", "Pro", { month: "$10 a month", year: "$96 a year" },
   "Server features (coming soon): approve plans and watch runs from your phone or the web, push and email notifications, sync across machines and cloud triggers."],
  ["team", "Team", { month: "$50 a seat a month", year: "$480 a seat a year" },
   "Everything in Pro and one bill for the team. Team features (coming soon): shared policies, a record of each merge, shared skills and roles."],
]
const RELAY: Record<Account["relay"], string> = { off: "Off", connecting: "Connecting", connected: "Connected" }

/** Settings → Account: sign-in with GitHub, the plan and its billing, team seats, and the opt-in usage counts. */
export function AccountSettings() {
  const [a, setA] = useState<Account | null>(null), [err, setErr] = useState("")
  const [period, setPeriod] = useState<"year" | "month">("year")
  const [busy, setBusy] = useState("")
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
    setA(await invoke<Account | null>("account_status").catch(() => null))
  }
  async function cancel() { await invoke("account_cancel_sign_in"); setA(a && { ...a, signingIn: false }) }
  async function signOut() {
    try { setA(await invoke<Account | null>("account_sign_out")); toast.success(t("Signed out")) } catch (e) { toastError(e, t("Could not sign out")) }
  }

  async function signOutPhones() {
    setBusy("phones")
    try { await invoke("account_sign_out_phones"); toast.success(t("All phones are signed out")) } catch (e) { toastError(e, t("Could not sign out the phones")); load() }
    setBusy("")
  }

  const { values } = useManaged(), companyOnly = isManaged("RequireCompanySignIn")   // the core refuses the sign-in with GitHub then
  const plan = a?.signedIn ? a.plan : "free"
  return (
    <div className="flex flex-col gap-10">
      <Section title="Account" description="Practorum works fully without an account. An account adds Pro or Team on top.">
        {err && <p role="alert" id="account-error" className="text-sm text-muted-foreground">{t("Could not reach Practorum. Showing the last known plan.")} ({err})</p>}
        <div id="account" className="rounded-lg border bg-card" data-plan={plan}>
          <ManagedNote k="RequireCompanySignIn" className="border-b px-4 py-2" />
          {!a?.signedIn && !a?.signingIn && companyOnly && (
            <Row label="Not signed in" hint={values.CompanyDomain ? "Sign in here only with your {domain} account." : undefined} vars={{ domain: String(values.CompanyDomain) }}>{null}</Row>
          )}
          {!a?.signedIn && !a?.signingIn && !companyOnly && (
            <Row label="Not signed in" hint="Sign in with your GitHub account to upgrade or use your plan on this computer.">
              <Button id="account-sign-in" size="sm" disabled={busy === "sign-in"} onClick={signIn}>{t("Sign in with GitHub")}</Button>
            </Row>
          )}
          {!a?.signedIn && a?.signingIn && (
            <Row label="Finish signing in in your browser" hint="Practorum opens again when you are done.">
              <Button id="account-cancel" size="sm" variant="ghost" onClick={cancel}>{t("Cancel")}</Button>
            </Row>
          )}
          {a?.signedIn && (
            <Row label="Signed in as {login}" vars={{ login: a.login ? "@" + a.login : t("your GitHub account") }}>
              <Button id="account-sign-out" size="sm" variant="outline" onClick={signOut}>{t("Sign out")}</Button>
            </Row>
          )}
          <Row label="Plan" hint={plan === "free" ? "Everything on this computer: runs, checks, merges, automations." : undefined}>
            <div className="flex items-center gap-2">
              <Badge id="account-plan" variant={plan === "free" ? "outline" : "secondary"}>{t(PLAN_NAMES[plan])}</Badge>
              {a?.signedIn && plan !== "free" && <Button id="account-portal" size="sm" variant="outline" disabled={busy === "portal"}
                onClick={() => act("portal", "account_portal", undefined, "Could not open billing")}>{t("Manage billing")}</Button>}
            </div>
          </Row>
          {a?.signedIn && a.entitlements.includes("relay") && (
            <Row label="Phone and web approvals" hint="Open app.practorum.com on your phone to approve plans and merges while this app runs. Lost a phone? Sign out all phones here, and end its session on github.com too, or it can sign in again.">
              <div className="flex items-center gap-2">
                <span id="account-relay" className="text-sm text-muted-foreground">{t(RELAY[a.relay] || "Off")}</span>
                <Button id="account-sign-out-phones" size="sm" variant="outline" disabled={busy === "phones"} onClick={signOutPhones}>{t("Sign out phones")}</Button>
              </div>
            </Row>
          )}
        </div>
      </Section>

      {a?.signedIn && <SyncSettings entitled={a.entitlements.includes("sync")} />}

      {a?.signedIn && a.paidOpen && plan === "free" && (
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
          <p className="text-xs text-muted-foreground">{t("Checkout opens in your browser. The first 14 days are free.")}</p>
        </Section>
      )}

      {a?.signedIn && !!a.invites?.length && <TeamInvites invites={a.invites} org={a.org} onAnswer={load} />}

      {a?.signedIn && a.org && (a.org.role === "owner" || a.entitlements.includes("roles")) && (
        <TeamMembers org={a.org} roles={a.entitlements.includes("roles")} onLeft={load} />
      )}
      {a && <TeamRules signedIn={a.signedIn} loaded={a} manages={a.entitlements.includes("team_policies") && !!a.org && a.org.role !== "member"} />}

      <UsageData />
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
