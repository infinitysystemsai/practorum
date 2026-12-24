import { useCallback, useEffect, useState } from "react"
import { toast } from "sonner"
import { useConfirm } from "@/components/confirm-dialog"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { errorText } from "@/lib/errors"
import { locale, t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { Row, Section } from "@/views/settings-view"

// practorum-cloud's audit.ts; of the header only its name comes back
type Audit = { lines: number; oldest: number | null; address: string; header: string; waiting: number; skipped: number; ok_at: number | null; error: { at: number; note: string } | null }
// audit.rs: this computer's own lines
type Own = { waiting: number; lost: number; ok_at: number | null; error: string; error_at: number | null }

const at = (secs: number) => new Date(secs * 1000).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" })
/** A day as a date input holds it, in the user's own time. */
const day = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`
const secs = (date: string, time: string) => Math.floor(new Date(`${date}T${time}`).getTime() / 1000)
const DAY = 86400_000

/** Settings → Account, for the owner and the admins of a team whose plan has the audit export. Only the owner sets where the lines go. */
export function AuditExport({ owner }: { owner: boolean }) {
  const [a, setA] = useState<Audit | null>(null), [busy, setBusy] = useState(""), [why, setWhy] = useState("")
  const [from, setFrom] = useState(() => day(new Date(Date.now() - 30 * DAY))), [to, setTo] = useState(() => day(new Date()))
  const [address, setAddress] = useState<string | null>(null), [header, setHeader] = useState("")
  const [ask, dialog] = useConfirm("audit-confirm")
  const load = useCallback(() => { invoke<Audit | null>("audit_get").then((x) => { setA(x); setWhy("") }, (e) => setWhy(errorText(e))) }, [])
  useEffect(() => { load(); window.addEventListener("focus", load); return () => window.removeEventListener("focus", load) }, [load])

  /** One call; what the server refuses is said in the card, since the user has to act on it. */
  async function act<T>(cmd: string, args?: Record<string, unknown>) {
    setBusy(cmd); setWhy("")
    try { return { got: await invoke<T>(cmd, args) } } catch (e) { setWhy(errorText(e)); return null } finally { setBusy("") }
  }
  async function download(format: "jsonl" | "csv") {
    const r = await act<string>("audit_download", { format, from: secs(from, "00:00:00"), to: secs(to, "23:59:59") })
    if (r) { toast.success(t("Saved in Downloads")); load() }
  }
  async function save(change: { address: string; header?: string }) {
    const r = await act<Audit>("audit_save", { change })
    if (r) { setA(r.got); setAddress(null); setHeader("") }
  }
  const remove = () => ask({ title: t("Stop sending the audit lines?"), confirm: t("Stop sending"),
    description: t("The address gets one last line that says so. The lines stay here and can still be downloaded."),
    run: async () => { if (await act("audit_remove")) load() } })
  const range = from && to && from <= to, shown = address ?? a?.address ?? ""
  return (
    <Section title="Audit export" description="Who signed in, joined or left, and who changed roles, rules, sign-in and triggers. Lines are kept for 400 days, and nobody can change or delete one before.">
      <div id="audit-export" className="rounded-lg border bg-card">
        {why && <p role="alert" id="audit-problem" className="border-b px-4 py-3.5 text-sm text-destructive">{why}</p>}
        {a && <>
          <div className="flex flex-col gap-3 border-b px-4 py-3.5">
            <div className="text-sm">{t("Download")}</div>
            <div className="flex flex-wrap items-end gap-2">
              <div className="flex flex-col gap-1"><Label htmlFor="audit-from" className="text-xs">{t("From")}</Label>
                <Input id="audit-from" type="date" className="h-8 w-40" value={from} max={to} onChange={(e) => setFrom(e.target.value)} /></div>
              <div className="flex flex-col gap-1"><Label htmlFor="audit-to" className="text-xs">{t("To")}</Label>
                <Input id="audit-to" type="date" className="h-8 w-40" value={to} min={from} onChange={(e) => setTo(e.target.value)} /></div>
              <Button id="audit-jsonl" size="sm" variant="outline" disabled={!!busy || !range} onClick={() => download("jsonl")}>JSONL</Button>
              <Button id="audit-csv" size="sm" variant="outline" disabled={!!busy || !range} onClick={() => download("csv")}>CSV</Button>
            </div>
            <p id="audit-kept" className="text-xs text-muted-foreground">{a.oldest ? t("{n} lines since {time}. A download is written as a line too.", { n: a.lines, time: at(a.oldest) }) : t("There are no lines yet.")}</p>
          </div>
          <form className="flex flex-col gap-3 px-4 py-3.5" onSubmit={(e) => { e.preventDefault(); if (owner) save({ address: shown, ...(header ? { header } : {}) }) }}>
            <div className="text-sm">{t("Send them on")}</div>
            <p className="text-xs text-muted-foreground">{t("Each new line also goes to an https address of your company, such as a log collector. Lines from before stay here.")}</p>
            {!owner && <p id="audit-owner" className="text-xs">{a.address ? t("They go to {address}. Only the team's owner can change that.", { address: a.address }) : t("They go nowhere yet. Only the team's owner can set an address.")}</p>}
            {owner && <>
            <div className="flex flex-col gap-1"><Label htmlFor="audit-address" className="text-xs">{t("Address")}</Label>
              <Input id="audit-address" className="h-8" value={shown} maxLength={500} placeholder="https://logs.example.com/practorum" spellCheck={false} onChange={(e) => setAddress(e.target.value)} /></div>
            <div className="flex flex-col gap-1"><Label htmlFor="audit-header" className="text-xs">{t("Header")}</Label>
              <Input id="audit-header" className="h-8" type="password" autoComplete="off" value={header} maxLength={2100} onChange={(e) => setHeader(e.target.value)}
                placeholder={a.header ? t("{name}: kept, write a new one to change it", { name: a.header }) : "Authorization: Bearer …"} /></div>
            <div className="flex flex-wrap gap-2">
              <Button id="audit-save" type="submit" size="sm" disabled={!!busy || !shown.trim() || (shown === a.address && !header)}>{t("Save and send a line")}</Button>
              {a.address && a.header && <Button id="audit-no-header" type="button" size="sm" variant="outline" disabled={!!busy} onClick={() => save({ address: a.address, header: "" })}>{t("Remove the header")}</Button>}
              {a.address && <Button id="audit-stop" type="button" size="sm" variant="outline" disabled={!!busy} onClick={remove}>{t("Stop sending")}</Button>}
            </div>
            </>}
            {a.address && <div id="audit-state" role="status" className="flex flex-col gap-1 text-xs text-muted-foreground">
              <span>{a.ok_at ? t("The address last took a line on {time}.", { time: at(a.ok_at) }) : t("The address has not taken a line yet.")}</span>
              {a.error && <span className="text-destructive">{t("It failed on {time}: {why}", { time: at(a.error.at), why: a.error.note })}</span>}
              {a.waiting > 0 && <span>{t("{n} lines wait and are tried again.", { n: a.waiting })}</span>}
              {a.skipped > 0 && <span className="text-destructive">{t("{n} lines were not sent, because too many waited. Download them here.", { n: a.skipped })}</span>}
            </div>}
          </form>
        </>}
      </div>
      {dialog}
    </Section>
  )
}

/** Diagnostics: how this computer's own lines go. Only where the organization's settings name an address for them. */
export function OwnAuditLines() {
  const [s, setS] = useState<Own | null>(null)
  useEffect(() => {
    const load = () => { invoke<Own | null>("audit_status").then(setS, () => setS(null)) }
    load(); window.addEventListener("focus", load); return () => window.removeEventListener("focus", load)
  }, [])
  if (!s) return null
  return (
    <Section title="Audit lines" description="Your organization gets a line about each run, plan, merge and access level on this computer, straight from here to its own address. Never prompts, code, file names or commands.">
      <div id="diag-audit" className="rounded-lg border bg-card">
        <Row label="Waiting to be sent"><span id="diag-audit-waiting" className="text-xs text-muted-foreground">{s.waiting}</span></Row>
        {s.lost > 0 && <Row label="Not kept, because too many waited"><span id="diag-audit-lost" className="text-xs text-destructive">{s.lost}</span></Row>}
        <Row label="Last sent"><span id="diag-audit-ok" className="text-xs text-muted-foreground">{s.ok_at ? at(s.ok_at) : t("Never")}</span></Row>
        {s.error && <p id="diag-audit-error" role="alert" className="px-4 py-3.5 text-xs text-destructive">{s.error_at ? t("It failed on {time}: {why}", { time: at(s.error_at), why: s.error }) : s.error}</p>}
      </div>
    </Section>
  )
}
