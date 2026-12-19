import { useEffect, useState } from "react"
import { KeyRound, Plus, Trash2 } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { base } from "@/lib/format"
import { t } from "@/lib/i18n"
import { invoke, type Project } from "@/lib/tauri"
import { toastError } from "@/lib/errors"

// list_run_secrets (src-tauri/src/run_secrets.rs): names and scopes, never a value
type RunSecret = { name: string; kinds: string[]; repos: string[] }
const KINDS: [string, string][] = [["build", "Builds"], ["qa", "QA"], ["automation", "Automations"]]

/** Secrets the engine gives runs as environment variables, each only to the run kinds and projects picked for it. */
export function RunSecrets() {
  const [list, setList] = useState<RunSecret[]>([]), [projects, setProjects] = useState<Project[]>([])
  const [form, setForm] = useState<{ name: string; value: string; kinds: string[]; repos: string[]; isNew: boolean } | null>(null)
  const [deleting, setDeleting] = useState("")
  useEffect(() => {
    invoke<RunSecret[]>("list_run_secrets").then((l) => setList(l || []), () => setList([]))
    invoke<Project[]>("list_projects").then((p) => setProjects((p || []).filter((x) => !x.archived)), () => {})
  }, [])
  const toggle = (xs: string[], x: string) => (xs.includes(x) ? xs.filter((y) => y !== x) : [...xs, x])
  async function save() {
    if (!form) return
    try {
      setList(await invoke<RunSecret[]>("save_run_secret", { name: form.name.trim(), value: form.value || null, kinds: form.kinds, repos: form.repos }))
      setForm(null); toast.success(t("Saved in the Keychain"))
    } catch (e) { toastError(e, t("Could not save it")) }
  }
  async function remove(name: string) {
    try { setList(await invoke<RunSecret[]>("delete_run_secret", { name })); toast.success(t("Removed")) } catch (e) { toastError(e, t("Could not delete it")) }
    setDeleting("")
  }
  const where = (r: string[]) => (r.includes("*") ? t("every project") : r.map((x) => projects.find((p) => p.repo === x)?.name || base(x)).join(", "))
  const ready = !!form && /^[A-Z][A-Z0-9_]*$/.test(form.name.trim()) && (!form.isNew || !!form.value.trim()) && form.kinds.length > 0 && form.repos.length > 0
  return (
    <section id="run-secrets" aria-labelledby="run-secrets-title" className="flex flex-col gap-3">
      <div className="flex items-center gap-2">
        <div className="flex-1">
          <h3 id="run-secrets-title" className="text-title font-medium">{t("For runs")}</h3>
          <p className="text-xs text-muted-foreground">{t("Environment variables the agent and its checks can read in the runs you pick. QA runs a pull request's code, which can read them too. A value is never written into a run's log.")}</p>
        </div>
        <Button id="run-secret-add" size="sm" variant="outline" onClick={() => setForm({ name: "", value: "", kinds: [], repos: [], isNew: true })}><Plus />{t("Add")}</Button>
      </div>
      {list.length > 0 && (
        <ul className="flex flex-col rounded-lg border bg-card" aria-label={t("Secrets for runs")}>
          {list.map((s) => (
            <li key={s.name} data-name={s.name} className="run-secret-row flex items-center gap-3 border-b px-4 py-3 last:border-0">
              <KeyRound className="size-4 shrink-0 text-muted-foreground" />
              <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="font-mono text-sm">{s.name}</span>
                  {s.kinds.map((k) => <Badge key={k} variant="outline">{t(KINDS.find(([v]) => v === k)?.[1] || k)}</Badge>)}
                </div>
                <span className="truncate text-xs text-muted-foreground">{where(s.repos)} · <span aria-label={t("value hidden")}>••••••</span></span>
              </div>
              <Button size="xs" variant="outline" onClick={() => setForm({ name: s.name, value: "", kinds: s.kinds, repos: s.repos, isNew: false })}>{t("Edit")}</Button>
              <Button size="icon-xs" variant="ghost" className="run-secret-delete" aria-label={t("Delete {name}", { name: s.name })} onClick={() => setDeleting(s.name)}><Trash2 /></Button>
            </li>
          ))}
        </ul>
      )}
      {form && (
        <form id="run-secret-form" className="flex flex-col gap-3 rounded-lg border bg-card p-4" onSubmit={(e) => { e.preventDefault(); if (ready) save() }}>
          <div className="flex gap-2">
            <Input id="run-secret-name" value={form.name} disabled={!form.isNew} spellCheck={false} aria-label={t("Name")} placeholder="STRIPE_TEST_KEY"
              onChange={(e) => setForm({ ...form, name: e.target.value.toUpperCase() })} className="h-8 font-mono text-xs" />
            <Input id="run-secret-value" type="password" autoComplete="off" spellCheck={false} value={form.value} onChange={(e) => setForm({ ...form, value: e.target.value })}
              aria-label={t("Value")} placeholder={form.isNew ? t("Value") : t("New value (empty keeps it)")} className="h-8 font-mono text-xs" />
          </div>
          <fieldset className="flex flex-wrap items-center gap-3 text-sm">
            <legend className="mb-1 text-xs text-muted-foreground">{t("Runs")}</legend>
            {KINDS.map(([k, label]) => (
              <label key={k} className="flex items-center gap-1.5">
                <input type="checkbox" data-kind={k} checked={form.kinds.includes(k)} onChange={() => setForm({ ...form, kinds: toggle(form.kinds, k) })} />{t(label)}
              </label>
            ))}
          </fieldset>
          <fieldset className="flex flex-wrap items-center gap-3 text-sm">
            <legend className="mb-1 text-xs text-muted-foreground">{t("Projects")}</legend>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" data-repo="*" checked={form.repos.includes("*")} onChange={() => setForm({ ...form, repos: form.repos.includes("*") ? [] : ["*"] })} />{t("Every project")}
            </label>
            {!form.repos.includes("*") && projects.map((p) => (
              <label key={p.repo} className="flex items-center gap-1.5">
                <input type="checkbox" data-repo={p.repo} checked={form.repos.includes(p.repo)} onChange={() => setForm({ ...form, repos: toggle(form.repos, p.repo) })} />{p.name}
              </label>
            ))}
          </fieldset>
          <div className="flex gap-2">
            <Button id="run-secret-save" size="sm" type="submit" disabled={!ready}>{t("Save")}</Button>
            <Button size="sm" variant="ghost" type="button" onClick={() => setForm(null)}>{t("Cancel")}</Button>
          </div>
        </form>
      )}
      <ConfirmDialog id="run-secret-confirm" open={!!deleting} destructive onCancel={() => setDeleting("")} onConfirm={() => remove(deleting)}
        title={t("Delete {name}?", { name: deleting })} confirm={t("Delete")} description={t("Runs no longer get this secret.")} />
    </section>
  )
}
