import { ChevronRight } from "lucide-react"
import { Chart } from "@/components/rich-card"
import { clock } from "@/lib/format"
import { t } from "@/lib/i18n"

type Pair = { label: string; value: number }
export type InsightBlock = { kind: "number"; title: string; value: number; unit?: string; note?: string }
  | { kind: "flow"; title: string; steps: Pair[] } | { kind: "bars"; title: string; bars: Pair[] }
  | { kind: "list"; title: string; items: string[] } | { kind: "text"; title: string; text: string }
export type Insights = { version: 1; at?: number; blocks: InsightBlock[] }
type StagedTask = { state: string; stage?: string; work?: { status: string; pr?: string }[] }

export const STAGES: [string, string][] = [["signals", "Signals"], ["triage", "Triage"], ["build", "Build"], ["validate", "Validate"], ["deploy", "Deploy"]]
// a task's own stage (04-004 names them) wins; else its work says where it is
const NAMED: Record<string, string> = { triage: "triage", plan: "triage", fix: "build", validate: "validate", confirm: "deploy" }

/** Where a task is in the pipeline, or null for a canceled one. */
export function stageOf(task: StagedTask): string | null {
  if (task.state === "canceled") return null
  if (task.stage && NAMED[task.stage]) return NAMED[task.stage]
  const work = task.work || []
  if (work.some((w) => w.pr) || task.state === "done") return "deploy"
  if (work.some((w) => ["awaiting", "merge_waiting", "paused", "validating"].includes(w.status))) return "validate"
  if (work.some((w) => ["running", "starting"].includes(w.status))) return "build"
  return task.state === "todo" && !work.length ? "signals" : "triage"
}

const num = (v: number) => (Number.isInteger(v) ? String(v) : v.toFixed(2))

function Block({ b }: { b: InsightBlock }) {
  return (
    <section data-block={b.kind} aria-label={b.title} className={"rounded-md border bg-card p-3 " + (b.kind === "number" ? "" : "col-span-2")}>
      <h3 className="text-xs font-medium text-muted-foreground">{b.title}</h3>
      {b.kind === "number" && <p className="mt-1 text-2xl font-semibold tabular-nums">{num(b.value)}{b.unit && <span className="ml-1 text-sm font-normal text-muted-foreground">{b.unit}</span>}</p>}
      {b.kind === "number" && b.note && <p className="text-xs text-muted-foreground">{b.note}</p>}
      {b.kind === "flow" && (
        <ol className="mt-2 flex flex-wrap items-center gap-1 text-sm">{b.steps.map((s, i) => (
          <li key={i} className="flex items-center gap-1">{i > 0 && <ChevronRight className="size-3.5 text-muted-foreground" aria-hidden />}
            <span className="rounded border px-2 py-0.5">{s.label} <span className="font-medium tabular-nums">{num(s.value)}</span></span></li>))}</ol>
      )}
      {b.kind === "bars" && <div className="mt-2"><Chart points={b.bars} kind="bar" unit="" /></div>}
      {b.kind === "list" && <ul className="mt-2 list-disc pl-5 text-sm">{b.items.map((x, i) => <li key={i}>{x}</li>)}</ul>}
      {b.kind === "text" && <p className="mt-1 text-sm whitespace-pre-wrap">{b.text}</p>}
    </section>
  )
}

/** The Insights tab: the pipeline strip counted from the tasks, then the blocks the orchestrator published (data from
 *  it, drawn as text and plain SVG only). */
export function InsightsTab({ insights, tasks }: { insights?: Insights | null; tasks: StagedTask[] }) {
  const counts = Object.fromEntries(STAGES.map(([s]) => [s, 0]))
  for (const x of tasks) { const s = stageOf(x); if (s) counts[s]++ }
  const blocks = Array.isArray(insights?.blocks) ? insights.blocks : []
  return (
    <div className="ws-insights flex flex-col gap-4">
      <ol aria-label={t("Pipeline")} className="flex items-stretch gap-1">{STAGES.map(([s, label], i) => (
        <li key={s} data-stage={s} className="ws-stage flex flex-1 items-center gap-1">
          {i > 0 && <ChevronRight className="size-4 shrink-0 text-muted-foreground" aria-hidden />}
          <span className="flex flex-1 flex-col rounded-md border bg-card px-3 py-2">
            <span className="text-xs text-muted-foreground">{t(label)}</span>
            <span className="ws-stage-n text-lg font-semibold tabular-nums">{counts[s]}</span>
          </span>
        </li>))}</ol>
      {!blocks.length ? <p className="ws-insights-empty text-sm text-muted-foreground">{t("No insights yet. Ask the lead agent to publish what it measures (publish_insights).")}</p> : <>
        <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">{blocks.map((b, i) => <Block key={i} b={b} />)}</div>
        {insights?.at && <p className="text-xs text-muted-foreground">{t("Published {time}", { time: clock(insights.at) })}</p>}
      </>}
    </div>
  )
}
