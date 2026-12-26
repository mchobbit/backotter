"""A check that went (script audit issue 17): a HoltTest2 or ImgTest2 run that passes without a check
its cell's last PASS made is a HARNESS until the check is back, its harness or judge changed, or
needs-gone.json accepts it, as SticTest2's has been a FAIL since 2026-11-09 (test_stic.py,
test_report.py); and HoltTest's "note: harness:" lines reach the row and the report.  No host."""

import argparse
import json
import os
import re
import shutil
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))   # (test_plan.py says why)
sys.path.insert(0, T2)
sys.path.insert(0, HERE)

from t2lib import plan as planmod, report, rows_holt, run   # noqa: E402
import test_holt as TH          # noqa: E402
import test_img as TI           # noqa: E402

G = {"harness": "h", "judge": "j"}


def setUpModule():
    TI.setUpModule()


def tearDownModule():
    TI.tearDownModule()


def cell(name, groups=G, host="chopin"):
    return argparse.Namespace(cell=name, family=name.split(":")[0], status="due", rule="r", reasons=[], keys={host: "k"},
                              res={host: argparse.Namespace(groups=dict(groups))})


def passed(name, needs, groups=G, t="1", **kw):
    return dict({"cell": name, "kind": "run", "verdict": "PASS", "valid": True, "t": t,
                 "needs": {n: "PASS" for n in needs}, "groups": dict(groups)}, **kw)


class PrevNeeds(unittest.TestCase):
    def prev(self, name, rows, gone=None, groups=G):
        return run.prev_needs_of(cell(name, groups), "chopin", rows, gone)

    def test_what_is_never_asked_for_again(self):
        needs = ["boots", "other:source-prepared-by-keylink-a-sh", "other:source-rebooted-after-keylink-a-sh", "mdadm"]
        self.assertEqual(self.prev("holt:a", [passed("holt:a", needs)]), ["boots", "mdadm"])
        self.assertEqual(self.prev("img:netbsd", [passed("img:netbsd", ["boot:bios:tools", "panel"])]), ["boot:bios:tools"])
        lim = passed("holt:a", ["boots"])
        lim["needs"]["fstab"] = "LIMIT"
        self.assertEqual(self.prev("holt:a", [lim]), ["boots"])

    def test_only_at_its_harness_and_judge(self):
        rows = [passed("holt:a", ["boots"])]
        self.assertEqual(self.prev("holt:a", rows), ["boots"])
        for g in ("harness", "judge"):
            self.assertIsNone(self.prev("holt:a", rows, groups=dict(G, **{g: "edited"})))

    def test_a_run_by_hand_asks_for_nothing(self):
        """(HT_RESUME=1 makes checks of its own, for one.)"""
        farm = passed("holt:a", ["boots"], t="1", rule="holt:code")
        for rule in planmod.BY_HAND:
            hand = passed("holt:a", ["boots", "other:goes-on-by-opening"], t="2", rule=rule)
            self.assertEqual(self.prev("holt:a", [farm, hand]), ["boots"])
            self.assertIsNone(self.prev("holt:a", [hand]))
        self.assertEqual(self.prev("holt:a", [farm, passed("holt:a", ["boots", "new"], t="2", rule="failed")]), ["boots", "new"])

    def test_accepted(self):
        rows = [passed("holt:a+oneshot", ["boots", "fstab-swap", "mdadm"])]
        self.assertEqual(self.prev("holt:a+oneshot", rows, {"holt:a+oneshot": {"fstab-swap": "its swap went"}}), ["boots", "mdadm"])
        self.assertEqual(self.prev("holt:a+oneshot", rows, {"holt:*": {"mdadm": "why"}, "stic:*": {"boots": "why"}}),
                         ["boots", "fstab-swap"])
        self.assertEqual(self.prev("holt:a+oneshot", rows, {"holt:a": {"boots": "why"}}), ["boots", "fstab-swap", "mdadm"])

    def test_cells_json_names_them_for_stic_and_holt(self):
        tmp = tempfile.mkdtemp(prefix="t2-gone-")
        self.addCleanup(shutil.rmtree, tmp, True)
        os.makedirs(os.path.join(tmp, "testvm", "test2"))
        with open(os.path.join(tmp, run.NEEDS_GONE), "w", encoding="utf-8") as f:
            json.dump({"v": 1, "cells": {"holt:a": {"mdadm": "why"}}}, f)
        cells = [cell("holt:a"), cell("stic:a"), cell("gate:holt")]
        ctx = argparse.Namespace(checkout=tmp, classes={}, hosts=["chopin"], facts={"chopin": {}},
                                 ledger=[passed(c.cell, ["boots", "mdadm"]) for c in cells])
        word = argparse.Namespace(family="holt", word="HoltTest2", text="HoltTest2")
        rs = run.RunState("t2h-20261108T0500-abcd", word, None, ctx, mac_root=os.path.join(tmp, "mac"), log=None)
        got = [next(iter(rs.cells_doc(argparse.Namespace(cells=[c]), "chopin")["cells"].values())).get("prev_needs") for c in cells]
        self.assertEqual(got, [["boots"], ["boots", "mdadm"], None])

    def test_the_real_file(self):
        with open(os.path.join(TH.WT, run.NEEDS_GONE), encoding="utf-8") as f:
            doc = json.load(f)
        self.assertEqual(doc["v"], 1)
        for pat, needs in doc["cells"].items():
            self.assertRegex(pat, r"\A(stic|holt|img):[A-Za-z0-9_.*+-]+\Z")
            self.assertTrue(needs, pat)
            for n, why in needs.items():
                self.assertTrue(isinstance(why, str) and why.strip(), (pat, n))


class HandSettings(TH.RecordsMixin, unittest.TestCase):
    """rows_holt.DEBUG_ENV: such a run's row never counts."""

    def valid(self, **env):
        row = self.build(self.k("linux-pass", env=env), "debian13")
        self.assertEqual(row["valid"], "set for debugging or tests" not in (row["note"] or ""), row["note"])
        return row["valid"]

    def test_what_changes_a_runs_checks_makes_its_row_invalid(self):
        self.assertTrue(self.valid())
        for k, v in {"HT_RESUME": "1", "HT_POOLS": "rpool", "HT_SOURCE_PREP": "/x/prep.sh", "HT_GNOMEOS_D_NOSB": "1",
                     "HT_RESCUER_UEFI_IMG": "/x/rescuer-uefi.qcow2"}.items():
            self.assertFalse(self.valid(**{k: v}), k)
        # (empty: without ht1.sh's own, the README's "HT_SOURCE_PREP= runs none")
        self.assertEqual([self.valid(**{k: ""}) for k in ("HT_SOURCE_PREP", "HT_POOLS", "HT_RESUME")], [False, False, True])

    def test_every_setting_ht1_names_so_is_known(self):
        """ht1.sh's own list, "Settings that change what a run checks, or its rescuer"."""
        with open(os.path.join(TH.WT, "testvm", "holttest1d", "ht1.sh"), encoding="utf-8") as f:
            names = re.search(r'^dbg=""; for v in ((?:HT_[A-Z_]+ ?)+); do', f.read(), re.M).group(1).split()
        self.assertIn("HT_RESUME", names)
        known = set(rows_holt.DEBUG_ENV) | set(rows_holt.DEBUG_ENV_VALUES) | {"HT_REFORMAT"}     # (a rule of its own)
        self.assertEqual([n for n in names if n not in known], [])


class HoltRow(TH.RecordsMixin, unittest.TestCase):
    def go(self, prev, attempt=1, report_=None):
        k = self.k("linux-pass")
        if report_:
            with open(os.path.join(k, "report.txt"), "a", encoding="utf-8") as f:
                f.write(report_)
        doc = {"run": "t2h-20261108T0300-abcd", "word": "HoltTest2 debian13", "attempt": attempt, "copy": {},
               "cells": {"debian13": {"cell": "holt:debian13", "rule": "holt:code", "reasons": [], "planned_key": None,
                                      "attempt": attempt, "rerun_of": None, "flake": None, "limits_classed": [],
                                      "prev_needs": prev}}}
        p = os.path.join(self.tmp, "cells.json")
        TH.jdump(doc, p)
        os.environ["T2_CELLS"], os.environ["T2_RUN"] = p, doc["run"]
        self.addCleanup(os.environ.pop, "T2_CELLS", None)
        self.addCleanup(os.environ.pop, "T2_RUN", None)
        row = self.build(k, "debian13", run=doc["run"])
        self.complete_ok(row)
        return row

    def test_a_check_its_last_pass_made(self):
        good = self.go(None)
        self.assertEqual((good["verdict"], good["class"]), ("PASS", "pass"))
        had = sorted(good["needs"])
        same = self.go(had)
        self.assertEqual((same["verdict"], same["needs"]), ("PASS", good["needs"]))
        self.assertNotIn("needs_gone", same["extra"])
        row = self.go(had + ["zbm-second-be", "other:the-old-be-boots"])
        self.assertEqual((row["verdict"], row["class"], row["needs"]["harness"]), ("HARNESS", "harness", "FAIL"))
        self.assertEqual(row["extra"]["needs_gone"], ["other:the-old-be-boots", "zbm-second-be"])
        self.assertIn("no verdict for checks its last PASS made: other:the-old-be-boots, zbm-second-be", row["note"])

    def test_a_rerun_that_passed_after_a_fail_stays_flaky(self):
        row = self.go(["zbm-second-be"], attempt=2)
        self.assertEqual((row["verdict"], row["class"]), ("FLAKY-FAIL", "fail"))

    def test_what_the_driver_couldnt_check(self):
        said = "the source's oldest inactive boot environment omnios isn't a baseline: no SSH (logs/source-be-serial.log)"
        row = self.go(None, report_=f"note: harness: {said}\nnote: the source boots its oldest\n")
        self.assertEqual((row["verdict"], row["extra"]["harness_notes"]), ("PASS", [said]))
        self.assertNotIn("harness_notes", self.go(None)["extra"])


class ImgRow(unittest.TestCase):
    def run_cell(self, needs, gone=None):
        flow = TI.Flow("go")        # (its runner over one image; its own tests run in test_img.py)
        flow.setUp()
        self.addCleanup(flow.doCleanups)
        pc = TI.PC("img:netbsd")
        pc.res = {"chopin": argparse.Namespace(groups=dict(G))}
        last = dict(TI.passrow(TI.manifest(), cell="img:netbsd"), groups=dict(G), needs={n: "PASS" for n in needs})
        io = TI.IO({1: TI.passing()}, TI.manifest())
        with mock.patch.object(TI.RS, "needs_gone", gone or {}, create=True):
            res = flow.go([pc], io, rows=[last])
        self.assertEqual(len(io.rows), 1, "a check that went is no FAIL to run again")
        return io.rows[0], res

    def test_a_check_its_last_pass_made(self):
        row, res = self.run_cell(["boot:bios:tools", "boot:uefi:tools", "panel"])
        self.assertEqual((row["verdict"], res["exit"]), ("PASS", 0))
        row, res = self.run_cell(["boot:bios:tools", "boot:bios:rescue-gui", "panel"])
        self.assertEqual((row["verdict"], row["class"], res["exit"]), ("HARNESS", "harness", 1))
        self.assertEqual(row["extra"]["needs_gone"], ["boot:bios:rescue-gui"])
        self.assertIn("no verdict for checks its last PASS made: boot:bios:rescue-gui", row["note"])
        row, _ = self.run_cell(["boot:bios:tools", "boot:bios:rescue-gui"], {"img:*": {"boot:bios:rescue-gui": "why"}})
        self.assertEqual(row["verdict"], "PASS")


class ImgTwice(unittest.TestCase):
    def test_a_check_made_twice_keeps_its_fail(self):
        """A mode of two boots that makes a check in both: the second's ok doesn't hide the first's
        FAIL, which the verdict goes by (script audit issue 9)."""
        for order in (("FAIL", "ok"), ("ok", "FAIL"), ("FAIL", "FAIL")):
            out = "".join(f"  {v:<4} menu  boot {i}\n" for i, v in enumerate(order))
            needs, fails = TI.img.boot_needs(("bios",), {"boot-bios.out": out + "  ok   serial  x\n", "boot-bios.rc": "1\n"})
            self.assertEqual(needs, {"boot:bios:menu": "FAIL", "boot:bios:serial": "PASS"}, order)
            self.assertEqual(len(fails), order.count("FAIL"), order)


class Report(unittest.TestCase):
    def test_the_report_names_the_checks_not_made(self):
        r = "t2h-20261108T0300-abcd"
        led = [{"id": "a", "run": r, "kind": "run", "cell": "holt:void-zbm", "host": "chopin",
                "extra": {"needs_gone": ["zbm-second-be"]}},
               {"id": "b", "run": r, "kind": "run", "cell": "holt:oi2610", "host": "cage", "extra": {"harness_notes": ["no SSH"]}},
               {"id": "c", "run": "t2h-20261107T0300-abcd", "kind": "run", "cell": "holt:x", "host": "cage",
                "extra": {"harness_notes": ["another run's"]}}]
        rr = {"run": r, "family": "holt", "cells": [{"cell": x["cell"], "rows": [x["id"]]} for x in led]}
        self.assertEqual(report.check_notes(rr, led), [
            "holt:void-zbm on chopin: no verdict for zbm-second-be, which its last PASS had: no PASS until it is back, "
            "its check or judge changed, or needs-gone.json accepts it",
            "holt:oi2610 on cage: a check not made: no SSH"])
        text = report.render_report(rr, None, led, {}, 1.8e9)
        self.assertIn("note: holt:oi2610 on cage: a check not made: no SSH\n", text)


if __name__ == "__main__":
    unittest.main()
