"""Engine interface: the pluggable 'brain'.

The orchestrator and workers call an Engine. The real engine (added later, with
keys) talks to a model API behind this same interface; the fake engine is
deterministic so the whole loop is testable now, with no network and no keys.

An engine has two jobs:
  plan(brief)        -> a Contract (orchestrator role)
  execute(feature, cwd) -> str  (worker role: do the task in cwd, return a summary)
"""
from __future__ import annotations
from pathlib import Path
from typing import Protocol

from .. import managed
from ..contract import Contract, Feature


class UsageLimit(RuntimeError):
    """The agent CLI hit its plan's usage or rate limit. Not the feature's fault: wait, then try again.

    `reset_at` is the epoch time the limit lifts, when the CLI said so. `raw` is the error text it was read
    from, kept so that real limit messages can be checked against the pattern that matched them.
    """
    def __init__(self, message: str, reset_at: float | None = None, raw: str = ""):
        super().__init__(message)
        self.reset_at = reset_at
        self.raw = raw or message


class Engine(Protocol):
    name: str

    # every role may report what it used to `sink` as {"event": "usage", ...} records
    def plan(self, brief: str, cwd: Path | None = None, sink=None) -> Contract: ...

    # `sink(record_dict)` receives live events (reasoning, tool_call, tool_result,
    # agent_message) as the worker builds, so the UI can show the agent working.
    def execute(self, feature: Feature, cwd: Path, sink=None) -> str: ...

    # Optional review role. An engine used as the validator may also offer a
    # judge(feature, cwd, sink=None) -> (ok, note) that reviews the built result. When the
    # worker and validator engines are different models, this is the cross-vendor
    # second opinion. It can only fail a feature, never pass one that failed its
    # deterministic checks. Engines without `judge` skip the review.
    # def judge(self, feature: Feature, cwd: Path, sink=None) -> tuple[bool, str]: ...


def get_engine(name: str, model: str | None = None, mcp_config: str | None = None,
               effort: str = "", **kwargs) -> Engine:
    """Build an engine by name.

    'fake' is the deterministic test engine (ignores `model`/`mcp_config`/`effort`).
    'claude-code', 'codex' and 'grok' drive the matching signed-in agent CLI headlessly
    (no API key); `model`, `effort`, `timeout` and `mcp_config` pass through to them.
    """
    if name == "fake":
        from .fake import FakeEngine
        return FakeEngine(**kwargs)
    from .cli_agent import CliAgentEngine, BACKENDS
    if name in BACKENDS:
        managed.check_agent(name)
        from .grok import GrokEngine
        return (GrokEngine if name == "grok" else CliAgentEngine)(BACKENDS[name], model=(model or None),
                              mcp_config=(mcp_config or None), effort=effort or "", **kwargs)
    raise ValueError(f"unknown engine: {name!r} (available: fake, "
                     + ", ".join(BACKENDS) + ")")
