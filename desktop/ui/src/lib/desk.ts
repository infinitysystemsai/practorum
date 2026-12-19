// Background mode: what the chats' agents do in the user's other apps, as the core says it. Read at the start, on each
// `desk-changed` and when the window gets the focus; every window reads it for itself, so an answer in one shows in all.
import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type RefObject } from "react"
import { invoke, onEvent, type Computer, type DeskKnown, type DeskPicture, type DeskRow } from "@/lib/tauri"

let rows: DeskRow[] = [], failed = false, change = 0, reading: Promise<void> | null = null, again = false
const subs = new Set<() => void>()

/** One read at a time; a change that comes during it is read after it, so an old answer never replaces a newer one. */
export function readDesk(): Promise<void> {
  if (reading) { again = true; return reading }
  return reading = (async () => {
    do {
      again = false
      const got = await invoke<DeskRow[] | null>("desk_status").then((r) => { failed = false; return r || [] }, () => { failed = true; return rows })
      if (JSON.stringify(got) !== JSON.stringify(rows)) rows = got
      change++
      subs.forEach((f) => f())
    } while (again)
    reading = null
  })()
}

let started = false
function subscribe(f: () => void) {
  subs.add(f)
  if (!started) { started = true; onEvent("desk-changed", readDesk); addEventListener("focus", readDesk); readDesk() }
  return () => { subs.delete(f) }
}

/** Which chat works in which app, and the question that waits. */
export const useDesk = () => useSyncExternalStore(subscribe, () => rows)
/** Whether the last read of it failed: the rows may be old. */
export const useDeskFailed = () => useSyncExternalStore(subscribe, () => failed)
/** A number that is new after each change, also one that `useDesk` does not show (a confirmed list). */
const useChange = () => useSyncExternalStore(subscribe, () => change)

/** The newest picture of a chat's agent, in memory only; null: there is none, undefined: not read yet. `row`: its picture
 *  is read again only when that says it is another one. `about`: what it is for; one read for something else is never given. */
export function useDeskPicture(row: DeskRow | undefined, about: string, on: boolean): DeskPicture | null | undefined {
  const chat = row?.chat, key = JSON.stringify(row?.picture ?? null), read = on && !!chat && key !== "null"
  const [got, setGot] = useState<{ about: string; pic: DeskPicture | null } | null>(null)
  useEffect(() => {
    if (!read) { setGot(null); return }
    let live = true
    invoke<DeskPicture | null>("desk_picture", { chat }).then((p) => p || null, () => null).then((pic) => { if (live) setGot({ about, pic }) })
    return () => { live = false }
  }, [chat, about, read, key])
  return !read ? (on ? null : undefined) : got?.about === about ? got.pic : undefined
}

/** What of a chat's app list the user confirmed here. undefined: not known yet for this list; null: it could not be read. */
export function useDeskKnown(chat: string, computer: Computer | undefined, want: boolean): DeskKnown | null | undefined {
  const n = useChange(), key = want ? JSON.stringify([chat, !!computer?.on, computer?.apps]) : "", [got, setGot] = useState<{ key: string; known: DeskKnown | null } | null>(null)
  useEffect(() => {
    if (!key) { setGot(null); return }
    let live = true
    invoke<DeskKnown | null>("desk_confirmed", { chat }).then((k) => k || null, () => null).then((known) => { if (live) setGot({ key, known }) })
    return () => { live = false }
  }, [chat, key, n])
  return key && got?.key === key ? got.known : undefined
}

const STILL = 500
/** Whether all of each `what` in `root` can be seen, with nothing on top. */
function inSight(root: HTMLElement | null, what = "[data-yes]") {
  const all = [...root?.querySelectorAll(what) ?? []]
  return !!root && all.every((b) => {
    const r = b.getBoundingClientRect()
    return r.width > 0 && [[r.left + 3, r.top + 3], [r.right - 3, r.bottom - 3]].every(([x, y]) => root.contains(document.elementFromPoint(x, y)))
  })
}
/** A click meant for something else is no yes: `armed` only after what is asked (`key`) stood still for half a second, in
 *  sight of the user. A window that gets the focus, a page or chat that comes back and a dialog that closes start it anew.
 *  `now` asks once more, at the click. `read`: all of the `[data-read]` text is in sight too. */
export function useArmed(key: string, root: RefObject<HTMLElement | null>) {
  const [was, setWas] = useState(key), [on, setOn] = useState(false), [read, setRead] = useState(false), since = useRef(Infinity)
  if (was !== key) { setWas(key); setOn(false) }
  useEffect(() => {
    const anew = () => { since.current = performance.now(); setOn(false) }
    anew()
    const id = setInterval(() => { setRead(inSight(root.current, "[data-read]")); if (!inSight(root.current)) anew(); else if (performance.now() - since.current >= STILL) setOn(true) }, 50)
    addEventListener("focus", anew); addEventListener("blur", anew); document.addEventListener("visibilitychange", anew)
    return () => { clearInterval(id); removeEventListener("focus", anew); removeEventListener("blur", anew); document.removeEventListener("visibilitychange", anew) }
  }, [key, root])
  const now = useCallback(() => performance.now() - since.current >= STILL && inSight(root.current), [root])
  return { armed: on && was === key, read, now }
}
