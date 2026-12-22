import { useEffect, useRef, useState } from "react"
import { Bot, Camera, Cookie, Copy, Ellipsis, Eraser, Pencil, Hand, History, Square, ExternalLink, Monitor, MousePointerClick, Plus, RadioTower, Send, SquareDashedMousePointer, RotateCcwSquare, RotateCw, Smartphone, SquareCode, Tablet, Trash2, X } from "lucide-react"
import { toast } from "sonner"
import { MAC } from "@/lib/platform"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { t, tn } from "@/lib/i18n"
import { withKeys } from "@/lib/shortcuts"
import { loadSettings } from "@/lib/settings"
import { invoke, openUrl } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { toastError } from "@/lib/errors"

/** A local dev server's page may load here: http or https on localhost or 127.0.0.1, never the app's own origin (dev mode).
 *  Typed words (a space, or no dot, port or "localhost") become a web search, and a bare host name gets https; both go to
 *  the system browser. */
export function localUrl(input: string): { url: string; local: boolean } | null {
  const raw = input.trim()
  if (!raw) return null
  const scheme = /^[a-z][\w+.-]*:\/\//i.test(raw), host = raw.split(/[/?#]/)[0]
  if (!scheme && (/\s/.test(raw) || !/[.:]/.test(host)) && host.toLowerCase() !== "localhost")
    return { url: "https://duckduckgo.com/?q=" + encodeURIComponent(raw), local: false }
  const loop = /^(localhost|\d{1,3}(\.\d{1,3}){3})(:\d+)?$/i.test(host)   // loopback and LAN dev servers speak plain http
  let u: URL
  try { u = new URL(scheme ? raw : (loop ? "http://" : "https://") + raw) } catch { return null }
  if (u.protocol !== "http:" && u.protocol !== "https:") return null
  const local = (u.hostname === "localhost" || u.hostname === "127.0.0.1") && u.origin !== location.origin
  return { url: u.href, local }
}

/** Hand text or files to the chat composer on screen; false when no chat took them. */
export function compose(d: { text?: string; files?: string[] }): boolean {
  const detail = { ...d, taken: false }
  dispatchEvent(new CustomEvent("practorum:compose", { detail }))
  return detail.taken
}

/** A listening dev server on this Mac (list_ports). */
export type Port = { port: number; pid: number; process: string; title: string; api?: boolean }   // api: answers with JSON, not a page

let portsAsk = { at: 0, ask: null as Promise<Port[]> | null }
/** One list_ports call for every list asking within 2.5 s (the panel button and the panel); `fresh` (focus) within 0.3 s. */
function askPorts(fresh: boolean) {
  if (!portsAsk.ask || Date.now() - portsAsk.at > (fresh ? 300 : 2500)) portsAsk = { at: Date.now(), ask: invoke<Port[]>("list_ports") }
  return portsAsk.ask!
}

/** This Mac's listening dev-server ports, asked every 3 s and on focus, only while `on` and the window has focus. */
export function usePorts(on: boolean): Port[] {
  const [ports, setPorts] = useState<Port[]>([])
  useEffect(() => {
    if (!on) return
    let dead = false
    const poll = (e?: Event) => {
      if (!document.hasFocus()) return
      askPorts(!!e).then((p) => {
        if (!dead && Array.isArray(p)) setPorts((was) => (JSON.stringify(was) === JSON.stringify(p) ? was : p))
      }, () => {})
    }
    poll()
    const t = setInterval(() => poll(), 3000)
    addEventListener("focus", poll)
    return () => { dead = true; clearInterval(t); removeEventListener("focus", poll) }
  }, [on])
  return ports
}

type Log = { level: string; text: string }
type Req = { url: string; method: string; status: number | null; type: string; ms: number }
/** A picked element, from the page's script (untrusted text, capped here); n: its number in design mode; shot: its screenshot. */
type Pick = { n: number; selector: string; text: string; html: string; styles: Record<string, string>; components: string[]; source: string; shot: string; comment: string }
/** One tab. src: what the frame loads (the proxy's address when it runs); origin: the proxy's origin, "" without it;
 *  at: the address on that origin its page last reported (in-page navigation), where an unloaded tab comes back. */
type Tab = { id: number; url: string; input: string; src: string; at: string; origin: string; target: string; pass: string; reload: number; title: string; logs: Log[]; net: Req[]; picks: Pick[]; down: string
  zoom: number; inspect: Omit<Pick, "n" | "shot" | "comment"> | null }   // zoom: 0.5 to 2; inspect: the last element picked
/** Why the dev server does not answer, by the proxy's code (preview.rs cause). */
const CAUSES: Record<string, string> = { refused: "nothing is listening on that port", timeout: "the connection timed out", unreachable: "it could not be reached" }
const LEVELS = ["log", "info", "warn", "error", "debug"]
const MAX_ROWS = 500
const DEVICES = { fill: { label: "Fill the panel", icon: Monitor, size: null }, phone: { label: "Phone · 390 × 844", icon: Smartphone, size: [390, 844] },
  tablet: { label: "Tablet · 820 × 1180", icon: Tablet, size: [820, 1180] }, desktop: { label: "Desktop · 1440 × 900", icon: Monitor, size: [1440, 900] },
  uhd: { label: "4K · 3840 × 2160", icon: Monitor, size: [3840, 2160] }, custom: { label: "Custom size", icon: Monitor, size: null } } as const
type Device = keyof typeof DEVICES
const blank = (id: number): Tab => ({ id, url: "", input: "", src: "", at: "", origin: "", target: "", pass: "", reload: 0, title: "", logs: [], net: [], picks: [], down: "", zoom: 1, inspect: null })
const str = (v: unknown, n = 4000) => String(v ?? "").slice(0, n)
const MAX_PICKS = 20
const HISTORY = "practorum.browser.history"
const DEVICE = "practorum.browser.device", PORT_NAMES = "practorum.browser.portNames"
/** A custom device side in CSS pixels: 200 to 7680 (8K wide). */
const side = (v: string | number, d: number) => { const n = Math.round(Number(v)); return Number.isFinite(n) && n > 0 ? Math.min(7680, Math.max(200, n)) : d }
const stored = <T,>(key: string, d: T): T => { try { const v = JSON.parse(localStorage.getItem(key) || "null"); return v && typeof v === "object" ? v : d } catch { return d } }
const keep = (key: string, v: unknown) => { try { localStorage.setItem(key, JSON.stringify(v)) } catch { /* private window */ } }
/** Local addresses opened in the panel, newest first, without repeats (the last 10). */
function history(): string[] {
  try { const h = JSON.parse(localStorage.getItem(HISTORY) || "[]"); return Array.isArray(h) ? h.filter((u) => typeof u === "string").slice(0, 10) : [] } catch { return [] }
}
function remember(url: string) {
  try { localStorage.setItem(HISTORY, JSON.stringify([url, ...history().filter((u) => u !== url)].slice(0, 10))) } catch { /* private window */ }
}
/** A pick message's fields, as capped text. */
function pickOf(d: Record<string, unknown>): Omit<Pick, "n" | "shot" | "comment"> {
  const st = d.styles && typeof d.styles === "object" ? Object.entries(d.styles as Record<string, unknown>) : []
  // one line each: a page's forged pick cannot lay out several lines (fake instructions) in the chat box
  const line = (v: unknown, n: number) => str(v, n * 2).replace(/\s+/g, " ").trim().slice(0, n)
  return { selector: line(d.selector, 500), text: line(d.text, 300), html: str(d.html, 2000),
    styles: Object.fromEntries(st.filter(([k, v]) => /^[a-z-]{1,40}$/.test(k) && typeof v === "string").slice(0, 30).map(([k, v]) => [k, line(v, 200)])),
    components: (Array.isArray(d.components) ? d.components : []).filter((c): c is string => typeof c === "string").slice(0, 8).map((c) => line(c, 100)),
    source: line(d.source, 300) }
}
/** A screenshot of a box of a preview frame (in the page's CSS pixels; `s`: the frame's scale), cut to the frame; "" when
 *  none of it is on screen. */
export async function frameShot(f: HTMLIFrameElement, r: { x: number; y: number; width: number; height: number }, s: number): Promise<string> {
  const fr = f.getBoundingClientRect(), z = loadSettings().zoom || 1
  const x0 = Math.max(fr.left, fr.left + r.x * s), y0 = Math.max(fr.top, fr.top + r.y * s)
  const x1 = Math.min(fr.right, fr.left + (r.x + r.width) * s), y1 = Math.min(fr.bottom, fr.top + (r.y + r.height) * s)
  if (x1 - x0 < 1 || y1 - y0 < 1) return ""
  return invoke<string>("preview_snapshot", { x: x0 * z, y: y0 * z, width: (x1 - x0) * z, height: (y1 - y0) * z }).then((p) => str(p, 1000), () => "")
}
/** The chat text for an element picked in a page (`where`: "the preview (<url>)" or a file), from its message. */
export function pickMessage(where: string, d: Record<string, unknown>): string {
  const p = pickOf(d)
  return `In ${where}, this element:\n\`${p.selector}\`${p.text ? ` "${p.text}"` : ""}${componentLine(p)}`
}
const componentLine = (p: Omit<Pick, "n" | "shot" | "comment">) =>
  p.components.length ? `\nComponent: ${p.components.map((c) => `<${c}>`).join(" in ")}${p.source ? ` (${p.source})` : ""}` : ""
/** One message for the chat with every design-mode pick: its number, note, component, styles and HTML. */
function designText(url: string, picks: Pick[]): string {
  return `In the preview (${url}), design notes on ${picks.length} element${picks.length === 1 ? "" : "s"}:\n\n` + picks.map((p) =>
    `${p.n}. \`${p.selector}\`${p.text ? ` "${p.text}"` : ""}${p.comment.trim() ? `\nNote: ${p.comment.trim()}` : ""}${componentLine(p)}`
    + (Object.keys(p.styles).length ? `\nStyles: ${Object.entries(p.styles).map(([k, v]) => `${k}: ${v}`).join("; ")}` : "")
    + (p.html ? `\nHTML:\n\`\`\`html\n${p.html.replace(/```/g, "` ` `")}\n\`\`\`` : "")).join("\n\n")
}
/** The proxy's pass for the panel's own load of a page (preview.rs): with it the page's cookies go to the dev server. */
const PASS = "__practorum_pass"
const withPass = (u: string, pass: string) => {
  if (!pass) return u
  const [a, hash = ""] = u.split(/(?=#)/)
  return a + (a.includes("?") ? "&" : "?") + PASS + "=" + pass + hash
}
const host = (x: Tab) => x.title || (x.url ? new URL(x.url).host : t("New tab"))

/** A small preview browser for local dev servers, with tabs, device sizes, an element picker, a screenshot
 *  and a console and request list. The page loads through the core's preview proxy, which adds a script
 *  that reports to this panel by postMessage; any other address opens in the system browser. */
/** A request from the agent's browser tools (practorum/browser_mcp.py), as the core checked it. */
type AgentReq = { id: string; tool: string; args: { url?: string; ref?: string; text?: string; index?: number }; turn?: number }
type AgentAnswer = { ok: boolean; text: string; stop?: boolean }
const AGENT_WAIT = 10000
const APP_LINK_WAIT = 700   // ms the "Open in <app>" button waits after its bar changed

/** The picked element: selector, components, a box model and its computed styles (from the page's script: text only). */
function Inspect({ p }: { p: Omit<Pick, "n" | "shot" | "comment"> }) {
  const st = p.styles, box = (k: string) => st[k] || "0px"
  return (
    <div id="browser-inspect" className="space-y-2 p-2">
      <p className="break-all text-foreground">{p.selector}</p>
      {p.components.length > 0 && <p className="text-muted-foreground">{p.components.map((c) => `<${c}>`).join(" in ")}{p.source ? ` (${p.source})` : ""}</p>}
      <div className="inline-block border border-dashed border-warning/60 p-1.5 text-center text-micro text-muted-foreground">
        <span>{t("margin")} {box("margin")}</span>
        <div className="border border-foreground/40 p-1.5"><span>{t("border")} {st.border || "none"}</span>
          <div className="border border-dashed border-brand/60 p-1.5"><span>{t("padding")} {box("padding")}</span>
            <div className="bg-muted px-3 py-1 text-foreground">{st.width || "auto"} × {st.height || "auto"}</div></div></div>
      </div>
      <table className="w-full"><tbody>
        {Object.entries(st).map(([k, v]) => <tr key={k} className="border-b"><td className="pr-3 align-top text-muted-foreground">{k}</td><td className="break-all">{v}</td></tr>)}
      </tbody></table>
    </div>
  )
}

let dialogsOn = false   // page alert/confirm/prompt (dialogs.rs): turned on once per app session
let hooked = false      // and the camera and microphone question: until it is in, no frame may ask (wry would grant all)

export function BrowserPanel({ suggested, goto, agentGo, visible = true, chat }: { suggested: string; goto?: { url: string; n: number }
  agentGo?: { url: string; n: number }; visible?: boolean; chat?: string }) {
  const [tabs, setTabs] = useState<Tab[]>([blank(1)]), [active, setActive] = useState(1)
  const [device, setDevice] = useState<Device>(() => { const d = stored<{ device?: string }>(DEVICE, {}).device; return d && d in DEVICES ? d as Device : "fill" })
  const [turned, setTurned] = useState(false)
  // the Custom size as typed (its sides clamped when used and kept), and the names given to ports (by port)
  const [custom, setCustom] = useState(() => { const c = stored<{ custom?: { w: number; h: number } }>(DEVICE, {}).custom; return { w: String(side(c?.w ?? 1280, 1280)), h: String(side(c?.h ?? 800, 800)) } })
  const setSide = (k: "w" | "h", v: string) => { const c = { ...custom, [k]: v }; setCustom(c); keep(DEVICE, { device, custom: { w: side(c.w, 1280), h: side(c.h, 800) } }) }
  const pickDevice = (d: Device) => { setDevice(d); keep(DEVICE, { device: d, custom: { w: side(custom.w, 1280), h: side(custom.h, 800) } }) }   // kept for next time
  const [names, setNames] = useState<Record<string, string>>(() => stored(PORT_NAMES, {})), [renaming, setRenaming] = useState<number | null>(null)
  const rename = (port: number, name: string) => {
    const n = { ...names }; if (name.trim()) n[port] = name.trim().slice(0, 60); else delete n[port]
    setNames(n); keep(PORT_NAMES, n); setRenaming(null)
  }
  const [tools, setTools] = useState(false), [toolTab, setToolTab] = useState("console")
  const [picking, setPicking] = useState<number | null>(null), [designing, setDesigning] = useState<number | null>(null)
  const [stage, setStage] = useState({ w: 0, h: 0 })
  // ports: the list is open; seen: ports the user has looked at; shown: what was seen when the list opened
  const ports = usePorts(visible), [portsOpen, setPortsOpen] = useState(false)
  const [seen, setSeen] = useState<Set<number>>(new Set()), [shown, setShown] = useState<Set<number>>(new Set())
  const fresh = ports.some((p) => !seen.has(p.port))
  if (portsOpen && fresh) setSeen(new Set([...seen, ...ports.map((p) => p.port)]))
  const togglePorts = () => { if (!portsOpen) setShown(new Set(seen)); setPortsOpen(!portsOpen) }
  const copyPort = (port: number) => navigator.clipboard.writeText(`http://localhost:${port}/`)
    .then(() => toast.success(t("Copied the address")), () => toast.error(t("Could not copy")))
  const frames = useRef<Record<number, HTMLIFrameElement | null>>({}), stageRef = useRef<HTMLDivElement>(null)
  // agentId: the tab the agent's browser tools use; waits: answers the agent's requests wait for (by request id, "page:<tab>")
  const [agentId, setAgentId] = useState<number | null>(null)
  // popup: a page asked to open another site (url) or something that is not a web address (""); opened only on the user's click
  // app: a link to another app, and the app macOS would open it in (app_links.rs)
  // at: when the bar last changed (its button waits a moment, so a page cannot swap the link under the user's click)
  const [popup, setPopup] = useState<{ url: string; app?: string; at?: number } | null>(null), lastOpen = useRef(0), linkAsk = useRef(0), nextLink = useRef(""), linkTimer = useRef(0)
  const [, tick] = useState(0)
  useEffect(() => { if (!popup?.at) return; const w = setTimeout(() => tick((n) => n + 1), APP_LINK_WAIT); return () => clearTimeout(w) }, [popup?.at])
  // ⌘F in the panel: the query goes to the page's script, which highlights the matches and gives back the counts
  const [finding, setFinding] = useState(false), [fq, setFq] = useState(""), [found, setFound] = useState({ total: 0, at: 0 })
  const [closed, setClosed] = useState<{ url: string; title: string }[]>([])   // recently closed tabs, newest first (10)
  // agentLive: the agent acted in the last 10 s (its bar shows); control: who drives the agent's tab; stopTurn: the agent turn Stop ended
  const [agentLive, setAgentLive] = useState(false), [control, setControl] = useState<"agent" | "user">("agent")
  const liveTimer = useRef(0), lastTurn = useRef(0), stopTurn = useRef<number | null>(null)
  const waits = useRef<Record<string, (d: { ok?: boolean; text?: string; url?: string; title?: string }) => void>>({})
  const live = useRef({ tabs, picking, designing, scale: 1, active, agentId, agentLive, control, loaded: new Set<number>() })
  const tab = tabs.find((t) => t.id === active) || tabs[0]
  // the tabs last shown, newest first: only the five newest keep a live frame; the others keep their address and logs
  const [recent, setRecent] = useState<number[]>([])
  if (recent[0] !== tab.id) setRecent([tab.id, ...recent.filter((id) => id !== tab.id && tabs.some((x) => x.id === id))])
  const loaded = new Set(recent.slice(0, 5))
  const stale = tabs.find((x) => !loaded.has(x.id) && x.at && withPass(x.at, x.pass) !== x.src)   // its frame is gone: it loads where its page was
  if (stale) setTabs((ts) => ts.map((x) => (x.id === stale.id ? { ...x, src: withPass(x.at, x.pass) } : x)))
  const change = (id: number, f: (t: Tab) => Partial<Tab>) => setTabs((ts) => ts.map((t) => (t.id === id ? { ...t, ...f(t) } : t)))

  const [asks, setAsks] = useState(hooked)
  useEffect(() => {
    if (!dialogsOn) { dialogsOn = true; invoke("page_dialogs").then(() => { hooked = true; setAsks(true) }, () => {}) }
    else if (hooked) setAsks(true)
  }, [])
  useEffect(() => {
    const el = stageRef.current
    if (!el) return
    const ro = new ResizeObserver(() => setStage({ w: el.clientWidth, h: el.clientHeight }))
    ro.observe(el); return () => ro.disconnect()
  }, [])

  // what the page's script reports; only from a tab's own frame and proxy origin, and all of it as text
  useEffect(() => {
    const h = (e: MessageEvent) => {
      const d = e.data
      if (!d || typeof d !== "object" || d.practorumPreview !== 1) return
      const tb = live.current.tabs.find((x) => x.origin && e.origin === x.origin && frames.current[x.id]?.contentWindow === e.source)
      if (!tb) return
      if (d.kind === "console") {
        const log = { level: LEVELS.includes(d.level) ? d.level : "log", text: str(d.text) }
        change(tb.id, (x) => ({ logs: [...x.logs, log].slice(-MAX_ROWS) }))
      } else if (d.kind === "network") {
        const req = { url: str(d.url, 2000), method: str(d.method || "GET", 10), status: Number.isFinite(d.status) ? Number(d.status) : null, type: str(d.type, 30), ms: Number(d.ms) || 0 }
        change(tb.id, (x) => ({ net: [...x.net, req].slice(-MAX_ROWS) }))
      } else if (d.kind === "page") {
        const u = str(d.url, 2000), url = u.startsWith(tb.origin + "/") ? tb.target + u.slice(tb.origin.length) : tb.url
        const down = typeof d.down === "string" && CAUSES[d.down] ? d.down : ""
        const typing = document.activeElement?.id === "browser-url"   // an address half typed stays when the page has loaded
        change(tb.id, (x) => ({ url, input: typing && x.input !== x.url ? x.input : url, at: u.startsWith(tb.origin + "/") ? u : "", title: down ? t("Dev server not answering") : str(d.title, 200), down }))
        waits.current["page:" + tb.id]?.({ url, title: str(d.title, 200) })
      } else if (d.kind === "open") {  // a pop-up or a link to a new window
        const u = str(d.url, 2000), r = localUrl(u.startsWith(tb.origin + "/") ? tb.target + u.slice(tb.origin.length) : u)
        if (!r && /^[a-z][\w+.-]*:/i.test(u)) {   // only the newest link's answer shows
          // each ask starts osascript: at most one a second, the newest link of a burst asked after the gap
          const ask = (url: string) => {
            lastOpen.current = Date.now()
            const n = ++linkAsk.current
            invoke<string>("app_for_link", { url }).then((app) => n === linkAsk.current && setPopup({ url, app, at: Date.now() }),
              () => n === linkAsk.current && setPopup({ url: "", at: Date.now() }))
          }
          const wait = 1000 - (Date.now() - lastOpen.current)
          nextLink.current = u
          if (wait <= 0) ask(u)
          else if (!linkTimer.current) linkTimer.current = window.setTimeout(() => { linkTimer.current = 0; ask(nextLink.current) }, wait)
        }
        else if (!r?.local) setPopup({ url: r ? r.url : "" })
        else if (Date.now() - lastOpen.current > 1000 && live.current.tabs.length < 12) { lastOpen.current = Date.now(); openTab.current(r.url) }  // a page cannot flood the panel
      } else if (d.kind === "key" && tb.id === live.current.active) {   // a panel shortcut pressed inside the page
        shortcutRef.current(str(d.key, 5), d.shift === true)
      } else if (d.kind === "find-result" && tb.id === live.current.active) {
        const total = Math.max(0, Math.min(1000, Number(d.total) || 0))
        setFound({ total, at: Math.max(0, Math.min(total - 1, Number(d.at) || 0)) })
      } else if (d.kind === "user-input" && tb.id === live.current.agentId && live.current.agentLive) {  // the user's hand in the page
        setControl("user")
      } else if (d.kind === "agent-result" && tb.id === live.current.agentId && waits.current[str(d.rid, 20)]) {
        waits.current[str(d.rid, 20)]({ ok: d.ok === true, text: str(d.text, 16384) })
      } else if (d.kind === "pick" && live.current.designing === tb.id && Number.isInteger(d.n)) {  // design mode: collect it
        const n = Number(d.n), r = d.rect
        if (tb.picks.length >= MAX_PICKS || tb.picks.some((p) => p.n === n)) return
        // the shot first: the pick's row in the Design notes moves the frame down, so a shot taken after it is cut too high
        const shot = r && [r.x, r.y, r.width, r.height].every(Number.isFinite) ? shotOf(tb.id, r) : Promise.resolve("")
        shot.then((shot) => {
          change(tb.id, (x) => ({ picks: [...x.picks, { ...pickOf(d), n, shot, comment: "" }], inspect: pickOf(d) }))
          post(tb, "pick-shown", { n })   // the number goes on the element once its screenshot is taken
        })
      } else if (d.kind === "pick" && live.current.picking === tb.id) {  // only the one pick the user asked for
        setPicking(null)
        change(tb.id, () => ({ inspect: pickOf(d) }))
        const text = pickMessage(`the preview (${tb.url})`, d)
        if (compose({ text })) toast.success(t("Added the element to the message"))
        else navigator.clipboard.writeText(text).then(() => toast(t("Copied the element"), { description: t("Open a chat to send it") }), () => toast.error(t("Could not copy")))
      } else if (d.kind === "pick-cancel") {
        if (live.current.picking === tb.id) setPicking(null)
        if (live.current.designing === tb.id) setDesigning(null)
      }
    }
    addEventListener("message", h); return () => removeEventListener("message", h)
  }, [])

  // a link in a reply asked for this page: open it in the tab on screen
  useEffect(() => { if (goto) go(goto.url) }, [goto?.n])  // eslint-disable-line react-hooks/exhaustive-deps
  // a dev server the agent's shell started: its tab (the one on screen when blank, else a new one), linked to the agent
  useEffect(() => {
    if (!agentGo) return
    const s = live.current, cur = s.tabs.find((x) => x.id === (s.agentId ?? s.active))
    const id = cur && (!cur.src || cur.id === s.agentId) ? cur.id : newTab()
    setActive(id); setAgentId(id); live.current.agentId = id
    go(agentGo.url, id)
  }, [agentGo?.n])  // eslint-disable-line react-hooks/exhaustive-deps
  const post = (t: Tab, kind: string, more?: object) => frames.current[t.id]?.contentWindow?.postMessage({ practorumPreview: 1, kind, ...more }, t.origin)
  /** A screenshot of a picked element's box (frame CSS pixels), cut to the frame; "" when none is on screen. */
  const shotOf = async (id: number, r: { x: number; y: number; width: number; height: number }) => {
    const f = frames.current[id]
    return f ? frameShot(f, r, live.current.scale) : ""
  }
  /** Show `to` in a tab (the one on screen by default); gives the tab's proxy origin, "" without one. */
  const go = async (to: string, id = tab.id): Promise<string> => {
    const r = localUrl(to)
    if (!r) { toast.error(t("Not a web address")); return "" }
    if (!r.local) { openUrl(r.url); toast(t("Opened in your browser"), { description: r.url }); return "" }
    change(id, () => ({ url: r.url, input: r.url }))
    remember(r.url)
    const proxied = await invoke<string | null>("preview_proxy", { target: r.url }).catch(() => null)
    const origin = proxied ? new URL(proxied).origin : ""
    change(id, (t) => ({ src: proxied || r.url, at: "", origin, target: new URL(r.url).origin, pass: proxied ? new URL(proxied).searchParams.get(PASS) || "" : "", reload: t.reload + 1, title: "", logs: [], net: [], down: "" }))
    if (picking === id) setPicking(null)
    if (designing === id) setDesigning(null)
    return origin
  }
  const newTab = () => { const id = Math.max(...tabs.map((t) => t.id)) + 1; setTabs([...tabs, blank(id)]); setActive(id); return id }
  const openTab = useRef((_: string) => {}); openTab.current = (url: string) => { const id = newTab(); go(url, id) }
  /** Reopen the i-th recently closed tab (newest first) on its address; gives the new tab's id. */
  const reopen = (i = 0) => {
    const c = closed[i]
    if (!c) return null
    setClosed(closed.filter((_, j) => j !== i))
    const id = newTab(); go(c.url, id)
    return id
  }
  const closeTab = (id: number) => {
    const i = tabs.findIndex((t) => t.id === id), rest = tabs.filter((t) => t.id !== id), was = tabs[i]
    if (was?.url) setClosed((c) => [{ url: was.url, title: was.title }, ...c].slice(0, 10))
    if (picking === id) setPicking(null)
    if (designing === id) setDesigning(null)
    if (agentId === id) setAgentId(null)
    if (!rest.length) { const n = blank(id + 1); setTabs([n]); setActive(n.id); return }
    setTabs(rest); if (active === id) setActive(rest[Math.max(0, i - 1)].id)
  }
  /** Wait for an answer the page sends (by key), at most ms; null when none came. */
  const wait = <T,>(key: string, ms: number, start?: () => void) => new Promise<T | null>((res) => {
    const done = (v: T | null) => { clearTimeout(timer); delete waits.current[key]; res(v) }
    const timer = setTimeout(() => done(null), ms)
    waits.current[key] = done as (d: unknown) => void
    start?.()
  })
  /** Run one of the agent's requests in its own tab of this panel; the answer goes back to the agent as text. */
  const runAgent = async (r: AgentReq): Promise<AgentAnswer> => {
    const s = live.current, turn = Number(r.turn) || 0
    lastTurn.current = turn
    if (stopTurn.current === turn) return { ok: false, stop: true, text: "The user stopped the agent in the Browser panel for this turn." }
    if (r.tool === "list_tabs") {
      const row = (x: { url: string; title: string }, i: number) => `${i + 1}. ${x.url}${x.title ? ` "${x.title}"` : ""}`
      return { ok: true, text: "Open tabs:\n" + (s.tabs.filter((x) => x.url).map((x, i) => row(x, i) + (x.id === s.agentId ? " (your tab)" : "")).join("\n") || "(none)")
        + "\nRecently closed:\n" + (closed.map(row).join("\n") || "(none)") }
    }
    if (s.control === "user") return { ok: false, text: "The user took control of the Browser panel. Wait, or ask the user to hand it back." }
    if (r.tool === "reopen") {
      const c = closed[(r.args.index || 0) - 1], id = reopen((r.args.index || 0) - 1)
      if (id === null || !c) return { ok: false, text: "No recently closed tab has that number: call list_tabs." }
      setAgentId(id); live.current.agentId = id
      return { ok: true, text: `Reopened ${c.url} as your tab.` }
    }
    window.clearTimeout(liveTimer.current)
    setAgentLive(true); live.current.agentLive = true
    let tb = s.tabs.find((x) => x.id === s.agentId)
    if (!tb) {  // its first request: the tab on screen when it is blank, else a new tab
      const cur = s.tabs.find((x) => x.id === s.active)
      tb = cur && !cur.src ? cur : blank(Math.max(...s.tabs.map((x) => x.id)) + 1)
      if (tb !== cur) { const n = tb; setTabs((ts) => [...ts, n]) }
      setAgentId(tb.id); live.current.agentId = tb.id
    }
    const id = tb.id
    setActive(id)
    if (s.picking === id || s.designing === id) stopPicks()
    if (r.tool === "navigate") {
      const u = localUrl(r.args.url || "")
      if (!u?.local) return { ok: false, text: "Only local dev-server pages open in the panel." }
      const loaded = wait<{ url: string; title: string }>("page:" + id, 15000)
      if (!(await go(u.url, id))) { waits.current["page:" + id]?.({}); return { ok: false, text: "The preview proxy did not start, so the panel cannot show this page to the agent." } }
      const p = await loaded
      return p?.url ? { ok: true, text: `Loaded ${p.url}${p.title ? `: ${p.title}` : ""}` } : { ok: false, text: "The page did not finish loading in 15 seconds." }
    }
    if (!tb.src) return { ok: false, text: "No page is open in the agent's tab: navigate first." }
    if (r.tool === "console") return { ok: true, text: tb.logs.slice(-100).map((l) => `${l.level}: ${l.text}`).join("\n") || "(no console lines)" }
    if (r.tool === "requests") return { ok: true, text: tb.net.slice(-100).map((q) => `${q.method} ${q.status ?? "-"} ${q.url} (${q.type}, ${q.ms} ms)`).join("\n") || "(no requests)" }
    if (!tb.origin) return { ok: false, text: "The preview proxy did not start, so the panel cannot reach this page." }
    const t0 = tb
    if (!s.loaded.has(id)) await wait("page:" + id, 15000)   // an unloaded tab loads again once shown: its page answers after that
    const got = await wait<{ ok: boolean; text: string }>(r.id, AGENT_WAIT, () => post(t0, "agent", { rid: r.id, op: r.tool, ref: r.args.ref, text: r.args.text }))
    if (!got) return { ok: false, text: "The page did not answer (it may be loading or busy)." }
    return r.tool === "snapshot" ? { ok: true, text: `Page ${t0.url}${t0.title ? ` "${t0.title}"` : ""}\n${got.text}` } : got
  }
  const agentRun = useRef(runAgent); agentRun.current = runAgent
  const shortcutRef = useRef<(key: string, shift: boolean) => boolean>(() => false)
  // while this chat's panel shows: the agent may use it (browser.on), and its requests are taken and answered in order
  useEffect(() => {
    if (!chat || !visible) return
    invoke("browser_panel", { chat, open: true }).catch(() => {})
    let dead = false, busy = false
    const tick = async () => {
      if (busy) return
      busy = true
      try {
        const reqs = await invoke<AgentReq[]>("take_browser_requests", { chat }).catch(() => [])
        for (const r of Array.isArray(reqs) ? reqs : []) {
          const a = dead ? { ok: false, text: "The Browser panel closed." } : await agentRun.current(r).catch((e) => ({ ok: false, text: String(e).slice(0, 300) }))
          await invoke("answer_browser_request", { chat, id: r.id, ok: a.ok, text: a.text, stop: !!(a as AgentAnswer).stop }).catch(() => {})
          liveTimer.current = window.setTimeout(() => setAgentLive(false), 10000)
        }
      } finally { busy = false }
    }
    const timer = setInterval(tick, 500)
    return () => { dead = true; clearInterval(timer); invoke("browser_panel", { chat, open: false }).catch(() => {}) }
  }, [chat, visible])

  // the single picker and design mode share the page's picker: starting one stops whatever ran
  const stopPicks = () => {
    for (const id of [picking, designing]) { const was = tabs.find((t) => t.id === id); if (was) post(was, "pick-stop") }
    setPicking(null); setDesigning(null)
  }
  const pick = () => {
    const on = picking === tab.id
    stopPicks()
    if (!on) { post(tab, "pick-start"); setPicking(tab.id) }
  }
  const design = () => {
    const on = designing === tab.id
    stopPicks()
    if (!on) { post(tab, "pick-start", { multi: 1 }); setDesigning(tab.id) }
  }
  const unpick = (n: number) => { post(tab, "pick-remove", { n }); change(tab.id, (x) => ({ picks: x.picks.filter((p) => p.n !== n) })) }
  const sendPicks = () => {
    const text = designText(tab.url, tab.picks), files = tab.picks.map((p) => p.shot).filter(Boolean)
    if (compose({ text, files })) {
      toast.success(t("Added the design notes to the message"))
      if (designing === tab.id) stopPicks()
      change(tab.id, () => ({ picks: [] }))
    } else navigator.clipboard.writeText(text).then(() => toast(t("Copied the design notes"), { description: t("Open a chat to send them") }), () => toast.error(t("Could not copy")))
  }
  /** Every loopback preview's cookies and site data (cookies ignore ports), then the tab loads again (preview.rs). */
  const clearData = () => invoke("preview_clear_data").then(() => {
    change(tab.id, (x) => ({ reload: x.reload + 1, logs: [], net: [] }))
    toast.success(MAC ? t("Cleared the preview's cookies and site data") : t("Cleared the preview's cookies"))
  }, (e) => toastError(e, t("Could not clear the data")))
  /** One site's cookies from Chrome or Safari (cookie_import.rs: the core asks the user first, naming the site), then the tab loads again. */
  const importCookies = (browser: "chrome" | "safari") => {
    const site = new URL(tab.target).hostname, id = tab.id
    invoke<number>("preview_import_cookies", { browser, site }).then((n) => {
      toast.success(tn(n, "Imported {n} cookie for {site}", "Imported {n} cookies for {site}", { site }))
      change(id, (x) => ({ reload: x.reload + 1, logs: [], net: [] }))
    }, (e) => { if (!/did not agree/.test(String(e))) toastError(e, t("Could not import the cookies")) })
  }
  const shoot = async () => {
    const f = frames.current[tab.id]
    if (!f) return
    const r = f.getBoundingClientRect(), z = loadSettings().zoom || 1
    try {
      const path = await invoke<string>("preview_snapshot", { x: r.left * z, y: r.top * z, width: r.width * z, height: r.height * z })
      if (!path) throw "no picture"
      if (compose({ files: [path] })) toast.success(t("Attached the screenshot to the message"))
      else toast(t("Saved the screenshot"), { description: path })
    } catch (e) { toastError(e, t("Could not take the screenshot")) }
  }

  const dev = DEVICES[device], base = device === "custom" ? [side(custom.w, 1280), side(custom.h, 800)] : dev.size
  const size = base ? (turned ? [base[1], base[0]] : [...base]) : null
  const scale = size && stage.w && stage.h ? Math.min(1, stage.w / size[0], stage.h / size[1]) : 1
  const helper = !!tab.origin, DevIcon = dev.icon
  live.current = { tabs, picking, designing, scale: (size ? scale : 1) * tab.zoom, active, agentId, agentLive, control, loaded }
  const zoomBy = (d: number) => change(tab.id, (x) => ({ zoom: d ? Math.min(2, Math.max(0.5, Math.round(x.zoom * 10 + d) / 10)) : 1 }))
  /** The panel's own shortcuts (⌘⇧T, ⌘F, ⌘+ ⌘- ⌘0), from its controls or from the page; true when one ran. */
  const shortcut = (key: string, shift: boolean) => {
    const k = key.toLowerCase(), z = { "=": 1, "+": 1, "-": -1, "0": 0 }[k]   // page zoom, like a browser
    if (shift && k === "t") reopen()
    else if (!shift && k === "f") setFinding(true)
    else if (z !== undefined) zoomBy(z)
    else return false
    return true
  }
  shortcutRef.current = shortcut
  const agentBar = tab.id === agentId && (agentLive || control === "user")
  const stopAgent = () => { stopTurn.current = lastTurn.current; setControl("agent"); setAgentLive(false) }

  return (
    <div id="browser" className="flex h-full flex-col" onKeyDown={(e) => {
      if (e.metaKey && !e.altKey && !e.ctrlKey && shortcut(e.key, e.shiftKey)) { e.preventDefault(); e.stopPropagation() }
    }}>
      <div role="group" aria-label={t("Browser tabs")} className="flex h-7 shrink-0 items-center gap-0.5 overflow-x-auto border-b px-1">
        {tabs.map((tb, i) => (
          <div key={tb.id} data-agent={tb.id === agentId} data-loaded={!tb.src || loaded.has(tb.id)} className={cn("browser-tab flex h-6 max-w-40 items-center rounded-md text-xs", tb.id === active ? "bg-muted text-foreground" : "text-muted-foreground")}>
            {tb.id === agentId && <Bot aria-label={t("The agent's tab")} className="ml-1.5 size-3 shrink-0 text-brand" />}
            <button aria-pressed={tb.id === active} title={tb.src && !loaded.has(tb.id) ? t("{url} (not loaded: it reloads when shown, and the page's state is lost)", { url: tb.url }) : tb.url || t("New tab")} className="truncate px-2"
              onClick={() => setActive(tb.id)}
              onKeyDown={(e) => { const d = { ArrowLeft: -1, ArrowRight: 1 }[e.key]; if (d) { e.preventDefault(); setActive(tabs[(i + d + tabs.length) % tabs.length].id) } }}>
              {host(tb)}
            </button>
            <Button size="icon-xs" variant="ghost" aria-label={t("Close tab {n}", { n: i + 1 })} className="browser-tab-close size-5" onClick={() => closeTab(tb.id)}><X /></Button>
          </div>
        ))}
        <DropdownMenu>
          <DropdownMenuTrigger render={<Button id="browser-closed" size="icon-xs" variant="ghost" disabled={!closed.length} aria-label={t("Recently closed tabs (⌘⇧T)")} title={t("Recently closed tabs (⌘⇧T)")}><History /></Button>} />
          <DropdownMenuContent align="start" className="w-72">
            <DropdownMenuGroup>
              <DropdownMenuLabel>{t("Recently closed")}</DropdownMenuLabel>
              {closed.map((c, i) => (
                <DropdownMenuItem key={i} data-closed={c.url} onClick={() => reopen(i)}>
                  <span className="truncate">{c.title || c.url}</span>
                </DropdownMenuItem>
              ))}
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
        <Button id="browser-new-tab" size="icon-xs" variant="ghost" aria-label={t("New tab")} title={t("New tab")} onClick={newTab}><Plus /></Button>
      </div>
      <form className="flex shrink-0 items-center gap-1 border-b p-1.5" onSubmit={(e) => { e.preventDefault(); go(tab.input) }}>
        <Button type="button" size="icon-sm" variant="ghost" aria-label={t("Reload")} title={t("Reload")} disabled={!tab.src} onClick={() => change(tab.id, (t) => ({ reload: t.reload + 1, logs: [], net: [] }))}><RotateCw /></Button>
        <Input id="browser-url" value={tab.input} onChange={(e) => { const v = e.target.value; change(tab.id, () => ({ input: v })) }} placeholder="localhost:5173" aria-label={t("Address")}
          spellCheck={false} autoCapitalize="off" autoCorrect="off" className="h-7 min-w-0 font-mono text-xs md:text-xs" />
        <DropdownMenu>
          <DropdownMenuTrigger render={<Button id="browser-device" type="button" size="icon-sm" variant="ghost" aria-label={t("Device size: {label}", { label: t(dev.label) })} title={t("Device size: {label}", { label: t(dev.label) })}><DevIcon /></Button>} />
          <DropdownMenuContent align="end" className="w-52">
            <DropdownMenuGroup>
              <DropdownMenuLabel>{t("Device size")}</DropdownMenuLabel>
              <DropdownMenuRadioGroup value={device} onValueChange={(v) => pickDevice(v as Device)}>
                {(Object.keys(DEVICES) as Device[]).map((k) => <DropdownMenuRadioItem key={k} value={k} data-device={k}>{t(DEVICES[k].label)}</DropdownMenuRadioItem>)}
              </DropdownMenuRadioGroup>
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
        {device === "custom" && (
          <span className="flex shrink-0 items-center gap-0.5 text-xs text-muted-foreground">
            <Input id="device-w" type="number" min={200} max={7680} value={custom.w} onChange={(e) => setSide("w", e.target.value)} aria-label={t("Width")} className="h-7 w-16 px-1 text-xs md:text-xs" />
            ×
            <Input id="device-h" type="number" min={200} max={7680} value={custom.h} onChange={(e) => setSide("h", e.target.value)} aria-label={t("Height")} className="h-7 w-16 px-1 text-xs md:text-xs" />
          </span>
        )}
        <Button id="browser-rotate" type="button" size="icon-sm" variant="ghost" aria-label={t("Rotate")} title={t("Rotate")} aria-pressed={turned} disabled={!size}
          className="aria-pressed:bg-muted" onClick={() => setTurned(!turned)}><RotateCcwSquare /></Button>
        <Button id="browser-pick" type="button" size="icon-sm" variant="ghost" aria-label={t("Pick an element for the chat")} aria-pressed={picking === tab.id}
          title={helper ? t("Pick an element for the chat (Esc in the page cancels)") : t("Picking needs the preview proxy")} disabled={!helper}
          className="aria-pressed:bg-muted aria-pressed:text-brand" onClick={pick}><MousePointerClick /></Button>
        <Button id="browser-design" type="button" size="icon-sm" variant="ghost" aria-label={t("Design mode: pick several elements and note each")} aria-pressed={designing === tab.id}
          title={helper ? t("Design mode: pick several elements and note each (Esc in the page stops)") : t("Picking needs the preview proxy")} disabled={!helper}
          className="aria-pressed:bg-muted aria-pressed:text-brand" onClick={design}><SquareDashedMousePointer /></Button>
        {MAC && <Button id="browser-shot" type="button" size="icon-sm" variant="ghost" aria-label={t("Screenshot for the chat")} title={t("Screenshot for the chat")} disabled={!tab.src} onClick={shoot}><Camera /></Button>}
        {tab.zoom !== 1 && <Button id="browser-zoom" type="button" size="xs" variant="ghost" className="tabular-nums" title={withKeys(t("Actual size"), "zoom-reset")} onClick={() => zoomBy(0)}>{Math.round(tab.zoom * 100)}%</Button>}
        <Button id="browser-ports" type="button" size="sm" variant="ghost" aria-label={t("Ports on this Mac: {n}", { n: ports.length })} title={t("Ports on this Mac")}
          aria-expanded={portsOpen} data-fresh={!portsOpen && fresh} className="relative h-7 gap-1 px-1.5 text-xs aria-expanded:bg-muted" onClick={togglePorts}>
          <RadioTower />{ports.length}
          {!portsOpen && fresh && <span aria-hidden className="absolute top-1 right-0.5 size-1.5 rounded-full bg-brand" />}
        </Button>
        <Button id="browser-devtools" type="button" size="icon-sm" variant="ghost" aria-label={t("Developer tools")} title={t("Developer tools")} aria-pressed={tools}
          className="aria-pressed:bg-muted" onClick={() => setTools(!tools)}><SquareCode /></Button>
        <Button type="button" size="icon-sm" variant="ghost" aria-label={t("Open in your browser")} title={t("Open in your browser")} disabled={!tab.url} onClick={() => openUrl(tab.url)}><ExternalLink /></Button>
        <DropdownMenu>
          <DropdownMenuTrigger render={<Button id="browser-more" type="button" size="icon-sm" variant="ghost" aria-label={t("More")} title={t("More")}><Ellipsis /></Button>} />
          <DropdownMenuContent align="end" className="w-60">
            <DropdownMenuItem data-act="clear-data" onClick={clearData}><Eraser />{MAC ? t("Clear cookies and site data") : t("Clear cookies")}</DropdownMenuItem>
            {MAC && <DropdownMenuItem data-act="import-chrome" disabled={!tab.origin} onClick={() => importCookies("chrome")}><Cookie />{t("Import cookies from Chrome…")}</DropdownMenuItem>}
            {MAC && <DropdownMenuItem data-act="import-safari" disabled={!tab.origin} onClick={() => importCookies("safari")}><Cookie />{t("Import cookies from Safari…")}</DropdownMenuItem>}
          </DropdownMenuContent>
        </DropdownMenu>
      </form>
      {portsOpen && (
        <section id="browser-ports-list" aria-label={t("Ports on this Mac")} className="max-h-48 shrink-0 overflow-auto border-b text-xs">
          {ports.length ? [...ports.filter((p) => !p.api), ...ports.filter((p) => p.api)].map((p, i, all) => (<div key={p.port}>
            {p.api && !all[i - 1]?.api && <p id="ports-apis" className="border-t px-2 pt-1.5 pb-0.5 font-medium text-muted-foreground">{t("APIs on this Mac")}</p>}
            <div className="port-row flex items-center gap-2 px-2 py-1" data-port={p.port} data-fresh={!shown.has(p.port)}>
              <span aria-hidden className={cn("size-1.5 shrink-0 rounded-full", shown.has(p.port) ? "bg-transparent" : "bg-brand")} />
              {!shown.has(p.port) && <span className="sr-only">{t("New")}</span>}
              <span className="font-mono">:{p.port}</span>
              <span className="text-muted-foreground">{p.process}</span>
              {renaming === p.port
                ? <Input autoFocus defaultValue={names[p.port] || ""} placeholder={p.title || p.process} aria-label={t("Name of port {port}", { port: p.port })} className="h-6 min-w-0 flex-1 text-xs md:text-xs"
                    onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); rename(p.port, e.currentTarget.value) } else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setRenaming(null) } }}
                    onBlur={(e) => { if (renaming === p.port) rename(p.port, e.currentTarget.value) }} />
                : <span className="min-w-0 flex-1 truncate" title={p.title}>{names[p.port] || (p.api ? t("API (not a page)") : p.title)}</span>}
              <Button size="icon-xs" variant="ghost" className="port-rename" aria-label={t("Rename port {port}", { port: p.port })} title={t("Rename")} onClick={() => setRenaming(p.port)}><Pencil /></Button>
              <Button size="xs" variant="ghost" className="port-open" onClick={() => { setPortsOpen(false); go(`http://localhost:${p.port}/`) }}>{t("Open in panel")}</Button>
              <Button size="icon-xs" variant="ghost" className="port-copy" aria-label={t("Copy address of port {port}", { port: p.port })} title={t("Copy address")} onClick={() => copyPort(p.port)}><Copy /></Button>
            </div>
          </div>)) : <p className="p-2 text-muted-foreground">{t("No dev server is listening on this Mac.")}</p>}
        </section>
      )}
      {tab.picks.length > 0 && (
        <section id="browser-picks" aria-label={t("Design notes")} className="max-h-56 shrink-0 overflow-auto border-b text-xs">
          <div className="flex items-center gap-1 px-2 py-1">
            <span className="font-medium">{t("Design notes")}</span>
            <span className="ml-auto" />
            <Button id="picks-clear" size="xs" variant="ghost" onClick={() => { for (const p of tab.picks) post(tab, "pick-remove", { n: p.n }); change(tab.id, () => ({ picks: [] })) }}>{t("Clear")}</Button>
            <Button id="picks-send" size="xs" onClick={sendPicks}><Send />{t("Send to chat")}</Button>
          </div>
          {tab.picks.map((p) => (
            <div key={p.n} className="pick-row flex items-center gap-1.5 px-2 py-1" data-n={p.n}>
              <span className="flex size-4.5 shrink-0 items-center justify-center rounded-full bg-brand text-micro font-semibold text-background">{p.n}</span>
              <span className="max-w-[40%] shrink-0 truncate font-mono" title={p.selector}>{p.components[0] ? `<${p.components[0]}>` : p.selector}</span>
              <Input className="pick-comment h-6 min-w-0 flex-1 text-xs md:text-xs" value={p.comment} placeholder={t("What should change here?")}
                aria-label={t("Note on element {n}", { n: p.n })} onChange={(e) => { const v = e.target.value; change(tab.id, (x) => ({ picks: x.picks.map((q) => (q.n === p.n ? { ...q, comment: v } : q)) })) }} />
              <Button size="icon-xs" variant="ghost" className="pick-remove" aria-label={t("Remove element {n}", { n: p.n })} title={t("Remove")} onClick={() => unpick(p.n)}><X /></Button>
            </div>
          ))}
        </section>
      )}
      {suggested && suggested !== tab.url && (
        <button id="browser-suggest" onClick={() => go(suggested)} className="shrink-0 border-b px-2 py-1.5 text-left text-xs text-muted-foreground hover:bg-muted">
          {t("A dev server is running at")} <span className="font-mono text-foreground">{suggested}</span>{t(". Open it here")}
        </button>
      )}
      {finding && (
        <div id="find-bar" role="search" className="m-1.5 flex shrink-0 items-center gap-1 rounded-md border bg-card px-2 py-1">
          <input autoFocus aria-label={t("Find in the page")} placeholder={t("Find in the page")} value={fq} spellCheck={false} className="h-7 min-w-0 flex-1 bg-transparent text-sm outline-none"
            onChange={(e) => { const q = e.target.value; setFq(q); if (!q) setFound({ total: 0, at: 0 }); post(tab, "find", { q, at: 0 }) }}
            onKeyDown={(e) => {
              if (e.key === "Enter") { e.preventDefault(); if (found.total) post(tab, "find", { q: fq, at: found.at + (e.shiftKey ? -1 : 1) }) }
              else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); post(tab, "find", { q: "" }); setFinding(false); setFq(""); setFound({ total: 0, at: 0 }) }
            }} />
          <span id="find-count" aria-live="polite" className="text-xs text-muted-foreground tabular-nums">{fq ? (found.total ? t("{n} of {total}", { n: found.at + 1, total: found.total }) : t("No matches")) : ""}</span>
          <Button size="icon-xs" variant="ghost" aria-label={t("Close find")} onClick={() => { post(tab, "find", { q: "" }); setFinding(false); setFq(""); setFound({ total: 0, at: 0 }) }}><X /></Button>
        </div>
      )}
      {popup && (
        <div id="popup-bar" role="status" className="flex shrink-0 items-center gap-2 border-b bg-muted px-2 py-1 text-xs">
          <span className={cn("min-w-0 flex-1", popup.app ? "break-all" : "truncate")} title={popup.url}>{popup.app ? t("The page wants to open {app}: {url}", { app: popup.app, url: popup.url })
            : popup.url ? t("The page wants to open {url}", { url: popup.url }) : t("The page tried to open a pop-up that is not a web address. It was blocked.")}</span>
          {popup.app ? <Button id="popup-app" size="xs" variant="outline" disabled={Date.now() - (popup.at || 0) < APP_LINK_WAIT} onClick={() => { invoke("open_app_link", { url: popup.url }).catch((e) => toastError(e, t("Could not open it"))); setPopup(null) }}>{t("Open in {app}", { app: popup.app })}</Button>
            : popup.url && <Button id="popup-open" size="xs" variant="outline" onClick={() => { openUrl(popup.url); setPopup(null) }}>{t("Open in your browser")}</Button>}
          <Button size="icon-xs" variant="ghost" aria-label={t("Close")} title={t("Close")} onClick={() => setPopup(null)}><X /></Button>
        </div>
      )}
      {tab.down && (
        <div id="page-down" role="alert" className="flex shrink-0 items-center gap-2 border-b bg-destructive/10 px-2 py-1 text-xs">
          <span className="min-w-0 flex-1">{t("The dev server does not answer: {cause}.", { cause: t(CAUSES[tab.down]) })}</span>
          <Button id="page-fix" size="xs" variant="outline" onClick={() => {
            const text = `The dev server at ${tab.target} does not answer (${CAUSES[tab.down]}). Find why, fix it and restart it.`
            if (compose({ text })) toast.success(t("Added to the message"))
            else navigator.clipboard.writeText(text).then(() => toast(t("Copied"), { description: t("Open a chat to send it") }), () => toast.error(t("Could not copy")))
          }}>{t("Ask the agent to fix")}</Button>
        </div>
      )}
      {agentBar && (
        <div id="agent-bar" role="status" className="flex shrink-0 items-center gap-1.5 border-b bg-brand/10 px-2 py-1 text-xs">
          <Bot className="size-3.5 shrink-0 text-brand" />
          <span className="min-w-0 flex-1">{control === "user" ? t("You have control. The agent waits until you hand the tab back.") : t("The agent is using this tab.")}</span>
          {control === "user"
            ? <Button id="agent-back" size="xs" variant="outline" onClick={() => setControl("agent")}>{t("Hand back")}</Button>
            : <Button id="agent-take" size="xs" variant="outline" onClick={() => setControl("user")}><Hand />{t("Take control")}</Button>}
          <Button id="agent-stop" size="xs" variant="ghost" onClick={stopAgent}><Square />{t("Stop")}</Button>
        </div>
      )}
      <div ref={stageRef} className={cn("relative min-h-0 flex-1 overflow-hidden", size && "bg-muted/40")}>
        {tabs.map((tb) => tb.src ? loaded.has(tb.id) && (
          <div key={tb.id} className="absolute inset-0 flex items-start justify-center" hidden={tb.id !== active}>
            <div className={cn("browser-viewport shrink-0 overflow-hidden", tb.id === agentId && agentBar && "outline-2 -outline-offset-2 outline-brand")}
              data-size={size ? size.join("x") : "fill"} data-agent={tb.id === agentId && agentBar}
              style={size ? { width: size[0] * scale * tb.zoom, height: size[1] * scale * tb.zoom } : { width: "100%", height: "100%" }}>
              {/* sandboxed: no top-level navigation of the app window, no popups; the Tauri bridge is never injected into frames */}
              <iframe key={tb.reload} id={tb.id === active ? "browser-frame" : undefined} ref={(f) => { frames.current[tb.id] = f }} src={tb.src} title={t("Preview of {url}", { url: tb.url })}
                className="border-0 bg-white" sandbox="allow-scripts allow-same-origin allow-forms allow-modals allow-downloads" allow={asks ? "camera; microphone" : undefined}
                style={size ? { width: size[0], height: size[1], transform: `scale(${scale * tb.zoom})`, transformOrigin: "0 0" }
                  : tb.zoom === 1 ? { width: "100%", height: "100%" } : { width: `${100 / tb.zoom}%`, height: `${100 / tb.zoom}%`, transform: `scale(${tb.zoom})`, transformOrigin: "0 0" }} />
            </div>
          </div>
        ) : tb.id === active && (
          <div key={tb.id} id="browser-blank" className="h-full space-y-3 overflow-auto p-3 text-xs">
            <p className="text-muted-foreground">{t("Type the address of a local dev server, for example localhost:5173. Other addresses open in your browser.")}</p>
            {[[t("Running on this Mac"), ports.filter((p) => !p.api)] as const, [t("APIs on this Mac"), ports.filter((p) => p.api)] as const].map(([head, list]) => list.length > 0 && (
              <section key={head} aria-label={head}>
                <h3 className="mb-1 font-medium text-muted-foreground">{head}</h3>
                {list.map((p) => (
                  <button key={p.port} data-port={p.port} onClick={() => go(`http://localhost:${p.port}/`)}
                    className="blank-port flex w-full items-center gap-2 rounded-md px-2 py-1 text-left outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring/50">
                    <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-brand" />
                    <span className="font-mono">localhost:{p.port}</span>
                    <span className="min-w-0 flex-1 truncate text-muted-foreground">{names[p.port] || p.title || p.process}</span>
                  </button>
                ))}
              </section>
            ))}
            {history().length > 0 && (
              <section aria-label={t("Recent addresses")}>
                <h3 className="mb-1 font-medium text-muted-foreground">{t("Recent addresses")}</h3>
                {history().slice(0, 5).map((u) => (
                  <button key={u} data-url={u} onClick={() => go(u)}
                    className="blank-recent block w-full truncate rounded-md px-2 py-1 text-left font-mono outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring/50">{u}</button>
                ))}
              </section>
            )}
          </div>
        ))}
      </div>
      {tools && (
        <section id="browser-tools" aria-label={t("Developer tools")} className="flex h-2/5 min-h-28 shrink-0 flex-col border-t">
          <div className="flex shrink-0 items-center gap-1 border-b px-1.5 py-1">
            <Tabs value={toolTab} onValueChange={(v) => setToolTab(String(v))}>
              <TabsList className="h-7">
                <TabsTrigger id="browser-console-tab" value="console" className="text-xs">{t("Console")}{tab.logs.length ? ` (${tab.logs.length})` : ""}</TabsTrigger>
                <TabsTrigger id="browser-network-tab" value="network" className="text-xs">{t("Network")}{tab.net.length ? ` (${tab.net.length})` : ""}</TabsTrigger>
                <TabsTrigger id="browser-inspect-tab" value="inspect" className="text-xs">{t("Inspect")}</TabsTrigger>
              </TabsList>
            </Tabs>
            <span className="ml-auto" />
            <Button id="browser-clear" size="icon-xs" variant="ghost" aria-label={t("Clear")} title={t("Clear")} onClick={() => change(tab.id, () => (toolTab === "console" ? { logs: [] } : toolTab === "inspect" ? { inspect: null } : { net: [] }))}><Trash2 /></Button>
          </div>
          <div role="region" className="min-h-0 flex-1 overflow-auto font-mono text-meta leading-5" tabIndex={0} aria-label={toolTab === "console" ? t("Console messages") : toolTab === "inspect" ? t("Inspect") : t("Requests")}>
            {!helper ? (
              <p className="p-2 font-sans text-xs text-muted-foreground">{tab.src ? t("The preview proxy did not start, so this page cannot report to the panel.") : t("Open a page to see its console and requests.")}</p>
            ) : toolTab === "inspect" ? (
              tab.inspect ? <Inspect p={tab.inspect} /> : <p className="p-2 font-sans text-xs text-muted-foreground">{t("Pick an element in the page to inspect it.")}</p>
            ) : toolTab === "console" ? (
              tab.logs.length ? (
                <ul id="browser-console">
                  {tab.logs.map((l, i) => (
                    <li key={i} data-level={l.level} className={cn("console-row border-b px-2 whitespace-pre-wrap break-all",
                      l.level === "error" ? "bg-destructive/10 text-destructive" : l.level === "warn" ? "bg-warning/10 text-warning" : "text-foreground")}>
                      {l.level !== "log" && <span className="mr-2 font-semibold uppercase">{l.level}</span>}{l.text}
                    </li>
                  ))}
                </ul>
              ) : <p className="p-2 font-sans text-xs text-muted-foreground">{t("No console messages yet.")}</p>
            ) : tab.net.length ? (
              <table id="browser-network" className="w-full border-collapse">
                <thead className="sticky top-0 bg-background text-left text-muted-foreground">
                  <tr><th className="px-2 font-medium">{t("Method")}</th><th className="px-2 font-medium">{t("Status")}</th><th className="px-2 font-medium">{t("Address")}</th><th className="px-2 font-medium">{t("Type")}</th><th className="px-2 text-right font-medium">{t("Time")}</th></tr>
                </thead>
                <tbody>
                  {tab.net.map((r, i) => (
                    <tr key={i} className={cn("net-row border-b", r.status !== null && (r.status === 0 || r.status >= 400) && "text-destructive")}>
                      <td className="px-2">{r.method}</td><td className="px-2">{r.status === null ? "—" : r.status || t("failed")}</td>
                      <td className="max-w-0 truncate px-2" title={r.url}>{r.url.replace(/^https?:\/\/[^/]+/, "") || r.url}</td>
                      <td className="px-2">{r.type}</td><td className="px-2 text-right">{r.ms} ms</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            ) : <p className="p-2 font-sans text-xs text-muted-foreground">{t("No requests yet.")}</p>}
          </div>
        </section>
      )}
    </div>
  )
}
