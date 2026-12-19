"""The engine version a run or a chat turn started with is kept, so the app can tell an older engine is still working."""
import json
import tempfile
import unittest
from pathlib import Path

import practorum
from practorum.chat import ChatStore, chat_turn
from practorum.engine.fake import FakeEngine
from practorum.space import ContextSpace


class EngineStampTest(unittest.TestCase):
    def test_a_run_folder_records_the_engine_version(self):
        with tempfile.TemporaryDirectory() as d:
            s = ContextSpace.create(Path(d) / "run-1", {"engine": "fake"})
            self.assertEqual(json.loads((s.root / "space.json").read_text())["engine_version"], practorum.__version__)

    def test_a_chat_turn_records_the_engine_version(self):
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(Path(d))
            cid = store.new("fake", cwd=d)
            chat_turn(store, cid, "hi", FakeEngine())
            self.assertEqual(store.meta(cid)["engine_version"], practorum.__version__)

    def test_a_resumed_run_records_the_engine_that_works_on_it_now(self):
        # a run made before stamping (or by an older engine) gets the stamp of the engine that resumes it
        import subprocess
        from practorum.runner import Practorum
        with tempfile.TemporaryDirectory() as d:
            repo = Path(d) / "repo"
            repo.mkdir()
            for a in (["init", "-q", "-b", "main"], ["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "x"]):
                subprocess.run(["git", *a], cwd=repo, check=True)
            space = Path(d) / "run-1"
            ContextSpace.create(space, {"engine": "fake"})
            (space / "space.json").write_text(json.dumps({"createdAt": "2026-01-01T00:00:00.000Z", "engine": "fake"}))
            Practorum(repo, FakeEngine(), space_root=space).resume(space)
            saved = json.loads((space / "space.json").read_text())
            self.assertEqual(saved["engine_version"], practorum.__version__)
            self.assertEqual(saved["engine"], "fake", "the rest of space.json stays")

    def test_a_chat_turn_is_stamped_before_its_first_record(self):
        # the app reads a turn as open from its first record: by then the stamp must be there
        with tempfile.TemporaryDirectory() as d:
            store = ChatStore(Path(d))
            cid = store.new("fake", cwd=d)
            seen = []
            orig = store.append
            store.append = lambda c, rec: (seen.append(store.meta(c).get("engine_version")), orig(c, rec))
            chat_turn(store, cid, "hi", FakeEngine())
            self.assertEqual(seen[0], practorum.__version__)
