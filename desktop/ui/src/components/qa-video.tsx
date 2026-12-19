import { useEffect, useRef, useState } from "react"
import { Pause, Play } from "lucide-react"
import { Button } from "@/components/ui/button"
import { t } from "@/lib/i18n"
import { cn } from "@/lib/utils"

export type QaVideoData = { frames: string[]; times: number[] }   // JPEG data URLs and their times (ms from the start)

const clock = (ms: number) => { const s = Math.floor(ms / 1000); return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}` }

/** The QA tester's browser as filmed: plays in real time, a slider to scrub, and each step's moment on the timeline.
 *  `seek` (a time, with `n` new on each ask) moves the video there from outside, e.g. a click on a step. */
export function QaVideo({ video, steps, seek, onAt }: {
  video: QaVideoData; steps: { pass: boolean; at?: number | null }[]; seek?: { ms: number; n: number }; onAt?: (ms: number) => void
}) {
  const end = video.times[video.times.length - 1] || 0
  const [ms, setMs] = useState(0), [playing, setPlaying] = useState(false)
  const last = useRef(0)
  useEffect(() => { if (seek) { setPlaying(false); setMs(Math.min(seek.ms, end)) } }, [seek?.n])   // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { onAt?.(ms) }, [ms])   // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!playing) return
    last.current = performance.now()
    const id = window.setInterval(() => {
      const now = performance.now(), step = now - last.current
      last.current = now
      setMs((m) => { if (m + step >= end) { setPlaying(false); return end } return m + step })
    }, 80)
    return () => clearInterval(id)
  }, [playing, end])
  let i = 0   // the last frame at or before ms
  while (i + 1 < video.times.length && video.times[i + 1] <= ms) i++
  return (
    <figure id="qa-video" className="flex flex-col gap-2">
      <img src={video.frames[i]} alt={t("The tester's browser at {time}", { time: clock(ms) })} className="rounded border bg-muted" />
      <div className="relative h-4">
        {steps.map((s, k) => s.at == null ? null : (
          <button key={k} className={cn("qa-moment absolute top-0 size-3 -translate-x-1/2 rounded-full border-2 border-background", s.pass ? "bg-brand" : "bg-destructive")}
            data-pass={s.pass} style={{ left: `${end ? Math.min(100, s.at / end * 100) : 0}%` }} aria-label={t("Step {n}", { n: k + 1 })} title={t("Step {n}", { n: k + 1 })}
            onClick={() => { setPlaying(false); setMs(Math.min(s.at!, end)) }} />))}
      </div>
      <figcaption className="flex items-center gap-2 text-xs text-muted-foreground">
        <Button id="qa-video-play" size="icon-xs" variant="outline" aria-label={playing ? t("Pause") : t("Play")}
          onClick={() => { if (!playing && ms >= end) setMs(0); setPlaying(!playing) }}>{playing ? <Pause /> : <Play />}</Button>
        <input id="qa-video-seek" type="range" min={0} max={end} step={1} value={Math.round(ms)} aria-label={t("Position in the recording")}
          onChange={(e) => { setPlaying(false); setMs(Number(e.target.value)) }} className="flex-1 accent-brand" />
        <span className="font-mono tabular-nums">{clock(ms)} / {clock(end)}</span>
      </figcaption>
    </figure>
  )
}
