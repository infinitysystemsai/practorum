import { Check, Circle } from "lucide-react"
import { t } from "@/lib/i18n"

// shortcut: word heuristics in English only; a brief in another language shows parts missing (it never blocks Start)
const PARTS: [part: string, label: string, hint: string, test: RegExp][] = [
  ["outcome", "Outcome", "Say what should be true when it is done.",
    /\b(add|make|fix|build|create|change|remove|delete|update|implement|write|move|rename|refactor|support|show|let|allow|should|so that)\b/i],
  ["context", "Context", "Name the files, folders or parts of the repository it touches.",
    /[\w.-]+\/[\w./-]+|\b[\w-]+\.[a-z]{1,5}\b|`[^`]+`|\b(repo|repository|module|package|component|endpoint|page|screen|function|class|file|folder|table|api)\b/i],
  ["constraints", "Constraints", "Say what must not change or what to use (must, only, don't).",
    /\b(must|mustn't|don't|do not|never|only|without|avoid|keep|no new)\b/i],
  ["verify", "Verify", "Say how to check it: a test command, or what to try and see.",
    /\b(tests?|verify|check|assert|pytest|cargo|npm|pnpm|yarn|make|curl|expect|should (see|show|return|print))\b/i],
]

/** Which of the four parts a brief has (outcome, context, constraints, verify), by local word checks; no model. */
export function briefParts(text: string): Record<string, boolean> {
  const words = text.trim().split(/\s+/).filter(Boolean).length
  return Object.fromEntries(PARTS.map(([part, , , re]) => [part, (part !== "outcome" || words >= 4) && re.test(text)]))
}

/** The checklist under a brief: each part marked, with a one-line hint for a missing one. It never blocks Start. */
export function BriefCheck({ text }: { text: string }) {
  if (!text.trim()) return null
  const got = briefParts(text)
  return (
    <ul id="brief-check" aria-label={t("What the brief says")} className="flex flex-col gap-0.5 text-xs">
      {PARTS.map(([part, label, hint]) => (
        <li key={part} data-part={part} data-ok={got[part]} className="flex items-start gap-1.5">
          {got[part] ? <Check aria-hidden className="mt-0.5 size-3 shrink-0 text-brand" /> : <Circle aria-hidden className="mt-0.5 size-3 shrink-0 text-muted-foreground" />}
          <span className={got[part] ? "text-muted-foreground" : ""}>{t(label)}{!got[part] && <span className="text-muted-foreground"> · {t(hint)}</span>}</span>
        </li>
      ))}
    </ul>
  )
}
