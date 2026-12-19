import { useCallback, useEffect, useState } from "react"
import { Pencil, Plus, Trash2 } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { useConfirm } from "@/components/confirm-dialog"
import { Input } from "@/components/ui/input"
import { Textarea } from "@/components/ui/textarea"
import { invoke } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { toastError } from "@/lib/errors"

type Doc = { text: string; sha: string }
type Files = { state: Doc; skills: (Doc & { name: string })[] }
// the file open in the editor: its path in the automation's folder and the sha256 the edit started from
type Edit = { path: string; text: string; sha: string; isNew?: boolean }

const EMPTY_SHA = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"   // sha256 of "": a file not there yet

/** An automation's skills (`skills/*.md`) and saved state (`state.json`), edited in place. Each save names the
 *  sha256 the edit started from, so the engine refuses it when a run wrote to the file meanwhile. */
export function AutomationFiles({ name, home }: { name: string; home?: string }) {
  const [files, setFiles] = useState<Files | null>(null), [edit, setEdit] = useState<Edit | null>(null), [skill, setSkill] = useState("")
  const [ask, askDialog] = useConfirm("auto-skill-remove-confirm")
  const load = useCallback(() => { invoke<Files>("automation_files", { name, homeOverride: home }).then(setFiles, () => setFiles(null)) }, [name, home])
  useEffect(() => { setEdit(null); load() }, [load])
  if (!files) return null
  const save = (e: Edit, remove = false) => invoke("automation_file_set", { name, path: e.path, text: remove ? "" : e.text, expect: e.sha, delete: remove, homeOverride: home })
    .then(() => { setEdit((cur) => cur?.path === e.path ? null : cur); load(); toast.success(remove ? t("Removed {name}", { name: e.path }) : t("Saved {name}", { name: e.path })) }, (err) => toastError(err, remove ? t("Could not remove it") : t("Could not save it")))
  const newName = skill.trim().replace(/\.md$/, "") + ".md"
  const editor = edit && (
    <div className="flex flex-col gap-1.5">
      <Textarea id="auto-file-text" value={edit.text} onChange={(e) => setEdit({ ...edit, text: e.target.value })} className="min-h-32 font-mono text-xs" aria-label={edit.path} />
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={() => setEdit(null)}>{t("Cancel")}</Button>
        <Button id="auto-file-save" size="sm" onClick={() => save(edit)}>{t("Save")}</Button>
      </div>
    </div>)
  return (
    <div id="auto-files" className="flex flex-col gap-3">
      {askDialog}
      <div className="flex flex-col gap-1.5">
        <span className="text-sm font-medium">{t("Skills")}</span>
        {files.skills.map((s) => (
          <div key={s.name} className="auto-skill flex flex-col gap-1.5" data-name={s.name}>
            <span className="flex items-center gap-1 font-mono text-xs">{s.name}
              <Button className="auto-skill-edit ml-auto" size="xs" variant="ghost" onClick={() => setEdit({ path: "skills/" + s.name, text: s.text, sha: s.sha })}><Pencil />{t("Edit")}</Button>
              <Button className="auto-skill-remove" size="icon-xs" variant="ghost" aria-label={t("Remove {name}", { name: s.name })} onClick={() => ask({ title: t("Remove {name}?", { name: s.name }), confirm: t("Remove"), description: t("The skill file is deleted from the automation. This cannot be undone."),
                run: () => save({ path: "skills/" + s.name, text: "", sha: s.sha }, true) })}><Trash2 /></Button></span>
            {edit?.path === "skills/" + s.name && editor}
          </div>))}
        {edit?.isNew ? editor : <div className="flex items-center gap-2">
          <Input id="auto-skill-name" value={skill} onChange={(e) => setSkill(e.target.value)} placeholder="deploy" aria-label={t("New skill name")} spellCheck={false} className="h-7 font-mono text-xs" />
          <Button id="auto-skill-add" size="sm" variant="outline" disabled={!skill.trim()} onClick={() => setEdit({ path: "skills/" + newName, text: `# ${skill.trim()}\n`, sha: EMPTY_SHA, isNew: true })}><Plus />{t("Add skill")}</Button>
        </div>}
        <p className="text-xs text-muted-foreground">{t("Each run gets these files in its brief, as information it may use.")}</p>
      </div>
      <div className="flex flex-col gap-1.5">
        <span className="flex items-center justify-between text-sm font-medium">{t("Saved state")}
          {edit?.path !== "state.json" && <Button id="auto-state-edit" size="xs" variant="ghost" onClick={() => setEdit({ path: "state.json", text: files.state.text, sha: files.state.sha })}><Pencil />{t("Edit")}</Button>}</span>
        {edit?.path === "state.json" ? editor
          : files.state.text ? <pre id="auto-state" className="max-h-32 overflow-auto rounded-md border bg-muted/40 p-2 font-mono text-xs whitespace-pre-wrap">{files.state.text}</pre>
          : <p className="text-xs text-muted-foreground">{t("None. Runs can save JSON here for the next run; empty it to clear it.")}</p>}
      </div>
    </div>
  )
}
