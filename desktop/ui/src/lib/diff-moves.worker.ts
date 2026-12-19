// Finds moved code off the main thread: a large diff's windows and lookups never hold up the page.
import { findMoves, type MoveFile } from "@/lib/diff-moves"

self.onmessage = (e: MessageEvent<{ id: number; files: MoveFile[] }>) => {
  self.postMessage({ id: e.data.id, moves: findMoves(e.data.files) })
}
