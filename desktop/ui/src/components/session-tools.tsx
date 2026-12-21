import { useRef, useState } from "react"
import { Archive, ArchiveRestore, Coins, Copy, FileText, FolderOpen, Gauge, GitFork, Hash, History, Info, ListTree, Monitor, MoreHorizontal, Pencil, Plug, Repeat, Send, Shrink, Trash2, Waypoints } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { EngineSelect, ModelSelect } from "@/components/engine-select"
import { runStats, tokens, usd } from "@/lib/format"
import { accessName } from "@/components/access"
import { t } from "@/lib/i18n"
import { COMPUTER } from "@/lib/platform"
import type { ChatData, LogRecord } from "@/lib/tauri"
import { ContextBreakdown, type ContextRecord } from "@/components/context-breakdown"
import { invoke } from "@/lib/tauri"
import { chatDefaults } from "@/lib/settings"
import { toastError } from "@/lib/errors"

export type Tool = "fork" | "rewind" | "compact" | "context" | "cost" | "handoff"
type Msg = LogRecord & { event: string }

/** Every session tool with what it does, or why it cannot run now (shown on the disabled item). */
export function toolState(data: ChatData | null, busy: boolean): Record<Tool, string | null> {
  const msgs = (data?.messages || []) as Msg[], engine = data?.meta?.engine || ""
  const session = !!data?.meta?.session_id, claude = engine === "claude-code"
  const users = msgs.some((m) => m.event === "user"), usage = msgs.some((m) => m.event === "usage")
  const ctx = [...msgs].reverse().find((m) => m.event === "usage" && typeof m.context_tokens === "number")
  const wait = busy ? t("Wait for the turn to end") : null
  return {
    fork: wait,
    rewind: wait || (users ? null : t("Send a message first")),
    compact: wait || (session ? null : t("Nothing to compact yet")),
    handoff: wait || (session ? null : t("Nothing to hand off yet")),
    context: claude || engine === "codex" ? (ctx ? null : t("No turn has reported it yet")) : t("This engine does not report the context in use"),
    cost: usage ? null : t("No usage recorded yet"),
  }
}

const ITEMS: [Tool, string, typeof GitFork][] = [
  ["fork", "Fork into a new chat", GitFork], ["rewind", "Rewind…", History], ["compact", "Compact", Shrink],
  ["handoff", "Hand off…", Send], ["context", "Context", Gauge], ["cost", "Cost", Coins],
]

/** The thread as Markdown: your messages and the agent's replies, in order. */
export function chatMarkdown(data: ChatData | null): string {
  const out = ["# " + (data?.meta?.title || "Chat")]
  for (const m of data?.messages || []) {
    if (m.event === "user") out.push("**You:**\n\n" + (m.text || ""))
    else if (m.event === "agent_message") out.push("**Agent:**\n\n" + (m.text || ""))
  }
  return out.join("\n\n") + "\n"
}

/** `what`: an already translated label, shown as "{what} copied". */
export function copyText(text: string, what: string) {
  navigator.clipboard.writeText(text).then(() => toast.success(t("{what} copied", { what })), () => toast.error(t("Could not copy")))
}

/** The chat's menu: rename, repeat, computer use, the tools, the copies, details, archive, then delete. */
export function SessionMenu({ id, state, archived, onPick, onArchive, data, onDetails, onRename, onLoop, onComputer, computerOn, mouse, onDelete, onConnectors, onTrack, onTree }: {
  id?: string; state: Record<Tool, string | null>; archived: boolean; onPick: (t: Tool) => void; onArchive: () => void
  data: ChatData | null; onDetails: () => void; onRename: () => void; onLoop: () => void; onComputer: () => void; computerOn: boolean; mouse: boolean; onDelete: () => void
  onConnectors?: () => void
  onTrack?: () => void   // wave 4: make this chat a track's orchestrator
  onTree?: () => void         // wave 8: the chat's fork family
}) {
  const sid = data?.meta?.session_id || "", cwd = data?.meta?.cwd || ""
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button id={id} size="icon-sm" variant="ghost" aria-label={t("Chat actions")}><MoreHorizontal /></Button>} />
      <DropdownMenuContent align="end" className="max-h-[calc(100dvh-6rem)] w-64 overflow-y-auto">
        <DropdownMenuItem data-tool="rename" onClick={onRename}><Pencil />{t("Rename…")}</DropdownMenuItem>
        <DropdownMenuItem data-tool="loop" onClick={onLoop}><Repeat />{t("Repeat a prompt…")}</DropdownMenuItem>
        {onConnectors && <DropdownMenuItem data-tool="connectors" onClick={onConnectors}><Plug />{t("Connectors for this chat…")}</DropdownMenuItem>}
        {onTrack && <DropdownMenuItem data-tool="track" onClick={onTrack}><Waypoints />{t("Turn into a track…")}</DropdownMenuItem>}
        {COMPUTER && <DropdownMenuItem data-tool="computer" onClick={onComputer} className={mouse ? "text-destructive" : undefined}><Monitor />{computerOn ? t("Computer use is on…") : t("Computer use…")}</DropdownMenuItem>}
        <DropdownMenuSeparator />
        {ITEMS.map(([tool, label, Icon]) => (
          <DropdownMenuItem key={tool} data-tool={tool} disabled={!!state[tool]} onClick={() => onPick(tool)} className="items-start">
            <Icon className="mt-0.5" />
            <span className="flex flex-col"><span>{t(label)}</span>{state[tool] && <span className="text-xs">{state[tool]}</span>}</span>
          </DropdownMenuItem>
        ))}
        {onTree && <DropdownMenuItem data-tool="tree" onClick={onTree}><ListTree />{t("Tree of forks…")}</DropdownMenuItem>}
        <DropdownMenuSeparator />
        <DropdownMenuSub>
          <DropdownMenuSubTrigger data-tool="copy"><Copy />{t("Copy")}</DropdownMenuSubTrigger>
          <DropdownMenuSubContent>
            <DropdownMenuItem data-tool="copy-markdown" onClick={() => invoke<string>("redact_text", { text: chatMarkdown(data) }).then((md) => copyText(md, t("Chat")), (e) => toastError(e, t("Could not copy")))}><FileText />{t("Whole chat as Markdown")}</DropdownMenuItem>
            <DropdownMenuItem data-tool="copy-folder" disabled={!cwd} onClick={() => copyText(cwd, t("Folder path"))}><FolderOpen />{t("Folder path")}</DropdownMenuItem>
            <DropdownMenuItem data-tool="copy-session" disabled={!sid} onClick={() => copyText(sid, t("Session ID"))}><Hash />{t("Agent session ID")}</DropdownMenuItem>
          </DropdownMenuSubContent>
        </DropdownMenuSub>
        <DropdownMenuItem data-tool="details" onClick={onDetails}><Info />{t("Details…")}</DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem data-tool="archive" onClick={onArchive}>{archived ? <ArchiveRestore /> : <Archive />}{archived ? t("Unarchive") : t("Archive")}</DropdownMenuItem>
        <DropdownMenuItem data-tool="delete" variant="destructive" onClick={onDelete}><Trash2 />{t("Delete…")}</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** Pick one of your messages; the conversation goes back to just before it. */
export function RewindDialog({ open, onOpenChange, data, onRewind }: {
  open: boolean; onOpenChange: (o: boolean) => void; data: ChatData | null; onRewind: (index: number) => void
}) {
  const [pick, setPick] = useState<number | null>(null)
  const msgs = data?.messages || []
  const mine = msgs.map((m, i) => [m, i] as const).filter(([m]) => m.event === "user").reverse()
  const exact = data?.meta?.engine === "claude-code"
  return (
    <Dialog open={open} onOpenChange={(o) => { setPick(null); onOpenChange(o) }}>
      <DialogContent id="rewind-dialog" className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("Go back to a message")}</DialogTitle>
          <DialogDescription>
            {t("Pick one of your messages. The chat goes back to just before it and the message returns to the box. Files the agent changed stay as they are.")}
            {!exact && " " + t("This engine cannot rewind its own session: the next message starts a new one that gets the earlier messages as text.")}
          </DialogDescription>
        </DialogHeader>
        <div role="radiogroup" aria-label={t("Your messages")} className="flex max-h-72 flex-col gap-1 overflow-y-auto">
          {mine.map(([m, i]) => (
            <button key={i} role="radio" aria-checked={pick === i} data-index={i} onClick={() => setPick(i)}
              className={"rewind-pick truncate rounded-md border px-3 py-2 text-left text-sm hover:bg-muted " + (pick === i ? "border-ring bg-muted" : "")}>{m.text}</button>
          ))}
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
          <Button id="rewind-go" disabled={pick == null} onClick={() => { if (pick != null) onRewind(pick); setPick(null) }}>{t("Rewind")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** A new chat, on any engine, that starts from a summary of this one. */
export function HandoffDialog({ open, onOpenChange, engine, onHandoff }: {
  open: boolean; onOpenChange: (o: boolean) => void; engine: string; onHandoff: (engine: string, model: string) => void
}) {
  const [to, setTo] = useState(engine), [model, setModel] = useState("")
  return (
    <Dialog open={open} onOpenChange={(o) => { if (o) { setTo(engine); setModel("") } onOpenChange(o) }}>
      <DialogContent id="handoff-dialog" className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("Hand off to a new chat")}</DialogTitle>
          <DialogDescription>{t("The agent writes a summary of this chat (goal, decisions, work done, next steps). A new chat starts from it, on the engine you pick.")}</DialogDescription>
        </DialogHeader>
        <div className="grid grid-cols-2 gap-2">
          <EngineSelect id="handoff-engine" value={to} onChange={(v) => { setTo(v); setModel("") }} />
          <ModelSelect id="handoff-model" engine={to} value={model} onChange={setModel} />
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
          <Button id="handoff-go" onClick={() => onHandoff(to, model)}>{t("Hand off")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** /context and /cost: what the chat's own usage records say. */
export function UsageDialog({ kind: shown, onClose, data, onBreakdown }: { kind: "context" | "cost" | null; onClose: () => void; data: ChatData | null; onBreakdown?: () => void }) {
  const was = useRef(shown); if (shown) was.current = shown
  const kind = was.current   // while it closes it keeps what it showed
  const msgs = (data?.messages || []) as Msg[]
  const breakdown = [...msgs].reverse().find((m) => m.event === "context") as unknown as ContextRecord | undefined   // Claude Code's own /context
  const ctx = [...msgs].reverse().find((m) => m.event === "usage" && typeof m.context_tokens === "number")
  const used = Number(ctx?.context_tokens || 0), win = Number(ctx?.context_window || 0)
  const s = runStats(msgs, false), turns = msgs.filter((m) => m.event === "usage").length
  const sum = (k: string) => msgs.reduce((n, m) => n + (m.event === "usage" ? Number(m[k] || 0) : 0), 0)
  const rows: [string, string][] = kind === "context"
    ? [["In use", t("{count} tokens", { count: tokens(used) })], ["Window", win ? t("{count} tokens", { count: tokens(win) }) : t("not reported")], ["Free", win ? t("{count} tokens", { count: tokens(Math.max(0, win - used)) }) : "—"]]
    : [["Agent calls", String(turns)], ["Input", tokens(sum("input_tokens"))], ["Cached input", tokens(sum("cached_tokens"))],
       ["Output", tokens(sum("output_tokens"))], ["Cost", s.costUsd == null ? t("not reported by this engine") : usd(s.costUsd)]]
  return (
    <Dialog open={!!shown} onOpenChange={(o) => { if (!o) onClose() }}>
      <DialogContent id="usage-dialog" className={kind === "context" && (onBreakdown || breakdown) ? "sm:max-w-lg" : "sm:max-w-sm"}>
        <DialogHeader>
          <DialogTitle>{kind === "context" ? t("Context") : t("Cost of this chat")}</DialogTitle>
          <DialogDescription>{kind === "context" ? t("What the agent's last call read and wrote, against the model's window.") : t("Summed from this chat's usage records. Cost is at API prices: the agent CLI's own figure, or an estimate from the tokens for Codex.")}</DialogDescription>
        </DialogHeader>
        {kind === "context" && win > 0 && (
          <div className="h-2 overflow-hidden rounded-full bg-muted" role="img" aria-label={t("{pct}% of the window in use", { pct: Math.round((used / win) * 100) })}>
            <div className="h-full bg-brand" style={{ width: `${Math.min(100, (used / win) * 100)}%` }} />
          </div>
        )}
        <dl className="grid grid-cols-2 gap-y-1.5 text-sm">
          {rows.map(([k, v]) => <div key={k} className="contents"><dt className="text-muted-foreground">{t(k)}</dt><dd className="text-right tabular-nums" data-k={k}>{v}</dd></div>)}
        </dl>
        {kind === "context" && (onBreakdown || breakdown) && <ContextBreakdown rec={breakdown} onRefresh={onBreakdown} />}
      </DialogContent>
    </Dialog>
  )
}

/** What this chat is: its ids, engine, model and folder. With `own` (the chat's current model, effort and autonomy),
 *  each of those is tagged "This chat" where the chat picked its own value, else "Settings" (Settings → Chats). */
export function DetailsDialog({ open, onOpenChange, data, own }: {
  open: boolean; onOpenChange: (o: boolean) => void; data: ChatData | null; own?: { model: string; effort: string; autonomy: string }
}) {
  const m = data?.meta || {}, msgs = data?.messages || [], def = chatDefaults(m.engine || "")
  const or = (v: string | undefined) => v || t("the engine's default")
  const rows: [string, string, ("model" | "effort" | "autonomy")?][] = [["Chat ID", data?.id || ""], ["Agent session", m.session_id || t("none yet")], ["Engine", m.engine || ""],
    ["Model", or(own ? own.model : m.model), "model"], ...(own ? [["Effort", or(own.effort), "effort"], ["Agent may", accessName(own.autonomy, m.engine || ""), "autonomy"]] as [string, string, "effort" | "autonomy"][] : []),
    ["Folder", m.cwd || t("none")], ["Messages", String(msgs.filter((x) => x.event === "user").length)],
    ["Started", String(msgs.find((x) => x.ts)?.ts || t("not yet"))], ["Archived", m.archived ? t("yes") : t("no")]]
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="details-dialog" className="sm:max-w-lg">
        <DialogHeader><DialogTitle>{t("Chat details")}</DialogTitle><DialogDescription>{m.title || t("Chat")}</DialogDescription></DialogHeader>
        <dl className="grid grid-cols-[8rem_1fr] gap-y-1.5 text-sm">
          {rows.map(([k, v, key]) => <div key={k} className="contents"><dt className="text-muted-foreground">{t(k)}</dt><dd className="font-mono text-xs break-all" data-k={k}>{v}
            {own && key && (own[key] || "") !== (def[key] || "")
              ? <span data-from="chat" className="ml-2 rounded-sm border px-1.5 py-px font-sans text-meta text-foreground">{t("This chat")}</span>
              : own && key && <span data-from="settings" className="ml-2 rounded-sm border px-1.5 py-px font-sans text-meta text-muted-foreground">{t("Settings")}</span>}</dd></div>)}
        </dl>
      </DialogContent>
    </Dialog>
  )
}
