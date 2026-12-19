import { useEffect, useState } from "react"
import { t } from "@/lib/i18n"
import { cn } from "@/lib/utils"

/** True once `on` has held for `ms`: a load that ends sooner never shows a skeleton or a spinner. */
export function useLate(on: boolean, ms = 300) {
  const [late, setLate] = useState(false)
  useEffect(() => {
    if (!on) { setLate(false); return }
    const timer = setTimeout(() => setLate(true), ms); return () => clearTimeout(timer)
  }, [on, ms])
  return on && late
}

/** Its children (a spinner) only after 300 ms. */
export function Late({ children }: { children: React.ReactNode }) {
  return useLate(true) ? <div className="late contents">{children}</div> : null
}

export function Skeleton({ className, style }: { className?: string; style?: React.CSSProperties }) {
  return <div aria-hidden className={cn("animate-pulse rounded-md bg-muted", className)} style={style} />
}

/** Placeholder rows while a list loads, shown only after 300 ms. */
export function SkeletonRows({ loading, rows = 5, className }: { loading: boolean; rows?: number; className?: string }) {
  if (!useLate(loading)) return null
  return (
    <div role="status" aria-label={t("Loading")} className={cn("flex flex-col gap-1", className)}>
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} className="skeleton-row flex h-8 items-center gap-2.5 px-2">
          <Skeleton className="size-3 shrink-0 rounded-full" /><Skeleton className="h-3" style={{ width: `${70 - ((i * 17) % 40)}%` }} />
        </div>
      ))}
    </div>
  )
}
