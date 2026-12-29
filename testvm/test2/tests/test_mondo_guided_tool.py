#!/usr/bin/env python3
"""testvm/mondo/guided.py unwritten: whether anything was written to a disk before the word ERASE (stick.sh --guided).  The rest of
guided.py is tested in test_stick_mondo.py, against the fakes."""

import re
import subprocess
import sys
import tempfile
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


if __name__ == "__main__":
    unittest.main()
