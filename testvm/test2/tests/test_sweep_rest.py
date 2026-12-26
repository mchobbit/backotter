"""A sweep that didn't finish (script audit issue 19): every plan and report says how many of the
family's cells haven't passed by a run of their own in 14 days and what the last sweep lacks, and
`SweepTest2 rest` runs what it lacks.  The conductor's fakes are test_bko's: no host, no ssh."""

import os
import re
import shutil
import sys
import tempfile
import time
import unittest
from unittest import mock

TESTS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TESTS)
sys.path.insert(0, os.path.join(TESTS, "fixtures", "p2"))

import test_bko as B                          # noqa: E402  (its farm, World, FakeEnv and Base)
import world                                  # noqa: E402
from t2lib import batchfile, bko, plan, report, words   # noqa: E402
from t2lib import run as runmod               # noqa: E402

DAY = 86400
NOW = 1794182400        # 2026-11-09T00:00:00Z
POL = {"sweep": {"days": 7, "then_days": 14, "shadow_days": 14}}


def utc(t):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(t))


def row(cell, days, **kw):
    return dict({"cell": cell, "t": utc(NOW - days * DAY), "kind": "run", "verdict": "PASS", "valid": True,
                 "committed": True}, **kw)


class Lines(unittest.TestCase):
    def test_fresh_line(self):
        rows = [row("stic:a", 30), row("stic:a", 3),        # the newest counts
                row("stic:b", 20), row("stic:c", 14),
                row("stic:d", 40), row("stic:d", 1, kind="class"), row("stic:d", 1, kind="carried"),
                row("stic:d", 1, verdict="FAIL"), row("stic:d", 1, valid=False), row("stic:d", 1, committed=False),
                row("holt:a", 99)]
        self.assertEqual(report.fresh_line("stic", ["stic:a", "stic:b", "stic:c", "stic:d", "stic:e"], rows, POL, NOW),
                         "fresh: 4 of 5 checks have no PASS by a run of their own in 14 days (1 never had one); "
                         "the oldest is stic:d's, 40 days ago")
        self.assertEqual(report.fresh_line("img", ["img:linux"], [], POL, NOW),
                         "fresh: 1 of 1 images have no PASS by a run of their own in 14 days (1 never had one)")
        self.assertIn("holt:x's, 0 days ago", report.fresh_line("holt", ["holt:x"], [row("holt:x", -0.1)], POL, NOW))
        self.assertEqual(report.fresh_line("holt", ["holt:x"], [row("holt:x", 2)], POL, NOW),
                         "fresh: 0 of 1 cells have no PASS by a run of their own in 14 days; the oldest is holt:x's, 2 days ago")

    def test_the_committed_rule(self):
        """A PASS from an uncommitted copy counts once HEAD has the same files (copies.committed_ok)."""
        def line(head, **kw):
            return report.fresh_line("holt", ["holt:x"], [row("holt:x", 2, committed=False, **kw)], POL, NOW, head)
        ok = "fresh: 0 of 1 cells have no PASS by a run of their own in 14 days; the oldest is holt:x's, 2 days ago"
        never = "fresh: 1 of 1 cells have no PASS by a run of their own in 14 days (1 never had one)"
        head = {"testvm/a": "1", "testvm/b": "2"}.get
        self.assertEqual([line(head, dirty=d) for d in ({"testvm/a": "1"}, {"testvm/a": "1", "testvm/gone": None},
                                                        {"testvm/a": "1", "testvm/b": "3"}, None)], [ok, ok, never, never])
        self.assertEqual(line(None, dirty={"testvm/a": "1"}), never)    # (HEAD not given)

    def test_sweep_line_names_a_later_try(self):
        tried = {"run": "t2w-20261106T0000-aaaa", "t": utc(NOW - 3 * DAY),
                 "missing": ["SticTest2All: stopped: stop-os linux", "2 due cell(s) with no decisive row: stic:a, stic:b"]}
        self.assertEqual(report.sweep_line(POL, {"tried": tried}, NOW),
                         "sweep: SweepTest2 never finished, due now; last tried 2026-11-06, incomplete: 2 due cell(s) with "
                         "no decisive row: stic:a, stic:b; SticTest2All: stopped: stop-os linux (`t2 SweepTest2 rest` "
                         "runs what it lacks, until 2026-11-13)")
        last = {"t": utc(NOW - 9 * DAY), "tried": dict(tried, t=utc(NOW - 8 * DAY), ended=utc(NOW - 7 * DAY))}
        self.assertEqual(report.sweep_line(POL, last, NOW),     # (too old to finish: no word for it)
                         "sweep: SweepTest2 last ran 2026-10-31 (9 days ago), due in 0 days; last tried 2026-11-02, incomplete: "
                         "2 due cell(s) with no decisive row: stic:a, stic:b; SticTest2All: stopped: stop-os linux")

    def test_words(self):
        w = words.parse(["SweepTest2", "rest", "plan"], B.known())
        self.assertTrue(w.rest and w.plan and w.to_json()["rest"])
        self.assertIsNone(w.round)
        self.assertFalse(words.parse(["SweepTest2", "rel4"], B.known()).rest)
        with self.assertRaisesRegex(words.Refused, "at that sweep's round"):
            words.parse(["SweepTest2", "rest", "rel4"], B.known())

    def test_a_batchs_round_isnt_added(self):
        def args(*a):
            e = mock.Mock(kind="t2", family="sweep", args=list(a))
            return batchfile.effective_args(e, {"round": "rel4"}, B.known())
        self.assertEqual(args("SweepTest2"), ["SweepTest2", "rel4"])
        self.assertEqual(args("SweepTest2", "rest"), ["SweepTest2", "rest"])


class Plans(unittest.TestCase):
    """The two lines in the planner's own plans and the runner's own reports."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-sweep-rest-")
        cls.w = world.World(cls.tmp)
        cls.p = cls.w.plan("SticTest2 rel4 plan")
        cls.rows = cls.w.seed(cls.p)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def test_a_plan(self):
        n = len(self.p.cells)
        none = f"fresh: {n} of {n} checks have no PASS by a run of their own in 14 days ({n} never had one)"
        self.assertEqual(self.p.header["fresh"], none)
        lines = self.p.render().splitlines()
        self.assertEqual(lines[lines.index(none) + 1], "sweep: SweepTest2 never ran, due now")
        p = self.w.plan("SticTest2 rel4 plan", self.rows)
        self.assertRegex(p.header["fresh"], rf"^fresh: 0 of {n} checks have no PASS by a run of their own in 14 days; the oldest is ")
        self.assertIn(p.header["fresh"], p.render())

    def test_a_pass_whose_files_are_committed_since(self):
        """The plan's line and the report's count what the planner does."""
        n, path = len(self.p.cells), "testvm/vm-run"
        for sha, stale in ((self.w.ctx([]).head_sha256(path), 0), ("0" * 64, n)):
            rows = self.w.seed(self.p, committed=False, dirty={path: sha})
            p = self.w.plan("SticTest2 rel4 plan", rows)
            self.assertEqual({c.status for c in p.cells}, {"due" if stale else "current"})
            self.assertTrue(p.header["fresh"].startswith(f"fresh: {stale} of {n} "), p.header["fresh"])
            result, out = {"cells": [], "wear": {"x": {}}, "exit": 0}, []
            ctx = self.w.ctx(rows)
            runmod.finish(self.w.word("SticTest2 rel4", ctx), ctx, p, "t2s-20261109T0000-abcd", result,
                          os.path.join(self.tmp, "mac2"), out.append)
            self.assertIn(p.header["fresh"], "\n".join(out))

    def test_a_cut_plan_counts_the_whole_family(self):
        ctx = self.w.ctx([])
        ctx.options["universe"] = ["stic:debian13"]
        p = plan.make(self.w.word("SticTest2All rel4", ctx), ctx)
        self.assertEqual([c.cell for c in p.cells], ["stic:debian13"])
        self.assertEqual((p.header["fresh"], len(p.header["others"])), (self.p.header["fresh"], len(self.p.cells) - 1))
        self.assertNotIn("others", self.p.header)       # (a bare word plans them all)
        rr = {"run": "t2s-20261109T0000-abcd", "family": "stic", "word": "SticTest2All", "cells": [], "last_sweep": None}
        self.assertIn(f"\nfresh: {len(self.p.cells)} of {len(self.p.cells)} checks ", report.render_report(rr, p, [], POL, NOW))

    def test_the_report_counts_its_own_rows(self):
        rr = {"run": "t2s-20261109T0000-abcd", "family": "stic", "word": "SticTest2", "cells": [], "last_sweep": None}
        text = report.render_report(rr, self.p, self.rows, POL, NOW)
        n = len(self.p.cells)
        self.assertRegex(text, rf"\nfresh: \d+ of {n} checks have no PASS by a run of their own in 14 days; the oldest is \S+, \d+ days ago"
                               r"\nsweep: SweepTest2 never ran, due now\n")

    def test_nothing_due(self):
        ctx, out = self.w.ctx(self.rows), []
        self.assertEqual(runmod.lifecycle(self.w.word("SticTest2 rel4", ctx), ctx, mac_root=os.path.join(self.tmp, "mac"),
                                          out=out.append), 0)
        self.assertIn("nothing due", out[0])
        self.assertTrue(out[-2].startswith("fresh: 0 of "), out)
        self.assertEqual(out[-1], "sweep: SweepTest2 never ran, due now")


class Env(B.FakeEnv):
    def cells(self, word, ctx):
        return list(self.w.CELLS[word.family])


class Rest(B.Base):
    def setUp(self):
        super().setUp()
        self.env = Env(self.w)
        stamps = (f"20261110T{n // 60:02d}{n % 60:02d}-aaaa" for n in range(1440))     # (a run a minute, in order)
        p = mock.patch.object(runmod, "new_stamp", lambda: next(stamps))
        p.start()
        self.addCleanup(p.stop)

    def sweep(self, text):
        """(the exit, the run it made, its sweep.json, its children's {family: due cells})."""
        d = os.path.join(self.w.mac, "runs")
        had, n = set(os.listdir(d)) if os.path.isdir(d) else set(), len(self.runs_of())
        self.said = []
        ex = self.conduct(text)
        run = next((r for r in sorted(set(os.listdir(d)) - had) if r.startswith("t2w-")), None)
        return ex, run, self.doc(run) if run else None, {e[1]: list(e[6]) for e in self.runs_of()[n:]}

    def doc(self, run, name="sweep.json"):
        return runmod.read_json(os.path.join(self.w.mac, "runs", run, name))

    def aged(self, run, days):
        d = self.doc(run)
        d["t"] = utc(time.time() - days * DAY)
        runmod.write_json(os.path.join(self.w.mac, "runs", run, "sweep.json"), d)
        return d["t"]

    def test_rest_runs_the_missing_cells_alone(self):
        self.w.verdict = {"stic:arch": None, "holt:debian12": None, "holt:arch": "FAIL"}
        ex, first, sw, ran = self.sweep("SweepTest2 rel4")
        self.assertEqual((ex, sw["complete"]), (1, False))
        self.assertEqual(ran["stic"], ["stic:arch", "stic:debian12"])
        t = self.aged(first, 2)
        self.w.row("stic:arch", "t2s-20261110T0000-bbbb")       # a hand-run All is no part of a sweep
        self.w.verdict = {}
        ex, second, sw, ran = self.sweep("SweepTest2 rest")
        self.assertEqual((ex, sw["complete"], sw["missing"]), (0, True, []), "\n".join(self.said[-20:]))
        self.assertEqual(ran, {"stic": ["stic:arch"], "holt": ["holt:debian12"]})       # (a FAIL is a result too)
        self.assertEqual((sw["t"], sw["parts"]), (t, [first[4:]]))
        self.assertNotIn("universe", sw)
        last = runmod.last_sweep(self.w.mac)
        self.assertEqual((last["run"], last["t"]), (second, t))       # as old as its first part
        self.assertNotIn("tried", last)
        text = B.slurp(os.path.join(self.w.mac, "runs", second, "report.txt"))
        self.assertIn(f"note: the rest of {first} (its first part ended {t[:10]}): 1 checks, 1 cells\n", text)
        self.assertIn("sweep: complete", text)
        self.assertIn(f"sweep: SweepTest2 last ran {t[:10]} (2 days ago), due in 5 days", text)
        ex, run, _, _ = self.sweep("SweepTest2 rest")
        self.assertEqual((ex, run), (2, None))
        self.assertIn(f"the last sweep ({second}) is complete", "\n".join(self.said))

    def test_the_sweeps_round_and_its_layers(self):
        self.w.verdict = {"stic:arch": None}
        self.sweep("SweepTest2 rel4")
        self.w.events.clear()
        _, run, _, _ = self.sweep("SweepTest2 rest")
        self.assertEqual(self.doc(run, "bko.json")["children"]["stic"]["word"], "SticTest2All rel4")
        child = self.runs_of()[0]
        self.assertEqual(child[7], ("stic:arch",))
        self.assertEqual(child[8:], (None, False))      # its gate step: its family's layers, what is due of them

    def test_a_part_may_stop_too(self):
        self.w.verdict = {"stic:arch": None, "guest:redox": None}
        _, first, _, _ = self.sweep("SweepTest2")
        self.w.verdict = {"guest:redox": None}
        ex, second, sw, ran = self.sweep("SweepTest2 rest")
        self.assertEqual((ex, sw["complete"]), (1, False))
        self.assertEqual(ran, {"stic": ["stic:arch"], "guest": ["guest:redox"]})
        self.assertIn("incomplete: 1 due cell(s) with no decisive row: guest:redox (`t2 SweepTest2 rest` runs what it lacks",
                      report.sweep_line(POL, runmod.last_sweep(self.w.mac), time.time()))
        self.w.verdict = {}
        ex, third, sw, ran = self.sweep("SweepTest2 rest")
        self.assertEqual((ex, sw["complete"], ran), (0, True, {"guest": ["guest:redox"]}))
        self.assertEqual(sw["parts"], [first[4:], second[4:]])
        self.assertEqual(sw["t"], self.doc(first)["t"])

    def test_a_stop_after_the_last_cell(self):
        def stops(world, w_, ctx, shared, out):
            ctx.run.stops.stops.append("stop-starts: chopin: over the budget")
            return 1

        self.w.behave = {"guest": stops}
        ex, _, sw, _ = self.sweep("SweepTest2")
        self.assertEqual((ex, sw["complete"]), (1, False))
        self.w.behave = {}
        self.w.events.clear()
        ex, _, sw, ran = self.sweep("SweepTest2 rest")
        self.assertEqual((ex, sw["complete"], ran), (0, True, {}), "\n".join(self.said[-20:]))
        self.assertNotIn("pre_plan", [e[0] for e in self.w.events])     # (no cell: no guest's identity to check)

    def test_one_stays_open_for_7_days(self):
        self.assertEqual(self.conduct("SweepTest2 rest"), 2)
        self.assertIn("no SweepTest2 has run", self.said[-1])
        self.w.verdict = {"stic:arch": None}
        _, first, _, _ = self.sweep("SweepTest2")
        self.aged(first, 7.1)
        ex, run, _, ran = self.sweep("SweepTest2 rest")
        self.assertEqual((ex, run, ran), (2, None, {}))
        self.assertRegex(self.said[-1], r"is from 2\S+, and one stays open for 7 days \(policy.sweep.days\): its results are stale")

    def test_plan_starts_nothing(self):
        self.w.verdict = {"stic:arch": None}
        _, first, _, _ = self.sweep("SweepTest2")
        ex, run, _, ran = self.sweep("SweepTest2 rest plan")
        self.assertEqual((ex, run, ran), (0, None, {}))
        self.assertIn(f"the rest of {first}", "\n".join(self.said))
        due = [e for e in self.w.events if e[0] == "plan"][-1]
        self.assertEqual(due[1:3], ("stic", ("stic:arch",)))

    def test_a_resumed_rest_keeps_its_cells(self):
        self.w.verdict = {"stic:arch": None, "holt:arch": None, "gate:selftest": None}
        self.sweep("SweepTest2 rel4")
        self.w.verdict = {}

        def holt_dies(world, w_, ctx, shared, out):
            runmod.write_json(os.path.join(world.mac, "runs", "t2h-" + shared.stamp, "plan.json"),
                              {"word": {"text": w_.text}, "family": "holt", "cells": [{"cell": "holt:arch", "status": "due"}]})
            raise B.Crash("the Mac died")

        def gate_dies(world, w_, ctx, shared, out):
            raise B.Crash("the Mac died")

        self.w.behave = {"holt": holt_dies, "gate": gate_dies}
        with B.dying(), mock.patch("threading.excepthook", lambda a: None), self.assertRaises(B.Crash):
            self.sweep("SweepTest2 rest")
        run = next(n for n in sorted(os.listdir(os.path.join(self.w.mac, "runs"))) if n.startswith("t2w-")
                   and not os.path.exists(os.path.join(self.w.mac, "runs", n, "report.txt")))
        self.assertEqual(self.doc(run, "bko.json")["rest"]["cells"], ["gate:selftest", "stic:arch", "holt:arch"])
        self.w.behave = {}
        n = len(self.runs_of())
        ex = bko.resume(run, B.HOSTS, out=self.say, env=Env(self.w))
        self.assertEqual((ex, self.doc(run)["complete"]), (0, True), "\n".join(self.said[-20:]))
        self.assertEqual({e[1]: list(e[6]) for e in self.runs_of()[n:]}, {"holt": ["holt:arch"], "gate": ["gate:selftest"]})
        self.assertEqual(self.doc(run, "bko.json")["children"]["gate"]["word"], "GateTest2All rel4")


class LastSweep(B.Base):
    def put(self, run, complete, **kw):
        runmod.write_json(os.path.join(self.w.mac, "runs", run, "sweep.json"),
                          dict({"run": run, "stamp": run[4:], "complete": complete, "missing": [],
                                "t": re.sub(r"t2w-(\d{4})(\d\d)(\d\d)T(\d\d)(\d\d)-.*", r"\1-\2-\3T\4:\5:00Z", run)}, **kw))

    def test_a_try_after_it(self):
        self.put("t2w-20261101T0000-aaaa", False)
        d = runmod.last_sweep(self.w.mac)
        self.assertEqual((d.get("t"), d["tried"]["run"]), (None, "t2w-20261101T0000-aaaa"))
        self.put("t2w-20261102T0000-aaaa", True)
        d = runmod.last_sweep(self.w.mac)
        self.assertEqual((d["t"], d.get("tried")), ("2026-11-02T00:00:00Z", None))      # finished since
        self.put("t2w-20261103T0000-aaaa", False)
        self.put("t2w-20261104T0000-aaaa", False, universe=["stic:arch"])       # a test's cut one
        d = runmod.last_sweep(self.w.mac)
        self.assertEqual((d["t"], d["tried"]["run"]), ("2026-11-02T00:00:00Z", "t2w-20261104T0000-aaaa"))
        with mock.patch.object(runmod, "_is_default_root", lambda m=None: True):
            self.assertEqual(runmod.last_sweep(self.w.mac)["tried"]["run"], "t2w-20261103T0000-aaaa")


if __name__ == "__main__":
    unittest.main()
