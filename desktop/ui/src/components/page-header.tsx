import { cn } from "@/lib/utils"

/** The top of a page: a 24 px title, an optional line under it, extras beside the title and actions on the right. */
export function PageHeader({ title, description, actions, children, className, id }: {
  title: React.ReactNode; description?: React.ReactNode; actions?: React.ReactNode; children?: React.ReactNode; className?: string; id?: string
}) {
  return (
    <header className={cn("flex items-start gap-3", className)}>
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-2">
          <h1 id={id} className="truncate text-page font-semibold tracking-tight">{title}</h1>
          {children}
        </div>
        {description && <p className="mt-1 text-body text-muted-foreground">{description}</p>}
      </div>
      {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
    </header>
  )
}
