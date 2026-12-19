import type { AgentRecord } from "@/components/transcript"

/** A local dev server's address in text (a terminal line, a tool's output). */
export const DEV_URL = /https?:\/\/(?:localhost|127\.0\.0\.1):\d+\/?/
const ANSI = /\x1b\[[0-9;?]*[A-Za-z]/g
const SHELL = /^(bash|shell|exec|exec_command|local_shell|command_execution)$/i

/** The first dev-server address in a piece of output, colours removed; "" when none. */
export const devUrlOf = (text?: string) => (text ? text.replace(ANSI, "").match(DEV_URL)?.[0] ?? "" : "")

/** The newest dev-server address the agent's shell commands printed or named (curl, open, a test run); "" when none.
 *  `printed`: only addresses a command printed (a server it started says where it listens), not ones it ran against. */
export function devUrlIn(records: AgentRecord[], printed = false): string {
  let last = "", tool = ""
  const names = new Map<string, string>()   // a call's id → its tool, for results filed apart from their call
  for (const m of records) {
    if (m.event === "tool_call") {
      tool = m.name || ""
      if (m.id) names.set(m.id, tool)
      if (SHELL.test(tool)) last = devUrlOf(m.output) || (printed ? "" : devUrlOf(m.detail)) || last   // what it printed, else the address it ran against
    } else if (m.event === "tool_result" && SHELL.test((m.id && names.get(m.id)) || tool)) last = devUrlOf(m.output) || last
  }
  return last
}
