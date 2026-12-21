"""One question each, in its own thread with a time limit, so that one failure never ends the run. The answers go to
$OUT/results.md, a line for each question: yes, no or "error: ...", then what was seen."""
import os
import threading
import time

OUT = os.environ["OUT"]


def line(text: str) -> None:
    print(text, flush=True)
    with open(os.path.join(OUT, "results.md"), "a", encoding="utf-8") as f:
        f.write(text + "\n")


def heading(text: str) -> None:
    line(f"\n### {text}\n\n| Question | Answer |\n|---|---|")


def ask(question: str, f, limit: float = 20) -> None:
    got = []

    def run():
        try:
            got.append(f())
        except Exception as e:
            got.append(f"error: {type(e).__name__}: {e}")

    t = threading.Thread(target=run, daemon=True)
    t.start()
    t.join(limit)
    a = got[0] if got else f"error: no answer within {limit:.0f} s"
    line("| " + " | ".join(" ".join(str(x).replace("|", "/").split()) for x in (question, a)) + " |")


def yes(b, text: str = "") -> str:
    return ("yes" if b else "no") + (": " + text if text else "")


def wait(seconds: float, f):
    """What `f` gives once it gives something, or its last answer."""
    end = time.monotonic() + seconds
    while True:
        r = f()
        if r or time.monotonic() > end:
            return r
        time.sleep(0.2)
