"""The team's shared skills and templates: read only, nothing of the repo runs or leaves its folder, and nothing without a yes."""
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import skills, team_library as lib

ADDRESS = "https://git.test/acme/skills.git"
SKILL = "---\nname: {0}\ndescription: How we do {0}\n---\nDo it.\n"


class Library(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.repo, self.home = self.root / "repo", self.root / "claude"
        config = self.root / "gitconfig"
        config.write_text(f'[url "{self.repo}"]\n\tinsteadOf = {ADDRESS}\n[user]\n\tname = t\n\temail = t@localhost\n')
        for p in (mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.root / "state"), "PRACTORUM_CLAUDE_HOME": str(self.home),
                                               "PRACTORUM_CODEX_HOME": str(self.root / "codex"), "GIT_CONFIG_GLOBAL": str(config)}),
                  mock.patch.object(lib, "PROTOCOLS", "file")):
            p.start()
            self.addCleanup(p.stop)
        self.repo.mkdir()
        self.git("init", "-q", "-b", "main")
        self.put("skills/lint/SKILL.md", SKILL.format("lint"))
        self.put("skills/lint/more/rules.txt", "one\ntwo\n")
        self.commit()

    def git(self, *a):
        subprocess.run(["git", "-C", str(self.repo), *a], check=True, capture_output=True)

    def put(self, path, text):
        f = self.repo / path
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_bytes(text if isinstance(text, bytes) else text.encode())

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-qm", "x", "--allow-empty")

    def items(self, fetch=True):
        if fetch:
            lib.fetch(ADDRESS)
        return {i["path"]: i for i in lib.listing(ADDRESS)["items"]}

    def yes(self, path):
        lib.accept(path, lib.diff(path)["hash"])

    def names(self):
        return [s["name"] for s in lib.accepted_skills()]

    def test_only_https_and_ssh_addresses(self):
        for ok in ("https://github.com/acme/skills.git", "ssh://git@github.com:22/acme/skills", "git@github.com:acme/skills.git", "https://h:8443/a/~b"):
            self.assertTrue(lib.ADDRESS.fullmatch(ok), ok)
        for bad in ("", "--upload-pack=x", "-oProxyCommand=x", "ext::sh -c x", "file:///x", "/x", "../x", "http://h/x", "git://h/x", "https://u:p@h/x",
                    "ssh://-oProxyCommand=x/y", "git@-oProxyCommand=x:y", "git@h:-x", "https://h/x y", "https://h/x\n", "https://h", "h:x", "fd::1"):
            with self.assertRaises(lib.LibraryError, msg=bad), mock.patch.object(lib, "_git", side_effect=AssertionError("git ran")):
                lib.fetch(bad)

    def test_the_users_own_git_settings_open_no_other_protocol(self):
        with mock.patch.object(lib, "PROTOCOLS", "https:ssh"), self.assertRaisesRegex(lib.LibraryError, "not allowed"):
            lib.fetch(ADDRESS)

    def test_nothing_reaches_an_agent_without_a_yes_and_the_yes_is_for_one_content(self):
        self.assertEqual(self.items()["skills/lint"]["status"], "new")
        self.assertEqual(self.names(), [])
        said = lib.diff("skills/lint")
        for line in ("=== SKILL.md (new file)", "+Do it.", "=== more/rules.txt (new file)", "+two"):
            self.assertIn(line, said["diff"].split("\n"))
        with self.assertRaisesRegex(lib.LibraryError, "changed meanwhile"):
            lib.accept("skills/lint", "0" * 64)
        lib.accept("skills/lint", said["hash"])
        self.assertEqual(self.items()["skills/lint"]["status"], "accepted")
        self.assertIn("lint", [s["name"] for s in skills.available("claude-code")])

        self.put("skills/lint/more/rules.txt", "one\nthree\n")
        self.commit()
        with self.assertRaisesRegex(lib.LibraryError, "changed meanwhile"):   # the yes to the old content, after a fetch
            lib.fetch(ADDRESS)
            lib.accept("skills/lint", said["hash"])
        self.assertEqual(self.items()["skills/lint"]["status"], "changed")
        copy = Path(lib.accepted_skills()[0]["path"]).parent / "more" / "rules.txt"
        self.assertEqual(copy.read_text(), "one\ntwo\n", "agents keep what was accepted")
        said = lib.diff("skills/lint")["diff"].split("\n")
        self.assertEqual([x for x in said if x[:1] in "+-=" ], ["=== more/rules.txt", "-two", "+three"])
        self.yes("skills/lint")
        self.assertEqual(copy.read_text(), "one\nthree\n")
        copy.write_text("something else")   # not what got the yes
        self.assertEqual(self.names(), [])

    def test_what_the_team_took_away_goes(self):
        self.items()
        self.yes("skills/lint")
        self.git("rm", "-rq", "skills")
        self.put("README.md", "x")
        self.commit()
        self.assertEqual(self.items(), {})
        self.assertEqual(self.names(), [])
        self.assertFalse((lib._dir() / "accepted" / "skills" / "lint").exists())

    def test_another_address_starts_again(self):
        self.items()
        self.yes("skills/lint")
        self.assertEqual(lib.listing("https://git.test/other")["items"], [])
        with self.assertRaises(lib.LibraryError):
            lib.fetch("https://git.test/other")
        self.assertEqual(self.names(), [])

    def test_the_users_own_skill_wins(self):
        own = self.home / "skills" / "lint" / "SKILL.md"
        own.parent.mkdir(parents=True)
        own.write_text(SKILL.format("lint"))
        self.assertTrue(self.items()["skills/lint"]["own"])
        self.yes("skills/lint")
        self.assertEqual([s["path"] for s in skills.available("claude-code") if s["name"] == "lint"], [str(own)])

    def test_links_submodules_and_bad_names_are_left_out(self):
        (self.repo / "skills/link").mkdir()
        self.put("skills/link/SKILL.md", SKILL.format("link"))
        (self.repo / "skills/link/key").symlink_to("/etc/passwd")
        self.put("skills/sub/SKILL.md", SKILL.format("sub"))
        self.put("skills/binary/SKILL.md", SKILL.format("binary"))
        self.put("skills/binary/x.bin", b"\xff\0")
        self.put("skills/other/SKILL.md", SKILL.format("lint"))   # says it is another skill
        self.put("skills/none/README.md", "x")
        self.put("skills/large/SKILL.md", SKILL.format("large") + "x" * lib.MAX_FILE)
        self.put("skills/names/SKILL.md", SKILL.format("names"))
        self.put("skills/names/.git-x\\y", "x")
        self.git("add", "-A")
        self.git("update-index", "--add", "--cacheinfo", "160000," + "1" * 40 + ",skills/sub/module")
        self.git("commit", "-qm", "x")
        items = self.items()
        why = {"link": "a link", "sub": "a submodule", "binary": "not a text file", "other": "names it 'lint'", "none": "no SKILL.md",
               "large": "too large", "names": "not allowed"}
        for name, text in why.items():
            self.assertEqual(items[f"skills/{name}"]["status"], "left_out", name)
            self.assertIn(text, items[f"skills/{name}"]["problem"])
            with self.assertRaises(lib.LibraryError):
                lib.accept(f"skills/{name}", "x")
        self.assertEqual(items["skills/lint"]["status"], "new")

    def test_too_many(self):
        for n in range(lib.MAX_ITEMS + 1):
            self.put(f"skills/s{n}/SKILL.md", SKILL.format(f"s{n}"))
        self.commit()
        with self.assertRaisesRegex(lib.LibraryError, "more than"):
            self.items()

    def test_no_hook_of_the_repo_or_of_the_user_runs(self):
        ran, hooks = self.root / "ran", self.root / "hooks"
        hooks.mkdir()
        for name in ("reference-transaction", "post-checkout"):
            (hooks / name).write_text(f"#!/bin/sh\ntouch {ran}\n")
            (hooks / name).chmod(0o755)
        with open(os.environ["GIT_CONFIG_GLOBAL"], "a") as f:
            f.write(f"[core]\n\thooksPath = {hooks}\n")
        self.items()
        self.assertFalse(ran.exists())

    def test_what_a_reader_would_not_see_is_shown(self):
        self.put("skills/lint/SKILL.md", SKILL.format("lint") + "ok\u200b\u202e\U000e0041 \x1b[8m\u2028hidden\r\n")
        self.commit()
        self.items()
        self.assertIn("+ok<U+200B><U+202E><U+E0041> <U+001B>[8m<U+2028>hidden<U+000D>", lib.diff("skills/lint")["diff"].split("\n"))

    def test_templates(self):
        good = {"name": "Weekly", "kind": "cron", "schedule": {"at": "09:00", "days": ["mon"]}, "brief": "Look at it"}
        self.put("templates/weekly.json", json.dumps(good))
        for n, bad in enumerate(({}, {**good, "kind": "shell"}, {**good, "schedule": {"at": "99:99"}}, {**good, "schedule": None}, {**good, "brief": 5},
                                 {**good, "run": "x"}, {**good, "id": "other"}, {**good, "trigger": {"event": {}}}, [good])):
            self.put(f"templates/bad{n}.json", json.dumps(bad))
        self.commit()
        items = self.items()
        self.assertEqual({p for p, i in items.items() if i["status"] == "new"}, {"skills/lint", "templates/weekly"})
        self.assertEqual(lib.templates(), [])
        self.yes("templates/weekly")
        self.assertEqual(lib.templates(), [{"summary": "", "id": "weekly", **good}])


if __name__ == "__main__":
    unittest.main()
