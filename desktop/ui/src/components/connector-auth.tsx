import { useState } from "react"
import { Check, Copy, Loader2, RotateCw } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { useConfirm } from "@/components/confirm-dialog"
import { t } from "@/lib/i18n"
import { invoke, type McpServer } from "@/lib/tauri"
import { toastError, errorText } from "@/lib/errors"

// the sign-in steps (src-tauri/src/connectors/oauth.rs connect)
const STEPS = { discovery: "finding the sign-in server", register: "registering this app", browser: "signing in in the browser", token: "exchanging the code for a token", refresh: "renewing the sign-in" } as const

/** Sign-in of a remote connector: Connect (browser sign-in), Connected + Disconnect, or Sign in again. */
export function ConnectorAuth({ name, server, prompt, onChange }: { name: string; server: McpServer; prompt?: boolean; onChange: () => void }) {
  const [waiting, setWaiting] = useState(false), [ask, askDialog] = useConfirm("conn-disconnect-confirm")
  async function connect() {
    setWaiting(true)
    try { await invoke("connect_connector", { name }); toast.success(t("{name} is connected", { name })) }
    catch (e) { if (String(e) !== "sign-in cancelled") toast.error(t("Could not connect: {error}", { error: errorText(e) })) }
    finally { setWaiting(false); onChange() }
  }
  async function disconnect() {
    try { await invoke("disconnect_connector", { name }); toast.success(t("{name} is disconnected", { name })) }
    catch (e) { toast.error(t("Could not disconnect: {error}", { error: errorText(e) })) }
    onChange()
  }
  const auth = server.auth || "none", err = server.oauth_error
  async function copy() {
    if (!err) return
    try { await navigator.clipboard.writeText(JSON.stringify({ connector: name, url: server.url, ...err }, null, 2)); toast.success(t("Details copied")) }
    catch (e) { toastError(e, t("Could not copy")) }
  }
  return (
    <div className="flex min-w-0 flex-col gap-2">
    {askDialog}
    {err && !waiting && (
      <div className="oauth-error flex flex-col gap-1.5 rounded-md border border-destructive/40 bg-destructive/10 px-2.5 py-2 text-xs" role="alert">
        <span className="font-medium">{t("Sign-in failed while {step}", { step: t(STEPS[err.step] || err.step) })}{err.status ? ` (HTTP ${err.status})` : ""}</span>
        <span className="break-words text-muted-foreground">{err.message}</span>
        <div className="flex gap-2">
          <Button size="xs" variant="outline" className="oauth-retry" onClick={connect}><RotateCw />{t("Retry")}</Button>
          <Button size="xs" variant="ghost" className="oauth-copy" onClick={copy}><Copy />{t("Copy details")}</Button>
        </div>
      </div>
    )}
    <div className="conn-auth flex min-w-0 items-center justify-between gap-3" data-auth={waiting ? "waiting" : auth}>
      {waiting
        ? <span className="flex items-center gap-1.5 text-xs text-muted-foreground"><Loader2 className="size-3.5 animate-spin" />{t("Waiting for the browser…")}</span>
        : auth === "connected" ? <Badge variant="secondary" className="conn-connected"><Check />{t("Connected")}</Badge>
        : <span className={auth === "expired" ? "text-xs text-destructive" : "text-xs text-muted-foreground"}>
            {auth === "expired" ? t("Sign-in expired") : prompt ? t("This server asks you to sign in") : t("Not connected")}
          </span>}
      {waiting
        ? <Button variant="outline" size="xs" className="conn-cancel shrink-0" onClick={() => invoke("cancel_connect", { name })}>{t("Cancel")}</Button>
        : auth === "connected"
          ? <Button variant="outline" size="xs" className="conn-disconnect shrink-0" onClick={() => ask({ title: t("Disconnect {name}?", { name }), confirm: t("Disconnect"),
              description: t("Its sign-in tokens are deleted from the Keychain; connect again to use it."), run: disconnect })}>{t("Disconnect")}</Button>
          : <Button variant={prompt || auth === "expired" ? "default" : "outline"} size="xs" className="conn-connect shrink-0" onClick={connect}>
              {auth === "expired" ? t("Sign in again") : t("Connect")}
            </Button>}
    </div>
    </div>
  )
}
