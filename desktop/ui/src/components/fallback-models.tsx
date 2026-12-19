import { useEffect, useState } from "react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { toastError } from "@/lib/errors"

// read_fallback_models (src-tauri/src/model_fallback.rs)
const ROLES: [string, string][] = [["chat", "Chats"], ["plan", "Planning"], ["build", "Builds"]]

/** Claude Code's fallback models per role: used when the chosen model is overloaded. Codex has no such option. */
export function FallbackModels() {
  const [m, setM] = useState<Record<string, string>>({ chat: "", plan: "", build: "" })
  useEffect(() => { invoke<Record<string, string>>("read_fallback_models").then((v) => v && setM(v), () => {}) }, [])
  async function save() {
    try { setM(await invoke<Record<string, string>>("write_fallback_models", { models: m })); toast.success(t("Fallback models saved")) }
    catch (e) { toastError(e, t("Could not save it")) }
  }
  return (
    <section id="fallback-models" aria-labelledby="fallback-title" className="flex flex-col gap-3 rounded-lg border bg-card p-4">
      <div>
        <h3 id="fallback-title" className="text-title font-medium">{t("Fallback models (Claude Code)")}</h3>
        <p className="text-xs text-muted-foreground">{t("Model ids, separated by commas, that Claude Code switches to when the chosen model is overloaded. Codex has no such option.")}</p>
      </div>
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
        {ROLES.map(([r, label]) => (
          <div key={r} className="flex flex-col gap-1">
            <Label htmlFor={`fallback-${r}`}>{t(label)}</Label>
            <Input id={`fallback-${r}`} value={m[r] || ""} spellCheck={false} placeholder="claude-sonnet-5-5" className="h-8 font-mono text-xs"
              onChange={(e) => setM({ ...m, [r]: e.target.value })} />
          </div>
        ))}
      </div>
      <div><Button id="fallback-save" size="sm" variant="outline" onClick={save}>{t("Save")}</Button></div>
    </section>
  )
}
