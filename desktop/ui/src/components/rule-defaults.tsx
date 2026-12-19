import { useEffect, useState } from "react"
import { Switch } from "@/components/ui/switch"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { toastError } from "@/lib/errors"

// permission_defaults (src-tauri/src/rule_defaults.rs)
type Lists = Record<string, { on: boolean; patterns: string[] }>
const TEXT: Record<string, [string, string]> = {
  default_ask: ["Ask before dangerous commands", "Builds, and chats below High, ask you before these. A rule of yours for the same pattern wins; an allow rule for a narrower command does not lift the ask."],
  risk_based: ["Risk-based approvals in chats", "Below High, a call that surely only reads (a read tool, or ls, cat, head and the like on files in the folder; never git, which runs what the repo's config names) runs without asking; a delete, or a shell line that cannot be read for sure, always asks, even when a saved rule would allow it. Never in a folder you have not trusted."],
  deny_secret_reads: ["Keep secret files from the agent", "The agent's file tools cannot open these in builds and in chats below High. A shell command can, except ~/.ssh and ~/.gnupg, which sandboxed builds cannot read at all (not Codex builds: its own sandbox reads everywhere)."],
}

/** The built-in rule lists, greyed, each with a switch. */
export function RuleDefaults() {
  const [lists, setLists] = useState<Lists>({})
  useEffect(() => { invoke<Lists>("permission_defaults").then((l) => setLists(l || {}), () => {}) }, [])
  async function set(key: string, on: boolean) {
    try { setLists(await invoke<Lists>("set_permission_default", { key, on })) } catch (e) { toastError(e, t("Could not save it")) }
  }
  return (
    <div id="perm-defaults" className="flex flex-col gap-4 rounded-lg border bg-card p-4">
      {Object.entries(lists).map(([key, l]) => (
        <div key={key} data-default={key} className="flex flex-col gap-2">
          <div className="flex items-start gap-3">
            <div className="flex-1">
              <p id={`perm-default-${key}`} className="text-sm font-medium">{t(TEXT[key]?.[0] || key)}</p>
              <p className="text-xs text-muted-foreground">{t(TEXT[key]?.[1] || "")}</p>
            </div>
            <Switch checked={l.on} onCheckedChange={(on) => set(key, on)} aria-labelledby={`perm-default-${key}`} />
          </div>
          {l.patterns.length > 0 && <ul className={"flex flex-wrap gap-1.5" + (l.on ? "" : " opacity-50")} aria-label={t("Built-in patterns")}>
            {l.patterns.map((p) => <li key={p} className="rounded bg-muted px-1.5 py-0.5 font-mono text-xs text-muted-foreground">{p}</li>)}
          </ul>}
        </div>
      ))}
    </div>
  )
}
