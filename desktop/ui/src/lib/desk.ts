// Background mode: what the chats' agents do in the user's other apps, as the core says it. Read at the start, on each
// `desk-changed` and when the window gets the focus; every window reads it for itself, so an answer in one shows in all.
import { useEffect, useState, useSyncExternalStore } from "react"
import { invoke, onEvent, type Computer, type DeskKnown, type DeskPicture, type DeskRow } from "@/lib/tauri"

let rows: DeskRow[] = [], change = 0, reading: Promise<void> | null = null, again = false
const subs = new Set<() => void>()

/** One read at a time; a change that comes during it is read after it, so an old answer never replaces a newer one. */
export function readDesk(): Promise<void> {
  if (reading) { again = true; return reading }
  return reading = (async () => {
    do {
      again = false
      const got = await invoke<DeskRow[] | null>("desk_status").then((r) => r || [], () => rows)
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
/** A number that is new after each change, also one that `useDesk` does not show (a new picture, a confirmed list). */
const useChange = () => useSyncExternalStore(subscribe, () => change)

/** The newest picture of a chat's agent, in memory only. undefined: not read yet. `about`: what it is for; a picture read
 *  for something else is never given. */
export function useDeskPicture(chat: string, about: string, on: boolean): DeskPicture | null | undefined {
  const n = useChange(), [got, setGot] = useState<{ about: string; pic: DeskPicture | null } | null>(null)
  useEffect(() => {
    if (!on) { setGot(null); return }
    let live = true
    invoke<DeskPicture | null>("desk_picture", { chat }).then((p) => p || null, () => null).then((pic) => { if (live) setGot({ about, pic }) })
    return () => { live = false }
  }, [chat, about, on, n])
  return on && got?.about === about ? got.pic : undefined
}

/** What of a chat's app list the user confirmed here; null while that is not known or the switch is off. */
export function useDeskKnown(chat: string, computer?: Computer): DeskKnown | null {
  const n = useChange(), [got, setGot] = useState<DeskKnown | null>(null), on = !!computer?.on, list = JSON.stringify(computer?.apps)
  useEffect(() => {
    if (!on) return
    let live = true
    invoke<DeskKnown | null>("desk_confirmed", { chat }).then((k) => { if (live) setGot(k || null) }, () => {})
    return () => { live = false }
  }, [chat, on, list, n])
  return on ? got : null
}
