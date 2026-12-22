import {
  siAirtable, siAnthropic, siAtlassian, siBrave, siClickup, siCloudflare, siDatadog, siDocker, siDropbox, siFigma, siGit, siGithub, siGitlab,
  siGooglechrome, siHuggingface, siIntercom, siJira, siLinear, siMongodb, siNeon, siNotion, siPaypal, siPosthog, siPostgresql, siPostman,
  siPrisma, siRailway, siRender, siSentry, siSquare, siStripe, siSupabase, siTodoist, siVercel, siWebflow, siZapier,
  siAstro, siBuildkite, siCircleci, siClickhouse, siCloudinary, siDigitalocean, siFirebase, siFlydotio, siGrafana, siMake, siMiro, siMixpanel,
  siNetlify, siNewrelic, siNextdotjs, siPaddle, siPagerduty, siPlanetscale, siPulumi, siRedis, siShopify, siSnyk, siSocket, siSvelte,
  siUpstash, siWix, type SimpleIcon,
} from "simple-icons"
import { FlaskConical, FolderTree, Globe, Plug, SquareTerminal } from "lucide-react"
import { cn } from "@/lib/utils"

const BRANDS: Record<string, SimpleIcon> = {
  github: siGithub, linear: siLinear, postgresql: siPostgresql, notion: siNotion, sentry: siSentry, figma: siFigma,
  jira: siJira, supabase: siSupabase, stripe: siStripe, docker: siDocker, gitlab: siGitlab, "claude-code": siAnthropic,
  atlassian: siAtlassian, postman: siPostman, webflow: siWebflow, clickup: siClickup, todoist: siTodoist, airtable: siAirtable,
  intercom: siIntercom, zapier: siZapier, dropbox: siDropbox, neon: siNeon, prisma: siPrisma, mongodb: siMongodb, posthog: siPosthog,
  datadog: siDatadog, cloudflare: siCloudflare, vercel: siVercel, railway: siRailway, render: siRender, paypal: siPaypal, square: siSquare,
  huggingface: siHuggingface, googlechrome: siGooglechrome, git: siGit, brave: siBrave,
  astro: siAstro, buildkite: siBuildkite, circleci: siCircleci, clickhouse: siClickhouse, cloudinary: siCloudinary, digitalocean: siDigitalocean,
  firebase: siFirebase, flydotio: siFlydotio, grafana: siGrafana, make: siMake, miro: siMiro, mixpanel: siMixpanel, netlify: siNetlify,
  newrelic: siNewrelic, nextdotjs: siNextdotjs, paddle: siPaddle, pagerduty: siPagerduty, planetscale: siPlanetscale, pulumi: siPulumi,
  redis: siRedis, shopify: siShopify, snyk: siSnyk, socket: siSocket, svelte: siSvelte, upstash: siUpstash, wix: siWix,
}
// monochrome or very dark brands read badly on dark tiles: draw them in the foreground color
const MONO = new Set(["github", "notion", "claude-code", "linear", "sentry", "posthog", "vercel", "railway", "render", "prisma", "paypal", "square",
  "circleci", "miro", "planetscale", "flydotio", "netlify", "nextdotjs"])

/** A brand mark on a small rounded tile. Falls back to a lucide icon for non-brands. */
export function Logo({ id, className, tile = true }: { id: string; className?: string; tile?: boolean }) {
  const icon = BRANDS[id]
  // shortcut: Codex and Grok Build have no mark in simple-icons, so they get a terminal glyph; swap in an official asset if one is added
  const Fallback = id === "codex" || id === "grok" ? SquareTerminal : id === "filesystem" ? FolderTree : id === "browser" ? Globe : id === "fake" ? FlaskConical : Plug
  const size = tile ? "size-[60%]" : "size-full"
  const mark = icon ? (
    <svg role="img" aria-label={icon.title} viewBox="0 0 24 24" className={size} fill={MONO.has(id) ? "currentColor" : `#${icon.hex}`}>
      <path d={icon.path} />
    </svg>
  ) : <Fallback className={size} aria-hidden />
  if (!tile) return <span className={cn("inline-flex size-4 items-center justify-center", className)}>{mark}</span>
  return (
    <span className={cn("inline-flex size-8 shrink-0 items-center justify-center rounded-md border bg-muted/60 text-foreground", className)}>
      {mark}
    </span>
  )
}
