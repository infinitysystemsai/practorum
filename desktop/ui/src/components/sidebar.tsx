import { useEffect, useRef, useState } from "react"
import { AlarmClock, AlarmClockOff, AppWindow, Archive, ArchiveRestore, ArrowDown, ArrowUp, BookOpen, Bookmark, Bug, ChartColumn, Check, ChevronDown, ChevronsUpDown, Clock, Eye, EyeOff, Flag, Columns2, Ellipsis, FolderGit2, FolderPlus, GitFork, GitPullRequest, Inbox, Link2, ListChecks, ListTree, Mail, MessagesSquare, Pencil, Pin, PinOff, Plug, Plus, Rocket, RotateCcw, Rows3, Search, Settings, SlidersHorizontal, Star, Timer, Trash2, Undo2, Waypoints, Workflow, X, Zap } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuRadioGroup, DropdownMenuRadioItem,
  DropdownMenuSeparator, DropdownMenuShortcut, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import { Kbd } from "@/components/ui/kbd"
import { Progress } from "@/components/ui/progress"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { SkeletonRows } from "@/components/ui/skeleton"
import { StatusDot, statusText } from "@/components/status"
import { UpdateButton } from "@/components/update-badge"
import { HelpMenu } from "@/components/help-menu"
import { BulkBar, offerUndo } from "@/components/bulk-bar"
import { SyncedRuns } from "@/components/synced-run"
import { DeleteRunDialog } from "@/components/delete-run"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { locale, t } from "@/lib/i18n"
import { age, base, isLive, runName, shownPath } from "@/lib/format"
import { snoozeTimes, useOrganize } from "@/lib/organize"
import type { ListLook } from "@/lib/settings"
import { keysOf, shortcutOn } from "@/lib/shortcuts"
import { toast } from "sonner"
import { invoke, pickFolder, type ChatHit, type ChatSummary, type InboxItem, type Project, type RunSummary, type Target } from "@/lib/tauri"
import { RowPr } from "@/components/pr-chip"
import { MAC } from "@/lib/platform"
import { cn } from "@/lib/utils"
import { toastError, errorText } from "@/lib/errors"
import { useConfirm } from "@/components/confirm-dialog"

export type Mode = "inbox" | "runs" | "chat" | "tracks" | "sessions" | "reviews" | "automations" | "stats" | "settings" | "readiness" | "wiki"

function RailButton({ icon: Icon, label, active, onClick, mode, badge, wide, ...rest }: { icon: typeof Workflow; label: string; active?: boolean; onClick: () => void; mode?: string; badge?: number; wide?: boolean }
  & Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "onClick">) {
  const unread = badge ? t("{label}, {n} unread", { label: t(label), n: badge }) : ""
  const count = !!badge && <span id="inbox-count" aria-hidden={wide || undefined}
    className={cn("flex h-4 min-w-4 items-center justify-center rounded-full bg-brand px-1 text-micro font-semibold text-background tabular-nums",
      wide ? "pointer-events-none absolute top-2 right-2" : "absolute -top-0.5 -right-0.5")}>{badge! > 99 ? "99+" : badge}</span>
  const b = (
    // labeled, the name is the visible label and the unread count its description (the count sits outside the button)
    <button {...rest} onClick={onClick} aria-label={wide || !unread ? t(label) : unread} aria-pressed={active} data-mode={mode}
      aria-describedby={[rest["aria-describedby"], wide && unread ? "inbox-unread" : ""].filter(Boolean).join(" ") || undefined}
      className={cn("mtab relative flex shrink-0 items-center rounded-md text-muted-foreground transition-colors hover:bg-sidebar-accent hover:text-foreground",
        wide ? "h-8 w-full gap-2.5 px-2 text-body" : "size-9 justify-center", active && "bg-sidebar-accent font-medium text-foreground")}>
      <Icon className={wide ? "size-4 shrink-0" : "size-[18px]"} strokeWidth={1.75} />
      {wide && <span className="flex-1 truncate text-left">{t(label)}</span>}
      {!wide && count}
    </button>
  )
  if (wide) return <div className="relative">{b}{count}{unread && <span id="inbox-unread" className="sr-only">{unread}</span>}</div>
  return (
    <Tooltip>
      <TooltipTrigger render={b} />
      <TooltipContent side="right">{t(label)}</TooltipContent>
    </Tooltip>
  )
}

// the sidebar's places, in their default order; the user can drag them or move them with ⌥⇧↑ / ⌥⇧↓ within their group
const RAIL: { id: string; icon: typeof Workflow; label: string }[] = [
  { id: "inbox", icon: Inbox, label: "Inbox" }, { id: "runs", icon: Workflow, label: "Runs" }, { id: "chat", icon: MessagesSquare, label: "Chats" },
  { id: "tracks", icon: Waypoints, label: "Tracks" }, { id: "sessions", icon: Rows3, label: "All runs and chats" },
  { id: "reviews", icon: GitPullRequest, label: "Reviews" }, { id: "readiness", icon: ListChecks, label: "Readiness" }, { id: "stats", icon: ChartColumn, label: "Stats" },
  { id: "automations", icon: Timer, label: "Automations" }, { id: "connectors", icon: Plug, label: "Connectors" }, { id: "wiki", icon: BookOpen, label: "Wiki" },
]
// the places in groups: the daily work first, then checking it, then the tools around it
const GROUPS: { label?: string; ids: string[] }[] = [
  { ids: ["inbox", "runs", "chat", "tracks", "sessions"] },
  { label: "Quality", ids: ["reviews", "readiness", "stats"] },
  { label: "Tools", ids: ["automations", "connectors", "wiki"] },
]
const SIDEBAR_WIDTH = { min: 208, max: 400, initial: 256 }
const RAIL_DRAG = "text/x-practorum-rail"
const HOLD = MAC ? "Control" : "Alt"   // held, it shows the rows' numbers
const RECENT = 3   // items a section shows under its row when it is not the open one
/** The rail's ids in the saved order; ids it does not know are dropped, new ones keep their default place at the end. */
export const railOrder = (saved?: string[]) => {
  const known = (saved || []).filter((id) => RAIL.some((r) => r.id === id))
  return [...new Set([...known, ...RAIL.map((r) => r.id)])]
}

export type Track = { id: string; name: string; archived?: boolean; repo?: string; created?: number }
export type Recent = { key: string; label: string; status?: string; open: () => void }

/** One labeled sidebar: New, then every place in the user's order. Runs, Chats and Tracks show their recent items
 *  under their row, and the open one of Runs and Chats its whole list. Folded (⌘\ or ⌘B) it is a narrow rail of icons. */
export function Sidebar({ mode, setMode, openConnectors, unread, order, onReorder, hidden = [], onHide, collapsed, switcher, onNew, onSearch, recent, list, docked, full, controls, width = SIDEBAR_WIDTH.initial, onWidth }: {
  mode: Mode; setMode: (m: Mode) => void; openConnectors: () => void; unread: number
  width?: number; onWidth?: (w: number) => void   // the open sidebar's width in px, dragged at its edge
  order?: string[]; onReorder: (order: string[]) => void; collapsed: boolean
  hidden?: string[]; onHide: (hidden: string[]) => void   // places kept under More (the palette still reaches them)
  switcher: React.ReactNode; onNew: (kind: "run" | "chat") => void; onSearch: () => void
  recent: Partial<Record<string, Recent[]>>   // per section id
  list: React.ReactNode   // the open section's whole list (runs or chats)
  full?: boolean   // the window is in full screen: no traffic lights
  controls?: React.ReactNode   // back, forward and the sidebar button, after the traffic lights
  docked?: React.ReactNode   // shown above the footer while the sidebar is wide (the next setup step)
}) {
  // folded, the sidebar slides away whole; its title-bar buttons then sit in the page's header (App)
  const all = railOrder(order), wide = true
  const ids = all.filter((id) => !hidden.includes(id)), more = all.filter((id) => hidden.includes(id))
  const { org } = useOrganize(), archived = new Set(org.archived.map((sp) => "run:" + sp))
  const [said, setSaid] = useState(""), [menuFor, setMenuFor] = useState<string | null>(null)   // the place a right click opened a menu for
  const groups = GROUPS.map((g) => ({ ...g, ids: ids.filter((id) => g.ids.includes(id)) }))
  const groupOf = (id: string) => groups.findIndex((g) => g.ids.includes(id))
  // a move among the places shown in the place's group; the hidden ones keep their order after them
  const move = (id: string, to: number) => {
    const g = groups[groupOf(id)], rest = g.ids.filter((x) => x !== id), at = Math.max(0, Math.min(rest.length, to))
    onReorder([...groups.flatMap((x) => (x === g ? [...rest.slice(0, at), id, ...rest.slice(at)] : x.ids)), ...more])
    setSaid(t("{name} moved to place {n} of {total}", { name: t(RAIL.find((r) => r.id === id)?.label || ""), n: at + 1, total: g.ids.length }))
  }
  // folded, the content stays only while the sidebar slides away, then leaves the page (no second #repo or list)
  const [gone, setGone] = useState(collapsed), [shut, setShut] = useState<string | null>(null)   // the open Runs or Chats list a second click closed
  useEffect(() => {
    if (!collapsed) { setGone(false); return }
    const id = setTimeout(() => setGone(true), 220); return () => clearTimeout(id)
  }, [collapsed])
  const [dragging, setDragging] = useState(false), newGroup = useRef<HTMLDivElement>(null)   // the New menu opens under the whole split button
  const clampWidth = (w: number) => Math.round(Math.max(SIDEBAR_WIDTH.min, Math.min(SIDEBAR_WIDTH.max, w)))
  const startResize = (e: React.PointerEvent) => {
    e.preventDefault(); setDragging(true)
    const x0 = e.clientX, w0 = width, el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const step = (ev: PointerEvent) => onWidth?.(clampWidth(w0 + ev.clientX - x0))
    const end = () => { setDragging(false); el.removeEventListener("pointermove", step); el.removeEventListener("pointerup", end); el.removeEventListener("pointercancel", end) }
    el.addEventListener("pointermove", step); el.addEventListener("pointerup", end); el.addEventListener("pointercancel", end)
  }
  const go = (id: string) => (id === "connectors" ? openConnectors() : setMode(id as Mode))
  const label = (id: string) => RAIL.find((x) => x.id === id)?.label || id
  const chat = mode === "chat"
  return (
    <nav id="sidebar" data-collapsed={collapsed || undefined} aria-label={t("Sections")} style={{ width: collapsed ? 0 : width }} inert={collapsed}
      className={cn("relative shrink-0 overflow-hidden bg-sidebar", !dragging && "transition-[width,visibility] duration-200 ease-out", collapsed ? "invisible" : "border-r")}>
      {(!collapsed || !gone) && <div className="flex h-full flex-col" style={{ width }}>
      {/* the window's title bar: the traffic lights sit at its left (tauri.conf.json), then back, forward and the sidebar button; the rest drags the window */}
      <div data-tauri-drag-region className={cn("flex h-12 shrink-0 items-center px-3", !full && "pl-[76px]")}>{controls}</div>
      {wide ? (
        <div className="flex shrink-0 flex-col gap-2 px-3 pb-2">
          {switcher}
          <div className="flex items-center gap-2">
            <div ref={newGroup} className="flex flex-1 items-stretch">
            <Button id={chat ? "new-chat" : "new"} className="flex-1 rounded-r-none" onClick={() => onNew(chat ? "chat" : "run")}><Plus />{t(chat ? "New chat" : "New run")}</Button>
            <DropdownMenu>
              <DropdownMenuTrigger render={<Button id="new-menu" size="icon" className="w-7 rounded-l-none border-l border-l-primary-foreground/20" aria-label={t("New…")}><ChevronDown className="size-3.5 transition-transform duration-200 group-aria-expanded/button:rotate-180" /></Button>} />
              <DropdownMenuContent anchor={newGroup} align="start">
                <DropdownMenuItem data-new="run" onClick={() => onNew("run")}><Workflow />{t("New run")}{!chat && <DropdownMenuShortcut>{keysOf("new")}</DropdownMenuShortcut>}</DropdownMenuItem>
                <DropdownMenuItem data-new="chat" onClick={() => onNew("chat")}><MessagesSquare />{t("New chat")}{chat && <DropdownMenuShortcut>{keysOf("new")}</DropdownMenuShortcut>}</DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
            </div>
            <Tooltip>
              <TooltipTrigger render={<Button size="icon" variant="outline" onClick={onSearch} aria-label={t("Search")}><Search /></Button>} />
              <TooltipContent>{t("Search")} {keysOf("palette") && <Kbd>{keysOf("palette")}</Kbd>}</TooltipContent>
            </Tooltip>
          </div>
        </div>
      ) : (
        <Tooltip>
          <TooltipTrigger render={<Button id={chat ? "new-chat" : "new"} size="icon-sm" className="mt-2 mb-1" onClick={() => onNew(chat ? "chat" : "run")}
            aria-label={t(chat ? "New chat" : "New run")}><Plus /></Button>} />
          <TooltipContent side="right">{t(chat ? "New chat" : "New run")}</TooltipContent>
        </Tooltip>
      )}
      <div id="rail" className={cn("flex min-h-0 flex-1 flex-col gap-0.5 overflow-x-hidden overflow-y-auto py-1", wide ? "px-2" : "items-center")}>
        {groups.filter((g) => g.ids.length).map((g, gi) => <div key={g.label || "work"} role="group" aria-label={g.label ? t(g.label) : undefined}
          className={cn("flex flex-col gap-0.5", wide ? "w-full" : "items-center", gi > 0 && (wide ? "mt-3" : "mt-2 border-t pt-2"))}>
        {wide && g.label && <div aria-hidden className="rail-group px-2 pt-1 pb-1 text-meta font-medium text-muted-foreground">{t(g.label)}</div>}
        {g.ids.map((id, i) => {
          const lists = id === "runs" || id === "chat", r = RAIL.find((x) => x.id === id)!, open = mode === id && lists && shut !== id
          const items = wide && !open ? (recent[id] || []).filter((x) => !archived.has(x.key)) : []
          return (
            <div key={id} className={cn("relative", wide && "w-full", open && "mb-1")} data-section={id}>
              <RailButton icon={r.icon} label={r.label} mode={id === "connectors" ? undefined : id} data-rail={id} aria-describedby="rail-hint" wide={wide}
                active={mode === id} badge={id === "inbox" ? unread : undefined} aria-expanded={lists && mode === id ? open : undefined}
                onClick={() => { if (lists && mode === id) setShut(open ? id : null); else { setShut(null); go(id) } }} onContextMenu={(e) => { e.preventDefault(); setMenuFor(id) }}
                draggable onDragStart={(e) => { e.dataTransfer.setData(RAIL_DRAG, id); e.dataTransfer.effectAllowed = "move" }}
                onDragOver={(e) => { if (e.dataTransfer.types.includes(RAIL_DRAG)) e.preventDefault() }}
                onDrop={(e) => { const from = e.dataTransfer.getData(RAIL_DRAG); if (from && from !== id && groupOf(from) === groupOf(id)) { e.preventDefault(); move(from, g.ids.filter((x) => x !== from).indexOf(id)) } }}
                onKeyDown={(e) => {
                  if (!e.altKey || !e.shiftKey || (e.key !== "ArrowUp" && e.key !== "ArrowDown")) return
                  e.preventDefault(); e.stopPropagation()   // not the list's ⌥↑ / ⌥↓
                  move(id, i + (e.key === "ArrowUp" ? -1 : 1))
                }} />
              {menuFor === id && <DropdownMenu open onOpenChange={(o) => { if (!o) setMenuFor(null) }}>
                <DropdownMenuTrigger render={<span aria-hidden tabIndex={-1} className="pointer-events-none absolute inset-x-0 top-0 h-8" />} />
                <DropdownMenuContent align="start" className="w-52">
                  <DropdownMenuItem className="rail-hide" onClick={() => onHide([...hidden, id])}><EyeOff />{t("Hide from the sidebar")}</DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>}
              {wide && open && <div className="sub-list mt-1 mb-2 ml-2 rounded-lg border bg-background/60 p-1 shadow-xs animate-in fade-in-0 slide-in-from-top-1 duration-200 ease-out">{list}</div>}
              {items.length > 0 && (
                <ul className="mt-0.5 mb-1 ml-[1.0625rem] flex flex-col border-l pl-1 animate-in fade-in-0 slide-in-from-top-1 duration-200 ease-out" aria-label={t("Recent in {name}", { name: t(r.label) })}>
                  {items.slice(0, RECENT).map((it) => (
                    <li key={it.key}>
                      <Tooltip>
                        <TooltipTrigger delay={500} render={<button className="recent flex h-7 w-full items-center gap-2 rounded-md pr-2 pl-3 text-left text-body text-muted-foreground transition-colors hover:bg-sidebar-accent hover:text-foreground"
                          data-key={it.key} onClick={it.open} />}>
                          {it.status && <StatusDot status={it.status} />}<span className="flex-1 truncate">{it.label}</span>
                        </TooltipTrigger>
                        {/* the whole name, which the row cuts, and the run's state in words */}
                        <TooltipContent side="right" className="recent-card flex max-w-72 flex-col items-start gap-1 py-2">
                          <span className="font-medium break-words">{it.label}</span>
                          {it.status && <span className="flex items-center gap-1.5 opacity-80 first-letter:uppercase"><StatusDot status={it.status} />{statusText(it.status)}</span>}
                        </TooltipContent>
                      </Tooltip>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )
        })}
        </div>)}
        {more.length > 0 && (
          <DropdownMenu>
            <DropdownMenuTrigger render={<RailButton id="rail-more" icon={Ellipsis} label="More" wide={wide} onClick={() => {}} />} />
            <DropdownMenuContent align="start" className="w-56">
              <DropdownMenuGroup>
                {more.map((id) => { const r = RAIL.find((x) => x.id === id)!; return (
                  <DropdownMenuItem key={id} className="more-item" data-rail={id} onClick={() => go(id)}><r.icon />{t(r.label)}</DropdownMenuItem>) })}
              </DropdownMenuGroup>
              <DropdownMenuSeparator />
              <DropdownMenuGroup>
                <DropdownMenuLabel>{t("Show in the sidebar")}</DropdownMenuLabel>
                {more.map((id) => <DropdownMenuItem key={id} className="more-show" data-rail={id} onClick={() => onHide(hidden.filter((x) => x !== id))}><Eye />{t(label(id))}</DropdownMenuItem>)}
              </DropdownMenuGroup>
            </DropdownMenuContent>
          </DropdownMenu>
        )}
        {/* Runs or Chats hidden from the sidebar: its open page still lists, after the places */}
        {wide && (mode === "runs" || mode === "chat") && more.includes(mode) && <div className="mt-1">{list}</div>}
      </div>
      <span id="rail-hint" className="sr-only">{keysOf("rail-up") && keysOf("rail-down") ? t("Drag a section, or press {up} or {down} on it, to change the order.", { up: keysOf("rail-up", true), down: keysOf("rail-down", true) }) : t("Drag a section to change the order.")}</span>
      <span className="sr-only" role="status">{said}</span>
      {wide && docked}
      {wide && <div role="separator" aria-orientation="vertical" aria-label={t("Sidebar width")} aria-valuemin={SIDEBAR_WIDTH.min} aria-valuemax={SIDEBAR_WIDTH.max} aria-valuenow={width} tabIndex={0}
        id="sidebar-resize" onPointerDown={startResize} onDoubleClick={() => onWidth?.(SIDEBAR_WIDTH.initial)}
        onKeyDown={(e) => { if (e.key === "ArrowLeft" || e.key === "ArrowRight") { e.preventDefault(); onWidth?.(clampWidth(width + (e.key === "ArrowLeft" ? -16 : 16))) } }}
        className="group/resize absolute inset-y-0 right-0 z-10 w-1.5 cursor-col-resize outline-none">
        <span className={cn("absolute inset-y-0 left-1/2 w-px -translate-x-1/2 bg-brand opacity-0 transition-opacity group-hover/resize:opacity-60 group-focus-visible/resize:opacity-100", dragging && "opacity-100")} />
      </div>}
      <div className={cn("flex shrink-0 gap-1 border-t py-2", wide ? "items-center px-2" : "flex-col items-center")}>
        <div className={cn(wide && "min-w-0 flex-1")}>
          <RailButton icon={Settings} label="Settings" mode="settings" wide={wide} active={mode === "settings"} onClick={() => setMode("settings")} />
        </div>
        <HelpMenu />
        <UpdateButton />
      </div>
      </div>}
    </nav>
  )
}

/** Pick the project whose runs the list shows; add one from a folder, or forget the open one. */
export function ProjectSwitcher({ projects, repo, onPick, onAdd, onRemove, onReadiness, onSave }: {
  projects: Project[]; repo: string; onPick: (p: Project) => void
  onAdd: (name: string, repo: string) => Promise<void>; onRemove: (p: Project) => void; onReadiness?: () => void
  onSave: (p: Project, previous: string) => Promise<void>   // a rename (the name is only shown; the repo stays) or an archive
}) {
  const current = projects.find((p) => p.repo === repo)
  const [renaming, setRenaming] = useState(false), [newName, setNewName] = useState(""), [askRemove, removeDialog] = useConfirm("project-remove-confirm")
  const shownList = projects.filter((p) => !p.archived), archivedList = projects.filter((p) => p.archived)
  async function rename() {
    if (!current || !newName.trim()) return
    try { await onSave({ ...current, name: newName.trim() }, current.name); setRenaming(false) } catch (e) { setErr(errorText(e)) }
  }
  const [adding, setAdding] = useState<string | null>(null), [name, setName] = useState(""), [err, setErr] = useState("")
  async function add() {
    const dir = await pickFolder()
    if (!dir) return
    setAdding(dir); setName(base(dir)); setErr("")
  }
  async function save() {
    try { await onAdd(name.trim(), adding || ""); setAdding(null) } catch (e) { setErr(errorText(e)) }
  }
  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger render={
          <button id="repo" title={repo || t("Choose a project")} className="flex h-8 w-full items-center gap-2 rounded-md border bg-background/40 px-2.5 text-left text-sm hover:bg-sidebar-accent">
            <FolderGit2 className="size-4 text-muted-foreground" />
            <span className={cn("flex-1 truncate font-medium", !repo && "font-normal text-muted-foreground")}>{current ? current.name : repo ? base(repo) : t("Choose a project")}</span>
            <ChevronsUpDown className="size-3.5 text-muted-foreground" />
          </button>} />
        <DropdownMenuContent align="start" className="min-w-56">
          {shownList.length === 0 && <p className="px-1.5 py-1.5 text-xs text-muted-foreground">{t("No projects yet. Add a git repository to start.")}</p>}
          {shownList.length > 0 && <>
            <DropdownMenuGroup>
              <DropdownMenuLabel>{t("Projects")}</DropdownMenuLabel>
              {shownList.map((p) => (
                <DropdownMenuItem key={p.name} className="project" data-name={p.name} onClick={() => onPick(p)} title={shownPath(p.repo)}>
                  <FolderGit2 />
                  <span className="flex-1 truncate">{p.name}</span>
                  {p === current && <Check className="text-brand" />}
                </DropdownMenuItem>
              ))}
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
          </>}
          {current && onReadiness && <DropdownMenuItem id="project-readiness" onClick={onReadiness}><ListChecks />{t("Readiness report")}</DropdownMenuItem>}
          <DropdownMenuItem id="add-project" onClick={add}><FolderPlus />{t("Add project…")}</DropdownMenuItem>
          {current && <DropdownMenuItem id="rename-project" onClick={() => { setNewName(current.name); setErr(""); setRenaming(true) }}><Pencil />{t("Rename {name}…", { name: current.name })}</DropdownMenuItem>}
          {current && !current.archived && <DropdownMenuItem id="archive-project" onClick={() => onSave({ ...current, archived: true }, current.name).catch((e) => toastError(e, t("Could not archive it")))}>
            <Archive />{t("Archive {name}", { name: current.name })}</DropdownMenuItem>}
          {current && <DropdownMenuItem id="project-worktrees" onClick={() => dispatchEvent(new CustomEvent("practorum:settings", { detail: "worktrees" }))}><FolderGit2 />{t("Worktrees…")}</DropdownMenuItem>}
          {current && <DropdownMenuItem id="remove-project" onClick={() => askRemove({ title: t("Remove {name}?", { name: current.name }),
            description: t("Practorum forgets this project and the run defaults saved for it. The repo, its runs and its chats stay as they are."), confirm: t("Remove"), run: () => onRemove(current) })}><Trash2 />{t("Remove {name}", { name: current.name })}</DropdownMenuItem>}
          {archivedList.length > 0 && <>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuLabel>{t("Archived projects")}</DropdownMenuLabel>
              {archivedList.map((p) => (
                <DropdownMenuItem key={p.name} className="project-archived" data-name={p.name} title={t("Bring {name} back", { name: p.name })}
                  onClick={() => onSave({ ...p, archived: false }, p.name).catch((e) => toastError(e, t("Could not restore it")))}><ArchiveRestore /><span className="flex-1 truncate">{p.name}</span></DropdownMenuItem>
              ))}
            </DropdownMenuGroup>
          </>}
        </DropdownMenuContent>
      </DropdownMenu>
      {removeDialog}
      <Dialog open={renaming} onOpenChange={setRenaming}>
        <DialogContent id="project-rename" className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>{t("Rename project")}</DialogTitle>
            <DialogDescription className="truncate font-mono text-xs" title={shownPath(repo)}>{t("The name shown for {repo}; the repo and its runs stay as they are.", { repo: shownPath(repo) })}</DialogDescription>
          </DialogHeader>
          <Input id="project-rename-input" autoFocus value={newName} maxLength={80} onChange={(e) => setNewName(e.target.value)} aria-label={t("Name")}
            onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); rename() } }} />
          {err && renaming && <p className="text-sm text-destructive">{err}</p>}
          <DialogFooter>
            <Button variant="outline" onClick={() => setRenaming(false)}>{t("Cancel")}</Button>
            <Button id="project-rename-save" disabled={!newName.trim()} onClick={rename}>{t("Save")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <Dialog open={adding !== null} onOpenChange={(o) => { if (!o) setAdding(null) }}>
        <DialogContent id="project-dialog" className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>{t("Add project")}</DialogTitle>
            <DialogDescription className="truncate font-mono text-xs" title={adding || ""}>{adding}</DialogDescription>
          </DialogHeader>
          <Input id="project-name" autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Name")}
            onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); save() } }} />
          {err && <p id="project-err" className="text-sm text-destructive">{err}</p>}
          <DialogFooter>
            <Button variant="outline" onClick={() => setAdding(null)}>{t("Cancel")}</Button>
            <Button id="project-save" disabled={!name.trim()} onClick={save}>{t("Add")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  )
}

const FILTERS = ["all", "running", "paused", "done", "failed", "archived"] as const
const SINCE = { day: 86400, week: 7 * 86400, month: 30 * 86400 }
const FIELDS = [["status", "Status"], ["project", "Project"], ["progress", "Progress"], ["branch", "Branch"], ["pr", "Pull request"]] as const
const BUILTIN_VIEWS = [["needs", "Your turn"], ["activity", "Last 24 h"], ["prs", "Has a PR"]] as const
export const DRAG = "text/x-practorum-item"   // a list row being dragged: "chat:<id>" or "run:<space>"

// a saved view's look: the names organize.rs accepts
const VIEW_ICONS: Record<string, [typeof Workflow, string]> = { bookmark: [Bookmark, "Bookmark"], star: [Star, "Star"], flag: [Flag, "Flag"], bug: [Bug, "Bug"],
  rocket: [Rocket, "Rocket"], zap: [Zap, "Lightning"], eye: [Eye, "Eye"], clock: [Clock, "Clock"] }
const VIEW_COLORS: Record<string, [string, string]> = { gray: ["text-muted-foreground", "Gray"], red: ["text-red-500", "Red"], orange: ["text-orange-500", "Orange"],
  yellow: ["text-yellow-500", "Yellow"], green: ["text-green-500", "Green"], teal: ["text-teal-500", "Teal"], blue: ["text-blue-500", "Blue"],
  purple: ["text-purple-500", "Purple"], pink: ["text-pink-500", "Pink"] }
type Look = { icon?: string; color?: string }

/** Ask for a name (a new section, a saved view); a view also picks an icon and a colour. */
function NameDialog({ title, open, onClose, onSave, look, initial = "" }: { title: string; open: boolean; onClose: () => void; onSave: (name: string, look: Look) => void
                      look?: boolean; initial?: string }) {
  const [name, setName] = useState(""), [icon, setIcon] = useState(""), [color, setColor] = useState("")
  useEffect(() => { if (open) { setName(initial); setIcon(""); setColor("") } }, [open, initial])
  const save = () => { if (name.trim()) onSave(name.trim(), { ...(icon && { icon }), ...(color && { color }) }) }
  const pick = "flex size-7 items-center justify-center rounded-md border text-muted-foreground hover:bg-muted aria-checked:border-brand aria-checked:bg-brand/10"
  return (
    <Dialog open={open} onOpenChange={(o) => { if (!o) onClose() }}>
      <DialogContent id="name-dialog" className="sm:max-w-sm">
        <DialogHeader><DialogTitle>{title}</DialogTitle><DialogDescription>{t("At most 60 characters.")}</DialogDescription></DialogHeader>
        <Input id="name-input" aria-label={t("Name")} autoFocus value={name} maxLength={60} onChange={(e) => setName(e.target.value)} placeholder={t("Name")}
          onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); save() } }} />
        {look && <>
          <div id="view-icons" role="radiogroup" aria-label={t("Icon")} className="flex flex-wrap gap-1">
            {Object.entries(VIEW_ICONS).map(([k, [I, label]]) => (
              <button key={k} type="button" role="radio" data-icon={k} aria-checked={icon === k} aria-label={t(label)} title={t(label)} className={pick}
                onClick={() => setIcon(icon === k ? "" : k)}><I className="size-4" /></button>))}
          </div>
          <div id="view-colors" role="radiogroup" aria-label={t("Colour")} className="flex flex-wrap gap-1">
            {Object.entries(VIEW_COLORS).map(([k, [cls, label]]) => (
              <button key={k} type="button" role="radio" data-color={k} aria-checked={color === k} aria-label={t(label)} title={t(label)} className={pick}
                onClick={() => setColor(color === k ? "" : k)}><span className={cn("size-3 rounded-full bg-current", cls)} /></button>))}
          </div>
        </>}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>{t("Cancel")}</Button>
          <Button id="name-save" disabled={!name.trim()} onClick={save}>{t("Save")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

type Row = { key: string; label: string; status: string; meta: string; done: number; total: number; sel: boolean; pick: (e: React.MouseEvent) => void; space?: string; hint?: string
             items: InboxItem[]; project: string; branch?: string; pr?: number; modified?: number }
export type Grouping = "none" | "status" | "project" | "time"
const STATUS: [string, string][] = [["awaiting", "Plan waiting"], ["merge_waiting", "Merge waiting"], ["acknowledge", "Notes to acknowledge"], ["running", "Running"], ["paused", "Paused"], ["failed", "Failed"], ["stopped", "Stopped"], ["done", "Done"],
  ["older", "Older"], ["Unread", "Unread"], ["Read", "Read"]]
const TIME: [string, string][] = [["today", "Today"], ["yesterday", "Yesterday"], ["week", "This week"], ["older", "Older"]]
/** The time group of a last change (unix seconds), by calendar day here. */
function ageGroup(secs: number, now = Date.now()) {
  const midnight = new Date(now).setHours(0, 0, 0, 0) / 1000
  return secs >= midnight ? "today" : secs >= midnight - 86400 ? "yesterday" : secs >= midnight - 6 * 86400 ? "week" : "older"
}
const when = (t: number) => new Date(t).toLocaleString(locale(), { weekday: "short", hour: "2-digit", minute: "2-digit" })

/** The list next to the rail: runs of the current repo, or chats. Pinned items on top, then the user's sections.
 *  Each row has a menu (pin, archive a run, move to a section); rows can also be dragged onto a section. */
export function ListPanel({ mode, repo, onPickRepo, runs, chats, currentRun, currentChat, onSelectRun, onSelectChat,
                           inbox, projects, group, onGroup, onMarkUnread, onChanged, stale, loading, error, onRetry, onOpenPr, look = {}, onLook, tracks = [], onOpen }: {
  mode: "runs" | "chat"; repo: string; onPickRepo: (repo: string) => void; runs: RunSummary[]; chats: ChatSummary[]
  inbox: InboxItem[]; projects: Project[]; group: Grouping; onGroup: (g: Grouping) => void; onMarkUnread: (ids: string[]) => void
  currentRun: string | null; currentChat: string | null
  onSelectRun: (space: string) => void; onSelectChat: (id: string, tile?: boolean) => void
  onChanged?: () => void   // after a bulk archive or delete: read the list again
  stale?: boolean          // the last known list, shown until the core answers
  loading?: boolean        // no list known yet
  error?: string; onRetry?: () => void   // the last read failed: the list shown is the one before
  onOpenPr?: (repo: string, n: number) => void
  look?: ListLook; onLook?: (l: ListLook) => void
  tracks?: Track[]; onOpen?: (to: Target) => void   // rows of the other kinds (Customize → Show) open through the app
}) {
  const { org, set } = useOrganize()
  const [picking, setPicking] = useState(false), [picked, setPicked] = useState<string[]>([])   // select mode for bulk actions
  const togglePick = (key: string) => setPicked((p) => (p.includes(key) ? p.filter((k) => k !== key) : [...p, key]))
  const stopPicking = () => { setPicking(false); setPicked([]) }
  const [filter, setFilter] = useState<string>("all")
  const [q, setQ] = useState("")
  const [naming, setNaming] = useState<null | { kind: "section" | "section-rename" | "view" | "rename"; item?: string; name?: string }>(null)
  const [over, setOver] = useState<string | null>(null)
  const [now, setNow] = useState(Date.now)
  useEffect(() => { const t = setInterval(() => setNow(Date.now()), 30_000); return () => clearInterval(t) }, [])  // snoozed rows come back
  const snoozedTill = (key: string) => (org.snoozed[key] > now ? org.snoozed[key] : 0)
  const itemsOf = (f: (i: InboxItem) => boolean) => inbox.filter((i) => !i.done && f(i))
  const projectName = (dir: string) => projects.find((p) => p.repo === dir)?.name || (dir ? base(dir) : "No project")
  const isChat = mode === "chat"
  const ql = q.toLowerCase()
  const archived = new Set(org.archived), pinned = new Set(org.pinned)
  const sectionOf = new Map(org.sections.flatMap((s) => s.items.map((i): [string, string] => [i, s.name])))
  const [chatArchived, setChatArchived] = useState(false), [hits, setHits] = useState<Record<string, string> | null>(null)  // chats: the text search
  useEffect(() => {
    if (!isChat || q.trim().length < 2) { setHits(null); return }
    const t = setTimeout(() => invoke<ChatHit[]>("search_chats", { query: q }).then(
      (l) => setHits(Object.fromEntries((l || []).map((h) => [h.id, h.snippet]))), () => setHits(null)), 200)
    return () => clearTimeout(t)
  }, [isChat, q])
  const shown = chats.filter((c) => !!c.archived === chatArchived)
  const [builtin, setBuiltin] = useState<null | "activity" | "needs" | "prs">(null)
  // holding ⌃ (Alt off the Mac) for half a second shows the numbers ⌃1–9 open
  const [hints, setHints] = useState(false)
  useEffect(() => {
    let timer = 0
    const down = (e: KeyboardEvent) => {
      if (e.key === HOLD && !e.metaKey && !(MAC ? e.altKey : e.ctrlKey) && !e.shiftKey && shortcutOn("row-n")) { clearTimeout(timer); timer = window.setTimeout(() => setHints(true), 500) }
      else if (!(MAC ? e.ctrlKey : e.altKey)) { clearTimeout(timer); setHints(false) }
    }
    const up = (e: KeyboardEvent) => { if (e.key === HOLD) { clearTimeout(timer); setHints(false) } }
    const blur = () => { clearTimeout(timer); setHints(false) }
    addEventListener("keydown", down); addEventListener("keyup", up); addEventListener("blur", blur)
    return () => { clearTimeout(timer); removeEventListener("keydown", down); removeEventListener("keyup", up); removeEventListener("blur", blur) }
  }, [])
  const [held, setHeld] = useState<{ key: string; group: Grouping; label: string } | null>(null)
  // the kinds shown in this one list: the page's own unless Customize → Show says otherwise; the others open on their page
  const kinds: NonNullable<ListLook["kinds"]> = look.kinds?.length ? look.kinds : [isChat ? "chat" : "run"]
  const chatRows: Row[] = !kinds.includes("chat") ? [] : shown.filter((c) => (c.title || "chat").toLowerCase().includes(ql) || (hits && c.id in hits))
        .map((c) => ({ key: "chat:" + c.id, label: c.title || t("chat"), status: "", meta: "", done: 0, total: 0, sel: isChat && c.id === currentChat, hint: hits?.[c.id] || undefined,
                       items: itemsOf((i) => i.chat === c.id), project: projectName(c.cwd || ""), branch: c.branch, modified: c.mtime,
                       pick: (e: React.MouseEvent) => (isChat ? onSelectChat(c.id, MAC ? e.metaKey : e.ctrlKey) : onOpen?.({ chat: c.id })) }))
  const runRows: Row[] = !kinds.includes("run") ? [] : runs.filter((r) => (filter === "archived" ? archived.has(r.space) : !archived.has(r.space) && (filter === "all" || r.status === filter
        || (filter === "running" && r.status === "merge_waiting"))) && (base(r.space) + " " + (r.title || "")).toLowerCase().includes(ql))
        .map((r) => ({ key: "run:" + r.space, space: r.space, label: runName(r), status: r.status, meta: r.modified ? age(r.modified) : `${r.features}f`, done: r.done || 0, total: r.features, sel: !isChat && r.space === currentRun,
                     pick: () => (isChat ? onOpen?.({ space: r.space }) : onSelectRun(r.space)),
                     items: itemsOf((i) => i.space === r.space), project: projectName(repo), branch: r.branch, pr: Number(r.pr?.match(/\/pull\/(\d+)/)?.[1]) || undefined,
                     modified: r.modified }))
  const wsRows: Row[] = !kinds.includes("ws") ? [] : tracks.filter((w) => !w.archived && w.name.toLowerCase().includes(ql))
        .map((w) => ({ key: "ws:" + w.id, label: w.name, status: "", meta: "", done: 0, total: 0, sel: false, items: itemsOf((i) => i.track === w.id),
                       project: projectName(w.repo || ""), modified: w.created, pick: () => onOpen?.({ track: w.id }) }))
  const allRows: Row[] = isChat ? [...chatRows, ...runRows, ...wsRows] : [...runRows, ...chatRows, ...wsRows]
  // a built-in view on top of the filter: what changed today, what waits for you, runs with a pull request
  const dayAgo = now / 1000 - 86400, since = look.since ? now / 1000 - SINCE[look.since] : 0
  const narrowed = (builtin === "needs" ? allRows.filter((r) => r.items.length > 0) : builtin === "prs" ? allRows.filter((r) => !!r.pr)
    : builtin === "activity" ? allRows.filter((r) => (r.modified || 0) > dayAgo || r.status === "running" || r.status === "merge_waiting") : allRows)
    .filter((r) => (r.modified || 0) >= since && (isChat || !look.pr || !!r.pr === (look.pr === "with")))
  // created: a run's folder name holds its start time, a chat's id is its start time in hex
  const created = (r: Row) => r.key.slice(r.key.indexOf(":") + 1).padStart(40, "0")
  const sort = builtin === "activity" ? "activity" : look.sort
  const rows = sort === "name" ? [...narrowed].sort((a, b) => a.label.localeCompare(b.label))
    : sort === "created" ? [...narrowed].sort((a, b) => created(b).localeCompare(created(a)))
    : sort === "activity" ? [...narrowed].sort((a, b) => (b.modified || 0) - (a.modified || 0)) : narrowed
  const hide = new Set(look.hide || ["project"]), setLook = (p: ListLook) => onLook?.({ ...look, ...p })
  const toggleField = (f: string) => setLook({ hide: hide.has(f) ? [...hide].filter((x) => x !== f) : [...hide, f] })
  const total = isChat ? shown.length : runs.length
  // a snoozed row waits in Snoozed at the bottom until its time; the rest can be grouped by status or project
  const live = rows.filter((r) => !snoozedTill(r.key)), rest = live.filter((r) => !pinned.has(r.key) && !sectionOf.has(r.key))
  // by status, a run done more than a week ago folds into Older
  const labelNow = (r: Row) => group === "project" ? r.project : group === "time" ? ageGroup(r.modified || 0, now)
    : isChat ? (r.items.some((i) => !i.seen) ? "Unread" : "Read") : r.status === "done" && (r.modified || 0) < now / 1000 - 7 * 86400 ? "older" : r.status
  // the open row keeps the group it had when it was opened, so a status change does not move it away under the pointer
  const selRow = allRows.find((r) => r.sel)
  if (selRow && (held?.key !== selRow.key || held.group !== group)) setHeld({ key: selRow.key, group, label: labelNow(selRow) })
  const labelOf = (r: Row) => (held && r.sel && r.key === held.key && held.group === group ? held.label : labelNow(r))
  const order = group === "time" ? TIME : STATUS
  const buckets = [...new Set(rest.map(labelOf))].sort((x, y) => group === "status" || group === "time"
    ? order.findIndex((st) => st[0] === x) - order.findIndex((st) => st[0] === y)
    : Number(x === "No project") - Number(y === "No project") || x.localeCompare(y))
  // a section shows when it has rows here, or nothing at all yet (so it can take a first item)
  const groups = [
    { id: "pinned", name: t("Pinned"), rows: live.filter((r) => pinned.has(r.key)) },
    ...org.sections.map((s) => ({ id: "section:" + s.name, name: s.name, section: s.name, rows: live.filter((r) => !pinned.has(r.key) && sectionOf.get(r.key) === s.name), empty: s.items.length === 0 })),
    ...(group === "none" || !rest.length ? [{ id: "rest", name: "", rows: rest }]
      : buckets.map((l) => { const st = group === "project" ? undefined : order.find((s) => s[0] === l)?.[1]; return { id: "group:" + l, name: st ? t(st) : l === "No project" ? t(l) : l, rows: rest.filter((r) => labelOf(r) === l) } })),
    { id: "snoozed", name: t("Snoozed"), rows: rows.filter((r) => snoozedTill(r.key)).map((r) => ({ ...r, meta: t("until {time}", { time: when(snoozedTill(r.key)) }) })) },
  ].filter((g) => g.id === "rest" || g.rows.length > 0 || ("empty" in g && g.empty))

  let shownAt = 0   // the rows' places on screen, for the ⌃1–9 numbers
  const togglePin = (key: string) => set("pinned", pinned.has(key) ? org.pinned.filter((k) => k !== key) : [...org.pinned, key])
  const [archAsk, setArchAsk] = useState<string | null>(null)   // a working run: archiving it asks first
  const [deleting, setDeleting] = useState<{ space: string; name: string } | null>(null)
  const toggleArchive = async (space: string, sure = false) => {
    if (archived.has(space)) { await set("archived", org.archived.filter((s) => s !== space)); return }
    const st = runs.find((r) => r.space === space)?.status
    if (!sure && isLive(st)) { setArchAsk(space); return }
    setArchAsk(null)
    if (await set("archived", [...org.archived, space])) offerUndo([space], [], set, () => onChanged?.())
  }
  const moveTo = (key: string, section: string | null) =>
    set("sections", org.sections.map((s) => ({ ...s, items: [...s.items.filter((i) => i !== key), ...(s.name === section ? [key] : [])] })))
  async function snoozeRow(key: string, until: number) {
    const keep = Object.fromEntries(Object.entries(org.snoozed).filter(([k, t]) => t > Date.now() && k !== key))
    await set("snoozed", until ? { ...keep, [key]: until } : keep)
  }
  // sections keep the order of organize.json: a move swaps one with its neighbour
  const moveSection = (name: string, step: number) => {
    const at = org.sections.findIndex((s) => s.name === name), to = at + step
    if (at < 0 || to < 0 || to >= org.sections.length) return
    const list = [...org.sections];[list[at], list[to]] = [list[to], list[at]]
    set("sections", list)
  }
  async function dropOn(group: string, key: string) {
    if (group === "snoozed") return
    if (group === "pinned") { if (!pinned.has(key)) await togglePin(key); return }
    if (pinned.has(key)) await set("pinned", org.pinned.filter((k) => k !== key))
    await moveTo(key, group.startsWith("section:") ? group.slice(8) : null)
  }
  async function named(name: string, viewLook: Look = {}) {
    const listLook = { ...(look.sort && { sort: look.sort }), ...(look.since && { since: look.since }), ...(look.pr && { pr: look.pr }), ...(look.hide && { hide: look.hide }) }
    if (naming?.kind === "section-rename") {
      if (await set("sections", org.sections.map((s) => (s.name === naming.item ? { ...s, name } : s)))) setNaming(null)
    } else if (naming?.kind === "rename") {
      try { await invoke("rename_chat", { id: naming.item!.slice(5), title: name }); toast.success(t("Renamed")); setNaming(null); onChanged?.() }
      catch (e) { toastError(e, t("Could not rename")) }
    } else if (naming?.kind === "section") {
      const sections = org.sections.map((s) => ({ ...s, items: s.items.filter((i) => i !== naming.item) }))
      if (await set("sections", [...sections, { name, items: naming.item ? [naming.item] : [] }])) setNaming(null)
    } else if (await set("views", [...org.views.filter((v) => v.name.toLowerCase() !== name.toLowerCase()),
                                    { name, mode, filter: isChat ? "" : filter, q, project: repo, ...viewLook, ...listLook }])) setNaming(null)
  }
  async function fork(id: string) {
    try { const nid = await invoke<string>("fork_chat", { id }); toast.success(t("Forked into a new chat")); onChanged?.(); onSelectChat(nid) }
    catch (e) { toast.error(t("Could not fork: {error}", { error: errorText(e) })) }
  }
  // practorum://open?target=run:<space> or chat:<id>; the app checks the target like a notification's when the link opens
  const copyLink = (target: string) => navigator.clipboard.writeText("practorum://open?target=" + encodeURIComponent(target))
    .then(() => toast.success(t("Link copied")), () => toast.error(t("Could not copy")))
  // what the list showed before the last view was applied (Previous), and whether it is off its defaults (Reset)
  const [prev, setPrev] = useState<null | { filter: string; q: string; builtin: typeof builtin; group: Grouping; look: ListLook; project: string }>(null)
  const restore = (p: NonNullable<typeof prev>) => {
    setFilter(p.filter); setQ(p.q); setBuiltin(p.builtin); onGroup(p.group); onLook?.(p.look)
    if (p.project && p.project !== repo) onPickRepo(p.project)
  }
  const changed = filter !== "all" || !!q || !!builtin || group !== "none" || !!(look.sort || look.since || look.pr || look.hide)
  function applyView(v: (typeof org.views)[number]) {
    setPrev({ filter, q, builtin, group, look, project: repo })
    setFilter(v.filter || "all"); setQ(v.q); setBuiltin(null)
    onLook?.({ sort: v.sort, since: v.since, pr: v.pr, hide: v.hide })   // a view that stored no look: the defaults
    if (v.project && v.project !== repo) onPickRepo(v.project)
  }
  const views = org.views.filter((v) => v.mode === mode)

  return (
    <div id="list-panel" className="flex flex-col">
      <div className="flex flex-col gap-2 py-2 pl-2">
        <div className="flex items-center justify-between">
          <span className="text-xs font-medium text-muted-foreground">{t(isChat ? "Chats" : "Runs")}</span>
          <span className="flex items-center gap-1">
            <span className="font-mono text-meta text-muted-foreground">{total}</span>
            <Button id="bulk-toggle" size="icon-xs" variant="ghost" aria-pressed={picking} aria-label={t("Select several")} title={t("Select several")}
              onClick={() => (picking ? stopPicking() : setPicking(true))}><ListChecks /></Button>
            <DropdownMenu>
              <DropdownMenuTrigger render={<Button id="group-by" size="icon-xs" variant="ghost" aria-label={t("Group the list")}><ListTree /></Button>} />
              <DropdownMenuContent align="end" className="w-44">
                <DropdownMenuGroup>
                  <DropdownMenuLabel>{t("Group by")}</DropdownMenuLabel>
                  <DropdownMenuRadioGroup value={group} onValueChange={(v) => onGroup(v as Grouping)}>
                    <DropdownMenuRadioItem value="none" data-group-by="none">{t("None")}</DropdownMenuRadioItem>
                    <DropdownMenuRadioItem value="status" data-group-by="status">{isChat ? t("Read or unread") : t("Status")}</DropdownMenuRadioItem>
                    <DropdownMenuRadioItem value="project" data-group-by="project">{t("Project")}</DropdownMenuRadioItem>
                    <DropdownMenuRadioItem value="time" data-group-by="time">{t("Last change")}</DropdownMenuRadioItem>
                  </DropdownMenuRadioGroup>
                </DropdownMenuGroup>
              </DropdownMenuContent>
            </DropdownMenu>
            <DropdownMenu>
              <DropdownMenuTrigger render={<Button id="list-customize" size="icon-xs" variant="ghost" aria-label={t("Sort, filter and fields")}><SlidersHorizontal /></Button>} />
              <DropdownMenuContent align="end" className="w-52">
                <DropdownMenuGroup>
                  <DropdownMenuLabel>{t("Sort by")}</DropdownMenuLabel>
                  <DropdownMenuRadioGroup value={look.sort || "activity"} onValueChange={(v) => setLook({ sort: v as ListLook["sort"] })}>
                    {([["activity", "Last activity"], ["created", "Created"], ["name", "Name"]] as const).map(([k, l]) =>
                      <DropdownMenuRadioItem key={k} value={k} data-sort={k}>{t(l)}</DropdownMenuRadioItem>)}
                  </DropdownMenuRadioGroup>
                </DropdownMenuGroup>
                <DropdownMenuSeparator />
                <DropdownMenuGroup>
                  <DropdownMenuLabel>{t("Active in")}</DropdownMenuLabel>
                  <DropdownMenuRadioGroup value={look.since || "any"} onValueChange={(v) => setLook({ since: v === "any" ? undefined : v as ListLook["since"] })}>
                    {([["any", "Any time"], ["day", "The last day"], ["week", "The last week"], ["month", "The last month"]] as const).map(([k, l]) =>
                      <DropdownMenuRadioItem key={k} value={k} data-since={k}>{t(l)}</DropdownMenuRadioItem>)}
                  </DropdownMenuRadioGroup>
                </DropdownMenuGroup>
                {!isChat && <>
                  <DropdownMenuSeparator />
                  <DropdownMenuGroup>
                    <DropdownMenuLabel>{t("Pull request")}</DropdownMenuLabel>
                    <DropdownMenuRadioGroup value={look.pr || "any"} onValueChange={(v) => setLook({ pr: v === "any" ? undefined : v as ListLook["pr"] })}>
                      {([["any", "Any"], ["with", "With a pull request"], ["without", "Without one"]] as const).map(([k, l]) =>
                        <DropdownMenuRadioItem key={k} value={k} data-pr={k}>{t(l)}</DropdownMenuRadioItem>)}
                    </DropdownMenuRadioGroup>
                  </DropdownMenuGroup>
                </>}
                <DropdownMenuSeparator />
                <DropdownMenuGroup>
                  <DropdownMenuLabel>{t("Show")}</DropdownMenuLabel>
                  {([["run", "Runs"], ["chat", "Chats"], ["ws", "Tracks"]] as const).map(([k, l]) =>
                    <DropdownMenuCheckboxItem key={k} data-kind-show={k} checked={kinds.includes(k)}
                      onCheckedChange={() => { const next = kinds.includes(k) ? kinds.filter((x) => x !== k) : [...kinds, k]; setLook({ kinds: next.length ? next : undefined }) }}>{t(l)}</DropdownMenuCheckboxItem>)}
                </DropdownMenuGroup>
                <DropdownMenuSeparator />
                <DropdownMenuGroup>
                  <DropdownMenuLabel>{t("Fields")}</DropdownMenuLabel>
                  {FIELDS.filter(([k]) => !isChat || k === "project" || k === "branch").map(([k, l]) =>
                    <DropdownMenuCheckboxItem key={k} data-field={k} checked={!hide.has(k)} onCheckedChange={() => toggleField(k)}>{t(l)}</DropdownMenuCheckboxItem>)}
                </DropdownMenuGroup>
              </DropdownMenuContent>
            </DropdownMenu>
          </span>
        </div>
        <div className="flex gap-1">
          <Input id={isChat ? "chat-search" : "run-search"} value={q} onChange={(e) => setQ(e.target.value)} aria-label={isChat ? t("Search chat titles and messages") : t("Filter runs")}
            placeholder={isChat ? t("Search chats") : t("Filter runs")} className="h-7 text-xs" spellCheck={false} />
          <Tooltip>
            <TooltipTrigger render={<Button id="save-view" size="icon-xs" variant="ghost" className="size-7 shrink-0" aria-label={t("Save as a view")} onClick={() => setNaming({ kind: "view" })}><Bookmark /></Button>} />
            <TooltipContent>{t("Save filter, search and project as a view")}</TooltipContent>
          </Tooltip>
        </div>
        {isChat && (
          <div className="flex gap-1" id="chat-chips-list">
            {([[false, "Chats"], [true, "Archived"]] as const).map(([a, label]) => (
              <button key={label} data-f={label.toLowerCase()} onClick={() => setChatArchived(a)} aria-pressed={chatArchived === a}
                className={cn("h-6 rounded-md px-2 text-xs text-muted-foreground hover:text-foreground", chatArchived === a && "bg-sidebar-accent text-foreground")}>{t(label)}</button>
            ))}
          </div>
        )}
        {!isChat && (
          <div className="flex flex-wrap gap-1" id="run-chips">
            {FILTERS.map((f) => (
              <button key={f} data-f={f} onClick={() => setFilter(f)} aria-pressed={filter === f}
                className={cn("h-6 rounded-md px-2 text-xs capitalize text-muted-foreground hover:text-foreground", filter === f && "bg-sidebar-accent text-foreground")}>{t(f)}</button>
            ))}
          </div>
        )}
        <div className="flex flex-wrap gap-1" id="views" role="group" aria-label={t("Views")}>
          {BUILTIN_VIEWS.filter(([k]) => !isChat || k !== "prs").map(([k, label]) => (
            <button key={k} data-builtin={k} aria-pressed={builtin === k} onClick={() => setBuiltin(builtin === k ? null : k)}
              className={cn("h-6 rounded-md px-2 text-xs text-muted-foreground hover:text-foreground", builtin === k && "bg-sidebar-accent text-foreground")}>
              {t(label)}</button>
          ))}
          {views.map((v) => {
            const [I] = VIEW_ICONS[v.icon || ""] || [Bookmark]
            return (
              <span key={v.name} className="view flex h-6 items-center rounded-md border text-xs" data-name={v.name}>
                <button className="view-apply flex items-center gap-1 truncate px-2 text-muted-foreground hover:text-foreground" title={[v.filter, v.q && `"${v.q}"`, v.project && base(v.project)].filter(Boolean).join(" · ")}
                  onClick={() => applyView(v)}>{(v.icon || v.color) && <I data-icon={v.icon || "bookmark"} data-color={v.color || undefined} className={cn("size-3 shrink-0", VIEW_COLORS[v.color || ""]?.[0])} />}{v.name}</button>
                <button className="view-remove flex h-full items-center border-l px-1 text-muted-foreground hover:text-foreground" aria-label={t("Remove view {name}", { name: v.name })}
                  onClick={() => set("views", org.views.filter((x) => x !== v))}><X className="size-3" /></button>
              </span>
            )
          })}
          {prev && <button id="view-previous" className="flex h-6 items-center gap-1 rounded-md px-2 text-xs text-muted-foreground hover:text-foreground"
            onClick={() => { restore(prev); setPrev(null) }}><Undo2 className="size-3" />{t("Previous")}</button>}
          {changed && <button id="view-reset" className="flex h-6 items-center gap-1 rounded-md px-2 text-xs text-muted-foreground hover:text-foreground"
            onClick={() => { restore({ filter: "all", q: "", builtin: null, group: "none", look: {}, project: "" }); setPrev(null) }}><RotateCcw className="size-3" />{t("Reset")}</button>}
        </div>
      </div>
      {error && <p id="list-error" role="alert" className="mx-2 mb-2 flex items-center gap-2 rounded-md border border-destructive/40 bg-destructive/5 px-2 py-1 text-xs text-destructive">
        <span className="min-w-0 flex-1 truncate" title={error}>{t("Could not read the list: {error}", { error })}</span>
        {onRetry && <Button size="xs" variant="ghost" onClick={onRetry}>{t("Retry")}</Button>}</p>}
      <div className={cn("pl-2", stale && "opacity-70")} id={isChat ? "chatlist" : "runlist"} aria-busy={stale || undefined} data-cached={stale || undefined}>
        {rows.length === 0 && loading && <SkeletonRows loading />}
        {rows.length === 0 && !loading && <p className="px-2 py-6 text-center text-xs text-muted-foreground">
          {filter === "archived" && !isChat ? t("No archived runs") : total ? t("No matches") : isChat ? (chatArchived ? t("No archived chats") : t("No chats yet")) : t("No runs yet")}</p>}
        {groups.map((g) => (
          <div key={g.id} role="group" aria-label={g.name || t(isChat ? "Chats" : "Runs")} data-group={g.id}
            className={cn("list-group rounded-md", g.name && "mb-2", over === g.id && "bg-brand/10 ring-1 ring-brand/40")}
            onDragOver={(e) => { if (e.dataTransfer.types.includes(DRAG)) { e.preventDefault(); setOver(g.id) } }}
            onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node)) setOver(null) }}
            onDrop={(e) => { const key = e.dataTransfer.getData(DRAG); setOver(null); if (key) { e.preventDefault(); dropOn(g.id, key) } }}>
            {g.name && (rows.length > 0 || "section" in g) && (
              <div className={cn("flex h-6 items-center gap-1.5 rounded px-2 text-meta font-medium text-muted-foreground", "section" in g && "section-head focus-visible:outline-2 focus-visible:outline-ring")}
                data-section={"section" in g ? g.name : undefined} tabIndex={"section" in g ? 0 : undefined} role={"section" in g ? "group" : undefined}
                aria-label={"section" in g ? t("Section {name}", { name: g.name }) : undefined} aria-describedby={"section" in g ? "section-hint" : undefined}
                onKeyDown={"section" in g ? (e) => {
                  if (!e.altKey || !e.shiftKey || (e.key !== "ArrowUp" && e.key !== "ArrowDown")) return
                  e.preventDefault(); e.stopPropagation(); moveSection(g.name, e.key === "ArrowUp" ? -1 : 1)
                } : undefined}>
                {g.id === "pinned" && <Pin className="size-3" />}
                {g.id === "snoozed" && <AlarmClock className="size-3" />}
                <span className="flex-1 truncate">{g.name}</span>
                {"section" in g && <DropdownMenu>
                  <DropdownMenuTrigger render={<button className="section-menu rounded p-0.5 hover:text-foreground" aria-label={t("More for section {name}", { name: g.name })}><Ellipsis className="size-3" /></button>} />
                  <DropdownMenuContent align="end" className="w-44">
                    <DropdownMenuItem className="section-rename" onClick={() => setNaming({ kind: "section-rename", item: g.name, name: g.name })}><Pencil />{t("Rename")}</DropdownMenuItem>
                    <DropdownMenuItem className="section-up" onClick={() => moveSection(g.name, -1)}><ArrowUp />{t("Move up")}</DropdownMenuItem>
                    <DropdownMenuItem className="section-down" onClick={() => moveSection(g.name, 1)}><ArrowDown />{t("Move down")}</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>}
                {"section" in g && <button className="section-remove rounded p-0.5 hover:text-foreground" aria-label={t("Remove section {name}", { name: g.name })}
                  onClick={() => set("sections", org.sections.filter((s) => s.name !== g.name))}><X className="size-3" /></button>}
              </div>
            )}
            {g.rows.length === 0 && "section" in g && <p className="px-2 pb-1 text-meta text-muted-foreground">{t("Empty. Drag a row here.")}</p>}
            {g.rows.map((r) => { const n = ++shownAt; return (
              <div key={r.key} className={cn("group/row relative flex items-center", picking && "gap-1")} data-key={r.key} draggable onDragStart={(e) => { e.dataTransfer.setData(DRAG, r.key); e.dataTransfer.effectAllowed = "move" }}>
                {picking && <input type="checkbox" className="row-pick ml-1 shrink-0 accent-brand" checked={picked.includes(r.key)} onChange={() => togglePick(r.key)}
                  aria-label={t("Select {name}", { name: r.label })} />}
                <button onClick={picking ? () => togglePick(r.key) : r.pick} aria-current={r.sel || undefined} title={r.hint}
                  className={cn("run flex h-8 min-w-0 flex-1 items-center gap-2.5 rounded-md px-2 text-left text-body text-muted-foreground hover:bg-sidebar-accent hover:text-foreground",
                    r.sel && "sel bg-sidebar-accent text-foreground")}>
                  {r.status ? !hide.has("status") && <StatusDot status={r.status} /> : r.key.startsWith("ws:") ? <Waypoints className="size-3.5 shrink-0" /> : <MessagesSquare className="size-3.5 shrink-0" />}
                  {hints && n <= 9 && <kbd className="row-hint flex size-4 shrink-0 items-center justify-center rounded border bg-background font-mono text-micro text-foreground">{n}</kbd>}
                  <span className="nm flex-1 truncate">{r.label}</span>
                  {r.items.some((i) => !i.seen) && <span className="row-unread-dot size-1.5 shrink-0 rounded-full bg-brand" role="img" aria-label={t("unread")} />}
                  {!hide.has("project") && <span className="row-project max-w-20 shrink-0 truncate text-meta text-muted-foreground">{r.project}</span>}
                  {r.total > 0 && !hide.has("progress") && <span className="prog feat-progress flex shrink-0 items-center gap-1.5 text-meta text-muted-foreground tabular-nums" title={t("{done} of {total} features merged", { done: r.done, total: r.total })}>
                    <Progress value={(r.done / r.total) * 100} className="w-8" aria-hidden />{r.done}/{r.total}</span>}
                  {r.branch && !(r.pr && !hide.has("pr")) && !hide.has("branch") && <span className="row-branch max-w-24 shrink-0 truncate rounded border px-1 font-mono text-meta text-muted-foreground" title={r.branch}>{r.branch}</span>}
                  {r.meta && <span className="text-meta text-muted-foreground">{r.meta}</span>}
                </button>
                {r.pr && !hide.has("pr") && <RowPr repo={repo} number={r.pr} branch={r.branch || ""} onOpen={() => onOpenPr?.(repo, r.pr!)} />}
                <DropdownMenu>
                  <DropdownMenuTrigger render={
                    <button className="row-menu absolute top-1 right-1 flex size-6 items-center justify-center rounded-md bg-sidebar-accent text-muted-foreground opacity-0 group-hover/row:opacity-100 hover:text-foreground focus-visible:opacity-100 data-popup-open:opacity-100"
                      aria-label={t("More for {name}", { name: r.label })}><Ellipsis className="size-3.5" /></button>} />
                  <DropdownMenuContent align="end" className="w-52">
                    <DropdownMenuItem className="row-pin" onClick={() => togglePin(r.key)}>{pinned.has(r.key) ? <><PinOff />{t("Unpin")}</> : <><Pin />{t("Pin to top")}</>}</DropdownMenuItem>
                    {!r.key.startsWith("ws:") && <DropdownMenuItem className="row-window" onClick={() => invoke("open_window", { target: r.space ? { space: r.space } : { chat: r.key.slice(5) } }).catch(() => {})}>
                      <AppWindow />{t("Open in new window")}</DropdownMenuItem>}
                    {isChat && r.key.startsWith("chat:") && <DropdownMenuItem className="row-tile" onClick={() => onSelectChat(r.key.slice(5), true)}><Columns2 />{t("Open side by side")}</DropdownMenuItem>}
                    {r.key.startsWith("chat:") && <DropdownMenuItem className="row-rename" onClick={() => setNaming({ kind: "rename", item: r.key, name: r.label })}><Pencil />{t("Rename")}</DropdownMenuItem>}
                    {r.key.startsWith("chat:") && <DropdownMenuItem className="row-fork" onClick={() => fork(r.key.slice(5))}><GitFork />{t("Fork into a new chat")}</DropdownMenuItem>}
                    {!r.key.startsWith("ws:") && <DropdownMenuItem className="row-link" onClick={() => copyLink(r.key)}><Link2 />{t("Copy link")}</DropdownMenuItem>}
                    {r.items.some((i) => i.seen) && !r.sel && <DropdownMenuItem className="row-unread" onClick={() => onMarkUnread(r.items.map((i) => i.id))}><Mail />{t("Mark as unread")}</DropdownMenuItem>}
                    {r.space && <DropdownMenuItem className="row-archive" onClick={() => toggleArchive(r.space!)}>
                      {archived.has(r.space) ? <><ArchiveRestore />{t("Unarchive")}</> : <><Archive />{t("Archive")}</>}</DropdownMenuItem>}
                    {r.space && <DropdownMenuItem className="row-delete" variant="destructive" disabled={isLive(r.status)} onClick={() => setDeleting({ space: r.space!, name: r.label })}><Trash2 />{t("Delete…")}</DropdownMenuItem>}
                    <DropdownMenuSeparator />
                    {snoozedTill(r.key) ? <DropdownMenuItem className="row-wake" onClick={() => snoozeRow(r.key, 0)}><AlarmClockOff />{t("Wake now")}</DropdownMenuItem> : (
                      <DropdownMenuGroup>
                        <DropdownMenuLabel>{t("Snooze")}</DropdownMenuLabel>
                        {([["later", "Later today"], ["tomorrow", "Tomorrow"], ["week", "Next week"]] as const).map(([k, label]) => {
                          const at = snoozeTimes()[k]
                          return <DropdownMenuItem key={k} className={"row-snooze-" + k} onClick={() => snoozeRow(r.key, at)}>
                            <AlarmClock />{t(label)}<span className="ml-auto text-xs text-muted-foreground">{when(at)}</span></DropdownMenuItem>
                        })}
                      </DropdownMenuGroup>)}
                    <DropdownMenuSeparator />
                    <DropdownMenuGroup>
                      <DropdownMenuLabel>{t("Move to section")}</DropdownMenuLabel>
                      {org.sections.map((s) => (
                        <DropdownMenuItem key={s.name} className="row-move" data-section={s.name} onClick={() => moveTo(r.key, s.name)}>
                          <span className="flex-1 truncate">{s.name}</span>{sectionOf.get(r.key) === s.name && <Check className="text-brand" />}
                        </DropdownMenuItem>
                      ))}
                      {sectionOf.has(r.key) && <DropdownMenuItem className="row-unsection" onClick={() => moveTo(r.key, null)}><X />{t("No section")}</DropdownMenuItem>}
                      <DropdownMenuItem className="row-new-section" onClick={() => setNaming({ kind: "section", item: r.key })}><Plus />{t("New section…")}</DropdownMenuItem>
                    </DropdownMenuGroup>
                  </DropdownMenuContent>
                </DropdownMenu>
              </div>
            )})}
          </div>
        ))}
      </div>
      {!isChat && filter === "all" && !picking && <SyncedRuns repo={repo} q={q} />}
      <DeleteRunDialog space={deleting?.space ?? null} name={deleting?.name || ""} onClose={() => setDeleting(null)} />
      <ConfirmDialog id="archive-confirm" open={!!archAsk} onCancel={() => setArchAsk(null)} onConfirm={() => archAsk && toggleArchive(archAsk, true)}
        title={t("Archive {name}?", { name: base(archAsk || "") })} confirm={t("Archive")}
        description={t("It is still working: archiving hides it from the list but does not stop it. Stop it first if it should not go on.")} />
      {picking && <div className="sticky bottom-0 bg-sidebar"><BulkBar id="list-bulk" working={rows.filter((r) => isLive(r.status)).map((r) => r.key)} keys={picked.filter((k) => rows.some((r) => r.key === k))} org={org} set={set} onDone={() => onChanged?.()} onClear={stopPicking}
        archivedChats={chats.filter((c) => c.archived).map((c) => c.id)} /></div>}
      <span id="section-hint" className="sr-only">{keysOf("rail-up") && keysOf("rail-down") && t("Press {up} or {down} to move the section.", { up: keysOf("rail-up", true), down: keysOf("rail-down", true) })}</span>
      <NameDialog title={naming?.kind === "section" ? t("New section") : naming?.kind === "section-rename" ? t("Rename section") : naming?.kind === "rename" ? t("Rename chat") : t("Save view")} open={!!naming}
        look={naming?.kind === "view"} initial={naming?.name} onClose={() => setNaming(null)} onSave={named} />
    </div>
  )
}
