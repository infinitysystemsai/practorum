import { useLayoutEffect, useRef } from "react"

/** The sliding mark of a segmented control: put it inside the group (made `relative isolate`); it sits under whichever
 *  button is pressed or selected and slides when that changes. The buttons draw no fill of their own when active. */
export function SegPill({ className = "rounded-sm bg-muted" }: { className?: string }) {
  const ref = useRef<HTMLSpanElement>(null)
  useLayoutEffect(() => {
    const pill = ref.current, box = pill?.parentElement
    if (!pill || !box) return
    const place = () => {
      const on = box.querySelector<HTMLElement>(':scope > [aria-pressed="true"], :scope > [aria-selected="true"], :scope > [aria-checked="true"]')
      pill.style.opacity = on ? "1" : "0"
      if (on) Object.assign(pill.style, { left: on.offsetLeft + "px", top: on.offsetTop + "px", width: on.offsetWidth + "px", height: on.offsetHeight + "px" })
    }
    place()
    const frame = requestAnimationFrame(() => { pill.dataset.ready = "" })   // its first place shows without sliding in from the corner
    const mo = new MutationObserver(place), ro = new ResizeObserver(place)
    mo.observe(box, { subtree: true, childList: true, attributes: true, attributeFilter: ["aria-pressed", "aria-selected", "aria-checked"] })
    ro.observe(box)
    return () => { cancelAnimationFrame(frame); mo.disconnect(); ro.disconnect() }
  }, [])
  return <span ref={ref} aria-hidden className={"seg-pill pointer-events-none absolute -z-10 data-ready:transition-[left,top,width,height] data-ready:duration-200 data-ready:ease-out " + className} />
}
