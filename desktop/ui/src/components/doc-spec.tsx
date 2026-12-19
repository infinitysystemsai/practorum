import { useState } from "react"
import { FileOutput } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"

/** A document spec (report.pdf.json, memo.docx.json, data.xlsx.json): the core makes the real file beside it
 *  (gen_docs.rs), asking first when that file is there already; then it opens. */
export const DOC_SPEC = /\.(pdf|docx|xlsx)\.json$/i

export function DocSpecBar({ id, root, path, onMade }: { id?: string; root: string; path: string; onMade: (path: string) => void }) {
  const [busy, setBusy] = useState(false), [replace, setReplace] = useState("")
  const out = path.replace(/\.json$/i, ""), name = out.split("/").pop() || out
  const make = (overwrite = false) => {
    setBusy(true); setReplace("")
    invoke<string>("make_document", { root, path, overwrite }).then((made) => {
      toast.success(t("Made {name}", { name: made.split("/").pop() || made })); onMade(made)
    }, (e) => {
      const s = String(e)
      if (s.startsWith("exists:")) setReplace(s.slice(7))
      else toast.error(t("Could not make the document"), { description: s })
    }).finally(() => setBusy(false))
  }
  return (
    <div id={id} className="flex shrink-0 items-center gap-2 border-b bg-muted/40 px-2 py-1.5">
      <span className="min-w-0 flex-1 text-muted-foreground">{t("This file describes a document.")}</span>
      <Button id={id ? "doc-make" : undefined} size="xs" disabled={busy} onClick={() => make()}><FileOutput />{t("Make {name}", { name })}</Button>
      <ConfirmDialog id="doc-replace" open={!!replace} title={t("Replace {name}?", { name })} description={t("{path} is there already. Making the document again replaces it.", { path: replace })}
        confirm={t("Replace")} destructive onConfirm={() => make(true)} onCancel={() => setReplace("")} />
    </div>
  )
}
