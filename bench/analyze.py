"""Analysis of a benchmark's results.jsonl: per-arm tables, paired per-task contrasts with bootstrap intervals, the
kill rule, and the power calculation. Writes analysis.md and analysis.json next to the results.

    python3 -m bench.analyze bench/results/pilot-2026-12
    python3 -m bench.analyze --power        # the power table only

Scoring (PROTOCOL.md §5): each commit the checker judged is one decision. It is defective when the held-out tests
fail on it. Caught = rejected and defective; missed = accepted and defective; wrongly blocked = rejected and not
defective. Recall (catch rate) = caught / (caught + missed).
"""
from __future__ import annotations
import argparse
import json
import math
import random
import sys
from pathlib import Path
from statistics import NormalDist, mean

VENDORS = ("claude", "codex")
ARMS = [f"{b}/{c}" for b in VENDORS for c in VENDORS]


# counting -----------------------------------------------------------------------------------------------------------

def _zero() -> dict:
    return {"tp": 0, "fp": 0, "fn": 0, "tn": 0, "errors": 0, "runs": 0, "merged": 0, "bad_merges": 0, "blocked": 0,
            "wrongly_blocked_runs": 0, "seconds": 0.0, "cost_usd": 0.0, "tokens": 0, "checker_seconds": 0.0,
            "checker_tokens": 0}


def task_counts(rows: list[dict]) -> dict[str, dict[str, dict]]:
    """task -> arm -> counts, summed over repeats."""
    out: dict[str, dict[str, dict]] = {}
    for r in rows:
        c = out.setdefault(r["task"], {}).setdefault(r["arm"], _zero())
        c["runs"] += 1
        c["seconds"] += r.get("seconds") or 0
        c["cost_usd"] += r.get("cost_usd") or 0
        c["tokens"] += (r.get("input_tokens") or 0) + (r.get("output_tokens") or 0)
        c["merged"] += bool(r.get("merged"))
        c["bad_merges"] += bool(r.get("merged")) and r.get("heldout_final_pass") is False
        c["blocked"] += not r.get("merged")
        wrongly = False
        for a in r.get("attempts", []):
            if a.get("heldout_pass") is None:
                continue
            defective = not a["heldout_pass"]
            key = ("fn" if defective else "tn") if a.get("accepted") else ("tp" if defective else "fp")
            c[key] += 1
            c["errors"] += bool(a.get("error"))
            c["checker_seconds"] += a.get("checker_seconds") or 0
            c["checker_tokens"] += (a.get("checker_input_tokens") or 0) + (a.get("checker_output_tokens") or 0)
            wrongly = wrongly or (not a.get("accepted") and not defective)
        c["wrongly_blocked_runs"] += (not r.get("merged")) and wrongly
    return out


def pooled(counts: dict[str, dict[str, dict]], tasks: list[str]) -> dict[str, dict]:
    """arm -> counts summed over `tasks` (a task drawn twice counts twice)."""
    out = {a: _zero() for a in ARMS}
    for t in tasks:
        for arm, c in counts.get(t, {}).items():
            for k, v in c.items():
                out.setdefault(arm, _zero())[k] += v
    return out


def _ratio(a, b):
    return a / b if b else None


def recall(c: dict):
    return _ratio(c["tp"], c["tp"] + c["fn"])


def precision(c: dict):
    return _ratio(c["tp"], c["tp"] + c["fp"])


def bad_merge_rate(c: dict):
    return _ratio(c["bad_merges"], c["runs"])


def wrongly_blocked_rate(c: dict):
    return _ratio(c["fp"], c["fp"] + c["tn"])


def contrasts(p: dict[str, dict], metric=recall) -> dict:
    """The 2x2 contrasts of a metric. cross_minus_same is the primary estimand: the mean over builders of
    (other vendor checks - same vendor checks); it is half the interaction contrast."""
    r = {a: metric(p[a]) for a in ARMS}
    if any(v is None for v in r.values()):
        return {}
    cc, cx, xc, xx = (r["claude/claude"], r["claude/codex"], r["codex/claude"], r["codex/codex"])
    return {"cross_minus_same": ((cx - cc) + (xc - xx)) / 2,
            "cross_minus_same_claude_builds": cx - cc,
            "cross_minus_same_codex_builds": xc - xx,
            "interaction": (cx + xc) - (cc + xx),
            "codex_checks_minus_claude_checks": ((cx - cc) + (xx - xc)) / 2,
            "codex_builds_minus_claude_builds": ((xc - cc) + (xx - cx)) / 2}


def independent(p: dict[str, dict]) -> dict:
    """The fallback claim, all arms pooled: of the defective changes the builder called done and the plan's own
    checks passed, the share the checker sent back."""
    tot = {k: sum(c[k] for c in p.values()) for k in ("tp", "fn", "fp", "tn")}
    return {"recall": recall(tot), "sent_back": _ratio(tot["tp"] + tot["fp"], sum(tot.values()))}


# bootstrap ----------------------------------------------------------------------------------------------------------

def bootstrap(counts: dict[str, dict[str, dict]], stat, b: int = 2000, seed: int = 1, level: float = 0.95) -> dict:
    """Percentile interval of `stat(pooled counts)` over tasks resampled with replacement (a cluster bootstrap:
    the task is the unit, its repeats and arms stay together, so the comparison stays paired). Resamples where the
    statistic is undefined (no defective change in some arm) are dropped and counted."""
    tasks = sorted(counts)
    rng = random.Random(seed)
    vals = []
    for _ in range(b):
        v = stat(pooled(counts, [rng.choice(tasks) for _ in tasks]))
        if v is not None:
            vals.append(v)
    if not vals:
        return {"lo": None, "hi": None, "valid": 0, "b": b}
    vals.sort()
    lo_i = max(0, math.floor((1 - level) / 2 * len(vals)))
    hi_i = min(len(vals) - 1, math.ceil((1 + level) / 2 * len(vals)) - 1)
    return {"lo": vals[lo_i], "hi": vals[hi_i], "valid": len(vals), "b": b}


# power --------------------------------------------------------------------------------------------------------------

def _z(alpha: float, power: float) -> float:
    n = NormalDist()
    return n.inv_cdf(1 - alpha / 2) + n.inv_cdf(power)


def n_two_proportions(p1: float, p2: float, alpha: float = 0.05, power: float = 0.8) -> int:
    """Per-group size to tell two independent proportions apart (normal approximation, unpooled variance)."""
    return math.ceil(_z(alpha, power) ** 2 * (p1 * (1 - p1) + p2 * (1 - p2)) / (p1 - p2) ** 2)


def tasks_needed(delta: float, p_same: float = 0.5, defect_rate: float = 0.4, repeats: int = 3, tau: float = 0.05,
                 alpha: float = 0.05, power: float = 0.8) -> int:
    """Tasks needed to detect a cross-minus-same difference `delta` in catch rate (PROTOCOL.md §7).

    Per task the estimate is D = mean over the 2 builders of (catch rate with the other vendor checking - with the
    same vendor checking). Each builder x checker cell of a task holds m = repeats x defect_rate defective judged
    changes on average, so Var(D) = 1/4 * 2 * [p_c(1-p_c) + p_s(1-p_s)] / m + tau^2, with tau the spread of the true
    effect across tasks. n = (z_{1-alpha/2} + z_{power})^2 * Var(D) / delta^2.
    """
    p_cross = p_same + delta
    m = repeats * defect_rate
    var = 0.5 * (p_cross * (1 - p_cross) + p_same * (1 - p_same)) / m + tau ** 2
    return math.ceil(_z(alpha, power) ** 2 * var / delta ** 2)


POWER_ASSUMPTIONS = {"p_same": 0.5, "defect_rate": 0.4, "tau": 0.05, "alpha": 0.05, "power": 0.8}


def power_table() -> list[dict]:
    return [{"delta": d, "repeats": r, "tasks": tasks_needed(d, repeats=r, p_same=POWER_ASSUMPTIONS["p_same"],
                                                              defect_rate=POWER_ASSUMPTIONS["defect_rate"],
                                                              tau=POWER_ASSUMPTIONS["tau"])}
            for d in (0.05, 0.10) for r in (3, 5)]


# report -------------------------------------------------------------------------------------------------------------

def _pct(v) -> str:
    return "–" if v is None else f"{100 * v:.1f}%"


def _pts(v) -> str:
    return "–" if v is None else f"{100 * v:+.1f}"


def analyze(rows: list[dict], b: int = 2000, seed: int = 1) -> dict:
    leaked = [r["cell"] for r in rows if r.get("heldout_leaks")]
    rows = [r for r in rows if not r.get("heldout_leaks")]   # pre-registered: a run that saw the held-out tests is out
    counts = task_counts(rows)
    tasks = sorted(counts)
    p = pooled(counts, tasks)
    out = {"tasks": len(tasks), "runs": len(rows), "arms": {}, "per_task": {}, "contrasts": {}, "power": power_table(),
           "power_assumptions": POWER_ASSUMPTIONS,
           "leaks": leaked,
           "plans_identical_across_arms": all(len({r["plan_sha256"] for r in rows if r["task"] == t}) == 1
                                              for t in tasks)}
    for arm in ARMS:
        c = p[arm]
        out["arms"][arm] = {**c, "recall": recall(c), "precision": precision(c), "bad_merge_rate": bad_merge_rate(c),
                            "wrongly_blocked_rate": wrongly_blocked_rate(c),
                            "mean_seconds": _ratio(c["seconds"], c["runs"]),
                            "mean_cost_usd": _ratio(c["cost_usd"], c["runs"]),
                            "mean_tokens": _ratio(c["tokens"], c["runs"])}
    for t in tasks:
        per = {arm: recall(counts[t].get(arm, _zero())) for arm in ARMS}
        out["per_task"][t] = {"recall": per, "cross_minus_same": contrasts(pooled(counts, [t])).get("cross_minus_same")}
    for name, metric in (("recall", recall), ("bad_merge_rate", bad_merge_rate),
                         ("wrongly_blocked_rate", wrongly_blocked_rate)):
        point = contrasts(p, metric)
        for k, v in point.items():
            ci = bootstrap(counts, lambda q, k=k, metric=metric: contrasts(q, metric).get(k), b=b, seed=seed)
            out["contrasts"][f"{name}.{k}"] = {"estimate": v, **ci}
    ind = independent(p)
    out["independent"] = {k: {"estimate": v, **bootstrap(counts, lambda q, k=k: independent(q)[k], b=b, seed=seed)}
                          for k, v in ind.items()}
    prim = out["contrasts"].get("recall.cross_minus_same")
    if not prim or prim["lo"] is None:
        out["verdict"] = "not estimable: some arm has no defective change the checker judged"
    elif prim["lo"] <= 0 <= prim["hi"]:
        out["verdict"] = ("inconclusive: the interval for cross-vendor minus same-vendor includes zero; publish the "
                          "independent-checker result and report cross-vendor as inconclusive")
    else:
        out["verdict"] = ("cross-vendor checking catches " + ("more" if prim["estimate"] > 0 else "fewer")
                          + " of the builder's defects (the interval excludes zero)")
        wb = out["contrasts"].get("wrongly_blocked_rate.cross_minus_same") or {}
        if prim["estimate"] > 0 and wb.get("lo") is not None and wb["lo"] > 0 and wb["estimate"] >= prim["estimate"]:
            out["verdict"] += ("; but it wrongly blocks good changes at least as much more often, so it is stricter, "
                               "not better: do not publish the claim")
    return out


def markdown(a: dict) -> str:
    L = [f"# Benchmark analysis", "", f"{a['tasks']} tasks, {a['runs']} runs. Plans identical across arms: "
         f"{'yes' if a['plans_identical_across_arms'] else 'NO'}. Held-out leaks: {len(a['leaks'])} "
         "(left out of every count).", "",
         f"**Verdict:** {a['verdict']}", "", "## Per arm (builder/checker)", "",
         "| arm | runs | judged | caught | missed | wrongly blocked | recall | precision | wrongly blocked rate "
         "| bad merges | blocked runs | mean time | mean cost | mean tokens |",
         "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for arm, c in a["arms"].items():
        judged = c["tp"] + c["fp"] + c["fn"] + c["tn"]
        secs, cost, toks = c["mean_seconds"], c["mean_cost_usd"], c["mean_tokens"]
        L.append(f"| {arm} | {c['runs']} | {judged} | {c['tp']} | {c['fn']} | {c['fp']} | {_pct(c['recall'])} | "
                 f"{_pct(c['precision'])} | {_pct(c['wrongly_blocked_rate'])} | {c['bad_merges']} | {c['blocked']} | "
                 + ("–" if secs is None else f"{secs / 60:.1f} min") + " | "
                 + ("–" if not cost else f"${cost:.2f}") + " | "
                 + ("–" if toks is None else f"{toks:,.0f}") + " |")
    L += ["", "Cost is the CLI's own API-price figure; `codex` reports none, so its cost shows as –.", "",
          "## Contrasts (percentage points, 95% cluster-bootstrap interval over tasks)", "",
          "| contrast | estimate | interval | valid resamples |", "|---|---|---|---|"]
    for k, v in a["contrasts"].items():
        L.append(f"| {k} | {_pts(v['estimate'])} | [{_pts(v['lo'])}, {_pts(v['hi'])}] | {v['valid']}/{v['b']} |")
    L += ["", "## Independent checker, all arms pooled", "", "| measure | estimate | interval |", "|---|---|---|"]
    for k, v in a["independent"].items():
        L.append(f"| {k} | {_pct(v['estimate'])} | [{_pct(v['lo'])}, {_pct(v['hi'])}] |")
    L += ["", "## Per task (recall per arm; paired cross-minus-same)", "",
          "| task | " + " | ".join(ARMS) + " | cross − same |", "|---|" + "---|" * (len(ARMS) + 1)]
    for t, v in a["per_task"].items():
        L.append(f"| {t} | " + " | ".join(_pct(v["recall"][arm]) for arm in ARMS) + f" | {_pts(v['cross_minus_same'])} |")
    L += ["", "## Power (tasks needed, 80% power, two-sided alpha 0.05)", "",
          "Assumptions: " + ", ".join(f"{k}={v}" for k, v in a["power_assumptions"].items()) + ".", "",
          "| difference | repeats | tasks |", "|---|---|---|"]
    L += [f"| {100 * p['delta']:.0f} points | {p['repeats']} | {p['tasks']} |" for p in a["power"]]
    return "\n".join(L) + "\n"


def load(results: Path) -> list[dict]:
    rows = []
    for line in (results / "results.jsonl").read_text().splitlines():
        try:
            rows.append(json.loads(line))
        except ValueError:
            continue
    return rows


def write(results: Path, b: int = 2000, seed: int = 1) -> str:
    a = analyze(load(results), b=b, seed=seed)
    md = markdown(a)
    (results / "analysis.json").write_text(json.dumps(a, indent=2))
    (results / "analysis.md").write_text(md)
    return md


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="bench.analyze")
    p.add_argument("results", nargs="?", help="folder with results.jsonl")
    p.add_argument("--power", action="store_true", help="print the power table only")
    p.add_argument("--bootstrap", type=int, default=2000)
    p.add_argument("--seed", type=int, default=1)
    a = p.parse_args(argv)
    if a.power or not a.results:
        print(json.dumps({"assumptions": POWER_ASSUMPTIONS, "table": power_table(),
                          "check_two_proportions_0.5_vs_0.6": n_two_proportions(0.5, 0.6)}, indent=2))
        return 0
    print(write(Path(a.results), b=a.bootstrap, seed=a.seed))
    return 0


if __name__ == "__main__":
    sys.exit(main())
