import { useEffect, useState } from "react"
import { Plus } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { toastError } from "@/lib/errors"
import { t } from "@/lib/i18n"
import { MERGE_ASK } from "@/lib/settings"
import { invoke, type Project } from "@/lib/tauri"
import { useTeamRules, type TeamCheck, type TeamRules as Rules } from "@/lib/team"
import { TeamLibrary } from "@/views/team-library"
import { Pick, Row, Section, Seg } from "@/views/settings-view"

const WRONG: Partial<Record<Rules["state"], string>> = {
  expired: "These rules are more than 14 days old, so there may be newer ones. No run starts on this computer until the app has been online.",
  damaged: "The team's rules on this computer cannot be read. No run starts until the app has fetched them again: go online, then open this page.",
  missing: "The team's rules are not on this computer yet. No run starts until the app has fetched them: go online, then open this page.",
}

/** Settings → Account: the team's rules for runs. Owner and admins change them; everybody sees them and accepts new commands.
 *  `loaded` changes when the account was refreshed, and with it the rules. */
export function TeamRules({ manages, signedIn, loaded }: { manages: boolean; signedIn: boolean; loaded: unknown }) {
  const { rules: r, setRules, load } = useTeamRules(true)
  const [projects, setProjects] = useState<Project[]>([]), [command, setCommand] = useState(""), [repo, setRepo] = useState(""), [busy, setBusy] = useState(false)
  useEffect(() => { load() }, [load, loaded])
  useEffect(() => { if (manages) invoke<Project[] | null>("list_projects").then((p) => setProjects((p || []).filter((x) => x.repo && !x.archived)), () => {}) }, [manages])
  if (r.state === "none") return null
  const name = "name" in r ? r.name : ""

  async function act(cmd: string, args: Record<string, unknown> | undefined, fail: string) {
    setBusy(true)
    try { setRules(await invoke<Rules>(cmd, args)); return true } catch (e) { toastError(e, fail); load(); return false } finally { setBusy(false) }
  }
  if (!signedIn) return (
    <Section title="Team rules">
      <div id="team-rules-left" role="status" className="flex items-center gap-4 rounded-lg border px-4 py-3 text-sm">
        <span className="flex-1">{t("You are signed out, and the rules of your team still count for runs on this computer.")}</span>
        <Button id="team-rules-forget" size="sm" variant="outline" disabled={busy} onClick={() => act("team_rules_forget", undefined, t("Could not remove the rules"))}>{t("Stop using them")}</Button>
      </div>
    </Section>
  )
  if (!("rules" in r)) return <Section title="Team rules"><p role="alert" className="text-sm text-destructive">{t(WRONG[r.state] || "")}</p></Section>

  const checks = r.checks.map(({ command, repo }) => ({ command, repo }))
  const save = async (change: object) => {
    const ok = await act("team_rules_save", { base: r.version, rules: { ...r.rules, checks, ...change } }, t("Could not save the team's rules"))
    if (ok) toast.success(t("Saved for the team"))
    return ok
  }
  const add = async () => { if (await save({ checks: [...checks, { command: command.trim(), repo }] })) setCommand("") }
  const where = (c: TeamCheck) =>
    !c.repo ? t("Every repo") : projects.find((p) => p.repo === c.folder)?.name || c.folder?.split("/").pop() || t("A repo that is not on this computer")

  return (<>
    <Section title="Team rules" vars={{ name, version: r.version }}
      description="{name}, version {version}. They count for every run on this computer, from the app, the terminal, a track or an automation. Where your own setting is stricter, yours counts.">
      {r.state === "expired" && <p role="alert" className="text-sm text-destructive">{t(WRONG.expired!)}</p>}
      <div id="team-rules" className="rounded-lg border bg-card">
        <Row label="Ask before a merge">
          {manages ? <Seg id="team-merge" label="Ask before a merge" value={r.rules.merge_approval} options={MERGE_ASK} onChange={(v) => { if (!busy && v !== r.rules.merge_approval) save({ merge_approval: v }) }} />
            : <span id="team-merge" className="text-sm">{t(MERGE_ASK.find(([v]) => v === r.rules.merge_approval)?.[1] || "")}</span>}
        </Row>
        <Row label="Reviewer from another vendor" hint="The builder's work is reviewed by a model of another company, or the run does not start." htmlFor="team-vendor">
          {manages ? <Switch id="team-vendor" checked={r.rules.other_vendor} disabled={busy} onCheckedChange={(v) => save({ other_vendor: v })} />
            : <span id="team-vendor" className="text-sm">{r.rules.other_vendor ? t("On") : t("Off")}</span>}
        </Row>
        <Row label="Most a run may cost (USD)" hint="Empty: no cap from the team. A model without a known price is not counted." htmlFor="team-budget">
          {manages ? <Input key={r.version} id="team-budget" type="number" min={0} max={10000} step={0.5} defaultValue={r.rules.budget_usd || ""} placeholder={t("No cap")} className="h-8 w-28 text-right font-mono text-xs"
            onBlur={(e) => { const v = Number(e.target.value) || 0; if (v >= 0 && v !== r.rules.budget_usd) save({ budget_usd: v }) }} />
            : <span id="team-budget" className="font-mono text-sm">{r.rules.budget_usd ? "$" + r.rules.budget_usd : t("No cap")}</span>}
        </Row>
      </div>
      <div className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">{t("Checks that must pass before a merge")}</h3>
        <p className="text-xs text-muted-foreground">{t("They run on your computer, so each one waits for your yes. Until then, no run starts in a repo that it is for.")}</p>
        {!!r.checks.length && <ul id="team-checks" className="flex flex-col rounded-lg border bg-card" aria-label={t("Checks that must pass before a merge")}>
          {r.checks.map((c) => (
            <li key={c.repo + c.command} data-command={c.command} className="flex min-h-11 items-center gap-2 border-b px-4 py-2 text-sm last:border-0">
              <span className="flex min-w-0 flex-1 flex-col"><code className="font-mono text-xs break-all">{c.command}</code>
                <span className="text-xs text-muted-foreground">{where(c)}</span></span>
              {c.accepted ? <Badge variant="ghost">{t("Accepted")}</Badge>
                : <Button className="team-accept" size="sm" disabled={busy} aria-label={t("Accept {command}", { command: c.command })}
                    onClick={() => act("team_accept", { repo: c.repo, command: c.command }, t("Could not accept the check"))}>{t("Accept…")}</Button>}
              {manages && <Button className="team-check-remove" size="sm" variant="ghost" disabled={busy} aria-label={t("Remove {command}", { command: c.command })}
                onClick={() => save({ checks: checks.filter((x) => x.repo !== c.repo || x.command !== c.command) })}>{t("Remove")}</Button>}
            </li>
          ))}
        </ul>}
        {manages && (
          <form className="flex items-center gap-2" onSubmit={(e) => { e.preventDefault(); if (command.trim()) add() }}>
            <Input id="team-check" value={command} onChange={(e) => setCommand(e.target.value)} placeholder="npm test" aria-label={t("Command")} maxLength={500}
              className="h-8 flex-1 font-mono text-xs" spellCheck={false} autoComplete="off" />
            <Pick id="team-check-repo" label={t("Repo")} value={repo} options={[["", t("Every repo")], ...projects.map((p): [string, string] => [p.repo, p.name])]} onChange={setRepo} />
            <Button id="team-check-add" type="submit" size="sm" variant="outline" disabled={busy || !command.trim()}><Plus />{t("Add")}</Button>
          </form>
        )}
        {manages && <p className="text-xs text-muted-foreground">{t("The server of Practorum can read the commands, so put no secret in them. It gets a repo only as a hash of its address.")}</p>}
      </div>
      <p id="team-rules-hash" className="font-mono text-xs text-muted-foreground">{t("Version {version}", { version: r.version })} · {r.hash.slice(0, 12)}</p>
    </Section>
    <TeamLibrary rules={r} manages={manages} onRules={setRules} />
  </>)
}
