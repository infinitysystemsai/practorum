// Parts of the pull request page (reviews-view.tsx): merge status, auto-fix, stack, people, review threads, reactions,
// the QA pass, the walkthrough, and the review of a finished run's changes before its PR. Shapes: src-tauri/src/reviews.rs.
import { QaVideo, type QaVideoData } from "@/components/qa-video"
import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react"
import {
  CircleAlert, CircleCheck, CircleX, ExternalLink, FlaskConical, GitCommitHorizontal, GitMerge, GitPullRequestArrow, Layers, Loader2, MessageSquareReply, Pencil,
  Plus, RefreshCw, SmilePlus, Sparkles, Trash2, Wrench, X,
} from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Input } from "@/components/ui/input"
import { Button } from "@/components/ui/button"
import { Command, CommandDialog, CommandEmpty, CommandInput, CommandItem, CommandList } from "@/components/ui/command"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Switch } from "@/components/ui/switch"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Textarea } from "@/components/ui/textarea"
import { Markdown, RefTarget } from "@/components/markdown"
import { age, repoOf, tokens, usd } from "@/lib/format"
import { invoke, notify, openUrl } from "@/lib/tauri"
import { t, tn } from "@/lib/i18n"
import { cn } from "@/lib/utils"
import { Late } from "@/components/ui/skeleton"
import { SecretStopDialog, secretStop } from "@/components/secret-stop"
import { toastError, errorText } from "@/lib/errors"

const DiffView = lazy(() => import("@/components/diff-view").then((m) => ({ default: m.DiffView })))

export type Reviewer = { engine: string; model: string; effort: string }
export type Reaction = { content: string; count: number; me?: boolean }
type Usage = { input_tokens: number; cached_tokens: number; output_tokens: number; cost_usd: number | null; engine: string; model: string; cached: boolean; sha: string }
export type Finding = { severity: "P0" | "P1" | "P2" | "P3"; path: string; line: number; title: string; why: string }
export type Layers = { product: string; internal: string; architecture: string; coverage: string }
type Summary = Usage & { text: string; findings?: Finding[]; layers?: Layers }
const LAYER_NAMES: Record<keyof Layers, string> = { product: "What users see", internal: "Inside", architecture: "Architecture", coverage: "Tests" }
type Blocker = { id: string; text: string }
type Status = { open: boolean; merged?: boolean; host?: string; draft: boolean; mergeable: string; state: string; review: string; conflicts: boolean; ready: boolean
  failing: { name: string; link: string; required: boolean }[]; pending: string[]; required: string[]; blockers: Blocker[]; brief: string
  waits?: { number: number; title: string }; retarget?: { to: string; below: number } }   // the PR below in its stack
type StackRow = { number: number; title: string; head: string; base: string; sha?: string; draft: boolean; current: boolean }
type LineComment = { id: string; author: string; body: string; time: string; mine: boolean; reactions: Reaction[] }
type Thread = { id: string; resolved: boolean; outdated: boolean; path: string; line: number | null; comments: LineComment[] }
export type Threads = { viewer: string; threads: Thread[]; reactions: Record<string, Reaction[]> }
type QaReport = Usage & { summary: string; ok: boolean; steps: { action: string; expected: string; observed: string; pass: boolean; shot?: number | null; at?: number | null }[]
  shots: string[]; recording: string; video?: QaVideoData | null   // at: the step's moment in the video (ms)
  rules?: { sha256: string; text: string; used: boolean } }   // the checkout's own QA rules, used only once confirmed
type Log = { time: number; text: string }
type FixState = { exists: boolean; branch?: string; remote?: string; url?: string; target?: string; files?: { status: string; path: string }[]
  diff?: string; truncated?: boolean; ahead?: number | null }

// a component, so "Loading" is translated at render time, not when the module loads
function Loading() { return <Late><p className="flex items-center justify-center gap-2 p-6 text-sm text-muted-foreground"><Loader2 className="size-4 animate-spin" />{t("Loading")}</p></Late> }
export const loading = <Loading />
export const failed = (e: string) => <p role="alert" className="rounded-md border border-destructive/40 bg-destructive/5 p-3 text-sm text-destructive">{e}</p>
const secs = (iso: string) => Date.parse(iso) / 1000 || 0
const card = "flex flex-col gap-2 rounded-lg border bg-card p-3 text-sm"
const cardTitle = "text-xs font-medium text-muted-foreground"

/** A yes/no question before an action on GitHub. */
export function Confirm({ ask, onClose }: { ask: { title: string; text: string; label: string; run: () => void } | null; onClose: () => void }) {
  return (
    <Dialog open={!!ask} onOpenChange={(o) => { if (!o) onClose() }}>
      <DialogContent id="confirm-dialog" className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{ask?.title}</DialogTitle>
          <DialogDescription>{ask?.text}</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>{t("Cancel")}</Button>
          <Button id="confirm-ok" onClick={() => { const r = ask?.run; onClose(); r?.() }}>{ask?.label}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

// ---------- merge status ----------

const MERGE_STATE: Record<string, string> = {
  BEHIND: "The branch is behind its base.", BLOCKED: "Branch rules block the merge (a required review or check).", DIRTY: "It has merge conflicts.",
  DRAFT: "It is a draft.", UNSTABLE: "A check that is not required failed.", HAS_HOOKS: "It can merge; GitHub runs hooks after.", CLEAN: "Nothing blocks the merge.",
  UNKNOWN: "GitHub has not finished checking. Refresh in a moment.",
}
const MERGE_STATE_GITLAB: Record<string, string> = { ...MERGE_STATE, BLOCKED: "Something blocks the merge (a required approval, pipeline or thread).",
  UNKNOWN: "GitLab has not finished checking. Refresh in a moment." }

/** Mergeability: conflicts, checks, reviews and branch rules; Fix hands what an agent can fix to the fix flow. */
export function MergeCard({ repo, number, version, onFix, busy, onOpen }: { repo: string; number: number; version: number; onFix: (brief: string) => void; busy: boolean
  onOpen?: (n: number) => void }) {
  const [s, setS] = useState<Status | null>(null), [err, setErr] = useState(""), [again, setAgain] = useState(0)
  useEffect(() => {
    let live = true
    invoke<Status>("pr_merge_status", { repo, number }).then((x) => live && (setS(x), setErr("")), (e) => live && setErr(errorText(e)))
    return () => { live = false }
  }, [repo, number, version, again])
  const retarget = async (to: string) => {
    try { await invoke("pr_retarget", { repo, number, base: to }); toast.success(t("#{n} now merges into {branch}", { n: number, branch: to })); setAgain((a) => a + 1) }
    catch (e) { toastError(e, t("Could not retarget the pull request")) }
  }
  const head = !s ? t("Checking for conflicts…") : !s.open ? (s.merged ? t("Merged") : t("Closed")) : s.waits ? t("Waits for #{n}", { n: s.waits.number }) : s.ready ? t("Ready to merge") : s.conflicts ? t("Merge conflicts")
    : s.mergeable === "UNKNOWN" ? t("Checking for conflicts…") : t("Not ready to merge")
  const Icon = s?.ready ? CircleCheck : s && (s.conflicts || s.failing.length) ? CircleX : CircleAlert
  return (
    <section id="pr-mergeability" aria-label={t("Merge status")} className={card}>
      <h2 className="flex items-center gap-1.5 text-title font-medium">
        {s ? <Icon className={cn("size-4", s.ready ? "text-brand" : s.conflicts || s.failing.length ? "text-destructive" : "text-warning")} /> : <Loader2 className="size-4 animate-spin" />}
        <span id="merge-head">{head}</span>
      </h2>
      {err && failed(err)}
      {s?.open && <ul className="flex flex-col gap-1 text-xs">
        <li>{s.conflicts ? t("Conflicts with the base branch.") : s.mergeable === "MERGEABLE" ? t("No conflicts.") : t("Conflicts not checked yet.")}</li>
        {s.failing.map((f) => (
          <li key={f.name} className="merge-failing flex items-center gap-1 text-destructive">
            <CircleX className="size-3 shrink-0" /><span className="truncate">{f.required ? t("{name} (required) failed", { name: f.name }) : t("{name} failed", { name: f.name })}</span>
            {f.link && <Button size="icon-xs" variant="ghost" aria-label={t("Open {name}", { name: f.name })} onClick={() => openUrl(f.link)}><ExternalLink /></Button>}
          </li>
        ))}
        {s.pending.length > 0 && <li>{tn(s.pending.length, "{n} check still running.", "{n} checks still running.")}</li>}
        {s.required.length > 0 && <li>{t("Required: {list}.", { list: s.required.join(", ") })}</li>}
        <li>{s.review === "APPROVED" ? t("Approved.") : s.review === "CHANGES_REQUESTED" ? t("Changes requested.") : s.review === "REVIEW_REQUIRED" ? t("A review is required.") : t("No review decision.")}</li>
        {(s.host === "gitlab" ? MERGE_STATE_GITLAB : MERGE_STATE)[s.state] && <li className="text-muted-foreground">{t((s.host === "gitlab" ? MERGE_STATE_GITLAB : MERGE_STATE)[s.state])}</li>}
        {s.waits && <li className="flex items-center gap-1 text-warning"><span className="flex-1">{t("It is stacked on #{n} {title}: merge that one first.", { n: s.waits.number, title: s.waits.title })}</span>
          {onOpen && <Button id="merge-open-below" size="xs" variant="outline" onClick={() => onOpen(s.waits!.number)}>{t("Open #{n}", { n: s.waits.number })}</Button>}</li>}
        {s.retarget && <li className="flex items-center gap-1"><span className="flex-1">{t("#{n} below it is merged.", { n: s.retarget.below })}</span>
          <Button id="merge-retarget" size="xs" variant="outline" onClick={() => retarget(s.retarget!.to)}>{t("Retarget to {branch}", { branch: s.retarget.to })}</Button></li>}
      </ul>}
      {s && s.blockers.length > 0 && (
        <Button id="merge-fix" size="sm" variant="outline" disabled={busy} onClick={() => onFix(s.brief)}
          title={t("Start a chat on the PR branch that fixes the conflicts, failing checks and requested changes; you push")}>
          {busy ? <Loader2 className="animate-spin" /> : <Wrench />}{tn(s.blockers.length, "Fix {n} problem", "Fix {n} problems")}
        </Button>
      )}
    </section>
  )
}

// ---------- auto-fix ----------

/** Auto-fix for every PR that has it on: every 5 minutes while the app is open, and right after it is turned on.
 *  A new failing check, conflict or base change starts an untrusted, low-autonomy fix chat (in the background) through
 *  `start`. New comments by others start nothing: they wait in the Inbox ("New review comments on PR #n — Fix?") with a
 *  notification, and their fix chat starts when the user clicks Fix there (a `practorum:autofix-take` event). */
export function useAutoFix(start: (cwd: string, brief: string) => Promise<string>, open: (id: string) => void) {
  const busy = useRef(false)
  useEffect(() => {
    const begin = async (p: { repo: string; number: number }, cwd: string, brief: string) => {
      const id = await start(cwd, brief)
      await invoke("pr_autofix_record", { ...p, text: `Fix chat ${id} is working; it asks before commands, and you push.` })
      toast.success(t("Auto-fix started a chat for #{n}", { n: p.number }), { action: { label: t("Open"), onClick: () => open(id) } })
    }
    const tick = async () => {
      if (busy.current) return
      busy.current = true
      try {
        for (const p of (await invoke<{ repo: string; number: number }[]>("pr_autofix_list")) || []) {
          try {
            const r = await invoke<{ action: string; cwd?: string; brief?: string; note?: string; comments?: number }>("pr_autofix_tick", p)
            if (r?.comments) notify("question", t("New review comments on PR #{n} — Fix?", { n: p.number }), t("Open the Inbox to start a fix chat for them."), { repo: p.repo, pr: p.number })
            if (r?.action === "fix" && r.cwd && r.brief) await begin(p, r.cwd, r.brief)
            else if (r?.action === "off") toast.error(t("Auto-fix for #{n} is off: {note}", { n: p.number, note: String(r.note) }))
          } catch (e) { await invoke("pr_autofix_record", { ...p, text: "Could not look: " + e }).catch(() => {}) }
        }
      } catch { /* no list: try again next time */ }
      busy.current = false
      dispatchEvent(new Event("practorum:autofix-done"))
    }
    const take = async (ev: Event) => {
      const { repo, number, done } = (ev as CustomEvent<{ repo: string; number: number; done?: () => void }>).detail
      try {
        const r = await invoke<{ cwd: string; brief: string }>("pr_autofix_take", { repo, number })
        await begin({ repo, number }, r.cwd, r.brief)
      } catch (e) { toast.error(t("Could not start the fix for #{n}: {error}", { n: number, error: errorText(e) })) }
      done?.()
      dispatchEvent(new Event("practorum:autofix-done"))
    }
    const every = window.setInterval(tick, 5 * 60_000), first = window.setTimeout(tick, 3000)   // the first look soon after the app starts
    addEventListener("practorum:autofix-now", tick)
    addEventListener("practorum:autofix-take", take)
    return () => { clearInterval(every); clearTimeout(first); removeEventListener("practorum:autofix-now", tick); removeEventListener("practorum:autofix-take", take) }
  }, [start, open])
}

type FixSettings = { daily: number; total: number; kinds: Record<string, boolean> }
const FIX_KINDS: [string, string][] = [["required", "Failed required checks"], ["optional", "Other failed checks"], ["conflict", "Merge conflicts"],
  ["behind", "A branch behind its base"], ["draft", "Draft pull requests"], ["comments", "Review comments (they wait for your click)"], ["bots", "Comments by bots"]]

/** What auto-fix acts on and how often: the global settings, or (with repo and number) one pull request's own. */
export function AutoFixSettings({ repo, number }: { repo?: string; number?: number }) {
  const [st, setSt] = useState<{ global: FixSettings; own: Partial<FixSettings> | null; effective: FixSettings } | null>(null)
  const pr = repo ? { repo, number } : {}
  useEffect(() => { invoke<typeof st>("pr_autofix_settings", repo ? { repo, number } : {}).then(setSt, () => {}) }, [repo, number])
  async function save(settings: Partial<FixSettings>) { try { setSt(await invoke("pr_autofix_settings", { ...pr, settings })) } catch (e) { toastError(e, t("Could not save it")) } }
  if (!st) return null
  const s = st.effective
  const num = (key: "daily" | "total", label: string, min: number, max: number) => (
    <label className="flex items-center justify-between gap-2">{t(label)}
      <Input id={`autofix-${key}`} key={s[key]} type="number" min={min} max={max} defaultValue={s[key]} className="h-7 w-20"
        onBlur={(e) => { const n = Number(e.target.value); if (Number.isInteger(n) && n !== s[key]) save({ [key]: n }) }} />
    </label>)
  return (
    <div className="flex flex-col gap-2 text-xs">
      {num("daily", "Fix chats it starts on its own, per day (0 to 20)", 0, 20)}
      {num("total", "Fix chats in all for a pull request, then it turns off (1 to 250)", 1, 250)}
      <p className="font-medium text-muted-foreground">{t("Act on")}</p>
      {FIX_KINDS.map(([k, label]) => (
        <label key={k} className="flex items-center justify-between gap-2">{t(label)}
          <Switch id={`autofix-kind-${k}`} checked={s.kinds[k] !== false} onCheckedChange={(v) => save({ kinds: { [k]: v } })} />
        </label>))}
      {repo && st.own && <p id="autofix-own" className="flex items-center justify-between gap-2 text-muted-foreground">{t("This pull request has its own settings.")}
        <Button size="sm" variant="ghost" onClick={() => save({})}>{t("Use the global settings")}</Button></p>}
    </div>
  )
}

export function AutoFixCard({ repo, number }: { repo: string; number: number }) {
  const [st, setSt] = useState<{ on: boolean; log: Log[] } | null>(null), [open, setOpen] = useState(false)
  const load = useCallback(() => { invoke<{ on: boolean; log: Log[] }>("pr_autofix", { repo, number }).then(setSt, () => {}) }, [repo, number])
  useEffect(() => { load(); addEventListener("practorum:autofix-done", load); return () => removeEventListener("practorum:autofix-done", load) }, [load])
  async function flip(on: boolean) {
    try { setSt(await invoke("pr_autofix", { repo, number, on })); if (on) dispatchEvent(new Event("practorum:autofix-now")) } catch (e) { toastError(e, t("Could not save it")) }
  }
  return (
    <section aria-label={t("Auto-fix")} className={card}>
      <label className="flex items-center justify-between gap-2 font-medium">
        {t("Auto-fix")}
        <Switch id="pr-autofix" checked={!!st?.on} onCheckedChange={flip} aria-label={t("Auto-fix this pull request")} />
      </label>
      <p className="text-xs text-muted-foreground">{t("When the app starts, then every 5 minutes while it is open: new failing checks, conflicts and a branch behind its base start a fix chat, within the limits in its settings. New comments from others wait in the Inbox until you click Fix. A fix chat asks before it runs a command, and you push.")}</p>
      <Button id="autofix-settings" size="sm" variant="ghost" className="self-start" aria-expanded={open} onClick={() => setOpen(!open)}>{t("Auto-fix settings")}</Button>
      {open && <AutoFixSettings repo={repo} number={number} />}
      {!!st?.log.length && (
        <ul id="autofix-log" aria-label={t("What auto-fix did")} className="flex max-h-32 flex-col gap-0.5 overflow-y-auto text-xs">
          {[...st.log].reverse().map((l, i) => <li key={i} className="autofix-entry"><span className="text-muted-foreground">{age(l.time)} · </span>{l.text}</li>)}
        </ul>
      )}
    </section>
  )
}

// ---------- commit and push a fix ----------

/** The PR's fix worktree after a fix chat: what changed, a review of the diff, and from there (and only from there, after
 *  a confirm that names the branch and remote) one commit pushed to the PR. Nothing here runs on its own. */
export function FixPushCard({ repo, number }: { repo: string; number: number }) {
  const [st, setSt] = useState<FixState | null>(null), [review, setReview] = useState(false), [ask, setAsk] = useState(false)
  const [message, setMessage] = useState(`Address review feedback on #${number}`), [busy, setBusy] = useState(false), [stop, setStop] = useState(""), [err, setErr] = useState("")
  const load = useCallback(() => {
    invoke<FixState>("pr_fix_status", { repo, number }).then((s) => { setSt(s); setErr("") }, (e) => { setSt(null); setErr(errorText(e)) })
  }, [repo, number])
  useEffect(() => { load(); addEventListener("practorum:autofix-done", load); return () => removeEventListener("practorum:autofix-done", load) }, [load])
  const files = st?.files?.length || 0, ahead = st?.ahead || 0
  if (err) return (
    <section id="pr-fix-push" aria-label={t("Fix that cannot be pushed from here")} className={card}>
      <h2 className="flex items-center gap-1.5 font-medium"><GitCommitHorizontal className="size-4" />{t("This fix cannot be pushed from here")}</h2>
      <p className="text-xs break-words text-muted-foreground">{err}</p>
    </section>
  )
  if (!st?.exists || (!files && !ahead)) return null
  async function push(allowSecrets?: string) {
    setBusy(true)
    try { toast.success(await invoke<string>("pr_fix_push", { repo, number, message, branch: st!.branch, remote: st!.remote, url: st!.url, target: st!.target, allowSecrets })); setStop(""); setAsk(false); setReview(false); load() }
    catch (e) { const what = secretStop(e); if (what) { setAsk(false); setStop(what) } else { setStop(""); toastError(e, t("Could not push")) } }
    setBusy(false)
  }
  return (
    <section id="pr-fix-push" aria-label={t("Fix ready to push")} className={card}>
      <h2 className="flex items-center gap-1.5 font-medium"><GitCommitHorizontal className="size-4 text-brand" />{t("Fix ready to review")}</h2>
      <p className="text-xs text-muted-foreground">
        {files ? tn(files, "{n} changed file", "{n} changed files") : ""}{files && ahead ? t(" and ") : ""}{ahead ? tn(ahead, "{n} unpushed commit", "{n} unpushed commits") : ""} {t("in the fix worktree on")}{" "}
        <span className="font-mono">{st.branch}</span>. {t("Review them once the fix chat is done; nothing is pushed until you confirm.")}</p>
      <div className="flex gap-2">
        <Button id="fix-review" size="sm" variant="outline" onClick={() => setReview(true)}>{t("Review changes")}</Button>
        <Button size="icon-sm" variant="ghost" aria-label={t("Look again")} title={t("Look again")} onClick={load}><RefreshCw /></Button>
      </div>
      <Dialog open={review} onOpenChange={setReview}>
        <DialogContent id="fix-review-dialog" className="flex max-h-[85vh] flex-col sm:max-w-4xl">
          <DialogHeader>
            <DialogTitle>{t("The fix for #{n}", { n: number })}</DialogTitle>
            <DialogDescription>{ahead ? tn(ahead, "Every change in the fix worktree, as it would be committed, after {n} commit not on GitHub yet.", "Every change in the fix worktree, as it would be committed, after {n} commits not on GitHub yet.")
              : t("Every change in the fix worktree, as it would be committed.")}</DialogDescription>
          </DialogHeader>
          <div className="min-h-0 flex-1 overflow-y-auto">
            <Suspense fallback={loading}><DiffView diff={st.diff || ""} truncated={st.truncated} empty={t("No file changes: only the commits above.")} scope={`fix:${repo}#${number}`} /></Suspense>
          </div>
          <DialogFooter>
            <Button variant="outline" onClick={() => setReview(false)}>{t("Close")}</Button>
            <Button id="fix-push" onClick={() => setAsk(true)}><GitPullRequestArrow />{t("Commit and push to the PR…")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <Dialog open={ask} onOpenChange={(o) => { if (!busy) setAsk(o) }}>
        <DialogContent id="fix-push-dialog" className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{t("Commit and push to #{n}?", { n: number })}</DialogTitle>
            <DialogDescription>
              {files ? tn(files, "The {n} changed file becomes one commit, then ", "The {n} changed files become one commit, then ") : ""}{t("your branch")} <span className="font-mono">{st.branch}</span> {t("is pushed to")}{" "}
              <span className="font-mono">{st.target}</span> {t("on")} <span className="font-mono">{st.remote}</span>{st.url !== st.remote && <> (<span className="font-mono break-all">{st.url}</span>)</>}.
              {" "}{t("Not forced; hooks in the checkout do not run. Everyone on the pull request sees it.")}</DialogDescription>
          </DialogHeader>
          {files > 0 && <Input id="fix-message" value={message} onChange={(e) => setMessage(e.target.value)} aria-label={t("Commit message")} maxLength={5000} />}
          <DialogFooter>
            <Button variant="outline" disabled={busy} onClick={() => setAsk(false)}>{t("Cancel")}</Button>
            <Button id="fix-push-confirm" disabled={busy || (files > 0 && !message.trim())} onClick={() => push()}>{busy && <Loader2 className="animate-spin" />}{t("Commit and push")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <SecretStopDialog what={stop} onCancel={() => setStop("")} onGo={(reason) => push(reason)} />
    </section>
  )
}

// ---------- stack ----------

export function StackCard({ repo, number, onOpen, method = "squash", onMerged }: { repo: string; number: number; onOpen: (n: number) => void
  method?: string; onMerged?: () => void }) {
  const [rows, setRows] = useState<StackRow[]>([]), [asking, setAsking] = useState(false), [busy, setBusy] = useState(false)
  const load = useCallback(() => { invoke<StackRow[]>("pr_stack", { repo, number }).then((r) => setRows(r || []), () => setRows([])) }, [repo, number])
  useEffect(load, [load])
  if (rows.length < 2) return null
  const at = rows.findIndex((r) => r.current) + 1
  async function mergeAll() {
    setAsking(false); setBusy(true)
    try {
      const r = await invoke<{ merged: number[]; failed: { number: number; error: string } | null }>("pr_merge_stack", { repo, number, method, expect: rows.map((r) => ({ number: r.number, sha: r.sha })) })
      const done = r.merged.map((n) => "#" + n).join(", ")
      if (r.failed) toast.error(r.merged.length ? t("Merged {list}; #{n} did not merge: {error}", { list: done, n: r.failed.number, error: r.failed.error })
        : t("#{n} did not merge: {error}", { n: r.failed.number, error: r.failed.error }))
      else toast.success(t("Merged {list}", { list: done }))
      load(); onMerged?.()
    } catch (e) { toastError(e, t("Could not merge")) }
    setBusy(false)
  }
  return (
    <section id="pr-stack" aria-label={t("Stack")} className={card}>
      <h2 className={cn(cardTitle, "flex items-center gap-1.5")}><Layers className="size-3.5" />{t("{at} of {n} in a stack", { at, n: rows.length })}</h2>
      <ol className="flex flex-col-reverse gap-0.5">
        {rows.map((r) => (
          <li key={r.number}>
            <button className={cn("stack-row flex w-full items-center gap-1.5 rounded px-1.5 py-1 text-left text-xs hover:bg-muted", r.current && "bg-muted font-medium")}
              data-number={r.number} aria-current={r.current || undefined} onClick={() => onOpen(r.number)}>
              <span className="font-mono text-muted-foreground">#{r.number}</span><span className="truncate">{r.title}</span>
            </button>
          </li>
        ))}
      </ol>
      <p className="text-meta text-muted-foreground">{t("Bottom: into")} <span className="font-mono">{rows[0].base}</span>. {t("Rebase the stack with your own tools.")}</p>
      <Button id="stack-merge" size="sm" variant="outline" disabled={busy} onClick={() => setAsking(true)}>
        {busy ? <Loader2 className="animate-spin" /> : <GitMerge />}{tn(rows.length, "Merge {n} PR", "Merge {n} PRs")}</Button>
      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent id="stack-merge-dialog" className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{tn(rows.length, "Merge {n} pull request?", "Merge {n} pull requests?")}</DialogTitle>
            <DialogDescription>{t("From the bottom up: {list}. Each next one is retargeted to {base} first. It stops at the first one that cannot merge.",
              { list: rows.map((r) => "#" + r.number).join(", "), base: rows[0].base })}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setAsking(false)}>{t("Cancel")}</Button>
            <Button id="stack-merge-confirm" onClick={mergeAll}><GitMerge />{tn(rows.length, "Merge {n} PR", "Merge {n} PRs")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  )
}

// ---------- reviewers, assignees, labels ----------

type Field = "reviewer" | "assignee" | "label"

export function PeopleCard({ repo, number, requested, teams, assignees, labels, onChanged }: {
  repo: string; number: number; requested: string[]; teams: string[]; assignees: string[]; labels: string[]; onChanged: () => void
}) {
  const [pick, setPick] = useState<Field | null>(null), [lists, setLists] = useState<{ labels: { name: string }[]; people: string[] } | null>(null)
  const [busy, setBusy] = useState(false)
  async function open(f: Field) {
    setPick(f)
    if (!lists) try { setLists(await invoke("pr_pick_lists", { repo })) } catch (e) { toastError(e, t("Could not read it")); setPick(null) }
  }
  async function edit(field: Field, add: string[], remove: string[]) {
    setBusy(true)
    try { await invoke("pr_edit_people", { repo, number, field, add, remove }); onChanged() } catch (e) { toastError(e, t("Could not save it")) }
    setBusy(false)
  }
  const rows: [Field, string, string[]][] = [["reviewer", "Reviewers", requested], ["assignee", "Assignees", assignees], ["label", "Labels", labels]]
  const have = pick === "reviewer" ? requested : pick === "assignee" ? assignees : labels
  const options = !lists || !pick ? [] : (pick === "label" ? lists.labels.map((l) => l.name) : lists.people).filter((o) => !have.includes(o))
  return (
    <section id="pr-people" aria-label={t("Reviewers, assignees and labels")} className={card}>
      {rows.map(([f, title, list]) => (
        <div key={f} className="flex flex-col gap-1" data-field={f}>
          <div className="flex items-center justify-between">
            <h2 className={cardTitle}>{t(title)}</h2>
            <Button size="icon-xs" variant="ghost" className="people-add" aria-label={t(`Add ${f}`)} disabled={busy} onClick={() => open(f)}><Plus /></Button>
          </div>
          <div className="flex flex-wrap gap-1">
            {!list.length && !(f === "reviewer" && teams.length) && <span className="text-xs text-muted-foreground">{t("None")}</span>}
            {list.map((x) => (
              <Badge key={x} variant="secondary" className="people-chip gap-0.5 pr-0.5">{x}
                <button aria-label={t(`Remove ${f} {name}`, { name: x })} disabled={busy} onClick={() => edit(f, [], [x])}
                  className="rounded-sm p-0.5 hover:bg-background/60"><X className="size-3" /></button>
              </Badge>
            ))}
            {f === "reviewer" && teams.map((team) => <Badge key={team} variant="outline" title={t("A team: change it on GitHub")}>{team}</Badge>)}
          </div>
        </div>
      ))}
      <CommandDialog open={!!pick} onOpenChange={(o) => { if (!o) setPick(null) }} title={pick ? t(`Add ${pick}`) : ""} description={t("Pick one to add to this pull request")}>
        <Command>
          <CommandInput placeholder={pick === "label" ? t("Find a label…") : t("Find a person…")} />
          <CommandList id="people-list">
            {!lists ? <div className="p-4 text-center text-sm text-muted-foreground">{t("Loading…")}</div> : <CommandEmpty>{t("Nothing to add.")}</CommandEmpty>}
            {options.map((o) => (
              <CommandItem key={o} value={o} className="people-option" onSelect={() => { const f = pick!; setPick(null); edit(f, [o], []) }}>{o}</CommandItem>
            ))}
          </CommandList>
        </Command>
      </CommandDialog>
    </section>
  )
}

// ---------- comments: reactions, threads ----------

const EMOJI: Record<string, string> = { THUMBS_UP: "👍", THUMBS_DOWN: "👎", LAUGH: "😄", HOORAY: "🎉", CONFUSED: "😕", HEART: "❤️", ROCKET: "🚀", EYES: "👀" }
const LABEL: Record<string, string> = { THUMBS_UP: "Thumbs up", THUMBS_DOWN: "Thumbs down", LAUGH: "Laugh", HOORAY: "Hooray", CONFUSED: "Confused", HEART: "Heart", ROCKET: "Rocket", EYES: "Eyes" }

export function Reactions({ list, act }: { list: Reaction[]; act: (action: "react" | "unreact", content: string) => void }) {
  return (
    <div className="reactions flex flex-wrap items-center gap-1">
      {list.map((r) => (
        <button key={r.content} data-content={r.content} aria-pressed={!!r.me} aria-label={`${LABEL[r.content] ? t(LABEL[r.content]) : r.content}: ${r.count}`}
          onClick={() => act(r.me ? "unreact" : "react", r.content)}
          className={cn("reaction rounded-full border px-1.5 text-xs", r.me ? "border-brand/50 bg-brand/10" : "hover:bg-muted")}>{EMOJI[r.content] || r.content} {r.count}</button>
      ))}
      <DropdownMenu>
        <DropdownMenuTrigger render={<Button size="icon-xs" variant="ghost" className="react-add" aria-label={t("Add reaction")}><SmilePlus /></Button>} />
        <DropdownMenuContent align="start" className="w-40">
          {Object.keys(EMOJI).map((c) => <DropdownMenuItem key={c} data-content={c} onClick={() => act("react", c)}>{EMOJI[c]} {t(LABEL[c])}</DropdownMenuItem>)}
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}

/** Edit and Delete for the user's own comment, Reply for any; the result reloads the page part. */
export function CommentTools({ c, onAct, onReply, gitlab }: {
  c: { id: string; body: string; mine: boolean }; onAct: (action: string, extra: { id: string; body?: string }) => Promise<boolean>; onReply?: () => void; gitlab?: boolean
}) {
  const [editing, setEditing] = useState<string | null>(null), [del, setDel] = useState(false), [saving, setSaving] = useState(false), saving1 = useRef(false)
  return (
    <>
      <span className="ml-auto flex items-center gap-0.5">
        {onReply && <Button size="icon-xs" variant="ghost" className="comment-reply" aria-label={t("Reply")} title={t("Reply")} onClick={onReply}><MessageSquareReply /></Button>}
        {c.mine && <Button size="icon-xs" variant="ghost" className="comment-edit" aria-label={t("Edit comment")} title={t("Edit")} onClick={() => setEditing(c.body)}><Pencil /></Button>}
        {c.mine && <Button size="icon-xs" variant="ghost" className="comment-delete" aria-label={t("Delete comment")} title={t("Delete")} onClick={() => setDel(true)}><Trash2 /></Button>}
      </span>
      {editing !== null && (
        <div className="comment-editor order-last flex w-full flex-col gap-1.5">
          <Textarea value={editing} onChange={(e) => setEditing(e.target.value)} aria-label={t("Edit comment")} className="min-h-16 text-sm" />
          <div className="flex gap-2">
            <Button size="xs" className="edit-save" disabled={!editing.trim() || saving}
              onClick={async () => { if (saving1.current) return; saving1.current = true; setSaving(true)
                const ok = await onAct("edit", { id: c.id, body: editing }); saving1.current = false; setSaving(false); if (ok) setEditing(null) }}>{t("Save")}</Button>
            <Button size="xs" variant="outline" onClick={() => setEditing(null)}>{t("Cancel")}</Button>
          </div>
        </div>
      )}
      <Confirm ask={del ? { title: t("Delete comment?"), text: gitlab ? t("It is deleted from the merge request on GitLab for everyone.") : t("It is deleted from the pull request on GitHub for everyone."), label: t("Delete"), run: () => onAct("delete", { id: c.id }) } : null}
        onClose={() => setDel(false)} />
    </>
  )
}

/** The review threads (line comments): reply, resolve, react, and edit or delete your own. */
export function ThreadList({ data, act, gitlab }: { data: Threads | null; act: (action: string, extra: { id: string; body?: string; content?: string }) => Promise<boolean>
  gitlab?: boolean }) {   // a GitLab merge request's threads: no reactions
  const [reply, setReply] = useState<Record<string, string>>({}), [sending, setSending] = useState<string[]>([]), inFlight = useRef(new Set<string>())
  if (!data) return null
  if (!data.threads.length) return null
  return (
    <section id="pr-threads" aria-label={t("Line comment threads")} className="flex flex-col gap-3">
      <h2 className={cardTitle}>{t("Line comments")}</h2>
      {data.threads.map((th) => (
        <article key={th.id} data-thread={th.id} className={cn("pr-thread rounded-lg border bg-card text-sm", th.resolved && "opacity-80")}>
          <header className="flex items-center gap-2 border-b px-3 py-1.5 text-xs">
            <span className="truncate font-mono">{th.path}{th.line ? `:${th.line}` : ""}</span>
            {th.outdated && <Badge variant="outline">{t("outdated")}</Badge>}
            {th.resolved && <Badge variant="secondary">{t("resolved")}</Badge>}
            <Button size="xs" variant="ghost" className="thread-resolve ml-auto" onClick={() => act(th.resolved ? "unresolve" : "resolve", { id: th.id })}>{th.resolved ? t("Unresolve") : t("Resolve")}</Button>
          </header>
          {th.comments.map((c) => (
            <div key={c.id} data-comment={c.id} className="thread-comment flex flex-col gap-1 px-3 py-2">
              <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                <span className="font-medium text-foreground">{c.author}</span><span>{age(secs(c.time))}</span>
                <CommentTools c={c} onAct={act} gitlab={gitlab} />
              </div>
              <Markdown text={c.body} />
              {!gitlab && <Reactions list={c.reactions} act={(a, content) => act(a, { id: c.id, content })} />}
            </div>
          ))}
          <div className="flex items-end gap-2 border-t px-3 py-2">
            <Textarea value={reply[th.id] || ""} onChange={(e) => setReply({ ...reply, [th.id]: e.target.value })} placeholder={t("Write a reply…")}
              aria-label={t("Reply to {path}", { path: th.path })} className="thread-reply-text min-h-9 text-sm" />
            <Button size="sm" variant="outline" className="thread-reply" disabled={!(reply[th.id] || "").trim() || sending.includes(th.id)}
              onClick={async () => {   // the text goes only once it is posted: a failure keeps it, a double click posts once
                if (inFlight.current.has(th.id)) return
                const body = reply[th.id]; inFlight.current.add(th.id); setSending((x) => [...x, th.id])
                const ok = await act("reply", { id: th.id, body }); inFlight.current.delete(th.id); setSending((x) => x.filter((y) => y !== th.id))
                if (ok) setReply((r) => (r[th.id] === body ? { ...r, [th.id]: "" } : r))
              }}>{t("Reply")}</Button>
          </div>
        </article>
      ))}
    </section>
  )
}

// ---------- walkthrough and QA ----------

function usedLine(u: Usage, what: "guided tour" | "QA report") {
  const used = u.input_tokens + u.cached_tokens + u.output_tokens
  return <>{t(u.cached ? `Saved ${what} of` : `New ${what} of`)} <span className="font-mono">{u.sha.slice(0, 7)}</span> · {u.engine}{u.model ? " · " + u.model : ""}
    {" · "}{t("{n} tokens", { n: tokens(used) })} · {u.cost_usd == null ? t("no price reported") : usd(u.cost_usd)}</>
}

/** A walkthrough from one read-only reviewer call, kept per head commit; `ask(refresh)` makes the call. */
/** `onAdd` / `onFix`: what a finding's buttons do (a pending line comment, a fix chat); without them it is only listed. */
/** `onRef`: where a `path:line` in it goes (the PR's Files tab); without it, refs open in the Files panel. */
export function Walkthrough({ id, reviewer, ask, onAdd, onFix, onRef }: {
  id: string; reviewer: Reviewer; ask: (refresh: boolean) => Promise<Summary>; onAdd?: (f: Finding) => void; onFix?: (f: Finding) => void
  onRef?: (path: string, line?: number) => void
}) {
  const [s, setS] = useState<Summary | null>(null), [err, setErr] = useState(""), [busy, setBusy] = useState(false)
  const [layer, setLayer] = useState<keyof Layers>("product"), [q, setQ] = useState("")
  const needle = q.trim().toLowerCase(), keys = Object.keys(LAYER_NAMES) as (keyof Layers)[]
  // find: the lines of every layer holding the text, each a button to its layer
  const hits = s?.layers && needle ? keys.flatMap((k) => s.layers![k].split("\n").filter((l) => l.toLowerCase().includes(needle)).map((line) => ({ k, line: line.trim() }))) : []
  const target = (path: string, line?: number) => { if (!onRef) return false; onRef(path, line); return true }
  const shownRef = useRef<HTMLElement>(null)
  useEffect(() => {   // the matches inside the layer on show, as CSS highlights (the rendered text is never changed)
    const hl = typeof CSS !== "undefined" && "highlights" in CSS ? CSS.highlights : null, el = shownRef.current
    if (!hl) return
    if (!needle || !el) { hl.delete("walk-find"); return }
    const mark = () => {
      const ranges: Range[] = [], walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
      for (let n = walk.nextNode(); n; n = walk.nextNode()) {
        const text = (n.nodeValue || "").toLowerCase()
        for (let at = text.indexOf(needle); at >= 0; at = text.indexOf(needle, at + needle.length)) {
          const r = new Range(); r.setStart(n, at); r.setEnd(n, at + needle.length); ranges.push(r)
        }
      }
      hl.set("walk-find", new Highlight(...ranges))
    }
    mark()
    const seen = new MutationObserver(mark)   // a layer that renders late (a chart) is marked again
    seen.observe(el, { childList: true, subtree: true, characterData: true })
    return () => { seen.disconnect(); hl.delete("walk-find") }
  }, [needle, layer, s])
  async function go(refresh: boolean) {
    setBusy(true); setErr("")
    try { setS(await ask(refresh)) } catch (e) { setErr(errorText(e)) }
    setBusy(false)
  }
  return (
    <div id={id} className="flex flex-col gap-3">
      <div className="flex items-center gap-2">
        <Button id="summary-ask" size="sm" variant={s ? "outline" : "default"} disabled={busy} onClick={() => go(!!s)}>
          {busy ? <Loader2 className="animate-spin" /> : s ? <RefreshCw /> : <Sparkles />}{s ? t("Write again") : t("Write the tour")}</Button>
        <span className="text-xs text-muted-foreground">{t("The reviewer ({who}) reads the diff; it cannot change files. Kept per head commit.", { who: reviewer.engine + (reviewer.model ? " · " + reviewer.model : "") })}</span>
      </div>
      {err && failed(err)}
      {s && <>
        <p id="summary-cost" className="text-xs text-muted-foreground">{usedLine(s, "guided tour")}</p>
        <RefTarget.Provider value={onRef ? target : null}>
        <article className="rounded-lg border bg-card p-4 text-sm"><Markdown text={s.text} /></article>
        {s.layers && <Tabs id={id + "-layers"} value={layer} onValueChange={(v) => setLayer(v as keyof Layers)} className="flex flex-col gap-2">
          <div className="flex flex-wrap items-center gap-2">
            {/* the arrow keys move between the layers */}
            <TabsList aria-label={t("Parts of the tour")} activateOnFocus>
              {keys.map((k) => { const n = hits.filter((h) => h.k === k).length
                return <TabsTrigger key={k} value={k} data-layer={k} className="text-xs">{t(LAYER_NAMES[k])}{needle ? ` ${n}` : ""}</TabsTrigger> })}
            </TabsList>
            <Input id="walk-find" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Find in the tour")} aria-label={t("Find in the tour")} className="ml-auto h-7 max-w-56 text-xs" />
          </div>
          {needle && <ul aria-live="polite" className="flex flex-col gap-1 text-xs">
            {hits.length ? hits.map((h, i) => <li key={i}><button className="walk-hit w-full truncate rounded px-2 py-1 text-left hover:bg-muted" onClick={() => setLayer(h.k)}>
              <span className="text-muted-foreground">{t(LAYER_NAMES[h.k])}:</span> {h.line}</button></li>) : <li className="text-muted-foreground">{t("No matches")}</li>}
          </ul>}
          <article ref={shownRef} role="tabpanel" data-shown={layer} className="rounded-lg border bg-card p-4 text-sm">
            {s.layers[layer] ? <Markdown text={s.layers[layer]} /> : <p className="text-muted-foreground">{t("The reviewer wrote nothing for this layer.")}</p>}</article>
        </Tabs>}
        </RefTarget.Provider>
        {!!s.findings?.length && <section aria-label={t("Findings")} className="flex flex-col gap-2">
          <h3 className="text-xs font-medium text-muted-foreground">{tn(s.findings.length, "{n} finding", "{n} findings")}</h3>
          {s.findings.map((f, i) => (
            <div key={i} data-severity={f.severity} className="finding flex flex-col gap-1.5 rounded-lg border bg-card p-3 text-sm">
              <div className="flex items-center gap-2">
                <Badge variant={f.severity === "P0" || f.severity === "P1" ? "destructive" : "secondary"}>{f.severity}</Badge>
                <span className="min-w-0 flex-1 font-medium">{f.title}</span>
                {onRef ? <button className="finding-ref shrink-0 font-mono text-xs text-brand hover:underline" onClick={() => onRef(f.path, f.line)}>{f.path}:{f.line}</button>
                  : <span className="finding-ref shrink-0 font-mono text-xs text-muted-foreground">{f.path}:{f.line}</span>}
              </div>
              {f.why && <p className="text-muted-foreground">{f.why}</p>}
              {(onAdd || onFix) && <div className="flex gap-2">
                {onAdd && <Button size="xs" variant="outline" className="finding-add" onClick={() => onAdd(f)}><Plus />{t("Add to review")}</Button>}
                {onFix && <Button size="xs" variant="outline" className="finding-fix" onClick={() => onFix(f)}><Wrench />{t("Fix")}</Button>}
              </div>}
            </div>
          ))}
        </section>}
      </>}
    </div>
  )
}

/** QA: an agent starts the PR's app in the sandbox and tries what changed; steps with pass/fail and screenshots. */
/** The steps of a QA pass, each with its verdict and screenshot; `onShot` makes a step with a picture pickable. */
export function QaStepList({ id, r, current = -1, onShot, onStep }: { id?: string; r: Pick<QaReport, "steps" | "shots">; current?: number; onShot?: (shot: number) => void
  onStep?: (i: number) => void }) {   // with onStep, a step with a moment in the video is pickable instead
  return (
    <ol id={id} className="flex flex-col divide-y rounded-lg border bg-card text-sm">
      {r.steps.map((s, i) => {
        const pick = onStep ? (s.at != null ? () => onStep(i) : undefined) : s.shot != null && onShot ? () => onShot(s.shot!) : undefined
        return (
          <li key={i} className={cn("qa-step flex items-start gap-2 px-3 py-2", pick && "cursor-pointer hover:bg-muted/50", i === current && "bg-muted/60")} data-pass={s.pass}
            aria-current={i === current ? "true" : undefined} tabIndex={pick ? 0 : undefined} onClick={pick}
            onKeyDown={(e) => { if ((e.key === "Enter" || e.key === " ") && pick) { e.preventDefault(); pick() } }}>
            {s.pass ? <CircleCheck className="mt-0.5 size-3.5 shrink-0 text-brand" aria-label={t("Passed")} /> : <CircleX className="mt-0.5 size-3.5 shrink-0 text-destructive" aria-label={t("Failed")} />}
            <span className="flex flex-1 flex-col gap-0.5"><span>{i + 1}. {s.action}</span>
              <span className="text-xs text-muted-foreground">{t("Expected: {expected} · Saw: {observed}", { expected: s.expected, observed: s.observed })}</span></span>
            {s.shot != null && r.shots[s.shot] && <img src={r.shots[s.shot]} alt="" className="h-9 shrink-0 rounded border" />}
          </li>
        )
      })}
    </ol>
  )
}

export function PrQa({ repo, number, reviewer, home }: { repo: string; number: number; reviewer: Reviewer; home: string }) {
  const [r, setR] = useState<QaReport | null>(null), [err, setErr] = useState(""), [busy, setBusy] = useState(false), [asking, setAsking] = useState(false)
  // the recording: the screenshot shown, and whether it plays (one screenshot every 1.5 s, stopping at the last)
  const [at, setAt] = useState(0), [playing, setPlaying] = useState(false)
  const count = r?.shots.length || 0
  useEffect(() => {
    if (!playing) return
    const id = window.setInterval(() => setAt((a) => { if (a + 1 >= count) { setPlaying(false); return a } return a + 1 }), 1500)
    return () => clearInterval(id)
  }, [playing, count])
  // with a video: where it is, the step whose moment it last passed, and a seek asked by a click on a step
  const [videoAt, setVideoAt] = useState(0), [seek, setSeek] = useState<{ ms: number; n: number }>()
  const vEnd = r?.video?.times[r.video.times.length - 1] ?? 0   // a moment after the last frame counts as at the end
  const stepAt = r?.video ? r.steps.reduce((k, s, i) => (s.at != null && Math.min(s.at, vEnd) <= videoAt ? i : k), -1) : r?.steps.findIndex((s) => s.shot === at) ?? -1
  // the checkout is someone else's: only claude can be told to load the user's own settings, not the checkout's
  const own = reviewer.engine === "claude-code"
  async function go() {
    setBusy(true); setErr("")
    try { setAt(0); setPlaying(false); setR(await invoke<QaReport>("pr_qa", { repo, number, engine: "claude-code", model: own ? reviewer.model : "", effort: own ? reviewer.effort : "", refresh: !!r, homeOverride: home })) }
    catch (e) { setErr(errorText(e)) }
    setBusy(false)
  }
  return (
    <div id="pr-qa" className="flex flex-col gap-3">
      <div className="flex items-center gap-2">
        <Button id="qa-run" size="sm" variant={r ? "outline" : "default"} disabled={busy} onClick={() => setAsking(true)}>
          {busy ? <Loader2 className="animate-spin" /> : <FlaskConical />}{busy ? t("Testing…") : r ? t("Test again") : t("Run QA")}</Button>
        <span className="text-xs text-muted-foreground">{t("An agent starts the app from the PR's code in the sandbox and tries what changed. Kept per head commit.")}</span>
      </div>
      {err && failed(err)}
      {r && <>
        <p id="qa-cost" className="text-xs text-muted-foreground">{usedLine(r, "QA report")}</p>
        <div className="flex items-start gap-2 rounded-lg border bg-card p-3 text-sm">
          <Badge id="qa-verdict" variant={r.ok ? "secondary" : "destructive"}>{r.ok ? t("Passed") : t("Failed")}</Badge><span>{r.summary}</span>
        </div>
        {r.rules && !r.rules.used && <section id="qa-rules" aria-label={t("QA rules of this repo")} className="flex flex-col gap-2 rounded-lg border border-warning/40 bg-warning/5 p-3 text-xs">
          <p>{t("This pull request's checkout has QA rules. They were not used: read them, and use them only if you trust them. A change to them asks again.")}</p>
          <pre className="max-h-48 overflow-auto rounded border bg-card p-2 font-mono whitespace-pre-wrap">{r.rules.text}</pre>
          <Button id="qa-rules-use" size="xs" variant="outline" className="self-start" disabled={busy}
            onClick={async () => { try { await invoke("pr_qa_rules_confirm", { repo, sha: r.rules!.sha256 }); go() } catch (e) { toastError(e, t("Could not save it")) } }}>
            {t("Use these rules and test again")}</Button>
        </section>}
        <QaStepList id="qa-steps" r={r} current={stepAt} onShot={(shot) => { setPlaying(false); setAt(shot) }}
          onStep={r.video ? (i) => setSeek({ ms: r.steps[i].at ?? 0, n: Date.now() }) : undefined} />
        <section aria-label={t("Recording")} className="flex flex-col gap-2">
          <h2 className={cardTitle}>{t("Recording: {text}", { text: r.recording })}</h2>
          {r.video && <QaVideo video={r.video} steps={r.steps} seek={seek} onAt={setVideoAt} />}
          {count > 0 && !r.video && <>
            <figure id="qa-player" className="flex flex-col gap-2">
              <img src={r.shots[Math.min(at, count - 1)]} alt={t("Screenshot {i} of {n}", { i: Math.min(at, count - 1) + 1, n: count })} className="rounded border" />
              <figcaption className="flex items-center gap-2 text-xs text-muted-foreground">
                <Button id="qa-play" size="xs" variant="outline" onClick={() => { if (!playing && at >= count - 1) setAt(0); setPlaying(!playing) }}>{playing ? t("Pause") : t("Play")}</Button>
                <span>{t("Screenshot {i} of {n}", { i: Math.min(at, count - 1) + 1, n: count })}{stepAt >= 0 ? " · " + t("step {n}", { n: stepAt + 1 }) : ""}</span>
              </figcaption>
            </figure>
            <div id="qa-shots" className="flex gap-1 overflow-x-auto">
              {r.shots.map((src, i) => <button key={i} aria-label={t("Show screenshot {i}", { i: i + 1 })} aria-pressed={i === at} onClick={() => { setPlaying(false); setAt(i) }}
                className={cn("shrink-0 rounded border-2", i === at ? "border-brand" : "border-transparent")}><img src={src} alt="" className="h-12 rounded" /></button>)}
            </div>
          </>}
        </section>
      </>}
      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent id="qa-dialog" className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{t("Run the pull request's code?")}</DialogTitle>
            <DialogDescription>
              {t("The agent runs #{n}'s code on this Mac without asking per command. The sandbox lets it write only in the PR's worktree, but it can read your files and use the network. A PR that changes agent settings is refused. Run QA only for code you would run yourself.", { n: number })}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setAsking(false)}>{t("Cancel")}</Button>
            <Button id="qa-confirm" onClick={() => { setAsking(false); go() }}><FlaskConical />{t("Run QA")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}

// ---------- a run's changes before its PR ----------

/** What a finished run merged, with a walkthrough, before "Push & open PR". */
export function RunReview({ open, onOpenChange, space, log, title, reviewer, home, onOpenPr }: {
  open: boolean; onOpenChange: (o: boolean) => void; space: string; log: { event?: string; base?: unknown; head?: unknown }[]; title: string
  reviewer: Reviewer; home: string; onOpenPr: () => Promise<void>
}) {
  const from = String(log.find((r) => r.event === "worker_start")?.base || "")
  const to = String([...log].reverse().find((r) => r.event === "merged" && r.head)?.head || "")
  const [d, setD] = useState<{ diff: string; truncated: boolean; generated?: string[] } | null>(null), [err, setErr] = useState(""), [tab, setTab] = useState("files"), [busy, setBusy] = useState(false)
  useEffect(() => {
    if (!open || !from || !to) return
    let live = true
    invoke<{ diff: string; truncated: boolean; generated?: string[] }>("git_diff", { cwd: repoOf(space), from, to }).then((x) => live && setD(x), (e) => live && setErr(errorText(e)))
    return () => { live = false }
  }, [open, space, from, to])
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="run-review" className="flex max-h-[90vh] flex-col sm:max-w-5xl">
        <DialogHeader>
          <DialogTitle>{t("Review the run's changes")}</DialogTitle>
          <DialogDescription>{t("Everything the run merged,")} <span className="font-mono">{from.slice(0, 7)}..{to.slice(0, 7)}</span>{t(", before you push it and open a PR.")}</DialogDescription>
        </DialogHeader>
        <Tabs value={tab} onValueChange={(v) => setTab(String(v))} className="min-h-0 flex-1 gap-3 overflow-y-auto">
          <TabsList variant="line" className="h-9 w-full justify-start border-b">
            <TabsTrigger value="files" className="flex-none" data-tab="run-review-files">{t("Files")}</TabsTrigger>
            <TabsTrigger value="walk" className="flex-none" data-tab="run-review-walk">{t("Guided tour")}</TabsTrigger>
          </TabsList>
          <TabsContent value="files">
            {!from || !to ? <p className="p-6 text-center text-sm text-muted-foreground">{t("Nothing is merged yet.")}</p> : err ? failed(err) : !d ? loading
              : <Suspense fallback={loading}><DiffView diff={d.diff} truncated={d.truncated} generated={d.generated} empty={t("The run changed no files.")} scope={space}
                lines={(path, start, end) => invoke<string[]>("git_file_lines", { cwd: repoOf(space), rev: to, path, start, end })} /></Suspense>}
          </TabsContent>
          <TabsContent value="walk">
            {from && to && <Walkthrough id="run-summary" reviewer={reviewer}
              ask={(refresh) => invoke<Summary>("run_summary", { space, from, to, title, ...reviewer, refresh, homeOverride: home })} />}
          </TabsContent>
        </Tabs>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>{t("Close")}</Button>
          <Button id="run-review-pr" disabled={busy || !to} onClick={async () => { setBusy(true); await onOpenPr(); setBusy(false); onOpenChange(false) }}>
            {busy ? <Loader2 className="animate-spin" /> : <GitPullRequestArrow />}{t("Push & open PR")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
