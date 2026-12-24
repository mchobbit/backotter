"""What a PASS hides (script audit issue 31): a cell that failed and then passed at the same key is
named in every family's report with what it failed with, a FLAKY-FAIL row keeps its first attempt's
fails, and a failure that came back on a guest within 30 days is called recurring.  The newest
decisive row still decides the cell (test_plan.py, test_flaky_fail_and_known_flake).  No host."""

import argparse
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))   # (test_plan.py says why)
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, HERE)

from t2lib import gate, report, rows_stic, run   # noqa: E402
import test_gate as TG          # noqa: E402
import test_holt as TH          # noqa: E402
import test_img as TI           # noqa: E402
import test_stic as TS          # noqa: E402

NOW, BEFORE = "t2h-20261209T0427-7ba7", "t2h-20261207T1038-0001"
HOLES = "fsmeta: DIFF holes lost: 1: usr/lib/locale/locale-archive"


def setUpModule():
    TI.setUpModule()


def tearDownModule():
    TI.tearDownModule()


def row(day, run_, verdict, cell="holt:mx25", fails=(), key="k", n=1, **kw):
    r = {"id": f"h-{day}-{n}", "t": f"2026-{day}T0{n}:00:00Z", "run": run_, "cell": cell, "key": key, "kind": "run", "valid": True,
         "verdict": verdict, "class": "pass" if verdict == "PASS" else "fail", "needs": {}, "fails": list(fails),
         "inputs": {}, "host": "chopin", "extra": {}}
    r.update(kw)
    return r


class Flips(unittest.TestCase):
    def test_a_fail_before_the_pass(self):
        rows = [row("12-07", BEFORE, "FAIL", fails=[HOLES, "status after restore"]), row("12-09", NOW, "PASS")]
        got = report.flip_notes(rows, [NOW])
        self.assertEqual(got, ["new verdict at an unchanged key: holt:mx25 FAIL to PASS (h-12-07-1, h-12-09-1): soft and plumbing "
                               f"inputs are the same; it failed with: {HOLES} (and 1 more)"])
        self.assertEqual(report.flip_notes(rows[1:], [NOW]), [])                                        # nothing before it
        self.assertEqual(report.flip_notes([dict(rows[0], key="other"), rows[1]], [NOW]), [])           # another key

    def test_a_flaky_fail_without_its_fails_has_its_first_attempts(self):
        """The 54 FLAKY-FAIL rows of before 2026-12-23, and GuestTest2's."""
        rows = [row("12-07", BEFORE, "FAIL", fails=[HOLES]), row("12-07", BEFORE, "FLAKY-FAIL", n=2, extra={"rerun_of": "h-12-07-1"}),
                row("12-09", NOW, "PASS")]
        got = report.flip_notes(rows, [NOW])
        self.assertEqual(len(got), 1, got)
        self.assertIn("FLAKY-FAIL to PASS", got[0])
        self.assertTrue(got[0].endswith("it failed with: " + HOLES), got)

    def test_one_line_a_cell_its_last_attempts(self):
        rows = [row("12-07", BEFORE, "PASS"), row("12-09", NOW, "FAIL", fails=[HOLES]),
                row("12-09", NOW, "FLAKY-FAIL", fails=[HOLES], n=2)]
        got = report.flip_notes(rows, [NOW])
        self.assertEqual(len(got), 1, got)
        self.assertIn("PASS to FLAKY-FAIL (h-12-07-1, h-12-09-2)", got[0])
        self.assertTrue(got[0].endswith("it failed with: " + HOLES), got)

    def test_what_is_no_line_here(self):
        self.assertEqual(report.flip_notes([row("12-07", BEFORE, "PASS", needs={"a": "PASS"}), row("12-09", NOW, "PASS")], [NOW]), [])
        self.assertEqual(report.flip_notes([row("12-07", BEFORE, "PASS"), row("12-09", NOW, "HARNESS")], [NOW]), [])
        # an update's news at a guest's unchanged key: only a PASS after a FAIL is said
        up = [row("12-07", BEFORE, "PASS", "guest:arch"), row("12-08", NOW, "FAIL", "guest:arch", ["logs: 4 lines not yet accepted"])]
        self.assertEqual(report.flip_notes(up, [NOW]), [])
        self.assertEqual(len(report.flip_notes(up + [row("12-09", "t2v-later", "PASS", "guest:arch")], ["t2v-later"])), 1)


class Recurring(unittest.TestCase):
    def rec(self, *rows, run_=NOW):
        return report.recurring(rows, [run_])

    def test_the_same_text_with_a_pass_between(self):
        was = row("12-07", BEFORE, "FAIL", fails=["dump: /bin/sh: line 2: 1571: Killed"])
        ok = row("12-08", "t2h-x", "PASS", key="other")
        again = row("12-09", NOW, "FAIL", "holt:mx25+img", ["dump: /bin/sh: line 2: 20417: Killed"])
        self.assertEqual(self.rec(was, ok, again), [
            "recurring on mx25: dump: /bin/sh: line 2: 20417: Killed: holt:mx25+img (h-12-09-1), and before it holt:mx25 on "
            "2026-12-07 (h-12-07-1), with a PASS in between"])
        self.assertEqual(self.rec(was, again), [], "run after run over one bug")
        self.assertEqual(self.rec(was, dict(ok, cell="holt:mint22"), again), [], "another cell's PASS")
        self.assertEqual(self.rec(dict(was, cell="holt:mint22"), dict(ok, cell="holt:mint22"), again), [], "another guest")
        self.assertEqual(self.rec(dict(was, valid=False), ok, again), [])
        self.assertEqual(self.rec(was, ok, dict(again, fails=["dump: exit 3"])), [])

    def test_thirty_days(self):
        for day, n in (("11-09", 1), ("11-08", 0)):     # (30 days before 12-09, and 31)
            got = self.rec(row(day, BEFORE, "FAIL", fails=[HOLES]), row("12-08", "t2h-x", "PASS"), row("12-09", NOW, "FAIL", fails=[HOLES]))
            self.assertEqual(len(got), n, day)

    def test_a_flake_had_passed_on_its_rerun(self):
        """debian13-zfs, 'mount the restored disk': 2026-12-07 and 12-09, each a FAIL and a FLAKY-FAIL."""
        m = "mount the restored disk"
        old = [row("12-07", BEFORE, "FAIL", fails=[m]), row("12-07", BEFORE, "FLAKY-FAIL", n=2, extra={"rerun_of": "h-12-07-1"})]
        new = [row("12-09", NOW, "FAIL", fails=[m]), row("12-09", NOW, "FLAKY-FAIL", fails=[m], n=2)]
        got = self.rec(*old, *new)
        self.assertEqual(len(got), 1, got)
        self.assertIn("(h-12-09-1), and before it holt:mx25 on 2026-12-07 (h-12-07-2)", got[0])
        older = [row("11-20", "t2h-w", "FLAKY-FAIL", fails=[m])]
        self.assertIn(", 2 runs since 2026-11-20, with", self.rec(*older, *old, *new)[0])

    def test_a_count_names_no_cause(self):
        for f in ("logs: 4 lines not yet accepted", "the dumps differ: 1 fields (logs/judge.txt)"):
            self.assertEqual(self.rec(row("12-07", BEFORE, "FAIL", fails=[f]), row("12-08", "t2h-x", "PASS"),
                                      row("12-09", NOW, "FAIL", fails=[f])), [], f)


class Report(unittest.TestCase):
    ROWS = [row("12-07", BEFORE, "FAIL", fails=[HOLES]), row("12-07", BEFORE, "FLAKY-FAIL", fails=[HOLES], n=2),
            row("12-07", BEFORE, "FAIL", "holt:zorin18", ["load boot: exit 1, want 0"]), row("12-08", "t2h-x", "PASS", "holt:zorin18"),
            row("12-09", NOW, "PASS"), row("12-09", NOW, "FAIL", "holt:zorin18", ["load boot: exit 1, want 0"], n=2)]

    def test_every_familys_report(self):
        rr = {"run": NOW, "family": "holt", "cells": [{"cell": r["cell"], "rows": [r["id"]]} for r in self.ROWS[-2:]]}
        text = report.render_report(rr, None, self.ROWS, {}, 1.8e9)
        self.assertIn("note: new verdict at an unchanged key: holt:mx25 FLAKY-FAIL to PASS (h-12-07-2, h-12-09-1)", text)
        self.assertIn("note: new verdict at an unchanged key: holt:zorin18 PASS to FAIL (h-12-08-1, h-12-09-2)", text)
        self.assertIn("note: recurring on zorin18: load boot: exit 1, want 0: ", text)

    def test_a_sweep_says_each_once(self):
        flips = report.verdict_flips(self.ROWS, [NOW])
        kid = {"word": "HoltTest2", "run": NOW, "exit": 1, "text": "note: " + "\nnote: ".join(report.flip_notes(self.ROWS, [NOW]))}
        text = report.render_composite([kid], flips, {"word": "SweepTest2", "now": 1.8e9}, [], {})
        self.assertEqual(text.count("holt:mx25 FLAKY-FAIL to PASS"), 1)
        # but one with its packages' differences stands where they are listed; and one no child said
        text = report.render_composite([kid], [dict(flips[0], pkgdiff="package p 1 -> 2")], {"now": 1.8e9}, [], {})
        self.assertIn(flips[0]["text"] + "\n  package p 1 -> 2\n", text.partition("== the whole run")[2])
        text = report.render_composite([dict(kid, text="")], flips, {"now": 1.8e9}, [], {})
        self.assertIn(flips[0]["text"], text)


class FirstFails(unittest.TestCase):
    """A FLAKY-FAIL row's fails are its first attempt's, in each family that writes one."""

    def test_stic(self):
        lines = [("PASS", "x", "ok")]
        self.assertEqual(rows_stic.judge(lines, 0, attempt=2, first_fails=["FAIL x: no"])[4], ["FAIL x: no"])
        flake = rows_stic.judge(lines, 0, attempt=2, flake={"why": "w"}, first_fails=["FAIL x: no"])
        self.assertEqual((flake[0], flake[4]), ("PASS", []))
        self.assertEqual(rows_stic.judge([("FAIL", "y", "new")], 1, attempt=2, first_fails=["FAIL x: no"])[4], ["FAIL y: new"])

    def test_stic_run_hands_them_on(self):
        t = TS.TestSticRun("test_representative_fail_reruns_and_fans_out")
        t.setUp()
        self.addCleanup(t.doCleanups)
        rep = TS.row("freebsd15", "FAIL", needs={"x": "FAIL"}, n=1)
        rep["fails"] = ["FAIL x: no"]
        env = TS.FakeEnv({TS.MARK: [(1, rep)], TS.MARK + "-r2": []})
        TS.stic.SticRun(t.ctx, t.b2_plan(), env).go()
        cells = next(doc for (_, p), doc in env.files.items() if p.endswith("/cells-r2.json"))["cells"]
        self.assertEqual(cells["freebsd15"]["first_fails"], ["FAIL x: no"])
        self.assertFalse(cells["freebsd15-geli"].get("first_fails"))

    def test_cells_json(self):
        pc = argparse.Namespace(cell="holt:a", family="holt", status="due", rule="r", reasons=[], keys={"chopin": "k"}, res={})
        ctx = argparse.Namespace(checkout="/nonexistent", classes={}, hosts=["chopin"], facts={}, ledger=[])
        rs = object.__new__(run.RunState)
        rs.__dict__.update(run=NOW, word=argparse.Namespace(family="holt", text="HoltTest2", update=False), family="holt", ctx=ctx,
                           copy={}, limits={}, needs_gone={}, flakes=[])
        plan = argparse.Namespace(cells=[pc])
        got = rs.cells_doc(plan, "chopin", 2, {"holt:a": {"attempt": 2, "rerun_of": "i", "flake": None, "first_fails": ["f"]}})
        self.assertEqual(got["cells"]["a"]["first_fails"], ["f"])
        self.assertNotIn("first_fails", rs.cells_doc(plan, "chopin")["cells"]["a"])

    def test_holt(self):
        t = TH.U51RowsHolt("test_attempt_two")
        t.setUp()
        self.addCleanup(t.doCleanups)
        p = t.cells("debian13", attempt=2) or os.environ["T2_CELLS"]
        doc = TH.jload(p)
        doc["cells"]["debian13"]["first_fails"] = [HOLES]
        TH.jdump(doc, p)
        r = t.build(t.k("linux-pass"), "debian13", run="t2h-20261108T0300-abcd-r2")
        t.complete_ok(r)
        self.assertEqual((r["verdict"], r["fails"]), ("FLAKY-FAIL", [HOLES]))

    def test_holt_run_hands_them_on(self):
        t = TH.U53HoltRun("test_flow")
        t.setUp()
        self.addCleanup(t.doCleanups)

        class Remote(TH.FakeRemote):        # (its rows have no fails)
            def ledger_rows(self, host, ledger_, needle):
                rows = super().ledger_rows(host, ledger_, needle)
                return rows and [dict(r, fails=[HOLES]) if r.get("verdict") == "FAIL" else r for r in rows]

        t.go({}, Remote({"mint22": (1, "FAIL"), "mint22@r2": (0, "FLAKY-FAIL")}))
        self.assertEqual(t.rs.cells_written[1][1]["holt:mint22"]["first_fails"], [HOLES])

    def test_img(self):
        t = TI.Flow("test_a_fail_reruns_once_as_flaky")
        t.setUp()
        self.addCleanup(t.doCleanups)
        io = TI.IO({1: TI.failing(), 2: TI.passing()}, TI.manifest())
        t.go([TI.PC("img:netbsd")], io, rows=[TI.passrow(TI.manifest(), cell="img:netbsd")])
        self.assertEqual([r["verdict"] for r in io.rows], ["FAIL", "FLAKY-FAIL"])
        self.assertTrue(io.rows[0]["fails"])
        self.assertEqual(io.rows[1]["fails"], io.rows[0]["fails"])

    def test_gate(self):
        io = TG.FakeIO()
        env, _ = TG.env_with(io, ["gate:bin:abi"])
        r = gate.run_one(env, "gate:bin:abi", TG.Runner("outcomes").outcomes("FAIL", "PASS"))
        self.assertEqual((r["verdict"], r["fails"], [x["fails"] for x in io.rows]), ("FLAKY-FAIL", ["x: FAIL"], [["x: FAIL"]] * 2))


if __name__ == "__main__":
    unittest.main()
