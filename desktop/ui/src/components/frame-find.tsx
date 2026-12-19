import { useEffect, useState } from "react"
import { X } from "lucide-react"
import { Button } from "@/components/ui/button"
import { t } from "@/lib/i18n"

/** ⌘F inside a page shown in a frame with the preview script (preview_agent.js): the query goes to the page, which
 *  highlights the matches and gives back the counts. Only that frame's window is heard; its counts are capped. */
export function FrameFind({ id, frame, onClose }: { id?: string; frame: React.RefObject<HTMLIFrameElement | null>; onClose: () => void }) {
  const [q, setQ] = useState(""), [found, setFound] = useState({ total: 0, at: 0 })
  // "*": the frame's origin is opaque; only its own window gets the query, which carries nothing private
  const post = (q: string, at = 0) => frame.current?.contentWindow?.postMessage({ practorumPreview: 1, kind: "find", q, at }, "*")
  useEffect(() => {
    const h = (e: MessageEvent) => {
      const d = e.data
      if (!frame.current || e.source !== frame.current.contentWindow || !d || d.practorumPreview !== 1 || d.kind !== "find-result") return
      const total = Math.max(0, Math.min(1000, Number(d.total) || 0))
      setFound({ total, at: Math.max(0, Math.min(total - 1, Number(d.at) || 0)) })
    }
    addEventListener("message", h); return () => removeEventListener("message", h)
  }, [frame])
  const close = () => { post(""); onClose() }
  return (
    <div id={id} role="search" className="m-1.5 flex shrink-0 items-center gap-1 rounded-md border bg-card px-2 py-1">
      <input autoFocus aria-label={t("Find in the page")} placeholder={t("Find in the page")} value={q} spellCheck={false} className="h-7 min-w-0 flex-1 bg-transparent text-sm outline-none"
        onChange={(e) => { const v = e.target.value; setQ(v); if (!v) setFound({ total: 0, at: 0 }); post(v) }}
        onKeyDown={(e) => {
          if (e.key === "Enter") { e.preventDefault(); if (found.total) post(q, found.at + (e.shiftKey ? -1 : 1)) }
          else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close() }
        }} />
      <span aria-live="polite" className="text-xs text-muted-foreground tabular-nums">{q ? (found.total ? t("{n} of {total}", { n: found.at + 1, total: found.total }) : t("No matches")) : ""}</span>
      <Button size="icon-xs" variant="ghost" aria-label={t("Close find")} onClick={close}><X /></Button>
    </div>
  )
}
