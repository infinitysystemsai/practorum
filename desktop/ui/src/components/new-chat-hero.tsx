import { BookOpen, CalendarClock, FileDiff, FlaskConical, GitPullRequest } from "lucide-react"
import { base } from "@/lib/format"
import { t } from "@/lib/i18n"
import { loadSettings } from "@/lib/settings"
import { cn } from "@/lib/utils"

/** The built-in looks of the new-chat screen: a name and the background behind the logo. */
// "wave": the logo's dot grid (the hero fades it out toward its edges)
export const LOOKS: { id: string; name: string; bg: string }[] = [
  { id: "wave", name: "Wave", bg: "radial-gradient(color-mix(in oklab, var(--foreground) 22%, transparent) 1.2px, transparent 1.7px) 50% 50% / 20px 20px" },
  { id: "plain", name: "Plain", bg: "" },
  { id: "glow", name: "Halo", bg: "radial-gradient(ellipse at 50% 30%, color-mix(in oklab, var(--brand) 28%, transparent), transparent 65%)" },
  { id: "dots", name: "Dots", bg: "radial-gradient(color-mix(in oklab, var(--foreground) 14%, transparent) 1px, transparent 1.5px) 0 0 / 18px 18px" },
  { id: "dusk", name: "Dusk", bg: "linear-gradient(160deg, color-mix(in oklab, #6d5bd0 30%, transparent), color-mix(in oklab, #e0795b 22%, transparent))" },
  { id: "grid", name: "Grid", bg: "linear-gradient(color-mix(in oklab, var(--foreground) 8%, transparent) 1px, transparent 1px) 0 0 / 24px 24px, linear-gradient(90deg, color-mix(in oklab, var(--foreground) 8%, transparent) 1px, transparent 1px) 0 0 / 24px 24px" },
]
export const IMAGE_CAP = 600 * 1024   // bytes of the picked file; the data URL in settings is about a third more
/** The built-in mark of the new-chat screen (the app's logo); the user's own small image replaces it. */
export const LOGOS = [{ id: "practorum", name: "Practorum" }]
export const LOGO_CAP = 100 * 1024
export const LOGO_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"]

// the logo's 5×5 dots (icons/source/practorum.svg): size and strength by the step k = column from the right − row,
// so a wave runs from bottom left to top right
const WAVE: Record<number, [number, number]> = { [-4]: [11, 0.28], [-3]: [11.6, 0.3], [-2]: [14.9, 0.39], [-1]: [24.3, 0.66], 0: [34.7, 0.96],
  1: [33.3, 0.92], 2: [21.9, 0.6], 3: [13.8, 0.36], 4: [11.4, 0.29] }

/** The app's logo, drawn here so its dots can move: with `live`, a soft pulse runs along the wave. `busy`: only the dots, in
    the text color, with a stronger wave that does not rest. */
export function PractorumMark({ live, busy, className }: { live?: boolean; busy?: boolean; className?: string }) {
  return (
    <svg viewBox="100 100 824 824" aria-hidden className={cn("size-12 drop-shadow-sm", live && "mark-live", busy && "mark-busy drop-shadow-none", className)}>
      {!busy && <>
        <defs><linearGradient id="mark-bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#1C1C1F" /><stop offset="1" stopColor="#050506" /></linearGradient></defs>
        <rect x="100" y="100" width="824" height="824" rx="185" fill="url(#mark-bg)" />
        <rect x="100.5" y="100.5" width="823" height="823" rx="184.5" fill="none" stroke="#fff" strokeOpacity=".09" />
      </>}
      {Array.from({ length: 25 }, (_, i) => {
        const row = Math.floor(i / 5), col = i % 5, [r, o] = WAVE[4 - col - row]
        return <circle key={i} cx={316 + col * 98} cy={316 + row * 98} r={r} fill={busy ? "currentColor" : "#F4F4F2"} fillOpacity={o} style={{ animationDelay: `${(8 - row - (4 - col)) * 110}ms` }} />
      })}
    </svg>
  )
}

/** The logo of the new-chat screen: the user's image, else the app's mark. */
export function HeroLogo({ look, live, className }: { look?: { logo?: string; logoImage?: string }; live?: boolean; className?: string }) {
  if (look?.logoImage) return <img src={look.logoImage} alt="" className={cn("size-12 rounded-2xl object-cover", className)} />
  return <PractorumMark live={live} className={className} />
}

/** The background a look (or the user's own image) puts behind the new-chat screen. */
export function lookBackground(look?: { look?: string; image?: string }): string {
  if (look?.image) return `center / cover no-repeat url("${look.image}")`
  return LOOKS.find((l) => l.id === (look?.look || "wave"))?.bg || ""
}

/** Starter ideas by id (chat_tools.rs `ideas_in`): what the row says, what comes out of it, and the text it puts in the box. */
export const IDEAS: Record<string, { label: string; hint: string; prompt: string; icon: typeof BookOpen }> = {
  review: { icon: FileDiff, label: "Review my changes", hint: "Find problems in work that is not committed yet", prompt: "Review my uncommitted changes" },
  pr: { icon: GitPullRequest, label: "Write the pull request", hint: "A title and description from this branch's commits", prompt: "Write the pull request text for this branch" },
  tests: { icon: FlaskConical, label: "Fix failing tests", hint: "Run the tests, then repair what breaks", prompt: "Run the tests and fix failures" },
  explain: { icon: BookOpen, label: "Explain this project", hint: "What it does, how it is built and where to start", prompt: "Explain this project: what it does, how it is built and where to start reading" },
  automate: { icon: CalendarClock, label: "Find work to schedule", hint: "Suggest one routine task that can run by itself", prompt: "Look at this project and suggest one routine task that is worth running on a schedule" },
}

/** The empty state of a new chat on the chosen background: the project it works in, and what to start with there. */
export function NewChatHero({ cwd, ideas = [], onIdea }: { cwd?: string; ideas?: string[]; onIdea?: (text: string) => void }) {
  const look = loadSettings().chatLook, bg = lookBackground(look), id = look?.image ? "image" : look?.look || "wave"
  return (
    <div id="new-chat-hero" data-look={id} data-logo={look?.logoImage ? "image" : "practorum"} className="relative flex items-center justify-center overflow-hidden rounded-xl py-8"
      style={bg && id !== "wave" ? { background: bg } : undefined}>
      {id === "wave" && <div aria-hidden className="pointer-events-none absolute inset-0 [mask-image:radial-gradient(ellipse_50%_60%_at_50%_45%,black,transparent)]" style={{ background: bg }} />}
      {/* the wave look needs no card: its dots fade out behind the text; a picture or a strong look gets one */}
      <div className={cn("relative flex w-full max-w-md flex-col gap-4 rounded-xl px-4 py-4", bg && id !== "wave" && "bg-background/85 shadow-sm backdrop-blur-sm")}>
        <div className="flex items-center gap-3">
          <HeroLogo look={look} live className="size-10 shrink-0" />
          <p className="line-clamp-2 min-w-0 text-xl font-semibold tracking-tight text-balance break-words">{cwd ? t("What's next in {project}?", { project: base(cwd) }) : t("What do you want to build?")}</p>
        </div>
        {ideas.length > 0 && onIdea && (
          <div role="list" aria-label={t("Starter ideas")} className="divide-y overflow-hidden rounded-lg border bg-card">
            {ideas.filter((id) => IDEAS[id]).map((id) => {
              const { icon: Icon, label, hint, prompt } = IDEAS[id]
              return (
                <div role="listitem" key={id}>
                  <button type="button" data-idea={id} onClick={() => onIdea(t(prompt))}
                    className="starter-idea flex w-full items-center gap-3 px-3 py-2.5 text-left outline-none hover:bg-muted/60 focus-visible:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset">
                    <Icon aria-hidden className="size-4 shrink-0 text-muted-foreground" />
                    <span className="flex min-w-0 flex-col"><span className="idea-label text-sm font-medium">{t(label)}</span><span className="text-xs text-muted-foreground">{t(hint)}</span></span>
                  </button>
                </div>
              )
            })}
          </div>
        )}
      </div>
    </div>
  )
}
