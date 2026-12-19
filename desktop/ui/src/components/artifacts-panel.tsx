import { useEffect, useMemo, useRef, useState } from "react"
import { Copy, ExternalLink, FileMinus, FilePen, FilePlus, Link2, X } from "lucide-react"
import { Button } from "@/components/ui/button"
import { DocReview, type Note } from "@/components/doc-review"
import { FindBar, usePaneFind } from "@/components/find-bar"
import { Markdown } from "@/components/markdown"
import { copyText } from "@/components/session-tools"
import type { AgentRecord } from "@/components/transcript"
import { invoke, openUrl } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { joinPath, unixPath } from "@/lib/format"
import { t } from "@/lib/i18n"
import { toastError, errorText } from "@/lib/errors"

/** A file the agent created, edited or deleted, from its tool records. `rel`: its path inside the folder, else null. */
export type Artifact = { path: string; rel: string | null; action: "created" | "edited" | "deleted"; times: number; ts?: string }

const WORKTREE = /\/\.practorum\/[^/]+\/worktrees\/[^/]+\/(.+)$/  // a run's feature checkout: the same file in the repo

/** Where `path` is inside `root`: relative paths as they are, absolute ones under it, a run worktree's by its repo path. */
export function relTo(path: string, root: string): string | null {
  path = unixPath(path)
  if (!path.startsWith("/")) return path.replace(/^\.\//, "") || null
  const r = unixPath(root).replace(/\/+$/, "")
  if (r && path.startsWith(r + "/") && !WORKTREE.test(path.slice(r.length))) return path.slice(r.length + 1)
  return path.match(WORKTREE)?.[1] || null
}

/** The files a chat's or a run's tool records changed, newest first: claude Write / Edit / MultiEdit, codex file changes.
 *  A call that failed changed nothing. A subagent's edits count too. */
export function artifactsOf(records: AgentRecord[], root: string): Artifact[] {
  const failed = new Set(records.filter((m) => m.event === "tool_result" && m.ok === false && m.id).map((m) => m.id))
  const seen = new Map<string, Artifact>()
  const put = (path: string, kind: string, ts?: string) => {
    if (!path) return
    const was = seen.get(path)
    const action = kind === "delete" ? "deleted" : was ? (was.action === "deleted" ? "created" : was.action) : kind === "add" ? "created" : "edited"
    seen.delete(path)  // re-insert: the latest change last
    seen.set(path, { path, rel: relTo(path, root), action, times: (was?.times || 0) + 1, ts })
  }
  for (const m of records) {
    if (m.event !== "tool_call" || m.ok === false || (m.id && failed.has(m.id))) continue
    if (m.diff?.path && ["Write", "Edit", "MultiEdit", "NotebookEdit"].includes(m.name || "")) put(m.diff.path, m.name === "Write" ? "add" : "update", m.ts)
    else if (m.name === "Edit" && !m.diff && m.detail)  // codex: "add a.py, update b.py, delete c.txt"
      for (const part of m.detail.split(", ")) { const [, kind, p] = part.match(/^(\w+) (.+)$/) || []; if (p) put(p, kind, m.ts) }
  }
  return [...seen.values()].reverse()
}

/** What kind of file it is, for the panel's groups. */
export function fileKind(a: Artifact): "spec" | "doc" | "image" | "code" {
  const p = a.rel || a.path
  if (/\.(png|jpe?g|gif|webp|svg)$/i.test(p)) return "image"
  if (/(^|\/)(specs?|plans?)\/[^/]+\.(md|mdx|markdown)$/i.test(p) || /(^|\/)[^/]*spec[^/]*\.(md|mdx|markdown)$/i.test(p)) return "spec"
  if (/\.(md|mdx|markdown|txt|rst|adoc)$/i.test(p)) return "doc"
  return "code"
}

const LINKS: [RegExp, (m: RegExpMatchArray) => string][] = [
  [/https:\/\/github\.com\/([\w.-]+)\/([\w.-]+)\/(?:pull|issues)\/(\d+)/g, (m) => `${m[1]}/${m[2]}#${m[3]}`],
  [/https:\/\/linear\.app\/[\w-]+\/issue\/([A-Z][A-Z0-9]*-\d+)[\w/-]*/g, (m) => m[1]],
  [/https:\/\/[\w-]+\.atlassian\.net\/browse\/([A-Z][A-Z0-9]*-\d+)/g, (m) => m[1]],
]
/** Pull request and issue links in the chat's text and tool output, first seen first, each once. */
export function linksOf(records: AgentRecord[]): { url: string; label: string }[] {
  const out = new Map<string, string>()
  for (const m of records) for (const text of [m.text, m.output]) {
    if (!text) continue
    const found: [number, string, string][] = []
    for (const [re, label] of LINKS) for (const x of text.matchAll(re)) found.push([x.index ?? 0, x[0], label(x)])
    for (const [, url, label] of found.sort((a, b) => a[0] - b[0])) if (!out.has(url)) out.set(url, label)
  }
  return [...out].map(([url, label]) => ({ url, label }))
}

const KINDS = [["spec", "Plans"], ["doc", "Docs"], ["image", "Images"], ["code", "Code"]] as const

const IMAGE = /\.(png|jpe?g|gif|webp)$/i, MD = /\.(md|markdown|mdx)$/i
const ICON = { created: FilePlus, edited: FilePen, deleted: FileMinus }

/** One file shown: rendered Markdown, an image, or text with line numbers (the core reads only inside the folder). */
/** With onComments, a Markdown file takes comment threads (kept per file) whose open ones it hands over. */
export function FilePreview({ root, rel, onComments }: { root: string; rel: string; onComments?: (notes: Note[]) => Promise<boolean> }) {
  const [shown, setShown] = useState<{ text?: string; image?: string; error?: string } | null>(null)
  const want = useRef("")
  useEffect(() => {
    want.current = root + rel; setShown(null)
    const read = IMAGE.test(rel) ? invoke<string>("read_image", { root, path: rel }).then((image) => ({ image }))
      : invoke<string>("read_file", { root, path: rel }).then((text) => ({ text }))
    read.catch((e) => ({ error: errorText(e) })).then((s) => { if (want.current === root + rel) setShown(s) })
  }, [root, rel])
  if (!shown) return <p className="p-2 text-muted-foreground">{t("Loading…")}</p>
  if (shown.error) return <p className="artifact-error p-2 text-muted-foreground">{shown.error.replace(/^./, (c) => c.toUpperCase())}</p>
  if (shown.image) return <img src={shown.image} alt={rel} className="m-auto max-h-full max-w-full object-contain p-2" />
  if (MD.test(rel) && onComments) return <div className="artifact-md p-3"><DocReview doc={joinPath(root, rel)} text={shown.text || ""} onSend={onComments} /></div>
  if (MD.test(rel)) return <div className="artifact-md p-3 text-sm leading-relaxed"><Markdown text={shown.text || ""} /></div>
  const lines = (shown.text || "").replace(/\n$/, "").split("\n")
  return (
    <div className="flex min-w-max font-mono leading-5">
      <pre aria-hidden className="sticky left-0 shrink-0 bg-card px-2 text-right text-muted-foreground/60 select-none">{lines.map((_, i) => i + 1).join("\n")}</pre>
      <pre className="artifact-text pr-4">{lines.join("\n")}</pre>
    </div>
  )
}

/** The files the agent made or changed in this chat or run, with a preview, Open in editor and Copy path. */
export function ArtifactsPanel({ records, root }: { records: AgentRecord[]; root: string }) {
  const list = useMemo(() => artifactsOf(records, root), [records, root]), links = useMemo(() => linksOf(records), [records])
  const [sel, setSel] = useState("")
  const cur = list.find((a) => a.path === sel)
  const find = usePaneFind(), body = useRef<HTMLDivElement>(null)
  return (
    <div id="artifacts" className="flex h-full flex-col text-xs" {...find.keys}>
      {find.open && <FindBar root={body} onClose={find.close} label={t("Find in the artifacts")} className="m-1.5" />}
      <div ref={body} className="flex min-h-0 flex-1 flex-col">
      <div className={cn("min-h-0 overflow-auto py-1", cur ? "h-2/5 shrink-0 border-b" : "flex-1")}>
        {!list.length && !links.length && <p className="p-3 text-muted-foreground">{t("No files yet. Files the agent creates or edits show up here.")}</p>}
        {KINDS.map(([kind, name]) => [name, list.filter((a) => fileKind(a) === kind)] as const).filter(([, l]) => l.length).map(([name, l]) => (
          <section key={name} aria-label={t(name)}>
            <h3 className="px-2 pt-2 pb-1 text-meta font-medium text-muted-foreground">{t(name)} · {l.length}</h3>
            <ul>
              {l.map((a) => {
                const Icon = ICON[a.action]
                return (
                  <li key={a.path}>
                    <button data-path={a.path} aria-pressed={a.path === sel} onClick={() => setSel(a.path === sel ? "" : a.path)}
                      className={cn("artifact-row flex h-7 w-full items-center gap-1.5 px-2 text-left hover:bg-muted", a.path === sel && "bg-muted")}>
                      <Icon className={cn("size-3.5 shrink-0", a.action === "deleted" ? "text-destructive" : a.action === "created" ? "text-brand" : "text-muted-foreground")} />
                      <span className="truncate font-mono" title={a.path}>{a.rel || a.path}</span>
                      <span className="ml-auto shrink-0 text-muted-foreground">{t(a.action)}{a.times > 1 ? ` · ${a.times}×` : ""}</span>
                    </button>
                  </li>
                )
              })}
            </ul>
          </section>
        ))}
        {links.length > 0 && (   // links are outside text: shown as text, opened only in the system browser
          <section aria-label={t("Links")}>
            <h3 className="px-2 pt-2 pb-1 text-meta font-medium text-muted-foreground">{t("Links")} · {links.length}</h3>
            <ul>
              {links.map((x) => (
                <li key={x.url}>
                  <button data-url={x.url} title={x.url} onClick={() => openUrl(x.url)} className="artifact-link flex h-7 w-full items-center gap-1.5 px-2 text-left hover:bg-muted">
                    <Link2 className="size-3.5 shrink-0 text-muted-foreground" /><span className="truncate">{x.label}</span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
      {cur && (
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="flex h-8 shrink-0 items-center gap-1 border-b px-2">
            <span id="artifact-path" className="truncate font-mono" title={cur.path}>{cur.rel || cur.path}</span>
            <span className="ml-auto" />
            <Button id="artifact-copy" size="xs" variant="ghost" onClick={() => copyText(cur.path, t("Path"))}><Copy />{t("Copy path")}</Button>
            <Button id="artifact-open" size="xs" variant="ghost" disabled={!cur.rel || cur.action === "deleted"} title={t("Open in the default text editor")}
              onClick={() => invoke("open_file", { root, path: cur.rel }).catch((e) => toastError(e, t("Could not open it")))}><ExternalLink />{t("Open in editor")}</Button>
            <Button size="icon-xs" variant="ghost" aria-label={t("Close preview")} onClick={() => setSel("")}><X /></Button>
          </div>
          <div id="artifact-preview" className="min-h-0 flex-1 overflow-auto bg-card">
            {cur.action === "deleted" ? <p className="p-2 text-muted-foreground">{t("The agent deleted this file.")}</p>
              : cur.rel ? <FilePreview root={root} rel={cur.rel} />
              : <p className="p-2 text-muted-foreground">{t("This file is outside the folder, so it is not previewed here. Copy its path to open it.")}</p>}
          </div>
        </div>
      )}
      </div>
    </div>
  )
}
