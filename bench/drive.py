"""Run `practorum approve` for one benchmark cell and log every checker decision.

    BENCH_JUDGED=<file> python3 -m bench.drive approve --space <run folder>

The validator engine is wrapped so that each decision is written to BENCH_JUDGED with the commit it judged (kept
under refs/bench/ so the held-out tests can run on it after the run, when the runner has dropped its branch), the
time it took and the tokens it used. Nothing in the engine changes.
"""
from __future__ import annotations
import json
import os
import subprocess
import sys
import threading
import time

from practorum import cli

_lock = threading.Lock()
_seq = [0]


def _git(cwd, *args) -> str:
    return subprocess.run(["git", "-C", str(cwd), *args], capture_output=True, text=True, check=True).stdout.strip()


def _log(rec: dict) -> None:
    with _lock, open(os.environ["BENCH_JUDGED"], "a") as f:
        f.write(json.dumps(rec) + "\n")


class Checker:
    """The validator engine, unchanged, with its `judge` and `review_issues` calls recorded."""

    def __init__(self, inner):
        object.__setattr__(self, "_inner", inner)

    def __getattr__(self, name):
        return getattr(self._inner, name)

    def __setattr__(self, name, value):
        setattr(self._inner, name, value)

    def _call(self, kind: str, feature, cwd, sink, fn):
        commit = _git(cwd, "rev-parse", "HEAD")
        with _lock:
            _seq[0] += 1
            n = _seq[0]
        _git(cwd, "update-ref", f"refs/bench/{kind}/{n}", commit)
        used = {"input_tokens": 0, "cached_tokens": 0, "output_tokens": 0, "cost_usd": 0.0}

        def tally(ev):
            if ev.get("event") == "usage":
                for k in used:
                    used[k] += ev.get(k) or 0
            if sink:
                sink(ev)

        rec = {"n": n, "kind": kind, "feature": feature.id, "commit": commit, "by": self._inner.name}
        start = time.time()
        try:
            out = fn(tally)
        except Exception as e:   # the runner fails the attempt; the row says the checker erred
            _log({**rec, "ok": None, "error": str(e)[:300], "seconds": round(time.time() - start, 1), **used})
            raise
        ok = out[0] if kind == "judge" else all(r.get("ok") for r in out)
        note = out[1] if kind == "judge" else "; ".join(str(r.get("note", "")) for r in out)
        _log({**rec, "ok": bool(ok), "note": str(note)[:300], "seconds": round(time.time() - start, 1), **used})
        return out

    def judge(self, feature, cwd, sink=None):
        return self._call("judge", feature, cwd, sink, lambda s: self._inner.judge(feature, cwd, sink=s))

    def review_issues(self, feature, issues, cwd, sink=None):
        return self._call("issues", feature, cwd, sink,
                          lambda s: self._inner.review_issues(feature, issues, cwd, sink=s))


def _saved_practorum(*args, _orig=cli._saved_practorum, **kwargs):
    p = _orig(*args, **kwargs)
    if p is not None and p.validator_engine is not None:
        p.validator_engine = Checker(p.validator_engine)
    return p


def main(argv: list[str]) -> int:
    cli._saved_practorum = _saved_practorum
    return cli.main(argv)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
