"""The swap rule's measure (t2lib/swap.py, facts_host.swap_out): only what reaches a real disk
counts, and a run's base and its later readings are always the same measure."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import types
import unittest

TEST2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, TEST2)

from t2lib import facts_host, holt, hostjob, run, stic, swap  # noqa: E402

PAGE = os.sysconf("SC_PAGE_SIZE")
HEAD = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n"
ZRAM = "/dev/zram0                              partition\t8388604\t\t6748\t\t100\n"
DISK = "/dev/nvme0n1p3                          partition\t50331328\t0\t\t10\n"
OUT = 2449607


def stat(sectors):
    return f"    1362        0   301613     2027        9        0 {sectors:8d}        0        0     1944     2127\n"


class Root(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="t2swap-")
        self.addCleanup(shutil.rmtree, self.root)
        self.put("/proc/vmstat", f"pswpin 5\npswpout {OUT}\n")
        self.put("/sys/block/zram0/backing_dev", "none\n")
        self.put("/sys/class/block/zram0/stat", stat(19596864))
        self.put("/sys/class/block/nvme0n1p3/stat", stat(0))

    def put(self, path, text):
        p = self.root + path
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)

    def out(self, *swaps):
        self.put("/proc/swaps", HEAD + "".join(swaps))
        return facts_host.swap_out(self.root)

    ALL = {"how": "all", "bytes": OUT * PAGE}


class Measure(Root):
    def test_zram_alone_is_none_of_it(self):
        self.assertEqual(self.out(ZRAM), {"how": "disk:", "bytes": 0})
        os.unlink(self.root + "/sys/block/zram0/backing_dev")       # a kernel without zram writeback
        self.assertEqual(self.out(ZRAM), {"how": "disk:", "bytes": 0})

    def test_no_swap(self):
        self.assertEqual(self.out(), {"how": "disk:", "bytes": 0})

    def test_a_partition_counts(self):
        self.put("/sys/class/block/nvme0n1p3/stat", stat(4096))
        self.assertEqual(self.out(DISK), {"how": "disk:nvme0n1p3", "bytes": 4096 * 512})

    def test_zram_and_a_partition_count_the_partition(self):
        self.assertEqual(self.out(ZRAM, DISK), {"how": "disk:nvme0n1p3", "bytes": 0})
        self.put("/sys/class/block/nvme0n1p3/stat", stat(8))
        self.assertEqual(self.out(ZRAM, DISK), {"how": "disk:nvme0n1p3", "bytes": 4096})

    def test_partitions_add_up_through_links(self):
        self.put("/dev/dm-0", "")
        os.makedirs(self.root + "/dev/mapper")
        os.symlink("../dm-0", self.root + "/dev/mapper/vg-swap")
        self.put("/sys/class/block/dm-0/stat", stat(2))
        self.put("/sys/class/block/nvme0n1p3/stat", stat(1))
        self.assertEqual(self.out(DISK, DISK.replace("nvme0n1p3", "mapper/vg-swap")),
                         {"how": "disk:dm-0,nvme0n1p3", "bytes": 3 * 512})

    def test_what_cant_be_told_counts_every_page(self):
        self.assertEqual(self.out(ZRAM, "/swapfile file\t\t1048576\t\t0\t\t-2\n"), self.ALL)
        self.assertEqual(self.out(ZRAM, DISK.replace("nvme0n1p3", "sdz9")), self.ALL)      # no such device
        self.assertEqual(self.out(ZRAM, "/dev/nvme0n1p3\n"), self.ALL)
        self.put("/sys/class/block/nvme0n1p3/stat", "1 2 3\n")
        self.assertEqual(self.out(ZRAM, DISK), self.ALL)
        self.put("/sys/block/zram0/backing_dev", "/dev/nvme0n1p4\n")
        self.assertEqual(self.out(ZRAM), self.ALL)
        self.put("/proc/swaps", "garbage\n")
        self.assertEqual(facts_host.swap_out(self.root), self.ALL)
        os.unlink(self.root + "/proc/swaps")
        self.assertEqual(facts_host.swap_out(self.root), self.ALL)

    def test_nothing_to_read(self):
        self.put("/proc/vmstat", "pswpout x\n")
        self.assertIsNone(facts_host.swap_out(self.root))
        os.unlink(self.root + "/proc/vmstat")
        self.assertIsNone(facts_host.swap_out(self.root))


class Readings(Root):
    def test_the_command_runs_from_a_shell(self):
        self.out(ZRAM, DISK)
        cmd = swap.CMD.replace("_s = swap_out()", f"_s = swap_out({json.dumps(self.root)})")
        p = subprocess.run(["sh", "-c", cmd], capture_output=True, text=True, timeout=60)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, "swap_out 0 disk:nvme0n1p3\n", ""))
        self.assertEqual(swap.parse(p.stdout), ("disk:nvme0n1p3", 0))

    def test_parse(self):
        self.assertEqual(swap.parse("swap_out 5 all\n\nboot x\n"), ("all", 5))
        self.assertEqual(swap.parse("swap_out 0 disk:\n"), ("disk:", 0))
        for bad in (None, "", "7\n", "swap_out\n", "swap_out x all\n", "swap_out 5\n", "swap_out 5 zram\n", "pswpout 5\n"):
            self.assertIsNone(swap.parse(bad), bad)

    def test_reading(self):
        self.assertEqual(swap.reading({"how": "all", "bytes": 5}), ("all", 5))
        for bad in (None, 7, {}, {"how": "all"}, {"how": "all", "bytes": None}, {"how": None, "bytes": 1}):
            self.assertIsNone(swap.reading(bad), bad)

    def test_since(self):
        base = {}
        self.assertIsNone(swap.since(base, "h", None))
        self.assertEqual((swap.since(base, "h", ("disk:a", 5)), base), (0, {"h": ["disk:a", 5]}))
        base = json.loads(json.dumps(base))                                 # a run's state, resumed
        self.assertEqual(swap.since(base, "h", ("disk:a", 9)), 4)
        self.assertEqual(swap.since(base, "h", ("all", 10 ** 12)), 0)       # another measure: a new base
        self.assertEqual(swap.since(base, "h", ("all", 10 ** 12 + 1)), 1)

    def test_hostjob_swap_out(self):
        for got, want in (((0, "swap_out 5 disk:a\n", ""), ("disk:a", 5)), ((0, "junk\n", ""), None), ((255, "", ""), None)):
            io = types.SimpleNamespace(sh=lambda host, cmd, timeout=60, input=None, got=got: got)
            self.assertEqual(hostjob.swap_out(io, "h"), want)


POL = {"stop": {"swap_out_gib": 1}}


class OldBase(unittest.TestCase):
    """A run an older t2 began (its saved base a bare pswpout), resumed: no hold, no crash,
    whichever of the two figures is the larger; and the rule still holds after it."""

    OLD = (0, 10 ** 13)
    LOOKS = (5 * run.GIB, 5 * run.GIB, 7 * run.GIB)

    def test_hostjob(self):
        for old in self.OLD:
            looks = list(self.LOOKS)

            class IO:
                def sh(self, host, cmd, timeout=60, input=None):
                    return (0, f"swap_out {looks.pop(0)} disk:a\nup 99999\n", "") if "/proc/swaps" in cmd else (0, "0 0\n", "")
            s = run.StopEngine("guest", POL)
            env = types.SimpleNamespace(io=IO(), hosts=["cage"], swap0={"cage": old}, log=self.fail)
            rs = types.SimpleNamespace(stops=s, hosts=["cage"])
            for held in ([], [], ["cage"]):
                self.assertEqual(hostjob.host_checks(env, rs, "guest:R", 1000), [])
                self.assertEqual(list(s.held()), held)

    def test_holt(self):
        for old in self.OLD:
            looks = list(self.LOOKS)
            r = holt.Runner.__new__(holt.Runner)
            s = run.StopEngine("holt", POL)
            r.rs = types.SimpleNamespace(stops=s)
            r.remote = types.SimpleNamespace(swap_out=lambda h: ("disk:a", looks.pop(0)), tag_bytes=lambda *a, **k: ({}, {}))
            r.run_id, r.hosts, r.t0, r.swap0 = "R", ["cage"], 1000.0, {"cage": old}
            r.state = dict.fromkeys(("write_allowed", "write_kept", "swap0"))
            r.sf, r.allowed, r.kept, r.log = None, {}, {}, self.fail
            r.write_allows = lambda: {}
            r.act = lambda q, what: self.assertEqual(what, "ok")
            r.sync_holds = lambda q: None
            for held in ([], [], ["cage"]):
                r.host_checks("R")
                self.assertEqual(list(s.held()), held)
            self.assertEqual(r.state["swap0"], {"cage": ["disk:a", 5 * run.GIB]})

    def test_stic(self):
        r = stic.SticRun.__new__(stic.SticRun)
        for old in self.OLD:
            for facts in ({}, {"cage": {"preflight": {"pswpout": 3}}}):     # (old facts have no swap_out)
                r.mu, r.state = threading.RLock(), {"swap0": {"cage": old}}
                r.ctx = types.SimpleNamespace(options={"facts_start": facts}, facts=None)
                self.assertEqual(r.swapped("cage", ("disk:a", 5)), 0)
                self.assertEqual(r.swapped("cage", ("disk:a", 9)), 4)
                self.assertIsNone(r.swapped("cage", None))


if __name__ == "__main__":
    unittest.main()
