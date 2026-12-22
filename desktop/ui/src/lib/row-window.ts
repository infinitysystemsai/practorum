import { useLayoutEffect, useRef, useState, type RefObject } from "react"

const OVERSCAN = 10   // rows drawn past each edge of the view

/** The nearest box that scrolls `el` up and down: `el` itself for a log box. */
export function scrollerOf(el: HTMLElement): HTMLElement {
  for (let e: HTMLElement | null = el; e; e = e.parentElement) if (/auto|scroll/.test(getComputedStyle(e).overflowY)) return e
  return document.scrollingElement as HTMLElement
}

/** First row whose bottom is below `y` (offsets: each row's top, then the end). */
function rowAt(off: Float64Array, y: number) {
  let lo = 0, hi = off.length - 1
  while (lo < hi) { const m = (lo + hi) >> 1; if (off[m + 1] > y) hi = m; else lo = m + 1 }
  return lo
}

/**
 * A long list drawn only where it can be seen: rows [from, to), with `top` and `bottom` px of room for the rest, from
 * each row's measured height (`est` until it has been drawn). Each drawn row carries `data-wi={index}`. The view is
 * the list's nearest scrolling box (the list itself for the run log). `follow`: the list starts at its end and stays
 * there while the reader is at it (as useStickyScroll does). `all`: every row (find on the page reads the DOM).
 * While text is selected in the list the window only grows, so the selection keeps its rows. A hidden list (kept
 * mounted in another tab) keeps the rows it last drew. Drawn rows must sit at their offsets: no box edge, gap or
 * other element may come before a row in the list unless it is inside a row (`top` goes in the list's padding).
 */
export function useRowWindow(list: RefObject<HTMLElement | null>, count: number, est: number, { follow = false, all = false } = {}) {
  const heights = useRef<number[]>([]), [, redraw] = useState(0)
  const view = useRef({ y: 0, h: 0, end: follow, selecting: false }), drawn = useRef({ from: 0, to: 0 })
  const box = useRef<HTMLElement | null>(null), seen = useRef(new WeakMap<Element, string>())
  const ro = useRef<ResizeObserver | null>(null), settle = useRef(0)
  const off = new Float64Array(count + 1)
  for (let i = 0; i < count; i++) off[i + 1] = off[i] + (heights.current[i] ?? est)
  const span = (): [number, number] => {
    const v = view.current, last = drawn.current
    if (all) return [0, count]
    if (!v.h) return [Math.min(last.from, count), Math.min(last.to, count)]
    const y = v.end ? Math.max(0, off[count] - v.h) : v.y
    let a = Math.max(0, rowAt(off, y) - OVERSCAN), b = Math.min(count, rowAt(off, y + v.h) + 1 + OVERSCAN)
    // selecting, or redrawn over and over without a pause (rows that move the view as they draw): only grow
    if (v.selecting || settle.current > 4) { a = Math.min(a, last.from); b = Math.max(b, Math.min(last.to, count)) }
    return [a, b]
  }
  const [from, to] = span()
  drawn.current = { from, to }
  // where the view is, from the scrolling box (only the reader's scroll moves `end`); true: it draws other rows now
  const look = (scrolled = false) => {
    const el = list.current, sc = box.current
    if (!el || !sc || !sc.clientHeight) return false
    const sel = document.getSelection()
    view.current = {
      y: sc === el ? sc.scrollTop : sc.getBoundingClientRect().top - el.getBoundingClientRect().top, h: sc.clientHeight,
      end: scrolled ? follow && sc.scrollHeight - sc.scrollTop - sc.clientHeight < 8 : view.current.end,
      selecting: !!sel && !sel.isCollapsed && !!sel.anchorNode && el.contains(sel.anchorNode),
    }
    const [a, b] = span()
    return a !== drawn.current.from || b !== drawn.current.to
  }
  const latest = useRef(look)
  latest.current = look   // the listeners below use this render's rows and heights
  useLayoutEffect(() => {
    const el = list.current; if (!el) return
    const sc = box.current = scrollerOf(el)
    sc.style.overflowAnchor = "none"   // the browser moving scrollTop when rows are swapped would move the window back
    const onScroll = () => { if (latest.current(true)) redraw((n) => n + 1) }
    const onSelect = () => { if (latest.current()) redraw((n) => n + 1) }   // a selection by mouse scrolls nothing
    sc.addEventListener("scroll", onScroll)
    document.addEventListener("selectionchange", onSelect)
    // the box shows or changes size, or a drawn row does (a block opened, a wrap): draw again
    const obs = ro.current = typeof ResizeObserver === "undefined" ? null : new ResizeObserver((es) => {
      let changed = false
      for (const e of es) { const k = e.contentRect.width + "x" + e.contentRect.height, was = seen.current.get(e.target); seen.current.set(e.target, k); if (was !== undefined && was !== k) changed = true }
      if (changed) { latest.current(); redraw((n) => n + 1) }
    })
    return () => { sc.removeEventListener("scroll", onScroll); document.removeEventListener("selectionchange", onSelect); obs?.disconnect(); ro.current = null }
  }, [list])   // eslint-disable-line react-hooks/exhaustive-deps
  // after each draw: the drawn rows' heights (to the next row, so the gaps count), the view kept on the rows it showed
  useLayoutEffect(() => {
    const el = list.current, sc = box.current; if (!el || !sc) return
    if (!view.current.h && look()) { redraw((n) => n + 1); return }   // first shown
    const rows = [...el.querySelectorAll<HTMLElement>("[data-wi]")], top = sc.getBoundingClientRect().top
    let changed = false, shift = 0
    rows.forEach((r, k) => {
      const i = Number(r.dataset.wi), at = r.getBoundingClientRect(), next = rows[k + 1]
      if (!next && i < count - 1) return   // the last row drawn is measured once a row is drawn after it (the gap counts)
      const h = next ? next.getBoundingClientRect().top - at.top : at.height, was = heights.current[i] ?? est
      if (h > 0 && Math.abs(h - was) > 0.5) { heights.current[i] = h; changed = true; if (at.bottom <= top) shift += h - was }
    })
    if (shift && !view.current.end) sc.scrollTop += shift   // rows above the view grew or shrank: what it shows stays put
    if (follow && view.current.end && sc.clientHeight) sc.scrollTop = sc.scrollHeight
    const obs = ro.current
    if (obs) { obs.disconnect(); obs.observe(sc); rows.forEach((r) => obs.observe(r)) }
    if (changed || look()) {
      if (!settle.current++) setTimeout(() => { settle.current = 0 })
      redraw((n) => n + 1)
    }
  })
  return { from, to, top: off[from], bottom: off[count] - off[to] }
}
