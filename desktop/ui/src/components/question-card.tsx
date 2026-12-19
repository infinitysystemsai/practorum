import { useEffect, useRef, useState } from "react"
import { ArrowUp, Check, CircleHelp, ShieldQuestion, X } from "lucide-react"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Textarea } from "@/components/ui/textarea"
import { Markdown } from "@/components/markdown"
import { notify, type Target } from "@/lib/tauri"
import { toolName } from "@/lib/format"
import { cn } from "@/lib/utils"
import { t } from "@/lib/i18n"

/** A question an agent asked (practorum/ask_mcp.py): a `question` record, answered by an `answer` record of the same id. */
export type Question = { event: "question"; id: string; text?: string; options?: string[]; kind?: string; tool?: string; input?: unknown; feature?: string
  risk?: string; pattern?: string; subject?: string; bind?: string; hidden?: boolean   // hidden: a computer-use call, whose input the chat does not keep
  context?: string; recommended?: string; wait?: boolean }   // context: Markdown for the answer; wait false: the agent goes on meanwhile  // a permission: a rough label of what the call can do, the rule offered and the exact one;
  // bind: for an MCP tool, the hash of its server config a saved rule holds for (practorum/ask_mcp.py server_hash); "unknown": no rule can be saved

/** Questions with no answer record yet, oldest first. */
export function openQuestions(records: { event?: string; id?: unknown }[]): Question[] {
  const answered = new Set(records.filter((r) => r.event === "answer").map((r) => String(r.id)))
  return records.filter((r): r is Question => r.event === "question" && typeof r.id === "string" && !answered.has(r.id) && (r as Question).wait !== false)
}

/** Questions the agent stopped waiting for (their answer record timed out), or never waited on, that came after your last
 *  message: answering one sends the answer as a message. Not offered once you have written anything since. */
export function lateQuestions(records: { event?: string; id?: unknown; timeout?: boolean; kind?: string }[]): Question[] {
  let from = 0
  records.forEach((r, i) => { if (r.event === "user") from = i + 1 })
  const timedOut = new Set(records.filter((r) => r.event === "answer" && r.timeout).map((r) => String(r.id)))
  const answered = new Set(records.filter((r) => r.event === "answer").map((r) => String(r.id)))
  return records.slice(from).filter((r): r is Question => r.event === "question" && typeof r.id === "string" && r.kind !== "permission"
    && (timedOut.has(r.id) || ((r as Question).wait === false && !answered.has(r.id))))
}

/** Each question with its answer (when there is one) and how many agent messages came after it was asked. */
export function questionThreads(records: { event?: string; id?: unknown; text?: unknown }[]) {
  const out: { q: Question; answer?: string; since: number }[] = []
  records.forEach((r, i) => {
    if (r.event !== "question" || typeof r.id !== "string") return
    const a = records.find((x) => x.event === "answer" && x.id === r.id)
    out.push({ q: r as Question, answer: a ? String(a.text ?? "") : undefined, since: records.slice(i + 1).filter((x) => x.event === "agent_message").length })
  })
  return out
}

const notified = new Set<string>()
/** One macOS notification per new question, however many views show it. */
export function notifyQuestions(qs: Question[], target: Target) {
  for (const q of qs) {
    if (notified.has(q.id)) continue
    notified.add(q.id)
    notify("question", q.kind === "permission" ? t("The agent asks for permission") : t("The agent has a question"),
      q.kind === "permission" ? (q.tool ? t("Allow {tool}?", { tool: toolName(q.tool) }) : t("Allow a tool?")) : q.text || "", target)
  }
}

/** Every field of the input: what the user allows must be all of what runs. */
function inputText(input: unknown) {
  const o = (input && typeof input === "object" ? input : {}) as Record<string, unknown>
  const keys = Object.keys(o)
  if (keys.length === 1 && typeof o[keys[0]] === "string") return o[keys[0]] as string
  return JSON.stringify(input ?? {}, null, 2)
}

// the labels practorum/ask_mcp.py gives; anything that can lose or send data stands out
const RISK: Record<string, string> = { "read-only": "border-border text-muted-foreground", "writes files": "border-warning/40 text-warning",
  network: "border-info/40 text-info", deletes: "border-destructive/40 text-destructive", "runs shell": "border-warning/40 text-warning" }

/** An unanswered question: options as buttons and a free answer. A permission question is allowed once, for the
 *  chat or always (a saved rule, `onRule`, where the caller can save one), or denied. The rule's pattern shows beside
 *  both rule buttons and can be edited; it starts as the exact call unless the call only reads. */
export function QuestionCard({ q, onAnswer, onRule, pos, late, summary, guard }: { q: Question; onAnswer: (text: string) => Promise<void>
  onRule?: (scope: "chat" | "always", pattern: string) => Promise<void>; pos?: [number, number]
  summary?: string   // one line: what happened since it was asked
  late?: boolean     // late: the agent stopped waiting; the answer goes as a new message
  guard?: number }) {   // how many were answered: when it grows (or this card takes the place of one just answered) its buttons
                        // wait a moment, so the second click of a double click is not this card's answer
  const [text, setText] = useState(""), [busy, setBusy] = useState(false), [editing, setEditing] = useState(false)
  const [armed, setArmed] = useState(!guard), seen = useRef(guard)
  if (seen.current !== guard) { seen.current = guard; if (guard) setArmed(false) }
  useEffect(() => { if (armed) return; const t = setTimeout(() => setArmed(true), 500); return () => clearTimeout(t) }, [armed])
  const off = busy || !armed
  const [pattern, setPattern] = useState((q.risk === "read-only" ? q.pattern : q.subject ?? q.pattern) ?? "")
  const send = async (answer: string, rule?: ["chat" | "always", string]) => {
    if (!answer.trim() || off) return
    setBusy(true)
    try { if (rule) await onRule?.(...rule); await onAnswer(answer.trim()) } catch { /* not saved, so not answered: the caller said why */ } finally { setBusy(false) }
  }
  const permission = q.kind === "permission"
  // an MCP tool's rule holds only for the server setup it was saved for (bind); without one it would never match
  const mcp = q.tool?.startsWith("mcp__"), ruleable = mcp ? /^[0-9a-f]{64}$/.test(q.bind || "") : q.bind !== "unknown"
  const Icon = permission ? ShieldQuestion : CircleHelp
  const heading = permission ? (q.tool ? t("The agent asks to use {tool}", { tool: toolName(q.tool) }) : t("The agent asks to use a tool")) : t("The agent has a question")
  // a new question is announced (after it is drawn: a live region speaks changes) and takes the focus unless you are
  // typing or working elsewhere, so its 1–9 keys work at once; the card itself, never a button Return would press
  // focus taken on its own: keys pressed in the next moment were meant for the box, so 1–9 wait (no answer by accident)
  const card = useRef<HTMLDivElement>(null), [said, setSaid] = useState(""), tookFocus = useRef(0)
  useEffect(() => {
    const id = setTimeout(() => {
      setSaid(heading)
      const el = document.activeElement as HTMLTextAreaElement | null
      // an empty message box: only this chat's own (another tile's box is someone typing elsewhere)
      const own = el?.closest(".chat-tile") === card.current?.closest(".chat-tile")
      if (!el || el === document.body || (el.matches("textarea.composer-input") && !el.value.trim() && own)) { tookFocus.current = performance.now(); card.current?.focus({ preventScroll: true }) }
    }, 50)
    return () => clearTimeout(id)
  }, [q.id])   // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div ref={card} tabIndex={-1} role="group" aria-labelledby={"q-head-" + q.id} className="question-card rounded-lg border border-info/30 bg-info/5 p-4 outline-none focus-visible:ring-3 focus-visible:ring-ring/50" data-id={q.id}
      onKeyDown={(e) => {   // 1–9 press the nth answer, unless typing in a field or with a modifier
        const el = e.target as HTMLElement
        if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey || el.closest("input,textarea") || !/^[1-9]$/.test(e.key) || e.repeat) return
        if (el === card.current && performance.now() - tookFocus.current < 500) { e.preventDefault(); return }   // a button you focused answers at once
        const b = e.currentTarget.querySelectorAll<HTMLButtonElement>("[aria-keyshortcuts]")[Number(e.key) - 1]
        if (b && !b.disabled) { e.preventDefault(); b.click() }
      }}>
      <div className="flex gap-3">
        <Icon className="mt-0.5 size-4 shrink-0 text-info" />
        <div className="flex min-w-0 flex-1 flex-col gap-3">
          <div>
            <span role="status" className="sr-only">{said}</span>
            <p className="text-sm font-medium">
              <span id={"q-head-" + q.id}>{heading}</span>
              {q.feature && <span className="font-normal text-muted-foreground"> · {q.feature}</span>}
              {summary && <span className="question-summary mt-1 block text-xs font-normal text-muted-foreground">{summary}</span>}
              {late && <span className="q-late mt-1 block text-xs font-normal text-muted-foreground">{q.wait === false ? t("The agent goes on meanwhile. Your answer is sent as a message.") : t("The agent stopped waiting for an answer. Yours is sent as a new message.")}</span>}
              {pos && pos[1] > 1 && <span className="q-pos ml-2 font-normal text-muted-foreground tabular-nums">{t("{n} of {total}", { n: pos[0], total: pos[1] })}</span>}
              {permission && q.risk && <Badge variant="outline" className={cn("q-risk ml-2 align-middle", RISK[q.risk])}>{t(q.risk)}</Badge>}
            </p>
            {permission && q.hidden
              ? <p className="q-text mt-1 text-sm">{t("Practorum shows what it does when it asks you itself.")}</p>
              : permission
              ? <pre className="q-text mt-2 max-h-40 overflow-auto rounded-md border bg-background/60 p-2 font-mono text-xs whitespace-pre-wrap">{inputText(q.input)}</pre>
              : <p className="q-text mt-1 text-sm whitespace-pre-wrap">{q.text}</p>}
            {!permission && q.context && <div className="q-context mt-2 rounded-md border bg-background/60 px-3 py-2 text-sm"><Markdown text={q.context} /></div>}
          </div>
          {permission ? (
            <>
              <div className="flex flex-wrap gap-2">
                <Button className="q-allow" aria-keyshortcuts="1" size="sm" disabled={off} onClick={() => send("allow")}><Check />{onRule ? t("Allow once") : t("Allow")}</Button>
                <Button className="q-deny" aria-keyshortcuts="2" size="sm" variant="outline" disabled={off} onClick={() => send("deny")}><X />{t("Deny")}</Button>
                {onRule && ruleable && <>
                  <Button className="q-allow-chat" aria-keyshortcuts="3" size="sm" variant="outline" disabled={off} onClick={() => send("allow", ["chat", pattern])}>{t("Allow for this chat")}</Button>
                  <Button className="q-always" aria-keyshortcuts="4" aria-expanded={editing} size="sm" variant="outline" disabled={off} onClick={() => setEditing(!editing)}>{t("Always allow…")}</Button>
                </>}
              </div>
              {onRule && !ruleable && <p className="q-no-rule text-xs text-muted-foreground">{mcp ? t("A rule for this tool cannot be saved: its server's setup could not be found, or more than one setup has its name.")
                : t("No rule can be saved for this call, so you are asked each time.")}</p>}
              {onRule && ruleable && editing && (   // the rule to save for good: what it covers, editable, before it is saved
                <div className="flex flex-wrap items-center gap-2">
                  <span className="shrink-0 text-xs text-muted-foreground">{t("Rule: {tool}", { tool: q.tool || "" })}</span>
                  <Input autoFocus className="q-pattern h-8 min-w-48 flex-1 bg-background/60 font-mono text-xs md:text-xs" value={pattern} spellCheck={false}
                    aria-label={t("Rule pattern to save (* matches any text)")} onChange={(e) => setPattern(e.target.value)}
                    onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); send("allow", ["always", pattern]) } }} />
                  <Button className="q-always-save" size="sm" disabled={off} onClick={() => send("allow", ["always", pattern])}>{t("Save rule and allow")}</Button>
                </div>
              )}
            </>
          ) : (
            <>
              {(q.options || []).length > 0 && (
                <div className="flex flex-wrap gap-2">
                  {(q.options || []).map((o, i) => <Button key={o} className="q-option" aria-keyshortcuts={i < 9 ? String(i + 1) : undefined} size="sm" variant="outline" disabled={off} onClick={() => send(o)}>{o}{o === q.recommended && <span className="q-rec ml-1 text-xs text-muted-foreground">{t("(recommended)")}</span>}</Button>)}
                </div>
              )}
              <div className="flex items-end gap-2">
                <Textarea className="q-answer min-h-9 bg-background/60" rows={1} value={text} placeholder={t("Your answer…")} aria-label={t("Your answer")}
                  onChange={(e) => setText(e.target.value)}
                  onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); send(text) } }} />
                <Button className="q-send" size="icon-sm" aria-label={t("Send answer")} disabled={!text.trim() || off} onClick={() => send(text)}><ArrowUp /></Button>
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  )
}
