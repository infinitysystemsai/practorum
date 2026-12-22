import { useCallback, useEffect, useRef, useState } from "react"
import { createPortal } from "react-dom"
import { ArrowUp, CornerDownLeft, Eraser, Loader2, Paperclip, Square, X } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Textarea } from "@/components/ui/textarea"
import { quoteLines } from "@/lib/selection-quote"
import { CopyButton, Markdown } from "@/components/markdown"
import { invoke, pickFiles } from "@/lib/tauri"
import { SecretStopDialog, secretStop } from "@/components/secret-stop"
import { TrustDialog, trustFolder } from "@/components/trust-dialog"
import { base } from "@/lib/format"
import { t } from "@/lib/i18n"
import { toastError, errorText } from "@/lib/errors"

type Rec = { event: string; text?: string; name?: string; stopped?: boolean; attachments?: string[] }
const MAX_FILES = 10   // as the chat box: the core refuses more

/** A quick question beside the chat (/btw): the agent answers from a copy of the chat's session and may act at the
 *  chat's level. Questions and answers stay here (the core keeps them in side.jsonl); the chat's thread never sees them. */
export function SideChat({ id, engine, model, autonomy, home, open, onOpenChange, ask, draft, onToMain, onContinued, node, onAnswered }: {
  id: string; engine: string; model: string; home: string; open: boolean; onOpenChange: (o: boolean) => void
  autonomy: string   // the chat's level: the side question acts at it (the core makes it read only while the chat works)
  // each /btw or quote is an object of its own: the same words asked again are a new question
  ask?: { text: string }     // a question to send when the panel opens (/btw <question>)
  draft?: { text: string }   // text to put in the box when the panel opens (a quoted selection); never sent by itself
  onToMain?: (text: string) => void      // an answer, quoted, into the main chat's box
  onContinued?: (id: string) => void     // the side chat went on as a chat of its own
  node?: HTMLElement | null              // a pane tab to draw in instead of a sheet
  onAnswered?: () => void                // an answer landed
}) {
  const [recs, setRecs] = useState<Rec[]>([]), [running, setRunning] = useState(false), [q, setQ] = useState("")
  const [files, setFiles] = useState<string[]>([]), [secret, setSecret] = useState<{ what: string; go: (reason: string) => Promise<void> } | null>(null)
  const [trust, setTrust] = useState<{ folder: string; retry: () => void } | null>(null)
  const timer = useRef(0), live = useRef(false), was = useRef(false)
  const read = useCallback(async () => {
    clearTimeout(timer.current)
    try {
      const d = await invoke<{ records: Rec[]; running: boolean }>("read_side", { id })
      setRecs(d?.records || []); setRunning(!!d?.running)
      if (was.current && !d?.running) onAnswered?.()
      was.current = !!d?.running
      if (d?.running && live.current) timer.current = window.setTimeout(read, 700)
    } catch (e) { toast.error(t("Could not read the side chat: {error}", { error: errorText(e) })) }
  }, [id])
  useEffect(() => { live.current = open; if (open) read(); return () => { live.current = false; clearTimeout(timer.current) } }, [open, read])

  async function send(text = q.trim(), attached = files, allowSecrets?: string) {
    if (!text) return
    if (running) { setQ(text); toast(t("The side chat is still answering: your question waits in its box")); return }   // a second /btw is never dropped
    setQ(""); setFiles([]); setRunning(true)
    try { await invoke("side_chat", { id, question: text, engine, model, autonomy, homeOverride: home, attachments: attached, allowSecrets }) }
    catch (e) {
      const what = secretStop(e), folder = trustFolder(e)   // a file with a possible secret goes only with the user's reason, as in the chat box
      if (what) setSecret({ what, go: async (reason) => { setSecret(null); await send(text, attached, reason) } })
      else if (folder) setTrust({ folder, retry: () => send(text, attached, allowSecrets) })
      else toast.error(t("Could not ask: {error}", { error: errorText(e) }))
      setQ(text); setFiles(attached); setRunning(false); return   // a refused file must not cost the question
    }
    read()
  }
  async function attach() {
    const all = [...new Set([...files, ...(await pickFiles())])]
    if (all.length > MAX_FILES) toast.error(t("At most {n} files per message", { n: MAX_FILES }))
    setFiles(all.slice(0, MAX_FILES))
  }
  const asked = useRef<typeof ask>(undefined)
  useEffect(() => { if (open && ask?.text && asked.current !== ask) { asked.current = ask; send(ask.text) } })   // once per /btw question
  const drafted = useRef<typeof draft>(undefined)
  useEffect(() => {   // once per draft: into the box, the focus there
    if (!open || !draft || drafted.current === draft) return
    drafted.current = draft; setQ(draft.text)
    requestAnimationFrame(() => document.getElementById("side-input")?.focus())
  })
  async function stop(clear: boolean) {
    try { await invoke("stop_side", { id, clear }) } catch (e) { toastError(e, t("Could not stop it")) }
    read()
  }

  const content = (<>
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-4" aria-live="polite">
          {!recs.length && <p className="text-sm text-muted-foreground">{t("No side questions yet.")}</p>}
          {recs.map((r, i) => r.event === "user" ? <div key={i} className="side-q ml-auto max-w-[85%] rounded-lg border bg-muted/60 px-3 py-2 text-sm whitespace-pre-wrap">{r.text}
              {!!r.attachments?.length && <span className="mt-1 flex flex-wrap gap-1">{r.attachments.map((f) => <span key={f} className="side-q-file flex items-center gap-1 rounded border bg-background/60 px-1.5 text-xs" title={f}>{base(f)}</span>)}</span>}</div>
            : r.event === "agent_message" ? (
              <div key={i} className="side-a group/a flex gap-2 text-sm"><div className="min-w-0 flex-1"><Markdown text={r.text || ""} cards /></div>
                {onToMain && <Button size="icon-xs" variant="ghost" aria-label={t("Send to main chat")} title={t("Send to main chat")}
                  className="side-to-main shrink-0 opacity-0 group-hover/a:opacity-100 focus-visible:opacity-100"
                  onClick={() => { onToMain(quoteLines(r.text || "")); onOpenChange(false) }}><CornerDownLeft /></Button>}
                <CopyButton text={() => r.text || ""} label={t("Copy answer")} className="shrink-0 opacity-0 group-hover/a:opacity-100 focus-visible:opacity-100" /></div>)
            : r.event === "tool_call" ? <div key={i} className="font-mono text-xs text-muted-foreground">{r.name || t("tool")}</div>
            : r.event === "error" ? <div key={i} className="text-xs text-destructive">{r.text}</div>
            : r.stopped ? <div key={i} className="text-xs text-muted-foreground">{t("Stopped")}</div> : null)}
          {running && <div className="flex items-center gap-2 text-xs text-muted-foreground"><Loader2 className="size-3.5 animate-spin" />{t("Answering…")}</div>}
        </div>
        {files.length > 0 && <div className="flex flex-wrap gap-1 border-t px-3 pt-2" aria-label={t("Attachments")}>
          {files.map((f) => <span key={f} className="side-file flex max-w-48 items-center gap-1 rounded-md border bg-muted/50 py-0.5 pr-0.5 pl-2 text-xs" title={f}>
            <Paperclip className="size-3 shrink-0 text-muted-foreground" /><span className="truncate">{base(f)}</span>
            <Button size="icon-xs" variant="ghost" aria-label={t("Remove {name}", { name: base(f) })} onClick={() => setFiles(files.filter((x) => x !== f))}><X /></Button></span>)}
        </div>}
        <div className="flex flex-wrap items-center gap-2 border-t p-3">
          <Textarea id="side-input" aria-label={t("Side question")} placeholder={t("e.g. Why did it change the parser?")} value={q} onChange={(e) => setQ(e.target.value)} className="max-h-40 min-h-16 basis-full resize-none text-sm"
            onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); send() } }} />
          <Button id="side-attach" size="icon-sm" variant="ghost" className="text-muted-foreground" aria-label={t("Attach files")} title={t("Attach files or images")} disabled={running} onClick={attach}><Paperclip /></Button>
          {onContinued && <Button id="side-continue" size="sm" variant="outline" disabled={running || !recs.some((r) => r.event === "agent_message")}
            onClick={async () => {
              try { const nid = await invoke<string>("side_to_chat", { id }); onOpenChange(false); onContinued(nid) }
              catch (e) { toast.error(t("Could not continue the side chat: {error}", { error: errorText(e) })) }
            }}>{t("Continue as a new chat")}</Button>}
          <Button id="side-clear" size="icon-sm" variant="ghost" aria-label={t("New side chat")} title={t("Clear and start a new side chat")} disabled={!recs.length} onClick={() => stop(true)}><Eraser /></Button>
          {running
            ? <Button id="side-stop" size="icon-sm" className="ml-auto" variant="outline" aria-label={t("Stop the answer")} onClick={() => stop(false)}><Square /></Button>
            : <Button id="side-send" size="icon-sm" className="ml-auto" aria-label={t("Ask")} disabled={!q.trim()} onClick={() => send()}><ArrowUp /></Button>}
        </div>
  </>)
  const stopDialog = <>
    <SecretStopDialog what={secret?.what || ""} go={t("Send anyway")} onCancel={() => setSecret(null)} onGo={(reason) => secret!.go(reason)} />
    <TrustDialog folder={trust?.folder || ""} onClose={() => setTrust(null)} onDone={() => trust?.retry()} />
  </>
  const about = t("Ask about this chat while the agent works. It reads the chat so far and works at this chat's level (read only while the chat works); it cannot start other agents, ask you questions or leave work running. Your chat stays as it is.")
  if (node) return open ? createPortal(
    <section id="side-chat" aria-label={t("Side chat")} className="flex h-full flex-col"
      onKeyDown={(e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); onOpenChange(false) } }}>
      <p className="border-b px-4 py-2 text-xs text-muted-foreground">{about}</p>
      {content}{stopDialog}
    </section>, node) : null
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent id="side-chat" className="flex w-[28rem] flex-col gap-0 p-0 sm:max-w-md">
        <SheetHeader className="border-b">
          <SheetTitle>{t("Side chat")}</SheetTitle>
          <SheetDescription>{about}</SheetDescription>
        </SheetHeader>
        {content}{stopDialog}
      </SheetContent>
    </Sheet>
  )
}
