import { Select, SelectContent, SelectGroup, SelectItem, SelectLabel, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Logo } from "@/components/logos"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuLabel, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { COST, ENGINES, effortsFor, isNew, recentModels, rememberModel, retired, useModels } from "@/lib/engines"
import { providerGroups, useProviders } from "@/lib/providers"
import { cn } from "@/lib/utils"
import { t } from "@/lib/i18n"

// engine names are product names; only the reviewer's "None" is a word
const name = (e: { id: string; name: string }) => (e.id ? e.name : t(e.name))

/** Engine picker with brand marks. `none` adds a "None" choice (for the reviewer). */
export function EngineSelect({ id, value, onChange, none, className }: { id?: string; value: string; onChange: (v: string) => void; none?: boolean; className?: string }) {
  const items = [...(none ? [{ id: "", name: "None", note: "no cross-check" }] : []), ...ENGINES]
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
          <SelectItem key={e.id || "none"} value={e.id}>
            <span className="flex items-center gap-2">
              {e.id ? <Logo id={e.id} tile={false} /> : <span className="size-4" />}
              {name(e)}<span className="text-muted-foreground text-xs">{t(e.note)}</span>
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
  const list = useModels(engine).map(([id, n]): [string, string] => [id, n === "Default" ? t(n) : n])
  // a saved retired model shows as the replacement it runs as
  return <ListSelect list={list} groups={groups} label={t("Model")} {...p} value={retired(engine, p.value)?.to ?? p.value} />
}

/** Reasoning effort; off for an engine that has none (no reviewer, the fake engine). */
export function EffortSelect({ engine, ...p }: PickerProps) {
  return <ListSelect list={effortsFor(engine).map(([id, n]): [string, string] => [id, t(n)])} disabled={!engine || engine === "fake"} label={t("Reasoning effort")} {...p} />
}

/** The composer's one control for the model and the reasoning effort: "Opus 5.5 · High effort". */
export function ModelEffortMenu({ id, engine, model, effort, onModel, onEffort, open, onOpenChange, className }: {
  id?: string; engine: string; model: string; effort: string; onModel: (v: string) => void; onEffort: (v: string) => void
  open?: boolean; onOpenChange?: (o: boolean) => void; className?: string
}) {
  const groups = providerGroups(engine, useProviders())
  const list = useModels(engine).map(([id, n]): [string, string] => [id, n === "Default" ? t(n) : n])
  const all = [...list, ...groups.flatMap((g) => g.models)]
  const recent = recentModels(engine).map((v) => all.find(([id]) => id === v)).filter((x): x is [string, string] => !!x)
  const pickModel = (v: string) => { rememberModel(engine, v); onModel(v) }
  const modelName = all.find(([v]) => v === model)?.[1] || model || t("Default")
  const effortName = effortsFor(engine).find(([v]) => v === effort)?.[1]
  const noEffort = !engine || engine === "fake"
  return (
    <DropdownMenu {...(onOpenChange ? { open: !!open, onOpenChange: (o: boolean) => onOpenChange(o) } : {})}>
      <DropdownMenuTrigger render={<Button id={id} size="sm" variant="ghost" title={t("Model and reasoning effort")}
        className={cn("h-7 text-xs text-muted-foreground", className)} />}>{modelName + (effort && effortName ? " · " + t(effortName) : "")}</DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="max-h-[calc(100dvh-8rem)] w-56 overflow-y-auto">
        {recent.length > 0 && (
          <DropdownMenuGroup className="model-recent">
            <DropdownMenuLabel>{t("Recent")}</DropdownMenuLabel>
            <DropdownMenuRadioGroup value={model} onValueChange={(v) => pickModel(String(v ?? ""))}>
              {recent.map(([v, n]) => <DropdownMenuRadioItem key={"recent-" + v} value={v}>{n}</DropdownMenuRadioItem>)}
            </DropdownMenuRadioGroup>
          </DropdownMenuGroup>
        )}
        <DropdownMenuGroup>
          <DropdownMenuLabel>{t("Model")}</DropdownMenuLabel>
          <DropdownMenuRadioGroup value={model} onValueChange={(v) => pickModel(String(v ?? ""))}>
            {list.map(([v, n]) => <DropdownMenuRadioItem key={v || "default"} value={v}>{n}
              {isNew(v) && <span className="model-new ml-1.5 rounded-sm bg-brand/15 px-1 text-micro font-medium text-foreground">{t("new")}</span>}
              {COST[v] && <span className="model-cost ml-auto pl-2 font-mono text-xs text-muted-foreground" title={t("Relative cost per token: $ least, $$$ most")}
                aria-label={t("relative cost {cost}", { cost: COST[v] })}>{COST[v]}</span>}</DropdownMenuRadioItem>)}
          </DropdownMenuRadioGroup>
        </DropdownMenuGroup>
        {groups.map((g) => (
          <DropdownMenuGroup key={g.id}>
            <DropdownMenuLabel>{g.name}</DropdownMenuLabel>
            <DropdownMenuRadioGroup value={model} onValueChange={(v) => pickModel(String(v ?? ""))}>
              {g.models.map(([v, n]) => <DropdownMenuRadioItem key={v} value={v}>{n}</DropdownMenuRadioItem>)}
            </DropdownMenuRadioGroup>
          </DropdownMenuGroup>
        ))}
        <DropdownMenuSeparator />
        <DropdownMenuGroup>
          <DropdownMenuLabel>{t("Reasoning effort")}</DropdownMenuLabel>
          <DropdownMenuRadioGroup value={effort} onValueChange={(v) => onEffort(String(v ?? ""))}>
            {effortsFor(engine).map(([v, n]) => <DropdownMenuRadioItem key={v || "default"} value={v} disabled={noEffort}>{t(n)}</DropdownMenuRadioItem>)}
          </DropdownMenuRadioGroup>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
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
