"""Sandbox: let a command write only in its worktree, the shared temp folders and tool caches of its own.

Reads and running programs stay allowed; file writes are confined. The network stays open unless the user's
sandbox settings (`<state>/sandbox.json`) set it to "limited": then only that proxy's port and the ports of the run's
services on localhost are reachable (no name lookups), and through a small CONNECT proxy in this process the model host
and the user's hosts (macOS only; Linux refuses a limited build). macOS uses
`sandbox-exec` with a profile, Linux uses `bwrap` (the whole tree read-only, the roots bound writable).
Elsewhere, or when neither tool is there, `kind()` is "" and `wrap` leaves the command as it is.

What may be written besides the roots a caller gives (see docs/safety.md, Sandbox):
  temp folders  /tmp, /private/tmp and /dev (/dev/null, ttys); TMPDIR is the run's own (`run_temp`). In a run with a
                hidden secret it is the only one for sockets, as another program's socket in a shared one is a way out.
                On macOS each owner has its own temp and cache folders among the user's (`_user_dirs`), which
                Foundation, xcrun and clang use; the rest of /private/var/folders is not writable (xcrun's list of
                where each tool is, clang's modules, every app's cache), but for what `_UNSUFFIXED` names.
                The sockets of tmux and screen are closed in every run (`_terminals`)
  tool caches   the owner's own (`cache_dir`: a command's worktree), named to each tool by its variable (CACHE_VARS).
                The shared ones (~/.cache, ~/Library/Caches, ~/.npm, ~/.cargo) are read-only: what is planted there
                runs later outside
  sign-in       ~/Library/Keychains/login.keychain-db (macOS) or ~/.claude/.credentials.json (Linux), for the agent
                CLI only (`signin`): the claude CLI saves a refreshed sign-in there. Every other sandboxed command
                (checks, setup commands, services) may not read ~/Library/Keychains or run /usr/bin/security, which
                reads any item that tool saved; nor may the agent CLI when the user saved a long-lived sign-in token,
                which it then gets in its environment, or when it runs on a model source with an address of its own.
On Linux the user's desktop session (its bus, the keyring, the screen) is closed to every command (`_desktop`, `scoped`);
what this system cannot close is told by `open_doors()`.
A QA pass's recording and its browser's socket (`qa_root()`) are closed to every command but that pass's own, even
where the state folder is under a temp folder. So are the jobs for the user's other apps (`desk_jobs_root()`), to all but a
job's own agent, and the homes of Grok Build's chats (practorum/engine/grok.py), to all but the chat's own turn. So is the key that signs merge records (`merge_key_dir()`), to all.
~/.claude and ~/.claude.json are left out on purpose: the CLI runs without saving to them, and the settings
and hooks there run unsandboxed later.
"""
from __future__ import annotations
import atexit
import functools
import hashlib
import json
import os
import re
import select
import shutil
import socket
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
from contextlib import contextmanager, suppress
from pathlib import Path

from . import connectors, gateway, gitutil, managed, runsecrets

SANDBOX_EXEC = "/usr/bin/sandbox-exec"


def kind() -> str:
    """The sandbox this machine has: "sandbox-exec", "bwrap" or "" (none, or a bwrap that cannot make its namespace)."""
    if sys.platform == "darwin" and os.access(SANDBOX_EXEC, os.X_OK):
        return "sandbox-exec"
    if sys.platform.startswith("linux") and bwrap_works():
        return "bwrap"
    return ""


def wsl() -> bool:
    """Whether this Linux is WSL, where Windows programs start from inside it."""
    return bool(os.environ.get("WSL_DISTRO_NAME")) or os.path.exists("/proc/sys/fs/binfmt_misc/WSLInterop")


def windows_drives(info: str = "/proc/self/mountinfo") -> list[str]:
    """Where WSL mounts the Windows drives (drvfs): /mnt/<letter>, unless /etc/wsl.conf moves them."""
    try:
        lines = open(info, "rb").read().splitlines()
    except OSError:
        return []
    out = []
    for a, _, b in (l.partition(b" - ") for l in lines):
        # a line: `<id> <parent> <dev> <root> <mount point> <options> ... - <type> <source> <super options>`; the
        # kernel writes space, tab, newline and backslash in the mount point as \ooo, and the rest as raw bytes
        kind, source, opts = (b.split() + [b"", b"", b""])[:3]
        if kind == b"drvfs" or source.startswith(b"drvfs") or (kind == b"9p" and any(o.startswith(b"aname=drvfs") for o in opts.split(b","))):
            out.append(os.fsdecode(re.sub(rb"\\([0-7]{3})", lambda m: bytes([int(m[1], 8)]), a.split()[4])))
    return out


DEB_BWRAP = "/usr/lib/practorum/bwrap"


def bwrap() -> str:
    """The bwrap to run: the .deb's own copy (desktop/src-tauri/linux/postinst.sh), which its AppArmor profile lets make
    user namespaces on Ubuntu 24.04+, else the one on PATH."""
    return DEB_BWRAP if os.access(DEB_BWRAP, os.X_OK) else "bwrap"


@functools.cache
def bwrap_works() -> bool:
    """Whether bwrap is there and may make its namespace here (Ubuntu 24.04+ refuses an unconfined program that;
    the app's Settings show the command that allows it)."""
    try:
        return subprocess.run([bwrap(), "--ro-bind", "/", "/", "--", "true"], capture_output=True, timeout=10).returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


# runs its arguments where Landlock (Linux 6.12 and later, version 6 of its interface) refuses the abstract unix sockets of every program
# outside: those have a name but no file, so no mount closes them. Python ignores SIGPIPE, which the command would inherit
_SCOPE = """import ctypes, os, signal, sys
c = ctypes.CDLL(None, use_errno=True)
size = ctypes.c_size_t
if c.syscall(444, None, size(0), 1) < 6:
    sys.exit("this kernel cannot close abstract sockets")
fd = c.syscall(444, (ctypes.c_uint64 * 3)(0, 0, 1), size(24), 0)
if fd < 0 or c.prctl(38, *map(ctypes.c_ulong, (1, 0, 0, 0))) or c.syscall(446, fd, 0):
    sys.exit("the sandbox could not close abstract sockets: " + os.strerror(ctypes.get_errno()))
signal.signal(signal.SIGPIPE, signal.SIG_DFL)
signal.signal(signal.SIGXFSZ, signal.SIG_DFL)
os.execvp(sys.argv[1], sys.argv[1:])"""


def _scope() -> list[str]:
    return [sys.executable, "-I", "-S", "-B", "-c", _SCOPE]


@functools.cache
def scoped() -> bool:
    """Whether every sandboxed command here runs under _SCOPE. Asked with bwrap behind it: one installed setuid does not start there."""
    if not sys.platform.startswith("linux"):
        return False
    try:
        return subprocess.run([*_scope(), bwrap(), "--ro-bind", "/", "/", "--", "true"], capture_output=True, timeout=10).returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


_HOST = re.compile(r"^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)*$")


def host_port(h: str) -> str:
    """"host:port" for a host, a host:port or a URL (port 443 unless given); ValueError for anything else."""
    s = str(h).strip().lower()
    if s in ("localhost:*", "127.0.0.1:*"):   # opt-in: any local port (a test's own server; a local relay too)
        return "localhost:*"
    m = re.match(r"^(https?)://([^/?#]*)(?:[/?#].*)?$", s)
    s = m.group(2) if m else s
    host, _, port = s.rpartition(":") if re.search(r":\d+$", s) else (s, "", "80" if m and m.group(1) == "http" else "443")
    if not _HOST.match(host) or len(host) > 253 or not (port.isdigit() and 0 < int(port) < 65536):
        raise ValueError(f"{h!r} is not a host name (like api.example.com or api.example.com:8443)")
    return f"{host}:{int(port)}"


# under home, never writable from a sandbox besides its hidden folders (shell, agent and tool settings, keys, the app's
# state): what macOS keeps and starts, and programs on PATH
_KEEP = ("Library", "bin", "Applications")


def _within(a: str, b: str) -> bool:
    return a == b or a.startswith(b.rstrip("/") + "/")


def _user_folder(p, writable: bool) -> str:
    """A folder from the user's settings, resolved; ValueError for one that would weaken the sandbox. A writable one
    that is not there now (an unmounted volume) is "": skipped, so it does not stop every sandboxed command."""
    from .worker import state_dir
    # case-folded: this Mac's disk takes ~/library for ~/Library
    real, home = _real(p), os.path.realpath(Path.home())
    real_, home_ = real.casefold(), home.casefold()
    if '"' in real or "\\" in real:   # it goes into the profile's regex
        raise ValueError(f"{p}: a folder name with a quote or backslash is not taken")
    if real == "/" or _within(home_, real_):
        raise ValueError(f"{p}: not the whole disk or the home folder")
    if writable:
        top = os.path.relpath(real_, home_).split("/")[0] if _within(real_, home_) else ""
        vol = real.split("/")[3:] if _within(real_, "/volumes") else []
        if not (top or vol):
            raise ValueError(f"{p}: an extra writable folder must be inside the home folder or a volume")
        if top.startswith(".") or top in {k.casefold() for k in _KEEP} or _within(real_, os.path.realpath(state_dir()).casefold()):
            raise ValueError(f"{p}: a hidden folder of the home folder, ~/Library, ~/bin, ~/Applications or the app's "
                             "state holds settings or programs that run outside the sandbox")
        if not os.path.lexists(real):
            return ""
        if not os.path.isdir(real):
            raise ValueError(f"{p}: not a folder on this computer")
    return real


def _git_regex(folder: str, name: str = ".git") -> str:
    """A sandbox-exec regex for any `name` (folder or file, in any case: this Mac's disk does not tell .GIT from .git)
    at any depth under `folder`."""
    any_case = "".join(f"[{c.lower()}{c.upper()}]" if c.isalpha() else re.escape(c) for c in name)
    return "^" + re.sub(r"([.^$*+?()\[\]{}|])", r"\\\1", folder) + r"/(.*/)?" + any_case + "(/|$)"


def _git_inside(folder: str, cap: int = 20000, names: tuple = (".git",)) -> list[str]:
    """Every entry named one of `names` under `folder` (for bwrap, which has no regex); RuntimeError past `cap` entries."""
    found, seen = [], 0
    for d, subs, files in os.walk(folder):
        seen += len(subs) + len(files)
        if seen > cap:
            raise RuntimeError(f"{folder} is too large to check for git checkouts: remove it from the sandbox's writable folders")
        found += [os.path.join(d, n) for n in names if n in subs or n in files]
        subs[:] = [x for x in subs if x not in names]
    return found


def _outside_hooks(folder: str, depth: int = 3) -> list[str]:
    """The hooks folder of each checkout up to `depth` levels under `folder` that keeps its hooks outside its `.git`
    (core.hooksPath, as husky sets): the `.git` protection does not cover it, and the user's own commits run it."""
    found, level = [], [folder]
    for _ in range(depth + 1):
        deeper = []
        for d in level:
            try:
                entries = list(os.scandir(d))
            except OSError:
                continue
            if any(e.name.lower() == ".git" for e in entries):   # a checkout: its own folders are not searched further
                r = subprocess.run(["git", "-c", "core.fsmonitor=false", "-C", d, "rev-parse", "--path-format=absolute",
                                    "--git-path", "hooks"], capture_output=True, text=True, timeout=10)
                hooks = os.path.realpath(r.stdout.strip()) if r.returncode == 0 and r.stdout.strip() else ""
                if hooks and not re.search(r"/\.git(/|$)", hooks, re.I):
                    found.append(hooks)
                continue
            deeper += [e.path for e in entries if e.is_dir(follow_symlinks=False) and not e.name.startswith(".")
                       and e.name != "node_modules"]
        level = deeper
    return found


# what git runs or takes its settings from in a git folder; its objects, refs and FETCH_HEAD stay writable for a fetch
_GIT_RUNS = ("hooks", "config", "config.worktree", "commondir")
# folders of packages and build output, searched for no git folder
_NOT_SEARCHED = {"node_modules", "__pycache__", ".venv", "venv", ".tox", ".gradle", "target"}


def _bare_inside(folder: str, depth: int = 6, budget: float = 3.0) -> list[str]:
    """The hooks and settings (_GIT_RUNS) of each git folder not named .git up to `depth` levels under `folder` (as git
    tells one: a HEAD file with objects and refs folders, or with a commondir file): a bare repository (Go's, SwiftPM's
    or Cargo's git cache too) or a separate git folder has no `.git` for the protection above, and its hooks and config
    run when git is used on it. RuntimeError when the search takes more than `budget` seconds."""
    found, level, end = [], [folder], time.monotonic() + budget
    for _ in range(depth + 1):
        deeper = []
        for d in level:
            if time.monotonic() > end:
                raise RuntimeError(f"{folder} is too large to check for git folders: name a smaller folder inside it "
                                   "in the sandbox's writable folders")
            j = lambda x: os.path.join(d, x)
            if os.path.isfile(j("HEAD")) and (all(os.path.isdir(j(x)) for x in ("objects", "refs")) or os.path.isfile(j("commondir"))):
                found += [os.path.join(os.path.realpath(d), x) for x in _GIT_RUNS]
                continue
            try:
                deeper += [e.path for e in os.scandir(d) if e.is_dir(follow_symlinks=False) and e.name.lower() != ".git"
                           and e.name not in _NOT_SEARCHED]
            except OSError:
                continue
        level = deeper
    return found


def _on_the_way(p: str, roots: list[str], prefixes: list[str]) -> list[str]:
    """The folders above `p` that a sandboxed command may rename (inside one of `roots`, or under one of `prefixes`; the
    roots themselves are not among them): renaming one would move `p` out from under a rule that names its path."""
    out, d = [], os.path.dirname(p)
    while d not in ("/", ""):
        if any(_within(d, r) and d != r for r in roots) or any(d.startswith(x) for x in prefixes):
            out.append(d)
        d = os.path.dirname(d)
    return out


def _as_saved(p) -> str:
    """An extra writable folder, "" when it is not there. The app saves where it really was, so one that leads elsewhere now
    goes through a link made since, maybe by a command: ValueError. The path that was compared is the one returned."""
    real = _user_folder(p, True)
    to = real or os.path.realpath(p)   # nothing is granted for one that is not there
    if to != os.path.normpath(p):
        raise ValueError(f"the extra writable folder {p} leads to {to}, not to the folder that was saved: choose the folder again in Settings "
                         f"› Advanced › Network in the sandbox (write {to} if that is the one you want, or take the line out)")
    return real


def settings() -> dict:
    """The user's sandbox settings: {"network": "open" | "limited", "hosts": [host:port, ...], "writable": [...],
    "hidden": [...], "docker": bool} (folders resolved). A file that is there but not valid is refused (ValueError), never read as open."""
    from .worker import state_dir   # here: the worker imports this module
    p = state_dir() / "sandbox.json"
    if not p.is_file():
        return {"network": "open", "hosts": [], "writable": [], "hidden": [], "docker": False}
    try:
        data = json.loads(p.read_text())
        net = data.get("network", "open")
        if net not in ("open", "limited"):
            raise ValueError(f"network is {net!r}, not open or limited")
        if not isinstance(data.get("docker", False), bool):
            raise ValueError("docker is not true or false")
        return {"network": net, "hosts": [host_port(x) for x in data.get("hosts") or []],
                "writable": [f for f in map(_as_saved, data.get("writable") or []) if f],
                "hidden": [_user_folder(x, False) for x in data.get("hidden") or []],
                "docker": data.get("docker", False) and not managed.load().boxed}   # a container is a way out of the sandbox
    except (ValueError, AttributeError, TypeError, OSError) as e:
        raise ValueError(f"{p} is not valid: {e}") from None


class _Proxy(gateway.Server):
    allowed: frozenset
    every: bool   # the network is open: any host passes


class _Tunnel(socketserver.BaseRequestHandler):
    """One CONNECT to an allowed host:port, piped both ways; anything else gets a refusal and is closed. The tunnel to a host
    with a hidden run secret ends here instead, so that the key can be put in (gateway.open_tls)."""
    def handle(self):
        try:
            self._handle(self.request)
        except OSError:   # a side that hangs up or stalls ends the tunnel
            pass

    def _handle(self, c):
        c.settimeout(10)
        head = b""
        while b"\r\n\r\n" not in head and len(head) < 8192:
            part = c.recv(4096)
            if not part:
                return
            head += part
        line = head.split(b"\r\n", 1)[0].decode("latin-1")
        m = re.match(r"^CONNECT (\S+) HTTP/1\.[01]$", line)
        if not m:
            return c.sendall(b"HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\n\r\n")
        try:
            target = host_port(m.group(1)) if ":" in m.group(1) else ""
        except ValueError:
            target = ""
        every = self.server.every and re.fullmatch(r"[^\s/@]+:\d{1,5}", m.group(1))
        if target not in self.server.allowed and not every:
            return c.sendall(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n")
        if gateway.opening and target in gateway.opening.hosts:
            if head.split(b"\r\n\r\n", 1)[1]:   # it did not wait for the answer: these bytes could not be opened
                return c.sendall(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            c.sendall(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            return gateway.open_tls(c, target)
        host, port = (target or m.group(1)).rsplit(":", 1)
        try:
            # "open": the user's own proxy stays in use, as ours took its place in the commands' environment
            up = gateway.raw(host.strip("[]"), int(port)) if every else socket.create_connection((host, int(port)), timeout=10)
        except (OSError, OverflowError, gateway.Refused):
            return c.sendall(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
        with up:
            c.sendall(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            rest = head.split(b"\r\n\r\n", 1)[1]
            if rest:
                up.sendall(rest)
            c.settimeout(None)
            up.settimeout(None)
            while True:
                ready, _, _ = select.select([c, up], [], [], 600)
                if not ready:
                    return
                for s in ready:
                    data = s.recv(65536)
                    if not data:
                        return
                    (up if s is c else c).sendall(data)


_proxies: dict[tuple[frozenset, bool], int] = {}
_lock = threading.Lock()


def proxy_port(hosts: list[str], every: bool = False) -> int:
    """The port of this process's proxy for exactly `hosts` (host:port each), or for `every` host, started on first use."""
    key = frozenset(host_port(h) for h in hosts), every
    with _lock:
        if key not in _proxies:
            srv = _Proxy(("127.0.0.1", 0), _Tunnel)
            srv.allowed, srv.every = key
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            _proxies[key] = srv.server_address[1]
        return _proxies[key]


_service_ports: list[int] = []   # the ports of the services this engine started (services.running), while they run


@contextmanager
def service_port(port: int):
    """While inside, a limited sandbox may connect to localhost:`port` (a service this run started)."""
    with _lock:
        _service_ports.append(int(port))
    try:
        yield
    finally:
        with _lock:
            _service_ports.remove(int(port))


def _real(p) -> str:
    """The resolved absolute path; a relative path or one with control characters is refused, and so is a folder of the
    engine that is not where it was made (gitutil.Moved)."""
    s = str(p)
    if not os.path.isabs(s) or any(ord(ch) < 32 or ord(ch) == 127 for ch in s):
        raise ValueError(f"cannot sandbox with the path {s!r}: it must be absolute, on one line")
    return gitutil.real(s)


def _defaults(home: Path, signin: bool = False) -> tuple[list[str], list[str]]:
    """(folders, path prefixes) every sandboxed command may write; `signin`: the agent CLI's, which saves its sign-in. Not the
    tool caches the user's own programs share (~/.cache, ~/Library/Caches, ~/.npm, ~/.cargo), nor the user's temp and cache
    folders in /private/var/folders: what is planted there runs later outside (a shell start file, an npx package, an unpacked
    crate, clang's modules). Each owner has caches and such folders of its own instead (`cache_dir`, `_user_dirs`), and each
    run a TMPDIR (`run_temp`)."""
    folders = ["/tmp", "/private/tmp", "/dev"]
    if signin and sys.platform.startswith("linux"):   # Linux has no Keychain: the claude CLI refreshes its sign-in in this file
        folders.append(Path(_agent_homes()[0]) / ".credentials.json")
    # the keychain is one database file plus temp files saved beside it, so a prefix, not a folder. A save renames a new
    # file over it, which no rule can tell from replacing or removing it: so only the agent CLI gets it
    return list(dict.fromkeys(map(_real, folders))), [_real(home / "Library/Keychains/login.keychain-db")] if signin else []


@functools.cache
def _user_bases() -> tuple[str, ...]:
    """The user's own temp and cache folders (macOS: /private/var/folders/../T and ../C), which Foundation, xcrun, clang and Xcode
    use whatever TMPDIR says; () elsewhere."""
    if sys.platform != "darwin":
        return ()
    out = [subprocess.run(["/usr/bin/getconf", w], capture_output=True, text=True).stdout.strip()
           for w in ("DARWIN_USER_TEMP_DIR", "DARWIN_USER_CACHE_DIR")]
    return tuple(os.path.realpath(d) for d in out) if all(out) else ()


def _user_suffix(owner: str) -> str:
    """The name of `owner`'s own folders in those (DIRHELPER_USER_DIR_SUFFIX: libSystem then gives them to the command as the
    user's), one per owner and state folder: another owner's commands never see what this one's left there."""
    from .worker import state_dir
    return "practorum-" + hashlib.sha256(f"{os.path.realpath(state_dir())}\0{owner}".encode()).hexdigest()[:16]


def _user_dirs(owner: str) -> list[str]:
    """`owner`'s own temp and cache folders among the user's, made now, before its command; gone with its caches (`prune_caches`).
    The shared ones stay closed (xcrun's list of where each developer tool is, clang's modules, every app's cache)."""
    out = []
    for base in _user_bases():
        d = os.path.join(base, _user_suffix(owner))
        os.makedirs(d, 0o700, exist_ok=True)
        os.utime(d)
        out.append(_real(d))
    return out


# what tools that do not see the suffix still make in the user's own temp folder: (place, what they may do there). A task of swift
# build (its link step) runs with an environment of its own and makes new folders by mkdtemp; xcodebuild stages its own saves in
# folders Foundation names for it, and moves the file out of them. Nothing there may be written into once it is there, nor a link
_UNSUFFIXED = (("prefix", "TemporaryDirectory.", "file-write-create"), ("literal", "TemporaryItems", "file-write-create"),
               ("prefix", "TemporaryItems/NSIRD_xcodebuild_", "file-write-create file-write-unlink"))


def _user_temp_rules() -> tuple[str, str]:
    """(the allows, the deny that goes after every allow) for `_UNSUFFIXED`. A new file takes what is written as it is made; one that
    is there, of a program outside, cannot be written. shortcut: a file of an xcodebuild outside, in the moment it stages a save,
    could be removed and made again; and what a swift build task leaves there is not removed by it (macOS removes old temp files)"""
    if not _user_bases():
        return "", ""
    t = _user_bases()[0]
    place = lambda k, n: f"({k} {_quote(os.path.join(t, n))})"   # noqa: E731
    places = " ".join(place(k, n) for k, n, _ in _UNSUFFIXED)
    # a hard link there would leave the command a second name, one it can write, for a file it puts there
    return ("".join(f"(allow {ops} {place(k, n)})\n" for k, n, ops in _UNSUFFIXED),
            f"(deny file-write-create (require-all (vnode-type SYMLINK) (require-any {places})))\n"
            f"(deny file-link (require-any {places}))\n")


# where each tool keeps its downloads and build cache, by the variable it reads: all in the owner's own folder. Not npm's
# devdir (node-gyp's headers) or pnpm's store-dir: npm warns about such variables, and will refuse them
CACHE_VARS = {"XDG_CACHE_HOME": "xdg", "npm_config_cache": "npm", "YARN_CACHE_FOLDER": "yarn", "YARN_GLOBAL_FOLDER": "yarn-berry",
              "BUN_INSTALL_CACHE_DIR": "bun", "DENO_DIR": "deno", "PIP_CACHE_DIR": "pip", "UV_CACHE_DIR": "uv", "CARGO_HOME": "cargo",
              "GOCACHE": "go-build", "GOMODCACHE": "go-mod", "PLAYWRIGHT_BROWSERS_PATH": "ms-playwright", "PUPPETEER_CACHE_DIR": "puppeteer",
              "CYPRESS_CACHE_FOLDER": "cypress", "ELECTRON_CACHE": "electron", "ELECTRON_BUILDER_CACHE": "electron-builder",
              "CLANG_MODULE_CACHE_PATH": "clang-modules", "CCACHE_DIR": "ccache", "SCCACHE_DIR": "sccache", "COMPOSER_CACHE_DIR": "composer"}
_IDLE = 30 * 86400   # a cache whose owner ran nothing for this long is removed


def _caches() -> Path:
    from .worker import state_dir
    return state_dir() / "caches"


def prune_caches() -> None:
    """Remove the caches of owners that are gone, or idle for 30 days, with their folders among the user's; and those folders
    unused for 30 days (of a state folder that is gone). The owner's name, outside the folder a command may write, goes last: a
    removal cut short is done again."""
    old = time.time() - _IDLE
    for d in _caches().glob("*/owner"):
        try:
            owner, used = d.read_text(), d.parent.stat().st_mtime
        except OSError:
            continue
        if not os.path.lexists(owner) or used < old:
            for base in _user_bases():
                shutil.rmtree(os.path.join(base, _user_suffix(owner)), ignore_errors=True)
            shutil.rmtree(d.parent / "c", ignore_errors=True)
            shutil.rmtree(d.parent, ignore_errors=True)
    stamp = _caches() / "swept"   # once a day: the user's temp folder can hold hundreds of thousands of files
    with suppress(OSError):
        if _user_bases() and stamp.stat().st_mtime > time.time() - 86400:
            return
    for d in (d for base in _user_bases() for d in Path(base).glob("practorum-*")):
        with suppress(OSError):
            if d.lstat().st_mtime < old:
                shutil.rmtree(d, ignore_errors=True)
    with suppress(OSError):
        _caches().mkdir(parents=True, exist_ok=True)
        stamp.touch()


def cache_dir(owner: str) -> str:
    """The cache folder of `owner` (a command's worktree): made now, the same for each of its commands, gone with it."""
    prune_caches()
    key = _caches() / hashlib.sha256(owner.encode()).hexdigest()[:16]
    (key / "c").mkdir(mode=0o700, parents=True, exist_ok=True)
    with suppress(FileExistsError):   # once, and never through a link: the state folder may be under one a command may write
        with os.fdopen(os.open(key / "owner", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
            f.write(owner)
    if os.path.realpath(key / "c") != os.path.join(os.path.realpath(key.parent), key.name, "c"):
        raise gitutil.Moved(str(key / "c"))
    os.utime(key)
    return _real(key / "c")


def _link_all(folder: str, links: dict) -> None:
    """Make `folder` (its owner's) with these links {name: target} in it, those that are not there. A link a command left in
    place of `folder` is not followed: the engine writes nowhere else."""
    with suppress(FileExistsError):
        os.mkdir(folder, 0o700)
    try:
        fd = os.open(folder, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    except OSError:
        return
    try:
        for name, to in links.items():
            with suppress(FileExistsError):
                os.symlink(to, name, dir_fd=fd)
    finally:
        os.close(fd)


def cache_env(folder: str) -> dict:
    """The variables that send each tool to its cache in `folder`. What the user already has and a tool only reads comes back
    through links to the shared one, read-only: Playwright's browsers (no new download) and cargo's settings (not its sign-in)."""
    env = {n: os.path.join(folder, d) for n, d in CACHE_VARS.items()}
    home = Path.home()
    shared = home / "Library/Caches" if sys.platform == "darwin" else Path(os.environ.get("XDG_CACHE_HOME") or home / ".cache")
    pw = os.environ.get("PLAYWRIGHT_BROWSERS_PATH") or str(shared / "ms-playwright")
    if pw == "0":   # the browsers are in the project's node_modules: its own
        del env["PLAYWRIGHT_BROWSERS_PATH"]
    else:
        with suppress(OSError):
            _link_all(env["PLAYWRIGHT_BROWSERS_PATH"], {e.name: e.path for e in os.scandir(pw) if not e.name.startswith(".")})
    cargo = os.environ.get("CARGO_HOME") or str(home / ".cargo")
    _link_all(env["CARGO_HOME"], {n: os.path.join(cargo, n) for n in ("config.toml", "config") if os.path.isfile(os.path.join(cargo, n))})
    return env


def _agent_homes() -> list[str]:
    """The claude and codex CLIs' folders, where they keep sign-ins in files (codex always, claude on Linux)."""
    return [_real(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude"),
            _real(os.environ.get("CODEX_HOME") or Path.home() / ".codex")]


def _grok_home() -> str:
    """The grok CLI's folder, with its sign-in in a file."""
    return _real(os.environ.get("GROK_HOME") or Path.home() / ".grok")


def _hidden(home: Path) -> list[str]:
    """Key folders a sandboxed command may not read (the rules editor's "Keep secret files from the agent"): the
    agent's Read rules do not cover a shell `cat`, this does. A build never needs them: its commits run outside."""
    from .permissions import switches   # here: permissions reaches the worker, which imports this module
    return [_real(home / d) for d in (".ssh", ".gnupg")] if switches()["deny_secret_reads"] else []


def qa_root() -> Path:
    """Where QA passes keep their recordings and the browser broker's socket (`<state>/qa-rec`; the reports are in
    `<state>/qa`): no sandboxed command may read, write or connect there but the pass whose folder it is (profile's
    `private`)."""
    from .worker import state_dir
    return state_dir() / "qa-rec"


def desk_jobs_root() -> Path:
    """Where the jobs are that let an agent work in the user's other apps (practorum/desk_job.py): no sandboxed command may read,
    write or connect there but a job's own agent, in that job's folder."""
    from .worker import state_dir
    return state_dir() / "desk-jobs"


def desk_built_root() -> Path:
    """Where the app keeps the copies that a run's built app bundles start from (desktop/src-tauri/src/desk/mac/built.rs), checked
    after they were made: no sandboxed command may write there, so none can change one that was checked."""
    from .worker import state_dir
    return state_dir() / "desk-built"


def _private_roots() -> list[str]:
    """Closed to every command wrapped here, but for its own folder inside."""
    from .engine.grok import homes
    return [os.path.realpath(p) for p in (qa_root(), desk_jobs_root(), homes())]


def merge_key_dir() -> Path:
    """Where the key that signs merge records is kept (evidence.py): no command wrapped here may read or write there. An agent
    outside this sandbox (an engine that brings its own, a chat with full access) can read it: docs/safety.md, Merge record."""
    from .worker import state_dir
    return state_dir() / "merge-key"


# besides a socket in its worktree or the run's own temp folder, what a command of a run with a hidden secret may connect to:
# the lookup of host names and the system log. Not Docker's, whose containers can read any file of the user, and not those in
# the shared temp folders, where an open terminal program (tmux, screen: a named pipe on macOS) takes keys to type
_SOCKETS = ("/private/var/run/mDNSResponder", "/private/var/run/syslog")


def _containers(home: Path) -> list[str]:
    """Where the sockets of container programs are: a container can open any file of the user, and on Linux often as root. A
    rootless one's on Linux is under /run/user, closed as a whole.
    shortcut: a socket that only a docker context names is not seen; read ~/.docker/contexts if one is used elsewhere."""
    named = os.environ.get("DOCKER_HOST", "")
    if sys.platform == "darwin":
        return [os.path.realpath(p) for p in ("/var/run/docker.sock", *(home / d for d in (
            ".docker/run", ".docker/desktop", ".colima", ".config/colima", ".lima", ".orbstack/run", ".rd",
            ".local/share/containers/podman/machine")), *(os.path.join(t, "podman") for t in _temps()),
            *([named[7:]] if named.startswith("unix://") else []))]
    return [os.path.realpath(p) for p in (*([named[7:]] if named.startswith("unix://") else []),
                                          "/run/docker.sock", "/var/run/docker.sock", "/run/podman", "/run/containerd", "/run/crio",
                                          "/var/lib/lxd/unix.socket", "/var/snap/lxd/common/lxd/unix.socket", "/run/incus",
                                          "/var/lib/incus/unix.socket", home / ".docker/run", home / ".docker/desktop")]


def session_bus() -> tuple[list[str], bool]:
    """(the sockets of this Linux session's bus, whether it has an address the sandbox cannot close). The bus leads to the user's
    keyring and other programs."""
    paths, other = [], False
    for a in filter(None, os.environ.get("DBUS_SESSION_BUS_ADDRESS", "").split(";")):
        m = re.match(r"unix:(?:[^,]*,)*path=([^,]+)", a)
        paths += [os.path.realpath(urllib.parse.unquote(m[1]))] if m else []
        other |= not m and not (re.match(r"unix:(?:[^,]*,)*abstract=", a) and scoped())
    return paths, other


# the variables that name an open tmux or screen, and the one that names the agent with the user's SSH keys
_TERMINAL = ("TMUX", "TMUX_PANE", "STY", "SSH_AUTH_SOCK")
# and those that name a door to the desktop session on Linux
_DESKTOP = ("DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS", "IBUS_ADDRESS", "SESSION_MANAGER", "DISPLAY", "XAUTHORITY",
            "WAYLAND_DISPLAY", "WAYLAND_SOCKET")


def _terminals() -> list[str]:
    """Where tmux and screen keep the sockets (or named pipes) of the user's open terminals, and the socket of the SSH agent."""
    env, mine = os.environ.get, f"tmux-{os.getuid()}"
    return [os.path.join(env("TMUX_TMPDIR") or "/tmp", mine), f"/tmp/{mine}", env("TMUX", "").split(",")[0], env("SCREENDIR", ""),
            *(os.path.join(t, d) for t in _temps() for d in (".screen", "screens", "uscreens")),
            str(Path.home() / ".screen"), "/run/screen", "/run/screens", env("SSH_AUTH_SOCK", ""), str(Path.home() / ".ssh/agent"),
            *map(str, Path("/private/var/run").glob("com.apple.launchd.*/Listeners")),
            *map(str, Path("/private/tmp").glob("com.apple.launchd.*/Listeners"))]   # macOS's own agent


def _desktop() -> list[str]:
    """The sockets of the user's desktop session on Linux outside /run/user, the system's bus, and the files with the keys of its X server.
    shortcut: a mount covers what is there when the command starts, and a key file that is replaced later shows again; what keeps
    the X server closed then is its socket (`scoped`)."""
    env, home = os.environ.get, Path.home()
    run = env("XDG_RUNTIME_DIR", "")
    return [*session_bus()[0], "/run/dbus", run, os.path.join(run, env("WAYLAND_DISPLAY", "")), "/tmp/.X11-unix", "/tmp/.ICE-unix",
            str(home / ".cache/at-spi"), str(home / ".cache/ibus"), env("XAUTHORITY", ""), str(home / ".Xauthority"),
            *map(str, home.glob(".serverauth.*")),
            *(str(f) for t in _temps() for g in ("xauth*", ".gdm*", "dbus-*") for f in Path(t).glob(g))]


def _shut(paths: list[str], folders: list[str]) -> list[str]:
    """`paths` resolved, to be closed to a command that may write `folders`. Not one that holds such a folder (XDG_RUNTIME_DIR=/tmp):
    the sockets in it that have a variable of their own are closed one by one. A link inside such a folder may be a command's own work and
    is not followed: it would close, for the commands after it, the place it names."""
    out = []
    for p in filter(None, (p.rstrip("/") for p in paths)):   # "/tmp/" is "/tmp": it must be seen as one that holds a folder
        here = os.path.join(os.path.realpath(os.path.dirname(p)), os.path.basename(p))
        p = here if any(_within(here, f) for f in folders) else os.path.realpath(p)
        if not any(_within(f, p) for f in folders):
            out.append(p)
    return list(dict.fromkeys(out))


def open_doors() -> list[str]:
    """What of the user's desktop session the sandbox cannot close on this Linux; [] when all is closed, or there is no sandbox."""
    if kind() != "bwrap":
        return []
    try:
        names = Path("/proc/net/unix").read_bytes()
    except OSError:
        names = b""
    here = lambda start: not scoped() and b" @" + start in names   # noqa: E731
    return (["the windows on your screen (X11)"] if here(b"/tmp/.X11-unix/X") else []) + (
        ["the bus of your desktop session"] if session_bus()[1] or here(b"/tmp/dbus-") else [])


def open_note(work: str) -> str:
    """One sentence for the user on what stays open to `work` ("run", "QA pass"); "" when nothing does."""
    doors = open_doors()
    return (f"the sandbox cannot close {' and '.join(doors)} on this system, so a command of this {work} could use your other programs"
            + ("" if scoped() else ". Linux 6.12 or later closes it")) if doors else ""


_temp = ""


def run_temp() -> str:
    """A temp folder of this process's own, for a run with a hidden secret: the sockets of its own tools go there."""
    global _temp
    with _lock:
        if not _temp:   # a short path: a socket's name has room for about 100 characters
            _temp = os.path.realpath(tempfile.mkdtemp(prefix="pr-", dir="/tmp"))
            atexit.register(shutil.rmtree, _temp, True)
            gitutil.keep(_temp)
        return gitutil.real(_temp)   # a command of another run may write in /tmp


def _temps() -> list[str]:
    """The temp folders this computer's programs share."""
    return list(dict.fromkeys(map(_real, [os.environ.get("TMPDIR") or "/tmp", "/tmp", "/private/tmp", "/private/var/folders"])))


def mark_names(mark: str) -> tuple[str, str]:
    """Two names of services that nobody offers: the first is refused in the sandbox with this mark and nowhere else, the second in
    no sandbox of ours. Both refused is a sandbox that refuses all it does not know (desktop/src-tauri/src/desk/mac/built.rs)."""
    if not re.fullmatch(r"[a-z0-9-]{1,64}", mark):
        raise ValueError(f"{mark!r} is no mark: only a-z, 0-9 and -")
    return f"com.practorum.job.{mark}", f"com.practorum.nojob.{mark}"


# Services that keep something to start later, outside the sandbox: a login or background item through Service Management (smd),
# the older login-item calls (loginitemregisterd) or Background Task Management, which keeps them all, a system extension
# (sysextd), and a scheduled notification, whose later click starts its app (usernotifications). A launchd plist in the user's
# Library and launchctl are refused by file-write and job-creation, the legacy login-item list (sharedfilelistd) by the
# com.apple.coreservices. deny
_LATER = ('(deny mach-lookup (global-name "com.apple.xpc.smd"))\n(deny mach-lookup (global-name "com.apple.xpc.loginitemregisterd"))\n'
          '(deny mach-lookup (global-name-prefix "com.apple.backgroundtaskmanagement"))\n(deny mach-lookup (global-name "com.apple.sysextd"))\n'
          '(deny mach-lookup (global-name-prefix "com.apple.usernotifications"))\n')


def _marked(mark: str, home: str = "", own: list[str] = ()) -> str:
    """The rules of a marked sandbox: a program a run built, that the tester only clicks around in. Whoever started it ends all
    that has the mark, so the program may not end that one first, nor have the system start something for it: no signals to others,
    no helper services, nor leave behind a login or background item (denied to every command: _LATER). Nor may it read or write any app's preferences through
    cfprefsd (a Terminal profile with a start command), which writes to the real ~/Library/Preferences even with CFFIXED_USER_HOME.
    `home`: the real user home. The base profile reads everywhere by default, so it also denies reads and writes of the user's
    `~/Library` (another app's data and caches, Mail, Messages, Safari; a planted file in a cache another program runs later): a
    built app has no business there; its own data and caches go to its own home (CFFIXED_USER_HOME), the system's caches are in
    /var/folders. That home, if under `~/Library` (in `own`), is cut out of this one deny rather than allowed back, so a folder the
    `hide`/`private` rules before this still closed stays closed.
    System paths (/System, /Library) are untouched."""
    library = ""
    if home:
        lib = os.path.join(home, "Library")
        keep = [o for o in own if _within(o, lib)]
        nots = "".join(f" (require-not (subpath {_quote(k)}))" for k in keep)
        library = f"(deny file-read* file-write* (require-all (subpath {_quote(lib)}){nots}))\n"
    return ('(deny signal)\n(allow signal (target same-sandbox))\n(deny mach-lookup (xpc-service-name-regex #"."))\n'
            '(deny user-preference-write)\n'
            # nor read another app's, which cfprefsd would hand out also where ~/Library is closed; the settings of all apps stay
            '(deny user-preference-read)\n(allow user-preference-read (preference-domain "kCFPreferencesAnyApplication"))\n'
            f"(deny mach-lookup (global-name {_quote(mark_names(mark)[0])}))\n" + library)


def _account_home() -> str:
    """The user's home from the account record, not $HOME: the ~/Library deny must guard the real one whatever HOME says."""
    import pwd   # not on Windows, where there is no marked sandbox
    return os.path.realpath(pwd.getpwuid(os.getuid()).pw_dir)


def _quote(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def profile(folders: list[str], prefixes: list[str] = (), protect: list[str] = (), hide: list[str] = (),
            limited: bool = False, git_under: list[str] = (), own: list[str] = (), ports: list[int] = (),
            fixed: list[str] = (), noexec: list[str] = (), launch: bool = False, private: list[str] = (), sockets: list[str] = (),
            doors: list[str] = (), mark: str = "", home: str = "") -> str:
    """A sandbox-exec profile: everything allowed, file writes only under `folders` and `prefixes`,
    never to `protect`; no reads under `hide`; no starting apps through LaunchServices, no bundled XPC service, no jobs of
    launchd, no login or background items, no Apple events (all run outside) and no writes to any app's preferences (read later, outside). `limited`: outbound connections only to localhost:`ports` and the unix sockets under `own`: no other local
    program (a docker socket, ssh-agent, a local proxy) and no name lookup, which could carry data out.
    `git_under`: folders in which no `.git` and no `.practorum` (a run's settings and overrides, read outside) may be
    written, at any depth; `own`, the command's own roots, stay writable inside a `.practorum` (a build's worktree).
    `fixed`: places that may not be renamed, removed or made a link (what is inside them stays writable, and they still take
    new times and modes, as tar and rsync set).
    `noexec`: programs that may not be started. `launch`: the one LaunchServices name an app-bundle browser needs to
    start (it still cannot start other apps: the other names stay closed). `private`: folders no command may read,
    write or connect to a socket in (even under a default writable folder), but for its `own` roots inside them.
    `sockets`: when given, the only places (roots of its own) of named pipes it may write to and of unix sockets it may connect
    to, with _SOCKETS. So it may not bring one there: not move one, nor a folder that could have one out of the shared temp
    folders (which also keeps it from removing a folder there). `doors`: folders whose sockets and named pipes it may not use.
    `mark`: see wrap."""
    allow = [f"(subpath {_quote(f)})" for f in dict.fromkeys(folders)] + [f"(prefix {_quote(p)})" for p in prefixes]
    # the last matching rule wins, so the allow list overrides the deny before it, and `protect` overrides both
    # shortcut: a folder with a socket in a tool cache may still be moved, as package managers move folders there
    deny = ""
    if sockets:
        # exceptions inside each rule: an `allow` after it would also win over the rules for `.git` below
        but = "".join(f"(require-not (subpath {_quote(f)}))" for f in sockets)
        deny = "(deny network-outbound (remote unix-socket))\n" + "".join(
            f"(allow network-outbound (remote unix-socket (subpath {_quote(f)})))\n" for f in [*_SOCKETS, *sockets])
        deny += "".join(f"(deny file-write* (require-all (subpath {_quote(f)}) (require-any (vnode-type SOCKET) (vnode-type FIFO)) {but}))\n"
                        for f in dict.fromkeys(folders) if f != "/dev")   # /dev/stdout may be a pipe
        deny += "".join(f"(deny file-write-unlink (require-all (subpath {_quote(f)}) (vnode-type DIRECTORY) {but}))\n" for f in _temps())
    deny += "".join(f"(deny file-read* file-write* (subpath {_quote(q)}))\n"
                   f"(deny network-outbound (remote unix-socket (subpath {_quote(q)})))\n" for q in private)
    mine = [f for f in own if any(_within(f, q) for q in private)]
    deny += "".join(f"(allow file-read* file-write* (subpath {_quote(f)}))\n"
                    f"(allow network-outbound (remote unix-socket (subpath {_quote(f)})))\n" for f in mine)
    # the folders on the way to an own root: their metadata only, not what is in them (realpath of a path inside
    # stats each one; Chrome's profile lock fails without it)
    deny += "".join(f"(allow file-read-metadata (literal {_quote(str(d))}))\n" for d in dict.fromkeys(
        d for f in mine for q in private if _within(f, q) for d in Path(f).parents if _within(str(d), q)))
    deny += "".join(f'(deny file-write* (regex #"{_git_regex(f, ".practorum")}"))\n' for f in git_under)
    deny += "".join(f"(allow file-write* (subpath {_quote(f)}))\n" for f in own) if git_under else ""
    deny += "".join(f"(deny file-write* (subpath {_quote(p)}))\n" for p in dict.fromkeys([*protect, *doors]))
    deny += "".join(f"(deny network-outbound (remote unix-socket (subpath {_quote(d)})))\n" for d in dict.fromkeys(doors))
    places = lambda ps: " ".join(f"(literal {_quote(p)})" for p in dict.fromkeys(ps))   # noqa: E731
    deny += f"(deny file-write-unlink {places(fixed)})\n" if fixed else ""
    # no link where nothing is yet either, nor over the one file a save replaces (the keychain's, `prefixes`)
    deny += f"(deny file-write-create (require-all (vnode-type SYMLINK) (require-any {places([*fixed, *prefixes])})))\n" if fixed or prefixes else ""
    deny += "".join(f'(deny file-write* (regex #"{_git_regex(f)}"))\n' for f in git_under)
    deny += "".join(f"(deny file-read* (subpath {_quote(p)}))\n" for p in hide)
    deny += "".join(f"(deny process-exec (literal {_quote(p)}))\n" for p in noexec)
    if limited:
        deny += "(deny network-outbound)\n" + "".join(f'(allow network-outbound (remote ip "localhost:{p if p == "*" else int(p)}"))\n'
                                                       for p in dict.fromkeys(ports))
        deny += "".join(f"(allow network-outbound (remote unix-socket (subpath {_quote(f)})))\n" for f in own)
    made, no_link = _user_temp_rules()
    return ("(version 1)\n(allow default)\n(deny file-write*)\n(allow file-write*\n  " + "\n  ".join(allow) + ")\n"
            + made + deny + no_link + '(deny mach-lookup (global-name-prefix "com.apple.coreservices.") (global-name-prefix "com.apple.lsd."))\n'
            + ('(allow mach-lookup (global-name "com.apple.coreservices.launchservicesd"))\n' if launch else "")
            # a program's own .app can carry an XPC service that launchd starts outside the sandbox: deny every lookup so it
            # cannot escape that way. No name allowlist (not even com.apple.WebKit.*): the com.apple.* namespace is not
            # Apple-gated, a third-party bundle squats any name and launchd still starts it, which reopens the escape.
            + '(deny mach-lookup (xpc-service-name-regex #"."))\n'
            # cfprefsd writes for the program into the real ~/Library/Preferences, past the file rules: another app's settings
            # (a Terminal start command) would run later, outside. No build tool needs it: a program still reads back what it set
            + '(deny user-preference-write)\n'
            # and it would read out the organization's settings, whose file is closed (wrap)
            + f'(deny user-preference-read (preference-domain "{managed.MAC.stem}"))\n'
            # what is in that folder, also when it comes while the program runs. Whether something is there stays to be seen: see wrap
            + f"(deny file-read-data (subpath {_quote(os.path.realpath(managed.MAC.parent))}))\n"
            # and so would these, which list every profile of the Mac (system_profiler, profiles)
            + '(deny mach-lookup (global-name-regex #"^com\\.apple\\.(mdmclient|ManagedClient)"))\n'
            # launchd would run a job it is given outside the sandbox (macOS 27 refuses a sandboxed process already)
            + '(deny job-creation)\n' + _LATER
            + "(deny network-outbound" + "".join(f' (remote ip "localhost:{p}")' for p in PREVIEW_PORTS) + ")\n"
            + '(deny appleevent-send)\n' + (_marked(mark, home, own) if mark else ""))


SECURITY = "/usr/bin/security"
# where the app's preview of a dev server listens (desktop/src-tauri/src/preview.rs PORTS): it sends the user's cookies of the page
# along, so no command may ask there
PREVIEW_PORTS = range(47800, 47864)


def wrap(argv: list[str], writable: list, hosts: list[str] = (), signin: bool = False, launch: bool = False,
         source: bool = False, mark: str = "", grok: str = "") -> list[str]:
    """`argv` run so that it may write only under `writable` (folders or files) and the defaults above. With the
    network limited, it reaches outside only `hosts` (the model host: host:port each) and the user's hosts.
    `signin`: `argv` is the agent CLI, which reads and saves its sign-in in the Keychain (with `security`); anything
    else may neither read the Keychain files nor run `security` (a copy of it would still find no file to read).
    In a run with a hidden secret (gateway.hide) its tools get the placeholders and go through this process's proxy.
    `grok`: `argv` is the grok CLI, which reads its sign-in in this file and saves a refresh there. It would also load the
    plugins (their hooks and MCP servers run commands) and settings of the user's other agents: those are closed to it.
    `launch`: `argv` is the QA browser from an app bundle (see profile). `source`: `argv` is the agent CLI on a model
    source: without `signin` it still reads its settings and skills in its own folder.
    `mark`: `argv` is a program that a run built (desk_start.py). macOS passes the sandbox on to all that it starts, and nobody can
    leave it, so the mark in it tells whose a process is."""
    from .worker import state_dir
    k, net = kind(), settings()
    if mark:
        mark_names(mark)
        if not launch:
            raise ValueError("a mark is only for a program that may show a window")
        if k != "sandbox-exec":   # never without it
            raise RuntimeError("only the sandbox of macOS can mark a program")
    limited = net["network"] == "limited"
    if limited and k != "sandbox-exec":   # never run it open instead
        raise RuntimeError("the network limit for sandboxed builds works only on macOS: set it to open in Settings")
    if not k:
        return list(argv)
    folders, prefixes = _defaults(Path.home(), signin)
    if grok:   # a save renames a new file over it: see _defaults. Linux binds the file itself
        folders, prefixes = (folders + [_real(grok)], prefixes) if k != "sandbox-exec" else (folders, [*prefixes, _real(grok)])
    own = [_real(p) for p in writable]
    owner = own[0] if own else run_temp()
    cache, users = cache_dir(owner), _user_dirs(owner)
    folders += [cache, *users]
    env = cache_env(cache)
    mine = own + net["writable"]
    folders = mine + folders
    # a checkout's `.git` points git at its data: a build that changed it could make later git run code
    protect = [os.path.join(f, ".git") for f in mine if os.path.lexists(os.path.join(f, ".git"))] + [os.path.realpath(desk_built_root())]
    protect += [h for f in net["writable"] for h in _outside_hooks(f) + _bare_inside(f) if not any(_within(h, o) for o in own)]
    roots = list(dict.fromkeys(folders))
    merge_key = os.path.realpath(merge_key_dir())
    # the keys of merge records and of hidden run secrets, and the audit lines that wait
    closed = [merge_key, os.path.realpath(connectors.hidden_dir()), os.path.realpath(state_dir() / "audit")]
    terminals = _shut(_terminals() + (_containers(Path.home()) if k == "sandbox-exec" and (runsecrets.HIDING or not net.get("docker")) else []), roots)
    # a later command is given these folders again, by their paths: none may move one, or a folder above it, and leave a link there
    above = [d for h in [*roots, *protect, *closed, *terminals, *net["hidden"]] for d in _on_the_way(h, roots, prefixes)]
    # the settings of the user's organization hold the secret header of the audit lines. macOS keeps them there once more, all in one file.
    # Without any an engine inside (a check that starts `prac`) must see that there are none: only the reading is closed then (profile)
    hide = _hidden(Path.home()) + net["hidden"] + closed
    if k != "sandbox-exec" or os.path.lexists(managed.MAC):
        hide.append(os.path.realpath(managed.MAC.parent if k == "sandbox-exec" else managed.LINUX))
    private = _private_roots()
    keychains = _real(Path.home() / "Library/Keychains")
    hide += [] if signin or not os.path.isdir(keychains) else [keychains]
    claude_home, codex_home = _agent_homes()
    hide += [] if signin else [codex_home]
    hide += ([_real(p) for p in (Path(claude_home) / "plugins", Path(claude_home) / "settings.json", Path.home() / ".cursor")] if grok
             else [] if signin else [_grok_home()])
    opening = gateway.opening
    if opening and not limited:
        argv = ["/usr/bin/env", *gateway.variables(proxy_port([], True)), *gateway.GIVE, *argv]
    if k == "sandbox-exec":
        via, ports = [], []
        if limited:   # the CLIs and most tools take a proxy from the environment; whatever ignores it gets no network
            ports = [proxy_port([*hosts, *net['hosts'], *(opening.hosts if opening else ())])]   # a hidden secret's host is meant to be reached
            argv = ["/usr/bin/env", *gateway.variables(ports[0]), *gateway.GIVE, *argv] if opening else argv
            with _lock:
                ports += _service_ports
            # a local host:port named in Settings (a database on this Mac) is reached directly: NO_PROXY below
            # and so is a model source on this Mac (a local gateway): NO_PROXY sends the CLI there directly
            ports += [(lambda p: p if p == "*" else int(p))(h.rsplit(":", 1)[1])
                      for h in [*map(host_port, hosts), *net["hosts"]] if h.rsplit(":", 1)[0] in ("localhost", "127.0.0.1")]
            # and the local address that stands for a host it lets through (a model source, a remote connector)
            ports += gateway.ports({*map(host_port, hosts), *net["hosts"]})
            proxy = f"http://127.0.0.1:{ports[0]}"
            via = ["/usr/bin/env", f"HTTPS_PROXY={proxy}", f"https_proxy={proxy}", f"HTTP_PROXY={proxy}",
                   f"http_proxy={proxy}", "NO_PROXY=localhost,127.0.0.1,::1", "no_proxy=localhost,127.0.0.1,::1"]
        return [SANDBOX_EXEC, "-p", profile(folders, prefixes, protect + net["hidden"] + closed, hide, limited, net["writable"], own, ports,
                                            [*(f for f in roots if f != "/dev"), run_temp(), *above],
                                            [] if signin else [SECURITY], launch, private,
                                            [*own, run_temp()] if runsecrets.HIDING else [], terminals, mark, _account_home() if mark else ""),
                # its own tmux and screen keep their sockets elsewhere
                "/usr/bin/env", *(x for n in _TERMINAL for x in ("-u", n)), f"TMUX_TMPDIR={run_temp()}", f"SCREENDIR={run_temp()}",
                # the run's own temp folder: Chrome, and what is built on it, reads only a variable of its own
                *(f"{n}={v}" for n, v in env.items()), *([f"DIRHELPER_USER_DIR_SUFFIX={_user_suffix(owner)}"] if users else []),
                f"TMPDIR={run_temp()}", f"MAC_CHROMIUM_TMPDIR={run_temp()}", *via, *argv]
    inside = [p for f in net["writable"] for p in _git_inside(f, names=(".git", ".practorum"))]
    protect += [p for p in inside if os.path.basename(p) == ".git"]   # a checkout in an extra folder keeps its .git
    out = [bwrap(), "--ro-bind", "/", "/", "--dev-bind", "/dev", "/dev"]
    if wsl():   # the Windows drives, and /init with its sockets, which starts Windows programs outside any sandbox
        sock = os.path.dirname(os.environ.get("WSL_INTEROP", "")) or "/run/WSL"
        for p in dict.fromkeys(["/mnt", *windows_drives(), "/run/WSL", sock]):
            out += ["--tmpfs", p] if p == "/mnt" or (os.path.isdir(p) and not _within(p, "/mnt")) else []
        out += ["--ro-bind", "/dev/null", "/init", "--unsetenv", "WSL_INTEROP"]
    # in a run with a hidden secret the temp folders are the run's own, with no socket of another program in them
    temps = sorted(t for t in _temps() if os.path.isdir(t)) if runsecrets.HIDING else []
    for t in temps:
        out += ["--bind-try", run_temp(), t]
    # what is in a temp folder that was replaced is not there, unless a folder that was bound back has it
    back = [f for f in roots if f not in temps]
    gone = lambda p: any(_within(p, t) for t in temps) and not any(_within(p, f) for f in back)   # noqa: E731
    # Linux moves or removes no mount point: so the folders above are bound too, each before what is in it
    for f in sorted({*folders, *above}):
        if f == "/dev" or f in temps or not any(_within(b, f) or _within(f, b) for b in back):
            continue
        # one that does not exist is skipped; one that is there only for the folder in it is empty, not the computer's own
        out += ["--tmpfs", f] if gone(f) else ["--bind-try", f, f]
    if opening and temps:   # it may be in one of them
        out += ["--ro-bind", opening.file, opening.file]
    # shortcut: a `.practorum` made after this start is not covered (bwrap binds only what exists); macOS denies by name
    run_dirs = [p for p in inside if os.path.basename(p) == ".practorum"]
    for p in run_dirs:
        out += ["--ro-bind", p, p]
    for f in own if run_dirs else []:   # a build's own worktree inside a run folder stays writable
        out += ["--bind-try", f, f]
    # the copies of built apps, made now if missing: else a command could make the folder, and what it put there would be near
    # what a start copies later
    os.makedirs(os.path.realpath(desk_built_root()), mode=0o700, exist_ok=True)
    for p in protect:   # shortcut: bwrap binds only what is there, so a bare repository's missing commondir may be made
        out +=["--ro-bind", p, p] if os.path.lexists(p) else []
    # Linux keeps claude's sign-in in a file and every other secret in Secret Service, reached over the session bus, which is
    # closed to the agent CLI too.
    # A CLI saves a sign-in by renaming a new file over it, which drops a mask on the file itself: so whole folders,
    # made now if missing, since bwrap masks only what exists
    if runsecrets.HIDING or not net.get("docker"):
        hide += _containers(Path.home())
    for d in [] if signin else [claude_home, codex_home]:
        os.makedirs(d, mode=0o700, exist_ok=True)
    out += [] if signin else ["--tmpfs", claude_home]   # before what the user hides, which may be in it
    for e in sorted(os.listdir(claude_home)) if source and not signin else []:   # its settings and skills come back, its sign-in does not
        f = os.path.join(claude_home, e)
        if not e.startswith(".credentials"):   # a link stays a link: what it leads to may be closed
            out += ["--symlink", os.readlink(f), f] if os.path.islink(f) else ["--ro-bind-try", f, f]
    for d in closed:
        os.makedirs(d, mode=0o700, exist_ok=True)   # made now too: a key made while this runs stays hidden
    for d in terminals:   # made now: a tmux the user starts while this runs stays closed. 0700, as tmux wants its folder
        if os.path.basename(d).startswith("tmux-"):
            with suppress(OSError):
                os.mkdir(d, 0o700)
    for n in (*_DESKTOP, *_TERMINAL):
        out += ["--unsetenv", n]
    run = f"/run/user/{os.getuid()}"
    if os.path.isdir("/run/user"):   # the folder above too: a session that starts while this runs mounts its own in it
        out += ["--tmpfs", "/run/user", "--dir", run, "--setenv", "XDG_RUNTIME_DIR", run]
    for p in hide + [p for p in _shut(_desktop(), roots) + terminals if not (os.path.islink(p) or _within(p, "/run/user") or gone(p))]:
        out += ["--tmpfs", p] if os.path.isdir(p) else ["--ro-bind", "/dev/null", p] if os.path.exists(p) else []
    for n in ("TMUX_TMPDIR", "SCREENDIR", "TMPDIR"):   # where its own tmux and screen keep their sockets, and its temp files
        out += ["--setenv", n, "/tmp" if temps else run_temp()]
    for n, v in env.items():
        out += ["--setenv", n, v]
    # the QA recordings and the jobs: only a pass's or a job's own folder in them comes back. Made now if missing: bwrap
    # hides only what exists, and one may start while this command runs
    for q in private:
        os.makedirs(q, mode=0o700, exist_ok=True)
        out += ["--tmpfs", q] + [x for f in own if _within(f, q) for x in ("--bind", f, f)]
    # bwrap follows a link at the place of a mount, and makes what is missing there: in the run's own temp folder a command
    # before this one may have left such a link. shortcut: one that still runs could after this look; then an empty folder is made
    for t in temps:
        for p in {p for p in out if _within(p, t)}:
            gitutil.real(os.path.join(run_temp(), os.path.relpath(p, t)))
    out += ["--unshare-pid", "--proc", "/proc"]   # another process's /proc/<pid>/root would still show what is hidden
    return [*(_scope() if scoped() else []), *out, "--die-with-parent", "--", *argv]
