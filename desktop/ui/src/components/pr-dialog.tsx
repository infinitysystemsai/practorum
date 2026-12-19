// "Open a pull request…" from the changes sheet: the base to merge into (another open PR's branch stacks this one on it),
// and a title and body the user writes or has an agent draft (empty title: gh fills them from the commits).
import { useEffect, useState } from "react"
import { GitPullRequestArrow, Loader2, Sparkles } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Switch } from "@/components/ui/switch"
import { Textarea } from "@/components/ui/textarea"
import { invoke } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { SecretStopDialog, secretStop } from "@/components/secret-stop"
import { toastError } from "@/lib/errors"

type Bases = { prs: { number: number; title: string; head: string }[]; branches: string[]; default: string | null }

export function OpenPrDialog({ open, onOpenChange, cwd, engine, model, onOpened, onCreate }: {
  open: boolean; onOpenChange: (o: boolean) => void; cwd: string; engine?: string; model?: string; onOpened: (url: string) => void
  onCreate?: (base: string, draft: boolean) => Promise<void>   // a run opens its own PR (its text comes from the run): only the base and draft
}) {
  const [bases, setBases] = useState<Bases | null>(null), [base, setBase] = useState(""), [draft, setDraft] = useState(false), [busy, setBusy] = useState("")
  const [title, setTitle] = useState(""), [body, setBody] = useState(""), [stop, setStop] = useState(""), [basesFailed, setBasesFailed] = useState(false)
  useEffect(() => {
    if (!open) return
    setBasesFailed(false)
    invoke<Bases>("git_pr_bases", { cwd }).then((b) => { setBases(b); setBase(b.default || b.branches[0] || "") }, (e) => { setBasesFailed(true); toastError(e, t("Could not read it")) })
  }, [open, cwd])
  // the default branch first, then open PRs to stack on, then the other local branches
  const items = bases ? [...(bases.default ? [{ value: bases.default, label: bases.default }] : []),
    ...bases.prs.map((p) => ({ value: p.head, label: `#${p.number} ${p.title} (${p.head})` })),
    ...bases.branches.filter((b) => b !== bases.default && !bases.prs.some((p) => p.head === b)).map((b) => ({ value: b, label: b }))] : []
  async function create(allowSecrets?: string) {
    setBusy("create")
    try {
      if (onCreate) await onCreate(base, draft); else onOpened(await invoke<string>("git_pr", { cwd, draft, base, title, body, allowSecrets }))
      onOpenChange(false); setTitle(""); setBody(""); setStop("")
    } catch (e) { const what = secretStop(e); if (what) setStop(what); else { setStop(""); toastError(e, t("Could not open the pull request")) } }
    setBusy("")
  }
  async function write() {
    setBusy("draft")
    try { const r = await invoke<{ title: string; body: string }>("git_draft_text", { cwd, kind: "pr", engine, model }); setTitle(r.title); setBody(r.body) }
    catch (e) { toastError(e, t("Could not write the text")) }
    setBusy("")
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="pr-dialog" className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("Open a pull request")}</DialogTitle>
          <DialogDescription>{t("Pick the branch it merges into. Pick another open pull request's branch to stack this one on it.")}</DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="pr-base">{t("Merge into")}</Label>
          <Select items={items} value={base} onValueChange={(v) => setBase(String(v))}>
            <SelectTrigger id="pr-base" className="w-full"><SelectValue placeholder={basesFailed ? t("Could not read the branches") : t("Loading…")} /></SelectTrigger>
            <SelectContent>{items.map((i) => <SelectItem key={i.value} value={i.value}>{i.label}</SelectItem>)}</SelectContent>
          </Select>
        </div>
        {!onCreate && <div className="flex flex-col gap-1.5">
          <div className="flex items-center justify-between"><Label htmlFor="pr-title">{t("Title")}</Label>
            {engine && <Button id="pr-draft-text" size="xs" variant="ghost" disabled={!!busy} onClick={write}>{busy === "draft" ? <Loader2 className="animate-spin" /> : <Sparkles />}{t("Draft with an agent")}</Button>}</div>
          <Input id="pr-title" value={title} onChange={(e) => setTitle(e.target.value)} placeholder={t("Empty: taken from the commits")} />
          <Label htmlFor="pr-body" className="sr-only">{t("Description")}</Label>
          <Textarea id="pr-body" value={body} onChange={(e) => setBody(e.target.value)} placeholder={t("Description (markdown)")} className="min-h-28" />
        </div>}
        <label className="flex items-center justify-between gap-2 text-sm">{t("Draft: not ready for review yet")}<Switch id="pr-draft-switch" checked={draft} onCheckedChange={setDraft} /></label>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
          <Button id="pr-create" disabled={!!busy || !base} onClick={() => create()}>{busy === "create" ? <Loader2 className="animate-spin" /> : <GitPullRequestArrow />}{t("Create PR")}</Button>
        </DialogFooter>
      </DialogContent>
      <SecretStopDialog what={stop} onCancel={() => setStop("")} onGo={(reason) => create(reason)} />
    </Dialog>
  )
}
