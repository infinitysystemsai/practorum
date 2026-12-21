// Which keys can stop the agents from any app. The core has the same rule (desk/hotkey.rs); tests/stop-keys.json holds cases for both.
const NAMED = /^([a-z0-9,.;'`[\]\\/=-]|Space|Enter|Escape|Tab|Backspace|Delete|Home|End|Page(Up|Down)|Arrow(Up|Down|Left|Right)|F([1-9]|1\d|20))$/

/** Why a key cannot be one of them: "modifier" (it has none), "types" (the system cannot register it, or it types a character),
 *  "system" (every app edits with it, or the system keeps it), or "" when it can. */
export function refused(test: string, mac: boolean): "" | "modifier" | "types" | "system" {
  const mods = test.split("+"), key = mods.pop() || "", [ctrl, alt, meta] = ["ctrl", "alt", "meta"].map((m) => mods.includes(m))
  if (!ctrl && !alt && !meta) return "modifier"
  if (!NAMED.test(key) || (alt && !ctrl && !meta && key.length === 1)) return "types"
  // no app edits with ⌃⌥ and a key
  const free = ctrl && alt, moves = /^(Arrow(Up|Down|Left|Right)|Backspace|Delete)$/.test(key)
  if (!free && ((ctrl && !meta && /^[a-z]$/i.test(key)) || ((alt || meta) && moves))) return "system"
  if (mac) return ""
  // elsewhere the system keeps every key with the Windows key, F12 (for debuggers), and the ones that switch or close windows or
  // the input method, and Control does what ⌘ and ⌥ do on a Mac
  const kept = meta || /^(F12|Tab|Escape)$/.test(key) || (key === "F4" && alt && !ctrl) || (key === "Delete" && free)
    || (!free && (moves || /^(Space|Home|End)$/.test(key)))
  return kept ? "system" : ""
}

/** Off the Mac the table and the saved keys name Ctrl as ⌘ (shortcuts.ts), but these keys are kept as they are pressed. This is
 *  such a key as the table would name it. */
export const asTable = (test: string) => /\bctrl\+/.test(test) && !/\balt\+/.test(test) ? test.replace("ctrl+", "meta+") : test
