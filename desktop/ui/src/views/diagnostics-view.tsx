import { useCallback, useEffect, useState } from "react"
import { CircleAlert, CircleCheck, CircleX, ClipboardCopy, FileArchive, Network as NetworkIcon, RefreshCw, TriangleAlert } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Switch } from "@/components/ui/switch"
import { locale, t } from "@/lib/i18n"
import { useManaged } from "@/lib/managed"
import { invoke, onEvent, type Runtime } from "@/lib/tauri"
import { OwnAuditLines } from "@/views/audit-export"
import { Row, Section } from "@/views/settings-view"
import { takeNetworkCheck } from "@/components/help-menu"
import { slowest } from "@/lib/slow-ui"
import { didAct } from "@/lib/academy"
import { toastError } from "@/lib/errors"

// diagnostics (src-tauri/src/diagnostics.rs): already redacted, the home folder shown as ~
type Report = { versions: Record<string, string | null>; paths: Record<string, string>; runtime: Runtime
                logs: { name: string; path: string }[]; errors: { source: string; line: string }[]; managed?: string[] }
const VERSIONS: [string, string][] = [["app", "practorum"], ["system", "System"], ["python", "Python"], ["claude", "claude"], ["codex", "codex"], ["grok", "grok"], ["gh", "gh"], ["git", "git"]]
const PATHS: [string, string][] = [["state", "App data"], ["chats", "Chats"], ["engine", "Engine"]]

/** The report as plain text, for a bug report or a message. */
export function reportText(r: Report) {
  return ["Practorum diagnostics", "", ...VERSIONS.map(([k, n]) => `${n}: ${r.versions[k] || "not found"}`), "",
    ...PATHS.map(([k, n]) => `${n}: ${r.paths[k]}`), "", `Runtime: ${r.runtime.ok ? "ok" : r.runtime.message}`, "",
    ...(r.managed?.length ? [`Set by the organization: ${r.managed.join(", ")}`, ""] : []),
    "Recent errors:", ...(r.errors.length ? r.errors.map((e) => `[${e.source}] ${e.line}`) : ["none"])].join("\n")
}

type Net = { group: string; host: string; status: "ok" | "warn" | "fail"; detail: string }
const NET_ICON = { ok: CircleCheck, warn: TriangleAlert, fail: CircleX }
const NET_TONE = { ok: "text-brand", warn: "text-warning", fail: "text-destructive" }

/** Whether each service the agents use answers from this Mac (diagnostics.rs network_check), grouped. */
function NetworkCheck() {
  const [r, setR] = useState<Net[] | null>(null), [busy, setBusy] = useState(false)
  const run = useCallback(async () => {
    setBusy(true)
    try { setR(await invoke<Net[]>("network_check")) } catch (e) { toastError(e, t("Could not read it")) }
    setBusy(false)
  }, [])
  useEffect(() => {   // Help → Check network
    const go = () => { if (takeNetworkCheck()) run() }
    go(); addEventListener("practorum:network-check", go); return () => removeEventListener("practorum:network-check", go)
  }, [run])
  const groups = r ? [...new Set(r.map((n) => n.group))] : []
  async function copy() {
    const text = (r || []).map((n) => `${n.status.toUpperCase()}  ${n.group} · ${n.host}: ${n.detail}`).join("\n")
    try { await navigator.clipboard.writeText(text); toast.success(t("Copied")) } catch { toast.error(t("Could not copy")) }
  }
  return (
    <Section title="Network" description="Reaches the model services, GitHub and the connector registry the way the agents do, through your proxy if you have one."
      action={<div className="flex gap-2">
        {r && <Button id="net-copy" size="sm" variant="outline" onClick={copy}><ClipboardCopy />{t("Copy as text")}</Button>}
        <Button id="diag-network" size="sm" disabled={busy} onClick={run}><NetworkIcon />{busy ? t("Checking…") : t("Check network")}</Button>
      </div>}>
      {r && <div id="net-results" className="flex flex-col gap-3">
        {groups.map((g) => (
          <div key={g} data-group={g} className="rounded-lg border bg-card">
            <p className="border-b px-3 py-1.5 text-xs font-medium text-muted-foreground">{t(g)}</p>
            <ul>{r.filter((n) => n.group === g).map((n) => { const Icon = NET_ICON[n.status]; return (
              <li key={n.host} data-status={n.status} className="net-row flex items-start gap-2 border-b px-3 py-2 last:border-0">
                <Icon className={`mt-0.5 size-3.5 shrink-0 ${NET_TONE[n.status]}`} aria-label={n.status === "ok" ? t("OK") : n.status === "warn" ? t("Warning") : t("Failed")} />
                <span className="font-mono text-xs">{n.host}</span>
                <span className={`ml-auto text-right text-xs break-words ${n.status === "ok" ? "text-muted-foreground" : NET_TONE[n.status]}`}>{n.detail}</span>
              </li>) })}</ul>
          </div>
        ))}
      </div>}
    </Section>
  )
}

/** What the user's company set on this computer (managed.rs), with what an administrator must correct. The core leaves the
 *  secret of the audit header out. */
function ManagedSettings() {
  const { values, problems, unknown, damaged } = useManaged(), keys = Object.keys(values).sort()
  if (!keys.length && !unknown.length) return null
  const said = (v: unknown) => Array.isArray(v) ? v.join(", ") || t("none") : typeof v === "boolean" ? (v ? t("yes") : t("no")) : String(v ?? "")
  return (
    <Section title="Set by your organization" description="Your organization put these settings on this computer. Only an administrator can change them.">
      <div id="diag-managed" className="rounded-lg border bg-card">
        {damaged ? <p id="diag-managed-damaged" className="px-4 py-3.5 text-sm text-destructive">{damaged}</p> : keys.map((k) => (
          <Row key={k} label={k} hint={problems[k] ? <span className="text-destructive">{t("{key} is wrong, and an administrator must correct it: {why}", { key: k, why: problems[k] })}</span> : undefined}>
            <code data-managed={k} className="font-mono text-xs break-all text-muted-foreground">{said(values[k])}</code></Row>
        ))}
        {unknown.length > 0 && <p id="diag-managed-unknown" className="px-4 py-3.5 text-xs text-muted-foreground">{t("Not known to this version, and not used: {names}", { names: unknown.join(", ") })}</p>}
      </div>
    </Section>
  )
}

/** The licenses of everything the app ships (desktop/scripts/notices.mjs writes them into an app bundle). */
function Licenses() {
  const [text, setText] = useState<string | null>(null)
  async function open() {
    // a build without the file answers with the app's own page
    const got = await fetch("/THIRD-PARTY-NOTICES.txt").then((r) => r.ok ? r.text() : "", () => "")
    setText(got && !/^\s*<!doctype/i.test(got) ? got : t("This build does not include them. They come with the released app."))
  }
  return <>
    <Row label="Licenses" hint="Practorum and the open-source software it includes.">
      <Button id="diag-licenses" size="xs" variant="outline" onClick={open}>{t("View licenses")}</Button>
    </Row>
    <Dialog open={text != null} onOpenChange={(o) => { if (!o) setText(null) }}>
      <DialogContent id="licenses-dialog" className="sm:max-w-3xl">
        <DialogHeader><DialogTitle>{t("Licenses")}</DialogTitle><DialogDescription>{t("Practorum and the open-source software it includes.")}</DialogDescription></DialogHeader>
        <pre tabIndex={0} className="max-h-[60vh] overflow-auto overscroll-contain rounded-lg border bg-card p-3 font-mono text-meta whitespace-pre-wrap">{text}</pre>
      </DialogContent>
    </Dialog>
  </>
}

/** Settings → Diagnostics: versions, folders, the runtime check and recent errors; copy or save a report. */
export function DiagnosticsSettings({ home }: { home: string }) {
  const [r, setR] = useState<Report | null>(null), [saving, setSaving] = useState(false)
  const load = useCallback(() => { setR(null); invoke<Report | null>("diagnostics", { homeOverride: home || null }).then((x) => setR(x), (e) => toastError(e, t("Could not read it"))) }, [home])
  useEffect(load, [load])
  async function copy() {
    if (!r) return
    try { await navigator.clipboard.writeText(reportText(r)); toast.success(t("Report copied")) } catch { toast.error(t("Could not copy")) }
  }
  const [updating, setUpdating] = useState(""), [withLogs, setWithLogs] = useState(false), [lines, setLines] = useState<string[]>([])
  useEffect(() => onEvent<{ cli: string; line: string }>("cli-update-line", (p) => setLines((l) => [...l, p.line].slice(-200))), [])
  async function update(cli: string) {   // the CLI's own updater or its installer (diagnostics.rs update_cli)
    setUpdating(cli); setLines([])
    try { const out = await invoke<string>("update_cli", { cli }); toast.success(t("{cli} updated", { cli }), { description: <pre className="max-h-40 overflow-auto text-meta whitespace-pre-wrap">{out}</pre> }); load(); didAct("cli-updated") }
    catch (e) { toast.error(t("Could not update {cli}", { cli }), { description: <pre className="max-h-40 overflow-auto text-meta whitespace-pre-wrap">{String(e)}</pre> }) }
    setUpdating("")
  }
  async function save() {
    setSaving(true)
    try { const p = await invoke<string>("save_bug_report", { homeOverride: home || null, withLogs }); toast.success(t("Saved {path}", { path: p })) }
    catch (e) { toastError(e, t("Could not save the bug report")) }
    setSaving(false)
  }
  return (
    <div className="flex flex-col gap-10" id="diagnostics">
      <Section title="Diagnostics"
        action={<div className="flex gap-2">
          <Button id="diag-refresh" size="sm" variant="ghost" onClick={load}><RefreshCw />{t("Refresh")}</Button>
          <Button id="diag-copy" size="sm" variant="outline" disabled={!r} onClick={copy}><ClipboardCopy />{t("Copy report")}</Button>
          <Button id="diag-save" size="sm" disabled={saving} onClick={save}><FileArchive />{saving ? t("Saving…") : t("Save bug report")}</Button>
        </div>}>
        <div className="flex flex-col gap-2 rounded-lg border bg-card p-3">
          <p id="diag-what" className="text-xs text-muted-foreground">{t("A bug report has the versions, folders and recent error lines shown here, and a README that lists what is in it. Chat messages, project files, settings values and keys never go in.")}</p>
          <label className="flex items-center justify-between gap-3 text-sm">
            <span>{t("Also include the end of the engine logs")}<span className="block text-xs text-muted-foreground">{t("They help find a bug, and may hold parts of chats.")}</span></span>
            <Switch id="diag-with-logs" checked={withLogs} onCheckedChange={setWithLogs} />
          </label>
        </div>
        {!r && <p className="text-sm text-muted-foreground">{t("Checking…")}</p>}
        {r && <>
          <div id="diag-versions" className="rounded-lg border bg-card">
            {VERSIONS.map(([k, n]) => (
              <Row key={k} label={n}><span className="flex items-center gap-2">
                <span data-version={k} className={r.versions[k] ? "font-mono text-xs text-muted-foreground" : "text-sm text-destructive"}>{r.versions[k] || t("Not found")}</span>
                {["claude", "codex", "grok"].includes(k) && r.versions[k] && <Button id={"diag-update-" + k} size="xs" variant="outline" disabled={!!updating} onClick={() => update(k)}>
                  {updating === k ? t("Updating…") : t("Update")}</Button>}
              </span></Row>
            ))}
            {updating && <pre id="diag-update-log" aria-live="polite" className="max-h-40 overflow-auto border-t px-3 py-2 font-mono text-meta whitespace-pre-wrap text-muted-foreground">{lines.join("\n") || t("Updating…")}</pre>}
          </div>
          <div id="diag-paths" className="rounded-lg border bg-card">
            {PATHS.map(([k, n]) => <Row key={k} label={n}><code className="truncate font-mono text-xs text-muted-foreground">{r.paths[k]}</code></Row>)}
            <Row label="Runtime check" hint={r.runtime.ok ? undefined : <>{r.runtime.message}</>}>
              <span id="diag-runtime" className={r.runtime.ok ? "text-sm text-muted-foreground" : "text-sm text-destructive"}>{r.runtime.ok ? t("OK") : t("Needs attention")}</span>
            </Row>
            <Licenses />
          </div>
        </>}
      </Section>
      <ManagedSettings />
      <OwnAuditLines />
      <NetworkCheck />
      <Section title="Slow UI" description="The longest moments this window was busy since it opened, and the view it was on. Kept on this Mac only.">
        {(() => { const l = slowest(); return l.length ? (
          <ul id="slow-ui" className="flex flex-col rounded-lg border bg-card">
            {l.map((x, i) => (
              <li key={i} data-view={x.view} data-ms={x.ms} className="slow-row flex items-center gap-3 border-b px-3 py-1.5 text-xs last:border-0">
                <span className="w-16 tabular-nums">{x.ms} ms</span>
                <span className="min-w-0 flex-1 truncate">{x.view}</span>
                <span className="text-muted-foreground">{x.kind === "task" ? t("long task") : t("long frame")} · {new Date(x.at).toLocaleTimeString(locale())}</span>
              </li>
            ))}
          </ul>) : <p id="slow-ui" className="text-sm text-muted-foreground">{t("Nothing slow so far.")}</p> })()}
      </Section>
      {r && (
        <Section title="Recent errors" description="The last error lines of {n} logs: automations, the newest chats and the newest runs." vars={{ n: r.logs.length }}>
          {r.errors.length === 0 ? <p id="diag-no-errors" className="text-sm text-muted-foreground">{t("No errors in the logs.")}</p> : (
            <ul id="diag-errors" className="flex max-h-80 flex-col overflow-y-auto rounded-lg border bg-card" aria-label={t("Recent errors")}>
              {r.errors.map((e, i) => (
                <li key={i} className="diag-error flex items-start gap-2 border-b px-3 py-2 last:border-0">
                  <CircleAlert className="mt-0.5 size-3.5 shrink-0 text-destructive" />
                  <div className="min-w-0"><p className="text-meta text-muted-foreground">{e.source}</p><p className="font-mono text-xs break-words">{e.line}</p></div>
                </li>
              ))}
            </ul>
          )}
        </Section>
      )}
    </div>
  )
}
