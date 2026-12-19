import { useCallback, useEffect, useState } from "react"
import { invoke, type Organize } from "@/lib/tauri"
import { toastError } from "@/lib/errors"
import { t } from "@/lib/i18n"

const EMPTY: Organize = { pinned: [], archived: [], sections: [], views: [], snoozed: {} }

// every user of the hook (the list and the sidebar's recent items) sees the same state
let shared: Organize = EMPTY
const subs = new Set<(o: Organize) => void>()
const publish = (o: Organize) => { shared = o; subs.forEach((f) => f(o)) }
/** organize.json as last read or saved (a toast's Undo runs long after its render). */
export const organizeNow = () => shared

/** organize.json, read on mount; `set` saves one key and takes the saved state back. */
export function useOrganize() {
  const [org, setOrg] = useState<Organize>(shared)
  useEffect(() => {
    subs.add(setOrg); invoke<Organize | null>("get_organize").then((o) => o && publish(o), () => {})
    return () => { subs.delete(setOrg) }
  }, [])
  const set = useCallback(async <K extends keyof Organize>(key: K, value: Organize[K]) => {
    try { const o = await invoke<Organize | null>("set_organize", { key, value }); if (o) publish(o); return true }
    catch (e) { toastError(e, t("Could not save it")); return false }
  }, [])
  return { org, set }
}

/** Snooze presets as unix ms: later today (+3 h), tomorrow 9:00, next Monday 9:00. */
export function snoozeTimes(now = new Date()) {
  const at9 = (days: number) => { const d = new Date(now); d.setDate(d.getDate() + days); d.setHours(9, 0, 0, 0); return d.getTime() }
  return { later: now.getTime() + 3 * 3600_000, tomorrow: at9(1), week: at9(((8 - now.getDay()) % 7) || 7) }
}
