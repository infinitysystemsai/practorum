import { Input } from "@/components/ui/input"
import { SegPill } from "@/components/ui/seg-pill"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { t } from "@/lib/i18n"
import { cn } from "@/lib/utils"

// key_source / auth / slots of a model source (src-tauri/src/providers.rs clean, practorum/providers.py cli_config)
export type KeySource = "keychain" | "env" | "helper" | "none"
export type KeyFields = { src: KeySource; srcArg: string; auth: "bearer" | "x-api-key"; slots: string[] }
export const SLOTS = ["fable", "opus", "sonnet", "haiku"]
export const keyFields = (p?: { key_source?: string; auth?: string; slots?: string[] }): KeyFields => {
  const [k, ...rest] = (p?.key_source || "keychain").split(":")
  return { src: (["keychain", "env", "helper", "none"].includes(k) ? k : "keychain") as KeySource, srcArg: rest.join(":"),
    auth: p?.auth === "x-api-key" ? "x-api-key" : "bearer", slots: p?.slots?.length ? p.slots : SLOTS }
}
/** The provider fields to save for these choices (anthropic: Claude Code; the others: Codex). */
export const keyProvider = (f: KeyFields, anthropic: boolean) => ({
  ...(f.src === "keychain" ? {} : { key_source: f.src === "none" ? "none" : `${f.src}:${f.srcArg.trim()}` }),
  ...(anthropic ? { auth: f.auth, slots: f.slots } : {}),
})

function Seg<T extends string>({ id, label, value, options, onChange }: { id: string; label: string; value: T; options: [T, string][]; onChange: (v: T) => void }) {
  return (
    <div id={id} className="flex self-start relative isolate rounded-md border p-0.5" role="group" aria-label={t(label)}>
      <SegPill />
      {options.map(([v, name]) => (
        <button key={v} data-value={v} aria-pressed={value === v} onClick={() => onChange(v)}
          className={cn("rounded-sm px-2 py-0.5 text-xs text-muted-foreground", value === v && "text-foreground")}>{t(name)}</button>
      ))}
    </div>
  )
}

/** Where the key comes from and, for Claude Code, how it is sent and which model aliases it fills. */
export function ProviderKey({ f, anthropic, onChange }: { f: KeyFields; anthropic: boolean; onChange: (f: KeyFields) => void }) {
  const sources: [KeySource, string][] = [["keychain", "Keychain"], ["env", "Environment variable"], ["helper", "Helper command"], ["none", "No key"]]
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-col gap-1.5">
        <Label>{t("Key from")}</Label>
        <Seg id="prov-source" label="Key from" value={f.src} options={sources} onChange={(src) => onChange({ ...f, src })} />
        {(f.src === "env" || f.src === "helper") && (
          <Input id="prov-source-arg" value={f.srcArg} onChange={(e) => onChange({ ...f, srcArg: e.target.value })} spellCheck={false} className="font-mono text-xs"
            aria-label={f.src === "env" ? t("Variable name") : t("Command that prints the key")} placeholder={f.src === "env" ? "MY_API_KEY" : "/usr/local/bin/get-key"} />
        )}
        {f.src === "env" && <p className="text-xs text-muted-foreground">{t("Read from the environment the app was started with, when a run or chat starts.")}</p>}
        {f.src === "helper" && <p className="text-xs text-muted-foreground">{t("Run when a run or chat starts, without a shell; the one line it prints is the key. If it fails, nothing is sent.")}</p>}
      </div>
      {anthropic && <>
        <div className="flex flex-col gap-1.5">
          <Label>{t("Send the key as")}</Label>
          <Seg id="prov-auth" label="Send the key as" value={f.auth} options={[["bearer", "Bearer token"], ["x-api-key", "X-Api-Key header"]]} onChange={(auth) => onChange({ ...f, auth })} />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label>{t("Behaves like")}</Label>
          <div id="prov-slots" className="flex gap-4">
            {SLOTS.map((s) => (
              <label key={s} className="flex items-center gap-1.5 text-xs">
                <Switch data-slot={s} checked={f.slots.includes(s)} disabled={f.slots.length === 1 && f.slots.includes(s)}
                  onCheckedChange={(v) => onChange({ ...f, slots: v ? SLOTS.filter((x) => x === s || f.slots.includes(x)) : f.slots.filter((x) => x !== s) })} />{s}
              </label>
            ))}
          </div>
          <p className="text-xs text-muted-foreground">{t("The Claude Code model names (fable, opus, sonnet, haiku) that run this source's model.")}</p>
        </div>
      </>}
    </div>
  )
}
