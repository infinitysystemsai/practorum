import { CircleHelp, GraduationCap, Keyboard, ListChecks, Network, Stethoscope } from "lucide-react"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { loadProgress, progressOf, Ring } from "@/components/lessons"
import { t } from "@/lib/i18n"

export type HelpTopic = "lessons" | "setup" | "keys" | "diagnostics"
/** Ask the app to open a help topic (App listens for `practorum:help`), from any menu. */
export const openHelp = (topic: HelpTopic) => dispatchEvent(new CustomEvent("practorum:help", { detail: topic }))

// Check network: Diagnostics runs the check once it is open (or at once when it already is)
let networkWanted = false
export function takeNetworkCheck() { const w = networkWanted; networkWanted = false; return w }
const checkNetwork = () => { networkWanted = true; openHelp("diagnostics"); dispatchEvent(new Event("practorum:network-check")) }

/** The rail's Help button: lessons, the finish-setup checklist, shortcuts and diagnostics. */
export function HelpMenu() {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={
        <button id="help-menu" aria-label={t("Help")} title={t("Help")}
          className="flex size-9 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-sidebar-accent hover:text-foreground">
          <CircleHelp className="size-[18px]" strokeWidth={1.75} />
        </button>} />
      <DropdownMenuContent side="right" align="end" className="w-60">
        <DropdownMenuItem id="help-lessons" onClick={() => openHelp("lessons")}><GraduationCap />{t("Lessons")}<LessonsDone /></DropdownMenuItem>
        <DropdownMenuItem id="help-setup" onClick={() => openHelp("setup")}><ListChecks />{t("Set up this Mac")}</DropdownMenuItem>
        <DropdownMenuItem id="help-keys" onClick={() => openHelp("keys")}><Keyboard />{t("Keyboard shortcuts")}</DropdownMenuItem>
        <DropdownMenuItem id="help-diagnostics" onClick={() => openHelp("diagnostics")}><Stethoscope />{t("Diagnostics")}</DropdownMenuItem>
        <DropdownMenuItem id="help-network" onClick={checkNetwork}><Network />{t("Check network")}</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** How much of the academy is done: a ring and the number (read when the menu opens). */
function LessonsDone() {
  const { pct } = progressOf(loadProgress())
  return <span id="help-lessons-done" className="ml-auto flex items-center gap-1.5 text-xs text-muted-foreground"><Ring pct={pct} />{t("{pct}% done", { pct })}</span>
}
