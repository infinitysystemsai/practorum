import { useEffect, useRef, useState } from "react"
import { toast } from "sonner"
import { t } from "@/lib/i18n"
import { errorText } from "@/lib/errors"
import { MAC } from "@/lib/platform"

const CAP_MS = 90_000   // a dictation stops itself after this long

// The Web Speech API as WebKit ships it (webkitSpeechRecognition). In the app's WKWebView it works once
// the app declares the microphone and speech recognition uses (src-tauri/Info.plist); macOS asks once.
type Result = { isFinal: boolean; 0: { transcript: string } }
type Recognition = {
  continuous: boolean; interimResults: boolean; lang: string
  onstart: (() => void) | null; onend: (() => void) | null
  onerror: ((e: { error: string }) => void) | null
  onresult: ((e: { resultIndex: number; results: ArrayLike<Result> }) => void) | null
  start: () => void; stop: () => void
}
type Ctor = new () => Recognition
const ctor = () => {
  const w = window as unknown as { SpeechRecognition?: Ctor; webkitSpeechRecognition?: Ctor }
  return w.SpeechRecognition || w.webkitSpeechRecognition
}

const WHY: Record<string, string> = MAC ? {
  "not-allowed": "Allow Practorum to use the microphone and speech recognition in System Settings → Privacy & Security.",
  "service-not-allowed": "Speech recognition is turned off on this Mac (System Settings → Keyboard → Dictation).",
  "audio-capture": "No microphone was found.",
  network: "Speech recognition could not reach its service.",
  "language-not-supported": "Speech recognition does not support this Mac's language.",
} : {
  "not-allowed": "Practorum may not use the microphone: allow it in the settings of your system.",
  "service-not-allowed": "Speech recognition is turned off on this computer.",
  "audio-capture": "No microphone was found.",
  network: "Speech recognition could not reach its service.",
  "language-not-supported": "Speech recognition does not support the language of this computer.",
}

/** Dictation into a text box: `onText(final, interim)` gets the newly final words and the words still being heard. */
export function useDictation(onText: (final: string, interim: string) => void, onError: (why: string) => void) {
  const [state, setState] = useState<"idle" | "starting" | "listening">("idle")
  const rec = useRef<Recognition | null>(null)
  const cb = useRef({ onText, onError }); cb.current = { onText, onError }
  const meter = useRef<HTMLSpanElement | null>(null)
  const held = useRef<{ cap?: number; frame?: number; stream?: MediaStream; ctx?: AudioContext }>({})
  function release() {
    const h = held.current; held.current = {}
    clearTimeout(h.cap); if (h.frame) cancelAnimationFrame(h.frame)
    h.stream?.getTracks().forEach((tr) => tr.stop()); h.ctx?.close().catch(() => {})
  }
  // the meter's own mic stream: Web Speech exposes no level. A refusal only loses the meter.
  function listen(r: Recognition) {
    navigator.mediaDevices?.getUserMedia({ audio: true }).then((stream) => {
      if (rec.current !== r) { stream.getTracks().forEach((tr) => tr.stop()); return }
      const ctx = new AudioContext(), an = ctx.createAnalyser(); an.fftSize = 256
      ctx.createMediaStreamSource(stream).connect(an)
      const buf = new Uint8Array(an.fftSize)
      const tick = () => {
        an.getByteTimeDomainData(buf)
        const v = buf.reduce((m, x) => Math.max(m, Math.abs(x - 128) / 128), 0)
        const el = meter.current
        if (el) { el.style.setProperty("--level", String(Math.max(0.1, v))); el.dataset.level = v.toFixed(2) }
        held.current.frame = requestAnimationFrame(tick)
      }
      Object.assign(held.current, { stream, ctx }); tick()
    }, () => {})
  }
  useEffect(() => () => { rec.current?.stop(); release() }, [])
  const supported = !!ctor()
  function start() {
    const C = ctor(); if (!C || rec.current) return
    const r = new C(); rec.current = r
    r.continuous = true; r.interimResults = true; r.lang = navigator.language || "en-US"
    r.onstart = () => setState("listening")
    r.onresult = (e) => {
      let fin = "", mid = ""
      for (let i = e.resultIndex; i < e.results.length; i++) { const x = e.results[i]; if (x.isFinal) fin += x[0].transcript; else mid += x[0].transcript }
      cb.current.onText(fin, mid)
    }
    r.onerror = (e) => { if (e.error !== "no-speech" && e.error !== "aborted") cb.current.onError(WHY[e.error] ? t(WHY[e.error]) : t("Dictation failed: {error}", { error: e.error })) }
    r.onend = () => { if (rec.current === r) { rec.current = null; release() } setState("idle") }
    setState("starting")
    try { r.start() } catch (e) { rec.current = null; setState("idle"); cb.current.onError(t("Dictation failed: {error}", { error: errorText(e) })); return }
    held.current.cap = window.setTimeout(() => { if (rec.current === r) { r.stop(); toast(t("Dictation stopped after 90 seconds")) } }, CAP_MS)
    listen(r)
  }
  const stop = () => rec.current?.stop()
  return { supported, state, start, stop, meter }
}
