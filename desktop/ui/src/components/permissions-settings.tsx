import { useCallback, useEffect, useState } from "react"
import { ShieldCheck, ShieldOff, Trash2 } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { useConfirm } from "@/components/confirm-dialog"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { toastError } from "@/lib/errors"

type Rule = { tool: string; pattern: string }

/** Settings › Permissions: the rules saved with "Always allow", and the folders trusted or not. */
export function PermissionsSettings() {
  const [rules, setRules] = useState<Rule[] | null>(null), [folders, setFolders] = useState<Record<string, boolean>>({})
  const [ask, askDialog] = useConfirm("perm-remove-confirm")
  const load = useCallback(() => {
    invoke<Rule[] | null>("list_permission_rules").then((r) => setRules(r || []), (e) => { setRules([]); toastError(e, t("Could not read it")) })
    invoke<Record<string, boolean> | null>("list_trusted_folders").then((f) => setFolders(f || {}), () => setFolders({}))
  }, [])
  useEffect(load, [load])
  async function call(cmd: string, args: Record<string, unknown>, ok: string) {
    // a folder's trust: the core asks natively first, and says what is saved (Cancel or Don't trust: no "Trusted")
    try { const saved = await invoke(cmd, args); if (cmd !== "set_folder_trust" || saved === args.trusted) toast.success(ok) } catch (e) { toastError(e, t("Could not change it")) }
    load()
  }
  const list = Object.entries(folders).sort(([a], [b]) => a.localeCompare(b))
  return (
    <section className="flex flex-col gap-6" id="permissions">
      {askDialog}
      <div>
        <h2 className="text-title font-medium">{t("Saved permission rules")}</h2>
        <p className="mt-1 text-sm text-muted-foreground">
          {t("A tool call a rule covers is allowed in every chat without asking.")} <code className="font-mono text-xs">*</code> {t("stands for any text; a shell command with")}{" "}
          <code className="font-mono text-xs">; && | &gt; $(</code> {t("matches only a rule that names it exactly.")}
        </p>
      </div>
      {rules?.length === 0 && <p className="rounded-lg border border-dashed px-6 py-6 text-center text-sm text-muted-foreground">{t("No saved rules. Choose “Always allow” on a permission question to add one.")}</p>}
      {!!rules?.length && (
        <ul id="rule-list" className="flex flex-col rounded-lg border" aria-label={t("Saved rules")}>
          {rules.map((r) => (
            <li key={r.tool + "\n" + r.pattern} className="rule-row flex items-center gap-3 border-b px-4 py-2.5 last:border-0">
              <span className="w-28 shrink-0 truncate text-sm font-medium">{r.tool}</span>
              <code className="min-w-0 flex-1 truncate font-mono text-xs" title={r.pattern}>{r.pattern || "*"}</code>
              <Button size="icon-xs" variant="ghost" className="rule-remove" aria-label={t("Remove the rule {tool} {pattern}", { tool: r.tool, pattern: r.pattern })}
                onClick={() => ask({ title: t("Remove the rule {tool} {pattern}?", { tool: r.tool, pattern: r.pattern || "*" }), confirm: t("Remove"),
                  description: t("The agent asks again before calls it covered."), run: () => call("remove_permission_rule", r, t("Rule removed")) })}><Trash2 /></Button>
            </li>
          ))}
        </ul>
      )}
      <p className="text-xs text-muted-foreground">
        {t("Codex chats never ask:")} <code className="font-mono">codex exec</code> {t("has no way to hand a permission question to this app, so a Codex chat's access level (its sandbox) decides what it may do.")}
      </p>

      <div>
        <h2 className="text-title font-medium">{t("Folders")}</h2>
        <p className="mt-1 text-sm text-muted-foreground">
          {t("The first chat or run in a folder asks whether you trust it. In a folder you do not trust, chats load only your own agent settings (never the folder's hooks or connectors), Codex chats do not start, and runs do not start. A decision covers the folders inside it.")}
        </p>
      </div>
      {list.length === 0 && <p className="text-sm text-muted-foreground">{t("No folder decided yet.")}</p>}
      {list.length > 0 && (
        <ul id="folder-list" className="flex flex-col rounded-lg border" aria-label={t("Folders")}>
          {list.map(([f, trusted]) => (
            <li key={f} className="folder-row flex items-center gap-3 border-b px-4 py-2.5 last:border-0" data-trusted={trusted}>
              {trusted ? <ShieldCheck className="size-4 shrink-0 text-brand" /> : <ShieldOff className="size-4 shrink-0 text-muted-foreground" />}
              <code className="min-w-0 flex-1 truncate font-mono text-xs" title={f}>{f}</code>
              <span className="text-xs text-muted-foreground">{trusted ? t("Trusted") : t("Not trusted")}</span>
              <Button size="xs" variant="outline" className="folder-flip" onClick={() => call("set_folder_trust", { folder: f, trusted: !trusted }, trusted ? t("No longer trusted") : t("Trusted"))}>
                {trusted ? t("Don't trust") : t("Trust")}
              </Button>
              <Button size="icon-xs" variant="ghost" className="folder-forget" aria-label={t("Forget {folder}: ask again next time", { folder: f })}
                onClick={() => ask({ title: t("Forget {folder}?", { folder: f }), confirm: t("Forget"), description: t("The next chat or run there asks again whether you trust it."),
                  run: () => call("set_folder_trust", { folder: f, trusted: null }, t("Forgotten: the next chat or run there asks again")) })}><Trash2 /></Button>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}
