import { useCallback, useEffect, useState } from "react"
import { FolderOpen, Plus, Trash2 } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { shownPath, splitPath } from "@/lib/format"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { toastError, errorText } from "@/lib/errors"

// list_hooks (src-tauri/src/hooks.rs); keep EVENTS in step with HOOK_EVENTS in practorum/permissions.py
type Hook = { event: string; matcher: string; command: string }
type CliFile = { file: string; hooks: Hook[] }
type Hooks = { own: Hook[]; user: CliFile; project: CliFile | null }
const EVENTS = ["PreToolUse", "PostToolUse", "UserPromptSubmit", "Notification", "Stop", "SubagentStop", "PreCompact", "SessionStart", "SessionEnd"]
const EVENT_TOOL = "Bash"   // a tool name, not text to translate
const same = (a: Hook[], b: Hook[]) => JSON.stringify(a.map((h) => [h.event, h.matcher.trim(), h.command.trim()])) === JSON.stringify(b.map((h) => [h.event, h.matcher, h.command]))

function CliHooks({ id, title, f }: { id: string; title: string; f: CliFile }) {
  const [dir, name] = splitPath(f.file)
  return (
    <div id={id} className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <h3 className="text-title font-medium">{t(title)}</h3>
        <code className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground" title={shownPath(f.file)}>{shownPath(f.file)}</code>
        <Button size="xs" variant="ghost" aria-label={t("Show {file} in Finder", { file: f.file })}
          onClick={() => invoke("reveal_file", { root: dir, path: name }).catch((e) => toastError(e, t("Could not open it")))}><FolderOpen /></Button>
      </div>
      {f.hooks.length === 0 ? <p className="text-xs text-muted-foreground">{t("No hooks in this file.")}</p> : (
        <ul className="flex flex-col rounded-lg border" aria-label={t(title)}>
          {f.hooks.map((h, i) => (
            <li key={i} className="hook-row flex items-center gap-3 border-b px-4 py-2 text-xs last:border-0">
              <span className="w-32 shrink-0 font-medium">{h.event}</span>
              <code className="w-24 shrink-0 truncate font-mono" title={h.matcher}>{h.matcher || "*"}</code>
              <code className="min-w-0 flex-1 truncate font-mono" title={h.command}>{h.command}</code>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

/** Settings › Permissions › Hooks: Claude Code's own hooks (read only) and the app's own, passed to Claude Code builds and chats. */
export function HooksSettings({ repo }: { repo: string }) {
  const [data, setData] = useState<Hooks | null>(null), [own, setOwn] = useState<Hook[]>([]), [error, setError] = useState("")
  const load = useCallback(() => {
    invoke<Hooks>("list_hooks", { repo: repo || null }).then((v) => { if (v) { setData(v); setOwn(v.own || []) } }, (e) => toastError(e, t("Could not read it")))
  }, [repo])
  useEffect(load, [load])
  const edit = (i: number, p: Partial<Hook>) => { setOwn(own.map((h, j) => j === i ? { ...h, ...p } : h)); setError("") }
  async function save() {
    try { const saved = await invoke<Hook[]>("save_hooks", { hooks: own }); setData(data && { ...data, own: saved }); setOwn(saved); setError(""); toast.success(t("Hooks saved")) }
    catch (e) { setError(errorText(e)) }
  }
  if (!data) return null
  return (
    <section id="hooks" aria-labelledby="hooks-title" className="flex flex-col gap-4">
      <div>
        <h2 id="hooks-title" className="text-title font-medium">{t("Hooks")}</h2>
        <p className="mt-1 text-sm text-muted-foreground">{t("Commands Claude Code runs at an event, such as before a tool call. Your hooks below apply to Claude Code builds and chats; in a folder you do not trust, its own hooks never load. Codex has no hooks.")}</p>
      </div>
      <CliHooks id="hooks-user" title="Claude Code, your settings (read only)" f={data.user} />
      {data.project && <CliHooks id="hooks-project" title="Claude Code, this project (read only)" f={data.project} />}
      <div className="flex flex-col gap-2">
        <h3 className="text-title font-medium">{t("Hooks of this app")}</h3>
        {own.length === 0 && <p className="text-xs text-muted-foreground">{t("None yet.")}</p>}
        {own.map((h, i) => (
          <div key={i} className="own-hook flex items-center gap-2">
            <Select value={h.event} onValueChange={(v) => v && edit(i, { event: v })}>
              <SelectTrigger className="hook-event w-40" aria-label={t("Event")}><SelectValue /></SelectTrigger>
              <SelectContent>{EVENTS.map((e) => <SelectItem key={e} value={e}>{e}</SelectItem>)}</SelectContent>
            </Select>
            <Input className="hook-matcher h-8 w-28 font-mono text-xs" value={h.matcher} placeholder={EVENT_TOOL} spellCheck={false} aria-label={t("Matcher (a tool name, empty for all)")}
              onChange={(e) => edit(i, { matcher: e.target.value })} />
            <Input className="hook-command h-8 min-w-0 flex-1 font-mono text-xs" value={h.command} placeholder="/usr/local/bin/check" spellCheck={false} aria-label={t("Command")}
              aria-invalid={!!error || undefined} onChange={(e) => edit(i, { command: e.target.value })} />
            <Button size="icon-xs" variant="ghost" className="hook-remove" aria-label={t("Remove this hook")} onClick={() => { setOwn(own.filter((_, j) => j !== i)); setError("") }}><Trash2 /></Button>
          </div>
        ))}
        {error && <p id="hooks-error" role="alert" className="text-xs text-destructive">{error}</p>}
        <div className="flex gap-2">
          <Button id="hook-add" size="sm" variant="outline" onClick={() => setOwn([...own, { event: "PreToolUse", matcher: "", command: "" }])}><Plus />{t("Add hook")}</Button>
          <Button id="hooks-save" size="sm" disabled={same(own, data.own)} onClick={save}>{t("Save")}</Button>
        </div>
      </div>
    </section>
  )
}
