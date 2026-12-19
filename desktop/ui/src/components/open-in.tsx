import { useEffect, useState } from "react"
import { ChevronDown, SquareArrowOutUpRight } from "lucide-react"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { toastError } from "@/lib/errors"

type App = { id: string; name: string; terminal: boolean }
const KEY = "practorum.openIn"   // the app last chosen, by bundle identifier
let installed: Promise<App[]> | null = null   // asked once per session

/** "Open in…": a file (or, with path "", the folder) in an editor or terminal installed on this Mac; the last choice
 *  becomes the button beside the menu. A terminal gets the file's folder (open_in.rs). */
export function OpenIn({ root, path, id }: { root: string; path: string; id?: string }) {
  const [apps, setApps] = useState<App[]>([]), [last, setLast] = useState(() => localStorage.getItem(KEY) || "")
  useEffect(() => {
    let live = true
    ;(installed ||= invoke<App[]>("open_in_apps").then((a) => (Array.isArray(a) ? a : []), () => [])).then((a) => { if (live) setApps(a) })
    return () => { live = false }
  }, [])
  if (!apps.length) return null
  const run = (a: App) => {
    try { localStorage.setItem(KEY, a.id) } catch { /* private window */ }
    setLast(a.id)
    invoke("open_in", { root, path, bundle: a.id }).catch((e) => toastError(e, t("Could not open it")))
  }
  const cur = apps.find((a) => a.id === last)
  return (
    <div className="flex items-center">
      {cur && <Button id={id} size="xs" variant="ghost" onClick={() => run(cur)}><SquareArrowOutUpRight />{t("Open in {app}", { app: cur.name })}</Button>}
      <DropdownMenu>
        <DropdownMenuTrigger render={<Button id={id && id + "-menu"} size="icon-xs" variant="ghost" aria-label={path ? t("Open in…") : t("Open the folder in…")} title={path ? t("Open in…") : t("Open the folder in…")}><ChevronDown /></Button>} />
        <DropdownMenuContent align="end" className="w-44">
          <DropdownMenuGroup>
            <DropdownMenuLabel>{path ? t("Open in…") : t("Open the folder in…")}</DropdownMenuLabel>
            {apps.map((a) => <DropdownMenuItem key={a.id} data-app={a.id} onClick={() => run(a)}>{a.name}</DropdownMenuItem>)}
          </DropdownMenuGroup>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}
