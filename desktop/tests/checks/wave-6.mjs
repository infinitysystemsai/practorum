// Wave 6 checks: the default export gets the helpers of ui-check.mjs and returns this wave's checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for this wave's new commands.
export const stub = `
    case "allow_secret_once": return null;
    case "redact_text": return args.text;
    case "list_run_secrets": return cfg.runSecrets || [];
    case "save_run_secret": return (cfg.runSecrets = [...(cfg.runSecrets || []).filter((x) => x.name !== args.name), { name: args.name, kinds: args.kinds, repos: args.repos, ...(args.hidden ? { hidden: args.hidden } : {}) }]);
    case "permission_defaults": return cfg.permDefaults || (cfg.permDefaults = { default_ask: { on: true, patterns: ["rm -rf", "git push --force", "sudo"] } });
    case "set_permission_default": cfg.permDefaults[args.key].on = args.on; return cfg.permDefaults;
    case "test_permission_rule": return args.command.includes("$(") ? { result: "ask", rule: "", tokens: [], parts: [], why: "cannot be read for sure" }
      : { result: "block", rule: "git push --force", tokens: ["git", "push", "--force"], parts: [{ command: args.command, result: "block", rule: "git push --force", tokens: ["git", "push", "--force"] }] };
    case "read_fallback_models": return { build: "", plan: "", chat: "" };
    case "write_fallback_models": return args.models;
    case "sandbox_settings": return cfg.sbx || { network: "open", hosts: [] };
    case "save_sandbox_settings": if (args.hosts.some((x) => x.includes(" "))) throw "'a b' is not a host name";
      if ([...args.writable, ...args.hidden].includes("/")) throw "/: not the whole disk or the home folder";
      return (cfg.sbx = { network: args.network, hosts: args.hosts.map((x) => x.includes(":") ? x : x + ":443"), writable: args.writable, hidden: args.hidden, docker: args.docker });
    case "list_hooks": return { own: cfg.ownHooks || [], user: { file: "/Users/me/.claude/settings.json", hooks: [{ event: "PostToolUse", matcher: "Bash", command: "prettier -w" }] },
      project: args.repo ? { file: args.repo + "/.claude/settings.json", hooks: [] } : null };
    case "save_hooks": if (args.hooks.some((x) => !x.command.trim())) throw "a hook's command is one line of at most 1000 characters"; return (cfg.ownHooks = args.hooks);
    case "chat_connectors": return cfg.chatConns || (cfg.chatConns = [{ name: "github", on: true }, { name: "fs", on: true }]);
    case "set_chat_connector": cfg.chatConns.find((x) => x.name === args.name).on = args.on; return cfg.chatConns.filter((x) => !x.on).map((x) => x.name);
    case "check_provider": if (!args.provider.models || !args.provider.models.length) throw "add at least one model id"; return args.provider;
    case "delete_run_secret": return (cfg.runSecrets = (cfg.runSecrets || []).filter((x) => x.name !== args.name));`;

// the core's answer to a commit, push or PR the secret scan stops (as secretscan.rs words it: never the value)
const STOP = "secret-scan: possible secret in conf.py:1 (AWS access key). Nothing was committed. Remove it, or go on with a reason.";
// wraps the fake core: `cmd` refuses with STOP until it is called with a reason
const stopOnce = (cmd) => `const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => {
      if (c === ${JSON.stringify(cmd)}) { __calls.push({ cmd: c, args }); if (!(args || {}).allowSecrets) throw ${JSON.stringify(STOP)}; return "Committed abc1234"; }
      return orig(c, args);
    };`;

// the fake core's connectors, live: tool switches and saves change them
const liveConnectors = `window.__srv = { github: { command: "npx", args: ["-y", "gh"], env: {} } };
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => {
      if (c === "read_connectors") return { mcpServers: JSON.parse(JSON.stringify(window.__srv)) };
      if (c === "test_connector") { __calls.push({ cmd: c, args }); return { ok: true, tools: ["create_issue", "list_issues"], error: "", stderr_tail: "" }; }
      if (c === "set_connector_tool") { __calls.push({ cmd: c, args }); const s = window.__srv[args.name]; const off = new Set(s.disabled_tools || []);
        args.enabled ? off.delete(args.tool) : off.add(args.tool); s.disabled_tools = [...off];
        if ((s.pending_tools || []).includes(args.tool)) { s.pending_tools = s.pending_tools.filter((x) => x !== args.tool); s.approved_tools = [...(s.approved_tools || []), args.tool]; }
        return s; }
      if (c === "save_connector") { __calls.push({ cmd: c, args }); window.__srv[args.name] = args.server; return null; }
      return orig(c, args);
    };`;

const CONTEXT = { event: "context", model: "claude-sonnet-5-5", used: 33400, window: 1000000, categories: [
  { name: "System prompt", tokens: 2800, pct: "0.3%", kind: "used" }, { name: "MCP tools", tokens: 7800, pct: "0.8%", kind: "used" },
  { name: "Skills", tokens: 9800, pct: "1.0%", kind: "used" }, { name: "Messages", tokens: 13000, pct: "1.3%", kind: "used" },
  { name: "MCP tools (deferred)", tokens: 145900, pct: "14.6%", kind: "deferred" }, { name: "Free space", tokens: 933600, pct: "93.4%", kind: "free" }],
  tabs: { "MCP Tools": [{ name: "mcp__gh__create_issue", source: "gh", tokens: 1500 }], Skills: [{ name: "release-notes", source: "User", tokens: 20 }] } };

export default (h) => [
  { name: "context window: Break it down asks Claude Code for its /context in a chat with a session", cfg: { chatCwd: "/demo",
      chatTail: [{ event: "usage", input_tokens: 9, output_tokens: 3, context_tokens: 33400, context_window: 1000000 }, { event: "turn_done" }] }, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => { const r = await orig(c, args); if (c === "read_chat" && r && r.meta) r.meta.session_id = "s1"; return r; };
    ${h.toChat}
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="context"]')); __q('[data-tool="context"]').click();
    await __until(() => __q("#context-breakdown")); __q("#context-breakdown").click();
    await __until(() => __calls.some((x) => x.cmd === "chat_tool" && x.args.tool === "context"));
    return { ok: true, detail: "asked" };` },
  { name: "context window: Claude's breakdown by category shows with its MCP and skills tabs", cfg: { axe: true, chatCwd: "/demo",
      chatTail: [{ event: "usage", input_tokens: 9, output_tokens: 3, context_tokens: 33400, context_window: 1000000 }, CONTEXT, { event: "turn_done" }] }, body: `
    ${h.axeScan}
    ${h.toChat}
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="context"]')); __q('[data-tool="context"]').click();
    await __until(() => __q('#context-categories [data-name="Skills"]'));
    const cats = __q("#context-categories").textContent, shows = cats.includes("Messages") && cats.includes("Free space") && cats.includes("deferred");
    __q('#context-tabs [data-tab="MCP Tools"]').click(); await __until(() => __q("#context-rows") && __q("#context-rows").textContent.includes("mcp__gh__create_issue"));
    await scan("context breakdown");
    const noSession = !__q("#context-breakdown");   // the fixture chat has no session yet: nothing to ask
    return { ok: shows && noSession && found.length === 0, detail: JSON.stringify({ cats, noSession, axe: found }) };` },
  { name: "model list: Settings shows a saved retired model as its replacement", cfg: { settings: { chat: { "claude-code": { model: "claude-opus-4-5" } } } }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="chats"]')); __q('[data-tab="chats"]').click();
    const sel = await __until(() => __q("#chat-claude-code-model"));
    const shown = await __until(() => __q("#chat-claude-code-model").textContent.includes("Opus 5.5"));
    return { ok: !!sel && !!shown, detail: JSON.stringify(sel && sel.textContent) };` },
  { name: "model list: a saved retired model runs as its replacement with a note, and the Codex picker lists its known models", cfg: { settings: { chat: { "claude-code": { model: "claude-opus-4-5" } } } }, body: `
    ${h.toChat} await __until(() => __q("#model-upgraded"));
    const note = __q("#model-upgraded").textContent, upgraded = note.includes("Opus 4.5") && note.includes("Opus 5.5") && __q("#chat-model").textContent.startsWith("Opus 5.5");
    const two = [...document.querySelectorAll("#chatlist .run")].find((r) => r.textContent.includes("chat two")); two.click();
    await __until(() => __q("#chat-title") && __q("#chat-title").textContent === "chat two"); __q("#chat-model").click();
    await __until(() => [...document.querySelectorAll('.model-item')].length > 1);
    const items = [...document.querySelectorAll('.model-item')].map((r) => r.textContent);
    const luna = [...document.querySelectorAll('.model-item')].find((r) => r.textContent.startsWith("GPT-6-Luna"));
    return { ok: upgraded && !!luna && !document.querySelector(".model-new") && items.length > 2, detail: JSON.stringify({ note, items }) };` },
  { name: "model source JSON: the form's values show as JSON, an edit there comes back to the form, and a Bedrock source asks for its region", cfg: { axe: true }, body: `
    ${h.axeScan}
    __click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="models"]')); __q('[data-tab="models"]').click();
    await __until(() => __q("#prov-new")); __q("#prov-new").click(); await __until(() => __q("#prov-models"));
    __set(__q("#prov-models"), "qwen/qwen3-coder"); await __sleep(30);
    __q('#prov-mode [data-value="json"]').click(); await __until(() => __q("#prov-json"));
    const j = JSON.parse(__q("#prov-json").value), shown = j.kind === "openrouter" && j.base_url === "https://openrouter.ai/api/v1" && j.models[0] === "qwen/qwen3-coder" && !("key" in j);
    __set(__q("#prov-json"), JSON.stringify({ ...j, name: "My router", models: [] })); await __sleep(30);
    __q('#prov-mode [data-value="form"]').click(); await __until(() => __q("#prov-json-error"));
    const refused = __q("#prov-json-error").textContent.includes("model id") && !!__q("#prov-json");
    __set(__q("#prov-json"), JSON.stringify({ ...j, name: "My router" })); await __sleep(30);
    __q('#prov-mode [data-value="form"]').click(); await __until(() => __q("#prov-name") && __q("#prov-name").value === "My router");
    await scan("json mode");
    __q('.prov-kind[data-kind="bedrock"]').click(); await __until(() => __q("#prov-region"));
    const bedrock = !__q("#prov-url") && !__q("#prov-key") && !!__q("#prov-profile");
    return { ok: shown && refused && bedrock && found.length === 0, detail: JSON.stringify({ shown, refused, bedrock, j, axe: found }) };` },
  { name: "model source key: an Anthropic-compatible source reads its key from an env variable, sends it as X-Api-Key and fills only the sonnet slot", cfg: { axe: true }, body: `
    ${h.axeScan}
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => c === "save_provider" ? (__calls.push({ cmd: c, args }), { providers: [args.provider] }) : orig(c, args);
    __click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="models"]')); __q('[data-tab="models"]').click();
    await __until(() => __q("#prov-new")); __q("#prov-new").click(); await __until(() => __q('.prov-kind[data-kind="anthropic"]'));
    __q('.prov-kind[data-kind="anthropic"]').click(); await __until(() => __q("#prov-auth"));
    __set(__q("#prov-url"), "https://gw.example.test"); __set(__q("#prov-models"), "glm-5"); await __sleep(30);
    __q('#prov-source [data-value="env"]').click(); await __until(() => __q("#prov-source-arg"));
    __set(__q("#prov-source-arg"), "MY_KEY"); await __sleep(30);
    __q('#prov-auth [data-value="x-api-key"]').click(); await __until(() => __q('#prov-auth [data-value="x-api-key"]').getAttribute("aria-pressed") === "true");
    for (const k of ["fable", "opus", "haiku"]) { __q('#prov-slots [data-slot="' + k + '"]').click(); await __until(() => __q('#prov-slots [data-slot="' + k + '"]').getAttribute("aria-checked") === "false"); }
    const noKeyField = !__q("#prov-key"); await scan("key source");
    __q("#prov-save").click(); await __until(() => __count("save_provider") === 1);
    const p = __calls.find((x) => x.cmd === "save_provider").args.provider;
    return { ok: p.key_source === "env:MY_KEY" && p.auth === "x-api-key" && JSON.stringify(p.slots) === '["sonnet"]' && noKeyField && found.length === 0,
             detail: JSON.stringify({ p, noKeyField, axe: found }) };` },
  { name: "model source presets: Vercel AI Gateway fills the kind and base URL for Codex and for Claude Code; Kimi also its model", cfg: { axe: true }, body: `
    ${h.axeScan}
    __click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="models"]')); __q('[data-tab="models"]').click();
    await __until(() => __q("#prov-new")); __q("#prov-new").click(); await __until(() => __q('.prov-preset[data-preset="vercel-codex"]'));
    __q('.prov-preset[data-preset="vercel-codex"]').click(); await __until(() => __q("#prov-url").value === "https://ai-gateway.vercel.sh/v1");
    const codex = __q('.prov-kind[data-kind="openai"]').getAttribute("aria-pressed") === "true" && __q("#prov-name").value === "Vercel AI Gateway";
    await scan("presets");
    __q('.prov-preset[data-preset="vercel-claude"]').click(); await __until(() => __q("#prov-url").value === "https://ai-gateway.vercel.sh");
    const claude = __q('.prov-kind[data-kind="anthropic"]').getAttribute("aria-pressed") === "true";
    __q('.prov-preset[data-preset="kimi"]').click(); await __until(() => __q("#prov-url").value === "https://api.moonshot.ai/anthropic");
    const models = __q("#prov-models").value === "kimi-k3[1m]" && !!__q('[data-slot="fable"]');
    return { ok: codex && claude && models && found.length === 0, detail: JSON.stringify({ codex, claude, models, axe: found }) };` },
  { name: "chat connectors: a chat turns a connector off for itself from its menu", cfg: { chatCwd: "/demo", axe: true }, body: `
    ${h.axeScan}
    ${h.toChat}
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="connectors"]')); __q('[data-tool="connectors"]').click();
    await __until(() => __q('#chat-connectors [data-name="github"] [role="switch"]'));
    const sw = () => __q('#chat-connectors [data-name="github"] [role="switch"]'), onFirst = sw().getAttribute("aria-checked") === "true";
    await scan("chat connectors");
    sw().click(); await __until(() => __count("set_chat_connector") === 1 && sw().getAttribute("aria-checked") === "false");
    const a = __calls.find((x) => x.cmd === "set_chat_connector").args;
    return { ok: onFirst && a.name === "github" && a.on === false && !!a.id && found.length === 0, detail: JSON.stringify({ onFirst, a, axe: found }) };` },
  { name: "connector directory: the table lists one row per preset like the cards, the category filter narrows both, and Name sorts", cfg: { axe: true }, body: `
    ${h.axeScan}
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="connectors"]'); await __until(() => __q("#conn-browse"));
    __q("#conn-browse").click(); await __until(() => document.querySelectorAll(".dir-card").length > 10);
    const cards = document.querySelectorAll(".dir-card").length;
    __q('#dir-view [data-value="table"]').click(); await __until(() => __q("#dir-table"));
    const rows = () => document.querySelectorAll("#dir-table tbody tr").length, all = rows(); await scan("directory table");
    const chip = document.querySelectorAll(".dir-chip")[1]; chip.click(); await __until(() => rows() < all);
    const narrowTable = rows(); __q('#dir-view [data-value="cards"]').click(); await __until(() => __q(".dir-card"));
    const narrowCards = document.querySelectorAll(".dir-card").length; __q('#dir-view [data-value="table"]').click(); await __until(() => __q("#dir-table"));
    const first = () => __q("#dir-table tbody tr td").textContent;
    const a1 = first(); __q('#dir-table th[data-key="name"] button').click(); await __until(() => first() !== a1);
    const sorted = __q('#dir-table th[data-key="name"]').getAttribute("aria-sort") === "descending";
    return { ok: cards === all && narrowTable === narrowCards && narrowTable > 0 && sorted && found.length === 0,
             detail: JSON.stringify({ cards, all, narrowTable, narrowCards, sorted, axe: found }) };` },
  { name: "connector detail: clicking a connector opens its transport, command, test and tools, with Edit", cfg: { axe: true }, body: `
    ${h.axeScan}
    ${liveConnectors}
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="connectors"]'); await __until(() => __q('[data-name="github"] .conn-open'));
    __q('[data-name="github"] .conn-open').click(); await __until(() => __q("#conn-detail-test"));
    const d = __q("#conn-detail").textContent, shows = d.includes("Command") && d.includes("npx -y gh") && d.includes("Test the connector");
    __q("#conn-detail-test").click(); await __until(() => __q('#conn-detail .tool-row[data-tool="list_issues"]'));
    const listed = __q("#conn-detail").textContent.includes("2 tools"); await scan("connector detail");
    __q("#conn-detail-edit").click(); await __until(() => __q("#conn-name") && __q("#conn-name").value === "github");
    return { ok: shows && listed && found.length === 0, detail: JSON.stringify({ shows, listed, d: d.slice(0, 200), axe: found }) };` },
  { name: "sign-in error: a failed sign-in shows its step and cause on the connector, with Retry and Copy details", cfg: { axe: true }, body: `
    ${h.axeScan}
    ${liveConnectors}
    navigator.clipboard.writeText = async (t) => { window.__clip = t; };
    window.__srv.linear = { type: "http", url: "https://mcp.linear.app/mcp", auth: "none",
      oauth_error: { step: "token", status: 400, message: "the sign-in server refused the code: HTTP 400: invalid_grant", at: 1 } };
    const o2 = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => { if (c === "connect_connector") { __calls.push({ cmd: c, args }); delete window.__srv.linear.oauth_error; return null; } return o2(c, args); };
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="connectors"]'); await __until(() => __q('[data-name="linear"] .oauth-error'));
    const panel = __q('[data-name="linear"] .oauth-error').textContent, says = panel.includes("token") && panel.includes("invalid_grant") && panel.includes("400");
    await scan("sign-in error");
    __q('[data-name="linear"] .oauth-copy').click(); await __until(() => window.__clip);
    const clip = JSON.parse(window.__clip);
    __q('[data-name="linear"] .oauth-retry').click(); await __until(() => __count("connect_connector") === 1 && !__q('[data-name="linear"] .oauth-error'));
    return { ok: says && clip.connector === "linear" && clip.step === "token" && clip.status === 400 && found.length === 0, detail: JSON.stringify({ panel, clip, axe: found }) };` },
  { name: "connector review: a new tool arrives turned off with a banner, and turning it on ends the review", cfg: { axe: true }, body: `
    ${h.axeScan}
    ${liveConnectors}
    window.__srv.github = { command: "npx", args: ["gh"], approved_tools: ["list_issues"], pending_tools: ["delete_repo"], disabled_tools: ["delete_repo"] };
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="connectors"]'); await __until(() => __q('[data-name="github"] .conn-review'));
    const says = __q('[data-name="github"] .conn-review').textContent.includes("1 new tool"); await scan("review banner");
    __q('[data-name="github"] .conn-review button').click(); await __until(() => __q('#conn-detail .tool-row[data-tool="delete_repo"] .tool-new'));
    const sw = __q('#conn-detail .tool-row[data-tool="delete_repo"] [role="switch"]'), offFirst = sw.getAttribute("aria-checked") === "false";
    // only Codex can be held to the reviewed list: the sheet must not promise it for Claude Code
    const honest = __q("#conn-detail").textContent.includes("Before that test, Codex keeps to the tools you reviewed, but Claude Code can already use the new one.");
    sw.click(); await __until(() => !__q('#conn-detail .tool-new') && !__q('[data-name="github"] .conn-review'));
    const a = __calls.find((x) => x.cmd === "set_connector_tool").args;
    return { ok: says && offFirst && honest && a.tool === "delete_repo" && a.enabled === true && found.length === 0, detail: JSON.stringify({ says, offFirst, honest, a, axe: found }) };` },
  { name: "connector tools: a tool is turned off from the connector's tool list, and an SSE server is saved as such", cfg: { axe: true }, body: `
    ${h.axeScan}
    ${liveConnectors}
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="connectors"]'); await __until(() => __q('[data-name="github"] .conn-test'));
    __q('[data-name="github"] .conn-test').click(); await __until(() => __q('[data-name="github"] .conn-tools'));
    __q('[data-name="github"] .conn-tools').click(); await __until(() => __q('#conn-detail .tool-row[data-tool="create_issue"] [role="switch"]'));
    const sw = () => __q('#conn-detail .tool-row[data-tool="create_issue"] [role="switch"]');
    const onFirst = sw().getAttribute("aria-checked") === "true"; await scan("connector tools");
    sw().click(); await __until(() => __count("set_connector_tool") === 1 && sw().getAttribute("aria-checked") === "false");
    const a = __calls.find((x) => x.cmd === "set_connector_tool").args;
    __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#conn-detail"));
    __q("#conn-new").click(); await __until(() => __q("#conn-name"));
    [...document.querySelectorAll(".conn-kind")].find((b) => b.textContent === "Remote URL").click(); await __until(() => __q("#conn-transport"));
    __q('#conn-transport [data-value="sse"]').click(); await __until(() => __q('#conn-transport [data-value="sse"]').getAttribute("aria-pressed") === "true"); __set(__q("#conn-name"), "old"); __set(__q("#conn-url"), "https://old.test/sse");
    await __sleep(50); __q("#conn-add").click(); await __until(() => __count("save_connector") === 1);
    const saved = __calls.find((x) => x.cmd === "save_connector").args.server;
    return { ok: onFirst && a.name === "github" && a.tool === "create_issue" && a.enabled === false && saved.type === "sse" && saved.url === "https://old.test/sse" && found.length === 0,
             detail: JSON.stringify({ onFirst, a, saved, axe: found }) };` },
  { name: "hooks: the CLI's own hooks show read only, and a hook of the app's is added, saved and removed", cfg: { axe: true }, body: `
    ${h.axeScan}
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="permissions"]')); __q('[data-tab="permissions"]').click();
    await __until(() => __q("#hooks-user .hook-row"));
    const user = __q("#hooks-user").textContent, readOnly = !__q("#hooks-user input") && user.includes("prettier -w") && user.includes("PostToolUse") && user.includes("Bash");
    const project = __q("#hooks-project").textContent.includes("/demo/.claude/settings.json");
    __q("#hook-add").click(); await __until(() => __q(".own-hook .hook-command"));
    __q("#hooks-save").click(); await __until(() => __q("#hooks-error")); const refused = __q("#hooks-error").textContent.includes("command");
    __set(__q(".own-hook .hook-matcher"), "Bash"); __set(__q(".own-hook .hook-command"), "audit-bash"); await __until(() => !__q("#hooks-error"));
    await scan("hooks"); __q("#hooks-save").click(); await __until(() => __q("#hooks-save").disabled);
    const a = __calls.filter((x) => x.cmd === "save_hooks").map((x) => x.args.hooks).pop();
    __q(".own-hook .hook-remove").click(); await __until(() => !__q(".own-hook")); __q("#hooks-save").click(); await __until(() => __q("#hooks-save").disabled);
    const b = __calls.filter((x) => x.cmd === "save_hooks").map((x) => x.args.hooks).pop();
    return { ok: readOnly && project && refused && JSON.stringify(a) === '[{"event":"PreToolUse","matcher":"Bash","command":"audit-bash"}]' && b.length === 0 && found.length === 0,
             detail: JSON.stringify({ readOnly, project, refused, a, b, axe: found }) };` },
  { name: "sandbox folders: an extra writable and a protected folder are saved, the whole disk is refused", cfg: { sbx: { network: "open", hosts: [], writable: ["/Users/me/cache"], hidden: [] } }, body: `
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="general"]'); await __until(() => __q("#sbx-writable") && __q("#sbx-writable").value);
    const loaded = __q("#sbx-writable").value === "/Users/me/cache";
    __set(__q("#sbx-hidden"), "/"); await __until(() => !__q("#sbx-save").disabled); __q("#sbx-save").click(); await __until(() => __q("#sbx-error"));
    const refused = __q("#sbx-error").textContent.includes("not the whole disk");
    __set(__q("#sbx-hidden"), "/Users/me/private"); __set(__q("#sbx-writable"), "/Users/me/cache\\n/Volumes/data/out");
    await __until(() => !__q("#sbx-save").disabled && !__q("#sbx-error")); __q("#sbx-save").click(); await __until(() => __q("#sbx-save").disabled);
    const a = __calls.filter((x) => x.cmd === "save_sandbox_settings").map((x) => x.args).pop();
    return { ok: loaded && refused && JSON.stringify(a.writable) === '["/Users/me/cache","/Volumes/data/out"]' && JSON.stringify(a.hidden) === '["/Users/me/private"]',
             detail: JSON.stringify({ loaded, refused, a }) };` },
  { name: "sandbox network: limited with extra hosts is saved, a bad host shows the refusal", cfg: { axe: true }, body: `
    ${h.axeScan}
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="general"]'); await __until(() => __q("#sbx-network"));
    const openFirst = __q('#sbx-network [data-value="open"]').getAttribute("aria-pressed") === "true" && __q("#sbx-save").disabled && __sw("#sbx-docker") === "false";
    __click("#sbx-docker");
    __q('#sbx-network [data-value="limited"]').click(); __set(__q("#sbx-hosts"), "a b"); await __until(() => !__q("#sbx-save").disabled);
    __q("#sbx-save").click(); await __until(() => __q("#sbx-error"));
    const refused = __q("#sbx-error").textContent.includes("not a host name");
    __set(__q("#sbx-hosts"), "registry.npmjs.org\\n\\n"); await __until(() => !__q("#sbx-save").disabled); await scan("sandbox settings");
    __q("#sbx-save").click(); await __until(() => __q("#sbx-hosts").value === "registry.npmjs.org:443" && !__q("#sbx-error"));
    const a = __calls.filter((x) => x.cmd === "save_sandbox_settings").map((x) => x.args).pop();
    return { ok: openFirst && refused && a.docker === true && __sw("#sbx-docker") === "true" && a.network === "limited" && JSON.stringify(a.hosts) === '["registry.npmjs.org"]' && __q("#sbx-save").disabled && found.length === 0,
             detail: JSON.stringify({ openFirst, refused, a, axe: found }) };` },
  { name: "secret scan: a commit it stops shows where, asks for a reason, and goes on only with one", cfg: { chatCwd: "/demo", axe: true, diff: h.DIFF }, body: `
    ${h.axeScan}
    ${stopOnce("git_commit")}
    ${h.toChat} __q("#chat-changes").click(); await __until(() => __q("#commit-message"));
    __set(__q("#commit-message"), "wip"); await __until(() => !__q("#git-commit").disabled); __q("#git-commit").click();
    await __until(() => __q("#secret-go")); const dlg = __q("#secret-stop");
    const shows = !!dlg && dlg.textContent.includes("conf.py:1") && dlg.textContent.includes("AWS access key") && !dlg.textContent.includes("secret-scan:");
    const offFirst = __q("#secret-go").disabled;
    await scan("secret stop"); const clean = { ok: found.length === 0, detail: found.join(" ; ") };
    __set(__q("#secret-reason"), "a test key from the docs"); await __until(() => !__q("#secret-go").disabled);
    __q("#secret-go").click(); await __until(() => __count("git_commit") === 2 && !__q("#secret-stop"));
    const calls = __calls.filter((x) => x.cmd === "git_commit").map((x) => x.args);
    return { ok: shows && offFirst && !calls[0].allowSecrets && calls[1].allowSecrets === "a test key from the docs" && calls[1].message === "wip" && clean.ok,
             detail: JSON.stringify({ shows, offFirst, calls, axe: clean.detail }) };` },
  { name: "secret scan: a retry that fails for another reason closes the stop instead of showing its old findings", cfg: { chatCwd: "/demo", diff: h.DIFF, ...h.REVIEW_CFG,
      fix: { exists: true, branch: "export", remote: "origin", url: "/tmp/r.git", target: "export", files: [{ status: "M", path: "app.py" }], diff: h.DIFF, truncated: false, ahead: 0 } }, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => {
      if (c === "git_commit" || c === "pr_fix_push") { __calls.push({ cmd: c, args }); throw (args || {}).allowSecrets ? "push refused: the remote is gone" : ${JSON.stringify(STOP)}; }
      return orig(c, args);
    };
    ${h.toChat} __q("#chat-changes").click(); await __until(() => __q("#commit-message"));
    __set(__q("#commit-message"), "wip"); await __until(() => !__q("#git-commit").disabled); __q("#git-commit").click();
    await __until(() => __q("#secret-go")); __set(__q("#secret-reason"), "fixture"); await __until(() => !__q("#secret-go").disabled);
    __q("#secret-go").click(); await __until(() => __count("git_commit") === 2);
    const sheet = await __until(() => !__q("#secret-stop"), 2000).catch(() => false);
    __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#changes-sheet"));
    ${h.openPr} await __until(() => __q("#pr-fix-push"));
    __q("#fix-review").click(); await __until(() => __q("#fix-push")); __q("#fix-push").click(); await __until(() => __q("#fix-push-confirm"));
    __q("#fix-push-confirm").click(); await __until(() => __q("#secret-stop"));
    __set(__q("#secret-reason"), "fixture"); await __until(() => !__q("#secret-go").disabled); __q("#secret-go").click();
    await __until(() => __count("pr_fix_push") === 2);
    const pr = await __until(() => !__q("#secret-stop"), 2000).catch(() => false);
    return { ok: !!sheet && !!pr, detail: JSON.stringify({ sheet, pr }) };` },
  { name: "secret scan: Cancel on the stop sends nothing more", cfg: { chatCwd: "/demo" }, body: `
    ${stopOnce("git_pr")}
    ${h.toChat} __q("#chat-changes").click(); await __until(() => __q("#git-pr"));
    __q("#git-pr").click(); await __until(() => __q("#secret-stop"));
    __q("#secret-cancel").click(); await __until(() => !__q("#secret-stop"));
    return { ok: __count("git_pr") === 1, detail: String(__count("git_pr")) };` },
  { name: "secret scan: a fix push it stops goes on with the reason and what the confirm showed", cfg: { ...h.REVIEW_CFG, fix: { exists: true, branch: "export", remote: "origin", url: "/tmp/r.git", target: "export", files: [{ status: "M", path: "app.py" }], diff: h.DIFF, truncated: false, ahead: 0 } }, body: `
    ${stopOnce("pr_fix_push")}
    ${h.openPr} await __until(() => __q("#pr-fix-push"));
    __q("#fix-review").click(); await __until(() => __q("#fix-push")); __q("#fix-push").click(); await __until(() => __q("#fix-push-confirm"));
    __q("#fix-push-confirm").click(); await __until(() => __q("#secret-stop"));
    __set(__q("#secret-reason"), "fixture"); await __until(() => !__q("#secret-go").disabled); __q("#secret-go").click();
    await __until(() => __count("pr_fix_push") === 2);
    const a = __calls.filter((x) => x.cmd === "pr_fix_push")[1].args;
    return { ok: a.allowSecrets === "fixture" && a.branch === "export" && a.url === "/tmp/r.git", detail: JSON.stringify(a) };` },
  { name: "secret scan: a run it stopped says where and lets the user allow the next commit once with a reason", cfg: { runStatus: "failed",
      logTail: [{ event: "secret_found", feature: "f1", attempt: 1, hits: [{ file: "conf.py", line: 1, rule: "aws-access-key", name: "AWS access key", length: 20 }] },
                { event: "run_failed", reason: "f1 failed after 1 attempts: worker error: possible secret in conf.py:1 (AWS access key)" }] }, body: `
    ${h.runA}
    const bar = await __until(() => __q("#secret-bar"));
    const says = !!bar && bar.textContent.includes("conf.py:1") && bar.textContent.includes("AWS access key");
    __q("#secret-allow").click(); await __until(() => __q("#secret-reason"));
    __set(__q("#secret-reason"), "not a real key"); await __until(() => !__q("#secret-go").disabled); __q("#secret-go").click();
    await __until(() => __count("allow_secret_once") === 1);
    const a = __calls.find((x) => x.cmd === "allow_secret_once").args;
    return { ok: says && a.space === "/demo/.practorum/run-a" && a.reason === "not a real key" && a.feature === "f1" && a.hits[0].file === "conf.py" && a.hits[0].rule === "aws-access-key",
             detail: JSON.stringify({ says, a }) };` },
  { name: "run: a tool that refused the certificate of a hidden secret's host is said once, with what to do", cfg: { runStatus: "done",
      logTail: [...[1, 2].map(() => ({ event: "hidden_secret", name: "PAY_KEY", host: "api.stripe.com", status: "refused" })),
                { event: "hidden_secret", name: "PAY_KEY", host: "api.stripe.com", status: "used", times: 3 }] }, body: `
    ${h.runA}
    const bar = await __until(() => __q("#hidden-refused")), want = "A tool did not accept Practorum's certificate for api.stripe.com, so it got no key. Turn off “Hide from the agent” for PAY_KEY, or use another tool.";
    return { ok: bar.textContent === want, detail: bar.textContent };` },
  { name: "redaction: Copy as Markdown copies the chat only after the core took its secrets out", cfg: { chatCwd: "/demo" }, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => c === "redact_text" ? (__calls.push({ cmd: c, args }), args.text.replace("hi", "[redacted]")) : orig(c, args);
    ${h.toChat} const got = []; navigator.clipboard.writeText = async (t) => { got.push(t); };
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="copy"]')); __q('[data-tool="copy"]').click(); await __until(() => __q('[data-tool="copy-markdown"]')); __q('[data-tool="copy-markdown"]').click();
    await __until(() => got.length === 1);
    return { ok: __count("redact_text") === 1 && got[0].includes("**You:**\\n\\n[redacted]") && !got[0].includes("**You:**\\n\\nhi"), detail: JSON.stringify(got) };` },
  { name: "secret scan: an attachment it stops keeps the message, and goes with the same files once the user gives a reason", cfg: { pick: ["/tmp/notes.txt"] }, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => {
      if (c === "send_chat" && !(args || {}).allowSecrets) { __calls.push({ cmd: c, args }); throw "secret-scan: possible secret in notes.txt:2 (GitHub token). Nothing was attached. Remove it, or go on with a reason."; }
      return orig(c, args);
    };
    ${h.toChat} __q("#chat-attach").click(); await __until(() => __q("#chat-chips .attachment"));
    ${h.say("look at this")} await __until(() => __q("#secret-go"));
    const kept = __q("#chat-chips .attachment") && __q("#secret-what").textContent.includes("notes.txt:2");
    __set(__q("#secret-reason"), "a revoked token"); await __until(() => !__q("#secret-go").disabled); __q("#secret-go").click();
    await __until(() => __count("send_chat") === 2);
    const [a, b] = __calls.filter((x) => x.cmd === "send_chat").map((x) => x.args);
    return { ok: !!kept && !a.allowSecrets && b.allowSecrets === "a revoked token" && b.message === "look at this" && JSON.stringify(b.attachments) === '["/tmp/notes.txt"]',
             detail: JSON.stringify({ kept: !!kept, a, b }) };` },
  { name: "run secrets: one is saved with its runs and projects, listed without its value, and deleted after a confirm", cfg: { axe: true, projects: [{ name: "demo", repo: "/demo", defaults: {} }] }, body: `
    ${h.axeScan}
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="secrets"]'); await __until(() => __q("#run-secrets"));
    __q("#run-secret-add").click(); await __until(() => __q("#run-secret-name"));
    __set(__q("#run-secret-name"), "QA_TOKEN"); __set(__q("#run-secret-value"), "s3cr3t-value");
    __q('#run-secret-form [data-kind="qa"]').click(); __q('#run-secret-form [data-repo="/demo"]').click();
    await __until(() => !__q("#run-secret-save").disabled); await scan("run secret form");
    __q("#run-secret-save").click(); await __until(() => __q('.run-secret-row[data-name="QA_TOKEN"]'));
    const a = __calls.find((x) => x.cmd === "save_run_secret").args, row = __q('.run-secret-row[data-name="QA_TOKEN"]').textContent;
    const shown = row.includes("QA") && row.includes("demo") && !document.body.textContent.includes("s3cr3t-value");
    __q('.run-secret-row[data-name="QA_TOKEN"] .run-secret-delete').click(); await __until(() => [...document.querySelectorAll("button")].find((b) => b.textContent === "Delete"));
    [...document.querySelectorAll("button")].find((b) => b.textContent === "Delete").click(); await __until(() => !__q('.run-secret-row[data-name="QA_TOKEN"]'));
    return { ok: a.name === "QA_TOKEN" && a.value === "s3cr3t-value" && JSON.stringify(a.kinds) === '["qa"]' && JSON.stringify(a.repos) === '["/demo"]' && shown
               && __count("delete_run_secret") === 1 && found.length === 0, detail: JSON.stringify({ a, shown, axe: found }) };` },
  { name: "run secrets: one is hidden from the agent with its hosts and header, and the switch turns that off again", cfg: { axe: true, projects: [] }, body: `
    ${h.axeScan}
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="secrets"]'); await __until(() => __q("#run-secrets"));
    __q("#run-secret-add").click(); await __until(() => __q("#run-secret-name"));
    __set(__q("#run-secret-name"), "PAY_KEY"); __set(__q("#run-secret-value"), "sk_test_made_up_0123456789abcdef");
    __q('#run-secret-form [data-kind="build"]').click(); __q('#run-secret-form [data-repo="*"]').click();
    const off = !__q("#run-secret-hosts"); __q("#run-secret-hide").click(); await __until(() => __q("#run-secret-hosts"));
    const needs = __q("#run-secret-save").disabled; __set(__q("#run-secret-hosts"), "api.stripe.com, files.stripe.com");
    await __until(() => !__q("#run-secret-save").disabled); await scan("hidden run secret form");
    __q("#run-secret-save").click(); await __until(() => __q('.run-secret-row[data-name="PAY_KEY"]'));
    const row = __q('.run-secret-row[data-name="PAY_KEY"]'), shown = row.textContent.includes("Hidden from the agent") && row.textContent.includes("api.stripe.com");
    [...row.querySelectorAll("button")].find((b) => b.textContent === "Edit").click(); await __until(() => __q("#run-secret-hosts"));
    const kept = __q("#run-secret-hosts").value === "api.stripe.com, files.stripe.com" && __q("#run-secret-header").value === "Authorization";
    __q("#run-secret-hide").click(); await __until(() => !__q("#run-secret-hosts")); __q("#run-secret-save").click(); await __until(() => __count("save_run_secret") === 2);
    const [a, b] = __calls.filter((x) => x.cmd === "save_run_secret").map((x) => x.args);
    return { ok: off && needs && shown && kept && JSON.stringify(a.hidden) === '{"hosts":["api.stripe.com","files.stripe.com"],"header":"Authorization"}' && b.hidden === null && b.value === null && found.length === 0,
             detail: JSON.stringify({ off, needs, shown, kept, a, b, axe: found }) };` },
  { name: "permissions: the built-in ask list shows greyed under the rules, and its switch turns it off", cfg: {}, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="permissions"]')); __q('[data-tab="permissions"]').click();
    const box = await __until(() => __q('#perm-defaults [data-default="default_ask"]'));
    const listed = box.textContent.includes("rm -rf") && box.textContent.includes("git push --force");
    box.querySelector('[role="switch"]').click(); await __until(() => __count("set_permission_default") === 1);
    const a = __calls.find((x) => x.cmd === "set_permission_default").args;
    __q("#perm-project").click(); await __until(() => !__q("#perm-defaults"));
    return { ok: listed && a.key === "default_ask" && a.on === false, detail: JSON.stringify({ listed, a }) };` },
  { name: "approval card: Allow once, Deny, Allow for this chat and Always allow… in that order, the rule only under the last, and 1 allows once", cfg: { chatRunning: true, chatTail: [
      { event: "question", kind: "permission", id: "q-k1", tool: "Bash", text: "Allow Bash?", input: { command: "npm run build" }, risk: "runs shell", pattern: "npm run *", subject: "npm run build" }] }, body: `
    ${h.toChat} const c = await __until(() => __q('.question-card[data-id="q-k1"]'));
    const order = [...c.querySelectorAll("[aria-keyshortcuts]")].map((b) => b.textContent).join("|"), hidden = !c.querySelector(".q-pattern");
    c.querySelector(".q-always").click(); const shown = !!(await __until(() => c.querySelector(".q-pattern")));
    c.querySelector(".q-allow").focus(); __key(c.querySelector(".q-allow"), "1"); await __until(() => __count("answer_question") === 1);
    const a = __calls.find((x) => x.cmd === "answer_question").args;
    return { ok: order === "Allow once|Deny|Allow for this chat|Always allow…" && hidden && shown && a.text === "allow" && __count("add_permission_rule") === 0,
             detail: JSON.stringify({ order, hidden, shown, a }) };` },
  { name: "permissions: the test box names the winning rule with its tokens, and invalid JSON in JSON mode disables Save", cfg: { axe: true }, body: `
    ${h.axeScan}
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="permissions"]')); __q('[data-tab="permissions"]').click();
    await __until(() => __q("#perm-test"));
    __set(__q("#perm-test"), "git push --force origin"); __q("#perm-test-run").click();
    const res = await __until(() => __q("#perm-test-result"));
    const said = res.textContent.includes("Block") && res.textContent.includes("git push --force") && res.querySelectorAll(".perm-token").length === 3;
    const a = __calls.find((x) => x.cmd === "test_permission_rule").args;
    __q("#perm-mode-json").click(); const ta = await __until(() => __q("#perm-json"));
    const shows = JSON.parse(ta.value).hasOwnProperty("block");
    __set(ta, "{ not json"); await __until(() => __q("#perm-json-error")); const off = __q("#perm-save").disabled;
    await scan("rules json mode");
    __set(__q("#perm-json"), '{"allow": ["npm test"], "ask": [], "block": ["curl"]}'); await __until(() => !__q("#perm-save").disabled);
    __q("#perm-save").click(); await __until(() => __count("write_permissions") === 1);
    const w = __calls.find((x) => x.cmd === "write_permissions").args;
    return { ok: said && a.command === "git push --force origin" && a.repo === "" && shows && off && JSON.stringify(w.allow) === '["npm test"]' && JSON.stringify(w.block) === '["curl"]' && found.length === 0,
             detail: JSON.stringify({ said, a, shows, off, w, axe: found }) };` },
  { name: "permissions: JSON mode shows the rules of the scope on screen, also when they load late or the scope changes, and Save writes those", cfg: {}, body: `
    const orig = __TAURI__.core.invoke; let release = null;
    __TAURI__.core.invoke = async (c, args) => {
      if (c === "read_permissions" && !args.repo && !release) { await new Promise((r) => (release = r)); }
      return orig(c, args);
    };
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="permissions"]')); __q('[data-tab="permissions"]').click();
    await __until(() => __q("#perm-mode-json") && release); __q("#perm-mode-json").click(); await __until(() => __q("#perm-json"));
    const waitOff = __q("#perm-save").disabled; release();
    const late = await __until(() => JSON.parse(__q("#perm-json").value).block.includes("curl"), 3000);
    __q("#perm-project").click();
    const proj = await __until(() => { const o = JSON.parse(__q("#perm-json").value); return o.allow.includes("git push") && !o.block.length && !__q("#perm-save").disabled; }, 3000);
    __q("#perm-save").click(); await __until(() => __count("write_permissions") === 1);
    const w = __calls.find((x) => x.cmd === "write_permissions").args;
    return { ok: waitOff && !!late && !!proj && w.repo === "/demo" && JSON.stringify(w.allow) === '["git push"]' && JSON.stringify(w.block) === "[]",
             detail: JSON.stringify({ waitOff, late: !!late, proj: !!proj, json: __q("#perm-json").value, w }) };` },
  { name: "models: the Claude effort slider goes from Low to Max, starts on High, and no model shows a cost", cfg: {}, body: `
    ${h.toChat} __q("#chat-model").click(); const th = await __until(() => __q('#model-effort input[type="range"]'));
    const items = [...document.querySelectorAll(".model-item")].map((x) => x.textContent);
    const start = __q(".model-effort-name").textContent; __key(th, "End"); const max = await __until(() => __q(".model-effort-name").textContent === "Max");
    __key(th, "Home"); const low = await __until(() => __q(".model-effort-name").textContent === "Low");
    return { ok: start === "High" && !!max && !!low && th.max === "4" && !items.some((x) => x.includes("$")) && __q("#chat-model").textContent.includes("Low effort"),
             detail: JSON.stringify({ start, items, button: __q("#chat-model").textContent }) };` },
  { name: "models: fallback models for Claude are saved per role from Model sources", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="models"]')); __q('[data-tab="models"]').click();
    await __until(() => __q("#fallback-chat"));
    __set(__q("#fallback-chat"), "claude-sonnet-5-5"); await __until(() => __q("#fallback-chat").value === "claude-sonnet-5-5");
    __q("#fallback-save").click(); await __until(() => __count("write_fallback_models") === 1);
    const a = __calls.find((x) => x.cmd === "write_fallback_models").args.models;
    return { ok: a.chat === "claude-sonnet-5-5" && a.build === "" && a.plan === "", detail: JSON.stringify(a) };` },
  { name: "models: a tested source lists the models it found as checkboxes with a search, and ticking one fills its models", cfg: { providers: [
      { id: "router", name: "Router", kind: "openrouter", base_url: "https://openrouter.ai/api/v1", models: ["m1"] }] }, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => c === "test_provider" ? { ok: true, detail: "3 models available", error: "", models: ["m1", "qwen/qwen3-coder", "llama-big"] } : orig(c, args);
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="models"]')); __q('[data-tab="models"]').click();
    await __until(() => __q(".prov-row .prov-test")); __q(".prov-row .prov-test").click(); await __until(() => __q(".prov-test-result").textContent.includes("3 models"));
    __q('.prov-row [aria-label="Actions for Router"]').click(); await __until(() => [...document.querySelectorAll('[role="menuitem"]')].find((m) => m.textContent === "Edit"));
    [...document.querySelectorAll('[role="menuitem"]')].find((m) => m.textContent === "Edit").click(); await __until(() => __q("#prov-pick"));
    __set(__q("#prov-pick-search"), "qwen"); await __until(() => __q("#prov-pick").querySelectorAll("input[type=checkbox]").length === 1);
    __q('#prov-pick [data-model="qwen/qwen3-coder"]').click(); await __until(() => __q("#prov-models").value.includes("qwen/qwen3-coder"));
    return { ok: __q("#prov-models").value === "m1\\nqwen/qwen3-coder", detail: JSON.stringify(__q("#prov-models").value) };` },
  { name: "connectors: a connector with auth expired shows the banner on the Runs page and Sign in again calls connect", cfg: {}, body: `
    const orig = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (c, args) => {
      if (c === "read_connectors") return { mcpServers: { linear: { type: "http", url: "https://mcp.linear.test", auth: "expired" }, off: { type: "http", url: "https://x.test", auth: "expired", disabled: true } } };
      if (c === "connect_connector") { __calls.push({ cmd: c, args }); return null; }
      return orig(c, args);
    };
    practorum.setRepo("/demo"); __q('.mtab[data-mode="runs"]') && __q('.mtab[data-mode="runs"]').click();
    dispatchEvent(new Event("focus"));   // the app comes to the front: the banner reads the connectors again
    const b = await __until(() => __q("#connector-banner"));
    const says = b.textContent.includes("linear") && !b.textContent.includes("off");
    __q("#connector-banner-signin").click(); await __until(() => __count("connect_connector") === 1);
    const a = __calls.find((x) => x.cmd === "connect_connector").args;
    __q('#connector-banner [aria-label="Dismiss"]').click(); await __until(() => !__q("#connector-banner"));
    return { ok: says && a.name === "linear", detail: JSON.stringify({ says, a }) };` },
];
