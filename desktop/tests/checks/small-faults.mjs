// Small faults of the UI, 2026-12-22: one check for each.
const PASTE = `const paste = (el, types) => { const dt = new DataTransfer(); for (const [k, v] of Object.entries(types)) dt.setData(k, v);
  el.focus(); el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true })); };`;
const CARD = (changes) => "```practorum-card\n" + JSON.stringify({ type: "setting", changes }) + "\n```";

export default (h) => [
  { name: "a path with a line and a column in a reply opens the file at the line", cfg: { chatCwd: "/demo", chatTail: [{ event: "agent_message", text: "It fails at `src/app.py:2:5`, see also `src/app.py:1-2`." }] }, body: `
    ${h.toChat} const ref = await __until(() => [...document.querySelectorAll(".ref-link")].find((x) => x.textContent === "src/app.py:2"));
    if (!ref) return { ok: false, detail: "no link" };
    ref.click(); const mark = await __until(() => __q("#preview-line-mark"));
    const read = __calls.filter((x) => x.cmd === "read_file").pop(), refs = [...document.querySelectorAll(".ref-link")].map((x) => x.dataset.path).join();
    return { ok: refs === "src/app.py,src/app.py" && !!mark && mark.dataset.line === "2" && read.args.path === "src/app.py", detail: JSON.stringify({ refs, line: mark && mark.dataset.line }) };` },
  { name: "a pasted table cell with line breaks stays one row", cfg: {}, body: `
    ${PASTE} ${h.toChat} const box = await __until(() => __q("#chat-input"));
    paste(box, { "text/html": "<table><tr><th>k</th><th>v</th></tr><tr><td>one<br>two</td><td><p>a</p><p>b</p></td></tr></table>", "text/plain": "k v" });
    await __until(() => box.value.includes("two"));
    return { ok: box.value.trim() === "| k | v |\\n| --- | --- |\\n| one two | a b |", detail: JSON.stringify(box.value) };` },
];
