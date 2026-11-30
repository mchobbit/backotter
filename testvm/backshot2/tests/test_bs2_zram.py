"""Unit tests for Trial C's zram restore target (bs2lib/zram.py; ht1-bs2.sh
bs2_zram_target, README "The restore target in zram"): the devices' life on a
fake sysfs (never zram0, never a device without a record, a dead owner's
reclaimed, EBUSY retried then refused), the mem_limit rule, and tier 1's
verdict for a full target (HARNESS, whichever FAIL came first):

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import errno
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
BS2 = os.path.dirname(HERE)
sys.path.insert(0, BS2)

from bs2lib import tier1 as T1, zram as Z  # noqa: E402


class FakeSys:
    """/sys/class/zram-control and /sys/block/zramN as zram.py sees them: reading hot_add makes
    the next device; comp_algorithm reads back with the chosen one bracketed; reset and
    hot_remove answer EBUSY while busy[n] > 0 (one fewer each try)."""

    def __init__(self, root, first=3):
        self.root, self.next, self.vals, self.busy, self.log = root, first, {}, {}, []
        os.makedirs(f"{root}/class/zram-control")
        for f in ("hot_add", "hot_remove"):
            open(f"{root}/class/zram-control/{f}", "w").close()

    def blk(self, n):
        return f"{self.root}/block/zram{n}"

    def make(self, n):
        os.makedirs(self.blk(n))
        self.vals.update({f"{self.blk(n)}/comp_algorithm": "lzo lz4 [lzo-rle] zstd", f"{self.blk(n)}/disksize": "0",
                          f"{self.blk(n)}/mm_stat": "0 0 0 0 0 0 0 0 0", f"{self.blk(n)}/io_stat": "0 0 0 0"})

    def sysr(self, path):
        if path.endswith("/hot_add"):
            n, self.next = self.next, self.next + 1
            self.make(n)
            return f"{n}\n"
        return self.vals[path]

    def sysw(self, path, value):
        value = str(value)
        self.log.append((path.replace(self.root, ""), value))
        n = None
        if path.endswith("/hot_remove"):
            n = int(value)
        elif path.endswith("/reset"):
            n = int(path.split("/zram")[-1].split("/")[0])
        if n is not None and self.busy.get(n, 0) > 0:
            self.busy[n] -= 1
            raise OSError(errno.EBUSY, "Device or resource busy")
        if path.endswith("/hot_remove"):
            os.rmdir(self.blk(n))
        elif path.endswith("/comp_algorithm"):
            self.vals[path] = " ".join(f"[{a}]" if a == value else a for a in "lzo lz4 lzo-rle zstd".split())
        elif path.endswith("/reset"):
            self.vals[path.replace("/reset", "/disksize")] = "0"
        else:
            self.vals[path] = value


class ZramTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.fs = FakeSys(f"{self.tmp.name}/sys")
        self.saved = (Z.SYS, Z.RUN, Z.sysr, Z.sysw, Z.BUSY_TRIES, Z.BUSY_WAIT, Z.proc_start)
        Z.SYS, Z.RUN, Z.sysr, Z.sysw = self.fs.root, f"{self.tmp.name}/run", self.fs.sysr, self.fs.sysw
        Z.BUSY_TRIES, Z.BUSY_WAIT = 3, 0
        # (Two live processes, this one and its parent; any other pid is dead.  /proc-free: the Mac too.)
        live = {os.getpid(), os.getppid()}
        Z.proc_start = lambda pid: 1000 + int(pid) if int(pid) in live else None

    def tearDown(self):
        Z.SYS, Z.RUN, Z.sysr, Z.sysw, Z.BUSY_TRIES, Z.BUSY_WAIT, Z.proc_start = self.saved
        self.tmp.cleanup()

    def test_sizes_and_names(self):
        self.assertEqual(Z.parse_size("512M"), 512 << 20)
        self.assertEqual(Z.parse_size("4096"), 4096)
        self.assertEqual(Z.parse_size("2GiB"), 2 << 30)
        self.assertEqual(Z.dev_id("/dev/zram5"), 5)
        self.assertEqual(Z.dev_id("zram12"), 12)
        for bad in ("zram0", "/dev/zram0", "0", "sda", "zram1x"):
            with self.assertRaises(Z.Refused):
                Z.dev_id(bad)

    def test_add_sets_it_up_and_free_removes_it(self):
        dev = Z.add(1 << 30, 64 << 20, os.getpid(), "/mnt/bko-ram/x")
        self.assertEqual(dev, "zram3")
        b = "/block/zram3"
        self.assertEqual([p for p, _ in self.fs.log], [f"{b}/comp_algorithm", f"{b}/mem_limit", f"{b}/disksize"])
        self.assertEqual(Z.sysr(f"{self.fs.root}{b}/disksize"), str(1 << 30))
        rec = Z.load_rec(3)
        self.assertEqual((rec["pid"], rec["dir"], rec["size"], rec["limit"]), (os.getpid(), "/mnt/bko-ram/x", 1 << 30, 64 << 20))
        s = Z.stat(dev)
        self.assertEqual((s["algo"], s["disksize"], s["failed_writes"]), ("zstd", 1 << 30, 0))
        Z.free(dev, owner=os.getpid())
        self.assertFalse(os.path.exists(f"{self.fs.root}{b}"))
        self.assertIsNone(Z.load_rec(3))
        # (Reset before the record goes, the record before the hot_remove.)
        self.assertEqual([p for p, _ in self.fs.log[-2:]], [f"{b}/reset", "/class/zram-control/hot_remove"])

    def test_add_refuses_a_size_not_in_pages_and_a_dead_owner(self):
        with self.assertRaises(Z.Refused):
            Z.add(4096 * 3 + 512, 1 << 20, os.getpid(), "")
        with self.assertRaises(Z.Refused):
            Z.add(1 << 20, 1 << 20, 2 ** 22 + 12345, "")   # (no such pid)
        self.assertFalse(os.path.isdir(f"{self.fs.root}/block/zram3"))   # (nothing hot-added)

    def test_add_never_takes_zram0(self):
        self.fs.next = 0
        with self.assertRaises(Z.Refused):
            Z.add(1 << 20, 1 << 20, os.getpid(), "")
        self.assertIsNone(Z.load_rec(0))
        self.assertNotIn("/block/zram0/disksize", [p for p, _ in self.fs.log])

    def test_free_leaves_what_isnt_ours(self):
        self.fs.make(9)   # (someone else's device: no record)
        with self.assertRaises(Z.Refused):
            Z.free("zram9")
        self.assertTrue(os.path.isdir(f"{self.fs.root}/block/zram9"))
        with self.assertRaises(Z.Refused):
            Z.free("zram0")
        # Another live run's device, freed with --owner of ours: refused.
        dev = Z.add(1 << 20, 1 << 20, os.getppid(), "")
        with self.assertRaises(Z.Refused):
            Z.free(dev, owner=os.getpid())
        Z.free(dev, owner=os.getppid())

    def test_busy_is_retried_then_refused(self):
        dev = Z.add(1 << 20, 1 << 20, os.getpid(), "")
        self.fs.busy[3] = 2   # (open twice more: the third try resets it)
        Z.free(dev)
        self.assertIsNone(Z.load_rec(3))
        dev = Z.add(1 << 20, 1 << 20, os.getpid(), "")
        self.fs.busy[4] = 99
        with self.assertRaises(Z.Refused) as c:
            Z.free(dev)
        self.assertIn("EBUSY", str(c.exception))
        self.assertIsNotNone(Z.load_rec(4))   # (still ours, for the release or reclaim to retry)
        self.assertTrue(os.path.isdir(f"{self.fs.root}/block/zram4"))

    def test_reclaim_frees_only_dead_owners(self):
        live = Z.add(1 << 20, 1 << 20, os.getpid(), "")
        dead = Z.add(1 << 20, 1 << 20, os.getpid(), "")
        r = Z.load_rec(Z.dev_id(dead))
        r["start"] = -1   # (its pid since reused: another start time)
        with open(Z.rec_path(Z.dev_id(dead)), "w") as f:
            json.dump(r, f)
        self.assertEqual(Z.reclaim(), [dead])
        self.assertTrue(os.path.isdir(f"{self.fs.root}/block/{live}"))
        self.assertFalse(os.path.isdir(f"{self.fs.root}/block/{dead}"))
        # add reclaims first.
        r = Z.load_rec(Z.dev_id(live))
        r["pid"] = 2 ** 22 + 12345
        with open(Z.rec_path(Z.dev_id(live)), "w") as f:
            json.dump(r, f)
        Z.add(1 << 20, 1 << 20, os.getpid(), "")
        self.assertFalse(os.path.isdir(f"{self.fs.root}/block/{live}"))

    def test_full(self):
        dev = Z.add(1 << 20, 1 << 20, os.getpid(), "")
        self.assertIsNone(Z.full(dev))
        self.fs.vals[f"{self.fs.root}/block/{dev}/mm_stat"] = "524288 200000 1048576 1048576 1048576 0 0 0 0"
        self.fs.vals[f"{self.fs.root}/block/{dev}/io_stat"] = "0 17 0 0"
        line = Z.full(dev)
        self.assertIn("refused 17 writes", line)
        self.assertIn("mem_limit 1048576", line)


class LimitTest(unittest.TestCase):
    HEAD = "end_utc\thost\tdriver\trun\tgv\tphases\tseeded\trc\tresult\tmode\treserved_gib\tpeak_disk_kib\tpeak_anon_kib\twall_s\n"

    def row(self, gv, kib, result="PASS", mode="ram"):
        return f"t\tcage\tht1.sh\tr-t1\t{gv}\tsource,backup,rebuild,verify\t0\t0\t{result}\t{mode}\t2\t{kib}\t1\t60\n"

    def test_from_the_peaks(self):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv", delete=False) as f:
            f.write(self.HEAD)
            f.write(self.row("alpine324-uefi-0123456789abcdef", 1000000))
            f.write(self.row("alpine324-uefi-1123456789abcdef", 1300000))
            f.write(self.row("alpine324-uefi-2123456789abcdef", 9000000, result="FAIL"))   # (not a pass)
            f.write(self.row("alpine324-uefi-3123456789abcdef", 9000000, mode="disk"))     # (not in RAM)
            f.write(self.row("alpine324-0123456789abcdef", 5000000))                       # (another source)
            f.write(self.row("fail-003-removable-force-extra", 5000000))                   # (a corpus name)
        try:
            b, why = Z.limit("alpine324-uefi", 17311989760, f.name)
            self.assertEqual(b, -(-(int(1.1 * 1300000 * 1024) + (256 << 20)) // 4096) * 4096)
            self.assertIn("last 2 cases", why)
            # None measured: the target's size.  An explicit one wins.
            self.assertEqual(Z.limit("guix15", 8 << 30, f.name), (8 << 30, "no measured peak for it: the target's size"))
            self.assertEqual(Z.limit("alpine324-uefi", 8 << 30, f.name, "600M")[0], 600 << 20)
            # Never more than the device could take.
            b, why = Z.limit("alpine324-uefi", 1 << 30, f.name)
            self.assertEqual(b, (1 << 30) + (1 << 24) + (64 << 20))
            self.assertIn("capped", why)
        finally:
            os.unlink(f.name)


class VerdictTest(unittest.TestCase):
    def test_a_full_target_is_harness_whichever_fail_came_first(self):
        rep = ("HoltTest1 alpine324-uefi, run r-t1, 2026-11-30T09:00:00Z, phases: source backup rebuild verify\n"
               "== rebuild\n"
               "FAIL load restore: exit 1 (logs/rebuild-restore.err)\n"
               "FAIL zram target: vdb (/dev/zram3) was full: zram3 refused 812 writes: its mem_limit 67108864 bytes "
               "was reached (mem_used_max 67108864, 70000000 bytes stored): the restore target ran out of room, "
               "not bko-holt (a larger BS2_DST_ZRAM_LIMIT, or BS2_DST_ZRAM=0)\n"
               "stopped after rebuild\n"
               "RESULT: FAIL (2)\n")
        v, check, why = T1.verdict_of(rep)
        self.assertEqual(v, "HARNESS")
        self.assertEqual(check, "zram target")
        self.assertTrue(why[0].startswith("FAIL zram target: "))
        self.assertEqual(len(why), 2)
        # Without it, load's FAIL is bko-holt's as ever.
        v, check, _ = T1.verdict_of(rep.replace("FAIL zram target", "note: zram target"))
        self.assertEqual((v, check), ("FAIL", "load restore"))


if __name__ == "__main__":
    unittest.main()
