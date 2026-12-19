// wave-8-gitlab checks: the default export gets the helpers of ui-check.mjs and returns its checks.
// `stub`: `case "cmd": return …;` lines the fake core answers for its new commands.
export const stub = `
    case "pr_host": return cfg.prHost || "github";
    case "automation_qa_report": return { summary: "Tried the export", ok: false, shots: ["${"data:image/png;base64,iVBORw0KGgo="}"],
      steps: [{ action: "Open the page", expected: "a list", observed: "a list", pass: true, shot: 0 }, { action: "Click Export", expected: "a file", observed: "nothing", pass: false, shot: null }] };
`;

export default (h) => {
  // a GitLab merge request as pr_view gives it: no line counts, host gitlab
  const MR = { ...h.REVIEW_CFG.pr, url: "https://gitlab.com/g/p/-/merge_requests/12", additions: null, deletions: null, host: "gitlab",
    thread: [{ author: "cy", body: "Looks good", time: "2026-12-10T11:00:00Z", kind: "comment", id: "12", mine: false, reactions: [] }] };
  const GL_CFG = { ...h.REVIEW_CFG, pr: MR };
  return [
    { name: "a GitLab merge request shows its conversation, checks, comment box and merge, and none of the GitHub-only tools (people, stack, request changes)", cfg: GL_CFG, body: `
      ${h.openPr} await __until(() => __q(".pr-comment"));
      const head = __q("#pr-detail h1").textContent;
      const link = [...__q("#pr-detail").querySelectorAll("button")].some((b) => b.textContent.trim() === "GitLab");
      // wave 14: the Files tab, walkthrough, QA, review box, Ask, merge card and auto-fix work on GitLab too
      const hidden = ["#review-changes", "#pr-people", "#pr-stack"].filter((s) => __q(s));
      const counts = __q("#pr-detail p").textContent;
      ${h.prTab("checks")} const checks = await __until(() => __q(".pr-check"));
      ${h.prTab("conversation")} __set(__q("#conv-comment"), "ship it"); await __until(() => !__q("#conv-send").disabled); __q("#conv-send").click();
      const sent = await __until(() => __calls.find((x) => x.cmd === "pr_comment_act" && x.args.action === "comment" && x.args.body === "ship it"));
      const methods = (() => { __q("#merge-method").click(); return true })() && await __until(() => document.querySelectorAll('[role="option"]').length && [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent.trim()));
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); await __sleep(100);
      __q("#pr-merge").click(); const dialog = await __until(() => __q("#merge-dialog"));
      return { ok: head.includes("!12") && !head.includes("#12") && link && !hidden.length && !counts.includes("+null") && !!checks && !!sent
        && methods.length === 2 && dialog.textContent.includes("GitLab") && !__calls.some((x) => ["pr_pick_lists", "pr_stack"].includes(x.cmd)),
        detail: { head, link, hidden, counts, methods, dialog: dialog.textContent, calls: [...new Set(__calls.map((x) => x.cmd))] } };
    ` },
    { name: "a GitLab project's list says !N, offers no Team list, and a merge request shows no file count it lacks", cfg: { ...GL_CFG, prHost: "gitlab", pr: { ...MR, files: null } }, body: `
      ${h.toReviews} await __until(() => !__q('[data-list="team"]'));
      const row = __q('.pr-row[data-number="12"]').textContent;
      ${h.openPr} await __until(() => __q(".pr-comment"));
      const counts = __q("#pr-detail p").textContent;
      return { ok: row.includes("!12") && !row.includes("#12") && !counts.includes("null") && !counts.includes("files")
        && __calls.some((x) => x.cmd === "pr_host" && x.args.repo === "/demo"), detail: { row, counts } };
    ` },
    { name: "a GitHub project's list keeps #N and the Team list", cfg: h.REVIEW_CFG, body: `
      ${h.toReviews} await __until(() => __calls.some((x) => x.cmd === "pr_host")); await __sleep(50);
      return { ok: !!__q('[data-list="team"]') && __q('.pr-row[data-number="12"]').textContent.includes("#12") };
    ` },
    { name: "the setup checklist shows a GitLab row only when a saved project is on GitLab, with glab's sign-in command", cfg: { setup: { ...h.SETUP, glab: { installed: true, signedIn: false, needed: true } } }, body: `
      navigator.clipboard.writeText = async (t) => { window.__copied = t; };
      __q('.mtab[data-mode="inbox"]').click(); const row = await __until(() => __q('.setup-item[data-item="glab"]'));
      __q('.setup-item[data-item="glab"] .setup-fix').click(); await __until(() => window.__copied);
      return { ok: !row.hasAttribute("data-done") && window.__copied === "glab auth login", detail: JSON.stringify({ text: row.textContent, copied: window.__copied }) };
    ` },
    { name: "the setup checklist has no GitLab row when no project is on GitLab", cfg: { setup: { ...h.SETUP, glab: { installed: false, signedIn: false, needed: false } } }, body: `
      __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q("#setup-checklist .setup-item"));
      return { ok: !__q('.setup-item[data-item="glab"]') && document.querySelectorAll("#setup-checklist .setup-item").length > 3 };
    ` },
    { name: "Settings → Worktrees says the cleanup command never runs in pull request checkouts or untrusted folders", cfg: { trees: h.TREES }, body: `
      practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="worktrees"]').click();
      const box = await __until(() => __q("#wt-cleanup")); const text = box.parentElement.textContent;
      return { ok: text.includes("never runs in a pull request's checkout") && text.includes("trust"), detail: text };
    ` },
    { name: "git: picking a line in a renamed file commits the rename with it", cfg: { chatCwd: "/demo",
      diff: "diff --git a/old.txt b/new.txt\nsimilarity index 80%\nrename from old.txt\nrename to new.txt\nindex 1..2 100644\n--- a/old.txt\n+++ b/new.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n" }, body: `
      ${h.toChat} __q("#chat-changes").click(); await __until(() => __q("#changes-sheet .diff-select"));
      const picks = document.querySelectorAll("#changes-sheet .diff-select"); picks[0].click(); picks[1].dispatchEvent(new MouseEvent("click", { bubbles: true, shiftKey: true }));
      await __until(() => __q("#commit-selected")); __set(__q("#commit-message"), "x"); await __sleep(20); __q("#commit-selected").click();
      const c = await __until(() => __calls.find((x) => x.cmd === "git_commit_patch"));
      const want = "diff --git a/old.txt b/new.txt\\nrename from old.txt\\nrename to new.txt\\n--- a/old.txt\\n+++ b/new.txt\\n@@ -1,3 +1,3 @@\\n one\\n-two\\n+TWO\\n three\\n";
      return { ok: !!c && c.args.patch === want, detail: JSON.stringify(c && c.args.patch) };
    ` },
    { name: "automations: a QA automation's event shows the steps of its QA pass", cfg: { autos: [{ ...h.AUTOS[0], name: "nightly", kind: "github", event: "pr", action: "qa" }],
      autoHistory: [{ ts: "2026-12-12T09:00:00Z", outcome: "ran", status: "failed", space: "/demo/.practorum/run-20261212-090000-nightly", via: "GitHub PR #5" }] }, body: `
      ${h.toAutos} __q('.auto-row[data-name="nightly"] .auto-history').click();
      const btn = await __until(() => __q(".hist-steps")); btn.click();
      const steps = await __until(() => document.querySelectorAll(".hist-row-steps .qa-step").length === 2 && [...document.querySelectorAll(".hist-row-steps .qa-step")]);
      const asked = __calls.find((x) => x.cmd === "automation_qa_report");
      return { ok: !!steps && steps[0].dataset.pass === "true" && steps[1].dataset.pass === "false" && steps[1].textContent.includes("Click Export")
        && asked.args.space === "/demo/.practorum/run-20261212-090000-nightly" && !!__q(".hist-row-steps img"), detail: JSON.stringify({ n: steps && steps.length, args: asked && asked.args }) };
    ` },
    { name: "reviews: the walkthrough find box highlights its matches inside the layer on show", cfg: { ...h.REVIEW_CFG,
      layers: { product: "You can export a list. Export works offline.", internal: "- the export module", architecture: "Plain.", coverage: "No tests." } }, body: `
      ${h.openPr} await __until(() => __q('[data-tab="pr-summary"]')); ${h.prTab("summary")}
      __q("#summary-ask").click(); await __until(() => document.querySelectorAll("#pr-summary [data-layer]").length === 4);
      __set(__q("#walk-find"), "export");
      const marked = () => { const hl = CSS.highlights.get("walk-find"); return hl ? [...hl].map((r) => r.toString()) : []; };
      const product = await __until(() => marked().length === 2 && marked());
      const hit = await __until(() => [...document.querySelectorAll("#pr-summary .walk-hit")].find((b) => b.textContent.includes("module"))); hit.click();
      const internal = await __until(() => __q('#pr-summary [role="tabpanel"]').dataset.shown === "internal" && marked().length === 1 && marked());
      __set(__q("#walk-find"), ""); const cleared = await __until(() => marked().length === 0);
      return { ok: !!product && product.every((t) => t.toLowerCase() === "export") && !!internal && __q("#walk-find").value === "" && cleared,
        detail: JSON.stringify({ product, internal }) };
    ` },
  ];
};
