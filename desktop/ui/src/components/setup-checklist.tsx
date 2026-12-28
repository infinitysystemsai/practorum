import { useCallback, useEffect, useState } from "react"
import { ChevronRight, CircleCheck, CircleDashed, ListChecks, RefreshCw, X } from "lucide-react"
import { openHelp } from "@/components/help-menu"
import { Logo } from "@/components/logos"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { t, tn } from "@/lib/i18n"
import { invoke, openUrl } from "@/lib/tauri"
import { PRESETS, ROLES, pickConnectorLater, setupPicks } from "@/lib/connectors"
import { INSTALL_IN_WSL, INSTALL_URL, SIGN_IN } from "@/lib/engines"
import { WINDOWS } from "@/lib/platform"

type Cli = { installed: boolean; signedIn: boolean; version?: string; min?: string; old?: boolean }   // old: below the version the engine needs
const AGENTS = ["claude", "codex", "grok"]
type Status = { gh: Cli; claude: Cli; codex: Cli; grok: Cli; glab?: Cli & { needed?: boolean } }
type Item = { id: string; label: string; done: boolean; hint: string; fix?: [string, () => void]; optional?: boolean }
const notifier = () => (window as unknown as { __TAURI__?: { notification?: { isPermissionGranted: () => Promise<boolean>; requestPermission: () => Promise<string> } } }).__TAURI__?.notification

export async function copyCommand(command: string) {
  // Windows: the agent CLIs and gh are inside WSL, and a terminal opens outside it
  const cmd = WINDOWS ? `wsl bash -ilc "${command}"` : command
  try { await navigator.clipboard.writeText(cmd); toast.success(t("Copied {cmd}: run it in Terminal, then check again", { cmd })) }
  catch { toast(t("Run {cmd} in Terminal, then check again", { cmd })) }
}

// the CLI checks run five commands: every card (sidebar, Inbox, Help → Set up this Mac) shares the last answer until a recheck
let lastStatus: Status | null = null

const ROLE_LABEL: Record<string, string> = { web: "Web", backend: "Backend", mobile: "Mobile", data: "Data", infra: "Infra" }

/** What this Mac still needs: GitHub, the agent CLIs, a first project, notifications, a connector; each with a fix. */
export function SetupChecklist({ projects, onAddProject, onDismiss, onConnect, place = "dialog", onOpen, role, onRole }: {
  projects: number; onAddProject: () => void; onDismiss: () => void
  role?: string; onRole: (role: string) => void   // what the user works on: orders the connector picks and the lessons
  place?: "rail" | "inbox" | "dialog"   // rail: one line with the next step, which opens the list (onOpen); gone once all is done
  onOpen?: () => void
  onConnect: () => void   // opens Settings → Connectors, where a picked preset fills the add form
}) {
  const [st, setSt] = useState<Status | null>(lastStatus), [notes, setNotes] = useState<boolean | null>(null)
  const [conns, setConns] = useState(0), [picking, setPicking] = useState(false)
  const load = useCallback((fresh = true) => {
    if (fresh || !lastStatus) invoke<Status | null>("setup_status").then((s) => setSt(lastStatus = s), () => setSt(lastStatus = null))
    invoke<{ mcpServers?: Record<string, unknown> } | null>("read_connectors").then((c) => setConns(Object.keys(c?.mcpServers || {}).length), () => setConns(0))
    const n = notifier(); if (n) n.isPermissionGranted().then(setNotes, () => setNotes(false)); else setNotes(false)
  }, [])
  useEffect(() => load(false), [load])
  useEffect(() => {
    const on = (e: Event) => { const a = (e as CustomEvent).detail; if (a === "connector-saved" || a === "cli-updated") load() }
    addEventListener("practorum:did", on); return () => removeEventListener("practorum:did", on)
  }, [load])
  if (!st) return null
  const cli = (id: "claude" | "codex" | "grok", name: string, engine: string): Item => ({
    id, label: t("Set up {name}", { name }), done: st[id].installed && st[id].signedIn && !st[id].old,
    hint: !st[id].installed ? t("Not installed") : st[id].old ? t("Update needed: {version} is older than {min}", { version: st[id].version || "?", min: st[id].min || "" })
      : st[id].signedIn ? t("Signed in") : t("Not signed in"),
    fix: !st[id].installed ? WINDOWS ? [t("Copy install command"), () => copyCommand(INSTALL_IN_WSL[engine])] : [t("Install"), () => openUrl(INSTALL_URL[engine])] : st[id].old ? [t("Update"), () => openHelp("diagnostics")]
      : !st[id].signedIn ? [t("Copy sign-in command"), () => copyCommand(SIGN_IN[engine])] : undefined })
  const items: Item[] = [
    { id: "gh", label: t("Sign in to GitHub"), done: st.gh.installed && st.gh.signedIn, hint: !st.gh.installed ? t("gh is not installed") : st.gh.signedIn ? t("Signed in") : t("Not signed in"),
      fix: !st.gh.installed ? [t("Install"), () => openUrl("https://cli.github.com")] : !st.gh.signedIn ? [t("Copy sign-in command"), () => copyCommand("gh auth login")] : undefined },
    ...(st.glab?.needed ? [{ id: "glab", label: t("Sign in to GitLab"), done: st.glab.installed && st.glab.signedIn,
      hint: !st.glab.installed ? t("glab is not installed") : st.glab.signedIn ? t("Signed in") : t("Not signed in"),
      fix: !st.glab.installed ? [t("Install"), () => openUrl("https://gitlab.com/gitlab-org/cli")] as [string, () => void]
        : !st.glab.signedIn ? [t("Copy sign-in command"), () => copyCommand("glab auth login")] as [string, () => void] : undefined }] : []),
    cli("claude", "Claude Code", "claude-code"),
    cli("codex", "Codex", "codex"),
    ...(st.grok ? [cli("grok", "Grok Build", "grok")] : []),
    { id: "project", label: t("Add a project"), done: projects > 0, hint: projects ? t("{n} projects", { n: projects }) : t("A folder on this Mac for agents to work in"),
      fix: projects ? undefined : [t("Add project"), onAddProject] },
    { id: "notify", label: t("Allow notifications"), done: !!notes, hint: notes ? t("Allowed") : t("Tells you when a plan or a question waits"),
      fix: notes ? undefined : [t("Allow"), async () => { const n = notifier(); if (n) setNotes((await n.requestPermission()) === "granted") }] },
    { id: "connectors", label: t("Add a connector"), done: conns > 0, hint: conns ? t("{n} connected", { n: conns }) : t("Lets agents read your issues, errors or designs"),
      fix: conns ? undefined : [t("Pick one"), () => setPicking((p) => !p)] },
  ]
  // one agent CLI is enough: with one ready, the others are optional and not counted
  const agent = items.some((i) => AGENTS.includes(i.id) && i.done)
  for (const i of items) if (agent && !i.done && AGENTS.includes(i.id)) { i.optional = true; i.hint = t("Optional: one agent CLI is enough") + " · " + i.hint }
  if (!agent) for (const i of items) if (AGENTS.includes(i.id) && i.id !== "claude") i.hint = t("Or use this one: one agent CLI is enough") + " · " + i.hint
  const counted = items.filter((i) => !i.optional && (i.id === "claude" || !AGENTS.includes(i.id))).map((i) => i.id === "claude" ? { ...i, done: agent } : i)   // the agent CLIs count as one
  const picks = setupPicks(role).map((id) => PRESETS.find((p) => p.id === id)!).filter(Boolean)
  const left = counted.filter((i) => !i.done).length
  if (!left && place !== "dialog") return null
  if (place === "rail") return (
    <button id="setup-next" type="button" onClick={onOpen}
      className="mx-2 mb-2 flex shrink-0 items-center gap-2.5 rounded-md px-2 py-1.5 text-left outline-none hover:bg-sidebar-accent focus-visible:ring-2 focus-visible:ring-ring">
      <ListChecks aria-hidden className="size-4 shrink-0 text-brand" />
      <span className="flex min-w-0 flex-1 flex-col"><span className="truncate text-sm font-medium">{counted.find((i) => !i.done)!.label}</span>
        <span className="text-xs text-muted-foreground">{tn(left, "Setup: {n} step left", "Setup: {n} steps left")}</span></span>
      <ChevronRight aria-hidden className="size-4 shrink-0 text-muted-foreground" />
    </button>
  )
  return (
    <section id="setup-checklist" aria-labelledby="setup-title" className="w-full rounded-lg border bg-card p-4">
      <div className="flex items-center gap-2">
        <h2 id="setup-title" className="text-sm font-medium">{left ? t("Get this Mac ready") : t("This Mac is ready")}</h2>
        <span id="setup-count" className="text-xs whitespace-nowrap text-muted-foreground">{left ? tn(left, "{n} step left", "{n} steps left") : ""}</span>
        <Button id="setup-recheck" size="icon-xs" variant="ghost" className="ml-auto" aria-label={t("Check again")} title={t("Check again")} onClick={() => load()}><RefreshCw /></Button>
        <Button id="setup-dismiss" size="icon-xs" variant="ghost" aria-label={t("Hide the checklist")} title={t("Hide it; Help opens it again")} onClick={onDismiss}><X /></Button>
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-1" role="group" aria-labelledby="setup-role">
        <span id="setup-role" className="mr-1 text-xs text-muted-foreground">{t("Suggest connectors and lessons for")}</span>
        {ROLES.map((r) => (
          <Button key={r} size="xs" variant={role === r ? "secondary" : "ghost"} className="role-tile" data-role={r} aria-pressed={role === r}
            onClick={() => onRole(role === r ? "" : r)}>{t(ROLE_LABEL[r])}</Button>
        ))}
      </div>
      <ul className="mt-3 flex flex-col gap-1">
        {items.map((i) => (
          <li key={i.id} data-item={i.id} data-done={i.done || undefined} className="setup-item flex flex-wrap items-center gap-x-2.5 gap-y-1 rounded-md px-1 py-1">
            {i.done ? <CircleCheck className="size-4 shrink-0 text-brand" aria-label={t("done")} /> : <CircleDashed className="size-4 shrink-0 text-muted-foreground" aria-label={i.optional ? t("optional") : t("to do")} />}
            <div className="flex min-w-28 flex-1 flex-col"><span className="text-sm">{i.label}</span><span className="text-xs text-muted-foreground">{i.hint}</span></div>
            {i.fix && <Button size="xs" variant="outline" className="setup-fix ml-auto" aria-expanded={i.id === "connectors" ? picking : undefined} onClick={i.fix[1]}>{i.fix[0]}</Button>}
          </li>
        ))}
      </ul>
      <p id="setup-copilot" className="mt-3 text-xs text-muted-foreground">{t("GitHub Copilot plans are not supported: neither Claude Code nor Codex can use one.")}</p>
      {picking && !conns && <div className="mt-2 flex flex-wrap gap-1.5" aria-label={t("Connectors to start with")} role="group">
        {picks.map((p) => (
          <Button key={p.id} size="xs" variant="outline" className="setup-pick" data-id={p.id} onClick={() => { setPicking(false); pickConnectorLater(p.id); onConnect() }}>
            <Logo id={p.logo} className="size-3.5" />{p.name}
          </Button>
        ))}
      </div>}
    </section>
  )
}
