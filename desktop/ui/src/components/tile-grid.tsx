import { useRef, useState } from "react"
import { GripVertical } from "lucide-react"
import { Button } from "@/components/ui/button"
import { DRAG } from "@/components/sidebar"
import { cn } from "@/lib/utils"
import { t } from "@/lib/i18n"

export type Split = { col: number; row: number }  // % of the width the left column takes, of the height the top row takes
const clamp = (n: number) => Math.round(Math.min(80, Math.max(20, n)))

/** Cells side by side (2) or in a grid (4). The lines between them resize the cells (drag, or arrow keys);
 *  a cell's handle (given to `render`) moves its tile: drag it onto another cell, or use the arrow keys.
 *  A row dragged from the list drops onto a cell (`onDrop` gets the cell and the row's key). */
export function TileGrid({ ids, split, onSplit, onSwap, onDrop, render }: {
  ids: (string | undefined)[]; split: Split; onSplit: (s: Split) => void; onSwap: (a: number, b: number) => void
  onDrop?: (cell: number, key: string) => void
  render: (id: string | undefined, i: number, handle: React.ReactNode) => React.ReactNode
}) {
  const box = useRef<HTMLDivElement>(null)
  const [over, setOver] = useState<number | null>(null), [dropAt, setDropAt] = useState<number | null>(null)
  const drag = useRef(false)  // a handle or a line is held
  const grab = (e: React.PointerEvent<HTMLElement>) => { drag.current = true; try { e.currentTarget.setPointerCapture(e.pointerId) } catch { /* no live pointer */ } }
  const four = ids.length === 4
  const cellAt = (x: number, y: number) => {
    const el = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-cell]")
    return el && box.current?.contains(el) ? Number(el.dataset.cell) : null
  }
  const move = (i: number, j: number | null) => {
    if (j === null || j === i || j < 0 || j >= ids.length || !ids[j]) return
    onSwap(i, j)
    const id = ids[i]  // keep the keyboard on the handle that moved
    requestAnimationFrame(() => box.current?.querySelector<HTMLElement>(`[data-cell-id="${id}"] .tile-move`)?.focus())
  }
  const handle = (i: number) => (
    <Button size="icon-sm" variant="ghost" className="tile-move cursor-grab touch-none text-muted-foreground active:cursor-grabbing"
      aria-label={t("Move this tile: drag it onto another tile, or use the arrow keys")} title={t("Drag onto another tile to swap")}
      onPointerDown={grab}
      onPointerMove={(e) => { if (drag.current) setOver(cellAt(e.clientX, e.clientY)) }}
      onPointerUp={(e) => { if (drag.current) { drag.current = false; setOver(null); move(i, cellAt(e.clientX, e.clientY)) } }}
      onPointerCancel={() => { drag.current = false; setOver(null) }}
      onKeyDown={(e) => {
        const d = { ArrowLeft: i % 2 ? -1 : 0, ArrowRight: i % 2 ? 0 : 1, ArrowUp: four && i > 1 ? -2 : 0, ArrowDown: four && i < 2 ? 2 : 0 }[e.key]
        if (d === undefined) return
        e.preventDefault(); if (d) move(i, i + d)
      }}><GripVertical /></Button>
  )
  const line = (dir: "col" | "row") => {
    const col = dir === "col"
    return (
      <div role="separator" aria-orientation={col ? "vertical" : "horizontal"} aria-label={col ? t("Resize the columns") : t("Resize the rows")} tabIndex={0}
        aria-valuenow={split[dir]} aria-valuemin={20} aria-valuemax={80} data-split={dir}
        style={col ? { left: split.col + "%" } : { top: split.row + "%" }}
        className={cn("absolute z-10 touch-none outline-none hover:bg-ring focus-visible:bg-ring",
          col ? "inset-y-0 w-1.5 -translate-x-1/2 cursor-col-resize" : "inset-x-0 h-1.5 -translate-y-1/2 cursor-row-resize")}
        onPointerDown={grab} onPointerUp={() => { drag.current = false }} onPointerCancel={() => { drag.current = false }}
        onPointerMove={(e) => {
          if (!drag.current) return
          const r = box.current!.getBoundingClientRect()
          onSplit({ ...split, [dir]: clamp(col ? ((e.clientX - r.left) / r.width) * 100 : ((e.clientY - r.top) / r.height) * 100) })
        }}
        onKeyDown={(e) => {
          const d = ((col ? { ArrowLeft: -2, ArrowRight: 2 } : { ArrowUp: -2, ArrowDown: 2 }) as Record<string, number>)[e.key]
          if (d) { e.preventDefault(); onSplit({ ...split, [dir]: clamp(split[dir] + d) }) }
        }} />
    )
  }
  return (
    <div ref={box} className="relative grid h-full gap-px bg-border"
      style={{ gridTemplateColumns: `${split.col}fr ${100 - split.col}fr`, gridTemplateRows: four ? `${split.row}fr ${100 - split.row}fr` : "1fr" }}>
      {ids.map((id, i) => (
        <div key={id || "empty-" + i} data-cell={i} data-cell-id={id} className={cn("min-h-0 min-w-0", ((over === i && id) || dropAt === i) && "ring-2 ring-inset ring-brand")}
          onDragOver={(e) => { if (onDrop && e.dataTransfer.types.includes(DRAG)) { e.preventDefault(); e.dataTransfer.dropEffect = "move"; setDropAt(i) } }}
          onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node)) setDropAt(null) }}
          onDrop={(e) => { const key = e.dataTransfer.getData(DRAG); setDropAt(null); if (key && onDrop) { e.preventDefault(); onDrop(i, key) } }}>
          {render(id, i, id ? handle(i) : null)}
        </div>
      ))}
      {line("col")}
      {four && line("row")}
    </div>
  )
}
