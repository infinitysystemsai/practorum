// The rules of the user's team (team.rs, practorum/team.py). The engine applies them; the app shows them.
import { useCallback, useEffect, useState } from "react"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"

/** An account's name as people read it: a GitHub login with its @, or the email of a company account. */
export const shownName = (login: string) => login.includes("@") ? login : "@" + login

export type TeamCheck = { repo: string; command: string; folder: string | null; accepted: boolean }
export type TeamRules = { state: "none" | "missing" | "damaged" } | {
  state: "ok" | "expired"; org: string; name: string; version: number; exp: number; hash: string; library: string
  rules: { budget_usd: number; merge_approval: string; other_vendor: boolean }; checks: TeamCheck[]
}

/** `repos`: with the project that each check is for, which takes longer. */
export function useTeamRules(repos = false) {
  const [rules, setRules] = useState<TeamRules>({ state: "none" })
  const load = useCallback(() => invoke<TeamRules | null>("team_rules", { repos }).then((r) => setRules(r ?? { state: "none" }), () => {}), [repos])
  useEffect(() => { load() }, [load])
  return { rules, setRules, load }
}

/** What the team asks for where the user has a setting of their own; "" when it asks for nothing there. */
export function teamSays(r: TeamRules, k: "merge_approval" | "budget_usd" | "other_vendor"): string {
  if (!("rules" in r)) return ""
  if (k === "merge_approval") return ({ high: t("ask before a risky merge"), always: t("ask before every merge") } as Record<string, string>)[r.rules.merge_approval] || ""
  if (k === "budget_usd") return r.rules.budget_usd ? t("at most ${usd} for a run", { usd: r.rules.budget_usd }) : ""
  return r.rules.other_vendor ? t("a reviewer from another vendor than the builder") : ""
}
