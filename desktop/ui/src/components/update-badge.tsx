// Updates: the check at launch and once a day, the message and the sidebar footer's button that say a newer version waits, and the
// dialog "Check for Updates…" opens. Nothing here runs or shows while the build has no updater (updater_configured).
import { useEffect, useState, useSyncExternalStore } from "react"
import { ArrowUp } from "lucide-react"
import { toast } from "sonner"
import { PractorumMark } from "@/components/new-chat-hero"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { t, tn } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { errorText } from "@/lib/errors"

type Update = { on: boolean; version: string; busy: "" | "checking" | "installing"; error: string; open: boolean }
let state: Update = { on: false, version: "", busy: "", error: "", open: false }
const subs = new Set<() => void>()
const put = (p: Partial<Update>) => { state = { ...state, ...p }; subs.forEach((f) => f()) }
const subscribe = (f: () => void) => { subs.add(f); return () => { subs.delete(f) } }
export const useUpdate = () => useSyncExternalStore(subscribe, () => state)

let asked: Promise<boolean> | null = null
/** Whether this build can update itself; asked once. */
export const updaterOn = () => (asked ??= invoke<boolean>("updater_configured").then((v) => v === true, () => false)
  .then((on) => { put({ on }); return on }))

/** Ask for a newer version (install: download it, install it and restart). */
export async function checkUpdate(install = false) {
  if (!(await updaterOn()) || state.busy) return
  put({ busy: install ? "installing" : "checking", error: "" })
  try { put({ version: (await invoke<string | null>("check_update", { install })) || "" }) }
  catch (e) { put({ error: errorText(e) }) }
  put({ busy: "" })
}

/** Install `version`; when it fails, the dialog says why. */
export function installUpdate(version: string) {
  put({ open: true, version }); checkUpdate(true)
}

/** "Check for Updates…": the dialog, with a fresh check. */
export async function openUpdates() {
  if (!(await updaterOn())) return
  put({ open: true }); checkUpdate()
}

const DAY = 24 * 3600 * 1000, RETRY = 60_000
/** The background check: at launch and then daily, while `auto` is on; one that failed (no network yet) runs again after a minute.
 *  A newer version is told once, in a message that stays until it is answered. */
export function useUpdateChecks(auto: boolean) {
  useEffect(() => {
    if (!auto) return
    let timer = 0, gone = false, told = ""
    const look = async () => {
      await checkUpdate()
      if (gone) return
      if (state.version && state.version !== told && !state.open) toast(t("Version {v} is available", { v: told = state.version }), {
        id: "update", duration: Infinity, closeButton: true, action: { label: t("Update"), onClick: () => put({ open: true }) } })
      timer = window.setTimeout(look, state.error ? RETRY : DAY)
    }
    updaterOn().then((on) => { if (on && !gone) look() })
    return () => { gone = true; clearTimeout(timer) }
  }, [auto])
}

/** The sidebar footer's update button: off until a newer version waits, then in the brand color; a click opens Install and restart. */
export function UpdateButton() {
  const u = useUpdate()
  if (!u.on) return null
  const label = u.version ? t("Update to version {v}", { v: u.version }) : t("No update available")
  return (
    <Tooltip>
      {/* aria-disabled, not disabled: a disabled button gets no hover or focus, so its tooltip would never show */}
      <TooltipTrigger render={<Button id="update-button" size="icon-lg" variant={u.version ? "default" : "ghost"} aria-label={label} aria-disabled={!u.version || undefined}
        onClick={() => { if (u.version) put({ open: true }) }}
        className={u.version ? "bg-brand text-background hover:bg-brand/85" : "text-muted-foreground aria-disabled:cursor-default aria-disabled:opacity-50 aria-disabled:hover:bg-transparent"}>
        <ArrowUp className="size-[18px]" /></Button>} />
      <TooltipContent side="right">{label}</TooltipContent>
    </Tooltip>
  )
}

export function UpdateDialog() {
  const u = useUpdate(), [work, setWork] = useState<{ runs: number; chats: number; tasks?: number }>({ runs: 0, chats: 0 })
  useEffect(() => {   // installing stops the engines: say what works now
    if (u.open && u.version) invoke<{ runs: number; chats: number; tasks?: number } | null>("running_work").then((w) => setWork(w || { runs: 0, chats: 0 }), () => {})
  }, [u.open, u.version])
  const busy = [work.runs ? tn(work.runs, "{n} run", "{n} runs") : "", work.chats ? tn(work.chats, "{n} chat turn", "{n} chat turns") : ""].filter(Boolean)
  const text = u.busy === "checking" ? t("Checking…") : u.error ? u.error
    : u.version ? t("Version {v} is available. The app restarts after it installs.", { v: u.version }) : t("Practorum is up to date")
  if (u.busy === "installing") return (   // the whole window, until the app restarts: only the moving logo and a line, and no way to work in what the restart ends
    <Dialog key="installing" open>
      <DialogContent id="update-installing" showCloseButton={false} data-tauri-drag-region
        className="top-0 left-0 size-full max-h-none max-w-none translate-x-0 translate-y-0 place-content-center justify-items-center gap-1.5 rounded-none bg-background text-foreground ring-0 sm:max-w-none data-open:zoom-in-100">
        <PractorumMark busy className="pointer-events-none size-80" />
        <DialogTitle className="pointer-events-none text-lg">{t("Updating to version {v}", { v: u.version })}</DialogTitle>
        <DialogDescription className="pointer-events-none">{t("Please wait. Practorum restarts by itself.")}</DialogDescription>
      </DialogContent>
    </Dialog>
  )
  return (
    <Dialog open={u.on && u.open} onOpenChange={(open) => put({ open })}>
      <DialogContent id="update-dialog" className="sm:max-w-sm">
        <DialogHeader><DialogTitle>{t("Software update")}</DialogTitle><DialogDescription>{text}</DialogDescription></DialogHeader>
        {!!u.version && !u.error && !!busy.length && <p id="update-work" className="text-sm text-warning">
          {busy.length > 1 ? t("{runs} and {turns} still working.", { runs: busy[0], turns: busy[1] }) : t("{what} still working.", { what: busy[0] })}
          {" "}{t("Installing stops them. You can resume a stopped run after the restart.")}</p>}
        {!!u.version && !u.error && !!work.tasks && <p id="update-tasks" className="text-sm text-warning">{tn(work.tasks, "{n} automation is working in your apps. Installing stops it.", "{n} automations are working in your apps. Installing stops them.")}</p>}
        <DialogFooter>
          <Button variant="outline" onClick={() => put({ open: false })}>{t("Close")}</Button>
          {u.version && <Button id="update-dialog-install" disabled={!!u.busy} onClick={() => checkUpdate(true)}>
            {t("Install and restart")}</Button>}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
