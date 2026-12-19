import { useState } from "react"
import { KeyRound, Loader2 } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import type { LogRecord } from "@/lib/tauri"
import { invoke } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { toastError } from "@/lib/errors"

// as STOP in desktop/src-tauri/src/secretscan.rs
const STOP = "secret-scan: "

/** What the secret scan found (where and what kind, never the value) when `e` is its stop, else "". */
export const secretStop = (e: unknown) => (String(e).startsWith(STOP) ? String(e).slice(STOP.length) : "")

/** Asks for a reason to go on after the secret scan stopped something; closed while `what` is "". */
export function SecretStopDialog({ what, onCancel, onGo, go = t("Go on anyway") }: {
  what: string; onCancel: () => void; onGo: (reason: string) => Promise<unknown>; go?: string
}) {
  const [reason, setReason] = useState(""), [busy, setBusy] = useState(false)
  async function submit() {
    setBusy(true)
    try { await onGo(reason.trim()); setReason("") } finally { setBusy(false) }
  }
  return (
    <Dialog open={!!what} onOpenChange={(o) => { if (!o && !busy) { setReason(""); onCancel() } }}>
      <DialogContent id="secret-stop" className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2"><KeyRound className="size-4 text-warning" />{t("This may contain a secret")}</DialogTitle>
          <DialogDescription>{t("The secret scan stopped it, so nothing left this Mac. Remove the secret and try again. If it is not a secret, or you mean to share it, say why and go on.")}</DialogDescription>
        </DialogHeader>
        <p id="secret-what" className="rounded-md bg-muted px-3 py-2 font-mono text-xs break-words">{what}</p>
        <Input id="secret-reason" value={reason} maxLength={500} onChange={(e) => setReason(e.target.value)}
          aria-label={t("Why it is safe to go on")} placeholder={t("Why it is safe to go on")} />
        <DialogFooter>
          <Button id="secret-cancel" variant="outline" disabled={busy} onClick={() => { setReason(""); onCancel() }}>{t("Cancel")}</Button>
          <Button id="secret-go" variant="destructive" disabled={busy || !reason.trim()} onClick={submit}>{busy && <Loader2 className="animate-spin" />}{go}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** A run the secret scan stopped: where it found what, and a way to let the next commit through once, with a reason. */
export function SecretRunBar({ space, log }: { space: string; log: LogRecord[] }) {
  const [asking, setAsking] = useState(false)
  const last = [...log].reverse().find((r) => r.event === "secret_found" || r.event === "secret_override")
  if (last?.event !== "secret_found") return null
  const hits = ((last.hits as { file: string; line: number; name: string }[]) || []).map((h) => `${h.file}:${h.line} (${h.name})`)
  return (
    <div id="secret-bar" className="flex items-center gap-3 rounded-lg border border-warning/30 bg-warning/5 p-4 text-sm">
      <KeyRound className="size-4 shrink-0 text-warning" />
      <div className="min-w-0 flex-1">
        <p className="font-medium">{t("The secret scan stopped a commit")}</p>
        <p className="mt-1 text-muted-foreground">{t("Nothing was committed. It found:")} <span className="font-mono text-xs">{hits.join(", ")}</span></p>
      </div>
      <Button id="secret-allow" size="sm" variant="outline" onClick={() => setAsking(true)}>{t("Allow once…")}</Button>
      <SecretStopDialog what={asking ? hits.join(", ") : ""} go={t("Allow once")} onCancel={() => setAsking(false)} onGo={async (reason) => {
        try {
          await invoke("allow_secret_once", { space, reason, feature: String(last.feature || ""), hits: last.hits || [] })
          toast.success(t("Allowed once: resume the run to commit it")); setAsking(false)
        } catch (e) { toastError(e, t("Could not save it")) }
      }} />
    </div>
  )
}
