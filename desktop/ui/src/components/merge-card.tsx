import { lazy, Suspense, useEffect, useId, useRef, useState } from "react"
import { CircleAlert, CircleCheck, FileSearch, GitMerge, Loader2, MessageSquarePlus, Undo2 } from "lucide-react"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Late } from "@/components/ui/skeleton"
import { Textarea } from "@/components/ui/textarea"
import { CheckChip } from "@/components/status"
import { repoOf } from "@/lib/format"
import { invoke, type MergeWait } from "@/lib/tauri"
import { errorText, toastError } from "@/lib/errors"
import { cn } from "@/lib/utils"
import { t, tn } from "@/lib/i18n"

const DiffView = lazy(() => import("@/components/diff-view").then((m) => ({ default: m.DiffView })))

/** What merging this very commit changes. */
function MergeDiff({ space, m }: { space: string; m: MergeWait }) {
  const cwd = repoOf(space)
  const [d, setD] = useState<{ diff: string; truncated: boolean; generated?: string[] } | null>(null), [err, setErr] = useState("")
  useEffect(() => {
    let live = true
    setD(null); setErr("")
    invoke<NonNullable<typeof d>>("git_diff", { cwd, from: m.base, to: m.commit }).then((x) => live && setD(x), (e) => live && setErr(errorText(e)))
    return () => { live = false }
  }, [cwd, m.base, m.commit])
  const loading = <Late><p className="p-6 text-center text-sm text-muted-foreground"><Loader2 className="mr-2 inline size-4 animate-spin" />{t("Loading changes…")}</p></Late>
  if (err) return <p className="p-6 text-sm text-destructive">{err}</p>
  return !d ? loading : <Suspense fallback={loading}><DiffView diff={d.diff} truncated={d.truncated} generated={d.generated} empty={t("This change has no files.")} scope={`${space}:${m.feature}`}
    lines={(path, start, end) => invoke<string[]>("git_file_lines", { cwd, rev: m.commit, path, start, end })} /></Suspense>
}

/** The Merge button ⌘↵ presses in the open run: of the card that holds the focus, else of the only one, when its name and
 *  its button are in sight. None behind a dialog or while a note is written: the user looks at something else then. */
export function mergeForKey(): HTMLButtonElement | null {
  if (document.querySelector('[role="dialog"], [role="alertdialog"], .merge-note')) return null
  const cards = [...document.querySelectorAll<HTMLElement>("#run:not([hidden]) .merge-card")]
  const inSight = (el: Element | null) => {   // not scrolled away, and nothing lies over it
    const r = el?.getBoundingClientRect()
    return !!r && el!.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2))
  }
  const yes = (c?: HTMLElement) => c?.querySelector<HTMLButtonElement>(".merge-yes") ?? null
  const held = cards.find((c) => c.contains(document.activeElement))
  return held ? yes(held) : cards.length === 1 && inSight(cards[0].querySelector("p")) && inSight(yes(cards[0])) ? yes(cards[0]) : null
}

/** A change that waits for the user's yes before it is merged (src-tauri/src/merges.rs): why, what is in it, Merge or
 *  Send back. Answered, one line says so until the engine takes the answer; one it ignored brings the card back. */
export function MergeCard({ space, m, paused, testing, guard, onAnswered }: { space: string; m: MergeWait; paused?: boolean
  testing?: boolean   // a tester uses apps for this run now: an answer counts after it
  guard?: number   // how many were answered: when it grows, the buttons wait a moment, so the second click of a double
                   // click is not an answer to the next merge
  onAnswered: (said: string) => Promise<unknown> }) {   // what was answered, "" when it was refused
  const id = useId()
  const [note, setNote] = useState<string | null>(null), [busy, setBusy] = useState(false), [reading, setReading] = useState(false), [said, setSaid] = useState("")
  const now = `${guard || 0}:${m.commit}`   // also when the card turns to another commit under the pointer
  const [armed, setArmed] = useState(!guard), seen = useRef(now), back = useRef<HTMLButtonElement>(null)
  if (seen.current !== now) { seen.current = now; setArmed(false) }
  useEffect(() => { if (armed) return; const t = setTimeout(() => setArmed(true), 500); return () => clearTimeout(t) }, [armed])
  const open = m.answered == null, high = m.risk === "high"
  const did = (ok: boolean) => ok ? t("You said yes to {feature}", { feature: m.feature }) : t("You sent {feature} back", { feature: m.feature })
  // announced once it is drawn: a live region speaks changes, so it stays while the card turns into the line
  const says = open ? t("{feature} waits for your yes to merge", { feature: m.feature }) : did(!!m.answered)
  useEffect(() => { const t1 = setTimeout(() => setSaid(says), 50); return () => clearTimeout(t1) }, [m.commit, says])
  const off = busy || !armed, answering = useRef(false), line = useRef<HTMLDivElement>(null)   // a second ⌘↵ comes before the button is drawn as disabled
  async function answer(ok: boolean) {
    if (off || answering.current) return
    answering.current = true; setBusy(true)
    // the commit this card shows: the core refuses the answer when another one waits by now
    let sent = false
    try { await invoke("answer_merge", { space, feature: m.feature, commit: m.commit, ok, note: ok ? "" : note || "" }); sent = true; setNote(null) }
    catch (e) { toastError(e, t("Could not answer")) }
    await onAnswered(sent ? did(ok) : "")   // busy until the answer shows
    answering.current = false; setBusy(false)
    // the pressed button is gone: the focus goes to the line that confirms it, else to the next question of the run
    if (sent) requestAnimationFrame(() => {
      if (document.activeElement === document.body) (line.current ?? document.querySelector<HTMLElement>("#run:not([hidden]) .merge-card"))?.focus()
    })
  }
  const card = () => (
    <div role="group" aria-labelledby={id} tabIndex={-1} data-feature={m.feature} data-risk={m.risk}
      className={cn("merge-card flex gap-3 rounded-lg border p-4 outline-none focus-visible:ring-2 focus-visible:ring-ring", high ? "border-warning/30 bg-warning/5" : "bg-card")}>
      <GitMerge className={cn("mt-0.5 size-4 shrink-0", high ? "text-warning" : "text-muted-foreground")} aria-hidden />
      <div className="flex min-w-0 flex-1 flex-col gap-3 text-sm">
        <div>
          <p className="font-medium"><span id={id}>{t("Merge {feature}?", { feature: m.feature })}</span>
            <Badge variant="outline" className={cn("merge-risk ml-2 align-middle", high && "border-warning/40 text-warning")}>{high ? t("High risk") : t("Low risk")}</Badge></p>
          {m.description && <p className="merge-what mt-1">{m.description}</p>}
          <p className="mt-1 text-muted-foreground">{m.checks.length ? t("It passed its checks and waits for your yes. Nothing of it is in your branch yet.") : t("It waits for your yes. Nothing of it is in your branch yet.")}</p>
        </div>
        {m.warning && <p role="alert" className="merge-warning flex gap-2 rounded-md border border-destructive/40 bg-destructive/5 p-2 text-xs">
          <CircleAlert className="size-4 shrink-0 text-destructive" aria-hidden /><span className="min-w-0 break-words first-letter:uppercase">{m.warning}</span></p>}
        {m.reasons.length > 0 && <div>
          <p className="text-muted-foreground">{t("Why the risk is high:")}</p>
          <ul className="mt-1 flex flex-col gap-1">{m.reasons.map((r) => (
            <li key={r} className="merge-reason flex gap-2"><span className="text-muted-foreground select-none" aria-hidden>•</span><span className="min-w-0 break-words">{t("It {reason}", { reason: r })}</span></li>))}</ul>
        </div>}
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
          <span className="merge-size tabular-nums">{tn(m.files, "{n} file", "{n} files")}, {tn(m.lines, "{n} changed line", "{n} changed lines")}</span>
          <Button size="xs" variant="outline" className="merge-diff" onClick={() => setReading(true)}><FileSearch />{t("Read the change")}</Button>
        </div>
        {m.checks.length > 0 && <div className="merge-checks flex flex-wrap items-center gap-1.5"><span className="mr-1 text-muted-foreground">{t("Checks")}</span>
          {m.checks.map((c, i) => <CheckChip key={c.id || i} id={c.id || c.kind} status={c.status} />)}</div>}
        {note !== null ? (
          <div className="flex flex-col gap-2">
            <Textarea autoFocus aria-label={t("What should be different?")} className="merge-note min-h-20 bg-background/60" value={note} onChange={(e) => setNote(e.target.value)}
              placeholder={t("What should be different? The builder reads this and tries again; it uses one of the feature's attempts.")} />
            <div className="flex gap-2">
              <Button size="sm" className="merge-back-send" disabled={off} onClick={() => answer(false)}>{busy ? <Loader2 className="animate-spin" /> : <MessageSquarePlus />}{note.trim() ? t("Send back with this note") : t("Send back without a note")}</Button>
              <Button size="sm" variant="ghost" className="merge-back-cancel" onClick={() => { setNote(null); requestAnimationFrame(() => back.current?.focus()) }}>{t("Cancel")}</Button>
            </div>
          </div>
        ) : (
          <div className="flex gap-2">
            <Button size="sm" className="merge-yes" disabled={off} onClick={() => answer(true)}>{busy ? <Loader2 className="animate-spin" /> : <GitMerge />}{t("Merge")}</Button>
            <Button ref={back} size="sm" variant="outline" className="merge-back" disabled={off} onClick={() => setNote("")}><MessageSquarePlus />{t("Send back")}</Button>
          </div>
        )}
      </div>
      <Sheet open={reading} onOpenChange={setReading}>
        <SheetContent className="merge-sheet w-[760px] sm:max-w-[760px]">
          <SheetHeader className="border-b">
            <SheetTitle>{t("The change of {feature}", { feature: m.feature })}</SheetTitle>
            <SheetDescription>{t("What Merge puts into your branch, at commit {commit}.", { commit: m.commit.slice(0, 12) })}</SheetDescription>
          </SheetHeader>
          <div className="min-h-0 flex-1 overflow-y-auto px-4">{reading && <MergeDiff space={space} m={m} />}</div>
        </SheetContent>
      </Sheet>
    </div>
  )
  return <div>
    <span role="status" className="sr-only">{said}</span>
    {open ? card() : (
      <div ref={line} tabIndex={-1} className="merge-answered flex items-center gap-2 rounded-md border px-3 py-1.5 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring" data-feature={m.feature}>
        {m.answered ? <CircleCheck className="size-3.5 shrink-0 text-brand" aria-hidden /> : <Undo2 className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />}
        <span className="min-w-0 flex-1 truncate">{did(!!m.answered)}</span>
        <span className="shrink-0 text-muted-foreground">{paused ? t("It counts once the run goes on") : testing ? t("It counts once the user test has ended") : t("It counts once the builds in progress have ended")}</span>
      </div>
    )}
  </div>
}
