// Cuts the microphone's sound into pieces of 40 ms, PCM 16 bit, one channel, at the rate of the AudioContext (voice-sound.ts).
registerProcessor("voice-pieces", class extends AudioWorkletProcessor {
  constructor() {
    super()
    this.size = Math.round(sampleRate * 0.04); this.piece = new Int16Array(this.size); this.n = 0; this.heard = []; this.over = false
    this.port.onmessage = () => { this.over = true }
  }
  process([channels]) {
    if (this.over) return false
    // some microphones have 4 channels and speak on one: the mean of those that ever gave sound, so a dead one never makes it quieter
    channels.forEach((c, i) => { this.heard[i] ||= c.some((v) => v !== 0) })
    const live = channels.filter((_, i) => this.heard[i])
    for (let i = 0; i < (channels[0]?.length ?? 128); i++) {   // no channel at all is silence: the pieces keep their pace
      let v = 0
      for (const c of live) v += c[i]
      this.piece[this.n++] = Math.max(-1, Math.min(1, v / (live.length || 1))) * 32767
      if (this.n < this.size) continue
      this.port.postMessage(this.piece.buffer, [this.piece.buffer]); this.piece = new Int16Array(this.size); this.n = 0
    }
    return true
  }
})
