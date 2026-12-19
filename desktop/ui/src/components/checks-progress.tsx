// A pull request's CI checks as one bar: passed, failed and running parts, with "n of m passed".
import { t } from "@/lib/i18n"

const PARTS = [["pass", "bg-brand"], ["fail", "bg-destructive"], ["pending", "bg-warning"]] as const
// gh's buckets: pass, fail, pending, skipping, cancel; a cancelled check counts as failed
const part = (bucket: string) => (bucket === "cancel" ? "fail" : bucket)

export function ChecksProgress({ checks }: { checks: { bucket: string }[] }) {
  // a skipped check is neither passed nor to wait for: it is left out of the count
  const n = (k: string) => checks.filter((c) => part(c.bucket) === k).length, total = checks.filter((c) => c.bucket !== "skipping").length
  return (
    <div id="pr-checks-progress" className="mb-3 flex items-center gap-3 text-xs text-muted-foreground">
      <div className="flex h-1.5 flex-1 overflow-hidden rounded-full bg-muted" role="img"
        aria-label={t("{pass} passed, {fail} failed, {pending} running", { pass: n("pass"), fail: n("fail"), pending: n("pending") })}>
        {PARTS.map(([k, tone]) => <div key={k} data-part={k} className={tone} style={{ width: `${(n(k) / (total || 1)) * 100}%` }} />)}
      </div>
      <span className="shrink-0 tabular-nums">{t("{n} of {total} passed", { n: n("pass"), total })}</span>
    </div>
  )
}
