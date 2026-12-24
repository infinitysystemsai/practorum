import { useEffect, useState } from "react"
import { FileCheck2 } from "lucide-react"
import { toast } from "sonner"
import { DropdownMenuItem } from "@/components/ui/dropdown-menu"
import { toastError } from "@/lib/errors"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"

/** A run's menu: a copy of its signed merge record, for whoever checks it with `prac verify`. Only for an account that has them. */
export function SaveMergeRecord({ space }: { space: string }) {
  const [has, setHas] = useState(false)
  useEffect(() => { invoke<{ entitlements?: string[] } | null>("account_status").then((a) => setHas(!!a?.entitlements?.includes("evidence_record")), () => {}) }, [])
  if (!has) return null
  return (
    <DropdownMenuItem id="run-merge-record" onClick={() => invoke<string | null>("save_file_as", { root: space, path: "merges.jsonl" })
      .then((dest) => { if (dest) toast.success(t("Saved a copy at {path}", { path: dest })) }, (e) => toastError(e, t("There is no merge record of this run to save")))}>
      <FileCheck2 />{t("Save merge record…")}
    </DropdownMenuItem>
  )
}
