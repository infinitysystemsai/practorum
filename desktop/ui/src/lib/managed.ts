// The settings a company put on this computer (managed.rs, practorum/managed.py). The core and the engine keep to them;
// the app shows them and locks its own settings that they decide.
import { useSyncExternalStore } from "react"
import { ENGINES } from "@/lib/engines"
import { invoke } from "@/lib/tauri"

export type Managed = { values: Record<string, boolean | string | string[] | null>; problems: Record<string, string>; unknown: string[]; damaged: string | null }
let now: Managed = { values: {}, problems: {}, unknown: [], damaged: null }, asked = false
const subs = new Set<() => void>()
const load = () => invoke<Managed | null>("managed_settings").then((m) => {
  if (!m?.values || JSON.stringify(m) === JSON.stringify(now)) return
  now = m; subs.forEach((f) => f())
}, () => {})
const subscribe = (f: () => void) => {
  subs.add(f)
  if (!asked) { asked = true; load(); addEventListener("focus", load) }   // an administrator may change them while the app is open
  return () => { subs.delete(f) }
}
export const useManaged = () => useSyncExternalStore(subscribe, () => now)

/** Whether the company decides this: a switch that it leaves off decides nothing. */
export const isManaged = (key: string) => key in now.values && now.values[key] !== false

export const agentAllowed = (engine: string) => { const l = now.values.AllowedAgents; return !engine || !Array.isArray(l) || l.includes(engine) }
/** The agent to start with: the user's, or the first one that the company allows. */
export const agentFor = (engine: string) => agentAllowed(engine) ? engine : ENGINES.find((e) => agentAllowed(e.id))?.id ?? engine

const LEVELS = ["off", "low", "medium", "high", "full"]
export const tooHigh = (level: string) => LEVELS.indexOf(level) > LEVELS.indexOf(String(now.values.HighestAccessLevel ?? "full"))
