// Background mode in a chat: the question about an act in another app, and the picture the agent works from. What the card
// shows is what a yes counts for: all text as plain text, no key that answers, and each answer with its question's id.
import { useEffect, useLayoutEffect, useRef, useState } from "react"
import { Check, MousePointer2, ShieldQuestion, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Lightbox } from "@/components/markdown"
import { errorText } from "@/lib/errors"
import { readDesk, useDeskPicture } from "@/lib/desk"
import { invoke, notify, type DeskPicture, type DeskQuestion, type DeskRow } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { t } from "@/lib/i18n"

const ANSWERS: Record<string, string> = { allow_app: "Allow in this app", allow_once: "Allow once", allow_unnamed: "Allow unnamed clicks", deny: "Deny" }
const asks = (app: string) => t("The agent asks for your OK in {app}", { app })

const told = new Set<string>()
/** One system notification per question: the app and the chat, never what the agent wants to type. A click opens the chat. */
export function notifyDesk(rows: DeskRow[], title: (chat: string) => string) {
  for (const { chat, app, question } of rows) {
    if (!question || told.has(question.id)) continue
    told.add(question.id)
    notify("question", t("The agent asks for your OK"), t("{app}, in the chat “{title}”. Open the chat to answer.", { app, title: title(chat) }), { chat })
  }
}

/** The picture with the arrow on it; the arrow counts in the picture's own pixels, so it stands right at any size. */
function Shot({ pic, alt, className }: { pic: DeskPicture; alt: string; className?: string }) {
  const src = "data:image/jpeg;base64," + pic.jpeg_base64, [size, setSize] = useState({ src: "", w: 0, h: 0 })
  const [x, y] = pic.arrow || [-1, -1], at = !!pic.arrow && size.src === src && x >= 0 && y >= 0 && x <= size.w && y <= size.h
  return (
    <span className="relative inline-block max-w-full align-top">
      <img src={src} alt={alt} draggable={false} className={cn("block max-w-full", className)}
        onLoad={(e) => setSize({ src, w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })} />
      {at && <span aria-hidden className="desk-arrow pointer-events-none absolute" style={{ left: `${(x / size.w) * 100}%`, top: `${(y / size.h) * 100}%` }}>
        {/* the icon's tip is 4 of its 24 units in */}
        <MousePointer2 className="size-6 -translate-1 fill-brand stroke-white drop-shadow-md" /></span>}
    </span>
  )
}

function Picture({ pic, app, className }: { pic: DeskPicture; app: string; className: string }) {
  const [open, setOpen] = useState(false)
  const alt = pic.arrow ? t("The newest picture of {app}, with an arrow where the agent acts", { app }) : t("The newest picture of {app}", { app })
  return (
    <div className="desk-picture min-w-0">
      <button className="block max-w-full cursor-zoom-in overflow-hidden rounded-md border bg-muted outline-none focus-visible:ring-3 focus-visible:ring-ring/50" aria-label={t("Enlarge {name}", { name: alt })} onClick={() => setOpen(true)}>
        <Shot pic={pic} alt={alt} className={className} />
      </button>
      <Lightbox open={open} onOpenChange={setOpen} title={t("The newest picture of {app}", { app })}><div className="desk-picture"><Shot pic={pic} alt={alt} /></div></Lightbox>
    </div>
  )
}

/** The newest picture while the agent works, under the bar. */
export function LivePicture({ pic, app }: { pic: DeskPicture; app: string }) {
  return (
    <div className="desk-live mt-2 flex shrink-0 items-end gap-3 text-xs text-muted-foreground">
      <Picture pic={pic} app={app} className="max-h-28" />
      <p className="min-w-0 pb-0.5">{t("What the agent saw last. It is not saved in the chat.")}</p>
    </div>
  )
}

/** A question about an app. `visible`: its chat is on screen. Its chat's tile is a size container (chat-view.tsx): in a low
 *  one the text gets less room and scrolls, so the buttons stay near. */
export function DeskCard({ row, q, visible }: { row: DeskRow; q: DeskQuestion; visible: boolean }) {
  const pic = useDeskPicture(row.chat, q.id, visible)
  const [busy, setBusy] = useState(false), sent = useRef(false)
  // a click meant for something else is no answer: the buttons wait half a second after the card, its question or its size changed
  const look = JSON.stringify([q, visible, pic === undefined ? "reading" : !!pic]), [armed, setArmed] = useState("")
  useEffect(() => { const id = setTimeout(() => setArmed(look), 500); return () => clearTimeout(id) }, [look])
  const off = busy || armed !== look, early = useRef(false)   // early: the press began while the buttons were off
  async function answer(a: string) {
    if (off || sent.current) return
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
  return (
    <div role="group" aria-labelledby={"desk-head-" + q.id} data-id={q.id} className="desk-card flex gap-3 rounded-lg border border-info/30 bg-info/5 p-4">
      <ShieldQuestion className="mt-0.5 size-4 shrink-0 text-info" />
      <div className="flex min-w-0 flex-1 flex-col gap-3">
        <div>
          <span role="status" className="sr-only">{said}</span>
          <p id={"desk-head-" + q.id} className="text-sm font-medium wrap-anywhere">{heading}</p>
        </div>
        <div ref={region} tabIndex={0} role="group" aria-label={t("What the agent asks")} className="desk-scroll @container max-h-[clamp(6rem,100cqh-27rem,18rem)] overflow-y-auto rounded-md border bg-background/60 outline-none focus-visible:ring-3 focus-visible:ring-ring/50">
          <div className="flex flex-col gap-3 p-3 @lg:flex-row">
            <div className="flex min-w-0 flex-1 flex-col gap-2">
              <p className="desk-text text-sm wrap-anywhere whitespace-break-spaces">{q.text}</p>
              <p className="desk-why text-xs wrap-anywhere whitespace-pre-wrap text-muted-foreground">{q.why}</p>
              {pic === null && <p className="desk-no-picture text-xs text-muted-foreground">{t("No picture of this app yet.")}</p>}
            </div>
            {pic && <div className="top-3 min-w-0 self-start @lg:sticky @lg:max-w-1/2"><Picture pic={pic} app={row.app} className="max-h-48" /></div>}
          </div>
        </div>
        {more && <p className="desk-more -mt-1 text-xs font-medium">{t("Scroll to see all of it.")}</p>}
        <div className="flex flex-wrap gap-2" onPointerDownCapture={() => { early.current = off }}>
          {q.answers.map((a) => (
            <Button key={a} data-answer={a} size="sm" variant={a === "allow_app" || a === "allow_once" ? "default" : "outline"} disabled={off} onClick={(e) => { if (!early.current || !e.detail) answer(a) }}>
              {a === "deny" ? <X /> : a !== "allow_unnamed" && <Check />}{q.mouse && a === "allow_once" ? t("Let it use the mouse") : t(ANSWERS[a] ?? a)}</Button>
          ))}
        </div>
      </div>
    </div>
  )
}
