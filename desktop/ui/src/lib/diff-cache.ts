// The last diffs shown (changes sheets, pull request files), so one opened again shows at once while the fresh one loads.
export type CachedDiff = { diff: string; truncated: boolean; generated?: string[] }

const MAX = 20, BIG = 1_000_000   // entries kept; a bigger diff is not kept (it is read again anyway)
const cache = new Map<string, CachedDiff>()

export function cachedDiff(key: string): CachedDiff | null {
  const v = cache.get(key)
  if (v) { cache.delete(key); cache.set(key, v) }   // most recent last
  return v ?? null
}

export function keepDiff(key: string, v: CachedDiff) {
  cache.delete(key)
  if (v.diff.length > BIG) return
  cache.set(key, v)
  while (cache.size > MAX) cache.delete(cache.keys().next().value!)
}
