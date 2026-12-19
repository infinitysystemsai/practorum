// Finds text that spills out of its container. Loaded into a page (the UI checks and the demo check), it defines
// window.__overflow(root?) → [{ text, kind, by }]. Two cases count:
//   "outside": text drawn past the edge of the nearest ancestor that has a border or a background, with nothing on the
//             way clipping or scrolling it (so a truncated or scrolled line is fine);
//   "wider": an element whose own text runs past its right edge, overflow left visible (a fixed column).
window.__overflow = (root = document.body) => {
  const out = [], range = document.createRange()
  const drawsBox = (s) => ["Top", "Right", "Bottom", "Left"].some((d) => parseFloat(s["border" + d + "Width"]) > 0 && s["border" + d + "Style"] !== "none")
    || (s.backgroundColor !== "rgba(0, 0, 0, 0)" && s.backgroundColor !== "transparent")
  const clips = (s) => s.overflowX !== "visible"
  const seen = new Set()
  for (const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT); walker.nextNode();) {
    const node = walker.currentNode, text = node.nodeValue.trim(), el = node.parentElement
    if (!text || !el || !el.checkVisibility({ checkVisibilityCSS: true })) continue
    range.selectNodeContents(node)
    const r = range.getBoundingClientRect()
    if (!r.width) continue
    for (let a = el; a && a !== document.documentElement; a = a.parentElement) {
      const s = getComputedStyle(a)
      if (clips(s) || s.clipPath !== "none" || (s.clip && s.clip !== "auto")) break   // cut or scrolled on purpose (a screen-reader-only label too)
      if (a === el && el.clientWidth > 2 && !seen.has(el) && r.right > el.getBoundingClientRect().right + 1) { seen.add(el); out.push({ text: text.slice(0, 60), kind: "wider", by: Math.round(r.right - el.getBoundingClientRect().right), el: `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 80)} in ${el.parentElement?.tagName.toLowerCase()}.${String(el.parentElement?.className).slice(0, 60)}` }) }
      if (a !== document.body && drawsBox(s)) {
        const b = a.getBoundingClientRect(), by = Math.max(r.right - b.right, b.left - r.left)
        if (by > 1) out.push({ text: text.slice(0, 60), kind: "outside", by: Math.round(by), el: `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 60)} in ${a.tagName.toLowerCase()}.${String(a.className).slice(0, 60)}` })
        break
      }
    }
  }
  return out
}
