import type { LogRecord } from "@/lib/tauri"
import { locale, t } from "@/lib/i18n"
import { base } from "@/lib/paths"

export * from "@/lib/paths"

/** A run's name for people: its brief's first line, else its folder (run-YYYYMMDD-HHMMSS). */
export const runName = (r: { space: string; title?: string }) => r.title || base(r.space)

/** A tool's name for people: a computer-use call reads "Computer use: set text" (Codex gives the server apart, as `detail`). */
export function toolName(name = "", detail = "") {
  const own = /^mcp__practorum_(?:computer|mac)__(\w+)$/.exec(name)?.[1] ?? (/^practorum_(computer|mac)$/.test(detail) ? name : "")
  return own ? t("Computer use: {tool}", { tool: own.replaceAll("_", " ") }) : name
}
/** Names an agent may have written, as names: “Notes”, “Safari” and 3 more. */
export const quoteNames = (names: string[], more = 0) => names.map((n) => `“${n}”`).join(", ") + (more ? " " + t("and {n} more", { n: more }) : "")

export function age(secs: number, now = Date.now() / 1000) {
  const d = Math.max(0, now - secs)
  if (d < 60) return t("now")
  if (d < 3600) return t("{n}m", { n: Math.floor(d / 60) })
  if (d < 86400) return t("{n}h", { n: Math.floor(d / 3600) })
  return t("{n}d", { n: Math.floor(d / 86400) })
}

export function logMessage(r: LogRecord): string {
  const a = r.attempt, feature = String(r.feature)
  const attempt = a ? " " + t("(attempt {n})", { n: a }) : ""
  const secs = r.duration != null ? ` (${r.duration}s)` : ""
  switch (r.event) {
    case "plan_start": return t("Planning from brief")
    case "plan_done": return t("Plan ready · {n} features", { n: ((r.features as unknown[]) || []).length })
    case "spawn": return t("Handed to a builder · {feature}", { feature }) + attempt
    case "worker_start": return t("Builder started · {feature}", { feature }) + (r.sandbox ? " · " + t("sandboxed ({name})", { name: String(r.sandbox) }) : "")
    case "warning": return t("Warning: {text}", { text: r.text || "" })
    case "hidden_secret": return r.status === "refused"
      ? t("A tool did not accept Practorum's certificate for {host}, so it got no key. Turn off “Hide from the agent” for {name}, or use another tool.", { host: String(r.host), name: String(r.name) })
      : t("{name} went to {host} with {n} requests, and the agent did not see it", { name: String(r.name), host: String(r.host), n: Number(r.times) })
    case "secret_found": return t("Secret scan stopped the commit · {feature}", { feature }) + attempt
    case "secret_override": return t("Committed {feature} past the secret scan: {reason}", { feature, reason: String(r.reason || "") })
    case "question": {
      const text = r.kind === "permission" ? (r.tool ? t("use {tool}?", { tool: String(r.tool) }) : t("use a tool?")) : r.text || ""
      return r.feature ? t("Question · {feature}: {text}", { feature, text }) : t("Question: {text}", { text })
    }
    case "answer": return r.timeout ? t("No answer in time") : r.closed ? t("Question closed without an answer") : t("Answered: {text}", { text: r.text || "" })
    case "worktree_setup": return (r.ok ? t("Worktree setup done · {feature}", { feature }) : t("Worktree setup failed · {feature}", { feature })) + secs
    case "handoff": return t("Commit {id} · {feature}", { id: String(r.commitId || "-"), feature })
    case "merged": return t("Merged {feature} → main", { feature })
    case "validation_failed":
    case "feature_failed": return t("Checks failed · {feature}", { feature }) + attempt
    case "merge_conflict": return t("Merge conflict · {feature}, retrying", { feature })
    case "milestone_check": return (r.ok ? t("Whole-repo check passed") : t("Whole-repo check failed")) + (r.milestone ? " · " + r.milestone : "")
      + (r.repair ? " · " + t("repair {id} added", { id: String(r.repair) }) : "") + (r.ok ? "" : `: ${r.detail || ""}`)
    case "user_test": {
      const rs = (r.results as { ok: boolean | null }[]) || [], untried = rs.filter((x) => x.ok === null).length   // null: not tried, with the app's reason
      const n = { n: rs.filter((x) => x.ok).length, total: rs.length, untried }
      return (r.skipped || (untried && untried === rs.length) ? t("User test not tried") : r.ok ? t("User test passed") : t("User test failed")) + (r.milestone ? " · " + r.milestone : "")
        + " " + (untried ? t("({n}/{total} scenarios, {untried} not tried)", n) : t("({n}/{total} scenarios)", n))
    }
    case "notice": return String(r.text || "")
    case "feature_skipped": return r.because ? t("Skipped {feature} (it waits on {because})", { feature, because: String(r.because) }) : t("Skipped {feature} by you", { feature })
    case "readiness": {
      const cs = (r.checks as { ok: boolean }[]) || [], n = { n: cs.filter((x) => x.ok).length, total: cs.length }
      return r.ok ? t("Readiness passed ({n}/{total} checks)", n) : r.mode === "warn" ? t("Readiness failed (warning only) ({n}/{total} checks)", n) : t("Readiness failed ({n}/{total} checks)", n)
    }
    case "replan": return t("Re-planned {feature} → {into}", { feature, into: ((r.into as string[]) || []).join(", ") })
    case "judge": {
      const by = String(r.by || t("reviewer"))
      return r.ok ? t("Review passed · {feature} ({by})", { feature, by }) : t("Review failed · {feature} ({by})", { feature, by })
    }
    case "issue_review": {
      const open = ((r.results as { issue: string; ok: boolean }[]) || []).filter((x) => !x.ok).map((x) => x.issue), by = String(r.by || t("reviewer"))
      return (r.ok ? t("Builder's issues handled · {feature} ({by})", { feature, by }) : t("Builder's issues still open · {feature} ({by})", { feature, by }))
        + (open.length ? `: ${open.join("; ")}` : "")
    }
    case "service": return (r.ok ? t("Service {name} up on port {port}", { name: String(r.name), port: String(r.port) }) : t("Service {name} did not start", { name: String(r.name) })) + secs
    case "merge_waiting": return r.risk === "high" ? t("Waiting for your yes to merge · {feature} · high risk", { feature }) : t("Waiting for your yes to merge · {feature}", { feature })
    case "merge_answer": return (r.ok ? t("You said yes to merge · {feature}", { feature }) : t("You sent it back · {feature}", { feature })) + (r.note ? `: ${r.note}` : "")
    case "plan_ready": return t("Waiting for your approval")
    case "model": return t("Model · {name}", { name: String(r.model || "") })
    case "resume_start": return t("Resumed · keeping {n}", { n: ((r.done as unknown[]) || []).length })
    case "run_done": return t("Run done")
    case "run_paused": return t("Paused: {reason}", { reason: String(r.reason || t("usage limit")) })
      + (r.resume_at ? " · " + t("goes on at {time}", { time: clock(Number(r.resume_at)) }) : "")
    case "run_resumed": return t("Resumed after the pause")
    case "run_failed": return r.feature ? t("Run failed · {feature}", { feature }) : t("Run failed")
    case "reasoning": return String(r.text || "")
    case "agent_message": return String(r.text || "")
    case "tool_call": return `${r.name || t("tool")} · ${t(String(r.status || "running"))}`
    case "tool_result": return r.ok ? "✓ " + t("ok") : "✗ " + t("failed")
    case "usage": return t("Used {n} tokens", { n: tokens(usedTokens(r)) })
      + (typeof r.cost_usd === "number" ? ` · ${usd(r.cost_usd)}` : "")
    default: return r.event || t("event")
  }
}

export const tokens = (n: number) => (n >= 1e6 ? (n / 1e6).toFixed(1) + "M" : n >= 1e3 ? Math.round(n / 1e3) + "K" : String(n))
export const usd = (n: number) => "$" + (n < 10 ? n.toFixed(2) : Math.round(n).toString())
export function duration(ms: number) {
  const s = Math.max(0, Math.round(ms / 1000))
  if (s < 60) return s + "s"
  const m = Math.floor(s / 60)
  return m < 60 ? `${m}m ${s % 60}s` : `${Math.floor(m / 60)}h ${m % 60}m`
}

/** A run whose engine works or waits for something: it can be stopped, and not deleted. */
export const isLive = (status?: string) => status === "running" || status === "merge_waiting" || status === "paused"

/** Time and spend of a run, from its records: first to last record (to now while it runs), summed usage. */
export function runStats(log: LogRecord[], running: boolean, now = Date.now()) {
  const times = log.map((r) => Date.parse(r.ts || "")).filter((t) => !Number.isNaN(t))
  // a fold, not a spread: a log of 130,000 records would overflow the stack
  const start = times.length ? times.reduce((a, b) => Math.min(a, b)) : 0
  const end = running ? now : times.length ? times.reduce((a, b) => Math.max(a, b)) : 0
  let total = 0, cost = 0, priced = false
  for (const r of log) {
    if (r.event !== "usage") continue
    total += usedTokens(r)
    if (typeof r.cost_usd === "number") { cost += r.cost_usd; priced = true }
  }
  return { elapsedMs: start ? end - start : 0, tokens: total, costUsd: priced ? cost : null }
}

/** Every token the model read or wrote in one call, cached reads included. */
const usedTokens = (r: LogRecord) => Number(r.input_tokens || 0) + Number(r.cached_tokens || 0) + Number(r.output_tokens || 0)

/** Epoch seconds as a local time ("14:05", or "Fri, Dec 18, 14:05" when not today: a weekday alone can be a week off). */
export function clock(epoch: number) {
  const d = new Date(epoch * 1000), today = new Date().toDateString() === d.toDateString()
  return d.toLocaleString(locale(), today ? { hour: "2-digit", minute: "2-digit" } : { weekday: "short", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })
}
