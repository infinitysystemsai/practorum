// Search in Settings: one index of the sections and fields of every tab; a match opens its tab and
// scrolls to it. The UI checks open every entry, so a renamed or removed field fails there.
import { useState } from "react"
import { Search } from "lucide-react"
import { Input } from "@/components/ui/input"
import { t, tn } from "@/lib/i18n"
import { SHORTCUTS } from "@/lib/shortcuts"

/** tab, section title, field label ("" for the section itself), extra words to find it by */
export type Entry = [tab: string, section: string, label: string, words?: string]
const rows = (tab: string, section: string, labels: string[], words = ""): Entry[] =>
  [[tab, section, "", words], ...labels.map((l): Entry => [tab, section, l, words])]

export const SETTINGS_INDEX: Entry[] = [
  ...rows("general", "Safety", ["Show me the plan before anything is built", "Ask me before a merge", "Sandbox the build agent and the checks", "Check readiness before building",
    "Block on failing tests in the readiness check", "Open a pull request when a run finishes", "PR base branch", "Name Practorum in pull requests"], "approve plan pr readiness build tests merge risk"),
  ...rows("general", "Safety", ["Builds may use Docker"], "sandbox container podman socket"),
  ...rows("general", "Run limits", ["Parallel builders", "Attempts per feature", "Step budget", "Time budget (minutes)", "Cost cap per run (USD)", "Stop a build with no output for (minutes)", "Allow plans without an end-to-end check",
    "Don't block on left-undone notes"], "budget money idle timeout e2e parallel attempts steps acknowledge"),
  ...rows("general", "Tools on this Mac", [], "git gh python claude codex installed"),
  ...rows("general", "Updates", [], "version upgrade install automatically"),   // its switches show only in a build with an updater
  ...rows("appearance", "Theme", [], "dark light mode system colors"),
  ...rows("appearance", "Color preset", [], "palette"),
  ...rows("appearance", "Look and feel", ["Accent", "Interface font", "Code font", "Text size", "Tool rows", "Reduce motion", "Frosted sidebar"], "font size density animation vibrancy blur transparent"),
  ...rows("appearance", "New chat screen", [], "logo background image look"),
  ...rows("appearance", "Theme file", [], "copy theme json import export share"),
  ...rows("notifications", "Notify me when", ["A plan waits for approval", "A merge waits for your yes", "An agent needs your input", "A run pauses", "A run finishes", "A run fails",
    "A chat reply arrives", "An automation finishes"], "alerts"),
  ...rows("notifications", "When and how", ["Only while Practorum is in the background", "Play a sound", "Volume", "Try it"], "alerts sound test loud quiet file own"),
  ...rows("inbox", "Inbox", ["Plans waiting for approval", "Merges waiting for your yes", "Agent questions", "Review comments", "Failing automations", "Paused runs", "Failed runs", "Finished runs", "Finished chat turns"], "unread items"),
  ...rows("engines", "Engines", ["Builder", "Reviewer"], "claude codex validator agent"),
  ...rows("engines", "Run defaults", ["Plan", "Build", "Review"], "model reasoning effort"),
  ...rows("chats", "Defaults for new chats", [], "model reasoning access autonomy plan spec"),
  ...rows("chats", "Composer", ["Ask before stopping a turn or a run"], "esc stop confirm run"),
  ...rows("models", "Model sources", [], "providers openrouter ollama api key"),
  ...rows("connectors", "Connectors", [], "mcp servers tools"),
  ...rows("connectors", "Issue links", [], "linear jira slack keys"),
  ...rows("skills", "Skills and plugins", [], "commands"),
  ...rows("skills", "Plugins", []),
  ...rows("plugins", "Plugin marketplaces", [], "catalog marketplace add update remove"),
  ...rows("plugins", "Plugins", [], "install uninstall enable disable"),
  ...rows("worktrees", "Worktrees", ["Worktrees to keep"], "copy env setup checkout profiles limit"),
  ...rows("worktrees", "Cleanup", [], "remove delete branches worktrees disk"),
  ...rows("services", "Services", [], "dev server port health"),
  ...rows("permissions", "Permissions", [], "allow block ask commands"),
  ...rows("permissions", "Saved permission rules", [], "allow always"),
  ...rows("permissions", "Folders", [], "trust trusted"),
  ...rows("computer", "App lists", [], "computer use background mode apps allow mac"),
  ...rows("computer", "When nobody is there", [], "computer use skip wait send delete pay away unattended"),
  ...rows("computer", "Projects", [], "computer use testers runs apps windows programs sandbox"),
  ...rows("secrets", "Secrets", [], "keychain tokens keys passwords api"),
  ...rows("diffs", "Diffs", ["Diffs open as", "Wrap long lines", "Changed lines show", "Hide whitespace-only changes"], "split unified layout markers"),
  ...rows("account", "Account", ["Plan"], "sign in github login pro team upgrade billing subscription relay phone"),
  ...rows("account", "Usage data", ["Send weekly usage counts"], "telemetry analytics privacy statistics"),
  ...rows("diagnostics", "Diagnostics", [], "bug report logs versions support"),
  ...rows("advanced", "Advanced", ["Engine location"], "practorum_home path"),
  ...rows("shortcuts", "Keyboard shortcuts", [], "keys hotkeys turn off"),
  ...SHORTCUTS.flatMap(([group, list]) => rows("shortcuts", group, list.map((s) => s.label), "keys shortcut " + group)),
]

const words = (s: string) => s.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean)
/** Edit distance at most 1: one letter added, dropped or changed. */
function near(a: string, b: string) {
  if (Math.abs(a.length - b.length) > 1) return false
  let i = 0
  while (i < a.length && a[i] === b[i]) i++
  return a.slice(i + 1) === b.slice(i + 1) || a.slice(i + 1) === b.slice(i) || a.slice(i) === b.slice(i + 1)
}
/** How well a typed word fits a word of the index: whole word 4, its start 3, inside it 2, one typo away 1 (4+ letters; its start too). */
const fit = (w: string, h: string) => h === w ? 4 : h.startsWith(w) ? 3 : h.includes(w) ? 2
  : w.length >= 4 && [h, h.slice(0, w.length), h.slice(0, w.length + 1)].some((x) => near(w, x)) ? 1 : 0

/** The index entries that fit every word of `q`, best first: a word in the
 *  entry's own name counts more than one in its section, tab or extra words. */
export function matchSettings(q: string, tabLabel: (tab: string) => string): Entry[] {
  const typed = words(q)
  if (!typed.length) return []
  return SETTINGS_INDEX.map((e, i) => {
    const [tab, section, label, more] = e
    const own = words(label || section)
    const other = words(`${label ? section : ""} ${tabLabel(tab)} ${more || ""}`)
    let score = 0
    for (const w of typed) {
      const best = Math.max(0, ...own.map((h) => { const f = fit(w, h); return f && f * 2 + 1 }), ...other.map((h) => fit(w, h) * 2))
      if (!best) return null
      score += best
    }
    return { e, i, score }
  }).filter((x) => x !== null).sort((a, b) => b.score - a.score || a.i - b.i).map((x) => x.e)
}

// a field for the Settings page to show once it has drawn (the palette asks from any page)
let wanted = ""
export function showSetting(text: string) { wanted = text; dispatchEvent(new Event("practorum:show-setting")) }
export const takeSetting = () => { const x = wanted; wanted = ""; return x }

/** The search box; while it holds a query, its matches stand in for the tab list (`children`). */
export function SettingsSearch({ tabs, onPick, children }: { tabs: { id: string; label: string }[]; onPick: (tab: string, text: string) => void; children: React.ReactNode }) {
  const [q, setQ] = useState("")
  const words = q.toLowerCase().split(/\s+/).filter(Boolean)
  const tabLabel = (id: string) => t(tabs.find((x) => x.id === id)?.label || id)
  const found = matchSettings(q, tabLabel).slice(0, 40)
  const pick = ([tab, section, label]: Entry) => { setQ(""); onPick(tab, label || section) }
  return (
    <div className="flex flex-col gap-1">
      <div className="relative mb-1">
        <Search className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground" />
        <Input id="settings-search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Search settings")} aria-label={t("Search settings")}
          aria-controls={words.length ? "settings-results" : undefined} className="h-8 pl-7 text-sm"
          onKeyDown={(e) => {
            if (e.key === "Enter" && found[0]) { e.preventDefault(); pick(found[0]) }
            if (e.key === "Escape" && q) { e.preventDefault(); setQ("") }
          }} />
      </div>
      <span className="sr-only" role="status">{words.length ? tn(found.length, "{n} match", "{n} matches") : ""}</span>
      {!!words.length && (
        <ul id="settings-results" className="flex flex-col gap-0.5" aria-label={t("Matching settings")}>
          {found.map((e) => (
            <li key={e.join("|")}>
              <button className="settings-hit flex w-full flex-col items-start rounded-md px-2 py-1.5 text-left hover:bg-muted" data-hit-tab={e[0]} onClick={() => pick(e)}>
                <span className="text-sm">{t(e[2] || e[1])}</span>
                <span className="text-xs text-muted-foreground">{tabLabel(e[0])}{e[2] ? ` › ${t(e[1])}` : ""}</span>
              </button>
            </li>
          ))}
          {!found.length && <li className="px-2 py-1.5 text-sm text-muted-foreground">{t("No settings match")}</li>}
        </ul>
      )}
      {!words.length && children}
    </div>
  )
}

/** The heading or field label with this text in the settings pane, and the control it names (if any). */
export function findSetting(root: HTMLElement, text: string): { el: HTMLElement; control: HTMLElement | null } | null {
  for (const el of root.querySelectorAll<HTMLElement>("h1, h2, h3, label")) {
    const own = el.tagName === "LABEL" && el.firstElementChild?.tagName === "SPAN" ? el.firstElementChild : el
    if (own.textContent?.trim() !== text) continue
    const id = el.getAttribute("for")
    return { el: el.tagName === "LABEL" ? el.parentElement || el : el.closest("section") || el, control: id ? document.getElementById(id) : null }
  }
  return null
}
