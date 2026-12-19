import { useMemo, useState } from "react"
import { Bot, Check, CircleSlash, Loader2, Maximize2, Square, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { rowsOf, TranscriptRow, type AgentRecord } from "@/components/transcript"
import { cn } from "@/lib/utils"
import { invoke } from "@/lib/tauri"
import { t, tn } from "@/lib/i18n"
import { errorText } from "@/lib/errors"

/** A subagent the agent started (the claude CLI's Agent tool, Task in older versions), with its own records. */
export type Subagent = { id: string; type: string; title: string; status: string; activity: string; summary: string; prompt: string
  tools: number; records: AgentRecord[]; task: string }

const SPAWN = ["Agent", "Task"]

/** Subagents in the order they started. Status: the CLI's task records, else the Agent call's result; a call the turn
 *  ended without (stopped) is "stopped". */
export function subagentsOf(records: AgentRecord[]): Subagent[] {
  const out = new Map<string, Subagent>()
  const ended = new Set<string>()
  for (const m of records) {
    if (m.event === "tool_call" && SPAWN.includes(m.name || "") && m.id && !out.has(m.id))
      out.set(m.id, { id: m.id, type: m.agent_type || "", title: m.detail || "Subagent", status: "running", activity: "", summary: "",
                      prompt: "", tools: 0, records: [], task: "" })
    const s = m.id && (m.event === "subagent" || (m.event === "tool_result" && !m.parent)) ? out.get(m.id) : undefined
    if (s && m.event === "subagent") {
      if (m.status) s.status = m.status
      if (m.type) s.type = m.type
      if (m.activity) s.activity = m.activity
      if (m.summary) s.summary = m.summary
      if (m.prompt) s.prompt = m.prompt
      if (m.tools !== undefined) s.tools = m.tools
      if (m.task) s.task = m.task   // the task id stops it (stop_task)
    } else if (s) {  // the Agent call's result: its final report
      if (s.status === "running") s.status = m.ok === false ? "failed" : "completed"
      if (!s.summary) s.summary = m.output || ""
      ended.add(s.id)
    }
    if (m.parent) out.get(m.parent)?.records.push(m)
    if (m.event === "turn_done") for (const x of out.values()) if (x.status === "running" && !ended.has(x.id)) x.status = "stopped"
  }
  return [...out.values()]
}

const done = (s: Subagent) => s.status !== "running"

/** How far the subagents are: done (any end, stopped included), all, and still running. */
export function progressOf(all: Subagent[]): { done: number; total: number; running: number } {
  const n = all.filter(done).length
  return { done: n, total: all.length, running: all.length - n }
}

/** A small progress ring: done of total, starting at the top. */
export function Ring({ done, total }: { done: number; total: number }) {
  if (!total) return null
  const c = 2 * Math.PI * 6
  return (
    <svg aria-hidden viewBox="0 0 16 16" className="size-3.5 shrink-0">
      <circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" strokeOpacity="0.25" strokeWidth="2" />
      <circle className="ring-done text-brand" cx="8" cy="8" r="6" fill="none" stroke="currentColor" strokeWidth="2" transform="rotate(-90 8 8)"
        strokeDasharray={`${((done / total) * c).toFixed(1)} ${c.toFixed(1)}`} />
    </svg>
  )
}

const failed = (s: Subagent) => ["failed", "killed", "stopped", "cancelled"].includes(s.status)

function StatusIcon({ s }: { s: Subagent }) {
  if (!done(s)) return <Loader2 className="spin-now size-3.5 shrink-0 animate-spin text-info" aria-label={t("Working")} />
  if (failed(s)) return <CircleSlash className="size-3.5 shrink-0 text-destructive" aria-label={t(s.status)} />
  return <Check className="size-3.5 shrink-0 text-brand" aria-label={t("Done")} />
}

/** A subagent's own transcript: what it was asked, what it did, what it reported. */
function SubagentTranscript({ s }: { s: Subagent }) {
  const rows = rowsOf(s.records.map((r) => ({ ...r, parent: undefined })))  // its records, shown as a thread of their own
  return (
    <div className="flex flex-col gap-3">
      {s.prompt && <details className="rounded-md border bg-card px-3 py-2 text-xs"><summary className="cursor-default text-muted-foreground">{t("What it was asked")}</summary>
        <p className="pt-2 whitespace-pre-wrap">{s.prompt}</p></details>}
      {rows.map((r, i) => <TranscriptRow key={i} r={r} />)}
      {!rows.length && !s.summary && <p className="text-xs text-muted-foreground">{done(s) ? t("It recorded no steps.") : t("Starting…")}</p>}
      {s.summary && <section aria-label={t("Its report")} className="rounded-md border bg-card px-3 py-2 text-sm">
        <p className="mb-1 text-xs text-muted-foreground">{t("Report")}</p><p className="whitespace-pre-wrap">{s.summary}</p></section>}
    </div>
  )
}

/** The subagents of this chat or run: working first, then done; one opens below, or full screen in the focus view. */
export function SubagentsPanel({ records, chat }: { records: AgentRecord[]; chat?: string }) {
  const all = useMemo(() => subagentsOf(records), [records])
  const [sel, setSel] = useState(""), [focus, setFocus] = useState("")
  const cur = all.find((s) => s.id === sel), big = all.find((s) => s.id === focus)
  const groups: [string, Subagent[]][] = [["Working", all.filter((s) => !done(s))], ["Done", all.filter(done)]]
  return (
    <div id="subagents" className="flex h-full flex-col text-xs">
      <div className={cn("min-h-0 overflow-auto py-1", cur ? "h-2/5 shrink-0 border-b" : "flex-1")}>
        {all.length > 0 && (() => { const p = progressOf(all); return (
          <p id="subagents-progress" className="flex items-center gap-1.5 px-2 pt-1 text-muted-foreground"><Ring done={p.done} total={p.total} />{t("{done} of {total} done", p)}</p>) })()}
        {!all.length && <p className="p-3 text-muted-foreground">{t("No subagents yet. Subagents the agent starts show up here.")}</p>}
        {groups.filter(([, l]) => l.length).map(([name, l]) => (
          <section key={name} aria-label={t(name)}>
            <h3 className="px-2 pt-2 pb-1 text-meta font-medium text-muted-foreground">{t(name)} · {l.length}</h3>
            <ul>
              {l.map((s) => (
                <li key={s.id} className="flex items-start">
                  <button data-id={s.id} aria-pressed={s.id === sel} onClick={() => setSel(s.id === sel ? "" : s.id)}
                    className={cn("subagent-row flex min-w-0 flex-1 items-start gap-2 px-2 py-1.5 text-left hover:bg-muted", s.id === sel && "bg-muted")}>
                    <span className="mt-0.5"><StatusIcon s={s} /></span>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate"><span className="text-muted-foreground">{s.type || t("agent")} · </span>{s.title}</span>
                      <span className="block truncate text-muted-foreground">
                        {done(s) ? t(s.status) + (s.tools ? " · " + tn(s.tools, "{n} tool call", "{n} tool calls") : "") : s.activity || t("Working")}
                      </span>
                    </span>
                  </button>
                  {chat && !done(s) && <Button size="icon-xs" variant="ghost" className="subagent-stop mt-1 mr-1" aria-label={t("Stop {name}", { name: s.title })}
                    onClick={() => (s.task ? invoke("stop_subagent", { id: chat, task: s.task })
                      : invoke("steer_chat", { id: chat, text: `Stop the subagent "${s.title}" now and do not start it again.` }))
                      .catch((e) => toast.error(t("Could not stop it: {error}", { error: errorText(e) })))}><Square /></Button>}
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
      {cur && (
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="flex h-8 shrink-0 items-center gap-1 border-b px-2">
            <Bot className="size-3.5 shrink-0 text-muted-foreground" />
            <span className="truncate font-medium">{cur.title}</span>
            <span className="ml-auto" />
            <Button id="subagent-focus" size="xs" variant="ghost" onClick={() => setFocus(cur.id)}><Maximize2 />{t("Focus")}</Button>
            <Button size="icon-xs" variant="ghost" aria-label={t("Close transcript")} onClick={() => setSel("")}><X /></Button>
          </div>
          <div id="subagent-transcript" className="min-h-0 flex-1 overflow-auto p-3"><SubagentTranscript s={cur} /></div>
        </div>
      )}
      <Dialog open={!!big} onOpenChange={(o) => { if (!o) setFocus("") }}>
        <DialogContent id="subagent-focus-view" className="flex h-[85vh] flex-col gap-3 sm:max-w-4xl">
          {big && <>
            <DialogHeader>
              <DialogTitle className="flex items-center gap-2"><StatusIcon s={big} />{big.title}</DialogTitle>
              <DialogDescription>{t("{type} subagent", { type: big.type || t("agent") })} · {t(big.status)}{big.tools ? " · " + tn(big.tools, "{n} tool call", "{n} tool calls") : ""}</DialogDescription>
            </DialogHeader>
            <div className="min-h-0 flex-1 overflow-auto pr-1"><SubagentTranscript s={big} /></div>
          </>}
        </DialogContent>
      </Dialog>
    </div>
  )
}
