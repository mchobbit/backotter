"""The families of systems other than Linux (A4-A6, 2026-12-17): the BSDs, illumos,
Haiku and Redox (bs2lib/families/_other.py and one module each): what each may draw,
their own rules, grow_only, tier 0 "plan" and their tier 1 drivers (ht1-bsd.sh's case mode,
Redox's bs2-offline.sh: 2026-12-20); and the smoke: seeds
0-299 of every such corpus dump draw the same twice and pass the rules.  Pure."""

import unittest

import corpus_cases as K
import test_families as TF
from bs2lib import case as C, dumpx, edits as E, families as F, generate as G, rules
from bs2lib.families import _other as O, illumos

OTHERS = sorted(g for g in TF.BUILT_GUESTS if g != "sculpt2610" and g in K.guests())


def ops_drawn(g):
    return {e["op"] for c in K.cases(g) for e in c["edits"]}


class Families(unittest.TestCase):
    def test_hooks(self):
        for g in OTHERS:
            h = F.hooks(g, K.dump(g))
            # (Haiku's tier 1 runs through ht1-bsd.sh's case mode since A6's: tests/test_bs2_haiku.py;
            # illumos' tiers 1 and 2 since A5's: tests/test_bs2_illumos.py; the BSDs' since
            # 2026-12-20: test_family_bsd_tier1.py; Redox's through bs2-offline.sh: test_family_redox.py.)
            bsd = TF.BUILT_GUESTS[g][0] in ("freebsd", "netbsd", "openbsd", "dragonfly")
            t1 = "ht1-bsd" if bsd or h.names in (["haiku"], ["illumos"]) else "offline" if g == "redox" else None
            self.assertEqual((h.names, h.tier0, h.tier1, h.grow_only), ([TF.BUILT_GUESTS[g][0]], "plan", t1, True), g)
            self.assertTrue(h.tier1_why or t1, g)
            if not bsd:
                self.assertIsNone(h.recipe(K.dump(g)), g)   # (no content drift until a tier 1 driver plants it)
        self.assertEqual(F.hooks("sculpt2610", K.dump("sculpt2610")).tier1, "offline")
        self.assertEqual(F.hooks("debian13", K.dump("debian13")).tier1, "ht1")

    def test_never_a_smaller_target_or_fit_largest(self):
        for g in K.shared(OTHERS):
            d = K.dump(g)
            for c in K.cases(g):
                self.assertNotIn("--fit-largest", c["load_options"], g)
                for name, t in (c.get("target") or {}).items():
                    self.assertGreaterEqual(t["size_bytes"], dumpx.disk(d, name)["size_bytes"], g)

    def test_disklabel_slices_never_move(self):
        # An MBR slice holding a (64-bit) disklabel: no partition edit at all.
        for g in ("openbsd8", "netbsd11", "dragonfly6"):
            if g in K.guests():
                self.assertEqual(ops_drawn(g) - {"target_size"}, set(), g)

    def test_wedges_and_slices_keep_their_numbers(self):
        for g in ("alpinebsd", "omnios60", "oi2610", "redox"):
            if g in K.guests():
                self.assertEqual(ops_drawn(g) & {"renumber", "swap_order"}, set(), g)
        self.assertTrue({"gap_before", "align", "resize"} <= ops_drawn("redox"))
        self.assertTrue({"gap_before", "renumber", "resize"} <= ops_drawn("freebsd15"))

    def test_freebsd_boot_keeps_its_size(self):
        d = K.dump("freebsd15")
        dk = dumpx.disk(d)
        x = dumpx.clone(d)
        dumpx.part(dumpx.disk(x), 1)["sectors"] -= 8
        bad = O.boot_code_keeps_its_size(d, x, [])
        self.assertTrue(any("boot code goes back as it was" in w for _, w in bad), bad)
        self.assertIn("freebsd-boot", [q.name for q in F.hooks("freebsd15", d).quirks])
        # Moved, it may be.
        e = E.build(d, "align", {"disk": dk["name"], "partition": 2, "sectors": 7})
        self.assertEqual(O.boot_code_keeps_its_size(d, E.apply(d, [e]), [e]), [])

    def test_glabel_keeps_its_size(self):
        d = K.dump("ghostbsd26")
        dk = dumpx.disk(d)
        p = dumpx.part(dk, 3)
        x = dumpx.clone(d)
        dumpx.part(dumpx.disk(x), 3)["sectors"] -= 2048
        self.assertIn("glabel", O.glabel_keeps_its_size(d, x, [])[0][1])
        self.assertEqual(O.glabel_keeps_its_size(d, d, []), [])
        self.assertEqual(p["glabel"], "swap0")

    def test_illumos_reserved_partition(self):
        d = K.dump("omnios60")
        x = dumpx.clone(d)
        dumpx.part(dumpx.disk(x), 9)["sectors"] += 1
        self.assertIn("efi_write makes it", illumos.reserved_keeps_its_size(d, x, [])[0][1])

    def test_haiku_partition_paths(self):
        d = K.dump("haiku6")
        dk = dumpx.disk(d)
        found = dumpx.names_by_number(d, dk, dumpx.part(dk, 1), F.hooks("haiku6", d))
        self.assertTrue(any("/dev/disk/scsi/2/0/0/0" in w for w in found), found)
        self.assertNotIn("renumber", ops_drawn("haiku6"))   # (rule 3, while fstab names it)

    def test_redox_biosboot_pinned(self):
        d = K.dump("redox")
        dk = dumpx.disk(d)
        e = E.build(d, "gap_before", {"disk": dk["name"], "partition": 1, "sectors": 8})
        bad = rules.check(d, E.apply(d, [e]), [e], hooks=F.hooks("redox", d))
        self.assertTrue(any("BIOSBOOT" in w for _, w in bad), bad)


class Smoke(unittest.TestCase):
    def test_every_other_dump(self):
        for g in OTHERS:
            d = K.dump(g)
            h = F.hooks(g, d)
            cs = K.cases(g)
            self.assertEqual(len(cs), K.SEEDS)
            for seed in range(0, K.SEEDS, 25):
                self.assertEqual(G.generate(g, None, d, seed, caps={}), cs[seed], f"{g} seed {seed}: not deterministic")
            for seed, c in enumerate(cs):
                self.assertEqual(rules.check(d, C.replay(c, d), c["edits"], hooks=h), [], f"{g} seed {seed}")


if __name__ == "__main__":
    unittest.main()
