// Drives the installed app on Windows (WebView2 over its debug port) or Linux (WebKitWebDriver): no model, no account.
// A run with the built-in fake engine, a chat in its own worktree, diffs, files, the terminal, computer use and
// sign-in against a stand-in server. CI runs it (.github/workflows/app.yml); it needs the app installed and git set up where
// the engine runs.
//
//   APP=<path to the app> REPOS=<repo>[;<repo>] OUT=<folder for screenshots> [DESK_APP=<desk-app.exe>] node desktop/tests/app-e2e.mjs
//
// Each repo is an empty git repo with one commit. The app gets a fresh state folder; nothing of the user's is read.
import { spawn, spawnSync } from "node:child_process"
import { createServer, get } from "node:http"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import process from "node:process"
import { setTimeout as sleep } from "node:timers/promises"

const WIN = process.platform === "win32"
const APP = process.env.APP, OUT = process.env.OUT || path.join(os.tmpdir(), "app-e2e")
const REPOS = (process.env.REPOS || "").split(";").filter(Boolean)
if (!APP || !REPOS.length) throw new Error("set APP and REPOS")
fs.mkdirSync(OUT, { recursive: true })
const STATE = fs.mkdtempSync(path.join(os.homedir(), "practorum-e2e-"))
// as the app's folder picker keeps a folder: resolved (on Windows with the long-path prefix)
const real = (p) => !WIN ? fs.realpathSync(p) : p.startsWith("\\\\") ? "\\\\?\\UNC" + p.slice(1) : "\\\\?\\" + p
const projects = REPOS.map((r, i) => ({ name: `demo-${i + 1}`, repo: real(r), defaults: {} }))
fs.writeFileSync(path.join(STATE, "projects.json"), JSON.stringify({ projects }))
fs.writeFileSync(path.join(STATE, "trusted.json"), JSON.stringify(Object.fromEntries(projects.map((p) => [p.repo, true]))))

// ---- the stand-in account server ----
const CODE = "c".repeat(43), SESSION = "s".repeat(43)
const asked = []
const server = createServer((req, res) => {
  let body = ""
  req.on("data", (d) => { body += d }).on("end", () => {
    asked.push({ path: req.url, body, auth: req.headers.authorization })
    const json = (v) => { res.setHeader("content-type", "application/json"); res.end(JSON.stringify(v)) }
    if (req.url === "/v1/auth/exchange") return json({ session: SESSION, account: { login: "octocat" } })
    if (req.url === "/v1/me") return json({ account: { login: "octocat" }, org: null })
    if (req.url === "/v1/entitlements/token") return json({ token: "not.a.token" })
    res.end("ok")
  })
}).listen(8787, "127.0.0.1")

// ---- the app ----
const env = { ...process.env, PRACTORUM_STATE: STATE, PRACTORUM_API: "http://127.0.0.1:8787",
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9222 --remote-allow-origins=*" }

async function cdp() {
  const app = spawn(APP, [], { env, stdio: "inherit" })
  app.on("exit", (code) => console.log(`app exited: ${code}`))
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
  return {
    async run(body) {
      const m = await send("Runtime.evaluate", { expression: `(async () => { ${body} })()`, awaitPromise: true, returnByValue: true })
      const x = m.result?.exceptionDetails
      if (x) throw new Error(x.exception?.description || String(x.exception?.value ?? x.text))
      return m.result?.result?.value
    },
    async key(key, code) { for (const type of ["rawKeyDown", "keyUp"]) await send("Input.dispatchKeyEvent", { type, key, code: "Key" + key.toUpperCase(), windowsVirtualKeyCode: code, modifiers: 2 }) },
    async click(x, y) { for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) await send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 }) },
    async shot() { return (await send("Page.captureScreenshot")).result?.data },
    async close() { ws.close(); spawnSync("taskkill", ["/PID", String(app.pid), "/T", "/F"]) },
  }
}

async function webdriver() {
  const driver = spawn("WebKitWebDriver", ["--port=4444"], { env: { ...env, TAURI_AUTOMATION: "true", TAURI_WEBVIEW_AUTOMATION: "true" }, stdio: "inherit" })
  await sleep(1500)
  const call = async (method, p, body) => {
    const r = await fetch(`http://127.0.0.1:4444${p}`, { method, body: body && JSON.stringify(body) })
    const v = (await r.json()).value
    if (!r.ok) throw new Error(v?.message || `HTTP ${r.status}`)
    return v
  }
  const { sessionId } = await call("POST", "/session", { capabilities: { alwaysMatch: { "webkitgtk:browserOptions": { binary: APP } } } })
  const s = `/session/${sessionId}`
  await call("POST", `${s}/timeouts`, { script: 180_000 })
  return {
    async run(body) {
      const v = await call("POST", `${s}/execute/async`, { args: [], script:
        `const done = arguments[arguments.length - 1]; (async () => { ${body} })().then((v) => done({ v }), (e) => done({ e: String(e?.message ?? e) }))` })
      if (v?.e) throw new Error(v.e)
      return v?.v
    },
    async key(key) {
      const k = (type, value) => ({ type, value })
      await call("POST", `${s}/actions`, { actions: [{ type: "key", id: "k", actions: [k("keyDown", "\uE009"), k("keyDown", key), k("keyUp", key), k("keyUp", "\uE009")] }] })
    },
    async click(x, y) {
      const m = (type, more) => ({ type, ...more })
      await call("POST", `${s}/actions`, { actions: [{ type: "pointer", id: "m", parameters: { pointerType: "mouse" },
        actions: [m("pointerMove", { x: Math.round(x), y: Math.round(y), origin: "viewport" }), m("pointerDown", { button: 0 }), m("pointerUp", { button: 0 })] }] })
    },
    shot: () => call("GET", `${s}/screenshot`),
    async close() { await call("DELETE", s).catch(() => {}); driver.kill() },
  }
}

// ---- checks ----
let failed = 0
const check = async (name, fn) => {
  const t = Date.now()
  try { const note = await fn(); console.log(`ok    ${name} (${Date.now() - t} ms)${note ? `: ${note}` : ""}`) }
  catch (e) { failed++; console.log(`FAIL  ${name} (${Date.now() - t} ms): ${e.message}`) }
}
const want = (ok, what) => { if (!ok) throw new Error(typeof what === "string" ? what : JSON.stringify(what)?.slice(0, 1500)) }
const app = WIN ? await cdp() : await webdriver()
const CALL_LIMIT = 150_000   // one answer of the app; a native dialog it waits on would hold it for ever
const run = app.run
app.run = (body) => Promise.race([run(body), sleep(CALL_LIMIT, null, { ref: false }).then(() => { throw new Error(`no answer within ${CALL_LIMIT / 1000} s`) })])
const invoke = (cmd, args = {}) => app.run(`return await window.__TAURI__.core.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`)
let shots = 0
const shot = async (name) => {   // a picture is a help, not a check: a driver that gives none does not stop the test
  const png = await Promise.race([app.shot().catch(() => ""), sleep(20_000, "", { ref: false })])
  if (png) fs.writeFileSync(path.join(OUT, `${String(++shots).padStart(2, "0")}-${name}.png`), Buffer.from(png, "base64")); else console.log(`no picture: ${name}`)
}
const text = () => app.run("return document.body?.innerText ?? ''")
const until = async (get, ok, seconds, what) => {
  for (const end = Date.now() + seconds * 1000; ;) {
    const v = await get()
    if (ok(v)) return v
    if (Date.now() > end) throw new Error(`${what} (after ${seconds} s): ${JSON.stringify(v)?.slice(0, 1500)}`)
    await sleep(500)
  }
}
const git = (repo, ...args) => {   // where the engine runs: inside WSL on Windows
  const r = WIN ? spawnSync("wsl.exe", ["--exec", "git", "-C", wslPath(repo), ...args], { encoding: "utf8" })
    : spawnSync("git", ["-C", repo, ...args], { encoding: "utf8" })
  return (r.stdout + r.stderr).trim()
}
const wslPath = (p) => p.startsWith("\\\\") ? "/" + p.split("\\").slice(4).join("/") : `/mnt/${p[0].toLowerCase()}${p.slice(2).replaceAll("\\", "/")}`
const pids = (dir) => ["run.pid", "run.pid.wsl"].map((f) => { try { return fs.readFileSync(path.join(dir, f), "utf8") } catch { return null } })
const engineLog = (dir) => { try { return fs.readFileSync(path.join(dir, "engine.log"), "utf8").slice(-1500) } catch { return "" } }

await check("the app's page is there", () => until(() => app.run("return location.href + ' ' + document.readyState + ' ' + !!window.__TAURI__"),
  (u) => /tauri/.test(u) && u.endsWith("complete true"), 60, "still loading"))
await check("the page loads", () => until(text, (t) => t?.length > 40, 60, "an empty window"))
await check("the runtime is ready", async () => { const r = await invoke("check_runtime"); want(r.ok && r.git && r.sandbox === "", r); return `python ${r.python}` })
await shot("start")

for (const [i, { repo, name }] of projects.entries()) {
  const at = `[${WIN && REPOS[i].startsWith("\\\\") ? "WSL drive" : WIN ? "C: drive" : "home"}]`
  const brief = "f1 :: Say hello :: writefile hello.txt = hello\nf2 :: Say bye :: writefile bye.txt = bye"
  const opts = { allowNoE2e: true, readiness: "off" }
  let space
  await check(`${at} a run builds, checks and merges`, async () => {
    space = await invoke("start_run", { repo, brief, engine: "fake", options: opts })
    const r = await until(() => invoke("read_run", { space }), (r) => !["running", "planning"].includes(r.status), 180, "the run did not end")
    if (r.status !== "done") await sleep(5000)   // what is written after the status says why
    want(r.status === "done" && r.features.every((f) => f.status === "validated"),
      { status: r.status, features: r.features.map((f) => f.status), then: (await invoke("read_run", { space })).status, error: r.error, engine: engineLog(space), files: fs.readdirSync(space), pid: pids(space) })
  })
  await check(`${at} the run is listed`, async () => { const l = await invoke("list_runs", { repo }); want(l.length === 1 && l[0].status === "done", l) })
  await check(`${at} a plan waits for approval, then builds`, async () => {
    const s = await invoke("start_run", { repo, brief: "f3 :: Third :: writefile third.txt = 3", engine: "fake", approve: true, options: opts })
    await until(() => invoke("read_run", { space: s }), (r) => r.status === "awaiting", 120, "no plan to approve")
    await invoke("approve_run", { space: s })
    const r = await until(() => invoke("read_run", { space: s }), (r) => !["running", "awaiting"].includes(r.status), 180, "the build did not end")
    want(r.status === "done", { status: r.status, error: r.error, engine: engineLog(s) })
  })
  await check(`${at} a run stops`, async () => {
    const s = await invoke("start_run", { repo, brief: Array.from({ length: 300 }, (_, n) => `s${n} :: Step ${n} :: writefile s${n}.txt = ${n}`).join("\n"), engine: "fake", options: { ...opts, maxParallel: 1, budgetSteps: 1000 } })
    await until(() => invoke("read_run", { space: s }), (r) => r.features.length > 0, 60, "no plan")
    await invoke("stop_run", { space: s })
    await until(async () => (await invoke("read_run", { space: s })).status, (st) => st === "stopped", 30, "still not stopped")
  })
  await check(`${at} commits and diff of the folder`, async () => {
    const c = await invoke("git_commits", { cwd: repo }); want(c.length >= 1, c)
    const d = await invoke("git_diff", { cwd: repo }); want(typeof (d.diff ?? d.text ?? d.patch) === "string", d)
  })
  await check(`${at} worktrees are listed`, async () => { const w = await invoke("list_worktrees", { repo }); want(w, w); return JSON.stringify(w).slice(0, 300) })
  await check(`${at} files are listed and read`, async () => {
    const l = await invoke("list_files", { cwd: repo }); want(l.includes("README.md"), l.slice(0, 20))
    const f = await invoke("read_file", { root: repo, path: "README.md" }); want(JSON.stringify(f).includes("demo"), f)
  })
  let chat, cwd
  await check(`${at} a chat works in its own worktree`, async () => {
    chat = await invoke("new_chat", { engine: "fake", cwd: repo })
    const ws = await invoke("chat_workspace", { id: chat, mode: "worktree" })
    cwd = ws.cwd
    await invoke("send_chat", { id: chat, message: "hello", engine: "fake", spec: false, autonomy: "high" })
    const c = await until(() => invoke("read_chat", { id: chat }), (c) => JSON.stringify(c).includes("turn_done"), 90, "no answer")
    want(!JSON.stringify(c).includes('"error"'), { c, engine: engineLog(path.join(STATE, "chats", chat)) })
    return cwd
  })
  await check(`${at} the app sees a change in the chat's worktree`, async () => {
    fs.writeFileSync(path.join(cwd, "new.txt"), "one line\n")
    const d = await invoke("git_diff", { cwd }); want(JSON.stringify(d).includes("new.txt"), d)
    await invoke("git_commit", { cwd, message: "Add a line", push: false })
    want(git(REPOS[i], "log", "--all", "--oneline").includes("Add a line"), git(REPOS[i], "log", "--all", "--oneline"))
  })
  await check(`${at} a terminal opens in the folder`, async () => {
    const out = await app.run(`
      const { invoke } = window.__TAURI__.core, { listen } = window.__TAURI__.event
      let text = ""
      let id = null
      // a Windows console asks the terminal where its cursor is before it shows anything; the app's terminal view answers
      const off = await listen("pty-output", (e) => { text += e.payload.data; if (e.payload.data.includes("\\x1b[6n")) invoke("pty_write", { id: e.payload.id, data: "\\x1b[1;1R" }) })
      id = await invoke("pty_open", { cwd: ${JSON.stringify(repo)}, cols: 80, rows: 24 })
      // asked again: WSL sets a new distribution up at its first terminal, and takes no keys meanwhile
      for (let i = 0; i < 15 && !text.includes("e2e-42"); i++) {
        await new Promise((r) => setTimeout(r, 4000))
        await invoke("pty_write", { id, data: "pwd; echo e2e-$((40+2))\\r" })
        await new Promise((r) => setTimeout(r, 500))
      }
      off(); await invoke("pty_close", { id })
      return text`)
    want(out.includes("e2e-42"), out || "no output")
  })
  await check(`${at} the run opens on screen`, async () => {
    await app.run(`window.__TAURI__.event.emit("notification-open", { space: ${JSON.stringify(space)} })`)
    await until(text, (t) => t.includes("Say hello"), 20, "the run is not on screen")
  })
  await shot(`run-${name}`)
}

// computer use: the fake engine files each call (practorum/engine/fake.py `_desk`), the user answers the cards in the window.
// The next card that is not in `asked`, answered with a click as a person gives it; `pick` chooses the answer.
async function answerCard(asked, pick, why) {
  const q = (await until(() => invoke("desk_status"), (rows) => rows.some((r) => r.question && !asked.includes(r.question.id)), 120, why))
    .find((r) => r.question && !asked.includes(r.question.id)).question
  asked.push(q.id)
  const answer = pick(q)
  const at = await until(() => app.run(`const b = document.querySelector('[data-answer="${answer}"]'); if (!b) return null; b.scrollIntoView({ block: "center" });
    if (b.disabled) return null; const r = b.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, text: b.textContent }`), Boolean, 30, `the card has no button ${answer}`)
  if (answer === "allow_app") want(at.text === "Allow in this app", at)
  await shot(`computer-card-${asked.length}`)
  await app.click(at.x, at.y)
  await until(() => invoke("desk_status"), (rows) => !rows.some((r) => r.question?.id === q.id), 20, "the card did not take the click")
  return { q, answer }
}

// Windows: to the test app (desktop/src-tauri/tests-live/desk-app.cs, which prints what was done to it), with the engine in WSL
if (WIN) await check("computer use: a press after the user allowed the app, a Delete that asks again and is denied, and the Stop key", async () => {
  const printed = [], deskApp = spawn(process.env.DESK_APP, [], { stdio: ["ignore", "pipe", "inherit"] })
  deskApp.stdout.on("data", (d) => printed.push(...d.toString().split(/\r?\n/).filter(Boolean)))
  try {
    await sleep(3000)   // its window
    const chat = await invoke("new_chat", { engine: "fake", cwd: projects[0].repo }), dir = path.join(STATE, "chats", chat)
    await invoke("set_chat_computer", { id: chat, on: true, apps: ["desk-app"] })
    const keys = await until(() => invoke("stop_keys"), (k) => k.now === "works", 60, "the Stop key does not work")
    want(keys.choice === "ctrl+alt+.", keys)
    await app.run(`window.__TAURI__.event.emit("notification-open", { chat: ${JSON.stringify(chat)} })`)
    const lines = ['desk see {"app": "desk-app"}', 'desk press {"id": "@Count"}', 'desk press {"id": "@Delete"}', "desk wait stopped", 'desk see {"app": "desk-app"}']
    await invoke("send_chat", { id: chat, message: lines.join("\n"), engine: "fake", spec: false, autonomy: "high" })
    // each card as the user sees it: the app's first use is allowed for the app, the Delete is denied
    const asked = []
    for (let denied = false; !denied;) {
      const { q, answer } = await answerCard(asked, (q) => /Delete/.test(q.text) ? "deny" : q.answers.includes("allow_app") ? "allow_app" : "allow_once",
        `no card (the test app printed: ${printed.join(" | ")})`)
      denied = answer === "deny"
      want(asked.length > 1 || answer === "allow_app", { first: q })
      if (!denied) await until(async () => printed, (p) => p.includes("pressed name=Count 1"), 60, "the test app did not print the press")
    }
    await sleep(2000)
    want(!printed.includes("deleted") && printed.filter((l) => l.startsWith("pressed")).length === 1, printed)
    // the Stop key, from any app: as a person presses it
    const press = `Add-Type -Name K -Namespace W -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);';
      foreach ($k in 0x11, 0x12, 0xBE) { [W.K]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }; foreach ($k in 0xBE, 0x12, 0x11) { [W.K]::keybd_event($k, 0, 2, [UIntPtr]::Zero) }`
    spawnSync("powershell.exe", ["-NoProfile", "-Command", press])
    await until(() => invoke("read_chat", { id: chat }), (c) => c.meta?.computer?.on === false, 20, "the Stop key did not stop it")
    fs.writeFileSync(path.join(dir, "stopped"), "")
    const c = await until(() => invoke("read_chat", { id: chat }), (c) => JSON.stringify(c).includes("turn_done"), 120, "the turn did not end")
    const said = JSON.stringify(c).match(/(see|press|release): (ok|refused)/g)
    want(said?.join() === "see: ok,press: ok,press: refused,see: refused", { said, printed, engine: engineLog(dir) })
    want(printed.filter((l) => /^(pressed|deleted)/.test(l)).join() === "pressed name=Count 1", printed)
  } finally { deskApp.kill() }
})

// Linux, X11 under Xvfb: the system's Text Editor, and "Desk Test", a Python app installed with its own menu entry (app.yml):
// its program runs every Python app, so it has no id of its own. There is no login session here, so a stand-in for the
// desktop's screen saver says that the screen is not locked.
const SAVER = `from gi.repository import Gio, GLib
X = '<node><interface name="org.freedesktop.ScreenSaver"><method name="GetActive"><arg type="b" direction="out"/></method></interface></node>'
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
bus.register_object("/org/freedesktop/ScreenSaver", Gio.DBusNodeInfo.new_for_xml(X).interfaces[0], lambda *a: a[-1].return_value(GLib.Variant("(b)", (False,))), None, None)
Gio.bus_own_name_on_connection(bus, "org.freedesktop.ScreenSaver", Gio.BusNameOwnerFlags.NONE, None, None)
GLib.MainLoop().run()`
if (!WIN) await check("computer use: text set in the Text Editor after the user allowed it, a Python app refused, and the Stop key", async () => {
  const editor = ["gnome-text-editor", "gedit"].find((p) => fs.existsSync(`/usr/bin/${p}`))
  want(editor, "no Text Editor here")
  const started = [spawn("python3", ["-c", SAVER], { stdio: "inherit" }), spawn(editor, [], { stdio: "ignore" }),
    spawn("/usr/bin/python3", [path.resolve("desktop/src-tauri/tests-live/desk-app-gtk.py"), "3"], { stdio: "ignore" })]
  try {
    await sleep(3000)   // their windows
    const chat = await invoke("new_chat", { engine: "fake", cwd: projects[0].repo }), dir = path.join(STATE, "chats", chat)
    const python = await invoke("set_chat_computer", { id: chat, on: true, apps: ["python3"] }).then(() => "saved", (e) => String(e))
    want(/deny list/.test(python), python)   // the interpreter itself is never listed
    await invoke("set_chat_computer", { id: chat, on: true, apps: ["Text Editor", "Desk Test"] })
    const keys = await until(() => invoke("stop_keys"), (k) => k.now === "works", 60, "the Stop key does not work")
    want(keys.choice === "ctrl+alt+.", keys)
    await app.run(`window.__TAURI__.event.emit("notification-open", { chat: ${JSON.stringify(chat)} })`)
    const lines = ['desk see {"app": "Text Editor"}', 'desk set_text {"id": "@textarea", "text": "Written in the background 42"}',
      'desk see {"app": "Desk Test"}', "desk wait stopped", 'desk see {"app": "Text Editor"}']
    await invoke("send_chat", { id: chat, message: lines.join("\n"), engine: "fake", spec: false, autonomy: "high" })
    // each line the agent said: the tool, ok or refused, and the app's sentence
    const said = async () => JSON.stringify(await invoke("read_chat", { id: chat })).match(/(see|set_text): (ok|refused): [^"\\]*/g) ?? []
    // the first use of the Text Editor is allowed for the app; any other card is answered once, and counted
    const asked = []
    for (const end = Date.now() + 180_000; (await said()).length < 3;) {
      want(Date.now() < end, { said: await said(), cards: asked.length, engine: engineLog(dir) })
      if ((await invoke("desk_status")).some((r) => r.question && !asked.includes(r.question.id)))
        await answerCard(asked, (q) => q.answers.includes("allow_app") ? "allow_app" : "allow_once", "the card went away")
      else await sleep(500)
    }
    want(asked.length === 1, { cards: asked.length, said: await said() })
    // the Stop key, from any app: as a person presses it
    spawnSync("xdotool", ["key", "ctrl+alt+period"])
    await until(() => invoke("read_chat", { id: chat }), (c) => c.meta?.computer?.on === false, 20, "the Stop key did not stop it")
    fs.writeFileSync(path.join(dir, "stopped"), "")
    await until(() => invoke("read_chat", { id: chat }), (c) => JSON.stringify(c).includes("turn_done"), 120, "the turn did not end")
    const all = await said()
    want(all.map((l) => l.split(": ").slice(0, 2).join(": ")).join() === "see: ok,set_text: ok,see: refused,see: refused" && all[1] === "set_text: ok: Done."
      && /never used by an agent/.test(all[2]), { said: all, engine: engineLog(dir) })
  } finally { started.forEach((p) => p.kill()) }
})

for (const [cmd, args] of [["diagnostics", {}], ["setup_status", {}], ["list_automations", {}], ["preview_schedule", { text: "every day at 9" }],
  ["read_stats", {}], ["list_ports", {}], ["open_in_apps", {}], ["project_readiness", { repo: projects[0].repo, refresh: true, engine: "fake" }], ["disk_space", { path: projects[0].repo }]]) {
  await check(`${cmd} answers`, async () => JSON.stringify(await invoke(cmd, args))?.slice(0, 400))
}
for (const [i, { repo }] of projects.entries()) await check(`[project ${i + 1}] a track's lead agent sees how its run ended`, async () => {
  const { id } = await invoke("create_track", { name: "e2e", goal: "Say hello", repo, engine: "claude-code", template: "triage" })
  const dir = path.join(STATE, "tracks", id), space = (await invoke("list_runs", { repo })).find((r) => r.status === "done").space
  const intro = fs.readFileSync(path.join(dir, "intro.md"), "utf8"); want(!WIN || !/[a-z]:\\|\\\\/i.test(intro), intro)   // a Windows path means nothing to the agent
  fs.appendFileSync(path.join(dir, "work.jsonl"), JSON.stringify({ at: Date.now() / 1000, kind: "run", id: space, title: "hello" }) + "\n")   // as the app writes a start
  const here = WIN ? wslPath : (p) => p, c = ["sh", "-c", "(cat; sleep 3) | python3 -I $0 --dir $1", here(path.resolve("practorum/track_mcp.py")), here(dir)]   // it answers while its input is open
  const input = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "read_status", arguments: { id: space } } }) + "\n"
  const r = spawnSync(WIN ? "wsl.exe" : c.shift(), WIN ? ["--exec", ...c] : c, { encoding: "utf8", input, timeout: 60_000 })
  const said = JSON.parse(r.stdout || "{}").result?.content?.[0]?.text ?? ""
  want(/"status": ?"done"/.test(said) && /validated/.test(said), r.stdout + r.stderr)
  await invoke("delete_track", { id })
})
await check("a run's secret reaches its commands, and shows in no environment of the engine and no record", async () => {
  const repo = projects[0].repo, secret = "hunter-e2e-4242", at = (WIN ? wslPath(REPOS[0]) : repo).replaceAll("%", "%25").replaceAll("/", "%2F").replaceAll("\\", "%5C").replaceAll(":", "%3A")
  const setup = path.join(STATE, "worktrees", `${at}.json`)
  await invoke("save_run_secret", { name: "E2E_TOKEN", value: secret, kinds: ["build"], repos: [repo] })
  fs.mkdirSync(path.dirname(setup), { recursive: true })
  fs.writeFileSync(setup, JSON.stringify({ copy: [], setup: `echo "got $E2E_TOKEN"; test "$E2E_TOKEN" = ${secret.slice(0, 6)}""${secret.slice(6)} && sleep 8` }))   // as the app's settings save it, after a native dialog
  const s = await invoke("start_run", { repo, brief: "f7 :: Seven :: writefile seven.txt = 7", engine: "fake", options: { allowNoE2e: true, readiness: "off" } })
  const pid = await until(() => pids(s)[WIN ? 1 : 0], Boolean, 60, "no engine")
  const c = ["cat", `/proc/${pid.trim()}/environ`], seen = WIN ? spawnSync("wsl.exe", ["--exec", ...c], { encoding: "utf8" }) : spawnSync(c[0], c.slice(1), { encoding: "utf8" })
  want(seen.stdout.includes("PATH="), `the engine's environment was not read: ${seen.stderr}`)
  want(!seen.stdout.includes(secret), "the secret is in the engine's environment")
  const r = await until(() => invoke("read_run", { space: s }), (r) => !["running", "planning"].includes(r.status), 120, "the run did not end")
  want(r.status === "done", { status: r.status, error: r.error, engine: engineLog(s) })
  const files = fs.readdirSync(s, { recursive: true }).map((f) => path.join(s, f)).filter((f) => fs.statSync(f).isFile()).map((f) => [f, fs.readFileSync(f, "utf8")])
  want(files.some(([, t]) => t.includes("got [redacted]")), "the setup command is not in the records")
  want(!files.some(([, t]) => t.includes(secret)), files.filter(([, t]) => t.includes(secret)).map(([f]) => f))
  const left = path.join(STATE, "mcp"); want(!fs.existsSync(left) || !fs.readdirSync(left).some((f) => fs.readFileSync(path.join(left, f), "utf8").includes(secret)), "a file with the secret is left")
  fs.rmSync(setup); await invoke("delete_run_secret", { name: "E2E_TOKEN" })
})
await check("a secret hidden from the agent reaches a run's commands only as a placeholder", async () => {
  const repo = projects[0].repo, secret = "sk_test_" + "e2e4242madeup4242madeup4242", at = (WIN ? wslPath(REPOS[0]) : repo).replaceAll("%", "%25").replaceAll("/", "%2F").replaceAll("\\", "%5C").replaceAll(":", "%3A")
  const setup = path.join(STATE, "worktrees", `${at}.json`)
  const [entry] = (await invoke("save_run_secret", { name: "E2E_HIDDEN", value: secret, kinds: ["build"], repos: [repo], hidden: { hosts: ["api.secret.test"], header: "Authorization" } })).filter((x) => x.name === "E2E_HIDDEN")
  want(entry.hidden?.hosts?.[0] === "api.secret.test" && !JSON.stringify(entry).includes(secret), entry)
  fs.mkdirSync(path.dirname(setup), { recursive: true })
  fs.writeFileSync(setup, JSON.stringify({ copy: [], setup: `test "\${#E2E_HIDDEN}" = ${secret.length} && test "$E2E_HIDDEN" != ${secret.slice(0, 10)}""${secret.slice(10)} && echo "a placeholder came"` }))
  const s = await invoke("start_run", { repo, brief: "f8 :: Eight :: writefile eight.txt = 8", engine: "fake", options: { allowNoE2e: true, readiness: "off" } })
  const r = await until(() => invoke("read_run", { space: s }), (r) => !["running", "planning"].includes(r.status), 120, "the run did not end")
  const files = fs.readdirSync(s, { recursive: true }).map((f) => path.join(s, f)).filter((f) => fs.statSync(f).isFile()).map((f) => [f, fs.readFileSync(f, "utf8")])
  const warnings = files.filter(([f]) => f.endsWith(".jsonl")).flatMap(([, t]) => t.split("\n").filter((l) => /"event": ?"warning"/.test(l)))
  want(r.status === "done", { status: r.status, error: r.error, warnings, engine: engineLog(s) })
  want(files.some(([, t]) => t.includes("a placeholder came")) && !files.some(([, t]) => t.includes(secret)), files.map(([f]) => f))
  fs.rmSync(setup); await invoke("delete_run_secret", { name: "E2E_HIDDEN" })
})
await check("an automation is made, listed, run and deleted", async () => {
  await invoke("create_automation", { kind: "cron", repo: projects[0].repo, brief: "f9 :: Nine :: writefile nine.txt = 9", name: "e2e-nightly", engine: "fake", at: "03:00" })
  const l = await invoke("list_automations"); want(l.some((a) => a.name === "e2e-nightly"), l)
  const repo = projects[0].repo
  const timer = () => {
    const c = ["systemctl", "--user", "start", "com.practorum.e2e-nightly.service"]
    const r = spawnSync(WIN ? "wsl.exe" : c.shift(), WIN ? ["--exec", ...c] : c, { encoding: "utf8" })
    want(r.status === 0, `systemd: ${r.stdout}${r.stderr}`)
  }
  // what its timer starts (a file systemd refuses shows here), then the app's button
  for (const start of [timer, () => invoke("run_automation", { name: "e2e-nightly" })]) {
    const before = new Set((await invoke("list_runs", { repo })).map((r) => r.space))
    await start()   // the engine starts this run itself, inside WSL on Windows
    const mine = async () => (await invoke("list_runs", { repo })).find((r) => !before.has(r.space))
    // this brief has no end-to-end check, so its planning ends with that: the record shows the engine ran
    const ended = await until(async () => { const r = await mine(); return r && r.status !== "running" ? invoke("read_run", { space: r.space }) : r },
      (r) => r && r.status !== "running", 60, "its run did not start or end").catch(async (e) => {
      const dir = path.join(STATE, "automations"), logs = fs.readdirSync(dir, { recursive: true }).filter((f) => /log|json/.test(f) && fs.statSync(path.join(dir, f)).isFile())
      throw new Error(`${e.message} ${JSON.stringify(await invoke("automation_history", { name: "e2e-nightly" }))} ${logs.map((f) => `${f}: ${fs.readFileSync(path.join(dir, f), "utf8").slice(-600)}`).join(" | ")}`)
    })
    want(/end-to-end/.test(ended.error), { status: ended.status, error: ended.error, engine: engineLog(ended.space) })
    await until(() => invoke("automation_history", { name: "e2e-nightly" }), (h) => h.some((x) => x.space && x.space.endsWith(path.basename(ended.space))), 20, "the run is not in its history")
    fs.rmSync(path.join(STATE, "automations", "e2e-nightly.last"), { force: true })   // a run right after another one is skipped
  }
  await invoke("delete_automation", { name: "e2e-nightly" })
})
if (!WIN) await check("loops keep going while the app is closed: systemd takes the job", async () => {
  want(await invoke("set_background_loops", { on: true }), "not on")
  const r = spawnSync("systemctl", ["--user", "start", "dev.practorum.desktop.loops.service"], { encoding: "utf8" })
  want(r.status === 0, r.stderr)
  want(!(await invoke("set_background_loops", { on: false })), "still on")
})
await check("sign-in from inside the app", async () => {
  await invoke("account_sign_in")
  want((await invoke("account_status")).signingIn, "the sign-in did not start")
  await until(() => asked, (a) => a.some((r) => r.path.startsWith("/v1/auth/github/start?")), 30, "the browser did not open the sign-in page")
  const link = `practorum://auth?code=${CODE}`
  const r = WIN ? spawnSync("rundll32.exe", ["url.dll,FileProtocolHandler", link]) : spawnSync("xdg-open", [link], { encoding: "utf8", timeout: 20_000 })   // no app for the link: it opens a browser and stays
  const s = await until(() => invoke("account_status"), (s) => s.signedIn, 30, `the answer did not reach the app (opener ${r.status} ${r.stderr || ""})`)
  want(s.login === "octocat", s)
  const x = JSON.parse(asked.find((r) => r.path === "/v1/auth/exchange").body); want(x.code === CODE && x.verifier.length === 43, x)
})
await check("sign-out", async () => { await invoke("account_sign_out"); want(!(await invoke("account_status")).signedIn, "still signed in") })
await shot("end")
await check("a page in the preview gets its cookie back, and another program does not get it", async () => {
  const seen = []
  const srv = createServer((q, a) => {
    seen.push([q.url.split("?")[0], q.headers.cookie || ""])
    a.setHeader("Set-Cookie", "who=me; HttpOnly"); a.setHeader("Content-Type", "text/html")
    a.end(q.url.startsWith("/page") ? "<script>setTimeout(() => fetch('/again'), 300)</script>" : "ok")
  })
  await new Promise((r) => srv.listen(0, "127.0.0.1", r))
  try {
    const url = await invoke("preview_proxy", { target: `http://127.0.0.1:${srv.address().port}/page` })
    await app.run(`const f = document.createElement("iframe"); f.id = "e2e-preview"; f.src = ${JSON.stringify(url)}; document.body.append(f)`)
    await until(() => seen.find(([u]) => u === "/again"), Boolean, 30, "the page did not load")
    want(seen.find(([u]) => u === "/again")[1].includes("who=me"), seen)
    if (!WIN) {   // on Windows builds run in WSL, which does not reach this address
      await new Promise((ok, no) => get(new URL("/thief", url), { headers: { "Sec-Fetch-Site": "same-origin" } }, (r) => { r.resume(); r.on("end", ok) }).on("error", no))
      want(seen.find(([u]) => u === "/thief")?.[1] === "", seen)
    }
    await app.run(`document.getElementById("e2e-preview").remove()`)
    return JSON.stringify(seen)
  } finally { srv.close() }
})
await check("a page in the preview and the app hear each other", async () => {
  const srv = createServer((q, a) => { a.setHeader("Content-Type", "text/html"); a.end("<title>e2e</title><p>needle</p><script>console.log('from the page')</script>") })
  await new Promise((r) => srv.listen(0, "127.0.0.1", r))
  try {
    const url = await invoke("preview_proxy", { target: `http://127.0.0.1:${srv.address().port}/` })
    await app.run(`window.__e2eHeard = []; addEventListener("message", (e) => { if (e.data?.practorumPreview === 1) window.__e2eHeard.push(e.data) });
      const f = document.createElement("iframe"); f.id = "e2e-heard"; f.src = ${JSON.stringify(url)}; document.body.append(f)`)
    const heard = (kind) => until(() => app.run(`return JSON.stringify(window.__e2eHeard.find((m) => m.kind === ${JSON.stringify(kind)}) || null)`).then(JSON.parse), Boolean, 30, `the page's "${kind}" did not reach the app`)
    want((await heard("console")).text.includes("from the page"), "another console line")
    await app.run(`document.getElementById("e2e-heard").contentWindow.postMessage({ practorumPreview: 1, kind: "find", q: "needle" }, "*")`)
    const found = await heard("find-result")
    await app.run(`document.getElementById("e2e-heard").remove()`)
    return JSON.stringify(found)
  } finally { srv.close() }
})
await check("Ctrl+K opens the search", async () => {
  await app.key("k", 75)
  await until(() => app.run("return !!document.querySelector('[cmdk-input]')"), Boolean, 10, "it did not open")
  await shot("search")
})
await app.close()
server.close()
console.log(failed ? `${failed} failed` : "all passed")
process.exit(failed ? 1 : 0)
