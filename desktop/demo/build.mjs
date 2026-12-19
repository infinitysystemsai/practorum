// Builds the demo: the app's UI with relative paths, the scripted bridge in front of it, and the example project's data.
// Output: demo/dist (a static folder; open it from any web server). Usage: `node demo/build.mjs` from desktop/.
import { execFileSync } from "node:child_process"
import fs from "node:fs"
import path from "node:path"
import { fileURLToPath } from "node:url"

const here = path.dirname(fileURLToPath(import.meta.url))
const out = path.join(here, "dist")
execFileSync("npx", ["vite", "build", "--base", "./", "--outDir", out, "--emptyOutDir"], { cwd: path.join(here, "../ui"), stdio: "inherit" })
fs.copyFileSync(path.join(here, "bridge.js"), path.join(out, "bridge.js"))
for (const f of ["data.json", "start.js", "demo.css"]) fs.copyFileSync(path.join(here, f), path.join(out, f))
const page = path.join(out, "index.html")
let html = fs.readFileSync(page, "utf8")
if (!html.includes("bridge.js")) html = html.replace("<head>", '<head>\n    <script src="./bridge.js"></script>\n    <link rel="stylesheet" href="./demo.css">')
if (!html.includes("start.js")) html = html.replace("</body>", '  <script src="./start.js"></script>\n  </body>')
fs.writeFileSync(page, html)
console.log("demo built:", out)
