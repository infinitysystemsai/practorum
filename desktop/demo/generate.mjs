// Builds the demo's example project for real and writes data.json: the files after each commit, the commits' ids
// and every diff between two of them. Run it again only when the example changes: `node demo/generate.mjs`.
// The tests of each stage run here, so the code the demo shows is code that works.
import { execFileSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "practorum-demo-"))
const run = (cmd, args, opts = {}) => execFileSync(cmd, args, { cwd: dir, encoding: "utf8", ...opts, env: { ...process.env, PYTHONDONTWRITEBYTECODE: "1", ...(opts.env || {}) } })
const git = (...a) => run("git", a, { env: { ...process.env, GIT_AUTHOR_DATE: "2026-12-14T09:00:00Z", GIT_COMMITTER_DATE: "2026-12-14T09:00:00Z" } })
const put = (file, text) => { fs.mkdirSync(path.dirname(path.join(dir, file)), { recursive: true }); fs.writeFileSync(path.join(dir, file), text) }

git("init", "-q", "-b", "main"); git("config", "user.email", "demo@example.com"); git("config", "user.name", "Demo")
const commits = []
const commit = (subject) => { git("add", "-A"); git("commit", "-q", "-m", subject); commits.push({ sha: git("rev-parse", "HEAD").trim(), subject }) }
const unittest = (target) => run("python3", ["-m", "unittest", ...(target ? [target] : [])], { stdio: ["ignore", "pipe", "pipe"] })

// ---- stage 0: the project as it is when the brief is written
put("billing/__init__.py", "")
put("billing/plans.py", `"""The plans on sale. Prices are whole cents a month."""
from dataclasses import dataclass


@dataclass(frozen=True)
class Plan:
    id: str
    name: str
    price_cents: int


PLANS = {
    "basic": Plan("basic", "Basic", 1999),
    "pro": Plan("pro", "Pro", 5000),
}
`)
put("billing/subscription.py", `from dataclasses import dataclass
from datetime import date


@dataclass
class Subscription:
    id: str
    plan: str
    period_start: date
    period_end: date
`)
put("billing/cli.py", `import sys
from datetime import date

from .plans import PLANS
from .subscription import Subscription

SUBSCRIPTIONS = {"sub_1": Subscription("sub_1", "basic", date(2026, 12, 1), date(2026, 12, 30))}


def main(argv):
    if len(argv) == 2 and argv[0] == "show" and argv[1] in SUBSCRIPTIONS:
        sub = SUBSCRIPTIONS[argv[1]]
        print(f"{sub.id}: {PLANS[sub.plan].name}, {sub.period_start} to {sub.period_end}")
        return 0
    print("usage: python3 -m billing show <subscription>", file=sys.stderr)
    return 2
`)
put("billing/__main__.py", `import sys

from .cli import main

sys.exit(main(sys.argv[1:]))
`)
put("tests/__init__.py", "")
put("tests/test_billing.py", `import io
import unittest
from contextlib import redirect_stdout

from billing.cli import main


class ShowTest(unittest.TestCase):
    def test_show_prints_the_plan_and_period(self):
        out = io.StringIO()
        with redirect_stdout(out):
            self.assertEqual(main(["show", "sub_1"]), 0)
        self.assertEqual(out.getvalue().strip(), "sub_1: Basic, 2026-12-01 to 2026-12-30")
`)
put(".gitignore", "__pycache__/\n")
put("README.md", "# billing-service\n\nPlans and subscriptions for a small SaaS.\n\n    python3 -m billing show sub_1\n")
unittest(); commit("Plans and subscriptions")

// ---- feature 1: days left in a period
put("billing/proration.py", `"""Proration for plan changes in the middle of a billing period."""
from datetime import date


def period_days(start: date, end: date) -> int:
    """Days in the billing period, counting both ends."""
    return (end - start).days + 1


def days_left(start: date, end: date, on: date) -> int:
    """Days from \`on\` to the last day of the period, counting both."""
    if not start <= on <= end:
        raise ValueError(f"{on} is outside the billing period {start} to {end}")
    return (end - on).days + 1
`)
put("tests/test_proration.py", `import unittest
from datetime import date

from billing.proration import days_left, period_days

START, END = date(2026, 12, 1), date(2026, 12, 30)


class DaysLeftTest(unittest.TestCase):
    def test_the_whole_period_on_its_first_day(self):
        self.assertEqual(days_left(START, END, START), 30)

    def test_the_last_day_counts_as_one(self):
        self.assertEqual(days_left(START, END, END), 1)

    def test_mid_period(self):
        self.assertEqual(days_left(START, END, date(2026, 12, 14)), 17)
        self.assertEqual(period_days(START, END), 30)

    def test_a_date_outside_the_period_is_refused(self):
        for bad in (date(2026, 11, 30), date(2026, 12, 31)):
            with self.assertRaises(ValueError):
                days_left(START, END, bad)
`)
unittest("tests.test_proration.DaysLeftTest"); unittest(); commit("Count the days left in a billing period")

// ---- feature 2: the credit and the charge of an upgrade
let p = fs.readFileSync(path.join(dir, "billing/proration.py"), "utf8")
p = p.replace(`from datetime import date
`, `from dataclasses import dataclass
from datetime import date

from .plans import PLANS
from .subscription import Subscription
`) + `

@dataclass(frozen=True)
class Line:
    description: str
    cents: int


def prorate(price_cents: int, days: int, period: int) -> int:
    """price × days ÷ period in whole cents, half up. Integers only: no float rounding."""
    return (price_cents * days * 2 + period) // (period * 2)


def upgrade(sub: Subscription, new_plan: str, on: date) -> list[Line]:
    """Credit the unused days of the current plan and charge the rest of the period on the new one."""
    old, new = PLANS[sub.plan], PLANS[new_plan]
    if new.price_cents <= old.price_cents:
        raise ValueError("an upgrade must move to a more expensive plan")
    left = days_left(sub.period_start, sub.period_end, on)
    total = period_days(sub.period_start, sub.period_end)
    return [
        Line(f"Unused time on {old.name}", -prorate(old.price_cents, left, total)),
        Line(f"Remaining time on {new.name}", prorate(new.price_cents, left, total)),
    ]
`
put("billing/proration.py", p)
put("tests/test_upgrade.py", `import unittest
from datetime import date

from billing.proration import prorate, upgrade
from billing.subscription import Subscription

SUB = Subscription("sub_1", "basic", date(2026, 12, 1), date(2026, 12, 30))


class UpgradeTest(unittest.TestCase):
    def test_credit_and_charge_for_the_days_left(self):
        credit, charge = upgrade(SUB, "pro", date(2026, 12, 14))
        self.assertEqual(credit.cents, -1133)
        self.assertEqual(charge.cents, 2833)

    def test_rounds_half_up_never_down(self):
        self.assertEqual(prorate(1999, 17, 30), 1133)  # 1132.77
        self.assertEqual(prorate(100, 1, 8), 13)  # 12.5 rounds up

    def test_the_first_day_is_the_whole_period(self):
        credit, charge = upgrade(SUB, "pro", date(2026, 12, 1))
        self.assertEqual((credit.cents, charge.cents), (-1999, 5000))

    def test_a_downgrade_is_refused(self):
        pro = Subscription("sub_2", "pro", date(2026, 12, 1), date(2026, 12, 30))
        with self.assertRaises(ValueError):
            upgrade(pro, "basic", date(2026, 12, 14))

    def test_a_date_outside_the_period_is_refused(self):
        with self.assertRaises(ValueError):
            upgrade(SUB, "pro", date(2027, 1, 2))
`)
unittest("tests.test_upgrade.UpgradeTest"); unittest(); commit("Credit the unused days of the old plan and charge the rest on the new one")

// ---- feature 3: the command
let c = fs.readFileSync(path.join(dir, "billing/cli.py"), "utf8")
c = c.replace("from .plans import PLANS\n", "from .plans import PLANS\nfrom .proration import upgrade\n")
c = c.replace(`    print("usage: python3 -m billing show <subscription>", file=sys.stderr)
    return 2
`, `    if len(argv) == 5 and argv[0] == "upgrade" and argv[1] in SUBSCRIPTIONS and argv[3] == "--on":
        try:
            lines = upgrade(SUBSCRIPTIONS[argv[1]], argv[2], date.fromisoformat(argv[4]))
        except (KeyError, ValueError) as error:
            print(f"error: {error}", file=sys.stderr)
            return 1
        for line in lines:
            print(f"{line.description:<24}{money(line.cents):>9}")
        print(f"{'Net due today':<24}{money(sum(line.cents for line in lines)):>9}")
        return 0
    print("usage: python3 -m billing show <subscription>", file=sys.stderr)
    print("       python3 -m billing upgrade <subscription> <plan> --on YYYY-MM-DD", file=sys.stderr)
    return 2


def money(cents):
    sign = "-" if cents < 0 else "+"
    return f"{sign}\${abs(cents) // 100}.{abs(cents) % 100:02d}"
`)
put("billing/cli.py", c)
put("tests/test_cli_upgrade.py", `import io
import unittest
from contextlib import redirect_stderr, redirect_stdout

from billing.cli import main


def call(*argv):
    out, err = io.StringIO(), io.StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        code = main(list(argv))
    return code, out.getvalue(), err.getvalue()


class UpgradeCommandTest(unittest.TestCase):
    def test_prints_both_lines_and_the_net(self):
        code, out, _ = call("upgrade", "sub_1", "pro", "--on", "2026-12-14")
        self.assertEqual(code, 0)
        self.assertEqual(out.splitlines(), [
            "Unused time on Basic      -$11.33",
            "Remaining time on Pro     +$28.33",
            "Net due today             +$17.00",
        ])

    def test_a_downgrade_exits_with_an_error(self):
        code, out, err = call("upgrade", "sub_1", "basic", "--on", "2026-12-14")
        self.assertEqual((code, out), (1, ""))
        self.assertIn("more expensive", err)

    def test_a_bad_date_exits_with_an_error(self):
        code, _, err = call("upgrade", "sub_1", "pro", "--on", "2026-13-01")
        self.assertEqual(code, 1)
        self.assertIn("error:", err)
`)
unittest("tests.test_cli_upgrade.UpgradeCommandTest"); const full = unittest(); commit("Add the upgrade command")
console.log(full.trim().split("\n").slice(-3).join(" "))
console.log(run("python3", ["-m", "billing", "upgrade", "sub_1", "pro", "--on", "2026-12-14"]))

const diffs = {}
for (let i = 0; i < commits.length; i++) for (let j = i + 1; j < commits.length; j++) diffs[`${i}-${j}`] = git("diff", commits[i].sha, commits[j].sha)
const files = {}
for (const f of git("ls-files").trim().split("\n")) files[f] = fs.readFileSync(path.join(dir, f), "utf8")
fs.writeFileSync(new URL("./data.json", import.meta.url), JSON.stringify({ commits, diffs, files }, null, 1) + "\n")
console.log("commits", commits.map((c) => c.sha.slice(0, 7)).join(" "), "diffs", Object.keys(diffs).length)
fs.rmSync(dir, { recursive: true })
