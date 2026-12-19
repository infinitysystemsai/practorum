import { useCallback, useEffect, useState } from "react"
import { BookOpen, FolderOpen, Link2, Plus, Puzzle, Search } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Sheet, SheetContent, SheetDescription, SheetFooter, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Switch } from "@/components/ui/switch"
import { Textarea } from "@/components/ui/textarea"
import { Markdown } from "@/components/markdown"
import { invoke, type Plugin, type Skill } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { t, tn } from "@/lib/i18n"
import { toastError, errorText } from "@/lib/errors"

const SOURCES: [string, string][] = [["all", "All"], ["user", "User"], ["project", "Project"], ["plugin", "Plugins"], ["codex", "Codex"]]
const SOURCE_LABEL: Record<Skill["source"], string> = { user: "user", project: "project", plugin: "plugin", codex: "Codex" }
const NAME_RULE = /^[a-z0-9]+(-[a-z0-9]+)*$/

function Chips({ value, set, options, label }: { value: string; set: (v: string) => void; options: [string, string][]; label: string }) {
  return (
    <div className="flex flex-wrap gap-1.5" role="group" aria-label={t(label)}>
      {options.map(([id, text]) => (
        <button key={id} data-v={id} aria-pressed={value === id} onClick={() => set(id)}
          className={cn("skill-chip rounded-full border px-2.5 py-0.5 text-xs text-muted-foreground hover:text-foreground", value === id && "border-brand bg-brand/10 text-foreground")}>{text}</button>
      ))}
    </div>
  )
}

/** Skills and plugins of the agent CLIs: list, read, turn on or off where the CLI allows it, add a skill. */
export function Skills({ repo }: { repo: string }) {
  const [data, setData] = useState<{ skills: Skill[]; plugins: Plugin[] } | null>(null)
  const [source, setSource] = useState("all"), [q, setQ] = useState("")
  const [viewing, setViewing] = useState<{ skill: Skill; body: string } | null>(null)
  const [adding, setAdding] = useState(false)
  const load = useCallback(() => {
    invoke<{ skills: Skill[]; plugins: Plugin[] } | null>("list_skills", { repo: repo || null }).then((d) => setData(d || { skills: [], plugins: [] }), (e) => toastError(e, t("Could not read it")))
  }, [repo])
  useEffect(load, [load])

  async function call(cmd: string, args: Record<string, unknown>, ok: string) {
    try { await invoke(cmd, args); toast.success(ok) } catch (e) { toastError(e, t("Could not change it")) }
    load()
  }
  async function view(s: Skill) {
    try { const r = await invoke<{ body: string }>("read_skill", { path: s.path, repo: repo || null }); setViewing({ skill: s, body: r?.body || "" }) }
    catch (e) { toastError(e, t("Could not read it")) }
  }
  const reveal = (s: Skill) => invoke("reveal_skill", { path: s.path, repo: repo || null }).catch((e) => toastError(e, t("Could not open it")))

  const needle = q.trim().toLowerCase()
  const skills = (data?.skills || []).filter((s) => (source === "all" || s.source === source)
    && (s.name + " " + s.description + " " + s.plugin).toLowerCase().includes(needle))
  const plugins = (data?.plugins || []).filter((p) => (p.id + " " + p.description).toLowerCase().includes(needle))
  return (
    <section className="flex flex-col gap-4" id="skills">
      <div className="flex items-end justify-between gap-4">
        <div>
          <h2 className="text-title font-medium">{t("Skills and plugins")}</h2>
          <p className="mt-1 text-sm text-muted-foreground">{t("Instructions the agent CLIs load when a task needs them: your own, this project's, and those that come with plugins.")}</p>
        </div>
        <Button id="skill-new" size="sm" onClick={() => setAdding(true)}><Plus />{t("Add skill")}</Button>
      </div>
      <div className="flex flex-wrap items-center gap-3">
        <div className="relative w-56">
          <Search className="absolute top-2 left-2.5 size-4 text-muted-foreground" />
          <Input id="skill-search" aria-label={t("Search skills")} value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Search skills")} className="pl-8" />
        </div>
        <Chips value={source} set={setSource} options={SOURCES.map(([id, x]) => [id, id === "codex" ? x : t(x)] as [string, string])} label="Source" />
      </div>
      {!data && <p className="text-sm text-muted-foreground">{t("Reading skills…")}</p>}
      {data && skills.length === 0 && <p className="rounded-lg border border-dashed px-6 py-8 text-center text-sm text-muted-foreground">{t("No skills found here.")}</p>}
      <ul id="skill-list" className="flex flex-col rounded-lg border empty:hidden" aria-label={t("Skills")}>
        {skills.map((s) => (
          <li key={s.path} data-name={s.name} data-source={s.source} className="skill-row flex items-start gap-3 border-b px-4 py-3 last:border-0">
            <BookOpen className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
            <div className="flex min-w-0 flex-1 flex-col gap-1">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-sm font-medium">{s.name}</span>
                <Badge variant="outline">{s.source === "codex" ? SOURCE_LABEL.codex : t(SOURCE_LABEL[s.source])}{s.plugin ? ` · ${s.plugin.split("@")[0]}` : ""}</Badge>
                {s.cli === "codex" && s.source === "plugin" && <Badge variant="outline">Codex</Badge>}
              </div>
              {s.linked ? <p className="flex items-center gap-1 text-xs text-muted-foreground"><Link2 className="size-3" />{t("Links outside its folder, to {path}; not read.", { path: s.linked })}</p>
                : s.description && <p className="line-clamp-2 text-xs text-muted-foreground">{s.description}</p>}
              <code className="truncate font-mono text-meta text-muted-foreground" title={s.path}>{s.path}</code>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              {!s.linked && <Button size="xs" variant="outline" className="skill-view" onClick={() => view(s)}>{t("View")}</Button>}
              {!s.linked && <Button size="icon-xs" variant="ghost" className="skill-reveal" aria-label={t("Show {name} in Finder", { name: s.name })} title={t("Show in Finder")} onClick={() => reveal(s)}><FolderOpen /></Button>}
              {s.enabled !== null && <Switch className="skill-switch" aria-label={t("Use {name}", { name: s.name })} checked={s.enabled}
                onCheckedChange={(v) => call("set_skill_enabled", { name: s.name, enabled: v }, v ? t("{name} is on", { name: s.name }) : t("{name} is off", { name: s.name }))} />}
            </div>
          </li>
        ))}
      </ul>

      <h3 className="mt-4 text-title font-medium">{t("Plugins")}</h3>
      <p className="-mt-2 text-xs text-muted-foreground">{t("The claude CLI turns its plugins on and off here. Codex plugins are shown as Codex has them set.")}</p>
      {data && plugins.length === 0 && <p className="text-sm text-muted-foreground">{t("No plugins installed.")}</p>}
      <ul id="plugin-list" className="flex flex-col rounded-lg border empty:hidden" aria-label={t("Plugins")}>
        {plugins.map((p) => (
          <li key={p.cli + p.id + p.scope} data-id={p.id} className="plugin-row flex items-center gap-3 border-b px-4 py-3 last:border-0">
            <Puzzle className="size-4 shrink-0 text-muted-foreground" />
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-sm font-medium">{p.name}</span>
                <span className="font-mono text-meta text-muted-foreground">{p.id.split("@")[1]} · {p.version}</span>
                <Badge variant="outline">{p.cli === "codex" ? "Codex" : t(p.scope)}</Badge>
                {p.skills > 0 && <Badge variant="secondary">{tn(p.skills, "{n} skill", "{n} skills")}</Badge>}
              </div>
              {p.description && <p className="line-clamp-1 text-xs text-muted-foreground">{p.description}</p>}
            </div>
            {p.cli === "claude"
              ? <Switch className="plugin-switch" aria-label={t("Use plugin {name}", { name: p.name })} checked={!!p.enabled}
                  onCheckedChange={(v) => call("set_plugin_enabled", { id: p.id, enabled: v, scope: p.scope, project: p.project || null }, v ? t("{name} is on", { name: p.name }) : t("{name} is off", { name: p.name }))} />
              : <span className="text-xs text-muted-foreground">{p.enabled === false ? t("Off") : p.enabled ? t("On") : t("Default")}</span>}
          </li>
        ))}
      </ul>

      <Sheet open={!!viewing} onOpenChange={(o) => { if (!o) setViewing(null) }}>
        <SheetContent className="w-[640px] sm:max-w-[640px]" id="skill-sheet">
          <SheetHeader className="border-b">
            <SheetTitle>{viewing?.skill.name}</SheetTitle>
            <SheetDescription>{viewing?.skill.description}</SheetDescription>
          </SheetHeader>
          <div className="min-h-0 flex-1 overflow-y-auto px-4 pb-4 text-sm" id="skill-body">{viewing && <Markdown text={viewing.body} />}</div>
          <SheetFooter className="border-t">
            <code className="truncate font-mono text-meta text-muted-foreground" title={viewing?.skill.path}>{viewing?.skill.path}</code>
            {viewing && <Button variant="outline" size="sm" onClick={() => reveal(viewing.skill)}><FolderOpen />{t("Show in Finder")}</Button>}
          </SheetFooter>
        </SheetContent>
      </Sheet>

      <AddSkillSheet open={adding} onOpenChange={setAdding} repo={repo} onAdded={load} />
    </section>
  )
}

/** Front matter and body of a SKILL.md (a draft from a chat): name, description, the rest. */
export function parseSkill(text: string) {
  const t = text.replace(/\r\n/g, "\n").replace(/^\s*```[a-z]*\n/, "").replace(/\n```\s*$/, "")  // a fenced answer
  const m = /^\s*---\n([\s\S]*?)\n---\n?([\s\S]*)$/.exec(t)
  const field = (k: string) => (m ? new RegExp(`^${k}:\\s*(.*)$`, "m").exec(m[1])?.[1].trim().replace(/^(["'])(.*)\1$/, "$2") || "" : "")
  return { name: field("name"), description: field("description"), body: (m ? m[2] : t).trim() }
}

type SkillForm = { scope: string; name: string; description: string; body: string }
const EMPTY: SkillForm = { scope: "user", name: "", description: "", body: "" }

/** Add a skill (a folder with a SKILL.md), from scratch or from a draft to review (`initial`). */
export function AddSkillSheet({ open, onOpenChange, repo, initial, onAdded }: {
  open: boolean; onOpenChange: (o: boolean) => void; repo: string; initial?: Partial<SkillForm>; onAdded?: () => void
}) {
  const [form, setForm] = useState<SkillForm>(EMPTY), [err, setErr] = useState("")
  const [was, setWas] = useState(false)
  if (open !== was) { setWas(open); if (open) { setForm({ ...EMPTY, ...initial }); setErr("") } }  // each opening starts from `initial`
  const nameOk = NAME_RULE.test(form.name) && form.name.length <= 64
  async function create() {
    setErr("")
    try {
      await invoke("create_skill", { scope: form.scope, repo: repo || null, name: form.name, description: form.description, body: form.body })
      toast.success(t("Skill {name} added", { name: form.name })); onOpenChange(false); onAdded?.()
    } catch (e) { setErr(errorText(e)) }
  }
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent className="w-[500px] sm:max-w-[500px]" id="skill-add">
        <SheetHeader className="border-b">
          <SheetTitle>{t("Add skill")}</SheetTitle>
          <SheetDescription>{t("Creates a folder with a SKILL.md. The agent reads the description to decide when to use it.")}</SheetDescription>
        </SheetHeader>
        <div className="flex flex-col gap-4 overflow-y-auto px-4">
          <div className="flex flex-col gap-1.5">
            <span className="text-sm font-medium">{t("Where")}</span>
            <Chips value={form.scope} set={(v) => setForm({ ...form, scope: v })} label="Where"
              options={repo ? [["user", t("My skills (~/.claude/skills)")], ["project", t("This project (.claude/skills)")]] : [["user", t("My skills (~/.claude/skills)")]]} />
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="skill-name">{t("Name")}</Label>
            <Input id="skill-name" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} placeholder="release-notes" spellCheck={false} aria-invalid={!!form.name && !nameOk} />
            <span className="text-xs text-muted-foreground">{t("Lower-case letters, digits and hyphens.")}</span>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="skill-desc">{t("Description")}</Label>
            <Input id="skill-desc" value={form.description} maxLength={1024} onChange={(e) => setForm({ ...form, description: e.target.value })} placeholder={t("What it does and when to use it")} />
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="skill-body-input">{t("Instructions")}</Label>
            <Textarea id="skill-body-input" className="min-h-48 font-mono text-xs" value={form.body}
              onChange={(e) => setForm({ ...form, body: e.target.value })} placeholder={t("# Steps\n1. …")} />
          </div>
          {err && <p id="skill-err" className="text-sm text-destructive">{err}</p>}
        </div>
        <SheetFooter className="border-t">
          <Button id="skill-save" disabled={!nameOk || !form.description.trim()} onClick={create}>{t("Add skill")}</Button>
          <Button variant="outline" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
        </SheetFooter>
      </SheetContent>
    </Sheet>
  )
}
