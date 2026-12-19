// Added by the preview proxy to each page the app's Browser panel shows (see preview.rs).
// It reports to the panel through postMessage only: console lines, network requests, the page's
// title and address, and an element the user picked. The panel treats every message as untrusted text.
(() => {
  if (window.__practorumPreview || window.parent === window || window.parent !== window.top) return  // only the panel's own frame
  window.__practorumPreview = true
  // the panel's pass (preview.rs PASS_KEY) is for the proxy only: the page never sees it in its address
  if (/[?&]__practorum_pass=/.test(location.search))
    try { history.replaceState(history.state, "", location.pathname + location.search.replace(/[?&]__practorum_pass=[0-9a-f]*/, "").replace(/^&/, "?") + location.hash) } catch { /* kept */ }
  const cut = (s, n) => (s.length > n ? s.slice(0, n) + "\u2026" : s)
  // the app's own origins (filled in by preview.rs): another page that frames this one neither hears it nor drives it
  const APP = /*APP_ORIGINS*/["tauri://localhost"]
  const send = (kind, data) => { for (const o of APP) try { window.parent.postMessage({ practorumPreview: 1, kind, ...data }, o) } catch { /* closed */ } }
  const show = (v) => {
    if (typeof v === "string") return v
    if (v instanceof Error) return v.stack || String(v)
    try { return JSON.stringify(v) ?? String(v) } catch { return String(v) }
  }

  for (const level of ["log", "info", "warn", "error", "debug"]) {
    const orig = console[level]
    console[level] = function (...args) {
      send("console", { level, text: cut(args.map(show).join(" "), 4000) })
      return orig.apply(this, args)
    }
  }
  addEventListener("error", (e) => send("console", { level: "error", text: cut(`${e.message} (${e.filename || "page"}:${e.lineno || 0})`, 4000) }))
  addEventListener("unhandledrejection", (e) => send("console", { level: "error", text: cut("Unhandled rejection: " + show(e.reason), 4000) }))

  // requests: fetch and XHR with their method and status; everything else from the resource timings
  const net = (d) => send("network", { ...d, url: cut(String(d.url), 2000) })
  const ofetch = window.fetch
  window.fetch = function (input, init) {
    const t = performance.now(), url = input instanceof Request ? input.url : String(input)
    const method = (init && init.method) || (input instanceof Request ? input.method : "GET")
    return ofetch.apply(this, arguments).then((r) => { net({ url, method, status: r.status, type: "fetch", ms: Math.round(performance.now() - t) }); return r },
      (e) => { net({ url, method, status: 0, type: "fetch", ms: Math.round(performance.now() - t) }); throw e })
  }
  const open = XMLHttpRequest.prototype.open, xsend = XMLHttpRequest.prototype.send
  // cookies: WebKit keeps none for this frame (third-party inside the app), so the proxy keeps them (preview_cookies.rs)
  // and document.cookie reads and writes them there, at once like a browser's own
  const jar = (method, body) => {
    const x = new XMLHttpRequest()
    open.call(x, method, "/__practorum/cookie?p=" + encodeURIComponent(location.pathname), false)
    try { xsend.call(x, body) } catch { return "" }
    return x.status === 200 ? x.responseText : ""
  }
  try { Object.defineProperty(document, "cookie", { configurable: true, get: () => jar("GET"), set: (v) => { jar("POST", String(v)) } }) } catch { /* kept as it was */ }
  XMLHttpRequest.prototype.open = function (method, url) { this.__fp = { method, url }; return open.apply(this, arguments) }
  XMLHttpRequest.prototype.send = function () {
    const t = performance.now(), d = this.__fp || {}
    this.addEventListener("loadend", () => net({ url: new URL(d.url, location.href).href, method: String(d.method || "GET").toUpperCase(), status: this.status, type: "xhr", ms: Math.round(performance.now() - t) }))
    return xsend.apply(this, arguments)
  }
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (e.initiatorType === "fetch" || e.initiatorType === "xmlhttprequest" || e.name.includes("/__practorum/")) continue
        net({ url: e.name, method: "GET", status: e.responseStatus || null, type: e.initiatorType || e.entryType, ms: Math.round(e.duration), size: e.transferSize || 0 })
      }
    }).observe({ type: "resource", buffered: true })
  } catch { /* no resource timings */ }

  // the preview proxy's own error page names why the dev server does not answer (preview.rs down_page)
  const down = () => { const m = document.querySelector('meta[name="practorum-error"]'); return m ? String(m.content).slice(0, 20) : "" }
  const where = () => send("page", { url: location.href, title: document.title, down: down() })
  addEventListener("load", where); addEventListener("popstate", where); addEventListener("hashchange", where)
  for (const m of ["pushState", "replaceState"]) {  // client-side routing changes the address without a load
    const orig = history[m]
    history[m] = function () { const r = orig.apply(this, arguments); where(); return r }
  }
  if (document.readyState === "complete") where()

  // pop-ups and links to a new window: the panel decides (a local page opens as a tab; another site only on the user's click)
  const popup = (url) => { try { send("open", { url: cut(new URL(String(url), location.href).href, 2000) }) } catch { send("open", { url: "" }) } }
  window.open = function (url) { if (url !== undefined && url !== "") popup(url); return null }
  addEventListener("click", (e) => {
    const a = !box && e.target && e.target.closest && e.target.closest("a[target]")
    if (a && a.href && !["", "_self", "_parent", "_top"].includes(a.target)) { e.preventDefault(); popup(a.href); return }
    // a link to another app (vscode:, mailto:): the panel names the app and opens it only on the user's click
    const l = !box && e.target && e.target.closest && e.target.closest("a[href]")
    let p = ""
    try { p = l ? new URL(l.href, location.href).protocol : "" } catch { /* not an address */ }
    if (p && !/^(https?|blob|data|about|javascript):$/.test(p)) { e.preventDefault(); popup(l.href) }
  }, true)

  // the panel's own keys (⌘F, ⌘+ ⌘- ⌘0, ⌘⇧T) pressed while focus is in the page: the panel acts on them
  addEventListener("keydown", (e) => {
    if (!e.metaKey || e.altKey || e.ctrlKey) return
    const k = String(e.key).toLowerCase()
    if ((e.shiftKey && k === "t") || (!e.shiftKey && k === "f") || ["=", "+", "-", "0"].includes(k)) { e.preventDefault(); send("key", { key: k, shift: e.shiftKey }) }
  }, true)

  // the user's own input in the page (trusted events; the agent's are synthetic): the panel takes control from the agent
  let felt = 0
  const user = (e) => { if (e.isTrusted && Date.now() - felt > 1000) { felt = Date.now(); send("user-input", {}) } }
  addEventListener("pointerdown", user, true); addEventListener("keydown", user, true)

  // element picker: the panel starts it; a click reports a selector and a text snippet instead of acting
  let box = null
  const selector = (el) => {
    const parts = []
    for (let n = el; n && n.nodeType === 1 && parts.length < 6; n = n.parentElement) {
      if (n.id && document.querySelectorAll("#" + CSS.escape(n.id)).length === 1) { parts.unshift("#" + CSS.escape(n.id)); break }
      let p = n.localName
      const sib = n.parentElement ? [...n.parentElement.children].filter((c) => c.localName === n.localName) : []
      if (sib.length > 1) p += `:nth-of-type(${sib.indexOf(n) + 1})`
      parts.unshift(p)
      if (n.localName === "body") break
    }
    return parts.join(" > ")
  }
  // what a pick carries besides the selector: capped outer HTML, key computed styles and the React component chain
  const STYLES = ["display", "position", "width", "height", "margin", "padding", "box-sizing", "font-family", "font-size", "font-weight",
    "line-height", "color", "background-color", "border", "border-radius", "gap", "flex-direction", "justify-content", "align-items",
    "grid-template-columns", "opacity", "z-index"]
  const html = (el) => {
    let h = el.outerHTML || ""
    if (h.length > 2000) { const c = el.cloneNode(false); c.textContent = "\u2026"; h = c.outerHTML }  // children collapsed
    return cut(h, 2000)
  }
  const styles = (el) => {
    const cs = getComputedStyle(el), out = {}
    for (const k of STYLES) { const v = cs.getPropertyValue(k); if (v) out[k] = cut(v, 200) }
    return out
  }
  // React dev builds keep the fiber on the node (__reactFiber$\u2026); names up the owner chain, and the source file where
  // React still records it (React 18 dev; 19 dropped _debugSource)
  const react = (el) => {
    const key = Object.keys(el).find((k) => k.startsWith("__reactFiber$"))
    const out = { components: [], source: "" }
    try {
      for (let f = key && el[key], n = 0; f && n < 200 && out.components.length < 8; f = f.return, n++) {
        const t = f.type
        if (!out.source && f._debugSource && f._debugSource.fileName) out.source = cut(`${f._debugSource.fileName}:${f._debugSource.lineNumber || 0}`, 300)
        const name = t && typeof t !== "string" && (t.displayName || t.name)
        if (name && typeof name === "string") out.components.push(cut(name, 100))
      }
    } catch { /* a page's own odd fiber */ }
    return out
  }
  const grab = (el) => {
    const r = el.getBoundingClientRect()
    const text = (el.innerText || el.textContent || el.getAttribute("aria-label") || el.getAttribute("alt") || "").replace(/\s+/g, " ").trim()
    return { selector: cut(selector(el), 500), text: cut(text, 300), tag: el.localName, html: html(el), styles: styles(el), ...react(el),
      rect: { x: r.left, y: r.top, width: r.width, height: r.height } }
  }

  // design mode (multi): picking goes on after each click, and each picked element gets a numbered badge
  let multi = false, n = 0
  const badges = [], pending = {}   // pending: picked elements whose badge waits until the panel took their screenshot
  const badge = (el, num) => {
    const r = el.getBoundingClientRect(), b = document.createElement("div")
    b.setAttribute("data-practorum-badge", String(num)); b.textContent = String(num)
    Object.assign(b.style, { position: "absolute", zIndex: 2147483647, pointerEvents: "none", top: r.top + scrollY + "px", left: r.left + scrollX + "px",
      minWidth: "18px", height: "18px", padding: "0 4px", borderRadius: "9px", background: "#3b82f6", color: "#fff", font: "600 11px/18px system-ui, sans-serif", textAlign: "center",
      outline: "2px solid #fff", transform: "translate(-40%, -40%)" })
    document.documentElement.appendChild(b); badges.push(b)
  }
  const move = (e) => {
    const r = e.target.getBoundingClientRect()
    Object.assign(box.style, { display: "block", top: r.top + "px", left: r.left + "px", width: r.width + "px", height: r.height + "px" })
  }
  const stop = () => {
    removeEventListener("mousemove", move, true); removeEventListener("click", click, true); removeEventListener("keydown", key, true)
    if (box) box.remove(); box = null
    for (const b of badges.splice(0)) b.remove()
    for (const k in pending) delete pending[k]
    multi = false; n = 0
  }
  const click = (e) => {
    e.preventDefault(); e.stopPropagation()
    const el = e.target
    if (!multi) { const d = grab(el); stop(); send("pick", { ...d, ask }); return }
    box.style.display = "none"  // out of the screenshot the panel takes next
    const num = ++n, d = grab(el)
    pending[num] = el; send("pick", { ...d, n: num, ask })
  }
  const key = (e) => { if (e.key === "Escape") { e.preventDefault(); stop(); send("pick-cancel", {}) } }
  // drag a region (the HTML file preview): the panel cuts its screenshot from the rect this reports
  let region = null, ask = ""   // ask: the panel's number for this pick or region, sent back with it (an older answer is not taken)
  const regionStop = () => { if (!region) return; removeEventListener("keydown", region.key, true); region.cover.remove(); region = null }
  const regionStart = () => {
    if (region) return
    const cover = document.createElement("div"), mark = document.createElement("div")
    Object.assign(cover.style, { position: "fixed", inset: "0", zIndex: 2147483647, cursor: "crosshair" })
    Object.assign(mark.style, { position: "fixed", display: "none", pointerEvents: "none", outline: "2px solid #3b82f6", background: "rgba(59,130,246,.15)" })
    cover.appendChild(mark); document.documentElement.appendChild(cover)
    let at = null
    const rect = (e) => ({ x: Math.min(at.x, e.clientX), y: Math.min(at.y, e.clientY), width: Math.abs(e.clientX - at.x), height: Math.abs(e.clientY - at.y) })
    cover.addEventListener("pointerdown", (e) => { e.preventDefault(); at = { x: e.clientX, y: e.clientY }; try { cover.setPointerCapture(e.pointerId) } catch { /* a pointer already gone */ } })
    cover.addEventListener("pointermove", (e) => {
      if (!at) return
      const r = rect(e)
      Object.assign(mark.style, { display: "block", left: r.x + "px", top: r.y + "px", width: r.width + "px", height: r.height + "px" })
    })
    cover.addEventListener("pointerup", (e) => {
      if (!at) return
      const r = rect(e)
      regionStop()  // out of the screenshot the panel takes next
      if (r.width >= 4 && r.height >= 4) send("region", { rect: r, ask }); else send("pick-cancel", {})
    })
    region = { cover, key: (e) => { if (e.key === "Escape") { e.preventDefault(); regionStop(); send("pick-cancel", {}) } } }
    addEventListener("keydown", region.key, true)
  }

  // the agent's view of the page (browser tools, through the panel): roles, names and refs; it acts only on a ref it was shown
  let refs = []
  const ROLE = { button: "button", select: "combobox", textarea: "textbox", img: "img", nav: "navigation", main: "main", header: "banner",
    footer: "contentinfo", aside: "complementary", form: "form", h1: "heading", h2: "heading", h3: "heading", h4: "heading", h5: "heading",
    h6: "heading", ul: "list", ol: "list", li: "listitem", table: "table", tr: "row", td: "cell", th: "columnheader", dialog: "dialog", summary: "button" }
  const INPUT = { checkbox: "checkbox", radio: "radio", button: "button", submit: "button", reset: "button", image: "button", range: "slider", search: "searchbox" }
  const ACT = new Set(["link", "button", "textbox", "searchbox", "checkbox", "radio", "combobox", "slider", "switch", "tab", "menuitem", "option"])
  const flat = (v) => String(v || "").replace(/\s+/g, " ").trim()
  const roleOf = (el) => {
    const r = el.getAttribute("role")
    if (r) return r.split(" ")[0]
    if (el.localName === "input") return el.type === "hidden" ? "" : INPUT[el.type] || "textbox"
    if (el.localName === "a") return el.hasAttribute("href") ? "link" : ""
    return ROLE[el.localName] || (el.isContentEditable && el.getAttribute("contenteditable") !== null ? "textbox" : "")
  }
  const BY_TEXT = new Set([...ACT, "heading", "cell", "columnheader"])  // roles named by what they hold; a landmark is not
  const nameOf = (el, role = roleOf(el)) => {
    const by = el.getAttribute("aria-labelledby"), lab = el.id && document.querySelector(`label[for="${CSS.escape(el.id)}"]`), wrap = el.closest("label")
    const field = ["input", "textarea", "select"].includes(el.localName)
    return cut(flat(el.getAttribute("aria-label")) || (by ? flat(by.split(/\s+/).map((i) => (document.getElementById(i) || {}).textContent).join(" ")) : "")
      || flat(lab && lab.textContent) || (field && wrap ? flat(wrap.textContent) : "") || flat(el.getAttribute("alt")) || flat(el.getAttribute("placeholder"))
      || flat(el.getAttribute("title")) || (field || !BY_TEXT.has(role) ? "" : flat(el.innerText || el.textContent)), 100)
  }
  const unseen = (el) => el.hidden || el.getAttribute("aria-hidden") === "true" || (el.checkVisibility ? !el.checkVisibility() : !el.getClientRects().length)
  const SKIP = new Set(["script", "style", "noscript", "template", "svg", "head"])
  const snapshot = () => {
    refs = []
    const lines = []
    let size = 0
    const line = (depth, s) => { if (size < 8000) { lines.push("  ".repeat(depth) + "- " + s); size += s.length + depth * 2 + 3 } }
    const walk = (el, depth) => {
      if (size >= 8000 || SKIP.has(el.localName) || el.hasAttribute("data-practorum-badge") || el === box || unseen(el)) return
      const role = roleOf(el)
      if (role) {
        const name = nameOf(el, role)
        let s = role + (name ? ` "${name}"` : "")
        if (role === "heading") s += ` [level=${el.localName[1] || el.getAttribute("aria-level") || 2}]`
        if (role === "textbox" || role === "searchbox" || role === "combobox") s += el.type === "password" ? " (password)" : el.value ? ` value="${cut(flat(el.value), 100)}"` : ""
        if (el.checked) s += " [checked]"
        if (el.disabled || el.getAttribute("aria-disabled") === "true") s += " [disabled]"
        if (ACT.has(role)) s += ` [ref=e${refs.push(el)}]`
        if (role === "link") s += ` -> ${cut(el.getAttribute("href") || "", 200)}`
        line(depth, s)
        if (ACT.has(role) || role === "heading" || role === "img") return  // its name already says what it holds
      }
      const inner = role ? depth + 1 : depth
      for (const n of el.childNodes) {
        if (n.nodeType === 1) walk(n, inner)
        else if (n.nodeType === 3 && flat(n.textContent) && el.localName !== "label") line(inner, `text: "${cut(flat(n.textContent), 200)}"`)
      }
    }
    if (document.body) walk(document.body, 0)
    return cut(lines.join("\n"), 8000)
  }
  const act = (d) => {
    const el = refs[Number(String(d.ref || "").slice(1)) - 1]
    if (!el || !el.isConnected || unseen(el)) return { ok: false, text: `No element ${String(d.ref).slice(0, 10)} on the page now: take a new snapshot.` }
    const what = `${roleOf(el) || el.localName} "${nameOf(el)}"`
    if (el.disabled) return { ok: false, text: `The ${what} is disabled.` }
    el.scrollIntoView({ block: "center", inline: "center" })
    if (d.op === "click") {
      const r = el.getBoundingClientRect(), o = { bubbles: true, cancelable: true, composed: true, view: window, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 }
      el.dispatchEvent(new PointerEvent("pointerdown", o)); el.dispatchEvent(new MouseEvent("mousedown", o))
      if (el.focus) el.focus()
      el.dispatchEvent(new PointerEvent("pointerup", o)); el.dispatchEvent(new MouseEvent("mouseup", o))
      el.click()
      return { ok: true, text: `Clicked the ${what}.` }
    }
    const text = String(d.text || "").slice(0, 2000)
    if (el.focus) el.focus()
    if (el.localName === "input" || el.localName === "textarea" || el.localName === "select") {
      // synthetic events cannot type (isTrusted is false): set the value the way a framework sees typing
      Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set.call(el, text)
    } else if (el.isContentEditable) el.textContent = text
    else return { ok: false, text: `The ${what} is not a text field.` }
    el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true }))
    return { ok: true, text: `Typed into the ${what}.` }
  }

  // find in the page (the panel's ⌘F): CSS highlights, so the page's own text is never changed; the panel gets counts only
  let findStyle = null
  const find = (q, at) => {
    const hl = typeof CSS !== "undefined" && CSS.highlights
    if (!hl) return { total: 0, at: 0 }
    hl.delete("practorum-find"); hl.delete("practorum-find-current")
    const needle = String(q || "").toLowerCase().slice(0, 200), ranges = []
    if (!needle || !document.body) return { total: 0, at: 0 }
    if (!findStyle) {
      findStyle = document.createElement("style")
      findStyle.textContent = "::highlight(practorum-find){background:#fde047;color:#000}::highlight(practorum-find-current){background:#fb923c;color:#000}"
      document.documentElement.appendChild(findStyle)
    }
    const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT)
    for (let node = w.nextNode(); node && ranges.length < 1000; node = w.nextNode()) {
      const el = node.parentElement
      if (!el || SKIP.has(el.localName) || el.closest("[data-practorum-badge]") || !el.getClientRects().length) continue
      const text = node.textContent.toLowerCase()
      for (let i = text.indexOf(needle); i >= 0 && ranges.length < 1000; i = text.indexOf(needle, i + needle.length)) {
        const r = document.createRange(); r.setStart(node, i); r.setEnd(node, i + needle.length); ranges.push(r)
      }
    }
    const cur = ranges.length ? ((Number(at) || 0) % ranges.length + ranges.length) % ranges.length : 0
    hl.set("practorum-find", new Highlight(...ranges))
    if (ranges[cur]) { hl.set("practorum-find-current", new Highlight(ranges[cur])); ranges[cur].startContainer.parentElement.scrollIntoView({ block: "center" }) }
    return { total: ranges.length, at: cur }
  }

  addEventListener("message", (e) => {
    if (e.source !== window.parent || !APP.includes(e.origin) || !e.data || e.data.practorumPreview !== 1) return
    if (e.data.kind === "find") send("find-result", find(e.data.q, e.data.at))
    else if (e.data.kind === "agent") {
      let r
      try { r = e.data.op === "snapshot" ? { ok: true, text: snapshot() } : act(e.data) } catch (err) { r = { ok: false, text: "The page's script failed: " + cut(String(err), 300) } }
      send("agent-result", { rid: String(e.data.rid).slice(0, 20), ...r })
    } else if (e.data.kind === "pick-start" && !box) {
      multi = !!e.data.multi; ask = cut(String(e.data.ask ?? ""), 20)
      box = document.createElement("div")
      Object.assign(box.style, { position: "fixed", zIndex: 2147483647, pointerEvents: "none", outline: "2px solid #3b82f6", background: "rgba(59,130,246,.15)", top: 0, left: 0, width: 0, height: 0 })
      document.documentElement.appendChild(box)
      addEventListener("mousemove", move, true); addEventListener("click", click, true); addEventListener("keydown", key, true)
    } else if (e.data.kind === "pick-stop") stop()
    else if (e.data.kind === "region-start") { ask = cut(String(e.data.ask ?? ""), 20); regionStart() }
    else if (e.data.kind === "region-stop") regionStop()
    else if (e.data.kind === "pick-shown" && pending[e.data.n]) { badge(pending[e.data.n], Number(e.data.n)); delete pending[e.data.n] }
    else if (e.data.kind === "pick-remove") { delete pending[e.data.n]; const b = badges.find((x) => x.getAttribute("data-practorum-badge") === String(e.data.n)); if (b) b.remove() }
  })
})()
