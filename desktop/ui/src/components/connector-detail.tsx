import { Pencil } from "lucide-react"
import { ConnectorAuth } from "@/components/connector-auth"
import { Button } from "@/components/ui/button"
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Switch } from "@/components/ui/switch"
import { t, tn } from "@/lib/i18n"
import { invoke, type ConnectorTest, type McpServer } from "@/lib/tauri"
import { serverLine } from "@/lib/connectors"
import { toastError } from "@/lib/errors"

/** The tools a connector offers (its last test, else what its file keeps), with the user's switches. */
export function toolsOf(s: McpServer, test?: ConnectorTest | "running"): string[] {
  const fromTest = typeof test === "object" && test.ok ? test.tools : []
  return [...new Set([...fromTest, ...(s.approved_tools || []), ...(s.disabled_tools || []), ...(s.pending_tools || [])])].sort()
}

/** "N new tools arrived turned off": on a connector row while some wait for the user's decision. */
export function ReviewBanner({ server, onReview }: { server: McpServer; onReview: () => void }) {
  const n = (server.pending_tools || []).length
  if (!n) return null
  return (
    <div className="conn-review flex items-center justify-between gap-2 rounded-md border border-brand/40 bg-brand/10 px-2.5 py-1.5 text-xs" role="status">
      <span>{tn(n, "{n} new tool arrived turned off", "{n} new tools arrived turned off")}</span>
      <Button size="xs" variant="outline" onClick={onReview}>{t("Review")}</Button>
    </div>
  )
}

const TRANSPORT = { http: "Remote (streamable HTTP)", sse: "Remote (SSE)" } as const

/** One connector in a sheet: how it starts, its sign-in, its last test, and its tools, each with a switch
 * (set_connector_tool in src-tauri/src/connectors.rs). */
export function ConnectorDetail({ name, server, test, onOpenChange, onChange, onTest, onEdit }: {
  name: string | null; server?: McpServer; test?: ConnectorTest | "running"; onOpenChange: (o: boolean) => void; onChange: () => void
  onTest: () => void; onEdit: () => void
}) {
  const tools = server ? toolsOf(server, test) : [], off = new Set(server?.disabled_tools || []), fresh = new Set(server?.pending_tools || [])
  async function flip(tool: string, enabled: boolean) {
    try { await invoke("set_connector_tool", { name, tool, enabled }); onChange() } catch (e) { toastError(e, t("Could not save it")) }
  }
  return (
    <Sheet open={!!name && !!server} onOpenChange={onOpenChange}>
      <SheetContent id="conn-detail" className="w-[460px] sm:max-w-[460px]">
        <SheetHeader className="border-b">
          <SheetTitle>{name}</SheetTitle>
          <SheetDescription>{t("A tool turned off here never reaches Claude Code or Codex in runs and chats. A tool the connector adds later arrives turned off once a Test sees it, until you decide. Before that test, Codex keeps to the tools you reviewed, but Claude Code can already use the new one.")}</SheetDescription>
        </SheetHeader>
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 pb-4">
          {server && <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 text-xs">
            <dt className="text-muted-foreground">{t("Transport")}</dt><dd>{server.type ? t(TRANSPORT[server.type]) : t("Command on this Mac")}</dd>
            <dt className="text-muted-foreground">{server.type ? "URL" : t("Command")}</dt>
            <dd className="min-w-0"><code className="block truncate font-mono" title={serverLine(server)}>{serverLine(server)}</code></dd>
            <dt className="text-muted-foreground">{t("Last test")}</dt>
            <dd className="conn-detail-test-result min-w-0 truncate">{test === "running" ? t("Testing…") : !test ? t("Not tested since the app started")
              : test.ok ? tn(test.tools.length, "{n} tool", "{n} tools") : <span className="text-destructive" title={test.stderr_tail || test.error}>{test.error}</span>}</dd>
          </dl>}
          {server?.type && name && <ConnectorAuth name={name} server={server} onChange={onChange} />}
          <div className="flex gap-2">
            <Button id="conn-detail-test" size="xs" variant="outline" disabled={test === "running"} onClick={onTest}>{t("Test")}</Button>
            <Button id="conn-detail-edit" size="xs" variant="ghost" onClick={onEdit}><Pencil />{t("Edit")}</Button>
          </div>
          <h3 className="text-title font-medium">{t("Tools")}</h3>
          {tools.length === 0 && <p className="text-xs text-muted-foreground">{t("Test the connector to list its tools.")}</p>}
          {tools.length > 0 && (
            <ul className="flex flex-col rounded-lg border" aria-label={t("Tools of {name}", { name: name || "" })}>
              {tools.map((tool) => (
                <li key={tool} data-tool={tool} className="tool-row flex items-center justify-between gap-3 border-b px-3 py-2 last:border-0">
                  <span className="flex min-w-0 items-center gap-2">
                    <code className="min-w-0 truncate font-mono text-xs" title={tool}>{tool}</code>
                    {fresh.has(tool) && <span className="tool-new rounded-sm bg-brand/15 px-1.5 text-meta font-medium text-foreground">{t("New")}</span>}
                  </span>
                  <Switch aria-label={t("Let the agents use {tool}", { tool })} checked={!off.has(tool)} onCheckedChange={(v) => flip(tool, v)} />
                </li>
              ))}
            </ul>
          )}
        </div>
      </SheetContent>
    </Sheet>
  )
}
