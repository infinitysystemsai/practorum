import { useCallback, useEffect, useRef, useState } from "react"
import { FileCode, FileText, ListChecks, Loader2, Plus, Printer, RefreshCw, Trash2, Wrench } from "lucide-react"
import { Button } from "@/components/ui/button"
import { useConfirm } from "@/components/confirm-dialog"
import { Badge } from "@/components/ui/badge"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { ReadyList } from "@/components/readiness"
import { didAct } from "@/lib/academy"
import { download, invoke, type ReadinessReport, type ReadyCriterion } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { locale, t } from "@/lib/i18n"
import { PageHeader } from "@/components/page-header"
import { errorText } from "@/lib/errors"

/** The failed criteria (gate checks for an old report), each with its category, level and why. */
export function failedOf(rep: ReadinessReport): ReadyCriterion[] {
  return criteriaOf(rep).filter((c) => !c.ok)
}

const criteriaOf = (rep: ReadinessReport): ReadyCriterion[] =>
  rep.criteria ?? rep.checks.map((c) => ({ name: c.name, category: "Gate", level: 1, ok: c.ok, score: c.ok ? 1 : 0, rationale: c.detail }))

/** Passed and total criteria per category, in the report's order. */
export function categoriesOf(rep: ReadinessReport) {
  const m = new Map<string, { ok: number; total: number }>()
  for (const c of criteriaOf(rep)) { const x = m.get(c.category) ?? { ok: 0, total: 0 }; x.total++; if (c.ok) x.ok++; m.set(c.category, x) }
  return [...m].map(([category, x]) => ({ category, ...x }))
}

const STALE_DAYS = 30
/** A report older than 30 days may no longer say how the repo is. */
export const isStale = (rep: ReadinessReport, now = Date.now()) => now - rep.at * 1000 > STALE_DAYS * 86400_000

const when = (rep: ReadinessReport) => new Date(rep.at * 1000).toISOString().slice(0, 16).replace("T", " ")

/** The report as Markdown: level, commit, then every criterion by level with why it passed or failed. */
export function reportMarkdown(rep: ReadinessReport, name: string) {
  const cell = (s: string) => s.replace(/\|/g, "\\|").replace(/\s+/g, " ")
  return [`# Readiness: ${name}`, "", `Level ${rep.level ?? 0} of 5 · score ${rep.score ?? 0}% · checked ${when(rep)}`,
    rep.commit ? `Commit ${rep.commit}${rep.branch ? ` on ${rep.branch}` : ""}` : "", "",
    `| | ${t("Criterion")} | ${t("Category")} | ${t("Level")} | ${t("Why")} |`, "|---|---|---|---|---|",
    ...[...criteriaOf(rep)].sort((a, b) => a.level - b.level).map((c) =>
      `| ${c.ok ? "pass" : "FAIL"} | ${cell(c.name)} | ${cell(c.category)} | ${c.level} | ${cell(c.rationale)} |`), ""].join("\n")
}

// everything in the report can come from the repo (names, command output): it is always escaped
const esc = (s: unknown) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!)

/** The report as a standalone HTML page, with a print style for PDF. */
export function reportHtml(rep: ReadinessReport, name: string) {
  const rows = [...criteriaOf(rep)].sort((a, b) => a.level - b.level).map((c) =>
    `<tr class="${c.ok ? "ok" : "fail"}"><td>${c.ok ? "pass" : "FAIL"}</td><td>${esc(c.name)}</td><td>${esc(c.category)}</td><td>${esc(c.level)}</td><td>${esc(c.rationale)}</td></tr>`).join("")
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><title>Readiness: ${esc(name)}</title>
<style>body{font:14px -apple-system,system-ui,sans-serif;margin:2rem;color:#111}table{border-collapse:collapse;width:100%}td,th{border-bottom:1px solid #ddd;padding:6px 8px;text-align:left;vertical-align:top}tr.fail td:first-child{color:#b00020;font-weight:600}@media print{body{margin:0}tr{break-inside:avoid}}</style></head>
<body><h1>Readiness: ${esc(name)}</h1><p>Level ${esc(rep.level ?? 0)} of 5 · score ${esc(rep.score ?? 0)}% · checked ${esc(when(rep))}${rep.commit ? ` · commit ${esc(rep.commit)}${rep.branch ? ` on ${esc(rep.branch)}` : ""}` : ""}</p>
<table><thead><tr><th></th>${[t("Criterion"), t("Category"), t("Level"), t("Why")].map((h) => `<th>${esc(h)}</th>`).join("")}</tr></thead><tbody>${rows}</tbody></table></body></html>`
}

/** The first message of a Fix chat: the failed checks and why each failed. */
export function fixPrompt(rep: ReadinessReport) {
  return ["Make this repo ready for agents to work in. These readiness checks failed:", "",
    ...failedOf(rep).map((c) => `- ${c.name} (${c.category}, level ${c.level}): ${c.rationale}`), "",
    "Fix what you can with small, separate changes. Ask before anything you are unsure about."].join("\n")
}

type Own = { name: string; category: string; level: number; kind: "file" | "command"; value: string }
const KINDS = [{ value: "file", label: "File in the repo" }, { value: "command", label: "Command that passes" }]
const LEVELS = [1, 2, 3, 4, 5].map((n) => ({ value: String(n), label: String(n) }))

/** The project's own criteria, kept by the app (not in the repo); a command one runs only in a trusted folder. */
function OwnCriteria({ repo }: { repo: string }) {
  const [list, setList] = useState<Own[]>([]), [err, setErr] = useState("")
  const [name, setName] = useState(""), [category, setCategory] = useState(""), [level, setLevel] = useState("3")
  const [kind, setKind] = useState<Own["kind"]>("file"), [value, setValue] = useState("")
  const [readFor, setReadFor] = useState("")   // a list read for this repo: only that one is saved over (not [] after a failed or late read)
  const [ask, askDialog] = useConfirm("own-delete-confirm")
  useEffect(() => {
    let live = true
    setList([]); setReadFor("")
    invoke<Own[]>("readiness_criteria", { repo }).then((l) => { if (live) { setList(l || []); setReadFor(repo) } }, (e) => { if (live) setErr(errorText(e)) })
    return () => { live = false }
  }, [repo])
  async function save(next: Own[]) {
    if (readFor !== repo) return false
    setErr("")
    try { setList(await invoke<Own[]>("set_readiness_criteria", { repo, criteria: next })); return true } catch (e) { setErr(errorText(e)); return false }
  }
  async function add() {
    if (await save([...list, { name: name.trim(), category: category.trim() || "Custom", level: Number(level), kind, value: value.trim() }])) { setName(""); setValue("") }
  }
  return (
    <section id="ready-own" className="flex flex-col gap-3" aria-labelledby="ready-own-title">
      {askDialog}
      <div>
        <h2 id="ready-own-title" className="text-title font-medium">{t("Your own criteria")}</h2>
        <p className="text-xs text-muted-foreground">{t("Kept in the app for this project, not in the repo. A command criterion runs only when you trust the folder.")}</p>
      </div>
      {list.length > 0 && <ul className="flex flex-col divide-y rounded-md border text-sm">
        {list.map((c, i) => (
          <li key={i} className="own-crit flex items-center gap-2 px-3 py-1.5">
            <span className="min-w-0 flex-1 truncate">{c.name}</span>
            <code className="max-w-48 truncate text-xs text-muted-foreground">{c.value}</code>
            <span className="text-xs text-muted-foreground">{c.category} · L{c.level}</span>
            <Button className="own-delete" size="icon-sm" variant="ghost" aria-label={t("Delete {name}", { name: c.name })} onClick={() => ask({ title: t("Delete {name}?", { name: c.name }), confirm: t("Delete"), description: t("This criterion is no longer checked for the project."),
              run: () => save(list.filter((x) => x !== c)) })}><Trash2 /></Button>
          </li>
        ))}
      </ul>}
      <div className="grid grid-cols-2 gap-2 sm:grid-cols-[1fr_10rem_1fr_6rem_4rem_auto] sm:items-end">
        <div className="flex flex-col gap-1"><Label htmlFor="own-name">{t("Name")}</Label><Input id="own-name" value={name} onChange={(e) => setName(e.target.value)} placeholder={t("has CODEOWNERS")} /></div>
        <div className="flex flex-col gap-1"><Label htmlFor="own-kind">{t("Checks")}</Label>
          <Select items={KINDS.map((k) => ({ ...k, label: t(k.label) }))} value={kind} onValueChange={(v) => setKind(v === "command" ? "command" : "file")}>
            <SelectTrigger id="own-kind" className="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>{KINDS.map((k) => <SelectItem key={k.value} value={k.value}>{t(k.label)}</SelectItem>)}</SelectContent>
          </Select></div>
        <div className="flex flex-col gap-1"><Label htmlFor="own-value">{kind === "file" ? t("Path") : t("Command")}</Label>
          <Input id="own-value" className="font-mono" value={value} onChange={(e) => setValue(e.target.value)} placeholder={kind === "file" ? t("for example CODEOWNERS") : t("for example npm run lint")} /></div>
        <div className="flex flex-col gap-1"><Label htmlFor="own-category">{t("Category")}</Label><Input id="own-category" value={category} onChange={(e) => setCategory(e.target.value)} placeholder={t("Custom")} /></div>
        <div className="flex flex-col gap-1"><Label htmlFor="own-level">{t("Level")}</Label>
          <Select items={LEVELS} value={level} onValueChange={(v) => setLevel(String(v))}>
            <SelectTrigger id="own-level" className="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>{LEVELS.map((l) => <SelectItem key={l.value} value={l.value}>{l.label}</SelectItem>)}</SelectContent>
          </Select></div>
        <Button id="own-add" size="sm" disabled={!name.trim() || !value.trim()} onClick={add}><Plus />{t("Add")}</Button>
      </div>
      {err && <p className="text-xs text-destructive">{err}</p>}
    </section>
  )
}

/** A project's readiness report: the checks a run makes before it builds, on demand; the last one is kept. */
export function ReadinessView({ repo, name, engine, validator, sandbox, home, onFix }: {
  repo: string; name: string; engine: string; validator: string; sandbox: boolean; home: string
  onFix: (cwd: string, message: string) => Promise<void>
}) {
  const [rep, setRep] = useState<ReadinessReport | null>(null), [busy, setBusy] = useState(false), [err, setErr] = useState("")
  const shown = useRef(repo); shown.current = repo   // a report that comes back after a project switch is not this project's
  const call = useCallback(async (refresh: boolean) => {
    if (!repo) return
    setErr(""); if (refresh) setBusy(true)
    try { const r = await invoke<ReadinessReport | null>("project_readiness", { repo, refresh, engine, validator, sandbox, homeOverride: home }); if (shown.current === repo) setRep(r); if (refresh) didAct("readiness-checked") }
    catch (e) { if (shown.current === repo) setErr(errorText(e)) }
    finally { if (shown.current === repo) setBusy(false) }
  }, [repo, engine, validator, sandbox, home])
  useEffect(() => { setRep(null); call(false) }, [call])
  const [fixing, setFixing] = useState(false)
  async function fix() {
    if (!rep) return
    setFixing(true)
    try { await onFix(repo, fixPrompt(rep)); didAct("readiness-fix") } catch (e) { setErr(errorText(e)) } finally { setFixing(false) }
  }

  return (
    <div id="readiness-view" className="mx-auto flex max-w-3xl flex-col gap-5 p-6">
      <PageHeader title={t("Readiness · {name}", { name })}
        description={t("What a run checks before it builds: the agent CLIs are installed, the checkout has no uncommitted changes, a fresh worktree sets up, and the test commands of the latest plan start.")}
        actions={<Button id="ready-check" size="sm" disabled={busy || !repo} onClick={() => call(true)}>
          {busy ? <Loader2 className="animate-spin" /> : <RefreshCw />}{busy ? t("Checking…") : t("Check now")}
        </Button>} />
      {err && <p id="ready-err" className="text-sm text-destructive">{err}</p>}
      {rep ? (
        <div className="flex flex-col gap-3">
          <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
            <p id="ready-status" className={cn("text-sm font-medium", rep.ok ? "text-brand" : "text-destructive")}>
              {rep.ok ? t("Ready to build") : t("Not ready: {n} of {total} checks failed", { n: rep.checks.filter((c) => !c.ok).length, total: rep.checks.length })}</p>
            <p className="text-xs text-muted-foreground">{t("Checked {time}", { time: new Date(rep.at * 1000).toLocaleString(locale()) })}</p>
            {isStale(rep) && <Badge id="ready-stale" variant="outline" className="border-warning text-warning" title={t("Checked more than 30 days ago: Check now to see how the repo is today.")}>{t("Stale")}</Badge>}
          </div>
          <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
            <p id="ready-level" className="text-2xl font-semibold tabular-nums">{t("Level {n} of 5", { n: rep.level ?? 0 })}</p>
            <p className="text-xs text-muted-foreground">{t("Score {n}%", { n: rep.score ?? 0 })}
              {rep.commit && <> · <span className="font-mono">{rep.commit.slice(0, 10)}</span>{rep.branch && ` · ${rep.branch}`}</>}</p>
          </div>
          <ul id="ready-categories" className="grid gap-2 sm:grid-cols-2" aria-label={t("Criteria by category")}>
            {categoriesOf(rep).map((c) => (
              <li key={c.category} data-category={c.category} className="flex flex-col gap-1">
                <div className="flex justify-between text-xs"><span>{t(c.category)}</span><span className="tabular-nums text-muted-foreground">{c.ok}/{c.total}</span></div>
                <div className="h-1.5 overflow-hidden rounded-full bg-muted" role="meter" aria-label={t(c.category)} aria-valuemin={0} aria-valuemax={c.total} aria-valuenow={c.ok}>
                  <div className={cn("h-full rounded-full", c.ok === c.total ? "bg-brand" : "bg-destructive")} style={{ width: `${(100 * c.ok) / c.total}%` }} />
                </div>
              </li>
            ))}
          </ul>
          <div className="flex flex-wrap gap-2">
            {failedOf(rep).length > 0 && <Button id="ready-fix" size="sm" variant="outline" disabled={fixing} onClick={fix}><Wrench />{t("Fix in a chat")}</Button>}
            <Button id="ready-export-md" size="sm" variant="ghost" onClick={() => download(`readiness-${name}.md`, reportMarkdown(rep, name))}><FileText />{t("Export Markdown")}</Button>
            <Button id="ready-print" size="sm" variant="ghost" onClick={() => invoke("print_page").catch((e) => setErr(errorText(e)))}><Printer />{t("Print or save as PDF")}</Button>
            <Button id="ready-export-html" size="sm" variant="ghost" onClick={() => download(`readiness-${name}.html`, reportHtml(rep, name))}><FileCode />{t("Export HTML")}</Button>
          </div>
          {rep.criteria && <ReadyList id="ready-criteria" checks={rep.criteria.filter((c) => c.category !== "Gate").map((c) => ({ name: `${c.name} · ${t(c.category)} · L${c.level}`, ok: c.ok, detail: c.rationale }))} />}
          <ReadyList id="ready-checks" checks={rep.checks} />
          <p id="ready-commands" className="text-xs text-muted-foreground">
            {rep.commands_from ? t("Test commands from the plan of {run}.", { run: rep.commands_from }) : t("No plan yet, so no test commands to try: a run's plan names them.")}
          </p>
        </div>
      ) : null}
      {!rep && !busy && !err && (
        <div id="ready-empty" className="flex flex-col items-center gap-2 rounded-lg border border-dashed px-6 py-12 text-center">
          <ListChecks className="size-6 text-muted-foreground" />
          <p className="text-sm font-medium">{t("Not checked yet")}</p>
          <p className="text-sm text-muted-foreground">{t("Check now runs the checks in a fresh worktree. It changes nothing in your checkout.")}</p>
        </div>
      )}
      {repo && <OwnCriteria repo={repo} />}
    </div>
  )
}
