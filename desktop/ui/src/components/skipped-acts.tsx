import { useEffect, useState } from "react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogTitle, DialogTrigger } from "@/components/ui/dialog"
import { invoke, type SkippedAct } from "@/lib/tauri"
import { t, tn } from "@/lib/i18n"

/** So many at first: an automation can skip the same act at each start. */
const FIRST = 5

function Picture({ act }: { act: SkippedAct }) {
  const [src, setSrc] = useState<string | null>(null)
  useEffect(() => {
    let on = true
    invoke<string | null>("desk_skipped_picture", { job: act.job, n: act.n }).then((b) => { if (on && b) setSrc(`data:image/jpeg;base64,${b}`) }).catch(() => {})
    return () => { on = false }
  }, [act.job, act.n])
  const alt = t("The window of {app} at that time", { app: act.app })
  return src && (
    <Dialog>
      <DialogTrigger className="skipped-picture shrink-0 rounded-md border focus-visible:ring-2 focus-visible:ring-ring" aria-label={t("Show the picture of {app}", { app: act.app })}>
        <img src={src} alt={alt} className="h-16 w-24 rounded-md object-cover object-top" />
      </DialogTrigger>
      <DialogContent className="sm:max-w-4xl">
        <DialogTitle>{act.what}</DialogTitle>
        <img src={src} alt={alt} className="max-h-[75vh] w-full rounded-md object-contain" />
      </DialogContent>
    </Dialog>
  )
}

/** What an agent did not do in the user's apps, since nobody was there to allow it. */
export function SkippedActs({ acts }: { acts: SkippedAct[] }) {
  const [all, setAll] = useState(false)
  const rest = all ? 0 : Math.max(acts.length - FIRST, 0)
  return (
    <>
      <ul className="skipped-acts mt-2 flex flex-col gap-2">
        {acts.slice(0, acts.length - rest).map((a) => (
          <li key={`${a.job}-${a.n}`} className="flex items-start gap-3">
            {!a.no_picture && <Picture act={a} />}
            <div className="min-w-0 text-sm break-words">
              <p>{t("Skipped: {what}", { what: a.what })}{a.times > 1 && <span className="text-muted-foreground"> · {tn(a.times, "{n} time", "{n} times")}</span>}</p>
              <p className="text-xs text-muted-foreground">{t("Why: {why}", { why: a.why })}</p>
              {a.says && <p className="text-xs text-muted-foreground">{a.says}</p>}
              {a.no_picture && <p className="text-xs text-muted-foreground">{t("No picture: {why}.", { why: a.no_picture })}</p>}
            </div>
          </li>
        ))}
      </ul>
      {rest > 0 && <Button size="xs" variant="outline" className="skipped-more mt-2" onClick={() => setAll(true)}>{tn(rest, "Show {n} more", "Show {n} more")}</Button>}
    </>
  )
}
