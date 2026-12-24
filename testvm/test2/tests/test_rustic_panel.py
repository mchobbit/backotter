"""HoltTest2's carried cells beside a new rustic-bko (script audit issue 36): whatever carries bko-holt's own
change, the plan says that rustic-bko changed too, and run.derived_rows writes none of a platform's rows
until its rustic panel has passed; over the synthetic world of tests/fixtures/p2/world.py.  No host."""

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

from t2lib import run   # noqa: E402
import world            # noqa: E402

HOLT, RUN, CELL = "HoltTest2 plan", "t2h-20261109T0001-abcd", "holt:debian12"
EXEC, VERSIONS = "holt/src/load/exec.rs", ("holt/Cargo.toml", "holt/Cargo.lock")
WHY = "rustic-bko changed (linux/rustic-bko); the linux rustic panel covers it"


class Carried(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-rustic-panel-")
        cls.w = world.World(cls.tmp)
        for p, t in {"holt/src/main.rs": "mod load;\nfn main() {}\n", "holt/src/load.rs": "mod exec;\n",
                     EXEC: "fn exec() { a() }\n"}.items():
            cls.w.edit(p, t)
        cls.w.edit("holt/README.md", "holt\n", commit=True)
        cls.base = cls.w.head()
        cls.rows = cls.w.seed(cls.w.plan(HOLT))
        cls.new = cls.w.facts(rustic_tag="bko2")    # (every platform has a new rustic-bko)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def tearDown(self):
        self.w.reset(self.base)

    def comment(self):
        self.w.edit(EXEC, "// what it does\nfn exec() { a() }\n", commit=True)

    def bump(self):
        for f in VERSIONS:
            self.w.edit(f, self.w.read(f).replace("0.2.4", "0.2.5"), commit=True)

    def plan(self, more=(), **options):
        return self.w.plan(HOLT, self.rows + list(more), facts=self.new, **options)

    def end(self, p, more=(), fails=()):
        """(the carried cells that got a row, the notes on the panel, the due cells' own rows) of a run of P whose
        cells pass, but FAILS."""
        ctx = self.w.ctx(self.rows + list(more), facts=self.new)
        done = [self.w.row(c, min(c.keys), verdict="FAIL" if c.cell in fails else "PASS", plan_=p) for c in p.due()]
        res = {"cells": [{"cell": r["cell"], "verdict": r["verdict"], "rows": [r["id"]], "attempt": 1} for r in done]}
        notes = []
        out = run.derived_rows(p, RUN, self.w.word("HoltTest2", ctx), ctx, res, self.rows + list(more) + done, notes=notes)
        self.assertEqual({r["kind"] for r in out} - {"carried"}, set())
        return {r["cell"] for r in out}, [n for n in notes if "panel" in n], done

    def linux(self, p):
        return {c.cell for c in p.by_status("carried") if "holt:omarchy" in world.panel_of(c)}

    def test_the_panel_covers_what_any_rule_carries(self):
        """The row's name is its weakest evidence's, and extra.evidence says what stood for each binary."""
        for change, rule, says in ((None, None, []),
                                   (self.comment, "carry:same-code", [f"holt: comments and test code only ({EXEC})"]),
                                   (self.bump, "carry:version-only", [f"holt version lines only ({', '.join(sorted(VERSIONS))})"])):
            with self.subTest(rule):
                if change:
                    change()
                p = self.plan()
                pc = p.cell(CELL)
                self.assertEqual((pc.status, pc.rule, pc.reasons), ("carried", "carry:rustic-panel", says + [WHY]))
                self.assertEqual([vo.rule for vo in pc.vouchers], [rule] * bool(rule) + ["carry:rustic-panel"])
                carried, linux = {c.cell for c in p.by_status("carried")}, self.linux(p)
                panel = {c.cell for c in p.due() if c.rule == "holt:rustic"}
                got, notes, done = self.end(p, fails=("holt:omarchy",))
                bad = next(r for r in done if r["cell"] == "holt:omarchy")
                self.assertEqual((got, notes), (carried - linux, [
                    f"no rows for {len(linux)} cells carried past a new rustic-bko: the panel didn't pass "
                    f"(holt:omarchy: FAIL {bad['id']})"]))
                got, notes, _ = self.end(p, fails=panel)
                self.assertEqual((got, len(notes)), (set(), 1))
                self.assertEqual(self.end(p)[:2], (carried, []))
                self.w.reset(self.base)

    def test_with_the_rustic_bko_of_the_last_pass_no_panel_is_asked(self):
        self.comment()
        p = self.w.plan(HOLT, self.rows)
        self.assertEqual((p.due(), world.panel_of(p.cell(CELL))), ([], []))
        ctx = self.w.ctx(self.rows)
        out = run.derived_rows(p, RUN, self.w.word("HoltTest2", ctx), ctx, rows=self.rows)
        self.assertIn(CELL, {r["cell"] for r in out})

    def test_a_panel_cell_that_failed_and_fails_again(self):
        """The next run has it due by `failed`, not by the panel's rule, and it alone."""
        self.comment()
        _, _, done = self.end(self.plan(), fails=("holt:omarchy",))
        p = self.plan(done)
        self.assertEqual([(c.cell, c.rule) for c in p.due()], [("holt:omarchy", "failed")])
        self.assertEqual(self.end(p, done, fails=("holt:omarchy",))[0] & self.linux(p), set())
        self.assertIn(CELL, self.end(p, done)[0])

    def test_a_panel_cell_that_another_run_has(self):
        _, _, done = self.end(self.plan())
        done = [r for r in done if r["cell"] != "holt:omarchy"]
        p = self.plan(done, running={"holt:omarchy": "t2h-x"}, running_skip=True)
        self.assertEqual((p.due(), p.cell("holt:omarchy").status), ([], "not-runnable"))
        self.assertEqual(self.end(p, done)[0] & self.linux(p), set())

    def test_a_resumed_run_waits_too(self):
        self.comment()
        p = self.plan()
        saved = run.plan_from_json(json.loads(json.dumps(p.to_json())), p.word)
        self.assertEqual(saved.cell(CELL).vouchers, [])
        saved = run.adopt_inputs(saved, self.plan())
        self.assertEqual(world.panel_of(saved.cell(CELL)), world.panel_of(p.cell(CELL)))
        self.assertEqual(self.end(p, fails=("holt:omarchy",))[0] & self.linux(p), set())
        ctx = self.w.ctx(self.rows, facts=self.new)
        self.assertEqual(run.derived_rows(saved, RUN, self.w.word("HoltTest2", ctx), ctx, {"cells": []}, self.rows), [])


if __name__ == "__main__":
    unittest.main()
