import { useCallback, useEffect, useState } from "react"
import { KeyRound, Pencil, Trash2 } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { Section } from "@/views/settings-view"
import { RunSecrets } from "@/views/run-secrets"
import { toastError, errorText } from "@/lib/errors"
import { KEYCHAIN_OPEN } from "@/lib/keychain-note"
import { MAC } from "@/lib/platform"

// list_secrets (src-tauri/src/secrets.rs): names and where they are used, never a value
type Secret = { id: string; name: string; kind: string; used: string; replace: boolean }

/** Settings → Secrets: every secret the app keeps in the macOS Keychain, with replace and delete. */
export function SecretsSettings() {
  const [list, setList] = useState<Secret[] | null>(null), [err, setErr] = useState("")
  const [editing, setEditing] = useState(""), [value, setValue] = useState("")
  const [deleting, setDeleting] = useState<Secret | null>(null)
  const load = useCallback(() => { invoke<Secret[] | null>("list_secrets").then((l) => { setList(l || []); setErr("") }, (e) => setErr(errorText(e))) }, [])
  useEffect(load, [load])
  async function replace(id: string) {
    try { setList(await invoke<Secret[]>("replace_secret", { id, value })); setEditing(""); setValue(""); toast.success(t("Saved in the Keychain")) }
    catch (e) { toastError(e, t("Could not save it")) }
  }
  async function remove(s: Secret) {
    try { setList(await invoke<Secret[]>("delete_secret", { id: s.id })); toast.success(t("Removed")) } catch (e) { toastError(e, t("Could not delete it")) }
    setDeleting(null)
  }
  return (
    <Section title="Secrets">
      {MAC && <p id="secrets-keychain-open" role="note" className="rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 text-xs">{t(KEYCHAIN_OPEN)}</p>}
      {err && <p role="alert" className="text-sm text-destructive">{err}</p>}
      {list && list.length === 0 && <p id="secrets-none" className="rounded-lg border border-dashed px-6 py-8 text-center text-sm text-muted-foreground">{t("No secrets saved yet.")}</p>}
      {!!list?.length && (
        <ul id="secrets-list" className="flex flex-col rounded-lg border bg-card" aria-label={t("Secrets")}>
          {list.map((s) => (
            <li key={s.id} data-id={s.id} className="secret-row flex flex-col gap-2 border-b px-4 py-3 last:border-0">
              <div className="flex items-center gap-3">
                <KeyRound className="size-4 shrink-0 text-muted-foreground" />
                <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="font-mono text-sm">{s.name}</span>
                    <Badge variant="outline">{t(s.kind)}</Badge>
                  </div>
                  <span className="text-xs text-muted-foreground">{t("Used by")} {s.used} · <span aria-label={t("value hidden")}>••••••</span></span>
                </div>
                {s.replace && <Button size="xs" variant="outline" className="secret-replace" onClick={() => { setEditing(editing === s.id ? "" : s.id); setValue("") }}><Pencil />{t("Replace")}</Button>}
                <Button size="icon-xs" variant="ghost" className="secret-delete" aria-label={t("Delete {name} of {used}", { name: s.name, used: s.used })} onClick={() => setDeleting(s)}><Trash2 /></Button>
              </div>
              {editing === s.id && (
                <form className="flex items-center gap-2 pl-7" onSubmit={(e) => { e.preventDefault(); replace(s.id) }}>
                  <Input autoFocus id="secret-value" type="password" autoComplete="off" spellCheck={false} value={value} onChange={(e) => setValue(e.target.value)}
                    aria-label={t("New value for {name}", { name: s.name })} placeholder={t("New value")} className="h-8 font-mono text-xs" />
                  <Button id="secret-save" size="sm" type="submit" disabled={!value.trim()}>{t("Save")}</Button>
                  <Button size="sm" variant="ghost" type="button" onClick={() => { setEditing(""); setValue("") }}>{t("Cancel")}</Button>
                </form>
              )}
            </li>
          ))}
        </ul>
      )}
      <RunSecrets />
      <ConfirmDialog id="secret-confirm" open={!!deleting} destructive onCancel={() => setDeleting(null)} onConfirm={() => deleting && remove(deleting)}
        title={t("Delete {name}?", { name: deleting?.name || "" })} confirm={t("Delete")}
        description={deleting?.kind === "sign-in" ? t("{used} is signed out; connect again to use it.", { used: deleting.used }) : t("{used} loses this secret until you set a new one.", { used: deleting?.used || "" })} />
    </Section>
  )
}
