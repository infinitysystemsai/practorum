import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react"
import { ChevronDown, ExternalLink, PenLine, Sparkles, GitCommitHorizontal, GitPullRequestArrow, GitPullRequestDraft, Layers, Loader2, RefreshCw, Upload } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { base } from "@/lib/format"
import { didAct } from "@/lib/academy"
import { t } from "@/lib/i18n"
import { invoke, openUrl } from "@/lib/tauri"
import { Late } from "@/components/ui/skeleton"
import { SecretStopDialog, secretStop } from "@/components/secret-stop"
import { OpenPrDialog } from "@/components/pr-dialog"
import { cachedDiff, keepDiff, type CachedDiff } from "@/lib/diff-cache"
import { toastError, errorText } from "@/lib/errors"

// the diff view and its syntax colors load when the panel first opens
const DiffView = lazy(() => import("@/components/diff-view").then((m) => ({ default: m.DiffView })))

type Commit = { sha: string; parent: string; subject: string; when: string }
type Mode = "uncommitted" | "last" | "branch" | "commit"
const MODES: [Mode, string][] = [["uncommitted", "Uncommitted"], ["last", "Last commit"], ["branch", "Branch"], ["commit", "Commit"]]

/** A folder's changes (uncommitted, the last commit, the whole branch, or one commit): review them, comment, commit, push, open a PR. */
export function ChangesSheet({ open, onOpenChange, cwd, busy, onSend, engine, model, edits }: {
  open: boolean; onOpenChange: (o: boolean) => void; cwd: string; busy: boolean; onSend: (text: string) => Promise<void>
  engine?: string; model?: string   // the chat's engine and model draft the commit message (read-only)
  edits?: number   // file edits and commands the chat working in this folder has made: when it grows, the sheet reads the diff again
}) {
  const [d, setD] = useState<{ diff: string; truncated: boolean; generated?: string[] } | null>(null), [err, setErr] = useState("")
  const [msg, setMsg] = useState(""), [working, setWorking] = useState(""), [pr, setPr] = useState("")
  const [mode, setMode] = useState<Mode>("uncommitted"), [commits, setCommits] = useState<Commit[]>([])
  const [stop, setStop] = useState<{ what: string; kind: "commit" | "push" | "pr"; draft: boolean; patch?: string } | null>(null)
  const [pick, setPick] = useState(""), [branch, setBranch] = useState(""), [rev, setRev] = useState<string | undefined>(), [prDialog, setPrDialog] = useState(false)
  const [skip, setSkip] = useState<Set<string>>(new Set())   // uncommitted files the user unticked: left out of the commit
  // kept across the reloads while the agent works (they must not tick a file again); a new folder or view starts over
  useEffect(() => setSkip(new Set()), [cwd, mode, pick])
  const load = useCallback(async () => {
    setErr("")
    try {
      let range: { from?: string; to?: string } = {}
      if (mode === "branch") {
        const mb = await invoke<{ branch: string; base: string }>("git_merge_base", { cwd })
        setBranch(mb.branch); range = { from: mb.base }   // where the branch left it, to the files now
      } else if (mode !== "uncommitted") {
        const list = await invoke<Commit[]>("git_commits", { cwd }); setCommits(list)
        const c = mode === "last" ? list[0] : list.find((x) => x.sha === pick) ?? list[0]
        if (!c) { setD({ diff: "", truncated: false }); return }
        if (mode === "commit" && c.sha !== pick) setPick(c.sha)
        range = { from: c.parent, to: c.sha }
      }
      setRev(range.to)   // the new side: that commit, or the files now
      const key = `git:${cwd}:${range.from || ""}..${range.to || ""}`
      setD((cur) => cur ?? cachedDiff(key))   // shown at once when it was read lately; the fresh one replaces it
      const fresh = await invoke<CachedDiff>("git_diff", { cwd, ...range })
      keepDiff(key, fresh); setD(fresh)
    } catch (e) { setD(null); setErr(errorText(e)) }
  }, [cwd, mode, pick])
  useEffect(() => { if (open) { load(); didAct("changes-opened") } }, [open, load])
  // the agent edits files as it works: read again at most once a second while its edits and commands come in, and once
  // when its turn ends (busy goes off); the diff view keeps its draft comments and viewed marks
  const reload = useRef(load); reload.current = load
  const timer = useRef(0), lastEdits = useRef(edits)
  useEffect(() => {
    if (!open || edits === lastEdits.current) return
    lastEdits.current = edits
    if (!timer.current) timer.current = window.setTimeout(() => { timer.current = 0; reload.current() }, 1000)
  }, [open, edits])
  useEffect(() => () => clearTimeout(timer.current), [])
  const wasBusy = useRef(busy)
  useEffect(() => { if (open && wasBusy.current && !busy) reload.current(); wasBusy.current = busy }, [open, busy])

  // Commit selected: only the picked lines, with the message in the box
  async function commitLines(patch: string, allowSecrets?: string) {
    if (!msg.trim()) throw new Error(t("Write a commit message first"))
    try { toast.success(await invoke<string>("git_commit_patch", { cwd, message: msg, patch, allowSecrets })); setMsg(""); setStop(null); load() }
    catch (e) { const what = secretStop(e); if (what) setStop({ what, kind: "commit", draft: false, patch }); else throw e }
  }
  async function act(kind: "commit" | "push" | "pr", draft = false, allowSecrets?: string) {
    setWorking(kind)
    try {
      if (kind === "pr") {
        const url = await invoke<string>("git_pr", { cwd, draft, allowSecrets })
        setPr(url); toast.success(t("Pull request opened"))
      } else {
        // only the ticked files when some are unticked
        const paths = skip.size && d ? (await import("@/components/diff-view")).parseDiff(d.diff).map((f) => f.path).filter((p) => !skip.has(p)) : undefined
        toast.success(await invoke<string>("git_commit", { cwd, message: msg, push: kind === "push", allowSecrets, ...(paths ? { paths } : {}) }))
        setMsg(""); load()
      }
      setStop(null)
    } catch (e) {
      const what = secretStop(e)
      if (what) setStop({ what, kind, draft }); else { setStop(null); toastError(e, t("Could not commit")) }   // not the old findings
    }
    setWorking("")
  }
  const nothing = mode === "uncommitted" && !!d && !d.diff.trim()
  const empty = { uncommitted: t("No uncommitted changes."), last: t("The last commit changed no files."), commit: t("This commit changed no files."),
    branch: branch ? t("Nothing changed since this branch left {branch}.", { branch }) : t("Nothing changed since this branch left the default branch.") }[mode]
  const loading = <Late><p className="p-6 text-center text-sm text-muted-foreground"><Loader2 className="mr-2 inline size-4 animate-spin" />{t("Loading…")}</p></Late>
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent id="changes-sheet" className="w-[760px] sm:max-w-[760px]">
        <SheetHeader className="border-b">
          <SheetTitle className="flex items-center gap-2">{t("Changes")}
            <Button size="icon-xs" variant="ghost" aria-label={t("Refresh")} onClick={load}><RefreshCw /></Button>
          </SheetTitle>
          <SheetDescription>{t("Changes in")} <span className="font-mono">{base(cwd)}</span>. {t("Comment on any line and send the comments to the agent.")}</SheetDescription>
          <div className="flex flex-wrap items-center gap-2 pt-1">
            <Tabs value={mode} onValueChange={(v) => { setD(null); setMode(v as Mode) }}>
              <TabsList id="diff-mode" aria-label={t("Which changes")}>
                {MODES.map(([m, label]) => <TabsTrigger key={m} value={m} data-mode={m} className="px-2 text-xs">{t(label)}</TabsTrigger>)}
              </TabsList>
            </Tabs>
            {mode === "branch" && branch && <span id="diff-branch" className="text-xs text-muted-foreground">{t("since it left")} <span className="font-mono">{branch}</span>{t(", uncommitted work included")}</span>}
            {mode === "commit" && commits.length > 0 && (
              <Select items={commits.map((c) => ({ value: c.sha, label: `${c.sha.slice(0, 7)} ${c.subject}` }))} value={pick}
                onValueChange={(v) => { setD(null); setPick(String(v)) }}>
                <SelectTrigger id="diff-commit" size="sm" className="max-w-80 min-w-0 text-xs" aria-label={t("Commit")}><SelectValue /></SelectTrigger>
                <SelectContent>{commits.map((c) => (
                  <SelectItem key={c.sha} value={c.sha} className="text-xs">
                    <span className="font-mono text-muted-foreground">{c.sha.slice(0, 7)}</span><span className="truncate">{c.subject}</span>
                    <span className="ml-auto shrink-0 text-muted-foreground">{c.when}</span>
                  </SelectItem>))}
                </SelectContent>
              </Select>
            )}
          </div>
        </SheetHeader>
        <div className="min-h-0 flex-1 overflow-y-auto px-4">
          {err ? <p className="p-6 text-sm text-destructive">{err}</p>
            : !d ? loading
            : <Suspense fallback={loading}><DiffView diff={d.diff} truncated={d.truncated} generated={d.generated}
              lines={(path, start, end) => invoke<string[]>("git_file_lines", { cwd, rev, path, start, end })}
              {...(mode === "uncommitted" ? { skip, onSkip: setSkip, onCommitLines: commitLines } : {})} empty={empty} scope={cwd} intro="Review comments on your changes. Please address them:"
                onSend={busy ? undefined : async (t) => { await onSend(t); onOpenChange(false) }} sendLabel={t("Send to agent")} /></Suspense>}
        </div>
        <div className="flex flex-col gap-2 border-t p-4">
          {pr && <a href={pr} onClick={(e) => { e.preventDefault(); openUrl(pr) }} className="flex items-center gap-1.5 truncate text-xs text-brand hover:underline"><ExternalLink className="size-3.5" />{pr}</a>}
          <div className="flex gap-2">
            <Input id="commit-message" value={msg} onChange={(e) => setMsg(e.target.value)} placeholder={t("Commit message")} disabled={nothing} className="h-8" />
            {engine && mode === "uncommitted" && <Button id="commit-draft" size="sm" variant="ghost" disabled={nothing || !!working} title={t("An agent reads the changes and drafts a message; it changes no files")}
              onClick={async () => { setWorking("draft"); try { setMsg((await invoke<{ text: string }>("git_draft_text", { cwd, kind: "commit", engine, model })).text) } catch (e) { toastError(e, t("Could not write the text")) } setWorking("") }}>
              {working === "draft" ? <Loader2 className="animate-spin" /> : <Sparkles />}{t("Draft")}</Button>}
            <Button id="git-commit" size="sm" variant="outline" disabled={nothing || !msg.trim() || !!working} onClick={() => act("commit")}>
              {working === "commit" ? <Loader2 className="animate-spin" /> : <GitCommitHorizontal />}{t("Commit")}
            </Button>
            <Button id="git-push" size="sm" variant="outline" disabled={nothing || !msg.trim() || !!working} onClick={() => act("push")}>
              {working === "push" ? <Loader2 className="animate-spin" /> : <Upload />}{t("Commit & push")}
            </Button>
            <div className="flex">
              <Button id="git-pr" size="sm" className="rounded-r-none" disabled={!!working} onClick={() => act("pr")} title={t("Open a pull request for the current branch with your gh login")}>
                {working === "pr" ? <Loader2 className="animate-spin" /> : <GitPullRequestArrow />}{t("Create PR")}
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger render={<Button id="git-pr-more" size="icon-sm" className="rounded-l-none border-l border-l-black/20" disabled={!!working} aria-label={t("More PR options")}><ChevronDown /></Button>} />
                <DropdownMenuContent align="end" className="w-44">
                  <DropdownMenuItem id="git-pr-draft" onClick={() => act("pr", true)}><GitPullRequestDraft />{t("Create draft PR")}</DropdownMenuItem>
                  <DropdownMenuItem id="git-pr-stack" onClick={() => setPrDialog(true)}><Layers />{t("Stack on…")}</DropdownMenuItem>
                  <DropdownMenuItem id="git-pr-text" onClick={() => setPrDialog(true)}><PenLine />{t("Write PR text…")}</DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </div>
        </div>
      </SheetContent>
      <SecretStopDialog what={stop?.what || ""} onCancel={() => setStop(null)} onGo={(reason) => stop?.patch ? commitLines(stop.patch, reason).catch((e) => toastError(e, t("Could not commit"))) : act(stop!.kind, stop!.draft, reason)} />
      <OpenPrDialog open={prDialog} onOpenChange={setPrDialog} cwd={cwd} engine={engine} model={model} onOpened={(url) => { setPr(url); toast.success(t("Pull request opened")) }} />
    </Sheet>
  )
}
