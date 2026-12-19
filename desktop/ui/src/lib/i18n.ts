// The UI's text helpers. `{name}` in a text is filled from `vars`.

import { here } from "@/lib/platform"

/** The locale dates, times and numbers are shown in: the system's when it is an English one (its own formats stay), else English. */
export const locale = () => navigator.language.startsWith("en") ? navigator.language : "en"

const fill = (s: string, vars?: Record<string, string | number>) => {
  if (vars) for (const [k, v] of Object.entries(vars)) s = s.split(`{${k}}`).join(String(v))
  return s
}

export const t = (text: string, vars?: Record<string, string | number>): string => fill(here(text), vars)

/** `n` with the right plural form: tn(n, "{n} run", "{n} runs"). */
export const tn = (n: number, one: string, other: string, vars?: Record<string, string | number>): string =>
  fill(here(n === 1 ? one : other), { n, ...vars })
