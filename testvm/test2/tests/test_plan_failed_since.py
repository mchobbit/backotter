"""plan.py's failed_since (script audit issue 7): a SticTest2 or HoltTest2 guest's own FAIL at a key
that is neither today's nor its last PASS's still makes the cell itself run, so that no class PASS,
carry or soft-stale answers it; over the synthetic world of tests/fixtures/p2/world.py.  No host."""

import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
# (the farm these tests model, not the live table: test_plan.py says why)
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

from t2lib import ledger, plan, run   # noqa: E402
import world                          # noqa: E402

STIC, HOLT = "SticTest2 rel4 plan", "HoltTest2 plan"
SHARED = "testvm/stictest1/freebsd15/extra.sh"      # an input of all of class B2
HARNESS = "testvm/holttest1d/ht1.sh"                # an input of every Linux HoltTest2 cell
GELI = "stic:freebsd15-geli"


def st(p, cell):
    return p.cell(cell).status, p.cell(cell).rule


def with_fails(row, *fails):
    row = dict(row, fails=list(fails))
    row.pop("c")
    return ledger.complete(row)


class FailedSince(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-failed-since-")
        cls.w = world.World(cls.tmp)
        cls.base = cls.w.head()
        cls.r_stic = cls.w.seed(cls.w.plan(STIC), age={"stic:freebsd15": 48})
        cls.r_holt = cls.w.seed(cls.w.plan(HOLT))

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def tearDown(self):
        self.w.reset(self.base)

    def shared(self, n):
        """B2's plan after the N-th change of a file its four guests share."""
        self.w.edit(SHARED, f"# shared, change {n}\n", commit=True)
        return self.w.plan(STIC, self.r_stic)

    def test_a_member_that_failed_is_never_class_pending(self):
        p1 = self.shared(1)
        self.assertEqual(st(p1, GELI), ("class-pending", "class:B2"))
        bad = self.w.row(p1.cell(GELI), "chopin", verdict="FAIL", rule="fresh:names", plan_=p1)
        self.shared(2)
        p2 = self.w.plan(STIC, self.r_stic + [bad])
        self.assertEqual(st(p2, GELI), ("due", "failed"))
        self.assertEqual(p2.cell(GELI).reasons,
                         [f"FAIL after its last PASS, at another key: {bad['id']}; inputs changed since"])
        # the others still have their one representative, and its PASS covers them alone
        self.assertEqual(st(p2, "stic:freebsd15"), ("due", "class:B2"))
        self.assertEqual(st(p2, "stic:ghostbsd26-zfs"), ("class-pending", "class:B2"))
        ctx = self.w.ctx(self.r_stic + [bad])
        wd = self.w.word("SticTest2 rel4", ctx)
        good = self.w.row(p2.cell("stic:freebsd15"), "chopin", plan_=p2)
        res = {"cells": [{"cell": "stic:freebsd15", "verdict": "PASS", "rows": [good["id"]], "attempt": 1}]}
        out = run.derived_rows(p2, "t2s-20261109T0001-abcd", wd, ctx, res, self.r_stic + [bad, good])
        self.assertEqual({r["cell"] for r in out if r["kind"] == "class"}, {"stic:ghostbsd26-zfs", "stic:hardenedbsd15-zfs"})
        # and a FLAKY-FAIL stands as a FAIL does
        flaky = self.w.row(p1.cell(GELI), "chopin", verdict="FLAKY-FAIL", attempt=2, plan_=p1)
        self.assertEqual(st(self.w.plan(STIC, self.r_stic + [flaky]), GELI), ("due", "failed"))

    def test_no_carry_covers_it(self):
        self.w.edit(HARNESS, "# broken for a day\n", commit=True)
        p1 = self.w.plan(HOLT, self.r_holt)
        self.assertEqual(st(p1, "holt:debian12"), ("due", "holt:harness"))
        bad = self.w.row(p1.cell("holt:debian12"), "cinqcent", verdict="FAIL", plan_=p1)
        self.w.reset(self.base)
        fa = self.w.facts(rustic_tag="bko2")
        self.assertEqual(st(self.w.plan(HOLT, self.r_holt, facts=fa), "holt:debian12"), ("carried", "carry:rustic-panel"))
        self.assertEqual(st(self.w.plan(HOLT, self.r_holt + [bad], facts=fa), "holt:debian12"), ("due", "failed"))

    def test_a_pass_of_its_own_answers_it(self):
        p1 = self.shared(1)
        bad = self.w.row(p1.cell(GELI), "chopin", verdict="FAIL", plan_=p1)
        p2 = self.shared(2)
        good = self.w.row(p2.cell(GELI), "cinqcent", plan_=p2)
        self.assertEqual(st(self.w.plan(STIC, self.r_stic + [bad, good]), GELI), ("current", None))
        self.shared(3)
        self.assertEqual(st(self.w.plan(STIC, self.r_stic + [bad, good]), GELI), ("class-pending", "class:B2"))
        # a class mate's PASS answers nothing, at today's key either
        derived = self.w.row(p2.cell(GELI), "chopin", kind="class", rule="class:B2", via="x", plan_=p2)
        self.assertEqual(st(self.w.plan(STIC, self.r_stic + [bad, derived]), GELI), ("due", "failed"))
        self.w.edit(SHARED, "# shared, change 2\n", commit=True)
        self.assertEqual(st(self.w.plan(STIC, self.r_stic + [bad, derived]), GELI), ("due", "failed"))

    def test_its_own_pass_at_todays_key_stands(self):
        """README's rule 2: what failed was the change, and that is gone again."""
        p1 = self.shared(1)
        bad = self.w.row(p1.cell(GELI), "chopin", verdict="FAIL", plan_=p1)
        self.w.reset(self.base)
        self.assertEqual(st(self.w.plan(STIC, self.r_stic + [bad]), GELI), ("current", None))

    def test_the_failures_that_count_at_their_own_key_alone(self):
        zfs = "stic:ghostbsd26-zfs"
        p1 = self.shared(1)
        self.shared(2)
        row = lambda cell=GELI, verdict="FAIL", **kw: self.w.row(p1.cell(cell), "chopin", verdict=verdict, plan_=p1, **kw)  # noqa: E731
        for what, bad, cell in (
                ("waits to be classed", row(extra={"to_class_only": True}), GELI),
                ("marked a known flake", row(extra={"flake": {"pattern": "x"}}), GELI),
                ("in flakes.json", with_fails(row(zfs), "FAIL acl: ssh exit 255"), zfs),
                ("by hand", row(rule="test1"), GELI),
                ("of no plan", row(rule="unplanned"), GELI),
                ("invalid", row(valid=False), GELI),
                ("uncommitted", row(committed=False, dirty={SHARED: "0" * 64}), GELI),
                ("the harness's", row(verdict="HARNESS"), GELI)):
            with self.subTest(what):
                self.assertEqual(st(self.w.plan(STIC, self.r_stic + [bad]), cell), ("class-pending", "class:B2"))
        # another text of the flaky guest is no known flake
        other = with_fails(row(zfs), "FAIL acl: 3 files differ")
        self.assertEqual(st(self.w.plan(STIC, self.r_stic + [other]), zfs), ("due", "failed"))

    def test_the_other_families_keep_their_rule(self):
        rows = self.w.seed(self.w.plan("GateTest2 plan"))
        self.w.edit("holt/src/load/commands.rs", "// broken for a day\n", commit=True)
        p1 = self.w.plan("GateTest2 plan", rows)
        bad = self.w.row(p1.cell("gate:holt"), "chopin", verdict="FAIL", plan_=p1)
        self.w.edit("holt/src/load/commands.rs", "// changed again\n", commit=True)
        self.assertEqual(st(self.w.plan("GateTest2 plan", rows + [bad]), "gate:holt"), ("due", "changed:harness"))


if __name__ == "__main__":
    unittest.main()
