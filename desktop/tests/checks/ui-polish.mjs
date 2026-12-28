// ui-polish checks: the grouped sidebar, its width, the Graphite default, the sheets' widths, the shortcut sheet,
// switches that only their own click changes, and the sliding tab marks. SHOTS=dir also leaves the screens to look at.
const toSettings = `__q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="general"]'));`
const toConnectors = `${toSettings} __q('[data-tab="connectors"]').click(); (await __until(() => __q("#conn-browse"))).click(); await __until(() => __q("#dir-grid .dir-card"));`

const shots = [
  ["new-menu", `__q("#new-menu").click(); await __until(() => __q('[data-new="chat"]'));`],
  ["project-menu", `__q("#repo").click(); await __until(() => __q("#add-project"));`],
  ["connectors", toConnectors],
  ["shortcuts", `__key(document.body, "/", true); await __until(() => __q("#shortcuts"));`],
  ["settings-general", toSettings],
  ["select-open", `${toSettings} __q('[data-tab="notifications"]').click(); (await __until(() => __q('[data-slot="select-trigger"]'))).click(); await __until(() => __q('[data-slot="select-content"]'));`],
  ["runs-list", `__q('.mtab[data-mode="runs"]').click(); await __until(() => __q("#rail .sub-list"));`],
  ["sidebar-folded", `__key(document.body, "\\\\", true); await __until(() => __q("#sidebar[data-collapsed]"));`],
]

export default (h) => [
  { name: "the sidebar groups its places: work, then Quality, then Tools; a move stays inside its group", cfg: {}, body: `
    const rail = () => [...document.querySelectorAll("#rail [data-rail]")].map((b) => b.dataset.rail).join();
    await __until(() => __q('#rail [data-rail="wiki"]'));
    const order = rail(), labels = [...document.querySelectorAll("#rail .rail-group")].map((x) => x.textContent).join();
    // ⌥⇧↓ on the last of the first group does not leave it
    const last = __q('#rail [data-rail="sessions"]');
    last.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    await __sleep(100); const kept = rail() === order;
    __q('#rail [data-rail="stats"]').dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    const moved = await __until(() => rail().includes("reviews,stats,readiness"));
    return { ok: order === "inbox,runs,chat,tracks,sessions,reviews,readiness,stats,automations,connectors,wiki" && labels === "Quality,Tools" && kept && moved,
             detail: JSON.stringify({ order, labels, kept, now: rail() }) };` },

  { name: "the sidebar's edge changes its width by keyboard, keeps it in Settings, and a double click resets it", cfg: {}, body: `
    const edge = await __until(() => __q("#sidebar-resize")), w = () => Math.round(__q("#sidebar").getBoundingClientRect().width);
    const before = w();
    const right = async (n) => { for (let i = 0; i < n; i++) { edge.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true })); await __sleep(20); } };
    await right(3);
    await __until(() => (JSON.parse(localStorage.getItem("practorum.settings")).sidebarWidth || 0) === 304);
    await __sleep(300); const wider = w();
    await right(10);
    await __sleep(300); const capped = w();
    edge.dispatchEvent(new MouseEvent("dblclick", { bubbles: true })); await __sleep(300);
    return { ok: before === 256 && wider === 304 && capped === 400 && w() === 256, detail: JSON.stringify({ before, wider, capped, reset: w() }) };` },

  { name: "a fresh install paints the Graphite preset from the first frame; a chosen preset stays", cfg: {}, body: `
    const fresh = __boot.preset, html = document.documentElement.dataset.preset;
    window.practorumAppearance.apply({ preset: "default" }); const kept = document.documentElement.dataset.preset;
    ${toSettings} __q('[data-tab="appearance"]').click(); const card = await __until(() => __q('#preset-picker [data-id="graphite"][aria-pressed="true"]'));
    return { ok: fresh === "graphite" && html === "graphite" && kept === "default" && !!card, detail: JSON.stringify({ fresh, html, kept, card: !!card }) };` },

  { name: "the connector sheet gets its own width and no card cuts a name", cfg: { width: 1400, height: 900 }, body: `
    ${toConnectors}
    const sheet = __q("#dir-grid").closest('[data-slot="sheet-content"]'), width = Math.round(sheet.getBoundingClientRect().width);
    const cut = [...document.querySelectorAll("#dir-grid .dir-card .font-medium")].filter((n) => n.scrollWidth > n.clientWidth + 1).map((n) => n.textContent);
    return { ok: width === 640 && cut.length === 0, detail: JSON.stringify({ width, cut }) };` },

  { name: "the shortcut sheet filters by name or key and says when nothing matches", cfg: {}, body: `
    __key(document.body, "/", true); const box = await __until(() => __q("#shortcuts-filter")), all = document.querySelectorAll("#shortcuts [data-shortcut]").length;
    __set(box, "zoom"); await __sleep(50); const zoom = [...document.querySelectorAll("#shortcuts [data-shortcut]")].map((x) => x.dataset.shortcut).join();
    __set(box, "⌘J"); await __sleep(50); const key = [...document.querySelectorAll("#shortcuts [data-shortcut]")].map((x) => x.dataset.shortcut).join();
    __set(box, "qqqq"); await __sleep(50); const none = !__q("#shortcuts [data-shortcut]") && __q("#shortcuts").textContent.includes("No shortcut matches.");
    return { ok: all > 40 && zoom === "zoom-in,zoom-out" && key.split(",").includes("terminal") && none, detail: JSON.stringify({ all, zoom, key, none }) };` },

  { name: "a switch in Settings changes only when it is clicked itself, not its row's title", cfg: {}, body: `
    ${toSettings} const sw = await __until(() => __q('[data-slot="switch"][aria-labelledby]') && __q("#set-autopr")), before = __sw("#set-autopr");
    __q('label[for="set-autopr"] span').click(); await __sleep(100); const afterLabel = __sw("#set-autopr");
    __q("#set-autopr").previousElementSibling.click(); const afterSwitch = await __until(() => __sw("#set-autopr") !== before);
    const named = !!__q("#set-autopr").previousElementSibling.getAttribute("aria-labelledby");
    return { ok: afterLabel === before && afterSwitch && named, detail: JSON.stringify({ before, afterLabel, afterSwitch, named }) };` },

  { name: "a run's pull request names Practorum by default, and not when the switch in Settings is off", cfg: {}, body: `
    ${toSettings} const sw = await __until(() => __q("#set-prline")), on = __sw("#set-prline"); sw.previousElementSibling.click();
    const off = await __until(() => __sw("#set-prline") !== on);
    practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-old"); (await __until(() => __q("#open-pr"))).click();
    const c = await __until(() => __calls.find((x) => x.cmd === "open_pr"));
    return { ok: on === "true" && off && !!c && c.args.line === false, detail: JSON.stringify({ on, off, args: c && c.args }) };` },

  { name: "a segmented control's mark slides under the picked button", cfg: { inbox: [] }, body: `
    __q('.mtab[data-mode="inbox"]').click(); const all = await __until(() => __q('#inbox-scope [data-scope="all"]'));
    const pill = __q("#inbox-scope .seg-pill"), at = () => Math.round(pill.getBoundingClientRect().left);
    const open = Math.round(__q('#inbox-scope [data-scope="open"]').getBoundingClientRect().left), first = at();
    all.click(); await __sleep(400); const moved = at(), target = Math.round(all.getBoundingClientRect().left);
    const slides = getComputedStyle(pill).transitionProperty.includes("left");
    return { ok: first === open && Math.abs(moved - target) <= 1 && slides, detail: JSON.stringify({ open, first, moved, target, slides }) };` },

  { name: "every select opens under its field like a menu, wide enough for its longest choice", cfg: {}, body: `
    ${toSettings} __q('[data-tab="notifications"]').click(); const trig = await __until(() => __q('[data-slot="select-trigger"]'));
    trig.click(); const pop = await __until(() => __q('[data-slot="select-content"]'));
    await __sleep(250); const tr = trig.getBoundingClientRect(), pr = pop.getBoundingClientRect();
    const cut = [...pop.querySelectorAll('[data-slot="select-item"]')].filter((i) => i.scrollWidth > i.clientWidth + 1).length;
    return { ok: pr.top >= tr.bottom && Math.abs(pr.left - tr.left) <= 1 && cut === 0, detail: JSON.stringify({ tr: [tr.left, tr.bottom], pr: [pr.left, pr.top], cut }) };` },

  { name: "the New menu opens under the whole split button, and the open list is set apart in the sidebar", cfg: {}, body: `
    __q("#new-menu").click(); const item = await __until(() => __q('[data-new="chat"]')); await __sleep(250);
    const g = __q("#new").getBoundingClientRect(), m = item.closest('[data-slot="dropdown-menu-content"]').getBoundingClientRect();
    __key(document.activeElement, "Escape");
    const card = await __until(() => __q("#rail .sub-list"));
    return { ok: Math.abs(m.left - g.left) <= 1 && m.top >= g.bottom && !!card, detail: JSON.stringify({ g: [g.left, g.bottom], m: [m.left, m.top], card: !!card }) };` },

  { name: "the connector filters stay at the top while the list scrolls", cfg: { width: 1400, height: 700 }, body: `
    ${toConnectors} const f = __q("#dir-filters"), box = f.parentElement, top0 = f.getBoundingClientRect().top;
    __scrollTo(box, 600); await __sleep(100);
    return { ok: box.scrollTop > 0 && Math.abs(f.getBoundingClientRect().top - top0) <= 1, detail: JSON.stringify({ scrolled: box.scrollTop, top0, top: f.getBoundingClientRect().top }) };` },

  { name: "a second click on Runs closes its list and a third opens it", cfg: {}, body: `
    const runs = () => __q('#rail [data-rail="runs"]'); runs().click(); const shown = await __until(() => __q("#rail .sub-list"));
    runs().click(); const closed = await __until(() => !__q("#rail .sub-list") && runs().getAttribute("aria-expanded") === "false");
    runs().click(); const again = await __until(() => __q("#rail .sub-list"));
    return { ok: !!shown && closed && !!again, detail: JSON.stringify({ shown: !!shown, closed, again: !!again }) };` },

  { name: "the panel buttons stay in the header: without a run or chat Terminal and Files use the project's folder, Browser always works, Artifacts and Subagents say to open a run or chat", cfg: {}, body: `
    const why = (id) => __q("#panel-" + id).getAttribute("aria-disabled") === "true" ? __q("#panel-" + id).title : "";
    practorum.setRepo(""); await __until(() => __q("#panel-terminal") && why("terminal"));
    const none = { all: document.querySelectorAll('[aria-label="Side panels"] button').length, terminal: why("terminal"), files: why("files"), browser: why("browser"), artifacts: why("artifacts") };
    __q("#panel-artifacts").click(); await __sleep(100); const artShut = __q("#side-panel").hidden;
    __q("#panel-browser").click(); const browser = await __until(() => !__q("#side-panel").hidden && __q("#side-panel").dataset.panel === "browser");
    const menu = async () => { __q("#pane-add").click(); await __until(() => __q("[role=menu] [data-open]")); const l = [...document.querySelectorAll("[role=menu] [data-open]")].map((x) => x.dataset.open).join(); __key(document.activeElement, "Escape"); await __until(() => !__q("[role=menu]")); return l };
    const addNone = await menu();
    __q("#panel-browser").click(); await __until(() => __q("#side-panel").hidden);
    practorum.setRepo("/demo"); await __until(() => !why("terminal"));
    const project = { terminal: why("terminal"), files: why("files"), subagents: why("subagents") };
    __q("#panel-files").click(); const files = await __until(() => __q("#files-list .file-row"));
    ${h.runA} const run = await __until(() => !why("artifacts") && !why("subagents")); const addRun = await menu();
    const ok = none.all === 5 && none.terminal === "Add a project to open a terminal" && none.files === "Add a project to see its files" && !none.browser
      && none.artifacts === "Open a run or a chat to see its artifacts" && artShut && !!browser
      && !project.terminal && !project.files && project.subagents === "Open a run or a chat to see its subagents" && !!files && run
      && addNone === "browser" && addRun === "terminal,files,browser,artifacts,subagents";
    return { ok, detail: JSON.stringify({ none, artShut, browser: !!browser, project, files: !!files, run, addNone, addRun }) };` },

  { name: "a run deletes from its row menu: the question names its unmerged branch, the run leaves the list and the screen", cfg: { runStatus: "done", unmerged: { "/demo/.practorum/run-a": ["practorum-work/run-a/f1"] } }, body: `
    practorum.setRepo("/demo"); await __until(() => document.querySelectorAll("#runlist .run").length === 2);
    const row = (n) => __q('#runlist [data-key="run:/demo/.practorum/' + n + '"]');
    practorum.selectRun("/demo/.practorum/run-a"); await __until(() => __q('[aria-label="More actions"]'));
    row("run-a").querySelector(".row-menu").click(); await __until(() => __q("[data-open] .row-delete")); __q("[data-open] .row-delete").click();
    const note = await __until(() => __q("#run-delete .delete-unmerged")), text = note ? note.textContent : "";
    const asked = __count("delete_run") === 0 && !__q("#run-delete-yes").disabled, reads = __count("list_runs");
    __click("#run-delete-yes"); await __until(() => __count("delete_run") === 1 && !__q("#run-delete"));
    const gone = await __until(() => __count("list_runs") > reads), toast = await __until(() => document.body.textContent.includes("Run moved to the Trash"));
    const left = await __until(() => !__q('[aria-label="More actions"]'));   // the run's page closed
    return { ok: text.includes("practorum-work/run-a/f1") && asked && __calls.find((x) => x.cmd === "delete_run").args.space === "/demo/.practorum/run-a" && gone && toast && left,
             detail: JSON.stringify({ text, asked, gone, toast, left }) };` },

  { name: "a run without unmerged work asks plainly, and its page's More menu deletes it too; a working run's Delete is off", cfg: { runStatus: "done" }, body: `
    ${h.runA} __q('[aria-label="More actions"]').click(); await __until(() => __q("[data-open] #run-delete-item")); __q("#run-delete-item").click();
    await __until(() => __q("#run-delete") && !__q("#run-delete-yes").disabled);
    const plain = !__q("#run-delete .delete-unmerged") && __q("#run-delete").textContent.includes("Trash");
    __click("#run-delete-no"); await __until(() => !__q("#run-delete"));
    __cfg.runStatus = "running"; practorum.selectRun("/demo/.practorum/run-a"); await __sleep(400);
    __q('[aria-label="More actions"]').click(); const item = await __until(() => __q("[data-open] #run-delete-item"));
    const off = !!item && item.getAttribute("aria-disabled") === "true";
    return { ok: plain && off && __count("delete_run") === 0, detail: JSON.stringify({ plain, off }) };` },

  { name: "a long feature id on the Contract tab stays in its own column, clear of the description", cfg: { runStatus: "done", features: [{ id: "add-options-and-validation", description: "add accepts optional --due and --priority", status: "pending", checks: [{ id: "add-tests", kind: "tests_pass", status: "pending", params: { command: "npm test" }, assertions: ["A1"] }] }] }, body: `
    ${h.runA} await __until(() => __q("#board .feat"));
    const id = __q("#board .feat > span"), desc = __q("#board .feat .text-sm");
    const a = id.getBoundingClientRect(), b = desc.getBoundingClientRect();
    const clipped = getComputedStyle(id).overflow === "hidden" && a.width >= 100;   // text past the column is cut, not drawn over the description
    return { ok: a.right <= b.left && clipped && id.title === "add-options-and-validation", detail: JSON.stringify({ idRight: a.right, descLeft: b.left, w: a.width, clipped }) };` },

  { name: "with the sidebar folded the header's title starts clear of the traffic lights", cfg: {}, body: `
    __key(document.body, "\\\\", true); await __until(() => __q("#sidebar[data-collapsed]")); await __sleep(300);
    const left = __q("main header span").getBoundingClientRect().left;
    return { ok: left >= 90, detail: String(left) };` },

  ...["light", "dark"].flatMap((theme) => shots.map(([shot, go]) => ({ name: `screen: ${shot} (${theme})`, shot: `polish-${shot}-${theme}`,
    cfg: { width: 1400, height: 900, settings: { theme } }, body: `${go} await __sleep(500); return { ok: true, detail: "" };` }))),
]
