// wave-14-review checks: the default export gets the helpers of ui-check.mjs and returns its checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
export const stub = `
    case "automation_files": return cfg.autoFiles || { state: { text: "", sha: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855" }, skills: [] };
    case "automation_file_set": return null;
    case "automation_qa_report": return cfg.autoQa || { summary: "Tried the export", ok: false, shots: ["${"data:image/png;base64,iVBORw0KGgo="}"],
      steps: [{ action: "Open the page", expected: "a list", observed: "a list", pass: true, shot: 0 }, { action: "Click Export", expected: "a file", observed: "nothing", pass: false, shot: null }] };
`;

export default (h) => {
  // a GitLab merge request as pr_view gives it (host gitlab, no line counts), approved by you
  const MR = { ...h.REVIEW_CFG.pr, url: "https://gitlab.com/g/p/-/merge_requests/12", additions: null, deletions: null, files: null, host: "gitlab",
    approval: { approved_by: ["me"], approved: true, approvals_left: 0 },
    thread: [{ author: "me", body: "my note", time: "2026-12-10T11:00:00Z", kind: "comment", id: "41", mine: true, reactions: [] }] };
  const GL_THREADS = { viewer: "me", reactions: {}, threads: [{ id: "d".repeat(40), resolved: false, outdated: false, path: "app.py", line: 2,
    comments: [{ id: "5", author: "ann", body: "Why 2?", time: "2026-12-10T11:00:00Z", mine: false, reactions: [] }] }] };
  const GL = { ...h.REVIEW_CFG, pr: MR, prHost: "gitlab", threads: GL_THREADS };
  const CHECKS = [{ name: "test", state: "FAILURE", bucket: "fail", link: "", workflow: "CI" }, { name: "lint", state: "SUCCESS", bucket: "pass", link: "", workflow: "CI" },
    { name: "e2e", state: "IN_PROGRESS", bucket: "pending", link: "", workflow: "CI" }, { name: "docs", state: "SKIPPED", bucket: "skipping", link: "", workflow: "CI" }];
  return [
    { name: "reviews: check states are words, and a bar shows how many checks are done", cfg: { ...h.REVIEW_CFG, prChecks: CHECKS }, body: `
      ${h.openPr} ${h.prTab("checks")} await __until(() => document.querySelectorAll(".pr-check").length === 4);
      const words = [...document.querySelectorAll(".pr-check .check-state")].map((s) => s.textContent);
      const head = __q("#pr-checks-progress");   // the bar of passed, failed and running checks (a skipped one is not counted)
      return { ok: JSON.stringify(words) === JSON.stringify(["failed", "passed", "in progress", "skipped"]) && !!head && head.textContent.includes("1 of 3"),
        detail: JSON.stringify({ words, head: head && head.innerHTML }) };
    ` },
    { name: "automations: a webhook filter can match a pattern, and its detail says so", cfg: { autos: [...h.AUTOS.filter((a) => a.name !== "hook"),
      { ...h.AUTOS.find((a) => a.name === "hook"), filter: { path: "ref", op: "matches", value: "^refs/heads/release/" } }] }, body: h.PICK + `
      ${h.toAutos} __q("#auto-new").click(); await __until(() => __q("#auto-kind"));
      await pick("#auto-kind", "On a web request"); await __until(() => __q("#auto-filter-path"));
      __set(__q("#auto-filter-path"), "ref"); await pick("#auto-filter-op", "matches"); __set(__q("#auto-filter-value"), "^v\\\\d+$");
      __set(__q("#auto-name"), "w2"); __set(__q("#auto-brief"), "do x"); __q("#auto-add").click();
      const c = await __until(() => __calls.find((x) => x.cmd === "create_automation"));
      const help = document.body.textContent.includes("A pattern:");
      __q('.auto-row[data-name="hook"] .auto-open').click(); await __until(() => __q("#auto-rotate"));
      const said = __q("#auto-detail").textContent.includes("Runs only when ref matches “^refs/heads/release/”.");
      return { ok: c.args.extra["filter-op"] === "matches" && c.args.extra["filter-value"] === "^v\\\\d+$" && said && help, detail: JSON.stringify({ extra: c.args.extra, said, help }) };
    ` },
    { name: "automations: a Slack automation can run on your emoji reaction, and the list says which", cfg: { autos: [...h.AUTOS,
      { name: "reacts", kind: "slack", repo: "/demo", engine: "fake", brief: "Look", channels: ["C0123456789"], emoji: "eyes", schedule: { every: 10 }, ask: true }] }, body: h.PICK + `
      ${h.toAutos} const row = await __until(() => __q('.auto-row[data-name="reacts"]'));
      const says = row.textContent.includes(":eyes:");
      __q("#auto-new").click(); await __until(() => __q("#auto-kind")); await pick("#auto-kind", "On a Slack mention or reaction");
      __set(await __until(() => __q("#auto-channels")), "C0123456789"); __set(__q("#auto-emoji"), ":white_check_mark:");
      __set(__q("#auto-name"), "r2"); __set(__q("#auto-brief"), "Look"); await __sleep(30); __q("#auto-add").click();
      const c = await __until(() => __calls.find((x) => x.cmd === "create_automation"));
      return { ok: says && c.args.extra.emoji === "white_check_mark", detail: JSON.stringify({ says, row: row.textContent, extra: c.args.extra }) };
    ` },
    { name: "auto-fix: the total limit for a pull request goes up to 250", cfg: h.REVIEW_CFG, body: `
      __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="diffs"]').click();
      const el = await __until(() => __q("#autofix-total")); el.focus(); __set(el, "250"); el.blur();
      const sent = await __until(() => __calls.find((x) => x.cmd === "pr_autofix_settings" && x.args.settings && x.args.settings.total === 250));
      return { ok: !!sent && el.max === "250" && el.closest("label").textContent.includes("1 to 250"), detail: JSON.stringify({ max: el.max, text: el.closest("label").textContent }) };
    ` },
    { name: "automations: a skill and the saved state are edited in the app, each save naming the hash it started from", cfg: { autos: h.AUTOS,
      autoFiles: { state: { text: '{"last":2}', sha: "s1" }, skills: [{ name: "deploy.md", text: "# Deploy", sha: "k1" }] } }, body: `
      ${h.toAutos} __q('.auto-row[data-name="nightly"] .auto-open').click(); await __until(() => __q('.auto-skill[data-name="deploy.md"]'));
      const shown = __q("#auto-state").textContent === '{"last":2}';
      __q(".auto-skill-edit").click(); __set(await __until(() => __q("#auto-file-text")), "# Deploy\\nmake deploy"); await __sleep(20); __q("#auto-file-save").click();
      const a = await __until(() => __calls.find((x) => x.cmd === "automation_file_set")); await __until(() => !__q("#auto-file-text"));
      __set(__q("#auto-skill-name"), "review"); await __sleep(20); __q("#auto-skill-add").click(); await __until(() => __q("#auto-file-text")); __q("#auto-file-save").click();
      const b = await __until(() => __calls.filter((x) => x.cmd === "automation_file_set")[1]); await __until(() => !__q("#auto-file-text"));
      __q("#auto-state-edit").click(); __set(await __until(() => __q("#auto-file-text")), '{"last":3}'); await __sleep(20); __q("#auto-file-save").click();
      const c = await __until(() => __calls.filter((x) => x.cmd === "automation_file_set")[2]);
      __q(".auto-skill-remove").click(); (await __until(() => __q("#auto-skill-remove-confirm-yes"))).click(); const d = await __until(() => __calls.filter((x) => x.cmd === "automation_file_set")[3]);
      const ok = shown && a.args.path === "skills/deploy.md" && a.args.text === "# Deploy\\nmake deploy" && a.args.expect === "k1" && a.args.name === "nightly"
        && b.args.path === "skills/review.md" && b.args.expect === "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        && c.args.path === "state.json" && c.args.text === '{"last":3}' && c.args.expect === "s1" && d.args.delete === true && d.args.expect === "k1";
      return { ok, detail: JSON.stringify([a, b, c, d].map((x) => x && x.args)) };
    ` },
    { name: "git: a pure rename (no line changed) can be picked and committed with Commit selected", cfg: { chatCwd: "/demo",
      diff: "diff --git a/old.txt b/new.txt\nsimilarity index 100%\nrename from old.txt\nrename to new.txt\ndiff --git a/a.txt b/a.txt\nindex 1..2 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n x\n-y\n+Y\n" }, body: `
      ${h.toChat} __q("#chat-changes").click(); const btn = await __until(() => __q('#changes-sheet .diff-file[data-path="new.txt"] .diff-pick-rename'));
      btn.click(); const bar = await __until(() => __q("#selection-bar")); const pressed = btn.getAttribute("aria-pressed");
      __set(__q("#commit-message"), "move it"); await __sleep(20); __q("#commit-selected").click();
      const c = await __until(() => __calls.find((x) => x.cmd === "git_commit_patch"));
      const want = "diff --git a/old.txt b/new.txt\\nrename from old.txt\\nrename to new.txt\\n";
      return { ok: pressed === "true" && bar.textContent.includes("1 rename") && c.args.patch === want && !__q('#changes-sheet .diff-file[data-path="a.txt"] .diff-pick-rename'),
        detail: JSON.stringify({ pressed, bar: bar.textContent, patch: c && c.args.patch }) };
    ` },
    { name: "GitLab: a merge request has the Files tab, Walkthrough, QA, approvals, line threads and auto-fix, and no GitHub-only tools", cfg: GL, body: `
      ${h.openPr} await __until(() => __q(".pr-thread"));
      const tabs = ["files", "summary", "qa"].filter((x) => __q('[data-tab="pr-' + x + '"]'));
      const rail = ["#pr-mergeability", "#autofix-settings"].filter((x) => __q(x)), gone = ["#review-changes", "#pr-people", "#pr-stack"].filter((x) => __q(x));
      const revoke = __q("#review-unapprove"); revoke.click();
      const un = await __until(() => __calls.find((x) => x.cmd === "pr_review" && x.args.event === "unapprove"));
      __q(".pr-thread .thread-reply-text") && __set(__q(".pr-thread .thread-reply-text"), "because"); await __sleep(20); __q(".pr-thread .thread-reply").click();
      const reply = await __until(() => __calls.find((x) => x.cmd === "pr_comment_act" && x.args.action === "reply"));
      const reacts = !!__q(".pr-thread .react-add") || !!__q(".pr-comment .react-add");
      const tools = !!__q('.pr-comment[data-id="41"] .comment-edit') && !!__q(".pr-comment .pick-comment");
      ${h.prTab("files")} await __until(() => __q("#diff-view"));
      const files = __calls.some((x) => x.cmd === "pr_diff_text") && __calls.some((x) => x.cmd === "pr_commits");
      return { ok: tabs.length === 3 && rail.length === 2 && !gone.length && un.args.sha === __cfg.pr.sha && reply.args.id === "d".repeat(40) && !reacts && files
        && tools,
        detail: JSON.stringify({ tabs, rail, gone, reply: reply && reply.args, reacts, files, tools }) };
    ` },
    { name: "GitLab: when a line comment is refused, only it and the ones after it come back as unsent, and the reason shows",
      cfg: { ...GL, reviewSent: { posted: 1, error: "The comment on new.txt:1 was not posted: line_code is not valid" } }, body: `
      ${h.openPr} __set(__q("#review-body"), "see my notes"); await __sleep(30);
      ${h.prTab("files")} ${h.lineNote(0, "first note")} ${h.lineNote(3, "second note")}
      const before = document.querySelectorAll(".pending-line").length; __q("#review-comment").click();
      const said = await __until(() => ${h.toast("The comment on new.txt:1 was not posted: line_code is not valid")});
      const left = [...document.querySelectorAll(".pending-line")].map((x) => x.textContent), body = __q("#review-body").value;
      return { ok: before === 2 && !!said && left.length === 1 && left[0].includes("second note") && body === "see my notes", detail: JSON.stringify({ before, said: !!said, left, body }) };
    ` },
    { name: "GitLab: a fix that cannot be pushed from here says why", cfg: { ...GL, fixError: "This merge request comes from a fork" }, body: `
      ${h.openPr} const card = await __until(() => __q("#pr-fix-push"));
      return { ok: !!card && card.textContent.includes("This merge request comes from a fork") && !__q("#fix-review"), detail: card && card.textContent };
    ` },
    { name: "GitLab: a merge request you have not approved offers Approve, which approves at the head you see", cfg: { ...GL, pr: { ...MR, approval: { approved_by: [], approved: false, approvals_left: 1 } } }, body: `
      ${h.openPr} const b = await __until(() => __q("#review-approve")); b.click();
      const c = await __until(() => __calls.find((x) => x.cmd === "pr_review" && x.args.event === "approve"));
      return { ok: c.args.sha === __cfg.pr.sha && !__q("#review-unapprove") && !__q("#review-changes"), detail: JSON.stringify(c.args) };
    ` },
    { name: "QA: the recording plays as a video, its steps sit on the timeline, and a step seeks to its moment", cfg: { ...h.REVIEW_CFG, qa: {
      recording: "video, 4 frames over 3 s", video: { frames: ["data:image/jpeg;base64,/9j/AA==#0", "data:image/jpeg;base64,/9j/AA==#1", "data:image/jpeg;base64,/9j/AA==#2", "data:image/jpeg;base64,/9j/AA==#3"],
        times: [0, 400, 1200, 2600] },
      steps: [{ action: "open", expected: "a", observed: "a", pass: true, shot: null, at: 450 }, { action: "export", expected: "a file", observed: "error", pass: false, shot: null, at: 2700 }] } }, body: `
      ${h.openPr} ${h.prTab("qa")} __q("#qa-run").click(); await __until(() => __q("#qa-dialog")); __q("#qa-confirm").click();
      const img = await __until(() => __q("#qa-video img")); const first = img.getAttribute("src").endsWith("#0");
      const marks = [...document.querySelectorAll("#qa-video .qa-moment")].map((m) => m.dataset.pass);
      document.querySelectorAll(".qa-step")[1].click();
      const seeked = await __until(() => __q("#qa-video img").getAttribute("src").endsWith("#3") && __q('.qa-step[aria-current="true"]') === document.querySelectorAll(".qa-step")[1]);
      document.querySelectorAll("#qa-video .qa-moment")[0].click();
      const back = await __until(() => __q("#qa-video img").getAttribute("src").endsWith("#1"));
      __q("#qa-video-play").click(); const played = await __until(() => __q("#qa-video img").getAttribute("src").endsWith("#2"), 4000);
      const pos = __q("#qa-video-seek"); __set(pos, "0"); const scrub = await __until(() => __q("#qa-video img").getAttribute("src").endsWith("#0"), 2000);
      return { ok: first && JSON.stringify(marks) === '["true","false"]' && !!seeked && !!back && !!played && !!scrub && !__q("#qa-player"),
        detail: JSON.stringify({ first, marks, seeked: !!seeked, back: !!back, played: !!played, scrub: !!scrub }) };
    ` },
    { name: "automations: a QA run's report shows its video, and a step seeks to its moment", cfg: { autos: [{ ...h.AUTOS[0], name: "nightly", kind: "github", event: "pr", action: "qa" }],
      autoHistory: [{ ts: "2026-12-12T09:00:00Z", outcome: "ran", status: "failed", space: "/demo/.practorum/run-20261212-090000-nightly", via: "GitHub PR #5" }],
      autoQa: { summary: "s", ok: true, shots: [], video: { frames: ["data:image/jpeg;base64,/9j/AA==#0", "data:image/jpeg;base64,/9j/AA==#1"], times: [0, 900] },
        steps: [{ action: "Open", expected: "a", observed: "a", pass: true, shot: null, at: 950 }] } }, body: `
      ${h.toAutos} __q('.auto-row[data-name="nightly"] .auto-history').click(); (await __until(() => __q(".hist-steps"))).click();
      const img = await __until(() => __q(".hist-row-steps #qa-video img")); const first = img.getAttribute("src").endsWith("#0");
      __q(".hist-row-steps .qa-step").click(); const seeked = await __until(() => __q(".hist-row-steps #qa-video img").getAttribute("src").endsWith("#1"));
      return { ok: first && !!seeked, detail: JSON.stringify({ first, seeked: !!seeked }) };
    ` },
    { name: "GitLab: the state menu closes a merge request after asking, in GitLab's words", cfg: GL, body: `
      ${h.openPr} (await __until(() => __q("#pr-more"))).click(); (await __until(() => __q("#pr-close"))).click();
      const d = await __until(() => __q("#confirm-dialog")); const text = d.textContent; __q("#confirm-ok").click();
      const c = await __until(() => __calls.find((x) => x.cmd === "pr_set_state"));
      return { ok: c.args.action === "close" && text.includes("!12") && text.includes("GitLab") && !text.includes("GitHub") && !text.includes("#12"), detail: text };
    ` },
  ];
};
