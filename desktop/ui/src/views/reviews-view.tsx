import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react"
import { SegPill } from "@/components/ui/seg-pill"
import { Bookmark, CircleCheck, Copy, CircleDot, CircleX, Columns2, ExternalLink, GitMerge, GitPullRequest, Loader2, MessageCircleQuestion, MessageSquareText, MoreHorizontal, RefreshCw, ScrollText, Search, ThumbsUp, Trash2, Wrench, X } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { GuidelinesDialog } from "@/components/review-guidelines"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Textarea } from "@/components/ui/textarea"
import { Markdown } from "@/components/markdown"
import type { Comment } from "@/components/diff-view"
import { age, base } from "@/lib/format"
import { cachedDiff, keepDiff, type CachedDiff } from "@/lib/diff-cache"
import { useKept } from "@/lib/chat-store"
import { invoke, openUrl } from "@/lib/tauri"
import { inField, shortcutOn } from "@/lib/shortcuts"
import { t, tn } from "@/lib/i18n"
import { cn } from "@/lib/utils"
import { type Finding, AutoFixCard, CommentTools, Confirm, failed, FixPushCard, loading, MergeCard, PeopleCard, PrQa, Reactions, StackCard, ThreadList, Walkthrough,
  type Reaction, type Reviewer, type Threads } from "@/views/pr-panels"
import { Late, SkeletonRows } from "@/components/ui/skeleton"
import { ChecksProgress } from "@/components/checks-progress"
import { toastError, errorText, signedOut } from "@/lib/errors"
import { copyCommand } from "@/components/setup-checklist"

const DiffView = lazy(() => import("@/components/diff-view").then((m) => ({ default: m.DiffView })))

// shapes of the reviews commands (src-tauri/src/reviews.rs)
type Checks = "pass" | "fail" | "pending" | "none"
export type PrRow = { number: number; title: string; author: string; updated: string; head: string; base: string; draft: boolean; review: string; checks: Checks; sha: string; url: string }
type ThreadItem = { author: string; body: string; time: string; kind: string; id?: string; mine?: boolean; reactions?: Reaction[] }
type Pr = PrRow & { body: string; state: string; mergeable: string; additions: number; deletions: number; files: number | null; thread: ThreadItem[]
  auto: boolean; labels: string[]; assignees: string[]; requested: string[]; teams: string[]; host?: "gitlab"
  approval?: { approved_by: string[]; approved: boolean; approvals_left?: number | null } }   // GitLab: who approved, and whether you did
type Check = { name: string; state: string; bucket: string; link: string; workflow: string }
export type { Reviewer }
type View = { name: string; list: string; query: string }

const LISTS = [{ value: "review", label: "To review", title: "Review requested from you or one of your teams" },
  { value: "attention", label: "Needs work", title: "Yours or waiting for your review, with a failing check, a change request or conflicts" },
  { value: "team", label: "Your team", title: "Review requested from one of your teams, not from you" },
  { value: "mine", label: "Yours", title: "Your open pull requests" }, { value: "all", label: "All open", title: "All open pull requests" },
  { value: "recent", label: "Recent", title: "Pull requests you opened here lately" }]
const EMPTY: Record<string, string> = { review: "No one asked you to review a pull request.", attention: "Nothing needs your attention.", team: "No team asked for a review.",
  mine: "None of your pull requests are open here.", all: "No open pull requests.", recent: "You have not opened a pull request here yet." }
const QUALIFIERS = ["author:", "label:", "base:", "head:", "review-requested:", "assignee:", "milestone:", "is:draft", "is:merged", "is:closed"]
const PEOPLE = ["author", "review-requested", "assignee"]
type Lists = { labels: string[]; people: string[]; branches: string[]; milestones: string[] }
/** Suggestions for the last word of a search: qualifier names, then labels, people (and @me), branches or milestones for one. */
export function suggest(word: string, lists: Lists): string[] {
  const m = /^([a-z-]+):(.*)$/.exec(word)
  if (!m) return word ? QUALIFIERS.filter((q) => q.startsWith(word) && q !== word) : []
  const [, key, rest] = m
  const values = key === "label" ? lists.labels : PEOPLE.includes(key) ? ["@me", ...lists.people] : key === "base" || key === "head" ? lists.branches : key === "milestone" ? lists.milestones : []
  return values.filter((v) => v.toLowerCase().startsWith(rest.toLowerCase()) && v !== rest).slice(0, 8)
    .map((v) => `${key}:${/[\s"]/.test(v) ? JSON.stringify(v) : v}`)
}
const VIEWS_KEY = "practorum.prViews", RECENT_KEY = "practorum.prRecent", RECENT_MAX = 20, VIEWS_MAX = 20
const stored = <T,>(key: string, fallback: T): T => { try { return JSON.parse(localStorage.getItem(key) || "") ?? fallback } catch { return fallback } }
const METHODS = [{ value: "squash", label: "Squash and merge" }, { value: "merge", label: "Merge commit" }, { value: "rebase", label: "Rebase and merge" }]
const DECISION: Record<string, string> = { APPROVED: "Approved", CHANGES_REQUESTED: "Changes requested", REVIEW_REQUIRED: "Review required" }
const PR_STATE: Record<string, string> = { MERGED: "merged", CLOSED: "closed" }
// a check's state from gh (GitHub) or glab (GitLab job status), in words the page can translate
const CHECK_STATE: Record<string, string> = { SUCCESS: "passed", FAILURE: "failed", FAILED: "failed", IN_PROGRESS: "in progress", RUNNING: "in progress",
  PENDING: "pending", QUEUED: "queued", CREATED: "queued", PREPARING: "queued", SCHEDULED: "queued", REQUESTED: "queued", EXPECTED: "expected",
  WAITING: "waiting", WAITING_FOR_RESOURCE: "waiting", SKIPPED: "skipped", MANUAL: "manual", CANCELLED: "cancelled", CANCELED: "cancelled",
  NEUTRAL: "neutral", ERROR: "error", TIMED_OUT: "timed out", ACTION_REQUIRED: "action required", STALE: "stale", STARTUP_FAILURE: "failed to start" }
const secs = (iso: string) => Date.parse(iso) / 1000 || 0

function ChecksIcon({ state }: { state: Checks }) {
  if (state === "pass") return <CircleCheck className="size-3.5 text-brand" aria-label={t("Checks passed")} />
  if (state === "fail") return <CircleX className="size-3.5 text-destructive" aria-label={t("A check failed")} />
  if (state === "pending") return <CircleDot className="size-3.5 text-warning" aria-label={t("Checks running")} />
  return null
}

/** The brief for "Fix with agent": the picked line comments and conversation comments. */
/** A conversation item that stays the same when new ones come in (a pick for a fix is not an index that shifts). */
const itemKey = (x: ThreadItem) => x.id || `${x.author}@${x.time}`
function fixBrief(pr: Pr, lines: Comment[], notes: ThreadItem[]) {
  const head = `Pull request #${pr.number} "${pr.title}" (branch ${pr.head} into ${pr.base}). You are on its branch.`
  // like the diff view's own message, without loading the diff view for it
  const parts = [lines.length ? "Line comments:\n\n" + lines.map((c) => `- ${c.path}:${c.line}${c.kind === "-" ? " (removed line)" : ""}\n  > ${c.text.trim()}\n  ${c.note.trim()}`).join("\n\n") : "",
    notes.length ? "Review comments:\n\n" + notes.map((n) => `- ${n.author} (${n.kind.replace("_", " ")}):\n  ${n.body.trim().replace(/\n/g, "\n  ")}`).join("\n\n") : ""]
  return `${head}\nAddress these review comments, then say what you changed.\n\n${parts.filter(Boolean).join("\n\n")}`
}

/** Open pull requests of the project's repo: read, review, merge, or hand comments to an agent. */
export function ReviewsView({ repo, repoSwitcher, reviewer, home, onFix, request, onTile, onAsk }: {
  repo: string; reviewer: Reviewer; home: string; onFix: (cwd: string, brief: string) => Promise<void>
  onAsk?: (repo: string, number: number) => Promise<void>   // the Q&A chat about a pull request
  repoSwitcher?: React.ReactNode   // the project switcher, while the sidebar that holds it is folded
  request?: { repo: string; number: number; n: number } | null   // a pull request to open (a notification, the Inbox)
  onTile?: (repo: string, number: number) => void   // put the open PR in a chat tile
}) {
  const [list, setList] = useState("review"), [query, setQuery] = useState(""), [text, setText] = useState("")
  // what the search box can suggest, read the first time it gets focus; the highlighted suggestion
  const [lists, setLists] = useState<Lists | null>(null), [hi, setHi] = useState(0), [focus, setFocus] = useState(false)
  const word = text.split(" ").pop() || "", hints = focus && lists ? suggest(word, lists) : []
  const loadLists = () => {
    if (lists || !repo) return
    setLists({ labels: [], people: [], branches: [], milestones: [] })
    invoke<{ labels: { name: string }[]; people: string[]; milestones?: string[] }>("pr_pick_lists", { repo })
      .then((p) => setLists((l) => ({ ...l!, labels: p.labels.map((x) => x.name), people: p.people, milestones: p.milestones || [] })), () => {})
    invoke<{ branches: string[] }>("git_pr_bases", { cwd: repo }).then((b) => setLists((l) => ({ ...l!, branches: b.branches })), () => {})
  }
  const take = (s: string) => { setText(text.slice(0, text.length - word.length) + s + (s.endsWith(":") ? "" : " ")); setHi(0) }
  const [views, setViews] = useState<View[]>(() => stored(VIEWS_KEY, [])), [naming, setNaming] = useState<string | null>(null)
  const [guides, setGuides] = useState(false)
  const [rows, setRows] = useState<PrRow[] | null>(null), [listErr, setListErr] = useState(""), [listOut, setListOut] = useState(false)
  const [open, setOpen] = useState<number | null>(null)
  const [host, setHost] = useState({ repo: "", name: "" })   // GitLab has merge requests (!N) and no team review requests
  useEffect(() => { if (repo) invoke<string>("pr_host", { repo }).then((name) => setHost({ repo, name }), () => {}) }, [repo])
  const gl = host.repo === repo && host.name === "gitlab"
  useEffect(() => { if (gl && list === "team") setList("review") }, [gl, list])
  const loads = useRef(0)   // only the newest list read lands: a late answer for another tab or project is dropped
  const load = useCallback(async () => {
    if (!repo) return
    const n = ++loads.current
    setRows(null); setListErr(""); setListOut(false)
    if (list === "recent") { setRows(stored<Record<string, PrRow[]>>(RECENT_KEY, {})[repo] || []); return }
    try { const r = await invoke<PrRow[]>("pr_list", { repo, filter: list, query }); if (n === loads.current) setRows(r) }
    catch (e) { if (n === loads.current) { setListErr(errorText(e)); setListOut(signedOut(e)); setRows([]) } }
  }, [repo, list, query])
  useEffect(() => { load() }, [load])
  useEffect(() => { setOpen(request && request.repo === repo ? request.number : null) }, [repo, request])
  // keys outside text fields: o g open on GitHub, c l copy the link (two keys within a second), j / k the next or previous PR
  const keys = useRef<(e: KeyboardEvent) => void>(() => {}), first = useRef({ key: "", at: 0 })
  keys.current = (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey || inField(e.target) || document.querySelector('[role="dialog"], [role="menu"], [role="listbox"]') || !rows) return
    const k = e.key.toLowerCase(), i = rows.findIndex((r) => r.number === open), cur = rows[i], was = first.current
    first.current = { key: "", at: 0 }
    const chord = (a: string, b: string, id: string) => was.key === a && k === b && Date.now() - was.at < 1000 && shortcutOn(id)
    if (cur && chord("o", "g", "pr-github")) { e.preventDefault(); openUrl(cur.url); return }
    if (cur && chord("c", "l", "pr-copy-link")) {
      e.preventDefault(); navigator.clipboard.writeText(cur.url).then(() => toast.success(t("Link copied")), () => toast.error(t("Could not copy"))); return }
    if ((k === "j" && shortcutOn("pr-next")) || (k === "k" && shortcutOn("pr-prev"))) {
      const next = rows[i < 0 ? 0 : Math.max(0, Math.min(rows.length - 1, i + (k === "j" ? 1 : -1)))]
      if (next) { e.preventDefault(); setOpen(next.number) }
      return
    }
    if (k === "o" || k === "c") first.current = { key: k, at: Date.now() }
  }
  useEffect(() => { const on = (e: KeyboardEvent) => keys.current(e); addEventListener("keydown", on); return () => removeEventListener("keydown", on) }, [])
  const seen = useCallback((r: PrRow) => {   // the recently viewed list, kept on this Mac per project
    const all = stored<Record<string, PrRow[]>>(RECENT_KEY, {})
    all[repo] = [r, ...(all[repo] || []).filter((x) => x.number !== r.number)].slice(0, RECENT_MAX)
    try { localStorage.setItem(RECENT_KEY, JSON.stringify(all)) } catch { /* storage full: kept for this session only */ }
  }, [repo])
  const saveViews = (v: View[]) => { setViews(v); try { localStorage.setItem(VIEWS_KEY, JSON.stringify(v)) } catch { /* storage full: kept for this session only */ } }
  const pickList = (l: string) => { setList(l); setQuery(""); setText("") }
  const active = views.find((v) => v.list === list && v.query === query && query)
  async function search(e: React.FormEvent) {
    e.preventDefault()
    const q = text.trim()
    if (/^https?:\/\//i.test(q)) {   // a pasted link opens that pull request, if it is in this project's repo
      try { setOpen(await invoke<number>("pr_from_link", { repo, url: q })); setText("") } catch (err) { toastError(err, t("Could not open that pull request")) }
      return
    }
    if (list === "recent") setList("all")
    setQuery(q)
  }

  return (
    <div id="reviews" className="flex h-full min-h-0">
      {repo && <GuidelinesDialog open={guides} onOpenChange={setGuides} repo={repo} engine={reviewer.engine} model={reviewer.model} home={home} />}
      <aside className="flex w-80 shrink-0 flex-col border-r bg-sidebar">
        <div className="flex flex-col gap-2 border-b p-3">
          {repoSwitcher}
          <div className="flex items-center gap-2">
            <div role="group" aria-label={t("Which pull requests")} className="relative isolate grid min-w-0 flex-1 grid-cols-3 rounded-md border p-0.5">
              <SegPill className="rounded-md bg-secondary" />
              {LISTS.filter((l) => !(gl && l.value === "team")).map((l) => (
                <Button key={l.value} size="xs" variant="ghost" className="aria-pressed:text-foreground aria-pressed:hover:bg-transparent px-1" data-list={l.value} title={t(l.title)}
                  aria-pressed={list === l.value && !active} onClick={() => pickList(l.value)}>{t(l.label)}</Button>
              ))}
            </div>
            <Button id="pr-refresh" size="icon-xs" variant="ghost" aria-label={t("Refresh")} title={t("Refresh")} onClick={load}><RefreshCw /></Button>
            {repo && <Button id="pr-guidelines" size="icon-xs" variant="ghost" aria-label={t("Review guidelines")} title={t("Review guidelines")} onClick={() => setGuides(true)}><ScrollText /></Button>}
          </div>
          <form onSubmit={search} className="flex items-center gap-1" role="search">
            <div className="relative flex-1">
            <Input id="pr-search" value={text} onChange={(e) => { setText(e.target.value); setHi(0) }} placeholder={t("Search (label:bug) or paste a PR link")}
              aria-label={t("Search pull requests with GitHub qualifiers, or paste a pull request link")} className="h-7 text-xs"
              role="combobox" aria-expanded={hints.length > 0} aria-controls="pr-suggest" aria-autocomplete="list"
              onFocus={() => { setFocus(true); loadLists() }} onBlur={() => setTimeout(() => setFocus(false), 150)}
              onKeyDown={(e) => {
                if (!hints.length) return
                if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); setHi((i) => (i + (e.key === "ArrowDown" ? 1 : hints.length - 1)) % hints.length) }
                else if (e.key === "Enter" || e.key === "Tab") { e.preventDefault(); take(hints[Math.min(hi, hints.length - 1)]) }
                else if (e.key === "Escape") { e.preventDefault(); setFocus(false) }
              }} />
            {hints.length > 0 && <ul id="pr-suggest" role="listbox" aria-label={t("Search suggestions")} className="absolute top-8 right-0 left-0 z-20 rounded-md border bg-popover p-1 text-xs shadow-md">
              {hints.map((s, i) => <li key={s} role="option" aria-selected={i === hi} className={cn("pr-suggest cursor-pointer rounded px-2 py-1 font-mono", i === hi && "bg-muted")}
                onMouseDown={(e) => { e.preventDefault(); take(s) }}>{s}</li>)}
            </ul>}
            </div>
            <Button type="submit" size="icon-xs" variant="ghost" aria-label={t("Search")}><Search /></Button>
            {query && <Button id="view-save" type="button" size="icon-xs" variant="ghost" aria-label={t("Save this search as a view")} title={t("Save as a view")}
              disabled={!!active} onClick={() => setNaming("")}><Bookmark /></Button>}
          </form>
          {views.length > 0 && (
            <div role="group" aria-label={t("Saved views")} className="flex flex-wrap gap-1">
              {views.map((v) => (
                <span key={v.name} className={cn("saved-view flex items-center rounded-full border text-xs", active === v && "border-brand/60 bg-brand/10")}>
                  <button className="view-open py-0.5 pl-2" data-name={v.name} aria-pressed={active === v} title={v.query}
                    onClick={() => { setList(v.list); setQuery(v.query); setText(v.query) }}>{v.name}</button>
                  <button className="view-delete rounded-full p-1 hover:bg-muted" aria-label={t("Delete view {name}", { name: v.name })}
                    onClick={() => saveViews(views.filter((x) => x !== v))}><X className="size-3" /></button>
                </span>
              ))}
            </div>
          )}
        </div>
        <div id="pr-list" className="flex-1 overflow-y-auto p-2">
          {!repo && <p className="px-2 py-6 text-center text-xs text-muted-foreground">{t("Choose a project to see its pull requests.")}</p>}
          {repo && <SkeletonRows loading={rows === null} />}
          {listErr && <div id="pr-error" role="alert" className="m-1 flex flex-col items-start gap-2 rounded-md border border-destructive/40 bg-destructive/5 p-3 text-sm text-destructive">
            <p className="break-words">{listErr}</p>
            {listOut && <Button id="pr-signin" size="xs" variant="outline" onClick={() => copyCommand(gl ? "glab auth login" : "gh auth login")}>{t("Copy sign-in command")}</Button>}
          </div>}
          {rows && !rows.length && !listErr && <p className="px-2 py-6 text-center text-xs text-muted-foreground">
            {query ? t("No pull requests match this search.") : t(EMPTY[list])}</p>}
          {rows?.map((r) => (
            <button key={r.number} data-number={r.number} onClick={() => setOpen(r.number)} aria-current={open === r.number || undefined}
              className={cn("pr-row flex w-full flex-col gap-0.5 rounded-md px-2 py-1.5 text-left text-sm hover:bg-sidebar-accent", open === r.number && "bg-sidebar-accent")}>
              <span className="flex w-full items-center gap-1.5">
                <GitPullRequest className={cn("size-3.5 shrink-0", r.draft ? "text-muted-foreground" : "text-brand")} />
                <span className="flex-1 truncate">{r.title}</span>
                <ChecksIcon state={r.checks} />
              </span>
              <span className="flex items-center gap-1.5 pl-5 text-meta text-muted-foreground">
                <span className="font-mono">{gl ? "!" : "#"}{r.number}</span><span className="truncate">{r.author}</span>
                {r.draft && <span>· {t("draft")}</span>}
                {DECISION[r.review] && <span className="truncate">· {t(DECISION[r.review])}</span>}
                <span className="ml-auto shrink-0">{age(secs(r.updated))}</span>
              </span>
            </button>
          ))}
        </div>
      </aside>
      <div className="min-w-0 flex-1 overflow-y-auto">
        {open !== null && repo
          ? <PrDetail key={`${repo}#${open}`} repo={repo} number={open} reviewer={reviewer} home={home} onFix={onFix} onAsk={onAsk} onChanged={load} onOpen={setOpen} onSeen={seen}
              onTile={onTile && (() => onTile(repo, open))} />
          : <div className="flex h-full flex-col items-center justify-center gap-2 p-8 text-center text-sm text-muted-foreground">
              <GitPullRequest className="size-5" />{t("Pick a pull request to read its conversation, files, checks and a guided tour.")}</div>}
      </div>
      <Dialog open={naming !== null} onOpenChange={(o) => { if (!o) setNaming(null) }}>
        <DialogContent id="view-dialog" className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>{t("Save view")}</DialogTitle>
            <DialogDescription>{t("Keeps this list and search as a view of its own:")} <span className="font-mono">{query}</span></DialogDescription>
          </DialogHeader>
          <form className="contents" onSubmit={(e) => {
            e.preventDefault()
            const name = (naming || "").trim()
            if (!name) return
            if (views.length >= VIEWS_MAX) { toast.error(t("You can keep {n} views. Delete one to save another.", { n: VIEWS_MAX })); return }
            saveViews([...views.filter((v) => v.name !== name), { name, list, query }]); setNaming(null)
          }}>
            <Input id="view-name" value={naming || ""} maxLength={40} onChange={(e) => setNaming(e.target.value)} aria-label={t("View name")} placeholder={t("View name")} autoFocus />
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setNaming(null)}>{t("Cancel")}</Button>
              <Button id="view-save-ok" type="submit" disabled={!(naming || "").trim()}>{t("Save")}</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  )
}

const STATE_ASK: Record<string, (n: number, method: string) => { title: string; text: string; label: string }> = {
  auto_on: (n, m) => ({ title: t("Turn on auto-merge for #{n}?", { n }), text: t("GitHub merges it ({method}) once its required checks and reviews pass.", { method: m.toLowerCase() }), label: t("Turn on") }),
  auto_off: (n) => ({ title: t("Turn off auto-merge for #{n}?", { n }), text: t("It then waits for someone to merge it."), label: t("Turn off") }),
  ready: (n) => ({ title: t("Mark #{n} ready for review?", { n }), text: t("It stops being a draft; reviewers can be asked."), label: t("Mark ready") }),
  draft: (n) => ({ title: t("Convert #{n} to a draft?", { n }), text: t("It cannot be merged while it is a draft."), label: t("Convert to draft") }),
  close: (n) => ({ title: t("Close #{n}?", { n }), text: t("It is closed on GitHub without merging. Its branch stays, and it can be reopened."), label: t("Close") }),
  reopen: (n) => ({ title: t("Reopen #{n}?", { n }), text: t("It is open on GitHub again."), label: t("Reopen") }),
}

// the same questions for a GitLab merge request (!n, GitLab's own words)
const GL_STATE_ASK: Record<string, (n: number, method: string) => { title: string; text: string; label: string }> = {
  ...STATE_ASK,
  auto_on: (n, m) => ({ title: t("Turn on auto-merge for !{n}?", { n }), text: t("GitLab merges it ({method}) once its pipeline and approvals allow it.", { method: m.toLowerCase() }), label: t("Turn on") }),
  auto_off: (n) => ({ title: t("Turn off auto-merge for !{n}?", { n }), text: t("It then waits for someone to merge it."), label: t("Turn off") }),
  ready: (n) => ({ title: t("Mark !{n} ready for review?", { n }), text: t("It stops being a draft; reviewers can be asked."), label: t("Mark ready") }),
  draft: (n) => ({ title: t("Convert !{n} to a draft?", { n }), text: t("It cannot be merged while it is a draft."), label: t("Convert to draft") }),
  close: (n) => ({ title: t("Close !{n}?", { n }), text: t("It is closed on GitLab without merging. Its branch stays, and it can be reopened."), label: t("Close") }),
  reopen: (n) => ({ title: t("Reopen !{n}?", { n }), text: t("It is open on GitLab again."), label: t("Reopen") }),
}

/** The ids of chat tiles that hold a pull request: `pr:<repo>#<number>`. */
export const prTileId = (repo: string, number: number) => `pr:${repo}#${number}`
export function prOfTile(id: string): { repo: string; number: number } | null {
  const at = id.lastIndexOf("#"), number = Number(id.slice(at + 1))
  return id.startsWith("pr:") && at > 3 && Number.isInteger(number) && number > 0 ? { repo: id.slice(3, at), number } : null
}

/** A pull request in a chat tile: the page Reviews shows, under the tile's handle and close button. */
export function PrTile({ repo, number, reviewer, home, onFix, onAsk, handle, onOpen, onClose }: {
  repo: string; number: number; reviewer: Reviewer; home: string; onFix: (cwd: string, brief: string) => Promise<void>; onAsk?: (repo: string, number: number) => Promise<void>
  handle: React.ReactNode; onOpen: (n: number) => void; onClose: () => void
}) {
  return (
    <section className="pr-tile flex h-full flex-col" data-pr={prTileId(repo, number)} aria-label={t("Pull request #{n}", { n: number })}>
      <div className="flex h-10 shrink-0 items-center gap-1.5 border-b px-2 text-sm">
        {handle}<GitPullRequest className="size-3.5 shrink-0 text-brand" />
        <span className="truncate text-muted-foreground">{base(repo)} <span className="font-mono">#{number}</span></span>
        <Button size="icon-sm" variant="ghost" aria-label={t("Close tile")} className="close-tile ml-auto" onClick={onClose}><X /></Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <PrDetail key={prTileId(repo, number)} repo={repo} number={number} reviewer={reviewer} home={home} onFix={onFix} onAsk={onAsk} onChanged={() => {}} onOpen={onOpen} onSeen={() => {}} />
      </div>
    </section>
  )
}

function PrDetail({ repo, number, reviewer, home, onFix, onAsk, onChanged, onOpen, onSeen, onTile }: {
  repo: string; number: number; reviewer: Reviewer; home: string; onFix: (cwd: string, brief: string) => Promise<void>; onChanged: () => void
  onAsk?: (repo: string, number: number) => Promise<void>
  onOpen: (n: number) => void; onSeen: (r: PrRow) => void; onTile?: () => void
}) {
  const [pr, setPr] = useState<Pr | null>(null), [err, setErr] = useState("")
  const [tab, setTab] = useState("conversation"), [focus, setFocus] = useState<{ path: string; line?: number; n: number }>()   // a walkthrough ref to show in Files
  // the unsent review (line comments, body, conversation draft) outlives the page: kept per pull request until it is sent
  const draftKey = prTileId(repo, number)
  const [lines, setLines] = useKept<(Comment & { pick: boolean })[]>(draftKey, "lines", [])   // line comments for the review, each pickable for a fix
  const [moved, setMoved] = useState(false)   // the head moved under a review with line comments: they wait, unsent
  const [posting, setPosting] = useState<Comment[]>([])   // line comments of the review being sent now
  const [picked, setPicked] = useState<Set<string>>(new Set())             // conversation items picked for a fix, by itemKey
  const [body, setBody] = useKept(draftKey, "body", ""), [busy, setBusy] = useState(""), [version, setVersion] = useState(0)
  const [method, setMethod] = useState("squash"), [confirm, setConfirm] = useState(false)
  const [ask, setAsk] = useState<{ title: string; text: string; label: string; run: () => void } | null>(null)
  const [threads, setThreads] = useState<Threads | null>(null), [threadsErr, setThreadsErr] = useState(""), [note, setNote] = useKept(draftKey, "note", "")
  const [commenting, setCommenting] = useState(false), posting1 = useRef(false)   // the ref: a second click lands before the button is disabled
  const load = useCallback(async () => {
    try { setPr(await invoke<Pr>("pr_view", { repo, number })); setErr("") } catch (e) { setErr(errorText(e)) }
  }, [repo, number])
  const loadThreads = useCallback(() => {
    invoke<Threads>("pr_threads", { repo, number }).then((t) => { setThreads(t); setThreadsErr("") }, (e) => setThreadsErr(errorText(e)))
  }, [repo, number])
  const gl = pr?.host === "gitlab"   // a GitLab merge request: no reactions, people pickers, stacks or state menu (GitHub only)
  useEffect(() => { load() }, [load])
  useEffect(() => { if (pr) loadThreads() }, [!!pr, loadThreads])   // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (pr) onSeen({ number: pr.number, title: pr.title, author: pr.author, updated: new Date().toISOString(), head: pr.head, base: pr.base,
    draft: pr.draft, review: pr.review, checks: pr.checks, sha: pr.sha, url: pr.url }) }, [pr?.number, pr?.sha])   // eslint-disable-line react-hooks/exhaustive-deps
  if (err) return <p role="alert" className="m-6 rounded-md border border-destructive/40 bg-destructive/5 p-3 text-sm text-destructive">{err}</p>
  if (!pr) return <Late><p className="flex items-center justify-center gap-2 p-8 text-sm text-muted-foreground"><Loader2 className="size-4 animate-spin" />{t("Loading #{n}", { n: number })}</p></Late>

  async function act(name: string, fn: () => Promise<string>) {
    setBusy(name)
    try { toast.success(await fn()); load(); onChanged(); setVersion((v) => v + 1) }
    catch (e) { if (String(e).startsWith("head moved")) setMoved(true); toastError(e, t("Could not do that")) }
    setBusy("")
  }
  const review = (event: "approve" | "unapprove" | "request_changes" | "comment") => act(event, async () => {
    const sent = lines, comments = sent.map((c) => ({ path: c.path, line: c.line, side: c.kind === "-" ? "LEFT" : "RIGHT", body: c.note, ...(c.old ? { old_line: c.old } : {}) }))
    // shown at once as posting, and gone from the kept draft (a second view of this PR cannot send them again); on an
    // error they come back as unsent, ahead of any added meanwhile; not the ones GitLab took before it refused one
    const said = body
    let posted = 0
    setPosting(sent); setLines([]); setBody("")
    try {
      const part = await invoke<{ posted: number; error: string } | null>("pr_review", { repo, number, event, body: said, comments, sha: pr.sha })
      if (part) { posted = part.posted; throw part.error }
    }
    catch (e) { setLines((now) => [...sent.slice(posted), ...now]); setBody((b) => b || said); throw e }
    finally { setPosting([]) }
    return event === "approve" ? t("Approved") : event === "unapprove" ? t("Approval revoked") : event === "request_changes" ? t("Asked for changes") : t("Review sent")
  })
  // tied to the head shown: a commit pushed since is refused (head moved), never merged unseen
  const merge = () => { setConfirm(false); act("merge", () => invoke<string>("pr_merge", { repo, number, method, sha: pr.sha })) }
  const fixLines = lines.filter((c) => c.pick), fixNotes = pr.thread.filter((x) => picked.has(itemKey(x)))
  const fixWith = (brief: string) => act("fix", async () => {
    const cwd = await invoke<string>("pr_fix_worktree", { repo, number })
    await onFix(cwd, brief)
    return t("An agent is on it in a chat")
  })
  const fix = () => fixWith(fixBrief(pr, fixLines, fixNotes))
  // a finding of the walkthrough: a pending line comment, or a fix chat of its own
  const addFinding = (f: Finding) => {
    const key = `finding:${f.path}:${f.line}:${f.title}`
    setLines((old) => [...old.filter((o) => o.key !== key), { key, path: f.path, line: f.line, kind: "+", text: "", note: f.why ? `${f.title}: ${f.why}` : f.title, pick: true }])
    toast.success(t("Added to your review"))
  }
  const fixFinding = (f: Finding) => fixWith(`Pull request #${pr.number} "${pr.title}" (branch ${pr.head} into ${pr.base}). You are on its branch.\n`
    + "An automated review of it found the problem below. Check that it is real; if it is, fix it, then say what you changed.\n\n"
    + `- [${f.severity}] ${f.path}:${f.line} ${f.title}\n  ${f.why}`)
  const setState = (action: string) => setAsk({ ...(gl ? GL_STATE_ASK : STATE_ASK)[action](pr.number, t(METHODS.find((m) => m.value === method)?.label || method)),
    run: () => act(action, () => invoke<string>("pr_set_state", { repo, number, action, method })) })
  /** true once GitHub took it: only then does a caller clear its box */
  const commentAct = async (action: string, extra: { id?: string; body?: string; content?: string }) => {
    try { await invoke("pr_comment_act", { repo, number, action, ...extra }); load(); loadThreads(); return true } catch (e) { toastError(e, t("Could not save it")); return false }
  }
  const needsText = !body.trim() && !lines.length
  const open = pr.state === "OPEN"
  const ref = `${gl ? "!" : "#"}${pr.number}`
  const methods = gl ? METHODS.filter((m) => m.value !== "rebase") : METHODS

  return (
    <div id="pr-detail" data-number={pr.number} className="mx-auto flex max-w-6xl flex-col gap-4 p-6">
      <div className="flex flex-col gap-1">
        <div className="flex items-start gap-2">
          <h1 className="flex-1 text-page font-semibold tracking-tight">{pr.title} <span className="font-mono text-muted-foreground">{ref}</span></h1>
          {onAsk && <Button id="pr-ask" size="xs" variant="ghost" disabled={busy === "ask"} title={t("A read-only chat in the pull request's checkout that already holds its description and diff")}
            onClick={async () => { setBusy("ask"); try { await onAsk(repo, number) } catch (e) { toastError(e, t("Could not start the chat")) } setBusy("") }}>
            {busy === "ask" ? <Loader2 className="animate-spin" /> : <MessageCircleQuestion />}{t("Ask about this PR")}</Button>}
          {onTile && <Button id="pr-tile" size="xs" variant="ghost" title={t("Show this pull request in a tile beside your chats")} onClick={onTile}><Columns2 />{t("Open in tile")}</Button>}
          <Button size="xs" variant="ghost" onClick={() => openUrl(pr.url)}><ExternalLink />{gl ? "GitLab" : "GitHub"}</Button>
          <DropdownMenu>
            <DropdownMenuTrigger render={<Button id="pr-more" size="icon-xs" variant="outline" aria-label={t("More pull request actions")}><MoreHorizontal /></Button>} />
            <DropdownMenuContent align="end" className="w-52">
              {open && <DropdownMenuItem id="pr-auto" onClick={() => setState(pr.auto ? "auto_off" : "auto_on")}>{pr.auto ? t("Turn off auto-merge") : t("Turn on auto-merge")}</DropdownMenuItem>}
              {open && (pr.draft
                ? <DropdownMenuItem id="pr-ready" onClick={() => setState("ready")}>{t("Mark ready for review")}</DropdownMenuItem>
                : <DropdownMenuItem id="pr-draft" onClick={() => setState("draft")}>{t("Convert to draft")}</DropdownMenuItem>)}
              {open ? <DropdownMenuItem id="pr-close" variant="destructive" onClick={() => setState("close")}>{gl ? t("Close merge request") : t("Close pull request")}</DropdownMenuItem>
                : pr.state === "CLOSED" && <DropdownMenuItem id="pr-reopen" onClick={() => setState("reopen")}>{gl ? t("Reopen merge request") : t("Reopen pull request")}</DropdownMenuItem>}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
        <p className="flex flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
          <span>{pr.author}</span><span>·</span><span className="font-mono">{pr.head} → {pr.base}</span>
          <span>·</span>{pr.additions != null && <><span className="text-brand">+{pr.additions}</span><span className="text-destructive">−{pr.deletions}</span></>}{pr.files != null && <span>{tn(pr.files, "in {n} files", "in {n} files")}</span>}
          {!open && <Badge id="pr-state-badge" variant="outline">{PR_STATE[pr.state] ? t(PR_STATE[pr.state]) : pr.state.toLowerCase()}</Badge>}
          {pr.draft && <Badge variant="outline">{t("Draft")}</Badge>}
          {pr.auto && <Badge id="pr-auto-badge" variant="outline">{t("Auto-merge on")}</Badge>}
          {DECISION[pr.review] && <Badge variant="secondary">{t(DECISION[pr.review])}</Badge>}
          <ChecksIcon state={pr.checks} />
        </p>
      </div>

      {/* two columns once the page itself is wide enough (a container query: the sidebar and list take part of the window) */}
      <div className="@container">
      <div className="grid gap-4 @2xl:grid-cols-[minmax(0,1fr)_16rem]">
        <aside id="pr-rail" aria-label={t("Merge state, checks and people")} className="grid content-start gap-3 @xl:grid-cols-2 @2xl:order-last @2xl:grid-cols-1">
          <MergeCard repo={repo} number={number} version={version} busy={!!busy} onFix={fixWith} onOpen={onOpen} />
          <AutoFixCard repo={repo} number={number} />
          <FixPushCard repo={repo} number={number} />
          {!gl && <>
          <PeopleCard repo={repo} number={number} requested={pr.requested || []} teams={pr.teams || []} assignees={pr.assignees || []} labels={pr.labels || []} onChanged={load} />
          <StackCard repo={repo} number={number} onOpen={onOpen} method={method} onMerged={() => { load(); onChanged(); setVersion((v) => v + 1) }} />
          </>}
        </aside>
        <div className="flex min-w-0 flex-col gap-4">
      <section aria-label={t("Your review")} className="flex flex-col gap-2 rounded-lg border bg-card p-3">
        <Textarea id="review-body" value={body} onChange={(e) => setBody(e.target.value)}
          onKeyDown={(e) => { if (e.metaKey && e.key === "Enter" && shortcutOn("review-submit")) { e.preventDefault(); e.stopPropagation(); if (!busy && !needsText) review("comment") } }} placeholder={t("Leave a review comment (optional for an approval)")}
          aria-label={t("Review comment")} className="min-h-16 text-sm" />
        {moved && (   // a review or a merge refused for commits pushed since the page was read: read it again first
          <div id="head-moved" role="status" className="flex items-center gap-2 rounded-md border border-warning/40 bg-warning/5 px-2 py-1.5 text-xs">
            <span className="flex-1">{lines.length ? t("The pull request has new commits. Your line comments were not posted: copy them, or anchor them on the new head and check each line.")
              : t("The pull request has new commits since this page was read. Load them and look before you merge.")}</span>
            <Button id="reanchor" size="xs" variant="outline" onClick={() => { setMoved(false); load(); setVersion((v) => v + 1) }}>{lines.length ? t("Re-anchor on new head") : t("Load new commits")}</Button>
          </div>
        )}
        {lines.length > 0 && (
          <ul id="pending-lines" className="flex flex-col gap-1 text-xs">
            {lines.map((c) => (
              <li key={c.key} className="pending-line flex items-start gap-2 rounded-md border border-warning/30 bg-warning/5 px-2 py-1.5">
                <input type="checkbox" className="pick-line mt-0.5 accent-brand" checked={c.pick} aria-label={t("Use {line} for a fix", { line: `${c.path}:${c.line}` })}
                  onChange={(e) => setLines(lines.map((x) => (x.key === c.key ? { ...x, pick: e.target.checked } : x)))} />
                <span className="font-mono text-muted-foreground">{c.path}:{c.line}</span>
                <span className="flex-1 whitespace-pre-wrap">{c.note}</span>
                {moved && <button className="copy-comment text-muted-foreground hover:text-foreground" aria-label={t("Copy comment")}
                  onClick={() => navigator.clipboard.writeText(`${c.path}:${c.line}\n${c.note}`).then(() => toast.success(t("Copied")), () => {})}><Copy className="size-3.5" /></button>}
                <button aria-label={t("Remove line comment")} onClick={() => setLines(lines.filter((x) => x.key !== c.key))}><Trash2 className="size-3.5 text-muted-foreground hover:text-destructive" /></button>
              </li>
            ))}
          </ul>
        )}
        {posting.length > 0 && (
          <ul id="posting-lines" aria-live="polite" className="flex flex-col gap-1 text-xs">
            {posting.map((c) => (
              <li key={c.key} className="posting-line flex items-start gap-2 rounded-md border px-2 py-1.5 opacity-70">
                <Loader2 className="mt-0.5 size-3.5 shrink-0 animate-spin" />
                <span className="font-mono text-muted-foreground">{c.path}:{c.line}</span>
                <span className="flex-1 whitespace-pre-wrap">{c.note}</span>
                <span className="text-muted-foreground">{t("Posting…")}</span>
              </li>
            ))}
          </ul>
        )}
        <div className="flex flex-wrap items-center gap-2">
          {gl && pr.approval?.approved
            ? <Button id="review-unapprove" size="sm" variant="outline" disabled={!!busy} onClick={() => review("unapprove")} title={t("You approved this merge request")}>{busy === "unapprove" ? <Loader2 className="animate-spin" /> : <ThumbsUp />}{t("Revoke approval")}</Button>
            : <Button id="review-approve" size="sm" disabled={!!busy} onClick={() => review("approve")}>{busy === "approve" ? <Loader2 className="animate-spin" /> : <ThumbsUp />}{t("Approve")}</Button>}
          {!gl && <Button id="review-changes" size="sm" variant="outline" disabled={!!busy || needsText} onClick={() => review("request_changes")}>{t("Request changes")}</Button>}
          <Button id="review-comment" size="sm" variant="outline" disabled={!!busy || needsText} onClick={() => review("comment")}><MessageSquareText />{t("Comment")}</Button>
          {lines.length > 0 && <span className="text-xs text-muted-foreground">{tn(lines.length, "with {n} line comment", "with {n} line comments")}</span>}
          {gl && !!pr.approval?.approved_by.length && <span id="mr-approved-by" className="text-xs text-muted-foreground">{t("Approved by {names}", { names: pr.approval.approved_by.join(", ") })}</span>}
          <span className="ml-auto flex items-center gap-2">
            <Button id="pr-fix" size="sm" variant="outline" disabled={!!busy || !(fixLines.length + fixNotes.length)} onClick={fix}
              title={t("Start a chat on the PR branch with the picked comments as the brief")}>
              {busy === "fix" ? <Loader2 className="animate-spin" /> : <Wrench />}{t("Fix with agent")}{fixLines.length + fixNotes.length ? ` (${fixLines.length + fixNotes.length})` : ""}</Button>
            <Select items={methods.map((m) => ({ ...m, label: t(m.label) }))} value={gl && method === "rebase" ? "squash" : method} onValueChange={(v) => setMethod(String(v))}>
              <SelectTrigger id="merge-method" size="sm" className="w-44" aria-label={t("Merge method")}><SelectValue /></SelectTrigger>
              <SelectContent>{methods.map((m) => <SelectItem key={m.value} value={m.value}>{t(m.label)}</SelectItem>)}</SelectContent>
            </Select>
            <Button id="pr-merge" size="sm" disabled={!!busy || !open} onClick={() => setConfirm(true)}><GitMerge />{t("Merge")}</Button>
          </span>
        </div>
      </section>

      <Tabs value={tab} onValueChange={(v) => setTab(String(v))} className="min-w-0 gap-3">
        <TabsList variant="line" className="h-9 w-full justify-start border-b">
          <TabsTrigger value="conversation" className="flex-none" data-tab="pr-conversation">{t("Conversation")}<span className="ml-1 rounded bg-muted px-1.5 font-mono text-meta">{pr.thread.length}</span></TabsTrigger>
          <TabsTrigger value="files" className="flex-none" data-tab="pr-files">{t("Files")}{pr.files != null && <span className="ml-1 rounded bg-muted px-1.5 font-mono text-meta">{pr.files}</span>}</TabsTrigger>
          <TabsTrigger value="checks" className="flex-none" data-tab="pr-checks">{t("Checks")}</TabsTrigger>
          <TabsTrigger value="summary" className="flex-none" data-tab="pr-summary">{t("Guided tour")}</TabsTrigger>
          <TabsTrigger value="qa" className="flex-none" data-tab="pr-qa">{t("QA")}</TabsTrigger>
        </TabsList>
        <TabsContent value="conversation">
          <div id="pr-conversation" className="flex flex-col gap-3">
            <article className="rounded-lg border bg-card p-4 text-sm">
              {pr.body.trim() ? <Markdown text={pr.body} /> : <p className="text-muted-foreground">{t("No description.")}</p>}
            </article>
            {pr.thread.map((item, i) => (
              <article key={i} className="pr-comment rounded-lg border bg-card p-3 text-sm" data-id={item.id}>
                <header className="mb-1 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                  <span className="font-medium text-foreground">{item.author}</span>
                  {item.kind !== "comment" && <Badge variant={item.kind === "changes_requested" ? "destructive" : "secondary"}>{item.kind.replace("_", " ")}</Badge>}
                  <span>{age(secs(item.time))}</span>
                  {item.body.trim() && <label className="ml-auto flex cursor-pointer items-center gap-1.5">
                    <input type="checkbox" className="pick-comment accent-brand" checked={picked.has(itemKey(item))}
                      onChange={(e) => { const s = new Set(picked); if (e.target.checked) s.add(itemKey(item)); else s.delete(itemKey(item)); setPicked(s) }} />{t("Use for fix")}</label>}
                  {item.id && <CommentTools gitlab={gl} c={{ id: item.id, body: item.body, mine: !!item.mine }} onAct={commentAct}
                    onReply={() => setNote(`> ${item.body.trim().replace(/\n/g, "\n> ")}\n\n@${item.author} `)} />}
                </header>
                {item.body.trim() && <Markdown text={item.body} />}
                {item.id && !gl && <Reactions list={threads?.reactions[item.id] || item.reactions || []} act={(a, content) => commentAct(a, { id: item.id, content })} />}
              </article>
            ))}
            {threadsErr && failed(threadsErr)}
            <ThreadList data={threads} act={commentAct} gitlab={gl} />
            <div className="flex flex-col gap-2 rounded-lg border bg-card p-3">
              <Textarea id="conv-comment" value={note} onChange={(e) => setNote(e.target.value)} placeholder={t("Add a comment to the conversation")}
                aria-label={t("New comment")} className="min-h-16 text-sm" />
              <Button id="conv-send" size="sm" variant="outline" className="self-end" disabled={!note.trim() || commenting}
                onClick={async () => {   // cleared only once posted; a double click posts once
                  if (posting1.current) return
                  const sent = note; posting1.current = true; setCommenting(true)
                  const ok = await commentAct("comment", { body: sent }); posting1.current = false; setCommenting(false)
                  if (ok) setNote((n) => (n === sent ? "" : n))
                }}>{commenting ? <Loader2 className="animate-spin" /> : <MessageSquareText />}{t("Comment")}</Button>
            </div>
          </div>
        </TabsContent>
        <TabsContent value="files"><PrFiles repo={repo} number={number} sha={pr.sha} focus={focus} onAdd={(cs) => {
          setLines((old) => [...old.filter((o) => !cs.some((c) => c.key === o.key)), ...cs.map((c) => ({ ...c, pick: true }))])
          toast.success(tn(cs.length, "{n} line comment added to your review", "{n} line comments added to your review"))
        }} /></TabsContent>
        <TabsContent value="checks"><PrChecks repo={repo} number={number} /></TabsContent>
        {/* kept mounted: a walkthrough or QA call in flight keeps its spinner and result across a tab change, and is not asked twice */}
        <TabsContent value="summary" keepMounted><Walkthrough id="pr-summary" reviewer={reviewer} onAdd={addFinding} onFix={fixFinding} onRef={(path, line) => { setTab("files"); setFocus({ path, line, n: Date.now() }) }}
          ask={(refresh) => invoke("pr_summary", { repo, number, ...reviewer, refresh, homeOverride: home })} /></TabsContent>
        <TabsContent value="qa" keepMounted><PrQa repo={repo} number={number} reviewer={reviewer} home={home} /></TabsContent>
      </Tabs>
        </div>
      </div>
      </div>

      <Dialog open={confirm} onOpenChange={setConfirm}>
        <DialogContent id="merge-dialog" className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{t("Merge {ref}?", { ref })}</DialogTitle>
            <DialogDescription>{t(METHODS.find((m) => m.value === method)?.label || method)} {t("puts")} <span className="font-mono">{pr.head}</span> {t("into")} <span className="font-mono">{pr.base}</span> {gl ? t("on GitLab. This cannot be undone here.") : t("on GitHub. This cannot be undone here.")}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setConfirm(false)}>{t("Cancel")}</Button>
            <Button id="merge-confirm" onClick={merge}><GitMerge />{t("Merge")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <Confirm ask={ask} onClose={() => setAsk(null)} />
    </div>
  )
}

function PrFiles({ repo, number, sha, onAdd, focus }: { repo: string; number: number; sha: string; onAdd: (cs: Comment[]) => void; focus?: { path: string; line?: number; n: number } }) {
  const [d, setD] = useState<{ diff: string; truncated: boolean; generated?: string[] } | null>(null), [err, setErr] = useState("")
  // which changes: all of them, since my last review, or after one of its commits (`from`)
  const [from, setFrom] = useState(""), [hist, setHist] = useState<{ commits: { sha: string; subject: string }[]; last_review: string | null; last_review_gone?: string } | null>(null)
  useEffect(() => { invoke<typeof hist>("pr_commits", { repo, number }).then(setHist, () => {}) }, [repo, number, sha])
  useEffect(() => {
    const key = `pr:${repo}#${number}@${sha}:${from}`
    let live = true   // a late diff for another range must not show under this one
    setD(cachedDiff(key)); setErr("")
    invoke<CachedDiff>("pr_diff_text", { repo, number, ...(from ? { from } : {}) }).then((x) => { keepDiff(key, x); if (live) setD(x) }, (e) => { if (live) setErr(errorText(e)) })
    return () => { live = false }
  }, [repo, number, from, sha])
  const ranges = [{ value: "", label: t("All changes") }, ...(hist?.last_review ? [{ value: "last:" + hist.last_review, label: t("Since my last review") }] : []),
    ...(hist?.commits.slice(0, -1).reverse().map((c) => ({ value: c.sha, label: t("After {sha} {subject}", { sha: c.sha.slice(0, 7), subject: c.subject }) })) ?? [])]
  const picker = ranges.length > 1 && (
    <Select items={ranges} value={ranges.find((r) => r.value.replace(/^last:/, "") === from)?.value ?? ""} onValueChange={(v) => setFrom(String(v).replace(/^last:/, ""))}>
      <SelectTrigger id="pr-range" size="sm" className="mb-2 w-72" aria-label={t("Which changes")}><SelectValue /></SelectTrigger>
      <SelectContent>{ranges.map((r) => <SelectItem key={r.value} value={r.value}>{r.label}</SelectItem>)}</SelectContent>
    </Select>)
  const gone = hist?.last_review_gone && <p id="pr-review-gone" className="mb-2 text-xs text-muted-foreground">
    {t("Your last review was on {sha}, which is no longer in this pull request (it was force-pushed), so there is no Since my last review.", { sha: hist.last_review_gone.slice(0, 7) })}</p>
  if (err) return <>{picker}{gone}{failed(err)}</>
  if (!d) return <>{picker}{gone}{loading}</>
  return <>{picker}{gone}<Suspense fallback={loading}><DiffView focus={focus} diff={d.diff} truncated={d.truncated} generated={d.generated} empty={t("This pull request changes no files.")} scope={`pr:${repo}#${number}`} keep={prTileId(repo, number)}
    lines={(path, start, end) => invoke<string[]>("pr_file_lines", { repo, sha, path, start, end })}
    sendLabel={t("Add to review")} onSend={(_, cs) => onAdd(cs)} /></Suspense></>
}

function PrChecks({ repo, number }: { repo: string; number: number }) {
  const [list, setList] = useState<Check[] | null>(null), [err, setErr] = useState("")
  useEffect(() => { invoke<Check[]>("pr_checks_list", { repo, number }).then(setList, (e) => setErr(errorText(e))) }, [repo, number])
  if (err) return failed(err)
  if (!list) return loading
  if (!list.length) return <p className="p-6 text-center text-sm text-muted-foreground">{t("No checks on this pull request.")}</p>
  const icon = (b: string) => b === "pass" ? "pass" : b === "fail" || b === "cancel" ? "fail" : b === "pending" ? "pending" : "none"
  return (<><ChecksProgress checks={list} />
    <ul id="pr-checks" className="flex flex-col divide-y rounded-lg border bg-card text-sm">
      {list.map((c, i) => (
        <li key={i} data-bucket={c.bucket} className="pr-check flex items-center gap-2 px-3 py-2">
          <ChecksIcon state={icon(c.bucket)} />
          {icon(c.bucket) === "none" && <span className="size-3.5" />}
          <span className="flex-1 truncate">{c.workflow ? <span className="text-muted-foreground">{c.workflow} / </span> : null}{c.name}</span>
          <span className="check-state text-xs text-muted-foreground">{CHECK_STATE[c.state] ? t(CHECK_STATE[c.state]) : c.state.toLowerCase().replaceAll("_", " ")}</span>
          {c.link && <Button size="icon-xs" variant="ghost" aria-label={t("Open {name}", { name: c.name })} onClick={() => openUrl(c.link)}><ExternalLink /></Button>}
        </li>
      ))}
    </ul></>
  )
}
