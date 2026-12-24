import { lazy, memo, Suspense, useContext, useEffect, useMemo, useRef, useState } from "react"
import { SecretRunBar } from "@/components/secret-stop"
import { Contained } from "@/components/error-boundary"
import {
  ChevronDown, ChevronRight, CircleAlert, Clock, Coins, Copy, ExternalLink, FileSearch, FileText, GitCommitHorizontal, GitMerge, GitPullRequestArrow, GitPullRequestDraft,
  CircleCheck, CircleDashed, Trash2, Hammer, KeyRound, Layers, Loader2, MessageSquarePlus, MoreHorizontal, Network, Pause, Play, ShieldAlert, ShieldCheck, SkipForward, Square, Waypoints,
} from "lucide-react"
import { toast } from "sonner"
import { DeleteRunDialog } from "@/components/delete-run"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { SaveMergeRecord } from "@/components/save-merge-record"
import { Progress } from "@/components/ui/progress"
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { CheckChip, StatusBadge, StatusDot, statusText } from "@/components/status"
import { rowsOf, TranscriptRow, type AgentRecord, type Row } from "@/components/transcript"
import { Textarea } from "@/components/ui/textarea"
import { notifyQuestions, openQuestions, QuestionCard, questionThreads } from "@/components/question-card"
import { ReadyList } from "@/components/readiness"
import { PanelFeed } from "@/components/side-panels"
import { Markdown } from "@/components/markdown"
import { base, clock, duration, inDir, isLive, logMessage, repoOf, runName, runStats, tokens, usd } from "@/lib/format"
import { useStickyScroll } from "@/lib/sticky-scroll"
import { useRowWindow } from "@/lib/row-window"
import { invoke, openUrl, type Check, type Feature, type LogRecord, type ReadyCheck, type RunData } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { quoteLines, useSelectionQuote } from "@/lib/selection-quote"
import { relTo } from "@/components/artifacts-panel"
import { t, tn } from "@/lib/i18n"
import { keysOf } from "@/lib/shortcuts"
import { loadSettings } from "@/lib/settings"
import { RunReview, type Reviewer } from "@/views/pr-panels"
import { Late } from "@/components/ui/skeleton"
import { DeskCard } from "@/components/desk-view"
import { MergeCard } from "@/components/merge-card"
import { useDesk } from "@/lib/desk"
import { PrChip, prNumber } from "@/components/pr-chip"
import { OpenPrDialog } from "@/components/pr-dialog"
import { toastError, errorText } from "@/lib/errors"
import { useConfirm } from "@/components/confirm-dialog"

// the diff view and its syntax colors load when a diff is first opened
const DiffView = lazy(() => import("@/components/diff-view").then((m) => ({ default: m.DiffView })))

const STEPS = [
  { label: "Brief", icon: FileText },
  { label: "Plan", icon: Network },
  { label: "Build", icon: Hammer },
  { label: "Check", icon: ShieldCheck },
  { label: "Merge", icon: GitMerge },
]
/** Which step is working now (-1: nothing is), and how many are behind us. */
function progress(features: Feature[], status: string): { active: number; done: number } {
  if (status === "done") return { active: -1, done: 5 }
  if (status === "awaiting") return { active: -1, done: 2 }
  if (status !== "running" && status !== "merge_waiting") return { active: -1, done: 0 }  // failed, stopped: nothing is working
  const active = status === "merge_waiting" && !features.some((f) => ["validating", "building"].includes(f.status || "")) ? 4
    : features.some((f) => f.status === "validating") ? 3 : features.some((f) => f.status === "building") ? 2 : features.length ? 1 : 0
  return { active, done: active }
}

function Pipeline({ features, status }: { features: Feature[]; status: string }) {
  const { active, done } = progress(features, status)
  return (
    <ol className="flex items-center gap-2" id="stations">
      {STEPS.map((s, i) => {
        const isDone = i < done, isActive = i === active
        return (
          <li key={s.label} className="flex flex-1 items-center gap-2 last:flex-none">
            <div data-active={isActive || undefined} className={cn("st flex h-8 items-center gap-2 rounded-md border px-2.5 text-xs font-medium whitespace-nowrap",
              isDone && "border-brand/30 bg-brand/10 text-brand",
              isActive && "border-info/40 bg-info/10 text-info",
              !isDone && !isActive && "text-muted-foreground")}>
              <s.icon className={cn("size-3.5", isActive && "animate-pulse")} />{t(s.label)}
            </div>
            {i < STEPS.length - 1 && <div className={cn("h-px min-w-3 flex-1", i < done - 1 ? "bg-brand/40" : "bg-border")} />}
          </li>
        )
      })}
    </ol>
  )
}

function checkDetail(c: Check) {
  const p = c.params || {}
  if (c.kind === "tests_pass") return String(p.command ?? "")
  if (c.kind === "file_contains") return t("{path} contains \"{needle}\"", { path: String(p.path ?? ""), needle: String(p.needle ?? "") })
  const keys = Object.keys(p)
  return keys.length ? keys.map((k) => `${k}=${String(p[k])}`).join(" ") : ""
}

const LOG_TONE: Record<string, string> = {
  merged: "text-brand", run_done: "text-brand", judge: "text-chart-4", tool_call: "text-info", spawn: "text-info",
  plan_done: "text-warning", plan_start: "text-warning", warning: "text-warning", hidden_secret: "text-muted-foreground", question: "text-info", merge_waiting: "text-warning", merge_answer: "text-brand", run_paused: "text-warning", run_resumed: "text-brand", reasoning: "italic text-muted-foreground",
  usage: "text-muted-foreground", validation_failed: "text-destructive", feature_failed: "text-destructive", run_failed: "text-destructive", merge_conflict: "text-warning", replan: "text-warning",
}
// records keep their identity as the log grows, so only new lines render
/** The run's log in its box (`term`), drawn again only when it grows: the elapsed-time tick every second leaves its rows
 *  alone. Only the lines in view are drawn (`all`: every line, while find on the page reads them). */
const LogList = memo(function LogList({ log, newAt, term, all }: { log: LogRecord[]; newAt: number; term: React.RefObject<HTMLDivElement | null>; all: boolean }) {
  const { from, to, top, bottom } = useRowWindow(term, log.length, 20, { follow: true, all })
  // the box is drawn here: its ref is set before the window looks for it
  return <div id="term" ref={term} className="h-[420px] overflow-y-auto rounded-lg border bg-card py-2 font-mono text-xs">
    {top > 0 && <div aria-hidden className="log-room" style={{ height: top }} />}
    {log.slice(from, to).map((r, k) => { const i = from + k; return <Contained key={i}>
      {/* the New divider is part of its row, so the row's measured height counts it */}
      {i === newAt ? <div data-wi={i}>
        <div role="separator" aria-label={t("New messages")} className="new-divider mx-3 flex items-center gap-2 py-1 font-sans text-meta font-medium text-brand"><span className="h-px flex-1 bg-brand/40" />{t("New")}<span className="h-px flex-1 bg-brand/40" /></div>
        <LogLine r={r} />
      </div> : <LogLine r={r} i={i} />}</Contained> })}
    {bottom > 0 && <div aria-hidden className="log-room" style={{ height: bottom }} />}
  </div>
})

const LogLine = memo(function LogLine({ r, i }: { r: LogRecord; i?: number }) {
  return (
    <div data-wi={i} className={cn("ln flex gap-4 px-4 py-0.5 hover:bg-muted/40", "e-" + (r.event || "x"))}>
      <span className="shrink-0 text-muted-foreground">{(r.ts || "").slice(11, 19)}</span>
      <span className={cn("min-w-0 break-words whitespace-pre-wrap", LOG_TONE[r.event || ""])}>{logMessage(r)}</span>
    </div>
  )
})

function Panel({ title, action, children }: { title: string; action?: React.ReactNode; children: React.ReactNode }) {
  return (
    <section className="rounded-lg border bg-card">
      <header className="flex h-10 items-center justify-between border-b px-4">
        <h3 className="text-xs font-medium text-muted-foreground">{title}</h3>{action}
      </header>
      {children}
    </section>
  )
}

/** What must hold before a feature is built, and what shows it is done, with the checks that prove each. */
function FeatureDetail({ f }: { f: Feature }) {
  const pre = f.preconditions || [], exp = f.expected || []
  if (!pre.length && !exp.length) return null
  return (
    <div className="feature-detail grid gap-3 text-sm sm:grid-cols-2">
      {pre.length > 0 && <div className="preconditions">
        <h4 className="text-xs font-medium text-muted-foreground">{t("Before it starts")}</h4>
        <ul className="mt-1 flex list-disc flex-col gap-0.5 pl-4">{pre.map((p, i) => <li key={i}>{p}</li>)}</ul>
      </div>}
      {exp.length > 0 && <div className="expected">
        <h4 className="text-xs font-medium text-muted-foreground">{t("When it is done")}</h4>
        <ol className="mt-1 flex list-decimal flex-col gap-0.5 pl-4">{exp.map((e, i) => {
          const by = (f.checks || []).filter((c) => c.proves?.includes(i + 1)).map((c) => c.id || c.kind)
          return <li key={i}>{e}{by.length > 0 && <span className="proves ml-1.5 text-xs text-muted-foreground">· {t("proven by")} <span className="font-mono">{by.join(", ")}</span></span>}</li>
        })}</ol>
      </div>}
    </div>
  )
}

/** The validation contract's assertions, each with the checks that name it and whether one of them passed.
 *  A plan from before assertions has none: each feature's `expected` lines with their `proves` stand in. */
function coverage(data: RunData, features: Feature[]) {
  const checks = features.flatMap((f) => f.checks || [])
  const list = data.assertions?.length
    ? data.assertions.map((a) => ({ id: a.id, text: a.text, by: checks.filter((c) => c.assertions?.includes(a.id)) }))
    : features.flatMap((f) => (f.expected || []).map((text, i) => ({ id: `${f.id}.${i + 1}`, text, by: (f.checks || []).filter((c) => c.proves?.includes(i + 1)) })))
  return list.map((a) => ({ ...a, proven: a.by.some((c) => c.status === "pass") }))
}

/** Every feature that waits on `id`, directly or through another. */
function dependents(id: string, features: Feature[]): string[] {
  const out = new Set<string>([id])
  for (let grew = true; grew;) {
    grew = false
    for (const f of features) if (!out.has(f.id) && (f.deps || []).some((d) => out.has(d))) { out.add(f.id); grew = true }
  }
  out.delete(id)
  return [...out]
}

const AGENT = new Set(["agent_message", "reasoning", "tool_call", "tool_result", "question", "answer", "error"])

type Item = { part: number; agent: boolean; r: LogRecord | Row }

/** One feature's story: orchestrator steps as log lines, the worker's own work as a transcript, per attempt. Only the
 *  rows in view of the sheet are drawn, each in its part's box. */
const FeatureTranscript = memo(function FeatureTranscript({ records }: { records: LogRecord[] }) {
  const items = useMemo(() => {
    const parts: { attempt: number; agent: boolean; recs: LogRecord[] }[] = []
    let attempt = 0
    for (const r of records) {
      if (r.event === "spawn") attempt = Number(r.attempt || attempt + 1)
      if (r.event === "usage") continue
      const agent = AGENT.has(r.event || ""), last = parts[parts.length - 1]
      if (last && last.agent === agent && last.attempt === attempt) last.recs.push(r)
      else parts.push({ attempt, agent, recs: [r] })
    }
    return parts.flatMap((p, part): Item[] => p.agent ? rowsOf(p.recs as AgentRecord[]).map((r) => ({ part, agent: true, r })) : p.recs.map((r) => ({ part, agent: false, r })))
  }, [records])
  const list = useRef<HTMLDivElement>(null)
  const { from, to, top, bottom } = useRowWindow(list, items.length, 28)
  const groups: { part: number; agent: boolean; rows: { i: number; it: Item }[] }[] = []
  for (let i = from; i < to; i++) {
    const it = items[i], g = groups[groups.length - 1]
    if (g && g.part === it.part) g.rows.push({ i, it }); else groups.push({ part: it.part, agent: it.agent, rows: [{ i, it }] })
  }
  const edge = (i: number, d: number) => items[i + d]?.part !== items[i].part
  // the list is always drawn (the window finds it once); the room for undrawn rows is its padding, and a log box has a
  // ring and its rows the padding, so every drawn row sits where the row heights put it
  return (
    <div id="feature-transcript" ref={list} className="flex flex-col gap-3" style={{ paddingTop: top, paddingBottom: bottom }}>
      {!items.length && <p className="text-sm text-muted-foreground">{t("Nothing yet")}</p>}
      {groups.map((g) => g.agent ? (
        <div key={g.part} className="flex flex-col gap-2">{g.rows.map(({ i, it }) => <Contained key={i}><div data-wi={i}><TranscriptRow r={it.r as Row} /></div></Contained>)}</div>
      ) : (
        <div key={g.part} className="rounded-md bg-card font-mono text-xs ring-1 ring-border">
          {g.rows.map(({ i, it }) => <div key={i} data-wi={i} className={cn(edge(i, -1) && "pt-1.5", edge(i, 1) && "pb-1.5")}><LogLine r={it.r as LogRecord} /></div>)}
        </div>
      ))}
    </div>
  )
})

/** What the run kept of a check (its full output) or a user test (a screenshot), opened from the run view. */
type Evidence = { title: string; path: string; image?: string }

function EvidenceDialog({ space, ev, onClose }: { space: string; ev: Evidence | null; onClose: () => void }) {
  const [text, setText] = useState(""), [err, setErr] = useState("")
  useEffect(() => {
    setText(""); setErr("")
    if (!ev || ev.image) return
    const root = space + "/evidence", path = relTo(ev.path, root)
    if (path === null || !inDir(ev.path, root)) { setErr(t("This output is not in the run's evidence folder.")); return }
    invoke<string>("read_file", { root, path }).then(setText, (e) => setErr(errorText(e)))
  }, [space, ev])
  return (
    <Dialog open={!!ev} onOpenChange={(o) => !o && onClose()}>
      <DialogContent id="evidence-dialog" className="sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>{ev?.title}</DialogTitle>
          <DialogDescription className="truncate font-mono text-xs">{ev?.path}</DialogDescription>
        </DialogHeader>
        {ev?.image ? <img src={ev.image} alt={ev.title} className="max-h-[70vh] w-full rounded-md border object-contain" />
          : err ? <p className="text-sm text-destructive">{err}</p>
          : <pre id="evidence-text" tabIndex={0} className="max-h-[60vh] overflow-auto rounded-md border bg-muted/40 p-3 font-mono text-xs whitespace-pre-wrap">{text || t("Loading…")}</pre>}
      </DialogContent>
    </Dialog>
  )
}

/** Thumbnails of the screenshots a user test kept; a click opens one full size. */
function Screenshots({ space, paths, names = {}, onOpen }: { space: string; paths: string[]; names?: Record<string, string>; onOpen: (ev: Evidence) => void }) {
  const [urls, setUrls] = useState<Record<string, string>>({})
  useEffect(() => {
    let live = true
    for (const p of paths) invoke<string>("read_evidence_image", { space, path: p })
      .then((u) => live && setUrls((x) => ({ ...x, [p]: u })), () => {})
    return () => { live = false }
  }, [space, paths])
  return (
    <div className="shots flex flex-wrap gap-2 pt-1">
      {paths.filter((p) => urls[p]).map((p) => (
        <button key={p} className="shot overflow-hidden rounded-md border hover:border-brand" title={names[p]} aria-label={t("Open screenshot {name}", { name: names[p] || base(p) })}
          onClick={() => onOpen({ title: names[p] || t("Screenshot {name}", { name: base(p) }), path: p, image: urls[p] })}>
          <img src={urls[p]} alt="" className="h-16 w-24 object-cover" />
        </button>
      ))}
    </div>
  )
}

type UserTestResult = { scenario: string; ok: boolean | null; evidence: string; why?: string }   // ok null: not tried; why: the app's reason
type AppUsed = { app: string; own: boolean; acts: number; skipped: number }
type AppPicture = { scenario: number; path: string; note: string }

/** One stage's user test: each scenario passed, failed or was not tried; the apps the tester used; its pictures. */
function UserTest({ space, ut, onOpen }: { space: string; ut: LogRecord; onOpen: (ev: Evidence) => void }) {
  const pictures = useMemo(() => {
    const all = (ut.pictures as AppPicture[]) || []
    return { paths: all.map((p) => p.path), names: Object.fromEntries(all.map((p) => [p.path, t("Scenario {n}", { n: p.scenario }) + (p.note ? ": " + p.note : "")])) }
  }, [ut.pictures])
  const shots = (ut.screenshots as string[]) || [], apps = ut.apps as AppUsed[] | undefined   // apps: this project lets testers use apps
  return (
    <div className="user-tests flex flex-col gap-1 border-b px-4 py-2 text-xs">
      {((ut.results as UserTestResult[]) || []).map((r, i) => {
        const untried = !!ut.skipped || r.ok === null
        return (
          <div key={i} className="utest flex gap-2" data-ok={String(r.ok)}>
            <span className={cn("w-14 shrink-0 font-medium", untried ? "text-muted-foreground" : r.ok ? "text-brand" : "text-destructive")}>
              {untried ? t("Not tried") : r.ok ? t("Passed") : t("Failed")}</span>
            <span className="min-w-0 flex-1"><span>{r.scenario}</span>{r.why && <span className="utest-why block">{r.why}</span>}<span className="block text-muted-foreground">{r.evidence}</span></span>
          </div>
        )
      })}
      {!!ut.no_apps && <p className="utest-no-apps text-muted-foreground">{t("The tester could use no apps: {why}", { why: String(ut.no_apps) })}</p>}
      {!!ut.no_pictures && <p className="utest-no-pictures text-muted-foreground">{String(ut.no_pictures)}</p>}
      {!!apps?.length && <ul className="utest-apps text-muted-foreground" aria-label={t("Apps the tester used")}>{apps.map((a, i) => (
        <li key={i}>{a.own ? t("{app}, built by this run", { app: a.app }) : a.app}{" · "}{tn(a.acts, "{n} act", "{n} acts")}{a.skipped ? " · " + t("{n} skipped", { n: a.skipped }) : ""}</li>))}</ul>}
      {pictures.paths.length > 0 && <div className="utest-pictures"><p className="text-muted-foreground">{t("Pictures taken by Practorum")}</p>
        <Screenshots space={space} paths={pictures.paths} names={pictures.names} onOpen={onOpen} /></div>}
      {shots.length > 0 && <>{apps && <p className="utest-by-tester text-muted-foreground">{t("Pictures saved by the tester")}</p>}
        <Screenshots space={space} paths={shots} onOpen={onOpen} /></>}
    </div>
  )
}

const OutputButton = ({ title, path, onOpen }: { title: string; path: string; onOpen: (ev: Evidence) => void }) => (
  <Button variant="ghost" size="xs" className="check-output shrink-0" aria-label={t("Output of {name}", { name: title })} onClick={() => onOpen({ title: t("Output of {name}", { name: title }), path })}>
    <FileText />{t("Output")}
  </Button>
)

function FeatureSheet({ f, log, onClose, features, live, onSkip, onOpen }: { f: Feature | null; log: LogRecord[]; onClose: () => void
  features: Feature[]; live: boolean; onSkip: (id: string) => Promise<boolean>; onOpen: (ev: Evidence) => void }) {
  const [confirm, setConfirm] = useState(false), [asked, setAsked] = useState<string[]>([])
  useEffect(() => setConfirm(false), [f?.id])
  const mine = useMemo(() => f ? log.filter((r) => r.feature === f.id) : [], [f?.id, log])   // eslint-disable-line react-hooks/exhaustive-deps
  const skipped = mine.find((r) => r.event === "feature_skipped")
  const also = f ? dependents(f.id, features).filter((d) => !["validated", "skipped"].includes(features.find((x) => x.id === d)?.status || "")) : []
  const canSkip = !!f && live && !skipped && !["validated", "skipped"].includes(f.status || "")
  const attempts = mine.filter((r) => r.event === "spawn").length
  const box = [...mine].reverse().find((r) => r.event === "worker_start")?.sandbox
  const skipAlso = t("Skip {id} and what waits on it: {list}? A build of it in progress finishes and is dropped, never merged.", { id: f?.id || "" }).split("{list}")
  return (
    <Sheet open={!!f} onOpenChange={(o) => !o && onClose()}>
      <SheetContent className="w-[560px] sm:max-w-[560px]">
        {f && <>
          <SheetHeader className="border-b">
            <div className="flex items-center gap-2"><span className="font-mono text-xs text-muted-foreground">{f.id}</span><StatusBadge status={f.status || "pending"} /></div>
            <SheetTitle className="text-base">{f.description || f.id}</SheetTitle>
            <SheetDescription>{t("This feature is built in its own worktree. It merges only when every check passes.")}</SheetDescription>
          </SheetHeader>
          <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-4 pb-4">
            {skipped && <p id="feature-skipped" className="text-sm text-muted-foreground">
              {skipped.because ? t("Skipped: it waits on {feature}, which was skipped.", { feature: String(skipped.because) }) : t("Skipped by you. It is not built or merged.")}</p>}
            {canSkip && (asked.includes(f.id) ? <p id="skip-asked" className="text-sm text-muted-foreground">{t("Skipping after the builds in progress finish.")}</p>
              : confirm ? (
                <div id="skip-confirm" className="flex flex-col gap-2 rounded-md border border-warning/30 bg-warning/5 p-3 text-sm">
                  <p>{also.length ? <>{skipAlso[0]}<span className="font-mono text-xs">{also.join(", ")}</span>{skipAlso[1]}</> : t("Skip {id}? A build of it in progress finishes and is dropped, never merged.", { id: f.id })}</p>
                  <div className="flex gap-2">
                    <Button id="skip-yes" size="sm" variant="destructive" onClick={async () => { if (await onSkip(f.id)) setAsked((a) => [...a, f.id]); setConfirm(false) }}>{t("Skip")}</Button>
                    <Button size="sm" variant="ghost" onClick={() => setConfirm(false)}>{t("Cancel")}</Button>
                  </div>
                </div>
              ) : <Button id="skip-feature" size="sm" variant="outline" className="self-start" onClick={() => setConfirm(true)}><SkipForward />{t("Skip this feature")}</Button>)}
            <FeatureDetail f={f} />
            <div className="flex flex-col gap-2">
              <h4 className="text-xs font-medium text-muted-foreground">{t("Checks")}</h4>
              <div className="overflow-hidden rounded-md border">
                {(f.checks || []).length === 0 && <p className="px-3 py-2.5 text-sm text-muted-foreground">{t("No checks")}</p>}
                {(f.checks || []).map((c, i) => (
                  <div key={c.id || i} className="flex items-center gap-3 border-b px-3 py-2.5 last:border-0">
                    <CheckChip id={c.id || c.kind} status={c.status} />
                    <div className="flex min-w-0 flex-1 flex-col">
                      <span className="text-sm">{c.kind.replace(/_/g, " ")}</span>
                      {checkDetail(c) && <span className="truncate font-mono text-xs text-muted-foreground" title={checkDetail(c)}>{checkDetail(c)}</span>}
                    </div>
                    {c.log && <OutputButton title={c.id || c.kind} path={c.log} onOpen={onOpen} />}
                    <span className="text-xs text-muted-foreground">{c.status === "pass" ? t("Passed") : c.status === "fail" ? t("Failed") : t("Waiting")}</span>
                  </div>
                ))}
              </div>
            </div>
            <dl className="grid grid-cols-[110px_1fr] gap-y-2.5 text-sm">
              <dt className="text-muted-foreground">{t("Attempts")}</dt><dd>{attempts || "—"}</dd>
              <dt className="text-muted-foreground">{t("Sandbox")}</dt>
              <dd id="feature-sandbox">{box ? t("Sandboxed ({name})", { name: String(box) }) : box === "" ? t("Not sandboxed") : "—"}</dd>
              <dt className="text-muted-foreground">{t("Commit")}</dt><dd className="font-mono text-xs leading-5">{f.commit_id || "—"}</dd>
            </dl>
            <div className="flex flex-col gap-2">
              <h4 className="text-xs font-medium text-muted-foreground">{t("Transcript")}</h4>
              <FeatureTranscript records={mine} />
            </div>
          </div>
        </>}
      </SheetContent>
    </Sheet>
  )
}

/** What the run merged: from the base its first worker started on to the head after its last merge. */
function RunChanges({ space, log, onSend }: { space: string; log: LogRecord[]; onSend: (brief: string) => void }) {
  const from = String(log.find((r) => r.event === "worker_start")?.base || "")
  const to = String([...log].reverse().find((r) => r.event === "merged" && r.head)?.head || "")
  const [d, setD] = useState<{ diff: string; truncated: boolean; generated?: string[] } | null>(null), [err, setErr] = useState("")
  useEffect(() => {
    if (!from || !to) return
    let live = true
    invoke<{ diff: string; truncated: boolean; generated?: string[] }>("git_diff", { cwd: repoOf(space), from, to })
      .then((x) => live && setD(x), (e) => live && setErr(errorText(e)))
    return () => { live = false }
  }, [space, from, to])
  if (!from || !to) return <p className="rounded-lg border bg-card p-6 text-center text-sm text-muted-foreground">{t("Nothing is merged yet.")}</p>
  if (err) return <p className="rounded-lg border bg-card p-6 text-sm text-destructive">{err}</p>
  const loading = <Late><p className="p-6 text-center text-sm text-muted-foreground"><Loader2 className="mr-2 inline size-4 animate-spin" />{t("Loading changes…")}</p></Late>
  if (!d) return loading
  return <Suspense fallback={loading}><DiffView diff={d.diff} truncated={d.truncated} generated={d.generated} empty={t("The merged features changed no files.")} scope={space}
    lines={(path, start, end) => invoke<string[]>("git_file_lines", { cwd: repoOf(space), rev: to, path, start, end })}
    onSend={onSend} sendLabel={t("Fix in a new run")} intro="Review of the previous run's changes. Fix these points:" /></Suspense>
}

type Note = { feature: string; kind: string; text: string; key?: string; acked?: boolean }

/** A run stopped at its step cap: the steps it used still count, so it resumes only with a higher cap (prefilled:
 *  half as many again, at least 10 more; the core takes more than the steps used, at most 1000 more). */
function RaiseSteps({ cap, used, value, setValue, busy, onResume }: { cap: number; used: number; value: string
  setValue: (v: string) => void; busy: boolean; onResume: (steps: number) => void }) {
  const most = used + 1000
  const shown = value || String(Math.min(most, Math.max(cap, used) + Math.max(10, Math.ceil(cap / 2))))
  const n = Number(shown), ok = Number.isInteger(n) && n > used && n <= most
  return (
    <div id="raise-steps" className="flex shrink-0 items-center gap-2">
      <Input id="raise-steps-value" type="number" min={used + 1} max={most} value={shown} onChange={(e) => setValue(e.target.value)}
        aria-label={t("New step cap")} className="h-8 w-20 font-mono text-xs" />
      <Button id="raise-steps-resume" size="sm" variant="outline" disabled={busy || !ok} title={ok ? undefined : t("More than the {n} steps used, at most {most}", { n: used, most })}
        onClick={() => onResume(n)}>{busy ? <Loader2 className="animate-spin" /> : <Play />}{t("Raise the step cap and resume")}</Button>
    </div>
  )
}

export type RunActions = {
  stop: () => Promise<void>; pause: () => Promise<void>; resume: (proceed?: boolean, steps?: number) => Promise<void>; wake: () => Promise<void>; openPr: (draft?: boolean, base?: string) => Promise<void>
  revise: (feedback: string) => Promise<boolean>; followUp: (brief: string) => void
  decide: (cmd: "approve_run" | "reject_run") => void
  refresh: () => Promise<void>   // read the run again now
  follow: () => void   // the engine started again (the last note acknowledged): read the run until it moves on
}

/** wave 4: go on with a run as a track (its brief the goal, the run its first work), then stop the run if it still
 *  works: one the track refuses keeps running. */
async function continueAsTrack(space: string, status: string) {
  try {
    const w = await invoke<{ id: string }>("track_from_run", { space, engine: loadSettings().engine || "claude-code" })
    if (isLive(status) || status === "awaiting") await invoke("stop_run", { space })
    dispatchEvent(new CustomEvent("practorum:open-track", { detail: w.id }))
    toast.success(t("The run goes on as a track: send the lead agent a message to begin"))
  } catch (e) { toastError(e, t("Could not make the track")) }
}

export function RunView({ data, visible, prUrl, actions, reviewer, home = "", finding = false }: {
  data: RunData; visible: boolean; prUrl?: string; actions: RunActions; reviewer?: Reviewer; home?: string
  finding?: boolean   // find on the page is open: the log draws every line for it
}) {
  const [reviewing, setReviewing] = useState(false), [deleting, setDeleting] = useState(false)
  const feed = useContext(PanelFeed)
  useEffect(() => { if (visible) feed("run:" + data.space, (data.log || []) as AgentRecord[]) }, [feed, visible, data.space, data.log])
  const [tab, setTab] = useState("contract")
  const [openId, setOpenId] = useState<string | null>(null)
  const [revising, setRevising] = useState<string | null>(null), [sending, setSending] = useState(false)  // "Request changes" text
  const [stopping, setStopping] = useState(false), [opening, setOpening] = useState(false), [resuming, setResuming] = useState(false)
  const [askReject, rejectDialog] = useConfirm("reject-confirm")
  const [newCap, setNewCap] = useState("")   // "Raise the step cap and resume": "" shows the suggested cap
  const resumeNow = async (steps?: number) => { setResuming(true); await actions.resume(false, steps); setResuming(false) }
  // as a chat's Stop: with the setting on (the default), the first Esc or click only asks; builds in progress are lost
  const [stopArmed, setStopArmed] = useState(false)
  async function stop() {
    if (!stopArmed && loadSettings().confirmStop !== false) { setStopArmed(true); toast(keysOf("stop") ? t("Press {keys} again or click Stop to stop the run", { keys: keysOf("stop") }) : t("Click Stop again to stop the run")); return }
    setStopArmed(false); setStopping(true); await actions.stop(); setStopping(false)
  }
  useEffect(() => { if (!stopArmed) return; const t = setTimeout(() => setStopArmed(false), 3000); return () => clearTimeout(t) }, [stopArmed])
  const stopRef = useRef(stop); stopRef.current = stop
  const live = isLive(data.status)
  useEffect(() => {   // Esc from the app shell
    if (!visible || !live) return
    const h = () => stopRef.current()
    addEventListener("practorum:stop-run", h); return () => removeEventListener("practorum:stop-run", h)
  }, [visible, live])
  const [pickBase, setPickBase] = useState(false)   // Push & open PR on…: the base this run's PR merges into
  const [now, setNow] = useState(Date.now())
  const [answered, setAnswered] = useState<string[]>([])  // sent; hidden until the agent's answer record arrives
  const [evidence, setEvidence] = useState<Evidence | null>(null)
  const term = useRef<HTMLDivElement>(null)
  const features = Array.isArray(data.features) ? data.features : []
  const log = data.log || []
  const status = data.status || "unknown"
  const merges = data.merges || [], [mergesSaid, setMergesSaid] = useState(0)   // counted here: the engine may take an answer before a refresh shows it
  const working = status === "running" || status === "merge_waiting"   // the engine builds, or waits for a yes to merge
  const inApps = useDesk().filter((r) => r.job && r.of?.kind === "run" && r.of.space === data.space)   // its tester uses apps now
  useStickyScroll(term, log.length, visible && tab === "log")
  // where the unread log starts (04-016): as far as it was read when the run opened; marked while the log shows with focus
  const [readFrom, setReadFrom] = useState<{ space: string; at: number | null } | null>(null)
  useEffect(() => { let live = true; invoke<number | null>("run_read_at", { space: data.space }).then((at) => { if (live) setReadFrom({ space: data.space, at: typeof at === "number" ? at : null }) }, () => {}); return () => { live = false } }, [data.space])
  const newAt = readFrom?.space === data.space && readFrom.at != null && readFrom.at < log.length ? readFrom.at : -1
  const readTo = useRef<{ space: string; at: number }>({ space: "", at: 0 })
  useEffect(() => {
    if (!visible || tab !== "log") return
    const mark = () => {
      if (document.visibilityState !== "visible" || !document.hasFocus()) return
      if (readTo.current.space === data.space && readTo.current.at >= log.length) return
      readTo.current = { space: data.space, at: log.length }
      invoke("mark_read", { space: data.space, at: log.length }).catch(() => {})
    }
    const timer = setTimeout(mark, 800)
    addEventListener("focus", mark); document.addEventListener("visibilitychange", mark)
    return () => { clearTimeout(timer); removeEventListener("focus", mark); document.removeEventListener("visibilitychange", mark) }
  }, [visible, tab, data.space, log.length])
  useEffect(() => {  // the elapsed time ticks while the run works
    if (!working) return
    const timer = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(timer)
  }, [working])
  const stats = runStats(log, working, now)
  const questions = working ? openQuestions(log).filter((q) => !answered.includes(q.id)) : []
  // the run's question thread: what came since each was asked, and the answered ones as one line each (04-015)
  const threads = working ? questionThreads(log) : []
  const since = (id: string) => threads.find((x) => x.q.id === id)?.since || 0
  const replied = threads.filter((x) => x.answer !== undefined).slice(-3)
  const firstOpen = questions[0]?.id
  useEffect(() => {   // open on the first question still waiting, when the run opens or a new one arrives
    if (visible && firstOpen) document.querySelector<HTMLElement>(`.question-card[data-id="${CSS.escape(firstOpen)}"]`)?.scrollIntoView({ block: "nearest" })
  }, [visible, firstOpen])
  useEffect(() => { notifyQuestions(questions, { space: data.space }) })
  async function answer(id: string, text: string) {
    try { await invoke("answer_question", { space: data.space, id, text }); setAnswered((a) => [...a, id]) }
    catch (e) { toast.error(t("Could not send the answer: {error}", { error: errorText(e) })) }
  }

  const last = (event: string, m?: string) => [...log].reverse().find((r) => r.event === event && (m === undefined || (r.milestone || "") === m))
  const cmds = [...new Set(features.flatMap((f) => (f.checks || []).filter((c) => c.kind === "tests_pass").map((c) => String((c.params || {}).command || "")))
    .concat(((last("plan_ready")?.commands as string[]) || []).map(String)))]  // plan_ready also has the whole-repo checks
  const userTests = Object.entries((last("plan_ready")?.user_tests as Record<string, string[]>) || {})  // the plan's scenarios per milestone
  const grouped = features.some((f) => f.milestone)
  const groups = [...new Set(features.map((f) => f.milestone || ""))].map((m) => ({ m, fs: features.filter((f) => (f.milestone || "") === m) }))
  const acking = status === "acknowledge"   // every feature landed; left-undone notes wait for the user
  const notes = status === "done" || acking ? ((last(acking ? "notes_pending" : "run_done")?.notes as Note[]) || []) : []
  const [acked, setAcked] = useState<string[]>([])   // sent; shown as acknowledged until the run moves on
  async function acknowledge(key: string) {
    try {
      const resumed = await invoke<boolean>("ack_note", { space: data.space, key, homeOverride: home })
      setAcked((a) => [...a, key])
      if (resumed) { toast.success(t("Every note is acknowledged: the run finishes")); actions.follow() }
    } catch (e) { toast.error(t("Could not acknowledge: {error}", { error: errorText(e) })) }
  }
  // the steps the engine kept in the run (a resume goes on counting them); a run from an older engine: counted here
  const steps = data.limits?.used_steps ?? log.filter((r) => r.event === "spawn").length + (log.some((r) => r.event === "plan_done") ? 1 : 0)
  const cap = data.limits?.budget_steps || Math.max(1, features.length * 3)
  // the run stopped at its step cap: a resume needs a higher one
  const stepCapped = status === "failed" && String(last("run_failed")?.reason || "").startsWith("step budget exceeded")
  const assertions = coverage(data, features), proven = assertions.filter((a) => a.proven).length
  const ready = last("readiness")
  // the run stopped at a readiness gate that blocked: resuming may pass it ("Build anyway")
  const gateBlocked = status === "failed" && !!ready && !ready.ok && ready.mode === "block"
    && String(last("run_failed")?.reason || "").startsWith("not ready to build")
  async function skip(id: string) {
    try { await invoke("skip_feature", { space: data.space, feature: id }); return true }
    catch (e) { toast.error(t("Could not skip: {error}", { error: errorText(e) })); return false }
  }
  const merged = log.filter((r) => r.event === "merged")
  // a tool that refused the certificate of a hidden secret's host: said once for each, also after a resume
  const refused = [...new Set(log.filter((r) => r.event === "hidden_secret" && r.status === "refused").map(logMessage))]
  const sessions = (data.tree && data.tree.sessions) || {}
  const ids = Object.keys(sessions).sort((a, b) => (sessions[a].role === "orchestrator" ? 0 : 1) - (sessions[b].role === "orchestrator" ? 0 : 1))
  const featureStatus = (title?: string) => features.find((f) => f.id === title)?.status
  const awaiting = status === "awaiting"
  const quote = useSelectionQuote(awaiting, ".plan-detail", undefined, true)  // plan text selected for a comment, across features too
  /** Add to the request-changes box and put the caret at its end, where the note goes. */
  function addToRevision(text: string) {
    setRevising((t) => `${t ? t.trimEnd() + "\n" : ""}${text}`)
    requestAnimationFrame(() => {
      const t = document.getElementById("revise-text") as HTMLTextAreaElement | null
      if (t) { t.focus(); t.setSelectionRange(t.value.length, t.value.length) }
    })
  }
  const pauseRec = [...log].reverse().find((r) => r.event === "run_paused" || r.event === "run_resumed")
  const waiting = pauseRec?.event === "run_paused"   // the engine waits now; else a Pause waits for the builds in flight
  const byUser = !waiting || pauseRec?.reason === "paused by you"
  const stepsText = t("{steps} / {cap} steps", { cap }).split("{steps}")

  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5 p-6">
      <div className="flex flex-col gap-3">
        <div className="flex items-start gap-3">
          <div className="flex min-w-0 flex-1 items-center gap-2.5">
            <h1 id="run-title" className="truncate text-page font-semibold tracking-tight" title={base(data.space)}>{runName(data)}</h1>
            <StatusBadge status={status} id="run-badge" />
            {data.olderEngine && live && (
              <span id="run-older-engine" role="status" className="truncate text-xs text-warning" title={t("It keeps working as it started. A new run uses the new engine.")}>{t("Started by an older engine")}</span>)}
          </div>
          <div id="run-stats" className="hidden items-center gap-3 text-xs text-muted-foreground sm:flex">
            {stats.elapsedMs > 0 && <span className="flex items-center gap-1" title={t("Time from the first to the last record")}><Clock className="size-3.5" />{duration(stats.elapsedMs)}</span>}
            {stats.tokens > 0 && <span className="flex items-center gap-1" title={t("Tokens read and written by the agents, cached reads included")}>
              <Coins className="size-3.5" />{t("{n} tokens", { n: tokens(stats.tokens) })}{stats.costUsd !== null && <> · ≈{usd(stats.costUsd)}</>}
              {data.budgetUsd ? <span id="run-cost-cap"> {t("of {cap}", { cap: usd(data.budgetUsd) })}</span> : null}
            </span>}
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {prUrl && prNumber(prUrl) > 0 && <PrChip repo={repoOf(data.space)} number={prNumber(prUrl)} />}
            {prUrl && (
              <a id="pr-link" href={prUrl} onClick={(e) => { e.preventDefault(); openUrl(prUrl) }}
                className="flex max-w-64 items-center gap-1.5 truncate text-xs text-brand hover:underline">
                <ExternalLink className="size-3.5 shrink-0" /><span className="truncate">{prUrl}</span>
              </a>
            )}
            {working && (
              <Button id="pause" variant="outline" size="sm" title={t("Let the builds in progress finish, then start no new ones until you resume")}
                onClick={() => actions.pause()}><Pause />{t("Pause")}</Button>
            )}
            {status === "paused" && (
              <Button id="unpause" variant="outline" size="sm" onClick={() => actions.wake()}><Play />{t("Resume")}</Button>
            )}
            {live && (
              <Button id="stop" variant="destructive" size="sm" disabled={stopping} onClick={() => stop()}>
                {stopping ? <Loader2 className="animate-spin" /> : <Square className="fill-current" />}{stopping ? t("Stopping…") : stopArmed ? t("Stop the run?") : t("Stop")}
              </Button>
            )}
            {(status === "stopped" || status === "failed") && (
              <Button id="resume" size="sm" variant="outline" disabled={resuming} title={t("Keep what is merged and build the rest again")}
                onClick={() => stepCapped ? document.getElementById("raise-steps-value")?.focus() : resumeNow()}>
                {resuming ? <Loader2 className="animate-spin" /> : <Play />}{resuming ? t("Resuming…") : t("Resume")}
              </Button>
            )}
            {status === "done" && reviewer && (
              <Button id="review-run" size="sm" variant="outline" title={t("Read everything the run merged, with a guided tour, before its PR")} onClick={() => setReviewing(true)}>
                <FileSearch />{t("Review changes")}</Button>
            )}
            {status === "done" && reviewer && <RunReview open={reviewing} onOpenChange={setReviewing} space={data.space} log={log}
              title={(data.brief || "").trim().split("\n")[0].slice(0, 200)} reviewer={reviewer} home={home} onOpenPr={() => actions.openPr()} />}
            {status === "done" && (
              <div className="flex">
                <Button id="open-pr" size="sm" className="rounded-r-none" disabled={opening}
                  onClick={async () => { setOpening(true); await actions.openPr(); setOpening(false) }}>
                  {opening ? <Loader2 className="animate-spin" /> : <GitPullRequestArrow />}{opening ? t("Opening PR…") : t("Push & open PR")}
                </Button>
                <DropdownMenu>
                  <DropdownMenuTrigger render={<Button id="open-pr-more" size="icon-sm" className="rounded-l-none border-l border-l-black/20" disabled={opening} aria-label={t("More PR options")}><ChevronDown /></Button>} />
                  <DropdownMenuContent align="end" className="w-52">
                    <DropdownMenuItem id="open-pr-draft" onClick={async () => { setOpening(true); await actions.openPr(true); setOpening(false) }}>
                      <GitPullRequestDraft />{t("Push & open draft PR")}
                    </DropdownMenuItem>
                    <DropdownMenuItem id="open-pr-base" onClick={() => setPickBase(true)}><Layers />{t("Push & open PR on…")}</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
                <OpenPrDialog open={pickBase} onOpenChange={setPickBase} cwd={repoOf(data.space)} onOpened={() => {}}
                  onCreate={async (base, draft) => { setOpening(true); await actions.openPr(draft, base); setOpening(false) }} />
              </div>
            )}
            <DropdownMenu>
              <DropdownMenuTrigger render={<Button variant="outline" size="icon-sm" aria-label={t("More actions")}><MoreHorizontal /></Button>} />
              <DropdownMenuContent align="end" className="w-48">
                <DropdownMenuItem onClick={() => navigator.clipboard.writeText(data.space).then(() => toast.success(t("Run path copied")))}><Copy />{t("Copy run path")}</DropdownMenuItem>
                <DropdownMenuItem onClick={() => navigator.clipboard.writeText(data.brief || "").then(() => toast.success(t("Brief copied")))}><FileText />{t("Copy brief")}</DropdownMenuItem>
                {data.brief && <DropdownMenuItem id="run-to-track" onClick={() => continueAsTrack(data.space, data.status)}><Waypoints />{t("Start a track from this run")}</DropdownMenuItem>}
                <SaveMergeRecord space={data.space} />
                <DropdownMenuItem id="run-delete-item" variant="destructive" disabled={live} onClick={() => setDeleting(true)}><Trash2 />{t("Delete…")}</DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </div>
        {data.brief && <p id="run-brief" className="max-w-3xl text-sm leading-relaxed whitespace-pre-wrap text-muted-foreground">{data.brief}</p>}
      </div>

      {replied.map(({ q, answer: a, since: n }) => (
        <div key={q.id} className="question-answered flex items-center gap-2 rounded-md border px-3 py-1.5 text-xs" data-id={q.id}>
          <CircleCheck className="size-3.5 shrink-0 text-brand" aria-hidden />
          <span className="min-w-0 flex-1 truncate">{q.text || q.tool}</span>
          <span className="question-summary shrink-0 text-muted-foreground">{tn(n, "Answered “{answer}” · {n} message since", "Answered “{answer}” · {n} messages since", { answer: (a || "").slice(0, 60) })}</span>
        </div>
      ))}
      {questions.map((q) => <QuestionCard key={q.id} q={q} onAnswer={(t) => answer(q.id, t)} guard={answered.length}
        summary={since(q.id) ? tn(since(q.id), "{n} message from the agent since it asked", "{n} messages from the agent since it asked") : undefined} />)}
      {inApps.filter((r) => r.question).map((r) => <DeskCard key={r.question!.id} row={r} q={r.question!} visible={visible} />)}
      {merges.map((m) => <MergeCard key={m.feature} space={data.space} m={m} paused={status === "paused"} testing={inApps.length > 0} guard={mergesSaid} onAnswered={(said) => { if (said) setMergesSaid((n) => n + 1); return actions.refresh() }} />)}
      {status === "awaiting" && (
        <div id="approve-bar" className="rounded-lg border border-warning/30 bg-warning/5 p-4">
          <div className="flex gap-3">
            <ShieldAlert className="mt-0.5 size-4 shrink-0 text-warning" />
            <div className="flex min-w-0 flex-1 flex-col gap-3">
              <div>
                <p className="text-sm font-medium">{t("Review the plan before anything is built")}</p>
                <p className="mt-1 text-sm text-muted-foreground">
                  {cmds.length ? t("Nothing has changed yet. After you approve, the agent builds the features below in your repo, and the checks run these commands on your Mac:")
                    : t("Nothing has changed yet. After you approve, the agent builds the features below in your repo. This plan runs no commands of its own.")}
                </p>
              </div>
              {cmds.length > 0 && (
                <div className="flex flex-col overflow-hidden rounded-md border bg-background/60 font-mono text-xs">
                  {cmds.map((c) => <div key={c} className="flex items-center gap-2 border-b px-3 py-2 last:border-0"><span className="text-muted-foreground select-none">$</span><span className="cmd">{c}</span></div>)}
                </div>
              )}
              {(data.clarifications?.length || 0) > 0 && (
                <div id="plan-answers" className="flex flex-col gap-1.5 text-sm">
                  <p className="text-muted-foreground">{t("The planner asked, and you answered:")}</p>
                  <ul className="flex flex-col gap-1">{data.clarifications!.map((c, i) => (
                    <li key={i} className="clarification"><span>{c.question}</span> <span className="text-muted-foreground">→ {c.answer || t("no answer")}</span></li>))}</ul>
                </div>
              )}
              {(data.assumptions?.length || 0) > 0 && (
                <div id="plan-assumptions" className="flex flex-col gap-1.5 text-sm">
                  <p className="text-muted-foreground">{t("The planner decided these itself; Request changes if one is wrong:")}</p>
                  <ul className="flex flex-col gap-1">{data.assumptions!.map((a, i) => (
                    <li key={i} className="assumption flex gap-2"><span className="text-muted-foreground select-none">•</span><span>{a}</span></li>))}</ul>
                </div>
              )}
              {userTests.length > 0 && (
                <div id="approve-user-tests" className="flex flex-col gap-1.5 text-sm">
                  <p className="text-muted-foreground">{grouped ? t("After each stage's checks pass, a tester tries these as a user would:") : t("After the checks pass, a tester tries these as a user would:")}</p>
                  <ul className="flex flex-col gap-1">
                    {userTests.flatMap(([m, ts]) => ts.map((t, i) => (
                      <li key={m + i} className="user-test flex gap-2"><span className="text-muted-foreground select-none">•</span>
                        <span>{m && <span className="mr-2 font-mono text-xs text-muted-foreground">{m}</span>}{t}</span></li>)))}
                  </ul>
                </div>
              )}
              {revising !== null && (
                <div className="flex flex-col gap-2">
                  <Textarea id="revise-text" autoFocus value={revising} onChange={(e) => setRevising(e.target.value)}
                    placeholder={t("What should the plan do differently? Use Comment on a feature below, or select its text, to point at it.")}
                    className="min-h-24 bg-background/60" />
                  <div className="flex gap-2">
                    <Button id="revise-send" size="sm" disabled={!revising.trim() || sending}
                      onClick={async () => { setSending(true); const ok = await actions.revise(revising); setSending(false); if (ok) setRevising(null) }}>
                      {sending ? <Loader2 className="animate-spin" /> : <MessageSquarePlus />}{t("Plan again with these changes")}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => setRevising(null)}>{t("Cancel")}</Button>
                  </div>
                </div>
              )}
              {revising === null && (
                <div className="flex gap-2">
                  <Button id="approve-yes" size="sm" onClick={() => actions.decide("approve_run")}>{t("Approve & build")}</Button>
                  <Button id="request-changes" size="sm" variant="outline" onClick={() => setRevising("")}><MessageSquarePlus />{t("Request changes")}</Button>
                  <Button id="approve-no" size="sm" variant="ghost" onClick={() => askReject({ title: t("Reject the plan?"),
                    description: t("The run ends here and nothing is built. To build something else, start a new run."), confirm: t("Reject"), run: () => actions.decide("reject_run") })}>{t("Reject")}</Button>
                  {rejectDialog}
                </div>
              )}
            </div>
          </div>
        </div>
      )}
      {(status === "failed" || status === "stopped") && <SecretRunBar space={data.space} log={log} />}
      {status === "paused" && (byUser ? (
        <div id="paused-bar" className="flex items-center gap-3 rounded-lg border border-warning/30 bg-warning/5 p-4 text-sm">
          <Pause className="size-4 shrink-0 text-warning" />
          <div className="min-w-0 flex-1">
            <p className="font-medium">{waiting ? t("Paused by you") : t("Pausing: the builds in progress finish first")}</p>
            <p className="mt-1 text-muted-foreground">{t("No new build starts until you resume. Paused time does not count against the time budget.")}</p>
          </div>
        </div>
      ) : (
        <div id="paused-bar" className="flex items-center gap-3 rounded-lg border border-warning/30 bg-warning/5 p-4 text-sm">
          <Clock className="size-4 shrink-0 text-warning" />
          <div className="min-w-0 flex-1">
            <p className="font-medium">{t("Paused: the agent's usage limit was reached")}</p>
            <p className="mt-1 text-muted-foreground">
              {t("Nothing is lost, and no attempt is used up.")}{pauseRec?.resume_at ? " " + t("It goes on by itself at {time}.", { time: clock(Number(pauseRec.resume_at)) }) : ""}
            </p>
            {pauseRec?.reason ? <p className="mt-1 truncate font-mono text-xs text-muted-foreground" title={String(pauseRec.reason)}>{String(pauseRec.reason)}</p> : null}
          </div>
          <Button id="wake" size="sm" variant="outline" onClick={() => actions.wake()}><Play />{t("Resume now")}</Button>
        </div>
      ))}
      {status === "failed" && data.error && (
        <div className="flex gap-3 rounded-lg border border-destructive/30 bg-destructive/5 p-4 text-sm">
          <CircleAlert className="mt-0.5 size-4 shrink-0 text-destructive" />
          <div className="min-w-0 flex-1"><p className="font-medium">{t("Run failed")}</p>
            <p className="mt-1">{t("Resume keeps every feature that merged and builds the rest again.")}</p>
            {stepCapped && <p id="raise-steps-why" className="mt-1">{t("It used all {cap} steps of its cap. The steps used still count, so it goes on only with a higher cap.", { cap })}</p>}
            <p id="run-error" className="mt-1 font-mono text-xs break-words text-destructive">{data.error}</p></div>
          {stepCapped ? <RaiseSteps cap={cap} used={steps} value={newCap} setValue={setNewCap} busy={resuming} onResume={resumeNow} />
            : <Button id="run-failed-resume" size="sm" variant="outline" className="shrink-0" disabled={resuming} onClick={() => resumeNow()}>
                {resuming ? <Loader2 className="animate-spin" /> : <Play />}{t("Resume")}</Button>}
        </div>
      )}

      {notes.length > 0 && (
        <div id="run-notes" data-acking={acking} className={cn("flex flex-col gap-3 rounded-lg border p-4 text-sm", acking ? "border-warning/30 bg-warning/5" : "bg-card")}>
          {acking && <p className="font-medium">{t("Every feature landed. Acknowledge what the builders left undone to finish the run")}</p>}
          {([["left_undone", "Left undone"], ["issues_found", "Issues found"], ["verification", "Checks the builders ran"], ["tests_added", "Tests added"], ["skill_feedback", "Feedback on the skill"]] as const).map(([k, label]) => {
            const xs = notes.filter((n) => n.kind === k)
            return xs.length > 0 && (
              <div key={k} className={k}>
                <p className="font-medium">{t(label)}</p>
                <ul className="mt-1 flex flex-col gap-1 text-muted-foreground">
                  {xs.map((n, i) => {
                    const done = !!n.acked || (!!n.key && acked.includes(n.key))
                    const warn = k === "left_undone" && !done && !acking   // the run did not wait for it: a warning
                    return (
                      <li key={i} className="note flex items-start gap-2" data-key={n.key} data-acked={k === "left_undone" ? done : undefined}>
                        {warn && <CircleAlert className="mt-0.5 size-3.5 shrink-0 text-warning" aria-label={t("Not acknowledged")} />}
                        <span className="min-w-0 flex-1"><span className="mr-2 font-mono text-xs">{n.feature}</span>{n.text}</span>
                        {acking && k === "left_undone" && n.key && (done
                          ? <span className="flex shrink-0 items-center gap-1 text-xs"><CircleCheck className="size-3.5 text-brand" />{t("Acknowledged")}</span>
                          : <Button size="xs" variant="outline" className="ack-note shrink-0" onClick={() => acknowledge(n.key!)}>{t("Acknowledge")}</Button>)}
                      </li>
                    )
                  })}
                </ul>
              </div>
            )
          })}
        </div>
      )}

      {refused.length > 0 && (
        <div id="hidden-refused" className="flex gap-3 rounded-lg border border-warning/30 bg-warning/5 p-4 text-sm">
          <KeyRound className="mt-0.5 size-4 shrink-0 text-warning" />
          <div className="min-w-0 flex-1">{refused.map((x) => <p key={x}>{x}</p>)}</div>
        </div>
      )}

      {ready && (
        <div id="readiness" data-ok={!!ready.ok} className={cn("flex flex-col gap-2 rounded-lg border p-4 text-sm", ready.ok ? "bg-card" : "border-destructive/30 bg-destructive/5")}>
          <p className="font-medium">{ready.ok ? t("Ready to build: every check passed") : ready.mode === "warn" ? t("Not ready to build (a warning only: the run went on)") : t("Not ready to build")}</p>
          <ReadyList checks={(ready.checks as ReadyCheck[]) || []} />
          {gateBlocked && (
            <div className="flex items-center gap-3">
              <Button id="proceed-anyway" size="sm" variant="outline" disabled={resuming}
                onClick={async () => { setResuming(true); await actions.resume(true); setResuming(false) }}>
                {resuming ? <Loader2 className="animate-spin" /> : <Play />}{t("Build anyway")}</Button>
              <span className="text-xs text-muted-foreground">{t("Builds without passing these checks; the run records that you chose this.")}</span>
            </div>
          )}
        </div>
      )}

      <Pipeline features={features} status={status} />

      <div id="rgrid" className="grid grid-cols-1 gap-5 lg:grid-cols-[minmax(0,1fr)_280px]">
        <Tabs value={tab} onValueChange={(v) => setTab(String(v))} className="min-w-0 gap-3">
          <TabsList variant="line" className="h-9 w-full justify-start border-b">
            <TabsTrigger value="contract" className="flex-none">{t("Plan")}<span id="ctag" className="ml-1 rounded bg-muted px-1.5 font-mono text-meta">{features.length}</span></TabsTrigger>
            <TabsTrigger value="changes" className="flex-none" data-tab="changes">{t("Changes")}</TabsTrigger>
            <TabsTrigger value="log" className="flex-none" data-tab="log">{t("Run log")}<span className="ml-1 rounded bg-muted px-1.5 font-mono text-meta">{log.length}</span></TabsTrigger>
            {data.notes && <TabsTrigger value="notes" className="flex-none" data-tab="notes">{t("Notes")}</TabsTrigger>}
          </TabsList>
          <TabsContent value="contract" keepMounted>
            <div id="board" className="rounded-lg border bg-card">
              {features.length === 0 && <p className="p-4 text-sm text-muted-foreground">{working ? t("Planning…") : t("No features")}</p>}
              {groups.map(({ m, fs }) => {
                const chk = last("milestone_check", m), ut = last("user_test", m)
                return <div key={m} className="mgroup border-b last:border-0">
                  {(grouped || chk || ut) && (
                    <div className="milestone flex h-9 items-center gap-2 border-b bg-muted/30 px-4 text-xs">
                      <span className="font-medium">{m ? t("Stage · {name}", { name: m }) : grouped ? t("No stage") : t("All features")}</span>
                      {chk && <span className={cn("mcheck ml-auto truncate", chk.ok ? "text-brand" : "text-destructive")} title={String(chk.detail || "")}>
                        {chk.ok ? t("Whole-repo check passed") : t("Whole-repo check failed") + (chk.repair ? " · " + t("repair {id}", { id: String(chk.repair) }) : "")}
                      </span>}
                      {Object.entries((chk?.logs as Record<string, string>) || {}).map(([id, p]) => <OutputButton key={id} title={id} path={p} onOpen={setEvidence} />)}
                    </div>
                  )}
                  {ut && <UserTest space={data.space} ut={ut} onOpen={setEvidence} />}
                  {fs.map((f) => (
                    <div key={f.id} className="border-b last:border-0">
                    <div className="flex items-center">
                      <button onClick={() => setOpenId(f.id)} className="feat group flex min-w-0 flex-1 items-center gap-4 px-4 py-3 text-left hover:bg-muted/40">
                        <span className="w-28 shrink-0 truncate font-mono text-xs text-muted-foreground" title={f.id}>{f.id}</span>
                        <div className="flex min-w-0 flex-1 flex-col gap-1.5">
                          {!awaiting && <span className="text-sm">{f.description}</span>}
                          <div className="flex flex-wrap items-center gap-1.5">
                            {(f.checks || []).map((c, i) => <CheckChip key={c.id || i} id={c.id || c.kind} status={c.status} />)}
                            {f.commit_id && <span className="sha ml-1 flex items-center gap-1 font-mono text-meta text-muted-foreground"><GitCommitHorizontal className="size-3" />{f.commit_id}</span>}
                          </div>
                        </div>
                        <StatusBadge status={f.status || "pending"} />
                        <ChevronRight className="size-4 shrink-0 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100" />
                      </button>
                      {/* beside the row, not in it: a button inside a button is unreachable by keyboard */}
                      {awaiting && (
                        <button aria-label={t("Comment on {id}", { id: f.id })} className="comment-feature mr-3 rounded-md p-1 text-muted-foreground hover:bg-muted hover:text-foreground"
                          onClick={() => addToRevision(`- ${f.id}: `)}>
                          <MessageSquarePlus className="size-4" />
                        </button>
                      )}
                    </div>
                    {/* outside the row's button, so the text can be selected and quoted */}
                    {awaiting && (
                      <div className="plan-detail flex flex-col gap-3 px-4 pb-3 pl-36">
                        {f.description && <p className="feat-desc text-sm">{f.description}</p>}
                        <FeatureDetail f={f} />
                      </div>
                    )}
                    </div>
                  ))}
                </div>
              })}
            </div>
          </TabsContent>
          <TabsContent value="changes">
            <RunChanges space={data.space} log={log} onSend={actions.followUp} />
          </TabsContent>
          {data.notes && <TabsContent value="notes">
            <div id="arch-notes" className="rounded-lg border bg-card p-4 text-sm">
              <p className="mb-3 text-xs text-muted-foreground">{t("The planner's notes on architecture, libraries and conventions. Every builder of this run reads them.")}</p>
              <Markdown text={data.notes} />
            </div>
          </TabsContent>}
          <TabsContent value="log" keepMounted>
            <LogList log={log} newAt={newAt} term={term} all={finding} />
          </TabsContent>
        </Tabs>
        <div className="flex flex-col gap-4 lg:pt-12">
          {assertions.length > 0 && (
            <Panel title={t("What must be true")} action={<span id="coverage" className="font-mono text-xs">{t("{n} / {total} proven", { n: proven, total: assertions.length })}</span>}>
              <ul id="assertions" className="flex max-h-72 flex-col gap-1 overflow-y-auto p-2 text-sm">
                {assertions.map((a) => (
                  <li key={a.id} className="assertion flex gap-2 rounded-md px-2 py-1" data-proven={a.proven}>
                    {a.proven ? <CircleCheck className="mt-0.5 size-3.5 shrink-0 text-brand" /> : <CircleDashed className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" />}
                    <span className="min-w-0"><span className="mr-1.5 font-mono text-xs text-muted-foreground">{a.id}</span>{a.text}
                      <span className="block text-xs text-muted-foreground">{a.by.length ? t("by {checks}", { checks: a.by.map((c) => c.id || c.kind).join(", ") }) : t("no check proves it")}</span></span>
                  </li>
                ))}
              </ul>
            </Panel>
          )}
          <Panel title={t("Budget")} action={<span className="font-mono text-xs">{stepsText[0]}<span id="steps">{steps}</span>{stepsText[1]}</span>}>
            <div className="flex flex-col gap-3 p-4">
              <Progress value={Math.min(100, (steps / cap) * 100)} aria-label={t("Steps used")} />
              {data.budgetUsd ? <div id="cost-budget" className="flex flex-col gap-1.5">
                <span className="flex justify-between font-mono text-xs"><span className="text-muted-foreground">{t("Cost")}</span>{usd(stats.costUsd || 0)} / {usd(data.budgetUsd)}</span>
                <Progress value={Math.min(100, ((stats.costUsd || 0) / data.budgetUsd) * 100)} aria-label={t("Cost used")} />
              </div> : null}
            </div>
          </Panel>
          <Panel title={t("Sessions")}>
            <ul id="tree" className="flex flex-col gap-0.5 p-2 text-sm">
              {ids.length === 0 && <li className="px-2 py-1.5 text-xs text-muted-foreground">{t("No sessions yet")}</li>}
              {ids.map((id) => {
                const s = sessions[id], orch = s.role === "orchestrator", fs = featureStatus(s.title)
                return orch
                  ? <li key={id} className="node flex h-8 items-center gap-2 rounded-md px-2"><Network className="size-3.5 text-warning" />{t("Planner")}</li>
                  : <li key={id} className="node ml-4 flex h-8 items-center gap-2 border-l pr-2 pl-3">
                      <StatusDot status={fs === "validating" ? "running" : fs || "pending"} />{t("Builder · {name}", { name: s.title || id })}
                      {fs && <span className="ml-auto text-xs text-muted-foreground first-letter:uppercase">{statusText(fs)}</span>}
                    </li>
              })}
            </ul>
          </Panel>
          <Panel title={t("main · merge gate")}>
            <ul id="graph" className="flex flex-col p-2 font-mono text-xs">
              <li className="commit flex h-7 items-center gap-2 px-2 text-muted-foreground"><GitCommitHorizontal className="size-3.5" />{t("seed")}</li>
              {merged.map((m, i) => <li key={i} className="commit flex h-7 items-center gap-2 px-2" title={String(m.commitId || "")}>
                <GitMerge className="size-3.5 shrink-0 text-brand" /><span className="shrink-0">{String(m.commitId || "").slice(0, 7)}</span>
                <span className="min-w-0 truncate">Merge {m.feature}</span></li>)}
            </ul>
          </Panel>
        </div>
      </div>
      {quote && (
        <Button id="quote-comment" size="xs" className="fixed z-50 shadow-md" style={{ left: quote.x, top: quote.y + 6 }}
          onMouseDown={(e) => e.preventDefault()}   // keep the selection while clicking
          onClick={() => { addToRevision(quoteLines(quote.text) + "\n"); document.getSelection()?.removeAllRanges() }}>
          <MessageSquarePlus />{t("Comment")}
        </Button>
      )}
      <FeatureSheet f={features.find((f) => f.id === openId) ?? null} log={log} onClose={() => setOpenId(null)}
        features={features} live={live} onSkip={skip} onOpen={setEvidence} />
      <EvidenceDialog space={data.space} ev={evidence} onClose={() => setEvidence(null)} />
      <DeleteRunDialog space={deleting ? data.space : null} name={data.title || base(data.space)} onClose={() => setDeleting(false)} />
    </div>
  )
}
