import { useState } from "react"
import { Switch } from "@/components/ui/switch"
import type { Settings } from "@/lib/settings"
import { Row, Section, Seg } from "@/views/settings-view"
import { AutoFixSettings } from "@/views/pr-panels"

const SPLIT_KEY = "practorum.diffSplit"   // the diff view's own remembered layout (components/diff-view.tsx)

/** Settings → Diffs: how every diff in the app (runs, chats, pull requests) is shown. */
export function DiffSettings({ s, set }: { s: Settings; set: (p: Partial<Settings>) => void }) {
  const [split, setSplit] = useState(() => { try { return JSON.parse(localStorage.getItem(SPLIT_KEY) || "false") === true } catch { return false } })
  return (<div className="flex flex-col gap-10">
    <Section title="Diffs">
      <div className="rounded-lg border bg-card">
        <Row label="Diffs open as" hint="Unified or side by side. The switch on a diff changes it too.">
          <Seg id="set-diff" label="Diffs open as" value={split ? "split" : "unified"} options={[["unified", "Unified"], ["split", "Split"]]}
            onChange={(v) => { setSplit(v === "split"); try { localStorage.setItem(SPLIT_KEY, JSON.stringify(v === "split")) } catch { /* private window */ } }} />
        </Row>
        <Row label="Wrap long lines" hint="Otherwise a long line scrolls sideways." htmlFor="set-diff-wrap">
          <Switch id="set-diff-wrap" checked={!!s.diffWrap} onCheckedChange={(v) => set({ diffWrap: v })} />
        </Row>
        <Row label="Changed lines show" hint="A + or − in front of each changed line, or the color alone.">
          <Seg id="set-diff-markers" label="Changed lines show" value={s.diffMarkers || "signs"} options={[["signs", "Signs and color"], ["color", "Color only"]]}
            onChange={(v) => set({ diffMarkers: v as Settings["diffMarkers"] })} />
        </Row>
        <Row label="Hide whitespace-only changes" hint="A line whose only change is spaces or tabs shows as unchanged; a file with nothing else is left out." htmlFor="set-diff-ws">
          <Switch id="set-diff-ws" checked={!!s.diffWhitespace} onCheckedChange={(v) => set({ diffWhitespace: v })} />
        </Row>
      </div>
    </Section>
    <Section title="Pull request auto-fix" description="What auto-fix acts on and how often, for every pull request that has no settings of its own.">
      <div className="rounded-lg border bg-card p-4"><AutoFixSettings /></div>
    </Section>
  </div>)
}
