// Every keyboard shortcut in one table: the shortcut sheet shows it, Settings → Shortcuts turns entries
// off or gives them another key, and a guard in front of every other key listener makes a turned-off shortcut do
// nothing. A rebound one: the guard hands the app's listeners the table's key when the new one is pressed, and
// stops the old one. The ids of the menu-bar entries are the same in the app menu (menu.rs), which follows both.
import { COMPUTER, here, MAC } from "@/lib/platform"
import { loadSettings } from "@/lib/settings"
import { asTable, refused } from "@/lib/stop-keys"

export type Shortcut = {
  id: string; keys: string[]; label: string
  // the key as a test, alternatives split by "|": "meta+k", "ctrl+l", "alt+shift+ArrowUp", "j", "shift+g",
  // "alt+Space" (Space by its code). No test: it cannot be turned off (typing, mouse, or part of another one).
  match?: string
  in?: string   // only while the focus is inside this (the chat box); unmodified keys otherwise only outside text fields
  on?: string   // only while this is on screen (the Inbox)
  notTyping?: true   // with a modifier too, only outside text fields (where the key means something else)
  typing?: true      // in text fields too, though its modifier is ⌥ (⌥Space dictates into the message box)
  letter?: true      // turned off, it is a typed letter again: the guard lets it through, its own handler checks shortcutOn
  fixed?: true       // cannot get another key (several keys, or its key up matters too)
  everywhere?: true  // works in every app: the core registers it with the system (desk/hotkey.rs), no listener here acts on it
}

const INBOX = "#inbox", BOX = "#chat-input", REVIEWS = "#reviews"
export const SHORTCUTS: [string, Shortcut[]][] = [
  ["Anywhere", [
    { id: "palette", keys: ["⌘", "K"], label: "Search runs, chats and commands", match: "meta+k" },
    { id: "new", keys: ["⌘", "N"], label: "New run, or new chat in Chat", match: "meta+n" },
    { id: "new-window", keys: ["⌘", "⇧", "N"], label: "New window", match: "meta+shift+n" },
    { id: "close", keys: ["⌘", "W"], label: "Close the tile, or else the window", match: "meta+w" },
    { id: "inbox", keys: ["⌘", "I"], label: "Inbox", match: "meta+i" },
    { id: "runs", keys: ["⌘", "1"], label: "Runs", match: "meta+1" },
    { id: "chat", keys: ["⌘", "2"], label: "Chat", match: "meta+2" },
    { id: "automations", keys: ["⌘", "3"], label: "Automations", match: "meta+3" },
    { id: "settings", keys: ["⌘", ","], label: "Settings", match: "meta+," },
    { id: "list", keys: ["⌘", "B"], label: "Show or hide the list", match: "meta+b" },
    { id: "sidebar", keys: ["⌘", "\\"], label: "Hide or show the sidebar", match: "meta+\\" },
    { id: "back", keys: ["⌘", "["], label: "Back to the view before", match: "meta+[" },
    { id: "forward", keys: ["⌘", "]"], label: "Forward again", match: "meta+]" },
    { id: "zoom-in", keys: ["⌘", "+"], label: "Zoom in", match: "meta+=|meta++" },
    { id: "zoom-out", keys: ["⌘", "-"], label: "Zoom out", match: "meta+-" },
    { id: "zoom-reset", keys: ["⌘", "0"], label: "Actual size", match: "meta+0" },
    { id: "rail-up", keys: ["⌥", "⇧", "↑"], label: "Move the focused rail section up", match: "alt+shift+ArrowUp" },
    { id: "rail-down", keys: ["⌥", "⇧", "↓"], label: "Move the focused rail section down", match: "alt+shift+ArrowDown" },
    { id: "list-prev", keys: ["⌥", "↑"], label: "Previous run or chat in the list", match: "alt+ArrowUp" },
    { id: "list-next", keys: ["⌥", "↓"], label: "Next run or chat in the list", match: "alt+ArrowDown" },
    { id: "row-n", keys: ["⌃", "1–9"], label: "Open the first to ninth row of the list (hold ⌃ to see the numbers)",
      match: "ctrl+1|ctrl+2|ctrl+3|ctrl+4|ctrl+5|ctrl+6|ctrl+7|ctrl+8|ctrl+9", notTyping: true, fixed: true },
    { id: "approve", keys: ["⌘", "↵"], label: "Approve the plan on screen, or the merge you are on", match: "meta+Enter", notTyping: true },
    { id: "stop", keys: ["Esc"], label: "Stop the run or chat on screen", match: "Escape" },
    { id: "nav-mode", keys: ["⌘", ";"], label: "Keyboard navigation: jump between areas", match: "meta+;" },
    { id: "shortcuts", keys: ["⌘", "/"], label: "Show these shortcuts", match: "meta+/" },
    ...(COMPUTER ? [{ id: "stop-everywhere", keys: ["⌃", "⌥", "."], label: "Stop every agent in your apps, from any app", match: "ctrl+alt+.", everywhere: true } as Shortcut] : []),
  ]],
  ["In keyboard navigation", [
    { id: "nav-areas", keys: ["R", "S", "M", "P"], label: "Jump to the rail, the list, the main view or the panel" },
    { id: "nav-move", keys: ["J", "K"], label: "Next or previous item in the area" },
    { id: "nav-area", keys: ["H", "L"], label: "Area before or after" },
    { id: "nav-open", keys: ["↵"], label: "Open the item and leave" },
    { id: "nav-leave", keys: ["Esc"], label: "Leave keyboard navigation" },
  ]],
  ["In the Inbox", [
    { id: "inbox-next", keys: ["J"], label: "Next item", match: "j", on: INBOX },
    { id: "inbox-prev", keys: ["K"], label: "Previous item", match: "k", on: INBOX },
    { id: "inbox-first", keys: ["G", "G"], label: "First item", match: "g", on: INBOX, fixed: true },
    { id: "inbox-last", keys: ["⇧", "G"], label: "Last item", match: "shift+g", on: INBOX },
    { id: "inbox-open", keys: ["↵"], label: "Open the item" },
    { id: "inbox-source", keys: ["O"], label: "Open the item's run or chat", match: "o", on: INBOX },
    { id: "inbox-done", keys: ["E"], label: "Mark done, or restore a done item", match: "e", on: INBOX },
    { id: "inbox-unread", keys: ["U"], label: "Mark read or unread", match: "u", on: INBOX },
    { id: "inbox-all-done", keys: ["⇧", "E"], label: "Mark all shown done", match: "shift+e", on: INBOX },
    { id: "inbox-snooze", keys: ["S"], label: "Snooze the item", match: "s", on: INBOX },
    { id: "inbox-info", keys: ["I"], label: "Show or hide the details", match: "i", on: INBOX },
  ]],
  ["On the Reviews page", [
    { id: "pr-github", keys: ["O", "G"], label: "Open the pull request on GitHub", match: "g", on: REVIEWS, letter: true },
    { id: "pr-copy-link", keys: ["C", "L"], label: "Copy the pull request's link", match: "l", on: REVIEWS, letter: true },
    { id: "pr-next", keys: ["J"], label: "Next pull request in the list", match: "j", on: REVIEWS, letter: true },
    { id: "pr-prev", keys: ["K"], label: "Previous pull request in the list", match: "k", on: REVIEWS, letter: true },
    { id: "review-submit", keys: ["⌘", "↵"], label: "Send the review as a comment (in the review box)", match: "meta+Enter", in: "#review-body" },
  ]],
  ["In a run or chat", [
    { id: "terminal", keys: ["⌘", "J"], label: "Terminal panel", match: "meta+j" },
    { id: "files", keys: ["⌘", "⇧", "E"], label: "Files panel", match: "meta+shift+e" },
    { id: "browser", keys: ["⌘", "⇧", "B"], label: "Browser panel", match: "meta+shift+b" },
  ]],
  ["In a chat", [
    { id: "autonomy", keys: ["⌘", "⇧", "P"], label: "Change what the agent may do", match: "meta+shift+p" },
    { id: "model", keys: ["⌘", "⇧", "M"], label: "Pick the model", match: "meta+shift+m" },
    { id: "find", keys: ["⌘", "F"], label: "Find in the chat or page", match: "meta+f" },
    { id: "changes", keys: ["⌘", "⇧", "D"], label: "Changes: review and commit", match: "meta+shift+d" },
    { id: "side-chat", keys: ["⌘", "⇧", "A"], label: "Side chat: ask while the agent works", match: "meta+shift+a" },
    { id: "turn-prev", keys: ["K"], label: "Previous message you sent (thread focused)", match: "k", in: "#chat-thread", letter: true },
    { id: "turn-next", keys: ["J"], label: "Next message you sent (thread focused)", match: "j", in: "#chat-thread", letter: true },
    { id: "turn-tools", keys: ["E"], label: "Open or close that turn's tool calls (thread focused)", match: "e", in: "#chat-thread", letter: true },
    { id: "dictate", keys: ["⌥", "Space"], label: "Dictate: hold to talk, or tap to start and stop", match: "alt+Space", typing: true, fixed: true },
    { id: "tile", keys: ["⌘", "click"], label: "Open a chat of the list in a tile" },
    { id: "computer-stop", keys: ["⌘", "."], label: "Stop computer use in every chat (always on)" },
  ]],
  ["In the chat box", [
    { id: "send", keys: ["↵"], label: "Send, or queue it while the agent works" },
    { id: "newline", keys: ["⇧", "↵"], label: "New line (in a list: the next item)" },
    { id: "recall", keys: ["↑"], label: "Earlier message (in an empty box)", match: "ArrowUp", in: BOX },
    { id: "mention", keys: ["@"], label: "Insert a file of the chat's folder" },
    { id: "slash", keys: ["/"], label: "Commands (in an empty box)" },
    { id: "spec", keys: ["⇧", "Tab"], label: "Plan first on or off", match: "shift+Tab", in: BOX },
    { id: "reasoning", keys: ["Tab"], label: "Next reasoning level; indents in a list or code block (Esc, then Tab leaves the box)", match: "Tab", in: BOX },
    { id: "clear", keys: ["Esc", "Esc"], label: "Clear the box" },
  ]],
]
const ALL = SHORTCUTS.flatMap(([, l]) => l)

const FIELD = "input,textarea,select,[role=combobox]"
export const inField = (t: EventTarget | null) => !!t && ((t as HTMLElement).matches?.(FIELD) || (t as HTMLElement).isContentEditable)
const POPUP = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]'

/** Whether a key event is this one test ("meta+shift+n"). Shift counts for letters and named keys only: "+" needs it. */
function keyIs(test: string, e: KeyboardEvent) {
  const parts = test.split("+"), key = parts.pop() || "+", mods = new Set(parts)
  if (e.metaKey !== mods.has("meta") || e.ctrlKey !== mods.has("ctrl") || e.altKey !== mods.has("alt")) return false
  if ((mods.has("shift") || /^[a-z]$/i.test(key) || key.length > 1) && e.shiftKey !== mods.has("shift")) return false
  return key === "Space" ? e.code === "Space" : e.key.toLowerCase() === key.toLowerCase()
}
export function hits(s: Shortcut, e: KeyboardEvent) {
  if (!s.match?.split("|").some((t) => keyIs(t, e))) return false
  if (s.in) return !!(e.target as HTMLElement | null)?.closest?.(s.in)
  if (s.on && !document.querySelector(s.on)) return false
  return ((e.metaKey || e.ctrlKey) && !s.notTyping) || !!s.typing || !inField(e.target)
}
export const shortcutOn = (id: string) => !loadSettings().shortcutsOff?.includes(id)

/** Whether Settings → Shortcuts can give this entry another key. */
export const rebindable = (s: Shortcut) => !!s.match && !s.letter && !s.fixed

/** The key test an entry answers to now: the one set in Settings, else the table's. */
export const keyOf = (s: Shortcut, keys = loadSettings().shortcutKeys) => (rebindable(s) && keys?.[s.id]) || s.match || ""

const MOD_SIGN: Record<string, string> = { meta: "⌘", ctrl: MAC ? "⌃" : "Ctrl", alt: "⌥", shift: "⇧" }
const KEY_SIGN: Record<string, string> = { ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→", Enter: "↵", Escape: "Esc", Backspace: "⌫", "=": "+" }
/** A key test as the keys to show: "meta+shift+k" → ⌘ ⇧ K. */
export const keySigns = (test: string) => {
  const parts = test.split("|")[0].split("+"), key = parts.pop() || "+"
  return [...parts.map((m) => MOD_SIGN[m] || m), KEY_SIGN[key] || (key.length === 1 ? key.toUpperCase() : key)]
}
/** The keys an entry shows: its new key once rebound, else the table's. */
export const signsOf = (s: Shortcut, keys = loadSettings().shortcutKeys) => (rebindable(s) && keys?.[s.id] ? keySigns(keys[s.id]) : s.everywhere ? keySigns(s.match!) : s.keys).map(here)
const SAID: Record<string, string> = { "⌘": "Command", "⌃": "Control", "⌥": "Option", "⇧": "Shift", "↑": "Up", "↓": "Down", "←": "Left", "→": "Right", "↵": "Enter", "⌫": "Backspace" }
/** An entry's keys as one text ("⌘K"), or as words for a screen reader ("Command K"); "" while it is turned off. */
export function keysOf(id: string, said = false) {
  const s = ALL.find((x) => x.id === id)
  if (!s || !shortcutOn(id)) return ""
  return said ? signsOf(s).map((k) => SAID[k] || k).join(" ") : signsOf(s).join(MAC ? "" : "+")
}
/** A tooltip's text with the entry's keys after it: "Back (⌘[)". */
export const withKeys = (text: string, id: string) => { const k = keysOf(id); return k ? `${text} (${k})` : text }

/** The test a key press would be ("meta+shift+k"); null for a modifier on its own. Shift goes only with letters and
 *  named keys, as in keyIs: "+" is a shifted key already. */
export function testOf(e: KeyboardEvent): string | null {
  if (["Meta", "Control", "Alt", "Shift", "CapsLock", "Fn", "Dead", "Unidentified"].includes(e.key)) return null
  const key = e.code === "Space" ? "Space" : e.key.length === 1 ? e.key.toLowerCase() : e.key
  const shift = e.shiftKey && (/^[a-z]$/.test(key) || key.length > 1)
  return [e.metaKey && "meta", e.ctrlKey && "ctrl", e.altKey && "alt", shift && "shift", key].filter(Boolean).join("+")
}

// keys macOS or the app keep for themselves: Quit, Hide, Minimize, Full Screen, the edit keys, the window switcher, ⌘.
// (stops computer use), and the chat box's Enter
const SYSTEM = new Set(["meta+q", "meta+h", "meta+alt+h", "meta+m", "meta+ctrl+f", "meta+c", "meta+v", "meta+x", "meta+a", "meta+z", "meta+shift+z",
  "meta+Tab", "meta+`", "meta+.", "meta+Space", "ctrl+Space", ...(MAC ? [] : ["alt+F4", "meta+y"]), "Enter", "shift+Enter"])
/** A key of an entry as the table names it. */
const named = (s: Shortcut, key: string) => !MAC && s.everywhere ? asTable(key) : key
/** Why `test` cannot be `s`'s key: "system", the label of the shortcut that has it where both apply, for one that works
 *  in every app also "modifier" (it has none) or "types" (the system cannot register it, or it types a character), or "" when it
 *  is free. Without ⌘, ⌃ or ⌥ a key types, presses a button or scrolls: only a page's own shortcut (never in a text
 *  field) may have one, and one that works anywhere only Esc or F1–F24. Keys text fields edit with are refused too. Its own table key is
 *  always fine. */
export function clashOf(s: Shortcut, test: string, keys = loadSettings().shortcutKeys): string {
  const low = named(s, test).toLowerCase(), scope = (x: Shortcut) => x.in || x.on || ""
  if ([...SYSTEM].some((k) => k.toLowerCase() === low)) return "system"
  const mods = test.split("+"), key = mods.pop() || "", has = (m: string) => mods.includes(m)
  if (s.everywhere) {
    const why = refused(test, MAC)
    if (why) return why
  } else if (!s.match?.split("|").includes(test)) {
    if (!s.on && !has("meta") && !has("ctrl") && !has("alt") && (s.in || !/^(Escape|F([1-9]|1\d|2[0-4]))$/.test(key))) return "system"
    // text fields edit with ⌃ + a letter (line start, the terminal's ⌃C) and ⌘ or ⌥ + an arrow, ⌫ or ⌦ (caret moves)
    if (has("ctrl") && !has("meta") && /^[a-z]$/i.test(key)) return "system"
    if ((has("meta") || has("alt")) && /^(Arrow(Up|Down|Left|Right)|Backspace|Delete)$/.test(key)) return "system"
    // in a text box ⌥ + a key types a character on many layouts (é, č, ®)
    if (s.in && has("alt") && !has("meta") && !has("ctrl") && key.length === 1) return "system"
  }
  const other = ALL.find((x) => x.id !== s.id && x.match && (!scope(x) || !scope(s) || scope(x) === scope(s))
    && keyOf(x, keys).split("|").some((k) => named(x, k).toLowerCase() === low))
  return other ? other.label : ""
}

/** With macOS "Keyboard navigation" off (the default), WebKit's Tab goes only to text fields and to what has a tabindex:
 *  as Tab is pressed, before it moves, the other controls on the page get one. */
export function installTabStops() {
  addEventListener("keydown", (e) => {
    if (e.key === "Tab") document.querySelectorAll<HTMLElement>(":is(button, a[href], input):not([tabindex], :disabled)").forEach((el) => { el.tabIndex = 0 })
  }, true)
}

const REBOUND = Symbol("rebound")
/** A key event as its shortcut's table key (the app menu's items send these): the guard lets it through as it is. */
export const asTableKey = (e: KeyboardEvent) => { Object.defineProperty(e, REBOUND, { value: true }); return e }

/** Off the Mac, Ctrl is ⌘, and Alt + a digit is ⌃ + it: the press goes on as the Mac's, so the table and every listener
 *  know one set of keys. The terminal keeps its Ctrl and Alt keys (Ctrl+Shift, but for copy and paste, is the app's there too),
 *  Ctrl+Alt types characters on many layouts, and Ctrl+Tab is the same on every system. Keys for every app are recorded as they
 *  are pressed. */
function asMacKey(e: KeyboardEvent) {
  if (document.documentElement.getAttribute("data-recording-key") === "pressed") return
  const cmd = e.ctrlKey && !e.altKey && !/^(Control|Shift|Tab)$/.test(e.key)
  const row = e.altKey && !e.ctrlKey && !e.shiftKey && /^[1-9]$/.test(e.key)
  if (e.metaKey || !(cmd || row)) return
  if ((row || !e.shiftKey || /^[cv]$/i.test(e.key)) && (e.target as HTMLElement | null)?.closest?.(".xterm")) return
  e.stopImmediatePropagation()
  const again = new KeyboardEvent("keydown", { key: e.key, code: e.code, repeat: e.repeat, shiftKey: e.shiftKey, metaKey: cmd, ctrlKey: row, bubbles: true, cancelable: true })
  if (!(e.target || document.body).dispatchEvent(again)) e.preventDefault()
}

/** Registered before the app's own listeners (capture, on the window): a turned-off shortcut never reaches them,
 *  nor the app menu (its key is kept from the page's default); a rebound one reaches them as its table key.
 *  Open popups and keyboard navigation keep their keys, and so does Settings → Shortcuts. */
export function installShortcutGuard() {
  // a key an input method is composing with (Enter picks a candidate) is the input method's: no composer sends on it
  // (WebKit ends the composition before that keydown, so only keyCode 229 tells)
  addEventListener("keydown", (e) => { if (e.isComposing || e.keyCode === 229) e.stopImmediatePropagation() }, true)
  if (!MAC) addEventListener("keydown", asMacKey, true)
  addEventListener("keydown", (e) => {
    const { shortcutsOff: off = [], shortcutKeys: keys = {} } = loadSettings()
    if ((e as KeyboardEvent & { [REBOUND]?: true })[REBOUND] || (!off.length && !Object.keys(keys).length)) return
    const root = document.documentElement
    if (root.hasAttribute("data-nav") || root.hasAttribute("data-recording-key") || document.querySelector(POPUP)) return
    // Settings → Shortcuts keeps Tab, Space and Enter, so Reset is reachable whatever key was saved
    if (!e.metaKey && !e.ctrlKey && !e.altKey && (e.target as HTMLElement | null)?.closest?.("#shortcut-settings")) return
    const moved = ALL.find((s) => rebindable(s) && keys[s.id] && !off.includes(s.id) && hits({ ...s, match: keys[s.id] }, e))
    if (moved) {
      e.stopImmediatePropagation(); e.preventDefault()
      const parts = moved.match!.split("|")[0].split("+"), key = parts.pop() || "+"
      const again = new KeyboardEvent("keydown", { key: key === "Space" ? " " : key, code: key === "Space" ? "Space" : "", bubbles: true, cancelable: true,
        metaKey: parts.includes("meta"), ctrlKey: parts.includes("ctrl"), altKey: parts.includes("alt"), shiftKey: parts.includes("shift") })
      ;(e.target || document.body).dispatchEvent(asTableKey(again))
      return
    }
    if (!ALL.some((s) => (off.includes(s.id) || (rebindable(s) && keys[s.id])) && !s.letter && hits(s, e))) return
    e.stopImmediatePropagation()
    if (e.metaKey || e.ctrlKey) e.preventDefault()
  }, true)
}
