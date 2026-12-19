import { useEffect, useRef, useState } from "react"
import { ChevronDown, ChevronUp, X } from "lucide-react"
import { Button } from "@/components/ui/button"
import { t } from "@/lib/i18n"

/** Rows a windowed list does not render: their text, which rows are on screen ([first, last) carry data-row), and how
 *  to bring one on screen. */
export type FindRows = { texts: string[]; first: number; last: number; reveal: (row: number) => void }
type Hit = { row: number | null; n: number; range?: Range }

const count = (text: string, needle: string) => {
  let n = 0
  for (let i = text.indexOf(needle); i >= 0; i = text.indexOf(needle, i + needle.length)) n++
  return n
}

/** ⌘F in a chat: every match under `root` highlighted (CSS highlights: the text itself is never changed),
 *  Enter / ⇧Enter or the arrows move between them. Found again on every render, so new messages count too.
 *  With `rows`, matches in rows outside the window count too; stepping to one brings its row on screen. */
/** ⌘F while focus is inside a pane (Files, Artifacts, the spec): the pane's own find bar instead of the chat's.
 *  Spread `keys` on the pane's root. */
export function usePaneFind() {
  const [open, setOpen] = useState(false)
  const keys = { onKeyDown: (e: React.KeyboardEvent) => {
    if (e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "f") { e.preventDefault(); e.stopPropagation(); setOpen(true) }
  } }
  return { open, close: () => setOpen(false), keys }
}

export function FindBar({ root, onClose, rows, label, className = "mt-2" }: { root: React.RefObject<HTMLElement | null>; onClose: () => void; rows?: FindRows; label?: string; className?: string }) {
  const [q, setQ] = useState(""), [at, setAt] = useState(0)
  const shown = useRef(""), want = useRef<{ row: number; n: number } | null>(null)
  // rows that, once on screen, showed none of their matches (the text is in a folded group or thought): not counted
  // again, or stepping would bring them on screen and leave them forever
  const hidden = useRef(new Set<number>()), [, rerender] = useState(0)
  const hl = typeof CSS !== "undefined" && "highlights" in CSS ? CSS.highlights : null
  const needle = q.toLowerCase()
  // every match, found in the DOM as it is now (and in rows outside the window); run again after each commit, since a
  // range found while rendering can point into rows the window is about to replace
  const scan = (): Hit[] => {
    const el = root.current, hits: Hit[] = []
    const offscreen = (from: number, to: number) => {
      for (let row = from; rows && row < to; row++) {
        if (hidden.current.has(row)) continue
        for (let n = 0, k = count(rows.texts[row].toLowerCase(), needle); n < k; n++) hits.push({ row, n })
      }
    }
    if (!needle) return hits
    if (rows) offscreen(0, rows.first)
    if (el) {
      const per = new Map<number | null, number>()
      const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
      for (let node = walk.nextNode(); node; node = walk.nextNode()) {
        if (!node.parentElement?.getClientRects().length) continue   // hidden: another view, a closed <details>
        const text = (node.textContent || "").toLowerCase()
        const holder = node.parentElement?.closest<HTMLElement>("[data-row]"), row = holder ? Number(holder.dataset.row) : null
        for (let i = text.indexOf(needle); i >= 0; i = text.indexOf(needle, i + needle.length)) {
          const r = document.createRange(); r.setStart(node, i); r.setEnd(node, i + needle.length)
          const n = per.get(row) || 0; per.set(row, n + 1)
          hits.push({ row, n, range: r })
        }
      }
    }
    if (rows) offscreen(rows.last, rows.texts.length)
    return hits
  }
  // a match brought on screen becomes the n-th one found in its row (the last one when the row shows fewer)
  const picked = (hits: Hit[]) => {
    const w = want.current
    if (!w) return -1
    const inRow = hits.map((h, i) => [h, i] as const).filter(([h]) => h.row === w.row && h.range)
    return inRow.length ? (inRow.find(([h]) => h.n === w.n) || inRow[inRow.length - 1])[1] : -1
  }
  const counted = scan(), pick0 = picked(counted)
  const total = counted.length, cur = pick0 >= 0 ? pick0 : total ? Math.min(at, total - 1) : -1
  useEffect(() => {
    const hits = scan(), pick = picked(hits), w0 = want.current
    if (w0 && pick < 0 && rows && w0.row >= rows.first && w0.row < rows.last) {   // on screen, yet none of its matches shows
      hidden.current.add(w0.row); want.current = null; rerender((n) => n + 1); return
    }
    const c = pick >= 0 ? pick : hits.length ? Math.min(at, hits.length - 1) : -1
    if (pick >= 0) { want.current = null; if (pick !== at) setAt(pick) }
    const hit = hits[c], w = want.current
    if (hit && !hit.range && rows && hit.row !== null && !(w && w.row === hit.row && w.n === hit.n)) {
      want.current = { row: hit.row, n: hit.n }   // outside the window: bring its row on screen (once), then find it there
      rows.reveal(hit.row)
    }
    hl?.set("find", new Highlight(...hits.flatMap((h) => (h.range ? [h.range] : []))))
    const r = hit?.range
    hl?.set("find-current", r ? new Highlight(r) : new Highlight())
    if (r && shown.current !== q + ":" + c) r.startContainer.parentElement?.scrollIntoView({ block: "center" })  // only when the match changes
    if (r) shown.current = q + ":" + c
  })
  useEffect(() => () => { hl?.delete("find"); hl?.delete("find-current") }, [hl])
  // content that changes without a render here (a pane's own preview loading): search again, at most every 150 ms
  useEffect(() => {
    const el = root.current
    if (!el || !needle) return
    let timer = 0
    const mo = new MutationObserver(() => { clearTimeout(timer); timer = window.setTimeout(() => rerender((n) => n + 1), 150) })
    mo.observe(el, { childList: true, subtree: true, characterData: true })
    return () => { mo.disconnect(); clearTimeout(timer) }
  }, [root, needle])
  const step = (by: number) => total && setAt((cur + by + total) % total)
  return (
    <div id="find-bar" role="search" className={`${className} flex shrink-0 items-center gap-1 rounded-md border bg-card px-2 py-1`}>
      <input autoFocus aria-label={label || t("Find in the chat")} placeholder={label || t("Find in the chat")} value={q} spellCheck={false}
        className="h-7 min-w-0 flex-1 bg-transparent text-sm outline-none"
        onChange={(e) => { setQ(e.target.value); setAt(0); want.current = null; hidden.current.clear() }}
        onKeyDown={(e) => {
          if (e.key === "Enter") { e.preventDefault(); step(e.shiftKey ? -1 : 1) }
          else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); onClose() }
        }} />
      <span className="text-xs text-muted-foreground tabular-nums" aria-live="polite" id="find-count">{q ? (total ? t("{n} of {total}", { n: cur + 1, total }) : t("No matches")) : ""}</span>
      <Button size="icon-xs" variant="ghost" aria-label={t("Previous match")} disabled={!total} onClick={() => step(-1)}><ChevronUp /></Button>
      <Button size="icon-xs" variant="ghost" aria-label={t("Next match")} disabled={!total} onClick={() => step(1)}><ChevronDown /></Button>
      <Button size="icon-xs" variant="ghost" aria-label={t("Close find")} onClick={onClose}><X /></Button>
    </div>
  )
}
