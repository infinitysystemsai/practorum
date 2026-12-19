// What a lesson step can wait for: a short, fixed list of things the user does. The view that does one sends it
// with didAct() (one line there); the lesson panel listens while a lesson with that step is on screen.
export const ACTS = [
  "palette-opened",    // the command menu opened (⌘K)
  "project-added",     // Add project saved a project
  "run-started",       // New run started a run
  "plan-approved",     // Approve & build (or ⌘↵) on a plan
  "chat-sent",         // a message sent from a chat's composer
  "changes-opened",    // a chat's Changes sheet opened
  "connector-saved",   // Settings → Connectors saved a connector
  "automation-saved",  // the automation form saved
  "readiness-checked", // a readiness report arrived (Check now)
  "readiness-fix",     // Fix in a chat on the readiness page
  "spec-accepted",     // a chat's spec approved (build it here or in a new chat)
  "file-edited",       // an agent edited or wrote a file in a chat
  "cli-updated",       // Diagnostics updated an agent CLI
] as const
/** One of ACTS, `view:<rail mode>` when that view opens (App sends it), or `tool:<name>` when an agent in a chat calls
 *  that tool (the chat view sends it for each new tool call). */
export type Act = (typeof ACTS)[number] | `view:${string}` | `tool:${string}`

const EDITS = new Set(["Edit", "MultiEdit", "Write", "NotebookEdit", "apply_patch"])
/** The acts of chat records that just arrived: each tool call by name, and an edit of a file. */
export function didRecords(records: { event: string; name?: string }[]) {
  for (const r of records) {
    if (r.event !== "tool_call" || !r.name) continue
    didAct(`tool:${r.name}`)
    if (EDITS.has(r.name)) didAct("file-edited")
  }
}

export const didAct = (a: Act) => dispatchEvent(new CustomEvent<Act>("practorum:did", { detail: a }))

// a lesson on screen may set how the next chat started from it begins (`preset: autonomy=low`); that chat takes it once
let preset: Record<string, string> | null = null
export const setLessonPreset = (p: Record<string, string> | null) => { preset = p }
export const takeLessonPreset = () => { const p = preset; preset = null; return p }
