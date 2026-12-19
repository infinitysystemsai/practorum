// Updates: the check at launch and once a day, the badge on the Settings entry when a newer version waits, and the
// dialog "Check for Updates…" opens. Nothing here runs or shows while the build has no updater (updater_configured).
import { useEffect, useState, useSyncExternalStore } from "react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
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

/** "Check for Updates…": the dialog, with a fresh check. */
export async function openUpdates() {
  if (!(await updaterOn())) return
  put({ open: true }); checkUpdate()
}

const DAY = 24 * 3600 * 1000
/** The background check: at launch and then daily, while `auto` is on. */
export function useUpdateChecks(auto: boolean) {
  useEffect(() => {
    if (!auto) return
    let timer = 0, gone = false
    updaterOn().then((on) => { if (on && !gone) { checkUpdate(); timer = window.setInterval(() => checkUpdate(), DAY) } })
    return () => { gone = true; clearInterval(timer) }
  }, [auto])
}

/** A dot on the Settings entry while a newer version waits; a click opens Install and restart. */
export function UpdateBadge() {
  const u = useUpdate()
  if (!u.on || !u.version) return null
  return <button id="update-badge" type="button" onClick={() => put({ open: true })} aria-label={t("Version {v} is available", { v: u.version })}
    className="absolute -top-0.5 -right-0.5 size-3 rounded-full bg-brand ring-2 ring-sidebar" />
}

export function UpdateDialog() {
  const u = useUpdate(), [work, setWork] = useState({ runs: 0, chats: 0 })
  useEffect(() => {   // installing stops the engines: say what works now
    if (u.open && u.version) invoke<{ runs: number; chats: number } | null>("running_work").then((w) => setWork(w || { runs: 0, chats: 0 }), () => {})
  }, [u.open, u.version])
  const busy = [work.runs ? tn(work.runs, "{n} run", "{n} runs") : "", work.chats ? tn(work.chats, "{n} chat turn", "{n} chat turns") : ""].filter(Boolean)
  const text = u.busy === "checking" ? t("Checking…") : u.error ? u.error
    : u.version ? t("Version {v} is available. The app restarts after it installs.", { v: u.version }) : t("Practorum is up to date")
  return (
    <Dialog open={u.on && u.open} onOpenChange={(open) => put({ open })}>
      <DialogContent id="update-dialog" className="sm:max-w-sm">
        <DialogHeader><DialogTitle>{t("Software update")}</DialogTitle><DialogDescription>{text}</DialogDescription></DialogHeader>
        {!!u.version && !u.error && !!busy.length && <p id="update-work" className="text-sm text-warning">
          {busy.length > 1 ? t("{runs} and {turns} still working.", { runs: busy[0], turns: busy[1] }) : t("{what} still working.", { what: busy[0] })}
          {" "}{t("Installing stops them. You can resume a stopped run after the restart.")}</p>}
        <DialogFooter>
          <Button variant="outline" onClick={() => put({ open: false })}>{t("Close")}</Button>
          {u.version && <Button id="update-dialog-install" disabled={!!u.busy} onClick={() => checkUpdate(true)}>
            {u.busy === "installing" ? t("Installing…") : t("Install and restart")}</Button>}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
