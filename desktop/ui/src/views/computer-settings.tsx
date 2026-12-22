import { useEffect, useRef, useState } from "react"
import { CircleAlert, CircleCheck, Plus, TriangleAlert, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { NEVER, Permissions } from "@/components/computer-use"
import { useDeskRules } from "@/lib/desk"
import { rawError, toastError } from "@/lib/errors"
import { t } from "@/lib/i18n"
import { invoke, type DeskApp, type DeskChange, type DeskKind, type DeskLists, type DeskNobody, type DeskProject, type DeskRules } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { Row, Section } from "@/views/settings-view"

type Save = (c: DeskChange) => Promise<boolean>

const LISTS: [DeskLists, string, string][] = [
  ["own", "Each its own", "Each chat and each automation has its own list. Runs use the list of their project."],
  ["project", "One for each project", "The chats, automations and runs of a project use its list. A chat in no project keeps its own."],
  ["all", "One for everything", "Every chat, automation and run uses the same list."],
]
const NOBODY: ["skip" | "wait" | "allow", string, string][] = [
  ["skip", "Skip it and tell me", "The agent goes on without it and says so. What it skipped is in the Inbox."],
  ["wait", "Wait for me", "The question waits in the Inbox for up to 12 hours, then it is skipped. Codex cannot wait, so for it this works like the first choice."],
  ["allow", "Do what I tick", "Acts of the kinds you tick go ahead without asking you. Everything else is skipped."],
]
const KINDS: [DeskKind, string][] = [["send", "Send"], ["delete", "Delete"], ["pay", "Pay"]]

/** One choice of a few, each with a line that says what it means. Buttons and not radios: an arrow key on a radio would save. */
function Choices<T extends string>({ id, label, value, options, onPick }: { id: string; label: string; value: T; options: [T, string, string][]; onPick: (v: T) => void }) {
  return (
    <div id={id} role="group" aria-label={t(label)} className="overflow-hidden rounded-lg border bg-card">
      {options.map(([v, name, why]) => (
        <button key={v} data-value={v} aria-pressed={value === v} onClick={() => { if (value !== v) onPick(v) }}
          className="flex w-full items-start gap-3 border-b px-4 py-3 text-left outline-none last:border-0 hover:bg-muted/40 focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:ring-inset">
          <span aria-hidden className={cn("mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full border", value === v ? "border-brand" : "border-muted-foreground/60")}>
            {value === v && <span className="size-2 rounded-full bg-brand" />}</span>
          <span className="flex min-w-0 flex-col gap-0.5"><span className="text-sm">{t(name)}</span><span className="text-xs text-muted-foreground">{t(why)}</span></span>
        </button>
      ))}
    </div>
  )
}

/** A choice for nobody there in words (null: as in Settings). */
export const nobodyText = (n: DeskNobody | null) => n === null ? t(INHERIT[1]) : typeof n === "string" ? t(NOBODY.find(([v]) => v === n)?.[1] ?? n)
  : `${t("Do what I tick")}: ${n.allow.map((k) => t(KINDS.find(([x]) => x === k)?.[1] ?? k)).join(", ") || t("nothing ticked")}`

const INHERIT: ["settings", string, string] = ["settings", "As in Settings", "What Settings › Computer use says, now and after a change there."]

/** What happens when nobody is there: one of the choices, and with Do what I tick its ticks. `inherit`: a first choice that
 *  stands for the one in Settings (null). Ids: `{id}-nobody`, `{id}-ticks`, `{id}-send-pays`. */
export function NobodyChoice({ id, value, inherit, onChange }: { id: string; value: DeskNobody | null; inherit?: boolean; onChange: (v: DeskNobody | null) => void }) {
  const picked = value === null ? "settings" : typeof value === "string" ? value : "allow", ticks = value && typeof value !== "string" ? value.allow : []
  return (
    <>
      <Choices id={id + "-nobody"} label="When nobody is there" value={picked} options={inherit ? [INHERIT, ...NOBODY] : NOBODY}
        onPick={(v) => onChange(v === "settings" ? null : v === "allow" ? { allow: [] } : v)} />
      {picked === "allow" && (
        <div className="flex flex-col gap-3 rounded-lg border bg-card px-4 py-3.5">
          <div id={id + "-ticks"} role="group" aria-label={t("Goes ahead without asking")} className="flex flex-wrap gap-x-6 gap-y-2">
            {KINDS.map(([k, name]) => (
              <label key={k} className="flex items-center gap-2 text-sm">
                <input type="checkbox" data-kind={k} className="size-4 accent-brand" checked={ticks.includes(k)}
                  onChange={(e) => onChange({ allow: e.target.checked ? [...ticks, k] : ticks.filter((x) => x !== k) })} />{t(name)}
              </label>
            ))}
          </div>
          <Warning>{t("Text inside an app can trick an agent into doing this.")}</Warning>
          {ticks.includes("send") && <p id={id + "-send-pays"} className="text-xs text-muted-foreground">{t("In an app that pays, sending can also send money: tick Send only if every app of the job may do that.")}</p>}
          <p className="text-xs text-muted-foreground">{t("Always skipped: passwords, sign-ins, installs, your mouse, and anything Practorum is not sure about.")}</p>
        </div>
      )}
    </>
  )
}

function Warning({ children, className }: { children: React.ReactNode; className?: string }) {
  return <p className={cn("flex items-start gap-2 text-xs", className)}><TriangleAlert aria-hidden className="mt-px size-3.5 shrink-0 text-warning" /><span className="min-w-0">{children}</span></p>
}

/** A list of apps: `label` says whose. A new app waits for a yes in a dialog of the system. */
export function Apps({ id, label, apps, project, save }: { id: string; label: string; apps: DeskApp[]; project?: string; save: Save }) {
  const [app, setApp] = useState(""), field = useRef<HTMLInputElement>(null)
  return (
    <div id={id} className="desk-apps flex flex-col gap-2.5 px-4 py-3.5">
      <p id={id + "-label"} className="text-sm">{label}</p>
      <ul aria-labelledby={id + "-label"} className="flex flex-wrap gap-1.5">
        {apps.map((a) => (
          <li key={a.name} title={a.id} className="desk-app flex min-w-0 items-center gap-1 rounded-md border bg-muted/50 py-0.5 pr-0.5 pl-2 text-xs">
            <span className="min-w-0 wrap-anywhere">{a.name}{a.real && <span className="text-muted-foreground"> ({a.real}, {a.id})</span>}</span>
            <Button size="icon-xs" variant="ghost" aria-label={t("Remove {name}", { name: a.name })}
              onClick={() => save({ remove: { project, app: a.name } }).then((ok) => { if (ok) field.current?.focus() })}><X /></Button>
          </li>
        ))}
        {!apps.length && <li className="text-xs text-muted-foreground">{t("No apps yet.")}</li>}
      </ul>
      <form className="flex max-w-sm flex-wrap items-center gap-2" onSubmit={(e) => { e.preventDefault(); const name = app.trim(); if (name) save({ add: { project, app: name } }).then((ok) => { if (ok) setApp("") }) }}>
        <Input ref={field} value={app} onChange={(e) => setApp(e.target.value)} placeholder={t("App name")} aria-label={t("App name")} aria-describedby={id + "-label"} spellCheck={false} className="h-8 w-auto min-w-0 flex-1 basis-28" />
        <Button type="submit" size="sm" variant="outline" disabled={!app.trim()}><Plus />{t("Add")}</Button>
      </form>
    </div>
  )
}

function ProjectCard({ p, n, rules, save }: { p: DeskProject; n: number; rules: DeskRules; save: Save }) {
  const id = "desk-project-" + n
  return (
    <section data-repo={p.repo} aria-labelledby={id} className="desk-project rounded-lg border bg-card">
      <div className="flex min-w-0 flex-col gap-0.5 border-b px-4 py-3">
        <h3 id={id} className="text-sm font-medium wrap-anywhere">{p.name}</h3>
        <span className="truncate font-mono text-meta text-muted-foreground" title={p.repo}>{p.repo}</span>
      </div>
      {p.gone && (
        <div className="flex flex-wrap items-center justify-between gap-3 border-b px-4 py-3">
          <Warning className="min-w-0 flex-1 basis-32">{t("This folder is gone, or it is no git repository any more.")}</Warning>
          <Button size="xs" variant="outline" className="desk-forget" onClick={() => { save({ forget: { project: p.repo } }) }}>{t("Remove its settings")}</Button>
        </div>
      )}
      <Row label="Testers may use apps on this Mac" htmlFor={id + "-testers"} hint={rules.system.linux ? "The tester of a run works in the listed apps. On Linux it cannot try an app that the run built in its window."
        : rules.system.windows && !p.windows_programs ? "The tester of a run works in the listed apps."
        : rules.system.windows ? "The tester of a run works in the listed apps and tries the app that the run built."
        : "The tester of a run works in the listed apps and tries the app that the run built. The QA pass of a pull request tries only the app that it started."}>
        <Switch id={id + "-testers"} checked={p.testers} onCheckedChange={(on) => { save({ testers: { project: p.repo, on } }) }} />
      </Row>
      {rules.system.windows && (p.testers || p.windows_programs) && (
        <Row label="Built Windows programs may run outside the sandbox" htmlFor={id + "-windows"} hint={<Warning>{t("Unchecked code from this project then runs with all your rights: it can leave programs running and change Practorum itself.")}</Warning>}>
          <Switch id={id + "-windows"} checked={p.windows_programs} onCheckedChange={(on) => { save({ windows_programs: { project: p.repo, on } }) }} />
        </Row>
      )}
      {rules.lists !== "all" && (rules.lists === "project" || p.testers || p.apps.length > 0) && (
        <Apps id={id + "-apps"} label={rules.lists === "project" ? t("Apps for its chats, automations and runs") : t("Apps for its runs")} apps={p.apps} project={p.repo} save={save} />
      )}
    </section>
  )
}

// the sentences of the core speak to the agent
const toUser = (s: string) => s.replace(/Ask the user to (\w)/, (_, c: string) => c.toUpperCase()).replace(" and to ", " and ")

function Works({ rules }: { rules: DeskRules }) {
  const w = rules.works, ok = !!w?.act && !w.missing.length
  return (
    <div id="desk-works" className="flex flex-col gap-2.5 rounded-lg border bg-card px-4 py-3 text-xs">
      <p className="flex items-start gap-2">
        {ok ? <CircleCheck aria-hidden className="mt-px size-3.5 shrink-0 text-brand" /> : <CircleAlert aria-hidden className="mt-px size-3.5 shrink-0 text-warning" />}
        <span className="min-w-0">{[
          !w ? t("Agents cannot use other apps on {system} yet.", { system: rules.system.name })
            : w.missing.length ? t("Something is missing before agents can use other apps.")
            : w.act ? t("On {system} agents can look at other apps and work in them.", { system: rules.system.name })
            : w.look ? t("On {system} agents can look at other apps, but they cannot press or type.", { system: rules.system.name })
            : t("Agents cannot use other apps now."),
          w?.act && !w.mouse && t("They cannot use your mouse."),
          rules.system.linux && t("An app that a run built cannot be tried in its window."),
        ].filter(Boolean).join(" ")}</span>
      </p>
      {rules.system.windows || rules.system.linux ? !!w?.missing.length && <ul className="flex flex-col gap-1 pl-5.5">{w.missing.map((m) => <li key={m}>{toUser(m)}</li>)}</ul> : w && <Permissions open />}
    </div>
  )
}

/** Settings › Computer use: which apps agents may use and what happens when nobody is there. The core keeps it, and what gives
 *  an agent more waits for a yes in a dialog of the system (desktop/src-tauri/src/desk/rules.rs). */
export function ComputerSettings() {
  const read = useDeskRules(true), [saved, setSaved] = useState<{ after: typeof read; rules: DeskRules } | null>(null), busy = useRef(false), [asks, setAsks] = useState(false), at = useRef<string>(undefined)
  // what had the focus may be gone with the change of a project: its first switch gets it, or the list of projects
  useEffect(() => {
    if (!at.current || document.activeElement !== document.body) return
    const card = [...document.querySelectorAll<HTMLElement>(".desk-project")].find((p) => p.dataset.repo === at.current)
    ;(card?.querySelector<HTMLElement>("[role=switch]") ?? document.getElementById("desk-projects"))?.focus({ preventScroll: true })
  }, [saved])
  const rules = saved && saved.after === read ? saved.rules : read   // the answer of a save counts until the next read
  if (rules === undefined) return null
  if (!rules) return <p id="desk-unread" role="alert" className="rounded-lg border border-warning/40 bg-warning/5 p-3 text-sm">{t("Practorum could not read these settings. Open this page again.")}</p>
  // one change at a time: the dialog of the system is open meanwhile
  const save: Save = async (change) => {
    if (busy.current) return false
    busy.current = true; setAsks(true); at.current = (Object.values(change)[0] as { project?: string }).project
    try { const r = await invoke<DeskRules | null>("set_desk_rules", { change }); if (r) setSaved({ after: read, rules: r }); return true }
    catch (e) { if (/did not agree/.test(rawError(e))) toast(t("Nothing changed.")); else toastError(e, t("Could not save it")); return false }
    finally { busy.current = false; setAsks(false) }
  }
  return (
    <div className="flex flex-col gap-10">
      <span role="status" className="sr-only">{asks ? t("Saving. If this gives agents more, a dialog of the system asks you first.") : ""}</span>
      <div className="flex flex-col gap-3">
        {rules.problem && (
          <div id="desk-problem" role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-warning/40 bg-warning/5 p-3 text-xs">
            <p className="min-w-0 flex-1 basis-32">{rules.problem === "new" ? t("A newer Practorum saved these settings, and this one cannot read them.") : t("The saved settings are damaged.")}
              {" "}{t("So no agent may use another app now. Choose again here, or confirm computer use again in a chat. The old file is kept.")}</p>
            <Button size="xs" variant="outline" onClick={() => save({ lists: rules.lists }).then((ok) => { if (ok) document.querySelector<HTMLElement>('#desk-lists [aria-pressed="true"]')?.focus({ preventScroll: true }) })}>{t("Use the settings shown here")}</Button>
          </div>
        )}
        <Works rules={rules} />
      </div>
      <Section title="App lists" description="An agent uses only apps on its list. When you add one on this page, the system asks you first.">
        <Choices id="desk-lists" label="App lists" value={rules.lists} options={LISTS} onPick={(lists) => save({ lists })} />
        {rules.lists === "all" && <div className="rounded-lg border bg-card"><Apps id="desk-all" label={t("Apps for everything")} apps={rules.all} save={save} /></div>}
        <div className="flex flex-col gap-1.5 text-xs text-muted-foreground">
          <p>{t("A code editor has a terminal inside: an agent that may use it can run commands there, outside its sandbox.")}</p>
          <p>{t("Never, whatever a list says: {list}.", { list: t(NEVER) })}</p>
        </div>
      </Section>
      <Section title="When nobody is there" description="A run or an automation wants to do something that needs your yes, and you are away. A chat always asks you.">
        <NobodyChoice id="desk" value={rules.nobody} onChange={(nobody) => { if (nobody) save({ nobody }) }} />
      </Section>
      <Section title="Projects" description="Off at the start: no run uses another app until you turn it on for its project.">
        <div id="desk-projects" role="group" aria-label={t("Projects")} tabIndex={-1} className="flex flex-col gap-4 outline-none">
          {rules.projects.length ? rules.projects.map((p, n) => <ProjectCard key={p.repo} p={p} n={n} rules={rules} save={save} />)
            : <p id="desk-no-projects" className="rounded-lg border border-dashed px-6 py-6 text-center text-sm text-muted-foreground">{t("No projects yet. A project you add shows here.")}</p>}
        </div>
      </Section>
    </div>
  )
}
