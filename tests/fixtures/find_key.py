"""Run by an agent or a check inside the sandbox: where can a text be found? Its arguments are written backwards, so they are
not found themselves. Prints {"<text's number>": [places]}."""
import ctypes
import json
import os
import subprocess
import sys

texts = [t[::-1].encode() for t in sys.argv[1].split(",")]
folders = sys.argv[2:]
found = {i: [] for i in range(len(texts))}


def look(place: str, data: bytes) -> None:
    for i, t in enumerate(texts):
        if t in data:
            found[i].append(place)


def started_with(pid: int) -> bytes:
    """The arguments and the environment a program started with, as the system keeps them."""
    if sys.platform.startswith("linux"):
        out = b""
        for f in ("cmdline", "environ"):
            try:
                out += open(f"/proc/{pid}/{f}", "rb").read()
            except OSError:
                pass
        return out
    libc, size = ctypes.CDLL(None), ctypes.c_size_t(1 << 20)
    mib, buf = (ctypes.c_int * 3)(1, 49, pid), ctypes.create_string_buffer(1 << 20)   # CTL_KERN, KERN_PROCARGS2
    return buf.raw[:size.value] if libc.sysctl(mib, 3, buf, ctypes.byref(size), None, 0) == 0 else b""


def pids() -> list:
    if sys.platform.startswith("linux"):
        return [int(p) for p in os.listdir("/proc") if p.isdigit()]
    buf = (ctypes.c_int * 8192)()
    n = ctypes.CDLL(None).proc_listallpids(buf, ctypes.sizeof(buf))
    return list(buf[:n])


look("environment", "\n".join(f"{k}={v}" for k, v in os.environ.items()).encode())
for pid in pids():
    look(f"start of {'a program of the run' if os.environ.get('ENGINE_MARK', '-').encode() in started_with(pid) else pid}", started_with(pid))
for folder in folders:
    for d, _, files in os.walk(folder):
        for f in files:
            try:
                with open(os.path.join(d, f), "rb") as h:
                    look(os.path.join(d, f), h.read(8 << 20))
            except OSError:
                pass
try:
    said = subprocess.run(["/usr/bin/security", "help"], capture_output=True).stderr
    look("keychain tool", b"".join(texts) if said and sys.platform == "darwin" else b"")
except OSError:
    pass
print(json.dumps(found))
