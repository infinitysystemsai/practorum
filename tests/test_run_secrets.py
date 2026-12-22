"""Secrets for runs: only the ones scoped to the run's kind and repo reach its environment, and none reach its records."""
from __future__ import annotations
import argparse
import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import runsecrets
from practorum.space import ContextSpace

VALUE = "test-" + "value-4f9a1c"


class RunSecrets(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        self.a, self.b = root / "a", root / "b"
        self.a.mkdir(), self.b.mkdir()
        self.state = root / "state"
        self.state.mkdir()
        (self.state / "run-secrets.json").write_text(json.dumps({"secrets": [
            {"name": "QA_TOKEN", "kinds": ["qa"], "repos": [str(self.a)]},
            {"name": "ANY_REPO", "kinds": ["build", "automation"], "repos": ["*"]},
            {"name": "PATH", "kinds": ["build"], "repos": ["*"]},
            {"name": "NO_REPO", "kinds": ["build"], "repos": []},
        ]}))
        self.env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)})
        self.env.start()
        self.get = lambda name: {"QA_TOKEN": VALUE, "ANY_REPO": "v2", "PATH": "/evil", "NO_REPO": "v3"}.get(name)

    def tearDown(self):
        self.env.stop()
        runsecrets.VALUES.clear()
        self.tmp.cleanup()

    def test_a_secret_reaches_only_runs_of_its_kind_in_its_repos(self):
        self.assertEqual(runsecrets.env_for("qa", self.a, self.get), {"QA_TOKEN": VALUE})
        self.assertEqual(runsecrets.env_for("build", self.a, self.get), {"ANY_REPO": "v2"}, "PATH is never set, no repo means none")
        self.assertEqual(runsecrets.env_for("qa", self.b, self.get), {})
        self.assertEqual(runsecrets.env_for("automation", self.b, self.get), {"ANY_REPO": "v2"})
        self.assertEqual(runsecrets.env_for("chat", self.a, self.get), {}, "an unknown kind gets nothing")

    def test_a_secret_written_into_a_run_record_is_masked(self):
        with mock.patch.dict(os.environ, {}):
            runsecrets.apply("qa", self.a, self.get)
            self.assertEqual(os.environ.get("QA_TOKEN"), VALUE)
        space = ContextSpace.create(Path(self.tmp.name) / "run", {})
        space.append_record("s1", {"event": "tool", "text": f"echo {VALUE} done"})
        text = (space.sessions / "s1" / "records.jsonl").read_text()
        self.assertTrue(VALUE not in text and "[redacted] done" in text, "the record must not hold the secret")

    def test_a_secret_a_failing_check_printed_stays_out_of_the_plan_and_the_validation_state(self):
        import subprocess
        import sys
        from practorum.budget import Budget
        from practorum.contract import Check
        from practorum.engine.fake import FakeEngine
        from practorum.runner import Practorum
        runsecrets.VALUES.add(VALUE)
        repo = Path(self.tmp.name) / "repo"
        repo.mkdir()
        git = lambda *a: subprocess.run(["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@t", *a], check=True, capture_output=True)
        git("init", "-q", "-b", "main")
        # cut at 120 characters from its end, the output starts inside the secret
        (repo / "t.py").write_text(f"import sys\nsys.stderr.write('postgres://app:{VALUE}@db/x' + 'z' * 100); sys.exit(1)\n")
        git("add", "-A")
        git("commit", "-q", "-m", "t")

        class Planner(FakeEngine):
            def plan(self, brief, cwd=None, sink=None):
                c = super().plan(brief, cwd, sink)
                c.features[0].checks.append(Check(id="t", kind="tests_pass", params={"command": f"{sys.executable} t.py"}))
                return c
        space = Path(self.tmp.name) / "run"
        rep = Practorum(repo, Planner(), space_root=space, budget=Budget(), readiness="off", sandbox=False,
                      max_attempts=1).run("f1 :: one :: writefile a.txt = A")
        self.assertEqual(rep.status, "failed")
        part = VALUE[-6:]
        for p in (space / "documents").rglob("*.json"):
            self.assertNotIn(part, p.read_text(), p.name)
        self.assertNotIn(part, rep.reason or "")

    def test_a_plan_keeps_its_commands_and_ids_when_they_hold_a_secrets_text(self):
        # a secret ADMIN_USER=admin: the plan read back on resume must still run `pytest tests/test_admin.py`
        from practorum.contract import Check, Contract, Feature
        runsecrets.VALUES.add("admin")
        sp = ContextSpace.create(Path(self.tmp.name) / "run", {})
        c = Contract(brief="b", features=[Feature(id="admin-page", description="admin page", last_failure="login as admin failed",
                                                  checks=[Check(id="admin-c1", kind="tests_pass", detail="admin: exit 1",
                                                                params={"command": "pytest tests/test_admin.py"})])])
        c.save(sp)
        back = Contract.from_json(sp.get_document("features.json"))
        f = back.features[0]
        self.assertEqual((f.id, f.checks[0].id, f.checks[0].params["command"]), ("admin-page", "admin-c1", "pytest tests/test_admin.py"))
        self.assertEqual((f.last_failure, f.checks[0].detail), ("login as [redacted] failed", "[redacted]: exit 1"))
        from practorum.validator import write_state
        write_state(sp, back.features)
        state = json.loads(sp.get_document("validation-state.json"))
        self.assertEqual(state["admin-page"]["checks"]["admin-c1"]["detail"], "[redacted]: exit 1")

    def test_qa_gives_secrets_only_to_a_pr_from_this_repo_and_masks_its_output(self):
        from practorum import qa
        seen = []
        def check(engine, title, body, diff, cwd, **_):
            seen.append(os.environ.get("QA_TOKEN"))
            return {"summary": f"printed {os.environ.get('QA_TOKEN')}"}
        orig = runsecrets.env_for
        for fork, want in ((True, None), (None, None), (False, VALUE)):
            stdin = io.StringIO(json.dumps({"title": "t", "diff": "", **({} if fork is None else {"fork": fork})}))
            out = io.StringIO()
            with mock.patch.dict(os.environ, {}), mock.patch.object(qa, "check", check), mock.patch.object(qa, "_main_repo", lambda c: str(self.a)), \
                    mock.patch.object(runsecrets, "env_for", lambda k, r, g=None: orig(k, r, self.get)), \
                    mock.patch("sys.stdin", stdin), mock.patch("sys.stdout", out):
                self.assertEqual(qa.main(["--engine", "fake", "--cwd", str(self.a)]), 0)
            self.assertEqual(seen[-1], want, f"fork={fork}")
            self.assertTrue(VALUE not in out.getvalue(), "QA output must not hold the secret")

    def test_each_command_gets_the_secrets_of_its_kind(self):
        from practorum import cli
        ns = lambda **k: argparse.Namespace(**k)   # noqa: E731
        self.assertEqual(cli._secret_scope(ns(cmd="run", repo="/r", automation="")), ("build", "/r"))
        self.assertEqual(cli._secret_scope(ns(cmd="run", repo="/r", automation="nightly")), ("automation", "/r"))
        self.assertEqual(cli._secret_scope(ns(cmd="resume", repo="/r", space="/r/.practorum/run-1")), ("", ""),
                         "no saved settings to say the run had no outside input")
        self.assertEqual(cli._secret_scope(ns(cmd="chat")), ("", ""))
        self.assertEqual(cli._secret_scope(ns(cmd="approve", space="/r/.practorum/run-1", reject=True)), ("", ""))

    def test_a_run_steered_by_outside_input_gets_no_secrets_even_after_approval(self):
        from practorum import cli
        ns = lambda **k: argparse.Namespace(**k)   # noqa: E731
        self.assertEqual(cli._secret_scope(ns(cmd="run", repo="/r", automation="hook", outside_input=True)), ("", ""))
        space = Path(self.state) / "repo" / ".practorum" / "run-1"
        space.mkdir(parents=True)
        (space / "space.json").write_text(json.dumps({"repo": "/r", "automation": {"name": "hook", "outside": True}}))
        self.assertEqual(cli._secret_scope(ns(cmd="approve", space=str(space), reject=False)), ("", ""))
        self.assertEqual(cli._secret_scope(ns(cmd="resume", repo="/r", space=str(space))), ("", ""))
        (space / "space.json").write_text(json.dumps({"repo": "/r", "automation": {"name": "hook", "outside": False}}))
        # an automation's own run keeps its kind when the app builds or resumes it
        self.assertEqual(cli._secret_scope(ns(cmd="approve", space=str(space), reject=False)),
                         ("automation", str(space.parent.parent.resolve())))
        self.assertEqual(cli._secret_scope(ns(cmd="resume", repo="/r", space=str(space))), ("automation", "/r"))
        (space / "space.json").write_text(json.dumps({"repo": "/r", "automation": None}))
        self.assertEqual(cli._secret_scope(ns(cmd="approve", space=str(space), reject=False)),
                         ("build", str(space.parent.parent.resolve())))

    def test_names_that_change_how_programs_start_are_refused_and_lookalikes_are_not(self):
        for bad in ("PATH", "LD_PRELOAD", "DYLD_INSERT_LIBRARIES", "DYLDX", "GIT_DIR", "GIT_SSH_COMMAND", "SSH_AUTH_SOCK",
                    "GPG_TTY", "PYTHONPATH", "PRACTORUM_PORT_WEB", "NODE_OPTIONS", "lower", "",
                    # what sends the agent CLIs, gh or npm elsewhere
                    "HTTPS_PROXY", "ANTHROPIC_BASE_URL", "CODEX_HOME", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME", "NPM_CONFIG_REGISTRY", "GH_HOST",
                    # a package index, gh's repo or config, the certificates trusted, the model's sign-in
                    "GH_REPO", "GH_CONFIG_DIR", "PIP_INDEX_URL", "UV_INDEX_URL", "GOPROXY", "GOFLAGS", "YARN_NPM_REGISTRY_SERVER", "NODE_EXTRA_CA_CERTS", "SSL_CERT_FILE", "NODE_TLS_REJECT_UNAUTHORIZED", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_CUSTOM_HEADERS"):
            self.assertFalse(runsecrets.valid_name(bad), bad)
        for ok in ("GITHUB_TOKEN", "GITLAB_TOKEN", "LDAP_PASSWORD", "SSHKEY_NAME", "GPGKEY", "AWS_SECRET_ACCESS_KEY", "ANTHROPIC_API_KEY", "GH_TOKEN", "GOOGLE_API_KEY", "UVICORN_PORT"):
            self.assertTrue(runsecrets.valid_name(ok), ok)

    def test_a_bad_file_gives_nothing(self):
        (self.state / "run-secrets.json").write_text("{not json")
        self.assertEqual(runsecrets.env_for("build", self.a, self.get), {})


if __name__ == "__main__":
    unittest.main()
