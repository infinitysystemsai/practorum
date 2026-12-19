import { useEffect, useMemo, useRef, useState } from "react"
import { Combobox } from "@base-ui/react/combobox"
import { Copy, FileUp, ImagePlus, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Textarea } from "@/components/ui/textarea"
import { accentSwatches, CODE_FONTS, PRESETS, UI_FONTS } from "@/lib/appearance"
import { HeroLogo, IMAGE_CAP, LOGO_CAP, LOGO_TYPES, LOGOS, LOOKS, lookBackground } from "@/components/new-chat-hero"
import { t } from "@/lib/i18n"
import type { Settings } from "@/lib/settings"
import { invoke } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { Section } from "@/views/settings-view"

type Theme = Partial<Settings>
const THEME_KEYS = ["preset", "accent", "uiFont", "codeFont", "chatLook"] as const
const ids = (l: { id: string }[] | [string, string][]) => l.map((x) => Array.isArray(x) ? x[0] : x.id)
const MAC_FONT = /^mac:[^"\\\x00-\x1f]{1,100}$/   // a font installed on the Mac, by family name
const DATA_URL = /^data:image\/(png|jpeg|gif|webp);base64,[A-Za-z0-9+/]+=*$/

/** The look a theme file carries: preset, accent, fonts and the new-chat screen. */
export const themeOf = (s: Settings): Theme => Object.fromEntries(THEME_KEYS.filter((k) => s[k] !== undefined).map((k) => [k, s[k]]))

/** A theme file's settings, or why it is refused: every key and value is checked before anything changes. */
export function parseTheme(text: string): { theme: Theme } | { error: string } {
  let o: unknown
  try { o = JSON.parse(text) } catch { return { error: t("This is not valid JSON.") } }
  if (!o || typeof o !== "object" || Array.isArray(o)) return { error: t("A theme is a JSON object.") }
  const bad = (key: string) => ({ error: t("The value of {key} is not one the app knows.", { key }) })
  for (const [k, v] of Object.entries(o)) {
    if (!(THEME_KEYS as readonly string[]).includes(k)) return { error: t("Unknown key: {key}. A theme holds only {keys}.", { key: k, keys: THEME_KEYS.join(", ") }) }
    if (k === "accent") {
      // the same colors appearance.js accepts; a custom one is made readable when it is applied
      if (typeof v !== "string" || !(v === "" || accentSwatches().some(([id]) => id === v) || /^#[0-9a-f]{6}$/i.test(v)))
        return { error: t("Not a color: {value}. Use a swatch name or #rrggbb.", { value: String(v) }) }
    } else if (k === "chatLook") {
      if (!v || typeof v !== "object" || Array.isArray(v)) return bad(k)
      for (const [lk, lv] of Object.entries(v)) {
        const ok = typeof lv === "string" && (lk === "look" ? ids(LOOKS).includes(lv) : lk === "logo" ? true /* an old built-in mark shows as the app's */
          : lk === "image" ? DATA_URL.test(lv) && lv.length < IMAGE_CAP * 1.4 : lk === "logoImage" ? DATA_URL.test(lv) && lv.length < LOGO_CAP * 1.4 : false)
        if (!ok) return bad(`chatLook.${lk}`)
      }
    } else if (typeof v !== "string" || !(ids(k === "preset" ? PRESETS : k === "uiFont" ? UI_FONTS : CODE_FONTS).includes(v) || k !== "preset" && MAC_FONT.test(v))) return bad(k)
  }
  return { theme: o as Theme }
}

let macFonts: Promise<string[]> | undefined   // asked once while it finds fonts: the first scan takes the core some 20 s
type Font = { value: string; label: string }
type FontGroup = { value: string; items: Font[] }

/** A font field: the built-in fonts, then the ones installed on this Mac, searchable by name. */
export function FontPick({ id, label, value, builtIn, onChange }: { id: string; label: string; value: string; builtIn: [string, string][]; onChange: (v: string) => void }) {
  const [mac, setMac] = useState<string[]>([])
  useEffect(() => {
    (macFonts ??= invoke<string[]>("list_fonts").then((f) => f || [], () => [])).then((f) => { if (!f.length) macFonts = undefined; setMac(f) })
  }, [])
  const groups = useMemo((): FontGroup[] => [
    { value: t("Built in"), items: builtIn.map(([v, name]) => ({ value: v, label: t(name) })) },
    { value: t("On this Mac"), items: mac.map((f) => ({ value: "mac:" + f, label: f })) },
  ].filter((g) => g.items.length), [builtIn, mac])
  const selected = groups.flatMap((g) => g.items).find((f) => f.value === value) ?? (value.startsWith("mac:") ? { value, label: value.slice(4) } : null)
  return (
    <Combobox.Root items={groups} value={selected} onValueChange={(f: Font | null) => { if (f) onChange(f.value) }} isItemEqualToValue={(a: Font, b: Font) => a.value === b.value}>
      <Combobox.Input id={id} aria-label={label} placeholder={t("Search fonts")}
        className="h-8 w-48 rounded-lg border border-input bg-transparent px-2.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30" />
      <Combobox.Portal>
        <Combobox.Positioner sideOffset={4} className="isolate z-50">
          <Combobox.Popup className="max-h-72 w-(--anchor-width) min-w-48 overflow-y-auto rounded-lg bg-popover p-1 text-popover-foreground shadow-md ring-1 ring-foreground/10">
            <Combobox.Empty className="px-1.5 text-sm text-muted-foreground empty:hidden">{t("No font matches")}</Combobox.Empty>
            <Combobox.List>
              {(g: FontGroup) => (
                <Combobox.Group key={g.value} items={g.items}>
                  <Combobox.GroupLabel className="px-1.5 py-1 text-xs text-muted-foreground">{g.value}</Combobox.GroupLabel>
                  <Combobox.Collection>
                    {(f: Font) => <Combobox.Item key={f.value} value={f} className="cursor-default rounded-md px-1.5 py-1 text-sm outline-none select-none data-highlighted:bg-accent data-highlighted:text-accent-foreground data-selected:font-medium">{f.label}</Combobox.Item>}
                  </Combobox.Collection>
                </Combobox.Group>
              )}
            </Combobox.List>
          </Combobox.Popup>
        </Combobox.Positioner>
      </Combobox.Portal>
    </Combobox.Root>
  )
}

/** Appearance: the new-chat screen's look. */
export function AppearanceExtra({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  const file = useRef<HTMLInputElement>(null), logoFile = useRef<HTMLInputElement>(null)
  const themeFile = useRef<HTMLInputElement>(null)
  const [json, setJson] = useState(""), [error, setError] = useState("")
  function importTheme(text: string) {
    const r = parseTheme(text)
    if ("error" in r) { setError(r.error); return }
    setError("")
    set(Object.fromEntries(THEME_KEYS.map((k) => [k, r.theme[k]])))   // a key the file leaves out goes back to its default
    toast.success(t("Theme imported"))
  }
  const look = s.chatLook || {}, current = look.image ? "image" : look.look || "wave", logo = look.logoImage ? "image" : "practorum"
  function pickImage(f: File | undefined, cap: number, key: "image" | "logoImage") {
    if (!f) return
    if (!LOGO_TYPES.includes(f.type)) { toast.error(t("Pick an image file")); return }
    if (f.size > cap) { toast.error(t("The image is too big: {kb} KB at most", { kb: cap / 1024 })); return }
    const r = new FileReader()
    r.onload = () => set({ chatLook: { ...look, [key]: String(r.result) } })
    r.readAsDataURL(f)
  }
  return <>
    <Section title="New chat screen" description="The logo and background a new chat opens with.">
      <div id="logo-picker" className="flex flex-wrap gap-2" role="group" aria-label={t("New chat logo")}>
        {LOGOS.map((l) => (
          <button key={l.id} data-logo={l.id} aria-pressed={logo === l.id} aria-label={t(l.name)} title={t(l.name)} onClick={() => set({ chatLook: { ...look, logo: l.id, logoImage: undefined } })}
            className={cn("logo rounded-xl border p-1 hover:border-foreground/20", logo === l.id && "border-brand ring-1 ring-brand")}><HeroLogo look={{ logo: l.id }} className="size-10" /></button>
        ))}
        <button data-logo="image" aria-pressed={logo === "image"} aria-label={t("Your logo")} title={t("Your logo")} onClick={() => logoFile.current?.click()}
          className={cn("logo rounded-xl border p-1 hover:border-foreground/20", logo === "image" && "border-brand ring-1 ring-brand")}>
          {look.logoImage ? <HeroLogo look={look} className="size-10" />
            : <span className="flex size-10 items-center justify-center rounded-2xl border border-dashed text-muted-foreground"><ImagePlus className="size-4" /></span>}
        </button>
      </div>
      <input ref={logoFile} id="logo-file" type="file" accept={LOGO_TYPES.join(",")} className="sr-only" tabIndex={-1} aria-label={t("Pick a logo image")}
        onChange={(e) => { pickImage(e.target.files?.[0], LOGO_CAP, "logoImage"); e.target.value = "" }} />
      {look.logoImage && <Button id="logo-clear" size="xs" variant="ghost" className="self-start" onClick={() => set({ chatLook: { ...look, logoImage: undefined } })}><X />{t("Remove the logo image")}</Button>}
      <p className="text-xs text-muted-foreground">{t("The logo: a built-in mark, or your own square PNG, JPEG, GIF or WebP of {kb} KB at most.", { kb: LOGO_CAP / 1024 })}</p>
      <div id="look-picker" className="grid grid-cols-3 gap-3 sm:grid-cols-6" role="group" aria-label={t("New chat look")}>
        {LOOKS.map((l) => (
          <button key={l.id} data-look={l.id} aria-pressed={current === l.id} onClick={() => set({ chatLook: { ...look, look: l.id, image: undefined } })}
            className={cn("look flex flex-col gap-1.5 rounded-lg border p-1.5 text-left text-xs hover:border-foreground/20", current === l.id && "border-brand ring-1 ring-brand")}>
            <span className="h-12 rounded-md border bg-background" style={l.bg ? { background: l.bg } : undefined} />{t(l.name)}
          </button>
        ))}
        <button data-look="image" aria-pressed={current === "image"} onClick={() => file.current?.click()}
          className={cn("look flex flex-col gap-1.5 rounded-lg border p-1.5 text-left text-xs hover:border-foreground/20", current === "image" && "border-brand ring-1 ring-brand")}>
          <span className="flex h-12 items-center justify-center rounded-md border bg-background text-muted-foreground" style={look.image ? { background: lookBackground(look) } : undefined}>
            {!look.image && <ImagePlus className="size-4" />}</span>{t("Your image")}
        </button>
      </div>
      <input ref={file} id="look-file" type="file" accept="image/png,image/jpeg,image/gif,image/webp" className="sr-only" tabIndex={-1} aria-label={t("Pick an image")}
        onChange={(e) => { pickImage(e.target.files?.[0], IMAGE_CAP, "image"); e.target.value = "" }} />
      {look.image && <Button id="look-clear" size="xs" variant="ghost" className="self-start" onClick={() => set({ chatLook: { ...look, image: undefined, look: "wave" } })}><X />{t("Remove the image")}</Button>}
      <p className="text-xs text-muted-foreground">{t("A PNG, JPEG, GIF or WebP of {kb} KB at most, kept in the app's settings on this Mac.", { kb: IMAGE_CAP / 1024 })}</p>
    </Section>
    <Section title="Theme file" description="Copy this look as JSON to keep or share it, or paste or open one to use it: the preset, accent, fonts and new-chat screen.">
      <div className="flex flex-wrap gap-2">
        <Button id="theme-copy" size="sm" variant="outline"
          onClick={() => navigator.clipboard.writeText(JSON.stringify(themeOf(s), null, 2)).then(() => toast.success(t("Copied")), () => toast.error(t("Could not copy")))}>
          <Copy />{t("Copy theme as JSON")}</Button>
        <Button id="theme-open" size="sm" variant="outline" onClick={() => themeFile.current?.click()}><FileUp />{t("Open a theme file…")}</Button>
      </div>
      <input ref={themeFile} id="theme-file" type="file" accept="application/json,.json" className="sr-only" tabIndex={-1} aria-label={t("Pick a theme file")}
        onChange={(e) => { e.target.files?.[0]?.text().then((x) => { setJson(x); importTheme(x) }); e.target.value = "" }} />
      <Textarea id="theme-json" value={json} onChange={(e) => setJson(e.target.value)} aria-label={t("Theme JSON")} aria-invalid={!!error || undefined}
        aria-describedby={error ? "theme-error" : undefined} placeholder={t("Paste a theme here")} className="max-h-48 font-mono text-xs" />
      {error && <p id="theme-error" role="alert" className="text-sm text-destructive">{error}</p>}
      <Button id="theme-import" size="sm" className="self-start" disabled={!json.trim()} onClick={() => importTheme(json)}>{t("Import theme")}</Button>
    </Section>
  </>
}
