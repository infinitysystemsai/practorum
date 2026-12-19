// Keyboard navigation (⌘;): a letter jumps to an area of the window (badges show which), J and K move
// through its items, H and L to the area before or after, Enter opens the item and leaves, Esc leaves.
// It owns those keys while on (capture, before any other listener) and ends as soon as a text field
// gets the focus or the mouse is used, so it is never on while typing.
import { useEffect, useState } from "react"
import { t, tn } from "@/lib/i18n"
import { inField } from "@/lib/shortcuts"

const TABBABLE = 'a[href], button:not([disabled]), input:not([disabled]), textarea:not([disabled]), [role="switch"], [role="tab"], [tabindex]:not([tabindex="-1"])'
type Area = { key: string; name: string; root: string; items: string }
const AREAS: Area[] = [
  { key: "r", name: "Rail", root: "nav:has(.mtab)", items: ".mtab" },
  { key: "s", name: "List", root: "#list-panel", items: "#runlist .run, #chatlist .run" },
  { key: "m", name: "Main view", root: "#main-view", items: ".inbox-item, .session-row, .pr-row" },
  { key: "p", name: "Panel", root: "#side-panel:not([hidden])", items: "" },
]
const visible = (el: Element) => (el as HTMLElement).offsetParent !== null || getComputedStyle(el).position === "fixed"
const present = () => AREAS.filter((a) => { const el = document.querySelector(a.root); return el && visible(el) })
function itemsOf(a: Area): HTMLElement[] {
  const root = document.querySelector(a.root)
  if (!root) return []
  const own = a.items ? [...root.querySelectorAll<HTMLElement>(a.items)] : []
  const list = own.length ? own : [...root.querySelectorAll<HTMLElement>(TABBABLE)].filter((el) => !(a.key === "m" && el.closest("#side-panel")))
  return list.filter(visible)
}

export function NavMode({ on, setOn }: { on: boolean; setOn: (v: boolean) => void }) {
  const [area, setArea] = useState<string | null>(null), [said, setSaid] = useState(""), [, redraw] = useState(0)

  useEffect(() => {
    const html = document.documentElement
    if (!on) { if (html.hasAttribute("data-nav")) setSaid(t("Keyboard navigation off")); html.removeAttribute("data-nav"); setArea(null); return }
    html.setAttribute("data-nav", "")
    const areas = present()
    setSaid(t("Keyboard navigation on. {areas}. J and K move, H and L change area, Enter opens, Escape leaves.", { areas: areas.map((a) => `${a.key.toUpperCase()} ${t(a.name)}`).join(", ") }))
    let cur: string | null = null
    const enter = (a: Area) => {
      const items = itemsOf(a)
      const pick = (items.find((el) => el.matches('.sel, [aria-current="true"], [aria-current="page"], [aria-pressed="true"]'))) || items[0]
      cur = a.key; setArea(a.key)
      if (pick) pick.focus()
      setSaid(tn(items.length, "{name}, {n} item", "{name}, {n} items", { name: t(a.name) }))
    }
    const move = (step: number) => {
      const a = AREAS.find((x) => x.key === cur); if (!a) return
      const items = itemsOf(a), at = items.indexOf(document.activeElement as HTMLElement)
      items[Math.max(0, Math.min(items.length - 1, at < 0 ? 0 : at + step))]?.focus()
    }
    const key = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return   // ⌘; again and other shortcuts pass
      if (inField(e.target)) { setOn(false); return }
      if (e.key === "Tab") return   // Tab moves the focus as always
      const k = e.key.toLowerCase(), list = present()
      e.preventDefault(); e.stopImmediatePropagation()
      if (k === "escape") { setOn(false); return }
      const a = list.find((x) => x.key === k)
      if (a) { enter(a); return }
      if (k === "j" || e.key === "ArrowDown") move(1)
      else if (k === "k" || e.key === "ArrowUp") move(-1)
      else if (k === "h" || k === "l") {
        const i = list.findIndex((x) => x.key === cur), next = list[(i < 0 ? 0 : i + (k === "l" ? 1 : -1) + list.length) % list.length]
        if (next) enter(next)
      } else if (e.key === "Enter") {
        const el = document.activeElement as HTMLElement | null
        setOn(false)
        if (el && el !== document.body) el.click()
      }
    }
    const leave = () => setOn(false)
    const focusIn = (e: FocusEvent) => { if (inField(e.target)) setOn(false) }
    const relayout = () => redraw((n) => n + 1)
    addEventListener("keydown", key, true); addEventListener("pointerdown", leave, true); addEventListener("focusin", focusIn, true); addEventListener("resize", relayout)
    if (inField(document.activeElement)) (document.activeElement as HTMLElement).blur()
    return () => { removeEventListener("keydown", key, true); removeEventListener("pointerdown", leave, true); removeEventListener("focusin", focusIn, true); removeEventListener("resize", relayout) }
  }, [on, setOn])

  return (
    <>
      <div id="nav-status" className="sr-only" role="status" aria-live="polite">{said}</div>
      {on && (
        <div id="nav-hints" aria-hidden="true" className="pointer-events-none fixed inset-0 z-50">
          {present().map((a) => {
            const r = document.querySelector(a.root)!.getBoundingClientRect()
            return (
              <div key={a.key} className="nav-area absolute rounded-md" data-area={a.key}
                style={{ left: r.left + 2, top: r.top + 2, width: r.width - 4, height: r.height - 4,
                  boxShadow: area === a.key ? "inset 0 0 0 2px var(--ring)" : "inset 0 0 0 1px color-mix(in oklab, var(--ring) 45%, transparent)" }}>
                <span className="nav-hint absolute top-1.5 left-1.5 flex size-6 items-center justify-center rounded-md bg-foreground font-mono text-xs font-semibold text-background uppercase shadow">
                  {a.key}
                </span>
              </div>
            )
          })}
        </div>
      )}
    </>
  )
}
