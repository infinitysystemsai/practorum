// Wait for me: a job of a run or an automation waits for your yes to one act in another app. The Inbox shows the same live card
// as a chat (DeskCard), with the whole question, the picture and two answers; one notification when it opens.
const JPEG = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==";
const JOB = "0123456789ab";
const Q = { id: "q-job", text: "Let the agent press “Send” in “Mail”?", why: "It asks because this may send something.", answers: ["do_it_once", "dont"], mouse: false };
const ITEM = { id: `desk-wait:${JOB}:q-job`, kind: "desk-wait", project: "acme", title: "Weekly report, in Mail", time: 1, seen: false, job: JOB,
  question: { id: "q-job", text: Q.text, options: [], permission: false } };

export const stub = `
    case "desk_wait_picture": return args.job === "${JOB}" ? { jpeg_base64: ${JSON.stringify(JPEG)}, arrow: null, app: "Mail" } : null;`;

export default ({ desk, axeScan, axeResult }) => {
  // the job's row in desk_status; `pic`: the core has a picture of its app
  const job = (q, pic) => `${desk}
    const inner = __TAURI__.core.invoke;
    __TAURI__.core.invoke = async (cmd, args) => { const r = await inner(cmd, args); return cmd === "desk_status" ? r.map((x) => x.job ? { ...x, picture: ${pic ? "[1, null]" : "null"} } : x) : r; };
    rows({ job: "${JOB}", app: "Mail", mode: "background", waiting: true, question: ${JSON.stringify(q)} });
    __q('.mtab[data-mode="inbox"]').click(); const li = await __until(() => __q('.inbox-item[data-kind="desk-wait"]'));
    const jobCard = await __until(() => li.querySelector(".desk-card"));`;
  return [
    { name: "a job's question waits in the Inbox on the card of a chat, with its picture, and a yes does it once", cfg: { inbox: [ITEM] }, body: `
      ${job(Q, true)}
      const pic = await __until(() => jobCard.querySelector("img")); await allowed();
      const text = jobCard.innerText, order = labels();
      btn("do_it_once").click(); await __until(() => answers());
      const gone = await __until(() => !li.querySelector(".desk-card"));
      return { ok: !!pic && text.includes("press “Send” in “Mail”") && text.includes("may send something") && order === "Don't|Do it once"
                   && answers() === "q-job:do_it_once" && gone && !li.querySelector(".inbox-open") && __calls.some((c) => c.cmd === "desk_wait_picture"),
               detail: JSON.stringify({ text: text.slice(0, 120), order, answers: answers() }) };` },
    { name: "a job's question says which run or automation asks, in which project, and goes only with its answer", cfg: { inbox: [ITEM] }, body: `
      ${job(Q, true)}
      const who = li.innerText;
      li.focus(); __key(li, "e"); li.dispatchEvent(new KeyboardEvent("keydown", { key: "E", code: "KeyE", shiftKey: true, bubbles: true, cancelable: true }));
      await __sleep(200);
      const marked = __calls.some((c) => c.cmd === "mark_inbox");
      return { ok: who.includes("Weekly report, in Mail") && who.includes("acme") && !li.querySelector(".inbox-done") && !li.querySelector(".inbox-snooze")
                   && !document.getElementById("inbox-all-done") && !marked,
               detail: JSON.stringify({ who: who.slice(0, 160), marked }) };` },
    { name: "Don't on a job's question leaves the one act undone", cfg: { inbox: [ITEM] }, body: `
      ${job(Q, true)}
      await ready("dont"); btn("dont").click(); await __until(() => answers());
      return { ok: answers() === "q-job:dont", detail: answers() };` },
    { name: "a job's question with no picture says why and can still be answered", cfg: { inbox: [ITEM] }, body: `
      ${job({ ...Q, mouse: true, text: "Let the agent use the mouse and bring “Mail” to the front?", no_picture: "the window has a field for a password or a key" }, false)}
      await allowed(); const text = jobCard.innerText, order = labels();
      btn("do_it_once").click(); await __until(() => answers());
      return { ok: text.includes("No picture: the window has a field for a password or a key.") && !jobCard.querySelector("img") && order === "Don't|Let it use the mouse"
                   && answers() === "q-job:do_it_once", detail: JSON.stringify({ text: text.slice(0, 160), order }) };` },
    { name: "a job's question is told once, and the notification opens the Inbox", cfg: { inbox: [ITEM] }, body: `
      ${desk}
      rows({ job: "${JOB}", app: "Mail", mode: "background", waiting: true, question: ${JSON.stringify(Q)} });
      const note = await __until(() => __notes.find((n) => n.startsWith("The agent asks for your OK")), 4000), extra = __noteExtras[__notes.indexOf(note)];
      __tell(); await __sleep(1300); const once = __notes.filter((n) => n.startsWith("The agent asks for your OK")).length === 1;
      return { ok: once && note.includes("“Mail”, in a run or an automation. Open the Inbox to answer.") && !note.includes("Send") && extra.inbox === "true",
               detail: JSON.stringify({ notes: __notes, extra }) };` },
    { name: "a job's question card has no accessibility fault", cfg: { axe: true, inbox: [ITEM] }, body: `
      ${axeScan} ${job(Q, true)} await __until(() => jobCard.querySelector("img")); await scan("inbox with a job's question");` + axeResult },
  ];
};
