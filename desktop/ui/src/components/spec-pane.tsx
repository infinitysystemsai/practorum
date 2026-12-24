import { useEffect, useRef, useState } from "react"
import { Check, Pencil, Save } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Textarea } from "@/components/ui/textarea"
import { FindBar, usePaneFind } from "@/components/find-bar"
import { Sheet, SheetContent, SheetDescription, SheetFooter, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { DocReview, type Note } from "@/components/doc-review"
import { Markdown } from "@/components/markdown"
import { AccessItem, accessLevel, accessLevels, useAccessPick } from "@/components/access"
import { t, tn } from "@/lib/i18n"
import { specDir } from "@/lib/settings"
import { invoke } from "@/lib/tauri"
import { toastError } from "@/lib/errors"

export type { Note } from "@/components/doc-review"
const WHERE = [["here", "In this chat"], ["new", "In a new chat"]]

/** The text of a spec turned into a file name: <spec folder>/<first words>.md */
function fileFor(spec: string) {
  const head = (spec.split("\n").find((l) => l.trim()) || "spec").replace(/[^a-zA-Z0-9]+/g, "-").replace(/^-|-$/g, "").toLowerCase()
  return `${specDir()}/${head.slice(0, 40).replace(/-$/, "") || "spec"}.md`
}

/** The spec cut at its headings: one piece per heading (and the text before the first). */
export function sections(text: string): string[] {
  return text.split(/\n(?=#{1,6} )/).map((x) => x.trim()).filter(Boolean)
}

const FORMATS: [string, string, (s: string) => string][] = [
  ["bold", "Bold", (s) => `**${s}**`],
  ["list", "List", (s) => s.split("\n").map((l) => (l.startsWith("- ") ? l : "- " + l)).join("\n")],
  ["heading", "Heading", (s) => s.split("\n").map((l) => "## " + l.replace(/^#+ /, "")).join("\n")],
  ["code", "Code", (s) => (s.includes("\n") ? "```\n" + s + "\n```" : "`" + s + "`")],
]

/** The spec's Markdown to edit, with a format bar over it while text is selected. */
function SpecEditor({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const box = useRef<HTMLTextAreaElement>(null), [sel, setSel] = useState<[number, number] | null>(null)
  const track = () => { const b = box.current; setSel(b && b.selectionStart !== b.selectionEnd ? [b.selectionStart, b.selectionEnd] : null) }
  // the native event: React's onSelect misses a selection set from the keyboard menu or by script
  useEffect(() => { const b = box.current; b?.addEventListener("select", track); return () => b?.removeEventListener("select", track) }, [])  // eslint-disable-line react-hooks/exhaustive-deps
  const apply = (f: (s: string) => string) => {
    if (!sel) return
    const [a, b] = sel, out = f(value.slice(a, b)), next = value.slice(0, a) + out + value.slice(b)
    onChange(next)
    requestAnimationFrame(() => { box.current?.focus(); box.current?.setSelectionRange(a, a + out.length); track() })
  }
  return (
    <div className="relative">
      {sel && (
        <div role="toolbar" aria-label={t("Format")} className="format-bar absolute -top-9 right-0 z-10 flex gap-0.5 rounded-md border bg-popover p-0.5 shadow-md">
          {FORMATS.map(([k, label, f]) => (
            <Button key={k} data-format={k} size="xs" variant="ghost" onMouseDown={(e) => e.preventDefault()} onClick={() => apply(f)}>{t(label)}</Button>))}
        </div>
      )}
      <Textarea id="spec-edit" ref={box} value={value} aria-label={t("The plan, in Markdown")} className="min-h-80 font-mono text-xs"
        onChange={(e) => { onChange(e.target.value); track() }} onKeyUp={track} onMouseUp={track} />
    </div>
  )
}

/** The share of the context window (in %) building the spec in a new chat frees, or null when it is unknown or small.
 *  An estimate: about 4 characters a token, and a new chat starts from the spec alone. */
export function contextFreed(msgs: { event: string; context_tokens?: unknown; context_window?: unknown }[], spec: string): number | null {
  const u = [...msgs].reverse().find((m) => m.event === "usage" && typeof m.context_tokens === "number")
  const used = Number(u?.context_tokens || 0), win = Number(u?.context_window || 0)
  if (!u || !win) return null
  const pct = Math.round((100 * (used - spec.length / 4)) / win)
  return pct >= 5 ? pct : null
}

/** The spec the agent proposed, rendered: select text to comment on it, send the comments back, approve it with an
 *  autonomy level into this chat or a new one, or save it as a file in the chat's folder. */
export function SpecPane({ open, onOpenChange, spec, cwd, doc, onComments, onApprove, freed, live, engine }: {
  open: boolean; onOpenChange: (o: boolean) => void; spec: string; cwd: string; freed?: number | null
  live?: boolean   // the spec turn still runs: `spec` is its live text, shown by section, nothing to act on yet
  engine: string   // whose access levels the list shows
  doc: string   // where its comment threads are kept: chat:<id>
  onComments: (notes: Note[]) => Promise<boolean>; onApprove: (where: "here" | "new", autonomy: string, edited?: string) => void
}) {
  const [own, setLevel] = useState("medium"), level = accessLevel(own, engine), [where, setWhere] = useState("here")
  const [pickLevel, fullDialog] = useAccessPick("plan-full-access")
  const levels = accessLevels(engine).filter(([v]) => v !== "off")
  const [path, setPath] = useState(""), [saving, setSaving] = useState(false)
  const body = useRef<HTMLDivElement>(null)
  const find = usePaneFind()
  // the user's own edit of the spec: what is shown, saved and approved from then on (null: the agent's text)
  const [edit, setEdit] = useState<string | null>(null), [editing, setEditing] = useState(false)
  useEffect(() => { setEdit(null); setEditing(false) }, [doc, live])
  const text = edit ?? spec
  const whereLabel = (v: string, l: string) => v === "new" && freed != null ? t("In a new chat · frees ~{pct}% of the context", { pct: freed }) : t(l)

  async function save() {
    const p = (path || fileFor(text)).trim()
    setSaving(true)
    try { await invoke("write_file", { root: cwd, path: p, text: text.endsWith("\n") ? text : text + "\n", create: true }); toast.success(t("Saved {path}", { path: p })) }
    catch (e) { toastError(e, t("Could not save it")) }
    setSaving(false)
  }

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent id="spec-pane" className="w-[780px] sm:max-w-[780px]" {...find.keys}>
        <SheetHeader className="border-b">
          <SheetTitle>{t("Review the plan")}</SheetTitle>
          <SheetDescription>{t("Select text to comment on it. Approve to build it, or send your comments for a new version.")}</SheetDescription>
        </SheetHeader>
        {find.open && <FindBar root={body} onClose={find.close} label={t("Find in the plan")} className="mx-4" />}
        <div ref={body} className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-4 py-1">
          {live ? (
            <div className="spec-live flex flex-col gap-3 text-sm leading-relaxed" aria-live="polite" aria-busy>
              {sections(spec).map((x, i) => <section key={i} className="spec-section"><Markdown text={x} /></section>)}
              <p className="text-xs text-muted-foreground">{t("Writing…")}</p>
            </div>
          ) : (
            <>
              <Button id="spec-edit-toggle" size="xs" variant="ghost" className="self-end" aria-pressed={editing} onClick={() => setEditing(!editing)}>
                {editing ? <Check /> : <Pencil />}{editing ? t("Done editing") : t("Edit the plan")}</Button>
              {editing ? <SpecEditor value={text} onChange={setEdit} />
                : <DocReview doc={doc} text={text} idp="spec" bodyId="spec-body" cardClass="spec-note" onSend={onComments}
                    sendLabel={(n) => tn(n, "Send {n} comment for a new version", "Send {n} comments for a new version")} />}
            </>
          )}
          {cwd && !live && (
            <div className="flex items-center gap-2 border-t pt-4">
              <Input id="spec-path" value={path} placeholder={fileFor(text)} spellCheck={false} aria-label={t("File for the plan, inside the chat's folder")}
                className="h-8 font-mono text-xs md:text-xs" onChange={(e) => setPath(e.target.value)} />
              <Button id="spec-save" size="sm" variant="outline" disabled={saving} onClick={save}><Save />{t("Save as file")}</Button>
            </div>
          )}
        </div>
        {!live && <SheetFooter className="flex-row flex-wrap items-center gap-2 border-t">
          <Select items={levels.map(([value, name]) => ({ value, label: t(name) }))} value={level} onValueChange={(v) => pickLevel(String(v), engine, setLevel)}>
            <SelectTrigger id="spec-level" size="sm" aria-label={t("What the agent may do while it builds")}><SelectValue /></SelectTrigger>
            <SelectContent>{levels.map(([v]) => <AccessItem key={v} level={v} engine={engine} />)}</SelectContent>
          </Select>
          <Select items={WHERE.map(([value, label]) => ({ value, label: whereLabel(value, label) }))} value={where} onValueChange={(v) => setWhere(String(v))}>
            <SelectTrigger id="spec-where" size="sm" aria-label={t("Where to build it")}><SelectValue /></SelectTrigger>
            <SelectContent>{WHERE.map(([v, l]) => <SelectItem key={v} value={v}>{whereLabel(v, l)}</SelectItem>)}</SelectContent>
          </Select>
          <Button id="spec-pane-approve" size="sm" className="ml-auto" onClick={() => onApprove(where as "here" | "new", level, edit ?? undefined)}>{t("Approve & build")}</Button>
        </SheetFooter>}
        {fullDialog}
      </SheetContent>
    </Sheet>
  )
}
