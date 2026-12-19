"""The skills the planner may pick: the user's own, then the starter skills Practorum brings (practorum/starter_skills)."""
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import skills


class StarterSkillsTest(unittest.TestCase):
    def test_starter_skills_are_listed_after_user_skills_and_a_user_skill_of_the_same_name_wins(self):
        home = Path(tempfile.mkdtemp())
        for name, desc in (("pdf", "Read PDFs"), ("fault-line", "My own root-cause hunt")):
            (home / "skills" / name).mkdir(parents=True)
            (home / "skills" / name / "SKILL.md").write_text(f"---\nname: {name}\ndescription: {desc}\n---\n")
        with mock.patch.dict(os.environ, {"PRACTORUM_CLAUDE_HOME": str(home), "PRACTORUM_CODEX_HOME": str(home / "none")}):
            got = skills.available("claude-code")
            codex = [s["name"] for s in skills.available("codex")]
        names = [s["name"] for s in got]
        self.assertEqual(sorted(names[:2]), ["fault-line", "pdf"], "the user's own first")
        self.assertEqual(sorted(names[2:]), ["advisory-remediation", "autoresearch", "document-files"])
        self.assertEqual(next(s for s in got if s["name"] == "fault-line")["description"], "My own root-cause hunt")
        starter = Path(skills.__file__).parent / "starter_skills"
        for s in got[2:]:
            self.assertTrue(Path(s["path"]).is_relative_to(starter) and Path(s["path"]).is_file(), s)
            self.assertTrue(s["description"])
        self.assertEqual(sorted(codex), ["advisory-remediation", "autoresearch", "document-files", "fault-line"])
        self.assertEqual(skills.available("fake"), [])

    def test_many_user_skills_never_push_the_starter_skills_out(self):
        home = Path(tempfile.mkdtemp())
        for i in range(skills.MAX_SKILLS + 10):
            (home / "skills" / f"s{i:03}").mkdir(parents=True)
            (home / "skills" / f"s{i:03}" / "SKILL.md").write_text(f"---\nname: s{i:03}\ndescription: d\n---\n")
        with mock.patch.dict(os.environ, {"PRACTORUM_CLAUDE_HOME": str(home), "PRACTORUM_CODEX_HOME": str(home / "none")}):
            names = [s["name"] for s in skills.available("claude-code")]
        self.assertEqual(len(names), skills.MAX_SKILLS)
        self.assertTrue({"advisory-remediation", "autoresearch", "document-files", "fault-line"} <= set(names), names[-5:])


if __name__ == "__main__":
    unittest.main()
