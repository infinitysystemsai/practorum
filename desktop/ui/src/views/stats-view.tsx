import { useCallback, useEffect, useState } from "react"
import { readCache, writeCache } from "@/lib/settings"
import { Award, CircleHelp, Flame, RefreshCw } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { duration, tokens, usd } from "@/lib/format"
import { engineName } from "@/lib/engines"
import { locale, t, tn } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { PageHeader } from "@/components/page-header"
import { StatusBadge } from "@/components/status"
import { errorText } from "@/lib/errors"

// the shape of read_stats (src-tauri/src/stats.rs)
type Stats = {
  runs: number; done: number; failed: number; chats: number; turns: number; activeMs: number; tokens: number; costUsd: number | null
  models: { engine: string; model: string; tokens: number; costUsd: number | null }[]
  longest: { name: string; project: string; space: string; ms: number } | null
  projects: { name: string; runs: number; activeMs: number; tokens: number; costUsd: number | null }[]
  days: { day: string; runs: number; turns: number }[]
  perPr?: Per; perFeature?: Per   // what one merged pull request of the runs, and one validated feature, cost on average
  costDays?: { day: string; costUsd: number }[]   // the last 30 days' priced cost
  results?: { now: Results; before: Results }   // the runs that ended in the last 30 days, and in the 30 days before
  tools?: Record<"tools" | "connectors" | "skills", Used[]>   // most used first; never used ones with 0
}
type Results = { perMerged: Per; estimated: boolean; unpriced: number; merged: number; firstTime: number; started: number; redone: number; ended: number; alone: number }
type Used = { name: string; count: number }
type Limit = { engine: string; window: string; used: number; resets_at: number | null }

/** How much of each plan window the engines used (stats.rs plan_limits), and when it starts again. */
function PlanLimits() {
  const [l, setL] = useState<Limit[]>([])
  useEffect(() => { invoke<Limit[]>("plan_limits").then((x) => setL(x || []), () => setL([])) }, [])
  if (!l.length) return null
  const name = (w: string) => (w === "5h" ? t("5-hour window") : w === "weekly" ? t("Weekly window") : t("{window} window", { window: w }))
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-title font-medium">{t("Plan limits")}</h2>
      <ul id="stats-limits" className="flex flex-col gap-2 rounded-lg border bg-card p-3">
        {l.map((x) => (
          <li key={x.engine + x.window} data-window={x.window} className="limit flex flex-col gap-1 text-xs">
            <div className="flex justify-between gap-2">
              <span>{engineName(x.engine)} · {name(x.window)}</span>
              <span className="tabular-nums text-muted-foreground">{t("{pct}% used", { pct: Math.round(x.used) })}
                {x.resets_at ? " · " + t("Resets {time}", { time: new Date(x.resets_at * 1000).toLocaleString(locale(), { weekday: "short", hour: "2-digit", minute: "2-digit" }) }) : ""}</span>
            </div>
            <div role="meter" aria-label={name(x.window)} aria-valuemin={0} aria-valuemax={100} aria-valuenow={x.used} className="h-1.5 overflow-hidden rounded-full bg-muted">
              <div className={cn("h-full rounded-full", x.used >= 90 ? "bg-destructive" : x.used >= 70 ? "bg-warning" : "bg-brand")} style={{ width: `${Math.min(100, x.used)}%` }} />
            </div>
          </li>
        ))}
      </ul>
    </section>
  )
}
type Side = { side: string; engine: string; model: string; space: string; name: string; status: string; validated: number; features: number
  passRate: number | null; costUsd: number | null; ms: number }
type Compare = { id: string; project: string; sides: Side[] }

/** Each `practorum compare` (stats.rs compare_runs): its two sides on the same brief, by pass rate, cost and wall time. */
function Compares({ onOpenRun }: { onOpenRun: (space: string) => void }) {
  const [l, setL] = useState<Compare[]>([])
  useEffect(() => { invoke<Compare[]>("compare_runs").then((x) => setL(x || []), () => setL([])) }, [])
  if (!l.length) return null
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-title font-medium">{t("Compares")}</h2>
      <div id="stats-compares" className="flex flex-col gap-3">{l.map((c) => (
        <table key={c.id} className="compare w-full rounded-lg border bg-card text-sm" data-id={c.id}>
          <caption className="px-3 pt-2 text-left text-xs text-muted-foreground">{t("{project} · one brief, two sides", { project: c.project })}</caption>
          <thead><tr className="text-left text-xs text-muted-foreground"><th className="px-3 py-1 font-normal">{t("Side")}</th><th className="font-normal">{t("Status")}</th>
            <th className="text-right font-normal">{t("Passed")}</th><th className="text-right font-normal">{t("Cost")}</th><th className="text-right font-normal">{t("Time")}</th><th /></tr></thead>
          <tbody>{c.sides.map((x) => (
            <tr key={x.side} className="compare-side border-t" data-side={x.side}>
              <td className="px-3 py-1.5">{x.side.toUpperCase()} · {engineName(x.engine)} {x.model || t("default")}</td>
              <td><StatusBadge status={x.status} /></td>
              <td className="text-right tabular-nums">{x.passRate == null ? "—" : `${Math.round(x.passRate * 100)}% (${x.validated}/${x.features})`}</td>
              <td className="text-right tabular-nums">{money(x.costUsd)}</td>
              <td className="text-right tabular-nums">{duration(x.ms)}</td>
              <td className="pr-2 text-right"><Button size="xs" variant="ghost" className="compare-open" onClick={() => onOpenRun(x.space)}>{t("Open")}</Button></td>
            </tr>))}</tbody>
        </table>))}</div>
    </section>
  )
}

const TOOL_LISTS = [["tools", "Tools"], ["connectors", "Connectors"], ["skills", "Skills"]] as const

/** Tools, connectors and skills by use: the most used, the least, and the ones never used. */
function ToolUse({ lists }: { lists: NonNullable<Stats["tools"]> }) {
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-title font-medium">{t("What the agents use")}</h2>
      <div id="stats-tools" className="grid gap-3 md:grid-cols-3">
        {TOOL_LISTS.map(([k, title]) => { const l = lists[k] || [], top = Math.max(1, ...l.map((x) => x.count)); return (
          <div key={k} data-kind={k} className="rounded-lg border bg-card p-3">
            <p className="mb-2 text-xs text-muted-foreground">{t(title)}</p>
            {l.length ? <ul className="flex max-h-56 flex-col gap-1 overflow-y-auto text-xs">
              {l.map((x) => (
                <li key={x.name} data-name={x.name} data-count={x.count} data-never={x.count === 0 || undefined} className="tool-row flex items-center gap-2">
                  <span className={cn("min-w-0 flex-1 truncate font-mono", x.count === 0 && "text-muted-foreground")}>{x.name}</span>
                  {x.count ? <><span className="h-1.5 w-16 overflow-hidden rounded-full bg-muted"><span className="block h-full bg-brand" style={{ width: `${(x.count / top) * 100}%` }} /></span>
                    <span className="w-8 text-right tabular-nums">{x.count}</span></>
                    : <span className="text-muted-foreground">{t("never used")}</span>}
                </li>
              ))}
            </ul> : <p className="text-xs text-muted-foreground">{t("None yet.")}</p>}
          </div>
        ) })}
      </div>
    </section>
  )
}
type Per = { count: number; costUsd: number | null; opened?: number; unknown?: number }   // unknown: gh could not say whether it merged

const money = (n: number | null) => (n == null ? "—" : usd(n))

/** Current and longest run of days with any activity; today without activity yet does not break the current one. */
export function streaks(days: { runs: number; turns: number }[]) {
  const on = days.map((d) => d.runs + d.turns > 0)
  let longest = 0, run = 0
  for (const x of on) { run = x ? run + 1 : 0; longest = Math.max(longest, run) }
  let current = 0, i = on.length - 1
  if (i >= 0 && !on[i]) i--
  for (; i >= 0 && on[i]; i--) current++
  return { current, longest }
}

/** Local badges from the numbers: [id, name, how to earn it, earned]. */
function badges(s: Stats, longest: number): [string, string, string, boolean][] {
  return [
    ["first-run", "First run", "Start your first run", s.runs >= 1],
    ["ten-runs", "Ten runs", "Start 10 runs", s.runs >= 10],
    ["hundred-runs", "A hundred runs", "Start 100 runs", s.runs >= 100],
    ["first-chat", "First chat", "Start a chat", s.chats >= 1],
    ["week-streak", "A week in a row", "Work on 7 days in a row", longest >= 7],
    ["month-streak", "A month in a row", "Work on 30 days in a row", longest >= 30],
    ["million", "A million tokens", "Use 1M tokens", s.tokens >= 1e6],
  ]
}
const LEVEL = ["bg-muted", "bg-brand/30", "bg-brand/55", "bg-brand/80", "bg-brand"]

const dayLabel = (iso: string) => new Date(iso + "T00:00:00Z").toLocaleDateString(locale(), { month: "short", day: "numeric", timeZone: "UTC" })

/** A bar per day of priced cost; hovering shows a day's cost, a click pins it (a second click lets go). */
function CostDays({ days }: { days: { day: string; costUsd: number }[] }) {
  const [pin, setPin] = useState<number | null>(null), [hover, setHover] = useState<number | null>(null)
  const top = Math.max(0.01, ...days.map((d) => d.costUsd)), show = pin ?? hover
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-title font-medium">{t("Cost per day")}</h2>
      <div className="relative">
        <div id="stats-cost-days" role="group" aria-label={t("Cost per day, last 30 days")} className="flex h-28 items-end gap-1 rounded-lg border bg-card p-3">
          {days.map((d, i) => (
            <button key={d.day} data-day={d.day} aria-pressed={pin === i} aria-label={`${dayLabel(d.day)}: ${usd(d.costUsd)}`}
              className={cn("cost-day flex h-full flex-1 flex-col justify-end rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-ring", pin === i && "bg-muted")}
              onClick={() => setPin(pin === i ? null : i)} onMouseEnter={() => setHover(i)} onMouseLeave={() => setHover(null)}>
              <span className="block rounded-t-sm bg-brand" style={{ height: `${(d.costUsd / top) * 100}%` }} />
            </button>
          ))}
        </div>
        {show != null && days[show] && (
          <div id="cost-tip" role="status" data-pinned={pin != null || undefined}
            className="pointer-events-none absolute -top-8 -translate-x-1/2 rounded-md border bg-popover px-2 py-1 text-xs whitespace-nowrap shadow-md"
            style={{ left: `${((show + 0.5) / days.length) * 100}%` }}>
            {dayLabel(days[show].day)}: <span className="tabular-nums">{usd(days[show].costUsd)}</span>{pin != null && <span className="text-muted-foreground"> · {t("pinned")}</span>}
          </div>
        )}
      </div>
    </section>
  )
}

/** Where the cost goes: models by cost, largest first, with the running share as a line (a Pareto chart). */
function Pareto({ models }: { models: Stats["models"] }) {
  const rows = models.filter((m) => (m.costUsd ?? 0) > 0).sort((a, b) => b.costUsd! - a.costUsd!)
  if (!rows.length) return null
  const total = rows.reduce((a, m) => a + m.costUsd!, 0)
  let sum = 0
  const cum = rows.map((m) => Math.round(((sum += m.costUsd!) / total) * 100))
  const label = (m: Stats["models"][number]) => `${engineName(m.engine) === "None" ? m.engine : engineName(m.engine)} ${m.model || t("default")}`
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-title font-medium">{t("Where the cost goes")}</h2>
      <div id="stats-pareto" role="img" aria-label={rows.map((m, i) => `${label(m)}: ${usd(m.costUsd!)}, ${cum[i]}%`).join("; ")}
        className="relative flex h-28 items-end gap-2 rounded-lg border bg-card p-3">
        {rows.map((m, i) => (
          <div key={m.engine + "/" + m.model} data-label={m.engine + "/" + m.model} data-cum={cum[i]} title={`${label(m)}: ${usd(m.costUsd!)} (${cum[i]}%)`}
            className="pareto-bar flex-1 rounded-t-sm bg-brand/70" style={{ height: `${(m.costUsd! / rows[0].costUsd!) * 100}%` }} />
        ))}
        <svg className="pointer-events-none absolute inset-3" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
          <polyline points={cum.map((c, i) => `${((i + 0.5) / rows.length) * 100},${100 - c}`).join(" ")} fill="none" className="stroke-foreground" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
        </svg>
      </div>
      <div className="flex gap-2 text-meta text-muted-foreground">
        {rows.map((m, i) => <span key={m.engine + "/" + m.model} className="min-w-0 flex-1 truncate text-center">{label(m)} · {cum[i]}%</span>)}
      </div>
    </section>
  )
}

function Tile({ id, label, value, note, tip }: { id: string; label: string; value: string; note?: string; tip?: string }) {
  return (
    <Card id={id} size="sm" className="stat gap-0 rounded-lg border px-3 ring-0">
      <div className="flex items-start justify-between gap-1">
        <p className="text-xs text-muted-foreground">{t(label)}</p>
        {tip && <Tooltip>
          <TooltipTrigger render={<Button size="icon-xs" variant="ghost" aria-label={`${t(label)}: ${tip}`} className="stat-help -my-1 -mr-1 text-muted-foreground"><CircleHelp /></Button>} />
          <TooltipContent>{tip}</TooltipContent>
        </Tooltip>}
      </div>
      <p className="stat-value mt-1 text-xl font-semibold tabular-nums">{value}</p>
      {note && <p className="stat-note text-xs text-muted-foreground">{note}</p>}
    </Card>
  )
}

const share = (n: number, of: number) => (of ? `${Math.round((n / of) * 100)}%` : "—")

/** What the runs came to (stats.rs Period): the last 30 days, each number beside the one of the 30 days before. */
function ResultTiles({ now, before }: { now: Results; before: Results }) {
  const was = (value: string) => t("{value} before", { value })
  const cost = [t("The cost of all runs that ended, divided by the changes they merged. A failed run's cost counts too.")]
  if (now.unpriced) cost.push(tn(now.unpriced, "{n} run without any cost is left out.", "{n} runs without any cost are left out."))
  if (now.estimated) cost.push(t("Estimated: an agent that reports no cost is counted at API prices."))
  return (
    <section className="flex flex-col gap-2">
      <div className="flex flex-wrap items-baseline gap-x-3">
        <h2 className="text-title font-medium">{t("Results")}</h2>
        <span className="text-xs text-muted-foreground">{t("Runs that ended in the last 30 days, and in the 30 days before")}</span>
      </div>
      <div id="stats-results" className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <Tile id="result-cost" label="Cost per merged change" value={money(now.perMerged.costUsd)} tip={cost.join(" ")}
          note={[...(now.estimated ? [t("estimated")] : []), ...(now.perMerged.count ? [t("{n} merged", { n: now.perMerged.count })] : []),
            was(money(before.perMerged.costUsd) + (before.estimated ? " " + t("(estimated)") : ""))].join(" · ")} />
        <Tile id="result-first" label="Passed first time" value={share(now.firstTime, now.merged)}
          tip={t("Merged changes that passed on the first attempt, out of all merged changes.")}
          note={t("{n} of {m} merged", { n: now.firstTime, m: now.merged }) + " · " + was(share(before.firstTime, before.merged))} />
        <Tile id="result-redo" label="Needed a redo" value={share(now.redone, now.started)}
          tip={t("Changes that needed another attempt, a new plan, or a rebuild after a merge conflict, out of all changes that builders started.")}
          note={t("{n} of {m} started", { n: now.redone, m: now.started }) + " · " + was(share(before.redone, before.started))} />
        <Tile id="result-alone" label="Finished without you" value={share(now.alone, now.ended)}
          tip={t("Runs that finished, asked you nothing, and needed no \"Build anyway\" and no secret let through, out of all runs that ended. Approving the plan or resuming a run does not count as help.")}
          note={tn(now.ended, "{k} of {n} run", "{k} of {n} runs", { k: now.alone }) + " · " + was(share(before.alone, before.ended))} />
      </div>
    </section>
  )
}

/** Local numbers across all projects: runs, chats, time, tokens and cost, and the last 30 days. */
export function StatsView({ onOpenRun }: { onOpenRun: (space: string) => void }) {
  const [s, setS] = useState<Stats | null>(() => readCache<Stats | null>("stats", (v) => typeof v === "object" && Array.isArray((v as Stats).days), null))
  const [stale, setStale] = useState(!!s), [err, setErr] = useState("")
  const load = useCallback(async () => {
    try { const v = await invoke<Stats>("read_stats"); setS(v); writeCache("stats", v); setErr("") } catch (e) { setErr(errorText(e)) }
    setStale(false)
  }, [])
  useEffect(() => { load() }, [load])
  const last30 = s ? s.days.slice(-30) : []
  const top = Math.max(1, ...last30.map((d) => d.runs + d.turns))
  const busiest = s ? Math.max(1, ...s.days.map((d) => d.runs + d.turns)) : 1
  const st = s ? streaks(s.days) : { current: 0, longest: 0 }
  // the heatmap: a column per week, Sunday on top (UTC days, like the counts)
  const pad = s?.days.length ? new Date(s.days[0].day + "T00:00:00Z").getUTCDay() : 0
  const day = (iso: string) => new Date(iso + "T00:00:00Z").toLocaleDateString(locale(), { month: "short", day: "numeric", timeZone: "UTC" })
  return (
    <div id="stats" aria-busy={stale || undefined} className={cn("mx-auto flex max-w-list flex-col gap-5 p-6", stale && "opacity-70")}>
      <PageHeader title={t("Stats")} description={t("All projects and chats on this Mac")}
        actions={<Button id="stats-refresh" size="xs" variant="ghost" onClick={load}><RefreshCw />{t("Refresh")}</Button>} />
      {err && <p role="alert" className="text-sm text-destructive">{err}</p>}
      {s && <>
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-5">
          <Tile id="stat-runs" label="Runs" value={String(s.runs)} note={t("{done} done · {failed} failed", { done: s.done, failed: s.failed })} />
          <Tile id="stat-chats" label="Chats" value={String(s.chats)} note={tn(s.turns, "{n} turn", "{n} turns")} />
          <Tile id="stat-time" label="Active time" value={duration(s.activeMs)} />
          <Tile id="stat-tokens" label="Tokens" value={tokens(s.tokens)} />
          <Tile id="stat-cost" label="Cost" value={money(s.costUsd)} note={t("At API prices, Codex estimated")} />
        </div>
        {(s.perPr || s.perFeature) && <div className="grid grid-cols-2 gap-3">
          <Tile id="stat-per-pr" label="Cost per merged pull request" value={money(s.perPr?.costUsd ?? null)}
            note={tn(s.perPr?.count ?? 0, "{n} merged of {m} opened", "{n} merged of {m} opened", { m: s.perPr?.opened ?? s.perPr?.count ?? 0 })
              + (s.perPr?.unknown ? " · " + tn(s.perPr.unknown, "{n} not checked", "{n} not checked") : "")} />
          <Tile id="stat-per-feature" label="Cost per merged feature" value={money(s.perFeature?.costUsd ?? null)} note={tn(s.perFeature?.count ?? 0, "{n} feature", "{n} features")} />
        </div>}

        {s.results && <ResultTiles {...s.results} />}

        <section className="flex flex-col gap-2">
          <h2 className="text-title font-medium">{t("Last 30 days")}</h2>
          <div id="stats-days" role="img" aria-label={t("Runs and chat turns per day, {from} to {to}: {runs} runs and {turns} chat turns", { from: String(last30[0]?.day), to: String(last30[last30.length - 1]?.day),
              runs: last30.reduce((a, d) => a + d.runs, 0), turns: last30.reduce((a, d) => a + d.turns, 0) })}
            className="flex h-28 items-end gap-1 rounded-lg border bg-card p-3">
            {last30.map((d) => (
              <div key={d.day} data-day={d.day} title={t("{day}: {runs} runs, {turns} chat turns", { day: day(d.day), runs: d.runs, turns: d.turns })}
                className="day flex h-full flex-1 flex-col justify-end">
                <div className="rounded-t-sm bg-muted-foreground/40" style={{ height: `${(d.turns / top) * 100}%` }} />
                <div className="bg-brand" style={{ height: `${(d.runs / top) * 100}%` }} />
              </div>
            ))}
          </div>
          <div className="flex justify-between text-meta text-muted-foreground">
            <span>{last30.length ? day(last30[0].day) : ""}</span>
            <span className="flex items-center gap-3">
              <span className="flex items-center gap-1"><span className="size-2 rounded-sm bg-brand" />{t("Runs")}</span>
              <span className="flex items-center gap-1"><span className="size-2 rounded-sm bg-muted-foreground/40" />{t("Chat turns")}</span>
            </span>
            <span>{last30.length ? day(last30[last30.length - 1].day) : ""}</span>
          </div>
        </section>

        <PlanLimits />
        <Compares onOpenRun={onOpenRun} />
        {s.tools && <ToolUse lists={s.tools} />}

        {s.costDays && <div className="grid gap-5 md:grid-cols-2">
          <CostDays days={s.costDays} />
          <Pareto models={s.models} />
        </div>}

        <div className="grid gap-5 md:grid-cols-2">
          <section className="flex flex-col gap-2">
            <h2 className="text-title font-medium">{t("By engine and model")}</h2>
            <table id="stats-models" className="w-full text-sm">
              <thead><tr className="text-left text-xs text-muted-foreground"><th className="py-1 font-normal">{t("Engine")}</th><th className="font-normal">{t("Model")}</th><th className="text-right font-normal">{t("Tokens")}</th><th className="text-right font-normal">{t("Cost")}</th></tr></thead>
              <tbody>
                {s.models.map((m) => (
                  <tr key={m.engine + "/" + m.model} className="border-t">
                    <td className="py-1.5">{engineName(m.engine) === "None" ? m.engine || "—" : engineName(m.engine)}</td>
                    <td className="font-mono text-xs">{m.model || t("default")}</td>
                    <td className="text-right tabular-nums">{tokens(m.tokens)}</td>
                    <td className="text-right tabular-nums">{money(m.costUsd)}</td>
                  </tr>
                ))}
                {!s.models.length && <tr><td colSpan={4} className="py-3 text-center text-xs text-muted-foreground">{t("No usage recorded yet.")}</td></tr>}
              </tbody>
            </table>
          </section>
          <section className="flex flex-col gap-2">
            <h2 className="text-title font-medium">{t("By project")}</h2>
            <table id="stats-projects" className="w-full text-sm">
              <thead><tr className="text-left text-xs text-muted-foreground"><th className="py-1 font-normal">{t("Project")}</th><th className="text-right font-normal">{t("Runs")}</th><th className="text-right font-normal">{t("Time")}</th><th className="text-right font-normal">{t("Cost")}</th></tr></thead>
              <tbody>
                {s.projects.map((p) => (
                  <tr key={p.name} className="border-t">
                    <td className="py-1.5">{p.name}</td>
                    <td className="text-right tabular-nums">{p.runs}</td>
                    <td className="text-right tabular-nums">{duration(p.activeMs)}</td>
                    <td className="text-right tabular-nums">{money(p.costUsd)}</td>
                  </tr>
                ))}
                {!s.projects.length && <tr><td colSpan={4} className="py-3 text-center text-xs text-muted-foreground">{t("No projects yet.")}</td></tr>}
              </tbody>
            </table>
            {s.longest && (
              <p id="stats-longest" className="text-xs text-muted-foreground">{t("Longest run:")}{" "}
                <button className="text-foreground underline underline-offset-2" onClick={() => onOpenRun(s.longest!.space)}>{s.longest.name}</button>
                {" "}{t("in {project}, {time}", { project: s.longest.project, time: duration(s.longest.ms) })}</p>
            )}
          </section>
        </div>

        <section className="flex flex-col gap-2">
          <div className="flex items-center gap-3">
            <h2 className="text-title font-medium">{t("Activity this year")}</h2>
            <span id="stats-streak" className="flex items-center gap-1 text-xs text-muted-foreground"><Flame className="size-3.5 text-brand" />
              {t("{n} day streak", { n: st.current })}</span>
            <span id="stats-longest-streak" className="text-xs text-muted-foreground">{tn(st.longest, "Longest: {n} day", "Longest: {n} days")}</span>
          </div>
          <div className="overflow-x-auto rounded-lg border bg-card p-3">
            <div id="stats-heatmap" role="img" className="grid w-max grid-flow-col grid-rows-7 gap-[3px]"
              aria-label={t("Activity per day over the last year: {n} active days, current streak {c}, longest {l}", { n: s.days.filter((d) => d.runs + d.turns > 0).length, c: st.current, l: st.longest })}>
              {Array.from({ length: pad }, (_, i) => <span key={"p" + i} className="size-2.5" />)}
              {s.days.map((d) => {
                const n = d.runs + d.turns, lv = n ? Math.min(4, Math.ceil((n / busiest) * 4)) : 0
                return <span key={d.day} data-day={d.day} data-level={lv} title={t("{day}: {runs} runs, {turns} chat turns", { day: day(d.day), runs: d.runs, turns: d.turns })} className={cn("cell size-2.5 rounded-[2px]", LEVEL[lv])} />
              })}
            </div>
          </div>
        </section>

        <section className="flex flex-col gap-2">
          <h2 className="text-title font-medium">{t("Badges")}</h2>
          <ul id="stats-badges" className="flex flex-wrap gap-2">
            {badges(s, st.longest).map(([id, name, how, got]) => (
              <li key={id} data-badge={id} data-earned={got || undefined} title={t(how)}
                className={cn("badge flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs", got ? "border-brand/40 bg-brand/10 text-foreground" : "text-muted-foreground")}>
                <Award className={cn("size-3.5", got ? "text-brand" : "opacity-50")} />{t(name)}<span className="sr-only">{got ? t("earned") : t("not earned yet: ") + t(how)}</span>
              </li>
            ))}
          </ul>
        </section>
      </>}
    </div>
  )
}
