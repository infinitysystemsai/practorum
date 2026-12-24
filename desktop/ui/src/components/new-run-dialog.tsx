import { useEffect, useRef, useState } from "react"
import { ArrowDownToLine, ChevronRight, Loader2, Play, Save } from "lucide-react"
import { toast } from "sonner"
import { TeamNote } from "@/components/team-note"
import { Button } from "@/components/ui/button"
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Kbd } from "@/components/ui/kbd"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Switch } from "@/components/ui/switch"
import { Textarea } from "@/components/ui/textarea"
import { BriefCheck } from "@/components/brief-check"
import { EffortSelect, EngineSelect, ModelSelect } from "@/components/engine-select"
import { TrustDialog, trustFolder } from "@/components/trust-dialog"
import { base } from "@/lib/format"
import { limitOf, MERGE_ASK, MERGE_ASK_WHY, mergeFlag, runLimits, type Settings } from "@/lib/settings"
import { didAct } from "@/lib/academy"
import { useDiskCheck } from "@/components/disk-warning"
import { invoke, type Project } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { useDeskRules } from "@/lib/desk"
import { errorText } from "@/lib/errors"

// each open starts from the run defaults in Settings
const roleDefaults = (s: Settings) => ({
  model: s.model || "", planModel: s.planModel || "", validatorModel: s.validatorModel || "",
  effort: s.effort || "", planEffort: s.planEffort || "", validatorEffort: s.validatorEffort || "",
})
// run limits; "" = the engine's default (shown as the placeholder). Cost and idle stop start from Settings → General.
const LIMITS = [["maxParallel", "Parallel builders", "4"], ["maxAttempts", "Attempts per feature", "3"],
  ["budgetSteps", "Step budget", "50"], ["budgetMinutes", "Time budget (min)", "30"],
  ["budgetUsd", "Cost cap (USD)", "No cap"], ["idleMinutes", "Idle stop (min)", "10"]] as const
type Limits = Record<(typeof LIMITS)[number][0], string>
// the fields as text; a saved limit may be a number or (saved before) a string; a 0 cost cap shows as none
const limitDefaults = (s: Settings): Limits => Object.fromEntries(LIMITS.map(([k]) => {
  const v = limitOf(s[k]); return [k, v === undefined || (k === "budgetUsd" && v === 0) ? "" : String(v)]
})) as Limits

export function NewRunDialog({ open, onOpenChange, onComputerSettings, repo, settings, onStarted, initialBrief = "", projectName, onSaveDefaults, mergeDflt }: {
  open: boolean; onOpenChange: (o: boolean) => void; repo: string; settings: Settings; onStarted: (space: string) => void
  onComputerSettings: () => void   // Settings › Computer use, where the switch for testers is
  mergeDflt: string   // what a run here asks before a merge when nobody picks
  initialBrief?: string; projectName?: string; onSaveDefaults?: (d: NonNullable<Project["defaults"]>) => Promise<void>
}) {
  const [issue, setIssue] = useState(""), [brief, setBrief] = useState(""), [err, setErr] = useState("")
  const [engine, setEngine] = useState("claude-code"), [validator, setValidator] = useState("")
  const [roles, setRoles] = useState(() => roleDefaults(settings))
  const role = (k: keyof typeof roles) => (v: string) => setRoles((r) => ({ ...r, [k]: v }))
  const [limits, setLimits] = useState<Limits>(() => limitDefaults(settings))
  const [starting, setStarting] = useState(false), [reading, setReading] = useState(false), [trust, setTrust] = useState("")
  const busy = useRef(false)  // the keyboard shortcut does not see the disabled button
  const [approve, setApprove] = useState(true), [mergeAsk, setMergeAsk] = useState("off")
  const [allowNoE2e, setAllowNoE2e] = useState(false), [skipUserTests, setSkipUserTests] = useState(false)
  const [profiles, setProfiles] = useState<{ names: string[]; default: string }>({ names: [], default: "" }), [profile, setProfile] = useState("")

  const saved = useRef(settings); saved.current = settings
  const dflt = useRef(mergeDflt); dflt.current = mergeDflt
  useEffect(() => {  // each open starts from the saved defaults; a settings change while it is open (Save as defaults, zoom) keeps the fields
    if (!open) return
    const settings = saved.current
    setEngine(settings.engine || "claude-code"); setValidator(settings.validator ?? ""); setRoles(roleDefaults(settings)); setLimits(limitDefaults(settings)); setApprove(settings.approvePlan !== false); setMergeAsk(dflt.current)
    setAllowNoE2e(!!settings.allowNoE2e); setSkipUserTests(!!settings.skipUserTests)
    setIssue(""); setErr(""); setProfile("")
    if (initialBrief) setBrief(initialBrief)
  }, [open, initialBrief])
  useEffect(() => {  // the repo's worktree setup profiles (Settings → Worktrees); "" = its default
    if (!open || !repo) return
    invoke<{ profiles: { name: string }[]; default: string }>("read_worktree_profiles", { repo })
      .then((p) => setProfiles({ names: (p?.profiles || []).map((x) => x.name), default: p?.default || "" }), () => setProfiles({ names: [], default: "" }))
  }, [open, repo])

  async function useIssue() {
    const text = issue.trim(); if (!text) return
    setErr(""); setReading(true)
    try { setBrief(await invoke<string>("brief_from_issue", { text, homeOverride: settings.practorumHome || "" })) }
    catch (e) { setErr(t("Could not read issue: {error}", { error: errorText(e) })) }
    setReading(false)
  }
  const disk = useDiskCheck(), testers = useDeskRules(open)?.projects.find((p) => p.repo === repo)?.testers   // undefined: not known, so not said
  async function start(diskAsked = false) {   // after the trust step: the disk was already checked
    if (busy.current) return
    setErr("")
    if (!repo) { setErr(t("Choose a project first")); return }
    if (!brief.trim()) { setErr(t("Write a brief first.")); return }
    busy.current = true; setStarting(true)
    try {
      if (!diskAsked && !(await disk.check(repo))) return
      const space = await invoke<string>("start_run", {
        repo, brief: brief.trim(), engine, validator, ...roles,
        homeOverride: settings.practorumHome || "", approve,  // on unless the user turned it off in Settings
        sandbox: settings.sandbox !== false,
        options: {  // the app watches this run, so the planner may ask its questions here
          ...runLimits(limits), questions: true, readiness: settings.readiness || "block", allowNoE2e, skipUserTests,
          ...(profile ? { worktreeProfile: profile } : {}),
          readinessBlockTests: !!settings.readinessTests, allowNotes: !!settings.allowNotes, mergeApproval: mergeFlag(mergeAsk, mergeDflt),
        },
      })
      onOpenChange(false); setBrief(""); onStarted(space); didAct("run-started")
    } catch (e) {
      if (trustFolder(e)) setTrust(trustFolder(e))  // the first run in this folder: ask, then start again
      else { setErr(t("Could not start: {error}", { error: errorText(e) })); toast.error(t("Run failed to start")) }
    }
    finally { busy.current = false; setStarting(false) }
  }

  const [pre, post] = t("Describe what to build in {repo}.").split("{repo}")
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="modal" className="gap-5 sm:max-w-xl"
        onKeyDown={(e) => { if ((e.metaKey || e.ctrlKey) && e.key === "Enter") { e.preventDefault(); start() } }}>
        <DialogHeader>
          <DialogTitle>{t("New run")}</DialogTitle>
          <DialogDescription>
            {pre}<span className="font-medium text-foreground">{base(repo)}</span>{post}{" "}
            {approve ? t("You review the plan before any code changes.") : t("It builds at once, without asking first.")}
          </DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center justify-between">
            <Label htmlFor="issue">{t("Start from an issue")} <span className="font-normal text-muted-foreground">{t("(optional)")}</span></Label>
            <Button id="issue-use" variant="ghost" size="xs" disabled={!issue.trim() || reading} onClick={useIssue}>
              {reading ? <Loader2 className="animate-spin" /> : <ArrowDownToLine />}{t("Turn into brief")}
            </Button>
          </div>
          <Textarea id="issue" value={issue} onChange={(e) => setIssue(e.target.value)} placeholder={t("Paste issue text or a link")} className="min-h-14" />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="brief">{t("Brief")}</Label>
          <Textarea id="brief" autoFocus value={brief} onChange={(e) => setBrief(e.target.value)} placeholder={t("Create a file hello.txt containing the word hello.")} className="min-h-28" />
          <BriefCheck text={brief} />
        </div>
        <div className="grid grid-cols-2 gap-4">
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="engine">{t("Builder")}</Label>
            <EngineSelect id="engine" value={engine} onChange={(v) => { setEngine(v); setRoles((r) => ({ ...r, model: "", planModel: "" })) }} />
            <ModelSelect id="model" engine={engine} value={roles.model} onChange={role("model")} />
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="validator">{t("Reviewer")}</Label>
            <EngineSelect id="validator" value={validator} onChange={(v) => { setValidator(v); role("validatorModel")("") }} none />
            <ModelSelect id="validator-model" engine={validator} value={roles.validatorModel} onChange={role("validatorModel")} />
          </div>
        </div>
        <div className="flex items-center gap-2">
          <Switch id="run-approve" checked={approve} onCheckedChange={setApprove} />
          <Label htmlFor="run-approve" className="font-normal">{t("Ask me before building")}</Label>
        </div>
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center gap-2">
            <Label htmlFor="run-merge-ask" className="font-normal">{t("Ask me before a merge")}</Label>
            <Select items={MERGE_ASK.map(([value, l]) => ({ value, label: t(l) }))} value={mergeAsk} onValueChange={(v) => setMergeAsk(String(v ?? "off"))}>
              <SelectTrigger id="run-merge-ask" size="sm" className="w-40" aria-describedby="run-merge-ask-why"><SelectValue /></SelectTrigger>
              <SelectContent>{MERGE_ASK.map(([v, l]) => <SelectItem key={v} value={v}>{t(l)}</SelectItem>)}</SelectContent>
            </Select>
          </div>
          <p id="run-merge-ask-why" className="text-xs text-muted-foreground">{t(MERGE_ASK_WHY[mergeAsk] || "")}</p>
          <TeamNote k="merge_approval" />
          <TeamNote k="budget_usd" />
          <TeamNote k="other_vendor" />
        </div>
        <Collapsible>
          <CollapsibleTrigger render={<Button id="run-advanced" variant="ghost" size="xs" className="-ml-2 [&[data-panel-open]>svg]:rotate-90" />}>
            <ChevronRight className="transition-transform" />{t("Advanced")}
          </CollapsibleTrigger>
          <CollapsibleContent className="grid grid-cols-3 gap-4 pt-3">
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="plan-model">{t("Plan")}</Label>
              <ModelSelect id="plan-model" engine={engine} value={roles.planModel} onChange={role("planModel")} />
              <EffortSelect id="plan-effort" engine={engine} value={roles.planEffort} onChange={role("planEffort")} />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="effort">{t("Build")}</Label>
              <EffortSelect id="effort" engine={engine} value={roles.effort} onChange={role("effort")} />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="validator-effort">{t("Review")}</Label>
              <EffortSelect id="validator-effort" engine={validator} value={roles.validatorEffort} onChange={role("validatorEffort")} />
            </div>
            <div id="run-limits" className="col-span-3 grid grid-cols-3 gap-4">
              {LIMITS.map(([k, label, ph]) => (
                <div key={k} className="flex flex-col gap-1.5">
                  <Label htmlFor={"limit-" + k} className="text-xs font-normal text-muted-foreground">{t(label)}</Label>
                  <Input id={"limit-" + k} type="number" min={k === "budgetUsd" || k === "idleMinutes" ? 0 : 1} step={k === "budgetUsd" ? 0.5 : 1}
                    inputMode={k === "budgetUsd" ? "decimal" : "numeric"} placeholder={k === "budgetUsd" ? t(ph) : ph} value={limits[k]}
                    onChange={(e) => setLimits((l) => ({ ...l, [k]: e.target.value }))} className="h-8" />
                </div>
              ))}
            </div>
            {profiles.names.length > 1 && (
              <div className="col-span-3 flex flex-col gap-1.5">
                <Label htmlFor="run-profile" className="text-xs font-normal text-muted-foreground">{t("Worktree setup profile")}</Label>
                <Select items={[{ value: "", label: t("Default ({name})", { name: profiles.default }) }, ...profiles.names.map((n) => ({ value: n, label: n }))]}
                  value={profile} onValueChange={(v) => setProfile(String(v ?? ""))}>
                  <SelectTrigger id="run-profile" size="sm" className="w-60"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    <SelectItem value="">{t("Default ({name})", { name: profiles.default })}</SelectItem>
                    {profiles.names.map((n) => <SelectItem key={n} value={n}>{n}</SelectItem>)}
                  </SelectContent>
                </Select>
              </div>
            )}
            <div className="col-span-3 flex items-center gap-2">
              <Switch id="run-allow-no-e2e" checked={allowNoE2e} onCheckedChange={setAllowNoE2e} />
              <Label htmlFor="run-allow-no-e2e" className="font-normal">{t("Allow a plan without an end-to-end check")}</Label>
            </div>
            <div className="col-span-3 flex items-center gap-2">
              <Switch id="run-user-tests" checked={!skipUserTests} onCheckedChange={(v) => setSkipUserTests(!v)} />
              <Label htmlFor="run-user-tests" className="font-normal">{t("User tests: a tester tries the plan's scenarios")}</Label>
            </div>
            {testers !== undefined && <p id="run-testers-apps" className="col-span-3 flex items-center gap-2 text-sm">
              {testers ? t("Testers may use apps: on") : t("Testers may use apps: off")}
              <Button id="run-testers-setting" variant="link" size="xs" onClick={() => { onOpenChange(false); onComputerSettings() }}>{t("Change in Settings")}</Button>
            </p>}
          </CollapsibleContent>
        </Collapsible>
        {err && <p id="run-err" className="text-sm text-destructive">{err}</p>}
        <DialogFooter>
          {onSaveDefaults && <Button id="save-defaults" variant="ghost" className="mr-auto" title={t("New runs in this project start from these choices")}
            // limits as numbers (start_run takes numbers); an empty field is null: the engine's default, over the app's
            onClick={() => onSaveDefaults({ engine, validator, ...roles, ...Object.fromEntries(LIMITS.map(([k]) => [k, limitOf(limits[k]) ?? null])),
                                            approvePlan: approve, mergeApproval: mergeAsk, allowNoE2e })}><Save />{t("Save as {name} defaults", { name: projectName ?? "" })}</Button>}
          <Button id="cancel" variant="outline" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
          <Button id="start" disabled={starting} onClick={() => start()}>
            {starting ? <Loader2 className="animate-spin" /> : <Play className="fill-current" />}{starting ? t("Starting…") : t("Start run")}
            <Kbd className="ml-1 bg-black/20 text-current">⌘↵</Kbd>
          </Button>
        </DialogFooter>
      </DialogContent>
      <TrustDialog run folder={trust} onClose={() => setTrust("")} onDone={(ok) => { if (ok) start(true); else setErr(t("This folder is not trusted, so no run starts in it.")) }} />
      {disk.dialog}
    </Dialog>
  )
}
