import { Check, CircleDashed, Loader2, X } from "lucide-react"
import { cn } from "@/lib/utils"
import { t } from "@/lib/i18n"

// one color per state, used by dots, badges and check chips
const TONE: Record<string, string> = {
  awaiting: "text-warning bg-warning/10 border-warning/30",
  merge_waiting: "text-warning bg-warning/10 border-warning/30",
  acknowledge: "text-warning bg-warning/10 border-warning/30",
  paused: "text-warning bg-warning/10 border-warning/30",
  running: "text-info bg-info/10 border-info/30",
  building: "text-info bg-info/10 border-info/30",
  validating: "text-warning bg-warning/10 border-warning/30",
  done: "text-brand bg-brand/10 border-brand/30",
  failed: "text-destructive bg-destructive/10 border-destructive/30",
  pending: "text-muted-foreground bg-muted border-border",
  skipped: "text-muted-foreground bg-muted border-border",
}
const DOT: Record<string, string> = { awaiting: "bg-warning", merge_waiting: "bg-warning", acknowledge: "bg-warning", paused: "bg-warning", running: "bg-info", building: "bg-info", validating: "bg-warning", done: "bg-brand", failed: "bg-destructive" }
const LABEL: Record<string, string> = { awaiting: "needs approval", merge_waiting: "merge waits for you", acknowledge: "notes to acknowledge", validating: "checking", validated: "passed" }
const LIVE = new Set(["running", "building", "validating"])

// a shape per group, so a state does not rest on its colour alone: a ring waits for you, a square is paused, a diamond
// failed, a disc works or is done
const SHAPE: Record<string, string> = { awaiting: "ring", merge_waiting: "ring", acknowledge: "ring", paused: "square", failed: "diamond" }
const SHAPE_CLASS: Record<string, string> = { ring: "rounded-full border-2 border-warning bg-transparent", square: "rounded-[1px]", diamond: "rotate-45 scale-90 rounded-[1px]" }

/** A state in words, as a dot's label says it. */
export const statusText = (status: string) => t(LABEL[status] || status)

export function StatusDot({ status, className }: { status: string; className?: string }) {
  const shape = SHAPE[status] || "disc"
  return (
    <span data-status={status} data-shape={shape} role="img" aria-label={t(LABEL[status] || status)} className={cn("relative inline-flex size-2 shrink-0", className)}>
      {(status === "running" || status === "building") && <span className="absolute inset-0 animate-ping rounded-full bg-info opacity-60" />}
      <span className={cn("dot relative size-2", DOT[status] || "bg-muted-foreground", SHAPE_CLASS[shape] || "rounded-full")} />
    </span>
  )
}

export function StatusBadge({ status, id }: { status: string; id?: string }) {
  return (
    <span className={cn("inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border px-2.5 text-xs font-medium", TONE[status] || TONE.pending)}>
      {LIVE.has(status) ? <Loader2 className="spin-now size-3 animate-spin" /> : <span className="size-1.5 rounded-full bg-current" />}
      <span id={id} className="inline-block first-letter:uppercase">{t(LABEL[status] || status)}</span>
    </span>
  )
}

export function CheckChip({ id, status }: { id: string; status?: string }) {
  const Icon = status === "pass" ? Check : status === "fail" ? X : CircleDashed
  return (
    <span className={cn("inline-flex h-6 items-center gap-1 rounded-md border px-1.5 font-mono text-meta",
      status === "pass" ? TONE.done : status === "fail" ? TONE.failed : TONE.pending)}>
      <Icon className="size-3" />{id}
    </span>
  )
}
