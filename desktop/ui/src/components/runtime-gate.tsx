import { useCallback, useEffect, useState } from "react"
import { Loader2, TriangleAlert, Workflow } from "lucide-react"
import { Button } from "@/components/ui/button"
import { t } from "@/lib/i18n"
import { isDark, loadSettings, normalizeTheme } from "@/lib/settings"
import { invoke, openUrl, type Runtime } from "@/lib/tauri"

/** The app starts only when this Mac can run the engine (python3 >= 3.11). Retry checks again. */
export function RuntimeGate({ children }: { children: React.ReactNode }) {
  const [rt, setRt] = useState<Runtime | null>()   // undefined while the first check runs
  const [busy, setBusy] = useState(false)
  const check = useCallback(async () => {
    setBusy(true)
    try { setRt(await invoke<Runtime | null>("check_runtime")) } catch { setRt(null) }   // no answer: let the app start
    setBusy(false)
  }, [])
  useEffect(() => { check() }, [check])
  const blocked = !!rt && !rt.ok
  // the app sets the theme once it runs; this screen shows before that
  useEffect(() => { if (blocked) document.documentElement.classList.toggle("dark", isDark(normalizeTheme(loadSettings().theme))) }, [blocked])
  if (rt === undefined) return <Loading />
  if (!blocked) return children
  return (
    <div id="runtime-block" className="flex h-screen flex-col items-center justify-center gap-4 bg-background p-8 text-center text-foreground">
      <span className="flex size-11 items-center justify-center rounded-xl border bg-card text-muted-foreground"><TriangleAlert className="size-5" /></span>
      <div className="max-w-md">
        <p className="text-sm font-medium">{rt.title ?? t("Practorum needs Python 3.11 or newer")}</p>
        <p id="runtime-message" className="mt-2 text-sm text-muted-foreground">{rt.message}</p>
        {rt.min && <p id="runtime-mins" className="mt-2 text-xs text-muted-foreground">
          {t("The agents need claude {claude} or newer, or codex {codex} or newer.", { claude: rt.min.claude, codex: rt.min.codex })}</p>}
      </div>
      <div className="flex gap-2">
        <Button id="runtime-retry" size="sm" disabled={busy} onClick={check}>{busy ? t("Checking…") : t("Retry")}</Button>
        {rt.url ? <Button variant="outline" size="sm" onClick={() => openUrl(rt.url!)}>{t("Open the WSL guide")}</Button>
          : <Button variant="outline" size="sm" onClick={() => openUrl("https://www.python.org/downloads/macos/")}>{t("Open python.org")}</Button>}
      </div>
    </div>
  )
}

/** While the first check runs: the app mark, and a spinner only if it takes longer than 300 ms. */
function Loading() {
  const [slow, setSlow] = useState(false)
  useEffect(() => { const id = setTimeout(() => setSlow(true), 300); return () => clearTimeout(id) }, [])
  return (
    <div id="app-loading" className="flex h-screen flex-col items-center justify-center gap-4 bg-background text-foreground" aria-busy="true">
      <span className="flex size-11 items-center justify-center rounded-xl bg-brand/15 text-brand"><Workflow className="size-6" /></span>
      {slow && <Loader2 id="app-loading-spinner" className="spin-now size-4 animate-spin text-muted-foreground" role="status" aria-label={t("Loading…")} />}
    </div>
  )
}
