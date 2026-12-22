// The sound of live voice (ui/src/lib/voice-sound.ts): what the microphone gives, and what is played. No page of the
// app uses this file's copy: it is built here and served to these checks alone.
import path from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"

const UI = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "ui")
const built = async () => {
  const { build } = await import(pathToFileURL(path.join(UI, "node_modules", "vite", "dist", "node", "index.js")).href)
  const [{ output }] = await build({ root: UI, configFile: false, publicDir: false, logLevel: "error", define: { "process.env.NODE_ENV": '"production"' }, resolve: { alias: { "@": path.join(UI, "src") } },
    build: { write: false, lib: { entry: path.join(UI, "src", "lib", "voice-sound.ts"), formats: ["es"] } } })
  return output[0].code
}
export const files = { "/__voice-sound.js": built }

// `mic` takes the place of the microphone and counts its tracks; `made` is a microphone of our own, one loudness for each channel
const HELP = `
  const { openSound } = await import("/__voice-sound.js"); const tracks = [], media = navigator.mediaDevices, real = media.getUserMedia.bind(media);
  const mic = (f) => { media.getUserMedia = async (c) => { const s = await f(c); tracks.push(...s.getTracks()); return s; }; }; mic(real);
  const made = (...loud) => { const c = new AudioContext(), to = c.createMediaStreamDestination(), join = c.createChannelMerger(loud.length);
    to.channelCount = loud.length; to.channelCountMode = "explicit"; to.channelInterpretation = "discrete"; join.connect(to);
    const gains = loud.map((v, i) => { const o = c.createOscillator(), g = c.createGain(); g.gain.value = v; o.connect(g); g.connect(join, 0, i); o.start(); return g; });
    return Object.assign(to.stream, { gains }); };
  const open = (mode = "open") => { const s = { pieces: [], at: [], speaking: [], levels: [], failed: [], quiet: [] };
    Object.assign(s, openSound({ piece: (p) => { s.pieces.push(p); s.at.push(performance.now()); }, speaking: (on) => s.speaking.push([on, performance.now()]),
      level: (v) => s.levels.push(v), failed: (w) => s.failed.push(w), quiet: (w) => s.quiet.push(w) }, mode)); return s; };
  const peak = (ps) => Math.max(...ps.map((p) => Math.max(...new Int16Array(p).map(Math.abs)))), tone = (ms) => Int16Array.from({ length: ms * 24 }, (_, i) => 8000 * Math.sin(i / 8)).buffer;
  const ended = () => tracks.length > 0 && tracks.every((x) => x.readyState === "ended"), runs = (s, n = 5) => { const had = s.pieces.length; return __until(() => s.pieces.length >= had + n); };
  const still = async (s, ms = 400) => { const had = s.pieces.length; await __sleep(ms); return s.pieces.length === had; }; const r = {};
`
const done = `return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };`
const check = (name, body, cfg = {}) => ({ name: "voice sound: " + name, cfg: { mic: true, ...cfg }, body: HELP + body + done })
const FAILS = { NotFoundError: "No microphone was found", NotAllowedError: "may not use the microphone", NotReadableError: "Another app", OverconstrainedError: "No microphone was found" }

export default () => [
  check("pieces of 40 ms at 24 kHz, with the browser's fake microphone, and their loudness", `
    const s = open(); await runs(s, 3); const from = s.at.length, t0 = performance.now(); await __sleep(3000); const n = s.at.length - from, ms = performance.now() - t0;
    r.size = s.pieces.every((p) => p instanceof ArrayBuffer && p.byteLength === 1920); r.pace = Math.abs(n * 40 - ms) < ms / 4;   // a wrong rate is off by a factor; a busy machine only loses a little
    r.sound = peak(s.pieces) > 500;
    r.level = s.levels.length === s.pieces.length && Math.max(...s.levels) > 0.01 && Math.max(...s.levels) <= 1; r.calm = !s.failed.length && !s.speaking.length && !s.quiet.length; s.close();`),
  check("mute ends the microphone, also while it opens; unmute opens it again", `
    const s = open(); await runs(s); s.mute(true); r.muted = ended() && await still(s); s.mute(true); r.level = s.levels.at(-1) === 0;
    s.mute(false); r.again = await runs(s) && tracks.length === 2 && tracks[1].readyState === "live";
    tracks[0].dispatchEvent(new Event("ended")); r.old = !s.failed.length; s.mute(true); s.mute(false); s.mute(true); r.late = await __until(ended) && await still(s);
    s.mute(false); s.mute(true); s.mute(false); await runs(s); r.one = tracks.filter((x) => x.readyState === "live").length === 1; s.close();`),
  check("close ends the microphone, also while it opens, and nothing plays after it", `
    const s = open(); await runs(s); s.play(tone(400)); s.close(); r.closed = ended() && await still(s); const said = s.speaking.length;
    s.play(tone(40)); s.mute(false); await __sleep(300); r.over = s.speaking.length === said && s.hush() === 0 && ended(); s.close();
    const b = open(); b.close(); await __sleep(600); r.early = ended() && !b.pieces.length && !b.failed.length;`),
  check("what plays has no hole, hush empties what waits and says how long it really played", `
    const starts = [], start = AudioBufferSourceNode.prototype.start; AudioBufferSourceNode.prototype.start = function (at) { starts.push([at, this.buffer.duration]); return start.apply(this, arguments); };
    const s = open(); await runs(s); r.open = s.hush() === 0; for (let i = 0; i < 50; i++) s.play(tone(40)); s.play(new ArrayBuffer(0)); s.play(tone(40).slice(0, 3));
    r.whole = starts.slice(1, 50).every(([at], i) => Math.abs(at - starts[i][0] - starts[i][1]) < 1e-6); await runs(s, 12); r.talkOver = s.pieces.length > 12;
    const ms = s.hush(); r.played = ms > 150 && ms < 900 && Number.isInteger(ms); r.hushed = s.speaking.map((x) => x[0]).join() === "true,false"; r.empty = s.hush() === 0;
    s.play(tone(200)); r.end = await __until(() => s.speaking.length === 4); await __sleep(200); s.play(tone(80)); await __sleep(400); r.sum = s.hush() === 280; s.close(); r.ms = ms;`),
  check("closed: no piece while sound plays and for 300 ms after", `
    const s = open("closed"); await runs(s); for (let i = 0; i < 20; i++) s.play(tone(40)); const had = s.pieces.length; r.on = s.speaking[0]?.[0] === true;
    await __until(() => s.speaking.length === 2); const off = s.speaking[1][1]; r.none = s.pieces.length === had; r.calm = s.levels.at(-1) === 0; r.back = await runs(s); r.tail = s.at[had] - off >= 250; r.gap = Math.round(s.at[had] - off);
    s.play(tone(2000)); await __sleep(100); const at = s.pieces.length, hush = performance.now(); s.hush(); await runs(s); r.hush = s.at[at] - hush >= 290 && s.at[at] - hush < 1500; s.close();`),
  check("no microphone, refused, in use, pulled out: one sentence that says what to do, and all is closed", `
    for (const [name, says] of Object.entries(${JSON.stringify(FAILS)})) { mic(async () => { throw new DOMException("x", name); }); const s = open(); await __until(() => s.failed.length);
      r[name] = s.failed.length === 1 && s.failed[0].includes(says) && /\\. \\S.*\\.$/.test(s.failed[0]) && await still(s, 100); }
    mic(async () => { throw new Error("odd thing"); }); const o = open(); r.other = await __until(() => o.failed[0]?.includes("odd thing"));
    mic(real); const s = open(); await runs(s); s.play(tone(500)); tracks.at(-1).dispatchEvent(new Event("ended")); r.gone = s.failed.length === 1 && s.failed[0].includes(tracks.at(-1).label) && ended() && await still(s); s.mute(false); r.stays = await still(s) && s.failed.length === 1;
    mic(real); Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: undefined }); const n = open(); r.none = await __until(() => n.failed.length === 1);`),
  check("permission refused by the browser itself", `const s = open(); r.refused = await __until(() => s.failed[0]?.includes("may not use the microphone"));`, { mic: false }),
  check("a short gap in the sound does not end the session", `
    let ctx; const Real = AudioContext; window.AudioContext = class extends Real { constructor(o) { super(o); ctx = this; } };
    const s = open(); await runs(s); const x = tracks[0]; x.enabled = false; x.dispatchEvent(new Event("mute")); r.pace = await runs(s, 20); x.enabled = true; x.dispatchEvent(new Event("unmute"));
    const had = s.pieces.length; await runs(s, 40); r.back = peak(s.pieces.slice(had)) > 500; r.same = !s.failed.length && tracks.length === 1 && x.readyState === "live";
    await ctx.suspend(); r.wakes = await runs(s); s.close();`),
  check("a microphone with 4 channels, the first one silent: the sound arrives, and the dead channels do not make it quiet", `
    const m = made(0, 0, 0.5, 0); mic(async () => m); const s = open(); await runs(s, 10); const got = peak(s.pieces.slice(-5)); r.channels = m.getAudioTracks()[0].getSettings().channelCount !== 1; r.loud = got > 11000 && got < 18500; r.got = got; s.close();
    // the browser may mix the channels itself before the page has them: here all 4 reach the worklet
    const c = new OfflineAudioContext(1, 24000, 24000), b = c.createBuffer(4, 24000, 24000), from = c.createBufferSource(), ps = []; b.getChannelData(2).fill(0.5); b.getChannelData(3).fill(0.3, 12000);
    await c.audioWorklet.addModule("/voice-worklet.js"); const n = new AudioWorkletNode(c, "voice-pieces"); n.port.onmessage = (e) => ps.push(new Int16Array(e.data)); from.buffer = b; from.connect(n).connect(c.destination); from.start();
    await c.startRendering(); r.count = await __until(() => ps.length === 25); r.one = Math.abs(ps[5][500] - 16383) < 2; r.mean = Math.abs(ps[20][500] - 13107) < 2;`),
  check("only silence for 10 s: it names the microphone, goes on, and takes it back with the first sound; quiet speech is sent as it is", `
    const dead = made(0), low = made(0.002); Object.defineProperty(dead.getAudioTracks()[0], "label", { value: "Desk Mic" });
    mic(async () => dead); const s = open(); await runs(s, 1); mic(async () => low); const q = open(); await runs(q, 10); const got = peak(q.pieces.slice(-5)); r.asItIs = got > 55 && got < 75; r.got = got;
    await __sleep(8000); r.early = !s.quiet.length; r.says = await __until(() => s.quiet[0]?.includes("Desk Mic")); r.goesOn = await runs(s) && !s.failed.length && dead.getAudioTracks()[0].readyState === "live";
    dead.gains[0].gain.value = 0.3; r.back = await __until(() => s.quiet.length === 2 && s.quiet[1] === ""); r.low = !q.quiet.length; s.close(); q.close();`),
  check("a start that throws after the microphone opened leaves no track live", `
    const Real = window.AudioWorkletNode; window.AudioWorkletNode = function () { throw new Error("no worklet"); };
    const s = open(); r.failed = await __until(() => s.failed.length === 1); await __sleep(300);
    r.ended = tracks.length === 1 && tracks[0].readyState === "ended"; r.state = tracks[0]?.readyState;
    window.AudioWorkletNode = Real; s.close();`),
  check("clean-up stops the microphone even if the window's quiet handler throws", `
    const dead = made(0); mic(async () => dead); const track = dead.getAudioTracks()[0]; let boom = 0;
    const h = openSound({ piece() {}, speaking() {}, level() {}, failed() {}, quiet(w) { if (w === "") { boom++; throw new Error("x"); } } }, "open");
    r.live = await __until(() => track.readyState === "live");
    await __sleep(10500);   // 10 s of digital silence sets the "no sound" notice, so close() will call quiet("")
    try { h.close(); } catch { /* the handler throws */ }
    r.threw = boom === 1; await __sleep(150); r.ended = track.readyState === "ended";`),
  check("mute while the microphone is still starting never opens it", `
    let calls = 0; const real0 = media.getUserMedia.bind(media);
    media.getUserMedia = async (c) => { calls++; return real0(c); };
    const s = open(); s.mute(true);   // mute before the worklet finished loading
    await __sleep(500); r.none = calls === 0 && !tracks.length; media.getUserMedia = real0; s.close();`),
  check("closed: with the speaker delay unknown the gate stays shut well past 300 ms", `
    Object.defineProperty(AudioContext.prototype, "outputLatency", { configurable: true, get: () => 0 });
    const s = open("closed"); await runs(s); for (let i = 0; i < 20; i++) s.play(tone(40)); const had = s.pieces.length;
    await __until(() => s.speaking.length === 2); const off = s.speaking[1][1]; r.none = s.pieces.length === had;
    r.back = await runs(s); r.tail = s.at[had] - off >= 540; r.gap = Math.round(s.at[had] - off); s.close();`),
  check("hush stops the sound that is playing, not only the counter", `
    const started = new Set(), stopped = new Set(), start0 = AudioBufferSourceNode.prototype.start, stop0 = AudioBufferSourceNode.prototype.stop;
    AudioBufferSourceNode.prototype.start = function () { started.add(this); return start0.apply(this, arguments); };
    AudioBufferSourceNode.prototype.stop = function () { stopped.add(this); return stop0.apply(this, arguments); };
    const s = open(); await runs(s); for (let i = 0; i < 10; i++) s.play(tone(300)); await __until(() => s.speaking.at(-1)?.[0] === true);
    const playing = started.size; s.hush(); AudioBufferSourceNode.prototype.start = start0; AudioBufferSourceNode.prototype.stop = stop0;
    r.playing = playing === 10; r.stopped = playing > 0 && [...started].every((n) => stopped.has(n)); r.silent = s.speaking.at(-1)?.[0] === false; s.close();`),
  check("a sound context that can not be made ends in a failure, and the handle stays safe", `
    const Real = window.AudioContext; window.AudioContext = function () { throw new DOMException("x", "NotSupportedError"); };
    const s = open(); r.failed = await __until(() => s.failed.length === 1);
    r.safe = (() => { try { s.play(tone(40)); const h = s.hush(); s.mute(false); s.close(); return h === 0; } catch { return false; } })();
    window.AudioContext = Real;`),
]
