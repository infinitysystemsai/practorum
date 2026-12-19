import { useCallback, useEffect, useState } from "react"
import { KeyRound, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { t } from "@/lib/i18n"
import { invoke, type ConnectorsConfig } from "@/lib/tauri"
import { errorText } from "@/lib/errors"

const EVERY = 60_000

/** App-wide: a connector whose sign-in expired, with Sign in again; hidden per server once dismissed, until its state changes. */
export function ConnectorBanner() {
  const [expired, setExpired] = useState<string[]>([]), [hidden, setHidden] = useState<string[]>([])
  const load = useCallback(() => {
    invoke<ConnectorsConfig>("read_connectors").then((c) => {
      const now = Object.entries(c?.mcpServers || {}).filter(([, s]) => !s.disabled && s.auth === "expired").map(([n]) => n)
      setExpired(now); setHidden((h) => h.filter((n) => now.includes(n)))   // signed in again: a later expiry shows again
    }, () => {})
  }, [])
  useEffect(() => {
    load(); const id = setInterval(load, EVERY); addEventListener("focus", load)
    return () => { clearInterval(id); removeEventListener("focus", load) }
  }, [load])
  const name = expired.find((n) => !hidden.includes(n))
  if (!name) return null
  async function signIn() {
    try { await invoke("connect_connector", { name }); toast.success(t("{name} is connected", { name: name! })); load() }
    catch (e) { if (String(e) !== "sign-in cancelled") toast.error(t("Could not connect: {error}", { error: errorText(e) })) }
  }
  return (
    <div id="connector-banner" role="status" className="flex items-center gap-2 border-b border-warning/30 bg-warning/5 px-4 py-2 text-sm">
      <KeyRound className="size-4 shrink-0 text-warning" />
      <span className="min-w-0 flex-1 truncate">{t("The sign-in of the connector {name} expired: chats and runs cannot use it.", { name })}</span>
      <Button id="connector-banner-signin" size="xs" variant="outline" onClick={signIn}>{t("Sign in again")}</Button>
      <Button size="icon-xs" variant="ghost" aria-label={t("Dismiss")} onClick={() => setHidden((h) => [...h, name])}><X /></Button>
    </div>
  )
}
