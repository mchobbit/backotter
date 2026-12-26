"""families/sculpt.py: Sculpt OS, read off its disks (A6): what a drift may and may not
change, disk_size, the ESP kept byte for byte, targets never smaller, and its cases'
driver, preparation and reservation (bs2-offline.sh; no VM here)."""

import os
import subprocess
import tempfile
import unittest

import corpus_cases as K
from bs2lib import case as C, content as CT, dumpx, edits as E, families as F, generate as G, reuse as RU, rules, shrink
from bs2lib import tables as T, tier0 as T0, tier1 as T1
from bs2lib.families import sculpt
from bs2lib.geometry import Invalid

G_ = "sculpt2610"
BS2 = K.BS2


def three(found):
    return K.reasons(found, 3)


class TestFamily(unittest.TestCase):
    def setUp(self):
        self.d = K.dump(G_)
        self.dk = dumpx.disk(self.d)

    def test_matches(self):
        h = F.hooks(G_, self.d)
        self.assertEqual((h.names, h.tier0, h.grow_only), (["sculpt"], "plan", True))
        self.assertNotIn("sculpt", F.PLANNED)
        self.assertEqual(F.PLANNED, {})   # (Haiku's and Redox's families since 2026-12-17)
        self.assertEqual(h.tier1, "offline")
        for g in ("haiku6", "redox", "debian13"):
            self.assertFalse(sculpt.is_sculpt(g, K.dump(g)), g)

    def test_biosboot_stays_where_it_is(self):
        e, dr = K.edited(self.d, "renumber", disk="vdb", **{"from": 1, "to": 9})
        self.assertEqual(rules.check(self.d, dr, [e]), [])
        es = [E.build(self.d, "resize", {"disk": "vdb", "partition": 3, "by_sectors": -4096, "grow_fs": True})]
        dr = E.apply(self.d, es)
        e = E.build(dr, "gap_before", {"disk": "vdb", "partition": 1, "sectors": 8})
        dr = E.apply(dr, [e])
        w = three(rules.check(self.d, dr, es + [e]))
        self.assertEqual(len(w), 1, w)
        self.assertIn("BIOSBOOT on vdb: (40, 101) -> (48, 101)", w[0])

    def test_genode_keeps_its_number(self):
        e, dr = K.edited(self.d, "renumber", disk="vdb", **{"from": 3, "to": 4})
        w = three(rules.check(self.d, dr, [e]))
        self.assertTrue(w and "names it by number" in w[0], w)
        self.assertEqual(sculpt.names_by_number(self.d, self.dk, dumpx.part(self.dk, 3)), ["the ESP's grub.cfg boots ($disc,3)"])
        # The made-up fstab names it too; the family's own reason holds without it.
        x = dumpx.clone(self.d)
        x["storage"]["fstab"] = []
        e, dr = K.edited(x, "renumber", disk="vdb", **{"from": 3, "to": 4})
        self.assertIn("grub.cfg boots ($disc,3)", three(rules.check(x, dr, [e]))[0])
        self.assertNotIn("swap_order", F.hooks(G_, self.d).weights(self.d, G.applicable(self.d)))

    def test_the_esp_moves_byte_for_byte(self):
        es = [E.build(self.d, "resize", {"disk": "vdb", "partition": 3, "by_sectors": -4096, "grow_fs": True})]
        dr = E.apply(self.d, es)
        e = E.build(dr, "gap_before", {"disk": "vdb", "partition": 2, "sectors": 333})
        self.assertNotIn("sets", e)
        dr = E.apply(dr, [e])
        self.assertEqual(rules.check(self.d, dr, es + [e]), [])
        a, b = dumpx.part(self.dk, 2), dumpx.part(dumpx.disk(dr), 2)
        self.assertEqual((b["start_lba"], b["sectors"]), (a["start_lba"] + 333, a["sectors"]))
        self.assertEqual((b["content"], b["esp_image"]), (a["content"], a["esp_image"]))   # (its hidden_sectors too)
        self.assertEqual(dumpx.part(dumpx.disk(dr), 1)["boot_code"], dumpx.part(self.dk, 1)["boot_code"])
        x = dumpx.clone(self.d)
        dumpx.part(dumpx.disk(x), 2)["sectors"] -= 1
        self.assertIn("kept byte for byte", sculpt.esp_keeps_its_size(self.d, x, [])[0][1])
        # A FAT that isn't kept so takes its new start, as ever, when it recorded
        # its start; one recording 0 (as Sculpt OS's) keeps 0.
        p = dumpx.part(dumpx.disk(x), 2)
        del p["esp_image"]
        self.assertEqual(p["content"]["hidden_sectors"], 0)
        self.assertEqual(E._moved(x, dumpx.disk(x), {2: 500}), {})
        p["content"]["hidden_sectors"] = p["start_lba"]
        self.assertEqual(E._moved(x, dumpx.disk(x), {2: 500}), {"vdb2": {"content": {"hidden_sectors": 500}}})

    def test_inode_sizes(self):
        self.assertEqual(T.allowed(self.d, "e2fsprogs", "inode_size"), [256, 512, 1024])
        self.assertEqual(T.allowed(self.d, "e2fsprogs", "block_size"), [1024, 2048, 4096])

    def test_geometry_has_no_flex_bg_or_64bit(self):
        e, dr = K.edited(self.d, "ext4_geometry", fs="vdb3", block_size=2048, inode_size=512, inodes_per_group=2048, reserved_gdt_blocks=64)
        self.assertEqual(rules.check(self.d, dr, [e]), [])
        c = dumpx.part(dumpx.disk(dr), 3)["content"]
        self.assertEqual((c["type"], c["features"], c["block_size"]), ("ext2", dumpx.part(self.dk, 3)["content"]["features"], 2048))
        self.assertNotIn("flex_bg_size", c)

    def test_every_draw_keeps_the_rules(self):
        # (As TestSmoke, for the Linux dumps.)
        h = F.hooks(G_, self.d)
        seen = set()
        for seed, c in enumerate(K.cases(G_)):
            C.validate(c)
            dr = C.replay(c, self.d)
            self.assertEqual(rules.check(self.d, dr, c["edits"], G.planted_of(self.d, c.get("content")), hooks=h), [], seed)
            self.assertFalse({"--fit-largest", "--reformat", "--no-nvram", "--removable"} & set(c["load_options"]), seed)
            t, dk = C.targets(c, dr), dumpx.disk(dr)
            self.assertGreaterEqual(t["vdb"], dk["size_bytes"], seed)
            self.assertFalse(dumpx.firmware(dr) == "uefi")
            p3 = [p for p in dk["partitions"] if p["partlabel"] == "GENODE*"]
            self.assertEqual([p["number"] for p in p3], [3], seed)
            self.assertEqual(sculpt.bios_boot(dr), {"vdb": (40, 101)}, seed)
            seen |= {e["op"] for e in c["edits"]} | ({"content"} if c.get("content") else set()) | ({"snaps"} if c.get("snapshots") else set())
        self.assertEqual(seen, {"gap_before", "align", "renumber", "resize", "ext4_geometry", "disk_size", "target_size", "content", "snaps"})
        for seed in range(0, K.SEEDS, 10):
            self.assertEqual(G.generate(G_, None, self.d, seed, caps={}), K.cases(G_)[seed], seed)

    def test_tier0_runs_no_tools(self):
        self.assertEqual(F.hooks(None, self.d).tier0, "plan")
        c = {"source": G_, "edits": [], "load_options": []}
        self.assertEqual(T0.judge_one("x", c, self.d, {"vdb": 1}, {"code": 0, "violations": [], "maps": [["vdb", "vdb"]], "out": "", "err": ""}, None, {})[0], "PASS")


class TestDiskSize(unittest.TestCase):
    def setUp(self):
        self.d = K.dump(G_)

    def check_gpt(self, dr):
        dk = dumpx.disk(dr)
        t = dk["partition_table"]
        n = dk["size_bytes"] // 512
        self.assertEqual((t["backup_lba"], t["last_usable_lba"]), (n - 1, n - 34))
        self.assertEqual(t["protective_mbr"]["entries"][0]["sectors"], n - 1)
        self.assertEqual(dk["size"], dumpx.human(dk["size_bytes"]))

    def test_smaller(self):
        e, dr = K.edited(self.d, "disk_size", disk="vdb", by_sectors=-(8 << 21), expand=False)
        self.check_gpt(dr)
        p = dumpx.part(dumpx.disk(dr), 3)
        self.assertEqual(dumpx.end(p) - 1, dumpx.last_usable(dumpx.disk(dr)))
        self.assertEqual(p["content"]["blocks"], p["size_bytes"] // 4096)
        self.assertEqual(rules.check(self.d, dr, [e]), [])
        self.assertEqual(dumpx.disk(self.d)["size_bytes"], 16 << 30)   # (the source's dump untouched)

    def test_bigger(self):
        for expand in (True, False):
            e, dr = K.edited(self.d, "disk_size", disk="vdb", by_sectors=3 << 21, expand=expand)
            self.check_gpt(dr)
            p, o = dumpx.part(dumpx.disk(dr), 3), dumpx.part(dumpx.disk(self.d), 3)
            self.assertEqual(p["sectors"], o["sectors"] + (3 << 21 if expand else 0))
            self.assertEqual("last_sectors" in e, expand)
            self.assertEqual(rules.check(self.d, dr, [e]), [])

    def test_a_short_partition_stays(self):
        es = [E.build(self.d, "resize", {"disk": "vdb", "partition": 3, "by_sectors": -(8 << 21), "grow_fs": True})]
        dr = E.apply(self.d, es)
        e = E.build(dr, "disk_size", {"disk": "vdb", "by_sectors": -(4 << 21), "expand": False})
        self.assertNotIn("last_sectors", e)
        dr = E.apply(dr, [e])
        self.check_gpt(dr)
        self.assertEqual(rules.check(self.d, dr, es + [e]), [])

    def test_refusals(self):
        for by, why in ((0, "no change"), (-(15 << 21) - 1, "too small a disk")):
            with self.assertRaisesRegex(Invalid, why):
                E.build(self.d, "disk_size", {"disk": "vdb", "by_sectors": by, "expand": True})
        x = dumpx.clone(self.d)
        dumpx.table(dumpx.disk(x))["backup_at_end"] = False
        with self.assertRaisesRegex(Invalid, "not a GPT that ends"):
            E.build(x, "disk_size", {"disk": "vdb", "by_sectors": 2048, "expand": True})
        with self.assertRaisesRegex(Invalid, "not a GPT that ends"):   # (an MBR disk)
            E.build(K.dump("debian13"), "disk_size", {"disk": "vda", "by_sectors": 2048, "expand": True})

    def test_a_case_file_and_the_shrinker_take_it(self):
        e = E.build(self.d, "disk_size", {"disk": "vdb", "by_sectors": 4096, "expand": True})
        c = {"source": G_, "edits": [e], "load_options": []}
        C.validate(c)
        with self.assertRaises(ValueError):
            C.validate(dict(c, edits=[{"op": "no_such"}]))
        with tempfile.TemporaryDirectory() as t:
            C.write(f"{t}/x.case", c)
            self.assertEqual(C.read(f"{t}/x.case")["edits"], [e])
        self.assertEqual(shrink.Shrinker(self.d, lambda case: True, log=lambda *a: None).shrink(c)["edits"], [])
        halves = []
        shrink.Shrinker(self.d, lambda case: bool(case["edits"]) and halves.append(case["edits"][0]["by_sectors"]) is None,
                        log=lambda *a: None).shrink(c)
        self.assertIn(2048, halves)   # (its number, halfway back to none)


class TestContent(unittest.TestCase):
    def test_the_made_up_fstab_is_the_mount(self):
        d = K.dump(G_)
        self.assertEqual(dumpx.mounts(d), [{"target": "/", "device": "vdb3", "fstype": "ext2"}])
        self.assertEqual(CT.srv_mount(d)["device"], "vdb3")
        self.assertEqual(F.hooks(G_, d).recipe(d), "ext-1-32bit")
        b, n = CT.bound("ext-1-32bit")
        self.assertEqual(set(G.planted_of(d, {"recipe": "ext-1-32bit", "seed": 1})), {"/"})
        x = dumpx.clone(d)                                        # (charged to GENODE by rule 1)
        c = dumpx.part(dumpx.disk(x), 3)["content"]
        used = c["blocks"] - c["free_blocks"]
        over = rules.overhead(c) // 4096
        c["blocks"] = int(used * rules.MARGIN) + over + b // 8192
        c["free_blocks"] = c["blocks"] - used
        self.assertEqual([w for w in rules.rule1(x) if "planted" in w[1]], [])
        self.assertTrue([w for w in rules.rule1(x, {"/": (b, n)}) if "planted" in w[1]])
        # Only a system read off its disks: a dump with its mounts is read as ever.
        a = K.dump("alpine324")
        self.assertEqual(dumpx.mounts(a), a["storage"]["mounts"])
        x = dumpx.clone(a)
        x["storage"]["mounts"] = []
        self.assertEqual(dumpx.mounts(x), [])


class TestDriver(unittest.TestCase):
    def test_which_driver(self):
        self.assertEqual(T1.driver(G_, "/t", "/b"), "/b/bs2-offline.sh")
        for g in ("alpine324", "alpine324-lvm", "debian13"):
            self.assertEqual(T1.driver(g, "/t", "/b"), "/t/holttest1d/ht1.sh", g)

    def test_preparation(self):
        self.assertEqual((RU.drivers(G_), RU.prep_files(G_)), (RU.OFFLINE_DRIVERS, RU.OFFLINE_PREP_FILES))
        self.assertEqual((RU.drivers("alpine324"), RU.prep_files("alpine324")), (RU.DRIVERS, RU.PREP_FILES))
        tv = os.path.dirname(BS2)
        for p in RU.OFFLINE_DRIVERS:
            self.assertTrue(os.path.exists(os.path.join(tv, p)), p)
        f = RU.fields_now(tv, "/nowhere", G_, "gen:a", "h")
        self.assertEqual(set(f["drivers"]), set(RU.OFFLINE_DRIVERS))
        self.assertNotIn("missing", f["drivers"].values())
        self.assertEqual(RU.source_stale(f, f), [])
        self.assertIn("sculpt-check.sh changed", " ".join(RU.source_stale(dict(f, drivers=dict(f["drivers"], **{"sculpt-check.sh": "x"})), f)))
        with tempfile.TemporaryDirectory() as t:
            self.assertEqual(RU.source_stale(f, f, 1, t), [f"the preparation has no {x}" for x in (*RU.OFFLINE_PREP_FILES, "src-0.qcow2")])

    def test_syntax(self):
        subprocess.run(["bash", "-n", os.path.join(BS2, "bs2-offline.sh")], check=True)
        with open(os.path.join(BS2, "bs2-offline.sh")) as f:
            text = f.read()
        # What the verdict reads: the header's phases (tier1.phase_gaps), and the rig's failures (tier1.HARNESS).
        self.assertIn('say "HoltTest1 $GV (read off its disks), run $RUN, $(date -u +%FT%TZ), phases: ${PHASES[*]}"', text)
        for p in ("FAIL source boots: x", "FAIL rescuer boots (for the source's dump: x)", "FAIL mount the source read-only (x)"):
            rep = f"HoltTest1 x, run y, z, phases: source\n== source: x\n{p}\nRESULT: FAIL (1)\n"
            self.assertEqual(T1.verdict_of(rep)[0], "HARNESS", p)
        rep = "HoltTest1 x, run y, z, phases: rebuild\n== rebuild\nFAIL load format: exit 1, want 0: x\nRESULT: FAIL (1)\n"
        self.assertEqual(T1.verdict_of(rep)[0], "FAIL")

    def test_refusals(self):
        sh = os.path.join(BS2, "bs2-offline.sh")
        for env, why in (({}, "HT_VARIANT=bs2 only"),
                         ({"HT_VARIANT": "bs2", "HT_HOLT": "/bin/sh", "BS2_TIER": "2", "BS2_NAME": "x", "BS2_HOST": "y", "BS2_CASE": "z"}, "tier 1 only"),
                         ({"HT_VARIANT": "bs2", "HT_HOLT": "/bin/sh", "BS2_NAME": "x", "BS2_HOST": "y"}, "needs BS2_CASE"),
                         ({"HT_VARIANT": "bs2", "HT_HOLT": "/bin/sh", "BS2_NAME": "x", "BS2_HOST": "y", "BS2_CASE": "z", "BS2_CHAIN_IN": "q"}, "leftovers")):
            e = {k: v for k, v in os.environ.items() if not k.startswith(("BS2_", "HT_"))}
            r = subprocess.run([_bash(), sh, G_, "t"], env=dict(e, **env), capture_output=True, text=True)
            self.assertEqual(r.returncode, 2, (env, r.stderr))
            self.assertIn(why, r.stderr)


def _bash():
    """A bash of 4 or newer (macOS's own is 3.2), or bash."""
    for b in ("/opt/homebrew/bin/bash", "/usr/local/bin/bash"):
        if os.access(b, os.X_OK):
            return b
    return "bash"


if __name__ == "__main__":
    unittest.main()
