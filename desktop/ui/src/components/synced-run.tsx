import { useEffect, useState } from "react"
import { Monitor } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Contained } from "@/components/error-boundary"
import { EditDiff } from "@/components/markdown"
import { CheckChip, StatusBadge, StatusDot } from "@/components/status"
import { t, tn } from "@/lib/i18n"
import { age, duration, logMessage, runStats, usd } from "@/lib/format"
import { errorText } from "@/lib/errors"
import { openSynced } from "@/lib/sync"
import { invoke, onEvent, type RunData } from "@/lib/tauri"

type SyncedRow = { id: string; name: string; title: string; status: string; computer: string; modified: number }
type SyncedRun = RunData & { id: string; name: string; computer: string; project: string; pr: string }
const PAGE = 500   // log lines drawn at a time

/** Under the runs of a project: those that the user's other computers made in a project with the same folder name. */
export function SyncedRuns({ repo, q }: { repo: string; q: string }) {
  const [rows, setRows] = useState<SyncedRow[]>([])
  useEffect(() => {
    let on = true
    const load = () => { invoke<SyncedRow[] | null>("sync_runs", { repo }).then((l) => { if (on) setRows(l || []) }, () => {}) }
    load()
    const off = onEvent("sync", load)
    return () => { on = false; off() }
  }, [repo])
  const list = rows.filter((r) => `${r.name} ${r.title} ${r.computer}`.toLowerCase().includes(q.toLowerCase()))
  if (!list.length) return null
  return (
    <div id="synced-runs" role="group" aria-label={t("On your other computers")} className="flex flex-col gap-px px-2 pb-2">
      <span className="px-2 pt-2 pb-1 text-xs text-muted-foreground">{t("On your other computers")}</span>
      {list.map((r) => (
        <button key={r.id} data-id={r.id} onClick={() => openSynced(r.id)} title={t("From {computer}. Read only.", { computer: r.computer })}
          className="synced-run flex h-8 min-w-0 items-center gap-2.5 rounded-md px-2 text-left text-body text-muted-foreground hover:bg-sidebar-accent hover:text-foreground">
          <StatusDot status={r.status} />
          <span className="flex-1 truncate">{r.title || r.name}</span>
          <span className="flex max-w-24 shrink-0 items-center gap-1 text-meta"><Monitor className="size-3 shrink-0" /><span className="truncate">{r.computer}</span></span>
          <span className="text-meta">{r.modified ? age(r.modified) : ""}</span>
        </button>
      ))}
    </div>
  )
}

const Part = ({ title, children }: { title: string; children: React.ReactNode }) => (
  <section className="flex flex-col gap-2"><h3 className="text-xs font-medium text-muted-foreground">{title}</h3>{children}</section>
)

/** A run of another computer, to read only: it has no folder here, so nothing in this sheet acts on it. All of it is
 *  shown as plain text. */
export function SyncedRunSheet() {
  const [id, setId] = useState(""), [run, setRun] = useState<SyncedRun | null>(null), [err, setErr] = useState(""), [lines, setLines] = useState(PAGE)
  useEffect(() => {
    const h = (e: Event) => { setId((e as CustomEvent<string>).detail); setRun(null); setErr(""); setLines(PAGE) }
    addEventListener("practorum:open-synced", h); return () => removeEventListener("practorum:open-synced", h)
  }, [])
  useEffect(() => {
    if (!id) return
    let on = true
    invoke<SyncedRun>("sync_run", { id }).then((r) => { if (on) setRun(r) }, (e) => { if (on) setErr(errorText(e)) })
    return () => { on = false }
  }, [id])
  const log = run?.log || [], stats = runStats(log, false)
  return (
    <Sheet open={!!id} onOpenChange={(o) => { if (!o) setId("") }}>
      <SheetContent id="synced-run" className="w-[780px] sm:max-w-[780px]">
        <SheetHeader className="border-b">
          <SheetTitle className="flex items-center gap-2 pr-8"><span className="min-w-0 truncate">{run ? run.title || run.name : t("Run")}</span>{run && <StatusBadge status={run.status} />}</SheetTitle>
          <SheetDescription>{run ? t("From {computer}. Read only: to go on with it, use that computer.", { computer: run.computer || t("another computer") }) : ""}</SheetDescription>
        </SheetHeader>
        <Contained key={id}>
          <div className="flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto px-4 pb-6 text-sm">
            {err && <p role="alert" className="text-destructive">{err}</p>}
            {run && <>
              <p id="synced-run-facts" className="text-xs text-muted-foreground">{[run.project, run.name, duration(stats.elapsedMs), stats.costUsd == null ? "" : usd(stats.costUsd), run.pr].filter(Boolean).join(" · ")}</p>
              {run.error && <p className="whitespace-pre-wrap text-destructive">{run.error}</p>}
              {run.brief && <Part title={t("Brief")}><p className="break-words whitespace-pre-wrap">{run.brief}</p></Part>}
              {!!run.features?.length && <Part title={t("Plan")}>
                <ol className="flex flex-col gap-2">{run.features.map((f, i) => (
                  <li key={i} className="synced-feature flex flex-col gap-1.5 rounded-lg border bg-card p-3">
                    <div className="flex items-center justify-between gap-2"><span className="min-w-0 truncate font-mono text-xs">{f.id}</span><StatusBadge status={f.status || "pending"} /></div>
                    <p className="break-words whitespace-pre-wrap">{f.description}</p>
                    {!!f.expected?.length && <ul className="list-disc pl-4 text-xs text-muted-foreground">{f.expected.map((e, j) => <li key={j}>{e}</li>)}</ul>}
                    {!!f.checks?.length && <div className="flex flex-wrap gap-1">{f.checks.map((c, j) => <CheckChip key={j} id={c.id || c.kind} status={c.status} />)}</div>}
                  </li>
                ))}</ol>
              </Part>}
              {run.notes && <Part title={t("Architecture notes")}><p className="break-words whitespace-pre-wrap">{run.notes}</p></Part>}
              <Part title={tn(log.length, "Log · {n} record", "Log · {n} records")}>
                {log.length > lines && <Button id="synced-run-more" size="xs" variant="ghost" className="self-start" onClick={() => setLines((n) => n + PAGE)}>{t("Show earlier")}</Button>}
                <div id="synced-run-log" className="flex flex-col font-mono text-xs">{log.slice(-lines).map((r, i) => {
                  const d = r.diff as { old?: string; new?: string; path?: string } | undefined
                  return <Contained key={log.length - lines + i}>
                    <div className="flex gap-4 py-0.5"><span className="shrink-0 text-muted-foreground">{(r.ts || "").slice(11, 19)}</span>
                      <span className="min-w-0 break-words whitespace-pre-wrap">{logMessage(r)}</span></div>
                    {d && typeof d === "object" && <details className="mb-1 ml-20"><summary className="cursor-pointer text-muted-foreground">{t("Change in {path}", { path: String(d.path || "") })}</summary>
                      <EditDiff d={{ old: String(d.old || ""), new: String(d.new || "") }} /></details>}
                  </Contained>
                })}</div>
              </Part>
            </>}
          </div>
        </Contained>
      </SheetContent>
    </Sheet>
  )
}
