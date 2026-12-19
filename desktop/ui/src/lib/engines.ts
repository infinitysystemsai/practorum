import { useSyncExternalStore } from "react"
import { invoke } from "@/lib/tauri"
import MODEL_LIST from "@/lib/models.json"

export const ENGINES = [
  { id: "claude-code", name: "Claude Code", note: "subscription" },
  { id: "codex", name: "Codex", note: "subscription" },
  { id: "fake", name: "Fake", note: "demo, no keys" },
]
/** Where each agent CLI's install steps are. */
export const INSTALL_URL: Record<string, string> = { "claude-code": "https://docs.anthropic.com/en/docs/claude-code/setup", codex: "https://github.com/openai/codex" }
type Model = { id: string; label: string; cost?: string; added?: string; deprecated?: string }
const LIST = MODEL_LIST as unknown as Record<string, Model[]>
// known models per engine ("" = the engine's own default), from models.json; retired ones are left out
export const MODELS: Record<string, [string, string][]> = {
  ...Object.fromEntries(Object.entries(LIST).filter(([k]) => !k.startsWith("_")).map(([e, l]) => [e, l.filter((m) => !m.deprecated).map((m): [string, string] => [m.id, m.label])])),
  "": [["", "—"]],
}
const all = Object.values(LIST).filter(Array.isArray).flat()
// relative cost per token against the engine's other models: $ least, $$$ most (a hint, not a price)
export const COST: Record<string, string> = Object.fromEntries(all.filter((m) => m.cost).map((m) => [m.id, m.cost!]))
/** A model that joined the list in the last 30 days. */
export const isNew = (id: string) => { const a = all.find((m) => m.id === id && !m.deprecated)?.added; return !!a && Date.now() - Date.parse(a) < 30 * 86400e3 }
/** A retired model's replacement and both names, or null for a model that is not retired. */
export function retired(engine: string, id: string): { to: string; from: string; toName: string } | null {
  const m = (LIST[engine] || []).find((x) => x.id === id && x.deprecated)
  if (m) return { to: m.deprecated!, from: m.label, toName: (LIST[engine] || []).find((x) => x.id === m.deprecated)?.label || m.deprecated! }
  const to = engine === "codex" ? codexOld[id] : undefined, name = (x: string) => codex.find(([c]) => c === x)?.[1] || x
  return to ? { to, from: name(id), toName: name(to) } : null
}
// the models the installed Codex offers and the ones it retired (the core reads its own catalog cache), asked for once,
// when a picker first shows
let codex: [string, string][] = [], codexOld: Record<string, string> = {}, asked = false
const subs = new Set<() => void>()
const subscribe = (f: () => void) => {
  subs.add(f)
  if (!asked) {
    asked = true
    invoke<[string, string][]>("codex_models").then((l) => { codex = l || []; subs.forEach((g) => g()) }, () => {})
    invoke<[string, string][]>("codex_retired").then((r) => {
      codexOld = Object.fromEntries((Array.isArray(r) ? r : []).filter((x) => Array.isArray(x) && typeof x[0] === "string" && typeof x[1] === "string"))
      codex = [...codex]; subs.forEach((g) => g())   // a new list: the pickers draw again, now with the replacements
    }, () => {})
  }
  return () => { subs.delete(f) }
}
/** An engine's models: the ones known here, and for Codex the ones the installed CLI lists. */
export function useModels(engine: string): [string, string][] {
  const extra = useSyncExternalStore(subscribe, () => codex)
  const base = MODELS[engine] || MODELS[""]
  return engine === "codex" ? [...base, ...extra.filter(([id]) => !base.some(([b]) => b === id))] : base
}

const RECENT = "practorum.recentModels"
/** The last picks of an engine's models (not the default), newest first. */
export function recentModels(engine: string): string[] {
  try { const r = JSON.parse(localStorage.getItem(RECENT) || "{}")[engine]; return Array.isArray(r) ? r.filter((x) => typeof x === "string") : [] } catch { return [] }
}
export function rememberModel(engine: string, model: string) {
  if (!model) return
  let all: Record<string, string[]> = {}
  try { all = JSON.parse(localStorage.getItem(RECENT) || "{}") || {} } catch { /* a bad value starts over */ }
  all[engine] = [model, ...recentModels(engine).filter((m) => m !== model)].slice(0, 3)
  try { localStorage.setItem(RECENT, JSON.stringify(all)) } catch { /* storage full: kept for this session only */ }
}

export const engineName = (id?: string) => ENGINES.find((e) => e.id === id)?.name ?? "None"
// reasoning effort per run role ("" = the CLI's own default)
export const EFFORTS: [string, string][] = [["", "Default effort"], ["low", "Low effort"], ["medium", "Medium effort"], ["high", "High effort"]]
// the levels each CLI takes, as EFFORTS in practorum/engine/cli_agent.py (any other is dropped there)
const LEVELS: Record<string, [string, string][]> = {
  "claude-code": [...EFFORTS.slice(1), ["xhigh", "Extra high effort"], ["max", "Max effort"]],
  codex: [["minimal", "Minimal effort"], ...EFFORTS.slice(1)],
}
/** The efforts `engine` takes, its own default first. */
export const effortsFor = (engine: string): [string, string][] => [EFFORTS[0], ...(LEVELS[engine] || EFFORTS.slice(1))]
