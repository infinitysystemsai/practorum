import { useEffect, useRef, useState } from "react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { download, invoke } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { errorText } from "@/lib/errors"

// A chart an agent drew with a script. It runs in a frame that can reach nothing: an opaque origin (sandbox without
// allow-same-origin, so no app storage, no parent page), served by the core's loopback page server (charts.rs) with this
// policy as a header and again in the page (no network, frames or forms), inside a wrapper page whose own policy lets
// that frame load only the chart, so a navigation is refused before any request leaves. WebRTC, which no policy
// governs everywhere, is removed before the agent's script runs.
export const CHART_CSP = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; base-uri 'none'; form-action 'none'; webrtc 'block'"
export const SCRIPT_MAX = 256 * 1024   // markup, script and data together
const PNG = /^data:image\/png;base64,[A-Za-z0-9+/=]+$/
const PNG_MAX = 10_000_000

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!)
// runs first: no WebRTC (it would reach the network past the policy); the frame's only channel answers a picture
// request from the app (the top window, past the wrapper) with its first canvas or SVG as a PNG
const HELPER = `for (const k of ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel", "RTCSessionDescription", "RTCIceCandidate", "RTCRtpSender", "RTCRtpReceiver", "RTCRtpTransceiver"])
  try { Object.defineProperty(window, k, { value: undefined, writable: false, configurable: false }) } catch {}
addEventListener("message", async (e) => {
  const d = e.data; if (e.source !== top || !d || d.practorumChart !== 1 || d.kind !== "png") return;
  const say = (png) => top.postMessage({ practorumChart: 1, ask: d.ask, png }, "*");
  try {
    const cv = document.querySelector("canvas"); if (cv) return say(cv.toDataURL("image/png"));
    const svg = document.querySelector("svg"); if (!svg) return say("");
    const r = svg.getBoundingClientRect(), w = Math.ceil(r.width) || 640, h = Math.ceil(r.height) || 300, c = svg.cloneNode(true);
    c.setAttribute("xmlns", "http://www.w3.org/2000/svg"); c.setAttribute("width", w); c.setAttribute("height", h);
    const img = new Image(); img.src = "data:image/svg+xml;charset=utf-8," + encodeURIComponent(new XMLSerializer().serializeToString(c)); await img.decode();
    const k = document.createElement("canvas"); k.width = w * 2; k.height = h * 2; const g = k.getContext("2d");
    g.scale(2, 2); g.fillStyle = "#fff"; g.fillRect(0, 0, w, h); g.drawImage(img, 0, 0, w, h); say(k.toDataURL("image/png"));
  } catch { say(""); }
});`

/** The page the frame shows (and Download HTML saves): the agent's markup, `data` as a global, then its script. */
export function scriptDoc(title: string, html: string, script: string, data: unknown): string {
  const json = JSON.stringify(data ?? null).replace(/</g, "\\u003c")
  // the helper in the head: it runs before any script the agent's markup holds
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${CHART_CSP}"><meta http-equiv="x-dns-prefetch-control" content="off"><script>${HELPER}</script><title>${esc(title)}</title>`
    + `<style>html,body{margin:0;padding:8px;font:12px system-ui,sans-serif;color:#1f2328;background:#fff}</style></head><body>${html}`
    + `<script>const data = ${json};</script><script>${script.replace(/<\/(script)/gi, "<\\/$1")}</script></body></html>`
}

/** The chart runs only once the user clicks Run: a script that never ends would otherwise hang the window each time
 *  its chat opens. */
export function ScriptChart({ title, doc, name }: { title: string; doc: string; name: (ext: string) => string }) {
  const [url, setUrl] = useState(""), [err, setErr] = useState(""), [run, setRun] = useState(false)
  const frame = useRef<HTMLIFrameElement>(null)
  useEffect(() => {
    if (!run) return
    let live = true
    invoke<string>("chart_page", { html: doc }).then((u) => { if (live) setUrl(u) }, (e) => { if (live) setErr(errorText(e)) })
    return () => { live = false }
  }, [doc, run])
  const png = () => new Promise<string>((ok, fail) => {
    const w = frame.current?.contentWindow?.frames[0], ask = Math.random().toString(36).slice(2)   // the chart, inside its wrapper
    if (!w) { fail(new Error("no frame")); return }
    const done = (v: string | null) => { removeEventListener("message", h); clearTimeout(timer); v ? ok(v) : fail(new Error("no picture")) }
    const h = (e: MessageEvent) => {
      const d = e.data
      if (e.source !== w || !d || d.practorumChart !== 1 || d.ask !== ask) return
      done(typeof d.png === "string" && d.png.length <= PNG_MAX && PNG.test(d.png) ? d.png : null)
    }
    const timer = window.setTimeout(() => done(null), 5000)
    addEventListener("message", h)
    w.postMessage({ practorumChart: 1, kind: "png", ask }, "*")   // "*": the frame's origin is opaque
  })
  if (err) return <p className="text-xs text-destructive">{t("Could not show the chart: {error}", { error: err })}</p>
  return (
    <div>
      {url && <iframe ref={frame} className="script-view h-80 w-full rounded-md border bg-white" title={title} src={url} sandbox="allow-scripts" referrerPolicy="no-referrer"
        onLoad={(e) => { e.currentTarget.dataset.loaded = "1" }} />}
      {!run && <p className="script-idle flex h-20 items-center gap-2 rounded-md border border-dashed px-3 text-xs text-muted-foreground">
        <Button size="xs" className="script-run" onClick={() => setRun(true)}>{t("Run chart")}</Button>{t("It runs the agent's script, in a frame that reaches nothing.")}</p>}
      <div className="mt-2 flex gap-2">
        <Button size="xs" variant="outline" className="script-png" disabled={!url} onClick={async () => {
          try { const d = await png(); download(name("png"), Uint8Array.from(atob(d.slice(d.indexOf(",") + 1)), (c) => c.charCodeAt(0))) }
          catch { toast.error(t("Could not draw the picture")) }
        }}>{t("Download PNG")}</Button>
        <Button size="xs" variant="outline" className="script-html" onClick={() => download(name("html"), doc)}>{t("Download HTML")}</Button>
      </div>
    </div>
  )
}
