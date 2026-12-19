import { useRef, useState } from "react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { t } from "@/lib/i18n"

// How the app asks before an action, one rule everywhere: a removal, or anything else that cannot be undone (a delete,
// an export over files, a rejected plan), asks in this dialog; what can be undone happens at once, with Undo in its
// toast (archive, mark done, clear the box, discard drafts); stopping work that runs (a turn, a run) asks by its own
// Stop button and a second Esc (Settings › Ask before stopping a turn or a run).

/** Ask before an action that removes or changes something: Cancel, or the action's own button. Return presses the action
 *  when it is safe; for a destructive one Cancel has the focus and the default look. */
export function ConfirmDialog({ id, open, title, description, confirm, destructive, busy, onConfirm, onCancel, children }: {
  id: string; open: boolean; title: string; description?: string; confirm: string; destructive?: boolean; busy?: boolean
  onConfirm: () => void; onCancel: () => void; children?: React.ReactNode
}) {
  const no = useRef<HTMLButtonElement>(null), yes = useRef<HTMLButtonElement>(null)
  return (
    <Dialog open={open} onOpenChange={(o) => { if (!o) onCancel() }}>
      <DialogContent id={id} className="sm:max-w-md" initialFocus={destructive ? no : yes}>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          {description && <DialogDescription>{description}</DialogDescription>}
        </DialogHeader>
        {children}
        <DialogFooter>
          <Button ref={no} id={id + "-no"} variant={destructive ? "default" : "outline"} onClick={onCancel}>{t("Cancel")}</Button>
          {/* outlined red: the tinted destructive button lacks contrast on a dialog's background */}
          <Button ref={yes} id={id + "-yes"} variant={destructive ? "outline" : "default"} disabled={busy} onClick={onConfirm}
            className={destructive ? "border-destructive/60 text-destructive hover:bg-destructive/10 hover:text-destructive" : undefined}>{confirm}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

type Ask = { title: string; description?: string; confirm: string; run: () => unknown }
/** A removal asked first, naming what goes: `ask({ title, description, confirm, run })` opens the dialog, which is
 *  `dialog` (render it once). */
export function useConfirm(id: string) {
  const [q, setQ] = useState<Ask | null>(null)
  const dialog = <ConfirmDialog id={id} open={!!q} destructive title={q?.title || ""} description={q?.description} confirm={q?.confirm || ""}
    onCancel={() => setQ(null)} onConfirm={() => { const run = q?.run; setQ(null); run?.() }} />
  return [setQ, dialog] as const
}
