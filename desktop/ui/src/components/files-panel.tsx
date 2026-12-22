import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react"
import { ChevronRight, Code, Copy, Download, Eye, ExternalLink, MousePointerClick, SquareDashed, File, Folder, FolderOpen, Lock, LockOpen, Pencil, RefreshCw, Save, Search, Timer, X, ZoomIn, ZoomOut } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Markdown } from "@/components/markdown"
import { SandboxedHtml } from "@/components/rich-card"
import { copyText } from "@/components/session-tools"
import { joinPath, shownPath } from "@/lib/format"
import { t, tn } from "@/lib/i18n"
import { invoke, onEvent } from "@/lib/tauri"
import { FindBar, usePaneFind } from "@/components/find-bar"
import { SkeletonRows } from "@/components/ui/skeleton"
import { FrameFind } from "@/components/frame-find"
import { DOC_SPEC, DocSpecBar } from "@/components/doc-spec"
import { OpenIn } from "@/components/open-in"
import { compose, frameShot, pickMessage } from "@/components/browser-panel"
import { cn } from "@/lib/utils"
import { toastError, errorText } from "@/lib/errors"

/** A folder's entry, as the core lists it (files_tree.rs): one folder at a time, so a repo of any size lists. */
type Entry = { name: string; dir: boolean }

function Rows({ dir, depth, kids, open, toggle, pick, keep, sel }: { dir: string; depth: number; kids: Record<string, Entry[]>; open: Set<string>
  toggle: (p: string) => void; pick: (p: string) => void; keep?: (p: string) => void; sel: string }) {
  return (kids[dir] || []).map((e) => {
    const path = dir ? `${dir}/${e.name}` : e.name
    return (
      <div key={path}>
        <button className={cn("file-row flex h-6 w-full text-body items-center gap-1 pr-2 text-left hover:bg-muted", sel === path && "bg-muted")}
          style={{ paddingLeft: 6 + depth * 12 }} data-path={path} aria-expanded={e.dir ? open.has(path) : undefined}
          onClick={() => (e.dir ? toggle(path) : pick(path))} onDoubleClick={() => { if (!e.dir) keep?.(path) }}>
          {e.dir ? <ChevronRight className={cn("size-3 shrink-0 text-muted-foreground transition-transform", open.has(path) && "rotate-90")} /> : <span className="w-3 shrink-0" />}
          {e.dir ? <Folder className="size-3.5 shrink-0 text-muted-foreground" /> : <File className="size-3.5 shrink-0 text-muted-foreground" />}
          <span className="truncate">{e.name}</span>
        </button>
        {e.dir && open.has(path) && <Rows dir={path} depth={depth + 1} kids={kids} open={open} toggle={toggle} pick={pick} keep={keep} sel={sel} />}
      </div>
    )
  })
}

const IMAGE = /\.(png|jpe?g|gif|webp)$/i, MD = /\.(md|markdown|mdx)$/i, HTML = /\.html?$/i
// the pages drawn so far, the page count, each page's text, and whether some text was left out of it (find then asks the core)
type Pdf = { pages: string[]; total: number; texts?: string[]; cut?: boolean }
type Shown = { text?: string; html?: string; stamp?: string; image?: string; pdf?: Pdf; office?: string; poster?: string; video?: string; error?: string }
const CSV = /\.(csv|tsv)$/i, OFFICE = /\.(docx?|rtf|odt|wordml|xlsx?|pptx?|key|numbers|pages)$/i, VIDEO = /\.(mp4|mov|m4v|webm|avi|mkv)$/i

/** The rows of a CSV (or, with a tab, TSV) text: quoted fields may hold the separator, newlines and doubled quotes.
 *  shortcut: at most 2000 rows of 100 cells, past that the Source view has the rest */
function rowsOf(text: string, sep: string): string[][] {
  const rows: string[][] = []
  let row: string[] = [], cell = "", quoted = false
  for (let i = 0; i < text.length && rows.length < 2000; i++) {
    const c = text[i]
    if (quoted) { if (c === '"' && text[i + 1] === '"') { cell += '"'; i++ } else if (c === '"') quoted = false; else cell += c }
    else if (c === '"' && !cell) quoted = true
    else if (c === sep) { row.push(cell); cell = "" }
    else if (c === "\n" || c === "\r") { if (c === "\r" && text[i + 1] === "\n") i++; row.push(cell); rows.push(row.slice(0, 100)); row = []; cell = "" }
    else cell += c
  }
  if (cell || row.length) rows.push([...row, cell].slice(0, 100))
  return rows
}
const PDF_BATCH = 20

/** A PDF's pages, drawn a batch at a time as they scroll into view, with a thumbnail rail; find lists the pages whose text
 *  has the words and jumps to one. */
function PdfView({ root, path, first, finding, onFindClose, I }: { root: string; path: string; first: Pdf; finding: boolean; onFindClose: () => void
  I: (s: string) => string | undefined }) {
  const [pages, setPages] = useState(first.pages), [goal, setGoal] = useState<number | null>(null), [q, setQ] = useState("")
  const have = useRef(first.pages.length), loading = useRef<Promise<number> | null>(null)
  const main = useRef<HTMLDivElement>(null), more = useRef<HTMLDivElement>(null)
  const total = first.total, texts = first.texts || []
  /** The next batch of pages; gives how many came (0 at the end or on an error). */
  const load = () => (loading.current ||= invoke<Pdf>("render_pdf", { root, path, from: have.current, count: PDF_BATCH }).then((d) => {
    const add = Array.isArray(d?.pages) ? d.pages : []
    have.current += add.length; setPages((p) => [...p, ...add])
    return add.length
  }, () => 0).finally(() => { loading.current = null }))
  useEffect(() => {   // the end of the pages in view: the next batch
    const el = more.current
    if (!el) return
    const io = new IntersectionObserver((es) => { if (es.some((e) => e.isIntersecting) && have.current < total) load() }, { root: main.current })
    io.observe(el); return () => io.disconnect()
  })  // eslint-disable-line react-hooks/exhaustive-deps
  const jump = async (i: number) => {
    while (have.current <= i && have.current < total) if (!(await load())) break
    setGoal(i)
  }
  useEffect(() => {   // once the pages up to it have their size (a new page's image decodes later), the page to the top
    if (goal === null) return
    const imgs = [...(main.current?.querySelectorAll<HTMLImageElement>(".pdf-page") || [])].slice(0, goal + 1)
    if (imgs.length <= goal) return
    let live = true
    Promise.all(imgs.map((i) => i.decode().catch(() => {}))).then(() => { if (live) { imgs[goal].scrollIntoView({ block: "start" }); setGoal(null) } })
    return () => { live = false }
  }, [goal, pages])
  const needle = q.trim().toLowerCase(), cut = !!first.cut
  type Hit = { i: number; at: number; x: string }
  const [found, setFound] = useState<{ q: string; hits: Hit[] }>({ q: "", hits: [] })
  useEffect(() => {   // a PDF whose text came only in part: the core reads every page's whole text
    if (!cut || !needle) return
    let live = true   // an older query's answer that comes late is dropped
    const asked = setTimeout(() => invoke<{ page: number; text: string }[]>("find_in_pdf", { root, path, query: q.trim() }).then((r) =>
      live && setFound({ q: needle, hits: (Array.isArray(r) ? r : []).map((h) => ({ i: h.page, at: Math.max(0, h.text.toLowerCase().indexOf(needle)), x: h.text })) }),
      () => live && setFound({ q: needle, hits: [] })), 250)
    return () => { live = false; clearTimeout(asked) }
  }, [cut, needle])  // eslint-disable-line react-hooks/exhaustive-deps
  const hits: Hit[] = !needle ? [] : cut ? (found.q === needle ? found.hits : [])
    : texts.map((x, i) => ({ i, at: x.toLowerCase().indexOf(needle), x })).filter((h) => h.at >= 0).slice(0, 200)
  return (
    <div className="flex h-full flex-col">
      {finding && (
        <div id={I("pdf-find")} role="search" className="m-1.5 shrink-0 rounded-md border bg-card px-2 py-1">
          <div className="flex items-center gap-1">
            <input autoFocus aria-label={t("Find in the PDF")} placeholder={t("Find in the PDF")} value={q} spellCheck={false} className="h-7 min-w-0 flex-1 bg-transparent text-sm outline-none"
              onChange={(e) => setQ(e.target.value)} onKeyDown={(e) => {
                if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); onFindClose() }
                else if (e.key === "Enter" && hits[0]) { e.preventDefault(); jump(hits[0].i) }
              }} />
            <span id={I("pdf-find-count")} aria-live="polite" className="text-xs text-muted-foreground tabular-nums">{needle ? tn(hits.length, "{n} page", "{n} pages") : ""}</span>
            <Button size="icon-xs" variant="ghost" aria-label={t("Close find")} onClick={onFindClose}><X /></Button>
          </div>
          {hits.length > 0 && (
            <div className="max-h-32 overflow-y-auto py-1">
              {hits.map((h) => (
                <button key={h.i} data-page={h.i} className="pdf-hit block w-full truncate rounded px-1.5 py-0.5 text-left hover:bg-muted" onClick={() => jump(h.i)}>
                  <span className="font-medium">{t("Page {n}", { n: h.i + 1 })}</span>
                  <span className="text-muted-foreground"> · {h.x.slice(Math.max(0, h.at - 30), h.at + needle.length + 40).replace(/\s+/g, " ")}</span>
                </button>
              ))}
            </div>
          )}
        </div>
      )}
      <div id={I("preview-pdf")} className="flex min-h-0 flex-1">
        {total > 1 && (
          <nav id={I("pdf-rail")} aria-label={t("Pages")} className="flex w-16 shrink-0 flex-col gap-2 overflow-y-auto border-r p-1.5">
            {pages.map((src, i) => (
              <button key={i} data-page={i} className="pdf-thumb flex flex-col items-center gap-0.5 rounded hover:bg-muted"
                aria-label={t("Go to page {n}", { n: i + 1 })} onClick={() => jump(i)}>
                <img src={src} alt="" className="w-full border bg-white" /><span className="text-micro text-muted-foreground tabular-nums">{i + 1}</span>
              </button>
            ))}
          </nav>
        )}
        <div ref={main} className="flex min-w-0 flex-1 flex-col items-center gap-3 overflow-y-auto p-3">
          {pages.map((src, i) => <img key={i} data-page={i} src={src} alt={t("Page {i} of {n}", { i: i + 1, n: total })} className="pdf-page max-w-full border bg-white shadow-sm" />)}
          {total > pages.length && <p ref={more} className="text-muted-foreground">{t("{n} of {total} pages shown: more load as you scroll.", { n: pages.length, total })}</p>}
          {!total && <p className="text-muted-foreground">{t("This PDF has no pages.")}</p>}
        </div>
      </div>
    </div>
  )
}
const CHANGED = "changed on disk since you opened it"   // files.rs CHANGED_ON_DISK

/** A text file being edited: a plain textarea beside its line numbers. */
function Editor({ id, text, onChange, onSave, readOnly }: { id?: string; text: string; onChange: (t: string) => void; onSave: () => void; readOnly?: boolean }) {
  const gutter = useRef<HTMLPreElement>(null)
  const n = text.split("\n").length
  return (
    <div className="flex h-full font-mono leading-5">
      <pre ref={gutter} aria-hidden className="shrink-0 overflow-hidden bg-card px-2 py-1 text-right text-muted-foreground select-none">
        {Array.from({ length: n }, (_, i) => i + 1).join("\n")}
      </pre>
      <textarea id={id} value={text} spellCheck={false} wrap="off" aria-label={t("File content")} readOnly={readOnly}
        className="min-w-0 flex-1 resize-none bg-card py-1 pr-4 text-xs leading-5 outline-none"
        onChange={(e) => onChange(e.target.value)} onScroll={(e) => { if (gutter.current) gutter.current.scrollTop = e.currentTarget.scrollTop }}
        onKeyDown={(e) => {
          if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") { e.preventDefault(); onSave() }
          else if (e.key === "Tab" && !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) {  // a tab character, not the next control
            e.preventDefault(); const el = e.currentTarget, a = el.selectionStart
            onChange(text.slice(0, a) + "\t" + text.slice(el.selectionEnd)); requestAnimationFrame(() => el.setSelectionRange(a + 1, a + 1))
          }
        }} />
    </div>
  )
}

/** The folder's files (what git lists) with a filter; a preview of one (text, rendered Markdown, image, PDF pages), and an editor
 *  for text that will not save over a change made on disk meanwhile without asking. */
/** busy: an agent turn runs in this folder, so the file is read only here until it ends. file: one file only, without the list
 *  (a pane tab of its own; onEdit: an edit started, onClose: its close button). active: on screen, the one that carries the ids.
 *  onKeep: a double-click on a file of the list opens it in a tab of its own. */
export function FilesPanel({ cwd, goto, busy = false, file: only, line, active = true, onEdit, onClose, onKeep, onDirty }: { cwd: string; goto?: { path: string; n: number }; busy?: boolean
  file?: string; line?: { n: number; at: number }; active?: boolean; onEdit?: () => void; onClose?: () => void; onKeep?: (path: string) => void
  onDirty?: (dirty: boolean) => void   // an unsaved edit came or went (the pane keeps such a tab)
}) {
  const I = (s: string) => (active ? s : undefined)
  // kids: each read folder's entries ("" is the root); hits: what the filter found; recent: files changed lately
  const [kids, setKids] = useState<Record<string, Entry[]>>({}), [q, setQ] = useState(""), [hits, setHits] = useState<string[] | null>(null)
  const [recent, setRecent] = useState<string[]>([])
  const [open, setOpen] = useState<Set<string>>(new Set()), [sel, setSel] = useState("")
  const openRef = useRef(open); openRef.current = open
  const [file, setFile] = useState<Shown | null>(null)
  const [draft, setDraft] = useState<string | null>(null), [source, setSource] = useState(false), [saving, setSaving] = useState(false)
  const [zoom, setZoom] = useState(1)   // an HTML file's rendered preview, 50% to 200%
  const [picking, setPicking] = useState<"" | "pick" | "region">(""), htmlFrame = useRef<HTMLIFrameElement>(null)   // a pick or a region in it
  const armed = useRef(picking); armed.current = picking   // the page's pick or region counts only while the user asked for it
  const ask = useRef(0)   // and only with the number of that ask (an answer the page sent before it comes late under load)
  const find = usePaneFind(), previewRef = useRef<HTMLDivElement>(null)
  // changed: the open file changed on disk (the watcher said so); autosave: save 1 s after typing stops; locked: no editing
  const [changed, setChanged] = useState(false), [locked, setLocked] = useState(false)
  const [autosave, setAutosave] = useState(() => localStorage.getItem("practorum.autosave") === "1")
  const shownFile = useRef(file); shownFile.current = file
  const [clash, setClash] = useState(false)   // the file changed on disk since it was read: reload or overwrite
  // gone: the open file was deleted on disk; restored: the editor holds it again, and Save makes the file anew
  const [gone, setGone] = useState(false), [restored, setRestored] = useState(false), hist = useRef<string[]>([])   // hist: files shown before, for ⌘[ and ⌥←
  const dirty = draft !== null && draft !== file?.text
  useEffect(() => { onDirty?.(dirty); return () => onDirty?.(false) }, [dirty])  // eslint-disable-line react-hooks/exhaustive-deps
  const readDir = useCallback((path: string) => invoke<Entry[]>("list_dir", { cwd, path })
    .then((list) => setKids((k) => ({ ...k, [path]: list })), (e) => {
      // a folder that is gone is closed, not kept empty: opening it again asks the core again, and Refresh stays quiet
      if (path) { setKids((k) => { const n = { ...k }; delete n[path]; return n }); setOpen((s) => { const n = new Set(s); n.delete(path); return n }) }
      else setKids((k) => ({ ...k, [path]: [] }))
      toastError(e, t("Could not read it"))
    }), [cwd])
  // the root, the folders open now and the recent files, read again (Refresh)
  const load = useCallback(() => {
    setKids({}); readDir(""); openRef.current.forEach(readDir)
    invoke<string[]>("recent_files", { cwd }).then((r) => setRecent(r || []), () => setRecent([]))
  }, [cwd, readDir])
  useEffect(() => { if (!only) load() }, [load, only])
  useEffect(() => {   // the filter asks the core, which searches every file (at most 200 hits)
    const s = q.trim()
    if (!s) { setHits(null); return }
    let live = true
    const timer = setTimeout(() => invoke<string[]>("find_files", { cwd, q: s }).then((r) => { if (live) setHits(r || []) }, () => { if (live) setHits([]) }), 150)
    return () => { live = false; clearTimeout(timer) }
  }, [cwd, q])

  const want = useRef("")  // a slow read of an earlier pick must not replace this one
  const pick = (path: string, back = false) => {
    if (dirty) { toast.error(t("Save or cancel your edit first")); return }  // an edit is never dropped silently
    if (!back && sel && sel !== path) hist.current = [...hist.current, sel].slice(-50)
    setSel(path); setFile(null); setDraft(null); setSource(false); setChanged(false); setGone(false); setRestored(false); want.current = path
    readFile(path).then((f) => { if (want.current === path) setFile(f) })
  }
  // a path in a reply asked for this file (pick keeps an unsaved edit)
  useEffect(() => { if (goto) pick(goto.path) }, [goto?.n])  // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (only) pick(only) }, [only])  // eslint-disable-line react-hooks/exhaustive-deps
  const readFile = (path: string): Promise<Shown> => (/\.pdf$/i.test(path) ? invoke<Shown["pdf"]>("render_pdf", { root: cwd, path }).then((pdf) => ({ pdf }))
    : OFFICE.test(path) ? invoke<string>("render_office", { root: cwd, path }).then((office) => ({ office }))
    // a video plays from the folder's file server (preview.rs, in byte ranges); one the web view cannot play keeps its poster
    : VIDEO.test(path) ? Promise.all([invoke<string>("preview_file", { root: cwd, path }).catch(() => ""), invoke<string>("video_poster", { root: cwd, path }).catch(() => "")])
      .then(([video, poster]): Shown => (video || poster ? { video: video || undefined, poster: poster || undefined } : { error: t("No preview for this video") }))
    : IMAGE.test(path) ? invoke<string>("read_image", { root: cwd, path }).then((image) => ({ image }))
    // the stamp first: a change that lands during the read makes the save ask, never pass silently
    : invoke<string>("file_stamp", { root: cwd, path }).then((stamp) => invoke<string>("read_file", { root: cwd, path }).then((text) => ({ text, stamp })))
      // an HTML file also renders, from the folder's own sandboxed file server (preview.rs preview_file); its text stays for Source
      .then((f: Shown) => (HTML.test(path) ? invoke<string>("preview_file", { root: cwd, path }).then((html) => ({ ...f, html: html || undefined }), () => f) : f)))
    .catch((e) => ({ error: errorText(e) }))
  /** stay: an autosave, which keeps the editor open */
  async function save(overwrite = false, stay = false) {
    if (draft === null || saving || busy) return   // the agent works in this folder: the edit waits, kept
    setSaving(true); setClash(false)
    try {
      const text = draft
      const stamp = await invoke<string>("write_file", { root: cwd, path: sel, text, expect: overwrite || restored ? undefined : file?.stamp, create: restored || undefined })
      setRestored(false)
      setFile((f) => ({ ...f, text, stamp: stamp || undefined }))   // an HTML file keeps its rendered view (the frame loads it again)
      if (!stay) { setDraft(null); toast.success(t("Saved {path}", { path: sel })) }
    } catch (e) { if (String(e).includes(CHANGED)) setClash(true); else toastError(e, t("Could not save it")) }
    setSaving(false)
  }
  /** The deleted file back in the editor, from the last commit (or the edit kept); Save writes it, nothing before. */
  async function restore() {
    let text = draft
    if (text === null) {
      try { text = await invoke<string>("file_at_head", { root: cwd, path: sel }) } catch (e) { toastError(e, t("Could not read it")); return }
    }
    setFile({ text: "" }); setDraft(text); setGone(false); setRestored(true)
  }
  const back = () => { const p = hist.current[hist.current.length - 1]; if (p && !dirty) { hist.current = hist.current.slice(0, -1); pick(p, true) } }
  async function reload() {   // drop the edit and show what is on disk now
    setClash(false); setDraft(null); setFile(null)
    const path = sel, f = await readFile(path)
    if (want.current === path) setFile(f)
  }
  // the open text file: watched while it shows (watch.rs); a change on disk shows the Reload bar
  const watching = !!sel && file?.text !== undefined
  useEffect(() => {
    if (!watching) return
    const target = cwd.replace(/\/$/, "") + "/" + sel
    invoke("watch_file", { root: cwd, path: sel }).catch(() => {})
    const off = onEvent<string>("file-changed", (p) => {
      if (p !== target) return
      invoke<string>("file_stamp", { root: cwd, path: sel }).then((st) => { if (st !== shownFile.current?.stamp) setChanged(true) }, () => setGone(true))
    })
    return () => { off(); invoke("unwatch", { target }).catch(() => {}) }
  }, [watching, cwd, sel])
  useEffect(() => {   // autosave: 1 s after typing stops, with the stamp, so a clash still stops it
    if (!autosave || !dirty || clash || changed || busy) return
    const timer = setTimeout(() => save(false, true), 1000)
    return () => clearTimeout(timer)
  }, [autosave, draft, clash, changed, busy])  // eslint-disable-line react-hooks/exhaustive-deps
  // what the rendered HTML's script reports (preview_agent.js): only from its own frame, which has an opaque origin, as text
  const htmlOrigin = file?.html ? new URL(file.html).origin : ""
  // a page that loaded in the frame and never reported (a bare port's page has no panel script): the file again, once
  const reported = useRef(false), putBack = useRef(false)
  const landed = () => {
    const want = file?.html
    reported.current = false
    setTimeout(() => {
      const f = htmlFrame.current
      if (!want || !f || f.getAttribute("src") !== want) return   // another file shows now
      if (reported.current) { putBack.current = false; return }
      if (!putBack.current) { putBack.current = true; f.src = want }
    }, 2000)
  }
  useEffect(() => {
    if (!htmlOrigin) return
    const h = (e: MessageEvent) => {
      const d = e.data, f = htmlFrame.current
      if (!f || e.source !== f.contentWindow || e.origin !== "null" || !d || typeof d !== "object" || d.practorumPreview !== 1) return
      // the page went to another address (another local port): show the file again
      if (d.kind === "page") { if (typeof d.url !== "string" || !d.url.startsWith(htmlOrigin + "/")) f.src = file!.html!; else reported.current = true }
      else if (d.kind === "pick-cancel") setPicking("")
      else if (d.kind === "pick" && armed.current === "pick" && d.ask === String(ask.current)) {
        armed.current = ""; setPicking("")
        const text = pickMessage(sel, d)
        if (compose({ text })) toast.success(t("Added the element to the message"))
        else copyText(text, t("Element"))
      } else if (d.kind === "region" && armed.current === "region" && d.ask === String(ask.current) && d.rect && [d.rect.x, d.rect.y, d.rect.width, d.rect.height].every(Number.isFinite)) {
        armed.current = ""; setPicking("")
        frameShot(f, d.rect, zoom).then((path) => {
          if (!path) return
          if (compose({ text: `In ${sel}, this region:`, files: [path] })) toast.success(t("Attached the screenshot to the message"))
          else toast(t("Saved the screenshot"), { description: path })
        })
      }
    }
    addEventListener("message", h); return () => removeEventListener("message", h)
  }, [htmlOrigin, sel, zoom, file])
  const pickIn = (mode: "pick" | "region") => {
    const w = htmlFrame.current?.contentWindow, on = picking === mode
    if (!w) return
    // "*": the frame's origin is opaque; only its own window gets these, and they carry nothing private
    if (picking) w.postMessage({ practorumPreview: 1, kind: picking === "pick" ? "pick-stop" : "region-stop" }, "*")
    if (!on) w.postMessage({ practorumPreview: 1, kind: mode === "pick" ? "pick-start" : "region-start", ask: String(++ask.current) }, "*")
    setPicking(on ? "" : mode)
  }
  const close = () => { if (dirty) { toast.error(t("Save or cancel your edit first")); return } if (onClose) { onClose(); return } setSel(""); setFile(null); setDraft(null) }
  const toggle = (p: string) => {
    if (!open.has(p) && !kids[p]) readDir(p)
    setOpen((s) => { const n = new Set(s); if (!n.delete(p)) n.add(p); return n })
  }
  // the tree is one Tab stop: the row with the focus, else the open file, else the first (roving tabindex)
  const listRef = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const rows = [...(listRef.current?.querySelectorAll<HTMLElement>(".file-row") || [])]
    const cur = rows.find((r) => r === document.activeElement) || rows.find((r) => r.dataset.path === sel) || rows[0]
    rows.forEach((r) => { r.tabIndex = r === cur ? 0 : -1 })
  })
  /** ↑ ↓ Home End move, → opens a folder (or goes into it), ← closes it (or goes to its folder), a letter jumps to the next name with it. */
  const treeKeys = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return
    const rows = [...e.currentTarget.querySelectorAll<HTMLElement>(".file-row")], i = rows.indexOf(document.activeElement as HTMLElement)
    if (i < 0) return
    const go = (j: number) => { const r = rows[Math.max(0, Math.min(rows.length - 1, j))]; e.preventDefault(); rows.forEach((x) => { x.tabIndex = x === r ? 0 : -1 }); r.focus() }
    const row = rows[i], path = row.dataset.path || "", dir = row.hasAttribute("aria-expanded"), opened = row.getAttribute("aria-expanded") === "true"
    const name = (r: HTMLElement) => (r.dataset.path || "").split("/").pop()!.toLowerCase()
    if (e.key === "ArrowDown") go(i + 1)
    else if (e.key === "ArrowUp") go(i - 1)
    else if (e.key === "Home") go(0)
    else if (e.key === "End") go(rows.length - 1)
    else if (e.key === "ArrowRight" && dir) { if (opened) go(i + 1); else { e.preventDefault(); toggle(path) } }
    else if (e.key === "ArrowLeft") {
      if (dir && opened) { e.preventDefault(); toggle(path); return }
      const up = rows.findIndex((r) => r.dataset.path === path.slice(0, Math.max(0, path.lastIndexOf("/"))))
      if (up >= 0) go(up)
    } else if (e.key.length === 1 && e.key !== " " && !e.shiftKey) {
      const next = [...rows.slice(i + 1), ...rows.slice(0, i + 1)].find((r) => name(r).startsWith(e.key.toLowerCase()))
      if (next) go(rows.indexOf(next))
    }
  }
  const lines = file?.text?.split("\n") || []
  const mark = line && line.n <= lines.length ? line.n : 0   // a path:line ref: the line marked in the text, scrolled to
  const lineAsked = useRef(0)   // a rendered file (Markdown, CSV) shows its text once per ask, so the line can show
  useEffect(() => { if (line && file?.text !== undefined && lineAsked.current !== line.at) { lineAsked.current = line.at; setSource(true) } }, [line, file?.text])
  useLayoutEffect(() => {   // with the text it marks; only the preview scrolls, never the layout around it
    const box = previewRef.current, el = box?.querySelector(".preview-line-mark")
    if (box && el) box.scrollTop += el.getBoundingClientRect().top - box.getBoundingClientRect().top - box.clientHeight / 2
  }, [mark, line?.at, source, file?.text])
  if (lines.length > 1 && lines[lines.length - 1] === "") lines.pop()

  return (
    <div id={I("files")} className="flex h-full flex-col text-xs" onKeyDown={(e) => {
      find.keys.onKeyDown(e)
      if (e.defaultPrevented || only || (e.target as HTMLElement).closest("input, textarea, [contenteditable]")) return
      // Esc closes the preview; ⌘[ and ⌥← show the file before; neither reaches the app (stop the chat, go back)
      if (e.key === "Escape" && sel) { e.preventDefault(); e.stopPropagation(); close() }
      else if ((e.metaKey && !e.altKey && e.key === "[") || (e.altKey && !e.metaKey && e.key === "ArrowLeft")) { e.preventDefault(); e.stopPropagation(); back() }
    }}>
      {find.open && !file?.pdf && (draft === null && file?.html && !source
        ? <FrameFind id={I("html-find")} frame={htmlFrame} onClose={find.close} />
        : <FindBar root={previewRef} onClose={find.close} label={t("Find in the file")} className="m-1.5" />)}
      {!only && <div className="flex shrink-0 items-center gap-1 border-b p-1.5">
        <div className="relative flex-1">
          <Search className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input id={I("files-filter")} value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Filter files")} aria-label={t("Filter files")} className="h-7 pl-7 text-xs md:text-xs" />
        </div>
        <Button size="icon-sm" variant="ghost" aria-label={t("Refresh")} title={t("Refresh")} onClick={load}><RefreshCw /></Button>
        <OpenIn root={cwd} path="" id={I("files-open-folder")} />
      </div>}
      {!only && <div id={I("files-list")} ref={listRef} onKeyDown={treeKeys} className={cn("min-h-0 overflow-auto py-1", sel ? "h-2/5 shrink-0 border-b" : "flex-1")}>
        <SkeletonRows loading={!kids[""]} rows={4} />
        {kids[""]?.length === 0 && <p className="p-2 text-muted-foreground">{t("No files")}</p>}
        {!sel && !hits && recent.length > 0 && <div id={I("files-recent")} className="mb-1 border-b pb-1">
          <h3 className="px-2 py-1 text-meta font-medium text-muted-foreground">{t("Changed lately")}</h3>
          {recent.map((p) => <button key={p} data-path={p} onClick={() => pick(p)} onDoubleClick={() => onKeep?.(p)} className="file-row flex h-6 w-full text-body items-center gap-1.5 px-2 text-left hover:bg-muted">
            <File className="size-3.5 shrink-0 text-muted-foreground" /><span className="truncate">{p}</span></button>)}
        </div>}
        {hits ? hits.map((p) => (
          <button key={p} data-path={p} onClick={() => pick(p)} onDoubleClick={() => onKeep?.(p)} className={cn("file-row flex h-6 w-full text-body items-center gap-1.5 px-2 text-left hover:bg-muted", sel === p && "bg-muted")}>
            <File className="size-3.5 shrink-0 text-muted-foreground" /><span className="truncate">{p}</span>
          </button>
        )) : <Rows dir="" depth={0} kids={kids} open={open} toggle={toggle} pick={pick} keep={onKeep} sel={sel} />}
        {hits?.length === 0 && <p className="p-2 text-muted-foreground">{t("No match")}</p>}
      </div>}
      {sel && (
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="flex h-8 shrink-0 items-center gap-1 border-b px-2">
            <span id={I("preview-path")} className="truncate font-mono" title={sel}>{dirty ? "● " : ""}{sel}</span>
            <span className="ml-auto" />
            {draft !== null ? (
              <>
                <Button id={I("files-save")} size="xs" disabled={!dirty || saving || busy} onClick={() => save()} title={busy ? t("Read only while the agent works in this folder") : t("Save (⌘S)")}><Save />{t("Save")}</Button>
                <Button id={I("files-autosave")} size="icon-xs" variant="ghost" aria-pressed={autosave} className="aria-pressed:bg-muted aria-pressed:text-brand"
                  aria-label={t("Save by itself after a pause")} title={t("Save by itself after a pause")}
                  onClick={() => { const on = !autosave; setAutosave(on); try { localStorage.setItem("practorum.autosave", on ? "1" : "0") } catch { /* private window */ } }}><Timer /></Button>
                <Button id={I("files-cancel")} size="xs" variant="ghost" onClick={() => setDraft(null)}>{t("Cancel")}</Button>
              </>
            ) : file?.text !== undefined && (
              <>
                {file.html && !source && <>
                  <Button id={I("html-pick")} size="icon-xs" variant="ghost" aria-pressed={picking === "pick"} className="aria-pressed:bg-muted aria-pressed:text-brand"
                    aria-label={t("Pick an element for the chat")} title={t("Pick an element for the chat (Esc in the page cancels)")} onClick={() => pickIn("pick")}><MousePointerClick /></Button>
                  <Button id={I("html-region")} size="icon-xs" variant="ghost" aria-pressed={picking === "region"} className="aria-pressed:bg-muted aria-pressed:text-brand"
                    aria-label={t("Drag a region for the chat")} title={t("Drag a region for the chat (Esc in the page cancels)")} onClick={() => pickIn("region")}><SquareDashed /></Button>
                  <Button id={I("html-zoom-out")} size="icon-xs" variant="ghost" disabled={zoom <= 0.5} aria-label={t("Zoom out")} title={t("Zoom out")} onClick={() => setZoom((z) => Math.max(0.5, Math.round(z * 10 - 1) / 10))}><ZoomOut /></Button>
                  <Button id={I("html-zoom-reset")} size="xs" variant="ghost" className="w-11 tabular-nums" title={t("Actual size")} onClick={() => setZoom(1)}>{Math.round(zoom * 100)}%</Button>
                  <Button id={I("html-zoom-in")} size="icon-xs" variant="ghost" disabled={zoom >= 2} aria-label={t("Zoom in")} title={t("Zoom in")} onClick={() => setZoom((z) => Math.min(2, Math.round(z * 10 + 1) / 10))}><ZoomIn /></Button>
                </>}
                {(MD.test(sel) || file.html || CSV.test(sel)) && <Button id={I("files-source")} size="icon-xs" variant="ghost" aria-pressed={source} aria-label={source ? t("Show rendered") : t("Show source")}
                  title={source ? t("Show rendered") : t("Show source")} onClick={() => setSource(!source)}>{source ? <Eye /> : <Code />}</Button>}
                <Button id={I("files-lock")} size="icon-xs" variant="ghost" aria-pressed={locked || busy} className="aria-pressed:bg-muted" disabled={busy}
                  aria-label={busy ? t("Read only while the agent works in this folder") : locked ? t("Unlock editing") : t("Lock: read only")}
                  title={busy ? t("Read only while the agent works in this folder") : locked ? t("Unlock editing") : t("Lock: read only")} onClick={() => setLocked(!locked)}>{locked || busy ? <Lock /> : <LockOpen />}</Button>
                <Button id={I("files-edit")} size="xs" variant="ghost" disabled={locked || busy} onClick={() => { setDraft(file.text!); onEdit?.() }}><Pencil />{t("Edit")}</Button>
              </>
            )}
            <Button id={I("files-copy-path")} size="icon-xs" variant="ghost" aria-label={t("Copy path")} title={t("Copy path")}
              onClick={() => copyText(shownPath(joinPath(cwd, sel)), t("Path"))}><Copy /></Button>
            <Button id={I("files-save-as")} size="icon-xs" variant="ghost" aria-label={t("Save a copy as…")} title={t("Save a copy as…")} onClick={async () => {
              // the core shows the save dialog itself: a page never names where a file goes
              invoke<string | null>("save_file_as", { root: cwd, path: sel }).then((dest) => { if (dest) toast.success(t("Saved a copy at {path}", { path: dest })) }, (e) => toastError(e, t("Could not save it")))
            }}><Download /></Button>
            <Button id={I("files-reveal")} size="icon-xs" variant="ghost" aria-label={t("Show in Finder")} title={t("Show in Finder")}
              onClick={() => invoke("reveal_file", { root: cwd, path: sel }).catch((e) => toastError(e, t("Could not open it")))}><FolderOpen /></Button>
            <OpenIn root={cwd} path={sel} id={I("open-in")} />
            <Button id={I("open-in-editor")} size="xs" variant="ghost" title={t("Open in the default app")}
              onClick={() => invoke("open_file", { root: cwd, path: sel }).catch((e) => toastError(e, t("Could not open it")))}><ExternalLink />{t("Open in editor")}</Button>
            <Button size="icon-xs" variant="ghost" aria-label={t("Close preview")} onClick={close}><X /></Button>
          </div>
          {changed && (
            <div id={I("file-changed-bar")} role="status" className="flex shrink-0 items-center gap-2 border-b bg-warning/10 px-2 py-1">
              <span className="min-w-0 flex-1">{draft !== null ? t("This file changed on disk. Reload drops your edit.") : t("This file changed on disk.")}</span>
              <Button id={I("file-reload")} size="xs" variant="outline" onClick={() => { setChanged(false); reload() }}>{t("Reload")}</Button>
            </div>
          )}
          {gone && (
            <div id={I("file-gone")} role="alert" className="flex shrink-0 items-center gap-2 border-b bg-destructive/10 px-2 py-1">
              <span className="min-w-0 flex-1">{t("This file was deleted on disk.")}</span>
              <Button id={I("file-gone-close")} size="xs" variant="ghost" onClick={close}>{t("Close")}</Button>
              <Button id={I("file-restore")} size="xs" variant="outline" onClick={restore}>{draft !== null ? t("Keep my edit") : t("Restore from the last commit")}</Button>
            </div>
          )}
          {DOC_SPEC.test(sel) && <DocSpecBar key={sel} id={I("doc-spec")} root={cwd} path={sel} onMade={(p) => pick(p)} />}
          <div id={I("preview")} ref={previewRef} hidden={gone} className="min-h-0 flex-1 overflow-auto bg-card">
            {!file && <p className="p-2 text-muted-foreground">{t("Loading…")}</p>}
            {file?.error && <p className="p-2 text-muted-foreground">{file.error.replace(/^./, (c) => c.toUpperCase())}</p>}
            {file?.pdf && <PdfView key={sel} root={cwd} path={sel} first={file.pdf} finding={find.open} onFindClose={find.close} I={I} />}
            {file?.office !== undefined && (
              // the document's own HTML (files.rs render_office): it may still point anywhere (a linked picture, an embedded
              // page), so it gets the HTML card's frame: no script, no origin of its own and no request
              <SandboxedHtml id={I("preview-office")} html={file.office} title={t("Rendered {path}", { path: sel })} className="h-full rounded-none border-0" />
            )}
            {(file?.poster || file?.video) && (
              <div className="flex flex-col items-center gap-2 p-3">
                {file.video
                  ? <video id={I("preview-video")} src={file.video} poster={file.poster} controls preload="metadata" aria-label={t("Video {path}", { path: sel })} className="max-h-[70%] max-w-full border bg-black" />
                  : <img id={I("preview-poster")} src={file.poster} alt={t("A frame of {path}", { path: sel })} className="max-h-[70%] max-w-full border bg-black" />}
                <Button id={I("video-open")} size="xs" variant="outline" onClick={() => invoke("open_file", { root: cwd, path: sel }).catch((e) => toastError(e, t("Could not open it")))}>
                  <ExternalLink />{t("Play in the default app")}</Button>
              </div>
            )}
            {draft === null && file?.text !== undefined && CSV.test(sel) && !source && (
              <table id={I("preview-table")} className="m-2 border-collapse text-xs">
                <tbody>{rowsOf(file.text, /\.tsv$/i.test(sel) ? "\t" : ",").map((r, i) => (
                  <tr key={i} className={cn("border-b", i === 0 && "bg-muted font-medium")}>{r.map((c, j) => <td key={j} className="border-r px-2 py-0.5 align-top whitespace-pre-wrap">{c}</td>)}</tr>
                ))}</tbody>
              </table>
            )}
            {file?.image && <img id={I("preview-image")} src={file.image} alt={sel} className="m-auto max-h-full max-w-full object-contain p-2" />}
            {draft !== null && <Editor id={I("files-editor")} text={draft} onChange={setDraft} onSave={() => save()} readOnly={busy} />}
            {draft === null && file?.html && !source && (
              <div className="h-full overflow-hidden bg-white">
                {/* an opaque origin: a repo's page shares no cookies or storage with the proxied dev servers on 127.0.0.1; no pop-ups, no top-level navigation; its dialogs go through dialogs.rs */}
                <iframe ref={htmlFrame} id={I("preview-html")} src={file.html} onLoad={landed} title={t("Rendered {path}", { path: sel })} sandbox="allow-scripts allow-forms allow-modals"
                  className="border-0" style={{ width: `${100 / zoom}%`, height: `${100 / zoom}%`, transform: `scale(${zoom})`, transformOrigin: "0 0" }} />
              </div>
            )}
            {draft === null && file?.text !== undefined && MD.test(sel) && !source && <div id={I("preview-md")} className="p-3 text-sm leading-relaxed"><Markdown text={file.text} /></div>}
            {draft === null && file?.text !== undefined && (!(MD.test(sel) || file.html || CSV.test(sel)) || source) && (
              <div className="relative flex min-w-max font-mono leading-5">
                {mark > 0 && <div id={I("preview-line-mark")} data-line={mark} aria-hidden className="preview-line-mark pointer-events-none absolute inset-x-0 h-5 bg-brand/15" style={{ top: `${(mark - 1) * 1.25}rem` }} />}
                <pre aria-hidden className="preview-lines sticky left-0 shrink-0 bg-card px-2 text-right text-muted-foreground/60 select-none">{lines.map((_, i) => i + 1).join("\n")}</pre>
                <pre className="preview-text pr-4">{lines.join("\n")}</pre>
              </div>
            )}
          </div>
        </div>
      )}
      <Dialog open={clash} onOpenChange={setClash}>
        <DialogContent id={I("files-clash")} className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{t("{path} changed on disk", { path: sel })}</DialogTitle>
            <DialogDescription>{t("Another program changed this file after you opened it. Reload shows its new content and drops your edit; Overwrite saves your edit over it.")}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setClash(false)}>{t("Keep editing")}</Button>
            <Button id={I("files-clash-reload")} variant="outline" onClick={reload}>{t("Reload")}</Button>
            <Button id={I("files-clash-overwrite")} onClick={() => save(true)}>{t("Overwrite")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
