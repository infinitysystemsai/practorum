import { useEffect, useState } from "react"
import { Waypoints } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Textarea } from "@/components/ui/textarea"
import { invoke } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { errorText } from "@/lib/errors"

/** Make a chat a track's orchestrator: a name and a goal, then the core says yes (the track opens) or why not. */
export function ToTrack({ open, onOpenChange, chat, title }: { open: boolean; onOpenChange: (o: boolean) => void; chat: string; title: string }) {
  const [name, setName] = useState(""), [goal, setGoal] = useState(""), [err, setErr] = useState(""), [busy, setBusy] = useState(false)
  useEffect(() => { if (open) { setName(title.slice(0, 80)); setGoal(""); setErr("") } }, [open, title])
  async function make() {
    if (!name.trim() || !goal.trim()) { setErr(t("Give it a name and a goal.")); return }
    setBusy(true); setErr("")
    try {
      const w = await invoke<{ id: string }>("track_from_chat", { chat, name: name.trim(), goal: goal.trim() })
      onOpenChange(false)
      dispatchEvent(new CustomEvent("practorum:open-track", { detail: w.id }))
    } catch (e) { setErr(errorText(e)) }
    setBusy(false)
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="ws-from-chat" className="gap-4 sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("Make this chat a track")}</DialogTitle>
          <DialogDescription>{t("This chat becomes the lead agent: from now on it reads only, and starts runs and chats toward the goal through its track tools.")}</DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="ws-from-chat-name">{t("Name")}</Label>
          <Input id="ws-from-chat-name" value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="ws-from-chat-goal">{t("Goal")}</Label>
          <Textarea id="ws-from-chat-goal" value={goal} className="min-h-24" onChange={(e) => setGoal(e.target.value)} placeholder={t("What should get done, and how you will know it is done")} />
        </div>
        {err && <p id="ws-from-chat-err" role="alert" className="text-sm text-destructive">{err}</p>}
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
          <Button id="ws-from-chat-create" disabled={busy} onClick={make}><Waypoints />{t("Make it a track")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
