import { useCallback, useEffect, useState } from "react"
import { FolderGit2, GitBranch, LayoutTemplate, Plus, RefreshCw, Star, Trash2 } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Textarea } from "@/components/ui/textarea"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { OpenIn } from "@/components/open-in"
import { age, base } from "@/lib/format"
import { t, tn } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { Row, Section } from "@/views/settings-view"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import type { Settings } from "@/lib/settings"
import { toastError, errorText } from "@/lib/errors"

type Profile = { name: string; copy: string[]; setup: string; prompt?: string; cleanup?: string }
type Profiles = { profiles: Profile[]; default: string; keep: number }
type Details = { branch: string; stat: string; ahead: number | null; remote: boolean; pr?: { number: number; url: string } | null }
type Tree = { path: string; branch: string; kind: "run" | "chat" | "pr" | "other"; size: number; dirty: string[]; inUse: boolean; modified: number; missing: boolean }
type Branch = { name: string; merged: boolean }
const KIND: Record<Tree["kind"], string> = { run: "Run", chat: "Chat", pr: "Pull request", other: "Other" }
/** Starting points for a profile: filled into the form for the user to edit, saved only with Save. */
const STARTERS: { id: string; label: string; copy: string[]; setup: string }[] = [
  { id: "node", label: "Node", copy: [".env*"], setup: "npm ci" },
  { id: "python", label: "Python", copy: [".env"], setup: "uv sync || pip install -e ." },
  { id: "rust", label: "Rust", copy: [".env"], setup: "cargo fetch" },
]
const bytes = (n: number) => n < 1024 ** 2 ? `${Math.round(n / 1024)} KB` : n < 1024 ** 3 ? `${(n / 1024 ** 2).toFixed(1)} MB` : `${(n / 1024 ** 3).toFixed(1)} GB`

/** Settings → Worktrees: named setup profiles (one is the default runs use), the limit, and cleanup. */
export function Worktrees({ repo, s, set }: { repo: string; s?: Settings; set?: (p: Partial<Settings>) => void }) {
  const [p, setP] = useState<Profiles | null>(null), [cur, setCur] = useState(0)
  const [copyText, setCopyText] = useState("")
  useEffect(() => {
    setP(null); setCur(0)
    if (!repo) return
    let live = true   // a slow read for the project before must not land under this one (and be saved into it)
    invoke<Profiles | null>("read_worktree_profiles", { repo })
      .then((x) => { if (!live) return; const v = x || { profiles: [{ name: "Default", copy: [], setup: "" }], default: "Default", keep: 20 }; setP(v); setCopyText(v.profiles[0].copy.join("\n")) })
      .catch(() => { if (live) toast.error(t("Could not read the worktree setup")) })
    return () => { live = false }
  }, [repo])
  if (!repo) return <Section title="Worktrees" description="Choose a project first" />
  if (!p) return null
  const prof = p.profiles[cur] || p.profiles[0]
  const put = (patch: Partial<Profile>) => setP((q) => q && { ...q, profiles: q.profiles.map((x, i) => (i === cur ? { ...x, ...patch } : x)) })
  const pick = (i: number) => { setCur(i); setCopyText(p.profiles[i].copy.join("\n")) }
  const lines = (s: string) => s.split("\n").map((l) => l.trim()).filter(Boolean)
  function add() {
    let n = p!.profiles.length + 1
    while (p!.profiles.some((x) => x.name === `Profile ${n}`)) n++
    setP({ ...p!, profiles: [...p!.profiles, { name: `Profile ${n}`, copy: [], setup: "" }] }); setCur(p!.profiles.length); setCopyText("")
  }
  function remove() {
    const rest = p!.profiles.filter((_, i) => i !== cur)
    setP({ ...p!, profiles: rest, default: p!.default === prof.name ? rest[0].name : p!.default }); pick(0)
  }
  async function save() {
    try {
      await invoke("write_worktree_profiles", { repo, profiles: p!.profiles, default: p!.default, keep: p!.keep })
      toast.success(t("Worktree setup saved"))
    } catch (e) { toast.error(t("Could not save: {error}", { error: errorText(e) })) }
  }
  return (
    <div className="flex flex-col gap-10">
      <Section title="Worktrees"
        action={<Button id="wt-save" size="sm" onClick={save}>{t("Save")}</Button>}>
        <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label={t("Setup profiles")} id="wt-profiles">
          {p.profiles.map((x, i) => (
            <button key={i} data-profile={x.name} aria-pressed={i === cur} onClick={() => pick(i)}
              className={cn("wt-profile flex h-7 items-center gap-1.5 rounded-md border px-2.5 text-xs text-muted-foreground hover:text-foreground", i === cur && "border-brand bg-brand/10 text-foreground")}>
              {x.name === p.default && <Star className="size-3 fill-current text-brand" aria-label={t("default")} />}{x.name}
            </button>
          ))}
          <Button id="wt-add" size="xs" variant="ghost" onClick={add}><Plus />{t("Add profile")}</Button>
          <DropdownMenu>
            <DropdownMenuTrigger render={<Button id="wt-starter" size="xs" variant="ghost"><LayoutTemplate />{t("Start from…")}</Button>} />
            <DropdownMenuContent className="w-56">
              {STARTERS.map((s) => <DropdownMenuItem key={s.id} data-starter={s.id} onClick={() => { put({ copy: s.copy, setup: s.setup }); setCopyText(s.copy.join("\n")) }}>
                <span className="flex flex-col"><span>{s.label}</span><span className="font-mono text-meta text-muted-foreground">{s.setup}</span></span></DropdownMenuItem>)}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
        <div className="flex flex-col gap-5 rounded-lg border bg-card p-4">
          <div className="flex items-end gap-3">
            <div className="flex flex-1 flex-col gap-1.5">
              <Label htmlFor="wt-name">{t("Profile name")}</Label>
              <Input id="wt-name" value={prof.name} maxLength={40}
                onChange={(e) => { const v = e.target.value; setP({ ...p, default: p.default === prof.name ? v : p.default, profiles: p.profiles.map((x, i) => (i === cur ? { ...x, name: v } : x)) }) }} />
            </div>
            <Button id="wt-default" size="sm" variant="outline" disabled={p.default === prof.name} onClick={() => setP((q) => q && { ...q, default: prof.name })}><Star />{t("Use for runs")}</Button>
            <Button id="wt-remove" size="sm" variant="ghost" disabled={p.profiles.length < 2} onClick={remove} aria-label={t("Remove this profile")}><Trash2 /></Button>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="wt-copy">{t("Copy from the main checkout")} <span className="font-normal text-muted-foreground">{t("(a path or glob per line)")}</span></Label>
            <Textarea id="wt-copy" value={copyText} onChange={(e) => { setCopyText(e.target.value); put({ copy: lines(e.target.value) }) }} placeholder={".env\nnode_modules"} className="min-h-20 font-mono text-xs" spellCheck={false} />
            <p className="text-xs text-muted-foreground">{t("Only paths inside the repo. Files the checkout already has are left alone.")}</p>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="wt-setup">{t("Setup command")}</Label>
            <Input id="wt-setup" value={prof.setup} onChange={(e) => put({ setup: e.target.value })} placeholder="npm ci" className="font-mono text-xs" spellCheck={false} />
            <p className="text-xs text-muted-foreground">{t("Runs in the checkout before the builder starts. If it fails, that attempt fails.")}</p>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="wt-prompt">{t("Prompt")}</Label>
            <Textarea id="wt-prompt" value={prof.prompt || ""} maxLength={4000} onChange={(e) => put({ prompt: e.target.value })} placeholder={t("Use pnpm. The dev server runs on port 3001.")} className="min-h-16 text-xs" />
            <p className="text-xs text-muted-foreground">{t("Goes before the first message of a chat, and the brief of a run, that works in a worktree with this profile.")}</p>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="wt-cleanup">{t("Cleanup command")}</Label>
            <Input id="wt-cleanup" value={prof.cleanup || ""} maxLength={1000} onChange={(e) => put({ cleanup: e.target.value })} placeholder="docker compose down" className="font-mono text-xs" spellCheck={false} />
            <p className="text-xs text-muted-foreground">{t("Runs in the worktree before the app removes it (a minute at most); its output goes to the cleanup log. It never runs in a pull request's checkout (others' code) or in a folder you do not trust.")}</p>
          </div>
        </div>
        <div className="rounded-lg border bg-card">
          {set && (() => {
            const where = [["place", t("Work in place")], ["branch", t("Work on a new branch")], ["worktree", t("Work in an own worktree")],
              ...(p.profiles.length > 1 ? p.profiles.map((x) => ["worktree:" + x.name, t("Work in an own worktree · {name}", { name: x.name })]) : [])]
            return <Row label="New chats" hint="Where a new chat works unless you pick otherwise before its first message." htmlFor="set-chat-workspace">
              <Select items={where.map(([value, label]) => ({ value, label }))} value={s?.chatWorkspace || "place"} onValueChange={(v) => set({ chatWorkspace: String(v) })}>
                <SelectTrigger id="set-chat-workspace" size="sm" className="w-64"><SelectValue /></SelectTrigger>
                <SelectContent>{where.map(([v, l]) => <SelectItem key={v} value={v}>{l}</SelectItem>)}</SelectContent>
              </Select>
            </Row>
          })()}
          <Row label="Worktrees to keep" hint="After the app makes a new one, the oldest clean run and pull-request worktrees beyond this are removed. Their branches stay; chat worktrees are never removed." htmlFor="wt-keep">
            <Input id="wt-keep" type="number" min={1} max={500} value={p.keep} onChange={(e) => { const keep = Math.max(1, Math.min(500, Number(e.target.value) || 1)); setP((q) => q && { ...q, keep }) }}
              className="h-8 w-24 text-right font-mono text-xs" />
          </Row>
        </div>
      </Section>
      <Cleanup repo={repo} />
    </div>
  )
}

/** The app's worktrees and leftover branches: size, uncommitted files, remove with a confirm. */
function Cleanup({ repo }: { repo: string }) {
  const [data, setData] = useState<{ worktrees: Tree[]; branches: Branch[] } | null>(null), [err, setErr] = useState("")
  const [sel, setSel] = useState<Set<string>>(new Set())
  const [ask, setAsk] = useState<null | { force: boolean; why?: string }>(null), [busy, setBusy] = useState(false)
  // what removing the picked worktrees would lose (worktree_details), and the opt-in to delete their branches on origin
  const [info, setInfo] = useState<Record<string, Details>>({}), [alsoRemote, setAlsoRemote] = useState(false), [remotes, setRemotes] = useState<string[]>([])
  const load = useCallback(() => {
    invoke<{ worktrees: Tree[]; branches: Branch[] } | null>("list_worktrees", { repo })
      .then((d) => { setData(d || { worktrees: [], branches: [] }); setErr("") }, (e) => setErr(errorText(e)))
  }, [repo])
  useEffect(() => { setSel(new Set()); load() }, [load])
  const flip = (k: string) => setSel((s) => { const n = new Set(s); if (n.has(k)) n.delete(k); else n.add(k); return n })
  const trees = (data?.worktrees || []).filter((w) => sel.has("wt:" + w.path)), branches = (data?.branches || []).filter((b) => sel.has("br:" + b.name))
  const asking = !!ask
  useEffect(() => {
    if (!asking) return
    for (const w of trees) invoke<Details>("worktree_details", { repo, path: w.path }).then((d) => setInfo((i) => ({ ...i, [w.path]: d })), () => {})
  }, [asking])   // eslint-disable-line react-hooks/exhaustive-deps
  // only the app's own branches on origin, and never one with an open pull request
  const deletable = trees.map((w) => info[w.path]).filter((d): d is Details => !!d && d.remote && !d.pr && /^practorum(-work)?\//.test(d.branch)).map((d) => d.branch)
  async function remove(force: boolean) {
    setBusy(true)
    try {
      const d = await invoke<{ worktrees: Tree[]; branches: Branch[] }>("remove_worktrees", { repo, paths: trees.map((w) => w.path), branches: branches.map((b) => b.name), force })
      setData(d); setSel(new Set()); setAsk(null); toast.success(t("Removed"))
      if (alsoRemote && deletable.length) setRemotes(deletable)   // asked once more before anything on origin goes
      setAlsoRemote(false)
    } catch (e) { setAsk({ force: true, why: errorText(e) }) }   // uncommitted or unmerged: ask again, now to remove anyway
    setBusy(false)
  }
  const risky = trees.some((w) => w.dirty.length) || branches.some((b) => !b.merged)
  return (
    <Section title="Cleanup" description="Worktrees the app made in this repo (runs, chats, pull-request fixes) and work branches no worktree uses."
      action={<div className="flex gap-2">
        <Button id="wt-refresh" size="sm" variant="ghost" onClick={load}><RefreshCw />{t("Refresh")}</Button>
        <Button id="wt-clean" size="sm" variant="outline" disabled={!trees.length && !branches.length} onClick={() => setAsk({ force: false })}><Trash2 />{t("Remove selected")}</Button>
      </div>}>
      {err && <p role="alert" className="text-sm text-destructive">{err}</p>}
      {data && !data.worktrees.length && !data.branches.length && <p id="wt-none" className="rounded-lg border border-dashed px-6 py-6 text-center text-sm text-muted-foreground">{t("Nothing to clean up.")}</p>}
      {!!data?.worktrees.length && (
        <ul id="wt-list" className="flex flex-col rounded-lg border" aria-label={t("Worktrees")}>
          {data.worktrees.map((w, i) => (
            <li key={w.path} data-path={w.path} className="wt-row flex items-center gap-3 border-b px-4 py-2.5 last:border-0">
              <input type="checkbox" className="wt-pick accent-brand" aria-label={t("Select {name}", { name: base(w.path) })} disabled={w.inUse}
                checked={sel.has("wt:" + w.path)} onChange={() => flip("wt:" + w.path)} />
              <FolderGit2 className="size-4 shrink-0 text-muted-foreground" />
              <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="truncate text-sm font-medium">{base(w.path)}</span>
                  <Badge variant="outline">{t(KIND[w.kind])}</Badge>
                  {w.inUse && <Badge variant="secondary">{t("in use")}</Badge>}
                  {w.dirty.length > 0 && <Badge variant="destructive" className="wt-dirty">{t("{n} uncommitted", { n: w.dirty.length })}</Badge>}
                </div>
                <span className="truncate font-mono text-meta text-muted-foreground" title={w.path}>{w.branch || t("detached")} · {bytes(w.size)} · {age(w.modified)}</span>
              </div>
              {!w.missing && <OpenIn root={w.path} path="" id={"wt-open-" + i} />}
            </li>
          ))}
        </ul>
      )}
      {!!data?.branches.length && (
        <ul id="wt-branches" className="flex flex-col rounded-lg border" aria-label={t("Leftover branches")}>
          {data.branches.map((b) => (
            <li key={b.name} data-branch={b.name} className="wt-branch flex items-center gap-3 border-b px-4 py-2 last:border-0">
              <input type="checkbox" className="wt-pick accent-brand" aria-label={t("Select {name}", { name: b.name })} checked={sel.has("br:" + b.name)} onChange={() => flip("br:" + b.name)} />
              <GitBranch className="size-4 shrink-0 text-muted-foreground" />
              <span className="flex-1 truncate font-mono text-xs">{b.name}</span>
              <Badge variant={b.merged ? "outline" : "destructive"}>{b.merged ? t("merged") : t("not merged")}</Badge>
            </li>
          ))}
        </ul>
      )}
      <ConfirmDialog id="wt-confirm" open={!!ask} busy={busy} destructive onCancel={() => setAsk(null)} onConfirm={() => remove(!!ask?.force)}
        title={ask?.force ? t("Remove with uncommitted work?") : t("Remove {n} items?", { n: trees.length + branches.length })}
        description={ask?.force ? t("Uncommitted changes and unmerged commits in them are lost.") : risky ? t("Some have uncommitted changes or unmerged commits: you will be asked again.") : t("Their files are deleted. Branches of removed worktrees stay.")}
        confirm={ask?.force ? t("Remove anyway") : t("Remove")}>
        {trees.map((w) => { const d = info[w.path]; return d && (
          <div key={w.path} className="wt-info flex flex-col gap-0.5 rounded-md border p-2 text-xs">
            <span className="font-mono">{base(w.path)}{d.branch ? ` · ${d.branch}` : ""}</span>
            {d.stat && <span className="text-muted-foreground">{d.stat}</span>}
            {!!d.ahead && <span className="wt-unpushed font-medium text-destructive">{tn(d.ahead, "{n} commit is not pushed: it stays only on the local branch", "{n} commits are not pushed: they stay only on the local branch")}</span>}
            {d.remote && <span className="text-muted-foreground">{t("origin has this branch")}</span>}
            {d.pr && <span className="text-muted-foreground">{t("Open pull request #{n}", { n: d.pr.number })}</span>}
          </div>) })}
        {deletable.length > 0 && !ask?.force && <label className="flex items-center gap-2 text-sm"><input id="wt-delete-remote" type="checkbox" className="accent-brand" checked={alsoRemote} onChange={(e) => setAlsoRemote(e.target.checked)} />
          {t("Also delete the branch on origin (asked again)")}</label>}
        {ask?.why && <p id="wt-why" className="max-h-40 overflow-y-auto rounded-md border bg-muted/40 p-2 font-mono text-xs break-words">{ask.why}</p>}
      </ConfirmDialog>
      <ConfirmDialog id="wt-remote-confirm" open={remotes.length > 0} busy={busy} destructive onCancel={() => setRemotes([])}
        onConfirm={async () => {
          setBusy(true)
          for (const b of remotes) { try { await invoke("worktree_delete_remote", { repo, branch: b }); toast.success(t("Deleted {branch} on origin", { branch: b })) } catch (e) { toastError(e, t("Could not delete it")) } }
          setRemotes([]); setBusy(false)
        }}
        title={tn(remotes.length, "Delete {n} branch on origin?", "Delete {n} branches on origin?")} description={remotes.join(", ")} confirm={t("Delete on origin")} />
    </Section>
  )
}
