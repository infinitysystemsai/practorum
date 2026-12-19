// What a chat's view holds that must outlive it: the view remounts for each chat (App renders it with key={chat}),
// so its draft, attachments, queued messages, a Stop's hold on the queue and the "while away" recaps live here, per
// chat id, for as long as the app runs. With `persist` a value also survives a quit or an update (localStorage).
import { useCallback, useEffect, useState } from "react"

const kept = new Map<string, Record<string, unknown>>()
const storeKey = (chat: string, key: string) => "practorum.kept:" + chat + ":" + key
const views = new Map<string, Set<(v: unknown) => void>>()   // each mounted view of a kept value, by its store key

/** Whether this chat's view was opened since the app started (it then holds values in memory). */
export const openedThisSession = (chat: string) => kept.has(chat)

/** A persisted value of a chat, or undefined. */
export function storedKept<T>(chat: string, key: string): T | undefined {
  try {
    const raw = localStorage.getItem(storeKey(chat, key))
    return raw == null ? undefined : (JSON.parse(raw) as T)
  } catch { return undefined }
}

/** A deleted chat's kept values go too: its draft, files and queue would otherwise fill the storage for good. */
export function forgetChat(chat: string) {
  kept.delete(chat)
  try { for (const k of Object.keys(localStorage)) if (k.startsWith(storeKey(chat, ""))) localStorage.removeItem(k) } catch { /* storage off */ }
}

function store(chat: string, key: string, value: unknown, initial: unknown) {
  try {
    if (JSON.stringify(value) === JSON.stringify(initial)) localStorage.removeItem(storeKey(chat, key))
    else localStorage.setItem(storeKey(chat, key), JSON.stringify(value))
  } catch { /* storage full or off: the value still lives for this session */ }
}

/** useState kept per chat id: a chat opened again starts from what it held when it was left; `persist` keeps it
 *  across restarts too. Views of the same chat at once (a tile, a track's, one kept in the background) share it:
 *  a set in one shows in the others, and a set from a view that has just closed (a send that ends after it) still lands. */
export function useKept<T>(chat: string, key: string, initial: T, persist = false): [T, (v: T | ((prev: T) => T)) => void] {
  const now = () => (kept.get(chat)?.[key] as T | undefined) ?? (persist ? storedKept<T>(chat, key) : undefined) ?? initial
  const [value, setValue] = useState<T>(() => {
    if (!kept.has(chat)) kept.set(chat, {})   // opened in this session from now on
    return now()
  })
  useEffect(() => {
    const k = storeKey(chat, key), f = (v: unknown) => setValue(v as T)
    let s = views.get(k)
    if (!s) views.set(k, (s = new Set()))
    s.add(f)
    return () => { s.delete(f) }
  }, [chat, key])
  const set = useCallback((v: T | ((prev: T) => T)) => {
    const next = typeof v === "function" ? (v as (p: T) => T)(now()) : v
    kept.set(chat, { ...kept.get(chat), [key]: next })
    if (persist) store(chat, key, next, initial)
    setValue(next)
    views.get(storeKey(chat, key))?.forEach((f) => f(next))
  }, [chat, key, persist])  // eslint-disable-line react-hooks/exhaustive-deps -- `initial` is a constant per call site
  return [value, set]
}
