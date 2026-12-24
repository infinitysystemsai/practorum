import { useEffect, useState } from "react"
import { Copy, KeyRound, ListOrdered, Trash2 } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { errorText, toastError } from "@/lib/errors"
import { locale, t, tn } from "@/lib/i18n"
import { invoke, type Automation, type CloudSource, type CloudStatus } from "@/lib/tauri"

// Cloud triggers (triggers.rs): an automation of kind "cloud" has an address on our server. Paid: shown only with the entitlement.

const SOURCES: { value: CloudSource; label: string }[] = [{ value: "github", label: "GitHub" }, { value: "linear", label: "Linear" },
  { value: "slack", label: "Slack" }, { value: "other", label: "Another service" }]
export const sourceName = (s?: string) => t(SOURCES.find((x) => x.value === s)?.label ?? "Another service")
/** These make the signing secret themselves; for the others the server makes it. */
const gives = (s?: string) => s === "linear" || s === "slack"

const STEPS: Record<CloudSource, string[]> = {
  github: ["On GitHub, open the repository's Settings → Webhooks → Add webhook.",
    "Paste the address as Payload URL and the secret as Secret. Set Content type to application/json.",
    "Pick the events that start a run, then Add webhook. GitHub sends a ping at once: it shows here as the last event and starts nothing.",
    "Two events with the same content count once in 7 days, also with Redeliver. One that was dropped before it came here can be sent again."],
  linear: ["In Linear, open Settings → API and add a webhook with the address as its URL. Pick what it sends.",
    "Copy its signing secret from the webhook's page and save it here. Until then every event is refused."],
  slack: ["Open your app on api.slack.com/apps, or make one. Copy Signing Secret from Basic Information and save it here first.",
    "In Event Subscriptions, turn events on and paste the address as Request URL. Slack checks it at once.",
    "Under Subscribe to bot events add one, such as app_mention. Install the app again and invite it to the channel."],
  other: ["Send each event as the body of a POST to the address, 64 KB at most.",
    "Sign it as GitHub does: the header X-Practorum-Signature-256 is sha256= and then the HMAC-SHA256 of the body in hex, with the secret as the key.",
    "The same body counts once in 7 days: put an ID or the time in it."],
}

export function CopyRow({ id, label, value, copy, copied }: { id: string; label: string; value: string; copy: string; copied: string }) {
  return (
    <div className="flex items-center gap-2">
      <Input id={id} aria-label={label} readOnly value={value} className="font-mono text-xs" onFocus={(e) => e.target.select()} />
      <Button variant="outline" size="icon-sm" aria-label={copy}
        onClick={() => navigator.clipboard?.writeText(value).then(() => toast.success(copied), () => toast.error(t("Could not copy")))}><Copy /></Button>
    </div>
  )
}

/** In the form: which service, and what happens to its events. */
export function CloudFields({ source, onSource }: { source: CloudSource; onSource: (s: CloudSource) => void }) {
  const items = SOURCES.map((s) => ({ ...s, label: t(s.label) }))
  return <>
    <Select items={items} value={source} onValueChange={(v) => onSource(v as CloudSource)}>
      <SelectTrigger id="auto-cloud-source" className="w-full" aria-label={t("Where the events come from")}><SelectValue /></SelectTrigger>
      <SelectContent>{items.map((s) => <SelectItem key={s.value} value={s.value}>{s.label}</SelectItem>)}</SelectContent>
    </Select>
    <p id="auto-cloud-about" className="text-muted-foreground">{t("Each event starts a run on this computer while Practorum is open. When it is closed, the event waits on our server for up to 24 hours, and we could read it there. The run gets the event as untrusted input. You get the address when you save.")}</p>
  </>
}

/** The address, the secret (once) and the steps for the service. `secret`: a new one to show. */
export function CloudSetup({ a, secret, onClose, onSaved }: { a: Automation | null; secret: string | null; onClose: () => void; onSaved: () => void }) {
  const [given, setGiven] = useState(""), [err, setErr] = useState(""), [saving, setSaving] = useState(false)
  useEffect(() => { setGiven(""); setErr("") }, [a?.name])
  const source = a?.source ?? "other"
  async function save() {
    setSaving(true); setErr("")
    try {
      await invoke("cloud_trigger_secret", { name: a!.name, secret: given.trim() })
      setGiven(""); toast.success(t("Signing secret saved")); onSaved()
    } catch (e) { setErr(errorText(e)) }
    setSaving(false)
  }
  return (
    <Dialog open={!!a} onOpenChange={(o) => { if (!o) onClose() }}>
      <DialogContent id="cloud-setup" className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("Send events to {name}", { name: a?.name || "" })}</DialogTitle>
          <DialogDescription>{t("From {service}. These steps stay in the automation's overview; a secret is shown once.", { service: sourceName(source) })}</DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-1.5"><Label htmlFor="cloud-address">{t("Address")}</Label>
          <CopyRow id="cloud-address" label={t("Address")} value={a?.address || ""} copy={t("Copy the address")} copied={t("Address copied")} /></div>
        {secret && <div className="flex flex-col gap-1.5"><Label htmlFor="cloud-secret">{t("Secret")}</Label>
          <CopyRow id="cloud-secret" label={t("Secret")} value={secret} copy={t("Copy the secret")} copied={t("Secret copied")} />
          <p className="text-xs text-muted-foreground">{t("Copy it now: it is not shown again. If you lose it, rotate it.")}</p></div>}
        {gives(source) && <div className="flex flex-col gap-1.5"><Label htmlFor="cloud-given">{t("Signing secret from {service}", { service: sourceName(source) })}</Label>
          <div className="flex items-center gap-2">
            <Input id="cloud-given" type="password" autoComplete="off" value={given} onChange={(e) => setGiven(e.target.value)} className="font-mono text-xs" aria-describedby={err ? "cloud-err" : undefined} />
            <Button id="cloud-given-save" size="sm" disabled={saving || !given.trim()} onClick={save}>{t("Save")}</Button>
          </div>
          {err && <p id="cloud-err" role="alert" className="text-xs text-destructive">{err}</p>}</div>}
        <ol id="cloud-steps" className="flex list-decimal flex-col gap-1.5 pl-5 text-sm">{STEPS[source].map((s) => <li key={s}>{t(s)}</li>)}</ol>
        <DialogFooter><Button id="cloud-setup-done" size="sm" onClick={onClose}>{t("Done")}</Button></DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** Why events start nothing now; "" when they do. */
function blocked(a: Automation, s: CloudStatus) {
  if (!s.entitled) return t("It does not run now: cloud triggers need Pro or Team. Sign in to that account in Settings → Account.")
  if (s.error) return t("Could not ask our server about it: {error}", { error: s.error })
  const mine = s.triggers?.find((x) => x.id === a.trigger)
  if (!mine) return t("It does not run: our server does not know its address for this account. Sign in to the account that made it, or remove it and add it again.")
  if (!mine.ready) return t("It does not run yet: save the signing secret from {service} first.", { service: sourceName(a.source) })
  if (s.relay !== "connected") return t("This computer is not connected to our server now. Events wait there for up to 24 hours.")
  return ""
}

/** In the overview: the state of the address, and what can be done with it. `limits`: what the filter and the cap let through. */
export function CloudDetail({ a, status, limits, onSetup, onChanged, onRemove }: {
  a: Automation; status: CloudStatus | null; limits: string; onSetup: (secret: string | null) => void; onChanged: () => void; onRemove: () => void
}) {
  const [rotating, setRotating] = useState(false)
  if (!status) return null
  const why = blocked(a, status), mine = status.triggers?.find((x) => x.id === a.trigger)
  async function rotate() {
    setRotating(false)
    try { onSetup(await invoke<string>("cloud_trigger_secret", { name: a.name, secret: null })); onChanged() } catch (e) { toastError(e, t("Could not rotate it")) }
  }
  return (
    <div id="cloud-detail" className="flex flex-col gap-1.5">
      <Label htmlFor="cloud-url">{t("Address for {service}", { service: sourceName(a.source) })}</Label>
      <CopyRow id="cloud-url" label={t("Address")} value={a.address || ""} copy={t("Copy the address")} copied={t("Address copied")} />
      {why && <p id="cloud-why" role="status" className="rounded-md border p-3 text-sm">{why}</p>}
      {mine && <p id="cloud-last" className="text-sm">{[
        mine.last_event_at ? t("Last event {time}", { time: new Date(mine.last_event_at * 1000).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" }) }) : t("No event yet"),
        mine.waiting > 0 && tn(mine.waiting, "{n} waits on our server", "{n} wait on our server"),
        mine.lost > 0 && tn(mine.lost, "{n} was dropped: older than 24 hours, or more than 200 waited", "{n} were dropped: older than 24 hours, or more than 200 waited"),
      ].filter(Boolean).join(" · ")}</p>}
      <p className="text-xs text-muted-foreground">{t("Runs happen on this computer while Practorum is open. When it is closed, an event waits on our server for up to 24 hours, and we could read it there.")} {limits}</p>
      <div className="flex flex-wrap gap-2">
        <Button id="cloud-steps-open" variant="outline" size="sm" onClick={() => onSetup(null)}><ListOrdered />{gives(a.source) ? t("Steps and signing secret…") : t("Steps…")}</Button>
        {!gives(a.source) && status.entitled && <Button id="cloud-rotate" variant="outline" size="sm" onClick={() => setRotating(true)}><KeyRound />{t("Rotate secret…")}</Button>}
        <Button id="cloud-remove" variant="outline" size="sm" onClick={onRemove}><Trash2 />{t("Remove…")}</Button>
      </div>
      <ConfirmDialog id="cloud-rotate-dialog" open={rotating} title={t("Rotate the signing secret?")}
        description={t("The old secret stops working at once: events are refused until {service} has the new one. The address stays.", { service: sourceName(a.source) })}
        confirm={t("Rotate")} onCancel={() => setRotating(false)} onConfirm={rotate} />
    </div>
  )
}
