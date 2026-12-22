import { useEffect, useState } from "react"
import { SegPill } from "@/components/ui/seg-pill"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { Textarea } from "@/components/ui/textarea"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { errorText } from "@/lib/errors"
import { MAC } from "@/lib/platform"

// sandbox_settings (src-tauri/src/sandbox_settings.rs): <state>/sandbox.json, read by practorum/sandbox.py
type Sandbox = { network: "open" | "limited"; hosts: string[]; writable: string[]; hidden: string[]; docker?: boolean }
type List = "hosts" | "writable" | "hidden"
// [key, label, placeholder]
const LISTS: [List, string, string][] = [["hosts", "Also allowed while limited (one host per line)", "registry.npmjs.org"],
  ["writable", "Extra writable folders (one per line)", "/Users/me/.gradle"], ["hidden", "Folders a sandboxed build cannot read (one per line; Codex builds do not honour this: its own sandbox reads everywhere)", "/Users/me/Documents/private"]]
const MODES: [Sandbox["network"], string][] = [["open", "Unlimited"], ["limited", "Limited"]]
const lines = (s: string) => s.split("\n").map((x) => x.trim()).filter(Boolean)

/** What sandboxed builds, checks and services may reach on the network, and the folders the user adds or protects. */
export function SandboxSettings() {
  const [saved, setSaved] = useState<Sandbox>({ network: "open", hosts: [], writable: [], hidden: [] })
  const [network, setNetwork] = useState<Sandbox["network"]>("open"), [docker, setDocker] = useState(false), [error, setError] = useState("")
  const [text, setText] = useState<Record<List, string>>({ hosts: "", writable: "", hidden: "" })
  const show = (v: Sandbox) => { setSaved(v); setNetwork(v.network); setDocker(!!v.docker); setText({ hosts: (v.hosts || []).join("\n"), writable: (v.writable || []).join("\n"), hidden: (v.hidden || []).join("\n") }) }
  useEffect(() => { invoke<Sandbox>("sandbox_settings").then((v) => v && show(v), () => {}) }, [])
  const changed = network !== saved.network || docker !== !!saved.docker || LISTS.some(([k]) => lines(text[k]).join("\n") !== (saved[k] || []).join("\n"))
  async function save() {
    try {
      show(await invoke<Sandbox>("save_sandbox_settings", { network, hosts: lines(text.hosts), writable: lines(text.writable), hidden: lines(text.hidden), docker }))
      setError(""); toast.success(t("Sandbox settings saved"))
    }
    catch (e) { setError(errorText(e)) }
  }
  return (
    <section id="sandbox-settings" aria-labelledby="sbx-title" className="flex flex-col gap-3 rounded-lg border bg-card p-4">
      <div className="flex items-start justify-between gap-6">
        <div>
          <h3 id="sbx-title" className="text-title font-medium">{t("Network in the sandbox")}</h3>
          <p className="text-xs text-muted-foreground">{!MAC ? t("On this system the network in the sandbox cannot be limited yet: a build with Limited would not start.") : t("Limited: sandboxed builds, checks and services reach only the engine's model API, the hosts below and the services the run starts. No other program on this Mac and no name lookups: a test that starts its own server on a random port cannot reach it; a host below written localhost:PORT (a local database) is reached directly, and localhost:* lets builds reach any local port (their own test servers, but also any local program that relays out). Codex builds get no network for their commands.")}</p>
        </div>
        <div id="sbx-network" className="flex shrink-0 relative isolate rounded-md border p-0.5" role="group" aria-label={t("Network in the sandbox")}>
          <SegPill />
          {MODES.map(([v, name]) => (
            <button key={v} data-value={v} aria-pressed={network === v} disabled={!MAC && v === "limited" && network !== v} onClick={() => setNetwork(v)}
              className={cn("rounded-sm px-2.5 py-0.5 text-xs text-muted-foreground hover:text-foreground disabled:pointer-events-none disabled:opacity-50", network === v && "text-foreground")}>{t(name)}</button>
          ))}
        </div>
      </div>
      {LISTS.map(([k, label, ph]) => (
        <div key={k} className="flex flex-col gap-1">
          <Label htmlFor={"sbx-" + k}>{t(label)}</Label>
          <Textarea id={"sbx-" + k} value={text[k]} rows={2} spellCheck={false} placeholder={ph} className="font-mono text-xs"
            aria-invalid={!!error || undefined} aria-describedby={error ? "sbx-error" : undefined}
            onChange={(e) => { setText({ ...text, [k]: e.target.value }); setError("") }} />
        </div>
      ))}
      <p className="text-xs text-muted-foreground">{t("Not the whole disk or the home folder. An extra writable folder is a folder inside the home folder or a volume, but not a hidden folder of the home folder, ~/Library, ~/bin or ~/Applications; a .git inside it stays read only. Files in a protected folder are never attached to a chat either.")}</p>
      <div className="flex items-start justify-between gap-6">
        <div>
          <Label htmlFor="sbx-docker">{t("Builds may use Docker")}</Label>
          <p id="sbx-docker-about" className="text-xs text-muted-foreground">{t("For tests that start containers. A container can read and change every file of yours, so with this on the sandbox no longer protects them. A run with a hidden secret never gets it.")}</p>
        </div>
        <Switch id="sbx-docker" checked={docker} onCheckedChange={setDocker} aria-describedby="sbx-docker-about" />
      </div>
      {error && <p id="sbx-error" role="alert" className="text-xs text-destructive">{error}</p>}
      <div><Button id="sbx-save" size="sm" variant="outline" disabled={!changed} onClick={save}>{t("Save")}</Button></div>
    </section>
  )
}
