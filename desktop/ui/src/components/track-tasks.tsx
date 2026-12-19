import { useContext, useEffect, useState } from "react"
import { TaskTarget } from "@/components/markdown"
import { invoke } from "@/lib/tauri"

/** Task n chips in any thread of a track (its orchestrator shown in the Chat view, the chats it started): the ids
 *  its tasks have; a click opens the task in the track. Inside the track's own view, that view's target wins. */
export function TrackTasks({ ws, children }: { ws?: string; children: React.ReactNode }) {
  const outer = useContext(TaskTarget), [ids, setIds] = useState<Set<string>>(new Set())
  useEffect(() => {
    if (!ws || outer) return
    let live = true
    invoke<{ tasks?: { id: string }[] }>("read_track", { id: ws })
      .then((d) => { if (live) setIds(new Set((d?.tasks || []).map((x) => x.id))) }, () => {})   // a deleted track: plain text
    return () => { live = false }
  }, [ws, outer])
  if (!ws || outer) return <>{children}</>
  const open = (task: string) => dispatchEvent(new CustomEvent("practorum:open-track", { detail: { id: ws, task } }))
  return <TaskTarget.Provider value={{ has: (id) => ids.has(id), open }}>{children}</TaskTarget.Provider>
}
