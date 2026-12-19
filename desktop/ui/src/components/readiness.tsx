import { CircleCheck, CircleX } from "lucide-react"
import type { ReadyCheck } from "@/lib/tauri"
import { cn } from "@/lib/utils"

/** The readiness checks (practorum/readiness.py): one row each, with what was found. */
export function ReadyList({ checks, id }: { checks: ReadyCheck[]; id?: string }) {
  return (
    <ul id={id} className="flex flex-col divide-y rounded-md border bg-background/60 text-sm">
      {checks.map((c, i) => (
        <li key={i} className="ready-check flex items-start gap-2.5 px-3 py-2" data-ok={c.ok}>
          {c.ok ? <CircleCheck className="mt-0.5 size-4 shrink-0 text-brand" /> : <CircleX className="mt-0.5 size-4 shrink-0 text-destructive" />}
          <div className="flex min-w-0 flex-col">
            <span className="break-words font-mono text-xs">{c.name}</span>
            <span className={cn("text-xs break-words", c.ok ? "text-muted-foreground" : "text-destructive")}>{c.detail}</span>
          </div>
        </li>
      ))}
    </ul>
  )
}
