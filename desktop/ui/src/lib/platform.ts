// What the app shows and answers to on this system. The UI is written for the Mac: its key signs, and its words for the
// computer, the file manager and where secrets are kept. `here` turns a text into this system's; on a Mac it stays.
const name = globalThis.navigator?.platform || "Mac"
export const MAC = /Mac|iP/.test(name)
export const WINDOWS = /^Win/.test(name)
export const LINUX = /^Linux/.test(name)
/** Where agents can work in the user's other apps, and so where the keys are that stop them from any app. */
export const COMPUTER = MAC || WINDOWS || LINUX

const WORDS: [RegExp, string][] = [
  [/⌘-(?=[a-z])/g, "Ctrl-"], [/⌘(?=[^\s,])/g, "Ctrl+"], [/⌘/g, "Ctrl"],
  [/⌃(?=[^\s,])/g, "Alt+"], [/⌃/g, "Alt"],   // ⌃ + a digit opens a row: Ctrl has the pages there (shortcuts.ts)
  [/\bOption (?=Shift)/g, "Alt "], [/⌥(?=[^\s,])/g, "Alt+"], [/⌥/g, "Alt"], [/⇧(?=[^\s,])/g, "Shift+"], [/⇧/g, "Shift"],
  [/\b([Tt]his|[Yy]our|[Tt]he) Mac\b/g, "$1 computer"], [/\bin Finder\b/g, "in the file manager"],
  [/\b(the )?(macOS )?Keychain\b/g, "$1system keychain"],
  // only the Mac has a bin that the core uses (worktrees.rs to_trash): elsewhere what is deleted is gone
  [/\bgo to the Trash(, where you can put them back)?/g, "are deleted for good"], [/\bgoes to the Trash\b/g, "is deleted for good"], [/\bmoved to the Trash\b/g, "deleted for good"],
  [/\bwith macOS\b/g, "with the system"], [/^macOS\b/g, "System"], [/\bmacOS\b/g, "system"],
]
export const here = (s: string) =>
  MAC || !/[⌘⌃⌥⇧]|Option Shift|Mac\b|macOS|Finder|Keychain|Trash/.test(s) ? s : WORDS.reduce((out, [from, to]) => out.replace(from, to), s)
