#!/usr/bin/env python3
"""The tools of stick.sh --guided (testvm/mondo): whether anything was written to a disk before the word ERASE (guided.py unwritten),
and how a restore onto a larger disk is judged (stick-judge.py).  The rest of guided.py is tested in test_stick_mondo.py, against
the fakes, and of stick-judge.py in stick-judge-test.py, on the records of a real restore."""

import copy
import re
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path

MONDO = Path(__file__).resolve().parents[2] / "mondo"
DISKS = "mondo-vda", "mondo-work", "mondo-other"
# The counters of the first guided run in an image (2026-12-29): the requests with no sectors emptied the disks' caches.
TABLE = """started\tvda\tbkostick\t0\t0\t0\t0
started\tvdb\tmondo-vda\t0\t0\t0\t0
started\tvdc\tmondo-work\t1\t0\t0\t1
started\tvdd\tmondo-other\t1\t0\t0\t1
before-load\tvdd\tmondo-other\t1\t0\t0\t1
before-erase\tvda\tbkostick\t9\t72\t0\t0
before-erase\tvdb\tmondo-vda\t0\t0\t0\t0
before-erase\tvdc\tmondo-work\t3\t0\t0\t3
before-erase\tvdd\tmondo-other\t4\t0\t0\t4
"""


class Unwritten(unittest.TestCase):
    def says(self, table, *disks):
        with tempfile.TemporaryDirectory(prefix="mondo-guided-") as t:
            f = Path(t) / "writes.tsv"
            f.write_text(table)
            p = subprocess.run([sys.executable, "-I", "-B", str(MONDO / "guided.py"), "unwritten", str(f), *(disks or DISKS)],
                               capture_output=True, text=True)
        self.assertEqual(p.stderr, "")
        return p.returncode, p.stdout

    def test_emptying_a_cache_is_no_write(self):
        self.assertEqual(self.says(TABLE), (0, "no sector was written to mondo-vda, mondo-work, mondo-other, and none discarded\n"))

    def test_one_sector_is_enough(self):
        for disk in DISKS:
            for column, words in (4, "8 sectors written and 0 discarded"), (5, "0 sectors written and 8 discarded"):
                rows = [x.split("\t") for x in TABLE.splitlines()]
                for x in rows:
                    if x[0] == "before-erase" and x[2] == disk:
                        x[column] = "8"
                code, out = self.says("".join("\t".join(x) + "\n" for x in rows))
                self.assertEqual((code, out), (1, "guided: something was written to the disk %s before the word ERASE: %s, "
                                                  "before it 0 and 0: see writes.tsv\n" % (disk, words)))

    def test_nothing_is_known_of_a_disk(self):
        """A row that is missing, twice there or cut off says nothing, and that isn't `unwritten`."""
        row = "before-erase\tvdc\tmondo-work\t3\t0\t0\t3\n"
        for new in "", row * 2, "before-erase\tvdc\tmondo-work\t3\t0\n", row.replace("\t0\t0\t", "\t\t\t"):
            code, out = self.says(TABLE.replace(row, new))
            self.assertEqual((code, out[:46]), (1, "guided: no one row with the counters of mondo-"), out)
        self.assertEqual(self.says(TABLE, *DISKS, "mondo-scratch")[0], 1)
        self.assertEqual(self.says("")[0], 1)
        # Another disk has its name now.
        self.assertEqual(self.says(TABLE.replace("before-erase\tvdb", "before-erase\tvde"))[0], 1)

    def test_the_counters_are_the_kernels(self):
        """Documentation/admin-guide/iostats.rst: of /sys/block/X/stat, 5 is the writes, 7 their sectors, 14 the sectors discarded, 16 the flushes."""
        text = (MONDO / "stick-inner.sh").read_text()
        part = re.search(r"(?m)^disks\(\) \{\n(?:.*\n)*?\}$", text)[0]
        with tempfile.TemporaryDirectory(prefix="mondo-guided-") as t:
            (Path(t) / "vdb").mkdir()
            (Path(t) / "vdb/serial").write_text("mondo-vda")
            (Path(t) / "vdb/stat").write_text(" ".join("%4d" % n for n in range(1, 18)) + "\n")
            p = subprocess.run(["bash", "-c", "udevadm() { :; }\n" + part.replace("/sys/block", t) + "\ndisks now"], capture_output=True, text=True)
        self.assertEqual((p.stdout, p.stderr), ("now\tvdb\tmondo-vda\t5\t7\t14\t16\n", ""))


def program(path):
    """The program at PATH as a module, with no bytecode left."""
    m = types.ModuleType(path.stem.replace("-", "_"))
    m.__file__ = str(path)
    exec(compile(path.read_text(), str(path), "exec"), vars(m))
    return m


GIB = 1 << 30
UUID = "2d1b8c0e-0b6a-4a38-9c5e-7a7f3f1b9a10"


def layout(lvm):
    """The storage of a 16 GiB disk as a layout has it: /boot, and / as an ext4 in the last partition or an XFS on a volume there."""
    root = {"type": "xfs", "uuid": UUID, "block_size": 4096, "blocks": 3429 * 1024} if lvm else {
        "type": "ext4", "uuid": UUID, "block_size": 4096, "blocks": 31451136 // 8, "blocks_per_group": 32768, "features": ["extent"]}
    last = {"type": "LVM2_member", "uuid": "pv"} if lvm else root
    st = {"disks": [{"name": "vda", "size_bytes": 16 * GIB, "logical_sector_size": 512, "partition_table": {"type": "gpt", "first_usable_lba": 2048},
                     "partitions": [{"name": "vda1", "number": 1, "start_lba": 2048, "sectors": 2099200, "content": {"type": "ext4", "uuid": "boot"}},
                                    {"name": "vda2", "number": 2, "start_lba": 2101248, "sectors": 31451136, "content": last}]}],
          "mounts": [{"target": "/", "device": "dm-0" if lvm else "vda2"}]}
    if lvm:
        st["dm_devices"] = [{"name": "dm-0", "size_bytes": 3429 << 22, "content": root, "slaves": ["vda2"], "mounted_at": ["/"],
                             "dm": {"mapper_path": "/dev/mapper/vg-root", "target": "lvm", "vg": "vg", "lv": "root"}}]
        st["lvm"] = {"volume_groups": [{
            "name": "vg", "seqno": 3, "extent_size_bytes": 1 << 22,
            "physical_volumes": [{"name": "pv0", "device": "vda2", "dev_size_bytes": 31451136 * 512, "pe_start_bytes": 1 << 20, "pe_count": 3839}],
            "logical_volumes": [{"name": "swap", "size_bytes": 410 << 22, "segments": [
                                    {"start_extent": 0, "extent_count": 410, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]}]},
                                {"name": "root", "size_bytes": 3429 << 22, "segments": [
                                    {"start_extent": 0, "extent_count": 3429, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 410]}]}]}]}
    return {"storage": st, "boot": {}}


def restored(lvm, fit=True):
    """The dump of LAYOUT restored onto 20 GiB, the numbers being those that load gave Rocky Linux 10 (2026-12-29)."""
    d = layout(lvm)
    st = d["storage"]
    st["disks"][0]["size_bytes"] = 20 * GIB
    if fit:
        grow(st, lvm)
    # A dump has these, and a layout hasn't.
    for x in st["disks"][0]["partitions"]:
        x["size_bytes"] = x["sectors"] * 512
    root = (st["dm_devices"][0] if lvm else st["disks"][0]["partitions"][1])["content"]
    root["size_bytes"] = root["blocks"] * 4096
    return d


def grow(st, lvm):
    st["disks"][0]["partitions"][1]["sectors"] = 39839744
    if lvm:
        vg = st["lvm"]["volume_groups"][0]
        vg["seqno"] = 4
        vg["physical_volumes"][0].update(dev_size_bytes=20397948928, pe_count=4863)
        vg["logical_volumes"][1].update(size_bytes=18677235712)
        vg["logical_volumes"][1]["segments"][0]["extent_count"] = 4453
        st["dm_devices"][0]["size_bytes"] = 18677235712
        st["dm_devices"][0]["content"]["blocks"] = 4559872
    else:
        st["disks"][0]["partitions"][1]["content"]["blocks"] = 39839744 // 8


class LargerDisk(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.stick, cls.judge = program(MONDO / "stick-judge.py"), program(MONDO / "judge.py")
        cls.files = types.SimpleNamespace(holt=program(MONDO.parent / "holttest1d/judge.py"))

    def wrong(self, was, now, fit):
        """The paths that machine() says are wrong, and the rows of with_room."""
        out = []
        with tempfile.TemporaryDirectory(prefix="mondo-guided-") as t:
            run = Path(t) / "restore/guided-run"
            run.mkdir(parents=True)
            (run / "options").write_text("--map\nvda=/dev/vdb\n" + ("--fit\n%s\n" % fit if fit else ""))
            before = copy.deepcopy(was)
            room = self.stick.with_room(t, self.files, was, now, out)
            self.assertEqual(was, before)
        off = self.judge.held(room[0] if room else was, now, {"storage": {}, "boot": {}}, set())
        return sorted(k.replace("storage.", "") for k, (a, b) in off.items() if not (room and room[1](k, a, b))), out

    def test_what_grows(self):
        for lvm, fit in (True, "vda=fill-lv"), (False, "vda=fill"):
            off, out = self.wrong(layout(lvm), restored(lvm), fit)
            self.assertEqual((off, [x[:2] for x in out]), ([], [("test set-up", "machine")]))
        self.assertEqual(self.wrong(layout(True), restored(True, False), None)[0], [])
        self.assertEqual(self.wrong(layout(True), layout(True), None), ([], []))

    def test_what_didnt_grow_or_by_another_amount(self):
        # Nothing grew, though it was asked for; and it grew, though it wasn't.
        self.assertIn("disks.0.partitions.1.sectors", self.wrong(layout(False), restored(False, False), "vda=fill")[0])
        self.assertEqual(self.wrong(layout(False), restored(False), None)[0], ["disks.0.partitions.1.content.blocks", "disks.0.partitions.1.sectors"])
        for change, path in ((lambda st: st["dm_devices"][0]["content"].update(blocks=3511296), "dm_devices.0.content.blocks"),
                             (lambda st: st["lvm"]["volume_groups"][0]["logical_volumes"][0].update(size_bytes=411 << 22), "lvm.volume_groups.0.logical_volumes.0.size_bytes"),
                             (lambda st: st["lvm"]["volume_groups"][0]["logical_volumes"][1]["segments"][0].update(extent_count=4452),
                              "lvm.volume_groups.0.logical_volumes.1.segments.0.extent_count"),
                             (lambda st: st["lvm"]["volume_groups"][0].update(seqno=2), "lvm.volume_groups.0.seqno"),
                             (lambda st: st["disks"][0]["partitions"][0].update(sectors=2099208), "disks.0.partitions.0.sectors"),
                             (lambda st: st["disks"][0]["partitions"][1].update(start_lba=2101256), "disks.0.partitions.1.start_lba"),
                             (lambda st: st["dm_devices"][0]["content"].update(uuid="other"), "dm_devices.0.content.uuid")):
            now = restored(True)
            change(now["storage"])
            self.assertEqual(self.wrong(layout(True), now, "vda=fill-lv")[0], [path])

    def test_a_fit_that_cant_be_worked_out(self):
        for fit in "vda1=fill", "vdb=fill":
            off, out = self.wrong(layout(False), restored(False), fit)
            self.assertEqual(([x[0] for x in out], "disks.0.size_bytes" in off), (["HARNESS"], True), fit)

    def test_what_the_tools_say(self):
        """A fact of truth.txt is right if its sizes are its own machine's, and nothing else differs."""
        lvm, ext4 = [layout(True), restored(True)], [layout(False), restored(False)]
        for x, blocks, inodes in zip(ext4, (3998464, 6095616), (999744, 1002320)):      # Ubuntu 24.04's, 16 and 24 GiB
            x["storage"]["disks"][0]["partitions"][1]["content"].update(blocks=blocks, inodes=inodes, inode_size=256, features=["sparse_super"])
        root = "ext4 " + UUID
        rows = (("/dev/vda2", "partition", "start=2101248 size=31451136 type=e6d6", "start=2101248 size=39839744 type=e6d6"),
                ("the disk", "last-lba", "33554398", "41943006"),
                ("LV root", "all", "root vg 1 -wi-ao---- 13.39g -1 -1 253 c5h2", "root vg 1 -wi-ao---- 17.39g -1 -1 253 c5h2"),
                ("PV /dev/vda2", "all", "/dev/vda2 vg lvm2 a-- <15.00g 0 <15.00g Opv0", "/dev/vda2 vg lvm2 a-- <19.00g 0 <19.00g Opv0"),
                ("xfs /dev/mapper/vg-root", "data", "bsize=4096 blocks=3511296, imaxpct=25", "bsize=4096 blocks=4559872, imaxpct=25"),
                ("xfs /dev/mapper/vg-root", "meta-data", "isize=512 agcount=4, agsize=877824 blks", "isize=512 agcount=4, agsize=1139968 blks"),
                (root, "Block count", "3998464", "6095616"), (root, "Inode count", "999744", "1002320"), (root, "Inodes per group", "8128", "5360"),
                (root, "Inode blocks per group", "508", "335"), (root, "Overhead clusters", "89384", "107095"))

        def same(what, fact, a, b):
            some = [self.stick.sized(what, fact, x, d, self.files.holt._ext_has_super) for x, d in zip((a, b), ext4 if what == root else lvm)]
            return some[0] == some[1]
        for what, fact, a, b in rows:
            self.assertTrue(same(what, fact, a, b), what)
            self.assertFalse(same(what, fact, a, a), what)      # it didn't grow
            for old, new in (("253", "254"), ("type=", "typ="), ("imaxpct=25", "imaxpct=5"), ("isize=512", "isize=256"), ("41943006", "41943005"), ("107095", "107094"), ("5360", "8128"), ("vg lvm2", "vh lvm2")):
                if old in b:
                    self.assertFalse(same(what, fact, a, b.replace(old, new)), (what, old))
            self.assertFalse(same(what, fact, a, None), what)


if __name__ == "__main__":
    unittest.main()
