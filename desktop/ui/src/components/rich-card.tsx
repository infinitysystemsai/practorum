// Rich cards in transcripts. An agent prints a fenced block with the language `practorum-card` holding one
// JSON object; it shows as a card instead of code. The JSON is parsed defensively: anything unknown or
// malformed shows as the plain code it is, and no field is ever rendered as HTML.
//
//   {"type": "table",   "title"?, "columns"?: [..], "rows": [[..], ..] | [{..}, ..]}
//   {"type": "json",    "title"?, "data": <any JSON>}                 a list of objects shows as a table
//   {"type": "chart",   "title"?, "kind"?: "bar" | "line", "unit"?, "series": [{"label", "value"}, ..]}
//   {"type": "image",   "src": "data:image/png;base64,..", "alt"?}     png, jpeg, gif or webp data only
//   {"type": "email",   "to", "cc"?, "bcc"?, "subject", "body"}        a draft to copy or open in Mail or Gmail, never sent
//   {"type": "setting", "key", "value", "reason"?}                     a proposed Practorum setting: Apply asks first
//   {"type": "setting", "changes": [{"key", "value", "reason"?}, ..], "reason"?}   several at once, applied together
//   {"type": "html",    "title"?, "html"}                              a static page in a frame that runs nothing
import { createContext, useContext, useState } from "react"
import { BarChart3, Check, Code2, Image as ImageIcon, Mail, Settings2, Table2 } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle } from "@/components/ui/dialog"
import { loadSettings, type Settings } from "@/lib/settings"
import { download, invoke, openUrl } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { t, tn } from "@/lib/i18n"
import { toast } from "sonner"
import { ScriptChart, SCRIPT_MAX, scriptDoc } from "@/components/script-chart"
import { errorText } from "@/lib/errors"

const MAX_ROWS = 200, MAX_COLS = 20, MAX_POINTS = 60
type Json = null | boolean | number | string | Json[] | { [k: string]: Json }
const isObj = (v: unknown): v is Record<string, Json> => !!v && typeof v === "object" && !Array.isArray(v)
const text = (v: unknown, n = 500) => (typeof v === "string" ? v : v == null ? "" : typeof v === "object" ? JSON.stringify(v) : String(v)).slice(0, n)

/** Rows and columns for a list of objects, a list of lists or a flat object; null when it is not a table. */
export function tableOf(data: unknown, columns?: unknown): { cols: string[]; rows: string[][] } | null {
  if (Array.isArray(data) && data.length) {
    if (data.every(isObj)) {
      const cols = [...new Set(data.slice(0, MAX_ROWS).flatMap((r) => Object.keys(r)))].slice(0, MAX_COLS)
      return { cols, rows: data.slice(0, MAX_ROWS).map((r) => cols.map((c) => text(r[c]))) }
    }
    if (data.every(Array.isArray)) {
      const width = Math.min(MAX_COLS, Math.max(...data.slice(0, MAX_ROWS).map((r) => r.length)))   // only the rows shown: a spread of 130,000 overflows the stack
      const cols = Array.isArray(columns) ? columns.slice(0, width).map((c) => text(c, 100)) : []
      while (cols.length < width) cols.push("")
      return { cols, rows: data.slice(0, MAX_ROWS).map((r) => cols.map((_, i) => text(r[i]))) }
    }
    return null
  }
  if (isObj(data) && Object.keys(data).length && Object.values(data).every((v) => !isObj(v) && !Array.isArray(v)))
    return { cols: [t("Key"), t("Value")], rows: Object.entries(data).slice(0, MAX_ROWS).map(([k, v]) => [k, text(v)]) }
  return null
}

export function DataTable({ t: tbl, more }: { t: NonNullable<ReturnType<typeof tableOf>>; more?: number }) {
  const head = tbl.cols.some(Boolean)
  return (
    <div className="data-table max-h-80 overflow-auto rounded-md border" tabIndex={0} role="region" aria-label={t("Table")}>
      <table className="w-full border-collapse text-xs">
        {head && <thead className="sticky top-0 bg-muted text-left"><tr>{tbl.cols.map((c, i) => <th key={i} className="border-b px-2 py-1 font-medium">{c}</th>)}</tr></thead>}
        <tbody>{tbl.rows.map((r, i) => <tr key={i} className="border-b last:border-0">{r.map((c, j) => <td key={j} className="px-2 py-1 align-top break-words">{c}</td>)}</tr>)}</tbody>
      </table>
      {!!more && <p className="px-2 py-1 text-xs text-muted-foreground">{tn(more, "{n} more rows not shown", "{n} more rows not shown")}</p>}
    </div>
  )
}

/** A bar or line chart of a short series, in plain SVG (also the Insights tab's bars). */
export function Chart({ points, kind, unit }: { points: { label: string; value: number }[]; kind: string; unit: string }) {
  const W = 320, H = 150, L = 34, B = 22, T = 8
  const max = Math.max(0, ...points.map((p) => p.value)), min = Math.min(0, ...points.map((p) => p.value))
  const span = max - min || 1, y = (v: number) => T + (H - T - B) * (1 - (v - min) / span)
  const step = (W - L) / points.length, x = (i: number) => L + step * i + step / 2
  const fmt = (v: number) => `${Number.isInteger(v) ? v : v.toFixed(2)}${unit}`
  const labels = points.length <= 12
  return (
    <svg viewBox={`0 0 ${W} ${H}`} className="chart w-full max-w-xl" role="img"
      aria-label={points.slice(0, 30).map((p) => `${p.label}: ${fmt(p.value)}`).join(", ")}>
      <line x1={L} x2={W} y1={y(0)} y2={y(0)} className="stroke-border" />
      <text x={L - 4} y={y(max) + 4} textAnchor="end" className="fill-muted-foreground text-micro">{fmt(max)}</text>
      {min < 0 && <text x={L - 4} y={y(min) + 4} textAnchor="end" className="fill-muted-foreground text-micro">{fmt(min)}</text>}
      {kind === "line" ? (
        <>
          <polyline fill="none" strokeWidth={2} className="stroke-brand" points={points.map((p, i) => `${x(i)},${y(p.value)}`).join(" ")} />
          {points.map((p, i) => <circle key={i} cx={x(i)} cy={y(p.value)} r={2.5} className="fill-brand"><title>{`${p.label}: ${fmt(p.value)}`}</title></circle>)}
        </>
      ) : points.map((p, i) => (
        <rect key={i} x={x(i) - step * 0.35} width={step * 0.7} y={Math.min(y(p.value), y(0))} height={Math.max(1, Math.abs(y(p.value) - y(0)))} rx={2} className="fill-brand">
          <title>{`${p.label}: ${fmt(p.value)}`}</title>
        </rect>
      ))}
      {labels && points.map((p, i) => <text key={i} x={x(i)} y={H - 6} textAnchor="middle" className="fill-muted-foreground text-micro">{p.label.slice(0, 10)}</text>)}
    </svg>
  )
}

type Risk = "plain" | "visible" | "safety"
type Proposal = { label: string; page: string; section: string; risk: Risk; ok: (v: unknown) => boolean; show?: Record<string, string> }
const oneOf = (show: Record<string, string>) => ({ ok: (v: unknown) => typeof v === "string" && v in show, show })
const bool = { ok: (v: unknown) => typeof v === "boolean", show: { true: "On", false: "Off" } }
const at = (page: string, section: string, risk: Risk) => ({ page, section, risk })
/** The settings an agent may propose: plain preferences, and visible ones (the look, notifications, run limits).
 *  Safety ones are listed only to say where they live: they are always refused. */
export const SETTING_PROPOSALS: Record<string, Proposal> = {
  theme: { label: "Theme", ...at("Appearance", "Theme", "visible"), ...oneOf({ dark: "Dark", light: "Light", system: "System" }) },
  textSize: { label: "Text size", ...at("Appearance", "Look and feel", "plain"), ...oneOf({ s: "Small", m: "Medium", l: "Large" }) },
  density: { label: "Tool rows", ...at("Appearance", "Look and feel", "plain"), ...oneOf({ comfortable: "Comfortable", compact: "Compact" }) },
  reduceMotion: { label: "Reduce motion", ...at("Appearance", "Look and feel", "plain"), ...oneOf({ system: "System", on: "On", off: "Off" }) },
  sidebarGroup: { label: "Group the list by", ...at("Sidebar", "List", "plain"), ...oneOf({ none: "Nothing", status: "Status", project: "Project" }) },
  confirmStop: { label: "Ask before stopping a turn or a run", ...at("Chats", "Composer", "visible"), ...bool },
  notifyBackgroundOnly: { label: "Notify only when the app is in the background", ...at("Notifications", "When and how", "visible"), ...bool },
  // a card may change a limit, never turn it off (0): that is the user's own choice in Settings
  budgetUsd: { label: "Run cost cap (USD, 0 = none)", ...at("General", "Run limits", "visible"), ok: (v) => typeof v === "number" && v > 0 && v <= 10000 },
  idleMinutes: { label: "Stop a build after minutes without output (0 = never)", ...at("General", "Run limits", "visible"),
    ok: (v) => Number.isInteger(v) && (v as number) >= 1 && (v as number) <= 1440 },
  sandbox: { label: "Sandbox the build agent and the checks", ...at("General", "Safety", "safety"), ...bool },
  approvePlan: { label: "Show me the plan before anything is built", ...at("General", "Safety", "safety"), ...bool },
  mergeApproval: { label: "Ask me before a merge", ...at("General", "Safety", "safety"), ok: () => true },
  readiness: { label: "Check readiness before building", ...at("General", "Safety", "safety"), ok: () => true },
  readinessTests: { label: "Block on failing tests in the readiness check", ...at("General", "Safety", "safety"), ...bool },
  autoPr: { label: "Open a pull request when a run finishes", ...at("General", "Safety", "safety"), ...bool },
  allowNoE2e: { label: "Allow plans without an end-to-end check", ...at("General", "Run limits", "safety"), ...bool },
  allowNotes: { label: "Don't block on left-undone notes", ...at("General", "Run limits", "safety"), ...bool },
}
export const validSetting = (key: unknown, value: unknown): key is keyof Settings =>
  typeof key === "string" && Object.hasOwn(SETTING_PROPOSALS, key) && SETTING_PROPOSALS[key].risk !== "safety" && SETTING_PROPOSALS[key].ok(value)
const showValue = (key: string, v: unknown) => {
  const s = SETTING_PROPOSALS[key]?.show?.[String(v)]
  return v === undefined ? t("Default") : s !== undefined ? t(s) : text(v, 60)
}
const RISK: Record<Risk, string> = { plain: "Plain", visible: "Visible", safety: "Safety" }
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

type Change = { key: string; value: Json; reason: string }
/** The chat a card is shown in ("" elsewhere): an applied settings card writes its receipt there. */
export const CardChat = createContext("")
type RowState = "ready" | "refused" | "conflict" | "applied"

/** One or more proposed settings. The value each had when the card showed is kept: on Apply a setting changed since
 *  is skipped as a conflict, the rest are written at once through the app's own setter. One that is already set shows as applied. */
function SettingCard({ changes, reason }: { changes: Change[]; reason: string }) {
  const [asking, setAsking] = useState(false)
  const [seen] = useState(() => { const s = loadSettings() as Record<string, unknown>; return changes.map((c) => s[c.key]) })
  const [states, setStates] = useState<RowState[]>(() => changes.map((c, i) => !validSetting(c.key, c.value) ? "refused" : same(seen[i], c.value) ? "applied" : "ready"))
  const [done, setDone] = useState<"" | "applied" | "ignored">(states.includes("ready") ? "" : "applied")
  const ready = changes.filter((_, i) => states[i] === "ready"), single = changes.length === 1 && ready.length === 1
  const label = (k: string) => SETTING_PROPOSALS[k] ? t(SETTING_PROPOSALS[k].label) : k
  const chat = useContext(CardChat)
  /** One line for the thread: what changed, and what was skipped because it changed after the proposal. */
  const receipt = (next: RowState[]) => {
    const list = (st: RowState) => changes.filter((_, i) => states[i] === "ready" && next[i] === st)
    const changed = list("applied").map((c) => `${label(c.key)} → ${showValue(c.key, c.value)}`).join(", ")
    const skipped = list("conflict").map((c) => label(c.key)).join(", ")
    return [changed ? t("Settings changed: {list}", { list: changed }) : t("No setting changed"),
            skipped && t("skipped, changed after the proposal: {list}", { list: skipped })].filter(Boolean).join(" · ")
  }
  const apply = () => {
    setAsking(false)
    const now = loadSettings() as Record<string, unknown>
    const next = states.map((st, i): RowState => st !== "ready" ? st : same(now[changes[i].key], seen[i]) ? "applied" : "conflict")
    const accepted = Object.fromEntries(changes.filter((_, i) => states[i] === "ready" && next[i] === "applied").map((c) => [c.key, c.value]))
    const detail = { changes: accepted, applied: false }
    if (Object.keys(accepted).length) {
      dispatchEvent(new CustomEvent("practorum:apply-setting", { detail }))  // App applies them with the setter Settings uses
      if (!detail.applied) { toast.error(t("Could not change the setting")); return }
    }
    setStates(next); setDone("applied")
    if (chat) invoke("chat_note", { id: chat, text: receipt(next) }).catch((e) => toast.error(t("Could not save the receipt in the chat: {error}", { error: errorText(e) })))
  }
  const applied = states.filter((s) => s === "applied").length, skipped = states.filter((s) => s === "conflict").length
  return (
    <>
      <ul className="flex flex-col gap-2">
        {changes.map((c, i) => {
          const p = SETTING_PROPOSALS[c.key], st = states[i]
          return (
            <li key={i} className="setting-change text-sm" data-key={c.key} data-state={st}>
              <p className="flex flex-wrap items-center gap-x-2">
                <span><span className="font-medium">{label(c.key)}</span>: {!same(seen[i], c.value) && <>{showValue(c.key, seen[i])} → </>}<span className="font-medium">{showValue(c.key, c.value)}</span></span>
                {p && <span className={cn("rounded-sm border px-1.5 text-meta text-muted-foreground", p.risk === "safety" && "border-destructive/40 text-destructive")}>{t(RISK[p.risk])}</span>}
                {p && <span className="text-xs text-muted-foreground">{t(p.page)} → {t(p.section)}</span>}
              </p>
              {c.reason && <p className="text-xs whitespace-pre-wrap text-muted-foreground">{c.reason}</p>}
              {st === "refused" && <p className="text-xs text-destructive">{p?.risk === "safety"
                ? t("Refused: a safety setting. Change it yourself in Settings → {page} if you want it.", { page: t(p.page) })
                : t("Refused: Practorum cannot apply this value.")}</p>}
              {st === "conflict" && <p className="text-xs text-destructive">{t("Skipped: it changed to {now} after the proposal.", { now: showValue(c.key, (loadSettings() as Record<string, unknown>)[c.key]) })}</p>}
            </li>
          )
        })}
      </ul>
      {reason && <p className="mt-1 text-xs whitespace-pre-wrap text-muted-foreground">{reason}</p>}
      <div className="mt-2 flex items-center gap-2">
        {done ? <span role="status" className="setting-state flex items-center gap-1 text-xs text-muted-foreground">{done === "ignored" ? t("Ignored") : <>
          {applied > 0 && <Check className="size-3.5 text-brand" />}
          {applied === changes.length ? t("Applied") : tn(applied, "Applied {n} of {total} changes", "Applied {n} of {total} changes", { total: changes.length })}
          {skipped > 0 && <> · {tn(skipped, "{n} skipped: changed after the proposal", "{n} skipped: changed after the proposal")}</>}</>}</span> : <>
          <Button size="sm" className="setting-apply" onClick={() => setAsking(true)}>{ready.length > 1 ? t("Apply {n}…", { n: ready.length }) : t("Apply…")}</Button>
          <Button size="sm" variant="ghost" className="setting-ignore" onClick={() => setDone("ignored")}>{t("Ignore")}</Button>
        </>}
      </div>
      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent id="setting-confirm" className="sm:max-w-md">
          <DialogTitle>{single ? t("Change this setting?") : t("Change these settings?")}</DialogTitle>
          <DialogDescription>{single
            ? <>{t("The agent proposes setting")} <strong>{label(ready[0].key)}</strong> {t("from {from} to {to}. You can change it back in Settings.", { from: showValue(ready[0].key, seen[changes.indexOf(ready[0])]), to: showValue(ready[0].key, ready[0].value) })}</>
            : tn(ready.length, "The agent proposes {n} change. Each one changed after the proposal is skipped. You can change them back in Settings.",
                "The agent proposes {n} changes. Each one changed after the proposal is skipped. You can change them back in Settings.")}</DialogDescription>
          {!single && <ul id="setting-confirm-list" className="flex flex-col gap-1 text-sm">
            {ready.map((c) => <li key={c.key}><span className="font-medium">{label(c.key)}</span>: {showValue(c.key, seen[changes.indexOf(c)])} → <span className="font-medium">{showValue(c.key, c.value)}</span></li>)}
          </ul>}
          <DialogFooter>
            <Button variant="ghost" onClick={() => setAsking(false)}>{t("Cancel")}</Button>
            <Button id="setting-confirm-apply" onClick={apply}>{t("Change it")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  )
}

function Copy({ label, value, className }: { label: string; value: () => string; className?: string }) {
  const [done, setDone] = useState(false)
  return (
    <Button size="xs" variant="outline" className={className}
      onClick={() => navigator.clipboard.writeText(value()).then(() => { setDone(true); setTimeout(() => setDone(false), 1500) }, () => toast.error(t("Could not copy")))}>
      {done ? <Check /> : null}{done ? t("Copied") : label}
    </Button>
  )
}

/** What a static page may load: its own inline styles and data pictures, nothing over the network. A srcdoc frame
 *  would otherwise take the app's policy, whose frame-src lets it load local dev servers' pages. */
export const HTML_CSP = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'"
/** The page with HTML_CSP first (after its doctype, so it keeps its mode): it applies to everything after it. */
export const lockedHtml = (html: string) =>
  html.replace(/^(\s*<!doctype[^>]*>)?/i, (d) => `${d}<meta http-equiv="Content-Security-Policy" content="${HTML_CSP}">`)

/** Agent or run HTML in a frame with every sandbox flag off: no scripts, no forms, no navigation of the app, and
 *  (HTML_CSP) no request anywhere. */
export function SandboxedHtml({ html, title, id, className }: { html: string; title: string; id?: string; className?: string }) {
  return <iframe id={id} title={title} sandbox="" referrerPolicy="no-referrer" srcDoc={lockedHtml(html)} className={cn("w-full rounded-md border bg-white", className)} />
}

const fileName = (title: string, ext: string) => (title.replace(/[^a-zA-Z0-9]+/g, "-").replace(/^-|-$/g, "").toLowerCase().slice(0, 60) || "chart") + "." + ext
const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!)

/** The chart as a file of its own: the page's classes do not exist there, so the computed colors and fonts go in. */
function standaloneSvg(svg: SVGSVGElement): string {
  const copy = svg.cloneNode(true) as SVGSVGElement, from = [svg, ...svg.querySelectorAll("*")], to = [copy, ...copy.querySelectorAll("*")]
  from.forEach((el, i) => {
    const cs = getComputedStyle(el)
    for (const k of ["fill", "stroke", "stroke-width", "font-size", "font-family"]) to[i].setAttribute(k, cs.getPropertyValue(k))
    to[i].removeAttribute("class")
  })
  copy.setAttribute("xmlns", "http://www.w3.org/2000/svg"); copy.setAttribute("width", "640"); copy.setAttribute("height", "300")
  return new XMLSerializer().serializeToString(copy)
}

async function svgPng(svg: SVGSVGElement, background: string): Promise<Uint8Array> {
  const img = new Image()
  img.src = "data:image/svg+xml;charset=utf-8," + encodeURIComponent(standaloneSvg(svg))
  await img.decode()
  const canvas = document.createElement("canvas"); canvas.width = 640; canvas.height = 300
  const g = canvas.getContext("2d")!; g.fillStyle = background; g.fillRect(0, 0, 640, 300); g.drawImage(img, 0, 0, 640, 300)
  const blob = await new Promise<Blob | null>((ok) => canvas.toBlob(ok, "image/png"))
  if (!blob) throw new Error("no picture")
  return new Uint8Array(await blob.arrayBuffer())
}

function ChartSave({ title }: { title: string }) {
  const svgOf = (el: HTMLElement) => el.closest(".rich-card")?.querySelector<SVGSVGElement>("svg.chart")
  return (
    <div className="mt-2 flex gap-2">
      <Button size="xs" variant="outline" className="chart-png" onClick={async (e) => {
        const svg = svgOf(e.currentTarget), card = e.currentTarget.closest(".rich-card")
        if (!svg || !card) return
        try { await download(fileName(title, "png"), await svgPng(svg, getComputedStyle(card).backgroundColor)) }
        catch { toast.error(t("Could not draw the picture")) }
      }}>{t("Download PNG")}</Button>
      <Button size="xs" variant="outline" className="chart-html" onClick={(e) => {
        const svg = svgOf(e.currentTarget)
        if (svg) download(fileName(title, "html"), `<!doctype html><meta charset="utf-8"><title>${esc(title)}</title><h1>${esc(title)}</h1>${standaloneSvg(svg)}`)
      }}>{t("Download HTML")}</Button>
    </div>
  )
}

const IMAGE = /^data:image\/(png|jpeg|gif|webp);base64,[A-Za-z0-9+/=\s]+$/
const addrs = (v: unknown) => (Array.isArray(v) ? v.map((x) => text(x, 200)) : text(v, 1000).split(/[,;]/)).map((s) => s.trim()).filter(Boolean)
const GMAIL_MAX = 8000   // a longer compose link is more than a browser takes: the e-mail is copied instead
const enc = (s: string) => encodeURIComponent(s.replace(/\r?\n/g, "\r\n"))
type Mail = { to: string[]; cc: string[]; bcc: string[]; subject: string; body: string }
const mailtoUrl = (m: Mail) => "mailto:" + m.to.map(enc).join(",") + "?" + [["cc", m.cc.join(",")], ["bcc", m.bcc.join(",")], ["subject", m.subject], ["body", m.body]]
  .filter(([, v]) => v).map(([k, v]) => `${k}=${enc(v)}`).join("&")
const gmailUrl = (m: Mail) => "https://mail.google.com/mail/?view=cm&fs=1&" + [["to", m.to.join(",")], ["cc", m.cc.join(",")], ["bcc", m.bcc.join(",")], ["su", m.subject], ["body", m.body]]
  .filter(([, v]) => v).map(([k, v]) => `${k}=${enc(v)}`).join("&")

type Card = { icon: typeof Mail; title: string; body: React.ReactNode }
/** The card a block describes, or the reason it is not one. */
function cardOf(c: Record<string, Json>): Card | string {
  const title = text(c.title, 200)
  switch (c.type) {
    case "table": case "json": {
      const tbl = tableOf(c.type === "table" ? c.rows : c.data, c.columns)
      const all = c.type === "table" ? c.rows : c.data, n = Array.isArray(all) ? all.length : 0
      if (tbl) return { icon: Table2, title: title || t("Table"), body: <DataTable t={tbl} more={Math.max(0, n - MAX_ROWS)} /> }
      if (c.type === "json" && c.data !== undefined) return { icon: Table2, title: title || t("Data"),
        body: <pre className="max-h-80 overflow-auto rounded-md border bg-muted/40 p-2 font-mono text-meta">{JSON.stringify(c.data, null, 2).slice(0, 20000)}</pre> }
      return t("a table needs rows: a list of lists or a list of objects")
    }
    case "chart": {
      const raw = Array.isArray(c.series) ? c.series : []
      const points = raw.slice(0, MAX_POINTS).map((p, i) => isObj(p) ? { label: text(p.label ?? i + 1, 40), value: Number(p.value) } : { label: String(i + 1), value: Number(p) })
      if (!points.length || points.some((p) => !Number.isFinite(p.value))) return t("a chart needs a series of numbers")
      return { icon: BarChart3, title: title || t("Chart"), body: <><Chart points={points} kind={c.kind === "line" ? "line" : "bar"} unit={text(c.unit, 8)} /><ChartSave title={title} /></> }
    }
    case "image": {
      const src = text(c.src, 5_000_000)
      if (!IMAGE.test(src)) return t("an image must be inline PNG, JPEG, GIF or WebP data")
      return { icon: ImageIcon, title: title || text(c.alt, 200) || t("Image"), body: <img src={src} alt={text(c.alt, 300)} className="card-image max-h-80 rounded-md border" /> }
    }
    case "email": {
      const m: Mail = { to: addrs(c.to), cc: addrs(c.cc), bcc: addrs(c.bcc), subject: text(c.subject, 500), body: text(c.body, 20000) }
      const to = m.to.join(", "), cc = m.cc.join(", "), bcc = m.bcc.join(", "), { subject, body } = m
      if (!to && !subject && !body) return t("an e-mail needs to, subject or body")
      const all = () => [`To: ${to}`, ...(cc ? [`Cc: ${cc}`] : []), ...(bcc ? [`Bcc: ${bcc}`] : []), `Subject: ${subject}`, "", body].join("\n")
      const gmail = () => {
        const u = gmailUrl(m)
        if (u.length <= GMAIL_MAX) { openUrl(u); return }
        navigator.clipboard.writeText(all()).then(() => toast(t("Too long to open in Gmail: the e-mail is copied instead")), () => toast.error(t("Could not copy")))
      }
      return { icon: Mail, title: title || t("E-mail draft"), body: (
        <div className="email-card text-sm">
          {subject && <p className="email-subject text-base font-semibold text-balance">{subject}</p>}
          <p className="flex flex-wrap gap-x-3 text-xs text-muted-foreground">
            {to ? <span className="email-to break-all">{t("To {people}", { people: to })}</span> : <span className="email-to">{t("No recipient yet")}</span>}
            {cc && <span className="break-all">{t("Cc {people}", { people: cc })}</span>}{bcc && <span className="break-all">{t("Bcc {people}", { people: bcc })}</span>}
          </p>
          <p className="email-body my-3 max-h-80 overflow-auto border-l-2 pl-3 leading-relaxed whitespace-pre-wrap">{body}</p>
          <div className="flex flex-wrap gap-2"><Button size="xs" className="email-mail" onClick={() => openUrl(mailtoUrl(m))}>{t("Open in Mail")}</Button>
            <Button size="xs" variant="outline" className="email-gmail" onClick={gmail}>{t("Open in Gmail")}</Button>
            <Copy label={t("Copy all")} className="email-copy" value={all} /><Copy label={t("Copy text only")} value={() => body} /></div>
        </div>) }
    }
    case "setting": {
      const batch = Array.isArray(c.changes), list = (batch ? c.changes as Json[] : [c]).slice(0, 20).filter(isObj)
      const changes = list.map((x) => ({ key: text(x.key, 60), value: x.value, reason: batch ? text(x.reason, 500) : "" }))
      const twice = changes.find((x, i) => changes.findIndex((y) => y.key === x.key) !== i)   // which one would win is not for the card to hide
      if (twice) return t("Practorum refuses a settings card that names {key} more than once", { key: twice.key })
      if (!changes.some((x) => validSetting(x.key, x.value)))
        return t("Practorum cannot apply \"{key}\" = {value}", { key: changes.map((x) => x.key).join(", "), value: changes.map((x) => text(x.value, 60)).join(", ") })
      return { icon: Settings2, title: title || (changes.length > 1 ? t("Proposed settings") : t("Proposed setting")),
               body: <SettingCard changes={changes} reason={text(c.reason, 1000)} /> }
    }
    case "html": {
      const html = text(c.html, 500_000)
      if (!html.trim()) return t("an html card needs html")
      return { icon: Code2, title: title || t("Page"), body: (
        <div>
          <SandboxedHtml className="html-view h-80" title={title || t("Page")} html={html} />
          <Button size="xs" variant="outline" className="html-download mt-2" onClick={() => download(fileName(title || "page", "html"), html)}>{t("Download HTML")}</Button>
        </div>) }
    }
    case "script": {   // a chart drawn by a script, in a frame that reaches nothing (script-chart.tsx)
      const script = typeof c.script === "string" ? c.script : "", html = typeof c.html === "string" ? c.html : ""
      if (!script.trim()) return t("a script card needs a script")
      if (script.length + html.length + JSON.stringify(c.data ?? null).length > SCRIPT_MAX) return t("a scripted chart is at most 256 KB")
      const name = title || t("Chart")
      return { icon: BarChart3, title: name, body: <ScriptChart title={name} doc={scriptDoc(name, html, script, c.data)} name={(ext) => fileName(title || "chart", ext)} /> }
    }
    default: return t("unknown card type \"{type}\"", { type: text(c.type, 40) })
  }
}

/** A ```practorum-card block: the card, or the code with the reason it could not show. */
export function RichCard({ code }: { code: string }) {
  let card: Card | string
  try {
    const v = JSON.parse(code)
    card = isObj(v) ? cardOf(v) : t("the block must hold one JSON object")
  } catch { card = t("the block is not valid JSON") }
  if (typeof card === "string") return (
    <div className="rich-card-bad my-2">
      <pre className="overflow-x-auto rounded-md border bg-muted/60 p-3 font-mono text-xs">{code}</pre>
      <p className="mt-1 text-xs text-muted-foreground">{t("Not shown as a card: {reason}.", { reason: card })}</p>
    </div>
  )
  return (
    <section className="rich-card my-2 rounded-lg border bg-card p-3" aria-label={card.title}>
      <h4 className="mb-2 flex items-center gap-1.5 text-xs font-medium text-muted-foreground"><card.icon className="size-3.5" />{card.title}</h4>
      {card.body}
    </section>
  )
}
