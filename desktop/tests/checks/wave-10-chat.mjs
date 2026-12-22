// wave-10-chat checks (fixes B3, B5, B15, B18): the default export gets the helpers of ui-check.mjs and returns its checks.
export const stub = ``;

const WEEK = Math.floor(Date.now() / 1000) + 5 * 86400;   // a weekly limit that resets in 5 days

// a reply whose Markdown (headings, a list, code) is much taller drawn than as plain text
const MD = "## Plan\n\n" + Array.from({ length: 12 }, (_, i) => "- step " + i + "\n\n  ```ts\n  const x" + i + " = " + i + "\n  ```").join("\n") + "\n\nThe end.";

// the element shown on screen among those that match (a hidden view of the same chat can hold the same ids)
const SHOWN = `const shown = (s) => [...document.querySelectorAll(s)].find((e) => e.offsetParent);`;

export default (h) => [
  { name: "B3: after Make this a track, the same chat in the Chat view shows its new title and the locked autonomy", cfg: { ...h.WS_CFG, tracks: [] }, body: `
    ${SHOWN} ${h.toChat} ${h.chatMenu("track")} await __until(() => __q("#ws-from-chat"));
    // what the core writes into the chat when it becomes the orchestrator
    __chats.c1.track = "c9"; __chats.c1.title = "Ship · lead agent";
    __set(__q("#ws-from-chat-goal"), "Ship it"); await __sleep(20); __q("#ws-from-chat-create").click();
    const opened = await __until(() => !!__q("#ws-title") && !__q("#ws-from-chat"));
    __q('.mtab[data-mode="chat"]').click();
    const locked = await __until(() => !!shown("#chat-auto-locked"));
    const title = (shown("#chat-title") || {}).textContent || "";
    return { ok: opened && locked && title === "Ship · lead agent", detail: JSON.stringify({ opened, locked, title }) };` },
  { name: "B5: a practorum://new draft link that starts the app makes the chat in the project that opens, even when the projects load late",
    cfg: { link: { draft: "Hi" }, projects: [{ name: "demo", repo: "/demo", defaults: {} }], settings: { project: "demo" }, projectsDelay: 400 }, body: `
    const box = await __until(() => (__q("#chat-input") || {}).value === "Hi", 5000);
    const made = __calls.filter((x) => x.cmd === "new_chat").map((x) => x.args.cwd);
    return { ok: box && made.length === 1 && made[0] === "/demo", detail: JSON.stringify({ box, made }) };` },
  { name: "B15: a usage limit that resets days from now says the day in the banner, not only the time", cfg: { chatTail: [{ event: "turn_start" }, { event: "user", text: "build it" },
      { event: "notice", kind: "limit", reset: WEEK, text: "Usage limit reached" }, { event: "turn_done" }] }, body: `
    ${h.toChat} const b = await __until(() => __q('#chat-banner[data-kind="limit"]'));
    const said = b ? b.textContent : "", d = new Date(WEEK * 1000);
    const day = d.toLocaleString([], { month: "short", day: "numeric" }), time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    return { ok: said.includes(day) && said.includes(time), detail: JSON.stringify({ said, day, time }) };`.replaceAll("WEEK", String(WEEK)) },
  { name: "B18a: a chat opens scrolled to the end of its last message, also when what is around the thread or in it is drawn after the first paint", cfg: { chatLines: 40, chatCwd: "/demo", chatLoop: { prompt: "check CI", every: 600, max: 5, runs: 1, next: 9e9 }, chatTail: [{ event: "agent_message", text: MD }, { event: "turn_done" }] }, body: `
    ${h.toChat} await __sleep(800); const th = __q("#chat-thread"), gap = th.scrollHeight - th.scrollTop - th.clientHeight;
    return { ok: gap < 8, detail: JSON.stringify({ gap, height: th.scrollHeight }) };` },
  { name: "B18a: text that grows again before the browser reports the last scroll keeps a chat at its end; a reader who scrolled up stays there", cfg: { chatLines: 40, chatTail: [{ event: "agent_message", text: MD }, { event: "turn_done" }] }, body: `
    ${h.toChat} await __sleep(800); const th = __q("#chat-thread"), rows = th.querySelectorAll(":scope > [data-row]"), row = rows[rows.length - 1];
    const gap = () => Math.round(th.scrollHeight - th.scrollTop - th.clientHeight), grow = () => { const d = document.createElement("div"); d.style.height = "40px"; row.append(d); };
    th.scrollTop = th.scrollHeight; await __sleep(100);
    for (let i = 0; i < 12; i++) await new Promise((r) => requestAnimationFrame(() => { grow(); setTimeout(() => { grow(); r(); }); }));
    await __sleep(200); const end = gap();
    th.scrollTop -= 300; await __sleep(100); const at = th.scrollTop; grow(); await __sleep(200);
    return { ok: end < 8 && th.scrollTop === at && gap() > 300, detail: JSON.stringify({ end, at, now: th.scrollTop, gap: gap() }) };` },
  { name: "the Keychain that Claude's own sign-in keeps open is said once at the first Claude message, and always in Settings › Secrets", cfg: { keychainNote: true }, body: `
    ${h.toChat} const say = async (x) => { __set(__q("#chat-input"), x); await __sleep(20); __key(__q("#chat-input"), "Enter"); await __sleep(200); };
    await say("one"); const first = [...document.querySelectorAll("[data-sonner-toast]")].some((n) => n.textContent.includes("keep your Keychain open"));
    document.querySelectorAll("[data-sonner-toast]").forEach((n) => n.remove()); await say("two");
    const again = [...document.querySelectorAll("[data-sonner-toast]")].some((n) => n.textContent.includes("keep your Keychain open"));
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="secrets"]').click();
    const note = await __until(() => __q("#secrets-keychain-open"));
    return { ok: first && !again && !!note && note.textContent.includes("CLAUDE_CODE_OAUTH_TOKEN"), detail: JSON.stringify({ first, again, note: !!note }) };` },
  { name: "B18a2: a chat at its end stays there when an earlier message grows after it is drawn (Markdown or code that loads late)", cfg: { chatLines: 40 }, body: `
    ${h.toChat} const th = await __until(() => __q("#chat-thread")); await __until(() => th.scrollHeight - th.scrollTop - th.clientHeight < 8);
    // a row in view but not the last: no scroll anchor keeps the end (WebKit has none at all)
    const rows = th.querySelectorAll("[data-row]"), row = rows[rows.length - 2]; row.style.paddingBottom = "60px"; await __sleep(200);
    const gap = th.scrollHeight - th.scrollTop - th.clientHeight;
    return { ok: gap < 8, detail: JSON.stringify({ gap }) };` },
  { name: "B18b: a chat reopens with the model it was last sent with, not the Settings default", cfg: { settings: { chat: { "claude-code": { model: "", effort: "high" } } } }, body: `
    __chats.c1.model = "claude-opus-5-5";   // what send_chat kept in the chat's meta
    ${h.toChat} await __until(() => __q("#chat-model")); const shown = __q("#chat-model").textContent;
    __set(__q("#chat-input"), "x"); await __sleep(20); __key(__q("#chat-input"), "Enter"); await __until(() => __count("send_chat") === 1);
    const sent = (__calls.find((x) => x.cmd === "send_chat") || { args: {} }).args.model;
    return { ok: shown.startsWith("Opus 5.5") && sent === "claude-opus-5-5", detail: JSON.stringify({ shown, sent }) };` },
];
