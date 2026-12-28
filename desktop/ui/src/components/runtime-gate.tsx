import { useCallback, useEffect, useState } from "react"
import { Loader2, TriangleAlert, Workflow } from "lucide-react"
import { Button } from "@/components/ui/button"
import { errorText } from "@/lib/errors"
import { t } from "@/lib/i18n"
import { isDark, loadSettings, normalizeTheme } from "@/lib/settings"
import { invoke, openUrl, type Runtime } from "@/lib/tauri"

/** The app starts only when this Mac can run the engine (python3 >= 3.11). Retry checks again. */
export function RuntimeGate({ children }: { children: React.ReactNode }) {
  const [rt, setRt] = useState<Runtime | null>()   // undefined while the first check runs
  const [busy, setBusy] = useState(false)
  const [step, setStep] = useState<"" | "running" | "restart">(""), [error, setError] = useState("")
  const check = useCallback(async () => {
    setBusy(true)
    try { setRt(await invoke<Runtime | null>("check_runtime")) } catch { setRt(null) }   // no answer: let the app start
    setBusy(false)
  }, [])
  // Windows: turns on WSL 2, adds Ubuntu and what the engine needs; after a restart the same button goes on
  const setUp = async () => {
    setStep("running"); setError("")
    try {
      const { restart } = await invoke<{ restart: boolean }>("wsl_setup")
      if (restart) return setStep("restart")
      await check()
    } catch (e) { setError(errorText(e)) }
    setStep("")
  }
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
        {step === "restart" ? <p id="runtime-restart-note" role="status" className="mt-2 text-sm text-muted-foreground">
          {t("WSL 2 is on. Windows must restart to finish it. Save your work in other apps first, then open Practorum again after the restart and click the same button.")}</p>
        : step === "running" ? <p id="runtime-running" role="status" className="mt-2 text-sm text-muted-foreground">
          <Loader2 className="spin-now mr-1.5 inline size-3.5 animate-spin" />{t("Setting up. This takes a few minutes. Windows can ask for your permission: click Yes.")}</p>
        : <>
          {rt.setup && <p id="runtime-setup-note" className="mt-2 text-sm">{rt.setup === "wsl"
            ? t("Practorum can do this for you. It turns on WSL 2 and adds Ubuntu 24.04 from Microsoft, with python3, bubblewrap, git, gh, openssl, lsof and curl.")
            : t("Practorum can do this for you. It adds python3, bubblewrap, git, gh, openssl, lsof and curl to your Linux.")}</p>}
          <p id="runtime-message" className="mt-2 text-sm text-muted-foreground">{rt.setup && <>{t("Or do it yourself:")} </>}{rt.message}</p>
        </>}
        {error && <p id="runtime-error" role="alert" className="mt-2 text-sm text-destructive">{t("The setup stopped: {why}", { why: error })}</p>}
        {rt.min && <p id="runtime-mins" className="mt-2 text-xs text-muted-foreground">
          {t("The agents need claude {claude}, codex {codex} or grok {grok}, or newer.", rt.min)}</p>}
      </div>
      <div className="flex gap-2">
        {step === "restart" && <Button id="runtime-restart" size="sm" onClick={() => invoke("restart_windows").catch((e) => { setError(errorText(e)); setStep("") })}>{t("Restart now")}</Button>}
        {rt.setup && step !== "restart" && <Button id="runtime-setup" size="sm" disabled={busy || !!step} onClick={setUp}>
          {rt.setup === "wsl" ? t("Set up WSL 2 for me") : t("Install what is missing")}</Button>}
        <Button id="runtime-retry" size="sm" variant={rt.setup ? "outline" : "default"} disabled={busy || step === "running"} onClick={() => { setStep(""); check() }}>{busy ? t("Checking…") : t("Retry")}</Button>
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
