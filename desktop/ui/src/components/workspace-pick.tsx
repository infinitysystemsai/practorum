import { useEffect, useState } from "react"
import { Bot, GitBranch } from "lucide-react"
import { toast } from "sonner"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { t } from "@/lib/i18n"
import { useDiskCheck } from "@/components/disk-warning"
import { invoke } from "@/lib/tauri"
import { BranchSwitch } from "@/components/branch-switch"
import { errorText } from "@/lib/errors"

const WHERE = [["place", "Work in place"], ["branch", "Work on a new branch"], ["worktree", "Work in an own worktree"]]

/** Before a chat's first message: where it works (its folder as it is, a new branch there, or its own worktree, set up
 *  with one of the repo's worktree profiles when it has more than one). */
export function WorkspacePick({ id, cwd, home, branch, started, onChanged, engine, agent, recheck, initial = "place", onPicked }: {
  id: string; cwd: string; home: string; branch?: string; worktree?: string; started: boolean; onChanged: () => void
  engine: string; agent?: string; recheck?: string   // changes when the folder's trust may have: the profiles are read again
  initial?: string; onPicked?: () => void   // the default it shows (applied at the first send unless the user picks), and that they picked
}) {
  const [picked, setPicked] = useState<string | null>(null)
  const [busy, setBusy] = useState(false), [profiles, setProfiles] = useState<string[]>([]), [branches, setBranches] = useState<string[]>([])
  const disk = useDiskCheck()
  const [agents, setAgents] = useState<{ name: string; source: string }[]>([])
  useEffect(() => {   // a claude chat may run as one of the agent profiles (a project's own only in a trusted folder)
    if (started || engine !== "claude-code") { setAgents([]); return }
    let live = true
    invoke<{ name: string; source: string }[]>("list_agents", { id }).then((a) => { if (live) setAgents(a || []) }, () => { if (live) setAgents([]) })
    return () => { live = false }
  }, [id, engine, started, recheck])
  useEffect(() => {   // Settings → Worktrees: "worktree:<name>" picks one; plain "worktree" is the default
    if (started || branch || !cwd) return
    invoke<{ profiles: { name: string }[] }>("read_worktree_profiles", { repo: cwd })
      .then((p) => setProfiles((p?.profiles || []).map((x) => x.name)), () => setProfiles([]))
    // local branches for an own worktree on one of them; the one checked out here cannot be checked out twice
    invoke<{ current: string; branches: string[] }>("chat_branches", { id })
      .then((b) => setBranches((b?.branches || []).filter((x) => x !== b.current)), () => setBranches([]))
  }, [cwd, started, branch, id])
  if (started) return <BranchSwitch id={id} cwd={cwd} onChanged={onChanged} />
  const agentItems = [["", t("No agent profile")], ...agents.map((a) => [a.name, a.source === "project" ? t("{name} · this project", { name: a.name }) : a.name])]
  const agentPick = agents.length > 0 && (
    <Select items={agentItems.map(([value, label]) => ({ value, label }))} value={agent || ""} disabled={busy}
      onValueChange={(v) => invoke("set_chat_agent", { id, agent: String(v ?? "") }).then(onChanged, (e) => toast.error(t("Could not set the agent profile: {error}", { error: errorText(e) })))}>
      <SelectTrigger id="chat-agent" size="sm" aria-label={t("Agent profile for this chat")} className="h-7 border-transparent bg-transparent text-xs text-muted-foreground dark:bg-transparent">
        <Bot className="size-3.5" /><SelectValue />
      </SelectTrigger>
      <SelectContent>{agentItems.map(([v, l]) => <SelectItem key={v || "none"} value={v}>{l}</SelectItem>)}</SelectContent>
    </Select>
  )
  if (branch) return agentPick ? <div className="mb-2 flex items-center">{agentPick}</div> : null   // the session card shows the branch
  const where = [...(profiles.length > 1
    ? [...WHERE.slice(0, 2).map(([v, l]) => [v, t(l)]), ...profiles.map((n) => ["worktree:" + n, t("Work in an own worktree · {name}", { name: n })])] : WHERE.map(([v, l]) => [v, t(l)])),
    ...branches.slice(0, 20).map((b) => ["existing:" + b, t("Work in an own worktree on {branch}", { branch: b })])]
  async function pick(value: string) {
    onPicked?.(); setPicked(value)
    if (value === "place") return
    const [mode, profile] = value.startsWith("worktree:") ? ["worktree", value.slice(9)] : [value, undefined]
    if (mode === "worktree" && !(await disk.check(cwd))) return
    setBusy(true)
    try {
      const r = await invoke<{ cwd: string; branch: string }>("chat_workspace", { id, mode, profile, homeOverride: home })
      toast.success(mode === "worktree" || mode.startsWith("existing:") ? t("Own worktree ready on {branch}", { branch: String(r?.branch) }) : t("Now on branch {branch}", { branch: String(r?.branch) }))
    } catch (e) { toast.error(t("Could not set up: {error}", { error: errorText(e) })) }
    onChanged()   // a worktree whose setup failed is still the chat's folder
    setBusy(false)
  }
  return (
    <div className="mb-2 flex items-center">
      <Select items={where.map(([value, label]) => ({ value, label }))} value={picked ?? (where.some(([v]) => v === initial) ? initial : "place")} onValueChange={(v) => pick(String(v))} disabled={busy}>
        <SelectTrigger id="chat-workspace" size="sm" aria-label={t("Where this chat works")} className="h-7 border-transparent bg-transparent text-xs text-muted-foreground dark:bg-transparent">
          <GitBranch className="size-3.5" /><SelectValue />
        </SelectTrigger>
        <SelectContent>{where.map(([v, l]) => <SelectItem key={v} value={v}>{l}</SelectItem>)}</SelectContent>
      </Select>
      {disk.dialog}
      {agentPick}
    </div>
  )
}
