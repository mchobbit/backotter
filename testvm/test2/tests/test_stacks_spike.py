"""testvm/realworld/stacks-spike.py: the guest's disk order and the reservation (no QEMU)."""

import importlib.util
import os
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SPIKE = os.path.join(HERE, "..", "..", "realworld", "stacks-spike.py")


def load():
    spec = importlib.util.spec_from_file_location("stacks_spike", SPIKE)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


class GuestDisks(unittest.TestCase):
    def setUp(self):
        self.m = load()
        self.tmp = tempfile.TemporaryDirectory()
        self.d = self.tmp.name

    def tearDown(self):
        self.tmp.cleanup()

    def touch(self, *names):
        for n in names:
            open(os.path.join(self.d, n), "w").close()

    def test_first_then_run_options_order(self):
        self.touch("g.qcow2", "g-b.qcow2", "g-c.qcow2", "g-d.qcow2")
        with open(os.path.join(self.d, "vm-run-options"), "w") as f:
            f.write("--uefi --disk g-d.qcow2 --disk g-b.qcow2 --disk g-c.qcow2\n")
        got = [os.path.basename(p) for p in self.m.guest_disks(self.d, "g")]
        self.assertEqual(got, ["g.qcow2", "g-d.qcow2", "g-b.qcow2", "g-c.qcow2"])

    def test_one_disk_no_options(self):
        self.touch("g.qcow2")
        self.assertEqual([os.path.basename(p) for p in self.m.guest_disks(self.d, "g")], ["g.qcow2"])

    def test_overlays_ignored_and_own_name_wins(self):
        self.touch("g.qcow2", "g-overlay.qcow2", "other.qcow2")
        self.assertEqual([os.path.basename(p) for p in self.m.guest_disks(self.d, "g")], ["g.qcow2"])

    def test_missing_option_disk_refused(self):
        self.touch("g.qcow2")
        with open(os.path.join(self.d, "vm-run-options"), "w") as f:
            f.write("--disk g-b.qcow2\n")
        with self.assertRaises(SystemExit):
            self.m.guest_disks(self.d, "g")

    def test_reserve(self):
        d, mem = self.m.reserve(int(3.7 * 2**30))
        self.assertEqual((d, mem), (6, 7))
        self.assertGreaterEqual(self.m.reserve(0)[0], 2)


if __name__ == "__main__":
    unittest.main()
