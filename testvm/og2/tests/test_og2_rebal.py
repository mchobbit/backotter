"""§8.5's per-cycle rebalance as og2 dispatch and og2 grind use it (og2lib/rebal.py): the earlier
cycles of a launch, their new SIGs per budget item, the budgets a cycle starts from, and the
--dry plan.  No host."""

import json
import os
import unittest

import og2test  # noqa: F401  (the import path)
from og2lib import budgets as B, jobs as J, rebal as RB, write_json


def target_of(item, i=0):
    return J.CATALOG[item][i]["target"]


class Rebal(og2test.Og2Case):
    def cycle(self, run, new, own_jobs=()):
        """RUN's dir with dedup's new-sigs.json: NEW {item: n new SIGs} (keyed SOURCE/TARGET)."""
        d = os.path.join(self.root, "runs", run)
        os.makedirs(d, exist_ok=True)
        ns = {}
        for item, n in new.items():
            ns[f"{B.source_of(item)}/{target_of(item)}"] = [f"{run}-{item}-{i}" for i in range(n)]
        write_json(os.path.join(d, "new-sigs.json"), ns)
        with open(os.path.join(d, "results.jsonl"), "w") as f:
            for j in own_jobs:
                f.write(json.dumps({"host": "cage", "job": j, "result": {}}) + "\n")
        return d

    def test_earlier_runs_are_the_launchs_by_name(self):
        for n in ("og2-L-c1", "og2-L-c2", "og2-L-c3", "og2-L-c10", "og2-L-freeze", "og2-M-c1"):
            os.makedirs(os.path.join(self.root, "runs", n))
        self.assertEqual(RB.earlier_runs("og2-L-c4"), [(1, "og2-L-c1"), (2, "og2-L-c2"), (3, "og2-L-c3")])
        self.assertEqual(RB.earlier_runs("og2-L-freeze"), [])
        self.assertEqual(RB.earlier_runs("og2-M-c1"), [])

    def test_new_by_item_splits_a_source_by_its_items(self):
        d = self.cycle("og2-L-c1", {})
        write_json(os.path.join(d, "new-sigs.json"), {
            f"S2/{target_of('S2')}": ["a", "b"], f"S2/{target_of('S2bb')}": ["c"],
            f"S4/{target_of('S4bbb')}": ["d"], "S1/holt/some_new_target": ["e", "e"],
            "S2/a.target.the.catalog.lacks": ["f"]})
        with open(os.path.join(d, "results.jsonl"), "w") as f:
            f.write(json.dumps({"job": {"item": "S2bb", "source": "S2", "target": "a.target.the.catalog.lacks"}}) + "\n")
        self.assertEqual(RB.new_by_item("og2-L-c1"), {"S2": 2, "S2bb": 2, "S4bbb": 1, "S1": 1})
        self.assertIsNone(RB.new_by_item("og2-L-c9"), "no dedup: not a counted cycle")

    def test_three_idle_cycles_give_half_to_the_most_new(self):
        base = B.base()
        for c in (1, 2, 3):
            self.cycle(f"og2-L-c{c}", {"S1": c, "S5": 1 if c == 1 else 0})
        info = RB.plan("og2-L-c4", base)
        self.assertEqual(info["runs"], ["og2-L-c1", "og2-L-c2", "og2-L-c3"])
        self.assertEqual(info["history"]["S1"], [1, 2, 3])
        moves = {g: (r, h) for g, r, h in info["moves"]}
        self.assertEqual(moves["S6"], ("S1", 5.0))
        self.assertEqual(moves["S3bb"], ("S1", 5.0))          # [bb] gives
        self.assertNotIn("S5", moves)                          # a new SIG within 3 cycles
        self.assertNotIn("RMvm", moves)                        # never gives
        self.assertAlmostEqual(sum(info["budgets"].values()), 144.0, places=6)
        # recorded: the next cycle starts from them, and the floor (25 % of the base) holds
        RB.record("og2-L-c4", info)
        self.cycle("og2-L-c4", {"S1": 1})
        info5 = RB.plan("og2-L-c5", base)
        self.assertEqual(info5["from"], "og2-L-c4")
        self.assertEqual(info5["budgets"]["S6"], 2.5)          # 5 -> 2.5 = 25 % of 10, not below
        RB.record("og2-L-c5", info5)
        self.cycle("og2-L-c5", {"S1": 1})
        info6 = RB.plan("og2-L-c6", base)
        self.assertEqual(info6["budgets"]["S6"], 2.5)
        self.assertNotIn("S6", [g for g, _, _ in info6["moves"]])

    def test_first_cycles_off_and_other_runs_keep_their_budgets(self):
        base = {"S1": 52.0, "S6": 10.0}
        self.assertEqual(RB.plan("og2-L-c1", base)["budgets"], base)
        self.cycle("og2-L-c1", {"S1": 3})
        self.cycle("og2-L-c2", {"S1": 3})
        self.assertEqual(RB.plan("og2-L-c3", base)["moves"], [], "under 3 cycles")
        self.cycle("og2-L-c3", {"S1": 3})
        self.assertTrue(RB.plan("og2-L-c4", base)["moves"])
        off = RB.plan("og2-L-c4", base, enabled=False)
        self.assertEqual((off["budgets"], off["moves"]), (base, []))
        self.assertEqual(RB.plan("og2-L-freeze", {"RMvm": 8.0})["budgets"], {"RMvm": 8.0})
        # only the items ground take part: S1 alone has no one to give
        self.assertEqual(RB.plan("og2-L-c4", {"S1": 52.0})["moves"], [])

    def test_dry_plan_shows_it_and_writes_nothing(self):
        for c in (1, 2, 3):
            self.cycle(f"og2-L-c{c}", {"S1": 2})
        before = sorted(os.listdir(os.path.join(self.root, "runs")))
        argv = ["dispatch", "4", "--dry", "--json", "--net", "idle", "--run", "og2-L-c4",
                "--start", "2026-12-15T14:00:00Z"]
        rc, out, err = og2test.run_cli(argv)
        self.assertEqual(rc, 0, err)
        d = json.loads(out)
        self.assertTrue(d["rebalance"]["enabled"])
        self.assertEqual(d["rebalance"]["runs"], ["og2-L-c1", "og2-L-c2", "og2-L-c3"])
        self.assertTrue(all(r == "S1" for _, r, _ in d["rebalance"]["moves"]))
        self.assertGreater(d["states"]["idle"]["items"]["S1"]["budget"], 52.0)
        self.assertEqual(d["states"]["idle"]["items"]["S6"]["budget"], 5.0)
        rc, out, err = og2test.run_cli(argv + ["--no-rebalance"])
        d = json.loads(out)
        self.assertEqual((d["rebalance"]["moves"], d["states"]["idle"]["items"]["S1"]["budget"]), ([], 52.0))
        self.assertEqual(sorted(os.listdir(os.path.join(self.root, "runs"))), before, "a dry run writes nothing")
        self.assertFalse(os.path.exists(os.path.join(self.root, "runs", "og2-L-c4")))
        rc, out, err = og2test.run_cli([a for a in argv if a != "--json"])      # the text plan says it
        self.assertEqual(rc, 0, err)
        self.assertIn("og2: rebalance over 3 earlier cycle(s)", out + err)
        self.assertIn("S6 gives 5 slot-hours to S1", out + err)

    def test_live_dispatch_records_the_budgets_it_used(self):
        from unittest import mock
        for c in (1, 2, 3):
            self.cycle(f"og2-L-c{c}", {"S1": 2})
        seen = {}

        class FakeDispatcher:
            def __init__(self, planner, *a, **k):
                seen["left"] = dict(planner.left)

            def run_loop(self):
                return 0
        with mock.patch("og2lib.dispatch.Dispatcher", FakeDispatcher), \
                mock.patch("og2lib.wt.refuse_leaks", lambda *a, **k: None), \
                mock.patch("og2lib.remote.Remote", lambda *a, **k: object()):
            rc, out, err = og2test.run_cli(["dispatch", "4", "--no-sync", "--run", "og2-L-c4", "--wall", "10h"])
        self.assertEqual(rc, 0, err)
        with open(os.path.join(self.root, "runs", "og2-L-c4", RB.FILE)) as f:
            doc = json.load(f)
        self.assertEqual(doc["budgets"]["S6"], 5.0)
        self.assertEqual(doc["budgets"]["S1"], seen["left"]["S1"])          # a 10 h window: scaled 1:1
        self.assertIn("og2: rebalance: S6 gives 5 slot-hours to S1", out + err)


if __name__ == "__main__":
    unittest.main()
