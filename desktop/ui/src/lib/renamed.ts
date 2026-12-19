// The app's earlier name was "foreman", and its tracks were called by other words: saved settings move to the current
// keys and words once, before anything reads them. Imported first in main.tsx, so no other module has read them yet.
const OLD = "foreman"
const now = (s: string) => s.split(`/.${OLD}`).join("/.practorum").split(`"${OLD}Home"`).join(`"practorumHome"`)
  .replace(/workstream/g, "track").replace(/Workstream/g, "Track").replace(/ledger/g, "logbook").replace(/Ledger/g, "Logbook")
for (const key of Object.keys(localStorage)) {
  if (!key.startsWith(OLD)) continue
  const value = localStorage.getItem(key)
  const next = now("practorum" + key.slice(OLD.length))
  if (value !== null && localStorage.getItem(next) === null) localStorage.setItem(next, now(value))
  localStorage.removeItem(key)
}
