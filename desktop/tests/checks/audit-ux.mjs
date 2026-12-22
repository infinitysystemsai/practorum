// audit-ux checks (the 2026-12-14 audit's UX findings and the copy left from its UI round): the default export gets the
// helpers of ui-check.mjs and returns its checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { cn } from "../../ui/src/lib/utils.ts";

export const stub = ``;

const SRC = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "ui", "src");
const PERM = { event: "question", kind: "permission", id: "q-a1", tool: "Bash", text: "Allow Bash?", input: { command: "rm -r build" }, risk: "deletes", pattern: "rm -r build" };
// the fake core refuses one command, the rest as before
const FAIL = (cmd, err) => `{ const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { if (c === ${JSON.stringify(cmd)}) { __calls.push({ cmd: c, args: a }); throw ${JSON.stringify(err)}; } return orig(c, a); }; }`;
const read = (f) => fs.readFileSync(path.join(SRC, f), "utf8");
const walk = (d) => fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => e.isDirectory() ? walk(path.join(d, e.name)) : /\.tsx?$/.test(e.name) ? [path.join(d, e.name)] : []);
// contrast of two CSS colours (any syntax: a canvas turns them into sRGB), and a run of fn over every preset in both schemes
const CONTRAST = `const rgb = (c) => { const x = document.createElement("canvas").getContext("2d"); x.fillStyle = "#000"; x.fillStyle = c; x.fillRect(0, 0, 1, 1); return [...x.getImageData(0, 0, 1, 1).data].slice(0, 3); };
  const lum = (c) => { const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }; const [r, g, b] = rgb(c); return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b); };
  const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  const PRESETS = ["default", "graphite", "navy", "forest", "ember", "parchment", "arctic", "plum", "blossom", "ocean", "contrast"];
  const each = async (fn) => { const out = []; for (const p of PRESETS) for (const dark of [false, true]) { const h = document.documentElement; h.dataset.preset = p; h.classList.toggle("dark", dark);
    await __sleep(0); for (const a of document.getAnimations()) if (a instanceof CSSTransition) a.finish();   // the color it ends at, not one on the way
    out.push([p + (dark ? "/dark" : "/light"), await fn()]); } return out; };`;

export default (h) => [
  { name: "UI-03: a card that cannot render shows one line in its place; the reply's text and its other cards stay", cfg: {
      chatTail: [{ event: "agent_message", text: ["Here is what I found.",
        // a value whose String() throws: the card's own render fails, not its parsing
        h.card({ type: "setting", changes: [{ key: "theme", value: "light" }, { key: "confirmStop", value: { toString: 1 } }] }),
        h.card({ type: "table", title: "Users", columns: ["name"], rows: [["Ann"]] })].join("\n\n") }, { event: "turn_done" }] }, body: `
    ${h.toChat}
    const line = await __until(() => !!__q("#chat-thread .contained-error"));
    const msg = __q("#chat-thread .contained-error")?.closest(".msg");
    const kept = !!msg && msg.textContent.includes("Here is what I found.") && !!msg.querySelector(".rich-card .data-table");
    return { ok: line && kept && !__q("#error-page"), detail: JSON.stringify({ line, kept, page: !!__q("#error-page") }) };` },

  { name: "UX-01: quitting with only a loop or goal waiting asks too and says it stops until Practorum is open again", cfg: {}, body: `
    await __until(() => __on["quit-requested"]);
    __on["quit-requested"]({ payload: { runs: 0, chats: 0, loops: 2 } }); const shown = await __until(() => __q("#quit-loops"));
    const text = __q("#quit-dialog").textContent;
    const said = text.includes("2 loops or goals wait for their next turn") && !text.includes("still working");
    return { ok: shown && said, detail: text };` },

  { name: "quitting while an automation works in the user's apps asks, and says that it stops", cfg: {}, body: `
    await __until(() => __on["quit-requested"]);
    __on["quit-requested"]({ payload: { runs: 0, chats: 0, loops: 0, tasks: 1 } }); const shown = await __until(() => __q("#quit-tasks"));
    const text = __q("#quit-dialog").textContent;
    return { ok: shown && text.includes("1 automation is working in your apps: it stops when Practorum quits.") && !text.includes("keep going"), detail: text };` },

  { name: "UX-04: Return presses the safe action (Quit, Archive) but Cancel in a destructive confirm", cfg: { runStatus: "running", autos: h.AUTOS }, body: `
    const focus = () => document.activeElement?.id || document.activeElement?.textContent;
    await __until(() => __on["quit-requested"]);
    __on["quit-requested"]({ payload: { runs: 1, chats: 0 } }); await __until(() => __q("#quit-dialog")); await __sleep(150);
    const quit = focus(); __q("#quit-dialog [data-slot=dialog-close]").click(); await __until(() => !__q("#quit-dialog"));
    practorum.setRepo("/demo"); await __until(() => __q('#runlist [data-key="run:/demo/.practorum/run-a"]'));
    __q('#runlist [data-key="run:/demo/.practorum/run-a"] .row-menu').click(); await __until(() => __q(".row-archive")); __q(".row-archive").click();
    await __until(() => __q("#archive-confirm")); await __sleep(150); const archive = focus();
    __q("#archive-confirm-no").click(); await __until(() => !__q("#archive-confirm"));
    ${h.toAutos}
    __q('.auto-row[data-name="nightly"] .auto-menu').click(); await __until(() => __q('[data-action="remove"]')); __q('[data-action="remove"]').click();
    await __until(() => __q("#auto-remove")); await __sleep(150); const remove = focus(), filled = __q("#auto-remove-no").className.includes("bg-primary");
    __q("#auto-remove-no").click(); await __until(() => !__q("#auto-remove"));
    // Trust this folder? is the core's native question now (permissions.rs set_folder_trust)
    const ok = quit === "quit-confirm" && archive === "archive-confirm-yes" && remove === "auto-remove-no" && filled;
    return { ok, detail: JSON.stringify({ quit, archive, remove, filled }) };` },

  { name: "UX-02: a menu-bar key over an open dialog leaves the page behind alone, and ⌘W closes the dialog, not the window", cfg: {}, body: `
    const mode = (m) => __q('.mtab[data-mode="' + m + '"]')?.getAttribute("aria-pressed") === "true";
    await __until(() => __on["menu"]); __on["menu"]({ payload: "shortcuts" }); await __until(() => __q("#shortcuts"));
    for (const id of ["settings", "inbox", "chat", "list", "back"]) __on["menu"]({ payload: id });
    await __sleep(200); const stayed = mode("runs") && !!__q("#shortcuts") && !JSON.parse(localStorage.getItem("practorum.settings") || "{}").sidebarHidden;
    __on["menu"]({ payload: "close" }); const closed = await __until(() => !__q("#shortcuts"));
    const kept = __count("close_window") === 0;
    __on["menu"]({ payload: "settings" }); const after = await __until(() => mode("settings"));
    return { ok: stayed && closed && kept && after, detail: JSON.stringify({ stayed, closed, kept, after }) };` },

  { name: "UX-03: ⌃K, ⌃B, ⌃L and ⌃N in the message box edit text and change nothing; ⌃N outside a chat starts no run; ⌘K still opens the palette", cfg: {}, body: `
    ${h.toChat} const i = __q("#chat-input"); i.focus();
    const ctrl = (el, k) => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, ctrlKey: true, bubbles: true, cancelable: true }));
    const a0 = __q("#chat-auto").textContent;
    for (const k of ["k", "b", "l", "n"]) ctrl(i, k);
    await __sleep(300);
    const calm = !__q("[cmdk-input]") && !JSON.parse(localStorage.getItem("practorum.settings") || "{}").sidebarHidden && __q("#chat-auto").textContent === a0
      && !document.querySelectorAll('[role="menuitemradio"]').length && !__q(".model-item");
    practorum.setRepo("/demo"); __q('.mtab[data-mode="runs"]').click(); await __sleep(200); ctrl(document.body, "n"); await __sleep(300); const noRun = !__q("#brief");
    __key(document.body, "k", true); const palette = await __until(() => !!__q("[cmdk-input]"));
    return { ok: calm && noRun && palette, detail: JSON.stringify({ calm, noRun, palette }) };` },

  { name: "UX-05, UX-18: a run is named by its brief's first line in the list, the palette, the breadcrumb and its page, and the window is titled by what it shows", cfg: {}, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { const r = await orig(c, a);
      if (c === "list_runs") return r.map((x) => x.space.endsWith("run-a") ? { ...x, title: "Add CSV export to reports" } : x);
      if (c === "read_run" && a.space.endsWith("run-a")) return { ...r, title: "Add CSV export to reports" };
      return r; }; }
    ${h.runA}
    const row = await __until(() => __q('#runlist [data-key="run:/demo/.practorum/run-a"]')?.textContent.includes("Add CSV export to reports"));
    const other = __q('#runlist [data-key="run:/demo/.practorum/run-old"]')?.textContent.includes("run-old");
    const crumb = [...document.querySelectorAll("main > header span")].some((s) => s.textContent === "Add CSV export to reports");
    const page = await __until(() => __q("#run-title")?.textContent === "Add CSV export to reports" && __q("#run-title").title === "run-a");
    const titled = await __until(() => __calls.some((c) => c.cmd === "set_window_title" && c.args.title.endsWith("Add CSV export to reports")));
    __key(document.body, "k", true); await __until(() => __q("[cmdk-input]"));
    __set(__q("[cmdk-input]"), "csv export"); await __sleep(200);
    const palette = [...document.querySelectorAll("[cmdk-item]")].some((o) => o.textContent.includes("Add CSV export to reports"));
    return { ok: row && other && crumb && page && titled && palette, detail: JSON.stringify({ row, other, crumb, page, titled, palette }) };` },

  { name: "UX-06: with the sidebar folded, Choose or add a project… opens the sidebar and its project menu", cfg: { settings: { sidebarHidden: true } }, body: `
    const btn = await __until(() => [...document.querySelectorAll("main button")].find((b) => b.textContent.includes("Choose or add a project")));
    [...document.querySelectorAll("main button")].find((b) => b.textContent.includes("Choose or add a project")).click();
    const menu = await __until(() => !!__q("#repo") && !!document.querySelector('[role="menu"]'));
    return { ok: !!btn && menu, detail: JSON.stringify({ btn: !!btn, repo: !!__q("#repo"), menu }) };` },

  { name: "UX-07: a run's status dot says its state to a screen reader and has a shape per group, not a colour alone", cfg: { runStatus: "awaiting" }, body: `
    { const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => { const r = await orig(c, a);
      return c === "list_runs" ? r.map((x) => x.space.endsWith("run-old") ? { ...x, status: "done" } : x) : r; }; }
    practorum.setRepo("/demo"); await __until(() => document.querySelectorAll("#runlist .run [role=img]").length === 2);
    const dot = (n) => __q('#runlist [data-key="run:/demo/.practorum/' + n + '"] [role=img]');
    const a = dot("run-a"), d = dot("run-old");
    const ok = a.getAttribute("aria-label") === "needs approval" && d.getAttribute("aria-label") === "done" && a.dataset.shape === "ring" && d.dataset.shape === "disc"
      && getComputedStyle(a.querySelector(".dot")).borderTopWidth !== "0px";
    return { ok, detail: JSON.stringify({ a: a.getAttribute("aria-label"), d: d.getAttribute("aria-label"), shapes: [a.dataset.shape, d.dataset.shape] }) };` },

  { name: "UX-08: the Inbox unread count is readable on the brand colour in every preset and scheme (4.5:1)", cfg: { inbox: h.INBOX }, body: `
    ${CONTRAST}
    const c = await __until(() => __q("#inbox-count"));
    const res = await each(() => ratio(getComputedStyle(c).color, getComputedStyle(c).backgroundColor));
    const low = res.filter(([, r]) => r < 4.5).map(([k, r]) => k + "=" + r.toFixed(2));
    return { ok: !!c && !low.length, detail: low.join(" ") || "min " + Math.min(...res.map((x) => x[1])).toFixed(2) };` },

  { name: "UX-09: Esc, then Shift+Tab leaves the message box backward and changes no spec mode; the box says how to leave", cfg: {}, body: `
    ${h.toChat} const i = __q("#chat-input"); i.focus();
    const key = (k, shift) => { const e = new KeyboardEvent("keydown", { key: k, shiftKey: !!shift, bubbles: true, cancelable: true }); i.dispatchEvent(e); return e.defaultPrevented; };
    const spec0 = __q("#chat-spec").getAttribute("aria-pressed");
    key("Escape"); const held = key("Tab", true); await __sleep(80);
    const left = !held && __q("#chat-spec").getAttribute("aria-pressed") === spec0;
    await __sleep(700); const toggles = key("Tab", true); await __sleep(80);
    const spec = toggles && __q("#chat-spec").getAttribute("aria-pressed") !== spec0;
    const said = (document.getElementById(i.getAttribute("aria-describedby") || "x")?.textContent || "").includes("press Esc first");
    return { ok: left && spec && said, detail: JSON.stringify({ left, spec, said }) };` },

  { name: "UX-10: a permission question is a labelled group, is announced, and takes the focus from an empty message box so 2 denies it at once", cfg: { chatRunning: true }, body: `
    ${h.toChat} __q("#chat-input").focus(); await __sleep(300);
    __chats.c1.messages.push(${JSON.stringify(PERM)});   // the chat is open, its empty box has the focus; then the agent asks
    const card = await __until(() => document.activeElement?.classList.contains("question-card"), 6000);
    const g = __q(".question-card"), label = document.getElementById(g?.getAttribute("aria-labelledby") || "x")?.textContent || "";
    const said = await __until(() => (g.querySelector("[role=status]")?.textContent || "").includes("Bash"));
    // a key typed for the box right as the card took the focus answers nothing; a moment later the keys work
    g.dispatchEvent(new KeyboardEvent("keydown", { key: "1", bubbles: true, cancelable: true })); await __sleep(100);
    const early = __calls.some((c) => c.cmd === "answer_question"); await __sleep(500);
    g.dispatchEvent(new KeyboardEvent("keydown", { key: "2", bubbles: true, cancelable: true }));
    const denied = await __until(() => __calls.some((c) => c.cmd === "answer_question" && c.args.text === "deny"));
    return { ok: card && g.getAttribute("role") === "group" && label.includes("Bash") && said && !early && denied, detail: JSON.stringify({ card, label, said, early, denied }) };` },

  { name: "UX-11: a failed send says why in a whole, wrapping line above the box that is announced", cfg: {}, body: `
    ${h.toChat} ${FAIL("send_chat", "the engine could not start: python3 was not found on the PATH the app sees (/usr/bin:/bin:/usr/sbin:/sbin), set it in Settings")}
    ${h.say("hello")}
    const e = await __until(() => __q("#chat-err") && !__q("#chat-err").hidden && __q("#chat-err").textContent.includes("set it in Settings"));
    const el = __q("#chat-err"), box = __q("#chat-input").getBoundingClientRect(), r = el.getBoundingClientRect();
    const ok = e && el.getAttribute("role") === "alert" && el.scrollWidth <= el.clientWidth && r.bottom <= box.top + 1 && r.height > 20;
    return { ok, detail: JSON.stringify({ e, role: el.getAttribute("role"), sw: el.scrollWidth, cw: el.clientWidth, above: r.bottom <= box.top + 1, h: r.height }) };` },

  { name: "UX-12: Shift+E marks every shown Inbox item done with a toast that says how many, and its Undo brings them back", cfg: { inbox: h.INBOX }, body: `
    __key(document.body, "i", true); await __until(() => document.querySelectorAll(".inbox-item").length === 5);
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "E", shiftKey: true, bubbles: true, cancelable: true }));
    const marked = await __until(() => __calls.some((c) => c.cmd === "mark_inbox" && c.args.done && c.args.ids.length === 5));
    const said = await __until(() => ${h.toast("Marked 5 items done")});
    [...document.querySelectorAll("[data-sonner-toast] button")].find((b) => b.textContent === "Undo").click();
    const back = await __until(() => __calls.some((c) => c.cmd === "mark_inbox" && c.args.restore && c.args.ids.length === 5));
    return { ok: marked && said && back, detail: JSON.stringify({ marked, said, back }) };` },

  { name: "UX-13: with one agent CLI ready setup can be completed: the other CLI is optional and the two count as one item", cfg: { setup: { ...h.SETUP,
      claude: { installed: true, signedIn: true }, codex: { installed: false, signedIn: false } }, projects: h.PROJECTS }, body: `
    __q("#help-menu").click(); await __until(() => __q("#help-setup")); __q("#help-setup").click();
    const row = await __until(() => __q('#setup-dialog .setup-item[data-item="codex"]')), title = await __until(() => __q("#setup-title").textContent === "This Mac is ready");
    return { ok: title && row.textContent.includes("Optional") && !__q("#setup-next"), detail: JSON.stringify({ title: __q("#setup-title").textContent, codex: row.textContent }) };` },

  { name: "UX-14, UX-29: keyboard focus is a solid ring set apart by a gap, 3:1 against the page in every preset and scheme, on filled buttons and on plain ones", cfg: {}, body: `
    ${CONTRAST}
    const filled = await __until(() => __q("#new")), plain = __q('.mtab[data-mode="runs"]'), bg = getComputedStyle(__q("#sidebar")).backgroundColor;
    // read once a colour transition is over (the buttons animate their colours)
    const look = async (el) => { el.focus(); await __sleep(250); const cs = getComputedStyle(el); return { vis: el.matches(":focus-visible"), w: parseFloat(cs.outlineWidth), off: parseFloat(cs.outlineOffset), style: cs.outlineStyle,
      r: ratio(cs.outlineColor, getComputedStyle(__q("#sidebar")).backgroundColor), c: cs.outlineColor }; };
    const res = await each(async () => [await look(filled), await look(plain)]);
    const bad = res.filter(([, v]) => v.some((x) => !x.vis || x.style !== "solid" || x.w < 2 || x.off < 2 || x.r < 3)).map(([k, v]) => k + "=" + JSON.stringify(v));
    return { ok: !!filled && !!plain && !bad.length, detail: bad.join(" ").slice(0, 900) || "min " + Math.min(...res.flatMap(([, v]) => v.map((x) => x.r))).toFixed(2) };` },

  { name: "UX-29: the walkthrough's layer tabs move with the arrow keys and are one Tab stop", cfg: { ...h.REVIEW_CFG, layers: { product: "P", internal: "I", architecture: "A", coverage: "C" } }, body: `
    ${h.openPr} await __until(() => __q('[data-tab="pr-summary"]')); ${h.prTab("summary")}
    __q("#summary-ask").click(); await __until(() => document.querySelectorAll("#pr-summary [data-layer]").length === 4);
    const tab = (k) => __q('#pr-summary [data-layer="' + k + '"]');
    tab("product").focus(); tab("product").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }));
    const moved = await __until(() => document.activeElement === tab("internal") && tab("internal").getAttribute("aria-selected") === "true" && __q("#pr-summary [data-shown]").dataset.shown === "internal");
    const stops = [...document.querySelectorAll("#pr-summary [data-layer]")].filter((b) => b.tabIndex >= 0).length;
    return { ok: moved && stops === 1, detail: JSON.stringify({ moved, stops }) };` },

  { name: "UX-16: no text size is fixed in pixels; meta text follows Settings › Text size, and at Small nothing reads under 11 px but the 10 px marks", cfg: {}, body: `
    const size = (cls) => { const e = document.createElement("span"); e.className = cls; document.body.append(e); const v = parseFloat(getComputedStyle(e).fontSize); e.remove(); return v; };
    const at = (s) => { document.documentElement.dataset.size = s; return { xs: size("text-xs"), meta: size("text-meta"), micro: size("text-micro") }; };
    const m = at("m"), l = at("l"), sm = at("s");
    const ok = l.meta > m.meta && l.micro > m.micro && sm.xs >= 11 && sm.meta >= 11 && sm.micro >= 10 && m.meta === 11 && m.micro === 10;
    return { ok, detail: JSON.stringify({ m, l, sm }) };` },
  { name: "UX-16: the .tsx files hold no text-[Npx] size, and cn keeps a meta size next to a text colour", node: () => {
    const fixed = walk(SRC).flatMap((f) => [...fs.readFileSync(f, "utf8").matchAll(/text-\[\d+(\.\d+)?px\]/g)].map((m) => path.relative(SRC, f) + ": " + m[0]));
    const kept = cn("text-meta text-muted-foreground").includes("text-meta") && cn("text-micro text-background").includes("text-micro");
    return { ok: !fixed.length && kept, detail: fixed.slice(0, 5).join(", ") || "kept=" + kept };
  } },

  { name: "UX-17: a failed action's toast leads with a Could not …, maps a common OS error to its next step, and keeps the raw error as the detail", cfg: { inbox: h.INBOX }, body: `
    ${FAIL("mark_inbox", "Permission denied (os error 13)")}
    __key(document.body, "i", true); await __until(() => __q(".inbox-item .inbox-done"));
    __q(".inbox-item .inbox-done").click();
    const said = await __until(() => ${h.toast("Could not change it: Permission denied: check the folder's permissions")} && ${h.toast("(os error 13)")});
    return { ok: said, detail: [...document.querySelectorAll("[data-sonner-toast]")].map((x) => x.textContent).join(" | ") };` },
  { name: "UX-17: no raw error is shown as it came (a toast of String(err), err or a text built from it; an error line or a dialog's why from String(e))", node: () => {
    const E = "(?:e|err|error|ex|reason)", BT = "\x60";   // the names a caught error goes by; a backtick
    const RAW = [String.raw`toast(?:\.\w+)?\(\s*String\(`, String.raw`toast(?:\.\w+)?\(\s*${E}\s*[,)]`,
      String.raw`toast(?:\.\w+)?\(\s*${BT}[^${BT}]*\$\{\s*(?:String\()?${E}\b`, String.raw`toast(?:\.\w+)?\(\s*(?:t\()?["'][^"']*["']\)?\s*\+\s*(?:String\()?${E}\b`,
      String.raw`\b(?:err|why|error|detail)\s*:\s*String\(${E}\)`, String.raw`set(?:Err|Error)\(\s*String\(`].map((r) => new RegExp(r, "g"));
    const bare = walk(SRC).flatMap((f) => { const text = fs.readFileSync(f, "utf8");
      return RAW.flatMap((re) => [...text.matchAll(re)].map((m) => path.relative(SRC, f) + ":" + text.slice(0, m.index).split("\n").length)); });
    return { ok: !bare.length, detail: bare.join(", ") || "none" };
  } },

  { name: "UX-19: the menu follows the window (Back off with nowhere to go, the sidebar item named for what it does) and its new items act: Find…, Reviews, a panel", cfg: {}, body: `
    const last = () => __calls.filter((c) => c.cmd === "set_menu_state").pop()?.args;
    const first = await __until(() => last()?.disabled.includes("back") && last().sidebarHidden === false);
    await __until(() => __on["menu"]); __on["menu"]({ payload: "reviews" });
    const reviews = await __until(() => __q('.mtab[data-mode="reviews"]')?.getAttribute("aria-pressed") === "true" && !last().disabled.includes("back"));
    __on["menu"]({ payload: "list" }); const folded = await __until(() => last().sidebarHidden === true);
    __on["menu"]({ payload: "list" }); await __until(() => last().sidebarHidden === false);
    __q('.mtab[data-mode="runs"]').click(); ${h.runA} __on["menu"]({ payload: "files" }); const panel = await ${h.panelIs("files")};
    __on["menu"]({ payload: "find" }); const find = await __until(() => !!document.querySelector("[role=search], .find-bar, #find-bar"));
    return { ok: first && reviews && folded && panel && find, detail: JSON.stringify({ first, reviews, folded, panel, find, last: last() }) };` },

  { name: "UX-20: Remove project asks first and says what goes; Cancel keeps it", cfg: { projects: h.PROJECTS, settings: { project: "web" } }, body: `
    practorum.setRepo("/web"); __q("#repo").click(); await __until(() => __q("#remove-project")); __q("#remove-project").click();
    const asked = await __until(() => __q("#project-remove-confirm")?.textContent.includes("run defaults saved for it"));
    const none = __count("delete_project") === 0;
    __q("#project-remove-confirm-no").click(); await __until(() => !__q("#project-remove-confirm")); await __sleep(100);
    const kept = __count("delete_project") === 0;
    __q("#repo").click(); await __until(() => __q("#remove-project")); __q("#remove-project").click();
    await __until(() => __q("#project-remove-confirm-yes")); __q("#project-remove-confirm-yes").click();
    const removed = await __until(() => __count("delete_project") === 1);
    return { ok: asked && none && kept && removed, detail: JSON.stringify({ asked, none, kept, removed }) };` },

  { name: "UX-21: a missing agent CLI offers Install, and the sign-in banner says it copies a command", cfg: { sendBlock: { kind: "engine", detail: "codex" }, pickDir: "/other", chatTail: h.AUTH_TAIL }, body: `
    ${h.toChat} await __until(() => __q("#chat-blocker-install"));
    __q("#chat-blocker-install").click(); const install = await __until(() => __opened.includes("https://github.com/openai/codex"));
    const banner = (__q(".banner-signin") || {}).textContent === "Copy sign-in command";
    return { ok: install && banner, detail: JSON.stringify({ install, banner }) };` },
  { name: "UX-21: a chat whose folder is gone offers a new chat in a folder you pick", cfg: { sendBlock: { kind: "folder", detail: "/gone" }, pickDir: "/other" }, body: `
    ${h.toChat} await __until(() => __q("#chat-blocker-folder")); __q("#chat-blocker-folder").click();
    const moved = await __until(() => __calls.some((c) => c.cmd === "new_chat" && c.args.cwd === "/other"));
    return { ok: moved, detail: JSON.stringify({ moved }) };` },

  { name: "UX-22: a failed run's bar says what Resume does and has the Resume button", cfg: { runStatus: "failed" }, body: `
    ${h.runA} const bar = await __until(() => __q("#run-failed-resume"));
    const said = __q("#run-failed-resume").closest("div").textContent.includes("Resume keeps every feature that merged");
    __q("#run-failed-resume").click(); const resumed = await __until(() => __count("resume_run") === 1);
    return { ok: !!bar && said && resumed, detail: JSON.stringify({ bar: !!bar, said, resumed }) };` },
  { name: "UX-22: Reject plan asks first, and Cancel rejects nothing", cfg: h.PLAN, body: `
    ${h.runA} await __until(() => __q("#approve-no")); __q("#approve-no").click();
    const asked = await __until(() => __q("#reject-confirm")?.textContent.includes("nothing is built")); __q("#reject-confirm-no").click(); await __sleep(200);
    const none = __count("reject_run") === 0 && !!__q("#approve-bar");
    return { ok: asked && none, detail: JSON.stringify({ asked, none }) };` },

  { name: "UX-23: a signed-out PR list says so, with the raw error, and a Copy sign-in command button", cfg: h.REVIEW_CFG, body: `
    ${FAIL("pr_list", "gh: To get started with GitHub CLI, please run:  gh auth login")}
    navigator.clipboard.writeText = async (x) => { window.__copied = x; };
    practorum.setRepo("/demo"); __q('.mtab[data-mode="reviews"]').click();
    const said = await __until(() => (__q("#pr-error")?.textContent || "").includes("Not signed in") && __q("#pr-error").textContent.includes("gh auth login"));
    __q("#pr-signin").click(); const copied = await __until(() => window.__copied === "gh auth login");
    return { ok: said && copied, detail: JSON.stringify({ said, copied, text: __q("#pr-error")?.textContent }) };` },

  { name: "UX-24: an automation's history badges grow to fit their label", cfg: {
      autos: [{ name: "nightly", kind: "cron", repo: "/demo", engine: "fake", brief: "b", schedule: { at: "07:30", days: ["mon"] }, stats: { runs: 3, done: 1, failed: 1, awaiting: 1, noop: 0 } }],
      autoHistory: ["awaiting", "skipped", "failed"].map((status, i) => ({ ts: "2026-01-0" + (i + 1) + "T09:00:00Z", outcome: status === "skipped" ? "skipped" : "ran", space: "/demo/.practorum/run-a", status })) }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q('.auto-row[data-name="nightly"] .auto-open'));
    __q('.auto-row[data-name="nightly"] .auto-open').click(); await __until(() => __q('[data-tab="events"]'));
    __q('[data-tab="events"]').click(); await __until(() => document.querySelectorAll("#auto-hist .hist-row").length === 3);
    const cut = [...document.querySelectorAll("#auto-hist .hist-row > [data-slot=badge]")].filter((b) => b.scrollWidth > b.clientWidth + 1).map((b) => b.textContent);
    return { ok: !cut.length, detail: cut.join(", ") || [...document.querySelectorAll("#auto-hist .hist-row > [data-slot=badge]")].map((b) => b.textContent).join(", ") };` },

  { name: "UX-25: the file tree is one Tab stop and moves with the arrow keys and type-ahead; → opens a folder, ← goes back to it", cfg: { files: ["README.md", "notes.txt", "src/app.tsx", "src/lib/util.ts"] }, body: `
    ${h.runA} __q("#panel-files").click(); await __until(() => document.querySelectorAll("#files-list .file-row").length >= 3);
    const rows = () => [...document.querySelectorAll("#files-list .file-row")], key = (k) => document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
    const one = await __until(() => rows().filter((r) => r.tabIndex === 0).length === 1);
    rows().find((r) => r.tabIndex === 0).focus(); const at = () => document.activeElement?.dataset.path;
    const start = at(); key("End"); const end = at(); key("Home"); const home = at();
    key("n"); const typed = at() === "notes.txt";
    rows().find((r) => r.dataset.path === "src").focus(); key("ArrowRight");
    const opened = await __until(() => __q('#files-list .file-row[data-path="src"]').getAttribute("aria-expanded") === "true" && !!__q('#files-list .file-row[data-path="src/app.tsx"]'));
    key("ArrowRight"); const inside = at()?.startsWith("src/"); key("ArrowLeft"); const back = at() === "src";
    return { ok: one && end !== start && home === start && typed && opened && inside && back && rows().filter((r) => r.tabIndex === 0).length === 1,
             detail: JSON.stringify({ one, start, end, home, typed, opened, inside, back }) };` },

  { name: "UX-26: Discard on drafted line comments says how many went, and Undo brings them back", cfg: { runStatus: "done", diff: h.DIFF, logTail: h.MERGED }, body: `
    ${h.runA} __q('[data-tab="changes"]').click(); await __until(() => __q("#diff-view .comment-line"));
    for (const [i, text] of [[0, "first"], [1, "second"]]) { document.querySelectorAll("#diff-view .comment-line")[i].click(); await __sleep(80);
      __set(__q("#diff-view textarea"), text); await __sleep(30); __q(".save-comment").click(); await __sleep(60); }
    await __until(() => __q("#discard-review")); __q("#discard-review").click();
    const said = await __until(() => ${h.toast("Discarded 2 comments")}) && !__q("#review-bar");
    [...document.querySelectorAll("[data-sonner-toast] button")].find((b) => b.textContent === "Undo").click();
    const back = await __until(() => (__q("#review-bar")?.textContent || "").includes("2 comments"));
    return { ok: said && back, detail: JSON.stringify({ said, back }) };` },

  { name: "UX-27: in every light preset a text field's edge and an off switch are 3:1 against the page, and Increase Contrast picks High contrast", cfg: {}, body: `
    ${CONTRAST}
    const box = document.createElement("div"); box.className = "bg-background"; box.innerHTML = '<input class="border border-input" /><span class="bg-input"></span>'; document.body.append(box);
    const [inp, sw] = box.children;
    const res = (await each(() => [ratio(getComputedStyle(inp).borderTopColor, getComputedStyle(box).backgroundColor), ratio(getComputedStyle(sw).backgroundColor, getComputedStyle(box).backgroundColor)]))
      .filter(([k]) => k.endsWith("/light"));
    box.remove();
    const low = res.filter(([, v]) => v.some((r) => r < 3)).map(([k, v]) => k + "=" + v.map((r) => r.toFixed(2)).join("/"));
    const mm = window.matchMedia; window.matchMedia = (q) => q === "(prefers-contrast: more)" ? { matches: true, addEventListener() {}, removeEventListener() {} } : mm.call(window, q);
    window.practorumAppearance.apply({ theme: "light" }); const picked = document.documentElement.dataset.preset;
    window.practorumAppearance.apply({ theme: "light", preset: "navy" }); const kept = document.documentElement.dataset.preset;
    window.matchMedia = mm;
    return { ok: !low.length && picked === "contrast" && kept === "navy", detail: (low.join(" ") || "min " + Math.min(...res.flatMap(([, v]) => v)).toFixed(2)) + " " + picked + " " + kept };` },

  { name: "UX-28: deleting a track asks in the confirm dialog like every removal, not by a re-labelled button", cfg: h.WS_CFG, body: `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('[data-tab="ws-settings"]')); __q('[data-tab="ws-settings"]').click();
    await __until(() => __q("#ws-delete"));
    __q("#ws-delete").click(); const asked = await __until(() => __q("#ws-delete-confirm")?.textContent.includes("Its runs and chats stay"));
    const none = __count("delete_track") === 0; __q("#ws-delete-confirm-yes").click();
    const deleted = await __until(() => __count("delete_track") === 1);
    return { ok: asked && none && deleted, detail: JSON.stringify({ asked, none, deleted }) };` },
  { name: "UX-28: no button asks by changing its own label, but the Stop buttons (stopping work keeps its press-twice)", node: () => {
    const left = walk(SRC).filter((f) => /\b[a-z]*[aA]rmed \? t\(/.test(fs.readFileSync(f, "utf8").replace(/stopArmed \? t\(/g, ""))).map((f) => path.relative(SRC, f));
    return { ok: !left.length, detail: left.join(", ") || "none" };
  } },

  { name: "UX-30: one sentence asks for a project, and 'session' means only an agent's session (the runs-and-chats page has its own name)", node: () => {
    const all = walk(SRC).map((f) => fs.readFileSync(f, "utf8")).join("\n");
    const repoFirst = ["Choose a git repo first", "Pick a git repo first"].filter((x) => all.includes(x));
    const page = ["All sessions", "Recent sessions"].filter((x) => all.includes(x));
    return { ok: !repoFirst.length && !page.length && all.includes('"All runs and chats"'), detail: [...repoFirst, ...page].join(", ") || "one name each" };
  } },
];
