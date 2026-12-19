import { useState } from "react"
import { ArrowDown, ArrowUp, Clock, Loader2, Paperclip, Pencil, Send, X } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Textarea } from "@/components/ui/textarea"
import { t } from "@/lib/i18n"

// steer: sent into the running turn, not taken yet; model, effort, auto: what the composer had when it was queued
export type Queued = { id: number; text: string; files: string[]; steer?: boolean; model?: string; effort?: string; auto?: string }

/** Messages waiting for the running turn: edit, reorder, remove, or send one now. `steerable`: the engine can take
 *  a message during the turn; otherwise "send now" stops the turn first. `held`: a Stop paused the queue. */
export function QueuePanel({ id, queue, setQueue, busy, steerable, held, onSendNow, editing, setEditing }: {
  id?: string; queue: Queued[]; setQueue: (f: (q: Queued[]) => Queued[]) => void; busy: boolean; steerable: boolean; held: boolean
  onSendNow: (q: Queued) => void
  editing: number | null; setEditing: (id: number | null) => void   // the chat's: nothing is sent while one is edited
}) {
  const [draft, setDraft] = useState("")
  if (!queue.length) return null
  const move = (i: number, by: number) => setQueue((q) => { const n = [...q], [x] = n.splice(i, 1); n.splice(i + by, 0, x); return n })
  const save = (qid: number) => { const text = draft.trim(); if (text) setQueue((q) => q.map((x) => (x.id === qid ? { ...x, text } : x))); setEditing(null) }
  const now = busy && !steerable ? t("Stop the turn and send this now") : busy ? t("Send now, into the running turn") : t("Send now")
  return (
    <section id={id} aria-label={t("Queued messages")} className="mb-2 rounded-lg border border-brand/30 bg-brand/5 p-2 text-xs">
      <div className="flex items-center gap-1.5 px-1 pb-1.5 font-medium">
        <Clock className="size-3.5 text-brand" />{t("{n} queued", { n: queue.length })}
        <span className="font-normal text-muted-foreground">
          {held ? t("· paused: send one to go on") : busy ? (steerable ? t("· sent one by one after this turn, or now into it") : t("· sent one by one after this turn; Codex cannot take a message mid-turn, so sending now stops the turn")) : ""}
        </span>
      </div>
      <ol className="flex flex-col gap-1">
        {queue.map((q, i) => (
          <li key={q.id} className="queued flex items-start gap-1 rounded-md bg-background/60 py-1 pr-1 pl-2" data-steer={q.steer || undefined}>
            {editing === q.id ? (
              <Textarea autoFocus aria-label={t("Edit the queued message")} value={draft} onChange={(e) => setDraft(e.target.value)} className="min-h-14 flex-1 text-xs"
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); save(q.id) }
                  else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setEditing(null) }
                }} onBlur={() => save(q.id)} />
            ) : (
              <span className="min-w-0 flex-1 py-0.5 whitespace-pre-wrap break-words">
                {q.steer && <span className="mr-1 inline-flex items-center gap-1 text-muted-foreground"><Loader2 className="size-3 animate-spin" />{t("Sending into the turn ·")}</span>}
                {q.text}{q.files.length > 0 && <span className="ml-1 inline-flex items-center gap-0.5 text-muted-foreground"><Paperclip className="size-3" />{q.files.length}</span>}
              </span>
            )}
            <Button size="icon-xs" variant="ghost" aria-label={t("Move up")} disabled={i === 0} onClick={() => move(i, -1)}><ArrowUp /></Button>
            <Button size="icon-xs" variant="ghost" aria-label={t("Move down")} disabled={i === queue.length - 1} onClick={() => move(i, 1)}><ArrowDown /></Button>
            <Button size="icon-xs" variant="ghost" aria-label={t("Edit message")} disabled={q.steer} onClick={() => { setDraft(q.text); setEditing(q.id) }}><Pencil /></Button>
            <Button size="icon-xs" variant="ghost" aria-label={now} title={now} disabled={q.steer} className="send-now" onClick={() => onSendNow(q)}><Send /></Button>
            <Button size="icon-xs" variant="ghost" aria-label={t("Remove from the queue")} disabled={q.steer} onClick={() => setQueue((x) => x.filter((y) => y.id !== q.id))}><X /></Button>
          </li>
        ))}
      </ol>
    </section>
  )
}
