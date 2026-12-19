import { useEffect, useRef } from "react"
import { invoke, setTrustAsker } from "@/lib/tauri"
import { toastError } from "@/lib/errors"
import { t } from "@/lib/i18n"

/** The error a chat turn or run start gives for a folder nobody decided on yet (see permissions.rs). */
export const trustFolder = (e: unknown) => /^trust-needed:(.+)$/s.exec(String(e))?.[1] || ""

/** "Trust this folder?": the core asks it in a native dialog (permissions.rs set_folder_trust), so no page can trust
 *  a folder for the user. Resolves to the decision saved (true, false), or null when the user cancelled. */
export async function askFolderTrust(folder: string, run: boolean): Promise<boolean | null> {
  try { return (await invoke<boolean | null>("set_folder_trust", { folder, trusted: true, run })) ?? null }
  catch (e) { toastError(e, t("Could not save it")); return null }
}

/** Asks about `folder` once it is set (the first time a chat or run works there); the answer is remembered.
 *  `onDone(trusted)` runs once it is saved, to try again; then `onClose`. Shows nothing itself. */
export function TrustDialog({ folder, onClose, onDone, run = false }: {
  folder: string; onClose: () => void; onDone: (trusted: boolean) => void; run?: boolean
}) {
  const asking = useRef("")
  useEffect(() => {
    if (!folder || asking.current === folder) return   // one question per folder (a second effect run asks nothing)
    asking.current = folder
    askFolderTrust(folder, run).then((saved) => { asking.current = ""; if (saved != null) onDone(saved); onClose() })
  }, [folder])  // eslint-disable-line react-hooks/exhaustive-deps
  return null
}

/** The same question for any trust-gated command (lib/tauri.ts TRUST_GATED): mounted once, it asks and lets the
 *  command try again once the answer is saved. */
export function TrustHost() {
  useEffect(() => {
    setTrustAsker(async (folder, run) => (await askFolderTrust(folder, run)) != null)
    return () => setTrustAsker(null)
  }, [])
  return null
}
