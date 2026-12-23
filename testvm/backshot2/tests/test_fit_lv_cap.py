"""load's --fit-largest caps the LV a shrink falls on at PCT of the LV's
own extents, not only the partition's (holt/src/load/fit.rs FitOverPct):
fitcalc.pct_needed takes it (GENERATOR 10; rocky10-lvm-5736d0f794b5dc46
drew 3 for a 3.03% LV shrink and load refused it)."""

import unittest

import corpus_cases as K
from bs2lib import dumpx, edits as E, fitcalc


class TestFitLvCap(unittest.TestCase):
    def test_rocky_lv_cap(self):
        d = K.dump("rocky10-lvm")
        dk = dumpx.disk(d)
        targets = {dk["name"]: dk["size_bytes"] - 433814528}
        need = fitcalc.pct_needed(d, targets)
        self.assertIsNotNone(need)
        p = fitcalc.plan(d, targets, need)
        self.assertEqual(p["problems"], [])
        vg = next(iter(p["vgs"].values()))
        self.assertGreater(vg["need_extents"], 0)
        # The LV's share is what decides here: the partition alone would take less.
        part = max(dd["amount"] * -100 // dd["bytes"] + 1 for dd in p["disks"].values() if dd["amount"] < 0)
        self.assertLess(part, need)
        below = fitcalc.plan(d, targets, need - 1)["problems"]
        self.assertTrue(any("LV" in x and "load refuses" in x for x in below), below)


if __name__ == "__main__":
    unittest.main()
