import { Eye, LockOpen, PencilLine, ShieldCheck } from "lucide-react"
import { useConfirm } from "@/components/confirm-dialog"
import { SelectItem } from "@/components/ui/select"
import { t } from "@/lib/i18n"
import { tooHigh } from "@/lib/managed"
import { cn } from "@/lib/utils"

type Level = [value: string, name: string, what: string]
// Each engine enforces the levels its own way (chat_argv in practorum/engine/cli_agent.py), so each has its own words.
const CLAUDE: Level[] = [["high", "Full access", "Runs any command without asking"], ["medium", "Safe commands", "Edits files and runs commands it judges safe"],
  ["low", "Edit files", "Asks before most commands"], ["off", "Read only", "Changes nothing"]]
// At Low, Codex asks in the chat before anything its sandbox stops (practorum/engine/codex_app.py). A saved High runs as Medium there (installs from before have it without choosing it), so no sandbox is its own level
const CODEX: Level[] = [["full", "Full access", "Runs any command, with no sandbox and no questions"], ["medium", "Sandbox + review", "Works in its sandbox; Codex reviews what needs more"],
  ["low", "Sandbox + ask", "Works in its sandbox; asks you before anything more"], ["off", "Read only", "Runs commands, but can change nothing"]]
// Grok Build works in Practorum's own sandbox at every level, and cannot ask during a turn (practorum/engine/grok.py)
const GROK: Level[] = [["high", "Sandbox, no review", "Runs any command, in the sandbox"], ["medium", "Sandbox + review", "Works in the sandbox; Grok reviews its commands"],
  ["low", "Edit files", "Edits files, but runs no commands"], ["off", "Read only", "Changes nothing"]]
/** What an agent may do in a chat, for this engine. */
export const accessLevels = (engine: string) => (engine === "codex" ? CODEX : engine === "grok" ? GROK : CLAUDE)
/** The level a saved value means for this engine, at most the highest one of the user's company. */
export const accessLevel = (v: string, engine: string) => {
  const own = engine === "codex" && v === "high" ? "medium" : v
  return tooHigh(own) ? accessLevels(engine).find(([x]) => !tooHigh(x))?.[0] ?? "off" : own
}
const find = (v: string, engine: string) => accessLevels(engine).find(([x]) => x === accessLevel(v, engine))
export const accessName = (v: string, engine: string) => t(find(v, engine)?.[1] || v)
const ICON: Record<string, typeof Eye> = { full: LockOpen, high: LockOpen, medium: ShieldCheck, low: PencilLine, off: Eye }

/** Taking a picked level: Codex without its sandbox asks first. `pick(v, engine, take)`; render `dialog` once. */
export function useAccessPick(id: string) {
  const [ask, dialog] = useConfirm(id)
  const pick = (v: string, engine: string, take: (v: string) => void) => engine !== "codex" || v !== "full" ? take(v)
    : ask({ title: t("Turn off the sandbox for Codex?"), confirm: t("Give Codex full access"), run: () => take(v),
        description: t("Codex will run any command on this Mac, and use your connectors, without asking you. It can change or delete files outside the project folder, and use the network. Text it reads in a web page or a file could trick it. Turn this on only for work you trust.") })
  return [pick, dialog] as const
}

/** The level as icon and name; only full access is red. */
export function AccessLabel({ level, engine }: { level: string; engine: string }) {
  const Icon = ICON[accessLevel(level, engine)] || Eye
  return <span className="flex items-center gap-1.5" title={t(find(level, engine)?.[2] || "")}><Icon aria-hidden className={cn("size-3.5", Icon === LockOpen ? "text-destructive" : "text-current")} />{accessName(level, engine)}</span>
}

/** One level in a select list: its name, and under it what the agent may then do. */
export function AccessItem({ level, engine }: { level: string; engine: string }) {
  const Icon = ICON[level] || Eye, [, name, what] = accessLevels(engine).find(([x]) => x === level) ?? [level, level, ""], locked = tooHigh(level)
  return (
    <SelectItem value={level} disabled={locked}>
      <Icon aria-hidden className={cn("mt-0.5 size-4", Icon === LockOpen ? "text-destructive" : "text-muted-foreground")} />
      <span className="flex flex-col"><span>{t(name)}</span><span className="text-xs text-muted-foreground">{locked ? t("Set by your organization") : t(what)}</span></span>
    </SelectItem>
  )
}
