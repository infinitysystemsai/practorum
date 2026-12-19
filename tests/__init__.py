"""The test suite: run `python3 -m unittest` at the repo root (this package then keeps every test out of ~/.practorum)."""


def private_state() -> None:
    """For a test module's setUpModule: a state folder of its own (own-runs.txt, run secrets, inbox) for all it runs,
    the engines it starts too, and no real notification: the suite never writes the user's own ~/.practorum."""
    import os
    import shutil
    import tempfile
    import unittest
    from unittest import mock
    from practorum import automations
    tmp = tempfile.mkdtemp(prefix="fs-")   # short: a QA pass's socket under it must fit 104 bytes
    for p in (mock.patch.dict(os.environ, {"PRACTORUM_STATE": tmp}), mock.patch.object(automations, "_notify")):
        p.start()
        unittest.addModuleCleanup(p.stop)
    unittest.addModuleCleanup(shutil.rmtree, tmp, True)


# Every test module, with private_state or not, keeps out of the user's own ~/.practorum.
import os as _os
import tempfile as _tempfile
_os.environ.setdefault("PRACTORUM_STATE", _tempfile.mkdtemp(prefix="fs-"))
