import { useCallback, useDeferredValue, useEffect, useMemo, useState } from "react"
import { ArrowDown, ArrowUp, MessagesSquare, RefreshCw, Workflow } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { StatusDot } from "@/components/status"
import { Progress } from "@/components/ui/progress"
import { SkeletonRows } from "@/components/ui/skeleton"
import { BulkBar } from "@/components/bulk-bar"
import { locale, t, tn } from "@/lib/i18n"
import { useOrganize } from "@/lib/organize"
import { age, isLive, usd } from "@/lib/format"
import { engineName } from "@/lib/engines"
import { invoke, type SessionRow } from "@/lib/tauri"
import { PageHeader } from "@/components/page-header"
import { errorText } from "@/lib/errors"

const PAGE = 300   // rows drawn at a time
type Key = "title" | "kind" | "status" | "progress" | "project" | "engine" | "updated" | "costUsd"
const COLS: [Key, string][] = [["title", "Name"], ["kind", "Kind"], ["status", "Status"], ["progress", "Progress"], ["project", "Project"], ["engine", "Engine"], ["updated", "Updated"], ["costUsd", "Cost"]]
// [key, label, the "any" option]
const FILTERS: [Exclude<Key, "title" | "progress" | "updated" | "costUsd">, string, string][] = [["kind", "Kind", "Any kind"], ["status", "Status", "Any status"], ["project", "Project", "Any project"], ["engine", "Engine", "Any engine"]]
const shown = (k: Key, v: string) => (k === "engine" ? (v ? engineName(v) : "—") : k === "kind" ? (v === "run" ? t("Run") : t("Chat")) : k === "status" && v ? t(v) : v || "—")

/** A column's value to sort by: progress is the share of features merged (a chat or a run without a plan has none). */
const val = (r: SessionRow, k: Key) => (k === "progress" ? (r.features ? (r.done ?? 0) / r.features : null) : r[k])

/** Every run of every project and every chat in one table: filter by kind, status, project and engine, sort by any column. */
export function SessionsView({ onOpen }: { onOpen: (row: SessionRow) => void }) {
  const [rows, setRows] = useState<SessionRow[] | null>(null), [err, setErr] = useState("")
  const [q, setQ] = useState(""), [pick, setPick] = useState<Record<string, string>>({})
  const [sort, setSort] = useState<{ key: Key; desc: boolean }>({ key: "updated", desc: true })
  const { org, set } = useOrganize(), [picked, setPicked] = useState<string[]>([])
  const keyOf = (r: SessionRow) => r.kind + ":" + r.id
  const load = useCallback(async () => {
    try { setRows((await invoke<SessionRow[] | null>("list_sessions")) || []); setErr("") } catch (e) { setErr(errorText(e)) }
  }, [])
  useEffect(() => { load() }, [load])

  // filtered and sorted only when the rows, the filters or the (deferred) search change: typing stays quick with thousands
  const dq = useDeferredValue(q)
  const list = useMemo(() => (rows || [])
    .filter((r) => r.title.toLowerCase().includes(dq.toLowerCase()) && FILTERS.every(([k]) => !pick[k] || r[k] === pick[k]))
    .sort((a, b) => {
      const x = val(a, sort.key) ?? -1, y = val(b, sort.key) ?? -1
      const c = typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y))
      return sort.desc ? -c : c
    }), [rows, dq, pick, sort])
  const [limit, setLimit] = useState(PAGE)   // rows drawn; Show more adds a page
  const pickedSet = new Set(picked)
  const shownKeys = list.slice(0, limit).filter((r) => !r.computer).map(keyOf), all = shownKeys.length > 0 && shownKeys.every((k) => pickedSet.has(k))
  const togglePick = (k: string) => setPicked((p) => (p.includes(k) ? p.filter((x) => x !== k) : [...p, k]))
  const by = (k: Key) => setSort((s) => ({ key: k, desc: s.key === k ? !s.desc : k === "updated" || k === "costUsd" || k === "progress" }))
  return (
    <div id="sessions" className="mx-auto flex max-w-list flex-col gap-4 p-6">
      <PageHeader title={t("All runs and chats")} className="items-center"
        actions={<Button id="sessions-refresh" size="xs" variant="ghost" onClick={load}><RefreshCw />{t("Refresh")}</Button>}>
        <span className="font-mono text-xs text-muted-foreground">{rows ? t("{n} of {total}", { n: list.length, total: rows.length }) : ""}</span>
      </PageHeader>
      <div className="flex flex-wrap items-center gap-2" role="group" aria-label={t("Filters")}>
        <Input id="sessions-search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Search names")} aria-label={t("Search names")} className="h-8 w-56 text-sm" />
        {FILTERS.map(([k, label, any]) => {
          const values = [...new Set((rows || []).map((r) => r[k]))].sort()
          const opts = [{ value: "", label: t(any) }, ...values.map((v) => ({ value: v, label: shown(k, v) }))]
          return (
            <Select key={k} items={opts} value={pick[k] || ""} onValueChange={(v) => setPick((p) => ({ ...p, [k]: String(v ?? "") }))}>
              <SelectTrigger id={"sessions-" + k} aria-label={t(label)} className="h-8 w-40"><SelectValue /></SelectTrigger>
              <SelectContent>{opts.map((o) => <SelectItem key={o.value} value={o.value}>{o.label}</SelectItem>)}</SelectContent>
            </Select>
          )
        })}
      </div>
      {err && <p role="alert" className="text-sm text-destructive">{err}</p>}
      <SkeletonRows loading={!rows && !err} className="rounded-lg border p-2" />
      {rows && rows.length === 0 && <p className="py-8 text-center text-sm text-muted-foreground">{t("No runs or chats yet.")}</p>}
      {rows && rows.length > 0 && (
        <div className="overflow-hidden rounded-lg border">
          <table id="sessions-table" className="w-full text-sm">
            <thead className="bg-muted/40 text-xs text-muted-foreground">
              <tr>
                <th scope="col" className="w-8 pl-3"><input type="checkbox" id="sessions-all" className="accent-brand" aria-label={t("Select all shown")} checked={all}
                  onChange={() => setPicked(all ? picked.filter((k) => !shownKeys.includes(k)) : [...new Set([...picked, ...shownKeys])])} /></th>
                {COLS.map(([k, label]) => (
                <th key={k} scope="col" aria-sort={sort.key === k ? (sort.desc ? "descending" : "ascending") : undefined}
                  className={k === "costUsd" ? "text-right" : "text-left"}>
                  <button data-sort={k} onClick={() => by(k)} className="inline-flex h-8 items-center gap-1 px-3 font-medium hover:text-foreground">
                    {t(label)}{sort.key === k && (sort.desc ? <ArrowDown className="size-3" /> : <ArrowUp className="size-3" />)}
                  </button>
                </th>
              ))}</tr>
            </thead>
            <tbody>
              {list.slice(0, limit).map((r) => (
                <tr key={r.kind + r.id} data-id={r.id} data-kind={r.kind} className="session-row border-t hover:bg-muted/30">
                  <td className="pl-3">{!r.computer && <input type="checkbox" className="session-pick accent-brand" aria-label={t("Select {name}", { name: r.title })}
                    checked={pickedSet.has(keyOf(r))} onChange={() => togglePick(keyOf(r))} />}</td>
                  <td className="max-w-64 px-3 py-1.5">
                    <button className="session-open flex w-full items-center gap-2 truncate text-left hover:underline" onClick={() => onOpen(r)} title={r.id}>
                      {r.kind === "run" ? <Workflow className="size-3.5 shrink-0 text-muted-foreground" /> : <MessagesSquare className="size-3.5 shrink-0 text-muted-foreground" />}
                      <span className="truncate">{r.title}</span>
                      {r.computer && <span className="session-computer shrink-0 rounded border px-1 text-meta text-muted-foreground" title={t("From {computer}. Read only.", { computer: r.computer })}>{r.computer}</span>}
                    </button>
                  </td>
                  <td className="px-3 text-muted-foreground">{shown("kind", r.kind)}</td>
                  <td className="px-3"><span className="flex items-center gap-1.5"><StatusDot status={r.status} />{t(r.status)}</span></td>
                  <td className="session-progress px-3 text-muted-foreground tabular-nums">{r.features ? <span className="flex items-center gap-1.5"
                    title={t("{done} of {total} features merged", { done: r.done ?? 0, total: r.features })}><Progress value={((r.done ?? 0) / r.features) * 100} className="w-12" aria-hidden />{r.done ?? 0}/{r.features}</span> : "—"}</td>
                  <td className="px-3 text-muted-foreground">{shown("project", r.project)}</td>
                  <td className="px-3 text-muted-foreground">{shown("engine", r.engine)}</td>
                  <td className="px-3 text-muted-foreground tabular-nums" title={new Date(r.updated).toLocaleString(locale())}>{age(r.updated / 1000)}</td>
                  <td className="px-3 text-right tabular-nums">{r.costUsd == null ? "—" : usd(r.costUsd)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {list.length > limit && <Button id="sessions-more" size="sm" variant="ghost" className="w-full rounded-none border-t" onClick={() => setLimit((n) => n + PAGE)}>
            {tn(Math.min(PAGE, list.length - limit), "Show {n} more", "Show {n} more")}</Button>}
          {list.length === 0 && <p className="border-t py-6 text-center text-sm text-muted-foreground">{t("Nothing matches these filters.")}</p>}
          {picked.length > 0 && <BulkBar id="sessions-bulk" className="sticky bottom-0 bg-card" keys={picked} org={org} set={set} onDone={load} onClear={() => setPicked([])}
            working={(rows || []).filter((r) => r.kind === "run" && isLive(r.status)).map(keyOf)} />}
        </div>
      )}
    </div>
  )
}
