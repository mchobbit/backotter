"""evidence.py's open FAILs (script audit issue 7): a SticTest2 or HoltTest2 guest's own FAIL at a key
that is neither today's nor its last PASS's still makes the cell itself run, so that no class PASS,
carry or soft-stale answers it; over the synthetic world of tests/fixtures/p2/world.py.  No host."""

import json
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

    def test_another_hosts_older_pass_doesnt_answer_it(self):
        def facts(n):       # cinqcent alone has the guest's N-th generation
            fa = self.w.facts()
            g = fa["cinqcent"]["guests"]
            g["debian12"] = dict(g["debian12"], generation=world.H(f"debian12, generation {n}"))
            return fa
        for text, rows, cell in ((STIC, self.r_stic, "stic:debian12"), (HOLT, self.r_holt, "holt:debian12")):
            with self.subTest(cell):
                p2 = self.w.plan(text, rows, facts=facts(2))
                self.assertEqual((st(p2, cell), len(set(p2.cell(cell).keys.values()))), (("current", None), 2))
                bad = self.w.row(p2.cell(cell), "cinqcent", verdict="FAIL", rule="fresh:names", plan_=p2)
                self.assertEqual(st(self.w.plan(text, rows + [bad], facts=facts(2)), cell), ("due", "failed"))
                p3 = self.w.plan(text, rows + [bad], facts=facts(3))
                self.assertEqual(st(p3, cell), ("due", "failed"))
                self.assertEqual(p3.cell(cell).reasons,
                                 [f"FAIL after its last PASS, at another key: {bad['id']}; inputs changed since"])
                # the host that failed isn't asked: nothing says that its change is gone
                self.assertEqual(st(self.w.plan(text, rows + [bad], facts=facts(3), hosts=("chopin",)), cell), ("due", "failed"))
                # its guest is the one that passed again; a run of its own since; a FAIL at chopin's key
                self.assertEqual(st(self.w.plan(text, rows + [bad]), cell), ("current", None))
                for host, verdict, want in (("chopin", "PASS", ("current", None)), ("chopin", "FAIL", ("due", "failed"))):
                    now = self.w.row(p3.cell(cell), host, verdict=verdict, plan_=p3)
                    self.assertEqual(st(self.w.plan(text, rows + [bad, now], facts=facts(3)), cell), want)

    def test_each_host_that_failed_is_asked(self):
        """FAILs on two hosts since the last PASS: that the last one's change is gone doesn't answer the first."""
        def facts(chopin, cinqcent):    # the guest's generation on each
            fa = self.w.facts()
            for h, n in (("chopin", chopin), ("cinqcent", cinqcent)):
                if n:
                    g = fa[h]["guests"]
                    g["debian12"] = dict(g["debian12"], generation=world.H(f"debian12, generation {n}"))
            return fa
        for text, rows, cell in ((STIC, self.r_stic, "stic:debian12"), (HOLT, self.r_holt, "holt:debian12")):
            with self.subTest(cell):
                bad = []
                for host, fa in (("cinqcent", facts(0, 2)), ("chopin", facts(2, 3))):
                    p = self.w.plan(text, rows + bad, facts=fa)
                    bad.append(self.w.row(p.cell(cell), host, verdict="FAIL", rule="fresh:names", plan_=p))
                p = self.w.plan(text, rows + bad, facts=facts(0, 3))    # chopin's is the one that passed again
                self.assertEqual(st(p, cell), ("due", "failed"))
                self.assertIn(bad[0]["id"], p.cell(cell).reasons[0])
                p = self.w.plan(text, rows + bad, facts=facts(3, 0))    # and only cinqcent's
                self.assertEqual(st(p, cell), ("due", "failed"))
                self.assertIn(bad[1]["id"], p.cell(cell).reasons[0])
                # both are; a run of its own on either host since
                self.assertEqual(st(self.w.plan(text, rows + bad), cell), ("current", None))
                now = self.w.row(p.cell(cell), "cinqcent", plan_=p)
                self.assertEqual(st(self.w.plan(text, rows + bad + [now], facts=facts(3, 0)), cell), ("current", None))

    def beside(self, text, rows, p, cell, done, **kw):
        """The kinds of the rows that a run of plan P writes for CELL, when the rows of DONE passed, and its notes."""
        ctx = self.w.ctx(rows, **kw)
        res = {"cells": [{"cell": r["cell"], "verdict": "PASS", "rows": [r["id"]], "attempt": 1} for r in done]}
        notes = []
        out = run.derived_rows(p, "t2x-20261109T0001-abcd", self.w.word(text[:-5], ctx), ctx, res, rows + done, notes=notes)
        return [r["kind"] for r in out if r["cell"] == cell], [n for n in notes if cell in n]

    def test_no_pass_written_later_at_its_key_hides_it(self):
        """A class-pending or carried cell of one run that another run, beside it, ran and failed."""
        fa = self.w.facts(rustic_tag="bko2")
        ph = self.w.plan(HOLT, self.r_holt, facts=fa)
        panel = [self.w.row(c, min(c.res), plan_=ph) for c in ph.due()]
        ps = self.shared(1)
        rep = self.w.row(ps.cell("stic:freebsd15"), "chopin", plan_=ps)
        for text, rows, p, cell, done, kind, rule, kw in (
                (STIC, self.r_stic, ps, GELI, [rep], "class", "class:B2", {}),
                (HOLT, self.r_holt, ph, "holt:debian12", panel, "carried", "carry:rustic-panel", {"facts": fa})):
            with self.subTest(cell):
                pc = p.cell(cell)
                self.assertEqual(pc.rule, rule)
                self.assertEqual(self.beside(text, rows, p, cell, done, **kw)[0], [kind])
                bad = self.w.row(pc, "chopin", verdict="FAIL", rule="fresh:names", plan_=p)
                kinds, notes = self.beside(text, rows + [bad], p, cell, done, **kw)
                self.assertEqual((kinds, notes[0]), ([], f"no {kind} row for {cell}: a run of its own failed since: {bad['id']}"))
                # (a class's others get none either: it failed with their change)
                self.assertEqual(notes[1:], [f"no class:B2 rows for 2 cells: {cell}: FAIL {bad['id']}"] if kind == "class" else [])
                # one written all the same (by t2 before this rule, or another controller) answers nothing
                late = self.w.row(pc, "chopin", kind=kind, rule=rule, via=done[0]["id"], plan_=p)
                self.assertEqual((bad["key"], bad["t"] < late["t"]), (late["key"], True))
                self.assertEqual(st(self.w.plan(text, rows + done + [bad, late], **kw), cell), ("due", "failed"))
                # its own rerun does
                good = self.w.row(pc, "chopin", plan_=p)
                self.assertEqual(self.beside(text, rows + [bad, good], p, cell, done, **kw)[0], [kind])
                self.assertEqual(st(self.w.plan(text, rows + done + [bad, late, good], **kw), cell), ("current", None))
                # a run by hand's FAIL counts at its own key alone, today's or the last PASS's
                hand = self.w.row(pc, "chopin", verdict="FAIL", rule="test1", plan_=p)
                self.assertEqual(self.beside(text, rows + [hand], p, cell, done, **kw)[0], [])
                old = min((r for r in rows if r["cell"] == cell), key=lambda r: r["t"])
                other = self.w.row(pc, "chopin", verdict="FAIL", rule="test1", inputs=old["inputs"], plan_=p)
                self.assertEqual(self.beside(text, rows + [other], p, cell, done, **kw)[0], [])
                self.assertEqual(st(self.w.plan(text, rows + [other], **kw), cell), ("due", "failed"))
                inputs = dict(old["inputs"], host={"x": "another key"})
                other = self.w.row(pc, "chopin", verdict="FAIL", rule="test1", inputs=inputs, plan_=p)
                self.assertEqual(self.beside(text, rows + [other], p, cell, done, **kw)[0], [kind])
                other = self.w.row(pc, "chopin", verdict="FAIL", inputs=old["inputs"], plan_=p)
                self.assertEqual(self.beside(text, rows + [other], p, cell, done, **kw)[0], [])

    def test_a_known_flake_beside_a_real_fault(self):
        """SticTest2's own rule (rows_stic.known_flake): an entry's `fails` says which lines are the flake's."""
        zfs = "stic:ghostbsd26-zfs"
        self.w.edit(plan.FLAKES, json.dumps([{"guest": "ghostbsd26-zfs", "pattern": "no-verdict$", "fails": ": no-verdict$",
                                              "why": "x", "ref": "x"}]), commit=True)
        p1 = self.shared(1)
        self.shared(2)
        for fails, want in ((["FAIL a: no-verdict"], ("class-pending", "class:B2")),
                            (["FAIL a: no-verdict", "FAIL acl: 3 files differ"], ("due", "failed"))):
            bad = with_fails(self.w.row(p1.cell(zfs), "chopin", verdict="FAIL", plan_=p1), *fails)
            self.assertEqual(st(self.w.plan(STIC, self.r_stic + [bad]), zfs), want, fails)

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
