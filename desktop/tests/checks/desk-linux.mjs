// computer use on Linux: in the chat menu, marked "limited", with what works on X11 and on Wayland as the live tests measured
// it (system.rs `limits`), what the user must do for Chrome and Electron apps, and "Choose its window" only on Wayland.

// what the core says (system.rs `limits`), shortened
const X11 = ["In the background the agent can press and set the text of fields in GTK and Qt apps and in Firefox, and scroll only in Firefox. Typing, keys and clicks at a point need your mouse.",
  "Chrome, VS Code and other Electron apps show their controls only when they were started with --force-renderer-accessibility, and then the agent can only press. To use them, close them and start them that way.",
  "Linux asks no permission for this: an agent that runs without the sandbox can reach your apps past these questions."]
const WAYLAND = ["On Wayland the agent cannot use your mouse: it can press and set the text of fields in GTK and Qt apps, but not type, press keys, scroll or click at a point.",
  "Pictures only of a window you choose with “Choose its window” beside the app. Without one the agent works with the names of buttons and fields.",
  "Chrome, VS Code and other Electron apps show their controls only when they were started with --force-renderer-accessibility, and then the agent can only press. To use them, close them and start them that way.",
  "The keys that stop it from any app need GNOME 48 or later, or KDE. Elsewhere click Stop in the chat or in the tray."]

const DIALOG = `__q("#chat-tools").click(); await __until(() => __q('[data-tool="computer"]')); __q('[data-tool="computer"]').click(); await __until(() => __q("#computer-dialog .computer-app"));`;
// a chat with computer use on for the Text Editor; `shares` only where the desktop needs a chosen window (desk/mod.rs `desk_confirmed`)
const START = (h, sys) => `${h.desk} window.__here = { available: true, mouse: ${sys === "x11"}, limited: ${JSON.stringify(sys === "x11" ? X11 : WAYLAND)}, missing: [] };
  __comp.c1 = { on: true, apps: ["Text Editor"] }; __desk.known = { on: true, apps: ["Text Editor"], open: [], more: 0${sys === "x11" ? "" : ", shares: [false]"} };
  window.__stopKeys = { keys: "ctrl+alt+.", now: "works", choice: "ctrl+alt+." }; __on["stop-keys-changed"]?.({ payload: null }); ${h.toChat}`;
const MAC_WORDS = /\bMac\b|macOS|System Settings|Safari|\bNotes\b|Notepad|Command Prompt|administrator|[⌘⌥⌃⇧]/;
const LIMITED = (lines) => `await __until(() => [...document.querySelectorAll("#computer-limited li")].map((l) => l.textContent).join("|") === ${JSON.stringify(lines.join("|"))})`;

export default (h) => [
  ...[["x11", "light", 1100], ["x11", "dark", 1100], ["x11", "narrow", 480], ["wayland", "light", 1100], ["wayland", "narrow", 480]].map(([sys, look, width]) => ({
    name: `computer use on Linux, ${sys} (${look}): the chat menu has it, marked limited; the dialog lists what works there, what to do for Chrome and Electron apps, and has “Choose its window” only on Wayland`,
    cfg: { platform: "Linux x86_64", axe: true, width, height: 900, settings: { theme: look === "dark" ? "dark" : "light" } }, body: `
    ${h.axeScan} ${START(h, sys)} ${DIALOG} const r = {}, d = () => __q("#computer-dialog");
    r.label = __q("#computer-limited-label")?.textContent === "Limited" && !!__q("#computer-limited-label").closest("label[for=computer-on]");
    r.limited = ${LIMITED(sys === "x11" ? X11 : WAYLAND)};
    r.asked = __calls.filter((x) => x.cmd === "computer_here").length === 1 && !__q("#computer-perms") && !__q("#computer-first-picture") && !__q("#computer-missing");
    r.chrome = d().textContent.includes("started with --force-renderer-accessibility");
    r.window = ${sys === "x11" ? `!__q(".computer-window")` : `await __until(() => __q(".computer-window")?.textContent === "Choose its window")`};
    r.never = /apps run by an interpreter, such as Python scripts/.test(d().textContent) && /Terminal and other terminals/.test(d().textContent);
    r.mouse = d().textContent.includes("before it uses your mouse") === ${sys === "x11"};
    r.stop = await __until(() => __q("#computer-stop-how")?.textContent === "Click Stop in the chat, press Ctrl+. in Practorum, or Ctrl+Alt+. in any app.");
    r.words = !${MAC_WORDS}.test(d().textContent) || d().textContent.match(${MAC_WORDS})[0];
    await scan("dialog");
    return { ok: Object.values(r).every((x) => x === true) && !found.length, detail: JSON.stringify({ ...r, found, text: d().textContent.slice(0, 400) }) };` })),
  { name: "computer use on Linux: with no app yet the dialog names Linux apps as examples", cfg: { platform: "Linux x86_64" }, body: `
    ${START(h, "x11")} __comp.c1 = { on: false, apps: [] }; __desk.known = { on: false, apps: [], open: [], more: 0 };
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="computer"]')); __q('[data-tool="computer"]').click(); await __until(() => __q("#computer-dialog"));
    const ok = await __until(() => __q("#computer-dialog").textContent.includes("for example Text Editor or Firefox"));
    return { ok, detail: __q("#computer-dialog").textContent.slice(0, 300) };` },
  ...[["the Mac", {}], ["Windows", { platform: "Win32" }]].map(([on, cfg]) => ({ name: `computer use on ${on}: no “limited” label`, cfg, body: `
    ${START(h, "x11")} ${DIALOG} await __sleep(300); return { ok: !!__q("#computer-on") && !__q("#computer-limited-label"), detail: "" };` })),
  // pictures for the review: SHOTS=dir FILE=desk-linux node tests/ui-check.mjs
  ...[["x11", "light", 1100], ["x11", "dark", 1100], ["wayland", "narrow", 480]].map(([sys, look, width]) => ({ name: `screen: computer use on Linux, ${sys} (${look})`, shot: `computer-linux-${sys}-${look}`,
    cfg: { platform: "Linux x86_64", width, height: 900, settings: { theme: look === "dark" ? "dark" : "light" } }, body: `
      ${START(h, sys)} ${DIALOG} await __until(() => __q("#computer-limited")); await __sleep(500); return { ok: true, detail: "" };` })),
];
