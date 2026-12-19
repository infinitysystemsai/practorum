import { useEffect, useState } from "react"
import { CircleCheck, CircleX, Monitor, MonitorOff, Plus, ShieldAlert, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { t } from "@/lib/i18n"
import { invoke, type Computer } from "@/lib/tauri"
import { toastError, errorText } from "@/lib/errors"

// what an agent never operates, in words (the list in desktop/src-tauri/src/desk/gate.rs decides)
const NEVER = "Terminal and other terminals, System Settings, Keychain Access, password managers, Script Editor, Automator and Practorum itself"

/** Stop computer use in this chat, or in every chat: its agent does nothing more in other apps, and the switch is off. */
export async function stopComputer(id?: string) {
  try { const n = await invoke<number>("stop_computer", { id: id ?? null }); toast(n ? t("Stopped: the agent no longer uses this Mac") : t("Computer use was not running")) }
  catch (e) { toast.error(t("Could not stop computer use: {error}", { error: errorText(e) })) }
}

const PERMS = [["screen", "Screen Recording", "to see the screen"], ["accessibility", "Accessibility", "to click, type and scroll"]] as const

/** The two macOS grants computer use needs, read again when the window comes back (from System Settings). */
function Permissions({ open }: { open: boolean }) {
  const [p, setP] = useState<Record<string, boolean> | null>(null)
  useEffect(() => {
    if (!open) return
    const read = () => { invoke<Record<string, boolean>>("computer_permissions").then(setP, () => setP(null)) }
    read(); addEventListener("focus", read); return () => removeEventListener("focus", read)
  }, [open])
  if (!p) return null
  return (
    <ul id="computer-perms" className="flex flex-col gap-1.5" aria-label={t("macOS permissions")}>
      {PERMS.map(([id, name, why]) => (
        <li key={id} data-perm={id} data-granted={!!p[id]} className="flex items-center gap-2">
          {p[id] ? <CircleCheck className="size-3.5 shrink-0 text-brand" /> : <CircleX className="size-3.5 shrink-0 text-destructive" />}
          <span><span className="font-medium text-foreground">{t(name)}</span> {t(why)}: {p[id] ? t("granted") : t("missing")}</span>
          {!p[id] && <Button size="xs" variant="outline" className="perm-open ml-auto" onClick={() => invoke("open_privacy_pane", { pane: id }).catch((e) => toastError(e, t("Could not open it")))}>{t("Open Settings")}</Button>}
        </li>
      ))}
    </ul>
  )
}

/** Computer use for one chat: the switch and the apps the agent may use (opened from the chat menu). */
export function ComputerDialog({ open, onOpenChange, chat, computer, untrusted, onChanged }: { open: boolean; onOpenChange: (o: boolean) => void
  chat: string; computer?: Computer; untrusted?: boolean; onChanged: () => void }) {
  const [app, setApp] = useState(""), [busy, setBusy] = useState(false)
  const apps = computer?.apps || [], on = !!computer?.on
  async function save(next: { on?: boolean; apps?: string[] }) {
    setBusy(true)
    try { await invoke("set_chat_computer", { id: chat, on: next.on ?? on, apps: next.apps ?? apps }); onChanged(); return true }
    catch (e) { toastError(e, t("Could not save it")); return false }
    finally { setBusy(false) }
  }
  async function add() {
    const a = app.trim()
    if (a && await save({ apps: [...apps, a] })) setApp("")
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="computer-dialog" className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2"><ShieldAlert className="size-4 text-warning" />{t("Computer use")}</DialogTitle>
          <DialogDescription>
            {t("The agent sees your screen and clicks, types and scrolls in the apps you list here. Each action asks you first, unless you allow it for the session. It is off by default, only in this chat, and never in a folder you do not trust.")}
          </DialogDescription>
        </DialogHeader>
        <div className="flex items-start justify-between gap-4 rounded-lg border p-3">
          <label htmlFor="computer-on" className="flex flex-col gap-1 text-sm font-medium">{t("Let the agent use this Mac")}
            <span className="text-xs font-normal text-muted-foreground">{untrusted ? t("This chat's folder is not trusted, so this stays off.") : t("For the next turns of this chat (not with Plan first or Read only).")}</span>
          </label>
          <Switch id="computer-on" checked={on} disabled={busy || (untrusted && !on)} onCheckedChange={(v) => save({ on: v })} />
        </div>
        <div className="flex flex-col gap-2">
          <p className="text-sm font-medium" id="computer-apps-label">{t("Apps it may operate")}</p>
          <ul id="computer-apps" aria-labelledby="computer-apps-label" className="flex flex-wrap gap-1.5">
            {apps.length ? apps.map((a) => (
              <li key={a} className="computer-app flex items-center gap-1 rounded-md border bg-muted/50 py-0.5 pr-0.5 pl-2 text-xs">{a}
                <Button size="icon-xs" variant="ghost" aria-label={t("Remove {name}", { name: a })} disabled={busy} onClick={() => save({ apps: apps.filter((x) => x !== a) })}><X /></Button>
              </li>
            )) : <li className="text-xs text-muted-foreground">{t("None yet: add the apps the task needs, by name (for example Safari or Notes).")}</li>}
          </ul>
          <form className="flex gap-2" onSubmit={(e) => { e.preventDefault(); add() }}>
            <Input id="computer-app" value={app} onChange={(e) => setApp(e.target.value)} placeholder={t("App name")} aria-label={t("App name")} spellCheck={false} className="h-8" />
            <Button type="submit" size="sm" variant="outline" disabled={busy || !app.trim()}><Plus />{t("Add")}</Button>
          </form>
          <p className="text-xs text-muted-foreground">{t("Never, whatever this list says: {list}.", { list: t(NEVER) })}</p>
        </div>
        <div className="flex flex-col gap-1.5 rounded-lg border border-warning/40 bg-warning/5 p-3 text-xs">
          <p className="font-medium">{t("To stop it at once")}</p>
          <p className="text-muted-foreground">{t("Move the mouse (the agent stops for the rest of the turn), press ⌘. in Practorum, or click Stop in the chat.")}</p>
          <p className="font-medium">{t("macOS permissions")}</p>
          <Permissions open={open} />
          <p className="text-muted-foreground">
            {t("The first time, macOS asks to let Practorum record the screen (Screen Recording), control the computer (Accessibility) and send keystrokes through System Events (Automation). Allow them in System Settings › Privacy & Security; turn them off there any time.")}
          </p>
        </div>
      </DialogContent>
    </Dialog>
  )
}

/** The bar under the header while computer use is on: what it may touch, and Stop. ⌘. anywhere in Practorum stops it
 *  (not Esc Esc: that clears the chat box, and Esc stops the turn). */
export function ComputerBar({ id, chat, computer, active, onChanged }: { id?: string; chat: string; computer?: Computer; active: boolean; onChanged: () => void }) {
  useEffect(() => {
    if (!computer?.on || !active) return
    const h = (e: KeyboardEvent) => {
      if (!e.metaKey || e.ctrlKey || e.altKey || e.key !== ".") return
      e.preventDefault(); stopComputer().then(onChanged)
    }
    addEventListener("keydown", h, true); return () => removeEventListener("keydown", h, true)
  }, [computer?.on, active, onChanged])
  if (!computer?.on) return null
  const apps = computer.apps || []
  return (
    <div id={id} role="status" className="mt-3 flex shrink-0 items-center gap-2 rounded-md border border-destructive/40 bg-destructive/5 px-3 py-1.5 text-xs">
      <Monitor className="size-3.5 shrink-0 text-destructive" />
      <span className="min-w-0 flex-1 truncate">{apps.length ? t("The agent may use this Mac: {apps} · it asks before each action", { apps: apps.join(", ") }) : t("The agent may use this Mac (no apps listed yet) · it asks before each action")}</span>
      <Button size="xs" variant="destructive" className="computer-stop" onClick={() => stopComputer(chat).then(onChanged)}><MonitorOff />{t("Stop")}</Button>
    </div>
  )
}
