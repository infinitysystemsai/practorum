// Settings → Services and Permissions: per-repo run settings saved on this Mac, never in the repo.
import { RuleDefaults } from "@/components/rule-defaults"
import { RuleTester } from "@/components/rule-tester"
import { useContext, useEffect, useState } from "react"
import { Plus, Trash2 } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Textarea } from "@/components/ui/textarea"
import { base } from "@/lib/format"
import { cn } from "@/lib/utils"
import { PageTitle } from "@/views/settings-view"
import { t } from "@/lib/i18n"
import { invoke, type PermissionRules, type Service } from "@/lib/tauri"
import { errorText } from "@/lib/errors"

function Head({ title, description, vars, action }: { title: string; description?: string; vars?: Record<string, string>; action?: React.ReactNode }) {
  const same = useContext(PageTitle) === title   // the page header already shows this title
  if (same && !description && !action) return null
  return (
    <div className="flex items-end justify-between gap-4">
      <div>{!same && <h2 className="text-title font-medium">{t(title)}</h2>}{description && <p className={cn("text-sm text-muted-foreground", !same && "mt-1")}>{t(description, vars)}</p>}</div>
      {action}
    </div>
  )
}

const BLANK: Service = { name: "", start: "", health: "", stop: "" }

export function Services({ repo }: { repo: string }) {
  // what was read, and for which repo: Save writes only a list read for the repo on screen (never [] after a failed
  // read, never one project's services into another after a quick switch)
  const [list, setList] = useState<Service[]>([]), [readFor, setReadFor] = useState("")
  useEffect(() => {
    setList([]); setReadFor("")
    if (!repo) return
    let live = true
    invoke<Service[]>("read_services", { repo }).then((l) => { if (live) { setList(Array.isArray(l) ? l : []); setReadFor(repo) } },
      () => { if (live) toast.error(t("Could not read the services")) })
    return () => { live = false }
  }, [repo])
  const change = (i: number, p: Partial<Service>) => setList((l) => l.map((s, j) => (j === i ? { ...s, ...p } : s)))
  async function save() {
    if (readFor !== repo) return
    try {
      await invoke("write_services", { repo, services: list.filter((s) => s.name.trim() || s.start.trim()) })
      toast.success(t("Services saved"))
    } catch (e) { toast.error(t("Could not save: {error}", { error: errorText(e) })) }
  }
  if (!repo) return <Head title="Services" description="Choose a project first" />
  return (
    <section className="flex flex-col gap-4">
      <Head title="Services"
        action={<div className="flex gap-2">
          <Button id="svc-add" variant="outline" size="sm" onClick={() => setList((l) => [...l, { ...BLANK }])}><Plus />{t("Add service")}</Button>
          <Button id="svc-save" size="sm" disabled={readFor !== repo} onClick={save}>{t("Save")}</Button>
        </div>} />
      {list.length === 0 && <p className="rounded-lg border border-dashed px-6 py-10 text-center text-sm text-muted-foreground">{t("No services. Add a database or a dev server the checks need.")}</p>}
      {list.map((s, i) => (
        <div key={i} className="svc grid grid-cols-2 gap-3 rounded-lg border bg-card p-4">
          <div className="flex flex-col gap-1.5">
            <Label htmlFor={`svc-name-${i}`}>{t("Name")}</Label>
            <Input id={`svc-name-${i}`} className="svc-name font-mono text-xs" value={s.name} placeholder="web" spellCheck={false} onChange={(e) => change(i, { name: e.target.value })} />
          </div>
          <div className="flex items-end justify-end">
            <Button variant="ghost" size="sm" aria-label={s.name ? t("Remove {name}", { name: s.name }) : t("Remove service")} onClick={() => setList((l) => l.filter((_, j) => j !== i))}><Trash2 />{t("Remove")}</Button>
          </div>
          <div className="col-span-2 flex flex-col gap-1.5">
            <Label htmlFor={`svc-start-${i}`}>{t("Start command")}</Label>
            <Input id={`svc-start-${i}`} className="svc-start font-mono text-xs" value={s.start} placeholder="npm run dev -- --port $PORT" spellCheck={false} onChange={(e) => change(i, { start: e.target.value })} />
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor={`svc-health-${i}`}>{t("Health check")} <span className="font-normal text-muted-foreground">{t("(command or URL)")}</span></Label>
            <Input id={`svc-health-${i}`} className="svc-health font-mono text-xs" value={s.health || ""} placeholder="http://127.0.0.1:$PORT/" spellCheck={false} onChange={(e) => change(i, { health: e.target.value })} />
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor={`svc-stop-${i}`}>{t("Stop command")} <span className="font-normal text-muted-foreground">{t("(optional)")}</span></Label>
            <Input id={`svc-stop-${i}`} className="svc-stop font-mono text-xs" value={s.stop || ""} placeholder="docker compose down" spellCheck={false} onChange={(e) => change(i, { stop: e.target.value })} />
          </div>
        </div>
      ))}
      <p className="text-xs text-muted-foreground">
        {t("Each service gets a free port:")} <code className="font-mono">$PORT</code> {t("in its own commands,")} <code className="font-mono">PRACTORUM_PORT_&lt;NAME&gt;</code> {t("for the checks and user tests. A health URL must be on 127.0.0.1 or localhost. Commands run sandboxed like the checks; their output is kept with the run.")}
      </p>
    </section>
  )
}

const KINDS = [["block", "Block", "Refused. The builder must work without them."], ["ask", "Ask", "Sent to you to allow or deny, like a chat's permission prompt."],
  ["allow", "Allow", "Always allowed. In a project, it lifts a global ask or block rule with the same pattern."]] as const

const listOf = (r: Record<string, string>, k: string) => r[k].split("\n").map((l) => l.trim()).filter(Boolean)
const asJson = (r: Record<string, string>) => JSON.stringify({ allow: listOf(r, "allow"), ask: listOf(r, "ask"), block: listOf(r, "block") }, null, 2)

export function Permissions({ repo }: { repo: string }) {
  const [scope, setScope] = useState<"global" | "project">("global")
  const [text, setText] = useState<Record<string, string>>({ allow: "", ask: "", block: "" })
  const [mode, setMode] = useState<"lists" | "json">("lists"), [json, setJson] = useState(""), [jsonErr, setJsonErr] = useState("")
  const [loaded, setLoaded] = useState(false)   // Save waits for the scope's rules: it would write the ones on screen over them
  const target = scope === "project" ? repo : ""
  // the JSON text follows the loaded rules, so it always shows the scope that Save writes
  function show(next: Record<string, string>) { setText(next); setJson(asJson(next)); setJsonErr("") }
  useEffect(() => {
    let live = true
    show({ allow: "", ask: "", block: "" }); setLoaded(false)
    if (scope === "project" && !repo) return
    invoke<PermissionRules>("read_permissions", { repo: target })
      .then((r) => { if (live) { show({ allow: (r?.allow || []).join("\n"), ask: (r?.ask || []).join("\n"), block: (r?.block || []).join("\n") }); setLoaded(true) } },
        () => toast.error(t("Could not read the permission rules")))
    return () => { live = false }
  }, [scope, repo, target])
  const lines = (k: string) => listOf(text, k)
  // JSON mode edits the same three lists; anything that is not that shape keeps Save off and says why
  function editJson(v: string) {
    setJson(v)
    try {
      const o = JSON.parse(v)
      if (!o || typeof o !== "object" || Array.isArray(o)) throw new Error(t("an object with allow, ask and block lists"))
      const next: Record<string, string> = {}
      for (const k of ["allow", "ask", "block"]) {
        const xs = o[k] ?? []
        if (!Array.isArray(xs) || xs.some((x) => typeof x !== "string")) throw new Error(t("{key} must be a list of patterns", { key: k }))
        next[k] = xs.join("\n")
      }
      setText(next); setJsonErr("")
    } catch (e) { setJsonErr(e instanceof Error ? e.message : String(e)) }
  }
  function toMode(m: "lists" | "json") {
    if (m === "json") { setJson(asJson(text)); setJsonErr("") }
    setMode(m)
  }
  async function save() {
    try {
      await invoke("write_permissions", { repo: target, allow: lines("allow"), ask: lines("ask"), block: lines("block") })
      toast.success(t("Permission rules saved"))
    } catch (e) { toast.error(t("Could not save: {error}", { error: errorText(e) })) }
  }
  return (
    <section className="flex flex-col gap-4">
      <Head title="Permissions"
        action={<Button id="perm-save" size="sm" disabled={!loaded || (mode === "json" && !!jsonErr)} onClick={save}>{t("Save")}</Button>} />
      <Tabs value={scope} onValueChange={(v) => setScope(v as "global" | "project")}>
        <TabsList>
          <TabsTrigger value="global" id="perm-global">{t("All projects")}</TabsTrigger>
          <TabsTrigger value="project" id="perm-project" disabled={!repo}>{repo ? base(repo) : t("This project")}</TabsTrigger>
        </TabsList>
      </Tabs>
      <Tabs value={mode} onValueChange={(v) => toMode(v as "lists" | "json")}>
        <TabsList aria-label={t("How to edit the rules")}>
          <TabsTrigger value="lists" id="perm-mode-lists">{t("Lists")}</TabsTrigger>
          <TabsTrigger value="json" id="perm-mode-json">JSON</TabsTrigger>
        </TabsList>
      </Tabs>
      {mode === "json" ? (
        <div className="flex flex-col gap-1.5 rounded-lg border bg-card p-4">
          <Textarea id="perm-json" value={json} onChange={(e) => editJson(e.target.value)} aria-label={t("The rules as JSON")} aria-invalid={!!jsonErr}
            className="min-h-48 font-mono text-xs" spellCheck={false} />
          {jsonErr && <p id="perm-json-error" role="alert" className="text-xs text-destructive">{jsonErr}</p>}
        </div>
      ) : <div className="flex flex-col gap-5 rounded-lg border bg-card p-4">
        {KINDS.map(([k, label, hint]) => (
          <div key={k} className="flex flex-col gap-1.5">
            <Label htmlFor={`perm-${k}`}>{t(label)} <span className="font-normal text-muted-foreground">{t("(a pattern per line)")}</span></Label>
            <Textarea id={`perm-${k}`} value={text[k]} onChange={(e) => setText((x) => ({ ...x, [k]: e.target.value }))}
              placeholder={k === "block" ? "rm -rf\ncurl" : k === "ask" ? "git push" : "npm test"} className="min-h-16 font-mono text-xs" spellCheck={false} />
            <p className="text-xs text-muted-foreground">{t(hint)}</p>
          </div>
        ))}
      </div>}
      <RuleTester repo={target} />
      {scope === "global" && <RuleDefaults />}
      <p className="text-xs text-muted-foreground">
        {t("A pattern is a command prefix (")}<code className="font-mono">git push</code> {t("matches")} <code className="font-mono">git push origin main</code>{t(") or a rule of the claude CLI such as")}{" "}
        <code className="font-mono">Bash(npm publish:*)</code>{t(". Claude Code builds keep them even with their permission checks off. Codex takes command rules only from its own config, so a Codex build notes that these are not applied.")}
      </p>
    </section>
  )
}
