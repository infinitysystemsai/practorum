import { Users } from "lucide-react"
import { t } from "@/lib/i18n"
import { teamSays, useTeamRules } from "@/lib/team"
import { cn } from "@/lib/utils"

/** Next to a setting that the team has a rule for: the rule, and that the stricter of the two counts. Nothing without one. */
export function TeamNote({ k, className }: { k: Parameters<typeof teamSays>[1]; className?: string }) {
  const { rules } = useTeamRules(), says = teamSays(rules, k)
  if (!says || !("name" in rules)) return null
  return (
    <p data-team-rule={k} className={cn("flex items-center gap-1.5 text-xs text-muted-foreground", className)}>
      <Users className="size-3.5 shrink-0" />{t("Rule of {team}: {rule}. The stricter of this and your own setting counts.", { team: rules.name, rule: says })}
    </p>
  )
}
