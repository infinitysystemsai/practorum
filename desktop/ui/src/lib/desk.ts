// Background mode: what the chats' agents do in the user's other apps, as the core says it. Read at the start, on each
// `desk-changed` and when the window gets the focus; every window reads it for itself, so an answer in one shows in all.
import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type RefObject } from "react"
import { invoke, onEvent, type Computer, type DeskKnown, type DeskPicture, type DeskRow, type DeskRules, type StopKeys } from "@/lib/tauri"
import { COMPUTER, here, MAC } from "@/lib/platform"
import { keyOf, keySigns, signsOf, type Shortcut } from "@/lib/shortcuts"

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

let stop: StopKeys = { keys: "", now: "idle" }, asked = 0
const stopSubs = new Set<() => void>()
function readStopKeys() {
  const mine = ++asked
  invoke<StopKeys | null>("stop_keys").catch(() => null).then((s) => {
    if (mine !== asked) return
    stop = s || { keys: "", now: "idle" }; stopSubs.forEach((f) => f())
  })
}
function subscribeStopKeys(f: () => void) {
  stopSubs.add(f)
  if (!asked && COMPUTER) { onEvent("stop-keys-changed", readStopKeys); addEventListener("focus", readStopKeys); readStopKeys() }
  return () => { stopSubs.delete(f) }
}
let calls = 0
/** A call that may overtake another one: the core ignores one with a lower number. The clock makes it go up in all windows. */
export const tellStopKeys = (cmd: "set_stop_keys" | "pause_stop_keys", args: Record<string, unknown>) =>
  invoke(cmd, { ...args, n: calls = Math.max(calls + 1, Date.now()) })

/** The keys that stop every agent from any app, as the core has them. `signs`: what to show, only while they work.
 *  `signsOf`: the keys of any entry; these as they are pressed on this keyboard, where "." may need ⇧. `shift`: the core added ⇧
 *  to the default, which types a character on one of the user's keyboards. */
export function useStopKeys() {
  const { now, keys, choice, shift, words } = useSyncExternalStore(subscribeStopKeys, () => stop)
  return { now, shift: !!shift, signs: now !== "works" ? "" : words ? keys : MAC ? keySigns(keys).join("") : keySigns(keys).map(here).join("+"),
    signsOf: (s: Shortcut, all?: Record<string, string>) => s.everywhere && choice === keyOf(s, all) ? (words ? [keys] : keySigns(keys).map(here)) : signsOf(s, all) }
}

/** The newest picture of a chat's or a job's agent, in memory only; null: there is none, undefined: not read yet. `row`: its
 *  picture is read again only when that says it is another one. `about`: what it is for; one read for something else is never given. */
export function useDeskPicture(row: DeskRow | undefined, about: string, on: boolean): DeskPicture | null | undefined {
  const chat = row?.chat, job = row?.job, key = JSON.stringify(row?.picture ?? null), read = on && !!(chat || job) && key !== "null"
  const [got, setGot] = useState<{ about: string; pic: DeskPicture | null } | null>(null)
  useEffect(() => {
    if (!read) { setGot(null); return }
    let live = true
    const asked = chat ? invoke<DeskPicture | null>("desk_picture", { chat }) : invoke<DeskPicture | null>("desk_wait_picture", { job })
    asked.then((p) => p || null, () => null).then((pic) => { if (live) setGot({ about, pic }) })
    return () => { live = false }
  }, [chat, job, about, read, key])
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

/** The rules of Settings › Computer use. undefined: not read yet; null: it failed. */
export function useDeskRules(want: boolean): DeskRules | null | undefined {
  const n = useChange(), [got, setGot] = useState<DeskRules | null | undefined>(undefined)
  useEffect(() => {
    if (!want) { setGot(undefined); return }
    let live = true
    invoke<DeskRules | null>("desk_rules").then((r) => r || null, () => null).then((r) => { if (live) setGot(r) })
    return () => { live = false }
  }, [want, n])
  return got
}

const STILL = 500
/** Whether all of `el` can be seen in `root`, with nothing on top. */
function seen(root: HTMLElement, el: Element) {
  const r = el.getBoundingClientRect()
  return r.width > 0 && [[r.left + 3, r.top + 3], [r.right - 3, r.bottom - 3]].every(([x, y]) => root.contains(document.elementFromPoint(x, y)))
}
/** The parts of `root` a yes hangs on: its answers (`data-yes`), and what they count for (`data-read`, with a name). */
const parts = (root: HTMLElement | null, what: string) => root ? [...root.querySelectorAll<HTMLElement>(`[data-${what}]`)] : []
/** A click meant for something else is no yes: `armed` only after what is asked (`key`) stood still for half a second, in
 *  sight of the user. A window that gets the focus, a page or chat that comes back, a dialog that closes and a text that comes
 *  into sight start it anew. `read`: the texts in sight now; `all`: each was in sight since `key` changed. `now` asks once
 *  more, at the click. Nothing is looked at unless `on`. */
export function useArmed(key: string, root: RefObject<HTMLElement | null>, on: boolean) {
  const [was, setWas] = useState(key), [armed, setArmed] = useState(false), [read, setRead] = useState(""), [all, setAll] = useState(false), since = useRef(Infinity)
  if (was !== key) { setWas(key); setArmed(false); setRead(""); setAll(false) }
  useEffect(() => {
    if (!on) return
    const anew = () => { since.current = performance.now(); setArmed(false) }, ever = new Set<HTMLElement>()
    let last = ""
    const look = () => {
      const el = root.current, texts = parts(el, "read"), here = texts.filter((x) => seen(el!, x)), names = here.map((x) => x.dataset.read).join(" ")
      here.forEach((x) => ever.add(x))
      setRead(names); setAll(texts.every((x) => ever.has(x)))
      if (names !== last || !el || !parts(el, "yes").every((b) => seen(el, b))) anew()
      else if (performance.now() - since.current >= STILL) setArmed(true)
      last = names
    }
    anew(); look()
    const id = setInterval(look, 50)
    addEventListener("focus", anew); addEventListener("blur", anew); document.addEventListener("visibilitychange", anew)
    return () => { since.current = Infinity; clearInterval(id); removeEventListener("focus", anew); removeEventListener("blur", anew); document.removeEventListener("visibilitychange", anew) }
  }, [key, root, on])
  const now = useCallback((...texts: string[]) => {
    const el = root.current
    return performance.now() - since.current >= STILL && !!el && parts(el, "yes").every((b) => seen(el, b)) && parts(el, "read").every((x) => !texts.includes(x.dataset.read!) || seen(el, x))
  }, [root])
  return { armed: on && armed && was === key, read: read.split(" "), all, now }
}
