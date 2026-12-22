import { useEffect, useState } from "react"
import { EngineSelect } from "@/components/engine-select"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { invoke } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { toastError } from "@/lib/errors"

type Defaults = { engine?: string; budget_usd?: number; max_parallel?: number; max_per_day?: number; auto_start?: boolean; approve_plan?: boolean
  build_model?: string; plan_model?: string; review_model?: string }

/** Settings › Tracks: what a new track starts with (each one can change it in its own settings). */
export function TrackDefaults() {
  const [d, setD] = useState<Defaults | null>(null)
  useEffect(() => { invoke<Defaults>("track_defaults").then((x) => setD(x || {}), () => setD({})) }, [])
  const save = async (patch: Defaults) => {
    try { setD(await invoke<Defaults>("set_track_defaults", { patch })) } catch (e) { toastError(e, t("Could not save it")) }
  }
  if (!d) return null
  const num = (id: string, label: string, k: "budget_usd" | "max_parallel" | "max_per_day", def: number, min: number, max: number) => (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={id}>{t(label)}</Label>
      <Input id={id} type="number" min={min} max={max} defaultValue={String(d[k] ?? def)} className="max-w-40"
        onBlur={(e) => { const n = Number(e.target.value); if (Number.isFinite(n) && n !== (d[k] ?? def)) save({ [k]: n }) }} />
    </div>
  )
  return (
    <div id="ws-defaults" className="flex max-w-lg flex-col gap-5">
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="wsd-engine">{t("Lead agent")}</Label>
        <EngineSelect id="wsd-engine" lead value={d.engine || "claude-code"} onChange={(engine) => save({ engine })} />
      </div>
      <div className="grid grid-cols-3 gap-4">
        {num("wsd-budget", "Budget in USD (0 = none)", "budget_usd", 0, 0, 100000)}
        {num("wsd-parallel", "At once (1–8)", "max_parallel", 2, 1, 8)}
        {num("wsd-day", "A day (1–50)", "max_per_day", 6, 1, 50)}
      </div>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="wsd-build-model">{t("Build model")}</Label>
        <Input id="wsd-build-model" defaultValue={d.build_model || ""} placeholder={t("From Settings")} maxLength={100} className="max-w-64"
          onBlur={(e) => { if (e.target.value.trim() !== (d.build_model || "")) save({ build_model: e.target.value.trim() }) }} />
      </div>
      <div className="flex items-start justify-between gap-4">
        <div><Label htmlFor="wsd-approve">{t("Ask before building")}</Label>
          <p className="mt-1 text-xs text-muted-foreground">{t("Each run it starts stops at its plan and waits in the Inbox for your approval.")}</p></div>
        <Switch id="wsd-approve" checked={d.approve_plan !== false} onCheckedChange={(v) => save({ approve_plan: v })} />
      </div>
      <div className="flex items-start justify-between gap-4">
        <div><Label htmlFor="wsd-auto-start">{t("Start work without asking")}</Label>
          <p className="mt-1 text-xs text-muted-foreground">{t("Off: each run or chat the lead agent wants to start waits here for your approval, with its brief or prompt.")}</p></div>
        <Switch id="wsd-auto-start" checked={d.auto_start === true} onCheckedChange={(v) => save({ auto_start: v })} />
      </div>
    </div>
  )
}
