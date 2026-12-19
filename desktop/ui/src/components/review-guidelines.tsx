// A project's review guidelines: learned from its past review comments by a read-only agent call, edited by the
// user, saved in the app's state. The reviewer's walkthrough and the code review CI workflow follow them.
import { useEffect, useState } from "react"
import { Loader2, Sparkles } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Textarea } from "@/components/ui/textarea"
import { invoke } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { toastError } from "@/lib/errors"

export function GuidelinesDialog({ open, onOpenChange, repo, engine, model, home }: {
  open: boolean; onOpenChange: (o: boolean) => void; repo: string; engine: string; model: string; home: string
}) {
  const [text, setText] = useState(""), [busy, setBusy] = useState("")
  useEffect(() => { if (open) invoke<string>("pr_guidelines", { repo }).then(setText, (e) => toastError(e, t("Could not read it"))) }, [open, repo])
  async function learn() {
    setBusy("learn")
    try { setText((await invoke<{ guidelines: string }>("pr_learn_guidelines", { repo, engine, model, homeOverride: home })).guidelines) }
    catch (e) { toastError(e, t("Could not write the text")) }
    setBusy("")
  }
  async function save() {
    setBusy("save")
    try { await invoke("pr_guidelines", { repo, text }); toast.success(t("Review guidelines saved")); onOpenChange(false) } catch (e) { toastError(e, t("Could not save it")) }
    setBusy("")
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="guidelines-dialog" className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("Review guidelines")}</DialogTitle>
          <DialogDescription>{t("The reviewer follows them in guided tours, and the Code review workflow commits them as .github/review-guidelines.md. Learn drafts them from this repo's recent review comments; nothing is saved until you click Save.")}</DialogDescription>
        </DialogHeader>
        <Textarea id="guidelines-text" value={text} onChange={(e) => setText(e.target.value)} maxLength={4000} className="min-h-48 font-mono text-xs"
          aria-label={t("Review guidelines")} placeholder={t("- Add a test for each fix.")} />
        <DialogFooter className="sm:justify-between">
          <Button id="guidelines-learn" variant="outline" disabled={!!busy} onClick={learn} title={t("A read-only agent reads the recent review comments by people and drafts guidelines")}>
            {busy === "learn" ? <Loader2 className="animate-spin" /> : <Sparkles />}{t("Learn from past comments")}</Button>
          <div className="flex gap-2">
            <Button variant="outline" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
            <Button id="guidelines-save" disabled={!!busy} onClick={save}>{t("Save")}</Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
