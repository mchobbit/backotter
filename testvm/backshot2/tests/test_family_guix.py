"""families/guix.py: Guix System's own rules (swap and older generations'
names the dump lacks, the store initrd's layers), its rule 3 texts, its
recipe, tier 0's chroot through the system profile, and what it draws."""

import os
import tempfile
import unittest

import corpus_cases as K
from bs2lib import dumpx, families as F, rules, tables, tier0
from bs2lib.families import guix


def two_generations(d):
    """D with a second generation in boot.store (the corpus dumps have one)."""
    x = dumpx.clone(d)
    st = x["boot"]["store"]
    g = dict(st["generations"][0], number=2)
    st["generations"].append(g)
    st["current"] = 2
    return x


class TestGuix(unittest.TestCase):
    U = K.dump("guix15")
    B = K.dump("guix15-bios")

    def test_family(self):
        for g, d in (("guix15", self.U), ("guix15-bios", self.B)):
            h = F.hooks(g, d)
            self.assertEqual(h.names, ["guix"], g)   # no generic Linux trait: no initramfs generator, store GRUB
            self.assertEqual(h.tier0, "chroot")
            self.assertEqual(h.recipe(d), "guix-small-1")
            self.assertIsNone(F.skipped(g, d))
        # guix15-luks is Guix's too (its corpus dump since e4491e9), and so are guix15-lvm and
        # guix15-zfs (2026-12-02); bs2lib/sources.py keeps them out of bs2's sources (LUKS1;
        # guix15-zfs's pool is A3's), not the family.
        self.assertEqual(K.of_family("guix"), ["guix15", "guix15-bios", "guix15-luks", "guix15-lvm", "guix15-zfs"])
        # The manifest's versions: e2fsprogs 1.47.2's rows; util-linux unrecorded.
        h = F.hooks("guix15", self.U)
        self.assertEqual(tables.version(self.U, "e2fsprogs", h), "1.47.2")
        self.assertEqual(tables.version(self.B, "btrfs-progs", F.hooks("guix15-bios", self.B)), "6.16")

    def test_swap_is_never_renumbered(self):
        e, dr = K.edited(self.U, "renumber", disk="vda", **{"from": 2, "to": 9})
        why = K.reasons(rules.check(self.U, dr, [e]), 3)
        self.assertTrue(any("swap-devices" in w for w in why), why)
        for g in ("guix15", "guix15-bios"):
            for c in K.cases(g):
                for x in c["edits"]:
                    if x["op"] == "renumber":
                        self.assertNotEqual(x["from"], 2, (g, c["seed"]))   # vda2, the swap, first in every chain
                    self.assertNotEqual(x["op"], "swap_order", (g, c["seed"]))   # each pair has the swap in it

    def test_root_renumbered_on_uefi(self):
        # Allowed: grub.cfg, fstab and root= name / by UUID.  load's keeping of
        # grubx64.efi's "(,gpt3)" prefix is a bko-holt finding, not a rule.
        e, dr = K.edited(self.U, "renumber", disk="vda", **{"from": 3, "to": 5})
        self.assertEqual(rules.check(self.U, dr, [e]), [])
        n = sum(1 for c in K.cases("guix15") if any(x["op"] == "renumber" and x["from"] == 3 for x in c["edits"]))
        self.assertGreater(n, 20)

    def test_bios_root_kept_by_the_generic_rule(self):
        # guix15-bios: grub.cfg searches by label, so the generic rule 3 sees no
        # search UUIDs and keeps /boot's partition number (core.img's prefix names it too).
        e, dr = K.edited(self.B, "renumber", disk="vda", **{"from": 3, "to": 5})
        self.assertTrue(any("partition number" in w for w in K.reasons(rules.check(self.B, dr, [e]), 3)))
        # The BIOS boot partition is found by its type: renumbered freely.
        e, dr = K.edited(self.B, "renumber", disk="vda", **{"from": 1, "to": 7})
        self.assertEqual(rules.check(self.B, dr, [e]), [])
        for c in K.cases("guix15-bios"):
            self.assertFalse(any(x["op"] == "renumber" and x["from"] == 3 for x in c["edits"]), c["seed"])

    def test_older_generations(self):
        self.assertEqual(guix.generations(self.U), {1})
        two = two_generations(self.B)
        self.assertEqual(guix.generations(two), {1, 2})
        # A partition mounted at /home (beside /): refused with two generations.
        found = guix.check_names(two, two, [{"op": "renumber", "disk": "vda", "from": 3, "to": 5}])
        self.assertTrue(any("/home" in w for _, w in found), found)
        self.assertEqual(guix.check_names(self.B, self.B, [{"op": "renumber", "disk": "vda", "from": 3, "to": 5}]), [])
        # / and the store alone (guix15): every generation's root device is recorded.
        two = two_generations(self.U)
        self.assertEqual(guix.check_names(two, two, [{"op": "renumber", "disk": "vda", "from": 3, "to": 5}]), [])
        # The ESP's mount isn't recorded for an older generation.
        self.assertTrue(guix.check_names(two, two, [{"op": "renumber", "disk": "vda", "from": 1, "to": 5}]))
        # A partition holding nothing (the BIOS boot partition): free.
        two = two_generations(self.B)
        self.assertEqual(guix.check_names(two, two, [{"op": "renumber", "disk": "vda", "from": 1, "to": 5}]), [])

    def test_store_texts(self):
        t = guix.store_texts(self.U)
        self.assertIn("console=ttyS0,115200n8", t)
        self.assertIn(self.U["boot"]["store"]["generations"][0]["root_device"]["value"], t)
        # A generation booting root=/dev/vda3 rules renumbering vda3 out (rule 3).
        x = two_generations(self.U)
        x["boot"]["store"]["generations"][0]["kernel_arguments"] = ["root=/dev/vda3"]
        dk = dumpx.disk(x)
        self.assertTrue(dumpx.names_by_number(x, dk, dumpx.part(dk, 3), F.hooks("guix15", x)))
        self.assertFalse(dumpx.names_by_number(self.U, dumpx.disk(self.U), dumpx.part(dumpx.disk(self.U), 3), F.hooks("guix15", self.U)))

    def test_store_initrd_layers(self):
        h = F.hooks("guix15", self.U)
        self.assertEqual(h.quirk_check(self.U, self.U, []), [])
        self.assertTrue(any("initrd" in w for w in K.reasons(h.quirk_check(self.U, K.with_type(self.U, "vda3", "xfs"), []))))

    def test_content_and_options(self):
        cs = K.cases("guix15")
        self.assertGreater(sum(1 for c in cs if (c.get("content") or {}).get("recipe") == "guix-small-1"), 150)
        self.assertTrue(any("--removable" in c["load_options"] for c in cs))
        self.assertTrue(any("--no-nvram" in c["load_options"] for c in cs))
        self.assertFalse(any({"--removable", "--no-nvram"} & set(c["load_options"]) for c in K.cases("guix15-bios")))
        self.assertTrue(any(x["op"] == "btrfs_geometry" for c in K.cases("guix15-bios") for x in c["edits"]))

    def test_every_case_keeps_the_rules(self):
        for g in ("guix15", "guix15-bios"):
            d = K.dump(g)
            h = F.hooks(g, d)
            from bs2lib import case as C
            for c in K.cases(g):
                self.assertEqual(rules.check(d, C.replay(c, d), c["edits"], hooks=h), [], (g, c["seed"]))


class TestAsRun(unittest.TestCase):
    """The draws from the shape the farm's runs draw from (corpus_cases.AS_RUN: two
    generations, and on guix15 no "Guix" NVRAM entry), which the corpus dumps (one
    generation, Boot0001 "Guix") never reach: rule (b) of unrecorded-names fires, and
    guix15's ESP moves (bs2a-20261124-1111's guix15-7d9a4256fe9a2a3a, gap_before 1, with
    no NVRAM option)."""
    U, B = K.dump_as_run("guix15"), K.dump_as_run("guix15-bios")

    def test_shape(self):
        for d in (self.U, self.B):
            self.assertEqual(guix.generations(d), {1, 2})
            self.assertEqual(d["boot"]["store"]["current"], 2)
        self.assertFalse([e for e in self.U["boot"]["efi"]["entries"] if e.get("file")])
        self.assertEqual(guix.generations(K.dump("guix15")), {1}, "the corpus dump as it was")

    def test_golden(self):
        import json
        with open(os.path.join(K.GOLDEN, "guix.json")) as f:
            g = json.load(f)
        for guest, want in sorted(g["as_run"].items()):
            if g["dumps"].get(guest) != K.dump_sum(guest):
                continue   # a refreshed corpus dump: test_families' note says rewrite
            got = [K.case_digest(c) for c in K.cases_as_run(guest)[:len(want)]]
            bad = [i for i, (a, b) in enumerate(zip(want, got)) if a != b]
            self.assertEqual(bad, [], f"{guest}: seeds {bad[:10]} draw other cases than the golden's as_run")

    def test_older_generations_rule_fires(self):
        # guix15: the ESP (/boot/efi) is never renumbered; / (and the store) is.
        why = [w for _, w in guix.check_names(self.U, self.U, [{"op": "renumber", "disk": "vda", "from": 1, "to": 5}])]
        self.assertTrue(any("2 generations" in w and "/boot/efi" in w for w in why), why)
        cs = K.cases_as_run("guix15")
        self.assertFalse([c["seed"] for c in cs if any(x["op"] == "renumber" and x["from"] == 1 for x in c["edits"])])
        self.assertGreater(sum(1 for c in cs if any(x["op"] == "renumber" and x["from"] == 3 for x in c["edits"])), 20)
        # guix15-bios: / holds @home's /home too: refused by the quirk as well as by the generic rule.
        why = [w for _, w in guix.check_names(self.B, self.B, [{"op": "renumber", "disk": "vda", "from": 3, "to": 5}])]
        self.assertTrue(any("/home" in w for w in why), why)
        self.assertFalse([c["seed"] for c in K.cases_as_run("guix15-bios") if any(x["op"] == "renumber" and x["from"] == 3 for x in c["edits"])])

    def test_the_esp_moves_with_no_nvram_entry_naming_it(self):
        from bs2lib import edits as E
        dk = dumpx.disk(self.U)
        self.assertIsNone(E.movable(self.U, dk, dumpx.part(dk, 1)))
        self.assertIsNotNone(E.movable(K.dump("guix15"), dumpx.disk(K.dump("guix15")), dumpx.part(dumpx.disk(K.dump("guix15")), 1)))
        moved = [c for c in K.cases_as_run("guix15") if any(x["op"] in ("gap_before", "align") and x.get("partition") == 1 for x in c["edits"])]
        self.assertGreater(len(moved), 20)
        self.assertTrue([c for c in moved if not {"--no-nvram", "--removable"} & set(c["load_options"])])
        self.assertFalse([c for c in K.cases("guix15") if any(x["op"] in ("gap_before", "align") and x.get("partition") == 1 for x in c["edits"])])

    def test_every_case_keeps_the_rules(self):
        from bs2lib import case as C
        for g in ("guix15", "guix15-bios"):
            d = K.dump_as_run(g)
            h = F.hooks(g, d)
            for c in K.cases_as_run(g):
                self.assertEqual(rules.check(d, C.replay(c, d), c["edits"], hooks=h), [], (g, c["seed"]))


class TestFoundOnGuix(unittest.TestCase):
    """Harness bugs bs2a-20261124-1028 found on guix15-bios (cases/fail-007, fail-008)."""
    B = K.dump("guix15-bios")

    def test_core_follows_its_bios_boot_partition(self):
        # fail-007: GRUB's core sits in the BIOS boot partition (vda1, from 2048);
        # moved, load writes core.img at its new start.  Before, the model left the
        # core at 2048 and called it the post-MBR gap's.
        from bs2lib import edits as E
        d = self.B
        self.assertEqual(dumpx.disk(d)["boot_code"]["grub_core_in"], "partition")
        e1 = E.build(d, "renumber", {"disk": "vda", "from": 1, "to": 12})
        e2 = E.build(E.apply(d, [e1]), "gap_before", {"disk": "vda", "partition": 12, "sectors": 8})
        bc = dumpx.disk(E.apply(d, [e1, e2]))["boot_code"]
        self.assertEqual((bc["grub_core_in"], bc["grub_core_lba"], bc["post_mbr_gap"]["sectors"]), ("partition", 2056, 2055))
        e = E.build(d, "align", {"disk": "vda", "partition": 1, "sectors": 403})
        self.assertEqual(dumpx.disk(E.apply(d, [e]))["boot_code"]["grub_core_lba"], 2048 + 403)
        # Moving another partition leaves the core where it is.
        e = E.build(d, "gap_before", {"disk": "vda", "partition": 3, "sectors": 1000})
        self.assertEqual(dumpx.disk(E.apply(d, [e]))["boot_code"]["grub_core_lba"], 2048)

    def test_core_in_the_mbr_gap_stays(self):
        from bs2lib import edits as E
        a = K.dump("alpine324")
        bc0 = dumpx.disk(a).get("boot_code") or {}
        self.assertEqual(bc0.get("grub_core_in"), "post-mbr-gap")
        p = dumpx.part(dumpx.disk(a), 1)
        e = E.build(a, "align", {"disk": dumpx.disk(a)["name"], "partition": p["number"], "sectors": 7})
        self.assertEqual(dumpx.disk(E.apply(a, [e]))["boot_code"]["grub_core_lba"], bc0["grub_core_lba"])

    def test_big_metadata_follows_the_node_size(self):
        # fail-008's second difference: no big_metadata at a 4 KiB node.
        from bs2lib import edits as E
        d = self.B
        src = dumpx.part(dumpx.disk(d), 3)["content"]["features"]
        self.assertEqual(src, ["mixed_backref", "big_metadata", "extended_iref", "skinny_metadata", "no_holes"])
        e = E.build(d, "btrfs_geometry", {"fs": "vda3", "node_size": 4096})
        self.assertNotIn("features", e["sets"]["vda3"]["content"])   # the cases drawn before are the same
        four = E.apply(d, [e])
        self.assertEqual(dumpx.part(dumpx.disk(four), 3)["content"]["features"], ["mixed_backref", "extended_iref", "skinny_metadata", "no_holes"])
        e2 = E.build(four, "btrfs_geometry", {"fs": "vda3", "node_size": 8192})
        back = E.apply(d, [e, e2])
        self.assertEqual(dumpx.part(dumpx.disk(back), 3)["content"]["features"], src)
        e3 = E.build(d, "btrfs_geometry", {"fs": "vda3", "node_size": 65536})
        self.assertEqual(dumpx.part(dumpx.disk(E.apply(d, [e3])), 3)["content"]["features"], src)

    def test_long_symlink_fits_a_4k_node(self):
        # fail-008: btrfs keeps a symlink's target inline in one leaf item:
        # 3,949 bytes at a 4 KiB node (checked on a 4 KiB-node btrfs, kernel 7.2:
        # 3,949 made, 3,950 ENAMETOOLONG), so a/long, planted at the source's
        # 16 KiB-node limit, couldn't be restored onto the drifted one.
        from bs2lib import content as CT, edits as E
        d = self.B
        self.assertIsNone(CT.symlink_max(d))   # 16 KiB nodes: PATH_MAX's
        e = E.build(d, "btrfs_geometry", {"fs": "vda3", "node_size": 4096})
        lim = CT.symlink_max(E.apply(d, [e]))
        self.assertEqual(lim, 3949)
        self.assertIsNone(CT.fs_symlink_max("btrfs", 4096, 8192))
        self.assertIsNone(CT.fs_symlink_max("btrfs", 4096))   # a mounted one: statvfs has no node size
        c = {"recipe": "guix-small-1", "seed": 100003}
        long = [e for e in CT.plan(c, "btrfs", symlink_max=lim) if e["path"] == b"a/long".hex()][0]
        self.assertLessEqual(len(bytes.fromhex(long["to"])), 3949)
        full = [e for e in CT.plan(c, "btrfs") if e["path"] == b"a/long".hex()][0]
        self.assertGreater(len(bytes.fromhex(full["to"])), 3949)


class TestToolsPath(unittest.TestCase):
    """tier0.Tools finds a store system's tools through its profile's
    absolute links, resolved inside the copied root; the usual dirs as before."""

    def test_in_root(self):
        with tempfile.TemporaryDirectory() as r:
            store = f"{r}/gnu/store/abc-util-linux/sbin"
            os.makedirs(store)
            open(f"{store}/sfdisk", "w").close()
            os.makedirs(f"{r}/gnu/store/def-profile")
            os.symlink("/gnu/store/abc-util-linux/sbin", f"{r}/gnu/store/def-profile/sbin")
            os.makedirs(f"{r}/var/guix/profiles")
            os.symlink("/gnu/store/xyz-system", f"{r}/var/guix/profiles/system-2-link")
            os.symlink("system-2-link", f"{r}/var/guix/profiles/system")
            os.makedirs(f"{r}/gnu/store/xyz-system")
            os.symlink("/gnu/store/def-profile", f"{r}/gnu/store/xyz-system/profile")
            self.assertTrue(tier0.in_root(r, "/var/guix/profiles/system/profile/sbin/sfdisk"))
            self.assertFalse(tier0.in_root(r, "/var/guix/profiles/system/profile/sbin/mke2fs"))
            self.assertFalse(tier0.in_root(r, "/var/guix/profiles/system/profile/sbin"))   # a dir, not a tool
            os.symlink("loop", f"{r}/loop")
            self.assertFalse(tier0.in_root(r, "/loop/x"))
            t = tier0.Tools(r, f"{r}/scratch")
            t.root = r
            self.assertTrue(t.has("sfdisk"))
            self.assertFalse(t.has("mkfs.xfs"))
        self.assertEqual(tier0.PATH[:4], ("/usr/sbin", "/usr/bin", "/sbin", "/bin"))


class TestRoom(unittest.TestCase):
    """bs2-host reserve: a Guix case reserves its source's room (HoltTest1's D and MEM),
    an Alpine case bs2's own, as before."""

    def reserve(self, source, *extra):
        import json
        import shutil
        import subprocess
        import sys
        from bs2lib import case as C
        t = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, t)
        os.makedirs(f"{t}/sources/{source}")
        shutil.copy(os.path.join(K.CORPUS, source, "src.json"), f"{t}/sources/{source}/src.json")
        c = K.cases(source)[0]
        p = f"{t}/x.case"
        C.write(p, dict(c, name="x"))
        r = subprocess.run([sys.executable, os.path.join(K.BS2, "bs2-host"), "reserve", p, *extra],
                           capture_output=True, text=True, env=dict(os.environ, BS2_ROOT=t), cwd=t)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.split()

    def test_reserve(self):
        self.assertEqual(self.reserve("guix15", "--mem", "3"), ["7", "4"])
        self.assertEqual(self.reserve("guix15-bios"), ["6"])
        self.assertEqual(self.reserve("alpine324", "--mem", "3"), ["2", "3"])


if __name__ == "__main__":
    unittest.main()
