// On a Windows without a WSL distribution: starts the installed app, clicks "Set up WSL 2 for me" and waits until the app
// starts. APP: the installed practorum.exe; OUT: where the pictures go. The app workflow runs it before app-e2e.mjs.
// It adds a distribution: never run it on your own computer. The administrator question and the restart are not in it:
// GitHub's machine is an administrator already and has the Windows parts on.
import { spawn, spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { setTimeout as sleep } from "node:timers/promises"

const { APP, OUT } = process.env
if (!process.env.CI || !APP || !OUT) throw new Error("for the app workflow: set APP and OUT")
fs.mkdirSync(OUT, { recursive: true })
const wsl = (...args) => { const r = spawnSync("wsl.exe", args, { encoding: "utf8", env: { ...process.env, WSL_UTF8: "1" } }); if (r.stderr) console.log("wsl.exe said:", r.stderr.trim()); return r.stdout.trim() }
console.log("before:", wsl("-l", "-v"))
// WSL warns on stderr about a setting it does not know: what it says beside an answer must not change the setup
const config = path.join(os.homedir(), ".wslconfig")
if (fs.existsSync(config)) throw new Error(`${config} is there already`)
fs.writeFileSync(config, "[wsl2]\r\nnosuchsetting=1\r\n")

const app = spawn(APP, [], { stdio: "inherit", env: { ...process.env, PRACTORUM_STATE: fs.mkdtempSync(path.join(os.tmpdir(), "practorum-setup-")),
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9222 --remote-allow-origins=*" } })
let page
for (let i = 0; i < 120 && !page; i++) {
  await sleep(500)
  page = await fetch("http://127.0.0.1:9222/json").then((r) => r.json()).then((l) => l.find((t) => t.type === "page"), () => null)
}
if (!page) throw new Error("the app's window did not come up")
const ws = new WebSocket(page.webSocketDebuggerUrl)
await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no })
const waiting = new Map()
let n = 0
ws.onmessage = (e) => { const m = JSON.parse(e.data); waiting.get(m.id)?.(m); waiting.delete(m.id) }
const send = (method, params = {}) => new Promise((ok) => { const id = ++n; waiting.set(id, ok); ws.send(JSON.stringify({ id, method, params })) })
const run = async (expression) => (await send("Runtime.evaluate", { expression, returnByValue: true })).result?.result?.value
const shot = async (name) => { const png = (await send("Page.captureScreenshot")).result?.data; if (png) fs.writeFileSync(path.join(OUT, `setup-${name}.png`), Buffer.from(png, "base64")) }
const until = async (expression, seconds, what) => {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(1000)) { const v = await run(expression); if (v) return v }
  await shot("failed")
  throw new Error(`${what} after ${seconds} s: ${await run("document.body.innerText")}`)
}

try {
  await until("!!document.querySelector('#runtime-setup')", 90, "no setup button")
  await shot("start")
  // Windows 11 without WSL opens a window of its own when an app starts wsl.exe, so nothing may start it before the click
  const early = spawnSync("tasklist", ["/FI", "IMAGENAME eq wsl.exe"], { encoding: "utf8" }).stdout
  if (/wsl\.exe/i.test(early)) throw new Error(`the app started wsl.exe with no distribution there: ${early}`)
  const t = Date.now()
  await run("document.querySelector('#runtime-setup').click()")
  await until("!!document.querySelector('#runtime-running')", 10, "the button did nothing")
  await shot("running")
  const end = await until("document.querySelector('#runtime-error,#runtime-restart')?.textContent || (!document.querySelector('#runtime-block') && 'started')", 900, "no end")
  await shot("end")
  if (end !== "started") throw new Error(end)
  console.log(`the app started ${Math.round((Date.now() - t) / 1000)} s after the click`)
  const [user, tools] = [wsl("--exec", "id", "-un"), wsl("--exec", "sh", "-c", "for t in python3 bwrap git openssl lsof curl gh; do command -v $t; done")]
  console.log(wsl("-l", "-v"), "\nuser:", user, "\n" + tools)
  if (user === "root" || user.includes(" ") || tools.split("\n").length !== 7) throw new Error("not the user or the tools it should have")
} finally {
  ws.close()
  spawnSync("taskkill", ["/PID", String(app.pid), "/T", "/F"])
  fs.rmSync(config)
}
