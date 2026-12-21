// The Inbox: what an agent of a run or an automation skipped in other apps, since nobody was there to allow it.
const JOB = "0123456789ab";
const JPEG = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==";
const act = (n, more) => ({ job: JOB, n, times: 1, app: "Mail", what: "Press “Send” in “Mail”", says: "", why: "this may send, delete or pay for something", no_picture: null, ...more });
const item = (more) => ({ id: "desk:task:Morning mail:1000", kind: "desk", project: "demo", title: "Morning mail", time: 1, seen: false, automation: "Morning mail",
  acts: [act(1, { times: 3, says: "An open dialog says: “Send without a subject?”" }), act(2, { what: "Use the mouse in “Mail”", why: "the agent says: “the list does not scroll”", no_picture: "the window has a field for a password or a key" })], ...more });

export const stub = `
    case "desk_skipped_picture": return args.n === 1 ? ${JSON.stringify(JPEG)} : null;`;

export default ({ axeScan, axeResult }) => [
  { name: "the Inbox shows what was skipped in other apps, with its picture or why there is none", cfg: { inbox: [item()] }, body: `
    __q('.mtab[data-mode="inbox"]').click(); const li = await __until(() => __q('.inbox-item[data-kind="desk"]'));
    const pic = await __until(() => li.querySelector(".skipped-picture img"));
    const text = li.innerText, asked = __calls.filter((x) => x.cmd === "desk_skipped_picture").map((x) => x.args);
    const says = ["Skipped in other apps", "Morning mail", "Skipped: Press “Send” in “Mail” · 3 times", "Why: the agent says: “the list does not scroll”", "Send without a subject?", "Skipped: Use the mouse in “Mail”", "No picture: the window has a field for a password or a key."].filter((s) => !text.includes(s));
    const one = li.querySelectorAll(".skipped-picture").length === 1 && asked.every((a) => a.job === "${JOB}" && a.n === 1);
    pic.closest("button").click(); const big = await __until(() => __q('[role="dialog"] img'));
    return { ok: !says.length && one && big.alt === "The window of Mail at that time" && !!li.querySelector(".inbox-open"), detail: JSON.stringify({ says, asked }) };` },
  { name: "Done takes a skipped act away, and Mark all done says that it is gone for good", cfg: { inbox: [item({ automation: undefined })] }, body: `
    __q('.mtab[data-mode="inbox"]').click(); const li = await __until(() => __q('.inbox-item[data-kind="desk"]'));
    const open = !!li.querySelector(".inbox-open"); li.focus();
    document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "E", code: "KeyE", shiftKey: true, bubbles: true, cancelable: true }));
    await __until(() => document.body.innerText.includes("deleted, also its pictures"));
    const ids = __calls.filter((x) => x.cmd === "mark_inbox" && x.args.done).map((x) => x.args.ids).pop();
    await __until(() => !__q(".inbox-item"));
    return { ok: !open && JSON.stringify(ids) === JSON.stringify(["desk:task:Morning mail:1000"]), detail: JSON.stringify({ open, ids }) };` },
  ...["click", "key"].map((how) => ({ name: `Done on one skipped item says that it is gone for good (${how}); on another kind it says nothing`, cfg: { inbox: [item(), { id: "failed:/r", kind: "failed", project: "demo", title: "Broken", time: 1, seen: false, space: "/r" }] }, body: `
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q('.inbox-item[data-kind="desk"]'));
    const says = () => document.body.innerText.includes("deleted, also its pictures");
    const done = (kind) => { const li = __q('.inbox-item[data-kind="' + kind + '"]'); if ("${how}" === "click") return li.querySelector(".inbox-done").click();
      li.focus(); li.dispatchEvent(new KeyboardEvent("keydown", { key: "e", code: "KeyE", bubbles: true, cancelable: true })); };
    done("failed"); await __until(() => !__q('.inbox-item[data-kind="failed"]')); await __sleep(150); const early = says();
    done("desk"); await __until(says, 1500).catch(() => {}); const late = says(); return { ok: !early && late, detail: JSON.stringify({ early, late }) };` })),
  { name: "an automation that skips often shows its newest acts first, the others on demand", cfg: { inbox: [item({ acts: Array.from({ length: 12 }, (_, i) => act(i + 1, { no_picture: "x" })) })] }, body: `
    __q('.mtab[data-mode="inbox"]').click(); const more = await __until(() => __q(".skipped-more")); const n = () => document.querySelectorAll(".skipped-acts li").length;
    const a = n(), label = more.innerText; more.click(); await __until(() => !__q(".skipped-more")); return { ok: a === 5 && label === "Show 7 more" && n() === 12, detail: JSON.stringify([a, label, n()]) };` },
  { name: "the skipped acts in the Inbox have no accessibility fault", cfg: { axe: true, inbox: [item()] }, body: `
    ${axeScan} __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".skipped-picture img")); await scan("inbox");` + axeResult },
  { name: "picture: the skipped acts", shot: "skipped-acts", cfg: { inbox: [item()], width: 1280, height: 500 }, body: `
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".skipped-picture img")); await __sleep(500); return { ok: true, detail: "" };` },
];
