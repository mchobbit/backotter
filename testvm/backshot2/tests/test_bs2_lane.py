"""Unit tests for a case whose inode tables on LUKS take it over its host's RAM disk
(bs2a-20261216-0535: deepin25's D 26 fits chopin's 29 GiB, so the plan said RAM, but a
case with 5-6 GiB of tables asked cmp-run.sh --reserve-ssd 32 6 there, bs2-host
over_ram(), and with 62 GiB free under cmp-run.sh's 80 GiB floor it waited 2h20m).
The plan's SSD lane now takes the case's own reservation (room.py most(), bs2 lane_gib()),
so the space preflight refuses such a host.  Nothing here reaches a host:

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import contextlib
import io
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))
from test_bs2_hosts import load_bs2, load_host  # noqa: E402
from bs2lib import case as C, generate as G, room as RM, sources as SRC, space as SP  # noqa: E402

B = load_bs2()
GiB = SP.GiB
BIG = (29.0, 23.2)   # chopin's cmp-run.sh --ceiling


class Most(unittest.TestCase):
    def test_draws(self):
        self.assertEqual(RM.draws(0), 0)
        self.assertEqual(RM.draws(2), 80, "bs2-host enqueue: N * 40 seeds at most")
        self.assertEqual(RM.draws(100), RM.GROW_SAMPLE)

    def test_most_adds_a_gib_a_part_gib_of_tables(self):
        with mock.patch.object(RM, "need", lambda s, path=None: (26, 6)), \
                mock.patch.object(RM, "growth", lambda s, t1=0, t2=0: int(5.4 * GiB)):
            self.assertEqual(RM.most("deepin25", 80, 40), 32)
        with mock.patch.object(RM, "need", lambda s, path=None: (26, 6)), \
                mock.patch.object(RM, "growth", lambda s, t1=0, t2=0: 0):
            self.assertEqual(RM.most("deepin25"), 26)

    def test_growable(self):
        self.assertTrue(RM.growable(SRC.dump("deepin25")), "ext4 on LUKS")
        self.assertFalse(RM.growable(SRC.dump("debian12")))

    def test_no_crypt_no_draws(self):
        """A source with no ext filesystem on dm-crypt: no case is generated (no cost)."""
        RM._GROWTH.pop(("debian12", 7, 3), None)
        with mock.patch.object(G, "generate", side_effect=AssertionError("generated")):
            self.assertEqual(RM.growth("debian12", 7, 3), 0)

    def test_an_error_is_none_on_stderr(self):
        RM._GROWTH.pop(("deepin25", 3, 0), None)
        err = io.StringIO()
        with mock.patch.object(G, "generate", side_effect=RuntimeError("boom")), contextlib.redirect_stderr(err):
            self.assertEqual(RM.growth("deepin25", 3, 0), 0)
        RM._GROWTH.pop(("deepin25", 3, 0), None)
        self.assertIn("boom", err.getvalue())


class AgreesWithTheHost(unittest.TestCase):
    """The plan's figure is what bs2-host reserve asks for the largest of the cases its lead
    can draw (the same seeds, the corpus dump standing for the host's src.json)."""

    def test_most_is_the_largest_case_disk(self):
        H = load_host()
        d = SRC.dump("deepin25")
        tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, tmp)
        n = 2
        disks, where = [], {}
        with mock.patch.object(H, "source_dump", lambda src: d), mock.patch.object(H, "ceiling", lambda: BIG), \
                mock.patch.object(H, "disk_ok", lambda: True), mock.patch.object(H, "ssd_reserve", lambda: "--reserve-ssd"), \
                mock.patch.object(H, "repo_shared", lambda path, tier=None: None), \
                mock.patch.object(RM, "SLIM_SIZES", os.devnull):
            H._GROWTH.clear()
            for seed in range(RM.SHARE_FROM, RM.SHARE_FROM + RM.draws(n)):
                c = G.generate("deepin25", None, d, seed, caps={})
                p = os.path.join(tmp, f"{seed}.case")
                C.write(p, dict(c, name=C.name_of(c)))
                disks.append(H.case_disk(p, "2", ssd=True))
                where[seed] = H.reserve_words(p, "2", "3", 1)
            H._GROWTH.clear()
            most = RM.most("deepin25", RM.draws(n), 0)
        self.assertEqual(most, max(disks))
        over = [w for w, s in where.values() if s == "ssd"]
        if most > BIG[0]:
            self.assertTrue(over, "the largest goes to the SSD on chopin")
            self.assertIn(["--reserve-ssd", str(most), "6"], over)
        else:
            self.assertFalse(over)


class Lane(unittest.TestCase):
    """bs2's SSD lane on a host: its largest case as bs2-host reserve asks it."""

    def setUp(self):
        self.calls = []

        def most(s, t1=RM.GROW_SAMPLE, t2=0, path=None):
            self.calls.append((s, t1, t2))
            return {"deepin25": 32, "vanilla3": 33}.get(s, RM.need(s)[0])
        for p in (mock.patch.object(RM, "most", most), mock.patch.dict(B.CEILINGS, {"chopin": BIG}, clear=True),
                  mock.patch.dict(B.SCRATCH, {("chopin", "deepin25"): RM.RAM}, clear=True),
                  mock.patch.dict(B.SHARED_ONLY, {}, clear=True)):
            p.start()
            self.addCleanup(p.stop)
        self.can = {"deepin25": ["chopin"]}
        self.lead = {"deepin25": "chopin"}
        self.parts = {"chopin": [("deepin25", 1, 0), ("deepin25", 1, 1), ("deepin25", 2, 0)]}
        facts = {"deepin25": {"prep_ok": True, "tools_fresh": True, "tools_bytes": 5 * GiB, "prep_bytes": 20 * GiB}}
        self.rooms = {"chopin": {"free": 62 * GiB, "sources": facts}}

    def test_the_failed_run_is_refused(self):
        """bs2a-20261216-0535's: deepin25 2 --tier2 1 on chopin, 62 GiB free."""
        self.assertTrue(B.disk_ok("chopin"))
        n, free, why = B.space_of(["deepin25"], self.can, self.lead, self.parts, self.rooms, 30)["chopin"]
        self.assertEqual(n.ssd, 32 * GiB)
        self.assertIn(("deepin25", 80, 40), self.calls, "the seeds its lead may try: 2 and 1 cases, 40 a case")
        self.assertIn("has 62 GiB free", why)
        self.assertIn("+ 80 GiB margin", why, "cmp-run.sh's floor, not the 30 GiB margin")
        self.assertIn("deepin25's largest case", why)
        self.assertIn("over its RAM disk's 29 GiB", why)
        out = io.StringIO()
        with mock.patch.object(B, "rooms_of", lambda so: self.rooms), contextlib.redirect_stdout(out):
            with self.assertRaises(SystemExit) as e:
                B.space_check(["deepin25"], 2, self.can, self.lead, self.parts)
        self.assertIn("chopin: needs ~", str(e.exception))
        self.assertIn("SSD lane 32 (deepin25's largest case", out.getvalue())

    def test_room_enough_runs(self):
        self.rooms["chopin"]["free"] = 200 * GiB
        _, _, why = B.space_of(["deepin25"], self.can, self.lead, self.parts, self.rooms, 30)["chopin"]
        self.assertIsNone(why)

    def test_every_case_fits_the_ram_disk(self):
        with mock.patch.dict(B.CEILINGS, {"chopin": (40.0, 23.2)}):
            n, _, why = B.space_of(["deepin25"], self.can, self.lead, self.parts, self.rooms, 30)["chopin"]
        self.assertEqual(n.ssd, 0)
        self.assertIsNone(why, "62 GiB free: the 30 GiB margin alone")

    def test_a_host_without_ssd_cases_clamps_in_ram(self):
        """bs2-host over_ram() is false there: the case is clamped to the ceiling in the RAM disk."""
        with mock.patch.object(B, "disk_ok", lambda h: False):
            self.assertEqual(B.lane_gib("chopin", "deepin25", B.counts_of(self.parts)), 0)

    def test_unknown_ceiling_no_lane(self):
        B.CEILINGS.clear()
        self.assertEqual(B.lane_gib("chopin", "deepin25", B.counts_of(self.parts)), 0)

    def test_an_ssd_source_reserves_its_largest_case(self):
        B.SCRATCH[("chopin", "vanilla3")] = RM.SSD
        lane, by = B.ssd_peak("chopin", [("vanilla3", 1, 0)])
        self.assertEqual((lane, by), (33 * GiB, "vanilla3"))
        self.assertIn(("vanilla3", 40, 0), self.calls)

    def test_counts_over_every_host(self):
        parts = {"chopin": [("deepin25", 1, 0)], "cinqcent": [("deepin25", 1, 1), ("deepin25", 2, 0)]}
        self.assertEqual(B.counts_of(parts), {("deepin25", 1): 2, ("deepin25", 2): 1})

    def test_plan_words_say_it(self):
        self.assertEqual(B.scratch_words("deepin25", ["chopin"], B.counts_of(self.parts)),
                         "RAM, its largest SSD on chopin")
        self.assertEqual(B.scratch_words("deepin25", ["chopin"]), "RAM")


if __name__ == "__main__":
    unittest.main()
