"""The risk of a change is a fixed rule over its files: each rule alone, none, a renamed file, and names that only look
similar."""
import json
import os
import tempfile
import unittest
from pathlib import Path

from practorum import risk
from practorum.contract import Check, Feature
from practorum.engine.fake import FakeEngine
from practorum.space import ContextSpace
from practorum.tree import SessionTree
from practorum.worker import run_worker
from tests.test_hardening import _commit, _git, _init_repo

F = Feature(id="f1", description="a feature")


class RiskCase(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = Path(tmp.name)
        _init_repo(self.repo)

    def write(self, path: str, text: str = "x\n") -> None:
        p = self.repo / path
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)

    def assess(self, change, replanned: bool = False) -> tuple:
        """The risk of what `change()` does to the files, on a branch of its own."""
        base = _git(self.repo, "rev-parse", "HEAD").strip()
        _git(self.repo, "checkout", "-q", "-B", "work", base)
        change()
        _commit(self.repo, "work")
        _git(self.repo, "checkout", "-q", "main")
        return risk.assess(self.repo, base, "work", F, replanned)

    def one(self, path: str) -> tuple:
        return self.assess(lambda: self.write(path))


class RuleTest(RiskCase):
    def test_a_small_plain_change_is_low(self):
        self.assertEqual(self.one("src/hello.py"), ("low", []))

    def assert_topic(self, words: str, *paths: str) -> None:
        for path in paths:
            with self.subTest(path=path):
                level, reasons = self.one(path)
                self.assertEqual((level, len(reasons)), ("high", 1), reasons)
                self.assertIn(words, reasons[0])
                self.assertIn(path, reasons[0])
                self.assertNotIn("\n", reasons[0])

    def test_sign_in(self):
        self.assert_topic("sign-in", "src/auth/user.py", "app/login.tsx", "ui/SignInForm.tsx", "ui/sign-in.css", "lib/OAuth2Client.java",
                          "auth0.js", "server/log_in.rb", "api/SSOHandler.go")

    def test_secrets(self):
        self.assert_topic("secrets", ".env", "app/.env.production", "config/credentials.yml", "src/secrets.py", "certs/site.pem",
                          "lib/apiKey.ts")

    def test_payments(self):
        self.assert_topic("payments", "src/payments/card.py", "app/billing.ts", "lib/stripe_client.rb")

    def test_migrations(self):
        self.assert_topic("database migrations", "db/migrate/001_users.rb", "app/migrations/0002_age.py", "prisma/schema.prisma")

    def test_ci_and_deploy(self):
        self.assert_topic("CI or deploy", ".github/workflows/test.yml", ".gitlab-ci.yml", "Dockerfile", "docker/web.Dockerfile",
                          "infra/main.tf", "scripts/deploy.sh", "k8s/web.yaml", "docker-compose.prod.yml", "fly.toml")

    def test_dependencies(self):
        self.assert_topic("dependencies", "package.json", "web/package-lock.json", "requirements.txt", "requirements-dev.txt",
                          "Cargo.lock", "go.mod", "pyproject.toml", "app/App.csproj")

    def test_names_that_only_look_similar(self):
        for path in ("src/author.py", "src/authors/list.py", "docs/environment.md", "src/env.py", "src/latest.py", "src/design_in.py",
                     "src/paypage.py", "src/immigration.py", "src/secretary.py", "src/blogin.py", "log/in_memory.py",
                     "src/requirements.py", "src/package.json.md", "src/monkey.py"):
            with self.subTest(path=path):
                self.assertEqual(self.one(path), ("low", []))

    def test_many_lines(self):
        self.assertEqual(self.assess(lambda: self.write("a.txt", "x\n" * 400)), ("low", []))
        level, reasons = self.assess(lambda: self.write("a.txt", "x\n" * 401))
        self.assertEqual((level, len(reasons)), ("high", 1))
        self.assertIn("401 changed lines", reasons[0])

    def test_removed_lines_count_too(self):
        self.write("a.txt", "x\n" * 300)
        _commit(self.repo, "a")
        level, reasons = self.assess(lambda: self.write("a.txt", "y\n" * 300))
        self.assertIn("600 changed lines", reasons[0])

    def test_a_change_cannot_hide_its_lines_from_git(self):
        self.write(".gitattributes", "* -diff\n")   # git then shows every file as binary, with no lines
        _commit(self.repo, "attributes")
        self.assertEqual(self.assess(lambda: self.write("a.txt", "x\n" * 500))[0], "high")

    def test_many_files(self):
        def files(n):
            return lambda: [self.write(f"f{i}.txt") for i in range(n)]
        self.assertEqual(self.assess(files(20)), ("low", []))
        level, reasons = self.assess(files(21))
        self.assertEqual((level, len(reasons)), ("high", 1))
        self.assertIn("21 changed files", reasons[0])

    def test_a_deleted_test(self):
        for path in ("tests/test_a.py", "src/a.spec.ts", "src/ATest.java", "pkg/a_test.go"):
            with self.subTest(path=path):
                self.write(path, "a\nb\nc\n")
                _commit(self.repo, path)
                level, reasons = self.assess(lambda: (self.repo / path).unlink())
                self.assertEqual((level, len(reasons)), ("high", 1), reasons)
                self.assertIn("deletes a test", reasons[0])
                self.assertIn(path, reasons[0])

    def test_a_changed_test_or_another_deleted_file_is_low(self):
        self.write("tests/test_a.py")
        self.write("src/contest.py")
        _commit(self.repo, "files")
        self.assertEqual(self.assess(lambda: self.write("tests/test_a.py", "y\n"))[0], "low")
        self.assertEqual(self.assess(lambda: (self.repo / "src/contest.py").unlink())[0], "low")

    def test_replanned(self):
        level, reasons = self.assess(lambda: self.write("a.txt"), replanned=True)
        self.assertEqual((level, len(reasons)), ("high", 1))
        self.assertIn("planned", reasons[0])

    def test_every_rule_that_holds_gives_its_reason(self):
        level, reasons = self.assess(lambda: [self.write("src/login.py"), self.write("package.json", "x\n" * 500)], replanned=True)
        self.assertEqual((level, len(reasons)), ("high", 4), reasons)


class RenameTest(RiskCase):
    TEXT = "".join(f"line {n}\n" for n in range(300))

    def move(self, old: str, new: str) -> tuple:
        self.write(old, self.TEXT)
        _commit(self.repo, old)
        (self.repo / new).parent.mkdir(parents=True, exist_ok=True)
        return self.assess(lambda: (self.repo / old).rename(self.repo / new))

    def test_a_moved_file_is_no_deleted_test_and_counts_no_lines(self):
        self.assertEqual(self.move("tests/test_a.py", "tests/unit/test_a.py"), ("low", []))

    def test_both_names_of_a_moved_file_count(self):
        self.assertIn("sign-in", self.move("src/login.py", "src/hello.py")[1][0])
        self.assertIn("sign-in", self.move("src/plain.py", "src/auth.py")[1][0])

    def test_a_test_moved_to_where_no_test_runs_is_deleted(self):
        self.assertIn("deletes a test", self.move("tests/test_b.py", "old/b.txt")[1][0])


class ChangedTestsTest(RiskCase):
    def test_a_build_that_touches_old_tests_leaves_one_warning_and_still_lands(self):
        for p in ("tests/test_a.py", "tests/test_b.py", "tests/test_same.py", "checks/login.txt", "app.py"):
            self.write(p)
        _commit(self.repo, "old")
        fails = Check(id="f1-c", kind="tests_pass", params={"command": "true", "fails_before": ["checks/login.txt"]})

        class Builder(FakeEngine):
            def execute(self, feature, cwd, sink=None):
                (cwd / "tests/test_a.py").unlink()
                for p in ("tests/test_b.py", "tests/test_new.py", "checks/login.txt", "app.py"):
                    (cwd / p).write_text("y\n")
                return "built"

        space = ContextSpace.create(self.repo / ".practorum" / "r", {})
        tree = SessionTree(space.root / "tree.json")
        orch = tree.add(role="orchestrator", title="o")
        feature = Feature(id="f1", description="a feature", checks=[fails])
        res = run_worker(feature, repo=self.repo, base="main", space=space, tree=tree, orchestrator_sid=orch,
                         engine=Builder(), attempt=1)
        self.assertTrue(res.commit_id)
        said = [r["text"] for r in space.read_records(res.session_id) if r["event"] == "warning"]
        self.assertEqual(len(said), 1)
        self.assertIn("checks/login.txt, tests/test_a.py, tests/test_b.py. ", said[0])


class OddNameTest(RiskCase):
    def test_a_reason_stays_one_line(self):
        _, reasons = self.one("auth/a\nb\x1b[31m é.py")
        self.assertEqual(len(reasons), 1)
        self.assertTrue(reasons[0].isprintable(), reasons)

    def test_many_paths_are_cut(self):
        _, reasons = self.assess(lambda: [self.write(f"auth/{n}.py") for n in range(9)])
        self.assertIn("6 more", reasons[0])


class SameChangeTest(RiskCase):
    def commit(self, path, text) -> str:
        self.write(path, text)
        _commit(self.repo, path)
        return _git(self.repo, "rev-parse", "HEAD").strip()

    def test_the_same_files_from_the_same_to_the_same_content(self):
        base = _git(self.repo, "rev-parse", "HEAD").strip()
        shown = self.commit("a.py", "if x:\n    y\n")
        _git(self.repo, "checkout", "-q", "-B", "other", base)
        moved = self.commit("b.py", "b\n")
        same = self.commit("a.py", "if x:\n    y\n")
        self.assertTrue(risk.same_change(self.repo, (base, shown), (moved, same)))
        indent = self.commit("a.py", "if x:\ny\n")
        self.assertFalse(risk.same_change(self.repo, (base, shown), (moved, indent)), "white space counts")


class DefaultTest(unittest.TestCase):
    """What a run asks when nobody said: the project, then Settings, then off; a file that cannot be trusted asks always."""
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.state, self.repo = Path(tmp.name) / "state", Path(tmp.name) / "repo"
        self.state.mkdir()
        self.repo.mkdir()

    def ask(self, projects=None, settings=None, repo=None) -> str:
        for name, text in (("projects.json", projects), ("merge-approval.json", settings)):
            (self.state / name).unlink(missing_ok=True)
            if text is not None:
                (self.state / name).write_text(text if isinstance(text, str) else json.dumps(text))
        return risk.default_approval(repo or self.repo, self.state)

    def of(self, choice=None, repo=None, **more) -> dict:
        return {"projects": [{"name": "p", "repo": str(repo or self.repo), "defaults": {"mergeApproval": choice} if choice else {}, **more}]}

    def test_the_project_then_settings_then_off(self):
        other = self.of("always", "/elsewhere")
        self.assertEqual(self.ask(), "off")
        self.assertEqual(self.ask(settings={"default": "high"}), "high", "no project at all")
        self.assertEqual(self.ask(other, {"default": "high"}), "high", "a repo that is no project")
        self.assertEqual(self.ask(self.of(), {"default": "always"}), "always")
        self.assertEqual(self.ask(self.of("off"), {"default": "always"}), "off")
        self.assertEqual(self.ask(self.of("high")), "high")

    def test_a_damaged_file_asks_always(self):
        for text in ("", "{", "[]", "null", "7", "{}", '{"projects": {}}', '{"projects": [7]}', '{"projects": [{}]}', '{"projects": [{"repo": 7}]}',
                     '{"projects": [{"repo": ""}]}', "[" * 100_000, json.dumps(self.of("sometimes")), json.dumps(self.of(["off"])),
                     json.dumps(self.of(defaults=[])), json.dumps(self.of(defaults="off"))):
            self.assertEqual(self.ask(text, {"default": "off"}), "always", text[:80])
        for text in ("", "{", "[]", "{}", '{"default": "sometimes"}', '{"default": ["off"]}', '{"default": null}'):
            self.assertEqual(self.ask(self.of(), text), "always", text)
            self.assertEqual(self.ask(self.of("off"), text), "off", "the project said it: Settings are not asked")
        self.assertEqual(self.ask(self.of(), {"default": "off"}), "off")
        (self.state / "merge-approval.json").write_bytes(b"\xff\xfe")
        self.assertEqual(risk.default_approval(self.repo, self.state), "always")
        (self.state / "merge-approval.json").unlink()
        (self.state / "merge-approval.json").mkdir()
        self.assertEqual(risk.default_approval(self.repo, self.state), "always", "cannot be read")

    def test_a_folder_of_a_project_is_that_project(self):
        inner, side = self.repo / "web" / "app", self.repo / ".practorum" / "compare-1" / "a"
        for d in (inner, side):
            d.mkdir(parents=True)
            self.assertEqual(self.ask(self.of("always"), {"default": "off"}, d), "always", str(d))
        beside = self.repo.parent / "repo-two"
        beside.mkdir()
        self.assertEqual(self.ask(self.of("always"), None, beside), "off", "only the name starts the same")
        both = {"projects": self.of("always")["projects"] + self.of("high", self.repo / "web")["projects"]}
        self.assertEqual(self.ask(both, None, inner), "high", "the nearest project")
        both["projects"][1]["defaults"] = {}
        self.assertEqual(self.ask(both, {"default": "off"}, inner), "always", "the nearest one that chose")
        link = self.repo.parent / "link"
        link.symlink_to(self.repo)
        self.assertEqual(self.ask(self.of("always"), None, link), "always")
        if os.path.exists(str(self.repo).upper()):   # a disk that ignores the case of names
            self.assertEqual(self.ask(self.of("always"), None, str(self.repo).upper()), "always")


if __name__ == "__main__":
    unittest.main()
