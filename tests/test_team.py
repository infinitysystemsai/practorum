"""The team's rules in the engine: the stricter side wins, and rules that cannot be used stop the run, they never fall away."""
import base64
import json
import os
import subprocess
import sys
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import team
from practorum.budget import Budget
from practorum.contract import Check, Feature
from practorum.engine.fake import FakeEngine
from practorum.runner import Practorum
from practorum.space import ContextSpace
from practorum.validator import run_check
from tests.test_approval import _cli
from tests.test_merge_approval import MergeCase, User

BRIEF = "f1 :: create alpha :: writefile alpha.txt = alpha\n"
NONE = {"budget_usd": 0, "checks": [], "merge_approval": "off", "other_vendor": False}


class Counting(FakeEngine):
    plans = builds = 0

    def __init__(self, name="fake", **kw):
        super().__init__(**kw)
        self.name = name

    def plan(self, brief, cwd=None, sink=None):
        self.plans += 1
        return super().plan(brief, cwd)

    def execute(self, feature, cwd, sink=None):
        self.builds += 1
        return super().execute(feature, cwd, sink=sink)


class TeamCase(MergeCase):
    def setUp(self):
        super().setUp()
        self.state = self.root / "state"
        self.state.mkdir()
        env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)})
        env.start()
        self.addCleanup(env.stop)

    def rules(self, exp=3600, org="org1", typ="team_rules", **rules):
        payload = {"typ": typ, "sub": "me", "org": org, "name": "Acme", "version": 3, "salt": "pepper", "library": "",
                   "rules": json.dumps({**NONE, **rules}), "iat": 0, "exp": time.time() + exp}
        body = base64.urlsafe_b64encode(json.dumps(payload).encode()).decode().rstrip("=")
        (self.state / "team-rules.json").write_text(json.dumps({"token": f"h.{body}.s"}))

    def accept(self, *commands, repo="", org="org1"):
        (self.state / "team-accepted.json").write_text(json.dumps({"commands": [team.accept_id(org, repo, c) for c in commands]}))

    def go(self, seen=None, mode="off", engine=None, **kw):
        return super().go(seen or self.nobody, BRIEF, engine or Counting(), mode=mode, max_attempts=1, **kw)

    def nobody(self, rec, n=1):
        raise AssertionError("it asked")

    def remote(self, url):
        subprocess.run(["git", "-C", str(self.repo), "remote", "add", "origin", url], check=True)


class Unusable(TeamCase):
    """Rules that are not there, too old or damaged: no run, nothing planned."""

    def stopped(self, say):
        rep = self.go()
        self.assertEqual(rep.status, "failed")
        self.assertIn(say, rep.reason)
        self.assertEqual((self.engine.plans, self.engine.builds), (0, 0))

    def test_without_a_team_nothing_changes(self):
        self.assertEqual(self.go().status, "done")
        self.assertFalse(any(r.get("kind") == "team_rules" for r in ContextSpace(self.space).all_records()))

    def test_too_old(self):
        self.rules(exp=-1)
        self.stopped("too old")

    def test_missing_although_the_team_has_some(self):
        (self.state / "account.json").write_text('{"teamRules": true}')
        self.stopped("not on this computer")
        (self.state / "account.json").write_text('{"teamRules": false}')
        self.assertEqual(self.go().status, "done")

    def test_damaged(self):
        for text in ("", "{}", '{"token": "a.b"}', '{"token": 5}', "[]"):
            (self.state / "team-rules.json").write_text(text)
            self.assertIn("cannot be read", team.load(self.repo).problem, text)
        self.rules(typ="entitlements")
        self.stopped("cannot be read")

    def test_a_value_or_a_rule_that_is_not_known(self):
        for bad in ({"merge_approval": "never"}, {"budget_usd": -1}, {"budget_usd": True}, {"budget_usd": "5"},
                    {"other_vendor": "no"}, {"checks": [{"command": "x"}]}, {"checks": None},
                    {"checks": [{"repo": "", "command": "npm test\u202e"}]}, {"checks": [{"repo": "", "command": "a\nb"}]}):
            self.rules(**bad)
            self.assertIn("cannot be read", team.load(self.repo).problem, bad)
        self.rules(no_weekends=True)
        self.stopped("update the app")


class Stricter(TeamCase):
    def test_ask_before_merge(self):
        for own, theirs, wins in (("off", "always", "always"), ("always", "off", "always"), ("high", "always", "always"),
                                  ("always", "high", "always"), ("off", "high", "high"), ("off", "off", "off")):
            self.rules(merge_approval=theirs)
            self.assertEqual(Practorum(self.repo, FakeEngine(), space_root=self.space, merge_approval=own).merge_approval, wins)

    def test_the_team_asks_before_a_merge_and_again_at_a_resume(self):
        self.rules(merge_approval="always")
        self.go(self.stop)
        self.assertFalse((self.repo / "alpha.txt").exists())
        asked = []
        rep = self.again(lambda rec, n: (asked.append(rec), self.yes(rec)), Counting(), mode="off")
        self.assertEqual((rep.status, len(asked)), ("done", 1), rep.reason)

    def test_the_cost_of_a_run(self):
        for own, theirs, wins in ((0, 5, 5), (9, 5, 5), (3, 5, 3), (3, 0, 3), (0, 0, 0)):
            self.rules(budget_usd=theirs)
            p = Practorum(self.repo, FakeEngine(), space_root=self.space, budget=Budget(max_usd=own or None))
            self.assertEqual(p.budget.max_usd or 0, wins, (own, theirs))

    def test_from_the_terminal_too(self):
        self.rules(merge_approval="always")
        brief = self.root / "brief.txt"
        brief.write_text(BRIEF)
        with User(self.space, self.stop):
            _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake", "--allow-no-e2e",
                 "--out", str(self.space), "--merge-approval", "off")
        self.assertFalse((self.repo / "alpha.txt").exists())
        self.assertTrue(any(r.get("event") == "merge_waiting" for r in ContextSpace(self.space).all_records()))


class Checks(TeamCase):
    OK, BAD = "git status", "git no-such-command"

    def test_a_command_nobody_accepted_stops_the_run_before_it_costs_anything(self):
        self.rules(checks=[{"command": self.OK, "repo": ""}])
        rep = self.go()
        self.assertEqual((rep.status, self.engine.plans), ("failed", 0))
        self.assertIn(self.OK, rep.reason)
        self.accept(self.OK, org="another")   # a yes counts for this team and this command only
        self.assertEqual(self.go().status, "failed")
        self.accept(self.OK + " -s")
        self.assertEqual(self.go().status, "failed")
        self.accept(self.OK)
        rep = self.go()
        self.assertEqual(rep.status, "done", rep.reason)
        ran = [r for r in ContextSpace(self.space).all_records() if self.OK in json.dumps(r)]
        self.assertTrue(ran)

    def test_a_check_that_fails_blocks_the_merge(self):
        self.rules(checks=[{"command": self.BAD, "repo": ""}])
        self.accept(self.BAD)
        self.assertNotEqual(self.go().status, "done")
        self.assertFalse((self.repo / "alpha.txt").exists())

    def test_a_rule_that_comes_while_a_merge_waits_is_met_first(self):
        self.go(self.stop, mode="always")
        self.rules(checks=[{"command": self.BAD, "repo": ""}])
        self.accept(self.BAD)
        self.assertNotEqual(self.again(self.nobody, Counting(), mode="off", max_attempts=1).status, "done")
        self.assertFalse((self.repo / "alpha.txt").exists())

    def test_a_shell_command_is_told_to_the_team(self):
        self.rules(checks=[{"command": "a | b", "repo": ""}])
        self.accept("a | b")
        self.assertIn("needs a shell", self.go().reason)

    def test_a_plan_cannot_call_its_own_check_the_teams(self):
        f = Feature(id="f1", description="x", checks=[Check(id="c", kind="tests_pass", params={"command": "x", "team": True})])
        end = Check(id="e", kind="tests_pass", params={"command": "x", "team": True})
        Practorum._planned([f], [end])
        self.assertEqual([c.params for c in (*f.checks, end)], [{"command": "x"}] * 2)

    def test_the_plans_own_check_of_the_same_command_is_not_run_twice(self):
        own = [Check(id="c", kind="tests_pass", params={"command": self.OK})]
        rules = team.Team(commands=[self.OK])
        self.assertEqual(len(rules.checks("f1", own)), 1)
        self.assertEqual(len(rules.checks("f1", rules.checks("f1", own, folder=True), folder=True)), 2)   # another folder, another result

    def test_runs_at_the_top_of_the_repo(self):
        (self.repo / "sub").mkdir()
        here = f"{sys.executable} -c \"import os,sys; sys.exit(not os.path.exists('README.md'))\""
        for params, passes in (({"command": here, "team": True}, True), ({"command": here}, False)):
            ok, _ = run_check(self.repo / "sub", Check(id="c", kind="tests_pass", params=params), root=self.repo)
            self.assertEqual(ok, passes, params)

    def test_one_repo_is_named_by_a_hash_that_https_and_ssh_share(self):
        import hashlib
        rid = hashlib.sha256(b"pepper\ngithub.com/acme/app").hexdigest()
        self.rules(checks=[{"command": self.OK, "repo": rid}])
        self.assertIn("no remote address", team.load(self.repo).note)
        for url in ("https://github.com/Acme/App.git", "git@github.com:acme/app", "ssh://git@github.com:22/acme/app.git/",
                    "https://token:x@github.com/acme/app"):
            subprocess.run(["git", "-C", str(self.repo), "remote", "remove", "origin"], capture_output=True)
            self.remote(url)
            self.assertEqual(team.load(self.repo).waiting, [self.OK], url)
        subprocess.run(["git", "-C", str(self.repo), "remote", "set-url", "origin", "https://github.com/acme/other"], check=True)
        got = team.load(self.repo)
        self.assertEqual((got.commands, got.problem, got.note), ([], "", ""))


class SharedSkill(TeamCase):
    def test_a_run_says_that_it_builds_without_a_skill_that_is_no_longer_the_accepted_one(self):
        class Planned(Counting):
            def plan(self, brief, cwd=None, sink=None):
                c = super().plan(brief, cwd, sink)
                c.features[0].spec["skill"] = {"name": "lint", "path": str(team.state_dir() / "team-library/accepted/skills/lint/SKILL.md")}
                return c
        rep = self.go(engine=Planned())
        self.assertEqual(rep.status, "done", rep.reason)
        said = [r["text"] for r in ContextSpace(self.space).all_records() if r.get("event") == "warning"]
        self.assertTrue([t for t in said if "without your team's skill lint" in t], said)


class OtherVendor(TeamCase):
    def test_who_reviews(self):
        self.rules(other_vendor=True)
        for reviewer in (None, Counting("codex")):
            rep = self.go(engine=Counting("codex"), validator_engine=reviewer)
            self.assertEqual(rep.status, "failed")
            self.assertIn("another vendor", rep.reason)
            self.assertEqual(self.engine.builds, 0)
        rep = self.go(engine=Counting("codex"), validator_engine=Counting("grok"))
        self.assertEqual(rep.status, "done", rep.reason)

    def test_a_merge_that_waits_and_a_resume_without_a_reviewer(self):
        """No team at all: who reviewed does not matter then, and nobody is there to ask."""
        self.go(self.stop, mode="always", engine=Counting("codex"), validator_engine=Counting("grok"))
        rep = self.again(self.yes, Counting("codex"), max_attempts=1)
        self.assertEqual((rep.status, self.engine.builds), ("done", 0), rep.reason)

    def test_a_merge_that_waits_was_reviewed_by_another_vendor_than_its_own_builder(self):
        """The rule comes while the merge waits, and the resume has other agents than those that built and reviewed it."""
        for builder, reviewer, now, builds in (("codex", "codex", ("grok", "codex"), 1), ("codex", "grok", ("grok", "codex"), 0)):
            with self.subTest(builder=builder, reviewer=reviewer):
                (self.state / "team-rules.json").unlink(missing_ok=True)
                self.go(self.stop, mode="always", engine=Counting(builder), validator_engine=Counting(reviewer))
                self.rules(other_vendor=True)
                rep = self.again(self.yes, Counting(now[0]), validator_engine=Counting(now[1]), max_attempts=1)
                self.assertEqual((rep.status, self.engine.builds), ("done", builds), rep.reason)

    def test_the_model_says_who_makes_it(self):
        def engine(name, model):
            e = Counting(name)
            e.model = model
            return e
        for name, model, by in (("claude-code", "", "Anthropic"), ("codex", "gpt-5", "OpenAI"), ("grok", "", "xAI"),
                                ("cursor", "claude-opus", "Anthropic"), ("claude-code", "@mine/gpt-5", "OpenAI"),
                                ("claude-code", "@mine/house-model", "")):
            self.assertEqual(team.maker(engine(name, model)), by, (name, model))
        self.assertIn("does not say who makes it", team.vendor_problem(engine("codex", ""), engine("claude-code", "@mine/x1")))


if __name__ == "__main__":
    unittest.main()
