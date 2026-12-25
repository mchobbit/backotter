"""U2.3 (the plan form's golden text and JSON, 3 scenarios), U2.5 (the report and its wear
lines), and runs (run.py: run ids, the family lock, preflight, the stop rules, reruns, LIMITs,
cells.json, leftovers, the nothing-due lifecycle with its carried rows).

T2_GOLDEN=bless rewrites tests/fixtures/p2/golden/*.  The fixture checkout copies real files
(drive.py among them), so its base commit and drive.py's wall estimates are masked."""

import argparse
import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import shutil
import sys
import tempfile
import time
import unittest
from unittest import mock

# The farm these tests model: the host table as it was on 2026-11-28 (testvm/test2/tests/
# farm/hosts.json), not the live testvm/hosts.json, whose hosts come and go (copland out
# from 2026-11-29); before t2lib reads it.  A BKO_HOSTS_JSON already set wins.
FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

import t2lib  # noqa: E402
from t2lib import bko, estimates, guest_judge, ledger, plan, report, run, stic   # noqa: E402
import world                                 # noqa: E402

GOLDEN = os.path.join(HERE, "fixtures", "p2", "golden")
BLESS = os.environ.get("T2_GOLDEN") == "bless"


def mask(text, base):
    text = text.replace(f"base {base[:7]}", "base BASE")
    return re.sub(r"~\d+(\.\d+)? (min|s|h) wall", "~N wall", text)


def plan_json(p, base):
    j = p.to_json()
    j.pop("made")
    j["header"]["base"] = "BASE"
    j["totals"].pop("wall_s")
    for c in j["cells"]:
        c.pop("placed")
    return json.loads(json.dumps(j, sort_keys=True))


def _only(p, cell):
    q = plan.Plan(p.word, p.family)
    q.cells = [p.cell(cell)]
    return q


class Golden(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2p2-golden-")
        cls.w = world.World(cls.tmp)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def golden(self, name, p):
        base = self.w.head()
        text, js = mask(p.render(), base), plan_json(p, base)
        tp, jp = os.path.join(GOLDEN, name + ".txt"), os.path.join(GOLDEN, name + ".json")
        if BLESS:
            os.makedirs(GOLDEN, exist_ok=True)
            with open(tp, "w") as f:
                f.write(text)
            with open(jp, "w") as f:
                json.dump(js, f, indent=1, sort_keys=True)
                f.write("\n")
        with open(tp) as f:
            self.assertEqual(text, f.read(), f"{name}.txt (T2_GOLDEN=bless rewrites it)")
        with open(jp) as f:
            self.assertEqual(js, json.load(f), f"{name}.json (T2_GOLDEN=bless rewrites it)")

    def test_stic_classes_and_carried(self):
        f1 = self.w.facts(round_commits=self.w.forks["c1"], round_tag="rel5")
        p1 = self.w.plan("SticTest2 rel4 plan", facts=f1)
        rows = self.w.seed(p1, age={"stic:freebsd15": 48, "stic:freebsd15-geli": 24, "stic:ghostbsd26-zfs": 30})
        f2 = self.w.facts(round_commits=self.w.forks["c2"], round_tag="rel6")
        self.golden("stic-b2-affected", self.w.plan("SticTest2 rel4 plan", rows, facts=f2))

    def test_holt_plan_visible(self):
        base = self.w.head()
        try:
            g0 = self.w.plan("GateTest2 plan")
            grows = self.w.seed(g0)
            h0 = self.w.plan("HoltTest2 plan")
            hrows = self.w.seed(h0)
            self.w.edit("holt/src/load/commands.rs", "// prints the plan, changed\n", commit=True)
            g = self.w.plan("GateTest2 plan", grows)
            gh = self.w.row(g.cell("gate:holt"), "chopin", plan_=g, extra={"plan_diff": {
                "v": 1, "corpus": 45, "invariants": {},
                "differ": {"mint22": {"stages": ["partition"], "lines_changed": 2},
                           "arch": {"stages": ["format"], "lines_changed": 1}}}})
            self.golden("holt-plan-diff", self.w.plan("HoltTest2 plan", hrows + grows + [gh]))
        finally:
            self.w.reset(base)

    def test_guest_nothing_due_and_seven_days(self):
        p = self.w.plan("GuestTest2 plan")
        rows = self.w.seed(p, extra={"try_ran": True}, needs={"identity": "PASS"})
        self.golden("guest-nothing-due", self.w.plan("GuestTest2 plan", rows))
        old = [r for r in rows if r["cell"] != "guest:arch"]
        old += self.w.seed(_only(p, "guest:arch"), age={"guest:arch": 200}, extra={"try_ran": True}, needs={"identity": "PASS"})
        self.golden("guest-7day", self.w.plan("GuestTest2 plan", old))

    def test_img_refused(self):
        self.golden("img-refused", self.w.plan("ImgTest2 plan"))

    def test_bko_combined(self):
        """Every child's plan, then one total by estimates.pack over all their due cells."""
        out, jobs, gm, gbs = [], [], 0.0, 0.0
        for text in ("GateTest2 plan", "SticTest2 rel4 plan", "HoltTest2 plan", "GuestTest2 plan", "ImgTest2 plan"):
            p = self.w.plan(text)
            out.append(mask(p.render(), self.w.head()))
            jobs += [(c.cell, c.est["wall_s"], 4, sorted(c.keys) or None) for c in p.due()]
            gm += sum(c.est["gm"] for c in p.due())
            gbs += sum(c.est.get("gb") or 0.0 for c in p.due())
        wall, _, left = estimates.pack(sorted(jobs), list(world.HOSTS))
        total = f"combined: {len(jobs)} due, {gm:.1f} gm, {wall} s wall, {gbs:.1f} GB, {left or 'none'} left over\n"
        text = "".join(out) + total
        tp = os.path.join(GOLDEN, "bko-combined.txt")
        if BLESS:
            with open(tp, "w") as f:
                f.write(text)
        with open(tp) as f:
            self.assertEqual(text, f.read())

    def test_gate_nothing_due(self):
        g0 = self.w.plan("GateTest2 plan")
        p = self.w.plan("GateTest2 plan", self.w.seed(g0))
        self.golden("gate-nothing-due", p)
        # One line, the sweep line, and a "not runnable" line per default host the p2 world
        # has no facts for (world.HOSTS is two of the six since 2026-11-19), as a default
        # host left out of --hosts always gets, three at most (render_plan's cap).
        off = [h for h in t2lib.DEFAULT_HOSTS if h not in world.HOSTS]
        self.assertEqual(p.render().count("\n"), 3 + min(len(off), 3))     # (its own line, fresh and sweep)


class Report(unittest.TestCase):
    RR = {"run": "t2s-20261108T0500-abcd", "word": "SticTest2", "family": "stic", "copy": "f1ed549.d0123abcd",
          "hosts": ["chopin", "cinqcent"],
          "cells": [{"cell": "stic:debian12", "outcome": "ran", "verdict": "PASS", "rule": "changed:harness",
                     "reasons": ["harness:testvm/stictest1/debian12/inner.sh 0bdd..->db03.."], "gm": 1.95, "gb": 0.0,
                     "host": "chopin", "rows": ["chopin-20261108T050101Z-00000001"]},
                    {"cell": "stic:freebsd15", "outcome": "ran", "verdict": "FAIL", "rule": "class:B2",
                     "reasons": ["bin:freebsd/rustic-bko 1a8e..->c55e.."], "gm": 12.7, "gb": 2.5, "host": "cinqcent",
                     "rows": ["cinqcent-20261108T051501Z-00000002"]}],
          "stops": ["stop-os freebsd: need acl failed on stic:freebsd14, stic:freebsd15"],
          "wear": {"chopin": {"nvme0n1": {"model": "FAKE_NVME_2TB", "window_bytes": 410000000, "ours_bytes": 20000000,
                                          "today_bytes": 37200000000}},
                   "cinqcent": {"nvme0n1": {"model": "WD_Blue_SN770", "window_bytes": None, "ours_bytes": 2500000000,
                                            "today_bytes": 61000000000}}}}

    def test_each_cell_says_its_gb(self):
        rr = {"run": "x", "word": "SticTest2", "cells": [
            {"cell": "stic:a", "outcome": "ran", "verdict": "PASS", "gm": 1, "gb": None, "host": "chopin", "rows": ["r1"]},
            {"cell": "stic:b", "outcome": "ran", "verdict": "PASS", "gm": 1, "gb": None, "host": "chopin", "rows": ["r2"]}]}
        led = [{"id": "r1", "wear": {"stic:x:a": 1500000000, "stic:x:b": 500000000}}, {"id": "r2", "wear": {"stic:x:c": None}}]
        text = report.render_report(rr, None, led)
        self.assertRegex(text, r"stic:a .*2\.00 GB")
        self.assertRegex(text, r"stic:b .* - GB")
        self.assertNotIn("None GB", text)
        self.assertEqual(report.run_bytes(rr), {})     # the budget lines still sum the wear tags

    def test_wear_lines(self):
        lines = report.wear_lines(self.RR["wear"])
        self.assertEqual(lines[0], "chopin nvme0n1 (FAKE_NVME_2TB): run window 0.41 GB (diskstats, all writers), "
                                   "our jobs 0.02 GB (wear tags), today 37.20 GB (SMART)")
        self.assertIn("run window ? (diskstats", lines[1])
        self.assertEqual(report.wear_lines({}), ["wear: no disk figures (facts or wear logs unreachable)"])

    def test_budget_and_sweep_lines(self):
        pol = {"budget": {"run_gb": 2, "sweep_gb": 5, "day_gb": 50, "bind_from": None}}
        b = report.budget_lines(self.RR, pol, now=1794182400)
        self.assertEqual(b, ["budget: cinqcent wrote 2.50 GB in this run's jobs, over 2 GB (warn only (bind_from not set))"])
        self.assertEqual(report.budget_lines(self.RR, pol, sweep=True), [])
        # the day's budget counts Test2's jobs of the day (other runs' rows), never SMART's whole disk
        day = [{"t": "2026-11-09T01:00:00Z", "run": "t2h-20261109T0100-0001", "host": "cinqcent", "cell": "holt:x",
                "wear": {"ht1:t2h-20261109T0100-0001:x": 48 * 10 ** 9}},
               {"t": "2026-11-09T02:00:00Z", "run": "r4all", "host": "cinqcent", "cell": "holt:y",
                "wear": {"ht1:r4all:y": 90 * 10 ** 9}}]
        b = report.budget_lines(self.RR, pol, ledger=day, now=1794182400)
        self.assertEqual(b[-1], "budget: cinqcent: Test2's jobs wrote 50.5 GB today, over 50 GB a day "
                                "(warn only (bind_from not set))")
    def test_sweep_line(self):
        pol = {"sweep": {"days": 7, "then_days": 14, "shadow_days": 14}}
        now = 1794182400   # 2026-11-09T00:00:00Z
        self.assertEqual(report.sweep_line(pol, None, now), "sweep: SweepTest2 never ran, due now")
        last = {"t": "2026-11-05T00:00:00Z"}
        self.assertEqual(report.sweep_line(pol, last, now),
                         "sweep: SweepTest2 last ran 2026-11-05 (4 days ago), due in 3 days")
        # shadow days after the first complete sweep: then_days
        last = {"t": "2026-11-05T00:00:00Z", "first_t": "2026-10-20T00:00:00Z"}
        self.assertEqual(report.sweep_line(pol, last, now),
                         "sweep: SweepTest2 last ran 2026-11-05 (4 days ago), due in 10 days")
        last = {"t": "2026-11-05T00:00:00Z", "first_t": "2026-11-01T00:00:00Z"}
        self.assertTrue(report.sweep_line(pol, last, now).endswith("due in 3 days"))

    def test_budget_update_round(self):
        pol = {"budget": {"run_gb": 2, "update_gb": 40}}
        self.assertEqual(report.budget_lines(self.RR, pol, update=True, now=1794182400), [])

    def test_blocks_after_the_cell_lines(self):
        rr = dict(self.RR, blocks=["grades:\n  arch solid"])
        lines = report.render_report(rr, None, [], {"budget": {"run_gb": 2}}, now=1794182400).splitlines()
        i = lines.index("grades:")
        self.assertTrue(lines[i - 1].startswith("  "))
        self.assertTrue(lines[i + 2].startswith("stops:"))

    def test_report_lines(self):
        text = report.render_report(self.RR, None, [], {"budget": {"run_gb": 2}}, now=1794182400)
        lines = text.splitlines()
        self.assertTrue(lines[0].startswith("SticTest2 report: run t2s-20261108T0500-abcd"))
        self.assertIn("ran      stic:debian12", lines[1])
        self.assertIn("PASS", lines[1])
        self.assertIn("chopin-20261108T050101Z-00000001", lines[1])
        self.assertIn("FAIL", lines[2])
        self.assertIn("stops: stop-os freebsd", text)
        self.assertIn("rows: 2 written (chopin 1, cinqcent 1)", text)
        self.assertTrue(lines[-1].startswith("cinqcent nvme0n1 (WD_Blue_SN770)"))
        self.assertIn("sweep: SweepTest2 never ran, due now", text)
        self.assertNotRegex(text, r"serial")

    def test_a_bko_rescue_no_run_tested_is_a_note(self):
        """The plan's note of an image whose bko-rescue has no PASS at its digest is the report's too."""
        gap = "bko-rescue untested at its digest: img:linux's 3f6a01d2c4b5 (no holt:debian13+rescue PASS at it)"
        p = plan.Plan(argparse.Namespace(text="ImgTest2", word="ImgTest2", sweep=False, update=False), "img")
        p.notes = [gap, "the plan's own"]
        text = report.render_report(dict(self.RR, word="ImgTest2", family="img"), p, [], {"budget": {"run_gb": 2}}, now=1794182400)
        self.assertIn(f"\nnote: {gap}\n", text)
        self.assertNotIn("the plan's own", text)


class Shown(unittest.TestCase):
    """report.shown: a guest's FAIL for new log lines alone is told and counted as TO-CLASS, apart from FAIL
    (farm audit 3, 2026-12-23); the row keeps FAIL, so every row before it reads right too."""
    LINES = {"cell": "guest:arch", "verdict": "FAIL", "class": "fail", "needs": {"try": "PASS", "logs": "DIFF"}}

    def test_only_a_fail_with_nothing_but_lines(self):
        row = dict(self.LINES, rule="fresh:All", extra={"to_class_only": True})       # a ledger row
        self.assertEqual(report.shown(row), "TO-CLASS")
        self.assertEqual(row["verdict"], "FAIL")                                      # told so, never rewritten
        self.assertEqual(report.shown(dict(self.LINES, to_class_only=True)), "TO-CLASS")   # a run's cell, a row-summary
        for r in (dict(row, extra={"to_class_only": False}), dict(row, extra=None), dict(self.LINES),   # a FAIL need; other families
                  dict(row, rule="rerun"), dict(self.LINES, to_class_only=True, failed_first=True)):    # a real FAIL's rerun
            self.assertEqual(report.shown(r), "FAIL", r)
        for v in ("PASS", "FLAKY-FAIL", "HARNESS", "LOST", None):       # (a class row that accepted them: PASS)
            self.assertEqual(report.shown(dict(row, verdict=v)), v)

    def test_a_standing_fault_stays_a_fail(self):
        """A failed unit that was there before the update too (LIMIT-NEW), with new lines or alone: it waits to be classed
        like new lines do, but it is a fault, and TO-CLASS would hide it (guest:pearos2611, 2026-12-14: bootsound.service)."""
        for needs in ({"after:boot-state": "LIMIT-NEW", "after:failed-units": "LIMIT-NEW", "logs": "DIFF"}, {"after:failed-units": "LIMIT-NEW", "logs": "PASS"},
                      {"after:shadow": "LIMIT-NEW"}):
            self.assertEqual(guest_judge.verdict_of(needs), ("FAIL", "fail", True), needs)
            self.assertEqual(report.shown(dict(self.LINES, needs=needs, extra={"to_class_only": True})), "FAIL", needs)
            self.assertEqual(report.shown(dict(self.LINES, needs=needs, to_class_only=True)), "FAIL", needs)
        # one that guest/limits.json classes is a LIMIT, and hides nothing
        needs = {"after:failed-units": "LIMIT", "after:fstab": "SKIP", "try": "PASS", "logs": "DIFF"}
        self.assertEqual(guest_judge.verdict_of(needs), ("FAIL", "fail", True))
        self.assertEqual((report.unmet({"needs": needs}), report.shown(dict(self.LINES, needs=needs, to_class_only=True))), (["logs"], "TO-CLASS"))
        # and a row that doesn't say which need wasn't met keeps its own word
        for needs in (None, {}):
            self.assertEqual(report.shown(dict(self.LINES, needs=needs, to_class_only=True)), "FAIL")

    def test_the_reports_lines(self):
        cell = dict(self.LINES, outcome="ran", rule="fresh:All", reasons=[], gm=1, gb=0, host="chopin", rows=["r1"], to_class_only=True)
        real = dict(cell, cell="guest:mint22", needs={"try": "FAIL", "logs": "DIFF"}, to_class_only=False, rows=["r2"])
        standing = dict(cell, cell="guest:pearos2611", needs={"after:failed-units": "LIMIT-NEW", "logs": "DIFF"}, rows=["r3"])
        text = report.render_report({"run": "x", "word": "GuestTest2", "cells": [cell, real, standing]}, None)
        self.assertRegex(text, r"ran +guest:arch +TO-CLASS +fresh:All ")
        self.assertRegex(text, r"ran +guest:mint22 +FAIL +fresh:All ")
        self.assertRegex(text, r"ran +guest:pearos2611 +FAIL +fresh:All ")


class ReserveNotes(unittest.TestCase):
    """A note for each row of the run whose RAM peak is over the --reserve DISK its job ran under."""
    GIB = 1048576

    def rr(self, *cells):
        return {"run": "t2g-20261117T0029-6d8e", "word": "GateTest2", "family": "gate",
                "cells": [{"cell": c, "outcome": "ran", "verdict": "PASS", "gm": 0, "gb": 0.0, "host": h, "rows": [i]}
                          for c, h, i in cells]}

    def row(self, i, cell, host, peak, reserve, kind="run"):
        extra = {} if reserve is None else {"reserve_gib": reserve}
        return {"id": i, "cell": cell, "host": host, "kind": kind, "ram_peak_kib": peak, "extra": extra}

    def test_over_is_a_note(self):
        rr = self.rr(("gate:holt", "chopin", "r1"))
        led = [self.row("r1", "gate:holt", "chopin", 3471924, [2.0, 4.0])]
        self.assertEqual(report.reserve_notes(rr, led), [
            'over its RAM reservation: gate:holt on chopin peaked 3.3 GiB, reserved 2.0 GiB (cmp-run.sh --reserve): '
            'raise "reserve" or set "peak_reserve" in gate/layers.json'])
        text = report.render_report(rr, None, led, now=1794182400)
        self.assertIn("\nnote: over its RAM reservation: gate:holt on chopin peaked 3.3 GiB", text)

    def test_under_or_equal_is_none(self):
        rr = self.rr(("gate:holt", "chopin", "r1"), ("gate:loop:linux@cage", "cage", "r2"))
        led = [self.row("r1", "gate:holt", "chopin", 3 * self.GIB, [4.0, 4.0]),
               self.row("r2", "gate:loop:linux@cage", "cage", 9 * self.GIB, [9.0, 9.2])]
        self.assertEqual(report.reserve_notes(rr, led), [])
        self.assertNotIn("over its RAM reservation", report.render_report(rr, None, led, now=1794182400))

    def test_no_reserve_or_no_peak_is_none(self):
        rr = self.rr(("gate:holt", "chopin", "r1"), ("img:linux", "chopin", "r2"), ("stic:x", "chopin", "r3"))
        led = [self.row("r1", "gate:holt", "chopin", 3471924, None),       # an old row: not checked
               self.row("r2", "img:linux", "chopin", None, [1.0, 5.0]),     # no peak recorded
               self.row("r3", "stic:x", "chopin", 5 * self.GIB, [None, 6.0])]
        self.assertEqual(report.reserve_notes(rr, led), [])
        self.assertIsNone(report.over_reserve({"ram_peak_kib": 0, "extra": {"reserve_gib": [0.0, 4.0]}}))

    def test_each_host_and_family(self):
        rr = self.rr(("stic:aerynos", "cinqcent", "r1"), ("holt:debian13", "cage", "r2"),
                     ("guest:arch", "copland", "r3"), ("gate:loop:linux@chopin", "chopin", "r4"),
                     ("stic:debian12", "chopin", "r5"))
        led = [self.row("r1", "stic:aerynos", "cinqcent", int(2.5 * self.GIB), [2.0, 5.0]),
               self.row("r2", "holt:debian13", "cage", int(6.4 * self.GIB), [6.0, None]),
               self.row("r3", "guest:arch", "copland", int(8.5 * self.GIB), [8.0, None]),
               self.row("r4", "gate:loop:linux@chopin", "chopin", int(2.04 * self.GIB), [2.0, 4.0]),
               self.row("r5", "stic:debian12", "chopin", self.GIB, [4.0, 6.0])]
        notes = report.reserve_notes(rr, led)
        self.assertEqual(len(notes), 4, notes)
        self.assertIn("stic:aerynos on cinqcent peaked 2.5 GiB, reserved 2.0 GiB", notes[0])
        self.assertTrue(notes[0].endswith("raise the --reserve DISK in testvm/stictest1/aerynos/check.sh"))
        self.assertIn("holt:debian13 on cage peaked 6.4 GiB, reserved 6.0 GiB", notes[1])
        self.assertIn("testvm/holttest1d/ram-sizes.tsv", notes[1])
        self.assertIn("guest:arch on copland peaked 8.5 GiB, reserved 8.0 GiB", notes[2])
        self.assertIn('past "ram_gib_max" (classes.json policy.guest), raise it', notes[2])
        self.assertNotIn("spec.json", notes[2])   # its ram_gib is unused once a peak exists
        # Over by less than 0.05 GiB: two decimals, so it never reads "2.0 over 2.0"
        self.assertIn("gate:loop:linux@chopin on chopin peaked 2.04 GiB, reserved 2.00 GiB", notes[3])

    def test_rows_as_dicts_and_derived_skipped(self):
        r = self.row("r1", "gate:holt", "chopin", 3471924, [2.0, 4.0])
        rr = self.rr(("gate:holt", "chopin", r))
        self.assertEqual(len(report.reserve_notes(rr, [])), 1)          # the cell's own row dict
        self.assertEqual(len(report.reserve_notes(rr, [r, r])), 1)      # once
        c = dict(r, kind="carried")
        self.assertEqual(report.reserve_notes(self.rr(("gate:holt", "chopin", c)), [c]), [])

    def test_peak_a_few_mib_over_reads_in_mib(self):
        self.assertEqual(report.gib_pair(2.003, 2.0), ("2051 MiB", "2048 MiB"))
        self.assertEqual(report.gib_pair(3.31, 2.0), ("3.3 GiB", "2.0 GiB"))

    def test_another_runs_row_is_not_noted(self):
        # an adopted cell lists the PASS row of the run it waited for; that run notes it, not this one
        r = dict(self.row("r1", "gate:holt", "chopin", 3471924, [2.0, 4.0]), run="t2g-20261117T0010-aaaa")
        rr = self.rr(("gate:holt", "chopin", "r1"))
        rr["cells"][0]["outcome"] = "adopted"
        self.assertEqual(report.reserve_notes(rr, [r]), [])
        rr["cells"][0]["outcome"] = "ran"
        self.assertEqual(report.reserve_notes(rr, [r]), [])            # another run's row, whatever the outcome
        mine = dict(r, run=rr["run"] + "-r2")                          # this run's retry: noted
        self.assertEqual(len(report.reserve_notes(rr, [mine])), 1)

    def test_guest_reserve_from_result(self):
        # vm-update's result.json reserved_gib (VM_UPDATE_RAM, the job's --reserve D); none on disk
        from t2lib import rows_guest
        self.assertEqual(rows_guest._reserve_gib({"reserved_gib": 8, "ram_peak_kib": 1}), [8.0, None])
        self.assertIsNone(rows_guest._reserve_gib({"reserved_gib": None}))
        self.assertIsNone(rows_guest._reserve_gib({}))

    def test_reserve_gib_keeps_the_key(self):
        # extra is no input: a row with reserve_gib has the same key and still validates
        from t2lib import keys
        inputs = {"harness": {"testvm/test2/gate/holt-test.sh": "sha256:" + "0" * 64}}
        base = {"origin": "gate:r:gate:holt:1", "family": "gate", "cell": "gate:holt", "kind": "run", "run": "r",
                "word": "GateTest2", "rule": "fresh", "attempt": 1, "start": "2026-11-17T00:29:00Z", "inputs": inputs,
                "valid": True, "verdict": "PASS", "class": "pass", "needs": {"cargo-test": "PASS"},
                "commit": None, "committed": False, "copy": "c", "ram_peak_kib": 3471924}
        a = ledger.complete(dict(base), host="chopin")
        b = ledger.complete(dict(base, extra={"reserve_gib": [4.0, 4.0]}), host="chopin")
        self.assertEqual(ledger.validate(b), [])
        self.assertEqual((a["key"], a["groups"]), (b["key"], b["groups"]))
        self.assertEqual(b["key"], keys.key("gate:holt", inputs))


def flip_row(i, run, verdict="PASS", needs=None, soft=None, plumbing=None, cell="stic:a", key="k", klass=None, valid=True,
             kind="run"):
    return {"id": f"h-{i}", "t": f"2026-11-0{i}T00:00:00Z", "run": run, "cell": cell, "key": key, "verdict": verdict,
            "kind": kind, "valid": valid, "needs": needs or {"x": "PASS"}, "class": klass or "pass",
            "inputs": {"soft": soft or {}, "plumbing": plumbing or {}}}


class Flips(unittest.TestCase):
    def one(self, a, b):
        got = report.verdict_flips([a, b], ["t2s-b"])
        self.assertEqual(len(got), 1, got)
        return got[0]

    def test_both_ways(self):
        f = self.one(flip_row(1, "t2s-a"), flip_row(2, "t2s-b", "FAIL", klass="fail"))
        self.assertEqual(f["kind"], "verdict")
        self.assertIn("new verdict at an unchanged key: stic:a PASS to FAIL (h-1, h-2)", f["text"])
        f = self.one(flip_row(1, "t2s-a", "FAIL", klass="fail"), flip_row(2, "t2s-b"))
        self.assertIn("FAIL to PASS", f["text"])

    def test_host_soft_and_guest_soft_wording(self):
        f = self.one(flip_row(1, "t2s-a", soft={"kernel": "ver:1"}), flip_row(2, "t2s-b", "FAIL", soft={"kernel": "ver:2"}))
        self.assertIn("host soft inputs differ (kernel)", f["text"])
        f = self.one(flip_row(1, "t2s-a", soft={"g:generation": "gen:" + "a" * 64}),
                     flip_row(2, "t2s-b", "FAIL", soft={"g:generation": "gen:" + "b" * 64}))
        self.assertIn("the fingerprint may miss an input", f["text"])
        self.assertEqual(f["guest_gens"], [("g", "a" * 64, "b" * 64)])
        f = self.one(flip_row(1, "t2s-a", plumbing={"p": "x"}), flip_row(2, "t2s-b", "FAIL", plumbing={"p": "y"}))
        self.assertIn("plumbing differs (p)", f["text"])
        f = self.one(flip_row(1, "t2s-a"), flip_row(2, "t2s-b", "FAIL"))
        self.assertIn("soft and plumbing inputs are the same", f["text"])

    def test_harness_on_its_own_line(self):
        f = self.one(flip_row(1, "t2s-a"), flip_row(2, "t2s-b", "HARNESS", klass="harness"))
        self.assertEqual(f["kind"], "harness")
        self.assertIn("harness result at an unchanged key", f["text"])

    def test_needs_quietly_and_flake_labelled(self):
        f = self.one(flip_row(1, "t2s-a"), flip_row(2, "t2s-b", needs={"y": "PASS"}))
        self.assertEqual(f["kind"], "needs")
        self.assertIn("needs differ", f["text"])
        f = self.one(flip_row(1, "t2s-a", "FAIL", klass="fail"), flip_row(2, "t2s-b", klass="known-flake"))
        self.assertIn("(known flake)", f["text"])

    def test_new_lines_and_a_real_fail_are_two_verdicts(self):
        lines = dict(flip_row(1, "t2v-a", "FAIL", needs={"logs": "DIFF"}, klass="fail", cell="guest:arch"), extra={"to_class_only": True})
        real = flip_row(2, "t2s-b", "FAIL", needs={"try": "FAIL"}, klass="fail", cell="guest:arch")
        f = self.one(lines, real)
        self.assertEqual((f["kind"], f["prev"], f["now"]), ("verdict", "TO-CLASS", "FAIL"))
        self.assertIn("guest:arch TO-CLASS to FAIL (h-1, h-2)", f["text"])
        f = self.one(lines, flip_row(2, "t2s-b", cell="guest:arch"))
        self.assertIn("guest:arch TO-CLASS to PASS", f["text"])
        f = self.one(lines, flip_row(2, "t2s-b", "HARNESS", klass="harness", cell="guest:arch"))
        self.assertEqual((f["kind"], f["prev"], f["now"]), ("harness", "TO-CLASS", "HARNESS"))
        self.assertIn("harness result at an unchanged key: guest:arch TO-CLASS to HARNESS (h-1, h-2)", f["text"])
        again = dict(lines, id="h-2", t="2026-11-02T00:00:00Z", run="t2s-b")
        self.assertEqual(report.verdict_flips([lines, again], ["t2s-b"]), [])

    def test_only_other_runs_valid_rows_at_that_key(self):
        self.assertEqual(report.verdict_flips([flip_row(1, "t2s-b"), flip_row(2, "t2s-b", "FAIL")], ["t2s-b"]), [])
        self.assertEqual(report.verdict_flips([flip_row(1, "t2s-a", key="o"), flip_row(2, "t2s-b", "FAIL")], ["t2s-b"]), [])
        self.assertEqual(report.verdict_flips([flip_row(1, "t2s-a", valid=False), flip_row(2, "t2s-b", "FAIL")], ["t2s-b"]), [])
        # an attempt of the run is the run
        self.assertEqual(report.verdict_flips([flip_row(1, "t2s-b-r2"), flip_row(2, "t2s-b", "FAIL")], ["t2s-b"]), [])

    def test_composite(self):
        pol = {"sweep": {"days": 7, "then_days": 14, "shadow_days": 14}}
        text = report.render_composite(
            [{"word": "SticTest2", "run": "t2s-x", "exit": 0, "text": "stic report\n", "gm": 3.0, "wall_s": 100, "gb": {"chopin": 0.5}},
             {"word": "HoltTest2", "run": "t2h-x", "exit": 1, "text": "holt report", "gm": 4.0, "wall_s": 200, "gb": {"chopin": 0.25, "cinqcent": 1}}],
            [{"text": "new verdict at an unchanged key: x", "pkgdiff": "package p 1 -> 2"}],
            {"word": "BkoTest2", "run": "t2b-x", "now": 1794182400}, ["stic: no check for manjaro", "coverage: not in any spec: z"], pol)
        lines = text.splitlines()
        self.assertEqual(lines[0], "BkoTest2 report: run t2b-x")
        self.assertIn("== SticTest2 t2s-x (exit 0)", lines)
        self.assertIn("total: 7.0 gm, ~5 min wall, chopin 0.75 GB, cinqcent 1.00 GB", lines)
        self.assertIn("new verdict at an unchanged key: x", lines)
        self.assertIn("  package p 1 -> 2", lines)
        self.assertIn("coverage: stic: no check for manjaro", lines)
        self.assertIn("coverage: not in any spec: z", lines)
        self.assertEqual(lines[-1], "sweep: SweepTest2 never ran, due now")


class Runs(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2p2-runs-")
        cls.w = world.World(cls.tmp)
        cls.mac = os.path.join(cls.tmp, "mac")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def test_run_ids(self):
        for fam, pre in (("gate", "t2g-"), ("stic", "t2s-"), ("holt", "t2h-")):
            r = run.new_run_id(fam)
            self.assertTrue(r.startswith(pre) and run.RUN_RE.match(r), r)
        self.assertTrue(run.RUN_RE.match("t2s-20261108T0315-4f2a-r2"))

    def test_new_families_ids(self):
        for fam, pre in (("guest", "t2v-"), ("img", "t2i-"), ("bko", "t2b-"), ("sweep", "t2w-")):
            r = run.new_run_id(fam)
            self.assertTrue(r.startswith(pre) and run.RUN_RE.match(r), r)
        self.assertEqual(run.new_run_id("stic", stamp="20261110T0312-4f2a"), "t2s-20261110T0312-4f2a")
        panel = run.new_run_id("holt", stamp="20261110T0312-4f2a", suffix="img")
        self.assertEqual(panel, "t2h-20261110T0312-4f2a-img")
        self.assertTrue(run.RUN_RE.match(panel))
        self.assertTrue(run.RUN_RE.match(panel + "-r2"))
        self.assertFalse(run.RUN_RE.match("t2x-20261110T0312-4f2a"))

    def test_family_locks(self):
        class W:
            update = False
        def lk(fam, update=False):
            w = W()
            w.family, w.update = fam, update
            return run.family_locks(w)
        self.assertEqual(lk("stic"), ["stic"])
        self.assertEqual(lk("img"), ["img", "holt"])
        self.assertEqual(lk("guest"), ["guest"])
        every = ["bko", "gate", "stic", "holt", "guest", "img"]
        self.assertEqual(lk("guest", update=True), every)
        self.assertEqual(lk("bko"), every)
        self.assertEqual(lk("sweep"), every)

    def test_acquire_locks_all_or_none(self):
        hold = run.FamilyLock("holt", self.mac).acquire("t2h-20261108T0315-4f2a")
        try:
            with self.assertRaises(run.Busy):
                run.acquire_locks(["img", "holt"], "x", self.mac, wait=0.1)
            self.assertFalse(run.FamilyLock("img", self.mac).held())
        finally:
            hold.release()
        got = run.acquire_locks(["img", "holt"], "x", self.mac, wait=0.1)
        self.assertTrue(run.FamilyLock("holt", self.mac).held())
        for lk in got:
            lk.release()

    def test_run_guards(self):
        pol = {"budget": {"run_gb": 2, "sweep_gb": 5, "update_gb": 40, "bind_from": None},
               "stop": {"os_need_guests": 2, "harness_results": 2, "swap_out_gib": 1, "write_budget_x": 2}}
        g = run.RunGuards(pol)
        a, b = run.StopEngine("stic", pol, guards=g), run.StopEngine("holt", pol, guards=g)
        self.assertEqual(a.feed({"cell": "stic:x", "verdict": "HARNESS", "class": "harness"}), "ok")
        self.assertFalse(g.tripped())
        self.assertEqual(b.feed({"cell": "holt:y", "verdict": "HARNESS", "class": "harness"}), "stop-run")
        self.assertTrue(g.tripped())
        self.assertFalse(a.may_start())
        # write bytes sum per host across the families; another family's trip stops this one's feed
        g = run.RunGuards(pol)
        a, b = run.StopEngine("stic", pol, guards=g), run.StopEngine("holt", pol, guards=g)
        self.assertEqual(a.feed_host("chopin", ours_bytes=int(3e9)), "ok")
        self.assertEqual(b.feed_host("chopin", ours_bytes=int(2e9)).split()[0], "stop-starts")
        self.assertEqual(g.host_bytes("chopin"), int(5e9))
        self.assertEqual(a.feed_host("chopin").split()[0], "stop-starts")
        # the same family's bytes are a running figure, not added up
        g = run.RunGuards(pol)
        g.feed_host("stic", "h", ours_bytes=int(3e9))
        g.feed_host("stic", "h", ours_bytes=int(3e9))
        self.assertFalse(g.tripped())
        # swap holds its host alone (HostHolds), shared by the composite's families: no run-wide trip
        g = run.RunGuards(pol)
        self.assertIsNone(g.feed_host("stic", "h", swap_out_bytes=2 << 30))
        self.assertFalse(g.tripped())
        self.assertIn("swapped out to disk in the last 10 min", g.held()["h"])
        self.assertEqual(run.StopEngine("holt", pol, guards=g).held(), g.held())
        self.assertTrue(run.StopEngine("holt", pol, guards=g).may_start())
        # a per-family stop leaves the guards alone
        g = run.RunGuards(pol)
        a = run.StopEngine("gate", pol, guards=g)
        a.feed({"cell": "gate:holt", "part": "fast", "verdict": "FAIL", "class": "fail"})
        self.assertTrue(a.stop_family)
        self.assertFalse(g.tripped())
        # to and from JSON
        g = run.RunGuards(pol)
        g.add_harness("c")
        g.feed_host("stic", "h", ours_bytes=7)
        g2 = run.RunGuards.from_json(g.to_json(), pol)
        self.assertEqual((g2.harness, g2.host_bytes("h"), g2.tripped()), (1, 7, False))

    def test_update_budget(self):
        pol = {"budget": {"run_gb": 2, "update_gb": 40, "bind_from": None}, "stop": {"write_budget_x": 2}}
        s = run.StopEngine("guest", pol, update=True)
        self.assertEqual(s.run_gb, 40.0)
        self.assertEqual(s.feed_host("h", ours_bytes=int(60e9)), "ok")

    def test_last_sweep(self):
        mac = os.path.join(self.tmp, "mac-sweep")
        self.assertIsNone(run.last_sweep(mac))
        for rid, t, ok in (("t2w-20261101T0000-aaaa", "2026-11-01T00:00:00Z", True),
                           ("t2w-20261105T0000-aaaa", "2026-11-05T00:00:00Z", True),
                           ("t2w-20261107T0000-aaaa", "2026-11-07T00:00:00Z", False)):
            run.write_json(os.path.join(run.run_dir(rid, mac), "sweep.json"), {"stamp": rid[4:], "complete": ok, "t": t})
        d = run.last_sweep(mac)
        self.assertEqual((d["t"], d["first_t"]), ("2026-11-05T00:00:00Z", "2026-11-01T00:00:00Z"))
        cut = "t2w-20261108T0000-aaaa"     # a test's --universe sweep: counts in its own root, never the default's
        run.write_json(os.path.join(run.run_dir(cut, mac), "sweep.json"),
                       {"stamp": cut[4:], "complete": True, "t": "2026-11-08T00:00:00Z", "universe": ["guest:arch"]})
        self.assertEqual(run.last_sweep(mac)["t"], "2026-11-08T00:00:00Z")
        from unittest import mock
        with mock.patch.object(run, "_is_default_root", lambda m=None: True):
            self.assertEqual(run.last_sweep(mac)["t"], "2026-11-05T00:00:00Z")

    def test_guest_and_img_flakes_come_from_their_own_family(self):
        ctx = self.w.ctx([])
        self.w.edit("testvm/test2/guest/flakes.json", json.dumps([{"guest": "*", "pattern": "x", "why": "w", "ref": "r"}]))
        p = self.w.plan("GuestTest2 arch plan")
        rs = run.RunState("t2v-20261108T0500-abcd", self.w.word("GuestTest2 arch", ctx), p, ctx, mac_root=self.mac, log=None)
        self.assertEqual(rs.flakes[0]["pattern"], "x")
        self.assertEqual(rs.limits, {})
        self.assertEqual(rs.attempt_run(1), "t2v-20261108T0500-abcd")
        self.assertEqual(rs.attempt_run(3), "t2v-20261108T0500-abcd-r3")

    def test_update_cells_have_no_planned_key(self):
        ctx = self.w.ctx([])
        w = self.w.word("GuestTest2 update arch", ctx)
        p = plan.make(w, ctx)
        rs = run.RunState("t2v-20261108T0500-abcd", w, p, ctx, mac_root=self.mac, log=None)
        self.assertIsNone(rs.cells_doc(p, "chopin")["cells"]["arch"]["planned_key"])

    def test_family_lock(self):
        a = run.FamilyLock("stic", self.mac).acquire("t2s-20261108T0315-4f2a")
        try:
            self.assertTrue(run.FamilyLock("stic", self.mac).held())
            with self.assertRaises(run.Busy) as cm:
                run.FamilyLock("stic", self.mac).acquire("t2s-20261108T0316-0000")
            self.assertIn("t2s-20261108T0315-4f2a", str(cm.exception))
            self.assertIn(str(os.getpid()), str(cm.exception))
            run.write_json(os.path.join(run.run_dir("t2s-20261108T0315-4f2a", self.mac), "plan.json"),
                           {"cells": [{"cell": "stic:debian12", "status": "due"},
                                      {"cell": "stic:debian13", "status": "current"}]})
            self.assertEqual(run.running_cells("stic", self.mac), {"stic:debian12": "t2s-20261108T0315-4f2a"})
            self.assertFalse(run.FamilyLock("holt", self.mac).held())
        finally:
            a.release()
        self.assertFalse(run.FamilyLock("stic", self.mac).held())
        self.assertEqual(run.running_cells("stic", self.mac), {})

    def test_preflight(self):
        f = self.w.facts()
        self.assertEqual(run.preflight(f, ["chopin", "cinqcent"]), [])
        f["chopin"]["preflight"]["tctl_c"] = 91.0
        f["cinqcent"]["preflight"]["ram"]["mounted"] = False
        f["cinqcent"]["preflight"]["kvm"] = False
        f["cinqcent"]["preflight"]["scratch_free_gb"] = 79.0
        out = run.preflight(f, ["chopin", "cinqcent", "nosuch"])
        self.assertEqual(out, ["chopin: Tctl 91.0 C (>= 90)", "cinqcent: no /mnt/bko-ram",
                               "cinqcent: m is not in group kvm", "cinqcent: /bkoscratch has 79 GB free (< 80)",
                               "nosuch: unreachable (no facts)"])

    def test_stop_rules(self):
        pol = {"stop": {"os_need_guests": 2, "harness_results": 2, "swap_out_gib": 1, "write_budget_x": 2},
               "budget": {"run_gb": 2, "bind_from": None}}
        s = run.StopEngine("stic", pol)
        self.assertEqual(s.feed({"cell": "gate:fork:restic", "part": "fast", "verdict": "FAIL", "class": "fail"}),
                         "stop-family")
        self.assertFalse(s.may_start())
        s = run.StopEngine("stic", pol)
        self.assertEqual(s.feed({"cell": "gate:loop:linux@chopin", "part": "slow", "verdict": "FAIL"}), "stop-starts")
        s = run.StopEngine("stic", pol)
        r1 = {"cell": "stic:freebsd15", "verdict": "FAIL", "class": "fail", "os": "freebsd", "needs": {"acl": "FAIL"}}
        self.assertEqual(s.feed(r1), "ok")
        self.assertEqual(s.feed(dict(r1, cell="stic:freebsd14")), "stop-os freebsd")
        self.assertFalse(s.may_start("freebsd"))
        self.assertTrue(s.may_start("linux"))
        s = run.StopEngine("stic", pol)
        h = {"cell": "stic:debian12", "verdict": "HARNESS", "class": "harness"}
        self.assertEqual(s.feed(h), "ok")
        self.assertEqual(s.feed(dict(h, cell="stic:x", flake={"guest": "x"})), "ok")    # a known flake: not counted
        self.assertEqual(s.feed(dict(h, cell="stic:debian13")), "stop-run")
        s = run.StopEngine("stic", pol)
        self.assertEqual(s.feed_host("chopin", swap_out_bytes=2 << 30), "ok")      # swap holds the host alone
        self.assertEqual(list(s.held()), ["chopin"])
        self.assertTrue(s.may_start())
        self.assertEqual(s.stops, [])
        s = run.StopEngine("stic", pol)
        self.assertEqual(s.feed_host("chopin", ours_bytes=3e9), "ok")         # over the budget: warn only
        self.assertEqual(s.feed_host("chopin", ours_bytes=4.1e9), "stop-starts")   # twice it: stop
        pol["budget"]["bind_from"] = "2026-11-22"
        s = run.StopEngine("stic", pol, now=1794182400)        # 2026-11-08: still warning only
        self.assertEqual(s.feed_host("chopin", ours_bytes=3e9), "ok")
        s = run.StopEngine("stic", pol, now=1794182400 + 15 * 86400)   # 2026-11-23: it binds
        self.assertEqual(s.feed_host("chopin", ours_bytes=3e9), "stop-starts")

    def test_flakes_limits(self):
        fl = [{"guest": "ghostbsd26-zfs", "pattern": r"FAIL boot: .*exit 255", "why": "w", "ref": "r"}]
        self.assertEqual(run.match_flake("ghostbsd26-zfs", "FAIL boot: ssh exit 255 after boot", fl), fl[0])
        self.assertIsNone(run.match_flake("freebsd15", "FAIL boot: ssh exit 255 after boot", fl))
        self.assertIsNone(run.match_flake("ghostbsd26-zfs", "FAIL acl: x", fl))
        needs, new = run.apply_limits({"a": "PASS", "b": "LIMIT", "c": "LIMIT"}, ["b"])
        self.assertEqual((needs, new), ({"a": "PASS", "b": "LIMIT", "c": "LIMIT-NEW"}, True))
        rows = [{"cell": "stic:x", "kind": "run", "verdict": "PASS", "t": "2026-11-01T00:00:00Z", "id": "a",
                 "needs": {"old": "LIMIT"}},
                {"cell": "stic:x", "kind": "run", "verdict": "PASS", "t": "2026-11-02T00:00:00Z", "id": "b",
                 "needs": {"p": "LIMIT", "q": "PASS"}}]
        self.assertEqual(run.limits_classed("stic:x", {"x": {"r": "why"}}, rows), ["p", "r"])

    def test_cells_json(self):
        p = self.w.plan("HoltTest2D plan", facts=self.w.facts())
        ctx = self.w.ctx([])
        wd = self.w.word("HoltTest2D", ctx)
        rs = run.RunState("t2h-20261108T0500-abcd", wd, p, ctx, mac_root=self.mac, host_root="/x/state", log=None)
        rs.copy = {"chopin": {"id": "abc1234", "path": "/c/abc1234", "commit": "a" * 40, "dirty": {}}}
        doc = rs.cells_doc(p, "chopin")
        self.assertEqual(sorted(doc["cells"]), ["debian13", "debian13-4kn", "debian13-hostile", "debian13-oneshot", "debian13-stack",
                                                "debian13-stack-bigger", "debian13-zfs", "debian14", "proxmox9", "proxmox9-mirror", "truenas25"])
        e = doc["cells"]["debian13-stack-bigger"]
        self.assertEqual((e["cell"], e["attempt"], e["planned_key"], e["rule"]),
                         ("holt:debian13-stack+bigger", 1, p.cell("holt:debian13-stack+bigger").keys["chopin"],
                          "fresh:family:D"))
        self.assertEqual(doc["copy"]["id"], "abc1234")
        self.assertEqual(rs.host_run_dir("chopin"), "/x/state/runs/t2h-20261108T0500-abcd")
        r2 = rs.cells_doc(p, "chopin", attempt=2, reruns={"holt:debian13": {"rerun_of": "chopin-x", "flake": None}})
        self.assertEqual(list(r2["cells"]), ["debian13"])
        self.assertEqual((r2["cells"]["debian13"]["attempt"], r2["cells"]["debian13"]["rerun_of"]), (2, "chopin-x"))
        self.assertNotIn("rerun_why", r2["cells"]["debian13"])
        r2 = rs.cells_doc(p, "chopin", attempt=2, reruns={"holt:debian13": {"rerun_of": "chopin-x", "flake": None,
                                                                          "rerun_why": "rescuer-made"}})
        self.assertEqual(r2["cells"]["debian13"]["rerun_why"], "rescuer-made")
        self.assertEqual(run.driver_id("gate:loop:linux@chopin"), "loop:linux")
        sp = self.w.plan("SticTest2 rel4 debian12 plan")
        sd = run.RunState("t2s-20261108T0500-abcd", self.w.word("SticTest2 rel4 debian12", ctx), sp, ctx,
                          mac_root=self.mac, log=None).cells_doc(sp, "cinqcent")
        self.assertEqual(sd["cells"]["debian12"]["limits_classed"], ["selinux"])

    def test_cells_json_gives_a_stic_cell_its_prev_needs(self):
        """The writer real runs use, not SticRun.entry: a need that vanishes must reach the judge."""
        ctx = self.w.ctx([])
        sp = self.w.plan("SticTest2 rel4 debian12 plan")
        rs = run.RunState("t2s-20261108T0500-abcd", self.w.word("SticTest2 rel4 debian12", ctx), sp, ctx,
                          mac_root=self.mac, log=None)
        g = {"harness": "h", "judge": "j"}
        pc = argparse.Namespace(cell="stic:x", family="stic", status="due", rule="r", reasons=[],
                                keys={"cinqcent": "k"}, res={"cinqcent": argparse.Namespace(groups=g)})
        plan = argparse.Namespace(cells=[pc])
        rs.ctx.ledger = [{"cell": "stic:x", "kind": "run", "verdict": "PASS", "valid": True, "t": "1",
                          "needs": {"b": "PASS", "a": "LIMIT"}, "groups": dict(g)}]
        self.assertEqual(rs.cells_doc(plan, "cinqcent")["cells"]["x"]["prev_needs"], ["b"])
        rs.ctx.ledger[0]["groups"] = dict(g, harness="edited")      # an edited check may change its needs
        self.assertIsNone(rs.cells_doc(plan, "cinqcent")["cells"]["x"]["prev_needs"])
        gp = argparse.Namespace(cells=[argparse.Namespace(**dict(vars(pc), cell="gate:x", family="gate"))])
        self.assertNotIn("prev_needs", rs.cells_doc(gp, "cinqcent")["cells"]["x"])     # (holt's: test_needs_gone.py)

    def test_leftovers(self):
        rid = "t2s-20261101T0000-dead"
        run.write_json(os.path.join(run.run_dir(rid, self.mac), "made.json"),
                       {"chopin": [{"path": f"/mnt/bko-ram/{rid}-debian12", "pid": 4242},
                                   {"path": "/mnt/bko-ram/someone-elses", "pid": 1},
                                   # (a bko-holt build's SSD scratch, build-holt.sh --reserved: F8)
                                   {"path": f"/bkoscratch/t2b-{rid}-linux", "pid": 4243},
                                   {"path": f"/bkoscratch/elsewhere/{rid}-linux", "pid": 4244},
                                   {"path": "/bkoscratch/t2b-someone-elses-linux", "pid": 2}]})
        self.assertEqual(run.our_leftovers(self.mac), [(rid, "chopin", f"/mnt/bko-ram/{rid}-debian12", 4242),
                                                       (rid, "chopin", f"/bkoscratch/t2b-{rid}-linux", 4243)])
        self.assertEqual(run.our_leftovers(self.mac, live={rid}), [])
        with open(os.path.join(run.run_dir(rid, self.mac), "report.txt"), "w") as f:
            f.write("done\n")
        self.assertEqual(run.our_leftovers(self.mac), [])

    def test_leftovers_gone_are_dropped_and_the_record_cleared(self):
        """A leftover already gone is dropped quietly, "removed" only for one that was, and
        made.json loses both: the next preflight sweeps nothing (it said "removed" for ever)."""
        rid = "t2h-20261114T1739-dead"
        ram = tempfile.mkdtemp(prefix="ram-", dir=self.tmp)
        os.makedirs(os.path.join(ram, f"{rid}-linux", "sub"))
        with open(os.path.join(ram, f"{rid}-linux", "sub", "f"), "w") as f:
            f.write("x")
        made = os.path.join(run.run_dir(rid, self.mac), "made.json")
        run.write_json(made, {"chopin": [{"path": f"/mnt/bko-ram/{rid}-linux", "pid": 1},
                                         {"path": f"/mnt/bko-ram/{rid}-freebsd", "pid": 2},
                                         {"path": "/mnt/bko-ram/someone-elses", "pid": 3}],
                              "cinqcent": [{"path": f"/mnt/bko-ram/{rid}-haiku", "pid": 4}]})
        real, down = run.hostrun.ssh, {"cinqcent"}

        def ssh(host, cmd=None, timeout=60, **kw):    # the hosts' /mnt/bko-ram is RAM here (GNU rm's flag aside)
            if host in down:
                return run.hostrun.Result(255, b"", b"ssh: connect to host cinqcent.local: No route to host")
            return real(run.hostrun.LOCAL, cmd.replace("/mnt/bko-ram/", ram + "/").replace("--one-file-system ", ""),
                        timeout=timeout, **kw)
        run.hostrun.ssh = ssh
        try:
            log = []
            done = run.remove_leftovers(run.our_leftovers(self.mac), log.append, dead=lambda h, p: True,
                                        mac_root=self.mac)
            self.assertEqual(sorted(done), [("chopin", f"/mnt/bko-ram/{rid}-freebsd", True),
                                            ("chopin", f"/mnt/bko-ram/{rid}-linux", True),
                                            ("cinqcent", f"/mnt/bko-ram/{rid}-haiku", False)])
            self.assertFalse(os.path.exists(os.path.join(ram, f"{rid}-linux")))
            self.assertEqual(len(log), 2, log)
            self.assertIn(f"chopin: /mnt/bko-ram/{rid}-linux removed", log[0])
            self.assertIn(f"cinqcent: /mnt/bko-ram/{rid}-haiku NOT removed: ssh: connect", log[1])
            self.assertFalse(any("freebsd" in x for x in log))
            # only what wasn't removed stays on record (and what the sweep never touches)
            self.assertEqual(run.read_json(made), {"chopin": [{"path": "/mnt/bko-ram/someone-elses", "pid": 3}],
                                                   "cinqcent": [{"path": f"/mnt/bko-ram/{rid}-haiku", "pid": 4}]})
            down.clear()                                 # cinqcent answers; its dir turns out gone
            log = []
            run.remove_leftovers(run.our_leftovers(self.mac), log.append, dead=lambda h, p: True, mac_root=self.mac)
            self.assertEqual(log, [])
            self.assertEqual(run.our_leftovers(self.mac), [])
            # a dir still there after rm (a mount under it, say) is NOT removed, and stays on record
            run.write_json(made, {"chopin": [{"path": f"/mnt/bko-ram/{rid}-netbsd", "pid": 5}]})
            run.hostrun.ssh = lambda host, cmd=None, timeout=60, **kw: run.hostrun.Result(1, b"kept\n", b"")
            log = []
            run.remove_leftovers(run.our_leftovers(self.mac), log.append, dead=lambda h, p: True, mac_root=self.mac)
            self.assertEqual(log, [f"leftover of {rid} on chopin: /mnt/bko-ram/{rid}-netbsd NOT removed: still there"])
            self.assertEqual(len(run.our_leftovers(self.mac)), 1)
        finally:
            run.hostrun.ssh = real
        # a run whose every leftover is cleared has no made.json left
        rid2 = "t2s-20261115T0325-dea2"
        made2 = os.path.join(run.run_dir(rid2, self.mac), "made.json")
        run.write_json(made2, {"chopin": [{"path": f"/mnt/bko-ram/{rid2}-fork-root-restic", "pid": 9}]})
        run.forget_made(rid2, {("chopin", f"/mnt/bko-ram/{rid2}-fork-root-restic")}, self.mac)
        self.assertFalse(os.path.exists(made2))
        self.assertFalse(os.path.exists(made2 + ".lock"))

    def test_nothing_due_writes_carried_rows(self):
        """A bare run with nothing due writes its carried rows to mac.jsonl and starts nothing."""
        mac = os.path.join(self.tmp, "mac-life")
        old = os.environ.get("T2_MAC_ROOT")
        os.environ["T2_MAC_ROOT"] = mac
        try:
            p0 = self.w.plan("SticTest2 rel4 plan")
            rows = self.w.seed(p0)
            f = self.w.facts(round_commits=self.w.forks["c1"], round_tag="rel5")
            ctx = self.w.ctx(rows, facts=f)
            wd = self.w.word("SticTest2 rel4", ctx)
            n = carried(plan.make(wd, ctx))             # every SticTest check: the world's, not a constant
            self.assertEqual(n, len(p0.cells))
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                code = run.lifecycle(wd, ctx, mac_root=mac, out=print)
            self.assertEqual(code, 0)
            self.assertIn(f"SticTest2: nothing due ({n} carried)", out.getvalue())
            self.assertIn(f"{n} carried row(s) written", out.getvalue())
            got = ledger.read(os.path.join(mac, "ledger", "mac.jsonl")).rows
            self.assertEqual(len(got), n)
            self.assertTrue(all(r["kind"] == "carried" and r["host"] == "mac" and r["via"] for r in got))
            self.assertEqual([ledger.validate(r) for r in got], [[]] * n)
            p = self.w.plan("SticTest2 rel4 plan", rows + got, facts=f)
            self.assertEqual(p.totals["counts"]["current"], n)
            self.assertFalse(run.FamilyLock("stic", mac).held())
        finally:
            if old is None:
                os.environ.pop("T2_MAC_ROOT", None)
            else:
                os.environ["T2_MAC_ROOT"] = old

    def test_wear_lines_data(self):
        """This run's jobs by wear tag (its RUN and RUN-r2 only), diskstats between two facts,
        SMART's day: wear.py's functions on the host ("local" here), no serial back."""
        d = os.path.join(self.tmp, "wear")
        os.makedirs(d, exist_ok=True)
        run_id = "t2s-20261108T0500-abcd"
        jl = os.path.join(d, "jobs.log")
        with open(jl, "w") as f:
            f.write("2026-11-08T05:10:00Z\tlocal\trun-x.scope\t0\t60\tnvme0n1=1000,zram0=5\tcheck\t"
                    f"tag=stic:{run_id}:debian12\tserial=nvme0n1:NOT-A-REAL-SERIAL\n")
            f.write("2026-11-08T05:20:00Z\tlocal\trun-y.scope\t0\t60\tnvme0n1=500\tcheck\t"
                    f"tag=stic:{run_id}-r2:debian12\tserial=nvme0n1:NOT-A-REAL-SERIAL\n")
            f.write("2026-11-08T05:30:00Z\tlocal\trun-z.scope\t0\t60\tnvme0n1=99999\tcheck\t"
                    "tag=ht1:r4all:pop24\tserial=nvme0n1:NOT-A-REAL-SERIAL\n")
        sl = os.path.join(d, "smart.log")
        with open(sl, "w") as f:
            f.write("2026-11-07T23:00:00Z\tlocal\tnvme0n1\tFAKE_MODEL\tNOT-A-REAL-SERIAL\t1000000000\t1\t1\t1\n")
            f.write("2026-11-08T06:00:00Z\tlocal\tnvme0n1\tFAKE_MODEL\tNOT-A-REAL-SERIAL\t3000000000\t1\t1\t1\n")
        before = {"local": {"preflight": {"diskstats": {"nvme0n1": {"model": "FAKE_MODEL", "sectors_written": 1000}}}}}
        after = {"local": {"preflight": {"diskstats": {"nvme0n1": {"model": "FAKE_MODEL", "sectors_written": 3000}}}}}
        start = 1794114000   # 2026-11-08T05:00:00Z
        got = run.wear_lines_data(run_id, ["local"], before, after, start, now=start + 3600, log=jl, smart=sl)
        self.assertEqual(got, {"local": {"nvme0n1": {"model": "FAKE_MODEL", "window_bytes": 2000 * 512,
                                                     "ours_bytes": 1500, "today_bytes": 2000000000}}})
        self.assertNotIn("SERIAL", json.dumps(got))
        line = report.wear_lines(got)[0]
        self.assertEqual(line, "local nvme0n1 (FAKE_MODEL): run window 0.00 GB (diskstats, all writers), "
                               "our jobs 0.00 GB (wear tags), today 2.00 GB (SMART)")

    def test_refuses_on_preflight_and_a_held_lock(self):
        mac = os.path.join(self.tmp, "mac-refuse")
        f = self.w.facts()
        f["chopin"]["preflight"]["tctl_c"] = 95.0
        ctx = self.w.ctx([], facts=f)
        out = []
        self.assertEqual(run.lifecycle(self.w.word("GateTest2", ctx), ctx, mac_root=mac, out=out.append), 2)
        self.assertIn("preflight refuses", out[0])
        lk = run.FamilyLock("gate", mac).acquire("t2g-20261108T0500-beef")
        try:
            out = []
            self.assertEqual(run.lifecycle(self.w.word("GateTest2", ctx), self.w.ctx([]), mac_root=mac,
                                           out=out.append), 2)
            self.assertIn("t2g-20261108T0500-beef", out[0])
        finally:
            lk.release()



def st(p, cell):
    c = p.cell(cell)
    return (c.status, c.rule) if c else None


def carried(p):
    """How many of p's cells are carried: the counts the carried-row tests expect, from the
    fixture world's plan, so a new guest or check doesn't break them."""
    n = sum(1 for c in p.cells if c.status == "carried")
    assert n, "the plan carries nothing"
    return n


class Derived(unittest.TestCase):
    """The reviews of P2: derived rows from the runner's last plan, per host, from a valid
    decisive row only, after a resume; the exit from the final plan; leftovers and unfinished
    runs; budgets from the wear tags; two hosts' wear."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2p2-derived-")
        cls.w = world.World(cls.tmp)
        cls.base = cls.w.head()
        cls.r_stic = cls.w.seed(cls.w.plan("SticTest2 rel4 plan"), age={"stic:freebsd15": 48})
        cls.r_holt = cls.w.seed(cls.w.plan("HoltTest2 plan"))
        cls.r_gate = cls.w.seed(cls.w.plan("GateTest2 plan"))

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def setUp(self):
        self.saved = (run.runner, run.copies.make, os.environ.get("T2_MAC_ROOT"))
        self.mac = tempfile.mkdtemp(prefix="mac-", dir=self.tmp)
        os.environ["T2_MAC_ROOT"] = self.mac
        # the end-of-run wear probe (run.finish) asks the world's hosts: an ssh that answers nothing
        self.no_ssh = mock.patch.dict(os.environ, {"T2_SSH": "false"})
        self.no_ssh.start()

    def tearDown(self):
        self.no_ssh.stop()
        run.runner, run.copies.make, old = self.saved
        if old is None:
            os.environ.pop("T2_MAC_ROOT", None)
        else:
            os.environ["T2_MAC_ROOT"] = old
        self.w.reset(self.base)
        self.w.set_heads("c0")

    def fake_copies(self):
        import types
        run.copies.make = lambda checkout, hosts, log=None, pv=None: {
            h: types.SimpleNamespace(id="fixture", path=f"/fake/{h}") for h in hosts}

    def t2cli(self):
        import importlib.machinery
        import importlib.util
        path = os.path.join(os.path.dirname(HERE), "t2")
        spec = importlib.util.spec_from_loader("t2cli", importlib.machinery.SourceFileLoader("t2cli", path))
        t2 = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(t2)
        return t2

    def test_seed_current_guest_sets_try_ran(self):
        ctx = self.w.ctx([])
        p = plan.make(self.w.word("GuestTest2 plan", ctx), ctx)
        rows = {r["cell"]: r for r in self.t2cli().seed_rows(p, ctx)}
        self.assertTrue(rows["guest:arch"]["extra"]["try_ran"])
        self.assertNotIn("try_ran", rows["guest:haiku6"].get("extra") or {})   # a probe, no --try
        self.assertEqual(self.w.plan("GuestTest2 plan", list(rows.values())).totals["due"], 0)

    def test_seed_current_img_passes_the_refusal(self):
        ctx = self.w.ctx([], universe=["img:netbsd"])
        p = plan.make(self.w.word("ImgTest2 plan", ctx), ctx)
        rows = self.t2cli().seed_img_rows(p, ctx)
        self.assertEqual({r["family"] for r in rows}, {"stic", "holt"})
        self.assertEqual([ledger.validate(r) for r in rows], [[]] * len(rows))
        q = self.w.plan("ImgTest2 plan", rows, universe=["img:netbsd"])
        self.assertEqual(st(q, "img:netbsd"), ("due", "img:new"))

    def test_shared_child_takes_no_lock_and_uses_the_composites_things(self):
        import types
        w = self.w
        ctx = w.ctx(self.r_holt)
        wd = w.word("GateTest2", ctx)
        p = plan.make(wd, ctx)
        guards = run.RunGuards(ctx.classes.get("policy"))
        seen = {}

        def fake_run(c, pl):
            seen.update(run=c.run.run, copy=dict(c.run.copy), guards=c.run.stops.guards, plan=pl)
            return {"cells": [], "stops": [], "wear": {"chopin": {}}, "exit": 0}
        calls = []
        run.runner = lambda fam: types.SimpleNamespace(run=fake_run, pre_plan=lambda *a: calls.append("pre"),
                                                       preflight=lambda *a: calls.append("pf"))
        run.copies.make = lambda *a, **k: self.fail("no copy for a child")
        hold = run.FamilyLock("gate", self.mac).acquire("t2b-other")
        try:
            shared = run.Shared("20261110T0312-4f2a", {"chopin": {"id": "c1"}}, guards, plan=p)
            run.lifecycle(wd, ctx, mac_root=self.mac, out=lambda *_: None, shared=shared)
        finally:
            hold.release()
        self.assertEqual(seen["run"], "t2g-20261110T0312-4f2a")
        self.assertEqual(seen["copy"], {"chopin": {"id": "c1"}})
        self.assertIs(seen["guards"], guards)
        self.assertIs(seen["plan"], p)
        self.assertEqual(calls, [])

    def test_a_run_runs_its_mac_work_from_its_own_tree(self):
        import types
        from t2lib import copies
        w = self.w
        ctx = w.ctx(self.r_holt)
        self.fake_copies()
        seen = {}

        def fake_run(c, pl):
            t = dict(c.run.mac_tree)
            files = copies.tree_hashes(t["path"])
            rel = sorted(files)[0]
            w.edit(rel, "a commit lands mid-run\n", commit=True)
            w.edit("testvm/new-mid-run.txt", "and an edit\n")
            seen.update(tree=t, same=copies.tree_hashes(t["path"]) == files, owned=c.run.mac_tree_owned,
                        rec=run.read_json(os.path.join(c.run.mac_dir, "mac-tree.json")),
                        head=copies.preview(t["path"]).commit)
            return {"cells": [], "stops": [], "exit": 0}
        run.runner = lambda fam: types.SimpleNamespace(run=fake_run)
        base = w.head().strip()
        run.lifecycle(w.word("GateTest2", ctx), ctx, mac_root=self.mac, out=lambda *_: None)
        self.assertTrue(seen, "the runner ran")
        t = seen["tree"]
        self.assertTrue(seen["same"])                                  # the commit and the edit didn't reach it
        self.assertEqual((t["commit"], seen["head"]), (base, base))
        self.assertEqual(seen["rec"], t)
        self.assertTrue(seen["owned"])
        self.assertEqual(os.path.dirname(t["path"]), run.trees_dir(self.mac))
        self.assertFalse(os.path.lexists(t["path"]))                   # removed at the run's end
        self.assertNotIn(os.path.basename(t["path"]), world.git(w.repo, "worktree", "list"))

    def test_mac_tree_reused_shared_or_none(self):
        import types
        from t2lib import copies
        logs = []
        rs = types.SimpleNamespace(family="gate", run="t2g-20261118T0100-aaaa", mac_root=self.mac,
                                   mac_dir=run.run_dir("t2g-20261118T0100-aaaa", self.mac), log=logs.append,
                                   mac_tree=None, mac_tree_owned=False)
        os.makedirs(rs.mac_dir)
        ctx = types.SimpleNamespace(checkout=self.w.repo)
        a = run.make_mac_tree(rs, ctx)
        self.assertTrue(rs.mac_tree_owned and copies.tree_info_ok(a))
        self.assertEqual(run.make_mac_tree(rs, ctx), a)                # a resume: the run's own, still there
        self.assertIn("the run's own", logs[-1])
        with open(os.path.join(a["path"], sorted(copies.tree_hashes(a["path"]))[0]), "a") as f:
            f.write("changed\n")
        b = run.make_mac_tree(rs, ctx)                                  # changed: made again
        self.assertTrue(copies.tree_info_ok(b))
        self.assertIn("made again", " ".join(logs))
        run.drop_mac_tree(rs, ctx, out=logs.append)
        self.assertFalse(os.path.lexists(b["path"]))
        sh = run.Shared("20261118T0100-aaaa", {}, None, mac_tree={"path": "/composite/tree", "id": "c"})
        self.assertEqual(run.make_mac_tree(rs, ctx, shared=sh)["path"], "/composite/tree")
        self.assertFalse(rs.mac_tree_owned)
        run.drop_mac_tree(rs, ctx, out=self.fail)                      # not its own: left alone
        rs.family = "guest"
        self.assertIsNone(run.make_mac_tree(rs, ctx))

    def test_gc_mac_trees(self):
        from t2lib import copies
        d = run.trees_dir(self.mac)
        old = time.time() - run.MAC_TREE_GC_S - 60
        made = {}
        for n in ("t2g-20261101T0000-0001", "t2s-20261101T0000-0002", "t2g-20261101T0000-0003",
                  "t2g-20261118T0000-0004"):
            made[n] = copies.make_tree(self.w.repo, os.path.join(d, n))["path"]
            if "1101" in n:
                os.utime(os.path.join(made[n], ".git"), (old, old))
        live = {"t2g-20261101T0000-0003", "t2b-20261101T0000-0002"}   # a run, and a composite (its child's stamp)
        self.assertEqual(run.gc_mac_trees(self.w.repo, self.mac, live), ["t2g-20261101T0000-0001"])
        self.assertEqual(sorted(os.listdir(d)), ["t2g-20261101T0000-0003", "t2g-20261118T0000-0004",
                                                 "t2s-20261101T0000-0002"])
        for p in made.values():
            copies.remove_tree(self.w.repo, p)

    def test_plain_run_calls_pre_plan_and_preflight(self):
        import types
        ctx = self.w.ctx(self.r_gate)
        calls = []
        run.runner = lambda fam: types.SimpleNamespace(run=lambda c, p: {}, pre_plan=lambda *a: calls.append("pre"),
                                                       preflight=lambda *a: calls.append("pf"))
        self.assertEqual(run.lifecycle(self.w.word("GateTest2", ctx), ctx, mac_root=self.mac, out=lambda *_: None), 0)
        self.assertEqual(calls, ["pf", "pre"])

    def test_nothing_due_exits_to_class_and_refused(self):
        import types
        w = self.w
        p = w.plan("GuestTest2 plan")
        rows = w.seed(p, extra={"try_ran": True}, needs={"identity": "PASS"})
        pc = p.cell("guest:arch")
        bad = w.row(pc, sorted(pc.res)[0], verdict="FAIL", age_h=1, needs={"logs": "DIFF"},
                    extra={"to_class_only": True, "try_ran": True})
        run.runner = lambda fam: types.SimpleNamespace(run=lambda c, q: self.fail("nothing is due"))
        ctx = w.ctx(rows + [bad])
        out = []
        self.assertEqual(run.lifecycle(w.word("GuestTest2", ctx), ctx, mac_root=self.mac, out=out.append), 1)
        self.assertIn("to-class: guest:arch", "\n".join(out))
        self.assertIn("sweep: SweepTest2 never ran", "\n".join(out))
        ctx = w.ctx([])
        out = []
        self.assertEqual(run.lifecycle(w.word("ImgTest2", ctx), ctx, mac_root=self.mac, out=out.append), 2)
        self.assertIn("refused: img:linux", "\n".join(out))

    def test_a_run_tells_new_lines_apart_from_a_fail(self):
        """The report's lines, its note and the notification's counts say TO-CLASS; the exit stays 1, the rows FAIL."""
        import types
        w = self.w
        ctx = w.ctx([])
        state = {}

        def fake_run(c, p):
            rows = [w.row(p.cell("guest:arch"), "chopin", verdict="FAIL", plan_=p, needs={"try": "PASS", "logs": "DIFF"},
                          extra={"to_class_only": True, "try_ran": True}),
                    w.row(p.cell("guest:debian13"), "chopin", verdict="FAIL", plan_=p, needs={"after:failed-units": "LIMIT-NEW", "logs": "DIFF"},
                          extra={"to_class_only": True, "try_ran": True}),
                    w.row(p.cell("guest:mint22"), "chopin", verdict="FAIL", plan_=p, needs={"try": "FAIL", "logs": "DIFF"},
                          extra={"to_class_only": False, "try_ran": True})]
            state["rows"] = rows
            return {"cells": [self.cell_of(r) for r in rows], "stops": [], "exit": 1}
        run.runner = lambda fam: types.SimpleNamespace(run=fake_run)
        self.fake_copies()
        out, told = [], []
        with mock.patch.object(run.notify, "outcome", lambda r, detail: told.append(detail)):
            code = run.lifecycle(w.word("GuestTest2 arch debian13 mint22", ctx), ctx, mac_root=self.mac, out=out.append,
                                 pull=lambda: state.get("rows") or [])
        text = "\n".join(out)
        self.assertEqual(code, 1)
        self.assertRegex(text, r"ran +guest:arch +TO-CLASS ")
        self.assertRegex(text, r"ran +guest:debian13 +FAIL ")       # (a unit that failed before the update too)
        self.assertRegex(text, r"ran +guest:mint22 +FAIL ")
        self.assertIn("due and not passed: guest:debian13 FAIL; guest:mint22 FAIL; guest:arch TO-CLASS", text)
        self.assertEqual(told, ["2 FAIL, 1 TO-CLASS"])

    def test_new_lines_alone_leave_a_run_at_exit_1(self):
        """By outcome_exit itself: the test above has real FAILs beside them, and a runner whose own exit is 1."""
        p = self.w.plan("GuestTest2 arch debian13 plan")
        self.assertEqual(sorted(c.cell for c in p.due()), ["guest:arch", "guest:debian13"])
        rows = [self.w.row(p.cell("guest:arch"), "chopin", verdict="FAIL", plan_=p, needs={"try": "PASS", "logs": "DIFF"},
                           extra={"to_class_only": True, "try_ran": True}),
                self.w.row(p.cell("guest:debian13"), "chopin", plan_=p, extra={"to_class_only": False, "try_ran": True})]
        result = {"cells": [self.cell_of(r) for r in rows]}
        for pulled in (rows, []):       # (by the ledger's rows, and by the run's own cells when those aren't there)
            self.assertEqual(run.outcome_exit(p, result, pulled), (1, ["guest:arch TO-CLASS"]))
        rows[0].update(verdict="PASS")
        self.assertEqual(run.outcome_exit(p, result, rows), (0, []))

    @staticmethod
    def cell_of(r):
        """The run's cell of a guest's ledger row R, as guest.finalize writes it."""
        return {"cell": r["cell"], "outcome": "ran", "verdict": r["verdict"], "class": r["class"], "rows": [r["id"]], "host": r["host"],
                "needs": r["needs"], "to_class_only": r["extra"]["to_class_only"], "failed_first": r["rule"] == "rerun"}

    def test_a_real_fail_is_named_before_the_new_lines(self):
        """The report's note names 12 cells.  t2v-20261214T0810-a2f8 had 59 guests with new lines alone and one whose update
        failed (guest:gentoo-systemd), which was among its "and 74 more".  A cell that never ran comes between them."""
        import types
        w = self.w
        names = [c.cell for c in w.plan("GuestTest2 plan").due()][:19]
        self.assertEqual(len(names), 19)
        ctx = w.ctx([])
        state = {}
        worst = ("LOST", "HARNESS", "FLAKY-FAIL", "FAIL")       # what the last four due cells ended with

        def fake_run(c, p):
            due = p.due()
            state["due"] = [pc.cell for pc in due]
            rows = [w.row(pc, "chopin", verdict="FAIL", plan_=p, needs={"try": "PASS", "logs": "DIFF"}, extra={"to_class_only": True, "try_ran": True})
                    for pc in due[:-5]]     # (the one after them never ran)
            rows += [w.row(pc, "chopin", verdict=v, plan_=p, needs={"try": "FAIL"}, extra={"to_class_only": False, "try_ran": True})
                     for pc, v in zip(due[-4:], worst)]
            state["rows"] = rows
            return {"cells": [self.cell_of(r) for r in rows], "stops": [], "exit": 1}
        run.runner = lambda fam: types.SimpleNamespace(run=fake_run)
        self.fake_copies()
        out = []
        with mock.patch.object(run.notify, "outcome", lambda r, detail: None):
            code = run.lifecycle(w.word("GuestTest2 " + " ".join(n.split(":", 1)[1] for n in names), ctx), ctx, mac_root=self.mac, out=out.append,
                                 pull=lambda: state.get("rows") or [])
        self.assertEqual(code, 1)
        due = state["due"]
        self.assertEqual(sorted(due), sorted(names))
        note = next(x for x in "\n".join(out).splitlines() if "due and not passed: " in x).split("due and not passed: ", 1)[1]
        self.assertEqual(note.split("; "), [f"{due[-1]} FAIL", f"{due[-2]} FLAKY-FAIL", f"{due[-3]} HARNESS", f"{due[-4]} LOST"]
                         + [f"{due[-5]} not run"] + [f"{x} TO-CLASS" for x in due[:7]] + ["and 7 more"])

    def test_a_bare_update_refuses_the_untried_says_why_and_exits_2(self):
        """No --try PASS anywhere: every guest is refused but sculpt2610, which has no --try
        (its update round boots the update before it merges: guest/spec.json's about)."""
        import types
        ran = []
        run.runner = lambda fam: types.SimpleNamespace(run=lambda c, q: ran.append(c.run.run) or
                                                       {"cells": [], "stops": [], "exit": 0})
        self.fake_copies()
        ctx = self.w.ctx([])
        p = plan.make(self.w.word("GuestTest2 update", ctx), ctx)
        self.assertEqual([c.cell for c in p.due()], ["guest:sculpt2610"])
        out = []
        self.assertEqual(run.lifecycle(self.w.word("GuestTest2 update", ctx), ctx, mac_root=self.mac, out=out.append), 2)
        self.assertEqual(len(ran), 1)
        text = "\n".join(out)
        self.assertIn("refused: guest:arch: no --try PASS within 7 days: run t2 GuestTest2 arch first", text)
        self.assertEqual(text.count("refused: guest:"), sum(1 for c in p.cells if c.status == "not-runnable"))

    def test_a_refused_image_exits_2_after_the_due_ones_finish(self):
        import types
        w = self.w
        ctx = w.ctx([], universe=["img:netbsd"])
        rows = self.t2cli().seed_img_rows(plan.make(w.word("ImgTest2 plan", ctx), ctx), ctx)
        ctx = w.ctx(rows)
        out = []
        ran = []
        run.runner = lambda fam: types.SimpleNamespace(run=lambda c, q: ran.append(c.run.run) or
                                                       {"cells": [], "stops": [], "wear": {"chopin": {}}, "exit": 0})
        self.fake_copies()
        self.assertEqual(run.lifecycle(w.word("ImgTest2", ctx), ctx, mac_root=self.mac, out=out.append), 2)
        self.assertEqual(len(ran), 1)
        self.assertIn("refused: img:linux", "\n".join(out))    # the report says why the exit is 2

    def test_update_waits_for_every_unfinished_run(self):
        rid = "t2s-20261110T0312-4f2a"
        run.write_json(os.path.join(run.run_dir(rid, self.mac), "cells-chopin.json"), {})
        ctx = self.w.ctx([])
        out = []
        import types
        run.runner = lambda fam: types.SimpleNamespace(run=lambda c, q: {})
        self.assertEqual(run.lifecycle(self.w.word("GuestTest2 update arch", ctx), ctx, mac_root=self.mac, out=out.append), 2)
        self.assertIn("unfinished", "\n".join(out))

    def test_a_composites_child_is_resumed_through_the_composite(self):
        rid, comp = "t2s-20261110T0312-4f2a", "t2b-20261110T0312-4f2a"
        run.write_json(os.path.join(run.run_dir(rid, self.mac), "cells-chopin.json"), {})
        run.write_json(os.path.join(run.run_dir(rid, self.mac), "plan.json"), {"family": "stic", "word": {"text": "SticTest2"}})
        self.assertIsNone(run.composite_of(rid, self.mac))
        run.write_json(os.path.join(run.run_dir(comp, self.mac), "bko.json"), {"run": comp})
        self.assertEqual(run.composite_of(rid, self.mac), comp)
        self.assertEqual(run.composite_of("t2h-20261110T0312-4f2a-img-r2", self.mac), comp)
        self.assertIsNone(run.composite_of(comp, self.mac))
        ctx = self.w.ctx([])
        out = []
        import types
        run.runner = lambda fam: types.SimpleNamespace(run=lambda c, q: {})
        self.assertEqual(run.lifecycle(self.w.word("SticTest2 debian13", ctx), ctx, mac_root=self.mac, out=out.append), 2)
        self.assertIn(f"`t2 resume {comp}` finishes it", "\n".join(out))
        out = []
        self.assertEqual(run.resume(rid, ctx, mac_root=self.mac, out=out.append), 2)
        self.assertIn(f"{rid} is a child of {comp}, which hasn't finished: `t2 resume {comp}`", "\n".join(out))
        run.write_text(os.path.join(run.run_dir(comp, self.mac), "report.txt"), "done\n")
        self.assertIsNone(run.composite_of(rid, self.mac))

    def test_resume_restores_what_a_parse_loses(self):
        ctx = self.w.ctx([])
        w = self.w.word("GuestTest2All", ctx)
        w.sweep = True
        ctx2 = self.w.ctx([], extra_due={"guest:arch": "x"}, identity_bad={"arch": "y"})
        pj = plan.make(w, ctx2).to_json()
        self.assertTrue(pj["word"]["sweep"])
        self.assertEqual(pj["options"], {"extra_due": {"guest:arch": "x"}, "identity_bad": {"arch": "y"}})
        ctx3 = self.w.ctx([])
        w2 = run.restore_word(self.w.word("GuestTest2All", ctx3), pj, ctx3)
        self.assertTrue(w2.sweep)
        self.assertEqual(ctx3.options["identity_bad"], {"arch": "y"})
        u = self.w.word("GuestTest2 update arch", ctx3)
        self.assertTrue(u.to_json()["update"])

    def test_carried_rows_of_run_attempts(self):
        self.assertTrue(run._of_run("t2s-x-r3", "t2s-x"))
        self.assertTrue(run._of_run("t2s-x", "t2s-x"))
        self.assertFalse(run._of_run("t2s-xy", "t2s-x"))

    def test_lifecycle_uses_the_runners_last_plan(self):
        """A commands.rs fix with debian13's plan blessed: the step-4 plan carries mint22, the gate's
        plan_diff names it, the runner's re-plan runs it and it FAILs.  No carried PASS lands
        after that FAIL, the report says what the re-plan carried, and the next plan says failed."""
        import types
        w = self.w
        w.edit("holt/tests/corpus/debian13/plan.txt", w.plan_text("debian13", ["format"]))
        w.edit("holt/src/load/commands.rs", "// prints the plan, changed\n", commit=True)
        g = w.plan("GateTest2 plan", self.r_gate)
        gh = w.row(g.cell("gate:holt"), "chopin", plan_=g, extra={"plan_diff": {
            "v": 1, "corpus": 45, "invariants": {}, "differ": {"mint22": {"stages": ["format"], "lines_changed": 1}}}})
        ctx = w.ctx(self.r_holt + self.r_gate)
        wd = w.word("HoltTest2", ctx)
        state = {"rows": self.r_holt + self.r_gate}

        def fake_run(c, p):
            self.assertEqual(st(p, "holt:mint22"), ("carried", "carry:plan-diff"))
            state["rows"] = state["rows"] + [gh]
            new, added, dropped = c.run.replan(c.facts, state["rows"])
            self.assertEqual(st(new, "holt:mint22"), ("due", "holt:plan-diff"))
            fail = w.row(new.cell("holt:mint22"), "chopin", verdict="FAIL", plan_=new)
            state["rows"] = state["rows"] + [fail]
            return {"cells": [{"cell": "holt:mint22", "outcome": "ran", "verdict": "FAIL", "rows": [fail["id"]],
                               "host": "chopin"}], "stops": [], "wear": {"chopin": {}}, "exit": 1}

        run.runner = lambda fam: types.SimpleNamespace(run=fake_run)
        self.fake_copies()
        out = []
        code = run.lifecycle(wd, ctx, mac_root=self.mac, out=out.append, pull=lambda: state["rows"])
        self.assertEqual(code, 1)
        derived = ledger.read(os.path.join(self.mac, "ledger", "mac.jsonl")).rows
        self.assertFalse([r for r in derived if r["cell"] == "holt:mint22"])
        self.assertTrue(derived and all(r["kind"] == "carried" and r["rule"] == "carry:plan-diff" for r in derived))
        text = "\n".join(out)
        self.assertRegex(text, r"skipped +holt:arch +- +carry:plan-diff")
        self.assertEqual(st(w.plan("HoltTest2 plan", state["rows"] + derived), "holt:mint22"), ("due", "failed"))

    def test_carried_rows_only_where_the_hosts_change_is_the_judged_one(self):
        w = self.w
        fa = w.facts()
        fa["cinqcent"]["guests"]["debian13"]["generation"] = world.H("gen debian13 on cinqcent only")
        seed = w.seed(w.plan("SticTest2 rel4 plan", facts=fa), hosts=["chopin"])
        fb = w.facts(round_commits=w.forks["c1"], round_tag="rel5")
        fb["cinqcent"]["guests"]["debian13"]["generation"] = world.H("gen debian13 on cinqcent only")
        ctx = w.ctx(seed, facts=fb)
        wd = w.word("SticTest2 rel4", ctx)
        p = plan.make(wd, ctx)
        pc = p.cell("stic:debian13")
        self.assertEqual((pc.status, pc.rule, len(set(pc.keys.values()))), ("carried", "carry:version-only", 2))
        notes = []
        out = [r for r in run.derived_rows(p, "t2s-20261108T0500-abcd", wd, ctx, {"cells": []}, seed, notes=notes)
               if r["cell"] == "stic:debian13"]
        self.assertEqual([r["key"] for r in out], [pc.keys["chopin"]])
        self.assertTrue(any("stic:debian13 at cinqcent's key" in n for n in notes), notes)
        # an unknown identity never derives a row, and never stays current
        fc = w.facts(round_commits=w.forks["c1"], round_tag="rel5")
        fc["cinqcent"]["guests"]["debian13"].pop("generation", None)
        fc["cinqcent"]["guests"]["debian13"].pop("imgsum", None)
        ctx = w.ctx(seed, facts=fc)
        p = plan.make(wd, ctx)
        out = [r for r in run.derived_rows(p, "t2s-20261108T0500-abcd", wd, ctx, {"cells": []}, seed)
               if r["cell"] == "stic:debian13"]
        self.assertFalse(any("img:unknown" in json.dumps(r["inputs"]) for r in out))

    def test_class_rows_need_a_valid_decisive_pass(self):
        w = self.w
        f2 = w.facts(round_commits=w.forks["c2"], round_tag="rel6")
        ctx = w.ctx(self.r_stic, facts=f2)
        wd = w.word("SticTest2 rel4", ctx)
        p = plan.make(wd, ctx)
        self.assertEqual(st(p, "stic:freebsd15"), ("due", "class:B2"))
        rep = p.cell("stic:freebsd15")
        good = w.row(rep, "chopin", plan_=p, needs={"seeded": "PASS"}, age_h=1.0)
        bad = w.row(rep, "chopin", plan_=p, valid=False)
        fail1 = w.row(rep, "chopin", verdict="FAIL", plan_=p, needs={"acl": "FAIL"}, age_h=2.0)
        other = w.row(rep, "chopin", plan_=p, inputs=dict(rep.res["chopin"].inputs, judge={"x": "sha256:00"}))
        unc = w.row(rep, "chopin", plan_=p, committed=False, dirty={"testvm/vm-run": "sha256:" + "0" * 64})

        def classes(rows, ids, verdict="PASS", final=None):
            res = {"cells": [{"cell": "stic:freebsd15", "verdict": verdict, "rows": ids, "final_row": final}]}
            return [r for r in run.derived_rows(p, "t2s-20261108T0500-abcd", wd, ctx, res, self.r_stic + rows)
                    if r["kind"] == "class"]
        got = classes([good], [good["id"]])
        self.assertEqual(sorted(r["cell"] for r in got), ["stic:freebsd15-geli", "stic:ghostbsd26-zfs", "stic:hardenedbsd15-zfs"])
        self.assertTrue(all(r["via"] == good["id"] and r["key"] == p.cell(r["cell"]).key for r in got))
        self.assertEqual(classes([bad], [bad["id"]]), [])            # an invalid PASS
        self.assertEqual(classes([other], [other["id"]]), [])        # not at the planned key
        self.assertEqual(classes([unc], [unc["id"]]), [])            # from an uncommitted copy
        self.assertEqual(classes([good], [good["id"]], verdict="FAIL"), [])
        # attempt 1 FAILed, attempt 2 passed as a known flake: via and needs are attempt 2's
        got = classes([fail1, good], [fail1["id"], good["id"]])
        self.assertTrue(got and all(r["via"] == good["id"] and r["needs"] == {"seeded": "PASS"} for r in got))
        got = classes([fail1, good], [good["id"], fail1["id"]], final=good["id"])
        self.assertTrue(got and all(r["via"] == good["id"] for r in got))
        late = w.row(rep, "chopin", verdict="FAIL", plan_=p, needs={"acl": "FAIL"})      # (another run's, since)
        self.assertEqual(classes([good, late], [good["id"]]), [])

    def test_resume_derives_from_a_fresh_plan_only(self):
        w = self.w
        f1 = w.facts(round_commits=w.forks["c1"], round_tag="rel5")
        ctx = w.ctx(self.r_stic, facts=f1)
        wd = w.word("SticTest2 rel4", ctx)
        p = plan.make(wd, ctx)
        fresh = run.derived_rows(p, "t2s-20261108T0500-abcd", wd, ctx, {"cells": []}, self.r_stic)
        self.assertEqual(len(fresh), carried(p))
        saved = run.plan_from_json(json.loads(json.dumps(p.to_json())), wd)
        self.assertEqual(run.derived_rows(saved, "t2s-20261108T0500-abcd", wd, ctx, {"cells": []}, self.r_stic), [])
        run.adopt_inputs(saved, plan.make(wd, w.ctx(self.r_stic, facts=f1)))
        again = run.derived_rows(saved, "t2s-20261108T0500-abcd", wd, ctx, {"cells": []}, self.r_stic)
        self.assertEqual(sorted((r["cell"], r["key"]) for r in again), sorted((r["cell"], r["key"]) for r in fresh))
        # a fresh plan that disagrees (another round) adopts nothing
        saved = run.plan_from_json(json.loads(json.dumps(p.to_json())), wd)
        run.adopt_inputs(saved, plan.make(wd, w.ctx(self.r_stic, facts=w.facts(round_commits=w.forks["c2"],
                                                                               round_tag="rel6"))))
        self.assertEqual(run.derived_rows(saved, "t2s-20261108T0500-abcd", wd, ctx, {"cells": []}, self.r_stic), [])

    def test_resume_on_the_runs_hosts_writes_rows_from_the_fresh_plan(self):
        import types
        w = self.w
        f1 = w.facts(round_commits=w.forks["c1"], round_tag="rel5")
        ctx = w.ctx(self.r_stic, facts={"chopin": f1["chopin"]}, hosts=["chopin"])
        wd = w.word("SticTest2 rel4", ctx)
        p = plan.make(wd, ctx)          # the run's plan, on its one host
        rid = "t2s-20261108T0700-cccc"
        run.save_plan(p, rid, self.mac)
        run.write_json(os.path.join(run.run_dir(rid, self.mac), "cells-chopin.json"), {"copy": {"id": "x"}, "cells": {}})
        seen = {}

        def fake_resume(c, pl):
            seen["hosts"] = list(c.run.hosts)
            return {"cells": [], "stops": [], "wear": {"chopin": {}}, "exit": 0}
        run.runner = lambda fam: types.SimpleNamespace(run=None, resume=fake_resume)
        out = []
        self.assertEqual(run.resume(rid, w.ctx(self.r_stic, facts=f1), mac_root=self.mac, out=out.append), 2)
        self.assertIn("ran on chopin", out[0])            # its hosts: chopin only
        c1 = w.ctx(self.r_stic, facts={"chopin": f1["chopin"]}, hosts=["chopin"])
        self.assertEqual(run.resume(rid, c1, mac_root=self.mac, out=out.append), 0)
        self.assertEqual(seen["hosts"], ["chopin"])
        got = ledger.read(os.path.join(self.mac, "ledger", "mac.jsonl")).rows
        self.assertEqual(len(got), carried(p))
        self.assertTrue(all(r["inputs"] and r["key"] == p.cell(r["cell"]).keys["chopin"] for r in got))
        self.assertTrue(os.path.exists(os.path.join(run.run_dir(rid, self.mac), "report.txt")))

    def test_gate_fork_keys_read_the_contexts_bko_git(self):
        """keys.resolve gets the forks' heads from ctx's BKO_GIT (never the env's): a fork move
        in the world makes its fork layers due."""
        old = os.environ.get("BKO_GIT")
        os.environ["BKO_GIT"] = "/nonexistent"
        try:
            self.w.set_heads("c1")
            p = self.w.plan("GateTest2 plan", self.r_gate)
        finally:
            if old is None:
                os.environ.pop("BKO_GIT", None)
            else:
                os.environ["BKO_GIT"] = old
        forks = [c for c in p.cells if c.cell.startswith("gate:fork:")]
        self.assertTrue(forks)
        for c in forks:
            self.assertEqual((c.status, c.rule), ("due", "changed:harness"), c.cell)
            self.assertIn("harness:git:", "; ".join(c.reasons))

    def test_unbuilt_round_predicts_per_binary_and_writes_no_carried_rows(self):
        w = self.w
        d = os.path.join(w.bko_git, "rustic")       # only rustic moves (a version bump)
        h = w.forks["c1"]["rustic"]
        world.git(d, "checkout", "-q", h)
        world.git(d, "branch", "-q", "-f", "backotter", h)
        world.git(d, "checkout", "-q", "backotter")
        f = w.facts()
        for x in f:
            f[x]["rounds"] = {}
        ctx = w.ctx(self.r_stic, facts=f)
        wd = w.word("SticTest2", ctx)
        p = plan.make(wd, ctx)
        self.assertTrue(p.set["pending"])
        self.assertEqual({(c.status, c.rule) for c in p.cells}, {("carried", "carry:version-only")})
        self.assertIn("linux/restic-bko assumed reused", "; ".join(p.cell("stic:debian13").reasons))
        out = []
        self.assertEqual(run.lifecycle(wd, ctx, mac_root=self.mac, out=out.append), 0)
        self.assertIn(f"nothing due ({carried(p)} carried)", out[0])
        self.assertNotIn("row(s) written", out[0])
        self.assertFalse(os.path.exists(os.path.join(self.mac, "ledger", "mac.jsonl")))

    def test_outcome_exit_and_names_refused_when_not_runnable(self):
        p = self.w.plan("SticTest2 rel4 debian12 debian13 freebsd15 plan")
        cells = [{"cell": "stic:debian12", "outcome": "ran", "verdict": "HARNESS", "rows": ["a"]},
                 {"cell": "stic:debian13", "outcome": "ran", "verdict": "PASS", "rows": ["b"]},
                 {"cell": "stic:freebsd15", "outcome": "not-started", "rows": []}]
        rows = [{"id": "a", "verdict": "HARNESS", "valid": True}, {"id": "b", "verdict": "PASS", "valid": False}]
        ex, bad = run.outcome_exit(p, {"cells": cells}, rows)
        self.assertEqual(ex, 1)
        # a result that says what is wrong comes before a PASS that doesn't count and a cell that never ran
        self.assertEqual(bad[0], "stic:debian12 HARNESS")
        self.assertEqual(sorted(bad[1:]), ["stic:debian13 PASS (invalid)", "stic:freebsd15 not-started"])
        rows[1]["valid"] = True
        cells[0]["verdict"], rows[0]["verdict"] = "PASS", "PASS"
        cells[2] = {"cell": "stic:freebsd15", "outcome": "ran", "verdict": "PASS", "rows": ["a"]}
        self.assertEqual(run.outcome_exit(p, {"cells": cells}, rows), (0, []))
        # every named cell not-runnable: refused, with the reason
        f = self.w.facts()
        for h in f:
            f[h]["sets"]["roundrel4"]["sums"].pop("haiku/rustic-bko", None)
        ctx = self.w.ctx([], facts=f)
        out = []
        self.assertEqual(run.lifecycle(self.w.word("SticTest2 rel4 haiku6", ctx), ctx, mac_root=self.mac,
                                       out=out.append), 2)
        self.assertIn("not runnable: stic:haiku6", "\n".join(out))

    def test_leftovers_of_live_or_unknown_runs_are_kept(self):
        rid = "t2g-20261108T0500-aaaa"
        run.write_json(os.path.join(run.run_dir(rid, self.mac), "made.json"),
                       {"chopin": [{"path": f"/mnt/bko-ram/{rid}-loop_linux", "pid": 4242},
                                   {"path": f"/mnt/bko-ram/{rid}-other", "pid": None}]})
        lk = run.FamilyLock("gate", self.mac).acquire(rid)
        try:
            self.assertIn(rid, run.held_runs(self.mac))
            self.assertEqual(run.our_leftovers(self.mac, run.held_runs(self.mac)), [])
        finally:
            lk.release()
        old = os.environ.get("T2_SSH")
        os.environ["T2_SSH"] = "false"
        try:
            self.assertFalse(run.pid_dead("chopin", 4242))     # no answer is not "dead"
        finally:
            if old is None:
                os.environ.pop("T2_SSH", None)
            else:
                os.environ["T2_SSH"] = old
        log = []
        items = run.our_leftovers(self.mac)
        self.assertEqual(len(items), 2)
        self.assertEqual(run.remove_leftovers(items, log.append, dead=lambda h, p: False), [])
        self.assertIn("kept", log[0])
        # an unfinished run of the family (host work began, no report) refuses a new run
        sid = "t2s-20261108T0600-bbbb"
        run.write_json(os.path.join(run.run_dir(sid, self.mac), "cells-chopin.json"), {"cells": {}})
        self.assertEqual(run.unfinished_runs("stic", self.mac), [sid])
        self.assertEqual(run.unfinished_runs("stic", self.mac, now=time.time() + 13 * 3600), [])
        ctx = self.w.ctx(self.r_stic)
        out = []
        self.assertEqual(run.lifecycle(self.w.word("SticTest2 rel4", ctx), ctx, mac_root=self.mac,
                                       out=out.append), 2)
        self.assertIn(f"t2 resume {sid}", out[0])
        self.assertEqual(run.run_hosts(sid, self.mac), ["chopin"])
        with open(os.path.join(run.run_dir(sid, self.mac), "report.txt"), "w") as fh:
            fh.write("set aside\n")
        self.assertEqual(run.unfinished_runs("stic", self.mac), [])

    def test_budgets_from_the_wear_tags_and_bind_from(self):
        rr = {"run": "t2s-20261108T0500-abcd", "cells": [{"cell": "stic:debian12", "host": "chopin", "gb": None}],
              "wear": {"chopin": {"nvme0n1": {"ours_bytes": 6.5e9}, "sda": {"ours_bytes": None}}}}
        pol = {"budget": {"run_gb": 2, "sweep_gb": 5, "day_gb": 50, "bind_from": None}}
        day = [{"t": "2026-11-08T01:00:00Z", "run": "t2h-20261108T0100-0001", "host": "chopin",
                "wear": {"x": 45e9}},
               {"t": "2026-11-08T02:00:00Z", "run": "t2s-20261108T0500-abcd", "host": "chopin",
                "wear": {"x": 6.5e9}}]          # this run's own row: in its wear tags already
        b = report.budget_lines(rr, pol, ledger=day, now=1794182400 - 86400)
        self.assertEqual(b, ["budget: chopin wrote 6.50 GB in this run's jobs, over 2 GB (warn only (bind_from not set))",
                             "budget: chopin: Test2's jobs wrote 51.5 GB today, over 50 GB a day "
                             "(warn only (bind_from not set))"])
        pol["budget"]["bind_from"] = "2026-11-22"
        self.assertIn("warn only until 2026-11-22", report.budget_lines(rr, pol, now=1794182400)[0])
        self.assertIn("(binds)", report.budget_lines(rr, pol, now=1794182400 + 20 * 86400)[0])
        self.assertTrue(report.budget_binds("2026-11-22T00:00:00Z", 1794182400 + 20 * 86400))
        self.assertFalse(report.budget_binds(None))

    def test_wear_lines_data_on_two_hosts(self):
        d = os.path.join(self.tmp, "wear2")
        os.makedirs(d, exist_ok=True)
        rid = "t2s-20261108T0500-abcd"
        jl, sl = os.path.join(d, "jobs.log"), os.path.join(d, "smart.log")
        with open(jl, "w") as f:
            f.write(f"2026-11-08T05:10:00Z\tlocal\trun-x.scope\t0\t60\tnvme0n1=1000\tcheck\ttag=stic:{rid}:debian12\n")
        with open(sl, "w") as f:
            f.write("2026-11-07T23:00:00Z\tlocal\tnvme0n1\tFAKE_MODEL\tX\t1000000000\t1\t1\t1\n")
            f.write("2026-11-08T06:00:00Z\tlocal\tnvme0n1\tFAKE_MODEL\tX\t3000000000\t1\t1\t1\n")
        fx = {"local": {"preflight": {"diskstats": {"nvme0n1": {"model": "FAKE_MODEL", "sectors_written": 1}}}}}
        start = 1794114000
        got = run.wear_lines_data(rid, ["local", "local"], fx, fx, start, now=start + 3600, log=jl, smart=sl)
        self.assertEqual((got["local"]["nvme0n1"]["ours_bytes"], got["local"]["nvme0n1"]["today_bytes"]),
                         (1000, 2000000000))

    def test_cli_options(self):
        import importlib.machinery
        import importlib.util
        path = os.path.join(os.path.dirname(HERE), "t2")
        spec = importlib.util.spec_from_loader("t2cli", importlib.machinery.SourceFileLoader("t2cli", path))
        t2 = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(t2)
        self.assertEqual(t2.hosts_opt({}), list(t2lib.DEFAULT_HOSTS))   # every amd64 host since 2026-11-14
        self.assertEqual(t2.hosts_opt({"--hosts": "chopin,chopin, cinqcent"}), ["chopin", "cinqcent"])
        with self.assertRaises(t2.Usage):
            t2.hosts_opt({"--hosts": ""})
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(t2.main(["ledger", "show", "--last", "abc"]), 2)
            self.assertEqual(t2.main(["ledger", "show", "--last", "0"]), 2)
        # seed-current's guard compares real paths
        for spelling in (os.path.expanduser("~/backotter-work//test2"), os.path.expanduser("~/backotter-work/test2/.")):
            os.environ["T2_MAC_ROOT"] = spelling
            with contextlib.redirect_stderr(err):
                self.assertEqual(t2.main(["ledger", "seed-current", "--family", "stic"]), 2)
        self.assertIn("seed-current is test-only", err.getvalue())

    def test_seed_imgsums_fill_the_test_roots_cache(self):
        """T2.2: seed-current gives a guest of unknown identity a sum in the test HOST_ROOT's
        cache, which facts_host reads back; the default root is never written."""
        import importlib.machinery
        import importlib.util
        from t2lib import facts_host, hostrun
        path = os.path.join(os.path.dirname(HERE), "t2")
        spec = importlib.util.spec_from_loader("t2cli", importlib.machinery.SourceFileLoader("t2cli", path))
        t2 = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(t2)
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        disk = os.path.join(d, "g.qcow2")
        with open(disk, "w", encoding="utf-8") as f:
            f.write("x")
        facts = {"guests": {"g": {"generation": None, "imgsum": None, "disks": [{"path": disk, "size": 1, "mtime": 0}]},
                            "other": {"generation": "7", "disks": [{"path": "/no/such", "size": 1}]}},
                 "rescuers": {"images": {"r.qcow2": {"sha256": "ab"}}}}
        ctx = type("C", (), {"facts": {hostrun.LOCAL: facts}})()
        keep = os.environ.get("T2_HOST_ROOT")
        self.addCleanup(lambda: os.environ.pop("T2_HOST_ROOT", None) if keep is None else os.environ.update(T2_HOST_ROOT=keep))
        os.environ.pop("T2_HOST_ROOT", None)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(t2.seed_imgsums(ctx, [hostrun.LOCAL]), 0)
        os.environ["T2_HOST_ROOT"] = d
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(t2.seed_imgsums(ctx, [hostrun.LOCAL]), 1)
        h = facts_host.cached_sum(facts_host.imgsum_cache(d), disk)
        self.assertRegex(h or "", "^[0-9a-f]{64}$")


# --- the run-wide harness stop's run-time override (T2_HARNESS_STOP, t2 --harness-stop N): N
# harness-class results stop the run in place of policy.stop.harness_results, in RunGuards,
# StopEngine, bko.Guards and stic.Stops alike; run.log and the report say so; no key reads it.

HS_ENV = t2lib.HARNESS_STOP_ENV
HS_POL = {"budget": {"run_gb": 2, "sweep_gb": 5, "update_gb": 40, "bind_from": None},
          "stop": {"os_need_guests": 2, "harness_results": 2, "swap_out_gib": 1, "write_budget_x": 2}}


def hs_harness(cell):
    return {"cell": cell, "verdict": "HARNESS", "class": "harness"}


def hs_no_override():
    return mock.patch.dict(os.environ, {HS_ENV: ""})


def hs_override(n):
    return mock.patch.dict(os.environ, {HS_ENV: str(n)})


class HarnessStopParse(unittest.TestCase):
    def test_parse(self):
        self.assertEqual(t2lib.parse_harness_stop("4"), 4)
        self.assertEqual(t2lib.parse_harness_stop(" 1 "), 1)
        for bad in ("0", "-1", "x", "2.5", "", "4 5"):
            with self.assertRaises(ValueError, msg=bad):
                t2lib.parse_harness_stop(bad)

    def test_default_is_the_policy(self):
        with hs_no_override():
            self.assertEqual(t2lib.harness_stop(HS_POL["stop"]), (2, 2, False))
            self.assertEqual(t2lib.harness_stop({"harness_results": 3}), (3, 3, False))
            self.assertEqual(t2lib.harness_stop(None), (2, 2, False))
            self.assertIsNone(t2lib.harness_stop_line(HS_POL["stop"]))

    def test_override(self):
        with hs_override(4):
            self.assertEqual(t2lib.harness_stop(HS_POL["stop"]), (4, 2, True))
            self.assertEqual(t2lib.harness_stop_line(HS_POL["stop"]), "harness stop: 4 (override; policy 2)")
        with hs_override("junk"):      # (t2 refuses it at its start; a stop engine keeps the policy's)
            self.assertEqual(t2lib.harness_stop(HS_POL["stop"]), (2, 2, False))


class HarnessStopEngines(unittest.TestCase):
    def test_run_wide_count_shared_by_families(self):
        with hs_override(4):
            g = run.RunGuards(HS_POL)
            a, b = run.StopEngine("stic", HS_POL, guards=g), run.StopEngine("holt", HS_POL, guards=g)
            self.assertEqual((g.harness_max, a.harness_max, b.harness_max), (4, 4, 4))
            for i, e in enumerate((a, b, a)):
                self.assertEqual(e.feed(hs_harness(f"x:{i}")), "ok")
            self.assertFalse(g.tripped())
            self.assertEqual(b.feed(hs_harness("holt:last")), "stop-run")
            self.assertTrue(g.tripped())
            self.assertTrue(b.stops[0].startswith("stop-run: 4 harness-class results (last holt:last)"), b.stops)

    def test_without_override_two_stop(self):
        with hs_no_override():
            s = run.StopEngine("guest", HS_POL)
            self.assertEqual(s.feed(hs_harness("guest:a")), "ok")
            self.assertEqual(s.feed(hs_harness("guest:b")), "stop-run")

    def test_stics_own_stops(self):
        with hs_override(4):
            s = stic.Stops(HS_POL)
            self.assertEqual([s.feed(hs_harness(f"stic:{i}")) for i in range(4)], ["ok", "ok", "ok", "stop-run"])
        with hs_no_override():
            s = stic.Stops(HS_POL)
            self.assertEqual([s.feed(hs_harness(f"stic:{i}")) for i in range(2)], ["ok", "stop-run"])

    def test_composite_guards_and_their_resume(self):
        with hs_override(4):
            g = bko.Guards(HS_POL)
            self.assertEqual(g.harness_max, 4)
            for i in range(3):
                g.add_harness(f"stic:{i}")
            self.assertFalse(g.tripped())
            r = bko.Guards.from_json(g.to_json(), HS_POL)
            self.assertEqual((r.harness_max, r.harness), (4, 3))
            r.add_harness("holt:last")
            self.assertTrue(r.tripped())
            self.assertEqual(r.why(), ["4 harness-class results (last holt:last)"])
        self.assertNotIn("harness_max", g.to_json())    # (the number is the process's, never the record's)

    def test_policy_left_alone(self):
        pol = {"stop": dict(HS_POL["stop"])}
        with hs_override(4):
            run.RunGuards(pol), run.StopEngine("gate", pol), stic.Stops(pol)
        self.assertEqual(pol, {"stop": HS_POL["stop"]})


class HarnessStopReports(unittest.TestCase):
    def test_report_header(self):
        rr = {"word": "SticTest2", "run": "t2s-20261119T0100-abcd", "cells": [], "hosts": ["chopin"]}
        with hs_override(4):
            text = report.render_report(rr, None, policy=HS_POL)
        lines = text.splitlines()
        self.assertTrue(lines[0].startswith("SticTest2 report: run t2s-20261119T0100-abcd"), lines[0])
        self.assertEqual(lines[1], "harness stop: 4 (override; policy 2)")
        with hs_no_override():
            self.assertNotIn("harness stop", report.render_report(rr, None, policy=HS_POL))

    def test_composite_header(self):
        totals = {"word": "SweepTest2", "run": "t2w-20261119T0100-abcd", "now": 0}
        with hs_override(4):
            lines = report.render_composite([], [], totals, [], HS_POL).splitlines()
        self.assertEqual(lines[:2], ["SweepTest2 report: run t2w-20261119T0100-abcd",
                                     "harness stop: 4 (override; policy 2)"])
        with hs_no_override():
            self.assertNotIn("harness stop", report.render_composite([], [], totals, [], HS_POL))


class HarnessStopWorld(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-harness-stop-")
        cls.w = world.World(os.path.join(cls.tmp, "w"))

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def test_run_log_says_it(self):
        ctx = self.w.ctx([])
        wd = self.w.word("GateTest2", ctx)
        p = plan.make(wd, ctx)
        mac = os.path.join(self.tmp, "mac")
        pol_n = int(((ctx.classes.get("policy") or {}).get("stop") or {}).get("harness_results", 2))
        with hs_override(5):
            rs = run.RunState("t2g-20261119T0100-abcd", wd, p, ctx, mac_root=mac, log=None)
        self.assertEqual((rs.guards.harness_max, rs.stops.harness_max), (5, 5))
        with open(os.path.join(rs.mac_dir, "run.log")) as f:
            self.assertIn(f"harness stop: 5 (override; policy {pol_n})", f.read())
        with hs_no_override():
            rs = run.RunState("t2g-20261119T0101-abcd", wd, p, ctx, mac_root=mac, log=None)
        self.assertEqual(rs.stops.harness_max, pol_n)
        self.assertFalse(os.path.exists(os.path.join(rs.mac_dir, "run.log")))

    def test_no_key_reads_it(self):
        with hs_no_override():
            p1 = self.w.plan("GateTest2 plan")
            rows = self.w.seed(p1)
        with hs_override(4):
            p2 = self.w.plan("GateTest2 plan", rows)
        self.assertEqual({c.cell: c.keys for c in p1.cells}, {c.cell: c.keys for c in p2.cells})
        self.assertEqual(p2.totals["due"], 0)


def hs_load_t2():
    loader = importlib.machinery.SourceFileLoader("t2_harness_stop_under_test", os.path.join(os.path.dirname(HERE), "t2"))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


class HarnessStopCli(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.t2 = hs_load_t2()

    def test_option_sets_the_env(self):
        with hs_no_override():
            self.t2.harness_stop_opt({"--harness-stop": "4"})
            self.assertEqual(os.environ[HS_ENV], "4")
        with hs_no_override():
            self.t2.harness_stop_opt({})
            self.assertEqual(os.environ[HS_ENV], "")
            with self.assertRaisesRegex(self.t2.Usage, "--harness-stop"):
                self.t2.harness_stop_opt({"--harness-stop": "0"})

    def test_a_bad_value_is_refused(self):
        with hs_no_override(), contextlib.redirect_stderr(io.StringIO()) as e:
            self.assertEqual(self.t2.dispatch(["SticTest2", "plan", "--harness-stop", "two"]), 2)
        self.assertIn("--harness-stop", e.getvalue())
        with hs_override("two"), contextlib.redirect_stderr(io.StringIO()) as e:
            self.assertEqual(self.t2.dispatch(["resume", "t2s-20261119T0100-abcd"]), 2)
        self.assertIn(HS_ENV, e.getvalue())


if __name__ == "__main__":
    unittest.main()
