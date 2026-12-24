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
import { shownName } from "@/lib/team"
import { RemovedPeople } from "@/views/company-settings"
import { Section, Seg } from "@/views/settings-view"
import type { Account, Invite } from "@/views/account-settings"

type Member = { id: number; login: string; you: boolean; role: "owner" | "admin" | "member"; joined: boolean; company?: boolean; scim?: boolean; no_seat?: boolean }
type Members = { seats: number; members: Member[]; removed?: { id: string; login: string }[]; admins_by_group?: boolean }

/** Settings → Account: the user's own open invites, also without any plan. Only one team counts, so somebody in a team with seats
 *  leaves it first; the server says the same. */
export function TeamInvites({ invites, org, onAnswer }: { invites: Invite[]; org: Account["org"]; onAnswer: () => Promise<void> }) {
  const [busy, setBusy] = useState(false), taken = !!org && org.seats > 0
  async function answer(i: Invite, join: boolean) {
    setBusy(true)
    try {
      await invoke("team_answer", { org: i.org, join })
      toast.success(join ? t("You are in the team {team}", { team: i.name }) : t("Invite declined"))
    } catch (e) { toastError(e, join ? t("Could not join the team") : t("Could not decline the invite")) }
    await onAnswer()
    setBusy(false)
  }
  return (
    <Section title="Team invite" description="If you join, the team's rules count for the runs on this computer, and the people in the team see your GitHub user name. Only one team counts at a time.">
      <ul id="team-invites" className="flex flex-col rounded-lg border bg-card" aria-label={t("Team invite")}>
        {invites.map((i) => (
          <li key={i.org} data-org={i.org} className="flex min-h-11 items-center gap-2 border-b px-4 py-2 text-sm last:border-0">
            <span className="flex min-w-0 flex-1 flex-col"><span>{t("{by} invites you to the team {team}", { by: shownName(i.by), team: i.name })}</span>
              {taken && <span className="text-xs text-muted-foreground">{org!.role === "owner"
                ? t("Your own team {team} is the one that counts. To join this one, end the plan of yours first.", { team: org!.name })
                : t("You are in the team {team}. To join this one, leave that one first.", { team: org!.name })}</span>}</span>
            <Button className="team-join" size="sm" disabled={busy || taken} aria-label={t("Join {team}", { team: i.name })} onClick={() => answer(i, true)}>{t("Join")}</Button>
            <Button className="team-decline" size="sm" variant="ghost" disabled={busy} aria-label={t("Decline {team}", { team: i.name })} onClick={() => answer(i, false)}>{t("Decline")}</Button>
          </li>
        ))}
      </ul>
    </Section>
  )
}

/** Settings → Account: who is in the team. Owner and admins invite and remove, the owner makes admins (team.rs; the server
 *  checks each of these again), and anybody but the owner can leave. `roles`: the plan has them; without, only the list. */
export function TeamMembers({ org, own, roles, onLeft }: { org: NonNullable<Account["org"]>; own: Account["ownServer"]; roles: boolean; onLeft: () => void }) {
  const [list, setList] = useState<Members | null>(null), [who, setWho] = useState(""), [busy, setBusy] = useState(false)
  const [ask, dialog] = useConfirm("team-remove")
  const load = useCallback(() => invoke<Members | null>("account_members").then(setList, () => setList(null)), [])
  useEffect(() => { load() }, [load])
  if (!list) return null
  const owner = roles && org.role === "owner", manages = roles && org.role !== "member"
  const invites = !own || !!own.github   // by GitHub name
  const sets = (m: Member) => owner && m.role !== "owner" && !(m.scim && list.admins_by_group)

  async function act(cmd: string, args: Record<string, unknown>, done: string, fail: string) {
    setBusy(true)
    try { await invoke(cmd, args); toast.success(done); return true } catch (e) { toastError(e, fail); return false } finally { setBusy(false); load() }
  }
  async function invite() {
    const name = who.trim().replace(/^@/, "")
    if (name && await act("team_invite", { login: name }, t("@{name} is invited", { name }), t("Could not invite them"))) setWho("")
  }
  const remove = (m: Member) => ask({
    title: t("Remove {name} from the team?", { name: shownName(m.login) }), confirm: t("Remove"),
    description: m.company ? t("They are signed out and lose the Team plan at once, and cannot sign in with the company until you let them in again. Their own projects and runs stay on their computer.")
      : t("They lose the Team plan at once. Their own projects and runs stay on their computer."),
    run: () => act("team_remove", { id: m.id }, t("{name} is no longer in the team", { name: shownName(m.login) }), t("Could not remove them")),
  })
  const leave = (m: Member) => ask({
    title: t("Leave {team}?", { team: org.name }), confirm: t("Leave"),
    description: m.company ? t("You are signed out here and on your phone, and lose the Team plan and the team's rules on this computer. Your next company sign-in brings you back, if a seat is free.")
      : t("You lose the Team plan and the team's rules on this computer. Only its owner or an admin can invite you again."),
    run: async () => { if (await act("team_remove", { id: m.id }, t("You left the team"), t("Could not leave the team"))) onLeft() },
  })

  return (
    <Section title="Team seats" vars={{ name: org.name }}
      description={own ? "{name}: the licence of your company's server says how many." : org.role === "owner" ? "{name}: add or remove seats in the billing portal." : "{name}: its owner pays for the seats."}>
      <p id="account-seats" className="text-sm">{tn(list.seats, "{used} of {n} seat used", "{used} of {n} seats used", { used: list.members.filter((m) => !m.no_seat).length })}</p>
      <ul id="account-members" className="flex flex-col rounded-lg border bg-card" aria-label={t("Team seats")}>
        {list.members.map((m) => (
          <li key={m.id} data-login={m.login} className="flex min-h-11 items-center gap-2 border-b px-4 py-2 text-sm last:border-0">
            <span className="flex-1 font-mono">{shownName(m.login)}</span>
            {m.no_seat && <Badge variant="ghost">{m.company ? t("Not in the plan") : t("Must sign in with the company")}</Badge>}
            {m.scim && <Badge variant="ghost">{t("From your provider")}</Badge>}
            {!m.joined && <Badge variant="ghost">{m.company ? t("Not signed in yet") : t("Not accepted yet")}</Badge>}
            {m.role === "owner" && <Badge variant="outline">{t("Owner")}</Badge>}
            {sets(m) && (
              <Seg id={"team-role-" + m.id} label={t("Role of {name}", { name: shownName(m.login) })} value={m.role} options={[["member", "Member"], ["admin", "Admin"]]}
                onChange={(role) => { if (role !== m.role) act("team_set_role", { id: m.id, role }, t("Role changed"), t("Could not change the role")) }} />
            )}
            {m.role === "admin" && !sets(m) && <Badge variant="outline">{t("Admin")}</Badge>}
            {/* whom the provider added it would add again: the note below says where to remove them */}
            {m.scim ? null : roles && m.you && m.role !== "owner" ? <Button id="team-leave" size="sm" variant="ghost" disabled={busy} onClick={() => leave(m)}>{t("Leave")}</Button>
              : (owner ? m.role !== "owner" : manages && m.role === "member") && (
                <Button className="team-remove" size="sm" variant="ghost" disabled={busy} aria-label={t("Remove {name}", { name: shownName(m.login) })} onClick={() => remove(m)}>{t("Remove")}</Button>
              )}
          </li>
        ))}
      </ul>
      {list.members.some((m) => m.scim) && <p id="team-scim" className="text-xs text-muted-foreground">
        {t("People from your provider are added and removed there, in your company's sign-in provider. Here they cannot be removed or leave, because the provider would add them again.")}
        {list.admins_by_group && " " + t("Its group Practorum Admins decides who of them is an admin.")}</p>}
      {manages && invites && (
        <form className="flex items-center gap-2" onSubmit={(e) => { e.preventDefault(); invite() }}>
          <Input id="team-invite" value={who} onChange={(e) => setWho(e.target.value)} placeholder={t("GitHub user name")} aria-label={t("GitHub user name")}
            className="h-8 w-60 font-mono text-xs" spellCheck={false} autoComplete="off" maxLength={40} />
          <Button id="team-invite-go" type="submit" size="sm" variant="outline" disabled={busy || !who.trim()}><UserPlus />{t("Invite")}</Button>
        </form>
      )}
      {manages && invites && <p className="text-xs text-muted-foreground">{t("Practorum sends no message: tell them to sign in with GitHub in the app and to choose Join in Settings → Account. An admin invites and removes members; only the owner changes roles and pays.")}</p>}
      {manages && !!list.removed?.length && <RemovedPeople people={list.removed} onChange={load} />}
      {dialog}
    </Section>
  )
}
