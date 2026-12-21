"""BackShot2's source table (bs2lib/sources.py, A2) on the real corpus: each guest's class
(built, or skipped with the piece that takes it), its firmware, and its seconds a case.
Pure: nothing here reaches a host or loads bs2.

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import unittest

import corpus_cases as K
import test_families as TF
from bs2lib import dumpx, room as RM, sources as S

# The Linux sources with ZFS, md or more than one disk (docs/design/bs2-all.md "Sources").
A3 = ["cachyos-zfs", "chimera-zfs", "debian13-zfs", "debian13-stack", "fedora44-raid", "proxmox9", "proxmox9-mirror",
      "rocky10-raid5", "ubuntu26-raid", "ubuntu26-zfs", "ubuntu26-zfsmirror"]
# The illumos sources built through ht1-bsd.sh (2026-12-20; ZFS roots): test_bs2_illumos.py.
ILLUMOS_BUILT = ["oi2610", "oi2610-bios", "omnios60", "omnios60-mirror"]


class Table(unittest.TestCase):
    def test_every_linux_guest_has_a_class(self):
        t = S.table()
        for g in TF.EXPECTED:
            if g in K.guests():
                self.assertIn(g, t, g)
                self.assertIn(t[g].status, (S.BUILT, S.SKIPPED, S.TIER0), g)
                if not t[g].built:
                    self.assertTrue(t[g].piece and t[g].why, t[g])

    def test_a3_from_the_dumps(self):
        # Built since 2026-12-17: ht1.sh and ht1-bs2.sh take every dumped disk.
        for g in A3 + ["guix15-zfs", "truenas25", "ubuntu24", "void-zbm", "void-zbm-enc"]:
            c = S.classify(g)
            self.assertEqual((c.status, c.piece), (S.BUILT, None), c)
            self.assertIn(g, S.built())
        self.assertIn("ZFS", S.classify("ubuntu26-zfs").why)
        self.assertIn("md", S.classify("fedora44-raid").why)
        self.assertIn("2 disks", S.classify("proxmox9-mirror").why)
        self.assertIn("ZFS", S.classify("ubuntu24").why)   # (its root is a pool)
        self.assertIn("one disk, Linux", S.classify("debian13").why)

    def test_non_linux_run_tier_0_only(self):
        # (Built since 2026-12-20: the BSDs', illumos' HoltTest2 guests' and Haiku's through
        # ht1-bsd.sh's case mode, Redox's through bs2-offline.sh: only omnios58's two are left.)
        self.assertEqual(sorted(S.tier0_only()), ["omnios58", "omnios58-mirror"])
        for g, piece in TF.PLANNED_GUESTS.items():
            if g in K.guests() and g in S.tier0_only():
                c = S.classify(g)
                self.assertEqual((c.status, c.piece), (S.TIER0, piece), g)
                self.assertTrue(c.tier0 and not c.built, g)
                self.assertIn(g, S.tier0_only())
                self.assertNotIn(g, S.skipped())
                self.assertIn("tier 0 only; tiers 1 and 2 skipped", c.phrase())
        self.assertIn("ht1-bsd.sh's case mode runs HoltTest2's guests only", S.classify("omnios58").why)
        self.assertEqual(set(S.tier0_only()) & set(S.built()), set())
        self.assertTrue(S.corpus_gen("freebsd15").startswith("corpus:"))
        self.assertEqual(len(S.corpus_gen("freebsd15")), len("corpus:") + 16)
        self.assertIsNone(S.corpus_gen("nosuch"))

    def test_the_rest_skipped_with_a_lane(self):
        c = S.classify("guix15-luks")
        self.assertEqual((c.status, c.piece), (S.SKIPPED, "later"))
        self.assertIn("LUKS1", c.why)
        c = S.classify("guix15-lvm")                                     # LVM on LUKS1 (2026-12-02)
        self.assertEqual((c.status, c.piece), (S.SKIPPED, "later"))
        self.assertIn("LUKS1", c.why)
        self.assertTrue(S.classify("guix15-zfs").built)                  # its /home and /data pool (A3)
        self.assertEqual(S.classify("uc24-fde").piece, "later")          # not a HoltTest2 source
        self.assertEqual(S.classify("bs1-ubuntu2610-zfsenc").piece, "A8")   # the Thinkpad's
        self.assertIsNone(S.classify("debian13-arm64").piece)
        self.assertNotIn("debian13-arm64", S.table())
        self.assertNotIn("arm64-grub-shim", S.table())                    # (an aarch64 fixture)
        self.assertIsNone(S.classify("nosuch").piece)
        self.assertEqual(S.classify("cachyos-zfs").phrase(), "cachyos-zfs: built")
        # Only debian13-hostile, guix15-luks, guix15-lvm and pearos2611 (GRUB cryptodisk) are LUKS1 among
        # the corpus's LUKS sources: the rest are LUKS2.
        l1 = [g for g in S.candidates() if any(v != "2" for v in S.luks_versions(S.dump(g)).values())]
        self.assertEqual(l1, ["debian13-hostile", "guix15-luks", "guix15-lvm", "pearos2611"])
        c = S.classify("pearos2611")
        self.assertEqual((c.status, c.piece), (S.SKIPPED, "later"))
        self.assertIn("LUKS1", c.why)
        c = S.classify("debian13-hostile")                               # (OtterGrind1 r4 C-GUESTS)
        self.assertEqual((c.status, c.piece), (S.SKIPPED, "later"))
        self.assertIn("LUKS1", c.why)
        c = S.classify("debian13-4kn")
        self.assertEqual((c.status, c.piece), (S.SKIPPED, "later"))
        self.assertIn("4096-byte sectors", c.why)

    def test_built(self):
        b = S.built()
        self.assertEqual(b, sorted(b))
        for g in ("alpine324", "alpine324-uefi", "guix15", "guix15-bios", "debian13", "mint22", "vanilla3", "kinoite44",
                  "fedora44-uefi", "nixos2605", "solus49", "ubuntu26-luks"):
            self.assertIn(g, b)
        for g in b:
            if g not in S.ALPINE_SOURCES and S.platform(g) == "linux":   # (multi() is Linux's: the BSDs' ZFS roots too)
                d = S.dump(g)
                self.assertEqual(S.multi(d) is None, len(dumpx.disks(d)) == 1 and g not in A3 + ["guix15-zfs", "truenas25",
                                 "ubuntu24", "void-zbm", "void-zbm-enc", "proxmox9"] + ILLUMOS_BUILT, g)
        self.assertGreaterEqual(len(b), 45)
        self.assertEqual(set(S.others()) & set(S.ALPINE_SOURCES + S.GUIX_SOURCES), set())
        self.assertEqual(list(S.others()), sorted(S.others()))

    def test_sculpt_is_built_and_read_offline(self):
        c = S.classify("sculpt2610")
        self.assertTrue(c.built, c)
        self.assertIn("read off it (sculpt)", c.why)
        self.assertIn("sculpt2610", S.others())
        self.assertFalse(S.uefi("sculpt2610"))             # BIOS: no tier 2
        self.assertTrue(S.offline("sculpt2610"))
        self.assertEqual([g for g in S.built() if S.offline(g)], ["redox", "sculpt2610"])
        self.assertFalse(S.offline("alpine324-lvm"))       # (no corpus dump of its own)

    def test_uefi_as_before_for_alpine_and_guix(self):
        self.assertEqual({s for s in S.ALPINE_SOURCES + S.GUIX_SOURCES if S.uefi(s)},
                         {"alpine324-uefi", "alpine324-lvm", "alpine324-luks", "guix15"})
        self.assertTrue(S.uefi("vanilla3"))
        self.assertFalse(S.uefi("debian13"))


class Seconds(unittest.TestCase):
    def test_measured_and_estimated(self):
        self.assertEqual(S.secs("alpine324-uefi", 1), (86, "measured"))
        self.assertEqual(S.secs("alpine324-luks", 2), (98, "measured"))
        self.assertEqual(S.secs("guix15", 1), (235, "measured"))
        self.assertEqual(S.secs("guix15-bios", 1), (153, "measured"))
        self.assertEqual(S.secs("guix15-bios", 2), (153, "est."))
        self.assertEqual(S.secs("kinoite44", 1), (round(0.7 * S.holt_rows()["kinoite44"][0]), "est."))   # full fat
        self.assertEqual(S.secs("mint22", 1), (RM.slim_row("mint22")["t1_s"], "measured"))   # slimmed: slim-sizes.tsv
        self.assertEqual(S.secs("debian13", 1), (S.FLOOR_S, "est."))   # 0.7 x 163 under the floor
        self.assertEqual(S.secs("vanilla3", 2), (S.secs("vanilla3", 1)[0], "est."))
        self.assertEqual(S.secs("debian13", 0), (0.3, "measured"))
        for s in S.built():
            self.assertGreaterEqual(S.secs(s, 1)[0], 60, s)


if __name__ == "__main__":
    unittest.main()
