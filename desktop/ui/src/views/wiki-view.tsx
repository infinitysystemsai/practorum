import { useCallback, useEffect, useRef, useState } from "react"
import { BookOpen, FolderOutput, Loader2, RefreshCw, Search } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Markdown } from "@/components/markdown"
import { TrustDialog, trustFolder } from "@/components/trust-dialog"
import { engineName } from "@/lib/engines"
import { base } from "@/lib/format"
import { invoke } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { locale, t } from "@/lib/i18n"
import { errorText } from "@/lib/errors"
import { useConfirm } from "@/components/confirm-dialog"

type Page = { slug: string; title: string; markdown: string }
type Wiki = { pages: Page[]; generated?: string; engine?: string; running: boolean; state: string; error: string }

/** A repo's wiki: pages one read-only agent run wrote outside the repo (practorum/wiki.py), a page list with search, Regenerate and Export. */
export function WikiView({ repo, engine, home }: { repo: string; engine: string; home: string }) {
  const [wiki, setWiki] = useState<Wiki | null>(null), [page, setPage] = useState(""), [q, setQ] = useState("")
  const [askExport, exportDialog] = useConfirm("wiki-export-confirm"), [trust, setTrust] = useState(""), [after, setAfter] = useState<"generate" | "export">("generate")
  const repoNow = useRef(repo); repoNow.current = repo   // a read that comes back after a project switch is dropped
  const load = useCallback(() => invoke<Wiki>("wiki_read", { repo }).then((w) => { if (repoNow.current === repo) setWiki(w) },
    (e) => { if (repoNow.current === repo) toast.error(t("Could not read the wiki: {error}", { error: errorText(e) })) }), [repo])
  useEffect(() => { setWiki(null); setPage(""); if (repo) load() }, [repo, load])
  useEffect(() => { if (!wiki?.running) return; const t = setInterval(load, 2000); return () => clearInterval(t) }, [wiki?.running, load])

  async function generate() {
    try { await invoke("wiki_generate", { repo, engine, model: null, homeOverride: home }); toast(t("Writing the wiki: an agent reads the repo (read only)")); load() }
    catch (e) { const f = trustFolder(e); if (f) { setAfter("generate"); setTrust(f) } else toast.error(t("Could not start: {error}", { error: errorText(e) })) }
  }
  async function exportPages() {
    try { toast.success(t("Exported to {path}", { path: await invoke<string>("wiki_export", { repo }) })) }
    catch (e) { const f = trustFolder(e); if (f) { setAfter("export"); setTrust(f) } else toast.error(t("Could not export: {error}", { error: errorText(e) })) }
  }

  if (!repo) return <div className="flex h-full items-center justify-center p-8 text-sm text-muted-foreground">{t("Choose a project to see its wiki.")}</div>
  const pages = wiki?.pages || []
  const needle = q.trim().toLowerCase()
  const hits = needle ? pages.filter((p) => p.title.toLowerCase().includes(needle) || p.markdown.toLowerCase().includes(needle)) : pages
  const shown = hits.find((p) => p.slug === page) || hits[0]
  const when = wiki?.generated ? new Date(wiki.generated).toLocaleString(locale()) : ""
  return (
    <div id="wiki" className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-b px-6 py-3">
        <BookOpen className="size-4 text-muted-foreground" />
        <h1 className="text-page font-semibold tracking-tight">{t("Wiki · {name}", { name: base(repo) })}</h1>
        <span id="wiki-status" role="status" className={cn("text-xs", wiki?.state === "failed" ? "text-destructive" : "text-muted-foreground")}>
          {wiki?.running ? <span className="flex items-center gap-1.5"><Loader2 className="size-3.5 animate-spin" />{t("Writing… an agent is reading the repo")}</span>
            : wiki?.state === "failed" ? t("The last try failed: {error}", { error: wiki.error })
            : when ? (wiki?.engine ? t("Written {when} by {engine} · kept outside the repo", { when, engine: engineName(String(wiki.engine)) }) : t("Written {when} · kept outside the repo", { when })) : ""}
        </span>
        <div className="ml-auto flex items-center gap-2">
          {pages.length > 0 && <Button id="wiki-export" size="sm" variant="outline" onClick={() => askExport({ title: t("Write into docs/wiki/?"),   // it writes into the repo
            description: t("The pages are written into docs/wiki/ of this repo, over the files of the same name there."), confirm: t("Export"), run: () => exportPages() })}>
            <FolderOutput />{t("Export")}</Button>}
          {exportDialog}
          <Button id="wiki-generate" size="sm" disabled={!wiki || wiki.running} onClick={generate}><RefreshCw />{pages.length ? t("Regenerate") : t("Generate")}</Button>
        </div>
      </div>
      {wiki && !pages.length ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center text-sm text-muted-foreground">
          <p className="font-medium text-foreground">{t("No wiki yet")}</p>
          <p className="max-w-md">{t("Generate runs one read-only agent over the repo ({engine}) and writes Markdown pages into ~/.practorum/wiki, never into the repo unless you export them.", { engine: engineName(engine) })}</p>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1">
          <nav aria-label={t("Wiki pages")} className="flex w-60 shrink-0 flex-col gap-2 border-r p-3">
            <div className="relative">
              <Search className="pointer-events-none absolute top-2 left-2 size-4 text-muted-foreground" />
              <Input id="wiki-search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Search the wiki")} aria-label={t("Search the wiki")} className="h-8 pl-8" />
            </div>
            <ul id="wiki-pages" className="flex flex-col gap-0.5 overflow-y-auto">
              {hits.map((p) => (
                <li key={p.slug}><button className={cn("wiki-page w-full truncate rounded-md px-2 py-1 text-left text-sm hover:bg-muted", shown?.slug === p.slug && "bg-muted font-medium")}
                  data-slug={p.slug} aria-current={shown?.slug === p.slug ? "page" : undefined} onClick={() => setPage(p.slug)}>{p.title}</button></li>
              ))}
              {needle && !hits.length && <li className="px-2 text-xs text-muted-foreground">{t("No page mentions “{q}”", { q: q.trim() })}</li>}
            </ul>
          </nav>
          <article id="wiki-body" className="min-w-0 flex-1 overflow-y-auto px-8 py-6 text-sm"><div className="wiki-read mx-auto max-w-read">{shown && <Markdown text={shown.markdown} />}</div></article>
        </div>
      )}
      <TrustDialog folder={trust} run onClose={() => setTrust("")} onDone={(t) => { if (t) { if (after === "export") exportPages(); else generate() } }} />
    </div>
  )
}
