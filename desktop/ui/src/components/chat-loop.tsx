import { useState } from "react"
import { Pause, Play, Repeat, Square } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Textarea } from "@/components/ui/textarea"
import type { ChatLoop } from "@/lib/tauri"
import { locale, t } from "@/lib/i18n"

export type LoopPlan = { prompt: string; every: number; max: number; until: string; at?: number }  // at: the first run (epoch seconds), else now
const UNIT: Record<string, number> = { s: 1, m: 60, h: 3600, d: 86400 }
const DEFAULT_MAX = 10

/** `every 10m [max 5] [until DONE | until "all green"] <prompt>` (the "every" may be left out) as a plan, or what is wrong. */
export function parseLoop(args: string): LoopPlan | string {
  const m = /^(?:every\s+)?(\d+)\s*([smhd])\b\s*([\s\S]*)$/i.exec(args.trim())
  if (!m) return t("Say how often: /loop every 10m <prompt>")
  const every = Number(m[1]) * UNIT[m[2].toLowerCase()]
  let rest = m[3], max = DEFAULT_MAX, until = ""
  for (;;) {
    const mx = /^(?:max|x)\s*(\d+)\s+([\s\S]*)$/i.exec(rest)
    const un = /^until\s+(?:"([^"]+)"|(\S+))\s+([\s\S]*)$/i.exec(rest)
    if (mx) { max = Number(mx[1]); rest = mx[2] } else if (un) { until = un[1] || un[2]; rest = un[3] } else break
  }
  if (every < 60) return t("A loop runs at most once a minute")
  if (max < 1 || max > 100) return t("A loop runs 1 to 100 times")
  if (!rest.trim()) return t("Add the prompt to send: /loop every 10m <prompt>")
  return { prompt: rest.trim(), every, max, until }
}

const GOAL_MAX = 50

/** `<prompt> until <TEXT>` (or `until "some text"`) as a goal: the prompt is sent turn after turn, at most 50 times,
 *  until a reply contains the text. */
export function parseGoal(args: string): LoopPlan | string {
  const m = /^([\s\S]*?)\s+until\s+(?:"([^"]+)"|(\S+))\s*$/i.exec(args.trim())
  if (!m || !m[1].trim()) return t("Say when it is done: /goal <prompt> until <TEXT>")
  return { prompt: m[1].trim(), every: 0, max: GOAL_MAX, until: m[2] || m[3] }
}

const span = (s: number) => (s % 86400 === 0 ? `${s / 86400} d` : s % 3600 === 0 ? `${s / 3600} h` : s % 60 === 0 ? `${s / 60} min` : `${s} s`)

/** The bar under the header while a loop runs in the chat: what, how often, how far, Pause / Resume and Stop. */
export function LoopBar({ id, loop, onStop, onPause }: { id?: string; loop?: ChatLoop; onStop: () => void; onPause: (paused: boolean) => void }) {
  if (!loop) return null
  const next = new Date(loop.next * 1000).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" })
  return (
    <div id={id} role="status" title={t("A loop runs only while Practorum is open.")} className="mt-3 flex shrink-0 items-center gap-2 rounded-md border border-brand/30 bg-brand/5 px-3 py-1.5 text-xs">
      <Repeat className="size-3.5 shrink-0 text-brand" />
      <span className="min-w-0 flex-1 truncate" title={loop.prompt}>
        {loop.every === 0 ? t("Working toward a goal · run {runs} of {max}", { runs: loop.runs, max: loop.max })
          : t("Repeating every {every} · run {runs} of {max}", { every: span(loop.every), runs: loop.runs, max: loop.max })}
        {loop.paused ? t(" · Paused") : loop.pending ? t(" · running") : loop.runs < loop.max && loop.every > 0 ? t(" · next at {time}", { time: next }) : ""}
        {loop.until ? t(" · stops when a reply contains “{text}”", { text: loop.until }) : ""} · {loop.prompt}
      </span>
      <Button size="xs" variant="outline" className="loop-pause" onClick={() => onPause(!loop.paused)}>{loop.paused ? <><Play />{t("Resume")}</> : <><Pause />{t("Pause")}</>}</Button>
      <Button size="xs" variant="outline" className="loop-stop" onClick={onStop}><Square className="fill-current" />{t("Stop loop")}</Button>
    </div>
  )
}

/** Start a loop: the prompt, how often, at most how many runs, and an optional text that ends it. */
export function LoopDialog({ open, onOpenChange, onStart }: { open: boolean; onOpenChange: (o: boolean) => void; onStart: (p: LoopPlan) => void }) {
  const [prompt, setPrompt] = useState(""), [minutes, setMinutes] = useState("10"), [max, setMax] = useState(String(DEFAULT_MAX)), [until, setUntil] = useState("")
  const every = Math.round(Number(minutes) * 60), runs = Math.round(Number(max))
  const ok = prompt.trim() && every >= 60 && runs >= 1 && runs <= 100
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent id="loop-dialog" className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("Repeat a prompt")}</DialogTitle>
          <DialogDescription>
            {t("Sends the prompt now and again on an interval while Practorum is open, as a normal message with this chat's access.")}
            {" "}{t("Or type /loop every 10m [max 5] [until DONE] <prompt>.")}
          </DialogDescription>
        </DialogHeader>
        <form id="loop-form" className="flex flex-col gap-3" onSubmit={(e) => { e.preventDefault(); if (ok) onStart({ prompt: prompt.trim(), every, max: runs, until: until.trim() }) }}>
          <div className="flex flex-col gap-1.5"><Label htmlFor="loop-prompt">{t("Prompt")}</Label>
            <Textarea id="loop-prompt" value={prompt} onChange={(e) => setPrompt(e.target.value)} placeholder={t("Check the CI status and fix what fails")} className="min-h-20" /></div>
          <div className="grid grid-cols-2 gap-3">
            <div className="flex flex-col gap-1.5"><Label htmlFor="loop-every">{t("Every (minutes)")}</Label>
              <Input id="loop-every" type="number" min={1} value={minutes} onChange={(e) => setMinutes(e.target.value)} /></div>
            <div className="flex flex-col gap-1.5"><Label htmlFor="loop-max">{t("At most (runs)")}</Label>
              <Input id="loop-max" type="number" min={1} max={100} value={max} onChange={(e) => setMax(e.target.value)} /></div>
          </div>
          <div className="flex flex-col gap-1.5"><Label htmlFor="loop-until">{t("Stop when a reply contains")} <span className="font-normal text-muted-foreground">{t("(optional)")}</span></Label>
            <Input id="loop-until" value={until} onChange={(e) => setUntil(e.target.value)} placeholder={t("ALL GREEN")} spellCheck={false} /></div>
          <p className="text-xs text-muted-foreground">{t("It also stops when a turn fails or you stop one.")}</p>
        </form>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>{t("Cancel")}</Button>
          <Button id="loop-start" type="submit" form="loop-form" disabled={!ok}><Repeat />{t("Start loop")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
