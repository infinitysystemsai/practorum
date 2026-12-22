// Grok Build as an engine: its own words for the levels, its setup step, and where it is not offered
export default (h) => [
  { name: "Grok Build in a chat: its levels say the sandbox, its models are its own, and computer use stays off with the reason", cfg: { chatEngine: "grok",
      settings: { engine: "grok", chatDefaultSet: true, chat: { grok: { autonomy: "low" } } } }, body: `
    ${h.toChat} await __until(() => __q("#chat-auto")); await __sleep(200); const r = {};
    r.level = __q("#chat-auto").textContent.includes("Edit files");
    __q("#chat-auto").click(); await __until(() => __q('[role="option"]')); const list = [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent).join(" | ");
    r.list = list.includes("Sandbox + reviewWorks in the sandbox; Grok reviews its commands") && list.includes("Edits files, but runs no commands");
    __key(document.activeElement, "Escape"); await __sleep(200);
    __q("#chat-model").click(); await __until(() => document.querySelectorAll(".model-item").length);
    const models = [...document.querySelectorAll(".model-item")].map((x) => x.textContent).join(" | "); r.models = models.includes("Grok 4.7") && !models.includes("Sonnet") && !models.includes("GPT");
    __key(document.activeElement, "Escape"); await __sleep(200);
    __q("#chat-tools").click(); (await __until(() => __q('[data-tool="computer"]'))).click(); await __until(() => __q("#computer-dialog"));
    r.apps = __q("#computer-dialog").textContent.includes("Grok Build cannot use your apps yet.") && __q("#computer-on").matches("[data-disabled], :disabled");
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify({ ...r, list, models }) };` },
  { name: "Grok Build cannot lead a track: New track starts with Claude Code and does not list it", cfg: { ...h.WS_CFG, settings: { engine: "grok" } }, body: `
    __q('.mtab[data-mode="tracks"]').click(); (await __until(() => __q("#ws-add"))).click(); const pick = await __until(() => __q("#ws-engine")); const first = pick.textContent;
    pick.click(); await __until(() => __q('[role="option"]')); const list = [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent).join(" | ");
    return { ok: first.includes("Claude Code") && list.includes("Codex") && !list.includes("Grok"), detail: JSON.stringify({ first, list }) };` },
  { name: "setup: Grok Build is one more agent CLI, its sign-in command is copied, and alone it is enough", cfg: { setup: { ...h.SETUP, grok: { installed: true, signedIn: false } } }, body: `
    navigator.clipboard.writeText = async (t) => { window.__copied = t; };
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q('.setup-item[data-item="grok"]'));
    __click('.setup-item[data-item="grok"] .setup-fix'); await __until(() => window.__copied);
    __cfg.setup = { ...__cfg.setup, grok: { installed: true, signedIn: true } }; __q("#setup-recheck").click();
    const other = await __until(() => __q('.setup-item[data-item="claude"]').textContent.includes("Optional"));
    return { ok: __copied === "grok login" && !!other, detail: JSON.stringify({ copied: window.__copied, other }) };` },
]
