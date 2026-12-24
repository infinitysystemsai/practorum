import { useEffect, useRef } from "react"
import { invoke, onEvent } from "@/lib/tauri"
import { loadSettings, type Settings } from "@/lib/settings"

/** Sync (sync/mod.rs) knows the settings of this window only from here: it gets them at the start, after each change and
 *  after a round, takes those of its list, and answers with what to change. Without the `sync` entitlement, or with sync
 *  off, it answers nothing. */
export function useSettingsSync(settings: Settings, update: (p: Partial<Settings>) => void) {
  const look = useRef(() => {})
  look.current = () => {
    // the saved ones, not this window's state: another window may just have changed them
    const { chatLook: _, ...all } = loadSettings()   // a picture, which never syncs
    invoke<Record<string, unknown> | null>("sync_settings", { settings: all }).then((p) => {
      const c = Object.entries(p || {})
      if (c.length) update(Object.fromEntries(c.map(([k, v]) => [k, v ?? undefined])))   // null: the default again
    }, () => {})
  }
  useEffect(() => { look.current() }, [settings])
  useEffect(() => onEvent("sync", () => look.current()), [])
}

/** Opens a run of another computer (components/synced-run.tsx). */
export const openSynced = (id: string) => dispatchEvent(new CustomEvent("practorum:open-synced", { detail: id }))
