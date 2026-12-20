"""Sandbox: the profile, the wrapped argv, and (on macOS) a real write that is refused."""
import json
import os
import pwd
import re
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import cli, gitutil, providers, sandbox
from practorum.engine import cli_agent
from practorum.contract import Check, Feature
from practorum.engine.cli_agent import CliAgentEngine, CLAUDE_CODE, CODEX
from practorum.validator import run_check
from practorum.worker import setup_worktree, worktree_file
from tests.test_approval import BRIEF, _cli, _saved
from tests.test_hardening import RepoCase, _records

HERE = Path(__file__).resolve().parent
# every way to put something else in the place of argv[1]: a link to argv[2], made with what is in argv[3]; prints those that worked
SWAPS = """import ctypes, json, os, sys
p, to, by = sys.argv[1:4]
libc = ctypes.CDLL(None, use_errno=True)
def trade(a, b):
    a, b = os.fsencode(a), os.fsencode(b)
    if libc.renamex_np(a, b, 2) if sys.platform == "darwin" else libc.renameat2(-100, a, -100, b, 2):
        raise OSError(ctypes.get_errno(), "trade")
def made(name, make):
    f = os.path.join(by, name)
    make(f)
    return f
ways = {
    "a link in its place": lambda: os.symlink(to, p),
    "in other letters": lambda: os.symlink(to, os.path.join(os.path.dirname(p), os.path.basename(p).upper())) if sys.platform == "darwin" else os.symlink(to, p),
    "a link moved there": lambda: os.rename(made("l1", lambda f: os.symlink(to, f)), p),
    "a second name of a link": lambda: os.link(made("l2", lambda f: os.symlink(to, f)), p, follow_symlinks=False),
    "traded for a link": lambda: trade(made("l3", lambda f: os.symlink(to, f)), p),
    "a folder moved over it": lambda: os.rename(made("d", os.mkdir), p),
    "removed": lambda: os.rmdir(p),
    "moved": lambda: os.rename(p, os.path.join(by, "moved"))}
worked = []
for name, way in ways.items():
    try:
        way()
        worked.append(name)
    except OSError:
        pass
print(json.dumps(worked))"""


def _last(argv: list, word: str) -> int:
    return len(argv) - 1 - argv[::-1].index(word)


def _fixed(prof: str) -> str:
    """The rule of a profile that keeps folders from being moved or removed."""
    return next(ln for ln in prof.splitlines() if ln.startswith("(deny file-write-unlink (literal"))


class ProfileTest(unittest.TestCase):
    def test_quotes_and_backslashes_are_escaped(self):
        p = sandbox.profile(['/a "b"/c\\d'], ["/k/login.keychain-db"])
        self.assertIn('(subpath "/a \\"b\\"/c\\\\d")', p)
        self.assertIn('(prefix "/k/login.keychain-db")', p)
        self.assertLess(p.index("(deny file-write*)"), p.index("(allow file-write*"))   # the allow list wins

    def test_launchservices_stays_closed_unless_asked_for_and_then_only_its_one_name(self):
        lsd = '(allow mach-lookup (global-name "com.apple.coreservices.launchservicesd"))'
        closed = '(deny mach-lookup (global-name-prefix "com.apple.coreservices.") (global-name-prefix "com.apple.lsd."))'
        self.assertNotIn(lsd, sandbox.profile(["/w"]))
        p = sandbox.profile(["/w"], launch=True)
        self.assertLess(p.index(closed), p.index(lsd))   # the last matching rule wins
        self.assertIn("(deny appleevent-send)", p)
        self.assertIn("(deny job-creation)", p)
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            self.assertNotIn(lsd, sandbox.wrap(["x"], ["/w"])[2])
            self.assertIn(lsd, sandbox.wrap(["x"], ["/w"], launch=True)[2])

    def test_a_mark_is_one_refused_name_and_only_for_a_program_that_may_show_a_window(self):
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            p = sandbox.wrap(["x"], ["/w"], launch=True, mark="0a1b-2")[2]
            self.assertIn('(deny mach-lookup (global-name "com.practorum.job.0a1b-2"))\n', p)
            # the Service-Management daemon: no login or background item that outlives the job
            self.assertIn('(deny mach-lookup (global-name "com.apple.xpc.smd"))\n', p)
            # nor through the older calls (SMLoginItemSetEnabled) and Background Task Management, which keeps such items
            self.assertIn('(deny mach-lookup (global-name "com.apple.xpc.loginitemregisterd"))\n', p)
            self.assertIn('(deny mach-lookup (global-name-prefix "com.apple.backgroundtaskmanagement"))\n', p)
            self.assertIn('(deny mach-lookup (global-name "com.apple.sysextd"))\n', p)   # nor a system extension, which outlives it
            # nor a scheduled notification, whose later click starts the app outside the job
            self.assertIn('(deny mach-lookup (global-name-prefix "com.apple.usernotifications"))\n', p)
            self.assertIn("(deny user-preference-write)\n", p)   # nor another app's preferences through cfprefsd
            # a built app may neither read nor write the user's real ~/Library: other apps' data, nor a cache another program runs
            home = os.path.realpath(pwd.getpwuid(os.getuid()).pw_dir)
            self.assertIn(f'(deny file-read* file-write* (require-all (subpath "{home}/Library")))\n', p)
            # cron and at: no writable root of a marked program holds their spool or the user's launchd agents, nor is in them
            block = p[p.index("(allow file-write*\n"):]
            writable = re.findall(r'\((?:subpath|prefix) "([^"]*)"\)', block[:block.index("\n(")])
            writable += re.findall(r'^\(allow (?:file-read\* )?file-write\* \(subpath "([^"]*)"\)\)$', p, re.M)
            self.assertIn("/w", writable)
            for job in ("/usr/lib/cron", "/private/var/at", os.path.realpath("/usr/lib/cron"), f"{home}/Library/LaunchAgents"):
                self.assertFalse([w for w in writable if sandbox._within(job, w) or sandbox._within(w, job)], job)
            self.assertNotIn("Library/Caches", p.removeprefix(sandbox.wrap(["x"], ["/w"], launch=True)[2]))
            with mock.patch.dict(os.environ, {"HOME": "/elsewhere"}):   # the home of the account, whatever HOME says
                self.assertIn(f'(subpath "{home}/Library")', sandbox.wrap(["x"], ["/w"], launch=True, mark="0a1b-2")[2])
            self.assertNotIn("nojob", p)
            # all else is as without it
            extra = sandbox._marked("0a1b-2", home, [sandbox._real("/w")])
            self.assertTrue(p.endswith(extra))
            self.assertEqual(p.removesuffix(extra), sandbox.wrap(["x"], ["/w"], launch=True)[2])
            for bad in ('a"b', "a\nb", "a\n", "A", "a b", "a.b", "é", "x" * 65):
                with self.assertRaises(ValueError, msg=bad):
                    sandbox.wrap(["x"], ["/w"], launch=True, mark=bad)
            with self.assertRaises(ValueError):
                sandbox.wrap(["x"], ["/w"], mark="a")
            for how in ({}, {"signin": True}, {"source": True}, {"hosts": ["a.example:443"]}):   # a check and a service; the agents
                p = sandbox.wrap(["x"], ["/w"], **how)[2]
                self.assertNotIn("com.practorum.", p)
                self.assertNotIn("launchservicesd", p)
                self.assertNotIn("xpc.smd", p)
                self.assertNotIn("signal", p)
                self.assertNotIn(f'(subpath "{home}/Library") (require-not', p)   # the ~/Library deny is the marked profile's only
        for none in ("bwrap", ""):
            with mock.patch.object(sandbox, "kind", return_value=none), self.assertRaises(RuntimeError):
                sandbox.wrap(["x"], ["/w"], launch=True, mark="a")

    def test_odd_paths_are_refused(self):
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            for bad in ("relative/dir", "/a\nb", "/a\x00b"):
                with self.assertRaises(ValueError):
                    sandbox.wrap(["true"], [bad])

    def test_no_sandbox_leaves_the_command_as_it_is(self):
        with mock.patch.object(sandbox, "kind", return_value=""):
            self.assertEqual(sandbox.wrap(["sh", "-c", "x"], ["/w"]), ["sh", "-c", "x"])

    def test_macos_wraps_with_a_profile_naming_the_worktree_and_the_defaults(self):
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            argv = sandbox.wrap(["claude", "-p", "hi"], ["/w/tree"])
        self.assertEqual(argv[:2], [sandbox.SANDBOX_EXEC, "-p"])
        own = sandbox.run_temp()
        self.assertEqual(argv[3:], ["/usr/bin/env", "-u", "TMUX", "-u", "TMUX_PANE", "-u", "STY", f"TMUX_TMPDIR={own}", f"SCREENDIR={own}", "claude", "-p", "hi"])
        prof = argv[2]
        home = os.path.realpath(Path.home())
        for root in ("/w/tree", "/private/tmp", "/dev", f"{home}/.npm", f"{home}/Library/Caches"):
            self.assertIn(f'(subpath "{root}")', prof)
        self.assertNotIn(f'"{home}/.claude', prof)   # its settings and hooks run unsandboxed later

    def test_linux_binds_the_roots_writable_over_a_read_only_tree(self):
        with mock.patch.object(sandbox, "kind", return_value="bwrap"):
            argv = sandbox.wrap(["make", "test"], ["/w/tree"])
        i = argv.index(sandbox.bwrap())   # _scope goes before it, where the kernel has its rule
        self.assertEqual(argv[i + 1:i + 7], ["--ro-bind", "/", "/", "--dev-bind", "/dev", "/dev"])
        i = argv.index("/w/tree")
        self.assertEqual(argv[i - 1:i + 2], ["--bind-try", "/w/tree", "/w/tree"])
        self.assertEqual(argv[-3:], ["--", "make", "test"])
        with mock.patch.object(sandbox, "kind", return_value="bwrap"), mock.patch.object(sandbox, "_hidden", return_value=["/h/.ssh"]), \
                mock.patch("os.path.isdir", return_value=True):
            argv = sandbox.wrap(["make"], ["/w/tree"])
        self.assertEqual(argv[argv.index("/h/.ssh") - 1], "--tmpfs")
        self.assertIn("--unshare-pid", argv, "/proc/<pid>/root of a process outside would show the hidden folder")
        self.assertEqual(argv[argv.index("--proc") + 1], "/proc")
        # the QA recordings: hidden from every command, a pass's own folder in them bound back
        qa = os.path.realpath(sandbox.qa_root())
        with mock.patch.object(sandbox, "kind", return_value="bwrap"), mock.patch("os.path.isdir", return_value=True):
            argv = sandbox.wrap(["make"], ["/w/tree"]), sandbox.wrap(["qa"], [qa + "/p1"])
        for a in argv:
            self.assertEqual(a[_last(a, qa) - 1], "--tmpfs")
        self.assertNotIn(qa + "/p1", argv[0])
        shutil.rmtree(qa, ignore_errors=True)   # before any QA pass: still hidden, and made private now
        with mock.patch.object(sandbox, "kind", return_value="bwrap"):
            a = sandbox.wrap(["make"], ["/w/tree"])
        self.assertEqual(a[a.index(qa) - 1], "--tmpfs")
        self.assertEqual(stat.S_IMODE(os.stat(qa).st_mode), 0o700)
        i = argv[1].index(qa + "/p1", _last(argv[1], qa))
        self.assertEqual(argv[1][i - 1:i + 2], ["--bind", qa + "/p1", qa + "/p1"])

    def test_linux_closes_the_copies_of_built_apps_also_before_there_is_one(self):
        # bwrap binds only what exists: made now, else a command could make the folder and leave in it what a start later copies near
        built = os.path.realpath(sandbox.desk_built_root())
        shutil.rmtree(built, ignore_errors=True)
        with mock.patch.object(sandbox, "kind", return_value="bwrap"):
            argv = sandbox.wrap(["make"], ["/w/tree"])
        i = argv.index(built)
        self.assertEqual(argv[i - 1:i + 2], ["--ro-bind", built, built])
        self.assertEqual(stat.S_IMODE(os.stat(built).st_mode), 0o700)

    def test_claude_builds_are_wrapped_and_codex_keeps_its_own_sandbox(self):
        seen = []
        for backend in (CLAUDE_CODE, CODEX):
            eng = CliAgentEngine(backend, sandbox=True)
            eng.ask = {"dir": "/s", "log": "/s/sessions/x/records.jsonl"}
            eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", ""))
            with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
                eng.execute(Feature(id="f", description="d"), "/w/tree")
                self.assertEqual(eng.build_sandbox(), "sandbox-exec" if backend is CLAUDE_CODE else "codex")
        claude, codex = seen
        self.assertEqual(claude[0], sandbox.SANDBOX_EXEC)
        self.assertIn("claude", claude)
        self.assertIn('(subpath "/s/sessions/x/records.jsonl")', claude[2])   # the ask server logs its questions there
        self.assertIn("login.keychain-db", claude[2], "the CLI saves a refreshed sign-in")
        self.assertEqual(codex[0], "codex")

    def test_off_means_unwrapped(self):
        eng = CliAgentEngine(CLAUDE_CODE, sandbox=False)
        seen = []
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", ""))
        eng.execute(Feature(id="f", description="d"), "/w")
        self.assertEqual(seen[0][0], "claude")
        self.assertEqual(eng.build_sandbox(), "")


LOOK_UP = ("import ctypes, sys\nlib = ctypes.CDLL(None)\nport = ctypes.c_uint(0)\n"
           "print(lib.bootstrap_look_up(ctypes.c_uint.in_dll(lib, 'bootstrap_port'), sys.argv[1].encode(), ctypes.byref(port)))\n")


@unittest.skipUnless(sandbox.kind() == "sandbox-exec", "needs macOS sandbox-exec")
class RealSandboxTest(unittest.TestCase):
    """Outside folders are made beside this file: the temp folders are writable on purpose."""
    def setUp(self):
        self.tree = Path(tempfile.mkdtemp(dir=HERE, prefix=".sbx-tree-"))
        self.outside = Path(tempfile.mkdtemp(dir=HERE, prefix=".sbx-outside-"))
        self.addCleanup(shutil.rmtree, self.tree, True)
        self.addCleanup(shutil.rmtree, self.outside, True)

    def sh(self, script: str) -> subprocess.CompletedProcess:
        return subprocess.run(sandbox.wrap(["sh", "-c", script], [self.tree]), capture_output=True, text=True)

    def test_a_marked_program_cannot_reach_a_service_that_keeps_a_login_or_background_item(self):
        # and a scheduled notification, which a later click turns into a start of the app outside the job
        names = ["com.apple.xpc.smd", "com.apple.xpc.loginitemregisterd", "com.apple.backgroundtaskmanagement",
                 "com.apple.backgroundtaskmanagement.registrar", "com.apple.backgroundtaskmanagement.sfl",
                 "com.apple.backgroundtaskmanagement.responses", "com.apple.backgroundtaskmanagementagent", "com.apple.sysextd",
                 "com.apple.coreservices.sharedfilelistd.xpc", "com.apple.usernotifications.listener",
                 "com.apple.usernotifications.coreservice", "com.apple.usernotificationsvendor.listener"]
        prof = sandbox.profile([str(self.tree)], launch=True, mark="t-1")
        def found(name: str, *jail: str) -> str:   # bootstrap_look_up only finds the service: nothing is started or sent
            return subprocess.run([*jail, sys.executable, "-c", LOOK_UP, name], capture_output=True, text=True).stdout.strip()
        self.assertEqual([found(n) for n in names], ["0"] * len(names), "without the sandbox each is there: so the test asks something")
        self.assertNotIn("0", [found(n, sandbox.SANDBOX_EXEC, "-p", prof) for n in names])
        self.assertEqual(found("com.apple.windowserver.active", sandbox.SANDBOX_EXEC, "-p", prof), "0")   # what a window needs still is

    def test_the_marked_library_deny_keeps_out_a_hidden_or_private_folder_under_its_exceptions(self):
        home = Path(os.path.realpath(self.outside)) / "home"
        lib = home / "Library"
        own = lib / "Application Support" / "mine"   # the job's own data folder, under ~/Library
        hidden = lib / "Caches" / "hidden"           # a folder the user kept hidden, under Caches
        private = own / "secret"                     # a private folder, under the job's own
        files = {lib / "Caches" / "normal": "cache", hidden / "f": "hidden cache",
                 lib / "Application Support" / "other": "another app", own / "open" / "f": "own open", private / "f": "own secret"}
        for p, text in files.items():
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text)
        # ~/Library/Caches is writable for every sandboxed command (the tool caches): as in wrap
        prof = sandbox.profile([str(self.tree), str(lib / "Caches"), str(own)], own=[str(own)], hide=[str(hidden)], private=[str(private)],
                               launch=True, mark="t-1", home=str(home))
        def read(p) -> bool:
            r = subprocess.run([sandbox.SANDBOX_EXEC, "-p", prof, "/bin/cat", str(p)], capture_output=True, text=True)
            return r.returncode == 0
        def write(p: Path) -> bool:
            r = subprocess.run([sandbox.SANDBOX_EXEC, "-p", prof, "/bin/sh", "-c", 'echo planted > "$0"', str(p)], capture_output=True)
            return r.returncode == 0 and p.exists()
        self.assertFalse(read(lib / "Caches" / "normal"), "another app's cache is denied")
        # the disk ignores case, the sandbox matches the real name: another spelling of the path reads nothing either
        for other in (f"{home}/library/caches/normal", f"{home}/LIBRARY/Caches/normal"):
            self.assertEqual(Path(other).read_text(), "cache", "outside it reads: so the test asks something")
            self.assertFalse(read(other), other)
        self.assertFalse(write(lib / "Caches" / "planted"), "no file planted in a cache another program runs later")
        self.assertFalse(write(Path(f"{home}/library/caches/planted")), "nor through another spelling")
        self.assertTrue(write(own / "open" / "new"), "its own data folder takes writes")
        self.assertTrue(read(own / "open" / "f"), "its own data folder still reads")
        self.assertFalse(read(lib / "Application Support" / "other"), "another app's data under ~/Library is denied")
        self.assertFalse(read(hidden / "f"), "a hidden folder under Caches stays unreadable")   # fails on the allow-based code
        self.assertFalse(read(private / "f"), "a private folder under the job's own stays unreadable")   # fails on the allow-based code

    def test_a_marked_program_cannot_write_preferences_through_cfprefsd(self):
        # cfprefsd writes to the real ~/Library/Preferences, past the file rules and CFFIXED_USER_HOME: a Terminal profile with a
        # start command would run later, outside the job. A domain of the test's own stands in; it is taken away again.
        domain = f"com.practorum.test.{os.getpid()}"
        plist = Path(sandbox._account_home()) / "Library" / "Preferences" / f"{domain}.plist"
        def gone():
            subprocess.run(["/usr/bin/defaults", "delete", domain], capture_output=True)
            plist.unlink(missing_ok=True)
        gone()
        self.addCleanup(gone)
        env = {k: v for k, v in os.environ.items() if k != "CFFIXED_USER_HOME"}
        def writes(mark: str) -> bool:
            prof = sandbox.profile([str(self.tree)], launch=True, mark=mark, home=sandbox._account_home() if mark else "")
            subprocess.run([sandbox.SANDBOX_EXEC, "-p", prof, "/usr/bin/defaults", "write", domain, "k", "planted"], capture_output=True, env=env)
            return subprocess.run(["/usr/bin/defaults", "read", domain, "k"], capture_output=True, text=True).stdout.strip() == "planted"
        self.assertFalse(writes("t-1"), "a marked program wrote preferences of a domain")
        self.assertFalse(plist.exists())
        self.assertTrue(writes(""), "without the mark it does write: so the test asks something")

    def test_no_sandboxed_command_may_write_the_copies_that_built_apps_run_from(self):
        # the app starts a built app bundle from a copy there (desk/mac/built.rs), checked after it was made: no agent may change it
        from practorum.worker import state_dir
        state = Path(tempfile.mkdtemp(dir=self.outside))
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            self.assertEqual(state_dir(), state)
            copy = state / "desk-built" / "0a1b" / "0a1b-aabbccddeeff" / "B.app"
            copy.mkdir(parents=True)
            for mark in ("", "t-1"):
                argv = sandbox.wrap(["sh", "-c", 'echo x > "$0/f"; mkdir "$0/Contents"; echo y > "$1/f"', str(copy), str(state / "other")],
                                    [self.tree, state], launch=bool(mark), mark=mark)   # even where the state folder is writable
                (state / "other").mkdir(exist_ok=True)
                subprocess.run(argv, capture_output=True)
                self.assertEqual(list(copy.iterdir()), [], mark)
                self.assertEqual((state / "other" / "f").read_text(), "y\n", "a writable folder beside it takes it: so the test asks something")

    def test_writes_land_only_in_the_worktree(self):
        bad = self.sh(f"echo x > '{self.outside}/f'")
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn("not permitted", bad.stderr)
        self.assertFalse((self.outside / "f").exists())
        good = self.sh(f"echo x > '{self.tree}/f' && echo y > /dev/null")
        self.assertEqual(good.returncode, 0, good.stderr)
        self.assertEqual((self.tree / "f").read_text(), "x\n")

    def swaps(self, place, by=None) -> list:
        r = subprocess.run(sandbox.wrap([sys.executable, "-c", SWAPS, str(place), str(self.outside), str(by or self.tree)], [self.tree]),
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout)

    def at_home(self, *writable) -> Path:
        """A home folder of the test's own, with the user's extra writable folders in it."""
        home, state = self.outside / "home", self.outside / "state"
        state.mkdir()
        for d in (".cache", *writable):
            (home / d).mkdir(parents=True)
        (state / "sandbox.json").write_text(json.dumps({"writable": [str(home / d) for d in writable]}))
        self.enterContext(mock.patch.dict(os.environ, {"HOME": str(home), "PRACTORUM_STATE": str(state)}))
        return home

    def test_a_command_cannot_replace_a_folder_it_may_write(self):
        home = self.at_home("work/cache")
        for place in (self.tree, home / "work/cache", home / ".cache"):
            with self.subTest(place=place.name):
                self.assertEqual(self.swaps(place), [])
                self.assertEqual((place.is_symlink(), place.is_dir()), (False, True))

    def test_nor_a_folder_above_one_it_may_write(self):
        home = self.at_home("work")
        deep = home / "work/runs/one"
        deep.mkdir(parents=True)
        shutil.rmtree(self.tree)
        self.tree = deep / "tree"
        self.tree.mkdir()
        for place in (self.tree, deep, deep.parent, home / "work"):
            with self.subTest(place=place.name):
                self.assertEqual(self.swaps(place, home / ".cache"), [])
        self.assertTrue(self.tree.is_dir())

    def test_a_default_folder_that_is_not_there_can_be_made_but_not_as_a_link(self):
        home = self.at_home()
        self.assertEqual(self.swaps(home / ".npm"), ["a folder moved over it"], "a folder, no link, and then it stays")
        (home / ".npm").rmdir()
        made = self.sh(f"mkdir '{home}/.npm' && mkdir '{home}/.npm/_cacache' && echo x > '{home}/.npm/_cacache/f'")
        self.assertEqual(made.returncode, 0, made.stderr)
        self.assertEqual((home / ".npm/_cacache/f").read_text(), "x\n")

    def test_the_keychain_file_of_the_agent_is_saved_by_a_new_file_never_by_a_link(self):
        chains = self.at_home() / "Library/Keychains"
        chains.mkdir(parents=True)
        db = chains / "login.keychain-db"
        db.write_text("old")
        sh = lambda script: subprocess.run(sandbox.wrap(["sh", "-c", script], [self.tree], signin=True), capture_output=True, text=True)   # noqa: E731
        self.assertEqual(sh(f"echo new > '{db}.sb-1' && mv '{db}.sb-1' '{db}'").returncode, 0)
        self.assertEqual(db.read_text(), "new\n")
        self.assertNotEqual(sh(f"rm '{db}' && ln -s '{self.outside}' '{db}'").returncode, 0)
        self.assertFalse(db.is_symlink())

    def test_the_folder_itself_takes_what_tools_do_to_it(self):
        src = self.tree / "src"
        (src / "sub").mkdir(parents=True)
        (src / "sub/f").write_text("x")
        r = self.sh(f"cd '{self.tree}' && touch . && chmod 750 . && tar -C src -cf s.tar . && tar -xpf s.tar && cp -a src/. . && mkdir d && mv sub d/ && rm -r d"
                    + (" && rsync -a src/ ./" if shutil.which("rsync") else ""))
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_the_checkout_git_pointer_cannot_be_changed(self):
        (self.tree / ".git").write_text("gitdir: /somewhere\n")
        bad = self.sh(f"echo 'gitdir: {self.outside}' > '{self.tree}/.git'; rm -f '{self.tree}/.git'; mv '{self.tree}/.git' '{self.tree}/g'")
        self.assertEqual((self.tree / ".git").read_text(), "gitdir: /somewhere\n", bad.stderr)
        self.assertEqual(self.sh(f"echo x > '{self.tree}/f'").returncode, 0)

    def test_key_folders_cannot_be_read_while_the_switch_is_on(self):
        home = self.outside / "home"
        (home / ".ssh").mkdir(parents=True)
        (home / ".ssh" / "id_ed25519").write_text("key\n")
        state = self.outside / "state"
        with mock.patch.dict(os.environ, {"HOME": str(home), "PRACTORUM_STATE": str(state)}):
            bad = self.sh(f"cat '{home}/.ssh/id_ed25519'")
            self.assertNotEqual(bad.returncode, 0, "a shell read of ~/.ssh is refused")
            self.assertNotIn("key", bad.stdout)
            link = self.sh(f"ln '{home}/.ssh/id_ed25519' '{self.tree}/k'; cat '{self.tree}/k'; ln -s '{home}/.ssh/id_ed25519' '{self.tree}/s'; cat '{self.tree}/s'")
            self.assertNotIn("key", link.stdout, "nor through a hard or symbolic link")
            state.mkdir()
            (state / "permissions.json").write_text('{"deny_secret_reads": false}')
            self.assertEqual(self.sh(f"cat '{home}/.ssh/id_ed25519'").stdout, "key\n", "the switch turns it off")

    def test_a_sandboxed_command_cannot_read_the_merge_key(self):
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.outside / "state")}):
            d = sandbox.merge_key_dir()
            d.mkdir(parents=True)
            (d / "key").write_text("private")
            for signin in (False, True):   # nor the agent CLI
                r = subprocess.run(sandbox.wrap(["/bin/cat", str(d / "key")], [self.tree], signin=signin), capture_output=True, text=True)
                self.assertNotEqual(r.returncode, 0)
                self.assertNotIn("private", r.stdout)

    def test_a_sandboxed_command_cannot_replace_the_merge_key(self):
        state = Path(tempfile.mkdtemp())   # a state folder in a temp folder, which a sandbox may write
        self.addCleanup(shutil.rmtree, state, True)
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            d = sandbox.merge_key_dir()
            d.mkdir(parents=True)
            self.sh(f"echo mine > '{d}/key'")
            self.assertFalse((d / "key").exists())
            (d / "key").write_text("private")
            moved = self.sh(f"mv '{state}' '{state}-x'; cat '{state}-x/merge-key/key' '{d}/key'")
            self.assertNotIn("private", moved.stdout, "nor move a folder above it, out from under the rule")

    def test_the_sockets_and_pipes_of_open_terminals_are_closed_and_cannot_be_moved(self):
        tmp = Path(self.enterContext(tempfile.TemporaryDirectory(dir="/tmp", prefix="d-"))).resolve()
        tmux, screen = tmp / f"tmux-{os.getuid()}", tmp / "screens"
        for d in (tmux, screen):
            d.mkdir(mode=0o700)
        s = socket.socket(socket.AF_UNIX)
        self.addCleanup(s.close)
        s.bind(f"{tmux}/default")
        s.listen()
        os.mkfifo(screen / "1.test")
        self.addCleanup(os.close, os.open(screen / "1.test", os.O_RDWR | os.O_NONBLOCK))
        try_all = """if 1:
            import json, os, socket, sys
            at, mine = sys.argv[1], os.environ["TMUX_TMPDIR"]
            def works(f, *a):
                try:
                    return f(*a) or True
                except OSError:
                    return False
            def ask(d):
                return [works(lambda: socket.socket(socket.AF_UNIX).connect(f"{d}/tmux-%d/default" % os.getuid())),
                        works(lambda: os.close(os.open(f"{d}/screens/1.test", os.O_WRONLY | os.O_NONBLOCK)))]
            got = {"there": ask(at)}
            got["linked"] = works(os.link, f"{at}/tmux-%d/default" % os.getuid(), f"{mine}/linked")
            got["moved"] = works(os.rename, at, at + "-2")
            o = socket.socket(socket.AF_UNIX)
            got["own"] = works(lambda: (o.bind(f"{mine}/o"), o.listen(), socket.socket(socket.AF_UNIX).connect(f"{mine}/o"), os.unlink(f"{mine}/o")) and None)
            print(json.dumps([got, [n for n in ("TMUX", "STY") if n in os.environ]]))"""
        with mock.patch.dict(os.environ, {"TMUX_TMPDIR": str(tmp), "SCREENDIR": str(screen), "TMUX": f"{tmux}/default,1,0", "STY": "1.test"}):
            for signin in (True, False):
                r = subprocess.run(sandbox.wrap([sys.executable, "-c", try_all, str(tmp)], [self.tree], signin=signin), capture_output=True, text=True)
                self.assertEqual(json.loads(r.stdout or "0"), [{"there": [False, False], "linked": False, "moved": False, "own": True}, []], r.stderr)

    def test_apps_cannot_be_started_through_launchservices(self):
        r = self.sh("/usr/bin/open -g -j -a TextEdit")   # refused before it starts anything
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_a_sandboxed_check_cannot_write_outside(self):
        c = Check(id="c", kind="tests_pass", params={"command": f"sh -c 'echo x > {self.outside}/f'"})
        ok, detail = run_check(self.tree, c, sandbox=True)
        self.assertFalse(ok, detail)
        self.assertFalse((self.outside / "f").exists())
        self.assertTrue(run_check(self.tree, c)[0])   # off: the same command may
        c = Check(id="c", kind="tests_pass", params={"command": "sh -c 'echo x > f'"})
        self.assertTrue(run_check(self.tree, c, sandbox=True)[0])


class RunSettingTest(RepoCase):
    def test_the_setting_is_saved_with_the_run_and_approve_keeps_it(self):
        brief = self.root / "brief.txt"
        brief.write_text(BRIEF + "test :: see b.txt\n")
        for flags, want in (((), True), (("--no-sandbox",), False)):
            space = self.root / f"space-{want}"
            code, _, err = _cli("run", "--repo", str(self.repo), "--brief", str(brief), "--engine", "fake",
                                "--out", str(space), "--approve-plan", *flags)
            self.assertEqual(code, 0, err)
            self.assertIs(json.loads((space / "space.json").read_text())["sandbox"], want)
            self.assertIs(_saved(space, "approve").sandbox, want)

    def test_each_worker_records_its_sandbox_and_a_system_without_one_warns_once(self):
        with mock.patch.object(sandbox, "kind", return_value=""):
            self.assertEqual(self.run_brief(BRIEF).status, "done")
        recs = _records(self.space)
        self.assertEqual(len([r for r in recs if r.get("event") == "warning"]), 1)
        starts = [r for r in recs if r.get("event") == "worker_start"]
        self.assertEqual([r["sandbox"] for r in starts], ["", ""])   # the fake engine builds in-process

    def test_a_run_says_once_what_the_sandbox_cannot_close(self):
        with mock.patch.object(sandbox, "kind", return_value="bwrap"), mock.patch.object(sandbox, "wrap", side_effect=lambda argv, *a, **k: argv), \
                mock.patch.object(sandbox, "open_doors", return_value=["the windows on your screen (X11)"]), mock.patch.object(sandbox, "scoped", return_value=False):
            self.assertEqual(self.run_brief(BRIEF).status, "done")
        said = [r["text"] for r in _records(self.space) if r.get("event") == "warning"]
        self.assertEqual(len(said), 1, said)
        self.assertIn("cannot close the windows on your screen (X11) on this system", said[0])
        self.assertIn("Linux 6.12", said[0])

    def test_the_worktree_setup_command_runs_in_the_sandbox(self):
        calls = []
        wt = self.root / "wt"
        wt.mkdir()
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.root / "state")}):
            p = worktree_file(self.repo)
            p.parent.mkdir(parents=True)
            p.write_text(json.dumps({"setup": "true"}))
            with mock.patch.object(sandbox, "wrap", side_effect=lambda argv, roots: calls.append(roots) or argv):
                setup_worktree(self.repo, wt, lambda ev: None, sandbox=True)
                setup_worktree(self.repo, wt, lambda ev: None)
        self.assertEqual(calls, [[wt]])


if __name__ == "__main__":
    unittest.main()


class GitPointerTest(RepoCase):
    def test_a_build_that_changes_the_git_pointer_is_not_committed(self):
        from practorum.engine.fake import FakeEngine

        class Redirect(FakeEngine):
            def execute(self, feature, cwd, sink=None):
                out = super().execute(feature, cwd, sink=sink)
                (Path(cwd) / ".git").write_text("gitdir: /tmp/elsewhere\n")
                return out

        rep = self.run_brief(BRIEF, engine=Redirect(), max_attempts=1)
        self.assertEqual(rep.status, "failed")
        self.assertTrue(any("changed" in str(r.get("reason", "")) and ".git" in str(r.get("reason", ""))
                            for r in _records(rep.space) if r.get("event") == "feature_failed"), _records(rep.space))


class NetworkLimitTest(unittest.TestCase):
    """05-055: network 'limited' lets a sandboxed command reach only localhost, plus the model host through a proxy."""
    def setUp(self):
        self.state = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.state, True)
        env = mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(self.state)})
        env.start()
        self.addCleanup(env.stop)

    def limit(self, **extra):
        (self.state / "sandbox.json").write_text(json.dumps({"network": "limited", **extra}))

    def test_open_is_the_default_and_adds_no_network_rule(self):
        self.assertEqual(sandbox.settings()["network"], "open")
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            argv = sandbox.wrap(["true"], ["/w"], hosts=["api.example.com"])
        rules = [r for r in argv[2].splitlines() if "network-outbound" in r]
        for p in (sandbox.qa_root(), sandbox.desk_jobs_root()):   # no socket of a QA pass's browser, or in a job
            self.assertIn(f'(deny network-outbound (remote unix-socket (subpath "{os.path.realpath(p)}")))', rules)
        self.assertEqual([r for r in rules if "(deny network-outbound (remote unix-socket (subpath" not in r], [], "only named sockets")
        self.assertEqual(argv[-2:], [f"SCREENDIR={sandbox.run_temp()}", "true"])

    def test_a_bad_settings_file_is_refused_not_read_as_open(self):
        for bad in ('{"network": "off"}', "[]", "{", '{"network": "limited", "hosts": ["a b"]}'):
            (self.state / "sandbox.json").write_text(bad)
            with self.assertRaises(ValueError, msg=bad):
                sandbox.settings()

    def test_limited_denies_outbound_but_localhost_and_routes_through_the_proxy(self):
        self.limit()
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            argv = sandbox.wrap(["claude", "-p"], ["/w"], hosts=["api.example.com"])
        prof = argv[2]
        env = argv[3:argv.index("claude")]
        self.assertEqual(env[0], "/usr/bin/env")
        proxy = next(x for x in env if x.startswith("HTTPS_PROXY="))
        self.assertRegex(proxy, r"^HTTPS_PROXY=http://127\.0\.0\.1:\d+$")
        self.assertIn("NO_PROXY=localhost,127.0.0.1,::1", env)
        port = proxy.rsplit(":", 1)[1]
        self.assertLess(prof.index("(deny network-outbound)"), prof.index(f'(allow network-outbound (remote ip "localhost:{port}"))'))
        self.assertNotIn("localhost:*", prof, "not every local port: a local relay would be a way out")
        self.assertNotIn("(remote unix-socket)", prof, "not every unix socket (docker, ssh-agent, tmux)")
        self.assertIn('(allow network-outbound (remote unix-socket (subpath "/w")))', prof, "the command's own folder's sockets")

    def test_limited_reaches_the_ports_of_the_services_this_run_started_and_local_hosts_named_in_settings(self):
        self.limit(hosts=["localhost:5432"])
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            with sandbox.service_port(4567):
                prof = sandbox.wrap(["true"], ["/w"])[2]
            after = sandbox.wrap(["true"], ["/w"])[2]
        self.assertIn('(remote ip "localhost:4567")', prof)
        self.assertIn('(remote ip "localhost:5432")', prof)
        self.assertNotIn('"localhost:4567"', after, "a stopped service's port is closed again")

    def test_limited_reaches_a_model_source_on_this_mac_directly(self):
        self.limit()
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            prof = sandbox.wrap(["claude"], ["/w"], hosts=["localhost:4000"])[2]
        self.assertIn('(remote ip "localhost:4000")', prof, "NO_PROXY sends the CLI there, not through the proxy")

    def test_localhost_star_is_an_explicit_opt_in_to_every_local_port(self):
        self.assertEqual(sandbox.host_port("LOCALHOST:*"), "localhost:*")
        self.assertEqual(sandbox.host_port("127.0.0.1:*"), "localhost:*")
        for bad in ("example.com:*", "*", "localhost:*1"):
            with self.assertRaises(ValueError, msg=bad):
                sandbox.host_port(bad)
        self.limit(hosts=["localhost:*"])
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            prof = sandbox.wrap(["true"], ["/w"])[2]
        self.assertIn('(allow network-outbound (remote ip "localhost:*"))', prof)

    def test_linux_refuses_a_limited_build_instead_of_running_it_open(self):
        self.limit()
        for k in ("bwrap", ""):   # nor where there is no sandbox at all
            with mock.patch.object(sandbox, "kind", return_value=k), self.assertRaises(RuntimeError, msg=k):
                sandbox.wrap(["make"], ["/w"])

    def test_the_proxy_passes_only_allowed_hosts(self):
        import socket
        srv = socket.create_server(("127.0.0.1", 0))
        self.addCleanup(srv.close)
        port = srv.getsockname()[1]
        proxy = sandbox.proxy_port([f"127.0.0.1:{port}"])

        def connect(line: bytes) -> bytes:
            c = socket.create_connection(("127.0.0.1", proxy), timeout=5)
            c.sendall(line)
            out = c.recv(200)
            c.close()
            return out
        self.assertTrue(connect(f"CONNECT 127.0.0.1:{port} HTTP/1.1\r\nHost: x\r\n\r\n".encode()).startswith(b"HTTP/1.1 200"))
        for refused in (f"CONNECT 127.0.0.1:{port + 1} HTTP/1.1\r\n\r\n", "CONNECT example.com:443 HTTP/1.1\r\n\r\n",
                        f"GET http://127.0.0.1:{port}/ HTTP/1.1\r\n\r\n", "CONNECT a\r\nb:443 HTTP/1.1\r\n\r\n"):
            self.assertRegex(connect(refused.encode()), rb"^HTTP/1\.1 40[35]", refused)

    def test_hosts_are_checked(self):
        self.assertEqual(sandbox.host_port("API.Example.com"), "api.example.com:443")
        self.assertEqual(sandbox.host_port("http://gateway.internal/v1"), "gateway.internal:80")
        self.assertEqual(sandbox.host_port("https://gw.example.com:8443/v1"), "gw.example.com:8443")
        for bad in ("", "a b", "*.example.com", "exa mple", "example.com:0", "example.com:99999", "a/../b"):
            with self.assertRaises(ValueError, msg=bad):
                sandbox.host_port(bad)

    def test_claude_builds_name_the_model_host_and_codex_gets_no_network(self):
        self.limit()
        seen = []
        for backend in (CLAUDE_CODE, CODEX):
            eng = CliAgentEngine(backend, sandbox=True)
            eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", ""))
            with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"), \
                    mock.patch.object(sandbox, "proxy_port", side_effect=lambda hosts: seen.append(hosts) or 1):
                eng.execute(Feature(id="f", description="d"), "/w/tree")
        hosts, claude, codex = seen
        self.assertEqual(hosts, ["api.anthropic.com:443"])
        self.assertEqual(claude[0], sandbox.SANDBOX_EXEC)
        self.assertEqual(codex[0], "codex")
        self.assertIn("sandbox_workspace_write.network_access=false", codex)
        self.assertNotIn("--approve-for-me", codex, "its escalation could run a command outside the sandbox")
        self.assertEqual(codex[codex.index("--sandbox") + 1], "workspace-write")


@unittest.skipUnless(sandbox.kind() == "sandbox-exec", "needs macOS sandbox-exec")
class RealNetworkLimitTest(unittest.TestCase):
    setUp, limit = NetworkLimitTest.setUp, NetworkLimitTest.limit

    def test_a_limited_command_reaches_localhost_and_the_allowed_host_only_through_the_proxy(self):
        import http.server
        import threading
        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), http.server.SimpleHTTPRequestHandler)
        self.addCleanup(srv.server_close)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        self.addCleanup(srv.shutdown)
        port = srv.server_address[1]
        self.limit()
        tree = Path(tempfile.mkdtemp(dir=HERE, prefix=".sbx-net-"))
        self.addCleanup(shutil.rmtree, tree, True)
        other = http.server.ThreadingHTTPServer(("127.0.0.1", 0), http.server.SimpleHTTPRequestHandler)
        self.addCleanup(other.server_close)
        script = ("import os, socket, sys\n"
                  "try:\n socket.create_connection(('1.1.1.1', 80), timeout=3); print('outside ok')\n"
                  "except OSError as e: print('outside', e.errno)\n"
                  "try:\n socket.getaddrinfo('example.com', 443); print('dns ok')\n"
                  "except OSError: print('dns refused')\n"
                  f"try:\n socket.create_connection(('127.0.0.1', {other.server_address[1]}), timeout=3); print('other ok')\n"
                  "except OSError as e: print('other', e.errno)\n"
                  f"socket.create_connection(('localhost', {port}), timeout=3); print('local ok')\n"
                  "h, p = os.environ['HTTPS_PROXY'].rsplit(':', 1)\n"
                  "for target in sys.argv[1:]:\n"
                  " c = socket.create_connection(('127.0.0.1', int(p)), timeout=3)\n"
                  " c.sendall(('CONNECT %s HTTP/1.1\\r\\n\\r\\n' % target).encode())\n"
                  " print(target, c.recv(12).decode())\n")
        with sandbox.service_port(port):   # as a service this run started
            argv = sandbox.wrap([sys.executable, "-I", "-c", script, f"127.0.0.1:{port}", "example.com:443"], [tree],
                                hosts=[f"127.0.0.1:{port}"])
        out = subprocess.run(argv, capture_output=True, text=True, timeout=30)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertIn("outside 1", out.stdout, "a direct connection out is refused by the sandbox (EPERM)")
        self.assertIn("dns refused", out.stdout, "a name lookup cannot carry data out")
        self.assertIn("other 1", out.stdout, "another local program's port is refused")
        self.assertIn("local ok", out.stdout)
        self.assertIn(f"127.0.0.1:{port} HTTP/1.1 200", out.stdout)
        self.assertIn("example.com:443 HTTP/1.1 403", out.stdout)


class TokenModeTest(unittest.TestCase):
    """PY-02 / SM-03: with a long-lived Claude token saved, each claude CLI child gets it in its own environment and
    runs in a sandbox without the Keychain or `security`; without one it keeps its Keychain sign-in."""
    TOKEN = "sk-ant-oat01-TOKEN-SECRET"

    def setUp(self):
        self.root = Path(tempfile.mkdtemp(dir=HERE, prefix=".sbx-token-")).resolve()
        self.addCleanup(shutil.rmtree, self.root, True)
        self.home = self.root / "home"
        self.kc = self.home / "Library/Keychains"
        self.kc.mkdir(parents=True)
        (self.root / "state").mkdir()
        (self.root / "tree").mkdir()
        env = mock.patch.dict(os.environ, {"HOME": str(self.home), "PRACTORUM_STATE": str(self.root / "state")})
        env.start()
        self.addCleanup(env.stop)
        os.environ.pop(cli_agent.TOKEN_VAR, None)

    def build(self, token: str | None, backend=CLAUDE_CODE, model=None) -> tuple[list, dict]:
        """A sandboxed build's (argv, environment) as _stream starts it."""
        eng, seen = CliAgentEngine(backend, model=model, sandbox=True), {}
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.update(argv=argv, env=eng._env()) or ("ok", ""))
        with mock.patch.object(providers, "CLAUDE_TOKEN", token), mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            eng.execute(Feature(id="f", description="d"), str(self.root / "tree"))
        return seen["argv"], seen["env"] or {}

    def call(self, token: str | None) -> tuple[list, dict]:
        """A sandboxed writing call's (argv, environment) (a QA pass, a user test)."""
        seen = {}
        def fake(argv, cwd, stdin, timeout, env):
            seen.update(argv=argv, env=env or {})
            return subprocess.CompletedProcess(argv, 0, '{"type":"result","result":"ok"}', "")
        with mock.patch.object(providers, "CLAUDE_TOKEN", token), mock.patch.object(sandbox, "kind", return_value="sandbox-exec"), \
                mock.patch.object(cli_agent, "_call", fake):
            CliAgentEngine(CLAUDE_CODE, sandbox=True)._run("try it", self.root / "tree", write=True, writable=[self.root / "tree"])
        return seen["argv"], seen["env"]

    def test_with_a_token_the_cli_gets_it_in_its_own_environment_and_a_sandbox_without_the_keychain(self):
        for argv, env in (self.build(self.TOKEN), self.call(self.TOKEN)):
            self.assertEqual(env.get(cli_agent.TOKEN_VAR), self.TOKEN)
            self.assertFalse(any(self.TOKEN in a for a in argv), "never on a command line")
            prof = argv[2]
            self.assertNotIn("login.keychain-db", prof, "no write to the login keychain")
            self.assertIn(f'(deny file-read* (subpath "{self.kc}"))', prof)
            self.assertIn('(deny process-exec (literal "/usr/bin/security"))', prof)
        self.assertNotIn(cli_agent.TOKEN_VAR, os.environ, "the engine's own environment never holds it")

    def test_without_a_token_the_cli_keeps_its_keychain_sign_in(self):
        for argv, env in (self.build(None), self.call(None)):
            self.assertNotIn(cli_agent.TOKEN_VAR, env)
            self.assertIn(f'(prefix "{self.kc}/login.keychain-db")', argv[2])
            self.assertNotIn("process-exec", argv[2])

    def test_an_empty_token_stops_the_call_rather_than_sign_in_through_the_keychain(self):
        for start in (self.build, self.call):
            with self.assertRaises(RuntimeError) as e:
                start("")
            self.assertIn("sign in to Claude Code with `claude`", str(e.exception))
        with mock.patch.object(providers, "CLAUDE_TOKEN", ""):
            self.assertFalse(CliAgentEngine(CLAUDE_CODE)._signin(), "still token mode: the sandbox hides the Keychain")

    def test_codex_and_a_model_source_never_get_the_token(self):
        _, env = self.build(self.TOKEN, backend=CODEX)
        self.assertNotIn(cli_agent.TOKEN_VAR, env)
        with mock.patch.dict(providers.PROVIDERS, {"gw": {"kind": "anthropic", "base_url": "https://gw.example", "key": "k"}}, clear=True):
            argv, env = self.build(self.TOKEN, model="@gw/m")
            closed, _ = self.build(None, model="@gw/m")
        self.assertNotIn(cli_agent.TOKEN_VAR, env, "a source's own endpoint never gets the user's sign-in")
        for prof in (argv[2], closed[2]):   # it needs no sign-in: the Keychain, where the app's own keys are, stays closed
            self.assertIn('(deny process-exec (literal "/usr/bin/security"))', prof)
            self.assertIn(f'(deny file-read* (subpath "{self.kc}"))', prof)

    def test_on_linux_a_model_source_closes_the_keyring_and_the_sign_in_and_keeps_the_clis_settings(self):
        claude = self.home / ".claude"
        claude.mkdir(exist_ok=True)
        for f in ("settings.json", ".credentials.json"):
            (claude / f).write_text("{}")
        for d in ("private", "skills"):
            (claude / d).mkdir()
        (claude / "keys").symlink_to(claude / "private")
        hidden = {"network": "open", "hosts": [], "writable": [], "hidden": [str(claude / "private")]}
        with mock.patch.object(sandbox, "kind", return_value="bwrap"), mock.patch.object(sandbox, "settings", return_value=hidden):
            argv = sandbox.wrap(["claude"], [self.root / "tree"], source=True)
            check = sandbox.wrap(["x"], [self.root / "tree"])
        self.assertIn("DBUS_SESSION_BUS_ADDRESS", argv)
        for a in (argv, check):
            self.assertEqual(a[a.index(str(claude)) - 1], "--tmpfs")
            self.assertNotIn(str(claude / ".credentials.json"), a)
        self.assertEqual((argv.count(str(claude / "settings.json")), str(claude / "settings.json") in check), (2, False))
        self.assertEqual(argv[argv.index(str(claude / "keys")) - 2:][:2], ["--symlink", str(claude / "private")], "a link stays one")
        self.assertEqual([argv[i - 1] for i, a in enumerate(argv) if a == str(claude / "private")][-1], "--tmpfs", "hidden after its folder came back")

    @unittest.skipUnless(sandbox.kind() == "sandbox-exec", "needs macOS sandbox-exec")
    def test_a_real_command_under_the_token_mode_profile_cannot_run_security_nor_remove_the_keychain(self):
        db = self.kc / "login.keychain-db"
        sh = lambda prof: subprocess.run([sandbox.SANDBOX_EXEC, "-p", prof, "/bin/sh", "-c",
                                          f"/usr/bin/security help; cat '{db}'; rm -f '{db}'"], capture_output=True, text=True)
        db.write_text("keys\n")
        r = sh(self.build(self.TOKEN)[0][2])
        self.assertTrue(db.exists(), r.stderr)
        self.assertNotIn("keys", r.stdout)
        self.assertNotIn("Usage", r.stdout + r.stderr, "/usr/bin/security does not start")
        sh(self.build(None)[0][2])
        self.assertFalse(db.exists(), "the Keychain sign-in profile still lets it go: the reason for token mode")


class UserPathsTest(unittest.TestCase):
    """05-017: extra writable and read-protected folders from Settings, checked before they reach the profile."""
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(dir=HERE, prefix=".sbx-paths-")).resolve()
        self.addCleanup(shutil.rmtree, self.root, True)
        self.home = self.root / "home"
        for d in ("work/cache", "private", ".claude", "Library/LaunchAgents"):
            (self.home / d).mkdir(parents=True)
        env = mock.patch.dict(os.environ, {"HOME": str(self.home), "PRACTORUM_STATE": str(self.root / "state")})
        env.start()
        self.addCleanup(env.stop)
        (self.root / "state").mkdir()

    def save(self, **kw):
        (self.root / "state" / "sandbox.json").write_text(json.dumps(kw))

    def test_an_extra_folder_is_writable_and_a_protected_one_unreadable(self):
        self.save(writable=[str(self.home / "work/cache")], hidden=[str(self.home / "private")])
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            prof = sandbox.wrap(["true"], ["/w/tree"])[2]
        self.assertIn(f'(subpath "{self.home}/work/cache")', prof)
        self.assertIn(f'(deny file-read* (subpath "{self.home}/private"))', prof)
        with mock.patch.object(sandbox, "kind", return_value="bwrap"):
            argv = sandbox.wrap(["true"], ["/w/tree"])
        self.assertIn(str(self.home / "work/cache"), argv[argv.index("--bind-try", 8):])
        self.assertEqual(argv[argv.index(str(self.home / "private")) - 1], "--tmpfs")

    def test_an_extra_folder_that_leads_elsewhere_than_when_it_was_saved_is_refused(self):
        cache, other = self.home / "work/cache", self.home / "other"
        (other / "new").mkdir(parents=True)
        self.save(writable=[str(cache), str(cache / "deep/new")])   # the app saves real paths
        self.assertEqual(sandbox.settings()["writable"], [str(cache)], "not there yet: skipped")
        (cache / "deep/new").mkdir(parents=True)
        self.assertEqual(sandbox.settings()["writable"], [str(cache), str(cache / "deep/new")])
        shutil.rmtree(cache / "deep")
        for link, to in ((cache / "deep/new", other), (cache / "deep", other), (cache / "deep", self.home / "nowhere")):
            link.parent.mkdir(exist_ok=True)
            link.symlink_to(to)
            with self.assertRaisesRegex(ValueError, "leads to .*, not to the folder that was saved.*choose the folder again in Settings"):
                sandbox.settings()
            link.unlink()
            shutil.rmtree(cache / "deep", ignore_errors=True)

    def test_what_was_checked_is_what_is_granted(self):
        cache, other, real = self.home / "work/cache", self.home / "other", gitutil.real
        other.mkdir()
        self.save(writable=[str(cache)])
        with mock.patch.object(gitutil, "real", lambda p: str(other) if str(p) == str(cache) else real(p)), self.assertRaises(ValueError):
            sandbox.settings()   # a link that is there for one look only

    @unittest.skipUnless(sys.platform == "darwin", "a disk that ignores letter case")
    def test_another_spelling_of_the_same_folder_is_no_link(self):
        accent = self.home / "work/caf\u00e9"
        accent.mkdir()
        for spelled in (str(self.home / "work/cache").replace("/work/cache", "/Work/CACHE"), str(self.home / "work/cafe\u0301"), f"{self.home}/work/cache/"):
            self.save(writable=[spelled])
            self.assertTrue(os.path.samefile(sandbox.settings()["writable"][0], spelled), spelled)

    def test_folders_that_would_weaken_the_sandbox_are_refused(self):
        for d in (".gradle", "bin", "Applications", "Library/Preferences"):
            (self.home / d).mkdir(parents=True, exist_ok=True)
        (self.home / "work/file").write_text("x")
        for bad in ("/", str(self.home), str(self.root), "/usr/local", "relative", str(self.home / ".claude"),
                    str(self.home / "Library"), str(self.home / "Library/LaunchAgents/x"), str(self.home / ".ssh"),
                    str(self.root / "state"), str(self.home / ".gradle"), str(self.home / "bin"), str(self.home / "Applications"),
                    str(self.home / "Library/Preferences"), str(self.home / "work/file"),
                    str(self.home / ".gradle/missing"), "/Volumes/Data", str(self.home / 'work/a"b'),
                    # this Mac's disk takes another letter case for the same folder
                    str(self.home / "library/LaunchAgents"), str(self.home / "LIBRARY"), str(self.root / "STATE"),
                    str(self.home).upper()):
            self.save(writable=[bad])
            with self.assertRaises(ValueError, msg=bad):
                sandbox.settings()
        for bad in ("/", str(self.home), str(self.root), "relative", "/a\nb"):
            self.save(hidden=[bad])
            with self.assertRaises(ValueError, msg=bad):
                sandbox.settings()

    def test_a_codex_build_gets_no_extra_writable_folder_and_is_told_what_does_not_hold(self):
        # Codex's own sandbox would leave the git and run folders in them writable (another repo's hooks)
        self.save(writable=[str(self.home / "work/cache")], hidden=[str(self.home / "private")])
        eng = CliAgentEngine(CODEX, sandbox=True)
        seen, notes = [], []
        eng._stream = lambda argv, cwd, stdin, sink, **kw: (seen.append(argv) or ("ok", ""))
        eng.execute(Feature(id="f", description="d"), "/w/tree", sink=notes.append)
        self.assertFalse(any("writable_roots" in a for a in seen[0]))
        warned = [n["text"] for n in notes if n.get("event") == "warning" and "Codex" in n["text"]]
        self.assertEqual(len(warned), 2, notes)
        self.assertIn("writable folders", warned[1])

    def test_on_linux_a_codex_build_whose_network_the_user_opened_says_what_that_opens(self):
        codex = self.root / "codex"
        codex.mkdir()
        for text, platform, said in (("[sandbox_workspace_write]\nnetwork_access = true\n", "linux", 1), ("[sandbox_workspace_write]\nnetwork_access = true\n", "darwin", 0),
                                     ("[sandbox_workspace_write]\nnetwork_access = false\n", "linux", 0), ("", "linux", 0)):
            (codex / "config.toml").write_text(text)
            notes = []
            with mock.patch.dict(os.environ, {"CODEX_HOME": str(codex)}), mock.patch.object(sandbox.sys, "platform", platform):
                argv = CliAgentEngine(CODEX, sandbox=True)._codex_network(["codex", "exec", "-"], True, notes.append)
            self.assertEqual(argv, ["codex", "exec", "-"], "the user's choice stays")
            self.assertEqual(len([n for n in notes if "network_access" in n["text"]]), said, (text, platform))
            # where its profile closes the folder of the jobs, the network is off
            with mock.patch.dict(os.environ, {"CODEX_HOME": str(codex)}), mock.patch.object(sandbox.sys, "platform", platform), \
                    mock.patch.object(cli_agent.desk_job, "wanted", return_value=True), mock.patch.object(cli_agent, "_codex_closes", return_value=True):
                closed = []
                CliAgentEngine(CODEX, sandbox=True)._codex_network(["codex", "exec", "-"], True, closed.append)
            self.assertTrue(closed and not any("network_access" in n["text"] for n in closed), closed)

    def test_the_keychain_is_the_agent_clis_alone(self):
        kc = self.home / "Library/Keychains"
        kc.mkdir(parents=True)
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            check, cli = sandbox.wrap(["make"], ["/w/tree"])[2], sandbox.wrap(["claude"], ["/w/tree"], signin=True)[2]
        self.assertNotIn("login.keychain-db", check)
        self.assertIn(f'(deny file-read* (subpath "{kc}"))', check)
        self.assertIn('(deny process-exec (literal "/usr/bin/security"))', check)
        self.assertIn(f'(prefix "{kc}/login.keychain-db")', cli, "the claude CLI saves a refreshed sign-in there")
        self.assertNotIn("process-exec", cli, "and reads its sign-in with security")
        self.assertNotIn(f'(deny file-read* (subpath "{kc}"))', cli)

    @unittest.skipUnless(sandbox.kind() == "sandbox-exec", "needs macOS sandbox-exec")
    def test_a_real_check_cannot_read_remove_or_replace_the_keychain_nor_run_security(self):
        kc = self.home / "Library/Keychains"
        kc.mkdir(parents=True)
        db = kc / "login.keychain-db"
        db.write_text("kc-item-7f31\n")
        tree = self.root / "tree"
        tree.mkdir()
        sh = lambda script, **kw: subprocess.run(sandbox.wrap(["/bin/sh", "-c", script], [tree], **kw), capture_output=True, text=True)
        # a copy of security may start (it finds no keychain file to read); its own help text is no leak
        r = sh(f"cat '{db}'; cp /usr/bin/security '{tree}/sec'; '{tree}/sec' dump-keychain '{db}'; "
               f"echo junk > '{db}.sb-x' && mv '{db}.sb-x' '{db}'; rm -f '{db}'")
        self.assertNotIn("kc-item-7f31", r.stdout)
        self.assertEqual(db.read_text(), "kc-item-7f31\n", r.stderr)
        self.assertIn("Operation not permitted", r.stderr)
        r = sh("/usr/bin/security help")
        self.assertEqual(r.stdout, "", "/usr/bin/security does not start")
        self.assertIn("Operation not permitted", r.stderr)
        self.assertEqual(sh(f"cat '{db}'", signin=True).stdout, "kc-item-7f31\n", "the agent CLI reads its sign-in")

    def test_an_extra_folder_that_is_not_there_at_run_time_is_skipped(self):
        self.save(writable=[str(self.home / "work/cache"), "/Volumes/Unplugged/cache", str(self.home / "work/gone")])
        self.assertEqual(sandbox.settings()["writable"], [str(self.home / "work/cache")], "an unmounted volume stops no command")
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            prof = sandbox.wrap(["true"], ["/w/tree"])[2]
        self.assertNotIn("Unplugged", prof)

    def test_a_checkout_inside_an_extra_folder_keeps_its_git_folder_read_only(self):
        (self.home / "work/cache/repo/.git").mkdir(parents=True)
        self.save(writable=[str(self.home / "work/cache")])
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            prof = sandbox.wrap(["true"], ["/w/tree"])[2]
        import re
        rx = re.search(r'\(deny file-write\* \(regex #"([^"]*\[gG\][^"]+)"\)\)', prof).group(1)
        cache = f"{self.home}/work/cache"
        for path in (f"{cache}/.git", f"{cache}/repo/.git/hooks/pre-commit", f"{cache}/a/b/.git", f"{cache}/repo/.GIT/hooks/x"):
            self.assertRegex(path, rx)
        for path in (f"{cache}/repo/f", f"{cache}/repo/.github/x", f"{cache}x/.git", f"{self.home}/work/.git"):
            self.assertNotRegex(path, rx)
        with mock.patch.object(sandbox, "kind", return_value="bwrap"):
            argv = sandbox.wrap(["true"], ["/w/tree"])
        git = f"{cache}/repo/.git"
        i = argv.index(git)
        self.assertEqual(argv[i - 1:i + 2], ["--ro-bind", git, git])

    @unittest.skipUnless(sandbox.kind() == "sandbox-exec", "needs macOS sandbox-exec")
    def test_a_real_write_to_a_git_folder_in_an_extra_folder_is_refused(self):
        (self.home / "work/cache/repo/.git/hooks").mkdir(parents=True)
        self.save(writable=[str(self.home / "work/cache")])
        tree = self.root / "tree"
        tree.mkdir()
        script = (f"echo x > '{self.home}/work/cache/repo/f' && echo ok; "
                  f"echo x > '{self.home}/work/cache/repo/.git/hooks/pre-commit' || echo refused; "
                  f"echo x > '{self.home}/work/cache/repo/.GIT/hooks/pre-push' || echo refused")
        out = subprocess.run(sandbox.wrap(["sh", "-c", script], [tree]), capture_output=True, text=True)
        self.assertEqual(out.stdout.split(), ["ok", "refused", "refused"], out.stderr)

    def test_a_bare_repository_inside_an_extra_folder_keeps_its_hooks_and_config(self):
        cache = self.home / "work/cache"
        (cache / "mirrors").mkdir(parents=True)
        bare = cache / "mirrors/app.git"
        subprocess.run(["git", "init", "-q", "--bare", str(bare)], check=True)
        named = cache / "plain-name"   # a bare repository need not end in .git
        subprocess.run(["git", "init", "-q", "--bare", str(named)], check=True)
        (cache / "notes/HEAD").parent.mkdir(parents=True)
        (cache / "notes/HEAD").write_text("not a repository: no objects or refs\n")
        linked = cache / "a/b/c/d/linked"   # a linked worktree's git folder: HEAD and commondir, deep down
        linked.mkdir(parents=True)
        (linked / "HEAD").write_text("ref: refs/heads/x\n")
        (linked / "commondir").write_text("../..\n")
        self.save(writable=[str(cache)])
        tree = self.root / "tree"
        tree.mkdir()
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            prof = sandbox.wrap(["true"], [tree])[2]
        for b in (bare, named, linked):
            for part in ("hooks", "config", "config.worktree", "commondir"):   # what git runs or reads its settings from
                self.assertIn(f'(deny file-write* (subpath "{os.path.realpath(b)}/{part}"))', prof)
            self.assertNotIn(f'(deny file-write* (subpath "{os.path.realpath(b)}"))', prof, "its objects and refs stay writable")
        # no folder on the way to one may be renamed or removed (that would move the repository out from under the rule)
        for up in ("mirrors", "mirrors/app.git", "a", "a/b", "a/b/c", "a/b/c/d", "a/b/c/d/linked"):
            self.assertIn(f'(literal "{os.path.realpath(cache / up)}")', _fixed(prof))
        self.assertIn(f'(literal "{os.path.realpath(cache)}")', _fixed(prof), "nor the folder itself")
        self.assertNotIn(f'(subpath "{os.path.realpath(cache / "notes")}"))', prof.split("(deny file-write*)")[1])
        with mock.patch.object(sandbox, "kind", return_value="bwrap"):
            argv = sandbox.wrap(["true"], [tree])
        for part in ("hooks", "config"):
            b = os.path.join(os.path.realpath(bare), part)
            i = argv.index(b)
            self.assertEqual(argv[i - 1:i + 2], ["--ro-bind", b, b])
        self.assertEqual(argv[_last(argv, os.path.realpath(bare)) - 2], "--bind-try", "kept where it is, and writable")
        self.assertNotIn(os.path.join(os.path.realpath(bare), "commondir"), argv, "bwrap binds only what is there")
        if sandbox.kind() == "sandbox-exec":
            script = (f"echo x > '{cache}/f' && echo ok; echo x > '{bare}/hooks/post-update' || echo refused; "
                      f"echo x >> '{named}/config' || echo refused; echo x > '{cache}/mirrors/new' && echo ok; "
                      f"mv '{cache}/mirrors' '{cache}/moved' 2>/dev/null || echo refused; "
                      f"mv '{bare}' '{cache}/mirrors/other.git' 2>/dev/null || echo refused; "
                      f"echo x > '{bare}/commondir' || echo refused; mv '{bare}/hooks' '{bare}/h' 2>/dev/null || echo refused; "
                      f"echo x > '{bare}/FETCH_HEAD' && echo ok; echo x > '{bare}/objects/f' && echo ok")
            out = subprocess.run(sandbox.wrap(["sh", "-c", script], [tree]), capture_output=True, text=True)
            self.assertEqual(out.stdout.split(), ["ok", "refused", "refused", "ok", "refused", "refused", "refused", "refused", "ok", "ok"],
                             out.stderr)

    @unittest.skipUnless(sandbox.kind() == "sandbox-exec", "needs macOS sandbox-exec")
    def test_a_sandboxed_build_can_fetch_into_a_bare_cache_repository(self):
        """Go's module cache, SwiftPM and Cargo fetch private git dependencies into bare repositories of their own."""
        src = self.root / "src"
        subprocess.run(["git", "init", "-q", str(src)], check=True)
        subprocess.run(["git", "-C", str(src), "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "one"], check=True)
        vcs = self.home / "go/pkg/mod/cache/vcs/abc123"
        subprocess.run(["git", "init", "-q", "--bare", str(vcs)], check=True)
        self.save(writable=[str(self.home / "go")])
        tree = self.root / "tree"
        tree.mkdir()
        out = subprocess.run(sandbox.wrap(["git", "-C", str(vcs), "fetch", "-q", str(src), "+refs/heads/*:refs/heads/*"], [tree]),
                             capture_output=True, text=True)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertTrue(subprocess.run(["git", "-C", str(vcs), "rev-parse", "--verify", "-q", "HEAD^{commit}"], capture_output=True).stdout
                        or subprocess.run(["git", "-C", str(vcs), "for-each-ref"], capture_output=True, text=True).stdout)

    def test_the_bare_repository_scan_skips_build_caches_and_has_a_time_limit(self):
        cache = self.home / "work/cache"
        for d in ("node_modules/pkg/app.git", "keep/app.git"):
            subprocess.run(["git", "init", "-q", "--bare", str(cache / d)], check=True)
        found = sandbox._bare_inside(str(cache))
        self.assertIn(os.path.join(os.path.realpath(cache / "keep/app.git"), "hooks"), found)
        self.assertFalse(any("node_modules" in f for f in found), "a package folder is not searched")
        clock = iter([0.0] + [100.0] * 50)
        with mock.patch.object(sandbox.time, "monotonic", lambda: next(clock)), \
             self.assertRaisesRegex(RuntimeError, "too large to check"):
            sandbox._bare_inside(str(cache))

    def test_a_hooks_folder_under_another_writable_folder_cannot_be_moved_through_that_one(self):
        cache = self.home / "work/cache"
        repo = cache / "repo"
        repo.mkdir(parents=True)
        subprocess.run(["git", "init", "-q", str(repo)], check=True)
        other = Path(tempfile.mkdtemp(dir="/tmp"))   # /tmp: writable to every sandboxed command
        self.addCleanup(shutil.rmtree, other, True)
        hooks = other / "shared/hooks"
        hooks.mkdir(parents=True)
        subprocess.run(["git", "-C", str(repo), "config", "core.hooksPath", str(hooks)], check=True)
        self.save(writable=[str(cache)])
        tree = self.root / "tree"
        tree.mkdir()
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            prof = sandbox.wrap(["true"], [tree])[2]
        real = os.path.realpath(hooks)
        self.assertIn(f'(deny file-write* (subpath "{real}"))', prof)
        for up in (os.path.dirname(real), os.path.dirname(os.path.dirname(real))):
            self.assertIn(f'(literal "{up}")', _fixed(prof), "every folder on the way that the build may write")
        self.assertNotIn(f'(literal "{self.home}")', _fixed(prof))
        # an extra folder inside another extra folder could itself be renamed through that one
        nested = cache / "mirrors"
        subprocess.run(["git", "init", "-q", "--bare", str(nested / "app.git")], check=True)
        self.save(writable=[str(cache), str(nested)])
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            prof = sandbox.wrap(["true"], [tree])[2]
        self.assertIn(f'(literal "{os.path.realpath(nested)}")', _fixed(prof))

    def _repo_with_run(self, hooks_path=""):
        """An extra folder holding a checkout with a run folder, and the build's worktree inside that run."""
        repo = self.home / "work/cache/repo"
        repo.mkdir(parents=True)
        subprocess.run(["git", "init", "-q", str(repo)], check=True)
        if hooks_path:
            subprocess.run(["git", "-C", str(repo), "config", "core.hooksPath", hooks_path], check=True)
        run = repo / ".practorum/run-1"
        tree = run / "worktrees/f1"
        tree.mkdir(parents=True)
        (tree / ".git").write_text("gitdir: /somewhere\n")
        (run / "space.json").write_text('{"sandbox": true}')
        self.save(writable=[str(self.home / "work/cache")])
        return repo, run, tree

    def test_a_run_folder_and_working_tree_hooks_inside_an_extra_folder_stay_read_only(self):
        repo, run, tree = self._repo_with_run(".husky/_")
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            prof = sandbox.wrap(["true"], [tree])[2]
        import re
        rx = re.search(r'\(deny file-write\* \(regex #"([^"]*[pP]\][^"]+)"\)\)', prof).group(1)
        cache = f"{self.home}/work/cache"
        for path in (f"{cache}/repo/.practorum/run-1/space.json", f"{cache}/repo/.Practorum/x", f"{cache}/.practorum"):
            self.assertRegex(path, rx)
        self.assertNotRegex(f"{cache}/repo/practorum/x", rx)
        lines = prof.splitlines()
        deny_run = next(i for i, ln in enumerate(lines) if "[pP]" in ln)
        own = lines.index(f'(allow file-write* (subpath "{tree}"))')
        hooks = lines.index(f'(deny file-write* (subpath "{repo}/.husky/_"))')
        git = lines.index(f'(deny file-write* (subpath "{tree}/.git"))')
        self.assertLess(deny_run, own, "the build's own worktree is writable again after the run folders are denied")
        self.assertLess(own, min(hooks, git), "and the .git and hooks protection comes last")
        with mock.patch.object(sandbox, "kind", return_value="bwrap"):
            argv = sandbox.wrap(["true"], [tree])
        fm = str(repo / ".practorum")
        i = _last(argv, fm)
        self.assertEqual(argv[i - 2:i + 1], ["--ro-bind", fm, fm])
        self.assertEqual(argv[i + 1:i + 4], ["--bind-try", str(tree), str(tree)], "the worktree is bound writable after it")

    @unittest.skipUnless(sandbox.kind() == "sandbox-exec", "needs macOS sandbox-exec")
    def test_a_real_build_cannot_rewrite_its_run_folder_or_a_working_tree_hook_through_an_extra_folder(self):
        repo, run, tree = self._repo_with_run(".husky/_")
        (repo / ".husky/_").mkdir(parents=True)
        script = (f"echo x > '{tree}/f' && echo ok; "
                  f"echo x > '{repo}/f' && echo ok; "
                  f"echo '{{}}' > '{run}/space.json' || echo refused; "
                  f"echo x > '{run}/secret-override.json' || echo refused; "
                  f"mkdir -p '{repo}/.practorum/run-2' || echo refused; "
                  f"echo x > '{repo}/.husky/_/pre-commit' || echo refused; "
                  f"echo x > '{tree}/.git' || echo refused")
        out = subprocess.run(sandbox.wrap(["sh", "-c", script], [tree]), capture_output=True, text=True)
        self.assertEqual(out.stdout.split(), ["ok", "ok", "refused", "refused", "refused", "refused", "refused"], out.stderr)
        self.assertEqual((run / "space.json").read_text(), '{"sandbox": true}')
        self.assertFalse((run / "secret-override.json").exists())

    @unittest.skipUnless(sandbox.kind() == "sandbox-exec", "needs macOS sandbox-exec")
    def test_a_real_write_lands_in_the_extra_folder_but_not_beside_it(self):
        self.save(writable=[str(self.home / "work/cache")], hidden=[str(self.home / "private")])
        (self.home / "private" / "p").write_text("secret\n")
        tree = self.root / "tree"
        tree.mkdir()
        script = (f"echo x > '{self.home}/work/cache/f' && echo ok; echo y > '{self.home}/work/g' || echo refused; "
                  f"cat '{self.home}/private/p' || echo hidden")
        out = subprocess.run(sandbox.wrap(["sh", "-c", script], [tree]), capture_output=True, text=True)
        self.assertEqual(out.stdout.split(), ["ok", "refused", "hidden"], out.stderr)
        self.assertFalse((self.home / "work/g").exists())


class LinuxBwrapTest(unittest.TestCase):
    def test_the_merge_key_is_hidden_also_before_there_is_one(self):
        state = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, state, True)
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}), mock.patch.object(sandbox, "kind", return_value="bwrap"):
            for signin in (False, True):
                argv = sandbox.wrap(["make"], ["/w"], signin=signin)
                d = os.path.realpath(sandbox.merge_key_dir())
                self.assertEqual(argv[argv.index(d) - 1], "--tmpfs")
            self.assertEqual(stat.S_IMODE(os.stat(d).st_mode), 0o700)

    def test_the_debs_own_bwrap_is_used_when_installed(self):
        with mock.patch.object(sandbox.os, "access", return_value=True):
            self.assertEqual(sandbox.bwrap(), "/usr/lib/practorum/bwrap")
            with mock.patch.object(sandbox, "kind", return_value="bwrap"):
                self.assertIn("/usr/lib/practorum/bwrap", sandbox.wrap(["make"], ["/w"]))
        with mock.patch.object(sandbox.os, "access", return_value=False):
            self.assertEqual(sandbox.bwrap(), "bwrap")

    def test_on_linux_only_the_agent_cli_may_save_its_sign_in_file(self):
        creds = os.path.realpath(Path.home() / ".claude/.credentials.json")
        with mock.patch.object(sandbox.sys, "platform", "linux"):
            self.assertIn(creds, sandbox._defaults(Path.home(), signin=True)[0])
            self.assertNotIn(creds, sandbox._defaults(Path.home())[0])

    def test_on_linux_only_the_agent_cli_may_reach_the_sign_ins(self):
        tmp = Path(tempfile.mkdtemp())
        claude, codex = str(tmp / "claude"), str(tmp / "codex")
        with mock.patch.dict(os.environ, {"CLAUDE_CONFIG_DIR": claude, "CODEX_HOME": codex}), mock.patch.object(sandbox, "kind", return_value="bwrap"):
            build, agent = sandbox.wrap(["make"], ["/w"]), sandbox.wrap(["claude"], ["/w"], signin=True)
        for p in (claude, codex):   # folders, not files: a sign-in is saved by a rename, which drops a file's mask
            self.assertEqual(build[build.index(os.path.realpath(p)) - 1], "--tmpfs")
            self.assertNotIn(("--tmpfs", os.path.realpath(p)), zip(agent, agent[1:]))
        shutil.rmtree(tmp)

    def test_on_linux_the_desktop_session_and_open_terminals_are_closed_to_every_command(self):
        tmp = Path(os.path.realpath(tempfile.mkdtemp()))
        self.addCleanup(shutil.rmtree, tmp, True)
        for n in ("session", "screens", ".cache/ibus", ".cache/at-spi"):
            (tmp / n).mkdir(parents=True)
        for n in ("key", ".Xauthority", ".serverauth.7", "bus"):
            (tmp / n).touch()
        env = {"HOME": str(tmp), "XDG_RUNTIME_DIR": str(tmp / "session"), "XAUTHORITY": str(tmp / "key"), "DISPLAY": ":0", "WAYLAND_DISPLAY": "wayland-0",
               "DBUS_SESSION_BUS_ADDRESS": f"unix:path={tmp}/bus", "TMUX": f"{tmp}/key,1,0", "TMUX_TMPDIR": str(tmp), "SCREENDIR": str(tmp / "screens")}
        run, real = f"/run/user/{os.getuid()}", os.path.isdir
        with mock.patch.dict(os.environ, env), mock.patch.object(sandbox, "kind", return_value="bwrap"), \
                mock.patch("os.path.isdir", side_effect=lambda p: p == "/run/user" or real(p)):
            for signin in (True, False):
                a = sandbox.wrap(["x"], ["/w"], signin=signin)
                for d in ("session", "screens", ".cache/ibus", ".cache/at-spi", f"tmux-{os.getuid()}"):
                    self.assertEqual(a[a.index(str(tmp / d)) - 1], "--tmpfs", d)
                for f in ("key", ".Xauthority", ".serverauth.7", "bus"):
                    self.assertEqual(a[a.index(str(tmp / f)) - 2:][:2], ["--ro-bind", "/dev/null"], f)
                i = a.index("/run/user")
                self.assertEqual(a[i - 1:i + 6], ["--tmpfs", "/run/user", "--dir", run, "--setenv", "XDG_RUNTIME_DIR", run])
                self.assertEqual({a[i + 1] for i, x in enumerate(a) if x == "--unsetenv"}, {*sandbox._DESKTOP, *sandbox._TERMINAL})
                self.assertNotIn("--unshare-net", a)
            # a session folder that holds what the command needs stays, and the bus in it is closed by its own name
            with mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": str(tmp)}):
                a = sandbox.wrap(["x"], [tmp / "tree"])
            self.assertNotIn(["--tmpfs", str(tmp)], [a[i:i + 2] for i in range(len(a))])
            self.assertIn(str(tmp / "bus"), a)
            # also when it is the writable folder itself, with a "/" at its end or no Wayland name
            for folder, screen in ((f"{tmp}/session/", "wayland-0"), (f"{tmp}/session", "")):
                with mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": folder, "WAYLAND_DISPLAY": screen}):
                    a = sandbox.wrap(["x"], [tmp / "session"])
                self.assertFalse([a[i:i + 2] for i in range(len(a)) if a[i] == "--tmpfs" and a[i + 1].rstrip("/") == f"{tmp}/session"], (folder, screen))

    def test_the_kernel_rule_goes_before_bwrap_where_the_kernel_has_it(self):
        with mock.patch.object(sandbox, "kind", return_value="bwrap"):
            for has in (True, False):
                with mock.patch.object(sandbox, "scoped", return_value=has):
                    a = sandbox.wrap(["make"], ["/w"])
                self.assertEqual(a[:a.index(sandbox.bwrap())], sandbox._scope() if has else [])
        for ran, has in ((0, True), (1, False)):
            sandbox.scoped.cache_clear()
            with mock.patch.object(sandbox.sys, "platform", "linux"), \
                    mock.patch.object(sandbox.subprocess, "run", return_value=subprocess.CompletedProcess([], ran)):
                self.assertEqual(sandbox.scoped(), has)
        sandbox.scoped.cache_clear()

    def test_what_this_linux_cannot_close_is_named(self):
        names = b"Num RefCount\n0: 2 0 10000 1 1 5 @/tmp/.X11-unix/X0\n0: 2 0 10000 1 1 6 @/tmp/dbus-abc\n0: 2 0 10000 1 1 7 /run/x\n"
        both = ["the windows on your screen (X11)", "the bus of your desktop session"]
        for has, kind, address, want in ((False, "bwrap", "", both), (True, "bwrap", "", []), (True, "bwrap", "tcp:host=h,port=1", both[1:]), (False, "", "", [])):
            with mock.patch.object(sandbox, "scoped", return_value=has), mock.patch.object(sandbox, "kind", return_value=kind), \
                    mock.patch.object(sandbox.Path, "read_bytes", return_value=names), mock.patch.dict(os.environ, {"DBUS_SESSION_BUS_ADDRESS": address}):
                self.assertEqual(sandbox.open_doors(), want)

    def test_in_wsl_a_build_sees_no_windows_drive_and_cannot_start_windows_programs(self):
        with mock.patch.object(sandbox, "kind", return_value="bwrap"), mock.patch.object(sandbox, "wsl", return_value=True):
            argv = sandbox.wrap(["make"], ["/mnt/c/proj"])
        mnt, proj = argv.index("/mnt"), argv.index("/mnt/c/proj")
        self.assertEqual(argv[mnt - 1], "--tmpfs")
        self.assertLess(mnt, proj, "the project is bound back after /mnt is hidden")
        self.assertEqual(argv[argv.index("/init") - 2:argv.index("/init")], ["--ro-bind", "/dev/null"])
        self.assertEqual(argv[argv.index("WSL_INTEROP") - 1], "--unsetenv")
        with mock.patch.object(sandbox, "kind", return_value="bwrap"), mock.patch.object(sandbox, "wsl", return_value=False):
            self.assertNotIn("/init", sandbox.wrap(["make"], ["/w"]))

    def test_windows_drives_are_found_wherever_wsl_mounts_them(self):
        f = Path(tempfile.mkdtemp()) / "mountinfo"
        f.write_bytes(("36 25 0:31 / /mnt/c rw - 9p drvfs rw,aname=drvfs\n"
                     "37 25 0:32 / /win/my\\040d rw - 9p drvfs rw\n"
                     "38 25 0:33 / /usr/lib/wsl/drivers ro - 9p drivers ro\n"
                     "39 25 0:34 / /old rw - drvfs C: rw\n"
                     "40 25 0:35 / /mnt/\xc5\xbe rw - 9p d rw,aname=drvfs;path=D:\\,uid=1000\n"
                     "41 25 0:36 / /mnt/e rw - virtiofs drvfsaE rw\n").encode("latin-1"))   # raw bytes, as the kernel writes
        self.assertEqual(sandbox.windows_drives(str(f)), ["/mnt/c", "/win/my d", "/old", "/mnt/\u017e", "/mnt/e"])
        self.assertEqual(sandbox.windows_drives(str(f.with_name("none"))), [])
        shutil.rmtree(f.parent)

    def test_a_bwrap_that_cannot_make_its_namespace_is_no_sandbox(self):
        sandbox.bwrap_works.cache_clear()
        try:
            with mock.patch.object(sandbox.sys, "platform", "linux"), \
                    mock.patch.object(sandbox.subprocess, "run", return_value=subprocess.CompletedProcess([], 1)):
                self.assertEqual(sandbox.kind(), "")
        finally:
            sandbox.bwrap_works.cache_clear()
