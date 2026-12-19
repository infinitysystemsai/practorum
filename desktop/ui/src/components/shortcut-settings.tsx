import { useEffect, useRef, useState } from "react"
import { Button } from "@/components/ui/button"
import { Kbd, KbdGroup } from "@/components/ui/kbd"
import { Switch } from "@/components/ui/switch"
import type { Settings } from "@/lib/settings"
import { t } from "@/lib/i18n"
import { clashOf, rebindable, SHORTCUTS, signsOf, testOf, type Shortcut } from "@/lib/shortcuts"

/** Settings → Shortcuts: every shortcut of the shared table, each with a switch where it can be turned off, and a
 *  Change button where it can get another key (a key another shortcut or the system uses is refused). */
export function ShortcutSettings({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  const off = s.shortcutsOff || [], keys = s.shortcutKeys || {}
  const turn = (id: string, on: boolean) => set({ shortcutsOff: on ? off.filter((x) => x !== id) : [...off, id] })
  const [rec, setRec] = useState<Shortcut | null>(null), [clash, setClash] = useState("")
  const reset = (id: string) => { const rest = { ...keys }; delete rest[id]; set({ shortcutKeys: rest }) }
  const now = useRef({ keys, set }); now.current = { keys, set }
  // while recording, the next key press is the new key: the shortcut guard and the app's own listeners do not see it
  useEffect(() => {
    if (!rec) return
    const { keys, set } = now.current
    const root = document.documentElement
    root.setAttribute("data-recording-key", "")
    const down = (e: KeyboardEvent) => {
      if (e.key === "Tab" && !e.metaKey && !e.ctrlKey && !e.altKey) { setRec(null); return }   // Tab moves on, as anywhere
      e.preventDefault(); e.stopImmediatePropagation()
      if (e.key === "Escape" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) { setRec(null); return }
      const test = testOf(e)
      if (!test) return
      const why = clashOf(rec, test, keys)
      if (why) { setClash(why === "system" ? t("The system or the app keeps this key. Press another one.") : t("{name} already uses this key. Press another one.", { name: t(why) })); return }
      set({ shortcutKeys: { ...keys, [rec.id]: test } }); setRec(null)
    }
    addEventListener("keydown", down, true)
    return () => { removeEventListener("keydown", down, true); root.removeAttribute("data-recording-key"); setClash("") }
  }, [rec])
  return (
    <div id="shortcut-settings" className="flex flex-col gap-10">
      <section className="flex flex-col gap-4">
        <div className="flex items-end justify-between gap-4">
          <div>
            <h2 className="text-title font-medium">{t("Keyboard shortcuts")}</h2>
            <p className="mt-1 text-sm text-muted-foreground">{t("A shortcut turned off does nothing, in the app and in the menu bar. Keys you type with cannot be turned off.")}</p>
          </div>
          <div className="flex shrink-0 gap-2">
            {!!Object.keys(keys).length && <Button id="shortcuts-reset-all" size="sm" variant="outline" onClick={() => set({ shortcutKeys: {} })}>{t("Reset all keys")}</Button>}
            {!!off.length && <Button id="shortcuts-all-on" size="sm" variant="outline" onClick={() => set({ shortcutsOff: [] })}>{t("Turn all on")}</Button>}
          </div>
        </div>
      </section>
      {SHORTCUTS.map(([title, list]) => (
        <section key={title} className="flex flex-col gap-3">
          <h3 className="text-title font-medium">{t(title)}</h3>
          <div className="rounded-lg border bg-card">
            {list.map((k) => (
              <div key={k.id} className="shortcut-row border-b px-4 py-2.5 last:border-0" data-shortcut={k.id}>
                <div className="flex items-center justify-between gap-6">
                  <label htmlFor={k.match ? `shortcut-${k.id}` : undefined} className="text-sm">{t(k.label)}</label>
                  <div className="flex shrink-0 items-center gap-2">
                    {rec?.id === k.id ? <span className="text-xs text-brand">{t("Press the new key…")}</span>
                      : <KbdGroup>{signsOf(k, keys).map((x, i) => <Kbd key={i}>{x}</Kbd>)}</KbdGroup>}
                    {rebindable(k) && <>
                      {keys[k.id] && <Button id={`shortcut-reset-${k.id}`} size="xs" variant="ghost" onClick={() => reset(k.id)}>{t("Reset")}</Button>}
                      <Button id={`shortcut-change-${k.id}`} size="xs" variant="outline" aria-pressed={rec?.id === k.id}
                        onClick={() => setRec(rec?.id === k.id ? null : k)}>{rec?.id === k.id ? t("Cancel") : t("Change")}</Button>
                    </>}
                    {k.match
                      ? <span className="flex w-12 justify-end"><Switch id={`shortcut-${k.id}`} aria-label={t(k.label)} checked={!off.includes(k.id)} onCheckedChange={(v) => turn(k.id, v)} /></span>
                      : <span className="w-12 text-right text-xs text-muted-foreground">{t("Always")}</span>}
                  </div>
                </div>
                {rec?.id === k.id && clash && <p id="shortcut-clash" role="alert" className="mt-1.5 text-xs text-destructive">{clash}</p>}
              </div>
            ))}
          </div>
        </section>
      ))}
    </div>
  )
}
