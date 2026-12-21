// The sound of live voice: the microphone in pieces of 40 ms, and what the agent says. PCM 16 bit, 24 kHz, one channel.
import { errorText } from "@/lib/errors"
import { t } from "@/lib/i18n"

const RATE = 24_000
const TAIL_S = 0.3   // "closed": room tail after the agent's last sound, when the speaker delay (outputLatency) is known
// WebKitGTK reports outputLatency 0, so the page's clock runs ahead of the speaker. The try's CI run cross-correlated the
// played speech against the loop recordings: the voice ran 215–267 ms past the page's "played". 0.6 s covers that, the
// 100 ms sink buffer and room reverb, with margin. Re-measure with the try's "closed" row on real hardware.
const TAIL_BLIND_S = 0.6
const QUIET = 250    // pieces without any sound after the microphone opens, 10 s, until the window says so
const FAINT = 3      // of 32,767: what a dead or muted microphone gives; any room is louder

type Mic = { stream: MediaStream; source: MediaStreamAudioSourceNode; node: AudioWorkletNode }
type On = {
  piece(pcm: ArrayBuffer): void
  /** Whether the agent's sound plays now. */
  speaking(on: boolean): void
  level(v: number): void
  /** The end: the microphone is closed and nothing plays any more. */
  failed(why: string): void
  /** The microphone gives no sound at all; "" when it does again. The session goes on. */
  quiet(why: string): void
}

const name = (s: MediaStream) => s.getAudioTracks()[0]?.label || t("The microphone")
const why = (e: unknown) => {
  switch (e instanceof DOMException ? e.name : "") {
    case "NotFoundError": case "OverconstrainedError": return t("No microphone was found. Connect one, then switch voice on again.")
    case "NotAllowedError": case "SecurityError": return t("Practorum may not use the microphone. Allow it in your system's privacy settings, then switch voice on again.")
    case "NotReadableError": case "AbortError": return t("The microphone did not start. Another app may be using it: close that app, then switch voice on again.")
  }
  return t("The microphone did not start. Switch voice on again. ({error})", { error: errorText(e) })
}

/** Opens the microphone at once. `closed`: no piece goes out while the agent's sound plays, for systems that do not take it out. */
export function openSound(on: On, mode: "open" | "closed") {
  let ctx: AudioContext
  try { ctx = new AudioContext({ sampleRate: RATE }) }
  catch (e) { queueMicrotask(() => on.failed(why(e))); return { play() {}, hush: () => 0, mute() {}, close() {} } }
  const ready = ctx.audioWorklet?.addModule("/voice-worklet.js")
  let mic: Mic | null = null, over = false, turn = 0, told = false   // turn: a microphone that opens after a later mute is closed at once
  let waits: { from: number; to: number; node: AudioBufferSourceNode }[] = []
  let next = -Infinity, done = 0, speaking = false   // next: where the next sound starts; done: seconds played of those no longer in `waits`

  // what has left the speaker, not only the page
  const heard = () => ctx.currentTime - (ctx.outputLatency || 0)
  const played = (w: { from: number; to: number }) => Math.min(Math.max(heard() - w.from, 0), w.to - w.from)
  const speak = (v: boolean) => { if (speaking !== v) { speaking = v; on.speaking(v) } }

  function shut() {
    turn++
    const m = mic; mic = null
    if (m) {   // stop the tracks first: a callback below throwing must not leave the microphone open
      m.stream.getTracks().forEach((x) => x.stop())
      m.node.port.onmessage = null; m.node.port.postMessage("end"); m.source.disconnect(); m.node.disconnect()
    }
    if (told) { told = false; on.quiet("") }
    if (m) on.level(0)
  }

  function listen(stream: MediaStream) {
    const source = ctx.createMediaStreamSource(stream), node = new AudioWorkletNode(ctx, "voice-pieces")
    let silent = 0
    node.port.onmessage = ({ data }: MessageEvent<ArrayBuffer>) => {
      const top = new Int16Array(data).reduce((m, v) => Math.max(m, Math.abs(v)), 0)
      if (top > FAINT) { silent = -1; if (told) { told = false; on.quiet("") } }
      else if (silent >= 0 && ++silent === QUIET) {
        told = true
        on.quiet(t("{name} gives no sound. Check that it is not muted, or choose another one in your system's sound settings.", { name: name(stream) }))
      }
      if (mode === "closed" && heard() < next + (ctx.outputLatency ? TAIL_S : TAIL_BLIND_S) + 0.04) { on.level(0); return }   // 0.04: the piece itself began that long ago
      on.level(top / 32767); on.piece(data)
    }
    // its output is silence: a node that leads nowhere is not run everywhere
    source.connect(node).connect(ctx.destination)
    stream.getAudioTracks()[0].onended = () => { if (mic?.stream === stream) fail(t("{name} is gone. Connect it or choose another one in your system's sound settings, then switch voice on again.", { name: name(stream) })) }
    mic = { stream, source, node }
  }

  async function open() {
    const mine = ++turn
    let stream: MediaStream | undefined
    try {
      await ready
      if (mine !== turn) return   // a mute while the worklet loads must not open the microphone at all
      stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: false, autoGainControl: false } })
      if (mine !== turn) { stream.getTracks().forEach((x) => x.stop()); return }
      listen(stream)
    } catch (e) { stream?.getTracks().forEach((x) => x.stop()); if (mine === turn) fail(why(e)) }   // a throw after the microphone opened leaves no track live
  }

  function hush() {
    const s = done + waits.reduce((sum, w) => sum + played(w), 0)
    for (const w of waits) { w.node.onended = null; w.node.stop() }
    waits = []; done = 0; next = Math.min(next, ctx.currentTime); speak(false)
    return Math.round(s * 1000)
  }

  function close() {
    if (over) return
    over = true; shut(); hush(); ctx.close().catch(() => {})
  }
  function fail(text: string) { if (!over) { close(); on.failed(text) } }

  // a headset that comes or goes may pause the sound: it goes on by itself
  ctx.onstatechange = () => { if (!over && ctx.state !== "running") ctx.resume().catch(() => {}) }
  ctx.resume().catch(() => {})
  open()

  return {
    play(pcm: ArrayBuffer) {
      const n = pcm.byteLength >> 1
      if (over || !n) return
      const buffer = ctx.createBuffer(1, n, RATE), to = buffer.getChannelData(0)
      new Int16Array(pcm, 0, n).forEach((v, i) => { to[i] = v / 32768 })
      const node = ctx.createBufferSource(); node.buffer = buffer; node.connect(ctx.destination)
      const gone = waits.filter((w) => w.to <= heard()); done += gone.reduce((s, w) => s + w.to - w.from, 0); waits = waits.filter((w) => !gone.includes(w))
      const from = Math.max(next, ctx.currentTime), w = { from, to: from + buffer.duration, node }
      node.onended = () => { if (next === w.to) speak(false) }
      node.start(from); next = w.to; waits.push(w); speak(true)
    },
    /** Stops what plays and drops what waits. The answer: ms really played since the start or the last hush. */
    hush,
    mute(m: boolean) { if (over) return; if (m) shut(); else if (!mic) open() },
    close,
  }
}
