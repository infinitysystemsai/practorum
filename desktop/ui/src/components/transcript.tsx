import { memo, useEffect, useRef, useState } from "react"
import { Check, ExternalLink, FolderOpen, Paperclip, ChevronRight, CircleAlert, CircleHelp, CornerDownRight, FileCode2, History, ListChecks, Loader2, Monitor, Search, Sparkles, SquareTerminal, Timer, Wrench, X } from "lucide-react"
import { CopyButton, EditDiff, Img, Markdown, openInPanel } from "@/components/markdown"
import { artifactsOf, type Artifact } from "@/components/artifacts-panel"
import { DataTable, tableOf } from "@/components/rich-card"
import { invoke } from "@/lib/tauri"
import { base, splitPath, toolName } from "@/lib/format"
import { t, tn } from "@/lib/i18n"
import { cn } from "@/lib/utils"
import { toastError } from "@/lib/errors"

/** One agent record, as the engine writes it (chat messages and worker run records share this shape). */
export type AgentRecord = {
  event: string; text?: string; name?: string; status?: string; ok?: boolean; id?: string
  detail?: string; output?: string; diff?: { path: string; old: string; new: string }
  todos?: { text: string; status: string }[]
  kind?: string; tool?: string; timeout?: boolean; closed?: boolean  // a question the agent asked, and its answer
  chat?: string; summary?: string  // a notice: compacted, handed off (to or from another chat)
  ts?: string; steer?: boolean     // steer: a message sent into the running turn
  attachments?: string[]           // a user message's files, copied into the chat's attachments/ folder
  recap?: { ms: number; away: boolean; tools: number; files: string[] }  // a recap row (see withRecaps)
  task?: string                    // a subagent record: the CLI's task id, which stops it
  parent?: string                  // a subagent's record: the id of the Agent call that started it (shown in the Subagents panel)
  agent_type?: string; activity?: string; prompt?: string; type?: string; tools?: number  // an Agent call and its `subagent` records
  automation?: Record<string, string | number | boolean>   // a proposal (kind "automation"): nothing saved until the user does
  images?: string[]  // a tool result's pictures, as data: URLs
  ms?: number        // reasoning: how long the agent thought
  model?: string; attempt?: number; max?: number  // notices: a model change; a model call the CLI retries
  searches?: Search[]  // a shell call that only searched or listed files, one entry per part (engine: _searches)
  files?: Artifact[]; root?: string  // a "deliverables" record (see withDeliverables)
}
export type Search = { cmd: string; pattern?: string; path?: string }
export type Kind = "read" | "search" | "edit" | "run" | "other"
/** What a tool call does, for grouping and the activity line. */
export function kindOf(m: AgentRecord): Kind {
  const n = m.name || ""
  if (m.searches?.length || ["Grep", "Glob", "LS"].includes(n)) return "search"
  if (["Read", "NotebookRead"].includes(n)) return "read"
  if (["Edit", "MultiEdit", "Write", "NotebookEdit"].includes(n)) return "edit"
  if (["Bash", "Shell"].includes(n)) return "run"
  return "other"
}
/** A search that ended without finding anything (grep and rg exit 1 with no output). */
const noMatches = (r: Row) => r.ok === false && !!r.m.searches?.some((x) => ["rg", "grep", "fd"].includes(x.cmd))
  && (!r.output?.trim() || /^(error: )?exit code 1$/i.test(r.output.trim()))
export type Row = { m: AgentRecord; ok?: boolean; output?: string; images?: string[]; poll?: string   // poll: the background task it checks on
  pollKind?: "check" | "wait" | "got" }   // reads it while it runs, sleeps while it runs, or reads it once it ended

/** The agent's thinking, folded to one line; it opens on click (claude may send only how long it thought). */
function Thought({ m }: { m: AgentRecord }) {
  const [open, setOpen] = useState(false)
  const text = (m.text || "").trim(), first = text.split("\n").find((l) => l.trim()) || ""
  const label = m.ms ? t("Thought for {s} s", { s: Math.max(1, Math.round(m.ms / 1000)) }) : t("Thought")
  return (
    <div className="sline e-reasoning pl-9 text-body text-muted-foreground">
      <button type="button" aria-expanded={open} disabled={!text} onClick={() => setOpen((o) => !o)}
        className="flex max-w-full items-center gap-1 text-left hover:text-foreground disabled:cursor-default disabled:hover:text-muted-foreground">
        <ChevronRight className={cn("size-3 shrink-0 transition-transform", open && "rotate-90", !text && "invisible")} />
        <span className="shrink-0">{label}</span>
        {!open && first && <span className="truncate italic">· {first}</span>}
      </button>
      {open && <div className="mt-1 ml-4 whitespace-pre-wrap italic">{text}</div>}
    </div>
  )
}

/** A reply being written, split where formatting is safe: [whole blocks, the part still in progress]. Only complete
 *  lines settle; a block settles after a blank line outside a code fence, or with its closing fence. */
export function splitSettled(text: string): [string, string] {
  const end = text.lastIndexOf("\n")
  if (end < 0) return ["", text]
  const lines = text.slice(0, end).split("\n")
  let cut = 0, pos = 0, fence = ""
  for (const line of lines) {
    pos += line.length + 1
    const f = line.trimStart().match(/^(```|~~~|\$\$(?!.*\$\$))/)   // a $$ line opens and closes a math block
    if (f) {
      if (!fence) fence = f[1]
      else if (line.trimStart().startsWith(fence)) { fence = ""; cut = pos }
    } else if (!fence && !line.trim()) cut = pos
  }
  return [text.slice(0, cut).trimEnd(), text.slice(cut)]
}

/** The reply as the agent writes it: finished blocks formatted, the rest as plain text. */
export const LiveTail = memo(function LiveTail({ text }: { text: string }) {
  const [settled, rest] = splitSettled(text)
  return (
    <div className="msg agent live-tail flex gap-3" aria-busy="true">
      <span className="mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-md bg-brand/15 text-brand"><Sparkles className="size-3.5" /></span>
      <div className="min-w-0 flex-1 pt-0.5 text-sm leading-relaxed">
        {settled && <Markdown text={settled} cards />}
        {rest && <p className="tail-rest whitespace-pre-wrap">{rest}</p>}
      </div>
    </div>
  )
})

/** One row per visible record; a tool result is folded into its call (by id, else the last open call). */
const TASK_OUT = /\/tasks\/([\w-]+)\.output$/
export function rowsOf(records: AgentRecord[]): Row[] {
  const rows: Row[] = [], tasks = new Map<string, string>(), ended = new Set<string>()   // a background task's id → what it is
  for (const m of records) {
    if (m.parent) continue  // a subagent's own work: its panel shows it
    if (m.event === "subagent" && m.task && m.text) tasks.set(m.task, m.text)
    if (m.event === "subagent" && m.task && m.status && m.status !== "running") ended.add(m.task)
    if (m.event === "tool_result") {
      let call: Row | undefined   // backwards, no copy: a turn with thousands of calls folds each result in place
      for (let i = rows.length - 1; i >= 0 && !call; i--) {
        const r = rows[i]
        if (r.m.event === "tool_call" && r.ok === undefined && (!m.id || !r.m.id || r.m.id === m.id)) call = r
      }
      if (call) { call.ok = !!m.ok; call.output = m.output; call.images = m.images }
      continue
    }
    if (m.event === "turn_done") {   // a call still open when its turn ended (you stopped it) gets no result any more
      for (let i = rows.length - 1; i >= 0 && !(rows[i].m.event === "user" && !rows[i].m.steer); i--)
        if (rows[i].m.event === "tool_call" && rows[i].ok === undefined) rows[i].ok = false
      continue
    }
    if (m.event === "notice" && ["limit", "auth", "retry"].includes(m.kind || "")) continue  // shown in the banner and live line
    const prev = rows[rows.length - 1]
    if (m.event === "reasoning" && prev?.m.event === "reasoning") {  // one Thought row for thinking in a row
      const ms = (prev.m.ms || 0) + (m.ms || 0)
      prev.m = { ...prev.m, text: [prev.m.text, m.text].filter((x) => x?.trim()).join("\n\n"), ms: ms || undefined }
      continue
    }
    if (["user", "agent_message", "reasoning", "tool_call", "question", "answer", "error", "notice", "recap", "deliverables"].includes(m.event)
        || (m.event === "proposal" && m.kind === "automation" && m.automation)) {
      const name = m.event === "tool_call" ? toolName(m.name, m.detail) : m.name, shown = name && name !== m.name ? { ...m, name, detail: undefined } : m
      const row: Row = m.event === "tool_call" && m.ok !== undefined ? { m: shown, ok: m.ok, output: m.output, images: m.images } : { m: shown }
      // the CLI checks on a background task by reading its output file (it has no poll tool)
      const task = m.event === "tool_call" && m.name === "Read" ? TASK_OUT.exec(m.detail || "")?.[1] : undefined
      if (task && tasks.has(task)) { row.poll = tasks.get(task); row.pollKind = ended.has(task) ? "got" : "check" }
      // with no tool to wait on a task, an agent sleeps: a bare sleep while background tasks run waits on them
      const running = [...tasks].filter(([id]) => !ended.has(id)).map(([, name]) => name)
      if (m.event === "tool_call" && m.name === "Bash" && /^sleep \d+(\.\d+)?$/.test((m.detail || "").trim()) && running.length) {
        row.poll = running.join(", "); row.pollKind = "wait"
      }
      rows.push(row)
    }
  }
  return rows
}

/** What the thread shows: a row, a group of finished reads and searches, or (later) a todo step holding items.
 *  `at` is the index of its first row, so its React key (kind + at) stays the same as rows are added. */
export type Item =
  | { kind: "row"; at: number; r: Row }
  | { kind: "group"; at: number; rows: Row[] }
  | { kind: "step"; at: number; text: string; items: Item[] }   // what follows a todo list with a step in progress
const tool = (r: Row) => r.m.event === "tool_call"
const quiet = (r: Row) => tool(r) && r.ok !== undefined && ["read", "search"].includes(kindOf(r.m)) && !r.poll

/** Two or more finished reads or searches in a row (thinking between them joins) fold into one group. `base`: the
 *  index of rows[0] in the whole thread. */
function grouped(rows: Row[], base: number): Item[] {
  const out: Item[] = []
  for (let i = 0; i < rows.length;) {
    let j = i, calls = 0
    while (j < rows.length && (quiet(rows[j]) || (rows[j].m.event === "reasoning" && calls > 0))) { if (tool(rows[j])) calls++; j++ }
    while (j > i && !tool(rows[j - 1])) j--   // a group never ends with thinking
    if (calls >= 2) { out.push({ kind: "group", at: base + i, rows: rows.slice(i, j) }); i = j }
    else { out.push({ kind: "row", at: base + i, r: rows[i] }); i++ }
  }
  return out
}

const STEP_MAX = 60   // rows a step may hold; a longer one stays flat so the thread's window can cut it
const stepOf = (r: Row) => r.m.name === "TodoWrite" ? r.m.todos?.find((x) => x.status === "in_progress")?.text : undefined

/** The thread as items: the work after a todo list with a step in progress sits under that step (up to the next todo
 *  list or message you sent), and finished reads and searches fold into groups. */
export function threadOf(rows: Row[]): Item[] {
  const out: Item[] = []
  let i = 0, start = 0
  while (i < rows.length) {
    const step = stepOf(rows[i])
    if (step === undefined) { i++; continue }
    out.push(...grouped(rows.slice(start, i + 1), start))   // up to and with the todo list itself
    let j = i + 1
    while (j < rows.length && rows[j].m.name !== "TodoWrite" && !(rows[j].m.event === "user" && !rows[j].m.steer)) j++
    if (j - (i + 1) > STEP_MAX) { i = j; continue }   // too long to nest: the window must be able to cut it (rows stay flat)
    if (j > i + 1) out.push({ kind: "step", at: i + 1, text: step, items: grouped(rows.slice(i + 1, j), i + 1) })
    i = start = j
  }
  out.push(...grouped(rows.slice(start), start))
  return out
}

/** A folded group of reads and searches: one line with counts; open, its rows. */
function Group({ rows }: { rows: Row[] }) {
  const [open, setOpen] = useState(false)
  const calls = rows.filter(tool), reads = calls.filter((r) => kindOf(r.m) === "read").length
  const searches = calls.filter((r) => kindOf(r.m) === "search").reduce((n, r) => n + (r.m.searches?.length || 1), 0)
  return (
    <div className="e-group ml-9 flex flex-col gap-1.5">
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}
        className="flex w-fit items-center gap-2 rounded-md px-1 text-left text-body text-muted-foreground hover:text-foreground">
        <ChevronRight className={cn("size-3 shrink-0 transition-transform", open && "rotate-90")} /><Search className="size-3 shrink-0" />
        {(reads ? tn(reads, "Explored {n} file", "Explored {n} files") : t("Explored")) + (searches ? tn(searches, ", {n} search", ", {n} searches") : "")}
      </button>
      {open && <div className="-ml-9 flex flex-col gap-3">{rows.map((r, i) => <TranscriptRow key={i} r={r} />)}</div>}
    </div>
  )
}

export function ThreadItem({ it }: { it: Item }) {
  if (it.kind === "row") return <TranscriptRow r={it.r} />
  if (it.kind === "group") return <Group rows={it.rows} />
  const title = t("Step: {text}", { text: it.text })
  return (
    <section className="e-step ml-9 flex flex-col gap-3 border-l pl-3" aria-label={title}>
      <div className="flex items-center gap-2 text-body text-muted-foreground"><ListChecks className="size-3.5 shrink-0" /><span className="truncate">{title}</span></div>
      <div className="-ml-9 flex flex-col gap-3">{it.items.map((x) => <ThreadItem key={x.kind + x.at} it={x} />)}</div>
    </section>
  )
}

export type Activity = { reads: number; searches: number; runs: number; edits: number; current?: Row; recent: Row[] }
/** The tool calls of the turn in progress (after the last message you sent), or null when there are none. */
export function activityOf(rows: Row[]): Activity | null {
  let from = 0
  for (let i = rows.length - 1; i >= 0; i--) if (rows[i].m.event === "user" && !rows[i].m.steer) { from = i + 1; break }
  const calls = rows.slice(from).filter(tool)
  if (!calls.length) return null
  const n = (k: Kind) => calls.filter((r) => kindOf(r.m) === k)
  return { reads: n("read").length, searches: n("search").reduce((x, r) => x + (r.m.searches?.length || 1), 0), runs: n("run").length,
           edits: n("edit").length, current: [...calls].reverse().find((r) => r.ok === undefined), recent: calls.slice(-5) }
}

const label = (r: Row) => [r.m.name, r.m.detail].filter(Boolean).join(" ")

/** While a turn runs: what it has done so far, what it is doing now, and its last few calls. */
export function ActivityLine({ id, rows }: { id?: string; rows: Row[] }) {
  const a = activityOf(rows)
  if (!a) return null
  const explore = [a.searches ? tn(a.searches, "{n} search", "{n} searches") : "", a.reads ? tn(a.reads, "{n} file read", "{n} files read") : ""].filter(Boolean).join(", ")
  const parts = [explore && t("Exploring: ") + explore, a.runs ? t("Running: ") + tn(a.runs, "{n} command", "{n} commands") : "",
                 a.edits ? t("Editing: ") + tn(a.edits, "{n} file edited", "{n} files edited") : ""].filter(Boolean)
  return (
    <div id={id} aria-live="off" className="ml-9 flex flex-col gap-1 text-body text-muted-foreground">   {/* changes on every call: never read out by itself */}
      <span>{parts.join(" · ")}</span>
      {a.current && <span className="flex items-center gap-1.5 truncate font-mono"><Loader2 className="size-3 shrink-0 animate-spin" />{t("Now: {what}", { what: label(a.current) })}</span>}
      <details><summary className="w-fit cursor-default">{t("Recent calls")}</summary>
        <ul className="mt-1 flex flex-col gap-0.5 font-mono">{a.recent.map((r, i) => <li key={i} className="truncate">{label(r)}</li>)}</ul>
      </details>
    </div>
  )
}

/** What find matches in a row that is not on screen: its text, tool name and detail, summary, todos, attachment names. */
export function rowText(r: Row): string {
  const m = r.m
  return [m.text, m.name, m.detail, m.summary, ...(m.todos || []).map((x) => x.text), ...(m.attachments || []).map(base),
          ...(m.searches || []).flatMap((x) => [x.cmd, x.pattern || "", x.path || ""]), ...(m.files || []).map((f) => f.rel || f.path)].filter(Boolean).join("\n")
}
/** The same for an item of the thread (a group or a step holds several rows). */
export function itemText(it: Item): string {
  return it.kind === "row" ? rowText(it.r) : it.kind === "group" ? it.rows.map(rowText).join("\n") : [it.text, ...it.items.map(itemText)].join("\n")
}

const LONG_TURN = 2 * 60_000
export const changed = (m: AgentRecord) => m.diff?.path ? [m.diff.path]
  : m.name === "Edit" && m.detail && !m.diff ? m.detail.split(", ").map((f) => f.replace(/^\w+ /, "")) : []  // codex: "update a.py, add b.py"

/** Records with a recap after each turn that ran long, or that ended while you were away (`away`: indexes of
 *  its turn_done). Built from the turn's own records: how long, tools run, files changed, how it ended. */
export function withRecaps(records: AgentRecord[], away: number[] = []): AgentRecord[] {
  const out: AgentRecord[] = []
  let from = 0
  records.forEach((m, i) => {
    out.push(m)
    if (m.event !== "turn_done") return
    const turn = records.slice(from, i), start = turn.find((r) => r.ts)?.ts
    const ms = start && m.ts ? Date.parse(m.ts) - Date.parse(start) : 0
    from = i + 1
    // a loop's end and a read of the context close with a turn_done too, with nothing to recap
    if ((ms < LONG_TURN && !away.includes(i)) || !turn.some((r) => ["user", "agent_message", "tool_call"].includes(r.event))) return
    const tools = turn.filter((r) => r.event === "tool_call")
    const last = [...turn].reverse().find((r) => r.event === "agent_message")?.text || ""
    out.push({ event: "recap", text: last.split("\n").filter((l) => l.trim()).slice(0, 2).join("\n"),
               recap: { ms, away: away.includes(i), tools: tools.length, files: [...new Set(tools.flatMap(changed))] } })
  })
  return out
}

/** After each finished turn, a card of the files it wrote (none when it changed nothing). */
export function withDeliverables(records: AgentRecord[], root: string): AgentRecord[] {
  const out: AgentRecord[] = []
  let from = 0
  records.forEach((m, i) => {
    out.push(m)
    if (m.event !== "turn_done") return
    const files = artifactsOf(records.slice(from, i), root).filter((f) => f.action !== "deleted")
    from = i + 1
    if (files.length) out.push({ event: "deliverables", files, root })
  })
  return out
}

/** The files one turn wrote: open in the Files panel, open with the default app, show in Finder, copy the path. */
function Deliverables({ m }: { m: AgentRecord }) {
  const root = m.root || ""
  const run = (cmd: string, rel: string) => invoke(cmd, { root, path: rel }).catch((e) => toastError(e, t("Could not open it")))
  const btn = "rounded p-1 text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-40"
  return (
    <section className="e-deliverables ml-9 rounded-md border bg-card px-3 py-2 text-body" aria-label={t("Files from this turn")}>
      <div className="mb-1 text-muted-foreground">{t("Files from this turn")}</div>
      <ul className="flex flex-col gap-0.5">
        {(m.files || []).map((f) => (
          <li key={f.path} className="deliverable flex items-center gap-1">
            <span className="min-w-0 flex-1 truncate font-mono" title={f.path}>{f.rel || f.path}</span>
            <button type="button" data-act="open-panel" className={btn} disabled={!f.rel} aria-label={t("Open {name} in the Files panel", { name: f.rel || f.path })}
              onClick={() => openInPanel({ path: f.path })}><FileCode2 className="size-3.5" /></button>
            <button type="button" data-act="open" className={btn} disabled={!f.rel} aria-label={t("Open {name} in the default app", { name: f.rel || f.path })}
              onClick={() => f.rel && run("open_file", f.rel)}><ExternalLink className="size-3.5" /></button>
            <button type="button" data-act="reveal" className={btn} disabled={!f.rel} aria-label={t("Show {name} in Finder", { name: f.rel || f.path })}
              onClick={() => f.rel && run("reveal_file", f.rel)}><FolderOpen className="size-3.5" /></button>
            <CopyButton text={() => f.path} label={t("Copy the path of {name}", { name: f.rel || f.path })} className="copy-path" />
          </li>
        ))}
      </ul>
    </section>
  )
}

const ago = (ms: number) => ms >= 3_600_000 ? `${Math.floor(ms / 3_600_000)} h ${Math.round((ms % 3_600_000) / 60_000)} min` : `${Math.max(1, Math.round(ms / 60_000))} min`
function Recap({ m }: { m: AgentRecord }) {
  if (!m.recap) return (   // written by the agent (a recap record): shown as text, never run
    <section className="sline e-recap ml-9 rounded-lg border border-info/30 bg-info/5 px-3 py-2 text-body" aria-label={t("Recap of the turn")}>
      <div className="flex items-center gap-2 font-medium"><History className="size-3.5 text-info" />{t("Recap")}{t(" · written by the agent")}</div>
      <p className="mt-1 whitespace-pre-wrap">{m.text}</p>
    </section>
  )
  const r = m.recap
  return (
    <section className="sline e-recap ml-9 rounded-lg border border-info/30 bg-info/5 px-3 py-2 text-body" aria-label={t("Recap of the turn")}>
      <div className="flex items-center gap-2 font-medium"><History className="size-3.5 text-info" />
        {t("Recap")}{r.ms ? t(" · ran {time}", { time: ago(r.ms) }) : ""}{r.away ? t(" · finished while you were away") : ""}</div>
      <p className="mt-1 text-muted-foreground">{tn(r.tools, "{n} tool call", "{n} tool calls")}{r.files.length ? tn(r.files.length, " · changed {n} file: {files}", " · changed {n} files: {files}", { files: r.files.slice(0, 5).map(base).join(", ") + (r.files.length > 5 ? "…" : "") }) : t(" · no files changed")}</p>
      {m.text && <p className="mt-1 line-clamp-2 whitespace-pre-wrap">{m.text}</p>}
    </section>
  )
}

const ICON: Record<string, typeof Wrench> = {
  Bash: SquareTerminal, Shell: SquareTerminal, Edit: FileCode2, MultiEdit: FileCode2, Write: FileCode2,
  Read: FileCode2, Grep: Search, Glob: Search, LS: Search, WebSearch: Search, TodoWrite: ListChecks,
}

const PICTURE = /^data:image\/(png|jpeg|gif|webp);base64,/
/** A tool's output as a table when it is JSON shaped like one (a list of objects, a flat object). */
function outputTable(out?: string) {
  const s = out?.trim()
  if (!s || !"[{".includes(s[0])) return null
  try { return tableOf(JSON.parse(s)) } catch { return null }  // cut short or not JSON: the text shows
}

/** A tool call: what it did in one line; click to see its output or edit. Pictures it returned show below. */
function ToolRow({ r }: { r: Row }) {
  const m = r.m
  const [open, setOpen] = useState(false), [raw, setRaw] = useState(false)
  const Icon = ICON[m.name || ""] || Wrench
  if (m.todos?.length) {
    const done = m.todos.filter((x) => x.status === "completed").length
    return (
      <div className="sline e-tool_call ml-9 rounded-md border bg-card px-3 py-2 text-body">
        <div className="mb-1.5 flex items-center gap-2 text-muted-foreground"><ListChecks className="size-3.5" />{t("Plan · step {n} of {total}", { n: Math.min(done + 1, m.todos.length), total: m.todos.length })}</div>
        <ul className="flex flex-col gap-1">
          {m.todos.map((x, i) => (
            <li key={i} className={cn("flex items-center gap-2", x.status === "completed" && "text-muted-foreground line-through")}>
              {x.status === "completed" ? <Check className="size-3 text-brand" /> : x.status === "in_progress" ? <Loader2 className="spin-now size-3 animate-spin text-info" /> : <span className="size-3 rounded-full border" />}
              {x.text}
            </li>
          ))}
        </ul>
      </div>
    )
  }
  const more = !!(r.output?.trim() || m.diff)
  const table = open && !raw ? outputTable(r.output) : null, pics = (r.images || []).filter((u) => PICTURE.test(u) || u.startsWith("/")).slice(0, 4)
  return (
    <div className="sline e-tool_call ml-9 flex flex-col gap-1.5">
      <button disabled={!more} onClick={() => setOpen(!open)} title={m.searches?.length || r.poll ? m.detail : undefined}
        className="flex w-fit max-w-full items-center gap-2 rounded-md border bg-card px-2 py-1 text-left font-mono text-xs text-muted-foreground enabled:hover:bg-muted/60">
        {more ? <ChevronRight className={cn("size-3 shrink-0 transition-transform", open && "rotate-90")} /> : <Icon className="size-3 shrink-0" />}
        {m.searches?.length ? (
          <span className="flex min-w-0 flex-col gap-0.5">
            {m.searches.map((x, i) => (
              <span key={i} className="search-line flex min-w-0 items-center gap-1.5">
                <Search className="size-3 shrink-0" /><span className="shrink-0 text-foreground">{x.cmd}</span>
                {x.pattern && <span className="truncate">{x.pattern}</span>}
                {x.path && <span className="shrink-0">{t("in {path}", { path: x.path })}</span>}
              </span>
            ))}
          </span>
        ) : r.poll ? <span className="truncate text-foreground">{t(r.pollKind === "got" ? "Received result for {name}" : r.pollKind === "wait" ? (r.ok === undefined ? "Waiting on {name}" : "Waited on {name}")
            : r.ok === undefined ? "Checking on {name}" : "Checked on {name}", { name: r.poll })}</span> : <>
          <span className="shrink-0 text-foreground">{m.name || t("tool")}</span>
          {m.detail && <span className="truncate">{m.detail}</span>}
        </>}
        {noMatches(r) ? <span className="shrink-0">{t("No matches")}</span>
          : r.ok === undefined ? (m.status === "running" ? <Loader2 className="size-3 shrink-0 animate-spin" /> : null)
          : r.ok ? <Check className="size-3 shrink-0 text-brand" /> : <X className="size-3 shrink-0 text-destructive" />}
      </button>
      {open && m.diff && <EditDiff d={m.diff} />}
      {table && <DataTable t={table} />}
      {open && r.output?.trim() && !table && (
        <pre className="max-h-72 overflow-auto rounded-md border bg-background/60 p-2 font-mono text-meta leading-5 whitespace-pre-wrap text-muted-foreground">{r.output}</pre>
      )}
      {open && (table || raw) && (
        <button className="tool-raw w-fit text-xs text-muted-foreground underline underline-offset-2" onClick={() => setRaw(!raw)}>{raw ? t("Show as a table") : t("Show the raw output")}</button>
      )}
      {pics.length > 0 && (
        <div className="tool-images flex flex-wrap gap-2">
          {pics.map((u, i) => <ToolImage key={i} src={u} alt={m.name ? t("Picture {n} from {name}", { n: i + 1, name: m.name }) : t("Picture {n} from the tool", { n: i + 1 })} />)}
        </div>
      )}
    </div>
  )
}

const IMAGE = /\.(png|jpe?g|gif|webp)$/i
/** A file sent with a message: its name, and a thumbnail of an image (read through the core's checked image read). */
/** A picture file on disk as a data: URL, read once `load` turns true ("" until then, or when it is not a picture). */
function useImageData(path: string, load: boolean): string {
  const [dir, name] = splitPath(path)
  const [src, setSrc] = useState("")
  useEffect(() => {
    if (!load || !IMAGE.test(name)) return
    let live = true
    invoke<string>("read_image", { root: dir, path: name }).then((u) => { if (live && u?.startsWith("data:image/")) setSrc(u) }, () => {})
    return () => { live = false }
  }, [dir, name, load])
  return src
}

/** A tool's picture: an old record holds it inline; a new one names its file, read when the row comes on screen. */
function ToolImage({ src, alt }: { src: string; alt: string }) {
  const box = useRef<HTMLSpanElement>(null), [seen, setSeen] = useState(false)
  const file = src.startsWith("/"), data = useImageData(file ? src : "", seen)
  useEffect(() => {
    if (!file || seen || !box.current) return
    const io = new IntersectionObserver((es) => { if (es.some((e) => e.isIntersecting)) { setSeen(true); io.disconnect() } }, { rootMargin: "200px" })
    io.observe(box.current)
    return () => io.disconnect()
  }, [file, seen])
  const url = file ? data : src
  return url ? <Img src={url} alt={alt} />
    : <span ref={box} role="img" aria-label={alt} className="tool-image-wait block h-24 w-32 rounded-md border bg-muted/40" />
}

function Attachment({ path }: { path: string }) {
  const name = base(path), src = useImageData(path, true)
  return (
    <span className="attachment flex max-w-56 flex-col gap-1 rounded-md border bg-background/60 p-1 text-xs" title={path}>
      {src && <img src={src} alt={name} className="max-h-32 rounded object-contain" />}
      <span className="flex items-center gap-1 truncate text-muted-foreground"><Paperclip className="size-3 shrink-0" aria-hidden /><span className="truncate">{name}</span></span>
    </span>
  )
}

/** Same row: a re-read of a chat brings new objects with the same content, which must not render again. */
const sameRow = (a: Row, b: Row) => a.ok === b.ok && a.poll === b.poll && a.pollKind === b.pollKind && a.output === b.output && a.images?.length === b.images?.length && (a.m === b.m || JSON.stringify(a.m) === JSON.stringify(b.m))

export const TranscriptRow = memo(function TranscriptRow({ r }: { r: Row }) {
  const m = r.m
  switch (m.event) {
    case "user":
      return (
        <div className="msg user ml-auto max-w-[80%] rounded-lg border bg-muted/60 px-3.5 py-2.5 text-sm whitespace-pre-wrap">
          {m.steer && <span className="mb-1 block text-xs text-muted-foreground">{t("Sent during the turn")}</span>}{m.text}
          {!!m.attachments?.length && (
            <span className="attachments mt-2 flex flex-wrap gap-2" role="list" aria-label={t("Attached files")}>
              {m.attachments.map((p) => <span key={p} role="listitem"><Attachment path={p} /></span>)}
            </span>
          )}
        </div>
      )
    case "agent_message":
      return (
        <div className="msg agent group/msg flex gap-3">
          <span className="mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-md bg-brand/15 text-brand"><Sparkles className="size-3.5" /></span>
          <div className="min-w-0 flex-1 pt-0.5 text-sm leading-relaxed"><Markdown text={m.text || ""} cards />
            {(m as { cut?: boolean }).cut && <p className="msg-cut mt-1 text-xs text-muted-foreground italic">{t("Stopped before the reply was finished.")}</p>}</div>
          <CopyButton text={() => m.text || ""} label={t("Copy message")} className="copy-msg shrink-0 opacity-0 group-hover/msg:opacity-100 focus-visible:opacity-100" />
        </div>
      )
    case "recap":
      return <Recap m={m} />
    case "deliverables":
      return <Deliverables m={m} />
    case "reasoning":
      return <Thought m={m} />
    case "tool_call":
      return <ToolRow r={r} />
    case "question":
      return (
        <div className="sline e-question ml-9 flex items-start gap-2 text-sm">
          <CircleHelp className="mt-0.5 size-3.5 shrink-0 text-info" />
          <span className="min-w-0 whitespace-pre-wrap">{m.kind === "permission" ? (m.tool ? t("Asked to use {tool}", { tool: toolName(m.tool) }) : t("Asked to use a tool")) : m.text}</span>
        </div>
      )
    case "answer":
      return (
        <div className="sline e-answer ml-9 flex items-start gap-2 text-sm text-muted-foreground">
          <CornerDownRight className="mt-0.5 size-3.5 shrink-0" />
          <span className="min-w-0 whitespace-pre-wrap">{m.timeout ? t("No answer in time: the agent decided itself") : m.closed ? t("Not answered") : t("You answered: {text}", { text: m.text || "" })}</span>
        </div>
      )
    case "notice":
      if (m.kind === "computer") return (   // what the agent did or asked in another app (desktop/src-tauri/src/desk)
        <div className="sline e-computer ml-9 flex items-start gap-2 text-sm text-muted-foreground">
          <Monitor className="mt-0.5 size-3.5 shrink-0" /><span className="min-w-0 wrap-anywhere whitespace-pre-wrap">{m.text}</span>
        </div>
      )
      return (
        <div className="sline e-notice flex flex-col gap-1.5 text-body text-muted-foreground">
          <div className="flex items-center gap-2"><span className="h-px flex-1 bg-border" /><span>{m.kind === "model" && m.model ? t("Model changed to {model}", { model: m.model }) : m.text}</span>
            {m.chat && <button className="text-foreground underline underline-offset-2" onClick={() => dispatchEvent(new CustomEvent("practorum:open-chat", { detail: m.chat }))}>{t("Open chat")}</button>}
            <span className="h-px flex-1 bg-border" /></div>
          {m.summary && <details className="rounded-md border bg-card px-3 py-2"><summary className="cursor-default">{t("Summary")}</summary><div className="pt-2 text-sm text-foreground"><Markdown text={m.summary} /></div></details>}
        </div>
      )
    case "proposal": {
      const a = m.automation || {}
      const when = a.kind === "cron" ? a.schedule || t("every day at 9") : a.kind === "github" ? `GitHub: ${a.event || "issue"}` : a.kind
      return (
        <div className="sline e-proposal ml-9 flex flex-col gap-1.5 rounded-md border bg-card px-3 py-2.5 text-sm">
          <div className="flex items-center gap-2 text-xs text-muted-foreground"><Timer className="size-3.5" />{t("Proposed automation · not saved yet")}</div>
          <div className="font-medium">{String(a.name)} <span className="font-normal text-muted-foreground">· {String(when)}</span></div>
          <p className="line-clamp-3 text-xs whitespace-pre-wrap text-muted-foreground">{String(a.brief || "")}</p>
          <button className="proposal-review w-fit rounded-md border px-2 py-1 text-xs font-medium hover:bg-muted"
            onClick={() => dispatchEvent(new CustomEvent("practorum:automation-draft", { detail: a }))}>{t("Review and save…")}</button>
        </div>
      )
    }
    default:
      return <div className="sline e-error ml-9 flex items-center gap-2 text-body text-destructive"><CircleAlert className="size-3.5 shrink-0" />{m.text || t("error")}</div>
  }
}, (a, b) => sameRow(a.r, b.r))
