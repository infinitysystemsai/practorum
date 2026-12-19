/** Smart keys of the message box, as plain edits of its text: list items and code blocks. */
export type Edit = { from: number; to: number; insert: string; caret: number }

const LIST = /^(\s*)([-*+]|(\d+)([.)]))(\s+)(\[[ xX]\]\s+)?(.*)$/

/** The edit a key makes at `at` in `value`, or null when the key keeps its usual meaning.
 *  "Enter" is the new-line key (Shift+Enter in the box): it continues a list, keeps a code block's indent, and on an
 *  empty item ends the list. Tab and ShiftTab indent a list line or a line in a code block by two spaces. */
export function smartKey(value: string, at: number, key: "Enter" | "Tab" | "ShiftTab"): Edit | null {
  const start = value.lastIndexOf("\n", at - 1) + 1
  const end = value.indexOf("\n", at) < 0 ? value.length : value.indexOf("\n", at)
  const line = value.slice(start, end)
  const fence = (value.slice(0, start).match(/^\s*```/gm) || []).length % 2 === 1
  const item = LIST.exec(line)
  if (key === "Enter") {
    if (fence) { const ins = "\n" + (/^\s*/.exec(line)?.[0] || ""); return { from: at, to: at, insert: ins, caret: at + ins.length } }
    if (!item) return null
    const [, indent, bullet, n, delim, , check, rest] = item
    if (!rest.trim()) return { from: start, to: end, insert: "", caret: start }
    const ins = "\n" + indent + (n ? `${+n + 1}${delim}` : bullet) + " " + (check ? "[ ] " : "")
    return { from: at, to: at, insert: ins, caret: at + ins.length }
  }
  if (!fence && !item) return null
  if (key === "Tab") return { from: start, to: start, insert: "  ", caret: at + 2 }
  const cut = /^ {0,2}/.exec(line)?.[0].length || 0   // ShiftTab: nothing to take off is still handled, so it never toggles spec here
  return { from: start, to: start + cut, insert: "", caret: Math.max(start, at - cut) }
}

/** What a key does in vi's normal mode: an edit, a caret move, a switch to insert mode, or a half-typed command. */
export type VimResult = { edit?: Edit; caret?: number; mode?: "normal" | "insert"; pending?: string }

/** A key in the message box's vi normal mode, or null when the key keeps its usual meaning (Enter still sends). */
export function vimKey(value: string, at: number, key: string, pending: string): VimResult | null {
  if (key.length !== 1) return null
  const start = value.lastIndexOf("\n", at - 1) + 1
  const end = value.indexOf("\n", at) < 0 ? value.length : value.indexOf("\n", at)
  const col = at - start
  if (pending === "d") {
    if (key !== "d") return {}
    const from = end < value.length ? start : Math.max(0, start - 1)   // the last line takes the newline before it
    const to = end < value.length ? end + 1 : end
    return { edit: { from, to, insert: "", caret: from } }
  }
  switch (key) {
    case "h": return { caret: Math.max(start, at - 1) }
    case "l": return { caret: Math.min(end, at + 1) }
    case "0": return { caret: start }
    case "$": return { caret: end }
    case "j": {
      if (end >= value.length) return { caret: at }
      const next = end + 1, nextEnd = value.indexOf("\n", next) < 0 ? value.length : value.indexOf("\n", next)
      return { caret: Math.min(next + col, nextEnd) }
    }
    case "k": {
      if (start === 0) return { caret: at }
      const prev = value.lastIndexOf("\n", start - 2) + 1
      return { caret: Math.min(prev + col, start - 1) }
    }
    case "w": { const m = /\s\S/g; m.lastIndex = at; const r = m.exec(value); return { caret: r ? r.index + 1 : value.length } }
    case "b": { let i = at - 1; while (i > 0 && /\s/.test(value[i])) i--; while (i > 0 && !/\s/.test(value[i - 1])) i--; return { caret: Math.max(0, i) } }
    case "x": return at < end ? { edit: { from: at, to: at + 1, insert: "", caret: at } } : {}
    case "d": return { pending: "d" }
    case "i": return { mode: "insert" }
    case "a": return { caret: Math.min(end, at + 1), mode: "insert" }
    case "I": return { caret: start, mode: "insert" }
    case "A": return { caret: end, mode: "insert" }
    case "o": return { edit: { from: end, to: end, insert: "\n", caret: end + 1 }, mode: "insert" }
    default: return {}
  }
}
