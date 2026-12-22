import { useEffect, useRef, useState } from "react"
import { SegPill } from "@/components/ui/seg-pill"
import { AlarmClock, AppWindow, Megaphone, Check, CheckCheck, CircleCheck, CircleHelp, CirclePause, CircleX, ClipboardCheck, GitMerge, GitPullRequest, HeartPulse, Inbox, Wand2, MessagesSquare, PanelRight, Play, ShieldQuestion, Undo2, Wrench } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import { age } from "@/lib/format"
import { snoozeTimes, useOrganize } from "@/lib/organize"
import { invoke, type InboxItem, type Target } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { locale, t, tn } from "@/lib/i18n"
import { withKeys } from "@/lib/shortcuts"
import { MergeCard } from "@/components/merge-card"
import { SkippedActs } from "@/components/skipped-acts"
import { DeskCard } from "@/components/desk-view"
import { useDesk } from "@/lib/desk"
import { PageHeader } from "@/components/page-header"
import { toastError } from "@/lib/errors"

/** A question that waits in another app goes only with its answer: Done or Snooze would hide it while a job waits hours. */
const answerFirst = (it: InboxItem) => it.kind === "desk-wait"

const KIND: Record<InboxItem["kind"], [typeof Inbox, string]> = {
  plan: [ClipboardCheck, "Plan waiting for approval"],
  merge: [GitMerge, "Merge waiting for your yes"],
  paused: [CirclePause, "Run paused"],
  failed: [CircleX, "Run failed"],
  done: [CircleCheck, "Run finished"],
  chat: [MessagesSquare, "Chat turn finished"],
  question: [CircleHelp, "Agent question"],
  desk: [AppWindow, "Skipped in other apps"],
  "desk-wait": [AppWindow, "Waiting for you in another app"],
  "app-task": [AppWindow, "App task skipped"],
  review: [GitPullRequest, "Review comments"],
  automation: [HeartPulse, "Automation failing"],
  proposal: [Wand2, "Automation changes proposed"],
  track_message: [Megaphone, "Message from a track"],
}

// type chips: what each one shows
const TYPES: [string, string, InboxItem["kind"][]][] = [
  ["all", "All", []], ["plan", "Plans", ["plan"]], ["merge", "Merges", ["merge"]], ["question", "Questions", ["question", "desk-wait"]], ["desk", "Skipped", ["desk", "app-task"]], ["review", "Reviews", ["review"]],
  ["paused", "Paused", ["paused"]], ["failed", "Failed", ["failed", "automation"]], ["finished", "Finished", ["done", "chat"]],
]
const POPUP = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]'
const when = (t: number) => new Date(t).toLocaleString(locale(), { weekday: "short", hour: "2-digit", minute: "2-digit" })
/** A datetime-local value for a unix ms time, in local time. */
const localInput = (t: number) => { const d = new Date(t - new Date(t).getTimezoneOffset() * 60_000); return d.toISOString().slice(0, 16) }

function Answer({ item, onAnswer }: { item: InboxItem; onAnswer: (text: string) => void }) {
  const [text, setText] = useState("")
  const q = item.question!
  return (
    <div className="mt-2 flex flex-col gap-2">
      <p className="text-sm whitespace-pre-wrap">{q.text}</p>
      {q.in_chat ? <p className="text-xs text-muted-foreground">{t("Open the chat to see all of it and answer.")}</p> : <>
      <div className="flex flex-wrap gap-1.5">
        {q.options.map((o) => <Button key={o} size="xs" variant="outline" className="answer-option" onClick={() => onAnswer(o)}>{o}</Button>)}
      </div>
      <div className="flex gap-2">
        <Input className="answer-text h-7 text-xs" value={text} onChange={(e) => setText(e.target.value)} placeholder={t("Write an answer")}
          onKeyDown={(e) => { if (e.key === "Enter" && text.trim()) { e.preventDefault(); onAnswer(text.trim()) } }} />
        <Button size="sm" className="answer-send" disabled={!text.trim()} onClick={() => onAnswer(text.trim())}>{t("Answer")}</Button>
      </div></>}
    </div>
  )
}

/** The details of the selected item, beside the list (I). */
function Details({ item }: { item?: InboxItem }) {
  const rows: [string, string][] = item ? [
    ["Type", t(item.kind === "question" && item.question?.permission ? "Asks for permission" : KIND[item.kind][1])],
    ["Title", item.title], ["Project", item.project || t("no project")],
    ["When", item.time ? new Date(item.time * 1000).toLocaleString(locale()) : t("unknown")],
    ["State", [item.done ? t("done") : t("open"), item.seen ? t("read") : t("unread")].join(", ")],
    item.track ? ["Track", item.track] : item.kind === "review" ? ["Pull request", t("#{n} in {repo}", { n: String(item.number), repo: String(item.repo) })] : item.automation ? ["Automation", item.automation]
      : [item.space ? "Run folder" : "Chat", item.space || item.chat || ""],
    ...(item.question ? [["Question", item.question.text] as [string, string]] : []),
  ] : []
  return (
    <aside id="inbox-info" aria-label={t("Item details")} className="sticky top-6 h-fit w-72 shrink-0 rounded-lg border bg-card p-4">
      <h2 className="mb-3 text-title font-medium">{t("Details")}</h2>
      {item ? <dl className="flex flex-col gap-2 text-xs">
        {rows.map(([k, v]) => <div key={k}><dt className="text-muted-foreground">{t(k)}</dt><dd className="break-all">{v}</dd></div>)}
      </dl> : <p className="text-xs text-muted-foreground">{t("Nothing selected.")}</p>}
    </aside>
  )
}

/** Everything that waits for the user, across all projects and chats. "All" also shows the items marked done.
 *  Keys (outside text fields): J / K move, G G first, ⇧G last, Enter or O opens, E done (or restore), U read or unread,
 *  ⇧E all shown done, S snooze menu, I details. */
/** What Open shows: a review item's pull request on the Reviews page, else its run, chat or automation. */
const targetOf = (it: InboxItem): Target => (it.kind === "review" ? { repo: it.repo, pr: it.number } : it)

export function InboxView({ items, home, onOpen, onChanged, all, setAll }: {
  items: InboxItem[]; home: string; onOpen: (target: Target) => void; onChanged: () => void | Promise<unknown>; all: boolean; setAll: (all: boolean) => void
}) {
  const { org, set } = useOrganize()
  const desk = useDesk()   // a job's question that waits for you: its live card
  const [type, setType] = useState("all"), [selId, setSelIdState] = useState<string | null>(null)
  const selRef = useRef<string | null>(null)  // keys read it, so fast presses never act on a stale selection
  const setSelId = (id: string | null) => { selRef.current = id; setSelIdState(id) }
  const [custom, setCustom] = useState<{ item: InboxItem; value: string } | null>(null)
  const [info, setInfo] = useState(false), [answers, setAnswers] = useState(0), lastG = useRef(0)
  const listRef = useRef<HTMLUListElement>(null)
  const kinds = TYPES.find((x) => x[0] === type)![2]
  const shown = kinds.length ? items.filter((i) => kinds.includes(i.kind)) : items
  const sel = shown.findIndex((i) => i.id === selId)

  async function call(cmd: string, args: Record<string, unknown>, ok: string) {
    let sent = false
    try { await invoke(cmd, args); sent = true; if (ok) toast.success(ok) } catch (e) { toastError(e, t("Could not change it")) }
    onChanged()
    return sent
  }
  const done = (ids: string[]) => call("mark_inbox", { ids, done: true }, "")
  const gone = () => t("What was skipped in other apps is deleted, also its pictures.")
  const oneDone = async (it: InboxItem) => { if (await done([it.id]) && it.kind === "desk") toast(gone(), { id: "inbox-desk-done" }) }
  // every shown item at once (⇧E, Mark all done): said, with an Undo that brings them back
  const allDone = async (ids: string[]) => {
    if (!(await done(ids))) return
    const desk = shown.some((i) => i.kind === "desk" && ids.includes(i.id))
    toast(tn(ids.length, "Marked {n} item done", "Marked {n} items done"), { id: "inbox-all-done", description: desk ? gone() : undefined,
      action: { label: t("Undo"), onClick: () => { call("mark_inbox", { ids, done: false, restore: true }, "") } } })
  }
  const restore = (it: InboxItem) => call("mark_inbox", { ids: [it.id], done: false, restore: true }, "")
  const toggleRead = (it: InboxItem) => call("mark_inbox", { ids: [it.id], done: false, unread: it.seen }, "")
  async function snooze(it: InboxItem, until: number) {
    if (!(until > Date.now())) { toast.error(t("Pick a time in the future")); return }
    const now = Date.now(), keep = Object.fromEntries(Object.entries(org.snoozed).filter(([, t]) => t > now))
    if (!(await set("snoozed", { ...keep, [it.id]: until }))) return
    // it comes back unread when its time comes
    await call("mark_inbox", { ids: [it.id], done: false, unread: true }, t("Snoozed until {time}", { time: when(until) }))
  }

  // keyboard triage; the handler sees the latest state through the ref
  const keys = useRef<(e: KeyboardEvent) => void>(() => {})
  keys.current = (e: KeyboardEvent) => {
    if (e.metaKey || e.ctrlKey || e.altKey || document.querySelector(POPUP)) return
    const t = e.target as HTMLElement | null
    if (t && (t.matches?.("input,textarea,select,[role=combobox]") || t.isContentEditable)) return
    const sel = shown.findIndex((i) => i.id === selRef.current), k = e.key.toLowerCase(), it = shown[sel]
    const move = (i: number) => {
      const next = shown[Math.max(0, Math.min(shown.length - 1, i))]
      if (!next) return
      setSelId(next.id)
      listRef.current?.querySelector<HTMLElement>(`[data-id="${CSS.escape(next.id)}"]`)?.focus()
    }
    if (k === "j" || k === "k") { e.preventDefault(); move(sel < 0 ? 0 : sel + (k === "j" ? 1 : -1)); return }
    if (k === "g") {  // ⇧G last; G G first
      e.preventDefault()
      if (e.shiftKey) move(shown.length - 1)
      else if (Date.now() - lastG.current < 800) { lastG.current = 0; move(0) } else lastG.current = Date.now()
      return
    }
    const onItem = t === document.body || !!t?.classList.contains("inbox-item")
    if (((e.key === "Enter" && onItem) || k === "o") && it) { e.preventDefault(); onOpen(targetOf(it)); return }
    if (k === "e" && e.shiftKey) { e.preventDefault(); const open = shown.filter((i) => !i.done && !answerFirst(i)); if (open.length) allDone(open.map((i) => i.id)); return }
    if (k === "e" && it?.done) { e.preventDefault(); restore(it); return }
    if (k === "e" && it && !answerFirst(it)) { e.preventDefault(); if (!all) setSelId(shown[sel + 1]?.id ?? shown[sel - 1]?.id ?? null); oneDone(it); return }
    if (k === "u" && it) { e.preventDefault(); toggleRead(it); return }
    if (k === "s" && it && !it.done) { e.preventDefault(); listRef.current?.querySelector<HTMLElement>(`[data-id="${CSS.escape(it.id)}"] .inbox-snooze`)?.click(); return }
    if (k === "i") { e.preventDefault(); setInfo((v) => !v) }
  }
  useEffect(() => {
    const h = (e: KeyboardEvent) => keys.current(e)
    addEventListener("keydown", h); return () => removeEventListener("keydown", h)
  }, [])
  // the moved-to item gets the focus once it is drawn
  useEffect(() => {
    const a = document.activeElement
    if (selId && (a === document.body || a?.classList.contains("inbox-item"))) listRef.current?.querySelector<HTMLElement>(`[data-id="${CSS.escape(selId)}"]`)?.focus()
  }, [selId, items])

  const times = snoozeTimes()
  return (
    <div id="inbox" className="mx-auto flex max-w-list gap-6 p-6">
    <div className="flex min-w-0 flex-1 flex-col gap-4">
      <PageHeader title={t("Inbox")} className="items-center" actions={<>
          {shown.some((i) => !i.done && !answerFirst(i)) && <Button id="inbox-all-done" size="xs" variant="ghost" title={withKeys(t("Mark all shown done"), "inbox-all-done")} onClick={() => allDone(shown.filter((i) => !i.done && !answerFirst(i)).map((i) => i.id))}><CheckCheck />{t("Mark all done")}</Button>}
          <Button id="inbox-info-toggle" size="icon-xs" variant="ghost" aria-label={t("Details")} title={withKeys(t("Details"), "inbox-info")} aria-pressed={info} onClick={() => setInfo((v) => !v)}><PanelRight /></Button>
        </>}>
        <span className="font-mono text-xs text-muted-foreground">{items.length}</span>
        <div id="inbox-scope" role="group" aria-label={t("Show")} className="ml-2 flex relative isolate rounded-md border p-0.5">
          <SegPill />
          {([[false, "Open"], [true, "All"]] as const).map(([a, label]) => (
            <button key={label} data-scope={label.toLowerCase()} aria-pressed={all === a} onClick={() => setAll(a)}
              className={cn("rounded-sm px-2 py-0.5 text-xs text-muted-foreground hover:text-foreground", all === a && "text-foreground")}>{t(label)}</button>
          ))}
        </div>
      </PageHeader>
      {items.length > 0 && (
        <div className="flex flex-wrap gap-1.5" role="group" aria-label={t("Type")} id="inbox-chips">
          {TYPES.map(([id, label, ks]) => {
            const n = ks.length ? items.filter((i) => ks.includes(i.kind)).length : items.length
            return (
              <button key={id} data-type={id} aria-pressed={type === id} onClick={() => setType(id)}
                className={cn("inbox-chip rounded-full border px-2.5 py-0.5 text-xs text-muted-foreground hover:text-foreground", type === id && "border-brand bg-brand/10 text-foreground")}>
                {t(label)} <span className="tabular-nums">{n}</span>
              </button>
            )
          })}
        </div>
      )}
      {items.length === 0 && (
        <div className="flex flex-col items-center gap-3 rounded-lg border bg-card p-10 text-center">
          <Inbox className="size-5 text-muted-foreground" />
          <p className="text-sm text-muted-foreground">{t("Nothing needs you. Plans and merges to approve, questions, paused, failed and finished work show up here.")}</p>
        </div>
      )}
      {items.length > 0 && shown.length === 0 && <p className="py-6 text-center text-sm text-muted-foreground">{t("Nothing of this type.")}</p>}
      <ul ref={listRef} className="flex flex-col gap-2" aria-label={t("Inbox items")}>
        {shown.map((it, i) => {
          const [Icon, label] = it.kind === "question" && it.question?.permission ? [ShieldQuestion, "Asks for permission"] : KIND[it.kind]
          return (
            <li key={it.id} data-id={it.id} data-kind={it.kind} tabIndex={i === Math.max(sel, 0) ? 0 : -1} aria-current={i === sel || undefined}
              onFocus={(e) => { if (e.target === e.currentTarget) setSelId(it.id) }}
              className={cn("inbox-item rounded-lg border bg-card p-3 outline-none focus-visible:ring-2 focus-visible:ring-ring", !it.seen && !it.done && "unread border-brand/40",
                it.done && "done bg-muted/30",
                i === sel && "sel ring-2 ring-ring/70")}>
              <div className="flex items-start gap-3">
                <Icon className={cn("mt-0.5 size-4 shrink-0", it.kind === "failed" ? "text-destructive" : "text-muted-foreground")} />
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2 text-sm">
                    {!it.seen && !it.done && <span className="size-1.5 shrink-0 rounded-full bg-brand" role="img" aria-label={t("unread")} />}
                    <span className="font-medium">{t(label)}</span>
                    {it.done && <span className="rounded border px-1 text-meta text-muted-foreground">{t("Done")}</span>}
                    <span className="truncate text-muted-foreground">{it.title}</span>
                  </div>
                  <p className="text-xs text-muted-foreground">{[it.project || t("no project"), it.time ? age(it.time) : ""].filter(Boolean).join(" · ")}</p>
                  {it.text && <p className="mt-1 line-clamp-4 text-sm whitespace-pre-wrap">{it.text}</p>}
                  {it.kind === "question" && it.question && !it.done && (
                    <Answer item={it} onAnswer={(text) => call("answer_question", { space: it.space ?? null, chat: it.chat ?? null, id: it.question!.id, text }, t("Answer sent"))} />
                  )}
                  {it.kind === "desk-wait" && (() => {   // the same live card as in a chat: what a yes counts for is in sight
                    const row = desk.find((r) => r.job === it.job && r.question)
                    return row?.question && <div className="mt-2"><DeskCard key={row.question.id} row={row} q={row.question} visible /></div>
                  })()}
                  {it.merge && !it.done && <div className="mt-2"><MergeCard space={it.space!} m={it.merge} guard={answers} onAnswered={async (said) => {
                    setAnswers((n) => n + 1)
                    if (said) { toast.success(said); setSelId(shown[i + 1]?.id ?? shown[i - 1]?.id ?? null) }   // the item goes: its keys and the focus move on
                    await onChanged()
                  }} /></div>}
                  {it.acts && <SkippedActs acts={it.acts} />}
                </div>
                <div className="-my-0.5 flex shrink-0 items-center gap-1.5">
                  {it.done ? <Button size="xs" variant="outline" className="inbox-restore" title={withKeys(t("Restore"), "inbox-done")} onClick={() => restore(it)}><Undo2 />{t("Restore")}</Button> : <>
                  {it.kind === "plan" && <Button size="xs" className="inbox-approve" onClick={() => call("approve_run", { space: it.space, homeOverride: home }, t("Building the plan"))}><Check />{t("Approve plan")}</Button>}
                  {it.kind === "paused" && <Button size="xs" className="inbox-wake" onClick={() => call("wake_run", { space: it.space }, t("Going on now"))}><Play />{t("Resume")}</Button>}
                  {it.kind === "review" && <Button size="xs" className="inbox-fix" title={it.count == null ? t("Start a fix chat for the new comments; you push") : tn(it.count, "Start a fix chat for {n} new comment; you push", "Start a fix chat for {n} new comments; you push")}
                    onClick={() => dispatchEvent(new CustomEvent("practorum:autofix-take", { detail: { repo: it.repo, number: it.number, done: onChanged } }))}><Wrench />{t("Fix")}</Button>}
                  {it.kind !== "desk-wait" && (it.kind !== "desk" || it.space || it.automation) && <Button size="xs" variant="outline" className="inbox-open" onClick={() => onOpen(targetOf(it))}>{t("Open")}</Button>}
                  {!answerFirst(it) && <>
                  <DropdownMenu>
                    <DropdownMenuTrigger render={<Button size="icon-xs" variant="ghost" className="inbox-snooze" aria-label={t("Snooze")} title={t("Snooze")}><AlarmClock /></Button>} />
                    <DropdownMenuContent align="end" className="w-52">
                      <DropdownMenuItem className="snooze-later" onClick={() => snooze(it, times.later)}>{t("Later today")}<span className="ml-auto text-xs text-muted-foreground">{when(times.later)}</span></DropdownMenuItem>
                      <DropdownMenuItem className="snooze-tomorrow" onClick={() => snooze(it, times.tomorrow)}>{t("Tomorrow")}<span className="ml-auto text-xs text-muted-foreground">{when(times.tomorrow)}</span></DropdownMenuItem>
                      <DropdownMenuItem className="snooze-week" onClick={() => snooze(it, times.week)}>{t("Next week")}<span className="ml-auto text-xs text-muted-foreground">{when(times.week)}</span></DropdownMenuItem>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem className="snooze-custom" onClick={() => setCustom({ item: it, value: localInput(times.tomorrow) })}>{t("Pick a time…")}</DropdownMenuItem>
                    </DropdownMenuContent>
                  </DropdownMenu>
                  <Button size="icon-xs" variant="ghost" className="inbox-done" aria-label={t("Mark done")} title={withKeys(t("Mark done"), "inbox-done")} onClick={() => oneDone(it)}><Check /></Button>
                  </>}
                  </>}
                </div>
              </div>
            </li>
          )
        })}
      </ul>
    </div>
      {info && <Details item={shown[sel] || shown[0]} />}
      <Dialog open={!!custom} onOpenChange={(o) => { if (!o) setCustom(null) }}>
        <DialogContent id="snooze-dialog" className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>{t("Snooze until")}</DialogTitle>
            <DialogDescription className="truncate">{custom?.item.title}</DialogDescription>
          </DialogHeader>
          <Input id="snooze-at" type="datetime-local" aria-label={t("Snooze until")} value={custom?.value || ""}
            onChange={(e) => setCustom((c) => c && { ...c, value: e.target.value })} />
          <DialogFooter>
            <Button variant="outline" onClick={() => setCustom(null)}>{t("Cancel")}</Button>
            <Button id="snooze-save" disabled={!custom?.value} onClick={() => { if (custom) { snooze(custom.item, new Date(custom.value).getTime()); setCustom(null) } }}>{t("Snooze")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
