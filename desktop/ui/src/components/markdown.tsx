import { createContext, isValidElement, memo, useContext, useEffect, useId, useRef, useState } from "react"
import ReactMarkdown, { defaultUrlTransform, type Components, type Options } from "react-markdown"
import remarkGfm from "remark-gfm"
import remarkMath from "remark-math"
import { Check, ChevronDown, Copy, Download, FileCode2, Globe, ListChecks, Maximize2, ZoomIn, ZoomOut } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle } from "@/components/ui/dialog"
import { RichCard } from "@/components/rich-card"
import { Contained } from "@/components/error-boundary"
import { download, openUrl } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { cn } from "@/lib/utils"

/** A small copy button: the check shows for a moment after it copied. */
export function CopyButton({ text, label, className }: { text: () => string; label: string; className?: string }) {
  const [done, setDone] = useState(false)
  useEffect(() => { if (!done) return; const id = setTimeout(() => setDone(false), 1500); return () => clearTimeout(id) }, [done])
  return (
    <Button size="icon-xs" variant="ghost" aria-label={label} title={label} className={className}
      onClick={() => navigator.clipboard.writeText(text()).then(() => setDone(true), () => toast.error(t("Could not copy")))}>
      {done ? <Check /> : <Copy />}
    </Button>
  )
}

/** A picture or diagram shown large, in a dialog (Esc or a click outside closes it). With `zoom`, the wheel, a
 *  trackpad pinch and the buttons zoom it, and a drag pans it. */
export function Lightbox({ open, onOpenChange, title, actions, zoom = true, children }: {
  open: boolean; onOpenChange: (o: boolean) => void; title: string; actions?: React.ReactNode; zoom?: boolean; children: React.ReactNode
}) {
  const [v, setV] = useState({ s: 1, x: 0, y: 0 }), drag = useRef<{ x: number; y: number } | null>(null), pinch = useRef(1)
  const by = (f: number) => setV((o) => ({ ...o, s: Math.min(8, Math.max(0.25, o.s * f)) }))
  // React's onWheel is passive and cannot keep the page from scrolling, so the listener is added by hand
  const stage = (el: HTMLDivElement | null) => {
    if (!el) return
    const wheel = (e: WheelEvent) => { e.preventDefault(); by(e.deltaY < 0 ? 1.25 : 1 / 1.25) }
    const start = () => setV((o) => { pinch.current = o.s; return o })
    const change = (e: Event) => { e.preventDefault(); const k = (e as Event & { scale: number }).scale; setV((o) => ({ ...o, s: Math.min(8, Math.max(0.25, pinch.current * k)) })) }
    el.addEventListener("wheel", wheel, { passive: false }); el.addEventListener("gesturestart", start); el.addEventListener("gesturechange", change)
    return () => { el.removeEventListener("wheel", wheel); el.removeEventListener("gesturestart", start); el.removeEventListener("gesturechange", change) }
  }
  return (
    <Dialog open={open} onOpenChange={(o) => { if (!o) setV({ s: 1, x: 0, y: 0 }); onOpenChange(o) }}>
      <DialogContent id="lightbox" className="max-h-[90vh] overflow-auto sm:max-w-[90vw]">
        <div className="flex items-center gap-1 pr-8">
          <DialogTitle className="mr-auto text-sm">{title}</DialogTitle>
          {zoom && <>
            <Button size="icon-xs" variant="ghost" className="zoom-out" aria-label={t("Zoom out")} onClick={() => by(1 / 1.25)}><ZoomOut /></Button>
            <Button size="icon-xs" variant="ghost" className="zoom-in" aria-label={t("Zoom in")} onClick={() => by(1.25)}><ZoomIn /></Button>
            <Button size="xs" variant="ghost" className="zoom-reset" onClick={() => setV({ s: 1, x: 0, y: 0 })}>{t("Actual size")}</Button>
          </>}
          {actions}
        </div>
        {zoom ? (
          <div ref={stage} className="zoom-stage flex cursor-grab touch-none justify-center overflow-hidden active:cursor-grabbing [&_svg]:h-auto [&_svg]:max-w-none"
            onPointerDown={(e) => { drag.current = { x: e.clientX - v.x, y: e.clientY - v.y }; e.currentTarget.setPointerCapture?.(e.pointerId) }}
            onPointerMove={(e) => { const d = drag.current; if (d) setV((o) => ({ ...o, x: e.clientX - d.x, y: e.clientY - d.y })) }}
            onPointerUp={() => { drag.current = null }} onPointerCancel={() => { drag.current = null }}>
            <div style={{ transform: `translate(${v.x}px, ${v.y}px) scale(${v.s})` }}>{children}</div>
          </div>
        ) : <div className="flex justify-center [&_svg]:h-auto [&_svg]:max-w-none">{children}</div>}
      </DialogContent>
    </Dialog>
  )
}

export function Img({ src, alt }: { src?: string; alt?: string }) {
  const [open, setOpen] = useState(false)
  if (!src) return null
  return (
    <>
      <button className="my-2 block cursor-zoom-in rounded-md border" aria-label={alt ? t("Enlarge {name}", { name: alt }) : t("Enlarge image")} onClick={() => setOpen(true)}>
        <img src={src} alt={alt || ""} className="max-h-72 rounded-md" />
      </button>
      <Lightbox open={open} onOpenChange={setOpen} title={alt || t("Image")}><img src={src} alt={alt || ""} className="max-w-full" /></Lightbox>
    </>
  )
}

function CodeBlock(p: React.ComponentProps<"pre">) {
  const ref = useRef<HTMLPreElement>(null)
  return (
    <div className="code-block group relative my-2">
      <pre ref={ref} className="overflow-x-auto rounded-md border bg-muted/60 p-3 font-mono text-xs leading-relaxed" {...p} />
      <CopyButton text={() => (ref.current?.textContent || "").replace(/\n$/, "")} label={t("Copy code")}
        className="absolute top-1.5 right-1.5 bg-muted opacity-0 group-hover:opacity-100 focus-visible:opacity-100" />
    </div>
  )
}

/** TeX in a reply: inline $…$ that holds a TeX character, so prices and $VARS stay text; display math ($$) alone turns
 *  on only $$, so "$5 and $10" next to a formula stays text too. */
// (the first run up to a TeX character takes none, so each $ scans only to the next one: linear on a long line)
const INLINE_MATH = /\$[^\s$\d][^$\n\\^_{}]*[\\^_{}][^$\n]*\$/
const mathOf = (text: string): NonNullable<Options["remarkPlugins"]> =>
  INLINE_MATH.test(text) ? [remarkMath] : text.includes("$$") ? [[remarkMath, { singleDollarTextMath: false }]] : []

/** A formula. KaTeX and its fonts load with the first one; until then, or if they cannot, the TeX shows as code. */
function MathTex({ tex, display }: { tex: string; display: boolean }) {
  const [html, setHtml] = useState("")
  useEffect(() => {
    let live = true
    Promise.all([import("katex"), import("katex/dist/katex.min.css")]).then(([{ default: k }]) => {
      // trust: false keeps \href, \url and \html* out; KaTeX escapes everything else
      if (live) setHtml(k.renderToString(tex, { displayMode: display, throwOnError: false, trust: false, strict: "ignore", maxSize: 20, maxExpand: 200 }))
    }, () => {})
    return () => { live = false }
  }, [tex, display])
  if (!html) return <code className="font-mono text-xs">{tex}</code>
  return <span className={display ? "math-block my-2 block overflow-x-auto" : "math-inline"} dangerouslySetInnerHTML={{ __html: html }} />
}

/** An edit as removed and added lines. */
export function EditDiff({ d }: { d: { old?: string; new?: string } }) {
  const lines = [...(d.old ? d.old.split("\n").map((l) => ["-", l]) : []), ...(d.new ? d.new.split("\n").map((l) => ["+", l]) : [])]
  return (
    <pre className="max-h-72 overflow-auto rounded-md border bg-background/60 py-1 font-mono text-meta leading-5">
      {lines.map(([k, l], i) => (
        <div key={i} className={cn("px-2 whitespace-pre", k === "+" ? "bg-brand/10 text-brand" : "bg-destructive/10 text-destructive")}>{k} {l}</div>
      ))}
    </pre>
  )
}

/** A ```suggestion block: replacement text, so every line shows as added. */
function Suggestion({ code }: { code: string }) {
  return (
    <div className="suggestion-block group relative my-2">
      <div className="mb-1 text-xs text-muted-foreground">{t("Suggested change")}</div>
      <EditDiff d={{ old: "", new: code }} />
      <CopyButton text={() => code} label={t("Copy suggestion")} className="absolute top-6 right-1.5 bg-muted opacity-0 group-hover:opacity-100 focus-visible:opacity-100" />
    </div>
  )
}

/** A table's text: tab-separated, or as a Markdown table. */
export function tableText(el: HTMLTableElement, tsv: boolean): string {
  const rows = [...el.rows].map((r) => [...r.cells].map((c) => (c.textContent || "").trim()))
  if (tsv) return rows.map((r) => r.map((c) => c.replace(/[\t\n]+/g, " ")).join("\t")).join("\n")
  const line = (r: string[]) => "| " + r.map((c) => c.replace(/\|/g, "\\|")).join(" | ") + " |"
  return rows.map((r, i) => i === 1 ? [line(rows[0].map(() => "---")), line(r)] : [line(r)]).flat().join("\n")
}

/** A reply's table, with Full screen and Copy (as Markdown or TSV) on hover. */
function MdTable({ node: _, ...p }: React.ComponentProps<"table"> & { node?: unknown }) {
  const ref = useRef<HTMLTableElement>(null), [open, setOpen] = useState(false)
  const copy = (tsv: boolean) => { if (ref.current) navigator.clipboard.writeText(tableText(ref.current, tsv)).then(() => toast.success(t("Copied"))) }
  return (
    <div className="md-table group relative my-2">
      <div className="overflow-x-auto"><table ref={ref} className="w-full border-collapse text-xs" {...p} /></div>
      <div className="table-tools absolute -top-3 right-1 flex gap-0.5 rounded-md border bg-background opacity-0 group-hover:opacity-100 focus-within:opacity-100">
        <Button size="icon-xs" variant="ghost" className="table-full" aria-label={t("Full screen")} onClick={() => setOpen(true)}><Maximize2 /></Button>
        <DropdownMenu>
          <DropdownMenuTrigger render={<Button size="icon-xs" variant="ghost" className="table-copy" aria-label={t("Copy table")}><Copy /></Button>} />
          <DropdownMenuContent align="end">
            <DropdownMenuItem onClick={() => copy(false)}>{t("Copy as Markdown")}</DropdownMenuItem>
            <DropdownMenuItem onClick={() => copy(true)}>{t("Copy as TSV")}</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      <Lightbox open={open} onOpenChange={setOpen} title={t("Table")} zoom={false}>
        <div className="overflow-auto"><table className="w-full border-collapse text-sm" {...p} /></div>
      </Lightbox>
    </div>
  )
}

// a link to a file download: the browser fetches it, so the app asks first
const DOWNLOAD = /\.(zip|dmg|pkg|exe|msi|tar|gz|tgz|bz2|xz|7z|rar|deb|rpm|appimage|iso|jar|apk|ipa)$/i
const isDownload = (href: string) => { try { return DOWNLOAD.test(new URL(href).pathname) } catch { return false } }

function WebLink({ href, children, ...p }: React.ComponentProps<"a"> & { href: string }) {
  const [ask, setAsk] = useState(false)
  let where = { name: "", host: "" }
  try { const u = new URL(href); where = { name: u.pathname.split("/").pop() || "", host: u.host } } catch { /* not a URL: opened as is */ }
  return (
    <>
      <a href={href} className="text-brand underline underline-offset-2" {...p}
        onClick={(e) => { e.preventDefault(); if (isDownload(href)) setAsk(true); else if (!(PR_LINK.test(href) && openInPanel({ prUrl: href }))) openUrl(href) }}>{children}</a>
      <Dialog open={ask} onOpenChange={setAsk}>
        <DialogContent id="link-download" className="sm:max-w-md">
          <DialogTitle>{t("Download this file?")}</DialogTitle>
          <DialogDescription>{t("{name} from {host} opens in your browser, which downloads it.", where)}</DialogDescription>
          <DialogFooter>
            <Button variant="outline" onClick={() => setAsk(false)}>{t("Cancel")}</Button>
            <Button id="link-download-go" onClick={() => { setAsk(false); openUrl(href) }}>{t("Download")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  )
}

let mermaidSeq = 0
/** A ```mermaid block as a diagram. The library loads only when the first diagram shows; "strict" keeps
 *  scripts and links in a diagram from running. If it cannot draw, the code shows instead. */
function Mermaid({ code }: { code: string }) {
  const [svg, setSvg] = useState(""), [failed, setFailed] = useState(false), [open, setOpen] = useState(false)
  const id = "mmd-" + useId().replace(/[^a-z0-9]/gi, "")
  useEffect(() => {
    let live = true
    import("mermaid").then(async ({ default: m }) => {
      m.initialize({ startOnLoad: false, securityLevel: "strict", theme: document.documentElement.classList.contains("dark") ? "dark" : "default" })
      const { svg } = await m.render(id + "-" + ++mermaidSeq, code)
      if (live) setSvg(svg)
    }).catch(() => { if (live) setFailed(true) })
    return () => { live = false }
  }, [code, id])
  if (failed) return <CodeBlock><code className="language-mermaid">{code}</code></CodeBlock>
  return (
    <div className="mermaid-block group relative my-2">
      <button className="block w-full cursor-zoom-in overflow-x-auto rounded-md border bg-card p-3 [&_svg]:mx-auto" aria-label={t("Enlarge the diagram")}
        onClick={() => setOpen(true)} disabled={!svg} dangerouslySetInnerHTML={{ __html: svg || t("Drawing the diagram…") }} />
      <CopyButton text={() => code} label={t("Copy diagram code")} className="absolute top-1.5 right-1.5 bg-muted opacity-0 group-hover:opacity-100 focus-visible:opacity-100" />
      <Lightbox open={open} onOpenChange={setOpen} title={t("Diagram")}
        actions={<Button id="lightbox-download" size="xs" variant="outline" onClick={() => download("diagram.svg", svg)}><Download />{t("Download SVG")}</Button>}>
        <div dangerouslySetInnerHTML={{ __html: svg }} />
      </Lightbox>
    </div>
  )
}

const EXT = /\.(md|txt|json|ya?ml|toml|py|rs|tsx?|jsx?|css|html|sh|go|swift|lock)$/i
/** A file path an agent wrote in inline code (`src/a.ts:12`, `src/a.ts:12:5`, `/repo/README.md`): the path and its line, or null. */
export function pathRef(text: string): { path: string; line?: number } | null {
  const m = text.trim().match(/^(.+?)(?::(\d+)(?:[:-]\d+)?)?$/)
  if (!m || /[\s\\]/.test(m[1]) || /^[a-z][\w+.-]*:/i.test(m[1])) return null
  const p = m[1], last = p.split("/").pop() || ""
  const isPath = p.includes("/") ? /\.\w+$/.test(last) || last.startsWith(".") || (p.startsWith("/") && p.split("/").length > 2) : EXT.test(p)
  return isPath ? { path: p, line: m[2] ? Number(m[2]) : undefined } : null
}

const LOCAL = /^http:\/\/(localhost|127\.0\.0\.1)(:\d+)?(\/|$)/i
const PR_LINK = /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+/i   // a pull request: the pane shows it when it is this project's

/** Ask the side panels to show a file or a local page (or reveal / open a file); false when no panel took it. */
export function openInPanel(d: { path?: string; line?: number; url?: string; prUrl?: string; act?: "reveal" | "open" }): boolean {
  const detail = { ...d, taken: false }
  dispatchEvent(new CustomEvent("practorum:open-in-panel", { detail }))
  return detail.taken
}

/** A relative link in a reply ([README](README.md)): the file in the Files panel, or a line that says why not. */
function openPath(href: string) {
  let path = href.split("#")[0].replace(/^\.\//, "")
  try { path = decodeURIComponent(path) } catch { /* as written */ }
  if (path && openInPanel({ path })) return
  toast(t("This file is outside the folder"), { action: { label: t("Copy path"), onClick: () => { navigator.clipboard.writeText(path).catch(() => {}) } } })
}

const InLink = createContext(false)   // inline code inside a link stays plain

/** A file path or a local address in a reply: click to open it in a side panel; the arrow has more. */
/** Where a `path:line` ref goes instead of the Files panel (a pull request's walkthrough: its Files tab). True: handled. */
export const RefTarget = createContext<((path: string, line?: number) => boolean) | null>(null)

function RefLink({ path, url, line, children }: { path?: string; url?: string; line?: number; children: React.ReactNode }) {
  const target = useContext(RefTarget)
  const copy = (v: string) => navigator.clipboard.writeText(v).then(() => toast.success(t("Copied")), () => toast.error(t("Could not copy")))
  const open = () => {
    if (path && target?.(path, line)) return
    if (openInPanel(path ? { path, line } : { url })) return
    if (url) openUrl(url)
    else toast(t("This file is outside the folder"), { action: { label: t("Copy path"), onClick: () => copy(path || "") } })
  }
  const name = path || url || ""
  return (
    <span className="group/ref inline-flex items-center">
      <button type="button" className="ref-link inline-flex max-w-full items-center gap-1 rounded-md border bg-muted/50 px-1 font-mono text-[0.85em] text-brand no-underline"
        data-path={path} data-url={url} title={path ?? url} onClick={open}>
        {path ? <FileCode2 aria-hidden className="size-3 shrink-0" /> : <Globe aria-hidden className="size-3 shrink-0" />}{children}
      </button>
      <DropdownMenu>
        <DropdownMenuTrigger render={<button type="button" className="ref-menu ml-0.5 rounded text-muted-foreground opacity-0 group-hover/ref:opacity-100 focus-visible:opacity-100"
          aria-label={t("More for {name}", { name })}><ChevronDown className="size-3" /></button>} />
        <DropdownMenuContent align="start" className="w-56">
          {path ? <>
            <DropdownMenuItem onClick={open}>{t("Open in the Files panel")}</DropdownMenuItem>
            <DropdownMenuItem onClick={() => openInPanel({ path, act: "reveal" }) || open()}>{t("Show in Finder")}</DropdownMenuItem>
            <DropdownMenuItem onClick={() => openInPanel({ path, act: "open" }) || open()}>{t("Open in the default app")}</DropdownMenuItem>
            <DropdownMenuItem onClick={() => copy(path)}>{t("Copy path")}</DropdownMenuItem>
          </> : <>
            <DropdownMenuItem onClick={open}>{t("Open in the Browser panel")}</DropdownMenuItem>
            <DropdownMenuItem onClick={() => url && openUrl(url)}>{t("Open in your browser")}</DropdownMenuItem>
            <DropdownMenuItem onClick={() => copy(url || "")}>{t("Copy link")}</DropdownMenuItem>
          </>}
        </DropdownMenuContent>
      </DropdownMenu>
    </span>
  )
}

// "Task 3", and the TASK-3 older chats hold
const TASK = /\b(?:Task |TASK-)\d+\b/
/** Where a Task n goes: whether the task exists here, and how to open it (a track's view). None: plain text. */
export const TaskTarget = createContext<{ has: (id: string) => boolean; open: (id: string) => void } | null>(null)
type MdNode = { type: string; value?: string; url?: string; children?: MdNode[] }
/** Task n in plain text becomes a `#task-n` link, which the `a` renderer shows as a chip where a TaskTarget knows it. */
function remarkTasks() {
  const walk = (n: MdNode) => {
    if (!n.children || n.type === "link" || n.type === "linkReference") return
    n.children = n.children.flatMap((c) => {
      if (c.type !== "text" || !c.value || !TASK.test(c.value)) { walk(c); return [c] }
      return c.value.split(/(\b(?:Task |TASK-)\d+\b)/).filter(Boolean).map((v) => TASK.test(v)
        ? { type: "link", url: "#task-" + v.slice(5), children: [{ type: "text", value: v }] } : { type: "text", value: v })
    })
  }
  return walk
}

function TaskChip({ label }: { label: string }) {
  const target = useContext(TaskTarget), id = "t" + label.slice(5)
  if (!target?.has(id)) return <>{label}</>
  return (
    <button type="button" className="task-chip inline-flex items-center gap-1 rounded-md border bg-muted/50 px-1 font-mono text-[0.85em] text-brand"
      data-task={id} title={t("Open {task}", { task: label })} onClick={() => target.open(id)}><ListChecks aria-hidden className="size-3 shrink-0" />{label}</button>
  )
}

function InlineCode(p: React.ComponentProps<"code">) {
  const inLink = useContext(InLink), text = typeof p.children === "string" ? p.children : ""
  if (!inLink && /^(?:Task |TASK-)\d+$/.test(text.trim())) return <TaskChip label={text.trim()} />
  const ref = !inLink && text ? pathRef(text) : null, url = !inLink && LOCAL.test(text.trim()) ? text.trim() : ""
  const code = <code className="rounded bg-muted px-1 py-0.5 font-mono text-[0.85em]" {...p} />
  if (ref) {   // the whole path stays in the text (find, selection, copy); the folder part only shows shortened
    const cut = ref.path.lastIndexOf("/"), dir = cut >= 0 ? ref.path.slice(0, cut + 1) : "", base = ref.path.slice(cut + 1)
    return <RefLink path={ref.path} line={ref.line}>{dir && <span className="ref-dir max-w-[10ch] truncate text-muted-foreground">{dir}</span>}<span className="ref-base">{base}{ref.line ? ":" + ref.line : ""}</span></RefLink>
  }
  return url ? <RefLink url={url}>{url.replace(/^https?:\/\//, "").replace(/\/$/, "")}</RefLink> : code
}

// A card only in an agent's own reply (the transcript says so); in a PR comment, a file or a wiki page anyone may
// have written the fence, so it stays the code it is
const Cards = createContext(false)
function CardOrCode({ code, p }: { code: string; p: React.ComponentProps<"pre"> }) {
  return useContext(Cards) ? <Contained><RichCard code={code} /></Contained> : <CodeBlock {...p} />   // one bad card shows a line, not a broken message
}

// Tailwind has no typography plugin here: style the few elements agents actually write.
const C: Components = {
  p: (p) => <p className="my-2 first:mt-0 last:mb-0" {...p} />,
  ul: (p) => <ul className="my-2 list-disc space-y-1 pl-5" {...p} />,
  ol: (p) => <ol className="my-2 list-decimal space-y-1 pl-5" {...p} />,
  h1: (p) => <h3 className="mt-4 mb-2 text-base font-semibold" {...p} />,
  h2: (p) => <h3 className="mt-4 mb-2 text-sm font-semibold" {...p} />,
  h3: (p) => <h4 className="mt-3 mb-1 text-sm font-semibold" {...p} />,
  blockquote: (p) => <blockquote className="my-2 border-l-2 pl-3 text-muted-foreground" {...p} />,
  pre: ({ node: _, ...p }) => {
    const c = p.children
    if (isValidElement<{ className?: string; children?: unknown }>(c) && c.props.className?.includes("language-math")) return <MathTex tex={String(c.props.children ?? "").trim()} display />
    if (isValidElement<{ className?: string; children?: unknown }>(c) && c.props.className?.includes("language-suggestion")) return <Suggestion code={String(c.props.children ?? "").replace(/\n$/, "")} />
    if (isValidElement<{ className?: string; children?: unknown }>(c) && c.props.className?.includes("language-mermaid")) return <Mermaid code={String(c.props.children ?? "").trimEnd()} />
    if (isValidElement<{ className?: string; children?: unknown }>(c) && c.props.className?.includes("language-practorum-card")) return <CardOrCode code={String(c.props.children ?? "")} p={p} />
    return <CodeBlock {...p} />
  },
  code: ({ className, node: _, ...p }) => className?.includes("math-inline") ? <MathTex tex={String(p.children ?? "")} display={false} />
    : className  // a fenced block: its <pre> already styles it
    ? <code className={className} {...p} />
    : <InlineCode {...p} />,
  a: ({ href, node: _, ...p }) => href && /^#task-\d+$/.test(href) ? <TaskChip label={"Task " + href.slice(6)} />
    : href && LOCAL.test(href)
    ? <InLink.Provider value={true}><RefLink url={href}>{p.children}</RefLink></InLink.Provider>
    : href && !/^([a-z][\w+.-]*:|\/\/|#)/i.test(href) ? <a href={href} className="text-brand underline underline-offset-2" onClick={(e) => { e.preventDefault(); openPath(href) }}>{p.children}</a>
    : href ? <WebLink href={href} {...p} /> : <a {...p} />,
  img: ({ src, alt }) => <Img src={typeof src === "string" ? src : undefined} alt={alt} />,
  table: (p) => <MdTable {...p} />,
  th: (p) => <th className="border px-2 py-1 text-left font-medium" {...p} />,
  td: (p) => <td className="border px-2 py-1" {...p} />,
  hr: () => <hr className="my-3" />,
}

// an inline picture (data:image/…) may show: it is all the app's policy loads besides its own files
const urls = (url: string, key: string) => key === "src" && url.startsWith("data:image/") ? url : defaultUrlTransform(url)

/** Agent text as markdown. Raw HTML in it is shown as text, never run. `cards`: an agent's own reply, whose
 *  ```practorum-card blocks show as cards (rich-card.tsx); anywhere else they show as code. Parsed again only when the
 *  text changes (a keystroke in the box or a live tail's new line does not re-parse a long reply). */
export const Markdown = memo(function Markdown({ text, cards = false }: { text: string; cards?: boolean }) {
  const md = <ReactMarkdown remarkPlugins={[remarkGfm, ...mathOf(text), ...(TASK.test(text) ? [remarkTasks] : [])]} components={C} urlTransform={urls}>{text}</ReactMarkdown>
  return cards ? <Cards.Provider value>{md}</Cards.Provider> : md
})
