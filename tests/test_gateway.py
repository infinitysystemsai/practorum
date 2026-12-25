"""Keys the agent never holds (practorum/gateway.py): a pretend service on this computer, made-up keys."""
import base64
import contextlib
import http.client
import http.server
import json
import os
import random
import resource
import shutil
import socket
import socketserver
import ssl
import subprocess
import tempfile
import threading
import time
import unittest
import urllib.parse
from unittest import mock

from practorum import gateway
from practorum.gateway import Answer, Key, Refused

KEY = "sk_test_" + "4eC39HqLyjWDarjtT1zdp7dc"


class Service(http.server.ThreadingHTTPServer):
    """A pretend service: 401 without the real key; `asked` keeps what each request said."""
    daemon_threads = True

    def __init__(self, key=KEY, header="Authorization", value="Bearer {}"):
        self.asked, self.want, self.header = [], value.format(key), header
        service = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *a):
                pass

            def do_GET(self):
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                service.asked.append({"path": self.path, "headers": self.headers, "body": body, "port": self.client_address[1]})
                ok = self.headers.get(service.header) == service.want
                service.answer(self, ok, body)

            do_POST = do_PUT = do_GET
        super().__init__(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server_address[1]}"
        threading.Thread(target=self.serve_forever, args=(0.02,), daemon=True).start()

    def answer(self, h, ok, body):
        path = urllib.parse.urlsplit(h.path).path
        said = h.headers.get(self.header) or ""
        if path == "/stream":
            h.send_response(200)
            h.send_header("Content-Type", "text/event-stream")
            h.send_header("Transfer-Encoding", "chunked")
            h.end_headers()
            self.go = threading.Event()
            for part in (b"data: one\n\n", f"data: {said[:15]}".encode(), f"{said[15:]}\n\n".encode(), b"data: last s\n\n"):
                h.wfile.write(b"%x\r\n%s\r\n" % (len(part), part))
                h.wfile.flush()
                if part == b"data: one\n\n":
                    self.go.wait(10)
            h.wfile.write(b"0\r\n\r\n")
            return
        out = {"/echo": f"you sent {said} s".encode(),
               "/escaped": urllib.parse.quote(said, safe="").encode(), "/sse": f"event: endpoint\ndata: {self.url}/post?id=1\n\n".encode()}.get(path, b"hello" if ok else b"no")
        h.send_response(302 if path == "/moved" else 200 if ok else 401)
        if path == "/moved":
            h.send_header("Location", f"{self.url}/there")
        if path == "/zip":
            h.send_header("Content-Encoding", "gzip")
        if path == "/sse":
            h.send_header("Content-Type", "text/event-stream")
        h.send_header("X-Said", said)
        h.send_header("Content-Length", str(len(out)))
        h.end_headers()
        h.wfile.write(out)


class Raw(socketserver.ThreadingTCPServer):
    """A service that does as `serve(socket)` says."""
    daemon_threads = allow_reuse_address = True

    def __init__(self, serve):
        class Handler(socketserver.BaseRequestHandler):
            def handle(self):
                serve(self.request)
        super().__init__(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server_address[1]}"
        threading.Thread(target=self.serve_forever, args=(0.02,), daemon=True).start()


def head_of(sock) -> bytes:
    got = b""
    while b"\r\n\r\n" not in got:
        got += sock.recv(65536)
    return got


def ask(url, path="/", headers=None, body=None, method=None):
    u = urllib.parse.urlsplit(url)
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=20)
    c.request(method or ("POST" if body is not None else "GET"), path, body, headers or {})
    r = c.getresponse()
    return r.status, r.read().decode(), r


def raw(url, data: bytes) -> bytes:
    """What comes back for these very bytes."""
    u = urllib.parse.urlsplit(url)
    with socket.create_connection((u.hostname, u.port), timeout=20) as s:
        s.sendall(data)
        got = b""
        while part := s.recv(65536):
            got += part
        return got


class Case(unittest.TestCase):
    def serve(self, *a, **kw) -> Service:
        s = Service(*a, **kw)
        self.addCleanup(s.server_close)
        self.addCleanup(s.shutdown)
        return s

    def raw_serve(self, fn) -> Raw:
        s = Raw(fn)
        self.addCleanup(s.server_close)
        self.addCleanup(s.shutdown)
        return s


class PlaceholderTest(unittest.TestCase):
    def test_it_looks_like_the_key_and_is_another_each_time(self):
        for key, start in ((KEY, "sk_test_"), ("ghp_" + "a1" * 18, "ghp_"), ("sk-ant-api03-" + "Z9" * 20 + "-_AA", "sk-ant-api03-"),
                           ("abc/DEF+" * 5 + "==", ""), ("1b9d6bcd-bbfd-4b2d-9b5d-ab8dfbbd4bed", "")):
            a, b = gateway.shaped(key), gateway.shaped(key)
            self.assertEqual(len(a), len(key))
            self.assertTrue(a.startswith(start), a)
            self.assertNotEqual(a, b)
            self.assertNotEqual(a[len(start):], key[len(start):])
            self.assertEqual([c for c in a if not c.isalnum()], [c for c in key if not c.isalnum()])

    def test_the_start_of_a_key_of_no_known_kind_is_not_shown(self):
        for key in ("correct-horse-battery-staple-7", "acme_prod_" + "k7" * 12, "dapi" + "0f" * 16):
            self.assertFalse(gateway.shaped(key).startswith(key[:4]), key)   # 1 in 14 million by chance

    def test_a_key_too_short_or_with_a_space_has_none_of_its_own_shape(self):
        for key in ("short", "sk_test_12345", "a b" * 20, "", "x" * 19, "é" * 40):
            self.assertIsNone(gateway.shaped(key), key)
        self.assertGreaterEqual(len(Key("short").placeholder), 40, "the local address still has a pass nobody guesses")


class LocalAddressTest(Case):
    def setUp(self):
        self.service = self.serve()
        self.key = Key(KEY)
        self.url = gateway.local(self.service.url + "/v1", {"Authorization": self.key})
        self.auth = {"Authorization": f"Bearer {self.key.placeholder}"}

    def test_the_service_gets_the_key_for_the_placeholder(self):
        self.assertTrue(self.url.startswith("http://127.0.0.1:") and self.url.endswith("/v1"), self.url)
        status, text, _ = ask(self.url, "/v1/models?a=1", self.auth)
        self.assertEqual((status, text), (200, "hello"))
        got = self.service.asked[0]
        self.assertEqual((got["path"], got["headers"]["Host"]), ("/v1/models?a=1", self.service.url[7:]))
        self.assertEqual((got["headers"]["Connection"], got["headers"]["Accept-Encoding"]), ("close", "identity"))

    def test_a_program_without_the_placeholder_gets_nothing_and_the_service_hears_nothing(self):
        for headers in ({}, {"Authorization": "Bearer guess"}, {"X-Other": self.key.placeholder}):
            status, text, _ = ask(self.url, "/v1/models", headers)
            self.assertEqual(status, 401)
            self.assertIn("only to the program it was made for", text)
        self.assertEqual(self.service.asked, [])

    def test_the_placeholder_in_the_url_the_body_or_another_header_is_not_swapped(self):
        p = self.key.placeholder
        ask(self.url, f"/v1/x?k={p}", {**self.auth, "X-Other": p}, body=f"k={p}".encode())
        got = self.service.asked[0]
        self.assertEqual((got["path"], got["headers"]["X-Other"], got["body"]), (f"/v1/x?k={p}", p, f"k={p}".encode()))
        self.assertNotIn(KEY, str(got["headers"]).replace(f"Bearer {KEY}", "", 1))

    def test_basic_holds_the_key_too(self):
        b64 = lambda v: "Basic " + base64.b64encode(v.encode()).decode()
        service = self.serve(value=b64("me:" + KEY).replace("{", "{{"))
        key = Key(KEY)
        url = gateway.local(service.url, {"authorization": key})
        status, text, r = ask(url, "/echo", {"Authorization": b64(f"me:{key.placeholder}")})
        self.assertEqual(status, 200)
        self.assertEqual(text, f"you sent {b64('me:' + key.placeholder)} s", "and goes back in as the placeholder")
        self.assertEqual(ask(url, "/", {"Authorization": b64("me:other")})[0], 401)

    def test_the_key_goes_in_only_where_the_placeholder_stands_as_a_key_does(self):
        p, b64 = self.key.placeholder, lambda v: "Basic " + base64.b64encode(v.encode()).decode()
        fine = (p, f"Bearer {p}", f"Token token={p}", f'GenieKey "{p}"', b64(f"me:{p}"), b64(f"{p}:"))
        for value in fine:
            self.assertEqual(ask(self.url, "/", {"Authorization": value})[0], 200 if value == f"Bearer {p}" else 401, value)
        for value in (f"Bearer x{p}", f"Bearer {p}x", f"Bearer {'x' * 30} {p}", f"{'x' * 21} {p}", f"Bearer {p} {p}", f"Bearer {p},a=b",
                      b64(f"me:x{p}"), b64(f"me:{p}x"), b64(p), b64(f"{p}:{p}")):
            status, text, _ = ask(self.url, "/", {"Authorization": value})
            self.assertEqual(status, 400, value)
            self.assertIn("more than the placeholder", text)
        got = raw(self.url, f"GET / HTTP/1.1\r\nHost: {self.url[7:-3]}\r\nAuthorization: {'x' * 30}\r\nAuthorization: Bearer {p}\r\n\r\n".encode())
        self.assertTrue(got.startswith(b"HTTP/1.1 400"), got)
        self.assertEqual(len(self.service.asked), len(fine))

    def test_both_parts_of_basic_may_be_keys(self):
        b64 = lambda a, b: "Basic " + base64.b64encode(f"{a}:{b}".encode()).decode()
        user, word = Key("made-up-account-name-0a1b2c3d4e5f"), Key("9f8e7d6c5b4a39281706f5e4d3c2b1a0")
        service = self.serve(value=b64(user.values[0], word.values[0]))
        for keys in ((user, word), (word, user)):
            with mock.patch.object(gateway, "_keys", {}):
                url = gateway.local(service.url, {"Authorization": keys[0]})
                gateway.local(service.url, {"Authorization": keys[1]})
                sent = b64(user.placeholder, word.placeholder)
                self.assertEqual(ask(url, "/echo", {"Authorization": sent})[:2], (200, f"you sent {sent} s"))

    def test_more_connections_than_it_holds_wait_their_turn(self):
        self.assertGreaterEqual(resource.getrlimit(resource.RLIMIT_NOFILE)[0], 1024)
        with mock.patch.object(gateway, "MANY", 2), mock.patch.object(gateway, "_local", {}):
            url = gateway.local(self.service.url, {"Authorization": self.key})
        at = ("127.0.0.1", int(url.rpartition(":")[2]))
        idle = [socket.create_connection(at, timeout=5) for _ in range(2)]
        time.sleep(0.2)
        got = []
        t = threading.Thread(target=lambda: got.append(ask(url, "/", self.auth)[0]))
        t.start()
        t.join(0.5)
        self.assertEqual(got, [])
        for c in idle:
            c.close()
        t.join(10)
        self.assertEqual(got, [200])

    def test_an_answer_that_repeats_the_key_shows_the_placeholder(self):
        _, text, r = ask(self.url, "/echo", self.auth)
        self.assertEqual(text, f"you sent Bearer {self.key.placeholder} s", "the last letter starts a key and is not held back for ever")
        self.assertEqual(r.headers["X-Said"], f"Bearer {self.key.placeholder}")
        key = Key("ab/cd+" * 8)
        service = self.serve(key.values[0])
        _, text, _ = ask(gateway.local(service.url, {"Authorization": key}), "/escaped", {"Authorization": f"Bearer {key.placeholder}"})
        self.assertEqual(urllib.parse.unquote(text), f"Bearer {key.placeholder}", "escaped too")

    def test_a_streamed_answer_comes_as_it_is_written_and_without_the_key(self):
        u = urllib.parse.urlsplit(self.url)
        c = http.client.HTTPConnection(u.hostname, u.port, timeout=10)
        c.request("GET", "/stream", headers=self.auth)
        r = c.getresponse()
        self.assertEqual(r.readline(), b"data: one\n", "the first event, while the service holds the next one back")
        self.service.go.set()
        rest = r.read().decode()
        self.assertEqual(rest, f"\ndata: Bearer {self.key.placeholder}\n\ndata: last s\n\n", "a key cut in two is found")

    def test_an_upload_of_three_megabytes(self):
        data = os.urandom(3 * 1024 * 1024)
        status, _, _ = ask(self.url, "/v1/files", self.auth, body=data)
        self.assertEqual((status, self.service.asked[0]["body"] == data), (200, True))

    def test_an_answer_before_the_upload_is_read_reaches_the_tool(self):
        def serve(s):
            head_of(s)
            s.sendall(b"HTTP/1.1 413 Too Large\r\nContent-Length: 7\r\n\r\ntoo big")
        url = gateway.local(self.raw_serve(serve).url, {"Authorization": self.key})
        status, text, _ = ask(url, "/", self.auth, body=b"x" * (3 << 20))
        self.assertEqual((status, text), (413, "too big"))

    def test_a_download_of_twenty_megabytes_is_whole(self):
        data = os.urandom(1 << 20) * 20

        def serve(s):
            head_of(s)
            s.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: %d\r\n\r\n" % len(data) + data)
        url = gateway.local(self.raw_serve(serve).url, {"Authorization": self.key})
        u = urllib.parse.urlsplit(url)
        c = http.client.HTTPConnection(u.hostname, u.port, timeout=20)
        c.request("GET", "/", headers=self.auth)
        self.assertTrue(c.getresponse().read() == data)

    def test_one_request_per_connection(self):
        _, _, r = ask(self.url, "/v1/a", self.auth)
        self.assertEqual(r.headers["Connection"], "close")
        one = f"GET /v1/a HTTP/1.1\r\nHost: {self.url[7:-3]}\r\nAuthorization: Bearer {self.key.placeholder}\r\n\r\n".encode()
        got = raw(self.url, one + one)
        self.assertEqual(got.count(b"HTTP/1.1 "), 1, got)
        self.assertNotIn(KEY, str(self.service.asked[2:]), "a second request on the connection gets no key")

    def test_another_host_in_the_host_header_is_refused(self):
        here, p = self.url[7:-3], self.key.placeholder
        line = f"Authorization: Bearer {p}\r\n\r\n"
        for head in ("Host: other.test\r\n", "", f"Host: {here}\r\nHost: {here}\r\n", f"Host: {here}\r\nhost: other.test\r\n"):
            self.assertIn(b" 421 ", raw(self.url, f"GET / HTTP/1.1\r\n{head}{line}".encode()).split(b"\r\n")[0], head)
        self.assertEqual(self.service.asked, [])

    def test_a_request_that_can_be_read_in_two_ways_is_refused(self):
        h, a = f"Host: {self.url[7:-3]}\r\n", f"Authorization: Bearer {self.key.placeholder}\r\n"
        for text in (f"GET / HTTP/1.1\r\n{h}{a} folded\r\n\r\n", f"GET / HTTP/1.1\r\n{h}{a[:-2]}\nX: y\r\n\r\n",
                     f"GET / HTTP/1.1\r\n{h}{a}X : y\r\n\r\n", f"GET http://other.test/ HTTP/1.1\r\n{h}{a}\r\n", f"GET / HTTP/2\r\n{h}{a}\r\n",
                     f"CONNECT other.test:443 HTTP/1.1\r\n{h}{a}\r\n", f"GET /\r\n{h}{a}\r\n",
                     f"POST / HTTP/1.1\r\n{h}{a}Content-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
                     f"POST / HTTP/1.1\r\n{h}{a}Content-Length: 3\r\nContent-Length: 5\r\n\r\nabc",
                     f"POST / HTTP/1.1\r\n{h}{a}Transfer-Encoding: xchunked\r\n\r\n0\r\n\r\n"):
            self.assertIn(b" 400 ", raw(self.url, text.encode()).split(b"\r\n")[0], text)
        self.assertEqual(self.service.asked, [])

    def test_a_part_of_an_answer_is_never_asked_for_with_the_key(self):
        ask(self.url, "/v1/a", {**self.auth, "Range": "bytes=0-3", "If-Range": "x", "Upgrade": "websocket"})
        self.assertFalse({"Range", "If-Range", "Upgrade"} & set(self.service.asked[0]["headers"]))
        ask(self.url, "/v1/a", {**self.auth, "Request-Range": "bytes=0-3", "Accept-Charset": "utf-16"})
        self.assertFalse({"request-range", "accept-charset"} & {h.lower() for h in self.service.asked[1]["headers"]})

    def test_no_other_host_goes_out_beside_the_key(self):   # a front server may send the request where these name
        hosts = {"X-Forwarded-Host": "other.test", "Forwarded": "host=other.test", "X-Host": "other.test",
                 "X-Original-Host": "other.test", "X-Forwarded-Server": "other.test", "X_Forwarded_Host": "other.test",
                 "X-HTTP-Host-Override": "other.test"}
        ask(self.url, "/v1/a", {**self.auth, **hosts})
        self.assertFalse({h.lower() for h in hosts} & {h.lower() for h in self.service.asked[0]["headers"]})
        key = Key(KEY)
        for head, header in ((b"X-Api-Key: %s\r\nX_Api_Key: x", "x-api-key"), (b"X_Api_Key: %s\r\nX-Api-Key: x", "x_api_key"),
                             (b"X-Host-Key: %s", "x-host-key")):
            head = b"GET / HTTP/1.1\r\nHost: a.test\r\n" + head % key.placeholder.encode()
            if "api" in header:   # read by some servers as the key's header twice
                self.assertRaises(Refused, gateway.request_head, head, ("https", "a.test", 443), {"a.test"}, [(header, key)])
            else:   # the key's own header stays, whatever its name
                self.assertIn(KEY.encode(), gateway.request_head(head, ("https", "a.test", 443), {"a.test"}, [(header, key)])[0])

    def test_a_compressed_answer_is_refused(self):
        status, text, _ = ask(self.url, "/zip", self.auth)
        self.assertEqual(status, 502)
        self.assertIn("compressed", text)

    def test_an_address_of_the_service_in_its_answer_becomes_the_local_one(self):
        here = self.url[:-3]
        self.assertEqual(ask(self.url, "/moved", self.auth)[2].headers["Location"], f"{here}/there")
        self.assertEqual(ask(self.url, "/sse", self.auth)[1], f"event: endpoint\ndata: {here}/post?id=1\n\n")

    def test_the_service_closes_without_a_word_or_is_not_there(self):
        url = gateway.local(self.raw_serve(lambda s: head_of(s)).url, {"Authorization": self.key})
        self.assertEqual(ask(url, "/", self.auth)[0], 502)
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            gone = gateway.local(f"http://127.0.0.1:{s.getsockname()[1]}", {"Authorization": self.key})
            status, text, _ = ask(gone, "/", self.auth)
        self.assertEqual(status, 502)
        self.assertIn("cannot be reached", text)

    def test_a_quiet_service_does_not_hold_up_the_tool_that_leaves(self):
        left = threading.Event()

        def serve(s):
            head_of(s)
            s.recv(1)   # the end of the connection
            left.set()
        u = urllib.parse.urlsplit(gateway.local(self.raw_serve(serve).url, {"Authorization": self.key}))
        c = http.client.HTTPConnection(u.hostname, u.port)
        c.request("GET", "/", headers=self.auth)
        time.sleep(0.2)
        c.close()
        self.assertTrue(left.wait(5), "the model stops as soon as the tool is stopped")

    def test_two_services_keep_their_keys_apart(self):
        other = self.serve(key="other")
        url = gateway.local(other.url, {"Authorization": Key("another-key-of-some-length")})
        self.assertEqual(ask(url, "/", self.auth)[0], 401)
        self.assertEqual(other.asked, [])

    def test_the_port_of_a_service_that_is_let_through(self):
        here = int(self.url.split(":")[2].split("/")[0])
        self.assertEqual(gateway.ports([self.service.url[7:]]), [here])
        self.assertEqual(gateway.ports(["other.test:443"]), [])
        self.assertEqual((gateway.real_host(self.url), gateway.real_host("https://x.test")), (self.service.url[7:], None))

    def test_through_the_proxy_of_the_users_environment(self):
        seen = []

        def proxy(s):
            head = head_of(s)
            seen.append(head)
            s.sendall(b"HTTP/1.1 200 ok\r\n\r\n")
            seen.append(head_of(s))
            s.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi")
        p = self.raw_serve(proxy)
        url = gateway.local("http://gw.example.test:8080/v1", {"Authorization": self.key})
        with mock.patch.dict(os.environ, {"http_proxy": p.url.replace("//", "//me:pw@"), "no_proxy": "", "NO_PROXY": ""}):
            self.assertEqual(ask(url, "/v1", self.auth)[1], "hi")
        self.assertIn(b"CONNECT gw.example.test:8080 ", seen[0])
        self.assertIn(b"Proxy-Authorization: Basic " + base64.b64encode(b"me:pw"), seen[0])
        self.assertNotIn(KEY.encode(), seen[0])
        self.assertIn(KEY.encode(), seen[1])


def certificate(folder: str, host: str) -> str:
    """A file with a made-up key and a certificate it signed itself, for `host`."""
    f = os.path.join(folder, f"{host}.pem")
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", f"/CN={host}", "-addext",
                    f"subjectAltName=DNS:{host},IP:127.0.0.1", "-keyout", f + ".key", "-out", f + ".crt"], check=True, capture_output=True)
    with open(f, "w") as out:
        for part in (".key", ".crt"):
            with open(f + part) as h:
                out.write(h.read())
    return f


class PiecesTest(unittest.TestCase):
    """A service that shows a part of the key, or writes it another way."""
    def seen(self, key: Key, text: bytes, cuts=()) -> bytes:
        a = Answer(gateway.put_back([("x", key)], []))
        data, out, at = b"HTTP/1.1 200 OK\r\n\r\n" + text, b"", 0
        for cut in [*sorted(cuts), len(data)]:
            out, at = out + a.feed(data[at:cut]), cut
        out = (out + a.end()).partition(b"\r\n\r\n")[2]
        self.assertEqual(len(out), len(text))
        return out

    def test_all_of_the_key_is_replaced_and_an_answer_with_a_part_of_it_ends(self):
        rnd = random.Random(7)
        for real, start in ((KEY, 8), ("ab/cd+EF" * 5, 0)):
            key = Key(real)
            key.placeholder = real[:start] + "".join("Q" if c.isalnum() else c for c in real[start:])   # none of the key by chance
            for _ in range(600):
                a, b = sorted(rnd.sample(range(len(real) + 1), 2))
                text = "x" * rnd.randrange(40) + real[a:b] + rnd.choice(["", "...", " s", " " + real])
                cuts = rnd.sample(range(len(text) + 19), rnd.randrange(4))
                part = sum(c.isalnum() for c in real[max(a, start):b])
                if b - a == len(real) or part < 10:
                    got = self.seen(key, text.encode(), cuts).decode()
                    self.assertEqual(got, text.replace(real, key.placeholder), "all of it, or a piece too short to tell")
                else:
                    with self.assertRaises(gateway.Part, msg=text):
                        self.seen(key, text.encode(), cuts)

    def test_other_ways_to_write_it(self):
        real = "ab/cd+EF=g&" * 4
        key = Key(real)
        js = "".join(c if c.isalnum() else f"\\u{ord(c):04X}" for c in real)
        for text in (urllib.parse.quote(real), urllib.parse.quote(real).lower(), urllib.parse.quote(urllib.parse.quote(real, safe="")),
                     real.replace("/", "\\/"), js, js.replace("\\u002B", "\\u002b").replace("\\u002F", "\\u002f"), real.replace("&", "&amp;").replace("/", "&#x2F;")
                     .replace("+", "&#x2B;").replace("=", "&#x3D;")):
            got = self.seen(key, f"<{text}>".encode()).decode()
            self.assertEqual([got[i:i + 12] for i in range(1, len(text) - 11) if got[i:i + 12] == text[i:i + 12]], [], got)

    def test_base64_after_any_other_text(self):
        key = Key("a1/B2+c3Dx7/Pq9+wE5r/Ty8+uI4o/As6+dF2gZ")
        for before in ("", "u", "me", "you:", "Bearer "):
            for enc in (base64.b64encode, base64.urlsafe_b64encode):
                got = self.seen(key, enc(f"{before}{key.values[0]}:x".encode())).decode()
                self.assertEqual(base64.b64decode(got, altchars=b"-_" if enc is base64.urlsafe_b64encode else None)[len(before) + 1:-4],
                                 key.placeholder.encode()[1:-2], before)

    def test_ordinary_text_is_not_changed(self):
        key = Key("local-gateway-key")   # more a word than a key: only all of it goes
        self.assertEqual(self.seen(key, b"a gateway-key and the local-gateway"), b"a gateway-key and the local-gateway")
        self.assertNotIn(b"local-gateway-key", self.seen(key, b"a local-gateway-key", (25,)))


class WordsTest(unittest.TestCase):
    def test_each_word_of_a_longer_value_is_cleaned_wherever_the_answer_is_cut(self):
        for value, words in (("ApiKey abcd1234efgh5678", ["abcd1234efgh5678"]), (f"{KEY} second-part", [KEY, "second-part"]), ("X abcd1234", ["abcd1234"]),
                             ("Custom id=abcdefgh, key='k1k2k3k4k5'", ["abcdefgh", "k1k2k3k4k5"])):
            for text in (value, *words):
                whole = f"a {text} b {text}".encode()
                for at in range(len(whole)):
                    a = Answer(gateway.put_back([("x", Key(value))], []))
                    got = a.feed(b"HTTP/1.1 200 OK\r\n\r\n" + whole[:at]) + a.feed(whole[at:]) + a.end()
                    for w in words:
                        self.assertNotIn(w.encode(), got, (text, at))
                    self.assertEqual(len(got.partition(b"\r\n\r\n")[2]), len(whole))

    def test_a_word_after_the_end_of_the_word_before_it(self):
        for value, text, word in (("ApiKey abcd1234", "y abcd1234", "abcd1234"), ("ApiKey abcd1234", "Key abcd1234 ", "abcd1234"),
                                  ("X1 abcd1234 efgh5678", "1 abcd1234 e", "abcd1234"), ("ApiKey abcd-1234", "my abcd-1234 ", "abcd-1234"),
                                  ("X id=abcdefgh, k", "my id=abcdefgh; ", "abcdefgh")):
            a = Answer(gateway.put_back([("x", Key(value))], []))
            try:
                got = a.feed(b"HTTP/1.1 200 OK\r\n\r\n" + text.encode()) + a.end()
            except gateway.Part:
                continue
            self.assertNotIn(word.encode(), got, text)


class EventStreamTest(unittest.TestCase):
    def test_the_address_is_moved_wherever_the_stream_is_cut(self):
        there, here = "https://mcp.example.com", "http://127.0.0.1:9"
        head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n"
        for end in (b"\n", b"\r\n"):
            body = end.join([b"event: endpoint", b"data: %s/post?id=1", b"", b"data: see data: https://mcp.example.com/a", b"", b"data: tail"])
            sent, want = body % there.encode(), body % here.encode()
            for one in range(len(sent) + 1):
                for two in (one, min(one + 1, len(sent)), min(one + 7, len(sent))):
                    a = Answer([], (there, here))
                    got = a.feed(head) + a.feed(sent[:one]) + a.feed(sent[one:two]) + a.feed(sent[two:]) + a.end()
                    self.assertEqual(got.partition(b"\r\n\r\n")[2], want, (one, two))

    def test_a_finished_event_does_not_wait(self):
        a = Answer([], ("https://mcp.example.com", "http://127.0.0.1:9"))
        a.feed(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
        self.assertEqual(a.feed(b"data: one\n\n"), b"data: one\n\n")


class ReviewTest(Case):
    def test_the_account_id_in_a_long_stripe_key_is_no_part_of_the_secret(self):
        account = "1AbCdEfGhIjKlMnO"
        key = Key("sk_test_5" + account + "Zy9Xw8Vu7Ts6Rq5Po4Nm3Lk2Ji1Hg0Fe" * 3)
        head = b"HTTP/1.1 200 OK\r\n\r\n"
        said = b'{"id":"acct_%s"}' % account.encode()
        a = Answer(gateway.put_back([("x", key)], []))
        self.assertTrue((a.feed(head + said) + a.end()).endswith(said))
        a = Answer(gateway.put_back([("x", key)], []))
        with self.assertRaises(gateway.Part):
            a.feed(head + key.values[0][30:50].encode() + b" ")

    def test_the_password_of_a_basic_key_is_hidden_when_the_service_decodes_it(self):
        word = "correct-horse-9"
        key = Key(base64.b64encode(b"alice:" + word.encode()).decode())
        a = Answer(gateway.put_back([("x", key)], []))
        got = a.feed(b"HTTP/1.1 200 OK\r\n\r\nno login for alice:" + word.encode() + b"!") + a.end()
        self.assertTrue(got.endswith(b"alice:" + b"*" * len(word) + b"!"), got)

    def test_the_key_helper_runs_only_for_a_request_with_its_placeholder(self):
        ran = []
        key = Key(KEY, lambda: ran.append(1) or KEY, 0.0)
        for value, times in (("x", 0), (f"Bearer {key.placeholder}", 1)):
            gateway.request_head(f"GET / HTTP/1.1\r\nHost: h\r\nAuthorization: {value}".encode(), ("https", "h", 443), {"h"},
                                 [("authorization", key)])
            self.assertEqual(len(ran), times, value)

    def test_a_tool_cannot_push_the_key_along_the_header(self):
        p, b64 = b"P" * 32, lambda v: b"Basic " + base64.b64encode(v)
        self.assertTrue(gateway._put_in(b64(b"user:" + p), p, b"real"))
        for value in (b"Bearer  " + p, b64(b"user:more:" + p), b64(b"u" * 257 + b":" + p)):
            with self.assertRaises(Refused):
                gateway._put_in(value, p, b"real")

    def test_a_head_that_comes_byte_by_byte_ends(self):
        a, b = socket.socketpair()
        self.addCleanup(a.close)
        self.addCleanup(b.close)
        stop = threading.Event()

        def drip():
            while not stop.wait(0.02):
                with contextlib.suppress(OSError):
                    a.send(b"x")
        threading.Thread(target=drip, daemon=True).start()
        self.addCleanup(stop.set)
        with mock.patch.object(gateway, "HEAD_TIME", 0.3), self.assertRaises(TimeoutError):
            gateway._read_head(b)


class GuessTest(Case):
    """A service that repeats what it is sent must not tell a tool whether a guess at the key is right."""
    LETTERS = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"

    def setUp(self):
        super().setUp()
        over = mock.patch.object(gateway, "_over", set())
        over.start()
        self.addCleanup(over.stop)

    def test_guesses_at_the_next_character_come_back_as_they_were(self):
        secret = "4eC39HqLyjWDarjtT1zdp7dc"
        for start in ("sk_test_", "github_pat_", "sk-ant-api03-", ""):
            key = Key(start + secret)
            url = gateway.local(self.serve_body().url, {"Authorization": key})
            for known in range(9):
                body = " ".join(start + secret[:known] + c for c in self.LETTERS)
                status, text, _ = ask(url, "/", {"Authorization": f"Bearer {key.placeholder}"}, body.encode())
                self.assertEqual((status, text), (200, body), (start, known))

    def get(self, *a):
        """(status, text); 502 also for an answer that was cut off, as its head was at the tool already."""
        try:
            return ask(*a)[:2]
        except http.client.IncompleteRead:
            return 502, ""

    def serve_body(self):
        """A service that repeats the body."""
        service = self.serve()
        service.answer = lambda h, ok, body: (h.send_response(200), h.send_header("Content-Length", str(len(body))), h.end_headers(), h.wfile.write(body))
        return service

    def test_after_one_part_of_the_key_no_request_gets_an_answer(self):
        key = Key(KEY)
        service = self.serve_body()
        url = gateway.local(service.url, {"Authorization": key})
        other = gateway.local(self.serve_body().url, {"Authorization": key})   # the same key for another service
        auth = {"Authorization": f"Bearer {key.placeholder}"}
        self.assertEqual(ask(url, "/", auth, KEY.encode())[:2], (200, key.placeholder), "all of it is no guess")
        waiting = Answer(gateway.put_back([("x", key)], []), real={KEY.encode()})   # an answer that has begun
        waiting.feed(b"HTTP/1.1 200 OK\r\n\r\nhello ")
        self.assertEqual(self.get(url, "/", auth, KEY[:20].encode() + b" " + KEY[:21].encode())[0], 502)
        asked = len(service.asked)
        for u in (url, other):
            status, text, _ = ask(u, "/", auth, b"hello")
            self.assertEqual(status, 502)
            self.assertIn("not used again", text)
        self.assertEqual(len(service.asked), asked, "and the key does not go out")
        with self.assertRaises(gateway.Part):
            waiting.feed(b"more")

    def test_what_waits_does_not_say_whether_a_guess_is_right(self):
        key = Key(KEY)
        swaps = gateway.put_back([("x", key)], [])
        for right, wrong in (("sk_test_4eC39H", "sk_test_4eC39X"), ("4", "0"), ("jWDarjtT", "jWDarjtX")):
            sizes = []
            for guess in (right, wrong):
                a = Answer(swaps)
                a.feed(b"HTTP/1.1 200 OK\r\n\r\n")
                sizes.append([len(a.feed(x)) for x in (b"a " + guess.encode(), b"b" * 300, b"\n")])
            self.assertEqual(*sizes, right)

    def test_tokens_of_one_service_that_start_the_same(self):
        part = lambda d: base64.urlsafe_b64encode(json.dumps(d).encode()).rstrip(b"=").decode()   # noqa: E731
        public = part({"alg": "HS256", "typ": "JWT"}) + "." + part({"iss": "example", "role": "service"}) + "."
        key = Key(public + "q1W2e3R4t5Y6u7I8o9P0a1S2d3F4g5H6")
        self.assertTrue(key.placeholder.startswith(public.partition(".")[0] + "."))
        self.assertNotIn(public.split(".")[1], key.placeholder, "what it says about the user stays here")
        other = public + "Z9y8X7w6V5u4T3s2R1q0P9o8N7m6L5k4"
        url = gateway.local(self.serve_body().url, {"Authorization": key})
        self.assertEqual(ask(url, "/", {"Authorization": f"Bearer {key.placeholder}"}, other.encode())[:2], (200, other), "another token is not this key")
        swaps = lambda k: gateway.put_back([("x", Key(k))], [])   # noqa: E731
        for k, shown in (("sk-proj-a1B2c3D4e5F6a1B2" + "T3BlbkFJ" + "g7H8i9J0k1L2g7H8", "a1B2T3BlbkFJg7H8"), ("SG.aBcDeFgHiJkLmNoPqRsTuV." + "g7H8i9J0k1L2" * 3, "SG.aBcDeFgHiJkLmNoPqRsTuV.")):
            text = b"HTTP/1.1 200 OK\r\nContent-Length: 40\r\n\r\n" + shown.encode().ljust(40)
            self.assertIn(shown.encode(), Answer(swaps(k)).feed(text), "parts that are no secret")

    def test_no_way_to_send_the_key_lets_a_part_of_it_through(self):
        basic = lambda t: "Basic " + base64.b64encode(t.encode()).decode()   # noqa: E731
        for way in ("{}", "Bearer {}", "Basic {}", "token={}", basic("{}:"), basic(":{}"), basic("user:{}"), basic("{}:x")):
            with mock.patch.object(gateway, "_over", set()), mock.patch.object(gateway, "_keys", {}), mock.patch.object(gateway, "_local", {}):
                key = Key(KEY)
                service = self.serve_body()
                url = gateway.local(service.url, {"Authorization": key})
                mine = way.format(key.placeholder) if "{}" in way else basic(base64.b64decode(way[6:]).decode().format(key.placeholder))
                for part, status in ((KEY[:17], 200), (KEY, 200), (base64.b64encode(KEY.encode())[8:34].decode(), 502)):
                    self.assertEqual(self.get(url, "/", {"Authorization": mine}, f"{part} ".encode())[0], status, (mine, part))
                gateway._over.clear()
                self.assertEqual(self.get(url, "/", {"Authorization": mine}, f"{KEY[:28]} ".encode())[0], 502, mine)

    def test_a_key_of_few_kinds_of_characters_needs_a_longer_part(self):
        for real, n in (("0f1e2d3c4b5a69788796a5b4c3d2e1f0", 13), ("31415926535897932384626433832795", 15), ("q1w2e3r4t5y6u7i8o9p0a1s2d3f4g5h6", 11)):
            for enc in (lambda s: s, lambda s: base64.b64encode(s.encode()).decode()):
                least = n if enc(real) == real else -(-n * 4 // 3)
                for size, stops in ((least - 1, False), (least + 1, True)):
                    a = Answer(gateway.put_back([("x", Key(real))], []))
                    text = b"HTTP/1.1 200 OK\r\n\r\n" + enc(real)[4:4 + size].encode() + b" "
                    if stops:
                        with self.assertRaises(gateway.Part, msg=(real, size)):
                            a.feed(text)
                    else:
                        self.assertIn(enc(real)[4:4 + size].encode(), a.feed(text))

    def test_every_way_to_write_the_key_in_an_answer_cut_anywhere(self):
        rnd = random.Random(3)
        ways = (lambda s: s, lambda s: urllib.parse.quote(s, safe=""), lambda s: json.dumps(s)[1:-1].replace("/", "\\/"),
                lambda s: base64.b64encode(s.encode()).decode(), lambda s: base64.b64encode(f"user:{s}".encode()).decode(),
                lambda s: base64.urlsafe_b64encode(f"me:{s}:x".encode()).decode())
        for real in (KEY, "ab/cd+EF" * 5, "aB3" * 12, "correct-horse-battery-staple-7", "0f1e2d3c4b5a69788796a5b4c3d2e1f0", "SG.aBcDeFgHiJkLmNoPqRsTuV." + "g7/8i9+0k1L2" * 3):
            swaps = gateway.put_back([("x", Key(real))], [])
            for _ in range(150):
                text = "".join(rnd.choice(["hello ", "\n", "Zz9", real[-4:] + " ", "/", " ", rnd.choice(ways)(real) + rnd.choice([" ", "\n", '"'])]) for _ in range(6)).encode()
                once = Answer(swaps)
                want = once.feed(b"HTTP/1.1 200 OK\r\n\r\n" + text) + once.end()
                cuts = sorted(rnd.sample(range(len(text) + 1), min(len(text), rnd.randrange(1, 9))))
                a = Answer(swaps)
                got = a.feed(b"HTTP/1.1 200 OK\r\n\r\n") + b"".join(a.feed(text[x:y]) for x, y in zip([0, *cuts], [*cuts, len(text)])) + a.end()
                self.assertEqual((got, len(got.partition(b"\r\n\r\n")[2])), (want, len(text)), (text, cuts))
                for way in ways[:4]:
                    self.assertNotIn(way(real).encode(), got)


@unittest.skipUnless(shutil.which("openssl"), "needs openssl")
class CertificateTest(Case):
    def test_the_key_goes_only_to_a_service_whose_certificate_is_right(self):
        d = tempfile.mkdtemp(prefix="cert-")
        self.addCleanup(shutil.rmtree, d, True)
        service = self.serve()
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(certificate(d, "gw.example.test"))
        service.socket = ctx.wrap_socket(service.socket, server_side=True)
        service.handle_error = lambda *a: None
        key = Key(KEY)
        auth = {"Authorization": f"Bearer {key.placeholder}"}
        url = gateway.local(service.url.replace("http:", "https:"), {"Authorization": key})
        status, text, _ = ask(url, "/", auth)
        self.assertEqual((status, service.asked), (502, []))
        self.assertIn("certificate of 127.0.0.1 is not trusted", text)
        with mock.patch.dict(os.environ, {"NODE_EXTRA_CA_CERTS": os.path.join(d, "gw.example.test.pem.crt")}):   # a company's own
            self.assertEqual(ask(url, "/", auth)[:2], (200, "hello"))
            other = gateway.local(service.url.replace("http:", "https:").replace("127.0.0.1", "localhost"), {"Authorization": key})
            self.assertIn("certificate of localhost is not trusted", ask(other, "/", auth)[1], "right signer, wrong name")


class RenewedKeyTest(Case):
    def test_a_key_is_fetched_again_when_it_is_old_or_refused(self):
        n = iter(range(2, 9))
        key = Key("first-key-000000000000000001", lambda: f"first-key-00000000000000000{next(n)}", 60)
        self.assertEqual(key.now()[-1], "1")
        key.refused()
        self.assertEqual((key.now()[-1], key.now()[-1]), ("2", "2"))
        with mock.patch.object(gateway.time, "monotonic", lambda m=time.monotonic: m() + 61):
            self.assertEqual(key.now()[-1], "3")
        self.assertEqual(len(key.values), 3, "an answer may still repeat an old one")

    def test_a_service_that_says_401_gets_a_new_key_next_time(self):
        service = self.serve()
        key = Key("stale-key-0000000000000000", lambda: KEY, 600)
        url = gateway.local(service.url, {"Authorization": key})
        auth = {"Authorization": f"Bearer {key.placeholder}"}
        self.assertEqual([ask(url, "/", auth)[0] for _ in range(2)], [401, 200])

    def test_a_broken_helper_says_why(self):
        def broken():
            raise ValueError("its key helper exited 3")
        key = Key("stale-key-0000000000000000", broken)
        url = gateway.local("http://127.0.0.1:9", {"Authorization": key})
        self.assertEqual(ask(url, "/", {"Authorization": f"Bearer {key.placeholder}"})[:2], (502, "Practorum: its key helper exited 3\n"))


class AnswerTest(unittest.TestCase):
    def whole(self, data: bytes, swaps, step: int) -> bytes:
        a = Answer(swaps)
        return b"".join(a.feed(data[i:i + step]) for i in range(0, len(data), step)) + a.end()

    def test_an_answer_in_utf_16_is_refused(self):   # no form of the key here is in it
        for kind in (b"text/plain; charset=utf-16", b'application/json; charset="UTF-32LE"', b"text/html;charset=ucs-2",
                     b"text/plain; charset = 'utf-16'", b"text/plain; charset=utf-7", b"text/plain; charset=cp037",
                     b"text/plain; charset=utf-8; charset=utf-16", b"text/plain; xcharset=utf-8; charset*=utf-16''x",
                     b"text/plain; charset*=utf-8''utf-16", b"text/plain; charset*0=utf-; charset*1=16", b"text/plain; charset*0*=utf-8''utf-16"):
            with self.assertRaises(Refused):
                Answer([]).feed(b"HTTP/1.1 200 OK\r\nContent-Type: " + kind + b"\r\n\r\n")
        for kind in (b"text/plain; charset=utf-8", b'application/json; charset="UTF-8"', b"text/html; charset=ISO-8859-1", b"text/plain"):
            self.assertTrue(Answer([]).feed(b"HTTP/1.1 200 OK\r\nContent-Type: " + kind + b"\r\n\r\n"))

    def test_the_same_result_for_every_way_the_network_cuts_it(self):
        swaps = [(b"SECRETKEY", b"placehold", b"?????????", 9)]
        head = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nX: SECRETKEY\r\n"
        shown = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nX: placehold\r\n"
        body, want = b"SECSECRETKEY SECRETKE", b"SECplacehold SECRETKE"
        for step in (1, 2, 3, 7, 1000):
            self.assertEqual(self.whole(head + b"Content-Length: 21\r\n\r\n" + body, swaps, step),
                             shown + b"Content-Length: 21\r\nConnection: close\r\n\r\n" + want)
            self.assertEqual(self.whole(head + b"\r\n" + body, swaps, step), shown + b"Connection: close\r\n\r\n" + want)
            got = self.whole(head + b"Transfer-Encoding: chunked\r\n\r\n6\r\nSECSEC\r\nf;x=y\r\nRETKEY SECRETKE\r\n0\r\n\r\n", swaps, step)
            h, _, chunks = got.partition(b"close\r\n\r\n")
            self.assertTrue(h.startswith(shown))
            text = b""
            while chunks:
                size, _, chunks = chunks.partition(b"\r\n")
                n = int(size, 16)
                text, chunks = text + chunks[:n], chunks[n + 2:]
            self.assertEqual(text, want)

    def test_answers_that_cannot_be_read_are_refused(self):
        for bad in (b"hello\r\n\r\n", b"HTTP/1.1 101 Switching\r\n\r\n", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, chunked\r\n\r\n",
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n", b"x" * (70 << 10),
                    b"HTTP/1.1 200 OK\r\nContent-Encoding:\r\n gzip\r\n\r\n", b"HTTP/1.1 200 OK\r\nA: b\nContent-Encoding: gzip\r\n\r\n"):
            with self.assertRaises(Refused):
                self.whole(bad, [], 65536)


if __name__ == "__main__":
    unittest.main()
