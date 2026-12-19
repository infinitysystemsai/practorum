// Checks of the 2026-12-14 audit fixes on the Automations page: the default export gets the helpers of ui-check.mjs.
export default (h) => {
  // the fake core answers `cmd` with `fn(args)` from here on (a throw is an engine error)
  const answer = (cmd, fn) => `{ const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (c, a) => c === "${cmd}" ? (${fn})(a) : orig(c, a); }`;
  return [
    { name: "audit: an edit of one automation's notes does not carry over to the next automation opened", cfg: { autos: h.AUTOS }, body: `
      ${h.toAutos} __q('.auto-row[data-name="nightly"] .auto-open').click(); await __until(() => __q("#auto-notes-edit"));
      __q("#auto-notes-edit").click(); const box = await __until(() => __q("#auto-notes-text")); __set(box, "nightly only"); await __sleep(20);
      __q('.auto-row[data-name="hook"] .auto-open').click();
      const reset = await __until(() => __q("#auto-notes-edit") && !__q("#auto-notes-text"));
      return { ok: !!box && reset && __count("automation_notes_set") === 0, detail: JSON.stringify({ reset, text: (__q("#auto-notes-text") || {}).value }) };` },
    { name: "audit: Ask before building shows on and cannot be turned off for webhook, GitHub and Slack automations, and says why", cfg: { autos: h.AUTOS }, body: h.PICK + `
      ${h.toAutos} __q("#auto-new").click(); await __until(() => __q("#auto-ask"));
      const off = __q("#auto-ask"); off.click(); await __sleep(20); const cronOff = __sw("#auto-ask") === "false" && !off.disabled;
      await pick("#auto-kind", "On a web request");
      const forced = await __until(() => __sw("#auto-ask") === "true" && __q("#auto-ask").disabled && __q("#auto-ask-why").textContent.includes("Always on"));
      await pick("#auto-kind", "On a schedule"); const back = await __until(() => __sw("#auto-ask") === "false" && !__q("#auto-ask").disabled);
      return { ok: cronOff && forced && back, detail: JSON.stringify({ cronOff, forced, back, why: (__q("#auto-ask-why") || {}).textContent }) };` },
    { name: "audit: the page reads its automations again while a run of one is working", cfg: { autos: [{ ...h.AUTOS[0], running: true }, h.AUTOS[1]] }, body: `
      ${h.toAutos} const first = __count("list_automations");
      const again = await __until(() => __count("list_automations") > first, 7000);
      return { ok: again, detail: JSON.stringify({ first, now: __count("list_automations") }) };` },
    { name: "audit: an engine error listing the automations or reading the events is shown, not an empty page", cfg: { autos: h.AUTOS }, body: `
      ${answer("list_automations", "() => { throw 'the automations list cannot be read' }")}
      practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click();
      const shown = await __until(() => (__q("#autos-err") || {}).textContent?.includes("cannot be read"));
      const noEmpty = !document.body.textContent.includes("No automations yet");
      return { ok: shown && noEmpty, detail: JSON.stringify({ shown, noEmpty }) };` },
    { name: "audit: the events tab shows the engine's error when the history cannot be read", cfg: { autos: h.AUTOS }, body: `
      ${answer("automation_history", "() => { throw 'history unreadable' }")}
      ${h.toAutos} __q('.auto-row[data-name="nightly"] .auto-open').click(); await __until(() => __q('[data-tab="events"]'));
      __q('[data-tab="events"]').click();
      const shown = await __until(() => (__q("#auto-hist-err") || {}).textContent?.includes("history unreadable"));
      return { ok: shown, detail: (__q("#auto-hist") || {}).textContent };` },
    { name: "audit: a new track made for an automation that could not be saved is deleted again", cfg: { autos: h.AUTOS, ...h.WS_CFG }, body: h.PICK + `
      ${answer("create_automation", "() => { throw 'github: watch one of issue, pr' }")}
      ${h.toAutos} __q("#auto-new").click(); await __until(() => __q("#auto-track"));
      __set(__q("#auto-name"), "ci-green"); __set(__q("#auto-brief"), "Keep CI green");
      await pick("#auto-track", "New track"); __q("#auto-add").click();
      const said = await __until(() => (__q("#auto-err") || {}).textContent?.includes("watch one of"));
      const made = __calls.find((x) => x.cmd === "create_track");
      const gone = await __until(() => __calls.some((x) => x.cmd === "delete_track" && made && x.args.id === "e" + (${JSON.stringify((h.WS_CFG.tracks || []).length + 1)})));
      const chat = __calls.some((x) => x.cmd === "delete_chat" && x.args.id === "c1");
      return { ok: said && !!made && gone && chat, detail: JSON.stringify({ said, made: !!made, gone, chat, calls: __calls.filter((x) => /track|delete_chat/.test(x.cmd)).map((x) => [x.cmd, x.args]) }) };` },
  ];
};
