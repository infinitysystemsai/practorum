// Background mode in a chat: the question about an act in another app, and the picture the agent works from. What the card
// shows is what a yes counts for: all text as plain text, no key that answers, and each answer with its question's id.
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react"
import { Check, MousePointer2, ShieldQuestion, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Lightbox } from "@/components/markdown"
import { errorText } from "@/lib/errors"
import { readDesk, useArmed, useDeskPicture } from "@/lib/desk"
import { invoke, notify, type DeskPicture, type DeskQuestion, type DeskRow } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { t } from "@/lib/i18n"

const ANSWERS: Record<string, string> = { allow_app: "Allow in this app", allow_once: "Allow once", allow_unnamed: "Allow unclear clicks and keys", deny: "Deny",
  do_it_once: "Do it once", dont: "Don't" }   // the last two: a job's question that waits for you
const isNo = (a: string) => a === "deny" || a === "dont"
const asks = (app: string) => t("The agent asks for your OK in “{app}”", { app })

const told = new Set<string>()
/** One system notification per question, when it opens: the app and the chat, never what the agent wants to type. A click opens
 *  the chat; for a job of a run or an automation, the Inbox, where its question waits. */
export function notifyDesk(rows: DeskRow[], title: (chat: string) => string) {
  for (const { chat, app, question } of rows) {
    if (!question || told.has(question.id)) continue
    told.add(question.id)
    if (chat) notify("question", t("The agent asks for your OK"), t("“{app}”, in the chat “{title}”. Open the chat to answer.", { app, title: title(chat) }), { chat }, question.id)
    else notify("question", t("The agent asks for your OK"), t("“{app}”, in a run or an automation. Open the Inbox to answer.", { app }), { inbox: true }, question.id)
  }
}

type Size = { w: number; h: number }
/** The arrow's point, when it is in the picture: it counts in the picture's own pixels. */
const pointIn = (pic: DeskPicture, size: Size | null) => pic.arrow && size && pic.arrow[0] >= 0 && pic.arrow[1] >= 0 && pic.arrow[0] <= size.w && pic.arrow[1] <= size.h ? pic.arrow : null

/** The picture with the arrow on it, which stands right at any size. `onSize`: the picture is there, or (null) cannot be shown. */
function Shot({ pic, size, alt, className, onSize }: { pic: DeskPicture; size: Size | null; alt: string; className?: string; onSize?: (s: Size | null) => void }) {
  const at = pointIn(pic, size)
  return (
    <span className="relative inline-block max-w-full align-top">
      <img src={"data:image/jpeg;base64," + pic.jpeg_base64} alt={alt} draggable={false} className={cn("block max-w-full", className)}
        onLoad={(e) => onSize?.({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })} onError={() => onSize?.(null)} />
      {at && size && <span aria-hidden className="desk-arrow pointer-events-none absolute" style={{ left: `${(at[0] / size.w) * 100}%`, top: `${(at[1] / size.h) * 100}%` }}>
        {/* the icon's tip is 4 of its 24 units in */}
        <MousePointer2 className="size-6 -translate-1 fill-brand stroke-white drop-shadow-md" /></span>}
    </span>
  )
}

/** `onShown`: this picture is on screen (true) or cannot be shown (false). */
function Picture({ pic, className, onShown }: { pic: DeskPicture; className: string; onShown?: (pic: DeskPicture, ok: boolean) => void }) {
  const [open, setOpen] = useState(false), [got, setGot] = useState<{ of: string; size: Size | null } | null>(null)
  const size = got?.of === pic.jpeg_base64 ? got.size : null, app = pic.app, at = pointIn(pic, size)
  const alt = at ? t("What the agent saw last of “{app}”, with an arrow where it acts", { app }) : t("What the agent saw last of “{app}”", { app })
  return (
    <div className="desk-picture min-w-0">
      <button className="block max-w-full cursor-zoom-in overflow-hidden rounded-md border bg-muted outline-none focus-visible:ring-3 focus-visible:ring-ring/50" aria-label={t("Enlarge {name}", { name: alt })} onClick={() => setOpen(true)}>
        <Shot pic={pic} size={size} alt={alt} className={className} onSize={(s) => { setGot({ of: pic.jpeg_base64, size: s }); onShown?.(pic, !!s) }} />
      </button>
      {pic.arrow && size && !at && <p className="desk-outside mt-1 text-xs text-muted-foreground">{t("The place is outside this picture.")}</p>}
      <Lightbox open={open} onOpenChange={setOpen} title={t("What the agent saw last of “{app}”", { app })}><div className="desk-picture"><Shot pic={pic} size={size} alt={alt} /></div></Lightbox>
    </div>
  )
}

/** The picture of the last look while the agent works, under the bar. */
export function LivePicture({ pic }: { pic: DeskPicture }) {
  return (
    <div className="desk-live mt-2 flex shrink-0 items-end gap-3 text-xs text-muted-foreground">
      <Picture pic={pic} className="max-h-28" />
      <p className="min-w-0 pb-0.5">{t("What the agent saw last. It is not saved in the chat.")}</p>
    </div>
  )
}

/** The core's text. What it quotes from an app or the agent has its own look, so no quote reads as a sentence of the app; in a
 *  quote the core leaves no “ or ”. `read`: a yes hangs on each quote (useArmed). */
export function Said({ text, read }: { text: string; read?: string }) {
  return text.split(/(“[^”]*”)/).map((x, i) => i % 2 ? <span key={i} data-read={read} className="desk-quote rounded-sm bg-foreground/10 box-decoration-clone px-0.5">{x}</span> : x)
}

const PICTURE_WAIT = 3000

/** A question about an app. `visible`: its chat is on screen. Its chat's tile is a size container (chat-view.tsx): in a low
 *  one the card gets tighter, so No, which comes first, and the other answers stay in sight. */
export function DeskCard({ row, q, visible }: { row: DeskRow; q: DeskQuestion; visible: boolean }) {
  const pic = useDeskPicture(row, q.id, visible)
  const [shown, setShown] = useState<{ jpeg: string; ok: boolean } | null>(null), [late, setLate] = useState(false)
  useEffect(() => { setLate(false); const id = setTimeout(() => setLate(true), PICTURE_WAIT); return () => clearTimeout(id) }, [q.id, visible])
  const came = pic && shown?.jpeg === pic.jpeg_base64 ? shown.ok : undefined   // the same picture with another arrow does not load again
  const state = came ? "there" : pic === null || came === false || late ? "none" : "reading"
  const [busy, setBusy] = useState(false), sent = useRef(false), card = useRef<HTMLDivElement>(null)
  const { armed, read, now } = useArmed(JSON.stringify([q, state, row.picture]), card, visible)
  const off = busy || !armed, early = useRef(false)   // early: the press began while the buttons were off
  // what must be in sight for each yes; No needs nothing but itself
  const needs = (a: string) => isNo(a) ? [] : a === "allow_unnamed" ? ["question", "session"] : ["question"]
  const held = (a: string) => off || (!isNo(a) && state === "reading") || !needs(a).every((x) => read.includes(x))
  async function answer(a: string) {
    if (held(a) || sent.current || !now(...needs(a))) return
    sent.current = true; setBusy(true)
    try { await invoke("desk_answer", { id: q.id, answer: a }) }
    catch (e) { toast.error(t("Your answer did not count: {error}", { error: errorText(e) })) }
    await readDesk()   // the core says what is still open: the card goes with its question
    sent.current = false; setBusy(false)
  }
  const heading = asks(row.app), [said, setSaid] = useState("")
  useEffect(() => { const id = setTimeout(() => setSaid(heading), 50); return () => clearTimeout(id) }, [heading])   // a live region speaks changes only
  const region = useRef<HTMLDivElement>(null), [more, setMore] = useState(false)
  useLayoutEffect(() => {   // what does not fit is said: nobody allows a text whose end they did not see
    const el = region.current
    if (!el) return
    const ro = new ResizeObserver(() => setMore(el.scrollHeight > el.clientHeight + 1))
    ro.observe(el); if (el.firstElementChild) ro.observe(el.firstElementChild)
    return () => ro.disconnect()
  }, [])
  // a new question comes into sight, also while the user writes in the message box below it: the focus and the caret stay
  useLayoutEffect(() => { if (visible) for (const el of [card, region]) el.current?.scrollIntoView({ block: "nearest" }) }, [visible])
  const onShown = useCallback((p: DeskPicture, ok: boolean) => setShown({ jpeg: p.jpeg_base64, ok }), [])
  return (
    <div ref={card} role="group" aria-labelledby={"desk-head-" + q.id} data-id={q.id} className="desk-card flex gap-3 rounded-lg border border-info/30 bg-info/5 p-4 [@container_(max-height:31rem)]:p-2">
      <ShieldQuestion className="mt-0.5 size-4 shrink-0 text-info [@container_(max-height:31rem)]:hidden" />
      <div className="flex min-w-0 flex-1 flex-col gap-3 [@container_(max-height:31rem)]:gap-1">
        {/* in a low tile the bar above says it, and the text names the app */}
        <div className="[@container_(max-height:31rem)]:sr-only">
          <span role="status" className="sr-only">{said}</span>
          <p id={"desk-head-" + q.id} className="text-sm font-medium wrap-anywhere">{heading}</p>
        </div>
        <div ref={region} data-read="question" tabIndex={0} role="group" aria-label={t("What the agent asks")} className="desk-scroll @container max-h-[clamp(6rem,100cqh-29rem,18rem)] overflow-y-auto [@container_(max-height:31rem)]:h-18 [@container_(max-height:31rem)]:max-h-none rounded-md border bg-background/60 outline-none focus-visible:ring-3 focus-visible:ring-ring/50">
          <div className="flex flex-col gap-3 p-3 @lg:flex-row @max-md:p-2">
            <div className="flex min-w-0 flex-1 flex-col gap-2">
              <p className="desk-text text-sm wrap-anywhere whitespace-break-spaces"><Said text={q.text} /></p>
              <p className="desk-why text-xs wrap-anywhere whitespace-pre-wrap text-muted-foreground"><Said text={q.why} /></p>
              {state !== "there" && <p className="desk-no-picture text-xs text-muted-foreground">{state === "reading" ? t("Reading the picture…")
                : q.no_picture ? t("No picture: {why}.", { why: q.no_picture }) : t("No picture of this app.")}</p>}
            </div>
            {pic && came !== false && <div className="top-3 min-w-0 self-start @lg:sticky @lg:max-w-1/2"><Picture pic={pic} className="max-h-48" onShown={onShown} />
              <p className="desk-last mt-1 text-xs text-muted-foreground">{t("What the agent saw last. It may have acted since then.")}</p></div>}
          </div>
        </div>
        {/* in a low tile its line is always kept, so the answers do not move when the picture comes */}
        <p className={cn("-mt-1 [@container_(max-height:31rem)]:mt-0 text-xs font-medium", more ? "desk-more" : "hidden [@container_(max-height:31rem)]:invisible [@container_(max-height:31rem)]:block")}>{t("Scroll to see all of it.")}</p>
        <div className="flex flex-col gap-2 [@container_(max-height:31rem)]:gap-1">
          <div className="flex flex-wrap gap-2 [@container_(max-height:31rem)]:gap-1" onPointerDownCapture={() => { early.current = off }}>
            {[...q.answers].sort((a, b) => Number(isNo(b)) - Number(isNo(a))).map((a) => (
              <Button key={a} data-answer={a} data-yes size="sm" className="h-auto min-h-8 max-w-full whitespace-normal [@container_(max-height:31rem)]:min-h-6 [@container_(max-height:31rem)]:px-1.5 [@container_(max-height:31rem)]:text-xs" variant={a === "allow_app" || a === "allow_once" || a === "do_it_once" ? "default" : "outline"} disabled={held(a)} onClick={(e) => { if (!early.current || !e.detail) answer(a) }}>
                {isNo(a) ? <X /> : a !== "allow_unnamed" && <Check />}{q.mouse && (a === "allow_once" || a === "do_it_once") ? t("Let it use the mouse") : t(ANSWERS[a] ?? a)}</Button>
            ))}
          </div>
          {q.answers.includes("allow_unnamed") && <p data-read="session" className="desk-session text-xs wrap-anywhere text-muted-foreground">
            {t("Until you press Stop, it no longer asks in “{app}” when it is not sure what a click or key does. It still asks before a Return or Space that may press or send something, and before it sends, deletes or pays.", { app: row.app })}</p>}
        </div>
      </div>
    </div>
  )
}
