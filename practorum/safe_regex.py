"""A small regular expression subset for patterns from outside (a webhook filter), matched in linear time.

Python's `re` backtracks: a pattern like `^(a+)+$` can take forever on a short text. This one compiles to a program
for a Pike VM, which walks the text once and keeps at most one thread per instruction, so its time is bounded by
text length × program size, whatever the pattern.

Supported: literal characters, `.`, classes `[a-z_]` and `[^…]`, `\\d \\w \\s` (and `\\D \\W \\S`), escaped
punctuation, groups `( … )`, `|`, `* + ?`, `{n}`, `{n,}`, `{n,m}` (n, m ≤ 50), and `^ $`. Refused: backreferences,
lookaround and any `(?…)`, `\\b`, lazy or possessive quantifiers, and patterns over the size caps.
`search` looks for a match anywhere in the first SUBJECT_MAX characters of the text.
"""
from __future__ import annotations

import time

PATTERN_MAX = 200     # characters of a pattern
PROGRAM_MAX = 400     # instructions after {n,m} is spelled out
REPEAT_MAX = 50       # the largest n or m in {n,m}
SUBJECT_MAX = 4096    # characters of a text that are looked at
TIME_MAX = 1.0        # seconds a search may take before it gives up as no match

_PUNCT = set("\\.^$|?*+()[]{}/-_:#@!%&,;<>=~'\"` ")
_CLASSES = {"d": lambda c: c.isdigit() and c.isascii(), "w": lambda c: (c.isalnum() and c.isascii()) or c == "_",
            "s": lambda c: c in " \t\n\r\f\v"}
_CONTROL = {"t": "\t", "n": "\n", "r": "\r"}


class _Parser:
    def __init__(self, text: str):
        self.s, self.i = text, 0

    def fail(self, why: str):
        raise ValueError(f"the pattern {why} (at character {self.i + 1})")

    def peek(self) -> str:
        return self.s[self.i] if self.i < len(self.s) else ""

    def take(self) -> str:
        c = self.peek()
        self.i += 1
        return c

    def alt(self):
        branches = [self.seq()]
        while self.peek() == "|":
            self.take()
            branches.append(self.seq())
        return branches[0] if len(branches) == 1 else ("alt", branches)

    def seq(self):
        items = []
        while self.peek() and self.peek() not in "|)":
            items.append(self.repeat())
        return ("seq", items)

    def repeat(self):
        atom = self.atom()
        c = self.peek()
        if c in ("*", "+", "?"):
            self.take()
            lo, hi = {"*": (0, None), "+": (1, None), "?": (0, 1)}[c]
        elif c == "{":
            lo, hi = self.braces()
        else:
            return atom
        if self.peek() in ("*", "+", "?", "{"):
            self.fail("repeats a repeat (lazy and possessive forms are not supported)")
        return ("rep", atom, lo, hi)

    def number(self) -> int:
        start = self.i
        while self.peek().isdigit() and self.peek().isascii():
            self.take()
        if start == self.i or self.i - start > 3:
            self.fail("needs a number in { }")
        return int(self.s[start:self.i])

    def braces(self):
        self.take()
        lo = self.number()
        hi = lo
        if self.peek() == ",":
            self.take()
            hi = None if self.peek() == "}" else self.number()
        if self.take() != "}":
            self.fail("has an unclosed {")
        if lo > REPEAT_MAX or (hi is not None and (hi > REPEAT_MAX or hi < lo)):
            self.fail(f"repeats outside 0 to {REPEAT_MAX} or with the larger number first")
        return lo, hi

    def escape(self):
        c = self.take()
        if not c:
            self.fail("ends with a lone \\")
        if c.lower() in _CLASSES:
            test = _CLASSES[c.lower()]
            return ("pred", test if c.islower() else (lambda ch, t=test: not t(ch)))
        if c in _CONTROL:
            return ("char", _CONTROL[c])
        if c in _PUNCT:
            return ("char", c)
        self.fail(f"uses \\{c} (backreferences, \\b and other escapes are not supported)")

    def klass(self):
        self.take()
        neg = self.peek() == "^"
        if neg:
            self.take()
        parts, first = [], True
        while True:
            c = self.take()
            if not c:
                self.fail("has an unclosed [")
            if c == "]" and not first:
                break
            first = False
            if c == "\\":
                e = self.escape()
                if e[0] == "pred":
                    parts.append(e[1])
                    continue
                c = e[1]
            if self.peek() == "-" and self.i + 1 < len(self.s) and self.s[self.i + 1] != "]":
                self.take()
                hi = self.take()
                if hi == "\\":
                    e = self.escape()
                    if e[0] == "pred":
                        self.fail("has a range that ends in a class")
                    hi = e[1]
                if hi < c:
                    self.fail("has a range with the larger character first")
                parts.append(lambda ch, a=c, b=hi: a <= ch <= b)
            else:
                parts.append(lambda ch, a=c: ch == a)
        return ("pred", (lambda ch: not any(p(ch) for p in parts)) if neg else (lambda ch: any(p(ch) for p in parts)))

    def atom(self):
        c = self.peek()
        if c == "(":
            self.take()
            if self.peek() == "?":
                self.fail("uses (? … ) (lookaround, flags and named groups are not supported)")
            inner = self.alt()
            if self.take() != ")":
                self.fail("has an unclosed (")
            return inner
        if c in ("*", "+", "?", "{"):
            self.fail("repeats nothing")
        if c == ")":
            self.fail("has a ) with no (")
        if c == "[":
            return self.klass()
        self.take()
        if c == "\\":
            return self.escape()
        if c == ".":
            return ("pred", lambda ch: True)
        if c == "^":
            return ("bol",)
        if c == "$":
            return ("eol",)
        return ("char", c)


def _empty(node) -> bool:
    """Whether `node` compiles to no instruction at all, as `()` or `x{0}` do."""
    if node[0] == "seq":
        return all(_empty(n) for n in node[1])
    return node[0] == "rep" and (node[3] == 0 or _empty(node[1]))


def _emit(node, prog: list) -> None:
    """Append the instructions of `node`: ("pred", f), ("split", a, b), ("jmp", a), ("bol",), ("eol",)."""
    if len(prog) > PROGRAM_MAX:
        raise ValueError(f"the pattern is too big once its repeats are spelled out (over {PROGRAM_MAX} steps)")
    kind = node[0]
    if kind == "char":
        prog.append(("pred", lambda ch, a=node[1]: ch == a))
    elif kind in ("pred", "bol", "eol"):
        prog.append(node)
    elif kind == "seq":
        for n in node[1]:
            _emit(n, prog)
    elif kind == "alt":
        jumps = []
        for n in node[1][:-1]:
            split = len(prog)
            prog.append(None)
            _emit(n, prog)
            jumps.append(len(prog))
            prog.append(None)
            prog[split] = ("split", split + 1, len(prog))
        _emit(node[1][-1], prog)
        for j in jumps:
            prog[j] = ("jmp", len(prog))
    elif kind == "rep":
        _, atom, lo, hi = node
        if _empty(atom):   # repeating nothing is nothing; spelling it out would cost lo..hi copies with no step to cap
            return
        for _ in range(lo):
            _emit(atom, prog)
        if hi is None:   # atom*: L1 split L2, L3; L2 atom; jmp L1; L3
            split = len(prog)
            prog.append(None)
            _emit(atom, prog)
            prog.append(("jmp", split))
            prog[split] = ("split", split + 1, len(prog))
        else:
            ends = []
            for _ in range(hi - lo):   # each optional copy may stop the run
                ends.append(len(prog))
                prog.append(None)
                _emit(atom, prog)
            for e in ends:
                prog[e] = ("split", e + 1, len(prog))
    if len(prog) > PROGRAM_MAX:
        raise ValueError(f"the pattern is too big once its repeats are spelled out (over {PROGRAM_MAX} steps)")


class Pattern:
    def __init__(self, prog: list):
        self.prog = prog

    def search(self, text: str) -> bool:
        """Whether the pattern matches anywhere in the first SUBJECT_MAX characters of `text`."""
        text, prog, end = text[:SUBJECT_MAX], self.prog, len(self.prog)
        deadline = time.monotonic() + TIME_MAX

        def add(threads: list, seen: set, pc: int, at: int) -> bool:
            """Follow jumps, splits and anchors from pc; True when the end of the program (a match) is reached."""
            stack = [pc]
            while stack:
                pc = stack.pop()
                if pc in seen:
                    continue
                seen.add(pc)
                if pc == end:
                    return True
                op = prog[pc]
                if op[0] == "jmp":
                    stack.append(op[1])
                elif op[0] == "split":
                    stack.extend((op[2], op[1]))
                elif op[0] == "bol":
                    if at == 0:
                        stack.append(pc + 1)
                elif op[0] == "eol":
                    if at == len(text):
                        stack.append(pc + 1)
                else:
                    threads.append(pc)
            return False

        threads: list = []
        for at in range(len(text) + 1):
            seen: set = set()
            nxt: list = []
            for pc in threads:   # threads that read the previous character move on
                if add(nxt, seen, pc + 1, at):
                    return True
            if add(nxt, seen, 0, at):   # a new start at each position: search, not match
                return True
            if at == len(text):
                return False
            ch = text[at]
            threads = [pc for pc in nxt if prog[pc][1](ch)]
            if at % 256 == 255 and time.monotonic() > deadline:
                return False
        return False


def compile(pattern: str) -> Pattern:
    """The pattern checked and compiled; ValueError says what is wrong with it."""
    if not isinstance(pattern, str) or len(pattern) > PATTERN_MAX:
        raise ValueError(f"the pattern is longer than {PATTERN_MAX} characters")
    if any(ord(c) < 32 for c in pattern):
        raise ValueError("the pattern has a control character")
    p = _Parser(pattern)
    node = p.alt()
    if p.i < len(pattern):
        p.fail("has a ) with no (")
    prog: list = []
    _emit(node, prog)
    return Pattern(prog)
