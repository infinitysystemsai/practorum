import { useEffect, useState } from "react"
import { GitFork } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { errorText } from "@/lib/errors"

/** chat_tree.rs: a chat and the chats forked from it; `at` is the message the fork branches off after. */
type Node = { id: string; title?: string; at?: number | null; archived?: boolean; children: Node[] }

/** A chat's fork family as a tree (forks and the copies a rewind keeps): open any of them, or fork from one. */
export function SessionTree({ id, open, onOpenChange, onOpen }: { id: string; open: boolean; onOpenChange: (o: boolean) => void; onOpen: (id: string) => void }) {
  const [tree, setTree] = useState<Node | null>(null)
  useEffect(() => {
    if (!open) return
    setTree(null)
    invoke<Node>("chat_tree", { id }).then(setTree, (e) => { toast.error(t("Could not read the tree of forks: {error}", { error: errorText(e) })); onOpenChange(false) })
  }, [open, id, onOpenChange])
  const go = (to: string) => { onOpenChange(false); onOpen(to) }
  const fork = async (from: string) => {
    try { const nid = await invoke<string>("fork_chat", { id: from }); toast.success(t("Forked into a new chat")); go(nid) }
    catch (e) { toast.error(t("Could not fork: {error}", { error: errorText(e) })) }
  }
  const row = (n: Node) => (
    <li key={n.id} data-node={n.id} className="flex flex-col">
      <div className="flex items-center gap-2 rounded-md px-2 py-1 hover:bg-muted">
        <span className="min-w-0 flex-1 truncate text-sm">
          <span className={n.id === id ? "font-medium" : undefined}>{n.title || t("Chat")}</span>
          {n.id === id && <span className="ml-2 rounded-sm border px-1.5 text-meta text-muted-foreground">{t("This chat")}</span>}
          {n.archived && <span className="ml-2 rounded-sm border px-1.5 text-meta text-muted-foreground">{t("Archived")}</span>}
          {n.at != null && <span className="ml-2 text-xs text-muted-foreground">{t("from message {n}", { n: n.at })}</span>}
        </span>
        <Button size="xs" variant="ghost" className="tree-open" disabled={n.id === id} onClick={() => go(n.id)}>{t("Open")}</Button>
        <Button size="xs" variant="ghost" className="tree-fork" onClick={() => fork(n.id)}><GitFork />{t("Fork")}</Button>
      </div>
      {n.children.length > 0 && <ul className="ml-4 border-l pl-2">{n.children.map(row)}</ul>}
    </li>
  )
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="session-tree" className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("Tree of forks")}</DialogTitle>
          <DialogDescription>{t("This chat, the chat it was forked from and the chats forked from them. A rewind keeps what it drops as an archived branch.")}</DialogDescription>
        </DialogHeader>
        {tree ? <ul className="max-h-96 overflow-y-auto">{row(tree)}</ul> : <p className="text-sm text-muted-foreground">{t("Loading…")}</p>}
      </DialogContent>
    </Dialog>
  )
}
