import { useEffect, useLayoutEffect, useRef, type RefObject } from "react"

/**
 * A growing log box: follow the tail only while the reader is at it, and keep the reader's place
 * while the box is hidden (a hidden box loses its scroll position).
 */
export function useStickyScroll(ref: RefObject<HTMLElement | null>, size: number, visible: boolean) {
  const stick = useRef(true), pos = useRef(0)
  useEffect(() => {
    const box = ref.current; if (!box) return
    const onScroll = () => {
      if (!box.clientHeight) return  // hidden: this is the browser resetting it, not the reader
      // only a move up lets go of the tail: the browser reports a scroll late, and text that grew since then is no reader
      stick.current = box.scrollHeight - box.scrollTop - box.clientHeight < 8 || (stick.current && box.scrollTop >= pos.current)
      pos.current = box.scrollTop
    }
    box.addEventListener("scroll", onScroll)
    return () => box.removeEventListener("scroll", onScroll)
  }, [ref])
  useLayoutEffect(() => {
    const box = ref.current; if (!box || !visible || !box.clientHeight) return
    box.scrollTop = stick.current ? box.scrollHeight : pos.current
    pos.current = box.scrollTop
  }, [ref, size, visible])
  // the box or any of its rows changes size after it is drawn (a bar above it, Markdown or code that loads late, also in
  // an earlier row): still at the tail, stay there
  useEffect(() => {
    const box = ref.current; if (!box || !visible || typeof ResizeObserver === "undefined") return
    const ro = new ResizeObserver(() => { if (stick.current && box.clientHeight) { box.scrollTop = box.scrollHeight; pos.current = box.scrollTop } })
    ro.observe(box); for (const row of box.children) ro.observe(row, { box: "border-box" })
    return () => ro.disconnect()
  }, [ref, size, visible])
}
