import { useState } from "react"
import { FlaskConical, Loader2 } from "lucide-react"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { t } from "@/lib/i18n"
import { invoke } from "@/lib/tauri"
import { cn } from "@/lib/utils"
import { errorText } from "@/lib/errors"

// test_permission_rule (src-tauri/src/rule_defaults.rs, practorum/permissions.py winner)
type Part = { command: string; result: string; rule: string; tokens: string[] }
type Verdict = Part & { parts: Part[]; why?: string }
const LABEL: Record<string, [string, string]> = {
  block: ["Block", "border-destructive/40 text-destructive"], ask: ["Ask", "border-warning/40 text-warning"],
  allow: ["Allow", "border-brand/40 text-brand"], none: ["No rule: it runs", "text-muted-foreground"],
}

/** Try a command against the saved rules: which rule wins, and the words a Bash rule starts with. */
export function RuleTester({ repo }: { repo: string }) {
  const [cmd, setCmd] = useState(""), [got, setGot] = useState<Verdict | null>(null), [err, setErr] = useState(""), [busy, setBusy] = useState(false)
  async function run() {
    setBusy(true); setErr("")
    try { setGot(await invoke<Verdict>("test_permission_rule", { repo, command: cmd })) } catch (e) { setGot(null); setErr(errorText(e)) }
    setBusy(false)
  }
  const [label, tone] = LABEL[got?.result || "none"] || LABEL.none
  return (
    <div className="flex flex-col gap-2 rounded-lg border bg-card p-4">
      <form className="flex gap-2" onSubmit={(e) => { e.preventDefault(); if (cmd.trim()) run() }}>
        <Input id="perm-test" value={cmd} onChange={(e) => setCmd(e.target.value)} spellCheck={false} className="h-8 font-mono text-xs"
          aria-label={t("A command to test against the saved rules")} placeholder={t("Test a command, like git push --force origin")} />
        <Button id="perm-test-run" size="sm" variant="outline" type="submit" disabled={busy || !cmd.trim()}>{busy ? <Loader2 className="animate-spin" /> : <FlaskConical />}{t("Test")}</Button>
      </form>
      {err && <p role="alert" className="text-xs text-destructive">{err}</p>}
      {got && (
        <div id="perm-test-result" className="flex flex-col gap-1.5 text-xs" aria-live="polite">
          <p className="flex flex-wrap items-center gap-2">
            <Badge variant="outline" className={cn(tone)}>{t(label)}</Badge>
            {got.rule ? <span>{t("by the rule")} <code className="font-mono">{got.rule}</code></span>
              : got.why ? <span className="text-muted-foreground">{t("It cannot be read for sure (a substitution, a newline or a program that runs another), so a build asks.")}</span> : null}
          </p>
          {got.tokens.length > 0 && (
            <p className="flex flex-wrap items-center gap-1">
              <span className="text-muted-foreground">{t("starts with")}</span>
              {got.tokens.map((w, i) => <code key={i} className="perm-token rounded bg-muted px-1.5 py-0.5 font-mono">{w}</code>)}
            </p>
          )}
          {got.parts.length > 1 && <p className="text-muted-foreground">{t("Each part of the chain is checked; the strictest decides.")}</p>}
        </div>
      )}
    </div>
  )
}
