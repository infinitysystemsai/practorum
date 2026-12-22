import { useEffect, useRef, useState } from "react"
import { SegPill } from "@/components/ui/seg-pill"
import { toast } from "sonner"
import { BookOpen, ChartColumn, GitPullRequest, History, SlidersHorizontal, Inbox, ListChecks, MessagesSquare, Monitor, Moon, PanelLeft, Plug, Plus, Rows3, Settings, Square, Sun, Text, Timer, Waypoints,
  Workflow, FolderInput } from "lucide-react"
import { Command, CommandDialog, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandSeparator, CommandShortcut } from "@/components/ui/command"
import { StatusDot } from "@/components/status"
import { base, repoOf, runName } from "@/lib/format"
import type { Theme } from "@/lib/settings"
import { didAct } from "@/lib/academy"
import { t } from "@/lib/i18n"
import { keysOf } from "@/lib/shortcuts"
import { cn } from "@/lib/utils"
import type { Mode } from "@/components/sidebar"
import { matchSettings, showSetting } from "@/views/settings-search"
import { invoke, type ChatHit, type ChatSummary, type Project, type RunSummary, type Target } from "@/lib/tauri"
import { toastError, errorText } from "@/lib/errors"

export type PaletteActions = {
  newRun: () => void; newChat: () => void; go: (m: Mode) => void
  connectors: () => void; stopRun?: () => void; theme: (t: Theme) => void; toggleSidebar: () => void
  settings: (tab: string) => void
  selectRun: (space: string) => void; selectChat: (id: string) => void
  open: (to: Target) => void   // a run of any project (switches project), a pull request
}

const RECENT_KEY = "practorum.recentCommands", SESSIONS_KEY = "practorum.recentSessions", RECENT_MAX = 8
// Tab / ⇧Tab walk these; All shows every group, the others one kind each
const TABS = [["all", "All"], ["chats", "Chats"], ["runs", "Runs"], ["tracks", "Tracks"], ["commands", "Commands"], ["settings", "Settings"]] as const
type Tab = (typeof TABS)[number][0]
// one page of search_sessions: hits newest first; more: it stopped before the end, `before` goes on
// a run hit: id is its folder, where says brief, plan, notes or log; error: a /pattern/ the core refused
type Found = { hits: (ChatHit & { kind?: "chat" | "run"; project?: string })[]; more: boolean; before?: string | null; error?: string }
const NONE: Found = { hits: [], more: false }
type Ws = { id: string; name: string; chat: string; repo: string; archived?: boolean }
const loadList = (key: string): string[] => { try { const r = JSON.parse(localStorage.getItem(key) || "[]"); return Array.isArray(r) ? r.filter((x) => typeof x === "string") : [] } catch { return [] } }
const loadRecent = () => loadList(RECENT_KEY)
const remember = (key: string, id: string) => { try { localStorage.setItem(key, JSON.stringify([id, ...loadList(key).filter((x) => x !== id)].slice(0, RECENT_MAX))) } catch { /* storage full: kept for this session only */ } }

/** ⌘K: commands (the last ones used on top), pages, settings sections, runs, chats, and chat message text, in tabs. */
export function CommandMenu({ open, onOpenChange, runs, chats, actions, settingsTabs, projects = [], repo = "", chat, space }: {
  open: boolean; onOpenChange: (o: boolean) => void; runs: RunSummary[]; chats: ChatSummary[]; actions: PaletteActions
  settingsTabs: { id: string; label: string }[]; projects?: Project[]; repo?: string
  chat?: string | null; space?: string | null   // what is open now: kept as a recent session
}) {
  useEffect(() => { if (chat) remember(SESSIONS_KEY, "chat:" + chat) }, [chat])
  useEffect(() => { if (space) remember(SESSIONS_KEY, "run:" + space) }, [space])
  const [q, setQ] = useState(""), [found, setFound] = useState<Found>(NONE), [recent, setRecent] = useState(loadRecent), [tab, setTab] = useState<Tab>("all")
  const [others, setOthers] = useState<RunSummary[]>([]), [wss, setWss] = useState<Ws[]>([])
  const [recentSessions, setRecentSessions] = useState<string[]>([])
  const query = useRef("")   // the query a search answer is for
  useEffect(() => { if (open) { setQ(""); setTab("all"); setRecent(loadRecent()); setRecentSessions(loadList(SESSIONS_KEY)); didAct("palette-opened") } }, [open])
  // the runs of the other saved projects (the open one's are `runs`) and the tracks, read each time the palette opens
  const repos = [...new Set(projects.map((p) => p.repo))].filter((r) => r !== repo).join("\n")
  useEffect(() => {
    if (!open) return
    let live = true
    Promise.all(repos.split("\n").filter(Boolean).map((r) => invoke<RunSummary[]>("list_runs", { repo: r }).catch(() => [] as RunSummary[])))
      .then((l) => { if (live) setOthers(l.flat().filter(Boolean).sort((a, b) => b.modified - a.modified)) })
    invoke<Ws[] | null>("list_tracks").then((l) => { if (live) setWss((l || []).filter((w) => !w.archived)) }, () => {})
    return () => { live = false }
  }, [open, repos])
  const run = (fn: () => void) => () => { onOpenChange(false); fn() }
  // one older page at a time; a hit already shown is not added again
  const paging = useRef<string | null>(null)
  const older = () => {
    const key = q + "\n" + (found.before ?? "")
    if (paging.current === key) return
    paging.current = key
    invoke<Found>("search_sessions", { query: q, before: found.before }).then((f) => {
      if (query.current === q && f) setFound((o) => {
        const seen = new Set(o.hits.map((h) => h.kind + ":" + h.id))
        return { hits: [...o.hits, ...f.hits.filter((h) => !seen.has(h.kind + ":" + h.id))], more: f.more, before: f.before }
      })
    }, () => {}).finally(() => { if (paging.current === key) paging.current = null })
  }
  const shows = (x: Tab) => tab === "all" || tab === x
  const hits = found.hits.filter((h) => shows(h.kind === "run" ? "runs" : "chats"))
  const here = new Set(runs.map((r) => r.space)), allRuns = [...runs, ...others.filter((r) => !here.has(r.space))]
  // a pasted pull request link: the core checks it is in the open project's repo, as on the Reviews page
  const prNumber = /^https?:\/\/github\.com\/[^/\s]+\/[^/\s]+\/pull\/(\d+)/i.exec(q.trim())?.[1]
  const openPr = run(async () => {
    if (!repo) { toast.error(t("Choose a project first")); return }
    try { actions.open({ repo, pr: await invoke<number>("pr_from_link", { repo, url: q.trim() }) }) } catch (e) { toastError(e, t("Could not read it")) }
  })
  const tabName = (id: string) => t(settingsTabs.find((x) => x.id === id)?.label || id)
  const fields = q.trim() && shows("settings") ? matchSettings(q, tabName).filter((e) => e[2]).slice(0, 8) : []
  const projectOf = (repo: string) => projects.find((p) => p.repo === repo)?.name || base(repo)
  const openRun = (sp: string) => run(() => (here.has(sp) ? actions.selectRun(sp) : actions.open({ space: sp })))
  // the sessions opened last that still exist, on an empty query
  const lastSessions = q ? [] : recentSessions.flatMap((key) => {
    const [kind, id] = [key.slice(0, key.indexOf(":")), key.slice(key.indexOf(":") + 1)]
    const c = kind === "chat" ? chats.find((x) => x.id === id) : undefined, r = kind === "run" ? allRuns.find((x) => x.space === id) : undefined
    return c ? [{ key, label: c.title || t("chat"), icon: MessagesSquare, go: run(() => actions.selectChat(c.id)) }]
      : r ? [{ key, label: runName(r), icon: Workflow, go: openRun(r.space) }] : []
  })
  // the chats' and runs' text, searched in the core once there are two letters
  useEffect(() => {
    query.current = q
    if (q.trim().length < 2) { setFound(NONE); return }
    const id = setTimeout(() => invoke<Found>("search_sessions", { query: q }).then((f) => { if (query.current === q) setFound(f || NONE) }, (e) => setFound({ ...NONE, error: errorText(e) })), 150)
    return () => clearTimeout(id)
  }, [q])

  type Cmd = { id: string; label: string; icon: typeof Plus; keys?: string; run: () => void; page?: Mode }
  const page = (id: Mode, label: string, icon: typeof Plus, keys?: string): Cmd => ({ id, label, icon, keys, page: id, run: () => actions.go(id) })
  const commands: Cmd[] = [
    { id: "new-run", label: "New run", icon: Plus, keys: keysOf("new"), run: actions.newRun },
    { id: "new-chat", label: "New chat", icon: MessagesSquare, run: actions.newChat },
    { id: "import-sessions", label: "Import a CLI session…", icon: FolderInput, run: () => dispatchEvent(new Event("practorum:import-sessions")) },   // wave 8
    ...(actions.stopRun ? [{ id: "stop-run", label: "Stop current run", icon: Square, keys: keysOf("stop"), run: actions.stopRun }] : []),
    page("inbox", "Inbox", Inbox, keysOf("inbox")), page("runs", "Runs", Workflow), page("chat", "Chat", MessagesSquare),
    page("tracks", "Tracks", Waypoints), page("sessions", "All runs and chats", Rows3), page("reviews", "Reviews", GitPullRequest),
    page("automations", "Automations", Timer), page("stats", "Stats", ChartColumn), page("wiki", "Wiki", BookOpen), page("readiness", "Readiness", ListChecks),
    { id: "connectors", label: "Connectors", icon: Plug, run: actions.connectors },
    page("settings", "Settings", Settings, keysOf("settings")),
    { id: "sidebar", label: "Show or hide the list", icon: PanelLeft, keys: keysOf("list"), run: actions.toggleSidebar },
    { id: "theme-dark", label: "Theme: Dark", icon: Moon, run: () => actions.theme("dark") },
    { id: "theme-light", label: "Theme: Light", icon: Sun, run: () => actions.theme("light") },
    { id: "theme-system", label: "Theme: System", icon: Monitor, run: () => actions.theme("system") },
  ]
  const use = (c: Cmd) => run(() => { remember(RECENT_KEY, c.id); c.run() })
  const item = (c: Cmd, prefix = "") => (
    <CommandItem key={prefix + c.id} value={prefix + t(c.label)} data-cmd={c.id} data-page={c.page} onSelect={use(c)}><c.icon />{t(c.label)}{c.keys && <CommandShortcut>{c.keys}</CommandShortcut>}</CommandItem>
  )
  const recentCmds = q ? [] : recent.map((id) => commands.find((c) => c.id === id)).filter((c): c is Cmd => !!c).slice(0, RECENT_MAX)
  const themes = commands.filter((c) => c.id.startsWith("theme-")), pages = commands.filter((c) => c.page)
  const step = (e: React.KeyboardEvent) => {
    if (e.key !== "Tab" || e.metaKey || e.ctrlKey || e.altKey) return
    e.preventDefault()
    const by = e.shiftKey ? TABS.length - 1 : 1
    setTab((cur) => TABS[(TABS.findIndex(([id]) => id === cur) + by) % TABS.length][0])
  }
  return (
    <CommandDialog open={open} onOpenChange={onOpenChange} className="sm:max-w-2xl">
      <Command onKeyDown={step}>
        <CommandInput placeholder={t("Search runs, chats, messages, settings and commands…")} value={q} onValueChange={setQ} />
        <div id="pal-tabs" role="tablist" aria-label={t("What to search")} className="relative isolate flex gap-1 border-b px-2 py-1.5">
          <SegPill className="rounded-md bg-muted" />
          {TABS.map(([id, label]) => (
            <button key={id} type="button" role="tab" tabIndex={-1} data-pal-tab={id} aria-selected={tab === id} onClick={() => setTab(id)}
              className={cn("rounded-md px-2 py-0.5 text-xs text-muted-foreground hover:text-foreground", tab === id && "text-foreground")}>{t(label)}</button>
          ))}
          <span id="pal-tab-hint" className="ml-auto shrink-0 self-center whitespace-nowrap text-xs text-muted-foreground">{t("Tab to switch")}</span>
        </div>
        <CommandList id="pal-list" className="max-h-[min(28rem,50vh)]">
          <CommandEmpty>{found.error || (tab === "all" ? t("No matches") : t("No matches in {tab}. Press Tab to look in the next group.", { tab: t(TABS.find(([id]) => id === tab)![1]) }))}</CommandEmpty>
          {prNumber && (
            <CommandGroup heading={t("Pull request")}>
              <CommandItem data-open-pr={prNumber} value={q + " open pr"} onSelect={openPr}><GitPullRequest />{t("Open PR #{n}", { n: prNumber })}</CommandItem>
            </CommandGroup>
          )}
          {tab === "all" && lastSessions.length > 0 && (
            <CommandGroup heading={t("Recent runs and chats")} id="pal-recent-sessions">
              {lastSessions.map((x) => <CommandItem key={x.key} value={"recent session " + x.key} data-recent-session={x.key} onSelect={x.go}><x.icon />{x.label}</CommandItem>)}
            </CommandGroup>
          )}
          {tab === "all" && recentCmds.length > 0 && (
            <CommandGroup heading={t("Recent")} id="pal-recent">{recentCmds.map((c) => item(c, "recent "))}</CommandGroup>
          )}
          {shows("commands") && <CommandGroup heading={t("Do")}>{commands.filter((c) => !themes.includes(c) && !c.page).map((c) => item(c))}</CommandGroup>}
          {shows("commands") && <CommandGroup heading={t("Go to")}>{pages.map((c) => item(c))}</CommandGroup>}
          {shows("settings") && <CommandGroup heading={t("Settings")}>
            {settingsTabs.map((tab) => (
              <CommandItem key={tab.id} value={"settings " + t(tab.label)} data-settings={tab.id} onSelect={run(() => actions.settings(tab.id))}><Settings />{t("Settings: {name}", { name: t(tab.label) })}</CommandItem>
            ))}
          </CommandGroup>}
          {fields.length > 0 && (
            <CommandGroup heading={t("Settings fields")}>
              {/* the query is part of the value: the index already matched it, typos and all */}
              {fields.map(([tab, section, label]) => (
                <CommandItem key={tab + section + label} value={`field ${q} ${label}`} data-setting-field={label}
                  onSelect={run(() => { actions.settings(tab); showSetting(t(label)) })}>
                  <SlidersHorizontal /><span className="truncate">{t(label)}</span><span className="truncate text-xs text-muted-foreground">{tabName(tab)} › {t(section)}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {shows("runs") && allRuns.length > 0 && <>
            <CommandSeparator aria-hidden />
            <CommandGroup heading={t("Runs")}>
              {allRuns.map((r) => (
                <CommandItem key={r.space} value={"run " + base(r.space) + " " + (r.title || "") + " " + projectOf(repoOf(r.space))} data-session={"run:" + r.space}
                  onSelect={openRun(r.space)}>
                  <StatusDot status={r.status} /><span className="truncate">{runName(r)}</span><span className="truncate text-xs text-muted-foreground">{projectOf(repoOf(r.space))}</span>
                  <CommandShortcut>{t(r.status)}</CommandShortcut>
                </CommandItem>
              ))}
            </CommandGroup>
          </>}
          {shows("chats") && chats.length > 0 && (
            <CommandGroup heading={t("Chats")}>
              {chats.map((c) => <CommandItem key={c.id} value={"chat " + c.id + " " + (c.title || "")} data-session={"chat:" + c.id} onSelect={run(() => actions.selectChat(c.id))}><MessagesSquare />{c.title || t("chat")}</CommandItem>)}
            </CommandGroup>
          )}
          {shows("tracks") && wss.length > 0 && (
            <CommandGroup heading={t("Tracks")}>
              {/* a track opens its orchestrator's thread */}
              {wss.map((w) => (
                <CommandItem key={w.id} value={"track " + w.id + " " + w.name} data-session={"ws:" + w.id} onSelect={run(() => actions.selectChat(w.chat))}>
                  <Waypoints />{w.name}<span className="truncate text-xs text-muted-foreground">{projectOf(w.repo)}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {(shows("chats") || shows("runs")) && (hits.length > 0 || found.more) && (
            <CommandGroup heading={t("Found in the text")} id="pal-messages">
              {/* the query is part of the value, so the list's own filter keeps what the core found */}
              {hits.map((h) => h.kind === "run" ? (
                <CommandItem key={"text " + h.id} value={`text ${h.id} ${q} ${h.snippet}`} data-run-hit={h.id} onSelect={openRun(h.id)}>
                  <Workflow /><span className="flex min-w-0 flex-col"><span className="truncate">{h.title} <span className="text-xs text-muted-foreground">{h.project}</span></span>
                    <span className="truncate text-xs text-muted-foreground">{h.snippet}</span></span>
                </CommandItem>
              ) : (
                <CommandItem key={"text " + h.id} value={`text ${h.id} ${q} ${h.snippet}`} data-chat={h.id} onSelect={run(() => actions.selectChat(h.id))}>
                  <Text /><span className="flex min-w-0 flex-col"><span className="truncate">{h.title || t("chat")}</span>
                    <span className="truncate text-xs text-muted-foreground">{h.snippet}</span></span>
                </CommandItem>
              ))}
              {found.more && (
                <CommandItem value={`text older ${q}`} data-search-older onSelect={older}>
                  <History /><span className="flex min-w-0 flex-col"><span>{hits.length ? t("Search older") : t("Search all history")}</span>
                    <span id="pal-incomplete" className="truncate text-xs text-muted-foreground">{t("Older chats and runs are not searched yet")}</span></span>
                </CommandItem>
              )}
            </CommandGroup>
          )}
          {shows("commands") && <CommandGroup heading={t("Theme")}>{themes.map((c) => item(c))}</CommandGroup>}
        </CommandList>
      </Command>
    </CommandDialog>
  )
}
