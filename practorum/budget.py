"""A simple budget: cap the number of worker steps, the wall-clock time and the cost in USD.

Attempt limits alone do not bound the total spend; this adds an explicit
ceiling so an unattended run cannot run away.
"""
from __future__ import annotations
import threading
import time
from dataclasses import dataclass, field
from typing import Callable


class BudgetExceeded(RuntimeError):
    pass


@dataclass
class Budget:
    max_steps: int = 50
    max_seconds: float = 1800.0
    used_steps: int = 0
    started: float = 0.0
    max_usd: float = 0.0     # 0: no cost cap. Summed from the usage records' cost_usd
    used_usd: float = 0.0
    estimated: bool = False  # a part of used_usd is an estimate from tokens (practorum/prices.py)
    _lock: threading.Lock = field(default_factory=threading.Lock, repr=False, compare=False)
    # called with used_steps after each change: the runner keeps it in the run, so a resume goes on counting
    on_steps: Callable[[int], None] | None = field(default=None, repr=False, compare=False)

    def start(self) -> "Budget":
        self.started = time.monotonic()
        return self

    def spend(self, steps: int = 1) -> None:
        """Count `steps` up front; a step the budget refuses never ran, so it is not counted."""
        self.used_steps += steps
        try:
            self.check()
        except BudgetExceeded:
            self.used_steps -= steps
            raise
        self._steps_changed()

    def refund(self, steps: int = 1) -> None:
        self.used_steps -= steps
        self._steps_changed()

    def _steps_changed(self) -> None:
        if self.on_steps:
            self.on_steps(self.used_steps)

    def add_cost(self, usd, estimated: bool = False) -> None:
        if isinstance(usd, (int, float)) and usd > 0:
            with self._lock:   # parallel workers report usage at once
                self.used_usd += float(usd)
                self.estimated |= estimated

    def check_cost(self) -> None:
        if self.max_usd and self.used_usd > self.max_usd:
            raise BudgetExceeded(f"cost budget exceeded (${self.used_usd:.2f} of ${self.max_usd:.2f}"
                                 + (", estimated at API prices)" if self.estimated else ")"))

    def check(self) -> None:
        self.check_cost()
        if self.used_steps > self.max_steps:
            raise BudgetExceeded(f"step budget exceeded ({self.used_steps}/{self.max_steps})")
        if self.started and (time.monotonic() - self.started) > self.max_seconds:
            raise BudgetExceeded(f"time budget exceeded (> {self.max_seconds}s)")

    def remaining(self) -> dict:
        elapsed = (time.monotonic() - self.started) if self.started else 0.0
        return {"steps": self.max_steps - self.used_steps,
                "seconds": round(self.max_seconds - elapsed, 1),
                **({"usd": round(self.max_usd - self.used_usd, 4)} if self.max_usd else {})}
