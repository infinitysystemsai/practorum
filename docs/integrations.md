# Connectors and issue links

MCP connectors and turning issues into briefs. The list of checked connector sources is in [connectors.md](connectors.md).

## Connectors

Connectors are MCP servers the agents can use in runs and chats. Set them up in
**Settings → Connectors**. They are saved in `~/.practorum/connectors.json` (mode 0600):

    {"mcpServers": {
      "github": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github"],
                 "env": {"GITHUB_PERSONAL_ACCESS_TOKEN": {"keychain": true}}},
      "remote": {"type": "http", "url": "https://mcp.example.com/mcp",
                 "headers": {"Authorization": {"keychain": true}}, "disabled": true}
    }}

- A server is a command (`command`, `args`, `env`) or a remote URL (`"type": "http"`, `url`, `headers`).
- Every env and header value is a secret. It lives in the macOS Keychain (service `practorum.connectors`,
  account `<server>/<KEY>`). The file keeps only the names. An older file with plain values is moved
  to the Keychain the first time the app reads it.
- The app shows a saved value as "•••• saved". Replace sets a new one; it never shows the old one.
- Find a connector opens a directory of about 85 known services. Search it or pick a category.
  Where each URL or package was checked is in [docs/connectors.md](connectors.md).
  A card fills the add form; you check it, type any keys, and save. Nothing is saved or run before that.
- Most entries are the vendor's own remote server. Those marked to sign in save `"oauth": true`.
  Local entries run a package with `npx` or `uvx`. A card says "Added" when you already have it.
- The directory can also search the official MCP Registry (`registry.modelcontextprotocol.io`).
  A result fills the form as a remote URL, `npx -y <package>@<version>` (npm) or `uvx <package>` (PyPI).
  Registry entries come from anyone: read the command or URL before you add one. Only https URLs and
  plain package names are shown.
- The switch on each connector turns it off (`"disabled": true`) without removing it.
- Test starts the server (or calls the URL), asks for its tools, and shows how many it has or the error.
  It gives up after 20 seconds.
- Connect signs in to a remote server that uses OAuth. Click Connect and sign in in the browser.
  The app follows the MCP authorization spec: it finds the server's sign-in server from its metadata,
  registers itself as a client, and uses a one-time code with PKCE, `state` and `resource`.
  The browser comes back to `http://127.0.0.1:<random port>/callback`. The app waits 5 minutes at most;
  Cancel stops it. When a new remote server answers 401, its card offers Connect at once.
- A sign-in lives in three Keychain items: `<server>/oauth` (JSON with `expires_at`, `token_endpoint`,
  `client_id`, `resource`, `issuer`), `<server>/oauth/access_token` and `<server>/oauth/refresh_token`.
  Each token has its own item because one item holds about 4000 bytes. The file only gets `"oauth": true`.
- Tokens renew by themselves: the app and automations renew a token that expires within 2 minutes.
  If the sign-in server refuses, the connector is left out and its card says "Sign in again".
- Disconnect deletes the sign-in from the Keychain.
- A server that does not let apps register themselves needs a client id; Connect says so.
- Import from other apps reads the MCP servers set up in other apps on this Mac and lets you pick which
  to copy. It reads `~/Library/Application Support/Claude/claude_desktop_config.json`, `~/.claude.json`,
  `~/.cursor/mcp.json`, `~/Library/Application Support/Code/User/mcp.json` and
  `~/.codeium/windsurf/mcp_config.json`. Those files are never changed. Their values go to the Keychain.
  A name that is taken gets `-2`, `-3`, and so on. Servers that only speak the older SSE transport are left out.
- Each run, chat and automation gets the enabled servers with their values in a temp file only it can
  read, deleted when it ends. The engine takes the header values of the remote servers out of that file before it starts
  anything: the agent CLI gets an address on this computer and a placeholder, and the engine adds the real header
  ([Safety](safety.md#sandbox), "Keys the agent does not hold"). It also renews a sign-in during a long run. A server that is
  a program on this computer still gets its `env` values: one agent CLI reads them from that file; for the other they go in
  its environment, not on its command line.
- With the sandbox's network limited, a remote server is reached only when its host is on your list, as before.

## Issue links

New run → **Start from an issue** takes pasted text or a link. A link to a Linear issue
(`https://linear.app/<team>/issue/ENG-12`), a Jira issue (`<your site>/browse/ABC-7`) or a Slack message
(`https://<ws>.slack.com/archives/<channel>/p<ts>`, a thread's replies included) is fetched with your own key and
becomes the brief; any other link becomes a brief that points at it. `practorum/intake.py` does it:

| Link | API | Key (Settings → Connectors → Issue links) |
|---|---|---|
| Linear | GraphQL `issue(id:)` | a personal API key |
| Jira | REST v2 `issue/<key>` | the site address, your email and an API token; the token goes only to that site |
| Slack | `conversations.replies`, else `conversations.history` | a bot or user token with the channels' history scope |

The keys live in the Keychain (service `practorum.intake`, accounts `linear/api_key`, `jira/site`, `jira/email`,
`jira/api_token`, `slack/token`). The engine reads them with the `security` CLI (the key is in its output, never on
a command line) and sends them only in the request's Authorization header; errors name the service and the HTTP
status, never a key. A missing key is named, with where to add it.
