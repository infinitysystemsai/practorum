// audit-ui checks (the 2026-12-14 audit's UI findings): the default export gets the helpers of ui-check.mjs and
// returns its checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { argsOf, argsText } from "../../ui/src/lib/connectors.ts";

export const stub = ``;

const SRC = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "ui", "src");
const read = (f) => fs.readFileSync(path.join(SRC, f), "utf8");
// the fake core refuses one command, the rest as before
const FAIL = (cmd, err) => `{ const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === ${JSON.stringify(cmd)}) { __calls.push({ cmd: c, args: a }); throw ${JSON.stringify(err)}; } return orig(c, a); }; }`;
// a keydown an input method is composing with: isComposing (Chrome), or keyCode 229 after compositionend (WebKit)
const IME = `const ime = (el, how) => { const e = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, isComposing: how === "composing" });
  if (how === "229") Object.defineProperty(e, "keyCode", { value: 229 }); el.dispatchEvent(e); };`;

export default (h) => [
  { name: "UI-05: Enter that picks an input method's candidate sends nothing, in the chat box and the side chat; a plain Enter still sends", cfg: {}, body: `
    ${h.toChat} ${IME}
    __set(__q("#chat-input"), "日本語"); await __sleep(30);
    ime(__q("#chat-input"), "composing"); ime(__q("#chat-input"), "229"); await __sleep(200);
    const held = __count("send_chat") === 0 && __q("#chat-input").value === "日本語";
    __key(__q("#chat-input"), "Enter"); const sent = await __until(() => __count("send_chat") === 1);
    __q("#chat-side").click(); await __until(() => __q("#side-chat textarea"));
    __set(__q("#side-chat textarea"), "質問"); await __sleep(30); ime(__q("#side-chat textarea"), "229"); await __sleep(200);
    const side = __count("side_chat") === 0;
    return { ok: held && sent && side, detail: JSON.stringify({ held, sent, side, calls: __calls.filter((c) => /send_chat|side_chat/.test(c.cmd)).length }) };` },

  { name: "UI-09: Esc on a running run asks first and stops on the second Esc; an Esc a find bar took stops nothing; the Stop button asks too", cfg: { runStatus: "running" }, body: `
    ${h.runA}
    const esc = (cancel) => { const e = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }); if (cancel) e.preventDefault(); document.body.dispatchEvent(e); };
    esc(true); await __sleep(150); const taken = __count("stop_run") === 0;
    esc(); await __sleep(150); const asked = __count("stop_run") === 0 && (__q("#stop") || {}).textContent.includes("Stop the run?");
    esc(); const stopped = await __until(() => __count("stop_run") === 1);
    await __sleep(3200);   // the question lapses
    __q("#stop").click(); await __sleep(150); const button = __count("stop_run") === 1;
    __q("#stop").click(); const buttonStops = await __until(() => __count("stop_run") === 2);
    return { ok: taken && asked && stopped && button && buttonStops, detail: JSON.stringify({ taken, asked, stopped, button, buttonStops }) };` },

  { name: "UI-09: with Ask before stopping off, one Esc stops the run, and a refused stop_run says why", cfg: { runStatus: "running", settings: { confirmStop: false } }, body: `
    ${h.runA} ${FAIL("stop_run", "permission denied")}
    __key(document.body, "Escape"); const once = await __until(() => __count("stop_run") === 1);
    const told = await __until(() => ${h.toast("permission denied")});
    return { ok: once && told, detail: JSON.stringify({ once, told }) };` },

  { name: "UI-03: a reply that breaks the Markdown parser shows one line in its place; the chat, its other messages and the window keep working", cfg: {
      chatTail: [{ event: "agent_message", text: ">".repeat(40000) + " x" }, { event: "agent_message", text: "after the bad one" }, { event: "turn_done" }] }, body: `
    ${h.toChat}
    const line = await __until(() => !!__q("#chat-thread .contained-error"));
    const rest = [...document.querySelectorAll("#chat-thread .msg")].some((m) => m.textContent.includes("after the bad one"));
    __set(__q("#chat-input"), "still works"); await __sleep(20); __key(__q("#chat-input"), "Enter");
    const sends = await __until(() => __count("send_chat") === 1);
    return { ok: line && rest && sends && !__q("#error-page"), detail: JSON.stringify({ line, rest, sends, page: !!__q("#error-page") }) };` },

  { name: "UI-03: a chat that cannot render at all shows a line in its place, alone or in a tile; another chat, the list and the window keep working", cfg: {}, body: `
    // a chat whose meta title is not text makes its header throw while rendering (a malformed record from disk)
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { const r = await orig(c, a);
      return c === "read_chat" && a.id === "c1" ? { ...r, meta: { ...r.meta, title: { bad: 1 } } } : r; }; }
    ${h.toChat}
    const line = await __until(() => !!__q("#main-view .contained-error"));
    document.querySelectorAll("#chatlist .run")[1].click(); const other = await __until(() => __q("#chat-title")?.textContent === "chat two");
    document.querySelectorAll("#chatlist .run")[0].dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true }));
    const tiled = await __until(() => !!__q("#chat-tiles .contained-error") && !!__q('#chat-tiles .chat-tile[data-chat="c2"]'));
    return { ok: line && other && tiled && !__q("#error-page") && !!__q("#chatlist"), detail: JSON.stringify({ line, other, tiled, page: !!__q("#error-page") }) };` },

  { name: "UI-15: plan feedback stays in its box when Plan again fails, and the box closes once it is sent", cfg: { runStatus: "awaiting" }, body: `
    ${h.runA} ${FAIL("revise_run", "the engine could not start")}
    __q("#request-changes").click(); await __until(() => __q("#revise-text"));
    __set(__q("#revise-text"), "split the export feature"); await __sleep(30); __q("#revise-send").click();
    await __until(() => __count("revise_run") === 1); await __sleep(200);
    const kept = (__q("#revise-text") || {}).value === "split the export feature";
    return { ok: kept, detail: JSON.stringify({ kept, calls: __count("revise_run") }) };` },

  { name: "UI-22: connector arguments with a space or a quote come back from the form as they were saved", node: () => {
    const cases = [["-y", "@modelcontextprotocol/server-filesystem", "/Users/me/Library/Application Support/Notes"], ['a"b', "c\\d", "", "it's"], []];
    const bad = cases.filter((a) => JSON.stringify(argsOf(argsText(a))) !== JSON.stringify(a));
    const typed = JSON.stringify(argsOf(`-y  @x/y ~/code 'a b' "c \\"d\\"" e\\ f`));
    const form = read("views/settings-view.tsx"), used = form.includes("argsText(s.args || [])") && form.includes("args: argsOf(args)");   // the form both ways
    const ok = used && !bad.length && typed === JSON.stringify(["-y", "@x/y", "~/code", "a b", 'c "d"', "e f"]) && argsText(cases[0]).includes('"/Users/me/Library/Application Support/Notes"');
    return { ok, detail: JSON.stringify({ used, bad, typed, line: argsText(cases[0]) }) }; } },

  { name: "UI-29: the inline-math test is linear on a long line and still tells TeX from prices and $VARS", node: () => {
    const m = /const INLINE_MATH = (\/.*\/)\n/.exec(read("components/markdown.tsx"));
    const re = new RegExp(m[1].slice(1, -1));
    const line = "run $HOME/build " + "{a_b} ".repeat(32000), t0 = performance.now(); re.test(line); const ms = performance.now() - t0;
    const yes = ["$x_1$", "$a^2$ ok", "$HOME/x_y$", "$a$b_c$"], no = ["$5 and $10", "price $5_off$", "$ x_1$", "a $b\nc_d$", "$$x$$"];
    const ok = ms < 50 && yes.every((s) => re.test(s)) && no.every((s) => !re.test(s));
    return { ok, detail: JSON.stringify({ ms: Math.round(ms), wrong: [...yes.filter((s) => !re.test(s)), ...no.filter((s) => re.test(s))] }) }; } },

  { name: "UI-27: the New run dialog keeps its fields (plan approval turned off) when settings change while it is open; opening it again starts from the defaults", cfg: {}, body: `
    practorum.setRepo("/demo"); await __sleep(200);
    __q("#new").click(); await __until(() => __q("#run-approve"));
    __q("#run-approve").click(); await __until(() => __sw("#run-approve") === "false");
    // another window saves settings (or ⌘+ saves the zoom): the app takes the new object
    const s = JSON.parse(localStorage.getItem("practorum.settings") || "{}"); s.zoom = 1.1; localStorage.setItem("practorum.settings", JSON.stringify(s));
    dispatchEvent(new StorageEvent("storage", { key: "practorum.settings" })); await __sleep(300);
    const kept = __sw("#run-approve") === "false";
    __q("#cancel").click(); await __until(() => !__q("#run-approve"));
    __q("#new").click(); await __until(() => __q("#run-approve")); await __sleep(100);
    const reset = __sw("#run-approve") === "true";
    return { ok: kept && reset, detail: JSON.stringify({ kept, reset }) };` },

  { name: "UI-28: a run a track starts skips the user tests when Settings turns them off", cfg: { settings: { skipUserTests: true },
      wsRequests: [{ ws: "w1", id: "r-000000000031", tool: "start_run", text: "Add it", title: "Add it", repo: "/demo", name: "W", approvePlan: true }] }, body: `
    await __until(() => __count("start_run") === 1, 5000);
    const o = (__calls.find((x) => x.cmd === "start_run") || { args: {} }).args.options || {};
    return { ok: o.skipUserTests === true, detail: JSON.stringify(o) };` },

  { name: "UI-04: a chat left while its turn runs sends its queued message when the turn ends and says the reply is ready", cfg: { turnStart: true, turnMs: 1500 }, body: `
    ${h.toChat} ${h.say("one")} await __sleep(300); ${h.say("two")} await __until(() => __q("#chat-queued .queued"));
    __on["notification-open"]({ payload: { chat: "c2" } }); await __until(() => (__q("#chat-title") || {}).textContent === "chat two");
    const sent = await __until(() => __calls.filter((x) => x.cmd === "send_chat").length === 2, 5000);
    const second = (__calls.filter((x) => x.cmd === "send_chat")[1] || { args: {} }).args;
    const told = await __until(() => __notes.some((n) => n.startsWith("Chat reply ready")), 3000);
    return { ok: sent && second.id === "c1" && second.message === "two" && told, detail: JSON.stringify({ sent, second: [second.id, second.message], notes: __notes }) };` },

  { name: "UI-12: a queued message whose send fails stays first in a held queue (not in the box) and the next one waits", cfg: { turnStart: true, turnMs: 700 }, body: `
    ${h.toChat} ${h.say("one")} await __sleep(200); ${h.say("two")} await __sleep(50); ${h.say("three")} await __until(() => document.querySelectorAll("#chat-queued .queued").length === 2);
    ${FAIL("send_chat", "network down")}
    await __until(() => __count("send_chat") === 2, 4000); await __sleep(1200);
    const texts = [...document.querySelectorAll("#chat-queued .queued")].map((x) => x.textContent);
    const held = (__q("#chat-queued") || {}).textContent.includes("paused");
    return { ok: __count("send_chat") === 2 && texts.join() === "two,three" && held && __q("#chat-input").value === "",
             detail: JSON.stringify({ sends: __count("send_chat"), texts, held, box: __q("#chat-input").value }) };` },

  { name: "UI-12: a turn that ends while a queued message is being edited sends nothing until the edit is saved, then the edited text", cfg: { turnStart: true, turnMs: 900 }, body: `
    ${h.toChat} ${h.say("one")} await __sleep(200); ${h.say("two")} await __until(() => __q("#chat-queued .queued"));
    __q('#chat-queued [aria-label="Edit message"]').click(); await __until(() => __q('#chat-queued textarea'));
    __set(__q("#chat-queued textarea"), "two, edited"); await __sleep(1800);
    const waited = __count("send_chat") === 1;
    __key(__q("#chat-queued textarea"), "Enter"); await __until(() => __count("send_chat") === 2);
    const last = __calls.filter((x) => x.cmd === "send_chat").pop().args.message;
    return { ok: waited && last === "two, edited", detail: JSON.stringify({ waited, last }) };` },

  { name: "UI-30: words the recognizer sends after Send do not come back into the emptied box", cfg: { speech: true }, body: `
    ${h.toChat} __q("#chat-mic").click(); await __until(() => __q("#chat-input").value.includes("hello there"));
    // WebKit's last result comes after stop, not inside it
    { const r = window.__rec, st = r.stop.bind(r); r.stop = () => setTimeout(st, 50); }
    __key(__q("#chat-input"), "Enter"); await __until(() => __count("send_chat") === 1); await __sleep(300);
    const box = __q("#chat-input").value;
    return { ok: box === "" && __calls.find((x) => x.cmd === "send_chat").args.message.startsWith("hello there"), detail: JSON.stringify({ box }) };` },

  { name: "UI-31: a delete that fails leaves the chat open and says why", cfg: {}, body: `
    ${h.toChat} ${FAIL("delete_chat", "disk is read-only")}
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="delete"]')); __q('[data-tool="delete"]').click();
    await __until(() => __q("#chat-delete [data-slot=alert-dialog-action], #chat-delete button.destructive, #chat-delete-confirm") || __q("#chat-delete"));
    const confirm = [...document.querySelectorAll("#chat-delete button")].find((b) => b.textContent.trim() === "Delete"); confirm.click();
    const told = await __until(() => ${h.toast("disk is read-only")});
    return { ok: told && (__q("#chat-title") || {}).textContent === "chat one", detail: JSON.stringify({ told, title: (__q("#chat-title") || {}).textContent }) };` },

  { name: "UI-31: a second /btw while the side chat answers waits in its box instead of being dropped", cfg: {}, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => c === "read_side" ? { records: [{ event: "user", text: "first" }], running: true } : orig(c, a); }
    ${h.toChat} ${h.say("/btw first")} await __until(() => __count("side_chat") === 1);
    ${h.say("/btw second")} await __until(() => __q("#side-input") && __q("#side-input").value === "second");
    const told = await __until(() => ${h.toast("still answering")});
    return { ok: told && __count("side_chat") === 1, detail: JSON.stringify({ told, asks: __count("side_chat") }) };` },

  { name: "UI-31: saving an HTML file keeps its rendered view", cfg: { files: ["site/index.html"] }, body: `
    ${h.runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="site/index.html"]') || __q("#files-list button"));
    __set(__q("#files-filter"), "index"); await __until(() => __q('#files-list [data-path="site/index.html"]'));
    __q('#files-list [data-path="site/index.html"]').click(); await __until(() => __q("#preview-html"));
    __q("#files-edit").click(); await __until(() => __q("#files-editor"));
    __set(__q("#files-editor"), "<h1>new</h1>"); await __sleep(30); __key(__q("#files-editor"), "s", true);
    await __until(() => __count("write_file") === 1);
    const rendered = await __until(() => !__q("#files-editor") && !!__q("#preview-html"));
    return { ok: rendered, detail: JSON.stringify({ rendered, text: !!__q("#preview .preview-text") }) };` },

  { name: "UI-06: a conversation comment that fails stays in its box; a double click on Comment posts it once", cfg: { ...h.REVIEW_CFG, pr: h.PR_TALK }, body: `
    ${FAIL("pr_comment_act", "gh: not signed in")}
    ${h.openPr} __set(__q("#conv-comment"), "ship it"); await __until(() => !__q("#conv-send").disabled);
    __q("#conv-send").click(); await __until(() => __count("pr_comment_act") === 1); await __sleep(200);
    const kept = __q("#conv-comment").value === "ship it";
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === "pr_comment_act") { __calls.push({ cmd: c, args: a }); await __sleep(300); return null; } return orig(c, a); }; }
    __q("#conv-send").click(); __q("#conv-send").click(); await __until(() => __q("#conv-comment").value === "", 2000); await __sleep(400);
    const posts = __calls.filter((x) => x.cmd === "pr_comment_act" && x.args.action === "comment").length;
    return { ok: kept && posts === 2, detail: JSON.stringify({ kept, posts }) };` },

  { name: "UI-08: pending line comments, the review body and the comment draft come back after Fix with agent and another PR", cfg: h.REVIEW_CFG, body: `
    // pr_view answers the same PR for any number: which one is shown is the number it was asked for
    const viewed = () => __calls.filter((x) => x.cmd === "pr_view").pop()?.args.number;
    ${h.openPr} __set(__q("#review-body"), "looks close"); __set(__q("#conv-comment"), "half a comment"); await __sleep(30);
    ${h.prTab("files")} ${h.lineNote(2, "return 3 instead")}
    await __until(() => document.querySelectorAll(".pending-line").length === 1);
    __q("#pr-fix").click(); await __until(() => __count("send_chat") === 1 && __q('.mtab[data-mode="chat"]').getAttribute("aria-pressed") === "true");
    __q('.mtab[data-mode="reviews"]').click(); await __until(() => __q(".pr-row"));
    await __until(() => __q('.pr-row[data-number="13"]')); __q('.pr-row[data-number="13"]').click(); await __until(() => viewed() === 13 && __q("#review-body"));
    const other = !__q(".pending-line") && __q("#review-body").value === "";
    __q('.pr-row[data-number="12"]').click(); await __until(() => viewed() === 12 && __q("#review-body") && __q(".pending-line"));
    const back = document.querySelectorAll(".pending-line").length === 1 && __q("#review-body").value === "looks close" && __q("#conv-comment").value === "half a comment";
    __q("#review-comment").click(); await __until(() => __count("pr_review") === 1); await __sleep(300);
    const sent = !__q(".pending-line") && __q("#review-body").value === "";
    return { ok: other && back && sent, detail: JSON.stringify({ other, back, sent }) };` },

  { name: "UI-20: a late PR list answer for the tab left does not replace the rows of the tab picked after it", cfg: h.REVIEW_CFG, body: `
    ${h.toReviews}
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === "pr_list" && a.filter === "all") await __sleep(600); return orig(c, a); }; }
    __q('[data-list="all"]').click(); await __sleep(50); __q('[data-list="mine"]').click();
    await __until(() => document.querySelectorAll(".pr-row").length === 1); await __sleep(900);
    const rows = [...document.querySelectorAll(".pr-row")].map((r) => r.dataset.number);
    return { ok: rows.join() === "13", detail: JSON.stringify(rows) };` },

  { name: "UI-21: QA keeps running across a tab change: the button stays busy and a second agent is not started", cfg: h.REVIEW_CFG, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === "pr_qa") await __sleep(800); return orig(c, a); }; }
    ${h.openPr} ${h.prTab("qa")} __q("#qa-run").click(); await __until(() => __q("#qa-dialog")); __q("#qa-confirm").click();
    await __until(() => __q("#qa-run").disabled); ${h.prTab("conversation")} ${h.prTab("qa")}
    const busy = __q("#qa-run").disabled;
    const done = await __until(() => !!__q("#qa-steps"), 3000);
    return { ok: busy && done && __count("pr_qa") === 1, detail: JSON.stringify({ busy, done, calls: __count("pr_qa") }) };` },

  { name: "UI-35: Use for fix keeps the comment picked when a new one arrives above it", cfg: { ...h.REVIEW_CFG, pr: h.PR_TALK }, body: `
    ${h.openPr} const pick = () => [...document.querySelectorAll(".pr-comment")].find((c) => c.textContent.includes("their note")).querySelector(".pick-comment");
    pick().click(); await __sleep(50);
    __cfg.pr = { ...__cfg.pr, thread: [{ author: "eve", body: "first!", time: "2026-12-10T09:00:00Z", kind: "comment", id: "IC_0" }, ...__cfg.pr.thread] };
    __q("#conv-comment") && (__set(__q("#conv-comment"), "x"), await __sleep(20)); __q("#conv-send").click();
    await __until(() => document.querySelectorAll(".pr-comment").length === 5);
    const still = pick().checked, others = [...document.querySelectorAll(".pick-comment")].filter((x) => x.checked).length;
    return { ok: still && others === 1, detail: JSON.stringify({ still, others }) };` },

  { name: "UI-02: an unsaved edit in a chat's file tab is still there after Settings and the Runs page", cfg: { chatCwd: "/demo", files: ["a.ts", "b.ts"] }, body: `
    const tab = (id) => __q('#side-panel .pane-tab[data-tab="' + id + '"]');
    ${h.toChat} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="a.ts"]'));
    __q('#files-list [data-path="a.ts"]').dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await __until(() => tab("file:/demo:a.ts") && __q("#side-panel .file-tab:not([hidden]) #files-edit"));
    __q("#side-panel .file-tab:not([hidden]) #files-edit").click(); __set(await __until(() => __q("#files-editor")), "edited a\\n");
    await __until(() => (__q("#preview-path") || {}).textContent === "● a.ts");
    __q('.mtab[data-mode="settings"]').click(); await __sleep(300); __q('.mtab[data-mode="runs"]').click(); await __sleep(300);
    const stillThere = [...document.querySelectorAll("#side-panel .file-tab textarea")].some((x) => x.value === "edited a\\n");   // mounted, hidden
    __q('.mtab[data-mode="chat"]').click(); await __until(() => tab("file:/demo:a.ts"));
    tab("file:/demo:a.ts").querySelector("button").click();
    const back = await __until(() => __q("#side-panel .file-tab:not([hidden]) #files-editor")?.value === "edited a\\n");
    return { ok: stillThere && back && !__calls.some((x) => x.cmd === "write_file"), detail: JSON.stringify({ stillThere, back }) };` },

  { name: "UI-11: the permission card that takes the place of one just allowed ignores the second click of a double click", cfg: { chatRunning: true, chatTail: h.PERM_Q }, body: `
    ${h.toChat} await __until(() => __q(".question-card .q-allow"));
    __q(".q-allow").click(); await __until(() => __count("answer_question") === 1 && __q('.question-card[data-id="q-a2"]'));
    __q('.question-card[data-id="q-a2"] .q-allow').click(); await __sleep(100);
    const guarded = __count("answer_question") === 1;
    await __sleep(600); __q('.question-card[data-id="q-a2"] .q-allow').click();
    const later = await __until(() => __count("answer_question") === 2);
    return { ok: guarded && later, detail: JSON.stringify({ guarded, later, answers: __calls.filter((x) => x.cmd === "answer_question").map((x) => x.args.id) }) };` },

  { name: "UI-16: a failed chat list read keeps the list and every tile, says so and offers Retry", cfg: { storage: { "practorum.chatTiles": JSON.stringify({ layout: 2, ids: ["c1", "c2"] }) } }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __until(() => document.querySelectorAll("#chat-tiles .chat-tile").length === 2);
    ${FAIL("list_chats", "the core is restarting")}
    __q('.mtab[data-mode="runs"]').click(); await __sleep(100); __q('.mtab[data-mode="chat"]').click();
    const said = await __until(() => (__q("#list-error") || {}).textContent?.includes("the core is restarting"));
    await __sleep(300);
    const tiles = JSON.parse(localStorage.getItem("practorum.chatTiles")).ids.join(), rows = document.querySelectorAll("#chatlist .run").length;
    return { ok: said && tiles === "c1,c2" && rows === 2 && document.querySelectorAll("#chat-tiles .chat-tile").length === 2, detail: JSON.stringify({ said, tiles, rows }) };` },

  { name: "UI-16: a run that cannot be read says why with Retry, instead of a blank page", cfg: {}, body: `
    ${FAIL("read_run", "permission denied")}
    practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-a");
    const said = await __until(() => (__q("#run-error") || {}).textContent?.includes("permission denied"));
    return { ok: said && !!__q("#run-error button"), detail: JSON.stringify({ said }) };` },

  { name: "UI-17: with the storage full, opening chats, tiles and runs still works", cfg: {}, body: `
    Storage.prototype.setItem = function () { throw new DOMException("full", "QuotaExceededError"); };
    ${h.toChat} document.querySelectorAll("#chatlist .run")[1].click(); await __until(() => __q("#chat-title")?.textContent === "chat two");
    document.querySelectorAll("#chatlist .run")[0].dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true }));
    const tiled = await __until(() => document.querySelectorAll("#chat-tiles .chat-tile").length === 2);
    ${h.runA} const run = await __until(() => !!__q("#run-title"));
    return { ok: tiled && run && !__q("#error-page"), detail: JSON.stringify({ tiled, run, page: !!__q("#error-page") }) };` },

  { name: "UI-17: deleting a chat removes what was kept for it (draft, queue)", cfg: { storage: { "practorum.kept:c1:text": JSON.stringify("draft"), "practorum.kept:c1:queue": "[]", "practorum.kept:c2:text": JSON.stringify("other") } }, body: `
    ${h.toChat} __q("#chat-tools").click(); await __until(() => __q('[data-tool="delete"]')); __q('[data-tool="delete"]').click();
    await __until(() => [...document.querySelectorAll("button")].some((b) => b.textContent.trim() === "Delete" && b.closest('[role="dialog"]')));
    [...document.querySelectorAll('[role="dialog"] button')].find((b) => b.textContent.trim() === "Delete").click();
    await __until(() => __count("delete_chat") === 1); await __sleep(200);
    const left = Object.keys(localStorage).filter((k) => k.startsWith("practorum.kept:"));
    return { ok: left.join() === "practorum.kept:c2:text", detail: JSON.stringify(left) };` },

  { name: "UI-18: a link the app may not open says so with Copy link; a relative link opens the file in the Files panel", cfg: { chatCwd: "/demo",
      chatTail: [{ event: "agent_message", text: "Open [the dev server](http://192.168.1.5:5173) or [the readme](README.md)." }, { event: "turn_done" }] }, body: `
    __TAURI__.opener.openUrl = async (u) => { window.__opened.push(u); if (u.startsWith("http://192.")) throw "url not allowed"; };
    ${h.toChat} const link = (t) => [...document.querySelectorAll("#chat-thread a")].find((a) => a.textContent === t);
    await __until(() => link("the dev server")); link("the dev server").click();
    const told = await __until(() => ${h.toast("cannot open this link")});
    link("the readme").click();
    const file = await __until(() => __q('#side-panel .pane-tab[data-tab="file:/demo:README.md"]'));
    return { ok: told && !!file && !__opened.includes("README.md"), detail: JSON.stringify({ told, file: !!file, opened: __opened }) };` },

  { name: "UI-25: a slow services read for the project left does not land under the next one, and Save is off until a read lands", cfg: { projects: h.PROJECTS }, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => {
      if (c === "read_services") { __calls.push({ cmd: c, args: a }); if (a.repo === "/demo") { await __sleep(600); return [{ name: "demo-svc", start: "a", health: "", stop: "" }]; }
        if (a.repo === "/api") return [{ name: "api-svc", start: "b", health: "", stop: "" }]; throw "no such folder"; }
      return orig(c, a); }; }
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="services"]')); __q('[data-tab="services"]').click();
    await __until(() => __q("#svc-save")); practorum.setRepo("/api");
    await __until(() => __q(".svc-name")?.value === "api-svc"); await __sleep(900);
    const shown = [...document.querySelectorAll(".svc-name")].map((x) => x.value).join();
    practorum.setRepo("/gone"); await __sleep(300);
    const off = __q("#svc-save").disabled;
    return { ok: shown === "api-svc" && off, detail: JSON.stringify({ shown, off }) };` },

  { name: "UI-26: removing a connector asks first, naming it; Cancel keeps it", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="connectors"]')); __q('[data-tab="connectors"]').click();
    await __until(() => __q('[data-name="github"]'));
    const remove = async () => { __q('[aria-label="Actions for github"]').click(); const it = await __until(() => [...document.querySelectorAll('[role="menuitem"]')].find((m) => m.textContent === "Remove")); it.click(); };
    await remove(); const asked = await __until(() => __q("#conn-remove")?.textContent.includes("github"));
    [...document.querySelectorAll("#conn-remove button")].find((b) => b.textContent === "Cancel").click(); await __sleep(200);
    const kept = __count("remove_connector") === 0;
    await remove(); await __until(() => __q("#conn-remove-yes")); __q("#conn-remove-yes").click();
    const removed = await __until(() => __count("remove_connector") === 1);
    return { ok: asked && kept && removed, detail: JSON.stringify({ asked, kept, removed }) };` },

  { name: "UI-35: Stats says 1 turn and Longest: 1 day; the PR dialog says when the branches could not be read", cfg: { stats: { ...h.STATS, turns: 1,
      days: [{ day: new Date().toISOString().slice(0, 10), runs: 1, turns: 0 }] }, chatCwd: "/demo", diff: h.DIFF }, body: `
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stat-chats .stat-note"));
    const turns = __q("#stat-chats .stat-note").textContent, longest = (__q("#stats-longest-streak") || {}).textContent;
    ${FAIL("git_pr_bases", "not a git repository")}
    ${h.toChat} __q("#chat-changes").click(); await __until(() => __q("#git-pr-more"));
    __q("#git-pr-more").click(); await __until(() => __q("#git-pr-stack")); __q("#git-pr-stack").click();
    const said = await __until(() => (__q("#pr-base") || {}).textContent?.includes("Could not read the branches"));
    return { ok: turns === "1 turn" && longest === "Longest: 1 day" && said, detail: JSON.stringify({ turns, longest, said }) };` },

  { name: "UI-14: typing a line comment in a diff draws only the comment box again, not the diff", cfg: { ...h.REVIEW_CFG, renders: true }, body: `
    ${h.openPr} ${h.prTab("files")} await __until(() => __q("#diff-view .comment-line"));
    __q("#diff-view .comment-line").click(); const box = await __until(() => __q("#diff-view textarea"));
    await __sleep(500);   // the diff's late paint (highlighting) is not what this counts
    const first = __q("#diff-view .diff-row"), r0 = __renders;
    for (let i = 1; i <= 10; i++) { __set(box, "abcdefghij".slice(0, i)); await __sleep(30); }
    const drawn = __renders - r0;   // components drawn for ten keys: the box and its buttons, about 4 a key (the whole diff: over 10)
    __q(".save-comment").click(); const saved = await __until(() => __q("#diff-view .diff-note")?.textContent.includes("abcdefghij"));
    return { ok: drawn <= 70 && __q("#diff-view .diff-row") === first && saved, detail: JSON.stringify({ drawn, saved }) };` },

  { name: "UI-34: All sessions draws a page of rows and filters as one types", cfg: { sessions: Array.from({ length: 700 }, (_, i) => ({ kind: "chat", id: "c" + i, title: "chat " + i, status: "idle", project: "", engine: "codex", updated: 1000 + i, costUsd: null })) }, body: `
    __q('.mtab[data-mode="sessions"]').click(); await __until(() => __q(".session-row"));
    const page = document.querySelectorAll(".session-row").length, more = !!__q("#sessions-more");
    __q("#sessions-more").click(); await __until(() => document.querySelectorAll(".session-row").length === 600);
    __set(__q("#sessions-search"), "chat 69"); const hit = await __until(() => document.querySelectorAll(".session-row").length === 11);
    return { ok: page === 300 && more && hit, detail: JSON.stringify({ page, more, hit, n: document.querySelectorAll(".session-row").length }) };` },

  { name: "UI-13: typing while a long reply streams does not parse the reply again on each key", cfg: { chatRunning: true,
      chatLiveTail: ("Here is **some** text with `code` and a [link](https://example.com) in it.\n\n- one item\n- another item\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n").repeat(900) + "still writing" }, body: `
    ${h.toChat} await __until(() => __q(".live-tail table")); await __sleep(500);
    const lt = __longTasks, t0 = performance.now();
    for (let i = 1; i <= 8; i++) { __set(__q("#chat-input"), "x".repeat(i)); await new Promise((r) => requestAnimationFrame(() => setTimeout(r))); }
    const ms = performance.now() - t0, blocked = __longTasks - lt;
    return { ok: blocked < 150, detail: JSON.stringify({ ms: Math.round(ms), blocked: Math.round(blocked) }) };` },

  // ---------- round 3 (the review of the fixes) ----------
  { name: "UI-R1: each chat view keeps one watch of its own: a chat shown again does not watch twice, and leaving it ends its watch", cfg: { push: true }, body: `
    ${h.toChat} await __until(() => __count("watch_chat") >= 1);
    __q('.mtab[data-mode="settings"]').click(); await __sleep(150); ${h.toChat} await __sleep(300);
    (await __until(() => __q('#chatlist [data-key="chat:c2"] .run'))).click(); await __until(() => (__q("#chat-title") || {}).textContent === "chat two"); await __sleep(200);
    const of = (cmd, k) => __calls.filter((x) => x.cmd === cmd && (x.args.id || x.args.target) === k).length;
    return { ok: of("watch_chat", "c1") === 1 && of("unwatch", "c1") === 1 && of("watch_chat", "c2") === 1, detail: JSON.stringify({ c1: [of("watch_chat", "c1"), of("unwatch", "c1")], c2: of("watch_chat", "c2") }) };` },

  { name: "UI-R2: a queued message the secret scan stops stays first in the held queue on Cancel; Send now asks again and a reason sends it once", cfg: { turnStart: true, turnMs: 700 }, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => {
      if (c === "send_chat" && a.message === "two" && !a.allowSecrets) { __calls.push({ cmd: c, args: a }); throw "secret-scan: notes.txt:2 (GitHub token)"; } return orig(c, a); }; }
    ${h.toChat} ${h.say("one")} await __sleep(200); ${h.say("two")} await __until(() => __q("#chat-queued .queued"));
    const asked = await __until(() => __q("#secret-stop"), 5000);
    __q("#secret-cancel").click(); await __until(() => !__q("#secret-stop")); await __sleep(300);
    const kept = [...document.querySelectorAll("#chat-queued .queued")].map((x) => x.textContent).join() === "two";
    const held = ((__q("#chat-queued") || {}).textContent || "").includes("paused");
    __q("#chat-queued .send-now").click(); await __until(() => __q("#secret-stop"));
    __set(__q("#secret-reason"), "a test token"); await __sleep(20); __q("#secret-go").click();
    const sent = await __until(() => __calls.some((x) => x.cmd === "send_chat" && x.args.message === "two" && x.args.allowSecrets === "a test token"));
    const gone = await __until(() => !__q("#chat-queued .queued")); await __sleep(1500);
    const twos = __calls.filter((x) => x.cmd === "send_chat" && x.args.message === "two").length;   // refused twice, then sent once
    return { ok: !!asked && kept && held && sent && gone && twos === 3, detail: JSON.stringify({ asked: !!asked, kept, held, sent, gone, twos }) };` },

  { name: "UI-R9: a chat left while its queued message is going out sends it once, from the view it was sent in", cfg: { turnStart: true, turnMs: 700 }, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === "send_chat" && a.message === "two") { window.__out = 1; await __sleep(1000); } return orig(c, a); }; }
    ${h.toChat} ${h.say("one")} await __sleep(200); ${h.say("two")} await __until(() => __q("#chat-queued .queued"));
    await __until(() => window.__out, 5000);
    __on["notification-open"]({ payload: { chat: "c2" } }); await __until(() => (__q("#chat-title") || {}).textContent === "chat two");
    await __sleep(3500);
    const twos = __calls.filter((x) => x.cmd === "send_chat" && x.args.message === "two").length, left = JSON.parse(localStorage.getItem("practorum.kept:c1:queue") || "[]").length;
    return { ok: twos === 1 && left === 0, detail: JSON.stringify({ twos, left }) };` },

  { name: "UI-R3: a line comment being written keeps its text when context above it is expanded (its row moves) and through Split and back",
    cfg: { ...h.REVIEW_CFG, diff: "diff --git a/app.py b/app.py\nindex 1..2 100644\n--- a/app.py\n+++ b/app.py\n@@ -5,3 +5,3 @@\n a\n-b\n+c\n d\n" }, body: `
    ${h.openPr} ${h.prTab("files")} await __until(() => __q("#diff-view .comment-line"));
    __q("#diff-view .comment-line").click(); __set(await __until(() => __q("#diff-view textarea")), "half a thought"); await __sleep(30);
    const rows = document.querySelectorAll("#diff-view .diff-row").length;
    __q('#diff-view .diff-expand[data-dir="all"]').click(); await __until(() => document.querySelectorAll("#diff-view .diff-row").length > rows);
    const expanded = (__q("#diff-view textarea") || {}).value;
    __q('#diff-view [data-layout="split"]').click(); await __sleep(150);
    __q('#diff-view [data-layout="unified"]').click(); await __sleep(150); const back = (__q("#diff-view textarea") || {}).value;
    return { ok: expanded === "half a thought" && back === "half a thought", detail: JSON.stringify({ expanded, back }) };` },

  { name: "UI-R10: line comments staged in a PR's Files tab are still there after another tab and another PR", cfg: h.REVIEW_CFG, body: `
    ${h.openPr} ${h.prTab("files")} await __until(() => __q("#diff-view .comment-line"));
    __q("#diff-view .comment-line").click(); __set(await __until(() => __q("#diff-view textarea")), "rename it"); await __sleep(30); __q(".save-comment").click();
    const staged = await __until(() => (__q("#review-bar") || {}).textContent?.includes("1 comment"));
    ${h.prTab("conversation")} ${h.prTab("files")} const tab = await __until(() => (__q("#review-bar") || {}).textContent?.includes("1 comment"));
    const viewed = () => __calls.filter((x) => x.cmd === "pr_view").pop()?.args.number;   // pr_view answers the same PR for any number
    (await __until(() => __q('.pr-row[data-number="13"]'))).click(); await __until(() => viewed() === 13 && __q("#review-body")); const other = !__q("#review-bar");
    __q('.pr-row[data-number="12"]').click(); await __until(() => viewed() === 12 && __q("#review-body")); ${h.prTab("files")}
    const pr = await __until(() => (__q("#review-bar") || {}).textContent?.includes("1 comment") && __q("#diff-view .diff-note")?.textContent.includes("rename it"));
    return { ok: staged && tab && other && pr, detail: JSON.stringify({ staged, tab, other, pr }) };` },

  { name: "UI-R11: a review sent from the Reviews page leaves nothing to send again in the same PR's tile", cfg: h.REVIEW_CFG, body: `
    const page = () => [...document.querySelectorAll("#pr-detail")].find((d) => !d.closest(".pr-tile")), tile = () => __q(".pr-tile #pr-detail");
    ${h.openPr} __set(__q("#review-body"), "looks fine"); await __sleep(30);
    __q("#pr-tile").click(); await __until(() => tile());
    __q('.mtab[data-mode="reviews"]').click(); (await __until(() => __q('.pr-row[data-number="12"]'))).click(); await __until(() => page() && page().querySelector("#review-body")); await __sleep(100);
    const was = page().querySelector("#review-body").value;
    page().querySelector("#review-comment").click(); await __until(() => __count("pr_review") === 1); await __sleep(300);
    const left = tile().querySelector("#review-body").value, off = tile().querySelector("#review-comment").disabled;
    return { ok: was === "looks fine" && left === "" && off && __count("pr_review") === 1, detail: JSON.stringify({ was, left, off, reviews: __count("pr_review") }) };` },

  { name: "UI-R12: a merge refused because the head moved offers Load new commits, which reads the PR again", cfg: h.REVIEW_CFG, body: `
    ${FAIL("pr_merge", "head moved: the pull request has new commits")}
    ${h.openPr} __q("#pr-merge").click(); await __until(() => __q("#merge-confirm")); __q("#merge-confirm").click();
    const offer = await __until(() => __q("#head-moved") && __q("#reanchor").textContent.includes("Load new commits"));
    const reads = __count("pr_view"); __q("#reanchor").click();
    const read = await __until(() => __count("pr_view") > reads && !__q("#head-moved"));
    return { ok: offer && read, detail: JSON.stringify({ offer, read }) };` },

  { name: "UI-R4: a question in one tile does not take the focus from another tile's empty message box", cfg: { chatRunning: true, storage: { "practorum.chatTiles": JSON.stringify({ layout: 2, ids: ["c1", "c2"] }) } }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __until(() => document.querySelectorAll("#chat-tiles .chat-tile").length === 2);
    const box = await __until(() => __q('.chat-tile[data-chat="c2"] textarea.composer-input')); box.focus(); await __sleep(300);
    __chats.c1.messages.push(${JSON.stringify(h.PERM_Q[0])});
    const card = await __until(() => __q('.chat-tile[data-chat="c1"] .question-card'), 6000); await __sleep(400);
    return { ok: !!card && document.activeElement === box, detail: JSON.stringify({ card: !!card, focus: document.activeElement?.className.slice(0, 60) }) };` },

  { name: "UI-R5: the menu's Files panel and Find… work with their shortcut given another key or turned off", cfg: { settings: { shortcutKeys: { files: "meta+alt+y" }, shortcutsOff: ["find"] } }, body: `
    ${h.runA} await __until(() => __on["menu"]);
    __on["menu"]({ payload: "files" }); const panel = await ${h.panelIs("files")};
    __on["menu"]({ payload: "find" }); const find = await __until(() => !!document.querySelector("[role=search], .find-bar, #find-bar"));
    return { ok: panel && find, detail: JSON.stringify({ panel, find }) };` },

  { name: "UI-R6: ⌃J, ⌃⇧E and ⌃⇧B open no panel; ⌘J still opens the terminal", cfg: {}, body: `
    ${h.runA}
    for (const [key, shiftKey] of [["j", false], ["E", true], ["B", true]]) document.body.dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey, ctrlKey: true, bubbles: true, cancelable: true }));
    await __sleep(300); const none = !__q("#side-panel") || __q("#side-panel").hidden;
    __key(document.body, "j", true); const cmd = await ${h.panelIs("terminal")};
    return { ok: none && cmd, detail: JSON.stringify({ none, cmd }) };` },

  { name: "UI-R7: Save sends the notes' version from when Edit was clicked, even after the page read newer notes meanwhile",
    cfg: { autos: [{ ...h.AUTOS[0], notes_sha: "abc", running: true }, h.AUTOS[1]] }, body: `
    ${h.toAutos} __q('.auto-row[data-name="nightly"] .auto-open').click(); await __until(() => __q("#auto-notes-edit"));
    __q("#auto-notes-edit").click(); const box = await __until(() => __q("#auto-notes-text"));
    __cfg.autos[0].notes_sha = "written-by-a-run"; const reads = __count("list_automations");
    const refreshed = await __until(() => __count("list_automations") > reads, 7000); await __sleep(100);
    __set(__q("#auto-notes-text"), "- mine"); await __sleep(20); __q("#auto-notes-save").click();
    const saved = await __until(() => __calls.find((x) => x.cmd === "automation_notes_set"));
    return { ok: refreshed && saved.args.expect === "abc", detail: JSON.stringify({ refreshed, expect: saved && saved.args.expect }) };` },

  { name: "UI-R8: Select all shown in All sessions picks the rows drawn, not the ones under Show more",
    cfg: { sessions: Array.from({ length: 700 }, (_, i) => ({ kind: "chat", id: "c" + i, title: "chat " + i, status: "idle", project: "", engine: "codex", updated: 1000 + i, costUsd: null })) }, body: `
    __q('.mtab[data-mode="sessions"]').click(); await __until(() => __q(".session-row"));
    __q("#sessions-all").click(); const page = await __until(() => (__q("#sessions-bulk .bulk-count") || {}).textContent === "300 selected");
    __q("#sessions-more").click(); await __until(() => document.querySelectorAll(".session-row").length === 600);
    const unticked = !__q("#sessions-all").checked; __q("#sessions-all").click();
    const more = await __until(() => (__q("#sessions-bulk .bulk-count") || {}).textContent === "600 selected");
    return { ok: page && unticked && more, detail: JSON.stringify({ page, unticked, more, count: (__q("#sessions-bulk .bulk-count") || {}).textContent }) };` },

  { name: "UI-R13: Trust this folder? raised from the Describe it dialog keeps that dialog, and the draft from the retried call lands in the form", cfg: {}, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => {
      if (c === "automation_agent" && !__calls.some((x) => x.cmd === "set_folder_trust")) { __calls.push({ cmd: c, args: a }); throw "trust-needed:/demo"; } return orig(c, a); }; }
    practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q("#auto-describe"));
    __q("#auto-describe").click(); await __until(() => __q("#auto-describe-text"));
    __set(__q("#auto-describe-text"), "every weekday at 9 summarize the open PRs"); __q("#auto-describe-go").click();
    // the core asks natively (the check's answer: Trust); the dialog under it stays
    const asked = await __until(() => __calls.some((x) => x.cmd === "set_folder_trust" && x.args.folder === "/demo" && x.args.run === true));
    const drafted = await __until(() => __q("#auto-name") && __q("#auto-name").value === "pr-digest", 4000);
    return { ok: !!asked && drafted && __count("automation_agent") === 2, detail: JSON.stringify({ asked: !!asked, drafted, calls: __count("automation_agent") }) };` },

  { name: "UI-R13: Cancel on Trust this folder? raised from Describe it cancels the question alone: the dialog under it stays with its text", cfg: { trustAnswer: null }, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === "automation_agent") { __calls.push({ cmd: c, args: a }); throw "trust-needed:/demo"; } return orig(c, a); }; }
    practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q("#auto-describe"));
    __q("#auto-describe").click(); await __until(() => __q("#auto-describe-text"));
    __set(__q("#auto-describe-text"), "every weekday at 9"); __q("#auto-describe-go").click();
    const asked = await __until(() => __count("set_folder_trust") === 1); await __sleep(300);
    const kept = !!__q("#auto-describe-dialog") && __q("#auto-describe-text").value === "every weekday at 9";
    return { ok: asked && kept && __count("automation_agent") === 1 && !("/demo" in (__cfg.folders || {})), detail: JSON.stringify({ asked, kept }) };` },
];
