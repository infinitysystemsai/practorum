// Wave 2 (looks) checks: the default export gets the helpers of ui-check.mjs (h.toChat, h.say, h.PICK …) and returns
// this part's checks. `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SRC = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "ui", "src");
const srcFiles = (d = SRC) => fs.readdirSync(d, { withFileTypes: true })
  .flatMap((e) => e.isDirectory() ? srcFiles(path.join(d, e.name)) : /\.tsx?$/.test(e.name) ? [path.join(d, e.name)] : []);

// Settings → Appearance
const toLooks = `__click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="appearance"]'); await __until(() => __q("#theme-import"));`;

export const stub = `
    case "list_fonts": return cfg.fonts || ["Avenir", "Menlo", "Zapfino"];
`;

export default (h) => [
  { name: "chart labels are at least 10 px: no text-[9px] or smaller left in the UI", node: () => {
    const bad = srcFiles().filter((f) => /text-\[[1-9](\.\d+)?px\]/.test(fs.readFileSync(f, "utf8"))).map((f) => path.relative(SRC, f));
    return { ok: bad.length === 0, detail: bad.join(", ") || "none" }; } },
  { name: "with a slow check_runtime stub the window shows #app-loading, then the app", cfg: { runtimeDelay: 1500 }, body: `
    // the runner starts once the first screen is drawn, plus 200 ms: the spinner waits for 300 ms, so not yet
    const early = !!__q("#app-loading"), spinEarly = !!__q("#app-loading-spinner");
    // the screen mounts with the page's scripts: well under 300 ms after them, the spinner must not show yet
    const soon = performance.now() - performance.getEntriesByType("navigation")[0].domContentLoadedEventEnd < 250;
    const spin = await __until(() => !!__q("#app-loading-spinner"), 1500);
    const app = await __until(() => !__q("#app-loading") && !!__q('.mtab[data-mode="runs"]'), 4000);
    return { ok: early && !(soon && spinEarly) && spin && app, detail: JSON.stringify({ early, spinEarly, soon, spin, app }) };` },
  { name: "a theme copied as JSON and imported on a fresh profile gives the same accent and preset", cfg: { settings: { preset: "navy", accent: "#ff3366", uiFont: "serif", chatLook: { look: "dusk", logo: "rocket" } } }, body: `
    ${toLooks} navigator.clipboard.writeText = async (t) => { window.__clip = t; };
    const h = document.documentElement, brand = () => getComputedStyle(h).getPropertyValue("--brand").trim();
    const brand0 = brand(), preset0 = h.dataset.preset;
    __click("#theme-copy"); await __until(() => window.__clip);
    const json = window.__clip || "";
    // a fresh look: the default preset, the preset's accent, the default font and new-chat screen
    __click('#preset-picker [data-id="default"]'); __click("#accent-picker button"); __click('#look-picker [data-look="glow"]');
    await __until(() => h.dataset.preset === "default" && brand() !== brand0);
    const fresh = h.dataset.preset + " " + brand();
    __set(__q("#theme-json"), json); __click("#theme-import");
    await __until(() => h.dataset.preset === preset0 && brand() === brand0);
    const saved = JSON.parse(localStorage.getItem("practorum.settings"));
    return { ok: !!json && h.dataset.preset === "navy" && brand() === brand0 && saved.accent === "#ff3366" && saved.uiFont === "serif"
               && saved.chatLook.look === "dusk" && saved.chatLook.logo === "rocket" && h.dataset.font === "serif",
             detail: JSON.stringify({ json, fresh, preset: h.dataset.preset, brand: brand(), brand0, saved }) };` },
  { name: "a theme JSON with an unknown key or a bad colour is refused with a message and changes nothing", cfg: { settings: { preset: "forest" } }, body: `
    ${toLooks} const before = localStorage.getItem("practorum.settings");
    const err = () => (__q("#theme-error") || {}).textContent || "";
    __set(__q("#theme-json"), JSON.stringify({ preset: "navy", sparkle: true })); __click("#theme-import");
    const unknown = await __until(() => err().includes("sparkle")) && err();
    __set(__q("#theme-json"), JSON.stringify({ preset: "navy", accent: "#12345g" })); __click("#theme-import");
    const colour = await __until(() => err().includes("#12345g")) && err();
    __set(__q("#theme-json"), "{ not json"); __click("#theme-import");
    const broken = await __until(() => !!err() && !err().includes("#12345g")) && err();
    return { ok: !!unknown && !!colour && !!broken && localStorage.getItem("practorum.settings") === before && document.documentElement.dataset.preset === "forest",
             detail: JSON.stringify({ unknown, colour, broken, saved: localStorage.getItem("practorum.settings") }) };` },
  { name: "a font installed on the Mac can be searched and picked for the interface, and stays after a reload", cfg: {}, body: `
    ${toLooks} const input = await __until(() => __q("#set-ui-font")) && __q("#set-ui-font");
    input.focus(); input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));   // opens the list
    await __until(() => !!__q('[role="listbox"]')); __set(input, "men");
    const opt = () => [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim() === "Menlo");
    const shown = await __until(() => !!opt()), others = [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent.trim());
    opt().click();
    const h = document.documentElement, font = () => getComputedStyle(document.body).fontFamily;
    await __until(() => font().startsWith('"Menlo"') || font().startsWith("Menlo"));
    const saved = JSON.parse(localStorage.getItem("practorum.settings"));
    // what a reload does: appearance.js applies the saved settings before the app runs
    h.removeAttribute("style"); delete h.dataset.font; window.practorumAppearance.apply(saved);
    return { ok: shown && !others.includes("Zapfino") && saved.uiFont === "mac:Menlo" && h.dataset.font === "mac:Menlo" && /^"?Menlo/.test(font()) && __count("list_fonts") >= 1,
             detail: JSON.stringify({ shown, others, saved: saved.uiFont, font: font(), dataFont: h.dataset.font }) };` },
  { name: "a saved Mac font is on the page before the app runs", cfg: { settings: { uiFont: "mac:Menlo", codeFont: "mac:Zapfino" } }, body: `
    const b = window.__boot || {}, font = getComputedStyle(document.body).fontFamily, mono = getComputedStyle(document.documentElement).getPropertyValue("--app-mono");
    return { ok: b.font === "mac:Menlo" && /^"?Menlo/.test(font) && /^"?Zapfino/.test(mono.trim()), detail: JSON.stringify({ b, font, mono }) };` },
  { name: "a run setting shows where it comes from, and Reset to global drops the project's own value",
    cfg: { projects: [{ name: "web", repo: "/web", defaults: { engine: "codex", maxAttempts: 4 } }], settings: { project: "web" } }, body: `
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="engines"]');
    const src = (k) => (__q('[data-source="' + k + '"]') || {}).textContent || "";
    await __until(() => src("engine").includes("web"));
    const engine = src("engine"), validator = src("validator");
    __click('[data-tab="general"]'); await __until(() => src("maxAttempts").includes("4"));
    const attempts = src("maxAttempts"), budget = src("budgetUsd");
    __click('[data-tab="engines"]'); await __until(() => __q('[data-source="engine"] .source-reset'));
    __click('[data-source="engine"] .source-reset'); await __until(() => __count("save_project") === 1 && !src("engine").includes("web"));
    const d = (__calls.find((x) => x.cmd === "save_project") || { args: { project: {} } }).args.project.defaults;
    return { ok: engine.includes("codex") && validator === "Global" && attempts.includes("4") && budget === "Global"
               && JSON.stringify(d) === '{"maxAttempts":4}' && src("engine") === "Global" && !__q('[data-source="validator"] .source-reset'),
             detail: JSON.stringify({ engine, validator, attempts, budget, d, after: src("engine") }) };` },
  { name: "a batch of proposed settings shows page, section and risk, refuses the safety one, skips the one changed since, applies the rest at once",
    cfg: { chatCwd: "/demo", settings: { theme: "dark" }, chatTail: [{ event: "agent_message", text: h.card({ type: "setting", title: "Tidy up", reason: "Smaller rows, bigger text",
      changes: [{ key: "textSize", value: "l" }, { key: "density", value: "compact", reason: "More rows fit" }, { key: "sandbox", value: false }] }) }] }, body: `
    ${h.toChat} await __until(() => __q(".setting-apply"));
    const row = (k) => __q('.setting-change[data-key="' + k + '"]'), txt = (k) => (row(k) || {}).textContent || "";
    const shown = { text: txt("textSize"), density: txt("density"), sandbox: txt("sandbox") };
    // after the proposal, the text size changes elsewhere (the app's own setter, as the Settings page does)
    dispatchEvent(new CustomEvent("practorum:apply-setting", { detail: { changes: { textSize: "s" }, applied: false } }));
    await __until(() => JSON.parse(localStorage.getItem("practorum.settings")).textSize === "s");
    const before = JSON.parse(localStorage.getItem("practorum.settings"));
    __click(".setting-apply"); await __until(() => __q("#setting-confirm")); __click("#setting-confirm-apply");
    await __until(() => !!__q(".setting-state"));
    const after = JSON.parse(localStorage.getItem("practorum.settings"));
    const changed = Object.keys(after).filter((k) => JSON.stringify(after[k]) !== JSON.stringify(before[k]));
    const receipt = (__q(".setting-state") || {}).textContent || "";
    return { ok: shown.text.includes("Appearance") && shown.text.includes("Look and feel") && shown.density.includes("More rows fit")
               && /refused/i.test(shown.sandbox) && /safety/i.test(shown.sandbox)
               && row("textSize").dataset.state === "conflict" && /changed/i.test(txt("textSize")) && row("density").dataset.state === "applied" && row("sandbox").dataset.state === "refused"
               && JSON.stringify(changed) === '["density"]' && after.density === "compact" && after.textSize === "s" && after.sandbox === undefined && receipt.includes("1"),
             detail: JSON.stringify({ shown, changed, receipt, states: ["textSize", "density", "sandbox"].map((k) => row(k) && row(k).dataset.state) }) };` },
  ...[[{}, true], [{ preset: "contrast" }, false]].map(([extra, on]) => ({ name: "the translucent sidebar switch lets the desktop show behind the sidebar" + (on ? "" : " (never with High contrast)"),
    cfg: { settings: extra }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="appearance"]')); __q('[data-tab="appearance"]').click();
    const sw = await __until(() => __q("#set-vibrancy")); if (sw) sw.click();
    const asked = await __until(() => __calls.some((x) => x.cmd === "set_vibrancy" && x.args.on === ${on}));
    if (${on}) await __until(() => getComputedStyle(document.body).backgroundColor === "rgba(0, 0, 0, 0)");   // it fades
    const html = document.documentElement.hasAttribute("data-vibrancy"), body = getComputedStyle(document.body).backgroundColor;
    const side = getComputedStyle(__q("#sidebar")).backgroundColor, alpha = /rgba?\\([^)]*,\\s*0?\\.\\d+\\)|\\/ 0?\\.\\d+\\)/.test(side);
    // the app's WebKit does not know prefers-reduced-transparency: a vibrancy rule inside that query never applies there
    const gated = [...document.styleSheets].flatMap((x) => [...x.cssRules]).some((r) => r.media && /transparency/.test(r.conditionText) && r.cssText.includes("data-vibrancy"));
    const ok = !gated && (${on} ? !!asked && html && body === "rgba(0, 0, 0, 0)" && alpha : !!asked && !html && body !== "rgba(0, 0, 0, 0)");
    return { ok, detail: JSON.stringify({ gated, sw: !!sw, asked: !!asked, html, body, side, calls: __calls.filter((x) => x.cmd === "set_vibrancy").map((x) => x.args) }) };` })),
];
