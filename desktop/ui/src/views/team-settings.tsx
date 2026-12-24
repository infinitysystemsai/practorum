import { useCallback, useEffect, useState } from "react"
import { UserPlus } from "lucide-react"
import { toast } from "sonner"
import { useConfirm } from "@/components/confirm-dialog"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { toastError } from "@/lib/errors"
import { t, tn } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { Section, Seg } from "@/views/settings-view"
import type { Account } from "@/views/account-settings"

type Member = { login: string; role: "owner" | "admin" | "member"; joined: boolean }
type Members = { seats: number; members: Member[] }

/** Settings → Account: who is in the team. Owner and admins invite and remove, the owner makes admins (team.rs; the server
 *  checks each of these again), and anybody but the owner can leave. `roles`: the plan has them; without, only the list. */
export function TeamMembers({ org, login, roles, onLeft }: { org: NonNullable<Account["org"]>; login: string; roles: boolean; onLeft: () => void }) {
  const [list, setList] = useState<Members | null>(null), [who, setWho] = useState(""), [busy, setBusy] = useState(false)
  const [ask, dialog] = useConfirm("team-remove")
  const load = useCallback(() => invoke<Members | null>("account_members").then(setList, () => setList(null)), [])
  useEffect(() => { load() }, [load])
  if (!list) return null
  const owner = roles && org.role === "owner", manages = roles && org.role !== "member"
  const me = (m: Member) => m.login.toLowerCase() === login.toLowerCase()

  async function act(cmd: string, args: Record<string, unknown>, done: string, fail: string) {
    setBusy(true)
    try { await invoke(cmd, args); toast.success(done); return true } catch (e) { toastError(e, fail); return false } finally { setBusy(false); load() }
  }
  async function invite() {
    const name = who.trim().replace(/^@/, "")
    if (name && await act("team_invite", { login: name }, t("@{name} is in the team", { name }), t("Could not invite them"))) setWho("")
  }
  const remove = (m: Member) => ask({
    title: t("Remove @{name} from the team?", { name: m.login }), confirm: t("Remove"),
    description: t("They lose the Team plan at once. Their own projects and runs stay on their computer."),
    run: () => act("team_remove", { login: m.login }, t("@{name} is no longer in the team", { name: m.login }), t("Could not remove them")),
  })
  const leave = () => ask({
    title: t("Leave {team}?", { team: org.name }), confirm: t("Leave"),
    description: t("You lose the Team plan and the team's rules on this computer. Only its owner or an admin can invite you again."),
    run: async () => { if (await act("team_remove", { login }, t("You left the team"), t("Could not leave the team"))) onLeft() },
  })

  return (
    <Section title="Team seats" vars={{ name: org.name }}
      description={org.role === "owner" ? "{name}: add or remove seats in the billing portal." : "{name}: its owner pays for the seats."}>
      <p id="account-seats" className="text-sm">{tn(list.seats, "{used} of {n} seat used", "{used} of {n} seats used", { used: list.members.length })}</p>
      <ul id="account-members" className="flex flex-col rounded-lg border bg-card" aria-label={t("Team seats")}>
        {list.members.map((m) => (
          <li key={m.login} data-login={m.login} className="flex min-h-11 items-center gap-2 border-b px-4 py-2 text-sm last:border-0">
            <span className="flex-1 font-mono">@{m.login}</span>
            {!m.joined && <Badge variant="ghost">{t("Invited")}</Badge>}
            {m.role === "owner" && <Badge variant="outline">{t("Owner")}</Badge>}
            {m.role !== "owner" && owner && (
              <Seg id={"team-role-" + m.login} label={t("Role of @{name}", { name: m.login })} value={m.role} options={[["member", "Member"], ["admin", "Admin"]]}
                onChange={(role) => { if (role !== m.role) act("team_set_role", { login: m.login, role }, t("Role changed"), t("Could not change the role")) }} />
            )}
            {m.role === "admin" && !owner && <Badge variant="outline">{t("Admin")}</Badge>}
            {roles && me(m) && m.role !== "owner" ? <Button id="team-leave" size="sm" variant="ghost" disabled={busy} onClick={leave}>{t("Leave")}</Button>
              : (owner ? m.role !== "owner" : manages && m.role === "member") && (
                <Button className="team-remove" size="sm" variant="ghost" disabled={busy} aria-label={t("Remove @{name}", { name: m.login })} onClick={() => remove(m)}>{t("Remove")}</Button>
              )}
          </li>
        ))}
      </ul>
      {manages && (
        <form className="flex items-center gap-2" onSubmit={(e) => { e.preventDefault(); invite() }}>
          <Input id="team-invite" value={who} onChange={(e) => setWho(e.target.value)} placeholder={t("GitHub user name")} aria-label={t("GitHub user name")}
            className="h-8 w-60 font-mono text-xs" spellCheck={false} autoComplete="off" maxLength={40} />
          <Button id="team-invite-go" type="submit" size="sm" variant="outline" disabled={busy || !who.trim()}><UserPlus />{t("Invite")}</Button>
        </form>
      )}
      {manages && <p className="text-xs text-muted-foreground">{t("Practorum sends no message: tell them to sign in with GitHub in the app. An admin invites and removes members; only the owner changes roles and pays.")}</p>}
      {dialog}
    </Section>
  )
}
