import { useEffect, useState } from "react"
import { toast } from "sonner"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { toastError } from "@/lib/errors"
import { t, tn } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"

/** Tells the app a run is gone: it reloads the list and leaves the run if it is open. */
export const runDeleted = (space: string) => dispatchEvent(new CustomEvent("practorum:run-deleted", { detail: space }))

/** The work branches of `spaces` that are merged nowhere (deleting those runs loses their work), asked while `open`;
 *  null until known. */
export function useUnmerged(spaces: string[], open: boolean): string[] | null {
  const key = spaces.join("\n"), [got, setGot] = useState<{ key: string; list: string[] } | null>(null)
  useEffect(() => {
    if (!open || !key) return
    let live = true
    Promise.all(key.split("\n").map((space) => invoke<string[] | null>("run_unmerged", { space }).then((l) => l || [], () => [] as string[])))
      .then((l) => { if (live) setGot({ key, list: l.flat() }) })
    return () => { live = false }
  }, [key, open])
  return !key ? [] : got?.key === key ? got.list : null
}

/** Under a delete question: the branches whose work would be lost. */
export function UnmergedNote({ branches }: { branches: string[] | null }) {
  if (!branches?.length) return null
  return (
    <div className="delete-unmerged rounded-md border border-destructive/40 bg-destructive/5 p-2 text-sm" role="alert">
      <p className="font-medium">{tn(branches.length, "This branch holds work that is not merged. It is deleted with the run:",
        "These branches hold work that is not merged. They are deleted with their runs:")}</p>
      <ul className="mt-1 flex flex-col gap-0.5 font-mono text-xs">{branches.map((b) => <li key={b}>{b}</li>)}</ul>
    </div>
  )
}

/** Delete one run after asking: its folder goes to the Trash, its work branches go, and the question names the
 *  unmerged ones first. */
export function DeleteRunDialog({ space, name, onClose }: { space: string | null; name: string; onClose: () => void }) {
  const branches = useUnmerged(space ? [space] : [], !!space), [busy, setBusy] = useState(false)
  async function del() {
    if (!space) return
    setBusy(true)
    try { await invoke("delete_run", { space }); toast.success(t("Run moved to the Trash")); runDeleted(space); onClose() }
    catch (e) { toastError(e, t("Could not delete it")) }
    finally { setBusy(false) }
  }
  return (
    <ConfirmDialog id="run-delete" open={!!space} destructive busy={busy || branches === null} title={t("Delete {name}?", { name })} confirm={t("Delete")}
      description={t("Its folder and build worktrees go to the Trash, where you can put them back. Its work branches are deleted. What it cost stays in Stats.")}
      onCancel={onClose} onConfirm={del}>
      <UnmergedNote branches={branches} />
    </ConfirmDialog>
  )
}
