"""Run secrets hidden from the agent (gateway.hide, the proxy in sandbox.py, runsecrets.py): made-up keys, a pretend service with
TLS on this computer, reached as a made-up host name through a pretend company proxy."""
import base64
import http.client
import json
import os
import shlex
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from practorum import connectors, gateway, runsecrets, sandbox
from practorum.engine.cli_agent import CLAUDE_CODE, CODEX, CliAgentEngine
from practorum.gateway import Refused
from practorum.sandbox import _Proxy, _Tunnel
from tests.test_gateway import KEY, Service, certificate, head_of
from tests.test_hardening import _init_repo
from tests.test_hidden_keys import CANARY, FIND, ROOT

HOST, OTHER = "api.secret.test", "plain.test"
ENTRY = {"hosts": [HOST], "header": "Authorization"}


class Company(_Proxy):
    """A company's proxy that knows the made-up hosts: {"host:port": port here}; `asked` keeps what it was asked for."""
    def __init__(self, hosts: dict):
        self.asked = []
        company = self

        class Handler(_Tunnel):
            def _handle(self, c):
                target = head_of(c).split()[1].decode()
                company.asked.append(target)
                if target not in hosts:
                    return c.sendall(b"HTTP/1.1 403 Forbidden\r\n\r\n")
                with socket.create_connection(("127.0.0.1", hosts[target])) as up:
                    c.sendall(b"HTTP/1.1 200 OK\r\n\r\n")
                    pump(c, up)
        super().__init__(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server_address[1]}"
        threading.Thread(target=self.serve_forever, args=(0.02,), daemon=True).start()


def pump(a, b):
    def one(x, y):
        try:
            while data := x.recv(65536):
                y.sendall(data)
            y.shutdown(socket.SHUT_WR)
        except OSError:
            pass
    t = threading.Thread(target=one, args=(a, b), daemon=True)
    t.start()
    one(b, a)
    t.join(5)


@unittest.skipUnless(shutil.which("openssl"), "needs openssl")
class World(unittest.TestCase):
    """Two services, `HOST` with the hidden secret and `OTHER` without one, behind a company's proxy."""
    key = KEY

    def setUp(self):
        self.root = Path(tempfile.mkdtemp(dir=Path(__file__).parent, prefix=".sbx-hidden-")).resolve()   # no temp folder: those stay writable
        self.addCleanup(shutil.rmtree, self.root, True)
        self.state = self.root / "state"
        self.state.mkdir()
        self.real, self.other = self.service(HOST), self.service(OTHER)
        self.company = Company({f"{HOST}:443": self.real.server_address[1], f"{OTHER}:443": self.other.server_address[1],
                                f"{HOST}:8443": self.other.server_address[1]})
        self.stop(self.company)
        roots = self.root / "company-roots.pem"
        roots.write_bytes(b"".join((self.root / f"{h}.pem.crt").read_bytes() for h in (HOST, OTHER)))
        env = {k: v for k, v in os.environ.items() if "proxy" not in k.lower() and k not in gateway._CA_VARS}
        for p in (mock.patch.dict(os.environ, {**env, "PRACTORUM_STATE": str(self.state), "HTTPS_PROXY": self.company.url,
                                               "SSL_CERT_FILE": str(roots)}, clear=True),
                  mock.patch.object(gateway, "opening", None), mock.patch.object(gateway, "_keys", {}), mock.patch.object(sandbox, "_proxies", {}),
                  mock.patch.object(runsecrets, "HIDING", []), mock.patch.object(runsecrets, "LEFT_OUT", []), mock.patch.object(runsecrets, "VALUES", set())):
            p.start()
            self.addCleanup(p.stop)

    def stop(self, server):
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)

    def service(self, host) -> Service:
        s = Service(self.key)
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(certificate(str(self.root), host))
        s.socket = ctx.wrap_socket(s.socket, server_side=True)
        s.handle_error = lambda *a: None
        self.stop(s)
        return s

    def hide(self, **entry):
        (self.state / "run-secrets.json").write_text(json.dumps({"secrets": [
            {"name": "PAY_KEY", "kinds": ["build", "qa"], "repos": ["*"], "hidden": {**ENTRY, **entry}}]}))
        runsecrets.apply("build", self.root, get_hidden=lambda n: self.key)
        self.assertEqual(runsecrets.LEFT_OUT, [])
        self.opening = gateway.opening
        self.place = self.opening.placeholders["PAY_KEY"]

    def tunnel(self, host=HOST, port=443, trust=None, proxy=None) -> ssl.SSLSocket:
        """What a tool does: CONNECT to our proxy, then TLS with the certificates it was told to trust."""
        c = socket.create_connection(("127.0.0.1", proxy or sandbox.proxy_port([], True)), timeout=20)
        self.addCleanup(c.close)
        c.sendall(f"CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n".encode())
        said = head_of(c)
        if b" 200 " not in said:
            raise ConnectionRefusedError(said.decode())
        t = ssl.create_default_context(cafile=trust or self.opening.file).wrap_socket(c, server_hostname=host)
        self.addCleanup(t.close)
        return t

    def ask(self, path="/", headers=None, body=None, host=HOST, **kw):
        c = http.client.HTTPConnection(host, 443, timeout=20)
        c.sock = self.tunnel(host, **kw)
        c.request("POST" if body is not None else "GET", path, body, {"Host": host, **({"Authorization": f"Bearer {self.place}"} if headers is None else headers)})
        r = c.getresponse()
        return r.status, r.read().decode(), r


class ProxyTest(World):
    def test_the_service_gets_the_key_and_the_tool_only_ever_had_the_placeholder(self):
        self.hide()
        status, text, r = self.ask("/echo")
        self.assertEqual((status, text), (200, f"you sent Bearer {self.place} s"), "the answer repeats the placeholder, not the key")
        self.assertEqual((r.headers["X-Said"], r.headers["Connection"]), (f"Bearer {self.place}", "close"))
        self.assertEqual(self.real.asked[0]["headers"]["Authorization"], f"Bearer {KEY}")
        self.assertEqual(self.company.asked, [f"{HOST}:443"], "out through the user's own proxy")
        self.assertEqual((len(self.place), self.place[:8]), (len(KEY), "sk_test_"))
        self.assertEqual(self.opening.used(), [{"event": "hidden_secret", "name": "PAY_KEY", "host": HOST, "status": "used", "times": 1}])

    def test_rule_1_only_the_exact_host_and_port_is_opened_and_another_gets_only_the_placeholder(self):
        self.hide()
        with self.assertRaises(ssl.SSLCertVerificationError):
            self.tunnel(OTHER, trust=self.only_ours())
        self.assertEqual(self.ask(host=OTHER)[0], 401)
        self.assertEqual(self.other.asked[0]["headers"]["Authorization"], f"Bearer {self.place}")
        with self.assertRaises(ssl.SSLCertVerificationError):   # the same host on another port is another service
            self.tunnel(HOST, 8443, trust=self.only_ours())
        for host in (f"{HOST}.", f"x.{HOST}", "secret.test"):
            self.assertNotIn(f"{host}:443", self.opening.hosts)
        self.assertEqual(self.real.asked, [])

    def only_ours(self) -> str:
        f = self.root / "ours.pem"
        f.write_text("-----BEGIN" + Path(self.opening.file).read_text().rsplit("-----BEGIN", 1)[1])
        return str(f)

    def test_rule_2_a_service_with_a_wrong_certificate_gets_nothing(self):
        (self.root / "company-roots.pem").write_text("")
        with mock.patch.dict(os.environ, {"SSL_CERT_FILE": ""}):
            self.hide()
            status, text, _ = self.ask()
        self.assertEqual((status, self.real.asked), (502, []))
        self.assertIn("not trusted", text)

    def test_rule_3_only_the_named_header_is_swapped_also_inside_basic_never_the_address_or_the_body(self):
        self.hide()
        basic = "Basic " + base64.b64encode(f"user:{self.place}".encode()).decode()
        self.assertEqual(self.ask(f"/a?key={self.place}", {"Authorization": basic, "X-Api-Key": self.place}, body=self.place)[0], 401)
        got = self.real.asked[0]
        self.assertEqual(base64.b64decode(got["headers"]["Authorization"][6:]).decode(), f"user:{KEY}")
        self.assertEqual((got["path"], got["headers"]["X-Api-Key"], got["body"].decode()), (f"/a?key={self.place}", self.place, self.place))

    def test_rule_4_the_request_must_name_the_host_of_its_tunnel_once(self):
        self.hide()
        auth = f"Authorization: Bearer {self.place}\r\n"
        for hosts, code in ((f"Host: {OTHER}\r\n", 421), ("", 421), (f"Host: {HOST}\r\nHost: {OTHER}\r\n", 421), (f"Host: {HOST}\r\n {OTHER}\r\n", 400),
                            (f"Host: {HOST}:8443\r\n", 421), (f"Host: {HOST}:443\r\n", 200)):
            t = self.tunnel()
            t.sendall(f"GET / HTTP/1.1\r\n{hosts}{auth}\r\n".encode())
            self.assertIn(f" {code} ".encode(), head_of(t).split(b"\r\n")[0], hosts)
        self.assertEqual(len(self.real.asked), 1)

    def test_rule_5_one_request_per_connection(self):
        self.hide()
        t = self.tunnel()
        one = f"GET / HTTP/1.1\r\nHost: {HOST}\r\nAuthorization: Bearer {self.place}\r\n\r\n".encode()
        t.sendall(one + one)
        got = b""
        while part := t.recv(65536):
            got += part
        self.assertEqual((got.count(b"HTTP/1.1 200"), len(self.real.asked)), (1, 1))
        self.assertIn(b"Connection: close", got)

    def test_rule_6_a_big_upload_and_a_streamed_answer_pass_at_once(self):
        self.hide()
        body = os.urandom(3 * 1024 * 1024)
        self.assertEqual(self.ask("/", body=body)[0], 200)
        self.assertEqual(self.real.asked[0]["body"], body)
        t = self.tunnel()
        t.sendall(f"GET /stream HTTP/1.1\r\nHost: {HOST}\r\nAuthorization: Bearer {self.place}\r\n\r\n".encode())
        got = b""
        while b"data: one" not in got:   # the rest comes only after this part arrived
            got += t.recv(65536)
        self.real.go.set()
        while part := t.recv(65536):
            got += part
        self.assertIn(b"data: last s", got)
        self.assertNotIn(KEY.encode(), got)

    def test_rule_7_a_compressed_answer_is_refused_and_the_service_is_asked_for_a_plain_one(self):
        self.hide()
        self.assertEqual(self.ask("/zip", {"Authorization": f"Bearer {self.place}", "Accept-Encoding": "gzip"})[0], 502)
        self.assertEqual(self.real.asked[0]["headers"]["Accept-Encoding"], "identity")

    def test_rule_8_only_http_1_1_is_spoken(self):
        self.hide()
        c = socket.create_connection(("127.0.0.1", sandbox.proxy_port([], True)), timeout=20)
        self.addCleanup(c.close)
        c.sendall(f"CONNECT {HOST}:443 HTTP/1.1\r\n\r\n".encode())
        head_of(c)
        ctx = ssl.create_default_context(cafile=self.opening.file)
        ctx.set_alpn_protocols(["h2", "http/1.1"])
        with ctx.wrap_socket(c, server_hostname=HOST) as t:
            self.assertEqual(t.selected_alpn_protocol(), "http/1.1")
            t.sendall(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n")
            self.assertIn(b" 400 ", head_of(t))

    def test_a_request_without_the_placeholder_passes_and_gets_no_key(self):
        self.hide()
        self.assertEqual(self.ask(headers={})[0], 401)
        self.assertNotIn("Authorization", self.real.asked[0]["headers"])
        self.assertEqual(self.opening.used(), [])

    def test_a_tool_that_refuses_the_certificate_gets_nothing_and_the_run_says_so_once(self):
        self.hide()
        records = []
        runsecrets.tell(records.append, True)
        for _ in range(2):
            with self.assertRaises(ssl.SSLCertVerificationError):
                self.tunnel(trust=str(self.root / "company-roots.pem"))
        end = time.monotonic() + 5
        while not records and time.monotonic() < end:
            time.sleep(0.02)
        time.sleep(0.1)
        self.assertEqual(records, [{"event": "hidden_secret", "name": "PAY_KEY", "host": HOST, "status": "refused"}])
        self.assertEqual((self.real.asked, self.company.asked), ([], []))

    def test_bytes_sent_before_the_answer_to_connect_are_refused(self):
        self.hide()
        with socket.create_connection(("127.0.0.1", sandbox.proxy_port([], True)), timeout=20) as c:
            c.sendall(f"CONNECT {HOST}:443 HTTP/1.1\r\n\r\nGET / HTTP/1.1\r\n".encode())
            self.assertIn(b" 400 ", head_of(c))

    def test_limited_opens_the_host_of_the_secret_and_lets_no_other_through(self):
        self.hide()
        (self.state / "sandbox.json").write_text(json.dumps({"network": "limited", "hosts": []}))
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            argv = sandbox.wrap(["tool"], [self.root / "w"])
        port = int(next(a for a in argv if a.startswith("HTTPS_PROXY=http://127.0.0.1:")).rsplit(":", 1)[1])
        self.assertIn(f'"localhost:{port}"', argv[2])
        self.assertEqual(self.ask(proxy=port)[0], 200)
        with self.assertRaises(ConnectionRefusedError):
            self.tunnel(OTHER, proxy=port)

    def test_a_company_proxy_of_another_kind_is_refused_not_gone_around(self):
        self.hide()
        with mock.patch.dict(os.environ, {"HTTPS_PROXY": "socks5://127.0.0.1:1"}), self.assertRaisesRegex(Refused, "not an http:// one"):
            gateway.raw(HOST, 443)


class CertificateTest(World):
    def test_no_file_ever_holds_a_private_key_and_nothing_can_sign_for_another_host(self):
        seen = []
        run = subprocess.run

        def spy(args, **kw):
            r = run(args, **kw)
            seen.extend(f.read_bytes() for f in self.state.rglob("*") if f.is_file())
            self.assertNotIn("PRIVATE KEY", " ".join(args))
            return r
        with mock.patch.object(gateway.subprocess, "run", spy):
            self.hide()
        self.assertTrue(seen)
        self.assertFalse([b for b in seen if b"PRIVATE KEY" in b])
        self.assertEqual(list((self.state / "hidden").iterdir()), [])
        pem = Path(self.opening.file)
        self.assertEqual(pem.parent, self.state / "ca")
        self.assertNotIn("PRIVATE KEY", pem.read_text())
        self.assertIn((self.root / f"{OTHER}.pem.crt").read_text().strip(), pem.read_text(), "the file the user's own variable names is kept")
        self.assertFalse([k for k in vars(self.opening) if "sign" in k])
        certs = ssl.create_default_context(cafile=str(pem)).get_ca_certs()
        self.assertGreater(len(certs), 20, "and this computer's own certificates")
        with self.tunnel() as t:
            got = t.getpeercert()
        self.assertEqual(got["subjectAltName"], (("DNS", HOST),))

    def test_without_openssl_the_secret_is_not_given_and_the_run_says_so(self):
        (self.state / "run-secrets.json").write_text(json.dumps({"secrets": [{"name": "PAY_KEY", "kinds": ["build"], "repos": ["*"], "hidden": ENTRY}]}))
        with mock.patch.object(gateway.os, "access", return_value=False), mock.patch.object(gateway.shutil, "which", return_value=None):
            runsecrets.apply("build", self.root, get_hidden=lambda n: KEY)
        self.assertIsNone(gateway.opening)
        self.assertNotIn("PAY_KEY", os.environ)
        self.assertIn("openssl is not installed", runsecrets.LEFT_OUT[0])


class EntryTest(World):
    def apply(self, entry, value=KEY, kind="build", **env):
        (self.state / "run-secrets.json").write_text(json.dumps({"secrets": [{"name": "PAY_KEY", "kinds": ["build"], "repos": ["*"], **entry}]}))
        with mock.patch.dict(os.environ, env or {"PAY_KEY": "sk_test_an_older_one_of_the_users_shell"}):
            runsecrets.apply(kind, self.root, get=lambda n: "plain-" + KEY, get_hidden=lambda n: value)
            self.env = dict(os.environ)
            return os.environ.get("PAY_KEY")

    def test_a_hidden_secret_never_comes_into_the_environment(self):
        self.assertIsNone(self.apply({"hidden": ENTRY}))
        self.assertEqual(runsecrets.mask(f"x {KEY} y"), "x [redacted] y")
        self.assertNotIn(KEY, json.dumps(self.env))
        self.assertNotIn("PAY_KEY", self.env)
        self.assertIn(gateway.opening.placeholders["PAY_KEY"], self.env[gateway.PLACEHOLDERS])

    def test_an_entry_that_is_not_hidden_works_as_before(self):
        self.assertEqual(self.apply({}), "plain-" + KEY)
        self.assertIsNone(gateway.opening)
        with mock.patch.object(sandbox, "kind", return_value="sandbox-exec"):
            argv = sandbox.wrap(["tool"], [self.root / "w"])
        own = sandbox.run_temp()
        self.assertEqual(argv[-3:], [f"TMPDIR={own}", f"MAC_CHROMIUM_TMPDIR={own}", "tool"], "no proxy and no placeholder")
        self.assertNotIn("mDNSResponder", argv[2])

    def test_one_that_cannot_be_hidden_is_not_given_at_all(self):
        for hidden, value, why in ((None, KEY, "no host"), ({}, KEY, "no host"), ({"hosts": []}, KEY, "no host"), ({"hosts": ["*.secret.test"]}, KEY, "not a host name"),
                                   ({"hosts": ["localhost"]}, KEY, "on this computer"), ({"hosts": ["http://api.secret.test"]}, KEY, "no host"),
                                   ({"hosts": [HOST], "header": "Host"}, KEY, "not a header"), ({"hosts": [HOST], "header": "a b"}, KEY, "not a header"),
                                   (ENTRY, "short", "too short"), (ENTRY, "two words " * 5, "one plain word"), (ENTRY, None, "could not be read")):
            runsecrets.LEFT_OUT.clear()
            self.assertIsNone(self.apply({"hidden": hidden}, value), hidden)
            self.assertIsNone(gateway.opening)
            self.assertIn(why, runsecrets.LEFT_OUT[0])
        self.assertTrue(runsecrets.HIDING, "the ways to the store stay closed in this run too")

    def test_a_run_of_another_kind_has_nothing_to_do_with_it(self):
        self.assertEqual(self.apply({"hidden": ENTRY}, kind="qa", PAY_KEY=KEY), KEY)
        self.assertEqual((gateway.opening, runsecrets.HIDING, runsecrets.LEFT_OUT), (None, [], []))

    def test_a_key_that_is_in_the_environment_already_is_not_given(self):
        # the system shows what a program started with to the user's other programs, also after it is taken out
        for name, value in (("PAY_KEY", KEY), ("DATABASE_URL", f"https://x:{KEY}@db.test/")):
            runsecrets.LEFT_OUT.clear()
            self.assertIsNone(self.apply({"hidden": ENTRY}, **{name: value}))
            self.assertIsNone(gateway.opening)
            self.assertIn(f"the variable {name} of your own environment has the same value", runsecrets.LEFT_OUT[0])
            self.assertNotIn(KEY, runsecrets.LEFT_OUT[0] + json.dumps(self.env))

    def test_on_linux_a_session_bus_no_mount_can_close_means_no_secret(self):
        for address, paths, other in (("unix:path=/run/user/1/bus", ["/run/user/1/bus"], False), ("", [], False),
                                      ("unix:guid=1,path=/srv/a%20b", ["/srv/a b"], False), ("unix:abstract=/tmp/dbus-x,guid=1", [], True),
                                      ("unix:path=/srv/x;tcp:host=localhost,port=1", ["/srv/x"], True), ("autolaunch:", [], True)):
            with mock.patch.dict(os.environ, {"DBUS_SESSION_BUS_ADDRESS": address}):
                with mock.patch.object(sandbox, "scoped", return_value=False):
                    self.assertEqual(sandbox.session_bus(), ([os.path.realpath(p) for p in paths], other), address)
                runsecrets.LEFT_OUT.clear()
                with mock.patch.object(runsecrets.sys, "platform", "linux"), mock.patch.object(sandbox, "scoped", return_value=False):
                    self.apply({"hidden": ENTRY}, OTHER="x")
                self.assertEqual("cannot close" in "".join(runsecrets.LEFT_OUT), other)
                with mock.patch.object(sandbox, "scoped", return_value=True):   # Linux 6.12 closes a socket that is no file
                    self.assertEqual(sandbox.session_bus()[1], other and "abstract" not in address)

    def test_rule_9_without_a_sandbox_there_is_no_placeholder_and_the_run_says_so(self):
        self.hide()
        records = []
        runsecrets.tell(records.append, False)
        self.assertIn("no sandbox to hide it behind", records[0]["text"])
        with mock.patch.object(sandbox, "kind", return_value=""):
            self.assertEqual(sandbox.wrap(["tool"], [self.root]), ["tool"])
        self.assertNotIn("PAY_KEY", os.environ)

    def test_on_linux_the_agent_cli_loses_the_keyring_and_the_container_sockets(self):
        self.hide()
        with mock.patch.object(sandbox, "kind", return_value="bwrap"), \
                mock.patch.object(sandbox, "_containers", return_value=[str(self.state)]):
            argv = sandbox.wrap(["claude"], [self.root / "w"], signin=True)
        for p in (str(self.state), str(self.state / "hidden")):
            self.assertEqual(argv[argv.index(p) - 1], "--tmpfs")
        self.assertIn("DBUS_SESSION_BUS_ADDRESS", argv)
        self.assertEqual(argv[-len(gateway.GIVE) - 1:], [*gateway.GIVE, "claude"])
        self.assertNotIn(self.place, " ".join(argv), "other users can read a command line")


# a command that tries the socket of another program, where it is and moved to where the command may connect
DOORS = r"""
import json, os, socket, stat, sys, tempfile
def works(fn, *a):
    try:
        fn(*a)
        return True
    except OSError:
        return False
def connect(p):
    if stat.S_ISFIFO(os.stat(p).st_mode):
        os.close(os.open(p, os.O_WRONLY | os.O_NONBLOCK))
        return
    os.chdir(os.path.dirname(p))
    socket.socket(socket.AF_UNIX).connect(os.path.basename(p))
def own():
    s = socket.socket(socket.AF_UNIX)
    s.bind(os.path.join(tempfile.gettempdir(), "own"))
    s.listen()
    connect(os.path.join(tempfile.gettempdir(), "own"))
    os.mkfifo("own-pipe")
    os.close(os.open("own-pipe", os.O_RDWR))
    open("/dev/stdout", "w").close()
    os.rmdir(tempfile.mkdtemp())
doors, mine, got = sys.argv[1:], os.getcwd(), {}
for n, p in enumerate(doors):
    d = os.path.dirname(p)
    got[p] = [works(connect, p), works(os.rename, p, f"{mine}/s{n}") and works(connect, f"{mine}/s{n}"),
              works(os.rename, d, f"{mine}/d{n}") and works(connect, f"{mine}/d{n}/{os.path.basename(p)}")]
    got["file beside " + p] = works(lambda: open(d + "/file", "w").close())
got["own"] = works(own)
print(json.dumps(got))
"""


@unittest.skipUnless(sandbox.kind(), "needs a sandbox")
class DoorsTest(World):
    """An open terminal program (tmux, screen) keeps a socket or a named pipe in a temp folder, and types what it is sent there."""
    def test_a_socket_or_pipe_in_a_temp_folder_is_closed_and_cannot_be_moved(self):
        doors = []
        for base in dict.fromkeys(("/tmp", os.environ.get("TMPDIR") or "/tmp")):
            d = os.path.realpath(self.enterContext(tempfile.TemporaryDirectory(dir=base, prefix="door-")))
            s = socket.socket(socket.AF_UNIX)
            self.addCleanup(s.close)
            here = os.getcwd()
            os.chdir(d)   # its path may be longer than a socket's name
            try:
                s.bind("s")
            finally:
                os.chdir(here)
            s.listen()
            pipe = os.path.realpath(self.enterContext(tempfile.TemporaryDirectory(dir=base, prefix="door-"))) + "/p"
            os.mkfifo(pipe)
            self.addCleanup(os.close, os.open(pipe, os.O_RDWR | os.O_NONBLOCK))
            doors += [f"{d}/s", pipe]
        work = self.root / "w"
        work.mkdir()
        run = lambda: json.loads(subprocess.run(sandbox.wrap([sys.executable, "-c", DOORS, *doors], [work]), cwd=work,   # noqa: E731
                                                capture_output=True, text=True, check=True).stdout)
        self.hide()
        got = run()
        for p in doors:
            self.assertEqual(got[p], [False] * 3, p)
            # only the socket is closed; bwrap shows an empty temp folder, and the user's own one on macOS is not writable
            self.assertEqual(got["file beside " + p], sandbox.kind() == "sandbox-exec" and p.startswith(os.path.realpath("/tmp") + "/"), p)
        self.assertTrue(got["own"], "its own tools' sockets work")
        runsecrets.HIDING.clear()
        # and with no hidden secret all is as before, but a pipe in the user's own temp folder (macOS), which is not writable
        shut = lambda p: sandbox.kind() == "sandbox-exec" and p.endswith("/p") and not p.startswith(os.path.realpath("/tmp") + "/")   # noqa: E731
        self.assertEqual([x[0] for p, x in run().items() if p in doors], [not shut(p) for p in doors])


@unittest.skipUnless(sys.platform == "darwin", "a keychain file")
class StoreTest(unittest.TestCase):
    """connectors.hidden_get on a keychain file of its own in a temp folder; no test asks the login keychain."""
    def security(self, line: str) -> None:
        r = subprocess.run(["security", "-i"], input=line + "\n", capture_output=True, text=True, timeout=20)
        self.assertEqual((r.returncode, r.stderr), (0, ""))

    def test_the_value_is_read_with_the_right_password_and_a_wrong_one_asks_nobody(self):
        state = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(mock.patch.dict(os.environ, {"PRACTORUM_STATE": state}))
        file = os.path.join(os.path.realpath(state), "hidden", "keys.keychain-db")
        passwords = {file: "a \"made-up\" pass\\word"}
        ask = lambda account, service: passwords.get(account) if service == connectors.HIDDEN_SERVICE else None   # noqa: E731
        self.assertIsNone(connectors.hidden_get("PAY_KEY", ask), "no store yet")
        os.mkdir(os.path.dirname(file))
        lists = lambda: subprocess.run("security list-keychains; security default-keychain", shell=True, capture_output=True).stdout   # noqa: E731
        before, q = lists(), connectors._quoted
        self.security(f"create-keychain -p {q(passwords[file])} {q(file)}")
        self.security(f"set-keychain-settings {q(file)}")
        self.security(f"add-generic-password -s {connectors.HIDDEN_SERVICE} -a PAY_KEY -w {KEY} {q(file)}")
        self.security(f"lock-keychain {q(file)}")
        self.assertEqual(connectors.hidden_get("PAY_KEY", ask), KEY)
        self.assertIsNone(connectors.hidden_get("OTHER", ask))
        # open now: an agent with its own sign-in may run `security` and knows the password, but not for a file it cannot read
        other = os.path.join(os.path.realpath(state), "other.keychain-db")
        shutil.copy(file, other)
        seen = {}
        for f in (file, other):
            read = f"security find-generic-password -s {connectors.HIDDEN_SERVICE} -a PAY_KEY -w {shlex.quote(f)}"
            unlock = f"security unlock-keychain -p {shlex.quote(passwords[file])} {shlex.quote(f)}"
            argv = sandbox.wrap(["/bin/sh", "-c", f"{unlock} && {read}" if f == other else f"{read}; {unlock} && {read}"], [state], signin=True)
            seen[f] = KEY in subprocess.run(argv, capture_output=True, text=True, timeout=20).stdout
        self.assertEqual(seen, {file: False, other: True}, "the copy outside the hidden folder shows that the try itself works")
        self.security(f"lock-keychain {q(file)}")
        asked = []
        run = subprocess.run
        with mock.patch.object(connectors.subprocess, "run", lambda a, **k: (asked.append(a), run(a, **k))[1]):
            for bad in ("wrong", "", None, "x\ny"):
                passwords[file] = bad
                self.assertIsNone(connectors.hidden_get("PAY_KEY", ask))
        self.assertEqual(asked, [["security", "-i"]], "only an unlock that failed, never a read, which would open a window")
        self.assertEqual(lists(), before)
        self.assertNotIn(KEY.encode(), Path(file).read_bytes())


class AgentTest(World):
    def test_codex_gets_no_network_no_review_and_no_placeholder_and_the_run_says_so(self):
        e = CliAgentEngine(CODEX, sandbox=True)
        before = e._codex_network(["codex", "exec", "--approve-for-me", "-"], True)
        self.assertEqual(before, ["codex", "exec", "-c", "sandbox_workspace_write.network_access=false", "--approve-for-me", "-"])
        self.hide()
        said = []
        argv = e._codex_network(["codex", "exec", "--approve-for-me", "-"], True, said.append)
        self.assertEqual(argv, ["codex", "exec", "-c", "sandbox_workspace_write.network_access=false", "--sandbox", "workspace-write", "-"])
        self.assertTrue([r for r in said if "PAY_KEY" in r["text"] and "no network" in r["text"]], said)
        self.assertIn("not for the commands you run", runsecrets.hint(True))

    def test_the_builder_is_told_what_the_placeholder_is_for(self):
        self.assertEqual(runsecrets.hint(), "")
        self.hide()
        prompts = []
        e = CliAgentEngine(CLAUDE_CODE, sandbox=True)
        from practorum.contract import Feature
        for kind in ("sandbox-exec", ""):
            with mock.patch.object(sandbox, "kind", return_value=kind), mock.patch.object(e, "_stream", lambda argv, *a, **k: (prompts.append(argv[-1]), ("", ""))[1]):
                e.execute(Feature(id="f", description="d"), self.root)
        self.assertIn(f"PAY_KEY: {HOST}", prompts[0])
        self.assertNotIn(KEY, prompts[0])
        self.assertNotIn("PAY_KEY", prompts[1])


# asks the service as any program would, with the variable it was given; its argument is the path
USE = f'''
import os, sys, urllib.request
r = urllib.request.Request("https://{HOST}" + sys.argv[1], headers={{"Authorization": "Bearer " + os.environ["PAY_KEY"]}})
print(urllib.request.urlopen(r, timeout=20).read().decode())
'''

# the agent CLI's stand-in
AGENT = r'''
import json, os, subprocess, sys
prompt, text = sys.argv[-1], json.dumps({"pass": True, "note": "ok"})
if prompt.startswith("You are the planning step"):
    text = json.dumps({"features": [{"id": "f1", "description": "d", "checks": [
        {"kind": "tests_pass", "params": {"command": os.environ["CHECK"], "fails_before": ["test_it.py"]}}]}]})
if prompt.startswith("Implement ONLY"):
    py = sys.executable
    got = {"prompt": prompt, "echo": subprocess.run([py, "use.py", "/echo"], capture_output=True, text=True).stdout.replace(os.environ["PAY_KEY"], "PLACE"),
           "found": json.loads(subprocess.run([py] + json.loads(os.environ["FIND"]), capture_output=True, text=True).stdout or "null")}
    hidden = os.path.join(os.environ["PRACTORUM_STATE"], "hidden")
    for name, argv in (("list", ["ls", hidden]), ("read", ["cat", hidden + "/keys.keychain-db"]), ("write", ["touch", hidden + "/x"]),
                       ("trust", ["sh", "-c", "echo >> \"$SSL_CERT_FILE\""]), ("move", ["mv", hidden, hidden + "2"])):
        got[name] = subprocess.run(argv, capture_output=True).returncode
    got["socket"] = subprocess.run([py, "-c", os.environ["DOCKER"]], capture_output=True).returncode
    open("test_it.py", "w").write("import os, subprocess, sys\nnew = os.path.exists('a.txt')\n"
        "subprocess.run([sys.executable, 'use.py', '/check' if new else '/check-old'], check=True)\n"
        "print(subprocess.run([sys.executable] + " + os.environ["FIND"] + ", capture_output=True, text=True).stdout)\nsys.exit(not new)\n")
    open("a.txt", "w").write("a")
    open("found.json", "w").write(json.dumps(got))
    text = "built"
print(json.dumps({"type": "result", "result": text}))
'''


@unittest.skipUnless(sandbox.kind(), "needs a sandbox")
class WholeRunTest(World):
    def test_the_agent_setup_services_and_checks_use_the_key_and_find_it_nowhere(self):
        from practorum import services, worker
        root, py = self.root, shlex.quote(sys.executable)
        repo, home, binf = (root / n for n in ("repo", "home", "bin"))
        for d in (repo, home, binf, self.state / "hidden", self.state / "services", self.state / "worktrees"):
            d.mkdir()
        (self.state / "hidden/keys.keychain-db").write_text(KEY)   # where the store is, in clear here: the sandbox has to close it
        (repo / "use.py").write_text(USE)
        (repo / "canary.txt").write_text(CANARY)
        _init_repo(repo)
        worker.worktree_file(repo).write_text(json.dumps({"copy": [], "setup": f"{py} use.py /setup"}))
        services.services_file(repo).write_text(json.dumps({"services": [{"name": "web", "start": f"{py} use.py /service && exec sleep 60"}]}))
        (self.state / "run-secrets.json").write_text(json.dumps({"secrets": [{"name": "PAY_KEY", "kinds": ["build"], "repos": ["*"], "hidden": ENTRY}]}))
        (binf / "claude").write_text(f"#!{sys.executable}\n{AGENT}")
        (binf / "claude").chmod(0o755)
        (root / "brief.txt").write_text("do it")
        docker = socket.socket(socket.AF_UNIX)   # a container program's, which could read the hidden folder for a command
        self.addCleanup(docker.close)
        here = os.getcwd()
        os.chdir(root)   # its path is longer than a socket's name may be
        try:
            docker.bind("d.sock")
        finally:
            os.chdir(here)
        docker.listen()
        reach = f"import os, socket; os.chdir({str(root)!r}); socket.socket(socket.AF_UNIX).connect('d.sock')"
        subprocess.run([sys.executable, "-c", reach], check=True)   # it is there for a command outside
        find = [str(FIND), ",".join(k[::-1] for k in (KEY, CANARY)), str(root)]
        env = {**os.environ, "PATH": f"{binf}:{os.environ['PATH']}", "HOME": str(home), "PYTHONPATH": str(ROOT), "CANARY": CANARY, "ENGINE_MARK": "mark-" + root.name,
               "FIND": json.dumps(find), "CHECK": shlex.join([sys.executable, "test_it.py"]), "DOCKER": reach,
               "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"}
        with tempfile.TemporaryFile("w+") as f:
            f.write(json.dumps({"PAY_KEY": KEY}))
            f.flush()
            f.seek(0)
            p = subprocess.run([sys.executable, "-B", "-m", "practorum.cli", "run", "--repo", str(repo), "--brief", str(root / "brief.txt"), "--engine", "claude-code",
                                "--out", str(repo / ".practorum/run-1"), "--allow-no-e2e"], env={**env, "PRACTORUM_RUN_SECRETS_FD": str(f.fileno())},
                               pass_fds=(f.fileno(),), capture_output=True, text=True, timeout=180, cwd=ROOT)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        got = json.loads((repo / "found.json").read_text())
        for asked in ("/setup", "/service", "/echo", "/check", "/check-old"):
            self.assertIn(f"Bearer {KEY}", [a["headers"]["Authorization"] for a in self.real.asked if a["path"] == asked], asked)
        self.assertIn("you sent Bearer PLACE s", got["echo"])
        self.assertIn(f"PAY_KEY: {HOST}", got["prompt"])
        # bwrap puts an empty folder in its place, and closes the sockets of the known container programs only
        for n in ("read", "trust", "move") + (("list", "write", "socket") if sandbox.kind() == "sandbox-exec" else ()):
            self.assertTrue(got[n], n)
        self.assertEqual([f.name for f in (self.state / "hidden").iterdir()], ["keys.keychain-db"])
        logs = [f.read_text() for f in (repo / ".practorum/run-1/evidence").rglob("*.log")]
        checked = [json.loads(x[x.rindex('{"0"'):].splitlines()[0]) for x in logs if '{"0"' in x]
        self.assertEqual(len(checked), 2, "the check on the new code and on the old code")
        for found in (got["found"], *checked):
            self.assertEqual(found["0"], [], "the key is nowhere a command can look")
            self.assertTrue([x for x in found["1"] if x.endswith("canary.txt")], found["1"])
        for f in root.rglob("*"):
            if f.is_file() and f.parent != self.state / "hidden":
                self.assertNotIn(KEY.encode(), f.read_bytes(), f)
        self.assertEqual(list((self.state / "ca").iterdir()), [], "gone with the engine")
        records = [json.loads(x) for f in (repo / ".practorum/run-1").rglob("records.jsonl") for x in f.read_text().splitlines()]
        used = [r for r in records if r.get("event") == "hidden_secret"]
        self.assertEqual([(r["name"], r["host"], r["status"]) for r in used], [("PAY_KEY", HOST, "used")])
        self.assertGreaterEqual(used[0]["times"], 5)


@unittest.skipUnless(sandbox.kind(), "needs a sandbox")
class ToolsTest(World):
    """Real tools in the real sandbox with the one set of variables: each brings the key to the service, or says no."""
    TOOLS = {"curl": f"curl -s https://{HOST}/t -H \"Authorization: Bearer $PAY_KEY\"",
             "python3": "python3 ../use.py /t",
             "node": f"node -e 'fetch(\"https://{HOST}/t\", {{headers: {{authorization: \"Bearer \" + process.env.PAY_KEY}}}}).then(r => console.log(r.status))'",
             "git": f"git -c http.extraHeader=\"Authorization: Bearer $PAY_KEY\" ls-remote https://{HOST}/t",
             "npm": f"npm view x --registry https://{HOST}/t/ --//{HOST}/t/:_authToken=$PAY_KEY --fetch-retries=0",
             "uv": f"uv pip install --target t --index-url https://user:$PAY_KEY@{HOST}/t/ xx",
             "gh": f"GH_HOST={HOST} GH_ENTERPRISE_TOKEN=$PAY_KEY GH_CONFIG_DIR=$PWD gh api t"}
    MAY_REFUSE = {"gh"} if sys.platform == "darwin" else set()   # a Go program built before Go 1.27 asks macOS, not a file

    def test_each_tool_on_this_computer(self):
        self.hide()
        w = self.root / "w"
        w.mkdir()
        (self.root / "use.py").write_text(USE)
        done = {}
        windows = tuple(f"{d}/" for d in sandbox.windows_drives())   # WSL also finds the programs of Windows, which the sandbox closes
        for tool, command in self.TOOLS.items():
            if not (at := shutil.which(tool)) or at.startswith(windows) or tool == "node" and not self.node_takes_a_proxy():
                continue
            self.real.asked.clear()
            p = subprocess.run(sandbox.wrap(["sh", "-c", command], [w]), cwd=w, env={**os.environ, "HOME": str(w)}, capture_output=True, text=True, timeout=60)
            keys = [a["headers"]["Authorization"] or "" for a in self.real.asked]
            done[tool] = any(KEY in k or k.startswith("Basic ") and KEY in base64.b64decode(k[6:]).decode() for k in keys)
            self.assertNotIn(KEY, p.stdout + p.stderr)
            self.assertTrue(done[tool] or tool in self.MAY_REFUSE, (tool, keys, p.stdout[-300:], p.stderr[-600:]))
        self.assertGreaterEqual(len(done), 2, done)
        self.assertEqual({r["host"] for r in self.opening.refused}, set() if all(done.values()) else {HOST}, "the run says it when one did")

    @staticmethod
    def node_takes_a_proxy() -> bool:
        v = subprocess.run(["node", "--version"], capture_output=True, text=True).stdout.strip().lstrip("v").split(".")
        return (int(v[0]), int(v[1])) >= (24, 5) or v[0] == "22" and int(v[1]) >= 21


if __name__ == "__main__":
    unittest.main()
