// Writes ui/dist/THIRD-PARTY-NOTICES.txt: the licence texts of every crate and npm package the app ships (Settings ›
// Diagnostics shows it). Runs after the UI build of an app bundle; run by hand: `node scripts/notices.mjs` in desktop/.
// shortcut: the npm list is the whole production tree, so it also names build tools that do not ship.
import { execFileSync } from "node:child_process"
import fs from "node:fs"
import path from "node:path"
import { fileURLToPath } from "node:url"

const DESKTOP = path.join(path.dirname(fileURLToPath(import.meta.url)), ".."), UI = path.join(DESKTOP, "ui"), TAURI = path.join(DESKTOP, "src-tauri")
const run = (cmd, args, cwd) => execFileSync(cmd, args, { cwd, encoding: "utf8", maxBuffer: 256 << 20, shell: process.platform === "win32" })
const texts = (dir) => fs.statSync(dir, { throwIfNoEntry: false })?.isDirectory() ? fs.readdirSync(dir).filter((f) => /^(licen[cs]e|copying|notice|unlicense|copyright)/i.test(f) && fs.statSync(path.join(dir, f)).isFile())
  .sort().map((f) => fs.readFileSync(path.join(dir, f), "utf8").replace(/\r\n/g, "\n").trim()).filter(Boolean) : []

// crates linked into this platform's binary: normal dependencies only, from the app's own crate down
function crates() {
  const host = /host: (\S+)/.exec(run("rustc", ["-vV"], TAURI))[1]
  const meta = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", host], TAURI))
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n])), seen = new Set(), todo = [meta.resolve.root]
  while (todo.length) {
    const id = todo.pop()
    if (seen.has(id)) continue
    seen.add(id)
    for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) todo.push(d.pkg)
  }
  return meta.packages.filter((p) => seen.has(p.id) && p.id !== meta.resolve.root)
    .map((p) => ({ name: p.name, version: p.version, licence: p.license || "see its text", source: p.repository || `https://crates.io/crates/${p.name}`, texts: texts(path.dirname(p.manifest_path)) }))
}

function packages() {
  return run("npm", ["ls", "--omit=dev", "--all", "--parseable"], UI).split("\n").map((d) => d.trim()).filter((d) => d.includes("node_modules"))
    .map((d) => [d, JSON.parse(fs.readFileSync(path.join(d, "package.json"), "utf8"))])
    .map(([d, p]) => ({ name: p.name, version: p.version, licence: typeof p.license === "string" ? p.license : "see its text", source: `https://www.npmjs.com/package/${p.name}`, texts: texts(d) }))
}

const rust = crates(), npm = packages(), list = [...new Map([...rust, ...npm].map((p) => [`${p.name} ${p.version}`, p])).values()].sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version))
if (rust.length < 100 || npm.length < 100) throw new Error(`too few components found (${rust.length} crates, ${npm.length} packages)`)
const byText = new Map()
for (const p of list) for (const t of p.texts) byText.set(t, [...(byText.get(t) || []), `${p.name} ${p.version}`])
const python = path.join(TAURI, "python", "lib"), py = fs.existsSync(python) ? fs.readdirSync(python).flatMap((d) => texts(path.join(python, d))) : []
for (const t of py) byText.set(t, ["Python (the app's own copy)"])
const line = "=".repeat(80)
const own = (f) => fs.readFileSync(path.join(DESKTOP, "..", f), "utf8").trim()
const out = `${own("NOTICE")}

Source: https://github.com/infinitysystemsai/practorum

Third-party software in Practorum

Practorum includes the software below. Each part stays under its own licence. The source of every crate and package is at
the address next to it; Practorum ships them unmodified.

- elkjs: used here under GPL-3.0-or-later.
- DOMPurify: used here under Apache-2.0.
- KaTeX fonts: Copyright (c) 2009-2010 Design Science, Inc., Copyright (c) 2014-2018 Khan Academy, with Reserved Font Name
  KaTeX. SIL Open Font License 1.1 (https://openfontlicense.org), the same text as the Geist fonts' below.
- The Rust standard library: MIT OR Apache-2.0 (https://github.com/rust-lang/rust).
- Freefall 0.3.0: the risk word lists of computer use (desktop/src-tauri/src/desk/risk.rs) and parts of its drivers are ported
  from it, under the MIT licence below: for macOS desk/mac/mod.rs, ax.rs and read.rs; for Windows desk/win/act.rs, input.rs,
  picture.rs, rules.rs, uia.rs and windows.rs; for Linux desk/linux/atspi.rs, portal.rs, read.rs, rules.rs, screen.rs and
  x11.rs. Each of these files says what it took.

Freefall: MIT License. Copyright (c) 2026 Freefall contributors

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation
files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy,
modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

${list.map((p) => `${p.name} ${p.version} · ${p.licence} · ${p.source}`).join("\n")}

${[...byText].map(([t, who]) => `${line}\n${[...new Set(who)].join(", ")}\n${line}\n\n${t}\n`).join("\n")}
${line}
Practorum
${line}

${own("LICENSE")}
`
fs.writeFileSync(path.join(UI, "dist", "THIRD-PARTY-NOTICES.txt"), out)
const bare = list.filter((p) => !p.texts.length)
console.log(`notices: ${rust.length} crates, ${npm.length} packages, ${byText.size} texts, ${Math.round(out.length / 1024)} KB; no text of their own: ${bare.length}`)
if (process.argv.includes("-v")) console.log(bare.map((p) => `${p.name} ${p.version} ${p.licence}`).join("\n"))
