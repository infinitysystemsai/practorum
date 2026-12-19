import json
import time
import unittest

from practorum import automations as au
from practorum import safe_regex as sr


class SafeRegexMatches(unittest.TestCase):
    def test_the_subset_matches_like_a_search(self):
        cases = [
            ("open", "reopened", True), ("^open", "reopened", False), ("^open$", "open", True), ("ed$", "opened", True),
            ("a.c", "abc", True), ("a.c", "ac", False), ("colou?r", "color", True), ("colou?r", "colour", True),
            ("ab+c", "ac", False), ("ab+c", "abbbc", True), ("ab*c", "ac", True), ("(foo|bar)-\\d+", "x bar-12", True),
            ("(foo|bar)-\\d+", "baz-12", False), ("^v\\d{1,3}\\.\\d{1,3}$", "v1.20", True), ("^v\\d{1,3}\\.\\d{1,3}$", "v1.2000", False),
            ("^a{3}$", "aaa", True), ("^a{3}$", "aa", False), ("^a{2,}$", "aaaaa", True), ("[a-c]+x", "zbcx", True),
            ("[^a-c]x", "bx", False), ("[^a-c]x", "dx", True), ("\\w+@\\w+", "me@host", True), ("\\s", "nospace", False),
            ("release/.*", "release/1.2", True), ("[.]", "a", False), ("\\[x\\]", "[x]", True), ("", "anything", True),
            ("é+", "café", True), ("a|", "zzz", True),
        ]
        for pattern, text, want in cases:
            with self.subTest(pattern=pattern, text=text):
                self.assertIs(sr.compile(pattern).search(text), want)

    def test_unsupported_and_unsafe_patterns_are_refused_with_a_reason(self):
        for pattern in ["(a)\\1", "(?=a)", "(?<=a)b", "(?:a)", "(?i)a", "\\b", "\\k<x>", "a{2", "a{3,1}", "a{0,51}", "a**",
                        "*a", "+", "(a", "a)", "[a", "[z-a]", "a\\", "x" * 201, "\\p{L}", "a\x00", "a*?"]:
            with self.subTest(pattern=pattern), self.assertRaises(ValueError):
                sr.compile(pattern)

    def test_a_pattern_that_grows_too_big_is_refused(self):
        with self.assertRaises(ValueError):
            sr.compile("((a{50}){50}){50}")

    def test_repeats_of_an_empty_group_compile_at_once(self):
        start = time.monotonic()
        for pattern in ["((((()){50}){50}){50}){50}", "(" * 30 + "x{0}" + "){50}" * 30]:
            with self.subTest(pattern=pattern[:30]):
                self.assertTrue(sr.compile(pattern).search("anything"))
        self.assertLess(time.monotonic() - start, 0.5)

    def test_a_pattern_that_backtracks_badly_in_re_runs_in_linear_time(self):
        rx = sr.compile("^(a+)+$")
        start = time.monotonic()
        self.assertFalse(rx.search("a" * 3000 + "b"))
        self.assertLess(time.monotonic() - start, 2.0)
        rx = sr.compile("(x+x+)+y")
        start = time.monotonic()
        self.assertFalse(rx.search("x" * 4000))
        self.assertLess(time.monotonic() - start, 3.0)

    def test_only_the_first_characters_of_a_long_value_are_looked_at(self):
        self.assertFalse(sr.compile("needle").search("x" * sr.SUBJECT_MAX + "needle"))
        self.assertTrue(sr.compile("needle").search("x" * 10 + "needle"))


class WebhookFilterMatches(unittest.TestCase):
    def test_the_matches_filter_checks_the_value_at_the_path(self):
        flt = {"path": "ref", "op": "matches", "value": "^refs/heads/release/\\d+$"}
        self.assertTrue(au.payload_matches(flt, json.dumps({"ref": "refs/heads/release/12"}).encode()))
        self.assertFalse(au.payload_matches(flt, json.dumps({"ref": "refs/heads/main"}).encode()))
        self.assertFalse(au.payload_matches(flt, b"{}"))
        nums = {"path": "n", "op": "matches", "value": "^4\\d$"}
        self.assertTrue(au.payload_matches(nums, b'{"n": 42}'))
        items = {"path": "labels", "op": "matches", "value": "^bug"}
        self.assertTrue(au.payload_matches(items, b'{"labels": ["docs", "bug-ui"]}'))
        self.assertFalse(au.payload_matches(items, b'{"labels": ["docs"]}'))

    def test_a_saved_filter_with_a_bad_pattern_never_matches(self):
        self.assertFalse(au.payload_matches({"path": "a", "op": "matches", "value": "(a)\\1"}, b'{"a": "aa"}'))

    def test_installing_a_webhook_checks_its_pattern(self):
        reg = {}
        out = au._trigger_settings("webhook", "w", {"filter_path": "action", "filter_op": "matches", "filter_value": "^(opened|reopened)$"}, reg)
        self.assertEqual(out["filter"], {"path": "action", "op": "matches", "value": "^(opened|reopened)$"})
        with self.assertRaises(ValueError) as e:
            au._trigger_settings("webhook", "w", {"filter_path": "action", "filter_op": "matches", "filter_value": "(?=x)"}, reg)
        self.assertIn("pattern", str(e.exception))


if __name__ == "__main__":
    unittest.main()
