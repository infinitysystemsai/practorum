// A pull request's state as a chip beside a run's or chat's PR link, read again every minute while the window shows;
// clicking it opens the pull request on the Reviews page.
import { useEffect, useRef, useState, type RefObject } from "react"
import { GitMerge, GitPullRequest, GitPullRequestClosed, GitPullRequestDraft } from "lucide-react"
import { invoke } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { cn } from "@/lib/utils"

type Status = { open: boolean; draft: boolean; merged?: boolean; conflicts: boolean; ready: boolean; review: string; failing: unknown[]; pending: unknown[] }

/** The number of a pull request link (github.com/o/r/pull/7). */
export const prNumber = (url: string) => Number((url.match(/\/(?:pull|pr)\/(\d+)/) || [])[1] || 0)

function label(s: Status): [string, string] {
  if (s.merged) return [t("Merged"), "text-info"]
  if (!s.open) return [t("Closed"), "text-muted-foreground"]
  if (s.conflicts) return [t("Conflicts"), "text-destructive"]
  if (s.failing.length) return [t("Checks failing"), "text-destructive"]
  if (s.review === "CHANGES_REQUESTED") return [t("Changes requested"), "text-warning"]
  if (s.pending.length) return [t("Checks running"), "text-warning"]
  if (s.draft) return [t("Draft"), "text-muted-foreground"]
  return s.ready ? [t("Ready to merge"), "text-brand"] : [t("Open"), "text-muted-foreground"]
}

// one read per pull request a minute, shared by every row and chip that shows it (rows read again as they scroll in)
const reads = new Map<string, { at: number; p: Promise<Status> }>()
function readStatus(repo: string, number: number) {
  const key = repo + "#" + number, hit = reads.get(key)
  if (hit && Date.now() - hit.at < 55_000) return hit.p
  const p = invoke<Status>("pr_merge_status", { repo, number })
  p.catch(() => reads.delete(key))
  reads.set(key, { at: Date.now(), p })
  return p
}

/** The PR's state, read every minute while the window shows and, given `el`, only while that element is on screen. */
export function usePrStatus(repo: string, number: number, el?: RefObject<HTMLElement | null>) {
  const [s, setS] = useState<Status | null>(null), [seen, setSeen] = useState(!el)
  useEffect(() => {
    const node = el?.current
    if (!node) return
    const io = new IntersectionObserver(([e]) => setSeen(e.isIntersecting))
    io.observe(node); return () => io.disconnect()
  }, [el])
  useEffect(() => {
    if (!repo || !number || !seen) return
    let live = true
    const read = () => { if (document.visibilityState === "visible") readStatus(repo, number).then((x) => { if (live) setS(x) }, () => {}) }
    read()
    const every = setInterval(read, 60_000)
    return () => { live = false; clearInterval(every) }
  }, [repo, number, seen])
  return s
}

/** A sidebar row's PR state in one word and an icon: open, draft, merged, closed, or checks failing. */
export function rowState(s: Status | null) {
  if (!s) return null
  if (s.merged) return { key: "merged", text: t("merged"), Icon: GitMerge, tone: "text-info" }
  if (!s.open) return { key: "closed", text: t("closed"), Icon: GitPullRequestClosed, tone: "text-muted-foreground" }
  if (s.failing.length) return { key: "failing", text: t("checks failing"), Icon: GitPullRequest, tone: "text-destructive" }
  if (s.draft) return { key: "draft", text: t("draft"), Icon: GitPullRequestDraft, tone: "text-muted-foreground" }
  return { key: "open", text: t("open"), Icon: GitPullRequest, tone: "text-brand" }
}

export function PrChip({ repo, number }: { repo: string; number: number }) {
  const s = usePrStatus(repo, number)
  if (!s) return null
  const [text, tone] = label(s)
  return (
    <button className={cn("pr-chip flex shrink-0 items-center gap-1 rounded-md border px-1.5 py-0.5 text-meta hover:bg-muted", tone)}
      title={t("Open #{n} on the Reviews page", { n: number })}
      onClick={() => dispatchEvent(new CustomEvent("practorum:open-pr", { detail: { repo, number } }))}>
      <GitPullRequest className="size-3" />{text}
    </button>
  )
}

/** A sidebar row's #n link with its live state as an icon (named in the label); read only while the row is on screen. */
export function RowPr({ repo, number, branch, onOpen }: { repo: string; number: number; branch: string; onOpen: () => void }) {
  const ref = useRef<HTMLButtonElement>(null), st = rowState(usePrStatus(repo, number, ref))
  const Icon = st?.Icon ?? GitPullRequest
  return (
    <button ref={ref} data-state={st?.key} onClick={onOpen}
      className="row-pr ml-1 flex h-5 shrink-0 items-center gap-0.5 rounded border px-1 font-mono text-meta text-muted-foreground hover:bg-sidebar-accent hover:text-foreground"
      aria-label={t("Open pull request #{n} ({branch})", { n: number, branch }) + (st ? " · " + st.text : "")}
      title={t("Open pull request #{n} ({branch})", { n: number, branch }) + (st ? " · " + st.text : "")}>
      <Icon aria-hidden className={cn("size-3", st?.tone)} />#{number}
    </button>
  )
}
