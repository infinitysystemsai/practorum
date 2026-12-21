"""The file steps of practorum/desk_mcp.py on a drive of Windows, run inside WSL 2: python3 wsl_files.py <repo> <folder on /mnt/c>.
Writes a line for each question to <folder>/results.md. Windows' part is done by its own PowerShell."""
import json
import os
import subprocess
import sys
import time
from pathlib import Path

repo, base = Path(sys.argv[1]), Path(sys.argv[2])
sys.path.insert(0, str(repo / "practorum"))
import desk_mcp  # noqa: E402

base.mkdir(parents=True, exist_ok=True)
results = open(base / "results.md", "w")


def ask(question, f):
    try:
        a = f()
    except Exception as e:  # a failure is an answer too
        a = f"error: {type(e).__name__}: {e}"
    line = f"| {question} | {str(a).replace('|', '/')} |"
    print(line, flush=True)
    results.write(line + "\n")


def win(p) -> str:
    return subprocess.check_output(["wslpath", "-w", str(p)], text=True).strip()


def ps(code: str) -> str:
    return subprocess.run(["powershell.exe", "-NoProfile", "-Command", code], capture_output=True, text=True, timeout=60).stdout.strip()


def holding(path, share: str):
    """Windows keeps this file open."""
    p = subprocess.Popen(["powershell.exe", "-NoProfile", "-Command", f"$f=[IO.File]::Open('{win(path)}','Open','Read','{share}'); 'open'; [Console]::In.ReadLine()"],
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    assert p.stdout.readline().strip() == "open"
    return p


chat = base / "chat"
chat.mkdir(exist_ok=True)
desk = desk_mcp.Desk(chat)


def folder():
    fd = desk_mcp._folder(chat, "requests", make=True)
    os.close(fd)
    return f"yes: mode {oct((chat / 'desk' / 'requests').stat().st_mode & 0o777)} (asked for 0o700)"


def link(where: Path, f):
    where.symlink_to("/etc" if f is folder else "/etc/hostname")
    try:
        f()
        return "no: the link was followed"
    except OSError as e:
        return f"yes: refused ({e.strerror})"
    finally:
        where.unlink()


def linked_folder():
    (chat / "desk").rename(chat / "desk-real")
    try:
        return link(chat / "desk", folder)
    finally:
        (chat / "desk-real").rename(chat / "desk")


def junction():
    (chat / "desk").rename(chat / "desk-real")
    try:
        said = ps(f"New-Item -ItemType Junction -Path '{win(chat)}\\desk' -Target '{win(chat / 'desk-real')}' | Out-Null; $?")
        try:
            folder()
            return f"no: it was followed (made: {said})"
        except OSError as e:
            return f"yes: refused ({e.strerror}; made: {said})"
    finally:
        ps(f"cmd /c rmdir '{win(chat)}\\desk'")
        (chat / "desk-real").rename(chat / "desk")


def filed(rid="d-1"):
    fd = desk_mcp._folder(chat, "requests", make=True)
    desk._file(fd, rid, {"tool": "see", "args": {}, "at": time.time()})
    return fd


def file_it():
    filed()
    f = chat / "desk" / "requests" / "d-1.json"
    return f"yes: {json.loads(f.read_text())['tool']}, mode {oct(f.stat().st_mode & 0o777)} (asked for 0o600); Windows reads it: {ps(f'Get-Content {win(f)!r}'.replace(chr(92) * 2, chr(92)))[:40]!r}"


def unlink_open(share):
    def f():
        fd = filed("d-2")
        p = holding(chat / "desk" / "requests" / "d-2.json", share)
        try:
            os.unlink("d-2.json", dir_fd=fd)
            said = "yes"
        except OSError as e:
            said = f"no: {e.strerror}"
        there = (chat / "desk" / "requests" / "d-2.json").exists()
        p.communicate("\n")
        return f"{said}; still listed while open: {there}, afterwards: {(chat / 'desk' / 'requests' / 'd-2.json').exists()}"
    return f


def rename_by_windows():
    fd = filed("d-3")
    desk.filed = (fd, "d-3")
    here = win(chat / "desk" / "requests")
    ps(f"Rename-Item '{here}\\d-3.json' 'd-3.taken'")
    back = desk.take_back()
    return f"{'no' if back else 'yes'}: take_back says {back}; there: {sorted(os.listdir(fd))}"


def answer():
    (chat / "desk" / "responses").mkdir(exist_ok=True)
    here = win(chat / "desk" / "responses")
    ps(f"Set-Content -Encoding ascii '{here}\\x.tmp' '{{\"ok\":true,\"text\":\"fine\"}}'; Rename-Item '{here}\\x.tmp' 'd-4.json'")
    got = desk._answer("d-4")
    return f"yes: {got}; removed: {not (chat / 'desk' / 'responses' / 'd-4.json').exists()}"


def linked_answer():
    f = chat / "desk" / "responses" / "d-5.json"
    f.symlink_to("/etc/hostname")
    try:
        return f"no: {desk._answer('d-5')}"
    except (OSError, ValueError) as e:
        return f"yes: refused ({e})"
    finally:
        f.unlink(missing_ok=True)


def clocks(label):
    f = base / f"clock-{label}"
    a = time.time()
    f.write_text("x")
    seen = float(ps(f"([DateTimeOffset](Get-Item '{win(f)}').LastWriteTimeUtc).ToUnixTimeMilliseconds()")) / 1000
    b = time.time()
    now = float(ps("[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()")) / 1000
    c = time.time()
    return (f"the clock of WSL minus that of Windows: {(b + c) / 2 - now:.1f} s; the file's time (as Windows sees it) minus the clock of WSL when it was "
            f"written: {seen - a:.1f} s; the same seen from WSL: {f.stat().st_mtime - a:.1f} s")


def behind():
    subprocess.run(["wsl.exe", "-u", "root", "--", "date", "-s", "-300 seconds"], capture_output=True, timeout=30)
    return clocks("behind")


ask("The folders of a request are made and opened step by step", folder)
ask("A link in place of the folder is refused", linked_folder)
ask("A junction (made by Windows) in place of the folder is refused", junction)
ask("A request is written, renamed and read by Windows", file_it)
ask("A request can be removed while Windows has it open, sharing read and write", unlink_open("ReadWrite"))
ask("The same, sharing also delete (as Rust opens files)", unlink_open("ReadWrite,Delete"))
ask("The same, sharing nothing", unlink_open("None"))
ask("Windows takes a request by renaming it, and take_back sees that", rename_by_windows)
ask("An answer of Windows is read and removed", answer)
ask("A link in place of an answer is refused", linked_answer)
ask("Clocks", lambda: clocks("now"))
ask("Clocks, after the clock of WSL was put back by 5 minutes", behind)
