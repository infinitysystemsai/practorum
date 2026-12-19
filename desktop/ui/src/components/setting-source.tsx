// Where a run setting's value comes from: the open project's saved defaults win over Settings (App.tsx `runSettings`).
import { createContext, useContext } from "react"
import { Button } from "@/components/ui/button"
import { t } from "@/lib/i18n"
import type { Project } from "@/lib/tauri"

type Defaults = NonNullable<Project["defaults"]>
export const SourceContext = createContext<{ project?: Project; save?: (d: Defaults) => void }>({})

/** "project" when the open project saved its own value for one of the keys, else "global". */
export const runSource = (keys: string[], project?: Project) => keys.some((k) => project?.defaults && k in project.defaults) ? "project" : "global"

const shown = (v: unknown) => v === true ? t("On") : v === false ? t("Off") : v == null || v === "" ? t("Default") : String(v)

/** A setting's control with a tag saying whose value a run in the open project gets; Reset to global drops the project's own. */
export function Source({ k, children }: { k: string | string[]; children: React.ReactNode }) {
  const { project, save } = useContext(SourceContext), list = typeof k === "string" ? [k] : k
  if (!project) return children
  const own = runSource(list, project) === "project", d = project.defaults || {}
  return (
    <div className="flex items-center gap-2">
      <span data-source={list[0]} className="flex items-center gap-1.5 text-xs text-muted-foreground">
        <span className="rounded-sm border px-1.5 py-px">{own
          ? t("{project} project: {value}", { project: project.name, value: list.filter((x) => x in d).map((x) => shown(d[x])).join(" · ") })
          : t("Global")}</span>
        {own && save && <Button size="xs" variant="ghost" className="source-reset"
          onClick={() => save(Object.fromEntries(Object.entries(d).filter(([x]) => !list.includes(x))))}>{t("Reset to global")}</Button>}
      </span>
      {children}
    </div>
  )
}
