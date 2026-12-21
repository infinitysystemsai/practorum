// the keys that stop every agent from any app: the entry in Settings → Shortcuts, and the texts that name the keys.
import fs from "node:fs"
import { asTable, refused } from "../../ui/src/lib/stop-keys.ts"
// computer use on Windows is there once COMPUTER in platform.ts is more than the Mac
const ON_WINDOWS = !/export const COMPUTER = MAC\s*$/m.test(fs.readFileSync(new URL("../../ui/src/lib/platform.ts", import.meta.url), "utf8"));

// window.__stopKeys is what the core says: the keys, and whether they work now.

export const stub = `
    case "stop_keys": return window.__stopKeys || { keys: "ctrl+alt+.", now: "idle" };
    case "set_stop_keys": if (window.__stopKeysFail) throw window.__stopKeysFail; return null;`;

// which keys can be chosen, and why not; the core's test has the same table (src-tauri/src/desk/hotkey.rs)
const CASES = JSON.parse(fs.readFileSync(new URL("../stop-keys.json", import.meta.url), "utf8"))
const LABEL = "Stop every agent in your apps, from any app";
const KEYS = `
  const press = (test) => { const p = test.split("+"), key = p.pop();
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, metaKey: p.includes("meta"), shiftKey: p.includes("shift"), ctrlKey: p.includes("ctrl"), altKey: p.includes("alt") })); };
  const says = (keys, now, choice = keys, words) => { window.__stopKeys = { keys, now, choice, words }; __on["stop-keys-changed"]?.({ payload: null }); };
  const told = () => __calls.filter((x) => x.cmd === "set_stop_keys").map(({ args: { n, ...x } }) => JSON.stringify(x)), last = () => told().pop();
  const entry = () => __q('#shortcut-settings [data-shortcut="stop-everywhere"]'), text = () => entry().textContent, clash = () => __q("#shortcut-clash")?.textContent || "";
  const recording = () => document.documentElement.hasAttribute("data-recording-key"), pauses = () => __calls.filter((x) => x.cmd === "pause_stop_keys").map((x) => x.args.on).join();
  const toKeys = async () => { __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="shortcuts"]')); __q('[data-tab="shortcuts"]').click(); await __until(entry); };
  const record = async () => { __q("#shortcut-change-stop-everywhere").click(); await __until(recording); };
`;
const DIALOG = `__q("#chat-tools").click(); await __until(() => __q('[data-tool="computer"]')); __q('[data-tool="computer"]').click(); await __until(() => __q("#computer-dialog"));`;
const none = `{"on":true,"keys":null}`;

export default (h) => [
  { name: "stop keys: the entry changes, turns off and resets as the others, and the core hears each choice, also the one at the start", cfg: {}, body: `
    ${KEYS} const r = {};
    r.start = await __until(() => last() === ${JSON.stringify(none)}); await toKeys(); r.shown = text().includes(${JSON.stringify(LABEL)}) && text().includes("⌃⌥.");
    await record(); press("meta+shift+u"); r.change = await __until(() => last() === '{"on":true,"keys":"meta+shift+u"}') && text().includes("⌘⇧U");
    __q("#shortcut-stop-everywhere").click(); r.off = await __until(() => last() === '{"on":false,"keys":"meta+shift+u"}');
    __q("#shortcut-stop-everywhere").click(); r.on = await __until(() => last() === '{"on":true,"keys":"meta+shift+u"}');
    __q("#shortcut-reset-stop-everywhere").click(); r.reset = await __until(() => last() === ${JSON.stringify(none)} && text().includes("⌃⌥."));
    window.__stopKeysFail = "no space left"; await record(); press("ctrl+F6"); r.fail = await __until(() => document.body.textContent.includes("no space left"));
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify({ ...r, told: told() }) };` },
  { name: "stop keys: kept keys and a turned-off entry go to the core when the app starts", cfg: { settings: { shortcutsOff: ["stop-everywhere"], shortcutKeys: { "stop-everywhere": "ctrl+F6" } } }, body: `
    ${KEYS} const ok = await __until(() => last() === '{"on":false,"keys":"ctrl+F6"}'); return { ok, detail: told().join(" ") };` },
  { name: "stop keys: refused are keys of another entry or the system, keys without ⌃, ⌥ or ⌘, and keys that type a character or that no app can register", cfg: {}, body: `
    ${KEYS} await toKeys(); await record(); const r = {}, first = told().length;
    const says2 = async (test, want) => { press(test); r[test] = await __until(() => clash().includes(want), 1500) || clash(); press("meta+q"); await __until(() => clash().startsWith("The system")); };
    await says2("meta+k", "Search runs, chats and commands"); await says2("shift+K", "Control, Option or Command"); await says2("F5", "Control, Option or Command"); await says2("shift+F5", "Control, Option or Command");
    await says2("alt+®", "cannot stop"); await says2("alt+k", "cannot stop"); await says2("ctrl+shift+>", "cannot stop"); await says2("meta+.", "The system");
    r.still = recording() && told().length === first; press("Escape"); await __until(() => !recording());
    // and the other way round: another entry cannot get these keys
    __q("#shortcut-change-inbox").click(); await __until(recording); press("ctrl+alt+."); r.other = await __until(() => clash().includes(${JSON.stringify(LABEL)}));
    return { ok: Object.values(r).every((x) => x === true), detail: JSON.stringify(r) };` },
  { name: "stop keys: each case of the shared table is kept or refused, with the right reason", cfg: {}, body: `
    ${KEYS} await toKeys(); const cases = ${JSON.stringify(CASES)}, wrong = [];
    const WHY = { system: "The system or the app keeps this key", modifier: "it needs Control, Option or Command", types: "cannot stop the agents from any app" };
    const saved = () => (JSON.parse(localStorage.getItem("practorum.settings") || "{}").shortcutKeys || {})["stop-everywhere"];
    for (const [keys, why] of cases) {   // the third one, if there is one, is the reason off the Mac
      const none = __q("#shortcut-reset-stop-everywhere"); if (none) { none.click(); await __until(() => !saved()); }
      await record(); press(keys); await __until(() => clash() || saved() || !recording(), 1500);
      const ok = why ? clash().includes(WHY[why]) && !saved() : !clash() && (saved() === keys || (keys === "ctrl+alt+." && !recording()));
      if (!ok) wrong.push(keys + ": " + (clash() || saved()));
      if (recording()) { press("Escape"); await __until(() => !recording()); }
    }
    return { ok: cases.length > 20 && !wrong.length, detail: wrong.join(" ; ") || cases.length + " cases" };` },
  { name: "stop keys: the rule off the Mac has the same table, and Ctrl is what the other entries call ⌘", cfg: {}, body: (() => {
    const wrong = CASES.filter((c) => refused(c[0], false) !== c.at(-1) || refused(c[0], true) !== c[1]).map((c) => c[0]);
    const named = ["ctrl+F6", "ctrl+shift+F6", "ctrl+alt+.", "alt+F5"].map(asTable).join(" ");
    return `return ${JSON.stringify({ ok: !wrong.length && named === "meta+F6 meta+shift+F6 ctrl+alt+. alt+F5", detail: wrong.join(" ; ") + " " + named })};` })() },
  // says nothing until computer use is there on Windows, and fails when it is and the entry is missing
  { name: "stop keys on Windows: they are kept as pressed, shown with their names, and the settings say why Shift is added", cfg: { platform: "Win32", axe: true }, body: `
    ${h.desk} ${h.axeScan} ${KEYS} __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="shortcuts"]')); __q('[data-tab="shortcuts"]').click(); await __until(() => __q("#shortcut-settings"));
    if (!entry()) return { ok: ${!ON_WINDOWS}, detail: "no entry for the stop keys; computer use on Windows: ${ON_WINDOWS}" };
    const r = {}, names = () => [...entry().querySelectorAll('[data-slot="kbd"]')].map((k) => k.textContent).join(" "), note = () => __q("#stop-keys-shift")?.textContent || "";
    r.names = names() === "Ctrl Alt ."; says("ctrl+alt+shift+.", "works", "ctrl+alt+."); window.__stopKeys.shift = true; __on["stop-keys-changed"]({ payload: null });
    r.why = await __until(() => note().includes("so Shift is added") && names() === "Ctrl Alt Shift ."); await scan("shift");
    const no = async (test, want) => { press(test); r[test] = await __until(() => clash().includes(want), 1500) || clash(); press("k"); await __until(() => clash().includes("needs Ctrl or Alt")); };
    await record(); await no("meta+shift+u", "The system"); await no("ctrl+.", "The system"); await no("ctrl+1", "Runs"); await no("ctrl+alt+F12", "The system");
    press("ctrl+F6"); r.change = await __until(() => last() === '{"on":true,"keys":"ctrl+F6"}') && names() === "Ctrl F6" && !note();
    __q("#shortcut-change-inbox").click(); await __until(recording); press("ctrl+F6"); r.other = await __until(() => clash().includes(${JSON.stringify(LABEL)})); press("Escape");
    says("ctrl+F6", "types"); r.types = await __until(() => text().includes("These keys type a character on one of your keyboards. Choose other keys."));
    return { ok: Object.values(r).every((x) => x === true) && !found.length, detail: JSON.stringify({ ...r, found }) };` },
  { name: "stop keys: each call of the window has a higher number than the one before, so the core can ignore one that was overtaken", cfg: {}, body: `
    ${KEYS} await toKeys(); await record(); press("meta+shift+u"); await __until(() => told().length > 1); __q("#shortcut-stop-everywhere").click(); await __until(() => told().length > 2);
    const n = __calls.filter((x) => /^(set|pause)_stop_keys$/.test(x.cmd)).map((x) => x.args.n);
    return { ok: n.length > 4 && n.every((x, i) => Number.isInteger(x) && (!i || x > n[i - 1])), detail: n.join() };` },
  { name: "stop keys: where the keys need Shift on this keyboard, the bar, the dialog, the entry and the sheet say so", cfg: {}, body: `
    ${h.desk} ${KEYS} const r = {}; rows(row()); await __until(() => __q("#chat-computer-bar")); says("ctrl+alt+shift+.", "works", "ctrl+alt+.");
    r.bar = await __until(() => __q("#chat-computer-bar").textContent.includes("⌃⌥⇧. stops every agent"));
    __key(document.body, "/", true); r.sheet = await __until(() => __q('#shortcuts [data-shortcut="stop-everywhere"]')?.textContent.includes("⌃⌥⇧."));
    __key(document.activeElement, "Escape"); await __until(() => !__q("#shortcuts"));
    await toKeys(); r.entry = await __until(() => text().includes("⌃⌥⇧."));
    // another choice shows at once, before the core has an answer for it
    await record(); press("ctrl+F6"); r.next = await __until(() => text().includes("⌃F6"));
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify({ ...r, entry2: text() }) };` },
  { name: "stop keys: they do nothing while a shortcut is recorded, for any entry, and come back after it, also when the window is left", cfg: {}, body: `
    ${KEYS} await toKeys(); const r = {};
    __q("#shortcut-change-inbox").click(); r.off = await __until(() => pauses() === "true"); press("Escape"); r.on = await __until(() => pauses() === "true,false");
    await record(); r.again = await __until(() => pauses() === "true,false,true"); r.renewed = await __until(() => pauses() === "true,false,true,true", 8000);
    dispatchEvent(new Event("blur")); r.left = await __until(() => !recording() && pauses() === "true,false,true,true,false");
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify({ ...r, pauses: pauses() }) };` },
  { name: "stop keys: the entry says when another app has the keys, only while it is on", cfg: { axe: true }, body: `
    ${h.axeScan} ${KEYS} await toKeys(); const r = {}, says1 = (w) => __until(() => text().includes(w)), silent = () => __until(() => !__q("#stop-keys-note"));
    r.idle = await silent(); says("ctrl+alt+.", "taken"); r.taken = await says1("Another app uses these keys"); await scan("taken");
    says("ctrl+alt+.", "works"); r.works = await silent(); says("ctrl+alt+.", "failed"); r.failed = await says1("These keys do not work on this keyboard. Choose other keys.");
    says("ctrl+alt+.", "refused"); r.refused = await says1("Your desktop does not give these keys to Practorum. To stop the agents, click Stop");
    __q("#shortcut-stop-everywhere").click(); r.turnedOff = await silent();
    return { ok: Object.values(r).every(Boolean) && !found.length, detail: JSON.stringify({ ...r, found }) };` },
  { name: "stop keys: the bar and the dialog name the real keys, and only while they work", cfg: {}, body: `
    ${h.desk} ${KEYS} const r = {}, bar = () => __q("#chat-computer-bar").textContent, dialog = () => __q("#computer-stop-how")?.textContent || "";
    rows(row()); await __until(() => bar().includes("Working in")); r.idle = !bar().includes("⌃");
    says("ctrl+alt+.", "works"); r.bar = await __until(() => bar().includes("⌃⌥. stops every agent"));
    says("ctrl+F6", "works"); r.real = await __until(() => bar().includes("⌃F6 stops every agent"));
    says("Ctrl+Alt+Full Stop", "works", "ctrl+alt+.", true); r.words = await __until(() => bar().includes("Ctrl+Alt+Full Stop stops every agent")); says("ctrl+F6", "works");
    ${DIALOG} r.dialog = await __until(() => dialog() === "Click Stop in the chat, press ⌘. in Practorum, or ⌃F6 in any app.");
    says("ctrl+F6", "taken"); r.taken = await __until(() => !bar().includes("⌃") && dialog() === "Click Stop in the chat, or press ⌘. in Practorum.");
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify({ ...r, barSays: bar(), dialogSays: dialog() }) };` },
  { name: "a stop from the menu bar or the keys that went wrong is said in the window", cfg: {}, body: `
    await __until(() => __on["stop-failed"]); __on["stop-failed"]({ payload: "the chat's file cannot be written" });
    const ok = await __until(() => document.body.textContent.includes("Stopped, but something went wrong: the chat's file cannot be written"));
    return { ok, detail: "" };` },
  // pictures for the review: SHOTS=dir FILE=desk-stop-keys node tests/ui-check.mjs
  ...["light", "dark"].flatMap((theme) => [
    ["default", "", ""], ["taken", "", `says("ctrl+alt+.", "taken"); await __until(() => __q("#stop-keys-note"));`],
    ["keyboard", "", `says("ctrl+alt+.", "failed"); await __until(() => __q("#stop-keys-note"));`], ["shift", "", `says("ctrl+alt+shift+.", "works", "ctrl+alt+."); await __until(() => text().includes("⇧"));`],
    ["changed", "meta+shift+u", ""], ["off", "off", ""],
    ["recording", "", "await record();"], ["refused", "", `await record(); press("shift+K"); await __until(clash);`], ["clash", "", `await record(); press("meta+k"); await __until(clash);`],
  ].map(([shot, set, go]) => ({ name: `screen: stop keys ${shot} (${theme})`, shot: `stop-keys-${shot}-${theme}`,
    cfg: { width: 1100, height: 520, settings: { theme, ...(set === "off" ? { shortcutsOff: ["stop-everywhere"] } : set ? { shortcutKeys: { "stop-everywhere": set } } : {}) } },
    body: `${KEYS} await toKeys(); entry().scrollIntoView({ block: "center" }); ${go} await __sleep(500); return { ok: true, detail: "" };` })).concat([
    { name: `screen: stop keys in the bar (${theme})`, shot: `stop-keys-bar-${theme}`, cfg: { width: 1100, height: 520, settings: { theme } }, body: `
      ${h.desk} ${KEYS} rows(row()); says("ctrl+alt+.", "works"); await __until(() => __q("#chat-computer-bar .computer-keys")); await __sleep(500); return { ok: true, detail: "" };` },
    { name: `screen: stop keys in the dialog (${theme})`, shot: `stop-keys-dialog-${theme}`, cfg: { width: 1100, height: 900, settings: { theme } }, body: `
      ${h.desk} ${KEYS} rows(row()); says("ctrl+alt+.", "works"); ${DIALOG} await __sleep(500); return { ok: true, detail: "" };` },
  ])),
];
