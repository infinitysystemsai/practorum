import { useCallback, useState } from "react"
import { toast } from "sonner"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { base } from "@/lib/format"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"

type Disk = { free: number; total: number; level: "ok" | "low" | "critical" }
type Tree = { path: string; size: number }
const gb = (n: number) => `${(n / 1024 ** 3).toFixed(1)} GB`

/** Under 5 GB free: a banner that names the largest worktrees and links to Settings → Worktrees. Returns the disk
 *  (null when it could not be read). */
export async function diskWarning(repo: string): Promise<Disk | null> {
  const d = await invoke<Disk | null>("disk_space", { path: repo }).catch(() => null)
  if (!d || d.level === "ok") return d
  const trees = await invoke<{ worktrees: Tree[] } | null>("list_worktrees", { repo }).catch(() => null)
  const big = [...(trees?.worktrees || [])].sort((a, b) => b.size - a.size).slice(0, 5)
  toast.warning(t("Low disk space: {free} free", { free: gb(d.free) }), {
    id: "low-disk", duration: 20000,
    description: big.length ? <ul className="mt-1 flex flex-col">{big.map((w) => <li key={w.path} className="font-mono text-meta">{base(w.path)} · {gb(w.size)}</li>)}</ul>
      : t("Each new worktree is a full checkout of the repo."),
    action: { label: t("Clean up"), onClick: () => dispatchEvent(new CustomEvent("practorum:settings", { detail: "worktrees" })) },
  })
  return d
}

/** Before a new worktree (a run, a chat's own worktree): the low-disk banner, and under 1 GB the start asks first.
 *  `check` says whether to go on. */
export function useDiskCheck() {
  const [ask, setAsk] = useState<{ free: number; done: (go: boolean) => void } | null>(null)
  const check = useCallback(async (repo: string) => {
    const d = await diskWarning(repo)
    if (d?.level !== "critical") return true
    return new Promise<boolean>((done) => setAsk({ free: d.free, done }))
  }, [])
  const answer = (go: boolean) => { ask?.done(go); setAsk(null) }
  const dialog = (
    <ConfirmDialog id="low-disk-ask" open={!!ask} title={t("Almost no disk space left")} confirm={t("Start anyway")}
      description={t("Only {free} is free. A new worktree may fill the disk, and the work in it can fail.", { free: gb(ask?.free ?? 0) })}
      onConfirm={() => answer(true)} onCancel={() => answer(false)} />
  )
  return { check, dialog }
}
