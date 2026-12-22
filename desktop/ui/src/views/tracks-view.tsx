import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { Archive, BarChart3, Bot, Megaphone, Check, Columns3, ExternalLink, FileStack, FileText, FlaskConical, List, GitPullRequest, ListChecks, MessagesSquare, NotebookPen, Plus, ScrollText, Settings2, Pencil, Send, Trash2, TriangleAlert, Upload, Waypoints, Workflow, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Switch } from "@/components/ui/switch"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Textarea } from "@/components/ui/textarea"
import { FilePreview, type Artifact } from "@/components/artifacts-panel"
import { DocReview, type Note } from "@/components/doc-review"
import { TaskTarget } from "@/components/markdown"
import { EngineSelect } from "@/components/engine-select"
import { StatusBadge } from "@/components/status"
import { ExperimentsTab, type Experiment } from "@/components/ws-experiments"
import { InsightsTab, type Insights } from "@/components/ws-insights"
import { trustFolder } from "@/components/trust-dialog"
import { diskWarning } from "@/components/disk-warning"
import { base, clock } from "@/lib/format"
import { chatDefaults, MERGE_ASK_WHY, mergeChoices, mergeDefault, mergeFlag, runLimits, type Settings } from "@/lib/settings"
import { invoke, openUrl, pickFiles, type ChatData, type Project } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { SkeletonRows } from "@/components/ui/skeleton"
import { t, tn } from "@/lib/i18n"
import { withKeys } from "@/lib/shortcuts"
import { ChatView } from "@/views/chat-view"
import { toastError, errorText } from "@/lib/errors"
import { useConfirm } from "@/components/confirm-dialog"

export type Track = { id: string; name: string; goal: string; repo: string; engine: string; chat: string; template?: string
  approve_plan: boolean; merge_approval?: string; auto_start?: boolean; max_parallel: number; max_per_day: number; autofix_daily?: number | null; created: number; archived?: boolean
  wake?: boolean; wake_per_day?: number; wake_quiet_min?: number; checkin_hours?: number
  budget_usd?: number; compact_at?: number; from_defaults?: string[]; working?: number; started?: number; open_tasks?: number; waiting?: number } & Partial<Record<ModelKey, string>>
type ModelKey = "plan_model" | "build_model" | "review_model" | "plan_effort" | "build_effort" | "review_effort"
type Work = { at: number; kind: "run" | "chat"; id: string; title: string; status: string; pr?: string; last?: number }
type LinkedWork = { kind: "run" | "chat"; id: string; title: string; status: string; pr?: string }
type Task = { id: string; title: string; detail?: string; state: string; stage?: string; outcome?: string; links?: { url: string; source: string }[]; note?: string; updated?: number; work?: LinkedWork[]; plan?: boolean }
type Action = { at: number; tool: string; args: Record<string, unknown>; ok: boolean; result: string }
type Request = { ws: string; id: string; tool: "start_run" | "start_chat"; text: string; title: string; repo: string; name: string; approvePlan: boolean; mergeApproval?: string | null; ask?: boolean; task?: string | null; review?: string | null
  models?: Partial<Record<ModelKey, string>>   // the track's own models for the work it starts
  budgetLeft?: number }   // what is left of the track's budget (none set: absent)
type Entry = { at: number; text: string; state?: string; estimate?: number }
type Logbook = { id: string; title: string; about?: string; kind: string; state: string; estimate?: number; tasks?: string[]; docs?: string[]; updated?: number; history: Entry[]
  outcome?: string; plan?: string; validation?: string; evidence?: string[] }   // a goal
type WsData = { meta: Track; work: Work[]; tasks: Task[]; logbook: Entry[]; logbooks?: Logbook[]; actions: Action[]; pending?: Request[]; queued?: Request[]; insights?: Insights | null; experiments?: Experiment[]; messages?: Entry[]; spent?: number }

// starters: a name and a goal to edit, in our own words
const TEMPLATES = [
  { id: "ship", name: "Ship a feature end to end", goal: "Take this feature from idea to merged: <describe the feature>. Split it into runs of feature size, keep the task list current, and tell me what waits on my review." },
  { id: "ci", name: "Keep CI green", goal: "Keep this repository's checks passing. Run the test suite, find the cause of each failure, start a fix for it, and note what broke and why.",
    // a cron automation the track owns (04-033): each run is delivered to it and wakes the orchestrator
    automation: { at: "09:00", days: ["mon", "tue", "wed", "thu", "fri"],
      brief: "Run this repository's test suite and its checks. If one fails, find the cause and fix it, with a test that shows the fix. If all pass, change nothing and say so." } },
  { id: "triage", name: "Triage and fix issues", goal: "Go through the open issues (gh issue list). Sort them by impact, fix the small and clear ones, and list the rest as tasks with what you recommend." },
  { id: "advisories", name: "Triage security advisories", goal: "Find and settle this repository's security advisories. Start a chat that only reads and runs the audit tool of each ecosystem here (npm audit --json, pip-audit, cargo audit) and reports every advisory. Add one task per advisory with stage triage. Move each through plan, fix, validate and confirm: start a run for a fix, linked to its task, and end each task with an outcome (fixed, accept-risk, defer, not-affected or wont-fix) and why." },
  { id: "metric", name: "Improve a metric", goal: "Improve this metric: <what it is, the command that measures it, and whether higher or lower is better>. Measure the baseline and its noise, try one idea per run, record each experiment, and keep only what beats the noise." },
  { id: "debt", name: "Pay down tech debt", goal: "Find the riskiest debt in this repository: dead code, missing tests, outdated dependencies. List it as tasks in order of risk, then fix them one at a time." },
  { id: "blank", name: "Blank", goal: "" },
]
const LIVE = new Set(["running", "awaiting", "merge_waiting", "paused", "starting"])
const CHAT_FLOOR_USD = 0.5   // below this much budget left, a track starts no chat
const TASK_GROUPS: [string, string][] = [["waiting", "Waiting on you"], ["in_progress", "In progress"], ["todo", "To do"], ["done", "Done"], ["canceled", "Canceled"]]
const RANK: Record<string, number> = { off: 0, low: 1, medium: 2, high: 3, full: 4 }
const EFFORTS: [string, string][] = [["default", "From Settings"], ["low", "Low"], ["medium", "Medium"], ["high", "High"]]
const LOGBOOK_STATE: Record<string, string> = { open: "In progress", done: "Done", dropped: "Dropped" }
// a finding's stage and how it ended (track_mcp.py TASK_STAGES, TASK_OUTCOMES)
const STAGE: Record<string, string> = { triage: "Triage", plan: "Plan", fix: "Fix", validate: "Validate", confirm: "Confirm" }
const OUTCOME: Record<string, string> = { fixed: "Fixed", "accept-risk": "Risk accepted", defer: "Deferred", "not-affected": "Not affected", "wont-fix": "Won't fix" }
/** Stored task ids (t3) as people see them (Task 3). */
export const taskLabel = (id: string) => id.replace(/^t(\d+)$/, "Task $1")

/** Start what a track's orchestrator asked for, through the same calls the New run dialog and a new chat make
 *  (trust check, plan approval as the track says, Settings and the project's defaults), then answer it. */
async function serve(r: Request, settings: Settings, projects: Project[]) {
  const s = { ...settings, ...(projects.find((p) => p.repo === r.repo)?.defaults || {}) } as Settings
  const engine = s.engine || "claude-code", m = r.models || {}, left = r.budgetLeft
  let result: Record<string, unknown>
  try {
    // nobody watches to say "Start anyway" here: under 1 GB a run's new worktree is not made
    if (r.tool === "start_run" && (await diskWarning(r.repo))?.level === "critical")
      throw "under 1 GB of disk is free, so no run was started: ask the user to free some space (Settings → Worktrees)"
    if (r.tool === "start_chat" && left !== undefined && left < CHAT_FLOOR_USD) {
      // each turn is capped at what is left (claude), but a turn on almost nothing left would do no useful work
      result = { ok: false, error: `only $${left.toFixed(2)} of this track's budget is left, too little to start a chat; the user can raise the budget` }
      toast.error(t("{name}: too little budget left to start a chat", { name: r.name }))
      await invoke("answer_track_request", { ws: r.ws, id: r.id, result }).catch(() => {})
      return
    }
    const limits = runLimits(s)
    if (left !== undefined) limits.budgetUsd = Math.min(limits.budgetUsd ?? left, left)
    if (r.tool === "start_run") {
      const space = await invoke<string>("start_run", {
        repo: r.repo, brief: r.text, engine, validator: s.validator ?? "", model: m.build_model || s.model || "", planModel: m.plan_model || s.planModel || "",
        validatorModel: m.review_model || s.validatorModel || "", effort: m.build_effort || s.effort || "", planEffort: m.plan_effort || s.planEffort || "",
        validatorEffort: m.review_effort || s.validatorEffort || "",
        homeOverride: s.practorumHome || "", approve: r.approvePlan, sandbox: s.sandbox !== false,
        // the same limits as the New run dialog, as numbers (a project's saved defaults may hold strings)
        options: { ...limits, questions: true, track: r.ws, readiness: s.readiness || "block", allowNoE2e: !!s.allowNoE2e, skipUserTests: !!s.skipUserTests,
                   readinessBlockTests: !!s.readinessTests, allowNotes: !!s.allowNotes,
                   mergeApproval: r.mergeApproval ? mergeFlag(r.mergeApproval, mergeDefault(r.repo, projects)) : undefined },   // none picked: the engine's rule decides
      })
      result = { ok: true, kind: "run", id: space, title: r.title, approval: r.approvePlan }
    } else {
      // a goal's review: a fresh chat on the reviewer engine of Settings that reads only
      const eng = r.review ? s.validator || engine : engine
      const d = chatDefaults(eng)
      const model = r.review ? m.review_model || s.validatorModel || d.model : m.build_model || d.model
      const effort = r.review ? m.review_effort || s.validatorEffort || d.effort : m.build_effort || d.effort
      // a chat the orchestrator starts runs while nobody watches: no higher than Low (edits only), anything else asks
      const autonomy = r.review ? "off" : RANK[d.autonomy] > RANK.low ? "low" : d.autonomy
      const id = await invoke<string>("new_chat", { engine: eng, model, cwd: r.repo })
      await invoke("share_track_files", { ws: r.ws, chat: id })
      await invoke("send_chat", { id, message: r.text, engine: eng, model, spec: false, autonomy, effort,
                                  homeOverride: s.practorumHome || "", attachments: [] })
      result = { ok: true, kind: "chat", id, title: r.title }
    }
    toast.success(r.tool === "start_run" ? t("{name}: started a run", { name: r.name }) : t("{name}: started a chat", { name: r.name }))
  } catch (e) {
    result = { ok: false, error: trustFolder(e) ? "this folder is not trusted yet: the user must trust it in the app first" : String(e) }
  }
  await invoke("answer_track_request", { ws: r.ws, id: r.id, result }).catch(() => {})
}

/** Comments on one of the track's documents go to its orchestrator as a turn (it reads only, as always), on the
 *  model and effort its chat uses. */
async function commentsToOrchestrator(meta: Track, what: string, notes: Note[]): Promise<boolean> {
  const text = notes.map((n) => (n.quote ? `> ${n.quote.replace(/\n/g, "\n> ")}\n` : "") + (n.gone ? t("(no longer in this version) ") : n.line ? `line ${n.line}: ` : "") + n.text).join("\n\n")
  const message = t("The user commented on {what}:", { what }) + "\n\n" + text
  try {
    if (await sendComments(meta, message)) toast.success(t("Sent to the lead agent"))
    else {   // kept in the track's folder until its turn ends, so a quit loses nothing
      await invoke("hold_track_comment", { ws: meta.id, message })
      toast(t("The lead agent is busy: your comments go to it when its turn ends"))
    }
    return true
  } catch (e) { toastError(e, t("Could not send it")); return false }
}

/** Comments to the orchestrator as one turn; false when its turn still runs (the core takes one turn at a time). */
async function sendComments(meta: Pick<Track, "chat" | "engine">, message: string): Promise<boolean> {
  const m = ((await invoke<ChatData>("read_chat", { id: meta.chat })).meta || {}) as { model?: string; effort?: string }
  try {
    await invoke("send_chat", { id: meta.chat, message, engine: meta.engine, model: m.model || "", spec: false, autonomy: "off", effort: m.effort || "", attachments: [] })
    return true
  } catch (e) { if (String(e).includes("already running")) return false; throw e }
}
const failedHeld = new Set<string>()   // said once each: a held comment that fails stays on disk and is tried again
/** Send each track's oldest held comment once its orchestrator's turn has ended; it leaves the disk once sent. */
async function flushComments() {
  for (const c of (await invoke<{ ws: string; id: string; message: string; chat: string; engine: string }[]>("held_track_comments")) || []) {
    try {
      if (!(await sendComments(c, c.message))) continue
      await invoke("drop_held_track_comment", { ws: c.ws, id: c.id })
      toast.success(t("Sent to the lead agent"))
    } catch (e) { if (!failedHeld.has(c.ws + c.id)) { failedHeld.add(c.ws + c.id); toastError(e, t("Could not send it")) } }
  }
}

/** The user's answer to a request that waited for approval: Approve claims it once and starts it, Decline tells the
 *  orchestrator no. */
async function decide(r: Request, approve: boolean, settings: Settings, projects: Project[]) {
  try {
    if (approve) await serve(await invoke<Request>("claim_track_request", { ws: r.ws, id: r.id }), settings, projects)
    else await invoke("answer_track_request", { ws: r.ws, id: r.id, result: { ok: false, error: "The user declined this request." } })
  } catch (e) { toastError(e, t("Could not answer the request")) }
}

/** While the app is open, take the work orchestrators ask for (every 2 s): start it when the track may start work
 *  without asking, else say that a request waits for approval in the track. */
export function useTrackRequests(settings: Settings, projects: Project[]) {
  const cur = useRef({ settings, projects }); cur.current = { settings, projects }
  useEffect(() => {
    let busy = false
    const tick = async () => {
      if (busy) return
      busy = true
      try {
        await flushComments()
        for (const r of (await invoke<Request[]>("take_track_requests")) || []) {
          if (r.ask) toast(r.tool === "start_run" ? t("{name}: the lead agent asks to start a run", { name: r.name }) : t("{name}: the lead agent asks to start a chat", { name: r.name }),
            { description: t("Open the track to read it and approve or decline.") })
          else await serve(r, cur.current.settings, cur.current.projects)
        }
      }
      catch { /* the next tick tries again */ }
      finally { busy = false }
    }
    const timer = setInterval(tick, 2000)  // not at once: the projects (their run defaults) load first
    return () => clearInterval(timer)
  }, [])
}

function NewTrack({ open, onOpenChange, projects, repo, engine, onCreated }: {
  open: boolean; onOpenChange: (o: boolean) => void; projects: Project[]; repo: string; engine: string; onCreated: (w: Track) => void
}) {
  const [tpl, setTpl] = useState("ship"), [name, setName] = useState(""), [goal, setGoal] = useState("")
  const [where, setWhere] = useState(""), [eng, setEng] = useState("claude-code"), [err, setErr] = useState(""), [busy, setBusy] = useState(false)
  const [auto, setAuto] = useState(true)
  const plan = TEMPLATES.find((x) => x.id === tpl)?.automation
  useEffect(() => {
    if (!open) return
    const tp = TEMPLATES[0]; setTpl(tp.id); setName(t(tp.name)); setGoal(tp.goal && t(tp.goal)); setErr(""); setEng(!engine || engine === "grok" ? "claude-code" : engine); setAuto(true)
    invoke<{ engine?: string }>("track_defaults").then((d) => { if (d?.engine) setEng(d.engine) }, () => {})
    setWhere(projects.some((p) => p.repo === repo) ? repo : projects[0]?.repo || "")
  }, [open, projects, repo, engine])
  const pick = (id: string) => { const tp = TEMPLATES.find((x) => x.id === id)!; setTpl(id); setName(id === "blank" ? "" : t(tp.name)); setGoal(tp.goal && t(tp.goal)) }
  async function create() {
    setErr("")
    if (!name.trim() || !goal.trim()) { setErr(t("Give it a name and a goal.")); return }
    if (!where) { setErr(t("Pick a project.")); return }
    setBusy(true)
    try {
      const w = await invoke<Track>("create_track", { name, goal, repo: where, engine: eng, model: "", template: tpl })
      if (plan && auto) {
        // the automation's name is a file name: letters, digits and dashes from the track's name
        const slug = (name.normalize("NFD").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) || "track") + "-" + w.id.slice(-4)
        await invoke("create_automation", { kind: "cron", repo: where, brief: t(plan.brief), name: slug, engine: eng, at: plan.at, days: plan.days, ask: true,   // its plans wait for the user, as an automation's do by default
          extra: { track: w.id, description: t("Runs for the track {name}", { name: w.name }) } })
          .catch((e) => toast.error(t("The track started, but its automation was not added: {error}", { error: errorText(e) })))
      }
      onCreated(w); onOpenChange(false)
    }
    catch (e) { setErr(errorText(e)) }
    setBusy(false)
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="ws-new" className="gap-4 sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t("New track")}</DialogTitle>
          <DialogDescription>{t("A lead agent that plans toward a goal and starts runs and chats for it. Plans still wait for your approval.")}</DialogDescription>
        </DialogHeader>
        <div role="group" aria-label={t("Start from")} className="grid grid-cols-3 gap-2">
          {TEMPLATES.map((tp) => (
            <button key={tp.id} data-template={tp.id} aria-pressed={tpl === tp.id} onClick={() => pick(tp.id)}
              className={cn("ws-template rounded-lg border p-2 text-left text-xs leading-snug hover:bg-muted", tpl === tp.id && "border-ring bg-muted")}>{t(tp.name)}</button>
          ))}
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="ws-name">{t("Name")}</Label>
          <Input id="ws-name" value={name} maxLength={80} onChange={(e) => setName(e.target.value)} placeholder={t("What it works toward, in a few words")} />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="ws-goal">{t("Goal")}</Label>
          <Textarea id="ws-goal" value={goal} onChange={(e) => setGoal(e.target.value)} className="min-h-24" placeholder={t("What should get done, and how you will know it is done")} />
        </div>
        <div className="grid grid-cols-2 gap-4">
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="ws-project">{t("Project")}</Label>
            <Select items={projects.map((p) => ({ value: p.repo, label: p.name }))} value={where} onValueChange={(v) => setWhere(String(v ?? ""))}>
              <SelectTrigger id="ws-project" aria-label={t("Project")} className="w-full"><SelectValue placeholder={t("No projects yet")} /></SelectTrigger>
              <SelectContent>{projects.map((p) => <SelectItem key={p.repo} value={p.repo}>{p.name}</SelectItem>)}</SelectContent>
            </Select>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="ws-engine">{t("Lead agent")}</Label>
            <EngineSelect id="ws-engine" lead value={eng} onChange={setEng} />
          </div>
        </div>
        {plan && (
          <label className="flex items-start gap-3 rounded-lg border p-3 text-sm">
            <Switch id="ws-auto" checked={auto} onCheckedChange={setAuto} />
            <span><span className="block">{t("Also run its check every weekday at {time}", { time: plan.at })}</span>
              <span className="block text-xs text-muted-foreground">{t("An automation this track owns: each run is listed here and wakes the lead agent with its result.")}</span></span>
          </label>
        )}
        {err && <p id="ws-err" className="text-sm text-destructive">{err}</p>}
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
          <Button id="ws-create" disabled={busy} onClick={create}><Waypoints />{t("Start track")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function Empty({ text }: { text: string }) {
  return <p className="ws-empty p-6 text-center text-sm text-muted-foreground">{text}</p>
}

/** One run or chat it started: open it, rename it, and for an idle chat, reply in it from here. */
function WorkRow({ w, ws, onOpen, onChanged }: { w: Work; ws: string; onOpen: () => void; onChanged: () => void }) {
  const [naming, setNaming] = useState<string | null>(null), [reply, setReply] = useState(""), [busy, setBusy] = useState(false)
  const rename = async () => {
    const title = naming?.trim()
    if (!title || title === w.title) { setNaming(null); return }
    try { await invoke("rename_track_work", { ws, work: w.id, title }); setNaming(null); onChanged() } catch (e) { toastError(e, t("Could not save it")) }
  }
  const send = async () => {
    if (!reply.trim()) return
    setBusy(true)
    try {
      const m = ((await invoke<ChatData>("read_chat", { id: w.id })).meta || {}) as { engine?: string; model?: string; effort?: string; autonomy?: string }
      // a chat the orchestrator started stays at Low autonomy at most, as when it started it
      const autonomy = RANK[m.autonomy || "low"] > RANK.low ? "low" : m.autonomy || "low"
      await invoke("send_chat", { id: w.id, message: reply.trim(), engine: m.engine || "claude-code", model: m.model || "", spec: false, autonomy, effort: m.effort || "", attachments: [] })
      setReply(""); toast.success(t("Sent")); onChanged()
    } catch (e) { toastError(e, t("Could not send it")) }
    setBusy(false)
  }
  return (
    <li className="ws-work flex flex-col gap-2 rounded-md border bg-card px-3 py-2" data-kind={w.kind} data-id={w.id}>
      <div className="flex items-center gap-3">
        {w.kind === "run" ? <Workflow className="size-4 shrink-0 text-muted-foreground" aria-label={t("Run")} /> : <MessagesSquare className="size-4 shrink-0 text-muted-foreground" aria-label={t("Chat")} />}
        <div className="min-w-0 flex-1">
          {naming !== null ? (
            <Input className="ws-rename-box h-7 text-sm" autoFocus value={naming} maxLength={120} aria-label={t("Title")} onChange={(e) => setNaming(e.target.value)} onBlur={rename}
              onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); rename() } else if (e.key === "Escape") { e.stopPropagation(); setNaming(null) } }} />
          ) : <p className="truncate text-sm">{w.title || base(w.id)}</p>}
          <p className="text-xs text-muted-foreground">{w.kind === "run" ? t("Run · started {time}", { time: clock(w.at) }) : t("Chat · started {time}", { time: clock(w.at) })}</p>
        </div>
        <StatusBadge status={w.status} />
        <Button size="icon-xs" variant="ghost" className="ws-rename" aria-label={t("Rename")} onClick={() => setNaming(w.title || base(w.id))}><Pencil /></Button>
        <Button size="xs" variant="ghost" className="ws-open" disabled={w.status === "deleted"} onClick={onOpen}>{t("Open")}</Button>
      </div>
      {w.kind === "chat" && w.status === "idle" && (
        <div className="flex gap-2">
          <Input className="ws-reply h-7 text-xs" value={reply} placeholder={t("Reply in this chat")} aria-label={t("Reply in this chat")}
            onChange={(e) => setReply(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); send() } }} />
          <Button size="xs" variant="outline" className="ws-reply-send" disabled={busy || !reply.trim()} onClick={send}><Send />{t("Send")}</Button>
        </div>
      )}
    </li>
  )
}

const IDLE: [string, string, number][] = [["all", "All", 0], ["hour", "Idle over 1 hour", 3600], ["day", "Idle over 1 day", 86400]]

/** What it started, working first, with a search over titles and a filter by how long finished work has been idle. */
function AgentsTab({ data, onOpen, onChanged }: { data: WsData; onOpen: (w: Work) => void; onChanged: () => void }) {
  const [q, setQ] = useState(""), [idle, setIdle] = useState("all")
  const want = q.trim().toLowerCase(), secs = IDLE.find(([k]) => k === idle)?.[2] || 0, now = Date.now() / 1000
  const shown = data.work.filter((w) => (!want || (w.title || base(w.id)).toLowerCase().includes(want))
    && (!secs || (!LIVE.has(w.status) && now - (w.last || w.at) > secs)))
  if (!data.work.length) return data.queued?.length ? null : <Empty text={t("Nothing started yet. Runs and chats the lead agent starts show up here.")} />
  return (
    <>
      <div className="mb-3 flex items-center gap-2">
        <Input id="ws-agents-search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Search titles")} aria-label={t("Search titles")} className="h-7 max-w-64 text-xs" />
        <div id="ws-agents-idle" role="group" aria-label={t("Idle for")} className="ml-auto flex gap-1">{IDLE.map(([k, label]) => (
          <Button key={k} data-idle={k} size="xs" variant={idle === k ? "secondary" : "ghost"} aria-pressed={idle === k} onClick={() => setIdle(k)}>{t(label)}</Button>))}</div>
      </div>
      {!shown.length ? <Empty text={t("Nothing matches.")} /> : ([["Working", shown.filter((w) => LIVE.has(w.status))], ["Finished", shown.filter((w) => !LIVE.has(w.status))]] as [string, Work[]][])
        .filter(([, l]) => l.length).map(([name, l]) => (
          <section key={name} aria-label={t(name)} className="mb-4">
            <h2 className="mb-2 text-xs font-medium text-muted-foreground">{t(name)} · {l.length}</h2>
            <ul className="flex flex-col gap-1.5">{[...l].reverse().map((w) => <WorkRow key={w.id} w={w} ws={data.meta.id} onOpen={() => onOpen(w)} onChanged={onChanged} />)}</ul>
          </section>
        ))}
    </>
  )
}

const SOURCES: Record<string, string> = { github: "GitHub", gitlab: "GitLab", sentry: "Sentry", linear: "Linear", jira: "Jira", slack: "Slack" }
/** A link's chip: its source, with the issue number for GitHub and GitLab; the host for any other link. */
function chipOf(l: { url: string; source: string }) {
  const name = SOURCES[l.source]
  if (!name) { try { return new URL(l.url).host } catch { return l.url.slice(0, 40) } }
  const n = (l.source === "github" || l.source === "gitlab") && l.url.match(/\/(?:issues|work_items)\/(\d+)/)?.[1]
  return n ? `${name} #${n}` : name
}

/** A task: its TASK id, text, and the runs and chats started for it with their live status. */
function TaskRow({ task, onOpen, highlight, ws, onComments }: { task: Task; onOpen: (w: LinkedWork) => void; highlight?: boolean; ws: string
  onComments: (task: Task, notes: Note[]) => Promise<boolean> }) {
  const ref = useRef<HTMLLIElement>(null), [plan, setPlan] = useState<string | null>(null)
  const togglePlan = () => { if (plan !== null) setPlan(null); else invoke<string>("read_track_plan", { ws, task: task.id }).then(setPlan, (e) => toastError(e, t("Could not read it"))) }
  useEffect(() => { if (highlight) ref.current?.scrollIntoView({ block: "nearest" }) }, [highlight])
  return (
    <li ref={ref} className={cn("ws-task rounded-md border bg-card px-3 py-2 text-sm", highlight && "ring-2 ring-ring")} data-state={task.state} data-id={task.id} data-highlight={highlight || undefined}>
      <p className="flex items-start gap-2"><span className="font-mono text-xs text-muted-foreground">{taskLabel(task.id)}</span><span className="min-w-0 flex-1">{task.title}</span>
        {task.stage && STAGE[task.stage] && <span className="ws-task-stage shrink-0 rounded border px-1.5 text-meta text-muted-foreground" data-stage={task.stage}>{t(STAGE[task.stage])}</span>}
        {task.outcome && OUTCOME[task.outcome] && <span className="ws-task-outcome shrink-0 rounded bg-muted px-1.5 text-meta" data-outcome={task.outcome}>{t(OUTCOME[task.outcome])}</span>}
        {task.plan && <Button size="xs" variant="ghost" className="ws-task-plan-open" aria-expanded={plan !== null} onClick={togglePlan}><FileText />{t("Plan")}</Button>}</p>
      {plan !== null && <div className="ws-task-plan mt-2 max-h-[32rem] overflow-auto rounded-md border bg-background p-3 text-sm">
        <DocReview doc={`ws:${ws}:${task.id}`} text={plan} onSend={(n) => onComments(task, n)} /></div>}
      {!!task.links?.length && (
        <p className="mt-1 flex flex-wrap gap-1">{task.links.filter((l) => /^https?:\/\//.test(l.url)).map((l) => (
          <button key={l.url} data-source={l.source} title={l.url} onClick={() => openUrl(l.url)}
            className="ws-task-link flex items-center gap-1 rounded border px-1.5 text-meta text-muted-foreground hover:bg-muted hover:text-foreground">{chipOf(l)}</button>))}</p>
      )}
      {task.detail && <p className="mt-1 text-xs whitespace-pre-wrap text-muted-foreground">{task.detail}</p>}
      {task.note && <p className="mt-1 text-xs whitespace-pre-wrap">{task.note}</p>}
      {!!task.work?.length && (
        <ul aria-label={t("Started for it")} className="mt-2 flex flex-col gap-1">{task.work.map((w) => (
          <li key={w.id} className="ws-task-work flex items-center gap-2 text-xs" data-kind={w.kind}>
            {w.kind === "run" ? <Workflow className="size-3.5 shrink-0 text-muted-foreground" aria-label={t("Run")} /> : <MessagesSquare className="size-3.5 shrink-0 text-muted-foreground" aria-label={t("Chat")} />}
            <span className="min-w-0 flex-1 truncate">{w.title || base(w.id)}</span>
            <StatusBadge status={w.status} />
            <Button size="xs" variant="ghost" className="ws-open" disabled={w.status === "deleted"} onClick={() => onOpen(w)}>{t("Open")}</Button>
          </li>))}</ul>
      )}
    </li>
  )
}

/** The task list or board (one column per state, kept in localStorage), a filter over id, title, detail and note, and
 *  keys of its own while focus is in the tab: ⌘B list or board, F the filter, ⇧F clears it. */
function TasksTab({ tasks, onOpen, focus, ws, onComments }: { tasks: Task[]; onOpen: (w: LinkedWork) => void; focus: string; ws: string
  onComments: (task: Task, notes: Note[]) => Promise<boolean> }) {
  const [view, setView] = useState(() => (localStorage.getItem("practorum.wsTaskView") === "board" ? "board" : "list"))
  const [q, setQ] = useState(""), box = useRef<HTMLInputElement>(null)
  const pick = (v: string) => { setView(v); try { localStorage.setItem("practorum.wsTaskView", v) } catch { /* storage full: kept for this session only */ } }
  const want = q.trim().toLowerCase()
  const shown = want ? tasks.filter((x) => [taskLabel(x.id), x.title, x.detail, x.note].some((f) => f?.toLowerCase().includes(want))) : tasks
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.metaKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "b") { e.preventDefault(); e.stopPropagation(); pick(view === "board" ? "list" : "board"); return }
    if ((e.target as HTMLElement).closest("input, textarea, [contenteditable]") || e.metaKey || e.ctrlKey || e.altKey) return
    if (e.key === "f" && !e.shiftKey) { e.preventDefault(); box.current?.focus() }
    else if (e.key === "F" && e.shiftKey) { e.preventDefault(); setQ("") }
  }
  const row = (task: Task) => <TaskRow key={task.id} task={task} onOpen={onOpen} highlight={task.id === focus} ws={ws} onComments={onComments} />
  if (!tasks.length) return <Empty text={t("No tasks yet. The lead agent keeps its task list here.")} />
  return (
    <div id="ws-tasks-pane" tabIndex={-1} onKeyDown={onKeyDown} className="flex min-h-0 flex-1 flex-col gap-3 outline-none">
      <div className="flex items-center gap-2">
        <Input id="ws-task-filter" ref={box} value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Filter tasks (F)")} aria-label={t("Filter tasks")} className="h-7 max-w-64 text-xs"
          onKeyDown={(e) => { if (e.key === "Escape" && q) { e.stopPropagation(); setQ("") } }} />
        <div role="group" aria-label={t("Show tasks as")} className="ml-auto flex gap-1">
          <Button size="xs" variant={view === "list" ? "secondary" : "ghost"} aria-pressed={view === "list"} onClick={() => pick("list")}><List />{t("List")}</Button>
          <Button size="xs" variant={view === "board" ? "secondary" : "ghost"} aria-pressed={view === "board"} title={withKeys(t("List or board"), "list")} onClick={() => pick("board")}><Columns3 />{t("Board")}</Button>
        </div>
      </div>
      {!shown.length ? <Empty text={t("No task matches the filter.")} /> : view === "board" ? (
        <div className="ws-board grid min-h-0 flex-1 grid-cols-5 gap-2 overflow-auto">
          {TASK_GROUPS.map(([state, label]) => {
            const l = shown.filter((x) => x.state === state)
            return (
              <section key={state} aria-label={t(label)} className="ws-column flex min-w-0 flex-col gap-1.5 rounded-md bg-muted/40 p-2">
                <h2 className="text-xs font-medium text-muted-foreground">{t(label)} · {l.length}</h2>
                <ul className="flex flex-col gap-1.5">{l.map(row)}</ul>
              </section>
            )
          })}
        </div>
      ) : (
        <div className="min-h-0 flex-1 overflow-auto">{TASK_GROUPS.map(([state, label]) => {
          const l = shown.filter((x) => x.state === state)
          return l.length ? (
            <section key={state} aria-label={t(label)} className="mb-4">
              <h2 className="mb-2 text-xs font-medium text-muted-foreground">{t(label)} · {l.length}</h2>
              <ul className="flex flex-col gap-1.5">{l.map(row)}</ul>
            </section>
          ) : null
        })}</div>
      )}
    </div>
  )
}

type AllTask = Task & { ws: string; name: string; agent: string }

/** Every track's tasks in one view, grouped by track or by state, filtered by the agent working on them. */
function AllTasks({ visible, onOpen }: { visible: boolean; onOpen: (ws: string, task: string) => void }) {
  const [list, setList] = useState<AllTask[] | null>(null), [group, setGroup] = useState<"ws" | "state">("ws"), [agent, setAgent] = useState("all")
  useEffect(() => {
    if (!visible) return
    const load = () => invoke<AllTask[]>("list_track_tasks").then((l) => setList(l || []), () => setList([]))
    load(); const timer = setInterval(load, 5000)
    return () => clearInterval(timer)
  }, [visible])
  const agents = new Map<string, string>()
  for (const x of list || []) for (const w of x.work || []) if (w.id === x.agent) agents.set(w.id, w.title || base(w.id))
  const shown = (list || []).filter((x) => agent === "all" || x.agent === agent)
  const groups: [string, AllTask[]][] = group === "ws"
    ? [...new Set(shown.map((x) => x.name))].map((n) => [n, shown.filter((x) => x.name === n)])
    : TASK_GROUPS.map(([st, label]) => [t(label), shown.filter((x) => x.state === st)] as [string, AllTask[]]).filter(([, l]) => l.length)
  const items = [{ value: "all", label: t("Every agent") }, { value: "unassigned", label: t("Unassigned") }, ...[...agents].map(([value, label]) => ({ value, label }))]
  return (
    <div id="ws-all" className="flex min-h-0 flex-1 flex-col">
      <header className="flex shrink-0 items-center gap-2 border-b px-5 py-3">
        <h1 className="text-page font-semibold tracking-tight">{t("All tasks")}</h1>
        <div role="group" aria-label={t("Group by")} className="ml-auto flex gap-1">
          <Button size="xs" data-group="ws" variant={group === "ws" ? "secondary" : "ghost"} aria-pressed={group === "ws"} onClick={() => setGroup("ws")}>{t("By track")}</Button>
          <Button size="xs" data-group="state" variant={group === "state" ? "secondary" : "ghost"} aria-pressed={group === "state"} onClick={() => setGroup("state")}>{t("By state")}</Button>
        </div>
        <Select items={items} value={agent} onValueChange={(v) => setAgent(String(v ?? "all"))}>
          <SelectTrigger id="ws-all-agent" aria-label={t("Agent")} className="h-7 w-44 text-xs"><SelectValue /></SelectTrigger>
          <SelectContent>{items.map((i) => <SelectItem key={i.value} value={i.value}>{i.label}</SelectItem>)}</SelectContent>
        </Select>
      </header>
      <div className="min-h-0 flex-1 overflow-auto p-4">
        {!list ? <SkeletonRows loading /> : !shown.length ? <Empty text={t("No tasks here.")} /> : groups.map(([label, l]) => (
          <section key={label} aria-label={label} className="mb-4">
            <h2 className="mb-2 text-xs font-medium text-muted-foreground">{label} · {l.length}</h2>
            <ul className="flex flex-col gap-1.5">{l.map((x) => (
              <li key={x.ws + x.id} data-key={`${x.ws}:${x.id}`} className="ws-all-task flex items-center gap-3 rounded-md border bg-card px-3 py-2 text-sm">
                <span className="font-mono text-xs text-muted-foreground">{taskLabel(x.id)}</span>
                <span className="min-w-0 flex-1 truncate">{x.title}</span>
                <span className="truncate text-xs text-muted-foreground">{group === "ws" ? t(TASK_GROUPS.find(([st]) => st === x.state)?.[1] || x.state) : x.name}</span>
                <span className="max-w-40 truncate text-xs text-muted-foreground">{x.agent === "unassigned" ? t("Unassigned") : agents.get(x.agent)}</span>
                <Button size="xs" variant="ghost" className="ws-all-open" onClick={() => onOpen(x.ws, x.id)}>{t("Open")}</Button>
              </li>))}</ul>
          </section>
        ))}
      </div>
    </div>
  )
}

/** The track's shared folder (files the user uploads for its work), then the files its runs and chats changed,
 *  from their tool records (read in the core, which keeps each item's list until it grows). */
function FilesTab({ data }: { data: WsData }) {
  const [files, setFiles] = useState<(Artifact & { from: string })[] | null>(null), [sel, setSel] = useState("")
  const [shared, setShared] = useState<{ dir: string; files: { name: string; size: number }[] } | null>(null)
  const key = data.work.map((w) => w.id + w.status).join(), ws = data.meta.id, live = data.work.some((w) => LIVE.has(w.status))
  const loadShared = useCallback(() => invoke<{ dir: string; files: { name: string; size: number }[] }>("list_track_files", { ws }).then(setShared, () => setShared(null)), [ws])
  useEffect(() => { loadShared() }, [loadShared])
  useEffect(() => {
    let on = true
    const ask = () => invoke<{ work: string; files: Artifact[] }[]>("track_artifacts", { ws }).then((got) => got || [], () => []).then((got) => {
      const title = new Map(data.work.map((w) => [w.id, w.title || base(w.id)]))
      if (on) setFiles(got.flatMap((g) => g.files.map((a) => ({ ...a, from: title.get(g.work) || base(g.work) }))))
    })
    ask()
    const tick = live ? setInterval(ask, 5000) : undefined   // an item still running changes more files
    return () => { on = false; clearInterval(tick) }
  }, [key, ws, live])  // eslint-disable-line react-hooks/exhaustive-deps
  const upload = async () => {
    const paths = await pickFiles()
    if (!paths.length) return
    try { const names = await invoke<string[]>("upload_track_files", { ws, paths }); toast.success(tn(names.length, "Shared {n} file", "Shared {n} files")); loadShared() }
    catch (e) { toastError(e, t("Could not share the files")) }
  }
  const cur = files?.find((f) => "c:" + f.path + f.from === sel), mine = shared && sel.startsWith("s:") ? sel.slice(2) : ""
  return (
    <div className="flex min-h-0 flex-1 gap-3">
      <div className="flex w-2/5 shrink-0 flex-col gap-3 overflow-auto">
        <section aria-label={t("Shared with the track")}>
          <div className="mb-1 flex items-center gap-2">
            <h2 className="text-xs font-medium text-muted-foreground">{t("Shared with the track")}{shared?.files.length ? ` · ${shared.files.length}` : ""}</h2>
            <Button id="ws-upload" size="xs" variant="outline" className="ml-auto" onClick={upload}><Upload />{t("Upload")}</Button>
          </div>
          {!shared?.files.length ? <p className="px-2 text-xs text-muted-foreground">{t("Files you upload here are for the lead agent to pass into its work.")}</p> : (
            <ul>{shared.files.map((f) => (
              <li key={f.name}>
                <button data-name={f.name} className={cn("ws-shared flex w-full flex-col rounded-md px-2 py-1 text-left text-xs hover:bg-muted", mine === f.name && "bg-muted")}
                  aria-pressed={mine === f.name} onClick={() => setSel("s:" + f.name)}><span className="truncate font-mono">{f.name}</span></button>
              </li>))}</ul>
          )}
        </section>
        <section aria-label={t("Changed files")}>
          <h2 className="mb-1 text-xs font-medium text-muted-foreground">{t("Changed files")}</h2>
          {!files ? <SkeletonRows loading rows={3} /> : !files.length ? <p className="px-2 text-xs text-muted-foreground">{t("No files yet. Files its runs and chats change show up here.")}</p> : (
            <ul>{files.map((f) => (
              <li key={f.path + f.from}>
                <button className={cn("ws-file flex w-full flex-col rounded-md px-2 py-1 text-left text-xs hover:bg-muted", sel === "c:" + f.path + f.from && "bg-muted")}
                  aria-pressed={sel === "c:" + f.path + f.from} onClick={() => setSel("c:" + f.path + f.from)}>
                  <span className="truncate font-mono">{f.rel || f.path}</span>
                  <span className="truncate text-muted-foreground">{t(f.action)} · {f.from}</span>
                </button>
              </li>))}</ul>
          )}
        </section>
      </div>
      <div className="min-h-0 flex-1 overflow-auto rounded-md border bg-card text-xs">
        {mine && shared ? <FilePreview root={shared.dir} rel={mine} onComments={(n) => commentsToOrchestrator(data.meta, mine, n)} />
          : !cur ? <Empty text={t("Pick a file to preview it.")} /> : cur.rel && cur.action !== "deleted" ? <FilePreview root={data.meta.repo} rel={cur.rel} onComments={(n) => commentsToOrchestrator(data.meta, cur.rel!, n)} />
          : <Empty text={cur.action === "deleted" ? t("It was deleted.") : t("This file is outside the project, so it is not previewed.")} />}
      </div>
    </div>
  )
}

/** Text where Task n and L-n are links to that task or logbook. */
function Linked({ text, onLink }: { text: string; onLink: (to: string) => void }) {
  return <>{text.split(/\b(Task \d+|TASK-\d+|L\d+)\b/).map((p, i) => (i % 2
    ? <button key={i} className="ws-link font-mono text-brand underline-offset-2 hover:underline" data-to={p} onClick={() => onLink(p)}>{p}</button> : p))}</>
}

/** The logbooks, latest activity first, each with its estimate as a meter; the one picked with its about, tasks,
 *  documents (previewed here) and dated history (newest first). Task n and L-n in the text open their target. */
function LogbookTab({ data, focus, onTask }: { data: WsData; focus?: string; onTask: (id: string) => void }) {
  const [sel, setSel] = useState(focus || ""), [doc, setDoc] = useState("")
  useEffect(() => { if (focus) setSel(focus) }, [focus])
  const all: Logbook[] = (data.logbooks ?? (data.logbook.length ? [{ id: "general", title: "General", kind: "general", state: "open", history: data.logbook }] : []))
    .map((l) => ({ ...l, updated: l.updated ?? l.history[l.history.length - 1]?.at ?? 0 })).sort((a, b) => (b.updated || 0) - (a.updated || 0))
  if (!all.length) return <Empty text={t("Nothing recorded yet. Decisions and notes of the lead agent show up here.")} />
  const cur = all.find((l) => l.id === sel) || all[0]
  const title = (l: Logbook) => (l.id === "general" ? t("General") : l.title)
  const go = (to: string) => { if (/^task/i.test(to)) onTask("t" + to.slice(5)); else if (all.some((l) => l.id === to)) { setSel(to); setDoc("") } }
  return (
    <div className="flex min-h-0 flex-1 gap-3">
      <ul aria-label={t("Logs")} className="flex w-2/5 shrink-0 flex-col gap-1 overflow-auto">
        {all.map((l) => (
          <li key={l.id}>
            <button data-id={l.id} aria-pressed={cur.id === l.id} onClick={() => { setSel(l.id); setDoc("") }}
              className={cn("ws-logbook flex w-full flex-col gap-1 rounded-md border bg-card px-3 py-2 text-left hover:bg-muted", cur.id === l.id && "border-ring bg-muted")}>
              <span className="flex min-w-0 items-center gap-2 text-sm">{l.id !== "general" && <span className="font-mono text-xs text-muted-foreground">{l.id}</span>}<span className="truncate">{title(l)}</span>
                {l.kind === "goal" && <span className="ml-auto shrink-0 rounded border px-1 text-meta text-muted-foreground">{t("Goal")}</span>}</span>
              <span className="flex items-center gap-2 text-xs text-muted-foreground">
                {l.id === "general" ? tn(l.history.length, "{n} note", "{n} notes") : <>
                  <span className="shrink-0">{t(LOGBOOK_STATE[l.state] || l.state)}</span>
                  <span role="meter" aria-label={t("Estimate")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={l.estimate ?? 0}
                    className="ws-logbook-meter h-1.5 flex-1 overflow-hidden rounded-full bg-muted-foreground/20"><span className="block h-full bg-brand" style={{ width: `${l.estimate ?? 0}%` }} /></span>
                  <span className="shrink-0 tabular-nums">{l.estimate ?? 0}%</span></>}
                {!!l.updated && <span className="ml-auto shrink-0">{clock(l.updated)}</span>}
              </span>
            </button>
          </li>
        ))}
      </ul>
      <section aria-label={title(cur)} className="ws-logbook-detail min-h-0 flex-1 overflow-auto rounded-md border bg-card p-3">
        <h2 className="text-title font-medium">{title(cur)}</h2>
        {cur.about && <p className="mt-1 text-xs whitespace-pre-wrap text-muted-foreground"><Linked text={cur.about} onLink={go} /></p>}
        {cur.kind === "goal" && (
          <dl className="ws-goal mt-2 grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs">
            {([["Outcome", cur.outcome], ["Plan", cur.plan], ["Validation", cur.validation]] as const).map(([k, v]) => (
              <div key={k} className="contents"><dt className="text-muted-foreground">{t(k)}</dt><dd className="whitespace-pre-wrap">{v || t("Not agreed yet")}</dd></div>))}
            <dt className="text-muted-foreground">{t("Evidence")}</dt>
            <dd className="flex flex-wrap gap-1">{cur.evidence?.length ? cur.evidence.map((e) => {
              const w = data.work.find((x) => x.id === e)
              return <span key={e} data-id={e} className="ws-evidence flex items-center gap-1 rounded border px-1.5">{w ? w.title || base(w.id) : base(e)}{w && <StatusBadge status={w.status} />}</span>
            }) : t("None yet")}</dd>
          </dl>
        )}
        {!!cur.tasks?.length && <p className="mt-2 flex flex-wrap gap-1">{cur.tasks.map((x) => <Linked key={x} text={taskLabel(x)} onLink={go} />)}</p>}
        {!!cur.docs?.length && (
          <p className="mt-2 flex flex-wrap gap-1">{cur.docs.map((p) => (
            <button key={p} data-path={p} aria-pressed={doc === p} onClick={() => setDoc(doc === p ? "" : p)}
              className={cn("ws-doc flex items-center gap-1 rounded border px-1.5 font-mono text-xs hover:bg-muted", doc === p && "bg-muted")}><FileText className="size-3" />{p}</button>))}</p>
        )}
        {doc && <div className="mt-2 max-h-[32rem] overflow-auto rounded-md border text-xs"><FilePreview root={data.meta.repo} rel={doc} onComments={(n) => commentsToOrchestrator(data.meta, doc, n)} /></div>}
        <ol className="mt-3 flex flex-col gap-2">{[...cur.history].reverse().map((n, i) => (
          <li key={i} className="ws-logbook-entry ws-note rounded-md border px-3 py-2 text-sm">
            <p className="mb-1 text-xs text-muted-foreground">{clock(n.at)}{n.state ? ` · ${t(LOGBOOK_STATE[n.state] || n.state)}` : ""}{n.estimate != null ? ` · ${n.estimate}%` : ""}</p>
            <p className="whitespace-pre-wrap"><Linked text={n.text} onLink={go} /></p>
          </li>))}</ol>
      </section>
    </div>
  )
}

/** Work the orchestrator asked to start, waiting for the user: the full brief or prompt, Approve and Decline. */
function PendingRequests({ list, settings, projects, onDone }: { list: Request[]; settings: Settings; projects: Project[]; onDone: () => void }) {
  const [busy, setBusy] = useState("")
  if (!list.length) return null
  const act = async (r: Request, approve: boolean) => { setBusy(r.id); await decide(r, approve, settings, projects); setBusy(""); onDone() }
  return (
    <section id="ws-pending" aria-label={t("Waiting for your approval")} className="flex max-h-72 shrink-0 flex-col gap-2 overflow-auto border-b bg-muted/40 px-5 py-3">
      {list.map((r) => (
        <article key={r.id} className="ws-request rounded-md border bg-card p-3" data-id={r.id} data-tool={r.tool}>
          <p className="text-xs font-medium">{r.tool === "start_run" ? t("The lead agent asks to start a run") : t("The lead agent asks to start a chat")}{r.title ? `: ${r.title}` : ""}{r.task ? ` · ${taskLabel(r.task)}` : ""}</p>
          <p className="ws-request-text mt-2 max-h-40 overflow-auto rounded bg-muted px-2 py-1.5 font-mono text-xs whitespace-pre-wrap">{r.text}</p>
          <p className="mt-2 text-xs text-muted-foreground">{r.tool === "start_run"
            ? (r.approvePlan ? t("Its plan will still wait for your approval before anything is built.") : t("Plan approval is off for this track: it builds without asking."))
            : r.review ? t("A fresh reviewer that reads only; its verdict goes into the goal.")
            : ({ codex: t("The chat may edit files and run commands in its sandbox; it asks before anything more."), grok: t("The chat may edit files, but runs no commands.") } as Record<string, string>)[
              (projects.find((p) => p.repo === r.repo)?.defaults as Partial<Settings> | undefined)?.engine || settings.engine || ""] || t("The chat may edit files; it asks before most commands.")}</p>
          <div className="mt-2 flex gap-2">
            <Button size="xs" className="ws-approve-request" disabled={!!busy} onClick={() => act(r, true)}><Check />{t("Approve")}</Button>
            <Button size="xs" variant="outline" className="ws-decline-request" disabled={!!busy} onClick={() => act(r, false)}><X />{t("Decline")}</Button>
          </div>
        </article>
      ))}
    </section>
  )
}

function SettingsTab({ data, projects, onChange, onDeleted }: { data: WsData; projects: Project[]; onChange: () => void; onDeleted: () => void }) {
  const m = data.meta
  const [par, setPar] = useState(String(m.max_parallel)), [day, setDay] = useState(String(m.max_per_day)), [askDelete, deleteDialog] = useConfirm("ws-delete-confirm")
  const [fixes, setFixes] = useState(m.autofix_daily == null ? "" : String(m.autofix_daily))
  const [budget, setBudget] = useState(String(m.budget_usd ?? 0)), [compactAt, setCompactAt] = useState(String(m.compact_at ?? 300000))
  const asks = mergeDefault(m.repo, projects)   // until the track picks its own
  const [models, setModels] = useState(() => Object.fromEntries((["plan_model", "build_model", "review_model"] as const).map((k) => [k, m[k] || ""])))
  const [wakeDay, setWakeDay] = useState(String(m.wake_per_day ?? 12)), [quiet, setQuiet] = useState(String(m.wake_quiet_min ?? 5)), [checkin, setCheckin] = useState(String(m.checkin_hours ?? 0))
  const [name, setName] = useState(m.name), [goal, setGoal] = useState(m.goal), last = useRef({ name: m.name, goal: m.goal })
  // a changed name or goal is saved when the field loses focus; an empty one goes back to the last one saved
  const keep = (k: "name" | "goal", v: string, reset: (v: string) => void) => {
    if (!v.trim()) reset(last.current[k])
    else if (v.trim() !== last.current[k]) { last.current[k] = v.trim(); save({ [k]: v.trim() }) }
  }
  const save = async (patch: Record<string, unknown>) => {
    try { await invoke("update_track", { id: m.id, patch }); onChange() } catch (e) { toastError(e, t("Could not save it")) }
  }
  return (
    <div className="flex max-w-lg flex-col gap-5 p-1">
      {!!m.from_defaults?.length && <p id="ws-from-defaults" className="text-xs text-muted-foreground">{t("Started with the defaults of Settings › Tracks for: {keys}", { keys: m.from_defaults.join(", ").replaceAll("_", " ") })}</p>}
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="ws-rename">{t("Name")}</Label>
        <Input id="ws-rename" value={name} maxLength={80} onChange={(e) => setName(e.target.value)} onBlur={() => keep("name", name, setName)} />
      </div>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="ws-goal-edit">{t("Goal")}</Label>
        <Textarea id="ws-goal-edit" value={goal} className="min-h-24" onChange={(e) => setGoal(e.target.value)} onBlur={() => keep("goal", goal, setGoal)} />
        <p className="text-xs text-muted-foreground">{t("The lead agent reads the new goal from its next turn on.")}</p>
      </div>
      <div className="flex items-start justify-between gap-4">
        <div><Label htmlFor="ws-approve">{t("Ask before building")}</Label>
          <p className="mt-1 text-xs text-muted-foreground">{t("Each run it starts stops at its plan and waits in the Inbox for your approval.")}</p></div>
        <Switch id="ws-approve" checked={m.approve_plan !== false} onCheckedChange={(v) => save({ approve_plan: v })} />
      </div>
      {m.approve_plan === false && (
        <p id="ws-approve-warning" role="alert" className="flex gap-2 rounded-md border border-destructive/40 bg-destructive/5 p-2 text-xs">
          <TriangleAlert className="size-4 shrink-0 text-destructive" />{t("Runs it starts build, check and merge without you seeing their plan first.")}</p>
      )}
      <div className="flex flex-col items-start gap-1.5">
        <div><Label htmlFor="ws-merge-ask">{t("Ask before a merge")}</Label>
          <p id="ws-merge-ask-why" className="mt-1 text-xs text-muted-foreground">{t(MERGE_ASK_WHY[m.merge_approval || asks])} {t("Its automations follow this, unless their own setting is stricter.")}</p></div>
        <Select items={mergeChoices(asks).map(([value, label]) => ({ value, label }))} value={m.merge_approval || ""} onValueChange={(v) => save({ merge_approval: String(v ?? "") })}>
          <SelectTrigger id="ws-merge-ask" size="sm" className="w-72" aria-describedby="ws-merge-ask-why"><SelectValue /></SelectTrigger>
          <SelectContent>{mergeChoices(asks).map(([v, l]) => <SelectItem key={v} value={v}>{l}</SelectItem>)}</SelectContent>
        </Select>
      </div>
      <div className="flex items-start justify-between gap-4">
        <div><Label htmlFor="ws-auto-start">{t("Start work without asking")}</Label>
          <p className="mt-1 text-xs text-muted-foreground">{t("Off: each run or chat the lead agent wants to start waits here for your approval, with its brief or prompt.")}</p></div>
        <Switch id="ws-auto-start" checked={m.auto_start === true} onCheckedChange={(v) => save({ auto_start: v })} />
      </div>
      {m.auto_start === true && (
        <p id="ws-auto-start-warning" role="alert" className="flex gap-2 rounded-md border border-destructive/40 bg-destructive/5 p-2 text-xs">
          <TriangleAlert className="size-4 shrink-0 text-destructive" />{t("The lead agent starts runs and chats without showing you the brief or prompt. Text it read in issues, logs or files can shape what it starts.")}</p>
      )}
      <div className="grid grid-cols-2 gap-4">
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="ws-parallel">{t("At once (1–8)")}</Label>
          <Input id="ws-parallel" type="number" min={1} max={8} value={par} onChange={(e) => setPar(e.target.value)} onBlur={() => save({ max_parallel: Number(par) })} />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="ws-day">{t("A day (1–50)")}</Label>
          <Input id="ws-day" type="number" min={1} max={50} value={day} onChange={(e) => setDay(e.target.value)} onBlur={() => save({ max_per_day: Number(day) })} />
        </div>
      </div>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="ws-autofix-daily">{t("Auto-fix chats a day for its pull requests (0–20)")}</Label>
        <Input id="ws-autofix-daily" type="number" min={0} max={20} value={fixes} placeholder={t("As in Settings → Diffs")} className="w-64" onChange={(e) => setFixes(e.target.value)}
          onBlur={() => save({ autofix_daily: fixes.trim() === "" ? null : Number(fixes) })} />
        <p className="text-xs text-muted-foreground">{t("For the pull requests its runs open. A pull request's own auto-fix settings still come first.")}</p>
      </div>
      <p className="text-xs text-muted-foreground">{t("Runs and chats it started that still work count toward “at once”: a run that runs, pauses or waits for approval, a chat whose turn runs. Its chats may at most edit files: Claude Code asks before most commands, Codex works in its sandbox and asks before anything more, Grok Build runs no commands. The lead agent reads and starts work through its tools; anything else it wants to do asks you first.")}</p>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="ws-budget">{t("Budget in USD (0 = none)")}</Label>
        <Input id="ws-budget" type="number" min={0} step={1} value={budget} className="max-w-40" onChange={(e) => setBudget(e.target.value)}
          onBlur={() => { const n = Number(budget); if (Number.isFinite(n) && n >= 0 && n !== (m.budget_usd ?? 0)) save({ budget_usd: n }) }} />
        <p className="text-xs text-muted-foreground">{t("What its lead agent and the runs and chats it started cost. Once spent, it starts nothing more and is not woken.")}</p>
      </div>
      <div className="grid grid-cols-3 gap-4">
        {([["plan_model", "Plan model"], ["build_model", "Build model"], ["review_model", "Review model"]] as const).map(([k, label]) => (
          <div key={k} className="flex flex-col gap-1.5">
            <Label htmlFor={`ws-${k.replace("_", "-")}`}>{t(label)}</Label>
            <Input id={`ws-${k.replace("_", "-")}`} value={models[k]} placeholder={t("From Settings")} maxLength={100}
              onChange={(e) => setModels((x) => ({ ...x, [k]: e.target.value }))} onBlur={() => { if (models[k].trim() !== (m[k] || "")) save({ [k]: models[k].trim() }) }} />
          </div>
        ))}
        {([["plan_effort", "Plan effort"], ["build_effort", "Build effort"], ["review_effort", "Review effort"]] as const).map(([k, label]) => (
          <div key={k} className="flex flex-col gap-1.5">
            <Label htmlFor={`ws-${k.replace("_", "-")}`}>{t(label)}</Label>
            <Select items={EFFORTS.map(([value, l]) => ({ value, label: t(l) }))} value={m[k] || "default"} onValueChange={(v) => save({ [k]: v === "default" ? "" : String(v) })}>
              <SelectTrigger id={`ws-${k.replace("_", "-")}`} aria-label={t(label)} className="w-full"><SelectValue /></SelectTrigger>
              <SelectContent>{EFFORTS.map(([value, l]) => <SelectItem key={value} value={value}>{t(l)}</SelectItem>)}</SelectContent>
            </Select>
          </div>
        ))}
      </div>
      <p className="-mt-3 text-xs text-muted-foreground">{t("The runs and chats it starts use these; an empty one comes from the project's defaults and Settings. The lead agent's own model is set in its chat.")}</p>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="ws-compact-at">{t("Compact the lead agent past (tokens, 0 = never)")}</Label>
        <Input id="ws-compact-at" type="number" min={0} max={2000000} step={10000} value={compactAt} className="max-w-40" onChange={(e) => setCompactAt(e.target.value)}
          onBlur={() => { const n = Number(compactAt); if (Number.isInteger(n) && n >= 0 && n !== (m.compact_at ?? 300000)) save({ compact_at: n }) }} />
        <p className="text-xs text-muted-foreground">{t("Before a turn, a lead agent whose last turn used more context than this is compacted first, so a long-lived one keeps going.")}</p>
      </div>
      <div className="flex items-start justify-between gap-4">
        <div><Label htmlFor="ws-wake">{t("Wake the lead agent")}</Label>
          <p className="mt-1 text-xs text-muted-foreground">{t("When a run or chat it started finishes, fails or waits, the app tells the lead agent in a new turn. A turn you stopped is not followed by a wake until you write to it.")}</p></div>
        <Switch id="ws-wake" checked={m.wake !== false} onCheckedChange={(v) => save({ wake: v })} />
      </div>
      <div className="grid grid-cols-3 gap-4">
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="ws-wake-day">{t("Wakes a day (1–50)")}</Label>
          <Input id="ws-wake-day" type="number" min={1} max={50} value={wakeDay} onChange={(e) => setWakeDay(e.target.value)} onBlur={() => save({ wake_per_day: Number(wakeDay) })} />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="ws-wake-quiet">{t("Minutes between wakes")}</Label>
          <Input id="ws-wake-quiet" type="number" min={1} max={720} value={quiet} onChange={(e) => setQuiet(e.target.value)} onBlur={() => save({ wake_quiet_min: Number(quiet) })} />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="ws-checkin">{t("Check in after hours (0 = off)")}</Label>
          <Input id="ws-checkin" type="number" min={0} max={168} value={checkin} onChange={(e) => setCheckin(e.target.value)} onBlur={() => save({ checkin_hours: Number(checkin) })} />
        </div>
      </div>
      <div className="flex gap-2">
        <Button id="ws-archive" variant="outline" size="sm" onClick={() => save({ archived: !m.archived })}><Archive />{m.archived ? t("Restore") : t("Archive")}</Button>
        <Button id="ws-delete" variant="outline" size="sm" onClick={() => askDelete({ title: t("Delete {name}?", { name: m.name }),
          description: t("Practorum forgets this track: its tasks, logs and shared files. Its runs and chats stay."), confirm: t("Delete"),
          run: async () => { try { await invoke("delete_track", { id: m.id }); onDeleted() } catch (e) { toastError(e, t("Could not delete it")) } } })}><Trash2 />{t("Delete")}</Button>
        {deleteDialog}
      </div>
    </div>
  )
}

const shown = (a: Action) => String(a.args.brief || a.args.prompt || a.args.title || a.args.text || a.args.id || "")

/** Tracks: the list, and one opened: its orchestrator's thread, the agents it started, tasks, logbook, PRs and files. */
export function TracksView({ visible, open: request, onOpened, projects, settings, repo, engine, home, onOpenRun, onOpenChat, onListChanged }: {
  visible: boolean; open?: { id: string; n: number; task?: string } | null   // a track picked in the sidebar (task: open on that task)
  onOpened?: () => void   // the pick is used: the next visit to the page starts as usual
  projects: Project[]; settings: Settings; repo: string; engine: string; home: string
  onOpenRun: (space: string) => void; onOpenChat: (id: string) => void; onListChanged: () => void
}) {
  const [list, setList] = useState<Track[] | null>(null), [sel, setSel] = useState(""), [data, setData] = useState<WsData | null>(null)
  const [tab, setTab] = useState("threads"), [adding, setAdding] = useState(false), [showArchived, setShowArchived] = useState(false)
  // a logbook the user just opened with /log or /deliver: the Log tab opens on it once a read returns it
  const [allTasks, setAllTasks] = useState(false)
  const [awaited, setAwaited] = useState<{ ws: string; id: string } | null>(null), [focusLogbook, setFocusLogbook] = useState(""), [taskFocus, setTaskFocus] = useState("")
  useEffect(() => {
    const h = (e: Event) => { const d = (e as CustomEvent<{ ws: string; id: string }>).detail; if (d?.ws && d.id) setAwaited(d) }
    addEventListener("practorum:logbook-opened", h); return () => removeEventListener("practorum:logbook-opened", h)
  }, [])
  const load = useCallback(() => invoke<Track[]>("list_tracks").then((l) => setList(l || []), () => setList([])), [])
  const read = useCallback(() => { if (sel) invoke<WsData>("read_track", { id: sel }).then(setData, () => setData(null)) }, [sel])
  useEffect(() => { if (visible) load() }, [visible, load])
  useEffect(() => {
    if (!visible || !sel) return
    read(); const timer = setInterval(() => { read(); load() }, 3000)
    return () => clearInterval(timer)
  }, [visible, sel, read, load])
  useEffect(() => { if (request) { setAllTasks(false); setSel(request.id); setData(null); if (request.task) { setTaskFocus(request.task); setTab("tasks") } onOpened?.() } }, [request, onOpened])
  useEffect(() => { if (!sel && list?.length) setSel(list.find((w) => !w.archived)?.id || "") }, [list, sel])
  const shownList = useMemo(() => (list || []).filter((w) => showArchived || !w.archived), [list, showArchived])
  const d = data && data.meta.id === sel ? data : null
  useEffect(() => {
    if (awaited && d && d.meta.id === awaited.ws && d.logbooks?.some((l) => l.id === awaited.id)) { setTab("logbook"); setFocusLogbook(awaited.id); setAwaited(null) }
  }, [awaited, d])
  const live = d?.work.filter((w) => LIVE.has(w.status)) || []
  const today = d?.work.filter((w) => new Date(w.at * 1000).toDateString() === new Date().toDateString()).length || 0
  const prs = d?.work.filter((w) => w.kind === "run") || []
  const open = (w: { kind: string; id: string }) => (w.kind === "run" ? onOpenRun(w.id) : onOpenChat(w.id))

  return (
    <div id="tracks" className="flex h-full min-h-0">
      <aside className="flex w-60 shrink-0 flex-col border-r" aria-label={t("Tracks")}>
        <div className="flex h-11 shrink-0 items-center gap-2 border-b px-3">
          <span className="text-sm font-medium">{t("Tracks")}</span>
          <Button id="ws-add" size="icon-sm" variant="ghost" className="ml-auto" aria-label={t("New track")} onClick={() => setAdding(true)}><Plus /></Button>
        </div>
        <ul className="min-h-0 flex-1 overflow-auto p-1.5">
          {!list && <li><SkeletonRows loading /></li>}
          {!!list?.length && (
            <li><button id="ws-all-tasks" aria-pressed={allTasks} onClick={() => setAllTasks(true)}
              className={cn("flex w-full items-center gap-2 rounded-md px-2.5 py-2 text-left text-sm hover:bg-muted", allTasks && "bg-muted")}><ListChecks className="size-4 text-muted-foreground" />{t("All tasks")}</button></li>
          )}
          {shownList.map((w) => (
            <li key={w.id}>
              <button data-id={w.id} aria-pressed={!allTasks && w.id === sel} onClick={() => { setAllTasks(false); setSel(w.id); setData(null) }}
                className={cn("ws-row flex w-full flex-col gap-0.5 rounded-md px-2.5 py-2 text-left hover:bg-muted", !allTasks && w.id === sel && "bg-muted")}>
                <span className="truncate text-sm">{w.name}</span>
                <span className="truncate text-xs text-muted-foreground">
                  {base(w.repo)}{w.working ? " · " + t("{n} working", { n: w.working }) : ""}{w.waiting ? " · " + t("{n} waiting on you", { n: w.waiting }) : ""}{w.archived ? " · " + t("archived") : ""}
                </span>
              </button>
            </li>
          ))}
          {list && !shownList.length && <li className="p-3 text-xs text-muted-foreground">{t("None yet.")}</li>}
        </ul>
        {list?.some((w) => w.archived) && (
          <label className="flex items-center gap-2 border-t px-3 py-2 text-xs text-muted-foreground">
            <Switch id="ws-show-archived" checked={showArchived} onCheckedChange={setShowArchived} />{t("Show archived")}
          </label>
        )}
      </aside>
      <section className="flex min-h-0 min-w-0 flex-1 flex-col">
        {!sel && list && (
          <div className="flex h-full flex-col items-center justify-center gap-3 p-8 text-center">
            <span className="flex size-11 items-center justify-center rounded-xl border bg-card text-muted-foreground"><Waypoints className="size-5" /></span>
            <div><p className="text-sm font-medium">{t("Start a track")}</p>
              <p className="mt-1 max-w-sm text-sm text-muted-foreground">{t("Give a lead agent a goal. It plans the work, starts runs and chats for it, and keeps tasks and decisions where you can see them.")}</p></div>
            <Button size="sm" onClick={() => setAdding(true)}><Plus />{t("New track")}</Button>
          </div>
        )}
        {allTasks && <AllTasks visible={visible} onOpen={(ws, task) => { setAllTasks(false); if (ws !== sel) { setSel(ws); setData(null) } setTaskFocus(task); setTab("tasks") }} />}
        {d && !allTasks && (
          <>
            <header className="flex shrink-0 flex-col gap-1 border-b px-5 py-3">
              <div className="flex items-center gap-2">
                <h1 id="ws-title" className="truncate text-page font-semibold tracking-tight">{d.meta.name}</h1>
                <span className="text-xs text-muted-foreground">{base(d.meta.repo)}</span>
                <span className="ml-auto flex items-center gap-3 text-xs text-muted-foreground">
                  <span id="ws-live">{t("{n} of {total} working", { n: live.length, total: d.meta.max_parallel })}</span>
                  <span>{t("{n} of {total} today", { n: today, total: d.meta.max_per_day })}</span>
                  <span>{d.meta.auto_start ? t("Starts without asking") : t("Starts wait for you")}</span>
                  <span>{d.meta.approve_plan !== false ? t("Plans wait for you") : t("Builds without asking")}</span>
                </span>
              </div>
              <p className="line-clamp-2 text-xs text-muted-foreground">{d.meta.goal}</p>
              {!!d.meta.budget_usd && (d.spent ?? 0) >= d.meta.budget_usd * 0.8 && ((d.spent ?? 0) >= d.meta.budget_usd
                ? <p id="ws-budget-over" role="alert" className="flex gap-2 rounded-md border border-destructive/40 bg-destructive/5 p-2 text-xs"><TriangleAlert className="size-4 shrink-0 text-destructive" />
                    {t("Its budget of ${cap} is spent (${spent}): it starts nothing more and is not woken. Raise the budget in its settings to go on.", { cap: d.meta.budget_usd.toFixed(2), spent: (d.spent ?? 0).toFixed(2) })}</p>
                : <p id="ws-budget-near" className="flex gap-2 rounded-md border bg-muted/40 p-2 text-xs"><TriangleAlert className="size-4 shrink-0 text-muted-foreground" />
                    {t("${spent} of its ${cap} budget is spent.", { cap: d.meta.budget_usd.toFixed(2), spent: (d.spent ?? 0).toFixed(2) })}</p>)}
              {!!d.messages?.length && (
                <p id="ws-said" className="flex gap-2 text-xs"><Megaphone className="size-3.5 shrink-0 text-muted-foreground" aria-label={t("The lead agent said")} />
                  <span className="line-clamp-2 whitespace-pre-wrap">{d.messages[d.messages.length - 1].text}</span>
                  <span className="ml-auto shrink-0 text-muted-foreground">{clock(d.messages[d.messages.length - 1].at)}</span></p>
              )}
            </header>
            <PendingRequests list={d.pending || []} settings={settings} projects={projects} onDone={() => { read(); load() }} />
            <Tabs value={tab} onValueChange={(v) => setTab(String(v))} className="min-h-0 flex-1 gap-0">
              <TabsList variant="line" className="shrink-0 px-4 pt-1">
                <TabsTrigger value="threads" data-tab="ws-threads"><MessagesSquare />{t("Thread")}</TabsTrigger>
                <TabsTrigger value="agents" data-tab="ws-agents"><Bot />{t("Agents")}{d.work.length + (d.queued?.length || 0) ? ` · ${d.work.length + (d.queued?.length || 0)}` : ""}</TabsTrigger>
                <TabsTrigger value="tasks" data-tab="ws-tasks"><ListChecks />{t("Tasks")}{d.tasks.length ? ` · ${d.tasks.length}` : ""}</TabsTrigger>
                <TabsTrigger value="logbook" data-tab="ws-logbook"><NotebookPen />{t("Log")}</TabsTrigger>
                <TabsTrigger value="insights" data-tab="ws-insights"><BarChart3 />{t("Insights")}</TabsTrigger>
                <TabsTrigger value="experiments" data-tab="ws-experiments"><FlaskConical />{t("Experiments")}{d.experiments?.length ? ` · ${d.experiments.length}` : ""}</TabsTrigger>
                <TabsTrigger value="prs" data-tab="ws-prs"><GitPullRequest />PRs</TabsTrigger>
                <TabsTrigger value="files" data-tab="ws-files"><FileStack />{t("Files")}</TabsTrigger>
                <TabsTrigger value="activity" data-tab="ws-activity"><ScrollText />{t("Activity")}</TabsTrigger>
                <TabsTrigger value="settings" data-tab="ws-settings"><Settings2 />{t("Settings")}</TabsTrigger>
              </TabsList>
              <TabsContent value="threads" className="flex min-h-0 flex-1 flex-col">
                <TaskTarget.Provider value={{ has: (id) => d.tasks.some((x) => x.id === id), open: (id) => { setTaskFocus(id); setTab("tasks") } }}>
                  <ChatView key={d.meta.chat} id={d.meta.chat} visible={visible && tab === "threads"} title={t("{name} · lead agent", { name: d.meta.name })} home={home}
                    active={false} tiled onListChanged={onListChanged} onDeleted={() => toast.error(t("The lead agent's chat was deleted; this track has no thread now"))} />
                </TaskTarget.Provider>
              </TabsContent>
              <TabsContent value="agents" className="min-h-0 flex-1 overflow-auto p-4">
                {!!d.queued?.length && (
                  <section aria-label={t("Queued")} className="mb-4">
                    <h2 className="mb-2 text-xs font-medium text-muted-foreground">{t("Queued")} · {d.queued.length}</h2>
                    <p className="mb-2 text-xs text-muted-foreground">{t("They start, oldest first, when fewer than {n} are working.", { n: d.meta.max_parallel })}</p>
                    <ul className="flex flex-col gap-1.5">{d.queued.map((r) => (
                      <li key={r.id} className="ws-queued flex items-center gap-3 rounded-md border border-dashed bg-card px-3 py-2" data-id={r.id}>
                        {r.tool === "start_run" ? <Workflow className="size-4 shrink-0 text-muted-foreground" aria-label={t("Run")} /> : <MessagesSquare className="size-4 shrink-0 text-muted-foreground" aria-label={t("Chat")} />}
                        <p className="min-w-0 flex-1 truncate text-sm">{r.title || r.text}</p>
                        {r.task && <span className="font-mono text-xs text-muted-foreground">{taskLabel(r.task)}</span>}
                        <span className="text-xs text-muted-foreground">{t("Queued")}</span>
                      </li>))}</ul>
                  </section>
                )}
                <AgentsTab data={d} onOpen={open} onChanged={() => { read(); load() }} />
              </TabsContent>
              <TabsContent value="tasks" className="flex min-h-0 flex-1 flex-col p-4">
                <TasksTab tasks={d.tasks} onOpen={open} focus={taskFocus} ws={d.meta.id}
                  onComments={(task, n) => commentsToOrchestrator(d.meta, t("the plan of {task}", { task: taskLabel(task.id) }), n)} />
              </TabsContent>
              <TabsContent value="logbook" className="flex min-h-0 flex-1 flex-col p-4"><LogbookTab key={d.meta.id} data={d} focus={focusLogbook} onTask={(id) => { setTaskFocus(id); setTab("tasks") }} /></TabsContent>
              <TabsContent value="insights" className="min-h-0 flex-1 overflow-auto p-4"><InsightsTab insights={d.insights} tasks={d.tasks} /></TabsContent>
              <TabsContent value="experiments" className="min-h-0 flex-1 overflow-auto p-4"><ExperimentsTab list={d.experiments || []} /></TabsContent>
              <TabsContent value="prs" className="min-h-0 flex-1 overflow-auto p-4">
                {!prs.length ? <Empty text={t("No runs yet. Pull requests of its runs show up here.")} /> : (
                  <ul className="flex flex-col gap-1.5">{[...prs].reverse().map((w) => (
                    <li key={w.id} className="ws-pr flex items-center gap-3 rounded-md border bg-card px-3 py-2">
                      <GitPullRequest className="size-4 shrink-0 text-muted-foreground" />
                      <div className="min-w-0 flex-1"><p className="truncate text-sm">{w.title || base(w.id)}</p>
                        <p className="truncate text-xs text-muted-foreground">{w.pr || (w.status === "done" ? t("Finished, no pull request yet: open the run to push it") : t("No pull request yet"))}</p></div>
                      <StatusBadge status={w.status} />
                      {w.pr ? <Button size="xs" variant="ghost" onClick={() => openUrl(w.pr!)}><ExternalLink />{t("Open PR")}</Button>
                        : <Button size="xs" variant="ghost" onClick={() => open(w)}>{t("Open run")}</Button>}
                    </li>))}</ul>
                )}
              </TabsContent>
              <TabsContent value="files" className="flex min-h-0 flex-1 flex-col p-4">{tab === "files" && <FilesTab data={d} />}</TabsContent>
              <TabsContent value="activity" className="min-h-0 flex-1 overflow-auto p-4">
                {!d.actions.length ? <Empty text={t("No tool calls yet. Every call of the lead agent's tools is listed here.")} /> : (
                  <ol className="flex flex-col gap-1.5">{[...d.actions].reverse().map((a, i) => (
                    <li key={i} className="ws-action rounded-md border bg-card px-3 py-2 text-xs" data-ok={a.ok}>
                      <p className="flex items-center gap-2"><span className="font-mono text-foreground">{a.tool}</span>
                        <span className={a.ok ? "text-muted-foreground" : "text-destructive"}>{a.ok ? t("done") : t("refused")}</span>
                        <span className="ml-auto text-muted-foreground">{clock(a.at)}</span></p>
                      {shown(a) && <p className="mt-1 line-clamp-3 whitespace-pre-wrap">{shown(a)}</p>}
                      <p className="mt-1 line-clamp-3 whitespace-pre-wrap text-muted-foreground">{a.result}</p>
                    </li>))}</ol>
                )}
              </TabsContent>
              <TabsContent value="settings" className="min-h-0 flex-1 overflow-auto p-4">
                <SettingsTab key={d.meta.id} data={d} projects={projects} onChange={() => { read(); load() }} onDeleted={() => { setSel(""); setData(null); load() }} />
              </TabsContent>
            </Tabs>
          </>
        )}
      </section>
      <NewTrack open={adding} onOpenChange={setAdding} projects={projects} repo={repo} engine={engine}
        onCreated={(w) => { setSel(w.id); setData(null); setTab("threads"); load(); onListChanged(); toast.success(t("Track started: send the lead agent a message to begin")) }} />
    </div>
  )
}
