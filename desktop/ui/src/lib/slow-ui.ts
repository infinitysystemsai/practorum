// Slow UI: long tasks and long animation frames, with the view they happened in, kept in memory (never sent anywhere)
// for Settings → Diagnostics. The view comes from the `view:<mode>` acts App sends when a view opens.

export type Slow = { ms: number; kind: "task" | "frame"; view: string; at: number }
const MAX = 50, MIN_MS = 100
const seen: Slow[] = []
let view = "start"

/** The slowest moments so far, slowest first. */
export const slowest = (n = 10) => [...seen].sort((a, b) => b.ms - a.ms).slice(0, n)

export function recordSlowUi() {
  addEventListener("practorum:did", (e) => { const a = String((e as CustomEvent).detail); if (a.startsWith("view:")) view = a.slice(5) })
  const keep = (kind: Slow["kind"]) => (list: PerformanceObserverEntryList) => {
    for (const e of list.getEntries()) {
      if (e.duration < MIN_MS) continue
      seen.push({ ms: Math.round(e.duration), kind, view, at: Date.now() })
      if (seen.length > MAX) seen.splice(seen.indexOf(slowest(MAX).at(-1)!), 1)   // drop the quickest: the worst stay
    }
  }
  for (const [type, kind] of [["longtask", "task"], ["long-animation-frame", "frame"]] as const) {
    try { new PerformanceObserver(keep(kind)).observe({ type, buffered: true }) } catch { /* not in this webview */ }
  }
}
