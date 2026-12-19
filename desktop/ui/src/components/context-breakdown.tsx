import { useState } from "react"
import { Button } from "@/components/ui/button"
import { t } from "@/lib/i18n"
import { cn } from "@/lib/utils"

// a `context` record (practorum/chat.py parse_context): claude's own /context report
type Category = { name: string; tokens: number; pct: string; kind: "used" | "free" | "reserved" | "deferred" }
export type ContextRecord = { used: number; window: number; model: string; categories: Category[]; tabs: Record<string, { name: string; source: string; tokens: number }[]> }
const KIND_NOTE: Record<string, string> = { free: "free", reserved: "kept for compacting", deferred: "deferred: loaded when searched" }
const num = (n: number) => n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n)

/** The context by category, with a tab per list the CLI reports (MCP tools, agents, skills, memory files). */
export function ContextBreakdown({ rec, onRefresh }: { rec?: ContextRecord; onRefresh?: () => void }) {
  const tabs = Object.keys(rec?.tabs || {}), [tab, setTab] = useState("")
  const rows = rec?.tabs[tab] || []
  return (
    <div className="flex flex-col gap-3">
      {rec && <>
        <ul id="context-categories" className="flex flex-col gap-1 text-xs" aria-label={t("Context by category")}>
          {rec.categories.map((c) => (
            <li key={c.name} data-name={c.name} className="grid grid-cols-[1fr_auto_4rem] items-center gap-2">
              <span className={cn("truncate", c.kind !== "used" && "text-muted-foreground")}>{c.name}{c.kind !== "used" && <span className="sr-only"> ({t(KIND_NOTE[c.kind])})</span>}</span>
              <span className="tabular-nums">{num(c.tokens)}</span>
              <span className="h-1.5 overflow-hidden rounded-full bg-muted" aria-hidden><span className={cn("block h-full", c.kind === "used" ? "bg-brand" : "bg-muted-foreground/40")}
                style={{ width: `${Math.min(100, (c.tokens / Math.max(1, rec.window)) * 100 * 4)}%` }} /></span>
            </li>
          ))}
        </ul>
        {tabs.length > 0 && <div id="context-tabs" className="flex flex-wrap gap-1" role="group" aria-label={t("Lists")}>
          {tabs.map((x) => <button key={x} data-tab={x} aria-pressed={tab === x} onClick={() => setTab(tab === x ? "" : x)}
            className={cn("rounded-full border px-2.5 py-0.5 text-xs text-muted-foreground hover:text-foreground", tab === x && "border-brand bg-brand/10 text-foreground")}>{x}</button>)}
        </div>}
        {tab && <ul id="context-rows" className="max-h-48 overflow-y-auto rounded-md border text-xs">
          {rows.map((r, i) => <li key={i} className="grid grid-cols-[1fr_auto_auto] gap-2 border-b px-2 py-1 last:border-0">
            <code className="truncate font-mono" title={r.name}>{r.name}</code><span className="text-muted-foreground">{r.source}</span><span className="tabular-nums">{num(r.tokens)}</span></li>)}
        </ul>}
      </>}
      {onRefresh && <Button id="context-breakdown" size="xs" variant="outline" className="self-start" onClick={onRefresh}>{rec ? t("Read it again") : t("Break it down")}</Button>}
    </div>
  )
}
