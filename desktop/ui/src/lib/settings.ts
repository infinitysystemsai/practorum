// Saved preferences, same localStorage key as before so nothing is lost on upgrade.
import { t } from "@/lib/i18n"

export type Theme = "dark" | "light" | "system"
/** How the sidebar list sorts and narrows its rows, and which row fields it hides (a saved view keeps the same; organize.rs checks it). */
export type ListLook = { sort?: "activity" | "created" | "name"; since?: "day" | "week" | "month"; pr?: "with" | "without"; hide?: string[]
  kinds?: ("run" | "chat" | "ws")[] }   // the kinds the list shows in one list (unset: the page's own)
export type Settings = {
  theme?: string; engine?: string; validator?: string; autoPr?: boolean; approvePlan?: boolean; sandbox?: boolean
  mergeApproval?: string   // a run asks before it merges: off (unset), high (a risky change), always
  // run limits: a USD cap (0/unset: none), minutes without output before a build stops (unset: 10), plans without an end-to-end check
  budgetUsd?: number; idleMinutes?: number; allowNoE2e?: boolean; skipUserTests?: boolean
  // the readiness gate also blocks on a failing test command; a run ends without waiting for left-undone notes
  readinessTests?: boolean; allowNotes?: boolean
  practorumHome?: string; prBase?: string; recentRepos?: string[]
  prLine?: boolean   // a run's pull request ends with "opened with Practorum" (unset: yes)
  chatWorkspace?: string   // where a new chat works unless picked: place, branch, worktree, worktree:<profile> (Settings → Worktrees)
  project?: string; projectsMigrated?: boolean  // the open project; recent repos were copied into projects once
  chatDefaultSet?: boolean  // the new-chat level default was settled once: existing installs kept High, new ones start at Medium
  // run defaults per role: plan uses the builder's engine; "" = the CLI's own default
  model?: string; planModel?: string; validatorModel?: string; effort?: string; planEffort?: string; validatorEffort?: string
  // run limits (unset = the engine's default; saves from before were strings, read with limitOf) and the readiness
  // gate before the first build (default block)
  maxParallel?: number; maxAttempts?: number; budgetSteps?: number; budgetMinutes?: number; readiness?: string
  // appearance, applied by public/appearance.js (also before the first paint); unset = the default
  sidebarWidth?: number; preset?: string; accent?: string; uiFont?: string; codeFont?: string; textSize?: string; density?: string; reduceMotion?: string
  vibrancy?: boolean   // the desktop shows, blurred, behind the sidebar (never with the High contrast preset)
  // notifications: a category is on unless set to false; sound "" = silent
  notify?: Partial<Record<NotifyKind, boolean>>; notifyBackgroundOnly?: boolean; notifySound?: string
  notifySounds?: Partial<Record<NotifyKind, string>>   // per kind: a sound name, "none", an audio file's path; unset = notifySound
  notifyVolume?: number          // 0–1 for the sounds; unset: full, as macOS plays them
  inboxKinds?: Partial<Record<InboxKind, boolean>>     // which events make inbox items; a kind is on unless false
  // layout: the list next to the rail hidden (⌘B), how it groups, the rail's order, the page zoom
  sidebarHidden?: boolean; sidebarGroup?: "none" | "status" | "project" | "time"; railOrder?: string[]; railHidden?: string[]; zoom?: number
  listLook?: Partial<Record<"runs" | "chat", ListLook>>   // the list's sort, range, PR filter and hidden row fields, per mode
  // chats: where a new chat starts, per engine; whether a stop asks first (unset: it asks)
  chat?: Record<string, ChatDefaults>; confirmStop?: boolean
  specDir?: string      // wave 4: where Save as file puts a spec, inside the chat's folder (docs/specs unless set)
  keepAwake?: boolean   // wave 4: engines keep the Mac awake (on unless false; the core reads <state>/keep-awake.off)
  modelRecap?: boolean   // after 10 minutes away, the agent writes a short recap (one model call each); off unless set
  goalUsd?: number       // a /goal stops once its turns spent this much (USD); unset: 20
  // Settings → Diffs: wrap long lines, +/- signs or color only, hide whitespace-only changes (the layout: practorum.diffSplit)
  diffWrap?: boolean; diffMarkers?: "signs" | "color"; diffWhitespace?: boolean
  chatLook?: { look?: string; image?: string; logo?: string; logoImage?: string }   // the new-chat screen: a built-in look or a local image
                                                   // (data URL) behind it; a built-in logo or a small local image
  setupDismissed?: boolean        // the finish-setup card hidden
  role?: string                   // what the user works on (setup card): orders lessons and connector picks; local only
  shortcutsOff?: string[]        // ids of lib/shortcuts.ts turned off in Settings → Shortcuts
  shortcutKeys?: Record<string, string>   // id → the key it has instead (a key test of lib/shortcuts.ts)
  autosPausedByApp?: string[]    // automations "Pause all" in the menu-bar item paused, resumed by it again
  autoUpdate?: boolean           // look for a newer version at launch and daily (a build with an updater); on unless false
}
/** When a run waits for the user's yes before a merge, as the pickers show it. */
export const MERGE_ASK: [string, string][] = [["off", "Off"], ["high", "Risky changes"], ["always", "Always"]]
/** A saved choice: undefined when nothing was chosen; one that is not in MERGE_ASK asks always, as in the engine. */
export const mergeChoice = (v: unknown) => v == null || v === "" ? undefined : MERGE_ASK.find(([x]) => x === v)?.[0] ?? "always"
/** What a run in `repo` asks when nobody picked, the engine's rule (`default_approval` in practorum/risk.py): the nearest
 *  project with a choice that it is or lies in, then Settings, then off. */
export const mergeDefault = (repo: string, projects: { repo: string; defaults?: Record<string, unknown> }[]) => {
  const holds = (p: { repo: string }) => repo === p.repo || repo.startsWith(p.repo + "/") || repo.startsWith(p.repo + "\\")
  const near = projects.filter((p) => holds(p) && mergeChoice(p.defaults?.mergeApproval)).sort((a, b) => b.repo.length - a.repo.length)[0]
  return mergeChoice(near?.defaults?.mergeApproval) ?? mergeChoice(loadSettings().mergeApproval) ?? "off"
}
/** What start_run gets for the choice on screen: an Off the engine takes by itself is not said, so an engine folder from
 *  before the setting starts too. High and Always always are: such an engine then refuses instead of merging unasked. */
export const mergeFlag = (value: string, dflt: string) => value === "off" && dflt === "off" ? undefined : value
/** The choices with "nothing picked" first, as "", which names what it gives now. */
export const mergeChoices = (dflt: string): [string, string][] =>
  [["", t("As the project says ({value})", { value: t(MERGE_ASK.find(([v]) => v === dflt)![1]) })], ...MERGE_ASK.map(([v, l]): [string, string] => [v, t(l)])]
/** What each choice does, in one sentence. */
export const MERGE_ASK_WHY: Record<string, string> = {
  off: "What passed its checks is merged at once.",
  high: "A change that touches sign-in, secrets, payments, migrations, deploy files or dependencies, is large, deletes a test or was not in the first plan waits for your yes; the rest is merged at once.",
  always: "Every change waits for your yes before it is merged.",
}
/** A saved run limit as a number: unset, "" or junk is undefined (older saves kept "3", newer keep 3). */
export const limitOf = (v: unknown): number | undefined => {
  const n = typeof v === "number" ? v : typeof v === "string" && v.trim() ? Number(v) : NaN
  return Number.isFinite(n) && n >= 0 ? n : undefined
}
export type RunLimits = Partial<Record<"maxParallel" | "maxAttempts" | "budgetSteps" | "budgetMinutes" | "budgetUsd" | "idleMinutes", unknown>>
/** start_run's limit options, all numbers, from saved settings (a project's defaults too) or the dialog's fields. */
export function runLimits(l: RunLimits) {
  const whole = (v: unknown) => { const n = limitOf(v); return n === undefined ? undefined : Math.round(n) }
  const minutes = whole(l.budgetMinutes)
  return { maxParallel: whole(l.maxParallel), maxAttempts: whole(l.maxAttempts), budgetSteps: whole(l.budgetSteps),
           budgetSeconds: minutes === undefined ? undefined : minutes * 60, budgetUsd: limitOf(l.budgetUsd), idleMinutes: limitOf(l.idleMinutes) }
}
/** Where Save as file puts a spec: a folder inside the chat's folder, docs/specs unless Settings names another. */
export function specDir(): string {
  const d = (loadSettings().specDir || "").trim().replace(/^\.\/+/, "").replace(/\/+$/, "")
  return d && !d.startsWith("/") && !d.startsWith("~") && !d.split("/").includes("..") ? d : "docs/specs"
}
export type ChatDefaults = { model?: string; effort?: string; autonomy?: string; specModel?: string }
/** A new chat's start, per engine: "" = the CLI's own default; autonomy Medium (the CLI judges which commands are safe). */
export const chatDefaults = (engine: string): Required<ChatDefaults> =>
  ({ model: "", effort: "", autonomy: "medium", specModel: "", ...(loadSettings().chat?.[engine] || {}) })

/** Once: an install that already has settings keeps the High level its chats always started at; a new install gets
 *  the Medium default. Returns the settings to save, or the same object when nothing changes. */
export function migrateChatDefault(s: Settings): Settings {
  if (s.chatDefaultSet) return s
  if (!Object.keys(s).length) return { chatDefaultSet: true }
  const chat = { ...s.chat }
  for (const engine of ["claude-code", "codex", "grok"]) chat[engine] = { autonomy: "high", ...chat[engine] }
  return { ...s, chat, chatDefaultSet: true }
}
export type NotifyKind = "plan" | "merge" | "question" | "paused" | "done" | "failed" | "chat" | "automation"
export type InboxKind = "plan" | "merge" | "paused" | "failed" | "done" | "chat" | "question" | "review" | "automation" | "proposal" | "track_message" | "desk" | "desk-wait" | "app-task"
// desk-wait is a job's agent blocked on your yes in another app; always fetched (no Settings switch), so a waiting job is never hidden
export const INBOX_KINDS: InboxKind[] = ["plan", "merge", "question", "desk-wait", "desk", "app-task", "review", "automation", "proposal", "paused", "failed", "done", "chat", "track_message"]
/** The kinds Settings → Inbox lets in. */
export const inboxKinds = (s: Settings) => INBOX_KINDS.filter((k) => s.inboxKinds?.[k] !== false)
const KEY = "practorum.settings"
// the 7 old themes collapse into their scheme
const LIGHT_OLD = new Set(["clean-light", "paper-cool", "paper-warm", "light"])

export function loadSettings(): Settings {
  try {
    const s = JSON.parse(localStorage.getItem(KEY) || "{}")
    if (!s || typeof s !== "object" || Array.isArray(s)) return {}  // stored "null", a number or a list must not kill init
    // every key press reads these: only text entries, so a bad saved value cannot break the keyboard
    if ("shortcutKeys" in s) s.shortcutKeys = Object.fromEntries(Object.entries(s.shortcutKeys || {}).filter(([, v]) => typeof v === "string"))
    if ("shortcutsOff" in s) s.shortcutsOff = Array.isArray(s.shortcutsOff) ? s.shortcutsOff.filter((v: unknown) => typeof v === "string") : []
    return s
  } catch { return {} }
}
/** The last known value of a list the core sends (runs, chats, stats), shown at launch until the core answers. */
export function readCache<T>(key: string, ok: (v: unknown) => boolean, fallback: T): T {
  try { const v = JSON.parse(localStorage.getItem("practorum.cache." + key) || "null"); return v != null && ok(v) ? v as T : fallback } catch { return fallback }
}
export function writeCache(key: string, v: unknown) { try { localStorage.setItem("practorum.cache." + key, JSON.stringify(v)) } catch { /* storage full: no cache */ } }
export function saveSettings(s: Settings) { try { localStorage.setItem(KEY, JSON.stringify(s)) } catch { /* private window */ } }

export function normalizeTheme(t?: string): Theme {
  if (t === "dark" || t === "light" || t === "system") return t
  return t && LIGHT_OLD.has(t) ? "light" : "dark"
}
export function isDark(t: Theme) {
  return t === "system" ? matchMedia("(prefers-color-scheme: dark)").matches : t === "dark"
}
