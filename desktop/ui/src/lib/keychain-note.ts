// The one hole of the Mac sandbox that stays open (docs/safety.md): a `claude` CLI on its own sign-in keeps the Keychain,
// so the commands it runs can read every item there. Said in Settings → Secrets and once, at the first Claude message.
import { toast } from "sonner"
import { t } from "@/lib/i18n"
import { MAC } from "@/lib/platform"

export const KEYCHAIN_OPEN = "Claude builds on Claude Code's own sign-in keep your Keychain open: a command the agent runs can read every item in it, the secrets on this page too. To close it, set CLAUDE_CODE_OAUTH_TOKEN in your shell (made with `claude setup-token`), or use a model source with a key."
const SEEN = "practorum.keychainNoted"

/** Once per install, at the first message of a Claude chat on Claude Code's own sign-in (a model source has a key instead). */
export function noteKeychainOnce(engine: string, model: string) {
  if (!MAC || engine !== "claude-code" || model.startsWith("@")) return
  try { if (localStorage.getItem(SEEN)) return; localStorage.setItem(SEEN, "1") } catch { return }
  toast.warning(t(KEYCHAIN_OPEN), { id: "keychain-open", duration: 20000,
    action: { label: t("Details"), onClick: () => dispatchEvent(new CustomEvent("practorum:settings", { detail: "secrets" })) } })
}
