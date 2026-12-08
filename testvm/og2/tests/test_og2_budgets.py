"""Budgets, rebalance, cutoff and wall math (ottergrind2.md §8.4, §8.5), and the job classes (§8.5
"Reservations", §4.1's targets)."""

import json
import os
import unittest

import og2test  # noqa: F401  (the import path)
from og2lib import Og2Error, budgets as B, jobs as J, parse_utc


class Budgets(unittest.TestCase):
    def test_base_is_the_plan(self):
        b = B.base()
        self.assertEqual(sum(b.values()), 144)
        self.assertEqual(sum(v for k, v in b.items() if B.is_bb(k)), 26)     # [bb] 26 (18 %)
        per = {}
        for k, v in b.items():
            per[B.source_of(k)] = per.get(B.source_of(k), 0) + v
        self.assertEqual(per, {"S1": 52, "S2": 18, "S3": 10, "S4": 26, "S5": 14, "S6": 10, "RM": 14})
        self.assertEqual(b["RMvm"], 4)

    def test_check_refuses_unknown_and_negative(self):
        with self.assertRaises(Og2Error):
            B.check({"S9": 1})
        with self.assertRaises(Og2Error):
            B.check({"S1": -1})

    def test_scaled(self):
        self.assertEqual(B.scaled({"S1": 52}, 72)["S1"], 26)

    def test_rebalance_gives_half_to_the_most_new(self):
        cur = B.base()
        hist = {k: [0, 0, 0] for k in cur}
        hist["S1"] = [0, 1, 4]
        hist["S5"] = [0, 0, 2]
        new, moves = B.rebalance(cur, hist)
        givers = {g for g, r, _ in moves}
        self.assertTrue(all(r == "S1" for _, r, _ in moves))
        self.assertNotIn("RMvm", givers)               # the VM replay sub-budget never gives
        self.assertNotIn("S5", givers)                 # it found something within 3 cycles
        self.assertEqual(new["S2"], 6.0)                # half of 12
        self.assertEqual(new["S3bb"], 5.0)              # [bb] gives
        self.assertAlmostEqual(sum(new.values()), 144.0, places=6)

    def test_rebalance_floor_and_bb_never_receives(self):
        base = B.base()
        cur = dict(base, S6=3.0)                        # already given: 25 % of 10 is the floor
        hist = {k: [0, 0, 0] for k in cur}
        hist["S3bb"] = [5, 5, 5]                        # [bb] only gives: no receiver from it
        new, moves = B.rebalance(cur, hist)
        self.assertEqual(moves, [])
        hist["S2"] = [0, 0, 1]
        new, moves = B.rebalance(cur, hist)
        self.assertEqual(new["S6"], 2.5)                # down to 25 % of 10, not half of 3
        self.assertFalse(any(r in ("S3bb", "RM", "RMvm") for _, r, _ in moves))

    def test_rebalance_needs_three_cycles(self):
        cur = B.base()
        hist = {k: [0, 0] for k in cur}
        hist["S1"] = [0, 3]
        self.assertEqual(B.rebalance(cur, hist)[1], [])


class CutoffGolden(unittest.TestCase):
    """The golden values ottergrind2.js shares (tests/golden/cutoff.json)."""

    def setUp(self):
        with open(os.path.join(og2test.GOLDEN, "cutoff.json")) as f:
            self.g = json.load(f)

    def test_example(self):
        g = self.g
        rb = parse_utc(g["report_by"])
        self.assertEqual(B.cutoff(rb), parse_utc(g["cutoff"]))
        self.assertEqual(B.hard_stop(rb), parse_utc(g["hard_stop"]))
        h, n = B.cycles(parse_utc(g["launch"]), rb, g["cycle_hours"])
        self.assertEqual((h, n), (g["grind_hours"], g["cycles"]))
        self.assertEqual(B.slot_hours(n, g["slot_hours_per_cycle"]), g["slot_hours"])

    def test_walls(self):
        cut = parse_utc(self.g["cutoff"])
        for w in self.g["walls"]:
            self.assertEqual(B.job_wall(parse_utc(w["now"]), w["share_left_h"], w["slots"], cut), w["wall_s"], w)


class Jobs(unittest.TestCase):
    def test_reservations(self):
        self.assertEqual(J.CLASSES["fuzz"][:3], (0.5, 2.5, 1))
        self.assertEqual(J.CLASSES["prop"][:3], (3.0, 2.0, 1))
        self.assertEqual(J.CLASSES["fault"][:3], (3.0, 2.0, 1))
        self.assertEqual(J.CLASSES["mutants"][:3], (3.0, 3.0, 2))
        self.assertEqual(J.CLASSES["guest"][:4], (2.0, 4.5, 2, True))
        self.assertEqual(J.CLASSES["faultguest"][:5], (5.0, 3.0, 2, True, True))
        self.assertEqual(J.CLASSES["rescuer"][:5], (2.0, 4.0, 2, True, True))
        self.assertEqual(set(J.GRIND_CLASSES), {"fuzz", "prop", "guest", "fault", "faultguest", "rescuer", "layout",
                                                "san", "mutants", "minimize", "replay", "build"})

    def test_catalog(self):
        s1 = [u["target"] for u in J.CATALOG["S1"]]
        self.assertEqual(sum(t.startswith("holt.") for t in s1), 20)
        self.assertEqual(sum(t.startswith("rescue.") for t in s1), 5)
        self.assertEqual(set(J.CATALOG), set(B.ITEMS))
        for k, us in J.CATALOG.items():
            self.assertTrue(us, k)
            if B.is_bb(k):
                self.assertTrue(all("bb" in u["tags"] for u in us), k)

    def test_make_and_validate(self):
        u = J.CATALOG["S1"][0]
        j = J.make_job("og2-20261215-c1", 1, "S1", "S1", u, 7, "copland", 3600, tools={"restic": "/x/restic-bko"})
        self.assertEqual(J.validate(j), [])
        self.assertEqual(j["job"], "fuzz-holt.json-007")
        self.assertEqual(j["wear_tag"], "og2:og2-20261215-c1:fuzz-holt.json-007")
        self.assertEqual(j["reserve"], [0.5, 2.5])
        bad = dict(j, tools={"restic": "restic-bko"}, wall_s=4000, wear_tag="x")
        errs = " ".join(J.validate(bad))
        self.assertIn("tools", errs)
        self.assertIn("wall_s", errs)
        self.assertIn("wear_tag", errs)
        with self.assertRaises(Og2Error):
            J.make_job("og2 bad", 1, "S1", "S1", u, 1, "copland", 60)


if __name__ == "__main__":
    unittest.main()
