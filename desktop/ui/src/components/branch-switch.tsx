// A started chat's branch menu: switch its folder to another local branch, keeping uncommitted work in a stash or a
// WIP commit first (chat_tools.rs chat_switch_branch).
import { useCallback, useEffect, useState } from "react"
import { GitBranch } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { toastError } from "@/lib/errors"

export function BranchSwitch({ id, cwd, onChanged }: { id: string; cwd: string; onChanged: () => void }) {
  const [st, setSt] = useState<{ current: string; branches: string[] } | null>(null), [to, setTo] = useState(""), [busy, setBusy] = useState(false)
  const load = useCallback(() => { invoke<{ current: string; branches: string[] }>("chat_branches", { id }).then(setSt, () => setSt(null)) }, [id])
  useEffect(load, [load, cwd])
  if (!st || !st.current) return null
  async function go(keep: "stash" | "wip") {
    setBusy(true)
    try {
      const r = await invoke<{ branch: string; kept: string | null }>("chat_switch_branch", { id, branch: to, keep })
      toast.success(r.kept === "stash" ? t("On {branch}; your changes are in a stash", { branch: r.branch })
        : r.kept === "wip" ? t("On {branch}; your changes are in a WIP commit", { branch: r.branch }) : t("Now on branch {branch}", { branch: r.branch }))
      setTo(""); load(); onChanged()
    } catch (e) { toastError(e, t("Could not switch the branch")) }
    setBusy(false)
  }
  const items = st.branches.map((b) => ({ value: b, label: b }))
  return (
    <div className="mb-2 flex items-center">
      <Select items={items} value={st.current} onValueChange={(v) => { if (v !== st.current) setTo(String(v)) }}>
        <SelectTrigger id="chat-branch-pick" size="sm" aria-label={t("Branch of this chat's folder")} className="h-7 border-transparent bg-transparent text-xs text-muted-foreground dark:bg-transparent">
          <GitBranch className="size-3.5" /><SelectValue />
        </SelectTrigger>
        <SelectContent>{items.map((i) => <SelectItem key={i.value} value={i.value}>{i.label}</SelectItem>)}</SelectContent>
      </Select>
      <Dialog open={!!to} onOpenChange={(o) => { if (!o) setTo("") }}>
        <DialogContent id="switch-dialog" className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{t("Switch to {branch}?", { branch: to })}</DialogTitle>
            <DialogDescription>{t("Uncommitted changes in this folder are kept first. A stash brings them back with git stash pop; a WIP commit stays on {branch}.", { branch: st.current })}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setTo("")}>{t("Cancel")}</Button>
            <Button id="switch-wip" variant="outline" disabled={busy} onClick={() => go("wip")}>{t("Commit as WIP")}</Button>
            <Button id="switch-stash" disabled={busy} onClick={() => go("stash")}>{t("Stash and switch")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
