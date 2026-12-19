"""An estimate of what an agent call costs, for a CLI that reports tokens and no cost (practorum/prices.json: the
vendor's API prices, with the page and the day they were read).

`input_tokens` holds all input: the tokens read from the prompt cache and the ones written to it are part of it, and each
token is charged at one of the three rates. `output_tokens` holds the reasoning tokens too.

shortcut: a turn's tokens are the sum of its requests, so one request over 272,000 input tokens (only possible with a
raised model_context_window) is charged at the short-context rate; estimate per request when the CLI reports them.
"""
from __future__ import annotations
import json
from pathlib import Path

PRICES: dict = json.loads(Path(__file__).with_name("prices.json").read_text(encoding="utf-8"))["models"]


def estimate(model: str | None, usage: dict) -> float | None:
    """The USD a call with this `usage` (as the CLI prints it) costs on `model`; None for a model without a price."""
    rate = PRICES.get(model or "")
    if rate is None:
        return None
    total, cached, written, output = (max(0, int(usage.get(k) or 0)) for k in (
        "input_tokens", "cached_input_tokens", "cache_write_input_tokens", "output_tokens"))
    plain = max(0, total - cached - written)
    return (plain * rate["input"] + cached * rate["cached"] + written * rate.get("cache_write", rate["input"])
            + output * rate["output"]) / 1e6
