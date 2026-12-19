import { CircleAlert, Clock, LogIn } from "lucide-react"
import { Button } from "@/components/ui/button"
import { copyCommand } from "@/components/setup-checklist"
import { engineName } from "@/lib/engines"
import { clock } from "@/lib/format"
import { t } from "@/lib/i18n"
import type { ChatMessage } from "@/lib/tauri"

export type Banner = { kind: "died" } | { kind: "limit"; reset?: number } | { kind: "auth"; engine: string }

/** What the last turn ran into, if anything worth a banner: it died, hit the usage limit, or found the CLI signed out.
 *  Only records after the last message you sent count, so a banner from an older turn never comes back. */
export function bannerOf(msgs: ChatMessage[], running: boolean, died: boolean): Banner | null {
  if (running) return null
  if (died) return { kind: "died" }
  let from = 0
  for (let i = msgs.length - 1; i >= 0; i--) if (msgs[i].event === "user" && !msgs[i].steer) { from = i; break }
  let b: Banner | null = null
  for (const m of msgs.slice(from)) {
    if (m.event !== "notice") continue
    if (m.kind === "limit") b = { kind: "limit", reset: typeof m.reset === "number" ? m.reset : undefined }
    else if (m.kind === "auth") b = { kind: "auth", engine: String(m.engine || "") }
  }
  return b
}

/** One line above the composer: what happened to the last turn and what you can do about it. */
export function ChatBanner({ b, onResend, onAtReset }: { b: Banner; onResend: () => void; onAtReset: (at: number) => void }) {
  const Icon = b.kind === "limit" ? Clock : b.kind === "auth" ? LogIn : CircleAlert
  const future = b.kind === "limit" && !!b.reset && b.reset * 1000 > Date.now()
  return (
    <div id="chat-banner" data-kind={b.kind} role="status"
      className="mb-3 flex flex-wrap items-center gap-3 rounded-lg border border-warning/40 bg-warning/10 px-3 py-2 text-sm">
      <Icon className="size-4 shrink-0 text-warning" />
      <span className="min-w-0 flex-1">
        {b.kind === "died" ? t("The turn stopped unexpectedly.")
          : b.kind === "auth" ? t("{cli} is signed out. Sign in, then send again.", { cli: engineName(b.engine || "claude-code") })
          : b.reset ? t("Usage limit reached. It resets at {time}.", { time: clock(b.reset) }) : t("Usage limit reached.")}
      </span>
      {b.kind === "died" && <Button className="banner-restart" size="sm" variant="outline" onClick={onResend}>{t("Restart")}</Button>}
      {future && b.kind === "limit" && <Button className="banner-at-reset" size="sm" variant="outline" onClick={() => onAtReset(b.reset!)}>{t("Send again at reset")}</Button>}
      {b.kind === "auth" && <>
        <Button className="banner-signin" size="sm" variant="outline"
          onClick={() => copyCommand(b.engine === "codex" ? "codex login" : "claude auth login")}>{t("Copy sign-in command")}</Button>
        <Button className="banner-resend" size="sm" variant="outline" onClick={onResend}>{t("Resend")}</Button>
      </>}
    </div>
  )
}
