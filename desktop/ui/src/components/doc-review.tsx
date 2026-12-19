import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react"
import { Check, MessageSquarePlus, Send } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Textarea } from "@/components/ui/textarea"
import { Markdown } from "@/components/markdown"
import { t, tn } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { errorText } from "@/lib/errors"

/** A comment as the agent gets it: the text it is on, where (line of the source), and what to change. */
export type Note = { quote: string; text: string; line?: number; gone?: boolean }   // gone: the quote is no longer in the text
type Ev = { kind: string; at: number; text?: string; quote?: string; offset?: number; line?: number }
type Thread = { id: string; quote: string; offset?: number; line?: number; entries: { at: number; text: string }[]; open: boolean }

type Box = { l: number; t: number; w: number; h: number }

/** Where `quote` first appears in `text` as [start, end), any run of whitespace matching any other: a selection
 *  across paragraphs reads "\n\n" where the text has "\n" (or the other way round). */
function findLoose(text: string, quote: string): [number, number] | null {
  const q = quote.trim().replace(/\s+/g, " ")
  if (!q) return null
  let flat = ""
  const at: number[] = []   // the index in `text` of each character of `flat`
  for (let i = 0; i < text.length; i++) {
    const space = /\s/.test(text[i])
    if (space && (flat.endsWith(" ") || !flat)) continue
    flat += space ? " " : text[i]; at.push(i)
  }
  const i = flat.indexOf(q)
  return i < 0 ? null : [at[i], at[i + q.length - 1] + 1]
}

/** The boxes (relative to `base`) of the first place `quote` appears in the text under `root`, or null. */
function boxesOf(root: HTMLElement, base: DOMRect, quote: string): Box[] | null {
  const nodes: Text[] = [], walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT)
  for (let n = walk.nextNode(); n; n = walk.nextNode()) nodes.push(n as Text)
  const found = findLoose(nodes.map((n) => n.data).join(""), quote)
  if (!found) return null
  const [at, to] = found, range = document.createRange()
  let pos = 0
  for (const n of nodes) {
    const end = pos + n.data.length
    if (at >= pos && at < end) range.setStart(n, at - pos)
    if (to > pos && to <= end) { range.setEnd(n, to - pos); break }
    pos = end
  }
  return [...range.getClientRects()].filter((r) => r.width > 0).map((r) => ({ l: r.left - base.left, t: r.top - base.top, w: r.width, h: r.height }))
}

const newId = () => "d-" + [...crypto.getRandomValues(new Uint8Array(6))].map((b) => b.toString(16).padStart(2, "0")).join("")

function fold(id: string, events: Ev[]): Thread {
  const first = events[0] || { kind: "created", at: 0 }
  let open = true
  for (const e of events) if (e.kind === "resolved" || e.kind === "sent") open = false; else if (e.kind === "reopened") open = true
  return { id, quote: first.quote || "", offset: first.offset, line: first.line, open,
           entries: events.filter((e) => e.kind === "created" || e.kind === "reply").map((e) => ({ at: e.at, text: e.text || "" })) }
}

/** Where a quote sits in the source: its character offset and line (1-based), or nothing when it is not found. */
export function anchorOf(source: string, quote: string): { offset?: number; line?: number } {
  const at = findLoose(source, quote)?.[0] ?? -1
  return at < 0 ? {} : { offset: at, line: source.slice(0, at).split("\n").length }
}

/** A rendered Markdown document with comment threads in its margin: select text to comment on it, reply, resolve,
 *  and (with onSend) send the open threads to the agent. Threads are kept on disk per document (`doc`). */
export function DocReview({ doc, text, onSend, idp = "doc", bodyId, cardClass, sendLabel }: {
  doc: string; text: string; onSend?: (notes: Note[]) => Promise<boolean>; idp?: string; bodyId?: string; cardClass?: string
  sendLabel?: (n: number) => string
}) {
  const [events, setEvents] = useState<Record<string, Ev[]>>({})
  const threads = useMemo(() => Object.entries(events).map(([id, ev]) => fold(id, ev)), [events])
  const [quote, setQuote] = useState(""), [draft, setDraft] = useState<string | null>(null), [showClosed, setShowClosed] = useState(false)
  const body = useRef<HTMLDivElement>(null), md = useRef<HTMLDivElement>(null)
  const [marks, setMarks] = useState<Record<string, Box[]>>({})
  useEffect(() => {
    let live = true
    setEvents({})
    invoke<{ id: string; events: Ev[] }[]>("list_doc_comments", { doc })
      .then((l) => { if (live) setEvents(Object.fromEntries((l || []).map((x) => [x.id, x.events]))) }, () => {})
    return () => { live = false }
  }, [doc])
  const put = async (id: string, event: Partial<Ev>) => {
    try { const e = await invoke<Ev>("add_doc_comment", { doc, thread: id, event }); setEvents((all) => ({ ...all, [id]: [...(all[id] || []), e || (event as Ev)] })); return true }
    catch (e) { toast.error(t("Could not save the comment: {error}", { error: errorText(e) })); return false }
  }
  const pick = () => {
    const sel = getSelection(), picked = sel?.toString().trim() || ""
    setQuote(picked && sel?.anchorNode && body.current?.contains(sel.anchorNode) ? picked.slice(0, 500) : "")
  }
  const add = async () => {
    if (!draft?.trim()) return
    if (await put(newId(), { kind: "created", quote, text: draft.trim(), ...anchorOf(text, quote) })) { setDraft(null); setQuote("") }
  }
  // each open thread is highlighted where its quote is, with a marker in the margin; measured again on resize
  const anchors = threads.filter((x) => x.open && x.quote).map((x) => x.id + "\u0000" + x.quote).join("\u0001")
  useLayoutEffect(() => {
    const root = body.current, inner = md.current
    if (!root || !inner) return
    const measure = () => {
      const base = root.getBoundingClientRect(), out: Record<string, Box[]> = {}
      for (const x of threads) if (x.open) { const b = boxesOf(inner, base, x.quote); if (b?.length) out[x.id] = b }
      setMarks(out)
    }
    measure()
    const ro = new ResizeObserver(measure); ro.observe(root)
    return () => ro.disconnect()
  }, [anchors, text])   // eslint-disable-line react-hooks/exhaustive-deps
  const top = (id: string) => marks[id]?.[0]?.t ?? Infinity
  const open = threads.filter((x) => x.open).sort((a, b) => top(a.id) - top(b.id)), closed = threads.length - open.length
  const show = (id: string) => { const c = document.querySelector<HTMLElement>(`.doc-thread[data-id="${id}"]`); c?.scrollIntoView({ block: "nearest" }); c?.querySelector<HTMLElement>(".doc-reply")?.focus() }
  const send = async () => {
    // marked sent only once delivered (or kept to be): a failed send leaves them open to send again
    if (!(await onSend?.(open.map((x) => ({ quote: x.quote, line: x.line, text: x.entries.map((e) => e.text).join("\n"), ...(x.quote && !marks[x.id] ? { gone: true } : {}) }))))) return
    for (const x of open) await put(x.id, { kind: "sent" })
  }
  return (
    <div className="doc-review grid grid-cols-[minmax(0,1fr)_14rem] gap-3">
      <div id={bodyId} ref={body} className="relative min-w-0 text-sm leading-relaxed" onMouseUp={pick} onKeyUp={pick}>
        <div ref={md}><Markdown text={text} /></div>
        {Object.entries(marks).map(([id, boxes]) => (
          <span key={id} className="contents">
            {boxes.map((b, i) => <span key={i} data-thread={id} aria-hidden className="doc-mark pointer-events-none absolute rounded-sm bg-brand/20" style={{ left: b.l, top: b.t, width: b.w, height: b.h }} />)}
            <button data-thread={id} aria-label={t("Show the comment on this")} onClick={() => show(id)}
              className="doc-marker absolute -left-3 size-2 rounded-full bg-brand hover:ring-2 hover:ring-ring" style={{ top: boxes[0].t + boxes[0].h / 2 - 4 }} />
          </span>
        ))}
      </div>
      <aside aria-label={t("Comments")} className="flex flex-col gap-2">
        {quote && draft === null && (
          <Button id={`${idp}-comment`} size="sm" variant="outline" className="doc-comment self-start" onClick={() => setDraft("")}><MessageSquarePlus />{t("Comment on the selection")}</Button>
        )}
        {draft !== null && (
          <div className="flex flex-col gap-2 rounded-md border p-2">
            {quote && <blockquote className="line-clamp-3 border-l-2 pl-2 text-xs text-muted-foreground">{quote}</blockquote>}
            <Textarea id={`${idp}-note`} className="doc-note text-xs" autoFocus value={draft} rows={2} aria-label={t("Your comment")} placeholder={t("What should change here?")}
              onChange={(e) => setDraft(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) add() }} />
            <div className="flex gap-2">
              <Button id={`${idp}-note-add`} size="xs" className="doc-note-add" disabled={!draft.trim()} onClick={add}>{t("Add comment")}</Button>
              <Button size="xs" variant="ghost" onClick={() => { setDraft(null); setQuote("") }}>{t("Cancel")}</Button>
            </div>
          </div>
        )}
        {[...open, ...(showClosed ? threads.filter((x) => !x.open) : [])].map((x) => <Card key={x.id} th={x} gone={x.open && !!x.quote && !marks[x.id]} className={cardClass} onReply={(v) => put(x.id, { kind: "reply", text: v })}
          onResolve={() => put(x.id, { kind: x.open ? "resolved" : "reopened" })} />)}
        {!!closed && (
          <button className="doc-closed self-start text-xs text-muted-foreground hover:text-foreground" aria-pressed={showClosed} onClick={() => setShowClosed(!showClosed)}>
            {showClosed ? t("Hide resolved and sent") : tn(closed, "Show {n} resolved or sent", "Show {n} resolved or sent")}</button>
        )}
        {onSend && open.length > 0 && (
          <Button id={`${idp}-send-notes`} size="sm" variant="outline" className="doc-send self-start" onClick={send}><Send />
            {sendLabel ? sendLabel(open.length) : tn(open.length, "Send {n} comment to the agent", "Send {n} comments to the agent")}</Button>
        )}
      </aside>
    </div>
  )
}

function Card({ th, gone, className, onReply, onResolve }: { th: Thread; gone: boolean; className?: string; onReply: (text: string) => Promise<boolean>; onResolve: () => void }) {
  const [reply, setReply] = useState("")
  const go = async () => { if (reply.trim() && await onReply(reply.trim())) setReply("") }
  return (
    <article className={cn("doc-thread flex flex-col gap-1.5 rounded-md border bg-muted/40 p-2 text-xs", !th.open && "opacity-70", className)} data-id={th.id} data-line={th.line}>
      {th.quote && <p className="line-clamp-2 text-muted-foreground">“{th.quote}”</p>}
      {gone && <p className="doc-gone text-meta text-warning">{t("This text is no longer in this version")}</p>}
      {th.entries.map((e, i) => <p key={i} className="doc-entry whitespace-pre-wrap">{e.text}</p>)}
      {th.open && (
        <Textarea className="doc-reply min-h-0 text-xs" rows={1} value={reply} aria-label={t("Reply")} placeholder={t("Reply")}
          onChange={(e) => setReply(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) go() }} />
      )}
      <div className="flex gap-1">
        {th.open && <Button size="xs" variant="ghost" className="doc-reply-add" disabled={!reply.trim()} onClick={go}>{t("Reply")}</Button>}
        <Button size="xs" variant="ghost" className="doc-resolve ml-auto" onClick={onResolve}><Check />{th.open ? t("Resolve") : t("Reopen")}</Button>
      </div>
    </article>
  )
}
