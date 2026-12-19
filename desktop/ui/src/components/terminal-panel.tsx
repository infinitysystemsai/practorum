import { useEffect, useRef } from "react"
import { Terminal, type ITheme } from "@xterm/xterm"
import { FitAddon } from "@xterm/addon-fit"
import { WebglAddon } from "@xterm/addon-webgl"
import "@xterm/xterm/css/xterm.css"
import { t } from "@/lib/i18n"
import { MAC } from "@/lib/platform"
import { invoke, onEvent as listen } from "@/lib/tauri"
import { devUrlOf } from "@/lib/dev-url"
import { errorText } from "@/lib/errors"

type Out = { id: number; data: string; seq?: number }   // seq: the chunk's number in its terminal (pty.rs)
const FONT = "'Geist Mono Variable', ui-monospace, Menlo, monospace"

function theme(): ITheme {
  const v = (n: string) => getComputedStyle(document.documentElement).getPropertyValue(n).trim()
  return { background: v("--card"), foreground: v("--foreground"), cursor: v("--foreground"), cursorAccent: v("--card"),
           selectionBackground: v("--accent"), red: v("--destructive"), green: v("--brand"), yellow: v("--warning"),
           blue: v("--info"), magenta: v("--chart-4") }
}

/** The user's login shell in `cwd` on a PTY; closed when this unmounts. `active`: the tab on screen (it carries the id).
 *  `slot`: which terminal of the folder; after a reload of the app's page it attaches to that slot's shell again. */
export default function TerminalPanel({ cwd, visible, onUrl, active = true, slot = 1 }: { cwd: string; visible: boolean; onUrl: (url: string) => void; active?: boolean; slot?: number }) {
  const box = useRef<HTMLDivElement>(null), fitRef = useRef<() => void>(() => {})
  const urlRef = useRef(onUrl); urlRef.current = onUrl

  useEffect(() => {
    const term = new Terminal({ fontFamily: FONT, fontSize: 12, cursorBlink: true, theme: theme(), scrollback: 5000 })
    const fit = new FitAddon(); term.loadAddon(fit); term.open(box.current!)
    ;(box.current as HTMLDivElement & { term?: Terminal }).term = term   // test hook: the UI checks read the screen through it
    try { const gl = new WebglAddon(); gl.onContextLoss(() => gl.dispose()); term.loadAddon(gl) } catch { /* no WebGL here: the DOM renderer stays */ }
    const key = `practorum.pty:${cwd}:${slot}`   // the shell a reload of the page finds again (a reload runs no cleanup)
    let id: number | null = null, gone = false, kitty = false   // kitty: the program asked for the kitty keyboard codes
    let cut = ""   // the start of a code at the end of the last chunk, whose rest comes in the next one
    const modes = (data: string) => {
      const text = cut + data
      for (const m of text.matchAll(/\x1b\[([<>=])(\d*)(?:;\d*)?u/g)) kitty = m[1] === ">" || (m[1] === "=" && Number(m[2]) > 0)
      cut = /\x1b(\[([<>=]\d*(;\d*)?)?)?$/.exec(text.slice(-16))?.[0] ?? ""
    }
    const early: Out[] = []  // output can arrive before pty_open or pty_attach answers
    let base = 0   // chunks up to this number are on screen already (in what pty_attach gave)
    const show = (o: Out) => {
      modes(o.data); term.write(o.data)
      const u = devUrlOf(o.data)
      if (u) urlRef.current(u)
    }
    const offs = [
      listen<Out>("pty-output", (o) => { if (id === null) early.push(o); else if (o.id === id && (o.seq ?? Infinity) > base) show(o) }),
      listen<{ id: number }>("pty-exit", (o) => { if (o.id === id) term.write(`\r\n\x1b[2m${t("[process exited]")}\x1b[0m\r\n`) }),
    ]
    const resize = () => {
      if (!box.current?.offsetWidth) return  // hidden: keep the last size
      fit.fit()
      if (id !== null) invoke("pty_resize", { id, cols: term.cols, rows: term.rows }).catch(() => {})
    }
    fitRef.current = resize
    fit.fit()
    const open = () => invoke<number>("pty_open", { cwd, cols: term.cols, rows: term.rows }).then((n) => {
      if (gone) { invoke("pty_close", { id: n }); return }
      id = n; early.filter((o) => o.id === n).forEach(show); early.length = 0
      try { sessionStorage.setItem(key, String(n)) } catch { /* private window */ }
    }, (e) => term.write(`\x1b[31m${t("Could not start a shell: {error}", { error: errorText(e) })}\x1b[0m\r\n`))
    const was = Number(sessionStorage.getItem(key)) || 0
    if (was) invoke<{ recent: string; seq: number }>("pty_attach", { id: was }).then(({ recent, seq }) => {
      if (gone) return
      id = was; base = seq; modes(recent); term.write(recent)
      early.filter((o) => o.id === was && (o.seq ?? Infinity) > base).forEach(show); early.length = 0   // what came after the snapshot
      resize()
    }, open)
    else open()
    term.onData((data) => { if (id !== null) invoke("pty_write", { id, data }).catch(() => {}) })
    // Shift+Enter: a newline for programs that tell it from Enter (the kitty keyboard code, once they turned it on), not a second Enter
    term.attachCustomKeyEventHandler((e) => {
      if (!MAC && e.ctrlKey && e.shiftKey && !e.altKey && /^[cv]$/i.test(e.key)) {   // copy here (Ctrl+C is the program's); the system pastes
        if (e.key.toLowerCase() === "c") { e.preventDefault(); if (e.type === "keydown" && term.hasSelection()) navigator.clipboard.writeText(term.getSelection()).catch(() => {}) }
        return false
      }
      if (!kitty || e.key !== "Enter" || !e.shiftKey || e.metaKey || e.ctrlKey || e.altKey) return true
      if (e.type === "keydown" && id !== null) invoke("pty_write", { id, data: "\x1b[13;2u" }).catch(() => {})
      return false
    })
    // the web font loads only when asked for; measure the cells again once it is there
    document.fonts?.load("12px 'Geist Mono Variable'").then(() => { if (!gone) { term.options.fontFamily = "monospace"; term.options.fontFamily = FONT; resize() } }, () => {})
    const ro = new ResizeObserver(resize); ro.observe(box.current!)
    // follow the app's light or dark theme
    const mo = new MutationObserver(() => { term.options.theme = theme() })
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] })
    return () => {
      gone = true; ro.disconnect(); mo.disconnect(); offs.forEach((off) => off())
      if (id !== null) invoke("pty_close", { id })
      try { sessionStorage.removeItem(key) } catch { /* private window */ }
      term.dispose()
    }
  }, [cwd])
  useEffect(() => { if (visible) requestAnimationFrame(() => fitRef.current()) }, [visible])

  return <div id={active ? "terminal" : undefined} ref={box} className="term-view absolute inset-0 bg-card p-2" />
}
