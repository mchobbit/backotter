"""S5's plants proven locally on the real planner (OG2_CARGO=1: it builds holt's bs2_plan test binary,
release and offline, in six overlaid copies of the checkout: several minutes each).  No root, no
host: tier 0's plan and og2's plan-text checks only (§10's S5 rows; the dry runs and tier 1 wait for
Bigfoot).  Each copy: OG2_LOCAL/s5-copy-NAME (overlay/apply.sh --from, never the checkout)."""

import os
import random
import shutil
import subprocess
import unittest

import og2test
from og2lib import layouts as L, local as LC, plansh as PSH

PLANTS = ("s5-unaligned-start", "s5-ext4-b-dropped", "s5-fit-under-1mib", "s5-label-exec", "s5-label-changed")


@unittest.skipUnless(os.environ.get("OG2_CARGO") == "1", "OG2_CARGO=1: real cargo builds on plant copies")
class PlantsOnTheRealPlanner(unittest.TestCase):
    built = {}

    @classmethod
    def planner(cls, plant):
        if plant in cls.built:
            return cls.built[plant]
        base = LC.local_dir()
        dest = os.path.join(base, f"s5-copy-{plant or 'clean'}")
        shutil.rmtree(dest, ignore_errors=True)
        os.makedirs(base, exist_ok=True)
        argv = ["sh", os.path.join(og2test.OG2_DIR, "overlay", "apply.sh"), "--from", og2test.REPO, dest]
        if plant:
            argv += ["--plant", plant]
        subprocess.run(argv, check=True, capture_output=True)
        cls.built[plant] = L.planner_bin(dest, LC.Runner(), base)
        return cls.built[plant]

    @classmethod
    def tearDownClass(cls):
        for plant in list(cls.built):           # each copy 1.5 GiB, its bs2_plan target dir 86 MiB
            dest = os.path.join(LC.local_dir(), f"s5-copy-{plant or 'clean'}")
            shutil.rmtree(os.path.join(LC.local_dir(), f"bs2plan-{LC.key_of(dest)}"), ignore_errors=True)
            shutil.rmtree(dest, ignore_errors=True)
        cls.built.clear()

    def setUp(self):
        os.environ.pop("OG2_BS2_PLANNER", None)
        self.b = L.bs2()
        self.alp = self.b.sources.dump("alpine324")
        self.work = os.path.join(LC.local_dir(), "s5-work")

    def judge(self, plant, target, cases, dump=None):
        prep, bad = L.prepare(self.b, cases, {"alpine324": dump or self.alp})
        self.assertEqual(bad, [])
        r = L.judge_all(self.b, target, prep, self.work, self.planner(plant), LC.Runner())
        shutil.rmtree(self.work, ignore_errors=True)
        return [r[n][:2] for n, *_ in prep]

    def aligned(self):
        e = self.b.edits.build(self.alp, "align", {"disk": "vda", "partition": 3, "sectors": 8})
        return L.og2_case({"source": "alpine324", "seed": 1, "edits": [e], "load_options": []}, "layout.tier0")

    def ext_bs(self):
        e = self.b.edits.build(self.alp, "ext4_geometry", {"fs": "vda1", "block_size": 1024})
        return L.og2_case({"source": "alpine324", "seed": 2, "edits": [e], "load_options": []}, "layout.tier0")

    def nofits(self, n=12):
        out = []
        for seed in range(200):
            got = L.BREAKS["nofit"].draw(random.Random(seed), self.b, self.alp, L.base_case("alpine324", None, seed))
            if got and got[1]["variant"] == "under-1mib":
                out.append(L.og2_case(got[0], "layout.outside-rules", [got[1]]))
            if len(out) >= n:
                break
        return out

    def names(self):
        """A name break (ext label of vda1, xfs label of vda3) of every variant: accepted (2026-12-20)."""
        out = []
        for dev in ("vda1", "vda3"):
            for v in L.Name.variants:
                out.append(L.og2_case(L.base_case("alpine324", None, 1), "layout.outside-rules",
                                      [{"op": "name", "variant": v, "where": "label", "dev": dev,
                                        "value": f"og2{L.Name.PIECES[v]}x"}]))
        return out

    def test_clean_head(self):
        self.assertEqual(self.judge(None, "layout.tier0", [self.aligned(), self.ext_bs()]),
                         [("PASS", None), ("PASS", None)])
        self.assertEqual({v for v, _ in self.judge(None, "layout.outside-rules", self.nofits())}, {"PASS"})
        cases = [L.draw_case(self.b, "layout.tier0", "alpine324", None, self.alp, s) for s in range(150)]
        got = self.judge(None, "layout.tier0", cases)
        self.assertEqual([x for x in got if x[0] != "PASS"], [])
        if PSH.find_bash():
            got = self.judge(None, "layout.outside-rules", self.names())
            self.assertFalse([x for x in got if x[1] and x[1].startswith("label-exec:")], got)

    def test_unaligned_start_plant(self):
        self.assertEqual(self.judge("s5-unaligned-start", "layout.tier0", [self.aligned()]),
                         [("FINDING", "plan-start")])

    def test_ext4_b_dropped_plant_at_tier0(self):
        self.assertEqual(self.judge("s5-ext4-b-dropped", "layout.tier0", [self.ext_bs()]),
                         [("FINDING", "plan-ext-bs")])

    def test_fit_under_1mib_plant(self):
        got = self.judge("s5-fit-under-1mib", "layout.outside-rules", self.nofits())
        self.assertIn(("FINDING", "accepted:nofit:under-1mib"), got)

    @unittest.skipUnless(PSH.find_bash(), "no bash 4 or newer here")
    def test_label_exec_plant(self):
        got = self.judge("s5-label-exec", "layout.outside-rules", self.names())
        self.assertIn(("FINDING", "label-exec:cmdsub"), got)

    @unittest.skipUnless(PSH.find_bash(), "no bash 4 or newer here")
    def test_label_changed_plant(self):
        got = self.judge("s5-label-changed", "layout.outside-rules", self.names())
        self.assertIn(("FINDING", "label-changed:squote"), got)
