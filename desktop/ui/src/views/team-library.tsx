import { useCallback, useEffect, useState } from "react"
import { Loader2, RefreshCw } from "lucide-react"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { errorText, toastError } from "@/lib/errors"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import type { TeamRules } from "@/lib/team"
import { cn } from "@/lib/utils"
import { Section } from "@/views/settings-view"

type Item = { path: string; kind: "skill" | "template"; name: string; status: "new" | "changed" | "accepted" | "left_out"; hash?: string; about?: string; own: boolean; problem?: string }
type Library = { address: string; accepted: boolean; fetched: number; items: Item[]; error?: string | null }
type Look = { item: Item; hash?: string; diff?: string; error?: string }

const STATUS: Record<Item["status"], string> = { new: "New", changed: "Changed", accepted: "In use", left_out: "Left out" }

/** Settings → Account: the team's shared skills and templates. The app reads them from one git repo; each waits for the user's yes to
 *  its full difference, and the yes is for exactly the content that was shown (practorum/team_library.py). */
export function TeamLibrary({ rules, manages, onRules }: { rules: Extract<TeamRules, { rules: unknown }>; manages: boolean; onRules: (r: TeamRules) => void }) {
  const [lib, setLib] = useState<Library | null>(null), [address, setAddress] = useState(rules.library), [busy, setBusy] = useState(false), [look, setLook] = useState<Look | null>(null)
  const load = useCallback((fetch: boolean) => { setBusy(true); invoke<Library | null>("team_library", { fetch }).then(setLib, () => setLib(null)).finally(() => setBusy(false)) }, [])
  useEffect(() => { setAddress(rules.library); load(false) }, [load, rules.library])
  if (!manages && !lib) return null

  async function act<T>(cmd: string, args: Record<string, unknown> | undefined, done: (r: T) => void, fail: string) {
    setBusy(true)
    try { done(await invoke<T>(cmd, args)) } catch (e) { toastError(e, fail); load(false) } finally { setBusy(false) }
  }
  function open(item: Item) {
    setLook({ item })
    invoke<{ hash: string; diff: string }>("team_library_diff", { path: item.path }).then((r) => setLook({ item, ...r }), (e) => setLook({ item, error: errorText(e) }))
  }

  return (
    <Section title="Shared skills and templates" description="From one git repo of the team, read with your own git sign-in. Agents see a skill only after you accepted it."
      action={lib?.accepted && <Button id="team-library-fetch" size="sm" variant="outline" disabled={busy} onClick={() => load(true)}>{busy ? <Loader2 className="animate-spin" /> : <RefreshCw />}{t("Look for changes")}</Button>}>
      {manages && (
        <form className="flex items-center gap-2" onSubmit={(e) => { e.preventDefault(); act<TeamRules>("team_library_set", { base: rules.version, address: address.trim() }, onRules, t("Could not save the address")) }}>
          <Input id="team-library-address" value={address} onChange={(e) => setAddress(e.target.value)} placeholder="git@github.com:team/skills.git" aria-label={t("Address of the git repo")}
            maxLength={300} className="h-8 flex-1 font-mono text-xs" spellCheck={false} autoComplete="off" />
          <Button id="team-library-save" type="submit" size="sm" variant="outline" disabled={busy || address.trim() === rules.library}>{t("Save")}</Button>
        </form>
      )}
      <p className="text-xs text-muted-foreground">{t("Our server can read the address, and nothing in the repo. Skills are in skills/<name>/SKILL.md, automation templates in templates/<name>.json.")}</p>
      {lib && !lib.accepted && (
        <div id="team-library-ask" className="flex items-center gap-4 rounded-lg border px-4 py-3 text-sm">
          <span className="min-w-0 flex-1 break-all">{t("Your team shares skills in {address}. Nothing was read from it yet.", { address: lib.address })}</span>
          <Button id="team-library-use" size="sm" disabled={busy} onClick={() => act<Library | null>("team_library_use", undefined, setLib, t("Could not read the team's repo"))}>{t("Read it…")}</Button>
        </div>
      )}
      {lib?.error && <p id="team-library-error" role="alert" className="text-sm text-destructive">{t("The team's repo could not be read: {error}", { error: lib.error })}</p>}
      {!!lib?.items.length && <ul id="team-library" className="flex flex-col rounded-lg border bg-card" aria-label={t("Shared skills and templates")}>
        {lib.items.map((i) => (
          <li key={i.path} data-path={i.path} className="flex min-h-11 items-center gap-2 border-b px-4 py-2 text-sm last:border-0">
            <span className="flex min-w-0 flex-1 flex-col"><span>{i.name}{i.kind === "template" && <span className="text-muted-foreground"> · {t("template")}</span>}</span>
              <span className="text-xs text-muted-foreground">{i.problem || i.about}</span>
              {i.own && <span className="text-xs text-warning">{t("You have a skill of this name, and yours is the one that agents use.")}</span>}</span>
            <Badge variant={i.status === "accepted" ? "ghost" : "outline"}>{t(STATUS[i.status])}</Badge>
            {(i.status === "new" || i.status === "changed") && <Button className="team-look" size="sm" disabled={busy} aria-label={t("Look at {name}", { name: i.name })} onClick={() => open(i)}>{t("Look at it")}</Button>}
          </li>
        ))}
      </ul>}
      {lib?.accepted && !lib.error && !lib.items.length && !busy && <p className="text-sm text-muted-foreground">{t("No skill or template in the team's repo.")}</p>}

      <Dialog open={!!look} onOpenChange={(o) => { if (!o) setLook(null) }}>
        <DialogContent id="team-look" className="sm:max-w-3xl">
          <DialogHeader>
            <DialogTitle>{look?.item.name}</DialogTitle>
            <DialogDescription>{t(look?.item.status === "changed" ? "What changed since the version that you accepted. Agents use that one until you accept this." : "All of it. Agents follow what it says, so read it as you would read code.")}</DialogDescription>
          </DialogHeader>
          {look?.error && <p role="alert" className="text-sm text-destructive">{look.error}</p>}
          {look && !look.error && look.diff === undefined && <Loader2 className="size-4 animate-spin" />}
          {look?.diff !== undefined && <pre id="team-diff" tabIndex={0} aria-label={t("Changes")} className="max-h-[60vh] overflow-auto rounded-md border bg-muted/40 py-2 font-mono text-xs">
            {look.diff.split("\n").map((line, n) => (
              <div key={n} className={cn("px-3 break-words whitespace-pre-wrap", line[0] === "+" && "bg-success/10", line[0] === "-" && "bg-destructive/10", line[0] === "=" && "pt-2 font-semibold")}>{line || " "}</div>
            ))}
          </pre>}
          <DialogFooter>
            <Button variant="ghost" onClick={() => setLook(null)}>{t("Not now")}</Button>
            <Button id="team-look-yes" disabled={!look?.hash || busy} onClick={() => act<Library | null>("team_library_accept", { path: look!.item.path, hash: look!.hash }, (r) => { setLib(r); setLook(null) }, t("Could not accept it"))}>{t("Accept…")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Section>
  )
}
