import { useCallback, useEffect, useState } from "react"
import { toast } from "sonner"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { useConfirm } from "@/components/confirm-dialog"
import { CopyButton } from "@/components/markdown"
import { locale, t, tn } from "@/lib/i18n"
import { age } from "@/lib/format"
import { errorText, toastError } from "@/lib/errors"
import { invoke, onEvent } from "@/lib/tauri"
import { Row, Section } from "@/views/settings-view"

type Event = { at: number; what: string; name: string; from: string }
type Status = { on: boolean; name?: string; last?: number; problem?: string; left?: [kind: string, name: string, why: string][]; log?: Event[]
  computers?: { id: string; name: string; os: string; seen: number; me: boolean }[]; settings?: number; skills?: number; runs?: number }
type Pair = { new?: boolean; stage: "wait" | "show" | "type" | "done"; code?: string | null; tries?: number }
/** What the dialog shows: a first computer's name, the ways to add this one, a new code to write down, or the exchange. */
type Step = { is: "start" } | { is: "join" } | { is: "code"; code: string; done: string } | { is: "pair"; view: Pair } | { is: "joined"; at: number }

const WHY: Record<string, string> = {
  name: "a file has a name that not every system can keep", link: "it has or is a link", large: "it is too large", unreadable: "it could not be read",
  tools: "its header says which tools may run, or has a line that is not a simple one that syncs", place: "it could not be put into your skills folder, which may be a link to another place", shape: "it is not complete", refused: "what came from the other computer was not safe to take",
}
const OS: Record<string, string> = { macos: "Mac", windows: "Windows", linux: "Linux" }
const date = (ms: number) => new Date(ms).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" })
const happened = (e: Event) => {
  const v = { name: e.name, from: e.from || t("another computer") }
  switch (e.what) {
    case "settings": return tn(Number(e.name), "{n} setting changed, from {from}", "{n} settings changed, from {from}", v)
    case "skill_new": return t("New skill {name}, from {from}", v)
    case "skill_changed": return t("Skill {name} changed, from {from}. The one before is in the app's sync/kept folder.", v)
    case "skill_gone": return t("Skill {name} removed, by {from}. A copy is in the app's sync/kept folder.", v)
    case "runs": return tn(Number(e.name), "{n} run came or changed", "{n} runs came or changed")
    case "joined": return t("Added with the recovery code. The data was from {when}.", { when: date(Number(e.name)) })
    case "copy": return t("Another computer has this one's identity, as after a copy of the disk. This one now counts as its own computer, {name}.", v)
    case "new_key": return t("New key made. The other computers were signed out.")
    default: return e.name
  }
}

/** Settings → Account → Sync (sync/mod.rs). Shown with the `sync` entitlement; while sync is still on after the plan ended,
 *  only to turn it off or to delete what is on the server. */
export function SyncSettings({ entitled }: { entitled: boolean }) {
  const [s, setS] = useState<Status | null>(null), [step, setStep] = useState<Step | null>(null), [busy, setBusy] = useState("")
  const [ask, confirm] = useConfirm("sync-confirm")
  const load = useCallback(() => { invoke<Status | null>("sync_status").then(setS, () => setS(null)) }, [])
  useEffect(() => { load(); return onEvent("sync", load) }, [load, entitled])
  async function act(id: string, run: () => Promise<unknown>, fail = "Something went wrong") {
    setBusy(id)
    try { await run() } catch (e) { toastError(e, t(fail)) }
    setBusy(""); load()
  }
  if (!s || (!entitled && !s.on)) return null
  const code = (cmd: string, done: string, args?: Record<string, unknown>) => act(cmd, async () => setStep({ is: "code", code: await invoke<string>(cmd, args), done }))
  const others = (s.computers || []).filter((c) => !c.me)
  return (
    <Section title="Sync" description="Your settings, your own skills and your run history on all your computers. Everything is locked on this computer first: our server cannot read it.">
      <div id="sync" className="rounded-lg border bg-card" data-on={s.on}>
        {!s.on && <Row label="Off on this computer" hint="Nothing is sent until you turn it on and have seen your recovery code.">
          <Button id="sync-on" size="sm" disabled={!!busy} onClick={() => act("look", async () => setStep({ is: (await invoke<{ exists: boolean }>("sync_look")).exists ? "join" : "start" }))}>{t("Turn on…")}</Button>
        </Row>}
        {s.on && entitled && <>
          <Row label="On, as {name}" vars={{ name: s.name || "" }} hint={s.last ? t("Last sync: {when}", { when: age(s.last / 1000) }) : t("Not synced yet")}>
            <Button id="sync-now" size="sm" variant="outline" disabled={!!busy} onClick={() => act("now", () => invoke("sync_now"))}>{busy === "now" ? t("Syncing…") : t("Sync now")}</Button>
          </Row>
          {s.problem && <p role="alert" id="sync-problem" className="border-b px-4 py-3 text-xs text-destructive">{s.problem}</p>}
          <Row label="Computers" hint={<span id="sync-computers" className="flex flex-col gap-1 pt-1">{(s.computers || []).map((c) => (
            <span key={c.id} className="flex items-center gap-2">{c.name}<span>· {OS[c.os] || c.os}{!c.me && " · " + t("last seen {when}", { when: age(c.seen / 1000) })}</span>{c.me && <Badge variant="outline">{t("This computer")}</Badge>}</span>))}</span>}>
            <div className="flex flex-col gap-2">
              <Button id="sync-add" size="sm" variant="outline" disabled={!!busy} onClick={() => act("pair", async () => setStep({ is: "pair", view: await invoke<Pair>("sync_pair", { new: false, name: "" }) }))}>{t("Add a computer…")}</Button>
              {(others.length > 0 || s.problem) && <Button id="sync-remove" size="sm" variant="outline" disabled={!!busy} onClick={() => ask({ title: t("Remove a lost computer?"), confirm: t("Make a new key"),
                description: t("This makes a new key and a new recovery code, signs out all your other computers and sends everything again. The lost computer keeps what it already has, but gets nothing new. Add the computers you still have again afterwards. If the lost computer is signed in to GitHub, end that session on github.com too."),
                run: () => code("sync_remove", "Every other computer is signed out") })}>{t("Remove a lost computer…")}</Button>}
            </div>
          </Row>
          <Row label="Recovery code" hint="Opens your data when you have no other computer at hand. A new code ends the old one.">
            <Button id="sync-new-code" size="sm" variant="outline" disabled={!!busy} onClick={() => code("sync_new_code", "The new recovery code counts from now on")}>{t("Make a new code")}</Button>
          </Row>
        </>}
        {s.on && <Row label={entitled ? "Stop" : "Your plan has ended, so nothing syncs"} hint="Turning off keeps your settings and skills here and removes the key and the runs of your other computers. What is on the server goes 30 days after your plan ends, or when you delete it.">
          <div className="flex flex-col gap-2">
            <Button id="sync-off" size="sm" variant="outline" disabled={!!busy} onClick={() => ask({ title: t("Turn sync off on this computer?"), confirm: t("Turn off"),
              description: others.length ? t("Your other computers go on. To turn it on again here you need one of them or the recovery code.") : t("To turn it on again you need the recovery code: no other computer has the key."),
              run: () => act("off", () => invoke("sync_off")) })}>{t("Turn off…")}</Button>
            <Button id="sync-delete" size="sm" variant="outline" disabled={!!busy} onClick={() => ask({ title: t("Delete everything from the server?"), confirm: t("Delete"),
              description: t("Sync ends on all your computers. Each one keeps its own settings, skills and runs."),
              run: () => act("delete", async () => { await invoke("sync_delete"); toast.success(t("The server has nothing of yours any more")) }) })}>{t("Delete from the server…")}</Button>
          </div>
        </Row>}
      </div>
      {entitled && <div id="sync-what" className="flex flex-col gap-1 text-xs text-muted-foreground">
        <p>{t("Syncs: how the app looks, notifications, lists, shortcuts, and the agent and models a run starts with; the skills in your own skills folder; the plan, log, checks and costs of your newest 200 runs.")}{s.on && " " + t("Now: {settings} settings, {skills} skills, {runs} runs.", { settings: s.settings || 0, skills: s.skills || 0, runs: s.runs || 0 })}</p>
        <p>{t("Never syncs: secrets, keys and sign-ins, permissions and trusted folders, sandbox and merge settings, computer use, connectors, hooks, services, automations, chats and your repositories. A run's log can quote parts of your code; it is locked like the rest.")}</p>
      </div>}
      {!!s.left?.length && <details id="sync-left" className="text-xs text-muted-foreground"><summary className="cursor-pointer">{tn(s.left.length, "{n} thing does not sync", "{n} things do not sync")}</summary>
        <ul className="list-disc pt-1 pl-4">{s.left.map(([kind, name, why], i) => <li key={i}>{kind === "run" ? t("Run {name}", { name }) : t("Skill {name}", { name })}: {t(WHY[why] || why)}</li>)}</ul></details>}
      {!!s.log?.length && <details id="sync-log" open className="text-xs text-muted-foreground"><summary className="cursor-pointer">{t("What happened")}</summary>
        <ul className="flex flex-col gap-0.5 pt-1">{s.log.slice(-10).reverse().map((e, i) => <li key={i} className="flex gap-3"><span className="w-8 shrink-0">{age(e.at / 1000)}</span><span>{happened(e)}</span></li>)}</ul></details>}
      {confirm}
      <SyncDialog step={step} setStep={setStep} onDone={load} />
    </Section>
  )
}

const Code = ({ id, children }: { id: string; children: string }) => <p id={id} className="rounded-md border bg-muted/40 px-3 py-3 text-center font-mono text-base break-words select-all">{children}</p>

function SyncDialog({ step, setStep, onDone }: { step: Step | null; setStep: (s: Step | null) => void; onDone: () => void }) {
  const [name, setName] = useState(""), [typed, setTyped] = useState(""), [kept, setKept] = useState(false), [err, setErr] = useState(""), [busy, setBusy] = useState(false)
  const is = step?.is, view = step?.is === "pair" ? step.view : null, waiting = !!view && view.stage !== "type"
  useEffect(() => { setTyped(""); setErr(""); setKept(false) }, [is, view?.stage])
  const run = async (f: () => Promise<Step | null>) => {
    setBusy(true); setErr("")
    try { const next = await f(); setStep(next); if (!next) onDone() } catch (e) { setErr(errorText(e)) }
    setBusy(false)
  }
  // the other computer's next message; the core has the keys and does each step
  useEffect(() => {
    if (!waiting) return
    let on = true
    const timer = setInterval(() => invoke<Pair>("sync_pair_look").then((v) => { if (on) setStep({ is: "pair", view: v }) }, (e) => { if (on) { clearInterval(timer); setErr(errorText(e)) } }), 2000)
    return () => { on = false; clearInterval(timer) }
  }, [waiting, setStep])
  function close() {
    if (is === "code") invoke("sync_code_cancel").catch(() => {})
    if (is === "pair") invoke("sync_pair_cancel").catch(() => {})
    setStep(null); onDone()
  }
  const begin = (again: boolean) => run(async () => ({ is: "code", code: await invoke<string>("sync_begin", { name, again }), done: "Sync is on" }))
  const send = () => run(async () => {
    const v = await invoke<Pair>("sync_pair_code", { code: typed })
    if (v.stage === "done") { toast.success(t("This computer syncs now")); return null }
    if (v.stage === "type") { setTyped(""); setErr(tn(v.tries || 0, "This is not the code. {n} try left.", "This is not the code. {n} tries left.")) }
    return { is: "pair", view: v }
  })
  const title = is === "code" ? "Keep your recovery code" : is === "start" ? "Turn on sync" : is === "joined" ? "This computer syncs now" : "Add a computer"
  const about = is === "code" ? "Write it down or keep it in a password manager. It is shown only now. Without it and without a computer that syncs, nobody can open your data, and we cannot help."
    : is === "start" ? "Your other computers show runs from here under this name." : is === "join" ? "Your account has synced data. To open it, this computer needs the key from a computer that syncs, or your recovery code. It takes over the synced settings."
    : is === "joined" ? "Check the date of the data that the server gave." : view?.new ? "On a computer that syncs, open Settings, Account, and choose Add a computer." : "On the new computer, sign in, open Settings, Account, turn on Sync, and choose Use another computer."
  const nameField = <div className="flex flex-col gap-1.5"><Label htmlFor="sync-name">{t("Name of this computer")}</Label>
    <Input id="sync-name" value={name} maxLength={60} placeholder={t("Work laptop")} onChange={(e) => setName(e.target.value)} /></div>
  return (
    <Dialog open={!!step} onOpenChange={(o) => { if (!o) close() }}>
      <DialogContent id="sync-dialog" className="sm:max-w-md">
        <DialogHeader><DialogTitle>{t(title)}</DialogTitle><DialogDescription>{t(about)}</DialogDescription></DialogHeader>
        {is === "start" && nameField}
        {is === "join" && <>
          {nameField}
          <Button id="sync-by-computer" disabled={!name.trim() || busy} onClick={() => run(async () => ({ is: "pair", view: await invoke<Pair>("sync_pair", { new: true, name }) }))}>{t("Use another computer")}</Button>
          <div className="flex flex-col gap-1.5"><Label htmlFor="sync-recovery">{t("Or type your recovery code")}</Label>
            <div className="flex gap-2"><Input id="sync-recovery" value={typed} autoComplete="off" spellCheck={false} className="font-mono text-xs" placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX" onChange={(e) => setTyped(e.target.value)} />
              <Button id="sync-by-code" variant="outline" disabled={!name.trim() || !typed.trim() || busy} onClick={() => run(async () => { const at = await invoke<number>("sync_join", { name, code: typed }); toast.success(t("This computer syncs now")); return at ? { is: "joined", at } : null })}>{t("Open")}</Button></div></div>
          <details className="text-xs text-muted-foreground"><summary className="cursor-pointer">{t("I have neither")}</summary>
            <p className="py-2">{t("Then nobody can open what is on the server. You can delete it and start again from this computer. Your other computers must be added again.")}</p>
            <Button id="sync-again" size="sm" variant="outline" disabled={!name.trim() || busy} onClick={() => begin(true)}>{t("Start again")}</Button></details>
        </>}
        {step?.is === "joined" && <p id="sync-joined" className="text-sm">{t("It was last changed on {when}. A recovery code cannot tell whether the server kept newer data back. If you used sync on another computer after that date, turn sync off here and add this computer with the other one instead.", { when: date(step.at) })}</p>}
        {step?.is === "code" && <>
          <Code id="sync-code">{step.code}</Code>
          <div className="flex items-center justify-between gap-2"><label className="flex items-center gap-2 text-sm"><input type="checkbox" id="sync-kept" className="accent-brand" checked={kept} onChange={(e) => setKept(e.target.checked)} />{t("I have kept the code")}</label>
            <CopyButton text={() => step.code} label={t("Copy the code")} /></div>
        </>}
        {view && !err && view.stage === "wait" && <p id="sync-wait" className="text-sm text-muted-foreground" aria-live="polite">{t("Waiting for the other computer…")}</p>}
        {view && view.stage === "show" && <div className="flex flex-col gap-2" aria-live="polite"><p className="text-sm">{t("Type this code on the other computer:")}</p>
          <Code id="sync-pair-code">{`${view.code?.slice(0, 3)} ${view.code?.slice(3)}`}</Code></div>}
        {view && view.stage === "type" && <div className="flex flex-col gap-1.5"><Label htmlFor="sync-pair-typed">{t("Type the code that the other computer shows")}</Label>
          <Input id="sync-pair-typed" value={typed} inputMode="numeric" autoComplete="off" autoFocus className="font-mono" onChange={(e) => setTyped(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && !busy) send() }} />
          <p className="text-xs text-muted-foreground">{t("Read it on the other computer's screen. Do not take a code from a message or a call.")}</p></div>}
        {err && <p role="alert" id="sync-error" className="text-sm text-destructive">{err}</p>}
        <DialogFooter>
          <Button id="sync-cancel" variant="outline" onClick={close}>{is === "joined" || (view?.stage === "show" && !view.new) ? t("Done") : t("Cancel")}</Button>
          {is === "start" && <Button id="sync-begin" disabled={!name.trim() || busy} onClick={() => begin(false)}>{t("Continue")}</Button>}
          {step?.is === "code" && <Button id="sync-code-kept" disabled={!kept || busy} onClick={() => run(async () => { await invoke("sync_code_kept"); toast.success(t(step.done)); return null })}>{t("Continue")}</Button>}
          {view?.stage === "type" && <Button id="sync-pair-send" disabled={typed.replace(/\D/g, "").length !== 6 || busy} onClick={send}>{t("Check the code")}</Button>}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
