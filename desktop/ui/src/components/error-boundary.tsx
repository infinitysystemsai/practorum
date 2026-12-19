import { Component, type ErrorInfo, type ReactNode } from "react"
import { TriangleAlert } from "lucide-react"
import { Button } from "@/components/ui/button"
import { t } from "@/lib/i18n"

/** A render error shows this page (the error, Reload, Copy details) instead of a blank window. */
export class ErrorBoundary extends Component<{ children: ReactNode }, { error: Error | null; stack: string; copied: boolean }> {
  state = { error: null as Error | null, stack: "", copied: false }
  static getDerivedStateFromError(error: Error) { return { error } }
  componentDidCatch(error: Error, info: ErrorInfo) { this.setState({ stack: info.componentStack || "" }); console.error(error) }
  render() {
    const { error, stack, copied } = this.state
    if (!error) return this.props.children
    const details = [`${error.name}: ${error.message}`, error.stack || "", "Components:" + stack, `App: ${navigator.userAgent}`, `Time: ${new Date().toISOString()}`].join("\n")
    const copy = async () => { try { await navigator.clipboard.writeText(details); this.setState({ copied: true }) } catch { /* no clipboard: the text is on screen */ } }
    return (
      <div id="error-page" role="alert" className="flex h-screen flex-col items-center justify-center gap-4 bg-background p-8 text-foreground">
        <span className="flex size-11 items-center justify-center rounded-xl border bg-card text-destructive"><TriangleAlert className="size-5" /></span>
        <div className="max-w-xl text-center">
          <h1 className="text-sm font-medium">{t("Something went wrong on this screen")}</h1>
          <p id="error-message" className="mt-2 text-sm text-muted-foreground">{error.message || error.name}</p>
          <p className="mt-1 text-xs text-muted-foreground">{t("Runs and chats keep working in the background. Reload to go on.")}</p>
        </div>
        <div className="flex gap-2">
          <Button id="error-reload" size="sm" onClick={() => location.reload()}>{t("Reload")}</Button>
          <Button id="error-copy" variant="outline" size="sm" onClick={copy}>{copied ? t("Copied") : t("Copy details")}</Button>
        </div>
        <pre tabIndex={0} aria-label={t("Error details")} className="max-h-64 w-full max-w-3xl overflow-auto rounded-lg border bg-card p-3 text-xs text-muted-foreground">{details}</pre>
      </div>
    )
  }
}

/** A render error inside one part of the window (a message, a chat, a run, a page): only that part shows a line saying
 *  so; the rest keeps working. A new `key` (another chat, run or page) tries again. */
export class Contained extends Component<{ children: ReactNode; hidden?: boolean }, { error: Error | null }> {
  state = { error: null as Error | null }
  static getDerivedStateFromError(error: Error) { return { error } }
  componentDidCatch(error: Error) { console.error(error) }
  render() {
    const { error } = this.state
    if (!error) return this.props.children
    return (
      <p role="alert" hidden={this.props.hidden} className="contained-error flex items-center gap-2 px-2 py-1 text-xs text-destructive">
        <TriangleAlert className="size-3.5 shrink-0" />
        <span className="min-w-0 flex-1 truncate">{t("This part could not be shown: {error}", { error: error.message || error.name })}</span>
        <Button size="xs" variant="ghost" onClick={() => this.setState({ error: null })}>{t("Retry")}</Button>
      </p>
    )
  }
}
