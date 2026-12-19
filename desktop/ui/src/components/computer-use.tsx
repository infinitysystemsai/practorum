import { useEffect, useState } from "react"
import { CircleCheck, CircleX, Image, ImageOff, Monitor, MonitorOff, Plus, ShieldAlert, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { t } from "@/lib/i18n"
import { LivePicture } from "@/components/desk-view"
import { useDeskKnown, useDeskPicture } from "@/lib/desk"
import { invoke, type Computer, type DeskRow } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { toastError, errorText } from "@/lib/errors"

// what an agent never operates, in words (the list in desktop/src-tauri/src/desk/gate.rs decides)
const NEVER = "Terminal and other terminals, System Settings, Keychain Access, password managers, Script Editor, Automator and Practorum itself"

/** Stop computer use in this chat, or in every chat: its agent does nothing more in other apps, and the switch is off. */
export async function stopComputer(id?: string) {
  try { const n = await invoke<number>("stop_computer", { id: id ?? null }); toast(n ? t("Stopped: the agent no longer uses this Mac") : t("Computer use was not running")) }
  catch (e) { toast.error(t("Could not stop computer use: {error}", { error: errorText(e) })) }
}

const PERMS = [["screen", "Screen Recording", "for pictures of the apps"], ["accessibility", "Accessibility", "to read and use their controls"]] as const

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
  const known = useDeskKnown(chat, open ? computer : undefined), unconfirmed = !!known && (!known.on || known.open.length > 0)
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
            {t("The agent works in the apps you list here, in the background: you keep your mouse and keyboard. Off by default, only in this chat, and never in a folder you do not trust.")}
          </DialogDescription>
        </DialogHeader>
        {unconfirmed && (
          <div id="computer-unconfirmed" role="status" className="flex items-center gap-3 rounded-lg border border-warning/40 bg-warning/5 p-3 text-xs">
            <p className="min-w-0 flex-1 wrap-anywhere">{known.open.length ? t("Not confirmed by you: {apps}. The agent cannot use them yet.", { apps: known.open.join(", ") }) : t("Computer use is on in this chat, but you did not confirm it yet.")}</p>
            <Button id="computer-confirm" size="xs" disabled={busy || untrusted} onClick={() => save({ on: true })}>{apps.length ? t("Confirm this list") : t("Confirm")}</Button>
          </div>
        )}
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
        <div className="flex flex-col gap-1.5 rounded-lg border bg-muted/40 p-3 text-xs">
          <p className="font-medium">{t("It asks you")}</p>
          <ul className="flex list-disc flex-col gap-0.5 pl-4 text-muted-foreground">
            <li>{t("the first time it uses each app")}</li>
            <li>{t("each time before it sends, deletes or pays, or writes into a password field")}</li>
            <li>{t("before it uses your mouse; moving the mouse then stops it")}</li>
          </ul>
          <p className="font-medium">{t("To stop it at once")}</p>
          <p className="text-muted-foreground">{t("Click Stop in the chat, or press ⌘. in Practorum.")}</p>
          <p className="font-medium">{t("Pictures")}</p>
          <p className="text-muted-foreground">{t("Pictures of these apps go to your AI provider. The chat does not keep them.")}</p>
          <p className="font-medium">{t("macOS permissions")}</p>
          <Permissions open={open} />
          <p className="text-muted-foreground">{t("Practorum needs both. You can turn them off in System Settings › Privacy & Security any time.")}</p>
        </div>
      </DialogContent>
    </Dialog>
  )
}

/** What the agent does now, in one line, and how it stands out: red only while it has or waits for your mouse. */
function stateOf(rows: DeskRow[], apps: string[]): { text: string; tone: "calm" | "asks" | "mouse" } {
  const front = rows.find((r) => r.mode === "front"), waits = rows.find((r) => r.waiting)
  if (rows.some((r) => r.question)) return { text: t("Asks for your OK"), tone: front ? "mouse" : "asks" }
  if (front) return { text: front.waiting ? t("Waits to use your mouse in {app}", { app: front.app }) : t("Uses your mouse in {app}", { app: front.app }), tone: "mouse" }
  if (waits) return { text: t("Waits: you are using {app}", { app: waits.app }), tone: "calm" }
  if (rows.length) return { text: t("Working in {apps}, in the background", { apps: rows.map((r) => r.app).join(", ") }), tone: "calm" }
  return { text: apps.length ? t("The agent may use: {apps} · in the background", { apps: apps.join(", ") }) : t("The agent may use other apps, but none is on the list yet"), tone: "calm" }
}
const TONE = { calm: "bg-muted/40", asks: "border-info/40 bg-info/5", mouse: "border-destructive/40 bg-destructive/5" }

/** The bar under the header while computer use is on or an app is in use: what the agent does, the newest picture and Stop.
 *  ⌘. anywhere in Practorum stops it (not Esc Esc: that clears the chat box, and Esc stops the turn). */
export function ComputerBar({ id, chat, computer, rows, visible, active, onChanged, onCheck }: { id?: string; chat: string; computer?: Computer; rows: DeskRow[]
  visible: boolean; active: boolean; onChanged: () => void; onCheck: () => void }) {
  const on = !!computer?.on || rows.length > 0   // an app in use shows also when the chat's file, which an agent can write, says off
  const known = useDeskKnown(chat, computer), [pictures, setPictures] = useState(true)
  const working = rows.length > 0, live = working && visible && !rows.some((r) => r.question)   // the question's card has its own picture
  const pic = useDeskPicture(chat, "", live && pictures)
  useEffect(() => {
    if (!on || !active) return
    const h = (e: KeyboardEvent) => {
      if (!e.metaKey || e.ctrlKey || e.altKey || e.key !== ".") return
      e.preventDefault(); stopComputer().then(onChanged)
    }
    addEventListener("keydown", h, true); return () => removeEventListener("keydown", h, true)
  }, [on, active, onChanged])
  if (!on) return null
  const unconfirmed = !working && known && (!known.on ? t("Confirm computer use again for this chat") : known.open.length ? t("Not confirmed by you: {apps}", { apps: known.open.join(", ") }) : "")
  const { text, tone } = unconfirmed ? { text: unconfirmed, tone: "asks" as const } : stateOf(rows, known?.apps ?? computer?.apps ?? [])
  return (
    <>
      <div id={id} role="status" className={cn("mt-3 flex shrink-0 items-center gap-2 rounded-md border px-3 py-1.5 text-xs", TONE[tone])}>
        <Monitor className={cn("size-3.5 shrink-0", tone === "mouse" ? "text-destructive" : tone === "asks" ? "text-info" : "text-muted-foreground")} />
        <span className="computer-state line-clamp-2 min-w-0 flex-1 wrap-anywhere" title={text}>{text}</span>
        {unconfirmed && <Button size="xs" variant="outline" className="computer-check" onClick={onCheck}>{t("Check the list…")}</Button>}
        {live && (pic || !pictures) && <Button size="xs" variant="ghost" className="desk-live-toggle" aria-expanded={pictures} onClick={() => setPictures(!pictures)}>
          {pictures ? <ImageOff /> : <Image />}{pictures ? t("Hide picture") : t("Show picture")}</Button>}
        <Button size="xs" variant={tone === "mouse" ? "destructive" : "outline"} className="computer-stop" onClick={() => stopComputer(chat).then(onChanged)}><MonitorOff />{t("Stop")}</Button>
      </div>
      {pic && <LivePicture pic={pic} app={rows.length === 1 ? rows[0].app : t("the app in use")} />}
    </>
  )
}
