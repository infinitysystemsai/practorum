"""Linux: what a sandboxed command reaches of the user's desktop session and open terminals (nothing), and what it must still be able to
do. The session is the test's own: its screens, its buses, its terminals and, for the rest, sockets that stand in for them."""
import contextlib
import functools
import http.server
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import gitutil, runsecrets, sandbox
from tests.test_sandbox import SWAPS

TOOLS = ("Xvfb", "xvfb-run", "xauth", "xset", "dbus-daemon", "dbus-run-session", "dbus-send", "tmux")
RUN = f"/run/user/{os.getuid()}"
CONNECT = "import socket, sys; socket.socket(socket.AF_UNIX).connect(sys.argv[1])"
# does each thing it is given, (arguments, environment), and prints which of them worked; then what it sees of the session
TRY = """import json, os, subprocess, sys
did = {n: subprocess.run(a, env={**os.environ, **e}, capture_output=True, timeout=20).returncode == 0 for n, (a, e) in json.loads(sys.argv[1]).items()}
print(json.dumps([did, {k: os.environ[k] for k in os.environ}, os.listdir(os.environ.get("XDG_RUNTIME_DIR", "/nowhere")) if "XDG_RUNTIME_DIR" in os.environ else []]))"""
ASK_BUS = ["dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.DBus", "/", "org.freedesktop.DBus.ListNames"]


@unittest.skipUnless(sandbox.kind() == "bwrap", "needs Linux with bwrap")
class LinuxClosedTest(unittest.TestCase):
    def setUp(self):
        self.work = Path(self.enterContext(tempfile.TemporaryDirectory(dir=Path.home(), prefix=".t-"))).resolve()

    def sandboxed(self, argv, signin) -> subprocess.CompletedProcess:
        return subprocess.run(sandbox.wrap(argv, [self.work], signin=signin), cwd=self.work, capture_output=True, text=True, timeout=60)

    def test_the_key_of_merge_records_cannot_be_read_or_replaced(self):
        state = self.work.with_name(self.work.name + "-state")
        self.addCleanup(shutil.rmtree, state)
        with mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            d = sandbox.merge_key_dir()
            d.mkdir(parents=True)
            (d / "key").write_text("the key")
            for signin in (True, False):
                r = self.sandboxed(["/bin/sh", "-c", 'cat "$1/key"; echo mine > "$1/key"; mv "$1" "$1-2"; echo ran', "sh", str(d)], signin)
                self.assertEqual(r.stdout, "ran\n", r.stderr)
                self.assertEqual((d / "key").read_text(), "the key")

    @unittest.skipUnless(os.path.exists("/usr/lib/practorum/bwrap"), "needs the bwrap of the .deb and its AppArmor profile")
    def test_a_command_has_no_capability_also_in_a_namespace_of_its_own(self):
        mine = Path("/proc/self/attr/current").read_text()
        for signin in (True, False):
            said = self.sandboxed(["cat", "/proc/self/attr/current"], signin).stdout
            self.assertIn("practorum-sandboxed", said, mine)
            r = self.sandboxed(["unshare", "--user", "--map-root-user", "--mount", "mount", "-t", "tmpfs", "none", "/mnt"], signin)
            self.assertNotEqual(r.returncode, 0, "it mounted")

    @unittest.skipUnless(sandbox.wsl(), "needs WSL")
    def test_no_windows_program_starts_from_the_sandbox(self):
        there = shutil.which("cmd.exe") or "/mnt/c/Windows/System32/cmd.exe"
        own = self.work / "own.exe"   # a copy in its own folder: what stops it is the way to Windows, not a missing file
        shutil.copyfile(there, own)
        own.chmod(0o755)
        say = [str(own), "/c", "echo out"]
        self.assertIn("out", subprocess.run(say, cwd=self.work, capture_output=True, text=True, timeout=60).stdout, "it starts outside")
        for signin in (True, False):
            for argv in (say, [there, "/c", "echo out"], ["/init", str(own), "/c", "echo out"]):
                r = subprocess.run(sandbox.wrap(["/bin/sh", "-c", '"$@"; echo ran', "sh", *argv], [self.work], signin=signin), cwd=self.work,
                                   capture_output=True, text=True, timeout=60)
                self.assertEqual(r.stdout, "ran\n", (argv, r.stderr))


@unittest.skipUnless(sandbox.kind() == "bwrap" and all(map(shutil.which, TOOLS)), "needs Linux with bwrap, an X server, a bus and tmux")
class LinuxSessionTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory(dir="/tmp", prefix="t-"))).resolve()
        self.work, self.home = self.root / "work", self.root / "home"
        self.work.mkdir()
        self.home.mkdir()
        self.enterContext(mock.patch.dict(os.environ, {"HOME": str(self.home)}))
        for n in ("CLAUDE_CONFIG_DIR", "CODEX_HOME", *sandbox._DESKTOP, *sandbox._TERMINAL, "TMUX_TMPDIR", "SCREENDIR"):
            os.environ.pop(n, None)

    def start(self, argv, **kw) -> subprocess.Popen:
        p = subprocess.Popen(argv, stderr=subprocess.DEVNULL, **kw)
        self.addCleanup(lambda: (p.terminate(), p.wait(), p.stdout and p.stdout.close()))
        return p

    def screen(self, *more) -> str:
        r, w = os.pipe()
        self.start(["Xvfb", "-displayfd", str(w), "-nolisten", "tcp", *more], pass_fds=(w,), stdout=subprocess.DEVNULL)
        os.close(w)
        with open(r) as f:
            return ":" + f.readline().strip()

    def bus(self, address: str) -> str:
        p = self.start(["dbus-daemon", "--session", "--nofork", "--print-address", f"--address={address}"], stdout=subprocess.PIPE, text=True)
        return p.stdout.readline().strip()

    def stand_in(self, path) -> list:
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        s = socket.socket(socket.AF_UNIX)
        self.addCleanup(lambda: (s.close(), os.unlink(path)))
        s.bind(str(path))
        s.listen()
        return [[sys.executable, "-c", CONNECT, str(path)], {}]

    def sandboxed(self, argv, signin=False, **kw) -> subprocess.CompletedProcess:
        return subprocess.run(sandbox.wrap(argv, [self.work], signin=signin), cwd=self.work, capture_output=True, text=True, timeout=120, **kw)

    def session(self) -> tuple[dict, set]:
        """(every way into the session, those that only a newer kernel closes)."""
        doors, env = {}, os.environ
        with_key, let_in = self.root / "server.key", self.screen("-ac")
        subprocess.run(["xauth", "-f", with_key, "add", ":0", ".", "0123456789abcdef" * 2], check=True, capture_output=True)
        closed = self.screen("-auth", str(with_key))
        doors["a screen every program may use"] = ["xset", "q"], {"DISPLAY": let_in}
        env.update(DISPLAY=closed, XAUTHORITY=str(self.root / "given/key"), XDG_RUNTIME_DIR=RUN, WAYLAND_DISPLAY="wayland-test")
        keys = [env["XAUTHORITY"], self.home / ".Xauthority", self.home / ".serverauth.1", f"/tmp/xauth_{self.root.name}", f"/tmp/.gdm{self.root.name}"]
        for k in map(Path, keys):
            k.parent.mkdir(exist_ok=True)
            self.addCleanup(k.unlink, True)
            subprocess.run(["xauth", "-f", k, "add", closed, ".", "0123456789abcdef" * 2], check=True, capture_output=True)
            doors[f"a screen, with the key in {k.name}"] = ["xset", "q"], {"DISPLAY": closed, "XAUTHORITY": str(k)}
            doors[f"the key in {k.name}"] = ["test", "-s", str(k)], {}
        env["DBUS_SESSION_BUS_ADDRESS"] = self.bus(f"unix:path={self.root}/bus")
        doors["the session bus"] = ASK_BUS, {"DBUS_SESSION_BUS_ADDRESS": env["DBUS_SESSION_BUS_ADDRESS"]}
        doors["a bus in the temp folder"] = ASK_BUS, {"DBUS_SESSION_BUS_ADDRESS": self.bus(f"unix:path=/tmp/dbus-{self.root.name}")}
        doors["a bus with no file"] = ASK_BUS, {"DBUS_SESSION_BUS_ADDRESS": self.bus(f"unix:abstract=/tmp/dbus-{self.root.name}")}
        for name in (".cache/at-spi/bus", ".cache/ibus/dbus-1", ".screen/1.test"):
            doors[name] = self.stand_in(self.home / name)
        if os.path.isdir(RUN):
            for name in ("bus-test", "wayland-test", "keyring-test"):
                doors[name] = self.stand_in(f"{RUN}/{name}")
        env.update(SCREENDIR=str(self.root / "screens"), TMUX_TMPDIR=str(self.root))
        doors["screen"] = self.stand_in(self.root / "screens/1.test")
        env.update(SSH_AUTH_SOCK=f"{self.root}/ssh/agent.1", DOCKER_HOST=f"unix://{self.root}/docker.sock")
        self.addCleanup(env.pop, "DOCKER_HOST", None)
        doors["the ssh agent"] = self.stand_in(env["SSH_AUTH_SOCK"])
        doors["docker"] = self.stand_in(self.root / "docker.sock")
        if os.path.exists("/run/dbus/system_bus_socket"):
            doors["the system bus"] = [[sys.executable, "-c", CONNECT, "/run/dbus/system_bus_socket"], {}]
        for where in (str(self.root), "/tmp"):
            mine = ["tmux", "-L", self.root.name]
            subprocess.run([*mine, "-f", "/dev/null", "new-session", "-d", "sleep 600"], env={**env, "TMUX_TMPDIR": where}, check=True, capture_output=True)
            self.addCleanup(subprocess.run, [*mine, "kill-server"], env={**env, "TMUX_TMPDIR": where}, capture_output=True)
            doors[f"tmux in {where}"] = ["tmux", "-S", f"{where}/tmux-{os.getuid()}/{self.root.name}", "list-sessions"], {}
        return doors, {"a screen every program may use", "a bus with no file"}

    def test_every_door_is_open_outside_and_closed_in_the_sandbox(self):
        doors, newer = self.session()
        ask = [sys.executable, "-c", TRY, json.dumps(doors)]
        did = json.loads(subprocess.run(ask, capture_output=True, text=True, check=True).stdout)[0]
        self.assertEqual([n for n, ok in did.items() if not ok], [], "the test's own session works")
        for signin in (True, False):
            for hiding in ([], ["PAY_KEY"]):   # a run with a hidden secret has a temp folder of its own
                with self.subTest(signin=signin, hiding=hiding), mock.patch.object(runsecrets, "HIDING", hiding):
                    r = self.sandboxed(ask, signin)
                    self.assertEqual(r.returncode, 0, r.stderr)
                    did, env, files = json.loads(r.stdout)
                    self.assertEqual({n for n, ok in did.items() if ok}, set() if sandbox.scoped() else newer)
                    self.assertEqual([n for n in (*sandbox._DESKTOP, *sandbox._TERMINAL) if n in env], [])
                    self.assertEqual(files, [])
        self.assertEqual(len(sandbox.open_doors()), 0 if sandbox.scoped() else 2, "what stays open is told")

    def test_docker_is_open_where_the_user_says_so(self):
        docker = self.stand_in(self.root / "docker.sock")[0]
        with mock.patch.dict(os.environ, {"DOCKER_HOST": f"unix://{self.root}/docker.sock"}):
            for allowed in (False, True):
                with mock.patch.object(sandbox, "settings", return_value={**sandbox.settings(), "docker": allowed}):
                    self.assertEqual(self.sandboxed(docker).returncode == 0, allowed)

    def test_a_terminal_opened_while_a_command_runs_is_closed_to_it(self):
        path = f"{self.root}/tmux-{os.getuid()}/later"
        with mock.patch.dict(os.environ, {"TMUX_TMPDIR": str(self.root)}):
            argv = sandbox.wrap(["/bin/sh", "-c", 'echo up; read x; test -e "$1"', "sh", path], [self.work])
        p = self.start(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.assertEqual(p.stdout.readline(), "up\n")
        self.stand_in(path)
        p.stdin.write("go\n")
        p.stdin.close()
        self.assertEqual(p.wait(20), 1)

    def test_a_link_left_in_the_temp_folder_closes_no_other_place(self):
        (self.work / "kept").write_text("kept")
        for n in ("xauth_link", ".gdm_link"):
            f = Path("/tmp", n + self.root.name)
            f.symlink_to(self.work / "kept")
            self.addCleanup(f.unlink)
        self.assertEqual(self.sandboxed(["cat", "kept"]).stdout, "kept")

    @unittest.skipUnless(os.environ.get("CI"), "says what the test machines have")
    def test_the_kernel_rule_is_used_from_linux_6_12(self):
        self.assertEqual(sandbox.scoped(), tuple(map(int, os.uname().release.split(".")[:2])) >= (6, 12))
        self.assertTrue(os.path.isdir(RUN), "the session folder is there to be closed")

    def test_what_a_command_needs_still_works(self):
        own = "import socket; s = socket.socket(socket.AF_UNIX); s.bind(chr(0) + 'own'); s.listen(); socket.socket(socket.AF_UNIX).connect(chr(0) + 'own')"
        bus = ["dbus-run-session", "--", *ASK_BUS]
        # the bus of newer systems asks AppArmor in a way that no read-only tree allows, so with bwrap alone too
        plain = subprocess.run([sandbox.bwrap(), "--ro-bind", "/", "/", "--dev-bind", "/dev", "/dev", "--bind", "/tmp", "/tmp", "--", *bus], capture_output=True)
        for signin in (True, False):
            for argv in (["xvfb-run", "-a", "xset", "q"], *([bus] if plain.returncode == 0 else []), [sys.executable, "-c", own],
                         ["/bin/sh", "-c", "tmux -f /dev/null new-session -d 'sleep 20' && tmux list-sessions && tmux kill-server"]):
                with self.subTest(argv=argv[0], signin=signin):
                    r = self.sandboxed(argv, signin)
                    self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertEqual(self.sandboxed(["/bin/sh", "-c", "exit 7"], signin).returncode, 7)
            said = self.sandboxed(["grep", "SigIgn", "/proc/self/status"], signin).stdout
            self.assertFalse(int(said.split()[1], 16) & (1 << signal.SIGPIPE - 1 | 1 << signal.SIGXFSZ - 1), "a pipe that closes still ends a program")

    def test_without_a_screen_a_bus_or_the_kernel_rule_a_command_runs(self):
        for rule in (sandbox.scoped(), False):
            with mock.patch.object(sandbox, "scoped", return_value=rule), mock.patch.dict(os.environ):
                os.environ.pop("XDG_RUNTIME_DIR", None)
                r = self.sandboxed(["echo", "up"], True)
                self.assertEqual((r.returncode, r.stdout), (0, "up\n"), r.stderr)

    def test_the_agent_cli_saves_its_sign_in(self):
        f = self.home / ".claude/.credentials.json"
        f.parent.mkdir()
        f.write_text("old")
        self.assertEqual(self.sandboxed(["/bin/sh", "-c", f"cat {f} && printf new > {f}"], True).stdout, "old")
        self.assertEqual(f.read_text(), "new")
        self.assertNotEqual(self.sandboxed(["cat", str(f)]).returncode, 0, "a check does not see it")

    def test_local_ports_work_both_ways_and_git_brings_a_token(self):
        repo = self.root / "served/r.git"
        seed = self.root / "seed"
        for a in (["init", "-q", "-b", "main", str(seed)], ["-C", str(seed), "-c", "user.name=t", "-c", "user.email=t@example.test", "commit", "-q", "--allow-empty", "-m", "first"],
                  ["clone", "-q", "--bare", str(seed), str(repo)], ["-C", str(repo), "update-server-info"]):
            subprocess.run(["git", *a], check=True, capture_output=True)

        class Asked(http.server.SimpleHTTPRequestHandler):
            def do_GET(self):
                if self.headers.get("Authorization") != "Basic dXNlcjp0ZXN0":   # user:test
                    self.send_response(401)
                    self.send_header("WWW-Authenticate", 'Basic realm="t"')
                    return self.end_headers()
                super().do_GET()

            def log_message(self, *_):
                pass
        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Asked, directory=str(repo.parent)))
        self.addCleanup(srv.server_close)
        self.addCleanup(srv.shutdown)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        for signin in (True, False):
            r = self.sandboxed(["git", "ls-remote", f"http://user:test@127.0.0.1:{srv.server_port}/r.git"], signin, env={**os.environ, "GIT_TERMINAL_PROMPT": "0"})
            self.assertIn("refs/heads/main", r.stdout, r.stderr)
            with socket.create_server(("127.0.0.1", 0)) as s:
                port = s.getsockname()[1]
            self.start(sandbox.wrap([sys.executable, "-m", "http.server", str(port), "--bind", "127.0.0.1"], [self.work], signin=signin), cwd=self.work, stdout=subprocess.DEVNULL)
            end = time.monotonic() + 20
            up = False
            while not up and time.monotonic() < end:
                with contextlib.suppress(OSError):
                    socket.create_connection(("127.0.0.1", port), 1).close()
                    up = True
                time.sleep(0.05)
            self.assertTrue(up, "a server started inside is reached from outside")


@unittest.skipUnless(sandbox.kind() == "bwrap", "needs Linux with bwrap")
class LinuxFoldersTest(unittest.TestCase):
    """The folders a command may write, and those above them, stay where they are: a later command is given them by path."""
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parent, prefix=".sbx-"))).resolve()
        self.home, self.victim, state = self.root / "home", self.root / "victim", self.root / "state"
        self.run = self.home / "work/runs/one"
        self.tree = self.run / "tree"
        self.by = self.home / "work/by"   # on the same mount: a move to another one is a copy
        for d in (self.tree, self.by, self.home / ".cache", self.victim, state):
            d.mkdir(parents=True)
        self.enterContext(mock.patch.dict(os.environ, {"HOME": str(self.home), "PRACTORUM_STATE": str(state)}))
        (state / "sandbox.json").write_text(json.dumps({"writable": [str(self.home / "work")]}))

    def swaps(self, place, *before) -> list:
        r = subprocess.run(sandbox.wrap([*before, sys.executable, "-c", SWAPS, str(place), str(self.victim), str(self.by)], [self.tree]),
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        shutil.rmtree(self.by)
        self.by.mkdir()
        return json.loads(r.stdout)

    def places(self):
        return self.tree, self.run, self.run.parent, self.home / "work"

    def test_no_command_can_replace_a_folder_it_may_write_or_one_above_it(self):
        for place in self.places():
            with self.subTest(place=place.name):
                self.assertEqual(self.swaps(place), [])
        self.assertTrue(self.tree.is_dir() and not any(p.is_symlink() for p in self.places()))

    def test_nor_from_a_namespace_of_its_own(self):
        own = ["unshare", "--user", "--map-root-user", "--mount", "sh", "-c", 'umount -l "$0" 2>/dev/null; exec "$@"', str(self.tree)]
        if subprocess.run(sandbox.wrap([*own[:4], "true"], [self.tree]), capture_output=True).returncode:
            self.skipTest("this system gives a command no namespace of its own")
        for place in self.places():
            with self.subTest(place=place.name):
                self.assertEqual(self.swaps(place, *own), [])

    def test_nor_above_a_folder_in_tmp_when_a_run_has_a_tmp_of_its_own(self):
        top = Path(self.enterContext(tempfile.TemporaryDirectory(dir="/tmp", prefix="t-"))).resolve()
        tree = top / "deep/tree"
        tree.mkdir(parents=True)
        (top / "of-another-program").write_text("x")
        with mock.patch.object(runsecrets, "HIDING", {"KEY"}):
            run = lambda *a: subprocess.run(sandbox.wrap([*a], [tree]), capture_output=True, text=True, timeout=60)   # noqa: E731
            for place in (tree, tree.parent, top):
                with self.subTest(place=place.name):
                    r = run(sys.executable, "-c", SWAPS, str(place), str(self.victim), "/tmp")
                    self.assertEqual((r.returncode, r.stdout.strip()), (0, "[]"), r.stderr)
            self.assertNotIn("of-another-program", run("ls", "-A", str(top)).stdout, "what else is there stays away")
            r = run("sh", "-c", f"echo x > '{tree}/f' && echo y > /tmp/kept")
            self.assertEqual((r.returncode, (tree / "f").read_text()), (0, "x\n"), r.stderr)
            self.assertEqual(run("cat", "/tmp/kept").stdout, "y\n")
            # a command with no folder in /tmp leaves a link where the next one's folder will be
            own = Path(sandbox.run_temp()) / top.name
            shutil.rmtree(own, ignore_errors=True)
            subprocess.run(sandbox.wrap(["ln", "-s", f"/oldroot{self.victim}", f"/tmp/{top.name}"], [self.tree]), check=True, timeout=60)
            self.addCleanup(own.unlink)
            for root in (tree, top):
                with self.assertRaises(gitutil.Moved):
                    sandbox.wrap(["true"], [root])
        self.assertEqual(list(self.victim.iterdir()), [])

    def test_no_mount_in_a_tmp_of_the_runs_own_follows_a_link_a_command_left_there(self):
        state = Path(self.enterContext(tempfile.TemporaryDirectory(dir="/tmp", prefix="t-"))).resolve()
        with mock.patch.object(runsecrets, "HIDING", {"KEY"}), mock.patch.dict(os.environ, {"PRACTORUM_STATE": str(state)}):
            run = lambda *a: subprocess.run(sandbox.wrap([*a], [self.tree]), capture_output=True, text=True, timeout=60)   # noqa: E731
            own = Path(sandbox.run_temp()) / state.name   # the places of the keys and recordings that are closed
            self.assertEqual(run("true").returncode, 0)
            shutil.rmtree(own, ignore_errors=True)
            own.symlink_to(f"/oldroot{self.victim}")
            self.addCleanup(own.unlink)
            with self.assertRaises(gitutil.Moved):
                run("true")
        self.assertEqual(list(self.victim.iterdir()), [])

    def test_a_default_folder_that_is_not_there_is_not_made_by_a_command(self):
        self.assertEqual(self.swaps(self.home / ".npm"), [])
        self.assertFalse(os.path.lexists(self.home / ".npm"))

    def test_a_command_cannot_plant_files_in_the_shared_caches_but_writes_its_own(self):
        # what is in them runs later, outside (a shell start file in ~/.cache, an npx package, an unpacked crate). Two-sided
        shared = [self.home / d for d in (".cache", ".npm", ".cargo/registry", ".cargo/git")]
        for d in shared:
            d.mkdir(parents=True, exist_ok=True)
        script = "; ".join(f"echo x > '{d}/planted'" for d in shared)
        names = [*sandbox.CACHE_VARS, "TMPDIR"]
        own = 'for v in ' + " ".join(f'"${n}"' for n in names) + '; do mkdir -p "$v" && echo x > "$v/f" || exit 1; done'
        for hiding in (set(), {"KEY"}):   # in a run with a hidden secret /tmp is the run's own
            with self.subTest(hiding=bool(hiding)), mock.patch.object(runsecrets, "HIDING", hiding):
                subprocess.run(sandbox.wrap(["sh", "-c", script], [self.tree]), capture_output=True, timeout=60)
                self.assertEqual([d for d in shared if (d / "planted").exists()], [])
                r = subprocess.run(sandbox.wrap(["sh", "-c", own], [self.tree]), capture_output=True, text=True, timeout=60)
                self.assertEqual(r.returncode, 0, r.stderr)
        subprocess.run(["sh", "-c", script], check=True)   # outside it does: so the test asks something
        self.assertEqual([d for d in shared if not (d / "planted").exists()], [])

    def test_the_folder_itself_takes_what_tools_do_to_it(self):
        sh = f"cd '{self.tree}' && mkdir -p src/sub && echo x > src/sub/f && touch . && chmod 750 . && tar -C src -cf s.tar . && tar -xpf s.tar && cp -a src/. . && mv sub other && rm -r other"
        r = subprocess.run(sandbox.wrap(["sh", "-c", sh], [self.tree]), capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)


if __name__ == "__main__":
    unittest.main()
