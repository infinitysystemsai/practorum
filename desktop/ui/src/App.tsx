import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { ImportSessions } from "@/components/import-sessions"
import { ConnectorBanner } from "@/components/connector-banner"
import { ChevronLeft, ChevronRight, Columns2, FolderOpen, LayoutGrid, MessagesSquare, Moon, PanelLeft, Plus, Search, Square, Sun, Workflow } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuRadioGroup, DropdownMenuRadioItem,
  DropdownMenuSeparator, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Kbd } from "@/components/ui/kbd"
import { TrustHost } from "@/components/trust-dialog"
import { Toaster } from "@/components/ui/sonner"
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip"
import { CommandMenu } from "@/components/command-menu"
import { useStopKey } from "@/components/computer-use"
import { NavMode } from "@/components/nav-mode"
import { NewRunDialog } from "@/components/new-run-dialog"
import { mergeForKey } from "@/components/merge-card"
import { ShortcutsDialog } from "@/components/shortcuts-dialog"
import { Lessons } from "@/components/lessons"
import { MacShell } from "@/components/mac-shell"
import { SetupChecklist } from "@/components/setup-checklist"
import type { HelpTopic } from "@/components/help-menu"
import { didAct } from "@/lib/academy"
import { t, tn } from "@/lib/i18n"
import { agentAllowed, agentFor, useManaged } from "@/lib/managed"
import { PANEL_IDS, PanelArea, PanelButtons, panelReady, usePanels } from "@/components/side-panels"
import { ListPanel, ProjectSwitcher, Sidebar, type Mode, type Recent, type Track } from "@/components/sidebar"
import { TileGrid, type Split } from "@/components/tile-grid"
import { applyAppearance } from "@/lib/appearance"
import { base, inDir, isLive, repoOf, runName } from "@/lib/format"
import { cn } from "@/lib/utils"
import { asTableKey, keysOf, withKeys } from "@/lib/shortcuts"
import { inboxKinds, isDark, loadSettings, mergeChoice, mergeDefault, migrateChatDefault, normalizeTheme, readCache, saveSettings, writeCache, type NotifyKind, type Settings, type Theme } from "@/lib/settings"
import { invoke, notify, onEvent, watch, type Automation, type AutomationEvent, type ChatSummary, type InboxItem, type LogRecord, type Project, type RunData, type RunSummary,
  type Target } from "@/lib/tauri"
import { AutomationsView, offerPause, type AutomationRequest } from "@/views/automations-view"
import { ChatView } from "@/views/chat-view"
import { notifyDesk } from "@/components/desk-view"
import { tellStopKeys, useDesk } from "@/lib/desk"
import { InboxView } from "@/views/inbox-view"
import { ReadinessView } from "@/views/readiness-view"
import { PrTile, prOfTile, prTileId, ReviewsView, type PrRow } from "@/views/reviews-view"
import { SessionsView } from "@/views/sessions-view"
import { SyncedRunSheet } from "@/components/synced-run"
import { openSynced, useSettingsSync } from "@/lib/sync"
import { useAutoFix } from "@/views/pr-panels"
import { RunView } from "@/views/run-view"
import { SETTINGS_TABS, SettingsView } from "@/views/settings-view"
import { SETTINGS_INDEX } from "@/views/settings-search"
import { StatsView } from "@/views/stats-view"
import { useTrackRequests, TracksView } from "@/views/tracks-view"
import { FindBar } from "@/components/find-bar"
import { WikiView } from "@/views/wiki-view"
import { validSetting } from "@/components/rich-card"
import { Contained } from "@/components/error-boundary"
import { toastError, errorText } from "@/lib/errors"
import { COMPUTER } from "@/lib/platform"

const sawRunning = new Set<string>(), autoPrFired = new Set<string>()  // auto-PR: only runs seen running, once each
const POPUP = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]'
/** A ⌘ key as if typed where the focus is: a menu item whose key the page answers runs the page's own handler. It is
 *  the table key, whatever key Settings › Shortcuts gave it or whether it is turned off: the menu item was clicked. */
const pressKey = (key: string, shift = false) => (document.activeElement || document.body)
  .dispatchEvent(asTableKey(new KeyboardEvent("keydown", { key: shift ? key.toUpperCase() : key, metaKey: true, shiftKey: shift, bubbles: true, cancelable: true })))
const FIND_MODES = ["runs", "inbox", "wiki", "reviews"]   // pages ⌘F searches; Settings has its own field search
// chats side by side: 1 (the plain single view), 2 or 4 cells; remembered
type Tiles = { layout: 1 | 2 | 4; ids: string[]; split?: Split }
const TILES_KEY = "practorum.chatTiles"
const pct = (n: unknown) => (typeof n === "number" && n >= 20 && n <= 80 ? n : 50)
function loadTiles(): Tiles {
  try {
    const t = JSON.parse(localStorage.getItem(TILES_KEY) || "null")
    if ([1, 2, 4].includes(t?.layout) && Array.isArray(t.ids)) return { layout: t.layout, ids: t.ids.filter((x: unknown) => typeof x === "string").slice(0, 4),
      split: { col: pct(t.split?.col), row: pct(t.split?.row) } }
  } catch { /* a bad value: start plain */ }
  return { layout: 1, ids: [] }
}

function Empty({ icon: Icon, title, text, action }: { icon: typeof Workflow; title: string; text: string; action?: React.ReactNode }) {
  return (
    <div id="empty" className="flex h-full flex-col items-center justify-center gap-3 p-8 text-center">
      <span className="flex size-11 items-center justify-center rounded-xl border bg-card text-muted-foreground"><Icon className="size-5" /></span>
      <div><p className="text-sm font-medium">{t(title)}</p><p className="mt-1 max-w-sm text-sm text-muted-foreground">{t(text)}</p></div>
      {action}
    </div>
  )
}

export default function App() {
  const [settings, setSettings] = useState<Settings>(() => {
    const s = loadSettings(), m = migrateChatDefault(s)
    if (m !== s) saveSettings(m)
    return m
  })
  const settingsRef = useRef(settings); settingsRef.current = settings
  const update = useCallback((p: Partial<Settings>) => setSettings((s) => { const n = { ...s, ...p }; saveSettings(n); return n }), [])
  useSettingsSync(settings, update)
  const [lessonsOpen, setLessonsOpen] = useState(false), [setupOpen, setSetupOpen] = useState(false)
  const home = settings.practorumHome || ""
  // the core keeps the location the user confirmed (a new one is asked about natively); after a No, Settings shows
  // the one the core kept again
  useEffect(() => {
    invoke("set_engine_home", { home }).catch(() => invoke<string>("get_engine_home").then((h) => { if (typeof h === "string" && h !== home) update({ practorumHome: h }) }, () => {}))
  }, [home])  // eslint-disable-line react-hooks/exhaustive-deps
  // a settings card in a transcript, after the user said yes: the same setter the Settings page uses, checked again;
  // all of a card's changes in one write, or none
  useEffect(() => {
    const h = (e: Event) => { const d = (e as CustomEvent<{ changes?: Record<string, unknown>; applied: boolean }>).detail
      const c = Object.entries(d.changes || {})
      if (c.length && c.every(([k, v]) => validSetting(k, v))) { update(Object.fromEntries(c)); d.applied = true } }
    addEventListener("practorum:apply-setting", h); return () => removeEventListener("practorum:apply-setting", h)
  }, [update])

  // theme (dark / light / follow the system), color preset, accent, fonts, text size, density, motion
  const theme = normalizeTheme(settings.theme)
  const [, schemeChanged] = useState(0), dark = isDark(theme)
  useEffect(() => { applyAppearance(settings) }, [settings, dark])   // every appearance change shows at once
  // macOS blurs the desktop behind the window only while the translucent sidebar is on (the page is solid otherwise)
  const vibrancy = !!settings.vibrancy && settings.preset !== "contrast"
  useEffect(() => { invoke("set_vibrancy", { on: vibrancy }).catch(() => {}) }, [vibrancy])
  useEffect(() => {
    if (theme !== "system") return
    const mq = matchMedia("(prefers-color-scheme: dark)"), f = () => schemeChanged((n) => n + 1)
    mq.addEventListener("change", f); return () => mq.removeEventListener("change", f)
  }, [theme])
  useEffect(() => {   // macOS Increase Contrast turned on or off while the app runs
    const mq = matchMedia("(prefers-contrast: more)"), f = () => applyAppearance(settingsRef.current)
    mq.addEventListener("change", f); return () => mq.removeEventListener("change", f)
  }, [])

  const [mode, setModeState] = useState<Mode>("runs")
  const [settingsTab, setSettingsTab] = useState("general")
  const [addingConnector, setAddingConnector] = useState(false), [addingAuto, setAddingAuto] = useState(false)
  const [newRunOpen, setNewRunOpen] = useState(false), [paletteOpen, setPaletteOpen] = useState(false), [keysOpen, setKeysOpen] = useState(false)
  const [nav, setNav] = useState(false)   // keyboard navigation (⌘;)
  // another window of the app saved settings: take them, so both windows show and save the same
  useEffect(() => {
    const h = (e: StorageEvent) => { if (e.key === "practorum.settings") setSettings(loadSettings()) }
    addEventListener("storage", h); return () => removeEventListener("storage", h)
  }, [])

  // ---------- projects ----------
  const [projects, setProjects] = useState<Project[]>([]), projectsRef = useRef<Project[]>([])
  projectsRef.current = projects

  // ---------- runs ----------
  const [repo, setRepoState] = useState(""), repoRef = useRef("")
  const [runs, setRuns] = useState<RunSummary[]>([]), [runsStale, setRunsStale] = useState(false)   // stale: the cached list, until the core answers
  const [runsLoading, setRunsLoading] = useState(false)   // no list known for this repo yet: skeleton rows
  const cachedRuns = () => readCache<{ repo: string; runs: RunSummary[] }>("runs", (v) => Array.isArray((v as { runs?: unknown }).runs), { repo: "", runs: [] })
  const keepRuns = (r: string, list: RunSummary[]) => writeCache("runs", { repo: r, runs: list })
  const [space, setSpace] = useState<string | null>(null), spaceRef = useRef<string | null>(null)
  const [runData, setRunData] = useState<RunData | null>(null)
  const [prLinks, setPrLinks] = useState<Record<string, string>>({})  // run space -> PR opened in this session
  const pollSt = useRef({ timer: 0, last: "", sig: "", until: 0, log: [] as LogRecord[], gen: 0,
    pushed: false, busy: null as Promise<void> | null, again: false }), deciding = useRef(false)

  const [runsErr, setRunsErr] = useState(""), [runErr, setRunErr] = useState("")   // a list or a run that could not be read: said, the last one kept
  const loadRuns = useCallback(async () => {
    const r = repoRef.current
    if (!r) { setRuns([]); return }
    let list: RunSummary[]
    try { list = await invoke<RunSummary[]>("list_runs", { repo: r }); keepRuns(r, list) }
    catch (e) { if (r === repoRef.current) { setRunsErr(errorText(e)); setRunsLoading(false) } return }   // not "no runs": the list shown stays
    if (r === repoRef.current) { setRuns(list); setRunsStale(false); setRunsLoading(false); setRunsErr("") }
  }, [])

  const openPr = useCallback(async (draft = false, base?: string) => {
    const sp = spaceRef.current; if (!sp) return
    const s = settingsRef.current
    try {
      const msg = await invoke<string>("open_pr", { repo: repoOf(sp), space: sp, base: base || s.prBase || "main", draft, line: s.prLine !== false, homeOverride: s.practorumHome || "" })
      if (/^https?:\/\//.test(msg)) { setPrLinks((m) => ({ ...m, [sp]: msg })); toast.success(t("PR opened")) }
      else toast.error(msg)
    } catch (e) { toast.error(t("Could not open PR: {error}", { error: errorText(e) })) }
  }, [])

  // One read at a time: a change pushed during a read is read right after it.
  const poll = useCallback((): Promise<void> => {
    const p = pollSt.current
    if (p.busy) { p.again = true; return p.busy }
    const read = async () => {
      const sp = spaceRef.current; if (!sp) return
      let d: RunData
      const base = p.log
      try { d = await invoke<RunData>("read_run", { space: sp, logGen: p.gen || null, logFrom: base.length }) }
      catch (e) {   // said where the run shows; one that was working is read again
        if (sp !== spaceRef.current) return
        setRunErr(errorText(e)); clearTimeout(p.timer)
        if (isLive(p.last)) p.timer = window.setTimeout(poll, 3000)
        return
      }
      if (sp !== spaceRef.current) return  // another run was selected while this read was in flight
      setRunErr("")
      // the backend sends only the records after `base`, unless it read the log again from the start
      p.log = d.logFrom ? base.concat(d.log || []) : (d.log || []); p.gen = d.logGen || 0
      d = { ...d, log: p.log }
      if (p.last && d.status !== p.last) loadRuns()  // the list dot and the filters follow the badge
      p.last = d.status
      // the log only grows, so its length stands for its content
      const sig = JSON.stringify([d.status, d.error, d.brief, d.features, d.merges, d.tree, (d.log || []).length])
      if (sig !== p.sig) { p.sig = sig; setRunData(d) }  // nothing changed: no render at all
      if (d.status === "running" || d.status === "merge_waiting") sawRunning.add(sp)
      clearTimeout(p.timer)
      // after a resume the old end record is still the last one for a moment: keep looking
      // (with pushed changes the timer is only a fallback for a missed event)
      if (isLive(d.status) || Date.now() < p.until)
        p.timer = window.setTimeout(poll, p.pushed ? 5000 : d.status === "paused" ? 3000 : 600)
      else if (d.status === "done" && settingsRef.current.autoPr && sawRunning.has(sp) && !autoPrFired.has(sp)) {
        autoPrFired.add(sp); openPr()  // auto-PR only for a run we watched finish, once
      }
    }
    p.busy = (async () => {
      try { do { p.again = false; await read() } while (p.again) } finally { p.busy = null }
    })()
    return p.busy
  }, [loadRuns, openPr])
  const repoll = useCallback(() => { clearTimeout(pollSt.current.timer); poll() }, [poll])

  const selectRun = useCallback((sp: string) => {
    spaceRef.current = sp; setSpace(sp); setRunData(null); setRunErr("")
    Object.assign(pollSt.current, { last: "", sig: "", log: [], gen: 0, pushed: false })
    watch("watch_run", { space: sp }).then((ok) => { if (sp === spaceRef.current) pollSt.current.pushed = ok })
    repoll(); loadRuns()
  }, [repoll, loadRuns])

  const setRepo = useCallback((r: string) => {
    if (r === repoRef.current) { loadRuns(); return }  // same repo: just refresh
    repoRef.current = r; setRepoState(r)
    if (spaceRef.current) invoke("unwatch", { target: spaceRef.current }).catch(() => {})
    spaceRef.current = null; setSpace(null); setRunData(null); clearTimeout(pollSt.current.timer)  // the open run belongs to the old repo
    if (r) watch("watch_runs", { repo: r })
    const p = projectsRef.current.find((x) => x.repo === r)
    if (r) update({ recentRepos: [r, ...(settingsRef.current.recentRepos || []).filter((x) => x !== r)].slice(0, 8), ...(p ? { project: p.name } : {}) })
    const c = cachedRuns()
    setRuns(r && c.repo === r ? c.runs : []); setRunsStale(!!r && c.repo === r && c.runs.length > 0); setRunsLoading(!!r && !(c.repo === r && c.runs.length)); loadRuns()
  }, [loadRuns, update])
  const addProject = useCallback(async (name: string, dir: string) => {
    const list = await invoke<Project[]>("save_project", { project: { name, repo: dir, defaults: {} }, previous: null })
    setProjects(list); projectsRef.current = list
    const p = list.find((x) => x.name === name); if (p) setRepo(p.repo)
    didAct("project-added")
  }, [setRepo])
  const removeProject = useCallback(async (p: Project) => {
    try { setProjects(await invoke<Project[]>("delete_project", { name: p.name })); toast.success(t("Removed {name}; its repo and runs are untouched", { name: p.name })) }
    catch (e) { toastError(e, t("Could not remove the project")) }
  }, [])
  const saveProject = useCallback(async (p: Project, previous: string) => {
    const was = projectsRef.current.find((x) => x.name === previous)?.archived
    const list = await invoke<Project[]>("save_project", { project: p, previous })
    setProjects(list); projectsRef.current = list
    if (settingsRef.current.project === previous && p.name !== previous) update({ project: p.name })
    if (p.archived && !was) toast.success(t("Archived {name}: its runs are kept", { name: p.name }))   // not on a rename of an archived one
  }, [update])
  const project = projects.find((p) => p.repo === repo)
  const saveDefaults = useCallback(async (defaults: NonNullable<Project["defaults"]>) => {
    const p = projectsRef.current.find((x) => x.repo === repoRef.current); if (!p) return
    try { setProjects(await invoke<Project[]>("save_project", { project: { ...p, defaults }, previous: p.name })); toast.success(t("Saved as the defaults of {name}", { name: p.name })) }
    catch (e) { toastError(e, t("Could not save it")) }
  }, [])
  // a project's saved defaults win over the app's
  const managed = useManaged()
  const runSettings = useMemo(() => {
    const s = { ...settings, ...(project?.defaults || {}) }
    const own = s.engine || "claude-code", engine = agentFor(own)   // an agent that the user's company does not allow is not proposed
    return { ...s, engine, ...(engine !== own && { model: "", planModel: "" }), validator: agentAllowed(s.validator || "") ? s.validator : "" }
  }, [settings, project, managed])
  const runSettingsRef = useRef(runSettings); runSettingsRef.current = runSettings
  // the project menu (it has Add project) is in the open sidebar: a folded one opens first
  const browse = () => {
    if (settingsRef.current.sidebarHidden) update({ sidebarHidden: false })
    const open = (tries: number) => { const b = document.querySelector<HTMLElement>("#repo"); if (b) b.click(); else if (tries) requestAnimationFrame(() => open(tries - 1)) }
    open(30)
  }

  // first start: the recent repos become projects, the latest one open (once; never over existing projects)
  const [projectsIn] = useState(() => { let done = () => {}; const p = new Promise<void>((r) => { done = r }); return { p, done } })   // a new chat waits for it
  useEffect(() => {
    (async () => {
      let list = (await invoke<Project[] | null>("list_projects").catch(() => null)) || []
      const s = settingsRef.current, recent = s.recentRepos || []
      if (!list.length && !s.projectsMigrated) {
        for (const r of [...recent].reverse()) {
          let name = base(r)
          for (let n = 2; list.some((p) => p.name.toLowerCase() === name.toLowerCase()); n++) name = `${base(r)} ${n}`
          try { list = await invoke<Project[]>("save_project", { project: { name, repo: r, defaults: {} }, previous: null }) || list }
          catch { /* a recent repo that is gone or no longer a git repo */ }
        }
        update({ projectsMigrated: true })
      }
      setProjects(list); projectsRef.current = list
      const open = list.find((p) => p.name === s.project) || list.find((p) => recent[0] && p.repo === recent[0]) || list[0]
      if (open && !repoRef.current) setRepo(open.repo)
      projectsIn.done()
    })()
  }, [setRepo, update, projectsIn])

  // proceed: past a readiness gate that blocked; steps: a raised step cap, which the engine saves in the run
  const resumeRun = useCallback(async (proceed?: boolean, steps?: number) => {
    const sp = spaceRef.current; if (!sp) return
    try {
      await invoke("resume_run", { space: sp, homeOverride: settingsRef.current.practorumHome || "", proceed: !!proceed, budgetSteps: steps ?? null })
      pollSt.current.until = Date.now() + 5000
      toast.success(proceed ? t("Resuming past the readiness gate") : t("Resuming the run"))
    } catch (e) { toast.error(t("Could not resume: {error}", { error: errorText(e) })) }
    repoll()
  }, [repoll])
  const reviseRun = useCallback(async (feedback: string) => {   // false: the feedback stays in its box
    const sp = spaceRef.current; if (!sp) return false
    let ok = false
    try {
      await invoke("revise_run", { space: sp, feedback, homeOverride: settingsRef.current.practorumHome || "" })
      toast.success(t("Planning again with your changes")); ok = true
      pollSt.current.until = Date.now() + 8000   // the old plan_ready stays the last record until the new plan starts
    } catch (e) { toast.error(t("Could not ask for changes: {error}", { error: errorText(e) })) }
    repoll()
    return ok
  }, [repoll])
  const [followUp, setFollowUp] = useState("")   // a brief handed to New run (e.g. review comments on a run)
  const wakeRun = useCallback(async () => {
    const sp = spaceRef.current; if (!sp) return
    try { await invoke("wake_run", { space: sp }); toast.success(t("Going on now")) }
    catch (e) { toast.error(t("Could not resume: {error}", { error: errorText(e) })) }
    pollSt.current.until = Date.now() + 5000; repoll()
  }, [repoll])
  const pauseRun = useCallback(async () => {
    const sp = spaceRef.current; if (!sp) return
    try { await invoke("pause_run", { space: sp }); toast.success(t("Pausing: the builds in progress finish first")) }
    catch (e) { toast.error(t("Could not pause: {error}", { error: errorText(e) })) }
    repoll()
  }, [repoll])
  const stopRun = useCallback(async () => {
    const sp = spaceRef.current; if (!sp) return
    try { await invoke("stop_run", { space: sp }) } catch (e) { toast.error(t("Could not stop it: {error}", { error: errorText(e) })) }
    repoll()
  }, [repoll])
  const decide = useCallback(async (cmd: "approve_run" | "reject_run") => {
    const sp = spaceRef.current
    if (!sp || deciding.current) return  // one approve/reject at a time, also for a double click
    deciding.current = true
    try { await invoke(cmd, { space: sp, homeOverride: settingsRef.current.practorumHome || "" }); toast.success(cmd === "approve_run" ? t("Building the plan") : t("Plan rejected")); if (cmd === "approve_run") didAct("plan-approved") }
    catch (e) { toast.error(t("Could not do that: {error}", { error: errorText(e) })) }
    // stay guarded until the new status is read: until then the bar (and ⌘↵) would offer it again
    if (sp === spaceRef.current) { clearTimeout(pollSt.current.timer); await poll() }  // follow the builder, or show the rejected run
    deciding.current = false
  }, [poll])

  // Watch every run of the chosen repo, so a plan that waits or a run that ends is noticed even
  // when it is not on screen. Only changes seen while the app watches are reported.
  const seen = useRef({ repo: "", status: new Map<string, string>(), merges: new Map<string, string[]>() })
  useEffect(() => {
    const MSG: Record<string, [NotifyKind, string, string]> = {
      awaiting: ["plan", "Plan ready for review", "Nothing is built until you approve it."],
      done: ["done", "Run finished", "All features passed their checks and are merged."],
      failed: ["failed", "Run failed", "Open the run to see why."],
      paused: ["paused", "Run paused", "It waits for the agent's usage limit to lift, or for you to resume it."],
    }
    const tick = async () => {
      const r = repoRef.current; if (!r) return
      let list: RunSummary[]
      try { list = await invoke<RunSummary[]>("list_runs", { repo: r }) } catch { return }
      if (r !== repoRef.current) return
      keepRuns(r, list); setRunsStale(false)
      const known = seen.current.repo === r   // the first look at a repo only sets the baseline
      seen.current.repo = r
      for (const run of list) {
        const before = seen.current.status.get(run.space)
        if (known && before !== run.status && MSG[run.status]) notify(MSG[run.status][0], t(MSG[run.status][1]), `${runName(run)} · ${t(MSG[run.status][2])}`, { space: run.space })
        seen.current.status.set(run.space, run.status)
        // one for each merge: the status stays the same when another one waits
        const now = run.merges || [], asked = seen.current.merges.get(run.space) || []
        for (const m of now) if (known && !asked.includes(m))
          notify("merge", t("A merge waits for your yes"), `${runName(run)} · ${m.split("@")[0]}`, { space: run.space }, m)
        seen.current.merges.set(run.space, now)
      }
      setRuns((old) => (JSON.stringify(old) === JSON.stringify(list) ? old : list))
    }
    const timer = setInterval(tick, 4000)
    const off = onEvent<string>("runs-changed", (r) => { if (r === repoRef.current) tick() })
    return () => { clearInterval(timer); off() }
  }, [])
  useEffect(() => onEvent<string>("run-changed", (sp) => { if (sp === spaceRef.current) repoll() }), [repoll])

  // An automation that ran by itself: its newest history entry, checked once a minute (the first look is the baseline)
  useEffect(() => {
    const last = new Map<string, string>()
    const tick = async () => {
      const home = settingsRef.current.practorumHome || ""
      const autos = await invoke<Automation[] | null>("list_automations", { homeOverride: home }).catch(() => null) || []
      invoke("set_tray_paused", { paused: autos.length > 0 && autos.every((a) => a.paused) }).catch(() => {})   // the menu-bar item's tick
      for (const a of autos) {
        const h = (await invoke<AutomationEvent[] | null>("automation_history", { name: a.name, homeOverride: home }).catch(() => null) || [])[0]
        if (!h) continue
        if (last.has(a.name) && last.get(a.name) !== h.ts && h.outcome === "ran")
          notify("automation", h.status === "done" ? t("Automation finished") : t("Automation failed"), `${a.name} · ${h.status || ""}`, { automation: a.name })
        last.set(a.name, h.ts)
      }
    }
    tick(); const timer = setInterval(tick, 60000); return () => clearInterval(timer)
  }, [])

  // ---------- chats ----------
  const [chats, setChats] = useState<ChatSummary[]>(() => readCache("chats", Array.isArray, [])), chatsLoaded = useRef(false)
  const [chatsStale, setChatsStale] = useState(() => readCache<unknown[]>("chats", Array.isArray, []).length > 0)
  const [chatsLoading, setChatsLoading] = useState(() => !readCache<unknown[]>("chats", Array.isArray, []).length)
  const [chat, setChat] = useState<string | null>(null), chatRef = useRef<string | null>(null)
  chatRef.current = chat
  const [chatsErr, setChatsErr] = useState("")
  const loadChats = useCallback(async () => {
    // a failed read keeps the list (and so every chat tile): an empty one would look like "no chats" and close the tiles
    try { const list = await invoke<ChatSummary[]>("list_chats"); setChats(list); writeCache("chats", list); chatsLoaded.current = true; setChatsErr(""); setChatsStale(false) }
    catch (e) { setChatsErr(errorText(e)) }
    setChatsLoading(false)
  }, [])
  useEffect(() => { loadChats() }, [loadChats])   // the sidebar shows the recent chats in every view
  const [tiles, setTilesState] = useState<Tiles>(loadTiles), tilesRef = useRef(tiles)
  const setTiles = useCallback((t: Tiles) => { tilesRef.current = t; setTilesState(t); try { localStorage.setItem(TILES_KEY, JSON.stringify(t)) } catch { /* storage full: kept for this session only */ } }, [])
  const grid = tiles.layout > 1
  // a tile holds a chat (its id) or a pull request (prTileId); ⌘-click, "Open in tile" or a PR's own button adds a cell, growing 1 → 2 → 4
  const addTile = useCallback((id: string) => {
    const cur = tilesRef.current
    const ids = cur.layout > 1 ? [...cur.ids] : [chatRef.current].filter((x): x is string => !!x && x !== id)
    if (!ids.includes(id)) {
      if (ids.length >= 4) { toast.error(t("At most 4 tiles side by side: close a tile first")); return false }
      ids.push(id)
    }
    setTiles({ ...cur, layout: ids.length > 2 || cur.layout === 4 ? 4 : 2, ids })
    return true
  }, [setTiles])
  // a list row dropped on a cell: it takes that cell (a tile already shown swaps places with it)
  const dropTile = useCallback((cell: number, id: string) => {
    const t = tilesRef.current, ids = [...t.ids], from = ids.indexOf(id)
    if (from >= 0) [ids[from], ids[cell]] = [ids[cell], ids[from]]
    else if (cell < ids.length) ids[cell] = id
    else ids.push(id)
    setTiles({ ...t, ids: ids.filter(Boolean) })
  }, [setTiles])
  // a chat picked from the list: in the grid it takes the active cell (or shows where it already is)
  const selectChat = useCallback((id: string, tile = false) => {
    const t = tilesRef.current
    if (tile) { if (!addTile(id)) return }
    else if (t.layout > 1 && !t.ids.includes(id)) {
      const ids = [...t.ids], at = ids.indexOf(chatRef.current || "")
      if (at >= 0) ids[at] = id; else if (ids.length < t.layout) ids.push(id); else ids[0] = id
      setTiles({ ...t, ids })
    }
    setChat(id); loadChats()
  }, [loadChats, setTiles, addTile])
  const setLayout = useCallback((layout: 1 | 2 | 4) => {
    const cur = chatRef.current, ids = [...new Set([...(cur ? [cur] : []), ...tilesRef.current.ids])]
    setTiles({ ...tilesRef.current, layout, ids: layout === 1 ? ids : ids.slice(0, layout) })
  }, [setTiles])
  const closeTile = useCallback((id: string) => {
    const ids = tilesRef.current.ids.filter((x) => x !== id)
    setTiles({ ...tilesRef.current, layout: ids.length <= 1 ? 1 : tilesRef.current.layout, ids })
    if (chatRef.current === id) setChat(ids.find((x) => !prOfTile(x)) || null)
  }, [setTiles])
  // a deleted chat leaves its cell; with no chat open, the grid's first one is
  useEffect(() => {
    if (!chatsLoaded.current) return
    const t = tilesRef.current, ids = t.ids.filter((x) => prOfTile(x) || chats.some((c) => c.id === x))
    if (ids.length !== t.ids.length) setTiles({ ...t, ids })
  }, [chats, setTiles])
  useEffect(() => { const first = tiles.ids.find((x) => !prOfTile(x)); if (grid && !chat && first) setChat(first) }, [grid, chat, tiles.ids])
  // a chat left while its turn runs or its queue waits keeps a hidden view, so the queue goes out when the turn ends and
  // the reply-ready notice comes; it goes once nothing is left to do or the chat is shown again
  const busyChats = useRef(new Set<string>()), [bg, setBg] = useState<string[]>([])
  const onBusy = useCallback((id: string, on: boolean) => {
    if (on) { busyChats.current.add(id); return }
    busyChats.current.delete(id); setBg((b) => (b.includes(id) ? b.filter((x) => x !== id) : b))
  }, [])
  const shownChats = (grid ? tiles.ids.filter((x) => !prOfTile(x)) : chat ? [chat] : []).join("\n"), shownBefore = useRef<string[]>([])
  useEffect(() => {
    const now = shownChats ? shownChats.split("\n") : [], left = shownBefore.current.filter((x) => !now.includes(x) && busyChats.current.has(x))
    shownBefore.current = now
    setBg((b) => { const n = [...new Set([...b.filter((x) => !now.includes(x)), ...left])]; return n.join() === b.join() ? b : n })
  }, [shownChats])

  useEffect(() => { didAct(`view:${mode}`) }, [mode])   // a lesson step may wait for a view to open
  const setMode = useCallback((m: Mode) => {
    setModeState(m)
    if (m === "chat") loadChats(); else if (m === "runs") loadRuns()
  }, [loadChats, loadRuns])
  const newRun = useCallback(async () => {
    if (repoRef.current) setNewRunOpen(true)
    else { toast.error(t("Choose a project first")); setMode("runs") }
  }, [setMode])
  const newChat = useCallback(async (): Promise<string | undefined> => {   // the new chat's id; none when it failed
    try {
      await projectsIn.p   // a practorum://new link that starts the app comes before the project is open
      const id = await invoke<string>("new_chat", { engine: runSettingsRef.current.engine || "claude-code", model: "", cwd: repoRef.current })
      setMode("chat"); selectChat(id)
      setTimeout(() => (document.querySelector("#chat-input") as HTMLElement | null)?.focus(), 50)
      return id
    } catch (e) { toast.error(t("Could not create chat: {error}", { error: errorText(e) })) }
  }, [setMode, selectChat, projectsIn])
  // ---------- tracks (the sidebar's recent ones; the page reads its own) ----------
  const [tracks, setTracks] = useState<Track[]>([]), [wsOpen, setWsOpen] = useState<{ id: string; n: number; task?: string } | null>(null)
  const clearWsOpen = useCallback(() => setWsOpen(null), [])
  const loadTracks = useCallback(() => { invoke<Track[] | null>("list_tracks").then((l) => setTracks(l || []), () => {}) }, [])
  useEffect(() => { loadTracks() }, [loadTracks, mode])
  // ---------- inbox ----------
  const [inbox, setInbox] = useState<InboxItem[]>([])
  const [inboxAll, setInboxAllState] = useState(false), inboxAllRef = useRef(false)   // the All view: done items too
  const wsTold = useRef({ ready: false, ids: new Set<string>() })
  const loadInbox = useCallback(async () => {
    let list: InboxItem[]
    try { list = (await invoke<InboxItem[] | null>("list_inbox", { kinds: inboxKinds(settingsRef.current), all: inboxAllRef.current })) || [] } catch { return }
    setInbox((old) => (JSON.stringify(old) === JSON.stringify(list) ? old : list))
    // wave 4: a new message from a track's orchestrator is also a notification (the first look is the baseline)
    const told = wsTold.current, fresh = list.filter((i) => i.kind === "track_message" && !i.seen && !i.done && !told.ids.has(i.id))
    if (told.ready) for (const i of fresh) notify("chat", i.title, i.text, { track: i.track })
    fresh.forEach((i) => told.ids.add(i.id)); told.ready = true
  }, [])
  // an agent asks for a yes in another app: one notification, and its Inbox item at once
  const desk = useDesk(), deskAsks = desk.map((r) => r.question?.id || "").join(), titles = useRef<(chat: string) => string>(() => "")
  titles.current = (c) => chats.find((x) => x.id === c)?.title || t("chat")
  useEffect(() => { notifyDesk(desk, titles.current) }, [desk])
  const asksBefore = useRef(deskAsks)
  useEffect(() => { if (asksBefore.current !== deskAsks) { asksBefore.current = deskAsks; loadInbox() } }, [deskAsks, loadInbox])
  const setInboxAll = useCallback((a: boolean) => { inboxAllRef.current = a; setInboxAllState(a); loadInbox() }, [loadInbox])
  const kindsKey = inboxKinds(settings).join()
  useEffect(() => { loadInbox(); const t = setInterval(loadInbox, 5000); return () => clearInterval(t) }, [loadInbox, kindsKey])
  // what is on screen counts as seen
  useEffect(() => {
    const ids = inbox.filter((i) => !i.seen && !i.done && ((mode === "runs" && i.space && i.space === space) || (mode === "chat" && i.chat && i.chat === chat))).map((i) => i.id)
    if (ids.length) invoke("mark_inbox", { ids, done: false }).then(loadInbox, () => {})
  }, [inbox, mode, space, chat, loadInbox])
  const markUnread = useCallback((ids: string[]) => { invoke("mark_inbox", { ids, done: false, unread: true }).then(loadInbox, (e) => toastError(e, t("Could not change it"))) }, [loadInbox])
  // what the Automations page should open: an automation (from the Inbox) or a draft a chat proposed
  const [autoRequest, setAutoRequest] = useState<AutomationRequest | null>(null)
  const [prRequest, setPrRequest] = useState<{ repo: string; number: number; n: number } | null>(null)   // what Reviews opens
  const openItem = useCallback((it: Target) => {
    if (it.space) { const r = repoOf(it.space); if (r !== repoRef.current) setRepo(r); setMode("runs"); selectRun(it.space) }
    else if (it.chat) { setMode("chat"); selectChat(it.chat) }
    // an Inbox item (it has a kind) says why it needs you: the overview; a notification that it ran: its dashboard
    else if (it.automation) { setMode("automations"); setAutoRequest({ open: it.automation, tab: "kind" in it ? (it.kind === "proposal" ? "proposal" : "overview") : "dashboard" }) }
    else if (it.inbox) { setMode("inbox"); loadInbox() }   // a summary of several notifications
    else if (it.track) { setMode("tracks"); setWsOpen({ id: it.track, n: Date.now() }) }
    else if (it.repo && it.pr) { if (it.repo !== repoRef.current) setRepo(it.repo); setMode("reviews"); setPrRequest({ repo: it.repo, number: it.pr, n: Date.now() }) }
  }, [setRepo, setMode, selectRun, selectChat, loadInbox])
  useEffect(() => {   // "Review and save" on an automation a chat agent proposed: never saved without the form
    const h = (e: Event) => { const d = (e as CustomEvent<AutomationRequest["draft"]>).detail; if (d) { setMode("automations"); setAutoRequest({ draft: d }) } }
    addEventListener("practorum:automation-draft", h); return () => removeEventListener("practorum:automation-draft", h)
  }, [setMode])
  useEffect(() => {   // a deleted run leaves the list, and the screen if it is open
    const h = (e: Event) => {
      if ((e as CustomEvent<string>).detail === spaceRef.current) { spaceRef.current = null; setSpace(null); setRunData(null); clearTimeout(pollSt.current.timer) }
      loadRuns()
    }
    addEventListener("practorum:run-deleted", h); return () => removeEventListener("practorum:run-deleted", h)
  }, [loadRuns])
  useEffect(() => {   // wave 4: a run or chat that goes on as a track opens it
    const h = (e: Event) => {   // the track's id, or {id, task}: a Task n chip in one of its chats opens that task
      const d = (e as CustomEvent<string | { id: string; task?: string }>).detail, id = typeof d === "string" ? d : d?.id
      if (id) { setMode("tracks"); setWsOpen({ id, n: Date.now(), task: typeof d === "string" ? undefined : d.task }); loadTracks() }
    }
    addEventListener("practorum:open-track", h); return () => removeEventListener("practorum:open-track", h)
  }, [setMode, loadTracks])
  const unread = inbox.filter((i) => !i.seen && !i.done).length
  // the core keeps the choice where the engine reads it. With none here (a new install, or these settings were damaged)
  // the kept one is taken over, never written over
  useEffect(() => {
    const value = mergeChoice(settings.mergeApproval)
    if (value) invoke("set_merge_default", { value }).catch((e) => toastError(e, t("Could not save it")))
    else invoke<string | null>("merge_default").then((kept) => { if (kept && !settingsRef.current.mergeApproval) update({ mergeApproval: kept }) }, () => {})
  }, [settings.mergeApproval, update])
  useEffect(() => { invoke("set_badge", { count: unread }).catch(() => {}) }, [unread])   // the Dock icon; none at 0
  // a click on a notification opens what it was about
  useEffect(() => onEvent<Target>("notification-open", (t) => openItem(t)), [openItem])
  // a window opened for a run or chat (open_window) starts on it
  const opened = useRef(false)
  useEffect(() => {
    const target = (window as unknown as { __practorumOpen?: Target }).__practorumOpen
    if (target && !opened.current) { opened.current = true; openItem(target) }
  }, [openItem])
  // quitting (⌘Q or closing the last window) while work runs, or while a loop waits for its next turn, asks first
  const [quitAsk, setQuitAsk] = useState<{ runs: number; chats: number; loops?: number; tasks?: number } | null>(null), quitYes = useRef<HTMLButtonElement>(null)
  useEffect(() => onEvent<{ runs: number; chats: number; loops?: number; tasks?: number }>("quit-requested", setQuitAsk), [])
  // "Fix with agent" on a pull request: a chat in the PR's worktree, the picked comments as its first message
  const startFixChat = useCallback(async (cwd: string, message: string) => {
    const engine = "claude-code"   // the one CLI that can be told to ignore the PR's own agent settings
    const id = await invoke<string>("new_chat", { engine, model: "", cwd, untrusted: true })
    // low: PR comments can come from anyone, so the agent may edit files but asks before it runs a command
    await invoke("send_chat", { id, message, engine, model: "", spec: false, autonomy: "low", effort: "", homeOverride: settingsRef.current.practorumHome || "", attachments: [] })
    return id
  }, [])
  const fixInChat = useCallback(async (cwd: string, message: string) => {
    const id = await startFixChat(cwd, message)
    setMode("chat"); selectChat(id)
  }, [startFixChat, setMode, selectChat])
  // "Ask about this PR": one read-only chat per pull request, its first message holding the PR fenced as data
  const askInChat = useCallback(async (repo: string, number: number) => {
    const r = await invoke<{ id: string; message: string | null }>("pr_ask_chat", { repo, number })
    if (r.message) await invoke("send_chat", { id: r.id, message: r.message, engine: "claude-code", model: "", spec: false, autonomy: "off", effort: "",
      homeOverride: settingsRef.current.practorumHome || "", attachments: [] })
    loadChats(); setMode("chat"); selectChat(r.id)
  }, [loadChats, setMode, selectChat])
  useAutoFix(useCallback(async (cwd: string, message: string) => { const id = await startFixChat(cwd, message); loadChats(); return id }, [startFixChat, loadChats]),
    useCallback((id: string) => { setMode("chat"); selectChat(id) }, [setMode, selectChat]))
  useTrackRequests(settings, projects)
  const reviewer = runSettings.validator
    ? { engine: runSettings.validator, model: runSettings.validatorModel || "", effort: runSettings.validatorEffort || "" }
    : { engine: runSettings.engine || "claude-code", model: runSettings.model || "", effort: runSettings.effort || "" }

  const openConnectors = useCallback(() => { setMode("settings"); setSettingsTab("connectors") }, [setMode])

  const openPalette = useCallback(async () => { setPaletteOpen(true); loadChats(); loadRuns() }, [loadChats, loadRuns])
  const toggleSidebar = useCallback(() => update({ sidebarHidden: !settingsRef.current.sidebarHidden }), [update])
  const zoom = useCallback((to: number) => {
    const z = Math.round(Math.min(2, Math.max(0.5, to)) * 10) / 10
    update({ zoom: z }); invoke("set_zoom", { scale: z }).catch(() => {})
    toast(t("Zoom {n}%", { n: Math.round(z * 100) }), { id: "zoom" })
  }, [update])
  useEffect(() => { const z = settingsRef.current.zoom; if (z && z !== 1) invoke("set_zoom", { scale: z }).catch(() => {}) }, [])

  // ---------- back and forward (⌘[ / ⌘]) through the views opened ----------
  const hist = useRef({ list: [] as string[], at: -1 })
  const here = JSON.stringify([mode, mode === "runs" ? space : mode === "chat" ? chat : mode === "settings" ? settingsTab : null])
  useEffect(() => {
    const h = hist.current
    if (h.list[h.at] === here) return   // where back or forward went
    h.list = [...h.list.slice(0, h.at + 1), here].slice(-50); h.at = h.list.length - 1
  }, [here])
  // the menu follows this window: Back and Forward are off with nowhere to go, the sidebar item names what it will do
  // shortcut: the menu is the app's, so with several windows the last one changed wins until another changes
  const sidebarHidden = !!settings.sidebarHidden, [, setNavAt] = useState("")
  useEffect(() => {
    const h = hist.current, disabled = [...(h.at > 0 ? [] : ["back"]), ...(h.at < h.list.length - 1 ? [] : ["forward"])]
    invoke("set_menu_state", { disabled, sidebarHidden }).catch(() => {})
    setNavAt(h.at + "/" + h.list.length)   // the Back and Forward buttons follow it too
  }, [here, sidebarHidden])
  const travel = useCallback((step: -1 | 1) => {
    const h = hist.current, to = h.list[h.at + step]
    if (!to) return
    h.at += step
    const [m, x] = JSON.parse(to) as [Mode, string | null]
    setMode(m)
    if (m === "runs") {
      if (x) { const r = repoOf(x); if (r !== repoRef.current) setRepo(r); selectRun(x) }
      else { spaceRef.current = null; setSpace(null); setRunData(null) }
    } else if (m === "chat") setChat(x)
    else if (m === "settings" && x) setSettingsTab(x)
  }, [setMode, setRepo, selectRun])

  // "Pause all automations" in the menu-bar item: pauses the running ones, or resumes the ones it paused
  const pauseAll = useCallback(async () => {
    const s = settingsRef.current, home = s.practorumHome || ""
    const autos = await invoke<Automation[] | null>("list_automations", { homeOverride: home }).catch(() => null) || []
    const resume = autos.length > 0 && autos.every((a) => a.paused)
    const mine = (s.autosPausedByApp || []).filter((n) => autos.some((a) => a.name === n))
    const names = resume ? (mine.length ? mine : autos.map((a) => a.name)) : autos.filter((a) => !a.paused).map((a) => a.name)
    let failed = 0
    for (const name of names) await invoke("set_automation_paused", { name, paused: !resume, homeOverride: home }).catch(() => { failed++ })
    update({ autosPausedByApp: resume ? [] : names })
    invoke("set_tray_paused", { paused: !resume && autos.length > 0 }).catch(() => {})
    if (!autos.length) toast(t("No automations to pause"))
    else if (failed) toast.error(tn(failed, "Could not change {n} automation", "Could not change {n} automations"))
    else toast.success(resume ? tn(names.length, "Resumed {n} automation", "Resumed {n} automations") : tn(names.length, "Paused {n} automation", "Paused {n} automations"))
  }, [update])
  const zoomBy = useCallback((d: number) => zoom(d ? (settingsRef.current.zoom || 1) + d : 1), [zoom])
  // one action per id: the app menu and the menu-bar item send these (`menu`), the keyboard runs the same
  const act = useRef<(id: string) => unknown>(() => {})   // what the action returns (new-chat: its promise)
  act.current = (id: string) => {
    const go: Record<string, () => void> = {
      new: () => (mode === "chat" ? newChat() : newRun()), "new-run": newRun, "new-chat": newChat,
      inbox: () => { setMode("inbox"); loadInbox() }, runs: () => setMode("runs"), chat: () => setMode("chat"), automations: () => setMode("automations"),
      reviews: () => setMode("reviews"), tracks: () => setMode("tracks"), stats: () => setMode("stats"),
      // Edit › Find… and the panel items: the same key the page already answers, so its own conditions apply
      find: () => pressKey("f"), files: () => pressKey("e", true), terminal: () => pressKey("j"), browser: () => pressKey("b", true),
      settings: () => setMode("settings"), palette: () => (paletteOpen ? setPaletteOpen(false) : openPalette()), list: toggleSidebar,
      back: () => travel(-1), forward: () => travel(1), "zoom-in": () => zoomBy(0.1), "zoom-out": () => zoomBy(-0.1), "zoom-reset": () => zoomBy(0),
      shortcuts: () => setKeysOpen(true), "nav-mode": () => setNav((v) => !v), "pause-automations": pauseAll,
      "new-window": () => { invoke("open_window", {}).catch((e) => toast.error(t("Could not open a window: {error}", { error: errorText(e) }))) },
      close: () => (mode === "chat" && grid && tiles.ids.length > 1 && chat && tiles.ids.includes(chat) ? closeTile(chat) : invoke("close_window").catch(() => {})),
    }
    return go[id] ? go[id]() : dispatchEvent(new CustomEvent("practorum:menu", { detail: id }))   // the Mac shell's own items
  }
  // a menu-bar key over an open dialog, menu or the palette acts on the popup, never on the page behind it: ⌘W closes the
  // popup; zoom, a new window, the palette key and the menu-bar item's pause still work
  useEffect(() => onEvent<string>("menu", (id) => {
    const popup = document.querySelector(POPUP)
    if (!popup || /^(zoom-|new-window$|pause-automations$|palette$)/.test(id)) { act.current(id); return }
    if (id === "close") (document.activeElement && popup.contains(document.activeElement) ? document.activeElement : popup)
      .dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }))
  }), [])
  // the app menu drops the key of a shortcut turned off in Settings → Shortcuts and shows the keys given there
  const offKey = JSON.stringify([settings.shortcutsOff || [], settings.shortcutKeys || {}]), menuTold = useRef(false)
  useEffect(() => {
    if (offKey === "[[],{}]" && !menuTold.current) return
    const [off, keys] = JSON.parse(offKey)
    menuTold.current = true; invoke("set_menu_shortcuts", { off, keys }).catch(() => {})
  }, [offKey])
  // and the core registers the keys that stop every agent from any app
  const { "stop-everywhere": stopKeys = null } = settings.shortcutKeys || {}, stopKeysOn = !settings.shortcutsOff?.includes("stop-everywhere")
  useEffect(() => { if (COMPUTER) tellStopKeys("set_stop_keys", { on: stopKeysOn, keys: stopKeys }).catch((e) => toastError(e, t("Could not change the keys that stop every agent"))) }, [stopKeysOn, stopKeys])

  // ---------- keyboard ----------
  useStopKey()
  // a Stop from the menu bar or the keys that ended app tasks (shell.rs tell_stopped): their trigger would start them again
  useEffect(() => onEvent<string[]>("tasks-stopped", (names) => offerPause(names, settingsRef.current.practorumHome || "")), [])
  const [finding, setFinding] = useState(false), mainView = useRef<HTMLDivElement>(null)
  useEffect(() => setFinding(false), [mode])   // find belongs to the page it was opened on
  const keys = useRef<(e: KeyboardEvent) => void>(() => {})
  keys.current = (e: KeyboardEvent) => {
    const mod = e.metaKey, k = e.key.toLowerCase()   // ⌘ only: ⌃ + a letter edits text on macOS (⌃K, ⌃B, ⌃N)
    if (mod && k === "k") { e.preventDefault(); act.current("palette"); return }
    if (paletteOpen || document.querySelector(POPUP)) return  // an open sheet, menu or palette owns its keys; never stack another
    if (e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey && k === "f" && FIND_MODES.includes(mode) && (mode !== "runs" || runData)) {
      e.preventDefault(); setFinding(true); return   // ⌘F on a page (the chat has its own)
    }
    const t = e.target as HTMLElement | null
    const inField = !!t && (t.matches?.("input,textarea,select,[role=combobox]") || t.isContentEditable)
    if (e.key === "Escape") {
      if (inField || e.defaultPrevented) return  // Esc in a form field, or one a find bar or tooltip took, must never stop work
      // stop only what is on screen; both ask first unless Settings says not to
      if (mode === "chat") dispatchEvent(new Event("practorum:stop-chat"))
      else if (mode === "runs") dispatchEvent(new Event("practorum:stop-run"))
      return
    }
    if (e.metaKey && e.shiftKey && k === "n") { e.preventDefault(); act.current("new-window"); return }
    if (e.metaKey && !e.shiftKey && !e.altKey && k === "w") { e.preventDefault(); act.current("close"); return }
    if (k === "n" && e.metaKey) { e.preventDefault(); act.current("new"); return }  // ⌃N in a chat: its model picker
    if (mod && e.key === ";") { e.preventDefault(); act.current("nav-mode"); return }
    if (mod && e.key === ",") { e.preventDefault(); act.current("settings"); return }
    if (mod && e.key === "/") { e.preventDefault(); act.current("shortcuts"); return }
    if (mod && k === "i") { e.preventDefault(); act.current("inbox"); return }
    if (mod && k === "b" && !e.shiftKey && !e.altKey) { e.preventDefault(); act.current("list"); return }   // ⌘⇧B is the browser panel
    if (mod && e.key === "\\") { e.preventDefault(); act.current("list"); return }   // ⌘\ folds the sidebar too
    if (mod && (e.key === "[" || e.key === "]")) { e.preventDefault(); act.current(e.key === "[" ? "back" : "forward"); return }
    if (mod && !e.altKey && (e.key === "=" || e.key === "+" || e.key === "-" || e.key === "0")) {
      e.preventDefault(); act.current(e.key === "0" ? "zoom-reset" : e.key === "-" ? "zoom-out" : "zoom-in"); return
    }
    if (e.metaKey && !e.ctrlKey && /^[123]$/.test(e.key)) { e.preventDefault(); act.current((["runs", "chat", "automations"] as const)[+e.key - 1]); return }   // ⌃ + digit: a row
    if (mod && e.key === "Enter") {
      if (inField || e.repeat) return  // in the chat box ⌘↵ already sends; other fields must not approve
      // the button on screen, so its own guard and conditions apply
      const sel = mode === "runs" ? "#run:not([hidden]) #approve-yes" : mode === "chat" ? "#chat:not([hidden]) #spec-approve" : ""
      const b = (sel && document.querySelector<HTMLButtonElement>(sel)) || (mode === "runs" && mergeForKey())
      if (b) { e.preventDefault(); b.click() }
      return
    }
    if (e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && /^[1-9]$/.test(e.key) && !inField) {   // ⌃1–9: the nth row of the list
      const row = document.querySelectorAll<HTMLButtonElement>("#runlist .run, #chatlist .run")[+e.key - 1]
      if (row) { e.preventDefault(); row.click() }
      return
    }
    if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown") && !inField) {
      const rows = [...document.querySelectorAll<HTMLButtonElement>("#runlist .run, #chatlist .run")]
      const i = rows.findIndex((r) => r.classList.contains("sel"))
      const next = rows[e.key === "ArrowUp" ? (i < 0 ? rows.length - 1 : i - 1) : i + 1]
      if (next) { e.preventDefault(); next.click() }
    }
  }
  useEffect(() => {
    const h = (e: KeyboardEvent) => keys.current(e)
    addEventListener("keydown", h); return () => removeEventListener("keydown", h)
  }, [])

  // Help: lessons, the finish-setup checklist, shortcuts, diagnostics (the rail's Help menu sends these)
  useEffect(() => {
    const h = (e: Event) => {
      const topic = (e as CustomEvent<HelpTopic>).detail
      if (topic === "lessons") setLessonsOpen(true)
      else if (topic === "setup") setSetupOpen(true)
      else if (topic === "keys") setKeysOpen(true)
      else if (topic === "diagnostics") { setMode("settings"); setSettingsTab("diagnostics") }
    }
    addEventListener("practorum:help", h); return () => removeEventListener("practorum:help", h)
  }, [setMode])
  useEffect(() => {   // a view asks for one Settings tab (the chat's + menu: Connectors)
    const h = (e: Event) => { setMode("settings"); setSettingsTab((e as CustomEvent<string>).detail) }
    addEventListener("practorum:settings", h); return () => removeEventListener("practorum:settings", h)
  }, [setMode])

  // a chat named in a thread (a hand-off notice) or by a session tool
  useEffect(() => {
    const h = (e: Event) => { const id = (e as CustomEvent<string>).detail; if (id) { setMode("chat"); selectChat(id) } }
    addEventListener("practorum:open-chat", h); return () => removeEventListener("practorum:open-chat", h)
  }, [setMode, selectChat])
  useEffect(() => {   // a PR chip on a run or chat: its pull request on the Reviews page
    const h = (e: Event) => { const d = (e as CustomEvent<{ repo: string; number: number }>).detail; if (d) openItem({ repo: d.repo, pr: d.number }) }
    addEventListener("practorum:open-pr", h); return () => removeEventListener("practorum:open-pr", h)
  }, [openItem])

  const [crash, setCrash] = useState(false)
  if (crash) throw new Error("A test crash")   // the error page, for the UI checks
  // dev/test hook (harmless in the app)
  useEffect(() => {
    (window as unknown as { practorum: unknown }).practorum = {
      setRepo, loadRuns, selectRun, openPalette, crash: () => setCrash(true),
      toast: (m: string, kind?: string) => (kind === "err" ? toast.error(m) : kind === "ok" ? toast.success(m) : toast(m)),
      openAutos: () => { setMode("automations"); setAddingAuto(true) }, settingsIndex: SETTINGS_INDEX,
    }
  }, [setRepo, loadRuns, selectRun, openPalette, setMode])

  // side panels work in the open run's repo or the open chat's folder (none for a chat without one); with neither open, in the project's
  const ownCwd = mode === "runs" ? (runData ? repoOf(runData.space) : "") : mode === "chat" ? (chats.find((c) => c.id === chat)?.cwd || "") : ""
  const panelOn = mode === "runs" || mode === "chat"
  const panelFeed = mode === "runs" && space ? "run:" + space : mode === "chat" && chat ? "chat:" + chat : ""
  const panelCwd = panelFeed ? ownCwd : panelOn ? repo : ""
  const panels = usePanels(mode === "chat" ? "chat" : "runs", panelOn ? PANEL_IDS.filter((id) => panelReady(id, panelCwd, !!panelFeed)).join(" ") : "")
  // the project a pull request tab of the pane belongs to: the one the folder is in (a worktree sits inside it)
  const panelRepo = projects.find((p) => inDir(panelCwd, p.repo))?.repo || repo

  const switcher = <ProjectSwitcher projects={projects} repo={repo} onPick={(p) => setRepo(p.repo)} onAdd={addProject} onRemove={removeProject} onReadiness={() => setMode("readiness")} onSave={saveProject} />
  const chatTitle = chats.find((c) => c.id === chat)?.title || ""
  const recent: Record<string, Recent[]> = {
    runs: [...runs].sort((a, b) => b.modified - a.modified).map((r) => ({ key: "run:" + r.space, label: runName(r), status: r.status, open: () => openItem({ space: r.space }) })),
    chat: chats.filter((c) => !c.archived).map((c) => ({ key: "chat:" + c.id, label: c.title || t("chat"), open: () => openItem({ chat: c.id }) })),
    tracks: tracks.filter((w) => !w.archived).map((w) => ({ key: "ws:" + w.id, label: w.name, open: () => { setMode("tracks"); setWsOpen({ id: w.id, n: Date.now() }) } })),
  }
  const others = chats.filter((c) => !c.archived && c.id !== chat && !(grid && tiles.ids.includes(c.id))).slice(0, 10)
  const recentPrs = (() => { try { return (JSON.parse(localStorage.getItem("practorum.prRecent") || "{}")[repo] || []) as PrRow[] } catch { return [] } })()
    .filter((r) => !tiles.ids.includes(prTileId(repo, r.number))).slice(0, 5)
  const LayoutIcon = tiles.layout === 4 ? LayoutGrid : tiles.layout === 2 ? Columns2 : Square
  const layoutMenu = (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button id="chat-layout" size="icon-sm" variant="ghost" aria-label={t("Layout")}><LayoutIcon /></Button>} />
      <DropdownMenuContent align="end" className="w-56">
        <DropdownMenuGroup>
          <DropdownMenuLabel>{t("Layout")}</DropdownMenuLabel>
          <DropdownMenuRadioGroup value={String(tiles.layout)} onValueChange={(v) => setLayout(Number(v) as 1 | 2 | 4)}>
            <DropdownMenuRadioItem value="1" data-layout="1">{t("One chat")}</DropdownMenuRadioItem>
            <DropdownMenuRadioItem value="2" data-layout="2">{t("Two side by side")}</DropdownMenuRadioItem>
            <DropdownMenuRadioItem value="4" data-layout="4">{t("Four in a grid")}</DropdownMenuRadioItem>
          </DropdownMenuRadioGroup>
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuSub>
          <DropdownMenuSubTrigger id="open-in-tile">{t("Open in tile")}</DropdownMenuSubTrigger>
          <DropdownMenuSubContent className="w-56">
            {others.length ? others.map((c) => <DropdownMenuItem key={c.id} data-chat={c.id} onClick={() => selectChat(c.id, true)}><span className="truncate">{c.title || t("chat")}</span></DropdownMenuItem>)
              : <DropdownMenuItem disabled>{t("No other chats")}</DropdownMenuItem>}
            {recentPrs.length > 0 && <><DropdownMenuSeparator /><DropdownMenuGroup><DropdownMenuLabel>{t("Pull requests you viewed")}</DropdownMenuLabel>
              {recentPrs.map((r) => <DropdownMenuItem key={r.number} className="tile-pr" data-number={r.number} onClick={() => addTile(prTileId(repo, r.number))}>
                <span className="font-mono text-muted-foreground">#{r.number}</span><span className="truncate">{r.title}</span></DropdownMenuItem>)}</DropdownMenuGroup></>}
          </DropdownMenuSubContent>
        </DropdownMenuSub>
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const tabLabel = SETTINGS_TABS.find((x) => x.id === settingsTab)?.label
  // translated here, not at render: a project, run or chat name is data
  const crumbs = mode === "readiness" ? [t("Readiness"), project?.name || base(repo)] : mode === "inbox" ? [t("Inbox")] : mode === "sessions" ? [t("All runs and chats")] : mode === "reviews" ? [t("Reviews")] : mode === "stats" ? [t("Stats")] : mode === "tracks" ? [t("Tracks")] : mode === "settings" ? [t("Settings"), tabLabel ? t(tabLabel) : ""]
    : mode === "automations" ? [t("Automations")] : mode === "wiki" ? [t("Wiki")]
    : mode === "chat" ? [t("Chat"), ...(chat ? [chatTitle || t("chat")] : [])]
    : [project ? project.name : repo ? base(repo) : t("Runs"), ...(space ? [runName(runs.find((r) => r.space === space) || { space })] : [])]
  // the window is titled by what it shows: its entry in the Window menu and Mission Control tells windows apart
  const winTitle = crumbs.filter(Boolean).join(" › ")
  // back, forward and the sidebar button, right of the traffic lights: in the sidebar's top row, or in the header while it is folded
  const hs = hist.current, titleControls = (
    <div className="flex items-center gap-0.5">
      <Button id="nav-back" size="icon-sm" variant="ghost" aria-label={t("Back")} title={withKeys(t("Back"), "back")} disabled={hs.at <= 0} onClick={() => travel(-1)}><ChevronLeft /></Button>
      <Button id="nav-forward" size="icon-sm" variant="ghost" aria-label={t("Forward")} title={withKeys(t("Forward"), "forward")} disabled={hs.at >= hs.list.length - 1} onClick={() => travel(1)}><ChevronRight /></Button>
      <Button id="sidebar-fold" size="icon-sm" variant="ghost" onClick={toggleSidebar} aria-expanded={!settings.sidebarHidden}
        aria-label={settings.sidebarHidden ? t("Show Sidebar") : t("Hide Sidebar")} title={withKeys(settings.sidebarHidden ? t("Show Sidebar") : t("Hide Sidebar"), "sidebar")}><PanelLeft /></Button>
    </div>
  )
  // full screen has no traffic lights: their place in the title bar goes (the window says "resize" once it is in or out)
  const [full, setFull] = useState(false)
  useEffect(() => {
    const ask = () => { invoke<boolean>("plugin:window|is_fullscreen").then((f) => setFull(!!f), () => {}) }
    ask(); return onEvent("tauri://resize", ask)
  }, [])
  const themeLabel = dark ? t("Light mode") : t("Dark mode")
  useEffect(() => { invoke("set_window_title", { title: winTitle }).catch(() => {}) }, [winTitle])

  return (
    <TooltipProvider>
      <div id="app-root" className="flex h-screen overflow-hidden bg-background text-foreground">
        <Sidebar mode={mode} setMode={setMode} openConnectors={openConnectors} unread={unread}
          order={settings.railOrder} onReorder={(railOrder) => update({ railOrder })} width={settings.sidebarWidth} onWidth={(sidebarWidth) => update({ sidebarWidth })} hidden={settings.railHidden} onHide={(railHidden) => update({ railHidden })} collapsed={!!settings.sidebarHidden} full={full} controls={!settings.sidebarHidden && titleControls}
          switcher={switcher} onNew={(k) => (k === "chat" ? newChat() : newRun())} onSearch={openPalette} recent={recent}
          docked={!settings.setupDismissed && mode !== "inbox" && <SetupChecklist place="rail" onOpen={() => setMode("inbox")} role={settings.role} onRole={(role) => update({ role })} projects={projects.length} onAddProject={() => { setMode("runs"); browse() }} onDismiss={() => update({ setupDismissed: true })} onConnect={openConnectors} />}
          list={(mode === "runs" || mode === "chat") && (
            <ListPanel mode={mode} repo={repo} onPickRepo={setRepo} runs={runs} chats={chats} currentRun={space} currentChat={chat}
              stale={mode === "chat" ? chatsStale : runsStale} loading={mode === "chat" ? chatsLoading : runsLoading}
              error={mode === "chat" ? chatsErr : runsErr} onRetry={mode === "chat" ? loadChats : loadRuns} onOpenPr={(r, pr) => openItem({ repo: r, pr })}
              look={settings.listLook?.[mode]} onLook={(l) => update({ listLook: { ...settingsRef.current.listLook, [mode]: l } })} onSelectRun={selectRun} onSelectChat={selectChat}
              inbox={inbox} projects={projects} group={settings.sidebarGroup || "none"} onGroup={(sidebarGroup) => update({ sidebarGroup })} onMarkUnread={markUnread}
              onChanged={() => { loadRuns(); loadChats() }} tracks={tracks} onOpen={openItem} />
          )} />
        <main className="flex min-w-0 flex-1 flex-col">
          <ConnectorBanner />
          <header data-tauri-drag-region className={cn("flex h-12 shrink-0 items-center gap-1.5 border-b px-4 text-sm", settings.sidebarHidden && !full && "pl-[76px]")}>
            {settings.sidebarHidden && <div className="mr-2">{titleControls}</div>}
            {crumbs.map((c, i) => (
              <span key={i} className="flex min-w-0 items-center gap-1.5">
                {i > 0 && <ChevronRight className="size-3.5 shrink-0 text-muted-foreground/60" />}
                <span className={i === crumbs.length - 1 ? "truncate" : "truncate text-muted-foreground"}>{c}</span>
              </span>
            ))}
            <Tooltip>
              <TooltipTrigger render={<Button id="theme-toggle" size="icon-sm" variant="ghost" className="ml-auto text-muted-foreground" aria-label={themeLabel}
                onClick={() => update({ theme: dark ? "light" : "dark" })}>{dark ? <Sun /> : <Moon />}</Button>} />
              <TooltipContent>{themeLabel}</TooltipContent>
            </Tooltip>
            <button onClick={openPalette} className="flex h-7 w-56 shrink-0 items-center gap-2 rounded-md border bg-muted/40 px-2 text-xs text-muted-foreground hover:bg-muted">
              <Search className="size-3.5" />{t("Search…")}{keysOf("palette") && <Kbd className="ml-auto">{keysOf("palette")}</Kbd>}
            </button>
            {panelOn && <PanelButtons panels={panels} cwd={panelCwd} owner={!!panelFeed} />}
          </header>
          <PanelArea panels={panels} cwd={panelCwd} pr={{ repo: panelRepo, reviewer, home, onFix: fixInChat }} feedKey={panelFeed}>
          {finding && <div className="mx-4"><FindBar root={mainView} label={t("Find on this page")} onClose={() => setFinding(false)} /></div>}
          <div id="main-view" ref={mainView} className="relative min-h-0 flex-1 overflow-y-auto">
            <div id="run" hidden={mode !== "runs" || !runData} className="h-full">
              {runData && <Contained key={runData.space}><RunView data={runData} visible={mode === "runs"} finding={finding} prUrl={prLinks[runData.space]} reviewer={reviewer} home={home} actions={{ stop: stopRun, pause: pauseRun, resume: resumeRun, wake: wakeRun, openPr, decide, revise: reviseRun, refresh: poll, follow: () => { pollSt.current.until = Date.now() + 5000; repoll() }, followUp: (b) => { setFollowUp(b); setNewRunOpen(true) } }} /></Contained>}
            </div>
            {mode === "runs" && space && !runData && runErr && (
              <div id="run-error" role="alert" className="m-6 flex items-center gap-2 rounded-md border border-destructive/40 bg-destructive/5 p-3 text-sm text-destructive">
                <span className="min-w-0 flex-1">{t("Could not read this run: {error}", { error: runErr })}</span>
                <Button size="xs" variant="outline" onClick={repoll}>{t("Retry")}</Button>
              </div>)}
            {mode === "runs" && !space && <div className="flex h-full flex-col">
              <div className="min-h-0 flex-1">{repo
              ? <Empty icon={Workflow} title={runs.length ? "Pick a run" : "No runs yet"} text="A run turns a brief into a plan with checks, builds each feature in its own worktree and merges only what passes."
                  action={<Button size="sm" onClick={newRun}><Plus />{t("New run")}</Button>} />
              : <Empty icon={FolderOpen} title="Choose a project" text="A project is a git repository with at least one commit, and the run defaults you save for it."
                  action={<Button size="sm" onClick={browse}><FolderOpen />{t("Choose or add a project…")}</Button>} />}</div>
            </div>}
            {!grid && chat && <Contained key={chat} hidden={mode !== "chat"}><ChatView id={chat} visible={mode === "chat"} title={chatTitle} home={home} onListChanged={loadChats}
              onDeleted={() => { setChat(null); loadChats() }} headerExtra={layoutMenu} onOpenChat={(id) => selectChat(id)} onNewChat={newChat} onHelp={() => setKeysOpen(true)} onBusy={onBusy} /></Contained>}
            {grid && (
              <div id="chat-tiles" hidden={mode !== "chat"} data-layout={tiles.layout} className="h-full">
                <TileGrid ids={Array.from({ length: tiles.layout }, (_, i) => tiles.ids[i])} split={tiles.split || { col: 50, row: 50 }}
                  onSplit={(split) => setTiles({ ...tilesRef.current, split })}
                  onSwap={(a, b) => { const ids = [...tilesRef.current.ids];[ids[a], ids[b]] = [ids[b], ids[a]]; setTiles({ ...tilesRef.current, ids }) }}
                  onDrop={(cell, key) => { if (key.startsWith("chat:")) dropTile(cell, key.slice(5)) }}
                  render={(id, _, handle) => id && prOfTile(id) ? (
                  <div className="tile h-full overflow-hidden bg-background"><Contained key={id}>
                    <PrTile {...prOfTile(id)!} reviewer={reviewer} home={home} onFix={fixInChat} onAsk={askInChat} handle={<>{handle}{!(chat && tiles.ids.includes(chat)) && layoutMenu}</>} onClose={() => closeTile(id)}
                      onOpen={(n) => { const ids = tilesRef.current.ids.map((x) => (x === id ? prTileId(prOfTile(id)!.repo, n) : x)); setTiles({ ...tilesRef.current, ids }) }} />
                  </Contained></div>
                ) : id ? (
                  <div className={cn("tile h-full overflow-hidden bg-background", id === chat && tiles.ids.length > 1 && "ring-2 ring-inset ring-ring/40")}><Contained key={id}>
                    <ChatView id={id} visible={mode === "chat"} title={chats.find((c) => c.id === id)?.title || ""} home={home} onListChanged={loadChats}
                      onDeleted={() => { closeTile(id); loadChats() }} active={id === chat} tiled onActivate={() => setChat(id)} onCloseTile={() => closeTile(id)}
                      headerExtra={<>{handle}{id === chat && layoutMenu}</>} onOpenChat={(nid) => selectChat(nid)} onNewChat={newChat} onHelp={() => setKeysOpen(true)} onBusy={onBusy} />
                  </Contained></div>
                ) : (
                  <div className="tile-empty flex h-full flex-col items-center justify-center gap-1 bg-background p-6 text-center text-sm text-muted-foreground">
                    <p>{t("Empty tile")}</p><p className="text-xs">{t("Drag a chat here from the list, ⌘-click one, or use Open in tile in the layout menu.")}</p>
                  </div>
                )} />
              </div>
            )}
            {bg.filter((x) => chats.some((c) => c.id === x)).map((x) => <Contained key={"bg:" + x} hidden>
              <ChatView id={x} visible={false} active={false} title={chats.find((c) => c.id === x)?.title || ""} home={home} onListChanged={loadChats} onDeleted={loadChats} onBusy={onBusy} /></Contained>)}
            {mode === "chat" && !chat && !grid && <Empty icon={MessagesSquare} title="Start a chat" text="Talk a task through with an agent. Turn on Plan first to approve a plan before it builds."
              action={<Button size="sm" onClick={newChat}><Plus />{t("New chat")}</Button>} />}
            <Contained key={mode}>
            {mode === "inbox" && <>
              {!settings.setupDismissed && <div className="mx-auto max-w-list px-6 pt-6 empty:hidden"><SetupChecklist place="inbox" role={settings.role} onRole={(role) => update({ role })} projects={projects.length} onAddProject={() => { setMode("runs"); browse() }} onDismiss={() => update({ setupDismissed: true })} onConnect={openConnectors} /></div>}
              <InboxView items={inbox} home={home} onOpen={openItem} onChanged={() => Promise.all([loadInbox(), loadRuns()])} all={inboxAll} setAll={setInboxAll} /></>}
            {mode === "sessions" && <SessionsView onOpen={(r) => r.computer ? openSynced(r.id) : openItem(r.kind === "run" ? { space: r.id } : { chat: r.id })} />}
            {mode === "reviews" && <ReviewsView repo={repo} repoSwitcher={settings.sidebarHidden && switcher} reviewer={reviewer} home={home} onFix={fixInChat} onAsk={askInChat} request={prRequest}
              onTile={(r, n) => { if (addTile(prTileId(r, n))) setMode("chat") }} />}
            {mode === "readiness" && <ReadinessView repo={repo} name={project?.name || base(repo)} engine={runSettings.engine || "claude-code"}
              validator={runSettings.validator || ""} sandbox={settings.sandbox !== false} home={home} onFix={fixInChat} />}
            {mode === "tracks" && <TracksView visible open={wsOpen} onOpened={clearWsOpen} projects={projects} settings={settings} repo={repo} engine={runSettings.engine || "claude-code"} home={home}
              onOpenRun={(sp) => { const r = repoOf(sp); if (r !== repoRef.current) setRepo(r); setMode("runs"); selectRun(sp) }}
              onOpenChat={(id) => { setMode("chat"); selectChat(id) }} onListChanged={() => { loadChats(); loadTracks() }} />}
            {mode === "wiki" && <WikiView repo={repo} engine={runSettings.engine || "claude-code"} home={home} />}
            {mode === "stats" && <StatsView onOpenRun={(sp) => { const r = repoOf(sp); if (r !== repoRef.current) setRepo(r); setMode("runs"); selectRun(sp) }} />}
            {mode === "automations" && <AutomationsView repo={repo} projects={projects} engine={runSettings.engine || "claude-code"} home={home} adding={addingAuto} setAdding={setAddingAuto}
              request={autoRequest} onRequestDone={() => setAutoRequest(null)}
              onNeedRepo={() => { toast.error(t("Choose a project first")); setMode("runs") }} onOpenRun={(sp) => { setMode("runs"); selectRun(sp) }} />}
            {mode === "settings" && <SettingsView tab={settingsTab} setTab={setSettingsTab} settings={settings} update={update}
              addingConnector={addingConnector} setAddingConnector={setAddingConnector} repo={repo} project={project} saveDefaults={saveDefaults} />}
            </Contained>
          </div>
          </PanelArea>
        </main>
      </div>
      <NewRunDialog open={newRunOpen} onOpenChange={(o) => { setNewRunOpen(o); if (!o) setFollowUp("") }} initialBrief={followUp} repo={repo} settings={runSettings} mergeDflt={mergeDefault(repo, projects)}
        onComputerSettings={() => { setMode("settings"); setSettingsTab("computer") }}
        projectName={project?.name} onSaveDefaults={project ? saveDefaults : undefined} onStarted={(sp) => { setMode("runs"); selectRun(sp) }} />
      <CommandMenu open={paletteOpen} onOpenChange={setPaletteOpen} runs={runs} chats={chats} settingsTabs={SETTINGS_TABS} projects={projects} repo={repo} chat={chat} space={space} actions={{
        newRun, newChat, connectors: openConnectors, go: setMode, toggleSidebar, settings: (t) => { setMode("settings"); setSettingsTab(t) },
        stopRun: runData?.status === "running" || runData?.status === "merge_waiting" ? stopRun : undefined,
        theme: (t: Theme) => update({ theme: t }),
        selectRun: (sp) => { setMode("runs"); selectRun(sp) }, selectChat: (id) => { setMode("chat"); selectChat(id) }, open: openItem,
      }} />
      <ShortcutsDialog open={keysOpen} onOpenChange={setKeysOpen} off={settings.shortcutsOff} />
      <ImportSessions home={home} />
      <SyncedRunSheet />
      <NavMode on={nav} setOn={setNav} />
      <Lessons open={lessonsOpen} onOpenChange={setLessonsOpen} />
      <Dialog open={setupOpen} onOpenChange={setSetupOpen}>
        <DialogContent id="setup-dialog" className="sm:max-w-xl">
          <DialogHeader><DialogTitle>{t("Set up this Mac")}</DialogTitle><DialogDescription>{t("What Practorum needs to work well on this Mac.")}</DialogDescription></DialogHeader>
          <SetupChecklist role={settings.role} onRole={(role) => update({ role })} projects={projects.length} onAddProject={() => { setSetupOpen(false); setMode("runs"); setTimeout(browse, 100) }}
            onDismiss={() => { setSetupOpen(false); update({ setupDismissed: true }) }} onConnect={() => { setSetupOpen(false); openConnectors() }} />
        </DialogContent>
      </Dialog>
      <Dialog open={!!quitAsk} onOpenChange={(o) => { if (!o) setQuitAsk(null) }}>
        <DialogContent id="quit-dialog" className="sm:max-w-md" initialFocus={quitYes}>
          <DialogHeader>
            <DialogTitle>{t("Quit while work is running?")}</DialogTitle>
            <DialogDescription>
              {(() => {
                const runs = quitAsk?.runs ? tn(quitAsk.runs, "{n} run", "{n} runs") : "", turns = quitAsk?.chats ? tn(quitAsk.chats, "{n} chat turn", "{n} chat turns") : ""
                if (!runs && !turns) return null
                return <>{runs && turns ? t("{runs} and {turns} still working.", { runs, turns }) : t("{what} still working.", { what: runs || turns })}
                  {" "}{t("They keep going after Practorum quits: each engine is a process of its own, which the app does not stop. Open Practorum again to follow them.")}{" "}</>
              })()}
              {!!quitAsk?.tasks && <span id="quit-tasks">{tn(quitAsk.tasks, "{n} automation is working in your apps: it stops when Practorum quits.", "{n} automations are working in your apps: they stop when Practorum quits.")}{" "}</span>}
              {!!quitAsk?.loops && <span id="quit-loops">{tn(quitAsk.loops, "{n} loop or goal waits for its next turn: it is not sent until Practorum is open again (unless loops keep running when the app is closed, Settings › Chats).",
                "{n} loops or goals wait for their next turn: they are not sent until Practorum is open again (unless loops keep running when the app is closed, Settings › Chats).")}{" "}</span>}
              {t("Terminal panels close with the app, and questions an agent asks wait until you are back (or time out).")}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setQuitAsk(null)}>{t("Cancel")}</Button>
            <Button ref={quitYes} id="quit-confirm" onClick={() => invoke("quit_app").catch(() => {})}>{t("Quit")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <MacShell settings={settings} open={openItem} act={(id) => act.current(id)} />
      <Toaster position="bottom-right" theme={dark ? "dark" : "light"} />
      <TrustHost />
    </TooltipProvider>
  )
}
