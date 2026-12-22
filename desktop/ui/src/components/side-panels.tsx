import { createContext, lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react"
import { Bot, FileStack, FileText, FolderTree, GitPullRequest, Globe, MessagesSquare, PanelBottom, PanelRight, Plus, SquarePlus, SquareTerminal, X } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { ArtifactsPanel, relTo } from "@/components/artifacts-panel"
import { BrowserPanel, localUrl, usePorts } from "@/components/browser-panel"
import { FilesPanel } from "@/components/files-panel"
import { SubagentsPanel } from "@/components/subagents-panel"
import type { AgentRecord } from "@/components/transcript"
import { devUrlIn } from "@/lib/dev-url"
import { invoke, openUrl } from "@/lib/tauri"
import { t, tn } from "@/lib/i18n"
import { withKeys } from "@/lib/shortcuts"
import { toastError } from "@/lib/errors"
import { cn } from "@/lib/utils"
import type { Reviewer } from "@/views/pr-panels"
import { PrTile } from "@/views/reviews-view"

// xterm is big: it loads the first time a terminal opens
const TerminalPanel = lazy(() => import("@/components/terminal-panel"))

export type PanelId = "terminal" | "files" | "browser" | "artifacts" | "subagents"
/** A tab of the right pane: a panel, a file of a folder (root), the side chat or a pull request of a project (root).
 *  preview: a file opened by a single click, replaced by the next one until kept; agent: opened for you, not yet looked at. */
export type PaneTab = { id: string; kind: PanelId | "file" | "side" | "pr"; path?: string; root?: string; pr?: number; preview?: boolean; agent?: boolean
  line?: number; lineAt?: number }   // a file tab: the line asked for last, and when (the same line asked again scrolls again)
type Dock = "right" | "bottom"
type PanelState = { open: string | null; dock: Dock; size: number; tabs: PaneTab[] }  // open: the tab on screen; size: % of the area
type View = "runs" | "chat"

const KEY = "practorum.panels"
const DEFAULT: PanelState = { open: null, dock: "right", size: 40, tabs: [] }
// what a panel needs: a folder (the open run's or chat's, else the project's), the open run or chat itself, or nothing
const PANELS: { id: PanelId; label: string; icon: typeof Globe; needs?: "folder" | "owner" }[] = [
  { id: "terminal", label: "Terminal", icon: SquareTerminal, needs: "folder" },
  { id: "files", label: "Files", icon: FolderTree, needs: "folder" },
  { id: "browser", label: "Browser", icon: Globe },
  { id: "artifacts", label: "Artifacts", icon: FileStack, needs: "owner" },
  { id: "subagents", label: "Subagents", icon: Bot, needs: "owner" },
]
/** Whether panel `id` can show, with `cwd` the folder the panels work in and `owner` an open run or chat. */
export function panelReady(id: string, cwd: string, owner: boolean) {
  const n = PANELS.find((p) => p.id === id)?.needs
  return n === "owner" ? owner && !!cwd : n === "folder" ? !!cwd : true
}
/** What to do first to use a panel that cannot show yet. */
function panelWhy(id: PanelId, owner: boolean) {
  if (owner) return t("This chat has no folder to work in")
  if (id === "artifacts") return t("Open a run or a chat to see its artifacts")
  if (id === "subagents") return t("Open a run or a chat to see its subagents")
  return id === "terminal" ? t("Add a project to open a terminal") : t("Add a project to see its files")
}
export const PANEL_IDS = PANELS.map((p) => p.id as string)
const KINDS = PANEL_IDS
/** The open run or chat hands its records to the panels that read them (Artifacts, Subagents), under its key; a chat
 *  also says whether its agent's turn runs (the Files panel is read only then). */
export const PanelFeed = createContext<(key: string, records: AgentRecord[], running?: boolean) => void>(() => {})
/** Where the open chat's side chat draws as a pane tab (null: no pane here, it uses its own sheet); `on`: its tab is open. */
export const PaneSide = createContext<{ node: HTMLElement | null; on: boolean; open: (agent?: boolean) => void; close: () => void }>(
  { node: null, on: false, open: () => {}, close: () => {} })
const POPUP = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]'

/** The tab on screen is in the strip (a panel's tab is added when it opens) and no longer carries the agent's dot. */
function settle(s: PanelState): PanelState {
  let tabs = s.tabs
  if (s.open && !tabs.some((x) => x.id === s.open)) {
    if (!KINDS.includes(s.open)) return { ...s, open: null }
    tabs = [...tabs, { id: s.open, kind: s.open as PanelId }]
  }
  return { ...s, tabs: tabs.map((x) => (x.id === s.open && x.agent ? { ...x, agent: false } : x)) }
}

function load(): Record<View, PanelState> {
  let s: Partial<Record<View, Partial<PanelState>>> = {}
  try { s = JSON.parse(localStorage.getItem(KEY) || "{}") || {} } catch { /* fresh */ }
  // the side chat belongs to a chat on screen: its tab is not brought back
  const fix = (p?: Partial<PanelState>) => settle({ ...DEFAULT, ...p, tabs: (Array.isArray(p?.tabs) ? p.tabs : []).filter((x) => x && typeof x.id === "string"
    && (KINDS.includes(x.kind) || (x.kind === "file" && typeof x.path === "string") || (x.kind === "pr" && Number.isInteger(x.pr)))) })
  return { runs: fix(s.runs), chat: fix(s.chat) }
}

/** The pane's tabs, which is on screen, where and how big, remembered per view; ⌘J, ⌘⇧E and ⌘⇧B toggle the panels. */
/** `ready`: the ids of the panels that can show now, space separated (their shortcuts work). */
export function usePanels(view: View, ready: string) {
  const [all, setAll] = useState(load)
  const state = all[view]
  const change = useCallback((f: (s: PanelState) => Partial<PanelState>) => setAll((a) => {
    const n = { ...a, [view]: settle({ ...a[view], ...f(a[view]) }) }
    try { localStorage.setItem(KEY, JSON.stringify(n)) } catch { /* private window */ }
    return n
  }), [view])
  const set = useCallback((p: Partial<PanelState>) => change(() => p), [change])
  const toggle = useCallback((id: string) => change((s) => ({ open: s.open === id ? null : id })), [change])
  /** Show a tab (added after the others, or in place of the preview tab when `pin` is false); `show` false: only add it. */
  const openTab = useCallback((tab: PaneTab, pin = true, show = true) => change((s) => {
    if (s.tabs.some((x) => x.id === tab.id))
      return { open: show ? tab.id : s.open, tabs: s.tabs.map((x) => (x.id === tab.id ? { ...x, preview: x.preview && !pin, agent: x.agent || tab.agent, ...(tab.lineAt ? { line: tab.line, lineAt: tab.lineAt } : {}) } : x)) }
    const n = { ...tab, preview: !pin }, at = pin ? -1 : s.tabs.findIndex((x) => x.preview)
    return { open: show ? tab.id : s.open, tabs: at >= 0 ? s.tabs.map((x, i) => (i === at ? n : x)) : [...s.tabs, n] }
  }), [change])
  /** Keep the tabs `keep` says; the one on screen goes to its left neighbour when it closes. */
  const keepTabs = useCallback((keep: (x: PaneTab, i: number, all: PaneTab[]) => boolean) => change((s) => {
    const tabs = s.tabs.filter((x, i) => keep(x, i, s.tabs))
    if (tabs.some((x) => x.id === s.open) || !s.open) return { tabs }
    const at = s.tabs.findIndex((x) => x.id === s.open), left = s.tabs.slice(0, at).reverse().find((x) => tabs.includes(x))
    return { tabs, open: (left || tabs[0])?.id ?? null }
  }), [change])
  const close = useCallback((id: string) => keepTabs((x) => x.id !== id), [keepTabs])
  const pin = useCallback((id: string) => change((s) => ({ tabs: s.tabs.map((x) => (x.id === id ? { ...x, preview: false } : x)) })), [change])
  const move = useCallback((id: string, to: string) => change((s) => {
    const from = s.tabs.find((x) => x.id === id), rest = s.tabs.filter((x) => x.id !== id), at = rest.findIndex((x) => x.id === to)
    if (!from || at < 0) return {}
    const i = s.tabs.findIndex((x) => x.id === id) <= s.tabs.findIndex((x) => x.id === to) ? at + 1 : at   // dropped on a tab: it takes that place
    return { tabs: [...rest.slice(0, i), from, ...rest.slice(i)] }
  }), [change])
  useEffect(() => {
    if (!ready) return
    const h = (e: KeyboardEvent) => {
      if (!e.metaKey || e.ctrlKey || e.altKey || document.querySelector(POPUP)) return   // ⌘ only: ⌃J and ⌃⇧E edit text
      const k = e.key.toLowerCase()
      const id = !e.shiftKey && k === "j" ? "terminal" : e.shiftKey && k === "e" ? "files" : e.shiftKey && k === "b" ? "browser" : null
      if (id && ready.split(" ").includes(id)) { e.preventDefault(); toggle(id) }
    }
    addEventListener("keydown", h); return () => removeEventListener("keydown", h)
  }, [ready, toggle])
  return { state, set, toggle, openTab, close, keepTabs, pin, move }
}
type Panels = ReturnType<typeof usePanels>

/** The header's panel buttons; one that cannot show yet stays in place, dimmed, and its tooltip says what to do first. */
export function PanelButtons({ panels, cwd, owner }: { panels: Panels; cwd: string; owner: boolean }) {
  const ports = usePorts(true).length   // the dev servers running on this Mac, on the Browser button
  return (
    <div className="ml-2 flex shrink-0 items-center gap-0.5" role="group" aria-label={t("Side panels")}>
      {PANELS.map((p) => {
        const off = !panelReady(p.id, cwd, owner), why = off ? panelWhy(p.id, owner) : ""
        const count = p.id === "browser" ? ports : 0
        const label = withKeys(t(p.label), p.id) + (count ? ", " + tn(count, "{n} dev server running", "{n} dev servers running") : "")
        return (
        // aria-disabled, not disabled: a disabled button gets no hover or focus, so its tooltip would never show
        <Button key={p.id} id={"panel-" + p.id} size="icon-sm" variant="ghost" aria-disabled={off || undefined} data-why={why || undefined}
          aria-pressed={!off && panels.state.open === p.id} aria-label={off ? `${t(p.label)}: ${why}` : label}
          title={off ? why : label}
          className="relative aria-pressed:bg-muted aria-pressed:text-foreground text-muted-foreground aria-disabled:cursor-default aria-disabled:opacity-45 aria-disabled:hover:bg-transparent"
          onClick={() => { if (!off) panels.toggle(p.id) }}>
          <p.icon />
          {count > 0 && <span aria-hidden className="port-count absolute -top-0.5 -right-0.5 min-w-3.5 rounded-full bg-brand px-0.5 text-center text-micro leading-3.5 font-semibold text-background tabular-nums">{count}</span>}
        </Button>
      ) })}
    </div>
  )
}

/** A pull request tab's project, reviewer and fix action (App's own). */
export type PanePr = { repo: string; reviewer: Reviewer; home: string; onFix: (cwd: string, brief: string) => Promise<void> }
const MOUNTED_FILES = 5   // file tabs that keep their view (and an edit) while another tab shows

/** The terminal slots of `cwd` whose shells a reload of the page left running (terminal-panel.tsx keeps their ids). */
function leftSlots(cwd: string): number[] {
  const p = `practorum.pty:${cwd}:`, n: number[] = []
  try { for (let i = 0; i < sessionStorage.length; i++) { const k = sessionStorage.key(i); if (k?.startsWith(p)) n.push(Number(k.slice(p.length))) } } catch { /* private window */ }
  return n.filter((x) => Number.isInteger(x) && x > 0).sort((a, b) => a - b)
}
const slotsOf = (cwd: string) => { const s = leftSlots(cwd); return s.length ? s : [1] }
// the core closes the shells an earlier page left that no panel of this one takes back soon (pty.rs page_loaded)
invoke("pty_page_loaded").catch(() => {})

/** The view beside (or above) the pane, with a handle to resize it; the pane holds its tabs in a strip. */
export function PanelArea({ panels, cwd, feedKey = "", pr, children }: { panels: Panels; cwd: string; feedKey?: string; pr?: PanePr; children: React.ReactNode }) {
  const { state, set, openTab, close, keepTabs, pin, move } = panels
  const [feed, setFeed] = useState<{ key: string; records: AgentRecord[]; running: boolean }>({ key: "", records: [], running: false })
  const publish = useCallback((key: string, records: AgentRecord[], running = false) =>
    setFeed((f) => (f.key === key && f.records === records && f.running === running ? f : { key, records, running })), [])
  const records = feed.key && feed.key === feedKey ? feed.records : [], busy = !!feed.key && feed.key === feedKey && feed.running
  // a dev server the agent's shell started: the Browser panel suggests it, like one the terminal started
  const agentUrl = useMemo(() => devUrlIn(records), [records]), agentServed = useMemo(() => devUrlIn(records, true), [records])
  const area = useRef<HTMLDivElement>(null)
  // panels stay mounted (the shell keeps running) while another view or panel is on screen
  // a view whose shells a reload left mounts its terminals at once, hidden, so they are taken back
  const [home, setHome] = useState(cwd), [seen, setSeen] = useState<Set<PanelId>>(() => new Set(leftSlots(cwd).length ? ["terminal"] : []))
  // terminal tabs, each its own shell, per folder: after a reload, the ones still running come back. A folder whose
  // terminal was used keeps its shells (a dev server in one keeps running) while another folder is on screen.
  const [termsOf, setTermsOf] = useState<Record<string, number[]>>(() => ({ [cwd]: slotsOf(cwd) }))
  const [termOf, setTermOf] = useState<Record<string, number>>({}), [devUrl, setDevUrl] = useState("")
  const terms = termsOf[home] || [1], term = termOf[home] ?? terms[0]
  const setTerms = (l: number[]) => setTermsOf((m) => ({ ...m, [home]: l })), setTerm = (n: number) => setTermOf((m) => ({ ...m, [home]: n }))
  const [used, setUsed] = useState<string[]>([])
  const newTerm = () => { const n = Math.max(0, ...terms) + 1; setTerms([...terms, n]); setTerm(n) }
  const closeTerm = (n: number) => {
    const rest = terms.filter((x) => x !== n)
    if (!rest.length) { setTerms([n + 1]); setTerm(n + 1); return }  // the last one closed: a fresh shell takes its place
    setTerms(rest); if (term === n) setTerm(rest[Math.max(0, terms.indexOf(n) - 1)])
  }
  useEffect(() => { if (agentUrl) setDevUrl(agentUrl) }, [agentUrl])
  const [pageGo, setPageGo] = useState<{ url: string; n: number }>()
  // a new dev-server address the agent's shell gave during a turn: the Browser panel opens it as the agent's tab, once
  // per address of the chat (the addresses already in the chat when it opens are only suggested)
  const [agentGo, setAgentGo] = useState<{ url: string; n: number }>(), auto = useRef({ key: "", seen: new Set<string>() })
  useEffect(() => {
    if (!feedKey || feed.key !== feedKey) return
    if (auto.current.key !== feedKey) { auto.current = { key: feedKey, seen: new Set(agentServed ? [agentServed] : []) }; return }
    if (!agentServed || auto.current.seen.has(agentServed)) return
    auto.current.seen.add(agentServed)   // also between turns: an address that came as a turn ended never opens at the next
    if (!busy || !localUrl(agentServed)?.local) return
    set({ open: "browser" }); setAgentGo({ url: agentServed, n: Date.now() })
  }, [feedKey, feed.key, agentServed, busy, set])
  /** A file of this folder in a tab of its own: a preview (replaced by the next) unless `keep`. */
  const openFile = useCallback((rel: string, keep: boolean, line?: number) =>
    openTab({ id: `file:${home}:${rel}`, kind: "file", path: rel, root: home, ...(line ? { line, lineAt: Date.now() } : {}) }, keep), [home, openTab])
  // a file path, local address or pull request in a reply: show it here (files inside this folder only), or reveal / open the file
  useEffect(() => {
    const h = (e: Event) => {
      const d = (e as CustomEvent<{ path?: string; line?: number; url?: string; prUrl?: string; act?: "reveal" | "open"; taken: boolean }>).detail
      if (d.taken || !cwd) return   // no pane on screen: the caller opens it its own way (the browser, the default app)
      if (d.prUrl) {   // a pull request of this project's repo (the core checks the link) opens as a tab; another opens in the browser
        if (!pr?.repo) return
        const repo = pr.repo, url = d.prUrl
        d.taken = true
        invoke<number>("pr_from_link", { repo, url }).then((n) => openTab({ id: `pr:${repo}#${n}`, kind: "pr", root: repo, pr: n }), () => openUrl(url))
        return
      }
      if (d.url) {
        const r = localUrl(d.url)
        if (!r?.local) return
        set({ open: "browser" }); setPageGo({ url: r.url, n: Date.now() }); d.taken = true
        return
      }
      const rel = d.path && home ? relTo(d.path, home) : null
      if (!rel || rel.split("/").includes("..")) return
      d.taken = true
      if (d.act) invoke(d.act === "reveal" ? "reveal_file" : "open_file", { root: home, path: rel }).catch((err) => toastError(err, t("Could not open it")))
      else openFile(rel, false, d.line)
    }
    addEventListener("practorum:open-in-panel", h); return () => removeEventListener("practorum:open-in-panel", h)
  }, [home, cwd, set, openTab, openFile, pr?.repo])
  useEffect(() => {   // a view asks for one panel (the chat's session card: Artifacts)
    const h = (e: Event) => set({ open: (e as CustomEvent<PanelId>).detail })
    addEventListener("practorum:open-panel", h); return () => removeEventListener("practorum:open-panel", h)
  }, [set])
  // the side chat's tab: the chat on screen draws into this node (side-chat.tsx); opened by /btw, closed here or there
  const [sideNode, setSideNode] = useState<HTMLElement | null>(null)
  const side = useMemo(() => ({ node: cwd ? sideNode : null, on: state.tabs.some((x) => x.kind === "side"),
    open: (agent = false) => openTab({ id: "side", kind: "side", agent }, true, !agent), close: () => close("side") }), [cwd, sideNode, state.tabs, openTab, close])
  if (cwd && cwd !== home) {
    setHome(cwd)
    if (!termsOf[cwd]) setTermsOf((m) => ({ ...m, [cwd]: slotsOf(cwd) }))
    if (leftSlots(cwd).length && !seen.has("terminal")) setSeen(new Set(seen).add("terminal"))
  }
  // the strip: this folder's tabs (a file or pull request of another folder waits for its own)
  const tabs = state.tabs.filter((x) => (x.kind !== "file" && x.kind !== "pr") || x.root === (x.kind === "pr" ? pr?.repo : home))
  const cur = tabs.find((x) => x.id === state.open), kind = cur?.kind
  const owner = !!feedKey, ready = !!kind && (KINDS.includes(kind) ? panelReady(kind, cwd, owner) : !!cwd)
  if (kind && KINDS.includes(kind) && ready && !seen.has(kind as PanelId)) setSeen(new Set(seen).add(kind as PanelId))
  if (kind === "terminal" && cwd && home && !used.includes(home)) setUsed([...used, home])
  // file tabs last shown, newest first: the few newest keep their view (and an edit in it)
  const [recent, setRecent] = useState<string[]>([])
  if (kind === "file" && recent[0] !== cur!.id) setRecent([cur!.id, ...recent.filter((id) => id !== cur!.id)].slice(0, MOUNTED_FILES))
  // file tabs with an unsaved edit (their FilesPanel says so): never unmounted, not on another view or folder either
  // (they stay mounted, hidden, until it is back), and closing one asks first
  const [edited, setEdited] = useState<PaneTab[]>([]), dirty = new Set(edited.map((x) => x.id))
  const markDirty = useCallback((x: PaneTab, d: boolean) => setEdited((l) => (l.some((y) => y.id === x.id) === d ? l : d ? [...l, x] : l.filter((y) => y.id !== x.id))), [])
  type Keep = Parameters<typeof keepTabs>[0]
  const [ask, setAsk] = useState<{ keep: Keep; names: string[] } | null>(null)
  const closeTabs = (keep: Keep) => {
    const lost = state.tabs.filter((x, i, all) => !keep(x, i, all) && dirty.has(x.id))
    if (lost.length) setAsk({ keep, names: lost.map((x) => x.path || x.id) }); else keepTabs(keep)
  }
  const show = ready, right = state.dock === "right"
  const [menuFor, setMenuFor] = useState<string | null>(null), drag = useRef<string | null>(null)

  const resize = (e: React.PointerEvent) => {
    const r = area.current!.getBoundingClientRect()
    const pct = right ? ((r.right - e.clientX) / r.width) * 100 : ((r.bottom - e.clientY) / r.height) * 100
    set({ size: Math.round(Math.min(80, Math.max(15, pct))) })
  }
  const info = (x: PaneTab) => {
    const p = PANELS.find((q) => q.id === x.kind)
    if (p) return { icon: p.icon, label: t(p.label) }
    if (x.kind === "file") return { icon: FileText, label: x.path!.split("/").pop() || x.path! }
    if (x.kind === "side") return { icon: MessagesSquare, label: t("Side chat") }
    return { icon: GitPullRequest, label: `#${x.pr}` }
  }
  const cycle = (d: number) => { const i = tabs.findIndex((x) => x.id === state.open); if (tabs.length) set({ open: tabs[(i + d + tabs.length) % tabs.length].id }) }

  return (
    <div ref={area} className={cn("flex min-h-0 min-w-0 flex-1", right ? "flex-row" : "flex-col")}>
      <div className="flex min-h-0 min-w-0 flex-1 flex-col"><PanelFeed.Provider value={publish}><PaneSide.Provider value={side}>{children}</PaneSide.Provider></PanelFeed.Provider></div>
      <div role="separator" aria-orientation={right ? "vertical" : "horizontal"} aria-label={t("Resize the panel")} tabIndex={0} hidden={!show}
        aria-valuenow={state.size} aria-valuemin={15} aria-valuemax={80}
        className={cn("relative z-10 shrink-0 touch-none bg-border outline-none after:absolute after:content-[''] hover:bg-ring focus-visible:bg-ring",
          right ? "w-px cursor-col-resize after:inset-y-0 after:-inset-x-1" : "h-px cursor-row-resize after:inset-x-0 after:-inset-y-1")}
        onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
        onPointerMove={(e) => { if (e.currentTarget.hasPointerCapture(e.pointerId)) resize(e) }}
        onKeyDown={(e) => {
          const d = { ArrowLeft: 2, ArrowUp: 2, ArrowRight: -2, ArrowDown: -2 }[e.key]
          if (d) { e.preventDefault(); set({ size: Math.min(80, Math.max(15, state.size + d)) }) }
        }} />
      <aside id="side-panel" data-panel={kind === "file" ? "files" : kind || undefined} hidden={!show} aria-label={cur && info(cur).label} title={home}
        style={{ flexBasis: state.size + "%" }} className="flex min-h-0 min-w-0 shrink-0 grow-0 flex-col bg-background animate-in fade-in-0 duration-200 ease-out"
        onKeyDown={(e) => { if (e.ctrlKey && !e.metaKey && !e.altKey && e.key === "Tab") { e.preventDefault(); cycle(e.shiftKey ? -1 : 1) } }}>
        <header className="flex h-9 shrink-0 items-center gap-1 border-b px-1 text-xs">
          <div role="group" aria-label={t("Pane tabs")} className="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto">
            {tabs.map((x, i) => { const { icon: Icon, label } = info(x); return (
              <div key={x.id} data-tab={x.id} data-preview={!!x.preview} data-agent={!!x.agent} draggable
                className={cn("pane-tab relative flex h-7 max-w-44 shrink-0 items-center rounded-md", x.id === state.open ? "bg-muted text-foreground" : "text-muted-foreground hover:text-foreground")}
                onDragStart={(e) => { drag.current = x.id; e.dataTransfer.effectAllowed = "move" }}
                onDragOver={(e) => { if (drag.current && drag.current !== x.id) e.preventDefault() }}
                onDrop={(e) => { e.preventDefault(); if (drag.current) move(drag.current, x.id); drag.current = null }}
                onContextMenu={(e) => { e.preventDefault(); setMenuFor(x.id) }}>
                <button aria-pressed={x.id === state.open} title={x.kind === "file" ? x.path : label}
                  className={cn("flex min-w-0 items-center gap-1.5 px-2 outline-none focus-visible:ring-2 focus-visible:ring-ring/50", x.preview && "italic")}
                  onClick={() => set({ open: x.id })} onDoubleClick={() => pin(x.id)}
                  onKeyDown={(e) => { const d = { ArrowLeft: -1, ArrowRight: 1 }[e.key]; if (d) { e.preventDefault(); set({ open: tabs[(i + d + tabs.length) % tabs.length].id }) } }}>
                  <Icon className="size-3.5 shrink-0" /><span className="truncate">{label}</span>
                  {x.agent && <span className="pane-dot size-1.5 shrink-0 rounded-full bg-brand" aria-label={t("New")} />}
                  {dirty.has(x.id) && <span role="img" className="pane-unsaved shrink-0 text-micro" aria-label={t("Unsaved edit")}>●</span>}
                </button>
                <Button size="icon-xs" variant="ghost" aria-label={t("Close {name}", { name: label })} className="pane-tab-close size-5" onClick={() => closeTabs((y) => y.id !== x.id)}><X /></Button>
                {menuFor === x.id && <DropdownMenu open onOpenChange={(o) => { if (!o) setMenuFor(null) }}>
                  <DropdownMenuTrigger render={<span aria-hidden tabIndex={-1} className="pointer-events-none absolute inset-0" />} />
                  <DropdownMenuContent align="start" className="w-44">
                    <DropdownMenuItem data-act="close" onClick={() => closeTabs((y) => y.id !== x.id)}>{t("Close")}</DropdownMenuItem>
                    <DropdownMenuItem data-act="others" onClick={() => closeTabs((y) => y.id === x.id)}>{t("Close others")}</DropdownMenuItem>
                    <DropdownMenuItem data-act="right" onClick={() => closeTabs((_, j, all) => j <= all.findIndex((y) => y.id === x.id))}>{t("Close to the right")}</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>}
              </div>
            ) })}
            <DropdownMenu>
              <DropdownMenuTrigger render={<Button id="pane-add" size="icon-xs" variant="ghost" aria-label={t("Open a panel")} title={t("Open a panel")}><Plus /></Button>} />
              <DropdownMenuContent align="start" className="w-44">
                {PANELS.filter((p) => panelReady(p.id, cwd, owner)).map((p) => <DropdownMenuItem key={p.id} data-open={p.id} onClick={() => set({ open: p.id })}><p.icon />{t(p.label)}</DropdownMenuItem>)}
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
          {kind === "terminal" && (
            <Button id="term-new" size="icon-xs" variant="ghost" aria-label={t("New terminal")} title={t("New terminal")} onClick={newTerm}><SquarePlus /></Button>
          )}
          <Button id="panel-dock" size="icon-xs" variant="ghost" aria-label={right ? t("Move below") : t("Move to the right")} title={right ? t("Move below") : t("Move to the right")}
            onClick={() => set({ dock: right ? "bottom" : "right" })}>{right ? <PanelBottom /> : <PanelRight />}</Button>
          <Button id="panel-close" size="icon-xs" variant="ghost" aria-label={t("Close panel")} title={t("Close panel")} onClick={() => set({ open: null })}><X /></Button>
        </header>
        <div className="relative min-h-0 flex-1">
          {seen.has("terminal") && home && (
            <div className="absolute inset-0 flex flex-col" hidden={kind !== "terminal"}>
              {terms.length > 1 && (
                <div role="group" aria-label={t("Terminals")} className="flex h-7 shrink-0 items-center gap-0.5 overflow-x-auto border-b px-1">
                  {terms.map((n, i) => (
                    <div key={n} className={cn("term-tab flex h-6 items-center rounded-md text-xs", n === term ? "bg-muted text-foreground" : "text-muted-foreground")}>
                      <button aria-pressed={n === term} className="px-2"
                        onClick={() => setTerm(n)}
                        onKeyDown={(e) => { const d = { ArrowLeft: -1, ArrowRight: 1 }[e.key]; if (d) { e.preventDefault(); setTerm(terms[(i + d + terms.length) % terms.length]) } }}>
                        {t("Terminal {n}", { n: i + 1 })}
                      </button>
                      <Button size="icon-xs" variant="ghost" aria-label={t("Close terminal {n}", { n: i + 1 })} className="size-5" onClick={() => closeTerm(n)}><X /></Button>
                    </div>
                  ))}
                </div>
              )}
              <div className="relative min-h-0 flex-1">
                {[home, ...used.filter((h) => h !== home)].flatMap((h) => (termsOf[h] || []).map((n) => {
                  const on = h === home && n === term
                  return (
                    <div key={h + ":" + n} className="absolute inset-0" hidden={!on}>
                      <Suspense fallback={<p className="p-3 text-xs text-muted-foreground">{t("Loading terminal…")}</p>}>
                        <TerminalPanel cwd={h} slot={n} active={on} visible={show && kind === "terminal" && on} onUrl={setDevUrl} />
                      </Suspense>
                    </div>
                  )
                }))}
              </div>
            </div>
          )}
          {seen.has("files") && home && (
            <div className="absolute inset-0" hidden={kind !== "files"}><FilesPanel key={home} cwd={home} busy={busy} active={kind === "files"} onKeep={(rel) => openFile(rel, true)} /></div>
          )}
          {home && [...tabs.filter((x) => x.kind === "file" && (x.id === cur?.id || recent.includes(x.id) || dirty.has(x.id))),
                    ...edited.filter((x) => !tabs.some((y) => y.id === x.id))].map((x) => (
            <div key={x.id} className="file-tab absolute inset-0" hidden={x.id !== cur?.id}>
              <FilesPanel cwd={x.root || home} file={x.path} line={x.line ? { n: x.line, at: x.lineAt || 0 } : undefined} busy={busy} active={x.id === cur?.id} onEdit={() => pin(x.id)} onClose={() => close(x.id)} onDirty={(d) => markDirty(x, d)} />
            </div>
          ))}
          {show && kind === "artifacts" && <div className="absolute inset-0"><ArtifactsPanel records={records} root={home} /></div>}
          {show && kind === "subagents" && <div className="absolute inset-0"><SubagentsPanel records={records} chat={feedKey.startsWith("chat:") ? feedKey.slice(5) : undefined} /></div>}
          {seen.has("browser") && (
            <div className="absolute inset-0" hidden={kind !== "browser"}><BrowserPanel suggested={devUrl} goto={pageGo} agentGo={agentGo} visible={show && kind === "browser"} chat={feedKey.startsWith("chat:") ? feedKey.slice(5) : undefined} /></div>
          )}
          <div ref={setSideNode} className="absolute inset-0" hidden={kind !== "side"} />
          {show && kind === "pr" && pr && (
            <div className="absolute inset-0 overflow-hidden">
              <PrTile key={cur!.id} repo={pr.repo} number={cur!.pr!} reviewer={pr.reviewer} home={pr.home} onFix={pr.onFix} handle={null} onClose={() => close(cur!.id)}
                onOpen={(n) => openTab({ id: `pr:${pr.repo}#${n}`, kind: "pr", root: pr.repo, pr: n })} />
            </div>
          )}
        </div>
      </aside>
      <Dialog open={!!ask} onOpenChange={(o) => { if (!o) setAsk(null) }}>
        <DialogContent id="tab-discard" className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{tn(ask?.names.length || 1, "Close {n} tab with an unsaved edit?", "Close {n} tabs with unsaved edits?")}</DialogTitle>
            <DialogDescription>{t("Your edit of {names} is lost.", { names: ask?.names.join(", ") || "" })}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button id="tab-discard-cancel" variant="outline" onClick={() => setAsk(null)}>{t("Keep editing")}</Button>
            <Button id="tab-discard-ok" variant="destructive" onClick={() => { if (ask) keepTabs(ask.keep); setAsk(null) }}>{t("Close without saving")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
