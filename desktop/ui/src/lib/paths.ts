/** A path as the engine and the agents write it. On Windows they run inside WSL, while the app keeps Windows paths:
 *  `C:\x` -> `/mnt/c/x`, `\\wsl.localhost\Ubuntu\home\me` -> `/home/me`, with or without the `\\?\` the core adds. */
export function unixPath(p: string): string {
  const q = (p || "").replace(/^\\\\\?\\UNC\\/i, "\\\\").replace(/^\\\\\?\\/, "")
  const drive = q.match(/^([A-Za-z]):[\\/]([^]*)$/), share = q.match(/^\\\\wsl(?:\$|\.localhost)\\[^\\]+(\\[^]*)?$/i)
  return drive ? `/mnt/${drive[1].toLowerCase()}/${drive[2].replaceAll("\\", "/")}` : share ? (share[1] || "\\").replaceAll("\\", "/") : p || ""
}
/** A path for people: without the `\\?\` Windows' long paths start with. */
export const shownPath = (p: string) => p.replace(/^\\\\\?\\UNC\\/i, "\\\\").replace(/^\\\\\?\\/, "")
/** [folder, name] of a path. */
export const splitPath = (p: string): [string, string] => { const at = Math.max(p.lastIndexOf("/"), /^[A-Za-z]:\\|^\\\\/.test(p) ? p.lastIndexOf("\\") : -1); return [p.slice(0, Math.max(at, 0)), p.slice(at + 1)] }
/** A file inside a folder; `rel` has `/` between its parts. */
export const joinPath = (dir: string, rel: string) => /^[A-Za-z]:\\|^\\\\/.test(dir) ? dir.replace(/\\+$/, "") + "\\" + rel.replaceAll("/", "\\") : dir.replace(/\/+$/, "") + "/" + rel
/** `path` is `dir` or inside it. */
export const inDir = (path: string, dir: string) => { const p = unixPath(path), d = unixPath(dir).replace(/\/$/, ""); return !!d && (p === d || p.startsWith(d + "/")) }

export const base = (p: string) => unixPath(p).split("/").filter(Boolean).pop() || p
/** The repo a run space belongs to: <repo>/.practorum/<run>. */
export const repoOf = (space: string) => space.split(/[\\/]\.practorum[\\/]/)[0]
