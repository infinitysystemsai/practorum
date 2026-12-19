import { useEffect, useState } from "react"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Switch } from "@/components/ui/switch"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { toastError } from "@/lib/errors"

type Conn = { name: string; on: boolean }

/** The connectors one chat uses (chat_connectors in src-tauri/src/connectors.rs): it can turn one off for itself. */
export function ChatConnectorsDialog({ id, open, onOpenChange }: { id: string; open: boolean; onOpenChange: (o: boolean) => void }) {
  const [list, setList] = useState<Conn[] | null>(null)
  useEffect(() => { if (open) invoke<Conn[]>("chat_connectors", { id }).then((l) => setList(l || []), (e) => toastError(e, t("Could not read it"))) }, [open, id])
  async function flip(name: string, on: boolean) {
    try { await invoke("set_chat_connector", { id, name, on }); setList((l) => (l || []).map((c) => c.name === name ? { ...c, on } : c)) }
    catch (e) { toastError(e, t("Could not change it")) }
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="chat-connectors" className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("Connectors for this chat")}</DialogTitle>
          <DialogDescription>{t("From the next message. A connector that is off in Settings stays off, and sign-ins stay as they are.")}</DialogDescription>
        </DialogHeader>
        {list?.length === 0 && <p className="text-sm text-muted-foreground">{t("No connector is on in Settings.")}</p>}
        {!!list?.length && (
          <ul className="flex flex-col rounded-lg border">
            {list.map((c) => (
              <li key={c.name} data-name={c.name} className="flex items-center justify-between gap-3 border-b px-3 py-2 last:border-0">
                <span className="truncate text-sm">{c.name}</span>
                <Switch aria-label={t("Use {name} in this chat", { name: c.name })} checked={c.on} onCheckedChange={(v) => flip(c.name, v)} />
              </li>
            ))}
          </ul>
        )}
      </DialogContent>
    </Dialog>
  )
}
