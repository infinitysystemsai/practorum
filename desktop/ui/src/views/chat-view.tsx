import { Fragment, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react"
import { progressOf, Ring, subagentsOf } from "@/components/subagents-panel"
import { artifactsOf } from "@/components/artifacts-panel"
import { SecretStopDialog, secretStop } from "@/components/secret-stop"
import { Archive, ArrowUp, Monitor, CircleDot, ClipboardList, CornerUpLeft, FileCode, FileDiff, FileStack, FolderOpen, GitBranch, GitPullRequest, Link2, Loader2, MessagesSquare, Mic, Paperclip, Plus, Square, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandShortcut } from "@/components/ui/command"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Textarea } from "@/components/ui/textarea"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { Logo } from "@/components/logos"
import { NewChatHero } from "@/components/new-chat-hero"
import { ChatBanner, bannerOf } from "@/components/chat-banner"
import { ActivityLine, itemText, kindOf, LiveTail, rowsOf, threadOf, ThreadItem, withDeliverables, withRecaps, type AgentRecord, type Item } from "@/components/transcript"
import { ChangesSheet } from "@/components/changes-sheet"
import { lateQuestions, notifyQuestions, openQuestions, QuestionCard } from "@/components/question-card"
import { ModelEffortMenu } from "@/components/engine-select"
import { ChatConnectorsDialog } from "@/components/chat-connectors"
import { copyText, DetailsDialog, HandoffDialog, RewindDialog, SessionMenu, toolState, UsageDialog, type Tool } from "@/components/session-tools"
import { QueuePanel, type Queued } from "@/components/chat-queue"
import { ToTrack } from "@/components/to-track"
import { TrackTasks } from "@/components/track-tasks"
import { pasteMarkdown } from "@/lib/paste-markdown"
import { SideChat } from "@/components/side-chat"
import { PaneSide, PanelFeed } from "@/components/side-panels"
import { openInPanel } from "@/components/markdown"
import { FindBar } from "@/components/find-bar"
import { contextFreed, SpecPane, type Note } from "@/components/spec-pane"
import { TrustDialog, trustFolder } from "@/components/trust-dialog"
import { WorkspacePick } from "@/components/workspace-pick"
import { ComputerBar, ComputerDialog } from "@/components/computer-use"
import { COMPUTER } from "@/lib/platform"
import { noteKeychainOnce } from "@/lib/keychain-note"
import { DeskCard } from "@/components/desk-view"
import { useDesk } from "@/lib/desk"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { Contained } from "@/components/error-boundary"
import { SessionTree } from "@/components/session-tree"
import { CardChat } from "@/components/rich-card"
import { LoopBar, LoopDialog, parseGoal, parseLoop, type LoopPlan } from "@/components/chat-loop"
import { AddSkillSheet, parseSkill } from "@/views/skills-view"
import { useDictation } from "@/lib/dictation"
import { tooHigh, useManaged } from "@/lib/managed"
import { AccessItem, AccessLabel, accessLevel, accessLevels, accessName, useAccessPick } from "@/components/access"
import { effortLevels, engineName, INSTALL_URL, retired, startLevel, useModels } from "@/lib/engines"
import { chatDefaults, loadSettings } from "@/lib/settings"
import { useStickyScroll } from "@/lib/sticky-scroll"
import { invoke, notify, onEvent, onFileDrop, openUrl, pickFiles, pickFolder, watch, type ChatCommand, type ConnectorsConfig, type ChatData, type ChatMessage, type Skill } from "@/lib/tauri"
import { forgetChat, openedThisSession, storedKept, useKept } from "@/lib/chat-store"
import { hits as keyHits, inField, keysOf, shortcutOn, SHORTCUTS, withKeys } from "@/lib/shortcuts"
import { smartKey, vimKey, type Edit } from "@/lib/composer-keys"
import { didAct, didRecords, takeLessonPreset } from "@/lib/academy"
import { base, repoOf, shownPath } from "@/lib/format"
import { locale, t, tn } from "@/lib/i18n"
import { cn } from "@/lib/utils"
import { quoteLines, useSelectionQuote } from "@/lib/selection-quote"
import { PrChip } from "@/components/pr-chip"
import { toastError, errorText } from "@/lib/errors"

const APPROVE_TEXT = "Implement the approved plan now, then verify the result."
const NEXT_AUTO: Record<string, string> = { off: "low", low: "medium", medium: "high", high: "off" }  // ⌘⇧P
// typed at the start of the box: the session tools and the composer's own controls
const SLASH: [string, string][] = [
  ["compact", "Compact the conversation"], ["context", "Context in use"], ["cost", "Tokens and cost of this chat"],
  ["fork", "Fork into a new chat"], ["rewind", "Rewind to one of your messages"], ["handoff", "Hand off to a new chat with a summary"],
  ["cwd", "Continue in another folder (/cwd <folder>)"], ["vim", "Vim keys in the box on or off"],
  ["model", "Pick the model"], ["effort", "Pick the reasoning effort"], ["access", "Pick what the agent may do"],
  ["plan", "Plan first on or off"], ["clear", "Start a new chat"], ["help", "Keyboard shortcuts"],
  ["rename", "Rename this chat (/rename <title>)"], ["copy", "Copy the last reply"], ["btw", "Side chat: ask while the agent works"],
  ["recap", "Recap the last turn"],
  ["create-skill", "Draft a skill from this chat"],
  ["loop", "Repeat a prompt (/loop every 10m [max 5] [until DONE] <prompt>, /loop stop)"],
  ["tree", "Show this chat's forks as a tree"],
  ["goal", "Keep going turn after turn until a reply says it is done (/goal <prompt> until DONE)"],
]
// wave 4: only in a track's orchestrator chat
const WS_SLASH: [string, string][] = [["log", "Open a log (/log <topic>)"], ["deliver", "Set a goal and what counts as done (/deliver <outcome>)"]]
const TAKES_TEXT = ["rename", "btw", "loop", "goal", "cwd", "log", "deliver"]  // the commands that use what follows them
const TOOLS: Record<string, Tool> = { compact: "compact", context: "context", cost: "cost", fork: "fork", rewind: "rewind", handoff: "handoff" }
const ORCH_READ_ONLY = "A track's lead agent only reads; the runs and chats it starts do the work"
const MAX_FILES = 10  // the core refuses more, and files over 20 MB
/** The `data-row` of the first thread item on screen, or -1 (the thread is the rows' offsetParent). */
function firstInView(th: HTMLElement): number {
  for (const el of th.querySelectorAll<HTMLElement>(":scope > [data-row]")) if (el.offsetTop + el.offsetHeight > th.scrollTop) return Number(el.dataset.row)
  return -1
}
const TURN_KEYS = SHORTCUTS.flatMap(([, l]) => l).filter((s) => s.id.startsWith("turn-"))
const isPrompt = (it: Item) => it.kind === "row" && it.r.m.event === "user" && !it.r.m.steer
/** Context picked with @: a file (or some of its lines), or a pull request or issue; it goes with the message as a list. */
type Ctx = { kind: "file"; path: string; from?: number; to?: number } | { kind: "pr" | "issue"; number: number; title: string; url: string }
const lines = (c: { from?: number; to?: number }) => c.from == null ? "" : c.to != null && c.to !== c.from ? `${c.from}-${c.to}` : `${c.from}`
function ctxLine(c: Ctx) {
  if (c.kind !== "file") return `${c.kind === "pr" ? "pull request" : "issue"} #${c.number}: ${c.title} (${c.url})`
  const at = lines(c)
  return at ? `${c.path} ${at.includes("-") ? "lines" : "line"} ${at}` : c.path
}
const ctxLabel = (c: Ctx) => c.kind === "file" ? (lines(c) ? `${c.path}:${lines(c)}` : c.path) : `#${c.number} ${c.title}`

function MiniSelect({ id, label, items, value, onChange, open, onOpenChange, disabled, describedBy, short, row }: { id?: string; label: string; items: string[][]; value: string; onChange: (v: string) => void
                      open: boolean; onOpenChange: (o: boolean) => void; disabled?: boolean; describedBy?: string; short?: (v: string) => React.ReactNode; row?: (v: string) => React.ReactNode }) {
  return (
    <Select items={items.map(([value, label]) => ({ value, label: t(label) }))} value={value} onValueChange={(v) => onChange(String(v ?? ""))} open={open} onOpenChange={(o) => onOpenChange(o)} disabled={disabled}>
      <SelectTrigger id={id} aria-label={label} aria-describedby={describedBy} size="sm" className="border-transparent bg-transparent text-xs text-muted-foreground hover:text-foreground dark:bg-transparent">{short ? <SelectValue>{(v: string) => short(v)}</SelectValue> : <SelectValue />}</SelectTrigger>
      <SelectContent>{items.map(([v, l]) => row ? row(v) : <SelectItem key={v || "default"} value={v}>{t(l)}</SelectItem>)}</SelectContent>
    </Select>
  )
}

const WINDOW = 150   // items rendered at once in a long thread
// a queued message going out, by chat: Infinity while its send is out, then until its turn may show. Every view of the chat
// (the one just left, the one kept in the background) shares the queue, and only one may send its first item
const outgoing = new Map<string, number>()

/** One chat: its thread, the composer and the spec bar. Polls while a turn runs.
 *  Several can show at once (tiles): only the `active` one takes the keyboard, file drops and element ids. */
export function ChatView({ id, visible, title, home, onListChanged, onDeleted, active = true, tiled = false, onActivate, onCloseTile,
  headerExtra, onOpenChat, onNewChat, onHelp, onBusy }: {
  id: string; visible: boolean; title: string; home: string; onListChanged: () => void; onDeleted: () => void
  active?: boolean; tiled?: boolean; onActivate?: () => void; onCloseTile?: () => void; headerExtra?: React.ReactNode
  onOpenChat?: (id: string) => void; onNewChat?: () => void; onHelp?: () => void
  onBusy?: (id: string, busy: boolean) => void   // a turn runs or the queue waits to go: the app keeps the view working when it is left
}) {
  const I = (s: string) => (active ? s : undefined)
  const [data, setData] = useState<ChatData | null>(null)
  const [, setTick] = useState(0)
  const [err, setErr] = useState("")
  // a queue restored after a restart waits for the user: nothing is sent that they did not send in this session.
  // The hold itself is never saved, so every restart holds again; later opens in the session keep the memory's.
  // Read before the first useKept below, which marks the chat opened.
  const [restoredHeld] = useState(() => !openedThisSession(id) && (storedKept<Queued[]>(id, "queue") || []).length > 0)
  const [text, setText] = useKept(id, "text", "", true)
  // the box holds text a practorum://new link put there: someone else may have written it, so it says so until sent or cleared
  const [linked, setLinked] = useKept(id, "linked", false, true)
  useEffect(() => { if (!text.trim()) setLinked(false) }, [text])
  const [model, setModel] = useState(""), [auto, setAuto] = useState("high"), [effort, setEffort] = useState(""), [spec, setSpec] = useState(false)
  const [dismissed, setDismissed] = useState(-1)  // the spec the user chose to keep iterating on
  const [editing, setEditing] = useState(false), [deleting, setDeleting] = useState(false), [changes, setChanges] = useState(false)
  const [computerOpen, setComputerOpen] = useState(false), [changed, setChanged] = useState(0), [connsOpen, setConnsOpen] = useState(false)
  const [upgraded, setUpgraded] = useState<ReturnType<typeof retired>>(null)   // changed: files in the folder's git status
  const [quote, setQuote] = useState(""), [sideDraft, setSideDraft] = useState<{ text: string }>()   // a reply text quoted above the box; one sent to the side chat
  const [files, setFiles] = useKept<string[]>(id, "files", [], true)
  const [ctx, setCtx] = useKept<Ctx[]>(id, "ctx", [], true)
  const [answered, setAnswered] = useState<string[]>([])  // sent; hidden until the agent's answer record arrives
  const [toWs, setToWs] = useState(false)   // wave 4: the Make this a track dialog
  const [queue, setQueue] = useKept<Queued[]>(id, "queue", [], true), [held, setHeld] = useKept(id, "held", restoredHeld)  // messages for after the running turn; held: a Stop paused them
  const [away, setAway] = useKept<number[]>(id, "away", [])  // turn_done indexes of turns that ended while the window was hidden: they get a recap
  const [finding, setFinding] = useState(false), [side, setSide] = useState<false | "pane" | "sheet">(false), [sideAsk, setSideAsk] = useState<{ text: string }>(), [details, setDetails] = useState(false)
  const [treeOpen, setTreeOpen] = useState(false)   // wave 8: the session tree
  const [stopArmed, setStopArmed] = useState(false)
  const [composing, setComposing] = useState(false)   // an input method's marked text: the box shows its own text, underlined
  const [cmds, setCmds] = useState<{ skills: string[]; own: ChatCommand[] }>({ skills: [], own: [] })  // /<skill> and ~/.practorum/commands
  const specModel = useRef("")
  const [mention, setMention] = useState<number | null>(null), [q, setQ] = useState(""), [paths, setPaths] = useState<string[] | null>(null)  // @ file picker
  const [slash, setSlash] = useState(false), [sq, setSq] = useState("")  // / command menu
  const [open, setOpen] = useState(""), [usage, setUsage] = useState<"context" | "cost" | null>(null)  // open: model, effort, auto, rewind, handoff
  const [loopOpen, setLoopOpen] = useState(false)
  const [specOpen, setSpecOpen] = useState(false), [trust, setTrust] = useState<{ folder: string; retry: () => void } | null>(null)
  const [secret, setSecret] = useState<{ what: string; go: (reason: string) => Promise<unknown> } | null>(null), allowSecrets = useRef("")
  const [conns, setConns] = useState<string[]>([])  // the connectors in use, for the + menu
  const [block, setBlock] = useState<{ kind: string; detail: string } | null>(null)  // what would stop a message, shown before sending
  const [skill, setSkill] = useState<ReturnType<typeof parseSkill> | null>(null), skillSeen = useRef<number | null>(null)
  const dict = useRef<{ base: string; final: string } | null>(null)   // null: what the recognizer still says goes nowhere
  const mic = useDictation((fin, mid) => { const d = dict.current; if (!d) return; d.final += fin; setText(d.base + d.final + mid) }, (why) => toast.error(why))
  const hist = useRef(-1)  // which earlier message ↑ recalled
  const escAt = useRef(0)  // the last Esc in the box: a second one soon after clears it; Tab right after it leaves the box
  const st = useRef({ seq: 0, timer: 0, wait: 0, count: 0, sending: false, running: true, sawRun: false, engine: "",  // running: unknown until the first read
                      pushed: false, busy: false, again: false, handoff: -1,  // pushed: the core tells us when the chat changes; handoff: where it was asked
                      gen: undefined as number | undefined, msgs: [] as ChatMessage[] })  // the thread as read so far, and its read generation
  const open$ = useRef(onOpenChat); open$.current = onOpenChat
  const onScreen = useRef(visible); onScreen.current = visible
  const thread = useRef<HTMLDivElement>(null)
  const input = useRef<HTMLTextAreaElement>(null)

  const msgs = data?.messages || []
  // file edits and commands, started or finished: the changes sheet reads the diff again when this grows
  const edits = useMemo(() => {
    const calls = (msgs as AgentRecord[]).filter((m) => m.event === "tool_call" && ["edit", "run"].includes(kindOf(m))), ids = new Set(calls.map((m) => m.id).filter(Boolean))
    return calls.length + (msgs as AgentRecord[]).filter((m) => m.event === "tool_result" && ids.has(m.id)).length
  }, [msgs])
  useManaged()
  const engine = data?.meta?.engine || "claude-code"
  const models = useModels(engine)
  if (st.current.engine !== engine && data) {  // the chat starts from the Settings defaults of its engine (a model of another engine must not be sent)
    st.current.engine = engine
    const d = chatDefaults(engine); specModel.current = d.specModel
    const pickedModel = data.meta?.model || d.model   // the model it was last sent with (send_chat keeps it), else the default
    const old = retired(engine, pickedModel); setUpgraded(old)   // a saved retired model runs as its replacement
    const lesson = !data.meta?.track && !data.meta?.autonomy && !(data.messages || []).length ? takeLessonPreset() : null   // a new chat from a lesson
    const pick = ["off", "low", "medium", "high"].includes(lesson?.autonomy || "") ? lesson!.autonomy : ""
    const keptEffort = startLevel(engine, data.meta?.effort, d.effort)   // as the model: the one it was last sent with, else the default, else High
    setModel(old ? old.to : pickedModel); setEffort(keptEffort); setAuto(data.meta?.track ? "off" : data.meta?.autonomy || pick || d.autonomy)  // a track's orchestrator reads only
  }
  const feed = useContext(PanelFeed)
  // the side chat draws as a pane tab when the chat on screen has a pane (else in its own sheet); the tab and it close together.
  // In the pane it hides while the pane is not this chat's (another tile, a view with no folder) and shows again when it is.
  const pane = useContext(PaneSide), paneNode = active ? pane.node : null, paneOn = useRef(false), inPane = useRef<(() => void) | null>(null)
  const openSide = () => { setSide(paneNode ? "pane" : "sheet"); if (paneNode) pane.open() }
  const sideChange = (o: boolean) => { if (o) return; if (side === "pane" && paneNode) pane.close(); setSide(false) }
  useEffect(() => { if (paneOn.current && !pane.on && side === "pane") setSide(false); paneOn.current = pane.on }, [pane.on, side])
  inPane.current = side === "pane" ? pane.close : null
  useEffect(() => () => inPane.current?.(), [])   // the chat goes: its tab too
  useEffect(() => { if (active && visible && data) feed("chat:" + id, (data.messages || []) as AgentRecord[], !!data.running) }, [feed, active, visible, id, data])
  const busy = st.current.sending || st.current.running || Date.now() < st.current.wait
  const lastUser = msgs.map((m) => m.event).lastIndexOf("user")
  const specAt = msgs.map((m) => m.event).lastIndexOf("spec_ready")
  const showSpec = specAt > lastUser && specAt !== dismissed && !busy
  const specText = msgs.slice(0, specAt).findLast((m) => m.event === "agent_message")?.text || ""  // the whole spec (spec_ready holds its start)
  const freed = useMemo(() => (specText ? contextFreed(msgs, specText) : null), [msgs, specText])
  // a skill drafted by /create-skill opens for review once (not the ones already there when the chat opened)
  const skillAt = msgs.findLastIndex((m) => m.event === "notice" && m.kind === "skill_draft")
  useEffect(() => {
    if (!data) return
    if (skillSeen.current === null || skillAt <= skillSeen.current) { skillSeen.current = Math.max(skillSeen.current ?? -1, skillAt); return }
    skillSeen.current = skillAt
    setSkill(parseSkill(String((msgs[skillAt] as { draft?: string }).draft || "")))
  }, [data, skillAt])
  const cwd = data?.meta?.cwd || ""
  const rows = useMemo(() => rowsOf(withDeliverables(withRecaps(msgs as AgentRecord[], away), cwd)), [msgs, away, cwd])
  const items = useMemo(() => threadOf(rows), [rows])
  // where unread records start (04-016): read_at as it was when the chat opened; the divider stays until it opens again
  const readFrom = useRef<{ id: string; at: number | null } | null>(null)
  if (data && readFrom.current?.id !== id) readFrom.current = { id, at: typeof data.meta?.read_at === "number" ? data.meta.read_at : null }
  const firstNew = useMemo(() => {
    const at = readFrom.current?.at
    if (at == null || at >= msgs.length) return null
    const shown = new Set(rows.map((r) => r.m))
    return msgs.slice(at).find((m) => shown.has(m as AgentRecord)) || null
  }, [rows, msgs])   // eslint-disable-line react-hooks/exhaustive-deps
  const holds = (it: Item, m: unknown): boolean => it.kind === "row" ? it.r.m === m : it.kind === "group" ? it.rows.some((r) => r.m === m) : it.items.some((x) => holds(x, m))
  // what the user has seen: only while this chat shows and the window has focus
  const readTo = useRef(0)
  useEffect(() => {
    if (!visible || !data) return
    const mark = () => {
      if (document.visibilityState !== "visible" || !document.hasFocus() || msgs.length <= readTo.current) return
      readTo.current = msgs.length
      invoke("mark_read", { chat: id, at: msgs.length }).catch(() => {})
    }
    const timer = setTimeout(mark, 800)
    addEventListener("focus", mark); document.addEventListener("visibilitychange", mark)
    return () => { clearTimeout(timer); removeEventListener("focus", mark); document.removeEventListener("visibilitychange", mark) }
  }, [visible, id, msgs.length, !!data])   // eslint-disable-line react-hooks/exhaustive-deps
  const picked = useSelectionQuote(visible && active, ".msg.agent", thread)   // reply text selected: Reply, Quote in message, Ask on the side
  const folder = data?.meta?.cwd || "", running = !!data?.running
  useEffect(() => {   // the Changes count: read when the chat opens, when a turn ends and when the sheet closes
    if (!folder || running || changes) return
    let live = true
    invoke<number>("git_changed_count", { cwd: folder }).then((n) => { if (live) setChanged(n || 0) }, () => { if (live) setChanged(0) })
    return () => { live = false }
  }, [folder, running, changes])
  const [pr, setPr] = useState<{ number: number; url: string } | null>(null)
  useEffect(() => {   // the branch's pull request: read when the chat opens and when a turn starts or ends
    if (!folder) return
    let live = true
    invoke<{ number: number; url: string } | null>("branch_pr", { cwd: folder }).then((p) => { if (live) setPr(p || null) }, () => { if (live) setPr(null) })
    return () => { live = false }
  }, [folder, running])
  const subs = useMemo(() => progressOf(subagentsOf(msgs as Parameters<typeof subagentsOf>[0])), [msgs])
  const made = useMemo(() => folder ? artifactsOf(msgs as Parameters<typeof artifactsOf>[0], folder).length : 0, [msgs, folder])
  // an empty chat: the composer sits in the middle with the hero, and starter ideas come from the folder's state
  const empty = !!data && !rows.length && !data.running && !tiled
  const [ideas, setIdeas] = useState<string[]>([])
  useEffect(() => {
    if (!cwd || !empty) return
    let live = true
    invoke<string[]>("starter_ideas", { cwd }).then((got) => got, () => null)
      .then((got) => { if (live) setIdeas(got?.length ? got : ["explain", "tests", "review"]) })
    return () => { live = false }
  }, [cwd, empty])
  // a long thread renders a window of items: the last WINDOW, following new ones, until you scroll up or ask for more
  const [win, setWin] = useState<{ a: number; b: number | null } | null>(null)
  const len = items.length, pinned = win && win.a < len ? win : null   // a window past the end (after a rewind) follows the tail again
  const wa = pinned ? pinned.a : Math.max(0, len - WINDOW), wb = pinned ? Math.min(pinned.b ?? len, len) : len
  const texts = useMemo(() => (finding ? items.map(itemText) : []), [items, finding])   // built only while find is open
  const keep = useRef<number | null>(null)   // distance from the bottom to restore after Show earlier
  useLayoutEffect(() => {
    const th = thread.current
    if (th && keep.current != null) { th.scrollTop = th.scrollHeight - keep.current; keep.current = null }
  }, [wa])
  const reveal = useCallback((row: number) => setWin({ a: Math.max(0, row - WINDOW / 2), b: row + WINDOW / 2 >= len ? null : row + WINDOW / 2 }), [len])
  // the message you sent for the part on screen stays pinned above the thread; a click goes back to it
  const prompts = useMemo(() => items.flatMap((it, i) => (isPrompt(it) ? [i] : [])), [items])
  const [top, setTop] = useState(0)
  const pinAt = prompts.findLast((i) => i <= top) ?? -1, pin = pinAt >= 0 && pinAt < top ? pinAt : -1
  const pinText = pin >= 0 && items[pin].kind === "row" ? ((items[pin] as { r: { m: { text?: string } } }).r.m.text || "").trim().split("\n")[0] : ""
  function goRow(row: number, focus: boolean) {
    if (row < wa || row >= wb) reveal(row)
    requestAnimationFrame(() => requestAnimationFrame(() => {
      const el = thread.current?.querySelector<HTMLElement>(`:scope > [data-row="${row}"]`)
      if (!el) return
      el.scrollIntoView({ block: "start" })
      if (focus) el.focus({ preventScroll: true })
    }))
  }
  const clicked = useRef(false)   // the thread got the focus from a click: a letter is for the message box then
  function turnKey(e: React.KeyboardEvent<HTMLDivElement>) {   // J / K between the messages you sent, E opens that turn's tool calls
    if (document.documentElement.hasAttribute("data-nav")) return
    const s = TURN_KEYS.find((k) => keyHits(k, e.nativeEvent) && shortcutOn(k.id))
    const th = e.currentTarget, focused = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("[data-prompt]")
    if (!s || (clicked.current && !(focused && th.contains(focused)))) return
    e.preventDefault()
    const at = focused && th.contains(focused) ? Number(focused.dataset.row) : firstInView(th)
    if (s.id === "turn-next") { const n = prompts.find((i) => i > at); if (n != null) goRow(n, true); return }
    if (s.id === "turn-prev") { const n = prompts.findLast((i) => i < at); if (n != null) goRow(n, true); return }
    const p = prompts.findLast((i) => i <= at) ?? 0, q = prompts.find((i) => i > p) ?? Infinity
    const groups = [...th.querySelectorAll<HTMLElement>(":scope > [data-row]")].filter((el) => { const r = Number(el.dataset.row); return r > p && r < q })
      .flatMap((el) => [...el.querySelectorAll<HTMLButtonElement>(".e-group > button")])
    const opening = groups[0]?.getAttribute("aria-expanded") !== "true"
    for (const b of groups) if ((b.getAttribute("aria-expanded") === "true") !== opening) b.click()
  }
  const past = msgs.filter((m) => m.event === "user").map((m) => m.text || "")
  const questions = data?.running ? openQuestions(msgs as { event?: string; id?: unknown }[]).filter((q) => !answered.includes(q.id)) : []
  const lates = lateQuestions(msgs as { event?: string; id?: unknown }[]).filter((q) => !answered.includes(q.id))   // the agent stopped waiting
  const stack = [...questions.map((q) => ({ q, late: false })), ...lates.map((q) => ({ q, late: true }))]
  useEffect(() => { notifyQuestions(questions, { chat: id }) })
  const allDesk = useDesk(), desk = useMemo(() => allDesk.filter((r) => r.chat === id), [allDesk, id]), ask = desk.find((r) => r.question), askId = ask?.question?.id
  // how often a card about an app came or went: the question card that moves up then waits before it takes a click
  const deskMoves = useRef({ id: askId, n: 0 })
  if (deskMoves.current.id !== askId) deskMoves.current = { id: askId, n: deskMoves.current.n + 1 }
  // "for this chat" or "always": the rule is saved first, so the allow that follows is never without it
  const saveRule = (tool: string, bind?: string) => async (scope: "chat" | "always", pattern: string) => {
    try { await invoke("add_permission_rule", { tool, pattern, chat: scope === "chat" ? id : null, bind: bind ?? null }) }
    catch (e) { toast.error(t("Could not save the rule: {error}", { error: errorText(e) })); throw e }
  }
  // an answer the agent stopped waiting for: a new message (into the running turn when it can take one, else queued)
  async function answerLate(q: { id: string; text?: string }, text: string) {
    const msg = `Earlier you asked: ${q.text || ""}\n\nMy answer: ${text}`
    let ok = false
    if (!busy) ok = await send(msg)
    else if (steerable) {
      try { await invoke("steer_chat", { id, text: msg }); ok = true } catch (e) { setErr(t("Could not send: {error}", { error: errorText(e) })) }
    } else { setQueue((x) => [...x, { id: Date.now() + Math.random(), text: msg, files: [] }]); ok = true }
    if (ok) setAnswered((a) => [...a, q.id])
  }
  async function answer(qid: string, text: string) {
    try { await invoke("answer_question", { chat: id, id: qid, text }); setAnswered((a) => [...a, qid]) }
    catch (e) { toast.error(t("Could not send the answer: {error}", { error: errorText(e) })) }
  }
  // the reply being written; hidden once its whole block is in the thread (a read can briefly hold both)
  const lastMsg = msgs[msgs.length - 1]
  const turnFrom = msgs.map((m) => m.event).lastIndexOf("turn_start")
  const landed = (tl: string) => msgs.slice(turnFrom + 1).some((m) => m.event === "agent_message" && (m.text || "").startsWith(tl.trim()))
  const tail = (data?.running || data?.died) && data.tail && !landed(data.tail) ? data.tail : ""
  // a spec turn that runs: the spec pane can watch it fill from the live tail (01-015)
  const liveSpec = !!data?.running && !!msgs[lastUser]?.spec
  useStickyScroll(thread, msgs.length + tail.length, visible)
  // what the last turn ran into (limit, signed out, died), and the message to send again
  const banner = bannerOf(msgs, !!data?.running, !!data?.died)
  const lastSent = [...msgs].reverse().find((m) => m.event === "user" && !m.steer)
  const resend = () => { if (lastSent) send(lastSent.text || "", !!lastSent.spec, (lastSent.attachments as string[] | undefined) ?? []) }

  const poll = useCallback(async (seq: number) => {
    const s = st.current
    let d: ChatData
    s.busy = true
    try { d = await invoke<ChatData>("read_chat", { id, msgGen: s.gen ?? null, msgFrom: s.gen == null ? null : s.msgs.length }) }
    catch (e) { s.busy = false; if (seq === s.seq) setErr(t("Could not read this chat: {error}", { error: errorText(e) })); return }
    s.busy = false
    if (seq !== s.seq) return  // a newer chain took over while this read was in flight
    // only what is new comes back: add it to the copy (the same array when nothing is new, so nothing re-renders)
    const got = d.messages || []
    if (d.msgFrom === 0 || d.msgFrom == null) s.msgs = got
    else if (d.msgFrom === s.msgs.length) { if (got.length) { s.msgs = s.msgs.concat(got); didRecords(got) } }   // new records: a lesson may wait for one
    else { s.gen = undefined; s.again = true }   // out of step: read everything next time
    if (s.gen !== undefined || d.msgFrom === 0 || d.msgFrom == null) s.gen = d.msgGen
    d = { ...d, messages: s.msgs }
    if (d.running || (d.messages || []).length > s.count) s.wait = 0  // the turn showed up
    s.count = (d.messages || []).length
    if (s.sawRun && !d.running && (document.hidden || !onScreen.current)) {  // a turn ended while you were away or elsewhere: a notification, and a recap below it
      notify("chat", t("Chat reply ready"), d.meta?.title || t("chat"), { chat: id })
      const at = (d.messages || []).map((m) => m.event).lastIndexOf("turn_done")
      setAway((a) => [...a, at])
    }
    s.sawRun = !!d.running
    s.running = !!d.running
    if (s.handoff >= 0 && !d.running && Date.now() >= s.wait) {  // the hand-off ended: open the new chat
      const n = (d.messages || []).slice(s.handoff).find((m) => m.event === "notice" && m.kind === "handoff" && m.chat)
      s.handoff = -1
      if (n?.chat) open$.current?.(n.chat)
    }
    setData(d); setTick((t) => t + 1)
    clearTimeout(s.timer)
    if (s.again) { s.again = false; s.timer = window.setTimeout(() => poll(seq), 0) }  // it changed again during the read
    else if (s.running || Date.now() < s.wait) s.timer = window.setTimeout(() => poll(seq), s.pushed ? 5000 : 600)  // pushed: only a fallback
  }, [id])
  const startPoll = useCallback(() => { clearTimeout(st.current.timer); poll(++st.current.seq) }, [poll])

  useEffect(() => {
    const s = st.current
    s.count = 0; s.pushed = false; s.gen = undefined; s.msgs = []
    startPoll()
    watch("watch_chat", { id }).then((ok) => { s.pushed = ok })
    const off = onEvent<string>("chat-changed", (c) => {
      if (c !== id) return
      if (s.busy) s.again = true; else { clearTimeout(s.timer); poll(s.seq) }
    })
    return () => { s.seq++; clearTimeout(s.timer); off(); invoke("unwatch", { target: id }).catch(() => {}) }
  }, [startPoll, poll, id])
  // shown again: another view of this chat (a track's) may have changed it while it was idle (each view keeps its own watch)
  const shown = useRef(visible)
  useEffect(() => {
    if (visible && !shown.current) startPoll()
    shown.current = visible
    if (!visible) return
    addEventListener("practorum:computer-stopped", startPoll); return () => removeEventListener("practorum:computer-stopped", startPoll)
  }, [visible, id, startPoll])

  /** A typed /command: null when it ran here, the text to send for your own command or a skill, else undefined. */
  function command(name: string, args: string): string | null | undefined {
    if (slashes.some(([n]) => n === name) && (!args || TAKES_TEXT.includes(name))) { runSlash(name, args); return null }
    const own = cmds.own.find((c) => c.name === name)
    if (own) return own.body.includes("$ARGUMENTS") ? own.body.replaceAll("$ARGUMENTS", args) : own.body + (args ? "\n\n" + args : "")
    // claude runs a skill as a command of its own; codex is told to use it
    if (cmds.skills.includes(name) && engine !== "claude-code") return `Use the ${name} skill.` + (args ? "\n\n" + args : "")
  }
  const wsPicked = useRef(false)   // the user picked where this chat works: the default is not applied
  /** Send a message; true when it went out or a trust or secret question took it over. `queued`: one from the queue,
   *  sent with what the composer had when it was queued; a failed one stays in the queue, not in the box. */
  async function send(override?: string, specOverride?: boolean, attached?: string[], autoOverride?: string, queued?: Queued) {
    const s = st.current
    if (override == null && block && block.kind !== "trust") return false   // the line above the box says why
    setWin(null)   // what you send shows at the end
    let message = override ?? text.trim()
    if (override == null && quote && message) { message = quoteLines(quote) + "\n\n" + message; setQuote("") }
    dict.current = null   // the last words the recognizer sends after stop must not come back into the emptied box
    if (mic.state !== "idle") mic.stop()
    const typed = override == null && /^\/([\w:-]+)(?:\s+([\s\S]*))?$/.exec(message)
    if (typed) {  // a command typed out (or recalled)
      const r = command(typed[1], (typed[2] || "").trim())
      if (r === null) { setText(""); return false }
      if (r !== undefined) message = r
    }
    if (message) noteKeychainOnce(engine, model)
    if (override == null && ctx.length && message) message += "\n\nContext:\n" + ctx.map((c) => "- " + ctxLine(c)).join("\n")
    const sent = attached ?? (override == null ? files : [])
    if (s.sending || s.running || Date.now() < s.wait) {  // one turn at a time: the rest waits in the queue
      if (override == null && message) { setQueue((q) => [...q, { id: Date.now() + Math.random(), text: message, files, model, effort, auto }]); setText(""); setFiles([]); setCtx([]) }
      return false
    }
    if (!message) return false
    if (override == null) { setText(""); setFiles([]); setCtx([]); setHeld(false) }
    hist.current = -1
    setErr(""); s.sending = true; setTick((t) => t + 1)
    const sp = specOverride ?? spec
    let ok = false, taken = false
    // a new chat's default workspace (Settings → Worktrees), unless the user picked one in the menu
    const where = loadSettings().chatWorkspace || "place"
    let prompt = lastUser < 0 ? String(data?.meta?.profile_prompt || "") : ""   // its worktree profile's prompt goes first
    if (lastUser < 0 && !data?.meta?.branch && !wsPicked.current && where !== "place") {
      wsPicked.current = true
      const [mode, profile] = where.startsWith("worktree:") ? ["worktree", where.slice(9)] : [where, undefined]
      try { prompt = (await invoke<{ prompt?: string } | null>("chat_workspace", { id, mode, profile, homeOverride: home }))?.prompt || prompt }
      catch (e) { s.sending = false; setTick((t) => t + 1); setText((x) => x || message); toast.error(t("Could not set up: {error}", { error: errorText(e) })); return false }
    }
    const outgoing = prompt ? prompt + "\n\n" + message : message
    try {
      const reason = allowSecrets.current; allowSecrets.current = ""   // a reason holds for this one send
      await invoke("send_chat", { id, message: outgoing, engine, model: sp && specModel.current ? specModel.current : queued?.model ?? model, spec: sp, autonomy: autoOverride ?? auto,
        effort: queued?.effort ?? effort, homeOverride: home, attachments: sent, allowSecrets: reason || undefined })
      s.wait = Date.now() + 5000  // the process may need a moment before its first record
      didAct("chat-sent"); ok = true
    } catch (e) {
      const folder = trustFolder(e), what = secretStop(e)
      taken = !!(what || folder)
      // the answer sends it again; a queued one stays first in the held queue until then (Cancel keeps it there)
      const again = async () => { if (await send(message, specOverride, sent, autoOverride, queued) && queued) { setQueue((q) => q.filter((x) => x.id !== queued.id)); setHeld(false) } }
      if (what) setSecret({ what, go: async (reason) => { setSecret(null); if (override == null) { setText(""); setFiles([]); setCtx([]) } allowSecrets.current = reason; await again() } })
      else if (folder) setTrust({ folder, retry: () => { if (override == null) { setText(""); setFiles([]); setCtx([]) } again() } })
      else { setErr(t("Could not send: {error}", { error: errorText(e) })); toast.error(t("Could not send")) }
      if (!queued && (override == null || attached)) { setText((t) => t || message); setFiles((f) => (f.length ? f : sent)) }  // a refused file must not cost the message
    }
    s.sending = false
    startPoll()
    return ok || (taken && !queued)
  }
  // messages sent into the running turn that the agent took (their records are in the thread)
  const took = msgs.slice(msgs.map((m) => m.event).lastIndexOf("turn_start") + 1).filter((m) => m.event === "user" && m.steer).map((m) => m.text)
  // the queue: what the turn took leaves it; the rest goes out one per turn once the running one has ended,
  // first one sent into the turn that came too late for it
  // first one sent into the turn that came too late for it. An item leaves only once it went out: a failed send holds
  // the queue with it still first; nothing goes while one is being edited.
  const [qEdit, setQEdit] = useState<number | null>(null)
  useEffect(() => {
    const left = queue.filter((x) => !(x.steer && took.includes(x.text)))
    if (left.length !== queue.length) { setQueue(left); return }
    if (!queue.length || busy || held || qEdit != null) return
    const first = queue[0], s = st.current, until = outgoing.get(id) ?? 0
    // another view of this chat (the one just left, whose send is still out) sends it: wait for its turn like it does
    if (until > Date.now()) { if (until < Infinity) { s.wait = Math.max(s.wait, until); startPoll() } return }
    outgoing.set(id, Infinity)
    send(first.text, undefined, first.files, first.auto, first).then((ok) => {
      if (ok) { outgoing.set(id, Date.now() + 5000); setQueue((q) => q.filter((x) => x.id !== first.id).map((x) => ({ ...x, steer: false }))) }
      else { outgoing.delete(id); if (!(s.sending || s.running || Date.now() < s.wait)) setHeld(true) }   // it failed (a turn that started meanwhile: it waits)
    })
  }, [queue, busy, held, qEdit, took.join("\n")])
  const pending = busy || (queue.length > 0 && !held)
  useEffect(() => { onBusy?.(id, pending) }, [id, pending])   // eslint-disable-line react-hooks/exhaustive-deps
  const steerable = engine === "claude-code"  // claude takes a message mid-turn; codex exec reads its prompt once
  async function sendNow(q: Queued) {
    setHeld(false)
    if (!busy) { setQueue((x) => [q, ...x.filter((y) => y.id !== q.id)]); return }  // the queue sends it next
    if (steerable && !q.files.length) {
      try { await invoke("steer_chat", { id, text: q.text }); setQueue((x) => [{ ...q, steer: true }, ...x.filter((y) => y.id !== q.id)]) }
      catch (e) { toast.error(t("Could not send it into the turn: {error}", { error: errorText(e) })) }
      return
    }
    setQueue((x) => [q, ...x.filter((y) => y.id !== q.id)])
    await stop(true, false)  // it cannot join the turn: stop it, then the queue sends this first
  }
  /** Stop the running turn. With the setting on (the default), the first Esc or click only asks. A plain Stop
   *  also pauses the queue, so nothing starts behind your back. */
  async function stop(sure = false, hold = true) {
    if (!sure && !stopArmed && loadSettings().confirmStop !== false) { setStopArmed(true); toast(keysOf("stop") ? t("Press {keys} again or click Stop to stop the agent", { keys: keysOf("stop") }) : t("Click Stop again to stop the agent")); return }
    setStopArmed(false)
    if (hold && queue.length) setHeld(true)
    try { await invoke("stop_chat", { id }) } catch { /* already stopped */ }
    st.current.wait = 0; startPoll()
  }
  useEffect(() => { if (!stopArmed) return; const t = setTimeout(() => setStopArmed(false), 3000); return () => clearTimeout(t) }, [stopArmed])
  // your own commands and the engine's skills, for the / menu and typed commands
  useEffect(() => {
    if (!visible || !active || !data) return
    const cli = engine === "claude-code" ? "claude" : engine   // Grok Build does not get the other CLIs' own skills
    Promise.all([invoke<{ skills: Skill[] } | null>("list_skills", { repo: cwd || null }).catch(() => null),
                 invoke<ChatCommand[] | null>("list_commands").catch(() => null)])
      .then(([sk, own]) => setCmds({ skills: [...new Set((sk?.skills || []).filter((x) => x.cli === cli && x.enabled !== false).map((x) => x.name))], own: own || [] }))
  }, [visible, active, !!data, engine, cwd])

  const [back, setBack] = useState(0)   // the app came back to the front: what blocked a message may be fixed now
  useEffect(() => { const h = () => setBack((n) => n + 1); addEventListener("focus", h); return () => removeEventListener("focus", h) }, [])
  useEffect(() => {
    let live = true
    invoke<{ kind: string; detail: string } | null>("chat_send_check", { id, attachments: files })
      .then((b) => { if (live) setBlock(b || null) }, () => { if (live) setBlock(null) })
    return () => { live = false }
  }, [id, engine, cwd, files.join("\n"), data?.meta?.untrusted, !!trust, back])  // eslint-disable-line react-hooks/exhaustive-deps

  function attach(add: string[]) {
    const all = [...new Set([...files, ...add])]
    if (all.length > MAX_FILES) toast.error(t("At most {n} files per message", { n: MAX_FILES }))
    setFiles(all.slice(0, MAX_FILES))
  }
  const dropTo = useRef(attach); dropTo.current = attach
  // the native drop gives window-wide events, so the whole visible chat is the drop target
  useEffect(() => { if (visible && active) return onFileDrop((p) => dropTo.current(p)) }, [visible, active])

  // the box's Markdown colors: the highlighter loads once a chat is on screen
  const [md, setMd] = useState<((s: string) => string) | null>(null)
  // vi keys in the box: its own storage key, since the app writes its settings object whole
  const [vim, setVim] = useState(() => localStorage.getItem("practorum.vim") === "1"), [normal, setNormal] = useState(false), pend = useRef("")
  useEffect(() => { if (visible && !md) import("@/lib/highlight").then((m) => setMd(() => m.markdownHtml), () => {}) }, [visible, md])
  const mirror = useRef<HTMLDivElement>(null)
  function applyEdit(el: HTMLTextAreaElement, e: Edit) {
    // execCommand keeps the box's native undo; the input event updates the state
    el.setSelectionRange(e.from, e.to)
    if (e.insert) document.execCommand("insertText", false, e.insert)
    else if (e.from !== e.to) document.execCommand("delete")
    el.setSelectionRange(e.caret, e.caret)
  }

  // ↑ / ↓ in an empty or recalled (unchanged) box walk through this chat's earlier messages
  function recall(up: boolean) {
    const at = hist.current >= 0 && past[hist.current] === text ? hist.current : text ? -1 : past.length
    if (at < 0 || (!up && at === past.length)) return false  // edited text: the arrows move the caret
    const next = Math.max(0, at + (up ? -1 : 1))
    hist.current = next < past.length ? next : -1
    setText(past[next] ?? "")
    return true
  }

  function openPicker(at: number) {
    setMention(at); setQ("")
    invoke<string[]>("list_files", { cwd }).then(setPaths, () => setPaths([]))  // fresh each time: the agent adds files
  }
  function pickCtx(c: Ctx) {   // the typed "@" leaves the box; the pick becomes a chip
    const at = mention ?? text.length
    setMention(null)
    setText(text.slice(0, at) + text.slice(at + 1))
    setCtx((all) => all.some((x) => ctxLine(x) === ctxLine(c)) ? all : [...all, c])
    requestAnimationFrame(() => { const el = input.current; if (el) { el.focus(); el.setSelectionRange(at, at) } })
  }
  async function pickRef(n: number) {
    try { pickCtx(await invoke<Ctx>("gh_ref", { cwd, number: n })) }
    catch (e) { setMention(null); toast.error(t("Could not look up #{n}: {error}", { n, error: errorText(e) })) }
  }
  const range = /^(.+?):(\d+)(?:-(\d+))?$/.exec(q), ref = /^#(\d+)$/.exec(q.trim())
  const span = range ? { from: +range[2], to: range[3] ? +range[3] : undefined } : {}
  const hits = mention == null || ref ? [] : (paths || []).filter((p) => p.toLowerCase().includes((range ? range[1] : q).toLowerCase())).slice(0, 50)
  // ---------- session tools and slash commands ----------
  const tools = toolState(data, busy)
  // back after 10 minutes away, with a turn that ended meanwhile: the agent writes a short recap (a setting: one model call)
  const awayFrom = useRef({ at: 0, turns: 0 })
  useEffect(() => {
    const h = () => {
      const w = awayFrom.current
      if (document.hidden) { w.at = Date.now(); w.turns = away.length; return }
      const long = w.at > 0 && Date.now() - w.at >= 10 * 60_000
      w.at = 0   // one absence, at most one recap
      if (visible && active && long && loadSettings().modelRecap && away.length > w.turns && data?.meta?.session_id && !tools.compact)
        startTool({ tool: "recap" }, t("Writing a recap of what happened while you were away"))
    }
    document.addEventListener("visibilitychange", h); return () => document.removeEventListener("visibilitychange", h)
  })
  async function startTool(args: Record<string, string>, what: string) {
    const s = st.current
    s.sending = true; setTick((t) => t + 1)
    try { await invoke("chat_tool", { id, engine, model, homeOverride: home, ...args }); s.wait = Date.now() + 5000; toast(what) }
    catch (e) { s.handoff = -1; toast.error(t("Could not start: {error}", { error: errorText(e) })) }
    s.sending = false; startPoll()
  }
  async function runTool(tool: Tool) {
    if (tools[tool]) { toast(tools[tool]!); return }
    if (tool === "rewind" || tool === "handoff") setOpen(tool)
    else if (tool === "context" || tool === "cost") setUsage(tool)
    else if (tool === "compact") startTool({ tool: "compact" }, engine === "claude-code" ? t("Compacting the conversation") : t("Summarizing; the next message starts a new session"))
    else {
      try { const nid = await invoke<string>("fork_chat", { id }); toast.success(t("Forked into a new chat")); onListChanged(); onOpenChat?.(nid) }
      catch (e) { toast.error(t("Could not fork: {error}", { error: errorText(e) })) }
    }
  }
  async function rewind(index: number) {
    setOpen("")
    try {
      const back = await invoke<string>("rewind_chat", { id, index })
      setText(back); toast.success(t("Rewound: your message is back in the box")); startPoll()
      requestAnimationFrame(() => input.current?.focus())
    } catch (e) { toast.error(t("Could not rewind: {error}", { error: errorText(e) })) }
  }
  function handoff(to: string, toModel: string) {
    setOpen(""); st.current.handoff = msgs.length
    startTool({ tool: "handoff", toEngine: to, toModel }, t("Writing the hand-off summary"))
  }
  async function moveTo(typed: string) {   // /cwd: a CLI session cannot change folder, so a hand-off continues there
    if (tools.handoff) { toast(tools.handoff); return }
    const folder = typed || await pickFolder()
    if (!folder) return
    st.current.handoff = msgs.length
    startTool({ tool: "handoff", toCwd: folder }, t("Moving to {folder}: writing the hand-off summary", { folder }))
  }
  async function archive() {
    const a = !data?.meta?.archived
    const undo = { label: t("Undo"), onClick: () => invoke("archive_chat", { id, archived: false }).then(() => { startPoll(); onListChanged() }, (e) => toastError(e, t("Could not restore it"))) }
    try { await invoke("archive_chat", { id, archived: a }); toast.success(a ? t("Archived: find it under Archived in the list") : t("Unarchived"), a ? { action: undo } : {}); startPoll(); onListChanged() }
    catch (e) { toast.error(t("Could not archive: {error}", { error: errorText(e) })) }
  }
  const orchestrator = !!data?.meta?.track   // read only by flags, whatever level is sent (the engine pins it)
  const slashes = orchestrator ? [...SLASH, ...WS_SLASH] : SLASH
  /** wave 4: /log <topic> opens a logbook in the track and asks the orchestrator to fill it in. */
  async function openLogbook(topic: string, goal = false) {
    if (!topic && !goal) { toast(t("Give the log a topic: /log <topic>")); return }
    try {
      const l = await invoke<{ id: string; title: string }>("open_track_logbook", { ws: data?.meta?.track, topic: topic || t("Goal"), kind: goal ? "goal" : "logbook" })
      const msg = goal
        ? t("I opened goal {id} “{title}”. Before you start any work, agree with me on the outcome, the plan and how it will be validated, and write them into {id} (update_logbook: outcome, plan, validation). Then deliver it, link the runs as evidence, and ask for a review (request_review) when you think it is done.", { id: l.id, title: l.title })
        : t("I opened log {id} “{title}”. Fill in what it is about and the tasks it covers (update_logbook), and keep it current.", { id: l.id, title: l.title })
      const s = st.current
      if (s.sending || s.running || Date.now() < s.wait) setQueue((q) => [...q, { id: Date.now() + Math.random(), text: msg, files: [] }])
      else await send(msg)
      dispatchEvent(new CustomEvent("practorum:logbook-opened", { detail: { ws: data?.meta?.track, id: l.id } }))
    } catch (e) { toastError(e, t("Could not open the log")) }
  }
  const [pickAccess, fullDialog] = useAccessPick("full-access")
  function cycleAuto() {
    if (orchestrator) { toast(t(ORCH_READ_ONLY)); return }
    const up = NEXT_AUTO[engine === "codex" && auto === "medium" ? "high" : auto] || "off", next = tooHigh(up) ? "off" : up   // on Codex the keys never turn on Full access
    setAuto(next); toast(accessName(next, engine))
  }
  // ---------- loops: the core sends the prompt on its interval, through the normal turn with this chat's settings ----------
  async function startLoop(p: LoopPlan) {
    try {
      await invoke("start_loop", { id, ...p, engine, model, autonomy: auto, effort, maxUsd: p.every === 0 ? loadSettings().goalUsd : undefined })
      setLoopOpen(false)
      toast.success(p.at ? t("It will be sent again at {time}", { time: new Date(p.at * 1000).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" }) })
        : t("Loop started: the first run starts in a few seconds"))
      startPoll()
    } catch (e) {
      const folder = trustFolder(e)
      if (folder) setTrust({ folder, retry: () => startLoop(p) }); else toast.error(t("Could not start the loop: {error}", { error: errorText(e) }))
    }
  }
  async function stopLoop() {
    try { await invoke("stop_loop", { id }); toast(t("Loop stopped")); startPoll() } catch (e) { toast.error(t("Could not stop the loop: {error}", { error: errorText(e) })) }
  }
  async function pauseLoop(paused: boolean) {
    try { await invoke("pause_loop", { id, paused }); toast(paused ? t("Loop paused") : t("Loop resumed")); startPoll() }
    catch (e) { toast.error(t("Could not pause the loop: {error}", { error: errorText(e) })) }
  }
  function runSlash(name: string, args = "") {
    if (TOOLS[name]) { runTool(TOOLS[name]); return }
    if (name === "loop") {
      if (!args) setLoopOpen(true)
      else if (args === "stop") stopLoop()
      else { const p = parseLoop(args); if (typeof p === "string") toast.error(p); else startLoop(p) }
      return
    }
    if (name === "tree") { setTreeOpen(true); return }
    if (name === "goal") { const p = parseGoal(args); if (typeof p === "string") toast.error(p); else startLoop(p); return }
    if (name === "rename") { if (args) rename(args); else setEditing(true); return }
    if (name === "log" || name === "deliver") { openLogbook(args, name === "deliver"); return }
    if (name === "btw") { setSideAsk({ text: args }); openSide(); return }
    if (name === "cwd") { moveTo(args); return }
    if (name === "vim") {
      const on = !vim; setVim(on); setNormal(false); try { localStorage.setItem("practorum.vim", on ? "1" : "0") } catch { /* storage full: kept for this session only */ }
      toast(on ? t("Vim keys on: Esc for normal mode, i to insert") : t("Vim keys off")); return
    }
    if (name === "copy") {
      const last = [...msgs].reverse().find((m) => m.event === "agent_message")?.text || ""
      if (last) copyText(last, tn(last.split("\n").length, "{n} lines", "{n} lines")); else toast(t("No reply to copy yet"))
      return
    }
    if (name === "recap") {
      const at = msgs.map((m) => m.event).lastIndexOf("turn_done")
      if (at >= 0) setAway((a) => [...a, at]); else toast(t("No finished turn yet"))
      return
    }
    if (name === "model" && models.length < 2) toast(t("{engine} has no other model to pick here", { engine: engineName(engine) }))
    else if (name === "access" && orchestrator) toast(t(ORCH_READ_ONLY))
    else if (name === "model" || name === "effort" || name === "access") setOpen(name === "effort" ? "model" : name)   // model and effort share one menu
    else if (name === "plan") setSpec(!spec)
    else if (name === "clear") onNewChat?.()
    else if (name === "help") onHelp?.()
    else if (name === "create-skill") {
      if (!data?.meta?.session_id) toast(t("Send a message first: the skill is drafted from the conversation"))
      else if (tools.compact) toast(tools.compact)  // busy, archived…: the same reasons as the other session tools
      else startTool({ tool: "skill" }, t("Drafting a skill from this chat"))
    }
  }
  const hit = ([n, d]: string[]) => n.startsWith(sq.toLowerCase()) || d.toLowerCase().includes(sq.toLowerCase())
  const slashHits = slashes.map(([n, d]) => [n, t(d)]).filter(hit)
  const ownHits = cmds.own.map((c) => [c.name, c.description]).filter(hit), skillHits = cmds.skills.map((n) => [n, t("Skill")]).filter(hit)
  const openConnectors = () => dispatchEvent(new CustomEvent("practorum:settings", { detail: "connectors" }))
  function insertCommand(n: string) {  // your commands and skills take text: the box gets "/name " to go on typing
    setSlash(false); setSq(""); setText("/" + n + " ")
    requestAnimationFrame(() => { const el = input.current; if (el) { el.focus(); el.setSelectionRange(n.length + 2, n.length + 2) } })
  }
  function closeSlash(keep: boolean) {
    setSlash(false)
    if (keep && sq) setText("/" + sq)
    requestAnimationFrame(() => input.current?.focus())
  }
  // ⌘⇧P access, ⌘⇧M model, ⌘F find, ⌥Space dictation: only in the chat that has the keyboard, never over an open popup
  const ptt = useRef(0)  // when ⌥Space went down: held, it is push-to-talk; tapped, it turns dictation on or off
  useEffect(() => {
    if (!visible || !active) return
    const popup = () => document.querySelector('[role="dialog"], [role="menu"], [role="listbox"]')
    const h = (e: KeyboardEvent) => {
      if (e.code === "Space" && e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && !popup() && shortcutOn("dictate")) {
        e.preventDefault()
        if (!e.repeat && mic.supported) { ptt.current = Date.now(); if (mic.state === "idle") toggleMic(); else { ptt.current = 0; mic.stop() } }
        return
      }
      if (e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "f" && !popup()) { e.preventDefault(); setFinding(true); return }
      if (e.metaKey && e.shiftKey && !e.ctrlKey && !e.altKey && !popup()) {
        const k = e.key.toLowerCase()
        if (k === "d" && folder && shortcutOn("changes")) { e.preventDefault(); setChanges(true) }
        else if (k === "a" && shortcutOn("side-chat")) { e.preventDefault(); setSideAsk(undefined); openSide() }
        else if (k === "p" && shortcutOn("autonomy")) { e.preventDefault(); cycleAuto() }
        else if (k === "m" && shortcutOn("model")) { e.preventDefault(); runSlash("model") }
        return
      }
      // a letter typed outside any field goes to the message box; Space stays with the focused button, and a key another
      // handler took (the thread's turn keys) stays with it. The key itself lands in the box that now has focus.
      if (e.key.length === 1 && e.key !== " " && !e.metaKey && !e.ctrlKey && !e.altKey && !e.isComposing && !e.defaultPrevented
          && !inField(e.target) && !popup() && !document.documentElement.hasAttribute("data-nav")) input.current?.focus()
    }
    const up = (e: KeyboardEvent) => {  // released after a hold: stop listening
      if ((e.code === "Space" || e.key === "Alt") && ptt.current && Date.now() - ptt.current > 400 && mic.state !== "idle") mic.stop()
      if (e.code === "Space" || e.key === "Alt") ptt.current = 0
    }
    addEventListener("keydown", h); addEventListener("keyup", up)
    return () => { removeEventListener("keydown", h); removeEventListener("keyup", up) }
  })

  function toggleMic() {
    if (mic.state !== "idle") { mic.stop(); return }
    dict.current = { base: text && !/\s$/.test(text) ? text + " " : text, final: "" }
    mic.start()
  }

  // Esc from the app shell stops the turn on screen
  useEffect(() => {
    if (!visible || !active) return
    const onStop = () => { if (st.current.running) stop() }  // asks first, unless that is turned off
    addEventListener("practorum:stop-chat", onStop); return () => removeEventListener("practorum:stop-chat", onStop)
  })

  // text or files into the box, never sent by itself (the Browser panel's picks, a quoted selection)
  const compose = (text?: string, more?: string[]) => {
    if (text) setText((t) => (t.trim() ? t.replace(/\s*$/, "\n\n") : "") + text)
    if (more?.length) setFiles((f) => [...f, ...more.filter((x) => !f.includes(x))])
    input.current?.focus()
  }
  useEffect(() => {
    if (!visible || !active) return
    const onCompose = (e: Event) => {
      const d = (e as CustomEvent<{ text?: string; files?: string[]; chat?: string; taken: boolean; fromLink?: boolean }>).detail
      if (d.chat && d.chat !== id) return   // meant for another chat (a draft link's new one)
      d.taken = true
      compose(d.text, d.files)
      if (d.fromLink) setLinked(true)
    }
    addEventListener("practorum:compose", onCompose); return () => removeEventListener("practorum:compose", onCompose)
  })

  async function rename(next: string) {
    setEditing(false)
    const named = next.trim()
    if (!named || named === (data?.meta?.title || title)) return
    try { await invoke("rename_chat", { id, title: named }); toast.success(t("Renamed")); startPoll(); onListChanged() }
    catch { toast.error(t("Could not rename")) }
  }
  async function del() {   // asked first (the delete dialog): there is no undo
    setDeleting(false)
    try { const kept = await invoke<string | null>("delete_chat", { id }); forgetChat(id); toast.success(t("Chat moved to the Trash")); if (kept) toast(kept) }
    catch (e) { toastError(e, t("Could not delete chat")); return }   // still there: the chat stays open
    onDeleted()
  }

  // ---------- spec review ----------
  async function comments(notes: Note[]) {
    setSpecOpen(false)
    // each comment keeps where it was made: @line:N after its quote, and "line N:" before it
    const sent = await send("Change the plan with these comments:\n\n" + notes.map((n) => (n.quote ? `> ${n.quote.replace(/\n/g, "\n> ")}${n.line ? ` @line:${n.line}` : ""}\n` : "")
      + (n.line ? `line ${n.line}: ` : "") + n.text).join("\n\n"), true)
    return !!sent
  }
  async function approveSpec(where: "here" | "new", level: string, edited?: string) {
    setSpecOpen(false); didAct("spec-accepted")
    const spec = edited ?? specText
    // the user's edit goes with the approval: the agent builds that text, not its own
    if (where === "here") { send(edited === undefined ? APPROVE_TEXT : "The user edited the plan. Implement this approved version, then verify the result.\n\n" + edited, false, undefined, level); return }
    try {  // the same folder and trust; the spec is its first message
      const nid = await invoke<string>("new_chat", { engine, model, cwd, untrusted: !!data?.meta?.untrusted })
      await invoke("send_chat", { id: nid, message: "Implement this approved plan, then verify the result.\n\n" + spec, engine, model, spec: false,
        autonomy: level, effort, homeOverride: home, attachments: [] })
      setDismissed(specAt); onListChanged(); onOpenChat?.(nid); toast.success(t("Building the plan in a new chat"))
    } catch (e) { toast.error(t("Could not start the new chat: {error}", { error: errorText(e) })) }
  }

  async function newChatElsewhere() {
    const folder = await pickFolder()
    if (!folder) return
    try { const nid = await invoke<string>("new_chat", { engine, model, cwd: folder }); onListChanged(); onOpenChat?.(nid) }
    catch (e) { toastError(e, t("Could not start the chat")) }
  }

  const shownTitle = data?.meta?.title || title || t("chat")
  // the engine names a new chat from its first message: the list must show that name too
  const named = data?.meta?.title
  useEffect(() => { if (named && named !== title) onListChanged() }, [named])   // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <TrackTasks ws={data?.meta?.track || data?.meta?.shared_from}>
    <div id={I("chat")} hidden={!visible} className={cn("chat-tile h-full", ask && "[container-type:size]")} data-chat={id} data-active={active || undefined}
      onPointerDownCapture={tiled && !active ? onActivate : undefined} onFocusCapture={tiled && !active ? onActivate : undefined}>
      <div className={cn("flex h-full flex-col", ask && "overflow-x-hidden overflow-y-auto", tiled ? "px-4" : "mx-auto max-w-read px-6")}>
        <header className="flex h-14 shrink-0 items-center gap-2 border-b">
          {editing ? (
            <input autoFocus defaultValue={shownTitle} className="title-edit h-8 flex-1 rounded-md border bg-transparent px-2 text-base font-semibold outline-none focus:ring-2 focus:ring-ring/50"
              onFocus={(e) => e.currentTarget.select()}
              onKeyDown={(e) => {
                if (e.key === "Enter") { e.preventDefault(); e.currentTarget.blur() }
                else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); e.currentTarget.dataset.cancel = "1"; e.currentTarget.blur() }  // must not reach "stop chat"
              }}
              onBlur={(e) => e.currentTarget.dataset.cancel ? setEditing(false) : rename(e.currentTarget.value)} />
          ) : active ? <h1 id="chat-title" className="truncate text-title font-semibold">{shownTitle}</h1>
            : <h2 className="truncate text-title font-semibold">{shownTitle}</h2>}
          <span className="flex shrink-0 items-center gap-1.5 rounded-md border px-2 py-0.5 text-xs text-muted-foreground">
            <Logo id={engine} tile={false} className="size-3.5" />{engineName(engine)}
          </span>
          <div className="ml-auto flex items-center gap-1">
            {data?.running && <Button id={I("chat-stop")} size="sm" variant="destructive" onClick={() => stop()}><Square className="fill-current" />{stopArmed ? t("Stop the agent?") : t("Stop")}</Button>}
            <Tooltip>
              <TooltipTrigger render={<Button id={I("chat-side")} size="icon-sm" variant="ghost" aria-label={t("Side chat")} onClick={() => { setSideAsk(undefined); openSide() }}><MessagesSquare /></Button>} />
              <TooltipContent>{t("Side chat: ask without interrupting (/btw)")}</TooltipContent>
            </Tooltip>
            {headerExtra}
            <SessionMenu id={I("chat-tools")} state={tools} archived={!!data?.meta?.archived} onPick={runTool} onArchive={archive} data={data} onDetails={() => setDetails(true)} onTree={() => setTreeOpen(true)}
              onRename={() => setTimeout(() => setEditing(true), 0)} onLoop={() => setLoopOpen(true)} onComputer={() => setComputerOpen(true)}
              computerOn={!!data?.meta?.computer?.on} mouse={desk.some((r) => r.mode === "front")} onDelete={() => setDeleting(true)} onConnectors={() => setConnsOpen(true)}
              onTrack={!orchestrator && data?.meta?.cwd ? () => setToWs(true) : undefined} />
            <ToTrack open={toWs} onOpenChange={setToWs} chat={id} title={data?.meta?.title || ""} />
            {onCloseTile && <Button size="icon-sm" variant="ghost" aria-label={t("Close tile")} className="close-tile" onClick={onCloseTile}><X /></Button>}
          </div>
        </header>
        {cwd && (
          <div id={I("chat-env")} role="group" aria-label={t("Session")} className="flex h-9 shrink-0 items-center gap-2 border-b text-xs text-muted-foreground">
            <span className="flex min-w-0 items-center gap-1 truncate" title={shownPath(cwd)}><FolderOpen className="size-3.5 shrink-0" />{base(cwd)}</span>
            {data?.meta?.branch && (
              <span id={I("chat-branch")} className="flex min-w-0 items-center gap-1 truncate" title={data.meta.worktree}>
                <GitBranch className="size-3.5 shrink-0" />{data.meta.worktree ? t("Own worktree on branch") : t("On branch")} <code className="truncate font-mono">{data.meta.branch}</code>
              </span>
            )}
            <div className="ml-auto flex shrink-0 items-center gap-1">
              <Button id={I("chat-changes")} size="xs" variant="ghost" onClick={() => setChanges(true)} title={t("Review, comment, commit")}>
                <FileDiff />{!tiled && t("Changes")}
                {changed > 0 && <><span aria-hidden className="rounded-full bg-muted px-1.5 text-meta tabular-nums">{changed}</span>
                  <span className="sr-only">{tn(changed, "{n} changed file", "{n} changed files")}</span></>}
              </Button>
              {pr && folder && <PrChip repo={repoOf(folder)} number={pr.number} />}
              {pr && <Button id={I("chat-pr")} size="xs" variant="ghost" aria-label={t("Pull request #{n}", { n: pr.number })} onClick={() => openInPanel({ prUrl: pr.url }) || openUrl(pr.url)}><GitPullRequest />#{pr.number}</Button>}
              {subs.total > 0 && <Button id={I("chat-agents")} size="xs" variant="ghost" onClick={() => dispatchEvent(new CustomEvent("practorum:open-panel", { detail: "subagents" }))}>
                <Ring done={subs.done} total={subs.total} />{running && subs.running > 0 ? tn(subs.running, "{n} agent working", "{n} agents working") : t("{done} of {total} done", subs)}</Button>}
              {made > 0 && <Button id={I("chat-artifacts")} size="xs" variant="ghost" aria-label={tn(made, "{n} file from this chat", "{n} files from this chat")}
                onClick={() => dispatchEvent(new CustomEvent("practorum:open-panel", { detail: "artifacts" }))}><FileStack />{made}</Button>}
            </div>
          </div>
        )}
        <ConfirmDialog id={I("chat-delete") || "chat-delete-" + id} open={deleting} destructive title={t("Delete {name}?", { name: shownTitle })}
          description={data?.meta?.worktree ? t("It goes to the Trash, and its worktree is removed unless it has uncommitted changes. What it cost stays in Stats.")
            : t("It goes to the Trash with its side chat. What it cost stays in Stats.")}
          confirm={t("Delete")} onCancel={() => setDeleting(false)} onConfirm={del} />
        <ComputerDialog open={computerOpen} onOpenChange={setComputerOpen} chat={id} computer={data?.meta?.computer} untrusted={!!data?.meta?.untrusted} engine={engine} onChanged={startPoll} />
        <LoopBar id={I("chat-loop-bar")} loop={data?.meta?.loop} onStop={stopLoop} onPause={pauseLoop} />
        {data?.olderEngine && data.running && <p id={I("chat-older-engine")} role="status" className="mt-2 text-xs text-warning">
          {t("This turn runs on an older engine than the app's. The next turn uses the new one.")}</p>}
        <ComputerBar id={I("chat-computer-bar")} chat={id} computer={data?.meta?.computer} rows={desk} visible={visible} onChanged={startPoll} onCheck={() => setComputerOpen(true)} />
        {data?.meta?.archived && (
          <div id={I("chat-archived")} className="mt-3 flex shrink-0 items-center gap-2 rounded-md border px-3 py-1.5 text-xs text-muted-foreground">
            <Archive className="size-3.5" />{t("This chat is archived: it is hidden from the list.")}
            <Button size="xs" variant="ghost" className="ml-auto" onClick={archive}>{t("Unarchive")}</Button>
          </div>
        )}

        {(ask || stack.length > 0) && <div className="flex shrink-0 flex-col gap-2 pt-4">
          {ask?.question && <DeskCard key={ask.question.id} row={ask} q={ask.question} visible={visible} />}
          {stack.slice(0, 1).map(({ q, late }) => <QuestionCard key={q.id} q={q} pos={[1, stack.length]} late={late} guard={answered.length + deskMoves.current.n}
            onAnswer={(t) => (late ? answerLate(q, t) : answer(q.id, t))} onRule={late ? undefined : saveRule(q.tool || "", q.bind)} />)}
        </div>}
        {finding && <FindBar root={thread} rows={{ texts, first: wa, last: wb, reveal }} onClose={() => { setFinding(false); input.current?.focus() }} />}
        <div className={cn("relative flex flex-col", ask ? "min-h-24" : "min-h-0", empty ? "mt-auto" : "flex-1")}>
        {pin >= 0 && (
          <button id={I("chat-pinned")} title={t("Back to this message")} onClick={() => goRow(pin, true)}
            className="absolute inset-x-0 top-0 z-10 flex items-center gap-2 border-b bg-background px-3 py-1.5 text-left text-xs">
            <CornerUpLeft className="size-3.5 shrink-0 text-muted-foreground" /><span className="truncate">{pinText}</span>
          </button>
        )}
        <div id={I("chat-thread")} ref={thread} tabIndex={0} className={cn("relative flex min-h-0 flex-col gap-3 overflow-y-auto py-6", !empty && "flex-1")} onKeyDown={turnKey}
          onPointerDown={() => { clicked.current = true }} onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) clicked.current = false }}
          onScroll={(e) => {
            setTop(firstInView(e.currentTarget))
            const th = e.currentTarget, atTail = th.scrollHeight - th.scrollTop - th.clientHeight < 8
            if (atTail && win && win.b == null) setWin(null)
            else if (!atTail && !win && wa > 0) setWin({ a: wa, b: null })   // reading back: the window's start stays put
          }}>
          {wa > 0 && <Button id={I("chat-earlier")} variant="ghost" size="sm" className="self-center"
            onClick={() => { const th = thread.current; if (th) keep.current = th.scrollHeight - th.scrollTop; setWin({ a: Math.max(0, wa - WINDOW), b: win?.b ?? null }) }}>
            {tn(Math.min(WINDOW, wa), "Show {n} earlier message", "Show {n} earlier messages")}</Button>}
          {empty && <NewChatHero cwd={cwd} ideas={cwd ? ideas : []} onIdea={(text) => { setText(text); requestAnimationFrame(() => input.current?.focus()) }} />}
          <CardChat value={id}>{items.slice(wa, wb).map((it, i) => <Fragment key={it.kind + it.at}>
            {firstNew && holds(it, firstNew) && <div role="separator" aria-label={t("New messages")} className="new-divider flex items-center gap-2 text-meta font-medium text-brand"><span className="h-px flex-1 bg-brand/40" />{t("New")}<span className="h-px flex-1 bg-brand/40" /></div>}
            {isPrompt(it)
            ? <div data-row={wa + i} data-prompt tabIndex={-1} className="flex flex-col rounded-lg outline-none focus-visible:ring-2 focus-visible:ring-ring/50"><Contained><ThreadItem it={it} /></Contained></div>
            : <div data-row={wa + i} className="flex flex-col"><Contained><ThreadItem it={it} /></Contained></div>}</Fragment>)}</CardChat>
          {win?.b != null && <Button id={I("chat-latest")} variant="outline" size="sm" className="self-center"
            onClick={() => { setWin(null); requestAnimationFrame(() => { const th = thread.current; if (th) th.scrollTop = th.scrollHeight }) }}>{t("Jump to the latest")}</Button>}
          {tail && <Contained><LiveTail text={tail} /></Contained>}
          {data?.running && <ActivityLine id={I("chat-activity")} rows={rows} />}
          {data?.running && lastMsg?.event === "notice" && lastMsg.kind === "retry" && (
            <div id={I("chat-retry")} role="status" className="sline ml-9 flex items-center gap-2 text-xs text-muted-foreground">
              <Loader2 className="size-3.5 animate-spin" />
              {t("The model did not answer; trying again (attempt {n} of {max})", { n: Number(lastMsg.attempt) || 0, max: Number(lastMsg.max) || 0 })}
            </div>)}
        </div>
        </div>

        {liveSpec && !showSpec && (
          <div id={I("spec-live-bar")} className="mb-3 flex items-center gap-3 rounded-lg border border-brand/30 bg-brand/5 p-3">
            <ClipboardList className="size-4 shrink-0 text-brand" />
            <p className="flex-1 text-sm">{t("The agent is writing the plan.")}</p>
            <Button id={I("spec-watch")} size="sm" variant="outline" onClick={() => setSpecOpen(true)}>{t("Watch it")}</Button>
          </div>
        )}
        {showSpec && (
          <div id={I("spec-bar")} className="mb-3 flex items-center gap-3 rounded-lg border border-brand/30 bg-brand/5 p-3">
            <ClipboardList className="size-4 shrink-0 text-brand" />
            <div className="flex-1"><p className="text-sm font-medium">{t("The plan is ready")}</p><p className="text-xs text-muted-foreground">{t("No files have changed yet.")}{freed != null && <> <span id={I("spec-saves")}>{t("A new chat frees ~{pct}% of the context.", { pct: freed })}</span></>}</p></div>
            <Button id={I("spec-review")} size="sm" variant="outline" onClick={() => setSpecOpen(true)}>{t("Read the plan")}</Button>
            <Button id={I("spec-iterate")} size="sm" variant="outline" onClick={() => { setDismissed(specAt); input.current?.focus() }}>{t("Change it")}</Button>
            <Button id={I("spec-approve")} size="sm" onClick={() => send(APPROVE_TEXT, false)}>{t("Approve & build")}</Button>
          </div>
        )}

        {banner && <ChatBanner b={banner} onResend={resend} onAtReset={(at) => {
          // the chat's own loop would be replaced: it is never swapped for a one-shot without the user
          if (data?.meta?.loop) { toast(t("This chat already repeats a prompt; stop that loop first.")); return }
          if (lastSent) startLoop({ prompt: lastSent.text || "", every: 60, max: 1, until: "", at: Math.ceil(at) })
        }} />}
        <QueuePanel id={I("chat-queued")} queue={queue} setQueue={setQueue} busy={busy} steerable={steerable} held={held} onSendNow={sendNow} editing={qEdit} setEditing={setQEdit} />
        {cwd && <WorkspacePick id={id} cwd={cwd} home={home} initial={loadSettings().chatWorkspace} onPicked={() => { wsPicked.current = true }} recheck={`${!!trust}${!!data?.meta?.untrusted}${back}`} branch={data?.meta?.branch} worktree={data?.meta?.worktree} started={lastUser >= 0} engine={engine} agent={data?.meta?.agent} onChanged={() => { startPoll(); onListChanged() }} />}
        {block && (
          <div id={I("chat-blocker")} role="status" className="mb-2 flex items-center gap-2 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs">
            <span className="flex-1">{
              block.kind === "engine" ? t("{engine} is not installed on this Mac; install it to send", { engine: engineName(block.detail) })
              : block.kind === "folder" ? t("This chat's folder {folder} is gone", { folder: block.detail })
              : block.kind === "trust" ? t("Decide whether to trust {folder} before the agent works in it", { folder: block.detail })
              : t("A file cannot be sent: {why}", { why: block.detail })}</span>
            {block.kind === "trust" && <Button id={I("chat-blocker-trust")} size="xs" variant="outline" onClick={() => setTrust({ folder: block.detail, retry: () => {} })}>{t("Decide…")}</Button>}
            {block.kind === "engine" && INSTALL_URL[block.detail] && <Button id={I("chat-blocker-install")} size="xs" variant="outline" onClick={() => openUrl(INSTALL_URL[block.detail])}>{t("Install")}</Button>}
            {/* a CLI session lives in its folder, so a gone folder cannot be swapped: a new chat starts in another one */}
            {block.kind === "folder" && <Button id={I("chat-blocker-folder")} size="xs" variant="outline" onClick={newChatElsewhere}>{t("New chat in another folder…")}</Button>}
          </div>
        )}
        {quote && (
          <div id={I("chat-quote")} className="mb-2 flex items-start gap-2 rounded-lg border bg-muted/40 px-3 py-2 text-xs">
            <blockquote className="line-clamp-3 flex-1 border-l-2 pl-2 whitespace-pre-wrap text-muted-foreground">{quote}</blockquote>
            <Button size="icon-xs" variant="ghost" aria-label={t("Remove the quote")} onClick={() => setQuote("")}><X /></Button>
          </div>
        )}
        <div className={cn("relative rounded-xl border bg-card shadow-xs focus-within:border-ring/60", empty ? "mb-auto" : "mb-5")}>
          {slash && (
            <div className="absolute bottom-full left-0 z-10 mb-2 w-96 rounded-xl border shadow-md">
              <Command id={I("slash-menu")} shouldFilter={false}>
                <CommandInput autoFocus value={sq} onValueChange={setSq} placeholder={t("Type a command…")} aria-label={t("Command")}
                  onBlur={() => closeSlash(true)}
                  onKeyDown={(e) => {
                    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeSlash(true) }
                    else if (e.key === "Backspace" && !sq) { e.preventDefault(); closeSlash(false) }
                    else if (e.key === "Enter" && !slashHits.length && !ownHits.length && !skillHits.length) { e.preventDefault(); setSlash(false); send("/" + sq) }  // not a command: plain text
                  }} />
                <CommandList>
                  <CommandEmpty>{t("Not a command: ↵ sends “/{text}” as text", { text: sq })}</CommandEmpty>
                  <CommandGroup heading={t("Commands")}>
                  {slashHits.map(([n, d]) => {
                    const why = TOOLS[n] ? tools[TOOLS[n]] : null
                    return (
                      <CommandItem key={n} value={n} disabled={!!why} data-cmd={n} onMouseDown={(e) => e.preventDefault()}
                        onSelect={() => { setSlash(false); setSq(""); runSlash(n); if (!TOOLS[n]) requestAnimationFrame(() => input.current?.focus()) }}>
                        <span className="font-mono text-xs">/{n}</span><span className="truncate text-muted-foreground">{why || d}</span>
                        {n === "plan" && <CommandShortcut>{keysOf("spec")}</CommandShortcut>}{n === "access" && <CommandShortcut>{keysOf("autonomy")}</CommandShortcut>}{n === "model" && <CommandShortcut>{keysOf("model")}</CommandShortcut>}
                      </CommandItem>
                    )
                  })}
                  </CommandGroup>
                  {[["Your commands", ownHits], ["Skills", skillHits]].map(([g, list]) => (list as string[][]).length > 0 && (
                    <CommandGroup key={g as string} heading={t(g as string)}>
                      {(list as string[][]).map(([n, d]) => (
                        <CommandItem key={n} value={"/" + n} data-cmd={n} onMouseDown={(e) => e.preventDefault()} onSelect={() => insertCommand(n)}>
                          <span className="font-mono text-xs">/{n}</span><span className="truncate text-muted-foreground">{d}</span>
                        </CommandItem>
                      ))}
                    </CommandGroup>
                  ))}
                </CommandList>
              </Command>
            </div>
          )}
          {mention != null && (
            <div className="absolute bottom-full left-0 z-10 mb-2 w-96 rounded-xl border shadow-md">
              <Command id={I("file-picker")} shouldFilter={false}>
                <CommandInput autoFocus value={q} onValueChange={setQ} placeholder={t("Find a file…")} aria-label={t("Find a file")}
                  onBlur={() => setMention(null)}
                  onKeyDown={(e) => { if (e.key === "Escape") { e.preventDefault(); setMention(null); input.current?.focus() } }} />
                <CommandList>
                  {!ref && <CommandEmpty>{paths ? t("No matching files") : t("Loading…")}</CommandEmpty>}
                  {ref && (
                    <CommandItem value={"#" + ref[1]} onMouseDown={(e) => e.preventDefault()} onSelect={() => pickRef(+ref[1])}>
                      <GitPullRequest className="size-3.5" /><span className="text-xs">{t("Pull request or issue #{n}", { n: ref[1] })}</span>
                    </CommandItem>
                  )}
                  {hits.map((p) => (
                    <CommandItem key={p} value={p} onMouseDown={(e) => e.preventDefault()} onSelect={() => pickCtx({ kind: "file", path: p, ...span })}>
                      <span className="truncate font-mono text-xs">{p}{range && <span className="text-muted-foreground">:{lines(span)}</span>}</span>
                    </CommandItem>
                  ))}
                </CommandList>
              </Command>
            </div>
          )}
          {linked && (
            <div id={I("link-draft")} role="status" className="flex items-center gap-2 border-b bg-muted/40 px-3 py-1.5 text-xs text-muted-foreground">
              <Link2 className="size-3.5 shrink-0" aria-hidden /><span className="flex-1">{t("This text came from a link. Read it before you send it.")}</span>
              <Button id={I("link-draft-close")} size="icon-xs" variant="ghost" aria-label={t("Close")} onClick={() => setLinked(false)}><X /></Button>
            </div>
          )}
          {(files.length > 0 || ctx.length > 0) && (
            <div id={I("chat-chips")} className="flex flex-wrap gap-1.5 px-3 pt-3">
              {ctx.map((c) => {
                const Icon = c.kind === "file" ? FileCode : c.kind === "pr" ? GitPullRequest : CircleDot, label = ctxLabel(c)
                return (
                  <span key={ctxLine(c)} className="context-chip flex max-w-72 items-center gap-1 rounded-md border bg-muted/50 py-0.5 pr-0.5 pl-2 text-xs" title={ctxLine(c)}>
                    <Icon className="size-3 shrink-0 text-muted-foreground" aria-hidden /><span className="truncate">{label}</span>
                    <Button size="icon-xs" variant="ghost" aria-label={t("Remove {name}", { name: label })} onClick={() => setCtx(ctx.filter((x) => x !== c))}><X /></Button>
                  </span>
                )
              })}
              {files.map((f) => (
                <span key={f} className="attachment flex max-w-60 items-center gap-1 rounded-md border bg-muted/50 py-0.5 pr-0.5 pl-2 text-xs" title={f}>
                  <Paperclip className="size-3 shrink-0 text-muted-foreground" /><span className="truncate">{base(f)}</span>
                  <Button size="icon-xs" variant="ghost" aria-label={t("Remove {name}", { name: base(f) })} onClick={() => setFiles(files.filter((x) => x !== f))}><X /></Button>
                </span>
              ))}
            </div>
          )}
          {/* why a send failed, whole and announced, above the box it is about */}
          <p id={I("chat-err")} role="alert" hidden={!err} className="px-2.5 pt-2 text-xs break-words whitespace-pre-wrap text-destructive">{err}</p>
          <div className="relative">
          <div ref={mirror} aria-hidden hidden={composing} className="composer-mirror pointer-events-none absolute inset-0 overflow-hidden px-2.5 py-2 text-base break-words whitespace-pre-wrap md:text-sm">
            {md ? <span dangerouslySetInnerHTML={{ __html: md(text) + "\n" }} /> : text + "\n"}
          </div>
          <span id={I("chat-input-keys") || "chat-input-keys-" + id} hidden>{[keysOf("reasoning") && t("{keys} changes the reasoning level.", { keys: keysOf("reasoning", true) }), keysOf("spec") && t("{keys} turns Plan first on or off.", { keys: keysOf("spec", true) }),
            t("To move focus out of the box with Tab or Shift+Tab, press Esc first.")].filter(Boolean).join(" ")}</span>
          <Textarea id={I("chat-input")} ref={input} value={text} spellCheck={false} aria-label={t("Message")} aria-describedby={I("chat-input-keys") || "chat-input-keys-" + id}
            onScroll={(e) => { if (mirror.current) mirror.current.scrollTop = e.currentTarget.scrollTop }}
            onCompositionStart={() => setComposing(true)} onCompositionEnd={() => setComposing(false)}
            onPaste={(e) => {   // rich text (a page, a doc) lands as the Markdown the message is sent as; the box keeps its undo
              const md = pasteMarkdown(e.clipboardData.getData("text/html"))
              if (md != null) { e.preventDefault(); document.execCommand("insertText", false, md) }
            }}
            onChange={(e) => {
              const v = e.target.value, c = e.target.selectionStart
              if (v === "/" && !text) { setSlash(true); setSq(""); return }  // "/" in an empty box opens the command menu
              // a typed "@" that starts a word opens the file picker for the chat's folder
              if (cwd && v.length === text.length + 1 && v[c - 1] === "@" && (c === 1 || /\s/.test(v[c - 2]))) openPicker(c - 1)
              setText(v)
            }}
            placeholder={cwd ? t("Describe a task… (@ for files, / for commands)") : t("Describe a task… (/ for commands)")} className={cn("composer-input relative min-h-20 resize-none border-0 transition-none bg-transparent caret-foreground shadow-none focus-visible:ring-0 dark:bg-transparent", !composing && "text-transparent")}
            onKeyDown={(e) => {
              const esc = escAt.current; escAt.current = e.key === "Escape" ? Date.now() : 0
              const el = e.currentTarget
              if (vim && !e.metaKey && !e.ctrlKey && !e.altKey) {
                if (!normal && e.key === "Escape") { e.preventDefault(); escAt.current = 0; setNormal(true); return }
                if (normal) {
                  if (e.key === "u") { e.preventDefault(); document.execCommand("undo"); return }
                  const r = vimKey(el.value, el.selectionStart, e.key, pend.current)
                  if (r) {
                    e.preventDefault()
                    if (r.edit) applyEdit(el, r.edit); else if (r.caret != null) el.setSelectionRange(r.caret, r.caret)
                    pend.current = r.pending || ""
                    if (r.mode === "insert") setNormal(false)
                    return
                  }
                }
              }
              const keyEdit = (k: "Enter" | "Tab" | "ShiftTab") => {
                const ed = smartKey(el.value, el.selectionStart, k)
                if (ed && el.selectionStart === el.selectionEnd) { e.preventDefault(); applyEdit(el, ed); return true }
                return false
              }
              if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); send() }
              else if (e.key === "Enter" && !e.metaKey && !e.ctrlKey && !e.altKey && keyEdit("Enter")) { /* Shift+Enter in a list or code block */ }
              else if (e.key === "Tab" && !e.metaKey && !e.ctrlKey && !e.altKey && esc === 0 && keyEdit(e.shiftKey ? "ShiftTab" : "Tab")) { /* indent */ }
              else if (e.key === "Escape" && text && Date.now() - esc < 600) {  // Esc Esc empties the box (undo in the toast)
                const was = text; setText(""); escAt.current = 0
                toast(t("Cleared the box"), { action: { label: t("Undo"), onClick: () => setText((t) => t || was) } })
              }
              else if (e.key === "Tab" && e.shiftKey && esc === 0) { e.preventDefault(); setSpec(!spec) }  // ⇧Tab: spec mode; Esc, then ⇧Tab leaves backward
              else if (e.key === "Tab" && !e.metaKey && !e.ctrlKey && !e.altKey && esc === 0) {  // Tab: next reasoning level; Esc, then Tab leaves the box
                e.preventDefault(); const levels = effortLevels(engine), next = levels[(levels.findIndex(([v]) => v === effort) + 1) % levels.length][0]   // Tab in the box: the engine's next level
                setEffort(next); const label = levels.find(([v]) => v === next)?.[1]; toast(label ? t("Reasoning: {level}", { level: t(label) }) : next)
              }
              else if ((e.key === "ArrowUp" || e.key === "ArrowDown") && !e.shiftKey && !e.altKey && !e.metaKey && !e.ctrlKey && recall(e.key === "ArrowUp")) e.preventDefault()
            }} />
          </div>
          <div className="flex items-center gap-1 p-2 pt-0">
            <DropdownMenu onOpenChange={(o) => { if (o) invoke<ConnectorsConfig>("read_connectors").then((c) => setConns(Object.entries(c?.mcpServers || {}).filter(([, v]) => !v.disabled).map(([n]) => n)), () => setConns([])) }}>
              <DropdownMenuTrigger render={<Button id={I("chat-plus")} size="icon-sm" variant="ghost" aria-label={t("Add to the message")} className="text-muted-foreground"><Plus /></Button>} />
              <DropdownMenuContent align="start" className="w-56">
                <DropdownMenuItem data-plus="files" onClick={async () => attach(await pickFiles())}>{t("Add files…")}</DropdownMenuItem>
                <DropdownMenuSub>
                  <DropdownMenuSubTrigger data-plus="skills">{t("Skills")}</DropdownMenuSubTrigger>
                  <DropdownMenuSubContent>
                    {cmds.skills.length ? cmds.skills.map((n) => <DropdownMenuItem key={n} data-skill={n} onClick={() => insertCommand(n)}>/{n}</DropdownMenuItem>)
                      : <DropdownMenuItem disabled>{t("No skills")}</DropdownMenuItem>}
                  </DropdownMenuSubContent>
                </DropdownMenuSub>
                <DropdownMenuSub>
                  <DropdownMenuSubTrigger data-plus="connectors">{t("Connectors")}</DropdownMenuSubTrigger>
                  <DropdownMenuSubContent>
                    {conns.map((n) => <DropdownMenuItem key={n} data-connector={n} onClick={openConnectors}>{n}</DropdownMenuItem>)}
                    {conns.length > 0 && <DropdownMenuSeparator />}
                    <DropdownMenuItem data-plus="manage-connectors" onClick={openConnectors}>{t("Manage connectors…")}</DropdownMenuItem>
                  </DropdownMenuSubContent>
                </DropdownMenuSub>
              </DropdownMenuContent>
            </DropdownMenu>
            <Tooltip>
              <TooltipTrigger render={<Button id={I("chat-attach")} size="icon-sm" variant="ghost" aria-label={t("Attach files")} className="text-muted-foreground"
                onClick={async () => attach(await pickFiles())}><Paperclip /></Button>} />
              <TooltipContent>{t("Attach files or images (or drop them here)")}</TooltipContent>
            </Tooltip>
            {COMPUTER && <Tooltip>
              <TooltipTrigger render={<Button id={I("chat-computer")} size="icon-sm" variant="ghost" aria-label={t("Computer use")} aria-pressed={!!data?.meta?.computer?.on}
                className={data?.meta?.computer?.on ? "text-primary" : "text-muted-foreground"} onClick={() => setComputerOpen(true)}><Monitor /></Button>} />
              <TooltipContent>{data?.meta?.computer?.on ? t("Computer use is on…") : t("Computer use…")}</TooltipContent>
            </Tooltip>}
            <Tooltip>
              <TooltipTrigger render={<Button id={I("chat-mic")} size="icon-sm" variant={mic.state === "idle" ? "ghost" : "secondary"} aria-disabled={!mic.supported}
                aria-pressed={mic.state !== "idle"} aria-label={mic.state === "idle" ? t("Start dictation") : t("Stop dictation")} onClick={() => { if (mic.supported) toggleMic() }}
                className={cn("aria-disabled:cursor-default aria-disabled:opacity-50", mic.state === "idle" ? "text-muted-foreground" : "text-destructive")}>{mic.state === "starting" ? <Loader2 className="animate-spin" /> : <Mic />}</Button>} />
              <TooltipContent>{!mic.supported ? t("Dictation does not work here: this system has no speech recognition for apps like this one") : mic.state === "idle" ? t("Dictate") : t("Stop dictation")}</TooltipContent>
            </Tooltip>
            {vim && <span id={I("chat-vim")} className="font-mono text-xs text-muted-foreground">{normal ? t("Normal") : t("Insert")}</span>}
            {mic.state === "listening" && <span ref={mic.meter} id={I("chat-mic-level")} aria-hidden className="mic-level h-3 w-1 origin-bottom rounded-full bg-destructive" style={{ transform: "scaleY(var(--level, 0.1))" }} />}
            <ModelEffortMenu id={I("chat-model")} engine={engine} model={model} effort={effort} onModel={(v) => { setModel(v); setUpgraded(null) }} onEffort={setEffort}
              open={open === "model"} onOpenChange={(o) => setOpen(o ? "model" : "")} />
            {upgraded && <span id={I("model-upgraded")} role="status" className="text-xs text-muted-foreground">{t("{from} is retired: this chat uses {to}", { from: upgraded.from, to: upgraded.toName })}</span>}
            <MiniSelect id={I("chat-auto")} label={t("What the agent may do")} items={accessLevels(engine).map(([v, name]) => [v, name])} value={orchestrator ? "off" : accessLevel(auto, engine)} onChange={(v) => pickAccess(v, engine, setAuto)} open={!orchestrator && open === "access"}
              onOpenChange={(o) => setOpen(o ? "access" : "")} disabled={orchestrator} describedBy={orchestrator ? I("chat-auto-locked") || "" : undefined} short={(v) => <AccessLabel level={v} engine={engine} />} row={(v) => <AccessItem key={v} level={v} engine={engine} />} />
            {orchestrator && <span id={I("chat-auto-locked")} className="text-xs text-muted-foreground" title={t(ORCH_READ_ONLY)}>{t("Locked: lead agents only read")}</span>}
            <Tooltip>
              <TooltipTrigger render={
                <Button id={I("chat-spec")} size="sm" variant={spec ? "secondary" : "ghost"} aria-pressed={spec} onClick={() => setSpec(!spec)}
                  className={cn("text-xs", spec ? "text-brand" : "text-muted-foreground")}><ClipboardList />{t("Plan first")}</Button>} />
              <TooltipContent>{withKeys(t("The agent reads and writes a plan; nothing changes until you approve it"), "spec")}</TooltipContent>
            </Tooltip>
            <Button id={I("chat-send")} className="ml-auto" size="icon-sm" disabled={!text.trim() || (!!block && block.kind !== "trust")} aria-label={busy ? t("Queue for after this turn") : t("Send")} onClick={() => send()}>
              {st.current.sending ? <Loader2 className="animate-spin" /> : <ArrowUp />}
            </Button>
          </div>
        </div>
      </div>
      {data?.meta?.cwd && <ChangesSheet open={changes} onOpenChange={setChanges} cwd={data.meta.cwd} busy={busy} engine={engine} model={model} edits={edits} onSend={async (t) => { await send(t) }} />}
      <RewindDialog open={open === "rewind"} onOpenChange={(o) => setOpen(o ? "rewind" : "")} data={data} onRewind={rewind} />
      <HandoffDialog open={open === "handoff"} onOpenChange={(o) => setOpen(o ? "handoff" : "")} engine={engine} onHandoff={handoff} />
      <UsageDialog kind={usage} onClose={() => setUsage(null)} data={data}
        onBreakdown={(engine === "claude-code" || engine === "codex") && data?.meta?.session_id ? () => startTool({ tool: "context" }, t("Reading the context")) : undefined} />
      <DetailsDialog open={details} onOpenChange={setDetails} data={data} own={{ model, effort, autonomy: auto }} />
      <SessionTree id={id} open={treeOpen} onOpenChange={setTreeOpen} onOpen={(to) => onOpenChat?.(to)} />
      <ChatConnectorsDialog id={id} open={connsOpen} onOpenChange={setConnsOpen} />
      <SideChat id={id} engine={engine} model={model} autonomy={orchestrator ? "off" : auto} home={home} open={side === "sheet" || (side === "pane" && !!paneNode)} onOpenChange={sideChange} ask={sideAsk} draft={sideDraft} node={side === "pane" ? paneNode : null} onAnswered={() => { if (paneNode) pane.open(true) }}
        onToMain={(text) => compose(text + "\n\n")} onContinued={(nid) => { onListChanged(); onOpenChat?.(nid) }} />
      {picked && (
        <div id={I("reply-tools")} role="toolbar" aria-label={t("Selected text")} className="fixed z-50 flex gap-1 rounded-md border bg-popover p-1 shadow-md"
          style={{ left: picked.x, top: picked.y + 6 }} onMouseDown={(e) => e.preventDefault()}>
          <Button size="xs" variant="ghost" className="sel-reply" onClick={() => { setQuote(picked.text); document.getSelection()?.removeAllRanges(); input.current?.focus() }}>{t("Reply")}</Button>
          <Button size="xs" variant="ghost" className="sel-add" onClick={() => { compose(quoteLines(picked.text) + "\n\n"); document.getSelection()?.removeAllRanges() }}>{t("Quote in message")}</Button>
          <Button size="xs" variant="ghost" className="sel-side" onClick={() => { setSideDraft({ text: quoteLines(picked.text) + "\n\n" }); openSide(); document.getSelection()?.removeAllRanges() }}>{t("Ask on the side")}</Button>
        </div>
      )}
      <SpecPane engine={engine} open={specOpen && (showSpec || liveSpec)} onOpenChange={setSpecOpen} spec={liveSpec ? tail : specText} live={liveSpec} cwd={cwd} doc={"chat:" + id} onComments={comments} onApprove={approveSpec} freed={freed} />
      {fullDialog}
      <LoopDialog open={loopOpen} onOpenChange={setLoopOpen} onStart={startLoop} />
      <TrustDialog folder={trust?.folder || ""} onClose={() => setTrust(null)} onDone={() => trust?.retry()} />
      <SecretStopDialog what={secret?.what || ""} go={t("Send anyway")} onCancel={() => setSecret(null)} onGo={(reason) => secret!.go(reason)} />
      <AddSkillSheet open={!!skill} onOpenChange={(o) => { if (!o) setSkill(null) }} repo={cwd} initial={skill || undefined} />
    </div>
    </TrackTasks>
  )
}
