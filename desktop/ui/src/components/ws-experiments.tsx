import { useMemo, useRef, useState } from "react"
import { ChevronDown, ChevronRight } from "lucide-react"
import { Button } from "@/components/ui/button"
import { clock } from "@/lib/format"
import { t, tn } from "@/lib/i18n"

export type Experiment = { at: number; name: string; metric: string; baseline: number; value: number; delta: number; direction: "up" | "down"
  beats_noise: boolean; beats_goal: boolean; kept: boolean; noise?: number; goal?: number; limit?: number; within_limit?: boolean; cost_usd?: number; run?: string }

const W = 360, H = 220, L = 44, B = 28, T = 10, R = 12
const fmt = (v: number) => (Math.abs(v) >= 100 || Number.isInteger(v) ? String(Math.round(v * 100) / 100) : v.toFixed(2))
const finite = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v)

/** Value (y) over cost (x) of the kept experiments, with the goal and the limit as lines. */
function Scatter({ rows, metric }: { rows: Experiment[]; metric: string }) {
  const goal = rows.find((r) => finite(r.goal))?.goal, limit = rows.find((r) => finite(r.limit))?.limit
  const ys = [...rows.map((r) => r.value), ...[goal, limit].filter(finite)], xs = rows.map((r) => r.cost_usd ?? 0)
  const [y0, y1] = [Math.min(...ys), Math.max(...ys)], [x0, x1] = [Math.min(0, ...xs), Math.max(...xs)]
  const y = (v: number) => T + (H - T - B) * (1 - (v - y0) / (y1 - y0 || 1)), x = (v: number) => L + (W - L - R) * ((v - x0) / (x1 - x0 || 1))
  const line = (v: number | undefined, cls: string, label: string) => finite(v) && (
    <g className={cls}><line x1={L} x2={W - R} y1={y(v)} y2={y(v)} strokeDasharray="4 3" className={cls === "ws-exp-goal" ? "stroke-brand" : "stroke-destructive"} />
      <text x={W - R} y={y(v) - 3} textAnchor="end" className="fill-muted-foreground text-micro">{label} {fmt(v)}</text></g>)
  return (
    <svg viewBox={`0 0 ${W} ${H}`} className="ws-exp-scatter w-full max-w-xl" role="img"
      aria-label={t("{metric} by cost: {list}", { metric, list: rows.map((r) => `${r.name} ${fmt(r.value)}`).join(", ") })}>
      <line x1={L} x2={L} y1={T} y2={H - B} className="stroke-border" /><line x1={L} x2={W - R} y1={H - B} y2={H - B} className="stroke-border" />
      <text x={L - 4} y={y(y1) + 4} textAnchor="end" className="fill-muted-foreground text-micro">{fmt(y1)}</text>
      <text x={L - 4} y={y(y0) + 4} textAnchor="end" className="fill-muted-foreground text-micro">{fmt(y0)}</text>
      <text x={W - R} y={H - 8} textAnchor="end" className="fill-muted-foreground text-micro">{t("cost")} ${fmt(x1)}</text>
      <text x={L} y={H - 8} className="fill-muted-foreground text-micro">{metric}</text>
      {line(goal, "ws-exp-goal", t("goal"))}{line(limit, "ws-exp-limit", t("limit"))}
      {rows.map((r, i) => <circle key={i} className={"ws-exp-point " + (r.beats_goal ? "fill-brand" : "fill-muted-foreground")} cx={x(r.cost_usd ?? 0)} cy={y(r.value)} r={4}>
        <title>{`${r.name}: ${fmt(r.value)} ${metric}, $${fmt(r.cost_usd ?? 0)}`}</title></circle>)}
    </svg>
  )
}

/** The same experiments in 3D: cost, value and when, turned by dragging or the arrow keys (plain SVG projection). */
function Cube({ rows }: { rows: Experiment[] }) {
  const [yaw, setYaw] = useState(0.6), [pitch, setPitch] = useState(0.35), drag = useRef<{ x: number; y: number } | null>(null)
  const norm = (vals: number[]) => { const lo = Math.min(...vals), hi = Math.max(...vals); return (v: number) => (hi === lo ? 0 : ((v - lo) / (hi - lo)) * 2 - 1) }
  const [nx, ny, nz] = [norm(rows.map((r) => r.cost_usd ?? 0)), norm(rows.map((r) => r.value)), norm(rows.map((r) => r.at))]
  const S = 70, cx = 110, cy = 100
  const project = (x: number, y: number, z: number) => {
    const x1 = x * Math.cos(yaw) + z * Math.sin(yaw), z1 = -x * Math.sin(yaw) + z * Math.cos(yaw)
    return [cx + x1 * S, cy - (y * Math.cos(pitch) - z1 * Math.sin(pitch)) * S] as const
  }
  const axes: [string, [number, number, number]][] = [[t("cost"), [1, 0, 0]], [t("value"), [0, 1, 0]], [t("when"), [0, 0, 1]]]
  const turn = (dx: number, dy: number) => { setYaw((v) => v + dx * 0.01); setPitch((v) => Math.max(-1.2, Math.min(1.2, v + dy * 0.01))) }
  return (
    <svg viewBox="0 0 220 200" className="ws-exp-3d w-full max-w-xs cursor-grab touch-none rounded-md border outline-none focus-visible:ring-2 focus-visible:ring-ring" data-yaw={yaw.toFixed(2)}
      tabIndex={0} role="group" aria-label={t("Experiments in 3D: cost, value and when. Drag or use the arrow keys to turn it.")}
      onPointerDown={(e) => { drag.current = { x: e.clientX, y: e.clientY }; try { e.currentTarget.setPointerCapture(e.pointerId) } catch { /* a synthetic event */ } }}
      onPointerMove={(e) => { if (!drag.current) return; turn(e.clientX - drag.current.x, e.clientY - drag.current.y); drag.current = { x: e.clientX, y: e.clientY } }}
      onPointerUp={() => { drag.current = null }} onPointerCancel={() => { drag.current = null }}
      onKeyDown={(e) => { const k = { ArrowLeft: [-15, 0], ArrowRight: [15, 0], ArrowUp: [0, -15], ArrowDown: [0, 15] }[e.key]; if (k) { e.preventDefault(); turn(k[0], k[1]) } }}>
      {axes.map(([label, [x, y, z]]) => { const [a, b] = project(-x, -y, -z), [c, d] = project(x, y, z)
        return <g key={label}><line x1={a} y1={b} x2={c} y2={d} className="stroke-border" /><text x={c} y={d} className="fill-muted-foreground text-micro">{label}</text></g> })}
      {rows.map((r, i) => { const [px, py] = project(nx(r.cost_usd ?? 0), ny(r.value), nz(r.at))
        return <circle key={i} className={"ws-exp-point " + (r.beats_goal ? "fill-brand" : "fill-muted-foreground")} cx={px} cy={py} r={3.5}><title>{r.name}</title></circle> })}
    </svg>
  )
}

function Row({ r }: { r: Experiment }) {
  return (
    <tr className="ws-exp-row border-t" data-kept={r.kept}>
      <td className="py-1.5 pr-3">{r.name}</td>
      <td className="pr-3 tabular-nums">{fmt(r.baseline)} → {fmt(r.value)} ({r.delta >= 0 ? "+" : ""}{fmt(r.delta)})</td>
      <td className="pr-3">{r.beats_noise ? t("beats the noise") : t("within the noise")}{finite(r.goal) ? " · " + (r.beats_goal ? t("meets the goal") : t("short of the goal")) : ""}
        {r.within_limit === false && <span className="ws-exp-past text-destructive"> · {t("past the limit")}</span>}</td>
      <td className="pr-3 tabular-nums">{finite(r.cost_usd) ? `$${fmt(r.cost_usd)}` : ""}</td>
      <td className="text-muted-foreground">{clock(r.at)}</td>
    </tr>
  )
}

/** The Experiments tab: per metric, the kept experiments as a scatter and in 3D, and a table where the discarded ones
 *  wait under a fold. */
export function ExperimentsTab({ list }: { list: Experiment[] }) {
  const metrics = useMemo(() => [...new Set([...list].reverse().map((r) => r.metric))], [list])
  const [pick, setPick] = useState(""), [folded, setFolded] = useState(true)
  const metric = metrics.includes(pick) ? pick : metrics[0]
  if (!list.length) return <p className="ws-empty p-6 text-center text-sm text-muted-foreground">{t("No experiments yet. The lead agent records them with record_experiment after reading a run's result.")}</p>
  const rows = list.filter((r) => r.metric === metric && finite(r.value)), kept = rows.filter((r) => r.kept), dropped = rows.filter((r) => !r.kept)
  return (
    <div className="flex flex-col gap-4">
      {metrics.length > 1 && (
        <div role="group" aria-label={t("Metric")} className="flex flex-wrap gap-1">{metrics.map((m) => (
          <Button key={m} size="xs" variant={m === metric ? "secondary" : "ghost"} aria-pressed={m === metric} onClick={() => setPick(m)}>{m}</Button>))}</div>
      )}
      {kept.length ? <div className="flex flex-wrap items-start gap-4"><Scatter rows={kept} metric={metric} /><Cube rows={kept} /></div>
        : <p className="text-sm text-muted-foreground">{t("No kept experiment for this metric yet.")}</p>}
      <table className="w-full text-left text-xs">
        <thead><tr className="text-muted-foreground"><th className="pb-1 font-medium">{t("Experiment")}</th><th className="font-medium">{metric}</th><th className="font-medium">{t("Result")}</th><th className="font-medium">{t("Cost")}</th><th className="font-medium">{t("When")}</th></tr></thead>
        <tbody>{[...kept].reverse().map((r, i) => <Row key={i} r={r} />)}</tbody>
        {!!dropped.length && <tbody>
          <tr className="border-t"><td colSpan={5} className="py-1">
            <button className="ws-exp-fold flex items-center gap-1 text-muted-foreground hover:text-foreground" aria-expanded={!folded} onClick={() => setFolded(!folded)}>
              {folded ? <ChevronRight className="size-3.5" /> : <ChevronDown className="size-3.5" />}{tn(dropped.length, "{n} discarded", "{n} discarded")}</button></td></tr>
          {!folded && [...dropped].reverse().map((r, i) => <Row key={i} r={r} />)}
        </tbody>}
      </table>
    </div>
  )
}
