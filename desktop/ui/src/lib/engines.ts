import { useSyncExternalStore } from "react"
import { invoke } from "@/lib/tauri"
import MODEL_LIST from "@/lib/models.json"

export const ENGINES = [
  { id: "claude-code", name: "Claude Code", note: "subscription" },
  { id: "codex", name: "Codex", note: "subscription" },
  { id: "grok", name: "Grok Build", note: "subscription" },
  { id: "fake", name: "Fake", note: "demo, no keys" },
]
/** Where each agent CLI's install steps are. */
export const INSTALL_URL: Record<string, string> = { "claude-code": "https://docs.anthropic.com/en/docs/claude-code/setup", codex: "https://github.com/openai/codex", grok: "https://docs.grok.com/build/overview" }
/** Windows: the command that installs each agent CLI inside WSL, where the agents run (their install pages lead to the Windows one). */
export const INSTALL_IN_WSL: Record<string, string> = { "claude-code": "curl -fsSL https://claude.ai/install.sh | bash",
  codex: "curl -fsSL https://chatgpt.com/codex/install.sh | sh", grok: "curl -fsSL https://x.ai/cli/install.sh | bash" }
/** The command that signs each agent CLI in. */
export const SIGN_IN: Record<string, string> = { "claude-code": "claude auth login", codex: "codex login", grok: "grok login" }
type Model = { id: string; label: string; deprecated?: string }
const LIST = MODEL_LIST as unknown as Record<string, Model[]>
// known models per engine ("" = the engine's own default), from models.json; retired ones are left out
export const MODELS: Record<string, [string, string][]> = {
  ...Object.fromEntries(Object.entries(LIST).filter(([k]) => !k.startsWith("_")).map(([e, l]) => [e, l.filter((m) => !m.deprecated).map((m): [string, string] => [m.id, m.label])])),
  "": [["", "—"]],
}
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

export const engineName = (id?: string) => ENGINES.find((e) => e.id === id)?.name ?? "None"
// reasoning effort per run role ("" = the CLI's own default)
export const EFFORTS: [string, string][] = [["", "Default effort"], ["low", "Low effort"], ["medium", "Medium effort"], ["high", "High effort"]]
// the levels each CLI takes, as EFFORTS in practorum/engine/cli_agent.py (any other is dropped there)
const LEVELS: Record<string, [string, string][]> = {
  "claude-code": [...EFFORTS.slice(1), ["xhigh", "Extra high effort"], ["max", "Max effort"]],
  codex: [["minimal", "Minimal effort"], ...EFFORTS.slice(1)],
}
/** The levels `engine` takes, lowest first, without the CLI's own default (the chat's effort slider). */
export const effortLevels = (engine: string): [string, string][] => LEVELS[engine] || EFFORTS.slice(1)
/** The first of `want` that `engine` takes as a level, else High: where a chat's effort slider starts. */
export const startLevel = (engine: string, ...want: (string | undefined)[]) => {
  const l = effortLevels(engine); return want.find((w) => l.some(([v]) => v === w)) ?? (l.some(([v]) => v === "high") ? "high" : l[l.length - 1][0])
}
/** The efforts `engine` takes, its own default first. */
export const effortsFor = (engine: string): [string, string][] => [EFFORTS[0], ...effortLevels(engine)]
