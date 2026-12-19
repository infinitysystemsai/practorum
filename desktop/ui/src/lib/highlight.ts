// Syntax colors for the diff view. Loaded with import() when a diff opens, so the main bundle stays small.
import hljs from "highlight.js/lib/core"
import bash from "highlight.js/lib/languages/bash"
import c from "highlight.js/lib/languages/c"
import cpp from "highlight.js/lib/languages/cpp"
import css from "highlight.js/lib/languages/css"
import dockerfile from "highlight.js/lib/languages/dockerfile"
import go from "highlight.js/lib/languages/go"
import ini from "highlight.js/lib/languages/ini"
import java from "highlight.js/lib/languages/java"
import javascript from "highlight.js/lib/languages/javascript"
import json from "highlight.js/lib/languages/json"
import kotlin from "highlight.js/lib/languages/kotlin"
import markdown from "highlight.js/lib/languages/markdown"
import python from "highlight.js/lib/languages/python"
import ruby from "highlight.js/lib/languages/ruby"
import rust from "highlight.js/lib/languages/rust"
import scss from "highlight.js/lib/languages/scss"
import sql from "highlight.js/lib/languages/sql"
import swift from "highlight.js/lib/languages/swift"
import typescript from "highlight.js/lib/languages/typescript"
import xml from "highlight.js/lib/languages/xml"
import yaml from "highlight.js/lib/languages/yaml"
import "./highlight.css"

const LANGS = { bash, c, cpp, css, dockerfile, go, ini, java, javascript, json, kotlin, markdown, python, ruby, rust, scss, sql, swift, typescript, xml, yaml }
for (const [name, lang] of Object.entries(LANGS)) hljs.registerLanguage(name, lang)

const EXT: Record<string, string> = {
  sh: "bash", bash: "bash", zsh: "bash", c: "c", h: "c", cc: "cpp", cpp: "cpp", hpp: "cpp", css: "css", go: "go",
  toml: "ini", ini: "ini", cfg: "ini", java: "java", js: "javascript", jsx: "javascript", mjs: "javascript", cjs: "javascript",
  json: "json", kt: "kotlin", md: "markdown", py: "python", rb: "ruby", rs: "rust", scss: "scss", sql: "sql", swift: "swift",
  ts: "typescript", tsx: "typescript", mts: "typescript", html: "xml", xml: "xml", svg: "xml", vue: "xml", yml: "yaml", yaml: "yaml",
}

/** A function that colors one line of this file as HTML (hljs escapes the text), or null for an unknown kind of file.
 *  shortcut: line by line, so a block comment or string over several lines is colored only on its first line;
 *  highlight each hunk as a whole and split the HTML by line if that shows up. */
export function highlighter(path: string): ((line: string) => string) | null {
  const name = path.split("/").pop() || ""
  const lang = name === "Dockerfile" ? "dockerfile" : EXT[name.split(".").pop()?.toLowerCase() || ""]
  return lang ? (line) => hljs.highlight(line, { language: lang, ignoreIllegals: true }).value : null
}

/** The message box's text as Markdown-colored HTML (hljs escapes the text). */
export const markdownHtml = (s: string) => hljs.highlight(s, { language: "markdown", ignoreIllegals: true }).value
