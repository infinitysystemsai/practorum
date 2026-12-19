import { useEffect, useState } from "react"

/** Text as a Markdown quote: every line starts with "> ". */
export const quoteLines = (text: string) => text.split("\n").map((l) => "> " + l).join("\n")

/** The text selected inside one element matching `selector` (and inside `root`, when given), with where to show a
 *  toolbar for it; null for no selection, or one that spans two such elements (unless `across`). Scrolling hides it. */
export function useSelectionQuote(on: boolean, selector: string, root?: React.RefObject<HTMLElement | null>, across = false) {
  const [quote, setQuote] = useState<{ text: string; x: number; y: number } | null>(null)
  useEffect(() => {
    if (!on) return setQuote(null)
    const holder = (n: Node | null) => {
      const el = (n && (n instanceof Element ? n : n.parentElement)?.closest(selector)) || null
      return el && (!root?.current || root.current.contains(el)) ? el : null
    }
    const onSelect = () => {
      const s = document.getSelection(), text = s ? s.toString().trim() : ""
      const a = s && holder(s.anchorNode)
      const b = s && holder(s.focusNode)
      if (!s || s.isCollapsed || !text || !a || !b || (!across && a !== b)) return setQuote(null)   // across: any two such elements
      const r = s.getRangeAt(0).getBoundingClientRect()
      setQuote({ text, x: r.left, y: r.bottom })
    }
    const hide = () => setQuote(null)
    document.addEventListener("selectionchange", onSelect); window.addEventListener("scroll", hide, true)
    return () => { document.removeEventListener("selectionchange", onSelect); window.removeEventListener("scroll", hide, true) }
  }, [on, selector, root, across])
  return quote
}
