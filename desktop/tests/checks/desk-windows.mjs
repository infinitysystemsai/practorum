// computer use on Windows: the chat menu, and a dialog that says what works there (computer.rs `computer_here`), with the
// keys and words of Windows. The Mac's dialog stays as it was.

// what the core says on Windows (system.rs `limits`), shortened
const LIMITED = ["Apps that run as administrator: Windows does not let Practorum see or use them.",
  "Browsers and Electron apps, such as Edge and VS Code: the agent can set a field's text and press, but not type or press Return there; for that it needs your mouse.",
  "Windows asks no permission for this: an agent that runs without the sandbox can reach your apps past these questions."]
export const stub = `
    case "computer_here": return window.__here || { available: true, mouse: true, limited: ${JSON.stringify(LIMITED)}, missing: [] };`;

const DIALOG = `__q("#chat-tools").click(); await __until(() => __q('[data-tool="computer"]')); __q('[data-tool="computer"]').click(); await __until(() => __q("#computer-dialog"));`;
// a chat with computer use off and no app yet, and keys that work
const START = (h) => `const deskOrig = __TAURI__.core.invoke;
  __TAURI__.core.invoke = (cmd, args) => cmd === "desk_confirmed" ? Promise.resolve({ on: false, apps: [], open: [], more: 0 }) : deskOrig(cmd, args); ${h.toChat}
  window.__stopKeys = { keys: "ctrl+alt+.", now: "works", choice: "ctrl+alt+." }; __on["stop-keys-changed"]?.({ payload: null });`;
const MAC_WORDS = /\bMac\b|macOS|System Settings|Safari|\bNotes\b|[⌘⌥⌃⇧]/;

export default (h) => [
  ...[["light", 1100], ["dark", 1100], ["narrow", 480]].map(([look, width]) => ({ name: `computer use on Windows (${look}): the chat menu has it; the dialog has no permissions of the Mac, lists what does not work there, names Windows apps and the keys as pressed there`,
    cfg: { platform: "Win32", axe: true, width, height: 900, settings: { theme: look === "dark" ? "dark" : "light" } }, body: `
    ${h.axeScan} ${START(h)} ${DIALOG} const r = {}, d = () => __q("#computer-dialog");
    r.limited = await __until(() => [...document.querySelectorAll("#computer-limited li")].map((l) => l.textContent).join("|") === ${JSON.stringify(LIMITED.join("|"))});
    r.asked = __calls.filter((x) => x.cmd === "computer_here").length === 1;
    r.noPerms = !__q("#computer-perms") && !__q("#computer-first-picture") && !__q("#computer-missing");
    r.stop = await __until(() => __q("#computer-stop-how")?.textContent === "Click Stop in the chat, press Ctrl+. in Practorum, or Ctrl+Alt+. in any app.");
    r.examples = d().textContent.includes("for example Notepad or Edge");
    r.never = /Command Prompt, PowerShell.*apps that run as administrator and Practorum itself/.test(d().textContent);
    r.mouse = d().textContent.includes("before it uses your mouse");
    r.switch = await __until(() => __sw("#computer-on") === "false" && !__q("#computer-on").matches("[data-disabled], :disabled"));
    r.words = !${MAC_WORDS}.test(d().textContent) || d().textContent.match(${MAC_WORDS})[0];
    await scan("dialog");
    return { ok: Object.values(r).every((x) => x === true) && !found.length, detail: JSON.stringify({ ...r, found, stop: __q("#computer-stop-how")?.textContent }) };` })),
  { name: "computer use on Windows: what the user must do first is said above the switch, the mouse is not promised where there is none, and without a driver the switch stays off", cfg: { platform: "Win32" }, body: `
    window.__here = { available: true, mouse: false, limited: [], missing: ["Turn on the accessibility of the desktop, then open the apps again."] };
    ${START(h)} ${DIALOG} const r = {}, d = () => __q("#computer-dialog");
    r.missing = await __until(() => __q("#computer-missing")?.textContent === "Turn on the accessibility of the desktop, then open the apps again.");
    r.noMouse = !d().textContent.includes("before it uses your mouse") && !__q("#computer-limited");
    __key(document.activeElement, "Escape"); await __until(() => !d());
    window.__here = { available: false, mouse: false, limited: [], missing: ["Computer use does not work on Windows yet."] }; ${DIALOG}
    r.off = await __until(() => __q("#computer-missing")?.textContent === "Computer use does not work on Windows yet." && __q("#computer-on").matches("[data-disabled], :disabled"));
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },
  { name: "computer use on the Mac: the dialog keeps its permissions and its words, and does not ask what works here", cfg: {}, body: `
    ${START(h)} ${DIALOG} const r = {}, d = () => __q("#computer-dialog");
    r.perms = !!(await __until(() => __q("#computer-perms"))) && !!__q("#computer-first-picture");
    r.words = d().textContent.includes("for example Safari or Notes") && d().textContent.includes("Let the agent use this Mac") && d().textContent.includes("Keychain Access");
    r.none = !__q("#computer-limited") && !__q("#computer-missing") && !__calls.some((x) => x.cmd === "computer_here");
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },
  // pictures for the review: SHOTS=dir FILE=desk-windows node tests/ui-check.mjs
  ...[["light", 1100, 900], ["dark", 1100, 900], ["narrow", 480, 900]].map(([look, width, height]) => ({ name: `screen: computer use on Windows (${look})`, shot: `computer-windows-${look}`,
    cfg: { platform: "Win32", width, height, settings: { theme: look === "dark" ? "dark" : "light" } }, body: `
      ${START(h)} ${DIALOG} await __until(() => __q("#computer-limited")); await __sleep(500); return { ok: true, detail: "" };` })),
];
