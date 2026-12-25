"""The team's shared skills and templates: read only, nothing of the repo runs or leaves its folder, and nothing without a yes."""
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import skills, team_library as lib
from practorum.chat import ChatStore, chat_turn, compact, side_question
from practorum.contract import Feature
from practorum.engine.cli_agent import build_prompt

ADDRESS = "https://git.test/acme/skills.git"
SKILL = "---\nname: {0}\ndescription: How we do {0}\n---\nDo it.\n"


class _Chat:
    """An engine that keeps what a chat sent it."""
    def __init__(self):
        self.prompts, self.read_dirs = [], []

    def chat(self, prompt, **kw):
        self.prompts.append(prompt)
        return "ok", "s1"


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

    def test_many_skills_of_the_users_own_push_none_of_the_teams_out(self):
        for n in range(skills.MAX_SKILLS + 5):
            own = self.home / "skills" / f"own{n:03}" / "SKILL.md"
            own.parent.mkdir(parents=True)
            own.write_text(SKILL.format(own.parent.name))
        last = f"own{skills.MAX_SKILLS + 4:03}"
        self.put(f"skills/{last}/SKILL.md", SKILL.format(last))
        self.commit()
        items = self.items()
        self.assertTrue(items[f"skills/{last}"]["own"], "the user's own skill counts though the list for the planner is cut before it")
        self.yes("skills/lint")
        self.yes(f"skills/{last}")
        self.assertEqual([s["name"] for s in skills.available("claude-code") if lib.shared(s)], ["lint"])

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

    def test_a_repo_that_is_too_large_leaves_nothing(self):
        self.items()
        before = lib.listing(ADDRESS)
        for n in range(6):   # many small files, none of them over the limit
            self.put(f"other/{n}", os.urandom(20_000))
        self.commit()
        with mock.patch.object(lib, "MAX_FETCH", 60_000), self.assertRaisesRegex(lib.LibraryError, "larger than|too large|pack|index"):
            lib.fetch(ADDRESS)
        self.assertEqual(sorted(p.name for p in lib._dir().iterdir()), ["library.json", "repo.git"])
        self.assertLess(sum(f.stat().st_size for f in lib._dir().rglob("*") if f.is_file()), 60_000)
        self.assertEqual(lib.listing(ADDRESS), before, "the last good state stays")

    def test_older_states_of_the_repo_do_not_add_up(self):
        for _ in range(3):
            self.put("other/x", os.urandom(20_000))
            self.commit()
            self.items()
        self.assertLess(sum(f.stat().st_size for f in lib._dir().rglob("*") if f.is_file()), 40_000)

    def test_programs_are_what_the_yes_noted_not_what_the_disk_says(self):
        """WSL shows every file on a Windows drive as a program."""
        self.put("skills/lint/run.sh", "echo\n")
        (self.repo / "skills/lint/run.sh").chmod(0o755)
        self.commit()
        self.items()
        self.yes("skills/lint")
        for mode in (0o777, 0o644):
            for f in (lib._dir() / "accepted/skills/lint").rglob("*.*"):
                f.chmod(mode)
            self.assertEqual(self.names(), ["lint"], oct(mode))
        (self.repo / "skills/lint/run.sh").chmod(0o644)
        self.commit()
        self.assertEqual(self.items()["skills/lint"]["status"], "changed")

    def test_a_skill_of_a_plan_is_asked_again_before_each_build(self):
        self.items()
        self.yes("skills/lint")
        skill = {k: lib.accepted_skills()[0][k] for k in ("name", "path")}
        f = Feature(id="f1", description="x", spec={"skill": skill}, checks=[])
        self.assertIn(skill["path"], build_prompt(f))
        (Path(skill["path"]).parent / "more/rules.txt").write_text("other")
        self.assertNotIn(skill["path"], build_prompt(f))
        f.spec["skill"] = {"name": "own", "path": "/home/me/own/SKILL.md"}
        self.assertIn("/home/me/own/SKILL.md", build_prompt(f))

    def test_a_chat_is_told_once_and_again_when_the_list_changes(self):
        store, eng = ChatStore(self.root / "chats"), _Chat()
        cid = store.new("claude-code", "", str(self.repo))

        def say(text="hello"):
            chat_turn(store, cid, text, eng)
            return eng.prompts[-1]
        self.items()
        self.assertNotIn("shares", say(), "nothing was accepted yet")
        self.yes("skills/lint")
        path = lib.accepted_skills()[0]["path"]
        self.assertEqual(say("/compact"), "/compact", "a CLI command stays alone")
        first = say()
        self.assertIn(f"- lint: How we do lint ({path})", first)
        self.assertEqual(eng.read_dirs, [str(Path(path).parent)], "it reads the skill's folder without asking, and no other")
        self.assertEqual([m["text"] for m in store.messages(cid) if m["event"] == "user"][-1], "hello", "the thread shows only the message")
        self.assertEqual(say(), "hello", "the session knows them")
        self.assertEqual(eng.read_dirs, [str(Path(path).parent)], "every turn may read them")
        side_question(store, cid, "and here?", side := _Chat())
        self.assertEqual(side.read_dirs, [str(Path(path).parent)])

        store.set_meta(cid, resume_at="m1")   # a rewind: the note may be in the part that was cut off
        self.assertIn(path, say())
        compact(store, cid, eng)
        self.assertIn(path, say(), "a compacted session may have lost it")

        (Path(path).parent / "more/rules.txt").write_text("other")   # no longer what got the yes
        gone = say()
        self.assertNotIn(path, gone)
        self.assertIn("no skills any more", gone)
        self.assertEqual(eng.read_dirs, [])
        self.assertEqual(say(), "hello")

    def test_a_failed_chat_turn_does_not_count_as_told(self):
        store, eng = ChatStore(self.root / "chats"), _Chat()
        cid = store.new("claude-code", "", str(self.repo))
        self.items()
        self.yes("skills/lint")
        chat_turn(store, cid, "/status", eng)
        with mock.patch.object(eng, "chat", side_effect=RuntimeError("no network")), self.assertRaises(RuntimeError):
            chat_turn(store, cid, "hello", eng)
        chat_turn(store, cid, "hello", eng)
        self.assertIn("- lint:", eng.prompts[-1])

    def test_the_users_own_skill_wins_in_a_chat_and_an_untrusted_folder_has_no_say(self):
        store, eng = ChatStore(self.root / "chats"), _Chat()
        self.items()
        self.yes("skills/lint")
        self.put(".claude/skills/lint/SKILL.md", SKILL.format("lint"))
        for untrusted in (False, True):
            cid = store.new("claude-code", "", str(self.repo))
            store.set_meta(cid, untrusted=untrusted)
            chat_turn(store, cid, "hello", eng)
            self.assertEqual("- lint:" in eng.prompts[-1], untrusted)

    def test_what_a_reader_would_not_see_is_shown(self):
        self.put("skills/lint/SKILL.md", SKILL.format("lint") + "ok\u200b\u202e\U000e0041 \x1b[8m\u2028hidden\r\n")
        self.commit()
        self.items()
        self.assertEqual(lib._visible("a\ufe0f\U000e0100\u034f\u115f\u3164\uffa0\u2800\u180b\u00a0\u3000\u0378"),
                         "a<U+FE0F><U+E0100><U+034F><U+115F><U+3164><U+FFA0><U+2800><U+180B><U+00A0><U+3000><U+0378>")
        self.assertEqual(lib._visible("Žđ é 日本 \t𝛼 🙂"), "Žđ é 日本 \t𝛼 🙂")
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
        with mock.patch.object(lib.json, "loads", side_effect=RecursionError), self.assertRaises(lib.LibraryError):
            lib._template("deep", "[[[[")   # how deep is too deep depends on the Python: it leaves out this one, not all


if __name__ == "__main__":
    unittest.main()
