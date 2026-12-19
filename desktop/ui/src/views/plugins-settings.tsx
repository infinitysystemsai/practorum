import { useCallback, useEffect, useState } from "react"
import { Download, Plus, Puzzle, RefreshCw, Search, Store, Trash2 } from "lucide-react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { ConfirmDialog } from "@/components/confirm-dialog"
import { locale, t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { Section, Seg } from "@/views/settings-view"
import { toastError, errorText } from "@/lib/errors"

// plugin_catalog (src-tauri/src/plugins.rs), from the claude CLI's own lists
type Market = { name: string; source: string; where: string }
type Installed = { id: string; version: string; scope: string; enabled: boolean | null; project: string }
type Offered = { id: string; name: string; marketplace: string; version: string; description: string; installs: number | null }
type Catalog = { marketplaces: Market[]; installed: Installed[]; available: Offered[] }
type Ask = { action: string; target: string; scope?: string; project?: string; title: string; text: string; confirm: string; destructive?: boolean }
const SHOWN = 50

/** Settings → Plugins: the claude CLI's marketplaces and their plugins: install, uninstall, turn on or off. */
export function PluginsSettings({ repo }: { repo: string }) {
  const [cat, setCat] = useState<Catalog | null>(null), [err, setErr] = useState("")
  const [q, setQ] = useState(""), [view, setView] = useState("installed"), [source, setSource] = useState("")
  const [ask, setAsk] = useState<Ask | null>(null), [scope, setScope] = useState("user"), [busy, setBusy] = useState(false)
  const load = useCallback(() => {
    setErr("")
    invoke<Catalog | null>("plugin_catalog").then((c) => setCat(c || { marketplaces: [], installed: [], available: [] }), (e) => { setErr(errorText(e)); setCat({ marketplaces: [], installed: [], available: [] }) })
  }, [])
  useEffect(load, [load])
  async function run(a: Ask) {
    setBusy(true)
    try {
      const out = await invoke<string>("plugin_action", { action: a.action, target: a.target, scope: a.action === "install" ? scope : a.scope || "user", project: a.project || repo || null })
      toast.success(out || t("Done")); setAsk(null); if (a.action === "marketplace-add") setSource(""); load()
    } catch (e) { toastError(e, t("Could not do that")) }
    setBusy(false)
  }
  const installed = new Map((cat?.installed || []).map((p) => [p.id, p]))
  const needle = q.trim().toLowerCase()
  const match = (s: string) => s.toLowerCase().includes(needle)
  const offered = (cat?.available || []).filter((p) => match(p.id + " " + p.description))
  const mine = (cat?.installed || []).filter((p) => match(p.id))
  const description = (id: string) => cat?.available.find((p) => p.id === id)?.description || ""
  const plugin = (id: string, name: string, extra: React.ReactNode, actions: React.ReactNode, text = description(id)) => (
    <li key={id + name} data-id={id} className="plugin-item flex items-start gap-3 border-b px-4 py-3 last:border-0">
      <Puzzle className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <div className="flex flex-wrap items-center gap-1.5"><span className="text-sm font-medium">{name}</span>
          <span className="font-mono text-meta text-muted-foreground">{id.split("@")[1]}</span>{extra}</div>
        {text && <p className="line-clamp-2 text-xs text-muted-foreground">{text}</p>}
      </div>
      <div className="flex shrink-0 items-center gap-1.5">{actions}</div>
    </li>
  )
  return (
    <div className="flex flex-col gap-10" id="plugins-settings">
      <Section title="Plugin marketplaces" description="Catalogs the claude CLI installs plugins from: a GitHub repo (owner/repo), a git or https URL, or a folder."
        action={<Button id="mk-update" size="sm" variant="ghost" disabled={!cat?.marketplaces.length} onClick={() => run({ action: "marketplace-update", target: "", title: "", text: "", confirm: "" })}><RefreshCw />{t("Update all")}</Button>}>
        {err && <p role="alert" className="text-sm text-destructive">{err}</p>}
        <form className="flex gap-2" onSubmit={(e) => { e.preventDefault(); setAsk({ action: "marketplace-add", target: source.trim(), title: t("Add the marketplace {name}?", { name: source.trim() }), text: t("Its plugins can then be installed. Add only catalogs you trust."), confirm: t("Add") }) }}>
          <Input id="mk-source" value={source} onChange={(e) => setSource(e.target.value)} placeholder="owner/repo" aria-label={t("Marketplace source")} className="h-8 font-mono text-xs" spellCheck={false} />
          <Button id="mk-add" size="sm" type="submit" disabled={!source.trim()}><Plus />{t("Add marketplace")}</Button>
        </form>
        {!cat && <p className="text-sm text-muted-foreground">{t("Reading plugins…")}</p>}
        {!!cat?.marketplaces.length && (
          <ul id="mk-list" className="flex flex-col rounded-lg border" aria-label={t("Marketplaces")}>
            {cat.marketplaces.map((m) => (
              <li key={m.name} data-name={m.name} className="mk-row flex items-center gap-3 border-b px-4 py-2.5 last:border-0">
                <Store className="size-4 shrink-0 text-muted-foreground" />
                <div className="flex min-w-0 flex-1 flex-col"><span className="text-sm font-medium">{m.name}</span>
                  <span className="truncate font-mono text-meta text-muted-foreground" title={m.where}>{m.source} · {m.where}</span></div>
                <Button size="xs" variant="ghost" className="mk-refresh" onClick={() => run({ action: "marketplace-update", target: m.name, title: "", text: "", confirm: "" })}>{t("Update")}</Button>
                <Button size="icon-xs" variant="ghost" className="mk-remove" aria-label={t("Remove the marketplace {name}", { name: m.name })}
                  onClick={() => setAsk({ action: "marketplace-remove", target: m.name, title: t("Remove the marketplace {name}?", { name: m.name }), text: t("Plugins installed from it may stop updating."), confirm: t("Remove"), destructive: true })}><Trash2 /></Button>
              </li>
            ))}
          </ul>
        )}
      </Section>

      <Section title="Plugins">
        <div className="flex flex-wrap items-center gap-3">
          <div className="relative w-64">
            <Search className="absolute top-2 left-2.5 size-4 text-muted-foreground" />
            <Input id="plugin-search" aria-label={t("Search plugins")} value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Search plugins")} className="pl-8" />
          </div>
          <Seg id="plugin-view" label="Show" value={view} options={[["installed", "Installed"], ["available", "Available"]]} onChange={setView} />
        </div>
        {view === "installed" && cat && (mine.length ? (
          <ul id="plugin-installed" className="flex flex-col rounded-lg border" aria-label={t("Installed plugins")}>
            {mine.map((p) => plugin(p.id, p.id.split("@")[0], <><Badge variant="outline">{t(p.scope)}</Badge>{p.version && <span className="font-mono text-meta text-muted-foreground">{p.version}</span>}</>, <>
              <Switch className="plugin-toggle" aria-label={t("Use plugin {name}", { name: p.id })} checked={!!p.enabled}
                onCheckedChange={(v) => setAsk({ action: v ? "enable" : "disable", target: p.id, scope: p.scope, project: p.project, confirm: v ? t("Turn on") : t("Turn off"),
                  title: v ? t("Turn on {name}?", { name: p.id }) : t("Turn off {name}?", { name: p.id }), text: v ? t("Its skills, commands and connectors load in new sessions.") : t("It stays installed; new sessions do not load it.") })} />
              <Button size="icon-xs" variant="ghost" className="plugin-uninstall" aria-label={t("Uninstall {name}", { name: p.id })}
                onClick={() => setAsk({ action: "uninstall", target: p.id, scope: p.scope, project: p.project, title: t("Uninstall {name}?", { name: p.id }), text: t("Its files are removed from this Mac."), confirm: t("Uninstall"), destructive: true })}><Trash2 /></Button>
            </>))}
          </ul>) : <p className="text-sm text-muted-foreground">{needle ? t("No installed plugin matches.") : t("No plugins installed.")}</p>)}
        {view === "available" && cat && (offered.length ? <>
          <ul id="plugin-available" className="flex flex-col rounded-lg border" aria-label={t("Available plugins")}>
            {offered.slice(0, SHOWN).map((p) => {
              const have = installed.get(p.id)
              return plugin(p.id, p.name, p.installs ? <span className="text-meta text-muted-foreground">{t("{n} installs", { n: p.installs.toLocaleString(locale()) })}</span> : null,
                have ? <Badge variant="secondary">{t("Installed")}</Badge>
                  : <Button size="xs" variant="outline" className="plugin-install" onClick={() => { setScope("user"); setAsk({ action: "install", target: p.id, title: t("Install {name}?", { name: p.id }), text: t("A plugin can add skills, commands, hooks and connectors that run on this Mac. Install only what you trust."), confirm: t("Install") }) }}><Download />{t("Install")}</Button>,
                p.description)
            })}
          </ul>
          {offered.length > SHOWN && <p className="text-xs text-muted-foreground">{t("Showing {n} of {total}: search to narrow the list.", { n: SHOWN, total: offered.length })}</p>}
        </> : <p className="text-sm text-muted-foreground">{cat.marketplaces.length ? t("No plugin matches.") : t("Add a marketplace to see its plugins.")}</p>)}
      </Section>

      <ConfirmDialog id="plugin-confirm" open={!!ask} busy={busy} destructive={ask?.destructive} onCancel={() => setAsk(null)} onConfirm={() => ask && run(ask)}
        title={ask?.title || ""} description={ask?.text} confirm={busy ? t("Working…") : ask?.confirm || ""}>
        {ask?.action === "install" && (
          <div className="flex items-center justify-between gap-3 text-sm">
            <span>{t("Install for")}</span>
            <Seg id="plugin-scope" label="Install for" value={scope} onChange={setScope}
              options={repo ? [["user", "Me"], ["project", "This project"], ["local", "Me, in this project"]] : [["user", "Me"]]} />
          </div>
        )}
      </ConfirmDialog>
    </div>
  )
}
