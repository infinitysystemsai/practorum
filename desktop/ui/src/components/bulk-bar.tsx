import { useState } from "react"
import { Archive, FolderInput, Pin, Trash2, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { t, tn } from "@/lib/i18n"
import { organizeNow } from "@/lib/organize"
import { invoke, type Organize } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { forgetChat } from "@/lib/chat-store"
import { toastError } from "@/lib/errors"
import { runDeleted, UnmergedNote, useUnmerged } from "@/components/delete-run"

export type BulkAction = "pin" | "unpin" | "archive" | "delete" | "move"
type SetOrg = <K extends keyof Organize>(key: K, value: Organize[K]) => Promise<boolean>

/** After an archive: a toast whose Undo takes out of the archive what this action put in (runs by folder, chats by id),
 *  from the list as it is then. An action that archived nothing offers no Undo. */
export function offerUndo(runs: string[], chats: string[], set: SetOrg, onDone: () => void) {
  if (!runs.length && !chats.length) { toast.success(t("Archived")); return }
  toast.success(t("Archived"), { action: { label: t("Undo"), onClick: async () => {
    if (runs.length) await set("archived", organizeNow().archived.filter((s) => !runs.includes(s)))
    for (const id of chats) await invoke("archive_chat", { id, archived: false }).catch((e) => toastError(e, t("Could not restore it")))
    onDone()
  } } })
}

/** Do one action on many rows ("run:<space>" / "chat:<id>"). Returns the errors, one line per row that failed.
 *  Archive skips what is archived already (`archivedChats`: ids). */
export async function bulkAct(action: BulkAction, keys: string[], org: Organize, set: SetOrg, section?: string, archivedChats: string[] = []): Promise<string[]> {
  const runs = keys.filter((k) => k.startsWith("run:")).map((k) => k.slice(4)), chats = keys.filter((k) => k.startsWith("chat:")).map((k) => k.slice(5))
  const errors: string[] = []
  const each = async (list: string[], call: (x: string) => Promise<unknown>) => {
    for (const x of list) { try { await call(x) } catch (e) { errors.push(`${x}: ${e}`) } }
  }
  if (action === "pin") await set("pinned", [...new Set([...org.pinned, ...keys])])
  else if (action === "unpin") await set("pinned", org.pinned.filter((k) => !keys.includes(k)))
  else if (action === "move") await set("sections", org.sections.map((s) => ({ ...s, items: [...s.items.filter((i) => !keys.includes(i)), ...(s.name === section ? keys : [])] })))
  else if (action === "archive") {
    if (runs.length) await set("archived", [...new Set([...org.archived, ...runs])])
    await each(chats.filter((id) => !archivedChats.includes(id)), (id) => invoke("archive_chat", { id, archived: true }))
  } else if (action === "delete") {
    await each(runs, (space) => invoke("delete_run", { space }).then(() => runDeleted(space)))
    await each(chats, (id) => invoke("delete_chat", { id }).then(() => forgetChat(id)))
  }
  return errors
}

/** The bar under a list in select mode: how many are picked and what to do with them. */
export function BulkBar({ id, keys, org, set, onDone, onClear, className, working = [], archivedChats = [] }: {
  id: string; keys: string[]; org: Organize; set: SetOrg; onDone: () => void; onClear: () => void; className?: string
  working?: string[]   // keys of runs still running or paused: archiving them asks first
  archivedChats?: string[]   // ids of the chats archived already
}) {
  const [asking, setAsking] = useState(false), [busy, setBusy] = useState(false), [archAsk, setArchAsk] = useState(false)
  const busyRuns = keys.filter((k) => working.includes(k)).length
  const allPinned = keys.length > 0 && keys.every((k) => org.pinned.includes(k))
  async function act(a: BulkAction, section?: string) {
    setBusy(true)
    const errors = await bulkAct(a, keys, org, set, section, archivedChats)
    setBusy(false); setAsking(false); setArchAsk(false)
    if (errors.length) toast.error(errors.join("\n"))
    else if (a === "archive") offerUndo(keys.filter((k) => k.startsWith("run:") && !org.archived.includes(k.slice(4))).map((k) => k.slice(4)),
      keys.filter((k) => k.startsWith("chat:") && !archivedChats.includes(k.slice(5))).map((k) => k.slice(5)), set, onDone)
    else toast.success(t("Done: {n} items", { n: keys.length }))
    if (a === "delete" || a === "archive") onClear()
    onDone()
  }
  const runs = keys.filter((k) => k.startsWith("run:")).length
  const unmerged = useUnmerged(keys.filter((k) => k.startsWith("run:")).map((k) => k.slice(4)), asking)
  return (
    <div id={id} role="toolbar" aria-label={t("Actions for the selected items")} className={cn("bulk-bar flex flex-wrap items-center gap-1 border-t bg-sidebar p-2", className)}>
      <span className="bulk-count mr-auto px-1 text-xs text-muted-foreground" aria-live="polite">{t("{n} selected", { n: keys.length })}</span>
      <Button size="icon-xs" variant="ghost" className="bulk-pin" disabled={!keys.length || busy} aria-label={allPinned ? t("Unpin") : t("Pin")} title={allPinned ? t("Unpin") : t("Pin")}
        onClick={() => act(allPinned ? "unpin" : "pin")}><Pin /></Button>
      <Button size="icon-xs" variant="ghost" className="bulk-archive" disabled={!keys.length || busy} aria-label={t("Archive")} title={t("Archive")} onClick={() => (busyRuns ? setArchAsk(true) : act("archive"))}><Archive /></Button>
      <DropdownMenu>
        <DropdownMenuTrigger render={<Button size="icon-xs" variant="ghost" className="bulk-move" disabled={!keys.length || busy || !org.sections.length}
          aria-label={t("Move to section")} title={t("Move to section")}><FolderInput /></Button>} />
        <DropdownMenuContent className="w-48">
          <DropdownMenuGroup>
            <DropdownMenuLabel>{t("Move to section")}</DropdownMenuLabel>
            {org.sections.map((s) => <DropdownMenuItem key={s.name} className="bulk-section" data-section={s.name} onClick={() => act("move", s.name)}>{s.name}</DropdownMenuItem>)}
          </DropdownMenuGroup>
        </DropdownMenuContent>
      </DropdownMenu>
      <Button size="icon-xs" variant="ghost" className="bulk-delete" disabled={!keys.length || busy} aria-label={t("Delete")} title={t("Delete")} onClick={() => setAsking(true)}><Trash2 /></Button>
      <Button size="icon-xs" variant="ghost" className="bulk-close" aria-label={t("Stop selecting")} title={t("Stop selecting")} onClick={onClear}><X /></Button>
      <ConfirmDialog id={id + "-archive"} open={archAsk} busy={busy} onCancel={() => setArchAsk(false)} onConfirm={() => act("archive")}
        title={t("Archive {n} items?", { n: keys.length })} confirm={t("Archive")}
        description={tn(busyRuns, "{n} of them is still working: archiving hides it from the list but does not stop it.", "{n} of them are still working: archiving hides them from the list but does not stop them.")} />
      <ConfirmDialog id={id + "-confirm"} open={asking} busy={busy || unmerged === null} destructive onCancel={() => setAsking(false)} onConfirm={() => act("delete")}
        title={t("Delete {n} items?", { n: keys.length })} confirm={t("Delete")}
        description={runs ? t("Runs go to the Trash with their build worktrees, and their work branches are deleted; a working run is refused. Chats go to the Trash. What they cost stays in Stats.")
          : t("Chats go to the Trash, and their own worktrees are removed unless they have uncommitted changes. What they cost stays in Stats.")}>
        <UnmergedNote branches={unmerged} />
      </ConfirmDialog>
    </div>
  )
}
