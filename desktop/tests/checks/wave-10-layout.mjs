// wave-10-layout checks: the default export gets the helpers of ui-check.mjs and returns its checks.
export default (h) => [
  { name: "the palette's scope row shows every tab and the whole Tab hint on one line", cfg: {}, body: `
    await practorum.openPalette(); const hint = await __until(() => __q("#pal-tab-hint"));
    const row = __q("#pal-tabs").getBoundingClientRect(), box = hint.getBoundingClientRect(), tabs = [...document.querySelectorAll("[data-pal-tab]")].map((b) => b.getBoundingClientRect());
    const ok = box.height < 20 && box.right <= row.right && tabs.every((b) => b.right <= box.left && b.height < 30);
    return { ok, detail: JSON.stringify({ text: hint.textContent, row: [row.left, row.right], hint: [box.left, box.right, box.height], last: tabs.at(-1).right }) };` },
  { name: "Stats shows its days in English", cfg: { stats: h.STATS }, body: `
    __q('.mtab[data-mode="stats"]').click(); const cell = await __until(() => __q('#stats-days [data-day="2026-11-01"]'));
    const title = cell ? cell.title : "", want = new Date("2026-11-01T00:00:00Z").toLocaleDateString("en-US", { month: "short", day: "numeric", timeZone: "UTC" });
    return { ok: title.startsWith(want + ":") && want.includes("Nov 1"), detail: JSON.stringify({ title, want, lang: navigator.language }) };` },
  { name: "no select in Settings cuts its chosen value", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("[data-tab]"));
    const cut = [];
    for (const tab of [...document.querySelectorAll("[data-tab]")].map((b) => b.dataset.tab)) {
      __q('[data-tab="' + tab + '"]').click(); await __sleep(250);
      for (const v of document.querySelectorAll('[data-slot="select-value"]'))
        if (v.offsetParent && v.scrollWidth > v.clientWidth + 1) cut.push(tab + " " + (v.closest("[id]") || {}).id + ": " + v.textContent);
    }
    return { ok: !cut.length, detail: cut.join(" ; ") };` },
  { name: "a track's auto-fix limit field shows its whole placeholder", cfg: h.WS_CFG, body: `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('[data-tab="ws-settings"]')); __q('[data-tab="ws-settings"]').click();
    const f = await __until(() => __q("#ws-autofix-daily")), cs = getComputedStyle(f);
    const span = document.body.appendChild(Object.assign(document.createElement("span"), { textContent: f.placeholder }));
    span.style.font = cs.font; span.style.position = "absolute"; span.style.whiteSpace = "pre"; const text = span.getBoundingClientRect().width; span.remove();
    // room for the text: the field less its padding and the number spinner (about 16px)
    const room = f.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight) - 16;
    return { ok: text <= room, detail: JSON.stringify({ placeholder: f.placeholder, text, room }) };` },
  { name: "Add project with a long folder path keeps the dialog its width: the path is cut, the name field and Add stay whole", cfg: { pickDir: "/Users/someone/Projects/clients/a-very-long-client-name/monorepo/packages/some-deeply-nested-package-name/repo" }, body: `
    __q("#repo").click(); await __until(() => __q("#add-project")); __q("#add-project").click();
    const d = await __until(() => __q("#project-dialog")), box = d.getBoundingClientRect();
    const inside = ["#project-name", "#project-save"].map((s) => __q(s).getBoundingClientRect()).every((r) => r.right <= box.right && r.left >= box.left);
    return { ok: d.scrollWidth <= d.clientWidth && inside, detail: JSON.stringify({ scroll: d.scrollWidth, client: d.clientWidth, inside }) };` },
  { name: "Settings scrolls in its own pane only: the page around it never scrolls", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("[data-tab]"));
    const main = __q("#main-view"), outer = [];
    for (const tab of [...document.querySelectorAll("[data-tab]")].map((b) => b.dataset.tab)) {
      __q('[data-tab="' + tab + '"]').click(); await __sleep(250);
      if (main.scrollHeight > main.clientHeight) outer.push(tab + " " + main.scrollHeight + "/" + main.clientHeight);
    }
    return { ok: !outer.length, detail: outer.join(" ; ") };` },
];
