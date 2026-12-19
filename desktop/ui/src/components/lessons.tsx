import { useEffect, useRef, useState } from "react"
import { ArrowLeft, Check, ChevronDown, ChevronUp, Circle, CircleHelp, MousePointerClick, RotateCcw, X } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Progress } from "@/components/ui/progress"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { Markdown } from "@/components/markdown"
import { setLessonPreset, type Act } from "@/lib/academy"
import { t } from "@/lib/i18n"
import { loadSettings } from "@/lib/settings"
import { cn } from "@/lib/utils"
import TRACK_LIST from "@/lessons/tracks.json"

// The academy: tracks (src/lessons/tracks.json, with their quizzes) of lessons (src/lessons/<track>/*.md, in file
// name order; the first heading is the title). A lesson's front matter may give steps to do in the app, in order:
// `task:` (what to do) and `event:` (the act from lib/academy.ts that completes it), then `task2:`/`event2:` and so on;
// `anchor:` names the element a step's coachmark points at, `spotlight: true` dims the rest of the window. A fenced
// ```example block in the text is a worked example: lines ending in [n] get pin n, and the notes after its --- line
// ("n: why") say what each pin shows. `tip:` with `tip_after: <seconds>` hints at a step not done by then;
// `advance: auto` goes on to the next lesson when the last step is done; `preset: autonomy=low` starts the next chat
// opened while the lesson shows at that autonomy.
const FILES = import.meta.glob<string>("../lessons/*/*.md", { eager: true, query: "?raw", import: "default" })
// anchor: the id of the element a coachmark points at; spotlight: dim everything else while the step waits
// tip: a hint shown when the step is still not done after tipAfter seconds
type Step = { task: string; event: Act; anchor?: string; spotlight?: boolean; tip?: string; tipAfter?: number }
// advance: on to the next lesson when its last step is done; preset: how a chat started from it begins
type Lesson = { id: string; title: string; body: string; steps: Step[]; advance: boolean; preset: Record<string, string> | null }
type Question = { q: string; options: string[]; answer: number; why: string }
type Track = { id: string; title: string; blurb: string; quiz: Question[]; lessons: Lesson[] }

function parse(path: string, raw: string): Lesson {
  const fm = /^---\n([\s\S]*?)\n---\n+/.exec(raw), meta: Record<string, string> = {}
  for (const line of fm ? fm[1].split("\n") : []) { const m = /^(\w+):\s*(.+)$/.exec(line); if (m) meta[m[1]] = m[2].trim() }
  const text = fm ? raw.slice(fm[0].length) : raw
  const steps: Step[] = []
  for (let n = 1; meta["task" + (n > 1 ? n : "")]; n++) {
    const k = n > 1 ? String(n) : ""
    if (meta["event" + k]) steps.push({ task: meta["task" + k], event: meta["event" + k] as Act, anchor: meta["anchor" + k], spotlight: meta["spotlight" + k] === "true",
      tip: meta["tip" + k], tipAfter: Number(meta["tip_after" + k]) || undefined })
  }
  return { id: path.replace(/^.*\/lessons\/(.+)\.md$/, "$1"), title: /^#\s+(.+)$/m.exec(text)?.[1] || path,
           body: text.replace(/^#\s+.+\n+/, ""), steps, advance: meta.advance === "auto",
           preset: meta.preset ? Object.fromEntries(meta.preset.split(",").map((kv) => kv.split("=").map((x) => x.trim()))) : null }
}
const TRACKS: Track[] = TRACK_LIST.map((tr) => ({ ...tr, lessons: Object.entries(FILES)
  .filter(([p]) => p.includes(`/${tr.id}/`)).sort(([a], [b]) => a.localeCompare(b)).map(([p, raw]) => parse(p, raw)) }))
// what the user works on (Settings `role`, from the setup card) puts the tracks that matter most to it first
const ROLE_FIRST: Record<string, string> = { data: "automations-and-connectors", infra: "automations-and-connectors" }
const rank = (id: string, role: string) => (id === "getting-started" ? 0 : id === ROLE_FIRST[role] ? 1 : 2)
const ordered = (role = "") => [...TRACKS].sort((a, b) => rank(a.id, role) - rank(b.id, role))

// Progress in localStorage: lessons done ("<track>/<lesson>"), steps done ("<track>/<lesson>#<n>") and quiz questions
// answered right ("<track>/q<n>").
type Progress = { done: string[]; right: string[]; steps: string[] }
const KEY = "practorum.academy"
const list = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [])
export function loadProgress(): Progress {
  try { const p = JSON.parse(localStorage.getItem(KEY) || "{}"); return { done: list(p?.done), right: list(p?.right), steps: list(p?.steps) } }
  catch { return { done: [], right: [], steps: [] } }
}
const qid = (tr: Track, i: number) => `${tr.id}/q${i + 1}`
/** Steps done (lessons and quiz questions) of some tracks, all by default. */
export function progressOf(p: Progress, tracks = TRACKS) {
  let n = 0, total = 0
  for (const tr of tracks) {
    total += tr.lessons.length + tr.quiz.length
    n += tr.lessons.filter((l) => p.done.includes(l.id)).length + tr.quiz.filter((_, i) => p.right.includes(qid(tr, i))).length
  }
  return { n, total, pct: total ? Math.round((n / total) * 100) : 0 }
}

/** A small progress ring (decorative: say the number in text next to it). */
export function Ring({ pct, size = 16 }: { pct: number; size?: number }) {
  const r = (size - 3) / 2, c = 2 * Math.PI * r
  return (
    <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} aria-hidden className="shrink-0 -rotate-90">
      <circle cx={size / 2} cy={size / 2} r={r} fill="none" strokeWidth={2.5} className="stroke-muted-foreground/25" />
      <circle cx={size / 2} cy={size / 2} r={r} fill="none" strokeWidth={2.5} strokeLinecap="round" className="stroke-brand"
        strokeDasharray={c} strokeDashoffset={c * (1 - pct / 100)} />
    </svg>
  )
}

type View = { track?: string; lesson?: number; quiz?: boolean }

/** Help → Lessons: a card that stays open beside the app (no modal), so a step can be done while it shows. */
export function Lessons({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [prog, setProg] = useState(loadProgress), [view, setView] = useState<View>({})
  const [picked, setPicked] = useState<Record<string, number>>({}), [small, setSmall] = useState(false)
  const [resetting, setResetting] = useState<Track | null>(null), [said, setSaid] = useState("")
  const head = useRef<HTMLHeadingElement>(null), back = useRef<Element | null>(null)
  const tr = TRACKS.find((x) => x.id === view.track), lesson = tr && view.lesson != null ? tr.lessons[view.lesson] : undefined
  const isDone = (l: Lesson) => prog.done.includes(l.id)
  const markDone = (l: Lesson) => setProg((p) => (p.done.includes(l.id) ? p : { ...p, done: [...p.done, l.id] }))
  // the step on screen: the first one not done; the lesson is done with its last
  const stepAt = (l: Lesson, p = prog) => (p.done.includes(l.id) ? l.steps.length : l.steps.findIndex((_, i) => !p.steps.includes(`${l.id}#${i + 1}`)))
  const markStep = (l: Lesson) => setProg((p) => {
    const i = stepAt(l, p)
    if (i < 0 || i >= l.steps.length) return p
    const steps = [...p.steps, `${l.id}#${i + 1}`]
    return i === l.steps.length - 1 ? { ...p, steps, done: p.done.includes(l.id) ? p.done : [...p.done, l.id] } : { ...p, steps }
  })

  useEffect(() => { try { localStorage.setItem(KEY, JSON.stringify(prog)) } catch { /* private window */ } }, [prog])
  useEffect(() => { if (open) back.current = document.activeElement }, [open])
  // each screen starts at its heading, so a screen reader reads where it is
  useEffect(() => { if (open && !small) { const id = setTimeout(() => head.current?.focus(), 0); return () => clearTimeout(id) } },
    [open, small, view.track, view.lesson, view.quiz])
  // the step on screen completes when the app reports its act
  const step = lesson ? stepAt(lesson) : -1, current = lesson?.steps[step]
  useEffect(() => {
    if (!open || !lesson || !current) return
    const h = (e: Event) => {
      if ((e as CustomEvent<Act>).detail !== current.event) return
      markStep(lesson); setSaid(t("Step done: {task}", { task: current.task }))
      if (lesson.advance && step === lesson.steps.length - 1 && tr) {   // a beat to see the tick, then on
        const next: View = view.lesson! < tr.lessons.length - 1 ? { track: tr.id, lesson: view.lesson! + 1 } : { track: tr.id, quiz: true }
        setTimeout(() => setView((v) => (v.track === next.track && v.lesson === view.lesson ? next : v)), 700)
      }
    }
    addEventListener("practorum:did", h); return () => removeEventListener("practorum:did", h)
  }, [open, lesson, current])   // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { setLessonPreset(open && lesson?.preset ? lesson.preset : null) }, [open, lesson])

  function close() {
    onOpenChange(false); setSaid("")
    const b = back.current as HTMLElement | null
    ;(b?.isConnected && b !== document.body ? b : document.getElementById("help-menu"))?.focus()
  }
  function go(v: View) { setView(v); setSaid("") }
  function pick(tk: Track, i: number, o: number) {
    setPicked((p) => ({ ...p, [qid(tk, i)]: o }))
    if (o === tk.quiz[i].answer) setProg((p) => (p.right.includes(qid(tk, i)) ? p : { ...p, right: [...p.right, qid(tk, i)] }))
  }
  function reset(tk: Track) {
    const mine = (id: string) => id.startsWith(tk.id + "/")
    setProg((p) => ({ done: p.done.filter((d) => !mine(d)), right: p.right.filter((d) => !mine(d)), steps: p.steps.filter((d) => !mine(d)) }))
    setPicked((p) => Object.fromEntries(Object.entries(p).filter(([k]) => !mine(k))))
    setResetting(null); setSaid(t("{track} reset", { track: tk.title }))
  }
  if (!open) return null

  const all = progressOf(prog), title = lesson ? lesson.title : view.quiz && tr ? t("{track}: quiz", { track: tr.title }) : tr ? tr.title : t("Lessons")
  const crumb = lesson && tr ? t("Lesson {n} of {total}", { n: view.lesson! + 1, total: tr.lessons.length }) : view.quiz ? t("Quiz") : tr ? t("Course") : t("Learn by doing")
  return (
    <>
      <aside id="academy" aria-labelledby="academy-title" data-small={small || undefined}
        onKeyDown={(e) => { if (e.key === "Escape" && !e.defaultPrevented) { e.stopPropagation(); close() } }}
        className={cn("fixed right-3 top-14 z-40 flex w-[380px] flex-col rounded-xl border bg-popover text-sm text-popover-foreground shadow-xl",
          small ? "max-h-40" : "max-h-[calc(100vh-5rem)]")}>
        <header className="flex items-center gap-1 border-b px-3 py-2">
          {(tr || view.quiz) && (
            <Button variant="ghost" size="icon-sm" id="academy-back" aria-label={lesson || view.quiz ? t("Back to {track}", { track: tr!.title }) : t("All tracks")}
              onClick={() => go(lesson || view.quiz ? { track: tr!.id } : {})}><ArrowLeft /></Button>)}
          <div className="min-w-0 flex-1">
            <p className="text-xs text-muted-foreground">{crumb}</p>
            <h2 id="academy-title" ref={head} tabIndex={-1} className="truncate font-semibold outline-none">{title}</h2>
          </div>
          <Button variant="ghost" size="icon-sm" id="academy-small" aria-expanded={!small} aria-label={small ? t("Show the lesson") : t("Make the card small")}
            onClick={() => setSmall(!small)}>{small ? <ChevronDown /> : <ChevronUp />}</Button>
          <Button variant="ghost" size="icon-sm" id="academy-close" aria-label={t("Close lessons")} onClick={close}><X /></Button>
        </header>
        <p role="status" aria-live="polite" className="sr-only">{said}</p>

        {small ? (lesson && lesson.steps.length > 0 && <StepCard lesson={lesson} at={step} onDone={() => markStep(lesson)} />)
        : !tr ? (
          <div className="flex min-h-0 flex-col gap-3 overflow-y-auto p-3">
            <div className="flex items-center gap-2">
              <Ring pct={all.pct} size={28} />
              <p id="academy-overall">{t("{n} of {total} steps done", { n: all.n, total: all.total })}</p>
            </div>
            <ul className="flex flex-col gap-2" aria-label={t("Tracks")}>
              {ordered(loadSettings().role).map((x) => { const p = progressOf(prog, [x]); return (
                <li key={x.id}>
                  <button data-track={x.id} onClick={() => go({ track: x.id })}
                    className="track flex w-full items-center gap-3 rounded-lg border p-3 text-left hover:bg-muted">
                    <Ring pct={p.pct} size={24} />
                    <span className="min-w-0 flex-1">
                      <span className="block font-medium">{x.title}</span>
                      <span className="block text-xs text-muted-foreground">{x.blurb}</span>
                    </span>
                    <span className="text-xs text-muted-foreground">{t("{n} of {total}", { n: p.n, total: p.total })}</span>
                  </button>
                </li>) })}
            </ul>
          </div>
        ) : lesson ? (
          <>
            <article id="lesson-body" className="min-h-0 flex-1 overflow-y-auto px-3 py-2">
              <LessonBody text={lesson.body} />
            </article>
            <div className="border-t p-3">
              {lesson.steps.length ? <StepCard lesson={lesson} at={step} onDone={() => markStep(lesson)} />
                : !isDone(lesson) && <Button id="lesson-done" size="sm" variant="outline" onClick={() => markDone(lesson)}><Check />{t("Mark done")}</Button>}
              <div className="mt-2 flex justify-between gap-2">
                <Button size="sm" variant="ghost" disabled={view.lesson === 0} onClick={() => go({ track: tr.id, lesson: view.lesson! - 1 })}>{t("Previous")}</Button>
                <Button id="lesson-next" size="sm" variant={isDone(lesson) ? "default" : "ghost"}
                  onClick={() => go(view.lesson! < tr.lessons.length - 1 ? { track: tr.id, lesson: view.lesson! + 1 } : { track: tr.id, quiz: true })}>
                  {view.lesson! < tr.lessons.length - 1 ? t("Next lesson") : t("Take the quiz")}</Button>
              </div>
            </div>
          </>
        ) : view.quiz ? (
          <div id="academy-quiz" className="flex min-h-0 flex-col gap-4 overflow-y-auto p-3">
            {tr.quiz.map((q, i) => { const id = qid(tr, i), got = picked[id], right = prog.right.includes(id); return (
              <fieldset key={id} data-q={id} className="quiz-q flex flex-col gap-1.5">
                <legend className="mb-1 font-medium">{i + 1}. {q.q}</legend>
                {q.options.map((o, k) => (
                  <label key={k} className={cn("flex items-center gap-2 rounded-md border px-2 py-1.5 hover:bg-muted", got === k && (k === q.answer ? "border-brand" : "border-destructive/60"))}>
                    <input type="radio" name={id} value={k} checked={got === k} onChange={() => pick(tr, i, k)} className="accent-brand" />{o}
                  </label>))}
                <p role="status" className={cn("quiz-feedback text-xs", got == null ? "sr-only" : got === q.answer ? "text-foreground" : "text-destructive")}>
                  {got == null ? (right ? t("Answered right before.") : "") : got === q.answer ? t("Right. {why}", { why: q.why }) : t("Not quite. Try another answer.")}
                </p>
              </fieldset>) })}
            <p id="quiz-score" className="text-muted-foreground">{t("{n} of {total} right", { n: tr.quiz.filter((_, i) => prog.right.includes(qid(tr, i))).length, total: tr.quiz.length })}</p>
          </div>
        ) : (
          <div className="flex min-h-0 flex-col gap-3 overflow-y-auto p-3">
            {(() => { const p = progressOf(prog, [tr]); return <>
              <p id="track-progress">{t("{n} of {total} steps done", { n: p.n, total: p.total })}</p>
              <Progress value={p.pct} aria-label={t("{track} progress", { track: tr.title })} />
            </> })()}
            <ol className="flex flex-col gap-0.5" aria-label={t("Lessons")}>
              {tr.lessons.map((l, i) => (
                <li key={l.id}>
                  <button data-lesson={l.id} onClick={() => go({ track: tr.id, lesson: i })}
                    className="lesson flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-muted">
                    {isDone(l) ? <Check className="size-3.5 shrink-0 text-brand" aria-label={t("done")} /> : <Circle className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />}
                    <span className="min-w-0 flex-1 truncate">{l.title}</span>
                    {l.steps.length > 0 && <MousePointerClick className="size-3.5 shrink-0 text-muted-foreground" aria-label={t("has a step to try")} />}
                  </button>
                </li>))}
              <li>
                <button id="track-quiz" onClick={() => go({ track: tr.id, quiz: true })} className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-muted">
                  <CircleHelp className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
                  <span className="flex-1">{t("Quiz")}</span>
                  <span className="text-xs text-muted-foreground">{t("{n} of {total} right", { n: tr.quiz.filter((_, i) => prog.right.includes(qid(tr, i))).length, total: tr.quiz.length })}</span>
                </button>
              </li>
            </ol>
            <Button id="track-reset" size="sm" variant="ghost" className="self-start" onClick={() => setResetting(tr)}><RotateCcw />{t("Reset this track")}</Button>
          </div>
        )}
      </aside>
      {current?.anchor && <Coachmark anchor={current.anchor} text={current.task} spotlight={current.spotlight} />}
      <ConfirmDialog id="track-reset-confirm" open={!!resetting} title={t("Reset {track}?", { track: resetting?.title || "" })}
        description={t("Its lessons and quiz answers count as not done again. Other tracks stay.")} confirm={t("Reset")} destructive
        onConfirm={() => resetting && reset(resetting)} onCancel={() => setResetting(null)} />
    </>
  )
}

/** A lesson's text: Markdown, with each ```example block drawn as a worked example with numbered pins. */
function LessonBody({ text }: { text: string }) {
  const parts = text.split(/^```example\n([\s\S]*?)^```$/m)   // odd parts are the examples
  return <>{parts.map((p, i) => (i % 2 ? <Example key={i} src={p} /> : p.trim() && <Markdown key={i} text={p} />))}</>
}

function Example({ src }: { src: string }) {
  const [body, notes = ""] = src.split(/^---$/m)
  const lines = body.trim().split("\n").map((l) => { const m = /^(.*?)\s*\[(\d+)\]\s*$/.exec(l); return m ? { text: m[1], pin: m[2] } : { text: l, pin: "" } })
  const why = notes.trim().split("\n").map((l) => /^(\d+):\s*(.+)$/.exec(l)).filter((m): m is RegExpExecArray => !!m)
  const pin = (n: string) => <span className="example-pin inline-flex size-4 shrink-0 items-center justify-center rounded-full bg-brand/15 text-micro font-semibold text-brand">{n}</span>
  return (
    <figure className="my-3 rounded-lg border bg-muted/40 p-2.5" aria-label={t("Worked example")}>
      <div className="flex flex-col gap-1 font-mono text-xs">
        {lines.map((l, i) => <p key={i} className="example-line flex items-start gap-1.5"><span className="min-w-0 flex-1">{l.text}</span>{l.pin && pin(l.pin)}</p>)}
      </div>
      {why.length > 0 && <ol className="mt-2 flex flex-col gap-1 border-t pt-2 text-xs">
        {why.map(([, n, w]) => <li key={n} data-pin={n} className="example-note flex items-start gap-1.5">{pin(n)}<span>{w}</span></li>)}
      </ol>}
    </figure>
  )
}

/** A card beside the element a step is about, placed again as the window changes; none while the element is not
 *  on screen. */
function Coachmark({ anchor, text, spotlight }: { anchor: string; text: string; spotlight?: boolean }) {
  const [at, setAt] = useState<number[] | null>(null)
  useEffect(() => {
    const place = () => {
      const el = document.getElementById(anchor), r = el?.getClientRects().length ? el.getBoundingClientRect() : null
      const next = r ? [r.left, r.top, r.right, r.bottom] : null
      setAt((was) => (JSON.stringify(was) === JSON.stringify(next) ? was : next))
    }
    place(); const id = setInterval(place, 400)   // the element can appear, move or go without an event
    addEventListener("resize", place); addEventListener("scroll", place, true)
    return () => { clearInterval(id); removeEventListener("resize", place); removeEventListener("scroll", place, true) }
  }, [anchor])
  if (!at) return null
  const [left, top, right, bottom] = at, W = 256
  const style = right + 8 + W < innerWidth ? { left: right + 8, top: Math.max(8, top) } : { left: Math.max(8, Math.min(left, innerWidth - W - 8)), top: bottom + 8 }
  return (
    <>
      {/* the dim is one shadow around the element: clicks pass through to the app, the element stays bright */}
      {spotlight && <div id="spotlight" aria-hidden className="pointer-events-none fixed z-40 rounded-md shadow-[0_0_0_9999px_rgb(0_0_0/0.45)] transition-all"
        style={{ left: left - 4, top: top - 4, width: right - left + 8, height: bottom - top + 8 }} />}
      <div id="coachmark" role="note" style={{ ...style, width: W }}
        className="fixed z-50 rounded-lg border border-brand/60 bg-popover p-2.5 text-sm text-popover-foreground shadow-lg">
        <p className="text-xs font-medium text-muted-foreground">{t("Try it")}</p>
        <p>{text}</p>
      </div>
    </>
  )
}

/** A lesson's step on screen (`at`, past the last when all are done): what to do in the app, done when the app
 *  reports it, or by hand. */
function StepCard({ lesson, at, onDone }: { lesson: Lesson; at: number; onDone: () => void }) {
  const done = at >= lesson.steps.length, n = Math.min(at, lesson.steps.length - 1), many = lesson.steps.length > 1
  const s = lesson.steps[n], [late, setLate] = useState(false)
  useEffect(() => {
    setLate(false)
    if (done || !s.tipAfter) return
    const id = setTimeout(() => setLate(true), s.tipAfter * 1000); return () => clearTimeout(id)
  }, [lesson.id, n, done, s.tipAfter])
  return (
    <div id="lesson-step" data-step={n + 1} data-step-state={done ? "done" : "waiting"} className={cn("flex items-start gap-2 rounded-lg border p-2.5", done && "border-brand/60")}>
      {done ? <Check className="mt-0.5 size-4 shrink-0 text-brand" aria-hidden /> : <MousePointerClick className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden />}
      <div className="min-w-0 flex-1">
        <p className="text-xs font-medium text-muted-foreground">{done ? t("Done") : many ? t("Try it · step {n} of {total}", { n: n + 1, total: lesson.steps.length }) : t("Try it")}</p>
        <p>{lesson.steps[n].task}</p>
        {!done && <p className="mt-0.5 text-xs text-muted-foreground">{t("This card stays open. It ticks by itself when you do it.")}</p>}
        {!done && late && s.tip && <p id="lesson-tip" role="status" className="mt-1.5 rounded-md bg-muted px-2 py-1 text-xs">{t("Tip: {tip}", { tip: s.tip })}</p>}
      </div>
      {!done && <Button id="lesson-done" size="xs" variant="outline" onClick={onDone}>{t("Mark done")}</Button>}
    </div>
  )
}
