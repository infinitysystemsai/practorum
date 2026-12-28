import { useCallback, useEffect, useState } from "react"
import { toast } from "sonner"
import { useConfirm } from "@/components/confirm-dialog"
import { CopyButton } from "@/components/markdown"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { errorText, toastError } from "@/lib/errors"
import { clock } from "@/lib/format"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { Row, Section } from "@/views/settings-view"

/** Sign in with a work email: the server finds the company by its domain, and the company's own page opens in the browser. */
export function CompanySignIn({ onStarted }: { onStarted: () => void }) {
  const [email, setEmail] = useState(""), [busy, setBusy] = useState(false), [err, setErr] = useState("")
  async function go() {
    setBusy(true); setErr("")
    try { await invoke("account_company_sign_in", { email }); onStarted() } catch (e) { setErr(errorText(e)) }
    setBusy(false)
  }
  return (
    <form className="flex flex-col gap-2 border-b px-4 py-3.5" onSubmit={(e) => { e.preventDefault(); go() }}>
      <Label htmlFor="company-email" className="text-sm">{t("Work email")}</Label>
      <div className="flex items-center gap-2">
        <Input id="company-email" type="email" value={email} onChange={(e) => setEmail(e.target.value)} placeholder="you@example.com" className="h-8 max-w-72" maxLength={254} autoFocus autoComplete="email" spellCheck={false} />
        <Button id="company-go" type="submit" size="sm" disabled={busy || !email.trim()}>{t("Continue")}</Button>
      </div>
      {err ? <p role="alert" id="company-error" className="text-xs text-destructive">{err}</p>
        : <p className="text-xs text-muted-foreground">{t("Your company's own sign-in page opens in your browser. It works when your company set it up in Practorum.")}</p>}
    </form>
  )
}

// practorum-cloud's sso.ts; the client secret never comes back
type Sso = { plan: boolean; redirect_uri: string; domain: string; record: { name: string; value: string } | null; proven: boolean
  issuer: string; client_id: string; has_secret: boolean; company_only: boolean; tried: { at: number; ok: boolean; note: string } | null
  scim?: { address: string; last_at: number | null; refused: { at: number; note: string } | null } | null }

function Copied({ id, label, text }: { id: string; label: string; text: string }) {
  return (
    <div className="flex items-center gap-2 text-xs"><span className="w-20 shrink-0 text-muted-foreground">{t(label)}</span>
      <code id={id} className="min-w-0 flex-1 rounded-md border bg-muted/40 px-2 py-1 font-mono break-all select-all">{text}</code>
      <CopyButton text={() => text} label={t("Copy {what}", { what: t(label) })} /></div>
  )
}

function Step({ n, title, done, children }: { n: number; title: string; done: boolean; children: React.ReactNode }) {
  return (
    <li className="flex flex-col gap-3 border-b px-4 py-3.5 last:border-0" data-step={n} data-done={done}>
      <div className="flex items-center gap-2 text-sm">{n}. {t(title)}{done && <Badge variant="secondary">{t("Done")}</Badge>}</div>
      {children}
    </li>
  )
}

/** SCIM: the provider adds and removes the members by itself (practorum-cloud's scim.ts). The token shows once, right after it was made. */
function Scim({ s, own, busy, act, ask, onChange }: { s: Sso; own: boolean; busy: boolean; act: (cmd: string) => Promise<unknown>; ask: (q: { title: string; description: string; confirm: string; run: () => unknown }) => void; onChange: () => void }) {
  const [token, setToken] = useState(""), on = s.scim
  const make = async () => { const made = await act("scim_token"); if (made) { setToken((made as { token: string }).token); onChange() } }
  const start = () => ask(on ? { title: t("Make a new token?"), confirm: t("Make a new token"), run: make, description: t("The token of now stops at once. Your provider adds and removes nobody until you give it the new one.") }
    : { title: t("Let your provider add and remove people?"), confirm: t("Turn on"), run: make,
      description: t("From now on only people whom your provider sends can sign in with the company. Who is signed in now stays for up to 30 days. Members from GitHub are not touched, and you keep {way} as your way in.", { way: own ? "the owner code" : "GitHub" }) })
  const end = () => ask({ title: t("Turn this off?"), confirm: t("Turn off"), run: async () => { if (await act("scim_off")) { setToken(""); onChange() } },
    description: t("Your provider adds and removes nobody any more: whoever it lets sign in takes a free seat again, and you remove people here by hand. Who is in the team stays, and who was removed stays out until you let them in.") })
  return (
    <>
      <p className="text-xs text-muted-foreground">{t("With SCIM your provider adds people before their first sign-in, and ends their access at once when they leave the company. The documentation has the steps for Okta and Microsoft Entra ID (docs/enterprise.md).")}</p>
      {on && <Copied id="scim-address" label="Address" text={on.address} />}
      {on && token && <div id="scim-new" className="flex flex-col gap-1.5"><Copied id="scim-token" label="Token" text={token} />
        <p role="status" className="text-xs">{t("Copy the token into your provider now. It is not shown again.")}</p></div>}
      {on && <p id="scim-last" className="text-xs text-muted-foreground">{on.last_at ? t("Your provider last called {time}.", { time: clock(on.last_at) }) : t("Your provider has not called yet.")}</p>}
      {on?.refused && <p id="scim-refused" className="text-xs text-destructive">{t("Last refusal, {time}:", { time: clock(on.refused.at) })} {on.refused.note}</p>}
      <div className="flex gap-2">
        {s.plan && <Button id="scim-token-new" size="sm" variant="outline" disabled={busy || !s.proven} onClick={start}>{on ? t("New token…") : t("Turn on…")}</Button>}
        {on && <Button id="scim-off" size="sm" variant="ghost" disabled={busy} onClick={end}>{t("Turn off…")}</Button>}
      </div>
    </>
  )
}

/** Settings → Account, for the owner of a team whose plan has it, or that still has it set after the plan lost it. */
/** `own`: on the company's own server, where the owner signs in with a code. */
export function CompanySettings({ own, onChange }: { own: boolean; onChange: () => void }) {
  const [s, setS] = useState<Sso | null>(null), [busy, setBusy] = useState(false), [why, setWhy] = useState("")
  const [domain, setDomain] = useState<string | null>(null), [form, setForm] = useState<{ issuer?: string; client_id?: string; secret?: string }>({})
  const [ask, dialog] = useConfirm("sso-confirm")
  const load = useCallback(() => { invoke<Sso | null>("sso_get").then(setS, () => {}) }, [])
  // the try ends in the browser: look again when the user comes back
  useEffect(() => { load(); window.addEventListener("focus", load); return () => window.removeEventListener("focus", load) }, [load])
  if (!s) return null

  /** One change; what the server refuses is said in the card, since the user has to act on it. */
  async function act(cmd: string, args?: Record<string, unknown>, done?: string) {
    setBusy(true); setWhy("")
    try {
      const now = await invoke<object | null>(cmd, args)
      if (now && "plan" in now) setS(now as Sso)
      else if (cmd.startsWith("scim_")) load()
      if (done) toast.success(done)
      return now || true
    } catch (e) { setWhy(errorText(e)); return false } finally { setBusy(false) }
  }
  const issuer = form.issuer ?? s.issuer, client = form.client_id ?? s.client_id, moved = issuer.trim() !== s.issuer || client.trim() !== s.client_id
  const saveDomain = async () => { if (await act("sso_save", { change: { domain: domain ?? s.domain } })) { setDomain(null); onChange() } }
  const saveProvider = async () => {
    if (await act("sso_save", { change: { issuer, client_id: client, client_secret: form.secret } }, t("Saved"))) { setForm({}); onChange() }
  }
  /** Asks first when people may be signed in through the settings as they are. */
  const warned = (run: () => Promise<void>) => s.proven && s.issuer ? ask({ title: t("Change the company sign-in?"), confirm: t("Change"), run,
    description: t("Everybody who signed in with the company is signed out and gives their seat back. They sign in again once the new settings work. Admins among them must be made admins again.") + (s.scim ? " " + t("SCIM is turned off, and needs a new token for the new provider.") : "") }) : run()
  const remove = () => ask({ title: t("Remove company sign-in?"), confirm: t("Remove"),
    description: t("Everybody who signed in with the company is signed out and gives their seat back. Members from GitHub count again. The domain is free for another team."),
    run: async () => { if (await act("sso_remove")) { setS(null); load(); onChange() } } })
  const setOnly = async (on: boolean) => { if (await act("sso_save", { change: { company_only: on } })) onChange() }
  const scim = <Scim s={s} own={own} busy={busy} act={act} ask={ask} onChange={onChange} />
  const only = (
    <Row label="Only company sign-in" htmlFor="sso-only" hint={s.plan ? `Members from GitHub get nothing of the team until they sign in with the company, and nobody is invited by GitHub name. You, the owner, keep ${own ? "the owner code" : "GitHub"} as the way in when your company's page does not work.`
      : "Still on: members from GitHub get nothing of the team. Turn it off to let them back in."}>
      <Switch id="sso-only" checked={s.company_only} disabled={busy || (!s.company_only && !(s.proven && s.tried?.ok))} onCheckedChange={(on) => on ? ask({
        title: t("Take only company sign-in?"), confirm: t("Turn on"), run: () => setOnly(true),
        description: t("Everybody who came with GitHub, except you, loses the team's plan and rules at once, until they sign in with the company. Their own projects and runs stay on their computer.") }) : setOnly(false)} />
    </Row>
  )

  return (
    <Section title="Company sign-in" description="People sign in with their work email, on your company's own page (OpenID Connect: Okta, Microsoft Entra ID, Google Workspace and others). A first sign-in takes a free seat."
      action={s.domain ? <Button id="sso-remove" size="sm" variant="ghost" disabled={busy} onClick={remove}>{t("Remove…")}</Button> : undefined}>
      {why && <p role="alert" id="sso-error" className="text-sm text-destructive">{why}</p>}
      {!s.plan && <p id="sso-ended" className="text-sm">{t("Your plan does not have company sign-in any more. Nobody can sign in this way, and who did keeps their account and gets nothing of the team.")}</p>}
      {!s.plan ? (s.company_only || s.scim) && <div className="divide-y rounded-lg border bg-card">{s.company_only && only}{s.scim && <div id="scim" className="flex flex-col gap-3 px-4 py-3.5">{scim}</div>}</div> : (
        <ol id="sso" className="flex flex-col rounded-lg border bg-card">
          <Step n={1} title="Prove your company's domain" done={s.proven}>
            <form className="flex items-center gap-2" onSubmit={(e) => { e.preventDefault(); warned(saveDomain) }}>
              <Input id="sso-domain" value={domain ?? s.domain} onChange={(e) => setDomain(e.target.value)} placeholder="example.com" aria-label={t("Domain of your work emails")} className="h-8 max-w-60 font-mono text-xs" spellCheck={false} autoComplete="off" maxLength={253} />
              <Button id="sso-domain-save" type="submit" size="sm" variant="outline" disabled={busy || !(domain ?? "").trim() || domain === s.domain}>{t("Save")}</Button>
            </form>
            {s.record && !s.proven && <div id="sso-record" className="flex flex-col gap-1.5">
              <p className="text-xs text-muted-foreground">{t("Add this TXT record where your company manages its DNS, then check it. Keep it there.")}</p>
              <Copied id="sso-record-name" label="Name" text={s.record.name} />
              <Copied id="sso-record-value" label="Value" text={s.record.value} />
              <Button id="sso-check" className="self-start" size="sm" disabled={busy} onClick={() => act("sso_check_domain", undefined, t("The domain is yours"))}>{t("Check the record")}</Button>
            </div>}
          </Step>
          {s.domain && <Step n={2} title="Connect your sign-in provider" done={!!s.issuer && s.has_secret}>
            <p className="text-xs text-muted-foreground">{t("Make a web application (OpenID Connect, authorization code) at your provider with this redirect address, then copy its three values here. The documentation has the steps for each provider (docs/enterprise.md).")}</p>
            <Copied id="sso-redirect" label="Redirect" text={s.redirect_uri} />
            <form className="flex flex-col gap-2" onSubmit={(e) => { e.preventDefault(); if (moved) warned(saveProvider); else saveProvider() }}>
              {([["issuer", "Issuer", issuer, "https://example.okta.com"], ["client_id", "Client ID", client, ""], ["secret", "Client secret", form.secret ?? "", !s.has_secret ? "" : moved ? "Type the secret of this client" : "Saved. Type a new one to change it"]] as const).map(([k, label, value, hint]) => (
                <div key={k} className="flex items-center gap-2"><Label htmlFor={"sso-" + k} className="w-20 shrink-0 text-xs text-muted-foreground">{t(label)}</Label>
                  <Input id={"sso-" + k} type={k === "secret" ? "password" : "text"} value={value} placeholder={t(hint)} onChange={(e) => setForm({ ...form, [k]: e.target.value })}
                    className="h-8 font-mono text-xs" spellCheck={false} autoComplete="off" maxLength={k === "secret" ? 1024 : 300} /></div>))}
              <Button id="sso-save" type="submit" className="self-start" size="sm" variant="outline" disabled={busy || !issuer.trim() || !client.trim() || !form.secret}>{t("Save")}</Button>
            </form>
          </Step>}
          {!!s.issuer && <Step n={3} title="Try it" done={!!s.tried?.ok}>
            <p className="text-xs text-muted-foreground">{t("Opens your company's page in the browser and checks everything, without an account or a seat. Come back here for the result.")}</p>
            {s.tried && <p id="sso-tried" role="status" className={"text-xs " + (s.tried.ok ? "" : "text-destructive")}>{s.tried.ok ? t("It works: your provider named {email}.", { email: s.tried.note }) : t("It did not work.") + " " + s.tried.note}</p>}
            <Button id="sso-try" className="self-start" size="sm" variant="outline" disabled={busy} onClick={() => act("sso_try")}>{t("Try it")}</Button>
          </Step>}
          {!!s.issuer && <Step n={4} title="Let your provider add and remove people (optional)" done={!!s.scim?.last_at}>{scim}</Step>}
          {!!s.issuer && <li>{only}</li>}
        </ol>
      )}
      {dialog}
    </Section>
  )
}

/** Company accounts that were removed from the team: each stays out until somebody lets it in again. */
export function RemovedPeople({ people, onChange }: { people: { id: string; login: string }[]; onChange: () => void }) {
  const [busy, setBusy] = useState(false)
  async function letIn(p: { id: string; login: string }) {
    setBusy(true)
    try { await invoke("team_let_in", { account: p.id }); toast.success(t("{name} can sign in again", { name: p.login })) } catch (e) { toastError(e, t("Could not let them in")) }
    setBusy(false); onChange()
  }
  return (
    <details id="team-removed" className="text-sm"><summary className="cursor-pointer text-xs text-muted-foreground">{t("Removed people who came with the company sign-in ({n})", { n: people.length })}</summary>
      <ul className="mt-2 flex flex-col rounded-lg border bg-card">{people.map((p) => (
        <li key={p.id} data-login={p.login} className="flex min-h-11 items-center gap-2 border-b px-4 py-2 last:border-0"><span className="flex-1 font-mono">{p.login}</span>
          <Button className="team-let-in" size="sm" variant="ghost" disabled={busy} aria-label={t("Let {name} sign in again", { name: p.login })} onClick={() => letIn(p)}>{t("Let in again")}</Button></li>))}</ul>
    </details>
  )
}
