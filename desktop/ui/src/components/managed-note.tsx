import { Building2 } from "lucide-react"
import { t } from "@/lib/i18n"
import { isManaged, useManaged } from "@/lib/managed"
import { cn } from "@/lib/utils"

/** Next to a setting that the user's company decides: that it does, and what is wrong with its value. Nothing without one. */
export function ManagedNote({ k, className }: { k: string; className?: string }) {
  const { problems } = useManaged()
  if (!isManaged(k)) return null
  return (
    <p data-managed={k} className={cn("flex items-center gap-1.5 text-xs text-muted-foreground", className)}>
      <Building2 aria-hidden className="size-3.5 shrink-0" />
      <span>{t("Set by your organization")}{problems[k] && <span className="text-destructive"> · {t("{key} is wrong, and an administrator must correct it: {why}", { key: k, why: problems[k] })}</span>}</span>
    </p>
  )
}
