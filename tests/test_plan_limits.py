"""Claude's plan windows (from the stream's rate_limit_event) are kept in the app's state for Stats → Plan limits."""
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum.engine.cli_agent import _normalize

# the shape the CLI prints in --output-format stream-json (seen from claude 2.1.346)
EVENT = {"type": "rate_limit_event", "rate_limit_info": {
    "status": "allowed", "resetsAt": 1797710400, "rateLimitType": "seven_day", "overageStatus": "rejected",
    "unifiedWindows": {"seven_day": {"utilization": 0.22, "resetsAt": 1797710400, "status": "allowed"},
                       "five_hour": {"utilization": 0.9, "resetsAt": 1797600000, "status": "allowed_warning"},
                       "../x": {"utilization": 0.5, "resetsAt": 1}, "seven_day_opus": {"utilization": "lots"}}},
    "session_id": "s1"}


class PlanLimitsTest(unittest.TestCase):
    def test_a_rate_limit_event_saves_each_window(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PRACTORUM_STATE": d}):
            evs, sid, final = _normalize("claude-json", EVENT)
            self.assertEqual((evs, sid, final), ([], None, None), "nothing in the thread")
            saved = json.loads((Path(d) / "plan-limits" / "claude.json").read_text())
            self.assertEqual(saved["windows"], [
                {"window": "5h", "used": 90.0, "resets_at": 1797600000, "status": "allowed_warning"},
                {"window": "weekly", "used": 22.0, "resets_at": 1797710400, "status": "allowed"}])
            self.assertIsInstance(saved["at"], int)

    def test_an_event_without_good_windows_saves_nothing(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PRACTORUM_STATE": d}):
            _normalize("claude-json", {"type": "rate_limit_event", "rate_limit_info": {"unifiedWindows": {"x y": {"utilization": 2}}}})
            _normalize("claude-json", {"type": "rate_limit_event", "rate_limit_info": "nope"})
            self.assertFalse((Path(d) / "plan-limits").exists())

    def test_the_older_shape_with_one_window_is_read_too(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PRACTORUM_STATE": d}):
            _normalize("claude-json", {"type": "rate_limit_event", "rate_limit_info": {
                "status": "allowed_warning", "resetsAt": 1797600000, "rateLimitType": "five_hour", "utilization": 0.81}})
            saved = json.loads((Path(d) / "plan-limits" / "claude.json").read_text())
            self.assertEqual(saved["windows"], [{"window": "5h", "used": 81.0, "resets_at": 1797600000, "status": "allowed_warning"}])

    def test_events_with_one_window_each_keep_the_other_windows(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PRACTORUM_STATE": d}):
            one = lambda kind, used: {"type": "rate_limit_event", "rate_limit_info": {
                "status": "allowed", "resetsAt": 1797600000, "rateLimitType": kind, "utilization": used}}
            _normalize("claude-json", one("five_hour", 0.5))
            _normalize("claude-json", one("seven_day", 0.2))
            _normalize("claude-json", one("five_hour", 0.6))
            saved = json.loads((Path(d) / "plan-limits" / "claude.json").read_text())
            self.assertEqual([(w["window"], w["used"]) for w in saved["windows"]], [("5h", 60.0), ("weekly", 20.0)])
