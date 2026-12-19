import { useState } from "react"
import { SegPill } from "@/components/ui/seg-pill"
import { ArrowDown, ArrowUp, Search } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Logo } from "@/components/logos"
import { CATEGORIES, PRESETS, presetServer, registryName, registryServer, serverLine, type RegistryPage } from "@/lib/connectors"
import { invoke, type McpServer } from "@/lib/tauri"
import { t } from "@/lib/i18n"
import { cn } from "@/lib/utils"
import { errorText } from "@/lib/errors"

type Col = "name" | "category" | "transport" | "status" | "tools"
const COLS: [Col, string][] = [["name", "Name"], ["category", "Category"], ["transport", "Transport"], ["status", "Status"], ["tools", "Tools"]]

/** Browse known connectors and search the MCP Registry. A pick only fills the add form; nothing runs here. */
export function ConnectorDirectory({ open, onOpenChange, saved, onPick }: {
  open: boolean; onOpenChange: (o: boolean) => void; saved: Record<string, McpServer>; onPick: (name: string, s: McpServer) => void
}) {
  const [q, setQ] = useState(""), [cat, setCat] = useState("All"), [view, setView] = useState<"cards" | "table">("cards")
  const [sort, setSort] = useState<{ key: Col; up: boolean }>({ key: "name", up: true })
  const [reg, setReg] = useState<RegistryPage | null>(null), [busy, setBusy] = useState(false)
  const needle = q.trim().toLowerCase()
  const lines = new Set(Object.values(saved).map(serverLine))
  const shown = PRESETS.filter((p) => (cat === "All" || p.category === cat) && [p.name, p.blurb, p.category, t(p.blurb), t(p.category)].join(" ").toLowerCase().includes(needle))
  const isAdded = (p: (typeof PRESETS)[number]) => Object.hasOwn(saved, p.id) || lines.has(serverLine(presetServer(p)))
  // a saved connector's tool count is what its last test approved; a preset not added has none yet
  const cell = (p: (typeof PRESETS)[number], k: Col): string | number => k === "name" ? p.name : k === "category" ? t(p.category)
    : k === "transport" ? (p.url ? t("Remote") : t("Local")) : k === "status" ? (isAdded(p) ? t("Added") : "")
    : (saved[p.id]?.approved_tools?.length ?? -1)
  const rows = [...shown].sort((a, b) => { const x = cell(a, sort.key), y = cell(b, sort.key); const c = typeof x === "number" ? x - (y as number) : String(x).localeCompare(String(y)); return sort.up ? c : -c })

  async function search(more: boolean) {
    setBusy(true)
    try {
      const page = await invoke<RegistryPage>("search_mcp_registry", { query: q.trim(), cursor: more ? reg?.next_cursor ?? null : null })
      setReg({ servers: more && reg ? [...reg.servers, ...page.servers] : page.servers, next_cursor: page.next_cursor })
    } catch (e) { toast.error(t("Could not search the MCP Registry: {error}", { error: errorText(e) })) }
    finally { setBusy(false) }
  }

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent className="w-[640px] sm:max-w-[640px]">
        <SheetHeader className="border-b">
          <SheetTitle>{t("Find a connector")}</SheetTitle>
          <SheetDescription>{t("Pick a service to fill the form. You check it and add your keys before anything is saved.")}</SheetDescription>
        </SheetHeader>
        <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-4 pb-4">
          {/* the search, categories and view stay at the top while the list scrolls under them */}
          <div id="dir-filters" className="sticky top-0 z-10 -mx-4 flex flex-col gap-3 border-b bg-popover px-4 pt-1 pb-3">
          <div className="relative">
            <Search className="absolute top-2 left-2.5 size-4 text-muted-foreground" />
            <Input id="dir-search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Search connectors")} className="pl-8" />
          </div>
          <div className="flex flex-wrap gap-1.5" role="group" aria-label={t("Category")}>
            {["All", ...CATEGORIES].map((c) => (
              <button key={c} aria-pressed={cat === c} onClick={() => setCat(c)}
                className={cn("dir-chip rounded-full border px-2.5 py-0.5 text-xs text-muted-foreground hover:text-foreground", cat === c && "border-brand bg-brand/10 text-foreground")}>{t(c)}</button>
            ))}
          </div>
          <div id="dir-view" className="flex self-end relative isolate rounded-md border p-0.5" role="group" aria-label={t("View")}>
            <SegPill />
            {(["cards", "table"] as const).map((v) => (
              <button key={v} data-value={v} aria-pressed={view === v} onClick={() => setView(v)}
                className={cn("rounded-sm px-2.5 py-0.5 text-xs text-muted-foreground hover:text-foreground", view === v && "text-foreground")}>{v === "cards" ? t("Cards") : t("Table")}</button>
            ))}
          </div>
          </div>
          {view === "table" && (
            <table id="dir-table" className="w-full text-xs">
              <thead><tr className="border-b text-left text-muted-foreground">
                {COLS.map(([k, label]) => (
                  <th key={k} data-key={k} aria-sort={sort.key === k ? (sort.up ? "ascending" : "descending") : "none"} className="py-1.5 pr-2 font-medium">
                    <button className="flex items-center gap-1 hover:text-foreground" onClick={() => setSort({ key: k, up: sort.key === k ? !sort.up : true })}>
                      {t(label)}{sort.key === k && (sort.up ? <ArrowUp className="size-3" /> : <ArrowDown className="size-3" />)}
                    </button>
                  </th>
                ))}
              </tr></thead>
              <tbody>
                {rows.map((p) => (
                  <tr key={p.id} data-id={p.id} className="dir-row cursor-pointer border-b last:border-0 hover:bg-muted/40" onClick={() => onPick(p.id, presetServer(p))}>
                    <td className="py-1.5 pr-2"><button className="font-medium hover:underline" onClick={(e) => { e.stopPropagation(); onPick(p.id, presetServer(p)) }}>{p.name}</button></td>
                    <td className="py-1.5 pr-2">{cell(p, "category")}</td><td className="py-1.5 pr-2">{cell(p, "transport")}</td>
                    <td className="py-1.5 pr-2">{cell(p, "status")}</td><td className="py-1.5 pr-2 tabular-nums">{(cell(p, "tools") as number) < 0 ? "–" : cell(p, "tools")}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {view === "table" && shown.length === 0 && <p className="py-6 text-center text-sm text-muted-foreground">{t("No known connector matches.")}</p>}
          {view === "cards" && <div id="dir-grid" className="grid grid-cols-2 gap-2">
            {shown.map((p) => {
              const added = Object.hasOwn(saved, p.id) || lines.has(serverLine(presetServer(p)))
              return (
                <button key={p.id} data-id={p.id} onClick={() => onPick(p.id, presetServer(p))}
                  className="dir-card flex items-center gap-3 rounded-lg border p-3 text-left hover:border-foreground/20 hover:bg-muted/40">
                  <Logo id={p.logo} />
                  <div className="flex min-w-0 flex-1 flex-col">
                    <span className="truncate text-sm font-medium">{p.name}</span>
                    <span className="truncate text-xs text-muted-foreground">{t(p.blurb)}</span>
                  </div>
                  {added ? <Badge variant="secondary" className="dir-added">{t("Added")}</Badge> : <Badge variant="outline">{p.url ? t("Remote") : t("Local")}</Badge>}
                </button>
              )
            })}
            {shown.length === 0 && <p className="col-span-full py-6 text-center text-sm text-muted-foreground">{t("No known connector matches.")}</p>}
          </div>}
          <div id="dir-registry" className="flex flex-col gap-2 border-t pt-4">
            <div className="flex items-center justify-between gap-3">
              <div className="flex flex-col">
                <span className="text-sm font-medium">{t("MCP Registry")}</span>
                <span className="text-xs text-muted-foreground">{t("Community servers, not checked by Practorum. Review the command or URL before you add one.")}</span>
              </div>
              <Button id="dir-registry-go" variant="outline" size="sm" className="shrink-0" disabled={busy || needle.length < 3} onClick={() => search(false)}>
                <Search />{busy ? t("Searching…") : t("Search the MCP Registry")}
              </Button>
            </div>
            {needle.length < 3 && <p className="text-xs text-muted-foreground">{t("Type at least 3 characters to search.")}</p>}
            {reg?.servers.length === 0 && <p className="py-4 text-center text-sm text-muted-foreground">{t("Nothing found in the registry.")}</p>}
            {reg && reg.servers.length > 0 && (
              <div className="rounded-lg border">
                {reg.servers.map((r) => (
                  <div key={r.name + r.version} data-name={r.name} className="reg-row flex flex-col gap-1.5 border-b px-3 py-2.5 last:border-0">
                    <div className="flex items-baseline justify-between gap-3">
                      <span className="truncate text-sm font-medium">{r.title || r.name}</span>
                      <span className="shrink-0 font-mono text-meta text-muted-foreground">{r.version}</span>
                    </div>
                    <span className="truncate font-mono text-meta text-muted-foreground">{r.name}</span>
                    {r.description && <p className="text-xs text-muted-foreground">{r.description}</p>}
                    <div className="flex flex-wrap gap-1.5">
                      {r.remotes.map((x) => (
                        <Button key={x.url} variant="outline" size="xs" className="reg-pick" data-kind="remote" title={x.url}
                          onClick={() => onPick(registryName(r), registryServer(x))}>{t("Remote · {host}", { host: x.url.slice(8).split("/")[0] })}</Button>
                      ))}
                      {r.packages.map((p) => (
                        <Button key={p.registry + p.identifier} variant="outline" size="xs" className="reg-pick" data-kind={p.registry} title={serverLine(registryServer(p))}
                          onClick={() => onPick(registryName(r), registryServer(p))}>{p.registry === "npm" ? "npm" : "PyPI"} · {p.identifier}</Button>
                      ))}
                    </div>
                  </div>
                ))}
              </div>
            )}
            {reg?.next_cursor && reg.servers.length > 0 && (
              <Button id="dir-registry-more" variant="ghost" size="sm" className="self-center" disabled={busy} onClick={() => search(true)}>{t("More results")}</Button>
            )}
          </div>
        </div>
      </SheetContent>
    </Sheet>
  )
}
