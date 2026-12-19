// The Mac app's own parts that are not a page: menu items the app's action table does not carry out itself
// (they come here as `practorum:menu`), `practorum://` links, clearing
// delivered notifications on focus, the background update check and the update dialog.
import { useEffect, useRef } from "react"
import { toast } from "sonner"
import { shownPath, splitPath } from "@/lib/format"
import { t } from "@/lib/i18n"
import type { Settings } from "@/lib/settings"
import { invoke, onEvent, type Target } from "@/lib/tauri"
import { openUpdates, UpdateDialog, useUpdateChecks } from "@/components/update-badge"
import { toastError } from "@/lib/errors"

/** Help → Save a Bug Report: the redacted report as a zip in Downloads, shown in Finder. */
async function reportBug(home: string) {
  try {
    const path = await invoke<string>("save_bug_report", { homeOverride: home || null }), [root, name] = splitPath(path)
    toast.success(t("Saved {path}", { path: shownPath(path) }))
    await invoke("reveal_file", { root, path: name })
  } catch (e) { toastError(e, t("Could not save the bug report")) }
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

/** A new chat with `text` in its box, never sent. Only that chat takes it (by its id), once its box shows; if the
 *  chat could not be made, nothing gets it. */
async function draftChat(act: (id: string) => unknown, text: string) {
  const chat = await act("new-chat")
  if (typeof chat !== "string") return
  for (let i = 0; i < 50; i++, await sleep(100)) {
    const detail = { text, chat, taken: false, fromLink: true }
    dispatchEvent(new CustomEvent("practorum:compose", { detail }))
    if (detail.taken) return
  }
}

/** `open`: what a notification click opens; `act`: an action of the app menu's table (new-chat …). */
export function MacShell({ settings, open, act }: { settings: Settings; open: (t: Target) => void; act: (id: string) => unknown }) {
  useUpdateChecks(settings.autoUpdate !== false)
  const home = useRef(""); home.current = settings.practorumHome || ""
  useEffect(() => {
    const menu: Record<string, () => void> = {
      "check-updates": openUpdates, "report-bug": () => reportBug(home.current),
      diagnostics: () => dispatchEvent(new CustomEvent("practorum:help", { detail: "diagnostics" })),
    }
    const h = (e: Event) => menu[(e as CustomEvent<string>).detail]?.()
    addEventListener("practorum:menu", h); return () => removeEventListener("practorum:menu", h)
  }, [])
  // a practorum:// link the core checked (shell.rs deep_link): open a run or chat, or put a draft in a new chat's box
  const go = useRef({ open, act }); go.current = { open, act }
  useEffect(() => {
    const take = async () => {
      const link = await invoke<{ open?: Target; draft?: string } | null>("take_deep_link").catch(() => null)
      if (link?.open) go.current.open(link.open)
      else if (link?.draft) await draftChat(go.current.act, link.draft)
    }
    take()   // a link that started the app
    return onEvent("deep-link", take)
  }, [])
  useEffect(() => {   // back in the app: its notifications leave Notification Center
    const h = () => { invoke("clear_notifications").catch(() => {}) }
    addEventListener("focus", h); return () => removeEventListener("focus", h)
  }, [])
  return <UpdateDialog />
}
