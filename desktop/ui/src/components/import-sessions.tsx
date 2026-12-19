import { useEffect, useState } from "react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { locale, t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { errorText } from "@/lib/errors"

/** chat_import.rs / practorum/sessions.py: one session a CLI stored; `chat` once it was imported. */
type Session = { path: string; session_id: string; cwd: string; prompt: string; date: string; chat?: string }
type Kind = "claude-code" | "codex"
const KINDS: [Kind, string][] = [["claude-code", "Claude Code"], ["codex", "Codex"]]

/** The sessions the claude and codex CLIs keep on this Mac, to continue one as a chat. Opened by `practorum:import-sessions`. */
export function ImportSessions({ home }: { home: string }) {
  const [open, setOpen] = useState(false), [kind, setKind] = useState<Kind>("claude-code"), [filter, setFilter] = useState("")
  const [list, setList] = useState<Session[] | null>(null), [busy, setBusy] = useState("")
  useEffect(() => {
    const h = () => setOpen(true)
    addEventListener("practorum:import-sessions", h); return () => removeEventListener("practorum:import-sessions", h)
  }, [])
  useEffect(() => {
    if (!open) return
    setList(null)
    invoke<Session[]>("list_cli_sessions", { kind, homeOverride: home }).then(setList, (e) => { setList([]); toast.error(t("Could not list the sessions: {error}", { error: errorText(e) })) })
  }, [open, kind, home])
  const take = async (s: Session) => {
    setBusy(s.path)
    try {
      const id = await invoke<string>("import_cli_session", { kind, path: s.path, homeOverride: home })
      setOpen(false)
      dispatchEvent(new CustomEvent("practorum:open-chat", { detail: id }))
      if (!s.chat) toast.success(t("Imported as a chat: your next message continues the session in a copy"))
    } catch (e) { toast.error(t("Could not import the session: {error}", { error: errorText(e) })) } finally { setBusy("") }
  }
  const q = filter.trim().toLowerCase()
  const shown = (list || []).filter((s) => !q || (s.prompt + " " + s.cwd).toLowerCase().includes(q))
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent id="import-sessions" className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t("Import a CLI session")}</DialogTitle>
          <DialogDescription>{t("Sessions you had in the terminal, newest first. The chat goes on from where the session ended; the session itself stays as it was.")}</DialogDescription>
        </DialogHeader>
        <div className="flex items-center gap-2">
          <div role="group" aria-label={t("Agent CLI")} className="flex gap-1">
            {KINDS.map(([k, label]) => (
              <Button key={k} size="sm" variant={kind === k ? "secondary" : "ghost"} data-kind={k} aria-pressed={kind === k} onClick={() => setKind(k)}>{label}</Button>
            ))}
          </div>
          <Input id="import-filter" value={filter} onChange={(e) => setFilter(e.target.value)} placeholder={t("Filter by prompt or folder")} aria-label={t("Filter by prompt or folder")} className="h-8 flex-1" />
        </div>
        <ul className="flex max-h-96 flex-col overflow-y-auto">
          {list === null && <li className="px-2 py-3 text-sm text-muted-foreground">{t("Loading…")}</li>}
          {list && !shown.length && <li className="px-2 py-3 text-sm text-muted-foreground">{list.length ? t("No session matches.") : t("No sessions found for this CLI.")}</li>}
          {shown.map((s) => (
            <li key={s.path} data-session={s.session_id} className="flex items-center gap-3 rounded-md px-2 py-2 hover:bg-muted">
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-sm" title={s.prompt}>{s.prompt}</span>
                <span className="truncate text-xs text-muted-foreground" title={s.cwd}>{s.cwd || t("no folder")} · {new Date(s.date).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" })}</span>
              </span>
              <Button size="xs" variant="outline" className="session-import" disabled={!!busy} onClick={() => take(s)}>{s.chat ? t("Open") : t("Import")}</Button>
            </li>
          ))}
        </ul>
      </DialogContent>
    </Dialog>
  )
}
