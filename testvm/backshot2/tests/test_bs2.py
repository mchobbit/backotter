"""Unit tests for BackShot2's library: the edits and replay (B1), the
generator and the rules (B2), the shrinker (B6), content drift's plan (B8),
the sweep (B9) and judge.py's --expect and flag modes (B4, B9).  Stdlib
only, on the Mac or a host, from the corpus's redacted dumps:

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import copy
import json
import os
import random
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
BS2 = os.path.dirname(HERE)
sys.path.insert(0, BS2)
CORPUS = os.path.join(BS2, "..", "..", "holt", "tests", "corpus")
JUDGE = os.path.join(BS2, "..", "holttest1d", "judge.py")

from bs2lib import case as C, content as CT, dumpx, edits as E, fitcalc, generate as G, geometry as GE, leftovers as LO, rules, shrink as S, sweep  # noqa: E402
from bs2lib.geometry import Invalid  # noqa: E402


def dump(v, path):
    with open(path, "w") as f:
        json.dump(v, f)


def corpus(name):
    return dumpx.load(os.path.join(CORPUS, name, "src.json"))


ALPINE = corpus("alpine324")
LUKS = corpus("ubuntu26-luks")
STACK = corpus("debian13-stack")
LVM = corpus("rocky10-lvm")
VOID = corpus("void-musl")


class TestApply(unittest.TestCase):
    def test_pure(self):
        before = json.dumps(ALPINE, sort_keys=True)
        e = E.build(ALPINE, "resize", {"disk": "vda", "partition": 3, "by_sectors": -409600, "grow_fs": True})
        d = E.apply(ALPINE, [e])
        self.assertEqual(json.dumps(ALPINE, sort_keys=True), before)
        self.assertEqual(dumpx.part(dumpx.disk(d), 3)["sectors"], 27260928 - 409600)
        # Replay is the same function of the same edits, every time.
        self.assertEqual(json.dumps(E.apply(ALPINE, [e]), sort_keys=True), json.dumps(d, sort_keys=True))

    def test_resize_shrinks_the_xfs_with_it(self):
        e = E.build(ALPINE, "resize", {"disk": "vda", "partition": 3, "by_sectors": -409600})
        c = dumpx.part(dumpx.disk(E.apply(ALPINE, [e])), 3)["content"]
        self.assertEqual(c["blocks"], (27260928 - 409600) * 512 // 4096)
        self.assertEqual(c["ag_blocks"], 851904)
        self.assertEqual(c["ag_count"], 4)

    def test_renumber_renames_everywhere(self):
        e = E.build(ALPINE, "renumber", {"disk": "vda", "from": 3, "to": 4})
        d = E.apply(ALPINE, [e])
        p = dumpx.part(dumpx.disk(d), 4)
        self.assertEqual(p["name"], "vda4")
        self.assertEqual(p["devno"], "253:4")
        self.assertEqual(p["uuid"], "bc000001-04")   # MBR: signature and number
        self.assertIsNone(dumpx.part(dumpx.disk(d), 3))
        self.assertEqual(next(m for m in d["storage"]["mounts"] if m["target"] == "/")["source"], "/dev/vda4")
        self.assertEqual(next(f for f in d["storage"]["fstab"] if f["file"] == "/")["resolves_to"], "vda4")
        self.assertNotIn("vda3", json.dumps(d["storage"]))

    def test_renumber_renames_keyboard_prompts(self):
        # Review of open question 34: keyboard.prompts names the partition
        # a LUKS container sits on; the expected dump must follow it.
        d = copy.deepcopy(LUKS)
        d["keyboard"] = {"boot_prompt": None, "prompts": [
            {"kind": "luks", "name": "dm_crypt-0", "uuid": None, "device": "vda3", "where": "initramfs", "xkb": None}]}
        e = E.build(d, "renumber", {"disk": "vda", "from": 3, "to": 4})
        out = E.apply(d, [e])
        self.assertEqual(out["keyboard"]["prompts"][0]["device"], "vda4")
        self.assertEqual(out["keyboard"]["prompts"][0]["name"], "dm_crypt-0")
        # A dump without the section is left as it is.
        self.assertNotIn("keyboard", E.apply(copy.deepcopy(ALPINE), [E.build(ALPINE, "renumber", {"disk": "vda", "from": 3, "to": 4})]))

    def test_renumber_follows_freebsd_records(self):
        # bs2a-20261221-1312: boot.loader.evidence names the freebsd-boot
        # partition, glabels list by partition order, and zpool status keys
        # its vdevs by /dev path; the drifted dump follows all three.
        g = corpus("ghostbsd26")
        d = E.apply(g, [E.build(g, "renumber", {"disk": "vtbd0", "from": 2, "to": 11}),
                        E.build(g, "renumber", {"disk": "vtbd0", "from": 1, "to": 4})])
        d = E.apply(d, [E.build(d, "renumber", {"disk": "vtbd0", "from": 11, "to": 8})])
        self.assertIn("vtbd0p4 holds gptboot", d["boot"]["loader"]["evidence"])
        self.assertEqual([(x["device"], x["label"]) for x in d["storage"]["glabels"]],
                         [("vtbd0p3", "swap0"), ("vtbd0p8", "rootfs0")])
        f = corpus("freebsd15")
        d = E.apply(f, [E.build(f, "renumber", {"disk": "vtbd0", "from": 3, "to": 4})])
        self.assertNotIn("vtbd0p3", json.dumps(d["storage"]))
        self.assertIn("/dev/vtbd0p4", json.dumps(d["storage"]["zfs"]))
        # A GELI provider follows its partition (bs2a-20261221-1707's
        # freebsd15-geli-7fa39886b34424a6): vtbd0p3.eli becomes vtbd0p16.eli.
        g = corpus("freebsd15-geli")
        d = E.apply(g, [E.build(g, "renumber", {"disk": "vtbd0", "from": 3, "to": 16})])
        self.assertEqual(dumpx.part(dumpx.disk(d), 16)["geli"]["provider"], "vtbd0p16.eli")
        z = json.dumps(d["storage"]["zfs"])
        self.assertNotIn("vtbd0p3", z)
        self.assertIn('"/dev/vtbd0p16.eli"', z)
        self.assertEqual(E._rename_strings(["vtbd0p3.elix", "/dev/vtbd0p3.eli"], "vtbd0p3", "vtbd0p16"),
                         ["vtbd0p3.elix", "/dev/vtbd0p16.eli"])
        # A word, not a prefix: vtbd0p1 in vtbd0p10 stays.
        self.assertEqual(E._rename_words("vtbd0p10 holds gptboot", "vtbd0p1", "vtbd0p6"), "vtbd0p10 holds gptboot")

    def test_freebsd_swap_follows_its_partition(self):
        # bs2a-20261221-1312's freebsd15-1401ca62724b2d49: vtbd0p2 891 sectors
        # smaller, FreeBSD's swap whole pages of it.
        f = corpus("freebsd15")
        d = E.apply(f, [E.build(f, "resize", {"disk": "vtbd0", "partition": 2, "by_sectors": -891, "grow_fs": True})])
        self.assertEqual(d["storage"]["swaps"][0]["size_bytes"], 2147024896)
        # NetBSD (bs2a-20261221-1707's alpinebsd-38ac6cbf8f54c829 and -1952d2a6e2cb3d70):
        # swapctl -l's blocks, the wedge's whole size, not cut to pages.
        a = corpus("alpinebsd")
        for by, want in ((-868140, 1702995968), (-927, 2147009024)):
            d = E.apply(a, [E.build(a, "resize", {"disk": "ld0", "partition": 2, "by_sectors": by, "grow_fs": True})])
            self.assertEqual(d["storage"]["swaps"][0]["size_bytes"], want)
        # Every BSD source's own swaps are what the rules give (ghostbsd26's
        # glabel'd one a page short of its partition): an untouched dump is unchanged.
        seen = set()
        for name in sorted(os.listdir(CORPUS)):
            p = os.path.join(CORPUS, name, "src.json")
            if not os.path.exists(p):
                continue
            src = dumpx.load(p)
            fam = (src.get("os") or {}).get("family")
            if fam not in ("freebsd", "netbsd", "openbsd", "dragonfly"):
                continue
            seen.add(fam)
            d = copy.deepcopy(src)
            E.follow_bsd_swaps(d)
            self.assertEqual(d["storage"].get("swaps"), src["storage"].get("swaps"), name)
        self.assertEqual(seen, {"freebsd", "netbsd", "openbsd", "dragonfly"})

    def test_openbsd_label_follows_a_bigger_target(self):
        # replay-20261221-obsd's openbsd8-495b8c69e4020c85 (bko-holt 057b38a0): on a
        # target 751828992 bytes bigger the restored label reads the disk's own total
        # sectors and c, and cylinders = total / sectors/cylinder; nothing else moves.
        o = corpus("openbsd8")
        src = dumpx.disk(o)["disklabel"]
        d = E.apply(o, [E.build(o, "target_size", {"disk": "sd0", "by_bytes": 751828992})])
        got = dumpx.disk(d)["disklabel"]
        changed = [(a, b) for a, b in zip(src.splitlines(), got.splitlines()) if a != b]
        self.assertEqual(len(src.splitlines()), len(got.splitlines()))
        self.assertEqual([b for _, b in changed], [
            "cylinders: 2180", "total sectors: 35022848",
            "  c:         35022848                0  unused                    "])
        self.assertIn("boundend: 33554432", got)
        self.assertEqual(json.dumps(E.apply(o, []), sort_keys=True), json.dumps(o, sort_keys=True))
        # A smaller or equal target: the label as it was.
        for by in (-1048576, 0):
            d = E.apply(o, [{"op": "target_size", "disk": "sd0", "by_bytes": by}])
            self.assertEqual(dumpx.disk(d)["disklabel"], src)
        self.assertEqual(E.openbsd_label_grown(src, 0), src)
        # Another family's target_size changes nothing in the dump.
        f = corpus("freebsd15")
        self.assertEqual(json.dumps(E.apply(f, [E.build(f, "target_size", {"disk": "vtbd0", "by_bytes": 512})]), sort_keys=True),
                         json.dumps(f, sort_keys=True))

    def test_gap_and_swap_order(self):
        e = E.build(ALPINE, "resize", {"disk": "vda", "partition": 3, "by_sectors": -4096})
        d = E.apply(ALPINE, [e])
        g = E.build(d, "gap_before", {"disk": "vda", "partition": 2, "sectors": 2049})
        d = E.apply(d, [g])
        self.assertEqual(dumpx.part(dumpx.disk(d), 2)["start_lba"], 2099200 + 2049)
        self.assertEqual(dumpx.part(dumpx.disk(d), 3)["start_lba"], 6293504 + 2049)
        sw = E.build(d, "swap_order", {"disk": "vda", "a": 2, "b": 3})
        d2 = E.apply(d, [sw])
        dk = dumpx.disk(d2)
        self.assertLess(dumpx.part(dk, 3)["start_lba"], dumpx.part(dk, 2)["start_lba"])
        self.assertEqual(dumpx.part(dk, 3)["start_lba"], 2099200 + 2049)
        with self.assertRaises(Invalid):
            E.build(ALPINE, "gap_before", {"disk": "vda", "partition": 2, "sectors": 1 << 20})   # no room

    def test_lv_split_keeps_the_size(self):
        v = dumpx.vg(LUKS, "ubuntu-vg")
        x = v["logical_volumes"][0]
        total = E.lv_extents(x)
        runs = E.free_runs(v, x["name"])
        free = [r for r in runs if r[1] >= total] or runs
        self.assertTrue(free)
        e = E.build(LUKS, "lv_split", {"vg": "ubuntu-vg", "lv": x["name"], "segments": [["pv0", 0, 100], [free[-1][0], free[-1][1] + free[-1][2] - (total - 100), total - 100]]})
        d = E.apply(LUKS, [e])
        x2 = dumpx.lv(dumpx.vg(d, "ubuntu-vg"), x["name"])
        self.assertEqual(len(x2["segments"]), 2)
        self.assertEqual(x2["size_bytes"], x["size_bytes"])
        with self.assertRaises(Invalid):
            E.build(LUKS, "lv_split", {"vg": "ubuntu-vg", "lv": x["name"], "segments": [["pv0", 0, total]]})   # one piece

    def test_luks_offset_moves_the_payload(self):
        dev = "vda3"
        c = dumpx.devices(LUKS)[dev]["content"]
        f = E.luks_fields(c)
        e = E.build(LUKS, "luks_geometry", {"dev": dev, "header_size": 65536, "keyslots_size": f["keyslots_size"], "offset": f["offset"] + (1 << 20), "sector_size": 512})
        d = E.apply(LUKS, [e])
        kid = dumpx.devices(d)["dm-0"]
        self.assertEqual(kid["size_bytes"], dumpx.devices(LUKS)["dm-0"]["size_bytes"] - (1 << 20))
        pv = dumpx.vg(d, "ubuntu-vg")["physical_volumes"][0]
        self.assertEqual(pv["dev_size_bytes"], kid["size_bytes"])
        self.assertEqual(dumpx.devices(d)[dev]["content"]["json_size"], str(65536 - 4096))
        with self.assertRaises(Invalid):
            E.build(LUKS, "luks_geometry", {"dev": dev, "header_size": 12345, "keyslots_size": f["keyslots_size"], "offset": f["offset"], "sector_size": 512})

    def test_stacked_luks_sector_sizes_go_back(self):
        # bs2all-20261128-101037's chimera-uefi-7a5946a2: luks_geometry to
        # 4096-byte sectors, then back to 512.  dm-crypt's physical sector is
        # max(its crypt sector, the disk's), so the dm devices are 512/512
        # again, not 512/4096 from the first edit's record.
        dev = "vda3"
        f = E.luks_fields(dumpx.devices(LUKS)[dev]["content"])
        p = {"dev": dev, "header_size": f["header_size"], "keyslots_size": f["keyslots_size"], "offset": f["offset"]}
        d = E.apply(LUKS, [E.build(LUKS, "luks_geometry", {**p, "sector_size": 4096})])
        self.assertEqual((dumpx.devices(d)["dm-1"]["logical_sector_size"], dumpx.devices(d)["dm-1"]["physical_sector_size"]), (4096, 4096))
        d = E.apply(d, [E.build(d, "luks_geometry", {**p, "sector_size": 512})])
        for n in ("dm-0", "dm-1"):
            k = dumpx.devices(d)[n]
            self.assertEqual((k["logical_sector_size"], k["physical_sector_size"]), (512, 512), n)
        # A 4096-byte physical disk keeps 4096 beneath 512-byte crypt sectors.
        big = copy.deepcopy(LUKS)
        dumpx.disk(big)["physical_sector_size"] = 4096
        d = E.apply(big, [E.build(big, "luks_geometry", {**p, "sector_size": 4096})])
        d = E.apply(d, [E.build(d, "luks_geometry", {**p, "sector_size": 512})])
        for n in ("dm-0", "dm-1"):
            k = dumpx.devices(d)[n]
            self.assertEqual((k["logical_sector_size"], k["physical_sector_size"]), (512, 4096), n)

    def test_luks_sector_size_leaves_its_container_alone(self):
        # LUKS on md1 (debian13-stack): cryptsetup --sector-size changes the
        # dm device, never the md array beneath it, so md1 stays 512/512 and
        # a second edit back to 512 leaves dm-0 512/512 as load makes it.
        big = copy.deepcopy(STACK)
        for x in dumpx.devices(big).values():
            if (x.get("content") or {}).get("type") == "xfs":
                x["content"]["sector_size"] = 4096
        f = E.luks_fields(dumpx.devices(big)["md1"]["content"])
        p = {"dev": "md1", "header_size": f["header_size"], "keyslots_size": f["keyslots_size"], "offset": f["offset"]}
        e = E.build(big, "luks_geometry", {**p, "sector_size": 4096})
        self.assertNotIn("md1", e["sets"])
        d = E.apply(big, [e])
        sz = lambda d, n: (dumpx.devices(d)[n]["logical_sector_size"], dumpx.devices(d)[n]["physical_sector_size"])
        self.assertEqual((sz(d, "md1"), sz(d, "dm-0")), ((512, 512), (4096, 4096)))
        d = E.apply(d, [E.build(d, "luks_geometry", {**p, "sector_size": 512})])
        self.assertEqual((sz(d, "md1"), sz(d, "dm-0")), ((512, 512), (512, 512)))

    def test_renumber_keeps_partitions_in_number_order(self):
        # bko-holt's dump lists partitions by number (natural name order), and
        # judge.py compares them by index: vda2 renumbered to 4 comes last.
        e = E.build(ALPINE, "renumber", {"disk": "vda", "from": 2, "to": 4})
        d = E.apply(ALPINE, [e])
        dk = dumpx.disk(d)
        self.assertEqual([p["number"] for p in dk["partitions"]], [1, 3, 4])
        self.assertEqual([p["name"] for p in dk["partitions"]], ["vda1", "vda3", "vda4"])
        self.assertEqual(dumpx.part(dk, 4)["start_lba"], 2099200)
        # On GPT too, and a later edit works on the reordered list.
        uefi = copy.deepcopy(corpus("ubuntu26-uefi"))
        uefi["boot"]["efi"]["entries"] = []
        e1 = E.build(uefi, "renumber", {"disk": "vda", "from": 1, "to": 4})
        d1 = E.apply(uefi, [e1])
        e2 = E.build(d1, "resize", {"disk": "vda", "partition": 2, "by_sectors": -32768 * 8})
        dk = dumpx.disk(E.apply(d1, [e2]))
        self.assertEqual([p["number"] for p in dk["partitions"]], [2, 4])
        self.assertEqual(dk["partitions"][0]["sectors"], 31987712 - 32768 * 8)

    def test_moving_the_first_partition_moves_the_mbr_gap(self):
        # holt/src/bootcode.rs: post_mbr_gap.sectors is the first partition's start less one.
        self.assertEqual(dumpx.disk(ALPINE)["boot_code"]["post_mbr_gap"]["sectors"], 2047)
        d = E.apply(ALPINE, [E.build(ALPINE, "resize", {"disk": "vda", "partition": 3, "by_sectors": -4096})])
        g = E.apply(d, [E.build(d, "gap_before", {"disk": "vda", "partition": 1, "sectors": 2})])
        bc = dumpx.disk(g)["boot_code"]
        self.assertEqual(bc["post_mbr_gap"]["sectors"], 2049)
        self.assertEqual(bc["grub_core_in"], "post-mbr-gap")
        a = E.apply(ALPINE, [E.build(ALPINE, "align", {"disk": "vda", "partition": 1, "sectors": 7})])
        self.assertEqual(dumpx.disk(a)["boot_code"]["post_mbr_gap"]["sectors"], 2054)
        # A gap later on the disk leaves it be; so does swapping the first two
        # partitions (the lowest start stays).
        g2 = E.apply(d, [E.build(d, "gap_before", {"disk": "vda", "partition": 2, "sectors": 5})])
        self.assertEqual(dumpx.disk(g2)["boot_code"]["post_mbr_gap"]["sectors"], 2047)
        s = E.apply(ALPINE, [E.build(ALPINE, "swap_order", {"disk": "vda", "a": 1, "b": 2})])
        self.assertEqual(dumpx.disk(s)["boot_code"]["post_mbr_gap"]["sectors"], 2047)

    def test_xfs_4k_sectors_set_the_log_sector_too(self):
        # mkfs.xfs -s size=4096: the log's sector size, a 4 KiB log stripe
        # unit and the "sector" version bit, as the restored dump has them.
        e = E.build(ALPINE, "xfs_geometry", {"fs": "vda3", "sector_size": 4096})
        c = dumpx.part(dumpx.disk(E.apply(ALPINE, [e])), 3)["content"]
        self.assertEqual((c["sector_size"], c["log_sector_size"], c["log_stripe_unit"]), (4096, 4096, 4096))
        self.assertEqual(c["version_flags"], ["attr", "nlink", "align", "logv2", "sector", "extflg", "dirv2", "morebits"])
        # A resize after it keeps them; back to 512 drops them again.
        d = E.apply(ALPINE, [e])
        d = E.apply(d, [E.build(d, "resize", {"disk": "vda", "partition": 3, "by_sectors": -4096})])
        self.assertEqual(dumpx.part(dumpx.disk(d), 3)["content"]["log_stripe_unit"], 4096)
        back = E.apply(d, [E.build(d, "xfs_geometry", {"fs": "vda3", "sector_size": 512})])
        c0, c2 = dumpx.part(dumpx.disk(ALPINE), 3)["content"], dumpx.part(dumpx.disk(back), 3)["content"]
        for k in ("log_sector_size", "log_stripe_unit", "version_flags"):
            self.assertEqual(c2[k], c0[k], k)

    def test_xfs_sector_fields_only_when_the_sector_size_changes(self):
        # A log stripe unit set by hand (4096 on 512-byte sectors) stays
        # through a resize and an xfs_geometry that leaves the sector size.
        src = copy.deepcopy(ALPINE)
        c = dumpx.part(dumpx.disk(src), 3)["content"]
        c["log_stripe_unit"] = 4096
        d = E.apply(src, [E.build(src, "resize", {"disk": "vda", "partition": 3, "by_sectors": -4096})])
        self.assertEqual(dumpx.part(dumpx.disk(d), 3)["content"]["log_stripe_unit"], 4096)
        e = E.build(src, "xfs_geometry", {"fs": "vda3", "ag_count": 5})
        self.assertNotIn("log_stripe_unit", e["sets"]["vda3"]["content"])
        self.assertEqual(dumpx.part(dumpx.disk(E.apply(src, [e])), 3)["content"]["log_stripe_unit"], 4096)
        # A change of sector size sets it as mkfs.xfs -s does.
        e = E.build(src, "xfs_geometry", {"fs": "vda3", "sector_size": 4096})
        self.assertEqual(e["sets"]["vda3"]["content"]["log_stripe_unit"], 4096)

    def test_swap_size_is_whole_pages(self):
        # bko-holt's dump: a swap's size_bytes is (last_page + 1) pages
        # (holt/src/probe/misc.rs), not its partition's bytes.
        e = E.build(ALPINE, "align", {"disk": "vda", "partition": 2, "sectors": 940})
        p = dumpx.part(dumpx.disk(E.apply(ALPINE, [e])), 2)
        self.assertEqual(p["size_bytes"], 2147002368)
        self.assertEqual(p["content"]["last_page"], 524169)
        self.assertEqual(p["content"]["size_bytes"], 2147000320)
        self.assertEqual(e["sets"]["vda2"]["swap"]["size_bytes"], 2146996224)

    def test_chained_swap_order_moves_the_esp_and_its_hidden_sectors(self):
        uefi = copy.deepcopy(corpus("ubuntu26-uefi"))
        uefi["boot"]["efi"]["entries"] = []
        e = E.build(uefi, "swap_order", {"disk": "vda", "a": 1, "b": 2})
        d = E.apply(uefi, [e])
        esp = dumpx.part(dumpx.disk(d), 1)
        self.assertEqual(esp["start_lba"], 2048 + 31987712)
        self.assertEqual(esp["content"]["hidden_sectors"], esp["start_lba"])
        # judge.py --fit: the largest partition shrinks, the ESP after it
        # moves down, and its FAT's hidden sectors with it.
        J = fitcalc.judge()
        plan = J.fit_plan(d, -(1 << 30), 10)
        flat = {}
        J.flatten(d, "", flat)
        want = J.fit_expect(plan, flat)
        i = [k for k, dk in enumerate(d["storage"]["disks"]) if dk["name"] == "vda"][0]
        j = [k for k, p in enumerate(dumpx.disk(d)["partitions"]) if p["number"] == 1][0]
        at = f"storage.disks.{i}.partitions.{j}."
        self.assertEqual(want[at + "content.hidden_sectors"], want[at + "start_lba"])
        self.assertLess(want[at + "start_lba"], esp["start_lba"])

    def test_moved_fat_with_no_hidden_sectors_keeps_0(self):
        # FreeBSD's newfs_msdos writes 0 on a GPT partition, and load makes it
        # so where the ESP now starts (bs2a-20261221-1707's
        # freebsd15-geli-ufs-75f784a174e02564: 2161 expected, 0 restored).
        for src in ("freebsd15-geli-ufs", "freebsd15-geli"):
            d = corpus(src)
            e = E.build(d, "gap_before", {"disk": "vtbd0", "partition": 1, "sectors": 113})
            self.assertNotIn("sets", e)
            esp = dumpx.part(dumpx.disk(E.apply(d, [e])), 1)
            self.assertEqual(esp["content"]["hidden_sectors"], 0)
            self.assertEqual(esp["start_lba"], dumpx.part(dumpx.disk(d), 1)["start_lba"] + 113)


class TestModels(unittest.TestCase):
    def test_ext4_matches_the_corpus(self):
        c = dumpx.part(dumpx.disk(ALPINE), 1)["content"]
        g = GE.ext4(c["blocks"], 4096, c["inodes_per_group"], 256, c["reserved_gdt_blocks"], c["features"], 64, 16, c["reserved_blocks"])
        for k, v in g.items():
            self.assertEqual(c.get(k), v, k)

    def test_ext4_refuses_a_short_last_group(self):
        c = dumpx.part(dumpx.disk(ALPINE), 1)["content"]
        with self.assertRaises(Invalid):
            GE.ext4(32768 * 3 + 30, 4096, 8192, 256, 127, c["features"])

    def test_ext4_resize2fs_keeps_the_groups_geometry(self):
        # fail-005's layout (ipg 32096, 108 groups) on a 4 KiB-block source's
        # features, fitted 444 MiB smaller: resize2fs keeps 32768 blocks and
        # 32096 inodes a group, with fewer groups (mke2fs given the source's
        # inode count instead has to cut blocks per group).
        base = dumpx.part(dumpx.disk(corpus("ubuntu26-uefi")), 2)["content"]
        c = dict(base, blocks=3538432, inodes_per_group=32096, inodes=3466368, reserved_gdt_blocks=261, reserved_blocks=176921)
        n = 3538432 - 444 * 256
        g = GE.ext4_resize2fs(c, n)
        self.assertEqual((g["blocks"], g["blocks_per_group"], g["inodes_per_group"]), (n, 32768, 32096))
        self.assertEqual(g["inodes"], 105 * 32096)
        self.assertGreater(c["inodes"], 105 * 8 * 4096)   # what fail-005 trips on: -N past groups x 8 x block size
        # Descriptors: 108 and 105 groups both take 2 blocks (64 to a block), so the reserve stays.
        self.assertEqual(g["reserved_gdt_blocks"], 261)
        # The same numbers as the generator's own mke2fs model at that size.
        m = GE.ext4(n, 4096, 32096, 256, 261, c["features"], 64)
        for k in ("blocks", "inodes", "inodes_per_group", "blocks_per_group"):
            self.assertEqual(g[k], m[k], k)
        # A last group too small for its overhead is dropped; growing past a
        # descriptor block's 64 groups takes a reserved GDT block.
        self.assertEqual(GE.ext4_resize2fs(c, 32768 * 100 + 10)["blocks"], 32768 * 100)
        self.assertEqual(GE.ext4_resize2fs(c, 32768 * 129)["reserved_gdt_blocks"], 260)

    def test_mke2fs_resize_inverts_its_own_formula(self):
        c = dumpx.part(dumpx.disk(ALPINE), 1)["content"]
        c1 = dict(c, block_size=1024, blocks=1048574, blocks_per_group=8192, first_data_block=1, reserved_gdt_blocks=127)
        r = GE.mke2fs_resize_for(c1)
        # mke2fs: rsv = ceil(ceil(resize/bpg)/gdpb) - ceil(ceil(blocks/bpg)/gdpb)
        gdpb = 1024 // 64
        rsv = GE.cdiv(GE.cdiv(r, 8192), gdpb) - GE.cdiv(GE.cdiv(1048574, 8192), gdpb)
        self.assertEqual(rsv, 127)

    def test_xfs(self):
        c = dumpx.part(dumpx.disk(ALPINE), 3)["content"]
        g = GE.xfs(c["blocks"], 4096, c["ag_blocks"], c["log_blocks"], 512, 512, c["features"])
        self.assertEqual(g["ag_count"], 4)
        with self.assertRaises(Invalid):
            GE.xfs(c["blocks"], 4096, c["blocks"] - 100, c["log_blocks"], 512, 512, c["features"])   # last AG under 16 MiB
        with self.assertRaises(Invalid):
            GE.xfs(60000, 4096, 30000, 16384, 512, 512, c["features"])   # under 300 MiB

    def test_xfs_log_within_mkfs_limit(self):
        # xfsprogs' XFS_MAX_LOG_BYTES (2 GiB - 10 MiB) and XFS_MAX_LOG_BLOCKS
        # (2^20), the same in 5.13 and 6.x: slackware15-uefi-5125fd5f9417d3ee
        # drew 522322 4 KiB blocks (2139430912 bytes), "Value is too large".
        def mkfs_takes(lb, bs):
            return lb <= 1048576 and lb * bs <= 2147483648 - 10485760
        self.assertFalse(mkfs_takes(522322, 4096))
        c = dumpx.part(dumpx.disk(ALPINE), 3)["content"]
        for bs in (1024, 2048, 4096, 8192, 65536):
            top = GE.xfs_log_max_blocks(bs)
            self.assertTrue(mkfs_takes(top, bs) and not mkfs_takes(top + 1, bs), bs)
            blocks = (1 << 42) // bs
            GE.xfs(blocks, bs, blocks // 4, top, 512, 512, c["features"])
            with self.assertRaises(Invalid):
                GE.xfs(blocks, bs, blocks // 4, top + 1, 512, 512, c["features"])

    def test_xfs_largest_drawn_log_is_taken(self):
        # The draw's top end, on a filesystem whose AGs don't bound the log:
        # uniform walks down from its upper end, so the first log the draw
        # keeps is the largest it can draw.
        class Top(random.Random):
            k = 0

            def sample(self, xs, n):
                return ["log_blocks"]

            def uniform(self, a, b):
                self.k += 1
                return b - (b - a) * self.k / 4000

        for bs in (1024, 2048, 4096):
            d = copy.deepcopy(ALPINE)
            c = dumpx.part(dumpx.disk(d), 3)["content"]
            c.update(block_size=bs, blocks=(1 << 42) // bs, ag_count=4, ag_blocks=(1 << 40) // bs)
            lb = G.draw_xfs_geometry(Top(1), d)[0][1]["log_blocks"]
            top = GE.xfs_log_max_blocks(bs)
            self.assertLessEqual(lb, top, bs)
            self.assertGreater(lb, top * 0.99, bs)
            self.assertLessEqual(lb * bs, 2147483648 - 10485760)
            self.assertLessEqual(lb, 1048576)

    def test_luks2(self):
        self.assertEqual(GE.luks2(1 << 30, 16384, 16744448, 16777216, 512, 1)["payload_bytes"], (1 << 30) - 16777216)
        with self.assertRaises(Invalid):
            GE.luks2(1 << 30, 16384, 16744448, 16384, 512, 1)   # offset inside the header


class TestRules(unittest.TestCase):
    def test_the_source_is_valid(self):
        for d in (ALPINE, LUKS, STACK, LVM, VOID):
            self.assertEqual(rules.check(d, d, []), [], d["os"]["id"])

    def test_rule1_data_must_fit(self):
        d = copy.deepcopy(ALPINE)
        m = next(m for m in d["storage"]["mounts"] if m["target"] == "/")
        m["used_bytes"] = 13 << 30
        self.assertTrue([r for r in rules.rule1(d) if r[0] == 1])

    def test_rule1_planted_content_counts(self):
        self.assertEqual(rules.rule1(ALPINE), [])
        self.assertTrue(rules.rule1(ALPINE, {"/boot": (2 << 30, 10)}))

    def test_rule2_tables(self):
        e = {"op": "ext4_geometry", "fs": "vda1", "block_size": 8192}
        self.assertTrue(rules.rule2(ALPINE, [e]))
        self.assertFalse(rules.rule2(ALPINE, [dict(e, block_size=2048)]))

    def test_rule3_identifiers(self):
        d = copy.deepcopy(ALPINE)
        dumpx.part(dumpx.disk(d), 1)["content"]["uuid"] = "00000000-0000-4000-8000-000000000000"
        self.assertTrue([r for r in rules.rule3(ALPINE, d, []) if r[0] == 3])

    def test_rule3_named_by_number(self):
        d = copy.deepcopy(ALPINE)
        d["storage"]["fstab"][0]["spec"] = "/dev/vda3"
        e = E.build(d, "renumber", {"disk": "vda", "from": 3, "to": 4})
        bad = rules.rule3(d, E.apply(d, [e]), [e])
        self.assertTrue(any("names it by number" in r[1] for r in bad), bad)
        # Through PARTUUID too: on MBR it's the number.
        d = copy.deepcopy(ALPINE)
        d["boot"]["cmdline"]["raw"] = "root=PARTUUID=bc000001-03 ro"
        e = E.build(d, "renumber", {"disk": "vda", "from": 3, "to": 4})
        self.assertTrue(rules.rule3(d, E.apply(d, [e]), [e]))

    def test_rule3_grub_without_search(self):
        d = copy.deepcopy(ALPINE)
        d["boot"]["grub"]["grub_cfg"]["search_uuids"] = []
        e = E.build(d, "swap_order", {"disk": "vda", "a": 1, "b": 2})
        self.assertTrue(rules.rule3(d, E.apply(d, [e]), [e]))


class TestGenerator(unittest.TestCase):
    def test_deterministic(self):
        a = G.generate("alpine324", "gen:x", ALPINE, 4217)
        b = G.generate("alpine324", "gen:x", ALPINE, 4217)
        self.assertEqual(C.text(a), C.text(b))
        self.assertNotEqual(C.case_hash(a), C.case_hash(G.generate("alpine324", "gen:x", ALPINE, 4218)))

    def test_every_case_keeps_the_rules(self):
        for d, name in ((ALPINE, "alpine324"), (LUKS, "ubuntu26-luks"), (STACK, "debian13-stack"), (LVM, "rocky10-lvm"), (VOID, "void-musl")):
            ops = set()
            for seed in range(60):
                c = G.generate(name, None, d, seed)
                dr = C.replay(c, d)
                self.assertEqual(rules.check(d, dr, c["edits"], G.planted_of(d, c.get("content"))), [], (name, seed))
                ops |= {e["op"] for e in c["edits"]}
                if any(C.targets(c, dr)[dk["name"]] < dk["size_bytes"] for dk in dumpx.disks(dr)):
                    self.assertIn("--fit-largest", c["load_options"], (name, seed))
            self.assertGreaterEqual(len(ops), 4, (name, ops))

    def test_lvm_and_luks_edits_are_drawn(self):
        ops = set()
        for seed in range(80):
            ops |= {e["op"] for e in G.generate("ubuntu26-luks", None, LUKS, seed)["edits"]}
        self.assertTrue({"lv_split", "lv_resize", "luks_geometry", "ext4_geometry"} <= ops, ops)

    def test_case_file_round_trip(self):
        c = G.generate("alpine324", "gen:" + "a" * 64, ALPINE, 7)
        c["name"] = C.name_of(c)
        with tempfile.TemporaryDirectory() as t:
            p = os.path.join(t, "x.case")
            C.write(p, c)
            back = C.read(p)
        self.assertEqual(back, json.loads(json.dumps(c)))
        self.assertEqual(C.case_hash(back), C.case_hash(c))

    def test_steers_around_fail_005(self):
        # An ext4 / whose inode count needs nearly all of its groups at 8 x
        # block size each: a fit that takes a few groups away trips fail-005.
        d = copy.deepcopy(corpus("ubuntu26-uefi"))
        d["boot"]["efi"]["entries"] = []
        d = E.apply(d, [E.build(d, "resize", {"disk": "vda", "partition": 2, "by_sectors": -6144})])
        rsv = dumpx.part(dumpx.disk(d), 2)["content"]["reserved_gdt_blocks"]
        d = E.apply(d, [E.build(d, "ext4_geometry", {"fs": "vda2", "inodes_per_group": 32096, "reserved_gdt_blocks": rsv})])
        size = dumpx.disk(d)["size_bytes"]
        small, big = {"vda": size - (64 << 20)}, {"vda": size - (1 << 30)}
        self.assertEqual(fitcalc.ext_inodes_past_groups(d, small, fitcalc.pct_needed(d, small)), [])
        self.assertEqual(fitcalc.ext_inodes_past_groups(d, big, fitcalc.pct_needed(d, big)),
                         ["fail-005: vda2's 3915712 inodes in 114 groups of at most 32768"])
        # Tier 0's dry run expects the fitted size judge.py works out, as
        # resize2fs would leave it: 114 groups of 32,096 inodes, 32,768 blocks.
        from bs2lib import tier0 as T0
        nb = T0.fit_blocks(d, big, {"load_options": ["--fit-largest", "7"]})
        self.assertEqual(nb, {"vda2": 3736320})
        g = GE.ext4_resize2fs(dumpx.part(dumpx.disk(d), 2)["content"], nb["vda2"])
        self.assertEqual((g["blocks_per_group"], g["inodes"]), (32768, 114 * 32096))
        # Seed 99 draws a target that far down; with fail-005 known, the draw
        # keeps the rest of the case and drops the target and its fit.
        known = G.KNOWN
        try:
            G.KNOWN = tuple(k for k in known if k != "fail-005")
            c = G.generate("t", None, d, 99, n_edits=0, with_content=False)
            self.assertIn("--fit-largest", c["load_options"])
            G.KNOWN = tuple(known) + ("fail-005",)   # the steer, for an older bko-holt
            st = G.Stats()
            c = G.generate("t", None, d, 99, n_edits=0, with_content=False, stats=st)
        finally:
            G.KNOWN = known
        self.assertNotIn("--fit-largest", c["load_options"])
        self.assertFalse(any(e["op"] == "target_size" for e in c["edits"]))
        self.assertIn("target_size: fail-005", st.discarded)

    def test_fail_002_steer_only_while_known(self):
        # fail-002 is fixed (bko-holt e8986b2): /boot's partition on a UEFI
        # source that boots from the fallback loader is renumbered again; the
        # steer keeps it out only while generate.KNOWN names it.
        import random
        d = corpus("gentoo")   # GRUB's copy at EFI/BOOT; /boot on vda3
        self.assertTrue(G.boots_from_fallback(d))
        nums = {p["number"] for p in dumpx.disk(d)["partitions"] if p["name"] in G.boot_parts(d)}
        self.assertTrue(nums)

        def froms():
            out = set()
            for k in range(200):
                r = G.draw_renumber(random.Random(k), d)
                out |= {e[1]["from"] for e in r or []}
            return out
        self.assertNotIn("fail-002", G.KNOWN)
        self.assertTrue(froms() & nums)
        known = G.KNOWN
        try:
            G.KNOWN = tuple(known) + ("fail-002",)   # the steer, for an older bko-holt
            got = froms()
        finally:
            G.KNOWN = known
        self.assertTrue(got)
        self.assertFalse(got & nums)

    def test_new_uuids_only_when_built(self):
        for seed in range(100):
            self.assertNotIn("--new-uuids", G.generate("ubuntu26-luks", None, LUKS, seed)["load_options"])
        self.assertTrue(any("--new-uuids" in G.generate("ubuntu26-luks", None, LUKS, s, caps={"new_uuids": True})["load_options"] for s in range(100)))


class TestShrinker(unittest.TestCase):
    def test_drops_what_doesnt_matter(self):
        # A fake failure: "fails" whenever an edit resizes partition 3 by over 1000 sectors.
        c = None
        for seed in range(300):
            x = G.generate("alpine324", None, ALPINE, seed)
            if any(e["op"] == "resize" and e["partition"] == 3 and abs(e["by_sectors"]) > 1000 for e in x["edits"]) and len(x["edits"]) >= 3:
                c = x
                break
        self.assertIsNotNone(c)

        def fails(case):
            return any(e["op"] == "resize" and e["partition"] == 3 and abs(e["by_sectors"]) > 1000 for e in case["edits"])
        sh = S.Shrinker(ALPINE, fails, budget=200, log=lambda *a: None)
        best = sh.shrink(c)
        self.assertTrue(fails(best))
        self.assertEqual([e["op"] for e in best["edits"]], ["resize"])
        # Moved halfway back towards zero while it still failed.
        self.assertLessEqual(abs(best["edits"][0]["by_sectors"]), 2000)
        self.assertFalse(best.get("content"))

    def test_ddmin(self):
        self.assertEqual(S.ddmin(list(range(10)), lambda xs: 3 in xs and 7 in xs), [3, 7])
        self.assertEqual(S.ddmin([1, 2], lambda xs: True), [])

    def test_rebuild_refuses_what_no_longer_fits(self):
        e1 = E.build(ALPINE, "renumber", {"disk": "vda", "from": 3, "to": 4})
        e2 = E.build(E.apply(ALPINE, [e1]), "resize", {"disk": "vda", "partition": 4, "by_sectors": -2048})
        self.assertIsNotNone(S.rebuild(ALPINE, [e1, e2]))
        self.assertIsNone(S.rebuild(ALPINE, [e2]))   # partition 4 isn't there without the renumber


class TestContent(unittest.TestCase):
    def test_plan_is_seeded_and_fits_the_fs(self):
        a = CT.plan({"recipe": "alpine-small-2", "seed": 3}, "xfs")
        self.assertEqual(a, CT.plan({"recipe": "alpine-small-2", "seed": 3}, "xfs"))
        self.assertNotEqual(a, CT.plan({"recipe": "alpine-small-2", "seed": 4}, "xfs"))
        kinds = {e["kind"] for e in a}
        self.assertTrue({"file", "dir", "hardlink", "symlink", "fifo", "chr", "blk"} <= kinds, kinds)
        longest = max(len(bytes.fromhex(e["path"])) for e in a)
        self.assertGreater(longest, 3500)
        self.assertLess(longest, 3900)
        deep = max(len(bytes.fromhex(e["path"])) for e in CT.plan({"recipe": "alpine-small-1", "seed": 3}, "xfs"))
        self.assertGreater(deep, 4096)
        self.assertLessEqual(max(len(bytes.fromhex(e["to"])) for e in a if e["kind"] == "symlink"), 1024)   # XFS's limit
        self.assertFalse(any(e.get("xattrs") for e in CT.plan({"recipe": "alpine-small-2", "seed": 3}, "vfat")))

    def test_geometry_keeps_what_is_in_use(self):
        # bs2a-20261118-1757's alpine324-uefi-e738f619b03b8ce0: an
        # ext4_geometry to 1 KiB blocks kept the source's free inodes beside
        # its own inode count, so the drifted dump said millions in use;
        # load refused the --fit-largest shrink the generator had drawn.
        d = copy.deepcopy(corpus("ubuntu26-uefi"))
        d["boot"]["efi"]["entries"] = []
        src = dumpx.part(dumpx.disk(d), 2)
        used_i, used_b = dumpx.used_inodes(src), (src["content"]["blocks"] - src["content"]["free_blocks"]) * 4096
        self.assertEqual(used_i, 151656)
        e = E.build(d, "ext4_geometry", {"fs": "vda2", "block_size": 1024, "inodes_per_group": 3464, "reserved_gdt_blocks": 256})
        c = e["sets"]["vda2"]["content"]
        self.assertEqual((c["inodes"], c["free_inodes"]), (6765192, 6765192 - used_i))
        # The same bytes in 1 KiB blocks, with the inode tables' growth.
        self.assertEqual(c["blocks"] - c["free_blocks"], -(-(used_b + (6765192 - 999744) * 256) // 1024))
        dd = E.apply(d, [e])
        size = dumpx.disk(dd)["size_bytes"]
        t = {"vda": size - (2 << 30)}
        pct = fitcalc.pct_needed(dd, t)
        self.assertEqual(fitcalc.fits_after(dd, t, pct), [])
        # The case as generator 3 drew it: what load refused, rule 1 now refuses too.
        stale = copy.deepcopy(e)
        for k in ("free_inodes", "free_blocks"):
            del stale["sets"]["vda2"]["content"][k]
        self.assertEqual(fitcalc.fits_after(E.apply(d, [stale]), t, pct),
                         [(1, "after --fit-largest, vda2 has 5878408 inodes for 5917104 in use and 5% to spare")])
        # And a filesystem truly that full of inodes, by load's own rule.
        full = copy.deepcopy(dd)
        dumpx.part(dumpx.disk(full), 2)["content"]["free_inodes"] = 600000
        self.assertEqual(fitcalc.fits_after(full, t, pct),
                         [(1, "after --fit-largest, vda2 has 5878408 inodes for 6165192 in use and 5% to spare")])
        # A resize keeps them too: one group fewer, its inode table's blocks freed.
        c = E.build(d, "resize", {"disk": "vda", "partition": 2, "by_sectors": -6144})["sets"]["vda2"]["content"]
        self.assertEqual(c["inodes"] - c["free_inodes"], used_i)
        self.assertEqual((c["blocks"] - c["free_blocks"]) * 4096, used_b - 8128 * 256)
        # XFS's free blocks follow its blocks.
        x = E.build(ALPINE, "resize", {"disk": "vda", "partition": 3, "by_sectors": -(1 << 20)})["sets"]["vda3"]["content"]
        a = dumpx.part(dumpx.disk(ALPINE), 3)["content"]
        self.assertEqual(x["blocks"] - x["free_blocks"], a["blocks"] - a["free_blocks"])

    def test_long_symlink_fits_the_restored_fs(self):
        c = {"recipe": "alpine-small-2", "seed": 3}

        def long(entries):
            return len(bytes.fromhex(next(e for e in entries if bytes.fromhex(e["path"]) == b"a/long")["to"]))
        # The recipes stay as they were where nothing shrinks.
        self.assertEqual(long(CT.plan(c, "ext4")), 4083)
        self.assertEqual(long(CT.plan(c, "xfs")), 1003)
        self.assertEqual(long(CT.plan(c, "ext4", symlink_max=4095)), 4083)
        self.assertEqual(CT.symlink_max(ALPINE), 1024)   # / (srv/bs2) is XFS
        # An ext4 root drifted to 2 KiB blocks stores 2,047 bytes at most.
        uefi = corpus("ubuntu26-uefi")
        self.assertEqual(CT.symlink_max(uefi), 4095)
        rc = dumpx.part(dumpx.disk(uefi), 2)["content"]
        e = E.build(uefi, "ext4_geometry", {"fs": "vda2", "block_size": 2048, "inodes_per_group": rc["inodes_per_group"] // 2,
                                             "reserved_gdt_blocks": 256})
        lim = CT.symlink_max(E.apply(uefi, [e]))
        self.assertEqual(lim, 2047)
        a, b = CT.plan(c, "ext4"), CT.plan(c, "ext4", symlink_max=lim)
        self.assertLessEqual(long(b), 2047)
        self.assertGreater(long(b), 2000)
        # The same entries and indexes, so a shrunk case's "only" still means the same.
        self.assertEqual([(x["i"], x["path"]) for x in a], [(x["i"], x["path"]) for x in b])
        self.assertEqual(long(CT.plan(c, "ext4", symlink_max=1023)), 1023)
        # bs2-host plant takes the tighter of the source's limit (planted
        # there first) and the restored layout's: a 1 KiB-block source.
        self.assertEqual(CT.fs_symlink_max("ext4", 1024), 1023)
        self.assertEqual(CT.fs_symlink_max("xfs", 4096), 1024)
        self.assertIsNone(CT.fs_symlink_max("btrfs", 4096))
        self.assertEqual(CT.tightest(CT.fs_symlink_max("ext4", 1024), lim), 1023)
        self.assertEqual(CT.tightest(CT.fs_symlink_max("ext4", 4096), lim), 2047)
        self.assertEqual(CT.tightest(None, None), None)
        self.assertEqual(long(CT.plan(c, "ext4", symlink_max=CT.tightest(CT.fs_symlink_max("ext4", 1024), lim))), 1023)

    def test_only_keeps_hardlinks_whole(self):
        a = CT.plan({"recipe": "alpine-small-2", "seed": 3}, "ext4")
        keep = [e["i"] for e in a if e["kind"] == "hardlink"][:1]
        b = CT.plan({"recipe": "alpine-small-2", "seed": 3, "only": keep}, "ext4")
        self.assertEqual(b, [])


class TestDeepTree(unittest.TestCase):
    """The deep tree's compare (fail-001's shrink): whether there is a tree
    to compare comes from the case's plan, not an empty source record."""

    C1 = {"recipe": "alpine-small-1", "seed": 3}

    def deep_ix(self, content):
        return [e["i"] for e in CT.plan(content, "ext4") if bytes.fromhex(e["path"]).startswith(b"deep")]

    def test_deep_planned_follows_only(self):
        full = CT.deep_planned(self.C1)
        self.assertGreater(max(len(bytes.fromhex(k)) for k in full), 4096)
        self.assertEqual(full, [e["path"] for e in CT.plan(self.C1, "xfs") if bytes.fromhex(e["path"]).startswith(b"deep")])
        self.assertEqual(CT.deep_planned(dict(self.C1, only=[])), [])
        shallow = [e["i"] for e in CT.plan(self.C1, "ext4") if not bytes.fromhex(e["path"]).startswith(b"deep")]
        self.assertEqual(CT.deep_planned(dict(self.C1, only=shallow)), [])
        ix = self.deep_ix(self.C1)
        self.assertEqual(len(CT.deep_planned(dict(self.C1, only=ix[:2]))), 2)
        self.assertEqual(CT.deep_planned(None), [])
        self.assertEqual(CT.deep_planned({}), [])

    def test_verdict(self):
        planned = CT.deep_planned(dict(self.C1, only=self.deep_ix(self.C1)[:2]))
        rec = {k: {"mode": 0o40755} for k in planned}
        # No deep tree planned: an empty record is what's expected, not a failure.
        self.assertEqual(CT.deep_verdict([], {}, {}), ("none", []))
        # Planned and recorded empty: missing, not "differs".
        v, lines = CT.deep_verdict(planned, {}, {})
        self.assertEqual(v, "missing")
        self.assertEqual(len(lines), 2)
        self.assertEqual(CT.deep_verdict(planned, {planned[0]: {}}, {planned[0]: {}})[0], "missing")
        self.assertEqual(CT.deep_verdict(planned, rec, dict(rec)), ("agrees", []))
        v, lines = CT.deep_verdict(planned, rec, {planned[0]: rec[planned[0]]})
        self.assertEqual(v, "differs")
        self.assertIn("-> None", lines[0])

    def test_bs2_host_deep_compare_exit_codes(self):
        host = os.path.join(BS2, "bs2-host")
        with tempfile.TemporaryDirectory() as t:
            src, empty = os.path.join(t, "src"), os.path.join(t, "empty")
            os.makedirs(src)
            os.makedirs(empty)
            some = dict(self.C1, only=self.deep_ix(self.C1)[:3])
            self.assertEqual(CT.plant(src, CT.plan(some, "ext4")), [])

            def case(content):
                p = os.path.join(t, f"c{len(os.listdir(t))}.case")
                C.write(p, {"source": "alpine324", "edits": [], "content": content})
                return p

            def deep(*args):
                return subprocess.run([sys.executable, host, "deep", *args], capture_output=True, text=True)
            rec, rec0 = os.path.join(t, "src.json"), os.path.join(t, "empty.json")
            self.assertEqual(deep("record", src, rec).returncode, 0)
            self.assertEqual(deep("record", empty, rec0).returncode, 0)
            with open(rec0) as f:
                self.assertEqual(json.load(f), {})
            with_some, with_none = case(some), case(dict(self.C1, only=[]))
            self.assertEqual(deep("compare", src, rec, "--case", with_some).returncode, 0)
            r = deep("compare", empty, rec, "--case", with_some)
            self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
            # fail-001's shrink: "only": [] plants no deep tree, so nothing to compare.
            r = deep("compare", empty, rec0, "--case", with_none)
            self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
            self.assertIn("plants no deep tree", r.stdout)
            # Planted, but the source's record is empty: its own check, not "differs".
            r = deep("compare", empty, rec0, "--case", with_some)
            self.assertEqual(r.returncode, 4, r.stdout + r.stderr)
            self.assertIn("planned entries not in the source's record", r.stdout.splitlines()[-1])
            self.assertEqual(deep("compare", src, rec).returncode, 2)   # --case is required


class TestTier0Targets(unittest.TestCase):
    """Tier 0 plans onto the targets tier 1's rescuer has (ht1.sh: vdb, vdc, ...
    after its own vda), since load's Slackware check judges a target by its
    name's driver class and place."""

    def test_rescue_names(self):
        from bs2lib import tier0 as T0
        self.assertEqual(T0.rescue_names(corpus("slackware15")), {"vda": "vdb"})
        two = copy.deepcopy(STACK)
        names = [d["name"] for d in dumpx.disks(two)]
        self.assertEqual(T0.rescue_names(two), {n: "vd" + "bcdefghijk"[i] for i, n in enumerate(names)})
        # RAM disks and zvols get none (dumpx.disks, as bs2_plan.rs's dumped_disks).
        self.assertTrue(len(ALPINE["storage"]["disks"]) > len(dumpx.disks(ALPINE)))
        self.assertEqual(list(T0.rescue_names(ALPINE).values()), ["vdb"])
        # The kernel's letters past vdz: base 26, no zero digit.
        many = {"storage": {"disks": [{"name": f"d{i}", "kind": "disk"} for i in range(27)]}}
        got = T0.rescue_names(many)
        self.assertEqual((got["d0"], got["d24"], got["d25"], got["d26"]), ("vdb", "vdz", "vdaa", "vdab"))

    def test_jobs_name_the_targets(self):
        from bs2lib import tier0 as T0
        slack = corpus("slackware15")
        with tempfile.TemporaryDirectory() as w:
            with open(T0.plan_jobs([("c1", {"edits": []}, slack, {"vda": 1 << 34})], w)) as f:
                job = json.loads(f.readline())
        self.assertEqual(job["names"], {"vda": "vdb"})

    def test_an_older_planner_is_harness(self):
        # A bs2_plan that ignores "names" plans onto sdq: never a FAIL of load's.
        from bs2lib import tier0 as T0
        slack = corpus("slackware15")
        old = {"id": "c1", "code": 4, "out": "#   - Slackware: ... of the sd class ...\n", "err": "", "violations": [], "checked": [],
               "maps": [["vda", "sdq", 1 << 34]]}
        v, why = T0.judge_one("c1", {"edits": []}, slack, {"vda": 1 << 34}, old, None, {})
        self.assertEqual(v, "HARNESS", why)
        self.assertIn("older bs2_plan", why[0])
        new = dict(old, code=0, out="# plan\n", maps=[["vda", "vdb", 1 << 34]])
        self.assertEqual(T0.judge_one("c1", {"edits": []}, slack, {"vda": 1 << 34}, new, None, {})[0], "PASS")
        # load's own refusal onto tier 1's targets is still a FAIL.
        refused = dict(old, maps=[["vda", "vdb", 1 << 34]])
        self.assertEqual(T0.judge_one("c1", {"edits": []}, slack, {"vda": 1 << 34}, refused, None, {})[0], "FAIL")

    def test_an_older_mkfs_xfs_without_features_it_lacks(self):
        # load's mkfs.xfs (for the rescue's xfsprogs) turns off features the
        # source's xfsprogs 5.13 (slackware15-uefi) doesn't know: a dry run in
        # it leaves those off by leaving them out.  Never one turned on.
        from bs2lib import tier0 as T0
        a = ["mkfs.xfs", "-f", "-m", "crc=1,uuid=u1,metadir=0", "-i", "sparse=1,nrext64=0,size=512,exchange=0", "-n", "parent=0", "/x"]
        b = T0.without_unknown_off(a, "unknown option -m metadir=0\nUsage: ...")
        self.assertEqual(b, ["mkfs.xfs", "-f", "-m", "crc=1,uuid=u1", "-i", "sparse=1,nrext64=0,size=512,exchange=0", "-n", "parent=0", "/x"])
        b = T0.without_unknown_off(b, "unknown option -i nrext64=0")
        b = T0.without_unknown_off(b, "unknown option -i exchange=0")
        self.assertEqual(T0.without_unknown_off(b, "unknown option -n parent=0"), ["mkfs.xfs", "-f", "-m", "crc=1,uuid=u1", "-i", "sparse=1,size=512", "/x"])
        self.assertIsNone(T0.without_unknown_off(a, "unknown option -m reflink=1"))
        self.assertIsNone(T0.without_unknown_off(["mkfs.xfs", "-m", "reflink=1", "/x"], "unknown option -m reflink=1"))
        self.assertIsNone(T0.without_unknown_off(a, "mkfs.xfs: cannot open /x"))
        self.assertIsNone(T0.without_unknown_off(a, "unknown option -l metadir=0"))   # (not where it says)


class TestSweep(unittest.TestCase):
    def test_expected(self):
        c = {"load_options": ["--new-uuids", "--fit-largest", "10", "--snapshot", "@1", "--removable"]}
        self.assertEqual(sweep.expected(c), {"new_uuids": True, "no_nvram": False, "removable": True, "fit": 10, "snapshot": 1,
                                             "reformat": []})
        c = {"load_options": ["--reformat", "/=ext4", "--removable", "--reformat", "/home=xfs"]}
        self.assertEqual(sweep.expected(c)["reformat"], ["/=ext4", "/home=xfs"])

    def test_touches_esp(self):
        uefi = corpus("ubuntu26-uefi")
        # (Its NVRAM names vda1 by number: such an ESP isn't moved at all.)
        with self.assertRaises(Invalid):
            E.build(uefi, "renumber", {"disk": "vda", "from": 1, "to": 9})
        uefi = copy.deepcopy(uefi)
        uefi["boot"]["efi"]["entries"] = []
        e = E.build(uefi, "renumber", {"disk": "vda", "from": 1, "to": 9})
        self.assertTrue(C.touches_esp({"edits": [e]}, uefi))
        self.assertFalse(C.touches_esp({"edits": []}, uefi))
        self.assertTrue(C.touches_esp({"edits": [], "load_options": ["--removable"]}, uefi))


class TestReservation(unittest.TestCase):
    """A case's RAM disk (case.disk_gib): ext inode tables on LUKS are written out in full."""

    def test_luks_inode_tables_raise_it(self):
        # alpine324-luks-4566bc24a61c4490's shape: 1024-byte inodes, 4x as many as the source's,
        # on an LV on LUKS (ubuntu26-luks: ubuntu-vg/ubuntu-lv, 655360 x 256 = 0.16 GiB of table).
        e = E.build(LUKS, "ext4_geometry", {"fs": "ubuntu-vg/ubuntu-lv", "inode_size": 1024, "inodes_per_group": 26016})
        c = {"edits": [e]}
        got = E.apply(LUKS, [e])
        cc = dumpx.resolve(got, "ubuntu-vg/ubuntu-lv")["content"]
        grow = cc["inodes"] * 1024 - 655360 * 256
        self.assertEqual(C.itable_growth(c, LUKS), grow)
        self.assertGreater(grow, 1 << 30)
        self.assertEqual(C.disk_gib(c, LUKS), 2 + -(-grow // (1 << 30)))
        self.assertGreaterEqual(C.disk_gib(c, LUKS), 4)
        self.assertEqual(C.disk_gib(c, LUKS, ceiling=3.5), 3)   # never past the host's ceiling
        self.assertEqual(C.disk_gib(c, LUKS, base=6), 6 + -(-grow // (1 << 30)))

    def test_plain_disks_and_smaller_tables_keep_the_base(self):
        # Off LUKS the zeroes stay zero clusters (alpine324-uefi's 3.4 GiB tables peaked at 1.4 GiB).
        e = E.build(ALPINE, "ext4_geometry", {"fs": "vda1", "inode_size": 1024})
        self.assertEqual(C.itable_growth({"edits": [e]}, ALPINE), 0)
        self.assertEqual(C.disk_gib({"edits": [e]}, ALPINE), 2)
        # Fewer inodes on LUKS than the source's: nothing past the base.
        e = E.build(LUKS, "ext4_geometry", {"fs": "ubuntu-vg/ubuntu-lv", "inodes_per_group": 4096})
        self.assertEqual(C.itable_growth({"edits": [e]}, LUKS), 0)
        self.assertEqual(C.disk_gib({"edits": [e]}, LUKS), 2)
        self.assertEqual(C.disk_gib({"edits": []}, LUKS, ceiling=1), 2)   # (and never under the base)

class TestJudgeExpect(unittest.TestCase):
    def judge(self, *args):
        return subprocess.run([sys.executable, JUDGE] + list(args), capture_output=True, text=True)

    def test_expect_against_the_drifted_layout(self):
        e = E.build(ALPINE, "renumber", {"disk": "vda", "from": 3, "to": 4})
        d = E.apply(ALPINE, [e])
        with tempfile.TemporaryDirectory() as t:
            a, b = os.path.join(t, "drifted.json"), os.path.join(t, "dst.json")
            dump(d, a)
            dst = copy.deepcopy(d)
            dumpx.part(dumpx.disk(dst), 4)["devno"] = "259:7"
            dst["storage"]["topology"] = {"something": {}}
            dump(dst, b)
            r = self.judge("--expect", a, b)
            self.assertEqual(r.returncode, 0, r.stdout)
            # Without --expect the kernel's numbers are compared.
            self.assertEqual(self.judge(a, b).returncode, 1)
            # The source isn't the drifted layout.
            dump(ALPINE, a)
            self.assertEqual(self.judge("--expect", a, b).returncode, 1)

    def test_new_uuids_maps_identifiers(self):
        with tempfile.TemporaryDirectory() as t:
            a, b = os.path.join(t, "a.json"), os.path.join(t, "b.json")
            dump(ALPINE, a)
            txt = json.dumps(ALPINE).replace("bc0000", "cd0000")   # every identifier new, and what names them
            dump(json.loads(txt), b)
            self.assertEqual(self.judge("--expect", a, b).returncode, 1)
            r = self.judge("--expect", "--new-uuids", a, b)
            self.assertEqual(r.returncode, 0, r.stdout)
            # An identifier kept under --new-uuids is a DIFF.
            self.assertEqual(self.judge("--expect", "--new-uuids", a, a).returncode, 1)

    def test_removable_and_nvram_kept(self):
        uefi = corpus("ubuntu26-uefi")
        with tempfile.TemporaryDirectory() as t:
            a, b = os.path.join(t, "a.json"), os.path.join(t, "b.json")
            dump(uefi, a)
            dst = copy.deepcopy(uefi)
            dst["boot"]["esps"][0]["contents"]["files"].insert(0, {"path": "EFI/BOOT/grubx64.efi", "size": 5})
            dst["boot"]["efi"]["boot_order"] = ["0001"]
            dst["boot"]["efi"]["entries"].append({"number": "0009", "description": "UEFI Misc Device 2", "device_path": ["PciRoot(0x0)/Pci(0x5,0x0)"]})
            dump(dst, b)
            self.assertEqual(self.judge("--expect", a, b).returncode, 1)
            r = self.judge("--expect", "--grow", "0", "--removable", "--nvram-kept", a, b)
            self.assertEqual(r.returncode, 0, r.stdout)
            # The rescuer's own entry, which its shim's fallback adds to the shared
            # NVRAM: on a disk the restored machine doesn't have.
            dst["boot"]["efi"]["entries"].append({"number": "000A", "description": "Ubuntu", "device_path": [
                "HD(1,GPT,cebf8e5c-9c20-4dba-851a-4b02ca96db85,0x800,0x17d800)/File(\\EFI\\ubuntu\\shimx64.efi)"],
                "partition": {"number": 1, "table": "gpt", "uuid": "cebf8e5c-9c20-4dba-851a-4b02ca96db85", "device": None}})
            dump(dst, b)
            r = self.judge("--expect", "--grow", "0", "--removable", "--nvram-kept", a, b)
            self.assertEqual(r.returncode, 0, r.stdout)
            # One on the machine's disks is compared.
            dst["boot"]["efi"]["entries"][-1]["partition"]["device"] = "vda1"
            dump(dst, b)
            self.assertEqual(self.judge("--expect", "--grow", "0", "--removable", "--nvram-kept", a, b).returncode, 1)

    def test_nvram_kept_leaves_out_loader_evidence(self):
        # bs2a-20261130-1342 elementary8 --removable (cage, czerny): the source came in by the
        # fallback path on a blank NVRAM, the restored machine by the entry load made; and
        # bs2all-20261128-101037 ubuntu26-uefi, with no LoaderInfo, whose source then fell back
        # to "an ESP holds grubx64.efi".
        uefi = corpus("ubuntu26-uefi")
        src, dst = copy.deepcopy(uefi), copy.deepcopy(uefi)
        src["boot"]["loader"]["evidence"] = ["shim's MOK variables are set", "an ESP holds grubx64.efi",
                                             "package grub-efi-amd64-signed is installed"]
        dst["boot"]["loader"]["evidence"] = ["firmware booted \\EFI\\ubuntu\\shimx64.efi", "shim's MOK variables are set",
                                             "package grub-efi-amd64-signed is installed"]
        r = self.judge_dumps(src, dst, "--grow", "0")
        self.assertEqual(r.returncode, 0, r.stdout)
        # Without --nvram-kept it counts.
        with tempfile.TemporaryDirectory() as t:
            a, b = os.path.join(t, "a.json"), os.path.join(t, "b.json")
            dump(src, a)
            dump(dst, b)
            self.assertEqual(self.judge("--expect", "--grow", "0", a, b).returncode, 1)
        # What the evidence decides still counts.
        dst["boot"]["loader"]["via_shim"] = False
        self.assertEqual(self.judge_dumps(src, dst, "--grow", "0").returncode, 1)

    @staticmethod
    def blank_boot(src):
        """SRC's restored dump as a fresh NVRAM boots it with no shim fallback at EFI/BOOT
        (deepin25, bs2a-20261216-0758): its "deepin" entry gone, the firmware's own numbered
        anew from 0000, BootCurrent the disk's firmware entry, no "firmware booted" line."""
        d = copy.deepcopy(src)
        efi = d["boot"]["efi"]
        left = [e for e in efi["entries"] if e["description"] != "deepin"]
        new = {e["number"]: f"{i:04X}" for i, e in enumerate(left)}
        efi["boot_order"] = [new[n] for n in efi["boot_order"] if n in new]
        for e in left:
            e["number"] = new[e["number"]]
            e["in_boot_order"] = efi["boot_order"].index(e["number"])
        efi["entries"] = left
        efi["boot_current"] = next(e["number"] for e in left if "NVMe" in e["description"])
        d["boot"]["loader"]["evidence"] = [x for x in d["boot"]["loader"]["evidence"] if not x.startswith("firmware booted ")]
        return d

    def judge_blank(self, src, dst, *flags):
        with tempfile.TemporaryDirectory() as t:
            a, b = os.path.join(t, "a.json"), os.path.join(t, "b.json")
            dump(src, a)
            dump(dst, b)
            return self.judge("--expect", *flags, a, b)

    def test_no_nvram_without_a_fallback(self):
        # bs2a-20261216-0758 deepin25 tier 1 (cinqcent): its source boots the install's NVRAM
        # through "deepin"; the restored disk, on a fresh one, by EFI/BOOT's shim, which has no
        # fbx64.efi beside it to make that entry again: 46 DIFFs, all boot.efi and the evidence.
        src = corpus("deepin25")
        dst = self.blank_boot(src)
        r = self.judge_blank(src, dst)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn('DIFF boot.efi.entries.2.description: "deepin" -> ', r.stdout)
        r = self.judge_blank(src, dst, "--no-nvram")
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertNotIn("DIFF", r.stdout)
        self.assertIn('--no-nvram: the restored boot\'s NVRAM had no entry of the machine\'s', r.stdout)
        self.assertIn('the source\'s "deepin" (\\EFI\\deepin\\shimx64.efi) left out', r.stdout)
        # Where it comes first, as ht1.sh passes BS2_JUDGE, and with --grow.
        r = self.judge_blank(src, dst, "--grow", "0", "--no-nvram")
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_no_nvram_still_judges_the_rest(self):
        src = corpus("deepin25")
        # A fallback at EFI/BOOT would have made the entry again: its absence counts.
        dst = self.blank_boot(src)
        dst["boot"]["esps"][0]["contents"]["files"].append({"path": "EFI/boot/fbx64.efi", "size": 5})
        src2 = copy.deepcopy(src)
        src2["boot"]["esps"][0]["contents"]["files"].append({"path": "EFI/boot/fbx64.efi", "size": 5})
        r = self.judge_blank(src2, dst, "--no-nvram")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn('"deepin"', r.stdout)
        # The firmware's own entries, their order, and the rest of the evidence still count.
        dst = self.blank_boot(src)
        dst["boot"]["efi"]["boot_order"][:2] = dst["boot"]["efi"]["boot_order"][1::-1]
        r = self.judge_blank(src, dst, "--no-nvram")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn('DIFF boot.efi.boot_order.0: "UiApp" -> "UEFI QEMU NVMe Ctrl SERIAL1 1"', r.stdout)
        dst = self.blank_boot(src)
        dst["boot"]["efi"]["entries"][-1]["description"] = "EFI Shell"
        self.assertEqual(self.judge_blank(src, dst, "--no-nvram").returncode, 1)
        dst = self.blank_boot(src)
        dst["boot"]["loader"]["evidence"] = dst["boot"]["loader"]["evidence"][1:]
        self.assertEqual(self.judge_blank(src, dst, "--no-nvram").returncode, 1)
        dst = self.blank_boot(src)
        dst["boot"]["loader"]["via_shim"] = False
        self.assertEqual(self.judge_blank(src, dst, "--no-nvram").returncode, 1)
        # An ESP file gone is a DIFF as ever.
        dst = self.blank_boot(src)
        dst["boot"]["esps"][0]["contents"]["files"] = [f for f in dst["boot"]["esps"][0]["contents"]["files"]
                                                     if f["path"] != "EFI/deepin/BOOTX64.CSV"]
        self.assertEqual(self.judge_blank(src, dst, "--no-nvram").returncode, 1)
        # Nothing missing: the same dump passes, and an entry kept is compared as ever.
        self.assertEqual(self.judge_blank(src, src, "--no-nvram").returncode, 0)
        dst = copy.deepcopy(src)
        dst["boot"]["efi"]["entries"][2]["device_path"] = ["HD(1,GPT,00000000-0000-4000-8000-000000000000,0x800,0x96000)/File(\\EFI\\deepin\\shimx64.efi)"]
        self.assertEqual(self.judge_blank(src, dst, "--no-nvram").returncode, 1)

    def test_no_nvram_with_nvram_kept(self):
        # Tier 2 with the case's --no-nvram: the shared store's rescuer entries aside, the
        # machine's entries are compared as a set, and "deepin" is expected missing.
        src = corpus("deepin25")
        dst = self.blank_boot(src)
        r = self.judge_blank(src, dst, "--nvram-kept", "--disk-ports")
        self.assertEqual(r.returncode, 1, r.stdout)
        r = self.judge_blank(src, dst, "--nvram-kept", "--disk-ports", "--no-nvram")
        self.assertEqual(r.returncode, 0, r.stdout)

    @staticmethod
    def moved(d, moves):
        """D's by-path links with each PCI address in MOVES {old: new} replaced, as tier 2's root ports leave them."""
        d = copy.deepcopy(d)

        def links(x):
            x["links"] = [next((l.replace(o, n, 1) for o, n in moves.items() if l.startswith("/dev/disk/by-path/")
                                and o in l), l) for l in x.get("links") or []]
        for dk in d["storage"]["disks"]:
            links(dk)
            for p in dk["partitions"]:
                links(p)
        return d

    def judge_dumps(self, src, dst, *flags):
        with tempfile.TemporaryDirectory() as t:
            a, b = os.path.join(t, "a.json"), os.path.join(t, "b.json")
            dump(src, a)
            dump(dst, b)
            return self.judge("--expect", "--nvram-kept", *flags, a, b)

    def test_nvram_kept_on_freebsds_efibootmgr_text(self):
        # bs2a-20261221-1707's freebsd15-geli-f51e8d6e9d60aeb2 and freebsd15-geli-ufs-f4caff3570481537
        # (tier 2): OVMF's own entry for the disk, behind a root port (--disk-ports).
        src = corpus("freebsd15-geli")
        dst = copy.deepcopy(src)
        t = dst["boot"]["efibootmgr"]
        self.assertIn("+Boot0001* UEFI Misc Device PciRoot(0x0)/Pci(0x3,0x0)\n", t)
        t = t.replace("PciRoot(0x0)/Pci(0x3,0x0)\n", "PciRoot(0x0)/Pci(0x3,0x0)/Pci(0x0,0x0)\n")
        t = t.replace("BootOrder  : 0000, 0001", "BootOrder  : 0001, 0000").replace("BootCurrent: 0001", "BootCurrent: 0000")
        dst["boot"]["efibootmgr"] = t
        self.assertEqual(self.judge_dumps(src, dst, "--disk-ports", "--no-nvram").returncode, 0)
        with tempfile.TemporaryDirectory() as d:
            a, b = os.path.join(d, "a.json"), os.path.join(d, "b.json")
            dump(src, a)
            dump(dst, b)
            r = self.judge("--expect", "--disk-ports", "--no-nvram", a, b)   # without --nvram-kept it counts
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn("DIFF boot.efibootmgr", r.stdout)
        # An entry on the machine's disks counts, as a set: without its number or the +.
        hd = " Boot0007* FreeBSD HD(1,GPT,bc000000-0000-4000-8000-000000000002,0x28,0x82000)/File(\\efi\\freebsd\\loader.efi)\n" \
             "                      vtbd0p1:/efi/freebsd/loader.efi (null)\n"
        src["boot"]["efibootmgr"] = src["boot"]["efibootmgr"].replace(" Boot0000*", hd + " Boot0000*")
        dst["boot"]["efibootmgr"] = t.replace(" Boot0006*", hd.replace(" Boot0007*", "+Boot0009*") + " Boot0006*")
        self.assertEqual(self.judge_dumps(src, dst, "--disk-ports", "--no-nvram").returncode, 0)
        dst["boot"]["efibootmgr"] = t
        r = self.judge_dumps(src, dst, "--disk-ports", "--no-nvram")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("DIFF boot.efibootmgr", r.stdout)

    def test_disk_ports_move_by_path_links(self):
        # bs2a-20261124-1738: fedora44-uefi (cage) and aerynos (czerny), dumped on pcie.0 slot 3
        # and restored behind a root port, failed on their by-path links alone.
        for name in ("fedora44-uefi", "aerynos"):
            src = corpus(name)
            dst = self.moved(src, {"0000:00:03.0": "0000:01:00.0"})
            self.assertIn("/dev/disk/by-path/pci-0000:01:00.0", dst["storage"]["disks"][0]["links"])
            self.assertIn("/dev/disk/by-path/virtio-pci-0000:01:00.0", dst["storage"]["disks"][0]["links"])
            p1 = dst["storage"]["disks"][0]["partitions"][0]["links"]
            for x in ("pci-0000:01:00.0-part1", "virtio-pci-0000:01:00.0-part1", "pci-0000:01:00.0-part/by-partnum/1",
                      "pci-0000:01:00.0-part/by-partuuid/bc000000-0000-4000-8000-000000000002"):
                self.assertIn("/dev/disk/by-path/" + x, p1)
            r = self.judge_dumps(src, dst)
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn('DIFF storage.disks.0.links.1: "/dev/disk/by-path/pci-0000:00:03.0" -> "/dev/disk/by-path/pci-0000:01:00.0"', r.stdout)
            r = self.judge_dumps(src, dst, "--disk-ports")
            self.assertEqual(r.returncode, 0, r.stdout)
            self.assertNotIn("DIFF", r.stdout)
            self.assertRegex(r.stdout, r"ignored \(by-path links name the disk's PCI address, .* nothing load restores\): \d+: storage\.disks\.0\.links\.1, ")

    def test_disk_ports_keeps_the_rest_of_a_link(self):
        src = corpus("fedora44-uefi")

        def at(d):
            return d["storage"]["disks"][0]["partitions"][0]["links"]
        for old, new in (("pci-0000:01:00.0-part/by-partnum/1", "pci-0000:01:00.0-part/by-partnum/2"),
                         ("pci-0000:01:00.0-part1", "pci-0000:01:00.0-part2"),
                         ("pci-0000:01:00.0-part/by-partuuid/bc000000-0000-4000-8000-000000000002",
                          "pci-0000:01:00.0-part/by-partuuid/bc000000-0000-4000-8000-0000000000ff"),
                         ("virtio-pci-0000:01:00.0-part1", "pci-0000:01:00.0-part1")):
            dst = self.moved(src, {"0000:00:03.0": "0000:01:00.0"})
            ls = at(dst)
            ls[ls.index("/dev/disk/by-path/" + old)] = "/dev/disk/by-path/" + new
            r = self.judge_dumps(src, dst, "--disk-ports")
            self.assertEqual(r.returncode, 1, (old, r.stdout))
            self.assertIn(f'-> "/dev/disk/by-path/{new}"', r.stdout)
        # A link other than by-path, or one the restored machine lacks, still counts.
        dst = self.moved(src, {"0000:00:03.0": "0000:01:00.0"})
        at(dst).remove("/dev/disk/by-path/pci-0000:01:00.0-part/by-partnum/1")
        r = self.judge_dumps(src, dst, "--disk-ports")
        self.assertEqual(r.returncode, 1, r.stdout)
        dst = self.moved(src, {"0000:00:03.0": "0000:01:00.0"})
        ls = at(dst)
        ls[ls.index("/dev/disk/by-partuuid/bc000000-0000-4000-8000-000000000002")] = "/dev/disk/by-partuuid/bc000000-0000-4000-8000-0000000000ff"
        self.assertEqual(self.judge_dumps(src, dst, "--disk-ports").returncode, 1)

    def test_disk_ports_one_new_address_for_each_old(self):
        src = corpus("fedora44-raid")   # two disks, on pcie.0 slots 3 and 4
        r = self.judge_dumps(src, self.moved(src, {"0000:00:03.0": "0000:01:00.0", "0000:00:04.0": "0000:02:00.0"}), "--disk-ports")
        self.assertEqual(r.returncode, 0, r.stdout)
        r = self.judge_dumps(src, self.moved(src, {"0000:00:03.0": "0000:01:00.0", "0000:00:04.0": "0000:01:00.0"}), "--disk-ports")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("DIFF disk-ports: by-path address 0000:01:00.0 moved from 0000:00:03.0, 0000:00:04.0", r.stdout)

    def test_tier2_judges_with_disk_ports(self):
        host = os.path.join(BS2, "bs2-host")
        with tempfile.TemporaryDirectory() as t:
            src, p = f"{t}/src.json", f"{t}/c.case"
            dump(ALPINE, src)
            C.write(p, {"source": "alpine324", "edits": [], "load_options": []})
            for tier, want in ((1, "BS2_JUDGE=(--expect)"), (2, "BS2_JUDGE=(--expect --nvram-kept --disk-ports)")):
                r = subprocess.run([sys.executable, host, "apply", p, src, f"{t}/out.json", "--tier", str(tier)], capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertIn(want, r.stdout.splitlines())

    def test_apply_no_nvram(self):
        # bs2a-20261216-0758: tier 1 on UEFI ran load --no-nvram --no-nvram (ht1.sh's and the
        # case's); every tier 1 UEFI judge, and a tier 2 one of a --no-nvram case, gets --no-nvram.
        host = os.path.join(BS2, "bs2-host")
        uefi = corpus("deepin25")
        env = {k: v for k, v in os.environ.items() if k != "HT_NVRAM"}
        with tempfile.TemporaryDirectory() as t:
            src, p = f"{t}/src.json", f"{t}/c.case"
            dump(uefi, src)

            def apply(opts, tier, flag="1", **more):
                C.write(p, {"source": "deepin25", "edits": [], "load_options": opts})
                r = subprocess.run([sys.executable, host, "apply", p, src, f"{t}/out.json", "--tier", str(tier), "--uefi", flag],
                                   capture_output=True, text=True, env=dict(env, **more))
                self.assertEqual(r.returncode, 0, r.stderr)
                return [x for x in r.stdout.splitlines() if x.startswith(("BS2_FLAGS=", "BS2_JUDGE="))]
            self.assertEqual(apply(["--no-nvram", "--new-uuids"], 1),
                             ["BS2_FLAGS=(--new-uuids)", "BS2_JUDGE=(--expect --new-uuids --no-nvram)"])
            self.assertEqual(apply([], 1), ["BS2_FLAGS=()", "BS2_JUDGE=(--expect --no-nvram)"])
            # HT_NVRAM=1: ht1.sh adds none, so the case's stays (once).
            self.assertEqual(apply(["--no-nvram", "--no-nvram"], 1, HT_NVRAM="1"),
                             ["BS2_FLAGS=(--no-nvram)", "BS2_JUDGE=(--expect --no-nvram)"])
            self.assertEqual(apply(["--no-nvram"], 2),
                             ["BS2_FLAGS=(--no-nvram)", "BS2_JUDGE=(--expect --nvram-kept --disk-ports --no-nvram)"])
            self.assertEqual(apply([], 2), ["BS2_FLAGS=()", "BS2_JUDGE=(--expect --nvram-kept --disk-ports)"])
            # (bs2-offline.sh's --uefi 0 on a UEFI dump: its flags as the case has them.)
            self.assertEqual(apply(["--no-nvram"], 1, "0"), ["BS2_FLAGS=(--no-nvram)", "BS2_JUDGE=(--expect --no-nvram)"])

    def test_apply_reformat_out_of_flags(self):
        # --reformat goes to BS2_REFORMAT (ht1-bs2.sh makes it HT_REFORMAT), never BS2_FLAGS or a judge's flags.
        host = os.path.join(BS2, "bs2-host")
        with tempfile.TemporaryDirectory() as t:
            src, p = f"{t}/src.json", f"{t}/c.case"
            dump(ALPINE, src)
            for opts, flags, reformat in ((["--reformat", "/=ext4", "--new-uuids"], "BS2_FLAGS=(--new-uuids)", "BS2_REFORMAT=(/=ext4)"),
                                          (["--new-uuids"], "BS2_FLAGS=(--new-uuids)", "BS2_REFORMAT=()")):
                C.write(p, {"source": "alpine324", "edits": [], "load_options": opts})
                r = subprocess.run([sys.executable, host, "apply", p, src, f"{t}/out.json"], capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, r.stderr)
                lines = r.stdout.splitlines()
                self.assertIn(flags, lines)
                self.assertIn(reformat, lines)
                # (judge.py fs: load may set the prefix of a store system's GRUB for the case's layout.)
                self.assertIn("BS2_FSJUDGE=(--drifted --new-uuids)", lines)
                self.assertNotIn("--reformat", r.stdout)

    def test_bs2_reformat_sets_ht_reformat(self):
        # ht1-bs2.sh's bs2_reformat, alone: the case's MOUNT=TYPE values become HT_REFORMAT and REFORMAT.
        import re
        with open(os.path.join(BS2, "ht1-bs2.sh")) as f:
            fn = re.search(r"^bs2_reformat\(\) \{\n.*?^\}\n", f.read(), re.M | re.S).group(0)
        def run(reformat, ht=None):
            sh = (f"bad() {{ echo \"FAIL $*\"; }}\n{fn}BS2_REFORMAT=({reformat}) REFORMAT=()\n"
                  + (f"HT_REFORMAT={ht!r}\n" if ht is not None else "")
                  + 'bs2_reformat; echo "rc=$? HT=${HT_REFORMAT:-} R=${REFORMAT[*]}"\n')
            return subprocess.run(["bash", "-c", sh], capture_output=True, text=True).stdout.strip().splitlines()
        self.assertEqual(run(""), ["rc=0 HT= R="])
        self.assertEqual(run("/=ext4 /home=xfs"), ["rc=0 HT=/=ext4 /home=xfs R=--reformat /=ext4 --reformat /home=xfs"])
        self.assertEqual(run("/=ext4", "/=ext4"), ["rc=0 HT=/=ext4 R=--reformat /=ext4"])
        out = run("/=ext4", "/=xfs")
        self.assertTrue(out[0].startswith("FAIL") and out[-1] == "rc=1 HT=/=xfs R=", out)
        out = run("ext4")
        self.assertTrue(out[0].startswith("FAIL") and out[-1] == "rc=1 HT= R=", out)


VM_MOUNT = os.path.join(BS2, "..", "vm-mount")


class TestVmMount(unittest.TestCase):
    """testvm/vm-mount's mount_fs and try_mount, with blkid and mount stubbed."""

    def mount(self, fstype, ro, fails=""):
        with open(VM_MOUNT) as f:
            src = f.read()
        import re
        funcs = "".join(re.findall(r"^(?:mount_fs|try_mount)\(\) \{\n.*?^\}\n", src, re.M | re.S))
        self.assertIn("try_mount()", funcs)
        sh = f"""set -euo pipefail
blkid() {{ [[ $* == *TYPE* ]] && echo {fstype}; true; }}
mount() {{ if [[ -n "{fails}" ]]; then echo "{fails}" >&2; echo second line >&2; return 32; fi; echo "mount $*"; }}
ro={ro} parts=() mount_err=""
{funcs}
try_mount /dev/nbd9p3 /mnt/x "" && echo ok || echo "failed: $mount_err"
"""
        return subprocess.run(["bash", "-c", sh], capture_output=True, text=True).stdout

    def test_xfs_mounts_nouuid(self):
        # Another slot's copy of the same guest has this XFS's UUID mounted.
        self.assertIn("mount -o ro,norecovery,nouuid /dev/nbd9p3 /mnt/x", self.mount("xfs", "yes"))
        self.assertIn("mount -o nouuid /dev/nbd9p3 /mnt/x", self.mount("xfs", "no"))
        # Nothing else changes.
        self.assertIn("mount -o ro,noload /dev/nbd9p3 /mnt/x", self.mount("ext4", "yes"))
        self.assertIn("mount /dev/nbd9p3 /mnt/x\nok", self.mount("ext4", "no"))

    def test_a_failed_mount_keeps_its_error(self):
        out = self.mount("xfs", "yes", fails="mount: Filesystem has duplicate UUID")
        self.assertIn("failed: /dev/nbd9p3: mount: Filesystem has duplicate UUID; second line", out)
        with open(VM_MOUNT) as f:
            self.assertIn('die "no partition holds /etc/fstab${mount_err:+', f.read())


if __name__ == "__main__":
    unittest.main()


class TestLeftovers(unittest.TestCase):
    def test_every_step_after_the_first_is_aligned(self):
        st = LO.steps("leftovers")
        self.assertEqual([x["source"] for x in st[:3]], [LO.UEFI, LO.LVM, LO.UEFI])   # the user's trio, in order
        self.assertNotIn("align", st[0])
        for x in st[1:]:
            number, against, what = x["align"]
            self.assertIn(against, ("prev", "seed"))
            self.assertEqual(against == "seed", "seed" in x)
            if "seed" in x:
                self.assertEqual(LO.SEEDS[x["seed"]]["what"], what)

    def test_aligned_names_both_starts(self):
        prev = [(2048, 1050624, 1, "vfat"), (5244928, 33552384, 2, "LVM2_member")]
        mine = [(2048, 1050624, 1, "vfat"), (1050624, 5244928, 2, "swap"), (5244928, 33552384, 3, "ext4")]
        self.assertEqual(LO.aligned(prev, mine, 3, "LVM2_member"), 5244928)
        with self.assertRaisesRegex(Invalid, "not aligned"):
            LO.aligned(prev, mine, 2, "LVM2_member")
        with self.assertRaisesRegex(Invalid, "no crypto_LUKS"):
            LO.aligned(prev, mine, 3, "crypto_LUKS")

    def test_moved_keeps_the_end(self):
        p = dumpx.part(dumpx.disk(ALPINE), 3)
        d = E.apply(ALPINE, LO._moved(ALPINE, 3, p["start_lba"] + 4096))
        q = dumpx.part(dumpx.disk(d), 3)
        self.assertEqual((q["start_lba"], dumpx.end(q)), (p["start_lba"] + 4096, dumpx.end(p)))

    def test_probe_after_sorts_stale_wrong_and_ambivalent(self):
        wipefs = """#!/bin/sh
case "$*" in
  *TYPE,OFFSET*vdb3) printf 'ext4 0x438\\nzfs_member 0x3f000\\n' ;;
  *TYPE*vdb1) echo vfat ;;
  *TYPE*vdb3) printf 'ext4\\nzfs_member\\n' ;;
  *TYPE*vdb4) echo xfs ;;
  *TYPE*vdb6) echo swap ;;
esac
"""
        blkid = """#!/bin/sh
case "$*" in
  *vdb1) echo vfat ;;
  *vdb3) echo ext4 ;;
  *vdb4) echo "blkid: ambivalent result (probably more filesystems on the device)" >&2; exit 8 ;;
  *vdb6) echo btrfs ;;
esac
"""
        with tempfile.TemporaryDirectory() as t:
            for n, body in (("wipefs", wipefs), ("blkid", blkid)):
                with open(os.path.join(t, n), "w") as f:
                    f.write(body)
                os.chmod(os.path.join(t, n), 0o755)
            for n in (1, 3, 4, 6):
                open(os.path.join(t, f"vdb{n}"), "w").close()
            r = subprocess.run(["sh", os.path.join(BS2, "leftovers-probe.sh"), "after", os.path.join(t, "vdb"),
                                "1:vfat", "3:ext4", "4:xfs", "5:swap", "6:swap"],
                               env=dict(os.environ, PATH=t + ":" + os.environ["PATH"]), capture_output=True, text=True)
        lines = [l.split(t + "/")[-1] if False else l for l in r.stdout.splitlines() if l.split(" ")[0] in ("STALE", "WRONG", "AMBIVALENT")]
        kinds = sorted((l.split(" ")[0], l.split(" ")[1].rsplit("/", 1)[-1].rstrip(":")) for l in lines)
        self.assertEqual(kinds, [("AMBIVALENT", "vdb4"), ("STALE", "vdb3"), ("WRONG", "vdb5"), ("WRONG", "vdb6")])
        self.assertIn("zfs_member (the layout's ext4; 0x3f000 offset)", r.stdout)
