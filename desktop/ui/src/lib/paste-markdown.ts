// Rich text pasted into the chat box (from a page, a doc, a mail) as the Markdown the message is sent as.

const STRUCTURE = /<(a|b|strong|i|em|h[1-6]|ul|ol|li|pre|code|blockquote|table|del|s)\b/i
const SAFE_URL = /^(https?:|mailto:)/i

/** The Markdown for pasted HTML, or null when it has no structure worth keeping (the plain text pastes as it is). */
export function pasteMarkdown(html: string): string | null {
  if (!html || !STRUCTURE.test(html)) return null
  const doc = new DOMParser().parseFromString(html, "text/html")
  const md = block(doc.body).replace(/\n{3,}/g, "\n\n").trim()
  return md || null
}

const inline = (n: Node): string => [...n.childNodes].map(span).join("")
const wrap = (mark: string, s: string) => (s.trim() ? mark + s.trim() + mark : s)

function span(n: Node): string {
  if (n.nodeType === Node.TEXT_NODE) return (n.textContent || "").replace(/\s+/g, " ")
  if (!(n instanceof HTMLElement)) return ""
  const tag = n.tagName.toLowerCase()
  if (tag === "script" || tag === "style" || tag === "template") return ""
  if (tag === "br") return "\n"
  // Google Docs wraps the whole paste in <b style="font-weight:normal">: a bold tag that is not bold, or holds blocks, is plain
  if (tag === "b" || tag === "strong") return /^(normal|400)$/.test(n.style.fontWeight) || [...n.children].some((c) => BLOCKS.has(c.tagName.toLowerCase())) ? inline(n) : wrap("**", inline(n))
  if (tag === "i" || tag === "em") return wrap("*", inline(n))
  if (tag === "del" || tag === "s") return wrap("~~", inline(n))
  if (tag === "code") return "`" + (n.textContent || "") + "`"
  if (tag === "a") {
    const href = n.getAttribute("href") || "", text = inline(n).trim()
    return SAFE_URL.test(href) && text ? `[${text}](${href})` : text   // a script link keeps only its words
  }
  if (tag === "img") {
    const src = n.getAttribute("src") || ""
    return SAFE_URL.test(src) ? `![${n.getAttribute("alt") || ""}](${src})` : ""
  }
  return BLOCKS.has(tag) ? "\n" + block(n) + "\n" : inline(n)
}

const BLOCKS = new Set(["p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "pre", "blockquote", "table", "hr", "section", "article"])

function list(n: HTMLElement): string {
  const ordered = n.tagName.toLowerCase() === "ol"
  return [...n.children].filter((c) => c.tagName.toLowerCase() === "li").map((li, i) => {
    const own = [...li.childNodes].filter((c) => !(c instanceof HTMLElement && ["ul", "ol"].includes(c.tagName.toLowerCase())))
    const text = own.map(span).join("").replace(/\s*\n\s*/g, " ").trim()
    const subs = [...li.children].filter((c) => ["ul", "ol"].includes(c.tagName.toLowerCase())).map((c) => list(c as HTMLElement)).join("\n")
    const mark = ordered ? `${i + 1}. ` : "- "   // sub-items indent by the marker's width, so CommonMark nests them
    return mark + text + (subs ? "\n" + subs.replace(/^/gm, " ".repeat(mark.length)) : "")
  }).join("\n")
}

function table(n: HTMLElement): string {
  const rows = [...n.querySelectorAll("tr")].map((r) => [...r.children].map((c) => inline(c).trim().replace(/\s*\n\s*/g, " ").replace(/\|/g, "\\|")))   // a row is one line
  if (!rows.length) return ""
  const w = Math.max(...rows.map((r) => r.length)), line = (r: string[]) => "| " + Array.from({ length: w }, (_, i) => r[i] ?? "").join(" | ") + " |"
  return [line(rows[0]), "| " + Array(w).fill("---").join(" | ") + " |", ...rows.slice(1).map(line)].join("\n")
}

function block(n: HTMLElement): string {
  const tag = n.tagName.toLowerCase()
  if (/^h[1-6]$/.test(tag)) return "#".repeat(+tag[1]) + " " + inline(n).trim() + "\n"
  if (tag === "ul" || tag === "ol") return list(n) + "\n"
  if (tag === "pre") return "```\n" + (n.textContent || "").replace(/\n$/, "") + "\n```\n"
  if (tag === "blockquote") return inline(n).trim().split("\n").map((l) => "> " + l.trim()).join("\n") + "\n"
  if (tag === "table") return table(n) + "\n"
  if (tag === "hr") return "---\n"
  if (tag === "body" || tag === "div" || tag === "section" || tag === "article") return [...n.childNodes].map(span).join("")
  return inline(n).trim() + "\n"
}
