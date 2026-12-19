import { useState } from "react"
import { Input } from "@/components/ui/input"
import { t } from "@/lib/i18n"

/** The model ids a source's test listed, as checkboxes with a search; ticking one adds it to `chosen`. */
export function ModelPicker({ found, chosen, onChange }: { found: string[]; chosen: string[]; onChange: (ids: string[]) => void }) {
  const [q, setQ] = useState("")
  const shown = found.filter((m) => m.toLowerCase().includes(q.trim().toLowerCase())).slice(0, 200)
  const flip = (m: string) => onChange(chosen.includes(m) ? chosen.filter((x) => x !== m) : [...chosen, m])
  return (
    <fieldset id="prov-pick" className="flex flex-col gap-1.5 rounded-md border p-2">
      <legend className="px-1 text-xs text-muted-foreground">{t("Models the test found")}</legend>
      <Input id="prov-pick-search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Search models")} aria-label={t("Search models")} className="h-7 text-xs" />
      <div className="flex max-h-40 flex-col overflow-y-auto">
        {shown.map((m) => (
          <label key={m} className="flex items-center gap-2 px-1 py-0.5 font-mono text-xs">
            <input type="checkbox" data-model={m} checked={chosen.includes(m)} onChange={() => flip(m)} />{m}
          </label>
        ))}
      </div>
    </fieldset>
  )
}
