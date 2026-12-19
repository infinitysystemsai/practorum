// Dialogs of the Automations page: describe one for an agent to draft, review and improve one, CI workflows
// for the repo, health thresholds, and the dashboard frame. Nothing here saves an automation: drafts and
// proposals go to the form, where the user saves.
import { SandboxedHtml } from "@/components/rich-card"
import { lazy, Suspense, useEffect, useRef, useState } from "react"
import { Loader2 } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Textarea } from "@/components/ui/textarea"
import { engineName } from "@/lib/engines"
import { invoke, openUrl, type Automation } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { t } from "@/lib/i18n"
import { toastError, errorText } from "@/lib/errors"

const DiffView = lazy(() => import("@/components/diff-view").then((m) => ({ default: m.DiffView })))

/** What an agent drafts or a chat proposes: the engine's keys (see practorum/automation_agent.py). */
export type AgentDraft = Record<string, string | number | boolean | undefined>
export type Proposal = { proposal: { brief?: string; description?: string; schedule?: string }; why: string; diff: string }

/** "Describe it": one read-only agent call drafts the automation; the draft opens in the add form. */
export function DescribeDialog({ open, onOpenChange, repo, engine, home, onDraft }: {
  open: boolean; onOpenChange: (o: boolean) => void; repo: string; engine: string; home: string; onDraft: (d: AgentDraft) => void
}) {
  const [text, setText] = useState(""), [busy, setBusy] = useState(false), [err, setErr] = useState("")
  const ask = useRef(0), call = useRef("")   // the agent call running now, by the id the core can cancel it by
  const cancel = () => { if (call.current) invoke("cancel_agent_call", { call: call.current }).catch(() => {}); call.current = "" }
  useEffect(() => cancel, [])   // the page goes away: its call ends too
  async function go() {
    if (!text.trim()) { setErr(t("Say what it should do and when.")); return }
    const n = ++ask.current, id = crypto.randomUUID()
    call.current = id; setBusy(true); setErr("")
    try {
      const r = await invoke<{ draft: AgentDraft }>("automation_agent", { action: "draft", text: text.trim(), repo, engine, homeOverride: home, call: id })
      if (n === ask.current) { onDraft(r.draft); setText("") }
    } catch (e) { if (n === ask.current) setErr(t("Could not draft it: {error}", { error: errorText(e) })) }
    if (call.current === id) call.current = ""
    if (n === ask.current) setBusy(false)
  }
  const change = (o: boolean) => { if (!o) { ask.current++; cancel(); setBusy(false) } onOpenChange(o) }   // closed: the call ends, and what comes back is not wanted
  return (
    <Dialog open={open} onOpenChange={change}>
      <DialogContent id="auto-describe-dialog" className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("Describe an automation")}</DialogTitle>
          <DialogDescription>{t("Say what should happen and when. An agent reads the repo and drafts it; you check the draft in the form and save it.")}</DialogDescription>
        </DialogHeader>
        <Label htmlFor="auto-describe-text" className="sr-only">{t("What it should do")}</Label>
        <Textarea id="auto-describe-text" value={text} onChange={(e) => setText(e.target.value)} className="min-h-28"
          placeholder={t("e.g. Every weekday at 9, look at yesterday's failed CI runs and fix the flaky tests")} />
        {err && <p className="text-sm text-destructive">{err}</p>}
        <DialogFooter>
          <Button variant="outline" size="sm" onClick={() => change(false)}>{t("Cancel")}</Button>
          <Button id="auto-describe-go" size="sm" disabled={busy} onClick={go}>{busy && <Loader2 className="animate-spin" />}{busy ? t("Drafting…") : t("Draft it")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** "Review and improve": one read-only agent call reads the settings and the last runs and proposes edits, shown as a diff. */
/** With `saved`, the proposal an agent made after the automation's last runs (Learning between runs), not a new review. */
export function ImproveDialog({ automation, engine, home, saved, onClose, onAccept }: {
  automation: Automation | null; engine: string; home: string; saved?: boolean; onClose: () => void; onAccept: (p: Proposal["proposal"]) => void
}) {
  const [got, setGot] = useState<Proposal | null>(null), [err, setErr] = useState("")
  const name = automation?.name
  useEffect(() => {
    if (!automation) return
    let live = true
    setGot(null); setErr("")
    if (saved && automation.proposal) { setGot(automation.proposal); return }
    const call = crypto.randomUUID()   // closed or gone while it reviews: the core ends the call
    invoke<Proposal>("automation_agent", { action: "improve", name: automation.name, repo: automation.repo || "", engine: automation.engine || engine,
                                           model: automation.model || "", effort: automation.effort || "", homeOverride: home, call })
      .then((r) => { if (live) setGot(r) }, (e) => { if (live) setErr(errorText(e)) }).finally(() => { live = false })
    return () => { if (live) invoke("cancel_agent_call", { call }).catch(() => {}); live = false }
  }, [name])   // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <Dialog open={!!automation} onOpenChange={(o) => { if (!o) onClose() }}>
      <DialogContent id="auto-improve" className="sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>{t("Review and improve {name}", { name: name ?? "" })}</DialogTitle>
          <DialogDescription>{t("An agent reads its settings, notes and last runs and proposes changes. Accept puts them in the form; nothing is saved until you save.")}</DialogDescription>
        </DialogHeader>
        {!got && !err && <p className="flex items-center gap-2 text-sm text-muted-foreground"><Loader2 className="size-4 animate-spin" />{t("Reviewing…")}</p>}
        {err && <p className="text-sm text-destructive">{t("Could not review it: {error}", { error: err })}</p>}
        {got && (
          <div className="flex max-h-[60vh] flex-col gap-3 overflow-y-auto">
            {got.why && <p id="auto-improve-why" className="text-sm">{got.why}</p>}
            <Suspense fallback={null}><DiffView diff={got.diff} empty={t("No changes proposed.")} /></Suspense>
          </div>
        )}
        <DialogFooter>
          <Button variant="outline" size="sm" onClick={onClose}>{t("Cancel")}</Button>
          <Button id="auto-improve-accept" size="sm" disabled={!got || !got.diff} onClick={() => got && onAccept(got.proposal)}>{t("Accept into the form")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

const AGENT_CI = ["code-review", "security-review", "walkthrough"]   // workflows that run an agent CLI, not a repo command
const CI = [{ value: "code-review", label: "Code review on each pull request" }, { value: "security-review", label: "Security review on each pull request" }, { value: "walkthrough", label: "Guided tour of each pull request" }, { value: "qa-smoke", label: "QA smoke tests" },
            { value: "docs-build", label: "Docs build" }]
const CI_ENGINES = ["claude-code", "codex"].map((id) => ({ value: id, label: `${engineName(id)} CLI` }))

/** CI workflows: a GitHub Actions file shown as a diff, then committed on a new branch (never pushed). */
export function CiDialog({ open, onOpenChange, repo, home }: { open: boolean; onOpenChange: (o: boolean) => void; repo: string; home: string }) {
  const [template, setTemplate] = useState("code-review"), [engine, setEngine] = useState("claude-code"), [command, setCommand] = useState("")
  const [pv, setPv] = useState<{ path: string; diff: string; command: string } | null>(null), [err, setErr] = useState(""), [busy, setBusy] = useState(false)
  useEffect(() => { setPv(null); setErr("") }, [template, engine, open])
  // the app's workflows the repo already has, with their last runs; Remove commits the deletion on a new branch
  type Run = { databaseId: number; status: string; conclusion: string; createdAt: string; url: string; headBranch: string }
  const [have, setHave] = useState<{ template: string; name: string; path: string; runs: Run[]; error?: string }[] | null>(null)
  useEffect(() => { if (open) invoke<typeof have>("ci_workflows_status", { repo, homeOverride: home }).then(setHave, () => setHave([])) }, [open, repo, home])
  async function drop(tpl: string) {
    setBusy(true)
    try {
      const r = await invoke<{ branch: string }>("ci_workflow_remove", { repo, template: tpl, homeOverride: home })
      toast.success(t("Removal committed on {branch}", { branch: r.branch }), { description: t("Nothing was pushed: push the branch and open a PR when you are ready.") })
    } catch (e) { toastError(e, t("Could not remove the workflow")) }
    setBusy(false)
  }
  async function call(install: boolean) {
    setBusy(true); setErr("")
    try {
      const r = await invoke<{ path: string; diff: string; command: string; branch?: string }>("ci_workflow",
        { repo, template, engine, command: AGENT_CI.includes(template) ? "" : command, install, homeOverride: home })
      if (install) { toast.success(t("Committed on {branch}", { branch: String(r.branch) }), { description: t("Nothing was pushed: push the branch and open a PR when you are ready.") }); onOpenChange(false) }
      else { setPv(r); if (!command && r.command && !AGENT_CI.includes(template)) setCommand(r.command) }
    } catch (e) { setErr(errorText(e)) }
    setBusy(false)
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="auto-ci" className="sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>{t("Add a CI workflow")}</DialogTitle>
          <DialogDescription>{t("A GitHub Actions file for this repo. You see the change first; it is committed on a new branch and never pushed for you.")}</DialogDescription>
        </DialogHeader>
        {!!have?.length && <section id="ci-installed" aria-label={t("Workflows in this repo")} className="flex flex-col gap-2 text-xs">
          {have.map((w) => <div key={w.template} data-template={w.template} className="ci-installed rounded-md border p-2">
            <div className="flex items-center gap-2"><span className="flex-1 font-medium">{t(CI.find((c) => c.value === w.template)?.label || w.name)}</span>
              <span className="font-mono text-muted-foreground">{w.path}</span>
              <Button size="xs" variant="ghost" className="ci-remove" disabled={busy} onClick={() => drop(w.template)}>{t("Remove")}</Button></div>
            {w.runs.length ? <ul className="mt-1 flex flex-wrap gap-1">{w.runs.map((r) => <li key={r.databaseId}>
              <button className={cn("ci-run rounded border px-1.5 py-0.5", r.conclusion === "failure" ? "border-destructive/50 text-destructive" : r.conclusion === "success" ? "border-brand/50 text-brand" : "text-muted-foreground")}
                title={`${r.headBranch} · ${r.createdAt}`} onClick={() => openUrl(r.url)}>{r.conclusion || r.status}</button></li>)}</ul>
              : <p className="mt-1 text-muted-foreground">{w.error ? t("Runs not read: {error}", { error: w.error }) : t("No runs yet.")}</p>}
          </div>)}
        </section>}
        <div className="grid grid-cols-[7rem_1fr] items-center gap-x-3 gap-y-2">
          <Label htmlFor="ci-template">{t("Workflow")}</Label>
          <Select items={CI.map((c) => ({ ...c, label: t(c.label) }))} value={template} onValueChange={(v) => setTemplate(String(v))}>
            <SelectTrigger id="ci-template" className="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>{CI.map((c) => <SelectItem key={c.value} value={c.value}>{t(c.label)}</SelectItem>)}</SelectContent>
          </Select>
          {AGENT_CI.includes(template) ? (<>
            <Label htmlFor="ci-engine">{t("Agent CLI")}</Label>
            <Select items={CI_ENGINES} value={engine} onValueChange={(v) => setEngine(String(v))}>
              <SelectTrigger id="ci-engine" className="w-full"><SelectValue /></SelectTrigger>
              <SelectContent>{CI_ENGINES.map((c) => <SelectItem key={c.value} value={c.value}>{c.label}</SelectItem>)}</SelectContent>
            </Select>
          </>) : (<>
            <Label htmlFor="ci-command">{t("Command")}</Label>
            <Input id="ci-command" value={command} onChange={(e) => { setCommand(e.target.value); setPv(null) }} placeholder={t("guessed from the repo when empty")} spellCheck={false} className="font-mono text-xs" />
          </>)}
        </div>
        {AGENT_CI.includes(template) && <p className="text-xs text-muted-foreground">{t("The job needs the CLI's API key as a repository secret ({key}). It reads the diff only and posts its review as a comment.", { key: engine === "codex" ? "OPENAI_API_KEY" : "ANTHROPIC_API_KEY" })}</p>}
        {err && <p id="ci-err" className="text-sm text-destructive">{err}</p>}
        {pv && <div className="max-h-[45vh] overflow-y-auto"><Suspense fallback={null}><DiffView diff={pv.diff} empty={t("The repo already has this file as it is.")} /></Suspense></div>}
        <DialogFooter>
          <Button variant="outline" size="sm" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
          <Button id="ci-preview" variant="outline" size="sm" disabled={busy || !repo} onClick={() => call(false)}>{t("Show the change")}</Button>
          <Button id="ci-install" size="sm" disabled={busy || !pv || !pv.diff} onClick={() => call(true)}>{t("Commit on a new branch")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** Health thresholds: failed runs in a row before an automation is degraded, and before it pauses itself. */
export function HealthDialog({ open, onOpenChange, home }: { open: boolean; onOpenChange: (o: boolean) => void; home: string }) {
  const [deg, setDeg] = useState(""), [pause, setPause] = useState(""), [err, setErr] = useState("")
  useEffect(() => {
    if (!open) return
    invoke<{ degraded_after: number; pause_after: number }>("automation_health", { homeOverride: home })
      .then((h) => { setDeg(String(h.degraded_after)); setPause(String(h.pause_after)) }, (e) => setErr(errorText(e)))
  }, [open, home])
  async function save() {
    try {
      await invoke("automation_health", { degradedAfter: Number(deg), pauseAfter: Number(pause), homeOverride: home })
      toast.success(t("Health settings saved")); onOpenChange(false)
    } catch (e) { setErr(errorText(e)) }
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="auto-health-dialog" className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("Automation health")}</DialogTitle>
          <DialogDescription>{t("After failed runs in a row an automation is marked as failing; after more it pauses itself. Both notify you and show in the Inbox. 0 turns a step off.")}</DialogDescription>
        </DialogHeader>
        <div className="grid grid-cols-[1fr_6rem] items-center gap-3">
          <Label htmlFor="health-degraded">{t("Mark as failing after")}</Label>
          <Input id="health-degraded" type="number" min={0} max={100} value={deg} onChange={(e) => setDeg(e.target.value)} />
          <Label htmlFor="health-pause">{t("Pause after")}</Label>
          <Input id="health-pause" type="number" min={0} max={100} value={pause} onChange={(e) => setPause(e.target.value)} />
        </div>
        {err && <p className="text-sm text-destructive">{err}</p>}
        <DialogFooter>
          <Button variant="outline" size="sm" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
          <Button id="health-save" size="sm" onClick={save}>{t("Save")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** A run's dashboard page in a frame with every sandbox restriction (no scripts, no same origin, no forms,
 *  no popups, no top navigation); the app's content policy also keeps remote images and styles out. */
/** "20261212-090000" (a run's dashboard key) as "2026-12-12 09:00". */
const runLabel = (r: string) => r.replace(/^(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})\d{2}(-\d+)?$/, "$1-$2-$3 $4:$5$6")

export function DashboardFrame({ name, home, runs = [] }: { name: string; home: string; runs?: string[] }) {
  const [html, setHtml] = useState<string | null>(null), [run, setRun] = useState("")
  useEffect(() => {
    let live = true
    invoke<string>("automation_dashboard", { name, homeOverride: home, ...(run ? { run } : {}) }).then((h) => { if (live) setHtml(h || "") }, () => { if (live) setHtml("") })
    return () => { live = false }
  }, [name, home, run])
  const picker = runs.length > 1 && (
    <div className="flex items-center gap-2 py-2 text-sm"><Label htmlFor="auto-dash-run">{t("Run")}</Label>
      <Select items={runs.map((r) => ({ value: r, label: runLabel(r) }))} value={run || runs[0]} onValueChange={(v) => setRun(v === runs[0] ? "" : String(v))}>
        <SelectTrigger id="auto-dash-run" className="w-48"><SelectValue /></SelectTrigger>
        <SelectContent>{runs.map((r) => <SelectItem key={r} value={r}>{runLabel(r)}</SelectItem>)}</SelectContent>
      </Select></div>)
  if (html === null) return <>{picker}<p className="px-4 py-6 text-sm text-muted-foreground">{t("Loading…")}</p></>
  if (!html) return <>{picker}<p className="px-4 py-6 text-sm text-muted-foreground">{t("No dashboard yet. A run can publish one with its publish_dashboard tool.")}</p></>
  return <>{picker}<SandboxedHtml id="auto-dashboard" title={t("Dashboard of {name}", { name })} html={html} className="h-[60vh]" /></>
}
