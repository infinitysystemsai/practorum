import { Select, SelectContent, SelectGroup, SelectItem, SelectLabel, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Logo } from "@/components/logos"
import { Button } from "@/components/ui/button"
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command"
import { Popover } from "@base-ui/react/popover"
import { Slider } from "@base-ui/react/slider"
import { useState } from "react"
import { toast } from "sonner"
import { ENGINES, effortLevels, effortsFor, engineName, retired, startLevel, useModels } from "@/lib/engines"
import { chatDefaults, loadSettings, saveSettings } from "@/lib/settings"
import { providerGroups, useProviders } from "@/lib/providers"
import { cn } from "@/lib/utils"
import { t } from "@/lib/i18n"
import { agentAllowed, useManaged } from "@/lib/managed"

// engine names are product names; only the reviewer's "None" is a word
const name = (e: { id: string; name: string }) => (e.id ? e.name : t(e.name))

/** Engine picker with brand marks. `none` adds a "None" choice (for the reviewer); `lead`: for a track's lead agent, which Grok Build cannot be yet. */
export function EngineSelect({ id, value, onChange, none, lead, className }: { id?: string; value: string; onChange: (v: string) => void; none?: boolean; lead?: boolean; className?: string }) {
  useManaged()
  const items = [...(none ? [{ id: "", name: "None", note: "no cross-check" }] : []), ...ENGINES.filter((e) => !lead || e.id !== "grok")]
  return (
    <Select items={items.map((e) => ({ value: e.id, label: name(e) }))} value={value} onValueChange={(v) => onChange(String(v ?? ""))}>
      <SelectTrigger id={id} className={cn("w-full", className)}>
        <SelectValue>{(v: string) => {
          const e = items.find((x) => x.id === v)
          return <span className="flex items-center gap-2">{v ? <Logo id={v} tile={false} /> : null}{e ? name(e) : t("Choose")}</span>
        }}</SelectValue>
      </SelectTrigger>
      <SelectContent>
        {items.map((e) => (
          <SelectItem key={e.id || "none"} value={e.id} disabled={!agentAllowed(e.id)}>
            <span className="flex items-center gap-2">
              {e.id ? <Logo id={e.id} tile={false} /> : <span className="size-4" />}
              {name(e)}<span className="text-muted-foreground text-xs">{agentAllowed(e.id) ? t(e.note) : t("Set by your organization")}</span>
            </span>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

type PickerProps = { id?: string; engine: string; value: string; onChange: (v: string) => void; className?: string; label?: string
                     open?: boolean; onOpenChange?: (o: boolean) => void }  // open: a shortcut can open the list

/** The engine's own models, then the models of each model source that works with it, under its name. */
export function ModelSelect({ engine, ...p }: PickerProps) {
  const groups = providerGroups(engine, useProviders())
  // model names are names; only the engine default is a word
  const list = useModels(engine).map(([id, n]): [string, string] => [id, id ? n : t(n)])
  // a saved retired model shows as the replacement it runs as
  return <ListSelect list={list} groups={groups} label={t("Model")} {...p} value={retired(engine, p.value)?.to ?? p.value} />
}

/** Reasoning effort; off for an engine that has none (no reviewer, the fake engine). */
export function EffortSelect({ engine, ...p }: PickerProps) {
  return <ListSelect list={effortsFor(engine).map(([id, n]): [string, string] => [id, t(n)])} disabled={!engine || engine === "fake"} label={t("Reasoning effort")} {...p} />
}

/** The composer's one control for the model and the reasoning effort: "Opus 5.5 · High effort". A search box, the
 *  engine's own models, then each model source under its own heading, and the effort as a slider. */
export function ModelEffortMenu({ id, engine, model, effort, onModel, onEffort, open, onOpenChange, className }: {
  id?: string; engine: string; model: string; effort: string; onModel: (v: string) => void; onEffort: (v: string) => void
  open?: boolean; onOpenChange?: (o: boolean) => void; className?: string
}) {
  const groups = providerGroups(engine, useProviders())
  const list = useModels(engine).map(([id, n]): [string, string] => [id, id ? n : t(n)])
  const source = groups.find((g) => g.models.some(([v]) => v === model))
  const modelName = [...list, ...groups.flatMap((g) => g.models)].find(([v]) => v === model)?.[1] || model || t("Engine's choice")
  const levels = effortLevels(engine), noEffort = !engine || engine === "fake"
  const effortName = effortsFor(engine).find(([v]) => v === effort)?.[1]
  const at = Math.max(0, levels.findIndex(([v]) => v === effort))
  const [, saved] = useState(0)   // a default saved here draws the marks again
  const def = chatDefaults(engine)
  const setDefault = (p: { model?: string; effort?: string }) => {
    const s = loadSettings(); saveSettings({ ...s, chat: { ...s.chat, [engine]: { ...s.chat?.[engine], ...p } } }); saved((n) => n + 1)
    toast(t("New chats start with this"))
  }
  const row = ([v, n]: [string, string], keys: string[]) => (
    <CommandItem key={v || "engine"} value={v || "engine"} keywords={[n, ...keys]} data-checked={v === model} className="model-item group/model" onSelect={() => onModel(v)}>
      <span className="min-w-0 truncate">{n}</span>
      {v === def.model ? <span className="model-default ml-auto text-micro text-muted-foreground">{t("default")}</span>
        : <button type="button" className="model-set-default ml-auto hidden rounded-sm px-1 text-micro text-muted-foreground hover:bg-background hover:text-foreground group-hover/model:inline group-data-[selected=true]/model:inline"
            onPointerDown={(e) => e.stopPropagation()} onClick={(e) => { e.stopPropagation(); setDefault({ model: v }) }}>{t("Set as default")}</button>}
    </CommandItem>
  )
  const heading = "**:[[cmdk-group-heading]]:sticky **:[[cmdk-group-heading]]:top-0 **:[[cmdk-group-heading]]:z-10 **:[[cmdk-group-heading]]:bg-popover **:[[cmdk-group-heading]]:text-micro **:[[cmdk-group-heading]]:uppercase **:[[cmdk-group-heading]]:tracking-wide **:[[cmdk-group-heading]]:truncate"
  return (
    <Popover.Root {...(onOpenChange ? { open: !!open, onOpenChange: (o: boolean) => onOpenChange(o) } : {})}>
      <Popover.Trigger render={<Button id={id} size="sm" variant="ghost" title={t("Model and reasoning effort")} aria-haspopup="dialog"
        className={cn("h-7 text-xs text-muted-foreground", className)} />}>{[modelName, source?.name, effort && effortName ? t(effortName) : ""].filter(Boolean).join(" · ")}</Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner className="isolate z-50 outline-none" align="start" sideOffset={4}>
          <Popover.Popup id="model-menu" aria-label={t("Model and reasoning effort")} className="z-50 flex max-h-(--available-height) w-64 flex-col overflow-hidden rounded-lg bg-popover text-popover-foreground shadow-md ring-1 ring-foreground/10 outline-none">
            <Command loop className="min-h-0 flex-1 rounded-none! bg-transparent">
              <CommandInput placeholder={t("Search models")} aria-label={t("Search models")} autoFocus />
              <CommandList className="max-h-80">
                <CommandEmpty>{t("No models found")}</CommandEmpty>
                <CommandGroup heading={`${engineName(engine)} · ${t("your account")}`} className={cn("model-own", heading)}>
                  {list.map((m) => row(m, [engineName(engine)]))}
                </CommandGroup>
                {groups.map((g) => (
                  <CommandGroup key={g.id} heading={g.name === g.kind ? g.name : `${g.name} · ${g.kind}`} className={cn("model-source", heading)}>
                    {g.models.map((m) => row(m, [g.name, g.kind]))}
                  </CommandGroup>
                ))}
              </CommandList>
            </Command>
            <div className="model-effort border-t px-3 pt-2 pb-3">
              <div className="mb-2 flex items-center text-xs">
                <span className="font-medium">{t("Effort")}</span>
                <span className="model-effort-name ml-auto text-muted-foreground">{noEffort ? t("None") : t(levels[at][1]).replace(/ effort$/, "")}</span>
              </div>
              <Slider.Root id="model-effort" value={at} min={0} max={levels.length - 1} step={1} disabled={noEffort} onValueChange={(i) => onEffort(levels[i as number][0])}>
                <Slider.Control className="flex h-4 w-full touch-none items-center select-none data-disabled:opacity-50">
                  <Slider.Track className="relative h-1.5 w-full rounded-full bg-muted">
                    {levels.map(([v], i) => <span key={v} aria-hidden className="absolute top-1/2 size-1 -translate-x-1/2 -translate-y-1/2 rounded-full bg-muted-foreground/50" style={{ left: `${(i / (levels.length - 1)) * 100}%` }} />)}
                    <Slider.Indicator className="rounded-full bg-brand" />
                    <Slider.Thumb aria-label={t("Effort")} getAriaValueText={(_, i) => t(levels[i]?.[1] ?? "")}
                      className="size-4 rounded-full border bg-background shadow-sm outline-none focus-visible:ring-3 focus-visible:ring-ring/50" />
                  </Slider.Track>
                </Slider.Control>
              </Slider.Root>
              {!noEffort && effort !== startLevel(engine, def.effort) && (
                <button type="button" className="model-effort-default mt-2 text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" onClick={() => setDefault({ effort })}>
                  {t("Save as default for new chats")}</button>
              )}
            </div>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  )
}

type Group = { id: string; name: string; models: [string, string][] }
function ListSelect({ id, list, groups = [], value, onChange, className, disabled, label, open, onOpenChange }: Omit<PickerProps, "engine"> & { list: [string, string][]; groups?: Group[]; disabled?: boolean }) {
  const all = [...list, ...groups.flatMap((g) => g.models)]
  return (
    <Select items={all.map(([value, label]) => ({ value, label }))} value={value} onValueChange={(v) => onChange(String(v ?? ""))} disabled={disabled || all.length < 2}
      {...(onOpenChange ? { open: !!open, onOpenChange: (o: boolean) => onOpenChange(o) } : {})}>
      <SelectTrigger id={id} aria-label={label} className={cn("w-full", className)}><SelectValue /></SelectTrigger>
      <SelectContent>
        {list.map(([id, name]) => <SelectItem key={id || "default"} value={id}>{name}</SelectItem>)}
        {groups.map((g) => (
          <SelectGroup key={g.id} className="model-source">
            <SelectLabel>{g.name}</SelectLabel>
            {g.models.map(([id, name]) => <SelectItem key={id} value={id}>{name}</SelectItem>)}
          </SelectGroup>
        ))}
      </SelectContent>
    </Select>
  )
}
