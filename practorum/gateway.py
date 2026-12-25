"""Keys the agent never holds: it gets a placeholder, and this process puts the real key into the request on its way out.

    agent CLI (placeholder)  --http://127.0.0.1:<port>-->  here (real key)  --TLS-->  the service

`local` gives the address on this computer that stands for one service: a model source (providers.py) or a remote
connector (connectors.py). It answers only to a request that carries the placeholder, so another program on this
computer cannot use the key.

`hide` is for the run secrets hidden from the agent (runsecrets.py), whose services the tools call by their own address:
the sandbox's proxy (sandbox.py) opens the TLS of exactly their hosts, with a certificate made for this run that only the
run's own commands are told to trust (`variables`). A tool that does not trust it gets no answer, and never the key.

The rules of every exchange:

- The key goes only to the service it belongs to, only into its one header (inside `Basic` too), never into a URL or a body.
- In that header the placeholder stands where a key stands, with no text of the tool's own around it: a service that repeats a
  part of the header, as many do for a wrong key, would let the tool choose which part of the key it sees.
- The service's own certificate is checked as always.
- The request names the right host, once, in plain header lines; else it is refused (421, 400): a front server shared by
  several services could pass the key to another one.
- HTTP/1.1, one request per connection, so nothing after the first one needs reading.
- The answer comes uncompressed and whole, and where it repeats the key, the placeholder goes back in. An answer with only a part of
  the key ends there, and the key is not used again: a service that repeats what a tool sends would else tell it, guess by guess,
  which characters are right. For the same reason how long an answer waits here does not depend on the key.

A key lives in this process's memory only, and a placeholder is worth nothing once the process ends.
"""
from __future__ import annotations
import atexit
import base64
import binascii
import contextlib
import http.client
import ipaddress
import math
import os
import re
import resource
import secrets
import select
import shlex
import shutil
import socket
import socketserver
import ssl
import string
import subprocess
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Callable

Origin = tuple[str, str, int]   # ("https", "api.example.com", 443)

_ALNUM = string.ascii_letters + string.digits
# the starts that say what kind of key it is. Only known ones: the start of another key may be a part of its secret
_START = re.compile(r"[spr]k_(?:test|live)_|whsec_|gh[a-z]_|github_pat_|glpat-|sk-(?:[a-z]{3,7}\d{0,2}-){0,2}|xox[a-z]-|lin_(?:api|oauth)_|"
                    r"npm_|pypi-|hf_|shp[a-z]{2}_|SG\.|AIza|phc_|re_|eyJ[\w-]+\.")
# more that is no secret, as a service shows it or has it in every key: all of a JWT but its signature, an id, a fixed middle, and
# the account's id (`acct_…`), which Stripe has in its long keys and in many answers
_OPEN = re.compile(r"^(?:eyJ[\w-]+\.){2}|^SG\.[\w-]+\.|T3BlbkFJ|^[spr]k_(?:test|live)_5[A-Za-z0-9]{16}(?=[A-Za-z0-9]{60})")
RANDOM_MIN = 20    # random characters a placeholder needs, so that nobody guesses it
PUT_BACK_MIN = 8   # a shorter key, or word of one, is not put back in answers: it would change ordinary words
# a part of a key in an answer counts from this many secret characters on: the last 4, which many services show, and as many more
# as make 35 bits. No answer is long enough to hold that many guesses
SHOWN, GUESS_BITS = 4, 35
MANY = 128         # connections each server here holds at once; the next one waits. One takes two files of this process
HEAD_MAX = 64 * 1024
HEAD_TIME = 30.0   # seconds for all of a request's head: a program that sends it byte by byte holds a connection no longer
BUFFER = 1 << 20
IDLE = 1800.0      # seconds an exchange may be silent: a model may think for long before it answers


def shaped(key: str) -> str | None:
    """A placeholder that looks like `key`: its length, its start (`sk_test_`), its punctuation in the same places (so
    each way to escape it keeps the length too); None for a key too short to hide, or not one plain word."""
    if not re.fullmatch(r"[!-~]+", key):
        return None
    m = _START.match(key)
    at = m.end() if m else 0
    if sum(c in _ALNUM for c in key[at:]) < RANDOM_MIN:
        at = 0
    if sum(c in _ALNUM for c in key[at:]) < RANDOM_MIN:
        return None
    return key[:at] + "".join(secrets.choice(_ALNUM) if c in _ALNUM else c for c in key[at:])


class Key:
    """One key this process holds, with the placeholder that stands for it. `get` gives a new one once this one is
    `life` seconds old or the service refused it (a key helper, a connector's sign-in)."""
    def __init__(self, value: str, get: Callable[[], str] | None = None, life: float = 0.0):
        self.values = [value]   # the last one is in use; an answer may still repeat an older one
        self.placeholder = shaped(value) or "practorum-" + "".join(secrets.choice(_ALNUM) for _ in range(32))
        self.uses = 0   # the requests it went out with
        self._get, self._life, self._end = get, life, time.monotonic() + life
        self._lock = threading.Lock()

    def now(self) -> str:
        if self._get is None:
            return self.values[-1]
        with self._lock:
            if time.monotonic() >= self._end:
                value = self._get()
                self._end = time.monotonic() + self._life
                if value != self.values[-1]:
                    self.values = [*self.values[-4:], value]
            return self.values[-1]

    def refused(self) -> None:
        self._end = 0.0


_lock = threading.Lock()
_keys: dict[Origin, list[tuple[str, Key]]] = {}   # what goes to each service: (header in lower case, key)
_local: dict[Origin, "_Server"] = {}


def _more_files() -> None:
    """Room for MANY connections on each server: macOS starts an app's programs with 256 files. Not more than 1024, as
    `select` takes no file above that."""
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    want = 1024 if hard == resource.RLIM_INFINITY else min(hard, 1024)
    if soft != resource.RLIM_INFINITY and soft < want:
        with contextlib.suppress(OSError, ValueError):
            resource.setrlimit(resource.RLIMIT_NOFILE, (want, hard))


class Server(socketserver.ThreadingTCPServer):
    daemon_threads = True
    request_queue_size = 128   # one connection per request: a client may open many at once

    def __init__(self, *args):
        _more_files()
        self._free = threading.BoundedSemaphore(MANY)
        super().__init__(*args)

    def process_request(self, request, client_address):
        self._free.acquire()
        super().process_request(request, client_address)

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self._free.release()

    def handle_error(self, request, client_address):
        pass   # a tool that hung up; nothing about a request is printed


class _Server(Server):
    origin: Origin


class _Local(socketserver.BaseRequestHandler):
    def handle(self):
        port = self.server.server_address[1]
        exchange(self.request, self.server.origin, {f"127.0.0.1:{port}", f"localhost:{port}"}, f"http://127.0.0.1:{port}")


def origin(url: str) -> Origin:
    u = urllib.parse.urlsplit(url)
    if u.scheme not in ("http", "https") or not u.hostname or u.username is not None:
        raise ValueError(f"{url!r} is not an http(s) address")
    return u.scheme, u.hostname, u.port or (443 if u.scheme == "https" else 80)


def local(url: str, keys: dict[str, Key]) -> str:
    """The address on this computer that stands for `url`: a request there whose header (the names in `keys`) holds the
    key's placeholder goes on to `url` with the key."""
    to = origin(url)
    with _lock:
        _keys.setdefault(to, []).extend((h.lower(), k) for h, k in keys.items())
        if to not in _local:
            srv = _Server(("127.0.0.1", 0), _Local)
            srv.origin = to
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            _local[to] = srv
        port = _local[to].server_address[1]
    u = urllib.parse.urlsplit(url)
    return urllib.parse.urlunsplit(("http", f"127.0.0.1:{port}", u.path, u.query, ""))


def real_host(url: str) -> str | None:
    """"host:port" of the service a local address stands for; None for any other address."""
    with _lock:
        return next((f"{o[1]}:{o[2]}" for o, s in _local.items() if url.startswith(f"http://127.0.0.1:{s.server_address[1]}/")
                     or url == f"http://127.0.0.1:{s.server_address[1]}"), None)


def no_proxy() -> dict[str, str]:
    """What keeps a program off the proxy of the user's environment on its way to a local address; {} when neither is there."""
    if not _local or not urllib.request.getproxies_environment():
        return {}
    had = os.environ.get("no_proxy") or os.environ.get("NO_PROXY") or ""
    return dict.fromkeys(("NO_PROXY", "no_proxy"), ",".join(x for x in (had, "127.0.0.1") if x))


def ports(hosts) -> list[int]:
    """The ports of the local addresses that stand for services among `hosts` ("host:port" each)."""
    with _lock:
        return [s.server_address[1] for o, s in _local.items() if f"{o[1]}:{o[2]}" in hosts]


class Refused(Exception):
    told = False   # whether a part of the answer is at the tool already

    def __init__(self, code: int, text: str):
        super().__init__(text)
        self.code = code


def _netloc(to: Origin) -> str:
    host = f"[{to[1]}]" if ":" in to[1] else to[1]
    return host if to[2] == (443 if to[0] == "https" else 80) else f"{host}:{to[2]}"


# ---------- the request ----------

_NAME = re.compile(rb"[!#$%&'*+.^_`|~0-9A-Za-z-]+")
_REQUEST = re.compile(rb"[A-Z]{1,20} (/[!-~\x80-\xff]*) HTTP/1\.[01]")
# what belongs to one connection, what would bring an answer that cannot be read through, and ours instead; another way to
# write the answer (UTF-16), which nothing here would see the key in; and (`_OTHER_HOST`) any name with another host in it, as
# a front server may send the request there. Some servers read `_` as `-`
_DROPPED = {b"connection", b"keep-alive", b"proxy-connection", b"proxy-authorization", b"upgrade", b"http2-settings", b"te",
            b"accept-encoding", b"accept-charset"}
_OTHER_HOST = re.compile(rb"host|forwarded|x-original-")


def _basic(value: bytes) -> bytes | None:
    """What a `Basic` header value holds, else None."""
    scheme, _, rest = value.partition(b" ")
    if scheme.lower() != b"basic":
        return None
    try:
        return base64.b64decode(rest.strip(), validate=True)
    except (binascii.Error, ValueError):
        return None


# what may stand around a placeholder: `P`, `Bearer P`, `Token token="P"`
_ALONE = rb"(?:[A-Za-z][A-Za-z0-9_-]{0,19} )?(?:[A-Za-z][A-Za-z0-9_-]{0,19}=)?(\"?)%s\1"


def _put_in(value: bytes, mine: bytes, real: bytes) -> bytes | None:
    """A header value with the key `real` in place of its placeholder `mine`; None when that is not in it. Refused when it is
    not there as a key is, so that no tool can move the key to the part of the header a service repeats."""
    plain = None if mine in value else _basic(value)
    if mine not in (value if plain is None else plain):
        return None
    if plain is None:
        if re.fullmatch(_ALONE % re.escape(mine), value):
            return value.replace(mine, real)
    elif plain.count(mine) == 1 and (plain.startswith(mine + b":") or re.fullmatch(rb"[^:]{0,256}:" + re.escape(mine), plain)):
        return b"Basic " + base64.b64encode(plain.replace(mine, real))
    raise Refused(400, "this request has more than the placeholder where the key goes. Send it alone, after one word such as "
                       "Bearer, or as the user or the password of Basic")


def request_head(head: bytes, to: Origin, hosts: set[str], keys: list[tuple[str, Key]]) -> tuple[bytes, list[Key], list]:
    """(the head the service gets, the keys put into it, [(what went out, what the tool sent)]) for a request's head."""
    lines = head.split(b"\r\n")
    if not _REQUEST.fullmatch(lines[0]) or re.search(rb"[\r\n\0]", b"".join(lines)):
        raise Refused(400, "this request cannot be read")
    out, used, pairs, seen = [], [], [], {}
    mine_ = {h.encode().replace(b"_", b"-") for h, _ in keys}   # the keys' headers, as `same` is
    for line in lines[1:]:
        name, colon, value = line.partition(b":")
        low, value = name.lower(), value.strip(b" \t")
        same = low.replace(b"_", b"-")
        if not colon or not _NAME.fullmatch(name):   # a folded line starts with a space
            raise Refused(400, "this request has a header line that cannot be read")
        seen.setdefault(same, []).append(value)
        if same == b"host" or same in _DROPPED or (_OTHER_HOST.search(same) and same not in mine_):
            continue
        sent = value
        for header, key in keys:
            if header.encode() != low:
                continue
            mine = key.placeholder.encode()
            if _put_in(value, mine, mine) is None:   # before `now`, which may run the user's key helper
                continue
            real = key.now().encode()
            new = _put_in(value, mine, real)
            if re.search(rb"[\x00-\x1f\x7f]", real):
                raise Refused(502, "the key cannot be sent in a header")
            if new.startswith(b"Basic ") and real not in new:   # in an answer it goes back to what the tool sent
                pairs.append((new[6:], sent.partition(b" ")[2].strip()))
            value = new
            used.append(key)
        out.append(name + b": " + value)
    if used and any(len(seen.get(h, [])) > 1 for h in mine_):
        raise Refused(400, "this request has the header of the key twice")
    if [h.decode("latin-1").lower() for h in seen.get(b"host", [])] not in [[h] for h in hosts]:
        raise Refused(421, "this request names another host than the one it was sent to")
    length, coding = seen.get(b"content-length", []), seen.get(b"transfer-encoding", [])
    if len(length) + len(coding) > 1 or any(not x.isdigit() for x in length) or any(x.lower() != b"chunked" for x in coding):
        raise Refused(400, "this request does not say clearly how long it is")
    if used:   # a part of an answer could hold a part of the key, which nothing would recognize
        out = [h for h in out if not h.lower().startswith((b"range:", b"if-range:", b"request-range:"))]
    return b"\r\n".join([lines[0], b"Host: " + _netloc(to).encode(), *out, b"Accept-Encoding: identity", b"Connection: close",
                         b"", b""]), used, pairs


# ---------- the answer ----------

# ways to write text in which a key's characters are the same bytes as in ASCII; an answer in another one is refused
_ASCII = re.compile(rb"utf-?8|(?:us-)?ascii|iso-?8859-\d+|latin-?\d|(?:windows|cp)-?125\d|shift_jis|sjis|euc-\w+|gb2312|gbk|gb18030|big5|koi8-\w")

_HTML = {b"&": b"&amp;", b"<": b"&lt;", b">": b"&gt;", b'"': b"&quot;", b"'": b"&#39;", b"/": b"&#x2F;", b"+": b"&#x2B;",
         b"=": b"&#x3D;", b"`": b"&#x60;"}


def _unlike(real: bytes) -> tuple[bytes, bytes, int]:
    """(`real` with another letter for each secret one, the same with all bits of those turned, for base64, and how many secret
    characters of it are a part of it): where a form of `real` differs from that form of these, it tells something."""
    text = real.decode("latin-1")
    m = _START.match(text)
    open_ = {i for f in ([m] if m and sum(c in _ALNUM for c in text[m.end():]) >= RANDOM_MIN else []) + [*_OPEN.finditer(text)]
             for i in range(*f.span())}
    secret = {i for i, c in enumerate(text) if c in _ALNUM and i not in open_}
    kinds = {text[i] for i in secret}
    size = next((len(s) for s in (string.digits, "0123456789abcdef", "0123456789ABCDEF", string.ascii_lowercase + string.digits,
                                  string.ascii_uppercase + string.digits) if kinds <= set(s)), len(_ALNUM))
    least = len(real) if len(secret) < RANDOM_MIN and b" " not in real else SHOWN + math.ceil(GUESS_BITS / math.log2(size))
    return (bytes((81 if c != 81 else 82) if i in secret else c for i, c in enumerate(real)),
            bytes(c ^ 255 if i in secret else c for i, c in enumerate(real)), least)


Swap = tuple[bytes, bytes, bytes, int]   # (a way a key may be written, what goes there, `_unlike` in that way, its least)


def _forms(real: bytes, shown: bytes, whole: bool = False) -> list[Swap]:
    """The ways `real` may be written in an answer, each with what goes there instead, of the same length. `whole`: a part of
    it tells nothing."""
    def escaped(v: bytes) -> list[bytes]:
        q, path = (urllib.parse.quote_from_bytes(v, safe=x).encode() for x in ("", "/"))
        low = lambda x: re.sub(rb"%..", lambda m: m[0].lower(), x)   # noqa: E731
        js = re.sub(rb"[^\w.-]", lambda m: b"\\u%04X" % ord(m[0]), v)
        return [v, v.replace(b"/", b"\\/"), q, low(q), path, low(path), q.replace(b"%", b"%25"), js,
                re.sub(rb"\\u....", lambda m: m[0].lower(), js), re.sub(rb"[&<>\"'/+=`]", lambda m: _HTML[m[0]], v)]

    def in_base64(v: bytes) -> list[bytes]:
        out = []
        for before in range(3):   # after any other text: only the characters that hold nothing of that text
            x = base64.b64encode(b"\0" * before + v).rstrip(b"=")
            x = x[-(-8 * before // 6):(len(v) + before) * 8 // 6]
            out += [x, x.translate(bytes.maketrans(b"+/", b"-_"))]
        return out
    other, turned, least = _unlike(real)
    whole = whole or least == len(real)
    return [(a, b if len(a) == len(b) else b"*" * len(a), c, len(a) if whole else n)
            for way, unlike, n in ((escaped, other, least), (in_base64, turned, math.ceil(least * 4 / 3)))   # 3 characters are 4 there
            for a, b, c in zip(way(real), way(shown), way(unlike))]


def put_back(keys: list[tuple[str, Key]], pairs: list) -> list[Swap]:
    """What to replace in an answer of the service that has `keys`."""
    swaps = [s for _, k in keys for v in k.values if len(v) >= PUT_BACK_MIN for s in _forms(v.encode(), k.placeholder.encode())]
    # a `Basic` value also holds what the tool itself put beside the key: a part of the key in it is found as the key's own
    swaps += [s for x, y in pairs for s in _forms(x, y, True)]
    # the password in a `Basic` key, as a service may show it decoded
    for plain in (_basic(b"Basic " + v.encode()) or b"" for _, k in keys for v in k.values):
        word = plain.partition(b":")[2]
        if len(word) >= PUT_BACK_MIN and re.fullmatch(rb"[ -~]+", plain):
            swaps += _forms(word, b"*" * len(word))
    return list({s[0]: s for s in reversed(swaps)}.values())


_over: set[bytes] = set()   # the keys an answer held a part of


class Part(Refused):
    def __init__(self):
        super().__init__(502, "an answer of this service had a part of the key in it, so the key is not used again in this run")


def _word(a: bytes, x: int, y: int) -> bool:
    """Whether `a[x:y]` is one whole word of a value of several (`Custom id=abcdefgh, key='k1k2k3k4k5'`)."""
    if b" " not in a or y - x < PUT_BACK_MIN or b" " in a[x:y].strip():
        return False
    return not any(0 < n < len(a) and chr(a[n - 1]) in _ALNUM and chr(a[n]) in _ALNUM for n in (x, y))


class Answer:
    """A service's answer on its way to the tool, fed as it comes. Where its head or its body has one of the `swaps`, the other
    text goes there, in place, as both have the same length. With only a part of one it ends (`Part`), and so does every later
    answer for the `real` keys. What waits is a tail of characters that a key may have, whether it is like this key or not."""
    def __init__(self, swaps: list[Swap], moved: tuple[str, str] | None = None, real: set[bytes] = frozenset()):
        self.swaps, self.moved, self.real = swaps, moved, real
        self._longest = max((len(a) for a, *_ in swaps), default=0)
        self._kinds = {*_ALNUM.encode(), *(c for a, *_ in swaps for c in a)}
        self.status = 0
        self._in, self._held, self._state, self._left, self._events = b"", b"", "head", 0, False
        self._begun, self._fresh = b"", True   # an event stream's short unfinished line; whether what follows begins a line

    def feed(self, data: bytes) -> bytes:
        self._in += data
        out = b""
        while self._in and self._state != "done":
            before = len(self._in), self._state
            out += getattr(self, "_" + self._state)()
            if (len(self._in), self._state) == before:
                break   # more has to come
        return out

    def end(self) -> bytes:
        """The service closed the connection: what was held back."""
        return self._body(b"", True) if self._state == "rest" else b""

    def _swap(self, data: bytes, last: bool = False) -> bytes:
        if self.real & _over:
            raise Part
        data = self._held + data
        out, whole, parts = bytearray(data), set(), set()
        for a, b, other, least in self.swaps:
            step = (PUT_BACK_MIN if b" " in a else least) - 3
            for i in range(0, len(a) - 3, step):   # each piece of that many bytes has one of these 4 whole
                part, at = a[i:i + 4], -1
                while (at := data.find(part, at + 1)) >= 0:
                    zero, start, end = at - i, at, at + 4   # `zero`: where all of `a` would start
                    while start and start > zero and data[start - 1] == a[start - 1 - zero]:
                        start -= 1
                    while end < len(data) and end < zero + len(a) and data[end] == a[end - zero]:
                        end += 1
                    x, y = start - zero, end - zero
                    if y - x == len(a) or _word(a, x, y):
                        out[start:end] = b[x:y]
                        whole.add((start, end))
                    elif end == len(data) and not last:
                        whole.add((start, end))   # more of it may come: it waits, as all of it is in the tail below
                    else:
                        if sum(m != n for m, n in zip(a[x:y], other[x:y])) >= least:   # the rest of it is no secret
                            parts.add((start, end))
                        for kind in (b"[^ ]", b"[A-Za-z0-9]") if b" " in a else ():   # a whole word, and a bit more
                            for m in re.finditer(kind + b"{%d,}" % PUT_BACK_MIN, a):
                                if not x <= m.start() < m.end() <= y:
                                    continue
                                out[zero + m.start():zero + m.end()] = b[m.start():m.end()]
                                whole.add((zero + m.start(), zero + m.end()))
        if any(not any(s <= x and y <= e for s, e in whole) for x, y in parts):
            _over.update(self.real)
            raise Part
        keep = 0
        while not last and keep < min(self._longest, len(data)) and data[-1 - keep] in self._kinds:
            keep += 1
        cut = len(data) - keep
        for start, end in sorted(whole, reverse=True):   # never through one
            cut = start if start < cut < end else cut
        self._held = data[cut:]
        return bytes(out[:cut])

    def _line(self, end: bytes) -> bytes | None:
        line, found, rest = self._in.partition(end)
        if not found:
            if len(self._in) > HEAD_MAX:
                raise Refused(502, "the service's answer cannot be read")
            return None
        self._in = rest
        return line

    def _head(self) -> bytes:
        head = self._line(b"\r\n\r\n")
        if head is None:
            return b""
        lines = self._swap(head, True).split(b"\r\n")
        m = re.match(rb"HTTP/1\.[01] (\d{3})", lines[0])
        # a folded line or a line end of another kind: a tool could read a header there that is not seen here
        if not m or m[1] == b"101" or any(x[:1] in (b" ", b"\t") or b"\r" in x or b"\n" in x for x in lines):
            raise Refused(502, "the service's answer cannot be read")
        status = int(m[1])
        if status < 200:   # 100 Continue: the real one follows
            return b"\r\n".join(lines) + b"\r\n\r\n"
        self.status, self._state, self._left = status, "rest", -1
        out, chunked = [b"HTTP/1.1" + lines[0][8:]], False
        for line in lines[1:]:
            name, _, value = line.partition(b":")
            low, value = name.strip().lower(), value.strip()
            if low == b"content-encoding" and value.lower() not in (b"", b"identity"):
                raise Refused(502, "the service sent a compressed answer, which cannot be checked for the key")
            if low == b"transfer-encoding":
                if value.lower() != b"chunked":
                    raise Refused(502, "the service's answer cannot be read")
                chunked = True
            elif low == b"content-length" and value.isdigit():
                self._left = int(value)
            elif low in (b"connection", b"keep-alive", b"content-length", b"trailer"):
                continue
            elif low == b"location" and self.moved and (value + b"/").startswith(self.moved[0].encode() + b"/"):
                line = name + b": " + self.moved[1].encode() + value[len(self.moved[0]):]
            charsets = re.findall(rb"charset\s*(\*|=\s*[\"']?([^\"';,\s]*))", value.lower()) if low == b"content-type" else []
            if any(x == b"*" or not _ASCII.fullmatch(c) for x, c in charsets):   # every one, and none in parts (`charset*0=`)
                raise Refused(502, "the service's answer is written in a way (UTF-16) that cannot be checked for the key")
            self._events |= low == b"content-type" and value.lower().startswith(b"text/event-stream")
            out.append(line)
        if chunked:
            self._state, out = "size", [x for x in out if not x.lower().startswith(b"content-length:")]
        return b"\r\n".join([*out, b"Connection: close", b"", b""])

    def _body(self, data: bytes, last: bool = False) -> bytes:
        if self._events and self.moved:   # the older event stream names the address to post to
            old, new = (x.encode() for x in self.moved)
            data, self._begun = self._begun + data, b""
            cut = max(data.rfind(b"\n"), data.rfind(b"\r")) + 1
            if not last and (cut or self._fresh) and len(data) - cut <= len(b"data: ") + len(old):
                data, self._begun = data[:cut], data[cut:]   # it may still become that address
            data, middle = (b"" if self._fresh else b"-") + data, not self._fresh
            data = re.sub(rb"(?<![^\r\n])(data: ?)" + re.escape(old) + rb"(?=/)", lambda m: m[1] + new, data)[middle:]
            self._fresh = data[-1:] in (b"\r", b"\n") if data else self._fresh
        return self._swap(data, last)

    def _rest(self) -> bytes:
        data, self._in = self._in, b""
        if self._left < 0:   # up to the end of the connection
            return self._body(data)
        data = data[:self._left]
        self._left -= len(data)
        if not self._left:
            self._state = "done"
        return self._body(data, not self._left)

    def _size(self) -> bytes:
        line = self._line(b"\r\n")
        if line is None:
            return b""
        size = line.partition(b";")[0].strip()
        if not re.fullmatch(rb"[0-9a-fA-F]{1,15}", size):
            raise Refused(502, "the service's answer cannot be read")
        self._left = int(size, 16)
        self._state = "data" if self._left else "done"
        return b"" if self._left else _chunk(self._body(b"", True)) + b"0\r\n\r\n"

    def _data(self) -> bytes:
        data, self._in = self._in[:self._left], self._in[self._left:]
        self._left -= len(data)
        if not self._left:
            self._state = "gap"
        return _chunk(self._body(data))

    def _gap(self) -> bytes:   # the line end after a chunk
        if len(self._in) >= 2:
            if self._in[:2] != b"\r\n":
                raise Refused(502, "the service's answer cannot be read")
            self._in, self._state = self._in[2:], "size"
        return b""


def _chunk(data: bytes) -> bytes:
    return b"%x\r\n%s\r\n" % (len(data), data) if data else b""


# ---------- both sides ----------

# the variables that name a file of certificates, for one tool or the other: a user names a company's own there
_CA_VARS = ("SSL_CERT_FILE", "REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE", "GIT_SSL_CAINFO", "PIP_CERT", "CARGO_HTTP_CAINFO",
            "NODE_EXTRA_CA_CERTS", "CODEX_CA_CERTIFICATE")


def _context() -> ssl.SSLContext:
    """Checks a service's certificate against this computer's roots and the files the user's own variables name."""
    ctx = ssl.create_default_context()
    for f in ["/etc/ssl/cert.pem"] * (not ctx.cert_store_stats()["x509_ca"]) + [os.environ.get(v, "") for v in _CA_VARS]:
        if os.path.isfile(f):
            try:
                ctx.load_verify_locations(f)
            except (OSError, ssl.SSLError):
                pass   # a tool that reads this variable says so itself
    ctx.set_alpn_protocols(["http/1.1"])
    return ctx


def raw(host: str, port: int, scheme: str = "https", timeout: float = 15.0) -> socket.socket:
    """A plain connection to `host`, through the proxy the user's environment names for `scheme` when it names one."""
    proxy = "" if urllib.request.proxy_bypass_environment(f"{host}:{port}") or host in ("localhost", "127.0.0.1", "::1") \
        else urllib.request.getproxies_environment().get(scheme, "")
    try:
        if not proxy:
            return socket.create_connection((host, port), timeout)
        p = urllib.parse.urlsplit(proxy if "://" in proxy else f"http://{proxy}")
        if p.scheme != "http" or not p.hostname:
            raise Refused(502, f"the proxy in your environment is not an http:// one, so {host} cannot be reached through it")
        c = http.client.HTTPConnection(p.hostname, p.port or 80, timeout=timeout)
        user = f"{urllib.parse.unquote(p.username)}:{urllib.parse.unquote(p.password or '')}" if p.username else ""
        c.set_tunnel(host, port, {"Proxy-Authorization": "Basic " + base64.b64encode(user.encode()).decode()} if user else {})
        c.connect()
        return c.sock
    except (OSError, http.client.HTTPException) as e:
        raise Refused(502, f"{host} cannot be reached: {e}") from None


def connect(to: Origin) -> socket.socket:
    """A connection to the service, its certificate checked."""
    scheme, host, port = to
    c = raw(host, port, scheme)
    if scheme != "https":
        return c
    try:
        return _context().wrap_socket(c, server_hostname=host)
    except OSError as e:
        c.close()
        why = f"the certificate of {host} is not trusted: {e.verify_message}" if isinstance(e, ssl.SSLCertVerificationError) \
            else f"{host} cannot be reached: {e}"
        raise Refused(502, why) from None


def _read_head(c: socket.socket) -> tuple[bytes, bytes] | None:
    """(a request's head, what came after it); None when the tool hung up first."""
    got, end = b"", time.monotonic() + HEAD_TIME
    while b"\r\n\r\n" not in got:
        c.settimeout(max(end - time.monotonic(), 0.01))
        if len(got) > HEAD_MAX:
            raise Refused(431, "this request's head is too large")
        part = c.recv(16384)
        if not part:
            return None
        got += part
    head, _, rest = got.partition(b"\r\n\r\n")
    return head, rest


def say(c: socket.socket, code: int, text: str) -> None:
    body = f"Practorum: {text}\n".encode()
    c.settimeout(30)
    c.sendall(b"HTTP/1.1 %d %s\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s"
              % (code, http.client.responses.get(code, "Refused").encode(), len(body), body))


# ---------- the hosts of hidden run secrets ----------

class Opening:
    """What this process hides from its run: `placeholders` {name: placeholder}, `hosts` {"host:port": {name: key}}."""
    def __init__(self, placeholders: dict[str, str], hosts: dict[str, dict[str, Key]], context: ssl.SSLContext, file: str):
        self.placeholders, self.hosts, self.context, self.file = placeholders, hosts, context, file
        self.refused: list[dict] = []
        self.tell: Callable[[dict], None] = lambda record: None   # the run's own records

    def used(self) -> list[dict]:
        return [{"event": "hidden_secret", "name": n, "host": h.removesuffix(":443"), "status": "used", "times": k.uses}
                for h, keys in self.hosts.items() for n, k in keys.items() if k.uses]


opening: Opening | None = None
PLACEHOLDERS = "PRACTORUM_PLACEHOLDERS"   # the engine's environment has them under this name, the run's commands under their own


def hide(secrets_: dict[str, tuple[str, list[str], str]]) -> None:
    """Keep these run secrets from the run's commands: {name: (value, ["host:port", ...], header)}. They get the
    placeholders, and a request of theirs to one of the hosts gets the key. ValueError when that cannot be done."""
    global opening
    hosts: dict[str, dict[str, Key]] = {}
    places, found = {}, []
    for name, (value, at, header) in secrets_.items():
        places[name] = shaped(value)
        if places[name] is None:
            raise ValueError(f"{name} is too short to hide, or is not one plain word")
        for h in at:
            key = Key(value)   # one for each host, so that its uses are counted there
            key.placeholder = places[name]
            hosts.setdefault(h, {})[name] = key
            found.append((("https", *_split(h)), header.lower(), key))
    context, file = _certificate(list(hosts))
    with _lock:
        for to, header, key in found:
            _keys.setdefault(to, []).append((header, key))
    opening = Opening(places, hosts, context, file)
    os.environ[PLACEHOLDERS] = "export " + " ".join(f"{n}={shlex.quote(p)}" for n, p in places.items())


def _split(host_port: str) -> tuple[str, int]:
    host, _, port = host_port.rpartition(":")
    return host, int(port)


def _openssl(*args: str, key: bytes = b"") -> bytes:
    """What openssl prints. A private key goes in and comes out on a pipe: no file ever holds one."""
    tool = "/usr/bin/openssl" if os.access("/usr/bin/openssl", os.X_OK) else shutil.which("openssl")
    if not tool:
        raise ValueError("openssl is not installed, and hiding a secret needs it")
    try:
        r = subprocess.run([tool, *args], input=key, capture_output=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise ValueError(f"openssl could not be run: {e}") from None
    if r.returncode or not r.stdout:
        raise ValueError("openssl could not make a certificate: " + " ".join(r.stderr.decode("utf-8", "replace").split())[-200:])
    return r.stdout


def _certificate(hosts: list[str]) -> tuple[ssl.SSLContext, str]:
    """(the TLS side for exactly these hosts, the file of the certificates the run's commands trust). The key that signs is
    made, used once and dropped here, so nothing can sign for another host; the other key stays in this process."""
    from .connectors import hidden_dir, private_dir
    names = []
    for h in sorted({_split(h)[0] for h in hosts}):
        try:
            names.append(f"IP:{ipaddress.ip_address(h)}")
        except ValueError:
            names.append(f"DNS:{h}")
    conf = ("[req]\ndistinguished_name=dn\nprompt=no\n[dn]\nCN=Practorum, this run only\n"
            "[ca]\nbasicConstraints=critical,CA:TRUE,pathlen:0\nkeyUsage=critical,keyCertSign\nsubjectKeyIdentifier=hash\n"
            "[leaf]\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n"
            f"subjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid\nsubjectAltName={','.join(names)}\n")
    new = ("ecparam", "-genkey", "-name", "prime256v1", "-noout")
    # 30 days: a run may wait long for its user or a usage limit, and the key ends with this process anyway
    days = ("-sha256", "-days", "30")
    try:
        # in the folder no sandboxed command may enter: none can change a file here before it is used
        with tempfile.TemporaryDirectory(dir=private_dir(hidden_dir())) as d:
            at = lambda n: os.path.join(d, n)   # noqa: E731
            Path(at("conf")).write_text(conf)
            signer = _openssl(*new)
            ours = _openssl("req", "-x509", "-new", "-key", "/dev/stdin", "-config", at("conf"), "-extensions", "ca", *days, key=signer)
            Path(at("ca")).write_bytes(ours)
            key = _openssl(*new)
            Path(at("csr")).write_bytes(_openssl("req", "-new", "-key", "/dev/stdin", "-config", at("conf"), "-subj", "/CN=Practorum", key=key))
            Path(at("crt")).write_bytes(_openssl("x509", "-req", "-in", at("csr"), "-CA", at("ca"), "-CAkey", "/dev/stdin", "-set_serial",
                                                 str(secrets.randbits(63)), "-extfile", at("conf"), "-extensions", "leaf", *days, key=signer))
            ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            ctx.set_alpn_protocols(["http/1.1"])
            out, into = os.pipe()   # ssl takes a path only: a pipe has one, also where the folder is on a Windows drive (WSL)
            try:
                with os.fdopen(into, "wb") as f:   # a key is far smaller than what a pipe holds
                    f.write(key)
                ctx.load_cert_chain(at("crt"), f"/dev/fd/{out}")
            finally:
                os.close(out)
        return ctx, _trusted(ours)
    except (OSError, ssl.SSLError) as e:
        raise ValueError(f"its certificate could not be made: {e}") from None


def _trusted(ours: bytes) -> str:
    """A file with this computer's certificates, those of the files the user's variables name, and `ours`."""
    from .connectors import _state, private_dir
    default = ssl.get_default_verify_paths()
    system = next((f for f in (default.openssl_cafile, "/etc/ssl/cert.pem", "/etc/ssl/certs/ca-certificates.crt",
                               "/etc/pki/tls/certs/ca-bundle.crt") if os.path.isfile(f)), "")
    files = [f for f in dict.fromkeys([system, *(os.environ.get(v, "") for v in _CA_VARS)]) if f and os.path.isfile(f)]
    if not files:
        raise ValueError("this computer's own certificates were not found")
    d = private_dir(_state() / "ca")
    for old in d.glob("*.pem"):   # of an engine that was killed
        with contextlib.suppress(OSError, ValueError):
            try:
                os.kill(int(old.stem), 0)
            except ProcessLookupError:
                old.unlink()
    out = d / f"{os.getpid()}.pem"
    out.unlink(missing_ok=True)
    out.write_bytes(b"\n".join([*(Path(f).read_bytes() for f in files), ours]))
    atexit.register(out.unlink, missing_ok=True)
    return str(out)


def variables(port: int) -> list[str]:
    """What sends the run's tools through the proxy at `port` and lets them trust this run's certificate, as NAME=value."""
    o, proxy, here = opening, f"http://127.0.0.1:{port}", "localhost,127.0.0.1,::1"
    return [f"HTTPS_PROXY={proxy}", f"https_proxy={proxy}", f"NO_PROXY={here}", f"no_proxy={here}", "NODE_USE_ENV_PROXY=1",
            *(f"{v}={o.file}" for v in _CA_VARS if o)]


# puts the placeholders into the environment, not on the command line, which other users of this computer can read
GIVE = ["/bin/sh", "-c", f'eval "${PLACEHOLDERS}"; unset {PLACEHOLDERS}; exec "$@"', "sh"]


def open_tls(c: socket.socket, host_port: str) -> None:
    """The tool's side of a tunnel to a host with a hidden secret: TLS with this run's certificate, then one exchange."""
    o, to = opening, ("https", *_split(host_port))
    c.settimeout(30)
    if not c.recv(1, socket.MSG_PEEK):
        return   # opened ahead of need and never used
    try:
        t = o.context.wrap_socket(c, server_side=True)
    except (ssl.SSLError, ConnectionError):   # it hung up on the certificate: it gets no key, and the run says so
        for name in o.hosts[host_port]:
            record = {"event": "hidden_secret", "name": name, "host": host_port.removesuffix(":443"), "status": "refused"}
            with _lock:
                new = record not in o.refused
                o.refused += [record] if new else []
            if new:
                o.tell(record)
        return
    with t:
        exchange(t, to, {_netloc(to), host_port})


def exchange(c: socket.socket, to: Origin, hosts: set[str], here: str = "") -> None:
    """One request from a tool on `c` to the service `to`, and its answer. `here`: the local address, where only a request
    with a placeholder passes; without it any request does, and one with a placeholder gets the key."""
    up = None
    try:
        try:
            c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            got = _read_head(c)
            if got is None:
                return
            with _lock:
                keys = list(_keys.get(to, []))
            head, used, pairs = request_head(got[0], to, hosts, keys)
            if here and not used:
                raise Refused(401, "this address answers only to the program it was made for")
            real = {v.encode() for _, k in keys for v in k.values}   # now, as a key may just have been renewed
            if real & _over:
                raise Part
            up = connect(to)
            for k in used:
                k.uses += 1
            answer = Answer(put_back(keys, pairs), (f"{to[0]}://{_netloc(to)}", here) if here else None, real)
            _pipe(c, up, head + got[1], answer)
            if answer.status == 401:
                for k in used:
                    k.refused()
        except Refused as e:
            if isinstance(e, Part) and opening:
                opening.tell({"event": "warning", "text": f"{_netloc(to)}: {e}. If you did not expect this, replace the key"})
            if e.told:
                return
            say(c, e.code, str(e))
        except ValueError as e:   # a key helper that failed: it says why, and never with the key
            say(c, 502, str(e))
        _close(c)
    except OSError:   # a side that hangs up ends the exchange
        pass
    finally:
        if up is not None:
            up.close()


def _close(c: socket.socket) -> None:
    """End the tool's side so that it can still read all of the answer, also when it has not sent all of its request."""
    c.settimeout(2)
    if isinstance(c, ssl.SSLSocket):
        c.unwrap()   # says that this is the end: without it a tool takes the answer for a cut one
        return
    c.shutdown(socket.SHUT_WR)
    end = time.monotonic() + 2
    while time.monotonic() < end and c.recv(65536):
        pass


_WAIT = (ssl.SSLWantReadError, ssl.SSLWantWriteError, BlockingIOError, InterruptedError)


def _pipe(c: socket.socket, up: socket.socket, request: bytes, answer: Answer) -> None:
    """Both ways at once on one thread, and no read or write waits on one side: a service may answer before it has the
    whole request, and TLS sends messages of its own that hold no data."""
    out = {up: bytearray(request), c: bytearray()}
    c.setblocking(False)
    up.setblocking(False)
    coming = True   # the service still sends
    told = False    # something of the answer is on its way
    while coming or out[c]:
        read = [s for s, other in ((c, up), (up, c)) if len(out[other]) < BUFFER and (coming or s is c)]
        more = any(isinstance(s, ssl.SSLSocket) and s.pending() for s in read)   # already here, so select does not see it
        ready = select.select(read, [s for s in out if out[s]], [], 0 if more else IDLE)
        if not more and not any(ready):
            raise OSError("silent for too long")
        for s in read:
            try:
                data = s.recv(65536)
            except _WAIT:
                continue
            except OSError:
                if s is c:
                    raise
                data = b""
            if s is c:
                if not data:
                    return   # the tool hung up: nobody waits for the answer
                out[up] += data if coming else b""
                continue
            try:
                new = answer.feed(data) if data else answer.end()
            except Refused as e:
                if told:   # too late to say it in words: cut the answer off
                    e.told = True
                raise
            told = told or bool(new)
            out[c] += new
            if not data or answer._state == "done":
                coming = False
                out[up].clear()
        for s in (up, c):
            if not out[s]:
                continue
            try:
                n = s.send(bytes(out[s][:65536]))
            except _WAIT:
                continue
            except OSError:
                if s is c:
                    raise
                n = len(out[s])   # the service takes no more of the request: its answer may still come
            del out[s][:n]
    if not told:
        raise Refused(502, "the service closed the connection without an answer")
