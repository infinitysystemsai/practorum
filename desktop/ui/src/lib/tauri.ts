// The Tauri bridge (withGlobalTauri). Tests replace window.__TAURI__ before the app loads.
import { loadSettings, type NotifyKind } from "@/lib/settings"
import { t, tn } from "@/lib/i18n"
import type { ListLook } from "@/lib/settings"
import { toastError } from "@/lib/errors"

type Bridge = {
  core: { invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T> }
  dialog?: { open: (o: Record<string, unknown>) => Promise<string | string[] | null> }
  opener?: { openUrl: (url: string) => Promise<void> }
  event?: { listen: <T>(name: string, cb: (e: { payload: T }) => void) => Promise<() => void> }
  notification?: {
    isPermissionGranted: () => Promise<boolean>
    requestPermission: () => Promise<string>
    // sound: a macOS system sound name; extra comes back with a click on the notification
    sendNotification: (o: { title: string; body?: string; sound?: string; extra?: Record<string, string> }) => void
  }
}
const bridge = () => (window as unknown as { __TAURI__: Bridge }).__TAURI__

/** Commands that start an agent, a run or an automation in a project folder (permissions.rs). For a folder nobody
 *  decided on yet the core answers `trust-needed:<folder>`: the app asks "Trust this folder?" (TrustHost) and, once
 *  the answer is saved, tries again. true: the question is about runs (they start only in a trusted folder). */
const TRUST_GATED: Record<string, boolean> = {
  pr_summary: false, pr_learn_guidelines: false, run_summary: false, git_draft_text: false, automation_agent: true,
  create_automation: true, run_automation: true, approve_run: true, resume_run: true, ack_note: true, revise_run: true, answer_merge: true,
  set_plugin_enabled: false,
}
type TrustAsker = (folder: string, run: boolean) => Promise<boolean>
let askTrust: TrustAsker | null = null
/** components/trust-dialog.tsx TrustHost: resolves true once a decision is saved, false when the user cancels. */
export const setTrustAsker = (f: TrustAsker | null) => { askTrust = f }

export function invoke<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const call = bridge().core.invoke<T>(cmd, args)
  if (!(cmd in TRUST_GATED)) return call   // every other command's promise as the bridge gives it
  return call.catch(async (e) => {
    const folder = /^trust-needed:(.+)$/s.exec(String(e))?.[1]
    if (!folder || !askTrust || !(await askTrust(folder, TRUST_GATED[cmd]))) throw e
    return bridge().core.invoke<T>(cmd, args)
  })
}

/** Folder picker, shown by the core (permissions.rs pick_folder): only a folder picked there becomes a new project's
 *  or chat's. null when cancelled or without the core (browser preview). */
export async function pickFolder(): Promise<string | null> {
  try { const d = await bridge().core.invoke<string | null>("pick_folder", { title: t("Choose a git repo") }); return typeof d === "string" ? d : null }
  catch { return null }
}

/** File picker for attachments; [] when cancelled or without the dialog plugin. */
export async function pickFiles(): Promise<string[]> {
  const dlg = bridge().dialog
  if (!dlg) return []
  try { const d = await dlg.open({ multiple: true, title: t("Attach files") }); return Array.isArray(d) ? d : d ? [d] : [] }
  catch { return [] }
}

/** An audio file for a notification sound; null when cancelled or without the dialog plugin. */
export async function pickSound(): Promise<string | null> {
  const dlg = bridge().dialog
  if (!dlg) return null
  try { const d = await dlg.open({ multiple: false, title: t("Choose a sound"), filters: [{ name: t("Sound"), extensions: ["aiff", "aif", "wav", "mp3", "m4a", "caf", "aac"] }] }); return typeof d === "string" ? d : null }
  catch { return null }
}

/** An event from the core; a no-op without the event bridge (browser preview). Returns the unsubscribe. */
export function onEvent<T>(name: string, cb: (payload: T) => void): () => void {
  const ev = bridge().event
  if (!ev) return () => {}
  const off = ev.listen<T>(name, (e) => cb(e.payload))
  return () => { off.then((f) => f()) }
}

/** Files dropped on the window (the native drop gives real paths; the web drop event does not). Returns the unsubscribe. */
export const onFileDrop = (cb: (paths: string[]) => void) =>
  onEvent<{ paths?: string[] }>("tauri://drag-drop", (p) => { if (p.paths?.length) cb(p.paths) })

/** Ask the core to push changes of a run, repo or chat (watch_run, watch_runs, watch_chat).
 *  True only when it will: otherwise keep polling at the old pace. */
export async function watch(cmd: string, args: Record<string, unknown>): Promise<boolean> {
  if (!bridge().event) return false
  try { return (await invoke(cmd, args)) === true } catch { return false }
}

/** Save a file the app made (a diagram, a chart) into ~/Downloads, under a new name; a toast says where. */
export async function download(name: string, data: string | Uint8Array): Promise<void> {
  const { toast } = await import("sonner")
  const bytes = typeof data === "string" ? new TextEncoder().encode(data) : data
  try { const path = await invoke<string>("save_download", { name, bytes: Array.from(bytes) }); toast.success(t("Saved {path}", { path })) }
  catch (e) { toastError(e, t("Could not save it")) }
}

/** Open a link in the system browser, never in the app window. One the app may not open (plain http to another
 *  host, an unknown scheme) says so, with the link to copy. */
export function openUrl(url: string) {
  const o = bridge().opener
  if (!o) { window.open(url, "_blank", "noopener"); return }
  Promise.resolve(o.openUrl(url)).catch(async () => {
    const { toast } = await import("sonner")
    toast.error(t("The app cannot open this link: {url}", { url }), { action: { label: t("Copy link"), onClick: () => { navigator.clipboard.writeText(url).catch(() => {}) } } })
  })
}

/** What a notification opens when clicked (the core checks it, shell.rs notification_target): a run folder, a chat id,
 *  a pull request (its repo folder and number: the Reviews page) or an automation (its dashboard). */
export type Target = { space?: string; chat?: string; automation?: string; repo?: string; pr?: number; inbox?: boolean; track?: string }

type Note = { title: string; body?: string; sound: string; extra: Record<string, string>; id: string }
type Bridged = NonNullable<Bridge["notification"]>

/** Sends one notification. An own sound file or a volume below full: it is silent and the core plays the sound
 *  (once per event, however many windows notify). */
function deliver(n: Bridged, { title, body, sound, extra, id }: Note) {
  const volume = loadSettings().notifyVolume ?? 1, own = !!sound && (sound.startsWith("/") || volume < 1)
  n.sendNotification({ title, body, ...(sound && !own ? { sound } : {}), ...(Object.keys(extra).length ? { extra } : {}) })
  if (own) invoke("play_sound", { sound, volume, id }).catch(() => {})
}

// notifications that come within a second of each other: more than 3 become one summary that opens the Inbox
let burst: Note[] = []
const flush = (n: Bridged) => {
  const notes = burst; burst = []
  if (notes.length <= 3) notes.forEach((x) => deliver(n, x))
  else deliver(n, { title: tn(notes.length, "{n} update", "{n} updates"), body: t("Open the Inbox to see them."), sound: loadSettings().notifySound || "",
                    extra: { inbox: "1" }, id: notes.map((x) => x.id).join("\n") })
}

/** A macOS notification of one kind, when Settings → Notifications lets that kind through (and, if asked, only
 *  while the app is in the background), with the sound chosen for that kind (else the general one). "test"
 *  always shows, at once; others wait up to a second in case more come (a burst becomes one summary). A click on
 *  it opens `target` (the core sends `notification-open`). `about`: what it is for, when its text can be the same again:
 *  the sound of one event plays once. Asks for permission the first time. No-op without the
 *  plugin (browser preview). */
export async function notify(kind: NotifyKind | "test", title: string, body?: string, target?: Target, about = "") {
  const n = bridge().notification, s = loadSettings()
  if (!n || (kind !== "test" && (s.notify?.[kind] === false || (s.notifyBackgroundOnly && document.hasFocus())))) return
  const own = kind === "test" ? undefined : s.notifySounds?.[kind], sound = own === "none" ? "" : own || s.notifySound || ""
  const extra = Object.fromEntries(Object.entries(target || {}).filter(([, v]) => v).map(([k, v]) => [k, String(v)])) as Record<string, string>
  const note = { title, body, sound, extra, id: [kind, title, body, JSON.stringify(extra), kind === "test" ? Date.now() : about].join("\n") }
  try {
    if (!(await n.isPermissionGranted()) && (await n.requestPermission()) !== "granted") return
    if (kind === "test") return deliver(n, note)
    if (burst.push(note) === 1) setTimeout(() => flush(n), 1000)
  } catch { /* notifications are a convenience */ }
}

// ---------- shapes the commands return ----------
export type Runtime = { python: string | null; ok: boolean; message: string; claude: boolean; codex: boolean; grok?: boolean; git: boolean; gh: boolean
  min?: { claude: string; codex: string; grok: string }
  sandbox?: string | null   // Linux, and WSL on Windows: "" when bwrap sandboxes the agents, else what to do; null elsewhere
  setup?: "wsl" | "tools" | null   // Windows: what the start screen's button can put in place (wsl_setup)
  title?: string; url?: string; note?: string }   // Windows: the start screen's heading and guide, and where projects belong   // the oldest agent CLI versions the engine works with
export type RunSummary = { space: string; status: string; features: number; done?: number; modified: number
  title?: string   // the brief's first line
  branch?: string; pr?: string   // the PR's branch and link, once a PR is open
  merges?: string[] }   // the merges that wait for your yes, as <feature>@<commit>
/** A change that waits for the user's yes before it is merged (src-tauri/src/merges.rs). */
export type MergeWait = { feature: string; description: string; risk: "low" | "high"; reasons: string[]; files: number; lines: number
  base: string; commit: string; checks: Check[]
  warning: string | null       // why the last answer did not count, or why it asks again
  answered: boolean | null }   // the answer, until the engine takes it
export type Check = { id?: string; kind: string; params?: Record<string, unknown>; status?: string; proves?: number[]; assertions?: string[]; log?: string }
export type Feature = { id: string; description?: string; status?: string; checks?: Check[]; commit_id?: string; milestone?: string; deps?: string[]
  preconditions?: string[]; expected?: string[] }
export type LogRecord = { ts?: string; event?: string; feature?: string; attempt?: number; text?: string; [k: string]: unknown }
export type Session = { role: string; title?: string }
export type RunData = { space: string; title?: string; status: string; error?: string; brief?: string; features?: Feature[]; tree?: { sessions?: Record<string, Session> }; log?: LogRecord[]; logGen?: number; logFrom?: number
  assertions?: { id: string; text: string }[]; assumptions?: string[]; clarifications?: { question: string; answer: string }[]
  limits?: { max_parallel?: number; max_attempts?: number; budget_steps?: number; budget_seconds?: number; used_steps?: number }
  notes?: string; budgetUsd?: number | null   // the planner's architecture notes; the run's USD cap
  merges?: MergeWait[]
  olderEngine?: boolean }   // started by an engine older than the app's
// a readiness check (practorum/readiness.py), in a run's `readiness` record and in a project's report
export type ReadyCheck = { name: string; ok: boolean; detail: string }
/** A scored criterion (practorum/readiness.py); the gate's checks are the level-1 ones, in category "Gate". */
export type ReadyCriterion = { name: string; category: string; level: number; ok: boolean; score: number; rationale: string }
export type ReadinessReport = { ok: boolean; checks: ReadyCheck[]; commands_from: string; at: number
  criteria: ReadyCriterion[]; level: number; score: number; commit: string; branch: string }
export type Service = { name: string; start: string; health?: string; stop?: string; timeout?: number }
export type PermissionRules = { allow: string[]; ask: string[]; block: string[] }
export type ChatSummary = { id: string; title?: string; engine?: string; cwd?: string; archived?: boolean; branch?: string; mtime?: number }
export type ChatMessage = { event: string; text?: string; name?: string; status?: string; ok?: boolean; kind?: string; chat?: string; [k: string]: unknown }
export type ChatData = { id: string; meta?: { title?: string; engine?: string; cwd?: string; session_id?: string; archived?: boolean; model?: string; effort?: string
  untrusted?: boolean; branch?: string; worktree?: string; autonomy?: string; track?: string; shared_from?: string; agent?: string
  profile_prompt?: string   // its worktree profile's prompt: it goes before the first message
  computer?: Computer; loop?: ChatLoop; read_at?: number }; running?: boolean; died?: boolean; messages?: ChatMessage[]
  olderEngine?: boolean   // the running turn is an older engine's than the app's
  msgGen?: number; msgFrom?: number   // messages from msgFrom on; 0: the whole chat (read_chat in lib.rs)
  tail?: string }   // the reply being written while a turn is open (tail.json)
export type Computer = { on?: boolean; apps?: string[] }   // computer use: off unless the user turned it on (computer.rs)
/** What computer use can do on this computer (computer.rs `computer_here`): each line a sentence of the core. */
export type ComputerHere = { available: boolean; mouse: boolean; limited: string[]; missing: string[] }
// desk_status: a chat, or a job of a run or an automation, that has one of the user's apps now; `question` waits for a yes or no
// (desktop/src-tauri/src/desk). A job's question waits for you ("Wait for me"), answered from the Inbox; no_picture: why there is none
export type DeskQuestion = { id: string; text: string; why: string; answers: string[]; mouse: boolean; no_picture?: string | null }
export type DeskRow = { chat?: string; job?: string; app: string; mode: "background" | "front"; waiting: boolean; question: DeskQuestion | null
  picture?: unknown; of?: { kind: string; space?: string; repo?: string; title?: string } }   // of: the job's run or automation (kind "task": an app task); picture: another value for each picture and place of the arrow; null: there is no picture
export type DeskPicture = { jpeg_base64: string; arrow: [number, number] | null; app: string }   // arrow: a pixel of the picture
export type DeskKnown = { on: boolean; apps: string[]; open: string[]; more: number   // open: apps in the chat's list that the user did not confirm; more: how many of them are not named
  shared?: { project: string | null; ids: string[] } | null   // the list is the one of this project, or (null) the one for everything; ids: the apps on it
  shares?: boolean[] }   // for each of `apps`, whether the user shares a window of it for pictures; not there where they need not
// desk_rules (desk/rules.rs): the app lists, what happens when nobody is there, and what works on this system
export type DeskLists = "own" | "project" | "all"
export type DeskKind = "send" | "delete" | "pay"
export type DeskNobody = "skip" | "wait" | { allow: DeskKind[] }
export type DeskApp = { name: string; id: string; real?: string | null }   // real: its own name, when the user typed another one
export type DeskProject = { name: string; repo: string; apps: DeskApp[]; testers: boolean; windows_programs: boolean; gone?: boolean }
export type DeskRules = { lists: DeskLists; all: DeskApp[]; nobody: DeskNobody; projects: DeskProject[]; problem: "broken" | "new" | null
  automations?: Record<string, { apps: DeskApp[]; nobody: DeskNobody | null }>   // an app task's own list and answer (null: as in Settings)
  system: { name: string; windows: boolean; linux: boolean }; works?: { look: boolean; act: boolean; mouse: boolean; missing: string[] } }
export type DeskChange = { lists: DeskLists } | { nobody: DeskNobody } | { add: { project?: string; app: string } } | { remove: { project?: string; app: string } }
  | { testers: { project: string; on: boolean } } | { windows_programs: { project: string; on: boolean } } | { forget: { project: string } }
// stop_keys (desk/hotkey.rs): the keys as they are pressed on this keyboard, and the choice they stand for; idle: not registered now
export type StopKeys = { keys: string; now: "idle" | "works" | "taken" | "types" | "failed" | "refused"; choice?: string; shift?: boolean; words?: boolean }   // words: `keys` is a text of the desktop
export type ChatLoop = { prompt: string; every: number; max: number; until?: string; runs: number; next: number; pending?: boolean
                         paused?: boolean; left?: number }   // loops.rs (left: seconds still to wait when it was paused)
export type ChatHit = { id: string; title: string; snippet: string; archived?: boolean }   // search_chats
export type Automation = { name: string; kind: string; repo?: string; engine?: string; brief?: string; paused?: boolean
                           // a time on days, an interval, or a cron expression (from cron or plain words, kept as text)
                           schedule?: { at?: string; days?: string[]; every?: number; cron?: string; text?: string }
                           next?: string[]                        // the next local times a schedule runs ("YYYY-MM-DDTHH:MM")
                           ask?: boolean                          // stop at the plan and wait for approval
                           after?: string; on?: "any" | "done" | "failed"   // a chained automation
                           body?: boolean; url?: string           // a webhook: append the body; its local URL
                           filter?: { path: string; op: "equals" | "contains" | "matches"; value: string }; per_hour?: number   // webhook
                           trigger?: string; source?: CloudSource; address?: string   // a cloud trigger: the server's id, the service, its address
                           event?: string; label?: string; branch?: string; action?: "build" | "qa"   // a github automation
                           channels?: string[]; emoji?: string   // a slack automation: the channel ids it watches, and the reaction it runs on (else mentions)
                           model?: string; effort?: string; cwd?: string; description?: string   // run options
                           notes?: string; dashboard?: boolean    // its memory between runs; whether a run published a dashboard
                           dashboards?: string[]; days?: Record<string, { done: number; noop: number; failed: number }>; visualization?: string   // runs that kept a dashboard, newest first; what it shows
                           merge_approval?: "off" | "high" | "always"   // its runs wait for your yes before a merge (unset: as the project says)
                           does?: "app-task"                      // a task in the user's apps (practorum/app_task.py), else a run that builds and checks
                           memory?: string; evolve?: number       // what runs keep in their notes; every N runs an agent proposes changes
                           running?: boolean; notes_sha?: string  // a run of it is working now; the notes' sha256 (an edit starts from it)
                           proposal?: { proposal: { brief?: string; description?: string; schedule?: string }; why: string; diff: string }
                           health?: { state: "degraded" | "paused"; fails: number; since: string }
                           stats?: { runs: number; done: number; failed: number; awaiting: number; noop: number; last: string | null
                                     did_work?: number; no_op?: number
                                     last_event?: Pick<AutomationEvent, "outcome" | "status" | "result"> | null } }   // the newest event, for Last result
// triggers.rs cloud_trigger_status: what the server says about each trigger (null without the plan, or when it did not answer)
export type CloudSource = "github" | "linear" | "slack" | "other"
export type CloudStatus = { entitled: boolean; relay: "off" | "connecting" | "connected"; error: string | null
                            triggers: { id: string; ready: boolean; last_event_at: number | null; waiting: number; lost: number }[] | null }
export type AutomationEvent = { ts: string; outcome: "ran" | "skipped" | "error" | "resumed"; space?: string; status?: string; why?: string
                                error?: string; via?: string; result?: "did_work" | "no_op" | "failed"; ms?: number; overridden?: boolean
                                does?: "app-task"; skipped?: number; report?: string }   // an app task's: the parts it skipped, its report file
// The connectors file never holds a secret: a saved value is {keychain: true}; a string is a new value to save.
export type SecretValue = { keychain: true } | string
export type McpServer = { type?: "http" | "sse"; command?: string; args?: string[]; env?: Record<string, SecretValue>
                          url?: string; headers?: Record<string, SecretValue>; disabled?: boolean; oauth?: boolean
                          disabled_tools?: string[]; approved_tools?: string[]; pending_tools?: string[]
                          oauth_error?: { step: "discovery" | "register" | "browser" | "token"; status: number | null; message: string; at: number }
                          auth?: "connected" | "expired" | "none" }  // sign-in state of a remote server, read only
export type ConnectorsConfig = { mcpServers: Record<string, McpServer> }
export type ConnectorTest = { ok: boolean; tools: string[]; error: string; stderr_tail: string }
export type ImportSource = { source: string; label: string; path: string; servers: { name: string; server: McpServer }[] }
// A project: a repo and the run defaults saved for it (missing keys fall back to Settings).
export type Project = { name: string; repo: string; defaults?: Record<string, string | number | boolean | null>; archived?: boolean }
export type SkippedAct = { job: string; n: number; times: number; app: string; what: string; says: string; why: string; no_picture: string | null }
export type InboxItem = { id: string; kind: "plan" | "merge" | "paused" | "failed" | "done" | "chat" | "question" | "review" | "automation" | "proposal" | "track_message" | "desk" | "desk-wait" | "app-task"; project: string; title: string
                          merge?: MergeWait
                          time: number; seen: boolean; done?: boolean; space?: string; chat?: string; automation?: string; job?: string
                          track?: string; text?: string   // track_message: what its orchestrator told the user
                          acts?: SkippedAct[]   // desk: what an agent skipped in other apps while nobody was there
                          repo?: string; number?: number; count?: number   // review: new comments on a PR waiting for a fix
                          // desk-wait: a job's agent waits for a yes to one act in another app; its card is the live one of desk_status
                          question?: { id: string; text: string; options: string[]; permission: boolean; in_chat?: boolean } }
// list_sessions: one row of the All runs and chats page (updated in unix ms; costUsd null when nothing was priced)
export type SessionRow = { kind: "run" | "chat"; id: string; title: string; status: string; project: string; engine: string
                           updated: number; costUsd: number | null; features?: number; done?: number   // a run's features, and those merged
                           computer?: string }   // a run of the user's other computer (sync), to read only: its id is no folder
// organize.json: pins, archived runs, sections, saved views and inbox snoozes (keys are "run:<space>" / "chat:<id>")
export type SavedView = { name: string; mode: "runs" | "chat"; filter: string; q: string; project: string; icon?: string; color?: string
  sort?: ListLook["sort"]; since?: ListLook["since"]; pr?: ListLook["pr"]; hide?: string[] }
export type Organize = { pinned: string[]; archived: string[]; sections: { name: string; items: string[] }[]
                         views: SavedView[]; snoozed: Record<string, number> }
// Settings → Skills. enabled: null when the app cannot turn it on or off.
export type ChatCommand = { name: string; body: string; description: string }   // ~/.practorum/commands/<name>.md
export type Skill = { name: string; description: string; source: "user" | "project" | "plugin" | "codex"; cli: "claude" | "codex"
                      plugin: string; enabled: boolean | null; dir: string; path: string; linked?: string }
export type Plugin = { id: string; name: string; cli: "claude" | "codex"; scope: string; project: string; version: string
                       enabled: boolean | null; description: string; path: string; skills: number }
