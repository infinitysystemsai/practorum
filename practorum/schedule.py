"""Schedules for automations: 5-field cron expressions and plain words, turned into launchd entries.

A cron expression is `minute hour day month weekday` with `*`, numbers, `a-b` ranges, `,` lists and `/n`
steps, 3-letter month and weekday names, and @hourly / @daily / @weekly / @monthly / @yearly. When both the
day and the weekday are restricted, either one matching is enough (as in cron). launchd's
StartCalendarInterval has no ranges or steps, so the expression is expanded into one entry per combination
of the restricted fields; a schedule that needs more than MAX_ENTRIES, that runs more often than every
MIN_GAP minutes, or that never matches a date is refused. `L`, `W`, `#` and `?` cannot be expressed.

Plain words are read by a small deterministic parser (no model): "every weekday at 9", "every 2 hours",
"every 15 minutes", "mondays and thursdays at 17:30", "every month on the 1st at 8am", "hourly at :15",
"at noon on weekends". Words that only make sense as a plain interval (every 90 minutes) give
{"every": minutes}; the rest give a cron expression.
"""
from __future__ import annotations
import datetime as dt
import itertools
import re

MIN_GAP = 5          # minutes between runs at least (as MIN_EVERY in automations.py)
MAX_ENTRIES = 600    # launchd entries one schedule may expand to (every 5 min, 9 to 17, weekdays: 540)
_FIELDS = (("minute", 0, 59), ("hour", 0, 23), ("day", 1, 31), ("month", 1, 12), ("weekday", 0, 7))
_MONTHS = ("jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec")
_DOWS = ("sun", "mon", "tue", "wed", "thu", "fri", "sat")
_MACROS = {"@hourly": "0 * * * *", "@daily": "0 0 * * *", "@midnight": "0 0 * * *", "@weekly": "0 0 * * 0",
           "@monthly": "0 0 1 * *", "@yearly": "0 0 1 1 *", "@annually": "0 0 1 1 *"}
_CRONISH = re.compile(r"^(@[a-z]+|[\d*][^\s]*(\s+[^\s]+){4})$")


def looks_like_cron(text: str) -> bool:
    return bool(_CRONISH.match(" ".join(text.lower().split())))


def _value(tok: str, name: str, names) -> int:
    if tok.isdigit():
        return int(tok)
    if names and tok.lower() in names:
        return names.index(tok.lower()) + (1 if name == "month" else 0)
    raise ValueError(f"cron: {name} {tok!r} is not a number")


def _field(text: str, name: str, lo: int, hi: int) -> set[int]:
    names = _MONTHS if name == "month" else _DOWS if name == "weekday" else None
    out: set[int] = set()
    for part in text.split(","):
        rng, sep, step_s = part.partition("/")
        if not rng or part.count("/") > 1 or (sep and (not step_s.isdigit() or int(step_s) == 0)):
            raise ValueError(f"cron: {name} field {text!r} is not valid")
        step = int(step_s) if sep else 1
        if rng == "*":
            a, b = lo, hi
        elif "-" in rng:
            x, y = rng.split("-", 1)
            a, b = _value(x, name, names), _value(y, name, names)
        else:
            a = _value(rng, name, names)
            b = hi if sep else a   # "5/15" means from 5 on, every 15
        if not (lo <= a <= hi and lo <= b <= hi) or a > b:
            raise ValueError(f"cron: {name} {rng!r} is outside {lo}-{hi}")
        out.update(range(a, b + 1, step))
    if name == "weekday" and 7 in out:   # 7 is Sunday too
        out = (out - {7}) | {0}
    return out


def parse_cron(expr: str) -> dict:
    """The expression's fields as sets: {"minute", "hour", "day", "month", "weekday"}."""
    text = " ".join(str(expr or "").split())
    text = _MACROS.get(text.lower(), text)
    if re.search(r"[LW#?]", text):
        raise ValueError("cron: L, W, # and ? cannot be expressed in a launchd schedule")
    parts = text.split(" ")
    if len(parts) != 5:
        raise ValueError("cron: give 5 fields (minute hour day month weekday), e.g. 0 9 * * 1-5")
    out = {name: _field(p, name, lo, hi) for p, (name, lo, hi) in zip(parts, _FIELDS)}
    return out


def _full(fields: dict, name: str) -> bool:
    lo, hi = next((lo, hi) for n, lo, hi in _FIELDS if n == name)
    return fields[name] >= set(range(lo, (6 if name == "weekday" else hi) + 1))   # weekday 7 was folded into 0


def _day_matches(fields: dict, d: dt.date) -> bool:
    if d.month not in fields["month"]:
        return False
    dom, dow = d.day in fields["day"], (d.weekday() + 1) % 7 in fields["weekday"]
    rd, rw = not _full(fields, "day"), not _full(fields, "weekday")
    return (dom or dow) if rd and rw else dom and dow


def next_times(fields: dict, after: dt.datetime, n: int = 3) -> list[dt.datetime]:
    """The next `n` times the fields match, strictly after `after` (local time, minute precision)."""
    out: list[dt.datetime] = []
    day = after.date()
    hours, minutes = sorted(fields["hour"]), sorted(fields["minute"])
    for _ in range(366 * 5):   # a 29th of February comes within 5 years
        if _day_matches(fields, day):
            for h in hours:
                for m in minutes:
                    t = dt.datetime(day.year, day.month, day.day, h, m)
                    if t > after:
                        out.append(t)
                        if len(out) >= n:
                            return out
        day += dt.timedelta(days=1)
    return out


def launchd_entries(fields: dict) -> list[dict]:
    """StartCalendarInterval entries (an OR of dicts, each an AND of its keys) for the fields."""
    keys = [(k, sorted(fields[n])) for k, n in (("Month", "month"), ("Hour", "hour"), ("Minute", "minute"))
            if not _full(fields, n)]
    rd, rw = not _full(fields, "day"), not _full(fields, "weekday")
    alts = ([("Day", sorted(fields["day"]))] if rd else []) + ([("Weekday", sorted(fields["weekday"]))] if rw else [])
    count = 1
    for _, vals in keys:
        count *= len(vals)
    count *= sum(len(v) for _, v in alts) or 1
    if count > MAX_ENTRIES:
        raise ValueError(f"launchd needs one entry per time: this schedule needs {count} (at most {MAX_ENTRIES}); "
                         "use fewer times, or an interval")
    out = []
    for alt in alts or [None]:
        groups = keys + ([(alt[0], alt[1])] if alt else [])
        for combo in itertools.product(*[[(k, v) for v in vals] for k, vals in groups]):
            out.append(dict(combo))
    return out


def check_cron(expr: str, now: dt.datetime | None = None) -> dict:
    """Validate an expression: it parses, matches a date, runs at most every MIN_GAP minutes and fits launchd.
    Returns its fields."""
    fields = parse_cron(expr)
    now = now or dt.datetime.now().replace(second=0, microsecond=0)
    soon = next_times(fields, now, 200)
    if not soon:
        raise ValueError("cron: this schedule never runs (no date matches it)")
    if any((b - a).total_seconds() < MIN_GAP * 60 for a, b in zip(soon, soon[1:])):
        raise ValueError(f"cron: runs must be at least {MIN_GAP} minutes apart")
    launchd_entries(fields)
    return fields


# --- plain words -----------------------------------------------------------
_NUMS = {"a": 1, "an": 1, "one": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6, "seven": 7, "eight": 8,
         "nine": 9, "ten": 10, "eleven": 11, "twelve": 12, "fifteen": 15, "twenty": 20, "thirty": 30, "other": 2}
_FILLER = {"every", "each", "on", "the", "of", "and", ",", "at", "in", "run", "runs", "please"}
_TIME = re.compile(r"^(\d{1,2})(?:[:.](\d{2}))?(am|pm)?$")
_ORD = re.compile(r"^(\d{1,2})(st|nd|rd|th)$")
_HELP = "try e.g. \"every weekday at 9\", \"every 2 hours\" or a cron expression like 0 9 * * 1-5"


def _num(tok: str) -> int | None:
    return int(tok) if tok.isdigit() else _NUMS.get(tok)


def _dow(tok: str) -> int | None:
    t = tok.rstrip("s") if len(tok) > 4 else tok   # "mondays"
    for i, d in enumerate(_DOWS):
        full = ("sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday")[i]
        if t in (d, full) or (len(t) >= 3 and full.startswith(t)):
            return i
    return None


def _clock(tok: str) -> tuple[int, int] | None:
    if tok == "noon":
        return 12, 0
    if tok == "midnight":
        return 0, 0
    m = _TIME.match(tok)
    if not m:
        return None
    h, mi, ap = int(m[1]), int(m[2] or 0), m[3]
    if ap:
        if not 1 <= h <= 12:
            return None
        h = h % 12 + (12 if ap == "pm" else 0)
    return (h, mi) if h <= 23 and mi <= 59 else None


def _interval(t: str) -> dict | None:
    m = re.match(r"^every (\w+) (minutes?|mins?|m)$", t)
    if m and _num(m[1]):
        n = _num(m[1])
        if n < MIN_GAP:
            raise ValueError(f"schedule: runs must be at least {MIN_GAP} minutes apart")
        return {"cron": f"*/{n} * * * *"} if 60 % n == 0 else {"every": n}
    if re.match(r"^every minute$", t):
        raise ValueError(f"schedule: runs must be at least {MIN_GAP} minutes apart")
    m = re.match(r"^(?:every (\w+) (?:hours?|hrs?|h)|every hour|hourly)(?: at (?:minute (\d{1,2})|:(\d{2})|(\d{1,2}) past))?$", t)
    if m:
        n = _num(m[1]) if m[1] else 1
        if not n:
            return None
        minute = int(m[2] or m[3] or m[4] or 0)
        if minute > 59:
            raise ValueError("schedule: a minute is 0 to 59")
        if 24 % n == 0:
            return {"cron": f"{minute} {'*' if n == 1 else f'*/{n}'} * * *"}
        return {"every": n * 60}
    return None


def parse_words(text: str) -> dict:
    """Plain words to {"cron": expr} or {"every": minutes}; ValueError with a hint when they cannot be read."""
    t = " ".join(str(text or "").lower().replace(",", " , ").split()).strip(" .")
    t = re.sub(r"(\d)\s+(a\.?m\.?|p\.?m\.?)(?=\s|$)", lambda m: m[1] + m[2].replace(".", ""), t)
    t = re.sub(r"\b(a|p)\.m\.?(?=\s|$)", r"\1m", t)
    if not t:
        raise ValueError("schedule: say when it runs, " + _HELP)
    got = _interval(re.sub(r"^(run |runs )", "", t))
    if got:
        return got
    toks: list[str] = []
    for tok in t.split():
        toks += [x for x in re.split(r"(-)", tok) if x] if "-" in tok and not _TIME.match(tok) else [tok]
    dows: set[int] = set()
    doms: set[int] = set()
    times: list[tuple[int, int]] = []
    month = week = in_times = False
    last_dow = None
    i = 0
    while i < len(toks):
        tok = toks[i]
        if tok == "at":
            in_times = True
        elif tok in ("to", "through", "thru", "-") and last_dow is not None and i + 1 < len(toks) and _dow(toks[i + 1]) is not None:
            a, b = last_dow, _dow(toks[i + 1])
            dows |= set(range(a, b + 1)) if a <= b else set(range(a, 7)) | set(range(0, b + 1))
            i += 1
        elif (c := _clock(tok)) is not None and (in_times or not tok.isdigit()):
            times.append(c)
            in_times = True
        elif (m := _ORD.match(tok)) is not None:
            if not 1 <= int(m[1]) <= 31:
                raise ValueError("schedule: a day of the month is 1 to 31")
            doms.add(int(m[1]))
            in_times = False
        elif tok in ("weekday", "weekdays"):
            dows |= {1, 2, 3, 4, 5}
            in_times = False
        elif tok in ("weekend", "weekends"):
            dows |= {0, 6}
            in_times = False
        elif tok in ("day", "days", "daily", "night", "morning"):
            in_times = False
        elif tok in ("week", "weeks", "weekly"):
            week, in_times = True, False
        elif tok in ("month", "months", "monthly"):
            month, in_times = True, False
        elif tok == "last":
            raise ValueError("schedule: the last day of a month cannot be expressed in a launchd schedule")
        elif (d := _dow(tok)) is not None:
            dows.add(d)
            last_dow = d
            in_times = False
        elif tok in _FILLER:
            if tok not in ("and", ","):
                in_times = False
        else:
            raise ValueError(f"schedule: could not read {tok!r}; " + _HELP)
        i += 1
    if not (dows or doms or times or month or week or "day" in toks or "daily" in toks):
        raise ValueError("schedule: say when it runs, " + _HELP)
    if dows and doms:
        raise ValueError("schedule: pick weekdays or days of the month, not both")
    if month and not doms:
        doms = {1}
    if week and not dows:
        dows = {1}
    times = times or [(9, 0)]
    if len({m for _, m in times}) > 1:
        raise ValueError("schedule: several times of day must share the same minute (9:00 and 17:00, not 9:00 and 17:30)")
    hours = ",".join(str(h) for h in sorted({h for h, _ in times}))
    j = lambda s: ",".join(str(x) for x in sorted(s)) if s else "*"
    return {"cron": f"{times[0][1]} {hours} {j(doms)} * {j(dows)}"}
