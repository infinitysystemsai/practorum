// Model sources (Settings → Model sources): endpoints with their own key, read from the core.
// A provider's model is named "@<id>/<model>"; the engine turns that into the CLI's flags (practorum/providers.py).
import { useSyncExternalStore } from "react"
import { isManaged } from "@/lib/managed"
import { invoke } from "@/lib/tauri"

export type ProviderKind = "openai" | "openrouter" | "ollama" | "anthropic" | "azure" | "bedrock" | "vertex"
export type Provider = { id: string; name: string; kind: ProviderKind; base_url: string; models: string[]; key?: { keychain: true }
                         key_source?: string; auth?: "bearer" | "x-api-key"; slots?: string[]
                         api_version?: string; region?: string; profile?: string; project?: string }
export type ProviderTest = { ok: boolean; detail: string; error: string; models?: string[] }   // models: the ids the endpoint listed

// kind, label, the engine it works with, default URL, key placeholder ("" = no key needed)
export const KINDS: [ProviderKind, string, string, string, string][] = [
  ["openai", "OpenAI-compatible URL", "codex", "https://", "sk-…"],
  ["openrouter", "OpenRouter", "codex", "https://openrouter.ai/api/v1", "sk-or-…"],
  ["ollama", "Ollama on this Mac", "codex", "http://localhost:11434", ""],
  ["anthropic", "Anthropic-compatible URL", "claude-code", "https://", "API key or token"],
  ["azure", "Azure OpenAI", "codex", "https://", "API key"],
  ["bedrock", "Amazon Bedrock", "claude-code", "", ""],
  ["vertex", "Google Vertex AI", "claude-code", "", ""],
]
// known services: [id, label, name, kind, base URL, the model ids their own guides name, one a line]. GitHub Copilot plans have no route: neither CLI can use one.
export const SOURCE_PRESETS: [string, string, string, ProviderKind, string, string?][] = [
  ["zai-codex", "Z.ai (Codex)", "Z.ai", "openai", "https://api.z.ai/api/v1", "glm-5.4"],
  ["zai-claude", "Z.ai (Claude Code)", "Z.ai", "anthropic", "https://api.z.ai/api/anthropic", "glm-5.4[1m]"],
  ["deepseek-codex", "DeepSeek (Codex)", "DeepSeek", "openai", "https://api.deepseek.com", "deepseek-v4-pro\ndeepseek-flash"],
  ["deepseek-claude", "DeepSeek (Claude Code)", "DeepSeek", "anthropic", "https://api.deepseek.com/anthropic", "deepseek-v4-pro\ndeepseek-flash"],
  ["kimi", "Kimi", "Kimi", "anthropic", "https://api.moonshot.ai/anthropic", "kimi-k3[1m]"],
  ["minimax", "MiniMax", "MiniMax", "anthropic", "https://api.minimax.io/anthropic", "MiniMax-M4[1m]"],
  ["xai", "xAI", "xAI", "openai", "https://api.x.ai/v1", "grok-4.7"],
  ["lmstudio-codex", "LM Studio (Codex)", "LM Studio", "openai", "http://localhost:1234/v1"],
  ["lmstudio-claude", "LM Studio (Claude Code)", "LM Studio", "anthropic", "http://localhost:1234"],
  ["vercel-codex", "Vercel AI Gateway (Codex)", "Vercel AI Gateway", "openai", "https://ai-gateway.vercel.sh/v1"],
  ["vercel-claude", "Vercel AI Gateway (Claude Code)", "Vercel AI Gateway", "anthropic", "https://ai-gateway.vercel.sh"],
]
export const kindInfo = (k: string) => KINDS.find((x) => x[0] === k) || KINDS[0]
export const modelId = (p: Provider, m: string) => `@${p.id}/${m}`

let cache: Provider[] = [], loaded = false
const subs = new Set<() => void>()
export async function loadProviders(): Promise<Provider[]> {
  try { cache = (await invoke<{ providers?: Provider[] } | null>("read_providers"))?.providers || [] } catch { cache = [] }
  subs.forEach((f) => f())
  return cache
}
export function setProviders(list: Provider[]) { cache = list; subs.forEach((f) => f()) }
const subscribe = (f: () => void) => { subs.add(f); if (!loaded) { loaded = true; loadProviders() } return () => { subs.delete(f) } }
export const useProviders = () => useSyncExternalStore(subscribe, () => cache)

/** The providers that work with an engine, as model picker groups; none where the user's company turned them off. */
export const providerGroups = (engine: string, list: Provider[]) =>
  list.filter((p) => !isManaged("DisableModelSources") && kindInfo(p.kind)[2] === engine)
    .map((p) => ({ id: p.id, name: p.name, kind: kindInfo(p.kind)[1], models: p.models.map((m): [string, string] => [modelId(p, m), m]) }))
