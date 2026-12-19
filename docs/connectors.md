# Connector directory: sources

The directory in `desktop/ui/src/lib/connectors.ts` lists only services with a real, documented MCP server:
the vendor's own remote endpoint (preferred) or the vendor's own npm or PyPI package. Each entry added in
December 2026 carries a `source` field naming where its URL or package was checked; this table repeats it
with the result of the check.

How an entry was checked:

- **Remote**: the URL comes from the vendor's entry in the official MCP Registry
  (`registry.modelcontextprotocol.io`, vendor namespace) or from the vendor's docs. A POST `initialize`
  (protocol 2025-06-18) answered 200 (open) or 401. For a 401, the protected-resource metadata led to an
  authorization server whose metadata lists a `registration_endpoint`, so the app can sign in with dynamic
  client registration ("remote OAuth").
- **Local**: the package exists on npm (`npm view`) or PyPI and its repository is the vendor's.
- **Logo**: from simple-icons when it has the brand; otherwise the plain tile.

| Name | Kind | URL or package | Verified from | Probe result |
|---|---|---|---|---|
| Buildkite | remote OAuth | https://mcp.buildkite.com/mcp | registry io.github.buildkite/buildkite-mcp-server@1.42.0 | 401 + DCR (mcp.buildkite.com/oauth/register) |
| CircleCI | remote OAuth | https://mcp.circleci.com/v1/mcp | registry com.circleci/mcp@1.0.0 | 401 + DCR (app.circleci.com/oauth/register) |
| Jam | remote OAuth | https://mcp.jam.dev/mcp | registry dev.jam/jam@1.36.3 | 401 + DCR (api.jam.dev/oauth/register) |
| Semgrep | remote OAuth | https://mcp.semgrep.ai/mcp | https://github.com/semgrep/mcp | 401 + DCR (login.semgrep.dev/oauth2/register) |
| Socket | remote OAuth | https://mcp.socket.dev/ | https://github.com/SocketDev/socket-mcp | 401 + DCR (api.socket.dev/v1/oauth2/register) |
| Mux | remote OAuth | https://mcp.mux.com | registry com.mux/mcp@12.8.0 | 401 + DCR (auth.mux.com/oauth2/register) |
| New Relic | remote OAuth | https://mcp.newrelic.com/mcp | registry com.newrelic/mcp-server@0.1.0 | 401 + DCR (dcr.service.newrelic.com/register) |
| PagerDuty | remote OAuth | https://mcp.pagerduty.com/mcp | registry io.github.PagerDuty/pagerduty-mcp@1.0.0 | 401 + DCR (app.pagerduty.com/global/oauth-registration) |
| Grafana | remote OAuth + header `X-Grafana-URL` | https://mcp.grafana.com/mcp | registry io.github.grafana/mcp-grafana@v2.7.0 | 401 + DCR (mcp.grafana.com/mcp/oauth/register) |
| Amplitude | remote OAuth | https://mcp.amplitude.com/mcp | registry com.amplitude/mcp-server@1.0.0 | 401 + DCR (mcp.amplitude.com/register) |
| Mixpanel | remote OAuth | https://mcp.mixpanel.com/mcp | https://docs.mixpanel.com/docs/features/mcp | 401 + DCR (mixpanel.com/oauth/mcp/register/) |
| LaunchDarkly | remote OAuth | https://mcp.launchdarkly.com/mcp/launchdarkly | https://launchdarkly.com/docs/home/getting-started/mcp-hosted | 401 + DCR (app.launchdarkly.com/trust/oauth/register/dcr) |
| Netlify | remote OAuth | https://netlify-mcp.netlify.app/mcp | https://docs.netlify.com/build/build-with-ai/netlify-mcp-server/ | 401 + DCR (netlify-mcp.netlify.app/oauth-server/reg) |
| Fly.io | remote OAuth | https://mcp.fly.io | registry io.fly/fly-mcp@0.1.0 | 401 + DCR (fly.io/mcp/oauth/register) |
| DigitalOcean | remote OAuth | https://mcp.digitalocean.com/mcp | registry com.digitalocean/mcp@0.1.1 | 401 + DCR (cloud.digitalocean.com/v1/oauth/register) |
| Pulumi | remote OAuth | https://mcp.ai.pulumi.com/mcp | https://www.pulumi.com/docs/iac/guides/ai-integration/mcp-server/ | 401 + DCR (mcp.ai.pulumi.com/oauth/register) |
| PlanetScale | remote OAuth | https://mcp.pscale.dev/mcp/planetscale | registry io.github.planetscale/mcp-server@1.0.0 | 401 + DCR (auth.planetscale.com/oauth/registration) |
| Upstash | remote OAuth | https://mcp.upstash.com/mcp | registry io.github.upstash/upstash-mcp-server@0.1.0 | 401 + DCR (clerk.upstash.com/oauth/register) |
| ClickHouse Cloud | remote OAuth | https://mcp.clickhouse.cloud/mcp | https://clickhouse.com/docs/use-cases/AI/MCP/remote_mcp | 401 + DCR (mcp.clickhouse.cloud/register) |
| Wix | remote OAuth | https://mcp.wix.com/mcp | registry com.wix/mcp@1.0.2 | 401 + DCR (mcp.wix.com/register) |
| Miro | remote OAuth | https://mcp.miro.com/ | registry io.github.miroapp/mcp-server@1.0.2 | 401 + DCR (mcp.miro.com/register) |
| Cloudinary | remote OAuth | https://asset-management.mcp.cloudinary.com/mcp | registry com.cloudinary/asset-management-mcp@0.11.12 | 401 + DCR (asset-management.mcp.cloudinary.com/register) |
| Make | remote OAuth | https://mcp.make.com/v2 | registry com.make/mcp-server@2.0.0; https://developers.make.com/mcp-server/connect-using-oauth | 401 + DCR (www.make.com/oauth/v2/register/mcp-openai) |
| Fireflies | remote OAuth | https://api.fireflies.ai/mcp | registry ai.fireflies/fireflies@1.2.2 | 401 + DCR (api.fireflies.ai/register) |
| Granola | remote OAuth | https://mcp.granola.ai/mcp | https://docs.granola.ai/help-center/sharing/integrations/mcp | 401 + DCR (mcp-auth.granola.ai/oauth2/register) |
| Paddle | remote OAuth | https://mcp.paddle.com/mcp | registry com.paddle/mcp@0.1.2 | 401 + DCR (id.paddle.com/oauth2/register) |
| Ahrefs | remote OAuth | https://api.ahrefs.com/mcp/mcp | registry com.ahrefs/mcp@1.0.0 | 401 + DCR (api.ahrefs.com/mcp/register) |
| Close | remote OAuth | https://mcp.close.com/mcp | registry com.close/close-mcp@1.0.1 | 401 + DCR (api.close.com/oauth2/register/) |
| Attio | remote OAuth | https://mcp.attio.com/mcp | https://docs.attio.com/mcp/overview | 401 + DCR (app.attio.com/oauth/register) |
| AWS Knowledge | open | https://knowledge-mcp.global.api.aws | https://awslabs.github.io/mcp/servers/aws-knowledge-mcp-server | 200 (serverInfo AWSKnowledgeMCP) |
| Svelte | open | https://mcp.svelte.dev/mcp | registry dev.svelte/mcp@0.1.31 | 200 |
| Astro | open | https://mcp.docs.astro.build/mcp | https://docs.astro.build/en/guides/build-with-ai/ | 200 (serverInfo "Astro Docs server") |
| Tavily | remote OAuth | https://mcp.tavily.com/mcp/ | https://docs.tavily.com/documentation/mcp | 401 + DCR (mcp.tavily.com/register) |
| Apify | remote OAuth | https://mcp.apify.com | https://docs.apify.com/platform/integrations/mcp | 401 + DCR (console-backend.apify.com/oauth/apps); also takes an Apify token as Bearer |
| Firebase | local npx | `npx -y firebase-tools mcp` | registry io.github.firebase/firebase-mcp@0.3.0 | npm firebase-tools 15.39.0 (github.com/firebase/firebase-tools); auth via `firebase login` |
| Redis | local uvx | `uvx --from redis-mcp-server@latest redis-mcp-server --url redis://localhost:6379/0` | registry io.github.redis/mcp-redis@0.5.1; https://github.com/redis/mcp-redis | PyPI redis-mcp-server 0.5.1 (github.com/redis/mcp-redis); optional env REDIS_HOST/REDIS_PORT/REDIS_PWD… instead of --url |
| Shopify Dev | local npx | `npx -y @shopify/dev-mcp` | https://shopify.dev/docs/apps/build/devmcp | npm @shopify/dev-mcp 1.19.7; no env |
| Next.js DevTools | local npx | `npx -y next-devtools-mcp` | registry io.github.vercel/next-devtools-mcp@0.3.6 | npm next-devtools-mcp 0.4.2 (github.com/vercel/next-devtools-mcp); no env |
| Snyk | local npx | `npx -y snyk mcp -t stdio` | registry io.snyk/mcp@1.1304.2 | npm snyk 1.1309.1 (github.com/snyk/snyk); auth via `snyk auth` |
| Azure | local npx | `npx -y @azure/mcp server start` | registry com.microsoft/azure@3.0.0-beta.48 | npm @azure/mcp 3.0.3 (github.com/microsoft/mcp); auth via Azure CLI login |

## Checked and left out

| Name | Why |
|---|---|
| Asana (https://mcp.asana.com/v2/mcp) | Live (401), but its authorization server (app.asana.com) has no registration endpoint: it needs a pre-registered OAuth app. The v1 `/sse` URL returns 410. |
| Box (https://mcp.box.com) | Live (401), no DCR (api.box.com), needs a pre-registered client |
| HubSpot (https://mcp.hubspot.com/) | Live (401), no DCR, needs a pre-registered client |
| Slack (https://mcp.slack.com/mcp) | Live (401), no DCR, needs a pre-registered Slack app |
| ElevenLabs (https://api.us.elevenlabs.io/v1/mcp) | In the registry (io.elevenlabs/mcp@1.0.0), 401, no DCR |
| Smartsheet, Wrike, Zendesk, Pipedream | 401 with no DCR found, and no vendor source confirmed |
| Semrush (https://mcp.semrush.com/v1/mcp) | Live (401 + DCR), but the vendor docs I read do not state this URL, so it is unverified |
| BigQuery / Google Cloud remotes (*.googleapis.com/mcp) | Google OAuth without DCR |
| Plaid | Remote is SSE-only (`/mcp/sse`) |
| Zoom, Webex, Pinecone remote guesses | 404 or no answer |
| Terraform, Elasticsearch, Kubernetes, Docker, Grafana local | Docker or binary only, or not an official npm/PyPI package |
| Auth0, Perplexity, Heroku, Contentful, Pinecone, Qdrant, Chroma, Upstash local | Official packages exist (auth0-mcp-server, @perplexity-ai/mcp-server, @heroku/mcp-server, …) but were left out to keep the count near 40; several have a remote already listed |
| Further verified extras (Axiom, Logfire, Statsig, WorkOS, Stytch, Sanity, Resend, Expo, MotherDuck, Gamma, Lucid, Egnyte, Supermetrics, Jina, Browserbase, ClickHouse local, AWS docs local, Sequential Thinking) | Left out for count; ready-to-paste lines are commented at the bottom of new-presets.ts |
