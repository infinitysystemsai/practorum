import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react"
import { SegPill } from "@/components/ui/seg-pill"
import { ChevronRight, ChevronsDownUp, ChevronsUpDown, FileMinus2, FilePlus2, FileText, MessageSquarePlus, Send, Trash2 } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Textarea } from "@/components/ui/textarea"
import { t, tn } from "@/lib/i18n"
import { toast } from "sonner"
import { loadSettings } from "@/lib/settings"
import { cn } from "@/lib/utils"
import { findMoves, type Moves } from "@/lib/diff-moves"
import { toastError } from "@/lib/errors"
import { scrollerOf } from "@/lib/row-window"
import { useKept } from "@/lib/chat-store"

/** One worker for every diff view: moved code is found off the main thread (inline where workers cannot start). */
let worker: Worker | null | undefined, asks = 0
const waiting = new Map<number, (m: Moves) => void>()
function movesOf(files: DiffFile[]): Promise<Moves> {
  if (worker === undefined) {
    try {
      worker = new Worker(new URL("../lib/diff-moves.worker.ts", import.meta.url), { type: "module" })
      worker.onmessage = (e: MessageEvent<{ id: number; moves: Moves }>) => { waiting.get(e.data.id)?.(e.data.moves); waiting.delete(e.data.id) }
    } catch { worker = null }
  }
  if (!worker) return Promise.resolve(findMoves(files))
  const id = ++asks
  return new Promise((res) => { waiting.set(id, res); worker!.postMessage({ id, files: files.map((f) => ({ path: f.path, hunks: f.hunks })) }) })
}

type Line = { kind: " " | "+" | "-"; text: string; old?: number; new?: number; noEol?: true }   // noEol: git's "\ No newline at end of file"
type Hunk = { header: string; lines: Line[] }
export type DiffFile = { path: string; status: "added" | "deleted" | "modified" | "renamed"; hunks: Hunk[]; adds: number; dels: number; binary: boolean; generated?: boolean; mode?: string; from?: string }

/** Lockfiles: written by a package manager, rarely worth reading line by line. */
const LOCKFILES = new Set(["package-lock.json", "npm-shrinkwrap.json", "yarn.lock", "pnpm-lock.yaml", "bun.lockb", "bun.lock", "Cargo.lock",
  "Gemfile.lock", "poetry.lock", "uv.lock", "Pipfile.lock", "composer.lock", "go.sum", "Package.resolved", "pubspec.lock", "mix.lock",
  "flake.lock", "Podfile.lock", "gradle.lockfile"])

/** Split a unified diff (as `git diff` prints it) into files, hunks and numbered lines. */
export function parseDiff(text: string): DiffFile[] {
  const files: DiffFile[] = []
  let f: DiffFile | null = null, h: Hunk | null = null, o = 0, n = 0
  for (const raw of text.split("\n")) {
    if (raw.startsWith("diff --git ")) {
      const m = raw.match(/ b\/(.*)$/)
      f = { path: m ? m[1] : raw.slice(11), status: "modified", hunks: [], adds: 0, dels: 0, binary: false }
      files.push(f); h = null; continue
    }
    if (!f) continue
    if (!h) {   // file header lines, before the first hunk
      if (raw.startsWith("new file")) { f.status = "added"; f.mode = raw.split(" ")[3] }
      else if (raw.startsWith("deleted file")) { f.status = "deleted"; f.mode = raw.split(" ")[3] }
      else if (raw.startsWith("rename from ")) f.from = raw.slice(12)
      else if (raw.startsWith("rename to ")) { f.status = "renamed"; f.path = raw.slice(10) }
      else if (raw.startsWith("+++ ") && raw !== "+++ /dev/null") f.path = raw.slice(4).replace(/^b\//, "")
      else if (raw.startsWith("Binary files")) f.binary = true
    }
    const hm = raw.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@(.*)/)
    if (hm) { h = { header: raw, lines: [] }; f.hunks.push(h); o = +hm[1]; n = +hm[2]; continue }
    if (!h) continue
    if (!f.generated && f.hunks.length === 1 && h.lines.length < 5 && raw.includes("@generated")) f.generated = true
    if (raw.startsWith("+")) { h.lines.push({ kind: "+", text: raw.slice(1), new: n++ }); f.adds++ }
    else if (raw.startsWith("-")) { h.lines.push({ kind: "-", text: raw.slice(1), old: o++ }); f.dels++ }
    else if (raw.startsWith(" ")) h.lines.push({ kind: " ", text: raw.slice(1), old: o++, new: n++ })
    else if (raw.startsWith("\\ ") && h.lines.length) h.lines[h.lines.length - 1].noEol = true
  }
  for (const x of files) if (LOCKFILES.has(x.path.split("/").pop()!)) x.generated = true
  return files
}

/** The file as `git diff -w` would show it: a removed line and the added line that pairs with it count as unchanged
 *  when they differ only in whitespace. */
export function ignoreWhitespace(f: DiffFile): DiffFile {
  const same = (a: string, b: string) => a.replace(/\s+/g, "") === b.replace(/\s+/g, "")
  let adds = 0, dels = 0
  const hunks = f.hunks.map((h) => {
    const lines: Line[] = []
    for (let i = 0; i < h.lines.length;) {
      if (h.lines[i].kind === " ") { lines.push(h.lines[i++]); continue }
      const ds: Line[] = [], as: Line[] = []
      while (i < h.lines.length && h.lines[i].kind === "-") ds.push(h.lines[i++])
      while (i < h.lines.length && h.lines[i].kind === "+") as.push(h.lines[i++])
      const left: Line[] = [], right: Line[] = []
      for (let k = 0; k < Math.max(ds.length, as.length); k++) {
        const d = ds[k], a = as[k]
        if (d && a && same(d.text, a.text)) { lines.push(...left.splice(0), ...right.splice(0), { kind: " ", text: a.text, old: d.old, new: a.new }); continue }
        if (d) left.push(d)
        if (a) right.push(a)
      }
      lines.push(...left, ...right)
    }
    adds += lines.filter((l) => l.kind === "+").length; dels += lines.filter((l) => l.kind === "-").length
    return { ...h, lines }
  })
  return { ...f, hunks, adds, dels }
}

/** A hunk header's numbers: old start and count, new start and count, and the text after the second @@. */
function hdr(h: Hunk) {
  const m = h.header.match(/^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)/)
  return m ? { o: +m[1], oc: m[2] === undefined ? 1 : +m[2], n: +m[3], nc: m[4] === undefined ? 1 : +m[4], rest: m[5] } : { o: 0, oc: 0, n: 0, nc: 0, rest: "" }
}

/** The hunk with its header counted again from its lines. */
function recount(h: Hunk): Hunk {
  const x = hdr(h), olds = h.lines.filter((l) => l.old !== undefined), news = h.lines.filter((l) => l.new !== undefined)
  return { ...h, header: `@@ -${olds[0]?.old ?? x.o},${olds.length} +${news[0]?.new ?? x.n},${news.length} @@${x.rest}` }
}

const STEP = 20   // lines one Expand adds
const WHOLE = 2000   // up to so many lines a diff is drawn at once; a longer one in blocks, as they come near the view
const BLOCK = 25     // lines; short, so a match of the page's find in a block not drawn yet still lands on screen

/** What "Viewed" remembers: the file and its content, so a file that changes again shows up again. */
function viewedKey(f: DiffFile) {
  let x = 0x811c9dc5   // FNV-1a over the file's hunks
  for (const h of f.hunks) for (const s of [h.header, ...h.lines.map((l) => l.kind + l.text)]) {
    for (let i = 0; i < s.length; i++) x = Math.imul(x ^ s.charCodeAt(i), 0x01000193)
    x = Math.imul(x ^ 10, 0x01000193)
  }
  return f.path + "@" + (x >>> 0).toString(36) + (f.binary ? "b" : "")
}

/** Side-by-side rows: context on both sides, a run of removed lines next to the added lines that follow it. */
function splitRows(lines: Line[]): { left?: number; right?: number }[] {
  const rows: { left?: number; right?: number }[] = []
  for (let i = 0; i < lines.length;) {
    if (lines[i].kind === " ") { rows.push({ left: i, right: i }); i++; continue }
    const dels: number[] = [], adds: number[] = []
    while (i < lines.length && lines[i].kind === "-") dels.push(i++)
    while (i < lines.length && lines[i].kind === "+") adds.push(i++)
    for (let k = 0; k < Math.max(dels.length, adds.length); k++) rows.push({ left: dels[k], right: adds[k] })
  }
  return rows
}

/** A hunk's rows in blocks; unified, a row is one line (`left`). */
function blocks(lines: Line[], split: boolean) {
  const rows = split ? splitRows(lines) : lines.map((_, left): { left?: number; right?: number } => ({ left }))
  return Array.from({ length: Math.ceil(rows.length / BLOCK) }, (_, i) => rows.slice(i * BLOCK, (i + 1) * BLOCK))
}
/** The text of a block's lines, one under the other; a side with no line is an empty one. */
const bare = (lines: Line[], at: (number | undefined)[]) => at.map((li) => (li === undefined ? "" : lines[li].text) + "\n").join("")

/** A line's own name, by its numbers: it stays the same when context is expanded around it. */
const lineKey = (f: DiffFile, l: Line) => `${f.path}:${l.kind}:${l.old ?? ""}:${l.new ?? ""}`
/** A pure rename's own name in the picked set: it has no line to pick. */
const renameKey = (f: DiffFile) => `${f.path}:rename`
const pureRename = (f: DiffFile) => f.status === "renamed" && !!f.from && !f.binary && f.hunks.every((h) => h.lines.every((l) => l.kind === " "))

/** A patch of only the picked +/- lines, against the diff's old side: a picked line stays a change, a removed line left out
 *  stays as context, an added one left out is dropped; hunk headers are counted again. A renamed file with a picked line takes
 *  its rename along; binary files are left out. */
export function selectedPatch(files: DiffFile[], picked: Set<string>): string {
  let out = ""
  for (const f of files) {
    if (f.binary) continue
    const changed = f.hunks.flatMap((h) => h.lines).filter((l) => l.kind !== " ")
    const on = (l: Line) => l.kind !== " " && picked.has(lineKey(f, l))
    if (!changed.length && f.status === "renamed" && f.from && picked.has(renameKey(f))) {   // a pure rename: the header alone
      out += `diff --git a/${f.from} b/${f.path}\nrename from ${f.from}\nrename to ${f.path}\n`
      continue
    }
    if (!changed.some(on)) continue
    const gone = f.status === "deleted" && changed.every(on), born = f.status === "added"
    let body = "", delta = 0
    for (const h of f.hunks) {
      if (!h.lines.some(on)) continue
      const mark = (l: Line, text: string) => l.noEol ? [text, "\\ No newline at end of file"] : [text]
      const lines = h.lines.flatMap((l) => l.kind === " " ? mark(l, " " + l.text) : l.kind === "-" ? mark(l, (on(l) ? "-" : " ") + l.text) : on(l) ? mark(l, "+" + l.text) : [])
      const oc = lines.filter((l) => l[0] === " " || l[0] === "-").length, nc = lines.filter((l) => l[0] === " " || l[0] === "+").length, o = hdr(h).o
      const n = nc === 0 ? o + delta - 1 : oc === 0 ? o + delta + 1 : o + delta
      body += `@@ -${o},${oc} +${Math.max(0, n)},${nc} @@\n` + lines.join("\n") + "\n"
      delta += nc - oc
    }
    const old = f.status === "renamed" && f.from ? f.from : f.path
    out += `diff --git a/${old} b/${f.path}\n` + (born ? `new file mode ${f.mode || "100644"}\n` : gone ? `deleted file mode ${f.mode || "100644"}\n` : "")
      + (old !== f.path ? `rename from ${old}\nrename to ${f.path}\n` : "")
      + `--- ${born ? "/dev/null" : "a/" + old}\n+++ ${gone ? "/dev/null" : "b/" + f.path}\n` + body
  }
  return out
}

export type Comment = { key: string; path: string; line: number; kind: string; text: string; note: string; old?: number }   // old: an unchanged line's old number

/** Comments as one message an agent can act on: where, the line itself, and what to change. */
export function formatComments(cs: Comment[], intro: string) {
  return intro + "\n\n" + cs.map((c) => `- ${c.path}:${c.line}${c.kind === "-" ? " (removed line)" : ""}\n  > ${c.text.trim()}\n  ${c.note.trim()}`).join("\n\n")
}

const ICON = { added: FilePlus2, deleted: FileMinus2, modified: FileText, renamed: FileText }
const SPLIT_KEY = "practorum.diffSplit"
const load = <T,>(key: string, fallback: T): T => { try { return JSON.parse(localStorage.getItem(key) || "") ?? fallback } catch { return fallback } }
type Highlight = typeof import("@/lib/highlight")

/**
 * A reviewable diff: file list, numbered lines, and comments on any line.
 * `onSend` receives all comments as one message (and as a list); without it, lines cannot be commented.
 * `scope` (a run or a folder) is where "Viewed" marks are remembered.
 */
export function DiffView({ diff, truncated, empty, onSend, sendLabel, intro = "Please make these changes:", scope, keep, generated, lines, skip, onSkip, focus, onCommitLines }: {
  diff: string; truncated?: boolean; empty: string; onSend?: (text: string, comments: Comment[]) => void | Promise<void>; sendLabel?: string; intro?: string; scope?: string
  keep?: string   // the comments not sent yet outlive the view (a tab change, another page) under this key
  generated?: string[]   // files the repo marks as generated (.gitattributes): they start collapsed, like lockfiles
  lines?: (path: string, start: number, end: number) => Promise<string[]>   // new-side lines of a file: with it, context can be expanded
  skip?: Set<string>; onSkip?: (skip: Set<string>) => void   // files left out of a commit: with onSkip, each file has a checkbox
  onCommitLines?: (patch: string) => Promise<void>   // with it, picked lines can be committed on their own
  focus?: { path: string; line?: number; n: number; side?: "old" }   // a file and line (new side, unless old) to open and scroll to (n: each ask anew)
}) {
  const prefs = loadSettings(), ws = !!prefs.diffWhitespace
  const parsed = useMemo(() => parseDiff(diff).map((f) => ({ ...(ws ? ignoreWhitespace(f) : f), key: viewedKey(f) })), [diff, ws])
  // with whitespace hidden, a changed file with nothing else to show is left out
  // context expanded by the user, per file: its hunks with the lines added, and whether the file's end was reached
  const [more, setMore] = useState<Record<string, { hunks: Hunk[]; end?: boolean }>>({})
  useEffect(() => setMore({}), [diff])
  // moved code: found in the worker for each diff; a link on a moved block jumps to its other end
  const [moves, setMoves] = useState<Moves>({}), [jumpTo, setJumpTo] = useState<typeof focus>()
  // picked lines (a click; Shift+click picks the changed lines between it and the last one in that file)
  const [picked, setPicked] = useState<Set<string>>(new Set()), last = useRef<{ path: string; key: string } | null>(null)
  useLayoutEffect(() => { setPicked(new Set()); last.current = null }, [diff])   // before a click can pick a line of the new diff
  useEffect(() => { let live = true; setMoves({}); movesOf(parsed).then((m) => { if (live) setMoves(m) }); return () => { live = false } }, [parsed])
  const want = jumpTo && (!focus || jumpTo.n > focus.n) ? jumpTo : focus
  const files = (ws ? parsed.filter((f) => f.binary || f.adds + f.dels > 0 || f.status === "added" || f.status === "deleted" || f.status === "renamed") : parsed)
    .map((f) => more[f.path] ? { ...f, hunks: more[f.path].hunks } : f)
  const hiddenWs = parsed.length - files.length
  const store = scope ? "practorum.viewed:" + scope : ""
  const [viewed, setViewed] = useState<Set<string>>(() => new Set(store ? load<string[]>(store, []) : []))
  const [flipped, setFlipped] = useState<Set<string>>(new Set())   // files opened or closed against their default
  const [q, setQ] = useState("")
  const [split, setSplit] = useState(() => load<unknown>(SPLIT_KEY, false) === true)
  const [hl, setHl] = useState<Highlight | null>(null)
  const [own, setOwn] = useState<Comment[]>([]), [kept, setKept] = useKept<Comment[]>(keep || "", "diff-comments", [])
  const [comments, setComments] = keep ? [kept, setKept] : [own, setOwn]
  const [draft, setDraft] = useState<{ key: string; note: string } | null>(null)
  const typed = useRef<{ key: string; text: string } | null>(null)   // the comment being written: its row may be drawn anew (Expand, Split, a new diff)
  useEffect(() => { import("@/lib/highlight").then(setHl, () => {}) }, [])
  // find: the box matches file names and line text; Enter / Shift+Enter walk the line matches across files
  const needle = q.trim().toLowerCase()
  const matches = useMemo(() => needle ? files.flatMap((f) => f.binary ? [] : f.hunks.flatMap((h, hi) => h.lines.flatMap((l, li) =>
    l.text.toLowerCase().includes(needle) ? [{ path: f.path, hi, li }] : []))) : [], [parsed, ws, needle, more])   // eslint-disable-line react-hooks/exhaustive-deps
  const [cur, setCur] = useState(0), [jump, setJump] = useState(0)
  const root = useRef<HTMLDivElement>(null)
  useEffect(() => { if (jump) root.current?.querySelector(".diff-match-current")?.scrollIntoView({ block: "center" }) }, [jump])
  // a ref from elsewhere: open its file, then bring the line (or the file) into view, marked
  useEffect(() => { if (want) setFlipped((fl) => { const f = files.find((x) => x.path === want.path), s = new Set(fl); if (f && !isOpen(f)) { if (s.has(f.path)) s.delete(f.path); else s.add(f.path) } return s }) }, [want?.n])   // eslint-disable-line react-hooks/exhaustive-deps
  const focused = useRef(0)
  useEffect(() => {   // after each render until the row is there (the file opens, the lazy view loads), once per ask
    if (!want || focused.current === want.n) return
    const file = [...(root.current?.querySelectorAll<HTMLElement>(".diff-file") ?? [])].find((el) => el.dataset.path === want.path)
    const row = want.line ? file?.querySelector<HTMLElement>(`.diff-row[data-${want.side || "new"}="${want.line}"]`) : null
    if (!file || (want.line && !row && !file.querySelector(".diff-row"))) return   // its file opens on the next render
    focused.current = want.n
    root.current?.querySelectorAll(".diff-focus").forEach((el) => el.classList.remove("diff-focus"))
    row?.classList.add("diff-focus");
    (row || file).scrollIntoView({ block: "center" })
  })
  if (!files.length) return <p className="p-6 text-center text-sm text-muted-foreground">{hiddenWs ? tn(hiddenWs, "Only whitespace changes ({n} file), hidden in Settings → Diffs.", "Only whitespace changes ({n} files), hidden in Settings → Diffs.") : empty}</p>

  const isGen = (f: DiffFile) => !!f.generated || !!generated?.includes(f.path)
  // a viewed or generated file starts collapsed; a click flips it
  const isOpen = (f: (typeof files)[number]) => (viewed.has(f.key) || isGen(f)) === flipped.has(f.path)
  const markViewed = (f: (typeof files)[number], on: boolean) => {
    const v = new Set(viewed); if (on) v.add(f.key); else v.delete(f.key)
    setViewed(v)
    const fl = new Set(flipped); fl.delete(f.path); setFlipped(fl)
    // only the files of this diff are kept: an old mark for content that changed is dropped
    if (store) try { localStorage.setItem(store, JSON.stringify(files.map((x) => x.key).filter((k) => v.has(k)))) } catch { /* storage full: kept for this session only */ }
  }
  const all = (open: boolean) => setFlipped(new Set(files.filter((f) => (viewed.has(f.key) || isGen(f)) === open).map((f) => f.path)))
  const shown = files.filter((f) => f.path.toLowerCase().includes(needle) || matches.some((m) => m.path === f.path))
  const at = matches.length ? Math.min(cur, matches.length - 1) : -1
  const go = (d: number) => {
    if (!matches.length) return
    const i = (at + d + matches.length) % matches.length, f = files.find((x) => x.path === matches[i].path)!
    if (!isOpen(f)) { const s = new Set(flipped); if (s.has(f.path)) s.delete(f.path); else s.add(f.path); setFlipped(s) }
    setCur(i); setJump((j) => j + 1)
  }
  const hit = (f: DiffFile, hi: number, li: number) => !needle ? "" : at >= 0 && matches[at].path === f.path && matches[at].hi === hi && matches[at].li === li ? "cur"
    : f.hunks[hi].lines[li].text.toLowerCase().includes(needle) ? "hit" : ""
  const seen = files.filter((f) => viewed.has(f.key)).length
  const long = files.reduce((a, f) => a + f.hunks.reduce((b, h) => b + h.lines.length, 0), 0) > WHOLE
  /** Whether a line is drawn wherever the view is: the match find is on, the line a ref asked for (the file's first one too:
   *  the ref may name a line the diff does not hold). */
  const needed = (f: DiffFile, hi: number, li: number) => !long
    || (at >= 0 && matches[at].path === f.path && matches[at].hi === hi && matches[at].li === li)
    || (want?.path === f.path && ((!hi && !li) || (!!want.line && f.hunks[hi].lines[li][want.side || "new"] === want.line)))
  const canPick = !!onCommitLines   // the changes sheet on uncommitted changes: picked lines can be committed or sent
  const pick = (f: DiffFile, l: Line, range: boolean) => {
    const k = lineKey(f, l), s = new Set(picked), all = f.hunks.flatMap((h) => h.lines).filter((x) => x.kind !== " ").map((x) => lineKey(f, x))
    if (range && last.current?.path === f.path) {
      const [a, b] = [all.indexOf(last.current.key), all.indexOf(k)].sort((x, y) => x - y)
      all.slice(a, b + 1).forEach((x) => s.add(x))
    } else if (s.has(k)) s.delete(k); else s.add(k)
    last.current = { path: f.path, key: k }; setPicked(s)
  }
  const pickedLines = files.flatMap((f) => f.hunks.flatMap((h) => h.lines).filter((l) => l.kind !== " " && picked.has(lineKey(f, l))).map((l) => ({ f, l })))
  const pickedRenames = files.filter((f) => pureRename(f) && picked.has(renameKey(f))).length

  const save = (c: Omit<Comment, "note">, text: string) => {
    if (!text.trim()) { setDraft(null); return }
    setComments([...comments.filter((x) => x.key !== c.key), { ...c, note: text }]); setDraft(null)
  }
  /** The editor or the saved comment under a line, if it has one. */
  const note = (f: DiffFile, hi: number, li: number) => {
    const l = f.hunks[hi].lines[li], key = lineKey(f, l)
    const c = comments.find((x) => x.key === key)
    const at = { key, path: f.path, line: l.new ?? l.old ?? 0, kind: l.kind, text: l.text, ...(l.kind === " " && l.old ? { old: l.old } : {}) }
    if (draft?.key === key) return <NoteEditor key={"n" + li} initial={typed.current?.key === key ? typed.current.text : draft.note} label={t("Comment on {path} line {line}", { path: f.path, line: at.line })}
      onText={(text) => { typed.current = { key, text } }} onSave={(text) => save(at, text)} onCancel={() => setDraft(null)} />
    if (c) return (
      <div key={"n" + li} className="diff-note flex items-start gap-2 border-y border-warning/30 bg-warning/5 px-3 py-2 font-sans text-xs">
        <MessageSquarePlus className="mt-0.5 size-3.5 shrink-0 text-warning" />
        <span className="flex-1 whitespace-pre-wrap">{c.note}</span>
        <button aria-label={t("Remove comment")} onClick={() => setComments(comments.filter((x) => x.key !== key))}><Trash2 className="size-3.5 text-muted-foreground hover:text-destructive" /></button>
      </div>
    )
    return null
  }
  /** Lines from the file put in as context before hunk `g` (after the last one when g is their count), merging hunks that meet. */
  async function expand(f: DiffFile, g: number, dir: "up" | "down" | "all") {
    const hs = f.hunks, prev = g > 0 ? hdr(hs[g - 1]) : null, next = g < hs.length ? hdr(hs[g]) : null
    const prevEnd = prev ? prev.n + prev.nc - 1 : 0, nextStart = next ? next.n : Infinity
    const from = dir === "up" ? Math.max(prevEnd + 1, nextStart - STEP) : prevEnd + 1
    const to = dir === "down" ? Math.min(nextStart - 1, prevEnd + STEP) : nextStart - 1
    if (!lines || to < from || !Number.isFinite(to)) return
    let got: string[]
    try { got = await lines(f.path, from, to) } catch (e) { toastError(e, t("Could not read it")); return }
    const off = next ? next.o - next.n : prev!.o + prev!.oc - (prev!.n + prev!.nc)
    const ctx: Line[] = got.map((text, i) => ({ kind: " ", text, new: from + i, old: from + i + off }))
    const out = hs.map((h) => ({ ...h, lines: [...h.lines] }))
    if (next && (dir === "up" || !prev)) out[g].lines.unshift(...ctx); else out[g - 1].lines.push(...ctx)
    const merged: Hunk[] = []
    for (const h of out.map(recount)) {
      const last = merged[merged.length - 1], a = last && hdr(last)
      if (a && a.n + a.nc === hdr(h).n) merged[merged.length - 1] = recount({ ...last, lines: [...last.lines, ...h.lines] })
      else merged.push(h)
    }
    setMore((m) => ({ ...m, [f.path]: { hunks: merged, end: m[f.path]?.end || (!next && got.length < to - from + 1) } }))
  }
  /** The Expand row before hunk `g`, or after the last hunk. */
  const gapRow = (f: DiffFile, g: number) => {
    if (!lines || f.status === "added" || f.status === "deleted" || !f.hunks.length) return null
    const prev = g > 0 ? hdr(f.hunks[g - 1]) : null, next = g < f.hunks.length ? hdr(f.hunks[g]) : null
    const size = (next ? next.n : Infinity) - (prev ? prev.n + prev.nc : 1)
    if (size <= 0 || (!next && more[f.path]?.end)) return null
    const btn = (dir: "up" | "down" | "all", label: string) => (
      <button key={dir} data-dir={dir} onClick={() => expand(f, g, dir)} className="diff-expand rounded px-1.5 hover:bg-muted hover:text-foreground">{label}</button>)
    return (
      <div className="flex items-center gap-2 bg-muted/30 px-3 font-sans text-meta text-muted-foreground">
        {size <= STEP ? btn("all", tn(size, "Expand {n} line", "Expand {n} lines"))
          : <>{next && btn("up", t("Expand {n} up", { n: STEP }))}{prev && btn("down", t("Expand {n} down", { n: STEP }))}{next && prev && size <= 500 && btn("all", tn(size, "Expand all {n} line", "Expand all {n} lines"))}</>}
      </div>
    )
  }
  const commentButton = (f: DiffFile, hi: number, li: number) => onSend && (
    <button aria-label={t("Comment on line {line}", { line: String(f.hunks[hi].lines[li].new ?? f.hunks[hi].lines[li].old) })}
      onClick={() => { const key = lineKey(f, f.hunks[hi].lines[li]); typed.current = null; setDraft({ key, note: comments.find((x) => x.key === key)?.note || "" }) }}
      className="comment-line absolute right-2 rounded bg-primary px-1 text-primary-foreground opacity-0 group-hover:opacity-100 focus-visible:opacity-100">
      <MessageSquarePlus className="size-3.5" />
    </button>
  )

  return (
    <div id="diff-view" ref={root} className="flex min-h-0 flex-col gap-3"
      onKeyDown={(e) => { if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") { e.preventDefault(); e.stopPropagation(); root.current?.querySelector<HTMLInputElement>("#diff-filter")?.select() } }}>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
        <span>{tn(files.length, "{n} file", "{n} files")}</span>
        <span className="text-brand">+{files.reduce((a, f) => a + f.adds, 0)}</span>
        <span className="text-destructive">−{files.reduce((a, f) => a + f.dels, 0)}</span>
        <span id="diff-viewed">{t("{seen} of {n} viewed", { seen, n: files.length })}</span>
        {truncated && <span className="text-warning">{t("Large diff: only the first part is shown.")}</span>}
        {hiddenWs > 0 && <span id="diff-ws-hidden">{t("{n} with only whitespace changes hidden", { n: hiddenWs })}</span>}
      </div>
      <div className="flex items-center gap-2">
        <Input id="diff-filter" value={q} onChange={(e) => { setQ(e.target.value); setCur(0) }} placeholder={t("Find in files")} aria-label={t("Find in files")} className="h-7 max-w-64 text-xs"
          onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); go(e.shiftKey ? -1 : 1) } }} />
        {needle && <span id="diff-find-count" aria-live="polite" className="text-xs text-muted-foreground">{matches.length ? t("{i} of {n}", { i: at + 1, n: matches.length }) : t("No matches")}</span>}
        <div className="ml-auto flex items-center gap-1">
          <div role="group" aria-label={t("Diff layout")} className="flex relative isolate rounded-md border p-0.5">
            <SegPill className="rounded-md bg-secondary" />
            {([["Unified", false], ["Split", true]] as const).map(([label, v]) => (
              <Button className="aria-pressed:text-foreground aria-pressed:hover:bg-transparent" key={label} size="xs" variant="ghost" aria-pressed={split === v} data-layout={label.toLowerCase()}
                onClick={() => { setSplit(v); try { localStorage.setItem(SPLIT_KEY, JSON.stringify(v)) } catch { /* storage full: kept for this session only */ } }}>{t(label)}</Button>
            ))}
          </div>
          <Button id="diff-collapse" size="icon-xs" variant="ghost" aria-label={t("Collapse all files")} title={t("Collapse all")} onClick={() => all(false)}><ChevronsDownUp /></Button>
          <Button id="diff-expand" size="icon-xs" variant="ghost" aria-label={t("Expand all files")} title={t("Expand all")} onClick={() => all(true)}><ChevronsUpDown /></Button>
        </div>
      </div>
      {shown.length === 0 && <p className="p-4 text-center text-sm text-muted-foreground">{t("No file matches “{q}”.", { q })}</p>}
      {shown.map((f) => {
        const Icon = ICON[f.status], open = isOpen(f), isViewed = viewed.has(f.key)
        return (
          <section key={f.path} data-path={f.path} className="diff-file overflow-hidden rounded-lg border bg-card">
            <div className="flex items-center border-b bg-muted/40 pr-3 font-mono text-xs">
              <button aria-expanded={open} onClick={() => { const s = new Set(flipped); if (s.has(f.path)) s.delete(f.path); else s.add(f.path); setFlipped(s) }}
                className="diff-toggle flex min-w-0 flex-1 items-center gap-2 px-3 py-2 text-left hover:bg-muted/70">
                <ChevronRight className={cn("size-3.5 shrink-0 transition-transform", open && "rotate-90")} />
                <Icon className={cn("size-3.5 shrink-0", f.status === "added" ? "text-brand" : f.status === "deleted" ? "text-destructive" : "text-muted-foreground")} />
                <span className="truncate">{f.path}</span>
                {isGen(f) && <span className="diff-generated shrink-0 rounded border px-1 font-sans text-micro text-muted-foreground">{t("Generated")}</span>}
                <span className="ml-auto text-brand">+{f.adds}</span><span className="text-destructive">−{f.dels}</span>
              </button>
              {canPick && pureRename(f) && <Button size="xs" variant={picked.has(renameKey(f)) ? "secondary" : "ghost"} className="diff-pick-rename ml-2 font-sans"
                aria-pressed={picked.has(renameKey(f))} title={t("Pick this rename for Commit selected (it changes no line)")}
                onClick={() => { const s = new Set(picked); if (s.has(renameKey(f))) s.delete(renameKey(f)); else s.add(renameKey(f)); setPicked(s) }}>{t("Pick rename")}</Button>}
              {onSkip && <input type="checkbox" className="diff-pick ml-3 accent-brand" checked={!skip?.has(f.path)} aria-label={t("Include {path} in the commit", { path: f.path })}
                onChange={(e) => { const s = new Set(skip); if (e.target.checked) s.delete(f.path); else s.add(f.path); onSkip(s) }} />}
              <label className="ml-3 flex shrink-0 cursor-pointer items-center gap-1.5 font-sans text-muted-foreground">
                <input type="checkbox" className="diff-viewed accent-brand" checked={isViewed} onChange={(e) => markViewed(f, e.target.checked)} />{t("Viewed")}
              </label>
            </div>
            {open && (f.binary ? <p className="px-3 py-2 text-xs text-muted-foreground">{t("Binary file")}</p>
              : <FileBody f={f} split={split} hl={hl} note={note} needed={needed} picked={(l) => picked.has(lineKey(f, l))} onPick={canPick && (f.status !== "renamed" || !!f.from) ? (l, range) => pick(f, l, range) : undefined} commentButton={commentButton} hit={hit} gapRow={gapRow} wrap={!!prefs.diffWrap} signs={prefs.diffMarkers !== "color"}
                  moved={(l) => l.kind === " " ? undefined : moves[`${f.path}:${l.kind}:${(l.kind === "-" ? l.old : l.new) ?? 0}`]}
                  onMoved={(m, l) => setJumpTo({ path: m.path, line: m.line, side: l.kind === "+" ? "old" : undefined, n: Date.now() })} />)}
          </section>
        )
      })}
      {pickedLines.length + pickedRenames > 0 && (
        <div id="selection-bar" className="sticky bottom-0 flex items-center gap-3 rounded-lg border bg-popover p-3 shadow-lg">
          <span className="flex-1 text-sm">{[pickedLines.length && tn(pickedLines.length, "{n} line picked", "{n} lines picked"),
            pickedRenames && tn(pickedRenames, "{n} rename picked", "{n} renames picked")].filter(Boolean).join(" · ")}</span>
          <Button size="sm" variant="ghost" onClick={() => setPicked(new Set())}>{t("Clear")}</Button>
          {onSend && pickedLines.length > 0 && <Button id="send-selection" size="sm" variant="outline" onClick={async () => {
            const cs = pickedLines.map(({ f, l }) => ({ key: lineKey(f, l), path: f.path, line: l.new ?? l.old ?? 0, kind: l.kind, text: l.text, note: "", ...(l.kind === " " && l.old ? { old: l.old } : {}) }))
            await onSend(formatComments(cs, t("About these lines:")), []); setPicked(new Set()) }}><Send />{t("Send selection")}</Button>}
          {onCommitLines && <Button id="commit-selected" size="sm" onClick={async () => {
            try { await onCommitLines(selectedPatch(files, picked)); setPicked(new Set()) } catch (e) { toastError(e, t("Could not commit")) } }}>{t("Commit selected")}</Button>}
        </div>
      )}
      {onSend && comments.length > 0 && (
        <div id="review-bar" className="sticky bottom-0 flex items-center gap-3 rounded-lg border bg-popover p-3 shadow-lg">
          <MessageSquarePlus className="size-4 text-warning" />
          <span className="flex-1 text-sm">{tn(comments.length, "{n} comment", "{n} comments")}</span>
          <Button id="discard-review" size="sm" variant="ghost" onClick={() => {   // the drafts come back with Undo
            const was = comments; setComments([])
            toast(tn(was.length, "Discarded {n} comment", "Discarded {n} comments"), { action: { label: t("Undo"), onClick: () => setComments((c) => [...was, ...c]) } })
          }}>{t("Discard")}</Button>
          <Button id="send-review" size="sm" onClick={async () => { await onSend(formatComments(comments, intro), comments); setComments([]) }}><Send />{sendLabel ?? t("Send to agent")}</Button>
        </div>
      )}
    </div>
  )
}

/** A line comment being written: its text lives here, so a keystroke does not draw the whole diff again. */
function NoteEditor({ initial, label, onText, onSave, onCancel }: { initial: string; label: string; onText: (text: string) => void; onSave: (text: string) => void; onCancel: () => void }) {
  const [text, setText] = useState(initial)
  return (
    <div className="flex flex-col gap-2 border-y bg-muted/40 p-2 font-sans">
      <Textarea autoFocus value={text} onChange={(e) => { setText(e.target.value); onText(e.target.value) }} aria-label={label}
        placeholder={t("What should change here?")} className="min-h-16 text-sm"
        onKeyDown={(e) => { if ((e.metaKey || e.ctrlKey) && e.key === "Enter") onSave(text) }} />
      <div className="flex justify-end gap-2">
        <Button size="xs" variant="ghost" onClick={onCancel}>{t("Cancel")}</Button>
        <Button size="xs" className="save-comment" onClick={() => onSave(text)}>{t("Add comment")}</Button>
      </div>
    </div>
  )
}

const TINT = { "+": "bg-brand/10", "-": "bg-destructive/10", " ": "" }
const MARK = { "+": "text-brand", "-": "text-destructive", " ": "" }

/** One file's hunks, unified or side by side, with syntax colors once they have loaded. */
const HIT = { "": "", hit: "diff-match bg-warning/20", cur: "diff-match-current bg-warning/40 ring-1 ring-inset ring-warning" }

/** A block of a long diff's lines: `text` (the bare lines, as high and as wide, for find on the page and copy) until it
 *  comes near the view or is `needed`; then drawn for good, so a comment being written or a selection keeps its rows. */
function Block({ needed, text, children }: { needed: boolean; text: () => React.ReactNode; children: () => React.ReactNode }) {
  const [drawn, setDrawn] = useState(needed), el = useRef<HTMLDivElement>(null)
  if (needed && !drawn) setDrawn(true)
  useEffect(() => {
    if (drawn || !el.current) return
    const io = new IntersectionObserver((es) => { if (es.some((e) => e.isIntersecting)) setDrawn(true) }, { root: scrollerOf(el.current), rootMargin: "1000px 0px" })
    io.observe(el.current); return () => io.disconnect()
  }, [drawn])
  return drawn ? children() : <div ref={el} className="diff-block">{text()}</div>
}

function FileBody({ f, split, hl, note, needed, commentButton, hit, gapRow, wrap, signs, moved, onMoved, picked, onPick }: {
  needed: (f: DiffFile, hi: number, li: number) => boolean
  picked: (l: Line) => boolean; onPick?: (l: Line, range: boolean) => void
  gapRow: (f: DiffFile, g: number) => React.ReactNode
  moved: (l: Line) => Moves[string] | undefined; onMoved: (m: Moves[string], l: Line) => void
  f: DiffFile; split: boolean; hl: Highlight | null; wrap: boolean; signs: boolean; hit: (f: DiffFile, hi: number, li: number) => "" | "hit" | "cur"
  note: (f: DiffFile, hi: number, li: number) => React.ReactNode; commentButton: (f: DiffFile, hi: number, li: number) => React.ReactNode
}) {
  const html = useMemo(() => {   // a line gets its colors when it is first drawn
    const color = hl?.highlighter(f.path), done = new Map<string, string>()
    return color ? (text: string) => { const was = done.get(text) ?? color(text); done.set(text, was); return was } : null
  }, [f.path, hl])
  // hljs escapes the text it is given, so its HTML holds only its own spans
  const code = (hi: number, li: number, cls: string) => html
    ? <span className={cls} dangerouslySetInnerHTML={{ __html: html(f.hunks[hi].lines[li].text) }} />
    : <span className={cls}>{f.hunks[hi].lines[li].text}</span>
  const num = "w-10 shrink-0 pr-2 text-right text-muted-foreground select-none"
  const pickBox = (l: Line) => onPick && l.kind !== " "
    ? <button className={cn("diff-select w-4 shrink-0 text-center text-micro select-none", picked(l) ? "text-brand" : "text-transparent hover:text-muted-foreground focus-visible:text-muted-foreground")}
        aria-pressed={picked(l)} aria-label={t("Pick line {line}", { line: String(l.new ?? l.old) })} onClick={(e) => onPick(l, e.shiftKey)}>●</button>
    : onPick ? <span className="w-4 shrink-0" /> : null
  // a moved line: tinted apart from plain changes; the block's first line links to where it went or came from
  const movedLink = (l: Line) => { const m = moved(l)
    return m?.first ? <button className="diff-moved-link ml-2 shrink-0 font-sans text-micro text-info hover:underline" onClick={() => onMoved(m, l)}>
      {l.kind === "-" ? t("Moved to {place}", { place: `${m.path}:${m.line}` }) : t("Moved from {place}", { place: `${m.path}:${m.line}` })}</button> : null }
  // where a line's text starts and ends, for the lines not drawn yet
  const pad = cn("pr-8", split ? (signs ? "pl-14" : "pl-10") : onPick ? (signs ? "pl-28" : "pl-24") : signs ? "pl-24" : "pl-20")
  // the change sign, or (color only) a word for screen readers
  const mark = (k: Line["kind"]) => signs ? <span className={cn("diff-mark w-4 shrink-0 select-none", MARK[k])}>{k}</span>
    : k !== " " ? <span className="sr-only">{k === "+" ? t("added") : t("removed")}</span> : null
  return (
    <div className={cn("font-mono text-meta leading-5", !split && !wrap && "overflow-x-auto overflow-y-hidden", wrap && "diff-wrap")}>
      {/* as wide as the longest line, so a row's tint runs under all of its text when the diff scrolls sideways */}
      <div className={!split && !wrap ? "w-max min-w-full" : undefined}>
      {f.hunks.map((h, hi) => (
        <div key={hi}>
          {gapRow(f, hi)}
          <div className="bg-info/5 px-3 text-info">{h.header}</div>
          {blocks(h.lines, split).map((rows, bi) => (
            <Block key={bi} needed={rows.some((r) => [r.left, r.right].some((li) => li !== undefined && needed(f, hi, li)))}
              text={() => split ? <div className="grid grid-cols-2">{(["left", "right"] as const).map((side) => <div key={side} className={cn(pad, "min-w-0 break-all whitespace-pre-wrap")}>{bare(h.lines, rows.map((r) => r[side]))}</div>)}</div>
                : <div className={cn(pad, wrap ? "break-all whitespace-pre-wrap" : "whitespace-pre")}>{bare(h.lines, rows.map((r) => r.left))}</div>}>
              {() => !split ? rows.map(({ left: li = 0 }) => { const l = h.lines[li]; return (
              <div key={li}>
                <div data-new={l.new} data-old={l.old} className={cn("diff-row group relative flex [&.diff-focus]:ring-1 [&.diff-focus]:ring-inset [&.diff-focus]:ring-brand",
                  moved(l) ? "diff-moved bg-info/10" : TINT[l.kind], HIT[hit(f, hi, li)], picked(l) && "diff-picked ring-1 ring-inset ring-brand/60")}>
                  {pickBox(l)}
                  <span className={cn("diff-num", num)}>{l.old ?? ""}</span>
                  <span className={cn("diff-num", num)}>{l.new ?? ""}</span>
                  {mark(l.kind)}
                  {code(hi, li, cn("diff-code flex-1 pr-8", wrap ? "min-w-0 break-all whitespace-pre-wrap" : "whitespace-pre"))}
                  {movedLink(l)}
                  {commentButton(f, hi, li)}
                </div>
                {note(f, hi, li)}
              </div>
              ) }) : rows.map((r) => (
              <div key={`${r.left}:${r.right}`}>
                <div className="grid grid-cols-2">
                  {([r.left, r.right] as const).map((li, side) => {
                    const l = li === undefined ? null : h.lines[li]
                    return (
                      <div key={side} className={cn("group relative flex min-w-0", l ? (moved(l) ? "diff-moved bg-info/10" : TINT[l.kind]) : "bg-muted/40", side === 1 && "border-l", l && HIT[hit(f, hi, li!)])}>
                        <span className={num}>{l ? (side === 0 ? l.old : l.new) ?? "" : ""}</span>
                        {l && <>
                          {mark(l.kind)}
                          {code(hi, li!, "min-w-0 flex-1 overflow-hidden pr-8 break-all whitespace-pre-wrap")}
                          {movedLink(l)}
                          {(side === 1 || l.kind !== " ") && commentButton(f, hi, li!)}
                        </>}
                      </div>
                    )
                  })}
                </div>
                {r.left !== undefined && note(f, hi, r.left)}
                {r.right !== undefined && r.right !== r.left && note(f, hi, r.right)}
              </div>
              ))}
            </Block>
          ))}
        </div>
      ))}
      {gapRow(f, f.hunks.length)}
      </div>
    </div>
  )
}
