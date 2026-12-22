// What a failed command says to the user. The core's and the OS's errors are English (and often terse); a few common
// cases get a translated sentence with the next step, and the raw text stays beside it for a bug report.
import { toast } from "sonner"
import { t } from "@/lib/i18n"
import { MAC } from "@/lib/platform"

const SIGNED_OUT = /gh auth login|glab auth login|not logged in|bad credentials|HTTP 401|authentication (failed|required)/i
/** Whether a gh / glab error means the user is signed out. */
export const signedOut = (e: unknown) => SIGNED_OUT.test(rawError(e))

const KNOWN: [RegExp, () => string][] = [
  [/permission denied|operation not permitted|EACCES|EPERM/i, () => MAC ? t("Permission denied: check the folder's permissions, or Full Disk Access in System Settings › Privacy & Security.") : t("Permission denied: check the permissions of the file or folder.")],
  [/no such file or directory|ENOENT/i, () => t("A file or folder it needs is not there any more.")],
  [SIGNED_OUT, () => t("Not signed in: run gh auth login (or glab auth login) in a terminal, then try again.")],
  [/could not resolve host|network is unreachable|connection refused|ETIMEDOUT|ENOTFOUND|timed out/i, () => t("The network did not answer: check the connection and try again.")],
  [/no space left on device|ENOSPC/i, () => t("The disk is full: free some space and try again.")],
  // permissions.rs known / lib.rs engine_home_of: the core works only in folders and with an engine it already knows
  [/Practorum does not work in a folder it does not know/, () => t("This folder is not one of your projects or chats, so Practorum does not work in it. Add it as a project or start a chat there first.")],
  [/this engine location is not the one set in Settings/, () => t("This engine location is not the one in Settings, so Practorum does not run it.")],
  // permissions.rs new_folder: a new project or chat folder comes only from the core's own folder picker
  [/Practorum takes a new folder only from its own folder picker/, () => t("Choose this folder in the folder picker first: a new project or chat folder comes only from there.")],
  [/Practorum does not work in the whole disk/, () => t("The whole disk (/) cannot be a project or a chat folder: choose a folder in it.")],
  // the user's No in one of the core's own questions (hooks.rs, tracks.rs set_engine_home)
  [/the user did not agree/, () => t("Nothing changed: you did not agree.")],
]

/** The error as text, without a leading "Error: ". */
export const rawError = (e: unknown) => String(e instanceof Error ? e.message : e).replace(/^Error:\s*/, "")

/** A translated sentence for a common case, or "". */
export const knownError = (e: unknown) => { const raw = rawError(e); const k = KNOWN.find(([re]) => re.test(raw)); return k ? k[1]() : "" }

/** For a "Could not …: {error}" line: the common case's sentence with the raw text after it, else the raw text. */
export const errorText = (e: unknown) => { const k = knownError(e), raw = rawError(e); return k ? `${k} (${raw})` : raw }

/** A failed action as a toast: `lead` is the translated "Could not …"; a common case adds its sentence, and the raw
 *  error shows below as the detail. */
export function toastError(e: unknown, lead: string) {
  const k = knownError(e)
  toast.error(k ? `${lead}: ${k}` : lead, { description: rawError(e) })
}
