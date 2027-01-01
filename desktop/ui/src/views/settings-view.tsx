import { accessLevel, accessLevels, useAccessPick } from "@/components/access"
import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react"
import { SegPill } from "@/components/ui/seg-pill"
import { BackgroundLoopsSwitch } from "@/components/background-loops"
import { ModelPicker } from "@/components/model-picker"
import { FallbackModels } from "@/components/fallback-models"
import { SandboxSettings } from "@/components/sandbox-settings"
import { keyFields, keyProvider, ProviderKey, type KeyFields } from "@/components/provider-key"
import { Bell, BookOpen, Boxes, Waypoints, Check, Cpu, Download, FileDiff, FolderGit2, KeyRound, Puzzle, Stethoscope, Inbox, Keyboard, LayoutGrid, Loader2, MessageSquare, Monitor, MoreHorizontal, Palette, Pencil, Plug, Plus, Server, ShieldCheck, SlidersHorizontal, SquarePen, Trash2, UserRound, Wrench, X } from "lucide-react"
import { toast } from "sonner"
import { WINDOWS } from "@/lib/platform"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Label } from "@/components/ui/label"
import { Sheet, SheetContent, SheetDescription, SheetFooter, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Switch } from "@/components/ui/switch"
import { Textarea } from "@/components/ui/textarea"
import { EffortSelect, EngineSelect, ModelSelect } from "@/components/engine-select"
import { ConnectorDirectory } from "@/components/connector-directory"
import { Logo } from "@/components/logos"
import { ConnectorAuth } from "@/components/connector-auth"
import { ConnectorDetail, ReviewBanner, toolsOf } from "@/components/connector-detail"
import { PermissionsSettings } from "@/components/permissions-settings"
import { HooksSettings } from "@/components/hooks-settings"
import { ShortcutSettings } from "@/components/shortcut-settings"
import { Source, SourceContext } from "@/components/setting-source"
import { useConfirm } from "@/components/confirm-dialog"
import { argsOf, argsText, logoFor, presetServer, prettyName, secretKeys, serverLine, takeConnectorPick } from "@/lib/connectors"
import { ENGINES } from "@/lib/engines"
import { accentSwatches, CODE_FONTS, PRESETS, readableAccent, UI_FONTS } from "@/lib/appearance"
import { KINDS, kindInfo, SOURCE_PRESETS, setProviders, useProviders, type Provider, type ProviderKind, type ProviderTest } from "@/lib/providers"
import { chatDefaults, isDark, limitOf, MERGE_ASK, MERGE_ASK_WHY, mergeChoice, normalizeTheme, type ChatDefaults, type InboxKind, type NotifyKind, type Settings, type Theme } from "@/lib/settings"
import { invoke, notify, pickSound, type ConnectorTest, type ConnectorsConfig, type ImportSource, type McpServer, type Project, type Runtime } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { base } from "@/lib/format"
import { Skills } from "@/views/skills-view"
import { TrackDefaults } from "@/components/track-defaults"
import { Permissions, Services } from "@/views/run-settings"
import { didAct } from "@/lib/academy"
import { t, tn } from "@/lib/i18n"
import { agentFor, isManaged, tooHigh, useManaged } from "@/lib/managed"
import { AppearanceExtra, FontPick } from "@/views/appearance-extra"
import { DiagnosticsSettings } from "@/views/diagnostics-view"
import { DiffSettings } from "@/views/diff-settings"
import { PluginsSettings } from "@/views/plugins-settings"
import { SecretsSettings } from "@/views/secrets-settings"
import { ManagedNote } from "@/components/managed-note"
import { TeamNote } from "@/components/team-note"
import { AccountSettings } from "@/views/account-settings"
import { ComputerSettings } from "@/views/computer-settings"
import { Worktrees } from "@/views/worktree-settings"
import { findSetting, SettingsSearch, takeSetting } from "@/views/settings-search"
import { installUpdate, useUpdate } from "@/components/update-badge"
import { PageHeader } from "@/components/page-header"
import { toastError, errorText } from "@/lib/errors"

// the settings tabs under four headers, each with a line saying what it holds
export const SETTINGS_GROUPS = ["Workspace", "Agents", "Safety", "Support"] as const
export const SETTINGS_TABS = [
  { id: "general", label: "General", icon: SlidersHorizontal, group: "Workspace", description: "How a run moves from plan to build, its limits, the tools on this Mac and updates." },
  { id: "appearance", label: "Appearance", icon: Palette, group: "Workspace", description: "Theme, colors, fonts and text size. Changes show at once." },
  { id: "notifications", label: "Notifications", icon: Bell, group: "Workspace", description: "Which events send a macOS notification, and how." },
  { id: "inbox", label: "Inbox", icon: Inbox, group: "Workspace", description: "Which events make an Inbox item. Turning one off hides its items and leaves them out of the unread count." },
  { id: "shortcuts", label: "Shortcuts", icon: Keyboard, group: "Workspace", description: "Every keyboard shortcut, and the ones you turned off." },
  { id: "diffs", label: "Diffs", icon: FileDiff, group: "Workspace", description: "How changes are shown in runs, chats and pull requests." },
  { id: "worktrees", label: "Worktrees", icon: FolderGit2, group: "Workspace", description: "Each feature is built in a fresh checkout of {repo}. Prepare it and clean up old ones here. Saved on this Mac, never in the repo." },
  { id: "services", label: "Services", icon: Server, group: "Workspace", description: "Started in each checkout of {repo} before its checks and user tests, and stopped after. Saved on this Mac, never in the repo." },
  { id: "engines", label: "Engines", icon: Cpu, group: "Agents", description: "The defaults for new runs, chats and automations. Build with one engine and review with another for a real cross-vendor check." },
  { id: "chats", label: "Chats", icon: MessageSquare, group: "Agents", description: "Where a new chat starts, and how the message box behaves." },
  { id: "models", label: "Model sources", icon: Boxes, group: "Agents", description: "Models from other providers, used with your own key. Codex runs OpenAI-compatible, OpenRouter and local Ollama models; Claude Code runs Anthropic-compatible ones. They show in every model picker." },
  { id: "connectors", label: "Connectors", icon: Plug, group: "Agents", description: "MCP servers the agents can use during runs and chats, and issue links." },
  { id: "tracks", label: "Tracks", icon: Waypoints, group: "Agents", description: "What a new track starts with: its lead agent, budget, limits and models." },   // wave 4
  { id: "skills", label: "Skills", icon: BookOpen, group: "Agents", description: "Instructions the agents load when a task needs them." },
  { id: "plugins", label: "Plugins", icon: Puzzle, group: "Agents", description: "Bundles of skills, commands and connectors. Install one from a marketplace, turn it on or off, or uninstall it; a restart of the CLI applies a change." },
  { id: "permissions", label: "Permissions", icon: ShieldCheck, group: "Safety", description: "What agents may do without asking. Saved on this Mac, never in a repo; a project's rule wins over a global one for the same pattern." },
  { id: "computer", label: "Computer use", icon: Monitor, group: "Safety", description: "Which apps agents may use, and what happens when nobody is there. Each chat still has its own switch, which is off at the start." },
  { id: "secrets", label: "Secrets", icon: KeyRound, group: "Safety", description: "Keys and sign-ins kept in the macOS Keychain, and where each is used. Values are never shown: replace one with a new value, or delete it." },
  { id: "account", label: "Account", icon: UserRound, group: "Support", description: "Your Practorum plan, billing and team seats, and the usage counts you can choose to share." },
  { id: "diagnostics", label: "Diagnostics", icon: Stethoscope, group: "Support", description: "Versions, paths, logs and recent errors for a bug report. Secrets, e-mail addresses and your home folder are taken out of everything here." },
  { id: "advanced", label: "Advanced", icon: Wrench, group: "Support", description: "Where the engine lives. Only needed if the app can't find it." },
]

/** The title of the Settings page on screen: a section with the same title leaves its heading out (the page header has it). */
export const PageTitle = createContext("")

export function Section({ title, description, vars, children, action }: { title: string; description?: string; vars?: Record<string, string | number>; children?: React.ReactNode; action?: React.ReactNode }) {
  const same = useContext(PageTitle) === title
  return (
    <section className="flex flex-col gap-4">
      {(!same || description || action) && <div className="flex items-end justify-between gap-4">
        <div>{!same && <h2 className="text-title font-medium">{t(title)}</h2>}{description && <p className={cn("text-sm text-muted-foreground", !same && "mt-1")}>{t(description, vars)}</p>}</div>
        {action}
      </div>}
      {children}
    </section>
  )
}
export function Row({ label, hint, vars, htmlFor, children }: { label: string; hint?: React.ReactNode; vars?: Record<string, string | number>; htmlFor?: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-6 border-b px-4 py-3.5 last:border-0">
      <label htmlFor={htmlFor} className="flex shrink-[999] flex-col gap-0.5"><span className="text-sm">{t(label, vars)}</span>{hint && <span className="text-xs text-muted-foreground">{typeof hint === "string" ? t(hint, vars) : hint}</span>}</label>
      {children}
    </div>
  )
}

const THEME_CARDS: [Theme, string][] = [["dark", "Dark"], ["light", "Light"], ["system", "System"]]
function ThemePreview({ t }: { t: Theme }) {
  const light = t === "light"
  return (
    <div className={cn("flex h-20 gap-1.5 overflow-hidden rounded-md border p-1.5", light ? "bg-[#fcfcfc]" : t === "dark" ? "bg-[#121212]" : "bg-linear-to-r from-[#121212] from-50% to-[#fcfcfc] to-50%")}>
      <div className={cn("w-5 rounded-sm", light ? "bg-[#ededed]" : "bg-[#262626]")} />
      <div className="flex flex-1 flex-col gap-1">
        <div className="h-2 w-2/3 rounded-sm bg-[#3ecf8e]/70" />
        <div className={cn("h-2 w-full rounded-sm", light ? "bg-[#e4e4e4]" : "bg-[#2a2a2a]")} />
        <div className={cn("h-2 w-4/5 rounded-sm", light ? "bg-[#e4e4e4]" : "bg-[#2a2a2a]")} />
      </div>
    </div>
  )
}

const TOOLS: [keyof Runtime, string, string][] = [
  ["git", "git", "Needed for every run."], ["claude", "claude", "The Claude Code engine."], ["codex", "codex", "The Codex engine."], ["grok", "grok", "The Grok Build engine."],
  ["gh", "gh", "Pushes and pull requests."]]

function Tools() {
  const [rt, setRt] = useState<Runtime | null>(null)
  useEffect(() => { invoke<Runtime | null>("check_runtime").then(setRt, () => setRt(null)) }, [])
  if (!rt) return null
  const row = (name: string, hint: React.ReactNode, found: boolean, what = found ? t("Found") : t("Not found")) => (
    <Row key={name} label={name} hint={hint}><span className={cn("tool-state text-sm", found ? "text-muted-foreground" : "text-destructive")} data-tool={name}>{what}</span></Row>)
  return (
    <Section title="Tools on this Mac" description="Programs Practorum starts. Install the ones you need, then reopen the app.">
      <div id="tools" className="rounded-lg border bg-card">
        {row("python3", "Runs the engine. Needs 3.11 or newer.", rt.ok, rt.python ? `Python ${rt.python}` : t("Not found"))}
        {TOOLS.map(([k, name, hint]) => row(name, hint, !!rt[k]))}
        {/* the fix holds a command to copy, and braces t() would read as placeholders */}
        {typeof rt.sandbox === "string" && row("bwrap", rt.sandbox ? <span id="bwrap-fix" className="select-text">{rt.sandbox}</span> : rt.note ?? "Keeps each agent to its worktree.", !rt.sandbox)}
      </div>
    </Section>
  )
}

function Updates({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  const bg = useUpdate(), [state, setState] = useState<"idle" | "checking">("idle"), [available, setAvailable] = useState("")
  async function check() {
    setState("checking")
    try {
      const v = await invoke<string | null>("check_update", { install: false })
      if (v) setAvailable(v); else toast.success(t("Practorum is up to date"))
    } catch (e) { toastError(e, t("Could not check for an update")) }
    setState("idle")
  }
  const version = available || bg.version
  useManaged()
  if (isManaged("DisableUpdates")) return <Section title="Updates"><div className="rounded-lg border bg-card">
    <Row label="Check for a newer version"><ManagedNote k="DisableUpdates" /></Row></div></Section>
  return (
    <Section title="Updates">
      <div className="rounded-lg border bg-card">
        {bg.on && <Row label="Check for updates automatically" hint="At launch and once a day." htmlFor="set-auto-update">
          <Switch id="set-auto-update" checked={s.autoUpdate !== false} onCheckedChange={(v) => set({ autoUpdate: v })} /></Row>}
        <Row label={version ? "Version {v} is available" : "Check for a newer version"} vars={{ v: version }} hint={version ? "The app restarts after it installs." : undefined}>
          {version
            ? <Button id="update-install" size="sm" disabled={!!bg.busy} onClick={() => installUpdate(version)}>{t("Install and restart")}</Button>
            : <Button id="update-check" variant="outline" size="sm" disabled={state !== "idle"} onClick={check}>{state === "checking" ? t("Checking…") : t("Check for updates")}</Button>}
        </Row>
      </div>
    </Section>
  )
}

// the run limits the New run dialog starts from, with the engine's own ranges (lib.rs run_option_args); numbers
const LIMIT_ROWS = [["maxParallel", "Parallel builders", "4", 1, 16], ["maxAttempts", "Attempts per feature", "3", 1, 10],
  ["budgetSteps", "Step budget", "50", 1, 1000], ["budgetMinutes", "Time budget (minutes)", "30", 1, 7 * 1440]] as const

/** Shows what the core holds (`<state>/keep-awake.off`); the window's copy only fills in until it answers. */
function KeepAwake({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  const [on, setOn] = useState(s.keepAwake !== false)
  useEffect(() => { invoke<boolean>("keep_awake").then((v) => { if (typeof v === "boolean") setOn(v) }, () => {}) }, [])
  return <Switch id="set-keep-awake" checked={on} onCheckedChange={(v) => { setOn(v); set({ keepAwake: v }); invoke("set_keep_awake", { on: v }).catch(() => {}) }} />
}

function General({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  useManaged()
  const boxed = tooHigh("high")   // then the sandbox is the limit, and the engine never leaves it out
  return (
    <div className="flex flex-col gap-10">
      <Section title="Safety" description="What happens between planning and building.">
        <div className="rounded-lg border bg-card">
          <Row label="Show me the plan before anything is built" hint="A run stops after planning until you approve it." htmlFor="set-approve">
            <Source k="approvePlan"><Switch id="set-approve" checked={s.approvePlan !== false} onCheckedChange={(v) => set({ approvePlan: v })} /></Source>
          </Row>
          <Row label="Ask me before a merge" hint={MERGE_ASK_WHY[mergeChoice(s.mergeApproval) ?? "off"]}>
            <Source k="mergeApproval"><Seg id="set-merge-approval" label="Ask me before a merge" value={mergeChoice(s.mergeApproval) ?? "off"} options={MERGE_ASK} onChange={(v) => set({ mergeApproval: v })} /></Source>
          </Row>
          <TeamNote k="merge_approval" className="border-b px-4 py-2" />
          <Row label="Sandbox the build agent and the checks" hint="They may write only in the feature's worktree, temp folders and tool caches. Applies to new runs." htmlFor="set-sandbox">
            <Switch id="set-sandbox" checked={boxed || s.sandbox !== false} disabled={boxed} onCheckedChange={(v) => set({ sandbox: v })} />
          </Row>
          {boxed && <ManagedNote k="HighestAccessLevel" className="border-b px-4 py-2" />}
          <Row label="Check readiness before building" hint="Tools, a clean checkout, the worktree setup, the repo's build, its services and the plan's test commands, after you approve. Block stops the run when one fails; Warn only shows it.">
            <Seg id="set-readiness" label="Readiness gate" value={s.readiness || "block"} options={[["block", "Block"], ["warn", "Warn"], ["off", "Off"]]}
              onChange={(v) => set({ readiness: v })} />
          </Row>
          <Row label="Block on failing tests in the readiness check" hint="The check builds the repo and runs the plan's test commands. Off: a failing test only shows (nothing is built yet); a command that cannot run still blocks." htmlFor="set-readiness-tests">
            <Switch id="set-readiness-tests" checked={!!s.readinessTests} onCheckedChange={(v) => set({ readinessTests: v })} />
          </Row>
          <Row label="Open a pull request when a run finishes" hint="Pushes the run branch and opens a PR against the base branch." htmlFor="set-autopr">
            <Switch id="set-autopr" checked={!!s.autoPr} onCheckedChange={(v) => set({ autoPr: v })} />
          </Row>
          <Row label="PR base branch" htmlFor="set-base">
            <Input id="set-base" defaultValue={s.prBase || "main"} onBlur={(e) => set({ prBase: e.target.value.trim() || "main" })} className="h-8 w-40 font-mono text-xs" spellCheck={false} />
          </Row>
          <Row label="Name Practorum in pull requests" hint="A run's pull request ends with the line “opened with Practorum” and a link to practorum.com." htmlFor="set-prline">
            <Switch id="set-prline" checked={s.prLine !== false} onCheckedChange={(v) => set({ prLine: v })} />
          </Row>
        </div>
        <SandboxSettings />
      </Section>
      <Section title="Run limits" description="Apply to new runs. Empty: the engine's default.">
        <div className="rounded-lg border bg-card">
          <Row label="Keep the Mac awake while agents work" hint="Runs, chats and track lead agents keep this Mac from idle sleep while their agent works." htmlFor="set-keep-awake">
            <KeepAwake s={s} set={set} />
          </Row>
          {LIMIT_ROWS.map(([k, label, ph, lo, hi]) => (
            <Row key={k} label={label} htmlFor={"set-" + k}>
              <Source k={k}><Input id={"set-" + k} type="number" min={lo} max={hi} step={1} defaultValue={limitOf(s[k]) ?? ""} placeholder={ph} className="h-8 w-28 text-right font-mono text-xs"
                onBlur={(e) => { const v = Math.round(Number(e.target.value)); set({ [k]: e.target.value.trim() && v >= lo && v <= hi ? v : undefined }) }} /></Source>
            </Row>
          ))}
          <Row label="Cost cap per run (USD)" hint="The run stops when its agent calls cost more. Empty: no cap. Codex costs are estimated at API prices." htmlFor="set-budget-usd">
            <Source k="budgetUsd"><Input id="set-budget-usd" type="number" min={0} step={0.5} defaultValue={s.budgetUsd || ""} placeholder={t("No cap")} className="h-8 w-28 text-right font-mono text-xs"
              onBlur={(e) => { const v = Number(e.target.value); set({ budgetUsd: v > 0 ? v : undefined }) }} /></Source>
          </Row>
          <TeamNote k="budget_usd" className="border-b px-4 py-2" />
          <Row label="Stop a build with no output for (minutes)" hint="It counts as a failed attempt. 0 never stops it." htmlFor="set-idle">
            <Source k="idleMinutes"><Input id="set-idle" type="number" min={0} step={1} defaultValue={s.idleMinutes ?? 10} className="h-8 w-28 text-right font-mono text-xs"
              onBlur={(e) => { const v = Number(e.target.value); set({ idleMinutes: e.target.value.trim() === "" || !(v >= 0) ? undefined : v }) }} /></Source>
          </Row>
          <Row label="Allow plans without an end-to-end check" hint="Otherwise a plan needs a user test or a whole-repo check, or the run stops after planning." htmlFor="set-allow-no-e2e">
            <Source k="allowNoE2e"><Switch id="set-allow-no-e2e" checked={!!s.allowNoE2e} onCheckedChange={(v) => set({ allowNoE2e: v })} /></Source>
          </Row>
          <Row label="User tests" hint="After a stage's checks pass, a tester tries the plan's user scenarios. Off: the checks still run, and the run says the tests were skipped." htmlFor="set-user-tests">
            <Switch id="set-user-tests" checked={!s.skipUserTests} onCheckedChange={(v) => set({ skipUserTests: !v })} />
          </Row>
          <Row label="Don't block on left-undone notes" hint="Otherwise a run whose builders left work undone waits at the end until you acknowledge each note. On: they show as warnings." htmlFor="set-allow-notes">
            <Switch id="set-allow-notes" checked={!!s.allowNotes} onCheckedChange={(v) => set({ allowNotes: v })} />
          </Row>
        </div>
      </Section>
      <Tools />
      <Updates s={s} set={set} />
    </div>
  )
}

function Engines({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  useManaged()
  const engine = agentFor(s.engine || "claude-code"), validator = s.validator || ""
  type Key = "model" | "planModel" | "validatorModel" | "effort" | "planEffort" | "validatorEffort"
  const pair = (id: string, eng: string, model: Key, effort: Key) => (
    <Source k={[model, effort]}><div className="grid w-96 shrink-0 grid-cols-2 gap-2">
      <ModelSelect id={`set-${id}-model`} engine={eng} value={s[model] || ""} onChange={(v) => set({ [model]: v })} />
      <EffortSelect id={`set-${id}-effort`} engine={eng} value={s[effort] || ""} onChange={(v) => set({ [effort]: v })} />
    </div></Source>
  )
  return (
    <div className="flex flex-col gap-10">
      <Section title="Engines">
        <div className="rounded-lg border bg-card">
          <Row label="Builder" hint="Writes the code for each feature." htmlFor="set-engine">
            <Source k="engine"><div className="w-56"><EngineSelect id="set-engine" value={engine} onChange={(v) => set({ engine: v, model: "", planModel: "" })} /></div></Source>
          </Row>
          <Row label="Reviewer" hint="Can fail a feature, never pass one." htmlFor="set-validator">
            <Source k="validator"><div className="w-56"><EngineSelect id="set-validator" value={validator} onChange={(v) => set({ validator: v, validatorModel: "" })} none /></div></Source>
          </Row>
          <TeamNote k="other_vendor" className="border-b px-4 py-2" />
          <ManagedNote k="AllowedAgents" className="border-b px-4 py-2" />
        </div>
      </Section>
      <Section title="Run defaults" description="Model and reasoning effort for each step of a run. A new run can change them under Advanced.">
        <div className="rounded-lg border bg-card">
          <Row label="Plan" hint="Uses the builder's engine. Default model: the builder's.">{pair("plan", engine, "planModel", "planEffort")}</Row>
          <Row label="Build" hint="Writes the code for each feature.">{pair("build", engine, "model", "effort")}</Row>
          <Row label="Review" hint={validator ? "Reviews each feature." : "Pick a reviewer above first."}>{pair("review", validator, "validatorModel", "validatorEffort")}</Row>
        </div>
      </Section>
    </div>
  )
}

// A secret row of the form: value null means "saved in the Keychain, unchanged".
type SecretRow = { key: string; value: string | null }
type Draft = { original?: string; name: string; remote: boolean; sse?: boolean; command: string; args: string; url: string; secrets: SecretRow[]; flags: Pick<McpServer, "disabled" | "oauth"> }
const EMPTY: Draft = { name: "", remote: false, command: "", args: "", url: "", secrets: [], flags: {} }
const pickKey = (source: string, name: string) => source + "\u0000" + name
// value: "" asks for a new secret, null keeps the saved one
const toDraft = (name: string, s: McpServer, value: string | null): Draft => ({ name, remote: !!s.type, sse: s.type === "sse", command: s.command || "",
  args: argsText(s.args || []), url: s.url || "", secrets: secretKeys(s).map((key) => ({ key, value })), flags: { disabled: s.disabled, oauth: s.oauth } })

function TestResult({ r }: { r?: ConnectorTest | "running" }) {
  if (!r) return <span className="conn-test-result text-xs text-muted-foreground" />
  if (r === "running") return <span className="conn-test-result text-xs text-muted-foreground">{t("Testing…")}</span>
  if (r.ok) return <span className="conn-test-result flex items-center gap-1 text-xs text-brand"><Check className="size-3.5" />{tn(r.tools.length, "{n} tool", "{n} tools")}</span>
  return <span className="conn-test-result truncate text-xs text-destructive" title={r.stderr_tail || r.error}>{r.error}</span>
}

function Connectors({ adding, setAdding }: { adding: boolean; setAdding: (a: boolean) => void }) {
  const [cfg, setCfg] = useState<ConnectorsConfig>({ mcpServers: {} })
  const [draft, setDraft] = useState<Draft>(EMPTY), [browsing, setBrowsing] = useState(false)
  const [tests, setTests] = useState<Record<string, ConnectorTest | "running">>({}), [detail, setDetail] = useState<string | null>(null)
  const [found, setFound] = useState<ImportSource[] | null>(null), [picked, setPicked] = useState<Set<string>>(new Set())
  const [askRemove, removeDialog] = useConfirm("conn-remove")
  useManaged()
  const off = isManaged("DisableConnectors")   // the core refuses them too; one that is there can still be removed
  const load = useCallback(async () => {
    try { const c = await invoke<ConnectorsConfig>("read_connectors"); setCfg(c && c.mcpServers ? c : { mcpServers: {} }) }
    catch (e) { toast.error(t("Could not read connectors: {error}", { error: errorText(e) })) }
  }, [])
  useEffect(() => { load() }, [load])
  useEffect(() => { if (!adding) setDraft(EMPTY) }, [adding])

  async function call(cmd: string, args: Record<string, unknown>, ok: string) {
    try { await invoke(cmd, args); toast.success(ok); load(); return true }
    catch (e) { toast.error(t("Could not save: {error}", { error: errorText(e) })); return false }
  }
  async function save() {
    const name = draft.name.trim()
    if (!name || !(draft.remote ? draft.url.trim() : draft.command.trim())) { toast.error(draft.remote ? t("A connector needs a name and a URL") : t("A connector needs a name and a command")); return }
    const values = Object.fromEntries(draft.secrets.filter((r) => r.key.trim()).map((r) => [r.key.trim(), r.value === null ? { keychain: true as const } : r.value]))
    const args = draft.args.trim()
    const server: McpServer = draft.remote
      ? { type: draft.sse ? "sse" : "http", url: draft.url.trim(), headers: values, ...draft.flags }
      : { command: draft.command.trim(), args: argsOf(args), env: values, ...draft.flags }
    if (await call("save_connector", { name, server, original: draft.original || null }, draft.original ? t("Connector saved") : t("Connector added"))) {
      setAdding(false); didAct("connector-saved")
      if (draft.remote && !draft.original) test(name)  // a 401 here offers Connect on the card
    }
  }
  function edit(name: string) {
    setDraft({ ...toDraft(name, cfg.mcpServers[name], null), original: name })
    setAdding(true)
  }
  function pick(name: string, s: McpServer) {
    setBrowsing(false); setDraft(toDraft(name, s, "")); setAdding(true)
  }
  useEffect(() => {   // a pick from the setup card: now, or when it comes while this is open
    const take = () => { const p = takeConnectorPick(); if (p) pick(p.id, presetServer(p)) }
    take(); addEventListener("practorum:connector-pick", take); return () => removeEventListener("practorum:connector-pick", take)
  }, [])   // pick only uses state setters
  async function test(name: string) {
    setTests((x) => ({ ...x, [name]: "running" }))
    let r: ConnectorTest
    try { r = await invoke<ConnectorTest>("test_connector", { name }) } catch (e) { r = { ok: false, tools: [], error: errorText(e), stderr_tail: "" } }
    setTests((x) => ({ ...x, [name]: r }))
    if (r.ok) load()   // the test reviews its tools: a new one arrives turned off
  }
  async function scan() {
    try { setFound(await invoke<ImportSource[]>("scan_mcp_imports") || []); setPicked(new Set()) }
    catch (e) { toast.error(t("Could not look for servers: {error}", { error: errorText(e) })) }
  }
  async function importPicked() {
    const list = (found || []).flatMap((src) => src.servers.filter((s) => picked.has(pickKey(src.source, s.name))).map((s) => ({ source: src.source, name: s.name })))
    try {
      const added = await invoke<string[]>("import_connectors", { list })
      toast.success(tn(added.length, "Imported {n} connector", "Imported {n} connectors")); setFound(null); load()
    } catch (e) { toast.error(t("Could not import: {error}", { error: errorText(e) })) }
  }
  const setRow = (i: number, row: Partial<SecretRow>) => setDraft({ ...draft, secrets: draft.secrets.map((r, j) => (j === i ? { ...r, ...row } : r)) })

  const names = Object.keys(cfg.mcpServers)
  return (
    <Section title="Connectors"
      action={<div className="flex gap-2">
        <Button id="conn-import" variant="outline" size="sm" disabled={off} onClick={scan}><Download />{t("Import from other apps")}</Button>
        <Button id="conn-browse" variant="outline" size="sm" disabled={off} onClick={() => setBrowsing(true)}><LayoutGrid />{t("Find a connector")}</Button>
        <Button id="conn-new" size="sm" disabled={off} onClick={() => setAdding(true)}><Plus />{t("Add connector")}</Button>
      </div>}>
      {removeDialog}
      <ManagedNote k="DisableConnectors" />
      <div id="conn-list" className="grid grid-cols-1 gap-3 md:grid-cols-2">
        {names.length === 0 && (
          <div className="col-span-full flex flex-col items-center gap-2 rounded-lg border border-dashed px-6 py-12 text-center">
            <Plug className="size-6 text-muted-foreground" />
            <p className="text-sm font-medium">{t("No connectors yet")}</p>
            <p className="text-sm text-muted-foreground">{t("Connect GitHub, Linear, Sentry and more so agents can use them.")}</p>
          </div>
        )}
        {names.map((n) => {
          const s = cfg.mcpServers[n], line = serverLine(s), count = secretKeys(s).length
          return (
            <div key={n} data-name={n} className="auto-row flex flex-col gap-3 rounded-lg border bg-card p-4">
              <div className="flex items-start gap-3">
                <Logo id={logoFor(n, s)} className={cn("size-9", s.disabled && "opacity-50")} />
                <div className="flex min-w-0 flex-1 flex-col">
                  <button className={cn("an conn-open truncate text-left text-sm font-medium hover:underline", s.disabled && "text-muted-foreground")}
                    onClick={() => setDetail(n)}>{prettyName(n, s)}</button>
                  <span className="text-xs text-muted-foreground">{n}{count ? " · " + tn(count, "{n} secret", "{n} secrets") : ""}{s.disabled ? " · " + t("off") : ""}</span>
                </div>
                <Switch className="conn-switch" aria-label={t("Use {name}", { name: n })} checked={!off && !s.disabled} disabled={off}
                  onCheckedChange={(v) => call("set_connector_enabled", { name: n, enabled: v }, v ? t("{name} is on", { name: n }) : t("{name} is off", { name: n }))} />
                <DropdownMenu>
                  <DropdownMenuTrigger render={<Button variant="ghost" size="icon-xs" aria-label={t("Actions for {name}", { name: n })}><MoreHorizontal /></Button>} />
                  <DropdownMenuContent align="end" className="w-40">
                    <DropdownMenuItem disabled={off} onClick={() => edit(n)}><Pencil />{t("Edit")}</DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem variant="destructive" onClick={() => askRemove({ title: t("Remove {name}?", { name: n }), confirm: t("Remove"),
                      description: t("Its settings go, and so do the secrets and sign-in tokens it keeps in the Keychain. This cannot be undone."), run: () => call("remove_connector", { name: n }, t("Connector removed")) })}><Trash2 />{t("Remove")}</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </div>
              <code className="ar truncate rounded-md bg-muted/60 px-2 py-1.5 font-mono text-meta text-muted-foreground" title={line}>{line}</code>
              <ReviewBanner server={s} onReview={() => setDetail(n)} />
              {!off && !!s.type && <ConnectorAuth name={n} server={s} onChange={() => { load(); if (s.auth !== "connected") test(n) }}
                prompt={typeof tests[n] === "object" && (tests[n] as ConnectorTest).error.startsWith("HTTP 401")} />}
              <div className="flex min-w-0 items-center justify-between gap-3">
                <TestResult r={tests[n]} />
                {toolsOf(s, tests[n]).length > 0 && <Button variant="ghost" size="xs" className="conn-tools ml-auto shrink-0" onClick={() => setDetail(n)}>{t("Tools")}</Button>}
                <Button variant="outline" size="xs" className="conn-test shrink-0" disabled={off || tests[n] === "running"} onClick={() => test(n)}>{t("Test")}</Button>
              </div>
            </div>
          )
        })}
      </div>
      <Sheet open={adding} onOpenChange={setAdding}>
        <SheetContent className="w-[500px] sm:max-w-[500px]">
          <SheetHeader className="border-b">
            <SheetTitle>{draft.original ? t("Edit {name}", { name: draft.original }) : t("Add connector")}</SheetTitle>
            <SheetDescription>{draft.original ? t("Change how this server starts.") : t("Check the command or URL and fill in its values. Find a connector to start from a known one.")}</SheetDescription>
          </SheetHeader>
          <div className="flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto px-4 pb-4">
            <div className="flex flex-col gap-3 rounded-lg border p-4">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-sm font-medium"><SquarePen className="size-4 text-muted-foreground" />{t("Server")}</div>
                <div className="flex relative isolate rounded-md border p-0.5" role="group" aria-label={t("Kind of server")}>
                  <SegPill />
                  {([[false, "Command"], [true, "Remote URL"]] as const).map(([remote, label]) => (
                    <button key={label} aria-pressed={draft.remote === remote} onClick={() => setDraft({ ...draft, remote })}
                      className={cn("conn-kind rounded-sm px-2 py-0.5 text-xs text-muted-foreground", draft.remote === remote && "text-foreground")}>{t(label)}</button>
                  ))}
                </div>
              </div>
              <div className="flex flex-col gap-1.5"><Label htmlFor="conn-name">{t("Name")}</Label><Input id="conn-name" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} placeholder="fs" spellCheck={false} /></div>
              {draft.remote && <div id="conn-transport" className="flex self-start relative isolate rounded-md border p-0.5" role="group" aria-label={t("Transport")}>
                <SegPill />
                {([[false, "Streamable HTTP"], [true, "SSE (older servers)"]] as const).map(([sse, label]) => (
                  <button key={label} data-value={sse ? "sse" : "http"} aria-pressed={!!draft.sse === sse} onClick={() => setDraft({ ...draft, sse })}
                    className={cn("rounded-sm px-2 py-0.5 text-xs text-muted-foreground", !!draft.sse === sse && "text-foreground")}>{t(label)}</button>
                ))}
              </div>}
              {draft.remote
                ? <div className="flex flex-col gap-1.5"><Label htmlFor="conn-url">URL</Label><Input id="conn-url" value={draft.url} onChange={(e) => setDraft({ ...draft, url: e.target.value })} placeholder="https://mcp.example.com/mcp" className="font-mono text-xs" spellCheck={false} /></div>
                : <>
                  <div className="flex flex-col gap-1.5"><Label htmlFor="conn-cmd">{t("Command")}</Label><Input id="conn-cmd" value={draft.command} onChange={(e) => setDraft({ ...draft, command: e.target.value })} placeholder="npx" className="font-mono text-xs" spellCheck={false} /></div>
                  <div className="flex flex-col gap-1.5"><Label htmlFor="conn-args">{t("Arguments")}</Label><Input id="conn-args" value={draft.args} onChange={(e) => setDraft({ ...draft, args: e.target.value })} placeholder="-y @modelcontextprotocol/server-filesystem ~/code" className="font-mono text-xs" spellCheck={false} /></div>
                </>}
              <div className="flex flex-col gap-1.5">
                <Label>{draft.remote ? t("Headers") : t("Environment")}</Label>
                {draft.secrets.map((r, i) => (
                  <div key={i} className="secret-row flex items-center gap-2">
                    <Input aria-label={t("Name")} value={r.key} readOnly={r.value === null} onChange={(e) => setRow(i, { key: e.target.value })}
                      placeholder={draft.remote ? "Authorization" : "API_TOKEN"} className="secret-key w-44 font-mono text-xs" spellCheck={false} />
                    {r.value === null
                      ? <div className="secret-saved flex h-8 min-w-0 flex-1 items-center justify-between rounded-lg border px-2.5 text-xs text-muted-foreground">
                          <span>{t("•••• saved")}</span>
                          <Button variant="ghost" size="xs" className="secret-replace" onClick={() => setRow(i, { value: "" })}>{t("Replace")}</Button>
                        </div>
                      : <Input aria-label={r.key ? t("Value of {name}", { name: r.key }) : t("Value of the new entry")} type="password" value={r.value} onChange={(e) => setRow(i, { value: e.target.value })}
                          placeholder={r.key === "Authorization" ? "Bearer <token>" : t("value")} className="secret-value min-w-0 flex-1 font-mono text-xs" autoComplete="off" spellCheck={false} />}
                    <Button variant="ghost" size="icon-xs" aria-label={r.key ? t("Remove {name}", { name: r.key }) : t("Remove entry")} onClick={() => setDraft({ ...draft, secrets: draft.secrets.filter((_, j) => j !== i) })}><X /></Button>
                  </div>
                ))}
                <Button id="secret-add" variant="outline" size="xs" className="self-start" onClick={() => setDraft({ ...draft, secrets: [...draft.secrets, { key: "", value: "" }] })}>
                  <Plus />{draft.remote ? t("Add header") : t("Add variable")}
                </Button>
                <p className="text-xs text-muted-foreground">{t("Values are kept in the macOS Keychain, never in the connectors file.")}</p>
              </div>
            </div>
          </div>
          <SheetFooter className="flex-row justify-end border-t">
            <Button variant="outline" size="sm" onClick={() => setAdding(false)}>{t("Cancel")}</Button>
            <Button id="conn-add" size="sm" onClick={save}>{draft.original ? t("Save") : t("Add connector")}</Button>
          </SheetFooter>
        </SheetContent>
      </Sheet>
      <ConnectorDetail name={detail} server={detail ? cfg.mcpServers[detail] : undefined} test={detail ? tests[detail] : undefined}
        onOpenChange={(o) => { if (!o) setDetail(null) }} onChange={load} onTest={() => detail && test(detail)}
        onEdit={() => { const n = detail; setDetail(null); if (n) edit(n) }} />
      <ConnectorDirectory open={browsing} onOpenChange={setBrowsing} saved={cfg.mcpServers} onPick={pick} />
      <Sheet open={found !== null} onOpenChange={(o) => { if (!o) setFound(null) }}>
        <SheetContent className="w-[500px] sm:max-w-[500px]">
          <SheetHeader className="border-b">
            <SheetTitle>{t("Import from other apps")}</SheetTitle>
            <SheetDescription>{t("MCP servers set up in other apps on this Mac. Their files are only read, never changed.")}</SheetDescription>
          </SheetHeader>
          <div id="import-list" className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-4 pb-4">
            {found?.length === 0 && <p className="py-8 text-center text-sm text-muted-foreground">{t("No MCP servers found in other apps.")}</p>}
            {found?.map((src) => (
              <div key={src.source} className="flex flex-col gap-2">
                <div className="flex items-baseline justify-between gap-3"><span className="text-sm font-medium">{src.label}</span><span className="truncate text-xs text-muted-foreground" title={src.path}>{src.path}</span></div>
                <div className="rounded-lg border">
                  {src.servers.map((s) => {
                    const k = pickKey(src.source, s.name), n = secretKeys(s.server).length
                    return (
                      <label key={k} className="import-row flex cursor-pointer items-center gap-3 border-b px-3 py-2.5 last:border-0 hover:bg-muted/40">
                        <input type="checkbox" className="size-4 accent-brand" checked={picked.has(k)}
                          onChange={(e) => { const next = new Set(picked); if (e.target.checked) next.add(k); else next.delete(k); setPicked(next) }} />
                        <Logo id={logoFor(s.name, s.server)} />
                        <div className="flex min-w-0 flex-1 flex-col">
                          <span className="truncate text-sm">{s.name}</span>
                          <span className="truncate font-mono text-meta text-muted-foreground">{serverLine(s.server)}{n ? " · " + tn(n, "{n} secret", "{n} secrets") : ""}</span>
                        </div>
                      </label>
                    )
                  })}
                </div>
              </div>
            ))}
          </div>
          <SheetFooter className="flex-row justify-end border-t">
            <Button variant="outline" size="sm" onClick={() => setFound(null)}>{t("Cancel")}</Button>
            <Button id="conn-import-go" size="sm" disabled={picked.size === 0} onClick={importPicked}>{picked.size ? t("Import {n}", { n: picked.size }) : t("Import")}</Button>
          </SheetFooter>
        </SheetContent>
      </Sheet>
    </Section>
  )
}

// Settings → Connectors → Issue links: the keys a pasted Linear, Jira or Slack link is read with (practorum/intake.py)
const ISSUE_KEYS: [string, string, string, boolean][] = [   // Keychain account, label, placeholder, secret
  ["linear/api_key", "Linear API key", "lin_api_…", true],
  ["jira/site", "Jira site", "https://your-team.atlassian.net", false],
  ["jira/email", "Jira email", "you@example.com", false],
  ["jira/api_token", "Jira API token", "Atlassian API token", true],
  ["slack/token", "Slack token", "xoxb-… or xoxp-…", true],
]
function IssueLinks() {
  const [keys, setKeys] = useState<Record<string, boolean | string>>({}), [draft, setDraft] = useState<Record<string, string>>({})
  const [askRemove, removeDialog] = useConfirm("ik-remove-confirm")
  useEffect(() => { invoke<Record<string, boolean | string>>("intake_keys").then((k) => setKeys(k || {}), () => {}) }, [])
  async function save(account: string, value: string) {
    try {
      setKeys(await invoke<Record<string, boolean | string>>("set_intake_key", { account, value }))
      setDraft((d) => { const n = { ...d }; delete n[account]; return n })
      toast.success(value.trim() ? t("Saved in the Keychain") : t("Removed"))
    } catch (e) { toast.error(t("Could not save: {error}", { error: errorText(e) })) }
  }
  return (
    <Section title="Issue links" description="Paste a Linear issue, Jira issue or Slack message link in New run, and it is read with these keys. Secrets stay in the macOS Keychain; only the Jira site gets the Jira token.">
      {removeDialog}
      <div id="issue-keys" className="rounded-lg border bg-card">
        {ISSUE_KEYS.map(([acct, label, ph, secret]) => {
          const id = "ik-" + acct.replace("/", "-"), saved = secret ? keys[acct] === true : !!keys[acct]
          return (
            <Row key={acct} label={label} hint={secret ? (saved ? "•••• saved" : "Not set") : undefined} htmlFor={id}>
              <div className="flex items-center gap-2">
                <Input id={id} type={secret ? "password" : "text"} autoComplete="off" spellCheck={false} className="h-8 w-64 font-mono text-xs"
                  value={draft[acct] ?? (secret ? "" : String(keys[acct] || ""))} placeholder={secret && saved ? t("Replace…") : t(ph)}
                  onChange={(e) => setDraft((d) => ({ ...d, [acct]: e.target.value }))} />
                <Button size="sm" variant="outline" className="ik-save" data-account={acct} disabled={draft[acct] === undefined}
                  onClick={() => save(acct, draft[acct] ?? "")}>{t("Save")}</Button>
                {saved && <Button size="icon-sm" variant="ghost" className="ik-remove" aria-label={t("Remove the {name}", { name: t(label) })} onClick={() => askRemove({ title: t("Remove the {name}?", { name: t(label) }), confirm: t("Remove"),
                  description: t("It is deleted from the Keychain. This cannot be undone."), run: () => save(acct, "") })}><X /></Button>}
              </div>
            </Row>
          )
        })}
      </div>
    </Section>
  )
}

// Settings → Model sources: how Claude builds sign in. The app keeps no Claude account sign-in (Anthropic's terms):
// Claude Code's own sign-in, or a model source with the user's API key or cloud
function ClaudeSignin() {
  return (
    <section id="claude-signin" aria-labelledby="claude-signin-title" className="flex flex-col gap-1 rounded-lg border bg-card p-4">
      <h3 id="claude-signin-title" className="text-title font-medium">{t("Claude sign-in")}</h3>
      <p className="text-xs text-muted-foreground">{t("Claude Code signs in with your Claude account through its own sign-in: run `claude` in Terminal once. Practorum never asks for or keeps that sign-in. To use an API key, Amazon Bedrock or Google Vertex instead, add it below as a model source.")}</p>
    </section>
  )
}

function Chats({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  const put = (engine: string, p: Partial<ChatDefaults>) => set({ chat: { ...s.chat, [engine]: { ...s.chat?.[engine], ...p } } })
  const [pickAccess, fullDialog] = useAccessPick("full-access")
  useManaged()
  // the size a plain chat is compacted at before its next turn, per engine; kept by the core for the engine (05-061)
  const [sizes, setSizes] = useState<Record<string, number> | null>(null)
  useEffect(() => { invoke<Record<string, number>>("chat_compact").then((v) => setSizes(v || {}), () => setSizes({})) }, [])
  const putSize = (engine: string, text: string) => {
    const k = Math.round(Number(text))
    const tokens = !text.trim() || k === 0 ? 0 : k >= 10 && k <= 2000 ? k * 1000 : null
    if (tokens === null) { toast.error(t("Give a size from 10 to 2000 thousand tokens, or leave it empty.")); return }
    invoke<Record<string, number>>("set_chat_compact", { engine, tokens }).then(setSizes, (e) => toastError(e, t("Could not save it")))
  }
  return (
    <div className="flex flex-col gap-10">
      {fullDialog}
      <Section title="Defaults for new chats" description="Where a chat starts when you open it. The composer can change them for each message.">
        <div className="rounded-lg border bg-card">
          <ManagedNote k="HighestAccessLevel" className="border-b px-4 py-2" />
          {ENGINES.filter((e) => e.id !== "fake").map((e) => {
            const d = { autonomy: chatDefaults(e.id).autonomy, ...s.chat?.[e.id] }   // the level new chats really start at
            return (
              <Row key={e.id} label={e.name} hint="Model, reasoning, what the agent may do, and the model that writes plans (empty: the chat's model).">
                <div className="grid w-[28rem] min-w-52 grid-cols-2 gap-2" data-engine={e.id}>
                  <ModelSelect id={`chat-${e.id}-model`} engine={e.id} value={d.model || ""} onChange={(v) => put(e.id, { model: v })} />
                  <EffortSelect id={`chat-${e.id}-effort`} engine={e.id} value={d.effort || ""} onChange={(v) => put(e.id, { effort: v })} />
                  <Pick id={`chat-${e.id}-auto`} className="w-full" label={t("What the agent may do")} value={accessLevel(d.autonomy, e.id)} options={tr(accessLevels(e.id).filter(([v]) => !tooHigh(v)).map(([v, name]) => [v, name]))} onChange={(v) => pickAccess(v, e.id, (autonomy) => put(e.id, { autonomy }))} />
                  <ModelSelect id={`chat-${e.id}-spec`} label={t("Model for plans")} engine={e.id} value={d.specModel || ""} onChange={(v) => put(e.id, { specModel: v })} />
                  {sizes && (
                    <label className="col-span-2 flex flex-wrap items-center gap-2 text-xs text-muted-foreground" title={t("Before its next message, a chat that used more context than this is compacted. Empty: only when the CLI does it.")}>{t("Compact at")}
                      <Input id={`chat-${e.id}-compact`} key={sizes[e.id] ?? 0} type="number" min={10} max={2000} step={10} defaultValue={sizes[e.id] ? String(sizes[e.id] / 1000) : ""}
                        placeholder={t("CLI default")} className="h-8 w-36 text-right font-mono text-xs" onBlur={(ev) => putSize(e.id, ev.target.value)} />
                      {t("thousand tokens")}</label>
                  )}
                </div>
              </Row>
            )
          })}
        </div>
      </Section>
      <Section title="Composer">
        <div className="rounded-lg border bg-card">
          <Row label="Plan folder" hint="Where Save as file puts a plan, inside the chat's folder." htmlFor="set-spec-dir">
            <Input id="set-spec-dir" defaultValue={s.specDir || ""} placeholder="docs/specs" spellCheck={false} className="h-8 w-48 font-mono text-xs"
              onBlur={(e) => set({ specDir: e.target.value.trim() || undefined })} />
          </Row>
          <Row label="Ask before stopping a turn or a run" hint="Stop, or its key, then asks again before the agent is stopped." htmlFor="set-confirm-stop">
            <Switch id="set-confirm-stop" checked={s.confirmStop !== false} onCheckedChange={(v) => set({ confirmStop: v })} />
          </Row>
          {!WINDOWS && <Row label="Keep loops and goals running when the app is closed" hint="A small helper checks every minute and sends the turns that are due. Off: they wait until the app opens again." htmlFor="set-background-loops">
            <BackgroundLoopsSwitch home={s.practorumHome || ""} />
          </Row>}
          <Row label="Spend limit of a goal (USD)" hint="A /goal stops once its turns have cost this much. Codex costs are estimated at API prices; a model without a known price stops only at the marker or after 50 turns." htmlFor="set-goal-usd">
            <Input id="set-goal-usd" type="number" min={0.5} max={1000} step={0.5} defaultValue={s.goalUsd ?? ""} placeholder="20" className="h-8 w-28 text-right font-mono text-xs"
              onBlur={(e) => {
                const text = e.target.value.trim(), v = Number(text)
                if (!text) { set({ goalUsd: undefined }); return }
                if (!(v >= 0.5 && v <= 1000)) { toast.error(t("Give a limit from 0.5 to 1000 USD, or leave it empty for 20.")); return }
                set({ goalUsd: v })
              }} />
          </Row>
          <Row label="Write a recap when you come back" hint="After 10 minutes away, when a turn finished meanwhile, the agent writes two sentences and what comes next. Each recap is one model call." htmlFor="set-model-recap">
            <Switch id="set-model-recap" checked={!!s.modelRecap} onCheckedChange={(v) => set({ modelRecap: v })} />
          </Row>
        </div>
      </Section>
    </div>
  )
}

/** Buttons that pick one value (the app's segmented control; never a native select). */
export function Seg({ id, label, value, options, onChange }: { id: string; label: string; value: string; options: [string, string][]; onChange: (v: string) => void }) {
  return (
    <div id={id} className="flex shrink-0 relative isolate rounded-md border p-0.5" role="group" aria-label={t(label)}>
      <SegPill />
      {options.map(([v, name]) => (
        <button key={v} data-value={v} aria-pressed={value === v} onClick={() => onChange(v)}
          className={cn("rounded-sm px-2.5 py-0.5 text-xs text-muted-foreground hover:text-foreground", value === v && "text-foreground")}>{t(name)}</button>
      ))}
    </div>
  )
}

export function Pick({ id, label, value, options, onChange, className = "w-40" }: { id: string; label: string; value: string; options: [string, string][]; onChange: (v: string) => void; className?: string }) {
  return (
    <Select items={options.map(([value, label]) => ({ value, label }))} value={value} onValueChange={(v) => onChange(String(v ?? ""))}>
      <SelectTrigger id={id} aria-label={label} className={className}><SelectValue /></SelectTrigger>
      <SelectContent>{options.map(([v, name]) => <SelectItem key={v} value={v}>{name}</SelectItem>)}</SelectContent>
    </Select>
  )
}

/** Options for Pick (which shows them as given), translated. */
const tr = (options: [string, string][]) => options.map(([v, name]): [string, string] => [v, t(name)])

const SWATCH = "size-6 shrink-0 rounded-full border ring-offset-2 ring-offset-card aria-pressed:ring-2 aria-pressed:ring-foreground"

function Appearance({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  const theme = normalizeTheme(s.theme), dark = isDark(theme), preset = s.preset || "graphite", accent = s.accent || ""
  const card = (on: boolean) => cn("swatch flex flex-col gap-2 rounded-lg border p-2 text-left text-sm hover:border-foreground/20", on && "border-brand ring-1 ring-brand hover:border-brand")
  return (
    <div className="flex flex-col gap-10">
      <Section title="Theme" description="System switches with macOS.">
        <div id="theme-picker" className="grid grid-cols-3 gap-3">
          {THEME_CARDS.map(([th, name]) => (
            <button key={th} aria-pressed={theme === th} onClick={() => set({ theme: th })} className={card(theme === th)}>
              <ThemePreview t={th} /><span className="px-1">{t(name)}</span>
            </button>
          ))}
        </div>
      </Section>
      <Section title="Color preset" description="Each preset has a dark and a light version; the theme above picks which.">
        <div id="preset-picker" className="grid grid-cols-3 gap-3 md:grid-cols-4">
          {PRESETS.map(([id, name]) => (
            <button key={id} data-id={id} aria-pressed={preset === id} onClick={() => set({ preset: id })} className={card(preset === id)}>
              <div data-preset={id} className="flex h-12 gap-1.5 overflow-hidden rounded-md border bg-background p-1.5">
                <div className="w-4 rounded-sm bg-sidebar" />
                <div className="flex flex-1 flex-col gap-1">
                  <div className="h-2 w-2/3 rounded-sm bg-brand" /><div className="h-2 w-full rounded-sm bg-muted" /><div className="h-2 w-4/5 rounded-sm bg-foreground/25" />
                </div>
              </div>
              <span className="px-1">{t(name)}</span>
            </button>
          ))}
        </div>
      </Section>
      <Section title="Look and feel">
        <div className="rounded-lg border bg-card">
          <Row label="Accent" hint="Pick any color. Practorum adjusts it so text stays readable.">
            <div id="accent-picker" className="flex items-center gap-2" role="group" aria-label={t("Accent color")}>
              <button aria-pressed={!accent} onClick={() => set({ accent: "" })}
                className="h-6 rounded-full border px-2 text-xs text-muted-foreground ring-offset-2 ring-offset-card aria-pressed:text-foreground aria-pressed:ring-2 aria-pressed:ring-foreground">{t("Preset")}</button>
              {accentSwatches().map(([id, [d, l]]) => (
                <button key={id} data-accent={id} aria-label={t(`${id[0].toUpperCase()}${id.slice(1)} accent`)} aria-pressed={accent === id}
                  onClick={() => set({ accent: id })} className={SWATCH} style={{ background: dark ? d : l }} />
              ))}
              <label title={t("Custom color")} className={cn(SWATCH, "relative cursor-pointer overflow-hidden", accent.startsWith("#") && "ring-2 ring-foreground")}
                style={{ background: accent.startsWith("#") ? readableAccent(accent, dark) : "conic-gradient(#f43f5e, #f59e0b, #22c55e, #06b6d4, #6366f1, #d946ef, #f43f5e)" }}>
                <input id="accent-custom" type="color" aria-label={t("Custom accent color")} value={accent.startsWith("#") ? accent : "#3ecf8e"}
                  onChange={(e) => set({ accent: e.target.value })} className="absolute inset-0 cursor-pointer opacity-0" />
              </label>
            </div>
          </Row>
          <Row label="Interface font" htmlFor="set-ui-font"><FontPick id="set-ui-font" label={t("Interface font")} value={s.uiFont || "geist"} builtIn={UI_FONTS} onChange={(v) => set({ uiFont: v })} /></Row>
          <Row label="Code font" hint="Code, diffs, commands and tool output." htmlFor="set-code-font">
            <FontPick id="set-code-font" label={t("Code font")} value={s.codeFont || "geist"} builtIn={CODE_FONTS} onChange={(v) => set({ codeFont: v })} />
          </Row>
          <Row label="Text size">
            <Seg id="set-text-size" label="Text size" value={s.textSize || "m"} options={[["s", "Small"], ["m", "Medium"], ["l", "Large"]]} onChange={(v) => set({ textSize: v })} />
          </Row>
          <Row label="Tool rows" hint="Compact fits more steps of a run or chat on screen.">
            <Seg id="set-density" label="Tool rows" value={s.density || "comfortable"} options={[["comfortable", "Comfortable"], ["compact", "Compact"]]} onChange={(v) => set({ density: v })} />
          </Row>
          <Row label="Reduce motion" hint="System follows the macOS setting.">
            <Seg id="set-motion" label="Reduce motion" value={s.reduceMotion || "system"} options={[["system", "System"], ["on", "On"], ["off", "Off"]]} onChange={(v) => set({ reduceMotion: v })} />
          </Row>
          <Row label="Frosted sidebar" hint="Blurs what is behind the window. Stays off in the High contrast preset." htmlFor="set-vibrancy">
            <Switch id="set-vibrancy" checked={!!s.vibrancy} onCheckedChange={(v) => set({ vibrancy: v })} />
          </Row>
        </div>
      </Section>
      <AppearanceExtra s={s} set={set} />
    </div>
  )
}

const NOTIFY_KINDS: [NotifyKind, string, string][] = [
  ["plan", "A plan waits for approval", "Nothing is built until you approve it."],
  ["merge", "A merge waits for your yes", "With “Ask me before a merge” on."],
  ["question", "An agent needs your input", "Questions and permission requests."],
  ["paused", "A run pauses", "On the agent's usage limit."],
  ["done", "A run finishes", ""],
  ["failed", "A run fails", ""],
  ["chat", "A chat reply arrives", "When the chat is not on screen."],
  ["automation", "An automation finishes", "Checked once a minute."],
]
const SOUNDS: [string, string][] = [["Glass", "Glass"], ["Ping", "Ping"], ["Pop", "Pop"], ["Tink", "Tink"], ["Hero", "Hero"], ["Purr", "Purr"], ["Submarine", "Submarine"]]
// the system sounds, the picked file (a path) and Choose file…, which asks for one
const soundOptions = (v?: string): [string, string][] => [...SOUNDS, ...(v?.startsWith("/") ? [[v, v.split("/").pop() || v] as [string, string]] : []), ["file", t("Choose file…")]]
const chooseSound = async (v: string, put: (v: string) => void) => { if (v !== "file") put(v); else { const f = await pickSound(); if (f) put(f) } }

function Notifications({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  return (
    <div className="flex flex-col gap-10">
      <Section title="Notify me when" description="macOS notifications. If none appear, allow them for Practorum in System Settings → Notifications.">
        <div id="notify-kinds" className="rounded-lg border bg-card">
          {NOTIFY_KINDS.map(([k, label, hint]) => (
            <Row key={k} label={label} hint={hint || undefined} htmlFor={`notify-${k}`}>
              <div className="flex shrink-0 items-center gap-3">
                <Pick id={`notify-sound-${k}`} className="w-48" label={t("Sound for: {label}", { label: t(label) })} value={s.notifySounds?.[k] || "default"} options={[["default", t("Default sound")], ["none", t("No sound")], ...soundOptions(s.notifySounds?.[k])]}
                  onChange={(v) => chooseSound(v, (v) => { const n = { ...s.notifySounds }; if (v === "default") delete n[k]; else n[k] = v; set({ notifySounds: n }) })} />
                <Switch id={`notify-${k}`} checked={s.notify?.[k] !== false} onCheckedChange={(v) => set({ notify: { ...s.notify, [k]: v } })} />
              </div>
            </Row>
          ))}
        </div>
      </Section>
      <Section title="When and how">
        <div className="rounded-lg border bg-card">
          <Row label="Only while Practorum is in the background" hint="Nothing pops up while you are working in the app." htmlFor="notify-bg">
            <Switch id="notify-bg" checked={!!s.notifyBackgroundOnly} onCheckedChange={(v) => set({ notifyBackgroundOnly: v })} />
          </Row>
          <Row label="Play a sound" hint="The default sound; a kind above can have its own, or none." htmlFor="notify-sound-on">
            <div className="flex items-center gap-3">
              {s.notifySound && <Pick id="notify-sound" label={t("Sound")} value={s.notifySound} options={soundOptions(s.notifySound)} onChange={(v) => chooseSound(v, (v) => set({ notifySound: v }))} />}
              <Switch id="notify-sound-on" checked={!!s.notifySound} onCheckedChange={(v) => set({ notifySound: v ? "Glass" : "" })} />
            </div>
          </Row>
          <Row label="Volume" hint="Below full, or with a sound file of your own, Practorum plays the sound itself." htmlFor="notify-volume">
            <input id="notify-volume" type="range" min={0} max={100} step={5} value={Math.round((s.notifyVolume ?? 1) * 100)} className="w-40 accent-brand"
              onChange={(e) => { const v = Number(e.target.value) / 100; set({ notifyVolume: v >= 1 ? undefined : v }) }} />
          </Row>
          <Row label="Try it" hint="Sends one notification now, with the sound you picked.">
            <Button id="notify-test" variant="outline" size="sm" onClick={() => notify("test", "practorum", t("Notifications are on."))}>{t("Send a test")}</Button>
          </Row>
        </div>
      </Section>
    </div>
  )
}

const INBOX_ROWS: [InboxKind, string, string][] = [
  ["plan", "Plans waiting for approval", ""],
  ["merge", "Merges waiting for your yes", "Changes of a run that asks before a merge."],
  ["question", "Agent questions", "Questions and permission requests with no answer yet."],
  ["desk", "Skipped in other apps", "What a run or an automation did not do in your apps, since it needs your yes."],
  ["app-task", "Skipped app tasks", "An app task that did not run, for example because Practorum was not open."],
  ["review", "Review comments", "New comments on a pull request with auto-fix on; their fix chat starts when you click Fix."],
  ["automation", "Failing automations", "Marked as failing after failed runs in a row, or paused after more."],
  ["proposal", "Automation proposals", "Changes an agent proposed after an automation's last runs."],
  ["paused", "Paused runs", "Waiting for the agent's usage limit."],
  ["failed", "Failed runs", ""],
  ["done", "Finished runs", ""],
  ["chat", "Finished chat turns", ""],
  ["track_message", "Messages from tracks", "What a track's lead agent tells you on its own."],
]

function InboxSettings({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  return (
    <Section title="Inbox">
      <div id="inbox-kinds" className="rounded-lg border bg-card">
        {INBOX_ROWS.map(([k, label, hint]) => (
          <Row key={k} label={label} hint={hint || undefined} htmlFor={`inbox-kind-${k}`}>
            <Switch id={`inbox-kind-${k}`} checked={s.inboxKinds?.[k] !== false} onCheckedChange={(v) => set({ inboxKinds: { ...s.inboxKinds, [k]: v } })} />
          </Row>
        ))}
      </div>
    </Section>
  )
}

// key: "" asks for a new key (or none), null keeps the saved one
// json: the JSON mode's text (undefined: the form); cloud: a kind's own fields (CLOUD_FIELDS)
type SourceDraft = { original?: string; id: string; name: string; kind: ProviderKind; url: string; models: string; key: string | null; k: KeyFields
                     cloud: Record<string, string>; json?: string; jsonError?: string }
const newSource = (kind: ProviderKind): SourceDraft => ({ id: kind, name: kindInfo(kind)[1].replace(" on this Mac", ""), kind, url: kindInfo(kind)[3], models: "", key: "", k: keyFields(), cloud: {} })
// [field, label, placeholder, required] per kind (src-tauri/src/providers.rs clean)
const CLOUD_FIELDS: Partial<Record<ProviderKind, [string, string, string, boolean][]>> = {
  azure: [["api_version", "API version", "2025-04-01-preview", true]],
  bedrock: [["region", "AWS region", "us-east-1", true], ["profile", "AWS profile (optional)", "default", false]],
  vertex: [["region", "Region", "us-east5", true], ["project", "Google Cloud project", "my-project", true]],
}
const signsInItself = (k: ProviderKind) => k === "bedrock" || k === "vertex"
const toProvider = (d: SourceDraft) => ({ id: d.id.trim(), name: d.name.trim(), kind: d.kind, base_url: signsInItself(d.kind) ? "" : d.url.trim(),
  models: d.models.split(/[\s,]+/).filter(Boolean), ...(signsInItself(d.kind) ? {} : keyProvider(d.k, d.kind === "anthropic")),
  ...Object.fromEntries((CLOUD_FIELDS[d.kind] || []).map(([f]) => [f, (d.cloud[f] || "").trim()]).filter(([, v]) => v)) })
const fromProvider = (p: Provider, d: SourceDraft): SourceDraft => ({ ...d, id: p.id, name: p.name, kind: p.kind, url: p.base_url || "", models: (p.models || []).join("\n"),
  k: keyFields(p), cloud: Object.fromEntries(["api_version", "region", "profile", "project"].map((f) => [f, String((p as Record<string, unknown>)[f] || "")])) })

function SourceTest({ r }: { r?: ProviderTest | "running" }) {
  if (!r) return <span className="prov-test-result text-xs text-muted-foreground" />
  if (r === "running") return <span className="prov-test-result text-xs text-muted-foreground">{t("Testing…")}</span>
  if (r.ok) return <span className="prov-test-result flex items-center gap-1 text-xs text-brand"><Check className="size-3.5" />{r.detail}</span>
  return <span className="prov-test-result truncate text-xs text-destructive" title={r.error}>{r.error}</span>
}

function ModelSources() {
  const list = useProviders()
  const [askRemove, removeDialog] = useConfirm("prov-remove")
  useManaged()
  const off = isManaged("DisableModelSources")   // as with the connectors
  const [draft, setDraft] = useState<SourceDraft | null>(null)
  const [tests, setTests] = useState<Record<string, ProviderTest | "running">>({})
  const [connecting, setConnecting] = useState(false)
  async function save() {
    if (!draft) return
    let d = draft
    if (d.json !== undefined) { const back = await fromJson(); if (!back) return; d = back }
    const provider = toProvider(d)
    try {
      const r = await invoke<{ providers: Provider[] }>("save_provider", { provider, key: d.k.src === "keychain" && !signsInItself(d.kind) ? d.key : "", original: d.original || null })
      setProviders(r.providers); toast.success(draft.original ? t("Model source saved") : t("Model source added")); setDraft(null)
    } catch (e) { toast.error(t("Could not save: {error}", { error: errorText(e) })) }
  }
  async function connect() {
    setConnecting(true)
    try {
      const r = await invoke<{ providers: Provider[]; id: string }>("connect_openrouter")
      setProviders(r.providers); toast.success(t("{name} is connected", { name: "OpenRouter" })); test(r.id)
    } catch (e) { if (String(e) !== "sign-in cancelled") toast.error(t("Could not connect: {error}", { error: errorText(e) })) }
    finally { setConnecting(false) }
  }
  async function remove(id: string) {
    try { setProviders((await invoke<{ providers: Provider[] }>("remove_provider", { id })).providers); toast.success(t("Model source removed")) }
    catch (e) { toast.error(t("Could not remove: {error}", { error: errorText(e) })) }
  }
  async function test(id: string) {
    setTests((x) => ({ ...x, [id]: "running" }))
    let r: ProviderTest
    try { r = await invoke<ProviderTest>("test_provider", { id }) } catch (e) { r = { ok: false, detail: "", error: errorText(e) } }
    setTests((x) => ({ ...x, [id]: r }))
  }
  // the JSON mode's text back to the form, checked by the core first; null (and the reason shown) when it is not valid
  async function fromJson(): Promise<SourceDraft | null> {
    if (!draft || draft.json === undefined) return draft
    let p: Provider
    try { p = JSON.parse(draft.json) } catch { setDraft({ ...draft, jsonError: t("This is not valid JSON.") }); return null }
    try { return fromProvider(await invoke<Provider>("check_provider", { provider: p }), { ...draft, json: undefined, jsonError: undefined }) }
    catch (e) { setDraft({ ...draft, jsonError: String(e) }); return null }
  }
  async function mode(json: boolean) {
    if (!draft || json === (draft.json !== undefined)) return
    if (json) { setDraft({ ...draft, json: JSON.stringify(toProvider(draft), null, 2), jsonError: undefined }); return }
    const back = await fromJson()
    if (back) setDraft(back)
  }
  const setKind = (kind: ProviderKind) => draft && setDraft({ ...draft, kind,
    ...(draft.original ? {} : { id: kind, name: newSource(kind).name }),
    url: !draft.url || KINDS.some((k) => k[3] === draft.url) ? kindInfo(kind)[3] : draft.url })
  const info = draft ? kindInfo(draft.kind) : null
  return (
    <Section title="Model sources"
      description="Connect OpenRouter to use many models with one account. You sign in to your own account and pay OpenRouter. Works with the Codex engine."
      action={<div className="flex shrink-0 items-center gap-2">
        {connecting
          ? <><span className="flex items-center gap-1.5 text-xs text-muted-foreground" role="status"><Loader2 className="size-3.5 animate-spin" />{t("Waiting for the browser…")}</span>
              <Button id="prov-connect-cancel" variant="outline" size="sm" onClick={() => invoke("cancel_openrouter")}>{t("Cancel")}</Button></>
          : <Button id="prov-connect" size="sm" disabled={off} onClick={connect}>{t("Connect OpenRouter")}</Button>}
        <Button id="prov-new" variant="outline" size="sm" disabled={off} onClick={() => setDraft(newSource("openrouter"))}><Plus />{t("Add model source")}</Button>
      </div>}>
      {removeDialog}
      <ManagedNote k="DisableModelSources" />
      <div id="prov-list" className="grid grid-cols-1 gap-3 md:grid-cols-2">
        {list.length === 0 && (
          <div className="col-span-full flex flex-col items-center gap-2 rounded-lg border border-dashed px-6 py-12 text-center">
            <Boxes className="size-6 text-muted-foreground" />
            <p className="text-sm font-medium">{t("No model sources yet")}</p>
            <p className="text-sm text-muted-foreground">{t("Runs and chats use each engine's own models until you add one.")}</p>
          </div>
        )}
        {list.map((p) => (
          <div key={p.id} data-id={p.id} className="prov-row flex flex-col gap-3 rounded-lg border bg-card p-4">
            <div className="flex items-start gap-3">
              <div className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-sm font-medium">{p.name}</span>
                <span className="text-xs text-muted-foreground">{t(kindInfo(p.kind)[1])} · {tn(p.models.length, "{n} model", "{n} models")}{p.key ? " · " + t("key saved") : ""}</span>
              </div>
              <DropdownMenu>
                <DropdownMenuTrigger render={<Button variant="ghost" size="icon-xs" aria-label={t("Actions for {name}", { name: p.name })}><MoreHorizontal /></Button>} />
                <DropdownMenuContent align="end" className="w-40">
                  <DropdownMenuItem disabled={off} onClick={() => setDraft({ original: p.id, id: p.id, name: p.name, kind: p.kind, url: p.base_url, models: p.models.join("\n"), key: p.key ? null : "", k: keyFields(p), cloud: fromProvider(p, newSource(p.kind)).cloud })}><Pencil />{t("Edit")}</DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem variant="destructive" onClick={() => askRemove({ title: t("Remove {name}?", { name: p.name }), confirm: t("Remove"),
                    description: t("Its models leave every model picker, and its key is deleted from the Keychain. This cannot be undone."), run: () => remove(p.id) })}><Trash2 />{t("Remove")}</DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
            <code className="truncate rounded-md bg-muted/60 px-2 py-1.5 font-mono text-meta text-muted-foreground" title={p.base_url}>{p.base_url}</code>
            <div className="flex min-w-0 items-center justify-between gap-3">
              <SourceTest r={tests[p.id]} />
              <Button variant="outline" size="xs" className="prov-test shrink-0" disabled={off || tests[p.id] === "running"} onClick={() => test(p.id)}>{t("Test")}</Button>
            </div>
          </div>
        ))}
      </div>
      <Sheet open={!!draft} onOpenChange={(o) => { if (!o) setDraft(null) }}>
        <SheetContent className="w-[500px] sm:max-w-[500px]">
          <SheetHeader className="border-b">
            <SheetTitle>{draft?.original ? t("Edit {name}", { name: draft.original }) : t("Add model source")}</SheetTitle>
            <SheetDescription>{t("The key is kept in the macOS Keychain and given only to the agent that uses this source.")}</SheetDescription>
          </SheetHeader>
          {draft && info && (
            <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-4 pb-4">
              <div id="prov-mode" className="flex self-end relative isolate rounded-md border p-0.5" role="group" aria-label={t("Edit as")}>
                <SegPill />
                {([[false, "Form"], [true, "JSON"]] as const).map(([json, label]) => (
                  <button key={label} data-value={json ? "json" : "form"} aria-pressed={(draft.json !== undefined) === json} onClick={() => mode(json)}
                    className={cn("rounded-sm px-2 py-0.5 text-xs text-muted-foreground", (draft.json !== undefined) === json && "text-foreground")}>{t(label)}</button>
                ))}
              </div>
              {draft.json !== undefined ? <div className="flex flex-col gap-1.5">
                <Label htmlFor="prov-json">{t("The model source as JSON (its key stays in the form)")}</Label>
                <Textarea id="prov-json" value={draft.json} onChange={(e) => setDraft({ ...draft, json: e.target.value, jsonError: undefined })} rows={14}
                  className="font-mono text-xs" spellCheck={false} aria-invalid={!!draft.jsonError || undefined} aria-describedby={draft.jsonError ? "prov-json-error" : undefined} />
                {draft.jsonError && <p id="prov-json-error" role="alert" className="text-xs text-destructive">{draft.jsonError}</p>}
              </div> : <>
              <div className="grid grid-cols-2 gap-1 relative isolate rounded-md border p-0.5" role="group" aria-label={t("Kind of source")}>
                <SegPill />
                {KINDS.map(([k, label]) => (
                  <button key={k} data-kind={k} aria-pressed={draft.kind === k} onClick={() => setKind(k)}
                    className={cn("prov-kind rounded-sm px-2 py-1 text-xs text-muted-foreground", draft.kind === k && "text-foreground")}>{t(label)}</button>
                ))}
              </div>
              {!draft.original && <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label={t("Start from a known service")}>
                {SOURCE_PRESETS.map(([pid, label, name, kind, url, models = ""]) => (
                  <button key={pid} data-preset={pid} onClick={() => setDraft({ ...draft, id: pid.split("-")[0], name, kind, url, models })}
                    className="prov-preset rounded-full border px-2.5 py-0.5 text-xs text-muted-foreground hover:text-foreground">{label}</button>
                ))}
              </div>}
              <p className="text-xs text-muted-foreground">{info[2] === "codex" ? t("Works with the Codex engine.") : t("Works with the Claude Code engine.")}</p>
              <div className="flex flex-col gap-1.5"><Label htmlFor="prov-name">{t("Name")}</Label><Input id="prov-name" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} /></div>
              <div className="flex flex-col gap-1.5"><Label htmlFor="prov-id">ID</Label><Input id="prov-id" value={draft.id} onChange={(e) => setDraft({ ...draft, id: e.target.value })} className="font-mono text-xs" spellCheck={false} /></div>
              {(CLOUD_FIELDS[draft.kind] || []).map(([f, label, ph]) => (
                <div key={f} className="flex flex-col gap-1.5"><Label htmlFor={"prov-" + f.replace("_", "-")}>{t(label)}</Label>
                  <Input id={"prov-" + f.replace("_", "-")} value={draft.cloud[f] || ""} placeholder={ph} className="font-mono text-xs" spellCheck={false}
                    onChange={(e) => setDraft({ ...draft, cloud: { ...draft.cloud, [f]: e.target.value } })} /></div>
              ))}
              {signsInItself(draft.kind) && <p className="text-xs text-muted-foreground">{draft.kind === "bedrock" ? t("Signs in with your AWS credentials (aws configure or SSO); no key here.") : t("Signs in with gcloud (gcloud auth application-default login); no key here.")}</p>}
              {!signsInItself(draft.kind) && <div className="flex flex-col gap-1.5">
                <Label htmlFor="prov-url">{t("Base URL")}</Label>
                <Input id="prov-url" value={draft.url} onChange={(e) => setDraft({ ...draft, url: e.target.value })} className="font-mono text-xs" spellCheck={false} />
                <p className="text-xs text-muted-foreground">{t("https, or http on this Mac (localhost).")}{draft.kind === "openai" ? " " + t("Usually ends in /v1; it must speak the Responses API.") : ""}</p>
              </div>}
              {!signsInItself(draft.kind) && <ProviderKey f={draft.k} anthropic={draft.kind === "anthropic"} onChange={(k) => setDraft({ ...draft, k })} />}
              {draft.k.src === "keychain" && !signsInItself(draft.kind) && <div className="flex flex-col gap-1.5">
                <Label htmlFor="prov-key">{t("API key")}</Label>
                {draft.key === null
                  ? <div className="flex h-8 items-center justify-between rounded-lg border px-2.5 text-xs text-muted-foreground">
                      <span>{t("•••• saved")}</span>
                      <Button id="prov-key-replace" variant="ghost" size="xs" onClick={() => setDraft({ ...draft, key: "" })}>{t("Replace")}</Button>
                    </div>
                  : <Input id="prov-key" type="password" value={draft.key} onChange={(e) => setDraft({ ...draft, key: e.target.value })}
                      placeholder={info[4] ? t(info[4]) : t("Not needed")} className="font-mono text-xs" autoComplete="off" spellCheck={false} />}
              </div>}
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="prov-models">{t("Models")} <span className="font-normal text-muted-foreground">{t("(one model id per line)")}</span></Label>
                <Textarea id="prov-models" value={draft.models} onChange={(e) => setDraft({ ...draft, models: e.target.value })}
                  placeholder={draft.kind === "ollama" ? "llama3.2" : draft.kind === "openrouter" ? "qwen/qwen3-coder" : "model-id"} className="min-h-20 font-mono text-xs" spellCheck={false} />
                {(() => { const r = draft.original ? tests[draft.original] : undefined, found = r && r !== "running" ? r.models || [] : []
                  return found.length > 0 && <ModelPicker found={found} chosen={draft.models.split(/[\s,]+/).filter(Boolean)} onChange={(ids) => setDraft({ ...draft, models: ids.join("\n") })} /> })()}
              </div>
              </>}
            </div>
          )}
          <SheetFooter className="flex-row justify-end border-t">
            <Button variant="outline" size="sm" onClick={() => setDraft(null)}>{t("Cancel")}</Button>
            <Button id="prov-save" size="sm" onClick={save}>{draft?.original ? t("Save") : t("Add model source")}</Button>
          </SheetFooter>
        </SheetContent>
      </Sheet>
      <ClaudeSignin />
      <FallbackModels />
    </Section>
  )
}

function Advanced({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  const any = Object.keys(useManaged().values)[0]   // then only the engine that came with the app keeps to them
  return (
    <Section title="Advanced">
      <div className="rounded-lg border bg-card">
        <Row label="Engine location" hint="PRACTORUM_HOME. Applies to new runs." htmlFor="set-home">
          <Input id="set-home" key={s.practorumHome || ""} defaultValue={any ? "" : s.practorumHome || ""} disabled={!!any} onBlur={(e) => set({ practorumHome: e.target.value.trim() })}
            placeholder={t("where the Practorum engine lives")} className="h-8 w-72 font-mono text-xs" spellCheck={false} />
        </Row>
        {any && <p data-managed="engine" className="px-4 py-2 text-xs text-muted-foreground">{t("Set by your organization")}</p>}
      </div>
    </Section>
  )
}

export function SettingsView({ tab, setTab, settings, update, addingConnector, setAddingConnector, repo, project, saveDefaults }: {
  tab: string; setTab: (t: string) => void; settings: Settings; update: (p: Partial<Settings>) => void; repo: string
  project?: Project; saveDefaults?: (d: NonNullable<Project["defaults"]>) => void   // the open project: its own run settings show as such
  addingConnector: boolean; setAddingConnector: (a: boolean) => void
}) {
  // a search match: open its tab, then scroll to it once it is drawn (some tabs load first) and mark it a moment
  const pane = useRef<HTMLDivElement>(null), [jump, setJump] = useState<{ text: string } | null>(null)
  useEffect(() => {   // a field the palette picked
    const take = () => { const text = takeSetting(); if (text) setJump({ text }) }
    take(); addEventListener("practorum:show-setting", take); return () => removeEventListener("practorum:show-setting", take)
  }, [])
  useEffect(() => {
    if (!jump) return
    let frames = 0, raf = 0
    const look = () => {
      const hit = pane.current && findSetting(pane.current, jump.text)
      if (!hit) { if (++frames < 60) raf = requestAnimationFrame(look); else setJump(null); return }
      setJump(null)
      hit.el.scrollIntoView({ block: "center" })
      hit.el.dataset.found = ""; setTimeout(() => { delete hit.el.dataset.found }, 1600)
      ;(hit.control || hit.el.querySelector<HTMLElement>("button, input, [role=switch]"))?.focus({ preventScroll: true })
    }
    raf = requestAnimationFrame(look)
    return () => cancelAnimationFrame(raf)
  }, [jump, tab])
  return (
    <div className="flex h-full">
      <nav className="flex w-52 shrink-0 flex-col gap-0.5 overflow-y-auto border-r p-3" aria-label={t("Settings")}>
        <SettingsSearch tabs={SETTINGS_TABS} onPick={(id, text) => { setTab(id); setJump({ text }) }}>
          {SETTINGS_GROUPS.map((g) => (
            <div key={g} data-settings-group={g} role="group" aria-labelledby={"settings-group-" + g} className="flex flex-col gap-px pb-2.5">
              <h2 id={"settings-group-" + g} className="px-2 pb-1 text-xs font-medium text-muted-foreground">{t(g)}</h2>
              {SETTINGS_TABS.filter((x) => x.group === g).map((x) => (
                <button key={x.id} data-tab={x.id} onClick={() => setTab(x.id)} aria-current={tab === x.id || undefined}
                  className={cn("flex h-7 shrink-0 items-center gap-2 rounded-md px-2 text-body text-muted-foreground transition-colors hover:bg-muted hover:text-foreground", tab === x.id && "bg-muted text-foreground")}>
                  <x.icon className="size-4" />{t(x.label)}
                </button>
              ))}
            </div>
          ))}
        </SettingsSearch>
      </nav>
      {/* relative: the hidden file inputs (absolute) scroll with this pane; without it they stretch #main-view and it scrolls too */}
      <div ref={pane} className="relative flex-1 overflow-y-auto [&_[data-found]]:rounded-md [&_[data-found]]:ring-2 [&_[data-found]]:ring-ring">
        <div className="mx-auto max-w-3xl p-8"><PageTitle.Provider value={SETTINGS_TABS.find((y) => y.id === tab)?.label || ""}>
          {(() => { const x = SETTINGS_TABS.find((y) => y.id === tab); return x && <PageHeader id="settings-title" className="mb-8" title={t(x.label)}
            description={<span id="settings-title-desc">{t(x.description, { repo: repo ? base(repo) : t("the project") })}</span>} /> })()}
          {tab === "general" && <SourceContext value={{ project, save: saveDefaults }}><General s={settings} set={update} /></SourceContext>}
          {tab === "appearance" && <Appearance s={settings} set={update} />}
          {tab === "notifications" && <Notifications s={settings} set={update} />}
          {tab === "inbox" && <InboxSettings s={settings} set={update} />}
          {tab === "engines" && <SourceContext value={{ project, save: saveDefaults }}><Engines s={settings} set={update} /></SourceContext>}
          {tab === "chats" && <Chats s={settings} set={update} />}
          {tab === "models" && <ModelSources />}
          {tab === "connectors" && <div className="flex flex-col gap-10"><Connectors adding={addingConnector} setAdding={setAddingConnector} /><IssueLinks /></div>}
          {tab === "skills" && <Skills repo={repo} />}
          {tab === "tracks" && <TrackDefaults />}
          {tab === "plugins" && <PluginsSettings repo={repo} />}
          {tab === "computer" && <ComputerSettings />}
          {tab === "secrets" && <SecretsSettings />}
          {tab === "account" && <AccountSettings />}
          {tab === "diffs" && <DiffSettings s={settings} set={update} />}
          {tab === "diagnostics" && <DiagnosticsSettings home={settings.practorumHome || ""} />}
          {tab === "worktrees" && <Worktrees repo={repo} s={settings} set={update} />}
          {tab === "services" && <Services repo={repo} />}
          {tab === "permissions" && <div className="flex flex-col gap-10"><Permissions repo={repo} /><PermissionsSettings /><HooksSettings repo={repo} /></div>}
          {tab === "advanced" && <Advanced s={settings} set={update} />}
          {tab === "shortcuts" && <ShortcutSettings s={settings} set={update} />}
        </PageTitle.Provider></div>
      </div>
    </div>
  )
}
