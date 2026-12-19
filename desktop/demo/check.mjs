// Checks the scripted demo in headless Chrome: it opens on a plan that waits for approval, Approve plays the build to
// the end (the reviewer rejects one try, the retry passes), only the run's own page is reachable, and no vendor name
// shows. Run `node demo/build.mjs` first. Usage: `node demo/check.mjs` from desktop/ (CHROME=/path/to/chrome if needed).
import { spawn } from "node:child_process"
import fs from "node:fs"
import http from "node:http"
import os from "node:os"
import path from "node:path"
import { fileURLToPath } from "node:url"

const DIST = path.join(path.dirname(fileURLToPath(import.meta.url)), "dist")
const CHROME = process.env.CHROME || "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
const MIME = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".woff2": "font/woff2", ".svg": "image/svg+xml" }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const server = http.createServer((req, res) => {
  const file = path.join(DIST, decodeURIComponent(new URL(req.url, "http://x").pathname).replace(/^\/$/, "/index.html"))
  if (!file.startsWith(DIST) || !fs.existsSync(file)) { res.writeHead(404).end(); return }
  res.writeHead(200, { "content-type": MIME[path.extname(file)] || "application/octet-stream" }).end(fs.readFileSync(file))
}).listen(0)
const port = server.address().port

const profile = fs.mkdtempSync(path.join(os.tmpdir(), "demo-check-"))
const chrome = spawn(CHROME, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run", "--window-size=1280,900", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] })
const wsUrl = await new Promise((resolve) => { let buf = ""; chrome.stderr.on("data", (d) => { buf += d; const m = /DevTools listening on (ws:\/\/\S+)/.exec(buf); if (m) resolve(m[1]) }) })
const browser = new WebSocket(wsUrl); await new Promise((r) => (browser.onopen = r))
let id = 0; const waiting = new Map(), exceptions = []
const send = (ws, method, params = {}, sessionId) => new Promise((resolve) => { const n = ++id; waiting.set(n, resolve); ws.send(JSON.stringify({ id: n, method, params, sessionId })) })
browser.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id && waiting.has(d.id)) { waiting.get(d.id)(d.result); waiting.delete(d.id) } else if (d.method === "Runtime.exceptionThrown") exceptions.push(d.params.exceptionDetails.text + " " + (d.params.exceptionDetails.exception?.description || "")) }
const { targetId } = await send(browser, "Target.createTarget", { url: "about:blank" })
const { sessionId } = await send(browser, "Target.attachToTarget", { targetId, flatten: true })
const cdp = (method, params) => send(browser, method, params, sessionId)
const evaluate = async (expr) => (await cdp("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true })).result?.value
const until = async (expr, ms = 15000) => { for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) if (await evaluate(expr)) return true; return false }

const OVERFLOW = fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), "../tests/overflow.js"), "utf8")
const results = [], spilled = []
const scan = async (where) => { for (const o of (await evaluate(`JSON.stringify(window.__overflow())`)) ? JSON.parse(await evaluate(`JSON.stringify(window.__overflow())`)) : []) spilled.push(`${where}: ${o.kind} by ${o.by}px: ${o.text}  <${o.el || ""}>`) }
const check = (name, ok, detail = "") => { results.push(ok); console.log(`${ok ? "PASS" : "FAIL"}  ${name}${ok ? "" : "  " + detail}`) }
try {
  await cdp("Runtime.enable"); await cdp("Page.enable"); await cdp("Page.addScriptToEvaluateOnNewDocument", { source: OVERFLOW })
  await cdp("Page.navigate", { url: `http://127.0.0.1:${port}/index.html?speed=25` })
  check("it opens on a plan that waits for approval", await until(`!!document.querySelector("#approve-yes")`), "no Approve button")
  await scan("the plan")
  const hidden = await evaluate(`["main header button", '[aria-label="More actions"]', "#approve-yes ~ button"].every((s) => [...document.querySelectorAll(s)].every((e) => e.offsetParent === null))`)
  const inert = await evaluate(`getComputedStyle(document.querySelector("#sidebar")).pointerEvents === "none" && document.querySelector("#sidebar").offsetParent !== null`)
  check("the sidebar shows but does nothing; the window tools and the plan's other choices are hidden", hidden && inert)
  await evaluate(`document.querySelector("#approve-yes").click()`)
  check("Approve plays the build to the end, every assertion proven", await until(`document.querySelector("#run-badge")?.textContent === "done" && document.querySelector("#coverage")?.textContent === "6 / 6 proven"`, 20000))
  await scan("the finished run")
  for (const [label, tab] of [["the changes", "Changes"], ["the run log", "Run log"]]) {
    await evaluate(`[...document.querySelectorAll('[role="tab"]')].find((t) => t.textContent.startsWith(${JSON.stringify(tab)})).click()`); await sleep(500); await scan(label)
  }
  await evaluate(`[...document.querySelectorAll('[role="tab"]')].find((t) => t.textContent.startsWith("Plan")).click()`); await sleep(300)
  await evaluate(`document.querySelectorAll(".feat")[1].click()`); await sleep(800); await scan("a feature's sheet")
  check("the reviewer's rejected try shows in that feature's story", await evaluate(`/Review failed/.test(document.body.textContent) && /attempt 2/.test(document.body.textContent)`))
  const text = await evaluate("document.body.textContent")
  check("no vendor name shows", !/claude|codex|anthropic|openai|gpt/i.test(text), (/claude|codex|anthropic|openai|gpt/i.exec(text) || [])[0])
  check("no text spills out of its container", spilled.length === 0, "\n    " + spilled.join("\n    "))
  check("the page threw nothing", exceptions.length === 0, exceptions.join(" | "))
} finally {
  chrome.kill(); server.close(); fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
}
console.log(results.every(Boolean) ? `all ${results.length} checks passed` : "FAILED")
process.exit(results.every(Boolean) ? 0 : 1)
