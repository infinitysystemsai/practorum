"""What a Codex call costs: an estimate from its tokens and practorum/prices.json, so the dollar limit can stop a run."""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import prices
from practorum.budget import Budget
from practorum.engine.cli_agent import CLAUDE_CODE, CODEX, CliAgentEngine
from practorum.runner import Practorum

from tests.test_run_guards import Base

# one `codex exec --json` call; the numbers codex-cli 0.178 printed for a request the API counted as 12000 input tokens,
# 4000 of them read from the cache and 7000 written to it, and 300 output tokens, 120 of them reasoning
USAGE = {"input_tokens": 12000, "cached_input_tokens": 4000, "cache_write_input_tokens": 7000, "output_tokens": 300,
         "reasoning_output_tokens": 120}
SID = "01a28eab-4bad-7cc1-af60-df61723fda33"
TABLE = {"date": "2026-01-01", "source": "test", "models": {
    "m-1": {"input": 2.0, "cached": 0.5, "cache_write": 2.5, "output": 10.0},
    "m-old": {"input": 2.0, "cached": 0.5, "output": 10.0}}}
COST = (1000 * 2.0 + 4000 * 0.5 + 7000 * 2.5 + 300 * 10.0) / 1e6   # 0.0245

# a stand-in `codex exec`: a plan for the first call, then builds that each write one file
FAKE = r'''
import json, os, sys
prompt = sys.stdin.read()
say = lambda o: print(json.dumps(o), flush=True)
say({"type": "thread.started", "thread_id": os.environ["FAKE_SID"]})
if "planning step" in prompt:
    text = json.dumps({"features": [{"id": i, "description": i, "checks": [{"id": i, "kind": "file_contains",
        "params": {"path": i + ".txt", "needle": i}}]} for i in ("f1", "f2", "f3")]})
else:
    name = next(i for i in ("f1", "f2", "f3") if "Feature " + i in prompt)
    open(name + ".txt", "w").write(name)
    text = "done"
say({"type": "item.completed", "item": {"type": "agent_message", "text": text}})
say({"type": "turn.completed", "usage": json.loads(os.environ["FAKE_USAGE"])})
'''


class EstimateTest(unittest.TestCase):
    def setUp(self):
        p = mock.patch.object(prices, "PRICES", TABLE["models"])
        p.start()
        self.addCleanup(p.stop)

    def test_each_input_token_has_one_rate_and_reasoning_is_part_of_the_output(self):
        self.assertAlmostEqual(prices.estimate("m-1", USAGE), COST, places=9)

    def test_a_model_without_a_write_rate_takes_written_tokens_as_input(self):
        self.assertAlmostEqual(prices.estimate("m-old", USAGE), (8000 * 2.0 + 4000 * 0.5 + 300 * 10.0) / 1e6, places=9)

    def test_an_older_cli_that_reports_no_writes(self):
        self.assertAlmostEqual(prices.estimate("m-1", {"input_tokens": 900, "cached_input_tokens": 700, "output_tokens": 50}),
                               (200 * 2.0 + 700 * 0.5 + 50 * 10.0) / 1e6, places=9)

    def test_an_unknown_or_unnamed_model_has_no_price(self):
        for model in ("m-2", "M-1", "", None, "@src/m-1"):
            self.assertIsNone(prices.estimate(model, USAGE), model)

    def test_odd_numbers_never_lower_the_cost_below_zero(self):
        self.assertEqual(prices.estimate("m-1", {"input_tokens": 0, "cached_input_tokens": -5, "output_tokens": -9}), 0)


class TableTest(unittest.TestCase):
    def test_the_shipped_table_names_its_source_and_day_and_every_rate_is_usable(self):
        t = json.loads(Path(prices.__file__).with_name("prices.json").read_text())
        self.assertRegex(t["date"], r"^\d{4}-\d\d-\d\d$")
        self.assertTrue(t["source"].startswith("https://"))
        for name, r in t["models"].items():
            self.assertLessEqual({"input", "cached", "output"}, set(r), name)
            self.assertLessEqual(set(r), {"input", "cached", "cache_write", "output"}, name)
            self.assertTrue(all(isinstance(v, (int, float)) and v > 0 for v in r.values()), name)
            self.assertTrue(r["cached"] < r["input"] < r["output"], name)

    def test_the_models_the_app_offers_have_a_price(self):
        offered = json.loads((Path(__file__).resolve().parents[1] / "desktop/ui/src/lib/models.json").read_text())["codex"]
        for m in offered:
            if m["id"] and not m.get("deprecated"):
                self.assertIsNotNone(prices.estimate(m["id"], USAGE), m["id"])


class _Codex(Base):
    """A stand-in `codex` on PATH, with its own CODEX_HOME, state and price table."""
    def setUp(self):
        super().setUp()
        self.home = Path(self.tmp.name) / "codex-home"
        exe = Path(self.tmp.name) / "bin" / "codex"
        exe.parent.mkdir()
        exe.write_text(f"#!{sys.executable}\n" + FAKE)
        exe.chmod(0o755)
        for p in (mock.patch.object(prices, "PRICES", TABLE["models"]),
                  mock.patch.dict(os.environ, {"PATH": f"{exe.parent}:{os.environ['PATH']}", "CODEX_HOME": str(self.home),
                                               "PRACTORUM_STATE": str(Path(self.tmp.name) / "state"), "FAKE_SID": SID,
                                               "FAKE_USAGE": json.dumps(USAGE)})):
            p.start()
            self.addCleanup(p.stop)

    def session(self, model, provider="openai"):
        """The record Codex keeps of the session: which provider it uses and, per turn, the model."""
        d = self.home / "sessions/2026/01/01"
        d.mkdir(parents=True)
        (d / f"rollout-2026-01-01T00-00-00-{SID}.jsonl").write_text("".join(json.dumps(r) + "\n" for r in (
            {"type": "session_meta", "payload": {"id": SID, "model_provider": provider}},
            {"type": "turn_context", "payload": {"model": "before"}},
            {"type": "event_msg", "payload": {"type": "token_count"}},
            {"type": "turn_context", "payload": {"model": model}})))

    def usage(self, model=None, backend=CODEX):
        got = []
        CliAgentEngine(backend, model=model)._run("planning step", self.repo, write=False, sink=got.append)
        return next(r for r in got if r["event"] == "usage")


class UsageEventTest(_Codex):
    def test_a_chosen_model_gets_an_estimate_marked_as_one(self):
        ev = self.usage("m-1")
        self.assertEqual((ev["cost_usd"], ev["cost_estimated"]), (round(COST, 6), True))
        self.assertEqual((ev["input_tokens"], ev["cached_tokens"], ev["output_tokens"]), (12000, 4000, 300))

    def test_the_default_model_is_the_one_codex_says_it_used(self):
        self.session("m-1")
        self.assertEqual(self.usage()["cost_usd"], round(COST, 6))

    def test_the_default_model_without_a_record_has_no_cost(self):
        ev = self.usage()
        self.assertNotIn("cost_usd", ev)
        self.assertEqual(ev["no_price"], "the default model")

    def test_an_unknown_model_has_no_cost(self):
        ev = self.usage("m-2")
        self.assertNotIn("cost_usd", ev)
        self.assertEqual(ev["no_price"], "m-2")

    def test_a_provider_of_the_users_own_codex_settings_has_no_cost(self):
        self.session("m-1", provider="azure")
        self.assertNotIn("cost_usd", self.usage("m-1"))
        self.assertNotIn("cost_usd", self.usage())

    def test_a_model_source_of_the_users_own_has_no_cost_even_for_a_known_model_id(self):
        from practorum import providers
        src = {"mine": {"kind": "openai", "name": "Mine", "base_url": "https://example.test/v1", "key": "k"}}
        with mock.patch.object(providers, "PROVIDERS", src):
            ev = self.usage("@mine/m-1")
        self.assertNotIn("cost_usd", ev)
        self.assertEqual(ev["no_price"], "@mine/m-1")

    def test_a_retired_id_costs_what_its_replacement_costs(self):
        self.home.mkdir()
        (self.home / "models_cache.json").write_text(json.dumps({"models": [
            {"slug": "m-gone", "upgrade": {"model": "m-1", "retirement_at": "2020-01-01"}}]}))
        self.assertEqual(self.usage("m-gone")["cost_usd"], round(COST, 6))

    def test_a_usage_event_with_a_cost_of_its_own_is_not_changed(self):
        ev = {"event": "usage", "input_tokens": 1, "cached_tokens": 0, "output_tokens": 1, "cost_usd": 0.5}
        got = CliAgentEngine(CLAUDE_CODE, model="m-1")._priced(dict(ev), {"type": "result", "usage": USAGE}, "")
        self.assertEqual(got, ev)

    def test_a_streamed_build_and_the_app_servers_turn_are_priced_too(self):
        eng, got = CliAgentEngine(CODEX), []
        done = {"type": "turn.completed", "usage": USAGE, "model": "m-1", "provider": "openai"}
        eng._stream([sys.executable, "-c", f"print({json.dumps(json.dumps(done))})"], self.repo, None, got.append)
        self.assertEqual(got[0]["cost_usd"], round(COST, 6))

    def test_a_resumed_exec_turn_counts_the_whole_thread_so_it_has_no_cost(self):
        eng, got = CliAgentEngine(CODEX, model="m-1"), []
        with mock.patch.dict(os.environ, {"PRACTORUM_CODEX_EXEC": "1"}):
            eng.chat("planning step", cwd=self.repo, sink=got.append, resume_id=SID)
            self.assertNotIn("cost_usd", next(r for r in got if r["event"] == "usage"))
            eng.chat("planning step", cwd=self.repo, sink=got.append)
        self.assertEqual(got[-1]["cost_usd"], round(COST, 6))


class RunTest(_Codex):
    def run_it(self, model, usd):
        eng = CliAgentEngine(CODEX, model=model)
        rep = Practorum(self.repo, eng, space_root=self.space, max_parallel=1, budget=Budget(max_usd=usd)).run("make three files")
        from practorum.space import ContextSpace
        return rep, ContextSpace(rep.space).all_records()

    def test_a_codex_run_stops_at_its_dollar_limit(self):
        rep, _ = self.run_it("m-1", COST * 1.5)   # the plan and the first build pass it
        self.assertEqual(rep.status, "failed")
        self.assertIn("cost budget exceeded", rep.reason)
        self.assertIn("estimated at API prices", rep.reason)
        self.assertFalse((self.repo / "f2.txt").exists(), "the second build never started")

    def test_a_resume_still_says_that_the_cost_is_an_estimate(self):
        rep, _ = self.run_it("m-1", COST * 1.5)
        again = Practorum(self.repo, CliAgentEngine(CODEX, model="m-1"), space_root=self.space, budget=Budget(max_usd=COST * 1.5)).resume(rep.space)
        self.assertRegex(again.reason, r"cost budget exceeded \(.*estimated at API prices\)")

    def test_a_model_without_a_price_gives_one_warning_and_the_run_goes_on(self):
        rep, recs = self.run_it("m-2", 0.001)
        self.assertEqual(rep.status, "done", rep.reason)
        self.assertEqual([r["text"] for r in recs if r["event"] == "warning" and "price" in r["text"]],
                         ["no price for m-2: the dollar limit cannot stop this run"])

    def test_no_warning_without_a_dollar_limit(self):
        _, recs = self.run_it("m-2", 0)
        self.assertFalse([r for r in recs if r["event"] == "warning" and "price" in r["text"]])


if __name__ == "__main__":
    unittest.main()
