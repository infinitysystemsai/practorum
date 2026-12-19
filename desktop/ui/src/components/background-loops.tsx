import { useEffect, useState } from "react"
import { toast } from "sonner"
import { Switch } from "@/components/ui/switch"
import { invoke } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { errorText } from "@/lib/errors"

/** Settings › Chats: a small launch agent sends due loop and goal turns while the app is closed (off unless turned on). */
export function BackgroundLoopsSwitch({ home }: { home: string }) {
  const [on, setOn] = useState<boolean | null>(null)
  useEffect(() => { invoke<boolean>("background_loops").then((v) => setOn(!!v), () => setOn(false)) }, [])
  return <Switch id="set-background-loops" checked={!!on} disabled={on === null} onCheckedChange={(v) => {
    invoke<boolean>("set_background_loops", { on: v, home }).then((got) => setOn(!!got), (e) => toast.error(t("Could not change it: {error}", { error: errorText(e) })))
  }} />
}
