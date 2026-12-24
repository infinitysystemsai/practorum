import { QaVideo, type QaVideoData } from "@/components/qa-video"
import { SegPill } from "@/components/ui/seg-pill"
import { AutomationFiles } from "@/components/automation-files"
import { ManagedNote } from "@/components/managed-note"
import { TeamNote } from "@/components/team-note"
import { Fragment, lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react"
import { AppWindow, ArrowDown, ArrowUp, AtSign, Cloud, Hammer, ChevronRight, Maximize2, CalendarClock, Repeat, Square, CopyPlus, Eye, GitCommitHorizontal, GitPullRequest, HeartPulse, History, KeyRound, LayoutTemplate, Link2, MessageSquareText, MoreHorizontal, Pause, Pencil, Play, Plus, Timer, Trash2, Wand2, Webhook, Workflow } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Sheet, SheetContent, SheetDescription, SheetFooter, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Switch } from "@/components/ui/switch"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Textarea } from "@/components/ui/textarea"
import { Logo } from "@/components/logos"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { CloudDetail, CloudFields, CloudSetup, CopyRow, sourceName } from "@/components/cloud-trigger"
import { CiDialog, DashboardFrame, DescribeDialog, HealthDialog, ImproveDialog, type AgentDraft } from "@/components/automation-dialogs"
import { EffortSelect, ModelSelect } from "@/components/engine-select"
import { age, base, duration, repoOf } from "@/lib/format"
import { MERGE_ASK_WHY, mergeChoice, mergeChoices, mergeDefault } from "@/lib/settings"
import { ENGINES, engineName } from "@/lib/engines"
import { agentAllowed } from "@/lib/managed"
import { didAct } from "@/lib/academy"
import { invoke, type Automation, type AutomationEvent, type CloudSource, type CloudStatus, type DeskApp, type DeskChange, type DeskNobody, type Project, type SkippedAct } from "@/lib/tauri"
import { locale, t, tn } from "@/lib/i18n"
import { QaStepList } from "./pr-panels"
import { cn } from "@/lib/utils"
// one list for the engine's tests and this picker
import TEMPLATES from "../../../../practorum/automation_templates.json"
import { PageHeader } from "@/components/page-header"
import { SkeletonRows } from "@/components/ui/skeleton"
import { toastError, errorText, rawError } from "@/lib/errors"
import { Apps, NobodyChoice, nobodyText } from "./computer-settings"
import { ComputerBar } from "@/components/computer-use"
import { DeskCard } from "@/components/desk-view"
import { SkippedActs } from "@/components/skipped-acts"
import { readDesk, useDesk, useDeskRules } from "@/lib/desk"

type Template = { id: string; name: string; kind: string; summary: string; brief: string; memory?: string
                  schedule?: Automation["schedule"]; trigger?: { event?: string; label?: string; body?: boolean; on?: string } }

const KINDS = [
  { value: "cron", label: "On a schedule", icon: CalendarClock },
  { value: "watch", label: "On repo change", icon: Eye },
  { value: "git-hook", label: "On commit", icon: GitCommitHorizontal },
  { value: "after", label: "After another automation", icon: Link2 },
  { value: "webhook", label: "On a web request", icon: Webhook },
  { value: "github", label: "On GitHub activity", icon: GitPullRequest },
  { value: "slack", label: "On a Slack mention or reaction", icon: AtSign },
  { value: "cloud", label: "On a cloud event", icon: Cloud },   // paid: offered only with the entitlement
]
// what an automation does: a run that builds and checks, or a task in the user's apps (practorum/app_task.py)
const DOES = [{ value: "", label: "Build and check", icon: Hammer }, { value: "app-task", label: "Do a task in apps", icon: AppWindow }]
const OUTSIDE = ["webhook", "github", "slack", "cloud"]   // triggers whose outside text reaches the brief: never for a task in apps
/** One line of an app task's log, in words. */
const ACT: Record<string, string> = { act: "Did: {text}", skipped: "Skipped: {text}", refused: "Refused: {text}" }
const ON = [{ value: "any", label: "When its run finishes" }, { value: "done", label: "Only when it succeeds" }, { value: "failed", label: "Only when it fails" }]
// what `gh` can list (practorum/automations.py github_events); text in an event reaches the run as untrusted input
const EVENTS = [{ value: "issue", label: "A new issue" }, { value: "issue-labeled", label: "An issue gets a label" },
  { value: "issue-comment", label: "A new comment on an issue or PR" }, { value: "issue-closed", label: "An issue is closed" },
  { value: "pr", label: "A pull request is opened" }, { value: "pr-review-requested", label: "Your review is requested" },
  { value: "pr-review", label: "A review is submitted" }, { value: "pr-review-comment", label: "A review comment on code" },
  { value: "pr-merged", label: "A pull request is merged" }, { value: "ci-failed", label: "CI fails" },
  { value: "release", label: "A release is published" }, { value: "discussion", label: "A new discussion" },
  { value: "push", label: "New commits on a branch" }]
const LABELED = ["issue", "issue-labeled"], BRANCHED = ["ci-failed", "push"]
const OPS = [{ value: "equals", label: "equals" }, { value: "contains", label: "contains" }, { value: "matches", label: "matches" }]
const DAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
const WEEKDAYS = DAYS.slice(0, 5)
const REPEAT = [{ value: "time", label: "At a time of day" }, { value: "every", label: "Every few minutes or hours" },
                { value: "custom", label: "Plain words or cron" }]
const UNITS = [{ value: "min", label: "minutes" }, { value: "h", label: "hours" }]
const cap = (d: string) => d[0].toUpperCase() + d.slice(1)
/** A select's options with their labels through t() (at render). */
const tl = <T extends { label: string }>(xs: T[]) => xs.map((x) => ({ ...x, label: t(x.label) }))
const STATES = [{ value: "all", label: "All" }, { value: "active", label: "Active" }, { value: "paused", label: "Paused" },
  { value: "degraded", label: "Failing" }, { value: "running", label: "Running" }]
/** Whether an automation is in a state of the list's filter. */
const inState = (a: Automation, s: string) => s === "all" || (s === "active" ? !a.paused : s === "paused" ? !!a.paused : s === "degraded" ? !!a.health : !!a.running)
const kindOf = (k: string) => KINDS.find((x) => x.value === k)

const fmtAt = (iso: string) => new Date(iso).toLocaleString(locale(), { weekday: "short", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })

function when(a: Automation) {
  if (a.kind === "after") {
    const name = a.after || "?"
    return a.on === "done" ? t("After {name} succeeds", { name }) : a.on === "failed" ? t("After {name} fails", { name }) : t("After {name}", { name })
  }
  if (a.kind === "github") {
    const ev = EVENTS.find((e) => e.value === a.event)?.label
    return `${ev ? t(ev) : "GitHub"}${a.label ? " " + t("labeled {label}", { label: a.label }) : ""}`
      + `${BRANCHED.includes(a.event || "") ? " " + t("on {branch}", { branch: a.branch || t("the default branch") }) : ""} · ${t("checked every {n} min", { n: a.schedule?.every ?? 10 })}`
  }
  if (a.kind === "slack") return `${a.emoji ? t("Your :{emoji}: reaction in {channels}", { emoji: a.emoji, channels: (a.channels || []).join(", ") }) : t("A mention of you in {channels}", { channels: (a.channels || []).join(", ") })} · ${t("checked every {n} min", { n: a.schedule?.every ?? 10 })}`
  if (a.kind === "cloud") return t("An event from {service}", { service: sourceName(a.source) })
  if (a.kind !== "cron") { const k = kindOf(a.kind); return k ? t(k.label) : a.kind }
  const s = a.schedule ?? {}   // an entry from before schedules means daily at 09:00
  if (s.text) return cap(s.text)
  if (s.cron) return t("Cron {expr}", { expr: s.cron })
  if (s.every) return s.every % 60 === 0 ? t("Every {n} h", { n: s.every / 60 }) : t("Every {n} min", { n: s.every })
  const days = s.days ?? DAYS
  const on = days.length === 7 ? t("Daily") : days.join() === WEEKDAYS.join() ? t("Weekdays") : days.map((d) => t(cap(d))).join(", ")
  return t("{days} at {time}", { days: on, time: s.at ?? "09:00" })
}

/** When it runs next, as far as the app can tell. */
function nextRun(a: Automation, now = new Date()) {
  if (a.paused) return t("Paused")
  const s = a.schedule ?? {}
  if (a.kind === "github" || a.kind === "slack") return t("Within {n} min of new activity", { n: s.every ?? 10 })
  if (a.kind !== "cron") return { watch: t("On the next change"), "git-hook": t("On the next commit"), after: t("When {name} finishes", { name: String(a.after) }), webhook: t("On the next request"), cloud: t("On the next event") }[a.kind] ?? "—"
  if (a.next?.length) return a.next.map(fmtAt).join(" · ")
  if (s.every) return s.every % 60 === 0 ? t("Within {n} h", { n: s.every / 60 }) : t("Within {n} min", { n: s.every })
  if (s.cron) return "—"
  const [h, m] = (s.at ?? "09:00").split(":").map(Number), days = s.days ?? DAYS
  for (let i = 0; i <= 7; i++) {
    const d = new Date(now); d.setDate(d.getDate() + i); d.setHours(h, m, 0, 0)
    if (d > now && days.includes(DAYS[(d.getDay() + 6) % 7])) return d.toLocaleString(locale(), { weekday: "short", hour: "2-digit", minute: "2-digit" })
  }
  return "—"
}

/** What a webhook's or a cloud trigger's filter and cap let through. */
const limits = (a: Automation) => (a.filter ? t("Runs only when {path} {op} “{value}”.", { path: a.filter.path, op: t(a.filter.op), value: a.filter.value }) + " " : "")
  + t("At most {n} runs an hour.", { n: a.per_hour ?? 10 })

const RESULT = { did_work: "did work", no_op: "nothing to do", failed: "reported a failure" }

function outcome(e: AutomationEvent): [string, "secondary" | "destructive" | "outline", string] {
  const via = e.via ? ` · ${e.via}` : "", result = e.result ? ` · ${RESULT[e.result] ? t(RESULT[e.result]) : e.result}` : ""
  if (e.outcome === "ran") {
    if (e.status === "awaiting") return ["waiting", "outline", t("Plan waits for approval") + via]
    const bad = e.status !== "done" || e.result === "failed"
    return [bad ? "failed" : e.result === "no_op" ? "no-op" : "done", bad ? "destructive" : "secondary", base(e.space || "") + result + via]
  }
  if (e.outcome === "skipped") return ["skipped", "outline", (e.why || "") + via]
  if (e.outcome === "resumed") return ["resumed", "outline", t("Resumed: earlier failures no longer count")]
  return ["error", "destructive", e.error || ""]
}

/** After a Stop that ended app tasks: a toast that offers to pause them, so that their trigger does not start them again. */
export function offerPause(names: string[], home: string, after?: () => void) {
  toast(t("Stopped: {names}", { names: names.join(", ") }), { action: { label: t("Pause automation"), onClick: () => {
    Promise.all(names.map((name) => invoke("set_automation_paused", { name, paused: true, homeOverride: home })))
      .then(() => { toast.success(t("Paused")); after?.() }, (e) => toastError(e, t("Could not pause it")))
  } } })
}

/** What an app task's job does now: the chat's bar with a Stop for this job, and the card of a question it waits on. */
function TaskLive({ name, home, onPaused }: { name: string; home: string; onPaused: () => void }) {
  const all = useDesk(), rows = useMemo(() => all.filter((r) => r.job && r.of?.kind === "task" && r.of.title === name), [all, name])
  if (!rows.length) return null
  const q = rows.find((r) => r.question)
  const stop = () => Promise.all(rows.map((r) => invoke("desk_stop_job", { job: r.job })))
    .then(() => offerPause([name], home, onPaused), (e) => toastError(e, t("Could not stop it"))).finally(readDesk)
  return (
    <div id="auto-task-live" className="flex flex-col gap-2 [&>div>[role=status]]:mt-0">
      <ComputerBar chat="" rows={rows} visible onChanged={() => {}} onCheck={() => {}} onStop={stop} />
      {q?.question && <DeskCard key={q.question.id} row={q} q={q.question} visible />}
    </div>
  )
}

type TaskReportData = { report: string; lines: { kind: string; text: string }[]; skipped: SkippedAct[] }
/** One time an app task ran: its report, what it did in words, and the parts it skipped with their pictures. */
function TaskReport({ name, at }: { name: string; at: string }) {
  const [r, setR] = useState<TaskReportData | string | null>(null)
  useEffect(() => { invoke<TaskReportData>("app_task_report", { name, at }).then(setR, (e) => setR(errorText(e))) }, [name, at])
  if (r === null) return <p className="text-xs text-muted-foreground">{t("Loading…")}</p>
  if (typeof r === "string") return <p className="text-xs text-destructive">{t("Could not read the report: {error}", { error: r })}</p>
  return (
    <div className="flex flex-col gap-3">
      <pre className="task-report max-h-64 overflow-auto rounded-md border bg-muted/40 p-2 font-sans text-sm whitespace-pre-wrap">{r.report || t("It left no report.")}</pre>
      {r.lines.length > 0 && <ul className="task-acts flex flex-col gap-0.5 text-xs text-muted-foreground" aria-label={t("What it did")}>
        {r.lines.map((l, i) => <li key={i}>{t(ACT[l.kind] ?? "{text}", { text: l.text })}</li>)}</ul>}
      {r.skipped.length > 0 && <SkippedActs acts={r.skipped} />}
    </div>
  )
}
/** An app task's run in a line: what came of it, and how many parts it skipped. */
const taskText = (e: AutomationEvent) => [e.status !== "done" || e.result === "failed" ? e.why || e.error || "" : e.result ? t(RESULT[e.result]) : "",
  e.skipped ? tn(e.skipped, "{n} part skipped", "{n} parts skipped") : ""].filter(Boolean).join(" · ")

type Draft = Partial<Automation> & { brief?: string; warning?: string; track?: string; agent?: boolean }   // agent: an agent wrote it

const Markdown = lazy(() => import("@/components/markdown").then((m) => ({ default: m.Markdown })))

/** Chained automations (kind `after`) as a mermaid flowchart: an edge from the one followed, labelled with the outcome
 *  it waits for. Names are checked by the engine (letters, digits, . _ -), so they are safe inside quotes. */
function chainGraph(list: Automation[]) {
  const ids = new Map(list.map((a, i) => [a.name, "n" + i]))
  const edges = list.filter((a) => a.kind === "after" && a.after && ids.has(a.after))
  const used = new Set(edges.flatMap((a) => [a.name, a.after!]))
  return ["flowchart LR", ...[...used].map((n) => `  ${ids.get(n)}["${n}"]`),
    ...edges.map((a) => `  ${ids.get(a.after!)} -->|${t(a.on || "any")}| ${ids.get(a.name)}`)].join("\n")
}

/** One automation's flow as a mermaid flowchart: what starts it (its trigger, or the automation it follows) and the
 *  automations that run after it. A trigger's words can be the user's own: only letters, digits and plain punctuation. */
function flowGraph(list: Automation[], a: Automation) {
  const plain = (s: string) => s.replace(/[^\p{L}\p{N} .,:;!?()/+*@'-]/gu, " ")
  const next = list.filter((x) => x.kind === "after" && x.after === a.name)
  return ["flowchart LR",
    a.kind === "after" && a.after ? `  p["${a.after}"] -->|${t(a.on || "any")}| me` : `  start(["${plain(when(a))}"]) --> me`,
    `  me["${a.name}"]`, ...next.map((x, i) => `  me -->|${t(x.on || "any")}| n${i}["${x.name}"]`)].join("\n")
}

const CHART_DAYS = 30
const BAR = { done: "bg-brand", noop: "bg-muted-foreground/40", failed: "bg-destructive" } as const
/** Runs per day over the last 30 days, each bar stacked by outcome (done, nothing to do, failed): from the engine's day
 *  counts when it keeps them (they outlast the trimmed history), else from the events read. */
function RunsChart({ hist, perDay }: { hist: AutomationEvent[]; perDay?: Record<string, Record<keyof typeof BAR, number>> }) {
  const day = (d: Date) => d.toISOString().slice(0, 10)
  const days = Array.from({ length: CHART_DAYS }, (_, i) => day(new Date(Date.now() - (CHART_DAYS - 1 - i) * 86_400_000)))
  const count: Record<string, Record<keyof typeof BAR, number>> = perDay ? Object.fromEntries(Object.entries(perDay).filter(([d]) => days.includes(d))) : {}
  for (const e of perDay ? [] : hist) {
    if (e.outcome !== "ran" && e.outcome !== "error") continue
    const k: keyof typeof BAR = e.outcome === "error" || e.status === "failed" || e.result === "failed" ? "failed" : e.result === "no_op" ? "noop" : "done"
    const d = day(new Date(e.ts))
    if (!days.includes(d) || e.status === "awaiting") continue
    count[d] = count[d] || { done: 0, noop: 0, failed: 0 }; count[d][k]++
  }
  const max = Math.max(1, ...Object.values(count).map((c) => c.done + c.noop + c.failed))
  const total = Object.values(count).reduce((a, c) => a + c.done + c.noop + c.failed, 0)
  return (
    <figure id="auto-runs-chart" aria-label={t("{n} runs in the last 30 days", { n: total })} className="flex flex-col gap-1">
      <figcaption className="text-xs text-muted-foreground">{t("Runs per day, last 30 days")}</figcaption>
      {!total ? <p className="flex h-16 items-center justify-center rounded-lg border border-dashed text-xs text-muted-foreground">{t("No runs in the last 30 days")}</p>
      : <div className="flex h-16 items-end gap-0.5 rounded-lg border p-2">
        {days.map((d) => { const c = count[d], n = c ? c.done + c.noop + c.failed : 0
          return <div key={d} title={n ? t("{day}: {n} runs", { day: d, n }) : d} className={cn("flex flex-1 flex-col-reverse overflow-hidden rounded-sm", n ? "run-bar" : "bg-muted/40")} style={{ height: `${n ? Math.max(8, (n / max) * 100) : 4}%` }}>
            {c && (Object.keys(BAR) as (keyof typeof BAR)[]).filter((k) => c[k]).map((k) => <div key={k} data-outcome={k} className={BAR[k]} style={{ flexGrow: c[k] }} />)}
          </div> })}
      </div>}
    </figure>
  )
}

function fromTemplate(t: Template): Draft {
  return { kind: t.kind, name: t.id, brief: t.brief, memory: t.memory, schedule: t.schedule, ask: true, body: t.trigger?.body,
           on: t.trigger?.on as Automation["on"], event: t.trigger?.event, label: t.trigger?.label }
}

/** A draft from an agent or a chat proposal. Ask before building always starts on: the user turns it off. */
function fromAgent(d: AgentDraft): Draft {
  const s = (k: string) => (typeof d[k] === "string" && d[k] ? String(d[k]) : undefined)
  const out: Draft = { kind: s("kind") || "cron", name: s("name"), brief: s("brief"), description: s("description"), event: s("event"),
    label: s("label"), branch: s("branch"), after: s("after"), on: s("on") as Automation["on"], model: s("model"), effort: s("effort"),
    cwd: s("cwd"), warning: s("warning"), agent: true, schedule: s("schedule") ? { text: s("schedule") } : undefined, ask: true,
    body: d.body === true ? true : undefined, per_hour: typeof d.per_hour === "number" ? d.per_hour : undefined,
    filter: s("filter_path") ? { path: s("filter_path")!, op: s("filter_op") === "contains" ? "contains" : s("filter_op") === "matches" ? "matches" : "equals", value: s("filter_value") || "" } : undefined }
  return Object.fromEntries(Object.entries(out).filter(([, v]) => v !== undefined)) as Draft
}

/** What the Automations page is asked to open: an automation (from the Inbox), or a draft a chat agent proposed. */
export type AutomationRequest = { open?: string; tab?: string; draft?: AgentDraft }   // tab: "dashboard" when it has one

/** A cloud trigger that was just made: its secret is shown once (null: the service gives it). */
type CloudMade = { name: string; secret: string | null }

/** The add and edit form: a new automation (maybe from a template) or the Config tab of one. */
function AutomationForm({ draft, editing, repo, projects, engine, others, home, cloud, onSaved, onCancel, onChat }: {
  draft: Draft; editing: boolean; repo: string; projects: Project[]; engine: string; others: string[]; home: string; cloud: boolean   // cloud: the account may use cloud triggers
  onSaved: (made?: CloudMade) => void; onCancel: () => void
  onChat?: (what: { name: string; description: string; brief: string; engine: string }) => void   // set it up in a chat instead
}) {
  const s = draft.schedule ?? {}
  const [kind, setKind] = useState(draft.kind ?? "cron"), [name, setName] = useState(draft.name ?? ""), [brief, setBrief] = useState(draft.brief ?? "")
  const [eng, setEng] = useState(draft.engine || engine), [err, setErr] = useState(draft.warning ? t("Check the schedule: {warning}", { warning: draft.warning }) : ""), [saving, setSaving] = useState(false)
  const [repeat, setRepeat] = useState(s.cron || s.text ? "custom" : s.every ? "every" : "time"), [at, setAt] = useState(s.at ?? "09:00"), [days, setDays] = useState(s.days ?? DAYS)
  const [text, setText] = useState(s.text || s.cron || ""), [pv, setPv] = useState<{ next?: string[]; error?: string } | null>(null)
  const [fpath, setFpath] = useState(draft.filter?.path ?? ""), [fop, setFop] = useState<string>(draft.filter?.op ?? "equals"), [fval, setFval] = useState(draft.filter?.value ?? "")
  const [perHour, setPerHour] = useState(String(draft.per_hour ?? 10)), [branch, setBranch] = useState(draft.branch ?? "")
  const [qaPass, setQaPass] = useState(draft.action === "qa")   // a github pr automation: a QA pass instead of a build
  const [model, setModel] = useState(draft.model ?? ""), [effort, setEffort] = useState(draft.effort ?? ""), [cwd, setCwd] = useState(draft.cwd ?? ""), [desc, setDesc] = useState(draft.description ?? "")
  const [vis, setVis] = useState(draft.visualization ?? ""), [memory, setMemory] = useState(draft.memory ?? ""), [evolve, setEvolve] = useState(String(draft.evolve ?? 0))
  // wave 4: the track it belongs to ("" none, "new": one made from its name and brief when it is saved)
  const [ws, setWs] = useState(draft.track ?? ""), [wsList, setWsList] = useState<{ id: string; name: string; repo: string; archived?: boolean }[]>([])
  useEffect(() => { invoke<typeof wsList>("list_tracks").then((l) => setWsList((l || []).filter((w) => !w.archived)), () => {}) }, [])
  const hours = !!s.every && s.every % 60 === 0
  const [every, setEvery] = useState(String(s.every ? (hours ? s.every / 60 : s.every) : 30)), [unit, setUnit] = useState(hours ? "h" : "min")
  // an automation saved before the switch existed has no `ask`: it keeps building at once
  const [ask, setAsk] = useState(editing ? !!draft.ask : draft.ask !== false)
  const [mergePick, setMergePick] = useState(mergeChoice(draft.merge_approval) ?? ""), mergeDflt = mergeDefault(repo, projects)   // "": none picked, as the project says
  const [after, setAfter] = useState(draft.after ?? ""), [on, setOn] = useState<string>(draft.on ?? "any"), [body, setBody] = useState(!!draft.body)
  const [event, setEvent] = useState<string>(draft.event ?? "issue"), [label, setLabel] = useState(draft.label ?? "")
  const [poll, setPoll] = useState(String((draft.kind === "github" || draft.kind === "slack") && s.every ? s.every : 10))
  const [channels, setChannels] = useState((draft.channels || []).join(", "))   // a slack automation's channel ids
  const [emoji, setEmoji] = useState(draft.emoji || "")   // with it, a slack automation runs on the user's reaction instead of mentions
  const sources = others.filter((n) => n !== name)
  // a task in apps: its own list of apps and its answer when nobody is there (null: as in Settings), kept by the core with it
  const [does, setDoes] = useState<string>(draft.does ?? ""), task = does === "app-task"
  const [apps, setApps] = useState<DeskApp[]>([]), [nobody, setNobody] = useState<DeskNobody | null>(null), seeded = useRef(false)
  const own = useDeskRules(editing && task)?.automations?.[draft.name ?? ""]
  useEffect(() => { if (own && !seeded.current) { seeded.current = true; setApps(own.apps); setNobody(own.nobody) } }, [own])
  const pickDoes = (v: string) => { setDoes(v); if (v === "app-task") { if (OUTSIDE.includes(kind)) setKind("cron"); setEng("claude-code") } }
  // the list is saved with the task, so a change here only changes the form
  const saveApps = async (c: DeskChange) => {
    if ("add" in c && !apps.some((a) => a.name.toLowerCase() === c.add.app.toLowerCase())) setApps([...apps, { name: c.add.app, id: "" }])
    if ("remove" in c) setApps(apps.filter((a) => a.name !== c.remove.app))
    return true
  }
  const [source, setSource] = useState<CloudSource>(draft.source ?? "github")   // the service of a cloud trigger
  const askForced = OUTSIDE.includes(kind)   // the engine always asks for these
  useEffect(() => {   // what the words or the cron expression mean, and the next three runs
    if (kind !== "cron" || repeat !== "custom" || !text.trim()) { setPv(null); return }
    let live = true
    const t = setTimeout(() => invoke<{ next?: string[]; error?: string }>("preview_schedule", { text, homeOverride: home })
      .then((r) => { if (live) setPv(r) }, (e) => { if (live) setPv({ error: errorText(e) }) }), 250)
    return () => { live = false; clearTimeout(t) }
  }, [kind, repeat, text, home])

  async function save() {
    setErr("")
    if (!repo) { setErr(t("Choose a project first")); return }
    if (!name.trim()) { setErr(t("Give it a name.")); return }
    if (!brief.trim()) { setErr(task ? t("Write the task.") : t("Write a brief to run.")); return }
    if (task && !apps.length) { setErr(t("Add at least one app the task may use.")); return }
    if (kind === "after" && !after) { setErr(t("Pick the automation to follow.")); return }
    if (kind === "cron" && repeat === "custom" && !text.trim()) { setErr(t("Say when it runs, e.g. every weekday at 9.")); return }
    // the engine checks the schedule and the trigger settings and says what is wrong with them
    const custom = kind === "cron" && repeat === "custom"
    const schedule = kind === "cron" ? (custom ? {} : repeat === "every" ? { everyMinutes: Math.round(Number(every) * (unit === "h" ? 60 : 1)) } : { at, days })
      : kind === "github" || kind === "slack" ? { everyMinutes: Math.round(Number(poll)) } : {}
    const trigger = kind === "after" ? { after, on } : kind === "webhook" ? { body } : kind === "github" ? { event, label: LABELED.includes(event) ? label.trim() : "" } : {}
    // run options go every time (empty removes one); the rest only for their kind
    const extra: Record<string, string> = { model, effort, cwd: cwd.trim(), description: desc.trim(), visualization: vis.trim(), memory: memory.trim(), evolve: evolve.trim() || "0",
      ...(mergePick || draft.merge_approval ? { "merge-approval": mergePick } : {}),   // none picked: none stored; empty takes a saved one back
      ...(custom ? { schedule: text.trim() } : {}),
      ...(kind === "cloud" ? { "cloud-source": source } : {}),
      ...(kind === "webhook" || kind === "cloud" ? { "filter-path": fpath.trim(), "filter-op": fop, "filter-value": fval, "per-hour": perHour.trim() } : {}),
      ...(kind === "github" && BRANCHED.includes(event) ? { branch: branch.trim() } : {}),
      ...(kind === "github" && event === "pr" ? { action: qaPass ? "qa" : "build" } : {}),
      ...(kind === "slack" ? { channels: channels.trim(), emoji: emoji.trim().replace(/^:|:$/g, "") } : {}) }
    setSaving(true)
    if (task) {   // its apps go with it: what gives agents more waits for a yes in a dialog of the system
      try {
        await invoke("save_app_task", { automation: { kind, repo, brief: brief.trim(), name: name.trim(), engine: eng, ...schedule, ...(kind === "after" ? { after, on } : {}),
          extra: { model, effort, description: desc.trim(), ...(custom ? { schedule: text.trim() } : {}) }, homeOverride: home },
          rules: { apps: apps.map((a) => a.name), nobody } })
        toast.success(editing ? t("Automation saved") : t("Automation added")); didAct("automation-saved"); onSaved()
      } catch (e) {
        setErr(/did not agree/.test(rawError(e)) ? t("Nothing was saved: you did not agree in the system's dialog.") : t("Nothing was saved: {error}", { error: errorText(e) }))
      }
      setSaving(false); return
    }
    let made: { id: string; chat?: string } | null = null, address: CloudMade | undefined
    try {
      if (ws === "new") {   // a track that owns this automation: its goal is the brief, its orchestrator the engine
        made = await invoke<{ id: string; chat?: string }>("create_track", { name: name.trim(), goal: brief.trim(), repo, engine: eng === "codex" ? "codex" : "claude-code", model: "", template: "automation" })
        extra.track = made.id
      } else extra.track = ws
      const all = { kind, repo, brief: brief.trim(), name: name.trim(), engine: eng, ...schedule, ...trigger, extra, homeOverride: home }
      if (kind === "cloud") {   // its address comes from the server
        const r = await invoke<{ made: boolean; secret: string | null }>("save_cloud_automation", { automation: all })
        if (r.made) address = { name: name.trim(), secret: r.secret }
      } else await invoke("create_automation", { ...all, ask })
      if (made) setWs(made.id)
      toast.success(editing ? t("Automation saved") : t("Automation added")); didAct("automation-saved"); onSaved(address)
    } catch (e) {
      if (made) {   // nothing was saved: the track made for it goes too, with its orchestrator chat
        invoke("delete_track", { id: made.id }).catch(() => {})
        if (made.chat) invoke("delete_chat", { id: made.chat }).catch(() => {})
      }
      setErr(editing ? t("Could not save: {error}", { error: errorText(e) }) : t("Could not add: {error}", { error: errorText(e) }))
    }
    setSaving(false)
  }

  return (
    <>
      <div className="flex flex-col gap-4 overflow-y-auto px-4">
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="auto-does">{t("What it does")}</Label>
          <Select items={tl(DOES)} value={does} disabled={editing} onValueChange={(v) => pickDoes(String(v ?? ""))}>
            <SelectTrigger id="auto-does" className="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>{DOES.map((d) => <SelectItem key={d.value} value={d.value}><d.icon />{t(d.label)}</SelectItem>)}</SelectContent>
          </Select>
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="auto-kind">{t("When")}</Label>
          <Select items={tl(KINDS)} value={kind} onValueChange={(v) => setKind(String(v))}>
            <SelectTrigger id="auto-kind" className="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>{KINDS.filter((k) => k.value !== "cloud" || cloud || draft.kind === "cloud").map((k) => <SelectItem key={k.value} value={k.value} disabled={task && OUTSIDE.includes(k.value)}><k.icon />{t(k.label)}</SelectItem>)}</SelectContent>
          </Select>
          {task && <p id="auto-outside-why" className="text-xs text-muted-foreground">{t("A task in apps never starts from outside text: a web request, GitHub or Slack could tell it what to do.")}</p>}
        </div>
        {kind === "cron" && (
          <div className="flex flex-col gap-3 rounded-md border p-3">
            <Select items={tl(REPEAT)} value={repeat} onValueChange={(v) => setRepeat(String(v))}>
              <SelectTrigger id="auto-repeat" className="w-full" aria-label={t("Repeat")}><SelectValue /></SelectTrigger>
              <SelectContent>{REPEAT.map((r) => <SelectItem key={r.value} value={r.value}>{t(r.label)}</SelectItem>)}</SelectContent>
            </Select>
            {repeat === "time" ? (
              <>
                <div className="flex items-center gap-2">
                  <Label htmlFor="auto-at" className="w-12">{t("At")}</Label>
                  <Input id="auto-at" type="time" value={at} onChange={(e) => setAt(e.target.value)} className="w-32" />
                  <Button variant="ghost" size="sm" className="ml-auto" onClick={() => setDays(DAYS)}>{t("Every day")}</Button>
                  <Button variant="ghost" size="sm" onClick={() => setDays(WEEKDAYS)}>{t("Weekdays")}</Button>
                </div>
                <div id="auto-days" className="flex gap-1" role="group" aria-label={t("Days")}>
                  {DAYS.map((d) => (
                    <Button key={d} data-day={d} size="sm" className="flex-1" variant={days.includes(d) ? "secondary" : "outline"} aria-pressed={days.includes(d)}
                      onClick={() => setDays(days.includes(d) ? days.filter((x) => x !== d) : DAYS.filter((x) => x === d || days.includes(x)))}>{t(cap(d))}</Button>
                  ))}
                </div>
              </>
            ) : repeat === "custom" ? (
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="auto-schedule" className="sr-only">{t("Schedule")}</Label>
                <Input id="auto-schedule" value={text} onChange={(e) => setText(e.target.value)} spellCheck={false}
                  placeholder={t("every weekday at 8:30, every 2 hours, or 30 8 * * 1-5")} aria-describedby="auto-schedule-help" />
                <p id="auto-schedule-help" className="text-xs text-muted-foreground" aria-live="polite">
                  {pv?.error ? <span id="auto-schedule-err" className="text-destructive">{pv.error}</span>
                    : pv?.next?.length ? <span id="auto-schedule-next">{t("Next: {times}", { times: pv.next.map(fmtAt).join(" · ") })}</span>
                    : pv ? t("Runs on an interval, counted from when it is saved.")
                    : t("Plain words (every weekday at 9, mondays and thursdays at 17:30, every 15 minutes) or a cron expression.")}
                </p>
              </div>
            ) : (
              <div className="flex items-center gap-2">
                <Label htmlFor="auto-every" className="w-12">{t("Every")}</Label>
                <Input id="auto-every" type="number" min={1} value={every} onChange={(e) => setEvery(e.target.value)} className="w-24" />
                <Select items={tl(UNITS)} value={unit} onValueChange={(v) => setUnit(String(v))}>
                  <SelectTrigger id="auto-unit" className="w-32" aria-label={t("Unit")}><SelectValue /></SelectTrigger>
                  <SelectContent>{UNITS.map((u) => <SelectItem key={u.value} value={u.value}>{t(u.label)}</SelectItem>)}</SelectContent>
                </Select>
              </div>
            )}
          </div>
        )}
        {kind === "after" && (
          <div className="flex flex-col gap-3 rounded-md border p-3">
            {sources.length === 0 ? <p className="text-sm text-muted-foreground">{t("Add another automation first; this one runs after it.")}</p> : (
              <Select items={sources.map((n) => ({ value: n, label: n }))} value={after || null} onValueChange={(v) => setAfter(String(v ?? ""))}>
                <SelectTrigger id="auto-after" className="w-full" aria-label={t("Automation to follow")}><SelectValue placeholder={t("Pick the automation to follow")} /></SelectTrigger>
                <SelectContent>{sources.map((n) => <SelectItem key={n} value={n}>{n}</SelectItem>)}</SelectContent>
              </Select>
            )}
            <Select items={tl(ON)} value={on} onValueChange={(v) => setOn(String(v))}>
              <SelectTrigger id="auto-on" className="w-full" aria-label={t("Which outcome")}><SelectValue /></SelectTrigger>
              <SelectContent>{ON.map((o) => <SelectItem key={o.value} value={o.value}>{t(o.label)}</SelectItem>)}</SelectContent>
            </Select>
          </div>
        )}
        {(kind === "webhook" || kind === "cloud") && (
          <div className="flex flex-col gap-3 rounded-md border p-3 text-sm">
            {kind === "cloud" ? <CloudFields source={source} onSource={setSource} /> : <>
            <p className="text-muted-foreground">{t("A POST to its private address on this Mac (127.0.0.1) starts a run. The address is shown once it is saved.")}</p>
            {editing && draft.url && <UrlRow url={draft.url} />}
            <div className="flex items-start gap-2">
              <Switch id="auto-body" checked={body} onCheckedChange={setBody} />
              <Label htmlFor="auto-body" className="flex-col items-start gap-0.5 font-normal">{t("Add the request body to the brief")}
                <span className="text-xs text-muted-foreground">{t("Up to 64 KB, marked as untrusted input for the agent.")}</span></Label>
            </div></>}
            <div className="flex flex-col gap-1.5">
              <span className="text-sm font-medium" id="auto-filter-label">{t("Only when the JSON body")}</span>
              <div className="flex items-center gap-2" role="group" aria-labelledby="auto-filter-label">
                <Input id="auto-filter-path" aria-label={t("JSON path")} value={fpath} onChange={(e) => setFpath(e.target.value)} placeholder="action" spellCheck={false} className="font-mono text-xs" />
                <Select items={tl(OPS)} value={fop} onValueChange={(v) => setFop(String(v))}>
                  <SelectTrigger id="auto-filter-op" className="w-28 shrink-0" aria-label={t("Comparison")}><SelectValue /></SelectTrigger>
                  <SelectContent>{OPS.map((o) => <SelectItem key={o.value} value={o.value}>{t(o.label)}</SelectItem>)}</SelectContent>
                </Select>
                <Input id="auto-filter-value" aria-label={t("Value")} value={fval} onChange={(e) => setFval(e.target.value)} placeholder="opened" spellCheck={false} />
              </div>
              <span className="text-xs text-muted-foreground">{t(kind === "cloud" ? "Empty path: every event starts a run. A path is keys and indexes with dots, e.g. pull_request.base.ref." : "Empty path: every request starts a run. A path is keys and indexes with dots, e.g. pull_request.base.ref.")}</span>
              {fop === "matches" && <span id="auto-filter-pattern-help" className="text-xs text-muted-foreground">{t("A pattern: . [a-z] \\d \\w \\s ( | ) * + ? {n,m} ^ $. No backreferences or lookaround; the first 4096 characters of the value are looked at.")}</span>}
            </div>
            <div className="flex items-center gap-2"><Label htmlFor="auto-per-hour" className="w-28 shrink-0">{t("Runs per hour")}</Label>
              <Input id="auto-per-hour" type="number" min={1} max={60} value={perHour} onChange={(e) => setPerHour(e.target.value)} className="w-24" />
              <span className="text-xs text-muted-foreground">{t(kind === "cloud" ? "at most; more events are skipped" : "at most; more requests get 429")}</span></div>
          </div>
        )}
        {kind === "slack" && (
          <div className="flex flex-col gap-3 rounded-md border p-3">
            <div className="flex items-center gap-2"><Label htmlFor="auto-channels" className="w-28 shrink-0">{t("Channels")}</Label>
              <Input id="auto-channels" value={channels} onChange={(e) => setChannels(e.target.value)} placeholder="C0123456789, C0987654321" spellCheck={false} className="font-mono text-xs" /></div>
            <div className="flex items-center gap-2"><Label htmlFor="auto-emoji" className="w-28 shrink-0">{t("Emoji reaction")}</Label>
              <Input id="auto-emoji" value={emoji} onChange={(e) => setEmoji(e.target.value)} placeholder="eyes" spellCheck={false} className="w-40 font-mono text-xs" />
              <span className="text-xs text-muted-foreground">{t("Empty: runs on mentions of you. With a name: runs when you react with it to a message.")}</span></div>
            <div className="flex items-center gap-2"><Label htmlFor="auto-slack-poll" className="w-28 shrink-0">{t("Check every")}</Label>
              <Input id="auto-slack-poll" type="number" min={5} value={poll} onChange={(e) => setPoll(e.target.value)} className="w-24" /><span className="text-sm text-muted-foreground">{t("minutes")}</span></div>
            <p className="text-xs text-muted-foreground">{t("Channel ids, not names (in Slack: the channel's details, at the bottom). Uses the Slack token of Settings → Connectors → Issue links. Mentions already there when it starts are skipped; each new one runs once, with the message added to the brief as untrusted input.")}</p>
          </div>
        )}
        {kind === "github" && (
          <div className="flex flex-col gap-3 rounded-md border p-3">
            <Select items={tl(EVENTS)} value={event} onValueChange={(v) => setEvent(String(v))}>
              <SelectTrigger id="auto-event" className="w-full" aria-label={t("GitHub event")}><SelectValue /></SelectTrigger>
              <SelectContent>{EVENTS.map((e) => <SelectItem key={e.value} value={e.value}>{t(e.label)}</SelectItem>)}</SelectContent>
            </Select>
            {LABELED.includes(event) && <div className="flex items-center gap-2"><Label htmlFor="auto-label" className="w-28 shrink-0">{t("With label")}</Label>
              <Input id="auto-label" value={label} onChange={(e) => setLabel(e.target.value)} placeholder={event === "issue" ? t("any label") : "bug"} spellCheck={false} /></div>}
            {event === "pr" && <label className="flex items-start justify-between gap-3 text-sm"><span>{t("A QA pass instead of a build")}
              <span className="block text-xs text-muted-foreground">{t("Tries the pull request's changed behaviour in its checkout (sandboxed); only for branches of this repo, never a fork's, and refused when it changes agent settings.")}</span></span>
              <Switch id="auto-qa" checked={qaPass} onCheckedChange={setQaPass} /></label>}
            {BRANCHED.includes(event) && <div className="flex items-center gap-2"><Label htmlFor="auto-branch" className="w-28 shrink-0">{t("Branch")}</Label>
              <Input id="auto-branch" value={branch} onChange={(e) => setBranch(e.target.value)} placeholder={t("the default branch")} spellCheck={false} /></div>}
            <div className="flex items-center gap-2"><Label htmlFor="auto-poll" className="w-28 shrink-0">{t("Check every")}</Label>
              <Input id="auto-poll" type="number" min={5} value={poll} onChange={(e) => setPoll(e.target.value)} className="w-24" /><span className="text-sm text-muted-foreground">{t("minutes")}</span></div>
            <p className="text-xs text-muted-foreground">{t("Uses your signed-in gh CLI. Events already there when it starts are skipped; each new one runs once, with the event added to the brief as untrusted input.")}</p>
          </div>
        )}
        <div className="flex flex-col gap-1.5"><Label htmlFor="auto-name">{t("Name")}</Label><Input id="auto-name" value={name} disabled={editing} onChange={(e) => setName(e.target.value)} placeholder="nightly-tests" spellCheck={false} /></div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="auto-engine">{t("Engine")}</Label>
          <Select items={ENGINES.map((e) => ({ value: e.id, label: e.name }))} value={eng} onValueChange={(v) => setEng(String(v))}>
            <SelectTrigger id="auto-engine" className="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>{ENGINES.map((e) => <SelectItem key={e.id} value={e.id} disabled={(task && e.id !== "claude-code") || !agentAllowed(e.id)}><Logo id={e.id} tile={false} className="size-3.5" />{e.name}</SelectItem>)}</SelectContent>
          </Select>
          <ManagedNote k="AllowedAgents" />
          {task && <p id="auto-engine-why" className="text-xs text-muted-foreground">{t("App tasks need Claude Code for now.")}</p>}
        </div>
        {!task && <div className="flex flex-col gap-1.5"><Label htmlFor="auto-track">{t("Track")}</Label>
          <Select items={[{ value: "", label: t("None") }, { value: "new", label: t("New track") }, ...wsList.filter((w) => w.repo === repo).map((w) => ({ value: w.id, label: w.name }))]}
            value={ws} onValueChange={(v) => setWs(String(v ?? ""))}>
            <SelectTrigger id="auto-track" className="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="">{t("None")}</SelectItem><SelectItem value="new">{t("New track")}</SelectItem>
              {wsList.filter((w) => w.repo === repo).map((w) => <SelectItem key={w.id} value={w.id}>{w.name}</SelectItem>)}
            </SelectContent>
          </Select>
          <p className="text-xs text-muted-foreground">{t("Its runs show in that track, and its lead agent is woken when one ends.")}</p></div>}
        <div className="flex flex-col gap-1.5"><Label htmlFor="auto-desc">{t("Description")}</Label><Input id="auto-desc" value={desc} onChange={(e) => setDesc(e.target.value)} placeholder={t("One line: what it is for")} /></div>
        <div className="flex flex-col gap-1.5"><Label htmlFor="auto-brief">{task ? t("Task") : t("Brief to run")}</Label><Textarea id="auto-brief" value={brief} onChange={(e) => setBrief(e.target.value)} placeholder={task ? t("What to do in your apps each time…") : t("What to build each time…")} className="min-h-32" /></div>
        {task && <>
          {draft.agent && !editing && <p id="auto-task-draft" className="rounded-md border bg-muted/40 px-3 py-2 text-xs">{t("An agent wrote this draft. It picks no apps and nothing for when nobody is there: choose them yourself.")}</p>}
          <div className="rounded-lg border bg-card"><Apps id="auto-task-apps" label={t("Apps it may use")} apps={apps} save={saveApps} /></div>
          <div className="flex flex-col gap-1.5"><span className="text-sm font-medium">{t("When nobody is there")}</span>
            <NobodyChoice id="auto" inherit value={nobody} onChange={setNobody} /></div>
          <p id="auto-task-note" className="text-xs text-muted-foreground">{t("Practorum must be open and the screen unlocked when it runs. If not, that time is skipped and the Inbox says why.")}</p>
        </>}
        {!task && <><div className="flex flex-col gap-1.5"><Label htmlFor="auto-visualization">{t("Dashboard")}</Label>
          <Textarea id="auto-visualization" value={vis} onChange={(e) => setVis(e.target.value)} className="min-h-16"
            placeholder={t("e.g. failed builds per day as a bar chart. Leave empty for no dashboard.")} /></div>
        <fieldset className="flex flex-col gap-2 rounded-md border p-3">
          <legend className="px-1 text-sm font-medium">{t("Learning between runs")}</legend>
          <Label htmlFor="auto-memory" className="font-normal">{t("What runs keep in their notes for the next run")}</Label>
          <Textarea id="auto-memory" value={memory} onChange={(e) => setMemory(e.target.value)} className="min-h-16" placeholder={t("e.g. the issues already triaged, and what was tried")} />
          <div className="flex items-center gap-2"><Label htmlFor="auto-evolve" className="font-normal">{t("Propose improvements every")}</Label>
            <Input id="auto-evolve" type="number" min={0} max={100} value={evolve} onChange={(e) => setEvolve(e.target.value)} className="w-20" />
            <span className="text-sm text-muted-foreground">{t("runs (0: never)")}</span></div>
          <p className="text-xs text-muted-foreground">{t("An agent reads the last runs and proposes changes to the Inbox. Nothing changes until you save them here.")}</p>
        </fieldset></>}
        <div className="grid grid-cols-2 gap-3">
          <div className="flex flex-col gap-1.5"><Label htmlFor="auto-model">{t("Model")}</Label><ModelSelect id="auto-model" engine={eng} value={model} onChange={setModel} /></div>
          <div className="flex flex-col gap-1.5"><Label htmlFor="auto-effort">{t("Reasoning")}</Label><EffortSelect id="auto-effort" engine={eng} value={effort} onChange={setEffort} /></div>
        </div>
        {!task && <><div className="flex flex-col gap-1.5"><Label htmlFor="auto-cwd">{t("Working folder")}</Label>
          <Input id="auto-cwd" value={cwd} onChange={(e) => setCwd(e.target.value)} placeholder={t("the whole repo, or a folder in it like web/app")} spellCheck={false} /></div>
        <div className="flex items-start gap-2">
          <Switch id="auto-ask" checked={ask || askForced} disabled={askForced} onCheckedChange={setAsk} />
          <Label htmlFor="auto-ask" className="flex-col items-start gap-0.5 font-normal">{t("Ask before building")}
            <span id="auto-ask-why" className="text-xs text-muted-foreground">{askForced ? t("Always on for this trigger: text from outside becomes part of the brief, so you review each plan in the Inbox.")
              : ask ? t("Each run stops at its plan; you approve it from the Inbox.") : t("Each run builds at once, with no plan review.")}</span></Label>
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="auto-merge-ask">{t("Ask before a merge")}</Label>
          <Select items={mergeChoices(mergeDflt).map(([value, label]) => ({ value, label }))} value={mergePick} onValueChange={(v) => setMergePick(String(v ?? ""))}>
            <SelectTrigger id="auto-merge-ask" size="sm" className="w-72" aria-describedby="auto-merge-ask-why"><SelectValue /></SelectTrigger>
            <SelectContent>{mergeChoices(mergeDflt).map(([v, l]) => <SelectItem key={v} value={v}>{l}</SelectItem>)}</SelectContent>
          </Select>
          <p id="auto-merge-ask-why" className="text-xs text-muted-foreground">{t(MERGE_ASK_WHY[mergePick || mergeDflt])}{ws ? " " + t("When its track is stricter, its track decides.") : ""}</p>
          <TeamNote k="merge_approval" />
        </div></>}
        {err && <p id="auto-err" className="text-sm text-destructive">{err}</p>}
      </div>
      <SheetFooter className="flex-row justify-end border-t">
        {onChat && !task && <Button id="auto-chat-setup" variant="ghost" size="sm" className="mr-auto" title={t("A chat agent asks what it needs, then proposes the automation for you to save")}
          onClick={() => onChat({ name: name.trim(), description: desc.trim(), brief: brief.trim(), engine: eng })}><MessageSquareText />{t("Set up in a chat")}</Button>}
        <Button variant="outline" size="sm" onClick={onCancel}>{t("Cancel")}</Button>
        <Button id="auto-add" size="sm" disabled={saving} onClick={save}>{editing ? t("Save") : t("Add automation")}</Button>
      </SheetFooter>
    </>
  )
}

const UrlRow = ({ url }: { url: string }) =>
  <CopyRow id="auto-url" label={t("Webhook address")} value={url} copy={t("Copy the address")} copied={t("Address copied")} />

type SortKey = "name" | "trigger" | "next" | "last" | "health"
const SORTS: [SortKey, string][] = [["name", "Name"], ["trigger", "Trigger"], ["next", "Next run"], ["last", "Last result"], ["health", "Health"]]
/** How bad its health is: stopped by failures, failing, paused, healthy. */
const sick = (a: Automation) => (a.health ? (a.health.state === "paused" ? 3 : 2) : a.paused ? 1 : 0)
/** The list's order by a column (ties by name). */
function bySort({ key, desc }: { key: SortKey; desc: boolean }) {
  const v = (a: Automation): string | number => key === "trigger" ? when(a) : key === "next" ? (a.paused || !a.next?.[0] ? Infinity : Date.parse(a.next[0]) || Infinity)
    : key === "last" ? (a.stats?.last ? Date.parse(a.stats.last) : 0) : key === "health" ? sick(a) : a.name
  return (a: Automation, b: Automation) => {
    const x = v(a), y = v(b), c = typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y))
    return (desc ? -c : c) || a.name.localeCompare(b.name)
  }
}

export function AutomationsView({ repo, projects, engine, home, adding, setAdding, onNeedRepo, onOpenRun, request, onRequestDone }: {
  repo: string; projects: Project[]; engine: string; home: string; adding: boolean; setAdding: (a: boolean) => void; onNeedRepo: () => void
  onOpenRun: (space: string) => void; request?: AutomationRequest | null; onRequestDone?: () => void
}) {
  const [list, setList] = useState<Automation[]>([]), [loaded, setLoaded] = useState(false), [loadErr, setLoadErr] = useState("")
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "name", desc: false })
  const [q, setQ] = useState(""), [state, setState] = useState("all"), [kindF, setKindF] = useState("all"), [evf, setEvf] = useState("all"), [chains, setChains] = useState(false)
  const [notesEdit, setNotesEdit] = useState<string | null>(null), notesSha = useRef("")   // the notes while the user edits them, and the version they started from
  const [report, setReport] = useState<string | null>(null)   // the event of an app task whose report is on show
  const [qaSteps, setQaSteps] = useState<{ ts: string; r?: QaRunReport; err?: string } | null>(null)   // a QA event's steps (and video) on show
  const [histN, setHistN] = useState(0)   // bumped to read the events again (after a run is marked)
  // chat loops (loops.rs): a prompt a chat sends again on an interval, listed here with a Stop
  const [loops, setLoops] = useState<{ id: string; title?: string; prompt: string; every: number; max: number; runs: number }[]>([])
  const [cloud, setCloud] = useState<CloudStatus | null>(null), [setup, setSetup] = useState<CloudMade | null>(null)   // cloud triggers, and the one whose steps are on show
  const needle = q.trim().toLowerCase()
  const kinds = KINDS.filter((k) => k.value !== "cloud" || cloud?.entitled || list.some((a) => a.kind === "cloud"))
  const visible = list.filter((a) => inState(a, state) && (kindF === "all" || a.kind === kindF)
    && (!needle || [a.name, a.brief, a.description].some((x) => x?.toLowerCase().includes(needle))))
  const [draft, setDraft] = useState<Draft>({}), [picking, setPicking] = useState(false)
  const [shared, setShared] = useState<Template[]>([])   // those of the team that the user accepted
  useEffect(() => { if (picking) invoke<Template[] | null>("team_templates").then((l) => setShared(l || []), () => setShared([])) }, [picking])
  const [detail, setDetail] = useState<{ name: string; tab: string; page?: boolean } | null>(null)   // page: open as a full page
  const [hist, setHist] = useState<AutomationEvent[]>([]), [histErr, setHistErr] = useState("")
  // proposed edits shown in the Config tab (from Review and improve, or a chat), until saved or closed
  const [proposed, setProposed] = useState<{ name: string; draft: Draft; n: number } | null>(null)
  const [describing, setDescribing] = useState(false), [improving, setImproving] = useState<Automation | null>(null), [savedProposal, setSavedProposal] = useState(false)
  const [removing, setRemoving] = useState<string | null>(null)  // asks first: a removal deletes the notes, history and dashboards
  const [ci, setCi] = useState(false), [health, setHealth] = useState(false), [rotating, setRotating] = useState<string | null>(null)
  const load = useCallback(async () => {
    try { setList(await invoke<Automation[]>("list_automations", { homeOverride: home })); setLoadErr("") } catch (e) { setLoadErr(errorText(e)) }
    invoke<typeof loops>("list_loops").then((l) => setLoops(l || []), () => setLoops([]))
    setLoaded(true)
  }, [home])
  useEffect(() => { load() }, [load])
  const loadCloud = useCallback(() => { invoke<CloudStatus | null>("cloud_trigger_status").then(setCloud, () => setCloud(null)) }, [])
  useEffect(() => {   // its own, slower clock: this one asks our server (nothing is asked without the entitlement)
    loadCloud()
    const id = setInterval(() => { if (!document.hidden) loadCloud() }, 30000)
    return () => clearInterval(id)
  }, [loadCloud])
  const busy = list.some((a) => a.running)
  useEffect(() => {   // a run started by Run now or by its trigger shows its badge, result and events while the page is open
    const id = setInterval(() => { if (!document.hidden) { load(); setHistN((n) => n + 1) } }, busy ? 5000 : 30000)
    return () => clearInterval(id)
  }, [load, busy])
  useEffect(() => { if (!adding) setDraft({}) }, [adding])   // closed: the next open starts blank
  const shown = detail && list.find((a) => a.name === detail.name)
  const task = shown?.does === "app-task", own = useDeskRules(task)?.automations?.[shown ? shown.name : ""]
  const asks = shown ? mergeChoice(shown.merge_approval) ?? mergeDefault(shown.repo || repo, projects) : "off"
  /** "Set up in a chat": a chat in the repo that asks what it needs and ends with a proposal card, which the user saves. */
  async function setupInChat(w: { name: string; description: string; brief: string; engine: string }) {
    if (!repo) { onNeedRepo(); return }
    const message = "Help me set up an automation for this repository" + (w.name ? ` named ${w.name}` : "") + ".\n"
      + (w.description ? `What it is for: ${w.description}\n` : "") + (w.brief ? `What it should do each time: ${w.brief}\n` : "")
      + "Ask me what you still need to know (what starts it, when, what a good run leaves behind), one question at a time. "
      + "Then propose it with the propose_automation tool; I review and save it myself."
    try {
      const id = await invoke<string>("new_chat", { engine: w.engine, model: "", cwd: repo })
      await invoke("send_chat", { id, message, engine: w.engine, model: "", spec: false, autonomy: "low", effort: "", homeOverride: home, attachments: [] })
      setAdding(false); dispatchEvent(new CustomEvent("practorum:open-chat", { detail: id }))
    } catch (e) { toastError(e, t("Could not start the chat")) }
  }
  const detailName = detail?.name
  useEffect(() => { if (!detailName) setProposed(null) }, [detailName])
  useEffect(() => setNotesEdit(null), [detailName])   // an edit of one automation's notes never carries over to another
  const propose = (a: Automation, d: Draft) => {   // edits over the saved automation, shown in its Config tab
    const { ask: _ask, warning: _w, name: _n, ...rest } = d   // eslint-disable-line @typescript-eslint/no-unused-vars
    setProposed((p) => ({ name: a.name, draft: { ...a, ...rest }, n: (p?.n ?? 0) + 1 })); setHist([]); setDetail({ name: a.name, tab: "config" })
  }
  useEffect(() => {   // the Inbox opens a failing automation; a chat's proposal opens in the form
    if (!request || !loaded) return
    const target = request.open && list.find((a) => a.name === request.open)
    if (target) { setHist([]); setDetail({ name: target.name, tab: request.tab === "dashboard" && target.dashboard ? "dashboard" : "overview" })
      if (request.tab === "proposal" && target.proposal) { setSavedProposal(true); setImproving(target) } }
    else if (request.draft) {
      const d = fromAgent(request.draft), existing = list.find((a) => a.name === d.name)
      if (existing) { propose(existing, d); toast(t("Proposed changes are in the form"), { description: t("Nothing is saved until you click Save.") }) }
      else if (!repo) onNeedRepo()
      else { setDraft(d); setAdding(true) }
    }
    onRequestDone?.()
  }, [request, loaded])   // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {   // the events of the automation on show
    if (!detailName) return
    let live = true
    invoke<AutomationEvent[]>("automation_history", { name: detailName, homeOverride: home })
      .then((h) => { if (live) { setHist(h); setHistErr("") } }, (e) => { if (live) setHistErr(errorText(e)) })
    return () => { live = false }
  }, [detailName, home, histN])

  const open = (name: string, tab = "overview") => { setHist([]); setDetail({ name, tab }) }
  function newFrom(t?: Template) {
    if (!repo) { setPicking(false); onNeedRepo(); return }
    setDraft(t ? fromTemplate(t) : {}); setPicking(false); setAdding(true)
  }
  async function remove(n: string) {
    try { await invoke("delete_automation", { name: n, homeOverride: home }); toast.success(t("Automation removed")); load() }
    catch { toast.error(t("Could not remove automation")) }
  }
  async function setPaused(n: string, paused: boolean) {
    try { await invoke("set_automation_paused", { name: n, paused, homeOverride: home }); toast.success(paused ? t("Paused") : t("Resumed")); load() }
    catch (e) { toast.error(t("Could not change it: {error}", { error: errorText(e) })) }
  }
  function copy(a: Automation) {   // a copy opens in the add form; nothing is saved until Add
    if (!repo) { onNeedRepo(); return }
    const { url: _u, health: _h, paused: _p, stats: _s, notes: _no, dashboard: _d, next: _x, trigger: _t, address: _a, ...rest } = a   // eslint-disable-line @typescript-eslint/no-unused-vars
    setDraft({ ...rest, name: `${a.name}-copy`, ask: a.ask !== false }); setAdding(true)
  }
  async function rotate(n: string) {
    try { await invoke("rotate_automation_secret", { name: n, homeOverride: home }); toast.success(t("New secret"), { description: t("The old address no longer works.") }); load() }
    catch (e) { toast.error(t("Could not rotate it: {error}", { error: errorText(e) })) }
    setRotating(null)
  }
  async function runNow(n: string) {
    try { await invoke("run_automation", { name: n, homeOverride: home }); toast.success(t("Started {name}", { name: n }), { description: t("Its outcome shows in Events.") }) }
    catch (e) { toast.error(t("Could not start it: {error}", { error: errorText(e) })) }
  }

  const rate = shown?.stats?.runs ? Math.round((shown.stats.done / shown.stats.runs) * 100) : null
  const detailTabs = shown && detail && (
          <Tabs value={detail.tab} onValueChange={(v) => setDetail({ ...detail, tab: String(v) })} className="min-h-0 flex-1">
            <TabsList variant="line" className="mx-4 h-9 justify-start border-b">
              <TabsTrigger value="overview" data-tab="overview" className="flex-none">{t("Overview")}</TabsTrigger>
              {shown.dashboard && <TabsTrigger value="dashboard" data-tab="dashboard" className="flex-none">{t("Dashboard")}</TabsTrigger>}
              <TabsTrigger value="events" data-tab="events" className="flex-none">{t("History")}</TabsTrigger>
              {detail.page && <TabsTrigger value="flow" data-tab="flow" className="flex-none">{t("Flow")}</TabsTrigger>}
              <TabsTrigger value="config" data-tab="config" className="flex-none">{t("Settings")}</TabsTrigger>
            </TabsList>
            <TabsContent value="overview" className="flex flex-col gap-4 overflow-y-auto px-4">
              {task && <TaskLive name={shown.name} home={home} onPaused={load} />}
              {shown.health && (
                <div id="auto-health-note" role="status" className="flex items-start gap-2 rounded-md border border-destructive/40 p-3 text-sm">
                  <HeartPulse className="mt-0.5 size-4 shrink-0 text-destructive" />
                  <span>{shown.health.state === "paused" ? t("It paused itself after {n} failed runs in a row. Resume it once the cause is fixed.", { n: shown.health.fails })
                    : t("The last {n} runs failed. It stays on its schedule. One good run clears this.", { n: shown.health.fails })}</span>
                </div>
              )}
              <div id="auto-stats" className="grid grid-cols-4 gap-2">
                {([["runs", "Runs", "Triggers that started a run"], ["done", "Done", "Runs that finished with every check passing"],
                   ["noop", "Nothing to do", "Triggers that started no work: paused, already running, or the echo of its own run"],
                   ["failed", "Failed", "Runs that failed, and triggers that could not start"]] as const).map(([k, label, tip]) => (
                  <div key={k} data-stat={k} title={t(tip)} className="rounded-lg border p-3">
                    <div className="text-xs text-muted-foreground">{t(label)}</div>
                    <div className="text-xl font-semibold tabular-nums"><span className="stat-n">{shown.stats?.[k] ?? 0}</span>
                      {k === "done" && rate !== null && <span className="ml-1.5 text-xs font-normal text-muted-foreground">{t("{n}% of runs", { n: rate })}</span>}</div>
                  </div>
                ))}
              </div>
              <RunsChart hist={hist} perDay={shown.days} />
              <dl className="grid grid-cols-[8rem_1fr] gap-x-3 gap-y-2 text-sm">
                {shown.description && !detail.page && <><dt className="text-muted-foreground">{t("Description")}</dt><dd id="auto-description">{shown.description}</dd></>}
                {shown.kind === "after" && shown.after && <><dt className="text-muted-foreground">{t("Runs after")}</dt><dd id="auto-after">{shown.after} ({t(shown.on || "any")})</dd></>}
                {list.some((a) => a.kind === "after" && a.after === shown.name) && <><dt className="text-muted-foreground">{t("Followed by")}</dt>
                  <dd id="auto-followed">{list.filter((a) => a.kind === "after" && a.after === shown.name).map((a) => `${a.name} (${t(a.on || "any")})`).join(", ")}</dd></>}
                <dt className="text-muted-foreground">{t("Last run")}</dt>
                <dd id="auto-last">{shown.stats?.last ? fmtAt(shown.stats.last) : t("Not yet")}</dd>
                <dt className="text-muted-foreground">{t("Next run")}</dt>
                <dd id="auto-next">{nextRun(shown)}</dd>
                {task ? <div id="auto-task-about" className="contents">
                  <dt className="text-muted-foreground">{t("Apps")}</dt><dd>{own ? own.apps.map((a) => a.name).join(", ") || t("None") : "…"}</dd>
                  <dt className="text-muted-foreground">{t("Nobody there")}</dt><dd>{own ? nobodyText(own.nobody) : "…"}</dd>
                </div> : <><dt className="text-muted-foreground">{t("Plan review")}</dt>
                <dd>{shown.ask ? t("Asks before building") : t("Builds at once")}{asks !== "off" ? " · " + (asks === "always" ? t("asks before every merge") : t("asks before a risky merge")) : ""}{shown.stats?.awaiting ? " · " + t("{n} waited for approval", { n: shown.stats.awaiting }) : ""}</dd></>}
                <dt className="text-muted-foreground">{t("Outcomes")}</dt>
                <dd id="auto-outcomes">{t("{n} did work · {m} nothing to do", { n: shown.stats?.did_work ?? 0, m: shown.stats?.no_op ?? 0 })}</dd>
                <dt className="text-muted-foreground">{t("Engine")}</dt>
                <dd>{[engineName(shown.engine || engine), shown.model, shown.effort && t("{effort} reasoning", { effort: shown.effort })].filter(Boolean).join(" · ")}</dd>
                {shown.cwd && <><dt className="text-muted-foreground">{t("Working folder")}</dt><dd className="font-mono text-xs">{shown.cwd}</dd></>}
              </dl>
              {/* an app task's agent gets no notes, skills or state: only the tools for its apps (practorum/engine/cli_agent.py app_task) */}
              {!task && <><div className="flex flex-col gap-1.5">
                <span className="flex items-center justify-between text-sm font-medium">{t("Notes between runs")}
                  {notesEdit === null && <Button id="auto-notes-edit" size="xs" variant="ghost" onClick={() => { notesSha.current = shown.notes_sha || ""; setNotesEdit(shown.notes || "") }}><Pencil />{t("Edit")}</Button>}</span>
                {notesEdit !== null ? <>
                  <Textarea id="auto-notes-text" value={notesEdit} onChange={(e) => setNotesEdit(e.target.value)} className="min-h-32 font-mono text-xs" aria-label={t("Notes between runs")} />
                  <div className="flex justify-end gap-2">
                    <Button size="sm" variant="ghost" onClick={() => setNotesEdit(null)}>{t("Cancel")}</Button>
                    <Button id="auto-notes-save" size="sm" onClick={() => invoke("automation_notes_set", { name: shown.name, text: notesEdit, expect: notesSha.current, homeOverride: home })
                      .then(() => { setNotesEdit(null); load(); toast.success(t("Notes saved")) }, (e) => toastError(e, t("Could not save it")))}>{t("Save")}</Button>
                  </div></>
                : shown.notes ? <pre id="auto-notes" className="max-h-48 overflow-auto rounded-md border bg-muted/40 p-2 text-xs whitespace-pre-wrap">{shown.notes}</pre>
                  : <p className="text-xs text-muted-foreground">{t("None yet. A run can leave a short note for the next one; it is kept outside the repo.")}</p>}
              </div>
              <AutomationFiles name={shown.name} home={home} /></>}
              {shown.kind === "cloud" && <CloudDetail a={shown} status={cloud} limits={limits(shown)} onSetup={(secret) => setSetup({ name: shown.name, secret })}
                onChanged={loadCloud} onRemove={() => setRemoving(shown.name)} />}
              {shown.url && <div className="flex flex-col gap-1.5"><Label htmlFor="auto-url">{t("Address")}</Label><UrlRow url={shown.url} />
                <p className="text-xs text-muted-foreground">{t("POST to it from this Mac, e.g.")} <span className="font-mono">{`curl -X POST --data @notes.txt <${t("address")}>`}</span>. {t("Keep it private: the address is the key.")}
                  {" "}{limits(shown)}</p>
                <Button id="auto-rotate" variant="outline" size="sm" className="w-fit" onClick={() => setRotating(shown.name)}><KeyRound />{t("Rotate secret…")}</Button></div>}
            </TabsContent>
            {shown.dashboard && <TabsContent value="dashboard" className="overflow-y-auto px-4"><DashboardFrame name={shown.name} home={home} runs={shown.dashboards} /></TabsContent>}
            <TabsContent value="events" className="overflow-y-auto">
              <div role="group" id="auto-events-filter" aria-label={t("Which events")} className="mx-4 mb-2 flex w-fit relative isolate rounded-md border p-0.5">
                <SegPill className="rounded-md bg-secondary" />
                {([["all", "Everything"], ["runs", "Runs"], ["alerts", "Problems"]] as const).map(([f, label]) => (
                  <Button className="aria-pressed:text-foreground aria-pressed:hover:bg-transparent" key={f} size="xs" variant="ghost" data-f={f} aria-pressed={evf === f} onClick={() => setEvf(f)}>{t(label)}</Button>))}
              </div>
              <div id="auto-hist" className="flex flex-col px-4">
                {histErr ? <p id="auto-hist-err" role="alert" className="py-6 text-center text-sm text-destructive">{t("Could not read its events: {error}", { error: histErr })}</p>
                  : hist.length === 0 && <p className="py-6 text-center text-sm text-muted-foreground">{t("It has not been triggered yet.")}</p>}
                {/* alerts: runs that failed and errors that stopped one */}
                {hist.filter((e) => evf === "all" || (evf === "runs" ? e.outcome === "ran" : e.outcome === "error" || (e.outcome === "ran" && (e.status === "failed" || e.result === "failed")))).map((e, i) => {
                  const [label, variant, said] = outcome(e), text = task && e.outcome === "ran" ? taskText(e) : said
                  const at = task && e.outcome === "ran" && e.report ? e.report.split(/[\\/]/).slice(-2)[0] : ""
                  const qa = shown.action === "qa" && !!e.space && e.outcome === "ran"
                  const toggle = () => {
                    if (qaSteps?.ts === e.ts) return setQaSteps(null)
                    setQaSteps({ ts: e.ts })
                    invoke<QaRunReport>("automation_qa_report", { space: e.space }).then((r) => setQaSteps({ ts: e.ts, r }), (err) => setQaSteps({ ts: e.ts, err: t("Could not read the steps: {error}", { error: errorText(err) }) }))
                  }
                  return (
                    <Fragment key={i}>
                    <div className="hist-row flex items-center gap-3 border-b py-2.5 last:border-0">
                      <Badge variant={variant} className="min-w-16">{t(label)}</Badge>
                      <div className="flex min-w-0 flex-1 flex-col">
                        <span className="text-xs text-muted-foreground">{fmtAt(e.ts)}</span>
                        <span className="truncate text-sm" title={e.space || text}>{text}</span>
                      </div>
                      {e.outcome === "ran" && e.status !== "awaiting" && <DropdownMenu>
                        <DropdownMenuTrigger render={<Button variant="ghost" size="xs" className="hist-mark" title={t("Mark this run as")}>{e.overridden ? t("Marked") : t("Mark as…")}</Button>} />
                        <DropdownMenuContent align="end" className="w-44">
                          {(Object.keys(RESULT) as (keyof typeof RESULT)[]).map((r) => <DropdownMenuItem key={r} data-mark={r}
                            onClick={() => invoke("automation_override", { name: shown.name, ts: e.ts, result: r, homeOverride: home }).then(() => { setHistN((n) => n + 1); load() }, (err) => toastError(err, t("Could not mark it")))}>{t(RESULT[r])}</DropdownMenuItem>)}
                        </DropdownMenuContent>
                      </DropdownMenu>}
                      {e.ms !== undefined && <span className="hist-ms w-16 shrink-0 text-right font-mono text-xs text-muted-foreground" title={t("How long it ran")}>{duration(e.ms)}</span>}
                      {at && <Button variant="ghost" size="sm" className="hist-report" aria-expanded={report === e.ts} onClick={() => setReport(report === e.ts ? null : e.ts)}>{t("Report")}</Button>}
                      {qa && <Button variant="ghost" size="sm" className="hist-steps" aria-expanded={qaSteps?.ts === e.ts} onClick={toggle}>{t("Steps")}</Button>}
                      {e.space && repo && repoOf(e.space) === repo &&
                        <Button variant="outline" size="sm" className="hist-open" onClick={() => { setDetail(null); onOpenRun(e.space!) }}>{t("Open run")}</Button>}
                    </div>
                    {at && report === e.ts && <div className="border-b py-3"><TaskReport name={shown.name} at={at} /></div>}
                    {qaSteps?.ts === e.ts && <div className="hist-row-steps border-b py-2">
                      {qaSteps.err ? <p className="text-xs text-destructive">{qaSteps.err}</p> : qaSteps.r ? <QaRun r={qaSteps.r} /> : <p className="text-xs text-muted-foreground">{t("Loading…")}</p>}
                    </div>}
                    </Fragment>
                  )
                })}
              </div>
            </TabsContent>
            {detail.page && <TabsContent value="flow" className="px-4">
              <p className="mb-3 text-xs text-muted-foreground">{t("What starts it and what runs after it.")}</p>
              <div id="auto-flow" className="rounded-lg border bg-card p-4"><Suspense fallback={null}><Markdown text={"```mermaid\n" + flowGraph(list, shown) + "\n```"} /></Suspense></div>
            </TabsContent>}
            <TabsContent value="config" className="flex min-h-0 flex-col gap-4">
              {proposed?.name === shown.name && <p id="auto-proposed" className="mx-4 rounded-md border bg-muted/40 px-3 py-2 text-xs">{t("Proposed changes are filled in below. Check them; nothing is saved until you click Save.")}</p>}
              <AutomationForm key={proposed?.name === shown.name ? `${shown.name}:${proposed.n}` : shown.name}
                draft={proposed?.name === shown.name ? proposed.draft : shown} editing repo={shown.repo || repo} projects={projects} engine={engine} others={list.map((a) => a.name)} home={home} cloud={!!cloud?.entitled}
                onSaved={(made) => { setProposed(null); load(); if (made) { setSetup(made); loadCloud() }; setDetail({ ...detail, tab: "overview" }) }} onCancel={() => (detail.page ? setDetail({ ...detail, tab: "overview" }) : setDetail(null))} />
            </TabsContent>
          </Tabs>
  )
  // the detail as a full page in place of the list; the list's sheet is the quick view
  const page = detail?.page && shown && (
    <div id="auto-page" className="flex min-h-0 flex-col gap-4">
      <nav aria-label={t("Breadcrumb")} className="flex items-center gap-1.5 text-sm text-muted-foreground">
        <button id="auto-crumb" className="hover:text-foreground" onClick={() => setDetail(null)}>{t("Automations")}</button>
        <ChevronRight className="size-3.5" /><span className="text-foreground">{shown.name}</span>
      </nav>
      <div className="flex items-start gap-4">
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <div className="flex min-w-0 items-center gap-2">
            <h1 className="truncate text-page font-semibold">{shown.name}</h1>
            {/* only a state that needs a look is marked; a healthy one says when it runs next */}
            {(shown.paused || shown.health) && <Badge id="auto-page-state" variant={shown.health ? "destructive" : "outline"}>{shown.health?.state === "degraded" ? t("Failing") : shown.health ? t("Stopped after failures") : t("Paused")}</Badge>}
          </div>
          {shown.description && <p className="text-sm text-muted-foreground">{shown.description}</p>}
          <p id="auto-page-meta" className="text-sm">{shown.paused || shown.health?.state === "paused" ? t("{trigger}. It does not run until you resume it.", { trigger: when(shown) })
            : shown.next?.length ? t("{trigger}. Next: {time}", { trigger: when(shown), time: fmtAt(shown.next[0]) }) : when(shown)}</p>
        </div>
        <Button id="auto-page-run" size="sm" disabled={!!shown.paused} onClick={() => runNow(shown.name)}><Play />{t("Run now")}</Button>
      </div>
      <div className="flex min-h-0 flex-1 flex-col [&_[data-slot=tabs-list]]:mx-0 [&_[data-slot=tabs-list]]:w-full [&_[role=tabpanel]]:px-0">{detailTabs}</div>
    </div>
  )

  return (
    <div className="mx-auto flex max-w-list flex-col gap-6 p-6">
      {page || <>
      <PageHeader title={t("Automations")} description={t("Run a saved brief by itself: on a schedule, on a commit or change, after another automation, on a web request or on GitHub activity. With Ask before building on, a run waits at its plan for you in the Inbox.")}
        actions={<>
          <DropdownMenu>
            <DropdownMenuTrigger render={<Button id="auto-more" size="icon-sm" variant="ghost" aria-label={t("More automation tools")}><MoreHorizontal /></Button>} />
            <DropdownMenuContent align="end" className="w-52">
              <DropdownMenuItem data-action="ci" onClick={() => (repo ? setCi(true) : onNeedRepo())}><Workflow />{t("Add a CI workflow…")}</DropdownMenuItem>
              <DropdownMenuItem data-action="health" onClick={() => setHealth(true)}><HeartPulse />{t("Health settings…")}</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
          <Button id="auto-describe" size="sm" variant="outline" onClick={() => (repo ? setDescribing(true) : onNeedRepo())}><MessageSquareText />{t("Describe it")}</Button>
          <Button id="auto-template" size="sm" variant="outline" onClick={() => (repo ? setPicking(true) : onNeedRepo())}><LayoutTemplate />{t("From template")}</Button>
          <Button id="auto-new" size="sm" onClick={() => newFrom()}><Plus />{t("New automation")}</Button>
        </>} />
      {list.length > 0 && <div className="flex flex-wrap items-center gap-2">
        <Input id="auto-search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Search name and brief")} aria-label={t("Search automations")} className="h-8 max-w-64" />
        <Select items={tl(STATES)} value={state} onValueChange={(v) => setState(String(v))}>
          <SelectTrigger id="auto-filter-state" size="sm" aria-label={t("Show automations that are")}><SelectValue /></SelectTrigger>
          <SelectContent>{STATES.map((x) => <SelectItem key={x.value} value={x.value}>{t(x.label)}</SelectItem>)}</SelectContent>
        </Select>
        <Select items={[{ value: "all", label: t("Every kind") }, ...tl(kinds)]} value={kindF} onValueChange={(v) => setKindF(String(v))}>
          <SelectTrigger id="auto-filter-kind" size="sm" aria-label={t("Kind of automation")}><SelectValue /></SelectTrigger>
          <SelectContent><SelectItem value="all">{t("Every kind")}</SelectItem>{kinds.map((k) => <SelectItem key={k.value} value={k.value}>{t(k.label)}</SelectItem>)}</SelectContent>
        </Select>
        {list.some((a) => a.kind === "after" && a.after) && <Button id="auto-chains-toggle" size="sm" variant="ghost" aria-expanded={chains} onClick={() => setChains(!chains)}>
          <Link2 />{t("Chains")}</Button>}
        {visible.length < list.length && <span id="auto-shown" className="text-xs text-muted-foreground">{t("{n} of {total}", { n: visible.length, total: list.length })}</span>}
      </div>}
      {chains && <div id="auto-chains" className="rounded-lg border bg-card p-4"><Suspense fallback={null}><Markdown text={"```mermaid\n" + chainGraph(list) + "\n```"} /></Suspense></div>}
      <div id="autos-list" className="overflow-hidden rounded-lg border bg-card">
        <SkeletonRows loading={!loaded} className="p-2" />
        {loadErr && <p id="autos-err" role="alert" className="px-6 py-8 text-center text-sm text-destructive">{t("Could not list the automations: {error}", { error: loadErr })}</p>}
        {loaded && !loadErr && list.length === 0 && (
          <div className="flex flex-col items-center gap-2 px-6 py-14 text-center">
            <Timer className="size-6 text-muted-foreground" />
            <p className="text-sm font-medium">{t("No automations yet")}</p>
            <p className="text-sm text-muted-foreground">{t("Add one, or start from a template.")}</p>
          </div>
        )}
        {loops.map((l) => (
          <div key={"loop:" + l.id} data-loop={l.id} className="auto-row flex items-center gap-4 border-b px-4 py-3 last:border-0">
            <span className="flex size-8 items-center justify-center rounded-md border bg-muted/60"><Repeat className="size-4 text-muted-foreground" /></span>
            <span className="flex min-w-0 flex-1 flex-col">
              <span className="flex items-center gap-2 text-sm font-medium">{l.title || l.id}<Badge variant="outline">{t("Chat loop")}</Badge></span>
              <span className="truncate text-xs text-muted-foreground">{l.every ? t("Every {n} min", { n: Math.round(l.every / 60) }) : t("Goal")} · {l.runs}/{l.max} · {l.prompt}</span>
            </span>
            <Button variant="ghost" size="sm" className="loop-stop" onClick={() => invoke("stop_loop", { id: l.id }).then(load, (e) => toastError(e, t("Could not stop it")))}><Square />{t("Stop")}</Button>
          </div>
        ))}
        {loaded && list.length > 0 && !visible.length && <p className="px-6 py-8 text-center text-sm text-muted-foreground">{t("No automation matches.")}</p>}
        {visible.length > 0 && <table id="autos-table" className="w-full table-fixed text-sm">
          <colgroup><col className="w-[28%]" /><col className="w-[24%]" /><col className="w-[18%]" /><col className="w-[12%]" /><col className="w-[9%]" /><col /></colgroup>
          <thead className="border-b bg-muted/40 text-xs text-muted-foreground">
            <tr>{SORTS.map(([k, label]) => (
              <th key={k} scope="col" aria-sort={sort.key === k ? (sort.desc ? "descending" : "ascending") : undefined} className="text-left font-medium">
                <button data-sort={k} onClick={() => setSort((x) => ({ key: k, desc: x.key === k ? !x.desc : k === "last" || k === "health" }))}
                  className={cn("inline-flex h-8 items-center gap-1 hover:text-foreground", k === "name" ? "pl-4" : "px-2")}>
                  {t(label)}{sort.key === k && (sort.desc ? <ArrowDown className="size-3" /> : <ArrowUp className="size-3" />)}</button>
              </th>))}
              <th scope="col"><span className="sr-only">{t("Actions")}</span></th></tr>
          </thead>
          <tbody>
        {[...visible].sort(bySort(sort)).map((a) => {
          const Icon = kindOf(a.kind)?.icon ?? Timer, last = a.stats?.last_event && a.stats.last && outcome({ ts: a.stats.last, ...a.stats.last_event })
          return (
            <tr key={a.name} data-name={a.name} className="auto-row border-b last:border-0 hover:bg-muted/30">
              <td className="py-2.5 pl-4">
                <button className="auto-open flex w-full min-w-0 items-center gap-3 text-left" onClick={() => open(a.name)}>
                  <span className="flex size-7 shrink-0 items-center justify-center rounded-md border bg-muted/60"><Icon className="size-3.5 text-muted-foreground" /></span>
                  <span className="flex min-w-0 flex-col">
                    <span className="flex min-w-0 items-center gap-2"><span className="an truncate font-medium">{a.name}</span>
                      {a.running && <Badge variant="secondary" className="auto-running">{t("Running")}</Badge>}
                      {a.ask && <Badge variant="outline" className="auto-asks">{t("Asks first")}</Badge>}</span>
                    <span className="truncate text-xs text-muted-foreground">{[base(a.repo || ""), a.description].filter(Boolean).join(" · ")}</span>
                  </span>
                </button>
              </td>
              <td data-col="trigger" className="px-2"><span className="auto-when block truncate text-muted-foreground" title={when(a)}>{when(a)}</span></td>
              <td data-col="next" className="truncate px-2 text-muted-foreground tabular-nums">{a.paused ? "—" : a.next?.length ? fmtAt(a.next[0]) : nextRun(a)}</td>
              <td data-col="last" className="px-2 whitespace-nowrap">{last
                ? <span className="flex items-center gap-1.5" title={fmtAt(a.stats!.last!)}><Badge variant={last[1]}>{t(last[0])}</Badge>
                    <span className="text-xs text-muted-foreground tabular-nums">{age(Date.parse(a.stats!.last!) / 1000)}</span></span>
                : <span className="text-muted-foreground">{t("Not yet")}</span>}</td>
              <td data-col="health" className="px-2">{a.health
                ? <Badge variant="destructive" className="auto-health" title={t("{n} failed runs in a row", { n: a.health.fails })}>{a.health.state === "paused" ? t("Stopped") : t("Failing")}</Badge>
                : a.paused ? <Badge variant="outline" className="auto-paused">{t("Paused")}</Badge> : <span className="text-muted-foreground">{t("Healthy")}</span>}</td>
              <td className="pr-2">
                <span className="flex items-center justify-end gap-0.5">
              {a.engine && <span className="mr-1 hidden items-center lg:flex" title={engineName(a.engine)}><Logo id={a.engine} tile={false} className="size-3.5" /></span>}
              <Button variant="ghost" size="icon-sm" className="auto-history" aria-label={t("Events of {name}", { name: a.name })} onClick={() => open(a.name, "events")}><History /></Button>
              <Button variant="ghost" size="icon-sm" className="auto-run" aria-label={t("Run {name} now", { name: a.name })} disabled={!!a.paused} onClick={() => runNow(a.name)}><Play /></Button>
              <DropdownMenu>
                <DropdownMenuTrigger render={<Button variant="ghost" size="icon-sm" className="auto-menu" aria-label={t("Actions for {name}", { name: a.name })}><MoreHorizontal /></Button>} />
                <DropdownMenuContent align="end" className="w-52">
                  <DropdownMenuItem data-action="page" onClick={() => { setHist([]); setDetail({ name: a.name, tab: "overview", page: true }) }}><Maximize2 />{t("Open as page")}</DropdownMenuItem>
                  <DropdownMenuItem data-action="edit" onClick={() => open(a.name, "config")}><Pencil />{t("Edit")}</DropdownMenuItem>
                  <DropdownMenuItem data-action="copy" onClick={() => copy(a)}><CopyPlus />{t("Duplicate")}</DropdownMenuItem>
                  <DropdownMenuItem data-action="improve" onClick={() => { setSavedProposal(false); setImproving(a) }}><Wand2 />{t("Review and improve…")}</DropdownMenuItem>
                  {a.paused
                    ? <DropdownMenuItem data-action="resume" onClick={() => setPaused(a.name, false)}><Play />{t("Resume")}</DropdownMenuItem>
                    : <DropdownMenuItem data-action="pause" onClick={() => setPaused(a.name, true)}><Pause />{t("Pause")}</DropdownMenuItem>}
                  <DropdownMenuItem variant="destructive" data-action="remove" onClick={() => setRemoving(a.name)}><Trash2 />{t("Remove")}</DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
                </span>
              </td>
            </tr>
          )
        })}
          </tbody>
        </table>}
      </div>
      </>}

      <ConfirmDialog id="auto-remove" open={!!removing} destructive title={t("Remove {name}?", { name: removing || "" })}
        description={t("Its brief, notes between runs, run history and dashboards are deleted. This cannot be undone.")
          + (list.some((a) => a.name === removing && a.kind === "cloud") ? " " + t("Its address stops working, and events that wait on our server are deleted.") : "")}
        confirm={t("Remove")} onCancel={() => setRemoving(null)} onConfirm={() => { const n = removing; setRemoving(null); if (n) remove(n) }} />
      <Sheet open={adding} onOpenChange={setAdding}>
        <SheetContent className="w-[460px] sm:max-w-[460px]">
          <SheetHeader className="border-b">
            <SheetTitle>{t("New automation")}</SheetTitle>
            <SheetDescription>{t("Runs in")} <span className="font-medium text-foreground">{base(repo)}</span>.</SheetDescription>
          </SheetHeader>
          <AutomationForm draft={draft} editing={false} repo={repo} projects={projects} engine={engine} others={list.map((a) => a.name)} home={home} cloud={!!cloud?.entitled} onChat={setupInChat}
            onSaved={(made) => { setAdding(false); load(); if (made) { setSetup(made); loadCloud() } }} onCancel={() => setAdding(false)} />
        </SheetContent>
      </Sheet>

      <Dialog open={picking} onOpenChange={setPicking}>
        <DialogContent id="auto-templates" className="sm:max-w-3xl">
          <DialogHeader>
            <DialogTitle>{t("New from template")}</DialogTitle>
            <DialogDescription>{t("A starting point you can change before saving. Each asks before building until you turn that off.")}</DialogDescription>
          </DialogHeader>
          <div className="grid max-h-[60vh] grid-cols-2 gap-2 overflow-y-auto">
            {[...shared, ...(TEMPLATES as Template[])].map((tpl) => {
              const Icon = kindOf(tpl.kind)?.icon ?? Timer
              return (
                <button key={(shared.includes(tpl) ? "team-" : "") + tpl.id} data-id={tpl.id} className="tpl flex items-start gap-3 rounded-lg border p-3 text-left hover:bg-muted/50" onClick={() => newFrom(tpl)}>
                  <Icon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                  <span className="flex min-w-0 flex-col gap-0.5"><span className="text-sm font-medium">{t(tpl.name)}{shared.includes(tpl) && <span className="font-normal text-muted-foreground"> · {t("from your team")}</span>}</span>
                    <span className="text-xs text-muted-foreground">{t(tpl.summary)}</span>
                    <span className="text-xs text-muted-foreground/80">{when({ name: tpl.id, kind: tpl.kind, schedule: tpl.schedule, event: tpl.trigger?.event as Automation["event"], label: tpl.trigger?.label, after: t("another automation"), on: tpl.trigger?.on as Automation["on"] })}</span></span>
                </button>
              )
            })}
          </div>
        </DialogContent>
      </Dialog>

      <Sheet open={!!detail && !detail.page} onOpenChange={(o) => { if (!o) setDetail(null) }}>
        <SheetContent id="auto-detail" className="w-[520px] sm:max-w-[520px]">
          <SheetHeader className="border-b pr-12">
            <SheetTitle className="flex items-center gap-2">{detail?.name}
              <Button id="auto-open-page" size="icon-xs" variant="ghost" className="ml-auto" aria-label={t("Open as page")} title={t("Open as page")}
                onClick={() => detail && setDetail({ ...detail, page: true })}><Maximize2 /></Button></SheetTitle>
            <SheetDescription>{shown ? `${when(shown)} · ${base(shown.repo || "")}` : ""}</SheetDescription>
          </SheetHeader>
          {!detail?.page && detailTabs}
        </SheetContent>
      </Sheet>

      <DescribeDialog open={describing} onOpenChange={setDescribing} repo={repo} engine={engine} home={home}
        onDraft={(d) => { setDescribing(false); setDraft(fromAgent(d)); setAdding(true) }} />
      <ImproveDialog automation={improving} engine={engine} home={home} saved={savedProposal} onClose={() => setImproving(null)}
        onAccept={(p) => {
          const a = improving!
          setImproving(null)
          propose(a, { brief: p.brief, description: p.description, ...(p.schedule ? { schedule: { text: p.schedule } } : {}) })
        }} />
      <CloudSetup a={(setup && list.find((a) => a.name === setup.name && a.kind === "cloud")) || null} secret={setup?.secret ?? null} onClose={() => setSetup(null)} onSaved={loadCloud} />
      <CiDialog open={ci} onOpenChange={setCi} repo={repo} home={home} />
      <HealthDialog open={health} onOpenChange={setHealth} home={home} />
      <Dialog open={!!rotating} onOpenChange={(o) => { if (!o) setRotating(null) }}>
        <DialogContent id="auto-rotate-dialog" className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{t("Rotate the webhook secret?")}</DialogTitle>
            <DialogDescription>{t("A new address replaces the old one at once: senders that use the old address get 404 until you give them the new one.")}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" size="sm" onClick={() => setRotating(null)}>{t("Cancel")}</Button>
            <Button id="auto-rotate-confirm" size="sm" onClick={() => rotate(rotating!)}>{t("Rotate")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}

type QaRunReport = Parameters<typeof QaStepList>[0]["r"] & { steps: { at?: number | null }[]; video?: QaVideoData | null }

/** A QA automation run's steps, and its video when the tester's browser filmed: a step seeks to its moment. */
function QaRun({ r }: { r: QaRunReport }) {
  const [seek, setSeek] = useState<{ ms: number; n: number }>()
  return <div className="flex flex-col gap-2">
    <QaStepList r={r} onStep={r.video ? (i) => setSeek({ ms: r.steps[i].at ?? 0, n: Date.now() }) : undefined} />
    {r.video && <QaVideo video={r.video} steps={r.steps as { pass: boolean; at?: number | null }[]} seek={seek} />}
  </div>
}
