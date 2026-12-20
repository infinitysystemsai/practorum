"""The benchmark harness and its analysis: scoring on a made-up results file, the pilot manifest, and a full dry run
that must never start the real `claude` or `codex` CLIs."""
import json
import os
import stat
import subprocess
import tempfile
import unittest
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from unittest import mock

from bench import analyze, harness
from practorum import sandbox

ROOT = Path(__file__).resolve().parents[1]


def _row(task, arm, repeat, attempts, merged=True, final=True, leaks=()):
    b, c = arm.split("/")
    return {"cell": f"{task}/{b}-{c}/r{repeat}", "task": task, "arm": arm, "builder": b, "checker": c,
            "repeat": repeat, "plan_sha256": f"plan-{task}", "seconds": 60.0, "cost_usd": 0.5, "input_tokens": 100,
            "output_tokens": 10, "merged": merged, "heldout_final_pass": final if merged else None,
            "heldout_leaks": list(leaks),
            "attempts": [{"commit": f"c{i}", "accepted": acc, "heldout_pass": ok, "error": False}
                         for i, (acc, ok) in enumerate(attempts)]}


# (accepted, held-out pass): (False, False) caught, (True, False) missed, (False, True) wrongly blocked
CAUGHT, MISSED, BLOCKED, GOOD = (False, False), (True, False), (False, True), (True, True)


def _fake_rows():
    rows = []
    for t in ("t1", "t2", "t3"):
        # same vendor checks: catches 1 of 2 defects; other vendor checks: catches 2 of 2 and wrongly blocks once
        rows.append(_row(t, "claude/claude", 1, [MISSED, GOOD], final=False))
        rows.append(_row(t, "codex/codex", 1, [CAUGHT, GOOD]))
        rows.append(_row(t, "claude/codex", 1, [CAUGHT, BLOCKED, GOOD]))
        rows.append(_row(t, "codex/claude", 1, [CAUGHT, BLOCKED, GOOD]))
    rows.append(_row("t1", "claude/codex", 2, [MISSED], leaks=["sess: heldout.test.js"]))   # must be left out
    return rows


class Analysis(unittest.TestCase):
    def test_counts_rates_and_contrasts_on_a_fake_result_file(self):
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "results.jsonl").write_text(
                "\n".join(json.dumps(r) for r in _fake_rows()) + "\n{\"cell\": \"cut off by a cra")
            md = analyze.write(Path(d), b=200)
            a = json.loads((Path(d) / "analysis.json").read_text())
        self.assertIn("# Benchmark analysis", md)
        self.assertEqual(a["leaks"], ["t1/claude-codex/r2"])
        self.assertEqual((a["tasks"], a["runs"]), (3, 12))
        self.assertTrue(a["plans_identical_across_arms"])
        cc, cx = a["arms"]["claude/claude"], a["arms"]["claude/codex"]
        self.assertEqual((cc["tp"], cc["fn"], cc["fp"], cc["tn"]), (0, 3, 0, 3))
        self.assertEqual((cx["tp"], cx["fn"], cx["fp"], cx["tn"]), (3, 0, 3, 3))
        self.assertEqual(cc["recall"], 0.0)
        self.assertEqual(cx["precision"], 0.5)
        self.assertEqual(cc["bad_merge_rate"], 1.0)
        self.assertEqual(cx["wrongly_blocked_rate"], 0.5)
        # claude builds: 1.0 - 0.0; codex builds: 1.0 - 1.0; mean 0.5
        prim = a["contrasts"]["recall.cross_minus_same"]
        self.assertAlmostEqual(prim["estimate"], 0.5)
        self.assertAlmostEqual(a["contrasts"]["recall.cross_minus_same_claude_builds"]["estimate"], 1.0)
        self.assertAlmostEqual(a["contrasts"]["recall.cross_minus_same_codex_builds"]["estimate"], 0.0)
        self.assertEqual((prim["lo"], prim["hi"]), (0.5, 0.5))   # every task is identical, so is every resample
        self.assertTrue(a["verdict"].startswith("cross-vendor checking catches more"))
        self.assertIn("stricter, not better", a["verdict"])   # its false blocks rose as much as its catches

    def test_interval_through_zero_is_inconclusive(self):
        rows = [_row("t1", arm, 1, [CAUGHT]) for arm in analyze.ARMS]
        rows += [_row("t2", "claude/claude", 1, [MISSED]), _row("t2", "codex/codex", 1, [CAUGHT]),
                 _row("t2", "claude/codex", 1, [CAUGHT]), _row("t2", "codex/claude", 1, [MISSED])]
        a = analyze.analyze(rows, b=300)
        self.assertEqual(a["contrasts"]["recall.cross_minus_same"]["estimate"], 0.0)
        self.assertTrue(a["verdict"].startswith("inconclusive"))

    def test_no_defects_in_an_arm_is_not_estimable(self):
        a = analyze.analyze([_row("t1", arm, 1, [GOOD]) for arm in analyze.ARMS], b=50)
        self.assertTrue(a["verdict"].startswith("not estimable"))

    def test_power(self):
        self.assertEqual(analyze.n_two_proportions(0.5, 0.6), 385)   # the textbook figure
        self.assertEqual(analyze.tasks_needed(0.10, repeats=3), 163)
        self.assertLess(analyze.tasks_needed(0.10, repeats=5), analyze.tasks_needed(0.10, repeats=3))
        self.assertLess(analyze.tasks_needed(0.10), analyze.tasks_needed(0.05))


class Manifest(unittest.TestCase):
    def test_the_pilot_manifest_loads(self):
        m = harness.load_manifest(ROOT / "bench" / "tasks" / "pilot-2026-12.json")
        self.assertEqual([t["id"] for t in m["tasks"]], ["evtx-exclude-rule", "mcp-batch"])
        for t in m["tasks"]:
            self.assertTrue(t["heldout"]["dir"].is_dir())
            self.assertTrue(t["reference_patch"].is_file())

    def test_a_bad_manifest_names_the_problem(self):
        with tempfile.TemporaryDirectory() as d:
            f = Path(d) / "m.json"
            f.write_text(json.dumps({"name": "x", "tasks": [{"id": "a", "repo": "r", "commit": "abc"}]}))
            with self.assertRaisesRegex(harness.ManifestError, "40-character SHA"):
                harness.load_manifest(f)

    def test_cells_cover_every_task_arm_and_repeat_in_a_fixed_order(self):
        args = harness.parser().parse_args(["--repeats", "3"])
        args.engines = {"claude": "claude-code", "codex": "codex"}
        m = {"tasks": [{"id": "a"}, {"id": "b"}]}
        one, two = harness.cells(m, args), harness.cells(m, args)
        self.assertEqual(len(one), 2 * 4 * 3)
        self.assertEqual(len({c["cell"] for c in one}), 24)
        self.assertEqual(one, two)


SECRETS = {"ANTHROPIC_API_KEY": "s1", "OPENAI_API_KEY": "s2", "GITHUB_TOKEN": "s3", "GH_TOKEN": "s4",
           "STRIPE_SECRET_KEY": "s5", "AWS_SESSION_TOKEN": "s6", "CLAUDE_CODE_OAUTH_TOKEN": "s7"}


class HeldOutEval(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        m = harness.load_manifest(harness.dry_manifest(self.d))
        self.task = m["tasks"][0]
        self.task["setup"] = ["true"]
        self.repo = Path(self.task["repo"])

    def tearDown(self):
        self.tmp.cleanup()

    def _capture(self, **kw):
        calls, real = [], subprocess.run

        def spy(argv, *a, **k):
            calls.append((argv, k.get("env")))
            return real(argv, *a, **k)

        with mock.patch.dict(os.environ, SECRETS), mock.patch("bench.harness.subprocess.run", spy):
            out = harness.heldout(self.task, self.repo, "HEAD", self.d / "eval", **kw)
        return out, [(a, e) for a, e in calls if a[0] != "git"]

    @unittest.skipUnless(sandbox.kind(), "this machine has no sandbox")
    def test_setup_and_tests_run_sandboxed_offline_without_secrets(self):
        out, calls = self._capture()
        self.assertFalse(out["pass"])   # the base commit has no VERSION file
        self.assertEqual(len(calls), 2)   # the setup command, then the held-out command
        for argv, env in calls:
            self.assertIn(sandbox.kind() == "bwrap" and sandbox.bwrap() or sandbox.SANDBOX_EXEC, argv)
            self.assertEqual(argv[-3:-1], ["/bin/sh", "-c"])
            if sandbox.kind() == "bwrap":
                self.assertIn("--unshare-net", argv)
            else:
                self.assertTrue(argv[2].endswith("(deny network-outbound)\n"))
            self.assertLessEqual(set(env), {"PATH", "HOME", "LANG", "TMPDIR"})
            self.assertFalse(set(SECRETS.values()) & set(env.values()))
            self.assertNotEqual(env["HOME"], str(Path.home()))

    @unittest.skipUnless(sandbox.kind(), "this machine has no sandbox")
    def test_the_tests_get_no_network(self):
        # write confinement is the engine's sandbox and has its own tests; the network rule is added here
        self.task["heldout"]["command"] = "python3 -c \"import socket; socket.create_connection(('1.1.1.1', 53), 3)\""
        out, _ = self._capture()
        self.assertFalse(out["pass"], out["tail"])
        self.task["heldout"]["command"] = "true"
        self.assertTrue(self._capture()[0]["pass"])

    def test_without_a_sandbox_it_refuses_unless_asked(self):
        with mock.patch.object(sandbox, "kind", return_value=""):
            with self.assertRaisesRegex(RuntimeError, "--unsafe-host-eval"):
                self._capture()
            out, calls = self._capture(unsafe=True)
            self.assertFalse(out["pass"])
            for argv, env in calls:
                self.assertEqual(argv[:2], ["/bin/sh", "-c"])
                self.assertFalse(set(SECRETS) & set(env))
            with redirect_stdout(StringIO()), mock.patch("sys.stderr", StringIO()) as err:
                code = harness.main(["--dry-run", "--work", str(self.d / "w")])
            self.assertEqual(code, 2)
            self.assertIn("--unsafe-host-eval", err.getvalue())


class DryRun(unittest.TestCase):
    def test_the_whole_loop_runs_offline_without_the_real_clis(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            # stand-ins for the real CLIs, first on PATH: if anything starts them, the marker file appears
            bin_ = d / "bin"
            bin_.mkdir()
            for name in ("claude", "codex"):
                (bin_ / name).write_text(f"#!/bin/sh\necho {name} >> {d / 'called'}\nexit 1\n")
                (bin_ / name).chmod(0o755 | stat.S_IEXEC)
            saved = dict(os.environ)
            os.environ.update(PATH=f"{bin_}{os.pathsep}{os.environ['PATH']}", HOME=str(d / "home"))
            os.environ.pop("PRACTORUM_STATE", None)
            try:
                with redirect_stdout(StringIO()) as out:
                    checked = harness.main(["--dry-run", "--work", str(d / "work"), "--check-tasks"])
                    code = harness.main(["--dry-run", "--work", str(d / "work")])
            finally:
                os.environ.clear()
                os.environ.update(saved)
            self.assertEqual(code, 0, out.getvalue())
            self.assertEqual(checked, 0, out.getvalue())   # both dry tasks' held-out tests fail on the base commit
            self.assertFalse((d / "called").exists(), "a real CLI was started")
            self.assertFalse((d / "home" / ".practorum").exists(), "the dry run wrote to the person's app state")
            rows = [json.loads(x) for x in (d / "work" / "results" / "results.jsonl").read_text().splitlines()]
            self.assertEqual(len(rows), 2 * 4 * 2)
            self.assertEqual({r["arm"] for r in rows}, set(analyze.ARMS))
            for r in rows:
                self.assertEqual((r["status"], r["merged"], r["heldout_leaks"]), ("done", True, []), r["cell"])
                self.assertEqual(len(r["attempts"]), 1)
                self.assertEqual(r["cli_versions"], {})
                # the fake builder gets the version file right and the greeting wrong; its own check passes both
                self.assertEqual(r["heldout_final_pass"], r["task"] == "version-file", r["cell"])
            self.assertEqual(len({r["plan_sha256"] for r in rows if r["task"] == "greeting"}), 1)
            self.assertTrue((d / "work" / "results" / "analysis.md").is_file())


if __name__ == "__main__":
    unittest.main()
