import type { McpServer } from "@/lib/tauri"

// The connector directory. Picking one only fills the form; the user reviews it before saving.
// A remote entry is the vendor's own MCP server (each URL answered an MCP initialize when it was added);
// `oauth` ones sign in from the app, `headers` ones need a token. A local entry runs a package.
// `source`: where an entry's URL or package was checked (an MCP Registry entry or the vendor's docs); see docs/connectors.md.
export type Preset = { id: string; name: string; blurb: string; logo: string; category: string
  url?: string; oauth?: boolean; headers?: string[]; command?: string; args?: string[]; env?: string[]; source?: string }
const remote = (id: string, name: string, blurb: string, category: string, url: string, logo = id): Preset => ({ id, name, blurb, logo, category, url, oauth: true })
const docs = (id: string, name: string, blurb: string, url: string, logo = id): Preset => ({ id, name, blurb, logo, category: "Docs & search", url })
const local = (id: string, name: string, blurb: string, command: string, args: string[], env?: string[], logo = id): Preset => ({ id, name, blurb, logo, category: "Local", command, args, env })
export const PRESETS: Preset[] = [
  { id: "github", name: "GitHub", blurb: "Repos, issues and PRs", logo: "github", category: "Developer", url: "https://api.githubcopilot.com/mcp/", headers: ["Authorization"] },
  remote("gitlab", "GitLab", "Projects, issues and merge requests", "Developer", "https://gitlab.com/api/v4/mcp"),
  remote("sentry", "Sentry", "Errors and traces", "Developer", "https://mcp.sentry.dev/mcp"),
  remote("linear", "Linear", "Issues and projects", "Developer", "https://mcp.linear.app/mcp"),
  remote("atlassian", "Atlassian", "Jira and Confluence", "Developer", "https://mcp.atlassian.com/v1/mcp"),
  remote("postman", "Postman", "API collections and tests", "Developer", "https://mcp.postman.com/mcp"),
  remote("figma", "Figma", "Design files and frames", "Design", "https://mcp.figma.com/mcp"),
  remote("canva", "Canva", "Designs and brand assets", "Design", "https://mcp.canva.com/mcp"),
  remote("webflow", "Webflow", "Sites, pages and CMS", "Design", "https://mcp.webflow.com/mcp"),
  remote("notion", "Notion", "Pages and databases", "Productivity", "https://mcp.notion.com/mcp"),
  remote("monday", "monday.com", "Boards and items", "Productivity", "https://mcp.monday.com/mcp"),
  remote("clickup", "ClickUp", "Tasks, docs and goals", "Productivity", "https://mcp.clickup.com/mcp"),
  remote("todoist", "Todoist", "Tasks and projects", "Productivity", "https://ai.todoist.net/mcp"),
  remote("airtable", "Airtable", "Bases and records", "Productivity", "https://mcp.airtable.com/mcp"),
  remote("intercom", "Intercom", "Conversations and contacts", "Productivity", "https://mcp.intercom.com/mcp"),
  remote("zapier", "Zapier", "Actions in thousands of apps", "Productivity", "https://mcp.zapier.com/api/mcp/mcp"),
  remote("dropbox", "Dropbox", "Files and folders", "Productivity", "https://mcp.dropbox.com/mcp"),
  remote("supabase", "Supabase", "Database, auth, storage", "Data", "https://mcp.supabase.com/mcp"),
  remote("neon", "Neon", "Serverless Postgres", "Data", "https://mcp.neon.tech/mcp"),
  remote("prisma", "Prisma Postgres", "Databases and migrations", "Data", "https://mcp.prisma.io/mcp"),
  { id: "mongodb", name: "MongoDB", blurb: "Collections and queries", logo: "mongodb", category: "Data", command: "npx", args: ["-y", "mongodb-mcp-server"], env: ["MDB_MCP_CONNECTION_STRING"] },
  remote("posthog", "PostHog", "Product analytics and flags", "Monitoring", "https://mcp.posthog.com/mcp"),
  remote("honeycomb", "Honeycomb", "Traces and queries", "Monitoring", "https://mcp.honeycomb.io/mcp", "mcp"),
  remote("datadog", "Datadog", "Logs, metrics and monitors", "Monitoring", "https://mcp.datadoghq.com/api/unstable/mcp-server/mcp"),
  remote("cloudflare-observability", "Cloudflare Logs", "Worker logs and analytics", "Monitoring", "https://observability.mcp.cloudflare.com/mcp", "cloudflare"),
  remote("vercel", "Vercel", "Projects and deployments", "Cloud", "https://mcp.vercel.com"),
  remote("railway", "Railway", "Services and deploys", "Cloud", "https://mcp.railway.com"),
  { id: "render", name: "Render", blurb: "Services, logs and databases", logo: "render", category: "Cloud", url: "https://mcp.render.com/mcp", headers: ["Authorization"] },
  remote("cloudflare-bindings", "Cloudflare Workers", "Workers, KV, R2 and D1", "Cloud", "https://bindings.mcp.cloudflare.com/mcp", "cloudflare"),
  remote("stripe", "Stripe", "Payments and customers", "Payments", "https://mcp.stripe.com"),
  remote("paypal", "PayPal", "Invoices and orders", "Payments", "https://mcp.paypal.com/mcp"),
  remote("square", "Square", "Payments, catalog, orders", "Payments", "https://mcp.squareup.com/mcp"),
  docs("context7", "Context7", "Up-to-date library docs", "https://mcp.context7.com/mcp", "mcp"),
  docs("deepwiki", "DeepWiki", "Docs for public GitHub repos", "https://mcp.deepwiki.com/mcp", "mcp"),
  docs("microsoft-learn", "Microsoft Learn", "Microsoft and Azure docs", "https://learn.microsoft.com/api/mcp", "mcp"),
  docs("cloudflare-docs", "Cloudflare Docs", "Cloudflare developer docs", "https://docs.mcp.cloudflare.com/mcp", "cloudflare"),
  docs("huggingface", "Hugging Face", "Models, datasets and papers", "https://huggingface.co/mcp"),
  docs("exa", "Exa", "Web and code search", "https://mcp.exa.ai/mcp", "mcp"),
  local("filesystem", "Filesystem", "Read and write local files", "npx", ["-y", "@modelcontextprotocol/server-filesystem", "~/code"]),
  local("playwright", "Playwright", "Drive a browser", "npx", ["-y", "@playwright/mcp"], undefined, "browser"),
  local("chrome-devtools", "Chrome DevTools", "Debug pages in Chrome", "npx", ["-y", "chrome-devtools-mcp"], undefined, "googlechrome"),
  local("fetch", "Fetch", "Read web pages as text", "uvx", ["mcp-server-fetch"], undefined, "mcp"),
  local("git", "Git", "Local repo history and diffs", "uvx", ["mcp-server-git"]),
  local("brave-search", "Brave Search", "Web search", "npx", ["-y", "@brave/brave-search-mcp-server"], ["BRAVE_API_KEY"], "brave"),
  local("firecrawl", "Firecrawl", "Scrape and crawl sites", "npx", ["-y", "firecrawl-mcp"], ["FIRECRAWL_API_KEY"], "mcp"),
  { ...remote("buildkite", "Buildkite", "Pipelines, builds and jobs", "Developer", "https://mcp.buildkite.com/mcp"), source: "registry: io.github.buildkite/buildkite-mcp-server@1.42.0" },
  { ...remote("circleci", "CircleCI", "Pipelines and build failures", "Developer", "https://mcp.circleci.com/v1/mcp"), source: "registry: com.circleci/mcp@1.0.0" },
  { ...remote("jam", "Jam", "Bug reports with logs and replays", "Developer", "https://mcp.jam.dev/mcp", "mcp"), source: "registry: dev.jam/jam@1.36.3" },
  { ...remote("semgrep", "Semgrep", "Code scans and findings", "Developer", "https://mcp.semgrep.ai/mcp", "mcp"), source: "https://github.com/semgrep/mcp" },
  { ...remote("socket-dev", "Socket", "Dependency security scores", "Developer", "https://mcp.socket.dev/", "socket"), source: "https://github.com/SocketDev/socket-mcp" },
  { ...remote("mux", "Mux", "Video assets and streams", "Developer", "https://mcp.mux.com", "mcp"), source: "registry: com.mux/mcp@12.8.0" },
  { ...remote("newrelic", "New Relic", "Telemetry, alerts and incidents", "Monitoring", "https://mcp.newrelic.com/mcp"), source: "registry: com.newrelic/mcp-server@0.1.0" },
  { ...remote("pagerduty", "PagerDuty", "Incidents and on-call", "Monitoring", "https://mcp.pagerduty.com/mcp"), source: "registry: io.github.PagerDuty/pagerduty-mcp@1.0.0" },
  { id: "grafana", name: "Grafana", blurb: "Dashboards, metrics and logs", logo: "grafana", category: "Monitoring", url: "https://mcp.grafana.com/mcp", oauth: true, headers: ["X-Grafana-URL"], source: "registry: io.github.grafana/mcp-grafana@v2.7.0" },
  { ...remote("amplitude", "Amplitude", "Product analytics and charts", "Monitoring", "https://mcp.amplitude.com/mcp", "mcp"), source: "registry: com.amplitude/mcp-server@1.0.0" },
  { ...remote("mixpanel", "Mixpanel", "Events, funnels and reports", "Monitoring", "https://mcp.mixpanel.com/mcp"), source: "https://docs.mixpanel.com/docs/features/mcp" },
  { ...remote("launchdarkly", "LaunchDarkly", "Feature flags and rollouts", "Monitoring", "https://mcp.launchdarkly.com/mcp/launchdarkly", "mcp"), source: "https://launchdarkly.com/docs/home/getting-started/mcp-hosted" },
  { ...remote("netlify", "Netlify", "Sites, deploys and env vars", "Cloud", "https://netlify-mcp.netlify.app/mcp"), source: "https://docs.netlify.com/build/build-with-ai/netlify-mcp-server/" },
  { ...remote("flyio", "Fly.io", "Apps, machines and volumes", "Cloud", "https://mcp.fly.io", "flydotio"), source: "registry: io.fly/fly-mcp@0.1.0" },
  { ...remote("digitalocean", "DigitalOcean", "Droplets, apps and databases", "Cloud", "https://mcp.digitalocean.com/mcp"), source: "registry: com.digitalocean/mcp@0.1.1" },
  { ...remote("pulumi", "Pulumi", "Stacks and cloud resources", "Cloud", "https://mcp.ai.pulumi.com/mcp"), source: "https://www.pulumi.com/docs/iac/guides/ai-integration/mcp-server/" },
  { ...remote("planetscale", "PlanetScale", "MySQL and Postgres databases", "Data", "https://mcp.pscale.dev/mcp/planetscale"), source: "registry: io.github.planetscale/mcp-server@1.0.0" },
  { ...remote("upstash", "Upstash", "Serverless Redis and queues", "Data", "https://mcp.upstash.com/mcp"), source: "registry: io.github.upstash/upstash-mcp-server@0.1.0" },
  { ...remote("clickhouse", "ClickHouse Cloud", "Services and SQL queries", "Data", "https://mcp.clickhouse.cloud/mcp"), source: "https://clickhouse.com/docs/use-cases/AI/MCP/remote_mcp" },
  { ...remote("wix", "Wix", "Sites, stores and content", "Design", "https://mcp.wix.com/mcp"), source: "registry: com.wix/mcp@1.0.2" },
  { ...remote("miro", "Miro", "Boards, diagrams and stickies", "Design", "https://mcp.miro.com/"), source: "registry: io.github.miroapp/mcp-server@1.0.2" },
  { ...remote("cloudinary", "Cloudinary", "Images, video and assets", "Design", "https://asset-management.mcp.cloudinary.com/mcp"), source: "registry: com.cloudinary/asset-management-mcp@0.11.12" },
  { ...remote("make-com", "Make", "Run Make scenarios", "Productivity", "https://mcp.make.com/v2", "make"), source: "registry: com.make/mcp-server@2.0.0; https://developers.make.com/mcp-server/connect-using-oauth" },
  { ...remote("fireflies", "Fireflies", "Meeting transcripts and notes", "Productivity", "https://api.fireflies.ai/mcp", "mcp"), source: "registry: ai.fireflies/fireflies@1.2.2" },
  { ...remote("granola", "Granola", "Meeting notes", "Productivity", "https://mcp.granola.ai/mcp", "mcp"), source: "https://docs.granola.ai/help-center/sharing/integrations/mcp" },
  { ...remote("paddle", "Paddle", "Subscriptions and transactions", "Payments", "https://mcp.paddle.com/mcp"), source: "registry: com.paddle/mcp@0.1.2" },
  { ...remote("ahrefs", "Ahrefs", "SEO, backlinks and keywords", "Sales & marketing", "https://api.ahrefs.com/mcp/mcp", "mcp"), source: "registry: com.ahrefs/mcp@1.0.0" },
  { ...remote("close", "Close", "CRM leads and deals", "Sales & marketing", "https://mcp.close.com/mcp", "mcp"), source: "registry: com.close/close-mcp@1.0.1" },
  { ...remote("attio", "Attio", "CRM records and lists", "Sales & marketing", "https://mcp.attio.com/mcp", "mcp"), source: "https://docs.attio.com/mcp/overview" },
  { ...docs("aws-knowledge", "AWS Knowledge", "AWS docs and guidance", "https://knowledge-mcp.global.api.aws", "mcp"), source: "https://awslabs.github.io/mcp/servers/aws-knowledge-mcp-server" },
  { ...docs("svelte", "Svelte", "Svelte and SvelteKit docs", "https://mcp.svelte.dev/mcp"), source: "registry: dev.svelte/mcp@0.1.31" },
  { ...docs("astro", "Astro", "Astro docs", "https://mcp.docs.astro.build/mcp"), source: "https://docs.astro.build/en/guides/build-with-ai/" },
  { ...remote("tavily", "Tavily", "Web search and extraction", "Docs & search", "https://mcp.tavily.com/mcp/", "mcp"), source: "https://docs.tavily.com/documentation/mcp" },
  { ...remote("apify", "Apify", "Scrapers and actors", "Docs & search", "https://mcp.apify.com", "mcp"), source: "https://docs.apify.com/platform/integrations/mcp" },
  { ...local("firebase", "Firebase", "Projects, Firestore and auth", "npx", ["-y", "firebase-tools", "mcp"]), source: "registry: io.github.firebase/firebase-mcp@0.3.0" },
  { ...local("redis", "Redis", "Keys and data in a Redis server", "uvx", ["--from", "redis-mcp-server@latest", "redis-mcp-server", "--url", "redis://localhost:6379/0"]), source: "registry: io.github.redis/mcp-redis@0.5.1; https://github.com/redis/mcp-redis" },
  { ...local("shopify-dev", "Shopify Dev", "Shopify docs and API schemas", "npx", ["-y", "@shopify/dev-mcp"], undefined, "shopify"), source: "https://shopify.dev/docs/apps/build/devmcp" },
  { ...local("next-devtools", "Next.js DevTools", "Next.js docs and dev server", "npx", ["-y", "next-devtools-mcp"], undefined, "nextdotjs"), source: "registry: io.github.vercel/next-devtools-mcp@0.3.6" },
  { ...local("snyk", "Snyk", "Scan code and dependencies", "npx", ["-y", "snyk", "mcp", "-t", "stdio"]), source: "registry: io.snyk/mcp@1.1304.2" },
  { ...local("azure", "Azure", "Azure resources via your az login", "npx", ["-y", "@azure/mcp", "server", "start"], undefined, "mcp"), source: "registry: com.microsoft/azure@3.0.0-beta.48" },
]
export const CATEGORIES = [...new Set(PRESETS.map((p) => p.category))]

const blank = (keys?: string[]) => Object.fromEntries((keys || []).map((k) => [k, ""]))
/** The server a directory entry saves, with empty secret values for the user to fill in. */
export function presetServer(p: Preset): McpServer {
  return p.url ? { type: "http", url: p.url, headers: blank(p.headers), ...(p.oauth && { oauth: true }) }
    : { command: p.command, args: p.args || [], env: blank(p.env) }
}

// What search_mcp_registry returns (trimmed and checked in connectors.rs).
export type RegistryPackage = { registry: "npm" | "pypi"; identifier: string; version: string; transport: string; env: string[]; args: string[] }
export type RegistryServer = { name: string; title: string; description: string; version: string
  remotes: { type: string; url: string; headers: string[] }[]; packages: RegistryPackage[] }
export type RegistryPage = { servers: RegistryServer[]; next_cursor: string | null }

/** A registry pick as a server: a remote URL, `npx -y <pkg>@<version>` or `uvx <pkg>`. */
export function registryServer(pick: { url: string; headers: string[] } | RegistryPackage): McpServer {
  if ("url" in pick) return { type: "http", url: pick.url, headers: blank(pick.headers) }
  const args = pick.registry === "npm" ? ["-y", pick.version ? `${pick.identifier}@${pick.version}` : pick.identifier] : [pick.identifier]
  return { command: pick.registry === "npm" ? "npx" : "uvx", args: [...args, ...pick.args], env: blank(pick.env) }
}
/** A connector name from a registry name like "io.github.owner/server". */
export const registryName = (r: RegistryServer) => (r.name.split("/").pop() || "server").replace(/[^A-Za-z0-9._-]/g, "-").slice(0, 64)

// match a saved server to a logo by its name or command line
const KEYS: [string, string][] = [
  ["github", "github"], ["gitlab", "gitlab"], ["linear", "linear"], ["sentry", "sentry"], ["notion", "notion"], ["figma", "figma"],
  ["atlassian", "atlassian"], ["jira", "jira"], ["supabase", "supabase"], ["stripe", "stripe"], ["postgres", "postgresql"],
  ["docker", "docker"], ["filesystem", "filesystem"], ["cloudflare", "cloudflare"], ["playwright", "browser"], ["chrome", "googlechrome"],
]
// directory ids match the name only (a short id like "miro" must not match a folder in a command line), or the exact preset server
export function logoFor(name: string, s: McpServer) {
  const line = serverLine(s), hay = (name + " " + line).toLowerCase(), n = name.toLowerCase()
  return KEYS.find(([k]) => hay.includes(k))?.[1]
    ?? PRESETS.find((p) => p.logo !== "mcp" && (n.includes(p.id) || serverLine(presetServer(p)) === line))?.logo ?? "mcp"
}
export function prettyName(name: string, s: McpServer) {
  const p = PRESETS.find((x) => x.logo === logoFor(name, s) && x.id === name)
  return p ? p.name : name
}

/** The command line of a stdio server, or the URL of a remote one. */
export function serverLine(s: McpServer) {
  return s.type ? s.url || "" : [s.command || "", ...(s.args || [])].join(" ")
}

/** The names of a server's secret values (env vars or headers). */
export function secretKeys(s: McpServer) {
  return Object.keys((s.type ? s.headers : s.env) || {})
}

/** The few connectors the setup card offers (Add a connector), per role (what the user works on). */
export const ROLES = ["web", "backend", "mobile", "data", "infra"] as const
const ROLE_PICKS: Record<string, string[]> = {
  "": ["github", "linear", "sentry", "notion", "figma"],
  web: ["github", "vercel", "figma", "sentry", "playwright"],
  backend: ["github", "sentry", "datadog", "linear", "supabase"],
  mobile: ["github", "sentry", "figma", "firebase", "linear"],
  data: ["supabase", "neon", "clickhouse", "mongodb", "github"],
  infra: ["cloudflare-bindings", "pulumi", "datadog", "pagerduty", "github"],
}
export const setupPicks = (role = "") => ROLE_PICKS[role] || ROLE_PICKS[""]

// a preset picked outside Settings → Connectors (the setup card), filled into its add form once that is open
let pendingPick = ""
export function pickConnectorLater(id: string) { pendingPick = id; dispatchEvent(new Event("practorum:connector-pick")) }
export function takeConnectorPick() { const id = pendingPick; pendingPick = ""; return PRESETS.find((p) => p.id === id) }

/** A server's arguments as one line for the form: one with a space, a quote or a backslash in it (or an empty one) is quoted. */
export const argsText = (args: string[]) => args.map((a) => (/^[^\s"'\\]+$/.test(a) ? a : `"${a.replace(/["\\]/g, "\\$&")}"`)).join(" ")
/** The line back as arguments, as a shell reads it: "…" (with \" and \\), '…', and \ before any one character. */
export function argsOf(line: string): string[] {
  const out: string[] = []
  let cur: string | null = null, quote = ""
  for (let i = 0; i < line.length; i++) {
    const c = line[i]
    if (quote === "'") { if (c === "'") quote = ""; else cur += c; continue }
    if (c === "\\" && i + 1 < line.length && (!quote || /["\\]/.test(line[i + 1]))) { cur = (cur ?? "") + line[++i]; continue }
    if (quote) { if (c === '"') quote = ""; else cur += c; continue }
    if (c === '"' || c === "'") { quote = c; cur = cur ?? ""; continue }
    if (/\s/.test(c)) { if (cur !== null) out.push(cur); cur = null; continue }
    cur = (cur ?? "") + c
  }
  if (cur !== null) out.push(cur)
  return out
}
