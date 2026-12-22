import { useEffect, useRef, useState } from "react"
import { CircleCheck, CircleX, Image, ImageOff, Monitor, MonitorOff, Plus, ShieldAlert, X } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { t } from "@/lib/i18n"
import { LivePicture, Said } from "@/components/desk-view"
import { useArmed, useDeskFailed, useDeskKnown, useDeskPicture, useStopKeys } from "@/lib/desk"
import { base, quoteNames } from "@/lib/format"
import { LINUX, MAC } from "@/lib/platform"
import { invoke, onEvent, type Computer, type ComputerHere, type DeskKnown, type DeskRow } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { toastError, errorText } from "@/lib/errors"

// what an agent never operates, in words (the lists in desktop/src-tauri/src/desk/system.rs decide), and apps to name
export const NEVER = MAC ? "Terminal and other terminals, System Settings, Keychain Access, password managers, Script Editor, Automator and Practorum itself"
  : LINUX ? "Terminal and other terminals, Settings, System Monitor, disk tools, remote desktops, virtual machines, keyrings and password managers, software stores, app launchers, apps run by an interpreter, such as Python scripts, and Practorum itself"
  : "Terminal, Command Prompt, PowerShell and other terminals, Settings, Control Panel, Task Manager, Registry Editor, password managers, apps that run as administrator and Practorum itself"
const EXAMPLES = MAC ? "Safari or Notes" : LINUX ? "Text Editor or Firefox" : "Notepad or Edge"

/** Stop computer use in this chat, or in every chat: its agent does nothing more in other apps, and the switch is off. */
export async function stopComputer(id?: string) {
  try { const n = await invoke<number>("stop_computer", { id: id ?? null }); dispatchEvent(new Event("practorum:computer-stopped")); toast(n ? t("Stopped: the agent no longer uses this Mac") : t("Computer use was not running")) }
  catch (e) { toast.error(t("Could not stop computer use: {error}", { error: errorText(e) })) }
}

const PERMS = [["screen", "Screen Recording", "for pictures of the apps"], ["accessibility", "Accessibility", "to read and use their controls"]] as const

/** The two macOS grants computer use needs, read again when the window comes back (from System Settings). */
export function Permissions({ open }: { open: boolean }) {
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
        <li key={id} data-perm={id} data-granted={!!p[id]} className="flex flex-wrap items-center gap-2">
          {p[id] ? <CircleCheck className="size-3.5 shrink-0 text-brand" /> : <CircleX className="size-3.5 shrink-0 text-destructive" />}
          <span className="min-w-0 flex-1 basis-32"><span className="font-medium text-foreground">{t(name)}</span> {t(why)}: {p[id] ? t("granted") : t("missing")}</span>
          {!p[id] && <Button size="xs" variant="outline" className="perm-open ml-auto" onClick={() => invoke("open_privacy_pane", { pane: id }).catch((e) => toastError(e, t("Could not open it")))}>{t("Open Settings")}</Button>}
        </li>
      ))}
    </ul>
  )
}

/** Computer use for one chat: the switch and the apps the agent may use (opened from the chat menu). An agent can write in
 *  the chat's file, so nothing here saves a name of that file unless the user confirms the list as it is shown. */
export function ComputerDialog({ open, onOpenChange, chat, computer, untrusted, engine, onChanged }: { open: boolean; onOpenChange: (o: boolean) => void
  chat: string; computer?: Computer; untrusted?: boolean; engine: string; onChanged: () => void }) {
  const [app, setApp] = useState(""), [busy, setBusy] = useState(false), on = !!computer?.on
  const known = useDeskKnown(chat, computer, open)
  const yes = known?.apps ?? [], open_ = known?.open ?? [], more = known?.more ?? 0
  const unconfirmed = !!known && (open_.length > 0 || more > 0 || (on && !known.on)), shared = known?.shared
  const held = busy || !known || unconfirmed
  const { signs } = useStopKeys()
  // off the Mac, which has its two permissions below: what works here and what the user must do first
  const [here, setHere] = useState<ComputerHere | null>(null)
  useEffect(() => { if (open && !MAC) invoke<ComputerHere>("computer_here").then(setHere, () => setHere(null)) }, [open])
  const [picking, setPicking] = useState(""), [shown, setShown] = useState<{ app: string; jpeg: string } | null>(null), at = useRef("")
  useEffect(() => { at.current = open ? chat : ""; setShown(null) }, [open, chat])
  // the picker of the desktop: the user chooses there, and sees here what they chose
  async function pick(app: string) {
    setPicking(app); setShown(null)
    try { const jpeg = await invoke<string>("pick_window", { chat, app }); if (at.current === chat) setShown({ app, jpeg }) }
    catch (e) { toastError(e, t("No picture of “{app}”", { app })) }
    finally { setPicking("") }
  }
  const top = useRef<HTMLDivElement>(null), box = useRef<HTMLDivElement>(null), { armed, all, now } = useArmed(JSON.stringify([on, known ?? null]), box, open && unconfirmed)
  async function save(next: { on: boolean; apps: string[] }) {
    setBusy(true)
    try { await invoke("set_chat_computer", { id: chat, ...next, shared: shared ?? null }); return true }   // a yes counts only for the list this window showed
    catch (e) { toastError(e, t("Could not save it")); return false }
    finally { setBusy(false); onChanged() }
  }
  // the field is off while a save or a read of the list runs (an app typed then would be lost); the focus comes back after
  const field = useRef<HTMLInputElement>(null), refocus = useRef(false)
  useEffect(() => { if (!open) refocus.current = false; else if (!held && refocus.current && document.activeElement === document.body) field.current?.focus() }, [held, open])
  async function add() {
    const a = app.trim()
    if (!a || held) return
    refocus.current = document.activeElement === field.current
    if (await save({ on: !!known?.on, apps: [...yes, a] })) setApp("")
  }
  // off always works, also when it is not known what was confirmed
  const turn = (v: boolean) => v ? save({ on: true, apps: yes }) : known ? save({ on: false, apps: yes }) : stopComputer(chat).then(onChanged)
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="computer-dialog" className="sm:max-w-lg" ref={top} initialFocus={top}>
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2"><ShieldAlert className="size-4 text-warning" />{t("Computer use")}</DialogTitle>
          <DialogDescription>
            {!shared ? t("The agent works in the apps you list here, in the background: you keep your mouse and keyboard. Off by default, only in this chat, and never in a folder you do not trust.")
              : [shared.project ? t("The agent works in the apps of the project “{name}”, in the background: you keep your mouse and keyboard.", { name: base(shared.project) })
                : t("The agent works in the apps of the list for everything, in the background: you keep your mouse and keyboard."),
              t("The switch is for this chat only. It is off by default, and stays off in a folder you do not trust.")].join(" ")}
          </DialogDescription>
        </DialogHeader>
        {unconfirmed && (
          <div ref={box} id="computer-unconfirmed" role="status" className="flex flex-col gap-2 rounded-lg border border-warning/40 bg-warning/5 p-3 text-xs">
            <p className="wrap-anywhere"><Said read="name" text={[
              on && !known?.on && t("Computer use is on in this chat, but you did not confirm it yet."),
              open_.length > 0 && t("Not confirmed: {apps}. The agent cannot use them yet.", { apps: quoteNames(open_, more) }),
              yes.length > 0 ? t("The list is now: {apps}.", { apps: quoteNames([...yes, ...open_]) }) : open_.length > 0 && t("Confirm the list if you want all of it, or remove them."),
            ].filter(Boolean).join(" ")} /></p>
            {!all && <p className="computer-more font-medium">{t("Scroll to see all of it.")}</p>}
            <div className="flex flex-wrap items-center gap-2">
              <Button id="computer-confirm" data-yes size="xs" disabled={busy || untrusted || !armed || !all} onClick={() => { if (all && now()) save({ on, apps: [...yes, ...open_] }) }}>{yes.length + open_.length ? t("Confirm this list") : t("Confirm")}</Button>
              {(open_.length > 0 || more > 0) && <Button id="computer-remove" size="xs" variant="outline" disabled={busy} onClick={() => save({ on: on && !!known?.on, apps: yes })}>{t("Remove them")}</Button>}
            </div>
          </div>
        )}
        {!!here?.missing.length && <ul id="computer-missing" role="alert" className="flex flex-col gap-1 rounded-lg border border-warning/40 bg-warning/5 p-3 text-xs">
          {here.missing.map((m) => <li key={m} className="wrap-anywhere">{m}</li>)}</ul>}
        {known === null && <p id="computer-unread" role="alert" className="rounded-lg border border-warning/40 bg-warning/5 p-3 text-xs">{t("Practorum could not read which apps you confirmed, so you can only turn computer use off.")}</p>}
        <div className="flex items-start justify-between gap-4 rounded-lg border p-3">
          <label htmlFor="computer-on" className="flex flex-col gap-1 text-sm font-medium">
            <span className="flex items-center gap-2">{t("Let the agent use this Mac")}{LINUX && <Badge id="computer-limited-label" variant="outline" className="border-warning/40 text-warning">{t("Limited")}</Badge>}</span>
            <span className="text-xs font-normal text-muted-foreground">{untrusted ? t("This chat's folder is not trusted, so this stays off.") : engine === "grok" ? t("Grok Build cannot use your apps yet. Choose Claude Code or Codex for this.") : t("For the next turns of this chat (not with Plan first or Read only).")}</span>
          </label>
          <Switch id="computer-on" checked={on} disabled={busy || (!on && (untrusted || engine === "grok" || held || here?.available === false))} onCheckedChange={turn} />
        </div>
        <div className="flex flex-col gap-2">
          <p className="text-sm font-medium" id="computer-apps-label">{t("Apps it may operate")}</p>
          <ul id="computer-apps" aria-labelledby="computer-apps-label" className="flex flex-wrap gap-1.5">
            {yes.length + open_.length ? [...yes, ...open_].map((a, i) => (
              <li key={i + a} className={cn("computer-app flex min-w-0 items-center gap-1 rounded-md border bg-muted/50 py-0.5 pr-0.5 pl-2 text-xs", shared && "pr-2", i >= yes.length && "border-dashed border-warning/60")}>
                <span className="min-w-0 wrap-anywhere">“<span className="computer-name">{a}</span>”</span>{i >= yes.length && <span className="computer-open shrink-0 text-warning">{t("not confirmed")}</span>}
                {on && known?.on && known.shares && i < yes.length && <Button size="xs" variant="outline" className="computer-window" aria-label={`${known.shares[i] ? t("Choose another window") : t("Choose its window")}: ${a}`} disabled={held || !!picking} onClick={() => pick(a)}>
                  {known.shares[i] ? t("Choose another window") : t("Choose its window")}</Button>}
                {!shared && <Button size="icon-xs" variant="ghost" aria-label={t("Remove {name}", { name: a })} disabled={held} onClick={() => save({ on: !!known?.on, apps: yes.filter((x) => x !== a) })}><X /></Button>}
              </li>
            )) : known && <li className="text-xs text-muted-foreground">{shared ? t("The list is empty.") : t("None yet: add the apps the task needs, by name (for example {examples}).", { examples: EXAMPLES })}</li>}
          </ul>
          {known?.shares && <p id="computer-windows" role="status" className="text-xs text-muted-foreground">
            {picking ? t("Choose the window of “{app}” in the list that your desktop shows.", { app: picking }) : t("For pictures of an app, choose its window. Your desktop shows you while it is shared. Without it the agent works with the names of buttons and fields.")}</p>}
          {shown && known?.shares?.[yes.indexOf(shown.app)] && (
            <figure id="computer-shown" className="flex flex-col gap-1.5 rounded-lg border p-3">
              <img src={"data:image/jpeg;base64," + shown.jpeg} alt={t("The window you chose for “{app}”", { app: shown.app })} className="max-h-48 self-start rounded-sm border" />
              <figcaption className="text-xs text-muted-foreground">{t("The agent gets pictures of this window. If it is not “{app}”, choose another one.", { app: shown.app })}</figcaption>
            </figure>
          )}
          {shared ? (
            <div id="computer-shared" className="flex items-center justify-between gap-3 text-xs">
              <p className="min-w-0 wrap-anywhere">{shared.project ? t("This is the list of the project “{name}”. Its chats, automations and runs share it.", { name: base(shared.project) }) : t("Every chat, automation and run uses this list.")}</p>
              <Button id="computer-settings" size="xs" variant="outline" onClick={() => { onOpenChange(false); dispatchEvent(new CustomEvent("practorum:settings", { detail: "computer" })) }}>{t("Change it in Settings")}</Button>
            </div>
          ) : (
            <form className="flex gap-2" onSubmit={(e) => { e.preventDefault(); add() }}>
              <Input id="computer-app" value={app} onChange={(e) => setApp(e.target.value)} placeholder={t("App name")} aria-label={t("App name")} spellCheck={false} className="h-8" ref={field} disabled={held} />
              <Button type="submit" size="sm" variant="outline" disabled={held || !app.trim()}><Plus />{t("Add")}</Button>
            </form>
          )}
          <p id="computer-editors" className="text-xs">{t("A code editor has a terminal inside: an agent that may use it can run commands there, outside its sandbox.")}</p>
          <p className="text-xs text-muted-foreground">{t("Never, whatever this list says: {list}.", { list: t(NEVER) })}</p>
        </div>
        <div className="flex flex-col gap-1.5 rounded-lg border bg-muted/40 p-3 text-xs">
          <p className="font-medium">{t("It asks you")}</p>
          <ul className="flex list-disc flex-col gap-0.5 pl-4 text-muted-foreground">
            <li>{t("the first time it uses each app")}</li>
            <li>{t("each time before it sends, deletes or pays, or writes into a field for a password or a key")}</li>
            <li>{t("when it is not sure what a click or key does, until you allow that for the app; Return or Space that may press or send something asks each time")}</li>
            {here?.mouse !== false && <li>{t("before it uses your mouse; moving the mouse then stops it")}</li>}
          </ul>
          <p className="font-medium">{t("To stop it at once")}</p>
          <p id="computer-stop-how" className="text-muted-foreground">{signs ? t("Click Stop in the chat, press ⌘. in Practorum, or {keys} in any app.", { keys: signs })
            : t("Click Stop in the chat, or press ⌘. in Practorum.")}</p>
          <p className="font-medium">{t("Pictures")}</p>
          <p className="text-muted-foreground">{t("Pictures of these apps go to your AI provider. The chat does not keep them.")}</p>
          {MAC ? <>
            <p className="font-medium">{t("macOS permissions")}</p>
            <Permissions open={open} />
            <p className="text-muted-foreground">{t("Practorum needs both. You can turn them off in System Settings › Privacy & Security any time.")}</p>
            <p id="computer-first-picture" className="text-muted-foreground">{t("At the first picture macOS may show a window about screen recording in front of your app. Practorum cannot prevent that.")}</p>
          </> : !!here?.limited.length && <>
            <p className="font-medium">{t("What it cannot do here")}</p>
            <ul id="computer-limited" className="flex list-disc flex-col gap-0.5 pl-4 text-muted-foreground">{here.limited.map((l) => <li key={l}>{l}</li>)}</ul>
          </>}
        </div>
      </DialogContent>
    </Dialog>
  )
}

/** What the agent does now, in one line, and how it stands out: red only while it has or waits for your mouse. */
function stateOf(rows: DeskRow[]): { text: string; tone: Tone } {
  const front = rows.find((r) => r.mode === "front"), waits = rows.find((r) => r.waiting)
  if (rows.some((r) => r.question)) return { text: t("Asks for your OK"), tone: front ? "mouse" : "asks" }
  if (front) return { text: front.waiting ? t("Waits to use your mouse in “{app}”", { app: front.app }) : t("Uses your mouse in “{app}”", { app: front.app }), tone: "mouse" }
  if (waits) return { text: t("Waits: you are using “{app}”", { app: waits.app }), tone: "calm" }
  return { text: t("Working in {apps}, in the background", { apps: quoteNames(rows.map((r) => r.app)) }), tone: "calm" }
}
/** What it may use, when it works in no app. An app counts only once the core said that the user confirmed it. */
function mayUse(known: DeskKnown | null | undefined): { text: string; tone: Tone; check?: boolean } {
  if (known === undefined) return { text: t("Reading which apps you confirmed…"), tone: "calm" }
  if (!known) return { text: t("Practorum could not read which apps you confirmed"), tone: "asks" }
  if (!known.on) return { text: t("Confirm computer use again for this chat"), tone: "asks", check: true }
  const apps = quoteNames(known.apps), open = quoteNames(known.open, known.more)
  if (known.open.length) return { text: known.apps.length ? t("The agent may use {apps} · not confirmed: {open}", { apps, open }) : t("Not confirmed: {apps}", { apps: open }), tone: "asks", check: true }
  return { text: known.apps.length ? t("The agent may use {apps} · in the background", { apps }) : t("The agent may use other apps, but none is on the list yet"), tone: "calm" }
}
type Tone = "calm" | "asks" | "mouse"
const TONE = { calm: "bg-muted/40", asks: "border-info/40 bg-info/5", mouse: "border-destructive/40 bg-destructive/5" }

/** ⌘. anywhere in Practorum, whatever is on screen: stops computer use in every chat (not Esc Esc: that clears the chat box,
 *  and Esc stops the turn). No text field of the app has a use of its own for it. */
export function useStopKey() {
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if (!e.metaKey || e.ctrlKey || e.altKey || e.key !== ".") return
      e.preventDefault()
      if (!e.repeat) stopComputer()
    }
    addEventListener("keydown", h, true); return () => removeEventListener("keydown", h, true)
  }, [])
  // a Stop from the menu bar or the keys for any app (shell.rs stop_agents), said here too: notifications may be off
  useEffect(() => onEvent<string>("stop-failed", (error) => { toast.error(t("Stopped, but something went wrong: {error}", { error })) }), [])
}

/** The bar under the header while computer use is on or an app is in use: what the agent does, the newest picture and Stop. */
export function ComputerBar({ id, chat, computer, rows, visible, onChanged, onCheck, onStop }: { id?: string; chat: string; computer?: Computer; rows: DeskRow[]
  visible: boolean; onChanged: () => void; onCheck: () => void; onStop?: () => void }) {   // onStop: in place of a chat's Stop (an app task's job)
  const on = !!computer?.on || rows.length > 0   // an app in use shows also when the chat's file, which an agent can write, says off
  const known = useDeskKnown(chat, computer, visible && !!computer?.on), failed = useDeskFailed(), { signs } = useStopKeys(), [pictures, setPictures] = useState(true)
  const working = rows.length > 0, live = working && visible && !rows.some((r) => r.question)   // the question's card has its own picture
  const pic = useDeskPicture(rows[0], "", live && pictures)
  if (!on) return null
  const { text, tone, check } = failed ? { text: t("Practorum could not read what the agent does in other apps"), tone: "asks" as const, check: false } : working ? { ...stateOf(rows), check: false } : { check: false, ...mayUse(known) }
  return (
    <div className="@container shrink-0">
      <div id={id} role="status" className={cn("mt-3 flex shrink-0 items-center gap-2 rounded-md border px-3 py-1.5 text-xs", TONE[tone])}>
        <Monitor className={cn("size-3.5 shrink-0", tone === "mouse" ? "text-destructive" : tone === "asks" ? "text-info" : "text-muted-foreground")} />
        <span className="computer-state line-clamp-2 min-w-0 flex-1 wrap-anywhere" title={text}>{text}</span>
        {check && <Button size="xs" variant="outline" className="computer-check" onClick={onCheck}>{t("Check the list…")}</Button>}
        {live && (pic || !pictures) && <Button size="xs" variant="ghost" className="desk-live-toggle" aria-expanded={pictures} onClick={() => setPictures(!pictures)}>
          {pictures ? <ImageOff /> : <Image />}{pictures ? t("Hide picture") : t("Show picture")}</Button>}
        {signs && <span className="computer-keys hidden shrink-0 text-muted-foreground @xl:inline">{t("{keys} stops every agent", { keys: signs })}</span>}
        <Button size="xs" variant={tone === "mouse" ? "destructive" : "outline"} className="computer-stop" onClick={() => onStop ? onStop() : stopComputer(chat).then(onChanged)}><MonitorOff />{t("Stop")}</Button>
      </div>
      {pic && <LivePicture pic={pic} />}
    </div>
  )
}
