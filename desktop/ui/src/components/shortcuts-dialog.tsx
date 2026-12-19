import { useState } from "react"
import { Search } from "lucide-react"
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Kbd, KbdGroup } from "@/components/ui/kbd"
import { t } from "@/lib/i18n"
import { useStopKeys } from "@/lib/desk"
import { SHORTCUTS } from "@/lib/shortcuts"
import { cn } from "@/lib/utils"

/** Every shortcut, a card per place it works in, with a filter by name or key. */
export function ShortcutsDialog({ open, onOpenChange, off = [] }: { open: boolean; onOpenChange: (o: boolean) => void; off?: string[] }) {
  const [q, setQ] = useState(""), { signsOf } = useStopKeys()
  const needle = q.trim().toLowerCase()
  const groups = SHORTCUTS.map(([title, keys]) => [title, needle ? keys.filter((s) => [t(s.label), signsOf(s).join(""), signsOf(s).join(" ")].join("\n").toLowerCase().includes(needle)) : keys] as const)
    .filter(([, keys]) => keys.length)
  return (
    <Dialog open={open} onOpenChange={(o) => { onOpenChange(o); if (!o) setQ("") }}>
      <DialogContent id="shortcuts" className="flex max-h-[calc(100dvh-4rem)] flex-col gap-3 sm:max-w-4xl">
        <DialogHeader><DialogTitle>{t("Keyboard shortcuts")}</DialogTitle></DialogHeader>
        <div className="relative">
          <Search className="absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input id="shortcuts-filter" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Find a shortcut")} aria-label={t("Find a shortcut")} className="pl-8" />
        </div>
        <div id="shortcuts-list" tabIndex={0} role="region" aria-label={t("Keyboard shortcuts")} className="-mx-1 min-h-0 flex-1 overflow-y-auto px-1 outline-none focus-visible:ring-2 focus-visible:ring-ring">
          <div className="columns-1 gap-3 md:columns-2 [&>section]:mb-3 [&>section]:break-inside-avoid">
            {groups.map(([title, keys]) => (
              <section key={title} className="rounded-lg border bg-card">
                <h3 className="border-b px-3 py-2 text-xs font-medium text-muted-foreground">{t(title)}</h3>
                <div className="flex flex-col p-1">
                  {keys.map((s) => (
                    <div key={s.id} data-shortcut={s.id} className={cn("flex min-h-8 items-center justify-between gap-4 rounded-md px-2 py-1 text-sm hover:bg-muted/60",
                      off.includes(s.id) && "text-muted-foreground line-through")}>
                      <span>{t(s.label)}{off.includes(s.id) && <span className="sr-only"> {t("(turned off)")}</span>}</span>
                      <KbdGroup className="shrink-0">{signsOf(s).map((k, i) => <Kbd key={i} className="min-w-6">{k}</Kbd>)}</KbdGroup>
                    </div>
                  ))}
                </div>
              </section>
            ))}
          </div>
          {groups.length === 0 && <p className="py-8 text-center text-sm text-muted-foreground">{t("No shortcut matches.")}</p>}
        </div>
      </DialogContent>
    </Dialog>
  )
}
