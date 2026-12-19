// Moved code in a diff: runs of 3 or more removed lines that come back, the same apart from indentation, as added
// lines elsewhere (another file, or another hunk of the same one). Pure, so the worker and a test can both run it.

export type MoveLine = { kind: " " | "+" | "-"; text: string; old?: number; new?: number }
export type MoveFile = { path: string; hunks: { lines: MoveLine[] }[] }
/** Per moved line, by `path:kind:number` (old number for "-", new for "+"): where its block went or came from. */
export type Moves = Record<string, { path: string; line: number; first: boolean }>

const MIN = 3, MIN_CHARS = 12   // a block: 3 lines, with enough text that `}` `}` `}` is no move

type Run = { path: string; hunk: number; kind: "+" | "-"; lines: MoveLine[]; text: string[] }

function runs(files: MoveFile[], kind: "+" | "-"): Run[] {
  const out: Run[] = []
  for (const f of files) f.hunks.forEach((h, hunk) => {
    let cur: Run | null = null
    for (const l of h.lines) {
      if (l.kind !== kind) { cur = null; continue }
      if (!cur) { cur = { path: f.path, hunk, kind, lines: [], text: [] }; out.push(cur) }
      cur.lines.push(l); cur.text.push(l.text.trim())
    }
  })
  return out.filter((r) => r.lines.length >= MIN)
}

const num = (l: MoveLine) => (l.kind === "-" ? l.old : l.new) ?? 0
const key = (path: string, l: MoveLine) => `${path}:${l.kind}:${num(l)}`

export function findMoves(files: MoveFile[]): Moves {
  const dels = runs(files, "-"), adds = runs(files, "+"), moves: Moves = {}
  // every window of MIN removed lines, by its text
  const at = new Map<string, { run: Run; i: number }[]>()
  for (const run of dels) for (let i = 0; i + MIN <= run.text.length; i++) {
    const w = run.text.slice(i, i + MIN).join("\n")
    if (w.replace(/\s/g, "").length >= MIN_CHARS) at.set(w, [...(at.get(w) || []), { run, i }])
  }
  const used = new Set<string>()
  for (const run of adds) for (let i = 0; i + MIN <= run.text.length;) {
    const hit = (at.get(run.text.slice(i, i + MIN).join("\n")) || [])
      .find((c) => !used.has(key(c.run.path, c.run.lines[c.i])) && !(c.run.path === run.path && c.run.hunk === run.hunk))
    if (!hit) { i++; continue }
    let n = MIN   // grow the block while both sides go on alike
    while (i + n < run.text.length && hit.i + n < hit.run.text.length && run.text[i + n] === hit.run.text[hit.i + n]
           && !used.has(key(hit.run.path, hit.run.lines[hit.i + n]))) n++
    const from = hit.run.lines[hit.i], to = run.lines[i]
    for (let k = 0; k < n; k++) {
      const d = hit.run.lines[hit.i + k], a = run.lines[i + k]
      used.add(key(hit.run.path, d))
      moves[key(hit.run.path, d)] = { path: run.path, line: num(to), first: k === 0 }
      moves[key(run.path, a)] = { path: hit.run.path, line: num(from), first: k === 0 }
    }
    i += n
  }
  return moves
}
