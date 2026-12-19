// wave-10-files-reviews checks: the default export gets the helpers of ui-check.mjs and returns its checks.
export const stub = ``;

const DONE = { open: false, draft: false, mergeable: "UNKNOWN", state: "UNKNOWN", review: "", conflicts: false, ready: false,
  failing: [], pending: [], required: [], blockers: [], brief: "" };

export default (h) => [
  { name: "reviews: a merged pull request's merge card says Merged and drops the mergeability lines; a closed one says Closed",
    cfg: { ...h.REVIEW_CFG, mergeStatus: { ...DONE, merged: true } }, body: `
    ${h.openPr} const merged = await __until(() => (__q("#merge-head") || {}).textContent === "Merged");
    const card = __q("#pr-mergeability").textContent, lines = !/Conflicts|GitHub has not finished|review/i.test(card) && !__q("#merge-fix");
    __cfg.mergeStatus = { ...__cfg.mergeStatus, merged: false };
    __q('.pr-row[data-number="13"]').click(); await __until(() => __calls.filter((x) => x.cmd === "pr_view").pop().args.number === 13);
    const closed = await __until(() => (__q("#merge-head") || {}).textContent === "Closed");
    return { ok: merged && lines && closed, detail: JSON.stringify({ merged, lines, closed, card }) };` },
];
